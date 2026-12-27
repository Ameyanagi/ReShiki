//! Move existing fragments through the same geometry used by template attachment.
//! Preparation and previews never mutate the source document.
use crate::{
    document::{Document, Point},
    editing,
    models3d::surface::keep_signed,
    templates::{self, Anchor, Connection},
};
use std::collections::{HashMap, HashSet};

mod atom_merge;
pub use atom_merge::{merge_atom_pair, merge_atom_pair_at, merge_atoms, merge_atoms_at};
mod coordination;
pub use coordination::{
    Coordination, CoordinationPlan, ManyError, ManyOutcome, Skip, coordinate_atoms,
    coordinate_many, coordination_donor, coordination_metal, coordination_metal_element,
    coordination_plan, show_new_contacts_as_arrows,
};
mod plan;
pub use plan::{JoinPlan, join_plan};

/// Why joins refuse a molecule shown only as a 3D model: joining would move
/// or bond its hidden 2D drawing.
pub const SHOWN_IN_3D: &str = "Switch to 2D to join a molecule shown in 3D";

/// Refuse a join that reaches an atom shown only as a 3D model.
pub fn shown_in_3d(doc: &Document, ids: &[u64]) -> Result<(), String> {
    if ids.iter().any(|id| crate::models3d::hides(doc, *id)) {
        return Err(SHOWN_IN_3D.into());
    }
    Ok(())
}

/// The result of placing a prepared fragment or adding an in-place contact.
#[derive(Debug, Clone, PartialEq)]
pub enum Placed {
    /// A moved fragment was joined to its destination.
    Joined(Document),
    /// An in-place contact was added or was already present.
    Coordinated(Coordination),
}

impl Placed {
    /// Return the drawing to install, preserving duplicate-contact copy behavior.
    pub fn into_document(self, original: &Document) -> Document {
        match self {
            Self::Joined(document) => document,
            Self::Coordinated(outcome) => outcome.into_document(original),
        }
    }
}

enum Destination {
    Coordinate {
        donor: u64,
        metal: u64,
    },
    Attach {
        source_ids: Vec<u64>,
        target_ids: Vec<u64>,
    },
}

/// Source IDs that Move & attach will actually carry, before pruning data.
/// See also [`crate::editing::reference::scope`], whose expansion order differs.
fn moving_ids(doc: &Document, selected: &[u64]) -> Vec<u64> {
    // Moving a selected part of a molecule must never cut its external bonds.
    let mut moving: HashSet<_> = doc.expand_integral_groups(selected).into_iter().collect();
    loop {
        let previous = moving.len();
        moving.extend(crate::attachments::selection(
            doc,
            &moving.iter().copied().collect::<Vec<_>>(),
        ));
        for bond in &doc.bonds {
            if moving.contains(&bond.a) || moving.contains(&bond.b) {
                moving.insert(bond.a);
                moving.insert(bond.b);
            }
        }
        moving
            .extend(doc.expand_abbreviation_selection(&moving.iter().copied().collect::<Vec<_>>()));
        if previous == moving.len() {
            break;
        }
    }
    // An arrow takes its condition text with it, as Copy and Delete do.
    crate::arrow_labels::include_labels(doc, &mut moving);
    crate::shape_text::include_texts(doc, &mut moving);
    doc.all_ids()
        .into_iter()
        .filter(|id| moving.contains(id))
        .collect()
}

/// Read-only admission for routes that prepare a fragment. Direct atom merge
/// and in-place coordination deliberately do not expand integral groups.
pub fn source_intersects_generic(doc: &Document, selected: &[u64]) -> bool {
    let moving = moving_ids(doc, selected);
    crate::generic::touches(doc, &moving)
}

/// True when `target` belongs to the fragment that Move & attach would lift for `source`.
pub(super) fn same_fragment(doc: &Document, source: u64, target: u64) -> bool {
    moving_ids(doc, &[source]).contains(&target)
}

#[derive(Debug, Clone)]
pub struct Prepared {
    pub original: Document,
    pub fragment: Document,
    pub base: Document,
    pub moving: Vec<u64>,
    /// Show an added donor–metal contact as an arrow, not a plain line.
    pub dative_arrows: bool,
}
impl Prepared {
    pub fn new(doc: &Document, selected: &[u64]) -> Result<Self, String> {
        Self::with_mode(doc, selected, Connection::Connect)
    }

