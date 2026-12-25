use std::{
    env,
    fs::{self, File, Permissions},
    os::unix::fs::{MetadataExt, PermissionsExt, symlink},
    process, thread,
    thread::sleep,
};

use super::*;
use crate::files::{TOO_LARGE, WAIT, lock, prepare, replace};

/// A config directory of its own, which does not exist yet.
struct Dir(PathBuf);

impl Dir {
    /// `name` must be unique among the tests.
    fn new(name: &str) -> Self {
        let dir = env::temp_dir().join(format!("nvoc-gui-profiles-{name}-{}", process::id()));
        let _ = fs::remove_dir_all(&dir);
        Self(dir)
    }

    fn store(&self) -> Store {
        Store::new(Some(self.0.join("nvoc-gui/profiles")))
    }

    fn path(&self, file: &str) -> PathBuf {
        self.0.join("nvoc-gui/profiles").join(file)
    }

    /// Puts `text` where the profiles of GPU-a belong.
    fn put(&self, text: &str) -> PathBuf {
        let path = self.path("GPU-a.json");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        path
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::set_permissions(self.path(""), Permissions::from_mode(0o700));
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn gpu(letter: &str) -> Target {
    Target::new(&format!("GPU-{letter}")).unwrap()
}

fn name(text: &str) -> Name {
    Name::new(text).unwrap()
}

fn profile(text: &str, core: i64) -> Profile {
    let settings = Values { core_offset_mhz: Some(core), ..Values::default() };
    Profile { name: name(text), settings }
}

fn names(store: &Store) -> Vec<String> {
    store.list(&gpu("a")).unwrap().iter().map(|p| p.name.to_string()).collect()
}

fn why(result: Result<impl fmt::Debug, Error>, at: &Path) -> String {
    match result.unwrap_err() {
        Error::File(files::Error::File { path, why }) if path == at => why,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_missing_directory_means_no_profiles_and_stays_missing() {
    let dir = Dir::new("missing");
    assert_eq!(dir.store().list(&gpu("a")), Ok(vec![]));
    assert!(!dir.0.exists());
}

#[test]
fn saves_only_for_the_user() {
    let dir = Dir::new("modes");
    dir.store().change(&gpu("a"), &Edit::Save(profile("Quiet", -50))).unwrap();
    let mode = |path: PathBuf| fs::metadata(path).unwrap().mode() & 0o777;
    assert_eq!(mode(dir.0.join("nvoc-gui")), 0o700);
    assert_eq!(mode(dir.path("")), 0o700);
    assert_eq!(mode(dir.path("GPU-a.json")), 0o600);
    assert_eq!(fs::read_dir(dir.path("")).unwrap().count(), 1);
}

#[test]
fn a_profile_holds_only_what_was_saved() {
    let dir = Dir::new("format");
    let clock_lock = Some(Clocks { min_mhz: 200, max_mhz: 2860 });
    let settings = Values { power_limit_percent: Some(90), clock_lock, ..Values::default() };
    let full = Profile { name: name("Quiet"), settings };
    dir.store().change(&gpu("a"), &Edit::Save(full.clone())).unwrap();
    let json: serde_json::Value =
        serde_json::from_slice(&fs::read(dir.path("GPU-a.json")).unwrap()).unwrap();
    let expected = r#"{"schema":1,"profiles":[{"name":"Quiet","settings":
        {"power_limit_percent":90,"clock_lock":{"min_mhz":200,"max_mhz":2860}}}]}"#;
    assert_eq!(json, serde_json::from_str::<serde_json::Value>(expected).unwrap());
    assert_eq!(dir.store().list(&gpu("a")), Ok(vec![full]));
}

#[test]
fn a_profile_can_hold_experimental_offsets() {
    let dir = Dir::new("experimental");
    let settings = Values {
        xbar_offset_mhz: Some(100),
        xbar_voltage_mv: Some(-10),
        sys_offset_mhz: Some(-20),
        sys_voltage_mv: Some(0),
        ..Values::default()
    };
    let both = Profile { name: name("Both"), settings };
    dir.store().change(&gpu("a"), &Edit::Save(profile("Quiet", -50))).unwrap();
    dir.store().change(&gpu("a"), &Edit::Save(both.clone())).unwrap();
    let json: serde_json::Value =
        serde_json::from_slice(&fs::read(dir.path("GPU-a.json")).unwrap()).unwrap();
    let expected = r#"{"schema":1,"profiles":[
        {"name":"Quiet","settings":{"core_offset_mhz":-50}},
        {"name":"Both","settings":{"xbar_offset_mhz":100,"xbar_voltage_mv":-10,"sys_offset_mhz":-20,"sys_voltage_mv":0}}]}"#;
    assert_eq!(json, serde_json::from_str::<serde_json::Value>(expected).unwrap());
    assert_eq!(dir.store().list(&gpu("a")), Ok(vec![profile("Quiet", -50), both]));
}

