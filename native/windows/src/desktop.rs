//! Local, authenticated desktop IPC. No GUI or arbitrary-command dispatch.
use std::{
    io::{self, Read, Write},
    marker::PhantomData,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{
            ERROR_BROKEN_PIPE, ERROR_IO_PENDING, ERROR_PIPE_CONNECTED, FILETIME, GENERIC_READ,
            GENERIC_WRITE, HANDLE, HLOCAL, LPARAM, LocalFree, WAIT_ABANDONED, WAIT_OBJECT_0,
            WAIT_TIMEOUT, WPARAM,
        },
        Security::{
            Authorization::{
                ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
            },
            Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom},
            GetTokenInformation, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_GROUPS,
            TOKEN_QUERY, TOKEN_USER, TokenLogonSid, TokenUser,
        },
        Storage::FileSystem::{
            CreateFileW, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, FILE_SHARE_MODE,
            OPEN_EXISTING, PIPE_ACCESS_DUPLEX, ReadFile, SECURITY_IDENTIFICATION,
            SECURITY_SQOS_PRESENT, WriteFile,
        },
        System::{
            IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
            Pipes::{
                ConnectNamedPipe, CreateNamedPipeW, GetNamedPipeClientProcessId,
                GetNamedPipeServerProcessId, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_TYPE_BYTE, PIPE_WAIT,
            },
            RemoteDesktop::ProcessIdToSessionId,
            Threading::{
                CreateEventW, CreateMutexW, GetCurrentProcess, GetCurrentProcessId,
                GetCurrentThreadId, GetProcessTimes, OpenProcess, OpenProcessToken,
                PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, ReleaseMutex,
                WaitForMultipleObjects, WaitForSingleObject,
            },
        },
        UI::WindowsAndMessaging::{
            GetMessageW, MSG, PM_NOREMOVE, PeekMessageW, PostThreadMessageW, WM_NULL,
        },
    },
    core::{PCWSTR, PWSTR},
};

pub mod attach;
pub mod records;

const PIPE_INSTANCES: u32 = 16;
const PIPE_BUFFER_SIZE: u32 = 4096;
const RETRY_SLEEP: Duration = Duration::from_millis(10);

/// Ends the app-starting cursor Windows shows while this windowless process
/// runs: launch feedback stops at the first GetMessage.
pub fn end_launch_feedback() {
    let mut message = MSG::default();
    // SAFETY: The message buffer is live; WM_NULL is posted to this thread's queue.
    unsafe {
        let _ = PeekMessageW(&mut message, None, 0, 0, PM_NOREMOVE);
        let _ = PostThreadMessageW(GetCurrentThreadId(), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = GetMessageW(&mut message, None, 0, 0);
    }
}

fn error(error: windows::core::Error) -> io::Error {
    io::Error::other(error.to_string())
}
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}
fn raw(handle: &OwnedHandle) -> HANDLE {
    HANDLE(handle.as_raw_handle())
}
fn own(handle: HANDLE) -> io::Result<OwnedHandle> {
    if handle.is_invalid() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: Every caller transfers a newly created, non-pseudo handle once.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle.0) })
}

#[derive(Clone)]
struct Identity {
    user: String,
    logon: String,
    session: u32,
}

