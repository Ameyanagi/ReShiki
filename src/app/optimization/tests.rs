use super::*;
use reshiki::document::Point;

const STAGNANT_SHORT_BATCHES: u32 = MAX_STAGNANT_ITERATIONS / BATCH_ITERATIONS;
const SHORT_BATCH_LIMIT: u32 = MAX_RELAXATION_ITERATIONS / BATCH_ITERATIONS;

fn drawing() -> (App, u64, u64, Document) {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let a = app.tab.doc.add_atom("C", Point::default());
    let b = app.tab.doc.add_atom("C", Point::new(42., 0.));
    app.tab.doc.add_bond(a, b, 1, "plain");
    app.tab.doc.add_atom("O", Point::new(180., 80.));
    app.tab.selected = vec![a];
    app.tab.saved = app.tab.doc.clone();
    let original = app.tab.doc.clone();
    (app, a, b, original)
}

fn result(session: &Session) -> Optimized {
    let conformer = session.effective_conformer().unwrap_or(Conformer {
        positions: vec![
            Point3::default(),
            Point3 {
                x: 1.5,
                y: 0.,
                z: 0.4,
            },
        ],
        original_atom_count: 2,
        hydrogen_parents: vec![],
    });
    Optimized {
        conformer,
        initial_energy: 2.,
        energy: 1.,
        gradient: None,
        converged: true,
        iterations: 20,
        force_field: session.field,
        diagnostics: vec![],
        approximations: vec![],
        ensemble: vec![],
    }
}

fn finish(app: &mut App) {
    let session = app.tab.optimization.as_ref().unwrap();
    let key = session.flight.as_ref().unwrap().key;
    let result = result(session);
    let _ = app.optimization_action(Action::WorkerDone(key, Ok(Arc::new(result))));
}

fn prepared_preview() -> (App, u64, u64, Document) {
    let (mut app, a, b, original) = drawing();
    let _ = app.optimization_action(Action::Begin);
    finish(&mut app);
    (app, a, b, original)
}

#[test]
fn initialization_context_survives_relaxation_without_an_error_or_source_edit() {
    for (diagnostic, label) in [
        ("initialization=existing-3d", "Existing 3D geometry"),
        ("initialization=cage-ETDG", "Cage starting geometry"),
        (
            "initialization=ETDG-fallback",
            "Alternative starting geometry",
        ),
        (
            "initialization=random-coordinates",
            "Random starting geometry",
        ),
        ("initialization=single-conformer", "Single conformer"),
    ] {
        let (mut app, _, _, original) = drawing();
        let _ = app.optimization_action(Action::Begin);
        let session = app.tab.optimization.as_ref().unwrap();
        let key = session.flight.as_ref().unwrap().key;
        let mut computed = result(session);
        // Only the final initialization is shown after a recovered retry.
        computed.diagnostics = vec![
            "initialization=single-conformer; earlier retry".into(),
            diagnostic.into(),
        ];
        let _ = app.optimization_action(Action::WorkerDone(key, Ok(Arc::new(computed))));
        let session = app.tab.optimization.as_ref().unwrap();
        assert_eq!(session.initialization, Some(label));
        assert!(session.notice.is_none());
        assert!(!app.error);
        assert_eq!(app.tab.doc, original);

        let _ = app.optimization_action(Action::Start);
        finish(&mut app);
        assert_eq!(
            app.tab.optimization.as_ref().unwrap().initialization,
            Some(label)
        );
        let _ = app.optimization_action(Action::Cancel);
        assert_eq!(app.tab.doc, original);
    }
}

/// A potassium ion bound to an ether oxygen, as in the crown-ether report:
/// the oxygen's third bond fails Strict valence checks.
fn potassium_ether() -> (App, Document) {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let c1 = app.tab.doc.add_atom("C", Point::default());
    let o = app.tab.doc.add_atom("O", Point::new(42., 0.));
    let c2 = app.tab.doc.add_atom("C", Point::new(84., 0.));
    let k = app.tab.doc.add_atom("K", Point::new(42., 42.));
    app.tab.doc.add_bond(c1, o, 1, "plain");
    app.tab.doc.add_bond(o, c2, 1, "plain");
    app.tab.doc.add_bond(o, k, 1, "plain");
    app.tab.saved = app.tab.doc.clone();
    let original = app.tab.doc.clone();
    (app, original)
}

#[test]
fn strict_failure_waits_for_relaxed_and_relaxed_results_are_labeled() {
    let (mut app, original) = potassium_ether();
    let _ = app.optimization_action(Action::Begin);
    let session = app.tab.optimization.as_ref().unwrap();
    assert!(session.blocked() && session.flight.is_none());
    assert_eq!(session.phase, Phase::Failed);
    assert!(app.status.contains("Strict checks failed"));
    assert!(!app.error);
    let _ = app.optimization_action(Action::Start);
    let _ = app.optimization_action(Action::Field(ForceField::Uff));
    assert!(app.tab.optimization.as_ref().unwrap().flight.is_none());

    let _ = app.optimization_action(Action::Mode(Mode::Relaxed));
    let session = app.tab.optimization.as_ref().unwrap();
    assert_eq!(session.mode, Mode::Relaxed);
    assert_eq!(session.field, ForceField::Uff);
    assert!(!session.prepared.mmff_available());
    assert!(
        session
            .prepared
            .skipped_checks()
            .iter()
            .any(|check| check == "Coordination bonds do not count toward ligand valence")
    );
    let key = session.flight.as_ref().unwrap().key;
    let mut computed = result(session);
    computed.conformer = Conformer {
        positions: (0..4)
            .map(|i| Point3 {
                x: f64::from(i),
                y: f64::from(i % 2),
                z: 0.3 * f64::from(i),
            })
            .collect(),
        original_atom_count: 4,
        hydrogen_parents: vec![],
    };
    computed.approximations = vec!["Started from the drawn coordinates".into()];
    let _ = app.optimization_action(Action::WorkerDone(key, Ok(Arc::new(computed))));
    let session = app.tab.optimization.as_ref().unwrap();
    assert_eq!(
        session.approximations,
        vec!["Started from the drawn coordinates".to_owned()]
    );
    assert!(app.status.starts_with("Relaxed 3D, not validated"));

    // Strict stays unavailable for this molecule; Relaxed reuses its preparation.
    let _ = app.optimization_action(Action::Mode(Mode::Strict));
    let session = app.tab.optimization.as_ref().unwrap();
    assert!(session.blocked() && session.conformer.is_none() && session.flight.is_none());
    let _ = app.optimization_action(Action::Cancel);
    assert_eq!(app.tab.doc, original);
}

#[test]
fn switching_modes_regenerates_and_keeps_mmff_for_organic_molecules() {
    let (mut app, _, _, original) = prepared_preview();
    let _ = app.optimization_action(Action::Mode(Mode::Relaxed));
    let session = app.tab.optimization.as_ref().unwrap();
    assert_eq!(session.prepared.mode(), Mode::Relaxed);
    assert_eq!(session.field, ForceField::Mmff94s);
    assert!(session.conformer.is_none() && session.pins.is_empty());
    assert_eq!(session.flight.as_ref().unwrap().work, Work::Generate);
    finish(&mut app);
    let _ = app.optimization_action(Action::Mode(Mode::Strict));
    let session = app.tab.optimization.as_ref().unwrap();
    assert_eq!(session.prepared.mode(), Mode::Strict);
    assert!(session.strict_error.is_none() && session.flight.is_some());
    finish(&mut app);
    // The partial selection is pinned again at the regenerated positions.
    assert_eq!(app.tab.optimization.as_ref().unwrap().pins.len(), 1);
    let _ = app.optimization_action(Action::Cancel);
    assert_eq!(app.tab.doc, original);
}

fn complete_live(app: &mut App, energy: f64, converged: bool) -> Task<Message> {
    complete_live_after(app, energy, converged, RELAXATION_BATCH_TARGET)
}

fn complete_live_after(
    app: &mut App,
    energy: f64,
    converged: bool,
    elapsed: Duration,
) -> Task<Message> {
    let session = app.tab.optimization.as_mut().unwrap();
    session.flight.as_mut().unwrap().started = iced::time::Instant::now() - elapsed;
    let session = app.tab.optimization.as_ref().unwrap();
    let flight = session.flight.as_ref().unwrap();
    assert_eq!(flight.work, Work::Relax);
    let key = flight.key;
    let mut computed = result(session);
    computed.initial_energy = energy + 1.;
    computed.energy = energy;
    computed.converged = converged;
    computed.iterations = flight.iterations;
    app.optimization_action(Action::WorkerDone(key, Ok(Arc::new(computed))))
}

#[test]
fn uninterrupted_relaxation_grows_continuous_calls_without_exceeding_the_iteration_budget() {
    let (mut app, _, _, original) = prepared_preview();
    let _ = app.optimization_action(Action::Start);
    let mut requested = Vec::new();
    while let Some(flight) = &app.tab.optimization.as_ref().unwrap().flight {
        requested.push(flight.iterations);
        let energy = 1000. - requested.len() as f64;
        let _ = complete_live_after(&mut app, energy, false, Duration::from_millis(20));
    }
    assert_eq!(requested[0], BATCH_ITERATIONS);
    assert!(
        requested
            .iter()
            .any(|&iterations| iterations > BATCH_ITERATIONS)
    );
    assert!(
        requested
            .iter()
            .all(|&iterations| iterations <= MAX_STAGNANT_ITERATIONS)
    );
    assert_eq!(requested.iter().sum::<u32>(), MAX_RELAXATION_ITERATIONS);
    assert!(requested.len() < SHORT_BATCH_LIMIT as usize / 2);
    let session = app.tab.optimization.as_ref().unwrap();
    assert_eq!(session.relaxation.paused, Some(RelaxationPause::Limit));
    assert!(!session.running);
    assert_eq!(app.tab.doc, original);
    assert!(!app.tab.history.can_undo());
}

