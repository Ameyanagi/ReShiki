//! The `apply` tool: insert, delete, set, undo and redo on a session document.
//!
//! Every applied edit is ONE atomic store commit and one history step: an
//! insert as the app's assistant applies a draft (src/app/assistant/drafts.rs),
//! undo and redo as the app steps its history (src/app/history.rs), with the
//! label refresh the app runs afterwards computed beforehand. The app's UI
//! bookkeeping (selection, camera, status, recent molecules, keyboard
//! drawing) has no counterpart.
//!
//! # IDs
//!
//! `deleted` lists the object IDs an edit removed and `inserted` the IDs it
//! added. [`Document::next_id`] reuses a deleted maximum, so the two may share
//! IDs: a shared ID names a removed object before the edit and an inserted
//! one after it.
use super::{
    budget::Budgets,
    catalog::arguments,
    error::{ErrorKind, OpError},
    exec::Context,
    ids, live,
    policy::{Access, Effect},
    result::ToolResult,
    set::{self, Set},
    store::{Applied, Change, Documents, Edit, IdempotencyKey, Receipt, Req, Snapshot},
    wire::{
        DocHandle, IdRemapJson, ObjectId, Principal, Revision, described, handle_schema,
        ids_schema, nullable, object_id_schema, revision_schema, warnings,
    },
};
use crate::{
    atom_labels::{self, refresh::Refresh},
    document::Document,
    envelope::{IdRemap, Versions},
    tool_spec::{Hints, ToolSpec},
    transaction,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    hash::{DefaultHasher, Hash, Hasher},
    sync::Arc,
};

/// An insert without a source document.
pub const NO_SOURCE: &str = "insert needs a source document";

/// A delete with a source document.
pub const DELETE_SOURCE: &str = "delete takes no source; pass null";

/// A delete without IDs.
pub const NO_IDS: &str = "delete needs at least one object ID in ids";

/// An undo or redo with a source or IDs.
pub const STEP_ARGUMENTS: &str = "undo and redo take no source or ids; pass null for both";

/// A guarded edit without `base_revision`.
pub const NO_BASE: &str =
    "base_revision is required for delete, for insert with ids, and for undo and redo";

const SET_BASE: &str = "base_revision is required for set";

pub const APPLY: ToolSpec = ToolSpec {
    name: "apply",
    title: Some("Edit document"),
    description: "Edit a session document as one Undo step. Returns the revision, recorded, inserted and deleted IDs, and id_remap. Deleted IDs may be reused.",
    input_schema: schema,
    hints: Some(Hints {
        read_only: false,
        destructive: true,
        idempotent: false,
        open_world: false,
    }),
};

pub const ATTACH_APPLY: ToolSpec = ToolSpec {
    description: "Insert or replace from a readable source drawing, delete objects, or set properties without changing IDs. Shared tabs require Edit access, base_revision, and a nonempty idempotency_key. Live changes land as one Undo step owned by the user. Undo and redo are available for scratch drawings.",
    input_schema: attach_schema,
    ..APPLY
};

fn attach_schema() -> Value {
    schema_for(true)
}

fn schema() -> Value {
    schema_for(false)
}

