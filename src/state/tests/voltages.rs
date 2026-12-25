use super::{
    edit::{set, settings},
    experimental::{self, FEATURES, hint, line, lines, run_on, shelve, told},
    profiles::{again, marked},
    *,
};
use crate::{
    nvoc::{Ending, ErrorKind, Outcome, Settings},
    profiles::{Clocks, Values},
};

const VOLTS: [Row; 2] = [Row::Slider(Field::XbarVolts), Row::Slider(Field::SysVolts)];

/// XBAR at +10 and SYS at -5 mV.
fn card(index: u32, letter: &str) -> String {
    let gpu = experimental::card(index, letter);
    let gpu = set(&set(&gpu, "xbar_msvdd_offset_mv", "10"), "sys_msvdd_offset_mv", "-5");
    format!(
        r#"{},"xbar_msvdd_offset_min_mv":-50,"xbar_msvdd_offset_max_mv":50,
        "sys_msvdd_offset_min_mv":-50,"sys_msvdd_offset_max_mv":50}}"#,
        gpu.strip_suffix('}').unwrap()
    )
}

/// One where nvoc cannot write the SYS voltage.
fn fixed(value: &str) -> String {
    let gpu = set(&card(0, "a"), "sys_msvdd_offset_min_mv", "null");
    set(&set(&gpu, "sys_msvdd_offset_max_mv", "null"), "sys_msvdd_offset_mv", value)
}

fn with(on: bool, gpus: &[&str]) -> Monitor {
    let mut m = Monitor::new(on);
    m.record(info(gpus), poll(1));
    let features = [&FEATURES[..], &["info.msvdd_ranges"]].concat();
    m.record_check(capabilities(&features), at(1));
    m
}

fn on() -> Monitor {
    with(true, &[&card(0, "a"), &card(1, "b")])
}

#[test]
fn voltages_have_rows_beside_their_offsets() {
    let mut m = on();
    let shown: Vec<_> = m.settings().map(|(row, s)| (row, s.spoken())).collect();
    let field = |field, text: &str| (Row::Slider(field), text.to_owned());
    let expected = [
        field(Field::Xbar, "XBAR offset: +100 MHz"),
        field(Field::XbarVolts, "XBAR voltage: +10 mV"),
        field(Field::Sys, "SYS offset: 0 MHz"),
        field(Field::SysVolts, "SYS voltage: -5 mV"),
    ];
    assert_eq!((shown.len(), &shown[4..]), (8, &expected[..]));
    assert_eq!(Field::XbarVolts.unit(), "mV");
    assert_eq!(hint(&m, Field::SysVolts), Hint::Plain("-50 to +50 mV".into()));
    // In steps of 5, but every whole number can be typed.
    m.step(Field::XbarVolts, true);
    assert_eq!(hint(&m, Field::XbarVolts), Hint::Pending("+10 → +15 mV".into()));
    m.edit(Field::XbarVolts, "48");
    m.step(Field::XbarVolts, true);
    assert_eq!(m.text(Field::XbarVolts), "50");
    m.step(Field::XbarVolts, true);
    assert_eq!(line(&m, Act::Apply), "-d GPU-a --experimental --xbar-msvdd-offset=50 --json");
    m.edit(Field::SysVolts, "-51");
    assert_eq!(hint(&m, Field::SysVolts), Hint::Problem("Allowed: -50 to +50 mV.".into()));
    assert_eq!(m.summary(), "Correct the SYS voltage first.");
    assert_eq!((marked(&m), m.can(Act::Apply)), ([vec![VOLTS[0]], vec![VOLTS[1]]], false));
    m.edit(Field::SysVolts, "-5");
    m.edit(Field::XbarVolts, "10");
    assert_eq!(m.summary(), "No changes.");
}

