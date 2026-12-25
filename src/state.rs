mod edit;
mod experimental;
mod history;
mod log;
mod profiles;
mod settings;
mod text;
mod track;
mod work;

use std::{collections::HashMap, time::Duration};

use crate::nvoc::{Capabilities, Error, Gpu, Info, Target};
use edit::Edits;
pub use edit::{Field, Hint, Row};
pub use experimental::{NAME, Switch};
pub use history::{History, Poll, Scale, WINDOW};
pub use log::Entry;
use log::{Log, Outage};
use profiles::Shelf;
pub use text::{Brief, Choice, Message, Metric, Setting, Severity, Value};
pub use track::Track;
use work::Work;
pub use work::{Act, Job, Press, Question, Report};

/// How often to check again what nvoc supports while it cannot change settings.
const RECHECK: Duration = Duration::from_secs(30);

/// Features needed to change settings. Others, like `info.offset_ranges` and
/// `info.gpu_clock_lock`, only add a detail, and some builds never have them.
const WRITING: [&str; 2] = ["apply.json", "reset.json"];

/// Features needed for XBAR and SYS.
const EXPERIMENTAL: [&str; 3] =
    ["experimental.json", "experimental.offsets", "info.experimental_ranges"];

/// Needed for their voltages as well.
const VOLTAGES: &str = "info.msvdd_ranges";

/// Stands in for a name nvoc does not give.
const NAMELESS: &str = "Unknown GPU";

fn can_write(capabilities: &Capabilities) -> bool {
    WRITING.iter().all(|f| capabilities.has(f))
}

pub fn interval(visible: bool) -> Duration {
    Duration::from_secs(if visible { 1 } else { 5 })
}

/// What a GPU is recognized by.
#[derive(Debug, Clone, PartialEq)]
pub enum GpuId {
    Uuid(String),
    /// A number given here, because nvoc gives no UUID for a GPU it cannot read.
    Unnamed(u32),
}

#[derive(Debug)]
enum State {
    Read(Box<Gpu>),
    Unreadable(String),
    Gone,
}

#[derive(Debug)]
struct Tracked {
    id: GpuId,
    index: u32,
    name: Option<String>,
    state: State,
    /// Time of the last good reading.
    seen: Option<Duration>,
    history: [History; Metric::ALL.len()],
}

impl Tracked {
    fn new(id: GpuId, index: u32) -> Self {
        Self { id, index, name: None, state: State::Gone, seen: None, history: Default::default() }
    }

    fn update(&mut self, gpu: Gpu, poll: Poll) {
        self.index = gpu.index;
        if let Some(name) = name(&gpu) {
            self.name = Some(name.into());
        }
        if gpu.error.is_none() {
            self.seen = Some(poll.at);
        }
        self.push(gpu.error.is_none().then_some(&gpu), poll);
        self.state = match gpu.error {
            Some(e) => State::Unreadable(e),
            None => State::Read(Box::new(gpu)),
        };
    }

    fn push(&mut self, gpu: Option<&Gpu>, poll: Poll) {
        for (metric, history) in Metric::ALL.iter().zip(&mut self.history) {
            history.push(gpu.and_then(|g| metric.read(g)), poll);
        }
    }

    fn is_blank(&self, now: Duration) -> bool {
        self.history.iter().all(|h| h.is_blank(now))
    }

    fn name(&self) -> &str {
        self.name.as_deref().unwrap_or(NAMELESS)
    }

    /// What the GPU is called everywhere. The index tells cards of the same model apart.
    fn known_as(&self) -> String {
        match self.state {
            State::Gone => format!("{} (gone)", self.name()),
            _ => format!("{}: {}", self.index, self.name()),
        }
    }

    /// Also says whether it can be read.
    fn label(&self) -> String {
        let unreadable = matches!(self.state, State::Unreadable(_));
        self.known_as() + if unreadable { " (unreadable)" } else { "" }
    }

    fn gone(&self) -> bool {
        matches!(self.state, State::Gone)
    }
}

fn uuid(gpu: &Gpu) -> Option<&str> {
    gpu.uuid.as_deref().filter(|u| !u.is_empty())
}

fn name(gpu: &Gpu) -> Option<&str> {
    gpu.name.as_deref().filter(|n| *n != "unknown")
}

/// Finds the GPU a reading belongs to. Without a UUID on both sides, the index decides, but only
/// if nothing speaks against it. In doubt it is a new GPU, and the known one is gone.
fn find(known: &[Tracked], gpu: &Gpu, listed: &[Option<String>]) -> Option<usize> {
    let id = uuid(gpu).map(|u| GpuId::Uuid(u.into()));
    if let Some(i) = known.iter().position(|t| Some(&t.id) == id.as_ref()) {
        return Some(i);
    }
    // Indices shift when a GPU leaves or joins.
    let same_count = known.iter().filter(|t| !t.gone()).count() == listed.len();
    known.iter().position(|t| {
        // Another UUID is another GPU, and so is one that is listed elsewhere.
        let free = match &t.id {
            GpuId::Uuid(u) => id.is_none() && !listed.iter().flatten().any(|l| l == u),
            GpuId::Unnamed(_) => true,
        };
        let same_name =
            name(gpu).is_none_or(|new| t.name.as_deref().is_none_or(|known| known == new));
        same_count && !t.gone() && free && t.index == gpu.index && same_name
    })
}

