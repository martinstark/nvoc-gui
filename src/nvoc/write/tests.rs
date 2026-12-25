use std::{fs, process::Command as Process};

use super::*;
use crate::nvoc::{
    Action, Fate, Outcome, Settings, Target,
    fake::{Stage, until},
};

const ARGS: &str = "-d GPU-a --offset=-150 --json";
const DONE: &str = r#"{"dry_run":false,"ok":true,"gpus":[{"index":0,"uuid":"GPU-a","results":[
    {"setting":"gpu_offset","status":"applied","requested_mhz":-150}]}]}"#;

fn change() -> Change {
    let settings = Settings { core_mhz: Some(-150), ..Settings::default() };
    Change { target: Target::new("GPU-a").unwrap(), action: Action::Apply(settings) }
}

fn stage(name: &str) -> Stage {
    let stage = Stage::new(name);
    stage.expect(ARGS);
    stage.answer(DONE, "", 0);
    stage
}

fn applied(ending: &Ending) -> bool {
    matches!(&ending.outcome, Outcome::Reported { settings, .. }
        if settings.iter().all(|s| matches!(s.fate, Fate::Applied { .. })))
}

#[test]
fn the_real_programs_have_absolute_paths() {
    assert_eq!((PKEXEC, NVOC), ("/usr/bin/pkexec", "/usr/bin/nvoc"));
}

#[cfg(debug_assertions)]
#[test]
fn reads_and_writes_use_the_same_nvoc_unless_both_are_named() {
    let chosen = |set: &[(&str, &str)]| {
        let var = |name: &str| set.iter().find(|(n, _)| *n == name).map(|(_, v)| v.into());
        let Programs { pkexec, read, write } = Programs::chosen(var);
        [pkexec, read, write].map(|p| p.into_string().unwrap())
    };
    let (read, write) = (("NVOC_GUI_NVOC", "/r"), ("NVOC_GUI_NVOC_WRITE", "/w"));
    assert_eq!(chosen(&[]), [PKEXEC, NVOC, NVOC]);
    assert_eq!(chosen(&[read]), [PKEXEC, "/r", "/r"]);
    assert_eq!(chosen(&[write]), [PKEXEC, "/w", "/w"]);
    assert_eq!(chosen(&[read, write, ("NVOC_GUI_PKEXEC", "/p")]), ["/p", "/r", "/w"]);
}

#[test]
fn starts_nvoc_through_pkexec() {
    let stage = stage("starts");
    let ending = stage.run(&change());
    assert!(applied(&ending), "{ending:?}");
    let nvoc = stage.dir().join("nvoc").display().to_string();
    assert_eq!(stage.log("pkexec"), [format!("{nvoc} {ARGS}")]);
    assert_eq!(stage.log("nvoc"), [ARGS, "done"]);
}

#[test]
fn the_fake_rejects_other_arguments() {
    let stage = stage("rejects");
    stage.expect("-d GPU-b --offset=-150 --json");
    assert!(matches!(stage.run(&change()).outcome, Outcome::Unknown(_)));
    assert_eq!(stage.log("nvoc"), [ARGS]);
}

#[test]
fn tells_a_closed_prompt_from_a_denied_one() {
    let stage = stage("prompt");
    stage.put("refuse", "126");
    assert_eq!(stage.run(&change()).outcome, Outcome::Dismissed);
    stage.put("refuse", "127");
    assert_eq!(
        stage.run(&change()).outcome,
        Outcome::Denied(Some("Error executing command as another user: Not authorized".into()))
    );
    assert_eq!(stage.log("nvoc"), [""; 0]);
}

#[test]
fn a_missing_pkexec_starts_nothing() {
    let missing = Writer::new("/nonexistent/pkexec", "/nonexistent/nvoc");
    let Outcome::NotStarted(why) = missing.start(&change()).unwrap_err().outcome else { panic!() };
    assert!(why.starts_with("There is no program at /nonexistent/pkexec."), "{why}");
    let not_a_program = Writer::new("/etc/hostname", "/nonexistent/nvoc");
    let ending = not_a_program.start(&change()).unwrap_err();
    assert!(matches!(ending.outcome, Outcome::NotStarted(_)));
}

#[test]
fn much_output_does_not_block() {
    let stage = stage("output");
    stage.answer(DONE, &"warning\n".repeat(50_000), 0);
    let ending = stage.run(&change());
    assert!(applied(&ending));
    assert_eq!(ending.warnings.len(), 5);
}

#[test]
fn a_write_has_a_session_of_its_own() {
    let stage = stage("session");
    stage.put("hold", "");
    let mut write = stage.writer().start(&change()).unwrap();
    let pid = write.child.id();
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
    let session = stat.rsplit(") ").next().unwrap().split(' ').nth(3).unwrap();
    assert_eq!(session, pid.to_string());
    assert!(write.poll().is_none());
    stage.remove("hold");
    assert!(applied(&until(|| write.poll())));
}

#[test]
fn a_write_goes_on_when_it_is_dropped() {
    let stage = stage("dropped");
    stage.put("hold", "");
    drop(stage.writer().start(&change()).unwrap());
    until(|| (stage.log("nvoc") == [ARGS]).then_some(()));
    stage.remove("hold");
    until(|| (stage.log("nvoc") == [ARGS, "done"]).then_some(()));
}

const HELPER_DIR: &str = "NVOC_GUI_TEST_HELPER_WRITE";

/// Not a test: stands in for the app in the test below.
#[test]
fn helper_writes_until_it_is_killed() {
    if let Some(dir) = std::env::var_os(HELPER_DIR).map(std::path::PathBuf::from) {
        let writer = Writer::new(dir.join("pkexec"), dir.join("nvoc"));
        let mut write = writer.start(&change()).unwrap();
        until(|| write.poll());
    }
}

#[test]
fn a_write_outlives_the_app() {
    let stage = stage("outlives");
    stage.put("hold", "");
    // Breaks a pipe to the app, if there is one.
    stage.answer(DONE, &"warning\n".repeat(50_000), 0);
    let mut app = Process::new(std::env::current_exe().unwrap())
        .args(["--exact", "nvoc::write::tests::helper_writes_until_it_is_killed"])
        .env(HELPER_DIR, stage.dir())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    until(|| (stage.log("nvoc") == [ARGS]).then_some(()));
    app.kill().unwrap();
    app.wait().unwrap();
    stage.remove("hold");
    until(|| (stage.log("nvoc") == [ARGS, "done"]).then_some(()));
}
