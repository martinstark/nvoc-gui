use super::*;
use crate::nvoc::{Action, Settings};

/// A GPU at +150 and +1000 MHz, 575 of 400 to 600 W and locked to 200–2860 MHz.
pub fn gpu(index: u32, letter: &str) -> String {
    format!(
        r#"{{"index":{index},"name":"{}","uuid":"GPU-{letter}",
        "gpu_clock_lock":{{"state":"locked","min_mhz":200,"max_mhz":2860}},
        "gpu_offset_mhz":150,"gpu_offset_min_mhz":-1000,"gpu_offset_max_mhz":1000,
        "mem_offset_mhz":1000,"mem_offset_min_mhz":-2000,"mem_offset_max_mhz":6000,
        "power_limit_w":575,"power_limit_percent":100,
        "power_min_w":400,"power_default_w":575,"power_max_w":600}}"#,
        letter.to_uppercase()
    )
}

pub fn set(gpu: &str, field: &str, value: &str) -> String {
    let (before, rest) = gpu.split_once(&format!(r#""{field}":"#)).unwrap();
    let old = if rest.starts_with('{') {
        rest.find('}').unwrap() + 1
    } else {
        rest.find([',', '}']).unwrap()
    };
    format!(r#"{before}"{field}":{value}{}"#, &rest[old..])
}

/// Reads `gpus` once, with an nvoc that can do everything.
pub fn ready(gpus: &[&str]) -> Monitor {
    let mut m = monitor([info(gpus)]);
    m.record_check(capabilities(&["apply.json", "reset.json"]), at(1));
    m
}

/// What Apply would send for the selected GPU.
pub fn settings(m: &Monitor) -> Option<Settings> {
    match m.change(Act::Apply)?.action {
        Action::Apply(settings) => Some(settings),
        Action::Reset { .. } => panic!(),
    }
}

fn hint(m: &Monitor, field: Field) -> Hint {
    let row = match field {
        Field::MinClock | Field::MaxClock => Row::Clocks,
        _ => Row::Slider(field),
    };
    m.hint(row)
}

fn problem(m: &Monitor, field: Field) -> String {
    let hint = hint(m, field);
    let Hint::Problem(problem) = hint else { panic!("{hint:?}") };
    assert!(!m.can(Act::Apply) && !m.can(Act::Preview));
    problem.full
}

const NONE: Settings = Settings {
    clocks_mhz: None,
    core_mhz: None,
    memory_mhz: None,
    power_percent: None,
    xbar_mhz: None,
    sys_mhz: None,
    xbar_mv: None,
    sys_mv: None,
};

#[test]
fn only_what_was_changed_is_sent() {
    let mut m = ready(&[&gpu(0, "a")]);
    assert_eq!(settings(&m), None);
    m.edit(Field::Core, "-120");
    assert_eq!(settings(&m), Some(Settings { core_mhz: Some(-120), ..NONE }));
    m.edit(Field::Power, "90");
    let two = Settings { core_mhz: Some(-120), power_percent: Some(90), ..NONE };
    assert_eq!(settings(&m), Some(two));
    m.edit(Field::Core, "150");
    assert_eq!(settings(&m), Some(Settings { power_percent: Some(90), ..NONE }));
    // One clock takes the other one along.
    m.edit(Field::MaxClock, "2900");
    m.edit(Field::Power, "100");
    assert_eq!(settings(&m), Some(Settings { clocks_mhz: Some((200, 2900)), ..NONE }));
    m.edit(Field::Memory, "0");
    let two = Settings { clocks_mhz: Some((200, 2900)), memory_mhz: Some(0), ..NONE };
    assert_eq!(settings(&m), Some(two));
}

#[test]
fn an_edit_back_to_the_reading_is_no_change() {
    let mut m = ready(&[&gpu(0, "a")]);
    for (field, other, same) in
        [(Field::Core, "160", " +150"), (Field::Memory, "", "1000"), (Field::Power, "101", "100")]
    {
        m.edit(field, other);
        assert!(m.can_discard());
        m.edit(field, same);
        assert_eq!((m.can_discard(), m.can(Act::Apply)), (false, false), "{field:?}");
        assert_eq!(m.summary(), "No changes.");
    }
}

#[test]
fn edits_are_marked_until_they_are_discarded() {
    let mut m = ready(&[&gpu(0, "a")]);
    assert_eq!(hint(&m, Field::Core), Hint::Plain("-1000 to +1000 MHz".into()));
    assert_eq!(hint(&m, Field::Power), Hint::Plain("69% (400 W) to 105% (600 W)".into()));
    m.edit(Field::Core, "200");
    m.edit(Field::Power, "90");
    m.edit(Field::MinClock, "300");
    m.edit(Field::MaxClock, "2000");
    assert_eq!(hint(&m, Field::Core), Hint::Pending("+150 → +200 MHz".into()));
    assert_eq!(hint(&m, Field::Power), Hint::Pending("100% (575 W) → 90% (517 W)".into()));
    let Hint::Pending(lock) = hint(&m, Field::MinClock) else { panic!() };
    assert_eq!(lock.short, "200–2860 → 300–2000 MHz");
    assert!(lock.full.ends_with("MHz. Only Reset can unlock the clocks again."));
    assert_eq!((m.summary().as_str(), m.count()), ("", 3));
    // The label stays at what nvoc reports.
    assert_eq!(now(&m)[0].summary().short, "+150");
    m.discard();
    assert_eq!((m.can_discard(), m.text(Field::Core).as_str()), (false, "150"));
}

#[test]
fn wrong_input_is_explained_and_kept() {
    let mut m = ready(&[&gpu(0, "a")]);
    for (field, text, why) in [
        (Field::Core, "1001", "Allowed: -1000 to +1000 MHz."),
        (Field::Core, "-1001", "Allowed: -1000 to +1000 MHz."),
        (Field::Core, "99999999999999999999", "Allowed: -1000 to +1000 MHz."),
        (Field::Core, "1.5", "Enter a whole number."),
        (Field::Core, "1o", "This is not a number."),
        (Field::Core, " ", "Enter a number."),
        (Field::Memory, "6001", "Allowed: -2000 to +6000 MHz."),
        (Field::Power, "68", "Allowed: 69% (400 W) to 105% (600 W)."),
        (Field::Power, "106", "Allowed: 69% (400 W) to 105% (600 W)."),
        (Field::MinClock, "-1", "This cannot be negative."),
        (Field::MinClock, "2860", "The first clock must be below the second."),
        (Field::MaxClock, "5000000000", "This number is too large."),
        (Field::MaxClock, "", "Enter both clocks."),
    ] {
        m.edit(field, text);
        assert_eq!(problem(&m, field), why, "{text}");
        assert_eq!(m.text(field), text);
        let name = match field {
            Field::MinClock | Field::MaxClock => "clock lock",
            _ => &field.label().to_lowercase(),
        };
        assert_eq!(m.summary(), format!("Correct the {name} first."));
        m.discard();
    }
    m.edit(Field::MinClock, "");
    m.edit(Field::MaxClock, "");
    assert_eq!(problem(&m, Field::MinClock), "Only Reset can unlock the clocks.");
}

#[test]
fn a_limit_that_nvoc_does_not_report_is_not_made_up() {
    let mut a = gpu(0, "a");
    for field in ["gpu_offset_min_mhz", "mem_offset_max_mhz", "power_default_w"] {
        a = set(&a, field, "null");
    }
    let mut m = ready(&[&a]);
    for field in [Field::Core, Field::Memory, Field::Power] {
        assert_eq!(m.slider(field), None);
        assert_eq!(hint(&m, field), Hint::Plain("nvoc does not report the limits.".into()));
    }
    m.edit(Field::Core, "5000");
    m.edit(Field::Power, "300");
    assert_eq!(hint(&m, Field::Power), Hint::Pending("100% (575 W) → 300%".into()));
    let sent = Settings { core_mhz: Some(5000), power_percent: Some(300), ..NONE };
    assert_eq!(settings(&m), Some(sent));
    m.edit(Field::Core, "3000000000");
    assert_eq!(problem(&m, Field::Core), "This number is too large.");
}

#[test]
fn unlocked_clocks_need_both_values() {
    let mut m = ready(&[&set(&gpu(0, "a"), "gpu_clock_lock", r#"{"state":"unlocked"}"#)]);
    assert_eq!(m.text(Field::MinClock), "");
    m.edit(Field::MinClock, "300");
    assert_eq!(problem(&m, Field::MinClock), "Enter both clocks.");
    m.edit(Field::MaxClock, "2000");
    assert_eq!(settings(&m), Some(Settings { clocks_mhz: Some((300, 2000)), ..NONE }));
    m.edit(Field::MinClock, "");
    m.edit(Field::MaxClock, "");
    assert!(!m.can_discard());
}

#[test]
fn power_follows_the_whole_watts_of_nvoc() {
    // 600 of 575 W is 104.3%, which nvoc reports as 104%, but 104% would only give 598 W.
    let at_max = set(&set(&gpu(0, "a"), "power_limit_w", "600"), "power_limit_percent", "104");
    let mut m = ready(&[&at_max]);
    assert_eq!(m.text(Field::Power), "105");
    assert_eq!(m.slider(Field::Power).unwrap().range, 69..=105);
    m.edit(Field::Power, "104");
    assert_eq!(hint(&m, Field::Power), Hint::Pending("105% (600 W) → 104% (598 W)".into()));
    m.edit(Field::Power, "69");
    assert_eq!(hint(&m, Field::Power), Hint::Pending("105% (600 W) → 69% (400 W)".into()));
    // No percentage gives 599 W.
    let odd = set(&set(&gpu(0, "a"), "power_limit_w", "599"), "power_limit_percent", "104");
    let mut m = ready(&[&odd]);
    assert_eq!(m.text(Field::Power), "104");
    m.edit(Field::Power, "105");
    assert_eq!(hint(&m, Field::Power), Hint::Pending("599 W → 105% (600 W)".into()));
}

/// `gpu` with these watts and limits, and the percentage that nvoc rounds them to.
pub fn watts(gpu: &str, now: i64, [min, default, max]: [i64; 3]) -> String {
    let values = [
        ("power_limit_w", now),
        ("power_limit_percent", 100 * now / default),
        ("power_min_w", min),
        ("power_default_w", default),
        ("power_max_w", max),
    ];
    values.iter().fold(gpu.to_owned(), |gpu, (key, value)| set(&gpu, key, &value.to_string()))
}

#[test]
fn watts_between_two_percentages_are_neither_of_them() {
    let mut m = ready(&[&watts(&gpu(0, "a"), 577, [400, 575, 600])]);
    // That is what there is to show, but it is no edit and not set.
    assert_eq!((m.text(Field::Power).as_str(), m.can_discard()), ("100", false));
    let track = m.slider(Field::Power).unwrap();
    assert!(track.value > 100.3 && track.value < 100.4 && track.change().is_none());
    m.edit(Field::Power, "100");
    assert_eq!(hint(&m, Field::Power), Hint::Pending("577 W → 100% (575 W)".into()));
    assert_eq!((m.count(), m.differs(Field::Power)), (1, true));
    assert!(m.slider(Field::Power).unwrap().change().is_some());
    assert_eq!(settings(&m), Some(Settings { power_percent: Some(100), ..NONE }));
    // The next whole ones, on either side.
    for (up, text) in [(false, "100"), (true, "101")] {
        m.discard();
        m.step(Field::Power, up);
        assert_eq!((m.text(Field::Power).as_str(), m.count()), (text, 1));
    }
    // The mouse can go back to what is set, which is no edit.
    let at = m.slider(Field::Power).unwrap().applied_mark().unwrap();
    m.drag(Field::Power, at, 3000.);
    assert_eq!((m.text(Field::Power).as_str(), m.can_discard()), ("100", false));
}

#[test]
fn percentages_with_the_same_watts_are_the_same() {
    // 92% and 93% of 75 W are 69 W.
    let mut m = ready(&[&watts(&gpu(0, "a"), 69, [50, 75, 80])]);
    assert_eq!(m.text(Field::Power), "92");
    m.edit(Field::Power, "93");
    assert_eq!((m.can_discard(), m.count(), m.can(Act::Apply)), (false, 0, false));
    // The text stays while someone types, and is what is saved as soon as they leave.
    assert_eq!(m.correction(Field::Power, "93", true), None);
    assert_eq!(m.correction(Field::Power, "93", false).as_deref(), Some("92"));
    assert_eq!(m.correction(Field::Core, " 150", false), None);
    // A step does not get stuck there, and one back to it is no edit.
    for (up, text) in [(true, "94"), (false, "91")] {
        m.step(Field::Power, up);
        assert_eq!((m.text(Field::Power).as_str(), m.count()), (text, 1));
        m.step(Field::Power, !up);
        assert_eq!((m.text(Field::Power).as_str(), m.can_discard()), ("92", false));
    }
    // What is out of range is wrong, even if nvoc would turn it into the same.
    let mut m = ready(&[&watts(&gpu(0, "a"), 80, [50, 75, 80])]);
    m.edit(Field::Power, "200");
    assert_eq!(problem(&m, Field::Power), "Allowed: 67% (50 W) to 107% (80 W).");
    m.edit(Field::Power, "9223372036854775807");
    assert_eq!(problem(&m, Field::Power), "Allowed: 67% (50 W) to 107% (80 W).");
}

#[test]
fn a_poll_never_overwrites_an_edit() {
    let mut m = ready(&[&gpu(0, "a")]);
    m.edit(Field::Core, "200");
    let changed = set(&set(&gpu(0, "a"), "gpu_offset_mhz", "300"), "mem_offset_mhz", "500");
    m.record(info(&[&changed]), poll(2));
    assert_eq!((m.text(Field::Core), m.text(Field::Memory)), ("200".into(), "500".into()));
    assert_eq!(settings(&m), Some(Settings { core_mhz: Some(200), ..NONE }));
    // New limits are checked too.
    m.record(info(&[&set(&changed, "gpu_offset_max_mhz", "180")]), poll(3));
    assert_eq!(problem(&m, Field::Core), "Allowed: -1000 to +180 MHz.");
    // Somebody else set the same.
    m.record(info(&[&set(&changed, "gpu_offset_mhz", "200")]), poll(4));
    assert!(!m.can_discard());
    // Then it follows the reading again.
    m.record(info(&[&gpu(0, "a")]), poll(5));
    assert_eq!(m.text(Field::Core), "150");
}

#[test]
fn typing_is_not_disturbed() {
    let mut m = ready(&[&gpu(0, "a")]);
    assert_eq!(m.correction(Field::Core, "", true).as_deref(), Some("150"));
    for typed in ["-", "", "1x", "+200", "150 "] {
        m.edit(Field::Core, typed);
        m.record(info(&[&gpu(0, "a")]), poll(2));
        assert_eq!(m.correction(Field::Core, typed, true), None, "{typed}");
    }
    m.edit(Field::Core, "7");
    m.discard();
    assert_eq!(m.correction(Field::Core, "7", true).as_deref(), Some("150"));
}

#[test]
fn edits_stay_with_their_gpu() {
    let mut m = ready(&[&gpu(0, "a"), &gpu(1, "b")]);
    m.edit(Field::Core, "-120");
    m.select(b());
    assert_eq!((m.text(Field::Core).as_str(), m.can(Act::Apply)), ("150", false));
    m.edit(Field::Memory, "0");
    let change = m.change(Act::Apply).unwrap();
    assert_eq!(change.args(false), ["-d", "GPU-b", "--memory-offset=0", "--json"]);
    // The indices swap.
    m.record(info(&[&gpu(0, "b"), &gpu(1, "a")]), poll(2));
    assert_eq!(m.change(Act::Apply).unwrap(), change);
    m.select(a());
    let args = m.change(Act::Apply).unwrap().args(false);
    assert_eq!(args, ["-d", "GPU-a", "--offset=-120", "--json"]);
    m.discard();
    m.select(b());
    assert_eq!(m.change(Act::Apply).unwrap(), change);
}

#[test]
fn a_gpu_that_is_gone_keeps_its_edits_but_takes_none() {
    let mut m = ready(&[&gpu(0, "a"), &gpu(1, "b")]);
    m.edit(Field::Core, "-120");
    let unreadable = r#"{"index":0,"name":"A","uuid":"GPU-a","error":"lost"}"#;
    for reading in [info(&[&gpu(0, "b")]), info(&[unreadable]), failed()] {
        m.record(reading, poll(2));
        assert_eq!(m.blocked(), Some("There is no current reading."));
        for act in [Act::Preview, Act::Apply, Act::Reset] {
            assert!(!m.can(act));
        }
        m.edit(Field::Core, "7");
        m.edit(Field::Memory, "7");
        m.step(Field::Core, true);
        m.discard();
        assert_eq!(hint(&m, Field::Core), Hint::Pending("Not applied".into()));
        assert_eq!(m.text(Field::Core), "-120");
        m.record(info(&[&gpu(0, "a")]), poll(3));
        assert_eq!(settings(&m), Some(Settings { core_mhz: Some(-120), ..NONE }));
    }
}

#[test]
fn steps_stop_at_the_limits() {
    let mut m = ready(&[&gpu(0, "a")]);
    m.step(Field::Core, true);
    assert_eq!(m.text(Field::Core), "160");
    m.edit(Field::Core, "995");
    m.step(Field::Core, true);
    assert_eq!(m.text(Field::Core), "1000");
    m.edit(Field::Core, "9999");
    m.step(Field::Core, true);
    assert_eq!(m.text(Field::Core), "9999");
    m.step(Field::Core, false);
    assert_eq!(m.text(Field::Core), "1000");
    m.edit(Field::Core, "x");
    m.step(Field::Core, true);
    assert_eq!(m.text(Field::Core), "x");
    m.step(Field::Power, false);
    assert_eq!(m.text(Field::Power), "99");
    m.edit(Field::MinClock, "4");
    m.step(Field::MinClock, false);
    assert_eq!(m.text(Field::MinClock), "0");
}

#[test]
fn nothing_is_edited_without_an_nvoc_that_can_apply_or_without_a_uuid() {
    let mut m = monitor([info(&[&gpu(0, "a")])]);
    let blocked = |m: &mut Monitor| {
        m.edit(Field::Core, "1");
        m.step(Field::Core, true);
        assert!(!m.can(Act::Apply) && !m.can(Act::Preview) && !m.can_discard());
        assert_eq!(m.text(Field::Core), "150");
        m.blocked().unwrap()
    };
    assert_eq!(blocked(&mut m), "Checking what this nvoc supports…");
    m.record_check(Err(Error::Usage("x".into())), at(1));
    assert_eq!(blocked(&mut m), "This nvoc is too old to change settings.");
    m.record_check(capabilities(&["reset.json"]), at(1));
    assert_eq!(blocked(&mut m), "This nvoc is too old to change settings.");
    m.record_check(Err(Error::Failed("x".into())), at(1));
    assert_eq!(blocked(&mut m), "It is not known what this nvoc supports.");
    for uuid in ["null", r#""""#, r#""all""#, r#""0""#] {
        let mut m = ready(&[&set(&gpu(0, "a"), "uuid", uuid)]);
        assert_eq!(blocked(&mut m), "nvoc gives no UUID for this GPU.");
        assert!(!m.can(Act::Reset) && m.reset_question().is_none());
    }
}

#[test]
fn an_nvoc_without_reset_can_still_apply() {
    let mut m = ready(&[&gpu(0, "a")]);
    m.record_check(capabilities(&["apply.json"]), at(1));
    m.edit(Field::Core, "1");
    assert!(m.can(Act::Apply) && !m.can(Act::Reset) && m.notice().is_some());
    assert_eq!(m.summary(), "The clock lock is not sent.");
}

/// The hint about it may be scrolled out of view.
#[test]
fn the_summary_says_when_an_offset_is_sent_without_the_clock_lock() {
    let lock = |json| set(&gpu(0, "a"), "gpu_clock_lock", json);
    for (gpu, said) in [
        (gpu(0, "a"), "The clock lock is not sent."),
        (lock(r#"{"state":"unlocked"}"#), "No clock lock is sent."),
        (lock(r#"{"state":"unknown"}"#), "No clock lock is sent."),
        (lock("null"), "No clock lock is sent."),
    ] {
        let mut m = ready(&[&gpu]);
        let noted = |m: &Monitor| matches!(hint(m, Field::MinClock), Hint::Note(_));
        m.edit(Field::Memory, "0");
        assert_eq!((m.summary().as_str(), noted(&m)), ("", false));
        m.edit(Field::Core, "160");
        assert_eq!((m.summary().as_str(), noted(&m)), (said, true));
        m.edit(Field::MinClock, "300");
        m.edit(Field::MaxClock, "2000");
        assert_eq!((m.summary().as_str(), noted(&m)), ("", false));
    }
}

#[test]
fn the_summary_names_what_to_correct_from_the_top() {
    let mut m = ready(&[&gpu(0, "a")]);
    let fields = [Field::Core, Field::Memory, Field::Power, Field::MaxClock];
    fields.iter().for_each(|&field| m.edit(field, "x"));
    let names = ["core offset", "memory offset", "power limit", "clock lock"];
    for ((field, right), name) in fields.into_iter().zip(["160", "0", "90", "2900"]).zip(names) {
        assert_eq!(m.summary(), format!("Correct the {name} first."));
        assert!(!m.can(Act::Apply));
        m.edit(field, right);
    }
    assert_eq!(m.summary(), "");
    assert!(m.can(Act::Apply));
}

fn clocks(m: &Monitor) -> Option<(u32, u32)> {
    settings(m).and_then(|s| s.clocks_mhz)
}

#[test]
fn a_typed_clock_lock_is_sent_even_if_it_was_the_last_one() {
    let mut m = ready(&[&gpu(0, "a")]);
    m.edit(Field::Core, "300");
    // As the input reports it while someone types the same number again.
    for typed in ["", "2", "28", "286", "2860"] {
        m.edit(Field::MaxClock, typed);
    }
    let sent = Settings { clocks_mhz: Some((200, 2860)), core_mhz: Some(300), ..NONE };
    assert_eq!(settings(&m), Some(sent));
    let Hint::Again(again) = hint(&m, Field::MaxClock) else { panic!() };
    assert_eq!(again.short, "As last applied, sent anyway.");
    assert!(again.full.ends_with("since the lock cannot be read back."), "{}", again.full);
    // Only the core offset changes something.
    assert_eq!((m.summary().as_str(), m.count()), ("", 1));
    // Readings do not take it back.
    m.record(info(&[&gpu(0, "a")]), poll(2));
    assert_eq!(clocks(&m), Some((200, 2860)));
    m.discard();
    assert!(!m.can_discard());
}

#[test]
fn a_reading_does_not_change_the_other_half_of_a_typed_lock() {
    let mut m = ready(&[&gpu(0, "a")]);
    m.edit(Field::MaxClock, "2900");
    let lock = |json| set(&gpu(0, "a"), "gpu_clock_lock", json);
    let other = lock(r#"{"state":"locked","min_mhz":2800,"max_mhz":3000}"#);
    for reading in [&other, &lock(r#"{"state":"unlocked"}"#), &lock("null")] {
        m.record(info(&[reading]), poll(2));
        assert_eq!(clocks(&m), Some((200, 2900)));
    }
}

#[test]
fn blank_clocks_are_no_edit_without_a_recorded_lock() {
    let unlocked = set(&gpu(0, "a"), "gpu_clock_lock", r#"{"state":"unlocked"}"#);
    let mut m = ready(&[&gpu(0, "a")]);
    m.edit(Field::MinClock, "");
    m.edit(Field::MaxClock, " ");
    assert!(m.can_discard());
    m.record(info(&[&unlocked]), poll(2));
    assert!(!m.can_discard());
}

#[test]
fn a_step_that_leads_nowhere_is_no_edit() {
    let zero = r#"{"state":"locked","min_mhz":0,"max_mhz":2860}"#;
    let mut m = ready(&[&set(&gpu(0, "a"), "gpu_clock_lock", zero)]);
    m.step(Field::MinClock, false);
    assert!(!m.can_discard());
    m.step(Field::MinClock, true);
    m.step(Field::MinClock, false);
    assert_eq!(clocks(&m), Some((0, 2860)));
}
