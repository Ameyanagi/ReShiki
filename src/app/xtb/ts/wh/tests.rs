//! The bundled examples through the app: open, scan from a fixture replay, read the
//! verdict, switch on light, place and export. The replay stands in for the worker.
use super::super::orbital_diagram::{self, Action as DiagramAction, Plot, symmetry};
use super::super::{Action as TsAction, review};
use super::*;
use crate::app::shortcut_examples::ScanExample;
use crate::app::xtb::Action as XtbAction;
use reshiki::document::Document;
use reshiki::qcdata::walsh::{CharacterTrack, OrbitalFrame, Spectrum, WalshDiagram};
use reshiki::qcdata::{
    BasisSet, IrcEndpoint, IrcPath, MappedAtom, RunSummary, Settings, Status, Trajectory,
    TransitionStateMapping, TransitionStateRun, XtbMethod,
};
use reshiki_xtb_jobs::wh::Scan;
use serde::Deserialize;
use std::sync::Arc;

// The scan fixtures as stand-in transition-state paths, in the Symmetry view.
mod irc;

#[derive(Deserialize)]
struct Fixture {
    numbers: Vec<u8>,
    basis: BasisSet,
    forming: Vec<[usize; 2]>,
    start: Vec<[f64; 3]>,
    end: Vec<[f64; 3]>,
    frames: Vec<Sample>,
    tracks: Vec<Vec<u32>>,
}

#[derive(Deserialize)]
struct Sample {
    r: f64,
    energy: f64,
    e: Vec<f64>,
    q: Vec<f64>,
    c: Vec<Vec<f32>>,
}

fn fixture(example: ScanExample) -> Fixture {
    let bytes: &[u8] = match example {
        ScanExample::Cycloaddition => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/crates/qcdata/tests/fixtures/wh-ethylene-ethylene.json.zlib"
        )),
        ScanExample::DielsAlder => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/crates/qcdata/tests/fixtures/wh-butadiene-ethylene.json.zlib"
        )),
    };
    let raw = miniz_oxide::inflate::decompress_to_vec_zlib(bytes).unwrap();
    serde_json::from_slice(&raw).unwrap()
}

/// The example's scan as `wh::calculate` returns it, rebuilt from the recorded worker
/// spectra: the drawing's product launch, the reference, reactant and product frames,
/// and a path whose diagram carries the measured mirror labels.
pub(in crate::app) fn replay(doc: &Document, example: ScanExample) -> Scan {
    let f = fixture(example);
    let reaction = &doc.reactions[0];
    let mut launch = reshiki::science::launch(doc, reaction.products[0].atoms[0], 0, 1).unwrap();
    assert_eq!(
        launch.frame.numbers, f.numbers,
        "fixture order is the product launch"
    );
    let masses: Vec<f64> = f
        .numbers
        .iter()
        .map(|&z| reshiki::chemistry::ELEMENTS[usize::from(z)].average_mass_amu())
        .collect();
    Arc::make_mut(&mut launch.frame)
        .masses_amu
        .clone_from(&masses);
    let samples = f.frames.len();
    let (mut positions, mut energies, mut distances, mut frames) = (vec![], vec![], vec![], vec![]);
    for (k, s) in f.frames.into_iter().enumerate() {
        let t = k as f64 / (samples - 1) as f64;
        positions.extend(
            f.start
                .iter()
                .zip(&f.end)
                .flat_map(|(a, b)| (0..3).map(move |i| (1. - t) * a[i] + t * b[i])),
        );
        energies.push(s.energy);
        distances.push(s.r);
        frames.push(OrbitalFrame {
            path_index: k,
            coordinate: s.r,
            basis: Some(f.basis.clone()),
            channels: vec![Spectrum {
                energies_hartree: s.e,
                occupations: s.q,
                coefficients: s.c.into_iter().flatten().collect(),
                shared_beta: vec![],
            }],
        });
    }
    let trajectory = Trajectory {
        numbers: f.numbers.clone(),
        isotopes: vec![],
        masses_amu: masses,
        charge: 0,
        multiplicity: 1,
        positions_angstrom: positions,
        energies_hartree: energies,
        labels: vec![],
        minimizer_energies_hartree: vec![],
        cluster_sizes: vec![],
        rmsd_to_best_angstrom: vec![],
    };
    let ts_index = samples / 2;
    let path = IrcPath {
        arc_lengths_sqrt_amu_bohr: IrcPath::geometric_arc_lengths(&trajectory, ts_index).unwrap(),
        trajectory,
        neb_arc_lengths_sqrt_amu_bohr: vec![],
        forming_distances_angstrom: distances,
        product_projection_angstrom: None,
        orbitals: Default::default(),
        orbital_geometries: vec![],
        ts_index,
        reached: [IrcEndpoint::Reactant, IrcEndpoint::Product],
        completed: [true; 2],
        relaxed_ends: None,
    };
    let mut diagram = WalshDiagram::new(frames);
    diagram.tracks = f
        .tracks
        .into_iter()
        .map(|levels| CharacterTrack {
            channel: 0,
            levels,
            steps: vec![],
            character: None,
            start_character: None,
            end_character: None,
        })
        .collect();
    diagram.label_scan(&path, &f.forming, || false).unwrap();
    path.orbitals.publish(Arc::new(diagram));
    let scan_frames: Vec<_> = [ts_index, 0, samples - 1]
        .map(|k| path.frame(k).unwrap())
        .into();
    let mapped = |i: usize| {
        let atom = doc.atom(launch.atoms[i].unwrap()).unwrap();
        MappedAtom {
            element: atom.element.clone(),
            number: atom.map_num,
        }
    };
    let energies = path.trajectory.energies_hartree.clone();
    let metadata = TransitionStateRun {
        independent_endpoints: None,
        separated_reactants_hartree: None,
        method: XtbMethod::Gfn2Xtb,
        arrow: Some(reaction.arrow),
        refined_from: None,
        context: None,
        free_energy: false,
        endpoint_energies_hartree: Some([energies[0], *energies.last().unwrap()]),
        endpoint_thermo: None,
        reached_positions_angstrom: vec![],
        saddle_converged: false,
        imaginary: 0,
        imaginary_cm1: None,
        climbing_image: 0,
        mapping: TransitionStateMapping {
            formed: f
                .forming
                .iter()
                .map(|&[a, b]| [mapped(a), mapped(b)])
                .collect(),
            broken: vec![],
            hydrogen_moves: vec![],
            automatic: false,
        },
        forming_bonds: f.forming,
        breaking_bonds: vec![],
        diagnostics: vec![],
        irc: Some(path),
    };
    let mut result = reshiki_xtb_jobs::run::example_computed(energies[ts_index], 1.)
        .to_calc_result(
            &scan_frames[0],
            CalcTask::Energy,
            &reshiki_xtb_jobs::run::example_engine(),
            None,
        )
        .unwrap();
    result.settings = Settings::Xtb(reshiki_xtb_jobs::wh::settings());
    result.status = Status::Converged;
    result.input_frame = Some(launch.frame.hash());
    result.task = CalcTask::FormingBondScan;
    result.endpoints = Some(reshiki::qcdata::Endpoints {
        reactant: scan_frames[1].hash(),
        product: scan_frames[2].hash(),
    });
    result.run = Some(RunSummary {
        seconds: 1.,
        scf_iterations: vec![],
        finished: None,
        search: None,
        transition_state: Some(Box::new(metadata)),
    });
    result.validate(&scan_frames[0]).unwrap();
    Scan {
        launch,
        frames: scan_frames,
        result,
    }
}

fn send(app: &mut App, action: TsAction) {
    let _ = app.update(Message::Xtb(XtbAction::Ts(action)));
}

/// Open an example as Help does. It lands on the review with Scan enabled.
pub(in crate::app) fn opened(example: ScanExample) -> App {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let _ = app.update(Message::OpenScanExample(example));
    app
}

/// Open, click Scan forming bonds, and finish the scan from the fixture.
pub(in crate::app) fn scanned(example: ScanExample) -> (App, Arc<reshiki::qcdata::CalcResult>) {
    scanned_with(example, |_| {})
}

fn scanned_with(
    example: ScanExample,
    edit: impl FnOnce(&mut Scan),
) -> (App, Arc<reshiki::qcdata::CalcResult>) {
    let mut app = opened(example);
    send(&mut app, TsAction::ReviewSheet(review::Action::Scan));
    let serial = app.tab.xtb.scan.as_ref().expect("scan running").serial;
    let mut scan = replay(&app.tab.doc, example);
    edit(&mut scan);
    send(
        &mut app,
        TsAction::Scan(Action::Done(serial, Ok(Arc::new(scan)))),
    );
    assert!(!app.error, "{}", app.status);
    let result = app.tab.doc.science.results.last().unwrap().result.clone();
    (app, result)
}

fn chart(app: &App, result: &reshiki::qcdata::CalcResult) -> orbital_diagram::Chart {
    app.xtb_orbital_chart(result, None, true, false).unwrap().0
}

