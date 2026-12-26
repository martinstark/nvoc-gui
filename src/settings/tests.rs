use std::{
    env,
    fs::{self, Permissions},
    os::unix::fs::{MetadataExt, PermissionsExt, symlink},
    process,
};

use super::*;

/// A config directory of its own, which does not exist yet.
struct Dir(PathBuf);

impl Dir {
    /// `name` must be unique among the tests.
    fn new(name: &str) -> Self {
        let dir = env::temp_dir().join(format!("nvoc-gui-settings-{name}-{}", process::id()));
        let _ = fs::remove_dir_all(&dir);
        Self(dir)
    }

    fn store(&self) -> Store {
        Store::within(Some(&self.0))
    }

    fn path(&self) -> PathBuf {
        self.0.join("settings.json")
    }

    fn put(&self, text: &str) {
        fs::create_dir_all(&self.0).unwrap();
        fs::write(self.path(), text).unwrap();
    }

    fn files(&self) -> usize {
        fs::read_dir(&self.0).unwrap().count()
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::set_permissions(&self.0, Permissions::from_mode(0o700));
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn percent(percent: i64) -> UiScale {
    UiScale::new(percent).unwrap()
}

fn scale(p: i64) -> Edit {
    Edit { scale: Some(percent(p)), ..Edit::default() }
}

fn switch(on: bool) -> Edit {
    Edit { experimental: Some(on), ..Edit::default() }
}

/// What is loaded without trouble.
fn loaded(p: i64, experimental: bool) -> (Settings, Option<Trouble>) {
    (Settings { scale: percent(p), experimental }, None)
}

fn why(error: Error, at: &Path) -> String {
    match error {
        Error::File { path, why } if path == at => why,
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_steps_go_from_100_to_200_by_10() {
    let names: Vec<_> = UiScale::all().map(|s| s.to_string()).collect();
    let expected =
        ["100%", "110%", "120%", "130%", "140%", "150%", "160%", "170%", "180%", "190%", "200%"];
    assert_eq!(names, expected);
    assert_eq!(UiScale::default(), percent(100));
    assert_eq!([100, 150, 200].map(|p| percent(p).factor()), [1., 1.5, 2.]);
    for wrong in [i64::MIN, -100, 0, 1, 90, 99, 101, 105, 199, 201, 210, 1000, i64::MAX] {
        assert_eq!(UiScale::new(wrong), None, "{wrong}");
    }
    let steps = |up| UiScale::all().map(move |s| s.step(up));
    assert!(steps(true).eq(UiScale::all().skip(1).map(Some).chain([None])));
    assert!(steps(false).eq([None].into_iter().chain(UiScale::all().map(Some)).take(11)));
}

#[test]
fn a_missing_file_means_100_and_stays_missing() {
    let dir = Dir::new("missing");
    assert_eq!(dir.store().load(), loaded(100, false));
    assert!(!dir.0.exists());
    dir.put(r#"{"schema":1}"#);
    assert_eq!(dir.store().load(), loaded(100, false));
}

#[test]
fn every_step_can_be_saved_only_for_the_user() {
    let dir = Dir::new("steps");
    for scale in UiScale::all() {
        dir.store().save(Edit { scale: Some(scale), ..Edit::default() }).unwrap();
        assert_eq!(dir.store().load(), (Settings { scale, experimental: false }, None));
    }
    let json: serde_json::Value = serde_json::from_slice(&fs::read(dir.path()).unwrap()).unwrap();
    assert_eq!(json, serde_json::json!({"schema": 1, "ui_scale_percent": 200}));
    let mode = |path: &Path| fs::metadata(path).unwrap().mode() & 0o777;
    assert_eq!((mode(&dir.0), mode(&dir.path())), (0o700, 0o600));
    assert_eq!(dir.files(), 1);
}

#[test]
fn the_last_window_to_save_wins() {
    let dir = Dir::new("windows");
    let (left, right) = (dir.store(), dir.store());
    left.save(scale(150)).unwrap();
    right.save(scale(120)).unwrap();
    assert_eq!(left.load(), loaded(120, false));
    left.save(scale(150)).unwrap();
    assert_eq!(right.load(), loaded(150, false));
}

#[test]
fn a_file_that_is_not_understood_is_never_overwritten() {
    let dir = Dir::new("broken");
    let files = [
        ("", "not a usable settings file"),
        ("150", "not a usable settings file"),
        (r#"{"schema":1,"ui_scale_percent":150"#, "not a usable settings file"),
        (r#"{"ui_scale_percent":150}"#, "missing field `schema`"),
        (r#"{"schema":2,"ui_scale_percent":150}"#, "A newer version"),
        (r#"{"schema":2,"look":{"size":"big"}}"#, "A newer version"),
        (r#"{"schema":0,"ui_scale_percent":150}"#, "schema 0"),
        (r#"{"schema":1,"ui_scale_percent":150,"theme":"x"}"#, "unknown field `theme`"),
        (r#"{"schema":1,"ui_scale_percent":"150"}"#, "expected i64"),
        (r#"{"schema":1,"ui_scale_percent":150.5}"#, "expected i64"),
        (r#"{"schema":1,"ui_scale_percent":1e300}"#, "expected i64"),
        (r#"{"schema":1,"ui_scale_percent":150,"ui_scale_percent":160}"#, "duplicate field"),
        (r#"{"schema":1,"experimental_oc":true,"theme":"x"}"#, "unknown field `theme`"),
        (r#"{"schema":2,"experimental_oc":true}"#, "A newer version"),
        (r#"{"schema":1,"experimental_oc":"true"}"#, "expected a boolean"),
        (r#"{"schema":1,"experimental_oc":1}"#, "expected a boolean"),
    ];
    for (text, expected) in files {
        dir.put(text);
        let (now, Some(Trouble::File(error))) = dir.store().load() else { panic!("{text}") };
        assert_eq!(now, Settings::default(), "{text}");
        let said = why(error, &dir.path());
        assert!(said.contains(expected), "{text}: {said}");
        assert_eq!(why(dir.store().save(scale(130)).unwrap_err(), &dir.path()), said, "{text}");
        assert_eq!(fs::read_to_string(dir.path()).unwrap(), text);
        assert_eq!(dir.files(), 1, "{text}");
    }
}

#[test]
fn a_step_that_is_not_offered_is_not_used_but_can_be_replaced() {
    let dir = Dir::new("wrong-step");
    for wrong in [-150, 0, 90, 125, 210, 1500, i64::MAX] {
        dir.put(&format!(r#"{{"schema":1,"ui_scale_percent":{wrong}}}"#));
        let trouble = Trouble::Scale { path: dir.path(), percent: wrong };
        assert_eq!(dir.store().load(), (Settings::default(), Some(trouble)));
    }
    dir.store().save(scale(130)).unwrap();
    assert_eq!(dir.store().load(), loaded(130, false));
}

#[test]
fn experimental_is_off_until_it_is_switched_on() {
    let dir = Dir::new("experimental");
    let json =
        || -> serde_json::Value { serde_json::from_slice(&fs::read(dir.path()).unwrap()).unwrap() };
    // As every version wrote it so far.
    dir.put(r#"{"schema":1,"ui_scale_percent":150}"#);
    assert_eq!(dir.store().load(), loaded(150, false));
    // Which an older version still reads.
    dir.store().save(scale(160)).unwrap();
    assert_eq!(json(), serde_json::json!({"schema": 1, "ui_scale_percent": 160}));
    dir.store().save(switch(true)).unwrap();
    let both = serde_json::json!({"schema": 1, "ui_scale_percent": 160, "experimental_oc": true});
    assert_eq!((json(), dir.store().load()), (both, loaded(160, true)));
    dir.store().save(switch(false)).unwrap();
    let scale = serde_json::json!({"schema": 1, "ui_scale_percent": 160});
    assert_eq!((json(), dir.store().load()), (scale, loaded(160, false)));
    dir.put(r#"{"schema":1,"experimental_oc":null}"#);
    assert_eq!(dir.store().load(), loaded(100, false));
}

#[test]
fn saving_one_setting_leaves_the_other_alone() {
    let dir = Dir::new("both");
    let (left, right) = (dir.store(), dir.store());
    left.save(switch(true)).unwrap();
    right.save(scale(150)).unwrap();
    assert_eq!(left.load(), loaded(150, true));
    left.save(switch(false)).unwrap();
    assert_eq!(right.load(), loaded(150, false));
    // A wrong scale does not switch anything, and stays until there is a new one.
    dir.put(r#"{"schema":1,"ui_scale_percent":125,"experimental_oc":true}"#);
    let wrong = || Some(Trouble::Scale { path: dir.path(), percent: 125 });
    assert_eq!(left.load(), (Settings { experimental: true, ..Settings::default() }, wrong()));
    left.save(switch(false)).unwrap();
    assert_eq!(left.load(), (Settings::default(), wrong()));
    left.save(scale(110)).unwrap();
    assert_eq!(left.load(), loaded(110, false));
}

#[test]
fn a_link_is_neither_followed_nor_replaced() {
    let dir = Dir::new("link");
    dir.put("");
    let real = dir.0.join("real.json");
    fs::rename(dir.path(), &real).unwrap();
    symlink(&real, dir.path()).unwrap();
    assert!(matches!(dir.store().load().1, Some(Trouble::File(_))));
    let said = why(dir.store().save(scale(130)).unwrap_err(), &dir.path());
    assert!(said.contains("symbolic link"), "{said}");
    assert_eq!(fs::read_link(dir.path()).unwrap(), real);
}

#[test]
fn a_directory_without_permission_keeps_its_settings() {
    let dir = Dir::new("read-only");
    dir.store().save(scale(120)).unwrap();
    fs::set_permissions(&dir.0, Permissions::from_mode(0o500)).unwrap();
    let said = why(dir.store().save(scale(130)).unwrap_err(), &dir.0.join("settings.json.tmp"));
    assert!(said.contains("Permission denied"), "{said}");
    assert_eq!(dir.store().load(), loaded(120, false));
}

#[test]
fn without_a_directory_nothing_is_saved() {
    let store = Store::within(None);
    assert_eq!(store.load(), loaded(100, false));
    assert_eq!(store.save(scale(130)), Err(Error::NoHome));
}
