use super::*;
use crate::arrows::{ArrowStyle, Preset};
use crate::document::{Arrow, Point};
use crate::reactions::{calculation_preview, preview, ts_plan};

const SN2: &[u8] = include_bytes!(
    "../../../../../tests/fixtures/transition-state-endpoints/sn2-chloride-bromomethane.rsk"
);
const DIELS_ALDER: &[u8] = include_bytes!(
    "../../../../../tests/fixtures/transition-state-endpoints/diels-alder-butadiene-ethylene.rsk"
);

fn mechanism(bytes: &[u8], assigned: bool) -> Document {
    let mut doc = Document::from_native_file(bytes).unwrap();
    // The original fixture explicitly assigns the outer endpoints to the
    // first arrow. Draw the two halves instead, with or without saved roles.
    doc.reactions.clear();
    for atom in &mut doc.atoms {
        atom.map_num = 0;
        atom.map_origin = Default::default();
    }
    // Electron flow crosses the gap between the two starting materials.
    doc.arrows.push(Arrow::new(
        doc.next_id(),
        Point::new(10., 0.),
        Point::new(50., -10.),
        Preset::Curved,
        ArrowStyle::preset(Preset::Curved),
    ));
    if assigned {
        let previews = Previews::new(&doc);
        doc.reactions = vec![previews.raw(19).unwrap(), previews.raw(20).unwrap()];
    }
    doc.validate().unwrap();
    doc
}

#[test]
fn assigned_and_inferred_pairs_review_as_one_mapped_search() {
    for (drawing, formula, charge, shape) in [
        (SN2, "CH3BrCl", -1, (2, 2)),
        (DIELS_ALDER, "C6H10", 0, (2, 1)),
    ] {
        for assigned in [true, false] {
            let doc = mechanism(drawing, assigned);
            let previews = Previews::new(&doc);
            let resolved = previews.resolve(19).unwrap();
            assert_eq!(resolved, previews.resolve(20).unwrap());
            let ts = resolved.transition_state.unwrap();
            assert_eq!((ts.bracket, ts.incoming, ts.outgoing), (25, 19, 20));
            assert_eq!(ts.atoms, [7, 8, 9, 10, 11, 12]);
            assert_eq!(ts.formula, formula);
            assert_eq!(ts.charge, charge);
            assert_eq!(
                resolved.reaction.reactants,
                previews.raw(19).unwrap().reactants
            );
            assert_eq!(
                resolved.reaction.products,
                previews.raw(20).unwrap().products
            );
            for arrow in [19, 20] {
                assert_eq!(calculation_preview(&doc, arrow).unwrap(), resolved.reaction);
                assert_eq!(
                    review::scheme::preview(&doc, arrow).unwrap(),
                    resolved.reaction
                );
                review::barrier_available(&doc, arrow).unwrap();
                let (accepted, run) =
                    review::accept(review::review(&doc, arrow, Default::default())).unwrap();
                let search = run.search.unwrap();
                assert_eq!(search.charge, charge);
                assert_eq!(search.plan.shape, shape);
                if shape == (2, 2) {
                    assert_eq!(search.plan.form, [(1, 2)]);
                    assert_eq!(search.plan.break_, [(2, 3)]);
                } else {
                    assert_eq!(search.plan.start, ts_plan::Side::Product);
                    assert_eq!(search.plan.break_, [(13, 18), (16, 17)]);
                }
                assert!(
                    search
                        .plan
                        .start_atoms
                        .iter()
                        .all(|id| !ts.atoms.contains(id))
                );
                assert_eq!(accepted.reactions, doc.reactions);
                let reopened = Document::from_native_file(&accepted.file_json().unwrap()).unwrap();
                assert_eq!(reopened.reactions, doc.reactions);
                assert_eq!(ts_plan::plan(&reopened, arrow).unwrap(), search.plan);
            }
        }
    }
}