#[test]
fn examples_open_at_the_review_one_click_from_the_scan() {
    for example in ScanExample::ALL {
        let mut app = opened(example);
        assert_eq!(app.document_name(), example.name());
        assert!(!app.dirty(), "pinning the bundled map is not an edit");
        let dialog = app.tab.xtb.ts_review.as_ref().expect("review open");
        assert!(app.ts_review_visible());
        assert_eq!(dialog.scan_ready(), Some(Ok(())));
        // One click: the sheet closes, the dock shows progress and Cancel.
        send(&mut app, TsAction::ReviewSheet(review::Action::Scan));
        assert!(app.tab.xtb.ts_review.is_none());
        assert!(app.xtb_scan_running() && app.xtb_running());
        assert!(app.xtb_scan_progress().is_some());
        let serial = app.tab.xtb.scan.as_ref().unwrap().serial;
        send(&mut app, TsAction::Scan(Action::Progress(serial, 12, 30)));
        assert_eq!(app.tab.xtb.scan.as_ref().unwrap().progress, (12, 30));
        let cancel = app.tab.xtb.scan.as_ref().unwrap().cancel.clone();
        send(&mut app, TsAction::Scan(Action::Cancel));
        assert!(cancel.is_cancelled() && !app.xtb_scan_running());
        // A late answer from the canceled worker changes nothing.
        let scan = replay(&app.tab.doc, example);
        send(
            &mut app,
            TsAction::Scan(Action::Done(serial, Ok(Arc::new(scan)))),
        );
        assert!(app.tab.doc.science.results.is_empty());
    }
}

#[test]
fn a_finished_scan_opens_the_path_tab_with_the_verdict() {
    for example in ScanExample::ALL {
        let (app, result) = scanned(example);
        assert!(is_scan(&result));
        assert_eq!(
            app.tab.xtb.palette.view,
            crate::app::xtb::results::View::Path
        );
        assert!(
            app.xtb_shown()
                .is_some_and(|s| Arc::ptr_eq(&s.stored.result, &result))
        );
        let plot = Plot::of(&result).unwrap();
        assert_eq!(app.status, plot.verdict_text(false));
        assert_eq!(plot.bond.as_deref(), Some("C–C"));
        assert_eq!(plot.axis_labels()[1], "Forming C–C distance (Å)");
        assert!(plot.coordinate(0) > plot.coordinate(plot.samples() - 1));
        assert_eq!(
            app.tab.doc.file_version(),
            reshiki::document::FORMING_DISTANCE_SCAN
        );
    }
}

#[test]
fn the_engine_verdict_is_shown_with_its_mark() {
    use reshiki::qcdata::walsh::symmetry::Verdict;
    // Only what the fixtures assert: the [2+2] ground state is forbidden at
    // about 2.27 Å; the [4+2] ground state is allowed with a 2.89 eV gap at 2.545 Å.
    let (_, result) = scanned(ScanExample::Cycloaddition);
    let plot = Plot::of(&result).unwrap();
    let verdict = plot.verdict(false);
    let Verdict::Forbidden {
        distance_angstrom,
        ref occupied_label,
        ref virtual_label,
        ..
    } = verdict
    else {
        panic!("{verdict:?}")
    };
    assert!((distance_angstrom - 2.27).abs() < 0.01);
    // Labels over the two named mirrors, as the legend reads them.
    assert_eq!(
        (occupied_label.as_str(), virtual_label.as_str()),
        ("SA", "AS")
    );
    assert!(
        plot.verdict_text(false)
            .starts_with("Symmetry-forbidden (thermal)")
    );
    assert!(
        plot.verdict_text(false)
            .contains("occupied SA, crosses empty AS at 2.27\u{a0}Å")
    );
    assert!(matches!(
        plot.mark(&verdict, false),
        Some(symmetry::Mark::Crossing { distance, .. }) if distance == distance_angstrom
    ));

    let (_, result) = scanned(ScanExample::DielsAlder);
    let plot = Plot::of(&result).unwrap();
    let verdict = plot.verdict(false);
    assert!(
        matches!(verdict, Verdict::Allowed { smallest_gap_ev, .. } if (smallest_gap_ev - 2.887).abs() < 0.001),
        "{verdict:?}"
    );
    assert_eq!(
        plot.verdict_text(false),
        "Symmetry-allowed · every occupied orbital stays occupied (smallest gap 2.89\u{a0}eV)"
    );
    let Some(symmetry::Mark::Gap { sample, ev }) = plot.mark(&verdict, false) else {
        panic!("the smallest gap is marked")
    };
    assert!(
        (plot.coordinate(sample) - 2.545).abs() < 0.001 && ev == 2.8868688760837196_f64.min(ev)
    );
}

/// A line's label, hovered near the smallest gap, keeps off its bracket and value.
#[test]
fn a_line_label_keeps_off_the_gap_marker() {
    use iced::{Point, Size};
    let (app, result) = scanned(ScanExample::DielsAlder);
    let chart = app
        .xtb_orbital_chart(&result, app.xtb_irc_frame(), true, false)
        .unwrap()
        .0;
    let bounds = Size::new(560., 300.);
    let axes = chart.axes(bounds);
    let gap = chart.gap_box(&axes).expect("the smallest gap is marked");
    // Along the bracket's lower end, the HOMO line, on both sides of it.
    let (x, y) = (gap.x + gap.width / 2., gap.y + gap.height);
    let tips: Vec<_> = (-24..=24)
        .flat_map(|dx| (-30..=30).map(move |dy| Point::new(x + dx as f32 * 2., y + dy as f32)))
        .filter_map(|point| {
            chart
                .hover_tip(bounds, point, Some(gap))
                .map(|tip| (point, tip.0))
        })
        .collect();
    assert!(!tips.is_empty(), "the lines near the gap are hovered");
    for (point, tip) in tips {
        assert!(!tip.intersects(&gap), "{point:?}: {tip:?} covers {gap:?}");
    }
}

#[test]
fn lines_are_colored_by_mirror_label() {
    let (_, result) = scanned(ScanExample::Cycloaddition);
    let plot = Plot::of(&result).unwrap();
    assert_eq!(
        plot.mirrors.iter().map(|m| m.1).collect::<Vec<_>>(),
        [symmetry::BETWEEN_BONDS, symmetry::BETWEEN_REACTANTS]
    );
    let (labels, meaning) = plot.legend().unwrap();
    assert_eq!(labels, ["SS", "SA", "AS", "AA"]);
    assert_eq!(
        meaning,
        "S · symmetric, A · antisymmetric — 1st letter: mirror between the forming bonds, 2nd: between the reactants"
    );
    let homo = plot.diagram.scan_homo().unwrap();
    let track = plot.track_at(0, homo).unwrap();
    assert_eq!(plot.segment_label(track, 1).as_deref(), Some("SA"));
    assert_eq!(symmetry::hue("SA"), Some(reshiki::palette::Hue::Green));

    let (_, result) = scanned(ScanExample::DielsAlder);
    let plot = Plot::of(&result).unwrap();
    let (labels, meaning) = plot.legend().unwrap();
    assert_eq!(labels, ["S", "A"]);
    assert_eq!(
        meaning,
        "S · symmetric, A · antisymmetric — mirror between the forming bonds"
    );
    // Every track carries S or A at every sample: no grey line in this scan.
    for (id, _) in plot.tracks() {
        for k in 1..plot.samples() {
            let label = plot.segment_label(id, k).unwrap();
            assert!(symmetry::hue(&label).is_some(), "{id} {k} {label}");
        }
    }
}

#[test]
fn light_switch_redraws_occupations_and_the_verdict() {
    let (mut app, result) = scanned(ScanExample::Cycloaddition);
    let ground = chart(&app, &result);
    assert!(!ground.light);
    let homo = ground.plot.diagram.scan_homo().unwrap();
    let [h, l] = [homo, homo + 1].map(|r| ground.plot.track_at(0, r).unwrap());
    assert_eq!(
        (
            ground.plot.electrons(false, h, 0),
            ground.plot.electrons(false, l, 0)
        ),
        (2., 0.)
    );
    let before = ground.plot.verdict_text(false);
    send(
        &mut app,
        TsAction::OrbitalDiagram(DiagramAction::Light(true)),
    );
    let light = chart(&app, &result);
    assert!(light.light);
    assert_eq!(
        (
            light.plot.electrons(true, h, 0),
            light.plot.electrons(true, l, 0)
        ),
        (1., 1.)
    );
    let after = light.plot.verdict_text(true);
    assert_ne!(before, after);
    // The fixture asserts the promoted [2+2] configuration is allowed.
    assert!(after.starts_with("Symmetry-allowed"), "{after}");
    assert_eq!(light.plot.mark(&light.plot.verdict(true), true), None);
    send(
        &mut app,
        TsAction::OrbitalDiagram(DiagramAction::Light(false)),
    );
    assert!(!chart(&app, &result).light);
}

#[test]
fn scan_is_disabled_with_a_reason() {
    use super::super::card::tests::{assign, claisen, diels_alder, molecule};
    let reason = |(doc, arrow): (Document, u64)| {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        app.tab.doc = doc;
        app.tab.selected = vec![arrow];
        let _ = app.xtb_open_scan_review(arrow);
        app.tab
            .xtb
            .ts_review
            .as_ref()
            .unwrap()
            .scan_ready()
            .unwrap()
    };
    // The engine scans two reactants into one or two products.
    const TWO: &str = "Orbitals along the path needs two reactants for now";
    assert_eq!(reason(claisen()), Err(TWO.into()));
    assert_eq!(reason(diels_alder()), Ok(()));
    let (doc, arrow, _) = super::super::tests::sn2();
    assert_eq!(reason((doc, arrow)), Ok(()));
    // Retro-Diels–Alder: only breaks bonds.
    let mut doc = Document::default();
    let ring = molecule(
        &mut doc,
        &(1..=6).map(|n| ("C", n)).collect::<Vec<_>>(),
        &[
            (1, 2, 1),
            (2, 3, 2),
            (3, 4, 1),
            (4, 5, 1),
            (5, 6, 1),
            (6, 1, 1),
        ],
    );
    let diene = molecule(
        &mut doc,
        &[("C", 1), ("C", 2), ("C", 3), ("C", 4)],
        &[(1, 2, 2), (2, 3, 1), (3, 4, 2)],
    );
    let ethylene = molecule(&mut doc, &[("C", 5), ("C", 6)], &[(5, 6, 2)]);
    let arrow = assign(&mut doc, &[&ring], &[&diene, &ethylene]);
    assert_eq!(reason((doc, arrow)), Err(TWO.into()));
    // Unmapped: the review is still matching atoms.
    let (mut doc, arrow) = diels_alder();
    doc.atoms.iter_mut().for_each(|a| a.map_num = 0);
    assert_eq!(
        reason((doc, arrow)),
        Err("Finding atom correspondence…".into())
    );
}

