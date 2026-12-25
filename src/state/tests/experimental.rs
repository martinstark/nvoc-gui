use super::{
    edit::{gpu, ready, set, settings},
    profiles::marked,
    *,
};
use crate::{
    nvoc::{Action, Change, Ending, Outcome, Settings, Target, fake::Stage},
    profiles::{Clocks, Name, Profile, Values},
};

pub const FEATURES: [&str; 5] = [
    "apply.json",
    "reset.json",
    "experimental.json",
    "experimental.offsets",
    "info.experimental_ranges",
];

/// GPU A or B with XBAR at +100 and SYS at 0 MHz.
pub fn card(index: u32, letter: &str) -> String {
    let gpu = gpu(index, letter);
    let gpu = gpu.strip_suffix('}').unwrap();
    format!(
        r#"{gpu},"xbar_offset_mhz":100,"xbar_offset_min_mhz":-1000,"xbar_offset_max_mhz":1000,
        "sys_offset_mhz":0,"sys_offset_min_mhz":-500,"sys_offset_max_mhz":500,
        "xbar_msvdd_offset_mv":0,"sys_msvdd_offset_mv":0}}"#
    )
}

pub fn with(on: bool, gpus: &[&str]) -> Monitor {
    let mut m = Monitor::new(on);
    m.record(info(gpus), poll(1));
    m.record_check(capabilities(&FEATURES), at(1));
    m
}

pub fn on() -> Monitor {
    with(true, &[&card(0, "a"), &card(1, "b")])
}

pub fn target(letter: &str) -> Target {
    Target::new(&format!("GPU-{letter}")).unwrap()
}

pub fn hint(m: &Monitor, field: Field) -> Hint {
    m.hint(Row::Slider(field), m.slider(field).map(|t| t.value as i64))
}

pub fn told(m: &Monitor) -> (Severity, String, String) {
    let Message { severity, title, detail } = newest(m).message;
    (severity, title, detail)
}

pub fn line(m: &Monitor, act: Act) -> String {
    m.change(act).map(|c| c.args(false).join(" ")).unwrap_or_default()
}

/// Whether anything about XBAR or SYS could get to nvoc.
pub fn sends_any(m: &Monitor) -> bool {
    let all = [Act::Preview, Act::Apply, Act::Reset].map(|act| line(m, act)).join(" ");
    ["experimental", "xbar", "sys"].iter().any(|word| all.contains(word))
}

#[test]
fn off_is_the_default_and_looks_as_before() {
    let mut m = with(false, &[&card(0, "a")]);
    let plain = ready(&[&card(0, "a")]);
    assert_eq!((m.rows(), m.rows().len()), (plain.rows(), 4));
    assert_eq!(now(&m), now(&plain));
    assert!(!Monitor::default().experimental && !m.switch().on);
    for field in [Field::Xbar, Field::Sys] {
        m.edit(field, "50");
        m.step(field, true);
        assert!(!m.takes(field) && m.edits().is_none());
    }
    m.edit(Field::Core, "160");
    assert_eq!(line(&m, Act::Apply), "-d GPU-a --offset=160 --json");
    assert_eq!(line(&m, Act::Reset), "reset -d GPU-a --json");
    assert!(!sends_any(&m) && entries(&m).is_empty());
}

#[test]
fn nothing_experimental_is_sent_while_it_is_off() {
    let mut m = on();
    m.edit(Field::Core, "160");
    m.edit(Field::Xbar, "120");
    assert!(sends_any(&m) && m.change(Act::Apply).unwrap().action.is_experimental());
    // Even if an edit was left over.
    m.experimental = false;
    assert_eq!((m.change(Act::Apply), m.change(Act::Preview)), (None, None));
    assert!(!sends_any(&m));
    // And if nvoc turns out not to know it.
    let mut m = on();
    m.edit(Field::Xbar, "120");
    m.record_check(capabilities(&FEATURES[..4]), at(40));
    assert_eq!(m.rows().len(), 4);
    assert_eq!((line(&m, Act::Apply).as_str(), sends_any(&m)), ("", false));
    assert_eq!(line(&m, Act::Reset), "reset -d GPU-a --json");
}