fn schema_for(attached: bool) -> Value {
    let (edit, base, key) = if attached {
        (
            "Insert copies a source below the drawing or replaces ids. Delete removes ids. Set updates properties and preserves IDs. Undo and redo step through scratch history.",
            "The last revision you saw. Required for shared tabs and for all scratch edits except insert without ids.",
            "Required for shared tabs. Use a nonempty key unique to this exact edit to replay its result safely.",
        )
    } else {
        (
            "insert copies source below the drawing or replaces ids where they were. delete removes ids. set updates properties without reassigning IDs. undo and redo step through history, which keeps history_depth undo steps.",
            "The last revision you saw. Required except for insert without ids. A mismatch gives stale.",
            "At most 128 bytes, or null. It identifies one exact request: repeating the request with the same key returns the first result instead of editing again, and the same key with different arguments is invalid_arguments; after stale, retry with a new key.",
        )
    };
    json!({
        "type": "object",
        "properties": {
            "document": handle_schema(),
            "edit": {"type": "string", "enum": ["insert", "delete", "set", "undo", "redo"], "description": edit},
            "source": described(nullable(handle_schema()), "The document to copy for insert. Null for other edits."),
            "ids": described(nullable(ids_schema()), "Objects to replace or delete, where an abbreviation member pulls in the whole abbreviation. Null for other edits."),
            "base_revision": described(nullable(revision_schema()), base),
            "idempotency_key": described(nullable(json!({
                "type": "string",
                "maxLength": Budgets::default().max_idempotency_key_bytes,
            })), key),
            "set": set::schema(),
        },
        "required": ["document", "edit", "source", "ids", "base_revision", "idempotency_key", "set"],
        "additionalProperties": false,
        "$defs": {
            "set_target": set::target_schema(),
            "side": {"enum":["top","right","bottom","left"]},
            "anchor": {"anyOf":[
                object_id_schema(),
                {"type":"array","items":object_id_schema(),"minItems":2,"maxItems":2},
                {"type":"object","additionalProperties":false,"required":["atom","side"],
                 "properties":{"atom":object_id_schema(),"side":{"$ref":"#/$defs/side"}}}
            ]}
        },
    })
}

/// An `edit` value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Insert,
    Delete,
    Set,
    Undo,
    Redo,
}

/// The `apply` arguments as sent.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Arguments {
    document: DocHandle,
    edit: Kind,
    #[serde(default)]
    source: Option<DocHandle>,
    #[serde(default)]
    ids: Option<Vec<ObjectId>>,
    #[serde(default)]
    base_revision: Option<Revision>,
    #[serde(default)]
    idempotency_key: Option<String>,
    #[serde(default)]
    set: Option<Value>,
}

/// What an apply does.
#[derive(Debug)]
enum Action {
    /// Copies `source` into the document, replacing `ids` when there are any.
    Insert {
        source: DocHandle,
        ids: Vec<ObjectId>,
    },
    /// Deletes `ids`, never empty.
    Delete { ids: Vec<ObjectId> },
    /// Updates the properties of an existing object.
    Set(Set),
    /// Undoes, or with `redo` redoes, one history step.
    Step { redo: bool },
}

/// The decoded `apply` arguments.
#[derive(Debug)]
pub(crate) struct Apply {
    document: DocHandle,
    action: Action,
    base_revision: Option<Revision>,
    key: Option<IdempotencyKey>,
}

/// The digest of an idempotent request: [`DefaultHasher`] over the canonical
/// arguments, serde_json's compact text, whose object keys are sorted
/// (serde_json without `preserve_order`).
pub(super) fn digest(args: &Value) -> u64 {
    let mut hasher = DefaultHasher::new();
    args.to_string().hash(&mut hasher);
    hasher.finish()
}