#[test]
fn voltages_need_the_box_and_their_own_feature() {
    let all = Settings { xbar_mhz: Some(120), xbar_mv: Some(0), ..Settings::default() };
    let mut m = on();
    m.edit(Field::Xbar, "120");
    m.edit(Field::XbarVolts, "0");
    assert_eq!(settings(&m), Some(all));
    let mut off = on();
    off.edit(Field::XbarVolts, "0");
    assert!(off.set_experimental(false));
    assert_eq!(
        (off.rows().len(), off.can_discard(), line(&off, Act::Apply)),
        (4, false, "".into())
    );
    assert!(told(&off).2.starts_with("XBAR and SYS changes that were not applied were dropped."));
    let mut off = with(false, &[&card(0, "a")]);
    off.edit(Field::SysVolts, "0");
    assert!(off.edits().is_none());
    // An edit that was left over.
    m.experimental = false;
    assert_eq!(m.change(Act::Apply), None);
    m.experimental = true;
    m.record_check(capabilities(&FEATURES), at(40));
    assert_eq!(m.change(Act::Apply), None);
    // Without the voltage, the rest still works.
    m.discard();
    m.edit(Field::XbarVolts, "0");
    m.edit(Field::Xbar, "120");
    assert_eq!((settings(&m), m.rows().len()), (Some(Settings { xbar_mv: None, ..all }), 6));
    assert!(m.rows().iter().all(|r| !VOLTS.contains(r)));
}

#[test]
fn a_voltage_that_nvoc_cannot_write_is_only_shown() {
    let mut m = with(true, &[&fixed("-5")]);
    let now: Vec<_> = m.settings().map(|(_, s)| s.value.to_string()).collect();
    assert_eq!((now[7].as_str(), m.text(Field::SysVolts).as_str()), ("-5 mV", "-5"));
    let expected = Hint::Plain("nvoc cannot change this voltage on this card.".into());
    assert_eq!((hint(&m, Field::SysVolts), m.slider(Field::SysVolts)), (expected, None));
    m.edit(Field::SysVolts, "0");
    m.step(Field::SysVolts, true);
    assert!(m.edits().is_none() && !m.takes(Field::SysVolts) && m.takes(Field::XbarVolts));
    let gone = with(true, &[&fixed("null")]);
    assert_eq!(now_of(&gone, 7), "n/a");
    let unread = with(true, &[&set(&card(0, "a"), "xbar_msvdd_offset_mv", "null")]);
    let expected = Hint::Plain("nvoc cannot read this voltage, so it cannot be changed.".into());
    assert_eq!(hint(&unread, Field::XbarVolts), expected);
    // An edit from before is not sent.
    let mut m = on();
    m.edit(Field::SysVolts, "0");
    m.record(info(&[&fixed("-5")]), poll(2));
    assert!(matches!(hint(&m, Field::SysVolts), Hint::Problem(_)) && !m.can(Act::Apply));
}

fn now_of(m: &Monitor, row: usize) -> String {
    m.settings().nth(row).unwrap().1.value.to_string()
}

#[test]
fn a_lower_voltage_without_the_clock_lock_is_mentioned() {
    for (field, text, expected) in [
        (Field::XbarVolts, "5", true),
        (Field::XbarVolts, "15", false),
        (Field::SysVolts, "-10", true),
        (Field::SysVolts, "0", false),
        (Field::SysVolts, "x", false),
    ] {
        let mut m = on();
        m.edit(field, text);
        let noted = matches!(m.hint(Row::Clocks), Hint::Note(_));
        let said = m.summary().ends_with("The clock lock is not sent.");
        assert_eq!((noted, said), (expected, expected), "{field:?} {text}");
    }
}