#[test]
fn switched_on_there_are_two_more_offsets() {
    let mut m = with(false, &[&card(0, "a")]);
    assert_eq!(m.switch(), Switch { on: false, free: true, note: None });
    assert!(m.set_experimental(true) && !m.set_experimental(true));
    let (severity, title, detail) = told(&m);
    assert_eq!((severity, title.as_str()), (Severity::Warning, "Experimental OC is on"));
    assert!(detail.contains("undocumented NVIDIA interface"), "{detail}");
    assert!(detail.ends_with("a driver update can break."), "{detail}");
    assert_eq!(entries(&m).len(), 1);

    let rows: Vec<_> = m.settings().map(|(row, s)| (row, s.spoken())).collect();
    let expected = [
        (Row::Slider(Field::Xbar), "XBAR offset: +100 MHz, from stock".to_owned()),
        (Row::Slider(Field::Sys), "SYS offset: 0 MHz, from stock".to_owned()),
    ];
    assert_eq!((rows.len(), &rows[4..]), (6, &expected[..]));
    assert_eq!(hint(&m, Field::Sys), Hint::Plain("-500 to +500 MHz".into()));
    assert_eq!(
        m.slider(Field::Xbar),
        Some(crate::state::edit::Track { range: -1000..=1000, value: 100. })
    );

    m.step(Field::Xbar, true);
    assert_eq!(hint(&m, Field::Xbar), Hint::Pending("Not applied: +110 MHz".into()));
    assert_eq!(marked(&m), [vec![Row::Slider(Field::Xbar)], vec![]]);
    assert_eq!(line(&m, Act::Apply), "-d GPU-a --experimental --xbar-offset=110 --json");
    m.edit(Field::Sys, "501");
    assert_eq!(hint(&m, Field::Sys), Hint::Problem("Allowed: -500 to +500 MHz.".into()));
    assert_eq!((m.summary().as_str(), m.can(Act::Apply)), ("Correct the SYS offset first.", false));
    m.edit(Field::Sys, "-20");
    m.edit(Field::Core, "160");
    assert_eq!(m.summary(), "3 changes, not applied. The clock lock is not sent.");
    let sent = Settings {
        core_mhz: Some(160),
        xbar_mhz: Some(110),
        sys_mhz: Some(-20),
        ..Settings::default()
    };
    assert_eq!(settings(&m), Some(sent));
    // Back at what is set now, they are no edits.
    m.edit(Field::Xbar, "100");
    m.edit(Field::Sys, "0");
    assert_eq!(line(&m, Act::Apply), "-d GPU-a --offset=160 --json");
}

#[test]
fn switching_off_drops_only_the_experimental_edits() {
    let mut m = on();
    m.edit(Field::Xbar, "120");
    m.select(b());
    m.edit(Field::Core, "160");
    m.edit(Field::Sys, "10");
    assert!(m.set_experimental(false));
    let (severity, title, detail) = told(&m);
    assert_eq!((severity, title.as_str()), (Severity::Info, "Experimental OC is off"));
    assert_eq!(
        detail,
        "XBAR and SYS changes that were not applied were dropped. This did not change the GPU."
    );
    assert_eq!(line(&m, Act::Apply), "-d GPU-b --offset=160 --json");
    m.select(a());
    assert!(!m.can_discard());
    // They do not come back.
    assert!(m.set_experimental(true));
    assert!(!m.can_discard());
    // Without any there is nothing to say.
    let before = entries(&m);
    assert!(m.set_experimental(false));
    assert_eq!(entries(&m), before);
}

#[test]
fn it_is_not_switched_during_a_write() {
    for (running, to) in [(true, false), (false, true)] {
        let mut m = with(running, &[&card(0, "a")]);
        m.edit(Field::Core, "160");
        m.begin(Act::Apply, &target("a"), at(2)).unwrap();
        let expected = Switch { on: running, free: false, note: Some("Wait until nvoc is done.") };
        assert_eq!(m.switch(), expected);
        assert!(!m.set_experimental(to));
        // Until the GPU was read again.
        m.finish(Ending { outcome: Outcome::Dismissed, warnings: vec![] });
        assert!(!m.set_experimental(to) && m.experimental == running);
        m.record(info(&[&card(0, "a")]), poll(3));
        assert!(m.set_experimental(to));
    }
}

