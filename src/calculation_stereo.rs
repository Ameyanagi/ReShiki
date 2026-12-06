//! Perceive stereo in the explicit geometry of an opened calculation output.
// Both callers supply validated graphs. The component, neighbor and candidate
// tables are built from those graphs and share their atom and bond indices.
#![allow(clippy::indexing_slicing)]

use crate::chemistry::{
    document,
    graph::Graph,
    kekulize::Direction,
    ranking::Metadata,
    sanitize,
    stereo::{
        self, BondGeometry, Point3, SpatialAnnotations, SpatialOptions, perception,
        wedging::{self, Conformer},
    },
};
use crate::document::{AtomStereo, Document};
use crate::qcdata::Frame;

/// A drawing whose 3D model is `frame`, as program outputs open.
pub fn drawing(frame: &Frame) -> Result<(Document, Vec<String>), String> {
    let mut xyz = format!("{}\n\n", frame.numbers.len());
    for (number, [x, y, z]) in frame.numbers.iter().zip(&frame.positions_angstrom) {
        xyz.push_str(&format!("{number} {x} {y} {z}\n"));
    }
    let (mut doc, warnings) = crate::crystal::read("xyz", &xyz).map_err(|e| e.to_string())?;
    if let Some(model) = doc
        .models
        .first()
        .filter(|m| m.atoms.len() == frame.numbers.len())
    {
        let isotopes: Vec<_> = model
            .atoms
            .iter()
            .zip(&frame.isotopes)
            .map(|(atom, isotope)| (atom.id, *isotope))
            .collect();
        for (id, isotope) in isotopes {
            if let Some(atom) = doc.atom_mut(id) {
                atom.isotope = u32::from(isotope);
            }
        }
    }
    Ok((doc, warnings))
}

#[derive(Clone, Copy)]
struct Neighbor {
    atom: usize,
    bond: usize,
}

fn adjacency(graph: &Graph) -> Vec<Vec<Neighbor>> {
    let mut adjacent = vec![Vec::new(); graph.atoms.len()];
    for (bond, edge) in graph.bonds.iter().enumerate() {
        adjacent[edge.a].push(Neighbor { atom: edge.b, bond });
        adjacent[edge.b].push(Neighbor { atom: edge.a, bond });
    }
    adjacent
}

#[derive(Default)]
struct Component {
    atoms: Vec<usize>,
    bonds: Vec<usize>,
}

fn components(graph: &Graph, adjacent: &[Vec<Neighbor>]) -> Vec<Component> {
    let mut labels = vec![usize::MAX; graph.atoms.len()];
    let mut parts = Vec::new();
    let mut stack = Vec::new();
    for start in 0..labels.len() {
        if labels[start] != usize::MAX {
            continue;
        }
        let label = parts.len();
        parts.push(Component::default());
        labels[start] = label;
        stack.push(start);
        while let Some(atom) = stack.pop() {
            for neighbor in &adjacent[atom] {
                if labels[neighbor.atom] == usize::MAX {
                    labels[neighbor.atom] = label;
                    stack.push(neighbor.atom);
                }
            }
        }
    }
    // Keep the input atom and bond ordering for winding and geometry.
    for (atom, label) in labels.iter().copied().enumerate() {
        parts[label].atoms.push(atom);
    }
    for (bond, edge) in graph.bonds.iter().enumerate() {
        parts[labels[edge.a]].bonds.push(bond);
    }
    parts
}

/// Only compare ligands that end here. Equal elements on longer branches, as
/// in 2-butanol, can be distinguished by their substituents during perception.
fn distinct_terminal_ligands(
    graph: &Graph,
    adjacent: &[Vec<Neighbor>],
    neighbors: impl Iterator<Item = Neighbor> + Clone,
) -> bool {
    let normalize = |index: usize| {
        let mut atom = graph.atoms[index].clone();
        if atom.atomic_number == 1 && atom.isotope == 1 {
            atom.isotope = 0;
        }
        atom
    };
    for (i, a) in neighbors.clone().enumerate() {
        if adjacent[a.atom].len() != 1 {
            continue;
        }
        let atom = normalize(a.atom);
        for b in neighbors.clone().take(i) {
            if adjacent[b.atom].len() == 1
                && graph.bonds[a.bond].order == graph.bonds[b.bond].order
                && atom == normalize(b.atom)
            {
                return false;
            }
        }
    }
    true
}

