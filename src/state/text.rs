//! What the window says, without how it looks.

use std::{fmt, time::Duration};

use super::{GpuId, Monitor, Reading, Row, State, Support, WINDOW, can_write, edit::signed};
use crate::nvoc::{ClockLock, Error, Gpu};

/// Readings that get a chart.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Metric {
    CoreClock,
    MemoryClock,
    Temperature,
    Power,
}

impl Metric {
    pub const ALL: [Self; 4] = [Self::CoreClock, Self::MemoryClock, Self::Temperature, Self::Power];

    pub fn label(self) -> &'static str {
        match self {
            Self::CoreClock => "Core clock",
            Self::MemoryClock => "Memory clock",
            Self::Temperature => "Temperature",
            Self::Power => "Power draw",
        }
    }

    pub fn unit(self) -> &'static str {
        match self {
            Self::CoreClock | Self::MemoryClock => "MHz",
            Self::Temperature => "°C",
            Self::Power => "W",
        }
    }

    /// The smallest step of the chart's scale.
    pub fn step(self) -> f64 {
        match self {
            Self::CoreClock | Self::MemoryClock => 500.,
            Self::Temperature => 5.,
            Self::Power => 20.,
        }
    }

    pub fn read(self, gpu: &Gpu) -> Option<f64> {
        match self {
            Self::CoreClock => gpu.gpu_clock_mhz.map(f64::from),
            Self::MemoryClock => gpu.mem_clock_mhz.map(f64::from),
            Self::Temperature => gpu.temp_c.map(f64::from),
            Self::Power => gpu.power_w,
        }
    }
}

/// Something with a line of its own, which stays one line.
#[derive(Debug, Clone, PartialEq)]
pub struct Brief {
    pub short: String,
    /// Says more, if there is more to say.
    pub full: String,
}

impl Brief {
    pub(super) fn new(short: impl Into<String>, full: impl Into<String>) -> Self {
        Self { short: short.into(), full: full.into() }
    }
}

impl From<String> for Brief {
    fn from(text: String) -> Self {
        Self { short: text.clone(), full: text }
    }
}

impl From<&str> for Brief {
    fn from(text: &str) -> Self {
        text.to_owned().into()
    }
}

/// `unit` is empty when there is no number.
#[derive(Debug, Clone, PartialEq)]
pub struct Value {
    pub number: String,
    pub unit: &'static str,
}

