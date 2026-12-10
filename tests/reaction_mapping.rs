use reshiki::{
    atom_labels::{self, Number, Owner},
    document::{Document, History, Point},
    editing,
    engine::{ChemistryEngine, LocalEngine, Request},
    reaction_mapping::{self as mapping, Budget},
    reactions::Role,
};
async fn import(smiles: &str) -> Document {
    LocalEngine::default()
        .execute(Request::import("rsmi", smiles))
        .await
        .unwrap()
        .document
        .unwrap()
}
async fn output(doc: Document, format: &str) -> String {
    let mut request = Request::molecule("export", doc);
    request.format = Some(format.into());
    LocalEngine::default()
        .execute(request)
        .await
        .unwrap()
        .output
        .unwrap()
}
fn side(doc: &Document, role: Role) -> Vec<u64> {
    doc.reactions[0]
        .participants(role)
        .iter()
        .flat_map(|p| p.atoms.iter().copied())
        .collect()
}
#[tokio::test]
async fn oxidation_maps_changes_in_hydrogens_and_bond_order_without_changing_chemistry() {
    let mut doc = import("[CH3][CH2][OH]>>[CH3][CH]=O").await;
    let id = side(&doc, Role::Reactant)[0];
    doc.atom_mut(id).unwrap().display.number = Some(Number {
        text: "Cα".into(),
        offset: Some(Point::new(0., -35.)),
        style: atom_labels::number_style(),
    });
    let original = doc.clone();
    let expected = output(doc.clone(), "rsmi").await;
    let proposal = mapping::propose(&doc, doc.reactions[0].arrow, Budget::default()).unwrap();
    assert!(proposal.complete);
    assert!(!proposal.multiple_best);
    assert_eq!(proposal.pairs.len(), 3);
    let mapped = proposal.apply(&doc, false).unwrap();
    assert_eq!(doc, original);
    assert_eq!(
        mapped.atom(id).unwrap().display.number,
        original.atom(id).unwrap().display.number
    );
    assert!(
        atom_labels::indicators(&mapped)
            .iter()
            .any(|i| i.owner == Owner::Mapping(id))
    );
    assert!(
        atom_labels::indicators(&mapped)
            .iter()
            .any(|i| i.owner == Owner::Number(id) && i.text == "Cα")
    );
    let mut without_maps = mapped.clone();
    for a in &mut without_maps.atoms {
        a.map_num = 0;
    }
    assert_eq!(output(without_maps, "rsmi").await, expected);
    let mut history = History::default();
    let mut current = mapped.clone();
    history.commit(original.clone(), &current);
    history.undo(&mut current);
    assert_eq!(current, original);
    history.redo(&mut current);
    assert_eq!(current, mapped);
    let reopened: Document = serde_json::from_slice(&serde_json::to_vec(&mapped).unwrap()).unwrap();
    assert_eq!(reopened, mapped);
    let mut copied = Document::default();
    copied.atom_labels.maps = false;
    let copied_ids = editing::append(&mut copied, &mapped, Point::new(0., 180.));
    assert!(!copied_ids.is_empty());
    assert_eq!(
        atom_labels::indicators(&copied)
            .iter()
            .filter(|i| matches!(i.owner, Owner::Mapping(_)))
            .count(),
        6
    );
    for format in ["rxn", "rsmi"] {
        let encoded = output(mapped.clone(), format).await;
        let decoded = LocalEngine::default()
            .execute(Request::import(format, &encoded))
            .await
            .unwrap()
            .document
            .unwrap();
        assert_eq!(
            output(decoded, "rsmi").await,
            output(mapped.clone(), "rsmi").await
        );
    }
}
#[tokio::test]
async fn substitution_minimizes_changed_atoms_and_missing_coproducts_remain_unmatched() {
    let doc = import("CCBr.[OH-]>>CCO.[Br-]").await;
    let proposal = mapping::propose(&doc, doc.reactions[0].arrow, Budget::default()).unwrap();
    assert!(proposal.complete);
    assert!(!proposal.multiple_best);
    assert_eq!(proposal.pairs.len(), 4);
    let reactants = side(&doc, Role::Reactant);
    let products = side(&doc, Role::Product);
    assert!(proposal.pairs.contains(&(reactants[0], products[0])));
    assert!(proposal.pairs.contains(&(reactants[1], products[1])));
    let missing = import("CCBr>>CCO").await;
    let proposal =
        mapping::propose(&missing, missing.reactions[0].arrow, Budget::default()).unwrap();
    assert_eq!(proposal.pairs.len(), 2);
    assert_eq!(proposal.unmatched_reactants, 1);
    assert_eq!(proposal.unmatched_products, 1);
    let mapped = proposal.apply(&missing, true).unwrap();
    assert_eq!(mapped.atoms.iter().filter(|a| a.map_num == 0).count(), 2);
}
#[tokio::test]
async fn partial_anchors_isotopes_explicit_hydrogen_and_agents_are_respected() {
    let doc = import("[13CH3:17][CH2][OH].[H:29][Cl]>[Na+:91]>[13CH3][CH]=O.[H][Cl:30]").await;
    let proposal = mapping::propose(&doc, doc.reactions[0].arrow, Budget::default()).unwrap();
    let mapped = proposal.apply(&doc, true).unwrap();
    for (before, after) in doc.atoms.iter().zip(&mapped.atoms) {
        if before.map_num != 0 {
            assert_eq!(before.map_num, after.map_num);
        }
    }
    let agent = side(&doc, Role::Agent)[0];
    assert_eq!(mapped.atom(agent).unwrap().map_num, 91);
    assert!(
        !proposal
            .pairs
            .iter()
            .any(|(a, b)| *a == agent || *b == agent)
    );
    for (a, b) in &proposal.pairs {
        assert_eq!(doc.atom(*a).unwrap().element, doc.atom(*b).unwrap().element);
        assert_eq!(doc.atom(*a).unwrap().isotope, doc.atom(*b).unwrap().isotope);
    }
    assert!(
        proposal
            .pairs
            .iter()
            .any(|(a, _)| doc.atom(*a).unwrap().element == "H")
    );
    assert!(
        proposal
            .pairs
            .iter()
            .any(|(a, _)| doc.atom(*a).unwrap().isotope == 13)
    );
}
#[tokio::test]
async fn symmetry_budget_and_stale_proposals_need_review_and_never_mutate_the_source() {
    let doc = import("CC(O)C>>CC(=O)C").await;
    let before = doc.clone();
    let proposal = mapping::propose(&doc, doc.reactions[0].arrow, Budget::default()).unwrap();
    assert!(proposal.complete);
    assert!(proposal.multiple_best);
    assert!(proposal.apply(&doc, false).is_err());
    assert!(proposal.apply(&doc, true).is_ok());
    assert_eq!(doc, before);
    assert!(mapping::propose(&doc, doc.reactions[0].arrow, Budget { states: 0, work: 0 }).is_err());
    let limited = mapping::propose(
        &doc,
        doc.reactions[0].arrow,
        Budget {
            states: 0,
            work: 20_000_000,
        },
    )
    .unwrap();
    assert!(!limited.complete);
    assert_eq!(limited.pairs.len(), 4);
    assert!(limited.apply(&doc, false).is_err());
    assert_eq!(doc, before);
    let mut moved = doc.clone();
    moved.atoms[0].position.x += 1.;
    assert!(proposal.apply(&moved, true).is_err());
    let mut refreshed = doc.clone();
    refreshed.atoms[0].label_h = 99;
    assert!(proposal.current(&refreshed));
}
#[tokio::test]
async fn duplicate_map_classes_are_preserved_but_not_silently_remapped() {
    let mut doc = import("[CH3:1][CH2:2][OH:3]>>[CH3:1][CH:2]=[O:3]").await;
    let reactants = side(&doc, Role::Reactant);
    let before = doc.clone();
    assert!(mapping::set_map(&doc, reactants[1], 1).is_err());
    assert_eq!(doc, before);
    assert!(mapping::set_map(&doc, reactants[0], mapping::MAX_MAP + 1).is_err());
    doc.atom_mut(reactants[1]).unwrap().map_num = 1;
    doc.validate().unwrap();
    assert!(
        mapping::propose(&doc, doc.reactions[0].arrow, Budget::default())
            .unwrap_err()
            .contains("twice")
    );
    let json = serde_json::to_vec(&doc).unwrap();
    let restored: Document = serde_json::from_slice(&json).unwrap();
    assert_eq!(restored, doc);
    assert_eq!(
        atom_labels::indicators(&doc)
            .iter()
            .filter(|i| matches!(i.owner, Owner::Mapping(_)) && i.text == "1")
            .count(),
        3
    );
}
#[tokio::test]
async fn proper_rigid_alignment_preserves_all_bonds_and_stereochemical_identity() {
    let mut doc = import("[CH3:1][C@H:2]([OH:3])[Cl:4]>>[CH3:1][C@@H:2]([OH:3])[Cl:4]").await;
    let products = side(&doc, Role::Product);
    editing::transform(&mut doc, &products, editing::Transform::Rotate(77.));
    let original = doc.clone();
    let expected = output(doc.clone(), "rsmi").await;
    let aligned = mapping::align(&doc, doc.reactions[0].arrow).unwrap();
    assert_eq!(aligned.bonds, doc.bonds);
    for (a, b) in doc.atoms.iter().zip(&aligned.atoms) {
        assert_eq!(a.stereo, b.stereo);
        assert_eq!(a.depth, b.depth);
    }
    for a in &products {
        for b in &products {
            let before = doc
                .atom(*a)
                .unwrap()
                .position
                .distance(doc.atom(*b).unwrap().position);
            let after = aligned
                .atom(*a)
                .unwrap()
                .position
                .distance(aligned.atom(*b).unwrap().position);
            assert!((before - after).abs() < 0.001);
        }
    }
    assert_eq!(output(aligned.clone(), "rsmi").await, expected);
    assert_eq!(doc, original);
    let deltas: Vec<_> = products
        .iter()
        .map(|id| {
            let p = aligned.atom(*id).unwrap();
            let r = aligned
                .atoms
                .iter()
                .find(|a| side(&aligned, Role::Reactant).contains(&a.id) && a.map_num == p.map_num)
                .unwrap();
            Point::new(p.position.x - r.position.x, p.position.y - r.position.y)
        })
        .collect();
    for delta in deltas.windows(2) {
        assert!(delta[0].distance(delta[1]) < 0.001);
    }
}
/// Align, then require the last `+` to sit clear of both products, with one
/// product wholly before it and the other wholly after it along the arrow.
fn assert_product_plus_separates(doc: &Document) {
    let plus = doc
        .annotations
        .iter()
        .filter(|a| a.text == "+")
        .map(|a| a.id)
        .max_by(|a, b| {
            let x = |id| {
                let a = doc.annotations.iter().find(|a| a.id == id).unwrap();
                let arrow = &doc.arrows[0];
                let (dx, dy) = (arrow.end.x - arrow.start.x, arrow.end.y - arrow.start.y);
                a.position.x * dx + a.position.y * dy
            };
            x(*a).total_cmp(&x(*b))
        })
        .unwrap();
    let aligned = mapping::align(doc, doc.reactions[0].arrow).unwrap();
    let arrow = &aligned.arrows[0];
    let length = arrow.start.distance(arrow.end);
    let axis = Point::new(
        (arrow.end.x - arrow.start.x) / length,
        (arrow.end.y - arrow.start.y) / length,
    );
    let along = |p: Point| p.x * axis.x + p.y * axis.y;
    let plus = aligned.annotations.iter().find(|a| a.id == plus).unwrap();
    let (w, h) = plus.size();
    let centre = plus.position.offset(w / 2., h / 2.);
    let sides: Vec<_> = aligned.reactions[0]
        .products
        .iter()
        .map(|part| {
            let points: Vec<_> = part
                .atoms
                .iter()
                .map(|id| aligned.atom(*id).unwrap().position)
                .collect();
            for p in &points {
                assert!(p.distance(centre) > 20., "+ at {centre:?} crowds {p:?}");
            }
            let before = points.iter().all(|p| along(*p) < along(centre));
            let after = points.iter().all(|p| along(*p) > along(centre));
            assert!(before || after, "+ at {centre:?} is inside a product");
            before
        })
        .collect();
    assert_ne!(
        sides[0], sides[1],
        "+ at {centre:?} is not between the products"
    );
    // Aligning an aligned scheme changes nothing.
    let again = mapping::align(&aligned, aligned.reactions[0].arrow).unwrap();
    for (a, b) in aligned.atoms.iter().zip(&again.atoms) {
        assert!(
            a.position.distance(b.position) < 0.01,
            "atom {} drifted",
            a.id
        );
    }
    for (a, b) in aligned.annotations.iter().zip(&again.annotations) {
        assert!(
            a.position.distance(b.position) < 0.01,
            "text {} drifted",
            a.id
        );
    }
}
#[tokio::test]
async fn alignment_keeps_the_product_plus_between_its_participants() {
    // Issue #335: HCl moved left of the amide but the `+` stayed on the right.
    let mut doc = import(
        "[CH3:1][C:2](=[O:3])[Cl:4].[CH3:6][C@H:7]([NH2:5])[C:8](=[O:9])[O:10][CH3:11]>>[CH3:1][C:2](=[O:3])[NH:5][C@@H:7]([CH3:6])[C:8](=[O:9])[O:10][CH3:11].[ClH:4]",
    )
    .await;
    let amide = doc.reactions[0].products[0].atoms.clone();
    editing::transform(&mut doc, &amide, editing::Transform::Rotate(60.));
    assert_product_plus_separates(&doc);
    // A vertical scheme reads along its arrow, not along x.
    let all = doc.reactions[0].ids();
    editing::transform(&mut doc, &all, editing::Transform::Rotate(90.));
    assert_product_plus_separates(&doc);
}