#[test]
fn an_nvoc_without_it_cannot_switch_it_on() {
    let note = Some("Needs a newer nvoc.");
    let old = || Err(Error::Usage("x".into()));
    let lacking =
        (0..3).map(|i| [&FEATURES[..2 + i], &FEATURES[3 + i..]].concat()).map(|f| capabilities(&f));
    for check in lacking.chain([old()]) {
        let mut m = Monitor::default();
        m.record(info(&[&card(0, "a")]), poll(1));
        m.record_check(check, at(1));
        assert_eq!(m.switch(), Switch { on: false, free: false, note });
        assert!(!m.set_experimental(true) && entries(&m).is_empty());
    }

    // It was on, and says once why there is nothing to see.
    let mut m = Monitor::new(true);
    m.record(info(&[&card(0, "a")]), poll(1));
    // Before that is known, the rows are there, so that nothing moves later.
    assert_eq!((m.rows().len(), m.blocked().is_some()), (8, true));
    assert_eq!(m.switch().note, Some("Checking what this nvoc supports…"));
    m.record_check(old(), at(1));
    m.record_check(old(), at(31));
    assert_eq!((m.rows().len(), entries(&m).len()), (4, 1));
    let (severity, title, detail) = told(&m);
    assert_eq!(severity, Severity::Warning);
    assert_eq!(title, "Experimental OC is on, but this nvoc does not support it");
    assert!(detail.contains("not shown. Update nvoc"), "{detail}");
    // It can be switched off, but not on again.
    assert_eq!(m.switch(), Switch { on: true, free: true, note });
    assert!(m.set_experimental(false) && !m.set_experimental(true));

    let mut m = Monitor::default();
    m.record_check(Err(Error::TimedOut(at(5))), at(1));
    assert!(!m.switch().free && m.switch().note.unwrap().contains("not known"));
}

#[test]
fn an_offset_that_cannot_be_read_cannot_be_changed() {
    for (missing, field) in [
        ("xbar_offset_mhz", Field::Xbar),
        ("xbar_offset_min_mhz", Field::Xbar),
        ("sys_offset_max_mhz", Field::Sys),
    ] {
        let mut m = with(true, &[&set(&card(0, "a"), missing, "null")]);
        assert!(!m.takes(field) && m.takes(Field::Core));
        m.edit(field, "50");
        m.step(field, true);
        assert!(m.edits().is_none() && !m.can(Act::Apply));
        let expected = "nvoc cannot read this offset, so it cannot be changed.";
        assert_eq!(hint(&m, field), Hint::Plain(expected.into()));
    }
    // The other one still works.
    let null = set(&card(0, "a"), "sys_offset_mhz", "null");
    let mut m = with(true, &[&null]);
    assert_eq!(now(&m)[5].spoken(), "SYS offset: n/a, from stock");
    m.edit(Field::Xbar, "110");
    assert!(m.can(Act::Apply));
    // An edit from before is not sent.
    let mut m = on();
    m.edit(Field::Sys, "20");
    m.record(info(&[&null]), poll(2));
    assert!(matches!(hint(&m, Field::Sys), Hint::Problem(t) if t.short.contains("Discard")));
    assert!(!m.can(Act::Apply) && m.can_discard());
    m.discard();
    assert_eq!(m.summary(), "No changes.");
}

#[test]
fn a_higher_offset_without_the_clock_lock_is_mentioned() {
    let note = |m: &Monitor| matches!(m.hint(Row::Clocks, None), Hint::Note(_));
    for (field, text, expected) in [
        (Field::Xbar, "110", true),
        (Field::Xbar, "90", false),
        (Field::Xbar, "x", false),
        (Field::Sys, "10", true),
        (Field::Sys, "-10", false),
    ] {
        let mut m = on();
        m.edit(field, text);
        assert_eq!(note(&m), expected, "{field:?} {text}");
        let said = m.summary().ends_with("The clock lock is not sent.");
        assert_eq!(said, expected, "{field:?} {text}");
        m.edit(Field::MaxClock, "2860");
        assert!(!note(&m) && !m.summary().contains("not sent"));
    }
}

