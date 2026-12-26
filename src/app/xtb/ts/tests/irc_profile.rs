use super::*;
use crate::appearance::EnergyUnit;
use reshiki::qcdata::{IrcEndpoint, IrcPath, IrcRelaxedEnd, KCAL_PER_HARTREE};

pub(in crate::app) fn finished() -> (App, u64) {
    let (mut doc, arrow) = card::tests::claisen();
    name_reactant(&mut doc, arrow, "Allyl vinyl ether");
    let mut app = reaction_app(doc, arrow);
    calculate(&mut app, arrow);
    finish_model(&mut app);
    let run = app.tab.xtb.run.as_ref().unwrap();
    let serial = run.serial;
    let report = connected_report(run.launch.as_ref().unwrap());
    send(
        &mut app,
        XtbAction::TsEvent(serial, Event::Done(Ok(Arc::new(report)))),
    );
    assert_eq!(app.tab.doc.science.results.len(), 1, "{}", app.status);
    (app, arrow)
}

pub(super) fn connected_report(launch: &Launch) -> job::Report {
    let mut report = Arc::unwrap_or_clone(example_report(launch));
    for frame in &mut report.frames {
        frame.masses_amu = frame
            .numbers
            .iter()
            .map(|&z| match z {
                1 => 1.008,
                6 => 12.011,
                8 => 15.999,
                17 => 35.45,
                35 => 79.904,
                _ => unreachable!(),
            })
            .collect();
    }
    let [ts, r, p] = report.frames.as_slice() else {
        unreachable!()
    };
    report.result.frame = ts.hash();
    report.result.endpoints = Some(Endpoints {
        reactant: r.hash(),
        product: p.hash(),
    });
    let band = report.result.trajectory.as_mut().unwrap();
    band.masses_amu.clone_from(&ts.masses_amu);
    band.energies_hartree[0] = -5.0002;
    let mut trajectory = band.clone();
    trajectory.positions_angstrom = [r, ts, p]
        .into_iter()
        .flat_map(|frame| frame.positions_angstrom.iter().flatten().copied())
        .collect();
    trajectory.energies_hartree[0] = -5.001;
    trajectory.energies_hartree[1] = report.result.energy_hartree.unwrap();
    let relaxed = [(r, -5.003), (p, -5.024)].map(|(frame, energy_hartree)| {
        let mut positions_angstrom: Vec<_> =
            frame.positions_angstrom.iter().flatten().copied().collect();
        positions_angstrom[0] += 0.3;
        IrcRelaxedEnd {
            energy_hartree,
            positions_angstrom,
        }
    });
    let mut path = IrcPath::new(
        trajectory,
        1,
        [IrcEndpoint::Reactant, IrcEndpoint::Product],
        [true; 2],
        relaxed,
    )
    .unwrap();
    path.neb_arc_lengths_sqrt_amu_bohr = path.arc_lengths_sqrt_amu_bohr.clone();
    report.extras.irc = Some(path);
    report
}

#[test]
fn editing_the_product_keeps_the_endpoint_match_tied_to_the_original_run() {
    let (mut app, arrow) = finished();
    let result = Arc::make_mut(&mut app.tab.doc.science.results[0].result);
    result
        .run
        .as_mut()
        .unwrap()
        .transition_state
        .as_mut()
        .unwrap()
        .irc
        .as_mut()
        .unwrap()
        .completed[0] = false;
    let file = app.tab.doc.file_json().unwrap();
    let mut app = reaction_app(Document::from_native_file(&file).unwrap(), arrow);
    send(&mut app, XtbAction::Palette(palette::Action::Show));
    assert!(!app.xtb_shown().unwrap().stale);

    let before = app.tab.doc.clone();
    let product = app.tab.doc.reactions[0].products[0].atoms[0];
    app.tab.doc.atom_mut(product).unwrap().charge += 1;
    app.changed(before);
    let shown = app.xtb_shown().unwrap();
    assert!(shown.stale);
    let detail = view::irc_path_detail(&shown.stored.result, shown.ts, shown.stale).unwrap();
    assert!(
        detail
            .ends_with("The endpoints matched the reactant and product the run was started from."),
        "{detail}"
    );
}

