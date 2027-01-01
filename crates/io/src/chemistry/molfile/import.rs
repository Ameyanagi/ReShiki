//! Drawing import policy, separate from the lossless MOL parser snapshot.
use super::{Imported, ReadError, Superatom};
use crate::{
    chemistry::{
        document::{self, Molecule, WORLD_PER_DEPICT_UNIT},
        hydrogens, sanitize,
        stereo::{cip::label, perception, wedging::Conformer},
    },
    document::Document,
    engine::native_import::Error,
};
use std::collections::{BTreeMap, HashMap, HashSet};

impl Imported {
    /// Build the display drawing and retain the imported molecular state unless
    /// restoring Haworth conventions requires preparing the finished drawing.
    pub(crate) fn display_document(self) -> Result<(Document, Molecule, Vec<String>), Error> {
        let imported = self.for_display()?;
        let drawing = imported.drawing()?;
        let labels = drawing.labels()?;
        let cip_warning = labels.warning;
        let mut document =
            drawing.finish_with(labels, |document| imported.restore_xyz(document))?;
        let restored = imported.restore_haworth(&mut document);
        let mut notices: Vec<_> =
            crate::chemistry::drop_added_axis_wedges(&mut document, &imported.molecule)
                .into_iter()
                .collect();
        if imported
            .molecule
            .state
            .metadata
            .groups
            .iter()
            .any(|group| !group.bonds.is_empty())
        {
            notices.push(crate::chemistry::STEREO_GROUP_BONDS_NOTICE.into());
        }
        if let Some(notice) = imported.restore_superatoms(&mut document) {
            notices.push(notice);
        }
        notices.extend(imported.annotations.notices.iter().cloned());
        if let Some(warning) = cip_warning
            && !notices.iter().any(|s| s == warning)
        {
            notices.push(warning.to_owned());
        }
        let molecule = if restored {
            document::prepare(&document)?
        } else {
            imported.molecule
        };
        Ok((document, molecule, notices))
    }

    fn restore_superatoms(&self, document: &mut Document) -> Option<String> {
        let mut count = 0;
        let mut labels = Vec::new();
        let mut reason = String::new();
        // A group without drawn atoms has nothing to collapse or keep expanded.
        for group in self
            .annotations
            .superatoms
            .iter()
            .filter(|g| !g.expanded && !g.members.is_empty())
        {
            let version = document.version;
            if let Err(error) = group.collapse(document) {
                // Contraction may have raised the version before the SAPs failed.
                document.version = version;
                count += 1;
                if count == 1 {
                    reason = error;
                }
                if labels.len() < 3 {
                    let label: String = group
                        .label
                        .chars()
                        .filter(|c| !c.is_control())
                        .take(32)
                        .collect();
                    labels.push(if label.trim().is_empty() {
                        "unlabeled".into()
                    } else {
                        label
                    });
                }
            }
        }
        (count != 0).then(|| {
            format!(
                "Kept {count} superatom group{} expanded: {}{} ({reason})",
                if count == 1 { "" } else { "s" },
                labels.join(", "),
                if count > labels.len() { ", …" } else { "" },
            )
        })
    }

    /// Fold ordinary terminal H only after file stereo has been assigned.
    /// The shared graph operation adjusts winding and double-bond controls;
    /// kept indices remap coordinates, stable IDs and file annotations together.
    /// Callers can retain the raw parser snapshot before moving it here.
    pub(crate) fn for_display(mut self) -> Result<Self, ReadError> {
        let Some(protected) = self.foldable_hydrogens()? else {
            return Ok(self);
        };
        let Some((removed, folded)) = self.fold(&protected)? else {
            return Ok(self);
        };
        if !verify_folding(&self.molecule.state, &folded, &removed)? {
            // Without verified descriptors retain the source's explicit H and parity.
            self.annotations.notices.push("Explicit hydrogens were retained because CIP ranking reached its calculation limit.".into());
            return Ok(self);
        }
        self.remap(folded, &removed)
    }

