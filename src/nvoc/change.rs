//! What is sent to nvoc to change a GPU, and what its answer means.

use std::{io, os::unix::process::ExitStatusExt, process::Output};

use serde::Deserialize;

use super::said;

/// The full UUID of one GPU. nvoc's `-d` also takes indices, names, lists and `all`, so nothing
/// else may get there.
#[derive(Debug, Clone, PartialEq)]
pub struct Target(String);

impl Target {
    pub fn new(uuid: &str) -> Option<Self> {
        let body = uuid.strip_prefix("GPU-").or(uuid.strip_prefix("MIG-"))?;
        let plain = body.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
        (plain && !body.is_empty()).then(|| Self(uuid.into()))
    }

    pub fn uuid(&self) -> &str {
        &self.0
    }
}

/// Only what is set here is sent.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Settings {
    pub clocks_mhz: Option<(u32, u32)>,
    pub core_mhz: Option<i32>,
    pub memory_mhz: Option<i32>,
    pub power_percent: Option<u32>,
    pub xbar_mhz: Option<i32>,
    pub xbar_mv: Option<i32>,
    pub sys_mhz: Option<i32>,
    pub sys_mv: Option<i32>,
}

impl Settings {
    /// Whether nvoc needs its experimental interface for this.
    pub fn is_experimental(&self) -> bool {
        self.xbar_mhz.is_some() || self.sys_mhz.is_some() || self.has_voltage()
    }

