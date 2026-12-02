//! Match an IRC minimum to a drawn structure by connectivity and stereochemistry.
use super::*;
use crate::app::xtb::ts::{card, review::species};
use reshiki::chemistry::{
    document,
    graph::{Atom, Bond, Graph},
    ranking, rings,
};
use reshiki_optimize::ts::{self, Minimum};
use std::cell::OnceCell;

#[derive(Clone, Default)]
pub(in crate::app::xtb::ts) struct Drawings(Arc<Document>);

impl Drawings {
    pub(in crate::app::xtb::ts) fn new(document: Arc<Document>) -> Self {
        Self(document)
    }
}

#[derive(Default)]
pub(in crate::app::xtb::ts) struct References<'a> {
    source: Option<&'a Drawings>,
    species: OnceCell<Vec<Candidate>>,
}

impl<'a> References<'a> {
    pub(in crate::app::xtb::ts) fn new(source: &'a Drawings) -> Self {
        Self {
            source: Some(source),
            ..Default::default()
        }
    }

    fn candidates(&self) -> &[Candidate] {
        self.species.get_or_init(|| {
            let Some(doc) = self.source.map(|source| &source.0) else {
                return vec![];
            };
            let ids: Vec<_> = doc.atoms.iter().map(|atom| atom.id).collect();
            reshiki::reactions::molecules(doc, &ids)
                .into_iter()
                .filter_map(|ids| Candidate::from_drawing(doc, ids))
                .collect()
        })
    }

    pub(in crate::app::xtb::ts) fn identity(&self, index: usize) -> Option<DrawnSpecies> {
        Some(self.candidates().get(index)?.source.clone())
    }

    pub(in crate::app::xtb::ts) fn identify(
        &self,
        frame: &Frame,
        minimum: &Minimum,
    ) -> Option<usize> {
        let mut candidates = self
            .candidates()
            .iter()
            .enumerate()
            .filter(|(_, c)| {
                c.charge == frame.charge
                    && c.spin == frame.multiplicity
                    && c.graph.atoms.len() == frame.numbers.len()
            })
            .peekable();
        candidates.peek()?;
        let bonds = ts::bonds(&frame.numbers, &minimum.positions).ok()?;
        let atoms = frame
            .numbers
            .iter()
            .enumerate()
            .map(|(i, &z)| nucleus(z, frame.isotopes.get(i).copied().unwrap_or(0)))
            .collect();
        let (graph, ranks) = topology(atoms, bonds)?;
        let geometry = Frame {
            positions_angstrom: minimum
                .positions
                .as_chunks::<3>()
                .0
                .iter()
                .map(|xyz| xyz.map(|v| v * reshiki_optimize::ANGSTROM_PER_BOHR))
                .collect(),
            ..frame.clone()
        };
        candidates
            .filter(|(_, c)| c.graph == graph)
            .filter(|(_, c)| {
                if c.defined_stereo == 0 {
                    return true;
                }
                let atoms: Vec<_> = ranks.iter().map(|&rank| c.drawing_ids[rank]).collect();
                science::stereo_changes(&c.drawing, &atoms, &geometry)
                    .is_ok_and(|changes| changes.is_empty())
            })
            .max_by_key(|(index, c)| (c.defined_stereo, std::cmp::Reverse(*index)))
            .map(|(index, _)| index)
    }
}

struct Candidate {
    graph: Graph,
    drawing_ids: Vec<Option<u64>>,
    drawing: Document,
    charge: i32,
    spin: u32,
    defined_stereo: usize,
    source: DrawnSpecies,
}

impl Candidate {
    fn from_drawing(doc: &Document, ids: Vec<u64>) -> Option<Self> {
        let members: BTreeSet<_> = ids.iter().copied().collect();
        let drawing = Document {
            atoms: doc
                .atoms
                .iter()
                .filter(|a| members.contains(&a.id))
                .cloned()
                .collect(),
            bonds: doc
                .bonds
                .iter()
                .filter(|b| members.contains(&b.a) && members.contains(&b.b))
                .cloned()
                .collect(),
            ..Default::default()
        };
        let prepared = document::prepare(&drawing).ok()?;
        let state = &prepared.state;
        // Relative and unsupported stereo cannot identify a drawn stereoisomer.
        if state.metadata.groups.iter().any(|group| group.kind != 0)
            || reshiki::molecule_names::unknown_atom_units(state).into_iter().any(|unknown| unknown)
            || state.metadata.atoms.iter().any(|a| a.chiral_tag > 2)
            || state
                .metadata
                .bonds
                .iter()
                .any(|b| b.unknown_stereo || matches!(b.stereo, 1 | 6 | 7))
        {
            return None;
        }
        let defined_stereo = state
            .metadata
            .atoms
            .iter()
            .filter(|a| a.chiral_tag != 0)
            .count()
            + state
                .metadata
                .bonds
                .iter()
                .filter(|b| b.stereo != 0)
                .count();
        let mut atoms: Vec<_> = state
            .graph
            .atoms
            .iter()
            .map(|a| nucleus(a.atomic_number, a.isotope))
            .collect();
        let mut bonds: Vec<_> = state
            .graph
            .bonds
            .iter()
            .filter(|b| b.order != 0)
            .map(|b| (b.a, b.b))
            .collect();
        let mut sources: Vec<_> = prepared.ids.iter().copied().map(Some).collect();
        for (i, (atom, valence)) in state.graph.atoms.iter().zip(&state.valences).enumerate() {
            for _ in 0..u32::from(atom.explicit_hydrogens) + valence.implicit_hydrogens {
                bonds.push((i, atoms.len()));
                atoms.push(nucleus(1, 0));
                sources.push(None);
            }
        }
        let (graph, ranks) = topology(atoms, bonds)?;
        let mut drawing_ids = vec![None; ranks.len()];
        for (rank, id) in ranks.into_iter().zip(sources) {
            drawing_ids[rank] = id;
        }
        let (charge, spin) = science::drawn_state(doc, *ids.first()?);
        let label = card::compound_label(doc, &ids)
            .or_else(|| card::molecule_name(doc, &ids))
            .map(str::to_owned)
            .unwrap_or_else(|| {
                species::prepared_counts(&prepared)
                    .map(|c| species::formula(&c))
                    .unwrap_or_default()
            });
        let source = DrawnSpecies {
            baseline: science::baseline(doc, &ids),
            atoms: ids,
            label,
        };
        Some(Self {
            graph,
            drawing_ids,
            drawing,
            charge,
            spin,
            defined_stereo,
            source,
        })
    }
}

