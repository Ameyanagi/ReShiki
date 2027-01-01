//! Build a single molecular frame inside the disposable calculation worker.
use reshiki_io::geometry::{
    Conformer, ForceField, Mode, ModelGeneration, Optimized, Point3, Prepared,
};
use reshiki_model::{
    chemistry::{RDKIT_VERSION, depict, document as molecular, smiles},
    document::Document,
    molecule_names, science,
};
use reshiki_qcdata::Frame;
use std::sync::Arc;

fn check_size(count: usize, limit: usize) -> Result<(), String> {
    if count > limit {
        return Err(format!(
            "Browser xTB supports at most {limit} atoms including hydrogens"
        ));
    }
    Ok(())
}

pub(super) fn from_smiles(smiles: &str, limit: usize) -> Result<Frame, String> {
    let prepared = smiles::prepare(smiles.trim()).map_err(|e| e.to_string())?;
    let count = prepared.state.graph.atoms.len();
    if count == 0 {
        return Err("Enter a molecular SMILES".into());
    }
    check_size(count, limit)?;
    // Give wedge assignment real 2D coordinates, then use the editor's 3D path.
    let ranks = prepared
        .state
        .properties
        .atoms
        .iter()
        .map(|a| a.cip_rank)
        .collect::<Vec<_>>();
    let layout = depict::compute(&prepared.state, &ranks, None, Default::default())
        .map_err(|e| e.to_string())?;
    let mut molecule = molecular::Molecule {
        rdkit_version: RDKIT_VERSION,
        ids: (1..=count as u64).collect(),
        positions: Vec::new(),
        state: prepared.state,
    };
    molecule.set_conformer(layout);
    let drawing = molecular::for_import(&molecule, false, &prepared.dummy_labels)
        .map_err(|e| e.to_string())?;
    let labels = drawing.labels().map_err(|e| e.to_string())?;
    frame(drawing.finish(labels).map_err(|e| e.to_string())?, limit)
}

pub(super) fn from_drawing(rsk: &str, limit: usize) -> Result<Frame, String> {
    frame(Document::from_json(rsk.as_bytes())?, limit)
}

fn frame(mut doc: Document, limit: usize) -> Result<Frame, String> {
    let atom = doc.atoms.first().ok_or("Draw a molecule first")?.id;
    check_size(doc.atoms.len(), limit)?;
    if !doc.reactions.is_empty() || molecule_names::component(&doc, atom).len() != doc.atoms.len() {
        return Err("Browser xTB needs one connected molecule".into());
    }
    let (charge, multiplicity) = science::drawn_state(&doc, atom);
    // Update a stale generated model in this snapshot with the same force
    // field and conformer seed that the panel would use.
    let generation = match doc.models.as_slice() {
        [] => Some(ModelGeneration::default()),
        [_] => ModelGeneration::for_model(&doc, 0, false),
        _ => return Err("Browser xTB needs a single 3D model".into()),
    };
    if let Some(generation) = generation {
        let prepared = Prepared::starting(&doc, &[], Mode::Strict)
            .map_err(|e| e.to_string())?
            .without_retained_depth();
        let state = &prepared.molecule().state;
        let hydrogens = state
            .graph
            .atoms
            .iter()
            .zip(&state.valences)
            .map(|(atom, valence)| {
                usize::from(atom.explicit_hydrogens)
                    + if atom.no_implicit {
                        0
                    } else {
                        valence.implicit_hydrogens as usize
                    }
            })
            .sum::<usize>();
        // Radical caps are removed before the molecule reaches xTB.
        let caps = prepared
            .radicals()
            .iter()
            .map(|r| usize::from(r.electrons))
            .sum::<usize>();
        check_size(prepared.ids().len() + hydrogens - caps, limit)?;
        // Match the panel's starting geometry. An ensemble search seeds
        // embeddings differently and can converge to a different rotamer.
        let request = prepared
            .generation_request(generation.force_field, generation.seed)
            .map_err(|e| e.to_string())?;
        let result = reshiki_geometry::solve(&request)?;
        // The solver returns the lowest-energy valid conformer. The editor's
        // conversion removes temporary radical caps and preserves parent IDs.
        let optimized = Optimized {
            conformer: Conformer {
                positions: result
                    .coordinates
                    .into_iter()
                    .map(|[x, y, z]| Point3 { x, y, z })
                    .collect(),
                original_atom_count: result.original_count,
                hydrogen_parents: result.hydrogen_parents,
            },
            force_field: match result.field {
                reshiki_geometry::ForceField::MMFF94 => ForceField::Mmff94,
                reshiki_geometry::ForceField::MMFF94s => ForceField::Mmff94s,
                reshiki_geometry::ForceField::UFF => ForceField::Uff,
            },
            initial_energy: result.initial_energy,
            energy: result.energy,
            converged: result.converged,
            iterations: request.max_iterations,
            gradient: None,
            ensemble: vec![],
            diagnostics: result.diagnostics,
            approximations: result.approximations,
        };
        let mut model = prepared.model(&optimized).map_err(|e| e.to_string())?;
        if let [old] = doc.models.as_slice() {
            reshiki_model::models3d::align_conformer(&mut model, old, &old.linked_ids(&doc));
        }
        doc.models = vec![model];
    } else if let [model] = doc.models.as_slice() {
        check_size(model.atoms.len() + model.hydrogens.len(), limit)?;
    }
    // Match desktop atom order, isotope and spin checks, and full precision
    // coordinates from any previous optimization still shown by the model.
    let launch = science::launch(&doc, atom, charge, multiplicity).map_err(|e| e.to_string())?;
    let mut frame = Arc::unwrap_or_clone(launch.frame);
    frame.drawing_atoms = launch.atoms;
    Ok(frame)
}

