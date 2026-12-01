use super::*;
use crate::{
    document::{Arrow, Point},
    reactions::{Participant, Reaction},
};

fn participant(id: u64) -> Participant {
    Participant {
        atoms: vec![id],
        coefficient: 1,
    }
}

fn add_reaction(doc: &mut Document, reactants: &[u64], products: &[u64]) {
    let arrow = doc.next_id();
    doc.arrows.push(Arrow::new(
        arrow,
        Point::new(60., 0.),
        Point::new(130., 0.),
        Default::default(),
        Default::default(),
    ));
    let mut reaction = Reaction::new(arrow);
    reaction.reactants = reactants.iter().copied().map(participant).collect();
    reaction.products = products.iter().copied().map(participant).collect();
    doc.reactions.push(reaction);
}

fn proposal(doc: &Document, assignments: Vec<(u64, u32)>) -> Proposal {
    Proposal {
        source: snapshot(doc),
        arrow: 0,
        assignments,
        origins: vec![],
        pairs: vec![],
        unmatched_reactants: 0,
        unmatched_products: 0,
        complete: true,
        multiple_best: false,
        score: Score::default(),
        states: 0,
    }
}

#[test]
fn proposal_validation_reports_the_first_invalid_assignment_in_either_order() {
    for (element, isotope) in [("O", 0), ("C", 13)] {
        let mut doc = Document::default();
        let duplicate = doc.add_atom("C", Point::new(0., 0.));
        let incompatible = doc.add_atom("C", Point::new(0., 90.));
        let same_side = doc.add_atom("C", Point::new(0., 180.));
        let opposite = doc.add_atom(element, Point::new(200., 90.));
        doc.atom_mut(same_side).unwrap().map_num = 11;
        doc.atom_mut(opposite).unwrap().map_num = 22;
        doc.atom_mut(opposite).unwrap().isotope = isotope;
        // Reaction order opposes the first assignment's error to catch a
        // validator that scans reactions before scanning assignments.
        add_reaction(&mut doc, &[incompatible], &[opposite]);
        add_reaction(&mut doc, &[duplicate, same_side], &[]);
        doc.validate().unwrap();
        let before = doc.clone();

        assert_eq!(
            proposal(&doc, vec![(duplicate, 11), (incompatible, 22)])
                .apply(&doc, true)
                .unwrap_err(),
            "Atom map 11 occurs twice on one reaction side; edit these labels first",
        );
        assert_eq!(
            proposal(&doc, vec![(incompatible, 22), (duplicate, 11)])
                .apply(&doc, true)
                .unwrap_err(),
            "Matching atom maps must have the same element and isotope",
        );
        assert_eq!(doc, before);
    }
}

#[test]
fn proposal_validation_checks_coefficient_then_uniqueness_then_cross_side_compatibility() {
    let mut doc = Document::default();
    let edited = doc.add_atom("C", Point::new(0., 0.));
    let same_side = doc.add_atom("C", Point::new(0., 90.));
    let opposite = doc.add_atom("O", Point::new(200., 0.));
    doc.atom_mut(same_side).unwrap().map_num = 11;
    doc.atom_mut(opposite).unwrap().map_num = 11;
    add_reaction(&mut doc, &[edited, same_side], &[opposite]);
    doc.reactions[0].reactants[0].coefficient = 2;
    doc.validate().unwrap();
    assert_eq!(
        proposal(&doc, vec![(edited, 11)])
            .apply(&doc, true)
            .unwrap_err(),
        "Atom maps require one drawn molecule per participant; expand coefficients in the affected reaction first",
    );

    doc.reactions[0].reactants[0].coefficient = 1;
    assert_eq!(
        proposal(&doc, vec![(edited, 11)])
            .apply(&doc, true)
            .unwrap_err(),
        "Atom map 11 occurs twice on one reaction side; edit these labels first",
    );

    doc.atom_mut(same_side).unwrap().map_num = 0;
    assert_eq!(
        proposal(&doc, vec![(edited, 11)])
            .apply(&doc, true)
            .unwrap_err(),
        "Matching atom maps must have the same element and isotope",
    );

    // Reapplying an unchanged map skips the coefficient check.
    doc.atom_mut(edited).unwrap().map_num = 11;
    doc.atom_mut(same_side).unwrap().map_num = 11;
    doc.reactions[0].reactants[0].coefficient = 2;
    assert_eq!(
        proposal(&doc, vec![(edited, 11)])
            .apply(&doc, true)
            .unwrap_err(),
        "Atom map 11 occurs twice on one reaction side; edit these labels first",
    );
}

