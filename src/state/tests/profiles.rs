use super::{
    edit::{gpu, ready, set, settings, watts},
    *,
};
use crate::{
    nvoc::{Ending, Fate, Fated, Outcome, Sent, Setting as Part, Settings, Target, fake::Stage},
    profiles::{self, Clocks, Edit, Name, Profile, Store, Values},
};

const EMPTY: Values = Values {
    core_offset_mhz: None,
    memory_offset_mhz: None,
    power_limit_percent: None,
    clock_lock: None,
    xbar_offset_mhz: None,
    sys_offset_mhz: None,
    xbar_voltage_mv: None,
    sys_voltage_mv: None,
};

const FULL: Values = Values {
    core_offset_mhz: Some(-120),
    memory_offset_mhz: Some(2000),
    power_limit_percent: Some(90),
    clock_lock: Some(Clocks { min_mhz: 300, max_mhz: 2500 }),
    xbar_offset_mhz: None,
    sys_offset_mhz: None,
    xbar_voltage_mv: None,
    sys_voltage_mv: None,
};

/// What the controls of `gpu` show without an edit.
const READ: Values = Values {
    core_offset_mhz: Some(150),
    memory_offset_mhz: Some(1000),
    power_limit_percent: Some(100),
    clock_lock: Some(Clocks { min_mhz: 200, max_mhz: 2860 }),
    xbar_offset_mhz: None,
    sys_offset_mhz: None,
    xbar_voltage_mv: None,
    sys_voltage_mv: None,
};

fn target(letter: &str) -> Target {
    Target::new(&format!("GPU-{letter}")).unwrap()
}

fn name(text: &str) -> Name {
    Name::new(text).unwrap()
}

fn profile(text: &str, settings: Values) -> Profile {
    Profile { name: name(text), settings }
}

/// GPUs A and B, where A has one profile, which is picked.
fn with(settings: Values) -> Monitor {
    let mut m = ready(&[&gpu(0, "a"), &gpu(1, "b")]);
    m.shelve(&target("a"), Ok(vec![profile("Quiet", settings)]));
    m.shelve(&target("b"), Ok(vec![]));
    m.pick(&name("Quiet"));
    m
}

fn told(m: &Monitor) -> (Severity, String, String) {
    let Message { severity, title, detail } = newest(m).message;
    (severity, title, detail)
}

/// Applies the edits, with these results.
fn apply(m: &mut Monitor, fates: &[(Part, Fate)]) {
    let Some(Press::Start(meant)) = m.press(Act::Apply) else { panic!() };
    m.begin(Act::Apply, &meant, at(2)).unwrap();
    let fated = |(setting, fate): &(Part, Fate)| Fated {
        setting: *setting,
        sent: Sent::Default,
        fate: fate.clone(),
    };
    let settings = fates.iter().map(fated).collect();
    m.finish(Ending { outcome: Outcome::Reported { settings, problem: None }, warnings: vec![] });
    m.record(both(), poll(3));
}

fn both() -> Result<Info, Error> {
    info(&[&gpu(0, "a"), &gpu(1, "b")])
}

const DONE: Fate = Fate::Applied { watts: None };

fn broken() -> profiles::Error {
    crate::files::Error::at("/x/GPU-a.json".as_ref(), "No space left").into()
}

#[test]
fn loading_fills_in_the_controls_and_applies_nothing() {
    let mut m = with(FULL);
    assert_eq!(settings(&m), None);
    m.load();
    let expected = Settings {
        clocks_mhz: Some((300, 2500)),
        core_mhz: Some(-120),
        memory_mhz: Some(2000),
        power_percent: Some(90),
        ..Settings::default()
    };
    assert_eq!(settings(&m), Some(expected));
    assert!(m.waiting(at(2)).is_none() && m.work.is_none());
    assert_eq!(m.slider(Field::Core).unwrap().value, -120.);
    let (severity, title, detail) = told(&m);
    assert_eq!(severity, Severity::Info);
    assert_eq!(
        (title.as_str(), detail.as_str()),
        ("“Quiet” was filled in for 0: A", "This did not change the GPU.")
    );
}

const READ_SETTINGS: Settings = Settings {
    clocks_mhz: Some((200, 2860)),
    core_mhz: Some(150),
    memory_mhz: Some(1000),
    power_percent: Some(100),
    xbar_mhz: None,
    sys_mhz: None,
    xbar_mv: None,
    sys_mv: None,
};

#[test]
fn loaded_values_are_sent_even_if_they_equal_the_reading() {
    let mut m = with(READ);
    m.load();
    let all = |m: &Monitor| {
        assert_eq!(settings(m), Some(READ_SETTINGS));
        assert!(m.can(Act::Apply) && m.can(Act::Preview) && m.can_discard());
        assert_eq!(m.summary(), "");
    };
    all(&m);
    let hint = |m: &Monitor, field| m.hint(Row::Slider(field));
    for field in [Field::Core, Field::Memory, Field::Power] {
        assert_eq!(hint(&m, field), Hint::Again("Same as now, sent anyway.".into()));
        assert!(!m.differs(field) && m.slider(field).unwrap().change().is_none());
    }
    // None of them is a change.
    assert_eq!(Act::Apply.counted(m.count()), "Apply");
    assert_eq!(m.spoken_summary(), "Apply sends only what is set already.");

    // The same reading, no reading, another GPU, and a GPU that was away.
    m.record(both(), poll(3));
    all(&m);
    m.record(failed(), poll(4));
    m.record(both(), poll(5));
    all(&m);
    m.select(b());
    assert_eq!(settings(&m), None);
    m.record(both(), poll(6));
    m.select(a());
    all(&m);
    m.record(info(&[&gpu(1, "b")]), poll(7));
    m.record(both(), poll(8));
    m.select(a());
    all(&m);

    // Something else changed the GPU, and then changed it back.
    let other = set(&gpu(0, "a"), "gpu_offset_mhz", "856");
    m.record(info(&[&other, &gpu(1, "b")]), poll(9));
    all(&m);
    assert_eq!(hint(&m, Field::Core), Hint::Pending("+856 → +150 MHz".into()));
    assert_eq!(Act::Apply.counted(m.count()), "Apply 1 change");
    m.record(both(), poll(10));
    all(&m);

    m.discard();
    assert_eq!((settings(&m), m.can_discard()), (None, false));
}

