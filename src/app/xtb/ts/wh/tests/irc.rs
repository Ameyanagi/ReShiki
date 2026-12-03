//! Mirror labels on a transition-state path. The scan fixtures stand in for an IRC:
//! the same frames and orbitals, saved as a path search without scan labels.
use super::*;
use crate::app::xtb::ts::orbital_diagram::symmetry::{NO_FORMING, NO_MIRROR, NO_ORBITALS};
use reshiki::qcdata::walsh::WalshDiagram;
use reshiki::qcdata::{CalcResult, Task as CalcTask};

type Edit = Box<dyn FnOnce(&mut IrcPath, &mut WalshDiagram)>;

/// The scan as a transition-state path, its geometry or orbitals edited by `edit`.
fn as_path(scan: &mut Scan, edit: impl FnOnce(&mut IrcPath, &mut WalshDiagram)) {
    scan.result.task = CalcTask::TransitionState;
    let search = scan
        .result
        .run
        .as_mut()
        .and_then(|r| r.transition_state.as_mut())
        .unwrap();
    let path = search.irc.as_mut().unwrap();
    path.forming_distances_angstrom.clear();
    let mut diagram = (*path.orbitals.get().unwrap()).clone();
    diagram.symmetry = None;
    edit(path, &mut diagram);
    // An IRC diagram sits on the path's arc length.
    for f in &mut diagram.frames {
        f.coordinate = path.arc_lengths_sqrt_amu_bohr[f.path_index];
    }
    path.orbitals = Default::default();
    path.orbitals.publish(Arc::new(diagram));
    // A search keeps its band; the path's own frames stand in for it. The saddle,
    // its energy and the ends follow the edited path.
    let band = path.trajectory.clone();
    let ends = [path.ts_index, 0, path.steps() - 1].map(|k| path.frame(k).unwrap());
    let energy = path.trajectory.energies_hartree[path.ts_index];
    let (first, last) = (
        path.trajectory.energies_hartree[0],
        *path.trajectory.energies_hartree.last().unwrap(),
    );
    search.endpoint_energies_hartree = Some([first, last]);
    scan.result.trajectory = Some(band);
    scan.result.energy_hartree = Some(energy);
    scan.result.frame = ends[0].hash();
    scan.result.endpoints = Some(reshiki::qcdata::Endpoints {
        reactant: ends[1].hash(),
        product: ends[2].hash(),
    });
    scan.frames = ends.into();
}

fn path_of(
    example: ScanExample,
    edit: impl FnOnce(&mut IrcPath, &mut WalshDiagram),
) -> (App, Arc<CalcResult>) {
    let (app, result) = scanned_with(example, |scan| as_path(scan, edit));
    assert!(!is_scan(&result));
    (app, result)
}

/// Move the first forming carbon off the mirrors in every frame, the saddle too.
fn twist(path: &mut IrcPath) {
    let width = 3 * path.trajectory.numbers.len();
    for frame in path.trajectory.positions_angstrom.chunks_exact_mut(width) {
        for (x, d) in frame.iter_mut().zip([0.8, 0.6, 0.5]) {
            *x += d;
        }
    }
}

/// HOMO := (HOMO + LUMO)/√2 in `frames`, as where a path leaves the mirror and its
/// frontier orbitals mix.
fn mix_frontier(d: &mut WalshDiagram, frames: std::ops::Range<usize>) {
    for k in frames {
        let s = &mut d.frames[k].channels[0];
        let n = s.energies_hartree.len();
        let homo = s.occupations.iter().filter(|&&q| q > 1.).count() - 1;
        let (head, tail) = s.coefficients.split_at_mut((homo + 1) * n);
        for (a, b) in head[homo * n..].iter_mut().zip(&tail[..n]) {
            *a = (*a + *b) * std::f32::consts::FRAC_1_SQRT_2;
        }
    }
}

fn symmetry(app: &mut App, on: bool) {
    send(app, TsAction::OrbitalDiagram(DiagramAction::Symmetry(on)));
}

/// HOMO−1 … LUMO+1 at the saddle.
fn frontier(plot: &Plot) -> Vec<usize> {
    let homo = plot.homo(plot.ts).unwrap();
    (homo - 1..homo + 3)
        .filter_map(|rank| plot.track_at(plot.ts, rank))
        .collect()
}

