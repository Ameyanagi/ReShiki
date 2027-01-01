//! The in-process [`HeadlessHost`] a CLI command runs on, called through
//! [`ToolHost::call`] like `reshiki --mcp` calls it.
use super::{
    WARNING_PREFIX,
    args::{Input, Source},
    io::{limit, read_input, text},
};
use reshiki_agent::{
    ops::{
        budget::Budgets,
        headless::HeadlessHost,
        host::{Call, ToolHost},
        policy::Access,
        result::ToolResult,
        store::Req,
        wire::{DocHandle, Principal, RequestId},
    },
    stability::STABILITY,
};
use serde_json::{Map, Value, json};
use std::{
    io::{self, Write},
    sync::Arc,
};

/// Why a command failed.
#[derive(Debug)]
pub(crate) enum CliError {
    /// A usage error: exit 2, as `reshiki: {message}`.
    Usage(String),
    /// A tool execution error: exit 1, as `reshiki: error[{code}]: {message}`
    /// with the operation's error code.
    Tool { code: String, message: String },
    /// An input, file or internal error: exit 1, as
    /// `reshiki: error: {message}`.
    Failed(String),
    /// Writing stdout failed: exit 1.
    Stdout(io::Error),
}

/// One command's host and the request IDs it hands out.
pub(crate) struct Session {
    host: HeadlessHost,
    budgets: Budgets,
    principal: Principal,
    next: i64,
}

impl Session {
    pub(crate) fn new() -> Self {
        Self::with_budgets(Budgets::default())
    }

    pub(crate) fn with_budgets(budgets: Budgets) -> Self {
        let host = HeadlessHost::new(crate::updates::CURRENT_VERSION, budgets.clone())
            .with_naming(Arc::new(crate::naming::AgentNaming));
        #[cfg(feature = "xtb")]
        let host = host.with_calculations(Arc::new(crate::xtb_agent::AgentCalculations));
        Self {
            host,
            budgets,
            principal: Principal::local(),
            next: 0,
        }
    }

    pub(crate) fn with_editable_pictures(mut self, editable: bool) -> Self {
        self.host = self.host.with_editable_pictures(editable);
        self
    }

    /// Calls `tool` with `args`, which list every property of its strict
    /// schema (`null` for an absent optional one).
    ///
    /// The result's envelope warnings go to `err` in order, as
    /// `reshiki: warning: {message}`, even for an error result. An error
    /// result is [`CliError::Tool`]; an unknown tool or a cancellation is an
    /// internal error.
    pub(crate) async fn call(
        &mut self,
        tool: &str,
        args: Value,
        err: &mut dyn Write,
    ) -> Result<ToolResult, CliError> {
        self.next = self.next.saturating_add(1);
        let call = Call {
            principal: self.principal.clone(),
            request: RequestId::Int(self.next),
            tool: tool.to_owned(),
            arguments: args,
            progress: None,
        };
        let result = self
            .host
            .call(call)
            .await
            .map_err(|error| CliError::Failed(format!("internal error: {}", error.message)))?;
        warn(&result.value, err);
        if result.is_error {
            let field = |name: &str, default: &str| {
                result
                    .value
                    .get("error")
                    .and_then(|error| error.get(name))
                    .and_then(Value::as_str)
                    .unwrap_or(default)
                    .to_owned()
            };
            return Err(CliError::Tool {
                code: field("code", "failed"),
                message: field("message", "the operation failed"),
            });
        }
        Ok(result)
    }

    /// Reads `input` and imports it as a session document; returns the
    /// document's handle.
    pub(crate) async fn import(
        &mut self,
        input: Input,
        err: &mut dyn Write,
    ) -> Result<Value, CliError> {
        let (text, format) = self.text(input)?;
        self.import_text(text, format, err).await
    }

    /// The import text of `input` and its format. A PNG, SVG or PDF gives
    /// the editable drawing ReShiki put inside it, as a native document.
    pub(crate) fn text(&self, input: Input) -> Result<(String, String), CliError> {
        let Input { source, format } = input;
        let path = match source {
            Source::Smiles(text) => return Ok((text, format)),
            Source::File(path) => Some(path),
            Source::Stdin => None,
        };
        let bytes =
            read_input(path.as_deref(), limit(&format, &self.budgets)).map_err(CliError::Failed)?;
        if !crate::payload::is_picture(&bytes) {
            return text(&format, bytes)
                .map(|text| (text, format))
                .map_err(CliError::Failed);
        }
        crate::payload::read(&bytes)
            .unwrap_or_else(|| Err(crate::payload::NO_DRAWING.into()))
            .and_then(|drawing| {
                serde_json::to_string(&drawing.current()).map_err(|error| error.to_string())
            })
            .map(|text| (text, "reshiki".into()))
            .map_err(CliError::Failed)
    }

    /// Imports `text` as a session document; returns the document's handle.
    pub(crate) async fn import_text(
        &mut self,
        text: String,
        format: String,
        err: &mut dyn Write,
    ) -> Result<Value, CliError> {
        let result = self
            .call("import", json!({"format": format, "text": text}), err)
            .await?;
        let handle = result
            .value
            .get("value")
            .and_then(|value| value.get("document"))
            .filter(|handle| handle.is_string());
        handle
            .cloned()
            .ok_or_else(|| CliError::Failed("internal error: import returned no document".into()))
    }

    /// Stores an in-memory document and returns its handle for tool calls.
    pub(crate) fn store_document(&self, doc: crate::document::Document) -> Result<Value, CliError> {
        let req = Req::detached(self.principal.clone(), Access::Edit);
        self.host
            .store()
            .create(&req, doc)
            .map(|created| json!(created.handle))
            .map_err(|error| CliError::Tool {
                code: error.kind.code().into(),
                message: error.message,
            })
    }

    /// Reads the stored document using the same handle and access rules as ops.
    pub(crate) fn document(
        &self,
        handle: Value,
    ) -> Result<Arc<crate::document::Document>, CliError> {
        let handle: DocHandle = serde_json::from_value(handle).map_err(|error| {
            CliError::Failed(format!("internal error: invalid document handle: {error}"))
        })?;
        let req = Req::detached(self.principal.clone(), Access::Read);
        self.host
            .store()
            .snapshot(&req, &handle)
            .map(|snapshot| snapshot.doc)
            .map_err(|error| CliError::Failed(error.message))
    }

    /// The same native snapshot and output limit as MCP file_save.
    pub(crate) fn native_bytes(&self, handle: Value) -> Result<Vec<u8>, CliError> {
        let doc = self.document(handle)?;
        reshiki_agent::ops::files::native_bytes(&doc, self.budgets.max_output_bytes).map_err(
            |error| CliError::Tool {
                code: error.kind.code().into(),
                message: error.message,
            },
        )
    }
}

/// Writes each envelope warning of a result `value` to `err`, in order.
fn warn(value: &Map<String, Value>, err: &mut dyn Write) {
    let warnings = value.get("warnings").and_then(Value::as_array);
    for warning in warnings.into_iter().flatten() {
        if let Some(message) = warning.get("message").and_then(Value::as_str) {
            let _ = writeln!(err, "{WARNING_PREFIX}{message}");
        }
    }
}

/// A JSON result as the CLI prints it: `value` plus `"experimental": true`
/// and the `api` object every JSON result except the raw schema carries.
pub(crate) fn labelled(mut value: Map<String, Value>) -> Value {
    value.insert("experimental".into(), Value::Bool(true));
    value.insert(
        "api".into(),
        json!({
            "stability": STABILITY,
            "operation_api": crate::envelope::OPERATION_API_VERSION,
        }),
    );
    Value::Object(value)
}
