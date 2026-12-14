use super::*;
use crate::{
    document::{Arrow, Point},
    reactions::Reaction,
};

fn molecule(
    doc: &mut Document,
    atoms: &[(&str, u32)],
    bonds: &[(u32, u32, u8)],
) -> BTreeMap<u32, u64> {
    let map: BTreeMap<_, _> = atoms
        .iter()
        .map(|&(element, number)| {
            let id = doc.add_atom(element, Point::new(doc.atoms.len() as f32 * 28., 0.));
            doc.atom_mut(id).unwrap().map_num = number;
            (number, id)
        })
        .collect();
    for &(a, b, order) in bonds {
        doc.add_bond(map[&a], map[&b], order, "plain");
    }
    map
}

fn assign(
    doc: &mut Document,
    reactants: &[&BTreeMap<u32, u64>],
    products: &[&BTreeMap<u32, u64>],
) -> u64 {
    let arrow = doc.next_id();
    doc.arrows.push(Arrow::new(
        arrow,
        Point::default(),
        Point::new(100., 0.),
        Default::default(),
        Default::default(),
    ));
    let participants = |molecules: &[&BTreeMap<u32, u64>]| {
        molecules
            .iter()
            .map(|mol| Participant {
                atoms: mol.values().copied().collect(),
                coefficient: 1,
            })
            .collect()
    };
    let mut reaction = Reaction::new(arrow);
    reaction.reactants = participants(reactants);
    reaction.products = participants(products);
    doc.reactions.push(reaction);
    doc.validate().unwrap();
    arrow
}

pub(in crate::reactions) fn claisen() -> (Document, u64, BTreeMap<u32, u64>) {
    let mut doc = Document::default();
    let atoms = [("C", 1), ("C", 2), ("O", 3), ("C", 4), ("C", 5), ("C", 6)];
    let left = molecule(
        &mut doc,
        &atoms,
        &[(1, 2, 2), (2, 3, 1), (3, 4, 1), (4, 5, 1), (5, 6, 2)],
    );
    let right = molecule(
        &mut doc,
        &atoms,
        &[(2, 3, 2), (1, 2, 1), (1, 6, 1), (5, 6, 1), (4, 5, 2)],
    );
    let arrow = assign(&mut doc, &[&left], &[&right]);
    (doc, arrow, left)
}

#[test]
fn drawn_dihydrogen_maps_to_new_product_hydrogens_in_a_copy() {
    for other in ["C", "O", "N"] {
        let mut doc = Document::default();
        let heavy = [("C", 1), (other, 2)];
        let left = molecule(&mut doc, &heavy, &[(1, 2, 2)]);
        let hydrogen = molecule(&mut doc, &[("H", 3), ("H", 4)], &[(3, 4, 1)]);
        for id in hydrogen.values() {
            doc.atom_mut(*id).unwrap().map_num = 0;
        }
        let right = molecule(&mut doc, &heavy, &[(1, 2, 1)]);
        let arrow = assign(&mut doc, &[&left, &hydrogen], &[&right]);
        let before = doc.clone();
        let result = plan(&doc, arrow).unwrap();
        assert_eq!(result.start, Side::Product);
        assert_eq!(
            result.start_atoms,
            right.values().copied().collect::<Vec<_>>()
        );
        assert_eq!(result.form.len(), 1);
        assert_eq!(result.break_.len(), 2);
        assert_eq!(result.mapped_hydrogens.len(), 2);
        let mapping = result.dihydrogen.unwrap();
        assert!(
            !mapping.ambiguous,
            "the two H from one H₂ are interchangeable"
        );
        assert!(
            mapping
                .assignments
                .iter()
                .all(|assignment| assignment.implicit_product)
        );
        assert_eq!(doc, before);
    }
}

#[test]
fn two_dihydrogen_molecules_are_ambiguous_when_the_site_pairs_can_change() {
    for (other, ambiguous) in [("C", false), ("O", true)] {
        let mut doc = Document::default();
        let left = molecule(&mut doc, &[("C", 1), ("C", 2)], &[(1, 2, 2)]);
        let second = molecule(&mut doc, &[("C", 3), (other, 4)], &[(3, 4, 2)]);
        let h1 = molecule(&mut doc, &[("H", 5), ("H", 6)], &[(5, 6, 1)]);
        let h2 = molecule(&mut doc, &[("H", 7), ("H", 8)], &[(7, 8, 1)]);
        for id in h1.values().chain(h2.values()) {
            doc.atom_mut(*id).unwrap().map_num = 0;
        }
        let right = molecule(&mut doc, &[("C", 1), ("C", 2)], &[(1, 2, 1)]);
        let second_product = molecule(&mut doc, &[("C", 3), (other, 4)], &[(3, 4, 1)]);
        let arrow = assign(
            &mut doc,
            &[&left, &second, &h1, &h2],
            &[&right, &second_product],
        );
        let (_, mapping) = map_dihydrogen(&doc, arrow).unwrap().unwrap();
        assert_eq!(mapping.assignments.len(), 4);
        assert_eq!(mapping.ambiguous, ambiguous);
        if ambiguous {
            // Pin both H from the first molecule. The remaining two H share
            // one donor, even though their destination sites differ.
            for ((&map, &reactant_atom), &site) in h1.iter().zip(right.values()) {
                doc.atom_mut(reactant_atom).unwrap().map_num = map;
                let product_atom = doc.add_atom("H", Point::default());
                doc.atom_mut(product_atom).unwrap().map_num = map;
                doc.add_bond(site, product_atom, 1, "plain");
                doc.reactions[0].products[0].atoms.push(product_atom);
            }
            let (_, mapping) = map_dihydrogen(&doc, arrow).unwrap().unwrap();
            assert!(!mapping.ambiguous);
            assert!(
                mapping
                    .assignments
                    .iter()
                    .filter(|item| !item.implicit_product)
                    .count()
                    == 2
            );
        }
    }
}

#[test]
fn claisen_starts_on_reactants_and_ignores_order_changes_and_agents() {
    let (mut doc, arrow, left) = claisen();
    let agent = doc.add_atom("*", Point::new(50., -50.));
    doc.reactions[0].agents.push(Participant {
        atoms: vec![agent],
        coefficient: 3,
    });
    doc.atom_mut(agent).unwrap().map_num = 1;
    let before = doc.clone();
    let result = plan(&doc, arrow).unwrap();
    assert_eq!(
        result,
        TsPlan {
            start: Side::Reactant,
            start_atoms: left.values().copied().collect(),
            mapped: vec![1, 2, 3, 4, 5, 6],
            mapped_hydrogens: vec![],
            dihydrogen: None,
            form: vec![(left[&1], left[&6])],
            break_: vec![(left[&3], left[&4])],
            hydrogen_moves: vec![],
            shape: (1, 1),
            drawn_charges: (0, 0),
            atoms: 14,
        }
    );
    assert_eq!(doc, before);
}

