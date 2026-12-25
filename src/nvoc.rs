mod change;
#[cfg(test)]
pub mod fake;
mod process;
mod write;

use std::{
    ffi::{OsStr, OsString},
    fmt, io,
    path::PathBuf,
    process::{Command, Output},
    time::Duration,
};

use serde::{
    Deserialize,
    de::{DeserializeOwned, IgnoredAny},
};

pub use change::{
    Action, Change, Ending, ErrorKind, Fate, Fated, Outcome, Preview, Sent, Setting, Settings,
    Target,
};
use process::Runner;
pub use write::{Programs, Writer};

/// Long enough for a sleeping GPU to wake up.
pub const TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Info {
    pub driver: Option<String>,
    pub gpus: Vec<Gpu>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Gpu {
    pub index: u32,
    pub name: Option<String>,
    /// Missing when nvoc could not read this GPU.
    pub uuid: Option<String>,
    pub gpu_clock_mhz: Option<u32>,
    pub gpu_clock_lock: Option<ClockLock>,
    pub gpu_offset_mhz: Option<i32>,
    pub gpu_offset_min_mhz: Option<i32>,
    pub gpu_offset_max_mhz: Option<i32>,
    pub mem_clock_mhz: Option<u32>,
    pub mem_offset_mhz: Option<i32>,
    pub mem_offset_min_mhz: Option<i32>,
    pub mem_offset_max_mhz: Option<i32>,
    pub temp_c: Option<u32>,
    pub power_w: Option<f64>,
    pub power_limit_w: Option<f64>,
    pub power_limit_percent: Option<f64>,
    pub power_min_w: Option<f64>,
    pub power_default_w: Option<f64>,
    pub power_max_w: Option<f64>,
    /// nvoc computes this and the next readings from kHz and µV, so they can be fractional.
    pub xbar_offset_mhz: Option<f64>,
    pub xbar_offset_min_mhz: Option<i32>,
    pub xbar_offset_max_mhz: Option<i32>,
    pub sys_offset_mhz: Option<f64>,
    pub sys_offset_min_mhz: Option<i32>,
    pub sys_offset_max_mhz: Option<i32>,
    pub xbar_msvdd_offset_mv: Option<f64>,
    pub xbar_msvdd_offset_min_mv: Option<i32>,
    pub xbar_msvdd_offset_max_mv: Option<i32>,
    pub sys_msvdd_offset_mv: Option<f64>,
    pub sys_msvdd_offset_min_mv: Option<i32>,
    pub sys_msvdd_offset_max_mv: Option<i32>,
    /// Set instead of the readings when nvoc could not read this GPU.
    pub error: Option<String>,
}

/// What nvoc last applied, not a reading.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ClockLock {
    Locked {
        min_mhz: u32,
        max_mhz: u32,
    },
    Unlocked,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Capabilities {
    pub features: Vec<String>,
}

impl Capabilities {
    pub fn has(&self, feature: &str) -> bool {
        self.features.iter().any(|f| f == feature)
    }
}

#[derive(Debug)]
pub enum Error {
    Missing(PathBuf),
    Io(io::Error),
    TimedOut(Duration),
    Stuck,
    /// nvoc does not know the arguments.
    Usage(String),
    /// Holds what nvoc said, or else its exit status.
    Failed(String),
    Parse(serde_json::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Missing(bin) => write!(f, "There is no program at {}.", bin.display()),
            Self::Io(e) => write!(f, "{e}"),
            Self::TimedOut(t) => write!(f, "It was stopped after {} s.", t.as_secs_f32()),
            Self::Stuck => write!(f, "It cannot be stopped either. The driver may be hanging."),
            Self::Usage(text) | Self::Failed(text) => write!(f, "{text}"),
            Self::Parse(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for Error {}

#[derive(Debug, Clone)]
pub struct Client {
    bin: OsString,
    timeout: Duration,
    runner: Runner,
}

impl Client {
    pub fn new(bin: impl Into<OsString>, timeout: Duration) -> Self {
        Self { bin: bin.into(), timeout, runner: Runner::default() }
    }

    /// Blocks until nvoc exits or times out, like every call here.
    pub fn info(&self) -> Result<Info, Error> {
        match self.read(&["info", "-d", "all", "--json"]) {
            // `info` fails without a GPU, and only its text tells why. `list` prints an empty list.
            Err(Error::Failed(_)) if self.no_gpus() => Ok(Info { driver: None, gpus: vec![] }),
            result => result,
        }
    }

    fn no_gpus(&self) -> bool {
        self.read::<Vec<IgnoredAny>>(&["list", "--json"]).is_ok_and(|gpus| gpus.is_empty())
    }

    /// `Error::Usage` means an nvoc from before this command.
    pub fn capabilities(&self) -> Result<Capabilities, Error> {
        self.read(&["capabilities", "--json"])
    }

    /// What a change would do. Changes nothing.
    pub fn preview(&self, Preview(change): &Preview) -> Result<Ending, Error> {
        Ok(Ending::of(change, true, &self.run(&change.args(true))?))
    }

    fn run(&self, args: &[impl AsRef<OsStr>]) -> Result<Output, Error> {
        self.runner.run(Command::new(&self.bin).args(args), self.timeout).map_err(|e| match e {
            process::Error::Io(e) if e.kind() == io::ErrorKind::NotFound => {
                Error::Missing(self.bin.clone().into())
            }
            process::Error::Io(e) => Error::Io(e),
            process::Error::TimedOut => Error::TimedOut(self.timeout),
            process::Error::Stuck => Error::Stuck,
        })
    }

    fn read<T: DeserializeOwned>(&self, args: &[&str]) -> Result<T, Error> {
        let out = self.run(args)?;
        // One unreadable GPU makes nvoc exit non-zero, but stdout still covers all of them.
        serde_json::from_slice(&out.stdout).map_err(|e| match out.status.code() {
            Some(0) => Error::Parse(e),
            Some(2) => Error::Usage(said(&out.stderr).unwrap_or_default()),
            _ => Error::Failed(said(&out.stderr).unwrap_or_else(|| out.status.to_string())),
        })
    }
}

/// The first line of an error, without nvoc's `error[...]: ` prefix.
fn said(stderr: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(stderr);
    let line = text.lines().map(str::trim).find(|l| !l.is_empty())?;
    let line = match line.split_once(": ") {
        Some((prefix, rest)) if prefix.starts_with("error") => rest,
        _ => line,
    };
    Some(line.chars().take(300).collect())
}

#[cfg(test)]
mod tests;