    fn foldable_hydrogens(&self) -> Result<Option<Vec<bool>>, ReadError> {
        document::validate_molecule(&self.molecule)
            .map_err(|error| ReadError::Chemistry(error.to_string()))?;
        let state = &self.molecule.state;
        let n = state.graph.atoms.len();
        if self.annotations.dummy_labels.len() != n
            || self.annotations.attachment_points.len() != n
            || self.annotations.singlets.len() != n
        {
            return Err(invalid("MOL display annotation dimensions changed"));
        }
        let mut adjacent = vec![Vec::new(); n];
        for (index, bond) in state.graph.bonds.iter().enumerate() {
            for (atom, other) in [(bond.a, bond.b), (bond.b, bond.a)] {
                adjacent
                    .get_mut(atom)
                    .ok_or_else(|| invalid("Missing MOL hydrogen neighbor"))?
                    .push((other, index));
            }
        }
        let ids: HashMap<_, _> = self
            .molecule
            .ids
            .iter()
            .enumerate()
            .map(|(index, &id)| (id, index))
            .collect();
        let mut protected = vec![false; n];
        for id in self.annotations.link_ends.iter().chain(
            self.annotations
                .attachments
                .iter()
                .flat_map(|a| std::iter::once(&a.id).chain(&a.members)),
        ) {
            let index = ids
                .get(id)
                .copied()
                .ok_or_else(|| invalid("Missing MOL attachment identity"))?;
            *protected
                .get_mut(index)
                .ok_or_else(|| invalid("Missing MOL attachment atom"))? = true;
        }
        let mut counts = vec![0usize; n];
        let mut eligible = false;
        for (index, atom) in state.graph.atoms.iter().enumerate() {
            let metadata = at(&state.metadata.atoms, index)?;
            let property = at(&state.properties.atoms, index)?;
            let edges = at(&adjacent, index)?;
            let ordinary = atom.atomic_number == 1
                && atom.isotope == 0
                && atom.charge == 0
                && atom.radical_electrons == 0
                && !metadata.map_present
                && !property.unknown
                && at(&self.annotations.attachment_points, index)?.is_none()
                && at(&self.annotations.dummy_labels, index)?.is_none()
                && !*at(&protected, index)?;
            let removable = if ordinary && let [(parent, bond)] = edges.as_slice() {
                let parent_atom = at(&state.graph.atoms, *parent)?;
                let bond_meta = at(&state.metadata.bonds, *bond)?;
                // A metal hydride or coordinate contact is not an ordinary
                // implicit-H substituent, even when it is terminal and neutral.
                ordinary_hydride_parent(parent_atom.atomic_number)
                    && !matches!(at(&state.metadata.atoms, *parent)?.chiral_tag, 6..=8)
                    && at(&state.graph.bonds, *bond)?.order == 1
                    && !bond_meta.unknown_stereo
                    && bond_meta.stereo == 0
            } else {
                false
            };
            if removable {
                let &(parent, _) = edges
                    .first()
                    .ok_or_else(|| invalid("Missing removable MOL hydrogen bond"))?;
                let count = counts
                    .get_mut(parent)
                    .ok_or_else(|| invalid("Missing MOL hydrogen parent"))?;
                *count = count
                    .checked_add(1)
                    .ok_or_else(|| invalid("MOL hydrogen count overflow"))?;
                if *count + usize::from(at(&state.graph.atoms, parent)?.explicit_hydrogens)
                    > usize::from(u8::MAX)
                {
                    return Err(invalid("MOL hydrogen count exceeds its storage limit"));
                }
                eligible = true;
            } else if atom.atomic_number == 1 {
                *protected
                    .get_mut(index)
                    .ok_or_else(|| invalid("Missing protected MOL hydrogen"))? = true;
            }
        }
        Ok(eligible.then_some(protected))
    }

    fn fold(
        &self,
        protected: &[bool],
    ) -> Result<Option<(hydrogens::Removal, perception::State)>, ReadError> {
        let state = &self.molecule.state;
        let n = state.graph.atoms.len();
        let removed = hydrogens::remove(&hydrogens::Input {
            graph: state.graph.clone(),
            metadata: state.metadata.clone(),
            directions: state.directions.clone(),
            unknown_atoms: state.properties.atoms.iter().map(|p| p.unknown).collect(),
            annotations: hydrogens::Annotations {
                protected_atoms: protected
                    .iter()
                    .enumerate()
                    .filter_map(|(index, &yes)| yes.then_some(index))
                    .collect(),
                substance_groups: Vec::new(),
            },
        })
        .map_err(|error| ReadError::Chemistry(error.to_string()))?;
        if removed.kept_atoms.len() == n {
            return Ok(None);
        }
        let sanitized = sanitize::sanitize(&removed.graph, &removed.metadata, &removed.directions)?;
        let mut properties = perception::Properties::unspecified(&sanitized.graph);
        for (property, &unknown) in properties.atoms.iter_mut().zip(&removed.unknown_atoms) {
            property.unknown = unknown;
        }
        let conformer = state
            .conformer
            .as_ref()
            .map(|conformer| {
                Ok::<_, ReadError>(Conformer {
                    positions: select(&conformer.positions, &removed.kept_atoms)?,
                    is_3d: conformer.is_3d,
                })
            })
            .transpose()?;
        let folded = perception::perceive(
            &perception::State {
                graph: sanitized.graph,
                metadata: sanitized.metadata,
                directions: sanitized.directions,
                conformer,
                valences: sanitized.valences,
                conjugated: sanitized.conjugated,
                hybridizations: sanitized.hybridizations,
                rings: perception::RingCache {
                    kind: perception::RingKind::Symmetric,
                    atoms: sanitized.rings,
                },
                properties,
            },
            perception::Options {
                clean: true,
                force: true,
                flag_possible: true,
            },
        )
        .map_err(ReadError::Chemistry)?;
        Ok(Some((removed, folded)))
    }

