//! The UV-Vis tab on a water result given excited states by hand.
use super::super::tests::{MOVED, START, event, optfreq, send, water};
use super::super::{Action as XtbAction, CalcTask, palette, run};
use super::*;
use crate::app::figure_export::Kind;
use iced::futures::StreamExt;
use iced::{Rectangle, Size};
use reshiki::qcdata::{Beta, OrbitalSet, Orbitals};

pub(super) fn uv(app: &mut App, action: Action) {
    send(app, XtbAction::UvVis(action));
}

pub(super) fn state(
    index: u32,
    multiplicity: u32,
    energy_ev: f64,
    f: Option<f64>,
    pairs: &[(u32, u32, f64)],
) -> ExcitedState {
    ExcitedState {
        index,
        label: None,
        multiplicity: Some(multiplicity),
        energy_ev,
        wavelength_nm: Some(HC_EV_NM / energy_ev),
        oscillator_strength: f,
        transition_dipole_e_bohr: None,
        rotatory_strength_1e40_cgs: None,
        rotatory_strength_velocity_1e40_cgs: None,
        configurations: pairs
            .iter()
            .map(|&(from, to, weight)| ExcitationConfiguration {
                from: OrbitalRef {
                    index: from,
                    spin: None,
                    row: None,
                },
                to: OrbitalRef {
                    index: to,
                    spin: None,
                    row: None,
                },
                direction: ExcitationDirection::Excitation,
                coefficient: None,
                weight: Some(weight),
            })
            .collect(),
        has_nto: false,
        ntos: Vec::new(),
    }
}

/// T1 (dark), S1 (HOMO→LUMO) and S2 (HOMO−1→LUMO with a minor pair) on
/// water's four occupied and two virtual levels.
pub(super) fn states() -> Vec<ExcitedState> {
    vec![
        state(1, 3, 6.5, None, &[(3, 4, 0.98)]),
        state(1, 1, 7.0, Some(0.05), &[(3, 4, 0.95)]),
        state(
            2,
            1,
            8.5,
            Some(0.2),
            &[(2, 4, 0.8), (3, 5, 0.15), (1, 5, 0.01)],
        ),
    ]
}

pub(super) fn with_states(app: &mut App, excited: Vec<ExcitedState>, method: &str) {
    let stored = app.tab.doc.science.results.last_mut().unwrap();
    let mut result = (*stored.result).clone();
    result.excited_states = excited;
    result.provenance.method = Some(method.into());
    result.orbitals = Some(Orbitals {
        basis: None,
        core_electrons: vec![],
        alpha: OrbitalSet {
            energies_hartree: vec![-1.2, -0.7, -0.5, -0.4, 0.1, 0.2],
            occupations: vec![2., 2., 2., 2., 0., 0.],
            symmetries: vec![],
            rows: vec![],
            coefficients: vec![],
        },
        beta: Beta::Restricted,
    });
    stored.result = Arc::new(result);
}

/// Water with three excited states, its UV-Vis tab open.
pub(super) fn opened() -> App {
    let (mut app, _) = water(CalcTask::OptFreq);
    event(
        &mut app,
        run::Event::Done(Ok(Arc::new(optfreq(&START, &MOVED)))),
    );
    with_states(&mut app, states(), "CAM-B3LYP");
    app.tab.path = Some("water.rsk".into());
    send(
        &mut app,
        XtbAction::Palette(palette::Action::View(View::UvVis)),
    );
    assert_eq!(app.tab.xtb.palette.view, View::UvVis, "{}", app.status);
    app
}

pub(super) fn chart_of(app: &App) -> Arc<Chart> {
    let shown = app.xtb_shown().unwrap();
    app.xtb_uv_chart(&shown.stored.result)
}

#[tokio::test]
#[ignore = "Opt-in renderer check for the UV–vis axes tooltip and accessible name"]
async fn axes_are_described_on_hover_and_to_screen_readers() {
    use crate::app::drawing_polish_qa::Ui;
    use crate::appearance::Mode;

    let mut missing = Vec::new();
    for size in [Size::new(1280., 820.), Size::new(1024., 700.)] {
        for (theme, mode) in [("light", Mode::Light), ("dark", Mode::Dark)] {
            let mut app = opened();
            app.recovered.clear();
            app.appearance.mode = mode;
            app.xtb.dock.inspector = false;
            let _ = app.update(Message::WindowSize(size));
            if app.tab.xtb.palette.collapsed {
                send(&mut app, XtbAction::Palette(palette::Action::Collapse));
            }
            let mut ui = Ui::new(size, false).await;
            let plot = ui
                .semantics(&app)
                .nodes
                .into_iter()
                .find(|node| node.id == "xtb-uv-plot")
                .expect("UV–vis chart in the results dock");
            assert_eq!(plot.role, reshiki::accessibility::Role::Image);
            assert!(plot.name.contains("oscillator strength (right axis)"));
            assert!(plot.name.contains("molar absorptivity (left axis)"));
            assert!(!ui.capture(&app, None));

            ui.move_pointer(
                &mut app,
                plot.visible_bounds.expect("visible chart").center(),
            );
            tokio::time::sleep(std::time::Duration::from_millis(550)).await;
            let path = std::env::var_os("RESHIKI_DRAWING_QA_DIR").map(|dir| {
                std::path::PathBuf::from(dir).join(format!("uv-axes-{theme}-{}.png", size.width))
            });
            if !ui.capture(&app, path.as_deref()) {
                missing.push((size, theme));
            }
        }
    }
    assert!(
        missing.is_empty(),
        "UV–vis axes tooltip missing at {missing:?}"
    );
}

#[test]
fn the_tab_plots_epsilon_on_the_left_and_strengths_on_the_right() {
    let mut app = opened();
    let result = Arc::clone(&app.xtb_shown().unwrap().stored.result);
    assert!(View::available(&result).contains(&View::UvVis));
    let chart = chart_of(&app);
    // The dark triplet has no stick; the singlets keep their state positions.
    assert_eq!(chart.states, [1, 2]);
    assert_eq!(chart.figure.bands, [[7.0, 0.05], [8.5, 0.2]]);
    let plot = &chart.plot;
    assert_eq!(plot.x_title(), "Wavelength (nm)");
    assert!(plot.lo < HC_EV_NM / 8.5 && HC_EV_NM / 7.0 < plot.hi);
    assert_eq!(plot.sticks.len(), 2);
    // Both axes start at zero and reach past their largest value.
    let top = plot.curve.iter().map(|p| p[1]).fold(0., f64::max);
    // f 0.2 with a 0.4 eV Gaussian peaks near 8 × 10³ M⁻¹ cm⁻¹.
    assert!((7_000. ..9_000.).contains(&top), "{top}");
    assert_eq!(plot.eps_power, 3);
    assert_eq!(plot.eps_title(), "ε (10³ M⁻¹ cm⁻¹)");
    assert_eq!(plot.eps.ticks[0], 0.);
    assert!(plot.eps_fraction(top) <= 1. && plot.eps_fraction(top) > 0.7);
    assert!(plot.f.max >= 0.2 && plot.f.max <= 0.25, "{:?}", plot.f);
    assert!(plot.f_fraction(0.2) > 0.75);

    uv(&mut app, Action::Energy(true));
    let energy = chart_of(&app);
    assert_eq!(energy.plot.x_title(), "Energy (eV)");
    assert!(energy.plot.lo < 7.0 && 8.5 < energy.plot.hi);
    let xs: Vec<_> = energy.plot.sticks.iter().map(|s| s.0).collect();
    assert_eq!(xs, [7.0, 8.5]);

    uv(&mut app, Action::Shape(LineShape::Lorentzian));
    uv(&mut app, Action::Width(0.2));
    let narrow = chart_of(&app);
    assert_eq!(narrow.figure.shape, LineShape::Lorentzian);
    assert_eq!(narrow.figure.width_ev, f64::from(0.2_f32));
    assert!(!Arc::ptr_eq(&narrow, &energy), "settings rebuild the chart");
    assert!(
        Arc::ptr_eq(&narrow, &chart_of(&app)),
        "an unchanged chart is cached"
    );
}

#[tokio::test]
#[ignore = "Opt-in renderer check for the Place spectrum outline"]
async fn place_spectrum_has_a_border_without_a_filled_background() {
    use crate::app::drawing_polish_qa::Ui;
    use crate::appearance::Mode;
    use iced::advanced::widget::operation::scrollable::{AbsoluteOffset, scroll_to};
    use reshiki::canvas_theme::CanvasTheme;

    let scratch = tempfile::tempdir().unwrap();
    let directory = std::env::var_os("RESHIKI_PLACE_BUTTON_REVIEW_QA")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| scratch.path().to_owned());
    std::fs::create_dir_all(&directory).unwrap();
    let mut failures = Vec::new();
    for size in [Size::new(1280., 820.), Size::new(1024., 700.)] {
        for (theme, mode, canvas) in [
            ("light", Mode::Light, CanvasTheme::Light),
            ("dark", Mode::Dark, CanvasTheme::Dark),
        ] {
            let mut app = opened();
            app.recovered.clear();
            app.appearance.mode = mode;
            app.tab.doc.canvas_theme = canvas;
            reshiki::atom_labels::refresh::refresh_hydrogens(&Default::default(), &mut app.tab.doc);
            app.xtb.dock.inspector = false;
            let _ = app.update(Message::WindowSize(size));
            let mut ui = Ui::new(size, false).await;
            // Dock after resizing, which closes an open inspector at compact widths.
            ui.activate(&mut app, "xtb-results-dock");
            assert!(app.xtb.dock.inspector && app.inspector_open);
            assert_eq!(app.inspector_tab, crate::app::InspectorTab::Predict);
            let scroll_to_control = |ui: &mut Ui, id| {
                let snapshot = ui.semantics(&app);
                let node = snapshot
                    .nodes
                    .iter()
                    .find(|node| node.id == id)
                    .unwrap_or_else(|| panic!("Missing {id} at {size:?} in {theme} mode"));
                assert!(node.enabled, "{id} at {size:?} in {theme} mode");
                ui.operate(
                    &app,
                    &mut scroll_to::<()>(
                        "inspector-content".into(),
                        AbsoluteOffset {
                            x: None,
                            y: Some((node.bounds.center_y() - size.height / 2.).max(0.)),
                        },
                    ),
                );
                let visible = ui
                    .semantics(&app)
                    .nodes
                    .iter()
                    .find(|node| node.id == id)
                    .unwrap()
                    .visible_bounds
                    .expect("the scrolled control should be visible");
                assert!(
                    (visible.width - node.bounds.width).abs() < 0.01
                        && (visible.height - node.bounds.height).abs() < 0.01,
                    "{id} is clipped at {size:?} in {theme} mode: {visible:?} of {:?}",
                    node.bounds,
                );
                visible
            };
            let bounds = scroll_to_control(&mut ui, "xtb-uv-place");
            let path = directory.join(format!("place-spectrum-{theme}-{}.png", size.width));
            ui.capture(&app, Some(&path));
            let png = image::open(path).unwrap().to_rgba8();
            let y = bounds.center_y() as u32;
            let end = (bounds.x + bounds.width).round() as u32;
            let background = png.get_pixel(end + 2, y);
            if png.get_pixel(end - 4, y) != background
                || (end - 2..=end + 1).all(|x| png.get_pixel(x, y) == background)
            {
                failures.push((size, theme));
            }

            let details = "xtb-storage-details";
            ui.operate(
                &app,
                &mut scroll_to::<()>(
                    "inspector-content".into(),
                    AbsoluteOffset {
                        x: None,
                        y: Some(0.),
                    },
                ),
            );
            scroll_to_control(&mut ui, details);
            ui.activate(&mut app, details);
            let snapshot = ui.semantics(&app);
            let button = snapshot
                .nodes
                .iter()
                .find(|node| node.id == details)
                .unwrap();
            assert_eq!(button.expanded, Some(true));
            let path = directory.join(format!("storage-details-{theme}-{}.png", size.width));
            assert!(ui.capture(&app, Some(&path)), "storage panel should open");
        }
    }
    assert!(
        failures.is_empty(),
        "Wrong Place spectrum outline at {failures:?}"
    );
}