#[test]
fn anchored_electron_flow_recovers_an_off_row_chloride_only_for_inferred_roles() {
    use crate::arrow_anchors::{self, Pick};
    let mut doc = mechanism(SN2, false);
    doc.atom_mut(1).unwrap().position = Point::new(0., -55.);
    // An unattached curve cannot identify either participant.
    assert_eq!(preview(&doc, 19), Err(COMPOSITION));
    let original = Previews::new(&doc).raw(19).unwrap();
    assert_eq!(original.reactants.len(), 1);
    arrow_anchors::create(
        &mut doc,
        &Pick::Atom(1),
        &Pick::Atom(2),
        Preset::Curved,
        ArrowStyle::preset(Preset::Curved),
    )
    .unwrap();
    doc.validate().unwrap();
    for arrow in [19, 20] {
        let reaction = preview(&doc, arrow).unwrap();
        assert_eq!(reaction.reactants.len(), 2);
        assert!(reaction.reactants.iter().any(|p| p.atoms == [1]));
        assert_eq!(calculation_preview(&doc, arrow).unwrap(), reaction);
        assert_eq!(review::scheme::preview(&doc, arrow).unwrap(), reaction);
        let (_, run) = review::accept(review::review(&doc, arrow, Default::default())).unwrap();
        assert_eq!(run.search.unwrap().charge, -1);
    }
    for purpose in [
        crate::purpose::Purpose::Reference,
        crate::purpose::Purpose::Illustration,
    ] {
        let mut excluded = doc.clone();
        assert!(crate::purpose::set(&mut excluded, &[1], purpose));
        assert_eq!(preview(&excluded, 19), Err(COMPOSITION));
    }
    // A reagent above the incoming shaft also spans the left boundary
    // of the outgoing arrow's row. Count it just once as a reactant.
    let mut above = doc.clone();
    above.atom_mut(1).unwrap().position = Point::new(296.1, -20.);
    let raw = Previews::new(&above).raw(19).unwrap();
    assert!(raw.agents.iter().any(|agent| agent.atoms == [1]));
    let step = preview(&above, 19).unwrap();
    assert_eq!(step, calculation_preview(&above, 20).unwrap());
    assert_eq!(step.reactants.len(), 2);
    assert!(step.reactants.iter().any(|p| p.atoms == [1]));
    assert!(step.agents.is_empty());
    crate::reactions::set_resting_state(&mut doc, &[1], true);
    assert_eq!(preview(&doc, 19), Err(COMPOSITION));
    crate::reactions::set_resting_state(&mut doc, &[1], false);
    doc.reactions.push(original);
    assert_eq!(preview(&doc, 19), Err(COMPOSITION));
}

#[test]
fn bracket_charge_counts_once_and_must_agree_with_the_endpoints() {
    for (text, expected) in [
        ("‡", None),
        ("‡−", Some(-1)),
        ("‡⁻", Some(-1)),
        ("⁻‡", Some(-1)),
        ("2-‡", Some(-2)),
        ("‡ −", Some(-1)),
        ("‡2+", Some(2)),
        ("‡²⁻", Some(-2)),
    ] {
        assert_eq!(transition_state_charge(text), Some(expected));
    }
    for text in [
        "−",
        "+",
        "‡0+",
        "‡++",
        "‡1",
        "‡1234+",
        "TS‡",
        "‡text",
        "⁻‡⁻",
        "‡‡",
    ] {
        assert_eq!(transition_state_charge(text), None);
    }
    let mut doc = mechanism(SN2, true);
    doc.graphics[0].superscript = Some("‡−".into());
    let one = Previews::new(&doc).resolve(19).unwrap();
    assert_eq!(one.transition_state.as_ref().unwrap().charge, -1);
    doc.atom_mut(8).unwrap().charge = 0;
    for text in ["‡−", "⁻‡", "‡ −"] {
        doc.graphics[0].superscript = Some(text.into());
        assert_eq!(Previews::new(&doc).resolve(19).unwrap(), one);
    }
    doc.graphics[0].superscript = Some("2-‡".into());
    assert_eq!(preview(&doc, 19).unwrap_err(), CHARGE);
    doc.graphics[0].superscript = Some("‡+".into());
    assert_eq!(preview(&doc, 20).unwrap_err(), CHARGE);
    doc.atom_mut(8).unwrap().charge = -1;
    assert!(preview(&doc, 19).unwrap_err().contains("conflicts"));
}

