//! The `label_atoms` tool: predicted shifts written onto a session document
//! as atom numbers, as one undo step.
//!
//! It is bound to the revision `predict_nmr` returned, so rows never land on
//! atoms that an edit since then removed or renumbered, and it commits
//! through apply's receipt replay and atomic commit.
use super::{
    apply::{self, Prepared},
    budget::Budgets,
    catalog::arguments,
    error::{ErrorKind, OpError},
    exec::Context,
    live,
    policy::Effect,
    result::ToolResult,
    store::{Applied, Documents, IdempotencyKey, Receipt, Req},
    wire::{
        DocHandle, ObjectId, Principal, Revision, described, handle_schema, nullable,
        object_id_schema, revision_schema, warnings,
    },
};
use crate::{
    envelope::Versions,
    tool_spec::{Hints, ToolSpec},
};
use reshiki_io::nmr::{self, LabelFormat, MAX_DECIMALS};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;

pub const LABEL_ATOMS: ToolSpec = ToolSpec {
    name: "label_atoms",
    title: Some("Label atoms"),
    description: "Write predict_nmr rows onto atoms as their atom numbers, as one undo step.",
    input_schema: schema,
    hints: Some(Hints {
        read_only: false,
        destructive: true,
        idempotent: true,
        open_world: false,
    }),
};

pub const ATTACH_LABEL_ATOMS: ToolSpec = ToolSpec {
    description: "Write predict_nmr rows onto atoms as atom numbers. Shared tabs require Edit access, base_revision, and a nonempty idempotency_key. Live changes land as one Undo step owned by the user.",
    ..LABEL_ATOMS
};

fn schema() -> Value {
    let row = json!({
        "type": "object",
        "properties": {"atom": object_id_schema(), "ppm": nullable(json!({"type": "number"}))},
        "required": ["atom", "ppm"],
        "additionalProperties": false,
    });
    json!({
        "type": "object",
        "properties": {
            "document": handle_schema(),
            "rows": described(json!({"type": "array", "maxItems": Budgets::default().max_ids, "items": row}), "predict_nmr's rows; a null ppm is skipped."),
            "format": {"type": "string", "enum": ["value", "numbers", "ppm", "both"]},
            "decimals": described(nullable(json!({"type": "integer", "minimum": 0, "maximum": MAX_DECIMALS})), "ppm decimals; null for 2."),
            "base_revision": described(revision_schema(), "The revision predict_nmr returned."),
            "idempotency_key": described(nullable(json!({
                "type": "string",
                "maxLength": Budgets::default().max_idempotency_key_bytes,
            })), "As in apply."),
        },
        "required": ["document", "rows", "format", "decimals", "base_revision", "idempotency_key"],
        "additionalProperties": false,
    })
}

/// One row as sent.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Row {
    atom: ObjectId,
    /// Required, as the schema says: an omitted Option is not null here.
    #[serde(deserialize_with = "Option::deserialize")]
    ppm: Option<f64>,
}

/// The `label_atoms` arguments as sent.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Arguments {
    document: DocHandle,
    rows: Vec<Row>,
    format: String,
    #[serde(default)]
    decimals: Option<u64>,
    base_revision: Revision,
    #[serde(default)]
    idempotency_key: Option<String>,
}

/// The decoded `label_atoms` arguments.
#[derive(Debug)]
pub(crate) struct LabelAtoms {
    document: DocHandle,
    rows: Vec<(u64, Option<f64>)>,
    format: LabelFormat,
    decimals: u8,
    base_revision: Revision,
    key: Option<IdempotencyKey>,
}

