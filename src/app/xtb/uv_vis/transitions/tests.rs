//! The chosen state's panel and the states list, on water with three
//! excited states; pictures and the on-model preview on a water result
//! with a small basis.
use super::super::columns;
use super::super::tests::{chart_of, opened, state, states, uv, with_states};
use super::*;
use crate::app::xtb::Action as XtbAction;
use crate::app::xtb::orbitals::tests::{tab_with_orbitals, worker_orbitals};
use crate::app::xtb::palette;
use crate::app::xtb::results::View;
use iced::Task;
use iced::futures::StreamExt;
use reshiki::qcdata::NtoPair;

fn nto(hole: u32, electron: u32, weight: f64, coefficients: Vec<f64>) -> NtoPair {
    let orbital = |index| reshiki::qcdata::OrbitalRef {
        index,
        spin: Some(Spin::Alpha),
        row: None,
    };
    NtoPair {
        hole: orbital(hole),
        electron: orbital(electron),
        weight,
        coefficients,
    }
}

fn result(app: &App) -> Arc<CalcResult> {
    Arc::clone(&app.xtb_shown().unwrap().stored.result)
}

fn edit_result(app: &mut App, edit: impl FnOnce(&mut CalcResult)) {
    let stored = app.tab.doc.science.results.last_mut().unwrap();
    let mut result = (*stored.result).clone();
    edit(&mut result);
    stored.result = Arc::new(result);
}

/// Water's energy result with a small basis and every orbital's
/// coefficients, its three excited states, and S2 with two NTO pairs.
fn shaped() -> App {
    let mut app = tab_with_orbitals(worker_orbitals());
    edit_result(&mut app, |result| {
        let mut excited = states();
        let orbitals = result.orbitals.as_ref().unwrap();
        let row = |r| {
            crate::app::xtb::orbitals::compute::row(orbitals, Spin::Alpha, r)
                .unwrap()
                .1
                .to_vec()
        };
        excited[2].ntos = vec![
            nto(3, 4, 0.82, [row(2), row(4)].concat()),
            nto(2, 5, 0.17, [row(3), row(5)].concat()),
        ];
        result.excited_states = excited;
    });
    let _ = app.update(Message::Xtb(XtbAction::Palette(palette::Action::View(
        View::UvVis,
    ))));
    assert_eq!(app.tab.xtb.palette.view, View::UvVis);
    app
}

/// Run `task` and every task its messages return, as the runtime would.
async fn drain(app: &mut App, task: Task<Message>) {
    let mut queue = vec![task];
    while let Some(task) = queue.pop() {
        let Some(mut stream) = iced_runtime::task::into_stream(task) else {
            continue;
        };
        while let Some(action) = stream.next().await {
            if let iced_runtime::Action::Output(message) = action {
                queue.push(app.update(message));
            }
        }
    }
}

async fn act(app: &mut App, action: Action) {
    let task = app.update(action.into());
    tokio::time::timeout(std::time::Duration::from_secs(600), drain(app, task))
        .await
        .expect("the pictures are built in time");
}

#[test]
fn the_list_holds_every_state_with_its_main_pair_and_greys_weak_ones() {
    let app = opened();
    let rows = &chart_of(&app).rows;
    let cells: Vec<_> = rows
        .iter()
        .map(|r| {
            (
                r.name.as_str(),
                r.nm.as_str(),
                r.ev.as_str(),
                r.f.as_str(),
                r.pair.as_str(),
                r.weak,
            )
        })
        .collect();
    assert_eq!(
        cells,
        [
            ("T1", "191", "6.50", "–", "HOMO→LUMO 98%", true),
            ("S1", "177", "7.00", "0.050", "HOMO→LUMO 95%", false),
            ("S2", "146", "8.50", "0.200", "HOMO−1→LUMO 80%", false),
        ]
    );
    // A state far below the strongest is greyed, not hidden.
    let mut faint = states();
    faint[1].oscillator_strength = Some(0.001);
    let rows = rows_of(&faint);
    assert!(rows[1].weak && !rows[2].weak);
    assert_eq!(rows.len(), 3);
}