#[test]
fn switching_on_says_how_far_the_voltages_go() {
    let detail = |gpu: &str, features: &[&str]| {
        let mut m = Monitor::default();
        m.record(info(&[gpu]), poll(1));
        m.record_check(capabilities(&[&FEATURES[..], features].concat()), at(1));
        assert!(m.set_experimental(true));
        told(&m).2
    };
    let volts = &["info.msvdd_ranges"][..];
    let ends = |detail: String, end: &str| assert!(detail.ends_with(end), "{detail}");
    let limits = "nvoc limits the voltages to ±50 mV, and their real effect is not verified.";
    ends(detail(&card(0, "a"), volts), limits);
    ends(detail(&fixed("0"), volts), limits);
    let wide = card(0, "a").replace("50,\n", "40,\n").replace(":-50", ":-40").replace(":50", ":40");
    ends(detail(&wide, volts), "to ±40 mV, and their real effect is not verified.");
    let odd = set(&card(0, "a"), "sys_msvdd_offset_max_mv", "20");
    ends(detail(&odd, volts), "limits the voltages, and their real effect is not verified.");
    // None of them can be written.
    let neither = set(&fixed("0"), "xbar_msvdd_offset_mv", "null");
    for gpu in [neither, experimental::card(0, "a")] {
        ends(detail(&gpu, volts), "interface that a driver update can break.");
    }
    assert!(!detail(&card(0, "a"), &[]).contains("voltage"));
}

#[test]
fn a_reset_does_not_promise_a_voltage_that_nvoc_cannot_write() {
    let detail = |on, gpu: &str| with(on, &[gpu]).reset_question().unwrap().detail;
    let common = "This clears the locked clocks, the core and memory offsets, the power limit, the \
                  XBAR and SYS offsets and the XBAR";
    assert_eq!(detail(true, &card(0, "a")), format!("{common} and SYS voltages."));
    assert_eq!(detail(true, &fixed("0")), format!("{common} voltage."));
    let left = "nvoc cannot change the SYS voltage (-5 mV) on this card.";
    assert_eq!(detail(true, &fixed("-5")), format!("{common} voltage. {left}"));
    let kept = detail(false, &card(0, "a"));
    let all = "The XBAR offset (+100 MHz), XBAR voltage (+10 mV) and SYS voltage (-5 mV) stay as \
               they are. To clear them too, switch on Experimental OC.";
    assert!(kept.ends_with(all), "{kept}");
    let kept = detail(false, &fixed("-5"));
    let some = "The XBAR offset (+100 MHz) and XBAR voltage (+10 mV) stay as they are. To clear \
                them too, switch on Experimental OC.";
    assert!(kept.ends_with(&format!("{some} {left}")), "{kept}");
}

#[test]
fn the_two_values_of_a_domain_can_stand_apart() {
    let mut m = on();
    m.edit(Field::Xbar, "90");
    m.edit(Field::XbarVolts, "0");
    m.edit(Field::SysVolts, "0");
    m.edit(Field::MaxClock, "2800");
    // Lower frequencies and higher voltages go first.
    let results = r#"{"setting":"xbar_offset","status":"applied","requested_mhz":90},
        {"setting":"sys_msvdd","status":"applied","requested_mv":0},
        {"setting":"gpu_clocks","status":"applied","requested_min_mhz":200,"requested_max_mhz":2800},
        {"setting":"xbar_msvdd","status":"failed","requested_mv":0,"error":"x, the offsets may have been written"}"#;
    let after = [&*card(0, "a"), &card(1, "b")];
    run_on(&mut m, Act::Apply, "volts-split", false, results, after);
    assert_eq!(told(&m).1, "Only a part is known to be applied to 0: A");
    let expected = [
        "XBAR offset: applied +90 MHz",
        "SYS voltage: applied 0 mV",
        "Clock lock: applied 200 to 2800 MHz",
        "XBAR voltage: 0 mV failed: x, the offsets may have been written",
    ];
    assert_eq!(lines(&m), expected);
    assert!(newest(&m).unsure);
    // Only the last one is still to be applied.
    assert_eq!(settings(&m), Some(Settings { xbar_mv: Some(0), ..Settings::default() }));
}

const PROFILE: Values = Values {
    core_offset_mhz: None,
    memory_offset_mhz: None,
    power_limit_percent: None,
    clock_lock: Some(Clocks { min_mhz: 200, max_mhz: 2800 }),
    xbar_offset_mhz: Some(120),
    xbar_voltage_mv: Some(20),
    sys_offset_mhz: None,
    sys_voltage_mv: Some(-20),
};