/// Decodes the arguments before any work runs, in a fixed order: the shape,
/// the idempotency key's [`Budgets::max_idempotency_key_bytes`] and the ID
/// count, then the rules between fields:
///
/// - insert needs `source`; its `ids` are the objects to replace.
/// - delete takes no `source` and needs at least one ID.
/// - set needs a `set` payload and takes neither `source` nor `ids`.
/// - undo and redo take neither `source` nor `ids`.
/// - `base_revision` is required for set, for delete, for insert with IDs, and for
///   undo and redo. A replacement is guarded by its revision while an addition
///   may land on whatever the drawing is now; a deleted ID can be reused, and
///   a blind retried undo must not undo twice.
pub(crate) fn decode(args: Value, budgets: &Budgets, attached: bool) -> Result<Apply, OpError> {
    let digest = digest(&args);
    let Arguments {
        document,
        edit,
        source,
        ids,
        base_revision,
        idempotency_key,
        set,
    } = arguments(args)?;
    let mut key = checked_key(idempotency_key, digest, budgets)?;
    if let Some(ids) = &ids {
        ids::check_count(ids, budgets)?;
    }
    if edit != Kind::Set && set.is_some() {
        return Err(OpError::invalid("set is only valid with edit set").param("set"));
    }
    let action = match (edit, source, ids) {
        (Kind::Insert, None, _) => return Err(OpError::invalid(NO_SOURCE)),
        (Kind::Insert, Some(source), ids) => Action::Insert {
            source,
            ids: ids.unwrap_or_default(),
        },
        (Kind::Delete, Some(_), _) => return Err(OpError::invalid(DELETE_SOURCE)),
        (Kind::Delete, None, Some(ids)) if !ids.is_empty() => Action::Delete { ids },
        (Kind::Delete, None, _) => return Err(OpError::invalid(NO_IDS)),
        (Kind::Set, None, None) => {
            let set =
                set.ok_or_else(|| OpError::invalid("set needs a property edit").param("set"))?;
            Action::Set(set::decode(set, budgets)?)
        }
        (Kind::Set, _, _) => {
            return Err(OpError::invalid(
                "set takes no source or ids; pass null for both",
            ));
        }
        (Kind::Undo | Kind::Redo, None, None) => Action::Step {
            redo: edit == Kind::Redo,
        },
        (Kind::Undo | Kind::Redo, _, _) => return Err(OpError::invalid(STEP_ARGUMENTS)),
    };
    let guarded = match &action {
        Action::Insert { ids, .. } => !ids.is_empty(),
        Action::Delete { .. } | Action::Set(_) | Action::Step { .. } => true,
    };
    let live = attached && live::is_tab(&document);
    if live {
        if matches!(action, Action::Step { .. }) {
            // A shared tab cannot step history or replay a history receipt.
            key = None;
        } else {
            if base_revision.is_none() {
                return Err(OpError::invalid("base_revision is required for live edits")
                    .param("base_revision"));
            }
            require_live_key(key.as_ref())?;
        }
    } else if guarded && base_revision.is_none() {
        return Err(if edit == Kind::Set {
            OpError::invalid(SET_BASE).param("base_revision")
        } else {
            OpError::invalid(NO_BASE)
        });
    }
    Ok(Apply {
        document,
        action,
        base_revision,
        key,
    })
}

/// The request's key with its arguments' `digest`, at most
/// [`Budgets::max_idempotency_key_bytes`].
pub(super) fn checked_key(
    key: Option<String>,
    digest: u64,
    budgets: &Budgets,
) -> Result<Option<IdempotencyKey>, OpError> {
    let max_key = budgets.max_idempotency_key_bytes;
    if let Some(key) = &key
        && key.len() > max_key
    {
        return Err(OpError::invalid(format!(
            "idempotency_key is {} bytes; at most {max_key} are allowed",
            key.len()
        )));
    }
    Ok(key.map(|key| IdempotencyKey { key, digest }))
}

pub(super) fn require_live_key(key: Option<&IdempotencyKey>) -> Result<(), OpError> {
    if key.is_none_or(|key| key.key.is_empty()) {
        return Err(
            OpError::invalid("idempotency_key is required for live edits").param("idempotency_key"),
        );
    }
    Ok(())
}

/// The envelope value of an apply.
#[derive(Debug, Serialize)]
struct Outcome<'a> {
    effect: Effect,
    document: &'a DocHandle,
    revision: Revision,
    recorded: bool,
    inserted: &'a [ObjectId],
    id_remap: &'a IdRemapJson,
    deleted: &'a [ObjectId],
}

/// What an apply reports besides the commit's [`Applied`], worked out before
/// the commit so its receipt only encodes it.
struct Report {
    document: DocHandle,
    versions: Versions,
    inserted: Vec<ObjectId>,
    id_remap: IdRemapJson,
    deleted: Vec<ObjectId>,
    warnings: Vec<String>,
}