#[test]
fn diels_alder_starts_on_product_in_both_arrow_directions() {
    let mut doc = Document::default();
    let diene = molecule(
        &mut doc,
        &[("C", 1), ("C", 2), ("C", 3), ("C", 4)],
        &[(1, 2, 2), (2, 3, 1), (3, 4, 2)],
    );
    let ethylene = molecule(&mut doc, &[("C", 5), ("C", 6)], &[(5, 6, 2)]);
    let ring_atoms: Vec<_> = (1..=6).map(|number| ("C", number)).collect();
    let ring = molecule(
        &mut doc,
        &ring_atoms,
        &[
            (1, 2, 1),
            (2, 3, 2),
            (3, 4, 1),
            (4, 5, 1),
            (5, 6, 1),
            (6, 1, 1),
        ],
    );
    let arrow = assign(&mut doc, &[&diene, &ethylene], &[&ring]);
    let forward = plan(&doc, arrow).unwrap();
    assert_eq!(forward.start, Side::Product);
    assert_eq!(forward.shape, (2, 1));
    assert_eq!(
        forward.start_atoms,
        ring.values().copied().collect::<Vec<_>>()
    );
    assert_eq!(forward.break_, [(ring[&1], ring[&6]), (ring[&4], ring[&5])]);
    assert!(forward.form.is_empty());
    assert!(forward.hydrogen_moves.is_empty());
    assert_eq!(forward.atoms, 16);

    let reaction = &mut doc.reactions[0];
    std::mem::swap(&mut reaction.reactants, &mut reaction.products);
    assert_eq!(
        plan(&doc, arrow).unwrap(),
        TsPlan {
            start: Side::Reactant,
            shape: (1, 2),
            ..forward
        }
    );
}

fn tautomer(drawn_h: bool) -> (Document, u64, BTreeMap<u32, u64>, BTreeMap<u32, u64>) {
    let mut doc = Document::default();
    let mut atoms = vec![("C", 1), ("C", 2), ("O", 3), ("C", 4)];
    let mut keto = vec![(1, 2, 1), (2, 3, 2), (2, 4, 1)];
    let mut enol = vec![(1, 2, 2), (2, 3, 1), (2, 4, 1)];
    if drawn_h {
        atoms.push(("H", 5));
        keto.push((1, 5, 1));
        enol.push((3, 5, 1));
    }
    let left = molecule(&mut doc, &atoms, &keto);
    let right = molecule(&mut doc, &atoms, &enol);
    let arrow = assign(&mut doc, &[&left], &[&right]);
    (doc, arrow, left, right)
}

#[test]
fn keto_enol_counts_implicit_explicit_and_unmapped_drawn_hydrogens() {
    for drawn_h in [false, true] {
        let (mut doc, arrow, left, right) = tautomer(drawn_h);
        if drawn_h {
            for id in [left[&5], right[&5]] {
                doc.atom_mut(id).unwrap().map_num = 0;
            }
        }
        let expected = plan(&doc, arrow).unwrap();
        assert_eq!(expected.start, Side::Reactant);
        assert_eq!(
            expected.start_atoms,
            left.values().copied().collect::<Vec<_>>()
        );
        assert_eq!(expected.shape, (1, 1));
        assert_eq!(expected.atoms, 10);
        assert_eq!(expected.mapped, [1, 2, 3, 4]);
        assert!(expected.form.is_empty());
        assert!(expected.break_.is_empty());
        assert_eq!(expected.hydrogen_moves, [(left[&1], left[&3])]);

        let donor = doc.atom_mut(left[&1]).unwrap();
        donor.explicit_h = if drawn_h { 2 } else { 3 };
        donor.no_implicit = true;
        donor.label_h = 99;
        assert_eq!(plan(&doc, arrow).unwrap(), expected);
    }
}

#[test]
fn mapped_drawn_hydrogen_changes_are_bonds() {
    let (doc, arrow, left, _) = tautomer(true);
    let result = plan(&doc, arrow).unwrap();
    assert_eq!(result.atoms, 10);
    assert_eq!(result.mapped, [1, 2, 3, 4, 5]);
    assert_eq!(result.mapped_hydrogens, [left[&5]]);
    assert_eq!(result.form, [(left[&3], left[&5])]);
    assert_eq!(result.break_, [(left[&1], left[&5])]);
    assert!(result.hydrogen_moves.is_empty());
}

#[test]
fn inferred_transfer_requires_mapping_an_isotope_labelled_hydrogen() {
    let (mut doc, arrow, left, right) = tautomer(true);
    for id in [left[&5], right[&5]] {
        let atom = doc.atom_mut(id).unwrap();
        atom.isotope = 2;
        atom.map_num = 0;
    }
    assert_eq!(plan(&doc, arrow), Err(TsPlanError::UnmappedIsotopeHydrogen));
    for id in [left[&5], right[&5]] {
        doc.atom_mut(id).unwrap().map_num = 5;
    }
    let plan = plan(&doc, arrow).unwrap();
    assert!(plan.hydrogen_moves.is_empty());
    assert_eq!(plan.mapped_hydrogens, [left[&5]]);
    assert_eq!(plan.break_, [(left[&1], left[&5])]);
    assert_eq!(plan.form, [(left[&3], left[&5])]);
}

fn isotope_exchange(product_site: u32) -> (Document, u64, BTreeMap<u32, u64>, BTreeMap<u32, u64>) {
    let (mut doc, arrow, mut left) = claisen();
    let mut right: BTreeMap<_, _> = doc.reactions[0].products[0]
        .atoms
        .iter()
        .map(|id| (doc.atom(*id).unwrap().map_num, *id))
        .collect();
    for (side, site, participant) in [
        (&mut left, 1, Role::Reactant),
        (&mut right, product_site, Role::Product),
    ] {
        let hydrogen = doc.add_atom("H", Point::default());
        doc.atom_mut(hydrogen).unwrap().isotope = 2;
        doc.add_bond(side[&site], hydrogen, 1, "plain");
        side.insert(7, hydrogen);
        match participant {
            Role::Reactant => &mut doc.reactions[0].reactants[0],
            Role::Product => &mut doc.reactions[0].products[0],
            Role::Agent => unreachable!(),
        }
        .atoms
        .push(hydrogen);
    }
    doc.validate().unwrap();
    (doc, arrow, left, right)
}

#[test]
fn isotope_exchange_requires_both_maps_even_when_all_total_hydrogen_counts_match() {
    // C1 and C4 retain two total H atoms each across the Claisen rearrangement.
    // Exchanging D and ordinary H therefore leaves inferred H moves empty if
    // the isotope identity is folded into those counts.
    for mapped_sides in [[false, false], [true, false], [false, true]] {
        let (mut doc, arrow, left, right) = isotope_exchange(4);
        for (id, mapped) in [left[&7], right[&7]].into_iter().zip(mapped_sides) {
            doc.atom_mut(id).unwrap().map_num = if mapped { 7 } else { 0 };
        }
        assert_eq!(plan(&doc, arrow), Err(TsPlanError::UnmappedIsotopeHydrogen));
        assert_eq!(
            plan_for_review(&doc, arrow),
            Err(TsPlanError::UnmappedIsotopeHydrogen)
        );
        assert!(matches!(
            map_review(&doc, arrow),
            Err(TsPlanError::UnmappedIsotopeHydrogen)
        ));
    }
}

