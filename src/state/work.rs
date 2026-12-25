//! Previews, writes and what came of them.

use std::time::Duration;

use super::{
    GpuId, Message, Monitor, Severity, State, Support,
    edit::{EXPERIMENTAL, Field, Row, signed},
    experimental::NAME,
    log::What,
    text::sentence,
};
use crate::nvoc::{
    Action, Change, ClockLock, Ending, Error, ErrorKind, Fate, Fated, Gpu, Outcome, Preview, Sent,
    Setting, Settings, Target,
};

/// When waiting is long enough to say so.
const SLOW: Duration = Duration::from_secs(10);
const BEHIND: &str = "The password prompt may be behind another window.";

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Act {
    Preview,
    Apply,
    Reset,
}

impl Act {
    /// What its button says.
    pub fn label(self) -> &'static str {
        match self {
            Self::Reset => "Reset…",
            _ => self.name(),
        }
    }

    /// The same with the number of settings that change.
    pub fn counted(self, count: usize) -> String {
        match count {
            0 => self.label().into(),
            1 => format!("{} 1 change", self.label()),
            _ => format!("{} {count} changes", self.label()),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Preview => "Preview",
            Self::Apply => "Apply",
            Self::Reset => "Reset",
        }
    }
}

/// What a press of a button leads to.
#[derive(Debug, Clone, PartialEq)]
pub enum Press {
    Start(Target),
    /// Only a yes to this may start it.
    Ask(Question),
}

/// What to run for an act. Only `Write` can reach the GPU.
#[derive(Debug, Clone, PartialEq)]
pub enum Job {
    Preview(Preview),
    Write(Change),
}

/// What a preview or write is about.
#[derive(Debug)]
struct About {
    act: Act,
    /// What was sent.
    change: Change,
    /// The name of the GPU, in case it is not listed any more.
    name: String,
    /// Settings for which nvoc reports no limits.
    unlimited: Vec<Setting>,
    /// The voltages that were not 0 before.
    volts: Vec<Setting>,
}

#[derive(Debug)]
enum Phase {
    Running,
    /// nvoc is done, and the next reading shows what the GPU is set to now.
    Reading(Ending),
}

/// The one preview or write in progress.
#[derive(Debug)]
pub(super) struct Work {
    about: About,
    started: Duration,
    phase: Phase,
}

/// A preview or write that ended.
#[derive(Debug)]
pub(super) struct Done {
    about: About,
    ending: Ending,
    /// Whether the GPU could be read after a write.
    read: bool,
    /// Whether Apply would not send any more what a preview is about.
    stale: bool,
    /// Whether a later reset made up for what is not known about this.
    settled: bool,
}

impl Done {
    fn new(about: About, mut ending: Ending, read: bool) -> Self {
        // A voltage that nvoc cannot write only matters if there was one.
        if let Outcome::Reported { settings, .. } = &mut ending.outcome {
            settings.retain(|s| s.fate != Fate::Unlisted || about.volts.contains(&s.setting));
        }
        Self { about, ending, read, stale: false, settled: false }
    }

    /// `now` is what Apply would send.
    pub(super) fn compare(&mut self, now: Option<Settings>) {
        let previewed = matches!(self.ending.outcome, Outcome::Reported { .. });
        let same = now.is_some_and(|now| Action::Apply(now) == self.about.change.action);
        self.stale = self.about.act == Act::Preview && previewed && !same;
    }

    /// What found the GPU busy, and what it would have sent.
    pub(super) fn busy(&self) -> Option<(Act, &Change)> {
        matches!(self.ending.outcome, Outcome::Refused { kind: ErrorKind::Busy, .. })
            .then_some((self.about.act, &self.about.change))
    }

    /// Whether nobody knows what a write did to the GPU.
    pub(super) fn unsure(&self) -> bool {
        !self.settled
            && self.about.act != Act::Preview
            && match &self.ending.outcome {
                Outcome::Unknown(_) => true,
                Outcome::Reported { settings, .. } => settings.iter().any(is_unsure),
                _ => false,
            }
    }

    /// After a full reset. The ordinary one leaves the experimental offsets alone.
    pub(super) fn settle(&mut self, experimental: bool) {
        self.settled |= experimental || !self.about.change.action.is_experimental();
    }

