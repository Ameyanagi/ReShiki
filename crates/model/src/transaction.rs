//! GUI-free edit finalization shared by the app and future API hosts.
//!
//! An edit mutates a [`Document`] directly and then hands the pre-edit snapshot
//! to [`reconcile`], which repairs derived state and either accepts the edit or
//! rolls the document back with a [`Rejection`]. [`Reconciled::commit`] then
//! clears computed labels after chemistry changes and records the undo frame.
//! [`apply`] runs both phases for hosts without observers.
//!
//! Hosts keep the UI bookkeeping: status and error text, revision, cleanup
//! preview, cached analysis, label refresh, observer context, selection pruning
//! and autosave.
//!
//! The candidate pipelines at chains.rs:262, editing.rs:1177, joining.rs:210,
//! rings.rs:236, templates.rs:271/729 and src/keyboard_drawing.rs:520
//! intentionally use their own order (groups before reactions) and are NOT
//! routed here.
use crate::document::{Atom, Document, History};
use std::collections::{HashMap, HashSet};

/// Whether the edit from `before` to `after` changes chemistry rather than only
/// its presentation.
///
/// Bond colors, highlights, z-order, double-bond placement, secondary display,
/// stereo indicators and CIP labels, and atom text styles, marks, label display,
/// CIP labels and label hydrogens are display-only. Aromatic bonds and matching
/// projection bonds also ignore their display and direction. Everything else
/// counts, including atom positions and authoritative generic definitions, so
/// any atom move or generic choice/repeat edit is a chemistry change.
pub fn chemistry_changed(before: &Document, after: &Document) -> bool {
    before.generic != after.generic
        || before.bonds.len() != after.bonds.len()
        || before.bonds.iter().zip(&after.bonds).any(|(a, b)| {
            let undirected =
                a.order == 4 && b.order == 4 || a.order == b.order && a.projection && b.projection;
            chemical_bond(a, undirected) != chemical_bond(b, undirected)
                || match (undirected && a.a > a.b, undirected && b.a > b.b) {
                    (false, false) | (true, true) => a.stereo_atoms != b.stereo_atoms,
                    (true, false) => !a.stereo_atoms.iter().rev().eq(&b.stereo_atoms),
                    (false, true) => !a.stereo_atoms.iter().eq(b.stereo_atoms.iter().rev()),
                }
        })
        || before.atoms.len() != after.atoms.len()
        || before
            .atoms
            .iter()
            .zip(&after.atoms)
            .any(|(a, b)| chemical_atom(a) != chemical_atom(b))
}

/// Exhaustive patterns make a newly added field an explicit classification
/// decision. Borrowed views avoid cloning strings and presentation payloads.
fn chemical_atom(atom: &Atom) -> impl PartialEq + '_ {
    let Atom {
        map_origin: _,
        display: _,
        cip_label: _,
        steroid_label: _,
        smarts,
        undefined_stereo: _,
        undefined_pseudoasymmetric: _,
        marks: _,
        mark_serial: _,
        label_h: _,
        resting_state: _,
        text_style: _,
        id,
        element,
        position,
        depth,
        centroid,
        attachment,
        charge,
        radical_electrons,
        singlet,
        isotope,
        explicit_h,
        no_implicit,
        aromatic,
        stereo,
        stereo_group,
        map_num,
        purpose,
    } = atom;
    (
        (
            smarts,
            id,
            element,
            position,
            depth,
            centroid,
            attachment,
            charge,
            radical_electrons,
            singlet,
        ),
        (
            isotope,
            explicit_h,
            no_implicit,
            aromatic,
            stereo,
            stereo_group,
            map_num,
            purpose,
        ),
    )
}