fn atom(id: u64) -> Atom {
    Atom {
        id,
        element: "Fe".into(),
        isotope: 0,
        map: id as u32,
        charge: 0,
        h: 0,
        undrawn_h: 0,
        radical: 0,
    }
}
#[test]
fn dative_direction_is_compared_after_endpoint_mapping() {
    let source = Graph {
        atoms: vec![atom(1), atom(2)],
        edges: BTreeMap::from([(
            (0, 1),
            BondClass {
                order: 5,
                donor: Some(0),
                ring: false,
            },
        )]),
        aromatic: vec![],
        strict: false,
    };
    let target = Graph {
        atoms: vec![atom(3), atom(4)],
        edges: BTreeMap::from([(
            (0, 1),
            BondClass {
                order: 5,
                donor: Some(1),
                ring: false,
            },
        )]),
        aromatic: vec![],
        strict: false,
    };
    let fixed = HashMap::from([(0, 0), (1, 1)]);
    let changed = score(&source, &target, &fixed, false, &mut 0);
    assert_eq!(changed.adjacency, 1);
    assert_eq!(changed.unchanged_bonds, 0);
    assert_eq!(changed.changed_atoms, 2);
    let swapped = HashMap::from([(0, 1), (1, 0)]);
    let same = score(&source, &target, &swapped, false, &mut 0);
    assert_eq!(same.unchanged_bonds, 1);
    assert_eq!(same.changed_atoms, 0);
}
#[test]
fn augment_budget_is_checked_before_scanning_domains() {
    let domains = vec![vec![0, 1], vec![0, 1]];
    let mut work = 0;
    assert!(
        augment(
            0,
            &domains,
            &HashSet::new(),
            &mut HashSet::new(),
            &mut HashMap::new(),
            &mut work,
            Budget {
                states: 100,
                work: 0
            }
        )
        .is_err()
    );
    assert_eq!(work, 1);
}

/// A chain, or with `ring` a ring, of `n` carbons drawn from x = `x`.
fn carbons(doc: &mut Document, n: usize, ring: bool, x: f32) -> Vec<u64> {
    let ids: Vec<u64> = (0..n)
        .map(|i| doc.add_atom("C", Point::new(x + 40. * i as f32, 0.)))
        .collect();
    for pair in ids.windows(2) {
        doc.add_bond(pair[0], pair[1], 1, "plain");
    }
    if ring {
        doc.add_bond(ids[n - 1], ids[0], 1, "plain");
    }
    ids
}

#[test]
fn compare_keeps_only_bonds_of_the_same_order_and_ring_membership() {
    let mut doc = Document::default();
    let chain = carbons(&mut doc, 4, false, 0.);
    let ring = carbons(&mut doc, 4, true, 300.);
    let other = carbons(&mut doc, 4, true, 600.);
    let graph = |ids: &[u64]| Graph::compared(&doc, ids).unwrap();
    let kept = |a: &[u64], b: &[u64]| correspond(&graph(a), &graph(b), Budget::default(), |_, _| 0);
    assert_eq!(kept(&chain, &ring).kept, 0);
    let rings = kept(&ring, &other);
    assert_eq!(
        (rings.kept, rings.complete, rings.pairs.len()),
        (4, true, 4)
    );
}