    /// Whether every setting is known to be reset.
    fn is_full_reset(&self) -> bool {
        let applied = |s: &Fated| matches!(s.fate, Fate::Applied { .. });
        self.about.act == Act::Reset
            && matches!(&self.ending.outcome, Outcome::Reported { settings, problem: None }
                if !settings.is_empty() && settings.iter().all(applied))
    }
}

/// Whether nobody knows what became of it.
fn is_unsure(fated: &Fated) -> bool {
    matches!(fated.fate, Fate::Unreported | Fate::Doubtful(_))
}

/// One setting in a report.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub severity: Severity,
    pub text: String,
}

/// What a message in the list says.
#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    pub message: Message,
    pub lines: Vec<Line>,
    /// Whether it is a preview that is out of date.
    pub stale: bool,
    /// Whether it is not known what the GPU is set to now.
    pub unsure: bool,
}

impl From<Message> for Report {
    fn from(message: Message) -> Self {
        Self { message, lines: vec![], stale: false, unsure: false }
    }
}

impl Report {
    pub(super) fn spoken(&self) -> String {
        let Message { title, detail, .. } = &self.message;
        let texts = [title, detail].into_iter().chain(self.lines.iter().map(|l| &l.text));
        texts.filter(|t| !t.is_empty()).map(|t| sentence(t)).collect::<Vec<_>>().join(" ")
    }
}

/// Asked before a reset, and before closing during a write.
#[derive(Debug, Clone, PartialEq)]
pub struct Question {
    pub target: Target,
    pub title: String,
    pub detail: String,
    /// Whether a reset that it is about also clears the experimental offsets.
    pub experimental: bool,
}

impl Monitor {
    /// The selected GPU, if the latest reading has its UUID. Nothing else is ever written to.
    pub fn target(&self) -> Option<Target> {
        Target::new(self.gpu()?.uuid.as_deref()?)
    }

    fn supports(&self, feature: &str) -> bool {
        matches!(&self.support, Support::Known(c) if c.has(feature))
    }