#[test]
fn slow_continuation_and_changed_pins_restore_short_interactive_calls() {
    let (mut app, _, b, _) = prepared_preview();
    let _ = app.optimization_action(Action::Start);
    for energy in [10., 9., 8.] {
        let _ = complete_live_after(&mut app, energy, false, Duration::from_millis(20));
    }
    assert!(
        app.tab
            .optimization
            .as_ref()
            .unwrap()
            .flight
            .as_ref()
            .unwrap()
            .iterations
            > BATCH_ITERATIONS
    );
    let _ = complete_live_after(&mut app, 7., false, Duration::from_secs(2));
    assert_eq!(
        app.tab
            .optimization
            .as_ref()
            .unwrap()
            .flight
            .as_ref()
            .unwrap()
            .iterations,
        BATCH_ITERATIONS
    );
    let _ = complete_live_after(&mut app, 6., false, Duration::from_millis(20));
    app.tab.selected = vec![b];
    let _ = app.optimization_action(Action::PinSelected);
    // A result for the previous pins must not teach the new constraints a
    // large budget, even when that old request completed very quickly.
    let _ = complete_live_after(&mut app, 5., false, Duration::from_millis(20));
    let session = app.tab.optimization.as_ref().unwrap();
    assert_eq!(
        session.flight.as_ref().unwrap().iterations,
        BATCH_ITERATIONS
    );
    assert_eq!(session.relaxation.iterations, BATCH_ITERATIONS);
    assert!(session.relaxation.best_energy.is_none());
}

#[test]
fn selecting_current_field_preserves_adaptive_work_and_a_real_switch_restarts_it() {
    let (mut app, _, _, original) = prepared_preview();
    let _ = app.optimization_action(Action::Start);
    for energy in [10., 9.] {
        let _ = complete_live_after(&mut app, energy, false, Duration::from_millis(20));
    }
    let session = app.tab.optimization.as_ref().unwrap();
    let flight = session.flight.as_ref().unwrap();
    assert!(flight.iterations > BATCH_ITERATIONS);
    let (key, budget, iterations, started, energy) = (
        flight.key,
        session.relaxation.iterations,
        flight.iterations,
        flight.started,
        session.energy,
    );
    let late_result = Arc::new(result(session));
    let status = app.status.clone();
    for _ in 0..10 {
        assert_eq!(
            app.optimization_action(Action::Field(ForceField::Mmff94s))
                .units(),
            0
        );
        let session = app.tab.optimization.as_ref().unwrap();
        let flight = session.flight.as_ref().unwrap();
        assert_eq!(flight.key, key);
        assert_eq!(flight.started, started);
        assert_eq!(flight.iterations, iterations);
        assert_eq!(session.relaxation.iterations, budget);
        assert_eq!(session.energy, energy);
        assert_eq!(session.phase, Phase::Running);
        assert!(!session.pending);
        assert_eq!(app.status, status);
    }

    assert!(
        app.optimization_action(Action::Field(ForceField::Uff))
            .units()
            > 0
    );
    let session = app.tab.optimization.as_ref().unwrap();
    let switched = session.flight.as_ref().unwrap().key;
    assert_ne!(switched, key);
    assert_eq!(session.field, ForceField::Uff);
    assert_eq!(session.flight.as_ref().unwrap().field, ForceField::Uff);
    assert_eq!(
        session.flight.as_ref().unwrap().iterations,
        BATCH_ITERATIONS
    );
    assert_eq!(session.relaxation.iterations, BATCH_ITERATIONS);
    assert!(session.energy.is_none());
    // A late result from the old field cannot replace the real switch.
    let _ = app.optimization_action(Action::WorkerDone(key, Ok(late_result)));
    assert_eq!(
        app.tab
            .optimization
            .as_ref()
            .unwrap()
            .flight
            .as_ref()
            .unwrap()
            .key,
        switched
    );
    finish(&mut app);
    let session = app.tab.optimization.as_ref().unwrap();
    assert_eq!(session.field, ForceField::Uff);
    assert!(session.converged);
    assert_eq!(app.tab.doc, original);
    assert!(!app.tab.history.can_undo());
}

#[test]
fn selecting_current_field_preserves_generation_and_another_field_regenerates() {
    let (mut app, _, _, original) = drawing();
    let _ = app.optimization_action(Action::Begin);
    let session = app.tab.optimization.as_ref().unwrap();
    let key = session.flight.as_ref().unwrap().key;
    let status = app.status.clone();
    assert_eq!(
        app.optimization_action(Action::Field(ForceField::Mmff94s))
            .units(),
        0
    );
    let session = app.tab.optimization.as_ref().unwrap();
    assert_eq!(session.flight.as_ref().unwrap().key, key);
    assert_eq!(session.flight.as_ref().unwrap().work, Work::Generate);
    assert_eq!(session.phase, Phase::Preparing);
    assert_eq!(app.status, status);
    assert!(
        app.optimization_action(Action::Field(ForceField::Uff))
            .units()
            > 0
    );
    let session = app.tab.optimization.as_ref().unwrap();
    assert_ne!(session.flight.as_ref().unwrap().key, key);
    assert_eq!(session.flight.as_ref().unwrap().work, Work::Generate);
    assert_eq!(session.flight.as_ref().unwrap().field, ForceField::Uff);
    finish(&mut app);
    assert_eq!(
        app.tab.optimization.as_ref().unwrap().field,
        ForceField::Uff
    );
    assert_eq!(app.tab.doc, original);
}

#[test]
fn explicit_start_retries_failed_generation_and_relaxation_in_the_current_field() {
    for work in [Work::Generate, Work::Relax] {
        let (mut app, _, _, original) = drawing();
        let _ = app.optimization_action(Action::Begin);
        if work == Work::Relax {
            finish(&mut app);
            let _ = app.optimization_action(Action::Start);
        }
        let key = app
            .tab
            .optimization
            .as_ref()
            .unwrap()
            .flight
            .as_ref()
            .unwrap()
            .key;
        let _ = app.optimization_action(Action::WorkerDone(
            key,
            Err("Retry this calculation".into()),
        ));
        assert_eq!(
            app.optimization_action(Action::Field(ForceField::Mmff94s))
                .units(),
            0
        );
        let session = app.tab.optimization.as_ref().unwrap();
        assert_eq!(session.phase, Phase::Failed);
        assert!(session.flight.is_none());
        assert_eq!(session.notice.as_deref(), Some("Retry this calculation"));
        assert!(app.error);
        assert!(app.optimization_action(Action::Start).units() > 0);
        let session = app.tab.optimization.as_ref().unwrap();
        let flight = session.flight.as_ref().unwrap();
        assert_ne!(flight.key, key);
        assert_eq!(flight.work, work);
        assert_eq!(flight.field, ForceField::Mmff94s);
        finish(&mut app);
        let session = app.tab.optimization.as_ref().unwrap();
        assert!(session.notice.is_none());
        assert!(session.converged);
        assert!(!app.error);
        assert_eq!(app.tab.doc, original);
    }
}

#[test]
fn held_drag_targets_keep_short_calls_and_release_allows_continuation() {
    let (mut app, _, b, _) = prepared_preview();
    let id = app.tab.optimization.as_ref().unwrap().id;
    let _ = app.optimization_edit(Edit::RelaxDragStart {
        session: id,
        atom: b,
    });
    let _ = app.optimization_action(Action::Start);
    for energy in [10., 9., 8., 7.] {
        let _ = complete_live_after(&mut app, energy, false, Duration::from_millis(20));
        assert_eq!(
            app.tab
                .optimization
                .as_ref()
                .unwrap()
                .flight
                .as_ref()
                .unwrap()
                .iterations,
            BATCH_ITERATIONS
        );
    }
    let _ = app.optimization_edit(Edit::RelaxDragEnd {
        session: id,
        atom: b,
        target: None,
    });
    let _ = complete_live_after(&mut app, 6., false, Duration::from_millis(20));
    let session = app.tab.optimization.as_ref().unwrap();
    assert!(session.drag.is_none());
    assert_eq!(
        session.flight.as_ref().unwrap().iterations,
        BATCH_ITERATIONS
    );
    let _ = complete_live_after(&mut app, 5., false, Duration::from_millis(20));
    assert!(
        app.tab
            .optimization
            .as_ref()
            .unwrap()
            .flight
            .as_ref()
            .unwrap()
            .iterations
            > BATCH_ITERATIONS
    );
}

#[test]
fn adaptive_stall_detection_retains_the_original_no_progress_iteration_budget() {
    let (mut app, _, _, _) = prepared_preview();
    let _ = app.optimization_action(Action::Start);
    let _ = complete_live_after(&mut app, 1., false, Duration::from_millis(20));
    while app.tab.optimization.as_ref().unwrap().flight.is_some() {
        let _ = complete_live_after(&mut app, 1., false, Duration::from_millis(20));
    }
    let session = app.tab.optimization.as_ref().unwrap();
    assert_eq!(session.relaxation.paused, Some(RelaxationPause::Stalled));
    assert!(session.relaxation.stagnant_iterations >= MAX_STAGNANT_ITERATIONS);
    assert!(session.relaxation.iterations < MAX_RELAXATION_ITERATIONS);
    assert!(!session.converged);
}

fn stall_live(app: &mut App) {
    for _ in 0..=STAGNANT_SHORT_BATCHES {
        let _ = complete_live(app, 1., false);
    }
    let session = app.tab.optimization.as_ref().unwrap();
    assert_eq!(session.relaxation.paused, Some(RelaxationPause::Stalled));
    assert!(session.flight.is_none());
}

fn preview_controls(running: bool) -> [(&'static str, Action); 19] {
    [
        ("optimization.mode.strict", Action::Mode(Mode::Strict)),
        ("optimization.mode.relaxed", Action::Mode(Mode::Relaxed)),
        (
            "optimization.field.mmff94",
            Action::Field(ForceField::Mmff94),
        ),
        (
            "optimization.field.mmff94s",
            Action::Field(ForceField::Mmff94s),
        ),
        ("optimization.field.uff", Action::Field(ForceField::Uff)),
        (
            "optimization.run",
            if running { Action::Stop } else { Action::Start },
        ),
        ("optimization.pin-selected", Action::PinSelected),
        ("optimization.unpin-selected", Action::UnpinSelected),
        ("optimization.clear-pins", Action::ClearPins),
        ("optimization.rotate-left", Action::Rotate(0., -15.)),
        ("optimization.rotate-right", Action::Rotate(0., 15.)),
        ("optimization.tilt-up", Action::Rotate(15., 0.)),
        ("optimization.tilt-down", Action::Rotate(-15., 0.)),
        ("optimization.roll", Action::Roll(15.)),
        ("optimization.show-original", Action::ShowOriginal(true)),
        (
            "optimization.automatic-depth",
            Action::DepthEnhancement(false),
        ),
        ("optimization.clear-depth", Action::ClearDepthAppearance),
        ("optimization.cancel", Action::Cancel),
        ("optimization.apply", Action::Apply),
    ]
}

#[test]
fn preview_and_cancellation_leave_document_revision_history_and_redo_untouched() {
    let (mut app, _, _, original) = drawing();
    let mut later = original.clone();
    later.add_atom("F", Point::new(240., 100.));
    app.tab.history.commit(original.clone(), &later);
    app.tab.doc = later;
    assert!(app.tab.history.undo(&mut app.tab.doc));
    let revision = app.tab.revision;
    let _ = app.optimization_action(Action::Begin);
    finish(&mut app);
    assert_eq!(app.tab.doc, original);
    assert_eq!(app.tab.revision, revision);
    assert!(app.tab.history.can_redo());
    let _ = app.optimization_action(Action::Rotate(25., 40.));
    let _ = app.optimization_action(Action::Cancel);
    assert_eq!(app.tab.doc, original);
    assert_eq!(app.tab.revision, revision);
    assert!(app.tab.history.can_redo());
    assert!(!app.tab.history.can_undo());
}

#[test]
fn apply_validates_then_commits_once_with_exact_undo_and_redo() {
    let (mut app, _, _, original) = prepared_preview();
    let unrelated = original.atoms.last().unwrap().clone();
    let _ = app.optimization_action(Action::Rotate(20., 35.));
    let _ = app.optimization_action(Action::Apply);
    assert_eq!(app.tab.doc, original, "Application waits for validation");
    finish(&mut app);
    assert!(app.tab.optimization.is_none());
    let applied = app.tab.doc.clone();
    assert_ne!(applied, original);
    assert_eq!(applied.atom(unrelated.id), Some(&unrelated));
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, original);
    assert!(!app.tab.history.can_undo());
    let _ = app.update(Message::Redo);
    assert_eq!(app.tab.doc, applied);
}

