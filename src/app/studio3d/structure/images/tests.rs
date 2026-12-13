use super::super::InternalConstraint;
use super::*;

#[test]
fn isolation_unwraps_the_selected_component_and_preserves_its_chemistry() {
    let mut crystal = Structure::empty();
    let water = crystal.add_atom("O", [5.; 3], None);
    crystal.add_atom("H", [4., 5., 5.], Some(water));
    crystal.add_atom("H", [5., 6., 5.], Some(water));
    let metal = crystal.add_atom("Ru", [0.; 3], None);
    let donor = crystal.add_atom("N", [2., 8., 0.], None);
    crystal.atoms[donor].isotope = Some(15);
    crystal.atoms[donor].source = Some(12);
    crystal.atoms[metal].charge = 2;
    crystal.constraints.push(InternalConstraint {
        atoms: vec![metal, donor],
        scan: None,
    });
    let cell = Lattice {
        vectors: [[10., 0., 0.], [2., 10., 0.], [0., 0., 10.]],
    };
    crystal.cell = Some(cell);
    crystal.crossings = Some(vec![ImageBond {
        a: donor,
        b: metal,
        order: reshiki::bonds::DATIVE,
        image: [0, 1, 0],
    }]);
    let before = crystal.clone();
    let isolated = crystal.isolated_molecule(None).unwrap();
    assert_eq!(isolated.atoms.len(), 2);
    assert_eq!(isolated.atoms[0].charge, 2);
    assert_eq!(isolated.atoms[1].isotope, Some(15));
    assert_eq!(isolated.atoms[1].source, None);
    assert_eq!(
        sub3(isolated.atoms[0].xyz, isolated.atoms[1].xyz),
        [0., 2., 0.]
    );
    assert_eq!(
        isolated.bonds,
        [Bond3 {
            a: 1,
            b: 0,
            order: reshiki::bonds::DATIVE
        }]
    );
    assert_eq!(isolated.constraints[0].atoms, [0, 1]);
    assert!(isolated.cell.is_none() && isolated.crossings.is_none());
    let solvent = crystal.isolated_molecule(Some(water)).unwrap();
    assert_eq!(solvent.atoms.len(), 3);
    assert!(solvent.constraints.is_empty());
    assert_eq!(crystal, before);
}

#[test]
fn isolation_refuses_periodic_networks_and_keeps_finite_guests() {
    let mut crystal = Structure::empty();
    let a = crystal.add_atom("C", [0.; 3], None);
    let b = crystal.add_atom("C", [1.4, 0., 0.], Some(a));
    crystal.cell = Lattice::from_parameters(2.8, 10., 10., 90., 90., 90.);
    crystal.crossings = Some(vec![ImageBond {
        a,
        b,
        image: [-1, 0, 0],
        order: 1,
    }]);
    assert!(crystal.isolated_molecule(None).is_err());
    crystal.add_atom("He", [0., 5., 5.], None);
    assert!(crystal.isolated_molecule(Some(a)).is_err());
    assert_eq!(
        crystal.isolated_molecule(None).unwrap().atoms[0].element,
        "He"
    );
}

#[test]
fn isolation_resolves_inferred_crossings_on_the_copy_only() {
    let mut crystal = Structure::empty();
    let a = crystal.add_atom("N", [9.5, 0., 0.], None);
    let b = crystal.add_atom("N", [0.6, 0., 0.], Some(a));
    crystal.set_bond_order(a, b, 3);
    crystal.cell = Lattice::from_parameters(10., 10., 10., 90., 90., 90.);
    let isolated = crystal.isolated_molecule(Some(b)).unwrap();
    assert!((isolated.measure_distance(a, b).unwrap() - 1.1).abs() < 1e-9);
    assert_eq!(isolated.bonds, crystal.bonds);
    assert!(crystal.crossings.is_none());
}
