//! Answers attached agents' requests on the UI thread.
//!
//! Every connection's [`LiveStore`] sends its requests through one bounded
//! app-wide channel. [`install`] creates it at startup and the subscription
//! takes its receiver once, so `update` answers each request as
//! `Message::Agent` before tab routing and modal gates.
//!
//! An edit runs the commit path in order: authorize the tab and any live
//! source, replay a stored receipt, the Busy gates, then the revision and
//! label generation. Only then does it claim its ticket. It lands as one Undo
//! step named [`OPERATION`], and its receipt is stored and answered in the
//! same step, before the routed tail (labels, autosave, accessibility). A
//! panic while it lands restores the drawing as it was and stores nothing, so
//! a retry can never apply it twice.
use super::{
    App, Message,
    document_tab::{DocumentTab, TabId},
    event_slot::{self, Slot},
    tagged,
};
use iced::{Subscription, Task};
use reshiki::{
    atom_labels::refresh::Refresh,
    document::{Document, History},
    transaction::Reconciled,
};
use reshiki_agent::ops::{
    budget,
    error::{ErrorKind, OpError},
    live::{
        CompositeStore, Consent, LiveTabs, SnapshotScope, TabListing,
        ticket::{self, Ticket},
    },
    policy::{Access, HandleKind, LiveGrant, TabKey, unknown_document},
    result::ToolResult,
    session::KEY_REUSED,
    store::{Applied, Change, Edit, IdempotencyKey, Req, Selected, Snapshot},
    wire::{Principal, Revision},
};
use std::{
    collections::VecDeque,
    fmt,
    panic::{self, AssertUnwindSafe},
    sync::{Arc, Mutex, OnceLock, PoisonError, Weak},
    time::{Duration, Instant},
};
use tokio::sync::mpsc;

/// Requests in flight across all connections.
const QUEUE: usize = 32;
/// Receipts a tab keeps for each connection.
const RECEIPTS: usize = 64;
/// Receipts a tab keeps in all, and their total size; the newest is always
/// kept, however large.
const RECEIPTS_PER_TAB: usize = 256;
const RECEIPT_BYTES: usize = 4 << 20;
/// The Undo step's name for an agent edit.
pub(super) const OPERATION: &str = "Agent edit";
/// How long the banner ignores clicks after it appears, so a click meant for
/// something else cannot answer it.
const ACTIVATION: Duration = Duration::from_millis(500);
/// The first Busy wait; each Busy answer in a row doubles it up to the cap.
const BUSY_FIRST: Duration = Duration::from_millis(250);
const BUSY_CAP: Duration = Duration::from_secs(4);

static SENDER: OnceLock<mpsc::Sender<Envelope>> = OnceLock::new();
static RECEIVER: Slot<mpsc::Receiver<Envelope>> = Slot::new();

/// Creates the app-wide channel once, before the first subscription runs.
pub(super) fn install() {
    SENDER.get_or_init(|| {
        let (sender, receiver) = mpsc::channel(QUEUE);
        RECEIVER.install(receiver);
        sender
    });
}

pub(super) fn subscription() -> Subscription<Message> {
    event_slot::subscription(&RECEIVER, QUEUE, |envelope| {
        Message::Agent(Action::Request(envelope))
    })
}

/// A new connection's store, whose requests reach this window.
pub(crate) fn connect(sender: mpsc::Sender<Envelope>) -> Arc<CompositeStore> {
    Arc::new_cyclic(|store| {
        CompositeStore::new(Arc::new(LiveStore {
            sender,
            store: store.clone(),
        }))
    })
}

/// The app-wide sender, for [`opened`].
#[cfg(all(not(test), any(windows, target_os = "macos", target_os = "linux")))]
pub(crate) fn sender() -> Option<mpsc::Sender<Envelope>> {
    SENDER.get().cloned()
}

/// Announce a connection before its first request. The listener already
/// holds the store so shutdown can revoke it even while this send waits.
#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
pub(crate) fn opened(sender: &mpsc::Sender<Envelope>, store: &Arc<CompositeStore>) {
    let _ = sender.blocking_send(Envelope::new(Arc::downgrade(store), Request::Connected));
}

/// The connection's transport ended: its access ends at once, and the app
/// forgets it. Called outside any async runtime.
#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
pub(crate) fn close(sender: &mpsc::Sender<Envelope>, store: &Arc<CompositeStore>) {
    store.disconnect_soon();
    let _ = sender.blocking_send(Envelope::new(Arc::downgrade(store), Request::Closed));
}