#[test]
fn list_columns_fit_their_widest_value_in_this_platforms_font() {
    let mut wide = states();
    wide[2].energy_ev = 10.25;
    wide[2].oscillator_strength = Some(1.2e-4);
    let rows = rows_of(&wide);
    let widths = widths(&rows);
    let width = crate::app::workspace::text_width;
    for row in &rows {
        for (k, value) in [&row.name, &row.nm, &row.ev, &row.f]
            .into_iter()
            .enumerate()
        {
            assert!(
                width(value, LIST_SIZE) <= widths[k],
                "{value} in {widths:?}"
            );
        }
    }
    assert!(width("State", HEADER_SIZE) <= widths[0]);
}

fn rows_of(states: &[ExcitedState]) -> Vec<Row> {
    let app = opened();
    super::rows(states, &columns(&result(&app)))
}

#[test]
fn the_list_and_the_plot_choose_the_same_state() {
    let mut app = opened();
    // A stick click chooses its state and brings it into view in the list.
    uv(&mut app, Action::Pick(2));
    assert_eq!(app.tab.xtb.uv_vis.selected, Some(2));
    let chart = chart_of(&app);
    assert_eq!(chart.states.iter().position(|&s| s == 2), Some(1));
    // A list click chooses a state the plot draws no stick for.
    uv(&mut app, Action::Select(0));
    assert_eq!(app.tab.xtb.uv_vis.selected, Some(0));
    assert!(app.status.starts_with("T1 · 6.50 eV"), "{}", app.status);
    let _ = app.view();
}

#[test]
fn the_ladder_draws_the_pairs_levels_with_the_frontier_and_one_arrow_each() {
    let app = opened();
    let result = result(&app);
    let ladders = ladders(&result.excited_states[2], &columns(&result));
    let [ladder] = ladders.as_slice() else {
        panic!("one closed-shell ladder: {ladders:?}");
    };
    assert_eq!(ladder.label, "");
    let names: Vec<_> = ladder.levels.iter().map(|l| l.1.as_str()).collect();
    assert_eq!(names, ["H−1", "H", "L", "L+1"]);
    let occupied: Vec<_> = ladder.levels.iter().map(|l| l.2).collect();
    assert_eq!(occupied, [true, true, false, false]);
    // HOMO−1 → LUMO 80% and HOMO → LUMO+1 15%; the 1% pair is left out.
    assert_eq!(ladder.arrows, [(0, 2, 0.8), (1, 3, 0.15)]);
    assert!(
        ladder
            .levels
            .iter()
            .all(|l| l.3 || l.1 == "H" || l.1 == "L")
    );
    assert_eq!(short("MO 7"), "7");
    assert_eq!(short("β LUMO+1"), "L+1");
}

#[test]
fn an_open_shell_draws_its_alpha_and_beta_pairs_side_by_side() {
    use reshiki::qcdata::{Beta, OrbitalSet, Orbitals};
    let set = |occupied: usize| OrbitalSet {
        energies_hartree: vec![-0.8, -0.5, -0.4, 0.1, 0.3],
        occupations: (0..5).map(|i| if i < occupied { 1. } else { 0. }).collect(),
        symmetries: vec![],
        rows: vec![],
        coefficients: vec![],
    };
    let orbitals = Orbitals {
        basis: None,
        core_electrons: vec![],
        alpha: set(3),
        beta: Beta::Unrestricted(set(2)),
    };
    let columns = reshiki::orbital_levels::columns(&orbitals);
    let mut state = super::super::tests::state(1, 2, 4.0, Some(0.1), &[(2, 3, 0.6), (1, 2, 0.35)]);
    state.configurations[0].from.spin = Some(Spin::Alpha);
    state.configurations[0].to.spin = Some(Spin::Alpha);
    state.configurations[1].from.spin = Some(Spin::Beta);
    state.configurations[1].to.spin = Some(Spin::Beta);
    let ladders = ladders(&state, &columns);
    let labels: Vec<_> = ladders.iter().map(|l| l.label.as_str()).collect();
    assert_eq!(labels, ["α", "β"]);
    assert_eq!(ladders[0].arrows.len(), 1);
    assert_eq!(ladders[1].arrows.len(), 1);
    assert_eq!(ladders[1].arrows[0].2, 0.35);
}