#[test]
fn editing_a_loaded_value_makes_it_a_typed_one() {
    let mut m = with(READ);
    m.load();
    m.edit(Field::Core, "160");
    assert_eq!(settings(&m), Some(Settings { core_mhz: Some(160), ..READ_SETTINGS }));
    m.edit(Field::Core, "150");
    let rest = Settings { core_mhz: None, ..READ_SETTINGS };
    assert_eq!(settings(&m), Some(rest));
    m.step(Field::Memory, true);
    m.step(Field::Memory, false);
    assert_eq!(settings(&m), Some(Settings { memory_mhz: None, ..rest }));
    // A typed value goes once the GPU has it.
    m.edit(Field::Core, "856");
    let there = set(&gpu(0, "a"), "gpu_offset_mhz", "856");
    m.record(info(&[&there, &gpu(1, "b")]), poll(3));
    assert_eq!(settings(&m), Some(Settings { memory_mhz: None, ..rest }));
}

#[test]
fn what_was_not_applied_of_a_loaded_profile_stays() {
    let mut m = with(READ);
    m.load();
    let mut fates = [
        (Part::GpuClocks, DONE),
        (Part::GpuOffset, Fate::Failed("no".into())),
        (Part::MemOffset, Fate::Skipped),
        (Part::PowerLimit, DONE),
    ];
    apply(&mut m, &fates);
    let left = settings(&m).unwrap();
    let sent = [
        left.clocks_mhz.is_some(),
        left.core_mhz.is_some(),
        left.memory_mhz.is_some(),
        left.power_percent.is_some(),
    ];
    assert_eq!(sent, [false, true, true, false]);

    let mut m = with(READ);
    m.load();
    fates.iter_mut().for_each(|(_, fate)| *fate = DONE);
    apply(&mut m, &fates);
    assert_eq!((settings(&m), m.can_discard()), (None, false));
}

fn differs(m: &Monitor, row: Row) -> bool {
    match row {
        Row::Slider(field) => m.differs(field),
        Row::Clocks => m.differs(Field::MinClock) || m.differs(Field::MaxClock),
    }
}

/// The settings that the window highlights, and those that it shows as wrong.
pub fn marked(m: &Monitor) -> [Vec<Row>; 2] {
    let rows = |is: fn(&Hint) -> bool| Row::ALL.into_iter().filter(|r| is(&m.hint(*r))).collect();
    let all: [Vec<Row>; 2] =
        [rows(|h| matches!(h, Hint::Pending(_))), rows(|h| matches!(h, Hint::Problem(_)))];
    // The hints say the same as the colours of the inputs and the sliders.
    let amber: Vec<_> = Row::ALL.into_iter().filter(|r| differs(m, *r)).collect();
    assert_eq!(all[0], amber.into_iter().filter(|r| !all[1].contains(r)).collect::<Vec<_>>());
    for row in &all[0] {
        if let Row::Slider(field) = *row
            && let Some(track) = m.slider(field)
        {
            assert_eq!(track.change().is_some(), track.applied != track.value, "{field:?}");
        }
    }
    all
}

/// Those that are sent although they are set already.
pub fn again(m: &Monitor) -> Vec<Row> {
    Row::ALL.into_iter().filter(|r| matches!(m.hint(*r), Hint::Again(_))).collect()
}

/// These settings are highlighted, these are the same as now, none is wrong, and Apply would send
/// exactly these.
fn assert_unapplied(m: &Monitor, amber: &[Row], same: &[Row]) {
    let [core, memory, power, clocks, ..] = Row::ALL;
    assert!(m.can(Act::Apply));
    let sent = settings(m).unwrap();
    let sent = [
        (core, sent.core_mhz.is_some()),
        (memory, sent.memory_mhz.is_some()),
        (power, sent.power_percent.is_some()),
        (clocks, sent.clocks_mhz.is_some()),
    ];
    let sent: Vec<_> = sent.into_iter().filter(|(_, sent)| *sent).map(|(row, _)| row).collect();
    assert_eq!((marked(m), again(m)), ([amber.to_vec(), vec![]], same.to_vec()));
    let marked = |row: &Row| amber.contains(row) || same.contains(row);
    assert_eq!(sent, Row::ALL.into_iter().filter(marked).collect::<Vec<_>>());
    assert_eq!(m.count(), amber.len());
}

