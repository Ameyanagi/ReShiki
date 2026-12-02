//! Optimize compatible drawn structures only when an unexpected minimum needs
//! a name and a connection. Each reference uses the arrow's method and spin.
use super::*;
use crate::app::xtb::ts::scheme::plan::{Species, molecule};
use reshiki_optimize::ts::{self, discovery::DrawnReference};
use std::cell::OnceCell;

#[derive(Clone, Default)]
pub(in crate::app::xtb::ts) struct Drawings {
    document: Arc<Document>,
    optimized: Vec<SpeciesValue>,
}

impl Drawings {
    pub(in crate::app::xtb::ts) fn new(
        document: Arc<Document>,
        optimized: Vec<SpeciesValue>,
    ) -> Self {
        Self {
            document,
            optimized,
        }
    }
}

#[derive(Default)]
pub(in crate::app::xtb::ts) struct References<'a> {
    source: Option<&'a Drawings>,
    compatible: OnceCell<Vec<Species>>,
}

impl<'a> References<'a> {
    pub(in crate::app::xtb::ts) fn new(source: &'a Drawings) -> Self {
        Self {
            source: Some(source),
            compatible: OnceCell::new(),
        }
    }

    fn species(&self, frame: &Frame) -> &[Species] {
        self.compatible.get_or_init(|| {
            let Some(source) = self.source else {
                return vec![];
            };
            let doc = &source.document;
            let mut counts = BTreeMap::new();
            for (i, z) in frame.numbers.iter().enumerate() {
                *counts
                    .entry((*z, frame.isotopes.get(i).copied().unwrap_or(0)))
                    .or_default() += 1;
            }
            let ids: Vec<_> = doc.atoms.iter().map(|atom| atom.id).collect();
            reshiki::reactions::molecules(doc, &ids)
                .into_iter()
                .filter_map(|ids| molecule(doc, &ids).ok())
                .filter(|species| species.compatible(&counts, frame))
                .collect()
        })
    }

    pub(in crate::app::xtb::ts) fn count(&self, frame: &Frame) -> usize {
        self.species(frame).len()
    }

    pub(in crate::app::xtb::ts) fn identity(
        &self,
        index: usize,
        frame: &Frame,
    ) -> Option<DrawnSpecies> {
        let species = self.species(frame).get(index)?;
        Some(DrawnSpecies {
            atoms: species.atoms.clone(),
            label: species.label.clone(),
            baseline: science::baseline(&self.source?.document, &species.atoms),
        })
    }

    pub(in crate::app::xtb::ts) fn minimum(
        &self,
        index: usize,
        frame: &Frame,
        method: XtbMethod,
        cancel: &Cancel,
    ) -> Result<Option<DrawnReference>, ts::TsError> {
        let Some((species, source)) = self.species(frame).get(index).zip(self.source) else {
            return Ok(None);
        };
        if cancel.is_cancelled() {
            return Err(ts::TsError::Cancelled);
        }
        let cached = source
            .optimized
            .iter()
            .find(|value| {
                value.method == method
                    && value.launch.as_ref().is_some_and(|launch| {
                        launch.atoms.iter().flatten().count() == species.atoms.len()
                            && species
                                .atoms
                                .iter()
                                .all(|id| launch.atoms.contains(&Some(*id)))
                    })
            })
            .cloned()
            .or_else(|| {
                let (frame, result, launch) = transition::energy::scheme_reusable(
                    &source.document,
                    &species.atoms,
                    species.charge,
                    species.multiplicity,
                    method,
                    false,
                )?;
                check_species_stereo(&species.calculation, &launch.atoms, &frame).ok()?;
                Some(SpeciesValue {
                    species: index,
                    frame,
                    result,
                    method,
                    launch: Some(launch),
                })
            });
        let mut native = Native {
            executable: std::env::current_exe().map_err(|e| ts::TsError::Failed(e.to_string()))?,
            threads: 1,
        };
        let value = native.species(
            SpeciesJob {
                index,
                species,
                frequencies: false,
                method,
                cached,
            },
            cancel,
            &mut |_| {},
        );
        if cancel.is_cancelled() {
            return Err(ts::TsError::Cancelled);
        }
        let Ok(computed) = value else { return Ok(None) };
        let value = computed.value;
        let Some(launch) = &value.launch else {
            return Ok(None);
        };
        let bonds: Vec<_> = species
            .calculation
            .bonds
            .iter()
            .filter(|bond| bond.order > 0)
            .map(|bond| (bond.a, bond.b))
            .collect();
        let optimized = Launch {
            frame: value.frame.clone(),
            ..launch.clone()
        };
        if job::check_drawn_bonds(&optimized, &bonds).is_err()
            || ts::bonds(
                &launch.frame.numbers,
                &job::bohr(&launch.frame.positions_angstrom),
            )? != ts::bonds(
                &value.frame.numbers,
                &job::bohr(&value.frame.positions_angstrom),
            )?
        {
            return Ok(None);
        }
        Ok(reference_in_search_order(
            frame,
            &value.frame,
            value.result.energy_hartree,
        ))
    }
}

