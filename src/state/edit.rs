//! Edits that nvoc has not been told about yet.

use std::{fmt, num::IntErrorKind, ops::RangeInclusive};

use super::{Brief, GpuId, Monitor, State, track::Track};
use crate::nvoc::{ClockLock, Gpu, Settings};

/// Everything that can be typed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Field {
    Core,
    Memory,
    Power,
    MinClock,
    MaxClock,
    Xbar,
    XbarVolts,
    Sys,
    SysVolts,
}

/// The fields that are only there with the experimental ones switched on.
pub(super) const EXPERIMENTAL: [Field; 4] =
    [Field::Xbar, Field::XbarVolts, Field::Sys, Field::SysVolts];

/// The two halves of the clock lock.
const CLOCKS: [Field; 2] = [Field::MinClock, Field::MaxClock];

impl Field {
    pub const ALL: [Self; 9] = [
        Self::Core,
        Self::Memory,
        Self::Power,
        Self::MinClock,
        Self::MaxClock,
        Self::Xbar,
        Self::XbarVolts,
        Self::Sys,
        Self::SysVolts,
    ];

    pub(super) fn is_experimental(self) -> bool {
        EXPERIMENTAL.contains(&self)
    }

    pub(super) fn is_voltage(self) -> bool {
        matches!(self, Self::XbarVolts | Self::SysVolts)
    }

    /// nvoc writes an experimental value only if it can read it and its limits.
    pub(super) fn is_known(self, gpu: &Gpu) -> bool {
        !self.is_experimental() || (self.current(gpu).is_some() && self.range(gpu).is_some())
    }

