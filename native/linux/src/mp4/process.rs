//! Bounded, nonblocking FFmpeg diagnostic and capability transport.
use std::io::{self, Read, Write};
use std::os::fd::AsFd;
use std::os::unix::process::CommandExt;
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
use rustix::process::{Pid, Signal, WaitId, WaitIdOptions, kill_process_group, waitid};

pub(super) const POLL_INTERVAL: Duration = Duration::from_millis(10);
const STDERR_LIMIT: usize = 8192;
const STDOUT_LIMIT: usize = 1024 * 1024;

pub(super) struct Exit {
    pub status: ExitStatus,
    pub stderr: Vec<u8>,
    pub stdout: Vec<u8>,
}

impl Exit {
    pub fn error(&self, message: &str) -> String {
        self.report(message, &mut io::stderr().lock())
    }

    fn report(&self, message: &str, log: &mut impl Write) -> String {
        let prefix = format!("{message} (FFmpeg {})", self.status);
        let detail = String::from_utf8_lossy(&self.stderr);
        let mut lines = detail
            .lines()
            .map(str::trim)
            .rev()
            .filter(|s| !s.is_empty());
        let Some(last) = lines.next() else {
            return format!("{prefix}.");
        };
        // Keep the captured tail for diagnostics. The window status is one line.
        let _ = writeln!(log, "{prefix}:\n{}", detail.trim_end());
        let last_two = match lines.next() {
            Some(previous) => format!("{previous} · {last}"),
            None => last.to_owned(),
        };
        let budget = 300usize.saturating_sub(prefix.chars().count() + 2);
        let chars = last_two.chars().count();
        let suffix = if chars > budget {
            let end = last_two
                .chars()
                .skip(chars - budget + 1)
                .collect::<String>();
            format!("…{end}")
        } else {
            last_two
        };
        format!("{prefix}: {suffix}")
    }
}

pub(super) struct Process {
    child: Child,
    stderr: Vec<u8>,
    stdout: Vec<u8>,
    reaped: bool,
}

impl Process {
    pub fn spawn(command: &mut Command) -> Result<Self, String> {
        // A separate group also lets cancellation terminate subprocesses of a
        // wrapper executable without leaving inherited pipe handles open.
        command.process_group(0).stderr(Stdio::piped());
        let child = command
            .spawn()
            .map_err(|e| format!("Could not start FFmpeg: {e}"))?;
        let process = Self {
            child,
            stderr: Vec::new(),
            stdout: Vec::new(),
            reaped: false,
        };
        if let Some(pipe) = &process.child.stderr {
            nonblocking(pipe)?;
        }
        if let Some(pipe) = &process.child.stdout {
            nonblocking(pipe)?;
        }
        Ok(process)
    }

    pub fn take_stdin(&mut self) -> Result<ChildStdin, String> {
        self.child
            .stdin
            .take()
            .ok_or_else(|| "Missing FFmpeg input pipe.".into())
    }

    pub fn poll(&mut self) -> Result<Option<Exit>, String> {
        if let Some(pipe) = self.child.stderr.as_mut() {
            drain(pipe, &mut self.stderr, STDERR_LIMIT, true)?;
        }
        if let Some(pipe) = self.child.stdout.as_mut() {
            drain(pipe, &mut self.stdout, STDOUT_LIMIT, false)?;
        }
        let pid = Pid::from_raw(self.child.id() as i32).ok_or("Invalid FFmpeg process ID.")?;
        // Observe exit without reaping. The zombie leader reserves its PID and
        // process-group ID until group cleanup is complete, so neither can be
        // reused for an unrelated process that we might otherwise signal.
        match waitid(
            WaitId::Pid(pid),
            WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT,
        ) {
            Ok(None) => return Ok(None),
            Ok(Some(_)) => {}
            Err(error) => {
                // Somebody else reaped the child; we no longer own its numeric ID.
                if error == rustix::io::Errno::CHILD {
                    self.reaped = true;
                }
                return Err(format!("Could not observe FFmpeg exit: {error}"));
            }
        }
        let orphaned = running_group_members(pid.as_raw_nonzero().get())?;
        let _ = kill_process_group(pid, Signal::KILL);
        let status = self.child.wait().map_err(|e| e.to_string())?;
        self.reaped = true;
        // Pick up the last diagnostics written just before the exit.
        if let Some(pipe) = self.child.stderr.as_mut() {
            drain(pipe, &mut self.stderr, STDERR_LIMIT, true)?;
        }
        if let Some(pipe) = self.child.stdout.as_mut() {
            drain(pipe, &mut self.stdout, STDOUT_LIMIT, false)?;
        }
        if orphaned {
            return Err(
                "FFmpeg's wrapper exited while encoder subprocesses were still running.".into(),
            );
        }
        Ok(Some(Exit {
            status,
            stderr: std::mem::take(&mut self.stderr),
            stdout: std::mem::take(&mut self.stdout),
        }))
    }

