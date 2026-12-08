//! Compare the public review and accept results with the original desktop capture.
use super::*;
use crate::reactions::{
    self,
    review::{Choices, Review, accept, review},
};

fn check(case: &str, doc: &Document, arrow: u64, choices: Choices) {
    let (accepted, run) = accept(review(doc, arrow, choices)).unwrap();
    let search = run.search.unwrap();
    let reaction = accepted
        .reactions
        .iter()
        .find(|r| r.arrow == arrow)
        .unwrap();
    let roles = [&reaction.reactants, &reaction.products, &reaction.agents];
    let maps: Vec<_> = accepted
        .atoms
        .iter()
        .map(|a| (a.id, a.map_num, a.map_origin))
        .collect();
    let launch = (
        search.charge,
        search.unpaired,
        run.automatic,
        search.images,
        run.free_energy,
    );
    let actual = [
        format!("PLAN {:?}", search.plan),
        format!("SPECIES {:?}", run.species),
        format!("LAUNCH {launch:?}"),
        format!("FALLBACK {:?}", search.endpoint_fallback),
        format!("ROLES {roles:?}"),
        format!("MAPS {maps:?}"),
    ];
    assert_eq!(
        actual.as_slice(),
        captured(case).take(6).collect::<Vec<_>>()
    );
}

fn refusal(label: &str, doc: &Document, arrow: u64, choices: Choices) {
    let result = review(doc, arrow, choices);
    let Review::Arrow(candidate) = &result else {
        panic!("expected an arrow review")
    };
    let reason = candidate.run().unwrap_err();
    let line = CAPTURE
        .lines()
        .find(|line| line.starts_with(label))
        .unwrap();
    assert_eq!(format!("{label} {reason:?}"), line);
    assert_eq!(format!("{label} {:?}", accept(result).unwrap_err()), line);
}

#[test]
fn automatic_claisen() {
    let (doc, arrow) = drawn_claisen();
    check("auto", &doc, arrow, Choices::default());
}

#[test]
fn pinned_claisen() {
    let (doc, arrow, pair) = wrong_claisen(MapOrigin::Automatic);
    check(
        "pinned",
        &doc,
        arrow,
        Choices {
            atom_pairs: vec![pair],
            ..Choices::default()
        },
    );
}

#[test]
fn diels_alder_with_reviewed_charge_and_spin() {
    let (doc, arrow) = diels_alder();
    let choices = |unpaired| Choices {
        states: vec![(0, -2, unpaired), (2, -2, 2)],
        ..Choices::default()
    };
    refusal("SPIN", &doc, arrow, choices(0));
    check("diels", &doc, arrow, choices(2));
}

#[test]
fn two_donors_with_a_hydrogen_pin() {
    let (doc, arrow, [left, right]) = two_donors(false);
    refusal("H REFUSAL", &doc, arrow, Choices::default());
    check(
        "donors",
        &doc,
        arrow,
        Choices {
            hydrogens: vec![(left[&1], right[&4])],
            ..Choices::default()
        },
    );
}

#[test]
fn dihydrogen_from_conditions() {
    let (doc, arrow) = nitrogen_hydrogenation();
    check("conditions", &doc, arrow, Choices::default());
}

#[test]
fn resting_state_routes_to_scheme() {
    let (mut doc, arrow) = claisen();
    let resting = doc.reactions[0].reactants[0].atoms.clone();
    reactions::set_resting_state(&mut doc, &resting, true);
    let result = review(&doc, arrow, Choices::default());
    let route = match &result {
        Review::Scheme => "Scheme",
        Review::Arrow(_) => "Arrow",
        Review::Refused(_) => "Refused",
    };
    assert_eq!(
        format!("ROUTING {route}"),
        CAPTURE.lines().find(|l| l.starts_with("ROUTING ")).unwrap()
    );
    assert!(accept(result).is_err());
}