    /// Said about one that is not known.
    fn why_fixed(self, gpu: &Gpu) -> &'static str {
        match self {
            _ if !self.is_voltage() => "nvoc cannot read this offset, so it cannot be changed.",
            _ if self.range(gpu).is_none() => "nvoc cannot change this voltage on this card.",
            _ => "nvoc cannot read this voltage, so it cannot be changed.",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Core => "Core offset",
            Self::Memory => "Memory offset",
            Self::Power => "Power limit",
            Self::MinClock => "Lowest core clock",
            Self::MaxClock => "Highest core clock",
            Self::Xbar => "XBAR offset",
            Self::XbarVolts => "XBAR voltage",
            Self::Sys => "SYS offset",
            Self::SysVolts => "SYS voltage",
        }
    }

    /// The label inside a sentence.
    pub(super) fn name(self) -> String {
        if self.is_experimental() { self.label().into() } else { self.label().to_lowercase() }
    }

    pub fn unit(self) -> &'static str {
        match self {
            Self::Power => "%",
            Self::XbarVolts | Self::SysVolts => "mV",
            _ => "MHz",
        }
    }

    fn step(self) -> f64 {
        match self {
            Self::Power => 1.,
            // Their limits are close to each other.
            Self::XbarVolts | Self::SysVolts => 5.,
            _ => 10.,
        }
    }

    /// What the reading says, as the number to show for it. Only the experimental ones can be
    /// fractional, and nvoc takes no such number. The power limit can lie between two percentages,
    /// so ask `is_now` whether something is set.
    pub(super) fn current(self, gpu: &Gpu) -> Option<f64> {
        match (self, &gpu.gpu_clock_lock) {
            (Self::Core, _) => gpu.gpu_offset_mhz.map(f64::from),
            (Self::Memory, _) => gpu.mem_offset_mhz.map(f64::from),
            (Self::Xbar, _) => gpu.xbar_offset_mhz,
            (Self::Sys, _) => gpu.sys_offset_mhz,
            (Self::XbarVolts, _) => gpu.xbar_msvdd_offset_mv,
            (Self::SysVolts, _) => gpu.sys_msvdd_offset_mv,
            (Self::Power, _) => {
                let same = PowerLimits::of(gpu).zip(whole(gpu.power_limit_w));
                same.and_then(|(limits, watts)| limits.percent(watts))
                    .or(whole(gpu.power_limit_percent))
                    .map(|percent| percent as f64)
            }
            (Self::MinClock, Some(ClockLock::Locked { min_mhz, .. })) => Some((*min_mhz).into()),
            (Self::MaxClock, Some(ClockLock::Locked { max_mhz, .. })) => Some((*max_mhz).into()),
            (Self::MinClock | Self::MaxClock, _) => None,
        }
    }

    /// The same, but between two percentages if the power limit is.
    fn exact(self, gpu: &Gpu) -> Option<f64> {
        match PowerLimits::of(gpu).zip(whole(gpu.power_limit_w)) {
            Some((limits, watts)) if self == Self::Power && limits.percent(watts).is_none() => {
                Some(100. * watts as f64 / limits.default as f64)
            }
            _ => self.current(gpu),
        }
    }

    /// Whether sending `value` would change nothing. For the power limit that is about watts:
    /// several percentages can give the same, and some watts are given by none.
    pub(super) fn is_now(self, value: f64, gpu: &Gpu) -> bool {
        match PowerLimits::of(gpu).zip(whole(gpu.power_limit_w)) {
            Some((limits, watts)) if self == Self::Power => {
                let percent = value as i64;
                limits.range().contains(&percent) && limits.watts(percent) == watts
            }
            _ => self.current(gpu) == Some(value),
        }
    }

    /// Whether `text` says what is set now, or repeats what is shown for it.
    fn says_now(self, text: &str, gpu: &Gpu) -> bool {
        match self.exact(gpu) {
            Some(now) => number(text, Some(now)).is_some_and(|v| v == now || self.is_now(v, gpu)),
            None => blank(text),
        }
    }

    /// The range nvoc reports, if it reports one.
    pub(super) fn range(self, gpu: &Gpu) -> Option<RangeInclusive<i64>> {
        let range = |min: Option<i32>, max: Option<i32>| Some(min?.into()..=max?.into());
        match self {
            Self::Core => range(gpu.gpu_offset_min_mhz, gpu.gpu_offset_max_mhz),
            Self::Memory => range(gpu.mem_offset_min_mhz, gpu.mem_offset_max_mhz),
            Self::Xbar => range(gpu.xbar_offset_min_mhz, gpu.xbar_offset_max_mhz),
            Self::Sys => range(gpu.sys_offset_min_mhz, gpu.sys_offset_max_mhz),
            Self::XbarVolts => range(gpu.xbar_msvdd_offset_min_mv, gpu.xbar_msvdd_offset_max_mv),
            Self::SysVolts => range(gpu.sys_msvdd_offset_min_mv, gpu.sys_msvdd_offset_max_mv),
            Self::Power => PowerLimits::of(gpu).map(|l| l.range()),
            Self::MinClock | Self::MaxClock => None,
        }
        .filter(|r| !r.is_empty())
    }

    /// In what steps the mouse moves a slider.
    fn round(self) -> i64 {
        match self {
            Self::Memory => 25,
            Self::Power | Self::XbarVolts | Self::SysVolts => 1,
            _ => 5,
        }
    }

    /// The value without any tuning. The clocks have none, they are just not locked.
    fn stock(self) -> Option<i64> {
        match self {
            Self::MinClock | Self::MaxClock => None,
            Self::Power => Some(100),
            _ => Some(0),
        }
    }

    /// What nvoc's option can hold.
    fn possible(self) -> RangeInclusive<i64> {
        match self {
            Self::Power | Self::MinClock | Self::MaxClock => 0..=u32::MAX.into(),
            _ => i32::MIN.into()..=i32::MAX.into(),
        }
    }

    /// `value` with its unit, and for the power limit what it means in watts.
    pub(super) fn show(self, value: i64, gpu: &Gpu) -> String {
        match self {
            Self::Power => match PowerLimits::of(gpu) {
                Some(limits) => format!("{value}% ({} W)", limits.watts(value)),
                None => format!("{value}%"),
            },
            Self::MinClock | Self::MaxClock => format!("{value} MHz"),
            _ => format!("{} {}", signed(value), self.unit()),
        }
    }

    /// From what is set now to `value`, if that is known.
    fn show_change(self, value: i64, gpu: &Gpu) -> String {
        let new = self.show(value, gpu);
        let Some(now) = self.current(gpu) else { return new };
        match (self, whole(gpu.power_limit_w)) {
            // Another tool may have set watts that no percentage gives.
            (Self::Power, Some(watts)) if self.exact(gpu) != Some(now) => {
                format!("{watts} W → {new}")
            }
            (Self::Power, Some(watts)) => format!("{now}% ({watts} W) → {new}"),
            (Self::Power, None) => format!("{now}% → {new}"),
            _ => format!("{} → {new}", signed(now)),
        }
    }

    fn show_range(self, gpu: &Gpu) -> Option<String> {
        let range = self.range(gpu)?;
        let (low, high) = range.into_inner();
        Some(match self {
            Self::Power => format!("{} to {}", self.show(low, gpu), self.show(high, gpu)),
            _ => format!("{} to {} {}", signed(low), signed(high), self.unit()),
        })
    }

    fn check(self, text: &str, gpu: &Gpu) -> Result<i64, String> {
        if !self.is_known(gpu) {
            return Err("nvoc cannot change this any more. Discard the change.".into());
        }
        let value = parse(text)?;
        if let Some(range) = self.range(gpu) {
            let limits = self.show_range(gpu).unwrap_or_default();
            return range.contains(&value).then_some(value).ok_or(format!("Allowed: {limits}."));
        }
        match self.possible() {
            possible if possible.contains(&value) => Ok(value),
            possible if value < *possible.start() && *possible.start() == 0 => {
                Err("This cannot be negative.".into())
            }
            _ => Err(TOO_LARGE.into()),
        }
    }
}

