//! Bounded binary clipboard requests through an existing GUI-owned connection.
//!
//! A [`Client`] contains only a command sender. The original [`crate::Clipboard`]
//! remains the sole owner of the Wayland worker, and always stops and joins it
//! before releasing its borrowed display. Keeping a client cannot extend that
//! lifetime. This ReShiki extension does not create another data device.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::future::Future;
use std::io::{self, Read};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use futures_channel::oneshot;
use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use sctk::reexports::calloop::channel::Sender;
use sctk::reexports::client::protocol::wl_surface::WlSurface;
use sctk::reexports::client::{Connection, Proxy, Weak as WaylandWeak};
use sctk::reexports::protocols::xdg::activation::v1::client::xdg_activation_v1::{
    self, XdgActivationV1,
};
use wayland_backend::client::{ObjectId, WaylandError};

use crate::worker::Command;

/// Maximum bytes in one published offer or received representation.
pub const MAX_BYTES: usize = 64 * 1024 * 1024;
/// Includes the private ownership-receipt MIME added to a binary offer.
pub const MAX_FORMATS: usize = 128;
/// Maximum simultaneously queued requests or pipe transfers.
pub const MAX_TRANSFERS: usize = 16;
/// Published snapshots and in-progress read buffers share this retention cap.
pub const MAX_RETAINED_BYTES: usize = 2 * MAX_BYTES;
/// An operation or a consumer's pipe may not wait indefinitely.
pub const TIMEOUT: Duration = Duration::from_secs(5);
pub const CLIPBOARD_CHANGED: &str = "The clipboard changed while pasting; paste again";

pub(crate) const MARKER_PREFIX: &str = "application/x-reshiki-clipboard-receipt-";
const MAX_MIME_BYTES: usize = 255;
const MAX_ACTIVATION_TOKEN_BYTES: usize = 256;

/// MIME aliases can share the same immutable allocation.
pub type Offer = BTreeMap<String, Arc<[u8]>>;

/// One selected representation, with its exact bytes and MIME name.
#[derive(Debug, Eq, PartialEq)]
pub struct Data {
    pub mime_type: String,
    pub bytes: Vec<u8>,
}

/// Identity and candidate from the same observed standard selection offer.
#[derive(Debug, Eq, PartialEq)]
pub struct ReadSnapshot {
    pub generation: String,
    pub data: Option<Data>,
}

/// A receive failure after a MIME has been selected. Kept inside `io::Error`
/// so callers can retry another representation without masking owner errors.
#[derive(Debug)]
pub struct ReadFailure {
    pub mime_type: String,
    pub generation: String,
    source: io::Error,
}

impl std::fmt::Display for ReadFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(&self.source, formatter)
    }
}

impl std::error::Error for ReadFailure {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.source)
    }
}

pub(crate) fn read_failure(mime_type: String, generation: String, source: io::Error) -> io::Error {
    if source.to_string() == CLIPBOARD_CHANGED {
        return source;
    }
    io::Error::new(source.kind(), ReadFailure { mime_type, generation, source })
}

pub(crate) fn check_generation(expected: Option<&str>, generation: &str) -> io::Result<()> {
    if expected.is_some_and(|expected| expected != generation) {
        return Err(io::Error::other(CLIPBOARD_CHANGED));
    }
    Ok(())
}

/// A cancellable reply. Dropping it stops pending preparation or pipe reads.
/// A source already sent to the compositor remains available until replacement
/// or shutdown; failure cleanup never clears another application's selection.
pub struct Request<T> {
    receiver: oneshot::Receiver<io::Result<T>>,
    control: Arc<Control>,
    wake: Arc<Inner>,
    finished: bool,
}

impl<T> Future for Request<T> {
    type Output = io::Result<T>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        match Pin::new(&mut self.receiver).poll(cx) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(reply) => {
                self.finished = true;
                Poll::Ready(reply.unwrap_or_else(|_| Err(unavailable())))
            },
        }
    }
}

impl<T> Drop for Request<T> {
    fn drop(&mut self) {
        if !self.finished {
            self.control.cancelled.store(true, Ordering::Release);
            // Failed requests can be dropped without ever entering the rich
            // request budget. Coalesce their maintenance wake-ups as well.
            if !self.wake.wake_pending.swap(true, Ordering::AcqRel) {
                let _ = self.wake.sender.send(Command::Wake);
            }
        }
    }
}

/// A command-only handle to a clipboard owned by the GUI toolkit.
#[derive(Clone)]
pub struct Client {
    pub(crate) inner: Arc<Inner>,
}

pub(crate) struct Inner {
    pub sender: Sender<Command>,
    pub display_key: usize,
    pub stopped: AtomicBool,
    pub ready: AtomicBool,
    pub wake_pending: AtomicBool,
    activation: Mutex<Option<WaylandWeak<XdgActivationV1>>>,
    sequence: AtomicU64,
    pending: Arc<AtomicUsize>,
    pub memory: Arc<AtomicUsize>,
    pub epoch: u64,
}

impl Inner {
    pub(crate) fn set_activation(&self, proxy: Option<WaylandWeak<XdgActivationV1>>) {
        *self.activation.lock().unwrap_or_else(|error| error.into_inner()) = proxy;
    }

    pub(crate) fn clear_activation(&self) {
        *self.activation.lock().unwrap_or_else(|error| error.into_inner()) = None;
    }
}

type Registry = Mutex<HashMap<usize, Weak<Inner>>>;

fn registry() -> &'static Registry {
    static REGISTRY: OnceLock<Registry> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(HashMap::new()))
}