#[test]
fn hovering_a_stick_names_its_state_energy_strength_and_main_pair() {
    let app = opened();
    let chart = chart_of(&app);
    assert_eq!(
        chart.summaries,
        [
            "S1 · 7.00 eV · 177 nm · f 0.050 · HOMO→LUMO 95%",
            "S2 · 8.50 eV · 146 nm · f 0.200 · HOMO−1→LUMO 80%",
        ]
    );
    let bounds = Rectangle::with_size(Size::new(480., 190.));
    for band in 0..2 {
        let at = view::stick_point(&chart, band, bounds);
        assert_eq!(view::picked(&chart, bounds, at), Some(band));
        let off = iced::Point::new(at.x + 20., at.y);
        assert_ne!(view::picked(&chart, bounds, off), Some(band));
        // The tick labels under the plot and the space far above a stick do not pick it.
        let below = iced::Point::new(at.x, at.y + 12.);
        assert_eq!(view::picked(&chart, bounds, below), None);
        let above = iced::Point::new(at.x, 20.);
        assert_eq!(view::picked(&chart, bounds, above), None);
    }
    let states = states();
    assert_eq!(state_name(&states, 0), "T1");
    assert_eq!(
        summary(&states, 0, &[]),
        "T1 · 6.50 eV · 191 nm · MO 4→MO 5 98%"
    );
}

#[test]
fn clicking_a_stick_chooses_the_state_and_lists_its_pairs() {
    let mut app = opened();
    let chart = chart_of(&app);
    uv(&mut app, Action::Select(2));
    assert_eq!(app.tab.xtb.uv_vis.selected, Some(2));
    assert_eq!(
        app.status,
        "S2 · 8.50 eV · 146 nm · f 0.200 · HOMO−1→LUMO 80%"
    );
    let result = Arc::clone(&app.xtb_shown().unwrap().stored.result);
    assert!(Arc::ptr_eq(&chart, &chart_of(&app)));
    let listed: Vec<_> = pairs(&result.excited_states[2])
        .into_iter()
        .map(|(config, weight)| pair_text(&chart.columns, config, weight))
        .collect();
    // Pairs under 5% are left out.
    assert_eq!(listed, ["HOMO−1→LUMO 80%", "HOMO→LUMO+1 15%"]);
    // Without shapes, the pairs show as text with the file to add.
    let _ = app.view();
}

#[test]
fn orbital_labels_follow_a_different_result_with_the_same_bands() {
    let app = opened();
    let first = chart_of(&app);
    assert!(first.summaries[1].contains("HOMO−1→LUMO"));
    let mut result = (*app.xtb_shown().unwrap().stored.result).clone();
    result.orbitals = None;
    let imported = Arc::new(result);
    let second = app.xtb_uv_chart(&imported);
    assert_eq!(first.figure.bands, second.figure.bands);
    assert!(second.columns.is_empty());
    assert!(second.summaries[1].contains("MO 3→MO 5"));
    assert_eq!(chart_of(&app).summaries, first.summaries);
}

#[test]
fn blank_range_fits_the_transitions_and_a_bad_range_disables_output() {
    let bands = [[7.0, 0.05], [8.5, 0.2]];
    let (from, to) = auto_range(&bands, 0.4);
    assert_eq!((from, to), (120., 220.));
    // A band under 1% of the strongest does not widen the range.
    let (_, dim) = auto_range(&[[3.84, 4e-9], [8.34, 0.08]], 0.4);
    assert!(dim < 200., "{dim}");
    assert_eq!(auto_range(&[], 0.4), (200., 600.));

    let mut app = opened();
    uv(&mut app, Action::From("150".into()));
    uv(&mut app, Action::To("400".into()));
    let fixed = chart_of(&app);
    assert_eq!((fixed.figure.from_nm, fixed.figure.to_nm), (150., 400.));
    assert_eq!(fixed.plot.sticks.len(), 1, "S2 at 146 nm is outside");
    uv(&mut app, Action::To("155".into()));
    assert_eq!(chart_of(&app).range_error, Some(RANGE_ERROR));
    let before = app.tab.doc.clone();
    uv(&mut app, Action::Place);
    assert_eq!(app.tab.doc, before);
    assert_eq!(app.xtb_uv_action(Action::Export("svg")).units(), 0);
    assert_eq!(app.xtb_uv_action(Action::Copy).units(), 0);
}

async fn exported(app: &mut App, format: &'static str) -> Prepared {
    let task = app.xtb_uv_action(Action::Export(format));
    let mut stream = iced_runtime::task::into_stream(task).unwrap();
    let Some(iced_runtime::Action::Output(Message::ExportReady(export))) = stream.next().await
    else {
        panic!("Expected a prepared {format} export");
    };
    assert!(matches!(export.kind, Kind::Uv));
    assert_eq!(export.name, format!("water UV-Vis spectrum.{format}"));
    export
}

#[tokio::test]
async fn copy_and_export_carry_the_plot_and_its_numbers() {
    let mut app = opened();
    let chart = chart_of(&app);
    let result = Arc::clone(&app.xtb_shown().unwrap().stored.result);
    let copied = table(&chart, &result.excited_states);
    let rows: Vec<_> = copied.lines().collect();
    assert_eq!(rows[0], "State\tλ (nm)\tE (eV)\tε (M⁻¹ cm⁻¹)\tf\tNote");
    assert!(rows[1].starts_with("S1\t177.1\t7.000\t"), "{}", rows[1]);
    assert!(rows[2].starts_with("S2\t145.9\t8.500\t") && rows[2].ends_with("\t0.200\t"));
    assert_eq!(rows.len(), 3);

    let csv = exported(&mut app, "csv").await;
    let csv = String::from_utf8(csv.bytes).unwrap();
    let mut lines = csv.lines();
    assert_eq!(
        lines.next(),
        Some("wavelength_nm,energy_ev,molar_absorptivity_M-1_cm-1,oscillator_strength")
    );
    let with_f = csv.lines().filter(|l| !l.ends_with(',')).count() - 1;
    assert_eq!(with_f, 2, "one row per stick carries f");
    assert_eq!(
        lines.count(),
        101 + 2,
        "1 nm grid from 120 to 220 nm and the sticks"
    );

    let svg = exported(&mut app, "svg").await;
    let svg = std::str::from_utf8(&svg.bytes).unwrap();
    let xml = roxmltree::Document::parse(svg).unwrap();
    for (attr, expected) in [("width", 234.), ("height", 150.)] {
        let value = xml.root_element().attribute(attr).unwrap();
        let points: f64 = value.trim_end_matches("pt").parse().unwrap();
        // Text ink can sit just inside the one-column layout box.
        assert!(
            points <= expected + 0.5 && points > expected - 4.,
            "{attr} {value}"
        );
    }
    let paths = xml.descendants().filter(|n| n.has_tag_name("path")).count();
    assert!(paths >= 10, "frame, ticks, curve and sticks: {paths}");
    for format in ["png", "pdf"] {
        assert!(!exported(&mut app, format).await.bytes.is_empty());
    }
    assert_eq!(app.xtb_uv_action(Action::Copy).units(), 1);
    assert!(app.copy_as_busy);
}

fn placed(app: &mut App) -> (u64, UvFigure) {
    uv(app, Action::Place);
    assert!(!app.error, "{}", app.status);
    let (id, figure, members) = app
        .selected_uv_figure()
        .expect("the placed figure is selected");
    assert_eq!(members.len(), app.tab.selected.len());
    (id, figure.clone())
}

#[test]
fn width_drags_on_different_spectra_undo_separately() {
    let mut app = opened();
    let (first, _) = placed(&mut app);
    app.duplicate_selection();
    let second = app.tab.selected.clone();
    app.set_selection(app.uv_figure(first).unwrap().1);
    uv(&mut app, Action::Figure(first, FigureEdit::Width(0.21)));
    let after_first = app.tab.doc.clone();
    app.set_selection(second);
    for width in [0.26, 0.28] {
        let (curve, ..) = app.selected_uv_figure().unwrap();
        uv(&mut app, Action::Figure(curve, FigureEdit::Width(width)));
    }
    assert_ne!(app.tab.doc, after_first);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, after_first);
}

