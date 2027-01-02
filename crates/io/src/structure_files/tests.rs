use super::*;
use crate::models3d::{self, ForceField, Hydrogen, Model3d, Placed};

fn export(doc: &Document, format: &str) -> String {
    String::from_utf8(write(doc, format).unwrap()).unwrap()
}

fn formamide() -> Document {
    let mut doc = Document::default();
    let o = doc.add_atom("O", Point::new(0., -28.));
    let c = doc.add_atom("C", Point::default());
    let n = doc.add_atom("N", Point::new(42., 28.));
    doc.add_bond(o, c, 2, "plain");
    doc.add_bond(n, c, 1, "plain");
    doc
}

#[test]
fn sdf_wraps_the_drawing_mol_record_once() {
    let mut doc = formamide();
    doc.atoms[0].isotope = 18;
    let text = export(&doc, "sdf");
    assert_eq!(
        text,
        format!("{}$$$$\n", molfile::write_document(&doc).unwrap())
    );
    assert!(text.ends_with("M  END\n$$$$\n"));
    let read = molfile::read(&text).unwrap();
    assert_eq!(read.molecule.state.graph.atoms[0].isotope, 18);
    assert_eq!(read.molecule.state.graph.bonds[0].order, 2);
}

#[test]
fn sdf_preserves_explicit_unknown_stereo_with_a_current_model() -> anyhow::Result<()> {
    fn round_trip(text: &str) -> anyhow::Result<molfile::Imported> {
        let (mut doc, molecule, _) = molfile::read(text)?.display_document()?;
        // A projected double bond can retain its chemical tag without wavy paint.
        for bond in doc.bonds.iter_mut().filter(|b| b.order == 2) {
            assert_eq!(bond.stereo.as_deref(), Some("any"));
            bond.display = "plain".into();
        }
        let atoms = molecule
            .ids
            .iter()
            .zip(&molecule.positions)
            .map(|(&id, p)| Placed {
                id,
                xyz: [p.x as f32, p.y as f32, p.z as f32],
            })
            .collect();
        doc.models
            .push(Model3d::new(&doc, atoms, vec![], ForceField::default()));
        models3d::require_version(&mut doc);
        assert!(!doc.models[0].is_stale(&doc));
        Ok(molfile::read(&export(&doc, "sdf"))?)
    }
    let alkene = round_trip(include_str!(
        "../../../../tests/fixtures/mol-import-3d/alkene-unknown-3d-v2000.mol"
    ))?;
    let state = &alkene.molecule.state;
    let double = state.graph.bonds.iter().position(|b| b.order == 2).unwrap();
    assert_eq!(state.metadata.bonds[double].stereo, 1);

    let wavy = round_trip(include_str!(
        "../../../../tests/fixtures/mol-import-3d/chiral-wavy-h-3d-v2000.mol"
    ))?;
    let metadata = &wavy.molecule.state.metadata;
    assert!(metadata.bonds.iter().any(|b| b.unknown_stereo));
    assert!(metadata.atoms.iter().all(|a| a.chiral_tag == 0));
    Ok(())
}

#[test]
fn tripos_types_cover_amides_and_aromatic_rings() {
    let text = export(&formamide(), "mol2");
    assert!(text.contains("6 5 1 0 0\nSMALL\nUSER_CHARGES"));
    assert!(text.contains("O.2 1 MOL"));
    assert!(text.contains("C.2 1 MOL"));
    assert!(text.contains("N.am 1 MOL"));
    assert!(text.contains("@<TRIPOS>BOND\n1 1 2 2\n2 3 2 am\n"));
    for size in [5, 6] {
        let mut ring = Document::default();
        let atoms: Vec<_> = (0..size)
            .map(|i| {
                let theta = i as f32 * std::f32::consts::TAU / size as f32;
                let symbol = if size == 5 && i == 0 { "N" } else { "C" };
                ring.add_atom(symbol, Point::new(42. * theta.cos(), 42. * theta.sin()))
            })
            .collect();
        for i in 0..size {
            ring.add_bond(atoms[i], atoms[(i + 1) % size], 1 + (i % 2) as u8, "plain");
        }
        let text = export(&ring, "mol2");
        assert_eq!(text.matches(" ar\n").count(), size);
        assert_eq!(text.matches(" H 1 MOL").count(), size);
        if size == 5 {
            assert!(text.contains(" N.pl3 "));
        } else {
            assert_eq!(text.matches(" C.ar ").count(), 6);
        }
    }
}