fn sid(
    token: HANDLE,
    class: windows::Win32::Security::TOKEN_INFORMATION_CLASS,
) -> io::Result<String> {
    let mut length = 0;
    // SAFETY: This size query writes only length. TOKEN_* output is stored in
    // usize-aligned backing memory and remains alive while its SID is copied.
    unsafe {
        let _ = GetTokenInformation(token, class, None, 0, &mut length);
    }
    if length == 0 || length > 65536 {
        return Err(io::Error::other("Invalid token size"));
    }
    let mut buffer = vec![0usize; (length as usize).div_ceil(size_of::<usize>())];
    unsafe {
        GetTokenInformation(
            token,
            class,
            Some(buffer.as_mut_ptr().cast()),
            length,
            &mut length,
        )
        .map_err(error)?;
        let sid = if class == TokenUser {
            if (length as usize) < size_of::<TOKEN_USER>() {
                return Err(io::Error::other("Invalid user token"));
            }
            (*(buffer.as_ptr().cast::<TOKEN_USER>())).User.Sid
        } else {
            if (length as usize) < size_of::<TOKEN_GROUPS>() {
                return Err(io::Error::other("Invalid logon token"));
            }
            let groups = &*buffer.as_ptr().cast::<TOKEN_GROUPS>();
            if groups.GroupCount != 1 {
                return Err(io::Error::other("Missing logon SID"));
            }
            groups.Groups[0].Sid
        };
        let mut text = PWSTR::null();
        ConvertSidToStringSidW(sid, &mut text).map_err(error)?;
        let result = text
            .to_string()
            .map_err(|error| io::Error::other(error.to_string()));
        let _ = LocalFree(HLOCAL(text.0.cast()));
        result
    }
}

fn identity(process: HANDLE, pid: u32) -> io::Result<Identity> {
    let mut token = HANDLE::default();
    let mut session = 0;
    // SAFETY: The supplied process handle is live for these queries; its token
    // handle is transferred to OwnedHandle and closed on every return path.
    unsafe {
        OpenProcessToken(process, TOKEN_QUERY, &mut token).map_err(error)?;
        let token = own(token)?;
        ProcessIdToSessionId(pid, &mut session).map_err(error)?;
        Ok(Identity {
            user: sid(raw(&token), TokenUser)?,
            logon: sid(raw(&token), TokenLogonSid)?,
            session,
        })
    }
}

struct Security(PSECURITY_DESCRIPTOR);
impl Security {
    fn new(logon: &str) -> io::Result<Self> {
        Self::from_sddl(&format!("D:P(A;;GA;;;{logon})"))
    }

    fn from_sddl(sddl: &str) -> io::Result<Self> {
        let text = wide(sddl);
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        // SAFETY: The NUL-terminated SDDL is valid for this call. Windows owns
        // the allocated descriptor until LocalFree in Drop.
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                PCWSTR(text.as_ptr()),
                1,
                &mut descriptor,
                None,
            )
            .map_err(error)?;
        }
        Ok(Self(descriptor))
    }
    fn attributes(&self) -> SECURITY_ATTRIBUTES {
        SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: self.0.0,
            bInheritHandle: false.into(),
        }
    }
}
impl Drop for Security {
    fn drop(&mut self) {
        // SAFETY: This is the allocation returned by the SDDL conversion.
        unsafe {
            let _ = LocalFree(HLOCAL(self.0.0));
        }
    }
}

#[derive(Clone)]
pub struct Endpoint {
    identity: Identity,
    name: String,
}

impl Endpoint {
    pub fn current() -> io::Result<Self> {
        // SAFETY: Current-process pseudo handle is only borrowed, never owned.
        let identity = unsafe { identity(GetCurrentProcess(), GetCurrentProcessId())? };
        let name = format!("ReShiki.Desktop.v1.{}.{}", identity.logon, identity.session);
        Ok(Self { identity, name })
    }

    pub fn private(&self, token: [u8; 16]) -> io::Result<Self> {
        // The private suffix must stay byte-identical to the app's
        // protocol::token_hex and the Linux backend (lowercase {:02x} per
        // byte). This crate cannot import app code, so the copies stay in step.
        let suffix = token
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        Ok(Self {
            identity: self.identity.clone(),
            name: format!("{}.{suffix}", self.name),
        })
    }

