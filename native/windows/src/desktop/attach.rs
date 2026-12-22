//! A local pipe per opt-in window. Both peers pass the desktop identity
//! checks before the application can start its separate key proof.
pub use super::random;
use super::{Endpoint, error, milliseconds, own, raw, read_pipe, write_pipe};
use std::{
    io::{self, Read, Write},
    net::Shutdown,
    os::windows::io::OwnedHandle,
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
    time::Duration,
};
use windows::Win32::System::Threading::{CreateEventW, INFINITE, SetEvent};

fn endpoint(instance: u64) -> io::Result<Endpoint> {
    let identity = Endpoint::current()?.identity;
    let name = format!(
        "ReShiki.Attach.v1.{}.{}.{instance:016x}",
        identity.logon, identity.session
    );
    Ok(Endpoint { identity, name })
}

fn stop_event() -> io::Result<OwnedHandle> {
    // SAFETY: Unnamed, non-inherited manual-reset event, owned here. Once
    // signalled it wakes all pending operations, including later waits.
    unsafe { own(CreateEventW(None, true, false, None).map_err(error)?) }
}

pub struct Listener {
    listener: super::Listener,
    stop: Arc<OwnedHandle>,
}

/// Bind before publishing the window record. Its random instance replaces
/// the desktop singleton election, with first-instance protection retained.
pub fn listen(instance: u64) -> io::Result<Listener> {
    let endpoint = endpoint(instance)?;
    let pending = Some(endpoint.pipe(true)?);
    Ok(Listener {
        listener: super::Listener { endpoint, pending },
        stop: Arc::new(stop_event()?),
    })
}

pub struct Stopper(Arc<OwnedHandle>);

impl Drop for Stopper {
    fn drop(&mut self) {
        // SAFETY: The listener retains its own reference through the wait.
        let _ = unsafe { SetEvent(raw(&self.0)) };
    }
}

impl Listener {
    /// Dropping this guard wakes a blocked accept with ConnectionAborted.
    pub fn stopper(&self) -> Stopper {
        Stopper(Arc::clone(&self.stop))
    }

    pub fn accept(&mut self) -> io::Result<Stream> {
        let (handle, _) = self.listener.accept_pipe(INFINITE, Some(&self.stop))?;
        Stream::new(handle)
    }
}

/// Check the verified server against the window selected by discovery.
pub fn connect(instance: u64, pid: u32) -> io::Result<Stream> {
    let (stream, peer) = endpoint(instance)?.connect(Duration::from_secs(2))?;
    if peer.pid != pid {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Stream::new(stream.handle)
}

#[derive(Debug)]
struct Pipe {
    handle: OwnedHandle,
    stop: OwnedHandle,
    read_timeout: AtomicU32,
}

/// Reads and writes on different threads have independent OVERLAPPED events
/// and share a single cancellation event. The last owner closes the pipe.
#[derive(Debug)]
pub struct Stream(Arc<Pipe>);

impl Stream {
    fn new(handle: OwnedHandle) -> io::Result<Self> {
        Ok(Self(Arc::new(Pipe {
            handle,
            stop: stop_event()?,
            read_timeout: AtomicU32::new(INFINITE),
        })))
    }

    pub fn try_clone(&self) -> io::Result<Self> {
        Ok(Self(Arc::clone(&self.0)))
    }

    pub fn set_read_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        let timeout = match timeout {
            Some(Duration::ZERO) => return Err(io::ErrorKind::InvalidInput.into()),
            Some(timeout) => milliseconds(timeout).max(1),
            None => INFINITE,
        };
        self.0.read_timeout.store(timeout, Ordering::Relaxed);
        Ok(())
    }

    /// Interrupt local I/O on every clone. Let the last handle close normally
    /// so replies already written remain available to the client.
    pub fn shutdown(&self, how: Shutdown) -> io::Result<()> {
        if how != Shutdown::Both {
            return Err(io::ErrorKind::Unsupported.into());
        }
        // SAFETY: The shared pipe owns this event for the duration of the call.
        unsafe { SetEvent(raw(&self.0.stop)).map_err(error) }
    }
}