#[test]
fn ntos_lead_when_no_orbital_pair_reaches_seventy_percent() {
    let mut state = states().remove(2);
    assert!(!nto_first(&state), "no NTOs");
    state.ntos = vec![
        nto(7, 8, 0.7, vec![]),
        nto(6, 9, 0.3, vec![]),
        nto(5, 10, 0.01, vec![]),
    ];
    // HOMO−1 → LUMO is 80%: the orbital pair reads well first.
    assert!(!nto_first(&state));
    state.configurations[0].weight = Some(0.52);
    assert!(nto_first(&state));
    // Tiny NTO pairs are left out, strongest first.
    let shown: Vec<_> = ntos(&state).iter().map(|(i, ..)| *i).collect();
    assert_eq!(shown, [0, 1]);
    // An open shell's spin-resolved n can exceed 1: shares stay fractions.
    state.ntos = vec![nto(3, 4, 1.333, vec![]), nto(2, 5, 0.2, vec![])];
    let shares: Vec<_> = ntos(&state).iter().map(|(.., share)| *share).collect();
    assert!((shares[0] - 1.333 / 1.533).abs() < 1e-9, "{shares:?}");
    assert!(shares.iter().all(|s| *s <= 1.) && (shares.iter().sum::<f64>() - 1.).abs() < 1e-9);
}

#[test]
fn a_companion_matched_only_by_name_says_so() {
    // CO₂ S1 and S6 print the same NTO weights: their files cannot be told
    // apart, so pictures from a companion carry a note.
    let mut states = states();
    let pair = |w| nto(7, 8, w, vec![0.5, 0.5]);
    states[1].ntos = vec![pair(0.99843734)];
    states[2].ntos = vec![pair(0.998431)];
    assert_eq!(
        nto_twin_note(&states, 1).as_deref(),
        Some("Matched by file name only · S1 and S2 have the same NTO weights")
    );
    // Different weights, or no pictures from a file, need no note.
    states[2].ntos = vec![pair(0.9)];
    assert_eq!(nto_twin_note(&states, 1), None);
    states[2].ntos = vec![pair(0.99843734)];
    states[1].ntos[0].coefficients.clear();
    assert_eq!(nto_twin_note(&states, 1), None);

    // A threshold can print one pair for one state and two for the other
    // (CO₂ at NTOThresh 0.4958: S2 prints 0.50414834, S6 prints 0.50413952
    // and a second pair): the pairs both printed still match.
    states[1].ntos = vec![nto(10, 11, 0.50414834, vec![0.5, 0.5])];
    states[2].ntos = vec![nto(10, 11, 0.50413952, vec![]), nto(9, 12, 0.49584, vec![])];
    assert_eq!(
        nto_twin_note(&states, 1).as_deref(),
        Some("Matched by file name only · S1 and S2 have the same NTO weights")
    );
    // A state without NTO pairs matches nothing.
    states[2].ntos.clear();
    assert_eq!(nto_twin_note(&states, 1), None);
}