#[test]
fn default_profile_uses_a_completed_or_connected_irc_and_keeps_partial_traces_selectable() {
    use IrcEndpoint::{Other, Product, Reactant};
    let (mut app, _) = finished();
    let mut result = (*app.xtb_shown().unwrap().stored.result).clone();
    for (completed, reached, default) in [
        ([false; 2], [Reactant, Product], irc::Profile::Irc),
        ([true; 2], [Other, Other], irc::Profile::Irc),
        ([true, false], [Reactant, Other], irc::Profile::Neb),
    ] {
        let search = result
            .run
            .as_mut()
            .unwrap()
            .transition_state
            .as_mut()
            .unwrap();
        let path = search.irc.as_mut().unwrap();
        path.completed = completed;
        path.reached = reached;
        app.tab.xtb.palette.profile = None;
        assert_eq!(app.xtb_profile(&result), default);
        app.tab.xtb.palette.profile = Some(irc::Profile::Irc);
        assert_eq!(app.xtb_profile(&result), irc::Profile::Irc);
    }
    result
        .run
        .as_mut()
        .unwrap()
        .transition_state
        .as_mut()
        .unwrap()
        .irc = None;
    assert_eq!(app.xtb_profile(&result), irc::Profile::Neb);
}

#[test]
fn animate_irc_previews_only_traced_frames_and_loops_without_editing_the_model() {
    let (mut app, _) = finished();
    let before = app.tab.doc.clone();
    let revision = app.tab.revision;
    let result = app.xtb_shown().unwrap().stored.result.clone();
    let path = irc::saved(&result).unwrap();
    assert_ne!(path.frame(0), path.relaxed_frame(0));
    assert_ne!(path.frame(path.steps() - 1), path.relaxed_frame(1));
    assert_eq!(app.xtb_profile(&result), irc::Profile::Irc);
    send(&mut app, XtbAction::Ts(Action::PlayIrc));
    // Animate IRC starts at the saddle the box and scrubber already show.
    let ts = path.ts_index;
    assert_eq!(app.xtb_irc_frame(), Some(ts));
    for i in 0..path.steps() {
        let step = (ts + i) % path.steps();
        let expected = path.frame(step).unwrap().positions_angstrom;
        assert_eq!(
            model(app.xtb_irc_preview().unwrap()),
            crate::app::xtb::tests::f32s(&expected)
        );
        assert_eq!(app.tab.doc, before);
        send(&mut app, XtbAction::Ts(Action::IrcTick));
    }
    assert!(app.xtb_irc_playing());
    assert_eq!(
        app.xtb_irc_frame(),
        Some(ts),
        "Loop wraps through the first traced frame back to the saddle"
    );
    send(&mut app, XtbAction::Ts(Action::IrcTick));
    send(&mut app, XtbAction::Ts(Action::PlayIrc));
    assert!(!app.xtb_irc_playing());
    assert_eq!(
        app.xtb_irc_frame(),
        Some(ts + 1),
        "Pause keeps the current geometry visible"
    );
    send(&mut app, XtbAction::Ts(Action::IrcTick));
    assert_eq!(app.xtb_irc_frame(), Some(ts + 1));
    assert_eq!(app.tab.doc, before);
    assert_eq!(app.tab.revision, revision);

    send(&mut app, XtbAction::Ts(Action::PlayIrc));
    app.tab.revision += 1;
    assert!(app.xtb_irc_preview().is_none());
    send(&mut app, XtbAction::Ts(Action::PlayIrc));
    assert!(app.xtb_irc_preview().is_some());

    send(&mut app, XtbAction::Ts(Action::Profile(irc::Profile::Neb)));
    assert_eq!(app.xtb_profile(&result), irc::Profile::Neb);
    send(&mut app, XtbAction::Ts(Action::PlayIrc));
    assert!(app.xtb_irc_preview().is_none());
}

