//! The live attach core in process: an attached host's calls reach `App`
//! as `Message::Agent`, pumped from the connection's channel.
use super::*;
use crate::app::{Pending, prompt::Prompt};
use reshiki::document::Point;
use reshiki_agent::ops::{
    headless::HeadlessHost,
    host::{Call, ToolHost},
    wire::RequestId,
};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicI64, Ordering};
use tokio::task::JoinHandle;

/// C1–C2–O3, bonds 4 and 5.
fn chain() -> Document {
    let mut doc = Document::default();
    let a = doc.add_atom("C", Point::new(0., 0.));
    let b = doc.add_atom("C", Point::new(42., 0.));
    let c = doc.add_atom("O", Point::new(84., 0.));
    doc.add_bond(a, b, 1, "plain");
    doc.add_bond(b, c, 1, "plain");
    doc
}

/// What a test sees of each request around `update`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Transport,
    Consent,
    List,
    Snapshot,
    Receipt,
    Commit,
}

impl Envelope {
    fn kind(&self) -> Kind {
        match self.0.lock().unwrap().as_ref().map(|(_, request)| request) {
            #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
            Some(Request::Connected | Request::Closed) => Kind::Transport,
            Some(Request::Named) => Kind::Transport,
            Some(Request::Consent(_)) => Kind::Consent,
            Some(Request::List(..)) => Kind::List,
            Some(Request::Snapshot { .. }) => Kind::Snapshot,
            Some(Request::Receipt { .. }) => Kind::Receipt,
            Some(Request::Commit { .. }) => Kind::Commit,
            None => unreachable!("Each request is answered once"),
        }
    }
}

/// Whether a hook runs just before or just after `update` answers.
#[derive(Clone, Copy, PartialEq, Eq)]
enum When {
    Before,
    After,
}

struct Agent {
    app: App,
    host: Arc<HeadlessHost>,
    store: Arc<CompositeStore>,
    receiver: mpsc::Receiver<Envelope>,
}

impl Agent {
    fn new(doc: Document) -> Self {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        app.tab.doc = doc;
        let (sender, receiver) = mpsc::channel(QUEUE);
        let store = connect(sender);
        let host = Arc::new(HeadlessHost::attached("1.2.3", Arc::clone(&store)));
        Self {
            app,
            host,
            store,
            receiver,
        }
    }

    fn who(&self) -> Principal {
        self.store.principal().clone()
    }

    fn spawn(&self, tool: &str, arguments: Value) -> JoinHandle<Value> {
        static NEXT: AtomicI64 = AtomicI64::new(1);
        let host = Arc::clone(&self.host);
        let call = Call {
            principal: self.who(),
            request: RequestId::Int(NEXT.fetch_add(1, Ordering::Relaxed)),
            tool: tool.into(),
            arguments,
            progress: None,
        };
        tokio::spawn(async move { Value::Object(host.call(call).await.unwrap().value) })
    }