#[test]
fn unchanged_isotope_labelled_hydrogens_also_require_explicit_correspondence() {
    for isotope in [1, 2, 3] {
        let (mut doc, arrow, left, right) = isotope_exchange(1);
        for id in [left[&7], right[&7]] {
            doc.atom_mut(id).unwrap().isotope = isotope;
        }
        assert_eq!(plan(&doc, arrow), Err(TsPlanError::UnmappedIsotopeHydrogen));
    }
}

#[test]
fn auto_mapping_preserves_isotope_exchange_alongside_heavy_atom_changes() {
    let (doc, arrow, left, right) = isotope_exchange(4);
    let proposal = reaction_mapping::propose(&doc, arrow, Default::default()).unwrap();
    assert!(proposal.complete);
    assert!(!proposal.multiple_best);
    assert_eq!(proposal.unmatched_reactants, 0);
    assert_eq!(proposal.unmatched_products, 0);
    assert!(proposal.pairs.contains(&(left[&7], right[&7])));
    let mapped = proposal.apply(&doc, false).unwrap();
    let result = plan(&mapped, arrow).unwrap();
    assert_eq!(result.mapped_hydrogens, [left[&7]]);
    assert_eq!(result.form, [(left[&1], left[&6]), (left[&4], left[&7])]);
    assert_eq!(result.break_, [(left[&1], left[&7]), (left[&3], left[&4])]);
    assert_eq!(result.hydrogen_moves, [(left[&4], left[&1])]);
}

#[test]
fn hydrogen_moves_use_nearest_start_positions_then_map_order() {
    let mut doc = Document::default();
    let atoms = [("C", 1), ("C", 2), ("O", 3), ("O", 4), ("C", 5), ("C", 6)];
    let left = molecule(
        &mut doc,
        &atoms,
        &[(1, 5, 1), (5, 3, 2), (5, 6, 1), (6, 4, 2), (6, 2, 1)],
    );
    let right = molecule(
        &mut doc,
        &atoms,
        &[(1, 5, 2), (5, 3, 1), (5, 6, 1), (6, 4, 1), (6, 2, 2)],
    );
    let arrow = assign(&mut doc, &[&left], &[&right]);
    for (map, x, y) in [(1, 0., 0.), (2, 2., 0.), (3, 2., 1.), (4, 0., -1.)] {
        doc.atom_mut(left[&map]).unwrap().position = Point::new(x, y);
    }
    let result = plan(&doc, arrow).unwrap();
    assert_eq!(
        result.hydrogen_moves,
        [(left[&1], left[&4]), (left[&2], left[&3])]
    );

    doc.atom_mut(left[&3]).unwrap().position = Point::new(0., 1.);
    let result = plan(&doc, arrow).unwrap();
    assert_eq!(
        result.hydrogen_moves,
        [(left[&1], left[&3]), (left[&2], left[&4])]
    );
}

/// Two enol-forming transfers drawn so that both pairings move the
/// hydrogens equally far: C1 and C2 each give one H to O3 or O4.
pub(in crate::reactions) fn tied_transfers() -> (Document, u64, BTreeMap<u32, u64>) {
    let mut doc = Document::default();
    let atoms = [("C", 1), ("C", 2), ("O", 3), ("O", 4), ("C", 5), ("C", 6)];
    let left = molecule(
        &mut doc,
        &atoms,
        &[(1, 5, 1), (5, 3, 2), (5, 6, 1), (6, 4, 2), (6, 2, 1)],
    );
    let right = molecule(
        &mut doc,
        &atoms,
        &[(1, 5, 2), (5, 3, 1), (5, 6, 1), (6, 4, 1), (6, 2, 2)],
    );
    let arrow = assign(&mut doc, &[&left], &[&right]);
    for (map, x, y) in [(1, 0., 0.), (2, 2., 0.), (3, 0., 1.), (4, 0., -1.)] {
        doc.atom_mut(left[&map]).unwrap().position = Point::new(x, y);
    }
    (doc, arrow, left)
}

#[test]
fn a_near_tie_between_different_transfers_is_a_guess_until_one_is_pinned() {
    let (doc, arrow, left) = tied_transfers();
    let plan = plan(&doc, arrow).unwrap();
    let solved = pin_transfers(&doc, arrow, &plan, &[]).unwrap();
    assert_eq!(
        solved.moves, plan.hydrogen_moves,
        "no pins keep least motion"
    );
    assert!(
        solved.ambiguous.is_some(),
        "a 1,3 or a 1,4 shift fit equally"
    );

    // Pinning the other pairing for C1 leaves C2 only O3.
    let pinned = pin_transfers(&doc, arrow, &plan, &[(left[&1], left[&4])]).unwrap();
    assert_eq!(pinned.moves, [(left[&1], left[&4]), (left[&2], left[&3])]);
    assert_eq!(pinned.ambiguous, None);

    // Drawn apart, least motion is clear.
    let mut clear = doc.clone();
    clear.atom_mut(left[&3]).unwrap().position = Point::new(2., 1.);
    let plan = super::plan(&clear, arrow).unwrap();
    assert_eq!(
        pin_transfers(&clear, arrow, &plan, &[]).unwrap().ambiguous,
        None
    );
}

#[test]
fn pins_that_do_not_fit_name_the_side_without_room() {
    let (doc, arrow, left) = tied_transfers();
    let plan = plan(&doc, arrow).unwrap();
    let refused = |pins: &[(u64, u64)]| pin_transfers(&doc, arrow, &plan, pins).unwrap_err();
    let refusal = |donor, pinned| PinRefusal { donor, pinned };
    assert_eq!(refused(&[(left[&3], left[&4])]), (0, refusal(true, false)));
    assert_eq!(refused(&[(left[&1], left[&5])]), (0, refusal(false, false)));
    assert_eq!(
        refused(&[(left[&1], left[&3]), (left[&1], left[&4])]),
        (1, refusal(true, true))
    );
    assert_eq!(
        refused(&[(left[&1], left[&3]), (left[&2], left[&3])]),
        (1, refusal(false, true))
    );
}