#[test]
fn a_placed_figure_has_both_axes_and_follows_its_calculation() {
    let mut app = opened();
    let before = app.tab.doc.clone();
    let (id, figure) = placed(&mut app);
    assert_eq!(app.selection_summary(), "UV–vis spectrum");
    assert_eq!(
        app.status,
        format!("Placed the UV-Vis spectrum · {} undoes", undo_key())
    );
    assert_eq!(figure.method, "CAM-B3LYP");
    assert_eq!(figure.name, "water");
    let texts: Vec<_> = app
        .tab
        .doc
        .annotations
        .iter()
        .map(|a| a.text.as_str())
        .collect();
    for title in ["ε (103 M−1 cm−1)", "Oscillator strength", "Wavelength (nm)"] {
        assert!(texts.contains(&title), "{title} in {texts:?}");
    }
    assert!(app.uv_figure_card().is_some());
    assert!(matches!(
        link(&app.tab.doc, &figure, &Keys::default()),
        Link::Current(None, None)
    ));
    app.tab.doc.validate().unwrap();
    let saved = Document::from_json(&serde_json::to_vec(&app.tab.doc).unwrap()).unwrap();
    assert_eq!(
        saved
            .graphics
            .iter()
            .find(|g| g.id == id)
            .unwrap()
            .uv
            .as_deref(),
        Some(&figure)
    );

    // The axis switch rebuilds the figure in place as one Undo step.
    uv(&mut app, Action::Figure(id, FigureEdit::Energy(true)));
    let (_, switched, _) = app.selected_uv_figure().unwrap();
    assert!(switched.energy_axis);
    assert!(
        app.tab
            .doc
            .annotations
            .iter()
            .any(|a| a.text == "Energy (eV)")
    );
    let _ = app.update(Message::Undo);
    assert!(
        app.tab
            .doc
            .annotations
            .iter()
            .any(|a| a.text == "Wavelength (nm)")
    );

    // A rerun with new states makes it Outdated; Update takes the new bands.
    let mut rerun = app.tab.doc.science.results[0].clone();
    let mut result = (*rerun.result).clone();
    result.provenance.method = Some("PBE0".into());
    result.excited_states[1].oscillator_strength = Some(0.1);
    rerun.result = Arc::new(result);
    app.tab.doc.science.results.push(rerun);
    let Link::Outdated(why, Some(_)) = link(&app.tab.doc, &figure, &Keys::default()) else {
        panic!("a newer calculation outdates the figure");
    };
    assert_eq!(why, "Outdated · the molecule has a newer calculation");
    let group = app.tab.doc.groups.last().unwrap().members.clone();
    app.set_selection(group);
    let (id, ..) = app.selected_uv_figure().unwrap();
    uv(&mut app, Action::Figure(id, FigureEdit::Update));
    let (_, updated, _) = app.selected_uv_figure().unwrap();
    assert_eq!(updated.bands, [[7.0, 0.1], [8.5, 0.2]]);
    assert_eq!(updated.method, "PBE0");
    assert!(matches!(
        link(&app.tab.doc, updated, &Keys::default()),
        Link::Current(None, None)
    ));
    assert!(
        app.status
            .starts_with("Updated the UV-Vis spectrum from axtb (PBE0)"),
        "{}",
        app.status
    );

    // Removing the calculation leaves it Outdated with nothing to update from.
    app.tab.doc.science.results.clear();
    let (_, figure, _) = app.selected_uv_figure().unwrap();
    assert!(matches!(
        link(&app.tab.doc, figure, &Keys::default()),
        Link::Outdated(_, None)
    ));

    app.tab.doc = before;
}

#[test]
fn placed_bands_follow_replaced_results_and_still_check_the_drawing() {
    let mut app = opened();
    let (_, figure) = placed(&mut app);
    let keys = Keys::default();
    assert!(matches!(
        link(&app.tab.doc, &figure, &keys),
        Link::Current(None, None)
    ));
    // A rerun can have the same settings and provenance but different strengths.
    let stored = &mut app.tab.doc.science.results[0];
    let original = stored.result.clone();
    let mut changed = (*original).clone();
    changed.excited_states[1].oscillator_strength = Some(0.1);
    stored.result = Arc::new(changed);
    assert!(matches!(
        link(&app.tab.doc, &figure, &keys),
        Link::Outdated("Outdated · the calculation changed", Some(_))
    ));
    app.tab.doc.science.results[0].result = original;
    assert!(matches!(
        link(&app.tab.doc, &figure, &keys),
        Link::Current(None, None)
    ));
    app.tab.doc.atoms[0].element = "S".into();
    assert!(matches!(
        link(&app.tab.doc, &figure, &keys),
        Link::Outdated(
            "Outdated · the molecule changed since the calculation",
            None
        )
    ));
}

#[test]
fn a_moved_molecule_outdates_the_figure() {
    let mut app = opened();
    let (_, figure) = placed(&mut app);
    let atom = app.tab.doc.atoms[0].id;
    app.tab.doc.atom_mut(atom).unwrap().element = "S".into();
    let Link::Outdated(why, None) = link(&app.tab.doc, &figure, &Keys::default()) else {
        panic!("an edited molecule outdates the figure");
    };
    assert_eq!(why, "Outdated · the molecule changed since the calculation");
}

/// Render an ORCA TD-DFT output's spectrum to PNG, for review:
/// RESHIKI_UV_REFERENCE=…/formaldehyde.out RESHIKI_UV_PNG=…/formaldehyde.png
#[tokio::test]
#[ignore = "Renders a reference ORCA output named by RESHIKI_UV_REFERENCE"]
async fn manual_reference_spectrum_png() {
    let source = std::env::var("RESHIKI_UV_REFERENCE").unwrap();
    let target = std::env::var("RESHIKI_UV_PNG").unwrap();
    let path = std::path::Path::new(&source);
    let file = reshiki::qcread::read_with_companions(path, &std::fs::read(path).unwrap()).unwrap();
    let job = &file.jobs[file.default_job().unwrap()];
    let result = Arc::new(job.result.clone().unwrap());
    let state = State::default();
    let chart = state.chart(&result);
    let mut figure = chart.figure.clone();
    figure.name = "formaldehyde".into();
    figure.method = method(&result);
    println!("{}", table(&chart, &result.excited_states));
    let mut doc = Document::default();
    figure::spectrum(&doc, &figure, Point::default()).add_to(&mut doc);
    let png = reshiki::export::publication(
        &reshiki::engine::LocalEngine::in_process(),
        doc,
        "png",
        false,
        false,
        reshiki::export::Background::Color([255, 255, 255]),
        300,
        reshiki::export::FILE_PIXELS,
    )
    .await
    .unwrap();
    std::fs::write(&target, png.bytes).unwrap();
}

/// Group the placed spectrum with the molecule, as a user might.
fn group_with_molecule(app: &mut App) -> Vec<u64> {
    let mut members: Vec<_> = app.tab.doc.atoms.iter().map(|a| a.id).collect();
    members.extend(app.tab.selected.iter().copied());
    let id = app.tab.doc.next_id();
    app.tab.doc.groups.push(reshiki::grouping::Group {
        id,
        members: members.clone(),
        integral: false,
        layout: None,
    });
    members
}

#[test]
fn property_edits_rebuild_only_the_spectrum_when_it_is_grouped_with_the_molecule() {
    let mut app = opened();
    let (id, _) = placed(&mut app);
    let atoms = app.tab.doc.atoms.clone();
    group_with_molecule(&mut app);
    uv(&mut app, Action::Figure(id, FigureEdit::Energy(true)));
    assert!(!app.error, "{}", app.status);
    assert_eq!(app.tab.doc.atoms, atoms);
    let outer = app.tab.doc.groups.last().unwrap();
    assert!(atoms.iter().all(|a| outer.members.contains(&a.id)));
    assert!(app.selected_uv_figure().unwrap().1.energy_axis);
    app.tab.doc.validate().unwrap();

    // Without its own group, the figure is not edited at all.
    let (curve, _, members) = app.selected_uv_figure().unwrap();
    app.tab.doc.groups.retain(|g| g.members != members);
    assert!(app.selected_uv_figure().is_none());
    let before = app.tab.doc.clone();
    uv(&mut app, Action::Figure(curve, FigureEdit::Energy(false)));
    assert_eq!(app.tab.doc, before);
    assert!(app.uv_figure_card().is_none());
}

#[test]
fn a_line_added_to_the_spectrum_group_blocks_a_rebuild() {
    let mut app = opened();
    let (id, _) = placed(&mut app);
    let (.., members) = app.selected_uv_figure().unwrap();
    let line = app.tab.doc.next_id();
    app.tab
        .doc
        .graphics
        .push(reshiki::graphics::Graphic::dragged(
            line,
            GraphicKind::Line,
            Point::new(0., -50.),
            Point::new(40., -50.),
            Default::default(),
            reshiki::graphics::BracketSides::Both,
            false,
        ));
    let group = app
        .tab
        .doc
        .groups
        .iter_mut()
        .find(|g| g.members == members)
        .unwrap();
    group.members.push(line);
    app.tab.selected.push(line);
    let before = app.tab.doc.clone();
    uv(
        &mut app,
        Action::Figure(id, FigureEdit::Shape(LineShape::Lorentzian)),
    );
    assert_eq!(app.tab.doc, before);
    assert!(app.error);
    assert_eq!(app.status, OWNERSHIP_ERROR);
}

fn rerun(app: &mut App, attachment: u64, method: &str, f: f64) {
    let mut stored = app.tab.doc.science.results[0].clone();
    let mut result = (*stored.result).clone();
    result.provenance.method = Some(method.into());
    result.excited_states[1].oscillator_strength = Some(f);
    stored.result = Arc::new(result);
    stored.attachment = attachment;
    app.tab.doc.science.results.push(stored);
}

fn reselect(app: &mut App) -> u64 {
    let curve = app
        .tab
        .doc
        .graphics
        .iter()
        .find(|g| g.uv.is_some())
        .unwrap()
        .id;
    let group = app
        .tab
        .doc
        .groups
        .iter()
        .filter(|g| g.members.contains(&curve))
        .min_by_key(|g| g.members.len())
        .unwrap()
        .members
        .clone();
    app.set_selection(group);
    curve
}

#[test]
fn update_finds_a_newer_result_of_the_same_atoms_under_another_attachment() {
    let mut app = opened();
    let (_, figure) = placed(&mut app);
    let own = app.tab.doc.science.results[0].attachment;
    assert_eq!(figure.attachment, Some(own));
    let mut reopened = app.tab.doc.science.attachment(own).unwrap().clone();
    reopened.id = 99;
    app.tab.doc.science.attachments.push(reopened);
    rerun(&mut app, 99, "PBE0", 0.1);
    let Link::Outdated(_, Some(newer)) = link(&app.tab.doc, &figure, &Keys::default()) else {
        panic!("the reopened output outdates the figure");
    };
    assert_eq!(newer.attachment, 99);
    let curve = reselect(&mut app);
    uv(&mut app, Action::Figure(curve, FigureEdit::Update));
    let (_, updated, _) = app.selected_uv_figure().unwrap();
    assert_eq!(updated.attachment, Some(99));
    assert_eq!(updated.method, "PBE0");
    assert!(matches!(
        link(&app.tab.doc, updated, &Keys::default()),
        Link::Current(None, None)
    ));
    assert!(app.status.contains("from axtb (PBE0)"), "{}", app.status);

    // With its own result gone, Update still finds the molecule's newest one.
    let updated = updated.clone();
    app.tab.doc.science.results.retain(|s| s.attachment != 99);
    rerun(&mut app, own, "B3LYP", 0.15);
    app.tab.doc.science.results.remove(0);
    let Link::Outdated(why, Some(newer)) = link(&app.tab.doc, &updated, &Keys::default()) else {
        panic!("a missing result offers the molecule's newest one");
    };
    assert_eq!(why, "Outdated · its calculation is not in this file");
    assert_eq!(newer.result.provenance.method.as_deref(), Some("B3LYP"));
}