#[test]
fn a_symmetric_path_is_colored_by_its_mirror_labels() {
    let (mut app, result) = path_of(ScanExample::DielsAlder, |_, _| {});
    // Energy is the default view, and Symmetry is one click away.
    assert!(chart(&app, &result).plot.path_labels.is_none());
    assert!(!chart(&app, &result).plot.colored());
    assert_eq!(app.xtb_path_labels(&result, false), Ok(None));
    symmetry(&mut app, true);
    let plot = chart(&app, &result).plot;
    assert!(plot.colored() && !plot.is_scan());
    let n = plot.samples();
    assert_eq!(
        plot.symmetry_note().as_deref(),
        Some(format!("Symmetry kept on all {n} sampled frames").as_str())
    );
    // The same labels as the scan's exact parities on the frontier orbitals.
    let (_, scan) = scanned(ScanExample::DielsAlder);
    let exact = Plot::of(&scan).unwrap();
    assert_eq!(plot.legend(), exact.legend());
    for track in frontier(&plot) {
        for k in 0..n {
            let label = plot.label(track, k).unwrap();
            assert!(!label.contains('?'), "{track} {k}");
            assert_eq!(Some(label), exact.label(track, k), "{track} {k}");
        }
    }
    // Allowed: no filled orbital crosses an empty one of another symmetry.
    assert_eq!(plot.symmetry_crossings(), vec![]);
    assert_eq!(
        plot.crossings().count(),
        0,
        "no tracker circles in this view"
    );
}

#[test]
fn blank_space_in_the_symmetry_view_selects_nothing() {
    let (mut app, result) = path_of(ScanExample::Cycloaddition, |_, _| {});
    symmetry(&mut app, true);
    super::assert_blank_space_selects_nothing(&chart(&app, &result));
}

#[test]
fn a_forbidden_path_circles_its_filled_empty_crossing() {
    let (mut app, result) = path_of(ScanExample::Cycloaddition, |_, _| {});
    symmetry(&mut app, true);
    let plot = chart(&app, &result).plot;
    let crossings = plot.symmetry_crossings();
    assert!(!crossings.is_empty());
    // The scan's verdict crossing is among them, at its forming distance's frame.
    let (_, scan) = scanned(ScanExample::Cycloaddition);
    let exact = Plot::of(&scan).unwrap();
    let Some(symmetry::Mark::Crossing { energy, .. }) = exact.mark(&exact.verdict(false), false)
    else {
        panic!("the scan is forbidden");
    };
    assert!(
        crossings.iter().any(|&(_, e)| (e - energy).abs() < 0.5),
        "{crossings:?} {energy}"
    );
}

#[test]
fn switching_views_reuses_the_labels() {
    let (mut app, result) = path_of(ScanExample::DielsAlder, |_, _| {});
    symmetry(&mut app, true);
    let first = chart(&app, &result).plot.path_labels.unwrap();
    symmetry(&mut app, false);
    assert!(chart(&app, &result).plot.path_labels.is_none());
    symmetry(&mut app, true);
    let again = chart(&app, &result).plot.path_labels.unwrap();
    assert!(Arc::ptr_eq(&first, &again), "labels are measured once");
}

#[test]
fn a_path_that_leaves_the_mirror_fades_there() {
    let (mut app, result) = path_of(ScanExample::Cycloaddition, |_, d| mix_frontier(d, 10..20));
    symmetry(&mut app, true);
    let plot = chart(&app, &result).plot;
    let note = plot.symmetry_note().unwrap();
    // The saddle sits at frame 15, inside the mixed frames 10..20.
    assert_eq!(
        note,
        format!(
            "Symmetry kept on {} / {} sampled frames · lost at TS‡",
            plot.samples() - 10,
            plot.samples()
        )
    );
    let faded = |k: usize| {
        frontier(&plot)
            .into_iter()
            .any(|t| plot.label(t, k).unwrap().contains('?'))
    };
    assert!((10..20).any(faded));
    assert!(!(0..10).any(faded) && !(20..plot.samples()).any(faded));
    // Faded lines are never named by a hue: grey, not an invented label.
    for t in frontier(&plot) {
        for k in 10..20 {
            let label = plot.label(t, k).unwrap();
            if label.contains('?') {
                assert_eq!(symmetry::hue(&label), None);
            }
        }
    }
}

