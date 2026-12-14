//! Fallback and refusal outcomes asserted by desktop tests at fc56d767f.
use super::*;
use crate::reactions::{
    self,
    review::{CATALYST_NOTE, Card, Choices, ELEMENTARY_STEPS_NOTE, accept, review, tests::ions},
};

fn sheet_for(doc: &Document, arrow: u64, fallback: bool, explicit: bool) -> Sheet {
    let reaction = reactions::preview(doc, arrow).unwrap();
    let source = with_roles(doc, arrow).unwrap();
    Sheet::open(
        &source,
        &reaction,
        Mode::TransitionState,
        fallback,
        explicit,
        &mut vec![],
    )
    .unwrap()
    .0
}

// Rebuild the same drawing as the desktop-only nitro_reduction fixture.
fn nitro_reduction(text: &str, water: bool) -> (Document, u64) {
    let (mut doc, arrow) = hydrogenation(false, None, false);
    doc.atoms.clear();
    doc.bonds.clear();
    let mut reaction = Reaction::new(arrow);
    for product in [false, true] {
        let x = if product { 200. } else { -200. };
        let mut ring = Vec::new();
        for i in 0..6 {
            let angle = std::f32::consts::TAU * i as f32 / 6.;
            let atom = doc.add_atom("C", Point::new(x + 40. * angle.cos(), 40. * angle.sin()));
            doc.atom_mut(atom).unwrap().map_num = i + 1;
            ring.push(atom);
        }
        for (i, (&a, &b)) in ring.iter().zip(ring.iter().cycle().skip(1)).enumerate() {
            doc.add_bond(a, b, if i % 2 == 0 { 2 } else { 1 }, "plain");
        }
        let n = doc.add_atom("N", Point::new(x + 80., 0.));
        doc.atom_mut(n).unwrap().map_num = 7;
        doc.add_bond(ring[0], n, 1, "plain");
        ring.push(n);
        if !product {
            doc.atom_mut(n).unwrap().charge = 1;
        }
        for (index, y) in [-30., 30.].into_iter().enumerate() {
            if !product || water {
                let o = doc.add_atom("O", Point::new(x + 115., y));
                doc.atom_mut(o).unwrap().map_num = 8 + index as u32;
                if product {
                    reaction.products.push(Participant {
                        atoms: vec![o],
                        coefficient: 1,
                    });
                } else {
                    doc.atom_mut(o).unwrap().charge = if index == 0 { 0 } else { -1 };
                    doc.add_bond(n, o, if index == 0 { 2 } else { 1 }, "plain");
                    ring.push(o);
                }
            }
        }
        let side = if product {
            &mut reaction.products
        } else {
            &mut reaction.reactants
        };
        side.insert(
            0,
            Participant {
                atoms: ring,
                coefficient: 1,
            },
        );
    }
    reaction.annotations.push(condition_text(&mut doc, text));
    doc.reactions = vec![reaction];
    (doc, arrow)
}

#[test]
fn the_barrier_note_explains_energy_fallback_on_open() {
    // calculate_hydrogenation_returns_energy_and_explains_the_barrier and
    // balanced_nitro_reduction_calculates_energy_without_a_sheet_on_both_runs.
    for ((doc, arrow), note) in [
        (hydrogenation(true, Some("H₂"), false), CATALYST_NOTE),
        (nitro_reduction("H2, Pd/C", true), ELEMENTARY_STEPS_NOTE),
    ] {
        let sheet = sheet_for(&doc, arrow, true, false);
        assert_eq!(sheet.mode, Mode::Energy);
        // Nitro reduction also has a shape error. The elementary-steps note wins.
        assert_eq!(
            sheet.barrier_refusal().as_ref().map(BarrierRefusal::reason),
            Some(note)
        );
        assert!(
            sheet
                .reviewed(false, DEFAULT_PATH_POINTS, PinEdit::Ready)
                .is_ok()
        );
    }
}