impl Client {
    /// Finds the already-created clipboard for an observed Wayland display.
    ///
    /// `display_key` is only an opaque lookup key (the display pointer cast to
    /// `usize`); this function never dereferences it. An unknown, starting, or
    /// stopped owner returns `None`. This cannot connect to or keep a display
    /// alive. Obtain the key from the actual GUI window's display handle.
    pub fn for_display(display_key: usize) -> Option<Self> {
        let mut entries = registry().lock().unwrap_or_else(|error| error.into_inner());
        entries.retain(|_, entry| entry.strong_count() != 0);
        let inner = entries.get(&display_key)?.upgrade()?;
        (!inner.stopped.load(Ordering::Acquire) && inner.ready.load(Ordering::Acquire))
            .then_some(Self { inner })
    }

    pub(crate) fn new(display_key: usize, sender: Sender<Command>) -> Self {
        static NEXT_EPOCH: AtomicU64 = AtomicU64::new(1);
        let inner = Arc::new(Inner {
            sender,
            display_key,
            stopped: AtomicBool::new(false),
            ready: AtomicBool::new(false),
            wake_pending: AtomicBool::new(false),
            activation: Mutex::new(None),
            sequence: AtomicU64::new(1),
            pending: Arc::new(AtomicUsize::new(0)),
            memory: Arc::new(AtomicUsize::new(0)),
            epoch: NEXT_EPOCH.fetch_add(1, Ordering::Relaxed),
        });
        registry()
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .insert(display_key, Arc::downgrade(&inner));
        Self { inner }
    }

    pub(crate) fn stop(&self, display_key: usize) {
        self.inner.stopped.store(true, Ordering::Release);
        self.inner.clear_activation();
        let mut entries = registry().lock().unwrap_or_else(|error| error.into_inner());
        if entries
            .get(&display_key)
            .is_some_and(|entry| Weak::ptr_eq(entry, &Arc::downgrade(&self.inner)))
        {
            entries.remove(&display_key);
        }
    }

    /// Queues a launcher-supplied `xdg_activation_v1` token for a live Wayland
    /// surface on the same display owned by this client, then flushes without
    /// polling or opening another registry. Never stores raw handles or logs
    /// the token.
    pub fn activate_window(
        &self,
        window: &(impl HasDisplayHandle + HasWindowHandle + ?Sized),
        token: &str,
    ) -> bool {
        if !valid_activation_token(token)
            || self.inner.stopped.load(Ordering::Acquire)
            || !self.inner.ready.load(Ordering::Acquire)
        {
            return false;
        }
        let Ok(display_handle) = window.display_handle() else {
            return false;
        };
        let Ok(window_handle) = window.window_handle() else {
            return false;
        };
        let (RawDisplayHandle::Wayland(display), RawWindowHandle::Wayland(surface)) =
            (display_handle.as_raw(), window_handle.as_raw())
        else {
            return false;
        };
        if display.display.as_ptr() as usize != self.inner.display_key {
            return false;
        }
        let Some(activation) = self
            .inner
            .activation
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .as_ref()
            .and_then(|weak| weak.upgrade().ok())
        else {
            return false;
        };
        let Some(backend) = activation.backend().upgrade() else {
            return false;
        };
        let conn = Connection::from_backend(backend);
        // SAFETY: `surface` is borrowed from the live `WindowHandle<'_>` on
        // this stack frame and belongs to the verified matching `wl_display`.
        // `ObjectId::from_ptr` checks `wl_proxy_get_class` against `wl_surface`
        // without adopting or destroying the foreign proxy or modifying its
        // queue/listener. Both `wl_surface` and `conn` drop before return.
        let Ok(surface_id) = (unsafe {
            ObjectId::from_ptr(WlSurface::interface(), surface.surface.as_ptr().cast())
        }) else {
            return false;
        };
        let Ok(wl_surface) = WlSurface::from_id(&conn, surface_id) else {
            return false;
        };
        if activation
            .send_request(xdg_activation_v1::Request::Activate {
                token: token.to_owned(),
                surface: wl_surface,
            })
            .is_err()
        {
            return false;
        }
        match conn.flush() {
            Ok(()) => true,
            Err(WaylandError::Io(err)) => {
                matches!(err.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted)
            },
            Err(_) => false,
        }
    }

    /// Publishes a complete immutable offer. Success requires seeing this
    /// generation in the focused seat's resulting standard selection offer.
    /// Queueing a request or completing a display roundtrip is not success.
    pub fn write(&self, offer: Offer) -> Request<()> {
        self.write_with_exit_filter(offer, &[])
    }

    /// Publishes an offer whose listed MIME types are omitted at shutdown, so a
    /// clipboard manager can retain another representation. Only mixed offers
    /// are replaced, while this client still owns the focused seat's selection.
    pub fn write_with_exit_filter(&self, offer: Offer, omit: &[&str]) -> Request<()> {
        self.submit(|completion| match StoredOffer::new(offer, self.inner.memory.clone(), true) {
            Ok(offer) => {
                let exit_mime_types = exit_mime_types(&offer.data, omit);
                Some(Operation::Write { offer, exit_mime_types, completion })
            },
            Err(error) => {
                completion.finish(Err(error));
                None
            },
        })
    }

    /// Receives the first supported MIME in caller priority order. The offer
    /// identity is checked before selecting a MIME and when its pipe finishes.
    /// Empty preferences still observe the generation. Binary data stays exact.
    pub fn read(
        &self,
        mime_types: Vec<String>,
        generation: Option<String>,
    ) -> Request<ReadSnapshot> {
        self.submit(|completion| {
            match validate_types(&mime_types)
                .and_then(|()| validate_generation(generation.as_deref()))
            {
                Ok(()) => Some(Operation::Read { mime_types, generation, completion }),
                Err(error) => {
                    completion.finish(Err(error));
                    None
                },
            }
        })
    }