#[test]
fn transfers_tied_by_bond_changes_are_a_guess_even_in_a_symmetric_ring() {
    // Cyclobutane-1,3-dione to its bis-enol. C2→O5 with C4→O6 keeps each
    // H next to the C=C it forms; the crossed pair does not. The ring's
    // symmetry maps each route onto itself, never one onto the other.
    let mut doc = Document::default();
    let atoms = [("C", 1), ("C", 2), ("C", 3), ("C", 4), ("O", 5), ("O", 6)];
    let left = molecule(
        &mut doc,
        &atoms,
        &[
            (1, 2, 1),
            (2, 3, 1),
            (3, 4, 1),
            (4, 1, 1),
            (1, 5, 2),
            (3, 6, 2),
        ],
    );
    let right = molecule(
        &mut doc,
        &atoms,
        &[
            (1, 2, 2),
            (2, 3, 1),
            (3, 4, 2),
            (4, 1, 1),
            (1, 5, 1),
            (3, 6, 1),
        ],
    );
    let arrow = assign(&mut doc, &[&left], &[&right]);
    for (map, x, y) in [
        (1, -1., 0.),
        (2, 0., -1.),
        (3, 1., 0.),
        (4, 0., 1.),
        (5, -2., 0.),
        (6, 2., 0.),
    ] {
        doc.atom_mut(left[&map]).unwrap().position = Point::new(x, y);
    }
    let plan = plan(&doc, arrow).unwrap();
    assert_eq!(plan.hydrogen_moves.len(), 2);
    assert!(
        pin_transfers(&doc, arrow, &plan, &[])
            .unwrap()
            .ambiguous
            .is_some()
    );
}

#[test]
fn symmetry_equivalent_transfers_are_not_a_guess() {
    // Two ammonium groups each give one H to either of two geminal
    // alkoxides. Swapping the oxygens maps one pairing onto the other.
    let mut doc = Document::default();
    let atoms = [("C", 1), ("N", 2), ("N", 3), ("O", 4), ("O", 5)];
    let bonds = [(1, 2, 1), (1, 3, 1), (1, 4, 1), (1, 5, 1)];
    let left = molecule(&mut doc, &atoms, &bonds);
    let right = molecule(&mut doc, &atoms, &bonds);
    for map in [2, 3] {
        doc.atom_mut(left[&map]).unwrap().charge = 1;
    }
    for map in [4, 5] {
        doc.atom_mut(left[&map]).unwrap().charge = -1;
    }
    let arrow = assign(&mut doc, &[&left], &[&right]);
    for (map, x, y) in [
        (1, 0., 0.),
        (2, -1., 0.),
        (3, 1., 0.),
        (4, 0., 1.),
        (5, 0., -1.),
    ] {
        doc.atom_mut(left[&map]).unwrap().position = Point::new(x, y);
    }
    let plan = plan(&doc, arrow).unwrap();
    assert_eq!(plan.hydrogen_moves.len(), 2);
    assert_eq!(
        pin_transfers(&doc, arrow, &plan, &[]).unwrap().ambiguous,
        None
    );

    // Map numbers of another drawing on the page belong to it alone.
    for (element, map) in [("N", 2), ("O", 4)] {
        let other = doc.add_atom(element, Point::new(10., 10. * map as f32));
        let atom = doc.atom_mut(other).unwrap();
        atom.map_num = map;
        atom.charge = 1;
    }
    assert_eq!(
        pin_transfers(&doc, arrow, &plan, &[]).unwrap().ambiguous,
        None
    );
}

/// C1 and C2 drawn on a line with O3 and O4: x = 0, 3 and −2, 1.
fn line_transfers(o4: f32) -> (Document, u64, BTreeMap<u32, u64>) {
    let (mut doc, arrow, left) = tied_transfers();
    for (map, x) in [(1, 0.), (2, 3.), (3, -2.), (4, o4)] {
        doc.atom_mut(left[&map]).unwrap().position = Point::new(x, 0.);
    }
    (doc, arrow, left)
}

#[test]
fn least_motion_is_the_shortest_total_route_not_the_nearest_pair_first() {
    // Nearest pair first sends C1 to O4 and C2 the long way (1 + 25); the
    // shortest total sends both 2 units (4 + 4).
    let (doc, arrow, left) = line_transfers(1.);
    let plan = plan(&doc, arrow).unwrap();
    assert_eq!(
        plan.hydrogen_moves,
        [(left[&1], left[&3]), (left[&2], left[&4])]
    );
    assert_eq!(
        pin_transfers(&doc, arrow, &plan, &[]).unwrap().ambiguous,
        None
    );
}

#[test]
fn a_small_redraw_keeps_the_guess_unless_the_ratio_crosses_the_threshold() {
    let ambiguous = |o4: f32| {
        let (doc, arrow, _) = line_transfers(o4);
        let plan = plan(&doc, arrow).unwrap();
        pin_transfers(&doc, arrow, &plan, &[])
            .unwrap()
            .ambiguous
            .is_some()
    };
    // O4 at x = 1 is clear: the routes cost 4 + 4 and 1 + 25.
    assert!(!ambiguous(1.));
    assert!(!ambiguous(1.05));
    // O4 at x = −2 sits on O3, so both routes cost 29; at −1.95 they cost
    // 28.5 and 28.8.
    assert!(ambiguous(-2.));
    assert!(ambiguous(-1.95));
}

#[test]
fn too_many_routes_to_check_ask_for_a_pin() {
    let (doc, arrow, _) = tied_transfers();
    let plan = plan(&doc, arrow).unwrap();
    assert_eq!(
        transfers::pin_transfers_within(&doc, arrow, &plan, &[], 1)
            .unwrap()
            .ambiguous,
        Some(Ambiguity::TooMany)
    );
    assert_eq!(
        pin_transfers(&doc, arrow, &plan, &[]).unwrap().ambiguous,
        Some(Ambiguity::NearTie)
    );
}

#[test]
fn one_pair_is_emitted_per_hydrogen() {
    let mut doc = Document::default();
    let atoms = [("C", 1), ("C", 2), ("C", 3), ("C", 4)];
    let left = molecule(&mut doc, &atoms, &[(1, 2, 1), (2, 3, 3), (3, 4, 1)]);
    let right = molecule(&mut doc, &atoms, &[(1, 2, 3), (2, 3, 1), (3, 4, 1)]);
    let arrow = assign(&mut doc, &[&left], &[&right]);
    assert_eq!(
        plan(&doc, arrow).unwrap().hydrogen_moves,
        [(left[&1], left[&3]); 2]
    );
}

#[test]
fn missing_or_incomplete_roles_require_assignment() {
    let (mut doc, arrow, _) = claisen();
    assert_eq!(plan(&doc, 0), Err(TsPlanError::NotReaction));
    doc.reactions[0].products.clear();
    assert_eq!(plan(&doc, arrow), Err(TsPlanError::NotReaction));
}

#[test]
fn unmapped_counts_cover_both_sides() {
    let (mut doc, arrow, left) = claisen();
    doc.atom_mut(left[&1]).unwrap().map_num = 0;
    assert_eq!(
        plan(&doc, arrow),
        Err(TsPlanError::Unmapped {
            mapped: 11,
            heavy: 12
        })
    );
    for atom in &mut doc.atoms {
        atom.map_num = 0;
    }
    assert_eq!(
        plan(&doc, arrow),
        Err(TsPlanError::Unmapped {
            mapped: 0,
            heavy: 12
        })
    );
}