#[test]
fn every_change_keeps_the_other_profiles() {
    let dir = Dir::new("keeps");
    let (store, a) = (dir.store(), gpu("a"));
    for (text, core) in [("One", 1), ("Two", 2), ("Three", 3)] {
        store.change(&a, &Edit::Save(profile(text, core))).unwrap();
    }
    store.change(&a, &Edit::Replace(profile("Two", 20))).unwrap();
    store.change(&a, &Edit::Rename(name("One"), name("First"))).unwrap();
    let expected = [profile("First", 1), profile("Two", 20), profile("Three", 3)];
    assert_eq!(store.list(&a).unwrap(), expected);
    store.change(&a, &Edit::Delete(name("Two"))).unwrap();
    assert_eq!(names(&store), ["First", "Three"]);
}

#[test]
fn a_name_belongs_to_one_profile() {
    let dir = Dir::new("taken");
    let (store, a) = (dir.store(), gpu("a"));
    store.change(&a, &Edit::Save(profile("One", 1))).unwrap();
    store.change(&a, &Edit::Save(profile("Two", 2))).unwrap();
    assert_eq!(store.change(&a, &Edit::Save(profile(" One ", 9))), Err(Error::Taken));
    assert_eq!(store.change(&a, &Edit::Rename(name("Two"), name("One"))), Err(Error::Taken));
    assert_eq!(store.change(&a, &Edit::Rename(name("Two"), name("Two"))), Ok(()));
    assert_eq!(store.change(&a, &Edit::Rename(name("No"), name("Yes"))), Err(Error::Missing));
    assert_eq!(store.change(&a, &Edit::Delete(name("No"))), Err(Error::Missing));
    assert_eq!(store.list(&a).unwrap(), [profile("One", 1), profile("Two", 2)]);
    // Another GPU has names of its own.
    store.change(&gpu("b"), &Edit::Save(profile("One", 5))).unwrap();
    assert_eq!(store.list(&gpu("b")).unwrap(), [profile("One", 5)]);
    assert_eq!(names(&store), ["One", "Two"]);
}

#[test]
fn two_windows_do_not_undo_each_others_work() {
    let dir = Dir::new("windows");
    let save = |window: &str| {
        let store = dir.store();
        for i in 0..25 {
            store.change(&gpu("a"), &Edit::Save(profile(&format!("{window} {i}"), i))).unwrap();
        }
    };
    thread::scope(|s| {
        s.spawn(|| save("left"));
        s.spawn(|| save("right"));
    });
    assert_eq!(names(&dir.store()).len(), 50);
}

#[test]
fn waits_for_another_window_but_not_forever() {
    let dir = Dir::new("lock");
    let store = dir.store();
    let save = |text| store.change(&gpu("a"), &Edit::Save(profile(text, 1)));
    save("One").unwrap();
    let held = lock(&dir.path("")).unwrap();
    assert_eq!(why(save("Two"), &dir.path("")), "Another window is still saving");
    assert_eq!(names(&store), ["One"]);
    thread::scope(|s| {
        s.spawn(|| {
            sleep(WAIT / 5);
            drop(held);
        });
        save("Two").unwrap();
    });
    assert_eq!(names(&store), ["One", "Two"]);
}

#[test]
fn a_crash_before_the_rename_loses_nothing() {
    let dir = Dir::new("crash");
    let (store, a) = (dir.store(), gpu("a"));
    store.change(&a, &Edit::Save(profile("One", 1))).unwrap();
    let path = dir.path("GPU-a.json");
    let temp = prepare(&path, &Shelf::new(vec![profile("Lost", 2)])).unwrap();
    assert!(temp.exists() && temp != path);
    assert_eq!(names(&store), ["One"]);
    // Half a file is no problem either, and nor is a link that was put there.
    fs::write(&temp, "{\"sch").unwrap();
    store.change(&a, &Edit::Save(profile("Two", 2))).unwrap();
    let elsewhere = dir.path("elsewhere");
    fs::write(&elsewhere, "mine").unwrap();
    symlink(&elsewhere, &temp).unwrap();
    store.change(&a, &Edit::Save(profile("Three", 3))).unwrap();
    assert_eq!(names(&store), ["One", "Two", "Three"]);
    assert_eq!(fs::read_to_string(elsewhere).unwrap(), "mine");
    assert!(!temp.exists());
}