#[tokio::test]
async fn hydrogen_chloride_alignment_reflows_its_reaction_separator_atomically() {
    use reshiki::{abbreviations::LabelAlignment, scene, transaction};
    let mut doc = import("CC(=O)Cl.C[C@H](N)C(=O)OC>>CC(=O)N[C@@H](C)C(=O)OC.Cl").await;
    let chloride = doc.reactions[0]
        .products
        .iter()
        .find(|part| part.atoms.len() == 1 && doc.atom(part.atoms[0]).unwrap().element == "Cl")
        .unwrap()
        .atoms[0];
    assert_eq!(doc.atom(chloride).unwrap().label_h, 1);
    let text_x = |doc: &Document, text: &str| {
        let atom = doc.atom(chloride).unwrap().position;
        scene::primitives(doc)
            .into_iter()
            .filter_map(|primitive| match primitive {
                scene::Primitive::Text {
                    position,
                    text: run,
                    ..
                } if run == text => Some(position),
                _ => None,
            })
            .min_by(|a, b| a.distance(atom).total_cmp(&b.distance(atom)))
            .unwrap()
            .x
    };
    assert!(
        text_x(&doc, "H") < text_x(&doc, "Cl"),
        "import must read HCl"
    );

    // Put H on the far side first, then grow it back towards the product '+'.
    let before = doc.clone();
    atom_labels::set_alignment(&mut doc, chloride, LabelAlignment::Left);
    transaction::apply(&mut doc, &mut History::default(), before, false).unwrap();
    assert!(text_x(&doc, "H") > text_x(&doc, "Cl"));
    let before = doc.clone();
    let plus = doc.reactions[0]
        .annotations
        .iter()
        .filter_map(|id| doc.annotations.iter().find(|a| a.id == *id))
        .filter(|annotation| annotation.text.trim() == "+")
        .max_by(|a, b| a.position.x.total_cmp(&b.position.x))
        .unwrap()
        .id;
    atom_labels::set_alignment(&mut doc, chloride, LabelAlignment::Right);
    let mut history = History::default();
    transaction::apply(&mut doc, &mut history, before.clone(), false).unwrap();
    assert!(text_x(&doc, "H") < text_x(&doc, "Cl"));

    let annotation = doc.annotations.iter().find(|a| a.id == plus).unwrap();
    let layout = reshiki::typography::layout(&annotation.text, &annotation.format);
    let plus_ink = layout
        .fragments
        .iter()
        .flat_map(|fragment| {
            reshiki::style::text_ink_boxes(&fragment.text, fragment.style.size(), &fragment.style)
                .into_iter()
                .map(move |(lo, hi)| {
                    (
                        annotation.position.x + fragment.position.x + lo.x,
                        annotation.position.x + fragment.position.x + hi.x,
                    )
                })
        })
        .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), (a, b)| {
            (lo.min(a), hi.max(b))
        });
    let mut extents: Vec<_> = doc.reactions[0]
        .products
        .iter()
        .map(|part| {
            let atoms = part
                .atoms
                .iter()
                .map(|id| doc.atom(*id).unwrap().position.x);
            let labels = scene::participant_label_ink_boxes(&doc, &part.atoms)
                .into_iter()
                .flat_map(|(lo, hi)| [lo.x, hi.x]);
            atoms
                .chain(labels)
                .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), x| {
                    (lo.min(x), hi.max(x))
                })
        })
        .collect();
    extents.sort_by(|a, b| a.0.total_cmp(&b.0));
    let clearance = doc.drawing_style.world(doc.drawing_style.margin_width_pt);
    assert!(plus_ink.0 - extents[0].1 >= clearance - 0.01);
    assert!(extents[1].0 - plus_ink.1 >= clearance - 0.01);
    assert_ne!(
        annotation.position,
        before
            .annotations
            .iter()
            .find(|a| a.id == plus)
            .unwrap()
            .position,
        "the sign follows the changed label ink",
    );
    let edited = doc.clone();
    assert!(history.undo(&mut doc));
    assert_eq!(doc, before);
    assert!(!history.can_undo());
    assert!(history.redo(&mut doc));
    assert_eq!(doc, edited);
}
#[tokio::test]
#[ignore = "Writes disposable before/after drawings for native GUI verification"]
async fn write_reaction_mapping_gui_fixtures() {
    let directory = std::path::Path::new("tests/fixtures/reaction-mapping");
    std::fs::create_dir_all(directory).unwrap();
    for (name, smiles) in [
        ("mapped-import", "[CH3:1][OH:2]>O>[CH2:1]=[O:2]"),
        ("oxidation", "[CH3][CH2][OH]>>[CH3][CH]=O"),
        ("substitution", "CCBr.[OH-]>>CCO.[Br-]"),
        ("symmetry", "CC(O)C>>CC(=O)C"),
    ] {
        let mut doc = import(smiles).await;
        let id = side(&doc, Role::Reactant)[0];
        doc.atom_mut(id).unwrap().display.number = Some(Number {
            text: "Cα".into(),
            offset: None,
            style: atom_labels::number_style(),
        });
        std::fs::write(
            directory.join(format!("{name}-before.rsk")),
            serde_json::to_vec_pretty(&doc).unwrap(),
        )
        .unwrap();
        let proposal = mapping::propose(&doc, doc.reactions[0].arrow, Budget::default()).unwrap();
        let mapped = proposal.apply(&doc, true).unwrap();
        let aligned = mapping::align(&mapped, mapped.reactions[0].arrow).unwrap();
        std::fs::write(
            directory.join(format!("{name}-after.rsk")),
            serde_json::to_vec_pretty(&aligned).unwrap(),
        )
        .unwrap();
    }
}