fn chemical_bond(bond: &crate::document::Bond, undirected: bool) -> impl PartialEq + '_ {
    let crate::document::Bond {
        distance_derived: _,
        highlight: _,
        z_order: _,
        indicator: _,
        cip_label: _,
        smarts,
        undefined_stereo: _,
        double_position: _,
        secondary_display: _,
        color: _,
        stereo_atoms: _,
        highlight_style,
        ring_arc,
        projection,
        stereo_authoritative,
        a,
        b,
        order,
        display,
        stereo,
    } = bond;
    let endpoints = if undirected && a > b {
        (*b, *a)
    } else {
        (*a, *b)
    };
    (
        (
            smarts,
            highlight_style,
            ring_arc,
            !undirected && *projection,
            stereo_authoritative,
        ),
        (endpoints, order, (!undirected).then_some(display), stereo),
    )
}

/// The atoms whose valence inputs an edit from `before` changed: new atoms,
/// atoms with a changed element, charge, radical count, hydrogens,
/// aromaticity or isotope, and both ends of each bond added, removed or
/// changed in order or direction.
pub(crate) fn edited_atoms(before: &Document, document: &Document) -> HashSet<u64> {
    let pair = |a: u64, b: u64| (a.min(b), a.max(b));
    let valence = |a: &Atom| {
        (
            a.element.clone(),
            a.charge,
            a.radical_electrons,
            a.explicit_h,
            a.no_implicit,
            a.aromatic,
            a.isotope,
        )
    };
    let atoms: HashMap<_, _> = before.atoms.iter().map(|a| (a.id, a)).collect();
    let old: HashMap<_, _> = before.bonds.iter().map(|b| (pair(b.a, b.b), b)).collect();
    let new: HashMap<_, _> = document.bonds.iter().map(|b| (pair(b.a, b.b), b)).collect();
    document
        .atoms
        .iter()
        .filter(|a| {
            atoms
                .get(&a.id)
                .is_none_or(|old| valence(old) != valence(a))
        })
        .map(|a| a.id)
        .chain(
            document
                .bonds
                .iter()
                .filter(|b| {
                    old.get(&pair(b.a, b.b))
                        .is_none_or(|o| (o.a, o.order) != (b.a, b.order))
                })
                .chain(
                    before
                        .bonds
                        .iter()
                        .filter(|b| !new.contains_key(&pair(b.a, b.b))),
                )
                .flat_map(|b| [b.a, b.b]),
        )
        .collect()
}

/// Recounts the radicals of each radical atom with a fixed hydrogen count
/// whose bonds, charge or hydrogens an edit from `before` changed. As in
/// RDKit, such an atom's radicals are its valence deficit, so a bond drawn to
/// `[C]` leaves three and removing it restores four, instead of a stored
/// count that conflicts with the chemistry. An edit that sets the radical
/// count itself keeps it.
pub fn recount_radicals(before: &Document, document: &mut Document) {
    let previous: HashMap<_, _> = before
        .atoms
        .iter()
        .map(|a| (a.id, a.radical_electrons))
        .collect();
    let edited = edited_atoms(before, document);
    let counts: HashMap<_, _> = document
        .atoms
        .iter()
        .filter(|a| {
            a.no_implicit
                && a.radical_electrons != 0
                && edited.contains(&a.id)
                && previous
                    .get(&a.id)
                    .is_none_or(|&count| count == a.radical_electrons)
        })
        .filter_map(|a| Some((a.id, valence_radicals(document, a)?)))
        .collect();
    for atom in &mut document.atoms {
        if let Some(&count) = counts.get(&atom.id) {
            atom.radical_electrons = count;
            atom.singlet &= count == 2;
        }
    }
}

