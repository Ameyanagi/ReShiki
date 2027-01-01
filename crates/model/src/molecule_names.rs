//! Native associations for locally verified chemical-name captions.
//!
//! The visible caption is an ordinary annotation. The optional native link
//! makes it reusable, follows layout edits and removes obsolete names. Export
//! formats that cannot retain the link still retain the annotation text.
use crate::{
    chemistry,
    document::{Annotation, Document, Point},
    typography::{Script, TextAlign, TextFormat, name_markup},
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
mod axis_markers;
mod grouped;
pub use grouped::{GROUP_SCOPE, grouped_identity};
mod identity;
mod ir;
pub use identity::{
    IdentityRejection, canonical_identity, canonical_traversal, unknown_atom_units,
    unspecified_unknown_stereo,
};
pub use ir::{from_ir, name_import_projection};

#[cfg(test)]
mod identity_parity;
pub use axis_markers::{AXIS_M, AXIS_P, apply_axis_markers, encode_axis_markers};

/// Maximum molecular graph size accepted by local naming and caption identity.
pub const MAX_NAMING_ATOMS: usize = 512;
/// Maximum serialized SMILES size accepted by naming and caption associations.
pub const MAX_SMILES_BYTES: usize = 32_768;

pub fn is_tetrahedral(tag: u8) -> bool {
    matches!(tag, 1 | 2)
}

pub fn has_unknown_wavy_bond(doc: &Document) -> bool {
    doc.bonds
        .iter()
        .any(|bond| !bond.projection && bond.display == "wavy")
}

#[cfg(test)]
mod canonical_identity_tests {
    use super::*;

    #[test]
    fn ordinary_radical_identities_preserve_electrons_and_positions() {
        for input in [
            "[CH3]",
            "C[CH]C",
            "[CH2]",
            "[CH2]CC[CH2]",
            "[CH]1CCCCC1",
            "[c]1ccccc1",
            "[NH2]",
            "C[NH]",
            "[OH]",
            "C[O]",
            "[SH]",
            "C[S]",
            "C[C]=O",
        ] {
            let source = chemistry::smiles::prepare(input).unwrap().state;
            let identity = canonical_identity(&source).unwrap();
            let reconstructed = chemistry::smiles::prepare(&identity).unwrap().state;
            assert_eq!(
                canonical_identity(&reconstructed).unwrap(),
                identity,
                "{input}"
            );
            let electrons = |state: &chemistry::stereo::perception::State| {
                state
                    .graph
                    .atoms
                    .iter()
                    .map(|atom| atom.radical_electrons)
                    .sum::<u8>()
            };
            assert_eq!(electrons(&source), electrons(&reconstructed), "{input}");
            assert!(electrons(&source) > 0, "{input}");
        }
        assert_ne!(
            canonical_identity(&chemistry::smiles::prepare("[CH2]CCC").unwrap().state),
            canonical_identity(&chemistry::smiles::prepare("C[CH]CC").unwrap().state),
        );
        assert_ne!(
            canonical_identity(&chemistry::smiles::prepare("[CH2]").unwrap().state),
            canonical_identity(&chemistry::smiles::prepare("[CH3]").unwrap().state),
        );
    }

    #[test]
    fn same_atom_benzene_charge_and_radical_is_refused() {
        let mut source = chemistry::smiles::prepare("c1ccccc1").unwrap().state;
        source.graph.atoms[0].charge = 1;
        source.graph.atoms[0].radical_electrons = 1;
        // Plain SMILES cannot write a charged radical on an aromatic CH, so the
        // identity is refused rather than becoming an ordinary cation.
        assert_eq!(
            canonical_identity(&source),
            Err(IdentityRejection::UnsupportedAtomsOrBonds)
        );
    }

    #[test]
    fn rejects_an_electron_state_that_plain_smiles_cannot_reconstruct() {
        let mut source = chemistry::smiles::prepare("[CH3].[O]").unwrap().state;
        // An explicit closed-shell atomic oxygen is not the inferred oxygen
        // diradical represented by [O]. It cannot share that identity.
        source.graph.atoms[1].radical_electrons = 0;
        assert_eq!(
            canonical_identity(&source),
            Err(IdentityRejection::UnsupportedAtomsOrBonds)
        );
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MoleculeName {
    pub annotation: u64,
    pub atoms: Vec<u64>,
    /// Canonical isomeric identity; only private M/P axis maps are retained.
    pub smiles: String,
    /// The text last generated. User-edited text becomes an ordinary caption.
    pub text: String,
}

/// Whether this annotation is still linked to a molecule, as its name or its
/// properties.
pub fn is_caption(doc: &Document, id: u64) -> bool {
    doc.molecule_names.iter().any(|name| name.annotation == id)
        || doc
            .property_captions
            .iter()
            .any(|link| link.annotation == Some(id))
}

/// A chemical connected component, independent of drawing groups and captions.
pub fn component(doc: &Document, seed: u64) -> Vec<u64> {
    components(doc, [seed]).pop().unwrap_or_default()
}

/// The distinct components holding `seeds`, from one pass over the bonds.
/// Seeds not in `doc` hold none.
pub fn components(doc: &Document, seeds: impl IntoIterator<Item = u64>) -> Vec<Vec<u64>> {
    let mut adjacent = HashMap::<u64, Vec<u64>>::new();
    // Fixed haptic targets belong to one molecule. A variable target list
    // denotes alternatives and does not join its possible target molecules.
    let targets = doc
        .atoms
        .iter()
        .filter(|atom| atom.attachment == Some(crate::attachments::Kind::MultiCenter))
        .flat_map(|atom| atom.centroid.iter().map(move |&id| (atom.id, id)));
    for (a, b) in doc.bonds.iter().map(|bond| (bond.a, bond.b)).chain(targets) {
        adjacent.entry(a).or_default().push(b);
        adjacent.entry(b).or_default().push(a);
    }
    // Label each reached atom with its component, then list the components
    // in one walk of the drawing, so each keeps drawing order.
    let present: HashSet<u64> = doc.atoms.iter().map(|atom| atom.id).collect();
    let mut component = HashMap::new();
    let mut found: Vec<Vec<u64>> = Vec::new();
    for seed in seeds {
        if component.contains_key(&seed) || !present.contains(&seed) {
            continue;
        }
        let index = found.len();
        found.push(Vec::new());
        component.insert(seed, index);
        let mut pending = vec![seed];
        while let Some(id) = pending.pop() {
            for &id in adjacent.get(&id).into_iter().flatten() {
                if let std::collections::hash_map::Entry::Vacant(entry) = component.entry(id) {
                    entry.insert(index);
                    pending.push(id);
                }
            }
        }
    }
    for atom in &doc.atoms {
        if let Some(members) = component.get(&atom.id).and_then(|&i| found.get_mut(i)) {
            members.push(atom.id);
        }
    }
    found
}

fn same_atoms(a: &[u64], b: &[u64]) -> bool {
    a.len() == b.len() && a.iter().all(|id| b.contains(id))
}

/// A union of whole components, with every atom still present in the drawing.
fn complete_components(doc: &Document, atoms: &[u64]) -> bool {
    let ids: HashSet<_> = atoms.iter().copied().collect();
    !ids.is_empty()
        && ids.len() == atoms.len()
        && atoms.iter().all(|id| doc.atom(*id).is_some())
        && !doc
            .bonds
            .iter()
            .any(|b| ids.contains(&b.a) != ids.contains(&b.b))
}

/// Several ions with no neutral or zwitterionic component and zero total charge.
pub fn charge_balanced_salt(doc: &Document) -> bool {
    let mut pending: HashSet<_> = doc.atoms.iter().map(|a| a.id).collect();
    let mut total = 0;
    let mut count = 0;
    while let Some(&seed) = pending.iter().next() {
        let ids = component(doc, seed);
        let mut charge = 0;
        let mut positive = false;
        let mut negative = false;
        for id in ids {
            pending.remove(&id);
            let Some(atom) = doc.atom(id) else {
                return false;
            };
            charge += atom.charge;
            positive |= atom.charge > 0;
            negative |= atom.charge < 0;
            if atom.radical_electrons != 0 {
                return false;
            }
        }
        if charge == 0 || positive && negative {
            return false;
        }
        total += charge;
        count += 1;
    }
    count > 1 && total == 0
}

pub fn label<'a>(doc: &'a Document, atoms: &[u64]) -> Option<&'a MoleculeName> {
    doc.molecule_names
        .iter()
        .find(|name| same_atoms(&name.atoms, atoms))
}

/// Copying a whole molecule also copies its name. Copying the caption alone
/// keeps ordinary editable text, without a dangling chemical association.
pub fn include_annotations(doc: &Document, ids: &[u64]) -> Vec<u64> {
    let mut selected: HashSet<_> = ids.iter().copied().collect();
    include_linked_annotations(doc, &mut selected);
    doc.object_ids()
        .filter(|id| selected.contains(id))
        .collect()
}

pub(crate) fn include_linked_annotations(doc: &Document, selected: &mut HashSet<u64>) {
    let links = doc
        .molecule_names
        .iter()
        .map(|name| (name.annotation, &name.atoms))
        .chain(
            doc.property_captions
                .iter()
                .filter_map(|l| Some((l.annotation?, &l.atoms))),
        );
    let links = links.chain(
        doc.compound_numbers
            .iter()
            .map(|n| (n.annotation, &n.atoms)),
    );
    for (annotation, atoms) in links {
        if atoms.iter().all(|id| selected.contains(id)) {
            selected.insert(annotation);
        }
    }
}

#[cfg(test)]
thread_local! { pub(crate) static IDENTITY_ENTRIES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }
/// Exact native chemical identity for a complete component. This does not
/// generate a name. Explicitly unknown units are compared as unspecified.
pub(crate) fn identity(doc: &Document, atoms: &[u64]) -> Result<String, String> {
    #[cfg(test)]
    IDENTITY_ENTRIES.with(|v| v.set(v.get() + 1));
    if atoms.len() > MAX_NAMING_ATOMS || !complete_components(doc, atoms) {
        return Err("The named molecule changed its connected component".into());
    }
    // Use the shared fragment path so abbreviations and unresolved semantic
    // metadata cannot disappear before chemical validation.
    let part = crate::editing::analysis_document(doc, atoms);
    let groups: HashSet<_> = part.atoms.iter().filter_map(|a| a.stereo_group).collect();
    if !groups.is_empty()
        && doc
            .atoms
            .iter()
            .any(|a| a.stereo_group.is_some_and(|g| groups.contains(&g)) && !atoms.contains(&a.id))
    {
        return Err("A name must include the complete stereo group".into());
    }
    let state = chemistry::document::prepare(&part)
        .map_err(|error| error.to_string())?
        .state;
    if !groups.is_empty() || !state.metadata.groups.is_empty() {
        return grouped_identity(&state);
    }
    // Unlike naming::canonical_state, caption identity reports one semantics
    // message for every rejection; keep its document pre-checks above separate.
    canonical_identity(&state).map_err(|error| match error {
        IdentityRejection::Write(message) => message,
        IdentityRejection::EnhancedStereo => GROUP_SCOPE.into(),
        IdentityRejection::UnsupportedAtomsOrBonds | IdentityRejection::NonclassicalStereo => {
            "Unsupported chemical semantics invalidate a generated name".into()
        }
    })
}

fn position(doc: &Document, atoms: &[u64], caption: &Annotation) -> Option<Point> {
    let bounds = crate::scene::selection_bounds(doc, atoms)?;
    Some(below(doc, bounds, caption))
}

fn below(doc: &Document, (lo, hi): (Point, Point), caption: &Annotation) -> Point {
    let width = caption.size().0;
    let gap = doc.drawing_style.font_size().max(12.) * 0.5;
    Point::new(
        (lo.x + hi.x - width) / 2.,
        hi.y + gap + caption.caption_padding(),
    )
}

/// Follow a geometry-only preview for complete named molecules among `ids`.
/// This only places existing captions. The final transaction still checks
/// their chemical identity and association through [`reconcile`].
pub fn preview_layout(doc: &mut Document, ids: &[u64]) {
    let positions: Vec<_> = doc
        .molecule_names
        .iter()
        .filter(|name| name.atoms.iter().all(|id| ids.contains(id)))
        .filter_map(|name| {
            let caption = doc.annotations.iter().find(|a| a.id == name.annotation)?;
            (caption.text == name.text)
                .then(|| position(doc, &name.atoms, caption))
                .flatten()
                .map(|at| (name.annotation, at))
        })
        .collect();
    for (id, at) in positions {
        if let Some(caption) = doc.annotations.iter_mut().find(|a| a.id == id) {
            caption.position = at;
        }
    }
}

/// Insert or reuse the verified caption; all visible text uses the regular
/// renderer, editing, native save and figure/clipboard export paths.
pub fn show(
    doc: &mut Document,
    atoms: &[u64],
    text: String,
    smiles: String,
    mut format: TextFormat,
    name_typography: bool,
) -> Result<u64, String> {
    if text.trim().is_empty() || text.len() > 32_768 || identity(doc, atoms)? != smiles {
        return Err("The generated name does not match this molecule".into());
    }
    crate::graphics::table::require_same_cell(doc, atoms)?;
    let before = doc
        .graphics
        .iter()
        .any(|g| g.table.is_some())
        .then(|| doc.clone());
    let (lo, hi) =
        crate::scene::selection_bounds(doc, atoms).ok_or("The molecule has no bounds")?;
    format.spans.clear();
    format.style.formula = false;
    format.style.script = Script::Normal;
    format.style.size_pt = format
        .style
        .size_pt
        .max(doc.drawing_style.font_size_pt)
        .max(8.);
    format.alignment = TextAlign::Center;
    format.name_breaks = true;
    let text = if name_typography {
        let markup = name_markup(&text);
        markup.apply_to(&mut format);
        markup.text
    } else {
        text
    };
    // Wrap long names while keeping every line centered below the molecule.
    format.width_pt = None;
    let natural_width = crate::typography::layout(&text, &format).width;
    let width = (hi.x - lo.x)
        .max(doc.drawing_style.bond_length_world * 3.)
        .max(natural_width.min(doc.drawing_style.bond_length_world * 6.));
    format.width_pt = Some(width * doc.drawing_style.points_per_world());
    format.validate(&text)?;
    let id = label(doc, atoms)
        .map(|name| name.annotation)
        .unwrap_or_else(|| doc.next_id());
    let mut caption = Annotation {
        background: None,
        angle: 0.,
        id,
        position: Point::default(),
        text: text.clone(),
        format,
    };
    caption.position = position(doc, atoms, &caption).ok_or("The molecule has no bounds")?;
    // A name may cover several disconnected ions. The newest request replaces
    // any existing component or salt captions that share even one atom.
    let replaced: Vec<_> = doc
        .molecule_names
        .iter()
        .filter(|name| name.annotation != id && name.atoms.iter().any(|atom| atoms.contains(atom)))
        .map(|name| name.annotation)
        .collect();
    if !replaced.is_empty() {
        doc.delete(&replaced);
    }
    if let Some(current) = doc.annotations.iter_mut().find(|a| a.id == id) {
        *current = caption;
    } else {
        doc.annotations.push(caption);
    }
    if let Some(before) = before {
        crate::graphics::table::inherit_attachment(&before, doc, &[id], atoms)?;
    }
    doc.molecule_names.retain(|name| name.annotation != id);
    doc.molecule_names.push(MoleculeName {
        annotation: id,
        atoms: atoms.to_vec(),
        smiles,
        text,
    });
    Ok(id)
}

pub fn hide(doc: &mut Document, atoms: &[u64]) -> bool {
    let Some(id) = label(doc, atoms).map(|name| name.annotation) else {
        return false;
    };
    doc.delete(&[id]);
    true
}

/// Extract ordinary, disjoint chemical inputs in one drawing-order pass.
/// Let the full selection path handle dependencies beyond a part's atoms
/// and bonds, including crystal provenance and external stereo references.
pub(crate) fn closed_parts<'a>(
    doc: &Document,
    selections: impl ExactSizeIterator<Item = &'a [u64]>,
) -> Option<Vec<Document>> {
    let count = selections.len();
    if count < 2
        || !doc.abbreviations.is_empty()
        || doc.models.iter().any(|model| model.cell.is_some())
        || crate::generic::present(doc)
        || doc
            .atoms
            .iter()
            .any(|a| a.attachment.is_some() || !a.centroid.is_empty() || a.stereo_group.is_some())
    {
        return None;
    }
    let mut owner = HashMap::new();
    for (i, ids) in selections.enumerate() {
        for &id in ids {
            if owner.insert(id, i).is_some() {
                return None;
            }
        }
    }
    let mut parts = vec![
        Document {
            version: doc.version,
            ..Document::default()
        };
        count
    ];
    for atom in &doc.atoms {
        if let Some(&i) = owner.get(&atom.id) {
            if atom
                .stereo
                .as_ref()
                .is_some_and(|stereo| stereo.neighbors.iter().any(|id| owner.get(id) != Some(&i)))
            {
                return None;
            }
            parts.get_mut(i)?.atoms.push(atom.clone());
        }
    }
    for bond in &doc.bonds {
        let a = owner.get(&bond.a);
        if a != owner.get(&bond.b) {
            // Never turn a newly joined or partial molecule into a complete one.
            return None;
        }
        if let Some(&i) = a {
            if bond.distance_derived || bond.stereo_atoms.iter().any(|id| owner.get(id) != a) {
                return None;
            }
            parts.get_mut(i)?.bonds.push(bond.clone());
        }
    }
    Some(parts)
}