    /// Why nothing can be edited or applied right now.
    pub fn blocked(&self) -> Option<&'static str> {
        if self.work.is_some() {
            return Some("Wait until nvoc is done.");
        }
        if self.gpu().is_none() {
            return Some("There is no current reading.");
        }
        if self.target().is_none() {
            return Some("nvoc gives no UUID for this GPU.");
        }
        match &self.support {
            _ if self.supports("apply.json") => None,
            Support::Unchecked => Some("Checking what this nvoc supports…"),
            Support::Failed(_) => Some("It is not known what this nvoc supports."),
            Support::Old | Support::Known(_) => Some("This nvoc is too old to change settings."),
        }
    }

    pub fn can_discard(&self) -> bool {
        self.blocked().is_none() && self.edits().is_some_and(|e| !e.is_empty())
    }

    pub fn can(&self, act: Act) -> bool {
        self.change(act).is_some()
    }

    pub(super) fn change(&self, act: Act) -> Option<Change> {
        if self.work.is_some() {
            return None;
        }
        let (gpu, target) = (self.gpu()?, self.target()?);
        let action = match act {
            Act::Reset => {
                let experimental = self.experimental();
                self.supports("reset.json").then_some(Action::Reset { experimental })?
            }
            Act::Preview | Act::Apply => {
                let edits = self.edits().filter(|e| !e.is_empty() && self.blocked().is_none())?;
                Action::Apply(edits.settings(gpu).ok()?)
            }
        };
        // There are no such edits while it is off, but nothing may depend on that.
        let allowed = match &action {
            Action::Apply(s) if s.has_voltage() && !self.shows(Field::XbarVolts) => false,
            _ => self.experimental() || !action.is_experimental(),
        };
        allowed.then_some(Change { target, action })
    }

    /// A reset always asks first, also when it is tried again: there may be new edits by then.
    pub fn press(&self, act: Act) -> Option<Press> {
        match act {
            Act::Reset => self.reset_question().map(Press::Ask),
            Act::Preview | Act::Apply => self.change(act).map(|c| Press::Start(c.target)),
        }
    }

    /// After a yes to the question about a reset. Starts exactly what that said, or nothing.
    pub fn begin_reset(&mut self, asked: &Question, now: Duration) -> Option<Job> {
        (asked.experimental == self.experimental())
            .then(|| self.begin(Act::Reset, &asked.target, now))?
    }

    /// Starts a preview or write of the GPU it was meant for, unless there is one already. The
    /// caller runs the job and reports to `finish`.
    pub fn begin(&mut self, act: Act, meant: &Target, now: Duration) -> Option<Job> {
        let change = self.change(act).filter(|c| c.target == *meant)?;
        let gpu = self.gpu()?;
        let about = About {
            act,
            change: change.clone(),
            name: self.current()?.name().into(),
            unlimited: [
                (Setting::GpuClocks, Field::MaxClock),
                (Setting::GpuOffset, Field::Core),
                (Setting::MemOffset, Field::Memory),
                (Setting::PowerLimit, Field::Power),
                (Setting::XbarOffset, Field::Xbar),
                (Setting::SysOffset, Field::Sys),
            ]
            .into_iter()
            .filter(|(_, field)| field.range(gpu).is_none())
            .map(|(setting, _)| setting)
            .collect(),
            volts: [
                (Setting::XbarMsvdd, gpu.xbar_msvdd_offset_mv),
                (Setting::SysMsvdd, gpu.sys_msvdd_offset_mv),
            ]
            .into_iter()
            .filter(|(_, value)| value.is_some_and(|v| v != 0.))
            .map(|(setting, _)| setting)
            .collect(),
        };
        self.work = Some(Work { about, started: now, phase: Phase::Running });
        Some(match act {
            Act::Preview => Job::Preview(Preview(change)),
            Act::Apply | Act::Reset => Job::Write(change),
        })
    }

    /// After a write, the caller must take a new reading, which then ends the work. A reading
    /// from before must not arrive any more.
    pub fn finish(&mut self, ending: Ending) {
        match self.work.take() {
            Some(Work { about, .. }) if about.act == Act::Preview => {
                self.post_done(Done::new(about, ending, true));
                self.settle_previews();
            }
            Some(work) => self.work = Some(Work { phase: Phase::Reading(ending), ..work }),
            None => {}
        }
    }

    pub fn finish_preview(&mut self, result: Result<Ending, Error>) {
        self.finish(result.unwrap_or_else(|e| {
            let Message { title, detail, .. } = Message::failed(&e);
            Ending::not_started(format!("{title}. {detail}"))
        }));
    }

    /// The first reading after a write.
    pub(super) fn settle_work(&mut self) {
        let Some(work) = self.work.take_if(|w| matches!(w.phase, Phase::Reading(_))) else {
            return;
        };
        let Work { phase: Phase::Reading(ending), about, .. } = work else { return };
        if let Some(edits) = self.edits.get_mut(about.change.target.uuid()) {
            edits.drop(&applied(&ending.outcome));
        }
        let read = self.reads(&about.change.target);
        self.post_done(Done::new(about, ending, read));
    }

    fn post_done(&mut self, done: Done) {
        let id = GpuId::Uuid(done.about.change.target.uuid().into());
        if done.is_full_reset() {
            self.settle_unsure(&id, done.about.change.action.is_experimental());
        }
        self.post(Some(id), done.about.name.clone(), What::Done(done));
    }

    fn reads(&self, target: &Target) -> bool {
        let read = |t: &super::Tracked| match &t.state {
            State::Read(gpu) => gpu.uuid.as_deref() == Some(target.uuid()),
            _ => false,
        };
        matches!(self.reading, super::Reading::Current { .. }) && self.gpus.iter().any(read)
    }

    /// The question before the window closes. Without it, nobody would see how a write ends.
    pub fn closing_question(&self) -> Option<Question> {
        let work = self.work.as_ref()?;
        (work.about.act != Act::Preview && matches!(work.phase, Phase::Running)).then(|| Question {
            target: work.about.change.target.clone(),
            title: "nvoc is not done yet".into(),
            detail: "Closing the window cancels an open password prompt. Once the password was \
                     accepted, it does not stop nvoc, but you will not see the result."
                .into(),
            experimental: false,
        })
    }

    /// What to wait for, and the same without the seconds.
    pub(super) fn waiting(&self, now: Duration) -> Option<(String, String)> {
        let work = self.work.as_ref()?;
        let waited = now.saturating_sub(work.started);
        let text = match (&work.phase, work.about.act) {
            (Phase::Reading(_), _) => "Reading the GPU again…",
            (_, Act::Preview) => "Asking nvoc what would change…",
            _ if waited < SLOW => "Waiting for the password or for nvoc…",
            _ => {
                let text = format!("Still waiting ({} s). {BEHIND}", waited.as_secs());
                return Some((text, format!("Still waiting. {BEHIND}")));
            }
        };
        Some((text.into(), text.into()))
    }

    /// The state of the edits in a few words, or why there are none, unless the notice says it.
    /// Names what matters for Apply, since the row it is about may be out of view. There is room
    /// for about 60 characters. The Apply button says how many there are.
    pub fn summary(&self) -> String {
        if let Some(reason) = self.blocked() {
            return if self.notice().is_some() { String::new() } else { reason.into() };
        }
        let Some((edits, gpu)) = self.edits().filter(|e| !e.is_empty()).zip(self.gpu()) else {
            return "No changes.".into();
        };
        if let Some(wrong) = edits.wrong(gpu) {
            return format!("Correct the {wrong} first.");
        }
        match gpu.gpu_clock_lock {
            _ if !edits.lacks_lock(gpu) => "",
            Some(ClockLock::Locked { .. }) => "The clock lock is not sent.",
            _ => "No clock lock is sent.",
        }
        .into()
    }

    /// The same for screen readers, with what the Apply button and the rows say.
    pub fn spoken_summary(&self) -> String {
        let summary = self.summary();
        let changes = match self.count() {
            0 if self.can(Act::Apply) => "Apply sends only what is set already.".into(),
            0 => return summary,
            1 => "1 change, not applied.".into(),
            n => format!("{n} changes, not applied."),
        };
        format!("{changes} {summary}").trim_end().into()
    }

    /// How many settings Apply would change now. It may send others that are set already.
    pub fn count(&self) -> usize {
        let changes = |row: &&Row| row.fields().iter().any(|&f| self.differs(f));
        if self.can(Act::Apply) { Row::ALL.iter().filter(changes).count() } else { 0 }
    }

    pub(super) fn label_of(&self, target: &Target) -> Option<String> {
        let id = GpuId::Uuid(target.uuid().into());
        self.gpus.iter().find(|t| t.id == id).map(|t| t.label())
    }

    pub fn reset_question(&self) -> Option<Question> {
        let Change { target, action } = self.change(Act::Reset)?;
        let experimental = action.is_experimental();
        let edits = if self.edits().is_some_and(|e| !e.is_empty()) {
            " Your changes that are not applied are dropped for each setting that nvoc reports as \
             reset."
        } else {
            ""
        };
        let extras = Extras { gpu: self.gpu()?, limited: !self.lacks_voltages() };
        Some(Question {
            title: format!("Reset {}?", self.current()?.label()),
            detail: if experimental {
                format!("{}{edits}", extras.cleared())
            } else {
                let how = match self.lacks_experimental() {
                    true => "update nvoc".into(),
                    false => format!("switch on {NAME}"),
                };
                format!(
                    "This clears the locked clocks, the core and memory offsets and the power \
                     limit of this GPU.{}{edits}",
                    extras.kept(&how)
                )
            },
            target,
            experimental,
        })
    }
}

