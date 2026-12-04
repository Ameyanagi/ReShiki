//! The window's side of live attach, which serves MCP for one agent at a time.
//!
//! Each connection is accepted, its peer and key proof checked, then served
//! over the socket.
use super::{endpoint, proof};
use crate::app::agent::{self, Envelope};
use reshiki::updates::CURRENT_VERSION;
use reshiki_agent::{
    access::GrantSummary,
    ops::{headless::HeadlessHost, host::ToolHost, live::CompositeStore, wire::Principal},
};
use reshiki_mcp::{
    framing::Limits,
    log::Log,
    server::{self, Identity},
};
use std::{
    io,
    net::Shutdown,
    os::unix::net::UnixStream,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};
use tokio::sync::mpsc;

/// How often a connection checks whether the app disconnected it.
const WATCH: Duration = Duration::from_millis(250);
/// How long the last replies get to go out once serving ends.
const REPLY_GRACE: Duration = Duration::from_secs(1);
/// What a second agent hears while one is connected.
pub(crate) const ANOTHER_AGENT: &str = "Another agent is connected to this ReShiki window";

/// Publishes this window's endpoint and serves it on a thread of its own for
/// as long as the app runs.
#[cfg_attr(test, expect(dead_code, reason = "Tests serve a window of their own"))]
pub(crate) fn start(title: &str) -> io::Result<()> {
    let sender = agent::sender().ok_or_else(|| io::Error::other("no agent channel"))?;
    let window = endpoint::Window::open(&endpoint::folder()?, title)?;
    thread::Builder::new()
        .name("reshiki-attach".into())
        .spawn(move || serve(window, sender))?;
    Ok(())
}

/// Accepts connections until the listener fails. Each one gets a thread, so a
/// slow handshake never holds up the next.
pub(crate) fn serve(window: endpoint::Window, sender: mpsc::Sender<Envelope>) {
    let window = Arc::new(window);
    let connected = Arc::new(AtomicBool::new(false));
    for stream in window.listener.incoming() {
        let Ok(stream) = stream else {
            continue;
        };
        let (window, sender, connected) =
            (Arc::clone(&window), sender.clone(), Arc::clone(&connected));
        let _ = thread::Builder::new()
            .name("reshiki-attach-connection".into())
            .spawn(move || connection(&stream, &window, &sender, &connected));
    }
}

fn connection(
    stream: &UnixStream,
    window: &endpoint::Window,
    sender: &mpsc::Sender<Envelope>,
    connected: &AtomicBool,
) {
    if endpoint::check_peer(stream).is_err()
        || proof::accept(stream, &window.instance, &window.key).is_err()
    {
        return;
    }
    // One agent per window.
    if connected.swap(true, Ordering::AcqRel) {
        let _ = proof::admit(stream, Some(ANOTHER_AGENT));
        return;
    }
    let _slot = Slot(connected);
    if proof::admit(stream, None).is_err() {
        return;
    }
    let opened = Opened {
        sender,
        store: agent::open(sender),
    };
    mcp(stream, &opened.store);
}

/// Frees the window's one agent slot however the connection ends.
struct Slot<'a>(&'a AtomicBool);

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// Ends the agent's access and tells the app, however the connection ends.
struct Opened<'a> {
    sender: &'a mpsc::Sender<Envelope>,
    store: Arc<CompositeStore>,
}

impl Drop for Opened<'_> {
    fn drop(&mut self) {
        agent::close(self.sender, &self.store);
    }
}

/// Stops the watcher however serving ends, a panic included.
struct Done(Arc<AtomicBool>);

impl Drop for Done {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

/// Serves MCP until either side closes, or the app disconnects the agent.
///
/// A disconnect in the app revokes the agent at once and closes the socket.
/// When the agent ends its input instead, the requests it already sent
/// finish normally, edits and receipts alike, each within its own deadline;
/// its access ends once their replies have gone out. Nothing new is read
/// after the end of its input.
fn mcp(stream: &UnixStream, store: &Arc<CompositeStore>) {
    let (Ok(reader), Ok(writer), Ok(watched)) =
        (stream.try_clone(), stream.try_clone(), stream.try_clone())
    else {
        return;
    };
    let Ok(runtime) = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("reshiki-attach-mcp")
        .enable_all()
        .build()
    else {
        return;
    };
    let done = Arc::new(AtomicBool::new(false));
    // Only a disconnect in the app closes the socket while serving.
    let watcher = {
        let (store, done) = (Arc::clone(store), Arc::clone(&done));
        thread::Builder::new()
            .name("reshiki-attach-watch".into())
            .spawn(move || {
                while !done.load(Ordering::Acquire) {
                    if store.is_disconnected() {
                        let _ = watched.shutdown(Shutdown::Both);
                        return;
                    }
                    thread::sleep(WATCH);
                }
            })
    };
    let Ok(watcher) = watcher else {
        return;
    };
    let stop = Done(done);
    let host = HeadlessHost::attached(CURRENT_VERSION, Arc::clone(store))
        .with_naming(Arc::new(reshiki::naming::AgentNaming));
    #[cfg(feature = "xtb")]
    let host = host.with_calculations(Arc::new(reshiki::xtb_agent::AgentCalculations));
    let host = Arc::new(host);
    let finished = runtime.block_on(server::serve(
        Arc::clone(&host),
        Principal::local(),
        reader,
        move || writer,
        Identity {
            app_version: CURRENT_VERSION.into(),
            grants: GrantSummary {
                read: Vec::new(),
                write: Vec::new(),
            },
        },
        Limits::default(),
        Log::silent(),
    ));
    // Replies already queued go out first, within a bounded wait.
    if let Ok(finished) = finished {
        finished.writer.wait(REPLY_GRACE);
    }
    let _ = stream.shutdown(Shutdown::Both);
    // Calls still running end with the connection.
    runtime.block_on(async {
        let _ = tokio::time::timeout(Duration::from_secs(1), host.drained()).await;
    });
    runtime.shutdown_timeout(Duration::from_millis(500));
    drop(stop);
    let _ = watcher.join();
}