impl Read for &Stream {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let timeout = self.0.read_timeout.load(Ordering::Relaxed);
        read_pipe(&self.0.handle, buffer, timeout, Some(&self.0.stop))
    }
}

impl Write for &Stream {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        write_pipe(&self.0.handle, buffer, INFINITE, Some(&self.0.stop))
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Read for Stream {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        (&*self).read(buffer)
    }
}

impl Write for Stream {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        (&*self).write(buffer)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{process, sync::mpsc, thread};

    const BOUND: Duration = Duration::from_secs(3);

    fn pair() -> (Stream, Stream) {
        let id = u64::from_ne_bytes(random().unwrap());
        let mut listener = listen(id).unwrap();
        let client = connect(id, process::id()).unwrap();
        (listener.accept().unwrap(), client)
    }

    #[test]
    fn random_keys_and_instance_ownership() {
        assert_ne!(random::<32>().unwrap(), random::<32>().unwrap());
        let id = u64::from_ne_bytes(random().unwrap());
        let _listener = listen(id).unwrap();
        assert!(listen(id).is_err());
        assert_eq!(
            connect(id, 0).unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
    }

    #[test]
    fn server_refuses_a_client_with_a_different_user_sid() {
        let id = u64::from_ne_bytes(random().unwrap());
        let mut listener = listen(id).unwrap();
        let _client = connect(id, process::id()).unwrap();
        // Exercise the check against the actual pipe peer without requiring
        // a second signed-in account on the test machine.
        listener.listener.endpoint.identity.user = "S-1-0-0".into();
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
    }

    #[test]
    fn dropping_stopper_interrupts_accept() {
        let mut listener = listen(u64::from_ne_bytes(random().unwrap())).unwrap();
        let stop = listener.stopper();
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || tx.send(listener.accept()).unwrap());
        assert!(matches!(
            rx.recv_timeout(Duration::from_millis(50)),
            Err(mpsc::RecvTimeoutError::Timeout)
        ));
        drop(stop);
        assert_eq!(
            rx.recv_timeout(BOUND).unwrap().unwrap_err().kind(),
            io::ErrorKind::ConnectionAborted
        );
    }

    #[test]
    fn shutdown_interrupts_reads_and_backpressured_writes_on_clones() {
        let (server, _silent_client) = pair();
        let mut reader = server.try_clone().unwrap();
        let mut writer = server.try_clone().unwrap();
        let (tx, rx) = mpsc::channel();
        let read = tx.clone();
        thread::spawn(move || read.send(reader.read_exact(&mut [0])).unwrap());
        thread::spawn(move || tx.send(writer.write_all(&vec![1; 1 << 20])).unwrap());
        assert!(matches!(
            rx.recv_timeout(Duration::from_millis(50)),
            Err(mpsc::RecvTimeoutError::Timeout)
        ));
        server.shutdown(Shutdown::Both).unwrap();
        for _ in 0..2 {
            assert_eq!(
                rx.recv_timeout(BOUND).unwrap().unwrap_err().kind(),
                io::ErrorKind::ConnectionAborted
            );
        }
    }

    #[test]
    fn read_timeout_can_be_cleared_and_shutdown_preserves_final_reply() {
        let (server, mut client) = pair();
        client
            .set_read_timeout(Some(Duration::from_millis(20)))
            .unwrap();
        assert_eq!(
            (&client).read(&mut [0]).unwrap_err().kind(),
            io::ErrorKind::TimedOut
        );
        client.set_read_timeout(None).unwrap();
        (&server).write_all(b"reply\n").unwrap();
        server.shutdown(Shutdown::Both).unwrap();
        drop(server);
        let mut reply = Vec::new();
        client.read_to_end(&mut reply).unwrap();
        assert_eq!(reply, b"reply\n");
    }
}