#[derive(Debug, Clone)]
pub enum Action {
    /// A request from a connection's store.
    Request(Envelope),
    /// The user's answer to a connection's prompt: `None` denies; `all`
    /// shares every tab open now, otherwise the tab in front.
    #[cfg_attr(not(test), expect(dead_code, reason = "The access banner answers"))]
    Answer {
        connection: Principal,
        access: Option<Access>,
        all: bool,
    },
    /// The banner's answer to the prompt it shows: `None` denies. Clicks in
    /// the first moments after the banner appears are ignored.
    Banner(Option<Access>),
    /// The banner's scope, from the arrow keys: every tab open now, or the
    /// tab in front.
    Scope(Sharing),
    /// The banner's scope, picked from its menu with the pointer.
    PickScope(Sharing),
    /// Opens or closes the access list under the status-bar pill.
    Pill,
    /// Closes the access list and returns to the drawing: Escape.
    ClosePopover,
    /// Hides the access list after a click elsewhere, which keeps its focus.
    HidePopover,
    /// The banner's buttons take clicks from now on.
    Armed,
    /// Ends one tab's grant on a connection.
    Revoke(Principal, TabId),
    /// Ends a connection's access to every tab and its scratch drawings.
    Disconnect(Principal),
    /// Settings › Agents: opens the attach endpoint, or closes it and ends
    /// every connection, its grants and its prompt.
    #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
    AllowConnections(bool),
}

/// One request, taken once by `update`. Messages are cloned, so it is shared;
/// the ticket inside decides who answers.
#[derive(Clone)]
pub struct Envelope(Arc<Mutex<Option<Sent>>>);

type Sent = (Weak<CompositeStore>, Request);

impl fmt::Debug for Envelope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Envelope")
    }
}

impl Envelope {
    fn new(store: Weak<CompositeStore>, request: Request) -> Self {
        Self(Arc::new(Mutex::new(Some((store, request)))))
    }

    fn open(&self) -> Option<(Arc<CompositeStore>, Request)> {
        let (store, request) = self
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()?;
        Some((store.upgrade()?, request))
    }
}

#[expect(
    clippy::large_enum_variant,
    reason = "one request is built per call and moved to the UI thread once"
)]
pub(crate) enum Request {
    /// A transport authenticated this connection.
    #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
    Connected,
    /// The connection's transport ended.
    #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
    Closed,
    /// The client gave its name.
    Named,
    Consent(Ticket<()>),
    List(Vec<LiveGrant>, Ticket<Vec<TabListing>>),
    Snapshot {
        req: Req,
        grant: LiveGrant,
        scope: Scope,
        max: usize,
        ticket: Ticket<Selected>,
    },
    Receipt {
        req: Req,
        grant: LiveGrant,
        key: IdempotencyKey,
        ticket: Ticket<Option<Arc<ToolResult>>>,
    },
    Commit {
        req: Req,
        grant: LiveGrant,
        change: Change,
        ticket: Ticket<Arc<ToolResult>>,
    },
}

/// [`SnapshotScope`] with its IDs owned, to cross to the UI thread.
pub(crate) enum Scope {
    Drawing,
    Inspect(Vec<u64>),
    Selection,
}

/// A connection's side of the channel: each call waits for the UI thread
/// under its request's deadline and cancellation.
struct LiveStore {
    sender: mpsc::Sender<Envelope>,
    store: Weak<CompositeStore>,
}

impl LiveStore {
    fn call<T>(&self, req: &Req, request: impl FnOnce(Ticket<T>) -> Request) -> Result<T, OpError> {
        ticket::call(&self.sender, &req.cancel, req.deadline, |ticket| {
            Envelope::new(self.store.clone(), request(ticket))
        })
    }
}

impl LiveTabs for LiveStore {
    fn consent(&self, req: &Req) -> Result<(), OpError> {
        self.call(req, Request::Consent)
    }

    /// Never blocks: it runs on the connection's async runtime, and a lost
    /// notice only delays the name until the next request.
    fn named(&self) {
        let _ = self
            .sender
            .try_send(Envelope::new(self.store.clone(), Request::Named));
    }

    fn list(&self, req: &Req, grants: &[LiveGrant]) -> Result<Vec<TabListing>, OpError> {
        self.call(req, |ticket| Request::List(grants.to_vec(), ticket))
    }

    fn snapshot(
        &self,
        req: &Req,
        grant: &LiveGrant,
        scope: SnapshotScope<'_>,
        max: usize,
    ) -> Result<Selected, OpError> {
        let scope = match scope {
            SnapshotScope::Drawing => Scope::Drawing,
            SnapshotScope::Inspect(ids) => Scope::Inspect(ids.iter().map(|id| id.0).collect()),
            SnapshotScope::Selection => Scope::Selection,
        };
        self.call(req, |ticket| Request::Snapshot {
            req: req.clone(),
            grant: grant.clone(),
            scope,
            max,
            ticket,
        })
    }