#[derive(Debug, Default)]
enum Reading {
    #[default]
    Waiting,
    Current {
        driver: Option<String>,
    },
    Failed(Error),
}

#[derive(Debug, Default)]
enum Support {
    #[default]
    Unchecked,
    Known(Capabilities),
    /// nvoc is from before `capabilities`.
    Old,
    Failed(Error),
}

/// Everything the window shows about the GPUs.
#[derive(Debug, Default)]
pub struct Monitor {
    reading: Reading,
    gpus: Vec<Tracked>,
    /// How many GPUs came without a UUID so far.
    unnamed: u32,
    selected: Option<GpuId>,
    support: Support,
    checked: Option<Duration>,
    /// By UUID.
    edits: HashMap<String, Edits>,
    work: Option<Work>,
    /// The profiles, by UUID.
    shelves: HashMap<String, Shelf>,
    /// The GPU whose profiles were last read, or are being read.
    listed: Option<Target>,
    /// Whether a change of the profiles is being saved.
    filing: bool,
    /// Whether any GPU could be read so far.
    ready: bool,
    outage: Option<Outage>,
    log: Log,
    /// Whether the experimental offsets are wanted.
    experimental: bool,
    /// Whether it was said that this nvoc does not have them.
    lack_told: bool,
}

impl Monitor {
    pub fn record(&mut self, reading: Result<Info, Error>, poll: Poll) {
        let seen = self.current().and_then(|t| t.seen);
        match reading {
            Ok(info) => {
                self.track(info.gpus, poll);
                self.reading = Reading::Current { driver: info.driver };
                self.settle_edits();
            }
            Err(e) => {
                self.gpus.iter_mut().for_each(|t| t.push(None, poll));
                self.reading = Reading::Failed(e);
            }
        }
        self.ready |= self.gpus.iter().any(|t| t.seen.is_some());
        self.settle_outage(seen, poll.at);
        self.settle_work();
        self.settle_previews();
    }

    fn track(&mut self, gpus: Vec<Gpu>, poll: Poll) {
        let listed: Vec<_> = gpus.iter().map(|g| uuid(g).map(str::to_owned)).collect();
        let found: Vec<_> = gpus.iter().map(|g| find(&self.gpus, g, &listed)).collect();
        let mut known: Vec<_> = self.gpus.drain(..).map(Some).collect();
        for (gpu, found) in gpus.into_iter().zip(found) {
            let id = uuid(&gpu).map(|u| GpuId::Uuid(u.into()));
            let mut tracked = match (found.and_then(|i| known[i].take()), id) {
                // An unnamed GPU gets its UUID with the first good reading.
                (Some(t), Some(id)) => {
                    if self.selected.as_ref() == Some(&t.id) {
                        self.selected = Some(id.clone());
                    }
                    Tracked { id, ..t }
                }
                (Some(t), None) => t,
                (None, Some(id)) => Tracked::new(id, gpu.index),
                (None, None) => {
                    self.unnamed += 1;
                    Tracked::new(GpuId::Unnamed(self.unnamed), gpu.index)
                }
            };
            tracked.update(gpu, poll);
            self.gpus.push(tracked);
        }
        for mut t in known.into_iter().flatten() {
            t.push(None, poll);
            t.state = State::Gone;
            // Kept for a while in case it comes back.
            if self.selected.as_ref() == Some(&t.id) || !t.is_blank(poll.at) {
                self.gpus.push(t);
            }
        }
        if self.selected.is_none() {
            let working = self.gpus.iter().find(|t| matches!(t.state, State::Read(_)));
            self.selected = working.or(self.gpus.first()).map(|t| t.id.clone());
        }
    }

    /// Whether to ask nvoc for its capabilities now.
    pub fn check_due(&self, now: Duration) -> bool {
        !matches!(&self.support, Support::Known(c) if can_write(c))
            && self.checked.is_none_or(|at| at + RECHECK <= now)
    }

    pub fn record_check(&mut self, result: Result<Capabilities, Error>, now: Duration) {
        self.checked = Some(now);
        self.support = match result {
            Ok(c) => Support::Known(c),
            Err(Error::Usage(_)) => Support::Old,
            Err(e) => Support::Failed(e),
        };
        self.tell_lack();
    }

    pub fn select(&mut self, id: GpuId) {
        if self.selected.as_ref() != Some(&id) {
            self.outage = None;
        }
        self.selected = Some(id);
    }

    pub fn selected(&self) -> Option<&GpuId> {
        self.selected.as_ref()
    }

    fn current(&self) -> Option<&Tracked> {
        self.gpus.iter().find(|t| Some(&t.id) == self.selected.as_ref())
    }

    /// The selected GPU as of the latest poll, if that could read it. Never an older reading.
    fn gpu(&self) -> Option<&Gpu> {
        match (&self.reading, &self.current()?.state) {
            (Reading::Current { .. }, State::Read(gpu)) => Some(gpu),
            _ => None,
        }
    }

    /// Whether the selected GPU could be read, now or before. From then on the controls and charts
    /// keep their places.
    pub fn has_readings(&self) -> bool {
        self.current().is_some_and(|t| t.seen.is_some())
    }

    /// Whether any GPU could be read so far. From then on there are messages and buttons.
    pub fn ready(&self) -> bool {
        self.ready
    }

    pub fn history(&self, metric: Metric) -> Option<&History> {
        self.current().map(|t| &t.history[metric as usize])
    }
}

#[cfg(test)]
mod tests;