/// Decodes the arguments before any work runs: the shape, the idempotency
/// key, the row count, the format, then the decimals: 0 to [`MAX_DECIMALS`],
/// and 2 for null, as for rows that do not name their nucleus.
pub(crate) fn decode(
    args: Value,
    budgets: &Budgets,
    attached: bool,
) -> Result<LabelAtoms, OpError> {
    let digest = apply::digest(&args);
    let Arguments {
        document,
        rows,
        format,
        decimals,
        base_revision,
        idempotency_key,
    } = arguments(args)?;
    let key = apply::checked_key(idempotency_key, digest, budgets)?;
    if attached && live::is_tab(&document) {
        apply::require_live_key(key.as_ref())?;
    }
    if rows.len() > budgets.max_ids {
        return Err(OpError::new(
            ErrorKind::Budget,
            format!(
                "{} rows were given; at most {} are allowed per request",
                rows.len(),
                budgets.max_ids
            ),
        )
        .param("rows"));
    }
    let format = LabelFormat::from_code(&format).ok_or_else(|| {
        OpError::invalid("format must be value, numbers, ppm or both").param("format")
    })?;
    let decimals = match decimals {
        None => nmr::default_decimals(None),
        Some(decimals) => u8::try_from(decimals)
            .ok()
            .filter(|decimals| *decimals <= MAX_DECIMALS)
            .ok_or_else(|| {
                OpError::invalid(format!("decimals must be 0 to {MAX_DECIMALS}")).param("decimals")
            })?,
    };
    Ok(LabelAtoms {
        document,
        rows: rows.into_iter().map(|row| (row.atom.0, row.ppm)).collect(),
        format,
        decimals,
        base_revision,
        key,
    })
}

/// The envelope value of a labelling.
#[derive(Debug, Serialize)]
struct Outcome<'a> {
    effect: Effect,
    document: &'a DocHandle,
    revision: Revision,
    recorded: bool,
    labeled: &'a [ObjectId],
}

/// The edit at `base_revision`: every row checked, then the numbers written
/// into a copy that [`apply::replace`] reconciles, as the app reconciles an
/// atom-number edit; a copy equal to the snapshot commits `recorded: false`
/// unchanged, which still binds the key. An atom that is not in the
/// drawing is [`ErrorKind::UnknownObject`]; any other bad row is
/// [`ErrorKind::InvalidArguments`]. Either changes nothing.
fn edit(
    store: &dyn Documents,
    req: &Req,
    versions: Versions,
    args: LabelAtoms,
) -> Result<Prepared, OpError> {
    let LabelAtoms {
        document,
        rows,
        format,
        decimals,
        base_revision,
        key,
    } = args;
    let snapshot = apply::current(store, req, &document, Some(base_revision))?;
    if let Some((atom, _)) = rows
        .iter()
        .find(|(atom, _)| snapshot.doc.atom(*atom).is_none())
    {
        return Err(OpError::new(
            ErrorKind::UnknownObject,
            format!("Atom {atom} is not in the drawing"),
        )
        .param("rows"));
    }
    let mut labelled = (*snapshot.doc).clone();
    let labeled = nmr::write_labels(&mut labelled, &rows, format, decimals)
        .map_err(|error| OpError::invalid(error).param("rows"))?;
    let labeled: Vec<ObjectId> = labeled.into_iter().map(ObjectId).collect();
    let result = versions.clone();
    let receipt: Receipt = Box::new(move |applied: &Applied| {
        ToolResult::valid(
            Outcome {
                effect: Effect::Applied,
                document: &document,
                revision: applied.revision,
                recorded: applied.recorded,
                labeled: &labeled,
            },
            warnings(applied.label_notice.iter().cloned().collect()),
            result,
        )
    });
    if labelled != *snapshot.doc {
        return apply::replace(store, req, &snapshot, labelled, key, &versions, |_| receipt);
    }
    // Nothing to write: commit the snapshot as it is, without reconciliation,
    // which could normalize a drawing this call leaves alone. History
    // records nothing, and a key is bound as for any other commit.
    Ok(apply::unchanged(&snapshot, labelled, key, receipt))
}

/// Writes the rows' labels onto a session document, at `base_revision` and
/// with edit access, as one history step.
///
/// The successful result contract is in [`super::catalog::RESULTS`].
pub(crate) async fn label_atoms(
    ctx: Context,
    store: Arc<dyn Documents>,
    who: Principal,
    versions: Versions,
    args: LabelAtoms,
) -> Result<ToolResult, OpError> {
    let document = args.document.clone();
    let key = args.key.clone();
    let handle = document.clone();
    apply::commit(ctx, store, who, document, None, move |store, req| {
        apply::prepare(store, req, &handle, key.as_ref(), || {
            edit(store, req, versions, args)
        })
    })
    .await
}

#[cfg(test)]
mod tests;