fn multistep_shared_intermediate() -> (Document, u64, u64, u64) {
    use reshiki::{
        document::Arrow,
        reactions::{Participant, Reaction},
    };
    let mut doc = Document::default();
    let a = doc.add_atom("C", Point::new(0., 0.));
    let x = doc.add_atom("C", Point::new(200., 0.));
    let y = doc.add_atom("C", Point::new(200., 90.));
    let z = doc.add_atom("C", Point::new(400., 0.));
    doc.atom_mut(y).unwrap().map_num = 1;
    doc.atom_mut(z).unwrap().map_num = 1;
    let first = doc.next_id();
    doc.arrows.push(Arrow::new(
        first,
        Point::new(60., 0.),
        Point::new(130., 0.),
        Default::default(),
        Default::default(),
    ));
    let second = doc.next_id();
    doc.arrows.push(Arrow::new(
        second,
        Point::new(260., 0.),
        Point::new(330., 0.),
        Default::default(),
        Default::default(),
    ));
    let participant = |id| Participant {
        atoms: vec![id],
        coefficient: 1,
    };
    let mut r1 = Reaction::new(first);
    r1.reactants.push(participant(a));
    r1.products.push(participant(x));
    let mut r2 = Reaction::new(second);
    r2.reactants.extend([participant(x), participant(y)]);
    r2.products.push(participant(z));
    doc.reactions = vec![r1, r2];
    doc.validate().unwrap();
    (doc, first, a, x)
}
#[test]
fn automatic_and_manual_pairing_reserve_fresh_maps_across_shared_reaction_steps() {
    let (doc, arrow, a, x) = multistep_shared_intermediate();
    let before = doc.clone();
    let proposal = mapping::propose(&doc, arrow, Budget::default()).unwrap();
    let mapped = proposal.apply(&doc, false).unwrap();
    assert_eq!(mapped.atom(a).unwrap().map_num, 2);
    assert_eq!(mapped.atom(x).unwrap().map_num, 2);
    assert_eq!(mapped.atom(3).unwrap().map_num, 1);
    assert_eq!(mapped.atom(4).unwrap().map_num, 1);
    let paired = mapping::pair(&doc, arrow, &[a, x]).unwrap();
    assert_eq!(paired.atom(x).unwrap().map_num, 2);
    assert_eq!(doc, before);
}
#[test]
fn inherited_maps_that_conflict_in_another_reaction_are_rejected_without_mutation() {
    let (mut doc, arrow, a, x) = multistep_shared_intermediate();
    doc.atom_mut(a).unwrap().map_num = 1;
    let before = doc.clone();
    let history = History::default();
    let error = mapping::propose(&doc, arrow, Budget::default()).unwrap_err();
    assert!(error.contains("twice"));
    assert!(mapping::pair(&doc, arrow, &[a, x]).is_err());
    assert_eq!(doc, before);
    assert!(!history.can_undo());
}
#[test]
fn old_documents_show_derived_maps_and_manual_numbers_remain_independent() {
    let mut doc = Document::default();
    let a = doc.add_atom("C", Point::new(10., 20.));
    doc.atom_mut(a).unwrap().map_num = 17;
    doc.atom_mut(a).unwrap().display.number = Some(Number {
        text: "Cα".into(),
        offset: Some(Point::new(0., -40.)),
        style: atom_labels::number_style(),
    });
    let mut legacy = serde_json::to_value(&doc).unwrap();
    legacy["atom_labels"]
        .as_object_mut()
        .unwrap()
        .remove("maps");
    let mut reopened: Document = serde_json::from_value(legacy).unwrap();
    assert!(reopened.atom_labels.maps);
    let indicators = atom_labels::indicators(&reopened);
    let custom = indicators
        .iter()
        .find(|i| i.owner == Owner::Number(a))
        .unwrap();
    let map = indicators
        .iter()
        .find(|i| i.owner == Owner::Mapping(a))
        .unwrap();
    assert_eq!(custom.text, "Cα");
    assert_eq!(map.text, "17");
    assert!(
        (custom.center.x - map.center.x).abs() > (custom.width + map.width) / 2.
            || (custom.center.y - map.center.y).abs() > (custom.height + map.height) / 2.
    );
    Owner::Mapping(a).set_offset(&mut reopened, Some(Point::new(30., 0.)));
    editing::transform_about(&mut reopened, &[a], Point::new(10., 20.), 1., 90.);
    let center = atom_labels::indicators(&reopened)
        .into_iter()
        .find(|i| i.owner == Owner::Mapping(a))
        .unwrap()
        .center;
    assert!(center.distance(Point::new(10., 50.)) < 0.001);
    reopened.atom_mut(a).unwrap().map_num = 19;
    assert!(
        atom_labels::indicators(&reopened)
            .iter()
            .any(|i| i.owner == Owner::Mapping(a) && i.text == "19")
    );
    reopened.atom_labels.maps = false;
    assert!(
        atom_labels::indicators(&reopened)
            .iter()
            .all(|i| i.owner != Owner::Mapping(a))
    );
    assert_eq!(reopened.atom(a).unwrap().map_num, 19);
}
#[tokio::test]
async fn symmetric_ring_anchors_resolve_only_the_constraints_they_supply() {
    let mut doc = import("C1CCCCC1>>C1=CCCCC1").await;
    let arrow = doc.reactions[0].arrow;
    let reactants = side(&doc, Role::Reactant);
    let products = side(&doc, Role::Product);
    let proposal = mapping::propose(&doc, arrow, Budget::default()).unwrap();
    assert!(proposal.complete);
    assert!(proposal.multiple_best);
    doc = mapping::pair(&doc, arrow, &[reactants[0], products[0]]).unwrap();
    let proposal = mapping::propose(&doc, arrow, Budget::default()).unwrap();
    assert!(proposal.complete);
    assert!(proposal.multiple_best);
    doc = mapping::pair(&doc, arrow, &[reactants[1], products[1]]).unwrap();
    let proposal = mapping::propose(&doc, arrow, Budget::default()).unwrap();
    assert!(proposal.complete);
    assert!(!proposal.multiple_best);
}