    fn submit<T>(&self, build: impl FnOnce(Completion<T>) -> Option<Operation>) -> Request<T> {
        let (sender, receiver) = oneshot::channel();
        let control = Arc::new(Control {
            cancelled: AtomicBool::new(false),
            deadline: Instant::now() + TIMEOUT,
        });
        let request = Request {
            receiver,
            control: control.clone(),
            wake: self.inner.clone(),
            finished: false,
        };
        let permit = Counter::reserve(self.inner.pending.clone(), 1, MAX_TRANSFERS);
        // The supported Rust 1.88 predates stable Atomic*::try_update.
        #[allow(deprecated)]
        let id = self
            .inner
            .sequence
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |value| value.checked_add(1));
        let mut completion = Completion { sender: Some(sender), control, permit: None, id: 0 };
        if self.inner.stopped.load(Ordering::Acquire) || !self.inner.ready.load(Ordering::Acquire) {
            completion.finish(Err(unavailable()));
        } else if let (Ok(permit), Ok(id)) = (permit, id) {
            completion.permit = Some(permit);
            completion.id = id;
            if let Some(operation) = build(completion) {
                let _ = self.inner.sender.send(Command::Rich(operation));
            }
        } else {
            completion.finish(Err(io::Error::other("too many pending clipboard requests")));
        }
        request
    }
}

pub(crate) struct Control {
    pub cancelled: AtomicBool,
    pub deadline: Instant,
}

impl Control {
    pub fn error(&self, now: Instant) -> Option<io::Error> {
        if self.cancelled.load(Ordering::Acquire) {
            Some(io::Error::new(io::ErrorKind::Interrupted, "clipboard request cancelled"))
        } else if now >= self.deadline {
            Some(io::Error::new(io::ErrorKind::TimedOut, "clipboard request timed out"))
        } else {
            None
        }
    }
}

pub(crate) struct Completion<T> {
    sender: Option<oneshot::Sender<io::Result<T>>>,
    pub control: Arc<Control>,
    permit: Option<Counter>,
    pub id: u64,
}

impl<T> Completion<T> {
    pub fn finish(mut self, result: io::Result<T>) {
        if let Some(sender) = self.sender.take() {
            let _ = sender.send(result);
        }
    }
}

pub(crate) enum Operation {
    Write {
        offer: Arc<StoredOffer>,
        exit_mime_types: Option<Vec<String>>,
        completion: Completion<()>,
    },
    Read {
        mime_types: Vec<String>,
        generation: Option<String>,
        completion: Completion<ReadSnapshot>,
    },
}

impl Operation {
    pub fn id(&self) -> u64 {
        match self {
            Self::Write { completion, .. } => completion.id,
            Self::Read { completion, .. } => completion.id,
        }
    }

    pub fn control(&self) -> &Control {
        match self {
            Self::Write { completion, .. } => &completion.control,
            Self::Read { completion, .. } => &completion.control,
        }
    }

    pub fn fail(self, error: io::Error) {
        match self {
            Self::Write { completion, .. } => completion.finish(Err(error)),
            Self::Read { completion, .. } => completion.finish(Err(error)),
        }
    }
}

fn exit_mime_types(offer: &Offer, omit: &[&str]) -> Option<Vec<String>> {
    let remaining: Vec<_> =
        offer.keys().filter(|mime| !omit.contains(&mime.as_str())).cloned().collect();
    (!remaining.is_empty() && remaining.len() < offer.len()).then_some(remaining)
}

pub(crate) struct StoredOffer {
    pub data: Offer,
    pub marker: Option<String>,
    _memory: Counter,
}

impl StoredOffer {
    pub fn new(data: Offer, memory: Arc<AtomicUsize>, receipt: bool) -> io::Result<Arc<Self>> {
        if data.is_empty() || data.len() + usize::from(receipt) > MAX_FORMATS {
            return Err(io::Error::other("too many clipboard MIME representations"));
        }
        let mut allocations = HashSet::new();
        let mut size = 0_usize;
        for (mime, bytes) in &data {
            validate_type(mime)?;
            if allocations.insert((bytes.as_ptr() as usize, bytes.len())) {
                size = size.checked_add(bytes.len()).ok_or_else(oversized)?;
            }
            if size > MAX_BYTES {
                return Err(oversized());
            }
        }
        let marker = if receipt { Some(marker()?) } else { None };
        let memory = Counter::reserve(memory, size, MAX_RETAINED_BYTES)?;
        Ok(Arc::new(Self { data, marker, _memory: memory }))
    }

    pub fn mime_types(&self) -> impl Iterator<Item = &str> {
        self.data.keys().map(String::as_str).chain(self.marker.as_deref())
    }

    pub fn bytes(&self, mime: &str) -> Option<Arc<[u8]>> {
        if self.marker.as_deref() == Some(mime) {
            Some(Arc::from([]))
        } else {
            self.data.get(mime).cloned()
        }
    }
}

pub(crate) struct Counter {
    used: Arc<AtomicUsize>,
    amount: usize,
}

impl Counter {
    pub fn reserve(used: Arc<AtomicUsize>, amount: usize, limit: usize) -> io::Result<Self> {
        let mut counter = Self { used, amount: 0 };
        counter.grow(amount, limit)?;
        Ok(counter)
    }

    pub fn grow(&mut self, amount: usize, limit: usize) -> io::Result<()> {
        // The supported Rust 1.88 predates stable Atomic*::try_update.
        #[allow(deprecated)]
        self.used
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |used| {
                used.checked_add(amount).filter(|total| *total <= limit)
            })
            .map_err(|_| io::Error::other("clipboard retention budget is exhausted"))?;
        self.amount += amount;
        Ok(())
    }
}

impl Drop for Counter {
    fn drop(&mut self) {
        self.used.fetch_sub(self.amount, Ordering::AcqRel);
    }
}