#[cfg(test)]
mod tests {
    use super::*;
    use reshiki_model::{
        document::Point,
        models3d::{self, Hydrogen, Model3d, Placed},
    };
    use reshiki_xtb_worker::browser::{MAX_ATOMS, MAX_HESSIAN_ATOMS};

    #[test]
    fn smiles_adds_hydrogens_and_preserves_electronic_state() {
        let ion = from_smiles("[NH4+]", MAX_ATOMS).unwrap();
        assert_eq!(ion.numbers, [7, 1, 1, 1, 1]);
        assert_eq!((ion.charge, ion.multiplicity), (1, 1));
        let radical = from_smiles("[CH3]", 4).unwrap();
        assert_eq!(radical.numbers, [6, 1, 1, 1]);
        assert_eq!((radical.charge, radical.multiplicity), (0, 2));
    }

    #[test]
    fn refuses_mixtures_and_counts_implicit_hydrogens_before_embedding() {
        assert!(
            from_smiles("CC.O", MAX_ATOMS)
                .unwrap_err()
                .contains("one connected molecule")
        );
        assert!(
            from_smiles(&"C".repeat(13), MAX_HESSIAN_ATOMS)
                .unwrap_err()
                .contains("40 atoms including hydrogens")
        );
        assert!(
            from_smiles(&"C".repeat(MAX_ATOMS / 3 + 1), MAX_ATOMS)
                .unwrap_err()
                .contains("including hydrogens")
        );
    }

    #[test]
    fn drawing_keeps_saved_coordinates_until_the_molecule_changes() {
        let mut doc = Document::default();
        let id = doc.add_atom("O", Point::default());
        let model = Model3d::new(
            &doc,
            vec![Placed {
                id,
                xyz: [3., 1., 0.],
            }],
            vec![
                Hydrogen {
                    parent: id,
                    xyz: [3., 1., 1.],
                },
                Hydrogen {
                    parent: id,
                    xyz: [3., 2., -0.25],
                },
            ],
            models3d::ForceField::Mmff94s,
        );
        doc.models.push(model);
        let frame = from_drawing(
            &String::from_utf8(doc.file_json().unwrap()).unwrap(),
            MAX_ATOMS,
        )
        .unwrap();
        assert_eq!(frame.numbers, [8, 1, 1]);
        assert_eq!(
            frame.positions_angstrom,
            [[3., 1., 0.], [3., 1., 1.], [3., 2., -0.25]]
        );
        assert_eq!(frame.drawing_atoms, [Some(id), None, None]);

        // Add a carbon to the drawing. The saved water model is still linked
        // to the oxygen, but the next snapshot should calculate methanol.
        let carbon = doc.add_atom("C", Point::new(42., 0.));
        doc.add_bond(id, carbon, 1, "plain");
        let seed = 6_395_278;
        doc.models[0].force_field = models3d::ForceField::Uff;
        doc.models[0].seed = seed;
        let edited = String::from_utf8(doc.file_json().unwrap()).unwrap();
        let frame = from_drawing(&edited, MAX_ATOMS).unwrap();
        assert_eq!(frame.numbers, [8, 6, 1, 1, 1, 1]);
        doc.models.clear();
        let request = Prepared::starting(&doc, &[], Mode::Strict)
            .unwrap()
            .without_retained_depth()
            .generation_request(ForceField::Uff, seed)
            .unwrap();
        let expected = reshiki_geometry::solve(&request).unwrap();
        // The oxygen is the only shared atom, so alignment translates the
        // generated conformer back to its original oxygen position.
        assert_eq!(frame.positions_angstrom[0], [3., 1., 0.]);
        let origin = expected.coordinates[0];
        for (actual, xyz) in frame.positions_angstrom.iter().zip(expected.coordinates) {
            for axis in 0..3 {
                let offset = actual[axis] - frame.positions_angstrom[0][axis];
                assert!((offset - (xyz[axis] - origin[axis])).abs() < 1e-6);
            }
        }
        assert!(
            from_drawing(&edited, 5)
                .unwrap_err()
                .contains("including hydrogens")
        );
    }
}