/// "XBAR", "SYS" or both, for those fields that are so.
fn domains(fields: [Field; 2], so: impl Fn(Field) -> bool) -> Option<&'static str> {
    match fields.map(so) {
        [true, true] => Some("XBAR and SYS"),
        [true, false] => Some("XBAR"),
        [false, true] => Some("SYS"),
        [false, false] => None,
    }
}

const OFFSETS: [Field; 2] = [Field::Xbar, Field::Sys];
const VOLTAGES: [Field; 2] = [Field::XbarVolts, Field::SysVolts];

/// What a reset has to do with the experimental settings of a GPU, as far as the reading tells.
struct Extras<'a> {
    gpu: &'a Gpu,
    /// Whether a voltage without limits is one that nvoc cannot write.
    limited: bool,
}

impl Extras<'_> {
    fn is_read(&self, field: Field) -> bool {
        field.current(self.gpu).is_some()
    }

    fn can_clear(&self, field: Field) -> bool {
        let fixed = self.limited && field.is_voltage() && field.range(self.gpu).is_none();
        self.is_read(field) && !fixed
    }

    /// Those that are not 0 and can be cleared, or not.
    fn set(&self, clearable: bool) -> Vec<String> {
        let set = EXPERIMENTAL.into_iter().filter(|&f| self.can_clear(f) == clearable);
        set.filter_map(|field| {
            let value = field.current(self.gpu).filter(|&v| v != 0.)?;
            Some(format!("{} ({} {})", field.name(), signed(value), field.unit()))
        })
        .collect()
    }

    fn fixed(&self) -> String {
        match &self.set(false)[..] {
            [] => String::new(),
            all => format!(" nvoc cannot change the {} on this card.", all.join(" and the ")),
        }
    }

    /// For a reset that includes them.
    fn cleared(&self) -> String {
        let plural = |domains: &str| if domains.contains("and") { "s" } else { "" };
        let mut all: Vec<String> =
            ["the locked clocks", "the core and memory offsets", "the power limit"]
                .map(Into::into)
                .into();
        let offsets = domains(OFFSETS, |f| self.can_clear(f));
        all.extend(offsets.map(|d| format!("the {d} offset{}", plural(d))));
        let voltages = domains(VOLTAGES, |f| self.can_clear(f));
        all.extend(voltages.map(|d| format!("the {d} voltage{}", plural(d))));
        let last = all.pop().unwrap_or_default();
        let unread = domains(OFFSETS, |f| !self.is_read(f)).map(|d| {
            let it = if d.contains("and") { "them" } else { "it" };
            format!(
                " nvoc cannot read the {d} offset{} and may not be able to clear {it}. For an \
                 ordinary reset, switch off {NAME}.",
                plural(d)
            )
        });
        let unread = unread.unwrap_or_default();
        format!("This clears {} and {last}.{}{unread}", all.join(", "), self.fixed())
    }

    /// For an ordinary reset, which leaves them set. `how` they can be cleared.
    fn kept(&self, how: &str) -> String {
        let unread = OFFSETS.into_iter().any(|f| !self.is_read(f));
        let kept = match &self.set(true)[..] {
            [] if unread => " XBAR and SYS settings are not touched.".into(),
            [] => String::new(),
            [one] => {
                let other = if unread {
                    " Other XBAR and SYS settings are not touched either."
                } else {
                    ""
                };
                format!(" The {one} stays as it is. To clear it too, {how}.{other}")
            }
            [rest @ .., last] => format!(
                " The {} and {last} stay as they are. To clear them too, {how}.",
                rest.join(", ")
            ),
        };
        kept + &self.fixed()
    }
}

