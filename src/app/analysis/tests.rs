// SPDX-License-Identifier: MIT OR Apache-2.0
//! End-to-end drawing, computed density and imported grid checks.
use super::*;
use iced::futures::StreamExt;
use iced_runtime::{Action as RuntimeAction, task::into_stream};

fn dimer() -> Frame {
    Frame {
        numbers: vec![8, 1, 1, 8, 1, 1],
        positions_angstrom: vec![
            [0.; 3],
            [0.96, 0., 0.],
            [-0.24, 0.93, 0.],
            [2.94, 0., 0.],
            [3.53, 0., 0.76],
            [3.53, 0., -0.76],
        ],
        isotopes: vec![],
        masses_amu: vec![],
        charge: 0,
        multiplicity: 1,
        drawing_atoms: vec![],
    }
}

fn example(name: &str, doc: &Document) {
    doc.validate().unwrap();
    if !doc.models.is_empty() {
        assert!(doc.graphics.iter().all(|g| g.layer >= 0), "{name}");
    }
    let mut grouped = doc.clone();
    grouped.group_selection(&doc.all_ids()).unwrap();
    let file = grouped.file_json().unwrap();
    assert_eq!(Document::from_json(&file).unwrap().groups.len(), 1);
    if let Some(dir) = std::env::var_os("RESHIKI_ANALYSIS_EXAMPLES") {
        let path = std::path::PathBuf::from(dir).join(name);
        std::fs::write(
            path.with_extension("svg"),
            reshiki::scene::svg_with_background(doc),
        )
        .unwrap();
        std::fs::write(path.with_extension("rsk"), file).unwrap();
    }
}

#[tokio::test]
async fn water_dimer_preview_to_editable_drawing() {
    let (mut app, _) = App::new();
    app.tab.doc = super::super::frames_import::drawing(&dimer()).unwrap().0;
    let _ = app.analysis_action(Action::Open(0, None));
    assert!(!app.error, "{}", app.status);
    let original = app.tab.doc.clone();
    for (method, name) in [
        (Method::Rdg, "water-rdg"),
        (Method::Igm, "water-igm"),
        (Method::Topology, "water-topology"),
    ] {
        let _ = app.analysis_action(Action::Method(method));
        let mut stream = into_stream(app.analysis_action(Action::Run)).unwrap();
        while let Some(action) = stream.next().await {
            if let RuntimeAction::Output(msg) = action {
                let _ = app.update(msg);
            }
        }
        let s = app.tab.density_analysis.as_ref().unwrap();
        assert!(s.preview.is_some(), "{name} {:?} {}", s.error, app.status);
        example(name, &s.preview.as_ref().unwrap().doc);
        if method == Method::Rdg {
            use reshiki::{
                canvas_theme::{CanvasTheme, ColorTheme},
                graphics::Journal,
                palette::{Color, Hue, Palette, Row},
                theme_files::ThemeFile,
            };
            let mut drawing = Document {
                canvas_theme: CanvasTheme::Dark,
                color_theme: ColorTheme::Pastel,
                ..original.clone()
            };
            drawing.drawing_style.name = "Wiley".into();
            let mut theme = ThemeFile::capture(&drawing);
            theme.hues.set(Hue::Blue, 240);
            theme.apply(&mut drawing).unwrap();
            let data = s.data.as_ref().unwrap();
            let graph = figure::plot(data, &drawing).unwrap();
            let surface = figure::diagram(0, s.rotation, data, None, &drawing).unwrap();
            let (family, _, _, width) = Journal::Wiley.metrics();
            let negative = Color::Custom(Palette::of(&drawing).swatch(Hue::Blue, Row::Strong));
            for doc in [&graph, &surface] {
                assert_eq!(doc.canvas_theme, CanvasTheme::Dark);
                assert_eq!(doc.color_theme, drawing.color_theme);
                assert_eq!(doc.custom_theme, drawing.custom_theme);
                assert_eq!(doc.drawing_style, drawing.drawing_style);
                assert!(
                    doc.annotations
                        .iter()
                        .all(|a| a.format.style.family == family)
                );
                assert!(reshiki::scene::svg_with_background(doc).contains("fill=\"rgb(0,0,0)\""));
            }
            assert!(
                graph
                    .graphics
                    .iter()
                    .any(|g| g.style.stroke == Color::Ink && g.style.width_pt == width)
            );
            assert!(
                graph
                    .graphics
                    .iter()
                    .any(|g| g.style.stroke == negative && g.style.width_pt == 2. * width)
            );
            assert!(surface.graphics.iter().any(|g| g.style.stroke == negative));
            example("water-rdg-dark", &surface);
            example("water-rdg-plot-dark", &graph);
        }
        if method != Method::Topology {
            let _ = app.analysis_action(Action::Plot(true));
            example(
                &format!("{name}-plot"),
                &app.tab
                    .density_analysis
                    .as_ref()
                    .unwrap()
                    .preview
                    .as_ref()
                    .unwrap()
                    .doc,
            );
            let _ = app.analysis_action(Action::Plot(false));
        } else {
            let table = s.table().unwrap();
            let rows = table.lines().skip(1).collect::<Vec<_>>();
            assert_eq!(rows.len(), 5);
            for row in rows {
                let cells = row.split('\t').collect::<Vec<_>>();
                assert_eq!(cells.len(), 12);
                assert!(cells[7].parse::<f64>().unwrap() >= 0.);
                assert_eq!(&cells[8..11], &["", "", ""]);
            }
            let _ = app.analysis_action(Action::Select(0));
        }
        let _ = app.analysis_action(Action::Turn(15., 0.));
    }
    assert_eq!(app.tab.doc.graphics.len(), original.graphics.len());
    let _ = app.analysis_action(Action::Place);
    assert!(!app.error, "{}", app.status);
    assert_eq!(app.tab.doc.groups.len(), original.groups.len() + 1);
    assert!(!app.tab.selected.is_empty());
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc.graphics.len(), original.graphics.len());
}