#[test]
fn a_setting_is_highlighted_as_long_as_apply_would_send_it() {
    let [core, memory, power, clocks, ..] = Row::ALL;
    let mut m = with(READ);
    assert_eq!(marked(&m), [vec![], vec![]]);
    // The hints below the clocks also change with the core offset.
    m.edit(Field::Core, "160");
    assert_unapplied(&m, &[core], &[]);
    m.edit(Field::Memory, "9999");
    assert_eq!(marked(&m), [vec![core], vec![memory]]);
    m.edit(Field::Memory, "2000");
    m.edit(Field::Core, "150");
    assert_unapplied(&m, &[memory], &[]);
    // The same lock again.
    m.edit(Field::MaxClock, "2860");
    assert_unapplied(&m, &[memory], &[clocks]);
    m.edit(Field::MinClock, "2900");
    assert_eq!(marked(&m), [vec![memory], vec![clocks]]);
    m.discard();
    assert_eq!(marked(&m), [vec![], vec![]]);
    // The same values as now, but Apply sends them.
    m.load();
    let all = m.rows().to_vec();
    assert_unapplied(&m, &[], &all);
    // While nvoc is at it, and after a write that did nothing.
    let Some(Press::Start(meant)) = m.press(Act::Apply) else { panic!() };
    m.begin(Act::Apply, &meant, at(2)).unwrap();
    assert_eq!((marked(&m), again(&m)), ([vec![], vec![]], all.clone()));
    m.finish(Ending { outcome: Outcome::Dismissed, warnings: vec![] });
    m.record(both(), poll(3));
    assert_unapplied(&m, &[], &all);
    // Without a reading, nobody knows whether they are the same.
    m.record(failed(), poll(4));
    assert_eq!(marked(&m), [all, vec![]]);
    m.record(both(), poll(5));

    let fates = [
        (Part::GpuOffset, DONE),
        (Part::GpuClocks, Fate::Failed("no".into())),
        (Part::MemOffset, Fate::Skipped),
        (Part::PowerLimit, Fate::Unreported),
    ];
    apply(&mut m, &fates);
    assert_unapplied(&m, &[], &[memory, power, clocks]);
    apply(&mut m, &fates.map(|(part, _)| (part, DONE)));
    assert_eq!(marked(&m), [vec![], vec![]]);
}

#[test]
fn a_failed_offset_keeps_the_lock_from_being_sent_and_says_so() {
    let mut m = with(FULL);
    m.load();
    let change = m.change(Act::Apply).unwrap();
    let doc = format!(
        r#"{{"dry_run":false,"ok":false,"gpus":[{{"uuid":"{}","results":[
            {{"setting":"gpu_offset","status":"failed","requested_mhz":-120,"error":"invalid argument"}},
            {{"setting":"gpu_clocks","status":"skipped","requested_min_mhz":300,"requested_max_mhz":2500}},
            {{"setting":"mem_offset","status":"skipped","requested_mhz":2000}},
            {{"setting":"power_limit","status":"skipped","requested_percent":90}}]}}]}}"#,
        change.target.uuid()
    );
    let stage = Stage::new("order");
    stage.expect(&change.args(false).join(" "));
    stage.answer(&doc, "", 1);
    m.begin(Act::Apply, &change.target, at(2)).unwrap();
    m.finish(stage.run(&change));
    m.record(both(), poll(3));
    let report = newest(&m);
    assert_eq!(report.message.title, "Nothing was applied to 0: A");
    let lines: Vec<_> = report.lines.iter().map(|l| l.text.as_str()).collect();
    let expected = [
        "Core offset: -120 MHz failed: invalid argument",
        "Clock lock: 300 to 2500 MHz skipped after the failure",
        "Memory offset: +2000 MHz skipped after the failure",
        "Power limit: 90% skipped after the failure",
    ];
    assert_eq!(lines, expected);
}

#[test]
fn loading_replaces_every_pending_edit_and_says_so() {
    let mut m = with(Values { core_offset_mhz: Some(-50), ..EMPTY });
    m.edit(Field::Memory, "3000");
    m.edit(Field::MaxClock, "nonsense");
    m.load();
    assert_eq!(settings(&m), Some(Settings { core_mhz: Some(-50), ..Settings::default() }));
    assert_eq!((m.text(Field::Memory), m.text(Field::MaxClock)), ("1000".into(), "2860".into()));
    let expected = "This did not change the GPU. It replaced your changes that were not applied. \
                    Not in it, so left alone: memory offset, power limit, clock lock.";
    assert_eq!(told(&m).2, expected);
    m.discard();
    m.load();
    assert!(!told(&m).2.contains("replaced"));
}

#[test]
fn values_outside_the_limits_are_marked_and_not_clamped() {
    let cases = [
        (Values { core_offset_mhz: Some(1001), ..EMPTY }, Field::Core, "1001"),
        (Values { memory_offset_mhz: Some(-2001), ..EMPTY }, Field::Memory, "-2001"),
        (Values { power_limit_percent: Some(106), ..EMPTY }, Field::Power, "106"),
        (Values { power_limit_percent: Some(-1), ..EMPTY }, Field::Power, "-1"),
        (Values { core_offset_mhz: Some(i64::MAX), ..EMPTY }, Field::Core, "9223372036854775807"),
    ];
    let clocks = |min_mhz, max_mhz| Values {
        clock_lock: Some(Clocks { min_mhz, max_mhz }),
        core_offset_mhz: Some(50),
        ..EMPTY
    };
    let locks = [
        (clocks(2500, 300), Field::MinClock, "2500"),
        (clocks(300, 300), Field::MinClock, "300"),
        (clocks(-1, 300), Field::MinClock, "-1"),
        (clocks(300, 1 << 32), Field::MaxClock, "4294967296"),
    ];
    for (values, field, text) in cases.into_iter().chain(locks) {
        let mut m = with(values);
        m.load();
        assert_eq!(m.text(field), text);
        let row = match field {
            Field::MinClock | Field::MaxClock => Row::Clocks,
            _ => Row::Slider(field),
        };
        assert!(matches!(m.hint(row), Hint::Problem(_)), "{values:?}");
        assert!(!m.can(Act::Apply) && !m.can(Act::Preview), "{values:?}");
        assert!(m.press(Act::Apply).is_none());
        let name = match row {
            Row::Clocks => "clock lock",
            Row::Slider(field) => &field.label().to_lowercase(),
        };
        assert_eq!(m.summary(), format!("Correct the {name} first."));
        // The rest of the profile is there once this is corrected.
        m.edit(field, "290");
        assert_ne!(m.text(field), text);
    }
}