    fn remap(
        mut self,
        folded: perception::State,
        removed: &hydrogens::Removal,
    ) -> Result<Self, ReadError> {
        self.molecule.state = folded;
        self.molecule.ids = select(&self.molecule.ids, &removed.kept_atoms)?;
        self.molecule.positions = select(&self.molecule.positions, &removed.kept_atoms)?;
        let kept: HashSet<_> = self.molecule.ids.iter().copied().collect();
        for group in &mut self.annotations.superatoms {
            // Keep SAP identities so a folded attachment leaves the group expanded.
            group.members.retain(|id| kept.contains(id));
        }
        self.annotations.attachment_points =
            select(&self.annotations.attachment_points, &removed.kept_atoms)?;
        self.annotations.dummy_labels =
            select(&self.annotations.dummy_labels, &removed.kept_atoms)?;
        self.annotations.singlets = select(&self.annotations.singlets, &removed.kept_atoms)?;
        if !self.annotations.chemdraw_directions.is_empty() {
            self.annotations.chemdraw_directions =
                select(&self.annotations.chemdraw_directions, &removed.kept_bonds)?;
        }
        document::validate_molecule(&self.molecule)
            .map_err(|error| ReadError::Chemistry(error.to_string()))?;
        Ok(self)
    }

    /// X/Y already use this single source-to-canvas factor. Retain Z with the
    /// same factor; do not fit, minimize, flatten or generate coordinates.
    pub fn restore_xyz(
        &self,
        document: &mut crate::document::Document,
    ) -> Result<(), document::Error> {
        if !self.annotations.is_3d
            && !self
                .molecule
                .positions
                .iter()
                .any(|position| position.z != 0.)
        {
            return Ok(());
        }
        if document.atoms.len() != self.molecule.ids.len() {
            return Err(document::Error::Drawing(
                "MOL XYZ dimensions changed".into(),
            ));
        }
        for ((atom, &id), position) in document
            .atoms
            .iter_mut()
            .zip(&self.molecule.ids)
            .zip(&self.molecule.positions)
        {
            if atom.id != id {
                return Err(document::Error::Drawing(
                    "MOL XYZ identities changed".into(),
                ));
            }
            atom.depth = (position.z * WORLD_PER_DEPICT_UNIT) as f32;
        }
        // The molecular tags/controls were captured from the original XYZ.
        // A rotated or edge-on projection must not infer different chemistry.
        let mut unknown_doubles = std::collections::HashSet::new();
        let mut unknown_singles = std::collections::HashSet::new();
        for (bond, metadata) in self
            .molecule
            .state
            .graph
            .bonds
            .iter()
            .zip(&self.molecule.state.metadata.bonds)
        {
            if bond.order == 2 && metadata.stereo == 1 || bond.order == 1 && metadata.unknown_stereo
            {
                let a = self.molecule.ids.get(bond.a).copied().ok_or_else(|| {
                    document::Error::Drawing("Missing MOL double-bond identity".into())
                })?;
                let b = self.molecule.ids.get(bond.b).copied().ok_or_else(|| {
                    document::Error::Drawing("Missing MOL double-bond identity".into())
                })?;
                if bond.order == 2 {
                    unknown_doubles.insert(bond_key(a, b));
                } else {
                    unknown_singles.insert(bond_key(a, b));
                }
            }
        }
        for bond in &mut document.bonds {
            if bond.order == 1 && unknown_singles.contains(&bond_key(bond.a, bond.b)) {
                bond.display = "wavy".into();
            }
            if bond.order == 2 {
                // Full CIP labels encode E/Z only. Preserve explicit ANY in
                // native chemical controls before projection disables the
                // otherwise usable wavy-paint inference.
                if unknown_doubles.contains(&bond_key(bond.a, bond.b)) {
                    bond.stereo = Some("any".into());
                }
                bond.stereo_authoritative = true;
            }
            // A wavy single bond is an explicit chemical unknown. Its
            // direction must remain available to molecular preparation;
            // unlike wedge paint it cannot infer a rotated configuration.
            if matches!(bond.order, 1 | 2 | 4) && !(bond.order == 1 && bond.display == "wavy") {
                bond.projection = true;
            }
        }
        Ok(())
    }
}