    /// One watched Office proxy owns a canonical host path across private-host
    /// fallbacks. The mutex remains held on that proxy's launching thread.
    pub fn claim(&self, path: &std::path::Path) -> io::Result<Option<Election>> {
        self.path_claim(path, "Launch")
    }
    pub fn write_claim(&self, path: &std::path::Path) -> io::Result<Option<Election>> {
        self.path_claim(path, "Write")
    }
    fn path_claim(&self, path: &std::path::Path, role: &str) -> io::Result<Option<Election>> {
        // The claim hash must stay byte-identical to the Linux backend:
        // canonicalize-or-original path, std DefaultHasher, {:016x}. Only the
        // name around it is platform-specific.
        use std::hash::{Hash, Hasher};
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        std::fs::canonicalize(path)
            .unwrap_or_else(|_| path.to_owned())
            .hash(&mut hash);
        let name = format!(
            "ReShiki.Office.v1.{role}.{}.{}.{:016x}",
            self.identity.logon,
            self.identity.session,
            hash.finish()
        );
        Self {
            identity: self.identity.clone(),
            name,
        }
        .elect()
    }

    pub fn elect(&self) -> io::Result<Option<Election>> {
        let security = Security::new(&self.identity.logon)?;
        let attributes = security.attributes();
        let name = wide(&format!("Local\\{}", self.name));
        // SAFETY: The descriptor and name remain alive for creation. Mutex
        // ownership is acquired nonblocking and stays on this calling thread.
        let handle = unsafe {
            own(CreateMutexW(Some(&attributes), false, PCWSTR(name.as_ptr())).map_err(error)?)?
        };
        match unsafe { WaitForSingleObject(raw(&handle), 0) } {
            WAIT_OBJECT_0 | WAIT_ABANDONED => Ok(Some(Election {
                handle,
                name: self.name.clone(),
                _thread: PhantomData,
            })),
            WAIT_TIMEOUT => Ok(None),
            _ => Err(io::Error::last_os_error()),
        }
    }

    fn pipe(&self, first: bool) -> io::Result<OwnedHandle> {
        let security = Security::new(&self.identity.logon)?;
        let attributes = security.attributes();
        let name = wide(&format!("\\\\.\\pipe\\{}", self.name));
        let mut mode = PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED;
        if first {
            mode |= FILE_FLAG_FIRST_PIPE_INSTANCE;
        }
        // SAFETY: Windows copies name/security during creation. A local-only
        // pipe explicitly grants the current logon SID, never Everyone.
        unsafe {
            own(CreateNamedPipeW(
                PCWSTR(name.as_ptr()),
                mode,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_INSTANCES,
                PIPE_BUFFER_SIZE,
                PIPE_BUFFER_SIZE,
                0,
                Some(&attributes),
            ))
        }
    }

    pub fn listen(&self, election: &Election) -> io::Result<Listener> {
        if self.name != election.name {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(Listener {
            endpoint: self.clone(),
            pending: Some(self.pipe(true)?),
        })
    }

    pub fn connect(&self, timeout: Duration) -> io::Result<(Stream, Peer)> {
        let deadline = Instant::now() + timeout;
        let name = wide(&format!("\\\\.\\pipe\\{}", self.name));
        loop {
            // SAFETY: Name is NUL-terminated. Identification-only SQOS prevents
            // an unexpected server from impersonating the launching process.
            let handle = unsafe {
                CreateFileW(
                    PCWSTR(name.as_ptr()),
                    (GENERIC_READ | GENERIC_WRITE).0,
                    FILE_SHARE_MODE::default(),
                    None,
                    OPEN_EXISTING,
                    FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                    None,
                )
            };
            if let Ok(handle) = handle {
                let handle = own(handle)?;
                let mut pid = 0;
                unsafe {
                    GetNamedPipeServerProcessId(raw(&handle), &mut pid).map_err(error)?;
                }
                let peer = Peer::verified(pid, &self.identity)?;
                return Ok((Stream { handle, deadline }, peer));
            }
            if Instant::now() >= deadline {
                return Err(io::ErrorKind::TimedOut.into());
            }
            std::thread::sleep(RETRY_SLEEP);
        }
    }

    pub fn own_process(&self) -> io::Result<Peer> {
        // SAFETY: The returned PID belongs to this process.
        Peer::verified(unsafe { GetCurrentProcessId() }, &self.identity)
    }
}

pub struct Election {
    handle: OwnedHandle,
    name: String,
    _thread: PhantomData<Rc<()>>,
}
impl Drop for Election {
    fn drop(&mut self) {
        // SAFETY: PhantomData<Rc<()>> prevents moving this owner to another thread.
        unsafe {
            let _ = ReleaseMutex(raw(&self.handle));
        }
    }
}

#[derive(Clone)]
pub struct Peer {
    handle: Arc<OwnedHandle>,
    pub pid: u32,
    pub start: u64,
}
impl Peer {
    fn verified(pid: u32, expected: &Identity) -> io::Result<Self> {
        // SAFETY: These query/synchronize rights neither change nor impersonate
        // the peer. OwnedHandle keeps the exact process alive as an identity.
        let handle = unsafe {
            own(OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                false,
                pid,
            )
            .map_err(error)?)?
        };
        let identity = identity(raw(&handle), pid)?;
        if identity.user != expected.user
            || identity.logon != expected.logon
            || identity.session != expected.session
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let (mut created, mut exited, mut kernel, mut user) = (
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
        );
        unsafe {
            GetProcessTimes(
                raw(&handle),
                &mut created,
                &mut exited,
                &mut kernel,
                &mut user,
            )
            .map_err(error)?;
        }
        let start = (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime);
        Ok(Self {
            handle: Arc::new(handle),
            pid,
            start,
        })
    }
    pub fn is_alive(&self) -> bool {
        // SAFETY: The owned process handle remains valid, including after exit.
        unsafe { WaitForSingleObject(raw(&self.handle), 0) == WAIT_TIMEOUT }
    }
}