/// The fields whose edits are done.
fn applied(outcome: &Outcome) -> Vec<Field> {
    let Outcome::Reported { settings, .. } = outcome else { return vec![] };
    let done = settings.iter().filter(|s| matches!(s.fate, Fate::Applied { .. }));
    done.flat_map(|s| match s.setting {
        Setting::GpuClocks => &[Field::MinClock, Field::MaxClock][..],
        Setting::GpuOffset => &[Field::Core],
        Setting::MemOffset => &[Field::Memory],
        Setting::PowerLimit => &[Field::Power],
        Setting::XbarOffset => &[Field::Xbar],
        Setting::SysOffset => &[Field::Sys],
        Setting::XbarMsvdd => &[Field::XbarVolts],
        Setting::SysMsvdd => &[Field::SysVolts],
        Setting::MemClocks | Setting::Unknown => &[],
    })
    .copied()
    .collect()
}

impl Done {
    /// Stays in the list whatever is edited, loaded or applied next, so it speaks only of the GPU
    /// and of what happened. The controls and the summary show what became of the edits.
    pub(super) fn tell(&self, label: &str) -> Report {
        let Self { about, ending, read, stale, .. } = self;
        let act = about.act;
        let (mut message, lines) = match &ending.outcome {
            Outcome::Reported { settings, problem } => reported(about, label, settings, problem),
            Outcome::Refused { kind, error } => (refused(act, label, *kind, error), vec![]),
            Outcome::Unknown(why) => (unknown(act, label, why, *read), vec![]),
            Outcome::Rejected(said) => (rejected(act, label, said.as_deref()), vec![]),
            Outcome::Dismissed => (dismissed(act, label), vec![]),
            Outcome::Denied(said) => (denied(act, label, said.as_deref()), vec![]),
            Outcome::NotStarted(why) => (not_started(act, label, why), vec![]),
        };
        if !read && !matches!(ending.outcome, Outcome::Unknown(_)) {
            message.detail =
                format!("{} The GPU could not be read afterwards.", message.detail.trim());
        }
        for warning in &ending.warnings {
            message.detail = format!("{} {}", message.detail.trim(), sentence(warning));
            message.severity = message.severity.max(Severity::Warning);
        }
        if *stale {
            message.title = format!("Out of date: {}", message.title);
            message.detail = format!("Apply would no longer send this. {}", message.detail);
        }
        message.detail = message.detail.trim().into();
        Report { message, lines, stale: *stale, unsure: self.unsure() }
    }
}