#[test]
fn applying_after_live_drag_stop_and_depth_freeze_retains_pins_and_is_one_edit() {
    let (mut app, pinned, dragged, original) = prepared_preview();
    let _ = app.optimization_action(Action::Rotate(25., -35.));
    let _ = app.optimization_action(Action::PinSelected);
    let session = app.tab.optimization.as_ref().unwrap();
    let pin = session.pins[&pinned];
    let id = session.id;
    let target = session
        .preview
        .atom(dragged)
        .unwrap()
        .position
        .offset(2., 1.);
    let _ = app.optimization_action(Action::Start);
    let _ = app.optimization_edit(Edit::RelaxDragStart {
        session: id,
        atom: dragged,
    });
    let _ = app.optimization_edit(Edit::RelaxDragTarget {
        session: id,
        atom: dragged,
        target,
    });
    let _ = app.optimization_edit(Edit::RelaxDragEnd {
        session: id,
        atom: dragged,
        target: Some(target),
    });
    let _ = app.optimization_action(Action::Stop);
    let _ = app.optimization_action(Action::DepthEnhancement(false));
    let session = app.tab.optimization.as_ref().unwrap();
    assert_eq!(session.pins.get(&pinned), Some(&pin));
    assert!(session.flight.is_none());
    let coordinates = session.effective_conformer().unwrap().positions;
    let frozen = session.preview.depth_appearance.clone();
    assert!(!frozen.is_empty());
    assert!(frozen.iter().all(|scope| !scope.automatic));
    let projected_pin = session.frame.as_ref().unwrap().project(pin);
    let _ = app.optimization_action(Action::Apply);
    let session = app.tab.optimization.as_ref().unwrap();
    assert_eq!(session.phase, Phase::Applying);
    assert_eq!(
        session.effective_conformer().unwrap().positions,
        coordinates
    );
    assert_eq!(session.pins.get(&pinned), Some(&pin));
    let flight = session.flight.as_ref().unwrap();
    assert_eq!(flight.work, Work::Apply);
    assert_eq!(flight.pins.len(), 1);
    assert_eq!(flight.pins[0].atom, session.prepared.index(pinned).unwrap());
    assert_eq!(flight.pins[0].position, pin);
    assert_eq!(app.tab.doc, original, "Apply waits for its energy check");
    assert!(!app.tab.history.can_undo());
    finish(&mut app);
    assert!(app.tab.optimization.is_none());
    assert!(!app.error);
    let applied = app.tab.doc.clone();
    assert_eq!(applied.depth_appearance, frozen);
    assert_eq!(applied.atom(pinned).unwrap().position, projected_pin.0);
    assert_eq!(applied.atom(pinned).unwrap().depth, projected_pin.1);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, original);
    assert!(!app.tab.history.can_undo());
    let _ = app.update(Message::Redo);
    assert_eq!(app.tab.doc, applied);
}

#[test]
fn stale_completions_never_clear_a_new_sessions_inflight_task_or_status() {
    let (mut app, _, _, _) = drawing();
    let _ = app.optimization_action(Action::Begin);
    let old = app
        .tab
        .optimization
        .as_ref()
        .unwrap()
        .flight
        .as_ref()
        .unwrap()
        .key;
    let _ = app.optimization_action(Action::Cancel);
    let _ = app.optimization_action(Action::Begin);
    let new = app
        .tab
        .optimization
        .as_ref()
        .unwrap()
        .flight
        .as_ref()
        .unwrap()
        .key;
    let status = app.status.clone();
    let _ = app.optimization_action(Action::WorkerDone(old, Err("Old failed request".into())));
    assert_eq!(app.status, status);
    assert!(!app.error);
    assert_eq!(
        app.tab
            .optimization
            .as_ref()
            .unwrap()
            .flight
            .as_ref()
            .unwrap()
            .key,
        new
    );
    let mut bad = new;
    bad.constraints = bad.constraints.wrapping_add(1);
    let _ = app.optimization_action(Action::WorkerDone(bad, Err("Old constraints".into())));
    assert_eq!(app.status, status);
    assert!(app.tab.optimization.as_ref().unwrap().flight.is_some());
    app.pause_optimization();
    let _ = app.optimization_action(Action::WorkerDone(new, Err("Cancelled request".into())));
    assert!(app.tab.optimization.as_ref().unwrap().flight.is_none());
    assert!(!app.error);
}

#[test]
fn view_rotation_preserves_physical_pins_coordinates_and_energy_and_depth_can_freeze() {
    let (mut app, a, _, _) = prepared_preview();
    let session = app.tab.optimization.as_ref().unwrap();
    let pins = session.pins.clone();
    let coordinates = session.conformer.as_ref().unwrap().positions.clone();
    let energy = session.energy;
    assert!(pins.contains_key(&a));
    let _ = app.optimization_action(Action::Rotate(40., -30.));
    let session = app.tab.optimization.as_ref().unwrap();
    assert_eq!(session.pins, pins);
    assert_eq!(session.conformer.as_ref().unwrap().positions, coordinates);
    assert_eq!(session.energy, energy);
    let _ = app.optimization_action(Action::DepthEnhancement(false));
    let weights = app
        .tab
        .optimization
        .as_ref()
        .unwrap()
        .preview
        .depth_appearance
        .clone();
    assert!(weights.iter().all(|scope| !scope.automatic));
    let _ = app.optimization_action(Action::Rotate(35., 15.));
    assert_eq!(
        app.tab
            .optimization
            .as_ref()
            .unwrap()
            .preview
            .depth_appearance,
        weights
    );
    let _ = app.optimization_action(Action::ClearDepthAppearance);
    assert!(
        app.tab
            .optimization
            .as_ref()
            .unwrap()
            .preview
            .depth_appearance
            .is_empty()
    );
}

#[test]
fn exact_pin_violation_is_rejected_without_replacing_the_preview() {
    for action in [Action::Start, Action::Apply] {
        let (mut app, a, _, original) = prepared_preview();
        let preview = app.tab.optimization.as_ref().unwrap().preview.clone();
        let _ = app.optimization_action(action);
        let session = app.tab.optimization.as_ref().unwrap();
        let key = session.flight.as_ref().unwrap().key;
        let mut invalid = result(session);
        invalid.conformer.positions[session.prepared.index(a).unwrap()].x += 0.01;
        let _ = app.optimization_action(Action::WorkerDone(key, Ok(Arc::new(invalid))));
        assert_eq!(app.tab.doc, original);
        assert_eq!(app.tab.optimization.as_ref().unwrap().preview, preview);
        assert_eq!(app.tab.optimization.as_ref().unwrap().phase, Phase::Failed);
        assert!(!app.tab.history.can_undo());
        assert!(app.error);
    }
}

#[test]
fn pointer_targets_are_coalesced_behind_one_flight_and_use_inverse_view_projection() {
    let (mut app, a, _, _) = prepared_preview();
    let _ = app.optimization_action(Action::ClearPins);
    let _ = app.optimization_action(Action::Rotate(25., 40.));
    let id = app.tab.optimization.as_ref().unwrap().id;
    let _ = app.optimization_edit(Edit::RelaxDragStart {
        session: id,
        atom: a,
    });
    let _ = app.optimization_edit(Edit::RelaxDragTarget {
        session: id,
        atom: a,
        target: Point::new(10., 20.),
    });
    let _ = app.optimization_action(Action::Start);
    let first = app
        .tab
        .optimization
        .as_ref()
        .unwrap()
        .flight
        .as_ref()
        .unwrap()
        .key;
    for i in 0..100 {
        let _ = app.optimization_edit(Edit::RelaxDragTarget {
            session: id,
            atom: a,
            target: Point::new(i as f32, 35.),
        });
    }
    let session = app.tab.optimization.as_ref().unwrap();
    assert_eq!(session.flight.as_ref().unwrap().key, first);
    assert_eq!(session.sequence, first.sequence);
    assert_eq!(session.constraints, first.constraints);
    assert_eq!(session.constraints().len(), 1);
    let drag = session.drag.unwrap();
    let (point, depth) = session.frame.as_ref().unwrap().project(drag.target);
    assert!(point.distance(Point::new(99., 35.)) < 0.001);
    assert!((depth - drag.depth).abs() < 0.001);
}

#[test]
fn cancelling_a_drag_restores_its_geometry_and_discards_a_late_fixed_target() {
    let (mut app, a, _, original_document) = prepared_preview();
    let _ = app.optimization_action(Action::ClearPins);
    let session = app.tab.optimization.as_ref().unwrap();
    let before = session.conformer.as_ref().unwrap().positions.clone();
    let energy = session.energy;
    let id = session.id;
    let _ = app.optimization_edit(Edit::RelaxDragStart {
        session: id,
        atom: a,
    });
    let _ = app.optimization_edit(Edit::RelaxDragTarget {
        session: id,
        atom: a,
        target: Point::new(20., 35.),
    });
    let _ = app.optimization_action(Action::Start);
    let key = app
        .tab
        .optimization
        .as_ref()
        .unwrap()
        .flight
        .as_ref()
        .unwrap()
        .key;
    let _ = app.optimization_edit(Edit::RelaxDragCancel { session: id });
    let session = app.tab.optimization.as_ref().unwrap();
    assert_eq!(session.conformer.as_ref().unwrap().positions, before);
    assert_eq!(session.energy, energy);
    assert!(session.drag.is_none());
    assert!(session.flight.is_none());
    let _ = app.optimization_action(Action::WorkerDone(key, Err("Cancelled drag".into())));
    assert_eq!(app.tab.doc, original_document);
    assert!(!app.error);
}