/// What is set already.
const SAME: Values = Values {
    clock_lock: Some(Clocks { min_mhz: 200, max_mhz: 2860 }),
    xbar_offset_mhz: Some(100),
    xbar_voltage_mv: Some(10),
    sys_voltage_mv: Some(-5),
    ..PROFILE
};

#[test]
fn profiles_hold_the_voltages() {
    let mut m = on();
    shelve(&mut m, PROFILE);
    let draft = m.draft().unwrap();
    let held = (draft.values.xbar_voltage_mv, draft.values.sys_voltage_mv);
    assert_eq!(held, (Some(10), Some(-5)));
    let expected =
        "XBAR offset +100 MHz, XBAR voltage +10 mV, SYS offset 0 MHz, SYS voltage -5 mV.";
    assert!(draft.detail.ends_with(expected), "{}", draft.detail);
    m.load();
    let sent = settings(&m).unwrap();
    assert_eq!((sent.xbar_mv, sent.sys_mv), (Some(20), Some(-20)));
    assert_eq!(m.profile_hint(), Hint::Match("The controls show this profile.".into()));

    // One of them cannot be written.
    let mut m = with(true, &[&fixed("-5")]);
    shelve(&mut m, PROFILE);
    let draft = m.draft().unwrap();
    assert_eq!(draft.values.sys_voltage_mv, None);
    assert!(!draft.detail.contains("left out"), "{}", draft.detail);
    m.load();
    let sent = settings(&m).unwrap();
    assert_eq!((sent.xbar_mv, sent.sys_mv), (Some(20), None));
    let left_out = "Not compared, since nvoc cannot change it on this GPU: SYS voltage.";
    let full = format!("The controls show the rest of this profile. {left_out}");
    assert_eq!(m.profile_hint(), Hint::Plain(Brief::new(left_out, full)));
    m.edit(Field::XbarVolts, "0");
    let short = "Differs in: XBAR voltage. Not compared: SYS voltage.";
    let full = format!("The controls differ from this profile in: XBAR voltage. {left_out}");
    assert_eq!(m.profile_hint(), Hint::Plain(Brief::new(short, full)));
    let detail = told(&m).2;
    let left_out = "Left out, since nvoc cannot change it on this GPU: SYS voltage.";
    assert!(detail.contains(left_out), "{detail}");

    // This nvoc does not have them, and cannot read the offset.
    let mut m = Monitor::new(true);
    m.record(info(&[&set(&card(0, "a"), "xbar_offset_mhz", "null")]), poll(1));
    m.record_check(capabilities(&FEATURES), at(1));
    shelve(&mut m, PROFILE);
    assert!(matches!(m.profile_hint(), Hint::Plain(t) if t.short.ends_with(
        "Not compared: XBAR offset, XBAR voltage, SYS voltage.") && t.full.contains(
        "cannot change it on this GPU: XBAR offset. Not compared, since this nvoc lacks support: XBAR voltage")));
    m.load();
    let detail = told(&m).2;
    let expected = "Left out, since nvoc cannot change it on this GPU: XBAR offset. Left out, \
                    since this nvoc lacks support: XBAR voltage, SYS voltage.";
    assert!(detail.contains(expected), "{detail}");
    let clocks = Settings { clocks_mhz: Some((200, 2800)), ..Settings::default() };
    assert_eq!(settings(&m), Some(clocks));
}

#[test]
fn a_profile_with_a_low_voltage_may_need_a_clock_lock() {
    for (values, expected) in [
        (Values { xbar_voltage_mv: Some(-1), ..Values::default() }, true),
        (Values { sys_voltage_mv: Some(5), ..Values::default() }, false),
    ] {
        let mut m = on();
        shelve(&mut m, values);
        m.load();
        let text = "A low XBAR or SYS voltage may be unstable without its clock lock.";
        assert_eq!(told(&m).2.starts_with(text), expected, "{}", told(&m).2);
    }
}