/// Why nobody knows what the clocks are locked to.
const UNREAD: &str = "the lock cannot be read back";
const ONLY_RESET: &str = "Only Reset can unlock the clocks again.";
const SET_LOCK: &str = "Enter both clocks to set a lock.";

const TOO_LARGE: &str = "This number is too large.";

fn narrow<T: TryFrom<i64>>(value: i64) -> Result<T, String> {
    T::try_from(value).map_err(|_| TOO_LARGE.into())
}

pub fn signed<T: fmt::Display + Default + PartialEq>(value: T) -> String {
    if value == T::default() { "0".into() } else { format!("{value:+}") }
}

/// nvoc works with whole watts and percents.
fn whole(value: Option<f64>) -> Option<i64> {
    value.filter(|v| v.is_finite()).map(|v| v as i64)
}

pub(super) fn parse(text: &str) -> Result<i64, String> {
    let text = text.trim();
    text.parse::<i64>().or_else(|e| match e.kind() {
        // Out of any range, which says more than "not a number".
        IntErrorKind::PosOverflow => Ok(i64::MAX),
        IntErrorKind::NegOverflow => Ok(i64::MIN),
        IntErrorKind::Empty => Err("Enter a number.".into()),
        _ if text.parse::<f64>().is_ok() => Err("Enter a whole number.".into()),
        _ => Err("This is not a number.".into()),
    })
}

/// The number in a field. It is whole, unless it repeats a reading that is not.
fn number(text: &str, current: Option<f64>) -> Option<f64> {
    let repeated = |c: &f64| c.fract() != 0. && text.trim().parse() == Ok(*c);
    parse(text).ok().map(|v| v as f64).or(current.filter(repeated))
}

fn blank(text: &str) -> bool {
    text.trim().is_empty()
}

/// For positive numbers.
fn ceil_div(a: i64, b: i64) -> i64 {
    (a + b - 1) / b
}