#[test]
fn whole_molecule_generation_starts_unpinned_and_partial_selection_is_fixed() {
    let (mut whole, a, b, _) = drawing();
    whole.tab.selected = vec![a, b];
    let _ = whole.optimization_action(Action::Begin);
    finish(&mut whole);
    assert!(whole.tab.optimization.as_ref().unwrap().pins.is_empty());
    let (partial, a, _, _) = prepared_preview();
    let session = partial.tab.optimization.as_ref().unwrap();
    assert_eq!(session.pin_ids, vec![a]);
    let index = session.prepared.index(a).unwrap();
    assert_eq!(
        session.pins.get(&a),
        session.conformer.as_ref().unwrap().positions.get(index)
    );
}

#[test]
fn topology_edits_are_blocked_before_they_can_modify_the_committed_drawing() {
    let (mut app, a, _, original) = prepared_preview();
    app.tab.selected = vec![a];
    let _ = app.update(Message::Charge(1));
    assert_eq!(app.tab.doc, original);
    assert!(app.tab.optimization.is_some());
    assert!(!app.tab.history.can_undo());
}

#[test]
fn switching_and_closing_tabs_pause_or_discard_their_tagged_results() {
    let (mut app, _, _, original) = prepared_preview();
    let id = app.tab.id;
    let _ = app.optimization_action(Action::Start);
    let session = app.tab.optimization.as_ref().unwrap();
    let key = session.flight.as_ref().unwrap().key;
    let computed = Arc::new(result(session));
    app.add_tab();
    let front = app.tab.doc.clone();
    let _ = app.update(Message::Tab(
        id,
        Box::new(Message::Optimization(Action::WorkerDone(
            key,
            Ok(computed.clone()),
        ))),
    ));
    assert_eq!(app.tab.doc, front);
    let parked = app.tabs.background.iter().find(|tab| tab.id == id).unwrap();
    assert_eq!(parked.doc, original);
    assert!(parked.optimization.as_ref().unwrap().flight.is_none());
    let _ = app.update(Message::Tabs(super::super::tabs::Action::Select(id)));
    assert!(app.tab.optimization.is_some());
    let _ = app.close_active_tab();
    assert!(app.tab_index(id).is_none());
    let front = app.tab.doc.clone();
    let _ = app.update(Message::Tab(
        id,
        Box::new(Message::Optimization(Action::WorkerDone(key, Ok(computed)))),
    ));
    assert_eq!(app.tab.doc, front);
    assert!(app.strip().all(|tab| tab.optimization.is_none()));
}

#[test]
fn improving_nonconverged_batches_stop_at_the_budget_and_apply_is_one_undoable_edit() {
    let (mut app, _, _, original) = prepared_preview();
    let _ = app.optimization_action(Action::ClearPins);
    let _ = app.optimization_action(Action::Start);
    let running_context = app
        .tab
        .optimization
        .as_ref()
        .unwrap()
        .accessibility_context();
    for batch in 1..=SHORT_BATCH_LIMIT {
        let task = complete_live(&mut app, 1000. - f64::from(batch), false);
        let session = app.tab.optimization.as_ref().unwrap();
        assert_eq!(app.tab.doc, original);
        assert!(!app.tab.history.can_undo());
        if batch < SHORT_BATCH_LIMIT {
            assert!(task.units() > 0);
            assert!(session.running);
            assert!(session.flight.is_some());
        } else {
            assert_eq!(task.units(), 0);
            assert!(!session.running);
            assert!(session.flight.is_none());
            assert_eq!(session.phase, Phase::Paused);
            assert_eq!(session.relaxation.paused, Some(RelaxationPause::Limit));
            assert_ne!(running_context, session.accessibility_context());
        }
    }
    assert!(app.status.contains("paused before convergence"));
    assert!(!app.error);
    let session = app.tab.optimization.as_mut().unwrap();
    assert_eq!(session.next().units(), 0);
    let preview = session.preview.clone();
    let _ = app.optimization_action(Action::Apply);
    assert_eq!(
        app.tab.optimization.as_ref().unwrap().phase,
        Phase::Applying
    );
    assert_eq!(app.tab.doc, original);
    finish(&mut app);
    assert!(app.tab.optimization.is_none());
    assert_eq!(app.tab.doc, preview);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, original);
    assert!(!app.tab.history.can_undo());
    let _ = app.update(Message::Redo);
    assert_eq!(app.tab.doc, preview);
}

#[test]
fn stalled_nonconverged_batches_pause_after_multiple_batches_and_cancel_keeps_the_drawing() {
    let (mut app, _, _, original) = prepared_preview();
    let _ = app.optimization_action(Action::Start);
    assert!(complete_live(&mut app, 1., false).units() > 0);
    for _ in 1..STAGNANT_SHORT_BATCHES {
        assert!(complete_live(&mut app, 1., false).units() > 0);
    }
    assert_eq!(complete_live(&mut app, 1., false).units(), 0);
    let session = app.tab.optimization.as_ref().unwrap();
    assert_eq!(session.phase, Phase::Paused);
    assert_eq!(session.relaxation.paused, Some(RelaxationPause::Stalled));
    assert_eq!(
        session.relaxation.iterations,
        MAX_STAGNANT_ITERATIONS + BATCH_ITERATIONS
    );
    assert!(app.status.contains("no further energy improvement"));
    assert!(session.notice.is_none());
    assert!(!app.error);
    assert_eq!(app.tab.doc, original);
    let _ = app.optimization_action(Action::Cancel);
    assert!(app.tab.optimization.is_none());
    assert_eq!(app.tab.doc, original);
    assert!(!app.tab.history.can_undo());
}

#[test]
fn small_cumulative_energy_improvements_keep_live_relaxation_active() {
    let (mut app, _, _, original) = prepared_preview();
    let _ = app.optimization_action(Action::Start);
    let _ = complete_live(&mut app, 1., false);
    for batch in 1..=2 * STAGNANT_SHORT_BATCHES {
        // Each step is below the progress threshold, but two successive
        // steps make meaningful progress against the retained baseline.
        assert!(complete_live(&mut app, 1. - f64::from(batch) * 6e-7, false).units() > 0);
    }
    let session = app.tab.optimization.as_ref().unwrap();
    assert!(session.running);
    assert!(session.relaxation.paused.is_none());
    assert!(session.flight.is_some());
    let _ = app.optimization_action(Action::Stop);
    assert_eq!(app.tab.doc, original);
}

#[test]
fn real_pin_and_field_changes_resume_a_paused_budget_while_noop_edits_and_rotation_do_not() {
    for action in [
        Action::PinSelected,
        Action::UnpinSelected,
        Action::ClearPins,
        Action::Field(ForceField::Uff),
    ] {
        let (mut app, _, b, original) = prepared_preview();
        let _ = app.optimization_action(Action::Start);
        stall_live(&mut app);
        assert_eq!(app.optimization_action(Action::Rotate(15., 25.)).units(), 0);
        assert_eq!(
            app.optimization_action(Action::Field(ForceField::Mmff94s))
                .units(),
            0
        );
        assert_eq!(app.optimization_action(Action::PinSelected).units(), 0);
        let session = app.tab.optimization.as_ref().unwrap();
        assert!(!session.running);
        assert_eq!(
            session.relaxation.iterations,
            MAX_STAGNANT_ITERATIONS + BATCH_ITERATIONS
        );
        if matches!(action, Action::PinSelected) {
            app.tab.selected = vec![b];
        }
        assert!(app.optimization_action(action).units() > 0);
        let session = app.tab.optimization.as_ref().unwrap();
        assert!(session.running);
        assert_eq!(session.phase, Phase::Running);
        assert_eq!(session.relaxation.iterations, BATCH_ITERATIONS);
        assert_eq!(session.relaxation.stagnant_iterations, 0);
        assert!(session.relaxation.best_energy.is_none());
        assert!(session.relaxation.paused.is_none());
        assert!(session.flight.is_some());
        assert_eq!(app.tab.doc, original);
    }
}

#[test]
fn changed_drag_targets_resume_and_an_older_flight_does_not_consume_the_new_budget() {
    let (mut app, a, _, original) = prepared_preview();
    let _ = app.optimization_action(Action::ClearPins);
    let _ = app.optimization_action(Action::Start);
    stall_live(&mut app);
    let id = app.tab.optimization.as_ref().unwrap().id;
    let _ = app.optimization_edit(Edit::RelaxDragStart {
        session: id,
        atom: a,
    });
    let session = app.tab.optimization.as_ref().unwrap();
    let key = session.flight.as_ref().unwrap().key;
    let mut older = result(session);
    older.converged = false;
    let _ = app.optimization_edit(Edit::RelaxDragTarget {
        session: id,
        atom: a,
        target: Point::new(10., 15.),
    });
    let session = app.tab.optimization.as_ref().unwrap();
    assert_eq!(session.relaxation.iterations, 0);
    assert_eq!(session.flight.as_ref().unwrap().key, key);
    let task = app.optimization_action(Action::WorkerDone(key, Ok(Arc::new(older))));
    assert!(task.units() > 0);
    let session = app.tab.optimization.as_ref().unwrap();
    assert_eq!(session.relaxation.iterations, BATCH_ITERATIONS);
    assert_eq!(session.relaxation.stagnant_iterations, 0);
    assert!(session.relaxation.best_energy.is_none());
    stall_live(&mut app);
    let task = app
        .optimization_edit(Edit::RelaxDragTarget {
            session: id,
            atom: a,
            target: Point::new(20., 15.),
        })
        .unwrap();
    assert!(task.units() > 0);
    assert_eq!(
        app.tab.optimization.as_ref().unwrap().relaxation.iterations,
        BATCH_ITERATIONS
    );
    let _ = app.optimization_action(Action::Stop);
    let _ = app.optimization_edit(Edit::RelaxDragStart {
        session: id,
        atom: a,
    });
    let task = app
        .optimization_edit(Edit::RelaxDragTarget {
            session: id,
            atom: a,
            target: Point::new(25., 15.),
        })
        .unwrap();
    assert_eq!(task.units(), 0);
    let session = app.tab.optimization.as_ref().unwrap();
    assert!(!session.running);
    assert!(session.flight.is_none());
    assert_eq!(app.tab.doc, original);
}