#[test]
fn notes_say_how_to_get_ntos_and_their_pictures() {
    let mut app = opened();
    edit_result(&mut app, |r| r.provenance.program = "ORCA".into());
    uv(&mut app, Action::Select(2));
    let result = result(&app);
    let mut state = result.excited_states[2].clone();
    let notes = |app: &App, state: &ExcitedState, mode| {
        app.xtb_uv_notes(&result, 2, state, mode, String::new())
    };
    assert_eq!(
        notes(&app, &state, Pictures::None),
        ["Transition orbitals not in this file"]
    );
    // NTO blocks without a printed pair: the threshold, not a missing option.
    state.has_nto = true;
    assert_eq!(
        notes(&app, &state, Pictures::None),
        ["No NTO pair above the print threshold."]
    );
    state.ntos = vec![nto(3, 4, 0.9, vec![])];
    assert_eq!(
        notes(&app, &state, Pictures::Drawn),
        [
            "Click a picture to see it large on the model.",
            "For NTO pictures, convert .s2.nto to .s2.molden with orca_2mkl and open again."
        ]
    );
    // Without orbital shapes there is nothing to convert for.
    assert!(notes(&app, &state, Pictures::None).is_empty());
}

#[tokio::test]
async fn pictures_are_built_off_the_ui_thread_and_kept_per_orbital() {
    let mut app = shaped();
    act(&mut app, Action::Select(2)).await;
    let result = result(&app);
    let pictures = &app.tab.xtb.uv_vis.pictures;
    // HOMO−1, LUMO, HOMO, LUMO+1, then both NTO pairs' hole and electron.
    let ends: Vec<_> = pictures.wanted_keys().into_iter().map(|(e, _)| e).collect();
    assert_eq!(
        ends,
        [
            End::Mo(Spin::Alpha, 2),
            End::Mo(Spin::Alpha, 4),
            End::Mo(Spin::Alpha, 3),
            End::Mo(Spin::Alpha, 5),
            End::Nto(0, false),
            End::Nto(0, true),
            End::Nto(1, false),
            End::Nto(1, true),
        ]
    );
    for end in &ends {
        assert!(pictures.thumbnail(&result, 2, *end).is_some(), "{end:?}");
    }
    assert_eq!(pictures.building(), None);
    // An NTO with the same coefficients as an orbital shares its mesh and picture.
    let key = |end| pictures.key(&result, 2, end).unwrap().to_owned();
    assert_eq!(key(End::Nto(0, false)), key(End::Mo(Spin::Alpha, 2)));
    assert_eq!(pictures.picture_count(), 4);

    // Another state needs only HOMO and LUMO, which are kept: nothing is built.
    let task = app.update(Action::Select(1).into());
    assert_eq!(app.tab.xtb.uv_vis.pictures.building(), None);
    drain(&mut app, task).await;
    assert_eq!(app.tab.xtb.uv_vis.pictures.picture_count(), 4);
    let pictures = &app.tab.xtb.uv_vis.pictures;
    assert!(
        pictures
            .thumbnail(&result, 1, End::Mo(Spin::Alpha, 3))
            .is_some()
    );
    // The panel draws them without new work.
    let _ = app.view();
    assert_eq!(app.tab.xtb.uv_vis.pictures.building(), None);
}

#[tokio::test]
async fn a_picture_shows_large_on_the_model_without_leaving_the_tab() {
    let mut app = shaped();
    act(&mut app, Action::Select(2)).await;
    assert!(app.xtb_uv_preview().is_none());
    let homo = End::Mo(Spin::Alpha, 3);
    act(&mut app, Action::Show(homo)).await;
    assert_eq!(app.tab.xtb.palette.view, View::UvVis);
    let result = result(&app);
    let key = app
        .tab
        .xtb
        .uv_vis
        .pictures
        .key(&result, 2, homo)
        .unwrap()
        .to_owned();
    let preview = app.xtb_uv_preview().expect("the model shows the orbital");
    assert!(
        preview
            .models
            .iter()
            .any(|m| m.surface.as_ref().is_some_and(|f| f.orbital.result == key))
    );
    // The drawing itself is untouched.
    assert!(app.tab.doc.models.iter().all(|m| m.surface.is_none()));
    assert!(
        app.xtb_uv_notes(
            &result,
            2,
            &result.excited_states[2],
            Pictures::Drawn,
            String::new()
        )[0]
        .starts_with("On the model")
    );

    // Clicking it again hides it; another tab or state drops it.
    act(&mut app, Action::Show(homo)).await;
    assert!(app.xtb_uv_preview().is_none());
    act(&mut app, Action::Show(End::Nto(0, true))).await;
    assert!(app.xtb_uv_preview().is_some());
    let _ = app.update(Message::Xtb(XtbAction::Palette(palette::Action::View(
        View::Summary,
    ))));
    assert!(app.xtb_uv_preview().is_none());
    let _ = app.update(Message::Xtb(XtbAction::Palette(palette::Action::View(
        View::UvVis,
    ))));
    assert!(app.xtb_uv_preview().is_some());
    act(&mut app, Action::Select(1)).await;
    assert!(app.xtb_uv_preview().is_none());
}

