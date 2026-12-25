use std::process;

use super::*;

#[test]
fn a_write_error_leaves_no_temporary_file() {
    let temp = env::temp_dir().join(format!("nvoc-gui-files-{}.json.tmp", process::id()));
    let read_only = || File::open(&temp).unwrap();
    let full = || File::options().write(true).open("/dev/full").unwrap();
    for (file, expected) in [
        (&read_only as &dyn Fn() -> File, "Bad file descriptor"),
        (&full, "No space left on device"),
    ] {
        fs::write(&temp, "").unwrap();
        let error = fill(&temp, file(), b"{}").unwrap_err().to_string();
        assert!(error.starts_with(temp.to_str().unwrap()) && error.contains(expected), "{error}");
        assert!(!temp.exists());
    }
}

#[test]
fn the_directory_follows_the_environment() {
    let find = |config: Option<&str>, home: Option<&str>| {
        dir(|name| match name {
            "XDG_CONFIG_HOME" => config.map(PathBuf::from),
            "HOME" => home.map(PathBuf::from),
            _ => None,
        })
    };
    let at = |path: &str| Some(PathBuf::from(path));
    assert_eq!(find(Some("/x"), Some("/h")), at("/x/nvoc-gui"));
    for config in [None, Some(""), Some("relative")] {
        assert_eq!(find(config, Some("/h")), at("/h/.config/nvoc-gui"));
    }
    assert_eq!(find(None, None), None);
}

#[test]
#[should_panic(expected = "tests must not use the real files")]
fn tests_cannot_reach_the_real_files() {
    config();
}