/// The rows that a change is about.
fn sent(settings: &Settings) -> Vec<Row> {
    let s = settings;
    let sent = [
        s.core_mhz.is_some(),
        s.memory_mhz.is_some(),
        s.power_percent.is_some(),
        s.clocks_mhz.is_some(),
        s.xbar_mhz.is_some(),
        s.xbar_mv.is_some(),
        s.sys_mhz.is_some(),
        s.sys_mv.is_some(),
    ];
    Row::ALL.into_iter().zip(sent).filter(|(_, sent)| *sent).map(|(row, _)| row).collect()
}

#[test]
fn amber_is_what_is_sent_whatever_is_done() {
    // Always the same numbers.
    let mut seed = 1_u64;
    let mut random = |below: usize| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) as usize % below
    };
    let texts = ["0", "10", "-5", "100", "150", "200", "2860", "51", "-51", "9999", "", "x"];
    let cards = [
        card(0, "a"),
        fixed("-5"),
        set(&card(0, "a"), "xbar_offset_mhz", "null"),
        fractional(),
        set(&card(0, "a"), "sys_msvdd_offset_mv", "80"),
    ];
    let mut m = on();
    let (mut applied, mut wrong, mut unchanged) = (0, 0, 0);
    for i in 0..5000 {
        let field = Field::ALL[random(Field::ALL.len())];
        match random(40) {
            0 => m.discard(),
            1 => drop(m.set_experimental(!m.experimental)),
            2 => m.record(info(&[&cards[random(cards.len())], &card(1, "b")]), poll(i + 2)),
            3 | 18 => {
                shelve(&mut m, [PROFILE, SAME][random(2)]);
                m.load();
            }
            4..12 => m.step(field, random(2) == 0),
            12..18 => m.drag(field, random(1001) as f32 / 1000., 332.),
            _ => m.edit(field, texts[random(texts.len())]),
        }
        let [amber, red] = marked(&m);
        match m.change(Act::Apply) {
            Some(change) => {
                applied += 1;
                let sent = sent(&settings(&m).unwrap());
                // Amber is what changes. The rest says that it is sent anyway.
                let same = again(&m);
                let marked = |row: &Row| amber.contains(row) || same.contains(row);
                let marked: Vec<_> = Row::ALL.into_iter().filter(marked).collect();
                assert_eq!((&sent, red.len()), (&marked, 0), "step {i}");
                assert_eq!((amber.len() + same.len(), m.count()), (sent.len(), amber.len()));
                unchanged += same.len();
                assert!(m.experimental || !change.action.is_experimental(), "step {i}");
            }
            None => {
                wrong += usize::from(!red.is_empty());
                let any = !amber.is_empty() || !again(&m).is_empty();
                assert!(m.count() == 0 && (!any || !red.is_empty()), "step {i}");
            }
        }
        assert!(amber.iter().chain(&red).all(|row| m.rows().contains(row)), "step {i}");
    }
    assert!(applied > 200 && wrong > 200 && unchanged > 100, "{applied} {wrong} {unchanged}");
}

#[test]
fn applied_voltages_of_a_profile_are_done() {
    let mut m = on();
    shelve(&mut m, Values { clock_lock: None, xbar_offset_mhz: None, ..PROFILE });
    m.load();
    let results = r#"{"setting":"xbar_msvdd","status":"applied","requested_mv":20},
        {"setting":"sys_msvdd","status":"applied","requested_mv":-20}"#;
    // Loaded values stay edits whatever the reading says, until they were applied.
    let after = [&*card(0, "a"), &card(1, "b")];
    run_on(&mut m, Act::Apply, "volts-loaded", true, results, after);
    assert!(!m.can_discard());
}

/// One that another tool set to 12.5 MHz, 12.5 mV and -0.5 mV.
fn fractional() -> String {
    let gpu = set(&card(0, "a"), "xbar_offset_mhz", "12.5");
    set(&set(&gpu, "xbar_msvdd_offset_mv", "12.5"), "sys_msvdd_offset_mv", "-0.5")
}