#[tokio::test]
async fn the_model_follows_a_new_isovalue_and_replies_go_to_their_drawing() {
    let mut app = shaped();
    act(&mut app, Action::Select(2)).await;
    let homo = End::Mo(Spin::Alpha, 3);
    act(&mut app, Action::Show(homo)).await;
    let result = result(&app);
    let shown_key = |app: &App| {
        app.xtb_uv_preview()
            .and_then(|doc| doc.models.iter().find_map(|m| m.surface.clone()))
            .map(|figure| figure.orbital.result)
    };
    let before = shown_key(&app).unwrap();
    let task = app.update(Message::Xtb(XtbAction::Orbitals(
        crate::app::xtb::orbitals::Action::Preset(0.02),
    )));
    drain(&mut app, task).await;
    let key = app
        .tab
        .xtb
        .uv_vis
        .pictures
        .key(&result, 2, homo)
        .unwrap()
        .to_owned();
    assert_ne!(key, before);
    assert_eq!(shown_key(&app), Some(key));

    // Mesh and picture replies belong to the drawing that asked for them.
    use crate::app::results::{Owner, async_result};
    for action in [
        Action::Surface("k".into(), Err("x".into())),
        Action::Drawn(Err("x".into())),
    ] {
        assert_eq!(async_result(&action.into()), Some(Owner::Document));
    }
}

/// Each rendered accessible control's bounds, by ID.
async fn bounds(app: &App, size: iced::Size) -> Vec<(String, iced::Rectangle)> {
    use iced::advanced::{renderer::Headless, widget::operation::black_box};
    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .unwrap();
    let mut ui =
        iced_runtime::UserInterface::build(app.view(), size, Default::default(), &mut renderer);
    let mut controls = reshiki::accessibility::Collect::new(iced::Rectangle::with_size(size));
    ui.operate(&renderer, &mut black_box(&mut controls));
    controls
        .snapshot()
        .nodes
        .iter()
        .filter(|n| n.id.starts_with("xtb-uv-"))
        .filter_map(|n| Some((n.id.clone(), n.visible_bounds?)))
        .collect()
}

#[tokio::test]
async fn the_panel_fits_the_inspector_and_the_dock() {
    let mut app = shaped();
    act(&mut app, Action::Select(2)).await;
    // Tall enough for the inspector's page to show the list unscrolled.
    let size = iced::Size::new(1440., 1600.);
    let _ = app.update(Message::WindowSize(size));
    for inspector in [true, false] {
        app.xtb.dock.inspector = inspector;
        if inspector {
            app.inspector_open = true;
            app.inspector_tab = crate::app::InspectorTab::Predict;
            app.xtb.page = crate::app::xtb::Page::Xtb;
            app.resize_inspector(crate::app::workspace::INSPECTOR_WIDTH);
        }
        let controls = bounds(&app, size).await;
        let find = |id: &str| {
            controls
                .iter()
                .find(|(i, _)| i == id)
                .unwrap_or_else(|| panic!("{inspector}: no {id} in {controls:?}"))
                .1
        };
        let rows: Vec<_> = (0..3).map(|i| find(&format!("xtb-uv-state-{i}"))).collect();
        let picture = find("xtb-uv-picture-Alpha-2");
        let lumo = find("xtb-uv-picture-Alpha-4");
        // Pictures keep their size beside each other, inside the list's width.
        assert_eq!((picture.width, picture.height), (PICTURE, PICTURE));
        assert!(lumo.x > picture.x + PICTURE && (lumo.y - picture.y).abs() < 1.);
        for row in &rows {
            assert!(row.x + row.width <= size.width, "{inspector}: {row:?}");
            assert!(lumo.x + lumo.width <= row.x + row.width + 1., "{inspector}");
        }
        if inspector {
            let left = size.width - crate::app::workspace::INSPECTOR_WIDTH;
            assert!(rows.iter().all(|r| r.x >= left), "{rows:?}");
        }
        // The fixed columns leave the main pair most of a row.
        let widths = chart_of(&app).widths;
        let fixed: f32 = widths.iter().sum::<f32>() + 4. * LIST_SPACING + 8.;
        assert!(
            fixed <= rows[0].width * 0.6,
            "{inspector}: {fixed} of {}",
            rows[0].width
        );
    }
}