#[test]
fn irc_seek_and_paused_steps_keep_readout_frame_and_model_together() {
    let (mut app, _) = finished();
    let before = app.tab.doc.clone();
    let result = app.xtb_shown().unwrap().stored.result.clone();
    let path = irc::saved(&result).unwrap();
    for (requested, expected) in [(1, 1), (usize::MAX, path.steps() - 1), (0, 0)] {
        send(&mut app, XtbAction::Ts(Action::IrcSeek(requested)));
        assert!(!app.xtb_irc_playing());
        assert_eq!(app.xtb_irc_frame(), Some(expected));
        assert_eq!(
            model(app.xtb_irc_preview().unwrap()),
            crate::app::xtb::tests::f32s(&path.frame(expected).unwrap().positions_angstrom)
        );
    }
    send(&mut app, XtbAction::Ts(Action::IrcStep(-1)));
    assert_eq!(app.xtb_irc_frame(), Some(0));
    send(&mut app, XtbAction::Ts(Action::IrcStep(1)));
    assert_eq!(app.xtb_irc_frame(), Some(1));
    send(&mut app, XtbAction::Ts(Action::PlayIrc));
    send(&mut app, XtbAction::Ts(Action::IrcStep(1)));
    assert_eq!(
        app.xtb_irc_frame(),
        Some(1),
        "Arrow stepping is paused-only"
    );
    assert_eq!(app.tab.doc, before);
}

#[test]
fn irc_play_once_keeps_the_last_frame_and_back_and_forth_reverses() {
    use crate::app::animation::PlaybackMode;
    let (mut app, _) = finished();
    send(&mut app, XtbAction::Ts(Action::IrcMode(PlaybackMode::Once)));
    send(&mut app, XtbAction::Ts(Action::PlayIrc));
    for _ in 0..3 {
        send(&mut app, XtbAction::Ts(Action::IrcTick));
    }
    assert_eq!(app.xtb_irc_frame(), Some(2));
    assert!(!app.xtb_irc_playing());
    assert!(app.xtb_irc_preview().is_some());
    send(&mut app, XtbAction::Ts(Action::PlayIrc));
    assert_eq!(app.xtb_irc_frame(), Some(0));
    send(
        &mut app,
        XtbAction::Ts(Action::IrcMode(PlaybackMode::BackAndForth)),
    );
    for expected in [1, 2, 1, 0, 1] {
        send(&mut app, XtbAction::Ts(Action::IrcTick));
        assert_eq!(app.xtb_irc_frame(), Some(expected));
    }
}