/// nvoc turns a percentage of the default into whole watts, rounded down, and then keeps those
/// inside the limits of the card.
struct PowerLimits {
    min: i64,
    default: i64,
    max: i64,
}

impl PowerLimits {
    fn of(gpu: &Gpu) -> Option<Self> {
        let watts = |v| whole(v).filter(|w| (1..=100_000).contains(w));
        let limits = Self {
            min: watts(gpu.power_min_w)?,
            default: watts(gpu.power_default_w)?,
            max: watts(gpu.power_max_w)?,
        };
        (limits.min <= limits.max).then_some(limits)
    }

    fn watts(&self, percent: i64) -> i64 {
        (self.default * percent / 100).clamp(self.min, self.max)
    }

    /// From the percentage that gives the lowest limit to the one that gives the highest. Both
    /// limits usually lie between two percentages, so the ends rely on nvoc's clamping.
    fn range(&self) -> RangeInclusive<i64> {
        let low = (100 * (self.min + 1) - 1) / self.default;
        let high = ceil_div(100 * self.max, self.default);
        low..=high
    }

    /// The percentage that gives exactly these watts. The one nvoc reports is rounded down and
    /// would often give less.
    fn percent(&self, watts: i64) -> Option<i64> {
        let (low, high) = self.range().into_inner();
        let percent = match watts {
            w if w == self.max => high,
            w if w == self.min => low,
            w => ceil_div(100 * w, self.default),
        };
        (self.watts(percent) == watts).then_some(percent)
    }
}

/// The controls as the window lays them out.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Row {
    Slider(Field),
    Clocks,
}

impl Row {
    /// The experimental ones come last.
    pub const ALL: [Self; 8] = [
        Self::Slider(Field::Core),
        Self::Slider(Field::Memory),
        Self::Slider(Field::Power),
        Self::Clocks,
        Self::Slider(Field::Xbar),
        Self::Slider(Field::XbarVolts),
        Self::Slider(Field::Sys),
        Self::Slider(Field::SysVolts),
    ];

    /// What a reset changes, or nothing if it is at stock.
    pub(super) fn show_reset(self, gpu: &Gpu) -> Option<String> {
        let (label, known, change) = match self {
            Self::Slider(field) => {
                let stock = field.stock()?;
                if field.is_now(stock as f64, gpu) {
                    return None;
                }
                (field.label(), field.current(gpu).is_some(), field.show_change(stock, gpu))
            }
            Self::Clocks => match &gpu.gpu_clock_lock {
                Some(ClockLock::Unlocked) => return None,
                Some(ClockLock::Locked { min_mhz, max_mhz }) => {
                    ("Clock lock", true, format!("{min_mhz}–{max_mhz} MHz → unlocked"))
                }
                Some(ClockLock::Unknown) | None => ("Clock lock", false, "unlocked".into()),
            },
        };
        let arrow = if known { "" } else { "→ " };
        Some(format!("{label} {arrow}{change}"))
    }

    pub fn fields(&self) -> &[Field] {
        match self {
            Self::Slider(field) => std::slice::from_ref(field),
            Self::Clocks => &CLOCKS,
        }
    }
}

/// The line below a control.
#[derive(Debug, Clone, PartialEq)]
pub enum Hint {
    Plain(Brief),
    /// Good to know, but nothing is wrong.
    Note(Brief),
    /// Everything is as it was asked for.
    Match(Brief),
    /// Apply would change this.
    Pending(Brief),
    /// Apply would send what is set already.
    Again(Brief),
    Problem(Brief),
}

#[derive(Debug, Clone, PartialEq)]
struct Edit {
    text: String,
    /// Comes from a profile, which is sent as a whole.
    loaded: bool,
}

/// What Apply is about: typed fields that differ from the reading, and loaded ones.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Edits([Option<Edit>; Field::ALL.len()]);

