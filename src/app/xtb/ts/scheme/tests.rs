//! Exercise the entry command and atom-map handoff without launching xTB.
use super::super::review;
use super::*;
use crate::app::xtb::ts::card::tests::hydrogen_transfer;
use reshiki::document::Point;

#[test]
fn continuing_a_scheme_warning_starts_the_energy_jobs() {
    let mut doc = reshiki::document::Document::from_json(include_bytes!(
        "../../../../../tests/fixtures/transition-state-endpoints/sn2-chloride-bromomethane.rsk"
    ))
    .unwrap();
    let arrows = vec![doc.arrows[0].id, doc.arrows[1].id];
    let second = plan::preview(&doc, arrows[1]).unwrap();
    doc.reactions[0].products = second.reactants.clone();
    doc.reactions.push(second);
    // An open bracket keeps its ‡ warning but never joins the two arrows.
    doc.graphics[0].sides = reshiki::graphics::BracketSides::Left;
    let previews = reshiki::reactions::Previews::new(&doc);
    assert!(
        previews
            .resolve(arrows[1])
            .unwrap()
            .transition_state
            .is_none()
    );
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.doc = doc;
    app.tab.selected = arrows;

    let _ = app.update(Action::Open.into());
    assert!(app.scheme_sheet_visible(), "{}", app.status);
    assert_eq!(app.tab.xtb.scheme.as_ref().unwrap().plan.steps.len(), 2);
    assert!(app.tab.xtb.scheme.as_ref().unwrap().endpoint_warning);
    assert!(!app.xtb_scheme_running());
    for step in 0..2 {
        let _ = app.update(Action::Toggle(step, Quantity::Barrier).into());
    }
    let _ = app.update(Action::Run.into());
    assert!(!app.scheme_sheet_visible());
    assert!(
        app.tab.xtb.scheme.as_ref().unwrap().work.running(),
        "{}",
        app.status
    );
}

#[test]
fn the_selected_scheme_reviews_only_the_step_requesting_a_barrier() {
    let (mut doc, first) = hydrogen_transfer();
    // Return from the shared intermediate to the starting material.
    let mut arrow = doc.arrows[0].clone();
    arrow.id = doc.next_id();
    arrow.start = Point::new(280., 100.);
    arrow.end = Point::new(120., 100.);
    let second = arrow.id;
    doc.arrows.push(arrow);
    let mut reverse = doc.reactions[0].clone();
    reverse.arrow = second;
    std::mem::swap(&mut reverse.reactants, &mut reverse.products);
    doc.reactions.push(reverse);
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.doc = doc.clone();
    app.tab.selected = vec![second, first];
    let entry = app
        .context_commands()
        .into_iter()
        .find(|c| c.menu == "Calculate scheme…")
        .unwrap();
    assert!(entry.enabled);
    let _ = app.update(entry.message);
    let _ = app.update(Action::Toggle(0, Quantity::Barrier).into());
    let _ = app.update(Action::Run.into());
    assert!(app.ts_review_visible(), "{}", app.status);
    let reviews = app
        .tab
        .xtb
        .scheme
        .as_ref()
        .unwrap()
        .reviews
        .as_ref()
        .unwrap();
    assert_eq!(reviews.active, Some(1));
    assert!(reviews.pending.is_empty());
    let _ = app.update(Message::Xtb(xtb::Action::Ts(TsAction::ReviewSheet(
        review::Action::Accept,
    ))));
    let reviews = app
        .tab
        .xtb
        .scheme
        .as_ref()
        .unwrap()
        .reviews
        .as_ref()
        .unwrap();
    assert!(matches!(reviews.inputs[0], Ok(None)));
    assert!(reviews.inputs[1].as_ref().unwrap().is_some());
    assert!(!app.ts_review_open());
    assert_eq!(app.tab.doc, doc);
    let _ = app.update(Action::Cancel.into());
    assert!(!app.xtb_scheme_running());
    app.tab.selected = vec![first];
    assert!(!app.xtb_scheme_selected());
    let row = app.context_commands();
    assert!(!row.iter().any(|c| c.menu == "Calculate scheme…"));
    assert!(row.iter().any(|c| matches!(c.message, Message::Xtb(xtb::Action::Ts(TsAction::Calculate(id))) if id == first)));
}