    pub fn with_mode(doc: &Document, selected: &[u64], mode: Connection) -> Result<Self, String> {
        doc.validate()?;
        let all: HashSet<_> = doc.object_ids().collect();
        if selected.is_empty() || selected.iter().any(|id| !all.contains(id)) {
            return Err("Select the fragment you want to move and attach.".into());
        }
        let moving = moving_ids(doc, selected);
        // Selection and deletion must not prune unresolved definitions in the moving fragment.
        if crate::generic::touches(doc, &moving) {
            return Err(crate::generic::JOIN_NOTICE.into());
        }
        shown_in_3d(doc, &moving)?;
        let stationary: Vec<_> = doc
            .graphics
            .iter()
            .filter_map(|g| g.mo.as_deref().filter(|_| !moving.contains(&g.id)))
            .collect();
        let fragment = editing::selection_with_diagrams(doc, &moving, &stationary);
        if fragment.atoms.is_empty() {
            return Err("Select a molecule or atom to move and attach.".into());
        }
        let mut base = doc.clone();
        if mode != Connection::Coordinate {
            base.delete(&moving);
        }
        if base.atoms.is_empty() {
            return Err("Leave a separate molecule or atom available as the destination.".into());
        }
        Ok(Self {
            original: doc.clone(),
            fragment,
            base,
            moving,
            dative_arrows: false,
        })
    }

    pub fn default_anchor(&self, mode: Connection) -> Anchor {
        if mode == Connection::FuseBond {
            self.fragment
                .bonds
                .iter()
                .find(|b| self.fragment.bond_visible(b.a, b.b))
                .map(|b| Anchor::Bond(b.a, b.b))
                .unwrap_or(Anchor::Auto)
        } else {
            self.fragment
                .atoms
                .iter()
                .find(|a| {
                    self.fragment.atom_visible(a.id)
                        && (mode != Connection::Coordinate || coordination_donor(a))
                })
                .map(|a| Anchor::Atom(a.id))
                .unwrap_or(Anchor::Auto)
        }
    }

    fn resolve_destination(
        &self,
        point: Point,
        radius: f32,
        anchor: Anchor,
        mode: Connection,
    ) -> Result<Destination, String> {
        let source_ids = match anchor {
            Anchor::Atom(id) if anchor.valid(&self.fragment) => vec![id],
            Anchor::Bond(a, b) if anchor.valid(&self.fragment) => vec![a, b],
            _ => {
                return Err("Choose an exact source atom or bond in the fragment preview.".into());
            }
        };
        if !point.x.is_finite() || !point.y.is_finite() || !radius.is_finite() || radius <= 0. {
            return Err("Invalid connection target geometry.".into());
        }
        // Prepared is public. Recheck the unpruned original dependencies and
        // the current fragment before either the pose or the Coordinate route.
        // The fragment keeps its direct check; generic::touches would add a component scan.
        if crate::generic::touches(&self.original, &self.moving)
            || crate::generic::intersects(&self.fragment, &self.fragment.all_ids())
        {
            return Err(crate::generic::JOIN_NOTICE.into());
        }
        if mode == Connection::Coordinate {
            let Anchor::Atom(donor) = anchor else {
                return Err("Choose a donor atom in the preview.".into());
            };
            let metal = self
                .original
                .nearest(point, radius)
                .ok_or("Point to a metal atom in the drawing.")?;
            if crate::generic::touches(&self.original, &[donor, metal]) {
                return Err(crate::generic::JOIN_NOTICE.into());
            }
            return Ok(Destination::Coordinate { donor, metal });
        }
        let (target, bond) =
            templates::attachment_target(&self.base, &self.fragment, point, radius);
        let bond = bond.and_then(|index| self.base.bonds.get(index));
        match mode {
            Connection::Connect | Connection::ShareAtom
                if target.is_none() || !matches!(anchor, Anchor::Atom(_)) =>
            {
                return Err("Choose a source atom, then point to a destination atom.".into());
            }
            Connection::FuseBond if bond.is_none() || !matches!(anchor, Anchor::Bond(..)) => {
                return Err("Choose a source bond, then point to a destination bond.".into());
            }
            Connection::Auto => return Err("Choose how to attach the fragment.".into()),
            _ => {}
        }
        let target_ids: Vec<_> = target
            .into_iter()
            .chain(bond.into_iter().flat_map(|b| [b.a, b.b]))
            .collect();
        if crate::generic::touches(&self.base, &target_ids) {
            return Err(crate::generic::JOIN_NOTICE.into());
        }
        Ok(Destination::Attach {
            source_ids,
            target_ids,
        })
    }