impl Edits {
    pub(super) fn loaded(values: impl IntoIterator<Item = (Field, i64)>) -> Self {
        let mut edits = Self::default();
        for (field, value) in values {
            edits.0[field as usize] = Some(Edit { text: value.to_string(), loaded: true });
        }
        edits
    }

    fn get(&self, field: Field) -> Option<&str> {
        self.0[field as usize].as_ref().map(|e| e.text.as_str())
    }

    fn put(&mut self, field: Field, text: String) {
        self.0[field as usize] = Some(Edit { text, loaded: false });
    }

    pub(super) fn has(&self, field: Field) -> bool {
        self.get(field).is_some()
    }

    pub(super) fn drop(&mut self, fields: &[Field]) {
        fields.iter().for_each(|&f| self.0[f as usize] = None);
    }

    pub(super) fn is_empty(&self) -> bool {
        self.0.iter().all(Option::is_none)
    }

    /// A typed offset or power limit that says the same as the reading is no edit. A clock lock is
    /// one even then: nvoc reports only what it applied last, and the driver may have lost that
    /// since. So is a loaded value, because the reading may change before Apply.
    pub(super) fn settle(&mut self, gpu: &Gpu) {
        for field in Field::ALL.into_iter().filter(|f| !CLOCKS.contains(f)) {
            let edit = &mut self.0[field as usize];
            *edit = edit.take().filter(|e| e.loaded || !field.says_now(&e.text, gpu));
        }
        let none = |&f: &Field| blank(self.get(f).unwrap_or_default()) && f.current(gpu).is_none();
        if CLOCKS.iter().all(none) {
            self.drop(&CLOCKS);
        }
    }

    /// Takes the other clock along, so that a later reading cannot change half of the lock.
    fn set(&mut self, field: Field, text: &str, gpu: &Gpu) {
        if CLOCKS.contains(&field) {
            for f in CLOCKS {
                self.put(f, shown(self, f, Some(gpu)));
            }
        }
        self.put(field, text.into());
        self.settle(gpu);
    }

    fn clocks(&self, gpu: &Gpu) -> Result<Option<(u32, u32)>, String> {
        if CLOCKS.iter().all(|&f| self.get(f).is_none()) {
            return Ok(None);
        }
        let [min, max] = CLOCKS.map(|f| shown(self, f, Some(gpu)));
        match (blank(&min), blank(&max)) {
            (true, true) => return Err("Only Reset can unlock the clocks.".into()),
            (true, false) | (false, true) => return Err("Enter both clocks.".into()),
            (false, false) => {}
        }
        let min = Field::MinClock.check(&min, gpu)?;
        let max = Field::MaxClock.check(&max, gpu)?;
        if min >= max {
            return Err("The first clock must be below the second.".into());
        }
        Ok(Some((narrow(min)?, narrow(max)?)))
    }

    fn value<T: TryFrom<i64>>(&self, field: Field, gpu: &Gpu) -> Result<Option<T>, String> {
        let Some(text) = self.get(field) else { return Ok(None) };
        let value = field.check(text, gpu).and_then(narrow);
        value.map(Some).map_err(|e| format!("{}: {e}", field.label()))
    }

    /// What to send, or the first thing that is wrong.
    pub(super) fn settings(&self, gpu: &Gpu) -> Result<Settings, String> {
        Ok(Settings {
            clocks_mhz: self.clocks(gpu).map_err(|e| format!("Clock lock: {e}"))?,
            core_mhz: self.value(Field::Core, gpu)?,
            memory_mhz: self.value(Field::Memory, gpu)?,
            power_percent: self.value(Field::Power, gpu)?,
            xbar_mhz: self.value(Field::Xbar, gpu)?,
            xbar_mv: self.value(Field::XbarVolts, gpu)?,
            sys_mhz: self.value(Field::Sys, gpu)?,
            sys_mv: self.value(Field::SysVolts, gpu)?,
        })
    }