/// Renders the UV-Vis tab for an output on disk, in the 320 pt inspector
/// and in the bottom dock, to PNG files: `RESHIKI_UV_ORCA` names the
/// output, `RESHIKI_UV_STATE` the state's position (else the strongest),
/// `RESHIKI_UV_SHOW` an orbital row to show on the model, and
/// `RESHIKI_UV_EVIDENCE` the folder.
#[tokio::test]
#[ignore = "Opt-in evidence renders of a real output"]
async fn manual_transitions_evidence() {
    use iced::advanced::renderer::Headless;
    let path = std::path::PathBuf::from(std::env::var("RESHIKI_UV_ORCA").unwrap());
    let out = std::path::PathBuf::from(std::env::var("RESHIKI_UV_EVIDENCE").unwrap());
    std::fs::create_dir_all(&out).unwrap();
    let (mut app, _) = App::new();
    let opened = crate::app::files::read(path).await;
    let task = app.update(Message::FilePrepared(opened));
    drain(&mut app, task).await;
    crate::app::files::tests::import_chosen(&mut app, true).await;
    assert!(!app.error, "{}", app.status);
    let result = Arc::clone(&app.tab.doc.science.results.last().unwrap().result);
    app.xtb_show_result(&result);
    let task = app.update(Message::Xtb(XtbAction::Palette(palette::Action::View(
        View::UvVis,
    ))));
    drain(&mut app, task).await;
    let state = std::env::var("RESHIKI_UV_STATE").map_or_else(
        |_| {
            (0..result.excited_states.len())
                .max_by(|&a, &b| {
                    let f = |i: usize| result.excited_states[i].oscillator_strength.unwrap_or(0.);
                    f(a).total_cmp(&f(b))
                })
                .unwrap()
        },
        |s| s.parse().unwrap(),
    );
    act(&mut app, Action::Pick(state)).await;
    if let Ok(row) = std::env::var("RESHIKI_UV_SHOW") {
        act(
            &mut app,
            Action::Show(End::Mo(Spin::Alpha, row.parse().unwrap())),
        )
        .await;
    }
    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .unwrap();
    // The inspector page is tall; the dock keeps the default window.
    for (name, inspector, size) in [
        ("inspector", true, iced::Size::new(1280., 1500.)),
        ("dock", false, iced::Size::new(1440., 900.)),
        // A 1280 px window at 150%.
        ("dock-narrow", false, iced::Size::new(853., 900.)),
    ] {
        let _ = app.update(Message::WindowSize(size));
        app.xtb.dock.inspector = inspector;
        if inspector {
            app.inspector_open = true;
            app.inspector_tab = crate::app::InspectorTab::Predict;
            app.xtb.page = crate::app::xtb::Page::Xtb;
            app.resize_inspector(crate::app::workspace::INSPECTOR_WIDTH);
        }
        crate::app::workspace::layout_snapshots::snapshot(
            &mut app,
            &mut renderer,
            size,
            &out.join(format!("{name}.png")),
        );
    }
    println!("{} · {}", app.status, out.display());
}

