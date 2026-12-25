use std::{mem::take, path::Path};

use super::{
    edit::{gpu, ready},
    *,
};
use crate::{
    files::Error as FileError,
    nvoc::{Ending, Outcome},
    settings::{Edit, Trouble, UiScale},
};

fn denied() -> FileError {
    FileError::at(Path::new("/c/settings.json.tmp"), "Permission denied (os error 13)")
}

fn largest() -> Edit {
    Edit { scale: UiScale::all().last(), ..Edit::default() }
}

/// Everything but the messages.
fn rest(m: &mut Monitor) -> String {
    let log = take(&mut m.log);
    let rest = format!("{m:?}");
    m.log = log;
    rest
}

#[test]
fn says_what_is_wrong_and_what_happens_without_a_gpu() {
    let mut m = Monitor::default();
    m.settings_unsaved(largest(), &denied());
    let report = newest(&m);
    assert_eq!(report.message.title, "The UI scale was not saved");
    let expected = "/c/settings.json.tmp: Permission denied (os error 13). \
                    It stays at 200% only until this window is closed.";
    assert_eq!(report.message.detail, expected);
    assert_eq!(report.message.severity, Severity::Warning);
    assert!(m.news().unwrap().text.contains("Permission denied"));

    m.settings_unsaved(Edit { experimental: Some(true), ..Edit::default() }, &denied());
    let Message { title, detail, .. } = newest(&m).message;
    assert_eq!(title, "The setting for Experimental OC was not saved");
    assert!(detail.ends_with(". It stays on only until this window is closed."), "{detail}");
    m.settings_unsaved(Edit { experimental: Some(false), ..largest() }, &denied());
    let Message { title, detail, .. } = newest(&m).message;
    assert_eq!(title, "The settings were not saved");
    let expected = "The UI scale stays at 200% and Experimental OC stays off only until";
    assert!(detail.contains(expected), "{detail}");

    m.settings_unread(&Trouble::File(FileError::at(Path::new("/c/settings.json"), "Broken")));
    let detail = newest(&m).message.detail;
    assert!(detail.starts_with("/c/settings.json: Broken. The file is left as it is"), "{detail}");
    assert!(detail.contains("100%") && detail.contains("not saved"), "{detail}");
    assert!(detail.contains("Experimental OC is off"), "{detail}");

    m.settings_unread(&Trouble::Scale { path: "/c/settings.json".into(), percent: 125 });
    let detail = newest(&m).message.detail;
    assert!(detail.contains("/c/settings.json: 125% is not one of the steps"), "{detail}");
    assert!(detail.ends_with("The UI scale is 100%."), "{detail}");
    assert!(!m.ready() && entries(&m).len() == 5);
}

#[test]
fn a_message_about_the_settings_changes_nothing_else() {
    let mut m = ready(&[&gpu(0, "a"), &gpu(1, "b")]);
    m.select(b());
    m.edit(Field::Core, "-120");
    m.edit(Field::MinClock, "oops");
    m.edit(Field::MinClock, "300");
    m.edit(Field::MaxClock, "400");
    let target = m.target().unwrap();
    // Without a write and during one.
    for running in [false, true] {
        assert!(!running || m.begin(Act::Apply, &target, at(2)).is_some());
        let (before, change) = (rest(&mut m), m.summary());
        m.settings_unsaved(largest(), &denied());
        assert_eq!((rest(&mut m), m.summary()), (before, change));
    }
    // The write goes on, and its result comes on top.
    assert!(!status(&m, 3).is_empty());
    m.finish(Ending { outcome: Outcome::Dismissed, warnings: vec![] });
    m.record(info(&[&gpu(0, "a"), &gpu(1, "b")]), poll(4));
    let titles: Vec<_> = entries(&m).into_iter().map(|e| e.report.message.title).collect();
    assert_eq!(titles[1..], ["The UI scale was not saved"; 2]);
    assert!(titles[0].starts_with("Apply cancelled"), "{titles:?}");
}

#[test]
fn a_message_about_the_settings_is_no_message_of_a_gpu() {
    let mut m = ready(&[&gpu(0, "a")]);
    m.settings_unsaved(largest(), &denied());
    let before = entries(&m);
    // An outage and what follows from it stay separate.
    m.record(failed(), poll(3));
    m.record(info(&[&gpu(0, "a")]), poll(4));
    assert_eq!(entries(&m).len(), 2);
    assert_eq!(entries(&m)[1], before[0]);
    m.clear_messages();
    assert!(entries(&m).is_empty());
}
