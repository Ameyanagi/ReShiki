//! Sheet parity with the original desktop Calculate → Run capture at fc56d767f.
use super::*;
use crate as fixture_crate;
use crate::document::{Annotation, Arrow, Point};
use crate::reaction_mapping::{propose, remap};
use crate::reactions::{Participant, Role, review::DEFAULT_PATH_POINTS};

#[allow(dead_code)] // The shared file also provides an explicit-H transfer fixture.
#[path = "../../../../../../src/xtb_data/arrow/test_fixtures.rs"]
mod drawings;
use drawings::{assign, claisen, diels_alder, molecule};

mod decisions;
mod launch;

const CAPTURE: &str = include_str!("tests/desktop-capture.txt");
fn captured(case: &str) -> impl Iterator<Item = &'static str> {
    let (_, section) = CAPTURE.split_once(&format!("\nCASE {case}\n")).unwrap();
    section
        .lines()
        .take_while(|line| !line.starts_with("CASE "))
}

fn open(doc: &Document, arrow: u64) -> Sheet {
    let reaction = crate::reactions::preview(doc, arrow).unwrap();
    Sheet::open(
        doc,
        &reaction,
        Mode::TransitionState,
        true,
        false,
        &mut vec![],
    )
    .unwrap()
    .0
}

fn accepted(sheet: &Sheet, case: &str) {
    let mut expected = captured(case);
    assert_eq!(sheet.mode, Mode::TransitionState);
    let checked = sheet
        .reviewed(false, DEFAULT_PATH_POINTS, PinEdit::Ready)
        .unwrap();
    assert_eq!(
        sheet.can_run(&checked, false, DEFAULT_PATH_POINTS, PinEdit::Ready),
        Ok(())
    );
    assert_eq!(
        format!("PLAN {:?}", sheet.plan.as_ref().unwrap()),
        expected.next().unwrap()
    );
    assert_eq!(format!("SPECIES {checked:?}"), expected.next().unwrap());
}

fn refused(sheet: &Sheet, label: &str, expected: &str) {
    let checked = species::validate(&sheet.inputs).unwrap();
    let reason = sheet
        .can_run(&checked, false, DEFAULT_PATH_POINTS, PinEdit::Ready)
        .unwrap_err();
    assert_eq!(format!("{label} {reason:?}"), expected);
    assert_eq!(
        sheet.reviewed(false, DEFAULT_PATH_POINTS, PinEdit::Ready),
        Err(reason)
    );
}

// The desktop-only drawn_claisen fixture removes the roles and map from the shared drawing.
fn drawn_claisen() -> (Document, u64) {
    let (mut doc, arrow) = claisen();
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
    (doc, arrow)
}

#[test]
fn automatic_claisen_finishes_the_missing_map_worker() {
    let (doc, arrow) = drawn_claisen();
    let source = with_roles(&doc, arrow).unwrap();
    let mut sheet = open(&source, arrow);
    let proposal = sheet
        .mapping
        .missing_map(|| propose(&source, arrow, Default::default()).map(Arc::new))
        .unwrap();
    sheet
        .proposed(&source, arrow, proposal, &mut vec![])
        .unwrap();
    accepted(&sheet, "auto");
}

// Rebuild the desktop-only wrong_claisen fixture from the same Claisen drawing.
fn wrong_claisen(origin: MapOrigin) -> (Document, u64, (u64, u64)) {
    let (mut doc, arrow) = claisen();
    let [left, right] = sides(&doc, arrow);
    for (&id, number) in right.iter().zip([5, 4, 3, 1, 2, 6]) {
        doc.atom_mut(id).unwrap().map_num = number;
    }
    for atom in &mut doc.atoms {
        atom.map_origin = origin;
    }
    (doc, arrow, (left[0], right[0]))
}

#[test]
fn claisen_with_a_corrected_c1_pair() {
    let (doc, arrow, pair) = wrong_claisen(MapOrigin::Automatic);
    let mut sheet = open(&doc, arrow);
    let proposal = remap(&doc, arrow, &[pair], Default::default()).unwrap();
    sheet.mapping = Mapping::Proposed(Arc::new(proposal));
    let candidate = sheet.mapping.candidate(Cow::Borrowed(&doc)).unwrap();
    sheet.recompute(&candidate, arrow, &mut vec![], true);
    accepted(&sheet, "pinned");
}

#[test]
fn diels_alder_checks_spin_after_charge_edits() {
    let (doc, arrow) = diels_alder();
    let mut sheet = open(&doc, arrow);
    sheet.inputs[0].charge = "-2".into();
    sheet.inputs[2].charge = "-2".into();
    sheet.inputs[2].unpaired = "2".into();
    refused(
        &sheet,
        "SPIN",
        "SPIN \"The reviewed unpaired electron counts cannot share one spin state along the reaction path\"",
    );
    sheet.inputs[0].unpaired = "2".into();
    accepted(&sheet, "diels");
}

// The desktop-only two_donors fixture can give tied or distinct donor/acceptor distances.
fn two_donors(clear: bool) -> (Document, u64, [std::collections::BTreeMap<u32, u64>; 2]) {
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
    let o3 = if clear { (60., 30.) } else { (0., 30.) };
    for (map, (x, y)) in [(1, (0., 0.)), (2, (60., 0.)), (3, o3), (4, (0., -30.))] {
        doc.atom_mut(left[&map]).unwrap().position = Point::new(x, y);
    }
    (doc, arrow, [left, right])
}