/// RDKit's radical count for `atom` with no implicit hydrogens, from its own
/// bonds and fixed hydrogens. Neighbours are placeholders: only their bond
/// orders count.
fn valence_radicals(document: &Document, atom: &Atom) -> Option<u8> {
    use crate::chemistry::{ELEMENTS, graph};
    let focus = graph::Atom {
        atomic_number: u8::try_from(ELEMENTS.iter().position(|e| e.symbol == atom.element)?)
            .ok()?,
        charge: i8::try_from(atom.charge).ok()?,
        explicit_hydrogens: u8::try_from(atom.explicit_h).ok()?,
        no_implicit: true,
        aromatic: atom.aromatic,
        radical_electrons: atom.radical_electrons,
        ..Default::default()
    };
    let mut graph = graph::Graph {
        atoms: vec![focus],
        bonds: Vec::new(),
    };
    for bond in document
        .bonds
        .iter()
        .filter(|b| b.a == atom.id || b.b == atom.id)
    {
        let other = graph.atoms.len();
        graph.atoms.push(graph::Atom {
            no_implicit: true,
            ..Default::default()
        });
        let (a, b) = if bond.a == atom.id {
            (0, other)
        } else {
            (other, 0)
        };
        graph.bonds.push(graph::Bond {
            a,
            b,
            order: bond.order,
            aromatic: bond.order == 4,
        });
    }
    graph.assign_radicals().ok()?.first().copied()
}

/// Why [`reconcile`] rolled an edit back.
///
/// The app shows a `Reactions` message as is and prefixes an `Invalid` message
/// with "Edit cancelled: ".
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rejection {
    /// The edit joins separate reaction participants.
    Reactions(String),
    /// The reconciled document fails [`Document::validate`].
    Invalid(String),
}

impl Rejection {
    /// The unprefixed message.
    pub fn message(&self) -> &str {
        match self {
            Self::Reactions(message) | Self::Invalid(message) => message,
        }
    }
}

/// An accepted, reconciled edit that still has to be committed.
///
/// Observers that mirror [`History`] must run between [`reconcile`] and
/// [`Reconciled::commit`]: they see [`Reconciled::before`] and the reconciled
/// document, whose computed labels are not cleared yet.
#[must_use]
pub struct Reconciled {
    before: Document,
}

/// What committing an accepted edit will record and clear.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Outcome {
    /// History will record the edit; `false` when the document is unchanged.
    pub recorded: bool,
    /// [`chemistry_changed`] holds, so computed labels will be cleared.
    pub chemistry_changed: bool,
}

/// What [`Reconciled::commit`] changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Committed {
    /// History recorded the edit; `false` when the document is unchanged.
    pub recorded: bool,
    /// [`chemistry_changed`] held, so computed labels were cleared.
    pub chemistry_changed: bool,
    /// The drawing style differs from the pre-edit snapshot.
    pub drawing_style_changed: bool,
}

/// Refresh edited hydrogen labels before reconciling, so arrows, captions and
/// layouts see the label ink that the edit will draw.
pub fn prepare_edit(
    doc: &mut Document,
    before: Document,
    reconcile: impl FnOnce(&mut Document, Document) -> Result<Reconciled, Rejection>,
) -> Result<Reconciled, Rejection> {
    crate::atom_labels::refresh::refresh_edited(&before, doc);
    reconcile(doc, before)
}

/// Prepare a candidate replacement as an edit. The change flag is measured
/// before the final caption pass, as it is for desktop document replacements.
pub fn reconcile_replacement(
    candidate: &mut Document,
    before: &Document,
) -> Result<Option<(Reconciled, bool)>, Rejection> {
    if candidate == before {
        return Ok(None);
    }
    let edit = prepare_edit(candidate, before.clone(), reconcile)?;
    let changed = candidate != edit.before();
    // Reference edits historically ran the caption pass twice. The second pass
    // detaches a caption moved by the first while its molecule stayed put.
    crate::molecule_names::reconcile(candidate, edit.before());
    Ok(Some((edit, changed)))
}

/// Reconciles `doc` after an edit from `before`, or rolls it back to `before`.
///
/// The stages run in a fixed order:
/// 1. Radicals on edited atoms with fixed hydrogens are recounted
///    ([`recount_radicals`]), and explicit Fischer crosses are read from their
///    page geometry.
/// 2. Centroids follow their members, and stale ring fills and depth scopes are
///    pruned.
/// 3. Abbreviations the edit broke are dropped before validation, which would
///    reject them.
/// 4. Each molecule keeps one purpose. Reaction participants grow with their
///    molecules, and non-Chemistry objects leave their reactions. A join of
///    separate participants is rejected here, before validation.
/// 5. Only a changed document is validated. Molecule groups are reconciled after
///    validation, because their final prune would repair a stale member that
///    validation rejects.
/// 6. Equipment seats are checked last, after layouts have moved their items;
///    a seat that no longer fits is released.
pub fn reconcile(doc: &mut Document, before: Document) -> Result<Reconciled, Rejection> {
    reconcile_inner(doc, before, None)
}