/// Every rendered text with its bounds.
async fn texts(app: &App, size: iced::Size) -> Vec<(String, iced::Rectangle)> {
    use iced::advanced::{
        renderer::Headless,
        widget::{Id, Operation},
    };
    #[derive(Default)]
    struct Texts(Vec<(String, iced::Rectangle)>);
    impl Operation for Texts {
        fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
            operate(self);
        }
        fn text(&mut self, _: Option<&Id>, bounds: iced::Rectangle, value: &str) {
            self.0.push((value.to_owned(), bounds));
        }
    }
    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .unwrap();
    let mut ui =
        iced_runtime::UserInterface::build(app.view(), size, Default::default(), &mut renderer);
    let mut texts = Texts::default();
    ui.operate(&renderer, &mut texts);
    texts.0
}

/// A 1280 px window at 150% (853 pt) and at 100%, docked at the bottom, and
/// the narrowest inspector: pictures keep their size, the pairs keep their
/// weights, and the list keeps its main pair on one header line.
#[tokio::test]
async fn narrow_windows_keep_pictures_weights_and_the_main_pair() {
    let mut app = shaped();
    act(&mut app, Action::Select(2)).await;
    for (width, inspector) in [(853., false), (1280., false), (1440., true)] {
        let size = iced::Size::new(width, 1600.);
        let _ = app.update(Message::WindowSize(size));
        app.xtb.dock.inspector = inspector;
        if inspector {
            app.inspector_open = true;
            app.inspector_tab = crate::app::InspectorTab::Predict;
            app.xtb.page = crate::app::xtb::Page::Xtb;
            app.resize_inspector(260.);
        }
        let case = format!("{width} pt, inspector {inspector}");
        let controls = bounds(&app, size).await;
        let find = |id: &str| {
            controls
                .iter()
                .find(|(i, _)| i == id)
                .unwrap_or_else(|| panic!("{case}: no {id}"))
                .1
        };
        for id in ["xtb-uv-picture-Alpha-2", "xtb-uv-picture-Alpha-4"] {
            let picture = find(id);
            assert_eq!(
                (picture.width, picture.height),
                (PICTURE, PICTURE),
                "{case}: {id}"
            );
        }
        let texts = texts(&app, size).await;
        let text = |value: &str| {
            texts
                .iter()
                .find(|(t, _)| t == value)
                .unwrap_or_else(|| panic!("{case}: no text {value:?}"))
                .1
        };
        // The pair's label keeps room for its words and weight.
        let label = text("HOMO−1 → LUMO · 80%");
        assert!(label.width >= 60., "{case}: {label:?}");
        // The header stays on one line; the main pair column keeps room.
        let header = text("Main pair");
        assert!(header.height <= 16., "{case}: {header:?}");
        let pair = text("HOMO−1→LUMO 80%");
        assert!(pair.width >= 60., "{case}: {pair:?}");
    }
}

#[test]
fn the_plot_note_drops_trailing_parts_to_stay_on_one_line() {
    use super::super::view::fit;
    let summary = "S7 · 10.30 eV · 120 nm · f 0.311 · HOMO→LUMO+3 79%";
    assert_eq!(fit(summary, 1000.), summary);
    let width = crate::app::workspace::text_width("S7 · 10.30 eV · 120 nm", 10.) + 1.;
    assert_eq!(fit(summary, width), "S7 · 10.30 eV · 120 nm");
    // The state's name always stays.
    assert_eq!(fit(summary, 1.), "S7");
}

