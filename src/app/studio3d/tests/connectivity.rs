use super::super::structure::{CoordMoveMode, ImageBond, SmartSelectKind};
use super::{Lattice, Structure};
use reshiki::document::{Document, Point};
use reshiki::models3d::{Crossing, ForceField, Model3d, Placed};

fn imported_ligand() -> Structure {
    let mut doc = Document::default();
    let atoms = [("Fe", 7.), ("C", 9.), ("C", 0.5), ("C", 2.)].map(|(element, x)| Placed {
        id: doc.add_atom(element, Point::new(x, 0.)),
        xyz: [x, 0., 0.],
    });
    doc.add_bond(atoms[0].id, atoms[1].id, 1, "plain");
    doc.add_bond(atoms[2].id, atoms[3].id, 1, "plain");
    let lattice = Lattice::from_parameters(10., 10., 10., 90., 90., 90.).unwrap();
    let cell = lattice.to_cell(vec![Crossing {
        order: 1,
        a: atoms[1].id,
        b: atoms[2].id,
        image: [1, 0, 0],
    }]);
    let model = Model3d::new(&doc, atoms.into(), vec![], ForceField::Mmff94s).with_cell(
        &doc,
        Some(cell),
        vec![],
    );
    doc.models.push(model);
    Structure::from_document_model(&doc, 0).unwrap()
}

#[test]
fn imported_image_connects_selections_and_group_edits() {
    use SmartSelectKind::{Group, Ligand, Molecule, Ring};
    let mut s = imported_ligand();
    assert_eq!(s.smart_select(&[0], Molecule).unwrap().0, [0, 1, 2, 3]);
    assert_eq!(s.smart_select(&[0, 1], Group).unwrap().0, [1, 2, 3]);
    assert_eq!(s.smart_select(&[0], Ligand).unwrap().0, [1, 2, 3]);

    assert!(s.set_bond_length_with_modes(0, 1, 2.5, CoordMoveMode::Fixed, CoordMoveMode::Group));
    assert!((s.atoms[2].xyz[0] - 1.).abs() < 1e-9);
    assert!((s.atoms[3].xyz[0] - 2.5).abs() < 1e-9);
    s.atoms[3].frozen = true;
    assert!(!s.set_bond_length_with_modes(0, 1, 2., CoordMoveMode::Fixed, CoordMoveMode::Group));

    s.crossings.as_mut().unwrap().push(ImageBond {
        order: 1,
        a: 1,
        b: 3,
        image: [1, 0, 0],
    });
    assert_eq!(s.smart_select(&[1], Ring).unwrap().0, [1, 2, 3]);
}

#[test]
fn duplicate_preserves_each_internal_image_in_reverse_selection_order() {
    let mut s = imported_ligand();
    s.crossings.as_mut().unwrap().extend([
        ImageBond {
            order: 1,
            a: 1,
            b: 2,
            image: [1, 1, 0],
        },
        ImageBond {
            order: 1,
            a: 1,
            b: 1,
            image: [0, 0, 1],
        },
        ImageBond {
            order: 1,
            a: 1,
            b: 3,
            image: [1, 0, 0],
        },
    ]);
    assert_eq!(s.duplicate_atoms(&[2, 1], [0., 2., 0.]), [4, 5]);
    assert_eq!(s.adjacency()[5], [4]);
    assert_eq!(
        s.smart_select(&[4], SmartSelectKind::Molecule).unwrap().0,
        [4, 5]
    );
    let (_, images) = s.drawing_bonds(s.cell, |_, atom| atom.xyz, |i| Some(i as u64 + 1));
    assert_eq!(images.len(), 7);
    for image in [[-1, 0, 0], [-1, -1, 0]] {
        assert!(images.contains(&Crossing {
            order: 1,
            a: 5,
            b: 6,
            image
        }));
    }
    assert!(images.contains(&Crossing {
        order: 1,
        a: 6,
        b: 6,
        image: [0, 0, 1]
    }));
}