#[test]
fn imported_current_data_require_matching_atoms_and_grid() {
    let frame = dimer();
    let grid = volume::Lattice {
        origin: [-1.5; 3],
        axes: [[0.5, 0., 0.], [0., 0.5, 0.], [0., 0., 0.5]],
        size: [7; 3],
    };
    let cubes = || {
        ["ACID", "Jy", "Jz", "Jx"]
            .map(|label| {
                let values = (0..343)
                    .map(|i| {
                        let [x, y, z] = grid.point([i % 7, (i / 7) % 7, i / 49].map(f64::from));
                        let r2 = x * x + y * y + z * z;
                        let s = (-4. * r2).exp();
                        (match label {
                            "ACID" => s,
                            "Jx" => -y * s,
                            "Jy" => x * s,
                            _ => 0.,
                        }) as f32
                    })
                    .collect::<Vec<_>>();
                let contents = reshiki::qcread::cube::write_scalar(
                    ["Synthetic", "Test"],
                    (&frame.numbers, &frame.positions_angstrom),
                    &grid,
                    &values,
                )
                .into_bytes();
                files::Picked {
                    path: format!("{label}.cube").into(),
                    contents,
                }
            })
            .to_vec()
    };
    let data = currents(&frame, cubes(), current::Axis::Z, 0.05).unwrap();
    let drawing = figure::diagram(
        0,
        [1., 0., 0., 0.],
        &data,
        None,
        &reshiki::calculation_stereo::drawing(&frame).unwrap().0,
    )
    .unwrap();
    example("synthetic-currents", &drawing);
    let mut other = frame.clone();
    other.positions_angstrom[0][0] += 0.05;
    assert!(currents(&other, cubes(), current::Axis::Z, 0.05).is_err());
}

#[test]
fn dismissed_worker_cannot_replace_a_new_analysis() {
    let (mut app, _) = App::new();
    app.tab.doc = super::super::frames_import::drawing(&dimer()).unwrap().0;
    let _ = app.analysis_action(Action::Open(0, None));
    let token = Arc::new(AtomicBool::new(false));
    app.tab.density_analysis.as_mut().unwrap().running = Some(token.clone());
    let _ = app.analysis_action(Action::Method(Method::Topology));
    assert!(token.load(Ordering::Relaxed));
    let _ = app.analysis_action(Action::Ready(token, Err("Old run".into())));
    assert!(app.tab.density_analysis.as_ref().unwrap().error.is_none());
}

