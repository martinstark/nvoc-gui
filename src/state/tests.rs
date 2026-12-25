use super::*;

mod edit;
mod experimental;
mod log;
mod profiles;
mod settings;
mod track;
mod voltages;
mod work;

const A: &str = r#"{"index":0,"name":"A","uuid":"GPU-a","gpu_clock_mhz":2000,"temp_c":40}"#;
const B: &str = r#"{"index":1,"name":"B","uuid":"GPU-b","gpu_clock_mhz":500,"temp_c":30}"#;

fn info(gpus: &[&str]) -> Result<Info, Error> {
    let json = format!(r#"{{"driver":"1.2","gpus":[{}]}}"#, gpus.join(","));
    Ok(serde_json::from_str(&json).unwrap())
}

fn failed() -> Result<Info, Error> {
    Err(Error::Failed("driver not loaded".into()))
}

fn at(secs: u64) -> Duration {
    Duration::from_secs(secs)
}

/// Records one reading per second, from second 1.
fn monitor(readings: impl IntoIterator<Item = Result<Info, Error>>) -> Monitor {
    let mut m = Monitor::default();
    for (i, reading) in (1..).zip(readings) {
        m.record(reading, poll(i));
    }
    m
}

fn poll(secs: u64) -> Poll {
    Poll { at: at(secs), took: Duration::ZERO, every: at(1) }
}

fn a() -> GpuId {
    GpuId::Uuid("GPU-a".into())
}

fn b() -> GpuId {
    GpuId::Uuid("GPU-b".into())
}

fn labels(m: &Monitor) -> Vec<String> {
    m.choices().into_iter().map(|c| c.label).collect()
}

fn clocks(m: &Monitor, now: u64) -> Vec<Vec<f64>> {
    let runs = m.history(Metric::CoreClock).unwrap().runs(at(now));
    runs.into_iter().map(|run| run.into_iter().map(|(_, v)| v).collect()).collect()
}

fn clock(m: &Monitor) -> String {
    m.value(Metric::CoreClock).number
}

fn title(m: &Monitor) -> Option<String> {
    m.problem().map(|p| p.title)
}

fn status(m: &Monitor, now: u64) -> String {
    m.status(at(now)).map(|s| s.text).unwrap_or_default()
}

/// The settings as the window lists them.
fn now(m: &Monitor) -> Vec<Setting> {
    m.settings().map(|(_, setting)| setting).collect()
}

fn today() -> jiff::civil::Date {
    jiff::civil::date(2026, 12, 24)
}

/// The newest first.
fn entries(m: &Monitor) -> Vec<Entry> {
    m.messages(today()).collect()
}

fn newest(m: &Monitor) -> Report {
    entries(m).swap_remove(0).report
}

fn capabilities(features: &[&str]) -> Result<Capabilities, Error> {
    Ok(Capabilities { features: features.iter().map(|&f| f.into()).collect() })
}

#[test]
fn keeps_history_for_every_gpu() {
    let mut m = monitor([info(&[A, B]), info(&[A, B])]);
    assert_eq!((m.selected(), clocks(&m, 2)), (Some(&a()), vec![vec![2000., 2000.]]));
    m.select(b());
    assert_eq!(clocks(&m, 2), [[500., 500.]]);
    assert_eq!(clock(&m), "500");
}

#[test]
fn history_breaks_where_a_poll_or_a_field_is_missing() {
    let null = r#"{"index":0,"name":"A","uuid":"GPU-a","gpu_clock_mhz":null,"temp_c":41}"#;
    let error = r#"{"index":0,"name":"A","error":"x"}"#;
    let m = monitor([
        info(&[A]),
        info(&[null]),
        info(&[A]),
        failed(),
        info(&[A]),
        info(&[error]),
        info(&[A]),
        info(&[]),
        info(&[A]),
    ]);
    assert_eq!(clocks(&m, 9), vec![vec![2000.]; 5]);
    let temps = m.history(Metric::Temperature).unwrap().runs(at(9));
    assert_eq!(temps[0].len(), 3);
}

#[test]
fn follows_a_gpu_by_uuid_when_its_index_changes() {
    let mut m = monitor([info(&[A, B])]);
    m.select(b());
    m.record(info(&[&B.replace(r#""index":1"#, r#""index":0"#)]), poll(2));
    assert_eq!((m.selected(), clock(&m).as_str()), (Some(&b()), "500"));
    assert_eq!(labels(&m), ["0: B"]);
    assert_eq!(clocks(&m, 2), [[500., 500.]]);
}

#[test]
fn a_selected_gpu_that_disappears_stays_selected() {
    let mut m = monitor([info(&[A, B]), info(&[&B.replace(r#""index":1"#, r#""index":0"#)])]);
    assert_eq!(m.selected(), Some(&a()));
    assert_eq!(title(&m).as_deref(), Some("This GPU is gone"));
    assert!(status(&m, 10).starts_with("This GPU is gone. Last reading 9 s ago. nvoc no longer"));
    assert_eq!(clock(&m), "n/a");
    assert_eq!(labels(&m), ["0: B", "A (gone)"]);

    m.record(info(&[A, B]), poll(3));
    assert_eq!((title(&m), clock(&m).as_str()), (None, "2000"));
    assert_eq!(clocks(&m, 3), [[2000.], [2000.]]);
}

#[test]
fn an_unselected_gpu_that_disappears_leaves_the_picker() {
    let mut m = monitor([info(&[A, B]), info(&[A])]);
    assert_eq!(labels(&m), ["0: A"]);
    // Its history is still there when it comes back, but not forever.
    m.record(info(&[A, B]), poll(3));
    m.select(b());
    assert_eq!(clocks(&m, 3).len(), 2);
    m.select(a());
    m.record(info(&[A]), poll(200));
    assert_eq!(m.gpus.len(), 1);
}

#[test]
fn a_new_gpu_does_not_change_the_selection() {
    let m = monitor([info(&[B]), info(&[A, B])]);
    assert_eq!((m.selected(), labels(&m)), (Some(&b()), vec!["0: A".into(), "1: B".into()]));
}

#[test]
fn an_unreadable_gpu_keeps_its_identity_by_index() {
    let error = r#"{"index":0,"name":"unknown","error":"gpu lost"}"#;
    let mut m = monitor([info(&[A, B]), info(&[error, B])]);
    assert_eq!(m.selected(), Some(&a()));
    assert_eq!(labels(&m), ["0: A (unreadable)", "1: B"]);
    assert_eq!(title(&m).as_deref(), Some("nvoc cannot read this GPU"));
    assert!(m.has_readings());
    m.record(info(&[A, B]), poll(3));
    assert_eq!((title(&m), clock(&m).as_str()), (None, "2000"));
}

const UNKNOWN: &str = r#"{"index":0,"name":"unknown","error":"x"}"#;

fn unreadable(index: u32, name: &str) -> String {
    format!(r#"{{"index":{index},"name":"{name}","error":"{name} not supported"}}"#)
}

#[test]
fn an_unreadable_gpu_is_not_mistaken_for_another() {
    // A left and B moved to its index, or a different card took its place.
    for reading in [vec![UNKNOWN], vec![unreadable(0, "C").as_str(), B]] {
        let m = monitor([info(&[A, B]), info(&reading)]);
        assert_eq!(title(&m).as_deref(), Some("This GPU is gone"), "{reading:?}");
        assert_eq!(labels(&m).last().unwrap(), "A (gone)");
    }
}

#[test]
fn a_gpu_listed_at_another_index_does_not_lend_its_name() {
    let moved = A.replace(r#""index":0"#, r#""index":1"#);
    let m = monitor([info(&[A, B]), info(&[UNKNOWN, &moved])]);
    assert_eq!(labels(&m), ["0: Unknown GPU (unreadable)", "1: A"]);
    assert_eq!(clocks(&m, 2), [[2000., 2000.]]);
}

#[test]
fn a_gpu_that_is_gone_only_comes_back_by_uuid() {
    let b_first = B.replace(r#""index":1"#, r#""index":0"#);
    let error = unreadable(0, "A");
    let mut m = monitor([info(&[A, B]), info(&[&b_first]), info(&[&error])]);
    assert_eq!(labels(&m), ["0: A (unreadable)", "A (gone)"]);
    assert_eq!(title(&m).as_deref(), Some("This GPU is gone"));
    m.record(info(&[A]), poll(4));
    assert_eq!((title(&m), clock(&m).as_str()), (None, "2000"));
}

#[test]
fn an_unnamed_selection_does_not_move_to_another_card() {
    let both = |second| [unreadable(0, "4090"), unreadable(1, second)];
    // The same model twice must not be confused either.
    for second in ["3080", "4090"] {
        let [first, other] = both(second);
        let left = unreadable(0, second);
        let m = monitor([info(&[&first, &other]), info(&[&left]), info(&[&left])]);
        assert_eq!(title(&m).as_deref(), Some("This GPU is gone"));
        assert_eq!(labels(&m), [format!("0: {second} (unreadable)"), "4090 (gone)".into()]);
        let ids: Vec<_> = m.choices().into_iter().map(|c| c.id).collect();
        assert_ne!(ids[0], ids[1]);
    }
    // Nor to a different card in the same place.
    let [first, other] = both("3080");
    let swapped = unreadable(0, "3060");
    let m = monitor([info(&[&first, &other]), info(&[&swapped, &other])]);
    assert_eq!(title(&m).as_deref(), Some("This GPU is gone"));
}

#[test]
fn an_error_after_a_move_stays_with_the_gpu_that_moved() {
    let first = unreadable(0, "X");
    let b_first = B.replace(r#""index":1"#, r#""index":0"#);
    let mut m = monitor([info(&[&first, B])]);
    let x = m.choices()[0].id.clone();
    m.select(x.clone());
    m.record(info(&[&b_first]), poll(2));
    m.record(info(&[UNKNOWN]), poll(3));
    assert_eq!((m.selected(), title(&m).as_deref()), (Some(&x), Some("This GPU is gone")));
    assert_eq!(labels(&m), ["0: B (unreadable)", "X (gone)"]);
}

#[test]
fn a_different_card_does_not_inherit_an_unnamed_selection() {
    let m = monitor([info(&[&unreadable(0, "X")]), info(&[A])]);
    assert_eq!(title(&m).as_deref(), Some("This GPU is gone"));
    assert_eq!(labels(&m), ["0: A", "X (gone)"]);
}

#[test]
fn the_same_model_with_another_uuid_is_another_gpu() {
    let m = monitor([info(&[A]), info(&[&A.replace("GPU-a", "GPU-c")])]);
    assert_eq!((m.selected(), title(&m).as_deref()), (Some(&a()), Some("This GPU is gone")));
    assert_eq!(labels(&m), ["0: A", "A (gone)"]);
}

#[test]
fn a_gpu_first_seen_without_uuid_keeps_the_selection_when_it_works() {
    let mut m = monitor([info(&[&unreadable(0, "A")])]);
    assert!(matches!(m.selected(), Some(GpuId::Unnamed(_))) && !m.has_readings());
    m.record(info(&[&unreadable(0, "A")]), poll(2));
    assert_eq!(labels(&m), ["0: A (unreadable)"]);
    m.record(info(&[A]), poll(3));
    assert_eq!((m.selected(), m.gpus.len(), title(&m)), (Some(&a()), 1, None));
}

#[test]
fn starts_with_a_working_gpu_and_keeps_the_other_in_the_picker() {
    let json = include_str!("../../tests/fixtures/info-mixed.json");
    let mut m = monitor([Ok(serde_json::from_str(json).unwrap())]);
    assert_eq!((clock(&m).as_str(), title(&m)), ("210", None));
    let expected = ["0: NVIDIA GeForce RTX 4090 (unreadable)", "1: NVIDIA GeForce RTX 5090"];
    assert_eq!(labels(&m), expected);
    m.select(m.choices()[0].id.clone());
    let problem = m.problem().unwrap();
    assert_eq!(problem.title, "nvoc cannot read this GPU");
    assert_eq!(problem.detail, "nvoc: not supported by this gpu.");
    assert!(!m.has_readings());
    // The place of the readings says it. There is no old one, and the messages stay.
    assert!(m.ready() && m.status(at(2)).is_none());
}

#[test]
fn an_old_reading_is_never_current() {
    for reading in [failed(), Err(Error::TimedOut(at(5)))] {
        let m = monitor([info(&[A]), reading]);
        assert_eq!(clock(&m), "n/a");
        assert!(now(&m).iter().all(|s| s.value.number == "n/a"));
        assert!(m.has_readings());
        assert!(status(&m, 4).contains(". Last reading 3 s ago. "), "{}", status(&m, 4));
    }
}

#[test]
fn every_failure_has_a_message() {
    let parse = || serde_json::from_str::<Info>("x").unwrap_err();
    let cases = [
        (Error::Missing("/x/nvoc".into()), "nvoc was not found", "/x/nvoc"),
        (
            Error::Io(std::io::ErrorKind::PermissionDenied.into()),
            "nvoc could not be started",
            "denied",
        ),
        (Error::TimedOut(at(5)), "nvoc does not answer", "after 5 s"),
        (Error::Stuck, "nvoc does not answer", "cannot be stopped"),
        (Error::Usage("bad argument".into()), "This nvoc is too old", "bad argument"),
        (
            Error::Failed("driver not loaded".into()),
            "nvoc could not read the GPUs",
            "driver not loaded",
        ),
        (Error::Parse(parse()), "The output of nvoc could not be understood", "expected value"),
    ];
    for (error, title, detail) in cases {
        let m = monitor([Err(error)]);
        let problem = m.problem().unwrap();
        assert_eq!(problem.title, title);
        assert!(problem.detail.contains(detail), "{}", problem.detail);
        assert!(!m.has_readings() && !m.ready() && m.choices().is_empty());
    }
}

#[test]
fn waiting_and_no_gpu_have_a_message() {
    assert_eq!(title(&monitor([])).as_deref(), Some("Reading GPUs…"));
    assert_eq!(title(&monitor([info(&[])])).as_deref(), Some("No NVIDIA GPU found"));
    assert_eq!(title(&monitor([info(&[A])])), None);
}

fn with_support(result: Result<Capabilities, Error>) -> Monitor {
    let mut m = monitor([info(&[A])]);
    m.record_check(result, at(1));
    m
}

fn too_old() -> Error {
    Error::Usage("unrecognized subcommand".into())
}

#[test]
fn notice_tells_when_settings_cannot_be_changed() {
    let notice = |result| with_support(result).notice();
    assert_eq!(monitor([info(&[A])]).notice(), None);
    for old in [Err(too_old()), capabilities(&[]), capabilities(&["reset.json"])] {
        let notice = notice(old).unwrap();
        assert_eq!(notice.title, "This nvoc cannot change settings");
        assert_eq!(notice.detail, "Readings still work. To change settings, update nvoc.");
    }
    let no_reset = notice(capabilities(&["apply.json"])).unwrap();
    assert_eq!(no_reset.title, "This nvoc cannot reset settings");
    // Without the ones that only add a detail.
    assert_eq!(notice(capabilities(&["apply.json", "reset.json"])), None);
}

#[test]
fn a_failed_check_does_not_mean_an_old_nvoc() {
    let notice = |error| with_support(Err(error)).notice().unwrap();
    let slow = notice(Error::TimedOut(at(5)));
    assert_eq!(slow.title, "Could not check what this nvoc supports");
    assert_eq!(slow.detail, "nvoc does not answer. It was stopped after 5 s.");
    let garbage = notice(Error::Parse(serde_json::from_str::<Info>("x").unwrap_err()));
    let expected = "The output of nvoc could not be understood. This may be another program";
    assert!(garbage.detail.starts_with(expected), "{}", garbage.detail);
}

#[test]
fn no_notice_while_readings_fail() {
    for check in [too_old(), Error::Stuck] {
        let mut m = with_support(Err(check));
        assert!(m.notice().is_some());
        for reading in [failed(), info(&[]), info(&[&unreadable(0, "A")])] {
            m.record(reading, poll(2));
            assert_eq!(m.notice(), None);
        }
    }
}

#[test]
fn checks_capabilities_again_until_settings_can_be_changed() {
    let mut m = Monitor::default();
    assert!(m.check_due(at(1)));
    m.record_check(Err(too_old()), at(1));
    assert!(!m.check_due(at(30)) && m.check_due(at(31)));
    m.record_check(capabilities(&["apply.json"]), at(31));
    assert!(m.check_due(at(61)));
    m.record_check(capabilities(&["apply.json", "reset.json"]), at(61));
    assert!(!m.check_due(at(1000)));
}

/// Every number is different, so a mix-up shows.
const DISTINCT: &str = r#"{"index":0,"name":"A","gpu_clock_mhz":2001,"mem_clock_mhz":14002,
    "temp_c":43,"power_w":304.5,"gpu_offset_mhz":-50,"mem_offset_mhz":1006,"power_limit_w":607,
    "power_limit_percent":108,"gpu_clock_lock":{"state":"locked","min_mhz":209,"max_mhz":2610}}"#;

#[test]
fn values_show_their_own_reading_and_unit() {
    let m = monitor([info(&[DISTINCT])]);
    let values = Metric::ALL.map(|metric| format!("{}={}", metric.label(), m.value(metric)));
    assert_eq!(
        values,
        [
            "Core clock=2001 MHz",
            "Memory clock=14002 MHz",
            "Temperature=43 °C",
            "Power draw=304.5 W"
        ]
    );
    for (metric, value) in Metric::ALL.into_iter().zip([2001., 14002., 43., 304.5]) {
        assert_eq!(m.history(metric).unwrap().runs(at(1)), [[(0., value)]]);
    }
}

#[test]
fn driver_is_as_current_as_the_readings() {
    let mut m = monitor([info(&[A])]);
    assert_eq!(m.driver(), Some("1.2"));
    m.record(failed(), poll(2));
    assert_eq!(m.driver(), None);
}

#[test]
fn screen_readers_get_values_with_their_names() {
    let m = monitor([info(&[DISTINCT]), info(&[DISTINCT])]);
    assert_eq!(m.spoken(Metric::Temperature), "Temperature: 43 °C. Chart of the last 120 seconds.");
    let settings = now(&m).iter().map(Setting::spoken).collect::<Vec<_>>();
    assert_eq!(
        settings,
        [
            "Core offset: -50 MHz",
            "Memory offset: +1006 MHz",
            "Power limit: 607 W",
            "Clock lock: 209–2610 MHz, last applied by nvoc, which cannot read it back",
        ]
    );
    // The window shows no words, and only the unit that is not next to the control.
    let shown: Vec<_> = now(&m).iter().map(Setting::summary).collect();
    let texts: [&str; 4] = std::array::from_fn(|i| shown[i].short.as_str());
    assert_eq!(texts, ["-50", "+1006", "607 W", "209–2610"]);
    // Who points at the lock learns where it comes from.
    assert!(shown[..3].iter().all(|s| s.full == s.short));
    assert!(shown[3].full.ends_with("last applied by nvoc, which cannot read it back"));
    let empty = monitor([info(&[A])]);
    assert_eq!(empty.spoken(Metric::Power), "Power draw: n/a. Chart of the last 120 seconds.");
    assert_eq!(now(&empty)[2].spoken(), "Power limit: n/a");
}

#[test]
fn settings_have_a_state_for_zero_unlocked_and_unknown() {
    let zero = now(&monitor([info(&[r#"{"index":0,"gpu_offset_mhz":0}"#])]));
    let shown = [0, 1, 2, 3].map(|row| zero[row].summary().short);
    assert_eq!(shown, ["0", "n/a", "n/a", "n/a"]);
    let lock = |state: &str| {
        let gpu = format!(r#"{{"index":0,"gpu_clock_lock":{state}}}"#);
        now(&monitor([info(&[&gpu])]))[3].summary().short
    };
    let unlocked = lock(r#"{"state":"unlocked","min_mhz":null,"max_mhz":null}"#);
    assert_eq!(unlocked, "Unlocked");
    assert_eq!(lock("null"), "n/a");
    assert_eq!(lock(r#"{"state":"frozen"}"#), "n/a");
}

#[test]
fn polls_slower_while_hidden() {
    assert!(interval(false) > interval(true));
}
