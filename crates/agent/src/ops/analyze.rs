//! The `analyze` tool: molecular properties of a session document or of the
//! atoms a selection covers.
use super::{
    budget::Budgets,
    catalog::arguments,
    error::{ErrorKind, OpError},
    exec::Context,
    ids,
    policy::Access,
    result::ToolResult,
    store::Documents,
    wire::{
        AnalysisJson, DocHandle, ObjectId, Principal, described, handle_schema, ids_schema,
        nullable, warnings,
    },
};
use crate::{
    document::Document,
    editing,
    engine::{LocalEngine, Request, Response},
    envelope::{Versions, Warning},
    tool_spec::{Hints, ToolSpec},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;

/// The app's message when the engine returns no analysis for a selection
/// (src/app/inspector.rs); a warning for the whole drawing.
pub const NO_PROPERTIES: &str = "No molecular properties were returned.";

/// A selection that covers no atom.
pub const NO_ATOMS: &str = "Select at least one atom";

pub const ANALYZE: ToolSpec = ToolSpec {
    name: "analyze",
    title: Some("Analyze chemistry"),
    description: "Compute the molecular properties of a session document: SMILES, formula, mass, exact mass, logP, TPSA, hydrogen-bond donors and acceptors, rings, unpaired electrons, InChI and InChIKey.",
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
            "ids": described(nullable(ids_schema()), "The part to analyze, or null for the whole drawing, as the app's inspector does: the selected atoms, where any abbreviation member pulls in the whole abbreviation. analyzed_atoms lists them; the selection must cover at least one atom."),
        },
        "required": ["document", "ids"],
        "additionalProperties": false,
    })
}

/// The `analyze` arguments.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Analyze {
    document: DocHandle,
    #[serde(default)]
    ids: Option<Vec<ObjectId>>,
}

pub(crate) fn decode(args: Value, budgets: &Budgets) -> Result<Analyze, OpError> {
    let analyze: Analyze = arguments(args)?;
    if let Some(ids) = &analyze.ids {
        ids::check_count(ids, budgets)?;
    }
    Ok(analyze)
}

/// What one analysis covers.
#[doc(hidden)]
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    /// The atoms analyzed, in document order.
    pub atoms: Vec<u64>,
    /// The drawing sent to the engine.
    pub doc: Document,
}

/// The part of `doc` that `ids` select, or the whole drawing for `None`.
///
/// - The whole drawing goes to the engine as it is, as the app's Analyze
///   command sends it (src/app/engine_jobs.rs `analyze_drawing`).
/// - A selection is first checked with [`ids::resolve`]. Then, as the app's
///   inspector analyzes a selection (src/app/inspector.rs
///   `property_document`), [`editing::analysis_atoms`] picks the atoms (an
///   abbreviation member pulls in the whole abbreviation) and
///   [`editing::analysis_document`] cuts them out without computed labels.
///   A selection without atoms is [`ErrorKind::InvalidArguments`].
#[doc(hidden)]
pub fn part(doc: &Document, ids: Option<&[ObjectId]>) -> Result<Part, OpError> {
    let Some(ids) = ids else {
        // The whole drawing leaves out Illustration molecules.
        let doc = crate::purpose::only(doc, crate::purpose::Purpose::is_chemical).into_owned();
        return Ok(Part {
            atoms: doc.atoms.iter().map(|atom| atom.id).collect(),
            doc,
        });
    };
    let selected = ids::resolve(doc, ids)?;
    let atoms = editing::analysis_atoms(doc, &selected);
    if atoms.is_empty() {
        return Err(OpError::new(ErrorKind::InvalidArguments, NO_ATOMS));
    }
    let doc = editing::analysis_document(doc, &atoms);
    Ok(Part { atoms, doc })
}

/// The envelope value of an analysis.
#[derive(Debug, Serialize)]
struct Analyzed {
    analysis: Option<AnalysisJson>,
    analyzed_atoms: Vec<ObjectId>,
}

/// The result for an engine `response` to the analysis of `atoms`.
///
/// The engine's warnings become envelope warnings. Without an analysis, a
/// selection fails with [`NO_PROPERTIES`] as the app's inspector does; the
/// whole drawing gets `analysis: null` and that message as a last warning.
fn analyzed(
    response: Response,
    whole: bool,
    atoms: Vec<u64>,
    versions: Versions,
) -> Result<ToolResult, OpError> {
    let Response {
        analysis,
        warnings: messages,
        ..
    } = response;
    let mut warnings = warnings(messages);
    if analysis.is_none() {
        if !whole {
            return Err(OpError::failed(NO_PROPERTIES));
        }
        warnings.push(Warning {
            message: NO_PROPERTIES.to_owned(),
        });
    }
    Ok(ToolResult::valid(
        Analyzed {
            analysis: analysis.map(AnalysisJson::from),
            analyzed_atoms: atoms.into_iter().map(ObjectId).collect(),
        },
        warnings,
        versions,
    ))
}

/// Analyzes the document, or the [`part`] `ids` select, with read access.
///
/// Read-only: unlike `App::analysis_ready` (src/app/engine_jobs.rs), which
/// copies the engine's computed labels back into the open drawing, analyze
/// never changes the session document, so its revision stays the same and
/// its computed-label cache is not refreshed.
///
/// The successful result contract is in [`super::catalog::RESULTS`].
pub(crate) async fn analyze(
    ctx: Context,
    store: Arc<dyn Documents>,
    engine: LocalEngine,
    who: Principal,
    versions: Versions,
    analyze: Analyze,
) -> Result<ToolResult, OpError> {
    let Analyze { document, ids } = analyze;
    let whole = ids.is_none();
    let req = ctx.request(who, Access::Read);
    let Part { atoms, doc } = ctx
        .blocking(move || {
            let snapshot = store.snapshot(&req, &document)?;
            part(&snapshot.doc, ids.as_deref())
        })
        .await?;
    let response = engine
        .request(Request::molecule("analyze", doc))
        .await
        .map_err(OpError::failed);
    ctx.checkpoint()?;
    analyzed(response?, whole, atoms, versions)
}

#[cfg(test)]
mod tests;