#[test]
fn irc_gif_uses_the_current_preview_and_the_same_reactant_energy_reference() {
    use crate::app::gif_export::Motion;
    let (mut app, _) = finished();
    app.appearance.energy_unit = EnergyUnit::KjPerMol;
    send(&mut app, XtbAction::Ts(Action::IrcSeek(1)));
    let initial = app.xtb_irc_view().unwrap();
    app.xtb_irc_viewer_action(irc::viewer::Action::Turn(30., 15.));
    app.xtb_irc_viewer_action(irc::viewer::Action::Zoom(2.));
    let source = app.xtb_irc_gif_source().unwrap();
    assert_eq!(source.zoom, 2.);
    assert_ne!(source.doc.models[source.model].rotation, initial.rotation);
    assert_eq!(source.name, "allyl-vinyl-ether-irc");
    let mut expected = app.xtb_irc_preview().unwrap().clone();
    let view = app.xtb_irc_view().unwrap();
    expected.models[source.model].rotation = view.rotation;
    expected.models[source.model].style = view.style;
    expected.models[source.model].perspective = 0.;
    assert_eq!(source.doc, expected);
    app.xtb_irc_viewer_action(irc::viewer::Action::Reset);
    let reset = app.xtb_irc_gif_source().unwrap();
    assert_eq!(reset.zoom, 1.);
    assert_eq!(reset.doc.models[reset.model].rotation, initial.rotation);
    let result = app.xtb_shown().unwrap().stored.result.clone();
    let path = irc::saved(&result).unwrap();
    let Motion::Irc {
        trajectory,
        samples,
        ts_index,
        unit,
    } = source.motion
    else {
        panic!("IRC export must use the traced trajectory")
    };
    assert_eq!(*trajectory, path.trajectory);
    assert_eq!(ts_index, path.ts_index);
    assert_eq!(unit, EnergyUnit::KjPerMol);
    for (index, sample) in samples.iter().enumerate() {
        assert_eq!(sample.s, path.arc_lengths_sqrt_amu_bohr[index]);
        assert_eq!(
            sample.energy_kcal,
            (path.trajectory.energies_hartree[index] + 5.) * KCAL_PER_HARTREE
        );
    }
    assert_eq!(samples[0].direction(), "toward reactant");
    assert_eq!(samples[1].direction(), "at the transition state");
    assert_eq!(samples[2].direction(), "toward product");
}

#[test]
fn reopened_irc_exports_ordered_xyz_in_the_selected_unit_only_from_a_full_save() {
    let (mut app, arrow) = finished();
    for full in [true, false] {
        reshiki::science::set_keep_full(&mut app.tab.doc, 0, full);
        let serialized = app.tab.doc.file_json().unwrap();
        let document = Document::from_native_file(&serialized).unwrap();
        let mut reopened = reaction_app(document, arrow);
        send(&mut reopened, XtbAction::Palette(palette::Action::Show));
        for unit in EnergyUnit::ALL {
            reopened.appearance.energy_unit = unit;
            let shown = reopened.xtb_shown().unwrap();
            let result = &shown.stored.result;
            let path = irc::saved(result).unwrap();
            assert_eq!(reopened.xtb_profile(result), irc::Profile::Irc);
            assert_eq!(path.has_frames(), full);
            let export = reopened.xtb_prepare_irc(&shown);
            if !full {
                assert!(export.is_none());
                send(&mut reopened, XtbAction::Ts(Action::PlayIrc));
                assert!(reopened.xtb_irc_preview().is_none());
                continue;
            }
            let export = export.unwrap().unwrap();
            assert_eq!(export.name, "allyl-vinyl-ether-irc.xyz");
            let xyz = std::str::from_utf8(&export.bytes).unwrap();
            let count = shown.frame.numbers.len();
            let lines: Vec<_> = xyz.lines().collect();
            assert_eq!(lines.len(), (count + 2) * 3);
            for (i, lines) in lines.chunks_exact(count + 2).enumerate() {
                assert_eq!(lines[0], count.to_string());
                let s = path.arc_lengths_sqrt_amu_bohr[i];
                let energy = path.trajectory.energies_hartree[i];
                let delta = (energy + 5.) * unit.convert_kcal(KCAL_PER_HARTREE);
                assert_eq!(
                    lines[1],
                    format!(
                        "GFN2-xTB · E = {energy} Eh · s = {s:.6} amu½·bohr · ΔE = {delta:.6} {}",
                        unit.label()
                    )
                );
                let parsed = reshiki::qc_input::parse_xyz(&lines.join("\n")).unwrap();
                let frame = path.frame(i).unwrap();
                assert_eq!(parsed.numbers, frame.numbers);
                assert!(
                    parsed
                        .positions_angstrom
                        .iter()
                        .flatten()
                        .zip(frame.positions_angstrom.iter().flatten())
                        .all(|(a, b)| (a - b).abs() < 1e-6)
                );
            }
        }
    }
}