#[test]
fn a_figure_follows_its_own_molecule_among_duplicates() {
    let mut app = opened();
    super::super::tests::duplicate_molecule(&mut app);
    let [first, second] = [0, 1].map(|i| app.tab.doc.science.results[i].attachment);
    app.tab.selected = app
        .tab
        .doc
        .science
        .attachment(first)
        .unwrap()
        .atoms
        .iter()
        .flatten()
        .copied()
        .collect();
    let (curve, figure) = placed(&mut app);
    assert_eq!(figure.attachment, Some(first));
    // A rerun of the copy leaves this figure current.
    rerun(&mut app, second, "PBE0", 0.1);
    assert!(matches!(
        link(&app.tab.doc, &figure, &Keys::default()),
        Link::Current(None, None)
    ));
    // The same result again on its own molecule is not newer.
    let again = app.tab.doc.science.results[0].clone();
    app.tab.doc.science.results.push(again);
    assert!(matches!(
        link(&app.tab.doc, &figure, &Keys::default()),
        Link::Current(None, None)
    ));
    rerun(&mut app, first, "PBE0", 0.1);
    rerun(&mut app, first, "PBE0", 0.1);
    app.set_selection(app.tab.selected.clone());
    uv(&mut app, Action::Figure(curve, FigureEdit::Update));
    let (_, updated, _) = app.selected_uv_figure().unwrap();
    assert!(matches!(
        link(&app.tab.doc, updated, &Keys::default()),
        Link::Current(None, None)
    ));
}

#[test]
fn update_refits_an_automatic_range_and_warns_about_a_fixed_one() {
    let mut app = opened();
    let (curve, figure) = placed(&mut app);
    assert!(figure.auto_range);
    assert_eq!((figure.from_nm, figure.to_nm), (120., 220.));
    // The new strongest state, at 6 eV (207 nm), would sit near the edge.
    let mut stored = app.tab.doc.science.results[0].clone();
    let mut result = (*stored.result).clone();
    result.provenance.method = Some("PBE0".into());
    result.excited_states[1].energy_ev = 5.0;
    result.excited_states[1].oscillator_strength = Some(0.9);
    stored.result = Arc::new(result);
    app.tab.doc.science.results.push(stored);
    uv(&mut app, Action::Figure(curve, FigureEdit::Update));
    let (curve, updated, _) = app.selected_uv_figure().unwrap();
    assert!(updated.to_nm >= HC_EV_NM / 5.0, "{updated:?}");
    assert!(matches!(
        link(&app.tab.doc, updated, &Keys::default()),
        Link::Current(None, None)
    ));

    // A typed range applies as it is typed, as one Undo step, with a warning
    // when the strongest state leaves it.
    let frames = app.tab.history.frames();
    uv(
        &mut app,
        Action::Figure(curve, FigureEdit::From("120".into())),
    );
    let (curve, ..) = app.selected_uv_figure().unwrap();
    uv(
        &mut app,
        Action::Figure(curve, FigureEdit::To("200".into())),
    );
    assert_eq!(app.tab.history.frames(), frames + 1);
    let (curve, fixed, _) = app.selected_uv_figure().unwrap();
    assert!(!fixed.auto_range);
    assert_eq!((fixed.from_nm, fixed.to_nm), (120., 200.));
    let Link::Current(Some(warning), None) = link(&app.tab.doc, fixed, &Keys::default()) else {
        panic!("the strongest state is off the plot");
    };
    assert_eq!(
        warning,
        "The strongest state (248 nm) is outside 120–200 nm"
    );
    assert!(app.uv_figure_card().is_some());
    // A range too narrow waits, and the card says why.
    uv(
        &mut app,
        Action::Figure(curve, FigureEdit::To("130".into())),
    );
    let (curve, kept, _) = app.selected_uv_figure().unwrap();
    assert_eq!((kept.from_nm, kept.to_nm), (120., 200.));
    assert_eq!(app.tab.xtb.uv_vis.card, (curve, "120".into(), "130".into()));
    uv(&mut app, Action::Figure(curve, FigureEdit::Fit));
    let (_, fitted, _) = app.selected_uv_figure().unwrap();
    assert!(fitted.auto_range);
    assert!(matches!(
        link(&app.tab.doc, fitted, &Keys::default()),
        Link::Current(None, None)
    ));
}

#[test]
fn tiny_strengths_get_distinct_tick_labels_everywhere() {
    let figure = UvFigure {
        bands: vec![[4.0, 1e-7]],
        from_nm: 250.,
        to_nm: 400.,
        ..UvFigure::default()
    };
    let plot = Plot::new(&figure);
    let labels: Vec<_> = plot
        .f
        .ticks
        .iter()
        .map(|&v| plot::tick_text(v, plot.f.step))
        .collect();
    assert_eq!(labels.first().map(String::as_str), Some("0"));
    let unique: std::collections::HashSet<_> = labels.iter().collect();
    assert_eq!(unique.len(), labels.len(), "{labels:?}");
    assert!(labels.iter().any(|l| l.contains("e−8")), "{labels:?}");
    assert_eq!(plot::tick_text(0.25, 0.05), "0.25");
    assert_eq!(plot::tick_text(2.5, 2.5), "2.5");
    assert_eq!(plot::tick_text(300., 50.), "300");
    // The placed figure uses the same labels.
    let placed = figure::spectrum(&Document::default(), &figure, Point::default());
    for label in &labels {
        assert!(
            placed.annotations.iter().any(|a| &a.text == label),
            "{label}"
        );
    }
}

#[test]
fn states_off_the_plot_are_noted_and_marked_in_the_table() {
    let mut app = opened();
    uv(&mut app, Action::From("160".into()));
    uv(&mut app, Action::To("400".into()));
    let chart = chart_of(&app);
    assert_eq!(chart.off_plot, 1, "S2 at 146 nm");
    let result = Arc::clone(&app.xtb_shown().unwrap().stored.result);
    let copied = table(&chart, &result.excited_states);
    assert!(
        copied
            .lines()
            .nth(2)
            .unwrap()
            .ends_with("\toutside the plot")
    );
    let _ = app.view();
}

#[test]
fn clicking_a_degenerate_stick_again_steps_through_its_states() {
    let mut app = opened();
    let mut states = states();
    states.push(state(3, 1, 8.5, Some(0.18), &[(3, 5, 0.9)]));
    with_states(&mut app, states, "CAM-B3LYP");
    let chart = chart_of(&app);
    assert_eq!(chart.states, [1, 2, 3]);
    assert_eq!(view::clicked(&chart, None, 1), Some(2));
    assert_eq!(view::clicked(&chart, Some(2), 1), Some(3));
    assert_eq!(view::clicked(&chart, Some(3), 2), Some(2));
    assert_eq!(view::clicked(&chart, Some(1), 0), Some(1));
}

#[test]
fn chemdraw_saves_name_the_lost_figure_settings() {
    let mut app = opened();
    placed(&mut app);
    let lost: Vec<_> = crate::app::files::figure_settings_lost("cdxml", &app.tab.doc).collect();
    assert_eq!(lost, ["UV-Vis figure settings"]);
    assert_eq!(
        crate::app::files::figure_settings_lost("mol", &app.tab.doc).count(),
        0
    );
    assert_eq!(app.tab.doc.file_version(), reshiki::document::UV_FIGURES);
}

#[test]
fn a_foreign_line_swapped_in_for_a_spectrum_line_survives_an_edit() {
    let mut app = opened();
    let (curve, _) = placed(&mut app);
    let (.., members) = app.selected_uv_figure().unwrap();
    // Ungroup, delete one of the spectrum's lines, draw another line and regroup.
    app.tab.doc.groups.retain(|g| g.members != members);
    let removed = *members
        .iter()
        .find(|&&id| {
            id != curve
                && app
                    .tab
                    .doc
                    .graphics
                    .iter()
                    .any(|g| g.id == id && g.kind == GraphicKind::Line)
        })
        .unwrap();
    app.tab.doc.delete(&[removed]);
    let foreign = app.tab.doc.next_id();
    app.tab
        .doc
        .graphics
        .push(reshiki::graphics::Graphic::dragged(
            foreign,
            GraphicKind::Line,
            Point::new(0., -50.),
            Point::new(40., -50.),
            Default::default(),
            reshiki::graphics::BracketSides::Both,
            false,
        ));
    let mut regrouped: Vec<_> = members.into_iter().filter(|&id| id != removed).collect();
    regrouped.push(foreign);
    let group = app.tab.doc.next_id();
    app.tab.doc.groups.push(reshiki::grouping::Group {
        id: group,
        members: regrouped.clone(),
        integral: false,
        layout: None,
    });
    app.set_selection(regrouped);
    uv(&mut app, Action::Figure(curve, FigureEdit::Energy(true)));
    assert!(
        app.tab.doc.graphics.iter().any(|g| g.id == foreign),
        "the foreign line is kept"
    );
    assert!(
        !app.tab
            .doc
            .graphics
            .iter()
            .any(|g| g.uv.as_ref().is_some_and(|uv| uv.energy_axis)),
        "the edit is refused"
    );
}

#[test]
fn a_new_molecule_on_a_reused_attachment_id_is_not_offered() {
    let mut app = opened();
    let (_, figure) = placed(&mut app);
    let own = figure.attachment.unwrap();
    let mut source = (*app.tab.doc.science.results[0].result).clone();
    let ammonia = own_frame(&mut app, |frame| frame.numbers[0] = 7);
    // Delete the source molecule and its calculation; a new molecule's
    // calculation gets the freed attachment ID.
    let atoms: Vec<_> = app.tab.doc.atoms.iter().map(|a| a.id).collect();
    app.tab.doc.delete(&atoms);
    app.tab.doc.science.results.clear();
    let n = app.tab.doc.add_atom("N", Point::new(300., 0.));
    let mut attachment = app.tab.doc.science.attachment(own).unwrap().clone();
    attachment.atoms = vec![Some(n), None, None];
    attachment.baseline = reshiki::science::baseline(&app.tab.doc, &[n]);
    app.tab.doc.science.attachments.retain(|a| a.id != own);
    app.tab.doc.science.attachments.push(attachment);
    source.provenance.method = Some("ammonia".into());
    // The new calculation is of its own geometry.
    source.frame = ammonia;
    source.input_frame = None;
    app.tab
        .doc
        .science
        .results
        .push(reshiki::science::Stored::new(own, false, Arc::new(source)));
    let Link::Outdated(_, newer) = link(&app.tab.doc, &figure, &Keys::default()) else {
        panic!("its calculation is gone");
    };
    assert!(newer.is_none(), "an unrelated molecule is not offered");
}