#[test]
fn compare_breaks_ties_by_the_lowest_cost_not_by_id() {
    let mut doc = Document::default();
    let left = carbons(&mut doc, 6, true, 0.);
    let right = carbons(&mut doc, 6, true, 300.);
    let at = |ids: &[u64], id: u64| ids.iter().position(|x| *x == id).unwrap();
    // Every rotation and reflection keeps all six bonds; the cheapest pairs
    // each atom with the one three places on, reflected.
    let wanted = |l: u64| right[(6 + 3 - at(&left, l)) % 6];
    let found = correspond(
        &Graph::compared(&doc, &left).unwrap(),
        &Graph::compared(&doc, &right).unwrap(),
        Budget::default(),
        |l, r| u64::from(r != wanted(l)) * 100,
    );
    assert_eq!(found.kept, 6);
    assert!(found.complete);
    let expected: Vec<(u64, u64)> = left.iter().map(|l| (*l, wanted(*l))).collect();
    assert_eq!(found.pairs, expected);
    // Out of budget: unfinished, and no more work than allowed.
    let budget = Budget {
        states: 20_000,
        work: 50,
    };
    let short = correspond(
        &Graph::compared(&doc, &left).unwrap(),
        &Graph::compared(&doc, &right).unwrap(),
        budget,
        |_, _| 0,
    );
    assert!(!short.complete);
    assert!(short.work <= budget.work);
}

/// A pre-pin native drawing with the old [1,3] map already applied.
fn legacy_claisen() -> (Document, u64, Vec<u64>, Vec<u64>) {
    let mut doc = Document::default();
    let mut chain = |elements: [&str; 6], maps: [u32; 6], x| {
        let atoms: Vec<_> = elements
            .iter()
            .zip(maps)
            .enumerate()
            .map(|(i, (&e, map))| {
                let id = doc.add_atom(e, Point::new(x + 30. * i as f32, 0.));
                doc.atom_mut(id).unwrap().map_num = map;
                id
            })
            .collect();
        for (ends, order) in atoms.windows(2).zip([2, 1, 1, 1, 2]) {
            doc.add_bond(ends[0], ends[1], order, "plain");
        }
        atoms
    };
    let left = chain(["C", "C", "C", "O", "C", "C"], [1, 2, 3, 4, 5, 6], 0.);
    let right = chain(["C", "C", "C", "C", "C", "O"], [1, 2, 3, 6, 5, 4], 400.);
    add_reaction(&mut doc, &[], &[]);
    let r = doc.reactions.last_mut().unwrap();
    r.reactants = vec![Participant {
        atoms: left.clone(),
        coefficient: 1,
    }];
    r.products = vec![Participant {
        atoms: right.clone(),
        coefficient: 1,
    }];
    let arrow = r.arrow;
    let bytes = doc.file_json().unwrap();
    assert!(!String::from_utf8_lossy(&bytes).contains("map_origin"));
    (
        Document::from_native_file(&bytes).unwrap(),
        arrow,
        left,
        right,
    )
}