    pub fn terminate(&mut self) {
        if self.reaped {
            return;
        }
        if let Some(pid) = Pid::from_raw(self.child.id() as i32) {
            let _ = kill_process_group(pid, Signal::KILL);
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        self.reaped = true;
    }
}

/// The exited leader still reserves `group` while this snapshot is inspected.
/// Threads do not appear separately in /proc; ignore already dead descendants.
fn running_group_members(group: i32) -> Result<bool, String> {
    let entries = std::fs::read_dir("/proc")
        .map_err(|e| format!("Could not inspect FFmpeg subprocesses: {e}"))?;
    for entry in entries.filter_map(Result::ok) {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse::<i32>().ok())
        else {
            continue;
        };
        if pid == group {
            continue;
        }
        let Ok(stat) = std::fs::read_to_string(entry.path().join("stat")) else {
            continue;
        };
        let Some((_, fields)) = stat.rsplit_once(") ") else {
            continue;
        };
        let mut fields = fields.split_whitespace();
        let state = fields.next();
        let process_group = fields.nth(1).and_then(|value| value.parse::<i32>().ok());
        if process_group == Some(group) && !matches!(state, Some("Z" | "X")) {
            return Ok(true);
        }
    }
    Ok(false)
}

impl Drop for Process {
    fn drop(&mut self) {
        self.terminate();
    }
}

fn nonblocking(pipe: &impl AsFd) -> Result<(), String> {
    let flags = fcntl_getfl(pipe).map_err(|e| e.to_string())?;
    fcntl_setfl(pipe, flags | OFlags::NONBLOCK).map_err(|e| e.to_string())
}

fn drain(
    pipe: &mut impl Read,
    bytes: &mut Vec<u8>,
    limit: usize,
    tail: bool,
) -> Result<(), String> {
    let mut buffer = [0; 4096];
    // Bound each turn, even if a broken executable writes diagnostics forever.
    for _ in 0..16 {
        match pipe.read(&mut buffer) {
            Ok(0) => break,
            Ok(length) => {
                bytes.extend(buffer.iter().take(length));
                if bytes.len() > limit {
                    if tail {
                        bytes.drain(..bytes.len() - limit);
                    } else {
                        return Err("FFmpeg returned too much capability information.".into());
                    }
                }
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(format!("Could not read FFmpeg output: {error}")),
        }
    }
    Ok(())
}

pub(super) fn bounded(command: &mut Command, timeout: Duration) -> Result<Exit, String> {
    command.stdin(Stdio::null()).stdout(Stdio::piped());
    let mut process = Process::spawn(command)?;
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(exit) = process.poll()? {
            return Ok(exit);
        }
        if Instant::now() >= deadline {
            return Err("FFmpeg capability check timed out.".into());
        }
        thread::sleep(POLL_INTERVAL);
    }
}

#[cfg(test)]
mod diagnostics_tests {
    use super::*;
    use std::os::unix::process::ExitStatusExt;

    #[test]
    fn status_keeps_only_the_last_two_diagnostics_and_fits_one_status_line() {
        let prefix = "first diagnostic only for the log";
        let stderr = format!("{prefix}\n{}\nlast error 🧪\n", "δ".repeat(500));
        let exit = Exit {
            status: ExitStatus::from_raw(1 << 8),
            stderr: stderr.into_bytes(),
            stdout: vec![],
        };
        let mut log = Vec::new();
        let status = exit.report("Could not finish the MP4 file", &mut log);
        let log = String::from_utf8(log).unwrap();
        assert!(log.contains(prefix) && log.contains(&"δ".repeat(500)));
        assert!(
            status.chars().count() <= 300,
            "status has {} characters",
            status.chars().count()
        );
        assert!(!status.contains(prefix));
        assert!(!status.contains('\n'));
        assert!(status.contains("exit status: 1"));
        assert!(status.ends_with("last error 🧪"));
    }
}
