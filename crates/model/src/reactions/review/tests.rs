use super::{hydrogen, proposal_needs_review, scheme, sheet::Mapping, species, with_roles};
use crate as fixture_crate;
use crate::document::{Annotation, Arrow, Document, Point};
use crate::reactions::{self, Participant, Reaction, ts_plan};
pub(super) use fixtures::ions;
use std::borrow::Cow;
use std::sync::Arc;

mod fixtures;

#[test]
fn tied_and_incomplete_proposals_need_review() {
    // Mirrors mapper_ties_and_unfinished_searches_require_review_before_applying
    // in src/app/xtb/ts/review/tests.rs.
    let (mut doc, arrow, _) = ts_plan::tests::claisen();
    let reaction = doc.reactions.pop().unwrap();
    doc.arrows[0].start = Point::new(110., 0.);
    doc.arrows[0].end = Point::new(250., 0.);
    for (participants, start) in [(&reaction.reactants, -80.), (&reaction.products, 310.)] {
        for (index, id) in participants[0].atoms.iter().enumerate() {
            let atom = doc.atom_mut(*id).unwrap();
            atom.position = Point::new(start + 25. * index as f32, 0.);
            atom.map_num = 0;
        }
    }
    doc.add_atom("O", Point::new(180., -32.));
    let source = with_roles(&doc, arrow).unwrap();
    let proposal = crate::reaction_mapping::propose(&source, arrow, Default::default()).unwrap();
    for tied in [true, false] {
        let mut proposal = proposal.clone();
        proposal.complete = tied;
        proposal.multiple_best = tied;
        assert!(proposal_needs_review(&Mapping::Proposed(Arc::new(
            proposal
        ))));
    }
    // The same fixture's sure proposal is used by
    // sure_auto_map_is_found_silently_then_reviewed_once_and_committed_together.
    assert!(!proposal_needs_review(&Mapping::Proposed(Arc::new(
        proposal
    ))));
    assert_eq!(
        species::ignored(&source, &source.reactions[0], None).as_deref(),
        Some("Not calculated: H₂O")
    );
    let super::Review::Arrow(candidate) = super::review(&doc, arrow, Default::default()) else {
        panic!("expected an arrow review");
    };
    assert!(!candidate.proposal_needs_review());
}

#[test]
fn rotated_transition_state_bracket_matches_its_interior() {
    // Mirrors the desktop test of the same name in src/app/xtb/ts/review/tests.rs.
    use crate::graphics::{BracketSides, Graphic, GraphicKind};

    let mut doc = Document::default();
    let nitrogen = doc.add_atom("N", Point::new(25., 5.));
    let zinc = doc.add_atom("Zn", Point::new(30., 10.));
    doc.add_bond(nitrogen, zinc, 5, "dashed");
    let mut bracket = Graphic::dragged(
        doc.next_id(),
        GraphicKind::Brackets,
        Point::default(),
        Point::new(40., 20.),
        Default::default(),
        BracketSides::Both,
        false,
    );
    bracket.axis_x = Point::new(40., 40.);
    bracket.axis_y = Point::new(-20., 20.);
    bracket.superscript = Some("‡".into());
    doc.graphics.push(bracket);
    let mut reaction = Reaction::new(0);
    reaction.reactants.push(Participant {
        atoms: vec![nitrogen, zinc],
        coefficient: 1,
    });
    assert!(!species::has_drawn_transition_state(&doc, &reaction));
    doc.atom_mut(nitrogen).unwrap().position = Point::new(5., 25.);
    doc.atom_mut(zinc).unwrap().position = Point::new(10., 30.);
    assert!(species::has_drawn_transition_state(&doc, &reaction));
}

#[test]
fn ignored_conditions_keep_the_catalyst_and_the_hydrogen_addition() {
    // Mirrors the note assertions in hydrogen_conditions_recognize_gas_annotations_and_preserve_catalysts
    // in src/app/xtb/ts/review/tests.rs.
    let (mut doc, _) = ions(false);
    let id = doc.next_id();
    doc.annotations.push(Annotation {
        id,
        position: Point::new(100., -20.),
        text: String::new(),
        format: Default::default(),
        angle: 0.,
    });
    doc.reactions[0].annotations.push(id);
    for (text, catalyst) in [
        ("H2 (1 atm), Pd/C", "Pd/C"),
        ("H2/Pd-C", "Pd-C"),
        ("Pd-C/H2", "Pd-C"),
    ] {
        doc.annotations[0].text = text.into();
        assert_eq!(
            species::ignored(&doc, &doc.reactions[0], Some(1)).unwrap(),
            format!("Balanced by adding H₂\nNot calculated: {catalyst}")
        );
    }
}

#[test]
fn only_defined_target_stereo_adds_a_review_note() {
    // Mirrors drawn_product_stereo_adds_one_note_to_the_card_and_review in
    // src/app/xtb/ts/card/tests.rs, where a plain bond is replaced by a wedge.
    let mut doc = Document::default();
    let center = doc.add_atom("C", Point::default());
    let fluorine = doc.add_atom("F", Point::new(0., -28.));
    let chlorine = doc.add_atom("Cl", Point::new(-28., 14.));
    let bromine = doc.add_atom("Br", Point::new(28., 14.));
    doc.add_bond(center, fluorine, 1, "plain");
    doc.add_bond(center, chlorine, 1, "plain");
    doc.add_bond(center, bromine, 1, "plain");
    let mut reaction = Reaction::new(0);
    reaction.products.push(Participant {
        atoms: vec![center, fluorine, chlorine, bromine],
        coefficient: 1,
    });
    let identity = |doc: &Document, atoms: &[u64]| crate::molecule_names::identity(doc, atoms).ok();
    assert_eq!(
        species::target_stereo_note(&doc, &reaction, (1, 1), identity),
        None
    );
    doc.bonds[0].display = "wedge".into();
    assert_eq!(
        species::target_stereo_note(&doc, &reaction, (1, 1), identity),
        Some("Stereochemistry of the drawn product is not checked; compare it with the result.")
    );
}