#[test]
fn one_pin_releases_a_wrong_complete_map_and_survives_native_save() {
    let (doc, arrow, l, r) = legacy_claisen();
    let wrong = propose(&doc, arrow, Budget::default()).unwrap();
    assert!(!wrong.score.six_center_cycle && wrong.pairs.contains(&(l[2], r[2])));
    let pin = (l[2], r[0]);
    let correct = remap(&doc, arrow, &[pin], Budget::default()).unwrap();
    assert!(correct.complete && !correct.multiple_best && correct.score.six_center_cycle);
    for score in [wrong.score, correct.score] {
        assert_eq!(
            (score.heavy_adjacency, score.adjacency, score.property_delta),
            (4, 4, 0)
        );
    }
    assert_eq!(
        (wrong.score.unchanged_bonds, correct.score.unchanged_bonds),
        (2, 0)
    );
    let expected: Vec<_> = l
        .iter()
        .copied()
        .zip([r[2], r[1], r[0], r[5], r[4], r[3]])
        .collect();
    assert_eq!(correct.pairs, expected);
    let mapped = correct.apply(&doc, false).unwrap();
    let reopened = Document::from_native_file(&mapped.file_json().unwrap()).unwrap();
    assert_eq!(mapped.current(), reopened);
    assert!(doc.has_legacy_map_numbers());
    assert!(!reopened.has_legacy_map_numbers());
    assert_eq!(mapped.file_version(), crate::document::MAP_PINS);
    assert!(doc.file_version() < crate::document::MAP_PINS);
    for atom in &reopened.atoms {
        assert_eq!(atom.map_origin.pinned(), [pin.0, pin.1].contains(&atom.id));
    }
    assert_eq!(reopened.atom(pin.1).unwrap().map_num, 3);
    assert_eq!(
        remap(&reopened, arrow, &[], Budget::default())
            .unwrap()
            .pairs,
        expected
    );
    assert!(remap(&reopened, arrow, &[(l[0], r[0])], Budget::default()).is_err());
    assert!(doc.atoms.iter().all(|a| !a.map_origin.pinned()));
}

#[test]
fn remap_refuses_incompatible_pins_and_returns_a_pinned_incumbent_at_the_state_limit() {
    let (doc, arrow, l, r) = legacy_claisen();
    assert!(
        remap(&doc, arrow, &[(l[2], r[5])], Budget::default())
            .unwrap_err()
            .to_string()
            .contains("same element and isotope")
    );
    let pin = (l[2], r[0]);
    let short = remap(
        &doc,
        arrow,
        &[pin],
        Budget {
            states: 0,
            ..Budget::default()
        },
    )
    .unwrap();
    assert!(!short.complete && short.pairs.contains(&pin));
    assert_eq!(short.pairs.len(), 6);
    assert!(short.apply(&doc, false).is_err());
    assert!(
        short
            .apply(&doc, true)
            .unwrap()
            .atom(pin.0)
            .unwrap()
            .map_origin
            .pinned()
    );
}

#[test]
fn remap_renumbers_both_neighbours_of_the_middle_step() {
    let (mut doc, arrow, l, r) = legacy_claisen();
    let mut copy = |atoms: &[u64], dy| {
        let mut extras = Vec::new();
        for &id in atoms {
            let atom = doc.atom(id).unwrap().clone();
            let new = doc.add_atom(&atom.element, atom.position.offset(0., dy));
            doc.atom_mut(new).unwrap().map_num = atom.map_num;
            extras.push(new);
        }
        for bond in doc.bonds.clone() {
            if let Some((i, j)) = atoms
                .iter()
                .position(|&a| a == bond.a)
                .zip(atoms.iter().position(|&a| a == bond.b))
            {
                doc.add_bond(extras[i], extras[j], bond.order, "plain");
            }
        }
        extras
    };
    let a = copy(&l, -100.);
    let d = copy(&r, 100.);
    for (left, right) in [(&a, &l), (&r, &d)] {
        add_reaction(&mut doc, &[], &[]);
        let rx = doc.reactions.last_mut().unwrap();
        rx.reactants = vec![Participant {
            atoms: left.clone(),
            coefficient: 1,
        }];
        rx.products = vec![Participant {
            atoms: right.clone(),
            coefficient: 1,
        }];
    }
    let doc = super::super::set_map(&doc, d[4], 5).unwrap();
    let fixed = doc.atom(d[4]).unwrap().clone();
    let pin = (l[2], r[0]);
    let proposal = remap(&doc, arrow, &[pin], Budget::default()).unwrap();
    assert!(proposal.score.six_center_cycle);
    let mapped = proposal.apply(&doc, false).unwrap();
    for (left, right) in [(&a, &l), (&r, &d)] {
        for (&x, &y) in left.iter().zip(right) {
            assert_eq!(
                mapped.atom(x).unwrap().map_num,
                mapped.atom(y).unwrap().map_num
            );
        }
    }
    assert_eq!(
        mapped.atom(l[2]).unwrap().map_num,
        mapped.atom(d[0]).unwrap().map_num
    );
    assert_eq!(mapped.atom(d[4]), Some(&fixed));
    assert_eq!(mapped.reactions, doc.reactions);
    // Close the return path. The two adjacent steps keep their pairs while
    // the far, automatically numbered return step absorbs the permutation.
    let mut cycle = doc.clone();
    add_reaction(&mut cycle, &[], &[]);
    let ret = cycle.reactions.last_mut().unwrap();
    ret.reactants = vec![Participant {
        atoms: d.clone(),
        coefficient: 1,
    }];
    ret.products = vec![Participant {
        atoms: a.clone(),
        coefficient: 1,
    }];
    let p = remap(&cycle, arrow, &[pin], Budget::default()).unwrap();
    let resolved = p.apply(&cycle, false).unwrap();
    assert!(p.score.six_center_cycle && p.pairs.contains(&pin));
    assert_eq!(resolved.atom(d[4]), Some(&fixed));
    for (&x, &y) in a.iter().zip(&l).chain(r.iter().zip(&d)) {
        assert_eq!(
            resolved.atom(x).unwrap().map_num,
            resolved.atom(y).unwrap().map_num
        );
    }
}