fn validate_types(types: &[String]) -> io::Result<()> {
    if types.len() > MAX_FORMATS {
        return Err(io::Error::other("invalid clipboard MIME preference count"));
    }
    for mime in types {
        // Office and Impress use spaces in these two names. Rejecting either
        // preference aborts the read before we can even try text or images.
        if matches!(
            mime.as_str(),
            "Art::GVML ClipFormat"
                | r#"application/x-openoffice-drawing;windows_formatname="Drawing Format""#
        ) {
            continue;
        }
        validate_type(mime)?;
    }
    Ok(())
}

fn validate_generation(generation: Option<&str>) -> io::Result<()> {
    if generation.is_some_and(|token| {
        token.is_empty()
            || token.len() > 128
            || token.bytes().any(|byte| !(b'!'..=b'~').contains(&byte))
    }) {
        return Err(io::Error::other("Invalid clipboard generation"));
    }
    Ok(())
}

fn valid_activation_token(token: &str) -> bool {
    (1..=MAX_ACTIVATION_TOKEN_BYTES).contains(&token.len())
        && token.bytes().all(|byte| byte.is_ascii_graphic())
}

fn validate_type(mime: &str) -> io::Result<()> {
    if mime.is_empty()
        || mime.len() > MAX_MIME_BYTES
        || !mime.is_ascii()
        || mime.bytes().any(|byte| byte <= b' ' || byte == 0x7f)
        || mime.starts_with(MARKER_PREFIX)
    {
        Err(io::Error::other("invalid or reserved clipboard MIME name"))
    } else {
        Ok(())
    }
}

fn marker() -> io::Result<String> {
    let mut bytes = [0_u8; 16];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    let mut marker = MARKER_PREFIX.to_owned();
    for byte in bytes {
        use std::fmt::Write;
        let _ = write!(marker, "{byte:02x}");
    }
    Ok(marker)
}

pub(crate) fn oversized() -> io::Error {
    io::Error::other("clipboard data exceeds 64 MiB")
}

pub(crate) fn unavailable() -> io::Error {
    io::Error::other("the GUI clipboard owner is unavailable")
}

#[cfg(test)]
mod tests {
    use super::*;
    use sctk::reexports::calloop::channel::{self, Channel};
    use std::task::Waker;

    fn key() -> usize {
        static NEXT: AtomicUsize = AtomicUsize::new(1);
        NEXT.fetch_add(1, Ordering::Relaxed)
    }

    fn ready_client() -> (usize, Client, Channel<Command>) {
        let key = key();
        let (sender, receiver) = channel::channel();
        let client = Client::new(key, sender);
        client.inner.ready.store(true, Ordering::Release);
        (key, client, receiver)
    }

    fn poll<T>(request: &mut Request<T>) -> Poll<io::Result<T>> {
        Pin::new(request).poll(&mut Context::from_waker(Waker::noop()))
    }

    fn offer(bytes: &[u8]) -> Offer {
        [("image/png".to_owned(), Arc::from(bytes))].into_iter().collect()
    }

    #[test]
    fn lookup_never_connects_and_stopped_command_clones_do_not_keep_owner_available() {
        let key = key();
        assert!(Client::for_display(key).is_none());
        let (sender, receiver) = channel::channel();
        let owner = Client::new(key, sender);
        assert!(Client::for_display(key).is_none(), "initialization is not ready");
        owner.inner.ready.store(true, Ordering::Release);
        let clone = Client::for_display(key).unwrap();
        let mut pending = clone.read(vec!["image/png".into()], None);
        assert!(poll(&mut pending).is_pending());
        owner.stop(key);
        assert!(Client::for_display(key).is_none());
        let mut rejected = clone.read(vec!["image/png".into()], None);
        assert!(matches!(poll(&mut rejected), Poll::Ready(Err(_))));
        // The owner worker dropping its command queue resolves pending replies.
        drop(receiver);
        assert!(matches!(poll(&mut pending), Poll::Ready(Err(_))));
    }

    #[test]
    fn an_old_owner_cannot_unregister_a_replacement_using_the_same_display_key() {
        let key = key();
        let (first_sender, _first_queue) = channel::channel();
        let (next_sender, _next_queue) = channel::channel();
        let first = Client::new(key, first_sender);
        let next = Client::new(key, next_sender);
        first.inner.ready.store(true, Ordering::Release);
        next.inner.ready.store(true, Ordering::Release);
        first.stop(key);
        let found = Client::for_display(key).unwrap();
        assert!(Arc::ptr_eq(&found.inner, &next.inner));
        assert!(first.inner.stopped.load(Ordering::Acquire));
        assert!(!next.inner.stopped.load(Ordering::Acquire));
        next.stop(key);
    }

    #[test]
    fn queueing_and_accepting_a_command_never_produces_a_write_receipt() {
        let (key, client, commands) = ready_client();
        let mut request = client.write(offer(&[0, 255, 17]));
        assert!(poll(&mut request).is_pending());
        let Command::Rich(operation) = commands.try_recv().unwrap() else { panic!() };
        assert!(poll(&mut request).is_pending());
        let Operation::Write { offer, completion, .. } = operation else { panic!() };
        let marker = offer.marker.as_ref().unwrap();
        assert!(marker.starts_with(MARKER_PREFIX));
        assert_eq!(marker.len(), MARKER_PREFIX.len() + 32);
        assert_eq!(offer.bytes("image/png").unwrap().as_ref(), [0, 255, 17]);
        completion.finish(Err(io::Error::new(io::ErrorKind::TimedOut, "no ownership receipt")));
        assert!(
            matches!(poll(&mut request), Poll::Ready(Err(error)) if error.kind() == io::ErrorKind::TimedOut)
        );
        // A failed receipt leaves the sent immutable offer available to serve.
        assert_eq!(offer.bytes("image/png").unwrap().as_ref(), [0, 255, 17]);
        client.stop(key);
    }

