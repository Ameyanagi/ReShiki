use super::*;

#[test]
fn selecting_both_transition_state_arrows_counts_one_step_in_a_path() {
    use crate::document::Point;

    let mut doc = Document::from_native_file(include_bytes!(
        "../../../tests/fixtures/transition-state-endpoints/sn2-chloride-bromomethane.rsk"
    ))
    .unwrap();
    let outer = doc.reactions.remove(0);
    let previews = reactions::Previews::new(&doc);
    doc.reactions = vec![previews.raw(19).unwrap(), previews.raw(20).unwrap()];

    // Follow the substitution with its reverse, drawn with fresh products.
    let mut arrow = doc.arrows[1].clone();
    let next = doc.next_id();
    arrow.id = next;
    arrow.start.x += 420.;
    arrow.end.x += 420.;
    doc.arrows.push(arrow);
    let carbon = doc.add_atom("C", Point::new(1190., 0.));
    let bromine = doc.add_atom("Br", Point::new(1250., 0.));
    doc.add_bond(carbon, bromine, 1, "plain");
    let chloride = doc.add_atom("Cl", Point::new(1340., 0.));
    doc.atom_mut(chloride).unwrap().charge = -1;
    let mut reaction = Reaction::new(next);
    reaction.reactants = outer.products;
    reaction.products = vec![
        Participant {
            atoms: vec![carbon, bromine],
            coefficient: 1,
        },
        Participant {
            atoms: vec![chloride],
            coefficient: 1,
        },
    ];
    doc.reactions.push(reaction);

    let path = Plan::read(&doc, &[19, 20, next]).unwrap();
    assert_eq!(path.arrows, [19, next]);
    assert_eq!(
        path.snapshot,
        Plan::read(&doc, &[20, next]).unwrap().snapshot
    );
    assert!(Plan::read(&doc, &[19, 20]).is_err());
}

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

#[test]
fn lone_scheme_arrow_adds_hydrogen_without_changing_saved_search_endpoints() {
    let input = include_str!("../../reaction_energy/tests/desktop-energy-capture.txt")
        .lines()
        .find_map(|line| line.strip_prefix("hydrogen.drawing\t"))
        .unwrap();
    let doc: Document = serde_json::from_str(input).unwrap();
    let arrow = doc.arrows[0].id;
    let scheme = Plan::balanced_single(&doc, arrow).unwrap();
    assert_eq!(scheme.steps[0].reactants.len(), 2);
    let addition = scheme.steps[0]
        .reactants
        .iter()
        .find(|term| scheme.species[term.species].atoms.is_empty())
        .unwrap();
    assert_eq!(scheme.species[addition.species].formula, "H2");
    assert_eq!(
        Plan::single(&doc, arrow).unwrap().steps[0].reactants.len(),
        1
    );
}