    /// The first setting in the window that has to be corrected.
    pub(super) fn wrong(&self, gpu: &Gpu) -> Option<String> {
        let wrong = |row: &Row| match *row {
            Row::Slider(field) => self.get(field).is_some_and(|t| field.check(t, gpu).is_err()),
            Row::Clocks => self.clocks(gpu).is_err(),
        };
        Row::ALL.into_iter().find(wrong).map(|row| match row {
            Row::Slider(field) => field.name(),
            Row::Clocks => "clock lock".into(),
        })
    }

    /// Whether something is sent without a clock lock that may depend on one: a core offset, a
    /// higher experimental one, or a lower voltage.
    pub(super) fn lacks_lock(&self, gpu: &Gpu) -> bool {
        let riskier = |&f: &Field| {
            let now = f.current(gpu).unwrap_or_default();
            let typed = self.get(f).and_then(|text| number(text, None));
            typed.is_some_and(|v| if f.is_voltage() { v < now } else { v > now })
        };
        (self.has(Field::Core) || EXPERIMENTAL.iter().any(riskier))
            && CLOCKS.iter().all(|&f| !self.has(f))
    }
}

fn show_clocks(gpu: &Gpu, (min, max): (u32, u32)) -> String {
    match &gpu.gpu_clock_lock {
        Some(ClockLock::Locked { min_mhz, max_mhz }) => {
            format!("{min_mhz}–{max_mhz} → {min}–{max} MHz")
        }
        Some(ClockLock::Unlocked) => format!("Unlocked → {min}–{max} MHz"),
        Some(ClockLock::Unknown) | None => format!("{min}–{max} MHz"),
    }
}

/// Said when an offset is sent without the clock lock it may depend on.
fn unsent_lock(gpu: &Gpu) -> Brief {
    match &gpu.gpu_clock_lock {
        Some(ClockLock::Locked { min_mhz, max_mhz }) => Brief::new(
            "Clock lock not sent, may be out of date. Retype it to send it.",
            format!(
                "The clock lock is not sent, and the recorded {min_mhz} to {max_mhz} MHz may be \
                 out of date. Retype one of the clocks to send both."
            ),
        ),
        Some(ClockLock::Unlocked) => Brief::new(
            "No clock lock is sent. Enter both clocks to send one.",
            "No clock lock is sent, and nvoc last unlocked the clocks. Enter both clocks to send \
             one.",
        ),
        Some(ClockLock::Unknown) | None => Brief::new(
            "No clock lock sent or known. Enter both clocks to send one.",
            "No clock lock is sent, and none is known. Enter both clocks to send one.",
        ),
    }
}

fn shown(edits: &Edits, field: Field, gpu: Option<&Gpu>) -> String {
    let current = || gpu.and_then(|g| field.current(g)).map(|v| v.to_string());
    edits.get(field).map(str::to_owned).or_else(current).unwrap_or_default()
}

impl Monitor {
    /// What the controls show, if Apply would take all of it.
    pub(super) fn shown(&self) -> Result<Settings, String> {
        let gpu = self.gpu().ok_or("There is no current reading of this GPU.")?;
        let none = Edits::default();
        let edits = self.edits().unwrap_or(&none);
        let mut all = edits.clone();
        let fractional = self.fractional();
        let whole = |f: &Field| !fractional.iter().any(|(other, _)| other == f);
        for field in Field::ALL.into_iter().filter(|&f| self.takes(f) && whole(&f)) {
            let text = self.text(field);
            // Nothing is shown where nvoc reports nothing.
            if !blank(&text) {
                all.put(field, text);
            }
        }
        all.settings(gpu)
    }

    /// The fields that show a reading that cannot be sent as it is.
    pub(super) fn fractional(&self) -> Vec<(Field, f64)> {
        let shown = |f: &Field| self.takes(*f) && !self.edits().is_some_and(|e| e.has(*f));
        let current = |f: Field| Some((f, f.current(self.gpu()?).filter(|v| v.fract() != 0.)?));
        Field::ALL.into_iter().filter(shown).filter_map(current).collect()
    }