/// Cl⁻ + CH₃Br → CH₃Cl + Br⁻ starts from both reactants: C–Cl forms and
/// C–Br breaks. Grouping two molecules in one participant counts them apart.
#[test]
fn two_to_two_starts_from_both_reactants() {
    let mut doc = Document::default();
    let chloride = molecule(&mut doc, &[("Cl", 1)], &[]);
    let methyl_bromide = molecule(&mut doc, &[("C", 2), ("Br", 3)], &[(2, 3, 1)]);
    let methyl_chloride = molecule(&mut doc, &[("Cl", 1), ("C", 2)], &[(1, 2, 1)]);
    let bromide = molecule(&mut doc, &[("Br", 3)], &[]);
    doc.atom_mut(chloride[&1]).unwrap().charge = -1;
    doc.atom_mut(bromide[&3]).unwrap().charge = -1;
    let arrow = assign(
        &mut doc,
        &[&chloride, &methyl_bromide],
        &[&methyl_chloride, &bromide],
    );
    let planned = plan(&doc, arrow).unwrap();
    assert_eq!(planned.start, Side::Reactant);
    assert_eq!(planned.shape, (2, 2));
    let mut start = planned.start_atoms.clone();
    start.sort_unstable();
    assert_eq!(
        start,
        [chloride[&1], methyl_bromide[&2], methyl_bromide[&3]]
    );
    assert_eq!(planned.form, [(chloride[&1], methyl_bromide[&2])]);
    assert_eq!(planned.break_, [(methyl_bromide[&2], methyl_bromide[&3])]);
    let grouped = doc.reactions[0].products.pop().unwrap();
    doc.reactions[0].products[0].atoms.extend(grouped.atoms);
    assert_eq!(plan(&doc, arrow).map(|p| p.shape), Ok((2, 2)));
}

/// Three molecules on a side stay out of reach.
#[test]
fn three_molecules_on_a_side_are_unsupported() {
    let mut doc = Document::default();
    let a = molecule(&mut doc, &[("C", 1)], &[]);
    let b = molecule(&mut doc, &[("O", 2)], &[]);
    let c = molecule(&mut doc, &[("N", 3)], &[]);
    let d = molecule(
        &mut doc,
        &[("C", 1), ("O", 2), ("N", 3)],
        &[(1, 2, 1), (2, 3, 1)],
    );
    let arrow = assign(&mut doc, &[&a, &b, &c], &[&d]);
    assert_eq!(
        plan(&doc, arrow),
        Err(TsPlanError::Shape {
            reactants: 3,
            products: 1,
        })
    );
}

#[test]
fn atom_identity_and_map_count_mismatches_name_the_map() {
    let (doc, arrow, left) = claisen();
    for (map, edit) in [
        (1, (|a: &mut Atom| a.element = "N".into()) as fn(&mut Atom)),
        (1, |a: &mut Atom| a.isotope = 13),
        (7, |a: &mut Atom| a.map_num = 7),
        (2, |a: &mut Atom| a.map_num = 2),
    ] {
        let mut edited = doc.clone();
        edit(edited.atom_mut(left[&1]).unwrap());
        let Err(TsPlanError::Mismatch(message)) = plan(&edited, arrow) else {
            panic!("expected an atom map mismatch");
        };
        assert!(message.contains(&format!("Atom map {map} ")), "{message}");
    }
}

#[test]
fn hydrogen_and_total_charge_balance_are_checked() {
    let (mut doc, arrow, left, _) = tautomer(false);
    let donor = doc.atom_mut(left[&1]).unwrap();
    donor.explicit_h = 2;
    donor.no_implicit = true;
    assert_eq!(plan(&doc, arrow), Err(TsPlanError::HydrogenBalance));
    doc.atom_mut(left[&1]).unwrap().charge = -1;
    let Err(TsPlanError::Mismatch(message)) = plan(&doc, arrow) else {
        panic!("expected a charge mismatch");
    };
    assert!(message.contains("Total charge"), "{message}");
}

#[test]
fn atom_limit_includes_implicit_hydrogens() {
    let mut doc = Document::default();
    // A saturated C227 chain has 683 atoms, one double bond takes it to 681.
    let atoms: Vec<_> = (1..=227).map(|n| ("C", n)).collect();
    let bonds: Vec<_> = (1..227).map(|n| (n, n + 1, 1)).collect();
    let left = molecule(&mut doc, &atoms, &bonds);
    let right = molecule(&mut doc, &atoms, &bonds);
    let arrow = assign(&mut doc, &[&left], &[&right]);
    assert_eq!(plan(&doc, arrow), Err(TsPlanError::TooLarge { atoms: 683 }));
    let mut unmapped = doc.clone();
    for atom in &mut unmapped.atoms {
        atom.map_num = 0;
    }
    assert_eq!(
        plan_for_review(&unmapped, arrow),
        Err(TsPlanError::TooLarge { atoms: 683 })
    );
    doc.add_bond(left[&1], left[&2], 2, "plain");
    doc.add_bond(right[&1], right[&2], 2, "plain");
    assert_eq!(plan(&doc, arrow), Err(TsPlanError::NoChange));
}

#[test]
fn identical_sides_and_bond_order_changes_alone_have_no_search_targets() {
    let mut doc = Document::default();
    let atoms = [("C", 1), ("O", 2), ("O", 3), ("C", 4)];
    let bonds = [(1, 2, 2), (1, 3, 1), (1, 4, 1)];
    let left = molecule(&mut doc, &atoms, &bonds);
    let right = molecule(&mut doc, &atoms, &bonds);
    for id in [left[&3], right[&3]] {
        doc.atom_mut(id).unwrap().charge = -1;
    }
    let arrow = assign(&mut doc, &[&left], &[&right]);
    assert_eq!(plan(&doc, arrow), Err(TsPlanError::NoChange));
    doc.add_bond(right[&1], right[&2], 1, "plain");
    doc.add_bond(right[&1], right[&3], 2, "plain");
    doc.atom_mut(right[&2]).unwrap().charge = -1;
    doc.atom_mut(right[&3]).unwrap().charge = 0;
    assert_eq!(plan(&doc, arrow), Err(TsPlanError::NoChange));
}

#[test]
fn unsupported_drawing_features_fail_before_planning() {
    let (doc, arrow, left) = claisen();
    let mut query = doc.clone();
    query.atom_mut(left[&1]).unwrap().element = "*".into();
    assert!(matches!(
        plan(&query, arrow),
        Err(TsPlanError::Unsupported(_))
    ));
    let mut contracted = doc.clone();
    contracted
        .contract(&[left[&1], left[&2]], "Vinyl", "")
        .unwrap();
    assert!(matches!(
        plan(&contracted, arrow),
        Err(TsPlanError::Unsupported(_))
    ));
    for order in [0, 5] {
        let mut modified = doc.clone();
        modified.bonds[0].order = order;
        assert!(matches!(
            plan(&modified, arrow),
            Err(TsPlanError::Unsupported(_))
        ));
    }
}