#[tokio::test]
#[ignore = "Opt-in renderer check: needs a graphics adapter"]
async fn path_controls_offer_irc_animation_and_export_only_with_saved_frames() {
    let ui = card::tests::ViewHarness::new().await;
    let (mut app, arrow) = finished();
    for full in [true, false] {
        reshiki::science::set_keep_full(&mut app.tab.doc, 0, full);
        let mut reopened = reaction_app(
            Document::from_native_file(&app.tab.doc.file_json().unwrap()).unwrap(),
            arrow,
        );
        send(&mut reopened, XtbAction::Palette(palette::Action::Show));
        let snapshot = ui.inspect(reopened.xtb_inspector_palette().unwrap());
        let nodes = &snapshot.semantics.nodes;
        assert!(
            nodes
                .iter()
                .any(|n| n.id == "xtb-path-irc" && n.checked == Some(true))
        );
        assert!(
            nodes
                .iter()
                .any(|n| n.id == "xtb-path-neb" && n.checked == Some(false))
        );
        assert_eq!(nodes.iter().any(|n| n.id == "xtb-animate-irc-play"), full);
        assert_eq!(nodes.iter().any(|n| n.id == "xtb-export-irc"), full);
        assert_eq!(
            nodes.iter().any(|n| n.id == "xtb-irc-export-animation"),
            full
        );
        assert_eq!(
            nodes
                .iter()
                .any(|n| n.id == "xtb-animate-irc-mode" && n.value.as_deref() == Some("Loop")),
            full
        );
        assert_eq!(
            nodes
                .iter()
                .any(|n| n.id == "xtb-animate-irc-speed" && n.value.as_deref() == Some("1×")),
            full
        );
        if full {
            let label = "At the transition state · frame 2 of 3";
            assert!(snapshot.texts.iter().any(|text| text == label));
            let readout = nodes
                .iter()
                .find(|n| n.id == "xtb-animate-irc-play")
                .and_then(|n| n.value.as_deref())
                .unwrap();
            assert!(readout.starts_with(label));
            assert!(readout.contains("frame 2 / 3") && readout.contains("kcal/mol"));
        }
        let action = ui
            .activate(reopened.xtb_inspector_palette().unwrap(), "xtb-path-neb")
            .unwrap();
        let _ = reopened.update(action);
        assert_eq!(
            reopened.xtb_profile(&reopened.xtb_shown().unwrap().stored.result),
            irc::Profile::Neb
        );
    }
}

const CANCELED_PATH: &str = "1 verified step · Search cancelled";

fn partial_path_report(launch: &Launch, source: Option<scheme::run::DrawnSpecies>) -> job::Report {
    let local = connected_report(launch);
    let mut report = Arc::unwrap_or_clone(example_report(launch));
    report.frames[2].positions_angstrom[0][2] += 0.5;
    report.result.endpoints.as_mut().unwrap().product = report.frames[2].hash();
    report.extras.connects = false;

    report
        .extras
        .diagnostics
        .push((view::DISCOVERED_PATH.into(), CANCELED_PATH.into()));
    report.result.status = Status::NotConverged {
        reason: CANCELED_PATH.into(),
    };
    let minima = [
        (&report.frames[1], -5.),
        (&report.frames[2], -5.02),
        (&local.frames[2], -5.01),
    ]
    .map(|(frame, energy)| reshiki_optimize::ts::Minimum {
        positions: job::bohr(&frame.positions_angstrom),
        energy,
    })
    .to_vec();
    report.discovered = Some(job::Discovered {
        minima,
        minimum_gibbs_corrections_hartree: vec![None; 3],
        drawn: source.map(|source| (2, source)).into_iter().collect(),
        order: vec![0, 2, 1],
        edges: vec![job::DiscoveredEdge {
            reactant: 0,
            product: 2,
            report: Arc::new(local),
        }],
        gaps: vec![job::DiscoveredGap {
            reactant: 2,
            product: 1,
            reason: "Search cancelled".into(),
        }],
        diagnostics: vec![],
    });
    report
}