fn signed_volume(origin: [f64; 3], points: [[f64; 3]; 3]) -> f64 {
    let [u, v, w] = points.map(|point| std::array::from_fn::<_, 3, _>(|i| point[i] - origin[i]));
    u[0] * (v[1] * w[2] - v[2] * w[1])
        + u[1] * (v[2] * w[0] - v[0] * w[2])
        + u[2] * (v[0] * w[1] - v[1] * w[0])
}

fn tetrahedral_candidate(
    graph: &Graph,
    adjacent: &[Vec<Neighbor>],
    positions: &[[f64; 3]],
    index: usize,
) -> bool {
    let atom = &graph.atoms[index];
    // Main-group centres that support tetrahedral winding. Metal
    // coordination geometry is outside this calculation-output inference.
    if !matches!(atom.atomic_number, 5..=7 | 14..=16 | 32..=34 | 50..=52 | 82) {
        return false;
    }
    let neighbors = &adjacent[index];
    if !matches!(neighbors.len(), 3 | 4)
        || !distinct_terminal_ligands(graph, adjacent, neighbors.iter().copied())
    {
        return false;
    }
    let point = |neighbor: Neighbor| positions[neighbor.atom];
    let center = positions[index];
    match *neighbors.as_slice() {
        [a, b, c, d] => {
            let [a, b, c, d] = [a, b, c, d].map(point);
            let vectors =
                [a, b, c, d].map(|p| std::array::from_fn::<_, 3, _>(|i| p[i] - center[i]));
            let lengths = vectors.map(|v| v.iter().map(|x| x * x).sum::<f64>().sqrt());
            let scale = lengths.into_iter().fold(0.0_f64, f64::max);
            // Reject flat ligand tetrahedra, and nearly opposite ligands
            // (seesaws, square planes) with the spatial stereo cutoff. The
            // centre must lie inside its ligand tetrahedron: at an inverted
            // centre (a [1.1.1]propellane bridgehead) the winding read from
            // the centre depends on the file's atom order.
            let total = signed_volume(a, [b, c, d]);
            total.abs() > 0.1 * scale.powi(3)
                && [
                    signed_volume(center, [b, c, d]),
                    signed_volume(a, [center, c, d]),
                    signed_volume(a, [b, center, d]),
                    signed_volume(a, [b, c, center]),
                ]
                .iter()
                .all(|part| part * total > 0.)
                && !(0..4).any(|i| {
                    (0..i).any(|j| {
                        let dot: f64 = (0..3).map(|k| vectors[i][k] * vectors[j][k]).sum();
                        dot < -0.9 * lengths[i] * lengths[j]
                    })
                })
        }
        [a, b, c] => {
            (!atom.no_implicit
                || atom.explicit_hydrogens == 1
                || matches!(atom.atomic_number, 16 | 34))
                && signed_volume(center, [a, b, c].map(point)).abs() > 0.1
        }
        _ => false,
    }
}

