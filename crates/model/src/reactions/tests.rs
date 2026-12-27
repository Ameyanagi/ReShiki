use super::*;
use crate::{
    arrows::{ArrowStyle, Preset},
    document::{Arrow, Point},
};

#[test]
fn paste_limits_use_the_shaft_and_ignore_unrelated_arrows() {
    let mut doc = Document::default();
    let source = (Point::new(-10., -10.), Point::new(10., 10.));
    let a = Point::new(40., 0.);
    let b = Point::new(140., 50.);
    let free = (f32::NEG_INFINITY, f32::INFINITY);
    for (start, end) in [(a, b), (b, a)] {
        doc.arrows = vec![Arrow::new(
            1,
            start,
            end,
            Preset::Forward,
            ArrowStyle::preset(Preset::Forward),
        )];
        // The lower right corner reaches the dividing line at x = 97.5.
        let (min, max) = same_side_shifts(&doc, source, source);
        assert_eq!(min, f32::NEG_INFINITY);
        assert!((max - 87.5).abs() < 0.001);
        let other_row = (source.0.offset(0., 250.), source.1.offset(0., 250.));
        assert_eq!(same_side_shifts(&doc, other_row, other_row), free);
        doc.arrows[0].purpose = crate::purpose::Purpose::Illustration;
        assert_eq!(same_side_shifts(&doc, source, source), free);
    }
    doc.arrows = vec![Arrow::new(
        1,
        a,
        b,
        Preset::Dipole,
        ArrowStyle::preset(Preset::Dipole),
    )];
    assert_eq!(same_side_shifts(&doc, source, source), free);
}

#[test]
fn only_reaction_presets_accept_new_roles() {
    for &preset in Preset::ALL {
        for role in Role::ALL {
            let mut doc = Document::default();
            let atom = doc.add_atom("C", Point::default());
            let arrow = doc.next_id();
            doc.arrows.push(Arrow::new(
                arrow,
                Point::new(80., 0.),
                Point::new(160., 0.),
                preset,
                ArrowStyle::preset(preset),
            ));
            let before = doc.clone();
            let result = assign(&mut doc, arrow, &[atom], role);
            if matches!(preset, Preset::Forward | Preset::Equilibrium | Preset::Bent) {
                result.unwrap();
                assert_eq!(doc.reactions[0].participants(role)[0].atoms, [atom]);
            } else {
                assert_eq!(
                    result.unwrap_err(),
                    preset.reaction_role_refusal().unwrap(),
                    "{preset} must refuse {role:?} with its explanation"
                );
                assert_eq!(doc, before, "Refusal must preserve {preset} drawing");
            }
        }
    }
}

#[test]
fn legacy_resonance_roles_remain_valid_and_reconcile_without_changes() {
    let mut doc = Document::default();
    let reactant = doc.add_atom("C", Point::default());
    let product = doc.add_atom("C", Point::new(240., 0.));
    let arrow = doc.next_id();
    doc.arrows.push(Arrow::new(
        arrow,
        Point::new(80., 0.),
        Point::new(160., 0.),
        Preset::Resonance,
        ArrowStyle::preset(Preset::Resonance),
    ));
    let mut reaction = Reaction::new(arrow);
    reaction.reactants.push(Participant {
        atoms: vec![reactant],
        coefficient: 1,
    });
    reaction.products.push(Participant {
        atoms: vec![product],
        coefficient: 1,
    });
    doc.reactions.push(reaction);
    let before = doc.clone();
    doc.validate().unwrap();
    reconcile(&mut doc).unwrap();
    assert_eq!(doc, before);
}

#[test]
fn whole_molecules_agrees_with_the_molecules_of_a_selection() {
    let mut doc = Document::default();
    let a = doc.add_atom("C", Point::default());
    let b = doc.add_atom("O", Point::new(42., 0.));
    doc.add_bond(a, b, 1, "plain");
    let c = doc.add_atom("N", Point::new(200., 0.));
    let d = doc.add_atom("C", Point::new(242., 0.));
    doc.add_bond(c, d, 0, "dotted");
    let point =
        crate::attachments::add(&mut doc, &[a, b], crate::attachments::Kind::Variable).unwrap();
    for selected in [
        vec![],
        vec![a],
        vec![a, b],
        vec![a, b, point],
        vec![c],
        vec![c, d],
        vec![a, b, point, c],
        vec![point],
        doc.all_ids(),
    ] {
        let set: HashSet<_> = selected.iter().copied().collect();
        assert_eq!(
            whole_molecules(&doc, &set),
            molecules(&doc, &selected)
                .iter()
                .flatten()
                .all(|id| set.contains(id)),
            "{selected:?}"
        );
    }
    // A zero-order bond joins nothing: each end is its own molecule.
    assert_eq!(molecules(&doc, &[c, d]), [vec![c], vec![d]]);
}