/// Called in the same transaction as the edit. Obsolete automatic text is
/// removed; user-edited text, or a caption dragged independently, is detached.
pub fn reconcile(doc: &mut Document, before: &Document) {
    let names = std::mem::take(&mut doc.molecule_names);
    let parts = if doc.models.is_empty() {
        closed_parts(doc, names.iter().map(|name| name.atoms.as_slice()))
    } else {
        None
    };
    // Automatic indicators can move in response to a preceding caption.
    let bounds = (names.len() > 1 && crate::atom_labels::indicator_atoms(doc).next().is_none())
        .then(|| {
            let selections: Vec<_> = names.iter().map(|name| name.atoms.clone()).collect();
            crate::scene::caption_bounds(doc, &selections)
        });
    for (index, name) in names.into_iter().enumerate() {
        let Some(caption) = doc.annotations.iter().find(|a| a.id == name.annotation) else {
            continue;
        };
        if caption.text != name.text {
            if let Some(caption) = doc.annotations.iter_mut().find(|a| a.id == name.annotation) {
                caption.format.name_breaks = false;
            }
            continue;
        }
        let previous = before.annotations.iter().find(|a| a.id == name.annotation);
        if previous.is_some_and(|a| a.position != caption.position)
            && name.atoms.iter().all(|id| {
                doc.atom(*id).map(|atom| (atom.position, atom.depth))
                    == before.atom(*id).map(|atom| (atom.position, atom.depth))
            })
        {
            continue;
        }
        // Even untouched links may come from a file with stale SMILES.
        let source = parts.as_ref().and_then(|p| p.get(index)).unwrap_or(doc);
        if !identity(source, &name.atoms).is_ok_and(|actual| actual == name.smiles) {
            doc.delete(&[name.annotation]);
            continue;
        }
        let at = match bounds.as_ref().and_then(|b| b.get(index)) {
            Some(extent) => extent.map(|rect| below(doc, rect, caption)),
            None => position(doc, &name.atoms, caption),
        };
        if let Some(at) = at
            && let Some(caption) = doc.annotations.iter_mut().find(|a| a.id == name.annotation)
        {
            caption.position = at;
        }
        doc.molecule_names.push(name);
    }
}