    #[test]
    fn cancelling_a_request_marks_queued_work_and_wakes_maintenance() {
        let (key, client, commands) = ready_client();
        let request = client.write(offer(b"first"));
        let Command::Rich(operation) = commands.try_recv().unwrap() else { panic!() };
        assert!(operation.control().error(Instant::now()).is_none());
        drop(request);
        assert!(matches!(commands.try_recv(), Ok(Command::Wake)));
        assert_eq!(
            operation.control().error(Instant::now()).unwrap().kind(),
            io::ErrorKind::Interrupted
        );
        drop(operation);
        assert_eq!(client.inner.pending.load(Ordering::Acquire), 0);
        assert_eq!(client.inner.memory.load(Ordering::Acquire), 0);
        client.stop(key);
    }

    #[test]
    fn dropping_rejected_requests_coalesces_maintenance_wakeups() {
        let (key, client, commands) = ready_client();
        for _ in 0..1_000 {
            drop(client.read(vec![String::new()], None));
        }
        assert!(matches!(commands.try_recv(), Ok(Command::Wake)));
        assert!(commands.try_recv().is_err());
        assert_eq!(client.inner.pending.load(Ordering::Acquire), 0);
        // The next maintenance pass rearms later cancellation wakeups.
        client.inner.wake_pending.store(false, Ordering::Release);
        drop(client.read(vec![String::new()], None));
        assert!(matches!(commands.try_recv(), Ok(Command::Wake)));
        assert!(commands.try_recv().is_err());
        client.stop(key);
    }

    #[test]
    fn office_preferences_keep_other_formats_readable() {
        let gvml = "Art::GVML ClipFormat";
        let drawing = r#"application/x-openoffice-drawing;windows_formatname="Drawing Format""#;
        assert!(validate_types(&[gvml.into(), drawing.into(), "image/png".into()]).is_ok());
        assert!(validate_types(&[drawing.into(), "bad mime".into()]).is_err());
        assert!(validate_types(&[format!("{drawing}\0")]).is_err());
        assert!(validate_type(gvml).is_err());
        assert!(validate_type(drawing).is_err());
    }

    #[test]
    fn invalid_mime_requests_fail_before_the_worker_sees_them() {
        let (key, client, commands) = ready_client();
        let mut invalid =
            client.write([(format!("{MARKER_PREFIX}forged"), Arc::from([1_u8]))].into());
        assert!(
            matches!(poll(&mut invalid), Poll::Ready(Err(error)) if error.to_string().contains("reserved"))
        );
        let mut empty = client.read(vec![String::new()], None);
        assert!(matches!(poll(&mut empty), Poll::Ready(Err(_))));
        let mut invalid = client.read(vec!["text/plain\0injected".into()], None);
        assert!(matches!(poll(&mut invalid), Poll::Ready(Err(_))));
        assert!(commands.try_recv().is_err());
        assert_eq!(client.inner.pending.load(Ordering::Acquire), 0);
        client.stop(key);
    }

    #[test]
    fn invalid_generation_requests_fail_before_the_worker_sees_them() {
        let (key, client, commands) = ready_client();
        for generation in [String::new(), "x".repeat(129), "bad token".into(), "日本語".into()] {
            let mut invalid = client.read(Vec::new(), Some(generation));
            assert!(
                matches!(poll(&mut invalid), Poll::Ready(Err(error)) if error.to_string() == "Invalid clipboard generation")
            );
        }
        assert!(commands.try_recv().is_err());
        client.stop(key);
    }

    #[test]
    fn owner_failures_before_mime_selection_have_no_read_failure_metadata() {
        let (key, client, commands) = ready_client();
        let mut request = client.read(vec!["text/plain".into(), "image/png".into()], None);
        let Command::Rich(operation) = commands.try_recv().unwrap() else { panic!() };
        operation.fail(io::Error::other("the clipboard owner is unavailable"));
        let Poll::Ready(Err(error)) = poll(&mut request) else {
            panic!("owner failure was not delivered")
        };
        assert_eq!(error.to_string(), "the clipboard owner is unavailable");
        assert!(error.get_ref().unwrap().downcast_ref::<ReadFailure>().is_none());
        client.stop(key);
    }

    #[test]
    fn changed_offer_aborts_without_mime_failure_metadata() {
        let original = "wayland:1:2:3";
        assert!(check_generation(None, original).is_ok());
        assert!(check_generation(Some(original), original).is_ok());
        for current in ["wayland:1:2:4", "wayland:1:2:0", "wayland:2:2:3"] {
            let error = check_generation(Some(original), current).unwrap_err();
            assert_eq!(error.to_string(), CLIPBOARD_CHANGED);
            let error = read_failure("text/plain".into(), current.into(), error);
            assert!(error.get_ref().unwrap().downcast_ref::<ReadFailure>().is_none());
        }
    }

    #[test]
    fn empty_preferences_still_request_and_return_the_offer_identity() {
        let (key, client, commands) = ready_client();
        let mut request = client.read(Vec::new(), Some("wayland:1:2:3".into()));
        let Command::Rich(Operation::Read { mime_types, generation, completion }) =
            commands.try_recv().unwrap()
        else {
            panic!()
        };
        assert!(mime_types.is_empty());
        assert_eq!(generation.as_deref(), Some("wayland:1:2:3"));
        completion.finish(Ok(ReadSnapshot { generation: "wayland:1:2:3".into(), data: None }));
        let Poll::Ready(Ok(snapshot)) = poll(&mut request) else { panic!() };
        assert_eq!(snapshot.generation, "wayland:1:2:3");
        assert!(snapshot.data.is_none());
        client.stop(key);
    }