#[test]
fn a_reset_says_what_it_does_with_the_offsets() {
    let m = on();
    let question = m.reset_question().unwrap();
    assert!(question.experimental);
    let all = "This clears the locked clocks, the core and memory offsets, the power limit, the \
               XBAR and SYS offsets and the XBAR and SYS voltages.";
    assert_eq!(question.detail, all);
    assert_eq!(line(&m, Act::Reset), "reset -d GPU-a --experimental --json");

    let detail = |gpu: &str| {
        let m = with(false, &[gpu]);
        let question = m.reset_question().unwrap();
        assert!(!question.experimental && !sends_any(&m));
        question.detail
    };
    let expected = "This clears the locked clocks, the core and memory offsets and the power limit of this GPU. \
                    The XBAR offset (+100 MHz) stays as it is. To clear it too, switch on \
                    Experimental OC.";
    assert_eq!(detail(&card(0, "a")), expected);
    let zero = set(&card(0, "a"), "xbar_offset_mhz", "0");
    let plain = "This clears the locked clocks, the core and memory offsets and the power limit of this GPU.";
    assert_eq!(detail(&zero), plain);
    let null = format!("{plain} XBAR and SYS settings are not touched.");
    assert_eq!(detail(&set(&zero, "xbar_offset_mhz", "null")), null);
    assert_eq!(detail(&gpu(0, "a")), null);
    let half = detail(&set(&card(0, "a"), "sys_offset_mhz", "null"));
    assert!(half.contains("The XBAR offset (+100 MHz) stays as it is."), "{half}");
    assert!(half.ends_with("Other XBAR and SYS settings are not touched either."), "{half}");
    let both = set(&card(0, "a"), "sys_offset_mhz", "-20");
    let both = set(&both, "sys_msvdd_offset_mv", "25");
    let expected = "The XBAR offset (+100 MHz), SYS offset (-20 MHz) and SYS voltage \
                    (+25 mV) stay as they are. To clear them too,";
    assert!(detail(&both).contains(expected), "{}", detail(&both));
}

#[test]
fn an_experimental_reset_promises_only_what_can_be_read() {
    let detail = |changes: &[(&str, &str)]| {
        let gpu = changes.iter().fold(card(0, "a"), |gpu, (key, value)| set(&gpu, key, value));
        with(true, &[&gpu]).reset_question().unwrap().detail
    };
    let common = "This clears the locked clocks, the core and memory offsets, the power limit";
    let (xv, sv) = (("xbar_msvdd_offset_mv", "null"), ("sys_msvdd_offset_mv", "null"));
    let (x, s) = (("xbar_offset_mhz", "null"), ("sys_offset_mhz", "null"));
    assert_eq!(detail(&[xv, sv]), format!("{common} and the XBAR and SYS offsets."));
    let one = format!("{common}, the XBAR and SYS offsets and the SYS voltage.");
    assert_eq!(detail(&[xv]), one);
    let expected = format!(
        "{common} and the SYS offset. nvoc cannot read the XBAR offset and may not be able to \
         clear it. For an ordinary reset, switch off Experimental OC."
    );
    assert_eq!(detail(&[x, xv, sv]), expected);
    let expected = "This clears the locked clocks, the core and memory offsets and the power \
                    limit. nvoc cannot read the XBAR and SYS offsets and may not be able to \
                    clear them. For an ordinary reset, switch off Experimental OC.";
    assert_eq!(detail(&[x, s, xv, sv]), expected);
}

#[test]
fn an_nvoc_without_it_is_not_switched_on_for_a_reset() {
    for on in [true, false] {
        let mut m = Monitor::new(on);
        m.record(info(&[&card(0, "a")]), poll(1));
        m.record_check(capabilities(&FEATURES[..2]), at(1));
        let detail = m.reset_question().unwrap().detail;
        assert!(detail.ends_with("stays as it is. To clear it too, update nvoc."), "{detail}");
    }
}