impl Superatom {
    fn collapse(&self, document: &mut Document) -> Result<(), String> {
        let mut attachments: Vec<(u64, &str)> = Vec::new();
        for (atom, id) in &self.attachments {
            if !attachments.iter().any(|(other, _)| other == atom) {
                attachments.push((*atom, id));
            }
        }
        if attachments.len() > 2 {
            return Err("a collapsed group connects through at most two atoms".into());
        }
        if self.label.chars().count() > 32 {
            return Err("labels contain at most 32 characters".into());
        }
        // contract expands overlapping selections for editing; import keeps them separate.
        if document
            .abbreviations
            .iter()
            .any(|group| group.members.iter().any(|id| self.members.contains(id)))
        {
            return Err("the groups overlap".into());
        }
        document.contract(&self.members, &self.label, "")?;
        // Explicit SAPs override contract's choice; Al (N side) precedes Br.
        attachments.sort_by_key(|(_, id)| *id == "Br");
        let [(anchor, _), rest @ ..] = attachments.as_slice() else {
            return Ok(());
        };
        let mut group = document
            .abbreviations
            .pop()
            .ok_or("the group could not be collapsed")?;
        group.anchor = *anchor;
        group.exit = rest.first().map(|(atom, _)| *atom);
        group
            .validate(document)
            .map_err(|_| "its attachment points do not match its bonds")?;
        if group.exit.is_some() {
            document.require_version(crate::document::RESIDUE_GROUPS);
        }
        document.abbreviations.push(group);
        Ok(())
    }
}

fn ordinary_hydride_parent(z: u8) -> bool {
    matches!(z, 5..=9 | 14..=17 | 34..=35 | 53)
}

fn bond_key(a: u64, b: u64) -> (u64, u64) {
    (a.min(b), a.max(b))
}

fn verify_folding(
    before: &perception::State,
    after: &perception::State,
    removed: &hydrogens::Removal,
) -> Result<bool, ReadError> {
    // Verify composition/charge/radical inventory and full CIP descriptors
    // independently of the removal operation's neighbor-parity updates.
    if inventory(before)? != inventory(after)? {
        return Err(invalid("MOL hydrogen folding changed chemical composition"));
    }
    let checked = |state| match label::assign(state, &Default::default()) {
        Ok(assignment) => Ok(Some(assignment.state)),
        Err(error) if error.is_budget() => Ok(None),
        Err(error) => Err(ReadError::Chemistry(error.to_string())),
    };
    let Some(before) = checked(before)? else {
        return Ok(false);
    };
    let Some(after) = checked(after)? else {
        return Ok(false);
    };
    for (new, &old) in removed.kept_atoms.iter().enumerate() {
        if at(&before.properties.atoms, old)?.cip_code != at(&after.properties.atoms, new)?.cip_code
        {
            return Err(invalid("MOL hydrogen folding changed atom stereochemistry"));
        }
    }
    for (new, &old) in removed.kept_bonds.iter().enumerate() {
        if at(&before.properties.bond_codes, old)? != at(&after.properties.bond_codes, new)? {
            return Err(invalid("MOL hydrogen folding changed bond stereochemistry"));
        }
    }
    Ok(true)
}

fn invalid(message: &str) -> ReadError {
    ReadError::Chemistry(message.into())
}

fn at<T>(items: &[T], index: usize) -> Result<&T, ReadError> {
    items
        .get(index)
        .ok_or_else(|| invalid("Missing MOL display graph item"))
}

fn select<T: Clone>(items: &[T], kept: &[usize]) -> Result<Vec<T>, ReadError> {
    kept.iter()
        .map(|&index| at(items, index).cloned())
        .collect()
}

type Inventory = BTreeMap<(u8, u16, i8, u8), u64>;

fn inventory(state: &perception::State) -> Result<Inventory, ReadError> {
    let mut result = BTreeMap::new();
    for (index, atom) in state.graph.atoms.iter().enumerate() {
        *result
            .entry((
                atom.atomic_number,
                atom.isotope,
                atom.charge,
                atom.radical_electrons,
            ))
            .or_default() += 1;
        let count = u64::from(atom.explicit_hydrogens)
            + u64::from(at(&state.valences, index)?.implicit_hydrogens);
        *result.entry((1, 0, 0, 0)).or_default() += count;
    }
    result.retain(|_, count| *count != 0);
    Ok(result)
}

#[cfg(test)]
mod tests;
