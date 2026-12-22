//! The operation tool host, backed by a document store.
use super::{
    analyze, apply,
    budget::Budgets,
    calculate::{self, Calculations},
    catalog::{self, Op},
    compose, convert, documents,
    error::{ErrorKind, OpError},
    exec::{Context, Executor},
    export, export_input, files,
    host::{Call, ToolHost},
    import, inspect, label_atoms,
    live::{self, CompositeStore},
    naming::{self, Hook, Naming},
    policy::{Access, unknown_document},
    predict_nmr, read_output, render,
    result::ToolResult,
    schema, selection,
    session::SessionStore,
    store::Documents,
    wire::{Principal, RequestId},
};
use crate::{access::Grants, engine::LocalEngine, envelope::Versions, tool_spec::ToolSpec};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, PoisonError},
};

/// Serves the [`catalog`] tools over a document store, running every call
/// on a bounded [`Executor`].
pub struct HeadlessHost {
    exec: Executor,
    store: Arc<dyn Documents>,
    attach: Option<Arc<CompositeStore>>,
    engine: LocalEngine,
    editable_pictures: bool,
    budgets: Budgets,
    versions: Versions,
    grants: Arc<Grants>,
    naming: Hook,
    calculations: Option<Arc<dyn Calculations>>,
    drawing_tools: Option<calculate::DrawingTools>,
    /// The live handles of attached results not yet written, by request.
    unsent: Mutex<HashMap<RequestId, Unsent>>,
}

/// An attached result the transport has not written yet.
struct Unsent {
    /// The live handles it was read from or names.
    handles: Vec<String>,
    /// A document_list result, which loses a revoked tab's row instead of
    /// being withheld whole.
    list: Option<ToolResult>,
}

/// The live tab handles a document_list result names.
fn listed(result: &ToolResult) -> impl Iterator<Item = &str> {
    documents(&result.value)
        .into_iter()
        .flatten()
        .filter_map(|row| row.get("document")?.as_str())
        .filter(|handle| live::is_tab_str(handle))
}

fn documents(
    value: &serde_json::Map<String, serde_json::Value>,
) -> Option<&Vec<serde_json::Value>> {
    value.get("value")?.get("documents")?.as_array()
}

/// The arguments that name a document.
const HANDLE_FIELDS: [&str; 4] = ["document", "source", "handle", "style_document"];

impl HeadlessHost {
    /// A host whose results report `app_version`; the app passes
    /// `reshiki::updates::CURRENT_VERSION`. It starts with
    /// [`Grants::none`], so file_open and file_save refuse every path.
    pub fn new(app_version: &'static str, budgets: Budgets) -> Self {
        let store = Arc::new(SessionStore::new(budgets.clone()));
        Self::with_store(app_version, budgets, store)
    }

    /// Builds the host with the supplied document store and no folder grants.
    pub fn with_store(
        app_version: &'static str,
        budgets: Budgets,
        store: Arc<dyn Documents>,
    ) -> Self {
        Self {
            exec: Executor::new(budgets.clone()),
            store,
            attach: None,
            engine: LocalEngine::default(),
            editable_pictures: false,
            budgets,
            versions: Versions::current(app_version),
            grants: Arc::new(Grants::none()),
            naming: None,
            calculations: None,
            drawing_tools: None,
            unsent: Mutex::default(),
        }
    }

    /// Explicitly enables attach mode for this connection. Used by the app
    /// after transport authentication.
    pub fn attached(app_version: &'static str, store: Arc<CompositeStore>) -> Self {
        Self {
            attach: Some(store.clone()),
            ..Self::with_store(app_version, Budgets::attach(), store)
        }
    }

    /// The name parser and generator behind import's `name` format and the
    /// name tool. Without them both answer `unsupported`.
    pub fn with_naming(self, naming: Arc<dyn Naming>) -> Self {
        Self {
            naming: Some(naming),
            ..self
        }
    }

    /// Installs the worker hook and its available calculation tools.
    pub fn with_calculations(self, calculations: Arc<dyn Calculations>) -> Self {
        Self {
            drawing_tools: calculations.drawing_tools(),
            calculations: Some(calculations),
            ..self
        }
    }

    /// Include editable drawings in export and render results for local CLI
    /// picture output. MCP hosts keep the default and return plain pictures.
    pub fn with_editable_pictures(self, editable_pictures: bool) -> Self {
        Self {
            editable_pictures,
            ..self
        }
    }

    /// The folders file_open and file_save may use, opened once at startup.
    pub fn with_grants(self, grants: Arc<Grants>) -> Self {
        Self { grants, ..self }
    }

    #[cfg(test)]
    pub(crate) fn exec(&self) -> &Executor {
        &self.exec
    }

    /// The host's document store, for this crate's tests and the app's
    /// parity tests, which read the stored drawing back.
    #[doc(hidden)]
    pub fn store(&self) -> &Arc<dyn Documents> {
        &self.store
    }
}