pub(in crate::app::xtb::ts) fn canceled_path_fixture(
    setup: impl FnOnce(&mut App, u64),
) -> (App, u64, Document) {
    use crate::app::xtb::ts::scheme::run::DrawnSpecies;
    let (mut doc, arrow) = card::tests::claisen();
    let atoms = doc.reactions[0].products[0].atoms.clone();
    let copy = reshiki::editing::selection(&doc, &atoms);
    let resting: Vec<_> = reshiki::editing::append_preserving_layout(
        &mut doc,
        &copy,
        reshiki::document::Point::new(0., 240.),
    )
    .into_iter()
    .filter(|&id| doc.atom(id).is_some())
    .collect();
    let source = DrawnSpecies {
        baseline: reshiki::science::baseline(&doc, &resting),
        atoms: resting,
        label: "Resting state".into(),
    };
    let mut app = reaction_app(doc, arrow);
    setup(&mut app, arrow);
    calculate(&mut app, arrow);
    finish_model(&mut app);
    let run = app.tab.xtb.run.as_ref().unwrap();
    let serial = run.serial;
    let launch = run.launch.as_ref().unwrap();
    let report = partial_path_report(launch, Some(source));
    let before = app.tab.doc.clone();
    send(
        &mut app,
        XtbAction::TsEvent(
            serial,
            Event::Progress(Progress::Discovery("Following the path · search 2".into())),
        ),
    );
    assert!(app.status.contains("search 2"));
    send(&mut app, XtbAction::Cancel);
    send(
        &mut app,
        XtbAction::TsEvent(serial, Event::Done(Ok(Arc::new(report)))),
    );
    assert!(app.status.contains(CANCELED_PATH), "{}", app.status);
    (app, arrow, before)
}

#[test]
fn canceled_single_arrow_keeps_the_verified_leg_and_the_drawn_intermediate_in_path() {
    let (mut app, arrow, before) = canceled_path_fixture(|_, _| {});
    assert_eq!(app.tab.doc.atoms, before.atoms);
    assert_eq!(app.tab.doc.arrows, before.arrows);
    assert_eq!(app.tab.doc.graphics, before.graphics);
    assert!(!app.xtb_scheme_selected());
    let card::ArrowResult::Found(result) = app.xtb_ts_card_result(arrow) else {
        panic!("missing arrow result")
    };
    assert!(app.xtb_single_path_for(result));
    let path = app.xtb_path_profile(scheme::PathSource::Single).unwrap();
    assert_eq!(path.states[2].label, "Resting state");
    assert!(!path.steps[0].unresolved && path.steps[1].unresolved);
    assert_eq!(
        app.tab.doc.science.results.len(),
        2,
        "local and arrow evidence"
    );
    send(
        &mut app,
        XtbAction::Ts(Action::PlaceEnergyProfile(Some(arrow))),
    );
    assert_eq!(app.tab.doc.graphics.len(), before.graphics.len() + 1);
    assert_eq!(
        app.tab
            .doc
            .graphics
            .last()
            .unwrap()
            .energy_profile
            .as_deref()
            .unwrap()
            .states,
        path.states
    );
}

