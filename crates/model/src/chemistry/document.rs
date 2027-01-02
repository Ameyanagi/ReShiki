//! Prepare the molecular graph from an editable drawing without changing it.
//! Display labels and cached hydrogen/CIP labels are not chemical input.
use super::{
    ELEMENTS, RDKIT_VERSION,
    electronic::Hybridization,
    graph::{Atom, Bond, Graph},
    kekulize::Direction,
    ranking::Metadata,
    sanitize,
    stereo::{self, Point3, perception},
};
use crate::document::Document;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};
mod aromatic;
mod coordination;
pub use aromatic::{Aromatic, AromaticEdit, aromatic_display};
pub(crate) use coordination::project_coordination_matching;
pub use coordination::{clear_coordination_projection, coordination_matches, project_coordination};
mod output;
pub use output::{
    BondLabel, Drawing, DrawingOptions, Labels, depict_unknown_alkene, for_drawing, for_generated,
    for_import,
};
pub use output::{
    atom_stereo_groups, for_import_scene, for_import_with_attachments, kekule, validate_molecule,
};

/// Drawing world units per depiction (RDKit coordinate) unit.
pub const WORLD_PER_DEPICT_UNIT: f64 = 28.0;

/// Set by live RDKit comparisons (#1037): new layouts and wedges stop at the
/// RDKit-parity result, before ReShiki's own refinements, which have their
/// own tests. Reference builds only.
#[cfg(feature = "rdkit-reference")]
pub static RDKIT_PARITY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether ReShiki refines new layouts and wedges after the RDKit-parity result.
pub fn refine() -> bool {
    #[cfg(feature = "rdkit-reference")]
    if RDKIT_PARITY.load(std::sync::atomic::Ordering::Relaxed) {
        return false;
    }
    true
}