    /// Answers requests on this thread, as the UI thread would, until the
    /// call ends. `hook` runs around each answer.
    async fn pump(
        &mut self,
        call: JoinHandle<Value>,
        mut hook: impl FnMut(&mut App, Kind, When),
    ) -> Value {
        loop {
            while let Ok(envelope) = self.receiver.try_recv() {
                let kind = envelope.kind();
                hook(&mut self.app, kind, When::Before);
                let _ = self.app.update(Message::Agent(Action::Request(envelope)));
                hook(&mut self.app, kind, When::After);
            }
            if call.is_finished() {
                return call.await.unwrap();
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    }

    async fn call(&mut self, tool: &str, arguments: Value) -> Value {
        let call = self.spawn(tool, arguments);
        self.pump(call, |_, _, _| {}).await
    }

    /// The first document_list: it waits for the prompt, answered here with
    /// `access` (`None` denies) for every tab or the tab in front.
    async fn allow(&mut self, access: Option<Access>, all: bool) -> Value {
        let call = self.spawn("document_list", json!({}));
        let who = self.who();
        self.pump(call, |app, kind, when| {
            if kind == Kind::Consent && when == When::After {
                assert!(app.agent.asking(&who), "The call waits for the user");
                let _ = app.update(Message::Agent(Action::Answer {
                    connection: who.clone(),
                    access,
                    all,
                }));
            }
        })
        .await
    }

    /// Shares the tab in front for editing and returns its handle.
    async fn share(&mut self) -> String {
        let listed = self.allow(Some(Access::Edit), false).await;
        handle(&listed, 0)
    }

    fn delete(&self, handle: &str, id: u64, key: &str) -> Value {
        json!({
            "document": handle, "edit": "delete", "ids": [id.to_string()],
            "base_revision": self.app.tab.revision.to_string(), "idempotency_key": key,
        })
    }

    fn frames(&self) -> usize {
        self.app.tab.history.undo_frames().len()
    }
}

fn handle(listed: &Value, index: usize) -> String {
    listed["value"]["documents"][index]["document"]
        .as_str()
        .unwrap_or_else(|| panic!("{listed}"))
        .to_owned()
}

fn code(result: &Value) -> &str {
    result["error"]["code"].as_str().unwrap_or("ok")
}

/// A human edit through the app's own commit path.
fn human_edit(app: &mut App) {
    let before = app.tab.doc.clone();
    app.tab.doc.add_atom("N", Point::new(0., 60.));
    app.changed(before);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_first_call_waits_for_the_prompt_and_shares_only_the_tab_in_front() {
    let mut agent = Agent::new(Document::default());
    agent.app.add_tab();
    agent.app.tab.doc = chain();
    let listed = agent.allow(Some(Access::Read), false).await;
    let documents = listed["value"]["documents"].as_array().unwrap();
    assert_eq!(documents.len(), 1, "{listed}");
    assert_eq!(documents[0]["access"], "read");
    assert_eq!(documents[0]["active"], true);
    assert_eq!(documents[0]["objects"], 5);
    // Read access cannot edit.
    let edit = agent.delete(&handle(&listed, 0), 3, "k");
    assert_eq!(code(&agent.call("apply", edit).await), "rejected");

    let mut denied = Agent::new(chain());
    let refused = denied.allow(None, false).await;
    assert_eq!(code(&refused), "rejected");
    assert_eq!(refused["error"]["message"], "Access was denied in ReShiki");
    assert!(!denied.app.agent.asking(&denied.who()));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_edit_is_one_named_undo_step_and_a_no_op_never_renames_the_users_step() {
    let mut agent = Agent::new(chain());
    let shared = agent.share().await;
    human_edit(&mut agent.app);
    assert_eq!(agent.frames(), 1);

    // Setting the charge it already has records nothing.
    let same = json!({
        "document": shared, "edit": "set", "set": {"kind": "atom", "id": "1", "charge": 0},
        "base_revision": agent.app.tab.revision.to_string(), "idempotency_key": "same",
    });
    let unchanged = agent.call("apply", same).await;
    assert_eq!(unchanged["value"]["recorded"], false, "{unchanged}");
    assert_eq!(agent.frames(), 1);
    assert_eq!(agent.app.tab.history.operation(false), None);

    let before = agent.app.tab.doc.clone();
    let revision = agent.app.tab.revision;
    let edit = agent.delete(&shared, 3, "delete");
    let result = agent.call("apply", edit).await;
    assert_eq!(result["value"]["recorded"], true, "{result}");
    assert_eq!(result["value"]["revision"], (revision + 1).to_string());
    assert_eq!(agent.app.tab.revision, revision + 1);
    assert_eq!(agent.frames(), 2);
    assert_eq!(agent.app.tab.history.operation(false), Some(OPERATION));
    assert_eq!(agent.app.tab.history.peek(false), Some(&before));
    assert!(agent.app.tab.doc.atom(3).is_none());
    // Undo belongs to the user and restores the drawing exactly.
    let _ = agent.app.update(Message::Undo);
    assert_eq!(agent.app.tab.doc, before);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_retry_replays_its_receipt_before_busy_and_stale_and_never_applies_twice() {
    let mut agent = Agent::new(chain());
    let shared = agent.share().await;
    let edit = agent.delete(&shared, 3, "once");
    let first = agent.call("apply", edit.clone()).await;
    assert_eq!(first["value"]["recorded"], true, "{first}");
    let landed = agent.app.tab.doc.clone();

    // The reply was lost: the same call, now at an old base and while a
    // dialog owns input, still gets the stored receipt.
    human_edit(&mut agent.app);
    agent.app.updates.open = true;
    let (frames, current) = (agent.frames(), agent.app.tab.doc.clone());
    assert_ne!(current, landed);
    assert_eq!(agent.call("apply", edit.clone()).await, first);
    assert_eq!(agent.frames(), frames);
    assert_eq!(agent.app.tab.doc, current);
    agent.app.updates.open = false;

    // The same key with other arguments is refused.
    let mut other = edit;
    other["ids"] = json!(["2"]);
    assert_eq!(code(&agent.call("apply", other).await), "invalid_arguments");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_busy_gate_refuses_before_the_claim_with_a_growing_wait() {
    let mut agent = Agent::new(chain());
    let shared = agent.share().await;
    let gates: [fn(&mut App, bool); 8] = [
        |app, on| app.updates.open = on,
        |app, on| app.updates.restarting = on,
        |app, on| app.pending = on.then_some(Pending::CloseTab(app.tab.id)),
        |app, on| app.prompt = on.then_some(Prompt::KeepFormat("cdxml")),
        |app, on| {
            app.tabs.opening = if on {
                vec![(app.tab.id, app.tab.file_epoch)]
            } else {
                Vec::new()
            }
        },
        |app, on| app.tab.erase_stroke = on,
        |app, on| app.tab.busy = on,
        |app, on| {
            app.tab.piece_sliding = on.then(|| (app.tab.revision, 1, String::new(), String::new()))
        },
    ];
    let before = agent.app.tab.doc.clone();
    let mut waits = Vec::new();
    for gate in gates {
        gate(&mut agent.app, true);
        let edit = agent.delete(&shared, 3, "busy");
        let result = agent.call("apply", edit).await;
        assert_eq!(code(&result), "busy", "{result}");
        assert_eq!(result["error"]["retryable"], true);
        waits.push(result["error"]["retry_after_ms"].as_u64().unwrap());
        gate(&mut agent.app, false);
        assert_eq!(agent.app.tab.doc, before);
        assert_eq!(agent.frames(), 0);
    }
    assert_eq!(waits, [250, 500, 1000, 2000, 4000, 4000, 4000, 4000]);

    // A landed edit starts the wait over.
    let edit = agent.delete(&shared, 3, "busy");
    assert_eq!(agent.call("apply", edit).await["value"]["recorded"], true);
    agent.app.updates.open = true;
    let edit = agent.delete(&shared, 2, "again");
    assert_eq!(
        agent.call("apply", edit).await["error"]["retry_after_ms"],
        250
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_user_edit_after_the_snapshot_makes_the_edit_stale() {
    let mut agent = Agent::new(chain());
    let shared = agent.share().await;
    let call = agent.spawn("apply", agent.delete(&shared, 3, "late"));
    let result = agent
        .pump(call, |app, kind, when| {
            if kind == Kind::Commit && when == When::Before {
                human_edit(app);
            }
        })
        .await;
    assert_eq!(code(&result), "stale", "{result}");
    assert_eq!(result["error"]["retryable"], false);
    assert_eq!(
        result["error"]["current_revision"],
        agent.app.tab.revision.to_string()
    );
    assert!(agent.app.tab.doc.atom(3).is_some());
    assert_eq!(agent.frames(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_label_refresh_at_the_same_revision_is_a_retryable_stale_then_one_step() {
    use iced::futures::StreamExt;
    // A hydroxyl whose implicit hydrogen label the refresh adds.
    let mut agent = Agent::new(chain());
    let shared = agent.share().await;
    agent.app.tab.labels_dirty = true;
    let mut labels = iced_runtime::task::into_stream(agent.app.start_label_refresh())
        .expect("The label refresh starts");
    let Some(iced_runtime::Action::Output(Message::LabelsReady(key, result))) = labels.next().await
    else {
        panic!("The label task returns its completion");
    };
    let mut ready = Some((key, result));
    let revision = agent.app.tab.revision;
    let generation = agent.app.tab.label_generation;
    let edit = agent.delete(&shared, 1, "labels");
    let call = agent.spawn("apply", edit.clone());
    let stale = agent
        .pump(call, |app, kind, when| {
            if kind == Kind::Commit
                && when == When::Before
                && let Some((key, result)) = ready.take()
            {
                app.labels_ready(key, result);
            }
        })
        .await;
    assert_eq!(code(&stale), "stale", "{stale}");
    assert_eq!(stale["error"]["retryable"], true);
    assert_eq!(agent.app.tab.revision, revision);
    assert_eq!(agent.app.tab.label_generation, generation + 1);
    assert_eq!(agent.frames(), 0);

    // The same call again prepares against the refreshed drawing.
    let refreshed = agent.app.tab.doc.clone();
    let landed = agent.call("apply", edit).await;
    assert_eq!(landed["value"]["recorded"], true, "{landed}");
    assert_eq!(agent.frames(), 1);
    assert_eq!(agent.app.tab.history.peek(false), Some(&refreshed));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn revoke_or_disconnect_before_the_claim_leaves_the_canvas_unchanged() {
    let mut agent = Agent::new(chain());
    let shared = agent.share().await;
    let before = agent.app.tab.doc.clone();
    let (who, tab) = (agent.who(), agent.app.tab.id);
    let call = agent.spawn("apply", agent.delete(&shared, 3, "revoked"));
    let result = agent
        .pump(call, |app, kind, when| {
            if kind == Kind::Commit && when == When::Before {
                let _ = app.update(Message::Agent(Action::Revoke(who.clone(), tab)));
            }
        })
        .await;
    assert_eq!(code(&result), "unknown_document", "{result}");
    assert_eq!(agent.app.tab.doc, before);
    assert_eq!(agent.frames(), 0);

    // An insert whose live source is revoked mid-edit changes nothing either.
    let mut agent = Agent::new(chain());
    agent.app.add_tab();
    agent.app.tab.doc = chain();
    let listed = agent.allow(Some(Access::Edit), true).await;
    let (source, target) = (handle(&listed, 0), handle(&listed, 1));
    let source_tab = agent.app.tabs.background[0].id;
    let who = agent.who();
    let insert = json!({
        "document": target, "edit": "insert", "source": source,
        "base_revision": agent.app.tab.revision.to_string(), "idempotency_key": "copy",
    });
    let call = agent.spawn("apply", insert);
    let result = agent
        .pump(call, |app, kind, when| {
            if kind == Kind::Commit && when == When::Before {
                let _ = app.update(Message::Agent(Action::Revoke(who.clone(), source_tab)));
            }
        })
        .await;
    assert_eq!(code(&result), "unknown_document", "{result}");
    assert_eq!(agent.app.tab.doc, chain());

    // Disconnect ends the connection's access to every tab.
    let call = agent.spawn("apply", agent.delete(&target, 3, "gone"));
    let result = agent
        .pump(call, |app, kind, when| {
            if kind == Kind::Commit && when == When::Before {
                let _ = app.update(Message::Agent(Action::Disconnect(who.clone())));
            }
        })
        .await;
    assert_eq!(code(&result), "unknown_document", "{result}");
    assert_eq!(agent.app.tab.doc, chain());
    assert_eq!(
        code(&agent.call("document_list", json!({})).await),
        "unknown_document"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn background_tabs_take_edits_and_a_closed_or_reset_tab_loses_its_grant() {
    let mut agent = Agent::new(chain());
    agent.app.add_tab();
    let listed = agent.allow(Some(Access::Edit), true).await;
    let (background, front) = (handle(&listed, 0), handle(&listed, 1));
    let back = agent.app.tabs.background[0].id;
    let base = agent.app.tabs.background[0].revision;

    let edit = json!({
        "document": background, "edit": "delete", "ids": ["3"],
        "base_revision": base.to_string(), "idempotency_key": "back",
    });
    assert_eq!(agent.call("apply", edit).await["value"]["recorded"], true);
    let tab = &agent.app.tabs.background[0];
    assert_eq!(tab.id, back);
    assert!(tab.doc.atom(3).is_none());
    assert_eq!(tab.history.operation(false), Some(OPERATION));
    assert_eq!(agent.app.tab.doc, Document::default());
    assert_eq!(agent.frames(), 0);

    // Save As only renames the drawing: the grant stays.
    agent.app.tabs.background[0].path = Some("renamed.rsk".into());
    let edit = json!({
        "document": background, "edit": "delete", "ids": ["2"],
        "base_revision": (base + 1).to_string(), "idempotency_key": "renamed",
    });
    assert_eq!(agent.call("apply", edit).await["value"]["recorded"], true);

    // A new drawing in the front tab is not the drawing that was shared.
    agent.app.reset_tab();
    let edit = agent.delete(&front, 1, "reset");
    assert_eq!(code(&agent.call("apply", edit).await), "unknown_document");
    agent.app.tabs.background.retain(|tab| tab.id != back);
    agent.app.tabs.active = 0;
    let edit = json!({
        "document": background, "edit": "delete", "ids": ["1"],
        "base_revision": (base + 2).to_string(), "idempotency_key": "closed",
    });
    assert_eq!(code(&agent.call("apply", edit).await), "unknown_document");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn deleted_objects_leave_the_selection_and_the_picked_bond() {
    let mut agent = Agent::new(chain());
    let shared = agent.share().await;
    agent.app.tab.selected = vec![2, 3];
    agent.app.tab.selected_bond = Some(((2, 3), agent.app.tab.file_epoch));
    let selection = agent.call("selection", json!({"handle": shared})).await;
    assert_eq!(
        selection["value"]["selected_ids"],
        json!(["2", "3"]),
        "{selection}"
    );
    assert!(
        !selection["value"]["selected_bond"].is_null(),
        "{selection}"
    );

    let edit = agent.delete(&shared, 3, "selected");
    assert_eq!(agent.call("apply", edit).await["value"]["recorded"], true);
    assert_eq!(agent.app.tab.selected, [2]);
    assert_eq!(agent.app.tab.selected_bond, None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_panic_while_landing_restores_the_drawing_and_a_retry_applies_once() {
    for stage in [1, 2] {
        let mut agent = Agent::new(chain());
        let shared = agent.share().await;
        human_edit(&mut agent.app);
        let (before, frames, revision) = (
            agent.app.tab.doc.clone(),
            agent.frames(),
            agent.app.tab.revision,
        );
        let edit = agent.delete(&shared, 3, "panics");
        PANIC_AT.with(|at| at.set(stage));
        let failed = agent.call("apply", edit.clone()).await;
        assert_eq!(code(&failed), "failed", "stage {stage}: {failed}");
        assert_eq!(agent.app.tab.doc, before, "stage {stage}");
        assert_eq!(agent.frames(), frames, "stage {stage}");
        assert_eq!(agent.app.tab.history.operation(false), None);
        assert_eq!(agent.app.tab.revision, revision);

        // Nothing changed and nothing was stored: the same call lands once.
        assert_eq!(
            agent.call("apply", edit.clone()).await["value"]["recorded"],
            true
        );
        // And a retry after that replays its receipt, never a second edit.
        assert_eq!(agent.call("apply", edit).await["value"]["recorded"], true);
        assert_eq!(agent.frames(), frames + 1);
        assert_eq!(agent.app.tab.history.peek(false), Some(&before));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_panic_after_the_step_is_recorded_keeps_the_users_undo_and_redo() {
    let mut agent = Agent::new(chain());
    let shared = agent.share().await;
    human_edit(&mut agent.app);
    human_edit(&mut agent.app);
    let _ = agent.app.update(Message::Undo);
    let history = |app: &App| {
        let history = &app.tab.history;
        let undo: Vec<_> = history.undo_frames().cloned().collect();
        let redo: Vec<_> = history.redo_frames().cloned().collect();
        (undo, redo)
    };
    let before = history(&agent.app);
    assert_eq!(before.1.len(), 1);
    PANIC_AT.with(|at| at.set(2));
    let edit = agent.delete(&shared, 3, "panics");
    assert_eq!(code(&agent.call("apply", edit).await), "failed");
    assert_eq!(history(&agent.app), before);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reset_or_closed_tab_drops_its_grant_at_once() {
    let mut agent = Agent::new(chain());
    agent.app.add_tab();
    agent.app.tab.doc = chain();
    agent.allow(Some(Access::Edit), true).await;
    let front = tab_key(&agent.app.tab);
    let back = tab_key(&agent.app.tabs.background[0]);
    agent.app.reset_tab();
    assert!(
        agent.store.revoke_tab(front).is_none(),
        "reset keeps the grant"
    );
    // A saved tab behind the front closes where it is, without asking.
    agent.app.tabs.background[0].edited = false;
    let _ = agent
        .app
        .update(Message::Tabs(crate::app::tabs::Action::Close(Some(TabId(
            back.id,
        )))));
    assert!(agent.app.tab_index(TabId(back.id)).is_none());
    assert!(
        agent.store.revoke_tab(back).is_none(),
        "close keeps the grant"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn disconnect_drops_the_connections_receipts() {
    let mut agent = Agent::new(chain());
    let shared = agent.share().await;
    let edit = agent.delete(&shared, 3, "kept");
    assert_eq!(agent.call("apply", edit).await["value"]["recorded"], true);
    assert_eq!(agent.app.tab.agent_receipts.0.len(), 1);
    let _ = agent
        .app
        .update(Message::Agent(Action::Disconnect(agent.who())));
    assert!(agent.app.tab.agent_receipts.0.is_empty());
}

#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn turning_connections_off_ends_grants_prompts_and_receipts() {
    let mut agent = Agent::new(chain());
    let shared = agent.share().await;
    let edit = agent.delete(&shared, 3, "kept");
    assert_eq!(agent.call("apply", edit).await["value"]["recorded"], true);
    let _ = agent.app.update(Message::Agent(Action::Pill));
    let _ = agent
        .app
        .update(Message::Agent(Action::AllowConnections(false)));
    assert!(agent.store.is_disconnected());
    assert!(agent.app.agent.connections.is_empty());
    assert!(!agent.app.agent.popover);
    assert!(agent.app.tab.agent_receipts.0.is_empty());
    assert_eq!(
        code(&agent.call("document_list", json!({})).await),
        "unknown_document"
    );
    assert!(
        agent.app.agent.connections.is_empty(),
        "never registered again"
    );

    // A prompt waiting for the user goes, and its call ends.
    let mut agent = Agent::new(chain());
    let call = agent.spawn("document_list", json!({}));
    let who = agent.who();
    let result = agent
        .pump(call, |app, kind, when| {
            if kind == Kind::Consent && when == When::After {
                assert!(app.agent.asking(&who));
                let _ = app.update(Message::Agent(Action::AllowConnections(false)));
            }
        })
        .await;
    assert_ne!(code(&result), "ok", "{result}");
    assert!(agent.app.agent.prompt().is_none());
    assert!(agent.app.agent.connections.is_empty());
}

#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
#[test]
fn turning_connections_on_reports_a_failure() {
    let (mut app, _) = App::new();
    START_FAILS.with(|fails| fails.set(true));
    let _ = app.update(Message::Agent(Action::AllowConnections(true)));
    assert!(app.error);
    assert!(app.status.contains("refused"), "{}", app.status);
    let _ = app.update(Message::Agent(Action::AllowConnections(true)));
    assert!(!app.error);
    assert_eq!(app.status, "Agents can connect");
}

#[test]
fn receipts_stay_within_a_total_count_and_size_per_tab() {
    let result = |bytes: usize| {
        Arc::new(ToolResult::valid(
            json!({"pad": "x".repeat(bytes)}),
            vec![],
            reshiki_agent::envelope::Versions::current("1.2.3"),
        ))
    };
    let key = |n: usize| IdempotencyKey {
        key: n.to_string(),
        digest: 0,
    };
    let mut receipts = Receipts::default();
    for n in 0..(RECEIPTS_PER_TAB + 10) {
        receipts.store(Principal::new(&format!("c{}", n % 8)), key(n), result(10));
    }
    assert_eq!(receipts.0.len(), RECEIPTS_PER_TAB);
    let mut receipts = Receipts::default();
    for n in 0..8 {
        receipts.store(Principal::new("c"), key(n), result(RECEIPT_BYTES / 3));
    }
    assert!(receipts.bytes() <= RECEIPT_BYTES, "{}", receipts.bytes());
    // The newest receipt is always kept, however large.
    receipts.store(Principal::new("c"), key(99), result(RECEIPT_BYTES * 2));
    assert_eq!(receipts.0.len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_replaced_object_leaves_the_selection_even_when_its_id_is_reused() {
    let mut agent = Agent::new(chain());
    let shared = agent.share().await;
    let imported = agent
        .call("import", json!({"format": "smiles", "text": "N"}))
        .await;
    let scratch = imported["value"]["document"].as_str().unwrap().to_owned();
    agent.app.tab.selected = vec![3];
    let insert = json!({
        "document": shared, "edit": "insert", "source": scratch, "ids": ["3"],
        "base_revision": agent.app.tab.revision.to_string(), "idempotency_key": "reuse",
    });
    let result = agent.call("apply", insert).await;
    assert_eq!(result["value"]["recorded"], true, "{result}");
    assert!(
        agent.app.tab.selected.is_empty(),
        "{:?} {result}",
        agent.app.tab.selected
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_held_pointer_and_a_save_of_the_tab_are_busy() {
    let mut agent = Agent::new(chain());
    let shared = agent.share().await;
    let gates: [fn(&mut App, bool); 2] = [
        |app, on| {
            if on {
                app.canvas_pointer.press();
            } else {
                app.canvas_pointer.forget();
            }
        },
        |app, on| {
            app.file_io.saving = on;
            app.file_io.saving_tab = on.then_some(app.tab.id);
        },
    ];
    for gate in gates {
        gate(&mut agent.app, true);
        let edit = agent.delete(&shared, 3, "held");
        assert_eq!(code(&agent.call("apply", edit).await), "busy");
        gate(&mut agent.app, false);
    }
    assert!(agent.app.tab.doc.atom(3).is_some());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_open_hue_preview_and_a_half_placed_arrow_are_busy() {
    use crate::app::color_popover::Action as Popover;
    let mut agent = Agent::new(chain());
    let shared = agent.share().await;
    for action in [Popover::Color, Popover::EditHues, Popover::Chip(4)] {
        let _ = agent.app.update(Message::StyleMenu(action));
    }
    let edit = agent.delete(&shared, 3, "hues");
    assert_eq!(code(&agent.call("apply", edit).await), "busy");
    let _ = agent.app.update(Message::StyleMenu(Popover::Cancel));
    let _ = agent.app.update(Message::Escape);

    let atom = agent.app.tab.doc.atom(1).unwrap().position;
    let pick = reshiki::arrow_anchors::pick(&agent.app.tab.doc, atom, 10.).unwrap();
    agent.app.tab.arrows.begin_source(pick);
    let edit = agent.delete(&shared, 3, "arrow");
    assert_eq!(code(&agent.call("apply", edit).await), "busy");
    assert!(agent.app.tab.doc.atom(3).is_some());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_panic_while_landing_leaves_every_follow_up_untouched() {
    let mut agent = Agent::new(chain());
    let shared = agent.share().await;
    agent.app.tab.chemistry_notice = Some("kept".into());
    agent.app.status = "kept".into();
    let revision = agent.app.tab.revision;
    PANIC_AT.with(|at| at.set(2));
    let edit = agent.delete(&shared, 3, "side effects");
    assert_eq!(code(&agent.call("apply", edit.clone()).await), "failed");
    assert_eq!(agent.app.tab.chemistry_notice.as_deref(), Some("kept"));
    assert_eq!(agent.app.status, "kept");
    assert_eq!(agent.app.tab.revision, revision);
    // Nothing changed, so the same call lands once.
    assert_eq!(agent.call("apply", edit).await["value"]["recorded"], true);
    assert_eq!(agent.frames(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_edit_refreshes_the_numeric_fields_like_any_edit() {
    use crate::app::numeric_transforms::{Action as Numeric, Field};
    use reshiki::graphics::{Graphic, GraphicKind};
    let mut doc = Document::default();
    for (id, x) in [(1, 0.), (2, 120.)] {
        doc.graphics.push(Graphic::dragged(
            id,
            GraphicKind::Rectangle,
            Point::new(x, 0.),
            Point::new(x + 60., 40.),
            Default::default(),
            Default::default(),
            false,
        ));
    }
    let mut agent = Agent::new(doc);
    let shared = agent.share().await;
    agent.app.tab.selected = vec![1, 2];
    agent.app.sync_numeric_transforms();
    let edit = agent.delete(&shared, 2, "one");
    assert_eq!(agent.call("apply", edit).await["value"]["recorded"], true);
    assert_eq!(agent.app.tab.selected, [1]);
    // Return in the Width field applies what it shows: the survivor's own
    // width, so nothing changes.
    let survivor = agent.app.tab.doc.clone();
    let _ = agent
        .app
        .update(Message::NumericTransform(Numeric::Apply(Field::Width)));
    assert_eq!(agent.app.tab.doc, survivor);
}

#[test]
fn the_agent_is_named_as_its_client_calls_itself() {
    assert_eq!(label(Some("claude-code")), "Claude Code");
    assert_eq!(label(Some("codex-mcp-client")), "Codex");
    assert_eq!(label(Some("my-agent")), "my-agent");
    assert_eq!(label(Some("codex-impostor")), "codex-impostor");
    assert_eq!(label(None), "Agent");
    // Characters that hide or reorder text never reach the banner.
    let store = connect(mpsc::channel(1).0);
    store.set_client("claude\u{202E}-code\u{200B}\n");
    assert_eq!(store.client(), Some("claude-code"));
}

/// A tab switch, through `update` as a click on the tab would.
fn bring_forward(app: &mut App, id: TabId) {
    let _ = app.update(Message::Tabs(crate::app::tabs::Action::Select(id)));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_banner_asks_again_for_a_drawing_brought_forward() {
    let mut agent = Agent::new(chain());
    let first = agent.app.tab.id;
    agent.app.add_tab();
    let second = agent.app.tab.id;
    let call = agent.spawn("document_list", json!({}));
    let who = agent.who();
    agent
        .pump(call, |app, kind, when| {
            if kind != Kind::Consent || when != When::After {
                return;
            }
            std::thread::sleep(ACTIVATION + Duration::from_millis(100));
            // The first drawing comes forward just before the click: the
            // banner now asks for it, and ignores that click.
            bring_forward(app, first);
            assert_eq!(
                app.status,
                format!("Agent is asking for {}", app.tab.name())
            );
            let _ = app.update(Message::Agent(Action::Banner(Some(Access::Edit))));
            assert!(app.agent.asking(&who));
            std::thread::sleep(ACTIVATION + Duration::from_millis(100));
            // A switch that skips `update`'s tail, as resolving a GitHub
            // conflict does: the click asks afresh instead of answering.
            let index = app.tab_index(second).unwrap();
            app.select_tab(index);
            let _ = app.update(Message::Agent(Action::Banner(Some(Access::Edit))));
            assert!(app.agent.asking(&who));
            std::thread::sleep(ACTIVATION + Duration::from_millis(100));
            let _ = app.update(Message::Agent(Action::Banner(Some(Access::Edit))));
        })
        .await;
    assert_eq!(agent.app.agent_shared(second), Some(Access::Edit));
    assert_eq!(agent.app.agent_shared(first), None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_banner_left_by_a_call_that_gave_up_changes_nothing() {
    let mut agent = Agent::new(chain());
    let who = agent.who();
    let request = RequestId::Int(-1);
    let host = Arc::clone(&agent.host);
    let call = tokio::spawn({
        let (who, request) = (who.clone(), request.clone());
        async move {
            let call = Call {
                principal: who,
                request,
                tool: "document_list".into(),
                arguments: json!({}),
                progress: None,
            };
            let _ = host.call(call).await;
            Value::Null
        }
    });
    let host = Arc::clone(&agent.host);
    agent
        .pump(call, |app, kind, when| {
            if kind != Kind::Consent || when != When::After {
                return;
            }
            host.cancel(&who, &request);
            let gave_up = Instant::now();
            while app.agent.prompt().is_some() {
                assert!(gave_up.elapsed() < Duration::from_secs(5));
                std::thread::sleep(Duration::from_millis(5));
            }
            std::thread::sleep(ACTIVATION + Duration::from_millis(100));
            let _ = app.update(Message::Agent(Action::Banner(Some(Access::Edit))));
        })
        .await;
    assert_eq!(agent.app.agent_shared(agent.app.tab.id), None);
    assert_eq!(
        agent.store.consent(),
        reshiki_agent::ops::live::Consent::Unrequested
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_banner_ignores_early_clicks_then_shares_what_its_menu_says() {
    let mut agent = Agent::new(chain());
    agent.app.add_tab();
    agent.app.tab.doc = chain();
    agent.store.set_client("claude-code");
    let call = agent.spawn("document_list", json!({}));
    let who = agent.who();
    let mut named = false;
    let listed = agent
        .pump(call, |app, kind, when| {
            if kind == Kind::Transport && when == When::After {
                assert_eq!(app.status, "Claude Code connected", "announced once named");
                named = true;
            }
            if kind != Kind::Consent || when != When::After {
                return;
            }
            assert!(app.agent_pill().is_some(), "the pill shows while it asks");
            assert_eq!(
                app.status,
                format!("Claude Code is asking for {}", app.tab.name())
            );
            // A click right as the banner appears does not answer it.
            let _ = app.update(Message::Agent(Action::Banner(Some(Access::Edit))));
            assert!(app.agent.asking(&who));
            let _ = app.update(Message::Agent(Action::Scope(Sharing::AllTabs)));
            std::thread::sleep(ACTIVATION + Duration::from_millis(100));
            let _ = app.update(Message::Agent(Action::Banner(Some(Access::Edit))));
            assert!(!app.agent.asking(&who));
        })
        .await;
    assert_eq!(
        listed["value"]["documents"].as_array().unwrap().len(),
        2,
        "{listed}"
    );
    let tabs: Vec<_> = agent.app.strip().map(|tab| tab.id).collect();
    for id in tabs {
        assert_eq!(agent.app.agent_shared(id), Some(Access::Edit));
        // Spoken in the tab's accessible name, and shown as its tooltip.
        assert_eq!(
            agent.app.agent_tab_access(id).as_deref(),
            Some("shared with Claude Code, which can edit it")
        );
        assert_eq!(
            agent.app.agent_tab_mark(id).map(|(_, tip)| tip).as_deref(),
            Some("Shared with Claude Code, which can edit it")
        );
    }
    assert_eq!(
        agent.app.status,
        "Claude Code can edit 2 tabs · each edit is one Undo step"
    );
    // The menu goes back to this tab for the next prompt.
    assert_eq!(agent.app.agent.scope, Sharing::ThisTab);
    assert!(named, "the name reaches the app");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_request_answered_before_it_arrives_goes_on_at_once() {
    let mut agent = Agent::new(chain());
    let front = tab_key(&agent.app.tab);
    let store = Arc::clone(&agent.store);
    let call = agent.spawn("document_list", json!({}));
    let listed = agent
        .pump(call, |app, kind, when| {
            // As a click on a banner an earlier call left would.
            if kind == Kind::Consent && when == When::Before {
                assert!(store.allow(&[front], Access::Read));
            }
            if kind == Kind::Consent && when == When::After {
                assert!(app.agent.prompt().is_none(), "no banner for it");
            }
        })
        .await;
    assert_eq!(
        listed["value"]["documents"].as_array().unwrap().len(),
        1,
        "{listed}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn denying_in_the_banner_shares_nothing() {
    let mut agent = Agent::new(chain());
    let call = agent.spawn("document_list", json!({}));
    let refused = agent
        .pump(call, |app, kind, when| {
            if kind == Kind::Consent && when == When::After {
                std::thread::sleep(ACTIVATION + Duration::from_millis(100));
                let _ = app.update(Message::Agent(Action::Banner(None)));
            }
        })
        .await;
    assert_eq!(code(&refused), "rejected");
    assert_eq!(agent.app.agent_shared(agent.app.tab.id), None);
    assert_eq!(agent.app.status, "Agent was not given access");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_access_list_revokes_disconnects_and_escape_returns_to_the_drawing() {
    let mut agent = Agent::new(chain());
    agent.app.add_tab();
    agent.app.tab.doc = chain();
    agent.allow(Some(Access::Edit), true).await;
    let who = agent.who();
    let (front, back) = (agent.app.tab.id, agent.app.tabs.background[0].id);
    let _ = agent.app.update(Message::Agent(Action::Pill));
    assert!(agent.app.agent.popover);
    // Escape closes it and hands the keyboard back to the drawing.
    let task = agent.app.update(Message::Agent(Action::ClosePopover));
    assert!(!agent.app.agent.popover);
    assert!(task.units() > 0, "focus returns to the drawing");
    // A click elsewhere only hides it.
    let _ = agent.app.update(Message::Agent(Action::Pill));
    let task = agent.app.update(Message::Agent(Action::HidePopover));
    assert!(!agent.app.agent.popover);
    assert_eq!(task.units(), 0);

    let _ = agent.app.update(Message::Agent(Action::Pill));
    let _ = agent
        .app
        .update(Message::Agent(Action::Revoke(who.clone(), back)));
    assert_eq!(agent.app.agent_shared(back), None);
    assert_eq!(agent.app.agent_shared(front), Some(Access::Edit));
    assert!(
        agent
            .store
            .revoke_tab(tab_key(&agent.app.tabs.background[0]))
            .is_none()
    );
    // With no tab left, the agent's next document call asks again.
    let _ = agent
        .app
        .update(Message::Agent(Action::Revoke(who.clone(), front)));
    let listed = agent.allow(Some(Access::Read), false).await;
    assert_eq!(code(&listed), "ok");
    assert_eq!(agent.app.agent_shared(front), Some(Access::Read));
    // Disconnected from the other tab, the front one's kept status goes too:
    // brought back, it never claims access that ended.
    bring_forward(&mut agent.app, back);
    let _ = agent.app.update(Message::Agent(Action::Disconnect(who)));
    assert!(agent.app.agent_pill().is_none());
    assert!(!agent.app.agent.popover);
    assert_eq!(agent.app.status, "Agent disconnected");
    bring_forward(&mut agent.app, front);
    assert_eq!(agent.app.status, "");
}

/// Renders the consent UI as the PR's evidence: before an agent attaches,
/// connected, asking, allowed and the access list.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "Writes PNG evidence to RESHIKI_AGENT_QA_DIR"]
async fn consent_ui_evidence() {
    use crate::app::drawing_polish_qa::Ui;
    use crate::appearance::Mode;
    use reshiki::canvas_theme::CanvasTheme;
    let directory = std::env::var_os("RESHIKI_AGENT_QA_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("reshiki-agent-qa"));
    std::fs::create_dir_all(&directory).unwrap();
    let size = iced::Size::new(1280., 820.);
    let doc = Document::from_json(include_bytes!(
        "../../../tests/fixtures/esterification-scheme.rsk"
    ))
    .unwrap();
    let mut agent = Agent::new(doc);
    let app = &mut agent.app;
    app.recovered.clear();
    app.appearance.mode = Mode::Light;
    app.tab.path = Some("Esterification.rsk".into());
    app.tab.saved = app.tab.doc.clone();
    app.tab.labels_dirty = false;
    app.fit();
    let front = app.tab.id;
    app.add_tab();
    let index = app.tab_index(front).unwrap();
    app.select_tab(index);
    let mut ui = Ui::new(size, false).await;
    let shot = |ui: &mut Ui, app: &App, name: &str| {
        ui.capture(app, Some(&directory.join(name)));
    };
    shot(&mut ui, &agent.app, "1-before.png");
    agent.store.set_client("claude-code");
    let named = agent.receiver.try_recv().unwrap();
    let _ = agent.app.update(Message::Agent(Action::Request(named)));
    shot(&mut ui, &agent.app, "2-connected.png");
    let call = agent.spawn("document_list", json!({}));
    let mut asked = false;
    agent
        .pump(call, |app, kind, when| {
            if kind == Kind::Consent && when == When::After && !asked {
                asked = true;
                std::thread::sleep(ACTIVATION + Duration::from_millis(100));
                ui.capture(app, Some(&directory.join("3-asking.png")));
                let original_canvas = app.tab.doc.canvas_theme;
                for (mode, interface) in [(Mode::Light, "light"), (Mode::Dark, "dark")] {
                    app.appearance.mode = mode;
                    for (canvas, paper) in
                        [(CanvasTheme::Light, "light"), (CanvasTheme::Dark, "dark")]
                    {
                        app.tab.doc.canvas_theme = canvas;
                        app.tab.saved.canvas_theme = canvas;
                        let variant =
                            directory.join(format!("interface-{interface}-canvas-{paper}"));
                        std::fs::create_dir_all(&variant).unwrap();
                        ui.capture(app, Some(&variant.join("3-asking.png")));
                    }
                }
                app.appearance.mode = Mode::Light;
                app.tab.doc.canvas_theme = original_canvas;
                app.tab.saved.canvas_theme = original_canvas;
                let _ = app.update(Message::Agent(Action::Banner(Some(Access::Edit))));
            }
        })
        .await;
    shot(&mut ui, &agent.app, "4-allowed.png");
    let _ = agent.app.update(Message::Agent(Action::Pill));
    shot(&mut ui, &agent.app, "5-access-list.png");
}
