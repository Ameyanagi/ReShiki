use super::*;
use crate::ops::{
    budget::Budgets,
    exec::Barrier,
    headless::HeadlessHost,
    host::{Call, ToolHost},
    session::SessionStore,
    wire::RequestId,
};
use serde_json::{Value, json};
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};
use tokio::sync::oneshot;

/// A store call observed by the test hook.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ops) enum StoreCall {
    Create,
    Close,
    Receipt,
    Target,
    /// The insert's source snapshot.
    Source,
    StepTarget,
    Fits,
    /// The effect itself.
    Commit,
}

type StoreHook = dyn Fn(StoreCall, &Req) -> Result<(), OpError> + Send + Sync;

/// A document store that runs `hook` at selected calls.
pub(in crate::ops) struct Hooked {
    pub(in crate::ops) inner: Arc<dyn Documents>,
    pub(in crate::ops) hook: Box<StoreHook>,
}

impl Documents for Hooked {
    fn create(&self, req: &Req, doc: Document) -> Result<Created, OpError> {
        (self.hook)(StoreCall::Create, req)?;
        self.inner.create(req, doc)
    }

    fn snapshot(&self, req: &Req, handle: &DocHandle) -> Result<Snapshot, OpError> {
        let snapshot = self.inner.snapshot(req, handle);
        let call = match req.access {
            Access::Read => StoreCall::Source,
            Access::Edit => StoreCall::Target,
        };
        (self.hook)(call, req)?;
        snapshot
    }

    fn step_target(
        &self,
        req: &Req,
        handle: &DocHandle,
        redo: bool,
    ) -> Result<StepTarget, OpError> {
        let target = self.inner.step_target(req, handle, redo);
        (self.hook)(StoreCall::StepTarget, req)?;
        target
    }

    fn receipt(
        &self,
        req: &Req,
        handle: &DocHandle,
        key: &IdempotencyKey,
    ) -> Result<Option<Arc<ToolResult>>, OpError> {
        let receipt = self.inner.receipt(req, handle, key);
        (self.hook)(StoreCall::Receipt, req)?;
        receipt
    }

    fn fits(
        &self,
        req: &Req,
        handle: &DocHandle,
        before: &Document,
        doc: &Document,
    ) -> Result<(), OpError> {
        (self.hook)(StoreCall::Fits, req)?;
        self.inner.fits(req, handle, before, doc)
    }

    fn commit(
        &self,
        req: &Req,
        handle: &DocHandle,
        change: Change,
    ) -> Result<Arc<ToolResult>, OpError> {
        (self.hook)(StoreCall::Commit, req)?;
        self.inner.commit(req, handle, change)
    }

    fn close(&self, req: &Req, handle: &DocHandle) -> Result<(), OpError> {
        (self.hook)(StoreCall::Close, req)?;
        self.inner.close(req, handle)
    }

    fn list(&self, req: &Req) -> Result<Vec<Listed>, OpError> {
        self.inner.list(req)
    }
}

const BOUND: Duration = Duration::from_secs(60);

fn principal() -> Principal {
    Principal::new("store-context-test")
}

async fn assert_effect_context(
    tool: &str,
    arguments: Value,
    inner: SessionStore,
    expected: StoreCall,
) {
    let (sender, receiver) = oneshot::channel();
    let sender = Mutex::new(Some(sender));
    let resume = Arc::new(Barrier::new(2));
    let host = Arc::new(HeadlessHost::with_store(
        "9.8.7",
        Budgets {
            op_deadline: BOUND,
            ..Budgets::default()
        },
        Arc::new(Hooked {
            inner: Arc::new(inner),
            hook: Box::new({
                let resume = Arc::clone(&resume);
                move |at, req| {
                    let sender = sender.lock().unwrap().take().unwrap();
                    if sender.send((at, req.clone())).is_ok() {
                        resume.wait();
                    }
                    Ok(())
                }
            }),
        }),
    ));
    let id = RequestId::Int(1);
    let call = Call {
        principal: principal(),
        request: id.clone(),
        tool: tool.into(),
        arguments,
        progress: None,
    };
    let earliest = Instant::now() + BOUND;
    let task = tokio::spawn({
        let host = Arc::clone(&host);
        async move { host.call(call).await }
    });
    let (at, req) = tokio::time::timeout(BOUND, receiver)
        .await
        .unwrap()
        .unwrap();
    let latest = Instant::now() + BOUND;
    let was_cancelled = req.cancel.is_cancelled();
    host.cancel(&principal(), &id);
    tokio::task::spawn_blocking(move || resume.wait())
        .await
        .unwrap();
    let error = tokio::time::timeout(BOUND, task)
        .await
        .unwrap()
        .unwrap()
        .unwrap_err();

    assert_eq!(at, expected);
    assert_eq!(req.who, principal());
    assert_eq!(req.access, Access::Edit);
    assert!((earliest..=latest).contains(&req.deadline.unwrap()));
    assert!(!was_cancelled);
    assert!(req.cancel.is_cancelled());
    assert_eq!(error.kind, ErrorKind::Cancelled);
}

#[tokio::test]
async fn document_new_passes_the_request_context_to_create() {
    assert_effect_context(
        "document_new",
        json!({}),
        SessionStore::new(Budgets::default()),
        StoreCall::Create,
    )
    .await;
}

#[tokio::test]
async fn document_close_passes_the_request_context_to_close() {
    let store = SessionStore::new(Budgets::default());
    let handle = store
        .create(
            &Req::detached(principal(), Access::Edit),
            Document::default(),
        )
        .unwrap()
        .handle;
    assert_effect_context(
        "document_close",
        json!({"document":handle}),
        store,
        StoreCall::Close,
    )
    .await;
}

#[tokio::test]
async fn import_passes_the_request_context_to_create() {
    let text = String::from_utf8(Document::default().file_json().unwrap()).unwrap();
    assert_effect_context(
        "import",
        json!({"format":"reshiki", "text":text}),
        SessionStore::new(Budgets::default()),
        StoreCall::Create,
    )
    .await;
}
