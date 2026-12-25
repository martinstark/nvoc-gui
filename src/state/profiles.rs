//! Which profiles there are for a GPU, and how they get into the controls and out of them.

use super::{
    Brief, Hint, Message, Monitor, Question, Setting, Severity, Value,
    edit::{Edits, Field, parse, signed},
    log::What,
    text::sentence,
};
use crate::{
    files,
    nvoc::{ClockLock, Settings, Target},
    profiles::{Clocks, Edit, Error, Name, Profile, Values},
};

/// What a profile can hold.
const PARTS: [(&str, &[Field]); 8] = [
    ("core offset", &[Field::Core]),
    ("memory offset", &[Field::Memory]),
    ("power limit", &[Field::Power]),
    ("clock lock", &[Field::MinClock, Field::MaxClock]),
    ("XBAR offset", &[Field::Xbar]),
    ("XBAR voltage", &[Field::XbarVolts]),
    ("SYS offset", &[Field::Sys]),
    ("SYS voltage", &[Field::SysVolts]),
];

/// The profiles of one GPU, as last read from the disk.
#[derive(Debug)]
pub(super) struct Shelf {
    list: Result<Vec<Profile>, Error>,
    picked: Option<Name>,
}

impl From<Settings> for Values {
    fn from(s: Settings) -> Self {
        Self {
            core_offset_mhz: s.core_mhz.map(i64::from),
            memory_offset_mhz: s.memory_mhz.map(i64::from),
            power_limit_percent: s.power_percent.map(i64::from),
            clock_lock: s
                .clocks_mhz
                .map(|(min, max)| Clocks { min_mhz: min.into(), max_mhz: max.into() }),
            xbar_offset_mhz: s.xbar_mhz.map(i64::from),
            xbar_voltage_mv: s.xbar_mv.map(i64::from),
            sys_offset_mhz: s.sys_mhz.map(i64::from),
            sys_voltage_mv: s.sys_mv.map(i64::from),
        }
    }
}

fn number(values: &Values, field: Field) -> Option<i64> {
    match field {
        Field::Core => values.core_offset_mhz,
        Field::Memory => values.memory_offset_mhz,
        Field::Power => values.power_limit_percent,
        Field::MinClock => values.clock_lock.map(|c| c.min_mhz),
        Field::MaxClock => values.clock_lock.map(|c| c.max_mhz),
        Field::Xbar => values.xbar_offset_mhz,
        Field::XbarVolts => values.xbar_voltage_mv,
        Field::Sys => values.sys_offset_mhz,
        Field::SysVolts => values.sys_voltage_mv,
    }
}

/// The parts for which this is true of any field.
fn parts(is: impl Fn(Field) -> bool) -> Vec<&'static str> {
    let any = |(_, fields): &&(_, &[Field])| fields.iter().any(|&f| is(f));
    PARTS.iter().filter(any).map(|(label, _)| *label).collect()
}

fn describe(values: &Values) -> String {
    let parts = [
        values.core_offset_mhz.map(|v| format!("core offset {} MHz", signed(v))),
        values.memory_offset_mhz.map(|v| format!("memory offset {} MHz", signed(v))),
        values.power_limit_percent.map(|v| format!("power limit {v}%")),
        values.clock_lock.map(|c| format!("clock lock {} to {} MHz", c.min_mhz, c.max_mhz)),
        values.xbar_offset_mhz.map(|v| format!("XBAR offset {} MHz", signed(v))),
        values.xbar_voltage_mv.map(|v| format!("XBAR voltage {} mV", signed(v))),
        values.sys_offset_mhz.map(|v| format!("SYS offset {} MHz", signed(v))),
        values.sys_voltage_mv.map(|v| format!("SYS voltage {} mV", signed(v))),
    ];
    let parts: Vec<_> = parts.into_iter().flatten().collect();
    if parts.is_empty() { "nothing".into() } else { parts.join(", ") }
}