#[test]
fn a_reset_does_what_its_question_said_or_nothing() {
    for was in [true, false] {
        let mut m = with(was, &[&card(0, "a"), &card(1, "b")]);
        let Some(Press::Ask(question)) = m.press(Act::Reset) else { panic!() };
        assert!(m.set_experimental(!was));
        assert_eq!(m.begin_reset(&question, at(2)), None);
        assert!(m.work.is_none());
        assert!(m.set_experimental(was));
        m.select(b());
        assert_eq!(m.begin_reset(&question, at(2)), None);
        m.select(a());
        let expected = Action::Reset { experimental: was };
        let change = Change { target: target("a"), action: expected };
        assert_eq!(m.begin_reset(&question, at(2)), Some(Job::Write(change)));
    }
}

/// Runs `act` with this answer of nvoc.
fn run(m: &mut Monitor, act: Act, name: &str, ok: bool, results: &str) {
    run_on(m, act, name, ok, results, [&card(0, "a"), &card(1, "b")]);
}

/// `after` is what the GPUs report then.
pub fn run_on(m: &mut Monitor, act: Act, name: &str, ok: bool, results: &str, after: [&str; 2]) {
    let change = m.change(act).unwrap();
    let stage = Stage::new(name);
    stage.expect(&change.args(false).join(" "));
    let doc = format!(
        r#"{{"dry_run":false,"ok":{ok},"gpus":[{{"index":0,"uuid":"GPU-a","results":[{results}]}}]}}"#
    );
    stage.answer(&doc, "", i32::from(!ok));
    m.begin(act, &change.target, at(2)).unwrap();
    m.finish(stage.run(&change));
    m.record(info(&after), poll(3));
}

pub fn lines(m: &Monitor) -> Vec<String> {
    newest(m).lines.into_iter().map(|l| l.text).collect()
}

#[test]
fn applied_offsets_are_listed_and_done() {
    let mut m = on();
    m.edit(Field::Xbar, "120");
    m.edit(Field::Sys, "-20");
    m.edit(Field::Core, "160");
    let results = r#"{"setting":"sys_offset","status":"applied","requested_mhz":-20},
        {"setting":"gpu_offset","status":"applied","requested_mhz":160},
        {"setting":"xbar_offset","status":"applied","requested_mhz":120}"#;
    run(&mut m, Act::Apply, "xbar-applied", true, results);
    assert_eq!(told(&m).1, "Applied to 0: A");
    let expected = [
        "SYS offset: applied -20 MHz",
        "Core offset: applied +160 MHz",
        "XBAR offset: applied +120 MHz",
    ];
    assert_eq!(lines(&m), expected);
    assert!(!m.can_discard());
}

const DOUBT: &str = "x, the offsets may have been written";