#[test]
fn mechanism_arrows_and_dipoles_preserve_participants_and_unlinked_conditions() {
    let mut doc = Document::default();
    let chloride = doc.add_atom("Cl", Point::new(0., 0.));
    doc.atom_mut(chloride).unwrap().charge = -1;
    let substrate = doc.add_atom("C", Point::new(150., 0.));
    let leaving = doc.add_atom("Br", Point::new(190., 0.));
    doc.add_bond(substrate, leaving, 1, "plain");
    let entering = doc.add_atom("Cl", Point::new(310., 0.));
    let product = doc.add_atom("C", Point::new(350., 0.));
    doc.add_bond(entering, product, 1, "plain");
    let bromide = doc.add_atom("Br", Point::new(500., 0.));
    doc.atom_mut(bromide).unwrap().charge = -1;
    let step = doc.next_id();
    doc.arrows.push(Arrow::new(
        step,
        Point::new(200., 0.),
        Point::new(300., 0.),
        Preset::Forward,
        ArrowStyle::preset(Preset::Forward),
    ));

    doc.annotations.push(crate::document::Annotation {
        id: doc.next_id(),
        text: "heat".into(),
        position: Point::new(230., -36.),
        angle: 0.,
        format: Default::default(),
        background: None,
    });
    let full = preview(&doc, step).unwrap();
    assert_eq!(full.reactants[0].atoms, [chloride]);
    assert_eq!(full.products[1].atoms, [bromide]);
    let mut middle = full.clone();
    middle.reactants.remove(0);
    middle.products.pop();
    for &preset in Preset::ALL {
        let mut doc = doc.clone();
        for x in [25., 375.] {
            doc.arrows.push(Arrow::new(
                doc.next_id(),
                Point::new(x, 0.),
                Point::new(x + 100., 0.),
                preset,
                ArrowStyle::preset(preset),
            ));
        }
        // An intervening ↔, ⇒ or ⇏ is still a boundary on either side.
        let overlay = matches!(preset, Preset::Curved | Preset::Fishhook | Preset::Dipole);
        let expected = if overlay { &full } else { &middle };
        for infer in [preview, calculation_preview] {
            assert_eq!(&infer(&doc, step).unwrap(), expected, "{preset}");
            assert_eq!(
                infer(&doc, doc.arrows[1].id).is_ok(),
                matches!(preset, Preset::Forward | Preset::Equilibrium | Preset::Bent),
                "{preset}"
            );
        }
        assert_eq!(
            calculation_condition_text(&doc, expected).next(),
            overlay.then_some("heat"),
            "{preset}"
        );
    }
}

#[test]
fn neighboring_arrows_share_the_intermediate_but_keep_their_own_reagents() {
    let mut doc = Document::default();
    let a = doc.add_atom("C", Point::new(0., 0.));
    let b = doc.add_atom("O", Point::new(200., 0.));
    let c = doc.add_atom("N", Point::new(400., 0.));
    for (x, y) in [(100., -20.), (300., 20.)] {
        let left = doc.add_atom("C", Point::new(x - 12., y));
        let right = doc.add_atom("N", Point::new(x + 12., y));
        doc.add_bond(left, right, 3, "plain");
    }
    for (x, y, half) in [(100., 0., 40.), (300., -10., 60.)] {
        doc.arrows.push(Arrow::new(
            doc.next_id(),
            Point::new(x - half, y),
            Point::new(x + half, y),
            Preset::Forward,
            ArrowStyle::preset(Preset::Forward),
        ));
    }
    for (arrow, start, end) in [(0, a, b), (1, b, c)] {
        let step = preview(&doc, doc.arrows[arrow].id).unwrap();
        assert_eq!(step.reactants.len(), 1);
        assert_eq!(step.reactants[0].atoms, [start]);
        assert_eq!(step.products.len(), 1);
        assert_eq!(step.products[0].atoms, [end]);
        assert_eq!(step.agents.len(), 1);
        assert_eq!(
            step.agents[0].atoms,
            [doc.bonds[arrow].a, doc.bonds[arrow].b]
        );
    }
}