#[cfg(test)]
pub(crate) mod allene_tests;
#[cfg(test)]
pub(crate) mod atrop_tests;
#[cfg(test)]
mod tests;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(
        "Bonds inferred from crystal atom distances are not validated chemical bonds. Chemical analysis and molecular identifiers are unavailable; use native ReShiki or figure export to retain the drawing."
    )]
    DistanceBonds,
    #[error("Invalid drawing: {0}")]
    Drawing(String),
    #[error(transparent)]
    Sanitization(#[from] sanitize::Error),
    #[error("Drawing stereochemistry: {0}")]
    Stereo(String),
    #[error("Kekulé drawing bonds: {0}")]
    BondAssignment(String),
    #[error("Drawing wedge assignment: {0}")]
    WedgeAssignment(String),
    #[error(transparent)]
    Smiles(#[from] super::smiles::write::Error),
    #[error(transparent)]
    Cip(#[from] stereo::cip::Error),
    #[error("Ring display would change the molecular identity")]
    IdentityChanged,
}

/// Detached chemical state, with stable drawing IDs and Y-up coordinates.
#[derive(Clone, Debug, Serialize)]
pub struct Molecule {
    pub rdkit_version: &'static str,
    pub ids: Vec<u64>,
    pub positions: Vec<Point3>,
    pub state: perception::State,
}

impl Molecule {
    /// Replace drawing coordinates and the geometry used by stereo perception
    /// together, preserving the conformer's explicit 2D/3D flag.
    pub fn set_conformer(&mut self, conformer: stereo::wedging::Conformer) {
        self.positions.clone_from(&conformer.positions);
        self.state.conformer = Some(conformer);
    }
}

struct Input {
    graph: Graph,
    metadata: Metadata,
    directions: Vec<Direction>,
    positions: Vec<Point3>,
    indices: HashMap<u64, usize>,
}
fn invalid(message: impl Into<String>) -> Error {
    Error::Drawing(message.into())
}
fn at<T>(items: &[T], index: usize) -> Result<&T, Error> {
    items
        .get(index)
        .ok_or_else(|| invalid("Missing graph item"))
}
fn index(indices: &HashMap<u64, usize>, id: u64) -> Result<usize, Error> {
    indices
        .get(&id)
        .copied()
        .ok_or_else(|| invalid("Missing atom ID"))
}

// Cycle parity avoids quadratic inversion counting for high-degree centers.
fn winding(
    current: &[u64],
    stereo: &crate::document::AtomStereo,
) -> Result<(u8, Option<u32>), Error> {
    let given = &stereo.neighbors;
    let positions: HashMap<_, _> = given.iter().enumerate().map(|(i, &id)| (id, i)).collect();
    if current.len() != given.len() || positions.len() != given.len() {
        return Err(invalid("Stereocenter neighbor mapping changed"));
    }
    let permutation = current
        .iter()
        .map(|&id| index(&positions, id))
        .collect::<Result<Vec<_>, _>>()?;
    if let Some((class, value)) = stereo.coordination() {
        let value = class
            .reorder(value, &permutation)
            .ok_or_else(|| invalid("Invalid coordination ligand order"))?;
        return Ok((class as u8, Some(value)));
    }
    let mut visited = vec![false; permutation.len()];
    let mut odd = false;
    for start in 0..permutation.len() {
        if *at(&visited, start)? {
            continue;
        }
        let mut i = start;
        let mut length = 0;
        while !*at(&visited, i)? {
            *visited
                .get_mut(i)
                .ok_or_else(|| invalid("Missing winding index"))? = true;
            length += 1;
            i = *at(&permutation, i)?;
        }
        odd ^= length % 2 == 0;
    }
    Ok((if (stereo.winding == "cw") ^ odd { 1 } else { 2 }, None))
}

fn build(document: &Document) -> Result<Input, Error> {
    if crate::attachments::present(document) {
        return Err(invalid(
            "Multi-center/variable attachment targets require CDXML, CDX, V3000 MOL or native ReShiki export; ordinary molecular identifiers cannot retain them.",
        ));
    }
    if document.atoms.iter().any(|a| !a.centroid.is_empty()) {
        return Err(invalid(
            "Ring-center contacts are drawing anchors, not molecular bonds. Save as ReShiki or export a figure; molecular export requires an explicit chemical graph.",
        ));
    }
    if document.atoms.len() > 100_000 || document.bonds.len() > 300_000 {
        return Err(invalid("Molecular graph exceeds the atom or bond limit"));
    }
    document.validate().map_err(Error::Drawing)?;
    let indices = document
        .atoms
        .iter()
        .enumerate()
        .map(|(i, a)| (a.id, i))
        .collect::<HashMap<_, _>>();
    let atoms = document
        .atoms
        .iter()
        .map(|a| {
            let number = ELEMENTS
                .iter()
                .position(|e| e.symbol == a.element)
                .ok_or_else(|| invalid(format!("Unknown element {}", a.element)))?;
            Ok(Atom {
                atomic_number: u8::try_from(number)
                    .map_err(|_| invalid("Invalid atomic number"))?,
                isotope: u16::try_from(a.isotope)
                    .map_err(|_| invalid("Isotope exceeds its supported range"))?,
                charge: i8::try_from(a.charge)
                    .map_err(|_| invalid("Charge exceeds its supported range"))?,
                explicit_hydrogens: u8::try_from(a.explicit_h)
                    .map_err(|_| invalid("Explicit hydrogen count exceeds its supported range"))?,
                no_implicit: a.no_implicit,
                aromatic: a.aromatic,
                radical_electrons: a.radical_electrons,
            })
        })
        .collect::<Result<Vec<_>, Error>>()?;
    let bonds = document
        .bonds
        .iter()
        .map(|b| {
            Ok(Bond {
                a: index(&indices, b.a)?,
                b: index(&indices, b.b)?,
                order: b.order,
                aromatic: b.order == 4,
            })
        })
        .collect::<Result<Vec<_>, Error>>()?;
    let mut graph = Graph { atoms, bonds };
    graph.validate().map_err(Error::Drawing)?;
    let mut neighbors = vec![Vec::new(); graph.atoms.len()];
    let mut single = vec![false; graph.atoms.len()];
    for b in &graph.bonds {
        for (a, other) in [(b.a, b.b), (b.b, b.a)] {
            neighbors
                .get_mut(a)
                .ok_or_else(|| invalid("Missing neighbors"))?
                .push(at(&document.atoms, other)?.id);
            if b.order == 1 {
                *single
                    .get_mut(a)
                    .ok_or_else(|| invalid("Missing single bond flag"))? = true;
            }
            if b.order == 4 {
                graph
                    .atoms
                    .get_mut(a)
                    .ok_or_else(|| invalid("Missing aromatic atom"))?
                    .aromatic = true;
            }
        }
    }
    for b in &graph.bonds {
        if b.order == 0
            && (at(&graph.atoms, b.a)?.atomic_number != 1
                || !matches!(at(&graph.atoms, b.b)?.atomic_number, 7 | 8 | 9 | 16)
                || at(&graph.atoms, b.b)?.charge > 0
                || !*at(&single, b.a)?)
        {
            return Err(invalid(
                "A hydrogen bond must start at a covalently bound explicit H and end at an acceptor (N, O, F or S)",
            ));
        }
    }
    let mut metadata = Metadata::unspecified(&graph);
    for ((a, m), neighbors) in document
        .atoms
        .iter()
        .zip(&mut metadata.atoms)
        .zip(neighbors)
    {
        m.map_number = i32::try_from(a.map_num)
            .map_err(|_| invalid("Atom map exceeds its supported range"))?;
        m.map_present = a.map_num != 0;
        if let Some(stereo) = &a.stereo {
            (m.chiral_tag, m.chiral_permutation) = winding(&neighbors, stereo)?;
        }
    }
    // Equal labels identify one group across the whole drawing.
    let mut groups = BTreeMap::<_, Vec<_>>::new();
    for (i, atom) in document.atoms.iter().enumerate() {
        if let Some(group) = atom.stereo_group {
            let kind = match group.kind {
                crate::stereo_groups::Kind::And => 2,
                crate::stereo_groups::Kind::Or => 1,
            };
            groups.entry((kind, group.number)).or_default().push(i);
        }
    }
    metadata.groups = groups
        .into_iter()
        .map(|((kind, number), atoms)| super::ranking::StereoGroup {
            kind,
            atoms,
            read_id: number,
            write_id: number,
            ..Default::default()
        })
        .collect();
    let directions = document
        .bonds
        .iter()
        .map(|b| {
            if !b.projection && (b.order == 1 || b.order == 2 && b.display == "wavy") {
                // Same displays as bonds::is_stereo_marker, mapped to a direction.
                match b.display.as_str() {
                    "wedge" | "hollow_wedge" | "bold" => Direction::Wedge,
                    "hash" | "hashed" => Direction::Hash,
                    "wavy" => Direction::Unknown,
                    _ => Direction::None,
                }
            } else {
                Direction::None
            }
        })
        .collect();
    let positions = document
        .atoms
        .iter()
        .map(|a| Point3 {
            x: f64::from(a.position.x) / WORLD_PER_DEPICT_UNIT,
            y: -f64::from(a.position.y) / WORLD_PER_DEPICT_UNIT,
            z: 0.0,
        })
        .collect();
    Ok(Input {
        graph,
        metadata,
        directions,
        positions,
        indices,
    })
}

/// Restore explicit winding, sanitize, read drawing geometry and assign the
/// reference's legacy stereo. Full CIP labeling
/// (beyond keeping allene windings that have an axis) and identifiers are separate.
/// Errors retain their stage/cause; the original document is never changed.
pub fn prepare(document: &Document) -> Result<Molecule, Error> {
    if crate::generic::present(document) {
        return Err(invalid(crate::generic::NOTICE));
    }
    let input = build(document)?;
    prepare_input(document, input)
}

/// Structurally checked input for drawing interchange and explicit atom counts.
/// Without chemical validation it cannot supply inferred H or descriptors.
pub fn drawing_graph(document: &Document) -> Result<Graph, Error> {
    Ok(build(document)?.graph)
}

/// Cleanup retains native f64 drawing coordinates between reconstruction and
/// its chemical/visible stereo checks. Do not narrow them through the canvas.
pub fn prepare_at(document: &Document, positions: &[Point3]) -> Result<Molecule, Error> {
    if crate::generic::present(document) {
        return Err(invalid(crate::generic::NOTICE));
    }
    let mut input = build(document)?;
    if positions.len() != input.positions.len()
        || positions
            .iter()
            .any(|p| !p.x.is_finite() || !p.y.is_finite() || p.z != 0.0)
    {
        return Err(invalid("Invalid full-precision drawing coordinates"));
    }
    input.positions = positions.to_vec();
    prepare_input(document, input)
}

fn prepare_input(document: &Document, input: Input) -> Result<Molecule, Error> {
    if document.has_smarts() {
        return Err(invalid(
            "SMARTS predicates describe a query and have no molecular properties.",
        ));
    }
    if crate::models3d::crystal::touches(document, &[]) {
        return Err(Error::DistanceBonds);
    }
    let sanitized = sanitize::sanitize(&input.graph, &input.metadata, &input.directions)?;
    for ((requested, actual), valence) in document
        .atoms
        .iter()
        .zip(&sanitized.graph.atoms)
        .zip(&sanitized.valences)
    {
        // Sanitization clears an overfull coordination tag before the final
        // drawing check sees it. Check the original winding for edited atoms.
        if (actual.explicit_hydrogens != 0 || valence.implicit_hydrogens != 0)
            && requested
                .stereo
                .as_ref()
                .and_then(|s| s.coordination())
                .is_some()
        {
            return Err(invalid(
                "Coordination stereochemistry requires a separate atom for each hydrogen ligand",
            ));
        }
        if requested.radical_electrons != 0
            && requested.radical_electrons != actual.radical_electrons
        {
            return Err(invalid(
                "Radical count conflicts with the atom valence or explicit hydrogens",
            ));
        }
    }
    // For axes only, a crossed double bond is EITHERDOUBLE, not the unknown
    // single-bond direction that hides an axis at its endpoint. Keep the
    // original directions below for ordinary double-bond geometry.
    let directions: Vec<_> = sanitized
        .directions
        .iter()
        .zip(&document.bonds)
        .map(|(&direction, bond)| match direction {
            Direction::Unknown if bond.order == 2 => Direction::EitherDouble,
            direction => direction,
        })
        .collect();
    let mut drawn = stereo::from_directions(
        &sanitized.graph,
        &sanitized.metadata,
        &directions,
        Some(&input.positions),
        false,
    )
    .map_err(Error::Stereo)?;
    // Wedge geometry runs after sanitization and can put a tetrahedral tag
    // back on a planar nitrogen. Keep the wedge and any axis it defines.
    for ((atom, &hybrid), meta) in drawn
        .graph
        .atoms
        .iter()
        .zip(&sanitized.hybridizations)
        .zip(&mut drawn.metadata.atoms)
    {
        if atom.atomic_number == 7
            && hybrid == Hybridization::Sp2
            && matches!(meta.chiral_tag, 1 | 2)
        {
            meta.chiral_tag = 0;
        }
    }
    let edges: HashSet<_> = drawn
        .graph
        .bonds
        .iter()
        .flat_map(|b| [(b.a, b.b), (b.b, b.a)])
        .collect();
    for ((item, meta), bond) in document
        .bonds
        .iter()
        .zip(&mut drawn.metadata.bonds)
        .zip(&drawn.graph.bonds)
    {
        let code = match item.stereo.as_deref() {
            Some("any") => Some(1),
            Some("z") => Some(2),
            Some("e") => Some(3),
            Some("cis") => Some(4),
            Some("trans") => Some(5),
            _ => None,
        };
        if let Some(code) = code {
            let controls = item
                .stereo_atoms
                .iter()
                .map(|&id| index(&input.indices, id))
                .collect::<Result<Vec<_>, _>>()?;
            if code == 1 && controls.is_empty() {
                meta.stereo = 1;
                meta.stereo_atoms.clear();
                meta.unknown_stereo = true;
                continue;
            }
            if controls.len() != 2
                || !edges.contains(&(bond.a, *at(&controls, 0)?))
                || !edges.contains(&(bond.b, *at(&controls, 1)?))
            {
                return Err(invalid(
                    "Bond stereo references must be attached to the corresponding endpoints",
                ));
            }
            meta.stereo_atoms = controls;
            meta.stereo = code;
            meta.unknown_stereo = code == 1;
        } else if item.order == 2 && item.display == "wavy" && !item.stereo_authoritative {
            meta.stereo = 1;
        }
    }
    let authoritative: Option<Vec<_>> =
        document
            .bonds
            .iter()
            .any(|b| b.stereo_authoritative)
            .then(|| {
                document
                    .bonds
                    .iter()
                    .map(|b| b.stereo_authoritative)
                    .collect()
            });
    let geometry = if let Some(mask) = authoritative.as_deref() {
        stereo::detect_bond_stereo_preserving(
            &drawn.graph,
            &drawn.metadata,
            &sanitized.directions,
            Some(&input.positions),
            &sanitized.rings,
            mask,
        )
    } else {
        stereo::detect_bond_stereo(
            &drawn.graph,
            &drawn.metadata,
            &sanitized.directions,
            Some(&input.positions),
            &sanitized.rings,
        )
    }
    .map_err(Error::Stereo)?;
    let properties = perception::Properties::unspecified(&drawn.graph);
    let perception_directions = geometry
        .directions
        .iter()
        .zip(&document.bonds)
        .map(|(&direction, bond)| match direction {
            Direction::Unknown if bond.order == 2 => Direction::EitherDouble,
            direction => direction,
        })
        .collect();
    let state = perception::State {
        graph: drawn.graph,
        metadata: geometry.metadata,
        directions: perception_directions,
        conformer: Some(stereo::wedging::Conformer {
            positions: input.positions.clone(),
            is_3d: false,
        }),
        valences: drawn.valences,
        conjugated: sanitized.conjugated,
        hybridizations: sanitized.hybridizations,
        rings: perception::RingCache {
            kind: perception::RingKind::Symmetric,
            atoms: sanitized.rings,
        },
        properties,
    };
    let options = perception::Options {
        clean: false,
        force: true,
        flag_possible: false,
    };
    let mut state = if let Some(mask) = authoritative.as_deref() {
        perception::perceive_preserving_bonds(&state, options, mask)
    } else {
        perception::perceive(&state, options)
    }
    .map_err(Error::Stereo)?;
    for ((direction, &original), bond) in state
        .directions
        .iter_mut()
        .zip(&geometry.directions)
        .zip(&document.bonds)
    {
        if original == Direction::Unknown
            && bond.order == 2
            && *direction == Direction::EitherDouble
        {
            *direction = original;
        }
    }
    // Canvas wedges are read after sanitization. Preserve the drawing path's
    // cleanup of provisional axes on small rings and non-sp2 endpoints even
    // though its legacy assignment deliberately preserves existing tags.
    if let Ok(metadata) = stereo::atropisomers(
        &state.graph,
        &state.metadata,
        &state.hybridizations,
        &state.rings.atoms,
    ) {
        state.metadata = metadata;
    }
    // RDKit can derive more than four, as in [LiH2]; drawings keep 0-4.
    if state.graph.atoms.iter().any(|a| a.radical_electrons > 4)
        || !super::smiles::drawing_stereo_supported(&state)
        || state.metadata.bonds.iter().any(|b| b.stereo > 7)
    {
        return Err(invalid(
            "This radical count or stereochemistry class is not supported yet",
        ));
    }
    Ok(Molecule {
        rdkit_version: RDKIT_VERSION,
        ids: document.atoms.iter().map(|a| a.id).collect(),
        positions: input.positions,
        state,
    })
}