pub fn random_token() -> io::Result<[u8; 16]> {
    random()
}

pub fn random<const N: usize>() -> io::Result<[u8; N]> {
    let mut bytes = [0; N];
    // SAFETY: The OS RNG writes only this supplied buffer; no provider handle.
    unsafe {
        BCryptGenRandom(None, &mut bytes, BCRYPT_USE_SYSTEM_PREFERRED_RNG)
            .ok()
            .map_err(error)?;
    }
    Ok(bytes)
}

pub struct Listener {
    endpoint: Endpoint,
    pending: Option<OwnedHandle>,
}
impl Listener {
    pub fn accept(
        &mut self,
        timeout: Duration,
        stream_deadline: Duration,
    ) -> io::Result<(Stream, Peer)> {
        let (handle, peer) = self.accept_pipe(milliseconds(timeout), None)?;
        Ok((
            Stream {
                handle,
                deadline: Instant::now() + stream_deadline,
            },
            peer,
        ))
    }

    fn accept_pipe(
        &mut self,
        timeout: u32,
        stop: Option<&OwnedHandle>,
    ) -> io::Result<(OwnedHandle, Peer)> {
        let mut pending = Operation::new(stop)?;
        let handle = match self.pending.take() {
            Some(handle) => handle,
            None => self.endpoint.pipe(false)?,
        };
        // SAFETY: Pending OVERLAPPED and its event live until operation finishes
        // or is cancelled and drained by Operation::finish.
        let result = unsafe { ConnectNamedPipe(raw(&handle), Some(&mut pending.overlapped)) };
        if !result
            .as_ref()
            .is_err_and(|error| error.code() == ERROR_PIPE_CONNECTED.to_hresult())
        {
            pending.finish(&handle, result, timeout, stop)?;
        }
        let mut pid = 0;
        unsafe {
            GetNamedPipeClientProcessId(raw(&handle), &mut pid).map_err(error)?;
        }
        let peer = Peer::verified(pid, &self.endpoint.identity)?;
        Ok((handle, peer))
    }
}