#[test]
fn newly_mapped_shared_participants_with_nonunit_coefficients_are_rejected_atomically() {
    let (mut doc, arrow, a, x) = multistep_shared_intermediate();
    for atom in &mut doc.atoms {
        atom.map_num = 0;
    }
    doc.reactions[1].reactants[0].coefficient = 2;
    doc.validate().unwrap();
    let before = doc.clone();
    assert!(
        mapping::propose(&doc, arrow, Budget::default())
            .unwrap_err()
            .contains("coefficients")
    );
    assert!(
        mapping::pair(&doc, arrow, &[a, x])
            .unwrap_err()
            .contains("coefficients")
    );
    assert!(
        mapping::set_map(&doc, x, 7)
            .unwrap_err()
            .contains("coefficients")
    );
    assert_eq!(doc, before);
}

#[tokio::test]
async fn aromatic_kekule_mapping_uses_adjacent_anchors_without_repainting_the_graph() {
    use std::collections::BTreeSet;

    let mut doc = import("[cH:41]1[cH:42]cccc1>>[CH:41]1=[CH:42]C=CC=C1").await;
    let reactants = side(&doc, Role::Reactant);
    let products = side(&doc, Role::Product);
    assert_eq!(doc.atoms.len(), 12);
    assert_eq!(doc.bonds.len(), 12);
    assert_eq!(reactants.len(), 6);
    assert_eq!(products.len(), 6);
    for ids in [&reactants, &products] {
        // Independently pin each input's six-cycle in SMILES traversal order.
        let expected_edges: BTreeSet<_> = ids
            .iter()
            .zip(ids.iter().cycle().skip(1))
            .map(|(&a, &b)| (a.min(b), a.max(b)))
            .collect();
        let bonds: Vec<_> = doc
            .bonds
            .iter()
            .filter(|b| ids.contains(&b.a) && ids.contains(&b.b))
            .collect();
        assert_eq!(bonds.len(), 6);
        assert_eq!(
            bonds
                .iter()
                .map(|b| (b.a.min(b.b), b.a.max(b.b)))
                .collect::<BTreeSet<_>>(),
            expected_edges
        );
        assert_eq!(bonds.iter().filter(|b| b.order == 1).count(), 3);
        assert_eq!(bonds.iter().filter(|b| b.order == 2).count(), 3);
        for (index, &id) in ids.iter().enumerate() {
            let atom = doc.atom(id).unwrap();
            assert_eq!(atom.element, "C");
            assert_eq!(atom.charge, 0);
            assert_eq!(atom.isotope, 0);
            assert_eq!(atom.map_num, [41, 42, 0, 0, 0, 0][index]);
        }
    }

    // Import depicts both rings as Kekulé bonds. Use the public identity-checked
    // display edit so this fixture really contains different stored bond orders.
    doc = reshiki::chemistry::document::aromatic_display(&doc, &reactants)
        .unwrap()
        .finish()
        .unwrap()
        .document;
    assert_eq!(
        doc.bonds
            .iter()
            .filter(|b| reactants.contains(&b.a) && b.order == 4)
            .count(),
        6
    );
    assert_eq!(
        doc.bonds
            .iter()
            .filter(|b| products.contains(&b.a) && matches!(b.order, 1 | 2))
            .count(),
        6
    );
    doc.atom_labels.maps = true;
    let visible = reactants[0];
    let hidden = reactants[1];
    let display = &mut doc.atom_mut(visible).unwrap().display.mapping;
    display.show = Some(true);
    display.offset = Some(Point::new(-11., 23.));
    display.style.bold = true;
    display.style.size_pt = 11.;
    display.style.color = reshiki::palette::Color::Custom([31, 78, 121]);
    doc.atom_mut(hidden).unwrap().display.mapping.show = Some(false);
    let original = doc.clone();

    // Ordered adjacent anchors fix a six-cycle uniquely: a graph automorphism
    // fixing both vertices individually cannot reflect or rotate the ring.
    let mut expected_pairs: Vec<_> = reactants.iter().copied().zip(products).collect();
    expected_pairs.sort_unstable();
    let proposal = mapping::propose(&doc, doc.reactions[0].arrow, Budget::default()).unwrap();
    assert!(proposal.complete);
    assert!(!proposal.multiple_best);
    assert_eq!(proposal.unmatched_reactants, 0);
    assert_eq!(proposal.unmatched_products, 0);
    assert_eq!(proposal.pairs, expected_pairs);
    // Correct pairing alone is insufficient: aromatic perception must make all
    // six corresponding chemical bonds unchanged despite the stored 4 vs 1/2.
    assert_eq!(proposal.score.heavy_adjacency, 6);
    assert_eq!(proposal.score.adjacency, 6);
    assert_eq!(proposal.score.unchanged_bonds, 6);
    assert_eq!(proposal.score.changed_atoms, 0);
    assert_eq!(proposal.score.property_delta, 0);
    let mapped = proposal.apply(&doc, false).unwrap();
    assert_eq!(doc, original);
    for &(a, b) in &expected_pairs {
        let left = mapped.atom(a).unwrap().map_num;
        assert_ne!(left, 0);
        assert_eq!(left, mapped.atom(b).unwrap().map_num);
    }
    assert_eq!(
        mapped
            .atoms
            .iter()
            .map(|a| a.map_num)
            .collect::<BTreeSet<_>>()
            .len(),
        6
    );
    // Only fresh map assignments may change; original anchors, IDs, all atom
    // chemistry/coordinates, bond orders/styles and other document data survive.
    let mut restored_maps = mapped.clone();
    for (after, before) in restored_maps.atoms.iter_mut().zip(&original.atoms) {
        if before.map_num != 0 {
            assert_eq!(after.map_num, before.map_num);
        }
        if before.map_num == 0 {
            assert_eq!(after.map_origin, reshiki::document::MapOrigin::Automatic);
        } else {
            assert_eq!(after.map_origin, before.map_origin);
        }
        after.map_num = before.map_num;
        after.map_origin = before.map_origin;
    }
    assert_eq!(mapped.bonds, original.bonds);
    assert_eq!(restored_maps, original);
    let indicators = atom_labels::indicators(&mapped);
    let label = indicators
        .iter()
        .find(|i| i.owner == Owner::Mapping(visible))
        .unwrap();
    assert_eq!(label.text, "41");
    assert_eq!(
        label.center,
        original.atom(visible).unwrap().position.offset(-11., 23.)
    );
    assert_eq!(
        label.style,
        original.atom(visible).unwrap().display.mapping.style
    );
    assert!(!indicators.iter().any(|i| i.owner == Owner::Mapping(hidden)));

    // Use the edit-finalization API used by the app, not a raw history-only copy.
    let mut history = History::default();
    let mut current = mapped.clone();
    assert!(
        reshiki::transaction::apply(&mut current, &mut history, original.clone(), false)
            .unwrap()
            .recorded
    );
    assert_eq!(current, mapped);
    assert!(history.undo(&mut current));
    assert_eq!(current, original);
    assert!(!history.can_undo());
    assert!(history.redo(&mut current));
    assert_eq!(current, mapped);
    assert!(!history.can_redo());
}