#[test]
fn stop_retains_visual_drag_targets_without_dispatch_and_start_uses_the_latest_target() {
    let (mut app, a, _, original) = prepared_preview();
    let _ = app.optimization_action(Action::ClearPins);
    let _ = app.optimization_action(Action::Start);
    assert!(app.tab.optimization.as_ref().unwrap().flight.is_some());
    let _ = app.optimization_action(Action::Stop);
    let id = app.tab.optimization.as_ref().unwrap().id;
    let before = app.tab.optimization.as_ref().unwrap().preview.clone();
    let _ = app.optimization_edit(Edit::RelaxDragStart {
        session: id,
        atom: a,
    });
    for x in [5., 15., 25.] {
        let task = app
            .optimization_edit(Edit::RelaxDragTarget {
                session: id,
                atom: a,
                target: Point::new(x, 15.),
            })
            .unwrap();
        assert_eq!(task.units(), 0);
    }
    let task = app
        .optimization_edit(Edit::RelaxDragEnd {
            session: id,
            atom: a,
            target: Some(Point::new(25., 15.)),
        })
        .unwrap();
    assert_eq!(task.units(), 0);
    let session = app.tab.optimization.as_ref().unwrap();
    assert!(!session.running);
    assert!(session.flight.is_none());
    assert!(session.pending);
    assert_ne!(session.preview, before);
    assert_eq!(app.tab.doc, original);
    let target = session.drag.unwrap().target;
    let task = app.optimization_action(Action::Start);
    assert!(task.units() > 0);
    let session = app.tab.optimization.as_ref().unwrap();
    let flight = session.flight.as_ref().unwrap();
    assert_eq!(flight.drag, Some((a, target)));
    assert_eq!(flight.pins.len(), 1);
    assert_eq!(flight.pins[0].position, target);
}

#[test]
fn a_converged_running_session_idles_without_polling_and_relaxes_the_next_drag() {
    let (mut app, a, _, _) = prepared_preview();
    let _ = app.optimization_action(Action::ClearPins);
    let _ = app.optimization_action(Action::Start);
    finish(&mut app);
    let session = app.tab.optimization.as_mut().unwrap();
    assert!(session.running);
    assert!(session.flight.is_none());
    assert_eq!(session.next().units(), 0);
    let id = session.id;
    let _ = app.optimization_edit(Edit::RelaxDragStart {
        session: id,
        atom: a,
    });
    let task = app
        .optimization_edit(Edit::RelaxDragTarget {
            session: id,
            atom: a,
            target: Point::new(10., 15.),
        })
        .unwrap();
    assert!(task.units() > 0);
    let session = app.tab.optimization.as_ref().unwrap();
    assert!(session.flight.is_some());
    assert_eq!(session.relaxation.iterations, BATCH_ITERATIONS);
    assert_eq!(session.relaxation.stagnant_iterations, 0);
}

#[test]
fn switching_between_tilt_and_select_preserves_the_preview_and_session() {
    let (mut app, _, _, original) = prepared_preview();
    let id = app.tab.optimization.as_ref().unwrap().id;
    let _ = app.update(Message::Tool(Tool::Tilt));
    assert_eq!(app.tool, Tool::Tilt);
    let _ = app.update(Message::Canvas(Edit::RelaxRotate {
        session: id,
        x: 25.,
        y: 35.,
    }));
    let rotated = app.tab.optimization.as_ref().unwrap().preview.clone();
    let _ = app.update(Message::Tool(Tool::Select));
    assert_eq!(app.tool, Tool::Select);
    let session = app.tab.optimization.as_ref().unwrap();
    assert_eq!(session.id, id);
    assert_eq!(session.preview, rotated);
    assert_eq!(app.tab.doc, original);
    assert!(!app.tab.history.can_undo());
    let _ = app.update(Message::Escape);
    assert!(app.tab.optimization.is_none());
    assert_eq!(app.tab.doc, original);
}

#[test]
fn accessibility_context_changes_for_controls_but_not_projection_or_energy_frames() {
    let (mut app, _, _, _) = prepared_preview();
    let before = app
        .tab
        .optimization
        .as_ref()
        .unwrap()
        .accessibility_context();
    let _ = app.optimization_action(Action::Rotate(25., 35.));
    let session = app.tab.optimization.as_mut().unwrap();
    session.energy = Some(99.);
    session.iterations += 20;
    assert_eq!(before, session.accessibility_context());
    for action in [
        Action::ShowOriginal(true),
        Action::DepthEnhancement(false),
        Action::Field(ForceField::Uff),
        Action::ClearPins,
        Action::Start,
        Action::Stop,
    ] {
        let before = app
            .tab
            .optimization
            .as_ref()
            .unwrap()
            .accessibility_context();
        let _ = app.optimization_action(action);
        assert_ne!(
            before,
            app.tab
                .optimization
                .as_ref()
                .unwrap()
                .accessibility_context()
        );
    }
    let before = app
        .tab
        .optimization
        .as_ref()
        .unwrap()
        .accessibility_context();
    let _ = app.optimization_action(Action::Cancel);
    let _ = app.optimization_action(Action::Begin);
    assert_ne!(
        before,
        app.tab
            .optimization
            .as_ref()
            .unwrap()
            .accessibility_context()
    );
}

struct PreviewUi {
    renderer: iced::Renderer,
    cache: iced_runtime::user_interface::Cache,
    size: iced::Size,
}

impl PreviewUi {
    async fn new(size: iced::Size) -> Self {
        use iced::advanced::renderer::Headless;
        Self {
            renderer: <iced::Renderer as Headless>::new(
                iced::Font::with_name(reshiki::style::ui_font_family()),
                iced::Pixels(16.),
                None,
            )
            .await
            .unwrap(),
            cache: iced_runtime::user_interface::Cache::new(),
            size,
        }
    }

    fn operate<T: 'static>(
        &mut self,
        app: &App,
        operation: &mut dyn iced::advanced::widget::Operation<T>,
    ) {
        let mut ui = iced_runtime::UserInterface::build(
            app.view(),
            self.size,
            std::mem::take(&mut self.cache),
            &mut self.renderer,
        );
        ui.operate(
            &self.renderer,
            &mut iced::advanced::widget::operation::black_box(operation),
        );
        self.cache = ui.into_cache();
    }

    fn snapshot(&mut self, app: &App) -> reshiki::accessibility::Snapshot {
        let mut collect =
            reshiki::accessibility::Collect::new(iced::Rectangle::with_size(self.size));
        self.operate(app, &mut collect);
        let snapshot = collect.snapshot().clone();
        assert!(snapshot.duplicate_ids.is_empty());
        snapshot
    }

    fn focus(&mut self, app: &App, id: &str) {
        use iced::advanced::widget::{Operation, operation};
        let mut operation: Box<dyn Operation> =
            Box::new(reshiki::accessibility::FocusControl::new(id));
        loop {
            self.operate(app, operation.as_mut());
            match operation.finish() {
                operation::Outcome::Chain(next) => operation = next,
                _ => break,
            }
        }
    }

    fn event(
        &mut self,
        app: &App,
        event: iced::Event,
        cursor: iced::mouse::Cursor,
    ) -> (iced::event::Status, Vec<Message>) {
        let mut ui = iced_runtime::UserInterface::build(
            app.view(),
            self.size,
            std::mem::take(&mut self.cache),
            &mut self.renderer,
        );
        let mut messages = Vec::new();
        let (_, statuses) = ui.update(
            &[event],
            cursor,
            &mut self.renderer,
            &mut iced::advanced::clipboard::Null,
            &mut messages,
        );
        self.cache = ui.into_cache();
        (statuses[0], messages)
    }

    fn settle(&mut self, app: &mut App) {
        for _ in 0..3 {
            let (_, messages) = self.event(
                app,
                iced::Event::Window(iced::window::Event::RedrawRequested(
                    std::time::Instant::now(),
                )),
                iced::mouse::Cursor::Unavailable,
            );
            if messages.is_empty() {
                break;
            }
            for message in messages {
                let _ = app.update(message);
            }
        }
    }

    fn canvas_bounds(&self, app: &App) -> iced::Rectangle {
        use iced::advanced::{Layout, layout, widget::Tree};
        fn canvas(layout: Layout<'_>, size: iced::Size) -> Option<iced::Rectangle> {
            if layout.bounds().size() == size && layout.children().next().is_none() {
                return Some(layout.bounds());
            }
            layout.children().find_map(|child| canvas(child, size))
        }
        let mut view = app.view();
        let mut tree = Tree::new(view.as_widget());
        let node = view.as_widget_mut().layout(
            &mut tree,
            &self.renderer,
            &layout::Limits::new(self.size, self.size),
        );
        canvas(Layout::new(&node), app.viewport).expect("actual canvas layout")
    }
}

fn preview_key(named: iced::keyboard::key::Named, repeat: bool) -> iced::Event {
    use iced::keyboard::{
        self, Key, Modifiers,
        key::{Code, Named, Physical},
    };
    iced::Event::Keyboard(keyboard::Event::KeyPressed {
        key: Key::Named(named),
        modified_key: Key::Named(named),
        physical_key: Physical::Code(if named == Named::Tab {
            Code::Tab
        } else {
            Code::Enter
        }),
        location: keyboard::Location::Standard,
        modifiers: Modifiers::empty(),
        text: None,
        repeat,
    })
}

#[test]
fn beginning_or_reopening_preview_reveals_properties_without_moving_the_molecule() {
    for (open, tab) in [
        (false, InspectorTab::Properties),
        (true, InspectorTab::Assistant),
        (true, InspectorTab::Templates),
    ] {
        let (mut app, a, _, original) = drawing();
        app.inspector_open = open;
        app.inspector_tab = tab;
        app.tab.camera.zoom = 1.5;
        app.viewport = iced::Size::new(1000. - app.inspector_width(), 600.);
        let at = app.tab.doc.atom(a).unwrap().position;
        let screen = app
            .tab
            .camera
            .screen(at, iced::Rectangle::with_size(app.viewport));
        let _ = app.optimization_action(Action::Begin);
        assert!(app.inspector_open);
        assert_eq!(app.inspector_tab, InspectorTab::Properties);
        assert_eq!(
            app.tab
                .camera
                .screen(at, iced::Rectangle::with_size(app.viewport)),
            screen
        );
        assert_eq!(app.tab.doc, original);
        let _ = app.update(Message::Inspector(InspectorTab::Templates));
        assert_eq!(app.inspector_tab, InspectorTab::Templates);
        let _ = app.update(Message::Inspector(InspectorTab::Properties));
        assert_eq!(app.inspector_tab, InspectorTab::Properties);
        assert!(app.tab.optimization.is_some());
    }
}