#[test]
fn rerunning_a_single_arrow_updates_the_placed_barrier_and_closes_the_gap_in_one_edit() {
    let (mut app, arrow, _) = canceled_path_fixture(|_, _| {});
    assert_eq!(app.xtb_place_profile_label(arrow), "Place energy profile");
    app.xtb_place_energy_profile(Some(arrow));
    let id = app.tab.selected[0];
    let graphic = app.tab.doc.graphics.last_mut().unwrap();
    graphic.origin = graphic.origin.offset(35., 15.);
    let placed = graphic.energy_profile.as_deref_mut().unwrap();
    placed.models = reshiki::graphics::EnergyProfileModels::RowAbove;
    assert!(placed.steps[1].unresolved);
    let old_barrier = placed.states[1].energy_kcal;
    select(&mut app, arrow);
    let before = app.tab.doc.clone();
    send(&mut app, XtbAction::Ts(Action::Calculate(arrow)));
    if app.tab.model_job.is_some() {
        finish_model(&mut app);
    }
    let run = app.tab.xtb.run.as_ref().unwrap();
    let serial = run.serial;
    let launch = run.launch.as_ref().unwrap();
    let mut report = partial_path_report(launch, None);
    let path = report.discovered.as_mut().unwrap();
    let first = &path.edges[0].report;
    let middle = Launch {
        frame: Arc::new(first.frames[2].clone()),
        ..launch.clone()
    };
    let second = connected_report(&middle);
    report.frames[2] = second.frames[2].clone();
    report.result.endpoints.as_mut().unwrap().product = report.frames[2].hash();
    path.minima[1].positions = job::bohr(&report.frames[2].positions_angstrom);
    path.minima[0].energy -= 0.01;
    path.gaps.clear();
    path.edges.push(job::DiscoveredEdge {
        reactant: 2,
        product: 1,
        report: Arc::new(second),
    });
    let summary = "Found an intermediate · path has 2 steps";
    report.result.status = Status::NotConverged {
        reason: summary.into(),
    };
    report.extras.diagnostics.last_mut().unwrap().1 = summary.into();
    send(
        &mut app,
        XtbAction::TsEvent(serial, Event::Done(Ok(Arc::new(report)))),
    );

    let fresh = app.xtb_path_profile(scheme::PathSource::Single).unwrap();
    assert!(fresh.steps.iter().all(|s| !s.unresolved));
    assert!((fresh.states[1].energy_kcal - old_barrier - 0.01 * KCAL_PER_HARTREE).abs() < 1e-8);
    let graphic = app.tab.doc.graphics.last().unwrap();
    let placed = graphic.energy_profile.as_deref().unwrap();
    assert_eq!(graphic.id, id);
    assert_eq!(graphic.origin, before.graphics.last().unwrap().origin);
    assert_eq!(
        placed.models,
        reshiki::graphics::EnergyProfileModels::RowAbove
    );
    assert_eq!(placed.steps[1].unresolved, fresh.steps[1].unresolved);
    assert_eq!(placed.states, fresh.states);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
}

#[test]
fn place_repairs_a_stale_linked_path_figure_and_repeated_place_only_selects_it() {
    let (mut app, arrow, _) = canceled_path_fixture(|_, _| {});
    assert_eq!(app.xtb_place_profile_label(arrow), "Place energy profile");
    app.xtb_place_energy_profile(Some(arrow));
    let id = app.tab.selected[0];
    let graphic = app.tab.doc.graphics.last_mut().unwrap();
    let placed = graphic.energy_profile.as_deref_mut().unwrap();
    let barrier = placed.states[1].energy_kcal;
    placed.states[1].energy_kcal += 2.;
    placed.rotation = [0., 1., 0., 0.];
    let stale = app.tab.doc.clone();
    for target in [Some(arrow), None] {
        app.set_selection(vec![id]);
        for _ in 0..2 {
            app.xtb_place_energy_profile(target);
            assert_eq!(app.tab.doc.graphics.len(), stale.graphics.len());
            assert_eq!(app.tab.selected, [id]);
            let placed = app
                .selected_energy_profile()
                .unwrap()
                .energy_profile
                .as_deref()
                .unwrap();
            assert_eq!(placed.states[1].energy_kcal, barrier);
            assert_eq!(placed.rotation, [0., 1., 0., 0.]);
        }
        let _ = app.update(Message::Undo);
        assert_eq!(app.tab.doc, stale);
    }
}