#[test]
fn pdb_has_fixed_columns_charges_and_reciprocal_bond_orders() {
    let mut doc = formamide();
    let cl = doc.add_atom("Cl", Point::new(84., 0.));
    doc.atom_mut(cl).unwrap().charge = -1;
    let text = export(&doc, "pdb");
    let atoms: Vec<_> = text.lines().filter(|l| l.starts_with("HETATM")).collect();
    assert!(atoms.iter().all(|line| line.len() == 80));
    assert_eq!(&atoms[0][12..16], " O1 ");
    assert_eq!(&atoms[2][30..54], "   1.500  -1.000   0.000");
    assert_eq!(&atoms[3][12..16], "CL4 ");
    assert_eq!(&atoms[3][76..80], "CL1-");
    assert!(text.contains("CONECT    1    2    2\nCONECT    2    1    1    3\n"));
    assert!(text.ends_with("END\n"));
    let (read, _) = crate::crystal::read("pdb", &text).unwrap();
    assert_eq!(read.atoms[3].element, "Cl");
    assert_eq!(read.atoms[3].charge, -1);
    assert!(export(&doc, "mol2").contains("Cl 1 MOL -1.0000"));
    doc.atom_mut(cl).unwrap().position.x = 300_000.;
    assert!(write(&doc, "pdb").is_err());
}

#[test]
fn all_formats_keep_3d_model_hydrogens_in_frame_order() {
    let mut doc = Document::default();
    let o = doc.add_atom("O", Point::default());
    let mut model = Model3d::new(
        &doc,
        vec![Placed {
            id: o,
            xyz: [1., 2., 3.],
        }],
        vec![
            Hydrogen {
                parent: o,
                xyz: [0., 2., 3.],
            },
            Hydrogen {
                parent: o,
                xyz: [1., 2., 4.],
            },
        ],
        ForceField::default(),
    )
    .with_cell(&doc, None, vec![]);
    model.frame_atom_order = vec![2, 0, 1];
    doc.models.push(model);
    models3d::require_version(&mut doc);
    let mol2 = export(&doc, "mol2");
    assert!(mol2.contains("1 H1 1.000000 2.000000 4.000000 H "));
    assert!(mol2.contains("2 O2 1.000000 2.000000 3.000000 O.3 "));
    assert!(mol2.contains("@<TRIPOS>BOND\n1 1 2 1\n2 2 3 1\n"));
    let pdb = export(&doc, "pdb");
    assert_eq!(
        &pdb.lines().next().unwrap()[30..54],
        "   1.000   2.000   4.000"
    );
    assert!(pdb.contains("CONECT    2    1    3\n"));
    let read = molfile::read(&export(&doc, "sdf")).unwrap();
    assert!(read.annotations.is_3d);
    assert_eq!(read.molecule.positions[0].z, 4.);
    assert_eq!(read.molecule.state.graph.atoms[1].atomic_number, 8);
    assert_eq!(read.molecule.state.graph.bonds.len(), 2);
}

#[test]
fn empty_drawings_and_smarts_cannot_be_saved_as_structures() {
    let mut query = formamide();
    query.atoms[0].smarts = Some("[#8]".into());
    for format in ["mol2", "pdb", "sdf"] {
        assert!(write(&Document::default(), format).is_err());
        assert!(write(&query, format).unwrap_err().contains("SMARTS"));
    }
}