#[test]
fn an_inferred_hydrogenation_falls_back_after_automatic_mapping() {
    // calculate_hydrogenation_returns_energy_and_explains_the_barrier clears the roles
    // and maps for ethylene + H2. It asserts endpoint energy and the catalyst note.
    let (mut doc, arrow) = hydrogenation(false, Some("H2"), false);
    doc.reactions.clear();
    for atom in &mut doc.atoms {
        atom.map_num = 0;
    }
    let source = with_roles(&doc, arrow).unwrap();
    let mut sheet = sheet_for(&doc, arrow, true, false);
    let result = sheet
        .mapping
        .missing_map(|| propose(&source, arrow, Default::default()).map(Arc::new))
        .unwrap();
    sheet.proposed(&source, arrow, result, &mut vec![]);
    let run = sheet
        .reviewed_launch(false, DEFAULT_PATH_POINTS, PinEdit::Ready, false, false)
        .unwrap();
    assert!(run.search.is_none());
    assert_eq!(
        run.barrier_refusal.as_ref().map(BarrierRefusal::reason),
        Some(CATALYST_NOTE)
    );
}

#[test]
fn an_oversize_barrier_reports_the_plan_error() {
    // refused_barrier_runs_the_energy_batch_from_calculate_and_rerun: the mapped
    // 227-carbon fixture reports the planner's size limit on its endpoint energy.
    let (mut doc, arrow) = ions(false);
    doc.atoms.clear();
    for role in [Role::Reactant, Role::Product] {
        let mut atoms = Vec::new();
        for i in 0..227 {
            let id = doc.add_atom("C", Point::new(i as f32 * 24., 0.));
            doc.atom_mut(id).unwrap().map_num = i + 1;
            if let Some(&previous) = atoms.last() {
                doc.add_bond(previous, id, 1, "plain");
            }
            atoms.push(id);
        }
        *doc.reactions[0].participants_mut(role) = vec![Participant {
            atoms,
            coefficient: 1,
        }];
    }
    let sheet = sheet_for(&doc, arrow, true, false);
    assert!(
        sheet
            .barrier_refusal()
            .unwrap()
            .reason()
            .contains("up to 682 atoms")
    );
}

#[test]
fn a_failed_worker_proposal_keeps_its_reason() {
    // failed_automatic_mapping_falls_back_only_when_reaction_energy_is_selected.
    let (mut doc, arrow) = claisen();
    for atom in &mut doc.atoms {
        atom.map_num = 0;
    }
    let reason = "Could not find atom correspondence";
    for (energy, free) in [(true, false), (false, true), (false, false)] {
        let mut sheet = sheet_for(&doc, arrow, energy || free, false);
        sheet.proposed(&doc, arrow, Err(reason.into()), &mut vec![]);
        assert_eq!(
            *sheet.accepted_document(&doc, arrow, false, &[]).unwrap(),
            doc
        );
        if energy || free {
            let run = sheet
                .reviewed_launch(false, DEFAULT_PATH_POINTS, PinEdit::Ready, free, false)
                .unwrap();
            assert!(run.search.is_none());
            // The worker failure wins over the original unmapped-plan error.
            assert_eq!(
                run.barrier_refusal.as_ref().map(BarrierRefusal::reason),
                Some(reason)
            );
        } else {
            assert_eq!(sheet.mode, Mode::TransitionState);
            assert_eq!(
                sheet
                    .reviewed(false, DEFAULT_PATH_POINTS, PinEdit::Ready)
                    .unwrap_err(),
                reason
            );
        }
    }
}

/// A 2→2 search is allowed, but one with no bond change has nothing to
/// search: like any reaction without changes, it runs the reaction energy
/// alone.
#[test]
fn two_to_two_without_a_bond_change_runs_the_reaction_energy_alone() {
    let (mut doc, arrow) = ions(false);
    for atom in &mut doc.atoms {
        atom.element = if atom.map_num == 1 { "O" } else { "C" }.into();
        atom.charge = 0;
    }
    let sheet = sheet_for(&doc, arrow, false, true);
    assert_eq!(sheet.shape, (2, 2));
    assert!(sheet.energy_only(false));
    let run = sheet
        .reviewed_launch(false, DEFAULT_PATH_POINTS, PinEdit::Ready, false, false)
        .unwrap();
    assert!(run.search.is_none());
}

#[test]
fn the_barrier_refuses_an_unexpanded_coefficient() {
    // barrier_support_counts_molecular_species_and_rejects_coefficients asserts that
    // the barrier is unavailable after changing the coefficient; it asserts no refusal text.
    // The headless refusal reuses the sheet's coefficient text.
    let (mut doc, arrow) = ions(false);
    let [left, right] = sides(&doc, arrow);
    doc.add_bond(left[0], left[1], 1, "plain");
    doc.reactions[0].reactants = vec![Participant {
        atoms: right,
        coefficient: 2,
    }];
    doc.reactions[0].products = vec![Participant {
        atoms: left,
        coefficient: 1,
    }];
    let choices = Choices {
        card: Card {
            reaction_energy: false,
            ..Default::default()
        },
        ..Default::default()
    };
    assert_eq!(
        accept(review(&doc, arrow, choices)).unwrap_err(),
        crate::reactions::review::COEFFICIENT_NOTE
    );
}