fn object_ids(ids: Vec<u64>) -> Vec<ObjectId> {
    ids.into_iter().map(ObjectId).collect()
}

impl Report {
    /// A report with no explicit insertions or deletions, as for set, undo and redo.
    fn new(document: DocHandle, versions: Versions) -> Self {
        Self {
            document,
            versions,
            inserted: Vec::new(),
            id_remap: IdRemapJson(Vec::new()),
            deleted: Vec::new(),
            warnings: Vec::new(),
        }
    }

    /// The successful result documented in [`super::catalog::RESULTS`].
    fn result(self, applied: &Applied) -> ToolResult {
        let messages = self
            .warnings
            .into_iter()
            .chain(applied.label_notice.iter().cloned())
            .collect();
        ToolResult::valid(
            Outcome {
                effect: Effect::Applied,
                document: &self.document,
                revision: applied.revision,
                recorded: applied.recorded,
                inserted: &self.inserted,
                id_remap: &self.id_remap,
                deleted: &self.deleted,
            },
            warnings(messages),
            self.versions,
        )
    }

    fn receipt(self) -> Receipt {
        Box::new(move |applied: &Applied| self.result(applied))
    }
}

/// What the stage before the effect decided.
#[expect(
    clippy::large_enum_variant,
    reason = "one Prepared is built per call and moved out once"
)]
pub(super) enum Prepared {
    /// The result, with no commit: a replayed receipt, a rejection, or an
    /// unkeyed undo or redo with nothing to step.
    Done(ToolResult),
    /// The change the effect commits.
    Commit(Change),
}

/// Fails with [`ErrorKind::Stale`] when `base` is given and differs from
/// `current`.
fn check_base(base: Option<Revision>, current: Revision) -> Result<(), OpError> {
    match base {
        Some(base) if base != current => Err(OpError::new(
            ErrorKind::Stale,
            format!(
                "base_revision {base} is not the current revision {current}; inspect the document and retry with a new idempotency_key"
            ),
        )
        .at_revision(current.0)
        .param("base_revision")),
        _ => Ok(()),
    }
}

/// The computed labels of `doc` as a commit leaves it, when the chemistry
/// changed and atoms remain: the commit clears computed labels and then
/// applies these, as the app's label refresh does once the edit is recorded
/// (src/app/label_refresh.rs). Without atoms the app computes nothing.
fn labels(doc: &Document, chemistry_changed: bool) -> Option<Result<Refresh, String>> {
    (chemistry_changed && !doc.atoms.is_empty()).then(|| {
        let mut view = doc.clone();
        atom_labels::clear_computed(&mut view);
        Refresh::calculate(&view, &Refresh::default())
    })
}

/// `base` after [`Document::delete`] of `ids`, and the object IDs that
/// removes, in `base` order. Nothing is deleted for no IDs.
fn without(base: &Document, ids: &[u64]) -> (Document, Vec<u64>) {
    let mut doc = base.clone();
    if ids.is_empty() {
        return (doc, Vec::new());
    }
    doc.delete(ids);
    let kept: HashSet<u64> = doc.object_ids().collect();
    let deleted = base.object_ids().filter(|id| !kept.contains(id)).collect();
    (doc, deleted)
}

/// An edited document before reconciliation, with what the edit inserted and
/// deleted.
struct Edited {
    doc: Document,
    inserted: Vec<u64>,
    id_remap: IdRemap,
    deleted: Vec<u64>,
}