/// Runs one decoded call on the executor.
#[allow(clippy::too_many_arguments)]
async fn run(
    op: Op,
    ctx: Context,
    who: Principal,
    store: Arc<dyn Documents>,
    engine: LocalEngine,
    versions: Versions,
    budgets: Budgets,
    grants: Arc<Grants>,
    naming: Hook,
    calculations: Option<Arc<dyn Calculations>>,
    drawing_tools: Option<calculate::DrawingTools>,
    attached: bool,
) -> Result<ToolResult, OpError> {
    match op {
        // The other tools check through `blocking` or `effect`.
        Op::Info => ctx.checkpoint().map(|()| {
            let calculations = calculations
                .as_deref()
                .map(calculate::info)
                .unwrap_or_default();
            documents::info(&versions, &budgets, &grants, calculations, attached)
        }),
        Op::DocumentNew => documents::document_new(ctx, store, who, versions).await,
        Op::DocumentList => documents::document_list(ctx, store, who, versions, attached).await,
        Op::DocumentClose(args) => documents::document_close(ctx, store, who, versions, args).await,
        Op::Import(args) => import::import(ctx, store, engine, naming, who, versions, args).await,
        Op::Selection(args) => selection::selection(ctx, store, who, versions, budgets, args).await,
        Op::Inspect(args) => inspect::inspect(ctx, store, who, versions, budgets, args).await,
        Op::Analyze(args) => analyze::analyze(ctx, store, engine, who, versions, args).await,
        Op::PredictNmr(args) => predict_nmr::predict_nmr(ctx, store, who, versions, args).await,
        Op::Render(args) => render::render(ctx, store, who, versions, budgets, args).await,
        Op::Export(args) => export::export(ctx, store, engine, who, versions, budgets, args).await,
        Op::FileOpen(args) => {
            files::file_open(ctx, store, engine, grants, who, versions, budgets, args).await
        }
        Op::FileSave(args) => {
            files::file_save(ctx, store, engine, grants, who, versions, budgets, args).await
        }
        Op::Compose(args) => {
            compose::compose(ctx, store, engine, who, versions, budgets, *args).await
        }
        Op::Apply(args) => apply::apply(ctx, store, who, versions, args).await,
        Op::LabelAtoms(args) => label_atoms::label_atoms(ctx, store, who, versions, args).await,
        Op::Convert(args) => convert::convert(ctx, engine, naming, versions, budgets, args).await,
        Op::Name(args) => naming::name(ctx, store, naming, who, versions, args).await,
        Op::Schema(args) => ctx.checkpoint().map(|()| schema::run(&args, &versions)),
        Op::ExportInput(args) => export_input::export_input(ctx, versions, budgets, args).await,
        Op::ReadOutput(args) => {
            read_output::read_output(ctx, grants, versions, budgets, args).await
        }
        Op::CalculateScheme(args) => {
            let hook = drawing_tools
                .ok_or_else(|| unknown_tool("calculate_scheme"))?
                .scheme;
            calculate::scheme::run(ctx, store, who, versions, budgets, hook, args).await
        }
        Op::PathOrbitals(args) => {
            let hook = drawing_tools
                .ok_or_else(|| unknown_tool("path_orbitals"))?
                .path_orbitals;
            calculate::orbitals::run(ctx, store, who, versions, budgets, hook, args).await
        }
        Op::Calculate(args) => {
            let hook = calculations.ok_or_else(|| unknown_tool("calculate"))?;
            calculate::calculate(ctx, hook, versions, args).await
        }
    }
}

fn unknown_tool(tool: &str) -> OpError {
    OpError::new(ErrorKind::UnknownTool, format!("Unknown tool {tool}"))
}