#[test]
fn occupied_orbitals_and_density_grid_use_the_same_water_geometry() {
    let file = reshiki::qcread::read(
        "water.molden",
        include_bytes!("../../../tests/fixtures/qc/cclib/molden5.7_water_mp2.molden"),
    )
    .unwrap();
    let job = &file.jobs[0];
    let frame = Arc::new(job.result_step().unwrap().frame.clone());
    let result = Arc::new(job.result.clone().unwrap());
    let cancel = AtomicBool::new(false);
    let grid =
        nci::wavefunction(&frame, result.orbitals.as_ref().unwrap(), 0.125, &cancel).unwrap();
    let input = Input {
        frame,
        result: Some(result),
        fields: vec![Arc::new(grid)],
    };
    assert_eq!(
        input.sources().collect::<Vec<_>>(),
        [Source::Orbitals, Source::Grid(0), Source::Atoms]
    );
    let read = |source| {
        let Data::Topology { points, source } = input
            .calculate(Method::Topology, source, 0.125, &cancel)
            .unwrap()
        else {
            panic!()
        };
        assert!(source.contains("Wavefunction"));
        assert_eq!(points.len(), 2);
        assert!(
            points
                .iter()
                .all(|p| p.kind == topology::CriticalKind::Bond && !p.path.is_empty())
        );
        points
    };
    let grid = read(Source::Grid(0));
    let exact = read(Source::Orbitals);
    assert!(grid.iter().all(|p| p.energy.is_none()));
    for point in &exact {
        assert!(point.ellipticity.unwrap() >= 0.);
        let energy = point.energy.as_ref().unwrap();
        assert!(energy.g > 0. && (energy.g + energy.v - energy.h).abs() < 1e-12);
        assert!(grid.iter().any(|g| {
            g.position
                .iter()
                .zip(point.position)
                .all(|(a, b)| (a - b).abs() < 0.08)
        }));
    }
    let mut app = App::new().0;
    app.tab.doc = super::super::frames_import::drawing(&input.frame)
        .unwrap()
        .0;
    let _ = app.analysis_action(Action::Open(0, None));
    let state = app.tab.density_analysis.as_mut().unwrap();
    state.data = Some(Arc::new(Data::Topology {
        source: "Wavefunction density".into(),
        points: exact,
    }));
    let table = state.table().unwrap();
    assert_eq!(table.lines().count(), 3);
    for row in table.lines().skip(1) {
        assert_eq!(
            row.split('\t')
                .skip(7)
                .take(4)
                .filter(|v| v.parse::<f64>().is_ok())
                .count(),
            4
        );
    }
    if let Some(dir) = std::env::var_os("RESHIKI_ANALYSIS_EXAMPLES") {
        std::fs::write(
            std::path::PathBuf::from(dir).join("water-orbital-topology.tsv"),
            table,
        )
        .unwrap();
    }
    state.refresh(&app.tab.doc).unwrap();
    example(
        "water-orbital-topology",
        &state.preview.as_ref().unwrap().doc,
    );
}

#[tokio::test]
async fn current_isovalue_changes_reuse_the_scalar_and_preserve_last_good_figure() {
    let mut app = App::new().0;
    let frame = dimer();
    app.tab.doc = super::super::frames_import::drawing(&frame).unwrap().0;
    let _ = app.analysis_action(Action::Open(0, None));
    let _ = app.analysis_action(Action::Method(Method::Current));
    let scalar = Arc::new(
        Field::try_from(volume::FieldData {
            kind: Kind::Scalar,
            label: "ACID.cube".into(),
            lattice: volume::Lattice {
                origin: [-1.; 3],
                axes: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
                size: [3; 3],
            },
            values: (0..27).map(|i| if i == 13 { 1. } else { 0. }).collect(),
        })
        .unwrap(),
    );
    let data = current::Data {
        axis: current::Axis::Z,
        scalar: Some(scalar.clone()),
        arrows: vec![],
    };
    let s = app.tab.density_analysis.as_mut().unwrap();
    s.data = Some(Arc::new(current_surface(&frame, data, 0.05).unwrap()));
    s.refresh(&app.tab.doc).unwrap();
    for (new, expected) in [("0.2", 0.2), ("2", 0.2), ("0.3", 0.3)] {
        let _ = app.analysis_action(Action::Iso(String::new()));
        assert!(app.tab.density_analysis.as_ref().unwrap().preview.is_some());
        let _ = app.analysis_action(Action::Iso(new.into()));
        let mut stream = into_stream(app.analysis_action(Action::Rebuild)).unwrap();
        while let Some(a) = stream.next().await {
            if let RuntimeAction::Output(m) = a {
                let _ = app.update(m);
            }
        }
        let s = app.tab.density_analysis.as_ref().unwrap();
        assert!(s.preview.is_some());
        assert_eq!(s.error.is_some(), new == "2");
        let Some(Data::Current { iso, data, .. }) = s.data.as_deref() else {
            panic!()
        };
        assert_eq!(*iso, expected);
        assert!(Arc::ptr_eq(&scalar, data.scalar.as_ref().unwrap()));
    }
}

#[test]
fn gimic_import_shows_local_vectors_without_a_global_ring_assignment() {
    let frame = dimer();
    let data = currents(
        &frame,
        vec![files::Picked {
            path: "jvec.txt".into(),
            contents: b"4 0 0 0 1 0\n-4 0 0 0 1 0".to_vec(),
        }],
        current::Axis::Z,
        0.05,
    )
    .unwrap();
    let doc = figure::diagram(
        0,
        [1., 0., 0., 0.],
        &data,
        None,
        &reshiki::calculation_stereo::drawing(&frame).unwrap().0,
    )
    .unwrap();
    assert!(doc.annotations.iter().any(|a| a.text == "B₀ (+Z)"));
    assert_eq!(doc.graphics.iter().filter(|g| g.heads.is_some()).count(), 2);
    assert!(!doc.annotations.iter().any(|a| a.text.contains("clockwise")));
}