#[test]
fn without_a_mirror_plane_symmetry_is_off_with_its_reason() {
    for (edit, reason) in [
        (
            Box::new(|path: &mut IrcPath, _: &mut WalshDiagram| twist(path)) as Edit,
            NO_MIRROR,
        ),
        (
            Box::new(|_: &mut IrcPath, d: &mut WalshDiagram| {
                for f in &mut d.frames {
                    f.basis = None;
                    f.channels[0].coefficients.clear();
                }
            }),
            NO_ORBITALS,
        ),
    ] {
        let (mut app, result) = path_of(ScanExample::Cycloaddition, edit);
        assert_eq!(app.xtb_path_labels(&result, false), Err(reason.to_owned()));
        symmetry(&mut app, true);
        assert!(chart(&app, &result).plot.path_labels.is_none(), "{reason}");
    }
    // A path whose map forms no bond has no reacting plane to name.
    let (mut app, result) = scanned_with(ScanExample::DielsAlder, |scan| {
        as_path(scan, |_, _| {});
        let search = scan
            .result
            .run
            .as_mut()
            .and_then(|r| r.transition_state.as_mut())
            .unwrap();
        search.forming_bonds.clear();
        search.mapping.formed.clear();
    });
    assert_eq!(
        app.xtb_path_labels(&result, false),
        Err(NO_FORMING.to_owned())
    );
    symmetry(&mut app, true);
    assert!(chart(&app, &result).plot.path_labels.is_none());
}

#[test]
fn place_and_export_follow_the_shown_view() {
    use reshiki::palette::{Color, Hue, Row};
    let (mut app, _) = path_of(ScanExample::DielsAlder, |_, _| {});
    let strokes = |app: &App, from: usize| -> Vec<_> {
        app.tab.doc.graphics[from..]
            .iter()
            .map(|g| g.style.stroke)
            .collect()
    };
    let (graphics, annotations) = (app.tab.doc.graphics.len(), app.tab.doc.annotations.len());
    send(&mut app, TsAction::OrbitalDiagram(DiagramAction::Place));
    assert!(
        !strokes(&app, graphics).contains(&Color::Palette(Hue::Red, Row::Strong)),
        "Energy places the plain diagram"
    );
    assert!(
        !app.tab.doc.annotations[annotations..]
            .iter()
            .any(|a| a.text.starts_with("Symmetry kept"))
    );
    symmetry(&mut app, true);
    let (graphics, annotations) = (app.tab.doc.graphics.len(), app.tab.doc.annotations.len());
    send(&mut app, TsAction::OrbitalDiagram(DiagramAction::Place));
    let placed = strokes(&app, graphics);
    for hue in [Hue::Blue, Hue::Red] {
        assert!(
            placed.contains(&Color::Palette(hue, Row::Strong)),
            "{hue:?}"
        );
    }
    let texts: Vec<_> = app.tab.doc.annotations[annotations..]
        .iter()
        .map(|a| a.text.as_str())
        .collect();
    assert!(
        texts.iter().any(|t| t.starts_with("Symmetry kept on all")),
        "{texts:?}"
    );
    for label in ["S", "A"] {
        assert!(texts.contains(&label), "{label}: {texts:?}");
    }
    let svg = reshiki::scene::svg(&app.tab.doc);
    assert!(svg.contains("Symmetry kept on"));
}