#[test]
fn both_arrows_can_record_the_same_outer_species() {
    let mut doc = Document::from_native_file(SN2).unwrap();
    let incoming = doc.reactions[0].clone();
    let mut outgoing = incoming.clone();
    outgoing.arrow = 20;
    outgoing.reactants.reverse();
    outgoing.reactants[0].atoms.reverse();
    doc.reactions.insert(0, outgoing);
    // Neither reactant is inside the arrow's row. Explicit roles still apply.
    for id in 1..=6 {
        doc.atom_mut(id).unwrap().position.y -= 240.;
    }
    // Chloride is over the incoming shaft. The substrate sits to its left.
    doc.atom_mut(1).unwrap().position = Point::new(296., -80.);
    doc.validate().unwrap();
    let source = doc.clone();
    let previews = Previews::new(&doc);
    let resolved = previews.resolve(20).unwrap();
    assert_eq!(resolved.reaction, incoming);
    assert_eq!(resolved, previews.resolve(19).unwrap());
    assert!(previews.same_step(19, 20));
    let ts = resolved.transition_state.unwrap();
    assert_eq!((ts.bracket, ts.incoming, ts.outgoing), (25, 19, 20));
    assert_eq!(ts.charge, -1);
    assert_eq!(ts.formula, "CH3BrCl");
    for arrow in [19, 20] {
        assert_eq!(calculation_preview(&doc, arrow).unwrap(), incoming);
        assert_eq!(review::scheme::preview(&doc, arrow).unwrap(), incoming);
        let (accepted, run) =
            review::accept(review::review(&doc, arrow, Default::default())).unwrap();
        assert_eq!(accepted.reactions, doc.reactions);
        assert_eq!(
            ts_plan::plan(&accepted, arrow).unwrap(),
            run.search.unwrap().plan
        );
    }
    let (projected, id) = previews.projection(20).unwrap().unwrap();
    assert_eq!(id, 19);
    assert_eq!(projected.reactions, [incoming]);
    assert_eq!(doc, source);

    // Both ions now lie inside the row, just past their arrow midpoints
    // on the side containing the transition state.
    doc.atom_mut(1).unwrap().position = Point::new(300., -20.);
    doc.atom_mut(18).unwrap().position = Point::new(655., -20.);
    let resolved = Previews::new(&doc).resolve(20).unwrap();
    assert_eq!(resolved.transition_state, Some(ts));
    assert_eq!(calculation_preview(&doc, 20).unwrap(), resolved.reaction);

    doc.reactions[0].reactants[0].coefficient = 2;
    assert!(
        Previews::new(&doc)
            .resolve(20)
            .unwrap()
            .transition_state
            .is_none()
    );
    doc.reactions[0].reactants[0].coefficient = 1;
    doc.arrows[1].start.y += 400.;
    doc.arrows[1].end.y += 400.;
    assert!(
        Previews::new(&doc)
            .resolve(19)
            .unwrap()
            .transition_state
            .is_none()
    );
}

#[test]
fn explicit_roles_keep_the_same_step_and_reagent_across_calculation_and_inspection() {
    let mut doc = Document::from_native_file(SN2).unwrap();
    // The only reactant near the row is also a marked resting state.
    doc.atom_mut(1).unwrap().position.y = 18.;
    crate::reactions::set_resting_state(&mut doc, &[1], true);
    for id in 2..=6 {
        doc.atom_mut(id).unwrap().position.y -= 240.;
    }
    let a = doc.add_atom("C", Point::new(276., 0.));
    let b = doc.add_atom("O", Point::new(316., 0.));
    doc.add_bond(a, b, 1, "plain");
    doc.reactions[0].agents.push(Participant {
        atoms: vec![a, b],
        coefficient: 1,
    });
    let mut outgoing = doc.reactions[0].clone();
    outgoing.arrow = 20;
    outgoing.agents[0].atoms.reverse();
    doc.reactions.push(outgoing);
    doc.validate().unwrap();
    for arrow in [19, 20] {
        assert_eq!(preview(&doc, arrow).unwrap(), doc.reactions[0]);
        assert_eq!(calculation_preview(&doc, arrow).unwrap(), doc.reactions[0]);
        assert_eq!(
            review::scheme::preview(&doc, arrow).unwrap(),
            doc.reactions[0]
        );
    }
    doc.reactions[1].agents[0].coefficient = 2;
    assert!(
        preview(&doc, 20)
            .unwrap_err()
            .contains("conflicting reaction roles")
    );
    // Once unassigned, the extra molecule makes the inner end ambiguous.
    for step in &mut doc.reactions {
        step.agents.clear();
    }
    assert_eq!(preview(&doc, 20).unwrap().arrow, 20);
}

#[test]
fn an_explicit_net_pair_can_mark_a_transition_without_partial_bonds() {
    let mut doc = Document::from_native_file(DIELS_ALDER).unwrap();
    for bond in &mut doc.bonds {
        if partial(bond) {
            bond.order = 1;
            bond.display = "solid".into();
        }
    }
    let mut outgoing = doc.reactions[0].clone();
    outgoing.arrow = 20;
    doc.reactions.push(outgoing);
    let step = Previews::new(&doc).resolve(19).unwrap();
    assert!(step.transition_state.unwrap().partial_bonds.is_empty());
    doc.reactions.clear();
    assert!(
        Previews::new(&doc)
            .resolve(19)
            .unwrap()
            .transition_state
            .is_none()
    );
}

