use super::*;
use crate::{
    document::Point,
    envelope::Versions,
    ops::{
        calculate::{
            CalcFuture, CalcRequest, Calculations, DrawingTools, Engine, orbitals, scheme,
        },
        catalog::ATTACH_RESULTS,
        headless::HeadlessHost,
        host::{Call, ToolHost},
        naming::{Named, Naming, NamingFuture, Resolved},
        progress::Monotonic,
        store::Applied,
        wire::RequestId,
    },
    transaction,
};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    sync::{
        Weak,
        atomic::{AtomicUsize, Ordering},
    },
};

const FIRST: TabKey = TabKey { id: 10, epoch: 2 };
const SECOND: TabKey = TabKey { id: 11, epoch: 7 };
const RESET: TabKey = TabKey { id: 10, epoch: 3 };

/// The store whose prompt is answered, and the answer or why there is none.
type Answer = (Weak<CompositeStore>, Result<Access, ErrorKind>);

struct Tabs {
    doc: Arc<Document>,
    ids: Vec<u64>,
    bond: Option<(u64, u64)>,
    revoke_on_snapshot: Mutex<Option<Weak<CompositeStore>>>,
    commits: AtomicUsize,
    receipt: Mutex<Option<(IdempotencyKey, Arc<ToolResult>)>>,
    /// The store whose consent prompt the user answers, and how: allow these
    /// tabs, deny, or leave it unanswered until the deadline.
    answer: Mutex<Option<Answer>>,
    /// Revokes this tab as the edit lands, before its result is sent.
    revoke_on_commit: Mutex<Option<(Weak<CompositeStore>, TabKey)>>,
}

impl Tabs {
    fn new(doc: Document) -> Self {
        Self {
            doc: Arc::new(doc),
            ids: vec![],
            bond: None,
            revoke_on_snapshot: Mutex::new(None),
            commits: AtomicUsize::new(0),
            receipt: Mutex::new(None),
            answer: Mutex::new(None),
            revoke_on_commit: Mutex::new(None),
        }
    }
}

impl LiveTabs for Tabs {
    fn consent(&self, req: &Req) -> Result<(), OpError> {
        let Some((store, access)) = self.answer.lock().unwrap().take() else {
            // The user leaves the prompt unanswered until the deadline.
            return Err(OpError::new(ErrorKind::Timeout, "no answer"));
        };
        let store = store.upgrade().unwrap();
        assert!(req.deadline.is_some());
        let access = access.map_err(|kind| OpError::new(kind, "no answer"))?;
        store.allow(&[FIRST], access);
        Ok(())
    }

    fn list(&self, _req: &Req, _grants: &[LiveGrant]) -> Result<Vec<TabListing>, OpError> {
        // Simulate a concurrently reset tab and an unshared tab.
        Ok([SECOND, FIRST, RESET]
            .into_iter()
            .map(|tab| TabListing {
                tab,
                revision: Revision(3),
                objects: super::super::budget::objects(&self.doc),
                title: format!("Drawing {}", tab.id),
                active: tab == FIRST,
                dirty: tab == FIRST,
                selected: tab == FIRST,
            })
            .collect())
    }

    fn snapshot(
        &self,
        _req: &Req,
        grant: &LiveGrant,
        scope: SnapshotScope<'_>,
        max_objects: usize,
    ) -> Result<Selected, OpError> {
        assert_eq!(max_objects, 20_000);
        let doc = match scope {
            SnapshotScope::Inspect(ids) => {
                let ids: Vec<_> = ids.iter().map(|id| id.0).collect();
                Arc::new(crate::editing::selection(&self.doc, &ids))
            }
            _ => self.doc.clone(),
        };
        if let Some(store) = self.revoke_on_snapshot.lock().unwrap().take() {
            assert_eq!(
                store.upgrade().unwrap().revoke_tab(grant.tab).unwrap(),
                *grant
            );
        }
        Ok(Selected {
            snapshot: Snapshot {
                handle: grant.handle.clone(),
                kind: HandleKind::Live,
                doc,
                revision: Revision(3),
                label_generation: 0,
            },
            ids: self.ids.clone(),
            bond: self.bond,
        })
    }

    fn receipt(
        &self,
        _req: &Req,
        _grant: &LiveGrant,
        key: &IdempotencyKey,
    ) -> Result<Option<Arc<ToolResult>>, OpError> {
        Ok(self
            .receipt
            .lock()
            .unwrap()
            .as_ref()
            .and_then(|(saved, result)| (saved == key).then(|| result.clone())))
    }

    fn commit(
        &self,
        _req: &Req,
        _grant: &LiveGrant,
        change: Change,
    ) -> Result<Arc<ToolResult>, OpError> {
        assert!(matches!(change.edit, Edit::Replace { .. }));
        self.commits.fetch_add(1, Ordering::SeqCst);
        let result = Arc::new((change.receipt)(&Applied {
            revision: Revision(change.base.0 + 1),
            recorded: true,
            chemistry_changed: false,
            label_notice: None,
        }));
        *self.receipt.lock().unwrap() = Some((change.key.unwrap(), result.clone()));
        if let Some((store, tab)) = self.revoke_on_commit.lock().unwrap().take() {
            store.upgrade().unwrap().revoke_tab(tab).unwrap();
        }
        Ok(result)
    }
}

