use super::{hydrogen, scheme, species, with_roles};
use crate as fixture_crate;
use crate::document::{Arrow, Document, Point};
use crate::reactions::{self, ts_plan};
pub(super) use fixtures::ions;
use std::borrow::Cow;

mod fixtures;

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