#[test]
fn nothing_is_loaded_while_the_controls_are_blocked() {
    let mut m = with(FULL);
    m.edit(Field::Core, "50");
    let Some(Press::Start(gpu_a)) = m.press(Act::Apply) else { panic!() };
    m.begin(Act::Apply, &gpu_a, at(2)).unwrap();
    assert!(!m.can_file());
    m.load();
    assert!(m.draft().is_none() && m.delete_question(&name("Quiet")).is_none());
    assert_eq!(m.text(Field::Core), "50");
    assert!(entries(&m).is_empty());

    let mut m = with(FULL);
    m.record_check(capabilities(&[]), at(2));
    m.load();
    assert_eq!(m.text(Field::Core), "150");

    let mut m = with(FULL);
    m.record(failed(), poll(2));
    m.load();
    assert!(m.edits.is_empty() && m.picked().is_none());

    let mut m = with(FULL);
    assert!(m.begin_filing() && !m.begin_filing());
    m.load();
    assert!(m.edits.is_empty());
}

#[test]
fn profiles_stay_with_their_gpu() {
    let mut m = with(FULL);
    m.select(b());
    assert!(m.picked().is_none() && m.profile_names().is_empty());
    m.load();
    m.pick(&name("Quiet"));
    m.load();
    assert!(m.edits.is_empty() && settings(&m).is_none());
    m.shelve(&target("b"), Ok(vec![profile("Quiet", READ)]));
    assert_eq!(m.picked().unwrap().settings, READ);
    m.select(a());
    assert_eq!(m.picked().unwrap().settings, FULL);
    m.load();
    m.select(b());
    assert_eq!(settings(&m), None);

    // A list that arrives late goes to the GPU it was read for.
    m.shelve(&target("a"), Ok(vec![]));
    assert_eq!(m.profile_names(), [name("Quiet")]);

    // Without a UUID there is no list, and with it back, there is.
    m.record(info(&[&gpu(0, "a")]), poll(3));
    assert!(m.picked().is_none() && !m.can_file());
    m.record(info(&[&gpu(0, "a"), &gpu(1, "b")]), poll(4));
    assert_eq!(m.picked().unwrap().settings, READ);

    let mut m = ready(&[&set(&gpu(0, "a"), "uuid", "null")]);
    assert!(!m.can_file() && m.draft().is_none());
    assert_eq!(m.profile_hint(), Hint::Plain("Profiles need the UUID of the GPU.".into()));
}

#[test]
fn saving_takes_what_the_controls_show() {
    let mut m = with(FULL);
    assert_eq!(m.draft().unwrap().values, READ);
    m.edit(Field::Core, " -30 ");
    m.edit(Field::MaxClock, "2900");
    let draft = m.draft().unwrap();
    let clock_lock = Some(Clocks { min_mhz: 200, max_mhz: 2900 });
    assert_eq!(draft.values, Values { core_offset_mhz: Some(-30), clock_lock, ..READ });
    assert_eq!(draft.gpu, target("a"));
    let expected = "It will hold: core offset -30 MHz, memory offset +1000 MHz, power limit 100%, \
                    clock lock 200 to 2900 MHz.";
    assert_eq!(draft.detail, expected);
}