#[tokio::test]
#[ignore = "Opt-in real renderer semantics and keyboard checks"]
async fn preview_controls_publish_native_actions_and_tab_enter_dispatches_the_same_actions() {
    use iced::advanced::widget::{Operation, operation};
    use iced::keyboard::key::Named;
    use iced::{Rectangle, Size, mouse};
    use reshiki::accessibility::{
        Activate, Role,
        tree::{NativeTree, Request},
    };
    for size in [crate::MIN_DESKTOP_SIZE, Size::new(1280., 820.)] {
        let (mut app, _, _, _) = prepared_preview();
        let mut ui = PreviewUi::new(size).await;
        ui.settle(&mut app);
        let snapshot = ui.snapshot(&app);
        let controls: Vec<_> = snapshot
            .nodes
            .iter()
            .filter(|node| node.id.starts_with("optimization."))
            .collect();
        assert_eq!(controls.len(), 19);
        for (id, checked) in [
            ("optimization.mode.strict", true),
            ("optimization.mode.relaxed", false),
            ("optimization.field.mmff94", false),
            ("optimization.field.mmff94s", true),
            ("optimization.field.uff", false),
            ("optimization.show-original", false),
            ("optimization.automatic-depth", true),
        ] {
            let node = controls.iter().find(|node| node.id == id).unwrap();
            assert_eq!(node.role, Role::ToggleButton);
            assert_eq!(node.checked, Some(checked));
        }
        let mut native = NativeTree::default();
        let tree = native
            .update(&snapshot, "ReShiki", Rectangle::with_size(size), 2.)
            .unwrap();
        ui.focus(&app, "optimization.mode.strict");
        for (index, (id, expected)) in preview_controls(false).into_iter().enumerate() {
            if index > 0 {
                let (status, messages) = ui.event(
                    &app,
                    preview_key(Named::Tab, false),
                    mouse::Cursor::Unavailable,
                );
                assert_eq!(status, iced::event::Status::Captured);
                assert!(
                    !messages
                        .iter()
                        .any(|message| matches!(message, Message::Optimization(_)))
                );
            }
            let current = ui.snapshot(&app);
            let focused: Vec<_> = current.nodes.iter().filter(|node| node.focused).collect();
            assert_eq!(focused.len(), 1);
            assert_eq!(focused[0].id, id);
            assert!(
                focused[0].visible_bounds.is_some(),
                "Tab reveals the scrolled control {id}"
            );
            let native_id = tree
                .nodes
                .iter()
                .find(|(_, node)| node.author_id() == Some(id))
                .unwrap()
                .0;
            assert_eq!(
                native.resolve(&accesskit::ActionRequest {
                    action: accesskit::Action::Click,
                    target_tree: accesskit::TreeId::ROOT,
                    target_node: native_id,
                    data: None,
                }),
                Some(Request::Activate(id.into()))
            );
            let mut activate = Activate::<Message>::new(id);
            ui.operate(&app, &mut activate);
            assert!(
                matches!(activate.finish(), operation::Outcome::Some(Message::Optimization(actual)) if format!("{actual:?}") == format!("{expected:?}"))
            );
            for repeat in [false, true] {
                let (status, messages) = ui.event(
                    &app,
                    preview_key(Named::Enter, repeat),
                    mouse::Cursor::Unavailable,
                );
                assert_eq!(status, iced::event::Status::Captured);
                let actions: Vec<_> = messages
                    .iter()
                    .filter_map(|message| {
                        if let Message::Optimization(action) = message {
                            Some(format!("{action:?}"))
                        } else {
                            None
                        }
                    })
                    .collect();
                if repeat {
                    assert!(actions.is_empty());
                } else {
                    assert_eq!(actions, vec![format!("{expected:?}")]);
                }
            }
        }
    }
    let (mut app, _, _, _) = drawing();
    let _ = app.optimization_action(Action::Begin);
    let mut ui = PreviewUi::new(crate::MIN_DESKTOP_SIZE).await;
    ui.settle(&mut app);
    let snapshot = ui.snapshot(&app);
    for id in [
        "optimization.run",
        "optimization.apply",
        "optimization.pin-selected",
        "optimization.rotate-left",
    ] {
        assert!(
            !snapshot
                .nodes
                .iter()
                .find(|node| node.id == id)
                .unwrap()
                .enabled,
            "Unavailable until generation finishes: {id}"
        );
    }
    finish(&mut app);
    app.tab.optimization.as_mut().unwrap().phase = Phase::Applying;
    let snapshot = ui.snapshot(&app);
    assert_eq!(
        snapshot
            .nodes
            .iter()
            .filter(|node| node.id.starts_with("optimization.") && node.enabled)
            .map(|node| node.id.as_str())
            .collect::<Vec<_>>(),
        vec!["optimization.cancel"]
    );
    for (id, _) in preview_controls(false) {
        if id == "optimization.cancel" {
            continue;
        }
        let mut activate = Activate::<Message>::new(id);
        ui.operate(&app, &mut activate);
        assert!(matches!(activate.finish(), operation::Outcome::None));
    }
}

#[tokio::test]
#[ignore = "Opt-in renderer right-panel layout, scrolling and pointer checks"]
async fn properties_preview_controls_fit_scroll_and_keep_canvas_toolbar_height() {
    use iced::{Event, Size, mouse};
    for size in [
        Size::new(1040., 480.),
        crate::MIN_DESKTOP_SIZE,
        Size::new(1280., 820.),
    ] {
        let (mut app, _, _, original) = drawing();
        app.inspector_open = true;
        app.inspector_tab = InspectorTab::Properties;
        let mut ui = PreviewUi::new(size).await;
        ui.settle(&mut app);
        let before = ui.canvas_bounds(&app);
        let _ = app.optimization_action(Action::Begin);
        finish(&mut app);
        ui.settle(&mut app);
        let after = ui.canvas_bounds(&app);
        assert_eq!(
            before, after,
            "Preview keeps the ordinary 46 px canvas toolbar and viewport"
        );
        assert_eq!(app.inspector_width(), 320.);
        let snapshot = ui.snapshot(&app);
        let controls: Vec<_> = snapshot
            .nodes
            .iter()
            .filter(|node| node.id.starts_with("optimization."))
            .collect();
        assert_eq!(controls.len(), 19);
        for control in controls {
            assert!(
                control.bounds.x >= size.width - 320. - 0.5
                    && control.bounds.x + control.bounds.width <= size.width + 0.5,
                "{control:?} must fit the 320 px Properties panel"
            );
        }
        for running in [false, true] {
            if running {
                let _ = app.optimization_action(Action::Start);
            }
            for (id, expected) in preview_controls(running) {
                ui.focus(&app, id);
                let snapshot = ui.snapshot(&app);
                for footer in ["optimization.cancel", "optimization.apply"] {
                    let node = snapshot
                        .nodes
                        .iter()
                        .find(|node| node.id == footer)
                        .unwrap();
                    let visible = node.visible_bounds.expect("fixed footer is always visible");
                    assert!(
                        (visible.height - node.bounds.height).abs() < 0.5
                            && (visible.width - node.bounds.width).abs() < 0.5
                    );
                }
                let node = snapshot.nodes.iter().find(|node| node.id == id).unwrap();
                let visible = node
                    .visible_bounds
                    .expect("focus reveals the control through the real inspector scroller");
                assert!(
                    (visible.height - node.bounds.height).abs() < 0.5
                        && (visible.width - node.bounds.width).abs() < 0.5,
                    "Fully reveal {id}: {node:?}"
                );
                let cursor = mouse::Cursor::Available(visible.center());
                let mut actions = Vec::new();
                for event in [mouse::Event::ButtonPressed, mouse::Event::ButtonReleased] {
                    let (_, messages) =
                        ui.event(&app, Event::Mouse(event(mouse::Button::Left)), cursor);
                    actions.extend(messages.into_iter().filter_map(|message| {
                        if let Message::Optimization(action) = message {
                            Some(format!("{action:?}"))
                        } else {
                            None
                        }
                    }));
                }
                assert_eq!(
                    actions,
                    vec![format!("{expected:?}")],
                    "Click the real right-panel control {id}"
                );
            }
        }
        assert_eq!(app.tab.doc, original);
        assert!(!app.tab.history.can_undo());
        // The toolbar link restores the card after the inspector is hidden.
        app.inspector_open = false;
        ui.settle(&mut app);
        let snapshot = ui.snapshot(&app);
        let link = snapshot
            .nodes
            .iter()
            .find(|node| node.id == "context-3d-properties")
            .unwrap();
        let cursor = mouse::Cursor::Available(link.visible_bounds.unwrap().center());
        for event in [mouse::Event::ButtonPressed, mouse::Event::ButtonReleased] {
            let (_, messages) = ui.event(&app, Event::Mouse(event(mouse::Button::Left)), cursor);
            for message in messages {
                if matches!(message, Message::Inspector(InspectorTab::Properties)) {
                    let _ = app.update(message);
                }
            }
        }
        assert!(app.inspector_open);
        assert_eq!(app.inspector_tab, InspectorTab::Properties);
        assert!(app.tab.optimization.is_some());
    }
}

#[test]
fn a_generation_answered_in_uff_keeps_the_session_on_uff() {
    // Strict generation can need both a field switch and an approximate UFF type.
    let (mut app, _, _, _) = drawing();
    let _ = app.optimization_action(Action::Begin);
    let session = app.tab.optimization.as_ref().unwrap();
    assert_eq!(session.field, ForceField::Mmff94s);
    let key = session.flight.as_ref().unwrap().key;
    let mut computed = result(session);
    computed.force_field = ForceField::Uff;
    computed.approximations = vec![
        "UFF used: MMFF94s parameters are unavailable for this molecule".into(),
        "UFF type B_2 (trigonal planar) for B".into(),
    ];
    let _ = app.optimization_action(Action::WorkerDone(key, Ok(Arc::new(computed))));
    let session = app.tab.optimization.as_ref().unwrap();
    assert_eq!(session.field, ForceField::Uff);
    assert_eq!(
        session.field_note.as_deref(),
        Some("UFF used: MMFF94s parameters are unavailable for this molecule"),
        "MMFF stays offered after it failed"
    );
    assert_eq!(session.mode, Mode::Strict);
    assert_eq!(
        session.approximations,
        ["UFF type B_2 (trigonal planar) for B"]
    );
}

