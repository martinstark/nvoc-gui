use std::{
    env, fs,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
    process::{self, Stdio},
    time::Instant,
};

use super::{fake::until, *};

const FAKES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/");

fn fake(name: &str) -> Client {
    Client::new(format!("{FAKES}nvoc-{name}"), Duration::from_secs(20))
}

fn parse(json: &str) -> Info {
    serde_json::from_str(json).unwrap()
}

/// A path that starts the hanging fake, in a directory of its own for its pid file.
struct Hang(PathBuf);

impl Hang {
    fn new(name: &str) -> Self {
        let dir = env::temp_dir().join(format!("nvoc-gui-{name}-{}", process::id()));
        fs::create_dir_all(&dir).unwrap();
        symlink(format!("{FAKES}nvoc-hang"), dir.join("nvoc")).unwrap();
        Self(dir)
    }

    fn bin(&self) -> PathBuf {
        self.0.join("nvoc")
    }

    fn pid(&self) -> Option<u32> {
        fs::read_to_string(self.0.join("nvoc.pid")).ok()?.trim().parse().ok()
    }
}

impl Drop for Hang {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn parses_every_reading() {
    let info = parse(include_str!("../../tests/fixtures/info-two.json"));
    assert_eq!(info.driver.as_deref(), Some("620.85.02"));
    let gpu = &info.gpus[0];
    assert_eq!(
        *gpu,
        Gpu {
            index: 0,
            name: Some("NVIDIA GeForce RTX 5090".into()),
            uuid: Some("GPU-00000000-0000-0000-0000-000000000000".into()),
            gpu_clock_mhz: Some(2850),
            gpu_clock_lock: Some(ClockLock::Locked { min_mhz: 200, max_mhz: 2860 }),
            gpu_offset_mhz: Some(856),
            gpu_offset_min_mhz: Some(-1000),
            gpu_offset_max_mhz: Some(1000),
            mem_clock_mhz: Some(15501),
            mem_offset_mhz: Some(3000),
            mem_offset_min_mhz: Some(-2000),
            mem_offset_max_mhz: Some(6000),
            temp_c: Some(45),
            power_w: Some(62.),
            power_limit_w: Some(600.),
            power_limit_percent: Some(104.),
            power_min_w: Some(400.),
            power_default_w: Some(575.),
            power_max_w: Some(600.),
            xbar_offset_mhz: Some(100.),
            xbar_offset_min_mhz: Some(-1000),
            xbar_offset_max_mhz: Some(1000),
            sys_offset_mhz: Some(0.),
            sys_offset_min_mhz: Some(-1000),
            sys_offset_max_mhz: Some(1000),
            xbar_msvdd_offset_mv: Some(0.),
            xbar_msvdd_offset_min_mv: Some(-50),
            xbar_msvdd_offset_max_mv: Some(50),
            sys_msvdd_offset_mv: Some(0.),
            sys_msvdd_offset_min_mv: Some(-50),
            sys_msvdd_offset_max_mv: Some(50),
            error: None,
        }
    );
    assert_eq!(info.gpus[1].gpu_clock_lock, Some(ClockLock::Unlocked));
    assert_eq!(info.gpus[1].gpu_offset_mhz, Some(-50));
}

#[test]
fn parses_the_old_format() {
    let info = parse(include_str!("../../tests/fixtures/info-0.4.0.json"));
    let gpu = &info.gpus[0];
    assert_eq!((gpu.gpu_clock_mhz, gpu.temp_c, gpu.power_w), (Some(1080), Some(44), Some(34.)));
    assert_eq!(gpu.gpu_clock_lock, None);
}

#[test]
fn parses_null_fields() {
    let info = parse(include_str!("../../tests/fixtures/info-null.json"));
    let gpu = &info.gpus[0];
    assert_eq!((gpu.gpu_clock_mhz, gpu.mem_clock_mhz, gpu.temp_c), (None, None, None));
    assert_eq!((gpu.power_w, gpu.power_limit_w, gpu.gpu_offset_mhz), (None, None, None));
    assert_eq!((&gpu.gpu_clock_lock, &gpu.error), (&None, &None));
}

#[test]
fn ignores_unknown_fields_and_lock_states() {
    let info = parse(include_str!("../../tests/fixtures/info-mixed.json"));
    assert_eq!(info.gpus[1].power_w, Some(34.5));
    assert_eq!(info.gpus[1].gpu_clock_lock, Some(ClockLock::Unknown));
}

#[test]
fn keeps_per_gpu_errors_despite_exit_code() {
    let info = fake("unsupported").info().unwrap();
    assert_eq!(info.gpus[0].error.as_deref(), Some("not supported by this gpu"));
    assert_eq!(info.gpus[1].gpu_clock_mhz, Some(210));
}

#[test]
fn tells_errors_apart() {
    let missing = Client::new("/nonexistent/nvoc", TIMEOUT);
    assert!(
        matches!(missing.info(), Err(Error::Missing(p)) if p == Path::new("/nonexistent/nvoc"))
    );
    let not_executable = Client::new(format!("{FAKES}info-two.json"), TIMEOUT);
    assert!(matches!(not_executable.info(), Err(Error::Io(_))));
    assert!(matches!(fake("garbage").info(), Err(Error::Parse(_))));
    let Err(Error::Failed(text)) = fake("no-driver").info() else { panic!() };
    assert_eq!(text, "driver not loaded, install nvidia-open and nvidia-utils");
    let Err(Error::Failed(text)) = Client::new("/usr/bin/false", TIMEOUT).info() else { panic!() };
    assert_eq!(text, "exit status: 1");
}

#[test]
fn no_gpu_is_not_an_error() {
    assert_eq!(fake("no-gpu").info().unwrap().gpus, []);
}

#[test]
fn capabilities_of_new_and_old() {
    let features = fake("two").capabilities().unwrap().features;
    assert!(features.contains(&"apply.json".to_owned()));
    assert!(matches!(fake("old").capabilities(), Err(Error::Usage(_))));
    assert!(matches!(fake("garbage").capabilities(), Err(Error::Parse(_))));
    let missing = Client::new("/nonexistent/nvoc", TIMEOUT);
    assert!(matches!(missing.capabilities(), Err(Error::Missing(_))));
}

#[test]
fn full_pipes_do_not_block() {
    assert_eq!(fake("noisy").info().unwrap().gpus, []);
}

#[test]
fn kills_and_reaps_after_the_timeout() {
    let hang = Hang::new("timeout");
    let client = Client::new(hang.bin(), Duration::from_secs(1));
    let started = Instant::now();
    assert!(matches!(client.info(), Err(Error::TimedOut(_))));
    assert!(started.elapsed() < Duration::from_secs(10));
    // A zombie would still be listed.
    let pid = hang.pid().unwrap();
    assert!(!Path::new(&format!("/proc/{pid}")).exists());
}

const HELPER_BIN: &str = "NVOC_GUI_TEST_HELPER_BIN";

/// Not a test: stands in for the app in the test below.
#[test]
fn helper_reads_from_a_hanging_nvoc() {
    if let Some(bin) = env::var_os(HELPER_BIN) {
        let _ = Client::new(bin, Duration::from_secs(50)).info();
    }
}

#[test]
fn a_hanging_nvoc_dies_with_the_app() {
    let hang = Hang::new("orphan");
    let mut app = Command::new(env::current_exe().unwrap())
        .args(["--exact", "nvoc::tests::helper_reads_from_a_hanging_nvoc"])
        .env(HELPER_BIN, hang.bin())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let pid = until(|| hang.pid());
    app.kill().unwrap();
    app.wait().unwrap();
    let state = || fs::read_to_string(format!("/proc/{pid}/stat")).ok();
    until(|| state().is_none_or(|s| s.contains(") Z ")).then_some(()));
}
