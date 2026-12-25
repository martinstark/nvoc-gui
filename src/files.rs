//! Small JSON files in the config directory. What is not understood is never overwritten.

use std::{
    env, fmt, fs,
    fs::{DirBuilder, File, OpenOptions, TryLockError},
    io::{self, Read, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
    thread::sleep,
    time::{Duration, Instant},
};

use rustix::{
    fs::{Mode, OFlags},
    io::Errno,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

/// Room for thousands of profiles.
const MAX_FILE: u64 = 1 << 20;
/// How long to wait for another window that is saving.
pub const WAIT: Duration = Duration::from_millis(if cfg!(test) { 500 } else { 5000 });
pub const TOO_LARGE: &str = "This file is too large";

#[derive(Debug, PartialEq)]
pub enum Error {
    NoHome,
    File { path: PathBuf, why: String },
}

impl Error {
    pub fn at(path: &Path, why: impl ToString) -> Self {
        Self::File { path: path.into(), why: why.to_string() }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoHome => write!(f, "Neither XDG_CONFIG_HOME nor HOME says where to keep files"),
            Self::File { path, why } => write!(f, "{}: {why}", path.display()),
        }
    }
}

/// Where this app keeps its files.
pub fn config() -> Option<PathBuf> {
    // Tests pass their own directory, so none can reach the user's files.
    if cfg!(test) {
        panic!("tests must not use the real files");
    }
    dir(|name| env::var_os(name).map(PathBuf::from))
}

/// Relative paths do not count, as the XDG specification says.
fn dir(var: impl Fn(&str) -> Option<PathBuf>) -> Option<PathBuf> {
    let var = |name| var(name).filter(|p| p.is_absolute());
    let config = var("XDG_CONFIG_HOME").or_else(|| Some(var("HOME")?.join(".config")))?;
    Some(config.join("nvoc-gui"))
}

/// What a file holds.
pub trait Contents: Serialize + DeserializeOwned {
    const SCHEMA: u64;
    /// As in "This is not a usable …".
    const NAME: &str;

    /// Why the contents are no good although they could be read.
    fn check(&self) -> Result<(), String> {
        Ok(())
    }
}

/// Nothing if there is no file.
pub fn read<T: Contents>(path: &Path) -> Result<Option<T>, Error> {
    let fail = |e: io::Error| Error::at(path, e);
    // Saving replaces the file, which would cut a link. Opening a pipe would block.
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let file = match rustix::fs::open(path, flags, Mode::empty()) {
        Ok(file) => File::from(file),
        Err(Errno::NOENT) => return Ok(None),
        Err(Errno::LOOP) => return Err(Error::at(path, "This is a symbolic link, not a file")),
        Err(e) => return Err(fail(e.into())),
    };
    if !file.metadata().map_err(fail)?.is_file() {
        return Err(Error::at(path, "This is not a regular file"));
    }
    let mut json = vec![];
    file.take(MAX_FILE + 1).read_to_end(&mut json).map_err(fail)?;
    if json.len() as u64 > MAX_FILE {
        return Err(Error::at(path, TOO_LARGE));
    }
    parse(&json).map(Some).map_err(|why| Error::at(path, why))
}

fn parse<T: Contents>(json: &[u8]) -> Result<T, String> {
    #[derive(Deserialize)]
    struct Version {
        schema: u64,
    }
    let broken = |e: serde_json::Error| format!("This is not a usable {} ({e})", T::NAME);
    match serde_json::from_slice::<Version>(json).map_err(broken)?.schema {
        schema if schema == T::SCHEMA => {}
        newer if newer > T::SCHEMA => {
            return Err("A newer version of this app wrote this file".into());
        }
        other => return Err(format!("Files with schema {other} are not known")),
    }
    let contents: T = serde_json::from_slice(json).map_err(broken)?;
    contents.check()?;
    Ok(contents)
}

/// Works on what is in the file now, which another window may have changed.
pub fn change<T: Contents, E: From<Error>>(
    path: &Path,
    edit: impl FnOnce(Option<T>) -> Result<T, E>,
) -> Result<(), E> {
    let dir = path.parent().unwrap_or(path);
    let made = DirBuilder::new().recursive(true).mode(0o700).create(dir);
    made.map_err(|e| Error::at(dir, e))?;
    let lock = lock(dir)?;
    let contents = edit(read(path)?)?;
    replace(path, &prepare(path, &contents)?)?;
    // Only makes the new name last through a power failure.
    let _ = lock.sync_all();
    Ok(())
}

/// Held until the returned file is closed.
pub fn lock(dir: &Path) -> Result<File, Error> {
    let file = File::open(dir).map_err(|e| Error::at(dir, e))?;
    let started = Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(TryLockError::WouldBlock) if started.elapsed() < WAIT => {
                sleep(Duration::from_millis(20))
            }
            Err(TryLockError::WouldBlock) => {
                return Err(Error::at(dir, "Another window is still saving"));
            }
            Err(TryLockError::Error(e)) => return Err(Error::at(dir, e)),
        }
    }
}

/// Writes the new contents next to `path`. Only the holder of the lock may do this, so whatever
/// already is there was left behind by a crash.
pub fn prepare(path: &Path, contents: &impl Contents) -> Result<PathBuf, Error> {
    let temp = path.with_extension("json.tmp");
    let fail = |e: io::Error| Error::at(&temp, e);
    let mut json = serde_json::to_vec_pretty(contents).map_err(|e| Error::at(path, e))?;
    json.push(b'\n');
    if json.len() as u64 > MAX_FILE {
        return Err(Error::at(path, TOO_LARGE));
    }
    match fs::remove_file(&temp) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(fail(e)),
        _ => {}
    }
    let file =
        OpenOptions::new().write(true).create_new(true).mode(0o600).open(&temp).map_err(fail)?;
    fill(&temp, file, &json)?;
    Ok(temp)
}

fn fill(temp: &Path, mut file: File, json: &[u8]) -> Result<(), Error> {
    file.write_all(json).and_then(|()| file.sync_all()).map_err(|e| {
        let _ = fs::remove_file(temp);
        Error::at(temp, e)
    })
}

pub fn replace(path: &Path, temp: &Path) -> Result<(), Error> {
    fs::rename(temp, path).map_err(|e| {
        let _ = fs::remove_file(temp);
        Error::at(path, e)
    })
}

#[cfg(test)]
mod tests;
