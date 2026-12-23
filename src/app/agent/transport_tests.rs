//! Live attach end to end with a real desktop connection, the key proof
//! and MCP on the wire, answered by `App`.
use super::*;
use crate::{
    attach::{ANOTHER_AGENT, Service, Stream, endpoint::Window, serve},
    launch::attach::{connect, finish_input, input},
};
use reshiki::document::Point;
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    sync::mpsc as std_mpsc,
    thread,
};

/// C1–C2–O3.
fn chain() -> Document {
    let mut doc = Document::default();
    let a = doc.add_atom("C", Point::new(0., 0.));
    let b = doc.add_atom("C", Point::new(42., 0.));
    let c = doc.add_atom("O", Point::new(84., 0.));
    doc.add_bond(a, b, 1, "plain");
    doc.add_bond(b, c, 1, "plain");
    doc
}

/// An MCP client on its own thread: each request sent is answered by the
/// reply with its ID; dropping it closes the connection.
struct Client {
    requests: std_mpsc::Sender<Value>,
    replies: std_mpsc::Receiver<Option<Value>>,
    next: i64,
    stream: Stream,
}

impl Drop for Client {
    /// Closes the connection even while the client waits for a reply.
    fn drop(&mut self) {
        let _ = self.stream.shutdown(std::net::Shutdown::Both);
    }
}

/// Marks the request after which the client ends its input, as the bridge
/// does when the agent's stdin ends.
const LAST: &str = "last request before the input ends";

impl Client {
    fn new(stream: Stream) -> Self {
        let (requests, inbox) = std_mpsc::channel::<Value>();
        let (outbox, replies) = std_mpsc::channel();
        let kept = stream.try_clone().unwrap();
        thread::spawn(move || {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let writer = stream;
            for mut request in inbox {
                let last = request.as_object_mut().unwrap().remove(LAST).is_some();
                // The window closed the connection: no reply comes.
                if writeln!(input(&writer), "{request}").is_err() {
                    let _ = outbox.send(None);
                    return;
                }
                if last {
                    finish_input(&writer).unwrap();
                }
                let Some(id) = request.get("id").cloned() else {
                    continue;
                };
                let reply = loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 {
                        break None;
                    }
                    let message: Value = serde_json::from_str(&line).unwrap();
                    if message["id"] == id {
                        break Some(message);
                    }
                };
                if outbox.send(reply).is_err() {
                    return;
                }
            }
        });
        Self {
            requests,
            replies,
            next: 1,
            stream: kept,
        }
    }

    /// Sends a last request, then ends the input.
    fn send_last(&mut self, method: &str, params: Value) {
        self.next += 1;
        self.requests
            .send(json!({"jsonrpc": "2.0", "id": self.next, "method": method,
                         "params": params, (LAST): true}))
            .unwrap();
    }

    fn send(&mut self, method: &str, params: Value) -> i64 {
        self.next += 1;
        let id = self.next;
        self.requests
            .send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))
            .unwrap();
        id
    }

    fn notify(&self, method: &str) {
        self.requests
            .send(json!({"jsonrpc": "2.0", "method": method}))
            .unwrap();
    }
}

struct Attached {
    app: App,
    sender: mpsc::Sender<Envelope>,
    receiver: mpsc::Receiver<Envelope>,
    service: Option<Service>,
    #[cfg(unix)]
    folder: tempfile::TempDir,
    #[cfg(windows)]
    folder: crate::attach::tests::Folder,
}

impl Attached {
    fn new() -> Self {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        app.tab.doc = chain();
        let folder = crate::attach::tests::private_folder();
        let window = Window::open(folder.path(), "ReShiki").unwrap();
        let (sender, receiver) = mpsc::channel(QUEUE);
        let service = Some(serve(window, sender.clone()).unwrap());
        Self {
            app,
            sender,
            receiver,
            service,
            folder,
        }
    }

    /// Answers requests as the UI thread would; `answer` runs after each.
    fn pump(&mut self, mut answer: impl FnMut(&mut App)) {
        while let Ok(envelope) = self.receiver.try_recv() {
            let _ = self.app.update(Message::Agent(Action::Request(envelope)));
            answer(&mut self.app);
        }
    }