    fn receipt(
        &self,
        req: &Req,
        grant: &LiveGrant,
        key: &IdempotencyKey,
    ) -> Result<Option<Arc<ToolResult>>, OpError> {
        self.call(req, |ticket| Request::Receipt {
            req: req.clone(),
            grant: grant.clone(),
            key: key.clone(),
            ticket,
        })
    }

    fn commit(
        &self,
        req: &Req,
        grant: &LiveGrant,
        change: Change,
    ) -> Result<Arc<ToolResult>, OpError> {
        self.call(req, |ticket| Request::Commit {
            req: req.clone(),
            grant: grant.clone(),
            change,
            ticket,
        })
    }
}

/// The connections this window serves.
#[derive(Default)]
pub(super) struct State {
    connections: Vec<Connection>,
    /// The access list under the pill is open.
    pub(super) popover: bool,
    /// What the banner's answer shares.
    pub(super) scope: Sharing,
}

/// The banner asking for the drawing in front.
#[derive(Clone, Copy)]
pub(super) struct Prompt {
    /// When it appeared or its drawing changed; it ignores clicks just after.
    shown: Instant,
    /// The drawing it asks for: the one in front.
    tab: TabKey,
}

impl Prompt {
    pub(super) fn armed(&self) -> bool {
        self.shown.elapsed() >= ACTIVATION
    }
}

/// What an answer in the banner shares.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Sharing {
    #[default]
    ThisTab,
    AllTabs,
}

impl Sharing {
    pub(super) const ALL: [Sharing; 2] = [Sharing::ThisTab, Sharing::AllTabs];
}

impl fmt::Display for Sharing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Sharing::ThisTab => "This tab",
            Sharing::AllTabs => "All tabs",
        })
    }
}

pub(super) struct Connection {
    pub(super) store: Arc<CompositeStore>,
    /// The first document call, waiting for the answer to the prompt.
    asking: Option<Ticket<()>>,
    /// The banner showing that prompt.
    pub(super) prompt: Option<Prompt>,
    /// The last Busy wait, doubled by the next Busy answer in a row.
    busy: Option<Duration>,
    /// When the transport authenticated it.
    pub(super) since: Instant,
    /// The tabs it may use and how, mirrored here as the user grants and
    /// revokes them, so drawing never takes the store's lock.
    pub(super) shared: Vec<(TabId, Access)>,
}

impl State {
    /// Serves a connection from its first request on.
    fn register(&mut self, store: &Arc<CompositeStore>) {
        if !self
            .connections
            .iter()
            .any(|connection| Arc::ptr_eq(&connection.store, store))
        {
            self.connections.push(Connection {
                store: Arc::clone(store),
                asking: None,
                prompt: None,
                busy: None,
                since: Instant::now(),
                shared: Vec::new(),
            });
        }
    }

    fn find(&mut self, who: &Principal) -> Option<&mut Connection> {
        self.connections
            .iter_mut()
            .find(|connection| connection.store.principal() == who)
    }

    /// The one connection a window serves, if an agent is attached.
    pub(super) fn connection(&self) -> Option<&Connection> {
        self.connections.first()
    }

    /// The prompt the banner shows, while the request stands. A call that
    /// timed out leaves it standing, so a late answer serves the agent's
    /// next call; a cancelled one withdraws it. Pending, no call holds the
    /// store's lock.
    pub(super) fn prompt(&self) -> Option<(&Connection, Prompt)> {
        let connection = self.connection()?;
        let prompt = connection.prompt?;
        (connection.store.consent() == Consent::Pending).then_some((connection, prompt))
    }

    /// Whether a connection's prompt is waiting for the user.
    #[cfg(test)]
    pub(super) fn asking(&self, who: &Principal) -> bool {
        self.connections
            .iter()
            .any(|connection| connection.store.principal() == who && connection.asking.is_some())
    }
}

/// A tab's receipts for agent edits, by connection and idempotency key,
/// oldest first.
#[derive(Default)]
pub(super) struct Receipts(VecDeque<Stored>);

struct Stored {
    who: Principal,
    key: IdempotencyKey,
    result: Arc<ToolResult>,
    /// The size of the result's JSON.
    bytes: usize,
}

impl Receipts {
    fn find(
        &self,
        who: &Principal,
        key: &IdempotencyKey,
    ) -> Result<Option<Arc<ToolResult>>, OpError> {
        match self
            .0
            .iter()
            .find(|stored| stored.who == *who && stored.key.key == key.key)
        {
            None => Ok(None),
            Some(stored) if stored.key.digest == key.digest => Ok(Some(Arc::clone(&stored.result))),
            Some(_) => Err(OpError::invalid(KEY_REUSED).param("idempotency_key")),
        }
    }