#[test]
fn unusable_files_are_never_overwritten() {
    let dir = Dir::new("unusable");
    let one = |settings: &str| {
        format!(r#"{{"schema":1,"profiles":[{{"name":"A","settings":{settings}}}]}}"#)
    };
    let named =
        |name: &str| format!(r#"{{"schema":1,"profiles":[{{"name":{name},"settings":{{}}}}]}}"#);
    let twice =
        r#"{"schema":1,"profiles":[{"name":"A","settings":{}},{"name":" A","settings":{}}]}"#;
    let deep = "[".repeat(100_000);
    let files = [
        ("", "not a usable list"),
        ("\0\0\0\0", "not a usable list"),
        ("[]", "not a usable list"),
        (deep.as_str(), "not a usable list"),
        (r#"{"schema":1,"profiles":[]"#, "not a usable list"),
        (r#"{"profiles":[]}"#, "missing field `schema`"),
        (r#"{"schema":2,"profiles":{"new":"shape"}}"#, "A newer version"),
        (r#"{"schema":0,"profiles":[]}"#, "schema 0"),
        (r#"{"schema":"1","profiles":[]}"#, "not a usable list"),
        (r#"{"schema":1,"profiles":[],"extra":1}"#, "unknown field `extra`"),
        (r#"{"schema":1,"schema":1,"profiles":[]}"#, "duplicate field `schema`"),
        (twice, "Two profiles have the name “A”"),
        (&one(r#"{"fan_percent":40}"#), "unknown field `fan_percent`"),
        (&one(r#"{"core_offset_mhz":"150"}"#), "expected i64"),
        (&one(r#"{"core_offset_mhz":150.5}"#), "expected i64"),
        (&one(r#"{"core_offset_mhz":true}"#), "expected i64"),
        (&one(r#"{"core_offset_mhz":[1]}"#), "expected i64"),
        (&one(r#"{"power_limit_percent":1e3}"#), "expected i64"),
        (&one(r#"{"power_limit_percent":99999999999999999999}"#), "expected i64"),
        (&one(r#"{"core_offset_mhz":1,"core_offset_mhz":2}"#), "duplicate field"),
        (&one(r#"{"clock_lock":{"min_mhz":200}}"#), "missing field `max_mhz`"),
        (&one(r#"{"clock_lock":{"min_mhz":200,"max_mhz":300,"x":1}}"#), "unknown field `x`"),
        (&named("\"\""), "Enter a name"),
        (&named(r#""a\nb""#), "cannot be shown"),
        (&named("7"), "expected a string"),
    ];
    for (text, expected) in files {
        let path = dir.put(text);
        let edits = [
            Edit::Save(profile("New", 1)),
            Edit::Replace(profile("A", 1)),
            Edit::Rename(name("A"), name("B")),
            Edit::Delete(name("A")),
        ];
        let short = text.chars().take(90).collect::<String>();
        let said = why(dir.store().list(&gpu("a")), &path);
        assert!(said.contains(expected), "{short}: {said}");
        for edit in edits {
            assert_eq!(why(dir.store().change(&gpu("a"), &edit), &path), said, "{short}");
        }
        assert_eq!(fs::read(&path).unwrap(), text.as_bytes(), "{short}");
        assert_eq!(fs::read_dir(dir.path("")).unwrap().count(), 1, "{short}");
    }
}

#[test]
fn numbers_of_any_size_are_kept_as_they_are() {
    let dir = Dir::new("numbers");
    dir.put(
        r#"{"schema":1,"profiles":[{"name":"A","settings":
        {"core_offset_mhz":-9223372036854775808,"power_limit_percent":-5,"memory_offset_mhz":null}}]}"#,
    );
    dir.store().change(&gpu("a"), &Edit::Save(profile("B", 1))).unwrap();
    let values = dir.store().list(&gpu("a")).unwrap()[0].settings;
    let expected = Values {
        core_offset_mhz: Some(i64::MIN),
        power_limit_percent: Some(-5),
        ..Values::default()
    };
    assert_eq!(values, expected);
}

#[test]
fn only_regular_files_are_used() {
    let dir = Dir::new("special");
    let path = dir.put("");
    let save = || dir.store().change(&gpu("a"), &Edit::Save(profile("A", 1)));

    let real = dir.path("real.json");
    fs::write(&real, r#"{"schema":1,"profiles":[]}"#).unwrap();
    for to in [real.as_path(), Path::new("/nowhere"), Path::new("/dev/zero")] {
        fs::remove_file(&path).unwrap();
        symlink(to, &path).unwrap();
        assert!(why(dir.store().list(&gpu("a")), &path).contains("symbolic link"));
        assert!(why(save(), &path).contains("symbolic link"));
        assert_eq!(fs::read_link(&path).unwrap(), to);
    }
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    assert_eq!(why(save(), &path), "This is not a regular file");
    fs::remove_dir(&path).unwrap();
    // Nobody writes to this pipe, so waiting for it would never end.
    let made = process::Command::new("mkfifo").arg(&path).status().unwrap();
    assert!(made.success());
    assert_eq!(why(save(), &path), "This is not a regular file");
}

#[test]
fn a_huge_file_is_neither_read_nor_written() {
    let dir = Dir::new("huge");
    let path = dir.put("");
    File::options().write(true).open(&path).unwrap().set_len(1 << 40).unwrap();
    assert_eq!(why(dir.store().list(&gpu("a")), &path), TOO_LARGE);

    let many = (0..20_000).map(|i| profile(&format!("Profile {i}"), i)).collect();
    assert_eq!(why(prepare(&path, &Shelf::new(many)).map_err(Error::from), &path), TOO_LARGE);
}

#[test]
fn a_directory_without_permission_keeps_its_profiles() {
    let dir = Dir::new("permission");
    let (store, a) = (dir.store(), gpu("a"));
    store.change(&a, &Edit::Save(profile("One", 1))).unwrap();
    let mode = |mode| fs::set_permissions(dir.path(""), Permissions::from_mode(mode)).unwrap();
    mode(0o500);
    let said = why(store.change(&a, &Edit::Delete(name("One"))), &dir.path("GPU-a.json.tmp"));
    assert!(said.contains("Permission denied"), "{said}");
    assert_eq!(names(&store), ["One"]);
    mode(0);
    assert!(why(store.list(&a), &dir.path("GPU-a.json")).contains("Permission denied"));
    assert!(why(store.change(&a, &Edit::Delete(name("One"))), &dir.path("")).contains("denied"));
    mode(0o700);
    assert_eq!(names(&store), ["One"]);
}

#[test]
fn a_file_in_place_of_the_directory_is_an_error() {
    let dir = Dir::new("no-directory");
    fs::create_dir_all(&dir.0).unwrap();
    fs::write(dir.0.join("nvoc-gui"), "mine").unwrap();
    let store = dir.store();
    assert!(store.list(&gpu("a")).is_err());
    assert!(store.change(&gpu("a"), &Edit::Save(profile("One", 1))).is_err());
    assert_eq!(fs::read_to_string(dir.0.join("nvoc-gui")).unwrap(), "mine");
}

#[test]
fn a_failed_rename_leaves_the_old_file_alone() {
    let dir = Dir::new("rename");
    let path = dir.put("");
    fs::remove_file(&path).unwrap();
    let temp = prepare(&path, &Shelf::new(vec![profile("One", 1)])).unwrap();
    fs::create_dir(&path).unwrap();
    assert!(replace(&path, &temp).is_err());
    assert!(path.is_dir() && !temp.exists());
}

#[test]
fn names_can_be_anything_that_shows() {
    let dir = Dir::new("names");
    let store = dir.store();
    let odd = [
        "My quiet profile",
        "../../etc/passwd",
        "GPU-b.json",
        "--power=600",
        r#""quoted" 'twice' \n"#,
        "$(reboot); `reboot`",
        "🔥 max 👩‍👩‍👧‍👦",
        "静音モード",
        "{\"schema\":2}",
        "%s%n",
    ];
    for (i, text) in (0..).zip(odd) {
        store.change(&gpu("a"), &Edit::Save(profile(text, i))).unwrap();
    }
    assert_eq!(names(&store), odd);
    // None of them went anywhere else.
    assert_eq!(fs::read_dir(dir.path("")).unwrap().count(), 1);
    assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 1);
}

#[test]
fn names_that_do_not_show_are_refused() {
    assert_eq!(name("  Quiet \n").to_string(), "Quiet");
    for text in ["", "   ", "\n\t", "\u{200B}", "\u{FEFF}\u{200D}"] {
        assert_eq!(Name::new(text), Err("Enter a name"), "{text:?}");
    }
    for text in ["a\nb", "a\tb", "a\0b", "a\u{1b}[31m", "a\u{202E}b", "a\u{2028}b", "a\u{2066}b"] {
        assert!(Name::new(text).unwrap_err().contains("cannot be shown"), "{text:?}");
    }
    assert!(Name::new(&"ü".repeat(MAX_NAME)).is_ok());
    assert!(Name::new(&"ü".repeat(MAX_NAME + 1)).unwrap_err().contains("too long"));
    assert!(Name::new("").is_err() && MAX_NAME == 64);
}

#[test]
fn without_a_directory_there_are_no_profiles() {
    assert_eq!(Store::within(None).list(&gpu("a")), Err(Error::File(files::Error::NoHome)));
    let store = Store::within(Some(Path::new("/x/nvoc-gui")));
    let path = Path::new("/x/nvoc-gui/profiles/GPU-a.json");
    assert_eq!(store.file(&gpu("a")).unwrap(), path);
}
