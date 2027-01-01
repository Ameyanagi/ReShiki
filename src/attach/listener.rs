//! The window's side of live attach, which serves MCP for one agent at a time.
//!
//! Each connection is accepted, its peer and key proof checked, then served
//! over the local connection.
use super::{Stream, endpoint, proof};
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
#[cfg(windows)]
use reshiki_windows::desktop::attach::{Listener, Stopper};
#[cfg(unix)]
use rustix::event::{PollFd, PollFlags, poll};
#[cfg(unix)]
use std::os::unix::net::UnixListener;
use std::{
    io,
    net::Shutdown,
    sync::{Arc, Mutex, PoisonError, Weak},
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

/// One app-wide listener, like the app's agent channel. Each start after
/// shutdown publishes a new instance, key and connection state.
static SERVICE: Mutex<Option<Service>> = Mutex::new(None);

#[cfg(not(test))]
pub(crate) fn start(title: &str) -> io::Result<()> {
    let mut service = SERVICE.lock().unwrap_or_else(PoisonError::into_inner);
    if service.is_none() {
        let sender = agent::sender().ok_or_else(|| io::Error::other("no agent channel"))?;
        let window = endpoint::Window::open(&endpoint::folder()?, title)?;
        *service = Some(serve(window, sender)?);
    }
    Ok(())
}

pub(crate) fn enabled() -> bool {
    SERVICE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .is_some()
}

pub(crate) fn shutdown() {
    SERVICE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take();
}

pub(crate) struct Service {
    // Dropping the wake guard interrupts accept. Only this owner keeps the
    // endpoint published, even while a worker is winding down.
    #[cfg(unix)]
    _wake: Stream,
    #[cfg(windows)]
    _wake: Stopper,
    _window: endpoint::Window,
    state: Arc<Mutex<State>>,
}

#[derive(Default)]
struct State {
    stopped: bool,
    active: Option<Arc<CompositeStore>>,
    // Includes peers still in the handshake and blocked readers/writers.
    sockets: Vec<Weak<Stream>>,
}

impl Drop for Service {
    fn drop(&mut self) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.stopped = true;
        if let Some(store) = state.active.take() {
            store.disconnect_soon();
        }
        for socket in state.sockets.iter().filter_map(Weak::upgrade) {
            let _ = socket.shutdown(Shutdown::Both);
        }
    }
}

pub(crate) fn serve(
    window: endpoint::Window,
    sender: mpsc::Sender<Envelope>,
) -> io::Result<Service> {
    #[cfg(unix)]
    let (listener, wake) = {
        let (wake, stop) = Stream::pair()?;
        let listener = window.listener.try_clone()?;
        listener.set_nonblocking(true)?;
        ((listener, stop), wake)
    };
    #[cfg(windows)]
    let (window, listener, wake) = {
        let mut window = window;
        let listener = window
            .listener
            .take()
            .ok_or_else(|| io::Error::other("missing listener"))?;
        let wake = listener.stopper();
        (window, listener, wake)
    };
    let (instance, key) = (window.instance.clone(), window.key);
    let state = Arc::new(Mutex::new(State::default()));
    let service = Service {
        _wake: wake,
        _window: window,
        state: Arc::clone(&state),
    };
    thread::Builder::new()
        .name("reshiki-attach".into())
        .spawn(move || listen(listener, instance, key, sender, state))?;
    Ok(service)
}

/// A slow handshake runs separately and cannot block the next one or shutdown.
fn listen(
    #[cfg(unix)] (listener, stop): (UnixListener, Stream),
    #[cfg(windows)] mut listener: Listener,
    instance: String,
    key: [u8; endpoint::KEY_BYTES],
    sender: mpsc::Sender<Envelope>,
    state: Arc<Mutex<State>>,
) {
    #[cfg(unix)]
    let mut fds = [
        PollFd::new(&listener, PollFlags::IN),
        PollFd::new(&stop, PollFlags::IN),
    ];
    loop {
        #[cfg(unix)]
        let socket = {
            match poll(&mut fds, None) {
                Err(rustix::io::Errno::INTR) => continue,
                Err(_) => break,
                Ok(_) => {}
            }
            let [ready, wake] = &fds;
            if !wake.revents().is_empty() || !ready.revents().contains(PollFlags::IN) {
                break;
            }
            let Ok((socket, _)) = listener.accept() else {
                continue;
            };
            if socket.set_nonblocking(false).is_err() {
                continue;
            }
            socket
        };
        #[cfg(windows)]
        let socket = match listener.accept() {
            Ok(socket) => socket,
            Err(error) if error.kind() == io::ErrorKind::ConnectionAborted => break,
            Err(_) => {
                thread::sleep(Duration::from_millis(50));
                continue;
            }
        };
        let stream = Arc::new(socket);
        {
            let mut shared = state.lock().unwrap_or_else(PoisonError::into_inner);
            if shared.stopped {
                break;
            }
            shared.sockets.retain(|socket| socket.strong_count() != 0);
            shared.sockets.push(Arc::downgrade(&stream));
        }
        let (instance, sender, state) = (instance.clone(), sender.clone(), Arc::clone(&state));
        let _ = thread::Builder::new()
            .name("reshiki-attach-connection".into())
            .spawn(move || connection(&stream, &instance, &key, &sender, &state));
    }
}