#[test]
fn reviewed_unpaired_electrons_convert_to_internal_multiplicity_and_check_parity() {
    let (doc, _) = ions(false);
    let (mut inputs, _) = species::inputs(&doc, &doc.reactions[0]).unwrap();
    assert!(inputs.iter().all(|input| input.unpaired == "0"));
    inputs[0].unpaired = "2".into();
    assert_eq!(species::validate(&inputs).unwrap()[0].multiplicity, 3);
    inputs[0].unpaired = "1".into();
    assert!(
        species::validate(&inputs).is_err(),
        "electron parity still applies"
    );
    for invalid in ["-1", "0.5", "4294967295"] {
        inputs[0].unpaired = invalid.into();
        assert!(
            species::validate(&inputs)
                .unwrap_err()
                .contains("nonnegative whole-number")
        );
    }
}

#[test]
fn imbalance_names_the_element_and_charge_difference() {
    let (doc, _) = ions(true);
    let (inputs, _) = species::inputs(&doc, &doc.reactions[0]).unwrap();
    assert_eq!(
        species::validate(&inputs).unwrap_err(),
        "Products have one more Cl and charge −1 relative to reactants"
    );
}

#[test]
fn claisen_routes_to_the_scheme_only_with_a_resting_state() {
    let mut doc = Document::from_json(include_bytes!(
        "../../../../../tests/fixtures/transition-state-endpoints/claisen-allyl-vinyl-ether.rsk"
    ))
    .unwrap();
    let arrow = doc.reactions[0].arrow;
    let resting = doc.reactions[0].reactants[0].atoms.clone();

    assert!(!scheme::arrow_has_resting_state(&doc, arrow));
    reactions::set_resting_state(&mut doc, &resting, true);
    assert!(scheme::arrow_has_resting_state(&doc, arrow));
}

#[test]
fn inferring_roles_copies_the_drawing_and_keeps_assigned_roles_borrowed() {
    let mut doc = Document::default();
    let reactant = doc.add_atom("C", Point::default());
    let product = doc.add_atom("N", Point::new(250., 0.));
    let arrow = doc.next_id();
    doc.arrows.push(Arrow::new(
        arrow,
        Point::new(80., 0.),
        Point::new(180., 0.),
        Default::default(),
        Default::default(),
    ));

    let inferred = with_roles(&doc, arrow).unwrap();
    assert!(matches!(inferred, Cow::Owned(_)));
    assert_eq!(inferred.reactions[0].reactants[0].atoms, [reactant]);
    assert_eq!(inferred.reactions[0].products[0].atoms, [product]);
    assert!(doc.reactions.is_empty());
    assert!(matches!(
        with_roles(&inferred, arrow).unwrap(),
        Cow::Borrowed(_)
    ));
}

#[test]
fn validation_reports_the_charge_and_atom_imbalance_after_an_edit() {
    let (doc, _) = ions(true);
    let (mut inputs, _) = species::inputs(&doc, &doc.reactions[0]).unwrap();
    inputs.last_mut().unwrap().charge = " −1 ".into();
    assert_eq!(
        species::validate(&inputs).unwrap_err(),
        "Products have one more Cl and charge −1 relative to reactants"
    );

    // A charge that does not parse is reported before the imbalance.
    inputs.last_mut().unwrap().charge = "x".into();
    let label = inputs.last().unwrap().label.clone();
    assert_eq!(
        species::validate(&inputs).unwrap_err(),
        format!("{label} needs a whole-number charge")
    );
}

#[test]
fn pinning_c1_to_o4_in_two_donors_resolves_the_other_transfer() {
    let (mut doc, arrow, left) = ts_plan::tests::tied_transfers();
    // Match the spacing in the desktop review's two_donors(false) fixture.
    for number in [1, 2, 3, 4] {
        let position = &mut doc.atom_mut(left[&number]).unwrap().position;
        *position = Point::new(position.x * 30., position.y * 30.);
    }
    let acceptor = doc.reactions[0].products[0]
        .atoms
        .iter()
        .copied()
        .find(|&id| doc.atom(id).unwrap().map_num == 4)
        .unwrap();
    let mut plan = ts_plan::plan_for_review(&doc, arrow).unwrap();
    let mut unpinned = plan.clone();
    assert!(
        hydrogen::solve_hydrogens(&doc, arrow, &mut unpinned, &mut vec![])
            .0
            .is_some(),
        "the two transfers are tied before the pin"
    );
    let mut pins = vec![hydrogen::HydrogenPin::new(&doc, arrow, left[&1], acceptor).unwrap()];
    let (ambiguity, dropped) = hydrogen::solve_hydrogens(&doc, arrow, &mut plan, &mut pins);

    assert_eq!(ambiguity, None);
    assert_eq!(dropped, None);
    assert_eq!(pins.len(), 1);
    assert_eq!(
        plan.hydrogen_moves,
        [(left[&1], left[&4]), (left[&2], left[&3])]
    );
}