/// Run `task`'s widget operations on a fresh headless UI of `app`, then the
/// rendered controls' visible and laid-out bounds, by ID.
async fn operated(
    app: &App,
    task: Task<Message>,
    size: iced::Size,
) -> Vec<(String, Option<iced::Rectangle>, iced::Rectangle)> {
    use iced::advanced::renderer::Headless;
    use iced::advanced::widget::operation::{Operation, Outcome, black_box};
    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .unwrap();
    let mut ui =
        iced_runtime::UserInterface::build(app.view(), size, Default::default(), &mut renderer);
    if let Some(mut stream) = iced_runtime::task::into_stream(task) {
        while let Some(action) = stream.next().await {
            if let iced_runtime::Action::Widget(operation) = action {
                let mut operation: Box<dyn Operation> = operation;
                loop {
                    ui.operate(&renderer, operation.as_mut());
                    match operation.finish() {
                        Outcome::Chain(next) => operation = next,
                        _ => break,
                    }
                }
            }
        }
    }
    let mut controls = reshiki::accessibility::Collect::new(iced::Rectangle::with_size(size));
    ui.operate(&renderer, &mut black_box(&mut controls));
    controls
        .snapshot()
        .nodes
        .iter()
        .map(|n| (n.id.clone(), n.visible_bounds, n.bounds))
        .collect()
}

#[tokio::test]
async fn a_stick_click_scrolls_its_row_into_view_however_rows_wrap() {
    let mut app = opened();
    // Ten states whose main pair wraps in the narrowest inspector, then ten
    // with no printed pair on one line: rows of mixed heights.
    let many: Vec<_> = (0..20_u32)
        .map(|i| {
            let pair: &[(u32, u32, f64)] = if i < 10 { &[(2, 5, 0.9)] } else { &[] };
            state(i + 1, 1, 4. + f64::from(i) * 0.2, Some(0.05), pair)
        })
        .collect();
    with_states(&mut app, many, "CAM-B3LYP");
    let size = iced::Size::new(1280., 1600.);
    let _ = app.update(Message::WindowSize(size));
    app.inspector_open = true;
    app.inspector_tab = crate::app::InspectorTab::Predict;
    app.xtb.page = crate::app::xtb::Page::Xtb;
    app.resize_inspector(260.);
    for target in [10, 12, 14, 17] {
        let task = app.update(Action::Pick(target).into());
        let controls = operated(&app, task, size).await;
        let id = format!("xtb-uv-state-{target}");
        let (_, visible, bounds) = controls
            .iter()
            .find(|(i, ..)| *i == id)
            .unwrap_or_else(|| panic!("no {id}"));
        let visible = visible.unwrap_or_else(|| panic!("{id} is off screen"));
        assert!(
            visible.height >= bounds.height - 0.5,
            "{id} is cut: {visible:?} of {bounds:?}"
        );
    }
}

#[tokio::test]
async fn an_orbital_without_coefficients_is_named_not_pictured() {
    // A light save keeps only some rows: LUMO+1 has none.
    let mut app = shaped();
    edit_result(&mut app, |result| {
        let orbitals = result.orbitals.as_mut().unwrap();
        let n = orbitals.alpha.coefficients.len() / orbitals.alpha.rows.len();
        orbitals.alpha.rows.truncate(5);
        orbitals.alpha.coefficients.truncate(5 * n);
    });
    act(&mut app, Action::Select(2)).await;
    let result = result(&app);
    let pictures = &app.tab.xtb.uv_vis.pictures;
    let lumo1 = End::Mo(Spin::Alpha, 5);
    assert!(pictures.key(&result, 2, lumo1).is_none());
    assert_eq!(pictures.building(), None);
    let size = iced::Size::new(1440., 1600.);
    let _ = app.update(Message::WindowSize(size));
    let controls = bounds(&app, size).await;
    // HOMO−1 is pictured; LUMO+1 is its name, with nothing to click.
    assert!(
        controls
            .iter()
            .any(|(id, _)| id == "xtb-uv-picture-Alpha-2")
    );
    assert!(
        !controls
            .iter()
            .any(|(id, _)| id == "xtb-uv-picture-Alpha-5")
    );
    assert!(texts(&app, size).await.iter().any(|(t, _)| t == "LUMO+1"));
}