#[test]
fn remap_clears_only_released_labels_on_unmatched_atoms() {
    let mut doc = Document::default();
    let c = doc.add_atom("C", Point::default());
    let cl = doc.add_atom("Cl", Point::new(0., 90.));
    let o = doc.add_atom("O", Point::new(0., 180.));
    let product = doc.add_atom("C", Point::new(200., 0.));
    add_reaction(&mut doc, &[c, cl, o], &[product]);
    let arrow = doc.reactions[0].arrow;
    doc.atom_mut(cl).unwrap().map_num = 19;
    let doc = super::super::set_map(&doc, o, 23).unwrap();
    let proposal = remap(&doc, arrow, &[], Budget::default()).unwrap();
    assert_eq!(proposal.unmatched_reactants, 2);
    assert_eq!(proposal.number(cl), None);
    let result = proposal.apply(&doc, false).unwrap();
    assert_eq!(result.atom(cl).unwrap().map_num, 0);
    assert_eq!(result.atom(o), doc.atom(o));
    assert!(doc.atom(o).unwrap().map_origin.pinned());
}

#[test]
fn polar_and_rearranged_products_reach_but_do_not_match_the_six_center_test() {
    fn graph(smiles: &str) -> Graph {
        let mol = crate::chemistry::smiles::parse(smiles).unwrap().graph;
        let mut doc = Document::default();
        let ids: Vec<_> = mol
            .atoms
            .iter()
            .enumerate()
            .map(|(i, a)| {
                doc.add_atom(
                    crate::chemistry::ELEMENTS[usize::from(a.atomic_number)].symbol,
                    Point::new(30. * i as f32, 0.),
                )
            })
            .collect();
        for b in mol.bonds {
            doc.add_bond(ids[b.a], ids[b.b], b.order, "plain");
        }
        Graph::build(&doc, &ids, false).unwrap()
    }
    // Explicit chemical correspondences. An unchanged vinyl group supplies a
    // second π bond where needed, so the graph-level preflight actually passes.
    for (left, right, partners) in [
        ("ClCC=CC=C.O", "C=CC(O)C=C.Cl", &[6, 0, 1, 2, 4, 5, 3][..]), // SN2′
        ("CC(=O)CC=C", "C=C(O)CC=C", &[0, 1, 2, 3, 4, 5]),            // keto–enol
        ("C=CC(O)CC=C", "O=CCCCC=C", &[3, 2, 1, 0, 6, 5, 4]),         // oxy-Cope to aldehyde
        (
            "CC(O)(C)C(O)(C)C.C=C",
            "CC(=O)C(C)(C)C.O.C=C",
            &[0, 1, 2, 4, 3, 7, 5, 6, 8, 9],
        ), // pinacol
    ] {
        let (source, target) = (graph(left), graph(right));
        assert!(
            six_center_cycle::possible(&source, &target, partners.len()),
            "{left}"
        );
        let map = partners.iter().copied().enumerate().collect();
        assert!(
            !score(&source, &target, &map, true, &mut 0).six_center_cycle,
            "{left}"
        );
    }
}

