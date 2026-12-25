use std::{
    ffi::{OsStr, OsString},
    fs::File,
    io::{self, Read, Seek},
    os::unix::process::CommandExt,
    process::{Child, Command, Output, Stdio},
};

use rustix::{
    fs::{MemfdFlags, memfd_create},
    process::setsid,
};

use super::change::{Change, Ending};

const PKEXEC: &str = "/usr/bin/pkexec";
const NVOC: &str = "/usr/bin/nvoc";
/// Far more than nvoc prints.
const MAX_OUTPUT: u64 = 1 << 20;

/// What the app starts.
#[derive(Debug, PartialEq)]
pub struct Programs {
    pub pkexec: OsString,
    /// For reads and previews.
    pub read: OsString,
    /// For writes.
    pub write: OsString,
}

impl Programs {
    /// Always the installed ones, except in debug builds, which take others from the environment
    /// for testing.
    pub fn find() -> Self {
        // Tests pass their fakes along, so none can reach a real GPU.
        #[cfg(test)]
        panic!("tests must not use the real programs");
        #[cfg(all(debug_assertions, not(test)))]
        return Self::chosen(|name| std::env::var_os(name));
        #[cfg(not(any(debug_assertions, test)))]
        Self { pkexec: PKEXEC.into(), read: NVOC.into(), write: NVOC.into() }
    }

    /// One nvoc alone stands in for both, so that a write never goes to another one than the
    /// readings come from.
    #[cfg(debug_assertions)]
    fn chosen(var: impl Fn(&str) -> Option<OsString>) -> Self {
        let (read, write) = (var("NVOC_GUI_NVOC"), var("NVOC_GUI_NVOC_WRITE"));
        let or = |a: &Option<OsString>, b: &Option<OsString>| {
            a.clone().or_else(|| b.clone()).unwrap_or_else(|| NVOC.into())
        };
        Self {
            pkexec: var("NVOC_GUI_PKEXEC").unwrap_or_else(|| PKEXEC.into()),
            read: or(&read, &write),
            write: or(&write, &read),
        }
    }
}

/// Runs nvoc as root. Nothing here can stop it, so a write is never cut off halfway.
#[derive(Debug, Clone)]
pub struct Writer {
    pkexec: OsString,
    nvoc: OsString,
}

impl Writer {
    pub fn new(pkexec: impl Into<OsString>, nvoc: impl Into<OsString>) -> Self {
        Self { pkexec: pkexec.into(), nvoc: nvoc.into() }
    }

    fn command(&self, change: &Change) -> Command {
        let mut cmd = Command::new(&self.pkexec);
        cmd.arg(&self.nvoc).args(change.args(false));
        cmd
    }

    /// Call this on a thread that lives as long as the app: pkexec gives up the password prompt
    /// when the thread that started it ends.
    pub fn start(&self, change: &Change) -> Result<Write, Ending> {
        self.spawn(change).map_err(|e| {
            let pkexec = OsStr::new(&self.pkexec).display();
            Ending::not_started(match e.kind() {
                io::ErrorKind::NotFound => format!(
                    "There is no program at {pkexec}. It comes with polkit, which is needed to \
                     change settings"
                ),
                _ => format!("{pkexec}: {e}"),
            })
        })
    }

    fn spawn(&self, change: &Change) -> io::Result<Write> {
        // In memory instead of pipes, which would break when the app ends before nvoc.
        let file = || Ok::<_, io::Error>(File::from(memfd_create("nvoc", MemfdFlags::CLOEXEC)?));
        let (stdout, stderr) = (file()?, file()?);
        let mut cmd = self.command(change);
        cmd.stdin(Stdio::null()).stdout(stdout.try_clone()?).stderr(stderr.try_clone()?);
        // SAFETY: only makes a system call, which is allowed between fork and exec.
        unsafe {
            // Out of reach of Ctrl+C in the terminal that started the app. It also keeps pkexec
            // from asking for the password there, where nobody may look.
            cmd.pre_exec(|| Ok(setsid().map(drop)?))
        };
        Ok(Write { change: change.clone(), child: cmd.spawn()?, stdout, stderr })
    }
}

/// A write that was started. It goes on when this is dropped.
#[derive(Debug)]
pub struct Write {
    change: Change,
    child: Child,
    stdout: File,
    stderr: File,
}

impl Write {
    /// The result, once there is one. Never blocks.
    pub fn poll(&mut self) -> Option<Ending> {
        let status = match self.child.try_wait() {
            Ok(status) => status?,
            Err(e) => return Some(Ending::lost(e)),
        };
        let out = Output {
            status,
            stdout: contents(&mut self.stdout),
            stderr: contents(&mut self.stderr),
        };
        Some(Ending::of(&self.change, false, &out))
    }
}

fn contents(file: &mut File) -> Vec<u8> {
    let mut buf = vec![];
    // What cannot be read is missing from the document, which makes the result unknown.
    let _ = file.rewind().and_then(|()| file.take(MAX_OUTPUT).read_to_end(&mut buf));
    buf
}

#[cfg(test)]
mod tests;
