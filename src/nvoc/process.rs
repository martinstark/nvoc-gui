use std::{
    io::{self, Read},
    os::unix::process::CommandExt,
    process::{Child, Command, ExitStatus, Output, Stdio},
    sync::{
        Arc, Mutex, PoisonError,
        mpsc::{Receiver, channel},
    },
    thread,
    time::{Duration, Instant},
};

use rustix::process::{Signal, getpid, getppid, set_parent_process_death_signal};

/// Far more than nvoc prints. Keeps a babbling program from filling the memory.
const MAX_OUTPUT: u64 = 1 << 20;
/// How long a killed process gets to go away.
const GRACE: Duration = Duration::from_millis(500);

#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    TimedOut,
    /// An earlier process was killed but is still there, usually held up in the driver.
    Stuck,
}

/// Runs one command at a time.
#[derive(Debug, Clone)]
pub struct Runner {
    stuck: Arc<Mutex<Option<Child>>>,
    /// Replaced in tests, since nothing there survives a real one.
    kill: fn(&mut Child) -> io::Result<()>,
}

impl Default for Runner {
    fn default() -> Self {
        Self { stuck: Arc::default(), kill: Child::kill }
    }
}

impl Runner {
    /// Blocks until the command exits, or kills it after `timeout`. The kernel kills it if this
    /// process ends first, however that happens.
    pub fn run(&self, cmd: &mut Command, timeout: Duration) -> Result<Output, Error> {
        let mut stuck = self.stuck.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(child) = stuck.as_mut()
            && matches!(child.try_wait(), Ok(None))
        {
            return Err(Error::Stuck);
        }
        *stuck = None;

        let parent = getpid();
        // SAFETY: only makes system calls, which is allowed between fork and exec.
        unsafe {
            cmd.pre_exec(move || {
                set_parent_process_death_signal(Some(Signal::KILL))?;
                // The parent may have died before the line above.
                (getppid() == Some(parent)).then_some(()).ok_or(io::ErrorKind::BrokenPipe.into())
            })
        };
        let mut child = cmd
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(Error::Io)?;
        let deadline = Instant::now() + timeout;
        let stdout = child.stdout.take().map(drain);
        let stderr = child.stderr.take().map(drain);
        let output = (|| {
            Some(Output {
                stdout: receive(stdout, deadline)?,
                stderr: receive(stderr, deadline)?,
                status: wait(&mut child, deadline)?,
            })
        })();
        output.ok_or_else(|| {
            let _ = (self.kill)(&mut child);
            if wait(&mut child, Instant::now() + GRACE).is_none() {
                *stuck = Some(child);
            }
            Error::TimedOut
        })
    }
}

/// Reads on its own thread, so a full pipe never blocks the child.
fn drain(pipe: impl Read + Send + 'static) -> Receiver<Vec<u8>> {
    let (tx, rx) = channel();
    thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = pipe.take(MAX_OUTPUT).read_to_end(&mut buf);
        let _ = tx.send(buf);
    });
    rx
}

fn receive(rx: Option<Receiver<Vec<u8>>>, deadline: Instant) -> Option<Vec<u8>> {
    rx?.recv_timeout(deadline.saturating_duration_since(Instant::now())).ok()
}

fn wait(child: &mut Child, deadline: Instant) -> Option<ExitStatus> {
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status),
            _ if Instant::now() >= deadline => return None,
            _ => thread::sleep(Duration::from_millis(5)),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn starts_nothing_while_a_killed_process_is_still_there() {
        let runner = Runner { kill: |_| Ok(()), ..Runner::default() };
        let marker = std::env::temp_dir().join(format!("nvoc-gui-stuck-{}", std::process::id()));
        let touch = || runner.run(Command::new("touch").arg(&marker), Duration::from_secs(10));

        let hang = runner.run(Command::new("sleep").arg("60"), Duration::from_millis(100));
        assert!(matches!(hang, Err(Error::TimedOut)));
        assert!(matches!(touch(), Err(Error::Stuck)));
        assert!(!marker.exists());

        let mut stuck = runner.stuck.lock().unwrap();
        let child = stuck.as_mut().unwrap();
        child.kill().unwrap();
        child.wait().unwrap();
        drop(stuck);
        assert!(touch().unwrap().status.success());
        assert!(marker.exists());
        fs::remove_file(marker).unwrap();
    }
}