    /// Generic-only preflight using the same destination admission as `place`,
    /// without posing a copy. Invalid anchors and geometry retain priority over
    /// generic definitions; ordinary destination errors do not trigger rejection.
    pub fn generic_rejection(
        &self,
        point: Point,
        radius: f32,
        anchor: Anchor,
        mode: Connection,
    ) -> bool {
        matches!(
            self.resolve_destination(point, radius, anchor, mode),
            Err(error) if error == crate::generic::JOIN_NOTICE
        )
    }

    pub fn place(
        &self,
        point: Point,
        direction: Option<Point>,
        radius: f32,
        anchor: Anchor,
        mode: Connection,
    ) -> Result<(Document, Vec<u64>), String> {
        self.place_outcome(point, direction, radius, anchor, mode)
            .map(|(placed, ids)| (placed.into_document(&self.original), ids))
    }

    /// Place with an explicit outcome for an added or already-present contact.
    pub fn place_outcome(
        &self,
        point: Point,
        direction: Option<Point>,
        radius: f32,
        anchor: Anchor,
        mode: Connection,
    ) -> Result<(Placed, Vec<u64>), String> {
        let (source_ids, target_ids) =
            match self.resolve_destination(point, radius, anchor, mode)? {
                Destination::Coordinate { donor, metal } => {
                    crate::graphics::table::require_same_cell(&self.original, &[donor, metal])?;
                    let mut outcome = coordinate_atoms(&self.original, donor, metal)?;
                    if self.dative_arrows
                        && let Coordination::Added(doc) = &mut outcome
                    {
                        show_new_contacts_as_arrows(&self.original, doc);
                    }
                    return Ok((Placed::Coordinated(outcome), vec![donor, metal]));
                }
                Destination::Attach {
                    source_ids,
                    target_ids,
                } => (source_ids, target_ids),
            };
        let join_ids: Vec<_> = source_ids.iter().chain(&target_ids).copied().collect();
        crate::graphics::table::require_same_cell(&self.original, &join_ids)?;
        if source_ids
            .iter()
            .any(|id| self.fragment.abbreviation(*id).is_some())
            || target_ids
                .iter()
                .any(|id| self.base.abbreviation(*id).is_some())
        {
            return Err(
                "Expand the abbreviation before using its atoms as attachment points.".into(),
            );
        }
        let (mut placed, ids) = templates::place_with_mode(
            &self.base,
            &self.fragment,
            point,
            direction,
            radius,
            anchor,
            mode,
        )?;
        let originals = self.fragment.all_ids();
        if originals.len() != ids.len() {
            return Err("The fragment could not be joined.".into());
        }
        let host: HashSet<_> = self.base.object_ids().collect();
        let restore: HashMap<_, _> = ids
            .iter()
            .copied()
            .zip(originals.iter().copied())
            .filter(|(new, _)| !host.contains(new))
            .collect();
        let merged: HashMap<_, _> = originals
            .into_iter()
            .zip(ids.iter().copied())
            .filter(|(_, new)| host.contains(new))
            .collect();
        let original_id = |id: u64| restore.get(&id).copied().unwrap_or(id);
        for a in &mut placed.atoms {
            if let Some(&id) = restore.get(&a.id) {
                // Template insertion gives copies fresh groups; these atoms were
                // moved within this drawing and keep their original membership.
                a.stereo_group = self.fragment.atom(id).and_then(|atom| atom.stereo_group);
            }
        }
        // A shared atom was removed and leaves its model, as on any other edit;
        // a model left without atoms goes. Then only a moved model has every
        // remaining ID in `restore`.
        crate::models3d::prune(&mut placed);
        // Restore IDs of moved objects simultaneously. Only shared atoms disappear;
        // destination IDs, labels, remote stereo and unrelated objects retain identity.
        let restored: HashMap<_, _> = placed
            .all_ids()
            .into_iter()
            .chain(placed.groups.iter().map(|g| g.id))
            .map(|id| (id, original_id(id)))
            .collect();
        keep_signed(&mut placed, |placed| {
            let mut models = std::mem::take(&mut placed.models);
            for model in &mut models {
                let mut moved = model.clone();
                if moved.remap(&restore).is_some() {
                    *model = moved;
                }
            }
            let result = editing::remap_ids(placed, &restored);
            placed.models = models;
            result
        })
        .ok_or("The fragment could not be joined.")?;
        let joined_mapping: HashMap<_, _> = self
            .original
            .atoms
            .iter()
            .map(|atom| (atom.id, merged.get(&atom.id).copied().unwrap_or(atom.id)))
            .collect();
        // Preparation deletes moving atoms only from a detached preview base.
        // An unselected arrow still belongs to the original document and must
        // follow the moved/shared target rather than lose its attachment.
        for arrow in &mut placed.arrows {
            if !self.moving.contains(&arrow.id)
                && let Some(original) = self.original.arrows.iter().find(|a| a.id == arrow.id)
            {
                arrow.start_anchor = original.start_anchor.clone();
                arrow.end_anchor = original.end_anchor.clone();
            }
        }
        // So does an unselected callout leader.
        for graphic in &mut placed.graphics {
            if !self.moving.contains(&graphic.id)
                && let Some(original) = self.original.graphics.iter().find(|g| g.id == graphic.id)
            {
                graphic.leader = original.leader.clone();
            }
            // A cycle keeps every part, moved or not; the join remaps its atoms.
            if let Some(original) = self.original.graphics.iter().find(|g| g.id == graphic.id) {
                graphic.cycle = original.cycle.clone();
                // A diagram's molecule may be on the other side of the move.
                if let Some((mo, old)) = graphic.mo.as_deref_mut().zip(original.mo.as_deref()) {
                    mo.molecule = old.molecule.and_then(|id| joined_mapping.get(&id).copied());
                    mo.linked = mo.molecule.is_some() && old.linked;
                }
                if let Some((profile, old)) = graphic
                    .energy_profile
                    .as_deref_mut()
                    .zip(original.energy_profile.as_deref())
                {
                    // Arrow identity is unchanged by atom attachment. The
                    // detached preparation may have temporarily lost the link.
                    for (step, original) in profile.steps.iter_mut().zip(&old.steps) {
                        step.source = original.source;
                        step.source_key.clone_from(&original.source_key);
                    }
                    profile.source = old.source;
                    profile.linked = old.linked;
                }
            }
        }
        // Shared attachment sites cannot carry positioned marks. Other moved
        // marks retain their original host identity after temporary-ID restore.
        crate::arrow_anchors::remap_for_join(&mut placed, &self.original.atoms, &joined_mapping);
        // Restore logical groups, including groups that span the moved and fixed
        // fragments. Group reconciliation unites newly connected molecules.
        placed.groups = self.original.groups.clone();
        for group in &mut placed.groups {
            for id in &mut group.members {
                *id = merged.get(id).copied().unwrap_or(*id);
            }
            group.members.sort_unstable();
            group.members.dedup();
        }
        placed.reconcile_molecule_groups();
        // Selection can omit the reaction arrow, but its participant roles still
        // belong to the moved atoms. Restore them before checking the join.
        placed.reactions = self.original.reactions.clone();
        for reaction in &mut placed.reactions {
            for role in crate::reactions::Role::ALL {
                for participant in reaction.participants_mut(role) {
                    for id in &mut participant.atoms {
                        *id = merged.get(id).copied().unwrap_or(*id);
                    }
                }
            }
        }
        crate::reactions::reconcile(&mut placed)?;
        crate::arrow_anchors::reconcile(&mut placed);
        placed.validate()?;
        Ok((
            Placed::Joined(placed),
            ids.into_iter().map(original_id).collect(),
        ))
    }
}

#[cfg(test)]
mod companion_tests;
#[cfg(test)]
mod endpoint_tests;
#[cfg(test)]
mod generic_tests;
#[cfg(test)]
mod metal_share_tests;