type Pairs = std::collections::BTreeSet<(usize, usize)>;
/// The bonds an automatic map forms, breaks and re-orders, as pairs of
/// reactant atom positions in SMILES order. A broken bond may lead to an
/// unmatched atom; a bond between two unmatched atoms is not listed.
async fn reaction_centre(smiles: &str) -> (mapping::Proposal, [Pairs; 3]) {
    centre(&import(smiles).await)
}
fn centre(doc: &Document) -> (mapping::Proposal, [Pairs; 3]) {
    let proposal = mapping::propose(doc, doc.reactions[0].arrow, Budget::default()).unwrap();
    assert!(proposal.complete);
    let changes = changes_for(doc, &proposal);
    (proposal, changes)
}
fn changes_for(doc: &Document, proposal: &mapping::Proposal) -> [Pairs; 3] {
    let reactants = side(doc, Role::Reactant);
    let products = side(doc, Role::Product);
    let position = |id: u64| reactants.iter().position(|r| *r == id);
    let source = |product: u64| {
        let pair = proposal.pairs.iter().find(|(_, p)| *p == product)?;
        position(pair.0)
    };
    let target = |reactant: u64| {
        proposal
            .pairs
            .iter()
            .find(|(r, _)| *r == reactant)
            .map(|p| p.1)
    };
    let order = |a: u64, b: u64| {
        doc.bonds
            .iter()
            .find(|x| (x.a, x.b) == (a, b) || (x.b, x.a) == (a, b))
            .map(|x| x.order)
    };
    let pair = |a: usize, b: usize| (a.min(b), a.max(b));
    let [mut formed, mut broken, mut reordered] = [Pairs::new(), Pairs::new(), Pairs::new()];
    for bond in &doc.bonds {
        if products.contains(&bond.a) {
            let (Some(a), Some(b)) = (source(bond.a), source(bond.b)) else {
                continue;
            };
            match order(reactants[a], reactants[b]) {
                None => formed.insert(pair(a, b)),
                Some(o) if o != bond.order => reordered.insert(pair(a, b)),
                Some(_) => false,
            };
        } else if reactants.contains(&bond.a) {
            let (a, b) = (target(bond.a), target(bond.b));
            if (a.is_some() || b.is_some()) && a.zip(b).and_then(|(a, b)| order(a, b)).is_none() {
                broken.insert(pair(position(bond.a).unwrap(), position(bond.b).unwrap()));
            }
        }
    }
    [formed, broken, reordered]
}
fn pairs<const N: usize>(list: [(usize, usize); N]) -> Pairs {
    list.into_iter().collect()
}
#[tokio::test]
async fn diels_alder_moves_the_double_bond_to_the_inner_diene_carbons() {
    // The integration walkthrough's reactions. Butadiene is atoms 0–3; its
    // ends bond to the dienophile's carbons and the product alkene joins the
    // inner pair 1–2. Either end may take either dienophile carbon.
    for smiles in [
        "C=CC=C.C=C>>C1CC=CCC1",
        "C=CC=C.C=CC(=O)OC>>COC(=O)C1CC=CCC1",
    ] {
        let (proposal, [formed, broken, reordered]) = reaction_centre(smiles).await;

        assert!(proposal.multiple_best);
        assert!(
            [pairs([(0, 4), (3, 5)]), pairs([(0, 5), (3, 4)])].contains(&formed),
            "{smiles}: formed {formed:?}"
        );
        assert_eq!(broken, Pairs::new(), "{smiles}");
        assert_eq!(
            reordered,
            pairs([(0, 1), (1, 2), (2, 3), (4, 5)]),
            "{smiles}"
        );
    }
    // Isoprene + methyl acrylate → the "para" adduct: one correct map.
    let (proposal, [formed, broken, reordered]) =
        reaction_centre("C=C(C)C=C.C=CC(=O)OC>>COC(=O)C1CC=C(C)CC1").await;
    assert!(!proposal.multiple_best);
    assert_eq!(formed, pairs([(0, 5), (4, 6)]));
    assert_eq!(broken, Pairs::new());
    assert_eq!(reordered, pairs([(0, 1), (1, 3), (3, 4), (5, 6)]));
}
#[tokio::test]
async fn esterification_keeps_the_carbonyl_and_joins_acyl_carbon_to_oxygen() {
    // Acid chloride: the alcohol oxygen becomes the ester oxygen.
    let (proposal, [formed, broken, reordered]) =
        reaction_centre("CC(=O)Cl.OCC>>CC(=O)OCC.Cl").await;
    assert!(!proposal.multiple_best);
    assert_eq!(formed, pairs([(1, 4)]));
    assert_eq!(broken, pairs([(1, 3)]));
    assert_eq!(reordered, Pairs::new());

    // Fischer: the carbonyl stays and one C–O bond swaps. Which oxygen leaves
    // as water is a true graph tie (only ¹⁸O labelling tells), so the map asks
    // for review.
    let (proposal, [formed, broken, reordered]) = reaction_centre("CC(=O)O.OCC>>CC(=O)OCC.O").await;
    assert!(proposal.multiple_best);
    assert!(
        [
            [pairs([(1, 4)]), pairs([(1, 3)])],
            [pairs([(3, 5)]), pairs([(4, 5)])]
        ]
        .contains(&[formed.clone(), broken.clone()]),
        "formed {formed:?}, broken {broken:?}"
    );
    assert_eq!(reordered, Pairs::new());
}
#[tokio::test]
async fn suzuki_coupling_joins_the_two_ipso_carbons() {
    let (_, [formed, broken, _]) =
        reaction_centre("Cc1ccc(Br)cc1.OB(O)c1ccccc1>>Cc1ccc(-c2ccccc2)cc1").await;
    assert_eq!(formed, pairs([(4, 11)]));
    assert_eq!(broken, pairs([(4, 5), (9, 11)]));
}
#[tokio::test]
async fn sn2_bonds_the_nucleophile_to_the_carbon_that_lost_the_halide() {
    let (proposal, [formed, broken, reordered]) =
        reaction_centre("CCCBr.[C-]#N>>CCCC#N.[Br-]").await;
    assert!(!proposal.multiple_best);
    assert_eq!(formed, pairs([(2, 4)]));
    assert_eq!(broken, pairs([(2, 3)]));
    assert_eq!(reordered, Pairs::new());
}
#[tokio::test]
async fn aldol_bonds_one_alpha_carbon_to_the_other_carbonyl_carbon() {
    // Two acetaldehydes (0–2, 3–5) → 3-hydroxybutanal; either may be the enol.
    let (_, [formed, broken, reordered]) = reaction_centre("CC=O.CC=O>>CC(O)CC=O").await;
    assert!(
        [
            [pairs([(1, 3)]), pairs([(1, 2)])],
            [pairs([(0, 4)]), pairs([(4, 5)])]
        ]
        .contains(&[formed.clone(), reordered.clone()]),
        "formed {formed:?}, reordered {reordered:?}"
    );
    assert_eq!(broken, Pairs::new());
}
#[tokio::test]
async fn hydrogens_drawn_as_atoms_count_like_hydrogens_in_labels() {
    // Penta-1,3-diene → pent-2-ene reduces the terminal C4=C5 bond. Drawing
    // two of the product's hydrogens as atoms must not change that.
    let mut doc = import("CC=CC=C>>CC=CCC").await;
    let products = side(&doc, Role::Product);
    for &carbon in [products[0], products[3]].iter() {
        let at = doc.atom(carbon).unwrap().position;
        let h = doc.add_atom("H", Point::new(at.x, at.y - 40.));
        doc.add_bond(carbon, h, 1, "plain");
        doc.reactions[0].products[0].atoms.push(h);
    }
    doc.validate().unwrap();
    let (_, [formed, broken, reordered]) = centre(&doc);
    assert_eq!(formed, Pairs::new());
    assert_eq!(broken, Pairs::new());
    assert_eq!(reordered, pairs([(3, 4)]));
}
#[tokio::test]
async fn reducing_several_triple_bonds_maps_within_the_default_budget() {
    let (proposal, [formed, broken, reordered]) = reaction_centre(
        "FCC=CC.FC=CCC.FCCC=C.FCC#CC.FCCC#C.FC#CCC.CC(C#CC#CC#C)CC>>\
         FCC=CC.FC=CCC.FCCC=C.FCC#CC.FCCC#C.FC#CCC.CC(CCCCCC)CC",
    )
    .await;
    assert!(proposal.complete);
    assert_eq!(formed, Pairs::new());
    assert_eq!(broken, Pairs::new());
    // Only the last molecule's three triple bonds change.
    assert_eq!(reordered, pairs([(32, 33), (34, 35), (36, 37)]));
}