/// Put identical nuclei into the same slots for the search worker's Hessian.
/// Discovery then resolves permutations within each element/isotope class by
/// comparing the normalized geometries, including a proper rigid fit.
fn reference_in_search_order(
    search: &Frame,
    drawn: &Frame,
    energy: Option<f64>,
) -> Option<DrawnReference> {
    if search.charge != drawn.charge
        || search.multiplicity != drawn.multiplicity
        || search.numbers.len() != drawn.numbers.len()
    {
        return None;
    }
    let mut available = BTreeMap::<_, Vec<_>>::new();
    for (i, &z) in drawn.numbers.iter().enumerate().rev() {
        available
            .entry((z, drawn.isotopes.get(i).copied().unwrap_or(0)))
            .or_default()
            .push(i);
    }
    let coordinates: Option<Vec<_>> = search
        .numbers
        .iter()
        .enumerate()
        .map(|(i, &z)| {
            let j = available
                .get_mut(&(z, search.isotopes.get(i).copied().unwrap_or(0)))?
                .pop()?;
            drawn.positions_angstrom.get(j).copied()
        })
        .collect();
    Some(DrawnReference {
        minimum: ts::Minimum {
            positions: job::bohr(&coordinates?),
            energy: energy?,
        },
        isotopes: search.isotopes.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use reshiki::document::Point;

    fn frame(numbers: &[u8]) -> Frame {
        Frame {
            numbers: numbers.to_vec(),
            isotopes: vec![],
            charge: 0,
            multiplicity: 1,
            positions_angstrom: (0..numbers.len()).map(|i| [i as f64, 0., 0.]).collect(),
            masses_amu: vec![],
            drawing_atoms: vec![],
        }
    }

    #[test]
    fn candidate_list_includes_another_arrows_product_and_a_separate_drawn_structure() {
        let (mut document, plan) = Plan::example();
        let ethane = plan.steps[1].products[0].species;
        let atoms = plan.species[ethane].atoms.clone();
        let a = document.add_atom("C", Point::new(90., 300.));
        let b = document.add_atom("C", Point::new(125., 300.));
        document.add_bond(a, b, 1, "plain");
        let source = Drawings::new(Arc::new(document), vec![]);
        let refs = References::new(&source);
        let frame = frame(&[6, 6, 1, 1, 1, 1, 1, 1]);
        let ids: Vec<_> = (0..refs.count(&frame))
            .map(|i| refs.identity(i, &frame).unwrap().atoms)
            .collect();
        assert_eq!(ids, [atoms, vec![a, b]]);
    }

    #[test]
    fn atom_order_preserves_isotopes_and_rejects_a_different_electronic_state() {
        let mut target = frame(&[1, 8, 1]);
        target.isotopes = vec![2, 0, 0];
        let mut source = frame(&[8, 1, 1]);
        source.isotopes = vec![0, 0, 2];
        let mapped = reference_in_search_order(&target, &source, Some(-1.)).unwrap();
        assert_eq!(
            mapped.minimum.positions,
            job::bohr(&[[2., 0., 0.], [0., 0., 0.], [1., 0., 0.]])
        );
        source.charge = 1;
        assert!(reference_in_search_order(&target, &source, Some(-1.)).is_none());
        source.charge = 0;
        source.multiplicity = 3;
        assert!(reference_in_search_order(&target, &source, Some(-1.)).is_none());
        source.multiplicity = 1;
        source.isotopes.clear();
        assert!(reference_in_search_order(&target, &source, Some(-1.)).is_none());
    }
}