#[test]
fn an_offset_that_may_have_been_written_is_not_nothing() {
    let failed = |error: &str| {
        format!(
            r#"{{"setting":"xbar_offset","status":"failed","requested_mhz":120,"error":"{error}"}}"#
        )
    };
    let core = |status: &str| {
        format!(r#"{{"setting":"gpu_offset","status":"{status}","requested_mhz":160}}"#)
    };
    let apply = |name: &str, results: &[&str]| {
        let mut m = on();
        m.edit(Field::Xbar, "120");
        m.edit(Field::Core, "160");
        run(&mut m, Act::Apply, name, false, &results.join(","));
        // It stays an edit.
        assert!(settings(&m).unwrap().xbar_mhz.is_some());
        m
    };
    let m = apply("xbar-doubt", &[&failed(DOUBT), &core("skipped")]);
    let (severity, title, _) = told(&m);
    assert_eq!(
        (severity, title.as_str()),
        (Severity::Error, "It is not known what Apply changed on 0: A")
    );
    assert_eq!(lines(&m)[0], format!("XBAR offset: +120 MHz failed: {DOUBT}"));
    assert!(newest(&m).unsure);
    let m = apply("xbar-doubt-after", &[&core("applied"), &failed(DOUBT)]);
    assert_eq!(told(&m).1, "Only a part is known to be applied to 0: A");
    assert!(newest(&m).unsure);
    let m = apply("xbar-failed", &[&failed("outside driver range"), &core("skipped")]);
    assert_eq!(told(&m).1, "Nothing was applied to 0: A");
    assert!(!newest(&m).unsure);
}

#[test]
fn only_an_experimental_reset_settles_an_experimental_doubt() {
    let mut m = on();
    m.edit(Field::Xbar, "120");
    let failed = format!(
        r#"{{"setting":"xbar_offset","status":"failed","requested_mhz":120,"error":"{DOUBT}"}}"#
    );
    run(&mut m, Act::Apply, "doubt", false, &failed);
    let unsure = |m: &Monitor| entries(m).last().unwrap().report.unsure;
    assert!(unsure(&m));
    let ordinary = r#"{"setting":"gpu_offset","status":"applied"},{"setting":"gpu_clocks","status":"applied"},
        {"setting":"mem_clocks","status":"applied"},{"setting":"mem_offset","status":"applied"},
        {"setting":"power_limit","status":"applied"}"#;
    assert!(m.set_experimental(false));
    run(&mut m, Act::Reset, "doubt-ordinary", true, ordinary);
    assert_eq!((told(&m).1.as_str(), unsure(&m)), ("0: A was reset", true));
    assert!(m.set_experimental(true));
    m.edit(Field::Sys, "10");
    let group = r#"{"setting":"xbar_offset","status":"applied"},
        {"setting":"xbar_msvdd","status":"applied","requested_mv":0},{"setting":"sys_offset","status":"applied"}"#;
    run(&mut m, Act::Reset, "doubt-all", true, &format!("{group},{ordinary}"));
    assert_eq!((told(&m).1.as_str(), unsure(&m)), ("0: A was reset", false));
    assert_eq!(lines(&m)[1], "XBAR voltage: reset to 0 mV");
    // Its edit is done as well.
    assert!(!m.can_discard());
    // Part of it failed.
    let doubt = group.replacen(r#""applied""#, &format!(r#""failed","error":"{DOUBT}""#), 1);
    run(&mut m, Act::Reset, "doubt-reset", false, &format!("{doubt},{ordinary}"));
    assert_eq!(told(&m).1, "Only a part of 0: A is known to be reset");
    assert!(newest(&m).unsure);
}

#[test]
fn a_voltage_that_nvoc_does_not_reset_is_mentioned() {
    let doubt = format!(
        r#"{{"setting":"xbar_offset","status":"failed","requested_mhz":120,"error":"{DOUBT}"}}"#
    );
    let results = r#"{"setting":"xbar_offset","status":"applied"},{"setting":"sys_offset","status":"applied"},
        {"setting":"gpu_offset","status":"applied"},{"setting":"gpu_clocks","status":"applied"},
        {"setting":"mem_clocks","status":"applied"},{"setting":"mem_offset","status":"applied"},
        {"setting":"power_limit","status":"applied"}"#;
    for (name, volts, left) in [("zero", "0", false), ("null", "null", false), ("set", "25", true)]
    {
        let mut m = with(true, &[&set(&card(0, "a"), "xbar_msvdd_offset_mv", volts)]);
        m.edit(Field::Xbar, "120");
        run(&mut m, Act::Apply, &format!("volts-doubt-{name}"), false, &doubt);
        m.record(info(&[&set(&card(0, "a"), "xbar_msvdd_offset_mv", volts)]), poll(4));
        run(&mut m, Act::Reset, &format!("volts-{name}"), true, results);
        let line = "XBAR voltage: not reset by nvoc".to_owned();
        assert_eq!(lines(&m).len(), if left { 8 } else { 7 });
        assert_eq!(lines(&m).contains(&line), left, "{name}");
        let title = if left { "Only a part of 0: A was reset" } else { "0: A was reset" };
        assert_eq!(told(&m).1, title);
        // Nor does it make up for what is not known.
        assert_eq!(entries(&m).last().unwrap().report.unsure, left, "{name}");
    }
}

#[test]
fn nothing_experimental_is_tried_again_after_switching_off() {
    let busy = || Ending {
        outcome: Outcome::Refused { kind: crate::nvoc::ErrorKind::Busy, error: "x".into() },
        warnings: vec![],
    };
    let retry = |m: &Monitor| m.messages(today()).find_map(|e| e.retry);
    for (act, field) in [(Act::Apply, Field::Xbar), (Act::Reset, Field::Core)] {
        let mut m = on();
        m.edit(field, "120");
        m.edit(Field::Memory, "0");
        m.begin(act, &target("a"), at(2)).unwrap();
        m.finish(busy());
        m.record(info(&[&card(0, "a"), &card(1, "b")]), poll(3));
        assert_eq!(retry(&m), Some(act));
        assert!(m.set_experimental(false));
        assert_eq!((retry(&m), sends_any(&m)), (None, false));
    }
}

#[test]
fn a_preview_is_out_of_date_after_switching_off() {
    let mut m = on();
    m.edit(Field::Core, "160");
    m.edit(Field::Xbar, "120");
    let change = m.change(Act::Preview).unwrap();
    m.begin(Act::Preview, &change.target, at(2)).unwrap();
    let doc = r#"{"dry_run":true,"ok":true,"gpus":[{"uuid":"GPU-a","results":[
        {"setting":"gpu_offset","status":"preview","requested_mhz":160},
        {"setting":"xbar_offset","status":"preview","requested_mhz":120}]}]}"#;
    let status = std::os::unix::process::ExitStatusExt::from_raw(0);
    let out = std::process::Output { status, stdout: doc.into(), stderr: vec![] };
    m.finish(Ending::of(&change, true, &out));
    let expected = ["Core offset: would become +160 MHz", "XBAR offset: would become +120 MHz"];
    assert_eq!((lines(&m), newest(&m).stale), (expected.map(str::to_owned).to_vec(), false));
    assert!(m.set_experimental(false));
    let preview = entries(&m).remove(1).report;
    assert!(preview.stale && preview.message.title.starts_with("Out of date"));
}

