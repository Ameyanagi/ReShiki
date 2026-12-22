//! Read the localized and canonical orbitals of a saved IRC without editing the drawing.
use super::{
    Budgets, ErrorKind, Hints, Hold, Monotonic, OpError, ToolResult, ToolSpec, Versions, warnings,
};
use crate::{
    document::Document,
    ops::{
        exec::Context,
        policy::Access,
        store::Documents,
        wire::{DocHandle, Principal, handle_schema},
    },
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{future::Future, pin::Pin, sync::Arc, time::Instant};

pub type OrbitalFuture = Pin<Box<dyn Future<Output = Result<Output, String>> + Send>>;
pub type Hook = Arc<dyn Fn(Request, Option<Arc<Monotonic>>) -> OrbitalFuture + Send + Sync>;

pub struct Request {
    pub document: Arc<Document>,
    pub result: Option<usize>,
    pub deadline: Option<Instant>,
    pub hold: Hold,
}

pub struct Output {
    pub result: usize,
    pub report: Value,
    pub warnings: Vec<String>,
}

pub const PATH_ORBITALS: ToolSpec = ToolSpec {
    name: "path_orbitals",
    title: Some("Path orbitals"),
    description: "Read orbital and IBO tracks from a saved IRC. Result indices start at zero.",
    input_schema: schema,
    hints: Some(Hints {
        read_only: true,
        destructive: false,
        idempotent: true,
        open_world: false,
    }),
};

fn schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "document": handle_schema(),
            "result": {"type": ["integer", "null"], "minimum": 0}
        },
        "required": ["document", "result"],
        "additionalProperties": false,
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Input {
    document: DocHandle,
    result: Option<usize>,
}

pub(crate) async fn run(
    ctx: Context,
    store: Arc<dyn Documents>,
    who: Principal,
    versions: Versions,
    budgets: Budgets,
    hook: Hook,
    input: Input,
) -> Result<ToolResult, OpError> {
    let req = ctx.request(who, Access::Read);
    let snapshot = ctx
        .blocking(move || store.snapshot(&req, &input.document))
        .await?;
    let request = Request {
        document: snapshot.doc,
        result: input.result,
        deadline: ctx.deadline(),
        hold: ctx.hold(),
    };
    let output = super::worker_reply(ctx.cancellable(hook(request, ctx.progress())).await)?
        .map_err(OpError::failed)?;
    ctx.blocking(move || {
        let result = ToolResult::valid(
            json!({
                "document": snapshot.handle,
                "revision": snapshot.revision,
                "result": output.result,
                "report": output.report,
            }),
            warnings(output.warnings),
            versions,
        );
        if serde_json::to_vec(&result.value)
            .map_err(|err| OpError::failed(err.to_string()))?
            .len()
            > budgets.max_output_bytes
        {
            return Err(OpError::new(
                ErrorKind::Budget,
                "the path report exceeds max_output_bytes",
            ));
        }
        Ok(result)
    })
    .await
}