#[test]
fn a_larger_complex_sharing_an_atom_is_not_offered() {
    let mut app = opened();
    let (_, figure) = placed(&mut app);
    let own = figure.attachment.unwrap();
    // A complex of the water with a sodium ion, calculated later.
    let na = app.tab.doc.add_atom("Na", Point::new(60., 0.));
    let mut complex = app.tab.doc.science.attachment(own).unwrap().clone();
    complex.id = 77;
    complex.atoms.push(Some(na));
    complex.baseline = reshiki::science::baseline(
        &app.tab.doc,
        &complex.atoms.iter().flatten().copied().collect::<Vec<_>>(),
    );
    app.tab.doc.science.attachments.push(complex);
    rerun(&mut app, 77, "complex", 0.3);
    // The complex's calculation has the sodium ion in its geometry.
    let frame = own_frame(&mut app, |frame| {
        frame.numbers.push(11);
        frame.positions_angstrom.push([2.4, 0., 0.]);
        frame.charge = 1;
        if !frame.isotopes.is_empty() {
            frame.isotopes.push(0);
        }
    });
    let stored = app.tab.doc.science.results.last_mut().unwrap();
    let mut result = (*stored.result).clone();
    (result.frame, result.input_frame) = (frame, None);
    stored.result = Arc::new(result);
    assert!(
        matches!(
            link(&app.tab.doc, &figure, &Keys::default()),
            Link::Current(None, None)
        ),
        "a complex that shares atoms is not a newer calculation of the molecule"
    );
}

#[test]
fn tick_labels_are_distinct_at_every_magnitude() {
    for exponent in -9..=1 {
        for mantissa in [1., 1.3, 2., 2.2, 3.7, 4.9, 7.5, 9.9] {
            let f = mantissa * 10_f64.powi(exponent);
            let figure = UvFigure {
                bands: vec![[4.0, f]],
                from_nm: 250.,
                to_nm: 400.,
                ..UvFigure::default()
            };
            let plot = Plot::new(&figure);
            let labels: Vec<_> = plot
                .f
                .ticks
                .iter()
                .map(|&v| plot::tick_text(v, plot.f.step))
                .collect();
            for pair in labels.windows(2) {
                assert_ne!(pair[0], pair[1], "f {f:e}: {labels:?}");
            }
        }
    }
}

/// An ORCA TD-DFT output for water with these coordinates and strengths.
fn orca_water(coordinates: &str, f1: f64, f2: f64) -> String {
    format!(
        "                         * O   R   C   A *\nProgram Version 6.1.1\nINPUT FILE\n|  1> ! CAM-B3LYP def2-TZVP\n|  2> %tddft NRoots 2 end\n|  3> * xyz 0 1\n****END OF INPUT****\n\nCARTESIAN COORDINATES (ANGSTROEM)\n---------------------------------\n{coordinates}\n\n
TD-DFT EXCITED STATES (SINGLETS)
STATE  1: E= 0.257 au 7.000 eV  56459.0 cm**-1 <S**2> = 0.000000 Mult 1
 3a -> 4a : 0.9500 (c= -0.975)
STATE  2: E= 0.312 au 8.500 eV  68557.4 cm**-1 <S**2> = 0.000000 Mult 1
 2a -> 4a : 0.8000

ABSORPTION SPECTRUM VIA TRANSITION ELECTRIC DIPOLE MOMENTS
--------------------
 Transition          Energy  Energy Wavelength fosc(D2) D2   DX    DY    DZ
                     (eV)    (cm-1) (nm)                (au**2) (au) (au) (au)
--------------------
 0-1A -> 1-1A         7.000000 56459.0 177.1 {f1} 0.2  0.2  0.4 0.1
 0-1A -> 2-1A         8.500000 68557.4 145.9 {f2} 0.9  0.7 -0.3 0.2

FINAL SINGLE POINT ENERGY -76.400\n****ORCA TERMINATED NORMALLY****\n"
    )
}

