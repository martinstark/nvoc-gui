use super::{
    edit::{gpu, ready, set, settings},
    *,
};
use crate::nvoc::{Change, Ending, Outcome, Preview, Settings, Target, fake::Stage};

/// A GPU with the four values the pretend nvoc reports in these tests.
fn at_values(core: &str, mem: &str, watts: &str) -> String {
    let a = set(&gpu(0, "a"), "gpu_offset_mhz", core);
    set(&set(&a, "mem_offset_mhz", mem), "power_limit_w", watts)
}

fn target(letter: &str) -> Target {
    Target::new(&format!("GPU-{letter}")).unwrap()
}

/// Core offset, memory offset and power limit edited.
fn edited() -> Monitor {
    let mut m = ready(&[&gpu(0, "a"), &gpu(1, "b")]);
    m.edit(Field::Core, "-120");
    m.edit(Field::Memory, "2000");
    m.edit(Field::Power, "90");
    m
}

const APPLY: &str = "-d GPU-a --offset=-120 --memory-offset=2000 --power=90 --json";
const RESET: &str = "reset -d GPU-a --json";

const DROPPED: &str = "Your changes that are not applied are dropped for each setting that nvoc \
                       reports as reset.";

/// The three results in order, each "status" or "status: error".
fn answer(ok: bool, statuses: [&str; 3]) -> String {
    let values = [
        r#""setting":"gpu_offset","requested_mhz":-120"#,
        r#""setting":"mem_offset","requested_mhz":2000"#,
        r#""setting":"power_limit","requested_percent":90,"actual_w":517"#,
    ];
    let result = |(status, value): (&str, &str)| {
        let (status, error) = status.split_once(": ").unwrap_or((status, ""));
        format!(r#"{{{value},"status":"{status}","error":"{error}"}}"#)
    };
    let results: Vec<_> = statuses.into_iter().zip(values).map(result).collect();
    format!(
        r#"{{"dry_run":false,"ok":{ok},"gpus":[{{"index":0,"uuid":"GPU-a","results":[{}]}}]}}"#,
        results.join(",")
    )
}

fn refusal(kind: &str) -> String {
    format!(r#"{{"dry_run":false,"ok":false,"gpus":[],"error":"why","error_kind":"{kind}"}}"#)
}

/// Presses the button of `act`, and says yes if it asks.
fn start(m: &mut Monitor, act: Act) -> Change {
    let target = match m.press(act).expect("cannot press") {
        Press::Start(target) => target,
        Press::Ask(question) => question.target,
    };
    let Some(Job::Write(change)) = m.begin(act, &target, at(2)) else { panic!("no write") };
    change
}

fn start_preview(m: &mut Monitor) -> Preview {
    let Some(Press::Start(target)) = m.press(Act::Preview) else { panic!("asked") };
    let Some(Job::Preview(preview)) = m.begin(Act::Preview, &target, at(2)) else {
        panic!("not a preview")
    };
    preview
}

/// Runs `act` against the fakes, up to the point where a new reading is due.
fn write(m: &mut Monitor, act: Act, stage: &Stage) {
    let change = start(m, act);
    let before = entries(m).len();
    m.finish(stage.run(&change));
    assert_eq!(status(m, 2), "Reading the GPU again…");
    assert_eq!(entries(m).len(), before);
}

/// The newest result of a preview or write.
fn report(m: &Monitor) -> Option<Report> {
    let (id, _) = m.newest_result()?;
    entries(m).into_iter().find(|e| e.id == id).map(|e| e.report)
}

/// What the list offers to try again.
fn retry(m: &Monitor) -> Option<Act> {
    let offers: Vec<_> = entries(m).into_iter().filter_map(|e| Some((e.id, e.retry?))).collect();
    assert!(offers.len() < 2);
    let (id, act) = *offers.first()?;
    assert_eq!(m.retry(id), Some(act));
    Some(act)
}

fn read(m: &mut Monitor, a: &str) {
    m.record(info(&[a, &gpu(1, "b")]), poll(3));
    assert!(m.waiting(at(3)).is_none());
}

fn lines(m: &Monitor) -> Vec<String> {
    report(m).unwrap().lines.into_iter().map(|l| l.text).collect()
}

fn told(m: &Monitor) -> (Severity, String) {
    let Message { severity, title, .. } = report(m).unwrap().message;
    (severity, title)
}

fn detail(m: &Monitor) -> String {
    report(m).unwrap().message.detail
}

/// All three edits are as they were.
fn all_kept(m: &Monitor) -> bool {
    let sent = settings(m).unwrap();
    (sent.core_mhz, sent.memory_mhz, sent.power_percent) == (Some(-120), Some(2000), Some(90))
}

#[test]
fn applies_and_shows_what_the_gpu_reports_afterwards() {
    let stage = Stage::new("applies");
    stage.expect(APPLY);
    stage.answer(&answer(true, ["applied"; 3]), "", 0);
    let mut m = edited();
    write(&mut m, Act::Apply, &stage);
    assert_eq!(stage.log("nvoc"), [APPLY, "done"]);
    assert_eq!(stage.log("pkexec").len(), 1);
    // The card came out a bit different from what was asked for.
    read(&mut m, &at_values("-105", "2000", "517"));
    assert_eq!(told(&m), (Severity::Success, "Applied to 0: A".into()));
    let expected = [
        "Core offset: applied -120 MHz",
        "Memory offset: applied +2000 MHz",
        "Power limit: applied 90%, which is 517 W",
    ];
    assert_eq!(lines(&m), expected);
    assert_eq!((m.text(Field::Core).as_str(), m.can_discard()), ("-105", false));
}

#[test]
fn a_partial_failure_keeps_the_edits_that_were_not_applied() {
    let stage = Stage::new("partial");
    stage.expect(APPLY);
    stage.answer(&answer(false, ["applied", "failed: no", "skipped"]), "", 1);
    let mut m = edited();
    write(&mut m, Act::Apply, &stage);
    read(&mut m, &at_values("-120", "1000", "575"));
    assert_eq!(told(&m), (Severity::Error, "Only a part was applied to 0: A".into()));
    let expected = [
        "Core offset: applied -120 MHz",
        "Memory offset: +2000 MHz failed: no",
        "Power limit: 90% skipped after the failure",
    ];
    assert_eq!(lines(&m), expected);
    let left = settings(&m).unwrap();
    assert_eq!((left.core_mhz, left.memory_mhz, left.power_percent), (None, Some(2000), Some(90)));
    assert_eq!(retry(&m), None);
}

#[test]
fn a_busy_gpu_can_be_tried_again() {
    let stage = Stage::new("busy");
    stage.expect(APPLY);
    stage.answer(&refusal("busy"), "", 1);
    let mut m = edited();
    write(&mut m, Act::Apply, &stage);
    read(&mut m, &gpu(0, "a"));
    assert_eq!(told(&m), (Severity::Warning, "Apply failed: the GPU was busy".into()));
    assert!(all_kept(&m));
    assert_eq!(retry(&m), Some(Act::Apply));
    // Not for another GPU.
    m.select(b());
    m.edit(Field::Core, "7");
    assert!(m.can(Act::Apply));
    assert_eq!(retry(&m), None);
    m.select(a());
    stage.answer(&answer(true, ["applied"; 3]), "", 0);
    let again = retry(&m).unwrap();
    write(&mut m, again, &stage);
    read(&mut m, &at_values("-120", "2000", "517"));
    assert_eq!(told(&m).0, Severity::Success);
    assert_eq!(stage.log("nvoc"), [APPLY, "done", APPLY, "done"]);
}

#[test]
fn trying_again_never_sends_something_else() {
    let busy = |act| {
        let mut m = edited();
        start(&mut m, act);
        let kind = crate::nvoc::ErrorKind::Busy;
        let outcome = Outcome::Refused { kind, error: "why".into() };
        m.finish(Ending { outcome, warnings: vec![] });
        read(&mut m, &gpu(0, "a"));
        assert_eq!(retry(&m), Some(act));
        m
    };
    let changes: [fn(&mut Monitor); 5] = [
        |m| m.edit(Field::Core, "-130"),
        |m| m.edit(Field::MaxClock, "2500"),
        |m| m.edit(Field::Core, "x"),
        |m| m.discard(),
        // The GPU has one of the values now, so that is no edit any more.
        |m| read(m, &at_values("-120", "1000", "575")),
    ];
    for change in changes {
        let mut m = busy(Act::Apply);
        let before = report(&m);
        change(&mut m);
        assert_eq!((retry(&m), report(&m)), (None, before));
    }
    // The same edits are the same attempt, and a reset does not depend on them.
    let mut m = busy(Act::Apply);
    m.edit(Field::Core, "-130");
    m.edit(Field::Core, "-120");
    assert_eq!(retry(&m), Some(Act::Apply));
    let mut m = busy(Act::Reset);
    m.discard();
    assert_eq!(retry(&m), Some(Act::Reset));
}

/// Whatever is done next, a report must stay true, so it says nothing about edits or "this" GPU.
#[test]
fn a_report_stays_true_whatever_happens_next() {
    use crate::nvoc::{ErrorKind::*, Fate, Fated, Sent, Setting};
    let kinds = [Busy, Permission, Driver, Device, Unsupported, Lock, Other];
    let failed = Fated {
        setting: Setting::GpuOffset,
        sent: Sent::Offset(-120),
        fate: Fate::Failed("no".into()),
    };
    let good = Fated { fate: Fate::Applied { watts: None }, ..failed.clone() };
    let outcomes = || {
        let mut all: Vec<_> =
            kinds.iter().map(|&kind| Outcome::Refused { kind, error: "why".into() }).collect();
        all.extend([
            Outcome::Reported { settings: vec![failed.clone()], problem: None },
            Outcome::Reported { settings: vec![good.clone()], problem: Some("why".into()) },
            Outcome::Rejected(None),
            Outcome::Dismissed,
            Outcome::Denied(None),
            Outcome::NotStarted("why".into()),
            Outcome::Unknown("why".into()),
        ]);
        all
    };
    for act in [Act::Apply, Act::Reset] {
        for outcome in outcomes() {
            let mut m = edited();
            start(&mut m, act);
            m.finish(Ending { outcome, warnings: vec![] });
            read(&mut m, &gpu(0, "a"));
            let told = report(&m).unwrap();
            let text = format!("{} {}", told.message.title, told.message.detail);
            assert!(text.contains("0: A"), "{text}");
            let title = told.message.title.to_lowercase();
            let names = if act == Act::Apply { ["apply", "applied"] } else { ["reset"; 2] };
            assert!(names.iter().any(|name| title.contains(name)), "{title}");
            for word in ["edit", "your change", "kept", "profile", "this GPU"] {
                assert!(!text.contains(word), "{text}");
            }
            m.edit(Field::Core, "1");
            m.discard();
            assert_eq!(m.summary(), "No changes.");
            m.select(b());
            assert_eq!(report(&m), Some(told));
        }
    }
}

#[test]
fn every_refusal_keeps_the_edits() {
    let stage = Stage::new("refusals");
    stage.expect(APPLY);
    for (kind, why) in [
        ("permission", "nvoc was not allowed to do this"),
        ("driver", "nvoc could not use the NVIDIA driver"),
        ("device", "nvoc could not reach the GPU"),
        ("unsupported", "nvoc did not support the GPU"),
        ("lock", "nvoc could not reserve the GPU"),
        ("other", "nvoc refused it"),
        ("new", "nvoc refused it"),
    ] {
        stage.answer(&refusal(kind), "", 1);
        let mut m = edited();
        write(&mut m, Act::Apply, &stage);
        read(&mut m, &gpu(0, "a"));
        assert_eq!(told(&m), (Severity::Error, format!("Apply failed: {why}")));
        assert_eq!(detail(&m), "Nothing was changed on 0: A. nvoc: why.");
        assert!(all_kept(&m) && retry(&m).is_none());
    }
}

#[test]
fn a_closed_prompt_is_no_error_and_a_denied_one_is() {
    let stage = Stage::new("prompts");
    let mut m = edited();
    stage.put("refuse", "126");
    write(&mut m, Act::Apply, &stage);
    read(&mut m, &gpu(0, "a"));
    assert_eq!(
        told(&m),
        (Severity::Info, "Apply cancelled: the password prompt was closed".into())
    );
    assert!(all_kept(&m));
    stage.put("refuse", "127");
    write(&mut m, Act::Apply, &stage);
    read(&mut m, &gpu(0, "a"));
    assert_eq!(told(&m), (Severity::Error, "Apply failed: not authorized".into()));
    assert!(detail(&m).contains("no polkit authentication agent"), "{}", detail(&m));
    assert!(all_kept(&m) && stage.log("nvoc").is_empty());
}

#[test]
fn an_unknown_result_is_never_a_success() {
    let stage = Stage::new("unknown");
    stage.expect(APPLY);
    let good = answer(true, ["applied"; 3]);
    for (stdout, code) in [("", 0), ("", 1), ("{", 0), (&*good, 1), (&*good, 101), (&good[1..], 0)]
    {
        stage.answer(stdout, "", code);
        let mut m = edited();
        write(&mut m, Act::Apply, &stage);
        // One of them did get through.
        read(&mut m, &at_values("-120", "1000", "575"));
        assert_eq!(
            told(&m),
            (Severity::Error, "It is not known what Apply changed on 0: A".into())
        );
        assert_eq!(lines(&m), [""; 0]);
        let left = settings(&m).unwrap();
        assert_eq!((left.core_mhz, left.memory_mhz), (None, Some(2000)));
    }
}

#[test]
fn a_setting_nvoc_left_out_keeps_its_edit() {
    let stage = Stage::new("left-out");
    stage.expect(APPLY);
    stage.answer(&answer(true, ["applied", "strange", "applied"]), "", 0);
    let mut m = edited();
    write(&mut m, Act::Apply, &stage);
    read(&mut m, &at_values("-120", "1000", "517"));
    assert_eq!(told(&m), (Severity::Error, "Only a part is known to be applied to 0: A".into()));
    assert_eq!(lines(&m)[1], "Memory offset: +2000 MHz, not known whether it was applied");
    assert_eq!(settings(&m).unwrap().memory_mhz, Some(2000));
}

#[test]
fn a_missing_pkexec_is_explained() {
    let mut m = edited();
    let change = start(&mut m, Act::Apply);
    let writer = crate::nvoc::Writer::new("/nonexistent/pkexec", "/nonexistent/nvoc");
    m.finish(writer.start(&change).unwrap_err());
    read(&mut m, &gpu(0, "a"));
    assert_eq!(told(&m), (Severity::Error, "Apply failed: nvoc could not be started".into()));
    assert!(detail(&m).contains("/nonexistent/pkexec") && all_kept(&m));
}

#[test]
fn a_warning_shows_next_to_a_good_result() {
    let stage = Stage::new("warning");
    stage.expect(APPLY);
    stage.answer(&answer(true, ["applied"; 3]), "warning: disk full\n", 0);
    let mut m = edited();
    write(&mut m, Act::Apply, &stage);
    read(&mut m, &at_values("-120", "2000", "517"));
    assert_eq!(told(&m), (Severity::Warning, "Applied to 0: A".into()));
    assert_eq!((detail(&m).as_str(), lines(&m).len()), ("warning: disk full.", 3));
}

#[test]
fn a_reset_asks_first_and_takes_the_edits_along() {
    let stage = Stage::new("reset");
    stage.expect(RESET);
    let results = r#"{"setting":"gpu_clocks","status":"applied"},{"setting":"mem_clocks","status":"applied"},
        {"setting":"gpu_offset","status":"applied","requested_mhz":0},{"setting":"mem_offset","status":"applied","requested_mhz":0},
        {"setting":"power_limit","status":"applied","requested_percent":100,"actual_w":575}"#;
    let doc = format!(
        r#"{{"dry_run":false,"ok":true,"gpus":[{{"index":0,"uuid":"GPU-a","results":[{results}]}}]}}"#
    );
    stage.answer(&doc, "", 0);
    let mut m = ready(&[&gpu(0, "a"), &gpu(1, "b")]);
    assert!(!m.reset_question().unwrap().detail.contains("not applied"));
    m.edit(Field::Core, "-120");
    let question = m.reset_question().unwrap();
    assert_eq!((question.title.as_str(), &question.target), ("Reset 0: A?", &target("a")));
    assert!(question.detail.ends_with(DROPPED));
    // Another GPU was picked while the question was open.
    m.select(b());
    assert_eq!(m.begin(Act::Reset, &question.target, at(2)), None);
    m.select(a());
    write(&mut m, Act::Reset, &stage);
    read(&mut m, &at_values("0", "0", "575"));
    assert_eq!(told(&m), (Severity::Success, "0: A was reset".into()));
    assert_eq!(lines(&m)[0], "Clock lock: unlocked");
    assert_eq!(lines(&m)[4], "Power limit: reset to 100%, which is 575 W");
    assert_eq!((m.can_discard(), stage.log("nvoc")), (false, vec![RESET.into(), "done".into()]));
}

#[test]
fn one_at_a_time_while_readings_go_on() {
    let mut m = edited();
    let change = start(&mut m, Act::Apply);
    assert_eq!(m.blocked(), Some("Wait until nvoc is done."));
    m.record(info(&[&at_values("150", "1000", "550"), &gpu(1, "b")]), poll(3));
    m.edit(Field::Core, "7");
    m.discard();
    for letter in ["a", "b"] {
        m.select(GpuId::Uuid(format!("GPU-{letter}")));
        for act in [Act::Preview, Act::Apply, Act::Reset] {
            assert!(!m.can(act) && m.begin(act, &target(letter), at(3)).is_none());
        }
    }
    m.select(a());
    assert_eq!(m.text(Field::Core), "-120");
    assert_eq!(status(&m, 4), "Waiting for the password or for nvoc…");
    assert!(status(&m, 14).starts_with("Still waiting (12 s). The password prompt may be behind"));
    // Announced once, not every second.
    let spoken = |now| m.status(at(now)).unwrap().spoken;
    assert_eq!(spoken(14), spoken(60));
    // Also not before the reading that follows it.
    m.finish(Ending::not_started("x"));
    assert!(!m.can(Act::Apply) && m.closing_question().is_none());
    read(&mut m, &gpu(0, "a"));
    assert_eq!(m.begin(Act::Apply, &target("a"), at(4)), Some(Job::Write(change)));
}

#[test]
fn closing_asks_only_during_a_write() {
    let mut m = edited();
    assert_eq!(m.closing_question(), None);
    start_preview(&mut m);
    assert_eq!(m.closing_question(), None);
    m.finish(Ending::not_started("x"));
    start(&mut m, Act::Apply);
    assert_eq!(m.closing_question().unwrap().target, target("a"));
}

#[test]
fn a_result_belongs_to_the_gpu_it_was_for() {
    let stage = Stage::new("belongs");
    stage.expect(APPLY);
    stage.answer(&answer(true, ["applied"; 3]), "", 0);
    let mut m = edited();
    m.select(b());
    m.edit(Field::Core, "-120");
    m.select(a());
    let change = start(&mut m, Act::Apply);
    m.select(b());
    m.finish(stage.run(&change));
    read(&mut m, &at_values("-120", "2000", "517"));
    assert_eq!(told(&m).1, "Applied to 0: A");
    // The same edit of the other GPU is still open.
    assert_eq!(settings(&m).unwrap().core_mhz, Some(-120));
}

#[test]
fn says_whether_the_gpu_was_read_after_a_write() {
    let unknown = "nvoc gave no usable result. It broke.";
    let told = |outcome, reading| {
        let mut m = edited();
        start(&mut m, Act::Apply);
        m.finish(Ending { outcome, warnings: vec![] });
        m.record(reading, poll(3));
        let detail = detail(&m);
        m.record(info(&[&gpu(0, "a")]), poll(4));
        assert!(all_kept(&m));
        detail
    };
    let broke = || Outcome::Unknown("It broke".into());
    assert_eq!(
        told(broke(), info(&[&gpu(0, "a")])),
        format!("{unknown} The GPU was read again afterwards.")
    );
    for reading in [failed, || info(&[&gpu(0, "b")])] {
        assert_eq!(
            told(broke(), reading()),
            format!("{unknown} The GPU could not be read afterwards either.")
        );
        let told = told(Outcome::Dismissed, reading());
        assert!(told.starts_with("Nothing was changed on "), "{told}");
        assert!(told.ends_with(". The GPU could not be read afterwards."), "{told}");
    }
}

#[test]
fn a_preview_changes_nothing_and_is_out_of_date_after_the_next_edit() {
    let stage = Stage::new("preview");
    stage.expect("-d GPU-a --offset=-120 --memory-offset=2000 --power=90 --dry-run --json");
    let doc = answer(true, ["preview"; 3]).replace(r#""dry_run":false"#, r#""dry_run":true"#);
    stage.answer(&doc, "", 0);
    let client = crate::nvoc::Client::new(stage.dir().join("nvoc"), at(10));
    let mut m = edited();
    let preview = start_preview(&mut m);
    m.finish_preview(client.preview(&preview));
    assert_eq!(told(&m), (Severity::Info, "Preview for 0: A. Nothing was changed.".into()));
    assert_eq!(lines(&m)[2], "Power limit: would become 90%, which is 517 W");
    assert!(all_kept(&m) && stage.log("pkexec").is_empty());
    assert!(!stale(&m));
    m.edit(Field::Core, "-130");
    assert!(stale(&m));
    let title = "Out of date: Preview for 0: A. Nothing was changed.";
    assert_eq!(told(&m), (Severity::Info, title.into()));
    assert_eq!(detail(&m), "Apply would no longer send this.");
    // Which is not true any more if the old value comes back.
    m.edit(Field::Core, "-120");
    assert!(!stale(&m));
    start_preview(&mut m);
    m.finish_preview(Err(Error::TimedOut(at(10))));
    assert_eq!(told(&m), (Severity::Error, "The preview did not work".into()));
}

#[test]
fn each_button_starts_what_it_says() {
    let m = edited();
    for (act, label, press) in [
        (Act::Preview, "Preview", Press::Start(target("a"))),
        (Act::Apply, "Apply", Press::Start(target("a"))),
        (Act::Reset, "Reset…", Press::Ask(m.reset_question().unwrap())),
    ] {
        assert_eq!((act.label(), m.press(act)), (label, Some(press)));
        let job = edited().begin(act, &target("a"), at(2)).unwrap();
        match act {
            Act::Preview => assert!(matches!(job, Job::Preview(_))),
            _ => assert!(matches!(job, Job::Write(_))),
        }
    }
    assert_eq!(ready(&[&gpu(0, "a")]).press(Act::Apply), None);
}

#[test]
fn a_command_nvoc_does_not_know_is_explained() {
    let stage = Stage::new("usage");
    stage.expect(APPLY);
    stage.answer("", "error: unexpected argument '--power' found\n", 2);
    let mut m = edited();
    write(&mut m, Act::Apply, &stage);
    read(&mut m, &gpu(0, "a"));
    assert_eq!(told(&m), (Severity::Error, "Apply failed: nvoc did not know the command".into()));
    assert_eq!(
        detail(&m),
        "Nothing was changed on 0: A. nvoc may be too old or too new. nvoc: unexpected argument '--power' found."
    );
    assert!(all_kept(&m));
}

#[test]
fn an_applied_clock_lock_is_done() {
    let stage = Stage::new("lock");
    stage.expect("-d GPU-a --clocks=200,2860 --json");
    let result = r#"{"setting":"gpu_clocks","status":"applied","requested_min_mhz":200,"requested_max_mhz":2860}"#;
    let doc = format!(
        r#"{{"dry_run":false,"ok":true,"gpus":[{{"index":0,"uuid":"GPU-a","results":[{result}]}}]}}"#
    );
    stage.answer(&doc, "", 0);
    let mut m = ready(&[&gpu(0, "a"), &gpu(1, "b")]);
    m.edit(Field::MinClock, "200");
    write(&mut m, Act::Apply, &stage);
    read(&mut m, &gpu(0, "a"));
    assert_eq!(
        (lines(&m)[0].as_str(), m.can_discard()),
        ("Clock lock: applied 200 to 2860 MHz", false)
    );
}

#[test]
fn a_clock_lock_is_kept_after_an_unknown_result() {
    let mut m = ready(&[&gpu(0, "a")]);
    m.edit(Field::MaxClock, "2900");
    start(&mut m, Act::Apply);
    m.finish(Ending { outcome: Outcome::Unknown("x".into()), warnings: vec![] });
    let lock = r#"{"state":"locked","min_mhz":200,"max_mhz":2900}"#;
    m.record(info(&[&set(&gpu(0, "a"), "gpu_clock_lock", lock)]), poll(3));
    assert_eq!(settings(&m).unwrap().clocks_mhz, Some((200, 2900)));
}

#[test]
fn a_busy_reset_asks_again_and_mentions_new_edits() {
    let stage = Stage::new("busy-reset");
    stage.expect(RESET);
    stage.answer(&refusal("busy"), "", 1);
    let mut m = ready(&[&gpu(0, "a"), &gpu(1, "b")]);
    write(&mut m, Act::Reset, &stage);
    read(&mut m, &gpu(0, "a"));
    let again = |m: &Monitor| {
        let Some(Press::Ask(question)) = m.press(retry(m).unwrap()) else { panic!("no question") };
        question.detail.contains(DROPPED)
    };
    assert!(!again(&m));
    m.edit(Field::Core, "7");
    assert!(again(&m));
}

#[test]
fn cards_of_the_same_model_are_told_apart() {
    let twin = |index, letter| set(&gpu(index, letter), "name", r#""X""#);
    let mut m = ready(&[&twin(0, "a"), &twin(1, "b")]);
    m.select(b());
    assert_eq!(m.reset_question().unwrap().title, "Reset 1: X?");
    m.edit(Field::Core, "7");
    start(&mut m, Act::Apply);
    m.finish(Ending { outcome: Outcome::Unknown("x".into()), warnings: vec![] });
    m.record(info(&[&twin(0, "a"), &twin(1, "b")]), poll(3));
    let preview = start_preview(&mut m);
    m.finish(done(&preview.0));
    assert_eq!(told(&m).1, "Preview for 1: X. Nothing was changed.");
    // The message uses the same name as the picker, also when that changes.
    m.record(info(&[&twin(0, "b"), &twin(1, "a")]), poll(4));
    assert_eq!(told(&m).1, "Preview for 0: X. Nothing was changed.");
    assert_eq!(labels(&m), ["0: X", "1: X"]);
}

fn stale(m: &Monitor) -> bool {
    report(m).unwrap().stale
}

/// The core offset was applied.
fn applied() -> Ending {
    use crate::nvoc::{Fate, Fated, Sent, Setting};
    let fate = Fate::Applied { watts: None };
    let core = Fated { setting: Setting::GpuOffset, sent: Sent::Offset(7), fate };
    Ending { outcome: Outcome::Reported { settings: vec![core], problem: None }, warnings: vec![] }
}

/// A preview that lists what was asked for.
fn done(change: &Change) -> Ending {
    use crate::nvoc::{Action, Fate, Fated, Sent, Setting};
    let Action::Apply(Settings { core_mhz: Some(mhz), .. }) = change.action else { panic!() };
    let fate = Fate::Preview { watts: None };
    let core = Fated { setting: Setting::GpuOffset, sent: Sent::Offset(mhz), fate };
    let outcome = Outcome::Reported { settings: vec![core], problem: None };
    Ending { outcome, warnings: vec![] }
}

#[test]
fn a_preview_belongs_to_the_edits_of_its_gpu() {
    let previewed = || {
        let mut m = ready(&[&gpu(0, "a"), &gpu(1, "b")]);
        m.edit(Field::Core, "7");
        let preview = start_preview(&mut m);
        m.finish(done(&preview.0));
        assert_eq!(lines(&m), ["Core offset: would become +7 MHz"]);
        m
    };
    let mut m = previewed();
    assert!(!stale(&m));
    m.discard();
    assert!(stale(&m));
    // The edits of another GPU do not matter.
    let mut m = previewed();
    m.select(b());
    m.edit(Field::Core, "9");
    m.discard();
    assert!(!stale(&m));
    // Also if the selection changes before nvoc answers.
    m.select(a());
    let preview = start_preview(&mut m);
    m.select(b());
    m.finish(done(&preview.0));
    assert!(entries(&m).len() == 2 && !stale(&m) && m.waiting(at(3)).is_none());
    // Nor does a reading that failed.
    m.select(a());
    let preview = start_preview(&mut m);
    m.record(failed(), poll(4));
    m.finish(done(&preview.0));
    assert!(!stale(&m));
    // It says what would be sent, so it is out of date once that was applied.
    m.record(info(&[&gpu(0, "a"), &gpu(1, "b")]), poll(5));
    start(&mut m, Act::Apply);
    m.finish(applied());
    read(&mut m, &set(&gpu(0, "a"), "gpu_offset_mhz", "7"));
    let marked = |m: &Monitor| entries(m).into_iter().map(|e| e.report.stale).collect::<Vec<_>>();
    assert_eq!(marked(&m), [false, false, true, true, true]);
    let preview = &entries(&m)[2].report.message;
    assert_eq!(preview.title, "Out of date: Preview for 0: A. Nothing was changed.");
    assert_eq!(preview.detail, "Apply would no longer send this.");
    // Until the same is asked for again.
    read(&mut m, &gpu(0, "a"));
    m.edit(Field::Core, "7");
    assert_eq!(marked(&m), [false; 5]);
}

#[test]
fn a_preview_is_out_of_date_when_a_reading_changes_what_would_be_sent() {
    let at = |core: &str| info(&[&set(&gpu(0, "a"), "gpu_offset_mhz", core), &gpu(1, "b")]);
    let previewed = |m: &mut Monitor| {
        m.edit(Field::Core, "7");
        m.edit(Field::Power, "90");
        start_preview(m)
    };
    let mut m = ready(&[&gpu(0, "a"), &gpu(1, "b")]);
    let preview = previewed(&mut m);
    m.finish(done(&preview.0));
    // Another reading alone does not matter, and neither does a failed one.
    m.record(at("9"), poll(3));
    m.record(failed(), poll(4));
    assert!(!stale(&m));
    m.record(at("7"), poll(5));
    assert_eq!(settings(&m).unwrap().core_mhz, None);
    assert!(stale(&m));

    // The same while nvoc still works on it, even if the next reading fails.
    let mut m = ready(&[&gpu(0, "a"), &gpu(1, "b")]);
    let preview = previewed(&mut m);
    m.record(at("7"), poll(3));
    m.record(failed(), poll(4));
    m.finish(done(&preview.0));
    assert!(stale(&m));

    // New limits can make a value invalid, and then nothing would be sent.
    let mut m = ready(&[&gpu(0, "a"), &gpu(1, "b")]);
    let preview = previewed(&mut m);
    m.finish(done(&preview.0));
    let narrow = set(&gpu(0, "a"), "gpu_offset_max_mhz", "5");
    m.record(info(&[&narrow, &gpu(1, "b")]), poll(3));
    assert!(!m.can(Act::Preview) && stale(&m));

    // The result of a write is never out of date.
    let mut m = edited();
    start(&mut m, Act::Apply);
    m.finish(Ending { outcome: Outcome::Unknown("x".into()), warnings: vec![] });
    read(&mut m, &gpu(0, "a"));
    m.record(info(&[&at_values("-120", "2000", "517"), &gpu(1, "b")]), poll(5));
    assert!(!stale(&m) && !m.can(Act::Apply));
}

#[test]
fn a_partial_or_unknown_reset_keeps_other_edits() {
    use crate::nvoc::{Fate, Fated, Sent, Setting};
    let reset = |outcome| {
        let mut m = edited();
        assert!(m.reset_question().unwrap().detail.ends_with(DROPPED));
        start(&mut m, Act::Reset);
        m.finish(Ending { outcome, warnings: vec![] });
        read(&mut m, &gpu(0, "a"));
        settings(&m).unwrap()
    };
    let fate = |setting, fate| Fated { setting, sent: Sent::Offset(0), fate };
    let results = vec![
        fate(Setting::GpuOffset, Fate::Applied { watts: None }),
        fate(Setting::MemOffset, Fate::Failed("no".into())),
    ];
    let left = reset(Outcome::Reported { settings: results, problem: None });
    assert_eq!((left.core_mhz, left.memory_mhz, left.power_percent), (None, Some(2000), Some(90)));
    let left = reset(Outcome::Unknown("x".into()));
    assert_eq!(left.core_mhz, Some(-120));
}

#[test]
fn a_preview_says_what_nvoc_did_not_check() {
    let unlimited = set(&gpu(0, "a"), "gpu_offset_max_mhz", "null");
    let mut m = ready(&[&unlimited]);
    m.edit(Field::Core, "5000");
    let preview = start_preview(&mut m);
    m.finish(done(&preview.0));
    let text =
        "Core offset: +5000 MHz would be sent. nvoc did not check it against the card's limits";
    assert_eq!(lines(&m), [text]);
}

#[test]
fn a_preview_that_did_not_work_says_that_it_was_one() {
    use crate::nvoc::ErrorKind;
    let failed = |outcome| {
        let mut m = edited();
        start_preview(&mut m);
        m.finish(Ending { outcome, warnings: vec![] });
        told(&m).1
    };
    let busy = Outcome::Refused { kind: ErrorKind::Busy, error: "why".into() };
    assert_eq!(failed(busy), "Preview failed: the GPU was busy");
    assert_eq!(failed(Outcome::Rejected(None)), "Preview failed: nvoc did not know the command");
    assert_eq!(failed(Outcome::Unknown("x".into())), "The preview did not work");
    let half = Outcome::Reported { settings: vec![], problem: Some("x".into()) };
    assert_eq!(failed(half), "Preview ended with a problem on 0: A");
}