#[test]
fn pair_pins_both_atoms_and_clearing_a_number_releases_its_pin() {
    use crate::{
        document::MapOrigin,
        reaction_mapping::{pair, set_map},
    };
    let (mut doc, arrow, l, r) = legacy_claisen();
    for a in &mut doc.atoms {
        a.map_num = 0;
    }
    let result = pair(&doc, arrow, &[l[2], r[0]]).unwrap();
    for id in [l[2], r[0]] {
        assert_eq!(result.atom(id).unwrap().map_origin, MapOrigin::User);
    }
    let result = set_map(&result, r[0], 0).unwrap();
    assert_eq!(
        result.atom(r[0]).unwrap().map_origin,
        MapOrigin::Unspecified
    );
    assert!(result.file_version() >= crate::document::MAP_PINS);
    let result = set_map(&result, l[2], 0).unwrap();
    assert!(result.file_version() < crate::document::MAP_PINS);
}

#[test]
fn reconstruction_keeps_existing_provenance_and_marks_a_new_imported_number() {
    use crate::{
        chemistry::document::{for_drawing, prepare},
        document::MapOrigin,
    };
    let mut doc = Document::default();
    let id = doc.add_atom("C", Point::default());
    for (old, new, origin, expected) in [
        (1, 1, MapOrigin::User, MapOrigin::User),
        (1, 1, MapOrigin::Automatic, MapOrigin::Automatic),
        (0, 2, MapOrigin::Unspecified, MapOrigin::Imported),
        (1, 2, MapOrigin::Automatic, MapOrigin::Imported),
    ] {
        let a = doc.atom_mut(id).unwrap();
        (a.map_num, a.map_origin) = (old, origin);
        let mut mol = prepare(&doc).unwrap();
        mol.state.metadata.atoms[0].map_number = new;
        let draft = for_drawing(&mol, &doc).unwrap();
        let labels = draft.labels().unwrap();
        let out = draft.finish(labels).unwrap();
        assert_eq!(out.atom(id).unwrap().map_origin, expected);
    }
}

#[test]
fn pair_reports_the_clear_first_error_for_imported_maps() {
    use crate::{document::MapOrigin, reaction_mapping::pair};
    let (mut doc, arrow, l, r) = legacy_claisen();
    for a in &mut doc.atoms {
        a.map_origin = MapOrigin::Imported;
    }
    let before = doc.clone();
    assert_eq!(
        pair(&doc, arrow, &[l[2], r[0]]).unwrap_err(),
        "These atoms have different maps; clear one before pairing"
    );
    assert_eq!(doc, before);
}

#[test]
fn only_user_pins_raise_the_native_floor() {
    use crate::document::{MAP_PINS, MapOrigin};
    let (mut doc, _, _, _) = legacy_claisen();
    let old_floor = doc.file_version();
    for origin in [MapOrigin::Automatic, MapOrigin::Imported, MapOrigin::User] {
        for a in &mut doc.atoms {
            a.map_origin = origin;
        }
        let reopened = Document::from_native_file(&doc.file_json().unwrap()).unwrap();
        assert_eq!(
            reopened.version,
            if origin == MapOrigin::User {
                MAP_PINS
            } else {
                old_floor
            }
        );
        assert!(reopened.atoms.iter().all(|a| a.map_origin == origin));
    }
}
