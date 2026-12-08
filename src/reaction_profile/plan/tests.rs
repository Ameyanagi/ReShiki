use super::*;

#[test]
fn spectator_cancellation_counts_coefficients_and_preserves_an_excess() {
    let drawn = |species, atom, coefficient| DrawnTerm {
        species,
        atoms: vec![atom],
        coefficient,
        label: String::new(),
    };
    let mut source = Step {
        arrow: 10,
        reactants: Vec::new(),
        products: Vec::new(),
        notes: Vec::new(),
        drawn_reactants: vec![drawn(0, 1, 1), drawn(2, 3, 2)],
        drawn_products: vec![drawn(1, 2, 1), drawn(2, 4, 1)],
    };
    let no_neighbors = PathSides::default();
    let (reactants, products) = path_sides(&source, &no_neighbors, &no_neighbors).unwrap();
    assert!(reactants.contains(&vec![3]));
    assert!(!products.contains(&vec![4]));
    source.drawn_products[1].coefficient = 2;
    let (reactants, products) = path_sides(&source, &no_neighbors, &no_neighbors).unwrap();
    assert!(!reactants.contains(&vec![3]));
    assert!(!products.contains(&vec![4]));
    source.drawn_products[0].species = 0;
    let (reactants, products) = path_sides(&source, &no_neighbors, &no_neighbors).unwrap();
    assert_eq!(reactants, BTreeSet::from([vec![1], vec![3]]));
    assert_eq!(products, BTreeSet::from([vec![2], vec![4]]));
}

#[test]
fn surviving_copy_links_take_precedence_over_fully_canceled_shortcuts() {
    let drawn = |species, atom| DrawnTerm {
        species,
        atoms: vec![atom],
        coefficient: 1,
        label: String::new(),
    };
    let row = |arrow, drawn_reactants, drawn_products| Step {
        arrow,
        drawn_reactants,
        drawn_products,
        reactants: Vec::new(),
        products: Vec::new(),
        notes: Vec::new(),
    };
    let source = row(
        1,
        vec![drawn(0, 10), drawn(2, 20), drawn(3, 30)],
        vec![drawn(1, 11), drawn(2, 21), drawn(2, 22), drawn(3, 31)],
    );
    let middle = row(2, vec![drawn(2, 21)], vec![drawn(4, 40)]);
    let last = row(
        3,
        vec![drawn(4, 40), drawn(3, 31)],
        vec![drawn(5, 50), drawn(3, 32)],
    );
    assert_eq!(
        order(&[source, middle, last]).unwrap(),
        (vec![0, 1, 2], false)
    );
}

#[test]
fn fully_canceled_links_keep_matching_instances_on_both_sides() {
    let drawn = |species, atom| DrawnTerm {
        species,
        atoms: vec![atom],
        coefficient: 1,
        label: String::new(),
    };
    let row = |arrow, drawn_reactants, drawn_products| Step {
        arrow,
        drawn_reactants,
        drawn_products,
        reactants: Vec::new(),
        products: Vec::new(),
        notes: Vec::new(),
    };
    let source = row(
        1,
        vec![drawn(0, 10), drawn(2, 20), drawn(3, 30)],
        vec![drawn(1, 11), drawn(2, 21), drawn(3, 31)],
    );
    let mut target = row(
        2,
        vec![drawn(4, 40), drawn(3, 31), drawn(2, 21)],
        vec![drawn(5, 50), drawn(3, 32), drawn(2, 22)],
    );
    for _ in 0..2 {
        assert_eq!(
            order(&[source.clone(), target.clone()]).unwrap(),
            (vec![0, 1], false)
        );
        target.drawn_reactants.reverse();
    }
}

#[test]
fn every_supported_builtin_is_a_single_ready_molecule() {
    let candidates = chemistry::candidates().unwrap();
    assert_eq!(
        candidates
            .iter()
            .map(|species| species.label.as_str())
            .collect::<Vec<_>>(),
        [
            "water",
            "hydrogen chloride",
            "ammonia",
            "methanol",
            "hydrogen bromide",
            "nitrogen",
            "carbon dioxide",
            "hydrogen",
        ]
    );
    assert_eq!(
        candidates
            .iter()
            .map(|species| species.formula.as_str())
            .collect::<Vec<_>>(),
        ["H2O", "ClH", "H3N", "CH4O", "BrH", "N2", "CO2", "H2"]
    );
    for species in candidates {
        assert!(species.atoms.is_empty());
        assert!(species.instances.is_empty());
        assert_eq!((species.charge, species.multiplicity), (0, 1));
        let ids: Vec<_> = species
            .calculation
            .atoms
            .iter()
            .map(|atom| atom.id)
            .collect();
        assert_eq!(reactions::molecules(&species.calculation, &ids).len(), 1);
    }
}