/// A real GFN2-xTB path from `reshiki --cli ts`: the frames of an XYZ file in fixture
/// atom order, the saddle at the frame marked TS or else the highest image.
fn real_path(file: &std::path::Path, numbers: &[u8]) -> IrcPath {
    let text = std::fs::read_to_string(file).unwrap();
    let mut lines = text.lines();
    let (mut positions, mut energies, mut ts) = (vec![], vec![], None);
    while let Some(count) = lines.next() {
        let Ok(count) = count.trim().parse::<usize>() else {
            break;
        };
        let comment = lines.next().unwrap();
        if comment.starts_with("TS") {
            ts = Some(energies.len());
        }
        let energy = comment
            .split_whitespace()
            .find_map(|w| w.strip_prefix("E="))
            .unwrap()
            .parse::<f64>()
            .unwrap();
        energies.push(energy);
        for _ in 0..count {
            let fields: Vec<f64> = lines
                .next()
                .unwrap()
                .split_whitespace()
                .skip(1)
                .map(|x| x.parse().unwrap())
                .collect();
            positions.extend(fields);
        }
    }
    let ts = ts.unwrap_or_else(|| {
        (0..energies.len())
            .max_by(|&a, &b| energies[a].total_cmp(&energies[b]))
            .unwrap()
    });
    let masses = numbers
        .iter()
        .map(|&z| reshiki::chemistry::ELEMENTS[usize::from(z)].average_mass_amu())
        .collect();
    let trajectory = Trajectory {
        numbers: numbers.to_vec(),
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
    IrcPath::new(
        trajectory,
        ts,
        [IrcEndpoint::Reactant, IrcEndpoint::Product],
        [true; 2],
        std::array::from_fn(|_| reshiki::qcdata::IrcRelaxedEnd {
            energy_hartree: 0.,
            positions_angstrom: vec![],
        }),
    )
    .unwrap()
}

/// Real paths in the Path tab, Energy and Symmetry, at the 320 pt inspector and the
/// bottom dock: every text inside, and each view saved as a PNG. The [4+2] path is
/// its GFN2 IRC; the [2+2] saddle does not converge, so its converged NEB band
/// stands in. Set RESHIKI_IRC_RUNS to the `--out-dir` parent, RESHIKI_XTB_EXECUTABLE
/// to a release build and RESHIKI_WH_EVIDENCE_DIR for the PNGs.
#[tokio::test]
#[ignore = "real GFN2 worker and a graphics adapter; see the doc comment"]
async fn real_paths_in_both_views() {
    use iced::advanced::widget::{Id, Operation, Tree};
    use iced::advanced::{Layout, Renderer as _, layout, renderer::Headless};
    use iced::{Rectangle, Size, Theme, mouse};
    let var = |name: &str| std::path::PathBuf::from(std::env::var_os(name).expect(name));
    let (runs, exe, dir) = (
        var("RESHIKI_IRC_RUNS"),
        var("RESHIKI_XTB_EXECUTABLE"),
        var("RESHIKI_WH_EVIDENCE_DIR"),
    );
    std::fs::create_dir_all(&dir).unwrap();
    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .unwrap();
    for (example, name, file) in [
        (
            ScanExample::DielsAlder,
            "4+2",
            "butadiene-ethylene-ts/irc.xyz",
        ),
        (
            ScanExample::Cycloaddition,
            "2+2",
            "ethylene-ethylene-ts/path.xyz",
        ),
    ] {
        let f = fixture(example);
        let path = real_path(&runs.join(file), &f.numbers);
        let settings: reshiki::qcdata::XtbSettings =
            serde_json::from_value(serde_json::json!({"method":"gfn2_xtb"})).unwrap();
        let started = std::time::Instant::now();
        let diagram = reshiki_xtb_jobs::walsh::calculate(
            &exe,
            &path,
            &settings,
            &f.forming,
            &[],
            &reshiki_xtb_worker::client::Cancel::default(),
            |_, _| {},
        )
        .unwrap();
        eprintln!("{name}: path orbitals {:?}", started.elapsed());
        let (mut app, result) = path_of(example, move |p, d| {
            *p = path;
            *d = diagram;
        });
        let labels = std::time::Instant::now();
        assert!(app.xtb_path_labels(&result, true).unwrap().is_some());
        eprintln!("{name}: mirror labels {:?}", labels.elapsed());
        for symmetric in [false, true] {
            symmetry(&mut app, symmetric);
            let plot = chart(&app, &result).plot;
            eprintln!(
                "{name} {}: {:?} · {} tracker crossings, {} symmetry crossings circled",
                if symmetric { "symmetry" } else { "energy" },
                plot.symmetry_note(),
                plot.crossings().count(),
                plot.symmetry_crossings().len()
            );
            let view_name = if symmetric { "symmetry" } else { "energy" };
            // The figure as Place and Export write it.
            let before = app.tab.doc.clone();
            send(&mut app, TsAction::OrbitalDiagram(DiagramAction::Place));
            let placed = app.tab.doc.groups.last().unwrap().members.clone();
            let doc = &app.tab.doc;
            let mut figure = reshiki::document::Document {
                graphics: (doc.graphics.iter())
                    .filter(|g| placed.contains(&g.id))
                    .cloned()
                    .collect(),
                annotations: (doc.annotations.iter())
                    .filter(|a| placed.contains(&a.id))
                    .cloned()
                    .collect(),
                ..Default::default()
            };
            std::fs::write(
                dir.join(format!("irc-{name}-{view_name}-figure.svg")),
                reshiki::scene::svg(&figure),
            )
            .unwrap();
            figure.groups = vec![app.tab.doc.groups.last().unwrap().clone()];
            std::fs::write(
                dir.join(format!("irc-{name}-{view_name}-figure.rsk")),
                figure.file_json().unwrap(),
            )
            .unwrap();
            app.tab.doc = before;
            for (width, place) in [(288., "inspector"), (760., "dock")] {
                let height = if place == "inspector" { 220. } else { 260. };
                let mut view: Element<'_, Message> = iced::widget::container(
                    app.xtb_orbital_diagram(&result, None, height, true, false)
                        .unwrap(),
                )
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
                        "{name} {place} {text}: {bounds:?}"
                    );
                }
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
                    .save(dir.join(format!("irc-{name}-{view_name}-{place}.png")))
                    .unwrap();
            }
        }
    }
}