#[test]
fn the_placed_figure_keeps_the_colors_and_the_verdict() {
    use reshiki::graphics::LinePattern;
    use reshiki::palette::{Color, Hue, Row};
    let (mut app, result) = scanned(ScanExample::Cycloaddition);
    let before = app.tab.doc.graphics.len();
    send(&mut app, TsAction::OrbitalDiagram(DiagramAction::Place));
    let doc = &app.tab.doc;
    let placed = &doc.graphics[before..];
    let strokes: Vec<_> = placed
        .iter()
        .map(|g| (g.style.stroke, g.style.pattern))
        .collect();
    for hue in [Hue::Blue, Hue::Green, Hue::Orange, Hue::Red] {
        assert!(
            strokes.contains(&(Color::Palette(hue, Row::Strong), LinePattern::Solid)),
            "{hue:?} filled tracks are drawn"
        );
    }
    assert!(
        strokes.iter().any(|&(_, p)| p == LinePattern::Dashed),
        "empty tracks are dashed"
    );
    let texts: Vec<_> = doc.annotations.iter().map(|a| a.text.as_str()).collect();
    assert!(texts.contains(&"Symmetry-forbidden (thermal)"), "{texts:?}");
    assert!(texts.contains(&"Forming C–C distance (Å)"), "{texts:?}");
    for label in ["SS", "SA", "AS", "AA"] {
        assert!(texts.contains(&label), "{label}: {texts:?}");
    }
    let link = placed[0].orbital_path.as_deref().unwrap();
    assert_eq!(link.result, reshiki::science::result_key(&result));
    assert!(app.outdated_orbital_diagrams().is_empty());
    // Export renders the same figure: its SVG carries the verdict and the key.
    let svg = reshiki::scene::svg(doc);
    for text in ["Symmetry-forbidden (thermal)", "SA", "AS"] {
        assert!(svg.contains(text), "{text}");
    }
    // Light changes the caption of the next placement.
    send(
        &mut app,
        TsAction::OrbitalDiagram(DiagramAction::Light(true)),
    );
    let before = app.tab.doc.annotations.len();
    send(&mut app, TsAction::OrbitalDiagram(DiagramAction::Place));
    let caption: Vec<_> = app.tab.doc.annotations[before..]
        .iter()
        .map(|a| a.text.as_str())
        .collect();
    assert!(caption.iter().any(|t| t.starts_with("Symmetry-allowed")));
    // A teaching figure keeps the caveat, wrapped to the caption width.
    assert!(
        caption.join(" ").contains(symmetry::LIGHT_NOTE),
        "{caption:?}"
    );
    assert!(reshiki::scene::svg(&app.tab.doc).contains("no excited-state calculation"));
}

/// The Path tab in the default 320 pt inspector (288 pt of content): every text
/// stays inside, and with RESHIKI_WH_EVIDENCE_DIR set each state is saved as a PNG.
#[tokio::test]
#[ignore = "Opt-in renderer check: needs a graphics adapter; set RESHIKI_WH_EVIDENCE_DIR for PNGs"]
async fn the_path_tab_fits_the_inspector() {
    use iced::advanced::widget::{Id, Operation, Tree};
    use iced::advanced::{Layout, Renderer as _, layout, renderer::Headless};
    use iced::{Rectangle, Size, Theme, mouse};
    let dir = std::env::var_os("RESHIKI_WH_EVIDENCE_DIR").map(std::path::PathBuf::from);
    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .unwrap();
    let width = 288.;
    for (example, light, name, symmetrized) in [
        (ScanExample::Cycloaddition, false, "ui-2+2-ground", false),
        (ScanExample::Cycloaddition, true, "ui-2+2-light", false),
        (ScanExample::DielsAlder, false, "ui-4+2-ground", false),
        // The note with a 0.03 Å test value; the fixture records no projection.
        (
            ScanExample::DielsAlder,
            false,
            "ui-4+2-symmetrized-note",
            true,
        ),
    ] {
        let (mut app, result) = scanned_with(example, |scan| {
            if symmetrized {
                symmetrize(scan);
            }
        });
        send(
            &mut app,
            TsAction::OrbitalDiagram(DiagramAction::Light(light)),
        );
        // The placed figure as Export writes it.
        if let Some(dir) = &dir {
            std::fs::create_dir_all(dir).unwrap();
            let before = app.tab.doc.clone();
            send(&mut app, TsAction::OrbitalDiagram(DiagramAction::Place));
            let mut figure = reshiki::document::Document::default();
            let placed = app.tab.doc.groups.last().unwrap().members.clone();
            figure.graphics = app
                .tab
                .doc
                .graphics
                .iter()
                .filter(|g| placed.contains(&g.id))
                .cloned()
                .collect();
            figure.annotations = app
                .tab
                .doc
                .annotations
                .iter()
                .filter(|a| placed.contains(&a.id))
                .cloned()
                .collect();
            std::fs::write(
                dir.join(format!("{name}-figure.svg")),
                reshiki::scene::svg(&figure),
            )
            .unwrap();
            // The drag-timing fixture: the figure alone, as one group.
            figure.groups = vec![app.tab.doc.groups.last().unwrap().clone()];
            std::fs::write(
                dir.join(format!("{name}-figure.rsk")),
                figure.file_json().unwrap(),
            )
            .unwrap();
            app.tab.doc = before;
        }
        let shown = app.xtb_shown().unwrap();
        let mut view: Element<'_, Message> =
            iced::widget::container(app.xtb_scan_path(&shown, true))
                .width(width)
                .padding([4, 0])
                .style(|theme: &Theme| iced::widget::container::Style {
                    background: Some(theme.palette().background.into()),
                    ..Default::default()
                })
                .into();
        let mut tree = Tree::new(view.as_widget());
        let limits = layout::Limits::new(Size::ZERO, Size::new(width, 2000.));
        let node = view.as_widget_mut().layout(&mut tree, &renderer, &limits);
        #[derive(Default)]
        struct Texts(Vec<(String, Rectangle)>);
        impl Operation for Texts {
            fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
                operate(self);
            }
            fn text(&mut self, _: Option<&Id>, bounds: Rectangle, content: &str) {
                self.0.push((content.to_owned(), bounds));
            }
        }
        let mut texts = Texts::default();
        view.as_widget_mut()
            .operate(&mut tree, Layout::new(&node), &renderer, &mut texts);
        for (text, bounds) in &texts.0 {
            assert!(
                bounds.x + bounds.width <= width + 0.5,
                "{name} {text}: {bounds:?}"
            );
        }
        let verdict = Plot::of(&result).unwrap().verdict_text(light);
        assert!(
            texts.0.iter().any(|(t, _)| *t == verdict),
            "{name}: {:?}",
            texts.0
        );
        let find = |label: &str| texts.0.iter().find(|(t, _)| t == label).map(|(_, b)| *b);
        let (ground, lit) = (
            find("Ground state").unwrap(),
            find("Light (HOMO→LUMO)").unwrap(),
        );
        assert!(
            (ground.y - lit.y).abs() < 1.,
            "{name}: the switch is one row"
        );
        assert_eq!(
            texts.0.iter().any(|(t, _)| t == symmetry::LIGHT_NOTE),
            light,
            "{name}: the qualitative note shows with light only"
        );
        let Some(dir) = &dir else { continue };
        std::fs::create_dir_all(dir).unwrap();
        let size = node.size();
        renderer.reset(Rectangle::with_size(size));
        view.as_widget().draw(
            &tree,
            &mut renderer,
            &Theme::Light,
            &iced::advanced::renderer::Style::default(),
            Layout::new(&node),
            mouse::Cursor::Unavailable,
            &Rectangle::with_size(size),
        );
        let physical = Size::new((size.width * 2.) as u32, (size.height * 2.) as u32);
        let pixels = Headless::screenshot(&mut renderer, physical, 2., iced::Color::WHITE);
        image::RgbaImage::from_raw(physical.width, physical.height, pixels)
            .unwrap()
            .save(dir.join(format!("{name}.png")))
            .unwrap();
    }
}

/// As the engine records a product it moved onto the mirror, here by 0.03 Å.
fn symmetrize(scan: &mut Scan) {
    let search = scan
        .result
        .run
        .as_mut()
        .and_then(|r| r.transition_state.as_mut())
        .unwrap();
    let path = search.irc.as_mut().unwrap();
    path.product_projection_angstrom = Some(0.03);
    search.diagnostics = path.product_projection_diagnostic().into_iter().collect();
}

