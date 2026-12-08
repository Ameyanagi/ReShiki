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

fn accepted(sheet: &Sheet, plan: &str, species: &str) {
    assert_eq!(sheet.mode, Mode::TransitionState);
    let checked = sheet
        .reviewed(false, DEFAULT_PATH_POINTS, PinEdit::Ready)
        .unwrap();
    assert_eq!(
        sheet.can_run(&checked, false, DEFAULT_PATH_POINTS, PinEdit::Ready),
        Ok(())
    );
    assert_eq!(format!("PLAN {:?}", sheet.plan.as_ref().unwrap()), plan);
    assert_eq!(format!("SPECIES {checked:?}"), species);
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

const CLAISEN_PLAN: &str = "PLAN TsPlan { start: Reactant, start_atoms: [1, 2, 3, 4, 5, 6], mapped: [1, 2, 3, 4, 5, 6], mapped_hydrogens: [], dihydrogen: None, form: [(1, 6)], break_: [(3, 4)], hydrogen_moves: [], shape: (1, 1), drawn_charges: (0, 0), atoms: 14 }";
const NEUTRAL_SPECIES: &str = "SPECIES [Species { atoms: [1, 2, 3, 4, 5, 6], coefficient: 1, product: false, charge: 0, multiplicity: 1 }, Species { atoms: [7, 8, 9, 10, 11, 12], coefficient: 1, product: true, charge: 0, multiplicity: 1 }]";
const DIELS_PLAN: &str = "PLAN TsPlan { start: Product, start_atoms: [7, 8, 9, 10, 11, 12], mapped: [1, 2, 3, 4, 5, 6], mapped_hydrogens: [], dihydrogen: None, form: [], break_: [(7, 12), (10, 11)], hydrogen_moves: [], shape: (2, 1), drawn_charges: (0, 0), atoms: 16 }";
const DIELS_SPECIES: &str = "SPECIES [Species { atoms: [1, 2, 3, 4], coefficient: 1, product: false, charge: -2, multiplicity: 3 }, Species { atoms: [5, 6], coefficient: 1, product: false, charge: 0, multiplicity: 1 }, Species { atoms: [7, 8, 9, 10, 11, 12], coefficient: 1, product: true, charge: -2, multiplicity: 3 }]";
const DONORS_PLAN: &str = "PLAN TsPlan { start: Reactant, start_atoms: [1, 2, 3, 4, 5, 6], mapped: [1, 2, 3, 4, 5, 6], mapped_hydrogens: [], dihydrogen: None, form: [], break_: [], hydrogen_moves: [(1, 4), (2, 3)], shape: (1, 1), drawn_charges: (0, 0), atoms: 12 }";
const CONDITIONS_PLAN: &str = "PLAN TsPlan { start: Product, start_atoms: [6, 7, 8, 9], mapped: [1, 2, 3, 4, 5, 6], mapped_hydrogens: [13, 14], dihydrogen: Some(DihydrogenMapping { assignments: [HydrogenAssignment { reactant_atom: 11, product_atom: 13, product_site: 6, map: 5, implicit_product: true }, HydrogenAssignment { reactant_atom: 12, product_atom: 14, product_site: 7, map: 6, implicit_product: true }], ambiguous: false }), form: [(13, 14)], break_: [(6, 13), (7, 14)], hydrogen_moves: [], shape: (2, 1), drawn_charges: (0, 0), atoms: 13 }";
const CONDITIONS_SPECIES: &str = "SPECIES [Species { atoms: [2, 3, 4, 5], coefficient: 1, product: false, charge: 0, multiplicity: 1 }, Species { atoms: [], coefficient: 1, product: false, charge: 0, multiplicity: 1 }, Species { atoms: [6, 7, 8, 9], coefficient: 1, product: true, charge: 0, multiplicity: 1 }]";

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
    accepted(&sheet, CLAISEN_PLAN, NEUTRAL_SPECIES);
}

#[test]
fn claisen_with_a_corrected_c1_pair() {
    // Rebuild the desktop-only wrong_claisen(Automatic) fixture from the same Claisen drawing.
    let (mut doc, arrow) = claisen();
    let [left, right] = sides(&doc, arrow);
    for (&id, number) in right.iter().zip([5, 4, 3, 1, 2, 6]) {
        doc.atom_mut(id).unwrap().map_num = number;
    }
    for atom in &mut doc.atoms {
        atom.map_origin = MapOrigin::Automatic;
    }

    let mut sheet = open(&doc, arrow);
    let proposal = remap(&doc, arrow, &[(left[0], right[0])], Default::default()).unwrap();
    sheet.mapping = Mapping::Proposed(Arc::new(proposal));
    let candidate = sheet.mapping.candidate(Cow::Borrowed(&doc)).unwrap();
    sheet.recompute(&candidate, arrow, &mut vec![], true);
    accepted(&sheet, CLAISEN_PLAN, NEUTRAL_SPECIES);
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
    accepted(&sheet, DIELS_PLAN, DIELS_SPECIES);
}

#[test]
fn two_donors_require_a_hydrogen_pin() {
    // Rebuild the desktop-only two_donors(false) with its tied donor/acceptor positions.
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
    for (map, (x, y)) in [
        (1, (0., 0.)),
        (2, (60., 0.)),
        (3, (0., 30.)),
        (4, (0., -30.)),
    ] {
        doc.atom_mut(left[&map]).unwrap().position = Point::new(x, y);
    }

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
    accepted(&sheet, DONORS_PLAN, NEUTRAL_SPECIES);
}

#[test]
fn dihydrogen_from_conditions_keeps_the_product_start() {
    // Rebuild the desktop-only hydrogenation(true, Some("H₂"), false) with both map-2 atoms changed to N.
    let mut doc = Document::default();
    let arrow = doc.next_id();
    doc.arrows.push(Arrow::new(
        arrow,
        Point::default(),
        Point::new(100., 0.),
        Default::default(),
        Default::default(),
    ));
    let mut reaction = Reaction::new(arrow);
    for product in [false, true] {
        let x = if product { 150. } else { -150. };
        let carbon = doc.add_atom("C", Point::new(x, 0.));
        let nitrogen = doc.add_atom("N", Point::new(x + 40., 0.));
        doc.atom_mut(carbon).unwrap().map_num = 1;
        doc.atom_mut(nitrogen).unwrap().map_num = 2;
        doc.add_bond(carbon, nitrogen, if product { 1 } else { 2 }, "plain");
        let mut atoms = vec![carbon, nitrogen];
        for (i, y) in [-40., 40.].into_iter().enumerate() {
            let methyl = doc.add_atom("C", Point::new(x - 30., y));
            doc.atom_mut(methyl).unwrap().map_num = 3 + i as u32;
            doc.add_bond(carbon, methyl, 1, "plain");
            atoms.push(methyl);
        }
        let role = if product {
            Role::Product
        } else {
            Role::Reactant
        };
        reaction.participants_mut(role).push(Participant {
            atoms,
            coefficient: 1,
        });
    }
    let id = doc.next_id();
    doc.annotations.push(Annotation {
        id,
        position: Point::new(35., -20.),
        text: "H₂".into(),
        format: Default::default(),
        angle: 0.,
    });
    reaction.annotations.push(id);
    doc.reactions.push(reaction);

    accepted(&open(&doc, arrow), CONDITIONS_PLAN, CONDITIONS_SPECIES);
}