#[test]
fn run_waits_on_an_imported_pin() {
    // a_pin_over_imported_maps_asks_once_and_cancel_keeps_them checks that Run waits
    // for the answer; pin_clicks_wait_for_the_pending_re_solve checks Run after Cancel.
    let (doc, arrow, pair) = wrong_claisen(MapOrigin::Imported);
    let sheet = sheet_for(&doc, arrow, false, false);
    let result = remap(&doc, arrow, &[pair], Default::default());
    assert!(
        matches!(result, Err(crate::reaction_mapping::RemapError::ReplaceImportedMaps(ref n)) if n == &[1, 5])
    );
    assert!(
        sheet
            .reviewed(false, DEFAULT_PATH_POINTS, PinEdit::ConfirmImported)
            .is_err()
    );
    assert!(
        sheet
            .reviewed(false, DEFAULT_PATH_POINTS, PinEdit::Ready)
            .is_ok()
    );
}

#[test]
fn an_unmapped_diels_alder_waits_for_correspondence() {
    // scan_is_disabled_with_a_reason checks the same pending correspondence on this drawing.
    let (mut doc, arrow) = diels_alder();
    for atom in &mut doc.atoms {
        atom.map_num = 0;
    }
    let sheet = sheet_for(&doc, arrow, false, true);
    assert_eq!(
        sheet
            .reviewed(false, DEFAULT_PATH_POINTS, PinEdit::Ready)
            .unwrap_err(),
        "Finding atom correspondence…"
    );
}

#[test]
fn a_no_change_plan_clears_the_hydrogen_pins() {
    // h_pins_go_when_a_corrected_map_has_no_changes.
    let (doc, arrow, [left, right]) = two_donors(true);
    let mut sheet = sheet_for(&doc, arrow, false, false);
    let mut pins = vec![];
    crate::reactions::review::hydrogen::add_pin(
        &doc,
        arrow,
        sheet.plan.as_mut().unwrap(),
        &mut pins,
        left[&1],
        right[&4],
    )
    .unwrap();
    assert_eq!(pins.len(), 1);
    let mut unchanged = doc.clone();
    for (a, b, order) in [(1, 5, 1), (5, 3, 2), (5, 6, 1), (6, 4, 2), (6, 2, 1)] {
        let (index, _) = unchanged.bond_between(right[&a], right[&b]).unwrap();
        unchanged.bonds[index].order = order;
    }
    let (_, dropped) = sheet.recompute(&unchanged, arrow, &mut pins, false);
    assert_eq!(sheet.plan, Err(TsPlanError::NoChange));
    assert!(pins.is_empty());
    assert_eq!(dropped, Some("An H pin no longer fits, so it was removed."));
}

#[test]
fn headless_pairs_are_refused_like_sheet_clicks() {
    // incompatible_pins_are_explained_at_the_pair on wrong_claisen(Automatic).
    let (doc, arrow, _) = wrong_claisen(MapOrigin::Automatic);
    let [left, right] = sides(&doc, arrow);
    for (pairs, reason) in [
        (vec![(left[0], right[2])], "C → O: different elements"),
        (
            vec![(left[0], right[0]), (left[1], right[0])],
            "Already pinned. Click its chip to unpin.",
        ),
    ] {
        let choices = Choices {
            atom_pairs: pairs,
            ..Default::default()
        };
        assert_eq!(accept(review(&doc, arrow, choices)).unwrap_err(), reason);
    }
}

#[test]
fn headless_calculate_explains_the_hydrogenation_barrier() {
    // calculate_hydrogenation_returns_energy_and_explains_the_barrier, through review().
    let (doc, arrow) = hydrogenation(true, Some("H₂"), false);
    let (_, run) = accept(review(&doc, arrow, Choices::default())).unwrap();
    assert!(run.search.is_none());
    assert_eq!(
        run.barrier_refusal.as_ref().map(BarrierRefusal::reason),
        Some(CATALYST_NOTE)
    );
}