#[test]
fn selecting_atoms_with_former_arrow_ids_shows_the_molecule() {
    let (doc, plan) = plan::example();
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.doc = doc;
    app.tab.selected = plan.arrows.clone();
    let _ = app.update(Action::Open.into());
    let _ = app.update(Action::Close.into());
    assert!(app.xtb_scheme_selected());

    let mut molecule = reshiki::document::Document::default();
    for (index, &id) in plan.arrows.iter().enumerate() {
        molecule.add_atom("C", Point::new(index as f32 * 36., 0.));
        molecule.atoms[index].id = id;
    }
    molecule.add_bond(plan.arrows[0], plan.arrows[1], 1, "plain");
    app.tab.doc = molecule;
    assert!(!app.xtb_scheme_selected());
    assert_eq!(app.xtb_target(), Some(plan.arrows));
}

#[test]
fn single_arrow_calculation_excludes_an_incompatible_resting_state() {
    use reshiki::document::Arrow;
    use reshiki::reactions;
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let doc = &mut app.tab.doc;
    doc.add_atom("C", Point::new(-110., 0.));
    doc.add_atom("C", Point::new(110., 0.));
    let resting = doc.add_atom("O", Point::new(-30., 24.));
    let arrow = doc.next_id();
    doc.arrows.push(Arrow::new(
        arrow,
        Point::new(-40., 0.),
        Point::new(40., 0.),
        Default::default(),
        Default::default(),
    ));
    reactions::set_resting_state(doc, &[resting], true);
    let ordinary = reactions::preview(doc, arrow).unwrap();
    assert!(
        ordinary
            .reactants
            .iter()
            .any(|part| part.atoms == [resting])
    );
    app.tab.selected = vec![arrow];
    let _ = app.update(Message::Xtb(xtb::Action::Ts(TsAction::Calculate(arrow))));
    let plan = &app
        .tab
        .xtb
        .scheme
        .as_ref()
        .expect("the calculation planner handles the mark")
        .plan;
    assert_eq!(plan.reference, None);
    assert!(
        plan.species
            .iter()
            .all(|species| !species.atoms.contains(&resting))
    );
    assert!(
        plan.notes
            .iter()
            .any(|note| note.contains("atom inventory or charge differs")
                && note.contains("first reactants as zero")),
        "{:?}",
        plan.notes
    );
}

#[test]
fn command_palette_opens_the_scheme_with_its_balance_notes() {
    use crate::app::command_palette::Action as Commands;
    let (doc, plan) = plan::example();
    let (mut app, _) = App::new();
    app.tab.doc = doc;
    app.tab.selected = plan.arrows.clone();
    app.tab.busy = false;
    for action in [
        Commands::Open,
        Commands::Query("Calculate scheme".into()),
        Commands::Submit,
    ] {
        let _ = app.update(Message::Commands(action));
    }
    assert!(app.scheme_sheet_visible(), "{}", app.status);
    let state = app.tab.xtb.scheme.as_ref().unwrap();
    assert_eq!(state.plan.arrows, plan.arrows);
    assert!(state.plan.notes.iter().any(|note| note.contains("H₂O")));
    let _ = app.update(Action::Toggle(0, Quantity::Barrier).into());
    let _ = app.update(Action::Close.into());
    let _ = app.update(Action::Open.into());
    assert!(app.tab.xtb.scheme.as_ref().unwrap().options[0].barrier);
}