#[test]
fn saving_leaves_out_what_is_not_there() {
    let unlocked = set(&gpu(0, "a"), "gpu_clock_lock", r#"{"state":"unlocked"}"#);
    let unlocked = set(&unlocked, "gpu_offset_mhz", "null");
    let mut m = ready(&[&unlocked]);
    m.shelve(&target("a"), Ok(vec![]));
    let draft = m.draft().unwrap();
    assert_eq!(draft.values, Values { core_offset_mhz: None, clock_lock: None, ..READ });
    let expected = "It will hold: memory offset +1000 MHz, power limit 100%.\n\
                    Not known and left out: core offset.\n\
                    nvoc last unlocked the clocks. A profile cannot store that, so it will not unlock \
                    them.";
    assert_eq!(draft.detail, expected);
    // One that was typed can be stored.
    m.edit(Field::MinClock, "300");
    m.edit(Field::MaxClock, "2500");
    let draft = m.draft().unwrap();
    assert_eq!(draft.values.clock_lock, FULL.clock_lock);
    assert!(!draft.detail.contains("unlock"), "{}", draft.detail);

    let unknown = set(&gpu(0, "a"), "gpu_clock_lock", r#"{"state":"unknown"}"#);
    let mut m = ready(&[&unknown]);
    m.shelve(&target("a"), Ok(vec![]));
    let detail = m.draft().unwrap().detail;
    assert!(detail.contains("Not known and left out: clock lock."), "{detail}");
    assert!(!detail.contains("cannot store"), "{detail}");

    let nothing = r#"{"index":0,"name":"A","uuid":"GPU-a"}"#;
    let mut m = ready(&[nothing]);
    m.shelve(&target("a"), Ok(vec![]));
    assert!(m.draft().is_none());
    assert_eq!(told(&m).1, "No profile was saved for 0: A");
}

#[test]
fn says_that_a_high_core_offset_may_need_its_clock_lock() {
    let unstable = "may be unstable without its clock lock";
    let unlocked = set(&gpu(0, "a"), "gpu_clock_lock", r#"{"state":"unlocked"}"#);
    for (core, lock, expected) in [
        ("150", false, true),
        ("1", false, true),
        ("0", false, false),
        ("-5", false, false),
        ("150", true, false),
    ] {
        let mut m = ready(&[&set(&unlocked, "gpu_offset_mhz", core)]);
        m.shelve(&target("a"), Ok(vec![]));
        if lock {
            m.edit(Field::MinClock, "300");
            m.edit(Field::MaxClock, "2500");
        }
        let draft = m.draft().unwrap();
        assert_eq!(draft.detail.contains(unstable), expected, "{core} {}", draft.detail);
        m.shelve(&target("a"), Ok(vec![profile("Quiet", draft.values)]));
        m.pick(&name("Quiet"));
        m.load();
        // The first thing it says, and a warning.
        let (severity, _, detail) = told(&m);
        let first = "A high core offset may be unstable without its clock lock. This did not";
        assert_eq!(detail.starts_with(first), expected, "{detail}");
        assert_eq!(detail.contains(unstable), expected, "{detail}");
        assert_eq!(severity, if expected { Severity::Warning } else { Severity::Info });
        assert!(m.can(Act::Apply));
    }
}

#[test]
fn values_that_could_not_be_applied_cannot_be_saved() {
    let cases = [
        (Field::Power, "200", "Power limit: Allowed"),
        (Field::Core, "", "Core offset: Enter a number."),
        (Field::Memory, "x", "Memory offset: This is not a number."),
        (Field::MinClock, "2860", "Clock lock: The first clock must be below"),
        (Field::MinClock, "", "Clock lock: Enter both clocks."),
    ];
    for (field, text, expected) in cases {
        let mut m = with(FULL);
        m.edit(field, text);
        assert!(m.draft().is_none());
        let (severity, _, detail) = told(&m);
        assert!(severity == Severity::Error && detail.starts_with(expected), "{detail}");
        assert_eq!(m.text(field), text);
    }
}

const LAST: &str = "The GPU has all values of this profile. The clock lock is what nvoc last \
                    applied.";

/// The hint of a profile that the GPU does not have: a short text, and all of it.
fn hint_of(m: &Monitor) -> (bool, String, String) {
    match m.profile_hint() {
        Hint::Pending(text) => (true, text.short, text.full),
        Hint::Plain(text) => (false, text.short, text.full),
        hint => panic!("{hint:?}"),
    }
}

#[test]
fn says_whether_the_gpu_has_the_picked_profile() {
    let mut m = with(Values { power_limit_percent: None, ..FULL });
    let differs = |what: &str| format!("The GPU differs from this profile in: {what}.");
    let three = differs("core offset, memory offset, clock lock");
    let differ = (false, "3 settings differ".into(), three.clone());
    let filled = (true, "Not applied".into(), format!("The controls show this profile. {three}"));
    assert_eq!(hint_of(&m), differ);
    m.load();
    assert_eq!(hint_of(&m), filled);
    // It says nothing about the power limit.
    m.edit(Field::Power, "80");
    assert_eq!(hint_of(&m), filled);
    for text in ["-121", "x", ""] {
        m.edit(Field::Core, text);
        assert_eq!(hint_of(&m), differ);
    }
    // By hand is as good.
    m.edit(Field::Core, " -120 ");
    assert_eq!(hint_of(&m), filled);
    m.discard();
    assert_eq!(hint_of(&m), differ);

    // The GPU gets one after the other.
    m.load();
    let one = set(&gpu(0, "a"), "gpu_offset_mhz", "-120");
    let two = set(&one, "mem_offset_mhz", "2000");
    m.record(info(&[&one, &gpu(1, "b")]), poll(3));
    assert!(hint_of(&m).2.ends_with(&differs("memory offset, clock lock")));
    m.discard();
    assert_eq!(hint_of(&m).1, "2 settings differ");
    m.record(info(&[&two, &gpu(1, "b")]), poll(4));
    assert_eq!(hint_of(&m), (false, "1 setting differs".into(), differs("clock lock")));

    // Another window replaced it.
    m.shelve(&target("a"), Ok(vec![profile("Quiet", READ)]));
    assert_eq!(hint_of(&m).2, differs("core offset, memory offset"));
    assert!(matches!(with(EMPTY).profile_hint(), Hint::Plain(t) if t.short.contains("empty")));
}

#[test]
fn a_profile_is_active_if_the_gpu_has_all_of_it() {
    let active = |full: &str| Hint::Match(Brief::new("Active", full));
    let mut m = with(READ);
    assert_eq!(m.profile_hint(), active(LAST));
    // Whatever the controls show.
    m.load();
    assert_eq!(m.profile_hint(), active(LAST));
    m.edit(Field::Core, "10");
    assert_eq!(m.profile_hint(), active(LAST));
    let m = with(Values { clock_lock: None, ..READ });
    assert_eq!(m.profile_hint(), active("The GPU has all values of this profile."));

    // Nobody knows the lock, or there is none.
    for lock in [r#"{"state":"unknown"}"#, r#"{"state":"unlocked"}"#, "null"] {
        let gpu = set(&gpu(0, "a"), "gpu_clock_lock", lock);
        let mut m = with(READ);
        m.record(info(&[&gpu]), poll(3));
        let lock = "The GPU differs from this profile in: clock lock. nvoc knows of no clock lock.";
        assert_eq!(hint_of(&m), (false, "1 setting differs".into(), lock.into()));
        m.load();
        let shown = format!("The controls show this profile. {lock}");
        assert_eq!(hint_of(&m), (true, "Not applied".into(), shown));
        assert_eq!(m.count(), 1);
        m.shelve(&target("a"), Ok(vec![profile("Quiet", Values { clock_lock: None, ..READ })]));
        assert!(matches!(m.profile_hint(), Hint::Match(_)));
    }
    // An offset that is not read is not the same either.
    let mut m = with(READ);
    m.record(info(&[&set(&gpu(0, "a"), "gpu_offset_mhz", "null")]), poll(3));
    assert_eq!(hint_of(&m).2, "The GPU differs from this profile in: core offset.");
}

#[test]
fn a_profile_is_compared_by_the_watts() {
    let power = |percent| Values { power_limit_percent: Some(percent), ..EMPTY };
    let on = |values, now, limits| {
        let mut m = with(values);
        m.record(info(&[&watts(&gpu(0, "a"), now, limits)]), poll(3));
        m
    };
    let low = [50, 75, 80];
    // 577 W are close to 100%, but not that.
    let mut m = on(power(100), 577, [400, 575, 600]);
    assert_eq!(hint_of(&m).1, "1 setting differs");
    m.load();
    assert_eq!((hint_of(&m).1.as_str(), m.count()), ("Not applied", 1));
    assert_eq!(settings(&m).unwrap().power_percent, Some(100));
    // 93% of 75 W are the same as 92%.
    let mut m = on(power(93), 69, low);
    assert!(matches!(m.profile_hint(), Hint::Match(_)));
    m.load();
    let again = Hint::Again("Same as now, sent anyway.".into());
    assert_eq!((m.hint(Row::Slider(Field::Power)), m.count()), (again, 0));
    assert_eq!(settings(&m).unwrap().power_percent, Some(93));
    // The rest of a profile is still there to be applied once its power limit was.
    let mut m = on(Values { core_offset_mhz: Some(-50), ..power(93) }, 75, low);
    m.load();
    apply(&mut m, &[(Part::PowerLimit, DONE), (Part::GpuOffset, Fate::Unreported)]);
    m.record(info(&[&watts(&gpu(0, "a"), 69, low)]), poll(5));
    assert_eq!((m.edited(Field::Power), m.count()), (false, 1));
    assert_eq!(hint_of(&m).1, "Not applied");
}

#[test]
fn choosing_a_profile_fills_it_in_every_time() {
    let quiet = name("Quiet");
    let mut m = ready(&[&gpu(0, "a"), &gpu(1, "b")]);
    m.shelve(&target("a"), Ok(vec![profile("Quiet", FULL), profile("Loud", READ)]));
    m.choose(&quiet);
    let filled = settings(&m);
    assert_eq!(filled.unwrap().core_mhz, Some(-120));
    assert_eq!(m.picked().unwrap().name, quiet);
    assert_eq!((entries(&m).len(), hint_of(&m).0), (1, true));
    // The same one again, after Discard, after an edit, and just so.
    m.discard();
    assert_eq!(settings(&m), None);
    for text in ["7", "nonsense", "-120"] {
        m.choose(&quiet);
        assert_eq!(settings(&m), filled);
        m.edit(Field::Core, text);
        m.edit(Field::MinClock, "1");
    }
    m.choose(&quiet);
    assert_eq!(settings(&m), filled);
    assert!(told(&m).2.contains("It replaced your changes that were not applied."));
    m.choose(&name("Loud"));
    assert_eq!((settings(&m), m.count()), (Some(READ_SETTINGS), 0));
    // One that is not there changes nothing.
    let before = (m.edits().cloned(), entries(&m));
    m.choose(&name("Gone"));
    assert_eq!((m.edits().cloned(), entries(&m)), before);
    assert_eq!(m.picked().unwrap().name, name("Loud"));
}

#[test]
fn choosing_a_profile_does_nothing_while_the_controls_are_blocked() {
    let block: [fn(&mut Monitor); 4] = [
        |m| {
            let Some(Press::Start(gpu)) = m.press(Act::Apply) else { panic!() };
            m.begin(Act::Apply, &gpu, at(2)).unwrap();
        },
        |m| m.record(failed(), poll(3)),
        |m| m.record_check(capabilities(&[]), at(2)),
        |m| assert!(m.begin_filing()),
    ];
    for block in block {
        let mut m = with(FULL);
        m.shelve(&target("a"), Ok(vec![profile("Quiet", FULL), profile("Loud", READ)]));
        m.edit(Field::Core, "50");
        block(&mut m);
        let before = (m.edits.clone(), entries(&m));
        m.choose(&name("Loud"));
        assert_eq!((m.edits.clone(), entries(&m)), before);
        // The list shows this one again.
        m.record(both(), poll(4));
        assert_eq!(m.picked().unwrap().name, name("Quiet"));
        assert_eq!(m.text(Field::Core), "50");
    }
}

#[test]
fn nothing_is_filled_in_unless_a_profile_is_chosen() {
    let mut m = ready(&[&gpu(0, "a"), &gpu(1, "b")]);
    let list = || Ok(vec![profile("Quiet", FULL), profile("Loud", READ)]);
    m.shelve(&target("a"), list());
    m.shelve(&target("b"), list());
    assert!(m.picked().is_none() && m.edits.is_empty());
    m.choose(&name("Quiet"));
    m.discard();
    m.select(b());
    m.select(a());
    m.shelve(&target("a"), Ok(vec![profile("Quiet", Values { core_offset_mhz: Some(1), ..FULL })]));
    m.record(both(), poll(3));
    assert_eq!(m.picked().unwrap().name, name("Quiet"));
    assert!(m.edits.is_empty() && !hint_of(&m).0);
}

#[test]
fn saving_picks_the_profile_and_marks_nothing() {
    let mut m = with(FULL);
    m.edit(Field::Memory, "2000");
    let edits = m.edits().cloned();
    let draft = m.draft().unwrap();
    let new = profile("New", draft.values);
    m.begin_filing();
    m.finish_filing(&draft.gpu, Edit::Save(new.clone()), Ok(()), Ok(vec![new.clone()]));
    assert_eq!((m.picked(), m.edits().cloned()), (Some(&new), edits));
    // It is what the controls show.
    assert_eq!((hint_of(&m).0, m.count()), (true, 1));
    m.discard();
    let draft = m.draft().unwrap();
    m.begin_filing();
    let new = profile("New", draft.values);
    m.finish_filing(&draft.gpu, Edit::Replace(new.clone()), Ok(()), Ok(vec![new]));
    assert_eq!(
        (m.profile_hint(), m.can_discard()),
        (Hint::Match(Brief::new("Active", LAST)), false)
    );
}

#[test]
fn renaming_and_deleting_need_no_choice() {
    let list = |names: &[&str]| Ok(names.iter().map(|n| profile(n, FULL)).collect::<Vec<_>>());
    let mut m = with(FULL);
    m.shelve(&target("a"), list(&["Quiet", "Loud"]));
    m.edit(Field::Core, "50");
    let mut finish = |edit, left: &[&str]| {
        assert!(m.begin_filing());
        m.finish_filing(&target("a"), edit, Ok(()), list(left));
        assert_eq!((m.text(Field::Core), m.count()), ("50".into(), 1));
        m.picked().map(|p| p.name.to_string())
    };
    // The picked one stays, whatever happens to others.
    let rename = |from, to| Edit::Rename(name(from), name(to));
    assert_eq!(finish(rename("Loud", "Max"), &["Quiet", "Max"]).as_deref(), Some("Quiet"));
    assert_eq!(finish(Edit::Delete(name("Max")), &["Quiet"]).as_deref(), Some("Quiet"));
    assert_eq!(finish(rename("Quiet", "Still"), &["Still"]).as_deref(), Some("Still"));
    assert_eq!(finish(Edit::Delete(name("Still")), &["Quiet"]), None);
    assert_eq!(finish(rename("Quiet", "Loud"), &["Loud"]), None);
}

#[test]
fn a_file_that_cannot_be_read_blocks_the_profiles_and_nothing_else() {
    let mut m = with(FULL);
    m.shelve(&target("a"), Err(broken()));
    assert_eq!(
        m.profile_hint(),
        Hint::Problem(Brief::new(
            "The file with the profiles cannot be read. It is left as it is.",
            "/x/GPU-a.json: No space left. It is left as it is.",
        ))
    );
    assert_eq!(m.profile_placeholder(), "Not readable");
    assert!(!m.can_file() && m.picked().is_none() && m.draft().is_none());
    m.edit(Field::Core, "50");
    assert!(m.can(Act::Apply) && m.can(Act::Reset));
    // The choice is still there once the file is mended, unless the profile is gone.
    m.shelve(&target("a"), Ok(vec![profile("Quiet", FULL)]));
    assert_eq!(m.picked().unwrap().name, name("Quiet"));
    m.shelve(&target("a"), Ok(vec![profile("Other", FULL)]));
    assert!(m.picked().is_none());
}

#[test]
fn replacing_and_deleting_ask_first() {
    let mut m = with(FULL);
    let (new, old) = (profile("Quiet", READ), profile("Quiet", FULL));
    assert!(m.begin_filing());
    let taken = Err(profiles::Error::Taken);
    let asked =
        m.finish_filing(&target("a"), Edit::Save(new.clone()), taken, Ok(vec![old.clone()]));
    let (question, edit) = asked.unwrap();
    assert_eq!(edit, Edit::Replace(new.clone()));
    assert_eq!((question.target, question.title.as_str()), (target("a"), "Replace “Quiet”?"));
    assert!(question.detail.starts_with("For 0: A.\nNow it holds: "), "{}", question.detail);
    assert!(question.detail.contains("core offset -120 MHz"));
    assert!(question.detail.contains("core offset +150 MHz"));
    assert!(entries(&m).is_empty() && !m.filing);

    let (question, edit) = m.delete_question(&name("Quiet")).unwrap();
    assert_eq!((question.title.as_str(), edit), ("Delete “Quiet”?", Edit::Delete(name("Quiet"))));
    assert_eq!(question.target, target("a"));
    assert!(question.detail.starts_with("For 0: A.\n"));

    let question = m.rename_question(&name("Quiet")).unwrap();
    assert_eq!(question.title, "Rename “Quiet”");
    assert_eq!((question.target, question.detail.as_str()), (target("a"), "For 0: A."));
    let gone = name("Gone");
    assert!(m.delete_question(&gone).is_none() && m.rename_question(&gone).is_none());
}

#[test]
fn a_list_whose_read_was_cancelled_is_read_again() {
    let mut m = with(FULL);
    assert_eq!(m.begin_listing(), Some(target("a")));
    assert_eq!(m.begin_listing(), None);
    // Its read has not ended when a change of GPU A starts, which stops it.
    m.select(b());
    assert_eq!(m.begin_listing(), Some(target("b")));
    assert!(m.begin_filing());
    assert_eq!(m.begin_listing(), None);
    m.finish_filing(&target("a"), Edit::Delete(name("Quiet")), Ok(()), Ok(vec![]));
    assert_eq!(m.begin_listing(), Some(target("b")));
    assert_eq!(m.begin_listing(), None);
    m.forget_listing();
    assert_eq!(m.begin_listing(), Some(target("b")));
}

#[test]
fn a_change_that_was_made_picks_its_profile() {
    let mut m = with(FULL);
    let mut finish = |edit, list| {
        assert!(m.begin_filing());
        assert!(m.finish_filing(&target("a"), edit, Ok(()), Ok(list)).is_none());
        let picked = m.picked().map(|p| p.name.to_string());
        (told(&m).1, picked.unwrap_or_default())
    };
    let (quiet, loud) = (profile("Quiet", FULL), profile("Loud", READ));
    let saved = finish(Edit::Save(loud.clone()), vec![quiet.clone(), loud.clone()]);
    assert_eq!(saved, ("“Loud” was saved for 0: A".into(), "Loud".into()));
    let max = profile("Max", READ);
    let renamed = finish(Edit::Rename(name("Loud"), name("Max")), vec![quiet.clone(), max]);
    assert_eq!(renamed, ("“Loud” was renamed to “Max” for 0: A".into(), "Max".into()));
    let deleted = finish(Edit::Delete(name("Max")), vec![quiet]);
    assert_eq!(deleted, ("“Max” was deleted for 0: A".into(), String::new()));
    assert!(m.edits.is_empty());
}

#[test]
fn a_change_that_failed_is_an_error_with_the_path() {
    let mut m = with(FULL);
    m.begin_filing();
    let list = vec![profile("Quiet", FULL)];
    m.finish_filing(&target("a"), Edit::Delete(name("Quiet")), Err(broken()), Ok(list));
    let expected = (
        Severity::Error,
        "“Quiet” was not deleted for 0: A".into(),
        "/x/GPU-a.json: No space left.".to_string(),
    );
    assert_eq!(told(&m), expected);
    assert!(m.picked().is_some() && m.can_file());
    m.edit(Field::Core, "50");
    m.select(b());
    assert_eq!(told(&m), expected);
}

#[test]
fn names_are_checked_while_they_are_typed() {
    let m = with(FULL);
    let check = |text, old: Option<&str>| {
        let (name, note) = m.check_name(text, old.map(name).as_ref());
        (name.map(|n| n.to_string()).unwrap_or_default(), note)
    };
    assert_eq!(check(" New ", None), ("New".into(), String::new()));
    assert_eq!(check("  ", None), (String::new(), "Enter a name.".into()));
    let (taken, note) = check("Quiet", None);
    assert!(taken == "Quiet" && note.contains("asked before"));
    assert_eq!(check("Quiet", Some("Quiet")), ("Quiet".into(), String::new()));
    let (taken, note) = check("Quiet", Some("Other"));
    assert!(taken.is_empty() && note.contains("already"));
}

#[test]
fn says_that_a_clock_lock_is_not_sent_with_a_new_core_offset() {
    let hint = |m: &Monitor| m.hint(Row::Clocks);
    let mut m = ready(&[&gpu(0, "a")]);
    m.edit(Field::Memory, "0");
    assert!(matches!(hint(&m), Hint::Plain(_)));
    m.edit(Field::Core, "50");
    let expected = Brief::new(
        "Clock lock not sent, may be out of date. Retype it to send it.",
        "The clock lock is not sent, and the recorded 200 to 2860 MHz may be out of date. Retype \
         one of the clocks to send both.",
    );
    assert_eq!(hint(&m), Hint::Note(expected));
    assert!(m.can(Act::Apply) && settings(&m).unwrap().clocks_mhz.is_none());
    // As it says, typing the same again is enough, whichever of the two it is.
    for (field, same) in [(Field::MinClock, "200"), (Field::MaxClock, "2860")] {
        let mut m = ready(&[&gpu(0, "a")]);
        m.edit(Field::Core, "50");
        for typed in ["", "2", same] {
            m.edit(field, typed);
        }
        assert!(matches!(hint(&m), Hint::Again(_)));
        assert_eq!(settings(&m).unwrap().clocks_mhz, Some((200, 2860)));
        m.record(info(&[&gpu(0, "a")]), poll(3));
        assert_eq!(settings(&m).unwrap().clocks_mhz, Some((200, 2860)));
    }
    m.edit(Field::MaxClock, "2860");
    assert!(matches!(hint(&m), Hint::Again(_)));
    m.edit(Field::MaxClock, "");
    assert!(matches!(hint(&m), Hint::Problem(_)));
    m.edit(Field::MinClock, "");
    m.discard();
    m.edit(Field::Core, "50");
    m.edit(Field::Core, "150");
    assert!(matches!(hint(&m), Hint::Plain(_)));

    const UNKNOWN: [&str; 2] = [
        "No clock lock sent or known. Enter both clocks to send one.",
        "No clock lock is sent, and none is known. Enter both clocks to send one.",
    ];
    const UNLOCKED: [&str; 2] = [
        "No clock lock is sent. Enter both clocks to send one.",
        "No clock lock is sent, and nvoc last unlocked the clocks. Enter both clocks to send one.",
    ];
    let locks = [
        (r#"{"state":"unlocked"}"#, UNLOCKED),
        (r#"{"state":"unknown"}"#, UNKNOWN),
        ("null", UNKNOWN),
    ];
    for (lock, [short, full]) in locks {
        let mut m = ready(&[&set(&gpu(0, "a"), "gpu_clock_lock", lock)]);
        m.edit(Field::Core, "50");
        assert_eq!(hint(&m), Hint::Note(Brief::new(short, full)));
        assert!(m.can(Act::Apply) && settings(&m).unwrap().clocks_mhz.is_none());
        m.edit(Field::MinClock, "300");
        assert!(!m.can(Act::Apply));
        m.edit(Field::MaxClock, "2500");
        assert_eq!(settings(&m).unwrap().clocks_mhz, Some((300, 2500)));
    }

    // Also when the offset came from a profile without a clock lock.
    let mut m = with(Values { core_offset_mhz: Some(50), ..EMPTY });
    m.load();
    assert!(matches!(hint(&m), Hint::Note(_)));
}

#[test]
fn a_saved_profile_is_sent_only_by_apply_and_with_its_clock_lock() {
    let stage = Stage::new("profile");
    let args = "-d GPU-a --clocks=200,2860 --offset=50 --memory-offset=1000 --power=100 --json";
    stage.expect(args);
    let store = Store::new(Some(stage.dir().join("config")));
    let mut m = ready(&[&gpu(0, "a"), &gpu(1, "b")]);
    m.shelve(&target("a"), store.list(&target("a")));
    m.edit(Field::Core, "50");
    let draft = m.draft().unwrap();
    let edit = Edit::Save(Profile { name: name("--power=600"), settings: draft.values });
    let result = store.change(&draft.gpu, &edit);
    m.begin_filing();
    m.finish_filing(&draft.gpu, edit, result, store.list(&draft.gpu));
    m.discard();
    m.load();
    assert!(stage.log("pkexec").is_empty());
    let Some(Press::Start(meant)) = m.press(Act::Apply) else { panic!() };
    let Some(Job::Write(change)) = m.begin(Act::Apply, &meant, at(2)) else { panic!() };
    stage.run(&change);
    assert_eq!(stage.log("nvoc"), [args, "done"]);
}