#[tokio::test]
async fn claisen_and_six_pi_ring_closure_shift_all_pi_bonds() {
    let (p, edits) = reaction_centre("C=CCOC=C>>C=CCCC=O").await;
    assert!(!p.multiple_best);
    assert_eq!(
        edits,
        [
            pairs([(0, 5)]),
            pairs([(2, 3)]),
            pairs([(0, 1), (1, 2), (3, 4), (4, 5)])
        ]
    );
    let (p, edits) = reaction_centre("C=CC=CC=C>>C1C=CC=CC1").await;
    assert!(p.multiple_best);
    assert_eq!(
        edits,
        [
            pairs([(0, 5)]),
            pairs([]),
            pairs([(0, 1), (1, 2), (2, 3), (3, 4), (4, 5)])
        ]
    );
}

#[tokio::test]
async fn a_pin_distinguishes_degenerate_cope_from_unchanged_hexadiene() {
    let doc = import("C=CCCC=C>>C=CCCC=C").await;
    let (unmarked, edits) = centre(&doc);
    assert!(unmarked.multiple_best);
    assert_eq!(edits, [pairs([]), pairs([]), pairs([])]);
    assert_eq!(centre(&doc).0.pairs, unmarked.pairs);
    let (left, right) = (side(&doc, Role::Reactant), side(&doc, Role::Product));
    let anchored = mapping::remap(
        &doc,
        doc.reactions[0].arrow,
        &[(left[2], right[0])],
        Budget::default(),
    )
    .unwrap();
    assert!(!anchored.multiple_best);
    assert_eq!(
        changes_for(&doc, &anchored),
        [
            pairs([(0, 5)]),
            pairs([(2, 3)]),
            pairs([(0, 1), (1, 2), (3, 4), (4, 5)])
        ]
    );
}

#[tokio::test]
async fn an_undrawn_hydrogen_completes_the_five_atom_diene_and_ene_paths() {
    // Mark one endpoint to distinguish the [1,5]-H shift from simply reading
    // the same pentadiene from the other end. The inner double bond is Z.
    let doc = import(r"C=C/C=C\C>>C/C=C\C=C").await;
    let (left, right) = (side(&doc, Role::Reactant), side(&doc, Role::Product));
    let p = mapping::remap(
        &doc,
        doc.reactions[0].arrow,
        &[(left[0], right[0])],
        Budget::default(),
    )
    .unwrap();
    assert!(p.complete && !p.multiple_best);
    assert_eq!(p.score.property_delta, 2);
    assert_eq!(
        changes_for(&doc, &p),
        [
            pairs([]),
            pairs([]),
            pairs([(0, 1), (1, 2), (2, 3), (3, 4)])
        ]
    );
    let (p, [formed, broken, reordered]) = reaction_centre("C=CC.C=C>>C=CCCC").await;
    assert!(p.multiple_best);
    assert_eq!(p.score.property_delta, 2);
    assert!([pairs([(0, 3)]), pairs([(0, 4)])].contains(&formed));
    assert_eq!(broken, pairs([]));
    assert_eq!(reordered, pairs([(0, 1), (1, 2), (3, 4)]));
}