#[test]
fn a_symmetrized_product_is_named_on_the_axis_and_under_the_verdict() {
    let (_, result) = scanned_with(ScanExample::DielsAlder, symmetrize);
    let plot = Plot::of(&result).unwrap();
    assert!(
        plot.axis_labels()[2].starts_with("P (symmetrized) · "),
        "{:?}",
        plot.axis_labels()
    );
    let notes = &super::super::saved_search(&result).unwrap().diagnostics;
    assert_eq!(
        notes,
        &[(
            "Product made symmetric for the scan".to_owned(),
            "atoms moved up to 0.03 Å".to_owned()
        )]
    );
}

#[test]
fn a_scan_finishing_in_a_background_tab_lands_in_its_own_tab() {
    let mut app = opened(ScanExample::Cycloaddition);
    send(&mut app, TsAction::ReviewSheet(review::Action::Scan));
    let serial = app.tab.xtb.scan.as_ref().unwrap().serial;
    let scan = replay(&app.tab.doc, ScanExample::Cycloaddition);
    let origin = app.tab.id;
    app.add_tab();
    assert_ne!(app.tab.id, origin);
    for action in [
        Action::Progress(serial, 30, 30),
        Action::Done(serial, Ok(Arc::new(scan))),
    ] {
        let _ = app.update(Message::Tab(
            origin,
            Box::new(Message::Xtb(XtbAction::Ts(TsAction::Scan(action)))),
        ));
    }
    let background = app.tabs.background.iter().find(|t| t.id == origin).unwrap();
    assert!(background.xtb.scan.is_none());
    assert_eq!(background.doc.science.results.len(), 1);
    assert!(app.tab.doc.science.results.is_empty());
}

#[test]
fn editing_a_reactant_the_map_or_the_arrow_outdates_the_scan() {
    let fresh = || {
        let (mut app, result) = scanned(ScanExample::Cycloaddition);
        send(&mut app, TsAction::OrbitalDiagram(DiagramAction::Place));
        (app, result)
    };
    let current = |app: &App| {
        let stored = &app.tab.doc.science.results[0];
        app.xtb_stored_current((0, stored))
    };
    let (app, _) = fresh();
    assert!(current(&app));
    assert!(app.outdated_orbital_diagrams().is_empty());
    type Edit = fn(&mut Document);
    let edits: [(&str, Edit); 3] = [
        ("a reactant atom", |doc| {
            let id = doc.reactions[0].reactants[0].atoms[0];
            doc.atom_mut(id).unwrap().element = "N".into();
        }),
        // Trade map numbers across the reactants, so other bonds form.
        ("the map", |doc| {
            let [a, b] = [0, 1].map(|r| doc.reactions[0].reactants[r].atoms[0]);
            let (ma, mb) = (doc.atom(a).unwrap().map_num, doc.atom(b).unwrap().map_num);
            doc.atom_mut(a).unwrap().map_num = mb;
            doc.atom_mut(b).unwrap().map_num = ma;
        }),
        ("the arrow", |doc| {
            let arrow = doc.reactions[0].arrow;
            doc.arrows.retain(|a| a.id != arrow);
            doc.reactions.clear();
        }),
    ];
    for (what, edit) in edits {
        let (mut app, _) = fresh();
        let before = app.tab.doc.clone();
        edit(&mut app.tab.doc);
        app.changed(before);
        assert!(!current(&app), "{what}");
        assert!(!app.outdated_orbital_diagrams().is_empty(), "{what}");
    }
}

#[test]
fn reviewed_charges_go_to_the_scan() {
    let mut app = opened(ScanExample::DielsAlder);
    let reaction = &app.tab.doc.reactions[0];
    let last = reaction.reactants.len() + reaction.products.len() - 1;
    for index in [0, last] {
        send(
            &mut app,
            TsAction::ReviewSheet(review::Action::Charge(index, "2".into())),
        );
    }
    let dialog = app.tab.xtb.ts_review.as_ref().unwrap();
    let charges = review::scan_charges(dialog);
    let product = &app.tab.doc.reactions[0].products[0].atoms;
    assert!(
        charges.iter().any(|(atoms, charge)| *charge == 2
            && atoms.len() == product.len()
            && atoms.iter().all(|a| product.contains(a))),
        "{charges:?}"
    );
    assert_eq!(charges.iter().filter(|(_, c)| *c == 2).count(), 2);
}

#[test]
fn a_selected_orbital_keeps_its_occupation_in_light() {
    let (mut app, result) = scanned(ScanExample::Cycloaddition);
    let plot = Plot::of(&result).unwrap();
    let homo = plot.diagram.scan_homo().unwrap();
    let lumo = plot.track_at(0, homo + 1).unwrap();
    assert!(plot.describe(lumo, false).contains(" · empty · "));
    assert!(plot.describe(lumo, true).contains(" · one electron · "));
    send(
        &mut app,
        TsAction::OrbitalDiagram(DiagramAction::Light(true)),
    );
    send(
        &mut app,
        TsAction::OrbitalDiagram(DiagramAction::Select(Some(lumo))),
    );
    // The status line follows the switch.
    assert_eq!(app.status, plot.verdict_text(true));
    let before = app.tab.doc.graphics.len();
    send(&mut app, TsAction::OrbitalDiagram(DiagramAction::Place));
    let texts: Vec<_> = app
        .tab
        .doc
        .annotations
        .iter()
        .map(|a| a.text.as_str())
        .collect();
    assert!(
        texts.iter().any(|t| t.ends_with(" · one electron")),
        "{texts:?}"
    );
    // The highlight is not one thick solid line: its one-electron runs are thin.
    let highlight: Vec<_> = app.tab.doc.graphics[before..]
        .iter()
        .filter(|g| {
            g.style.stroke
                == reshiki::palette::Color::Palette(
                    reshiki::palette::Hue::Blue,
                    reshiki::palette::Row::Strong,
                )
        })
        .map(|g| g.style.width_pt)
        .collect();
    assert!(highlight.len() > 1, "{highlight:?}");
}

#[test]
fn escape_cancels_a_running_scan() {
    let mut app = opened(ScanExample::Cycloaddition);
    send(&mut app, TsAction::ReviewSheet(review::Action::Scan));
    let cancel = app.tab.xtb.scan.as_ref().unwrap().cancel.clone();
    let _ = app.update(Message::Escape);
    assert!(cancel.is_cancelled());
    assert!(!app.xtb_scan_running());
}

#[test]
fn a_new_scan_opens_on_canonical_and_the_arrow_reaches_it_again() {
    let mut app = opened(ScanExample::Cycloaddition);
    app.tab.xtb.orbital_diagram.localized = true;
    send(&mut app, TsAction::ReviewSheet(review::Action::Scan));
    let serial = app.tab.xtb.scan.as_ref().unwrap().serial;
    let scan = replay(&app.tab.doc, ScanExample::Cycloaddition);
    send(
        &mut app,
        TsAction::Scan(Action::Done(serial, Ok(Arc::new(scan)))),
    );
    assert!(!app.tab.xtb.orbital_diagram.localized);
    let result = app.tab.doc.science.results[0].result.clone();
    let arrow = app.tab.doc.reactions[0].arrow;
    assert_eq!(
        app.xtb_scan_for(arrow).as_ref().map(Arc::as_ptr),
        Some(Arc::as_ptr(&result))
    );
    let _ = app.update(Message::Canvas(crate::canvas::Edit::Select(vec![])));
    app.tab.xtb.palette.clear_result();
    let _ = app.update(Message::Canvas(crate::canvas::Edit::Select(vec![arrow])));
    assert!(
        app.xtb_shown()
            .is_some_and(|s| Arc::ptr_eq(&s.stored.result, &result))
    );
}

#[test]
fn numbers_keep_their_units_on_one_line() {
    let (_, result) = scanned(ScanExample::Cycloaddition);
    let plot = Plot::of(&result).unwrap();
    let text = plot.verdict_text(false);
    assert!(
        text.contains("2.27\u{a0}Å") && !text.contains(" Å"),
        "{text}"
    );
    assert!(plot.axis_labels()[0].ends_with("3.60\u{a0}Å"));
}

#[test]
fn example_labels_do_not_overlap() {
    for example in ScanExample::ALL {
        let app = opened(example);
        let boxes: Vec<_> = app
            .tab
            .doc
            .annotations
            .iter()
            .map(|a| {
                let c = a.corners();
                (a.text.clone(), c[0], c[2])
            })
            .collect();
        for (i, (a, lo, hi)) in boxes.iter().enumerate() {
            for (b, lo2, hi2) in &boxes[i + 1..] {
                let apart = hi.x <= lo2.x || hi2.x <= lo.x || hi.y <= lo2.y || hi2.y <= lo.y;
                assert!(
                    apart,
                    "{}: {a:?} {lo:?}–{hi:?} overlaps {b:?} {lo2:?}–{hi2:?}",
                    example.name()
                );
            }
        }
    }
}

#[test]
fn selecting_another_arrow_without_a_result_leaves_the_scan() {
    let (mut app, result) = scanned(ScanExample::Cycloaddition);
    let (claisen, _) = super::super::card::tests::claisen();
    let before = app.tab.doc.clone();
    reshiki::editing::append(
        &mut app.tab.doc,
        &claisen,
        reshiki::document::Point::new(0., 600.),
    );
    app.changed(before);
    let other = app.tab.doc.reactions.last().unwrap().arrow;
    assert_ne!(other, app.tab.doc.reactions[0].arrow);
    let _ = app.update(Message::Canvas(crate::canvas::Edit::Select(vec![other])));
    assert!(
        !app.xtb_shown()
            .is_some_and(|s| Arc::ptr_eq(&s.stored.result, &result)),
        "the dock still shows the other reaction's scan"
    );
}