#[test]
fn skipping_a_barrier_preserves_endpoint_choices_and_continues_the_map_queue() {
    let (doc, plan) = plan::example();
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.doc = doc.clone();
    app.tab.selected = plan.arrows;
    let _ = app.update(Action::Open.into());
    let _ = app.update(Action::Toggle(0, Quantity::Energy).into());
    for quantity in [Quantity::FreeEnergy, Quantity::FreeBarrier] {
        let _ = app.update(Action::Toggle(0, quantity).into());
    }
    let _ = app.update(Action::Run.into());
    let _ = app.update(Message::Xtb(xtb::Action::Ts(TsAction::ReviewSheet(
        review::Action::SkipBarrier,
    ))));
    let state = app.tab.xtb.scheme.as_ref().unwrap();
    assert_eq!(
        state.reviewed_step(0).unwrap().0,
        StepOptions {
            reaction_energy: true,
            barrier: false,
            free_energy: true,
            free_barrier: false,
        }
    );
    assert!(state.options[1].barrier);
    let reviews = state.reviews.as_ref().unwrap();
    assert!(matches!(reviews.inputs[0], Ok(None)));
    assert_eq!(reviews.active, None);
    assert_eq!(reviews.pending.iter().copied().collect::<Vec<_>>(), [1]);
    let next = reviews.id;
    let _ = app.update(Action::Next(next).into());
    assert_eq!(
        app.tab
            .xtb
            .scheme
            .as_ref()
            .unwrap()
            .reviews
            .as_ref()
            .unwrap()
            .active,
        Some(1)
    );
    assert!(app.ts_review_open());
    assert_eq!(app.tab.doc, doc);
    assert!(!app.tab.history.can_undo());
}

#[test]
fn a_late_event_after_cancel_cannot_replace_status_after_a_chemistry_edit() {
    let (doc, plan) = plan::example();
    let (mut app, _) = App::new();
    app.tab.doc = doc;
    app.tab.selected = plan.arrows;
    app.tab.busy = false;
    let _ = app.update(Action::Open.into());
    let work = &mut app.tab.xtb.scheme.as_mut().unwrap().work;
    let late = work.completion_event();
    work.cancel();
    app.tab.doc.atoms[0].charge += 1;
    app.tab.revision += 1;
    app.status = "The user's next action".into();
    let _ = app.update(Action::Event(Box::new(late)).into());
    assert_eq!(app.status, "The user's next action");
}

#[test]
fn retry_after_a_stereo_failure_recaptures_the_replacement_conformer() {
    use reshiki::models3d::{ForceField, Hydrogen, Model3d, Placed};
    use reshiki::science;

    let (mut doc, plan) = plan::example();
    let index = plan.steps[0].products[0].species;
    let [left, right] = plan.species[index].atoms[..] else {
        panic!("expected the shared ethene intermediate");
    };
    let model = Model3d::new(
        &doc,
        vec![
            Placed {
                id: left,
                xyz: [0., 0., 0.],
            },
            Placed {
                id: right,
                xyz: [1.3, 0., 0.],
            },
        ],
        [(left, -0.5), (right, 1.8)]
            .into_iter()
            .flat_map(|(parent, x)| {
                [-0.9, 0.9].map(|y| Hydrogen {
                    parent,
                    xyz: [x, y, 0.],
                })
            })
            .collect(),
        ForceField::Mmff94s,
    );
    doc.models.push(model);
    reshiki::models3d::require_version(&mut doc);
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.doc = doc;
    app.tab.selected = plan.arrows;
    let _ = app.update(Action::Open.into());
    let state = app.tab.xtb.scheme.as_mut().unwrap();
    let launch = |state: &State| {
        science::launch(&state.plan.species[index].calculation, left, 0, 1).unwrap()
    };
    let old = launch(state);
    state.sheet = false;
    state.work.steps =
        vec![
            run::StepStatus::Failed("Optimization changed the drawing's stereochemistry".into());
            2
        ];

    let before = app.tab.doc.clone();
    app.tab.doc.models[0].hydrogens[0].xyz[1] = -1.1;
    app.changed(before);
    let current = science::launch(&app.tab.doc, left, 0, 1).unwrap();
    assert_ne!(old.frame.hash(), current.frame.hash());
    assert!(app.xtb_scheme_current());

    let _ = app.update(Action::Retry(0).into());
    let state = app.tab.xtb.scheme.as_ref().unwrap();
    assert_eq!(state.reviews.as_ref().unwrap().retry, Some(0));
    assert_eq!(launch(state).frame.hash(), current.frame.hash());
}