fn chain() -> Document {
    let mut doc = Document::default();
    let a = doc.add_atom("C", Point::new(0., 0.));
    let b = doc.add_atom("C", Point::new(42., 0.));
    let c = doc.add_atom("O", Point::new(84., 0.));
    doc.add_bond(a, b, 1, "plain");
    doc.add_bond(b, c, 1, "plain");
    doc
}

fn setup(tabs: Arc<Tabs>) -> (Principal, Arc<CompositeStore>, HeadlessHost) {
    let store = Arc::new(CompositeStore::new(tabs));
    let who = store.principal().clone();
    let host = HeadlessHost::attached("1.2.3", store.clone());
    (who, store, host)
}

fn call(who: &Principal, tool: &str, args: Value) -> Call {
    Call {
        principal: who.clone(),
        request: RequestId::Int(1),
        tool: tool.into(),
        arguments: args,
        progress: None,
    }
}

async fn invoke(host: &HeadlessHost, who: &Principal, tool: &str, args: Value) -> ToolResult {
    host.call(call(who, tool, args)).await.unwrap()
}

fn ok(result: ToolResult) -> Value {
    assert!(!result.is_error, "{:?}", result.value);
    let envelope = Value::Object(result.value);
    assert_fields(&envelope, "{validation, value, versions, warnings}");
    envelope["value"].clone()
}

fn error(result: &ToolResult, expected: ErrorKind) {
    assert!(result.is_error, "{:?}", result.value);
    assert_eq!(
        result.value["error"]["code"],
        expected.code(),
        "{:?}",
        result.value
    );
}

fn assert_fields(value: &Value, description: &'static str) -> &'static str {
    let (keys, prose) = description
        .strip_prefix('{')
        .unwrap()
        .split_once('}')
        .unwrap();
    let documented: BTreeSet<_> = keys.split(',').map(str::trim).collect();
    let actual: BTreeSet<_> = value
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(documented, actual, "{description}");
    prose
}

fn assert_attach_result(tool: &str, value: &Value) -> &'static str {
    let (_, description) = ATTACH_RESULTS
        .iter()
        .find(|(name, _)| *name == tool)
        .unwrap();
    assert_fields(value, description)
}

async fn list(host: &HeadlessHost, who: &Principal) -> Vec<Value> {
    let value = ok(invoke(host, who, "document_list", json!({})).await);
    let prose = assert_attach_result("document_list", &value);
    let (_, row) = prose.split_once("documents is [").unwrap();
    let documents = value["documents"].as_array().unwrap();
    for document in documents {
        assert_fields(document, row);
    }
    documents.clone()
}

async fn allow(
    host: &HeadlessHost,
    who: &Principal,
    store: &CompositeStore,
    tabs: &[TabKey],
    access: Access,
) {
    error(
        &invoke(host, who, "document_list", json!({})).await,
        ErrorKind::Rejected,
    );
    assert_eq!(store.consent(), Consent::Pending);
    store.allow(tabs, access);
    assert_eq!(host.attached_principal(), Some(who));
}

fn handle(entry: &Value) -> DocHandle {
    serde_json::from_value(entry["document"].clone()).unwrap()
}

const XYZ: &str = "3\nwater\nO 0 0 0\nH 0.96 0 0\nH -0.24 0.93 0\n";