fn nucleus(atomic_number: u8, isotope: u16) -> Atom {
    Atom {
        atomic_number,
        isotope,
        no_implicit: true,
        ..Default::default()
    }
}

/// Canonical ranks give a correspondence; comparing the complete ranked graph
/// verifies it. Distances in an IRC do not establish individual bond orders.
fn topology(atoms: Vec<Atom>, pairs: Vec<(usize, usize)>) -> Option<(Graph, Vec<usize>)> {
    let mut graph = Graph {
        atoms,
        bonds: pairs
            .into_iter()
            .map(|(a, b)| Bond {
                a,
                b,
                order: 1,
                aromatic: false,
            })
            .collect(),
    };
    let rings = rings::perceive(&graph, Default::default()).ok()?;
    let ranks: Vec<_> = ranking::rank(
        &graph,
        &rings.atoms,
        &ranking::Metadata::unspecified(&graph),
        Default::default(),
    )
    .ok()?
    .into_iter()
    .map(|rank| rank as usize)
    .collect();
    let mut order: Vec<_> = (0..ranks.len()).collect();
    order.sort_unstable_by_key(|&i| ranks[i]);
    graph.atoms = order.iter().map(|&i| graph.atoms[i].clone()).collect();
    for bond in &mut graph.bonds {
        let (a, b) = (ranks[bond.a], ranks[bond.b]);
        (bond.a, bond.b) = (a.min(b), a.max(b));
    }
    graph.bonds.sort_unstable_by_key(|b| (b.a, b.b));
    Some((graph, ranks))
}

#[cfg(test)]
mod tests {
    use super::*;
    use reshiki::document::{AtomStereo, Point};

    fn frame(numbers: Vec<u8>, positions_angstrom: Vec<[f64; 3]>) -> Frame {
        Frame {
            numbers,
            positions_angstrom,
            isotopes: vec![],
            masses_amu: vec![],
            drawing_atoms: vec![],
            charge: 0,
            multiplicity: 1,
        }
    }
    fn minimum(frame: &Frame) -> Minimum {
        Minimum {
            positions: job::bohr(&frame.positions_angstrom),
            energy: -1.,
        }
    }
    #[test]
    fn off_path_stereoisomers_follow_connectivity_stereo_and_isotopes_in_any_atom_order() {
        let mut doc = Document::default();
        for (row, winding) in ["cw", "ccw"].into_iter().enumerate() {
            let c = doc.add_atom("C", Point::new(0., row as f32 * 300.));
            doc.atom_mut(c).unwrap().isotope = 13;
            let mut neighbors = vec![];
            for (i, element) in ["F", "Cl", "Br", "I"].into_iter().enumerate() {
                let id = doc.add_atom(
                    element,
                    Point::new(42. * (i as f32 + 1.), row as f32 * 300. + 42.),
                );
                doc.add_bond(c, id, 1, "plain");
                neighbors.push(id);
            }
            doc.atom_mut(c).unwrap().stereo = Some(AtomStereo {
                winding: winding.into(),
                neighbors,
            });
        }
        let source = Drawings::new(Arc::new(doc));
        let refs = References::new(&source);
        let mut frame = frame(
            vec![53, 9, 6, 35, 17],
            vec![
                [1.18, -1.18, -1.18],
                [0.78, 0.78, 0.78],
                [0., 0., 0.],
                [-1.12, 1.12, -1.12],
                [-1.02, -1.02, 1.02],
            ],
        );
        frame.isotopes = vec![0, 0, 13, 0, 0];
        let original = refs.identify(&frame, &minimum(&frame)).unwrap();
        frame.positions_angstrom[0][1] -= 0.13;
        assert_eq!(refs.identify(&frame, &minimum(&frame)), Some(original));
        for xyz in &mut frame.positions_angstrom {
            xyz[0] = -xyz[0];
        }
        let mirror = refs.identify(&frame, &minimum(&frame)).unwrap();
        assert_ne!(
            original, mirror,
            "mirror images have different drawn labels"
        );
        frame.charge = 1;
        assert!(refs.identify(&frame, &minimum(&frame)).is_none());
        frame.charge = 0;
        frame.multiplicity = 3;
        assert!(refs.identify(&frame, &minimum(&frame)).is_none());
        frame.multiplicity = 1;
        frame.isotopes.clear();
        assert!(refs.identify(&frame, &minimum(&frame)).is_none());
    }
}