async fn update_from(app: &mut App, curve: u64, name: &str, text: &str) {
    let dir = std::env::temp_dir().join(format!("reshiki-uv-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    std::fs::write(&path, text).unwrap();
    // The chooser's read, then the background check and the routed answer.
    let picked = crate::app::files::read_paths(vec![path], crate::app::import::open_limit);
    let task = app.uv_file_task(curve, picked);
    let mut stream = iced_runtime::task::into_stream(task).unwrap();
    while let Some(action) = stream.next().await {
        if let iced_runtime::Action::Output(message) = action {
            let _ = app.update(message);
        }
    }
}

#[tokio::test]
async fn update_from_file_attaches_a_rerun_of_the_same_molecule() {
    let mut app = opened();
    let (curve, _) = placed(&mut app);
    let water = "O 0.0 0.0 0.01\nH 0.9572 0.0 0.0\nH -0.24 0.9266 0.0";
    let results = app.tab.doc.science.results.len();

    // Another molecule, or the same one with its atoms reordered, is refused.
    let ammonia = "N 0.0 0.0 0.0\nH 1.01 0.0 0.0\nH -0.34 0.95 0.0\nH -0.34 -0.48 0.83";
    update_from(
        &mut app,
        curve,
        "ammonia.out",
        &orca_water(ammonia, 0.06, 0.25),
    )
    .await;
    assert!(app.error);
    assert_eq!(
        app.status,
        "ammonia.out is for a different molecule than the spectrum"
    );
    let reordered = "H 0.9572 0.0 0.0\nO 0.0 0.0 0.01\nH -0.24 0.9266 0.0";
    update_from(
        &mut app,
        curve,
        "reordered.out",
        &orca_water(reordered, 0.06, 0.25),
    )
    .await;
    assert_eq!(
        app.status,
        "reordered.out lists the atoms in another order · open it normally to attach it"
    );
    assert_eq!(app.tab.doc.science.results.len(), results);

    update_from(&mut app, curve, "rerun.out", &orca_water(water, 0.06, 0.25)).await;
    assert!(!app.error, "{}", app.status);
    assert!(
        app.status
            .starts_with("Updated the UV-Vis spectrum from rerun.out"),
        "{}",
        app.status
    );
    assert_eq!(app.tab.doc.science.results.len(), results + 1);
    let (_, updated, _) = app.selected_uv_figure().unwrap();
    assert_eq!(updated.bands, [[7.0, 0.06], [8.5, 0.25]]);
    assert!(matches!(
        link(&app.tab.doc, updated, &Keys::default()),
        Link::Current(None, None)
    ));
    // Attaching and redrawing are one Undo step.
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc.science.results.len(), results);
}

#[tokio::test]
async fn a_rejected_companion_names_what_did_not_match_instead_of_asking_for_it() {
    let dir = std::env::temp_dir().join(format!("reshiki-uv-companion-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("water.out");
    let water = "O 0.0 0.0 0.01\nH 0.9572 0.0 0.0\nH -0.24 0.9266 0.0";
    std::fs::write(&path, orca_water(water, 0.06, 0.25)).unwrap();
    // A Molden file of another calculation sits beside the output.
    std::fs::write(
        path.with_extension("molden"),
        include_bytes!("../../../../tests/fixtures/qc/orca/orca611_h2co_tddft.molden"),
    )
    .unwrap();
    let (mut app, _) = App::new();
    let opened = crate::app::files::read(path).await;
    let _ = app.update(Message::FilePrepared(opened));
    crate::app::files::tests::import_chosen(&mut app, true).await;
    assert!(!app.error, "{}", app.status);
    let result = Arc::clone(&app.tab.doc.science.results[0].result);
    let hint = app.xtb_uv_shape_hint(&result);
    assert!(
        hint.contains("water.molden") && hint.contains("geometry differs"),
        "{hint}"
    );
    assert!(!hint.contains("put the .molden"), "{hint}");
}

#[test]
fn a_new_line_reusing_a_deleted_members_id_is_never_rebuilt() {
    let mut app = opened();
    let (curve, _) = placed(&mut app);
    let (.., members) = app.selected_uv_figure().unwrap();
    app.tab.doc.groups.retain(|g| g.members != members);
    // Delete the spectrum's highest-ID line; a new line takes the freed ID.
    let highest = *members
        .iter()
        .filter(|&&id| {
            app.tab
                .doc
                .graphics
                .iter()
                .any(|g| g.id == id && g.kind == GraphicKind::Line)
        })
        .max()
        .unwrap();
    assert_eq!(highest, *members.iter().max().unwrap());
    app.tab.doc.delete(&[highest]);
    let line = app.tab.doc.next_id();
    assert_eq!(line, highest, "the freed ID is reused");
    app.tab
        .doc
        .graphics
        .push(reshiki::graphics::Graphic::dragged(
            line,
            GraphicKind::Line,
            Point::new(0., -50.),
            Point::new(40., -50.),
            Default::default(),
            reshiki::graphics::BracketSides::Both,
            false,
        ));
    let group = app.tab.doc.next_id();
    app.tab.doc.groups.push(reshiki::grouping::Group {
        id: group,
        members: members.clone(),
        integral: false,
        layout: None,
    });
    app.set_selection(members);
    uv(&mut app, Action::Figure(curve, FigureEdit::Energy(true)));
    let kept = app.tab.doc.graphics.iter().find(|g| g.id == line).unwrap();
    assert_eq!(kept.origin, Point::new(0., -50.), "the user's line is kept");
    assert!(app.error);
    assert_eq!(app.status, OWNERSHIP_ERROR);
}

#[test]
fn update_never_offers_a_result_for_what_the_molecule_was_in_between() {
    let mut app = opened();
    let (_, figure) = placed(&mut app);
    let own = figure.attachment.unwrap();
    // O → S, a hydrogen sulfide result, then S → O again.
    let o = app.tab.doc.atoms[0].id;
    app.tab.doc.atom_mut(o).unwrap().element = "S".into();
    let mut attachment = app.tab.doc.science.attachment(own).unwrap().clone();
    let mut frame = (**app.tab.doc.science.frame(&attachment.frame).unwrap()).clone();
    frame.numbers[0] = 16;
    let frame = Arc::new(frame);
    app.tab.doc.science.frames.push(Arc::clone(&frame));
    attachment.id = 88;
    attachment.frame = frame.hash();
    attachment.baseline = reshiki::science::baseline(&app.tab.doc, &[o]);
    app.tab.doc.science.attachments.push(attachment);
    let mut stored = app.tab.doc.science.results[0].clone();
    let mut result = (*stored.result).clone();
    result.frame = frame.hash();
    result.input_frame = None;
    result.provenance.method = Some("sulfide".into());
    stored.result = Arc::new(result);
    stored.attachment = 88;
    app.tab.doc.science.results.push(stored);
    app.tab.doc.atom_mut(o).unwrap().element = "O".into();
    assert!(
        matches!(
            link(&app.tab.doc, &figure, &Keys::default()),
            Link::Current(None, None)
        ),
        "the sulfide result is not a newer calculation of water"
    );
}

/// Acetaldehyde: methyl C, carbonyl C, O, then the hydrogens.
const ACETALDEHYDE: [(&str, [f64; 3]); 7] = [
    ("C", [0.000, 0.000, 0.000]),
    ("C", [1.500, 0.000, 0.000]),
    ("O", [2.110, 1.050, 0.000]),
    ("H", [2.050, -0.950, 0.000]),
    ("H", [-0.380, 1.020, 0.000]),
    ("H", [-0.380, -0.510, 0.880]),
    ("H", [-0.380, -0.510, -0.880]),
];

fn coordinates(rows: &[(&str, [f64; 3])]) -> String {
    rows.iter()
        .map(|(symbol, [x, y, z])| format!("{symbol} {x:.4} {y:.4} {z:.4}"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[tokio::test]
async fn update_from_file_refuses_atoms_swapped_between_different_sites() {
    let dir = std::env::temp_dir().join(format!("reshiki-uv-acetal-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("acetaldehyde.out");
    std::fs::write(&path, orca_water(&coordinates(&ACETALDEHYDE), 0.06, 0.25)).unwrap();
    let (mut app, _) = App::new();
    let opened = crate::app::files::read(path).await;
    let _ = app.update(Message::FilePrepared(opened));
    crate::app::files::tests::import_chosen(&mut app, true).await;
    assert!(!app.error, "{}", app.status);
    send(
        &mut app,
        XtbAction::Palette(palette::Action::View(View::UvVis)),
    );
    let (curve, _) = placed(&mut app);
    let results = app.tab.doc.science.results.len();
    // The methyl and carbonyl carbons trade rows, with their coordinates.
    let mut swapped = ACETALDEHYDE;
    swapped.swap(0, 1);
    update_from(
        &mut app,
        curve,
        "swapped.out",
        &orca_water(&coordinates(&swapped), 0.06, 0.25),
    )
    .await;
    assert!(app.error, "{}", app.status);
    assert_eq!(
        app.status,
        "swapped.out lists the atoms in another order · open it normally to attach it"
    );
    assert_eq!(app.tab.doc.science.results.len(), results);
}

#[test]
fn a_copied_figure_does_not_keep_its_source_molecule_link() {
    let mut app = opened();
    placed(&mut app);
    let part = reshiki::editing::selection(&app.tab.doc, &app.tab.selected);
    // Pasted into another drawing without the calculation, it is not linked.
    let (mut other, _) = App::new();
    let before = other.tab.doc.clone();
    reshiki::editing::append(&mut other.tab.doc, &part, Point::default());
    other.changed(before);
    let pasted = other
        .tab
        .doc
        .graphics
        .iter()
        .find_map(|g| g.uv.as_deref())
        .unwrap();
    assert_eq!(pasted.attachment, None);
    assert!(matches!(
        link(&other.tab.doc, pasted, &Keys::default()),
        Link::Outdated(_, None)
    ));
}

#[tokio::test]
async fn update_from_file_keeps_the_rerun_companion_notes() {
    let mut app = opened();
    let (curve, _) = placed(&mut app);
    let water = "O 0.0 0.0 0.01\nH 0.9572 0.0 0.0\nH -0.24 0.9266 0.0";
    let dir = std::env::temp_dir().join(format!("reshiki-uv-{}-rerun2.out", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("rerun2.molden"),
        include_bytes!("../../../../tests/fixtures/qc/orca/orca611_h2co_tddft.molden"),
    )
    .unwrap();
    update_from(
        &mut app,
        curve,
        "rerun2.out",
        &orca_water(water, 0.06, 0.25),
    )
    .await;
    assert!(!app.error, "{}", app.status);
    let result = Arc::clone(&app.tab.doc.science.results.last().unwrap().result);
    let hint = app.xtb_uv_shape_hint(&result);
    assert!(hint.contains("rerun2.molden"), "{hint}");
}

/// A copy of the first calculation's geometry, edited and stored, by hash.
fn own_frame(
    app: &mut App,
    edit: impl FnOnce(&mut reshiki::qcdata::Frame),
) -> reshiki::qcdata::FrameHash {
    let hash = app.tab.doc.science.results[0].result.frame;
    let mut frame = (**app.tab.doc.science.frame(&hash).unwrap()).clone();
    edit(&mut frame);
    let frame = Arc::new(frame);
    let hash = frame.hash();
    app.tab.doc.science.frames.push(frame);
    hash
}

/// What the Properties card's link check costs: the first look at a result
/// perceives its molecule; later views reuse the key.
#[test]
#[ignore = "Timing; run in release with --nocapture"]
fn manual_link_cost() {
    let mut app = opened();
    let (_, figure) = placed(&mut app);
    let keys = Keys::default();
    let started = std::time::Instant::now();
    let _ = link(&app.tab.doc, &figure, &keys);
    let first = started.elapsed();
    let started = std::time::Instant::now();
    for _ in 0..1000 {
        let _ = link(&app.tab.doc, &figure, &keys);
    }
    let warm = started.elapsed() / 1000;
    println!("LINK first {first:?}, cached {warm:?} per view");
}

#[test]
fn a_duplicated_figure_keeps_following_its_own_molecule() {
    let mut app = opened();
    super::super::tests::duplicate_molecule(&mut app);
    let [first, second] = [0, 1].map(|i| app.tab.doc.science.results[i].attachment);
    app.tab.selected = app
        .tab
        .doc
        .science
        .attachment(first)
        .unwrap()
        .atoms
        .iter()
        .flatten()
        .copied()
        .collect();
    placed(&mut app);
    // Duplicate the placed figure in the same drawing.
    app.duplicate_selection();
    let (copy, figure, _) = app.selected_uv_figure().expect("the copy is selected");
    assert_eq!(figure.attachment, Some(first));
    // Separate reruns: PBE0 on its molecule, then B3LYP on the duplicate.
    rerun(&mut app, first, "PBE0", 0.1);
    rerun(&mut app, second, "B3LYP", 0.2);
    uv(&mut app, Action::Figure(copy, FigureEdit::Update));
    let (_, updated, _) = app.selected_uv_figure().unwrap();
    assert_eq!(updated.method, "PBE0");
    assert_eq!(updated.attachment, Some(first));
}

/// A hydrogen-bonded water dimer: donor (O, H-bonding H, H), then acceptor.
const DIMER: [(&str, [f64; 3]); 6] = [
    ("O", [0.000, 0.000, 0.000]),
    ("H", [0.960, 0.000, 0.000]),
    ("H", [-0.240, 0.930, 0.000]),
    ("O", [2.900, 0.000, 0.000]),
    ("H", [3.200, 0.750, 0.500]),
    ("H", [3.200, -0.750, 0.500]),
];

#[tokio::test]
async fn update_from_file_refuses_swapped_blocks_of_a_dimer() {
    let dir = std::env::temp_dir().join(format!("reshiki-uv-dimer-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("dimer.out");
    std::fs::write(&path, orca_water(&coordinates(&DIMER), 0.06, 0.25)).unwrap();
    let (mut app, _) = App::new();
    let opened = crate::app::files::read(path).await;
    let _ = app.update(Message::FilePrepared(opened));
    crate::app::files::tests::import_chosen(&mut app, true).await;
    assert!(!app.error, "{}", app.status);
    send(
        &mut app,
        XtbAction::Palette(palette::Action::View(View::UvVis)),
    );
    let (curve, _) = placed(&mut app);
    let results = app.tab.doc.science.results.len();
    // Donor and acceptor trade rows: the same elements in order and the same
    // bonds, but the donor's drawing atoms would get the acceptor's site.
    let mut swapped = DIMER;
    swapped.rotate_left(3);
    update_from(
        &mut app,
        curve,
        "dimer-swapped.out",
        &orca_water(&coordinates(&swapped), 0.06, 0.25),
    )
    .await;
    assert!(app.error, "{}", app.status);
    assert_eq!(
        app.status,
        "dimer-swapped.out lists the atoms in another order · open it normally to attach it"
    );
    assert_eq!(app.tab.doc.science.results.len(), results);
    // A rerun with slightly moved atoms is still accepted.
    let mut moved = DIMER;
    moved[3].1[0] += 0.05;
    update_from(
        &mut app,
        curve,
        "dimer-rerun.out",
        &orca_water(&coordinates(&moved), 0.06, 0.25),
    )
    .await;
    assert!(!app.error, "{}", app.status);
}

#[test]
fn a_figure_pasted_into_another_drawing_is_detached_and_offers_nothing() {
    let mut source = opened();
    placed(&mut source);
    let part = reshiki::editing::selection(&source.tab.doc, &source.tab.selected);
    // The destination has two waters from the same calculation, one rerun.
    let mut destination = opened();
    super::super::tests::duplicate_molecule(&mut destination);
    let first = destination.tab.doc.science.results[0].attachment;
    rerun(&mut destination, first, "PBE0", 0.1);
    let before = destination.tab.doc.clone();
    let ids = reshiki::editing::append(&mut destination.tab.doc, &part, Point::default());
    destination.changed(before);
    let pasted = destination
        .tab
        .doc
        .graphics
        .iter()
        .filter(|g| ids.contains(&g.id))
        .find_map(|g| g.uv.as_deref())
        .unwrap();
    assert_eq!(pasted.attachment, None);
    let Link::Outdated(why, newer) = link(&destination.tab.doc, pasted, &Keys::default()) else {
        panic!("a pasted figure is not linked");
    };
    assert_eq!(why, "Not linked to a molecule");
    assert!(newer.is_none(), "a detached figure offers no result");
}

#[tokio::test]
async fn update_from_file_compares_with_the_geometry_the_spectrum_shows() {
    let dir = std::env::temp_dir().join(format!("reshiki-uv-optdimer-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("dimer-opt.out");
    std::fs::write(&path, orca_water(&coordinates(&DIMER), 0.06, 0.25)).unwrap();
    let (mut app, _) = App::new();
    let opened = crate::app::files::read(path).await;
    let _ = app.update(Message::FilePrepared(opened));
    crate::app::files::tests::import_chosen(&mut app, true).await;
    assert!(!app.error, "{}", app.status);
    // The calculation optimized the geometry: its result is 0.6 Å from the start.
    let mut optimized = DIMER;
    optimized[3].1[0] += 0.6;
    let start = app.tab.doc.science.results[0].result.frame;
    let moved = own_frame(&mut app, |frame| frame.positions_angstrom[3][0] += 0.6);
    let stored = &mut app.tab.doc.science.results[0];
    let mut result = (*stored.result).clone();
    (result.frame, result.input_frame) = (moved, Some(start));
    stored.result = Arc::new(result);
    let result = Arc::clone(&stored.result);
    app.xtb_show_result(&result);
    send(
        &mut app,
        XtbAction::Palette(palette::Action::View(View::UvVis)),
    );
    let (curve, _) = placed(&mut app);
    // A rerun at the optimized geometry is the same calculation's molecule.
    update_from(
        &mut app,
        curve,
        "dimer-rerun-opt.out",
        &orca_water(&coordinates(&optimized), 0.06, 0.3),
    )
    .await;
    assert!(!app.error, "{}", app.status);
}

/// An ORCA optimization of water from `start` to `end` with TD-DFT states
/// at the converged geometry.
fn orca_water_opt(start: &str, end: &str) -> String {
    let td = orca_water(end, 0.07, 0.3);
    let td = &td[td.find("TD-DFT EXCITED STATES").unwrap()..];
    format!(
        "                         * O   R   C   A *\nProgram Version 6.1.1\nINPUT FILE\n|  1> ! CAM-B3LYP def2-TZVP Opt\n|  2> %tddft NRoots 2 end\n|  3> * xyz 0 1\n****END OF INPUT****\n
                        *****************************
                        * Geometry Optimization Run *
                        *****************************

CARTESIAN COORDINATES (ANGSTROEM)
---------------------------------
{start}

FINAL SINGLE POINT ENERGY -76.390

                    ***********************HURRAY********************
                    ***        THE OPTIMIZATION HAS CONVERGED     ***
                    *************************************************

                  ***********************************************************
                  *  FINAL ENERGY EVALUATION AT THE STATIONARY POINT        *
                  ***********************************************************

CARTESIAN COORDINATES (ANGSTROEM)
---------------------------------
{end}

{td}"
    )
}

#[test]
fn a_figure_whose_molecule_was_deleted_never_relinks_to_a_reused_attachment() {
    let mut app = opened();
    let (_, figure) = placed(&mut app);
    let own = figure.attachment.unwrap();
    let source = app.tab.doc.science.results[0].clone();
    let attachment = app.tab.doc.science.attachment(own).unwrap().clone();
    // Delete the water: its attachment goes with it.
    let before = app.tab.doc.clone();
    let atoms: Vec<_> = app.tab.doc.atoms.iter().map(|a| a.id).collect();
    app.tab.doc.delete(&atoms);
    app.changed(before);
    assert!(app.tab.doc.science.attachment(own).is_none());
    // The same calculation, attached to a new water, takes the freed ID.
    let o = app.tab.doc.add_atom("O", Point::new(300., 0.));
    app.tab
        .doc
        .science
        .attachments
        .push(reshiki::science::Attachment {
            atoms: vec![Some(o), None, None],
            baseline: reshiki::science::baseline(&app.tab.doc, &[o]),
            ..attachment
        });
    app.tab.doc.science.results.push(source);
    let figure = app
        .tab
        .doc
        .graphics
        .iter()
        .find_map(|g| g.uv.as_deref())
        .unwrap();
    let Link::Outdated(why, None) = link(&app.tab.doc, figure, &Keys::default()) else {
        panic!("the figure of a deleted molecule is not linked");
    };
    assert_eq!(why, "Not linked to a molecule");
}

#[test]
fn a_command_drag_copy_keeps_its_molecule_like_duplicate() {
    let mut app = opened();
    placed(&mut app);
    let ids = app.tab.selected.clone();
    app.edit(crate::canvas::Edit::Duplicate(ids, 90., 0.));
    let (_, copy, _) = app.selected_uv_figure().expect("the copy is selected");
    assert_eq!(
        copy.attachment,
        app.tab.doc.science.results.first().map(|s| s.attachment)
    );
}

#[tokio::test]
async fn update_from_file_takes_a_rerun_that_optimized_its_geometry() {
    let mut app = opened();
    let (curve, _) = placed(&mut app);
    let start = "O 0.0 0.0 0.05\nH 0.9900 0.0 0.0\nH -0.24 0.9266 0.0";
    let end = "O 0.0 0.0 0.01\nH 0.9572 0.0 0.0\nH -0.24 0.9266 0.0";
    update_from(
        &mut app,
        curve,
        "opt-rerun.out",
        &orca_water_opt(start, end),
    )
    .await;
    assert!(!app.error, "{}", app.status);
    let (_, updated, _) = app.selected_uv_figure().unwrap();
    assert_eq!(updated.bands, [[7.0, 0.07], [8.5, 0.3]]);
}

#[tokio::test]
async fn a_file_read_for_a_replaced_drawing_is_dropped() {
    let mut app = opened();
    let (curve, _) = placed(&mut app);
    let (doc, selected) = (app.tab.doc.clone(), app.tab.selected.clone());
    let bands = |app: &App| {
        app.tab
            .doc
            .graphics
            .iter()
            .find_map(|g| g.uv.as_deref())
            .unwrap()
            .bands
            .clone()
    };
    let before = bands(&app);
    let water = "O 0.0 0.0 0.01\nH 0.9572 0.0 0.0\nH -0.24 0.9266 0.0";
    let dir = std::env::temp_dir().join(format!("reshiki-uv-epoch-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("rerun-epoch.out");
    std::fs::write(&path, orca_water(water, 0.06, 0.25)).unwrap();
    let task = app.uv_file_task(
        curve,
        crate::app::files::read_paths(vec![path], crate::app::import::open_limit),
    );
    // The tab's drawing is replaced while the file is read, here by an
    // identical one: same figure ID, same molecule, still selected.
    app.reset_tab();
    app.tab.doc = doc;
    app.tab.selected = selected;
    let mut stream = iced_runtime::task::into_stream(task).unwrap();
    while let Some(action) = stream.next().await {
        if let iced_runtime::Action::Output(message) = action {
            let _ = app.update(message);
        }
    }
    assert_eq!(bands(&app), before, "the replacement drawing is untouched");
}

#[tokio::test]
async fn a_file_read_after_the_drawing_was_edited_is_refused() {
    let mut app = opened();
    let (curve, _) = placed(&mut app);
    let water = "O 0.0 0.0 0.01\nH 0.9572 0.0 0.0\nH -0.24 0.9266 0.0";
    let dir = std::env::temp_dir().join(format!("reshiki-uv-same-id-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("rerun-same-id.out");
    std::fs::write(&path, orca_water(water, 0.06, 0.25)).unwrap();
    let task = app.uv_file_task(
        curve,
        crate::app::files::read_paths(vec![path], crate::app::import::open_limit),
    );
    // Meanwhile the drawing is edited: here the spectrum is replaced under
    // its curve ID, as a delete and paste of another spectrum would.
    let other = vec![[5.0, 0.1]];
    let before = app.tab.doc.clone();
    app.tab
        .doc
        .graphics
        .iter_mut()
        .find_map(|g| g.uv.as_deref_mut())
        .unwrap()
        .bands
        .clone_from(&other);
    app.changed(before);
    let mut stream = iced_runtime::task::into_stream(task).unwrap();
    while let Some(action) = stream.next().await {
        if let iced_runtime::Action::Output(message) = action {
            let _ = app.update(message);
        }
    }
    let figure = app
        .tab
        .doc
        .graphics
        .iter()
        .find_map(|g| g.uv.as_deref())
        .unwrap();
    assert_eq!(figure.bands, other, "the replacement keeps its own bands");
    assert!(app.error);
    assert_eq!(
        app.status,
        "The drawing changed while the file was read · choose it again"
    );
}

/// Starts an Update from file for `curve` with a water rerun and returns
/// the task, so a test can act before the reply arrives.
fn rerun_task(app: &mut App, curve: u64, tag: &str) -> Task<Message> {
    let water = "O 0.0 0.0 0.01\nH 0.9572 0.0 0.0\nH -0.24 0.9266 0.0";
    let dir = std::env::temp_dir().join(format!("reshiki-uv-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("rerun-{tag}.out"));
    std::fs::write(&path, orca_water(water, 0.06, 0.25)).unwrap();
    app.uv_file_task(
        curve,
        crate::app::files::read_paths(vec![path], crate::app::import::open_limit),
    )
}

async fn deliver(app: &mut App, task: Task<Message>) {
    let mut stream = iced_runtime::task::into_stream(task).unwrap();
    while let Some(action) = stream.next().await {
        if let iced_runtime::Action::Output(message) = action {
            let _ = app.update(message);
        }
    }
}

#[tokio::test]
async fn a_rerun_updates_its_own_figure_when_another_spectrum_joins_the_selection() {
    let mut app = opened();
    let (first, _) = placed(&mut app);
    let (second, _) = placed(&mut app);
    assert_ne!(first, second);
    let task = rerun_task(&mut app, second, "two");
    // Shift-select the first spectrum too, ahead of the second.
    app.tab.selected.insert(0, first);
    deliver(&mut app, task).await;
    assert!(!app.error, "{}", app.status);
    let updated: Vec<_> = app
        .tab
        .doc
        .graphics
        .iter()
        .filter_map(|g| g.uv.as_deref())
        .filter(|f| f.bands == [[7.0, 0.06], [8.5, 0.25]])
        .collect();
    assert_eq!(
        updated.len(),
        1,
        "exactly the asked-for spectrum is updated"
    );
}

#[tokio::test]
async fn a_rerun_waits_for_a_label_being_edited() {
    let mut app = opened();
    let (curve, figure) = placed(&mut app);
    let label = figure
        .members
        .iter()
        .copied()
        .find(|id| app.tab.doc.annotations.iter().any(|a| a.id == *id))
        .unwrap();
    let task = rerun_task(&mut app, curve, "label");
    let _ = app.begin_text(label);
    assert!(app.tab.inline_text.is_some());
    deliver(&mut app, task).await;
    assert!(app.error);
    assert_eq!(
        app.status,
        "Finish editing the label, then choose the file again"
    );
    assert!(app.tab.inline_text.is_some(), "the edit is still open");
    assert!(app.tab.doc.annotations.iter().any(|a| a.id == label));
}

#[tokio::test]
async fn a_file_read_while_the_spectrum_is_deselected_still_updates_it() {
    let mut app = opened();
    let (curve, _) = placed(&mut app);
    let water = "O 0.0 0.0 0.01\nH 0.9572 0.0 0.0\nH -0.24 0.9266 0.0";
    let dir = std::env::temp_dir().join(format!("reshiki-uv-deselect-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("rerun-deselect.out");
    std::fs::write(&path, orca_water(water, 0.06, 0.25)).unwrap();
    let task = app.uv_file_task(
        curve,
        crate::app::files::read_paths(vec![path], crate::app::import::open_limit),
    );
    app.tab.selected.clear();
    let mut stream = iced_runtime::task::into_stream(task).unwrap();
    while let Some(action) = stream.next().await {
        if let iced_runtime::Action::Output(message) = action {
            let _ = app.update(message);
        }
    }
    assert!(!app.error, "{}", app.status);
    let figure = app
        .tab
        .doc
        .graphics
        .iter()
        .find_map(|g| g.uv.as_deref())
        .unwrap();
    assert_eq!(figure.bands, [[7.0, 0.06], [8.5, 0.25]]);
}

#[tokio::test]
async fn a_file_read_while_another_drawing_is_in_front_updates_its_own_figure() {
    let mut app = opened();
    let (curve, _) = placed(&mut app);
    let source = app.tab.id;
    let water = "O 0.0 0.0 0.01\nH 0.9572 0.0 0.0\nH -0.24 0.9266 0.0";
    let dir = std::env::temp_dir().join(format!("reshiki-uv-tabs-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("rerun-tabs.out");
    std::fs::write(&path, orca_water(water, 0.06, 0.25)).unwrap();
    let task = app.uv_file_task(
        curve,
        crate::app::files::read_paths(vec![path], crate::app::import::open_limit),
    );
    // Another drawing comes to the front while the file is read.
    app.add_tab();
    let front = app.tab.id;
    assert_ne!(front, source);
    let mut stream = iced_runtime::task::into_stream(task).unwrap();
    while let Some(action) = stream.next().await {
        if let iced_runtime::Action::Output(message) = action {
            let _ = app.update(message);
        }
    }
    assert!(
        app.tab.doc.graphics.is_empty(),
        "the front drawing is untouched"
    );
    app.select_tab(app.tab_index(source).unwrap());
    let figure = app
        .tab
        .doc
        .graphics
        .iter()
        .find_map(|g| g.uv.as_deref())
        .unwrap();
    assert_eq!(figure.bands, [[7.0, 0.06], [8.5, 0.25]]);
}

#[test]
fn a_narrow_band_peaks_at_the_same_exact_height_in_the_tab_and_the_figure() {
    // 0.1 eV wide at 100 nm on a 50–2000 nm axis: narrower than the grid step.
    let figure = UvFigure {
        bands: vec![[HC_EV_NM / 100.3, 0.5]],
        width_ev: 0.1,
        from_nm: 50.,
        to_nm: 2000.,
        auto_range: false,
        ..UvFigure::default()
    };
    let (top, dense, _) = tops(&figure);
    // An eighth of a width apart, the grid comes within 0.4% of the peak.
    assert!((dense - top).abs() <= 0.004 * dense, "{top} vs {dense}");
}

#[test]
fn every_transition_is_plotted_copied_and_placed() {
    let mut app = opened();
    let many: Vec<_> = (0..1200u32)
        .map(|i| {
            let f = if i == 1100 {
                0.9
            } else {
                0.001 + f64::from(i % 7) * 1e-4
            };
            state(i + 1, 1, 6. + f64::from(i) * 0.002, Some(f), &[])
        })
        .collect();
    with_states(&mut app, many, "CAM-B3LYP");
    let chart = chart_of(&app);
    assert_eq!(chart.figure.bands.len(), 1200);
    let result = Arc::clone(&app.xtb_shown().unwrap().stored.result);
    assert_eq!(table(&chart, &result.excited_states).lines().count(), 1201);
    let (_, figure) = placed(&mut app);
    assert_eq!(figure.bands, chart.figure.bands);
    assert_eq!(
        app.status,
        format!("Placed the UV-Vis spectrum · {} undoes", undo_key())
    );
    assert!(matches!(
        link(&app.tab.doc, &figure, &Keys::default()),
        Link::Current(None, None)
    ));
}

#[test]
fn past_the_stored_limit_a_figure_keeps_the_strongest_overall() {
    let total = UvFigure::MAX_BANDS + 5;
    let bands: Vec<_> = (0..total)
        .map(|i| [2. + i as f64 * 1e-4, if i == 7 { 0.9 } else { 0.01 }])
        .collect();
    let (stored, note) = kept(bands.clone());
    assert_eq!(stored.len(), UvFigure::MAX_BANDS);
    assert!(stored.contains(&bands[7]), "the strongest is kept");
    assert!(stored.is_sorted_by(|a, b| a[0] <= b[0]), "in their order");
    assert_eq!(
        note.map(kept_text).as_deref(),
        Some("Shows the strongest 20000 of 20005 transitions")
    );
    assert_eq!(kept(bands[..10].to_vec()), (bands[..10].to_vec(), None));
}

/// The tallest ε the plot draws, the true peak from a dense evaluation,
/// and the plot's x range as its curve ends.
fn tops(figure: &UvFigure) -> (f64, f64, [f64; 2]) {
    let plot = Plot::new(figure);
    let top = plot.curve.iter().map(|p| p[1]).fold(0., f64::max);
    let wavelengths: Vec<_> = (0..200_000)
        .map(|i| figure.from_nm + (figure.to_nm - figure.from_nm) * f64::from(i) / 199_999.)
        .collect();
    let states: Vec<_> = figure
        .bands
        .iter()
        .enumerate()
        .map(|(i, &[e, f])| state(i as u32 + 1, 1, e, Some(f), &[]))
        .collect();
    let dense = reshiki::qcdata::uv_vis::broaden_curve(
        &states,
        &wavelengths,
        Broadening {
            shape: figure.shape,
            width_ev: figure.width_ev,
        },
    )
    .unwrap()
    .iter()
    .map(|p| p.molar_absorptivity)
    .fold(0., f64::max);
    let ends = [plot.curve[0][0], plot.curve.last().unwrap()[0]];
    (top, dense, ends)
}

#[test]
fn an_energy_axis_samples_its_right_end_and_agrees_between_tab_and_image() {
    let figure = UvFigure {
        bands: vec![[24.311, 0.5]],
        width_ev: 0.4,
        from_nm: 51.,
        to_nm: 1000.,
        energy_axis: true,
        auto_range: false,
        ..UvFigure::default()
    };
    let (top, dense, ends) = tops(&figure);
    // The tab and every picture draw this one plot.
    assert_eq!(
        ends,
        [HC_EV_NM / 1000., HC_EV_NM / 51.],
        "both ends are sampled"
    );
    assert!((dense - top).abs() <= 0.004 * dense, "{top} vs {dense}");
}

#[test]
fn overlapping_bands_peak_at_the_same_height_in_tab_and_image() {
    let figure = UvFigure {
        bands: vec![[7.0, 0.3], [7.4, 0.3]],
        width_ev: 0.4,
        from_nm: 50.,
        to_nm: 2000.,
        auto_range: false,
        ..UvFigure::default()
    };
    let (top, dense, ends) = tops(&figure);
    assert_eq!(ends, [50., 2000.]);
    assert!((dense - top).abs() <= 0.004 * dense, "{top} vs {dense}");
}

#[test]
fn the_tab_and_a_picture_draw_the_same_plot() {
    let app = opened();
    let chart = chart_of(&app);
    let (_, figure, _) = app.xtb_uv_figure().unwrap();
    assert_eq!(chart.plot, Plot::new(&figure));
}

/// Broadening cost for 10,000 transitions; run in release with --nocapture.
#[test]
#[ignore = "Timing; run in release with --nocapture"]
fn manual_broadening_cost() {
    let bands: Vec<_> = (0..10_000u32)
        .map(|i| [2. + f64::from(i) * 0.001, 0.001 + f64::from(i % 13) * 1e-3])
        .collect();
    for (shape, width, label) in [
        (LineShape::Gaussian, 0.4, "Gaussian 0.40 eV"),
        (LineShape::Gaussian, 0.1, "Gaussian 0.10 eV"),
        (LineShape::Lorentzian, 0.4, "Lorentzian 0.40 eV"),
        (LineShape::Lorentzian, 0.1, "Lorentzian 0.10 eV"),
    ] {
        let figure = UvFigure {
            bands: bands.clone(),
            shape,
            width_ev: width,
            from_nm: 100.,
            to_nm: 700.,
            auto_range: false,
            ..UvFigure::default()
        };
        let started = std::time::Instant::now();
        let plot = Plot::new(&figure);
        println!(
            "BROADEN 10000 transitions, {label}: {:?} for {} samples",
            started.elapsed(),
            plot.curve.len()
        );
    }
}

#[test]
fn strong_bands_just_outside_the_range_never_crowd_out_visible_ones() {
    let mut app = opened();
    let mut many = states();
    // A thousand stronger bands just past 220 nm, within a few widths of it.
    many.extend((0..1000u32).map(|i| state(10 + i, 1, 5.4 + f64::from(i) * 1e-4, Some(1.), &[])));
    with_states(&mut app, many, "CAM-B3LYP");
    uv(&mut app, Action::From("120".into()));
    uv(&mut app, Action::To("220".into()));
    let (_, figure, note) = app.xtb_uv_figure().unwrap();
    for visible in [[7.0, 0.05], [8.5, 0.2]] {
        assert!(figure.bands.contains(&visible), "{visible:?} is drawn");
    }
    assert_eq!(note, None);
}

#[test]
fn a_range_edit_on_a_large_placed_figure_keeps_its_bands_and_link() {
    let mut app = opened();
    let many: Vec<_> = (0..1200u32)
        .map(|i| {
            state(
                i + 1,
                1,
                6. + f64::from(i) * 0.002,
                Some(0.001 + f64::from(i % 7) * 1e-4),
                &[],
            )
        })
        .collect();
    with_states(&mut app, many, "CAM-B3LYP");
    let (curve, _) = placed(&mut app);
    uv(
        &mut app,
        Action::Figure(curve, FigureEdit::From("150".into())),
    );
    let (curve, ..) = app.selected_uv_figure().unwrap();
    uv(
        &mut app,
        Action::Figure(curve, FigureEdit::To("190".into())),
    );
    let (_, figure, _) = app.selected_uv_figure().unwrap();
    assert_eq!((figure.from_nm, figure.to_nm), (150., 190.));
    assert_eq!(figure.bands.len(), 1200, "every transition stays stored");
    assert!(matches!(
        link(&app.tab.doc, figure, &Keys::default()),
        Link::Current(_, None)
    ));
}