pub fn shelve(m: &mut Monitor, settings: Values) {
    let name = Name::new("Quiet").unwrap();
    m.shelve(&target("a"), Ok(vec![Profile { name: name.clone(), settings }]));
    m.pick(&name);
}

const BOTH: Values = Values {
    core_offset_mhz: Some(-50),
    memory_offset_mhz: None,
    power_limit_percent: None,
    clock_lock: Some(Clocks { min_mhz: 200, max_mhz: 2800 }),
    xbar_offset_mhz: Some(100),
    sys_offset_mhz: Some(20),
    xbar_voltage_mv: None,
    sys_voltage_mv: None,
};

#[test]
fn a_profile_holds_the_offsets_only_while_it_is_on() {
    let mut m = on();
    shelve(&mut m, Values::default());
    m.edit(Field::Sys, "20");
    let draft = m.draft().unwrap();
    let held = (draft.values.xbar_offset_mhz, draft.values.sys_offset_mhz);
    assert_eq!(held, (Some(100), Some(20)));
    let expected = "clock lock 200 to 2860 MHz, XBAR offset +100 MHz, SYS offset +20 MHz.";
    assert!(draft.detail.ends_with(expected), "{}", draft.detail);
    m.set_experimental(false);
    let draft = m.draft().unwrap();
    assert_eq!((draft.values.xbar_offset_mhz, draft.values.sys_offset_mhz), (None, None));
    assert!(!draft.detail.contains("XBAR") && !draft.detail.contains("SYS"), "{}", draft.detail);
    // One that cannot be read is left out and does not stop the rest.
    let mut m = with(true, &[&set(&card(0, "a"), "xbar_offset_max_mhz", "null")]);
    shelve(&mut m, Values::default());
    let draft = m.draft().unwrap();
    assert_eq!((draft.values.xbar_offset_mhz, draft.values.sys_offset_mhz), (None, Some(0)));
    assert!(draft.detail.contains("Not known and left out: XBAR offset."), "{}", draft.detail);
}