/// Prune references after explicit deletion. The selection extractor drops
/// links first, so copying a caption alone never deletes its visible text.
pub fn prune(doc: &mut Document) {
    let mut removed = Vec::new();
    doc.molecule_names.retain(|name| {
        let keep = name
            .atoms
            .iter()
            .all(|id| doc.atoms.iter().any(|a| a.id == *id));
        if !keep
            && doc
                .annotations
                .iter()
                .any(|a| a.id == name.annotation && a.text == name.text)
        {
            removed.push(name.annotation);
        }
        keep && doc.annotations.iter().any(|a| a.id == name.annotation)
    });
    doc.annotations.retain(|a| !removed.contains(&a.id));
}

pub fn validate(doc: &Document) -> Result<(), String> {
    let mut captions = HashSet::new();
    let mut atoms = HashSet::new();
    for name in &doc.molecule_names {
        if !captions.insert(name.annotation)
            || !doc.annotations.iter().any(|a| a.id == name.annotation)
            || name.atoms.is_empty()
            || name.atoms.len() > MAX_NAMING_ATOMS
            || name
                .atoms
                .iter()
                .any(|id| !atoms.insert(*id) || doc.atom(*id).is_none())
            || name.smiles.is_empty()
            || name.smiles.len() > MAX_SMILES_BYTES
            || name.text.trim().is_empty()
            || name.text.len() > 32_768
        {
            return Err("Invalid molecule-name caption association".into());
        }
    }
    Ok(())
}
/// Transfer an existing association through an exact remap/common translation.
/// This proves inheritance of a complete unchanged component, not the truth of
/// arbitrary native SMILES/name claims. The caller precharges component scans,
/// endpoint searches, string comparisons and snapshots under its shared budget.
pub(crate) fn certify_inherited(
    source: &Document,
    part: &Document,
    mapping: &HashMap<u64, u64>,
    offset: Point,
) -> Result<(), String> {
    if source.molecule_names.len() != part.molecule_names.len() {
        return Err("Prepared insertion changed name associations".into());
    }
    for (old, new) in source.molecule_names.iter().zip(&part.molecule_names) {
        if !complete_components(source, &old.atoms) {
            return Err("Prepared insertion requires a complete inherited named component".into());
        }
        let complete: HashSet<_> = old.atoms.iter().copied().collect();
        let ids: Option<Vec<_>> = old
            .atoms
            .iter()
            .map(|id| mapping.get(id).copied())
            .collect();
        if mapping.get(&old.annotation) != Some(&new.annotation)
            || ids.as_ref() != Some(&new.atoms)
            || old.smiles != new.smiles
            || old.text != new.text
        {
            return Err("Prepared insertion changed inherited name metadata".into());
        }
        let caption = source
            .annotations
            .iter()
            .find(|a| a.id == old.annotation)
            .ok_or("Missing inherited caption")?;
        let actual = part
            .annotations
            .iter()
            .find(|a| a.id == new.annotation)
            .ok_or("Missing remapped caption")?;
        if caption.text != old.text
            || actual.text != caption.text
            || actual.format != caption.format
            || actual.position != caption.position.offset(offset.x, offset.y)
        {
            return Err(
                "Prepared insertion changed inherited caption text, style or translation".into(),
            );
        }
        for &id in &old.atoms {
            let old_atom = source.atom(id).ok_or("Missing inherited named atom")?;
            let mut expected = old_atom.clone();
            expected.id = *mapping.get(&id).ok_or("Missing inherited atom remap")?;
            expected.position = expected.position.offset(offset.x, offset.y);
            for id in &mut expected.centroid {
                *id = *mapping.get(id).ok_or("Missing inherited centroid remap")?;
            }
            if let Some(stereo) = &mut expected.stereo {
                for id in &mut stereo.neighbors {
                    *id = *mapping.get(id).ok_or("Missing inherited stereo remap")?;
                }
            }
            if part.atom(expected.id) != Some(&expected) {
                return Err(
                    "Prepared insertion changed named-atom chemistry or presentation".into(),
                );
            }
        }
        if source.bonds.len() != part.bonds.len() {
            return Err("Prepared insertion changed inherited bond storage".into());
        }
        for (bond, actual) in source.bonds.iter().zip(&part.bonds) {
            if !complete.contains(&bond.a) && !complete.contains(&bond.b) {
                continue;
            }
            let mut expected = bond.clone();
            expected.a = *mapping.get(&bond.a).ok_or("Missing inherited bond remap")?;
            expected.b = *mapping.get(&bond.b).ok_or("Missing inherited bond remap")?;
            for id in &mut expected.stereo_atoms {
                *id = *mapping
                    .get(id)
                    .ok_or("Missing inherited bond stereo remap")?;
            }
            if actual != &expected {
                return Err("Prepared insertion changed inherited named-component bonds".into());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