/// What may need a clock lock that is not there.
fn lacks_lock(values: &Values) -> Option<&'static str> {
    let risky = |field: Field| {
        number(values, field).is_some_and(|v| if field.is_voltage() { v < 0 } else { v > 0 })
    };
    match values.clock_lock {
        Some(_) => None,
        None if risky(Field::Core) => Some("high core offset"),
        None if risky(Field::Xbar) || risky(Field::Sys) => Some("high XBAR or SYS offset"),
        None if risky(Field::XbarVolts) || risky(Field::SysVolts) => {
            Some("low XBAR or SYS voltage")
        }
        None => None,
    }
}

/// What a new profile would hold.
#[derive(Debug, Clone, PartialEq)]
pub struct Draft {
    pub gpu: Target,
    pub values: Values,
    pub detail: String,
}

impl Monitor {
    fn shelf(&self) -> Option<&Shelf> {
        self.shelves.get(self.target()?.uuid())
    }

    fn list(&self) -> &[Profile] {
        self.shelf().and_then(|s| s.list.as_deref().ok()).unwrap_or_default()
    }

    /// Takes what was read from the disk for this GPU.
    pub fn shelve(&mut self, gpu: &Target, list: Result<Vec<Profile>, Error>) {
        let picked = self.shelves.remove(gpu.uuid()).and_then(|s| s.picked);
        // Kept while the file cannot be read, since that may be mended.
        let there = |name: &Name| list.as_ref().map_or(true, |l| l.iter().any(|p| p.name == *name));
        let picked = picked.filter(there);
        self.shelves.insert(gpu.uuid().into(), Shelf { list, picked });
    }

    pub fn profile_names(&self) -> Vec<Name> {
        self.list().iter().map(|p| p.name.clone()).collect()
    }

    pub fn pick(&mut self, name: &Name) {
        if let Some(target) = self.target()
            && let Some(shelf) = self.shelves.get_mut(target.uuid())
        {
            shelf.picked = Some(name.clone());
        }
    }

    /// The profile that Load, Rename and Delete are about.
    pub fn picked(&self) -> Option<&Profile> {
        let name = self.shelf()?.picked.as_ref()?;
        self.list().iter().find(|p| p.name == *name)
    }

    /// Whether the list is there and nothing else goes on.
    pub fn can_file(&self) -> bool {
        self.blocked().is_none() && !self.filing && self.shelf().is_some_and(|s| s.list.is_ok())
    }

    /// The GPU whose profiles are to be read now, if any. The caller reads them and reports to
    /// `shelve`.
    pub fn begin_listing(&mut self) -> Option<Target> {
        let gpu = self.target().filter(|t| !self.filing && self.listed.as_ref() != Some(t))?;
        self.listed = Some(gpu.clone());
        Some(gpu)
    }

    /// The profiles may have changed on the disk, or were not read to the end.
    pub fn forget_listing(&mut self) {
        self.listed = None;
    }

    /// How many there are.
    pub fn profile_setting(&self) -> Setting {
        let count = self.shelf().and_then(|s| s.list.as_ref().ok()).map(|list| match list.len() {
            0 => "None for this GPU".into(),
            n => format!("{n} for this GPU"),
        });
        Setting { label: "Profile", value: Value::new(count, ""), with_unit: false, note: "" }
    }

