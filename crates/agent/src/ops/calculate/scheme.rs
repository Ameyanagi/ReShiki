//! Calculate a reaction scheme on a snapshot, then commit the profile as one edit.
use super::{
    Budgets, ErrorKind, Hints, Hold, MAX_THREADS, Monotonic, OpError, ToolResult, ToolSpec,
    Versions, arguments, warnings,
};
use crate::{
    document::Document,
    ops::{
        apply,
        exec::Context,
        ids, live,
        policy::{Access, Effect},
        store::{Documents, IdempotencyKey, Receipt, Snapshot},
        wire::{
            DocHandle, ObjectId, Principal, Revision, handle_schema, ids_schema, nullable,
            revision_schema,
        },
    },
};
use reshiki_io::qcdata::MAX_TS_IMAGES;
use reshiki_model::reactions::review::MIN_PATH_POINTS;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::HashSet, future::Future, pin::Pin, sync::Arc, time::Instant};

/// Dropping the future must cancel the calculation.
pub type SchemeFuture = Pin<Box<dyn Future<Output = Result<Output, String>> + Send>>;
pub type Hook = Arc<dyn Fn(Request, Option<Arc<Monotonic>>) -> SchemeFuture + Send + Sync>;

pub struct Request {
    pub document: Arc<Document>,
    pub arrows: Vec<u64>,
    pub barriers: Option<bool>,
    pub free_energy: Option<bool>,
    pub accept_proposed: bool,
    pub images: Option<usize>,
    pub threads: Option<u32>,
    pub deadline: Option<Instant>,
    /// Keep the executor slot until the worker exits, even on cancellation.
    pub hold: Hold,
}

pub struct Output {
    pub document: Document,
    pub summary: Value,
    pub complete: bool,
}

pub const CALCULATE_SCHEME: ToolSpec = ToolSpec {
    name: "calculate_scheme",
    title: Some("Calculate scheme"),
    description: "Add an xTB profile at the drawing's level. No arrow IDs means all. Proposed maps require accept_proposed. Live edits need idempotency_key.",
    input_schema: schema,
    hints: Some(Hints {
        read_only: false,
        destructive: true,
        idempotent: true,
        open_world: false,
    }),
};