/// The [2+2] example with a saved transition-state result on its arrow, then a
/// finished scan of the same arrow.
fn scanned_after_a_saved_search() -> (
    App,
    Arc<reshiki::qcdata::CalcResult>,
    Arc<reshiki::qcdata::CalcResult>,
) {
    let mut app = opened(ScanExample::Cycloaddition);
    send(&mut app, TsAction::ReviewSheet(review::Action::Cancel));
    // A stand-in search result on the same arrow and attachment: only its task differs.
    let earlier = replay(&app.tab.doc, ScanExample::Cycloaddition);
    app.xtb_scan_store(&earlier, None);
    let mut stored = app.tab.doc.science.results.pop().unwrap();
    Arc::make_mut(&mut stored.result).task = CalcTask::TransitionState;
    let search = stored.result.clone();
    app.tab.doc.science.results.push(stored);
    app.tab.xtb.palette.clear_result();
    let _ = app.xtb_open_scan_review(app.tab.doc.reactions[0].arrow);
    send(&mut app, TsAction::ReviewSheet(review::Action::Scan));
    let serial = app.tab.xtb.scan.as_ref().unwrap().serial;
    let scan = replay(&app.tab.doc, ScanExample::Cycloaddition);
    send(
        &mut app,
        TsAction::Scan(Action::Done(serial, Ok(Arc::new(scan)))),
    );
    let result = app.tab.doc.science.results.last().unwrap().result.clone();
    assert!(is_scan(&result) && super::super::is_ts(&search));
    (app, search, result)
}

fn shows(app: &App, result: &Arc<reshiki::qcdata::CalcResult>) -> bool {
    app.xtb_shown()
        .is_some_and(|s| Arc::ptr_eq(&s.stored.result, result))
}

#[test]
fn a_finished_scan_stays_shown_over_a_saved_search() {
    let (app, _, scan) = scanned_after_a_saved_search();
    assert!(shows(&app, &scan));
}

#[test]
fn reselecting_opens_the_newest_path_and_the_switch_opens_the_other() {
    use crate::app::xtb::palette::Action as PaletteAction;
    let (mut app, search, scan) = scanned_after_a_saved_search();
    let arrow = app.tab.doc.reactions[0].arrow;
    let reselect = |app: &mut App| {
        let _ = app.update(Message::Canvas(crate::canvas::Edit::Select(vec![])));
        let _ = app.update(Message::Canvas(crate::canvas::Edit::Select(vec![arrow])));
    };
    reselect(&mut app);
    assert!(shows(&app, &scan));
    let shown = app.xtb_shown().unwrap();
    assert!(
        app.xtb_path_switch(&shown).is_some(),
        "both paths: the switch shows"
    );
    // "TS path" opens the search; it stays until the arrow is selected anew.
    let _ = app.update(Message::Xtb(XtbAction::Palette(PaletteAction::Path(
        search.clone(),
    ))));
    assert!(shows(&app, &search));
    assert_eq!(
        app.tab.xtb.palette.view,
        crate::app::xtb::results::View::Path
    );
    app.drawing_revised(false);
    assert!(shows(&app, &search));
    reselect(&mut app);
    assert!(shows(&app, &scan));
}

#[test]
fn show_results_opens_the_newest_path() {
    use crate::app::xtb::palette::Action as PaletteAction;
    let (mut app, _, scan) = scanned_after_a_saved_search();
    let palette = |app: &mut App, action| {
        let _ = app.update(Message::Xtb(XtbAction::Palette(action)));
    };
    palette(&mut app, PaletteAction::Close);
    palette(&mut app, PaletteAction::Show);
    assert!(app.tab.xtb.palette.open);
    assert!(shows(&app, &scan));
}

/// The results card with the "Scan · TS path" switch, at the inspector's 288 pt.
#[tokio::test]
#[ignore = "Opt-in renderer check: needs a graphics adapter; set RESHIKI_WH_EVIDENCE_DIR for a PNG"]
async fn the_path_switch_sits_in_the_results_card() {
    use iced::advanced::widget::{Id, Operation, Tree};
    use iced::advanced::{Layout, Renderer as _, layout, renderer::Headless};
    use iced::{Rectangle, Size, Theme, mouse};
    let (app, _, _) = scanned_after_a_saved_search();
    let width = 288.;
    let mut view: Element<'_, Message> =
        iced::widget::container(app.xtb_inspector_palette().unwrap())
            .width(width)
            .style(|theme: &Theme| iced::widget::container::Style {
                background: Some(theme.palette().background.into()),
                ..Default::default()
            })
            .into();
    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .unwrap();
    let mut tree = Tree::new(view.as_widget());
    let node = view.as_widget_mut().layout(
        &mut tree,
        &renderer,
        &layout::Limits::new(Size::ZERO, Size::new(width, 3000.)),
    );
    #[derive(Default)]
    struct Texts(Vec<(String, Rectangle)>);
    impl Operation for Texts {
        fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
            operate(self);
        }
        fn text(&mut self, _: Option<&Id>, bounds: Rectangle, content: &str) {
            self.0.push((content.to_owned(), bounds));
        }
    }
    let mut texts = Texts::default();
    view.as_widget_mut()
        .operate(&mut tree, Layout::new(&node), &renderer, &mut texts);
    let find = |label: &str| texts.0.iter().find(|(t, _)| t == label).map(|(_, b)| *b);
    let search = find("TS path").unwrap();
    // The card's title reads the same: the switch's button sits on the TS path row.
    let scan = texts
        .0
        .iter()
        .filter(|(t, b)| t == "Orbitals along the path" && (b.y - search.y).abs() < 1.)
        .map(|(_, b)| *b)
        .next()
        .unwrap();
    assert!(
        (scan.y - search.y).abs() < 1. && scan.x < search.x,
        "one row"
    );
    for (text, bounds) in &texts.0 {
        assert!(bounds.x + bounds.width <= width + 0.5, "{text}: {bounds:?}");
    }
    let Some(dir) = std::env::var_os("RESHIKI_WH_EVIDENCE_DIR") else {
        return;
    };
    let size = Size::new(width, node.size().height.min(520.));
    renderer.reset(Rectangle::with_size(size));
    view.as_widget().draw(
        &tree,
        &mut renderer,
        &Theme::Light,
        &iced::advanced::renderer::Style::default(),
        Layout::new(&node),
        mouse::Cursor::Unavailable,
        &Rectangle::with_size(size),
    );
    let physical = Size::new((size.width * 2.) as u32, (size.height * 2.) as u32);
    let pixels = Headless::screenshot(&mut renderer, physical, 2., iced::Color::WHITE);
    image::RgbaImage::from_raw(physical.width, physical.height, pixels)
        .unwrap()
        .save(std::path::Path::new(&dir).join("ui-dock-switch.png"))
        .unwrap();
}

#[test]
fn a_scan_finishing_outdated_shows_the_current_path() {
    let mut app = opened(ScanExample::Cycloaddition);
    send(&mut app, TsAction::ReviewSheet(review::Action::Cancel));
    // A current search stand-in on the arrow.
    let earlier = replay(&app.tab.doc, ScanExample::Cycloaddition);
    app.xtb_scan_store(&earlier, None);
    let arrow = app.tab.doc.reactions[0].arrow;
    let mut stored = app.tab.doc.science.results.pop().unwrap();
    let search = Arc::make_mut(&mut stored.result);
    search.task = CalcTask::TransitionState;
    search
        .run
        .as_mut()
        .and_then(|r| r.transition_state.as_mut())
        .unwrap()
        .context = app.xtb_path_identity(arrow).map(|(c, _)| c);
    let search = stored.result.clone();
    app.tab.doc.science.results.push(stored);
    // Trade map numbers across the reactants, scan that map, restore it while it runs.
    let swap = |app: &mut App| {
        let before = app.tab.doc.clone();
        let doc = &mut app.tab.doc;
        let [a, b] = [0, 1].map(|r| doc.reactions[0].reactants[r].atoms[0]);
        let (ma, mb) = (doc.atom(a).unwrap().map_num, doc.atom(b).unwrap().map_num);
        doc.atom_mut(a).unwrap().map_num = mb;
        doc.atom_mut(b).unwrap().map_num = ma;
        app.changed(before);
    };
    swap(&mut app);
    let _ = app.xtb_open_scan_review(arrow);
    send(&mut app, TsAction::ReviewSheet(review::Action::Scan));
    let serial = app.tab.xtb.scan.as_ref().expect("scan running").serial;
    swap(&mut app);
    let scan = replay(&app.tab.doc, ScanExample::Cycloaddition);
    send(
        &mut app,
        TsAction::Scan(Action::Done(serial, Ok(Arc::new(scan)))),
    );
    let stored_scan = app.tab.doc.science.results.last().unwrap().result.clone();
    assert!(is_scan(&stored_scan));
    assert!(shows(&app, &search), "{}", app.status);
}