    /// Pumps until the client has `id`'s reply.
    async fn reply(&mut self, client: &Client, mut answer: impl FnMut(&mut App)) -> Option<Value> {
        loop {
            self.pump(&mut answer);
            match client.replies.try_recv() {
                Ok(reply) => return reply,
                Err(std_mpsc::TryRecvError::Disconnected) => return None,
                Err(std_mpsc::TryRecvError::Empty) => {}
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    }

    /// Pumps until `done` holds.
    async fn until(&mut self, mut done: impl FnMut(&App) -> bool) {
        while !done(&self.app) {
            self.pump(|_| {});
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    }

    async fn client(&mut self) -> Client {
        let stream = connect(self.folder.path(), None).unwrap();
        let mut client = Client::new(stream);
        client.send(
            "initialize",
            json!({
                "protocolVersion": "2025-11-25", "capabilities": {},
                "clientInfo": {"name": "test", "version": "1.0.0"},
            }),
        );
        assert!(self.reply(&client, |_| {}).await.is_some());
        client.notify("notifications/initialized");
        client
    }

    /// The first document_list, answered in the app with Allow edits.
    async fn share(&mut self, client: &mut Client) -> String {
        client.send(
            "tools/call",
            json!({"name": "document_list", "arguments": {}}),
        );
        let listed = self
            .reply(client, |app| {
                let asking = app
                    .agent
                    .connections
                    .iter()
                    .find(|connection| connection.asking.is_some())
                    .map(|connection| connection.store.principal().clone());
                if let Some(connection) = asking {
                    let _ = app.update(Message::Agent(Action::Answer {
                        connection,
                        access: Some(Access::Edit),
                        all: false,
                    }));
                }
            })
            .await
            .unwrap();
        listed["result"]["structuredContent"]["value"]["documents"][0]["document"]
            .as_str()
            .unwrap_or_else(|| panic!("{listed}"))
            .to_owned()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_attached_agent_edits_the_open_drawing_as_one_undo_step() {
    let mut attached = Attached::new();
    let mut client = attached.client().await;
    let shared = attached.share(&mut client).await;
    let before = attached.app.tab.doc.clone();
    client.send(
        "tools/call",
        json!({"name": "apply", "arguments": {
            "document": shared, "edit": "delete", "ids": ["3"],
            "base_revision": attached.app.tab.revision.to_string(),
            "idempotency_key": "over the socket",
        }}),
    );
    let applied = attached.reply(&client, |_| {}).await.unwrap();
    let value = &applied["result"]["structuredContent"]["value"];
    assert_eq!(value["recorded"], true, "{applied}");
    assert!(attached.app.tab.doc.atom(3).is_none());
    assert_eq!(attached.app.tab.history.undo_frames().len(), 1);
    assert_eq!(attached.app.tab.history.operation(false), Some(OPERATION));
    let _ = attached.app.update(Message::Undo);
    assert_eq!(attached.app.tab.doc, before);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn closing_either_end_ends_the_agents_access() {
    // The agent goes away: the app forgets it and its grants.
    let mut attached = Attached::new();
    let mut client = attached.client().await;
    attached.share(&mut client).await;
    let store = Arc::clone(&attached.app.agent.connections[0].store);
    drop(client);
    attached.until(|app| app.agent.connections.is_empty()).await;
    assert!(store.is_disconnected());

    // The user disconnects it: the transport closes too.
    let mut client = attached.client().await;
    attached.share(&mut client).await;
    let who = attached.app.agent.connections[0].store.principal().clone();
    let _ = attached.app.update(Message::Agent(Action::Disconnect(who)));
    // The connection notices within its watch interval.
    tokio::time::sleep(Duration::from_millis(600)).await;
    client.send("tools/call", json!({"name": "info", "arguments": {}}));
    assert!(
        attached.reply(&client, |_| {}).await.is_none(),
        "the window closed the connection"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_second_agent_is_refused_until_the_first_leaves() {
    let mut attached = Attached::new();
    let client = attached.client().await;
    let refused = connect(attached.folder.path(), None).unwrap_err();
    assert_eq!(refused.message, ANOTHER_AGENT);
    drop(client);
    attached.until(|app| app.agent.connections.is_empty()).await;
    // The listener frees the slot just after it tells the app.
    let mut second = None;
    for _ in 0..100 {
        if let Ok(stream) = connect(attached.folder.path(), None) {
            second = Some(stream);
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(second.is_some(), "a new agent can attach");
}

fn is_commit(envelope: &Envelope) -> bool {
    matches!(
        envelope.0.lock().unwrap().as_ref(),
        Some((_, Request::Commit { .. }))
    )
}

async fn queued_edit(attached: &mut Attached, client: &mut Client, shared: &str) -> Envelope {
    client.send(
        "tools/call",
        json!({"name": "apply", "arguments": {
            "document": shared, "edit": "delete", "ids": ["3"],
            "base_revision": attached.app.tab.revision.to_string(),
            "idempotency_key": "queued",
        }}),
    );
    // The edit waits in the app's queue, not yet answered.
    loop {
        match attached.receiver.try_recv() {
            Ok(envelope) if is_commit(&envelope) => break envelope,
            Ok(envelope) => {
                let _ = attached
                    .app
                    .update(Message::Agent(Action::Request(envelope)));
            }
            Err(_) => tokio::time::sleep(Duration::from_millis(1)).await,
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shutdown_rejects_a_connection_queued_before_the_app_saw_it() {
    let mut attached = Attached::new();
    let _stream = connect(attached.folder.path(), None).unwrap();
    let connected = tokio::time::timeout(Duration::from_secs(5), attached.receiver.recv())
        .await
        .unwrap()
        .unwrap();
    drop(attached.service.take());
    let _ = attached
        .app
        .update(Message::Agent(Action::Request(connected)));
    assert!(attached.app.agent.connections.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shutdown_revokes_a_queued_edit_and_restart_requires_new_consent() {
    let mut attached = Attached::new();
    let mut client = attached.client().await;
    let shared = attached.share(&mut client).await;
    let store = attached.app.agent.connections[0].store.clone();
    let commit = queued_edit(&mut attached, &mut client, &shared).await;
    drop(attached.service.take());
    assert!(store.is_disconnected());
    let window = Window::open(attached.folder.path(), "ReShiki").unwrap();
    attached.service = Some(serve(window, attached.sender.clone()).unwrap());
    let _ = attached.app.update(Message::Agent(Action::Request(commit)));
    assert!(attached.app.tab.doc.atom(3).is_some());
    assert_eq!(attached.app.tab.history.undo_frames().len(), 0);
    tokio::time::timeout(
        Duration::from_secs(5),
        attached.until(|app| app.agent.connections.is_empty()),
    )
    .await
    .unwrap();
    let mut next = attached.client().await;
    assert_eq!(
        attached.app.agent.connections[0].store.consent(),
        Consent::Unrequested
    );
    assert_ne!(attached.share(&mut next).await, shared);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_user_disconnect_refuses_an_edit_still_queued() {
    let mut attached = Attached::new();
    let mut client = attached.client().await;
    let shared = attached.share(&mut client).await;
    let who = attached.app.agent.connections[0].store.principal().clone();
    let commit = queued_edit(&mut attached, &mut client, &shared).await;
    let _ = attached.app.update(Message::Agent(Action::Disconnect(who)));
    let _ = attached.app.update(Message::Agent(Action::Request(commit)));
    assert!(attached.app.tab.doc.atom(3).is_some(), "the edit landed");
    assert_eq!(attached.app.tab.history.undo_frames().len(), 0);
    // The agent hears at most that the drawing is no longer shared.
    if let Some(reply) = attached.reply(&client, |_| {}).await {
        let error = &reply["result"]["structuredContent"]["error"];
        assert_eq!(error["code"], "unknown_document", "{reply}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_edit_sent_just_before_the_agent_ends_its_input_lands_with_its_receipt() {
    let mut attached = Attached::new();
    let mut client = attached.client().await;
    let shared = attached.share(&mut client).await;
    let store = Arc::clone(&attached.app.agent.connections[0].store);
    client.send_last(
        "tools/call",
        json!({"name": "apply", "arguments": {
            "document": shared, "edit": "delete", "ids": ["3"],
            "base_revision": attached.app.tab.revision.to_string(),
            "idempotency_key": "last",
        }}),
    );
    // Hold the edit in the app until the window has read the end of the
    // agent's input: a local socket delivers it at once.
    let commit = loop {
        match attached.receiver.try_recv() {
            Ok(envelope) if is_commit(&envelope) => break envelope,
            Ok(envelope) => {
                let _ = attached
                    .app
                    .update(Message::Agent(Action::Request(envelope)));
            }
            Err(_) => tokio::time::sleep(Duration::from_millis(1)).await,
        }
    };
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!store.is_disconnected(), "access ends only after the reply");
    let _ = attached.app.update(Message::Agent(Action::Request(commit)));
    let receipt = attached.reply(&client, |_| {}).await;
    let receipt = receipt.expect("the receipt was dropped");
    let value = &receipt["result"]["structuredContent"]["value"];
    assert_eq!(value["recorded"], true, "{receipt}");
    assert!(attached.app.tab.doc.atom(3).is_none());
    assert_eq!(attached.app.tab.history.undo_frames().len(), 1);
    assert_eq!(attached.app.tab.history.operation(false), Some(OPERATION));
    // Its access ends once the reply went out.
    attached.until(|app| app.agent.connections.is_empty()).await;
    assert!(store.is_disconnected());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_reply_to_the_last_request_arrives_after_the_input_ends() {
    let mut attached = Attached::new();
    let mut client = attached.client().await;
    client.send_last("tools/call", json!({"name": "info", "arguments": {}}));
    let reply = attached.reply(&client, |_| {}).await;
    let reply = reply.expect("the reply was dropped");
    assert_eq!(reply["result"]["isError"], false, "{reply}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_edit_the_app_holds_past_every_end_of_input_grace_still_lands_with_its_receipt() {
    let mut attached = Attached::new();
    let mut client = attached.client().await;
    let shared = attached.share(&mut client).await;
    client.send_last(
        "tools/call",
        json!({"name": "apply", "arguments": {
            "document": shared, "edit": "delete", "ids": ["3"],
            "base_revision": attached.app.tab.revision.to_string(),
            "idempotency_key": "held",
        }}),
    );
    let commit = loop {
        match attached.receiver.try_recv() {
            Ok(envelope) if is_commit(&envelope) => break envelope,
            Ok(envelope) => {
                let _ = attached
                    .app
                    .update(Message::Agent(Action::Request(envelope)));
            }
            Err(_) => tokio::time::sleep(Duration::from_millis(1)).await,
        }
    };
    // The user drags for longer than the protocol layer's 5 s drain and the
    // 6 s end-of-input grace.
    tokio::time::sleep(Duration::from_millis(6500)).await;
    let _ = attached.app.update(Message::Agent(Action::Request(commit)));
    let receipt = attached.reply(&client, |_| {}).await;
    let receipt = receipt.expect("the receipt was dropped");
    assert_eq!(
        receipt["result"]["structuredContent"]["value"]["recorded"], true,
        "{receipt}"
    );
    assert!(attached.app.tab.doc.atom(3).is_none());
}

/// An agent that sends a burst of requests with large replies and never
/// reads them, so the window's writer stalls.
fn stalled(folder: &std::path::Path) -> Stream {
    let stream = connect(folder, None).unwrap();
    let send = |message: Value| writeln!(input(&stream), "{message}").unwrap();
    send(
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-11-25", "capabilities": {},
            "clientInfo": {"name": "stalled", "version": "1.0.0"},
        }}),
    );
    send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
    for id in 2..9 {
        send(json!({"jsonrpc": "2.0", "id": id, "method": "tools/list", "params": {}}));
    }
    stream
}

/// Pumps until a second agent can attach, or `limit` passes.
async fn slot_freed_within(attached: &mut Attached, limit: Duration) -> bool {
    let start = std::time::Instant::now();
    while start.elapsed() < limit {
        attached.pump(|_| {});
        if connect(attached.folder.path(), None).is_ok() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    false
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_that_stops_reading_frees_the_window_soon_after_its_last_call() {
    let mut attached = Attached::new();
    let stream = stalled(attached.folder.path());
    // Its calls finish at once; it ends its input and never reads a reply.
    tokio::time::sleep(Duration::from_millis(300)).await;
    finish_input(&stream).unwrap();
    assert!(
        slot_freed_within(&mut attached, Duration::from_secs(4)).await,
        "the stalled agent still holds the window"
    );
    drop(stream);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_user_disconnect_frees_the_window_even_while_a_reply_is_stalled() {
    let mut attached = Attached::new();
    let stream = stalled(attached.folder.path());
    attached
        .until(|app| !app.agent.connections.is_empty())
        .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let who = attached.app.agent.connections[0].store.principal().clone();
    let _ = attached.app.update(Message::Agent(Action::Disconnect(who)));
    assert!(
        slot_freed_within(&mut attached, Duration::from_secs(3)).await,
        "the disconnected agent still holds the window"
    );
    drop(stream);
}