fn schema() -> Value {
    json!({
        "type":"object", "additionalProperties":false,
        "required":["document","base_revision","arrows","barriers","free_energy","accept_proposed","images","threads","idempotency_key"],
        "properties":{
            "document":handle_schema(),
            "base_revision":revision_schema(),
            "arrows":nullable(ids_schema()),
            "barriers":{"type":["boolean","null"]},
            "free_energy":{"type":["boolean","null"]},
            "accept_proposed":{"type":["boolean","null"]},
            "images":{"type":["integer","null"],"minimum":MIN_PATH_POINTS,"maximum":MAX_TS_IMAGES},
            "threads":{"type":["integer","null"],"minimum":1,"maximum":MAX_THREADS},
            "idempotency_key":{"type":["string","null"],"maxLength":Budgets::default().max_idempotency_key_bytes}
        }
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    document: DocHandle,
    base_revision: Revision,
    #[serde(default)]
    arrows: Option<Vec<ObjectId>>,
    #[serde(default)]
    barriers: Option<bool>,
    #[serde(default)]
    free_energy: Option<bool>,
    #[serde(default)]
    accept_proposed: Option<bool>,
    #[serde(default)]
    images: Option<usize>,
    #[serde(default)]
    threads: Option<u32>,
    #[serde(default)]
    idempotency_key: Option<String>,
}

pub(crate) struct Arguments {
    input: Input,
    key: Option<IdempotencyKey>,
}

pub(crate) fn decode(args: Value, budgets: &Budgets, attached: bool) -> Result<Arguments, OpError> {
    let digest = apply::digest(&args);
    let mut input: Input = arguments(args)?;
    let key = apply::checked_key(input.idempotency_key.take(), digest, budgets)?;
    if attached && live::is_tab(&input.document) {
        apply::require_live_key(key.as_ref())?;
    }
    if let Some(arrows) = &input.arrows {
        ids::check_count(arrows, budgets).map_err(|err| err.param("arrows"))?;
        let mut seen = HashSet::new();
        if arrows.iter().any(|id| !seen.insert(id)) {
            return Err(OpError::invalid("an arrow may only be selected once").param("arrows"));
        }
    }
    if let Some(images) = input.images {
        reshiki_model::reactions::review::path_images(&images.to_string())
            .map_err(|message| OpError::invalid(message).param("images"))?;
    }
    if input
        .threads
        .is_some_and(|n| !(1..=MAX_THREADS).contains(&n))
    {
        return Err(
            OpError::invalid(format!("threads must be 1 to {MAX_THREADS}")).param("threads"),
        );
    }
    Ok(Arguments { input, key })
}

pub(crate) async fn run(
    ctx: Context,
    store: Arc<dyn Documents>,
    who: Principal,
    versions: Versions,
    budgets: Budgets,
    hook: Hook,
    args: Arguments,
) -> Result<ToolResult, OpError> {
    enum Start {
        Replay(Arc<ToolResult>),
        Calculate(Snapshot, Vec<u64>),
    }

    let Arguments { input, key } = args;
    let document = input.document;
    let start = {
        let store = Arc::clone(&store);
        let req = ctx.request(who.clone(), Access::Edit);
        let handle = document.clone();
        let key = key.clone();
        ctx.blocking(move || {
            // A retry can already be stale because this key committed.
            let current = apply::current(store.as_ref(), &req, &handle, Some(input.base_revision));
            if let Some(key) = key
                && let Some(receipt) = store.receipt(&req, &handle, &key)?
            {
                return Ok(Start::Replay(receipt));
            }
            let snapshot = current?;
            let arrows = input.arrows.unwrap_or_default();
            if !arrows.is_empty() {
                let known: HashSet<_> = snapshot.doc.arrows.iter().map(|a| a.id).collect();
                if let Some(id) = arrows.iter().find(|id| !known.contains(&id.0)) {
                    return Err(OpError::new(
                        ErrorKind::UnknownObject,
                        format!("Arrow {id} is not in the drawing"),
                    )
                    .param("arrows"));
                }
            }
            Ok(Start::Calculate(
                snapshot,
                arrows.into_iter().map(|id| id.0).collect(),
            ))
        })
        .await?
    };
    let (snapshot, arrows) = match start {
        Start::Calculate(snapshot, arrows) => (snapshot, arrows),
        Start::Replay(receipt) => return Ok(Arc::unwrap_or_clone(receipt)),
    };
    let request = Request {
        document: Arc::clone(&snapshot.doc),
        arrows,
        barriers: input.barriers,
        free_energy: input.free_energy,
        accept_proposed: input.accept_proposed.unwrap_or(false),
        images: input.images,
        threads: input.threads,
        deadline: ctx.deadline(),
        hold: ctx.hold(),
    };
    let outcome = super::worker_reply(ctx.cancellable(hook(request, ctx.progress())).await)?;
    apply::commit(
        ctx,
        store,
        who,
        document.clone(),
        None,
        move |store, req| {
            apply::prepare(store, req, &document, key.as_ref(), || {
                let Output {
                    document: calculated,
                    summary,
                    complete,
                } = outcome.map_err(OpError::failed)?;
                if serde_json::to_vec(&summary)
                    .map_err(|err| OpError::failed(err.to_string()))?
                    .len()
                    > budgets.max_output_bytes
                {
                    return Err(OpError::new(
                        ErrorKind::Budget,
                        "the scheme summary exceeds max_output_bytes",
                    ));
                }
                let result = versions.clone();
                let handle = document.clone();
                let receipt: Receipt = Box::new(move |applied| {
                    let mut notices: Vec<_> = applied.label_notice.iter().cloned().collect();
                    if !complete {
                        notices.push(
                            "The profile is incomplete. Check the step errors in summary.".into(),
                        );
                    }
                    let mut receipt = ToolResult::valid(
                        json!({
                            "effect":Effect::Applied,
                            "document": handle,
                            "revision": applied.revision,
                            "recorded": applied.recorded,
                            "complete": complete,
                        }),
                        warnings(notices),
                        result,
                    );
                    // Move the prepared summary into the receipt under the commit lock.
                    if let Some(Value::Object(value)) = receipt.value.get_mut("value") {
                        value.insert("summary".into(), summary);
                    }
                    receipt
                });
                if calculated == *snapshot.doc {
                    return Ok(apply::unchanged(
                        &snapshot,
                        calculated,
                        key.clone(),
                        receipt,
                    ));
                }
                apply::replace(
                    store,
                    req,
                    &snapshot,
                    calculated,
                    key.clone(),
                    &versions,
                    |_| receipt,
                )
            })
        },
    )
    .await
}