/// A scan-only arrow, its dock closed, opens again from the card like a search does.
#[tokio::test]
#[ignore = "Opt-in renderer check: needs a graphics adapter"]
async fn the_card_reopens_a_scan_only_arrow() {
    use crate::app::xtb::palette::Action as PaletteAction;
    let ui = super::super::card::tests::ViewHarness::new().await;
    let (mut app, result) = scanned(ScanExample::Cycloaddition);
    let arrow = app.tab.doc.reactions[0].arrow;
    let _ = app.update(Message::Xtb(XtbAction::Palette(PaletteAction::Close)));
    let _ = app.update(Message::Canvas(crate::canvas::Edit::Select(vec![])));
    let _ = app.update(Message::Canvas(crate::canvas::Edit::Select(vec![arrow])));
    assert!(
        !app.tab.xtb.palette.open,
        "reselecting leaves the dock as a search does"
    );
    let message = ui
        .activate(app.xtb_reaction_card(arrow), "xtb-ts-card-path")
        .expect("the card offers Show path for a scan");
    let _ = app.update(message);
    assert!(app.tab.xtb.palette.open && shows(&app, &result));
}

#[test]
fn the_status_line_follows_the_shown_path() {
    use crate::app::xtb::palette::Action as PaletteAction;
    let (mut app, search, scan) = scanned_after_a_saved_search();
    let path = |app: &mut App, result: &Arc<reshiki::qcdata::CalcResult>| {
        let _ = app.update(Message::Xtb(XtbAction::Palette(PaletteAction::Path(
            result.clone(),
        ))));
    };
    send(
        &mut app,
        TsAction::OrbitalDiagram(DiagramAction::Light(true)),
    );
    let light = Plot::of(&scan).unwrap().verdict_text(true);
    assert_eq!(app.status, light);
    path(&mut app, &search);
    assert!(shows(&app, &search));
    assert_ne!(
        app.status, light,
        "the search's line replaces the scan's verdict"
    );
    path(&mut app, &scan);
    assert!(shows(&app, &scan));
    assert_eq!(
        app.status, light,
        "back on the scan, its shown verdict returns"
    );
}

/// The progress row keeps Cancel whole at the 320 pt inspector (288 pt of content).
#[tokio::test]
#[ignore = "Opt-in renderer check: needs a graphics adapter"]
async fn the_progress_row_fits_the_inspector() {
    use iced::advanced::widget::{Id, Operation, Tree};
    use iced::advanced::{Layout, layout, renderer::Headless};
    use iced::{Rectangle, Size};
    let mut app = opened(ScanExample::Cycloaddition);
    send(&mut app, TsAction::ReviewSheet(review::Action::Scan));
    let serial = app.tab.xtb.scan.as_ref().unwrap().serial;
    send(&mut app, TsAction::Scan(Action::Progress(serial, 13, 30)));
    // 288 pt here; the narrower width stands in for wider system fonts (Windows at 150%).
    let mut natural = None;
    for width in [1000., 288., 200.] {
        let renderer = <iced::Renderer as Headless>::new(
            iced::Font::with_name(reshiki::style::ui_font_family()),
            iced::Pixels(16.),
            None,
        )
        .await
        .unwrap();
        let mut view: Element<'_, Message> =
            iced::widget::container(app.xtb_scan_progress().unwrap())
                .width(width)
                .into();
        let mut tree = Tree::new(view.as_widget());
        let node = view.as_widget_mut().layout(
            &mut tree,
            &renderer,
            &layout::Limits::new(Size::ZERO, Size::new(width, 1000.)),
        );
        #[derive(Default)]
        struct Texts(Vec<(String, Rectangle)>);
        impl Operation for Texts {
            fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
                operate(self);
            }
            fn text(&mut self, _: Option<&Id>, bounds: Rectangle, content: &str) {
                self.0.push((content.to_owned(), bounds));
            }
        }
        let mut texts = Texts::default();
        view.as_widget_mut()
            .operate(&mut tree, Layout::new(&node), &renderer, &mut texts);
        let cancel = texts.0.iter().find(|(t, _)| t == "Cancel").unwrap().1;
        assert!(
            cancel.x + cancel.width <= width + 0.5,
            "{cancel:?}: {:?}",
            texts.0
        );
        // A squeezed button clips its label: it keeps the width it has when wide.
        let natural = *natural.get_or_insert(cancel.width);
        assert!(
            cancel.width + 0.5 >= natural,
            "{width}: Cancel cut to {cancel:?}"
        );
        let status = texts
            .0
            .iter()
            .find(|(t, _)| t.starts_with("Following"))
            .unwrap()
            .1;
        assert!(
            status.x + status.width <= cancel.x,
            "{status:?} runs into {cancel:?}"
        );
    }
}

fn reselect_arrow(app: &mut App) {
    let arrow = app.tab.doc.reactions[0].arrow;
    let _ = app.update(Message::Canvas(crate::canvas::Edit::Select(vec![])));
    let _ = app.update(Message::Canvas(crate::canvas::Edit::Select(vec![arrow])));
}

fn open_path(app: &mut App, result: &Arc<reshiki::qcdata::CalcResult>) {
    let _ = app.update(Message::Xtb(XtbAction::Palette(
        crate::app::xtb::palette::Action::Path(result.clone()),
    )));
}

#[test]
fn the_cards_show_path_brings_the_headline_of_what_it_shows() {
    let (mut app, search, scan) = scanned_after_a_saved_search();
    open_path(&mut app, &search);
    let _ = app.update(Message::Xtb(XtbAction::Palette(
        crate::app::xtb::palette::Action::Close,
    )));
    send(
        &mut app,
        TsAction::Card(super::super::card::Action::ShowPath),
    );
    assert!(shows(&app, &scan));
    assert_eq!(app.status, Plot::of(&scan).unwrap().verdict_text(false));
}

#[test]
fn a_verdict_leaves_with_its_scan() {
    let (mut app, _, scan) = scanned_after_a_saved_search();
    let verdict = Plot::of(&scan).unwrap().verdict_text(false);
    assert_eq!(app.status, verdict);
    let (claisen, _) = super::super::card::tests::claisen();
    let before = app.tab.doc.clone();
    reshiki::editing::append(
        &mut app.tab.doc,
        &claisen,
        reshiki::document::Point::new(0., 600.),
    );
    app.changed(before);
    open_path(&mut app, &scan);
    assert_eq!(app.status, verdict);
    let other = app.tab.doc.reactions.last().unwrap().arrow;
    let _ = app.update(Message::Canvas(crate::canvas::Edit::Select(vec![other])));
    assert!(!shows(&app, &scan));
    assert_ne!(
        app.status, verdict,
        "no other path is shown: its verdict goes"
    );
}

#[test]
fn a_save_error_survives_returning_to_the_drawing() {
    let (mut app, search, _) = scanned_after_a_saved_search();
    open_path(&mut app, &search);
    app.status = "Could not save: the disk is full".into();
    app.error = true;
    reselect_arrow(&mut app);
    let origin = app.tab.id;
    app.add_tab();
    let _ = app.update(Message::Tabs(crate::app::tabs::Action::Select(origin)));
    assert_eq!(app.status, "Could not save: the disk is full");
    assert!(app.error);
}

#[test]
fn scan_progress_survives_reselecting_the_arrow() {
    let (mut app, search, _) = scanned_after_a_saved_search();
    open_path(&mut app, &search);
    let arrow = app.tab.doc.reactions[0].arrow;
    let _ = app.xtb_open_scan_review(arrow);
    send(&mut app, TsAction::ReviewSheet(review::Action::Scan));
    assert!(app.xtb_scan_running());
    assert_eq!(app.status, "Following the path…");
    reselect_arrow(&mut app);
    assert_eq!(app.status, "Following the path…");
}

#[test]
fn selecting_a_reactant_takes_the_verdict_away() {
    let (mut app, result) = scanned(ScanExample::Cycloaddition);
    let verdict = Plot::of(&result).unwrap().verdict_text(false);
    assert_eq!(app.status, verdict);
    let atom = app.tab.doc.reactions[0].reactants[0].atoms[0];
    let _ = app.update(Message::Canvas(crate::canvas::Edit::Select(vec![atom])));
    assert!(!shows(&app, &result));
    assert_ne!(app.status, verdict, "the dock no longer shows the scan");
}

#[test]
fn a_scan_finishing_behind_a_closed_dock_leaves_no_verdict() {
    let mut app = opened(ScanExample::Cycloaddition);
    send(&mut app, TsAction::ReviewSheet(review::Action::Scan));
    let serial = app.tab.xtb.scan.as_ref().unwrap().serial;
    let _ = app.update(Message::Xtb(XtbAction::Palette(
        crate::app::xtb::palette::Action::Close,
    )));
    let _ = app.update(Message::Canvas(crate::canvas::Edit::Select(vec![])));
    let scan = replay(&app.tab.doc, ScanExample::Cycloaddition);
    send(
        &mut app,
        TsAction::Scan(Action::Done(serial, Ok(Arc::new(scan)))),
    );
    let result = app.tab.doc.science.results.last().unwrap().result.clone();
    let verdict = Plot::of(&result).unwrap().verdict_text(false);
    assert_ne!(
        app.status, verdict,
        "an untagged verdict would outlive its scan"
    );
    assert_eq!(app.status, "Orbitals along the path finished");
}

#[test]
fn closing_the_dock_takes_the_verdict_away_before_another_arrow() {
    let (mut app, result) = scanned(ScanExample::Cycloaddition);
    let verdict = Plot::of(&result).unwrap().verdict_text(false);
    assert_eq!(app.status, verdict);
    let (claisen, _) = super::super::card::tests::claisen();
    let before = app.tab.doc.clone();
    reshiki::editing::append(
        &mut app.tab.doc,
        &claisen,
        reshiki::document::Point::new(0., 600.),
    );
    app.changed(before);
    open_path(&mut app, &result);
    assert_eq!(app.status, verdict);
    let _ = app.update(Message::Xtb(XtbAction::Palette(
        crate::app::xtb::palette::Action::Close,
    )));
    assert_ne!(app.status, verdict, "a closed dock shows no verdict");
    let other = app.tab.doc.reactions.last().unwrap().arrow;
    let _ = app.update(Message::Canvas(crate::canvas::Edit::Select(vec![other])));
    assert_ne!(app.status, verdict, "the unscanned arrow has no verdict");
}

