//! The transport-facing side of the operation API.
use super::{
    error::OpError,
    progress,
    result::ToolResult,
    wire::{Principal, RequestId},
};
use crate::tool_spec::ToolSpec;
use serde_json::Value;
use std::future::Future;

/// One tool call, as the transport received it.
pub struct Call {
    /// Assigned by the server for the connection.
    pub principal: Principal,
    /// The JSON-RPC request ID, unique among the principal's in-flight calls.
    pub request: RequestId,
    pub tool: String,
    pub arguments: Value,
    /// Receives progress reports. MCP supplies a sink when the request
    /// includes a `progressToken`.
    pub progress: Option<progress::Sink>,
}

/// What a transport serves: a fixed tool catalog and the calls on it.
pub trait ToolHost: Send + Sync + 'static {
    /// The tools, in a fixed order.
    fn catalog(&self) -> &'static [ToolSpec];

    /// The identity minted by an attached host for its one connection.
    /// Headless hosts use the principal supplied by the transport.
    fn attached_principal(&self) -> Option<&Principal> {
        None
    }

    /// Runs one call.
    ///
    /// `Err` is returned ONLY for [`UnknownTool`](super::error::ErrorKind::UnknownTool),
    /// for which the transport sends a JSON-RPC error, and for
    /// [`Cancelled`](super::error::ErrorKind::Cancelled), for which the
    /// transport sends nothing. Every other outcome is `Ok`, with
    /// [`ToolResult::is_error`] set for a tool execution error.
    fn call(&self, call: Call) -> impl Future<Output = Result<ToolResult, OpError>> + Send;

    /// The principal's client named itself `name` when it initialized; a
    /// hint to show the user, never a credential.
    fn client_named(&self, _who: &Principal, _name: &str) {}

    /// Asked by the transport just before it writes the result of the
    /// principal's request `id`: the result to send in its place, when the
    /// caller may no longer see all of it. Asked once per answer.
    fn withheld(&self, _who: &Principal, _id: &RequestId) -> Option<ToolResult> {
        None
    }

    /// Cancels the principal's in-flight request `id`. Unknown and completed
    /// requests are ignored.
    fn cancel(&self, who: &Principal, id: &RequestId);

    /// Refuses new calls, cancels running ones and resolves once every
    /// admitted call has finished. The transport bounds the wait.
    fn drained(&self) -> impl Future<Output = ()> + Send;
}