/// Copies `fragment` into `base`, replacing `ids` with their whole
/// abbreviations, as the assistant applies a draft: [`crate::candidate`] with
/// the replacement [`Document::expand_abbreviation_selection`] expands
/// (canvas_tools.rs `replacement`).
///
/// The deleted IDs are worked out before the insert: the candidate deletes
/// first and the insert may reuse the deleted maximum, so a diff afterwards
/// would miss removed IDs that the insert reused. A candidate error is
/// [`ErrorKind::InvalidArguments`].
fn insert(base: &Document, fragment: &Document, ids: &[u64]) -> Result<Edited, OpError> {
    let replace = base.expand_abbreviation_selection(ids);
    let (_, deleted) = without(base, &replace);
    let (doc, inserted) = crate::candidate(base, fragment, &replace).map_err(OpError::invalid)?;
    let id_remap = IdRemap {
        pairs: fragment
            .all_ids()
            .into_iter()
            .zip(inserted.clone())
            .collect(),
    };
    Ok(Edited {
        doc,
        inserted,
        id_remap,
        deleted,
    })
}

/// Deletes `ids` as the app deletes a selection
/// (src/app/selection_edits.rs `delete_selection`): [`Document::delete`],
/// which pulls in whole abbreviations.
fn delete(base: &Document, ids: &[u64]) -> Edited {
    let (doc, deleted) = without(base, ids);
    Edited {
        doc,
        inserted: Vec::new(),
        id_remap: IdRemap { pairs: Vec::new() },
        deleted,
    }
}

/// The principal's document `handle` for editing, at `base` when given.
pub(super) fn current(
    store: &dyn Documents,
    req: &Req,
    handle: &DocHandle,
    base: Option<Revision>,
) -> Result<Snapshot, OpError> {
    let snapshot = store.snapshot(req, handle)?;
    check_base(base, snapshot.revision)?;
    Ok(snapshot)
}

/// The stored receipt for `key`, as the result.
fn replay(
    store: &dyn Documents,
    req: &Req,
    document: &DocHandle,
    key: &IdempotencyKey,
) -> Result<Option<Prepared>, OpError> {
    Ok(store
        .receipt(req, document, key)?
        .map(|receipt| Prepared::Done(Arc::unwrap_or_clone(receipt))))
}

/// Everything before the effect, on the blocking pool: `edit` between two
/// receipt lookups for a keyed call.
///
/// Both lookups are fast paths, as the commit checks the key again under its
/// lock. The second one serves a call that ends without a commit: another
/// call with the same key may have committed since the first lookup, and its
/// receipt (or the key's reuse) then wins over what this call made of the
/// changed document, such as [`ErrorKind::Stale`], as it does in the commit.
/// Busy, timeout and cancellation leave immediately without another store call.
pub(super) fn prepare(
    store: &dyn Documents,
    req: &Req,
    document: &DocHandle,
    key: Option<&IdempotencyKey>,
    edit: impl FnOnce() -> Result<Prepared, OpError>,
) -> Result<Prepared, OpError> {
    let Some(key) = key else {
        return edit();
    };
    if let Some(replayed) = replay(store, req, document, key)? {
        return Ok(replayed);
    }
    match edit() {
        Ok(Prepared::Commit(change)) => Ok(Prepared::Commit(change)),
        Err(error)
            if matches!(
                error.kind,
                ErrorKind::Busy | ErrorKind::Timeout | ErrorKind::Cancelled
            ) =>
        {
            Err(error)
        }
        outcome => match replay(store, req, document, key)? {
            Some(replayed) => Ok(replayed),
            None => outcome,
        },
    }
}