impl Value {
    pub(super) fn new(number: Option<String>, unit: &'static str) -> Self {
        match number {
            Some(number) => Self { number, unit },
            None => Self { number: "n/a".into(), unit: "" },
        }
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.unit {
            "" => write!(f, "{}", self.number),
            unit => write!(f, "{} {unit}", self.number),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Setting {
    pub label: &'static str,
    pub value: Value,
    /// Whether the unit is part of what is shown. Otherwise it is next to the control.
    pub with_unit: bool,
    /// What else there is to know, if anything.
    pub note: &'static str,
}

impl Setting {
    /// One sentence for screen readers.
    pub fn spoken(&self) -> String {
        match self.note {
            "" => format!("{}: {}", self.label, self.value),
            note => format!("{}: {}, {note}", self.label, self.value),
        }
    }

    /// Only the value, unless there is more to say.
    pub fn summary(&self) -> Brief {
        let short = if self.with_unit { self.value.to_string() } else { self.value.number.clone() };
        match self.note {
            "" => short.into(),
            note => Brief::new(short, format!("{}, {note}", self.value)),
        }
    }
}

fn offset(label: &'static str, value: Option<impl Into<f64>>, unit: &'static str) -> Setting {
    let number = value.map(|v| signed(v.into()));
    Setting { label, value: Value::new(number, unit), with_unit: false, note: "" }
}

/// In the order of `Row::ALL`.
fn settings(gpu: Option<&Gpu>) -> [Setting; Row::ALL.len()] {
    let last = "last applied by nvoc, which cannot read it back";
    let (lock, note) = match gpu.map(|g| g.gpu_clock_lock.as_ref()) {
        Some(Some(ClockLock::Locked { min_mhz, max_mhz })) => {
            (Value::new(Some(format!("{min_mhz}–{max_mhz}")), "MHz"), last)
        }
        Some(Some(ClockLock::Unlocked)) => (Value::new(Some("Unlocked".into()), ""), last),
        Some(Some(ClockLock::Unknown) | None) => {
            (Value::new(None, ""), "nvoc has no record of a lock and cannot read it")
        }
        None => (Value::new(None, ""), ""),
    };
    [
        offset("Core offset", gpu.and_then(|g| g.gpu_offset_mhz), "MHz"),
        offset("Memory offset", gpu.and_then(|g| g.mem_offset_mhz), "MHz"),
        Setting {
            label: "Power limit",
            value: Value::new(gpu.and_then(|g| g.power_limit_w).map(|w| w.to_string()), "W"),
            // The control has the percentage.
            with_unit: true,
            note: "",
        },
        Setting { label: "Clock lock", value: lock, with_unit: false, note },
        offset("XBAR offset", gpu.and_then(|g| g.xbar_offset_mhz), "MHz"),
        offset("XBAR voltage", gpu.and_then(|g| g.xbar_msvdd_offset_mv), "mV"),
        offset("SYS offset", gpu.and_then(|g| g.sys_offset_mhz), "MHz"),
        offset("SYS voltage", gpu.and_then(|g| g.sys_msvdd_offset_mv), "mV"),
    ]
}

#[derive(Debug, Clone, PartialEq)]
pub struct Choice {
    pub id: GpuId,
    pub label: String,
}

/// What goes on right now. It has one line, so the most important comes first.
#[derive(Debug, Clone, PartialEq)]
pub struct Status {
    pub severity: Severity,
    /// Whether it ends by itself.
    pub busy: bool,
    pub text: String,
    /// The same without anything that counts, to be announced once.
    pub spoken: String,
}

/// From harmless to bad.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Success,
    Info,
    Warning,
    Error,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    pub severity: Severity,
    pub title: String,
    pub detail: String,
}

impl Message {
    pub(super) fn new(
        severity: Severity,
        title: impl Into<String>,
        detail: impl Into<String>,
    ) -> Self {
        Self { severity, title: title.into(), detail: detail.into() }
    }

    pub(super) fn failed(error: &Error) -> Self {
        let title = match error {
            Error::Missing(_) => "nvoc was not found",
            Error::Io(_) => "nvoc could not be started",
            Error::TimedOut(_) | Error::Stuck => "nvoc does not answer",
            Error::Usage(_) => "This nvoc is too old",
            Error::Failed(_) => "nvoc could not read the GPUs",
            Error::Parse(_) => "The output of nvoc could not be understood",
        };
        let detail = match error {
            Error::Missing(_) => format!("{error} Install nvoc to see your GPUs here."),
            Error::Usage(text) => sentence(&format!("It cannot report readings as JSON: {text}")),
            Error::Parse(e) => format!("This may be another program or version ({e})."),
            Error::Failed(text) => sentence(&format!("nvoc: {text}")),
            _ => sentence(&error.to_string()),
        };
        Self::new(Severity::Error, title, detail)
    }
}

impl Monitor {
    pub fn driver(&self) -> Option<&str> {
        match &self.reading {
            Reading::Current { driver } => driver.as_deref(),
            _ => None,
        }
    }

    /// The GPUs to pick from. The selected one stays, also when it is gone.
    pub fn choices(&self) -> Vec<Choice> {
        let selectable = |t: &&super::Tracked| !t.gone() || Some(&t.id) == self.selected();
        let choice = |t: &super::Tracked| Choice { id: t.id.clone(), label: t.label() };
        self.gpus.iter().filter(selectable).map(choice).collect()
    }

    pub fn value(&self, metric: Metric) -> Value {
        Value::new(self.gpu().and_then(|g| metric.read(g)).map(|v| v.to_string()), metric.unit())
    }

    /// What a chart shows, for screen readers.
    pub fn spoken(&self, metric: Metric) -> String {
        let (label, value) = (metric.label(), self.value(metric));
        format!("{label}: {value}. Chart of the last {} seconds.", WINDOW.as_secs())
    }

    /// The rows with what is set now.
    pub fn settings(&self) -> impl Iterator<Item = (Row, Setting)> {
        let shown = self.rows();
        let all = Row::ALL.into_iter().zip(settings(self.gpu()));
        all.filter(move |(row, _)| shown.contains(row))
    }

    /// Why there are no current readings.
    pub fn problem(&self) -> Option<Message> {
        Some(match (&self.reading, self.current().map(|t| &t.state)) {
            (Reading::Waiting, _) => Message::new(Severity::Info, "Reading GPUs…", ""),
            (Reading::Failed(e), _) => Message::failed(e),
            (_, None) => Message::new(
                Severity::Warning,
                "No NVIDIA GPU found",
                "nvoc runs, but the driver lists no GPU.",
            ),
            (_, Some(State::Gone)) => Message::new(
                Severity::Warning,
                "This GPU is gone",
                "nvoc no longer lists it. It is shown again if it comes back.",
            ),
            (_, Some(State::Unreadable(e))) => Message::new(
                Severity::Error,
                "nvoc cannot read this GPU",
                sentence(&format!("nvoc: {e}")),
            ),
            (_, Some(State::Read(_))) => return None,
        })
    }

    /// The same in the words of nvoc, to be quoted once it is over.
    pub(super) fn reason(&self) -> Option<String> {
        Some(match (&self.reading, &self.current()?.state) {
            (Reading::Failed(e), _) => {
                let Message { title, detail, .. } = Message::failed(e);
                format!("{title}. {detail}")
            }
            (_, State::Gone) => "nvoc did not list this GPU.".into(),
            (_, State::Unreadable(_)) => self.problem()?.detail,
            (_, State::Read(_)) => return None,
        })
    }

    /// Without a word where the placeholder says it all.
    pub fn status(&self, now: Duration) -> Option<Status> {
        if let Some((text, spoken)) = self.waiting(now) {
            return Some(Status { severity: Severity::Info, busy: true, text, spoken });
        }
        let seen = self.current()?.seen;
        let (message, age) = match self.problem() {
            Some(problem) => {
                let age = span(now.saturating_sub(seen?).as_secs());
                (problem, format!(" Last reading {age} ago."))
            }
            None => (self.notice()?, String::new()),
        };
        let Message { severity, title, detail } = message;
        let tell = |age: &str| format!("{title}.{age} {detail}").trim_end().into();
        Some(Status { severity, busy: false, text: tell(&age), spoken: tell("") })
    }

    /// Why settings cannot be changed although the readings work. While they do not, `problem`
    /// says what matters.
    pub fn notice(&self) -> Option<Message> {
        self.gpu()?;
        if self.target().is_none() {
            return Some(Message::new(
                Severity::Warning,
                "The settings of this GPU cannot be changed",
                "nvoc gives no UUID for it, so a change could reach another GPU.",
            ));
        }
        match &self.support {
            Support::Known(c) if c.has("apply.json") && !can_write(c) => Some(Message::new(
                Severity::Info,
                "This nvoc cannot reset settings",
                "To reset a GPU here, update nvoc.",
            )),
            Support::Known(c) if !can_write(c) => Some(Self::update_needed()),
            Support::Old => Some(Self::update_needed()),
            Support::Failed(e) => {
                let Message { title, detail, .. } = Message::failed(e);
                Some(Message::new(
                    Severity::Warning,
                    "Could not check what this nvoc supports",
                    format!("{title}. {detail}"),
                ))
            }
            Support::Unchecked | Support::Known(_) => None,
        }
    }

    fn update_needed() -> Message {
        Message::new(
            Severity::Info,
            "This nvoc cannot change settings",
            "Readings still work. To change settings, update nvoc.",
        )
    }
}

/// "a, b and c".
pub(super) fn listed(all: &[impl AsRef<str>]) -> String {
    let all: Vec<_> = all.iter().map(AsRef::as_ref).collect();
    match &all[..] {
        [rest @ .., last] if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => all.concat(),
    }
}

pub(super) fn sentence(text: &str) -> String {
    if text.ends_with(['.', '!', '?']) { text.into() } else { format!("{text}.") }
}

pub(super) fn span(secs: u64) -> String {
    match secs {
        0..60 => format!("{secs} s"),
        60..3600 => format!("{} min", secs / 60),
        _ => format!("{} h", secs / 3600),
    }
}