    pub fn has_voltage(&self) -> bool {
        self.xbar_mv.is_some() || self.sys_mv.is_some()
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Action {
    Apply(Settings),
    Reset {
        /// Also clears XBAR and SYS.
        experimental: bool,
    },
}

impl Action {
    pub fn is_experimental(&self) -> bool {
        match self {
            Self::Apply(settings) => settings.is_experimental(),
            Self::Reset { experimental } => *experimental,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    pub target: Target,
    pub action: Action,
}

/// A change that is only asked about. `Writer` does not take it.
#[derive(Debug, Clone, PartialEq)]
pub struct Preview(pub Change);

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Setting {
    GpuClocks,
    MemClocks,
    GpuOffset,
    MemOffset,
    PowerLimit,
    XbarOffset,
    SysOffset,
    XbarMsvdd,
    SysMsvdd,
    #[serde(other)]
    Unknown,
}

/// The value of one setting, as sent and as nvoc repeats it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Sent {
    Clocks(u32, u32),
    Offset(i32),
    Percent(u32),
    Millivolts(i32),
    /// A reset of a setting without a value.
    Default,
}

/// What an experimental reset clears as well.
const EXPERIMENTAL: [(Setting, Sent); 4] = [
    (Setting::XbarOffset, Sent::Offset(0)),
    (Setting::XbarMsvdd, Sent::Millivolts(0)),
    (Setting::SysOffset, Sent::Offset(0)),
    (Setting::SysMsvdd, Sent::Millivolts(0)),
];

impl Change {
    /// Every value is part of its option, so a negative one is never taken for an option.
    pub fn args(&self, dry_run: bool) -> Vec<String> {
        let mut args = vec!["-d".into(), self.target.0.clone()];
        if let Action::Reset { .. } = self.action {
            args.insert(0, "reset".into());
        }
        if self.action.is_experimental() {
            args.push("--experimental".into());
        }
        match self.action {
            Action::Reset { .. } => {}
            Action::Apply(s) => args.extend(
                [
                    s.clocks_mhz.map(|(min, max)| format!("--clocks={min},{max}")),
                    s.core_mhz.map(|v| format!("--offset={v}")),
                    s.memory_mhz.map(|v| format!("--memory-offset={v}")),
                    s.power_percent.map(|v| format!("--power={v}")),
                    s.xbar_mhz.map(|v| format!("--xbar-offset={v}")),
                    s.xbar_mv.map(|v| format!("--xbar-msvdd-offset={v}")),
                    s.sys_mhz.map(|v| format!("--sys-offset={v}")),
                    s.sys_mv.map(|v| format!("--sys-msvdd-offset={v}")),
                ]
                .into_iter()
                .flatten(),
            ),
        }
        if dry_run {
            args.push("--dry-run".into());
        }
        args.push("--json".into());
        args
    }

    /// Not in the order nvoc works through them, which depends on what is set now.
    fn sent(&self) -> Vec<(Setting, Sent)> {
        match self.action {
            Action::Apply(s) => [
                s.clocks_mhz.map(|(min, max)| (Setting::GpuClocks, Sent::Clocks(min, max))),
                s.core_mhz.map(|v| (Setting::GpuOffset, Sent::Offset(v))),
                s.memory_mhz.map(|v| (Setting::MemOffset, Sent::Offset(v))),
                s.power_percent.map(|v| (Setting::PowerLimit, Sent::Percent(v))),
                s.xbar_mhz.map(|v| (Setting::XbarOffset, Sent::Offset(v))),
                s.xbar_mv.map(|v| (Setting::XbarMsvdd, Sent::Millivolts(v))),
                s.sys_mhz.map(|v| (Setting::SysOffset, Sent::Offset(v))),
                s.sys_mv.map(|v| (Setting::SysMsvdd, Sent::Millivolts(v))),
            ]
            .into_iter()
            .flatten()
            .collect(),
            Action::Reset { experimental } => [
                (Setting::GpuClocks, Sent::Default),
                (Setting::MemClocks, Sent::Default),
                (Setting::GpuOffset, Sent::Offset(0)),
                (Setting::MemOffset, Sent::Offset(0)),
                (Setting::PowerLimit, Sent::Percent(100)),
            ]
            .into_iter()
            .chain(experimental.then_some(EXPERIMENTAL).into_iter().flatten())
            .collect(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    Permission,
    Driver,
    Device,
    Unsupported,
    Busy,
    Lock,
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Status {
    Applied,
    Preview,
    Failed,
    Skipped,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Deserialize)]
struct Document {
    dry_run: bool,
    ok: bool,
    gpus: Vec<GpuEntry>,
    error: Option<String>,
    error_kind: Option<ErrorKind>,
}

#[derive(Debug, Deserialize)]
struct GpuEntry {
    uuid: Option<String>,
    results: Vec<SettingEntry>,
    error: Option<String>,
    error_kind: Option<ErrorKind>,
}

#[derive(Debug, Deserialize)]
struct SettingEntry {
    setting: Setting,
    status: Status,
    requested_mhz: Option<i64>,
    requested_mv: Option<i64>,
    requested_percent: Option<i64>,
    requested_min_mhz: Option<i64>,
    requested_max_mhz: Option<i64>,
    actual_w: Option<f64>,
    error: Option<String>,
}

impl SettingEntry {
    /// Whether nothing speaks against this being about what was sent.
    fn is_about(&self, sent: Sent) -> bool {
        let clocks = (self.requested_min_mhz, self.requested_max_mhz);
        let same = |reported: Option<i64>, sent: i64| reported.is_none_or(|v| v == sent);
        match sent {
            Sent::Clocks(min, max) => same(clocks.0, min.into()) && same(clocks.1, max.into()),
            Sent::Offset(mhz) => same(self.requested_mhz, mhz.into()),
            Sent::Millivolts(mv) => same(self.requested_mv, mv.into()),
            Sent::Percent(percent) => same(self.requested_percent, percent.into()),
            Sent::Default => clocks == (None, None),
        }
    }
}

/// What happened to one setting that was sent.
#[derive(Debug, Clone, PartialEq)]
pub enum Fate {
    /// The watts are the power limit nvoc set, after clamping. Not a reading.
    Applied {
        watts: Option<f64>,
    },
    Preview {
        watts: Option<f64>,
    },
    Failed(String),
    /// It failed, but the GPU may have changed.
    Doubtful(String),
    Skipped,
    /// A voltage that nvoc leaves out of a reset, because it cannot write it on this card.
    Unlisted,
    /// nvoc said nothing usable about it.
    Unreported,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Fated {
    pub setting: Setting,
    pub sent: Sent,
    pub fate: Fate,
}

#[derive(Debug, PartialEq)]
pub enum Outcome {
    /// Every setting that was sent, in the order nvoc worked through them, with those it left out
    /// at the end. And what else it complained about.
    Reported { settings: Vec<Fated>, problem: Option<String> },
    /// nvoc stopped before it changed anything.
    Refused { kind: ErrorKind, error: String },
    /// This nvoc does not know the arguments. Holds what it said.
    Rejected(Option<String>),
    /// The password prompt was closed.
    Dismissed,
    /// Holds what pkexec said.
    Denied(Option<String>),
    /// Nothing was started. Holds the reason.
    NotStarted(String),
    /// Something may have changed. Holds the reason for the doubt.
    Unknown(String),
}

#[derive(Debug, PartialEq)]
pub struct Ending {
    pub outcome: Outcome,
    /// What was on stderr although there was a result.
    pub warnings: Vec<String>,
}

/// From nvoc's argument parser, which runs before anything else.
const REJECTED: i32 = 2;
/// pkexec's own exit codes. nvoc has only 0, 1 and 2.
const DISMISSED: i32 = 126;
const DENIED: i32 = 127;

impl Ending {
    pub fn not_started(why: impl Into<String>) -> Self {
        Self { outcome: Outcome::NotStarted(why.into()), warnings: vec![] }
    }

    pub fn lost(error: io::Error) -> Self {
        let why = format!("It is out of sight: {error}");
        Self { outcome: Outcome::Unknown(why), warnings: vec![] }
    }

    /// The document says what happened, but it is believed only if it is complete, answers this
    /// very change, and the exit code agrees: 0 with `ok`, 1 without. nvoc prints it last, so
    /// anything else means that something went wrong that it does not know about. Then the result
    /// is unknown, even if it lists successes.
    pub fn of(change: &Change, dry_run: bool, out: &Output) -> Self {
        let code = out.status.code();
        let parsed = serde_json::from_slice::<Document>(&out.stdout);
        let reported = parsed.is_ok();
        let silent = out.stdout.trim_ascii().is_empty();
        let ended = || match (code, out.status.signal()) {
            (Some(code), _) => format!("It ended with exit code {code}"),
            (None, Some(signal)) => format!("It was stopped by signal {signal}"),
            (None, None) => "It ended".into(),
        };
        let outcome = match parsed {
            Err(_) if silent && code == Some(REJECTED) => Outcome::Rejected(said(&out.stderr)),
            Err(_) if silent && !dry_run && code == Some(DISMISSED) => Outcome::Dismissed,
            Err(_) if silent && !dry_run && code == Some(DENIED) => {
                Outcome::Denied(said(&out.stderr))
            }
            Err(_) => {
                let what = if silent { "no result" } else { "a result that cannot be understood" };
                let said = said(&out.stderr).map(|s| format!(": {s}")).unwrap_or_default();
                Outcome::Unknown(format!("{}, with {what}{said}", ended()))
            }
            Ok(doc) if doc.dry_run != dry_run => {
                Outcome::Unknown("Its result is for something else".into())
            }
            Ok(doc) if code != Some(if doc.ok { 0 } else { 1 }) => {
                Outcome::Unknown(format!("{}, which does not match its result", ended()))
            }
            Ok(doc) => doc.outcome(change),
        };
        let warnings = if reported { lines(&out.stderr) } else { vec![] };
        Self { outcome, warnings }
    }
}

impl Document {
    fn outcome(self, change: &Change) -> Outcome {
        if self.gpus.is_empty() {
            return refused(self.ok, self.error, self.error_kind);
        }
        // Only one GPU was asked for, so a lone entry without UUID is that one.
        let alone = self.gpus.len() == 1;
        let (mut mine, others): (Vec<_>, Vec<_>) =
            self.gpus.into_iter().partition(|g| match &g.uuid {
                Some(uuid) => *uuid == change.target.0,
                None => alone,
            });
        let (Some(gpu), true) = (mine.pop(), mine.is_empty()) else {
            return Outcome::Unknown("Its result is for another GPU".into());
        };
        if gpu.results.is_empty() && others.is_empty() {
            return refused(self.ok, gpu.error, gpu.error_kind);
        }
        let reset = matches!(change.action, Action::Reset { .. });
        let listed = |setting| gpu.results.iter().any(|r| r.setting == setting);
        let fate = |setting, sent| match setting {
            Setting::XbarMsvdd | Setting::SysMsvdd if reset && !listed(setting) => Fate::Unlisted,
            _ => fate(&gpu.results, self.dry_run, setting, sent),
        };
        let mut settings: Vec<_> = change
            .sent()
            .into_iter()
            .map(|(setting, sent)| Fated { setting, sent, fate: fate(setting, sent) })
            .collect();
        let place = |s: &Fated| gpu.results.iter().position(|r| r.setting == s.setting);
        settings.sort_by_key(|s| place(s).unwrap_or(usize::MAX));
        let explained =
            settings.iter().any(|s| matches!(s.fate, Fate::Failed(_) | Fate::Doubtful(_)));
        let problem = if !others.is_empty() {
            Some("nvoc also reported on another GPU, which it was not asked to change".into())
        } else if let Some(error) = gpu.error.or(self.error) {
            Some(error)
        } else {
            (!self.ok && !explained).then(|| "nvoc reported a failure without a reason".into())
        };
        Outcome::Reported { settings, problem }
    }
}

fn refused(ok: bool, error: Option<String>, kind: Option<ErrorKind>) -> Outcome {
    match error {
        Some(error) if !ok => Outcome::Refused { kind: kind.unwrap_or(ErrorKind::Other), error },
        _ => Outcome::Unknown("Its result lists nothing".into()),
    }
}

/// How nvoc ends an error if the GPU may have changed.
const DOUBT: &str = "the offsets may have been written";

fn fate(results: &[SettingEntry], dry_run: bool, setting: Setting, sent: Sent) -> Fate {
    let mut found = results.iter().filter(|r| r.setting == setting);
    let (Some(entry), None) = (found.next(), found.next()) else { return Fate::Unreported };
    if !entry.is_about(sent) {
        return Fate::Unreported;
    }
    match entry.status {
        Status::Applied if !dry_run => Fate::Applied { watts: entry.actual_w },
        Status::Preview if dry_run => Fate::Preview { watts: entry.actual_w },
        Status::Failed => match entry.error.clone() {
            Some(error) if !dry_run && error.trim_end().ends_with(DOUBT) => Fate::Doubtful(error),
            Some(error) => Fate::Failed(error),
            None => Fate::Failed("nvoc gave no reason".into()),
        },
        Status::Skipped => Fate::Skipped,
        Status::Applied | Status::Preview | Status::Unknown => Fate::Unreported,
    }
}

fn lines(stderr: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(stderr);
    let lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    lines.take(5).map(|l| l.chars().take(300).collect()).collect()
}

#[cfg(test)]
mod tests;