#[test]
fn ordinary_brackets_and_unpaired_markers_preserve_the_drawn_roles() {
    let mut original = Document::from_native_file(SN2).unwrap();
    for text in ["‡", "⁻‡", "2-‡", "‡ −"] {
        original.graphics[0].superscript = Some(text.into());
        assert_eq!(preview(&original, 19).unwrap(), original.reactions[0]);
        assert!(review::species::has_drawn_transition_state(
            &original,
            &preview(&original, 20).unwrap()
        ));
    }
    let mut doc = mechanism(SN2, true);
    for text in ["−", "", "n", "TS‡"] {
        doc.graphics[0].superscript = Some(text.into());
        assert_eq!(preview(&doc, 19).unwrap(), doc.reactions[0]);
    }
    doc.graphics[0].superscript = Some("‡".into());
    doc.graphics[0].sides = BracketSides::Left;
    assert_eq!(preview(&doc, 20).unwrap(), doc.reactions[1]);
    doc.graphics[0].sides = BracketSides::Both;
    doc.graphics[0].axis_x.x *= 0.8;
    assert_eq!(preview(&doc, 19).unwrap(), doc.reactions[0]);
}

#[test]
fn outgoing_resting_state_routes_both_arrows_to_the_scheme() {
    for assigned in [true, false] {
        let mut doc = mechanism(SN2, assigned);
        let id = doc.add_atom("O", Point::new(661., -55.));
        crate::reactions::set_resting_state(&mut doc, &[id], true);
        if assigned {
            doc.reactions[1].agents.push(Participant {
                atoms: vec![id],
                coefficient: 1,
            });
        }
        for arrow in [19, 20] {
            assert_eq!(review::scheme::preview(&doc, arrow).unwrap().arrow, 19);
            assert!(matches!(
                review::review(&doc, arrow, Default::default()),
                review::Review::Scheme
            ));
        }
    }
}

#[test]
fn outgoing_pin_release_uses_the_net_endpoints() {
    use crate::document::MapOrigin;

    let mut doc = mechanism(SN2, true);
    for id in [2, 14] {
        let atom = doc.atom_mut(id).unwrap();
        atom.map_num = 42;
        atom.map_origin = MapOrigin::User;
    }
    let source = review::sheet::detached(&doc, 20, &[42]).unwrap();
    for id in [2, 14] {
        assert_eq!(source.atom(id).unwrap().map_origin, MapOrigin::Automatic);
        assert_eq!(doc.atom(id).unwrap().map_origin, MapOrigin::User);
    }
}

#[test]
fn ambiguous_brackets_and_conflicting_composition_are_refused() {
    let mut doc = mechanism(DIELS_ALDER, true);
    let mut bracket = doc.graphics[0].clone();
    bracket.id = doc.next_id();
    doc.graphics.push(bracket);
    assert_eq!(preview(&doc, 19).unwrap_err(), AMBIGUOUS);
    assert!(!Previews::new(&doc).same_step(19, 20));
    doc.graphics.pop();
    doc.atom_mut(7).unwrap().explicit_h += 1;
    assert_eq!(preview(&doc, 20).unwrap_err(), COMPOSITION);
}

#[test]
fn a_second_incoming_arrow_never_silently_wins() {
    let mut both = Document::from_native_file(SN2).unwrap();
    let mut second = both.reactions[0].clone();
    second.arrow = 20;
    both.reactions.push(second);
    for mut doc in [mechanism(SN2, true), both] {
        let mut arrow = doc.arrows[0].clone();
        arrow.id = doc.next_id();
        let mut reaction = doc.reactions[0].clone();
        reaction.arrow = arrow.id;
        doc.arrows.push(arrow);
        doc.reactions.push(reaction);
        doc.validate().unwrap();
        for step in &doc.reactions {
            assert_eq!(preview(&doc, step.arrow).unwrap_err(), AMBIGUOUS);
        }
    }
}

#[test]
fn partial_links_only_have_transition_state_meaning_inside_the_marker() {
    let mut doc = mechanism(DIELS_ALDER, true);
    let ts_atoms = &doc.reactions[0].products[0].atoms;
    for bond in &mut doc.bonds {
        if ts_atoms.contains(&bond.a) {
            bond.order = 7;
            bond.display = "plain".into();
        }
    }
    let ts = Previews::new(&doc)
        .resolve(20)
        .unwrap()
        .transition_state
        .unwrap();
    assert_eq!(ts.partial_bonds.len(), 6);
    assert_eq!(ts.formula, "C6H10");
    assert!(review::counts(&doc, ts_atoms).is_err());
    doc.graphics[0].superscript = None;
    assert_eq!(preview(&doc, 19).unwrap(), doc.reactions[0]);
}