#[test]
fn resting_state_beside_an_arrow_is_not_an_inferred_participant() {
    let mut doc = Document::default();
    let reactant = doc.add_atom("C", Point::new(0., 0.));
    let product = doc.add_atom("C", Point::new(260., 0.));
    let reference = doc.add_atom("O", Point::new(35., 40.));
    let arrow = doc.next_id();
    doc.arrows.push(Arrow::new(
        arrow,
        Point::new(80., 0.),
        Point::new(180., 0.),
        Preset::Forward,
        ArrowStyle::preset(Preset::Forward),
    ));
    assert_eq!(preview(&doc, arrow).unwrap().reactants.len(), 2);
    set_resting_state(&mut doc, &[reference], true);
    set_resting_state(&mut doc, &[product], true);
    let ordinary = preview(&doc, arrow).unwrap();
    assert_eq!(ordinary.reactants.len(), 2);
    let reaction = calculation_preview(&doc, arrow).unwrap();
    assert_eq!(reaction.reactants[0].atoms, [reactant]);
    assert_eq!(reaction.reactants.len(), 1);
    assert_eq!(reaction.products[0].atoms, [product]);
    assert_eq!(reaction.products.len(), 1);
    assert_eq!(reaction.agents[0].atoms, [reference]);
    let reopened = Document::from_native_file(&doc.file_json().unwrap()).unwrap();
    assert_eq!(resting_states(&reopened), [vec![product], vec![reference]]);
}

#[test]
fn resting_role_sets_a_native_version_floor() {
    let mut doc = Document::default();
    let atom = doc.add_atom("Pd", Point::default());
    set_resting_state(&mut doc, &[atom], true);
    assert_eq!(doc.file_version(), crate::document::PROFILE_REFERENCES);
}

#[test]
fn resting_caption_variants_require_a_molecule_link() {
    use crate::document::Annotation;
    let mut doc = Document::default();
    let atom = doc.add_atom("Cl", Point::default());
    let id = doc.next_id();
    doc.annotations.push(Annotation {
        background: None,
        id,
        text: "Resting-state.".into(),
        position: Point::default(),
        angle: 0.,
        format: Default::default(),
    });
    assert!(resting_states(&doc).is_empty());
    doc.molecule_names
        .push(crate::molecule_names::MoleculeName {
            annotation: id,
            atoms: vec![atom],
            smiles: "Cl".into(),
            text: "Resting-state.".into(),
        });
    for text in ["Resting-state", "resting state.", "Resting\u{a0}state"] {
        doc.annotations[0].text = text.into();
        assert_eq!(resting_states(&doc), [vec![atom]]);
    }
}

#[test]
fn linked_species_captions_are_not_reaction_conditions() {
    use crate::document::Annotation;
    let mut doc = Document::default();
    let atom = doc.add_atom("C", Point::default());
    let caption = doc.next_id();
    for (id, text) in [(caption, "Methane"), (caption + 1, "heat")] {
        doc.annotations.push(Annotation {
            background: None,
            id,
            text: text.into(),
            position: Point::default(),
            angle: 0.,
            format: Default::default(),
        });
    }
    doc.molecule_names
        .push(crate::molecule_names::MoleculeName {
            annotation: caption,
            atoms: vec![atom],
            smiles: "C".into(),
            text: "Methane".into(),
        });
    let mut reaction = Reaction::new(caption + 2);
    reaction.annotations = vec![caption, caption + 1];
    assert_eq!(
        condition_text(&doc, &reaction).collect::<Vec<_>>(),
        ["heat"]
    );
}