#[tokio::test]
async fn an_explicit_isotope_can_close_the_same_six_electron_path() {
    let doc = import(r"C=C/C=C\C[2H]>>[2H]C/C=C\C=C").await;
    let (left, right) = (side(&doc, Role::Reactant), side(&doc, Role::Product));
    let p = mapping::remap(
        &doc,
        doc.reactions[0].arrow,
        &[(left[0], right[1])],
        Budget::default(),
    )
    .unwrap();
    assert!(p.complete && !p.multiple_best);
    assert!(p.pairs.contains(&(left[5], right[0])));
    assert_eq!(
        changes_for(&doc, &p),
        [
            pairs([(0, 5)]),
            pairs([(4, 5)]),
            pairs([(0, 1), (1, 2), (2, 3), (3, 4)])
        ]
    );
}

#[tokio::test]
async fn methyl_chloride_substitution_stays_noncyclic() {
    let (p, edits) = reaction_centre("CCl.[OH-]>>CO.[Cl-]").await;
    assert!(!p.multiple_best);
    assert_eq!(edits, [pairs([(0, 2)]), pairs([(0, 1)]), pairs([])]);
}

#[tokio::test]
async fn imported_anchors_and_a_new_pin_break_only_the_symmetries_they_select() {
    let doc = import("[CH2:41]1CCCCC1>>[CH:41]1=CCCCC1").await;
    let (l, r) = (side(&doc, Role::Reactant), side(&doc, Role::Product));
    let arrow = doc.reactions[0].arrow;
    let full = mapping::propose(&doc, arrow, Budget::default())
        .unwrap()
        .apply(&doc, true)
        .unwrap();
    assert!(
        full.atom(l[0]).unwrap().map_origin.pinned()
            && full.atom(r[0]).unwrap().map_origin.pinned()
    );
    let one = mapping::remap(&full, arrow, &[], Budget::default()).unwrap();
    assert!(one.complete && one.multiple_best && one.pairs.contains(&(l[0], r[0])));
    let two = mapping::remap(&full, arrow, &[(l[1], r[5])], Budget::default()).unwrap();
    assert!(two.complete && !two.multiple_best);
    assert!(two.pairs.contains(&(l[1], r[5])));
    assert_eq!(two.number(r[0]), Some(41));
}

#[tokio::test]
async fn aromatic_claisen_bonds_the_allyl_gamma_carbon_to_an_ortho_carbon() {
    for substrate in ["C=CCOc1ccccc1", "C=CCOC1=CC=CC=C1"] {
        for product in ["C=CCC1C=CC=CC1=O", "C=CCc1ccccc1O", "C=CCC1=CC=CC=C1O"] {
            let (p, [formed, broken, _]) =
                reaction_centre(&format!("{substrate}>>{product}")).await;
            assert!(
                [pairs([(0, 5)]), pairs([(0, 9)])].contains(&formed),
                "{product} {formed:?}"
            );
            assert_eq!(broken, pairs([(2, 3)]));
            assert!(p.multiple_best, "equivalent ortho positions");
        }
    }
}

#[tokio::test]
async fn aromatic_claisen_maps_the_allyl_shift_with_a_drawn_hydrogen() {
    for hydrogen in ["[H]", "[2H]"] {
        let ether = format!("C=CCOc1c({hydrogen})cccc1C");
        let phenol = format!("C=CCc1cccc(C)c1O{hydrogen}");
        for (smiles, expected) in [
            (
                format!("{ether}>>{phenol}"),
                [pairs([(0, 5), (3, 6)]), pairs([(2, 3), (5, 6)])],
            ),
            (
                format!("{phenol}>>{ether}"),
                [pairs([(0, 10), (3, 11)]), pairs([(2, 3), (10, 11)])],
            ),
        ] {
            let (p, [formed, broken, _]) = reaction_centre(&smiles).await;
            assert_eq!([formed, broken], expected, "{smiles}");
            assert!(!p.multiple_best, "{smiles}");
        }
    }
}

#[tokio::test]
async fn corrective_pins_after_exchange_preserve_provenance() {
    use reshiki::document::MapOrigin;
    let doc = import("C=CCOC=C>>C=CCCC=O").await;
    let (left, right) = (side(&doc, Role::Reactant), side(&doc, Role::Product));
    let mut wrong = doc.clone();
    for (i, j) in [0, 1, 2, 5, 4, 3].into_iter().enumerate() {
        for id in [left[i], right[j]] {
            let atom = wrong.atom_mut(id).unwrap();
            atom.map_num = i as u32 + 1;
            atom.map_origin = MapOrigin::Automatic;
        }
    }
    for format in ["cdxml", "rxn", "rsmi", "foreign cdxml"] {
        let wire = if format == "foreign cdxml" {
            "cdxml"
        } else {
            format
        };
        let mut data = output(wrong.clone(), wire).await;
        if format == "foreign cdxml" {
            data = data.replace("ReShikiMapOrigin", "ForeignMapOrigin");
        }
        let back = LocalEngine::default()
            .execute(Request::import(wire, &data))
            .await
            .unwrap()
            .document
            .unwrap();
        let arrow = back.reactions[0].arrow;
        // Identify the ether’s allylic carbon and the product alkene terminus, independent
        // of the atom order the exchange writer chose.
        let terminal = |id| {
            back.bonds
                .iter()
                .filter(|b| b.a == id || b.b == id)
                .map(|b| b.order)
                .collect::<Vec<_>>()
                == [2]
                && back.atom(id).unwrap().element == "C"
        };
        let ether = side(&back, Role::Reactant);
        let oxygen = ether
            .iter()
            .copied()
            .find(|&id| back.atom(id).unwrap().element == "O")
            .unwrap();
        let allylic = back
            .bonds
            .iter()
            .filter(|b| b.a == oxygen || b.b == oxygen)
            .map(|b| if b.a == oxygen { b.b } else { b.a })
            .find(|&id| {
                !back
                    .bonds
                    .iter()
                    .any(|b| b.order == 2 && (b.a == id || b.b == id))
            })
            .unwrap();
        let end = side(&back, Role::Product)
            .into_iter()
            .find(|&id| terminal(id))
            .unwrap();
        let pins = [(allylic, end)];
        assert!(
            back.atoms.iter().all(|a| a.map_num != 0
                && a.map_origin
                    == if format == "cdxml" {
                        MapOrigin::Automatic
                    } else {
                        MapOrigin::Imported
                    }),
            "{format}"
        );
        let proposed = mapping::remap(&back, arrow, &pins, Budget::default());
        let p = if format == "cdxml" {
            proposed.unwrap()
        } else {
            let error = proposed.unwrap_err();
            assert!(error.to_string().starts_with("Replace imported"));
            let mapping::RemapError::ReplaceImportedMaps(numbers) = error else {
                panic!("{format}")
            };
            assert_eq!(numbers.len(), 2);
            mapping::remap_replacing_imported(&back, arrow, &pins, &numbers, Budget::default())
                .unwrap()
        };
        assert!(p.complete && !p.multiple_best && p.pairs.contains(&pins[0]));
        let fixed = p.apply(&back, false).unwrap();
        assert_eq!(fixed.atom(allylic).unwrap().map_origin, MapOrigin::User);
        assert_eq!(fixed.atom(end).unwrap().map_origin, MapOrigin::User);
        for atom in &back.atoms {
            if atom.map_origin == MapOrigin::Imported
                && ![
                    back.atom(allylic).unwrap().map_num,
                    back.atom(end).unwrap().map_num,
                ]
                .contains(&atom.map_num)
            {
                assert_eq!(fixed.atom(atom.id), Some(atom));
            }
        }
        if format == "cdxml" {
            let data = output(fixed, "cdxml").await;
            let reopened = LocalEngine::default()
                .execute(Request::import("cdxml", &data))
                .await
                .unwrap()
                .document
                .unwrap();
            assert_eq!(
                reopened
                    .atoms
                    .iter()
                    .filter(|a| a.map_origin == MapOrigin::User)
                    .count(),
                2
            );
        }
    }
}

