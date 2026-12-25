//! What happened, in the order it happened. Kept in memory only.

use std::{collections::VecDeque, time::Duration};

use jiff::civil::{Date, DateTime};

use super::{
    GpuId, Message, Monitor, Report, Severity, State, Tracked,
    text::span,
    work::{Act, Done},
};
use crate::nvoc::Target;

/// How many messages are kept.
pub const KEPT: usize = 20;

/// Something that ended. What still goes on is a `Status`.
#[derive(Debug)]
pub(super) enum What {
    Done(Done),
    /// About the profiles.
    Note(Message),
    /// A profile that was loaded into the controls.
    Load(Message),
    /// About the settings of the app.
    App(Message),
    /// A GPU that could not be read, and then could.
    Outage {
        times: usize,
        lasted: Duration,
        reason: String,
    },
}

#[derive(Debug)]
struct Item {
    id: u64,
    /// Local time, which `stamp` fills in.
    at: Option<DateTime>,
    /// None if it is about the app itself.
    gpu: Option<GpuId>,
    /// The name of the GPU, in case it is not listed any more.
    name: String,
    what: What,
    /// The text at the start. Whoever listens hears that once, even if a GPU gets another number.
    spoken: String,
}

impl Item {
    fn unsure(&self) -> bool {
        matches!(&self.what, What::Done(done) if done.unsure())
    }

    fn is_load_for(&self, gpu: &GpuId) -> bool {
        self.gpu.as_ref() == Some(gpu) && matches!(self.what, What::Load(_))
    }
}

/// The newest first.
#[derive(Debug, Default)]
pub(super) struct Log {
    items: VecDeque<Item>,
    count: u64,
}

impl Log {
    fn add(&mut self, item: Item) {
        self.items.push_front(item);
        if self.items.len() > KEPT {
            let last = (1..=KEPT).rev().find(|&i| !self.holds(i)).unwrap_or(KEPT);
            self.items.remove(last);
        }
    }

    /// The newest result of a GPU after which nobody knows what it is set to must not be pushed
    /// out by something less important.
    fn holds(&self, i: usize) -> bool {
        let item = &self.items[i];
        item.unsure() && !self.items.range(..i).any(|newer| newer.gpu == item.gpu && newer.unsure())
    }
}

/// The selected GPU could be read before, but not now.
#[derive(Debug)]
pub(super) struct Outage {
    /// Time of the last good reading.
    since: Duration,
    /// What was wrong first, since that is where the cause is.
    reason: String,
}

/// A message as the list shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// Higher for newer ones, and never used twice.
    pub id: u64,
    pub time: String,
    pub report: Report,
    /// What to do from here, if it would send the same again.
    pub retry: Option<Act>,
}

impl Entry {
    /// All of it, for screen readers.
    pub fn spoken(&self) -> String {
        format!("{}. {}", self.time, self.report.spoken())
    }
}

/// The newest message, to be announced once.
#[derive(Debug, PartialEq)]
pub struct News<'a> {
    pub id: u64,
    pub text: &'a str,
    pub severity: Severity,
}

/// Today only the time, since that is what one compares with a clock.
fn clock(at: DateTime, today: Date) -> String {
    let format = if at.date() == today { "%H:%M:%S" } else { "%-d %b %H:%M" };
    at.strftime(format).to_string()
}

impl Monitor {
    /// Adds a message. If there are too many, the oldest one goes that is not held. Of several
    /// loads in a row, only the last one matters.
    pub(super) fn post(&mut self, gpu: Option<GpuId>, name: String, what: What) {
        if matches!(what, What::Load(_)) {
            self.log
                .items
                .pop_front_if(|newest| gpu.as_ref().is_some_and(|gpu| newest.is_load_for(gpu)));
        }
        self.log.count += 1;
        let mut item =
            Item { id: self.log.count, at: None, gpu, name, what, spoken: String::new() };
        item.spoken = self.tell(&item).spoken();
        self.log.add(item);
    }

    /// After a full reset, the state of the GPU is known again.
    pub(super) fn settle_unsure(&mut self, reset: &GpuId, experimental: bool) {
        for item in self.log.items.iter_mut().filter(|i| i.gpu.as_ref() == Some(reset)) {
            if let What::Done(done) = &mut item.what {
                done.settle(experimental);
            }
        }
    }

    pub(super) fn post_note(&mut self, gpu: &Target, message: Message) {
        self.post_about(gpu, What::Note(message));
    }