fn finish_scheme_with_skips(reasons: [&str; 2]) -> App {
    let (doc, plan) = plan::example();
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.doc = doc;
    app.tab.selected = plan.arrows;
    let _ = app.update(Action::Open.into());
    let _ = app.update(Action::Run.into());
    for (index, reason) in reasons.into_iter().enumerate() {
        let _ = app.xtb_scheme_reviewed(index, Err(reason.into()));
        app.tab.xtb.ts_review = None;
        let id = app
            .tab
            .xtb
            .scheme
            .as_ref()
            .unwrap()
            .reviews
            .as_ref()
            .unwrap()
            .id;
        let _ = app.update(Action::Next(id).into());
    }
    let state = app.tab.xtb.scheme.as_mut().unwrap();
    state.work.steps.fill(run::StepStatus::Done);
    let finish = state.work.completion_event();
    let _ = app.update(Action::Event(Box::new(finish)).into());
    app
}

#[test]
fn completion_counts_requested_barriers_and_explains_each_skip() {
    let no_change = reshiki::reactions::ts_plan::TsPlanError::NoChange.to_string();
    let app = finish_scheme_with_skips([&no_change, review::NO_CHANGE_NOTE]);
    assert_eq!(
        app.status,
        "Scheme complete · 0 of 2 barriers · 2 skipped (no bond change)"
    );
    let state = app.tab.xtb.scheme.as_ref().unwrap();
    assert!(state.options.iter().all(|options| options.barrier));
    assert!(state.plan.steps.iter().all(|step| {
        step.notes
            .iter()
            .any(|note| note == "Barrier skipped: no bond change")
    }));
}

#[test]
fn hydrogenation_skips_keep_their_specific_reasons_when_the_scheme_finishes() {
    for (reason, detail) in [
        (CATALYST_NOTE, "needs the catalyst in the drawing"),
        (ELEMENTARY_STEPS_NOTE, "needs explicit elementary steps"),
    ] {
        // In the example scheme the second step requires an added H₂.
        let app = finish_scheme_with_skips([reason, reason]);
        assert_eq!(
            app.status,
            format!("Scheme complete · 0 of 2 barriers · 2 skipped ({detail})")
        );
        let state = app.tab.xtb.scheme.as_ref().unwrap();
        assert!(state.options.iter().all(|options| options.barrier));
        for step in &state.plan.steps {
            assert_eq!(plan::skipped_barrier(step), Some(detail));
        }
    }
}

fn finish_two_arrow_scheme(app: &mut App, first: u64) {
    let doc = &mut app.tab.doc;
    let mut back = doc.arrows[0].clone();
    back.id = doc.next_id();
    std::mem::swap(&mut back.start, &mut back.end);
    let second = back.id;
    doc.arrows.push(back);
    let mut reverse = doc.reactions[0].clone();
    reverse.arrow = second;
    std::mem::swap(&mut reverse.reactants, &mut reverse.products);
    doc.reactions.push(reverse);
    app.tab.selected = vec![first, second];
    let _ = app.update(Action::Open.into());
    let _ = app.update(Action::Close.into());
    let scheme = app.tab.xtb.scheme.as_mut().unwrap();
    assert_eq!(scheme.plan.steps.len(), 2);
    for &arrow in &scheme.plan.arrows {
        let mut step = run::StepValue::empty(arrow, scheme.level);
        step.energy = Some(-12.5);
        scheme.work.steps.push(run::StepStatus::Done);
        scheme.work.report.steps.push(Some(step));
    }
    app.tab.selected = vec![first];
}

#[test]
fn restoring_a_single_path_preserves_setup_results_and_pending_save() {
    use crate::app::xtb::ts::{card, tests::irc_profile::canceled_path_fixture};
    let (mut app, arrow, _) = canceled_path_fixture(finish_two_arrow_scheme);
    let card::ArrowResult::Found(result) = app.xtb_ts_card_result(arrow) else {
        panic!("single-arrow result missing")
    };
    let result = result.clone();
    let multi = app.tab.xtb.scheme.as_ref().unwrap().plan.clone();
    let other = multi
        .arrows
        .iter()
        .copied()
        .find(|id| *id != arrow)
        .unwrap();
    let single = Plan::single(&app.tab.doc, other).unwrap();
    for (sheet, save, several) in [
        (true, None, false),
        (false, None, true),
        (false, Some(false), false),
        (false, None, false),
    ] {
        app.tab.xtb.single_path = None;
        let current = app.tab.xtb.scheme.as_mut().unwrap();
        current.sheet = sheet;
        current.pending_save = save;
        current.plan = if several {
            multi.clone()
        } else {
            single.clone()
        };
        let mut completed = run::StepValue::empty(current.plan.arrows[0], current.level);
        completed.energy = Some(-12.5);
        current.work.report.steps = vec![Some(completed)];
        let arrows = current.plan.arrows.clone();
        app.xtb_restore_single_path(&result);
        assert!(app.xtb_single_path_for(&result));
        let after = app.tab.xtb.scheme.as_ref().unwrap();
        assert_eq!(after.sheet, sheet);
        assert_eq!(after.pending_save, save);
        assert_eq!(after.plan.arrows, arrows);
        assert_eq!(
            after.work.report.steps[0].as_ref().unwrap().energy,
            Some(-12.5)
        );
    }
}

