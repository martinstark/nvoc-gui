use std::{os::unix::process::ExitStatusExt, process::ExitStatus, time::Duration};

use super::*;
use crate::nvoc::Client;

const UUID: &str = "GPU-00000000-0000-0000-0000-000000000000";
const ALL: Settings = Settings {
    clocks_mhz: Some((200, 2860)),
    core_mhz: Some(-150),
    memory_mhz: Some(-20),
    power_percent: Some(90),
};

fn change(action: Action) -> Change {
    Change { target: Target::new(UUID).unwrap(), action }
}

fn apply(settings: Settings) -> Change {
    change(Action::Apply(settings))
}

/// `code` is an exit code, or a signal if it is negative.
fn ending(change: &Change, stdout: &str, stderr: &str, code: i32) -> Ending {
    judge(change, false, stdout, stderr, code)
}

fn judge(change: &Change, dry_run: bool, stdout: &str, stderr: &str, code: i32) -> Ending {
    let status = ExitStatus::from_raw(if code < 0 { -code } else { code << 8 });
    Ending::of(change, dry_run, &Output { status, stdout: stdout.into(), stderr: stderr.into() })
}

fn document(ok: bool, gpus: &str) -> String {
    format!(r#"{{"dry_run":false,"ok":{ok},"gpus":[{gpus}]}}"#)
}

fn gpu(uuid: &str, results: &str) -> String {
    format!(r#"{{"index":0,"uuid":"{uuid}","results":[{results}]}}"#)
}

fn core(mhz: i32) -> Change {
    apply(Settings { core_mhz: Some(mhz), ..Settings::default() })
}

const CORE: &str = r#"{"setting":"gpu_offset","status":"applied","requested_mhz":200}"#;

fn fates(outcome: Outcome) -> Vec<Fate> {
    let Outcome::Reported { settings, .. } = outcome else { panic!("{outcome:?}") };
    settings.into_iter().map(|s| s.fate).collect()
}

fn why(outcome: Outcome) -> String {
    let Outcome::Unknown(why) = outcome else { panic!("{outcome:?}") };
    why
}

#[test]
fn builds_exact_arguments() {
    let line = |c: Change, dry_run| c.args(dry_run).join(" ").replace(UUID, "UUID");
    assert_eq!(
        line(apply(ALL), false),
        "-d UUID --clocks=200,2860 --offset=-150 --memory-offset=-20 --power=90 --json"
    );
    assert_eq!(
        line(apply(ALL), true),
        "-d UUID --clocks=200,2860 --offset=-150 --memory-offset=-20 --power=90 --dry-run --json"
    );
    assert_eq!(line(core(0), false), "-d UUID --offset=0 --json");
    let memory = Settings { memory_mhz: Some(6000), ..Settings::default() };
    assert_eq!(line(apply(memory), false), "-d UUID --memory-offset=6000 --json");
    assert_eq!(line(change(Action::Reset), false), "reset -d UUID --json");
    assert_eq!(line(change(Action::Reset), true), "reset -d UUID --dry-run --json");
}

/// Reads and previews only.
#[test]
#[ignore = "needs a GPU, and an nvoc with JSON results in NVOC_GUI_TEST_NVOC"]
fn a_real_nvoc_takes_the_arguments() {
    let client =
        Client::new(std::env::var_os("NVOC_GUI_TEST_NVOC").unwrap(), Duration::from_secs(10));
    let info = client.info().unwrap();
    let target = Target::new(info.gpus[0].uuid.as_deref().unwrap()).unwrap();
    for action in [Action::Apply(ALL), Action::Reset] {
        let change = Change { target: target.clone(), action };
        let Ending { outcome, warnings } = client.preview(&Preview(change.clone())).unwrap();
        assert_eq!(warnings, [""; 0]);
        let Outcome::Reported { settings, problem: None } = outcome else { panic!("{outcome:?}") };
        assert_eq!(settings.len(), change.sent().len());
        // `sent` was compared with what nvoc understood.
        assert!(settings.iter().all(|s| matches!(s.fate, Fate::Preview { .. })), "{settings:?}");
    }
}

#[test]
fn only_a_full_uuid_is_a_target() {
    let bad = [
        "",
        "all",
        "0",
        "0,1",
        "GPU-",
        "GPU-a,GPU-b",
        "GPU-a,all",
        "gpu-a",
        "n:5090",
        "r:.*",
        "GPU-a b",
        "-d",
        "GPU-*",
    ];
    for bad in bad {
        assert_eq!(Target::new(bad), None, "{bad}");
    }
    assert_eq!(Target::new(UUID).unwrap().uuid(), UUID);
}

#[test]
fn reports_each_setting_that_was_sent() {
    let results = r#"
        {"setting":"gpu_clocks","status":"applied","requested_min_mhz":200,"requested_max_mhz":2860},
        {"setting":"gpu_offset","status":"failed","requested_mhz":-150,"error":"no"},
        {"setting":"mem_offset","status":"skipped","requested_mhz":-20},
        {"setting":"power_limit","status":"skipped","requested_percent":90,"new":[1]}"#;
    let end = ending(&apply(ALL), &document(false, &gpu(UUID, results)), "", 1);
    assert_eq!(end.warnings, [""; 0]);
    let Outcome::Reported { settings, problem } = end.outcome else { panic!() };
    assert_eq!(problem, None);
    let settings: Vec<_> = settings.into_iter().map(|s| (s.setting, s.sent, s.fate)).collect();
    let expected = [
        (Setting::GpuClocks, Sent::Clocks(200, 2860), Fate::Applied { watts: None }),
        (Setting::GpuOffset, Sent::Offset(-150), Fate::Failed("no".into())),
        (Setting::MemOffset, Sent::Offset(-20), Fate::Skipped),
        (Setting::PowerLimit, Sent::Percent(90), Fate::Skipped),
    ];
    assert_eq!(settings, expected);
}

/// Which one goes first depends on the offset that was set before.
#[test]
fn settings_keep_the_order_of_nvoc() {
    let told = |change: &Change, results: &[&str]| {
        let doc = document(false, &gpu(UUID, &results.join(",")));
        let Outcome::Reported { settings, .. } = ending(change, &doc, "", 1).outcome else {
            panic!()
        };
        settings.into_iter().map(|s| (s.setting, s.fate)).collect::<Vec<_>>()
    };
    let core = r#"{"setting":"gpu_offset","status":"failed","requested_mhz":-150,"error":"no"}"#;
    let clocks = r#"{"setting":"gpu_clocks","status":"skipped","requested_min_mhz":200,"requested_max_mhz":2860}"#;
    let power = r#"{"setting":"power_limit","status":"skipped","requested_percent":90}"#;
    let failed = (Setting::GpuOffset, Fate::Failed("no".into()));
    let skipped = |setting| (setting, Fate::Skipped);
    let left_out = (Setting::MemOffset, Fate::Unreported);
    let [clock, watts] = [Setting::GpuClocks, Setting::PowerLimit].map(skipped);
    let all = apply(ALL);
    let new = [&failed, &clock, &watts, &left_out].map(Clone::clone);
    assert_eq!(told(&all, &[core, clocks, power]), new);
    assert_eq!(told(&all, &[clocks, core, power]), [clock, failed, watts, left_out]);

    // What nvoc says about something else does not count.
    let fans = r#"{"setting":"fans","status":"applied"}"#;
    let order = |results: &[&str]| -> Vec<_> {
        told(&change(Action::Reset), results).into_iter().map(|(setting, _)| setting).collect()
    };
    let rest = [Setting::MemClocks, Setting::MemOffset, Setting::PowerLimit];
    let new = [&[Setting::GpuOffset, Setting::GpuClocks], &rest[..]].concat();
    let old = [&[Setting::GpuClocks, Setting::GpuOffset], &rest[..]].concat();
    assert_eq!(order(&[core, fans, clocks]), new);
    assert_eq!(order(&[fans, clocks, core]), old);
}

#[test]
fn reports_the_watts_after_clamping() {
    let power = apply(Settings { power_percent: Some(105), ..Settings::default() });
    let result =
        r#"{"setting":"power_limit","status":"applied","requested_percent":105,"actual_w":600}"#;
    let end = ending(&power, &document(true, &gpu(UUID, result)), "", 0);
    assert_eq!(fates(end.outcome), [Fate::Applied { watts: Some(600.) }]);
}

#[test]
fn a_reset_covers_five_settings() {
    let results = r#"{"setting":"gpu_clocks","status":"applied"},{"setting":"mem_clocks","status":"failed","error":"x"},
        {"setting":"gpu_offset","status":"applied","requested_mhz":0},{"setting":"mem_offset","status":"applied","requested_mhz":0},
        {"setting":"power_limit","status":"applied","requested_percent":100,"actual_w":575}"#;
    let end = ending(&change(Action::Reset), &document(false, &gpu(UUID, results)), "", 1);
    let applied = |watts| Fate::Applied { watts };
    let expected = [
        applied(None),
        Fate::Failed("x".into()),
        applied(None),
        applied(None),
        applied(Some(575.)),
    ];
    assert_eq!(fates(end.outcome), expected);
}

#[test]
fn tells_refusals_apart() {
    for (name, kind) in [
        ("busy", ErrorKind::Busy),
        ("permission", ErrorKind::Permission),
        ("driver", ErrorKind::Driver),
        ("device", ErrorKind::Device),
        ("unsupported", ErrorKind::Unsupported),
        ("lock", ErrorKind::Lock),
        ("other", ErrorKind::Other),
        ("from the future", ErrorKind::Other),
    ] {
        let error = format!(r#""error":"why","error_kind":"{name}""#);
        let whole = format!(r#"{{"dry_run":false,"ok":false,"gpus":[],{error}}}"#);
        let one =
            document(false, &format!(r#"{{"index":0,"uuid":"{UUID}","results":[],{error}}}"#));
        for doc in [whole, one] {
            let refused = Outcome::Refused { kind, error: "why".into() };
            assert_eq!(ending(&core(200), &doc, "", 1).outcome, refused, "{doc}");
        }
    }
}

#[test]
fn pkexec_answers_only_without_a_document() {
    let core = core(200);
    assert_eq!(ending(&core, "", "", 126).outcome, Outcome::Dismissed);
    assert_eq!(ending(&core, "", "", 127).outcome, Outcome::Denied(None));
    let said = "Error executing command as another user: Not authorized\n\nThis incident …";
    let denied =
        Outcome::Denied(Some("Error executing command as another user: Not authorized".into()));
    assert_eq!(ending(&core, "\n", said, 127).outcome, denied);
    // Then nvoc did run.
    let done = document(true, &gpu(UUID, CORE));
    for code in [126, 127] {
        for stdout in ["x", &done] {
            why(ending(&core, stdout, "", code).outcome);
        }
        // A preview does not use pkexec.
        why(judge(&core, true, "", "", code).outcome);
    }
}

#[test]
fn without_a_whole_document_the_result_is_unknown() {
    let core = core(200);
    let done = document(true, &gpu(UUID, CORE));
    for stdout in ["", "hello", &done[..done.len() - 1], &format!("{done}{done}"), "{}", "[]"] {
        for code in [0, 1, 2, -9] {
            if stdout.is_empty() && code == 2 {
                continue;
            }
            let end = ending(&core, stdout, "", code);
            assert!(matches!(end.outcome, Outcome::Unknown(_)), "{stdout} {code}: {end:?}");
        }
    }
    let said = why(ending(&core, "", "error: bad\nmore", 1).outcome);
    assert_eq!(said, "It ended with exit code 1, with no result: bad");
    let killed = why(ending(&core, "{", "", -9).outcome);
    assert_eq!(killed, "It was stopped by signal 9, with a result that cannot be understood");
}

#[test]
fn a_document_that_the_exit_code_contradicts_is_not_believed() {
    let core = core(200);
    let (good, bad) = (document(true, &gpu(UUID, CORE)), document(false, &gpu(UUID, CORE)));
    for (doc, code) in [(&good, 1), (&good, 2), (&good, -9), (&good, -11), (&bad, 0), (&bad, 101)] {
        why(ending(&core, doc, "", code).outcome);
    }
    assert_eq!(fates(ending(&core, &good, "", 0).outcome), [Fate::Applied { watts: None }]);
}

#[test]
fn a_preview_is_never_taken_for_a_write_or_the_other_way() {
    let core = core(200);
    let write = document(true, &gpu(UUID, CORE));
    let preview =
        write.replace(r#""dry_run":false"#, r#""dry_run":true"#).replace("applied", "preview");
    why(ending(&core, &preview, "", 0).outcome);
    why(judge(&core, true, &write, "", 0).outcome);
    assert_eq!(fates(judge(&core, true, &preview, "", 0).outcome), [Fate::Preview { watts: None }]);
    // Also if only the status is wrong.
    let mixed = write.replace("applied", "preview");
    assert_eq!(fates(ending(&core, &mixed, "", 0).outcome), [Fate::Unreported]);
    let mixed = preview.replace("preview", "applied");
    assert_eq!(fates(judge(&core, true, &mixed, "", 0).outcome), [Fate::Unreported]);
}

#[test]
fn another_gpu_never_counts() {
    let core = core(200);
    let other = gpu("GPU-other", CORE);
    why(ending(&core, &document(true, &other), "", 0).outcome);
    // Twice the same one says nothing either.
    let twice = format!("{0},{0}", gpu(UUID, CORE));
    why(ending(&core, &document(true, &twice), "", 0).outcome);
    let failed = CORE.replace("applied", "skipped");
    let both = format!("{other},{}", gpu(UUID, &failed));
    let end = ending(&core, &document(true, &both), "", 0).outcome;
    let Outcome::Reported { settings, problem: Some(problem) } = end else { panic!("{end:?}") };
    assert!(settings[0].fate == Fate::Skipped && problem.contains("another GPU"));
    // An entry without a UUID is the one that was asked for, but only if it is alone.
    let unnamed = gpu(UUID, CORE).replace(&format!("\"{UUID}\""), "null");
    let alone = ending(&core, &document(true, &unnamed), "", 0).outcome;
    assert_eq!(fates(alone), [Fate::Applied { watts: None }]);
    let two = format!("{unnamed},{unnamed}");
    why(ending(&core, &document(true, &two), "", 0).outcome);
}

#[test]
fn a_setting_counts_only_if_reported_once_with_the_value_that_was_sent() {
    let entry = |s: &str| {
        let end = ending(&core(200), &document(true, &gpu(UUID, s)), "", 0);
        fates(end.outcome).remove(0)
    };
    assert_eq!(entry(CORE), Fate::Applied { watts: None });
    let wrong = [
        CORE.replace("200", "-200"),
        CORE.replace("gpu_offset", "mem_offset"),
        CORE.replace("gpu_offset", "fans"),
        CORE.replace("applied", "queued"),
        format!("{CORE},{CORE}"),
    ];
    for wrong in wrong {
        assert_eq!(entry(&wrong), Fate::Unreported, "{wrong}");
    }
}

#[test]
fn a_failure_without_a_reason_is_a_problem() {
    let end = ending(&core(200), &document(false, &gpu(UUID, CORE)), "", 1).outcome;
    let Outcome::Reported { settings, problem } = end else { panic!() };
    assert_eq!(settings[0].fate, Fate::Applied { watts: None });
    assert_eq!(problem.unwrap(), "nvoc reported a failure without a reason");
    for ok in [true, false] {
        let nothing = document(ok, &gpu(UUID, ""));
        why(ending(&core(200), &nothing, "", i32::from(!ok)).outcome);
        why(ending(&core(200), &document(ok, ""), "", i32::from(!ok)).outcome);
    }
}

#[test]
fn warnings_do_not_change_the_result() {
    let doc = document(true, &gpu(UUID, CORE));
    let end = ending(&core(200), &doc, "warning[clock record]: full\n\n", 0);
    assert_eq!(end.warnings, ["warning[clock record]: full"]);
    assert_eq!(fates(end.outcome), [Fate::Applied { watts: None }]);
}

#[test]
fn arguments_nvoc_does_not_know_change_nothing() {
    let said = "error: unexpected argument '--memory-offset' found\n\nUsage: nvoc";
    for dry_run in [false, true] {
        let told = Outcome::Rejected(Some("unexpected argument '--memory-offset' found".into()));
        assert_eq!(judge(&core(200), dry_run, "\n", said, 2).outcome, told);
        assert_eq!(judge(&core(200), dry_run, "", "", 2).outcome, Outcome::Rejected(None));
    }
    // With any output it got further than its argument parser.
    why(ending(&core(200), "x", said, 2).outcome);
}