    pub(super) fn post_about(&mut self, gpu: &Target, what: What) {
        let id = GpuId::Uuid(gpu.uuid().into());
        let name = self.gpus.iter().find(|t| t.id == id).map(Tracked::name);
        self.post(Some(id), name.unwrap_or(super::NAMELESS).into(), what);
    }

    /// Gives new messages their time. The caller does this after every change.
    pub fn stamp(&mut self, now: DateTime) {
        self.log.items.iter_mut().filter(|i| i.at.is_none()).for_each(|i| i.at = Some(now));
    }

    fn tell(&self, item: &Item) -> Report {
        // As the picker calls it now, since the numbers can change.
        let tracked = self.gpus.iter().find(|t| Some(&t.id) == item.gpu.as_ref());
        let label = tracked.map_or(item.name.clone(), Tracked::known_as);
        match &item.what {
            What::Done(done) => done.tell(&label),
            What::Note(message) | What::Load(message) => {
                let title = format!("{} for {label}", message.title);
                Report::from(Message { title, ..message.clone() })
            }
            What::App(message) => Report::from(message.clone()),
            What::Outage { times, lasted, reason } => {
                let lasted = span(lasted.as_secs());
                let title = match times {
                    1 => format!("No readings of {label} for {lasted}"),
                    _ => {
                        format!("No readings of {label} {times} times, the last time for {lasted}")
                    }
                };
                let detail = format!("The first error was “{reason}” The readings came back.");
                Report::from(Message::new(Severity::Warning, title, detail))
            }
        }
    }

    /// The newest first.
    pub fn messages(&self, today: Date) -> impl Iterator<Item = Entry> {
        let newest = self.newest_result().map(|(id, _)| id);
        self.log.items.iter().map(move |item| Entry {
            id: item.id,
            time: item.at.map(|at| clock(at, today)).unwrap_or_default(),
            report: self.tell(item),
            retry: newest.filter(|&id| id == item.id).and_then(|id| self.retry(id)),
        })
    }

    pub fn news(&self) -> Option<News<'_>> {
        let item = self.log.items.front()?;
        let severity = self.tell(item).message.severity;
        Some(News { id: item.id, text: &item.spoken, severity })
    }

    pub fn clear_messages(&mut self) {
        self.log.items.clear();
    }

    pub(super) fn newest_result(&self) -> Option<(u64, &Done)> {
        self.log.items.iter().find_map(|item| match &item.what {
            What::Done(done) => Some((item.id, done)),
            _ => None,
        })
    }

    /// What this message offers to try again: only the newest result, and only as long as that
    /// would send the same to the same GPU.
    pub fn retry(&self, id: u64) -> Option<Act> {
        let (_, done) = self.newest_result().filter(|(newest, _)| *newest == id)?;
        let (act, change) = done.busy()?;
        (self.change(act).as_ref() == Some(change)).then_some(act)
    }

    /// Marks the previews that show something else than Apply would send now. A GPU that cannot be
    /// read changes nothing.
    pub(super) fn settle_previews(&mut self) {
        for item in &mut self.log.items {
            let What::Done(done) = &mut item.what else { continue };
            let gpu =
                self.gpus.iter().find(|t| Some(&t.id) == item.gpu.as_ref()).and_then(|t| match &t
                    .state
                {
                    State::Read(gpu) => Some(gpu),
                    _ => None,
                });
            let Some(GpuId::Uuid(uuid)) = &item.gpu else { continue };
            if let Some(gpu) = gpu {
                done.compare(self.edits.get(uuid).and_then(|e| e.settings(gpu).ok()));
            }
        }
    }

    /// Follows whether the selected GPU can be read. `seen` is when it could be before this
    /// reading.
    pub(super) fn settle_outage(&mut self, seen: Option<Duration>, now: Duration) {
        let before = self.outage.take();
        if self.problem().is_some() {
            let begins = || Some(Outage { since: seen?, reason: self.reason()? });
            self.outage = before.or_else(begins);
            return;
        }
        let (Some(Outage { since, reason }), Some(gpu)) = (before, self.current()) else { return };
        let (id, name) = (gpu.id.clone(), gpu.name().to_owned());
        let lasted = now.saturating_sub(since);
        // A GPU that fails again and again must not push everything else out.
        if let Some(item) = self.log.items.front_mut().filter(|i| i.gpu.as_ref() == Some(&id))
            && let What::Outage { times, .. } = item.what
        {
            item.what = What::Outage { times: times + 1, lasted, reason };
            item.at = None;
            return;
        }
        self.post(Some(id), name, What::Outage { times: 1, lasted, reason });
    }
}