    /// Stands in for the name while no profile is picked.
    pub fn profile_placeholder(&self) -> &'static str {
        match self.shelf().map(|s| s.list.as_deref()) {
            None => "",
            Some(Err(_)) => "Not readable",
            Some(Ok([])) => "No profiles",
            Some(Ok(_)) => "Choose…",
        }
    }

    pub fn profile_hint(&self) -> Hint {
        let Some(shelf) = self.shelf() else {
            let nameless = self.gpu().is_some() && self.target().is_none();
            let text = if nameless { "Profiles need the UUID of the GPU." } else { "" };
            return Hint::Plain(text.into());
        };
        if let Err(e) = &shelf.list {
            let full = sentence(&e.to_string());
            return Hint::Problem(match e {
                Error::File(files::Error::NoHome) => {
                    Brief::new("There is no directory for profiles.", full)
                }
                _ => Brief::new(
                    "The file with the profiles cannot be read. It is left as it is.",
                    format!("{full} It is left as it is."),
                ),
            });
        }
        let Some(profile) = self.picked() else {
            return Hint::Plain(if self.list().is_empty() {
                "Save keeps the values shown below under a name.".into()
            } else {
                "Load fills in the controls and applies nothing.".into()
            });
        };
        let holds = |field| number(&profile.settings, field);
        let differing = parts(|field| {
            self.why_out(field).is_none()
                && holds(field).is_some_and(|v| parse(&self.text(field)) != Ok(v))
        });
        let left_out = self.left_out(&profile.settings);
        let because = |(why, parts): &(String, Vec<_>)| {
            format!("Not compared, since {why}: {}.", parts.join(", "))
        };
        let also: Vec<_> = left_out.iter().map(because).collect();
        let also = also.join(" ");
        let with = |text: String, more: &str| format!("{text} {more}").trim_end().to_owned();
        if profile.settings == Values::default() {
            Hint::Plain("This profile is empty.".into())
        } else if self.gpu().is_some() && !self.can_use(&profile.settings) {
            let all = left_out.into_iter().map(|(why, _)| why).collect::<Vec<_>>().join(" and ");
            let only = parts(|f| holds(f).is_some()).join(", ");
            Hint::Plain(Brief::new(
                format!("Nothing to load, since {all}."),
                format!("Nothing to load, since {all}. This profile only holds: {only}."),
            ))
        } else if !differing.is_empty() {
            let differing = differing.join(", ");
            let full = format!("The controls differ from this profile in: {differing}.");
            let rest: Vec<_> = left_out.into_iter().flat_map(|(_, parts)| parts).collect();
            let short = format!("Differs in: {differing}.");
            let short = match &rest[..] {
                [] => short,
                rest => format!("{short} Not compared: {}.", rest.join(", ")),
            };
            Hint::Plain(Brief::new(short, with(full, &also)))
        } else if !also.is_empty() {
            let full = with("The controls show the rest of this profile.".into(), &also);
            Hint::Plain(Brief::new(also, full))
        } else {
            Hint::Match("The controls show this profile.".into())
        }
    }

    /// Why the controls do not take a value, if they never do.
    fn why_out(&self, field: Field) -> Option<String> {
        self.why_hidden(field).or_else(|| {
            let fixed = self.gpu().is_some_and(|gpu| !field.is_known(gpu));
            fixed.then(|| "nvoc cannot change it on this GPU".into())
        })
    }

    /// The parts of a profile that stay out of the controls, by reason.
    fn left_out(&self, values: &Values) -> Vec<(String, Vec<&'static str>)> {
        let mut all: Vec<(String, Vec<_>)> = vec![];
        for (label, fields) in PARTS {
            let mut held = fields.iter().filter(|&&f| number(values, f).is_some());
            let Some(why) = held.find_map(|&f| self.why_out(f)) else { continue };
            match all.iter_mut().find(|(w, _)| *w == why) {
                Some((_, labels)) => labels.push(label),
                None => all.push((why, vec![label])),
            }
        }
        all
    }

    /// Whether any of it has a place in the controls.
    fn can_use(&self, values: &Values) -> bool {
        Field::ALL.into_iter().any(|f| number(values, f).is_some() && self.takes(f))
    }

    /// Whether Load would fill in anything. Otherwise it would only drop the edits.
    pub fn can_load(&self) -> bool {
        self.can_file() && self.picked().is_some_and(|p| self.can_use(&p.settings))
    }

    /// Fills in the controls. The values are checked like typed ones, and Apply sends all of them.
    pub fn load(&mut self) {
        let (Some(target), Some(profile), true) =
            (self.target(), self.picked().cloned(), self.can_load())
        else {
            return;
        };
        let Profile { name, settings } = profile;
        // Whatever cannot be sent to this GPU stays out of the controls.
        let left_out = self.left_out(&settings);
        let taken = |field| number(&settings, field).filter(|_| self.takes(field));
        let settings = Values {
            xbar_offset_mhz: taken(Field::Xbar),
            xbar_voltage_mv: taken(Field::XbarVolts),
            sys_offset_mhz: taken(Field::Sys),
            sys_voltage_mv: taken(Field::SysVolts),
            ..settings
        };
        let values = Field::ALL.into_iter().filter_map(|f| Some((f, number(&settings, f)?)));
        let edits = Edits::loaded(values);
        let before = self.edits.insert(target.uuid().into(), edits);
        self.settle_previews();
        let mut detail = vec![];
        let unstable = lacks_lock(&settings);
        if let Some(what) = unstable {
            detail.push(format!("A {what} may be unstable without its clock lock."));
        }
        for (why, parts) in &left_out {
            detail.push(format!("Left out, since {why}: {}.", parts.join(", ")));
        }
        detail.push("This did not change the GPU.".into());
        if before.is_some_and(|e| !e.is_empty()) {
            detail.push("It replaced your changes that were not applied.".into());
        }
        let mut missing = self.missing(&settings);
        missing.retain(|part| !left_out.iter().any(|(_, parts)| parts.contains(part)));
        if !missing.is_empty() {
            detail.push(format!("Not in it, so left alone: {}.", missing.join(", ")));
        }
        let severity = if unstable.is_some() || !left_out.is_empty() {
            Severity::Warning
        } else {
            Severity::Info
        };
        let title = format!("“{name}” was loaded into the controls");
        let message = Message::new(severity, title, detail.join(" "));
        self.post_about(&target, What::Load(message));
    }

    /// What is not in there, but could be.
    fn missing(&self, values: &Values) -> Vec<&'static str> {
        let gpu = self.gpu();
        let fixed = |f: Field| f.is_voltage() && gpu.is_some_and(|gpu| f.range(gpu).is_none());
        parts(|f| number(values, f).is_none() && self.shows(f) && !fixed(f))
    }

    /// What Save would keep. If that is not possible, says why.
    pub fn draft(&mut self) -> Option<Draft> {
        let gpu = self.target().filter(|_| self.can_file())?;
        let values = self.shown().map(Values::from).and_then(|values| {
            let empty = values == Values::default();
            (!empty).then_some(values).ok_or("nvoc reported no settings for the GPU.".into())
        });
        let unlocked = self.gpu()?.gpu_clock_lock == Some(ClockLock::Unlocked);
        let fractional = self.fractional();
        match values {
            Ok(values) => {
                let mut missing = self.missing(&values);
                let known = parts(|field| fractional.iter().any(|(f, _)| *f == field));
                missing.retain(|part| !known.contains(part));
                let unlocked = unlocked && values.clock_lock.is_none();
                missing.retain(|part| !unlocked || *part != "clock lock");
                let mut detail = vec![format!("It will hold: {}.", describe(&values))];
                if !missing.is_empty() {
                    detail.push(format!("Not known and left out: {}.", missing.join(", ")));
                }
                if !fractional.is_empty() {
                    let show = |(f, v): &(Field, f64)| {
                        format!("{} ({} {})", f.label(), signed(*v), f.unit())
                    };
                    let all: Vec<_> = fractional.iter().map(show).collect();
                    let all = all.join(", ");
                    detail.push(format!("Not a whole number and left out: {all}."));
                }
                if unlocked {
                    detail.push(
                        "nvoc last unlocked the clocks. A profile cannot store that, so loading \
                         it will not unlock them."
                            .into(),
                    );
                }
                if let Some(what) = lacks_lock(&values) {
                    detail.push(format!(
                        "A {what} may be unstable without its clock lock; to add one, \
                         cancel and enter both clocks."
                    ));
                }
                Some(Draft { gpu, values, detail: detail.join("\n") })
            }
            Err(why) => {
                self.post_note(&gpu, Message::new(Severity::Error, "No profile was saved", why));
                None
            }
        }
    }

    /// The name that was typed, if it can be used, and what to say about it. `old` is the name of
    /// the profile that gets the new one.
    pub fn check_name(&self, text: &str, old: Option<&Name>) -> (Option<Name>, String) {
        let name = match Name::new(text) {
            Ok(name) => name,
            Err(why) => return (None, sentence(why)),
        };
        let taken = self.list().iter().any(|p| p.name == name);
        match old {
            Some(old) if taken && name != *old => (None, sentence(&Error::Taken.to_string())),
            None if taken => {
                (Some(name), "A profile has this name. You are asked before it is replaced.".into())
            }
            _ => (Some(name), String::new()),
        }
    }

    /// A question about a profile, which says whose it is.
    fn question(&self, target: Target, title: String, detail: &str) -> Question {
        let whose = self.label_of(&target).map(|l| format!("For {l}.\n")).unwrap_or_default();
        let detail = format!("{whose}{detail}").trim_end().into();
        Question { target, title, detail, experimental: false }
    }

    pub fn delete_question(&self) -> Option<(Question, Edit)> {
        let Profile { name, settings } = self.picked().filter(|_| self.can_file())?;
        let holds = describe(settings);
        let detail = format!("It holds: {holds}.\nThis does not change the GPU or the controls.");
        let question = self.question(self.target()?, format!("Delete “{name}”?"), &detail);
        Some((question, Edit::Delete(name.clone())))
    }

    /// Asks for another name for the one that is returned.
    pub fn rename_question(&self) -> Option<(Question, Name)> {
        let Profile { name, .. } = self.picked().filter(|_| self.can_file())?;
        Some((self.question(self.target()?, format!("Rename “{name}”"), ""), name.clone()))
    }

    /// Whether a change of the profiles may start. The caller makes it and reports to
    /// `finish_filing`.
    pub fn begin_filing(&mut self) -> bool {
        if std::mem::replace(&mut self.filing, true) {
            return false;
        }
        // The caller stops a read that is going on, since it would bring what was there before.
        self.forget_listing();
        true
    }

    /// `list` is what is on the disk afterwards. Returns a question if only a yes to that may
    /// make a change.
    pub fn finish_filing(
        &mut self,
        gpu: &Target,
        edit: Edit,
        result: Result<(), Error>,
        list: Result<Vec<Profile>, Error>,
    ) -> Option<(Question, Edit)> {
        self.filing = false;
        self.shelve(gpu, list);
        let shelf = self.shelves.get_mut(gpu.uuid())?;
        if let (Edit::Save(profile), Err(Error::Taken)) = (&edit, &result) {
            let old = shelf.list.iter().flatten().find(|p| p.name == profile.name);
            let holds = old.map(|p| format!("Now it holds: {}.\n", describe(&p.settings)));
            let detail = format!(
                "{}It will hold: {}.",
                holds.unwrap_or_default(),
                describe(&profile.settings)
            );
            let title = format!("Replace “{}”?", profile.name);
            let question = self.question(gpu.clone(), title, &detail);
            return Some((question, Edit::Replace(profile.clone())));
        }
        let (name, done) = match &edit {
            Edit::Save(Profile { name, .. }) | Edit::Replace(Profile { name, .. }) => {
                (name, "saved")
            }
            Edit::Rename(from, _) => (from, "renamed"),
            Edit::Delete(name) => (name, "deleted"),
        };
        match result {
            Ok(()) => {
                let title = match &edit {
                    Edit::Rename(from, to) => format!("“{from}” was renamed to “{to}”"),
                    _ => format!("“{name}” was {done}"),
                };
                shelf.picked = match edit {
                    Edit::Save(p) | Edit::Replace(p) => Some(p.name),
                    Edit::Rename(_, to) => Some(to),
                    Edit::Delete(_) => None,
                };
                self.post_note(gpu, Message::new(Severity::Success, title, ""));
            }
            Err(e) => {
                let title = format!("“{name}” was not {done}");
                let detail = sentence(&e.to_string());
                self.post_note(gpu, Message::new(Severity::Error, title, detail));
            }
        }
        None
    }
}