    fn store(&mut self, who: Principal, key: IdempotencyKey, result: Arc<ToolResult>) {
        if self.0.iter().filter(|stored| stored.who == who).count() >= RECEIPTS
            && let Some(oldest) = self.0.iter().position(|stored| stored.who == who)
        {
            self.0.remove(oldest);
        }
        let bytes = serde_json::to_vec(&result.value).map_or(0, |json| json.len());
        self.0.push_back(Stored {
            who,
            key,
            result,
            bytes,
        });
        while self.0.len() > 1 && (self.0.len() > RECEIPTS_PER_TAB || self.bytes() > RECEIPT_BYTES)
        {
            self.0.pop_front();
        }
    }

    fn bytes(&self) -> usize {
        self.0.iter().map(|stored| stored.bytes).sum()
    }

    /// A disconnected connection's requests never reach the app again.
    fn forget(&mut self, who: &Principal) {
        self.0.retain(|stored| stored.who != *who);
    }
}

/// What a failed landing restores: the tab's drawing and history.
struct Before {
    doc: Document,
    history: History,
}

#[cfg(test)]
thread_local! {
    /// Makes the next landing panic: 1 right after the drawing is swapped,
    /// 2 after its Undo step and revision are recorded.
    pub(super) static PANIC_AT: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
fn panic_at(stage: u8) {
    if PANIC_AT.with(|at| at.get() == stage) {
        PANIC_AT.with(|at| at.set(0));
        panic!("injected panic while an agent edit lands");
    }
}

/// Opens the user's attach endpoint; tests never do, and fail on request.
#[cfg(all(any(windows, target_os = "macos", target_os = "linux"), not(test)))]
fn start_listener() -> std::io::Result<()> {
    crate::attach::start("ReShiki")
}

#[cfg(all(any(windows, target_os = "macos", target_os = "linux"), test))]
thread_local! {
    /// Makes the next [`start_listener`] fail.
    pub(super) static START_FAILS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(all(any(windows, target_os = "macos", target_os = "linux"), test))]
fn start_listener() -> std::io::Result<()> {
    if START_FAILS.with(|fails| fails.replace(false)) {
        Err(std::io::Error::other("refused"))
    } else {
        Ok(())
    }
}

fn busy(reason: &str, wait: Duration) -> OpError {
    OpError::new(ErrorKind::Busy, format!("{reason}; try again shortly")).retry_after(wait)
}

fn objects_over(count: usize, max: usize) -> Option<OpError> {
    (count > max).then(|| {
        OpError::new(
            ErrorKind::Budget,
            format!("The drawing has {count} objects; attach reads at most {max}"),
        )
    })
}

impl App {
    pub(super) fn agent_action(&mut self, action: Action) -> Task<Message> {
        match action {
            Action::Request(envelope) => {
                let Some((store, request)) = envelope.open() else {
                    return Task::none();
                };
                self.agent_request(store, request)
            }
            Action::Answer {
                connection,
                access,
                all,
            } => {
                let tabs: Vec<_> = if all {
                    self.strip().map(tab_key).collect()
                } else {
                    vec![tab_key(&self.tab)]
                };
                self.agent_answer(&connection, access, &tabs);
                Task::none()
            }
            Action::Banner(access) => {
                let Some((connection, prompt)) = self.agent.prompt() else {
                    return Task::none();
                };
                if !prompt.armed() {
                    return Task::none();
                }
                // Brought forward without passing `update`'s tail: ask afresh.
                if prompt.tab != tab_key(&self.tab) {
                    return self.agent_follow_front();
                }
                let who = connection.store.principal().clone();
                let tabs: Vec<_> = match self.agent.scope {
                    Sharing::AllTabs => self.strip().map(tab_key).collect(),
                    Sharing::ThisTab => vec![prompt.tab],
                };
                self.agent_answer(&who, access, &tabs);
                self.agent.scope = Sharing::ThisTab;
                super::focus_drawing()
            }
            Action::Armed => Task::none(),
            Action::Scope(scope) => {
                self.agent.scope = scope;
                Task::none()
            }
            // A menu left focused would turn later arrow keys into scope changes.
            Action::PickScope(scope) => {
                self.agent.scope = scope;
                super::focus_drawing()
            }
            Action::Pill => {
                self.agent.popover = !self.agent.popover;
                if self.agent.popover {
                    Task::none()
                } else {
                    super::focus_drawing()
                }
            }
            Action::ClosePopover => {
                self.agent.popover = false;
                super::focus_drawing()
            }
            Action::HidePopover => {
                self.agent.popover = false;
                Task::none()
            }
            Action::Revoke(connection, tab) => {
                if let Some(connection) = self.agent.find(&connection) {
                    connection.store.drop_tab_soon(tab.0);
                    connection.shared.retain(|(id, _)| *id != tab);
                    let label = label(connection.store.client());
                    let name = self
                        .agent_tab(tab)
                        .map(DocumentTab::name)
                        .unwrap_or_default();
                    self.agent_status(&label, format!("{label} can no longer use {name}"));
                }
                Task::none()
            }
            Action::Disconnect(connection) => {
                if let Some(index) = self
                    .agent
                    .connections
                    .iter()
                    .position(|live| live.store.principal() == &connection)
                {
                    let label = self.agent_disconnect(index);
                    self.agent_status(&label, format!("{label} disconnected"));
                }
                Task::none()
            }
            #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
            Action::AllowConnections(true) => {
                match start_listener() {
                    Ok(()) => {
                        self.status = "Agents can connect".into();
                        self.error = false;
                    }
                    Err(error) => {
                        self.status = format!("Agents cannot connect: {error}");
                        self.error = true;
                    }
                }
                Task::none()
            }
            // A connection queued before this is refused as disconnected, and
            // the next start asks for consent afresh.
            #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
            Action::AllowConnections(false) => {
                crate::attach::shutdown();
                while !self.agent.connections.is_empty() {
                    let label = self.agent_disconnect(0);
                    self.agent_status(&label, String::new());
                }
                self.agent.scope = Sharing::ThisTab;
                self.status = "Agents can no longer connect".into();
                self.error = false;
                Task::none()
            }
        }
    }

    /// Ends a connection's access and forgets its receipts. Its waiting
    /// prompt goes too, so that call ends at once. Returns its label.
    fn agent_disconnect(&mut self, index: usize) -> String {
        let gone = self.agent.connections.remove(index);
        gone.store.disconnect_soon();
        let who = gone.store.principal();
        for tab in std::iter::once(&mut self.tab).chain(&mut self.tabs.background) {
            tab.agent_receipts.forget(who);
        }
        self.agent.popover &= !self.agent.connections.is_empty();
        label(gone.store.client())
    }

    fn agent_request(&mut self, store: Arc<CompositeStore>, request: Request) -> Task<Message> {
        #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
        if matches!(request, Request::Closed) {
            let task = self.agent_action(Action::Disconnect(store.principal().clone()));
            return Task::batch([task, self.accessibility_refresh()]);
        }
        // A request queued before Disconnect ends with its dropped ticket.
        if store.is_disconnected() {
            return Task::none();
        }
        self.agent.register(&store);
        match request {
            #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
            Request::Connected | Request::Closed => {}
            // Announced once named, since the name comes after the transport
            // connects; a request already waiting keeps its message.
            Request::Named => {
                let label = label(store.client());
                let message = if self.agent.prompt().is_some() {
                    format!("{label} is asking for {}", self.tab.name())
                } else {
                    format!("{label} connected")
                };
                self.agent_status(&label, message);
                return self.accessibility_refresh();
            }
            Request::Consent(ticket) => {
                // Already answered, through a banner its earlier, cancelled
                // call left on screen: the call goes on with that answer.
                if store.consent() != Consent::Pending {
                    ticket.answer(Ok(()));
                } else if let Some(connection) = self.agent.find(store.principal()) {
                    connection.asking = Some(ticket);
                    connection.prompt = None;
                    self.agent.scope = Sharing::ThisTab;
                    return self.agent_follow_front();
                }
            }
            Request::List(grants, ticket) => {
                if ticket.is_open() {
                    ticket.answer(Ok(grants
                        .iter()
                        .filter_map(|grant| self.agent_listing(grant))
                        .collect()));
                }
            }
            Request::Snapshot {
                req,
                grant,
                scope,
                max,
                ticket,
            } => {
                if ticket.is_open() {
                    let selected = self
                        .agent_authorize(&store, &req, &grant)
                        .and_then(|id| self.agent_snapshot(id, &grant, scope, max));
                    ticket.answer(selected);
                }
            }
            Request::Receipt {
                req,
                grant,
                key,
                ticket,
            } => {
                if ticket.is_open() {
                    let receipt = self.agent_authorize(&store, &req, &grant).and_then(|id| {
                        self.agent_tab(id)
                            .ok_or_else(unknown_document)?
                            .agent_receipts
                            .find(&req.who, &key)
                    });
                    ticket.answer(receipt);
                }
            }
            Request::Commit {
                req,
                grant,
                change,
                ticket,
            } => return self.agent_commit(&store, req, grant, change, ticket),
        }
        Task::none()
    }

    /// A tab closed or started a new drawing: its grants end at once, so no
    /// result read from its old drawing reaches an agent.
    pub(super) fn agent_forget_tab(&mut self, id: TabId) {
        for connection in &mut self.agent.connections {
            connection.store.drop_tab_soon(id.0);
            connection.shared.retain(|(shared, _)| *shared != id);
        }
    }

    /// A waiting prompt asks for the drawing in front: when that changes,
    /// the banner asks afresh and ignores clicks again for a moment.
    pub(super) fn agent_follow_front(&mut self) -> Task<Message> {
        let front = tab_key(&self.tab);
        let name = self.tab.name();
        let Some(connection) = self.agent.connections.first_mut() else {
            return Task::none();
        };
        if connection.asking.is_none()
            || connection.prompt.is_some_and(|p| p.tab == front)
            || connection.store.consent() != Consent::Pending
        {
            return Task::none();
        }
        connection.prompt = Some(Prompt {
            shown: Instant::now(),
            tab: front,
        });
        let label = label(connection.store.client());
        self.agent_status(&label, format!("{label} is asking for {name}"));
        Task::batch([
            Task::perform(tokio::time::sleep(ACTIVATION), |()| {
                Message::Agent(Action::Armed)
            }),
            self.accessibility_refresh(),
        ])
    }

    /// Shows an attach message. Earlier ones kept by other tabs go, so a tab
    /// brought back never claims access that has changed since.
    fn agent_status(&mut self, label: &str, message: String) {
        for tab in &mut self.tabs.background {
            if tab.status.starts_with(label) {
                tab.status.clear();
            }
        }
        self.status = message;
        self.error = false;
    }

    /// Answers a connection's prompt: `access` for `tabs`, or `None` to deny.
    /// Nothing changes once the request was withdrawn. The store acts only
    /// while the prompt is pending, when no call can be holding the
    /// connection's state, so this never waits.
    fn agent_answer(&mut self, who: &Principal, access: Option<Access>, tabs: &[TabKey]) {
        let front = self.tab.name();
        let Some(connection) = self.agent.find(who) else {
            return;
        };
        connection.prompt = None;
        let asking = connection.asking.take();
        let label = label(connection.store.client());
        let message = match access {
            Some(access) => {
                if !connection.store.allow(tabs, access) {
                    return;
                }
                connection.shared = tabs.iter().map(|tab| (TabId(tab.id), access)).collect();
                let what = if tabs.len() > 1 {
                    format!("{} tabs", tabs.len())
                } else {
                    front
                };
                match access {
                    Access::Edit => format!("{label} can edit {what} · each edit is one Undo step"),
                    Access::Read => format!("{label} can read {what}"),
                }
            }
            None => {
                if !connection.store.deny() {
                    return;
                }
                format!("{label} was not given access")
            }
        };
        // A call that timed out is gone; the agent's next call finds the answer.
        if let Some(ticket) = asking {
            ticket.answer(Ok(()));
        }
        self.agent_status(&label, message);
    }

    /// How a tab is shared with the attached agent, if it is.
    pub(super) fn agent_shared(&self, id: TabId) -> Option<Access> {
        self.agent
            .connection()?
            .shared
            .iter()
            .find(|(shared, _)| *shared == id)
            .map(|(_, access)| *access)
    }

    fn agent_tab(&self, id: TabId) -> Option<&DocumentTab> {
        self.strip().find(|tab| tab.id == id)
    }

    fn agent_listing(&self, grant: &LiveGrant) -> Option<TabListing> {
        let tab = self.strip().find(|tab| tab_key(tab) == grant.tab)?;
        Some(TabListing {
            tab: grant.tab,
            revision: Revision(tab.revision),
            objects: budget::objects(&tab.doc),
            title: tab.name(),
            active: tab.id == self.tab.id,
            dirty: self.edited(tab),
            selected: !tab.selected.is_empty(),
        })
    }

    /// Step 1: the connection still holds the grant and any live source's,
    /// and both tabs still show the drawing they were granted for. A tab
    /// that closed or started a new drawing loses its grant.
    fn agent_authorize(
        &self,
        store: &CompositeStore,
        req: &Req,
        grant: &LiveGrant,
    ) -> Result<TabId, OpError> {
        let source = store.check_grant_now(req, grant)?;
        for granted in std::iter::once(grant).chain(source.as_ref()) {
            if !self.strip().any(|tab| tab_key(tab) == granted.tab) {
                store.drop_tab_soon(granted.tab.id);
                return Err(unknown_document());
            }
        }
        Ok(TabId(grant.tab.id))
    }

    /// Counts objects before copying the drawing or its projection.
    fn agent_snapshot(
        &self,
        id: TabId,
        grant: &LiveGrant,
        scope: Scope,
        max: usize,
    ) -> Result<Selected, OpError> {
        let tab = self.agent_tab(id).ok_or_else(unknown_document)?;
        let doc = match scope {
            Scope::Inspect(ids) => {
                let projection = reshiki::editing::selection(&tab.doc, &ids);
                if let Some(error) = objects_over(budget::objects(&projection), max) {
                    return Err(error);
                }
                projection
            }
            Scope::Drawing | Scope::Selection => {
                if let Some(error) = objects_over(budget::objects(&tab.doc), max) {
                    return Err(error);
                }
                tab.doc.clone()
            }
        };
        Ok(Selected {
            snapshot: Snapshot {
                handle: grant.handle.clone(),
                kind: HandleKind::Live,
                doc: Arc::new(doc),
                revision: Revision(tab.revision),
                label_generation: tab.label_generation,
            },
            ids: tab.selected.clone(),
            bond: tab.picked_bond(),
        })
    }

    /// The commit path (design §2). Every refusal answers without changing
    /// anything; the ticket is claimed only after every check passed.
    fn agent_commit(
        &mut self,
        store: &CompositeStore,
        req: Req,
        grant: LiveGrant,
        change: Change,
        ticket: Ticket<Arc<ToolResult>>,
    ) -> Task<Message> {
        if !ticket.is_open() {
            return Task::none();
        }
        let checked = self.agent_check(store, &req, &grant, &change);
        let id = match checked {
            Ok(Ok(id)) => id,
            Ok(Err(stored)) => {
                ticket.answer(Ok(stored));
                return Task::none();
            }
            Err(error) => {
                ticket.answer(Err(error));
                return Task::none();
            }
        };
        let Change {
            base: _,
            label_generation: _,
            edit,
            deleted,
            key,
            labels,
            receipt,
        } = change;
        let Edit::Replace { doc, reconciled } = edit else {
            // CompositeStore refuses live undo and redo before they get here.
            ticket.answer(Err(OpError::new(
                ErrorKind::Rejected,
                "Undo belongs to the user",
            )));
            return Task::none();
        };
        // Step 5: the caller may have given up meanwhile; then nothing lands.
        let Some(claim) = ticket.claim() else {
            return Task::none();
        };
        if let Some(connection) = self.agent.find(&req.who) {
            connection.busy = None;
        }
        let who = req.who;
        let landed = self.in_tab(id, |app| {
            let applied = app.agent_land(doc, reconciled, labels, &deleted)?;
            app.tab.forget_unsaved();
            // Built from what landed, so `recorded` says whether an Undo
            // step was kept. A panic here comes after the edit: the call
            // fails, and the edit's new revision makes a retry stale.
            let result = panic::catch_unwind(AssertUnwindSafe(|| Arc::new(receipt(&applied))))
                .map_err(|_| {
                    OpError::failed(
                        "The edit landed, but ReShiki could not describe it; take a fresh snapshot",
                    )
                })?;
            if let Some(key) = key {
                app.tab.agent_receipts.store(who, key, Arc::clone(&result));
            }
            Ok(result)
        });
        // Answered in the same step as the edit, before the routed tail, so
        // the waiter's grace always covers a landed edit.
        claim.reply(landed.unwrap_or_else(|| Err(unknown_document())));
        // The routed tail every edit runs, in the edited tab.
        let front = id == self.tab.id;
        let tail = self
            .in_tab(id, |app| {
                if front {
                    app.sync_keyboard_drawing();
                } else {
                    app.tab
                        .keyboard_drawing
                        .reconcile(&app.tab.doc, app.tab.file_epoch);
                }
                app.sync_drawing_follow_ups(false)
            })
            .unwrap_or_else(Task::none);
        Task::batch([tagged(tail, id), self.accessibility_refresh()])
    }

    /// Steps 1 to 4: authorize, replay, Busy, then the snapshot's identity.
    /// `Ok(Err(receipt))` replays a stored receipt.
    fn agent_check(
        &mut self,
        store: &CompositeStore,
        req: &Req,
        grant: &LiveGrant,
        change: &Change,
    ) -> Result<Result<TabId, Arc<ToolResult>>, OpError> {
        let id = self.agent_authorize(store, req, grant)?;
        let tab = self.agent_tab(id).ok_or_else(unknown_document)?;
        if let Some(key) = &change.key
            && let Some(stored) = tab.agent_receipts.find(&req.who, key)?
        {
            return Ok(Err(stored));
        }
        if let Some(reason) = self.agent_busy(id) {
            let connection = self.agent.find(&req.who);
            let wait = connection
                .as_ref()
                .and_then(|connection| connection.busy)
                .map_or(BUSY_FIRST, |wait| (wait * 2).min(BUSY_CAP));
            if let Some(connection) = connection {
                connection.busy = Some(wait);
            }
            return Err(busy(reason, wait));
        }
        let tab = self.agent_tab(id).ok_or_else(unknown_document)?;
        if change.base.0 != tab.revision {
            return Err(OpError::new(
                ErrorKind::Stale,
                "The drawing changed since base_revision; take a fresh snapshot",
            )
            .at_revision(tab.revision)
            .param("base_revision"));
        }
        // A label refresh at the same revision moved the geometry the edit
        // was prepared against; preparing it again uses the current labels.
        let prepared_from = match &change.edit {
            Edit::Replace { reconciled, .. } => Some(reconciled.before()),
            Edit::Step { .. } => None,
        };
        if change.label_generation != tab.label_generation
            || prepared_from.is_some_and(|before| *before != tab.doc)
        {
            return Err(OpError::new(
                ErrorKind::Stale,
                "ReShiki refreshed the atom labels; send the same call again",
            )
            .at_revision(tab.revision)
            .retry_unchanged());
        }
        Ok(Ok(id))
    }

    /// Step 6, with the tab in front: one Undo step against the true
    /// pre-commit drawing, named only when kept, the precomputed labels, and a
    /// selection without the objects the edit removed, even where a new
    /// object reuses an ID.
    ///
    /// The core changes only the drawing and a history of its own, so a panic
    /// there restores the tab exactly and touches nothing else. Only once it
    /// has landed does the step move onto the tab's history (where the usual
    /// budgets apply) and the follow-ups of every edit run.
    fn agent_land(
        &mut self,
        doc: Document,
        reconciled: Reconciled,
        labels: Option<Result<Refresh, String>>,
        deleted: &[u64],
    ) -> Result<Applied, OpError> {
        // No byte budget. Its science budget can still drop the step for a
        // drawing whose calculations alone exceed it, as for any edit.
        let own = History::with_limit(1);
        let before = Before {
            history: std::mem::replace(&mut self.tab.history, own),
            doc: std::mem::replace(&mut self.tab.doc, doc),
        };
        let core = panic::catch_unwind(AssertUnwindSafe(|| {
            #[cfg(test)]
            panic_at(1);
            let committed = reconciled.commit(&mut self.tab.doc, &mut self.tab.history, false);
            #[cfg(test)]
            panic_at(2);
            let notice = match labels {
                Some(Ok(refresh)) if committed.chemistry_changed => {
                    refresh.apply(&mut self.tab.doc);
                    Some(Ok(refresh.notice))
                }
                Some(Err(error)) if committed.chemistry_changed => Some(Err(error)),
                _ => None,
            };
            (committed, notice)
        }));
        let Ok((committed, notice)) = core else {
            self.tab.history = before.history;
            self.tab.doc = before.doc;
            return Err(OpError::failed(
                "ReShiki could not apply the edit and left the drawing unchanged; \
                 send the same call again",
            ));
        };
        // The step moves onto the tab's history like any edit: Redo goes, and
        // the oldest steps may give way to the budgets.
        let step = std::mem::replace(&mut self.tab.history, before.history).discard_last();
        let recorded = step.is_some_and(|step| self.tab.history.commit(step, &self.tab.doc));
        if recorded {
            self.tab.history.set_last_operation(OPERATION);
        }
        // Whether the drawing changed, which the follow-ups go by; `recorded`
        // says whether an Undo step was kept for it.
        let changed = committed.recorded;
        let revision = self.tab.revision;
        // The follow-ups of every edit. The edit has landed whatever happens
        // here, so its revision always moves on.
        let follow = panic::catch_unwind(AssertUnwindSafe(|| {
            self.prepare_document_change(changed);
            if changed {
                self.tab.erase_stroke = false;
            }
            let unit_cell_removed = self.observe_commit(&before.doc, false);
            self.finish_commit(committed, unit_cell_removed);
        }));
        if follow.is_err() && changed && self.tab.revision == revision {
            self.tab.revision = revision.wrapping_add(1);
        }
        let label_notice = match notice {
            Some(Ok(notice)) if changed => {
                // The labels are current: no refresh needs to follow.
                self.tab.labels_dirty = false;
                self.tab.chemistry_notice.clone_from(&notice);
                notice
            }
            Some(Err(error)) if changed => {
                self.tab.chemistry_notice = Some(error.clone());
                Some(error)
            }
            _ => None,
        };
        self.tab.selected.retain(|id| !deleted.contains(id));
        self.tab
            .key_object
            .refresh(&self.tab.doc, &self.tab.selected);
        let epoch = self.tab.file_epoch;
        self.tab.selected_bond = self.selected_bond().map(|bond| (bond, epoch));
        self.tab.selected_model_view = self.selected_model_view().map(|atom| (atom, epoch));
        Ok(Applied {
            revision: Revision(self.tab.revision),
            recorded,
            chemistry_changed: committed.chemistry_changed,
            label_notice,
        })
    }
}

fn tab_key(tab: &DocumentTab) -> TabKey {
    TabKey {
        id: tab.id.0,
        epoch: tab.file_epoch,
    }
}

mod view;
pub(crate) use view::label;

#[cfg(test)]
mod tests;

#[cfg(all(test, any(windows, target_os = "macos", target_os = "linux")))]
mod transport_tests;