struct Operation {
    overlapped: OVERLAPPED,
    _event: OwnedHandle,
}
impl Operation {
    fn new(stop: Option<&OwnedHandle>) -> io::Result<Self> {
        // SAFETY: The stop event is borrowed through the wait. A signalled
        // event also prevents starting new I/O on a disconnected stream.
        if let Some(stop) = stop
            && unsafe { WaitForSingleObject(raw(stop), 0) } == WAIT_OBJECT_0
        {
            return Err(io::ErrorKind::ConnectionAborted.into());
        }
        // SAFETY: Event is newly created, non-inherited and owned once.
        let event = unsafe { own(CreateEventW(None, true, false, None).map_err(error)?)? };
        Ok(Self {
            overlapped: OVERLAPPED {
                hEvent: raw(&event),
                ..Default::default()
            },
            _event: event,
        })
    }
    fn finish(
        &mut self,
        handle: &OwnedHandle,
        result: windows::core::Result<()>,
        timeout: u32,
        stop: Option<&OwnedHandle>,
    ) -> io::Result<usize> {
        let mut count = 0;
        // SAFETY: Both events, OVERLAPPED and buffer live through the wait.
        // A timeout or stop must drain cancellation before releasing storage.
        unsafe {
            // Only a pending operation promises a completion signal.
            if let Err(cause) = result {
                if cause.code() != ERROR_IO_PENDING.to_hresult() {
                    return Err(pipe_error(cause));
                }
                let event = self.overlapped.hEvent;
                let (result, completed) = match stop {
                    Some(stop) => (
                        WaitForMultipleObjects(&[raw(stop), event], false, timeout),
                        WAIT_OBJECT_0.0 + 1,
                    ),
                    None => (WaitForSingleObject(event, timeout), WAIT_OBJECT_0.0),
                };
                if result.0 != completed {
                    let cause = match result {
                        WAIT_OBJECT_0 => io::ErrorKind::ConnectionAborted.into(),
                        WAIT_TIMEOUT => io::ErrorKind::TimedOut.into(),
                        _ => io::Error::last_os_error(),
                    };
                    let _ = CancelIoEx(raw(handle), Some(&self.overlapped));
                    let _ = GetOverlappedResult(raw(handle), &self.overlapped, &mut count, true);
                    return Err(cause);
                }
            }
            GetOverlappedResult(raw(handle), &self.overlapped, &mut count, false)
                .map_err(pipe_error)?;
        }
        Ok(count as usize)
    }
}

fn pipe_error(cause: windows::core::Error) -> io::Error {
    if cause.code() == ERROR_BROKEN_PIPE.to_hresult() {
        io::ErrorKind::BrokenPipe.into()
    } else {
        error(cause)
    }
}

fn milliseconds(duration: Duration) -> u32 {
    duration.as_millis().min(u128::from(u32::MAX - 1)) as u32
}

pub struct Stream {
    handle: OwnedHandle,
    deadline: Instant,
}
impl Read for Stream {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        read_pipe(
            &self.handle,
            buffer,
            milliseconds(self.deadline.saturating_duration_since(Instant::now())),
            None,
        )
    }
}
impl Write for Stream {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        write_pipe(
            &self.handle,
            buffer,
            milliseconds(self.deadline.saturating_duration_since(Instant::now())),
            None,
        )
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn read_pipe(
    handle: &OwnedHandle,
    buffer: &mut [u8],
    timeout: u32,
    stop: Option<&OwnedHandle>,
) -> io::Result<usize> {
    if buffer.is_empty() {
        return Ok(0);
    }
    let mut pending = Operation::new(stop)?;
    // SAFETY: Buffer is mutably borrowed until completion/cancellation drain.
    let result = unsafe {
        ReadFile(
            raw(handle),
            Some(buffer),
            None,
            Some(&mut pending.overlapped),
        )
    };
    match pending.finish(handle, result, timeout, stop) {
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(0),
        result => result,
    }
}

fn write_pipe(
    handle: &OwnedHandle,
    buffer: &[u8],
    timeout: u32,
    stop: Option<&OwnedHandle>,
) -> io::Result<usize> {
    if buffer.is_empty() {
        return Ok(0);
    }
    let mut pending = Operation::new(stop)?;
    // SAFETY: Buffer stays borrowed until completion/cancellation drain.
    let result = unsafe {
        WriteFile(
            raw(handle),
            Some(buffer),
            None,
            Some(&mut pending.overlapped),
        )
    };
    pending.finish(handle, result, timeout, stop)
}
