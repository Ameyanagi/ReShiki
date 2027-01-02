use super::Limits;
use std::{
    io::{self, Read, Write},
    os::unix::{io::AsRawFd, process::CommandExt},
    process::{Command, ExitStatus, Stdio},
};

pub(super) fn spawn(command: &mut Command, limits: Limits, _persistent: bool) -> io::Result<Child> {
    command.process_group(0);
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // Capture the expected editor PID before fork. On Linux PDEATHSIG is tied
    // to the spawning thread, which stays alive throughout this synchronous
    // supervision. The post-registration check covers early parent exit.
    let parent = std::process::id() as libc::pid_t;
    #[cfg(target_os = "macos")]
    let max_fd = unsafe { libc::sysconf(libc::_SC_OPEN_MAX) };
    #[cfg(target_os = "macos")]
    if max_fd < 0 || max_fd > i32::MAX as libc::c_long {
        return Err(io::Error::other(
            "Could not bound lifetime-observer descriptor cleanup",
        ));
    }
    // SAFETY: after fork this closure uses only fixed data and libc kernel/FD
    // operations, with no allocation or locks on its successful path. The
    // macOS observer never returns to Rust runtime code after its second fork.
    unsafe {
        command.pre_exec(move || {
            #[cfg(target_os = "linux")]
            {
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0 {
                    return Err(io::Error::last_os_error());
                }
                if libc::getppid() != parent {
                    libc::_exit(75);
                }
                let limit = libc::rlimit {
                    rlim_cur: limits.address_bytes as libc::rlim_t,
                    rlim_max: limits.address_bytes as libc::rlim_t,
                };
                if libc::setrlimit(libc::RLIMIT_AS, &limit) != 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            for (resource, value) in [
                (libc::RLIMIT_CPU, limits.cpu_seconds),
                (libc::RLIMIT_FSIZE, limits.file_bytes),
                (libc::RLIMIT_CORE, 0),
            ] {
                let mut current = libc::rlimit {
                    rlim_cur: 0,
                    rlim_max: 0,
                };
                if libc::getrlimit(resource, &mut current) != 0 {
                    return Err(io::Error::last_os_error());
                }
                let capped = (value as libc::rlim_t).min(current.rlim_max);
                let limit = libc::rlimit {
                    rlim_cur: capped,
                    rlim_max: capped,
                };
                if libc::setrlimit(resource, &limit) != 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            #[cfg(target_os = "macos")]
            {
                // Metal can append to an existing shared shader cache larger
                // than this worker's file limit. Preserve the hard limit but
                // let Metal handle EFBIG instead of killing the whole session.
                if _persistent && libc::signal(libc::SIGXFSZ, libc::SIG_IGN) == libc::SIG_ERR {
                    return Err(io::Error::last_os_error());
                }
                install_lifetime_observer(parent, max_fd as i32, _persistent)?;
            }
            Ok(())
        });
    }
    let raw = command.spawn()?;
    let mut child = Child {
        raw,
        limits,
        output_closed: false,
        errors_closed: false,
        terminated: false,
        status: None,
    };
    for fd in [
        child.raw.stdin.as_ref().map(AsRawFd::as_raw_fd),
        child.raw.stdout.as_ref().map(AsRawFd::as_raw_fd),
        child.raw.stderr.as_ref().map(AsRawFd::as_raw_fd),
    ] {
        let fd = fd.ok_or_else(|| io::Error::other("Missing naming pipe"))?;
        // SAFETY: each FD is live and exclusively owned by this child wrapper.
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
        if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } != 0 {
            child.terminate();
            return Err(io::Error::last_os_error());
        }
    }
    Ok(child)
}

/// A macOS observer exists before the trusted worker execs. The worker waits
/// for registration of BOTH editor-exit and worker-exit notifications, then
/// checks its expected parent again. This closes the startup/dead-parent race.
/// The observer holds no response pipe or Rust spawn-error pipe. For one-shot
/// workers it also has an independent 20-second lifetime bound.
#[cfg(target_os = "macos")]
unsafe fn install_lifetime_observer(
    parent: libc::pid_t,
    max_fd: i32,
    persistent: bool,
) -> io::Result<()> {
    // SAFETY: called only in the controlled post-fork pre-exec closure; all
    // monitor operations use stack storage and direct libc calls.
    unsafe {
        if libc::getppid() != parent {
            libc::_exit(75);
        }
        let worker = libc::getpid();
        let mut ack = [0; 2];
        if libc::pipe(ack.as_mut_ptr()) != 0 {
            return Err(io::Error::last_os_error());
        }
        let [read, write] = ack;
        let observer = libc::fork();
        if observer < 0 {
            libc::close(read);
            libc::close(write);
            return Err(io::Error::last_os_error());
        }
        if observer == 0 {
            let queue = libc::kqueue();
            // The host allows over a million FD numbers. Enumerate live FDs
            // in fixed-size batches instead of issuing a million close calls
            // per request. No allocation, locks or inherited pipe survive.
            let descriptors_closed = close_observer_descriptors(queue, write, max_fd);
            let mut changes = [
                libc::kevent {
                    ident: parent as usize,
                    filter: libc::EVFILT_PROC,
                    flags: libc::EV_ADD | libc::EV_ONESHOT,
                    fflags: libc::NOTE_EXIT,
                    data: 0,
                    udata: std::ptr::null_mut(),
                },
                libc::kevent {
                    ident: worker as usize,
                    filter: libc::EVFILT_PROC,
                    flags: libc::EV_ADD | libc::EV_ONESHOT,
                    fflags: libc::NOTE_EXIT,
                    data: 0,
                    udata: std::ptr::null_mut(),
                },
            ];
            if queue >= 0
                && descriptors_closed
                && libc::kevent(
                    queue,
                    changes.as_mut_ptr(),
                    2,
                    std::ptr::null_mut(),
                    0,
                    std::ptr::null(),
                ) == 0
            {
                let byte = [1_u8];
                if libc::write(write, byte.as_ptr().cast(), 1) == 1 {
                    libc::close(write);
                    let timeout = libc::timespec {
                        tv_sec: 20,
                        tv_nsec: 0,
                    };
                    let timeout = if persistent {
                        std::ptr::null()
                    } else {
                        &timeout
                    };
                    let mut event = std::mem::MaybeUninit::<libc::kevent>::uninit();
                    // Any event, timeout or observation failure fails closed.
                    libc::kevent(queue, std::ptr::null(), 0, event.as_mut_ptr(), 1, timeout);
                }
            }
            libc::kill(-worker, libc::SIGKILL);
            libc::_exit(75);
        }
        libc::close(write);
        let mut byte = [0_u8];
        let received = libc::read(read, byte.as_mut_ptr().cast(), 1);
        libc::close(read);
        let [byte] = byte;
        if received != 1 || byte != 1 || libc::getppid() != parent {
            libc::kill(-worker, libc::SIGKILL);
            libc::_exit(75);
        }
        Ok(())
    }
}

#[cfg(target_os = "macos")]
unsafe fn close_observer_descriptors(queue: i32, ack: i32, max_fd: i32) -> bool {
    // SAFETY: only the single-threaded post-fork observer calls this. libproc
    // writes a fixed correctly sized stack buffer; no concurrent FD mutation
    // occurs. Each successful pass closes all listed non-control descriptors.
    unsafe {
        let mut descriptors = [libc::proc_fdinfo {
            proc_fd: 0,
            proc_fdtype: 0,
        }; 256];
        let entry_size = std::mem::size_of::<libc::proc_fdinfo>();
        for _ in 0..(max_fd as usize).div_ceil(256) + 1 {
            let bytes = libc::proc_pidinfo(
                libc::getpid(),
                libc::PROC_PIDLISTFDS,
                0,
                descriptors.as_mut_ptr().cast(),
                std::mem::size_of_val(&descriptors) as i32,
            );
            if bytes <= 0
                || bytes as usize > std::mem::size_of_val(&descriptors)
                || !(bytes as usize).is_multiple_of(entry_size)
            {
                return false;
            }
            let count = bytes as usize / entry_size;
            let mut closed = 0;
            for descriptor in descriptors.iter().take(count) {
                if descriptor.proc_fd != queue && descriptor.proc_fd != ack {
                    libc::close(descriptor.proc_fd);
                    closed += 1;
                }
            }
            if closed == 0 {
                return true;
            }
        }
        false
    }
}

pub struct Child {
    raw: std::process::Child,
    limits: Limits,
    output_closed: bool,
    errors_closed: bool,
    terminated: bool,
    status: Option<ExitStatus>,
}
impl Child {
    pub fn id(&self) -> u32 {
        self.raw.id()
    }
    pub fn write_input(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.raw
            .stdin
            .as_mut()
            .ok_or_else(|| io::Error::other("Input closed"))?
            .write(bytes)
    }
    pub fn close_input(&mut self) {
        self.raw.stdin.take();
    }
    pub fn read_output(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        let count = self
            .raw
            .stdout
            .as_mut()
            .ok_or_else(|| io::Error::other("Output closed"))?
            .read(bytes)?;
        self.output_closed |= count == 0 && !bytes.is_empty();
        Ok(count)
    }
    pub fn read_errors(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        let count = self
            .raw
            .stderr
            .as_mut()
            .ok_or_else(|| io::Error::other("Diagnostics closed"))?
            .read(bytes)?;
        self.errors_closed |= count == 0 && !bytes.is_empty();
        Ok(count)
    }
    /// Watch stdin only while a request is pending. A writable pipe would
    /// otherwise wake every wait while the worker computes its response.
    pub fn wait_for_io(&self, timeout: std::time::Duration, input_pending: bool) -> io::Result<()> {
        let mut descriptors = [
            libc::pollfd {
                fd: self
                    .raw
                    .stdin
                    .as_ref()
                    .filter(|_| input_pending)
                    .map_or(-1, AsRawFd::as_raw_fd),
                events: libc::POLLOUT,
                revents: 0,
            },
            libc::pollfd {
                fd: self
                    .raw
                    .stdout
                    .as_ref()
                    .filter(|_| !self.output_closed)
                    .map_or(-1, AsRawFd::as_raw_fd),
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: self
                    .raw
                    .stderr
                    .as_ref()
                    .filter(|_| !self.errors_closed)
                    .map_or(-1, AsRawFd::as_raw_fd),
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        // Round down so readiness waiting cannot extend a request deadline.
        let milliseconds = timeout.as_millis().min(i32::MAX as u128) as i32;
        // SAFETY: the descriptors borrow this owned child for the duration of
        // poll; its fixed-size writable array remains live and correctly sized.
        let result = unsafe {
            libc::poll(
                descriptors.as_mut_ptr(),
                descriptors.len() as libc::nfds_t,
                milliseconds,
            )
        };
        if result < 0 {
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::Interrupted {
                return Err(error);
            }
        }
        Ok(())
    }
    pub fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        if self.status.is_some() {
            return Ok(self.status);
        }
        // Observe without releasing the PID: a zombie still reserves both its
        // identity and the original PGID until group cleanup has completed.
        // SAFETY: zero is a valid initial siginfo_t, and waitid writes a complete
        // result. This owned child is the only reaper for its exact PID.
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        let result = unsafe {
            libc::waitid(
                libc::P_PID,
                self.id() as libc::id_t,
                &mut info,
                libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
            )
        };
        if result != 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() == Some(libc::ECHILD) {
                // An external reaper violates our ownership contract. Never
                // signal a remembered group after its child identity is gone.
                self.terminated = true;
            }
            if error.kind() == io::ErrorKind::Interrupted {
                return Ok(None);
            }
            return Err(error);
        }
        // SAFETY: waitid initialized info; a zero PID means no exit was observed.
        if unsafe { info.si_pid() } != 0 {
            self.terminate();
            if self.status.is_none() {
                return Err(io::Error::other("Could not reap the owned naming worker"));
            }
        }
        Ok(self.status)
    }
    pub fn wait(&mut self) -> io::Result<ExitStatus> {
        loop {
            if let Some(status) = self.try_wait()? {
                return Ok(status);
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
    /// Polled leader RSS, not arbitrary descendant accounting. Trusted direct
    /// HotSpot/ReShiki workers must not daemonize or delegate parsing elsewhere.
    pub fn check(&self) -> io::Result<()> {
        if resident_bytes(self.id())? > self.limits.memory_bytes {
            return Err(io::Error::other(
                "Local parser exceeded its resident-memory limit",
            ));
        }
        Ok(())
    }
    /// Dedicated process-group cleanup. Deliberately not a hostile-process
    /// sandbox; a descendant that changes its process group is outside scope.
    pub fn terminate(&mut self) {
        if self.terminated {
            return;
        }
        self.terminated = true;
        // SAFETY: the nonzero group belongs solely to this owned worker. No
        // method reaps it before this signal, so the leader PID remains reserved.
        unsafe {
            libc::kill(-(self.id() as libc::pid_t), libc::SIGKILL);
        }
        if self.status.is_none() {
            let _ = self.raw.kill();
            if let Ok(status) = self.raw.wait() {
                self.status = Some(status);
            }
        }
    }
}
impl Drop for Child {
    fn drop(&mut self) {
        self.terminate();
    }
}

#[cfg(target_os = "macos")]
fn resident_bytes(pid: u32) -> io::Result<u64> {
    let mut info = std::mem::MaybeUninit::<libc::proc_taskinfo>::uninit();
    let size = std::mem::size_of::<libc::proc_taskinfo>();
    let pid = i32::try_from(pid).map_err(io::Error::other)?;
    // SAFETY: libproc receives a correctly sized writable buffer. The buffer is
    // read only when the kernel reports that it wrote the complete structure.
    let written = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTASKINFO,
            0,
            info.as_mut_ptr().cast(),
            size as i32,
        )
    };
    if written != size as i32 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the successful complete write above initialized every field.
    Ok(unsafe { info.assume_init() }.pti_resident_size)
}

#[cfg(target_os = "linux")]
fn resident_bytes(pid: u32) -> io::Result<u64> {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status"))?;
    linux_resident_snapshot(&status)
}

#[cfg(any(target_os = "linux", test))]
fn linux_resident_snapshot(status: &str) -> io::Result<u64> {
    let sample = status
        .lines()
        .find_map(|line| line.strip_prefix("VmRSS:"))
        // proc_pid_status omits task_mem when get_task_mm returns null. Exit
        // releases mm before the child becomes waitable, so an absent VmRSS
        // is a transient unavailable sample, not a measured zero or bad value.
        // The caller rechecks owned-child exit and bounds missing-sample retries.
        .ok_or_else(|| io::Error::from_raw_os_error(libc::ESRCH))?;
    let kb = sample
        .split_whitespace()
        .next()
        .and_then(|n| n.parse::<u64>().ok())
        .ok_or_else(|| io::Error::other("Could not measure local parser resident memory"))?;
    kb.checked_mul(1024)
        .ok_or_else(|| io::Error::other("Invalid parser memory measurement"))
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn resident_bytes(_pid: u32) -> io::Result<u64> {
    Err(io::Error::other(
        "Resident-memory limits are unavailable on this Unix platform",
    ))
}

#[cfg(test)]
mod tests;
