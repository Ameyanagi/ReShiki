//! The UV-Vis tab on a water result given excited states by hand.
use super::super::tests::{MOVED, START, event, optfreq, send, water};
use super::super::{Action as XtbAction, CalcTask, palette, run};
use super::*;
use crate::app::figure_export::Kind;
use iced::futures::StreamExt;
use iced::{Rectangle, Size};
use reshiki::qcdata::{Beta, OrbitalSet, Orbitals};

fn uv(app: &mut App, action: Action) {
    send(app, XtbAction::UvVis(action));
}

fn state(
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
    }
}

/// T1 (dark), S1 (HOMO→LUMO) and S2 (HOMO−1→LUMO with a minor pair) on
/// water's four occupied and two virtual levels.
fn states() -> Vec<ExcitedState> {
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

fn with_states(app: &mut App, excited: Vec<ExcitedState>, method: &str) {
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
fn opened() -> App {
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

fn chart_of(app: &App) -> Arc<Chart> {
    let shown = app.xtb_shown().unwrap();
    app.xtb_uv_chart(&shown.stored.result)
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
        assert_eq!(view::picked(Arc::clone(&chart), bounds, at), Some(band));
        let off = iced::Point::new(at.x + 20., at.y);
        assert_ne!(view::picked(Arc::clone(&chart), bounds, off), Some(band));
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
    uv(&mut app, Action::Select(2));
    assert_eq!(app.tab.xtb.uv_vis.selected, Some(2));
    assert_eq!(
        app.status,
        "S2 · 8.50 eV · 146 nm · f 0.200 · HOMO−1→LUMO 80%"
    );
    let result = Arc::clone(&app.xtb_shown().unwrap().stored.result);
    let columns = columns(&result);
    let listed: Vec<_> = pairs(&result.excited_states[2])
        .into_iter()
        .map(|(config, weight)| pair_text(&columns, config, weight))
        .collect();
    // Pairs under 5% are left out.
    assert_eq!(listed, ["HOMO−1→LUMO 80%", "HOMO→LUMO+1 15%"]);
    // Without shapes, the pairs show as text with the file to add.
    let _ = app.view();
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
    assert_eq!(rows[0], "State\tλ (nm)\tE (eV)\tε (M⁻¹ cm⁻¹)\tf");
    assert!(rows[1].starts_with("S1\t177.1\t7.000\t"), "{}", rows[1]);
    assert!(rows[2].starts_with("S2\t145.9\t8.500\t") && rows[2].ends_with("\t0.200"));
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
fn a_placed_figure_has_both_axes_and_follows_its_calculation() {
    let mut app = opened();
    let before = app.tab.doc.clone();
    let (id, figure) = placed(&mut app);
    assert_eq!(app.status, "Placed the UV-Vis spectrum · ⌘Z undoes");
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
    assert!(matches!(link(&app.tab.doc, &figure), Link::Current));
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
    let Link::Outdated(why, Some(_)) = link(&app.tab.doc, &figure) else {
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
    assert!(matches!(link(&app.tab.doc, updated), Link::Current));

    // Removing the calculation leaves it Outdated with nothing to update from.
    app.tab.doc.science.results.clear();
    let (_, figure, _) = app.selected_uv_figure().unwrap();
    assert!(matches!(
        link(&app.tab.doc, figure),
        Link::Outdated(_, None)
    ));

    app.tab.doc = before;
}

#[test]
fn a_moved_molecule_outdates_the_figure() {
    let mut app = opened();
    let (_, figure) = placed(&mut app);
    let atom = app.tab.doc.atoms[0].id;
    app.tab.doc.atom_mut(atom).unwrap().element = "S".into();
    let Link::Outdated(why, None) = link(&app.tab.doc, &figure) else {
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
    let chart = state.chart(&result, &columns(&result));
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