#[test]
fn loading_a_profile_with_the_offsets() {
    let mut m = on();
    shelve(&mut m, BOTH);
    let differs = "Differs in: core offset, clock lock, SYS offset.";
    assert!(matches!(m.profile_hint(), Hint::Plain(t) if t.short == differs));
    m.load();
    let sent = Settings {
        clocks_mhz: Some((200, 2800)),
        core_mhz: Some(-50),
        xbar_mhz: Some(100),
        sys_mhz: Some(20),
        ..Settings::default()
    };
    assert_eq!(settings(&m), Some(sent));
    assert_eq!(m.profile_hint(), Hint::Match("The controls show this profile.".into()));
    assert_eq!(told(&m).0, Severity::Info);

    // Switching off is no match any more, and says why.
    m.set_experimental(false);
    let hint = |m: &Monitor| match m.profile_hint() {
        Hint::Plain(text) => text,
        other => panic!("{other:?}"),
    };
    let short = "Not compared, since Experimental OC is off: XBAR offset, SYS offset.";
    assert_eq!(hint(&m).short, short);

    let mut m = with(false, &[&card(0, "a")]);
    shelve(&mut m, BOTH);
    assert_eq!(
        hint(&m).short,
        "Differs in: core offset, clock lock. Not compared: XBAR offset, SYS offset."
    );
    m.load();
    assert_eq!(settings(&m), Some(Settings { xbar_mhz: None, sys_mhz: None, ..sent }));
    assert!(!sends_any(&m));
    let (severity, _, detail) = told(&m);
    let left_out = "Left out, since Experimental OC is off: XBAR offset, SYS offset.";
    assert!(severity == Severity::Warning && detail.contains(left_out), "{detail}");
    assert!(detail.ends_with("Not in it, so left alone: memory offset, power limit."), "{detail}");
    assert_eq!(hint(&m).short, short);

    // On, but this card does not say what is set.
    let mut m = with(true, &[&set(&card(0, "a"), "sys_offset_mhz", "null")]);
    shelve(&mut m, BOTH);
    m.load();
    assert_eq!(settings(&m), Some(Settings { sys_mhz: None, ..sent }));
    let detail = told(&m).2;
    assert!(
        detail.contains("Left out, since nvoc cannot change it on this GPU: SYS offset."),
        "{detail}"
    );
    assert_ne!(m.profile_hint(), Hint::Match("The controls show this profile.".into()));
}

#[test]
fn a_profile_that_fills_in_nothing_cannot_be_loaded() {
    let only = Values { sys_offset_mhz: Some(20), ..Values::default() };
    let unread = set(&card(0, "a"), "sys_offset_mhz", "null");
    let mut lacking = Monitor::new(true);
    lacking.record(info(&[&card(0, "a")]), poll(1));
    lacking.record_check(capabilities(&FEATURES[..2]), at(1));
    for (mut m, why) in [
        (with(false, &[&card(0, "a")]), "Experimental OC is off"),
        (lacking, "this nvoc lacks support"),
        (with(true, &[&unread]), "nvoc cannot change it on this GPU"),
    ] {
        m.edit(Field::Core, "160");
        shelve(&mut m, only);
        let short = format!("Nothing to load, since {why}.");
        let full = format!("{short} This profile only holds: SYS offset.");
        assert_eq!(m.profile_hint(), Hint::Plain(Brief::new(short, full)));
        let before = (m.edits().cloned(), entries(&m));
        m.load();
        assert!(!m.can_load() && (m.edits().cloned(), entries(&m)) == before);
        // With anything else in it, there is something to load.
        shelve(&mut m, Values { core_offset_mhz: Some(-50), ..only });
        assert!(m.can_load());
        m.load();
        let detail = told(&m).2;
        assert!(detail.contains(&format!("Left out, since {why}: SYS offset.")), "{detail}");
    }
    let mut m = on();
    shelve(&mut m, only);
    assert!(m.can_load());
    shelve(&mut m, Values::default());
    assert!(!m.can_load());
}

#[test]
fn a_profile_with_a_high_offset_may_need_a_clock_lock() {
    for (on, expected) in [(true, true), (false, false)] {
        let mut m = with(on, &[&card(0, "a")]);
        shelve(&mut m, Values { clock_lock: None, ..BOTH });
        m.load();
        let text = "A high XBAR or SYS offset may be unstable without its clock lock.";
        assert_eq!(told(&m).2.starts_with(text), expected, "{}", told(&m).2);
    }
}