#[test]
fn every_moving_hydrogen_gets_a_partner_even_far_from_the_rest() {
    let (mut doc, arrow, left) = tied_transfers();
    for (map, x, y) in [
        (1, 28.000_002, 5000.),
        (2, 28., 28.),
        (3, 0., 0.),
        (4, 28., 0.),
    ] {
        doc.atom_mut(left[&map]).unwrap().position = Point::new(x, y);
    }
    let plan = plan(&doc, arrow).unwrap();
    assert_eq!(plan.hydrogen_moves.len(), 2, "{:?}", plan.hydrogen_moves);
}

/// Cyclobutane-1,3-dione to its bis-enol, drawn so either pairing of the
/// two CH₂ with the two O is equally short.
fn dione_to_bis_enol() -> (Document, u64, BTreeMap<u32, u64>) {
    let mut doc = Document::default();
    let atoms = [("C", 1), ("C", 2), ("C", 3), ("C", 4), ("O", 5), ("O", 6)];
    let ring = [
        (1, 2, 1),
        (2, 3, 1),
        (3, 4, 1),
        (4, 1, 1),
        (1, 5, 2),
        (3, 6, 2),
    ];
    let left = molecule(&mut doc, &atoms, &ring);
    let right = molecule(
        &mut doc,
        &atoms,
        &[
            (1, 2, 2),
            (2, 3, 1),
            (3, 4, 2),
            (4, 1, 1),
            (1, 5, 1),
            (3, 6, 1),
        ],
    );
    let arrow = assign(&mut doc, &[&left], &[&right]);
    for (map, x, y) in [
        (1, -1., 0.),
        (2, 0., -1.),
        (3, 1., 0.),
        (4, 0., 1.),
        (5, -2., 0.),
        (6, 2., 0.),
    ] {
        doc.atom_mut(left[&map]).unwrap().position = Point::new(x, y);
    }
    (doc, arrow, left)
}

#[test]
fn the_symmetry_check_reads_this_arrows_products_not_a_siblings() {
    let (mut doc, arrow, left) = dione_to_bis_enol();
    // A second arrow from the same dione to an unchanged copy, listed first.
    let atoms = [("C", 1), ("C", 2), ("C", 3), ("C", 4), ("O", 5), ("O", 6)];
    let ring = [
        (1, 2, 1),
        (2, 3, 1),
        (3, 4, 1),
        (4, 1, 1),
        (1, 5, 2),
        (3, 6, 2),
    ];
    let copy = molecule(&mut doc, &atoms, &ring);
    let sibling = doc.next_id();
    doc.arrows.push(Arrow::new(
        sibling,
        Point::new(0., 50.),
        Point::new(100., 50.),
        Default::default(),
        Default::default(),
    ));
    let mut reaction = Reaction::new(sibling);
    reaction.reactants = vec![Participant {
        atoms: left.values().copied().collect(),
        coefficient: 1,
    }];
    reaction.products = vec![Participant {
        atoms: copy.values().copied().collect(),
        coefficient: 1,
    }];
    doc.reactions.insert(0, reaction);
    let plan = plan(&doc, arrow).unwrap();
    assert!(
        pin_transfers(&doc, arrow, &plan, &[])
            .unwrap()
            .ambiguous
            .is_some()
    );
}

/// A centre with four alkene arms: two end in N⁺H₃, which each give one H,
/// two in O⁻, which each take one. Every N is as far from every O. The
/// reactant is drawn without stereo, the product all on one line.
fn four_arms() -> (Document, u64, BTreeMap<u32, u64>, BTreeMap<u32, u64>) {
    let mut doc = Document::default();
    let elements = [
        ("C", 1),
        ("C", 2),
        ("C", 3),
        ("N", 4),
        ("C", 5),
        ("C", 6),
        ("N", 7),
        ("C", 8),
        ("C", 9),
        ("O", 10),
        ("C", 11),
        ("C", 12),
        ("O", 13),
    ];
    let bonds = [
        (1, 2, 1),
        (2, 3, 2),
        (3, 4, 1),
        (1, 5, 1),
        (5, 6, 2),
        (6, 7, 1),
        (1, 8, 1),
        (8, 9, 2),
        (9, 10, 1),
        (1, 11, 1),
        (11, 12, 2),
        (12, 13, 1),
    ];
    let left = molecule(&mut doc, &elements, &bonds);
    let right = molecule(&mut doc, &elements, &bonds);
    for map in [4, 7] {
        doc.atom_mut(left[&map]).unwrap().charge = 1;
    }
    for map in [10, 13] {
        doc.atom_mut(left[&map]).unwrap().charge = -1;
    }
    let arrow = assign(&mut doc, &[&left], &[&right]);
    for (map, x, y) in [
        (1, 0., 0.),
        (2, -10., 0.),
        (3, -25., 0.),
        (4, -40., 0.),
        (5, 10., 0.),
        (6, 25., 0.),
        (7, 40., 0.),
        (8, 0., 10.),
        (9, 0., 25.),
        (10, 0., 40.),
        (11, 0., -10.),
        (12, 0., -25.),
        (13, 0., -40.),
    ] {
        doc.atom_mut(left[&map]).unwrap().position = Point::new(x, y);
    }
    (doc, arrow, left, right)
}

/// Draw the product arms Z, E, Z, E: no symmetry then swaps just one pair.
fn draw_z_e_arms(doc: &mut Document, right: &BTreeMap<u32, u64>) {
    for (map, x, y) in [
        (1, 200., 0.),
        (2, 210., 10.),
        (3, 220., 30.),
        (4, 200., 45.),
        (5, 190., 10.),
        (6, 180., 30.),
        (7, 160., 20.),
        (8, 210., -10.),
        (9, 220., -30.),
        (10, 200., -45.),
        (11, 190., -10.),
        (12, 180., -30.),
        (13, 160., -20.),
    ] {
        doc.atom_mut(right[&map]).unwrap().position = Point::new(x, y);
    }
}

/// The ambiguity of the four-arm reaction.
fn four_arm_ambiguity(doc: &Document, arrow: u64) -> Option<Ambiguity> {
    let plan = plan(doc, arrow).unwrap();
    assert_eq!(plan.hydrogen_moves.len(), 2);
    pin_transfers(doc, arrow, &plan, &[]).unwrap().ambiguous
}

#[test]
fn product_e_z_tells_apart_routes_a_bare_graph_would_swap() {
    let (mut doc, arrow, _, right) = four_arms();
    assert_eq!(four_arm_ambiguity(&doc, arrow), None, "no stereo anywhere");
    draw_z_e_arms(&mut doc, &right);
    assert_eq!(four_arm_ambiguity(&doc, arrow), Some(Ambiguity::NearTie));
}

