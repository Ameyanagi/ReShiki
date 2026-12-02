//! Match an IRC minimum to a drawn structure by connectivity and stereochemistry.
use super::*;
use crate::app::xtb::ts::{card, review::species, scheme::plan::calculation};
use reshiki::chemistry::{
    document,
    graph::{Atom, Bond, Graph},
    ranking, rings,
};
use reshiki_optimize::ts::{self, Minimum};
use std::cell::OnceCell;

#[derive(Clone, Default)]
pub(in crate::app::xtb::ts) struct Drawings(Arc<Structures>);

#[derive(Default)]
struct Structures {
    chemistry: Document,
    molecules: Vec<(Vec<u64>, Option<String>)>,
}

impl Drawings {
    pub(in crate::app::xtb::ts) fn new(doc: &Document) -> Self {
        let ids: Vec<_> = doc.atoms.iter().map(|a| a.id).collect();
        let mut excluded = reshiki::models3d::crystal::analysis_atoms(doc);
        excluded.extend(reshiki::generic::atom_references(doc));
        let molecules = reshiki::reactions::molecules(doc, &ids)
            .into_iter()
            .filter(|atoms| !atoms.iter().any(|id| excluded.contains(id)))
            .map(|atoms| {
                let label = card::compound_label(doc, &atoms)
                    .or_else(|| card::molecule_name(doc, &atoms))
                    .map(str::to_owned);
                (atoms, label)
            })
            .collect();
        Self(Arc::new(Structures {
            chemistry: Document {
                version: doc.version,
                atoms: doc.atoms.clone(),
                bonds: doc.bonds.clone(),
                abbreviations: doc.abbreviations.clone(),
                ..Default::default()
            },
            molecules,
        }))
    }
}

#[derive(Default)]
pub(in crate::app::xtb::ts) struct References<'a> {
    structures: Option<&'a Structures>,
    species: OnceCell<Vec<Candidate>>,
}

impl<'a> References<'a> {
    pub(in crate::app::xtb::ts) fn new(source: &'a Drawings) -> Self {
        Self {
            structures: Some(&source.0),
            species: OnceCell::new(),
        }
    }

    fn candidates(&self) -> &[Candidate] {
        self.species.get_or_init(|| {
            let Some(source) = self.structures else {
                return vec![];
            };
            source
                .molecules
                .iter()
                .filter_map(|(atoms, label)| {
                    Candidate::from_drawing(
                        calculation(&source.chemistry, atoms),
                        atoms,
                        label.as_deref(),
                    )
                })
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
                // Connectivity gives one atom correspondence. In a symmetric molecule
                // another correspondence can respect the drawn stereo even if this
                // one fails; in that case the minimum can remain unlabelled.
                let atoms: Option<Vec<_>> = ranks
                    .iter()
                    .map(|&rank| c.drawing_ids.get(rank).copied())
                    .collect();
                atoms.is_some_and(|atoms| {
                    science::stereo_changes(&c.drawing, &atoms, &geometry)
                        .is_ok_and(|changes| changes.is_empty())
                })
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
    fn from_drawing(drawing: Document, ids: &[u64], label: Option<&str>) -> Option<Self> {
        let prepared = document::prepare(&drawing).ok()?;
        let state = &prepared.state;
        // Relative and unsupported stereo cannot identify a drawn stereoisomer.
        if state.metadata.groups.iter().any(|group| group.kind != 0)
            || reshiki::molecule_names::unknown_atom_units(state)
                .into_iter()
                .any(|unknown| unknown)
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
            *drawing_ids.get_mut(rank)? = id;
        }
        let (charge, spin) = science::drawn_state(&drawing, *ids.first()?);
        let label = match label {
            Some(label) => label.to_owned(),
            None => species::formula(&species::prepared_counts(&prepared).ok()?),
        };
        let source = DrawnSpecies {
            baseline: science::baseline(&drawing, ids),
            atoms: ids.to_vec(),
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
    let mut ranked: Vec<_> = ranks.iter().copied().zip(graph.atoms).collect();
    ranked.sort_unstable_by_key(|(rank, _)| *rank);
    graph.atoms = ranked.into_iter().map(|(_, atom)| atom).collect();
    for bond in &mut graph.bonds {
        let (a, b) = (*ranks.get(bond.a)?, *ranks.get(bond.b)?);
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
    fn a_calculation_retains_only_species_data_after_the_document_is_dropped() {
        let mut doc = Document::default();
        let a = doc.add_atom("Cl", Point::default());
        let b = doc.add_atom("Cl", Point::new(42., 0.));
        doc.add_bond(a, b, 1, "plain");
        let doc = Arc::new(doc);
        let owner = Arc::downgrade(&doc);
        let drawings = Drawings::new(&doc);
        drop(doc);
        assert!(
            owner.upgrade().is_none(),
            "the entire document is still retained"
        );
        let refs = References::new(&drawings);
        let frame = frame(vec![17, 17], vec![[0., 0., 0.], [1.99, 0., 0.]]);
        let id = refs.identify(&frame, &minimum(&frame)).unwrap();
        assert_eq!(refs.identity(id).unwrap().atoms, [a, b]);
    }

    #[test]
    fn a_generic_species_cannot_label_a_concrete_minimum() {
        let mut doc = Document::default();
        let a = doc.add_atom("Cl", Point::default());
        let b = doc.add_atom("Cl", Point::new(42., 0.));
        doc.add_bond(a, b, 1, "plain");
        doc.generic
            .alternatives
            .push(reshiki::generic::AlternativeSite {
                atom: a,
                choices: ["Cl", "Br"]
                    .map(|symbol| reshiki::generic::Alternative::Element {
                        symbol: symbol.into(),
                        isotope: 0,
                    })
                    .into(),
                excluded: false,
            });
        let drawings = Drawings::new(&doc);
        let references = References::new(&drawings);
        let chlorine = frame(vec![17, 17], vec![[0., 0., 0.], [1.99, 0., 0.]]);
        assert_eq!(references.identify(&chlorine, &minimum(&chlorine)), None);

        let c = doc.add_atom("Cl", Point::new(0., 100.));
        let d = doc.add_atom("Cl", Point::new(42., 100.));
        doc.add_bond(c, d, 1, "plain");
        doc.contract(&[c, d], "Cl2", "").unwrap();
        let drawings = Drawings::new(&doc);
        let references = References::new(&drawings);
        let id = references.identify(&chlorine, &minimum(&chlorine)).unwrap();
        assert_eq!(references.identity(id).unwrap().atoms, [c, d]);
        assert_eq!(
            references.candidates()[id].drawing.abbreviations,
            doc.abbreviations
        );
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
        let source = Drawings::new(&doc);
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