#[test]
fn a_fractional_reading_is_shown_as_it_is() {
    let mut m = with(true, &[&fractional()]);
    assert_eq!(
        [4, 5, 6, 7].map(|row| now_of(&m, row)),
        ["+12.5 MHz", "+12.5 mV", "0 MHz", "-0.5 mV"]
    );
    assert_eq!([Field::XbarVolts, Field::Sys].map(|f| m.text(f)), ["12.5", "0"]);
    assert_eq!(m.slider(Field::XbarVolts).unwrap().value, 12.5);
    assert_eq!(hint(&m, Field::XbarVolts), Hint::Plain("-50 to +50 mV".into()));
    assert_eq!((m.summary().as_str(), m.can(Act::Reset)), ("No changes.", true));
    assert_eq!((m.can(Act::Apply), marked(&m)), (false, [vec![], vec![]]));
    // Typing it again is no change, but its neighbours are.
    for text in ["12.5", " 12.50 ", "+12.5"] {
        m.edit(Field::XbarVolts, text);
        assert!(m.edits().is_none_or(|e| e.is_empty()), "{text}");
        assert_eq!(m.correction(Field::XbarVolts, text), None);
    }
    for text in ["12", "13"] {
        m.edit(Field::XbarVolts, text);
        let expected = format!("-d GPU-a --experimental --xbar-msvdd-offset={text} --json");
        assert_eq!(line(&m, Act::Apply), expected);
        assert_eq!(hint(&m, Field::XbarVolts), Hint::Pending(format!("+12.5 → +{text} mV").into()));
    }
    for text in ["12.6", "12."] {
        m.edit(Field::XbarVolts, text);
        assert_eq!(hint(&m, Field::XbarVolts), Hint::Problem("Enter a whole number.".into()));
    }
    // A whole reading still takes nothing else.
    m.edit(Field::XbarVolts, "12");
    m.edit(Field::Sys, "0.0");
    assert_eq!(hint(&m, Field::Sys), Hint::Problem("Enter a whole number.".into()));
}

#[test]
fn an_input_follows_from_one_fraction_to_the_next() {
    let mut m = with(true, &[&fractional()]);
    let next = set(&fractional(), "xbar_msvdd_offset_mv", "13.5");
    m.record(info(&[&next]), poll(2));
    assert_eq!(m.correction(Field::XbarVolts, "12.5").as_deref(), Some("13.5"));
    assert_eq!(m.correction(Field::XbarVolts, "13.5"), None);
}

#[test]
fn a_fractional_reading_is_compared_as_it_is() {
    for (field, text, risky) in [
        (Field::Xbar, "12", false),
        (Field::Xbar, "13", true),
        (Field::XbarVolts, "12", true),
        (Field::XbarVolts, "13", false),
        (Field::SysVolts, "-1", true),
        (Field::SysVolts, "0", false),
    ] {
        let mut m = with(true, &[&fractional()]);
        m.edit(field, text);
        assert_eq!(settings(&m).map(|s| sent(&s)), Some(vec![Row::Slider(field)]));
        let noted = matches!(m.hint(Row::Clocks), Hint::Note(_));
        assert_eq!(noted, risky, "{field:?} {text}");
    }
    let detail = with(false, &[&fractional()]).reset_question().unwrap().detail;
    let set = "The XBAR offset (+12.5 MHz), XBAR voltage (+12.5 mV) and SYS voltage (-0.5 mV) stay";
    assert!(detail.contains(set), "{detail}");
}

#[test]
fn a_reset_that_leaves_half_a_millivolt_is_mentioned() {
    let results = r#"{"setting":"gpu_clocks","status":"applied"},
        {"setting":"gpu_offset","status":"applied","requested_mhz":0},
        {"setting":"mem_offset","status":"applied","requested_mhz":0},
        {"setting":"power_limit","status":"applied","requested_percent":100},
        {"setting":"xbar_offset","status":"applied","requested_mhz":0},
        {"setting":"xbar_msvdd","status":"applied","requested_mv":0},
        {"setting":"sys_offset","status":"applied","requested_mhz":0}"#;
    for (value, listed) in [("-0.5", true), ("0", false)] {
        let gpu = set(&card(0, "a"), "sys_msvdd_offset_mv", value);
        let mut m = with(true, &[&gpu, &card(1, "b")]);
        run_on(&mut m, Act::Reset, "volts-half", true, results, [&gpu, &card(1, "b")]);
        let told = lines(&m).iter().any(|l| l.starts_with("SYS voltage"));
        assert_eq!(told, listed, "{:?}", lines(&m));
    }
}