/// Runs `prepare` on the blocking pool, then commits its change as the
/// single effect: one history step, with the revision, owner and
/// idempotency key checked again under the store's lock. Nothing runs after
/// it. A cancel that arrives after it ends the call as
/// [`ErrorKind::Cancelled`] (no response), and a retry with the same key
/// replays the stored receipt.
pub(super) async fn commit(
    mut ctx: Context,
    store: Arc<dyn Documents>,
    who: Principal,
    document: DocHandle,
    source: Option<DocHandle>,
    prepare: impl FnOnce(&dyn Documents, &Req) -> Result<Prepared, OpError> + Send + 'static,
) -> Result<ToolResult, OpError> {
    let req = Req {
        source,
        ..ctx.request(who, Access::Edit)
    };
    let prepared = {
        let (store, req) = (Arc::clone(&store), req.clone());
        ctx.blocking(move || prepare(store.as_ref(), &req)).await?
    };
    let change = match prepared {
        Prepared::Done(result) => return Ok(result),
        Prepared::Commit(change) => change,
    };
    let receipt = ctx
        .effect(move || store.commit(&req, &document, change))
        .await?;
    Ok(Arc::unwrap_or_clone(receipt))
}

/// The revision and ID checks, the edit, its reconciliation and the label
/// precompute.
fn edit(
    store: &dyn Documents,
    req: &Req,
    versions: Versions,
    apply: Apply,
) -> Result<Prepared, OpError> {
    let Apply {
        document,
        action,
        base_revision,
        key,
    } = apply;
    let (snapshot, edited) = match action {
        Action::Step { redo } => {
            let step = store.step_target(req, &document, redo)?;
            check_base(base_revision, step.revision)?;
            let report = Report::new(document, versions);
            let (chemistry_changed, labels) = match &step.target {
                // As the app's undo and redo, which clear computed labels
                // when the chemistry changed and refresh them afterwards.
                Some(target) => {
                    let changed = transaction::chemistry_changed(&step.current, target);
                    (changed, labels(target, changed))
                }
                // Nothing to step. A keyed call still commits, which changes
                // nothing but binds its key to this request.
                None if key.is_none() => {
                    return Ok(Prepared::Done(report.result(&Applied {
                        revision: step.revision,
                        recorded: false,
                        chemistry_changed: false,
                        label_notice: None,
                    })));
                }
                None => (false, None),
            };
            return Ok(Prepared::Commit(Change {
                base: step.revision,
                label_generation: 0,
                deleted: Vec::new(),
                edit: Edit::Step {
                    redo,
                    chemistry_changed,
                },
                key,
                labels,
                receipt: report.receipt(),
            }));
        }
        Action::Insert { source, ids } => {
            let snapshot = current(store, req, &document, base_revision)?;
            let ids = ids::resolve(&snapshot.doc, &ids)?;
            let source_req = Req {
                access: Access::Read,
                ..req.clone()
            };
            let fragment = store.snapshot(&source_req, &source)?.doc;
            let edited = insert(&snapshot.doc, &fragment, &ids)?;
            (snapshot, edited)
        }
        Action::Delete { ids } => {
            let snapshot = current(store, req, &document, base_revision)?;
            let ids = ids::resolve(&snapshot.doc, &ids)?;
            let edited = delete(&snapshot.doc, &ids);
            (snapshot, edited)
        }
        Action::Set(set) => {
            let snapshot = current(store, req, &document, base_revision)?;
            let (doc, mut notices) = set.edit(&snapshot.doc)?;
            let mut report = Report::new(document, versions.clone());
            if doc == *snapshot.doc {
                report.warnings = notices.messages(&doc);
                return Ok(unchanged(&snapshot, doc, key, report.receipt()));
            }
            return replace(store, req, &snapshot, doc, key, &versions, |doc| {
                report.inserted = std::mem::take(&mut notices.inserted);
                // Blank text and GUI reconciliation can remove existing annotations.
                let mut kept: HashSet<_> = doc.object_ids().collect();
                // A new arrow or bracket can reuse a deleted annotation's ID.
                for id in &report.inserted {
                    kept.remove(&id.0);
                }
                report.deleted = snapshot
                    .doc
                    .object_ids()
                    .filter(|id| !kept.contains(id))
                    .map(ObjectId)
                    .collect();
                report.warnings = notices.messages(doc);
                report.receipt()
            });
        }
    };
    let Edited {
        doc,
        inserted,
        id_remap,
        deleted,
    } = edited;
    let report = Report {
        document,
        versions: versions.clone(),
        inserted: object_ids(inserted),
        id_remap: IdRemapJson::from(&id_remap),
        deleted: object_ids(deleted.clone()),
        warnings: Vec::new(),
    };
    let prepared = replace(store, req, &snapshot, doc, key, &versions, |_| {
        report.receipt()
    })?;
    Ok(match prepared {
        Prepared::Commit(change) => Prepared::Commit(Change { deleted, ..change }),
        done => done,
    })
}