#[test]
fn finished_scheme_and_single_arrow_keep_their_own_paths() {
    use crate::app::xtb::ts::tests::irc_profile::canceled_path_fixture;
    let (mut app, arrow, _) = canceled_path_fixture(finish_two_arrow_scheme);
    let result = app.xtb_ts_card_result(arrow).found().unwrap().clone();
    app.xtb_show_result(&result);
    assert!(!app.xtb_scheme_palette_visible());
    assert!(
        app.xtb_single_path_for(&result),
        "the Path tab fell back to the plain IRC"
    );
    app.xtb_place_energy_profile(Some(arrow));
    let profile = app
        .tab
        .doc
        .graphics
        .last()
        .unwrap()
        .energy_profile
        .as_ref()
        .unwrap();
    assert_eq!(profile.states[2].label, "Resting state");
    assert_eq!(profile.steps.len(), 2);
    assert!(profile.steps[1].unresolved);
    let count = app.tab.doc.graphics.len();
    app.tab.selected.clear();
    app.xtb_show_result(&result);
    app.xtb_place_energy_profile(None);
    assert_eq!(app.tab.doc.graphics.len(), count);
    assert_eq!(app.tab.selected, [app.tab.doc.graphics.last().unwrap().id]);
    let scheme = app.tab.xtb.scheme.as_ref().unwrap();
    assert_eq!(
        scheme.work.steps,
        [run::StepStatus::Done, run::StepStatus::Done]
    );
    assert!(
        scheme
            .work
            .report
            .steps
            .iter()
            .all(|s| s.as_ref().unwrap().energy == Some(-12.5))
    );

    let atom = app.tab.doc.reactions[0].reactants[0].atoms[0];
    app.tab.doc.atom_mut(atom).unwrap().charge += 1;
    app.tab.revision += 1;
    assert!(!app.xtb_single_path_for(&result));
    assert!(app.xtb_path_profile(PathSource::Single).is_none());
}

#[tokio::test]
#[ignore = "Opt-in renderer check: needs a graphics adapter"]
async fn single_arrow_path_tab_places_its_own_profile_and_editable_steps() {
    use crate::app::xtb::ts::{
        card::tests::ViewHarness, tests::irc_profile::canceled_path_fixture,
    };
    let ui = ViewHarness::new().await;
    let (mut app, arrow, _) = canceled_path_fixture(finish_two_arrow_scheme);
    let result = app.xtb_ts_card_result(arrow).found().unwrap().clone();
    app.xtb_show_result(&result);
    app.tab.xtb.palette.view = xtb::results::View::Path;
    let path = app.xtb_inspector_palette().unwrap();
    let snapshot = ui.inspect(path);
    assert!(
        snapshot
            .texts
            .iter()
            .any(|row| row.contains("Reactant → Resting state"))
    );
    let place = ui
        .activate(app.xtb_inspector_palette().unwrap(), "xtb-scheme-place")
        .unwrap();
    let steps = ui
        .activate(
            app.xtb_inspector_palette().unwrap(),
            "xtb-scheme-place-discovered",
        )
        .unwrap();
    let _ = app.update(place);
    let profile = app
        .tab
        .doc
        .graphics
        .last()
        .unwrap()
        .energy_profile
        .as_ref()
        .unwrap();
    assert_eq!(profile.states[2].label, "Resting state");
    let count = app.tab.doc.atoms.len();
    let _ = app.update(steps);
    assert!(app.tab.doc.atoms.len() > count, "{}", app.status);
    assert_eq!(
        app.tab.xtb.scheme.as_ref().unwrap().work.report.steps.len(),
        2
    );
}