    /// The edits of the selected GPU, which stay with its UUID.
    pub(super) fn edits(&self) -> Option<&Edits> {
        match self.selected()? {
            GpuId::Uuid(uuid) => self.edits.get(uuid),
            GpuId::Unnamed(_) => None,
        }
    }

    /// Whether this field is there and can be changed on the selected GPU, unless everything is
    /// blocked.
    pub fn takes(&self, field: Field) -> bool {
        self.shows(field) && self.gpu().is_some_and(|gpu| field.is_known(gpu))
    }

    /// Takes what was typed or picked. Refused while the controls are blocked.
    pub fn edit(&mut self, field: Field, text: &str) {
        if self.blocked().is_some() || !self.takes(field) {
            return;
        }
        let Some((gpu, target)) = self.gpu().cloned().zip(self.target()) else { return };
        let edits = self.edits.entry(target.uuid().into()).or_default();
        edits.set(field, text, &gpu);
        self.settle_previews();
    }

    /// Whether this field holds something that was typed or loaded.
    pub fn edited(&self, field: Field) -> bool {
        self.edits().is_some_and(|edits| edits.has(field))
    }

    /// Whether this field holds something else than what is set now.
    pub fn differs(&self, field: Field) -> bool {
        let text = self.edits().and_then(|e| e.get(field));
        text.is_some_and(|text| match self.gpu() {
            Some(gpu) => !field.says_now(text, gpu),
            None => !blank(text),
        })
    }

    /// Moves a slider with the mouse to `at`, from 0 at its low end to 1 at its high one. It is
    /// `width` pixels wide at 100%.
    pub fn drag(&mut self, field: Field, at: f32, width: f32) {
        if let Some(track) = self.slider(field) {
            self.edit(field, &track.snap(at, width, field.round()).to_string());
        }
    }

    /// One press of + or -. Stops at the ends of the range, and at whole numbers. From outside
    /// the range, only the way back to it is open. A step from what is set now always leads to
    /// something else, also where several percentages give the same watts.
    pub fn step(&mut self, field: Field, up: bool) {
        let Some(gpu) = self.gpu() else { return };
        // Nothing to count from while the text is not a number.
        let Some(value) = self.position(field, gpu) else { return };
        let (low, high) = field.range(gpu).unwrap_or(field.possible()).into_inner();
        let next = |value: f64| match (value.clamp(low as f64, high as f64), up) {
            (near, _) if near != value => near,
            (_, true) => (value + field.step()).floor().min(high as f64),
            (_, false) => (value - field.step()).ceil().max(low as f64),
        };
        let mut to = next(value);
        while !self.differs(field) && field.is_now(to, gpu) && next(to) != to {
            to = next(to);
        }
        let forward = if up { to > value } else { to < value };
        if forward {
            self.edit(field, &(to as i64).to_string());
        }
    }

    /// The number in a field, or exactly what is set if there is no edit.
    fn position(&self, field: Field, gpu: &Gpu) -> Option<f64> {
        let now = field.exact(gpu);
        match self.edits().and_then(|e| e.get(field)) {
            Some(text) => number(text, now),
            None => now,
        }
    }

    pub fn discard(&mut self) {
        if self.blocked().is_none()
            && let Some(target) = self.target()
        {
            self.edits.remove(target.uuid());
            self.settle_previews();
        }
    }

    /// Once a reading arrived, for every GPU in it.
    pub(super) fn settle_edits(&mut self) {
        for tracked in &self.gpus {
            if let (GpuId::Uuid(uuid), State::Read(gpu)) = (&tracked.id, &tracked.state)
                && let Some(edits) = self.edits.get_mut(uuid)
            {
                edits.settle(gpu);
            }
        }
        self.edits.retain(|_, edits| !edits.is_empty());
    }

    /// The text of a field: the edit, or else the reading.
    pub fn text(&self, field: Field) -> String {
        shown(self.edits().unwrap_or(&Edits::default()), field, self.gpu())
    }