#[test]
fn blank_space_between_swapped_tracks_selects_nothing() {
    let (app, result) = scanned(ScanExample::Cycloaddition);
    assert_blank_space_selects_nothing(&chart(&app, &result));
}

/// Clicks on a colored chart's hidden energy-order lines, beyond pick reach of every
/// drawn track, select nothing: there is only empty space. Zoomed in on the [2+2]
/// forbidden crossing, where the swapped tracks spread apart.
pub(in crate::app) fn assert_blank_space_selects_nothing(chart: &orbital_diagram::Chart) {
    use iced::{Point, Size};
    let plot = &chart.plot;
    let (_, scan) = scanned(ScanExample::Cycloaddition);
    let exact = Plot::of(&scan).unwrap();
    let Some(symmetry::Mark::Crossing { energy, .. }) = exact.mark(&exact.verdict(false), false)
    else {
        panic!("the [2+2] scan is forbidden");
    };
    // A wide canvas: a sample step is ~130 px, as in a wide dock zoomed in.
    let axes = orbital_diagram::Axes::new(
        Size::new(4000., 400.),
        plot.span,
        (energy - 0.5, energy + 0.5),
    );
    let at = |k: usize, e: f64| Point::new(axes.x(plot.coordinate(k)), axes.y(e));
    let distance = |p: Point, a: Point, b: Point| {
        let (ab, ap) = (b - a, p - a);
        let t = ((ap.x * ab.x + ap.y * ab.y) / (ab.x * ab.x + ab.y * ab.y)).clamp(0., 1.);
        p.distance(Point::new(a.x + ab.x * t, a.y + ab.y * t))
    };
    // The drawn lines: every track along its character.
    let drawn: Vec<_> = plot
        .tracks()
        .flat_map(|(_, track)| {
            (1..plot.samples()).map(move |k| {
                (
                    at(k - 1, plot.track_energy(track, k - 1)),
                    at(k, plot.track_energy(track, k)),
                )
            })
        })
        .collect();
    // Midpoints of energy-order segments, beyond pick reach of every drawn line:
    // empty space on the screen where two tracks swap rank.
    let blank: Vec<_> = (1..plot.samples())
        .flat_map(|k| (0..plot.levels()).map(move |rank| (k, rank)))
        .map(|(k, rank)| {
            let (a, b) = (
                at(k - 1, plot.energy(k - 1, rank)),
                at(k, plot.energy(k, rank)),
            );
            Point::new((a.x + b.x) / 2., (a.y + b.y) / 2.)
        })
        .filter(|&p| axes.plot.contains(p))
        .filter(|&p| drawn.iter().all(|&(a, b)| distance(p, a, b) > 8.))
        .collect();
    assert!(!blank.is_empty(), "the [2+2] scan swaps ranks");
    for p in blank {
        assert_eq!(chart.pick(&axes, p), None, "{p:?}");
    }
}

/// Clicking a line previews the scan in 3D from the scan's own geometry; the
/// drawing gains no model.
fn assert_previews_in_3d(app: &mut App, atoms: &[Option<u64>]) {
    let models = app.tab.doc.models.len();
    send(app, TsAction::PlayIrc);
    let preview = app
        .xtb_irc_preview()
        .unwrap_or_else(|| panic!("no 3D preview: {}", app.status));
    assert!(
        preview.models.iter().any(|m| m.frame_sources() == atoms),
        "the preview holds every scan atom in scan order"
    );
    // A file-only atom order would not survive the preview's own checks.
    assert!(
        preview
            .models
            .iter()
            .all(|m| m.frame_atom_order.is_empty() || m.is_file_derived())
    );
    assert_eq!(
        app.tab.doc.models.len(),
        models,
        "the drawing gains no model"
    );
}

/// A Diels–Alder scan finished on a drawing with no 3D model, as drawn by
/// hand, so only the scan holds geometry; `draw` adds to it before the end.
fn flat_scan(draw: impl FnOnce(&mut App, &[Option<u64>])) -> (App, Vec<Option<u64>>) {
    let mut app = opened(ScanExample::DielsAlder);
    send(&mut app, TsAction::ReviewSheet(review::Action::Scan));
    let serial = app.tab.xtb.scan.as_ref().expect("scan running").serial;
    let scan = replay(&app.tab.doc, ScanExample::DielsAlder);
    let atoms = scan.launch.atoms.clone();
    app.tab.doc.models.clear();
    draw(&mut app, &atoms);
    send(
        &mut app,
        TsAction::Scan(Action::Done(serial, Ok(Arc::new(scan)))),
    );
    assert!(!app.error, "{}", app.status);
    (app, atoms)
}

#[test]
fn a_scan_on_a_flat_drawing_previews_in_3d() {
    let (mut app, atoms) = flat_scan(|_, _| {});
    assert_previews_in_3d(&mut app, &atoms);
}

/// Clicking a line on a flat drawing's scan opens the path's 3D box.
#[test]
fn a_selected_line_on_a_flat_drawing_opens_the_3d_box() {
    let (mut app, _) = flat_scan(|_, _| {});
    let result = app.xtb_scan_for(app.tab.doc.reactions[0].arrow).unwrap();
    let plot = Plot::of(&result).unwrap();
    let homo = plot.track_at(0, plot.diagram.scan_homo().unwrap()).unwrap();
    send(
        &mut app,
        TsAction::OrbitalDiagram(DiagramAction::Select(Some(homo))),
    );
    assert!(!app.error, "{}", app.status);
    assert!(app.xtb_irc_preview().is_some(), "{}", app.status);
    assert!(
        app.xtb_irc_model()
            .and_then(|m| m.surface.as_ref())
            .is_some(),
        "the selected orbital is on the preview"
    );
    assert!(app.tab.doc.models.is_empty(), "the drawing gains no model");
}

/// A drawn model of part of the scan does not style the path's 3D box.
#[test]
fn a_partial_model_leaves_the_3d_box_its_default_view() {
    let (mut app, _) = flat_scan(|app, atoms| {
        let first = atoms.iter().flatten().copied().next().unwrap();
        let mut part = reshiki::models3d::Model3d::new(
            &app.tab.doc,
            vec![reshiki::models3d::Placed {
                id: first,
                xyz: [0.; 3],
            }],
            vec![],
            Default::default(),
        );
        part.style = reshiki::models3d::Style::Wireframe;
        app.tab.doc.models.push(part);
    });
    let result = app.xtb_scan_for(app.tab.doc.reactions[0].arrow).unwrap();
    let plot = Plot::of(&result).unwrap();
    let homo = plot.track_at(0, plot.diagram.scan_homo().unwrap()).unwrap();
    send(
        &mut app,
        TsAction::OrbitalDiagram(DiagramAction::Select(Some(homo))),
    );
    assert!(!app.error, "{}", app.status);
    let view = app.xtb_irc_view().expect("the 3D box");
    assert_eq!(view.style, reshiki::models3d::Style::default());
}

/// A model of part of the scan, listed before the full one, gives way to it.
#[test]
fn the_full_model_wins_over_a_partial_one() {
    let mut app = opened(ScanExample::DielsAlder);
    send(&mut app, TsAction::ReviewSheet(review::Action::Scan));
    let serial = app.tab.xtb.scan.as_ref().expect("scan running").serial;
    let scan = replay(&app.tab.doc, ScanExample::DielsAlder);
    let atoms = scan.launch.atoms.clone();
    assert!(
        app.tab
            .doc
            .models
            .iter()
            .any(|m| m.frame_sources() == atoms),
        "the example has the full model"
    );
    let stick = reshiki::models3d::Style::Stick;
    for model in &mut app.tab.doc.models {
        model.style = stick;
    }
    let first = atoms.iter().flatten().copied().next().unwrap();
    let mut part = reshiki::models3d::Model3d::new(
        &app.tab.doc,
        vec![reshiki::models3d::Placed {
            id: first,
            xyz: [0.; 3],
        }],
        vec![],
        Default::default(),
    );
    part.style = reshiki::models3d::Style::Wireframe;
    app.tab.doc.models.insert(0, part);
    send(
        &mut app,
        TsAction::Scan(Action::Done(serial, Ok(Arc::new(scan)))),
    );
    assert!(!app.error, "{}", app.status);
    assert_previews_in_3d(&mut app, &atoms);
    // The drawn full model plays, in its own style; the box opens with it.
    assert_eq!(app.xtb_irc_model().map(|m| m.style), Some(stick));
    assert_eq!(app.xtb_irc_view().map(|v| v.style), Some(stick));
}

#[test]
fn a_two_to_two_scan_previews_in_3d() {
    let (mut app, atoms) = two_to_two_scan();
    assert_previews_in_3d(&mut app, &atoms);
}