/// Commit an unchanged snapshot, so the store checks the revision and can
/// bind the request's key without running repairs or recording history.
pub(super) fn unchanged(
    snapshot: &Snapshot,
    mut doc: Document,
    key: Option<IdempotencyKey>,
    receipt: Receipt,
) -> Prepared {
    let reconciled = transaction::replace(&mut doc, (*snapshot.doc).clone());
    Prepared::Commit(Change {
        base: snapshot.revision,
        label_generation: snapshot.label_generation,
        edit: Edit::Replace { doc, reconciled },
        deleted: Vec::new(),
        key,
        labels: None,
        receipt,
    })
}

/// The commit that replaces the edit snapshot `snapshot` with `doc`:
/// [`transaction::prepare_edit`] against it and the full label precompute. A
/// rejection is an `is_error` result with validation `rejected` and no
/// commit.
pub(super) fn replace(
    store: &dyn Documents,
    req: &Req,
    snapshot: &Snapshot,
    mut doc: Document,
    key: Option<IdempotencyKey>,
    versions: &Versions,
    receipt: impl FnOnce(&Document) -> Receipt,
) -> Result<Prepared, OpError> {
    store.fits(req, &snapshot.handle, &snapshot.doc, &doc)?;
    let reconciled = match transaction::prepare_edit(
        &mut doc,
        (*snapshot.doc).clone(),
        transaction::reconcile,
    ) {
        Ok(reconciled) => reconciled,
        Err(rejection) => {
            return Ok(Prepared::Done(ToolResult::rejected(
                rejection,
                Vec::new(),
                versions,
            )));
        }
    };
    // The inputs `Reconciled::commit` decides with.
    let chemistry_changed = transaction::chemistry_changed(reconciled.before(), &doc);
    let labels = labels(&doc, chemistry_changed);
    let receipt = receipt(&doc);
    Ok(Prepared::Commit(Change {
        base: snapshot.revision,
        label_generation: snapshot.label_generation,
        edit: Edit::Replace { doc, reconciled },
        deleted: Vec::new(),
        key,
        labels,
        receipt,
    }))
}

/// Applies one edit to a session document.
///
/// - Insert, delete and set: edit a copy of the snapshot, then [`replace`]
///   through the shared reconciliation path, all on the blocking pool.
/// - Undo and redo: the store's step target, checked against
///   `base_revision`; nothing to step gives `recorded: false`, without a
///   commit unless the call is keyed.
/// - A keyed call looks for its receipt before this stage and, when it ends
///   without a commit, again after it (see [`prepare`]).
/// - The store's commit is the single effect (see [`commit`]).
///
/// The successful result contract is in [`super::catalog::RESULTS`].
pub(crate) async fn apply(
    ctx: Context,
    store: Arc<dyn Documents>,
    who: Principal,
    versions: Versions,
    apply: Apply,
) -> Result<ToolResult, OpError> {
    let document = apply.document.clone();
    let key = apply.key.clone();
    let handle = document.clone();
    let source = match &apply.action {
        Action::Insert { source, .. } => Some(source.clone()),
        _ => None,
    };
    commit(ctx, store, who, document, source, move |store, req| {
        prepare(store, req, &handle, key.as_ref(), || {
            edit(store, req, versions, apply)
        })
    })
    .await
}

#[cfg(test)]
mod tests;