    /// The text to put into an input that holds `typed`. `None` if it can stay, so that a poll
    /// does not disturb someone who types. A percentage that only gives the same watts can stay
    /// while the input has the focus.
    pub fn correction(&self, field: Field, typed: &str, focused: bool) -> Option<String> {
        let text = self.text(field);
        let says_now = |gpu: &Gpu| match focused {
            true => field.says_now(typed, gpu),
            false => number(typed, field.current(gpu)) == field.current(gpu),
        };
        let equal = !self.edited(field) && !blank(&text) && self.gpu().is_some_and(says_now);
        (typed != text && !equal).then_some(text)
    }

    /// Where the slider stands. `None` if nvoc does not report enough to draw one.
    pub fn slider(&self, field: Field) -> Option<Track> {
        let gpu = self.gpu()?;
        let range = field.range(gpu).filter(|r| r.start() < r.end())?;
        let now = field.exact(gpu)?;
        let value = self.position(field, gpu).unwrap_or(now);
        // Another percentage for the same watts changes nothing.
        let applied = if field.is_now(value, gpu) { value } else { now };
        Some(Track::new(range, value, applied, field.stock()?))
    }

    pub fn hint(&self, row: Row) -> Hint {
        let none = Edits::default();
        let edits = self.edits().unwrap_or(&none);
        let Some(gpu) = self.gpu() else {
            let edited = match row {
                Row::Slider(field) => edits.get(field).is_some(),
                Row::Clocks => CLOCKS.iter().any(|&f| edits.get(f).is_some()),
            };
            return if edited {
                Hint::Pending("Not applied".into())
            } else {
                Hint::Plain("".into())
            };
        };
        match row {
            Row::Clocks => match edits.clocks(gpu) {
                Err(problem) => Hint::Problem(problem.into()),
                Ok(Some(clocks)) if CLOCKS.iter().any(|&f| self.differs(f)) => {
                    let change = show_clocks(gpu, clocks);
                    let full = format!("{change}. {ONLY_RESET}");
                    Hint::Pending(Brief::new(change, full))
                }
                Ok(Some(_)) => Hint::Again(Brief::new(
                    "As last applied, sent anyway.",
                    format!("This is what nvoc last applied. It is sent anyway, since {UNREAD}."),
                )),
                Ok(None) if edits.lacks_lock(gpu) => Hint::Note(unsent_lock(gpu)),
                Ok(None) => Hint::Plain(match &gpu.gpu_clock_lock {
                    Some(ClockLock::Locked { .. }) => {
                        let last = format!("This is what nvoc last applied, since {UNREAD}.");
                        Brief::new(ONLY_RESET, format!("{ONLY_RESET} {last}"))
                    }
                    Some(ClockLock::Unlocked) => {
                        let last = format!("nvoc last unlocked the clocks, and {UNREAD}.");
                        Brief::new(SET_LOCK, format!("{SET_LOCK} {last}"))
                    }
                    Some(ClockLock::Unknown) | None => {
                        let none = format!("nvoc has no record of one, and {UNREAD}.");
                        Brief::new(SET_LOCK, format!("{SET_LOCK} {none}"))
                    }
                }),
            },
            Row::Slider(field) => match edits.get(field).map(|text| field.check(text, gpu)) {
                Some(Err(problem)) => Hint::Problem(problem.into()),
                Some(Ok(value)) if self.differs(field) => {
                    Hint::Pending(field.show_change(value, gpu).into())
                }
                Some(Ok(_)) => Hint::Again("Same as now, sent anyway.".into()),
                None if !field.is_known(gpu) => Hint::Plain(field.why_fixed(gpu).into()),
                None => Hint::Plain(match field.show_range(gpu) {
                    Some(range) => range.into(),
                    None => "nvoc does not report the limits.".into(),
                }),
            },
        }
    }
}