#[test]
fn a_profile_leaves_a_fraction_out() {
    let mut m = with(true, &[&fractional()]);
    shelve(&mut m, Values { xbar_offset_mhz: Some(12), ..Values::default() });
    assert!(matches!(m.profile_hint(), Hint::Plain(t) if t.short == "Differs in: XBAR offset."));
    let draft = m.draft().unwrap();
    let v = draft.values;
    assert_eq!((v.xbar_offset_mhz, v.xbar_voltage_mv, v.sys_offset_mhz), (None, None, Some(0)));
    let expected = "Not a whole number and left out: XBAR offset (+12.5 MHz), XBAR voltage \
                    (+12.5 mV), SYS voltage (-0.5 mV).";
    assert!(draft.detail.contains(expected), "{}", draft.detail);
    assert!(!draft.detail.contains("Not known"), "{}", draft.detail);
    // What is typed is kept.
    m.edit(Field::XbarVolts, "13");
    let draft = m.draft().unwrap();
    assert_eq!(draft.values.xbar_voltage_mv, Some(13));
    assert!(!draft.detail.contains("XBAR voltage (+12.5"), "{}", draft.detail);
    m.load();
    assert_eq!(line(&m, Act::Apply), "-d GPU-a --experimental --xbar-offset=12 --json");
}

#[test]
fn a_step_never_goes_the_other_way() {
    let step = |field: Field, key: &str, value: &str, up: bool| {
        let mut m = with(true, &[&set(&card(0, "a"), key, value)]);
        m.step(field, up);
        m.edits().and_then(|_| m.can_discard().then(|| m.text(field)))
    };
    let volts = |value, up| step(Field::XbarVolts, "xbar_msvdd_offset_mv", value, up);
    for (value, down, up) in [
        ("80", Some("50"), None),
        ("52", Some("50"), None),
        ("50.5", Some("50"), None),
        ("50", Some("45"), None),
        ("47", Some("42"), Some("50")),
        ("49.5", Some("45"), Some("50")),
        ("12.5", Some("8"), Some("17")),
        ("-0.5", Some("-5"), Some("4")),
        ("4.5", Some("0"), Some("9")),
        ("-12.5", Some("-17"), Some("-8")),
        ("-50", None, Some("-45")),
        ("-80", None, Some("-50")),
    ] {
        let got = [volts(value, false), volts(value, true)];
        assert_eq!(got.each_ref().map(|t| t.as_deref()), [down, up], "{value}");
    }
    // The same goes for the other sliders.
    for (field, key) in [
        (Field::Core, "gpu_offset_mhz"),
        (Field::Memory, "mem_offset_mhz"),
        (Field::Xbar, "xbar_offset_mhz"),
        (Field::Sys, "sys_offset_mhz"),
        (Field::SysVolts, "sys_msvdd_offset_mv"),
    ] {
        let range = with(true, &[&card(0, "a")]).slider(field).unwrap().range;
        let (above, below) = ((range.end() + 30).to_string(), (range.start() - 30).to_string());
        assert_eq!(step(field, key, &above, true), None, "{field:?}");
        assert_eq!(step(field, key, &above, false), Some(range.end().to_string()), "{field:?}");
        assert_eq!(step(field, key, &below, false), None, "{field:?}");
        assert_eq!(step(field, key, &below, true), Some(range.start().to_string()), "{field:?}");
    }
    // What was typed too.
    let mut m = on();
    let mut from = |field, text: &str, up| {
        m.edit(field, text);
        m.step(field, up);
        m.text(field)
    };
    assert_eq!(
        [from(Field::Power, "900", true), from(Field::XbarVolts, "-70", false)],
        ["900", "-70"]
    );
    let high = on().slider(Field::Power).unwrap().range.end().to_string();
    assert_eq!(
        [from(Field::Power, "900", false), from(Field::XbarVolts, "-70", true)],
        [&high, "-50"]
    );
}