fn alkene_candidate(graph: &Graph, adjacent: &[Vec<Neighbor>], index: usize) -> bool {
    let bond = &graph.bonds[index];
    bond.order == 2
        && [bond.a, bond.b].into_iter().all(|atom| {
            matches!(adjacent[atom].len(), 2 | 3)
                && distinct_terminal_ligands(
                    graph,
                    adjacent,
                    adjacent[atom].iter().copied().filter(|n| n.bond != index),
                )
        })
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[derive(PartialEq, Eq)]
pub(crate) struct MappedStereo {
    centers: Vec<u8>,
    bonds: Vec<(usize, usize, u8)>,
}

/// Compare windings and double-bond stereo in the fixed atom order of an IRC.
#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
pub(crate) fn mapped_stereo(frame: &Frame) -> Option<MappedStereo> {
    let (doc, _) = drawing(frame).ok()?;
    if doc.atoms.len() != frame.numbers.len()
        || doc
            .models
            .first()?
            .frame_sources()
            .into_iter()
            .ne(doc.atoms.iter().map(|a| Some(a.id)))
    {
        return None;
    }
    let mut graph = document::drawing_graph(&doc).ok()?;
    for bond in &mut graph.bonds {
        if bond.a > bond.b {
            std::mem::swap(&mut bond.a, &mut bond.b)
        }
    }
    graph.bonds.sort_unstable_by_key(|b| (b.a, b.b));
    let stereo = perceive(&graph, &frame.positions_angstrom).metadata;
    Some(MappedStereo {
        centers: stereo.atoms.into_iter().map(|a| a.chiral_tag).collect(),
        bonds: graph
            .bonds
            .iter()
            .zip(stereo.bonds)
            .filter(|(_, s)| s.stereo != 0)
            .map(|(b, s)| (b.a, b.b, s.stereo))
            .collect(),
    })
}

pub fn perceive(graph: &Graph, positions: &[[f64; 3]]) -> BondGeometry {
    let mut result = BondGeometry {
        metadata: Metadata::unspecified(graph),
        directions: vec![Direction::None; graph.bonds.len()],
    };
    if positions.len() != graph.atoms.len() {
        return result;
    }
    let adjacent = adjacency(graph);
    let tetrahedral: Vec<_> = (0..graph.atoms.len())
        .map(|i| tetrahedral_candidate(graph, &adjacent, positions, i))
        .collect();
    let alkenes: Vec<_> = (0..graph.bonds.len())
        .map(|i| alkene_candidate(graph, &adjacent, i))
        .collect();
    if !tetrahedral.iter().chain(&alkenes).any(|&eligible| eligible) {
        return result;
    }

    let mut local_index = vec![0; graph.atoms.len()];
    for component in components(graph, &adjacent) {
        let has_tetrahedral = component.atoms.iter().any(|&i| tetrahedral[i]);
        let has_alkene = component.bonds.iter().any(|&i| alkenes[i]);
        if !has_tetrahedral && !has_alkene {
            continue;
        }
        for (local, &global) in component.atoms.iter().enumerate() {
            local_index[global] = local;
        }
        let local = Graph {
            atoms: component
                .atoms
                .iter()
                .map(|&i| graph.atoms[i].clone())
                .collect(),
            bonds: component
                .bonds
                .iter()
                .map(|&i| {
                    let mut bond = graph.bonds[i].clone();
                    bond.a = local_index[bond.a];
                    bond.b = local_index[bond.b];
                    bond
                })
                .collect(),
        };
        let conformer = Conformer {
            positions: component
                .atoms
                .iter()
                .map(|&i| {
                    let [x, y, z] = positions[i];
                    Point3 { x, y, z }
                })
                .collect(),
            is_3d: true,
        };
        let candidates = component.atoms.iter().map(|&i| tetrahedral[i]);
        let Some(stereo) =
            perceive_component(&local, conformer, candidates, has_tetrahedral, has_alkene)
        else {
            continue;
        };
        for (i, atom) in component.atoms.iter().zip(stereo.metadata.atoms) {
            result.metadata.atoms[*i] = atom;
        }
        for ((&i, mut bond), direction) in component
            .bonds
            .iter()
            .zip(stereo.metadata.bonds)
            .zip(stereo.directions)
        {
            let Some(controls) = bond
                .stereo_atoms
                .iter()
                .map(|&atom| component.atoms.get(atom).copied())
                .collect::<Option<Vec<_>>>()
            else {
                continue;
            };
            bond.stereo_atoms = controls;
            result.metadata.bonds[i] = bond;
            result.directions[i] = direction;
        }
    }
    result
}

/// Use the spatial and bond-geometry passes from 3D molfile import on one
/// fragment. Unsupported valences in another fragment cannot affect this one.
fn perceive_component(
    graph: &Graph,
    conformer: Conformer,
    candidates: impl Iterator<Item = bool>,
    has_tetrahedral: bool,
    has_alkene: bool,
) -> Option<BondGeometry> {
    let mut metadata = Metadata::unspecified(graph);
    let directions = vec![Direction::None; graph.bonds.len()];
    if has_tetrahedral {
        let spatial = stereo::from_3d(
            graph,
            &metadata,
            &directions,
            Some(&conformer),
            &SpatialAnnotations {
                non_explicit: vec![None; graph.atoms.len()],
                done: None,
            },
            SpatialOptions {
                allow_nontetrahedral: false,
                ..SpatialOptions::default()
            },
        )
        .ok()?;
        metadata = spatial.metadata;
        for (atom, eligible) in metadata.atoms.iter_mut().zip(candidates) {
            if !eligible {
                atom.chiral_tag = 0;
            }
        }
        if !has_alkene && metadata.atoms.iter().all(|a| a.chiral_tag == 0) {
            return None;
        }
    }
    let clean = sanitize::sanitize(graph, &metadata, &directions).ok()?;
    let geometry = if has_alkene {
        stereo::detect_bond_stereo(
            &clean.graph,
            &clean.metadata,
            &clean.directions,
            Some(&conformer.positions),
            &clean.rings,
        )
        .ok()?
    } else {
        BondGeometry {
            metadata: clean.metadata,
            directions: clean.directions,
        }
    };
    let state = perception::perceive(
        &perception::State {
            properties: perception::Properties::unspecified(&clean.graph),
            graph: clean.graph,
            metadata: geometry.metadata,
            directions: geometry.directions,
            valences: clean.valences,
            conjugated: clean.conjugated,
            hybridizations: clean.hybridizations,
            rings: perception::RingCache {
                kind: perception::RingKind::Symmetric,
                atoms: clean.rings,
            },
            conformer: Some(conformer),
        },
        perception::Options {
            clean: true,
            force: true,
            flag_possible: false,
        },
    )
    .ok()?;
    Some(BondGeometry {
        metadata: state.metadata,
        directions: state.directions,
    })
}

/// Preserve the folded graph's winding and double-bond controls by drawing ID.
/// Seed ordinary stereo marks so 2D cleanup can adjust them to its new layout.
pub fn draw(doc: &mut Document, graph: &Graph, metadata: &Metadata) {
    if doc.atoms.len() != graph.atoms.len() || doc.bonds.len() != graph.bonds.len() {
        return;
    }
    let ids: Vec<_> = doc.atoms.iter().map(|atom| atom.id).collect();
    for (bond, metadata) in doc.bonds.iter_mut().zip(&metadata.bonds) {
        if let (2, &[a, b]) = (bond.order, metadata.stereo_atoms.as_slice())
            && let (Some(&a), Some(&b)) = (ids.get(a), ids.get(b))
        {
            bond.stereo = match metadata.stereo {
                2 => Some("z"),
                3 => Some("e"),
                4 => Some("cis"),
                5 => Some("trans"),
                _ => None,
            }
            .map(str::to_owned);
            if bond.stereo.is_some() {
                bond.stereo_atoms = vec![a, b];
                bond.stereo_authoritative = true;
            }
        }
    }
    if !metadata.atoms.iter().any(|a| matches!(a.chiral_tag, 1 | 2)) {
        return;
    }
    let adjacent = adjacency(graph);
    for (i, (atom, meta)) in doc.atoms.iter_mut().zip(&metadata.atoms).enumerate() {
        if matches!(meta.chiral_tag, 1 | 2) {
            atom.stereo = Some(AtomStereo {
                winding: if meta.chiral_tag == 1 { "cw" } else { "ccw" }.into(),
                neighbors: adjacent[i].iter().map(|n| ids[n.atom]).collect(),
            });
        }
    }
    for component in components(graph, &adjacent) {
        if component
            .atoms
            .iter()
            .any(|&i| doc.atoms[i].stereo.is_some())
        {
            draw_component_wedges(doc, &component);
        }
    }
}

fn draw_component_wedges(doc: &mut Document, component: &Component) {
    let fragment = Document {
        atoms: component
            .atoms
            .iter()
            .map(|&i| doc.atoms[i].clone())
            .collect(),
        bonds: component
            .bonds
            .iter()
            .map(|&i| doc.bonds[i].clone())
            .collect(),
        ..Document::default()
    };
    let Ok(molecule) = document::prepare(&fragment) else {
        return;
    };
    let state = molecule.state;
    let Ok(wedged) = wedging::wedge_molecule(
        &wedging::WedgeState {
            graph: state.graph,
            metadata: state.metadata,
            directions: state.directions,
            rings: state.rings,
        },
        &wedging::WedgeProperties {
            valences: state.valences,
            attachment_points: vec![false; molecule.ids.len()],
        },
        state.conformer.as_ref(),
        doc.drawing_style.two_wedge_stereocentres,
    ) else {
        return;
    };
    for ((&i, wedged), direction) in component
        .bonds
        .iter()
        .zip(wedged.graph.bonds)
        .zip(wedged.directions)
    {
        let display = match direction {
            Direction::Wedge => "wedge",
            Direction::Hash => "hash",
            _ => continue,
        };
        let bond = &mut doc.bonds[i];
        if bond.order == 1
            && let (Some(&a), Some(&b)) = (molecule.ids.get(wedged.a), molecule.ids.get(wedged.b))
        {
            bond.a = a;
            bond.b = b;
            bond.display = display.into();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chemistry::graph::{Atom, Bond};

    fn atom(atomic_number: u8) -> Atom {
        Atom {
            atomic_number,
            no_implicit: true,
            ..Atom::default()
        }
    }

    fn single(a: usize, b: usize) -> Bond {
        Bond {
            a,
            b,
            order: 1,
            aromatic: false,
        }
    }

    #[test]
    fn tetrahedral_prefilter_checks_both_the_element_and_the_ligand_volume() {
        let mut graph = Graph {
            atoms: [6, 9, 17, 35, 53].map(atom).to_vec(),
            bonds: (1..5).map(|i| single(0, i)).collect(),
        };
        let adjacent = adjacency(&graph);
        // The centre lies inside a shallow ligand tetrahedron and no two
        // ligands are nearly opposite: only the ligand volume rejects it.
        let near_planar = [
            [0.0, 0.0, 0.0],
            [1.5, 0.0, 0.0],
            [0.5, 1.4, 0.0],
            [-1.2, 0.9, -0.045],
            [-1.2, -0.9, 0.025],
        ];
        let tetrahedral = [
            [0.0, 0.0, 0.0],
            [1.0, 1.0, 1.0],
            [1.0, -1.0, -1.0],
            [-1.0, 1.0, -1.0],
            [-1.0, -1.0, 1.0],
        ];
        assert!(!tetrahedral_candidate(&graph, &adjacent, &near_planar, 0));
        assert!(tetrahedral_candidate(&graph, &adjacent, &tetrahedral, 0));
        graph.atoms[0].atomic_number = 78;
        assert!(!tetrahedral_candidate(&graph, &adjacent, &tetrahedral, 0));
    }

    #[test]
    fn terminal_hydrogens_rule_out_ordinary_alkane_centres_before_perception() {
        let carbons = 660;
        let mut graph = Graph {
            atoms: vec![atom(6); carbons],
            bonds: (1..carbons).map(|i| single(i - 1, i)).collect(),
        };
        let mut positions: Vec<_> = (0..carbons)
            .map(|i| [i as f64, (i % 2) as f64, 0.0])
            .collect();
        for center in 0..carbons {
            let [x, y, _] = positions[center];
            // Away from both carbon neighbours, so each centre is tetrahedral.
            let away = if y == 0.0 { -0.6 } else { 0.6 };
            for z in [-1.0, 1.0] {
                graph.bonds.push(single(center, graph.atoms.len()));
                graph.atoms.push(atom(1));
                positions.push([x, y + away, z]);
            }
        }
        for (center, direction) in [(0, -1.0), (carbons - 1, 1.0)] {
            let [x, y, _] = positions[center];
            graph.bonds.push(single(center, graph.atoms.len()));
            graph.atoms.push(atom(1));
            positions.push([x + direction, y, 0.0]);
        }
        let adjacent = adjacency(&graph);
        assert!(
            (0..graph.atoms.len())
                .all(|i| !tetrahedral_candidate(&graph, &adjacent, &positions, i))
        );
        // A deuterated branch still needs ranking, even though the two
        // hydrogen ligands have the same element.
        graph.atoms[carbons + 4].isotope = 2;
        assert!(tetrahedral_candidate(&graph, &adjacent, &positions, 2));
    }
}