#[test]
fn legacy_species_caption_ignores_yield_and_equivalents_below_a_molecule() {
    use crate::document::Annotation;

    let mut doc = Document::default();
    let atom = doc.add_atom("C", Point::default());
    let arrow = doc.next_id();
    doc.arrows.push(Arrow::new(
        arrow,
        Point::new(160., 0.),
        Point::new(240., 0.),
        Preset::Forward,
        ArrowStyle::preset(Preset::Forward),
    ));
    let caption = doc.next_id();
    doc.annotations.push(Annotation {
        background: None,
        id: caption,
        text: "85%".into(),
        position: Point::new(0., 20.),
        angle: 0.,
        format: Default::default(),
    });
    let mut reaction = Reaction::new(arrow);
    reaction.annotations.push(caption);
    reaction.reactants.push(Participant {
        atoms: vec![atom],
        coefficient: 1,
    });

    let place_text = |doc: &mut Document, text: &str| {
        let annotation = &mut doc.annotations[0];
        annotation.text = text.into();
        annotation.position.x = -annotation.size().0 / 2.;
    };
    for note in [
        "85%",
        "85 %",
        "1.2 equiv",
        "1.2 equiv.",
        "2 eq",
        "0.5 mmol",
        "25 mg",
        "quant.",
        "85% yield",
        "(1.2 equiv)",
        "rt, 2 h",
        ">99% ee",
        "92% ee",
        "≥95% de",
        "1.2equiv",
        "10 mol%",
        "5 mol %",
        "25°C",
        "−78 °C",
        "dr > 20:1",
        "92% (2 steps)",
        "d.r. > 20:1",
        "er 95:5",
        "95:5 er",
        "0 °C to rt",
        "1 atm",
        "50 psi",
        "3 days",
        "10 mol % Pd",
        "25 mg\n85% yield",
    ] {
        place_text(&mut doc, note);
        assert!(
            legacy_species_caption(&doc, &reaction, &[atom]).is_none(),
            "{note}"
        );
        assert!(condition_text(&doc, &reaction).next().is_none(), "{note}");
    }
    for (name, expected) in [
        ("Methane", "Methane"),
        ("1a", "1a"),
        ("3g", "3g"),
        ("3 (85%)", "3"),
        ("1a, 85%", "1a"),
        ("3; >99% ee", "3"),
        ("1a (85%, 2 steps)", "1a"),
        ("3a: 85%", "3a"),
        ("Allyl vinyl\nether", "Allyl vinyl ether"),
        ("Allyl vinyl\n(85%) ether", "Allyl vinyl ether"),
        ("(S)-2", "(S)-2"),
        ("2,3-dimethylbutane", "2,3-dimethylbutane"),
        ("2-methylbutane", "2-methylbutane"),
        ("1H NMR", "1H NMR"),
        ("R = Me", "R = Me"),
        ("25 mg\nAllyl ether\n85% yield", "Allyl ether"),
    ] {
        place_text(&mut doc, name);
        assert_eq!(
            legacy_species_caption(&doc, &reaction, &[atom]).as_deref(),
            Some(expected),
        );
        assert!(condition_text(&doc, &reaction).next().is_none(), "{name}");
    }
}

#[test]
fn legacy_esterification_only_lists_the_actual_conditions() {
    let doc = Document::from_json(include_bytes!(
        "../../../../tests/fixtures/esterification-scheme.rsk"
    ))
    .unwrap();
    let reaction = doc.reactions.first().unwrap();
    assert_eq!(
        condition_text(&doc, reaction)
            .filter(|text| *text != "+")
            .collect::<Vec<_>>(),
        ["H₂SO₄, heat"]
    );
}

#[test]
fn a_wide_product_name_set_off_to_one_side_is_its_caption_not_a_condition() {
    let doc = Document::from_json(include_bytes!(
        "../../../../assets/examples/wh-butadiene-ethylene.rsk"
    ))
    .unwrap();
    // Setup reads the inferred reaction, Confirmation the saved one.
    let saved = &doc.reactions[0];
    let inferred = preview(&doc, saved.arrow).unwrap();
    for reaction in [saved, &inferred] {
        assert_eq!(condition_text(&doc, reaction).collect::<Vec<_>>(), ["+"]);
        assert_eq!(review::species::ignored(&doc, reaction, None), None);
        assert_eq!(
            legacy_species_caption(&doc, reaction, &reaction.products[0].atoms).as_deref(),
            Some("Cyclohexene")
        );
    }
}