#[test]
fn e_z_labels_count_even_when_the_drawing_shows_no_geometry() {
    let (mut doc, arrow, _, right) = four_arms();
    // Arms drawn on one line, labelled Z, E, Z, E.
    for (double, carriers, label) in [
        ((2, 3), (1, 4), "z"),
        ((5, 6), (1, 7), "e"),
        ((8, 9), (1, 10), "z"),
        ((11, 12), (1, 13), "e"),
    ] {
        let (index, _) = doc
            .bond_between(right[&double.0], right[&double.1])
            .unwrap();
        let bond = &mut doc.bonds[index];
        bond.stereo = Some(label.into());
        bond.stereo_atoms = vec![right[&carriers.0], right[&carriers.1]];
        bond.stereo_authoritative = true;
    }
    assert_eq!(four_arm_ambiguity(&doc, arrow), Some(Ambiguity::NearTie));
}

#[test]
fn unknown_double_bond_stereo_tells_routes_nothing() {
    let (mut doc, arrow, _, right) = four_arms();
    draw_z_e_arms(&mut doc, &right);
    for double in [(2, 3), (5, 6), (8, 9), (11, 12)] {
        let (index, _) = doc
            .bond_between(right[&double.0], right[&double.1])
            .unwrap();
        doc.bonds[index].stereo = Some("any".into());
    }
    assert_eq!(four_arm_ambiguity(&doc, arrow), None);
}

#[test]
fn an_exact_tie_picks_the_same_pairs_after_renumbering() {
    let (mut doc, arrow, left) = tied_transfers();
    let before = plan(&doc, arrow).unwrap().hydrogen_moves;
    // O3 and O4 swap numbers on both sides.
    let right: Vec<_> = doc.reactions[0].products[0].atoms.clone();
    for atom in &mut doc.atoms {
        let swapped = match atom.map_num {
            3 => 4,
            4 => 3,
            other => other,
        };
        if left.values().any(|&id| id == atom.id) || right.contains(&atom.id) {
            atom.map_num = swapped;
        }
    }
    let mut after = plan(&doc, arrow).unwrap().hydrogen_moves;
    let mut before = before;
    before.sort_unstable();
    after.sort_unstable();
    assert_eq!(after, before);
}

#[test]
fn too_many_moving_hydrogens_name_the_count_and_the_limit() {
    // One transfer per acetaldehyde, each to vinyl alcohol.
    let mut doc = Document::default();
    let mut sides = [Vec::new(), Vec::new()];
    for unit in 0..=MAX_TS_ATOMS as u32 {
        let (a, b, o) = (3 * unit + 1, 3 * unit + 2, 3 * unit + 3);
        let atoms = [("C", a), ("C", b), ("O", o)];
        sides[0].push(molecule(&mut doc, &atoms, &[(a, b, 1), (b, o, 2)]));
        sides[1].push(molecule(&mut doc, &atoms, &[(a, b, 2), (b, o, 1)]));
    }
    let [left, right] = sides;
    let arrow = assign(
        &mut doc,
        &left.iter().collect::<Vec<_>>(),
        &right.iter().collect::<Vec<_>>(),
    );
    let error = map_review(&doc, arrow).err().unwrap();
    assert_eq!(
        error.to_string(),
        format!(
            "{} hydrogens move; the limit is {MAX_TS_ATOMS}",
            MAX_TS_ATOMS + 1
        )
    );
}

#[test]
fn plain_bonds_have_no_direction() {
    // The geminal alkoxide case, numbered so the centre falls between its
    // neighbours: atom order must not tell the two N or the two O apart.
    let mut doc = Document::default();
    let atoms = [("N", 1), ("O", 2), ("C", 3), ("N", 4), ("O", 5)];
    let bonds = [(3, 1, 1), (3, 2, 1), (3, 4, 1), (3, 5, 1)];
    let left = molecule(&mut doc, &atoms, &bonds);
    let right = molecule(&mut doc, &atoms, &bonds);
    for map in [1, 4] {
        doc.atom_mut(left[&map]).unwrap().charge = 1;
    }
    for map in [2, 5] {
        doc.atom_mut(left[&map]).unwrap().charge = -1;
    }
    let arrow = assign(&mut doc, &[&left], &[&right]);
    for (map, x, y) in [
        (3, 0., 0.),
        (1, -1., 0.),
        (4, 1., 0.),
        (2, 0., 1.),
        (5, 0., -1.),
    ] {
        doc.atom_mut(left[&map]).unwrap().position = Point::new(x, y);
    }
    let plan = plan(&doc, arrow).unwrap();
    assert_eq!(plan.hydrogen_moves.len(), 2);
    assert_eq!(
        pin_transfers(&doc, arrow, &plan, &[]).unwrap().ambiguous,
        None
    );
}

#[test]
fn a_hundred_and_twenty_transfers_are_solved_fast_or_declined() {
    // 120 separate acetaldehydes, each to vinyl alcohol.
    let mut doc = Document::default();
    let mut sides = [Vec::new(), Vec::new()];
    for unit in 0..120u32 {
        let atoms = [
            ("C", 3 * unit + 1),
            ("C", 3 * unit + 2),
            ("O", 3 * unit + 3),
        ];
        let (a, b, o) = (3 * unit + 1, 3 * unit + 2, 3 * unit + 3);
        let left = molecule(&mut doc, &atoms, &[(a, b, 1), (b, o, 2)]);
        let right = molecule(&mut doc, &atoms, &[(a, b, 2), (b, o, 1)]);
        for (side, molecule) in sides.iter_mut().zip([left, right]) {
            for (index, (_, &id)) in molecule.iter().enumerate() {
                let x = 100. * unit as f32 + 28. * index as f32;
                doc.atom_mut(id).unwrap().position = Point::new(x, 0.);
            }
            side.push(molecule);
        }
    }
    let [left, right] = sides;
    let arrow = assign(
        &mut doc,
        &left.iter().collect::<Vec<_>>(),
        &right.iter().collect::<Vec<_>>(),
    );
    let start = std::time::Instant::now();
    let review = map_review(&doc, arrow).unwrap();
    assert_eq!(review.hydrogen_moves.len(), 120);
    let plan = TsPlan {
        start: Side::Reactant,
        start_atoms: left.iter().flat_map(|m| m.values().copied()).collect(),
        mapped: Vec::new(),
        mapped_hydrogens: Vec::new(),
        dihydrogen: None,
        form: Vec::new(),
        break_: Vec::new(),
        hydrogen_moves: review.hydrogen_moves,
        shape: (120, 120),
        drawn_charges: (0, 0),
        atoms: 0,
    };
    let solved = pin_transfers(&doc, arrow, &plan, &[]).unwrap();
    let elapsed = start.elapsed();
    assert_eq!(solved.moves.len(), 120);
    assert!(
        elapsed < std::time::Duration::from_millis(100)
            || solved.ambiguous == Some(Ambiguity::TooMany),
        "{elapsed:?}, {:?}",
        solved.ambiguous
    );
}