    #[test]
    fn pending_request_limit_rejects_without_growing_the_command_queue() {
        let (key, client, commands) = ready_client();
        let mut requests: Vec<_> =
            (0..MAX_TRANSFERS).map(|_| client.read(vec!["image/png".into()], None)).collect();
        let mut overflow = client.read(vec!["image/png".into()], None);
        assert!(matches!(poll(&mut overflow), Poll::Ready(Err(_))));
        for request in &mut requests {
            assert!(poll(request).is_pending());
            let Command::Rich(operation) = commands.try_recv().unwrap() else { panic!() };
            operation.fail(io::Error::other("test owner stopped"));
            assert!(matches!(poll(request), Poll::Ready(Err(_))));
        }
        assert!(commands.try_recv().is_err());
        assert_eq!(client.inner.pending.load(Ordering::Acquire), 0);
        client.stop(key);
    }

    #[test]
    fn aliases_share_bytes_and_old_transfers_retain_their_own_generation() {
        let memory = Arc::new(AtomicUsize::new(0));
        let bytes: Arc<[u8]> = Arc::from([0_u8, 255, 128, 4]);
        let original = StoredOffer::new(
            [("image/png".into(), bytes.clone()), ("application/example".into(), bytes)].into(),
            memory.clone(),
            false,
        )
        .unwrap();
        assert_eq!(memory.load(Ordering::Acquire), 4);
        let serving_old_pipe = original.clone();
        let replacement = StoredOffer::new(offer(b"new"), memory.clone(), false).unwrap();
        drop(original);
        assert_eq!(memory.load(Ordering::Acquire), 7);
        assert_eq!(serving_old_pipe.bytes("image/png").unwrap().as_ref(), [0, 255, 128, 4]);
        assert_eq!(replacement.bytes("image/png").unwrap().as_ref(), b"new");
        drop(serving_old_pipe);
        assert_eq!(memory.load(Ordering::Acquire), 3);
        drop(replacement);
        assert_eq!(memory.load(Ordering::Acquire), 0);
    }

    #[test]
    fn exit_filter_only_replaces_mixed_offers_and_preserves_payloads() {
        let text = ["text/plain;charset=utf-8", "text/plain", "UTF8_STRING"];
        let mut mixed = offer(b"picture");
        let smiles: Arc<[u8]> = Arc::from(b"CCO".as_slice());
        for mime in text {
            mixed.insert(mime.into(), smiles.clone());
        }
        mixed.insert("image/svg+xml".into(), Arc::from(b"svg".as_slice()));
        assert_eq!(
            exit_mime_types(&mixed, &text),
            Some(vec!["image/png".into(), "image/svg+xml".into()])
        );
        assert_eq!(mixed["image/png"].as_ref(), b"picture");
        assert!(Arc::ptr_eq(&mixed["text/plain"], &smiles));
        assert_eq!(exit_mime_types(&mixed, &[]), None);
        assert_eq!(exit_mime_types(&offer(b"picture"), &text), None);
        let only_text = text.into_iter().map(|mime| (mime.into(), smiles.clone())).collect();
        assert_eq!(exit_mime_types(&only_text, &text), None);
        for mime in text {
            let mut one_alias = offer(b"picture");
            one_alias.insert(mime.into(), smiles.clone());
            assert_eq!(exit_mime_types(&one_alias, &text), Some(vec!["image/png".into()]));
        }
    }

    #[test]
    fn retained_memory_is_reserved_before_new_publication() {
        let memory = Arc::new(AtomicUsize::new(0));
        let occupied =
            Counter::reserve(memory.clone(), MAX_RETAINED_BYTES - 3, MAX_RETAINED_BYTES).unwrap();
        let current = StoredOffer::new(offer(b"old"), memory.clone(), false).unwrap();
        assert!(StoredOffer::new(offer(b"new"), memory.clone(), false).is_err());
        assert_eq!(current.bytes("image/png").unwrap().as_ref(), b"old");
        assert_eq!(memory.load(Ordering::Acquire), MAX_RETAINED_BYTES);
        drop(occupied);
        drop(current);
        assert_eq!(memory.load(Ordering::Acquire), 0);
    }

    #[test]
    fn the_private_receipt_counts_toward_the_offer_format_limit() {
        let memory = Arc::new(AtomicUsize::new(0));
        let bytes: Arc<[u8]> = Arc::from([1_u8]);
        let allowed: Offer = (0..MAX_FORMATS - 1)
            .map(|index| (format!("application/example-{index}"), bytes.clone()))
            .collect();
        let ready = StoredOffer::new(allowed.clone(), memory.clone(), true).unwrap();
        assert_eq!(ready.mime_types().count(), MAX_FORMATS);
        let mut too_many = allowed;
        too_many.insert("application/one-more".into(), bytes);
        assert!(StoredOffer::new(too_many, memory.clone(), true).is_err());
        assert_eq!(memory.load(Ordering::Acquire), 1);
    }