#[test]
fn a_voltage_is_not_tried_again_after_switching_off() {
    let retry = |m: &Monitor| m.messages(today()).find_map(|e| e.retry);
    let mut m = on();
    m.edit(Field::XbarVolts, "15");
    m.begin(Act::Apply, &experimental::target("a"), at(2)).unwrap();
    let outcome = Outcome::Refused { kind: ErrorKind::Busy, error: "x".into() };
    m.finish(Ending { outcome, warnings: vec![] });
    m.record(info(&[&card(0, "a"), &card(1, "b")]), poll(3));
    assert_eq!(retry(&m), Some(Act::Apply));
    assert!(m.set_experimental(false));
    assert_eq!((retry(&m), line(&m, Act::Apply)), (None, String::new()));
}

#[test]
fn a_preview_of_a_voltage_goes_out_of_date() {
    let preview = |m: &mut Monitor| {
        m.edit(Field::XbarVolts, "15");
        let change = m.change(Act::Preview).unwrap();
        m.begin(Act::Preview, &change.target, at(2)).unwrap();
        let doc = r#"{"dry_run":true,"ok":true,"gpus":[{"uuid":"GPU-a","results":[
            {"setting":"xbar_msvdd","status":"preview","requested_mv":15}]}]}"#;
        let status = std::os::unix::process::ExitStatusExt::from_raw(0);
        let out = std::process::Output { status, stdout: doc.into(), stderr: vec![] };
        m.finish(Ending::of(&change, true, &out));
        assert_eq!(lines(m), ["XBAR voltage: would become +15 mV"]);
        assert!(!newest(m).stale);
    };
    let is_stale = |m: &Monitor| entries(m).into_iter().any(|e| e.report.stale);
    let mut m = on();
    preview(&mut m);
    m.edit(Field::XbarVolts, "20");
    assert!(is_stale(&m));
    let mut m = on();
    preview(&mut m);
    assert!(m.set_experimental(false) && is_stale(&m));
}

#[test]
fn sliders_mark_the_stock_value() {
    let mut m = on();
    let marks = |m: &Monitor| {
        let sliders = m.rows().into_iter().filter_map(|row| match row {
            Row::Slider(field) => Some((field, m.slider(field)?)),
            Row::Clocks => None,
        });
        sliders.map(|(field, track)| (field, track.stock, track.stock_mark())).collect::<Vec<_>>()
    };
    let expected = [
        (Field::Core, 0, Some(0.5)),
        (Field::Memory, 0, Some(0.25)),
        // 100% of the range from 69 to 105%.
        (Field::Power, 100, Some(31. / 36.)),
        (Field::Xbar, 0, Some(0.5)),
        (Field::XbarVolts, 0, Some(0.5)),
        (Field::Sys, 0, Some(0.5)),
        (Field::SysVolts, 0, Some(0.5)),
    ];
    assert_eq!(marks(&m), expected);
    // Whatever the slider is at.
    m.edit(Field::Core, "160");
    m.edit(Field::Power, "80");
    m.edit(Field::XbarVolts, "x");
    assert_eq!(marks(&m), expected);
}

#[test]
fn a_stock_value_outside_the_range_is_not_marked() {
    let limits = |low: &str, high: &str| {
        let gpu = set(&card(0, "a"), "xbar_msvdd_offset_min_mv", low);
        let m = with(true, &[&set(&gpu, "xbar_msvdd_offset_max_mv", high)]);
        m.slider(Field::XbarVolts).unwrap().stock_mark()
    };
    assert_eq!([limits("-50", "-10"), limits("1", "50")], [None, None]);
    assert_eq!([limits("-50", "0"), limits("0", "50")], [Some(1.), Some(0.)]);
    assert_eq!(limits("-10", "30"), Some(0.25));
}