impl ToolHost for HeadlessHost {
    fn catalog(&self) -> &'static [ToolSpec] {
        catalog::specs(
            self.attach.is_some(),
            self.calculations.is_some(),
            self.drawing_tools.is_some(),
        )
    }

    fn attached_principal(&self) -> Option<&Principal> {
        self.attach.as_deref().map(CompositeStore::principal)
    }

    /// Checks attach consent and decodes arguments before admitting work to
    /// the executor. Unknown tools and cancellations are protocol errors.
    /// Other errors become `is_error` results.
    async fn call(&self, call: Call) -> Result<ToolResult, OpError> {
        let Call {
            principal,
            request,
            tool,
            arguments,
            progress,
        } = call;
        let attached = self.attach.is_some();
        if let Some(store) = &self.attach {
            if &principal != store.principal() {
                return Ok(ToolResult::error(&unknown_document(), &self.versions));
            }
            if !self.catalog().iter().any(|spec| spec.name == tool) {
                return Err(unknown_tool(&tool));
            }
            if serde_json::to_vec(&arguments)
                .is_ok_and(|bytes| bytes.len() > self.budgets.max_request_bytes)
            {
                let error = OpError::new(
                    ErrorKind::Budget,
                    "Tool arguments exceed the attach request limit",
                );
                return Ok(ToolResult::error(&error, &self.versions));
            }
        }
        // The live handles this call names, to withhold its result if one
        // of them is revoked before it is sent.
        let handles: Vec<String> = HANDLE_FIELDS
            .iter()
            .filter_map(|field| arguments.get(field)?.as_str())
            .filter(|value| live::is_tab_str(value))
            .map(str::to_owned)
            .collect();
        let id = request.clone();
        let mut op =
            match catalog::decode(&tool, arguments, &self.budgets, self.catalog(), attached) {
                None => return Err(unknown_tool(&tool)),
                Some(Err(error)) => return Ok(ToolResult::error(&error, &self.versions)),
                Some(Ok(op)) => op,
            };
        match &mut op {
            Op::Export(args) => args.editable = self.editable_pictures,
            Op::Render(args) => args.editable = self.editable_pictures,
            _ => {}
        }
        let listing = matches!(op, Op::DocumentList);
        let mut ask = false;
        if let Some(store) = &self.attach
            && !matches!(op, Op::Info | Op::Schema(_))
        {
            let document = !matches!(op, Op::Convert(_) | Op::ExportInput(_) | Op::Calculate(_));
            match store.check_call(document) {
                Ok(first) => ask = first,
                Err(error) => return Ok(ToolResult::error(&error, &self.versions)),
            }
        }
        let attach = self.attach.clone();
        let consent = attach.as_ref().filter(|_| ask).map(CompositeStore::asking);
        let who = principal.clone();
        let store = Arc::clone(&self.store);
        let engine = self.engine.clone();
        let versions = self.versions.clone();
        let budgets = self.budgets.clone();
        let grants = Arc::clone(&self.grants);
        let naming = self.naming.clone();
        let calculations = self.calculations.clone();
        let drawing_tools = self.drawing_tools.clone();
        let deadline = if matches!(
            op,
            Op::Calculate(_) | Op::CalculateScheme(_) | Op::PathOrbitals(_)
        ) {
            budgets.calc_deadline
        } else {
            budgets.op_deadline
        };
        let outcome = self
            .exec
            .run(
                principal,
                request,
                progress,
                deadline,
                move |ctx| async move {
                    // The first document call waits here, under the executor's
                    // cancellation and deadline, for the user's answer.
                    if let Some(asking) = consent {
                        let req = ctx.request(who.clone(), Access::Read);
                        ctx.blocking(move || asking.wait(&req)).await?;
                    }
                    run(
                        op,
                        ctx,
                        who,
                        store,
                        engine,
                        versions,
                        budgets,
                        grants,
                        naming,
                        calculations,
                        drawing_tools,
                        attached,
                    )
                    .await
                },
            )
            .await;
        match outcome {
            Err(error) if error.kind == ErrorKind::Cancelled => Err(error),
            // Nothing derived from a tab revoked meanwhile reaches the agent.
            _ if attach
                .as_ref()
                .is_some_and(|store| store.suppressed(handles.iter().map(String::as_str))) =>
            {
                Ok(ToolResult::error(&unknown_document(), &self.versions))
            }
            outcome => {
                let result =
                    outcome.unwrap_or_else(|error| ToolResult::error(&error, &self.versions));
                // The transport asks again just before it writes the result.
                let mut handles = handles;
                if listing {
                    handles.extend(listed(&result).map(str::to_owned));
                }
                if attach.is_some() && !handles.is_empty() {
                    let list = listing.then(|| result.clone());
                    self.unsent
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .insert(id, Unsent { handles, list });
                }
                Ok(result)
            }
        }
    }

    fn client_named(&self, who: &Principal, name: &str) {
        if let Some(store) = self
            .attach
            .as_ref()
            .filter(|store| who == store.principal())
        {
            store.set_client(name);
        }
    }

    fn withheld(&self, who: &Principal, id: &RequestId) -> Option<ToolResult> {
        let store = self.attach.as_ref()?;
        let Unsent { handles, list } = self
            .unsent
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(id)?;
        if who != store.principal() {
            return None;
        }
        let revoked = store.revoked(handles.iter().map(String::as_str));
        if revoked.is_empty() {
            return None;
        }
        let Some(mut list) = list else {
            return Some(ToolResult::error(&unknown_document(), &self.versions));
        };
        if let Some(rows) = list
            .value
            .get_mut("value")
            .and_then(|value| value.get_mut("documents"))
            .and_then(|rows| rows.as_array_mut())
        {
            rows.retain(|row| {
                row.get("document")
                    .and_then(|handle| handle.as_str())
                    .is_none_or(|handle| !revoked.contains(&handle))
            });
        }
        Some(list)
    }

    fn cancel(&self, who: &Principal, id: &RequestId) {
        self.exec.cancel(who, id);
    }

    async fn drained(&self) {
        self.exec.drained().await;
    }
}

#[cfg(test)]
mod tests;