#[test]
fn crossed_double_bonds_drawn_from_either_end_tell_routes_nothing() {
    let (mut doc, arrow, _, right) = four_arms();
    draw_z_e_arms(&mut doc, &right);
    for (index, double) in [(2, 3), (5, 6), (8, 9), (11, 12)].into_iter().enumerate() {
        let (bond, _) = doc
            .bond_between(right[&double.0], right[&double.1])
            .unwrap();
        let bond = &mut doc.bonds[bond];
        bond.display = "wavy".into();
        // One donor arm and one acceptor arm stored from the other end.
        if index % 2 == 0 {
            std::mem::swap(&mut bond.a, &mut bond.b);
        }
    }
    assert_eq!(four_arm_ambiguity(&doc, arrow), None);
}

/// Like [`four_arms`], but each arm's double bond is in a cyclopropene
/// (`ring`) or is the first bond of an allene; each double bond in the
/// product is labelled Z, E, Z, E in turn.
fn labelled_arms(ring: bool) -> (Document, u64) {
    let mut doc = Document::default();
    // Per arm: its first atom's map, the atoms after the centre, and bonds.
    let mut atoms = vec![("C", 1)];
    let mut bonds = Vec::new();
    let mut labels = Vec::new();
    for arm in 0..4u32 {
        let base = 2 + 4 * arm;
        let end = if arm < 2 { "N" } else { "O" };
        let (first, second, third, fourth) = (base, base + 1, base + 2, base + 3);
        if ring {
            // C1–Ca=Cb–X with Cr closing Ca, Cb into a three-ring.
            atoms.extend([("C", first), ("C", second), (end, third), ("C", fourth)]);
            bonds.extend([
                (1, first, 1),
                (first, second, 2),
                (second, third, 1),
                (first, fourth, 1),
                (second, fourth, 1),
            ]);
            labels.push(((first, second), (1, third)));
        } else {
            // C1–Ca=Cb=Cc–X.
            atoms.extend([("C", first), ("C", second), ("C", third), (end, fourth)]);
            bonds.extend([
                (1, first, 1),
                (first, second, 2),
                (second, third, 2),
                (third, fourth, 1),
            ]);
            labels.push(((first, second), (1, third)));
        }
    }
    let left = molecule(&mut doc, &atoms, &bonds);
    let right = molecule(&mut doc, &atoms, &bonds);
    let ends: Vec<u32> = (0..4u32)
        .map(|arm| 2 + 4 * arm + if ring { 2 } else { 3 })
        .collect();
    for (arm, &end) in ends.iter().enumerate() {
        doc.atom_mut(left[&end]).unwrap().charge = if arm < 2 { 1 } else { -1 };
    }
    let arrow = assign(&mut doc, &[&left], &[&right]);
    // Reactant arms point along the four axes, each the same drawing turned.
    for (arm, (dx, dy)) in [(-1., 0.), (1., 0.), (0., 1.), (0., -1.)]
        .into_iter()
        .enumerate()
    {
        let base = 2 + 4 * arm as u32;
        let along = if ring {
            [10., 25., 40., 0.]
        } else {
            [10., 20., 30., 40.]
        };
        for (offset, distance) in along.into_iter().enumerate() {
            let (mut x, mut y) = (dx * distance, dy * distance);
            if ring && offset == 3 {
                // The ring atom sits beside the double bond.
                (x, y) = (dx * 17. - dy * 8., dy * 17. + dx * 8.);
            }
            doc.atom_mut(left[&(base + offset as u32)])
                .unwrap()
                .position = Point::new(x, y);
        }
    }
    doc.atom_mut(left[&1]).unwrap().position = Point::new(0., 0.);
    for (((a, b), (x, y)), label) in labels.into_iter().zip(["z", "e", "z", "e"]) {
        let (index, _) = doc.bond_between(right[&a], right[&b]).unwrap();
        let bond = &mut doc.bonds[index];
        bond.stereo = Some(label.into());
        bond.stereo_atoms = vec![right[&x], right[&y]];
        bond.stereo_authoritative = true;
    }
    (doc, arrow)
}

#[test]
fn e_z_labels_on_small_ring_or_cumulene_bonds_tell_routes_nothing() {
    for ring in [true, false] {
        let (doc, arrow) = labelled_arms(ring);
        assert_eq!(four_arm_ambiguity(&doc, arrow), None, "ring: {ring}");
    }
}

/// Four stereocentre arms on one carbon, C1–C*(F)(Cl)–X: two end in N⁺H₃,
/// which each give one H, two in O⁻, which each take one. Within each pair
/// the arms differ only in R or S.
#[test]
fn arms_that_differ_only_in_r_or_s_are_told_apart() {
    let mut doc = Document::default();
    let mut atoms = vec![("C", 1)];
    let mut bonds = Vec::new();
    for arm in 0..4u32 {
        let base = 2 + 4 * arm;
        let end = if arm < 2 { "N" } else { "O" };
        atoms.extend([
            ("C", base),
            ("F", base + 1),
            ("Cl", base + 2),
            (end, base + 3),
        ]);
        bonds.extend([
            (1, base, 1),
            (base, base + 1, 1),
            (base, base + 2, 1),
            (base, base + 3, 1),
        ]);
    }
    let left = molecule(&mut doc, &atoms, &bonds);
    let right = molecule(&mut doc, &atoms, &bonds);
    for arm in 0..4u32 {
        let end = 2 + 4 * arm + 3;
        doc.atom_mut(left[&end]).unwrap().charge = if arm < 2 { 1 } else { -1 };
    }
    let arrow = assign(&mut doc, &[&left], &[&right]);
    let draw = |doc: &mut Document, side: &BTreeMap<u32, u64>, x0: f32| {
        doc.atom_mut(side[&1]).unwrap().position = Point::new(x0, 0.);
        for (arm, (dx, dy)) in [(-1., 0.), (1., 0.), (0., 1.), (0., -1.)]
            .into_iter()
            .enumerate()
        {
            let base = 2 + 4 * arm as u32;
            let (px, py) = (-dy, dx);
            // Every C–F bond is wedged; arms 1 and 3 draw F and Cl on
            // swapped sides, so only their configuration differs.
            let flip = if arm % 2 == 0 { 1. } else { -1. };
            for (offset, (along, across)) in
                [(20., 0.), (20., 10. * flip), (20., -10. * flip), (40., 0.)]
                    .into_iter()
                    .enumerate()
            {
                doc.atom_mut(side[&(base + offset as u32)])
                    .unwrap()
                    .position = Point::new(x0 + dx * along + px * across, dy * along + py * across);
            }
            let (index, _) = doc.bond_between(side[&base], side[&(base + 1)]).unwrap();
            doc.bonds[index].display = "wedge".into();
        }
    };
    draw(&mut doc, &left, 0.);
    draw(&mut doc, &right, 200.);
    let plan = plan(&doc, arrow).unwrap();
    assert_eq!(plan.hydrogen_moves.len(), 2);
    assert_eq!(
        pin_transfers(&doc, arrow, &plan, &[]).unwrap().ambiguous,
        Some(Ambiguity::NearTie)
    );
}