/// For everything that left the GPU alone.
fn unchanged(label: &str) -> String {
    format!("Nothing was changed on {label}.")
}

fn failed(act: Act, why: &str) -> String {
    format!("{} failed: {why}", act.name())
}

fn refused(act: Act, label: &str, kind: ErrorKind, error: &str) -> Message {
    let why = match kind {
        ErrorKind::Busy => "the GPU was busy",
        ErrorKind::Permission => "nvoc was not allowed to do this",
        ErrorKind::Driver => "nvoc could not use the NVIDIA driver",
        ErrorKind::Device => "nvoc could not reach the GPU",
        ErrorKind::Unsupported => "nvoc did not support the GPU",
        ErrorKind::Lock => "nvoc could not reserve the GPU",
        ErrorKind::Other => "nvoc refused it",
    };
    let severity = if kind == ErrorKind::Busy { Severity::Warning } else { Severity::Error };
    let detail = format!("{} {}", unchanged(label), quote("nvoc", Some(error)));
    Message::new(severity, failed(act, why), detail)
}

fn rejected(act: Act, label: &str, said: Option<&str>) -> Message {
    let detail =
        format!("{} nvoc may be too old or too new. {}", unchanged(label), quote("nvoc", said));
    Message::new(Severity::Error, failed(act, "nvoc did not know the command"), detail)
}

fn dismissed(act: Act, label: &str) -> Message {
    let title = format!("{} cancelled: the password prompt was closed", act.name());
    Message::new(Severity::Info, title, unchanged(label))
}

fn denied(act: Act, label: &str, said: Option<&str>) -> Message {
    let detail = format!(
        "{} The password was wrong, this user may not do this, or no polkit authentication agent \
         was running. Sway does not start one by itself. {}",
        unchanged(label),
        quote("pkexec", said)
    );
    Message::new(Severity::Error, failed(act, "not authorized"), detail)
}

fn not_started(act: Act, label: &str, why: &str) -> Message {
    let title = match act {
        Act::Preview => NO_PREVIEW.into(),
        _ => failed(act, "nvoc could not be started"),
    };
    Message::new(Severity::Error, title, format!("{} {}", unchanged(label), sentence(why)))
}

fn unknown(act: Act, label: &str, why: &str, read: bool) -> Message {
    let why = format!("nvoc gave no usable result. {}", sentence(why));
    if act == Act::Preview {
        let detail = format!("{} {why}", unchanged(label));
        return Message::new(Severity::Error, NO_PREVIEW, detail);
    }
    let now = if read {
        "The GPU was read again afterwards."
    } else {
        "The GPU could not be read afterwards either."
    };
    let title = format!("It is not known what {} changed on {label}", act.name());
    Message::new(Severity::Error, title, format!("{why} {now}"))
}

const NO_PREVIEW: &str = "The preview did not work";

fn quote(program: &str, said: Option<&str>) -> String {
    said.map(|s| sentence(&format!("{program}: {s}"))).unwrap_or_default()
}