fn result_for(session: &Session) -> Optimized {
    let count = session.prepared.ids().len();
    let conformer = session.effective_conformer().unwrap_or_else(|| Conformer {
        positions: (0..count)
            .map(|i| {
                let angle = f64::from(i as u32) * 1.1;
                let radius = 1. + 0.4 * f64::from(i as u32);
                Point3 {
                    x: angle.cos() * radius,
                    y: angle.sin() * radius,
                    z: 0.35 * f64::from(i as u32),
                }
            })
            .collect(),
        original_atom_count: count,
        hydrogen_parents: vec![],
    });
    Optimized {
        conformer,
        initial_energy: 2.,
        energy: 1.,
        gradient: None,
        converged: true,
        iterations: 20,
        force_field: session.field,
        diagnostics: vec![],
        approximations: vec![],
        ensemble: vec![],
    }
}

fn metal_complex(element: &str) -> (App, u64, u64, Document) {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let metal = app.tab.doc.add_atom(element, Point::new(42., 42.));
    let cl1 = app.tab.doc.add_atom("Cl", Point::new(0., 42.));
    let cl2 = app.tab.doc.add_atom("Cl", Point::new(84., 42.));
    let cl3 = app.tab.doc.add_atom("Cl", Point::new(42., 0.));
    let cl4 = app.tab.doc.add_atom("Cl", Point::new(42., 84.));
    for cl in [cl1, cl2, cl3, cl4] {
        app.tab.doc.add_bond(metal, cl, 1, "plain");
    }
    app.tab.selected = vec![cl1];
    app.tab.saved = app.tab.doc.clone();
    let original = app.tab.doc.clone();
    (app, metal, cl1, original)
}

fn fe_re_bridged_complex() -> (App, u64, u64, u64, u64, Document) {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let fe = app.tab.doc.add_atom("Fe", Point::new(0., 42.));
    let cl1 = app.tab.doc.add_atom("Cl", Point::new(-42., 0.));
    let cl2 = app.tab.doc.add_atom("Cl", Point::new(-42., 84.));
    let bridge = app.tab.doc.add_atom("O", Point::new(42., 42.));
    let re = app.tab.doc.add_atom("Re", Point::new(84., 42.));
    let cl3 = app.tab.doc.add_atom("Cl", Point::new(126., 0.));
    let cl4 = app.tab.doc.add_atom("Cl", Point::new(126., 84.));
    for (a, b, order) in [
        (fe, cl1, 1),
        (fe, cl2, 1),
        (bridge, fe, 5),
        (bridge, re, 5),
        (re, cl3, 1),
        (re, cl4, 1),
    ] {
        app.tab.doc.add_bond(a, b, order, "plain");
    }
    app.tab.selected = vec![cl1];
    app.tab.saved = app.tab.doc.clone();
    let original = app.tab.doc.clone();
    (app, fe, re, cl1, cl2, original)
}

#[test]
fn uff_coordination_is_blocked_in_strict_and_non_uff_and_absent_without_genuine_centers() {
    let (mut app, fe, _, original) = metal_complex("Fe");
    let _ = app.optimization_action(Action::Begin);
    let session = app.tab.optimization.as_ref().unwrap();
    assert!(session.blocked());
    assert_eq!(session.mode, Mode::Strict);
    assert!(!session.shows_coordination_controls());
    let _ = app.optimization_panel();

    // Strict mode rejects coordination changes even though the backup Prepared is Relaxed,
    // and even if the field is switched to UFF while still in Strict mode.
    assert_eq!(
        app.optimization_action(Action::Coordination(fe, Some(UffCoordination::Tetrahedral)))
            .units(),
        0
    );
    let _ = app.optimization_action(Action::Field(ForceField::Uff));
    assert_eq!(
        app.optimization_action(Action::Coordination(fe, Some(UffCoordination::Tetrahedral)))
            .units(),
        0
    );
    let session = app.tab.optimization.as_ref().unwrap();
    assert!(session.flight.is_none());
    assert_eq!(session.phase, Phase::Failed);
    assert_eq!(session.prepared.uff_centers(), vec![(fe, "Fe", None)]);
    assert_eq!(app.tab.doc, original);

    // Organic molecules have no UFF coordination centres and hide controls in Relaxed MMFF.
    let (mut organic, a, _, _) = prepared_preview();
    let _ = organic.optimization_action(Action::Mode(Mode::Relaxed));
    let session = organic.tab.optimization.as_ref().unwrap();
    assert_eq!(session.field, ForceField::Mmff94s);
    assert!(!session.shows_coordination_controls());
    assert!(session.prepared.uff_centers().is_empty());
    assert!(coordination::controls(&session.prepared, true, &[]).is_none());
    finish(&mut organic);
    let _ = organic.optimization_action(Action::Field(ForceField::Uff));
    let session = organic.tab.optimization.as_ref().unwrap();
    assert!(session.shows_coordination_controls());
    assert!(coordination::controls(&session.prepared, true, &[]).is_none());
    assert_eq!(
        organic
            .optimization_action(Action::Coordination(a, Some(UffCoordination::Octahedral)))
            .units(),
        0
    );

    // Metals without genuine tetrahedral/octahedral UFF alternatives offer no controls.
    let (mut k_app, _) = potassium_ether();
    let _ = k_app.optimization_action(Action::Begin);
    let _ = k_app.optimization_action(Action::Mode(Mode::Relaxed));
    let session = k_app.tab.optimization.as_ref().unwrap();
    assert!(session.shows_coordination_controls());
    assert!(session.prepared.uff_centers().is_empty());
    assert!(coordination::controls(&session.prepared, true, &[]).is_none());
}

#[test]
fn uff_coordination_changes_restart_preview_clear_pins_reject_stale_and_auto_resets() {
    let (mut app, fe, re, cl1, cl2, original) = fe_re_bridged_complex();
    let _ = app.optimization_action(Action::Begin);
    let _ = app.optimization_action(Action::Mode(Mode::Relaxed));
    let session = app.tab.optimization.as_ref().unwrap();
    assert_eq!(session.mode, Mode::Relaxed);
    assert_eq!(session.field, ForceField::Uff);
    assert!(session.shows_coordination_controls());
    assert!(coordination::controls(&session.prepared, true, &app.tab.selected).is_some());
    assert_eq!(
        session.prepared.uff_centers(),
        vec![(fe, "Fe", None), (re, "Re", None)]
    );
    let skipped = session.prepared.skipped_checks().to_vec();
    assert!(
        skipped
            .iter()
            .any(|check| check == "Coordination bonds do not count toward ligand valence")
    );

    let initial_key = session.flight.as_ref().unwrap().key;
    let mut initial = result_for(session);
    initial.approximations = vec!["UFF type Fe3+2 (octahedral) for Fe".into()];
    let _ = app.optimization_action(Action::WorkerDone(initial_key, Ok(Arc::new(initial))));
    let session = app.tab.optimization.as_ref().unwrap();
    assert_eq!(session.pin_ids, vec![cl1]);
    assert_eq!(
        session.approximations,
        ["UFF type Fe3+2 (octahedral) for Fe"]
    );

    // Pin a second atom and start live relaxation so a relax flight is active.
    app.tab.selected = vec![cl2];
    let _ = app.optimization_action(Action::PinSelected);
    let _ = app.optimization_action(Action::Start);
    let session = app.tab.optimization.as_ref().unwrap();
    assert_eq!(session.pins.len(), 2);
    let relax_key = session.flight.as_ref().unwrap().key;
    let stale_relax_ok = Arc::new(result_for(session));
    let ctx_before = session.accessibility_context();

    // Re-selecting Auto or targeting a non-metal is a no-op that preserves flight and pins.
    assert_eq!(
        app.optimization_action(Action::Coordination(fe, None))
            .units(),
        0
    );
    assert_eq!(
        app.optimization_action(Action::Coordination(
            cl1,
            Some(UffCoordination::Tetrahedral)
        ))
        .units(),
        0
    );
    let session = app.tab.optimization.as_ref().unwrap();
    assert_eq!(session.flight.as_ref().unwrap().key, relax_key);
    assert_eq!(session.pins.len(), 2);
    assert_eq!(session.accessibility_context(), ctx_before);

    // Changing Fe restarts generation on a detached Prepared and clears all pins.
    assert!(
        app.optimization_action(Action::Coordination(fe, Some(UffCoordination::Tetrahedral)))
            .units()
            > 0
    );
    let session = app.tab.optimization.as_ref().unwrap();
    assert_eq!(
        session.prepared.uff_centers(),
        vec![
            (fe, "Fe", Some(UffCoordination::Tetrahedral)),
            (re, "Re", None),
        ]
    );
    assert!(session.pins.is_empty());
    assert!(session.pin_ids.is_empty());
    assert!(session.initial_pins.is_empty());
    assert!(session.conformer.is_none());
    assert!(session.frame.is_none());
    assert!(!session.running);
    assert_eq!(session.phase, Phase::Preparing);
    assert_eq!(session.prepared.skipped_checks(), skipped.as_slice());
    let fe_key = session.flight.as_ref().unwrap().key;
    assert_eq!(session.flight.as_ref().unwrap().work, Work::Generate);
    assert_ne!(fe_key, relax_key);
    assert_ne!(fe_key.constraints, relax_key.constraints);
    assert_ne!(fe_key.sequence, relax_key.sequence);
    let ctx_after_fe = session.accessibility_context();
    assert_ne!(ctx_after_fe, ctx_before);
    assert_eq!(app.tab.doc, original);

    // Stale completions (both Ok and Err) from before the override are rejected.
    let stale_fe_ok = Arc::new(result_for(session));
    let _ = app.optimization_action(Action::WorkerDone(relax_key, Ok(stale_relax_ok)));
    let _ = app.optimization_action(Action::WorkerDone(relax_key, Err("Stale relax".into())));
    let session = app.tab.optimization.as_ref().unwrap();
    assert_eq!(session.flight.as_ref().unwrap().key, fe_key);
    assert!(session.conformer.is_none());
    assert_eq!(session.phase, Phase::Preparing);
    assert!(session.notice.is_none());
    assert!(!app.error);

    // Editing Re while Fe generation is still in flight supersedes Fe's request.
    assert!(
        app.optimization_action(Action::Coordination(re, Some(UffCoordination::Octahedral)))
            .units()
            > 0
    );
    let session = app.tab.optimization.as_ref().unwrap();
    assert_eq!(
        session.prepared.uff_centers(),
        vec![
            (fe, "Fe", Some(UffCoordination::Tetrahedral)),
            (re, "Re", Some(UffCoordination::Octahedral)),
        ]
    );
    let re_key = session.flight.as_ref().unwrap().key;
    assert_ne!(re_key, fe_key);
    assert_ne!(session.accessibility_context(), ctx_after_fe);

    // Late Fe response is rejected while Re's response is accepted with pins still cleared.
    let _ = app.optimization_action(Action::WorkerDone(fe_key, Ok(stale_fe_ok)));
    let session = app.tab.optimization.as_ref().unwrap();
    assert_eq!(session.flight.as_ref().unwrap().key, re_key);
    assert!(session.conformer.is_none());

    let mut re_done = result_for(session);
    re_done.approximations = vec!["UFF type Re6+5 (octahedral) for Re".into()];
    let _ = app.optimization_action(Action::WorkerDone(re_key, Ok(Arc::new(re_done))));
    let session = app.tab.optimization.as_ref().unwrap();
    assert!(session.conformer.is_some());
    assert!(
        session.pins.is_empty(),
        "Cleared pins must stay cleared after regenerated conformer completes"
    );
    assert_eq!(session.prepared.skipped_checks(), skipped.as_slice());
    assert_eq!(
        session.approximations,
        ["UFF type Re6+5 (octahedral) for Re"]
    );
    assert!(app.status.starts_with("Relaxed 3D, not validated"));

    // Auto removes only Fe's override while preserving Re's choice.
    assert!(
        app.optimization_action(Action::Coordination(fe, None))
            .units()
            > 0
    );
    let session = app.tab.optimization.as_ref().unwrap();
    assert_eq!(
        session.prepared.uff_centers(),
        vec![
            (fe, "Fe", None),
            (re, "Re", Some(UffCoordination::Octahedral)),
        ]
    );
    let auto_key = session.flight.as_ref().unwrap().key;
    let auto_done = result_for(session);
    let _ = app.optimization_action(Action::WorkerDone(auto_key, Ok(Arc::new(auto_done))));

    // Coordination choices are locked once Apply begins.
    let _ = app.optimization_action(Action::Apply);
    assert_eq!(
        app.tab.optimization.as_ref().unwrap().phase,
        Phase::Applying
    );
    let _ = app.optimization_panel();
    assert_eq!(
        app.optimization_action(Action::Coordination(re, None))
            .units(),
        0
    );
    let session = app.tab.optimization.as_ref().unwrap();
    assert_eq!(session.flight.as_ref().unwrap().work, Work::Apply);
    assert_eq!(
        session.prepared.uff_centers(),
        vec![
            (fe, "Fe", None),
            (re, "Re", Some(UffCoordination::Octahedral)),
        ]
    );

    // Canceling leaves the drawing unchanged and persists no coordination choice.
    let _ = app.optimization_action(Action::Cancel);
    assert_eq!(app.tab.doc, original);
    assert!(!app.tab.history.can_undo());

    let _ = app.optimization_action(Action::Begin);
    let _ = app.optimization_action(Action::Mode(Mode::Relaxed));
    assert_eq!(
        app.tab
            .optimization
            .as_ref()
            .unwrap()
            .prepared
            .uff_centers(),
        vec![(fe, "Fe", None), (re, "Re", None)]
    );
}