/// Settle the drawing before placing its reaction models, so resizing a
/// frame does not reflow a layout group or create another history entry.
pub fn reconcile_with_reaction_row(
    doc: &mut Document,
    before: Document,
    arrow: u64,
) -> Result<Reconciled, Rejection> {
    let reconciled = reconcile(doc, before)?;
    crate::models3d::place_reaction_row(doc, arrow, None);
    if let Err(error) = crate::models3d::validate(doc) {
        *doc = reconciled.before;
        return Err(Rejection::Invalid(error));
    }
    Ok(reconciled)
}

/// Reconcile an explicit resize whose chosen unit must stay fixed while
/// layout groups reflow around it. Numeric parameter edits use `reconcile`.
pub fn reconcile_with_layout_anchor(
    doc: &mut Document,
    before: Document,
    anchor: u64,
) -> Result<Reconciled, Rejection> {
    reconcile_inner(doc, before, Some(anchor))
}

fn reconcile_inner(
    doc: &mut Document,
    before: Document,
    anchor: Option<u64>,
) -> Result<Reconciled, Rejection> {
    recount_radicals(&before, doc);
    crate::fischer::reconcile(doc, &before);
    crate::projection::sync_centroids(doc);
    // Batch restyles and Reverse Bonds mutate the bond directly. Only check
    // unchanged sites here. Layout and tilt manage their own projections.
    for atom in &before.atoms {
        let Some(stereo) = &atom.stereo else { continue };
        if stereo.coordination().is_some()
            && doc
                .atom(atom.id)
                .is_some_and(|a| a.position == atom.position && a.stereo == atom.stereo)
            && stereo.neighbors.iter().any(|&id| {
                before
                    .bond_between(atom.id, id)
                    .zip(doc.bond_between(atom.id, id))
                    .is_some_and(|((_, a), (_, b))| {
                        a.a != b.a || a.projection != b.projection || a.display != b.display
                    })
            })
            && stereo.neighbors.iter().all(|&id| {
                before
                    .atom(id)
                    .zip(doc.atom(id))
                    .is_some_and(|(a, b)| a.position == b.position)
            })
        {
            doc.check_coordination_style(atom.id);
        }
    }
    crate::ring_fills::prune(doc);
    crate::depth_appearance::prune(doc);
    doc.reconcile_abbreviations(&before);
    crate::purpose::reconcile(doc, &before);
    if let Err(error) = crate::reactions::reconcile(doc) {
        *doc = before;
        return Err(Rejection::Reactions(error));
    }
    crate::reaction_mapping::reconcile_label_changes(&before, doc);
    crate::reaction_colors::reconcile(doc, &before);
    crate::arrow_anchors::reconcile(doc);
    crate::molecule_names::reconcile(doc, &before);
    crate::linked_properties::reconcile(doc, &before);
    crate::compound_numbers::reconcile(doc, &before);
    crate::arrow_labels::reconcile(doc, &before);
    crate::shape_text::reconcile_changes(doc, &before);
    crate::models3d::reconcile(doc, &before);
    crate::science::prune(doc);
    crate::cycles::reconcile(doc);
    doc.piece_definitions = crate::equipment::placed::used(doc);
    // Leaders settle last: captions and labels they point at may have moved.
    crate::leaders::reconcile(doc);
    if *doc != before {
        if let Err(error) = doc.validate() {
            *doc = before;
            return Err(Rejection::Invalid(error));
        }
        doc.reconcile_molecule_groups();
        match anchor {
            Some(id) => crate::layouts::reconcile_anchored(doc, &before, id),
            None => crate::layouts::reconcile(doc, &before),
        }
        // Layouts can move shapes; their text follows.
        crate::shape_text::reconcile_changes(doc, &before);
        // Last, after layouts have moved things: seats that no longer fit go.
        crate::equipment::solve::check(doc, Some(&before));
    }
    Ok(Reconciled { before })
}