fn reported(
    about: &About,
    label: &str,
    settings: &[Fated],
    problem: &Option<String>,
) -> (Message, Vec<Line>) {
    let act = about.act;
    let done = |s: &&Fated| matches!(s.fate, Fate::Applied { .. } | Fate::Preview { .. });
    let count = settings.iter().filter(done).count();
    let doubt = settings.iter().any(is_unsure);
    let (severity, title) = match (act, count) {
        (_, n) if n == settings.len() && problem.is_some() => {
            (Severity::Warning, format!("{} ended with a problem on {label}", act.name()))
        }
        (Act::Preview, n) if n == settings.len() => {
            (Severity::Info, format!("Preview for {label}. Nothing was changed."))
        }
        (Act::Preview, _) => {
            (Severity::Error, format!("Preview for {label}: not all of this would have worked"))
        }
        (Act::Apply, n) if n == settings.len() => {
            (Severity::Success, format!("Applied to {label}"))
        }
        (_, 0) if doubt => {
            (Severity::Error, format!("It is not known what {} changed on {label}", act.name()))
        }
        (Act::Apply, _) if doubt => {
            (Severity::Error, format!("Only a part is known to be applied to {label}"))
        }
        (Act::Reset, _) if doubt => {
            (Severity::Error, format!("Only a part of {label} is known to be reset"))
        }
        (Act::Apply, 0) => (Severity::Error, format!("Nothing was applied to {label}")),
        (Act::Apply, _) => (Severity::Error, format!("Only a part was applied to {label}")),
        (Act::Reset, n) if n == settings.len() => (Severity::Success, format!("{label} was reset")),
        (Act::Reset, 0) => (Severity::Error, format!("{label} was not reset")),
        (Act::Reset, _) => (Severity::Error, format!("Only a part of {label} was reset")),
    };
    let detail = problem.as_deref().map(sentence).unwrap_or_default();
    (Message::new(severity, title, detail), settings.iter().map(|s| line(about, s)).collect())
}

fn line(about: &About, fated: &Fated) -> Line {
    let act = about.act;
    let label = match fated.setting {
        Setting::GpuClocks => "Clock lock",
        Setting::MemClocks => "Memory clocks",
        Setting::GpuOffset => "Core offset",
        Setting::MemOffset => "Memory offset",
        Setting::PowerLimit => "Power limit",
        Setting::XbarOffset => "XBAR offset",
        Setting::SysOffset => "SYS offset",
        Setting::XbarMsvdd => "XBAR voltage",
        Setting::SysMsvdd => "SYS voltage",
        Setting::Unknown => "Unknown setting",
    };
    let asked = match fated.sent {
        Sent::Clocks(min, max) => format!("{min} to {max} MHz"),
        Sent::Offset(mhz) => format!("{} MHz", signed(mhz)),
        Sent::Percent(percent) => format!("{percent}%"),
        Sent::Millivolts(mv) => format!("{} mV", signed(mv)),
        Sent::Default => "unlocked".into(),
    };
    // The watts are what the percentage became.
    let with = |watts: &Option<f64>| match watts {
        Some(watts) => format!("{asked}, which is {watts} W"),
        None => asked.clone(),
    };
    let (severity, text) = match &fated.fate {
        Fate::Applied { .. } if fated.sent == Sent::Default => (Severity::Success, asked),
        Fate::Applied { watts } => {
            let done = if act == Act::Reset { "reset to" } else { "applied" };
            (Severity::Success, format!("{done} {}", with(watts)))
        }
        Fate::Preview { watts: None } if about.unlimited.contains(&fated.setting) => (
            Severity::Info,
            format!("{asked} would be sent. nvoc did not check it against the card's limits"),
        ),
        Fate::Preview { watts } => (Severity::Info, format!("would become {}", with(watts))),
        Fate::Failed(error) | Fate::Doubtful(error) => {
            (Severity::Error, format!("{asked} failed: {error}"))
        }
        Fate::Unlisted => (Severity::Warning, "not reset by nvoc".into()),
        Fate::Skipped => (Severity::Warning, format!("{asked} skipped after the failure")),
        Fate::Unreported if act == Act::Preview => {
            (Severity::Warning, format!("{asked}, not mentioned by nvoc"))
        }
        Fate::Unreported => {
            (Severity::Warning, format!("{asked}, not known whether it was applied"))
        }
    };
    Line { severity, text: format!("{label}: {text}") }
}