#[tokio::test]
async fn large_polyenes_complete_within_the_default_mapping_budget() {
    for (name, smiles) in [
        (
            "beta-carotene",
            "CC1=C(C(CCC1)(C)C)C=CC(=CC=CC(=CC=CC=C(C)C=CC=C(C)C=CC2=C(CCCC2(C)C)C)C)C.C=C>>CC1=C(C(CCC1)(C)C)C=CC(=CC=CC(=CC=CC=C(C)C=CC=C(C)C=CC2=C(CCCC2(C)C)C)C)C.C=C",
        ),
        (
            "C21 terpene Claisen",
            "CC(C)=CCCC(C)=CCCC(C)=CCCC(C)=CCOC=C>>CC(C)=CCCC(C)=CCCC(C)=CCCC(C)(C=C)CC=O",
        ),
        (
            "squalene Diels-Alder",
            "CC(C)=CCCC(C)=CCCC(C)=CCCC=C(C)CCC=C(C)CCC=C(C)C.C=CC=C.C=C>>CC(C)=CCCC(C)=CCCC(C)=CCCC=C(C)CCC=C(C)CCC=C(C)C.C1CC=CCC1",
        ),
    ] {
        let doc = import(smiles).await;
        let p = mapping::propose(&doc, doc.reactions[0].arrow, Budget::default()).unwrap();
        println!("{name}: {} states", p.states);
        assert!(p.complete);
    }
}

#[tokio::test]
async fn claisen_follows_the_allyl_gamma_carbon_into_fused_and_heteroaromatic_systems() {
    for (smiles, ortho) in [
        ("C=CCOc1ccc2ccccc2c1>>C=CCc1c(O)ccc2ccccc12", 13),
        ("C=CCOC1=CC=C2C=CC=CC2=C1>>C=CCC1=C(O)C=CC2=CC=CC=C12", 13),
        ("C=CCOc1ccc2ccccc2c1>>C=CCC1C(=O)C=Cc2ccccc21", 13),
        ("C=CCOc1ccccn1>>C=CCN1C=CC=CC1=O", 9),
        ("C=CCOc1cccnc1>>C=CCc1ncccc1O", 9),
        ("C=CCOc1cccnc1>>C=CCc1c(O)cncc1", 5),
        ("C=CCOc1ccsc1>>C=CCc1sccc1O", 8),
    ] {
        let (_, [formed, broken, _]) = reaction_centre(smiles).await;
        assert_eq!(formed, pairs([(0, ortho)]), "{smiles}");
        assert_eq!(broken, pairs([(2, 3)]), "{smiles}");
    }
}

#[tokio::test]
async fn edited_unsupported_aromatic_system_requires_mapping_review() {
    // Rearomatization across the two beta carbons of thiophene needs a
    // charge-separated form. Never accept a [1,3] map there silently.
    let (p, [formed, _, _]) = reaction_centre("C=CCOc1ccsc1>>C=CCc1c(O)csc1").await;
    assert!(formed == pairs([(0, 5)]) || p.multiple_best);
    let (p, _) = reaction_centre("C=CCOc1c([2H])csc1>>C=CCc1c(O[2H])csc1").await;
    assert!(p.multiple_best);

    // Number every atom so there cannot be a genuine second optimum. The
    // protonated ring is unsupported and the new C–C bond touches it.
    let mut doc = import("C=CCOc1ccc[nH+]c1>>C=CCc1[nH+]cccc1O").await;
    let left = side(&doc, Role::Reactant);
    let right = side(&doc, Role::Product);
    for (i, j) in [0, 1, 2, 9, 8, 7, 6, 5, 4, 3].into_iter().enumerate() {
        for id in [left[i], right[j]] {
            doc.atom_mut(id).unwrap().map_num = i as u32 + 1;
        }
    }
    let p = mapping::propose(&doc, doc.reactions[0].arrow, Budget::default()).unwrap();
    assert!(p.complete && p.multiple_best);
    assert!(p.apply(&doc, false).is_err());
    let (p, _) = reaction_centre(concat!(
        "[CH3:1][CH2:2][OH:3].[nH+:4]1[cH:5][cH:6][cH:7][cH:8][cH:9]1",
        ">>[CH3:1][CH:2]=[O:3].[nH+:4]1[cH:5][cH:6][cH:7][cH:8][cH:9]1"
    ))
    .await;
    assert!(
        !p.multiple_best,
        "an unchanged aromatic spectator does not require review"
    );
}

#[tokio::test]
async fn aromatic_charge_changes_keep_the_unique_map_applicable() {
    for smiles in [
        "Cc1cccnc1.CI>>Cc1ccc[n+](C)c1.[I-]",
        "Cc1cccnc1.CI>>Cc1ccc[n+](C)c1",
        "Cc1cccnc1.Cl>>Cc1ccc[nH+]c1.[Cl-]",
        "Cc1cccnc1>>Cc1ccc[nH+]c1",
        "Cc1cccnc1>>Cc1ccc[n+]([O-])c1",
        "Cn1ccnc1.CI>>Cn1cc[n+](C)c1.[I-]",
    ] {
        let doc = import(smiles).await;
        let p = mapping::propose(&doc, doc.reactions[0].arrow, Budget::default()).unwrap();
        assert!(p.complete && !p.multiple_best, "{smiles}");
        p.apply(&doc, false).unwrap();
    }
}

#[tokio::test]
async fn unbalanced_pyrene_suzuki_does_not_require_resonance_review() {
    // Two adjacent anchors on each ring distinguish its orientations. Pyrene
    // and phenyl give 12 Kekulé combinations per side, 144 across this step.
    let pyrene_tail = "[cH:2]c2ccc3cccc4ccc(c1)c2c34";
    let phenyl = "[c:3]5[cH:4]cccc5";
    let smiles = format!("Br[c:1]1{pyrene_tail}.OB(O){phenyl}>>[c:1]1(-{phenyl}){pyrene_tail}");
    let (p, [formed, _, _]) = reaction_centre(&smiles).await;
    assert_eq!(formed, pairs([(1, 20)]));
    assert!(p.unmatched_reactants > 0 && !p.multiple_best);
}

#[tokio::test]
async fn aza_and_thia_claisen_map_the_allyl_gamma_carbon_to_ortho() {
    for (smiles, ortho) in [
        ("C=CCNc1ccccc1C>>C=CCc1cccc(C)c1N", 5),
        ("C=CCSc1ccccc1C>>C=CCc1cccc(C)c1S", 5),
        ("C=CCN(C)c1ccccc1C>>C=CCc1cccc(C)c1NC", 6),
    ] {
        let (p, [formed, broken, _]) = reaction_centre(smiles).await;
        assert_eq!(formed, pairs([(0, ortho)]), "{smiles}");
        assert_eq!(broken, pairs([(2, 3)]), "{smiles}");
        assert!(!p.multiple_best, "{smiles}");
    }
}