/// Consumed, immutable model proof. This is not constructible from a Document.
pub struct PreparedInsertion {
    document: Document,
    prepared: crate::generic::PreparedExpansion,
}
impl PreparedInsertion {
    pub fn count(&self) -> usize {
        self.prepared.count()
    }
    pub fn bounds(&self) -> (crate::document::Point, crate::document::Point) {
        self.prepared.bounds()
    }
}
/// Consume the one-shot transport before a host creates its output tab.
pub fn take_expansion(
    prepared: crate::generic::PreparedExpansion,
) -> Result<PreparedInsertion, Rejection> {
    prepared
        .take()
        .map(|document| PreparedInsertion { document, prepared })
        .map_err(Rejection::Invalid)
}
/// Install the exact measured native result into a fresh empty drawing. Ordinary
/// edits still call reconcile. This opaque proof already paid validation and
/// preservation work; it must not call identities or endpoint/name repair again.
pub fn install_expansion(
    doc: &mut Document,
    before: Document,
    prepared: PreparedInsertion,
) -> Result<Reconciled, Rejection> {
    if *doc != before || before.has_content() {
        return Err(Rejection::Invalid(
            "Prepared expansion requires a fresh empty drawing".into(),
        ));
    }
    *doc = prepared.document;
    Ok(Reconciled { before })
}

/// Replace the drawing with a stored one, such as a saved version, exactly as
/// stored. [`reconcile`] repairs an edit by comparing it with the drawing
/// before it; against the drawing being replaced it would move or unlink
/// captions the stored drawing had placed. A stored drawing was validated when
/// it was read.
pub fn replace(doc: &mut Document, stored: Document) -> Reconciled {
    Reconciled {
        before: std::mem::replace(doc, stored),
    }
}

impl Reconciled {
    /// The pre-edit snapshot, for observers that mirror [`History`].
    pub fn before(&self) -> &Document {
        &self.before
    }

    /// Predicts [`Self::commit`] without changing the document or history.
    ///
    /// A chemistry change still differs from `before` after computed labels
    /// are cleared. Continuing frames change which snapshot history keeps,
    /// but not whether it records the edit.
    pub fn outcome(&self, doc: &Document) -> Outcome {
        let chemistry_changed = chemistry_changed(&self.before, doc);
        Outcome {
            recorded: chemistry_changed || self.before != *doc,
            chemistry_changed,
        }
    }

    /// Clears computed labels after a chemistry change and records the edit.
    ///
    /// History records nothing when the document equals the snapshot. Otherwise
    /// a `continuing` frame keeps the newest undo snapshot, which is the start of
    /// the gesture, and pushes `before` only when the undo stack is empty; any
    /// recorded frame clears redo.
    pub fn commit(self, doc: &mut Document, history: &mut History, continuing: bool) -> Committed {
        let drawing_style_changed = self.before.drawing_style != doc.drawing_style;
        let outcome = self.outcome(doc);
        if outcome.chemistry_changed {
            crate::atom_labels::clear_computed(doc);
        }
        let recorded = history.commit_continuing(self.before, doc, continuing);
        debug_assert_eq!(recorded, outcome.recorded, "outcome must predict History");
        Committed {
            recorded,
            chemistry_changed: outcome.chemistry_changed,
            drawing_style_changed,
        }
    }
}

/// [`reconcile`], then [`Reconciled::commit`], for hosts without observers.
pub fn apply(
    doc: &mut Document,
    history: &mut History,
    before: Document,
    continuing: bool,
) -> Result<Committed, Rejection> {
    Ok(reconcile(doc, before)?.commit(doc, history, continuing))
}

#[cfg(test)]
mod tests;