#[test]
fn two_donors_require_a_hydrogen_pin() {
    let (doc, arrow, [left, right]) = two_donors(false);
    let mut sheet = open(&doc, arrow);
    refused(
        &sheet,
        "H REFUSAL",
        "H REFUSAL \"Two ways fit. Click the amber H, then the atom that gets it.\"",
    );
    let pin = HydrogenPin::new(&doc, arrow, left[&1], right[&4]).unwrap();
    assert_eq!(
        sheet.recompute(&doc, arrow, &mut vec![pin], false),
        (false, None)
    );
    accepted(&sheet, "donors");
}

// Rebuild the desktop-only hydrogenation drawing, including the order of its calculation IDs.
fn hydrogenation(oxygen: bool, condition: Option<&str>, drawn_hydrogen: bool) -> (Document, u64) {
    let mut doc = Document::default();
    let arrow = doc.next_id();
    doc.arrows.push(Arrow::new(
        arrow,
        Point::new(0., 0.),
        Point::new(100., 0.),
        Default::default(),
        Default::default(),
    ));
    let mut reaction = Reaction::new(arrow);
    for product in [false, true] {
        let x = if product { 150. } else { -150. };
        let carbon = doc.add_atom("C", Point::new(x, 0.));
        let other = doc.add_atom(if oxygen { "O" } else { "C" }, Point::new(x + 40., 0.));
        doc.atom_mut(carbon).unwrap().map_num = 1;
        doc.atom_mut(other).unwrap().map_num = 2;
        doc.add_bond(carbon, other, if product { 1 } else { 2 }, "plain");
        let mut atoms = vec![carbon, other];
        if oxygen {
            for (i, y) in [-40., 40.].into_iter().enumerate() {
                let methyl = doc.add_atom("C", Point::new(x - 30., y));
                doc.atom_mut(methyl).unwrap().map_num = 3 + i as u32;
                doc.add_bond(carbon, methyl, 1, "plain");
                atoms.push(methyl);
            }
        }
        reaction
            .participants_mut(if product {
                Role::Product
            } else {
                Role::Reactant
            })
            .push(Participant {
                atoms,
                coefficient: 1,
            });
    }
    if drawn_hydrogen {
        let a = doc.add_atom("H", Point::new(-100., 80.));
        let b = doc.add_atom("H", Point::new(-60., 80.));
        doc.add_bond(a, b, 1, "plain");
        reaction.reactants.push(Participant {
            atoms: vec![a, b],
            coefficient: 1,
        });
    }
    if let Some(condition) = condition {
        reaction
            .annotations
            .push(condition_text(&mut doc, condition));
    }
    doc.reactions.push(reaction);
    (doc, arrow)
}

fn condition_text(doc: &mut Document, text: &str) -> u64 {
    let id = doc.next_id();
    doc.annotations.push(Annotation {
        background: None,
        id,
        position: Point::new(35., -20.),
        text: text.into(),
        format: Default::default(),
        angle: 0.,
    });
    id
}

fn nitrogen_hydrogenation() -> (Document, u64) {
    let (mut doc, arrow) = hydrogenation(true, Some("H₂"), false);
    for atom in doc.atoms.iter_mut().filter(|atom| atom.map_num == 2) {
        atom.element = "N".into();
    }
    (doc, arrow)
}

#[test]
fn dihydrogen_from_conditions_keeps_the_product_start() {
    let (doc, arrow) = nitrogen_hydrogenation();
    accepted(&open(&doc, arrow), "conditions");
}

#[test]
fn condition_hydrogen_replans_either_half_of_a_drawn_transition_state() {
    use crate::arrow_labels::{ArrowLabel, Side};
    use crate::graphics::{BracketSides, Graphic, GraphicKind};
    use crate::reactions::{Previews, review};

    let (mut doc, outgoing) = nitrogen_hydrogenation();
    let original = doc.reactions.pop().unwrap();
    doc.arrow_labels.push(ArrowLabel {
        arrow: outgoing,
        annotation: original.annotations[0],
        side: Side::Above,
        gap: None,
    });
    // Insert the bracket and first arrow before the H₂-labelled arrow.
    let mut incoming = doc.arrows[0].clone();
    incoming.id = doc.next_id();
    incoming.start.x -= 300.;
    incoming.end.x -= 300.;
    let first = incoming.id;
    doc.arrows.push(incoming);
    let mut middle = Vec::new();
    for &id in &original.reactants[0].atoms {
        let atom = doc.atom_mut(id).unwrap();
        let position = atom.position;
        let element = atom.element.clone();
        atom.position.x -= 300.;
        middle.push(doc.add_atom(&element, position));
    }
    doc.add_bond(middle[0], middle[1], 7, "plain");
    doc.add_bond(middle[0], middle[2], 1, "plain");
    doc.add_bond(middle[0], middle[3], 1, "plain");
    let mut bracket = Graphic::dragged(
        doc.next_id(),
        GraphicKind::Brackets,
        Point::new(-195., -60.),
        Point::new(-95., 60.),
        Default::default(),
        BracketSides::Both,
        false,
    );
    bracket.superscript = Some("‡".into());
    doc.graphics.push(bracket);
    for assigned in [false, true] {
        if assigned {
            let previews = Previews::new(&doc);
            doc.reactions = vec![
                previews.raw(first).unwrap(),
                previews.raw(outgoing).unwrap(),
            ];
        }
        let (saved, run) =
            review::accept(review::review(&doc, outgoing, Default::default())).unwrap();
        let plan = run.search.unwrap().plan;
        assert!(plan.dihydrogen.is_some());
        for arrow in [first, outgoing] {
            let reaction = crate::reactions::preview(&saved, arrow).unwrap();
            let (inputs, _) = species::inputs(&saved, &reaction).unwrap();
            assert_eq!(species::review_plan(&saved, arrow, &inputs).unwrap(), plan);
        }
    }
}