#[test]
fn uff_coordination_controls_cover_only_genuine_uff_centers_and_modal_gate_admits_action() {
    for element in ["Fe", "Ti", "Mo", "Re"] {
        let (mut app, metal, _, _) = metal_complex(element);
        let _ = app.optimization_action(Action::Begin);
        let _ = app.optimization_action(Action::Mode(Mode::Relaxed));
        let session = app.tab.optimization.as_ref().unwrap();
        assert_eq!(session.prepared.uff_centers(), vec![(metal, element, None)]);
        assert!(coordination::controls(&session.prepared, true, &app.tab.selected).is_some());
        let message = Message::Optimization(Action::Coordination(
            metal,
            Some(UffCoordination::Tetrahedral),
        ));
        assert!(super::super::results::async_result(&message).is_none());
        assert!(app.optimization_gate(&message).is_none());
        let _ = app.optimization_panel();
    }
    for element in ["Pt", "Cu"] {
        let (mut app, _, _, _) = metal_complex(element);
        let _ = app.optimization_action(Action::Begin);
        let _ = app.optimization_action(Action::Mode(Mode::Relaxed));
        let session = app.tab.optimization.as_ref().unwrap();
        assert!(session.prepared.uff_centers().is_empty());
        assert!(coordination::controls(&session.prepared, true, &app.tab.selected).is_none());
    }
}

#[tokio::test]
async fn repeated_fe_centers_in_reverse_spatial_order_identify_selected_row_and_send_its_id() {
    use iced::advanced::{
        renderer::Headless,
        widget::{Operation, operation},
    };
    use reshiki::accessibility::{Activate, Collect};

    let (mut app, _) = App::new();
    app.tab.busy = false;
    // Atom order is fe_right (Fe 1, x = 126) before fe_left (Fe 2, x = 0),
    // opposite to left-to-right canvas order.
    let fe_right = app.tab.doc.add_atom("Fe", Point::new(126., 42.));
    let fe_left = app.tab.doc.add_atom("Fe", Point::new(0., 42.));
    let bridge = app.tab.doc.add_atom("O", Point::new(63., 42.));
    let cl_left = app.tab.doc.add_atom("Cl", Point::new(-42., 0.));
    let cl_right = app.tab.doc.add_atom("Cl", Point::new(168., 0.));
    for (a, b, order) in [
        (bridge, fe_right, 5),
        (bridge, fe_left, 5),
        (fe_left, cl_left, 1),
        (fe_right, cl_right, 1),
    ] {
        app.tab.doc.add_bond(a, b, order, "plain");
    }
    app.tab.selected.clear();
    app.tab.saved = app.tab.doc.clone();

    let _ = app.optimization_action(Action::Begin);
    let _ = app.optimization_action(Action::Mode(Mode::Relaxed));
    let session = app.tab.optimization.as_ref().unwrap();
    assert_eq!(
        session.prepared.uff_centers(),
        vec![(fe_right, "Fe", None), (fe_left, "Fe", None)]
    );
    let key = session.flight.as_ref().unwrap().key;
    let done = result_for(session);
    let _ = app.optimization_action(Action::WorkerDone(key, Ok(Arc::new(done))));
    assert!(app.optimization_canvas().unwrap().interactive);

    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        Some("tiny-skia"),
    )
    .await
    .unwrap();
    let size = iced::Size::new(320., 1200.);
    let panel_nodes = |app: &App, renderer: &mut iced::Renderer| {
        let mut ui = iced_runtime::UserInterface::build(
            app.optimization_panel(),
            size,
            iced_runtime::user_interface::Cache::new(),
            renderer,
        );
        let mut collect = Collect::new(iced::Rectangle::with_size(size));
        ui.operate(renderer, &mut operation::black_box(&mut collect));
        let snapshot = collect.snapshot().clone();
        assert!(snapshot.duplicate_ids.is_empty());
        snapshot.nodes
    };
    let activate_control = |app: &App, renderer: &mut iced::Renderer, id: &str| {
        let mut ui = iced_runtime::UserInterface::build(
            app.optimization_panel(),
            size,
            iced_runtime::user_interface::Cache::new(),
            renderer,
        );
        let mut activate = Activate::<Message>::new(id);
        ui.operate(renderer, &mut operation::black_box(&mut activate));
        match activate.finish() {
            operation::Outcome::Some(message) => message,
            _ => panic!("expected activation message for {id}"),
        }
    };

    // Selecting fe_left (visually left, atom-order Fe 2) marks row Fe 2 and not Fe 1.
    let _ = app.update(Message::Canvas(Edit::Select(vec![fe_left])));
    assert_eq!(app.tab.selected, vec![fe_left]);
    let right_tet_id = format!("optimization.coordination.{fe_right}.tetrahedral");
    let left_tet_id = format!("optimization.coordination.{fe_left}.tetrahedral");
    let nodes = panel_nodes(&app, &mut renderer);
    let right_node = nodes.iter().find(|n| n.id == right_tet_id).unwrap();
    let left_node = nodes.iter().find(|n| n.id == left_tet_id).unwrap();
    assert_eq!(right_node.name, "Fe 1 coordination: Tetrahedral");
    assert_eq!(
        left_node.name,
        "Fe 2 (selected atom) coordination: Tetrahedral"
    );

    // Activating the marked row sends fe_left's exact ID and updates only fe_left.
    let message = activate_control(&app, &mut renderer, &left_tet_id);
    assert!(matches!(
        message,
        Message::Optimization(Action::Coordination(id, Some(UffCoordination::Tetrahedral)))
            if id == fe_left
    ));
    let _ = app.update(message);
    let session = app.tab.optimization.as_ref().unwrap();
    assert_eq!(
        session.prepared.uff_centers(),
        vec![
            (fe_right, "Fe", None),
            (fe_left, "Fe", Some(UffCoordination::Tetrahedral)),
        ]
    );

    // Finish regeneration, then click fe_right via RelaxDragStart to verify plain-click selection.
    let key = session.flight.as_ref().unwrap().key;
    let done = result_for(session);
    let _ = app.optimization_action(Action::WorkerDone(key, Ok(Arc::new(done))));
    let session_id = app.tab.optimization.as_ref().unwrap().id;
    let _ = app.update(Message::Canvas(Edit::RelaxDragStart {
        session: session_id,
        atom: fe_right,
    }));
    assert_eq!(app.tab.selected, vec![fe_right]);

    let right_oct_id = format!("optimization.coordination.{fe_right}.octahedral");
    let left_oct_id = format!("optimization.coordination.{fe_left}.octahedral");
    let nodes = panel_nodes(&app, &mut renderer);
    let right_node = nodes.iter().find(|n| n.id == right_oct_id).unwrap();
    let left_node = nodes.iter().find(|n| n.id == left_oct_id).unwrap();
    assert_eq!(
        right_node.name,
        "Fe 1 (selected atom) coordination: Octahedral"
    );
    assert_eq!(left_node.name, "Fe 2 coordination: Octahedral");

    let message = activate_control(&app, &mut renderer, &right_oct_id);
    assert!(matches!(
        message,
        Message::Optimization(Action::Coordination(id, Some(UffCoordination::Octahedral)))
            if id == fe_right
    ));
    let _ = app.update(message);
    assert_eq!(
        app.tab
            .optimization
            .as_ref()
            .unwrap()
            .prepared
            .uff_centers(),
        vec![
            (fe_right, "Fe", Some(UffCoordination::Octahedral)),
            (fe_left, "Fe", Some(UffCoordination::Tetrahedral)),
        ]
    );
}