/// Seeking a 2 → 2 preview shows that frame's elements and coordinates in
/// scan order, and leaves the drawing, its Undo and its saved state alone.
#[test]
fn seeking_a_two_to_two_preview_shows_the_frame_and_leaves_the_drawing() {
    let (mut app, _) = two_to_two_scan();
    let doc = app.tab.doc.clone();
    let (undo, dirty) = (app.tab.history.undo_frames().len(), app.tab.dirty());
    send(&mut app, TsAction::IrcSeek(2));
    assert!(!app.error, "{}", app.status);
    let result = app.xtb_scan_for(doc.reactions[0].arrow).unwrap();
    let frame = super::super::irc::saved(&result).unwrap().frame(2).unwrap();
    let model = app.xtb_irc_model().expect("the preview model");
    assert_eq!(
        model.generated.as_ref().map(|g| g.elements.clone()),
        Some(["C", "Cl", "H", "H", "H", "Br"].map(String::from).to_vec())
    );
    let shown = model.frame_positions();
    assert_eq!(shown.len(), frame.positions_angstrom.len());
    for (a, b) in shown.iter().zip(&frame.positions_angstrom) {
        assert!(
            a.iter()
                .zip(b)
                .all(|(a, b)| (f64::from(*a) - b).abs() < 1e-4),
            "{a:?} != {b:?}"
        );
    }
    assert!(app.tab.doc == doc, "the drawing is unchanged");
    assert_eq!(app.tab.history.undo_frames().len(), undo);
    assert_eq!(app.tab.dirty(), dirty);
}

/// Cl⁻ + CH₃Br → CH₃Cl + Br⁻ scanned on a flat drawing. The scan runs on both
/// products, CH₃Cl's implicit hydrogens between its atoms and Br⁻.
fn two_to_two_scan() -> (App, Vec<Option<u64>>) {
    let (doc, arrow, _) = super::super::tests::sn2();
    let products: Vec<u64> = doc.reactions[0]
        .products
        .iter()
        .flat_map(|p| p.atoms.clone())
        .collect();
    let [c, cl, br] = [products[0], products[1], products[2]];
    let atoms = vec![Some(c), Some(cl), None, None, None, Some(br)];
    let numbers = vec![6, 17, 1, 1, 1, 35];
    let at = |cl_z: f64, br_z: f64, h_z: f64| -> Vec<[f64; 3]> {
        let h = |k: f64| {
            let a = k * std::f64::consts::TAU / 3.;
            [1.03 * a.cos(), 1.03 * a.sin(), h_z]
        };
        vec![[0.; 3], [0., 0., cl_z], h(0.), h(1.), h(2.), [0., 0., br_z]]
    };
    let (start, end) = (at(-3.6, 1.97, -0.36), at(-1.80, 3.6, 0.36));
    let masses: Vec<f64> = numbers
        .iter()
        .map(|&z| reshiki::chemistry::ELEMENTS[usize::from(z)].average_mass_amu())
        .collect();
    let frame = reshiki::qcdata::Frame {
        numbers: numbers.clone(),
        positions_angstrom: end.clone(),
        isotopes: vec![],
        masses_amu: masses.clone(),
        charge: -1,
        multiplicity: 1,
        drawing_atoms: vec![],
    };
    let launch = reshiki::science::Launch {
        frame: Arc::new(frame),
        atoms: atoms.clone(),
        baseline: reshiki::science::baseline(&doc, &products),
    };
    let samples = 3;
    let positions = (0..samples)
        .flat_map(|k| {
            let t = k as f64 / (samples - 1) as f64;
            start
                .iter()
                .zip(&end)
                .flat_map(move |(a, b)| (0..3).map(move |i| (1. - t) * a[i] + t * b[i]))
        })
        .collect();
    let trajectory = Trajectory {
        numbers,
        isotopes: vec![],
        masses_amu: masses,
        charge: -1,
        multiplicity: 1,
        positions_angstrom: positions,
        energies_hartree: vec![-1., -0.9, -1.1],
        labels: vec![],
        minimizer_energies_hartree: vec![],
        cluster_sizes: vec![],
        rmsd_to_best_angstrom: vec![],
    };
    let path = IrcPath {
        arc_lengths_sqrt_amu_bohr: IrcPath::geometric_arc_lengths(&trajectory, 1).unwrap(),
        trajectory,
        neb_arc_lengths_sqrt_amu_bohr: vec![],
        forming_distances_angstrom: vec![3.6, 2.7, 1.8],
        product_projection_angstrom: None,
        orbitals: Default::default(),
        orbital_geometries: vec![],
        ts_index: 1,
        reached: [IrcEndpoint::Reactant, IrcEndpoint::Product],
        completed: [true; 2],
        relaxed_ends: None,
    };
    let frames: Vec<_> = [1, 0, 2].map(|k| path.frame(k).unwrap()).into();
    let mapped = |id: u64| {
        let atom = doc.atom(id).unwrap();
        MappedAtom {
            element: atom.element.clone(),
            number: atom.map_num,
        }
    };
    let metadata = TransitionStateRun {
        independent_endpoints: None,
        separated_reactants_hartree: None,
        method: XtbMethod::Gfn2Xtb,
        arrow: Some(arrow),
        refined_from: None,
        context: None,
        free_energy: false,
        endpoint_energies_hartree: Some([-1., -1.1]),
        endpoint_thermo: None,
        reached_positions_angstrom: vec![],
        saddle_converged: false,
        imaginary: 0,
        imaginary_cm1: None,
        climbing_image: 0,
        mapping: TransitionStateMapping {
            formed: vec![[mapped(cl), mapped(c)]],
            broken: vec![[mapped(c), mapped(br)]],
            hydrogen_moves: vec![],
            automatic: false,
        },
        forming_bonds: vec![[1, 0]],
        breaking_bonds: vec![[0, 5]],
        diagnostics: vec![],
        irc: Some(path),
    };
    let mut computed = reshiki_xtb_jobs::run::example_computed(-0.9, 1.);
    computed.settings.charge = -1;
    let mut result = computed
        .to_calc_result(
            &frames[0],
            CalcTask::Energy,
            &reshiki_xtb_jobs::run::example_engine(),
            None,
        )
        .unwrap();
    result.settings = Settings::Xtb(reshiki_xtb_jobs::wh::settings());
    result.status = Status::Converged;
    result.input_frame = Some(launch.frame.hash());
    result.task = CalcTask::FormingBondScan;
    result.endpoints = Some(reshiki::qcdata::Endpoints {
        reactant: frames[1].hash(),
        product: frames[2].hash(),
    });
    result.run = Some(RunSummary {
        seconds: 1.,
        scf_iterations: vec![],
        finished: None,
        search: None,
        transition_state: Some(Box::new(metadata)),
    });
    let scan = Scan {
        launch,
        frames,
        result,
    };

    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.doc = doc;
    reselect_arrow(&mut app);
    // The drawn arrow and map the scan ran for, as when Scan is clicked.
    let identity = app.xtb_path_identity(arrow);
    assert!(identity.is_some());
    app.xtb_scan_store(&scan, identity);
    assert!(!app.error, "{}", app.status);
    (app, atoms)
}

#[test]
fn a_drawn_transition_state_scans_its_projected_reaction() {
    let bytes = include_bytes!(
        "../../../../../tests/fixtures/transition-state-endpoints/diels-alder-butadiene-ethylene.rsk"
    );
    for assigned in [true, false] {
        let mut doc = Document::from_json(bytes).unwrap();
        let [incoming, outgoing] = [doc.arrows[0].id, doc.arrows[1].id];
        doc.reactions.clear();
        for atom in &mut doc.atoms {
            atom.map_num = 0;
            atom.map_origin = Default::default();
        }
        if assigned {
            let previews = reshiki::reactions::Previews::new(&doc);
            doc.reactions = [incoming, outgoing]
                .map(|id| previews.raw(id).unwrap())
                .to_vec();
        }
        let raw_reactions = doc.reactions.clone();
        let source = reshiki::reactions::review::with_roles(&doc, incoming).unwrap();
        let proposal =
            reshiki::reaction_mapping::propose(&source, incoming, Default::default()).unwrap();
        let mut mapped = proposal.apply(&source, true).unwrap();
        mapped.reactions = raw_reactions.clone();
        let ts = reshiki::reactions::Previews::new(&mapped)
            .resolve(incoming)
            .unwrap()
            .transition_state
            .unwrap();

        let (mut app, _) = App::new();
        app.tab.doc = mapped.clone();
        for alias in [incoming, outgoing] {
            let (arrow, doc) = app.xtb_scan_input(alias);
            let what = format!("assigned {assigned}, arrow {alias}");
            assert_eq!(arrow, incoming, "{what}");
            // The engine reads two reactants and the drawn product B, never the TS.
            let rxn = reshiki::reaction_mapping::reaction(&doc, arrow).expect(&what);
            let reactants: Vec<u64> = rxn.reactants.iter().flat_map(|p| p.atoms.clone()).collect();
            assert_eq!(
                reshiki::reactions::molecules(&doc, &reactants).len(),
                2,
                "{what}"
            );
            assert!(
                rxn.products
                    .iter()
                    .flat_map(|p| &p.atoms)
                    .all(|id| !ts.atoms.contains(id)),
                "{what}"
            );
            reshiki::reactions::ts_plan::plan_for_review(&doc, arrow).expect(&what);
        }
        // The drawing keeps its own roles.
        assert_eq!(app.tab.doc.reactions, raw_reactions, "assigned {assigned}");
        assert_eq!(app.tab.doc, mapped);
    }
}

#[test]
fn an_ordinary_reaction_scans_the_drawing_as_is() {
    let app = opened(ScanExample::DielsAlder);
    let arrow = app.tab.doc.reactions[0].arrow;
    let (input, doc) = app.xtb_scan_input(arrow);
    assert_eq!(input, arrow);
    assert_eq!(doc, app.tab.doc);
}