#[test]
fn undoing_a_rerun_restores_the_earlier_multistep_path() {
    use crate::app::xtb::ts::scheme::run::DrawnSpecies;
    let (mut app, arrow, _) = canceled_path_fixture(|_, _| {});
    let first = app.xtb_ts_card_result(arrow).found().unwrap().clone();
    select(&mut app, arrow);
    assert!(app.xtb_single_path_for(&first));
    // Search the arrow again: a second multistep result through the drawn intermediate.
    let reaction = &app.tab.doc.reactions[0];
    let resting: Vec<_> = app
        .tab
        .doc
        .atoms
        .iter()
        .map(|a| a.id)
        .filter(|id| {
            !reaction
                .reactants
                .iter()
                .chain(&reaction.products)
                .any(|p| p.atoms.contains(id))
        })
        .collect();
    let source = DrawnSpecies {
        baseline: reshiki::science::baseline(&app.tab.doc, &resting),
        atoms: resting,
        label: "Resting state".into(),
    };
    calculate(&mut app, arrow);
    if app.tab.model_job.is_some() {
        finish_model(&mut app);
    }
    let run = app.tab.xtb.run.as_ref().unwrap();
    let serial = run.serial;
    let mut report = partial_path_report(run.launch.as_ref().unwrap(), Some(source));
    // A different product end, so the rerun is a different search.
    report.frames[2].positions_angstrom[0][2] += 0.1;
    report.result.endpoints.as_mut().unwrap().product = report.frames[2].hash();
    send(
        &mut app,
        XtbAction::TsEvent(
            serial,
            Event::Progress(Progress::Discovery("Following the path · search 2".into())),
        ),
    );
    send(&mut app, XtbAction::Cancel);
    send(
        &mut app,
        XtbAction::TsEvent(serial, Event::Done(Ok(Arc::new(report)))),
    );
    assert!(app.status.contains(CANCELED_PATH), "{}", app.status);
    let second = app.xtb_ts_card_result(arrow).found().unwrap().clone();
    assert_ne!(first.transition_state_id(), second.transition_state_id());
    assert!(!app.xtb_single_path_for(&first));
    app.xtb_show_result(&second);
    assert!(app.xtb_single_path_for(&second));
    let _ = app.update(Message::Undo);
    assert!(
        app.xtb_shown()
            .is_some_and(|s| Arc::ptr_eq(&s.stored.result, &first)),
        "{}",
        app.status
    );
    assert!(
        app.xtb_single_path_for(&first),
        "the earlier multistep chart and its verified steps come back"
    );
}

/// A path whose drawing changed is not offered as an animation by Export or
/// Add, and placing it directly says why.
#[test]
fn a_stale_path_is_not_offered_for_animation() {
    let (mut app, _) = finished();
    let offered = |app: &App| {
        (app.xtb_calculated_figures().into_iter())
            .find(|(id, ..)| *id == "add-calc-path-animation")
            .map(|(_, _, message)| message.is_some())
    };
    assert_eq!(offered(&app), Some(true));
    #[cfg(not(target_arch = "wasm32"))]
    assert!(app.xtb_irc_gif_source().is_some());

    let before = app.tab.doc.clone();
    let product = app.tab.doc.reactions[0].products[0].atoms[0];
    app.tab.doc.atom_mut(product).unwrap().charge += 1;
    app.changed(before);
    assert!(app.xtb_shown().unwrap().stale);
    assert_eq!(offered(&app), Some(false));
    #[cfg(not(target_arch = "wasm32"))]
    {
        use crate::app::gif_export::Action as Gif;
        let (animation, _) = app.xtb_export_shortcuts();
        assert!(!matches!(animation, Some(Message::GifExport(Gif::OpenIrc))));
        assert!(app.xtb_irc_gif_source().is_none());
    }
    let graphics = app.tab.doc.graphics.len();
    send(
        &mut app,
        XtbAction::Ts(Action::Animation(super::path_animation::Action::Place)),
    );
    assert_eq!(app.tab.doc.graphics.len(), graphics);
    assert_eq!(
        app.status,
        "The drawing changed after this path was calculated"
    );
}
