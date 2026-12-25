//! A pretend pkexec and nvoc for writes. Nothing here reaches a GPU or asks for a password.

use std::{
    env, fs,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
    process,
    thread::sleep,
    time::{Duration, Instant},
};

use super::{Change, Ending, Writer};

const FAKES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/");

pub struct Stage(PathBuf);

impl Stage {
    /// `name` must be unique among the tests.
    pub fn new(name: &str) -> Self {
        let dir = env::temp_dir().join(format!("nvoc-gui-write-{name}-{}", process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        symlink(format!("{FAKES}pkexec"), dir.join("pkexec")).unwrap();
        symlink(format!("{FAKES}nvoc-write"), dir.join("nvoc")).unwrap();
        let stage = Self(dir);
        stage.expect("nothing");
        stage.answer("", "", 0);
        stage
    }

    pub fn dir(&self) -> &Path {
        &self.0
    }

    pub fn put(&self, file: &str, text: &str) {
        fs::write(self.0.join(file), text).unwrap();
    }

    pub fn remove(&self, file: &str) {
        fs::remove_file(self.0.join(file)).unwrap();
    }

    /// The only arguments the pretend nvoc accepts.
    pub fn expect(&self, args: &str) {
        self.put("expect", args);
    }

    pub fn answer(&self, stdout: &str, stderr: &str, code: i32) {
        self.put("stdout", stdout);
        self.put("stderr", stderr);
        self.put("code", &code.to_string());
    }

    pub fn log(&self, program: &str) -> Vec<String> {
        let text = fs::read_to_string(self.0.join(format!("{program}.log"))).unwrap_or_default();
        text.lines().map(str::to_owned).collect()
    }

    pub fn writer(&self) -> Writer {
        Writer::new(self.0.join("pkexec"), self.0.join("nvoc"))
    }

    pub fn run(&self, change: &Change) -> Ending {
        match self.writer().start(change) {
            Err(ending) => ending,
            Ok(mut write) => until(|| write.poll()),
        }
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub fn until<T>(mut f: impl FnMut() -> Option<T>) -> T {
    let started = Instant::now();
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(started.elapsed() < Duration::from_secs(20), "timed out");
        sleep(Duration::from_millis(10));
    }
}