    struct UnavailableWindow;
    impl HasDisplayHandle for UnavailableWindow {
        fn display_handle(
            &self,
        ) -> Result<raw_window_handle::DisplayHandle<'_>, raw_window_handle::HandleError> {
            Err(raw_window_handle::HandleError::Unavailable)
        }
    }
    impl HasWindowHandle for UnavailableWindow {
        fn window_handle(
            &self,
        ) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
            Err(raw_window_handle::HandleError::Unavailable)
        }
    }

    struct X11Window;
    impl HasDisplayHandle for X11Window {
        fn display_handle(
            &self,
        ) -> Result<raw_window_handle::DisplayHandle<'_>, raw_window_handle::HandleError> {
            let raw = RawDisplayHandle::Xlib(raw_window_handle::XlibDisplayHandle::new(None, 0));
            Ok(unsafe { raw_window_handle::DisplayHandle::borrow_raw(raw) })
        }
    }
    impl HasWindowHandle for X11Window {
        fn window_handle(
            &self,
        ) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
            let raw = RawWindowHandle::Xlib(raw_window_handle::XlibWindowHandle::new(1));
            Ok(unsafe { raw_window_handle::WindowHandle::borrow_raw(raw) })
        }
    }

    struct BorrowedWaylandWindow<'a> {
        display: std::ptr::NonNull<std::ffi::c_void>,
        surface: std::ptr::NonNull<std::ffi::c_void>,
        _marker: std::marker::PhantomData<&'a ()>,
    }
    impl HasDisplayHandle for BorrowedWaylandWindow<'_> {
        fn display_handle(
            &self,
        ) -> Result<raw_window_handle::DisplayHandle<'_>, raw_window_handle::HandleError> {
            let raw = RawDisplayHandle::Wayland(raw_window_handle::WaylandDisplayHandle::new(
                self.display,
            ));
            Ok(unsafe { raw_window_handle::DisplayHandle::borrow_raw(raw) })
        }
    }
    impl HasWindowHandle for BorrowedWaylandWindow<'_> {
        fn window_handle(
            &self,
        ) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
            let raw =
                RawWindowHandle::Wayland(raw_window_handle::WaylandWindowHandle::new(self.surface));
            Ok(unsafe { raw_window_handle::WindowHandle::borrow_raw(raw) })
        }
    }

    #[derive(Default)]
    struct MockHost {
        compositor: Option<u32>,
    }
    impl
        sctk::reexports::client::Dispatch<
            sctk::reexports::client::protocol::wl_registry::WlRegistry,
            (),
        > for MockHost
    {
        fn event(
            state: &mut Self,
            _: &sctk::reexports::client::protocol::wl_registry::WlRegistry,
            event: sctk::reexports::client::protocol::wl_registry::Event,
            _: &(),
            _: &Connection,
            _: &sctk::reexports::client::QueueHandle<Self>,
        ) {
            if let sctk::reexports::client::protocol::wl_registry::Event::Global {
                name,
                interface,
                version,
            } = event
                && interface
                    == sctk::reexports::client::protocol::wl_compositor::WlCompositor::interface()
                        .name
                && version >= 1
            {
                state.compositor = Some(name);
            }
        }
    }
    impl
        sctk::reexports::client::Dispatch<
            sctk::reexports::client::protocol::wl_compositor::WlCompositor,
            (),
        > for MockHost
    {
        fn event(
            _: &mut Self,
            _: &sctk::reexports::client::protocol::wl_compositor::WlCompositor,
            _: <sctk::reexports::client::protocol::wl_compositor::WlCompositor as Proxy>::Event,
            _: &(),
            _: &Connection,
            _: &sctk::reexports::client::QueueHandle<Self>,
        ) {
        }
    }
    impl sctk::reexports::client::Dispatch<WlSurface, ()> for MockHost {
        fn event(
            _: &mut Self,
            _: &WlSurface,
            _: <WlSurface as Proxy>::Event,
            _: &(),
            _: &Connection,
            _: &sctk::reexports::client::QueueHandle<Self>,
        ) {
        }
    }

    #[derive(Default)]
    struct WireReport {
        registries: usize,
        activated: Vec<(String, u32)>,
        activation_destroyed: usize,
    }

    fn spawn_wire_server(
        mut stream: std::os::unix::net::UnixStream,
        globals: Vec<(u32, &'static str, u32)>,
    ) -> std::thread::JoinHandle<WireReport> {
        use std::io::Write;
        fn read_u32(bytes: &[u8], off: &mut usize) -> u32 {
            let val = u32::from_ne_bytes(bytes[*off..*off + 4].try_into().unwrap());
            *off += 4;
            val
        }
        fn read_str(bytes: &[u8], off: &mut usize) -> String {
            let len = read_u32(bytes, off) as usize;
            let text = String::from_utf8(bytes[*off..*off + len - 1].to_vec()).unwrap();
            *off += (len + 3) & !3;
            text
        }
        fn send(stream: &mut std::os::unix::net::UnixStream, obj: u32, op: u16, payload: &[u8]) {
            let word = (((8 + payload.len()) as u32) << 16) | u32::from(op);
            let _ = stream.write_all(&obj.to_ne_bytes());
            let _ = stream.write_all(&word.to_ne_bytes());
            let _ = stream.write_all(payload);
        }
        std::thread::spawn(move || {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
            let mut report = WireReport::default();
            let (mut regs, mut acts) = (HashSet::new(), HashSet::new());
            let mut header = [0_u8; 8];
            while stream.read_exact(&mut header).is_ok() {
                let obj = u32::from_ne_bytes(header[0..4].try_into().unwrap());
                let word = u32::from_ne_bytes(header[4..8].try_into().unwrap());
                let (size, op) = ((word >> 16) as usize, (word & 0xffff) as u16);
                let mut payload = vec![0_u8; size.saturating_sub(8)];
                if !payload.is_empty() && stream.read_exact(&mut payload).is_err() {
                    break;
                }
                let mut off = 0;
                if obj == 1 && op == 0 {
                    let cb = read_u32(&payload, &mut off);
                    send(&mut stream, cb, 0, &0_u32.to_ne_bytes());
                    send(&mut stream, 1, 1, &cb.to_ne_bytes());
                } else if obj == 1 && op == 1 {
                    let reg = read_u32(&payload, &mut off);
                    regs.insert(reg);
                    report.registries += 1;
                    for &(name, iface, ver) in &globals {
                        let mut ev = Vec::new();
                        ev.extend_from_slice(&name.to_ne_bytes());
                        ev.extend_from_slice(&((iface.len() + 1) as u32).to_ne_bytes());
                        ev.extend_from_slice(iface.as_bytes());
                        ev.push(0);
                        while ev.len() & 3 != 0 {
                            ev.push(0);
                        }
                        ev.extend_from_slice(&ver.to_ne_bytes());
                        send(&mut stream, reg, 0, &ev);
                    }
                } else if regs.contains(&obj) && op == 0 {
                    let _name = read_u32(&payload, &mut off);
                    let iface = read_str(&payload, &mut off);
                    let _ver = read_u32(&payload, &mut off);
                    let new_id = read_u32(&payload, &mut off);
                    if iface == "xdg_activation_v1" {
                        acts.insert(new_id);
                    }
                } else if acts.contains(&obj) && op == 2 {
                    let token = read_str(&payload, &mut off);
                    let surface = read_u32(&payload, &mut off);
                    report.activated.push((token, surface));
                } else if acts.contains(&obj) && op == 0 {
                    report.activation_destroyed += 1;
                    send(&mut stream, 1, 1, &obj.to_ne_bytes());
                }
            }
            report
        })
    }

    #[test]
    fn activation_rejects_invalid_tokens_and_non_wayland_handles() {
        let (key, client, _commands) = ready_client();
        for bad in ["", "has space", "a\nb", "a\0b", "日本語", &"x".repeat(257)] {
            assert!(!valid_activation_token(bad));
        }
        assert!(valid_activation_token("sway-token-0123"));
        assert!(!client.activate_window(&UnavailableWindow, "sway-token-0123"));
        assert!(!client.activate_window(&X11Window, "sway-token-0123"));
        client.stop(key);
        assert!(!client.activate_window(&UnavailableWindow, "sway-token-0123"));
    }

    fn with_wire_clipboard(
        globals: Vec<(u32, &'static str, u32)>,
        run: impl FnOnce(&Client, &BorrowedWaylandWindow<'_>, &WlSurface, crate::Clipboard),
    ) -> Option<WireReport> {
        let (client_sock, server_sock) = std::os::unix::net::UnixStream::pair().unwrap();
        let server = spawn_wire_server(server_sock, globals);
        let conn = match Connection::from_socket(client_sock) {
            Ok(conn) => conn,
            Err(sctk::reexports::client::ConnectError::NoWaylandLib) => return None,
            Err(err) => panic!("unexpected Wayland test connection failure: {err}"),
        };
        let mut host_queue = conn.new_event_queue::<MockHost>();
        let qh = host_queue.handle();
        let registry = conn.display().get_registry(&qh, ());
        let mut host = MockHost::default();
        host_queue.roundtrip(&mut host).unwrap();
        let comp: sctk::reexports::client::protocol::wl_compositor::WlCompositor =
            registry.bind(host.compositor.unwrap(), 1, &qh, ());
        let surface = comp.create_surface(&qh, ());
        conn.flush().unwrap();

        let display_ptr = conn.backend().display_ptr();
        let display_key = display_ptr as usize;
        let clipboard = unsafe { crate::Clipboard::new(display_ptr.cast()) };
        let deadline = Instant::now() + Duration::from_secs(2);
        let client = loop {
            if let Some(client) = Client::for_display(display_key) {
                break client;
            }
            assert!(Instant::now() < deadline, "clipboard worker did not become ready");
            std::thread::sleep(Duration::from_millis(5));
        };

        let window = BorrowedWaylandWindow {
            display: std::ptr::NonNull::new(display_ptr.cast()).unwrap(),
            surface: std::ptr::NonNull::new(surface.id().as_ptr().cast()).unwrap(),
            _marker: std::marker::PhantomData,
        };
        run(&client, &window, &surface, clipboard);
        assert!(Client::for_display(display_key).is_none());

        drop(surface);
        drop(host_queue);
        drop(conn);
        Some(server.join().unwrap())
    }

    #[test]
    fn activation_uses_worker_global_once_and_cleans_up_on_owner_stop() {
        let mut surface_id = 0;
        let Some(report) = with_wire_clipboard(
            vec![
                (1, "wl_compositor", 4),
                (2, "wl_data_device_manager", 3),
                (3, "xdg_activation_v1", 1),
            ],
            |client, window, surface, clipboard| {
                surface_id = surface.id().protocol_id();
                assert!(client.activate_window(window, "sway-token-1234"));
                assert!(surface.is_alive());
                let (other_key, other_client, _other_commands) = ready_client();
                let weak = client.inner.activation.lock().unwrap().clone();
                other_client.inner.set_activation(weak);
                assert_ne!(other_key, window.display.as_ptr() as usize);
                assert!(!other_client.activate_window(window, "sway-token-wrong"));
                other_client.stop(other_key);
                drop(clipboard);
                assert!(!client.activate_window(window, "sway-token-after-stop"));
            },
        ) else {
            return;
        };
        assert_eq!(report.registries, 2);
        assert_eq!(report.activated, vec![("sway-token-1234".into(), surface_id)]);
        assert_eq!(report.activation_destroyed, 1);
    }

    #[test]
    fn missing_xdg_activation_global_keeps_clipboard_ready_and_returns_false() {
        let Some(report) = with_wire_clipboard(
            vec![(1, "wl_compositor", 4), (2, "wl_data_device_manager", 3)],
            |client, window, _surface, clipboard| {
                assert!(!client.activate_window(window, "sway-token-missing"));
                drop(clipboard);
            },
        ) else {
            return;
        };
        assert_eq!(report.registries, 2);
        assert!(report.activated.is_empty());
        assert_eq!(report.activation_destroyed, 0);
    }
}