fn cycle_with_text_intermediate() -> (App, u64, u64) {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let structure = app.tab.doc.add_atom("C", Point::new(160., 60.));
    let caption = app.tab.doc.next_id();
    app.tab.doc.annotations.push(reshiki::document::Annotation {
        background: None,
        id: caption,
        text: "Resting state".into(),
        position: Point::new(-160., -60.),
        format: Default::default(),
        angle: 0.,
    });
    let (cycle, _) = reshiki::cycles::make(&mut app.tab.doc, &[structure, caption]).unwrap();
    app.tab.selected = vec![cycle];
    (app, cycle, structure)
}

const CYCLE_TEXT_NOTICE: &str = "Draw a structure for “Resting state” to calculate this cycle";

#[test]
fn calculate_cycle_names_the_text_intermediate_that_needs_a_structure() {
    let (mut app, cycle, structure) = cycle_with_text_intermediate();
    app.inspector_open = false;
    let command = app.main_context_menu_action("Calculate cycle…").unwrap();
    let _ = app.update(command);
    assert_eq!(app.status, CYCLE_TEXT_NOTICE);
    assert!(app.error);
    assert!(!app.scheme_sheet_visible());
    assert!(app.nmr_xtb_page_shown());
    assert_eq!(app.xtb_cycle_setup_error(), Some(CYCLE_TEXT_NOTICE));
    app.tab.selected = vec![structure];
    assert!(app.xtb_cycle_setup_error().is_none());
    app.tab.selected = vec![cycle];
    let before = app.tab.doc.clone();
    let caption = app.tab.doc.annotations.first_mut().unwrap();
    caption.text.push('!');
    app.changed(before);
    assert!(app.xtb_cycle_setup_error().is_none());
}

#[test]
fn continuing_a_cycle_warning_opens_its_setup_error_card() {
    use reshiki::graphics::{BracketSides, Graphic, GraphicKind};

    let (mut app, cycle, structure) = cycle_with_text_intermediate();
    let doc = &mut app.tab.doc;
    let atom = doc.atom_mut(structure).unwrap();
    atom.element = "N".into();
    let position = atom.position;
    let zinc = doc.add_atom("Zn", position.offset(22., 0.));
    doc.add_bond(structure, zinc, 5, "dashed");
    let part = doc
        .graphics
        .iter_mut()
        .find(|g| g.id == cycle)
        .unwrap()
        .cycle
        .as_mut()
        .unwrap()
        .intermediates
        .iter_mut()
        .find(|part| part.contains(&structure))
        .unwrap();
    part.push(zinc);
    let mut bracket = Graphic::dragged(
        doc.next_id(),
        GraphicKind::Brackets,
        position.offset(-12., -16.),
        position.offset(34., 16.),
        Default::default(),
        BracketSides::Both,
        false,
    );
    bracket.superscript = Some("‡".into());
    doc.graphics.push(bracket);

    app.inspector_open = false;
    let command = app.main_context_menu_action("Calculate cycle…").unwrap();
    let _ = app.update(command);
    assert!(app.ts_review_visible(), "{}", app.status);
    assert!(app.xtb_cycle_setup_error().is_none());
    let _ = app.update(Message::Xtb(xtb::Action::Ts(TsAction::ReviewSheet(
        review::Action::Accept,
    ))));
    assert!(!app.ts_review_visible());
    assert!(app.nmr_xtb_page_shown());
    assert_eq!(app.xtb_cycle_setup_error(), Some(CYCLE_TEXT_NOTICE));
}

#[tokio::test]
#[ignore = "Opt-in renderer check: needs a graphics adapter"]
async fn cycle_setup_notice_appears_in_the_calculate_card() {
    use crate::app::xtb::ts::card::tests::ViewHarness;
    let (mut app, _, _) = cycle_with_text_intermediate();
    let _ = app.update(Action::Open.into());
    let ui = ViewHarness::new().await.at_width(320.);
    let snapshot = ui.inspect(app.predict_inspector());
    assert!(snapshot.texts.iter().any(|text| text == CYCLE_TEXT_NOTICE));
    assert!(
        ui.activate(app.predict_inspector(), "xtb-scheme-setup")
            .is_some()
    );
}