fn connection(
    stream: &Stream,
    instance: &str,
    key: &[u8; endpoint::KEY_BYTES],
    sender: &mpsc::Sender<Envelope>,
    state: &Mutex<State>,
) {
    #[cfg(unix)]
    if endpoint::check_peer(stream).is_err() {
        return;
    }
    if proof::accept(stream, instance, key).is_err() {
        return;
    }
    // Register before admitting the bridge or notifying the app. Shutdown
    // either wins here or revokes this store. Never wait on the app or the
    // socket while holding the lock.
    let store = {
        let mut shared = state.lock().unwrap_or_else(PoisonError::into_inner);
        if shared.stopped {
            return;
        }
        if shared.active.is_some() {
            drop(shared);
            let _ = proof::admit(stream, Some(ANOTHER_AGENT));
            return;
        }
        let store = agent::connect(sender.clone());
        shared.active = Some(Arc::clone(&store));
        store
    };
    let opened = Opened {
        sender,
        state,
        store,
    };
    if proof::admit(stream, None).is_err() {
        return;
    }
    agent::opened(sender, &opened.store);
    if !opened.store.is_disconnected() {
        mcp(stream, &opened.store);
    }
}

/// Ends the agent's access and frees the slot however the connection ends.
struct Opened<'a> {
    sender: &'a mpsc::Sender<Envelope>,
    state: &'a Mutex<State>,
    store: Arc<CompositeStore>,
}

impl Drop for Opened<'_> {
    fn drop(&mut self) {
        agent::close(self.sender, &self.store);
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .active = None;
    }
}

/// Serves MCP until either side closes, or the app disconnects the agent.
///
/// A disconnect in the app revokes the agent at once and closes the socket.
/// When the agent ends its input instead, the requests it already sent
/// finish normally, edits and receipts alike, each within its own deadline;
/// its access ends once their replies have gone out. Nothing new is read
/// after the end of its input.
fn mcp(stream: &Stream, store: &Arc<CompositeStore>) {
    let (Ok(reader), Ok(writer)) = (stream.try_clone(), stream.try_clone()) else {
        return;
    };
    #[cfg(windows)]
    let reader = super::pipe::Reader::new(reader);
    let Ok(runtime) = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("reshiki-attach-mcp")
        .enable_all()
        .build()
    else {
        return;
    };
    let host = HeadlessHost::attached(CURRENT_VERSION, Arc::clone(store))
        .with_naming(Arc::new(reshiki::naming::AgentNaming));
    #[cfg(feature = "xtb")]
    let host = host.with_calculations(Arc::new(reshiki::xtb_agent::AgentCalculations));
    let host = Arc::new(host);
    let serving = server::serve(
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
    );
    // Socket shutdown alone looks like the bridge ending its input. A local
    // disconnect must also stop serving so the host cancels outstanding work
    // immediately, even if the reader is already holding a half-close.
    let finished = runtime.block_on(async {
        tokio::select! {
            () = async {
                while !store.is_disconnected() {
                    tokio::time::sleep(WATCH).await;
                }
            } => None,
            result = serving => result.ok(),
        }
    });
    if let Some(finished) = finished {
        finished.writer.wait(REPLY_GRACE);
    }
    let _ = stream.shutdown(Shutdown::Both);
    // Calls still running end with the connection.
    runtime.block_on(async {
        let _ = tokio::time::timeout(Duration::from_secs(1), host.drained()).await;
    });
    runtime.shutdown_timeout(Duration::from_millis(500));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        attach::tests::private_folder,
        launch::attach::{connect, finish_input, input},
    };
    use reshiki_agent::ops::live::Consent;
    use serde_json::json;
    use std::io::{BufRead, BufReader, Write};
    use tokio::time::timeout;

    #[tokio::test]
    async fn forced_disconnect_cancels_a_pending_call_and_releases_its_connection() {
        let bound = Duration::from_secs(3);
        for shutdown in [false, true] {
            let folder = private_folder();
            let window = endpoint::Window::open(folder.path(), "ReShiki").unwrap();
            let (sender, mut receiver) = mpsc::channel(8);
            let mut service = Some(serve(window, sender).unwrap());
            let peer = connect(folder.path(), None).unwrap();
            peer.set_read_timeout(Some(bound)).unwrap();
            let init = json!({"jsonrpc":"2.0", "id":1, "method":"initialize", "params":{
                "protocolVersion":"2025-11-25", "capabilities":{},
                "clientInfo":{"name":"test", "version":"1"},
            }});
            writeln!(input(&peer), "{init}").unwrap();
            let mut reply = String::new();
            BufReader::new(&peer).read_line(&mut reply).unwrap();
            assert!(reply.contains("\"result\""), "{reply}");
            let ready = json!({"jsonrpc":"2.0", "method":"notifications/initialized"});
            let list = json!({"jsonrpc":"2.0", "id":2, "method":"tools/call",
                "params":{"name":"document_list","arguments":{}},
            });
            writeln!(input(&peer), "{ready}\n{list}").unwrap();
            if !shutdown {
                // A prior input half-close must not mask a local disconnect.
                finish_input(&peer).unwrap();
            }
            // Hold the Connected, Named and Consent envelopes. Keeping the
            // consent ticket alive blocks this real host call until cancelled.
            let _held = timeout(bound, async {
                let mut held = Vec::new();
                for _ in 0..3 {
                    held.push(receiver.recv().await.unwrap());
                }
                held
            })
            .await
            .unwrap();
            let store = service
                .as_ref()
                .unwrap()
                .state
                .lock()
                .unwrap()
                .active
                .clone()
                .unwrap();
            assert_eq!(store.consent(), Consent::Pending);
            assert_eq!(
                connect(folder.path(), None).unwrap_err().message,
                ANOTHER_AGENT
            );
            if shutdown {
                drop(service.take());
            } else {
                store.disconnect_soon();
            }
            let old = Arc::downgrade(&store);
            drop(store);
            // The worker, blocking consent call and both framing threads
            // release their store. A socket close alone cannot satisfy this.
            timeout(bound, async {
                while old.upgrade().is_some() {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .unwrap();
            if !shutdown {
                assert!(connect(folder.path(), None).is_ok());
            }
        }
    }
}