#[tokio::test]
async fn catalogs_and_dispatch_are_distinct_and_consent_is_explicit() {
    let (who, store, host) = setup(Arc::new(Tabs::new(chain())));
    let stdio = HeadlessHost::new("1.2.3", Budgets::default());
    assert_eq!(stdio.attached_principal(), None);
    assert_eq!(host.attached_principal(), Some(&who));
    let names = |host: &HeadlessHost| {
        host.catalog()
            .iter()
            .map(|spec| spec.name)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        names(&host),
        [
            "info",
            "document_new",
            "document_list",
            "document_close",
            "import",
            "selection",
            "inspect",
            "analyze",
            "predict_nmr",
            "render",
            "export",
            "compose",
            "apply",
            "label_atoms",
            "convert",
            "name",
            "schema",
            "export_input"
        ]
    );
    for name in ["file_open", "file_save", "read_output"] {
        assert!(names(&stdio).contains(&name));
        assert_eq!(
            host.call(call(&who, name, json!({})))
                .await
                .unwrap_err()
                .kind,
            ErrorKind::UnknownTool
        );
    }
    assert_eq!(
        stdio
            .call(call(&who, "selection", json!({})))
            .await
            .unwrap_err()
            .kind,
        ErrorKind::UnknownTool
    );

    let info = ok(invoke(&host, &who, "info", json!({})).await);
    assert_attach_result("info", &info);
    assert_eq!(info["budgets"]["max_request_bytes"], 4 * 1024 * 1024);
    assert_eq!(info["budgets"]["max_retained_bytes"], 8 * 1024 * 1024);
    for budget in ["max_connection_tickets", "max_app_tickets"] {
        assert!(info["budgets"].get(budget).is_none(), "{budget}");
    }
    assert!(info.get("files").is_none());
    assert!(info.get("grants").is_none());
    ok(invoke(&host, &who, "schema", json!({"name": "sketch"})).await);
    for (tool, args) in [
        (
            "convert",
            json!({"input": {"format": "smiles", "text": "CC"}, "to": "smiles"}),
        ),
        (
            "export_input",
            json!({"xyz": XYZ, "program": "gaussian", "job": "single_point"}),
        ),
    ] {
        error(&invoke(&host, &who, tool, args).await, ErrorKind::Rejected);
        assert_eq!(store.consent(), Consent::Unrequested);
    }
    store.allow(&[FIRST], Access::Edit);
    assert_eq!(store.consent(), Consent::Unrequested);
    error(
        &invoke(&host, &who, "document_list", json!({"unexpected": true})).await,
        ErrorKind::InvalidArguments,
    );
    assert_eq!(store.consent(), Consent::Unrequested);
    error(
        &invoke(&host, &who, "document_list", json!({})).await,
        ErrorKind::Rejected,
    );
    assert_eq!(store.consent(), Consent::Pending);
    error(
        &invoke(&host, &who, "document_new", json!({})).await,
        ErrorKind::Rejected,
    );
    store.deny();
    store.allow(&[FIRST], Access::Edit);
    error(
        &invoke(&host, &who, "document_list", json!({})).await,
        ErrorKind::Rejected,
    );
    assert_eq!(store.consent(), Consent::Denied);
}

#[tokio::test]
async fn the_first_document_call_waits_for_the_answer_to_the_prompt() {
    let tabs = Arc::new(Tabs::new(chain()));
    let (who, store, host) = setup(tabs.clone());
    *tabs.answer.lock().unwrap() = Some((Arc::downgrade(&store), Ok(Access::Read)));
    let listed = list(&host, &who).await;
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(store.consent(), Consent::Allowed);

    // No answer before the deadline: refused, and the prompt stays.
    let (who, store, host) = setup(tabs.clone());
    *tabs.answer.lock().unwrap() = Some((Arc::downgrade(&store), Err(ErrorKind::Timeout)));
    let result = invoke(&host, &who, "document_list", json!({})).await;
    error(&result, ErrorKind::Rejected);
    assert_eq!(result.value["error"]["message"], "No answer in ReShiki");
    assert_eq!(store.consent(), Consent::Pending);
    store.allow(&[FIRST], Access::Read);
    assert_eq!(list(&host, &who).await.len(), 1);

    // A call cancelled while it waits gives up its place: the next document
    // call asks again instead of finding the prompt stuck.
    let (who, store, host) = setup(tabs.clone());
    *tabs.answer.lock().unwrap() = Some((Arc::downgrade(&store), Err(ErrorKind::Cancelled)));
    assert!(
        host.call(call(&who, "document_list", json!({})))
            .await
            .is_err()
    );
    assert_eq!(store.consent(), Consent::Unrequested);
    *tabs.answer.lock().unwrap() = Some((Arc::downgrade(&store), Ok(Access::Read)));
    assert_eq!(list(&host, &who).await.len(), 1);
}

#[tokio::test]
async fn revoking_the_last_tab_asks_again_on_the_next_document_call() {
    let tabs = Arc::new(Tabs::new(chain()));
    let (who, store, host) = setup(tabs.clone());
    allow(&host, &who, &store, &[FIRST, SECOND], Access::Edit).await;
    store.drop_tab_soon(FIRST.id);
    assert_eq!(store.consent(), Consent::Allowed);
    store.drop_tab_soon(SECOND.id);
    assert_eq!(store.consent(), Consent::Unrequested);
    *tabs.answer.lock().unwrap() = Some((Arc::downgrade(&store), Ok(Access::Read)));
    assert_eq!(list(&host, &who).await.len(), 1);
    assert_eq!(store.consent(), Consent::Allowed);
}

#[tokio::test]
async fn an_idempotency_key_that_looks_like_a_handle_is_not_a_handle() {
    let tabs = Arc::new(Tabs::new(chain()));
    let (who, store, host) = setup(tabs.clone());
    allow(&host, &who, &store, &[FIRST], Access::Edit).await;
    let shared = handle(&list(&host, &who).await[0]);
    let edit = json!({"document": shared, "edit": "delete", "ids": ["3"],
                      "base_revision": "3", "idempotency_key": "tab_local-edit"});
    ok(invoke(&host, &who, "apply", edit).await);
    assert_eq!(tabs.commits.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn list_and_revoke_are_scoped_to_the_connection_and_exact_tab_epoch() {
    let tabs = Arc::new(Tabs::new(chain()));
    let (who, store, host) = setup(tabs.clone());
    let (other, other_store, other_host) = setup(tabs);
    assert_ne!(who, other);
    assert_ne!(who, Principal::local());
    assert_ne!(other, Principal::local());
    allow(&host, &who, &store, &[FIRST, SECOND], Access::Read).await;
    allow(&other_host, &other, &other_store, &[FIRST], Access::Edit).await;
    let scratch = ok(invoke(&host, &who, "document_new", json!({})).await)["document"].clone();
    let docs = list(&host, &who).await;
    assert_eq!(docs.len(), 3);
    assert_eq!(
        docs[1],
        json!({"document": docs[1]["document"], "revision": "3", "objects": 5,
               "title": "Drawing 10", "kind": "tab", "access": "read",
               "active": true, "dirty": true, "selected": true})
    );
    assert_eq!(
        docs[2],
        json!({"document": scratch, "revision": "0", "objects": 0,
               "title": "Scratch drawing", "kind": "scratch", "access": "edit",
               "active": false, "dirty": false, "selected": false})
    );
    let read = Req::detached(who.clone(), Access::Read);
    let other_read = Req::detached(other.clone(), Access::Read);
    let first = handle(&docs[1]);
    let second = handle(&docs[0]);
    let other_first = handle(&list(&other_host, &other).await[0]);
    assert_ne!(first, other_first);
    assert!(store.snapshot(&other_read, &first).is_err());
    assert!(store.list(&other_read).is_err());
    assert!(
        store
            .create(&Req::detached(other.clone(), Access::Edit), chain())
            .is_err()
    );
    assert!(other_store.snapshot(&other_read, &first).is_err());
    assert!(
        other_store
            .snapshot(&other_read, &handle(&docs[2]))
            .is_err()
    );
    assert!(store.revoke_tab(RESET).is_none());
    let revoked = store.drop_tab(RESET.id).unwrap();
    assert_eq!(revoked.tab, FIRST);
    assert_eq!(revoked.handle, first);
    assert!(store.drop_tab(FIRST.id).is_none());
    assert_eq!(revoked.connection, who);
    assert_eq!(
        store.check_grant(&read, &revoked).unwrap_err().kind,
        ErrorKind::UnknownDocument
    );
    assert_eq!(
        store.snapshot(&read, &first).unwrap_err().kind,
        ErrorKind::UnknownDocument
    );
    assert_eq!(list(&host, &who).await, [docs[0].clone(), docs[2].clone()]);
    assert!(other_store.snapshot(&other_read, &other_first).is_ok());

    assert_eq!(store.revoke_connection()[0].handle, second);
    assert!(store.revoke_connection().is_empty());
    assert_eq!(store.consent(), Consent::Disconnected);
    assert!(store.snapshot(&read, &second).is_err());
    assert!(store.snapshot(&read, &handle(&docs[2])).is_err());
    assert!(store.list(&read).is_err());
    assert!(other_store.snapshot(&other_read, &other_first).is_ok());
}

struct Hooks {
    schemes: bool,
}

impl Naming for Hooks {
    fn resolve(&self, _name: String) -> NamingFuture<Resolved> {
        unreachable!()
    }

    fn verify(&self, _identity: &str, _doc: &Document) -> Result<(), String> {
        unreachable!()
    }

    fn generate(&self, _doc: Document) -> NamingFuture<(Named, Vec<String>)> {
        Box::pin(async {
            Ok((
                Named {
                    name: "ethanol".into(),
                    status: "preferred".into(),
                    preferred: true,
                    reason: None,
                    detail: String::new(),
                    aliases: vec![],
                    alternatives: vec![],
                },
                vec![],
            ))
        })
    }
}

impl Calculations for Hooks {
    fn drawing_tools(&self) -> Option<DrawingTools> {
        if !self.schemes {
            return None;
        }
        let scheme: scheme::Hook = Arc::new(|request, _| {
            Box::pin(async move {
                let mut document = (*request.document).clone();
                document.add_atom("N", Point::new(126., 0.));
                Ok(scheme::Output {
                    document,
                    summary: json!({}),
                    complete: true,
                })
            })
        });
        let path_orbitals: orbitals::Hook = Arc::new(|request, _| {
            Box::pin(async move {
                Ok(orbitals::Output {
                    result: request.result.unwrap_or(0),
                    report: json!({"atoms":request.document.atoms.len(),"ibos":{"tracks":[]}}),
                    warnings: vec!["test warning".into()],
                })
            })
        });
        Some(DrawingTools {
            scheme,
            path_orbitals,
        })
    }

    fn engine(&self) -> Engine {
        unreachable!()
    }

    fn calculate(&self, _request: CalcRequest, _progress: Option<Arc<Monotonic>>) -> CalcFuture {
        Box::pin(async { Err("calculation reached its worker hook".to_owned()) })
    }
}

fn reads(handle: &DocHandle) -> [(&'static str, Value); 7] {
    [
        ("selection", json!({"handle": handle})),
        ("inspect", json!({"document": handle})),
        ("analyze", json!({"document": handle})),
        ("predict_nmr", json!({"document": handle, "nucleus": "13C"})),
        ("render", json!({"document": handle, "format": "svg"})),
        ("name", json!({"document": handle})),
        ("export", json!({"document": handle, "format": "smiles"})),
    ]
}

fn edits(document: &DocHandle, source: &DocHandle) -> [(&'static str, Value); 6] {
    [
        (
            "apply",
            json!({"document": document, "edit": "insert", "source": source,
                        "base_revision": "3", "idempotency_key": "append"}),
        ),
        (
            "apply",
            json!({"document": document, "edit": "insert", "source": source, "ids": ["1"],
                        "base_revision": "3", "idempotency_key": "replace"}),
        ),
        (
            "apply",
            json!({"document": document, "edit": "delete", "ids": ["3"],
                        "base_revision": "3", "idempotency_key": "delete"}),
        ),
        (
            "apply",
            json!({"document": document, "edit": "set", "set": {"kind": "atom", "id": "3", "charge": -1},
                        "base_revision": "3", "idempotency_key": "set"}),
        ),
        (
            "label_atoms",
            json!({"document": document, "rows": [{"atom": "3", "ppm": 60.0}], "format": "both",
                              "base_revision": "3", "idempotency_key": "label"}),
        ),
        (
            "calculate_scheme",
            json!({"document": document, "base_revision": "3", "idempotency_key": "profile"}),
        ),
    ]
}

#[tokio::test]
async fn document_tools_enforce_read_and_edit_access() {
    let tabs = Arc::new(Tabs::new(chain()));
    for access in [Access::Read, Access::Edit] {
        let (who, store, host) = setup(tabs.clone());
        let hooks = Arc::new(Hooks { schemes: true });
        let host = host.with_naming(hooks.clone()).with_calculations(hooks);
        allow(&host, &who, &store, &[FIRST], access).await;
        let shared = handle(&list(&host, &who).await[0]);
        let foreign = DocHandle::new("tab_unknown").unwrap();
        for (tool, args) in reads(&foreign) {
            error(
                &invoke(&host, &who, tool, args).await,
                ErrorKind::UnknownDocument,
            );
        }
        for (tool, args) in reads(&shared) {
            ok(invoke(&host, &who, tool, args).await);
        }

        let scratch = store
            .create(&Req::detached(who.clone(), Access::Edit), chain())
            .unwrap()
            .handle;
        for unknown in [foreign, DocHandle::new("garbage").unwrap()] {
            for (tool, args) in edits(&unknown, &scratch) {
                error(
                    &invoke(&host, &who, tool, args).await,
                    ErrorKind::UnknownDocument,
                );
            }
        }
        for (tool, args) in edits(&shared, &scratch) {
            let result = invoke(&host, &who, tool, args).await;
            if access == Access::Edit {
                assert_eq!(ok(result)["revision"], "4");
            } else {
                error(&result, ErrorKind::Rejected);
                assert_eq!(
                    result.value["error"]["message"],
                    "This drawing is shared read-only"
                );
            }
        }

        error(
            &invoke(&host, &who, "document_close", json!({"document": shared})).await,
            ErrorKind::Rejected,
        );
        for edit in ["undo", "redo"] {
            let result = invoke(
                &host,
                &who,
                "apply",
                json!({"document": shared, "edit": edit}),
            )
            .await;
            error(&result, ErrorKind::Rejected);
            assert_eq!(result.value["error"]["message"], "Undo belongs to the user");
        }
        assert_eq!(
            tabs.commits.load(Ordering::SeqCst),
            if access == Access::Edit { 6 } else { 0 }
        );
    }
}

#[tokio::test]
async fn live_writes_require_a_base_and_nonempty_key_but_scratch_history_still_works() {
    let (who, store, host) = setup(Arc::new(Tabs::new(chain())));
    let host = host.with_calculations(Arc::new(Hooks { schemes: true }));
    allow(&host, &who, &store, &[FIRST], Access::Edit).await;
    let shared = handle(&list(&host, &who).await[0]);
    let scratch = store
        .create(&Req::detached(who.clone(), Access::Edit), chain())
        .unwrap()
        .handle;
    for (tool, args) in edits(&shared, &scratch) {
        for (field, invalid) in [
            ("base_revision", Value::Null),
            ("idempotency_key", Value::Null),
            ("idempotency_key", json!("")),
        ] {
            let mut invalid_args = args.clone();
            invalid_args[field] = invalid;
            let result = invoke(&host, &who, tool, invalid_args).await;
            error(&result, ErrorKind::InvalidArguments);
            if tool == "apply" || field != "base_revision" {
                assert_eq!(result.value["error"]["param"], field);
            }
        }
    }

    let edit = json!({"document": scratch, "edit": "insert", "source": shared});
    assert_eq!(
        ok(invoke(&host, &who, "apply", edit).await)["revision"],
        "1"
    );
    for (edit, base) in [("undo", "1"), ("redo", "2")] {
        let result = invoke(
            &host,
            &who,
            "apply",
            json!({
                "document": scratch, "edit": edit, "base_revision": base,
            }),
        )
        .await;
        assert_eq!(ok(result)["recorded"], true);
    }
    assert_eq!(
        ok(invoke(&host, &who, "selection", json!({"handle": scratch})).await)["selected_ids"],
        json!([])
    );
    ok(invoke(&host, &who, "document_close", json!({"document": scratch})).await);
    assert_eq!(list(&host, &who).await.len(), 1);
}

#[tokio::test]
async fn import_and_compose_create_scratch_drawings_and_convert_needs_no_tab() {
    let (who, store, host) = setup(Arc::new(Tabs::new(chain())));
    allow(&host, &who, &store, &[FIRST], Access::Read).await;
    let shared = handle(&list(&host, &who).await[0]);
    let proposal = json!({"reactions": [], "molecules": [{
        "smiles": "CC", "label": "", "coefficient": 1, "rotation": 0, "compact": false
    }]});
    error(
        &invoke(
            &host,
            &who,
            "compose",
            json!({"proposal": proposal, "style_document": shared}),
        )
        .await,
        ErrorKind::UnknownDocument,
    );
    ok(invoke(&host, &who, "compose", json!({"proposal": proposal})).await);
    ok(invoke(
        &host,
        &who,
        "import",
        json!({"format": "smiles", "text": "CC"}),
    )
    .await);
    // With no tab left the next document call asks again, and the scratch
    // drawings are there once the user answers.
    store.revoke_tab(FIRST).unwrap();
    let convert = json!({"input": {"format": "smiles", "text": "CC"}, "to": "smiles"});
    error(
        &invoke(&host, &who, "convert", convert).await,
        ErrorKind::Rejected,
    );
    assert_eq!(store.consent(), Consent::Unrequested);
    allow(&host, &who, &store, &[FIRST], Access::Read).await;
    assert_eq!(
        list(&host, &who)
            .await
            .iter()
            .filter(|doc| doc["kind"] == "scratch")
            .count(),
        2
    );
    ok(invoke(
        &host,
        &who,
        "convert",
        json!({
            "input": {"format": "smiles", "text": "CC"}, "to": "smiles"
        }),
    )
    .await);
    ok(invoke(
        &host,
        &who,
        "export_input",
        json!({"xyz": XYZ, "program": "gaussian", "job": "single_point"}),
    )
    .await);
}

#[tokio::test]
async fn apply_replay_requires_the_live_source_grant() {
    let (who, store, host) = setup(Arc::new(Tabs::new(chain())));
    allow(&host, &who, &store, &[FIRST, SECOND], Access::Edit).await;
    let docs = list(&host, &who).await;
    let target = handle(&docs[1]);
    let source = handle(&docs[0]);
    let args = edits(&target, &source)[0].1.clone();
    let first = ok(invoke(&host, &who, "apply", args.clone()).await);
    assert_eq!(ok(invoke(&host, &who, "apply", args.clone()).await), first);
    let edit = Req {
        source: Some(source),
        ..Req::detached(who.clone(), Access::Edit)
    };
    let grant = store.grant(&edit, &target, Access::Edit).unwrap();
    assert_eq!(
        store.check_grant(&edit, &grant).unwrap().unwrap().tab,
        SECOND
    );
    store.revoke_tab(SECOND).unwrap();
    assert_eq!(
        store.check_grant(&edit, &grant).unwrap_err().kind,
        ErrorKind::UnknownDocument
    );
    error(
        &invoke(&host, &who, "apply", args).await,
        ErrorKind::UnknownDocument,
    );
}

#[tokio::test]
async fn a_result_for_a_tab_revoked_before_it_is_sent_is_withheld() {
    let tabs = Arc::new(Tabs::new(chain()));
    let (who, store, host) = setup(tabs.clone());
    allow(&host, &who, &store, &[FIRST, SECOND], Access::Edit).await;
    let docs = list(&host, &who).await;
    let args = edits(&handle(&docs[1]), &handle(&docs[0]))[0].1.clone();
    *tabs.revoke_on_commit.lock().unwrap() = Some((Arc::downgrade(&store), SECOND));
    error(
        &invoke(&host, &who, "apply", args).await,
        ErrorKind::UnknownDocument,
    );
    assert_eq!(tabs.commits.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn the_transport_withholds_a_result_whose_tab_is_revoked_before_it_is_sent() {
    let tabs = Arc::new(Tabs::new(chain()));
    let (who, store, host) = setup(tabs.clone());
    allow(&host, &who, &store, &[FIRST], Access::Read).await;
    let shared = handle(&list(&host, &who).await[0]);
    let read = json!({"document": shared, "ids": ["1"]});
    ok(invoke(&host, &who, "inspect", read.clone()).await);
    // Asked once per answer: still granted, so it is sent, and forgotten.
    assert!(host.withheld(&who, &RequestId::Int(1)).is_none());
    ok(invoke(&host, &who, "inspect", read).await);
    store.revoke_tab(FIRST).unwrap();
    let withheld = host.withheld(&who, &RequestId::Int(1)).unwrap();
    assert_eq!(withheld.value["error"]["code"], "unknown_document");
    assert!(host.withheld(&who, &RequestId::Int(1)).is_none());
}

#[tokio::test]
async fn a_queued_list_drops_a_tab_revoked_before_it_is_sent() {
    let tabs = Arc::new(Tabs::new(chain()));
    let (who, store, host) = setup(tabs.clone());
    allow(&host, &who, &store, &[FIRST, SECOND], Access::Read).await;
    let listed = list(&host, &who).await;
    assert_eq!(listed.len(), 2);
    let req = Req::detached(who.clone(), Access::Read);
    let revoked = store
        .grant(&req, &handle(&listed[0]), Access::Read)
        .unwrap();
    let kept = handle(&listed[1]);
    // Revoked from the UI thread while a call held the connection: queued,
    // then applied before the writer judges every row at once.
    let held = store.lock();
    store.drop_tab_soon(revoked.tab.id);
    drop(held);
    let sent = host
        .withheld(&who, &RequestId::Int(1))
        .expect("the queued list changes");
    let documents = sent.value["value"]["documents"].as_array().unwrap();
    assert_eq!(documents.len(), 1, "{documents:?}");
    assert_eq!(handle(&documents[0]), kept);
}

#[tokio::test]
async fn the_ui_never_waits_on_a_call_that_holds_the_connection() {
    let tabs = Arc::new(Tabs::new(chain()));
    let (who, store, host) = setup(tabs.clone());
    allow(&host, &who, &store, &[FIRST, SECOND], Access::Read).await;
    let req = Req::detached(who.clone(), Access::Read);
    let first = handle(&list(&host, &who).await[1]);
    let grant = store.grant(&req, &first, Access::Read).unwrap();
    // A scratch commit from a live source holds the state for its effect.
    let held = store.lock();
    assert_eq!(
        store.check_grant_now(&req, &grant).unwrap_err().kind,
        ErrorKind::Busy
    );
    store.drop_tab_soon(grant.tab.id);
    assert!(!store.is_disconnected());
    drop(held);
    // The revocation applies before any grant is read again.
    assert_eq!(
        store.check_grant(&req, &grant).unwrap_err().kind,
        ErrorKind::UnknownDocument
    );
    let held = store.lock();
    store.disconnect_soon();
    assert!(store.is_disconnected());
    drop(held);
    assert_eq!(store.consent(), Consent::Disconnected);
}

#[tokio::test]
async fn selection_includes_abbreviation_members_and_the_selected_bond() {
    let mut doc = chain();
    doc.contract(&[2, 3], "OMe", "").unwrap();
    let tabs = Arc::new(Tabs {
        ids: vec![1, 2],
        bond: Some((1, 2)),
        ..Tabs::new(doc)
    });
    let (who, store, host) = setup(tabs);
    allow(&host, &who, &store, &[FIRST], Access::Read).await;
    let id = handle(&list(&host, &who).await[0]);
    let selection = ok(invoke(&host, &who, "selection", json!({"handle": id})).await);
    let prose = assert_attach_result("selection", &selection);
    let (_, bond) = prose.split_once("selected_bond is ").unwrap();
    let (_, objects) = prose.split_once("objects is ").unwrap();
    assert_fields(&selection["selected_bond"], bond);
    assert_fields(&selection["objects"], objects);
    assert_eq!(selection["revision"], "3");
    assert_eq!(selection["selected_bond"], json!({"a": "1", "b": "2"}));
    assert_eq!(selection["selected_ids"], json!(["1", "2", "3"]));
    assert_eq!(selection["objects"]["atoms"][2]["element"], "O");
    assert_eq!(selection["objects"]["bonds"].as_array().unwrap().len(), 2);
    assert_eq!(
        selection["objects"]["abbreviations"][0]["members"],
        json!(["2", "3"])
    );
}

#[tokio::test]
async fn attach_caps_requests_snapshots_and_commit_candidates() {
    let mut doc = Document::default();
    doc.add_atom("C", Point::new(0., 0.));
    let template = doc.atoms[0].clone();
    doc.atoms
        .extend((2..=Budgets::attach().max_objects as u64 + 1).map(|id| {
            let mut atom = template.clone();
            atom.id = id;
            atom
        }));
    let tabs = Arc::new(Tabs::new(doc));
    let (who, store, host) = setup(tabs.clone());
    let oversize = json!({"text": "x".repeat(Budgets::attach().max_request_bytes)});
    error(
        &invoke(&host, &who, "import", oversize).await,
        ErrorKind::Budget,
    );
    assert_eq!(store.consent(), Consent::Unrequested);
    allow(&host, &who, &store, &[FIRST], Access::Edit).await;
    let id = handle(&list(&host, &who).await[0]);
    let result = invoke(&host, &who, "inspect", json!({"document": id})).await;
    error(&result, ErrorKind::Budget);
    assert!(
        result.value["error"]["message"]
            .as_str()
            .unwrap()
            .contains("inspect")
    );
    let scoped = ok(invoke(
        &host,
        &who,
        "inspect",
        json!({"document": id, "ids": ["1"]}),
    )
    .await);
    assert_eq!(scoped["atoms"][0]["id"], "1");

    let req = Req::detached(who, Access::Edit);
    let mut before = Document::default();
    assert_eq!(
        store.fits(&req, &id, &before, &tabs.doc).unwrap_err().kind,
        ErrorKind::Budget
    );
    let reconciled =
        transaction::prepare_edit(&mut before, Document::default(), transaction::reconcile)
            .unwrap();
    let result = store.commit(
        &req,
        &id,
        Change {
            base: Revision(3),
            label_generation: 0,
            deleted: Vec::new(),
            edit: Edit::Replace {
                doc: (*tabs.doc).clone(),
                reconciled,
            },
            key: Some(IdempotencyKey {
                key: "oversize".into(),
                digest: 0,
            }),
            labels: None,
            receipt: Box::new(|_| ToolResult::valid(json!({}), vec![], Versions::current("1.2.3"))),
        },
    );
    assert_eq!(result.unwrap_err().kind, ErrorKind::Budget);
    assert_eq!(tabs.commits.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn calculate_scheme_requests_document_consent_before_running() {
    let (who, store, host) = setup(Arc::new(Tabs::new(chain())));
    let host = host.with_calculations(Arc::new(Hooks { schemes: true }));
    let args = json!({"document":"scratch","base_revision":"0"});
    error(
        &invoke(&host, &who, "calculate_scheme", args).await,
        ErrorKind::Rejected,
    );
    assert_eq!(store.consent(), Consent::Pending);
}

#[tokio::test]
async fn path_orbitals_requires_consent_and_accepts_a_read_only_tab() {
    let tabs = Arc::new(Tabs::new(chain()));
    let (who, store, host) = setup(tabs.clone());
    let host = host.with_calculations(Arc::new(Hooks { schemes: true }));
    error(
        &invoke(
            &host,
            &who,
            "path_orbitals",
            json!({"document":"scratch","result":null}),
        )
        .await,
        ErrorKind::Rejected,
    );
    assert_eq!(store.consent(), Consent::Pending);
    store.allow(&[FIRST], Access::Read);
    let before = list(&host, &who).await;
    let drawing = handle(&before[0]);
    let value = ok(invoke(
        &host,
        &who,
        "path_orbitals",
        json!({"document":drawing,"result":2}),
    )
    .await);
    assert_eq!(value["document"], before[0]["document"]);
    assert_eq!(value["revision"], before[0]["revision"]);
    assert_eq!(value["result"], 2);
    assert_eq!(value["report"]["atoms"], chain().atoms.len());
    assert_eq!(list(&host, &who).await, before);
    assert_eq!(tabs.commits.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn attach_calculate_uses_only_xyz_and_does_not_request_consent() {
    let (who, store, host) = setup(Arc::new(Tabs::new(chain())));
    let host = host.with_calculations(Arc::new(Hooks { schemes: false }));
    let hidden = host
        .call(call(&who, "calculate_scheme", json!({})))
        .await
        .unwrap_err();
    assert_eq!(hidden.kind, ErrorKind::UnknownTool);
    let spec = host.catalog().last().unwrap();
    assert_eq!(spec.name, "calculate");

    let args = json!({"xyz": XYZ, "task": "energy"});
    error(
        &invoke(&host, &who, "calculate", args.clone()).await,
        ErrorKind::Rejected,
    );
    assert_eq!(store.consent(), Consent::Unrequested);
    allow(&host, &who, &store, &[FIRST], Access::Read).await;
    let mut with_document = args.clone();
    with_document["document"] = json!(handle(&list(&host, &who).await[0]));
    error(
        &invoke(&host, &who, "calculate", with_document).await,
        ErrorKind::InvalidArguments,
    );
    assert!(
        (spec.input_schema)()["properties"]
            .get("document")
            .is_none()
    );

    let result = invoke(&host, &who, "calculate", args).await;
    error(&result, ErrorKind::Failed);
    assert_eq!(
        result.value["error"]["message"],
        "calculation reached its worker hook"
    );
}

#[tokio::test]
async fn reads_discard_a_snapshot_revoked_before_the_backend_returns() {
    for (tool, field) in [("inspect", "document"), ("selection", "handle")] {
        let tabs = Arc::new(Tabs::new(chain()));
        let (who, store, host) = setup(tabs.clone());
        allow(&host, &who, &store, &[FIRST], Access::Read).await;
        let shared = handle(&list(&host, &who).await[0]);
        *tabs.revoke_on_snapshot.lock().unwrap() = Some(Arc::downgrade(&store));
        error(
            &invoke(&host, &who, tool, json!({field: shared})).await,
            ErrorKind::UnknownDocument,
        );
        assert_eq!(store.consent(), Consent::Unrequested);
    }
}

#[tokio::test]
async fn attach_name_without_a_hook_does_not_take_a_snapshot() {
    let tabs = Arc::new(Tabs::new(chain()));
    let (who, store, host) = setup(tabs.clone());
    allow(&host, &who, &store, &[FIRST], Access::Read).await;
    let shared = handle(&list(&host, &who).await[0]);
    *tabs.revoke_on_snapshot.lock().unwrap() = Some(Arc::downgrade(&store));
    error(
        &invoke(&host, &who, "name", json!({"document": shared})).await,
        ErrorKind::Unsupported,
    );
    assert_eq!(list(&host, &who).await.len(), 1);
}
