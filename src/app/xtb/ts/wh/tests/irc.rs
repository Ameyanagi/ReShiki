//! Mirror labels on a transition-state path. The scan fixtures stand in for an IRC:
//! the same frames and orbitals, saved as a path search without scan labels.
use super::*;
use crate::app::xtb::ts::orbital_diagram::correlation;
use crate::app::xtb::ts::orbital_diagram::symmetry::{
    Labels, NO_FORMING, NO_MIRROR, NO_ORBITALS, OUTDATED,
};
use reshiki::graphics::PathCommand;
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

/// Switch the view and let the label job finish, as the running app does.
fn symmetry(app: &mut App, on: bool) {
    let task = app.update(Message::Xtb(XtbAction::Ts(TsAction::OrbitalDiagram(
        DiagramAction::Symmetry(on),
    ))));
    finish(app, task);
}

fn finish(app: &mut App, task: iced::Task<Message>) {
    use iced::futures::StreamExt;
    let Some(mut stream) = iced_runtime::task::into_stream(task) else {
        return;
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    while let Some(action) = runtime.block_on(stream.next()) {
        if let iced_runtime::Action::Output(message) = action {
            let next = app.update(message);
            finish(app, next);
        }
    }
}

/// [`symmetry`] inside an async test, which already runs a runtime.
async fn symmetry_async(app: &mut App, on: bool) {
    view_async(app, DiagramAction::Symmetry(on)).await;
}

/// Any view switch inside an async test, letting its label job finish.
async fn view_async(app: &mut App, action: DiagramAction) {
    use iced::futures::StreamExt;
    let mut pending = vec![
        app.update(Message::Xtb(XtbAction::Ts(TsAction::OrbitalDiagram(
            action,
        )))),
    ];
    while let Some(task) = pending.pop() {
        let Some(mut stream) = iced_runtime::task::into_stream(task) else {
            continue;
        };
        while let Some(action) = stream.next().await {
            if let iced_runtime::Action::Output(message) = action {
                pending.push(app.update(message));
            }
        }
    }
}

/// The stand-in path's plot with labels measured straight from the engine, after
/// `edit`: for the diagram edits the app cannot store.
fn labelled(example: ScanExample, edit: impl FnOnce(&mut IrcPath, &mut WalshDiagram)) -> Plot {
    let app = opened(example);
    let mut scan = replay(&app.tab.doc, example);
    as_path(&mut scan, edit);
    let search = super::super::super::saved_search(&scan.result).unwrap();
    let path = search.irc.as_ref().unwrap();
    let diagram = path.orbitals.get().unwrap();
    let mirrors = diagram.path_mirrors(path, &search.forming_bonds, 0.25);
    let labels = diagram
        .label_path(path, &mirrors, &search.forming_bonds, || false)
        .unwrap();
    let mut plot = Plot::new(path).unwrap();
    plot.mirrors = symmetry::named_mirrors(&mirrors, &search.forming_bonds);
    plot.path_labels = Some(Arc::new(labels));
    plot
}

/// The tracks filled at R that empty by P, and the reverse, at the HOMO/LUMO of R.
fn frontier_pair(d: &WalshDiagram) -> [usize; 2] {
    let homo = d.frames[0].channels[0]
        .occupations
        .iter()
        .filter(|&&q| q > 1.)
        .count()
        - 1;
    [homo, homo + 1].map(|level| {
        d.tracks
            .iter()
            .position(|t| t.channel == 0 && t.levels[0] as usize == level)
            .unwrap()
    })
}

/// The first sample after the two tracks exchange energy order.
fn exchange(d: &WalshDiagram, [a, b]: [usize; 2]) -> usize {
    let energy = |t: usize, k: usize| {
        d.frames[k].channels[0].energies_hartree[d.tracks[t].levels[k] as usize]
    };
    (1..d.frames.len())
        .find(|&k| (energy(a, k - 1) - energy(b, k - 1)) * (energy(a, k) - energy(b, k)) < 0.)
        .unwrap()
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
    assert_eq!(app.xtb_path_labels(&result, false), Labels::Idle);
    symmetry(&mut app, true);
    let chart = chart(&app, &result);
    let plot = chart.plot;
    assert!(plot.colored() && !plot.is_scan());
    let n = plot.samples();
    assert_eq!(
        plot.symmetry_note(chart.range).as_deref(),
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
    // The CLI lists the same rings, with where and whether they are resolved.
    {
        use reshiki::path_orbitals::report::{self, View};
        let search = super::super::super::saved_search(&result).unwrap();
        let path = search.irc.as_ref().unwrap();
        let bonds = (&search.forming_bonds[..], &search.breaking_bonds[..]);
        let value = report::json(&plot, path, bonds, (View::Symmetry, false, None), false);
        let rings = value["symmetry"]["crossings"].as_array().unwrap();
        assert_eq!(rings.len(), crossings.len());
        for (json, ring) in rings.iter().zip(&crossings) {
            assert_eq!(json["coordinate"], ring.x);
            assert_eq!(json["energy_ev"], ring.energy);
            assert_eq!(json["resolved"], ring.resolved);
            assert_eq!(json["samples"][1], ring.step);
        }
        // --light changes only the WH view.
        let lit = report::json(&plot, path, bonds, (View::Symmetry, true, None), false);
        assert_eq!(lit, value);
    }
    // The scan's verdict crossing is among them, at its forming distance's frame.
    let (_, scan) = scanned(ScanExample::Cycloaddition);
    let exact = Plot::of(&scan).unwrap();
    let Some(symmetry::Mark::Crossing { energy, .. }) = exact.mark(&exact.verdict(false), false)
    else {
        panic!("the scan is forbidden");
    };
    assert!(
        crossings
            .iter()
            .any(|r| r.resolved && (r.energy - energy).abs() < 0.5),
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
    // A fresh view of the same path, as after showing another one, finds them too:
    // no job is needed.
    app.tab.xtb.orbital_diagram = Default::default();
    send(
        &mut app,
        TsAction::OrbitalDiagram(DiagramAction::Symmetry(true)),
    );
    let bound = chart(&app, &result).plot.path_labels.unwrap();
    assert!(Arc::ptr_eq(&first, &bound));
}

#[test]
fn symmetry_waits_for_its_labels_off_the_ui_thread() {
    let (mut app, result) = path_of(ScanExample::DielsAlder, |_, _| {});
    let task = app.update(Message::Xtb(XtbAction::Ts(TsAction::OrbitalDiagram(
        DiagramAction::Symmetry(true),
    ))));
    // Energy stays shown, and the switch waits, while the job runs.
    assert_eq!(app.xtb_path_labels(&result, false), Labels::Working);
    assert!(chart(&app, &result).plot.path_labels.is_none());
    finish(&mut app, task);
    assert!(matches!(
        app.xtb_path_labels(&result, false),
        Labels::Ready(_)
    ));
    assert!(chart(&app, &result).plot.path_labels.is_some());
}

#[test]
fn an_outdated_path_keeps_energy() {
    let (mut app, result) = path_of(ScanExample::DielsAlder, |_, _| {});
    let before = app.tab.doc.clone();
    let id = app.tab.doc.reactions[0].reactants[0].atoms[0];
    app.tab.doc.atom_mut(id).unwrap().element = "N".into();
    app.changed(before);
    assert!(app.xtb_ts_result_stale(&result));
    assert_eq!(
        app.xtb_path_labels(&result, true),
        Labels::Off(OUTDATED.to_owned())
    );
    symmetry(&mut app, true);
    assert!(
        app.xtb_orbital_chart(&result, None, true, true)
            .unwrap()
            .0
            .plot
            .path_labels
            .is_none()
    );
}

#[test]
fn a_mixed_degenerate_pair_at_the_saddle_still_crosses() {
    // The frontier pair made exactly degenerate where it exchanges order, mixed half
    // and half there, with the saddle at that frame.
    let mut sample = 0;
    let plot = labelled(ScanExample::Cycloaddition, |path, d| {
        let pair = frontier_pair(d);
        let k = exchange(d, pair);
        sample = k;
        let s = &mut d.frames[k].channels[0];
        let n = s.energies_hartree.len();
        let [a, b] = pair.map(|t| d.tracks[t].levels[k] as usize);
        let mean = (s.energies_hartree[a] + s.energies_hartree[b]) / 2.;
        s.energies_hartree[a] = mean;
        s.energies_hartree[b] = mean;
        for i in 0..n {
            let (x, y) = (s.coefficients[a * n + i], s.coefficients[b * n + i]);
            s.coefficients[a * n + i] = (x + y) * std::f32::consts::FRAC_1_SQRT_2;
            s.coefficients[b * n + i] = (x - y) * std::f32::consts::FRAC_1_SQRT_2;
        }
        path.ts_index = d.frames[k].path_index;
        path.arc_lengths_sqrt_amu_bohr =
            IrcPath::geometric_arc_lengths(&path.trajectory, path.ts_index).unwrap();
    });
    assert_eq!(plot.ts, sample);
    let crossings = plot.symmetry_crossings();
    // The ring sits on the degenerate frame, not between its neighbours.
    assert!(
        crossings
            .iter()
            .any(|r| r.resolved && (r.x - plot.coordinate(sample)).abs() < 1e-9),
        "{crossings:?} at {}",
        plot.coordinate(sample)
    );
    let note = plot.symmetry_note(plot.all_range()).unwrap();
    assert!(!note.contains("lost at TS"), "{note}");
}

#[test]
fn a_half_filled_exchange_or_an_open_end_circles_nothing() {
    // Both tracks hold one electron at P: not a filled–empty exchange.
    let plot = labelled(ScanExample::Cycloaddition, |_, d| {
        let pair = frontier_pair(d);
        let last = d.frames.len() - 1;
        let levels = pair.map(|t| d.tracks[t].levels[last] as usize);
        for level in levels {
            d.frames[last].channels[0].occupations[level] = 1.;
        }
    });
    assert_eq!(plot.symmetry_crossings(), vec![]);
    // A path that ends away from the product.
    let plot = labelled(ScanExample::Cycloaddition, |path, _| {
        path.reached[1] = reshiki::qcdata::IrcEndpoint::Other;
    });
    assert_eq!(plot.ends[1], "End");
    assert_eq!(plot.symmetry_crossings(), vec![]);
    // Unchanged, the same path circles its forbidden exchange.
    assert!(
        !labelled(ScanExample::Cycloaddition, |_, _| {})
            .symmetry_crossings()
            .is_empty()
    );
}

#[test]
fn an_open_shell_path_reads_its_alpha_orbitals() {
    // β exchanges a filled and an empty orbital; each α orbital keeps its filling
    // along the path, the frontier pair both filled. Only α is drawn, so nothing is
    // circled, and the note says α.
    let plot = labelled(ScanExample::Cycloaddition, |_, d| {
        let homo = frontier_pair(d).map(|t| d.tracks[t].levels[0] as usize)[0];
        let tracks = d.tracks.clone();
        for (k, f) in d.frames.iter_mut().enumerate() {
            let mut beta = f.channels[0].clone();
            for q in &mut beta.occupations {
                *q /= 2.;
            }
            for t in tracks.iter().filter(|t| t.channel == 0) {
                f.channels[0].occupations[t.levels[k] as usize] =
                    if t.levels[0] as usize <= homo + 1 {
                        1.
                    } else {
                        0.
                    };
            }
            f.channels.push(beta);
        }
        d.tracks.extend(tracks.into_iter().map(|mut t| {
            t.channel = 1;
            t
        }));
    });
    assert!(plot.unrestricted());
    assert_eq!(
        plot.symmetry_crossings(),
        vec![],
        "a β-only exchange is not α's"
    );
    let note = plot.symmetry_note(plot.all_range()).unwrap();
    assert!(note.starts_with("Symmetry of α orbitals kept on"), "{note}");
}

#[test]
fn a_path_that_leaves_the_mirror_fades_there() {
    let (mut app, result) = path_of(ScanExample::Cycloaddition, |_, d| mix_frontier(d, 10..20));
    symmetry(&mut app, true);
    let chart = chart(&app, &result);
    let plot = chart.plot;
    let note = plot.symmetry_note(chart.range).unwrap();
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
        assert_eq!(
            app.xtb_path_labels(&result, false),
            Labels::Off(reason.to_owned())
        );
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
        Labels::Off(NO_FORMING.to_owned())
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
/// atom order, the saddle at the frame marked TS or else the highest image. An IRC
/// file starts and ends on the relaxed minima, which the app keeps out of the trace.
fn real_path(file: &std::path::Path, numbers: &[u8], irc: bool) -> IrcPath {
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
    let mut ends = [(0., vec![]), (0., vec![])];
    let ts = if irc {
        let width = 3 * numbers.len();
        let last = positions.split_off(positions.len() - width);
        let first = positions.drain(..width).collect();
        ends = [(energies.remove(0), first), (energies.pop().unwrap(), last)];
        ts - 1
    } else {
        ts
    };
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
        ends.map(
            |(energy_hartree, positions_angstrom)| reshiki::qcdata::IrcRelaxedEnd {
                energy_hartree,
                positions_angstrom,
            },
        ),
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
        let path = real_path(&runs.join(file), &f.numbers, name == "4+2");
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
        symmetry_async(&mut app, true).await;
        assert!(matches!(
            app.xtb_path_labels(&result, false),
            Labels::Ready(_)
        ));
        eprintln!("{name}: mirror labels {:?}", labels.elapsed());
        for (view_name, action) in [
            ("energy", DiagramAction::Symmetry(false)),
            ("symmetry", DiagramAction::Symmetry(true)),
            ("wh", DiagramAction::Correlation(true)),
        ] {
            view_async(&mut app, action).await;
            let chart = chart(&app, &result);
            let plot = chart.plot;
            eprintln!(
                "{name} {view_name}: {:?} · {} tracker crossings, {} symmetry crossings circled · WH {:?}",
                plot.symmetry_note(chart.range),
                plot.crossings().count(),
                plot.symmetry_crossings().len(),
                plot.correlation(false)
                    .map(|c| plot.correlation_text(&c, false))
            );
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

#[test]
fn the_last_four_paths_keep_their_labels() {
    let app = opened(ScanExample::Cycloaddition);
    let mut scan = replay(&app.tab.doc, ScanExample::Cycloaddition);
    as_path(&mut scan, |_, _| {});
    let search = super::super::super::saved_search(&scan.result).unwrap();
    let (path, forming) = (search.irc.as_ref().unwrap(), &search.forming_bonds);
    let shown = path.orbitals.get().unwrap();
    let paths: Vec<Arc<WalshDiagram>> = (0..5).map(|_| Arc::new((*shown).clone())).collect();
    let cache = symmetry::LabelCache::default();
    let labels = Arc::new(
        shown
            .label_path(
                path,
                &shown.path_mirrors(path, forming, 0.25),
                forming,
                || false,
            )
            .unwrap(),
    );
    // A's labels arrive; B, C and D are shown; A again finds its labels.
    assert!(symmetry::begin(&cache, path, &paths[0], forming).is_some());
    symmetry::finish(&cache, &Arc::downgrade(&paths[0]), Ok(labels.clone()));
    for other in &paths[1..4] {
        assert_eq!(symmetry::labels(&cache, path, other, forming), Labels::Idle);
    }
    let ready = Labels::Ready(labels);
    assert_eq!(symmetry::labels(&cache, path, &paths[0], forming), ready);
    // A fifth path drops the least recently shown, B, not A.
    let _ = symmetry::labels(&cache, path, &paths[4], forming);
    assert_eq!(cache.borrow().len(), 4);
    assert_eq!(symmetry::labels(&cache, path, &paths[0], forming), ready);
}

/// The GFN2-xTB [4+2] IRC from `reshiki --cli ts` with its sampled path orbitals.
/// Its first frame is the relaxed reactant, 0.6 Å from the next: no frames between.
fn diels_alder_fixture() -> (WalshDiagram, IrcPath) {
    #[derive(serde::Deserialize)]
    struct Fixture {
        diagram: WalshDiagram,
        path: IrcPath,
    }
    let raw = miniz_oxide::inflate::decompress_to_vec_zlib(include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/crates/qcdata/tests/fixtures/wh-diels-alder-irc.json.zlib"
    )))
    .unwrap();
    let Fixture { diagram, path } = serde_json::from_slice(&raw).unwrap();
    (diagram, path)
}

fn diels_alder_irc() -> Plot {
    let (diagram, path) = diels_alder_fixture();
    let forming = [[0, 5], [3, 4]];
    let mirrors = diagram.path_mirrors(&path, &forming, 0.25);
    let labels = diagram
        .label_path(&path, &mirrors, &forming, || false)
        .unwrap();
    path.orbitals.publish(Arc::new(diagram));
    let mut plot = Plot::new(&path).unwrap();
    plot.mirrors = symmetry::named_mirrors(&mirrors, &forming);
    plot.path_labels = Some(Arc::new(labels));
    plot
}

#[test]
fn a_real_path_breaks_its_lines_instead_of_jumping() {
    let plot = diels_alder_irc();
    let (n, (x0, x1)) = (plot.samples(), plot.span);
    let early = |x: f64| ((x - x0) / (x1 - x0)).abs() <= 0.1;
    let jump = |t: usize, k: usize| {
        let track = plot.track(t);
        (plot.track_energy(track, k) - plot.track_energy(track, k - 1)).abs()
    };
    let mut broken = 0;
    for (t, _) in plot.tracks() {
        for k in 1..n {
            let step = plot.step(t, k).unwrap();
            if plot.joined(t, k) {
                // No drawn segment leaps without an overlap that confirms it.
                assert!(
                    jump(t, k) <= reshiki::qcdata::walsh::STEEP_EV
                        || step >= reshiki::qcdata::walsh::CONFIRMED,
                    "{t} {k}"
                );
                // A line near R keeps its filling: nothing fills or empties there.
                if early(plot.coordinate(k)) {
                    let class = |k| symmetry::electrons_class(plot.electrons(false, t, k));
                    assert_eq!(class(k - 1), class(k), "{t} {k}");
                }
            } else if jump(t, k) > reshiki::qcdata::walsh::STEEP_EV {
                broken += 1;
            }
        }
    }
    assert!(
        broken > 0,
        "the relaxed reactant's 6 eV swap is broken, not drawn"
    );
    // No filled and empty lines cross at the start of the reaction.
    assert!(
        plot.symmetry_crossings().iter().all(|r| !early(r.x)),
        "{:?}",
        plot.symmetry_crossings()
    );
}

#[test]
fn the_gap_band_follows_the_drawn_frontier_lines() {
    // At the [2+2] exchange the two frontier levels are degenerate and share two
    // electrons, one each: the band pinches there instead of jumping a level.
    let mut sample = 0;
    let (mut app, result) = path_of(ScanExample::Cycloaddition, |_, d| {
        let pair = frontier_pair(d);
        let k = exchange(d, pair);
        sample = k;
        let s = &mut d.frames[k].channels[0];
        let [a, b] = pair.map(|t| d.tracks[t].levels[k] as usize);
        let mean = (s.energies_hartree[a] + s.energies_hartree[b]) / 2.;
        for level in [a, b] {
            s.energies_hartree[level] = mean;
            s.occupations[level] = 1.;
        }
    });
    let plot = chart(&app, &result).plot;
    let band = plot.gap_band().unwrap();
    for (k, &(x, low, high)) in band.iter().enumerate() {
        let (homo, lumo) = (plot.homo(k).unwrap(), plot.lumo(k).unwrap());
        assert_eq!(x, plot.coordinate(k));
        assert_eq!(
            (low, high),
            (plot.energy(k, homo), plot.energy(k, lumo)),
            "{k}"
        );
        // Never wider than the two frontier levels: no level above the HOMO's.
        assert!(homo.max(lumo) <= homo.min(lumo) + 1, "{k}");
    }
    let (_, low, high) = band[sample];
    assert!(
        (high - low).abs() < 1e-9,
        "the band pinches at the shared pair"
    );
    // Once filled and empty lines cross, a band between ranks means nothing.
    symmetry(&mut app, true);
    assert_eq!(chart(&app, &result).plot.gap_band(), None);
}

/// Release timing on the real [4+2] IRC: the label job, and the redraw when the view
/// toggles Energy ↔ Symmetry with the labels cached — the view update, the chart
/// and its geometry from an empty canvas cache, as after the key changes.
#[tokio::test]
#[ignore = "timing: run with --release"]
async fn manual_symmetry_toggle_redraw() {
    use iced::advanced::renderer::Headless;
    use iced::widget::canvas::Program;
    use iced::{Rectangle, Size, Theme, mouse};
    let plot = diels_alder_irc();
    let (path, diagram) = {
        let raw = miniz_oxide::inflate::decompress_to_vec_zlib(include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/crates/qcdata/tests/fixtures/wh-diels-alder-irc.json.zlib"
        )))
        .unwrap();
        let v: serde_json::Value = serde_json::from_slice(&raw).unwrap();
        let path: IrcPath = serde_json::from_value(v["path"].clone()).unwrap();
        let diagram: WalshDiagram = serde_json::from_value(v["diagram"].clone()).unwrap();
        (path, diagram)
    };
    let mirrors = plot.path_labels.as_ref().unwrap().mirrors.clone();
    let mut label_times = vec![];
    for _ in 0..5 {
        let started = std::time::Instant::now();
        std::hint::black_box(
            diagram
                .label_path(&path, &mirrors, &[[0, 5], [3, 4]], || false)
                .unwrap(),
        );
        label_times.push(started.elapsed().as_secs_f64() * 1e3);
    }
    label_times.sort_by(f64::total_cmp);
    println!(
        "PERF,labels,[4+2] 30 samples,median_ms,{:.1}",
        label_times[2]
    );
    let (mut app, result) = path_of(ScanExample::DielsAlder, move |p, d| {
        *p = path;
        *d = diagram;
    });
    symmetry_async(&mut app, true).await;
    let renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .unwrap();
    for (place, size) in [
        ("inspector", Size::new(288., 220.)),
        ("dock", Size::new(760., 260.)),
    ] {
        for on in [false, true] {
            let mut times = vec![];
            for _ in 0..40 {
                let started = std::time::Instant::now();
                send(
                    &mut app,
                    TsAction::OrbitalDiagram(DiagramAction::Symmetry(on)),
                );
                let (chart, _) = app.xtb_orbital_chart(&result, None, true, false).unwrap();
                assert_eq!(chart.plot.path_labels.is_some(), on);
                std::hint::black_box(chart.draw(
                    &Default::default(),
                    &renderer,
                    &Theme::Light,
                    Rectangle::with_size(size),
                    mouse::Cursor::Unavailable,
                ));
                times.push(started.elapsed().as_secs_f64() * 1e3);
            }
            times.sort_by(f64::total_cmp);
            println!(
                "PERF,toggle to {},{place},median_ms,{:.2},p95_ms,{:.2},max_ms,{:.2}",
                if on { "Symmetry" } else { "Energy" },
                times[times.len() / 2],
                times[times.len() * 95 / 100],
                times[times.len() - 1]
            );
        }
    }
}

#[test]
fn labels_finish_in_the_tab_that_asked() {
    let (mut app, result) = path_of(ScanExample::DielsAlder, |_, _| {});
    let origin = app.tab.id;
    let task = app.update(Message::Xtb(XtbAction::Ts(TsAction::OrbitalDiagram(
        DiagramAction::Symmetry(true),
    ))));
    // The chemist moves to another drawing while the labels are worked out.
    app.add_tab();
    finish(&mut app, task);
    let _ = app.update(Message::Tabs(crate::app::tabs::Action::Select(origin)));
    assert!(matches!(
        app.xtb_path_labels(&result, false),
        Labels::Ready(_)
    ));
}

#[test]
fn the_energy_view_and_its_figure_break_the_real_jump_too() {
    // The bundled IRC's first step moves a line 6.12 eV with overlap 0.552: it does
    // not carry over, in the Energy view as in Symmetry.
    let mut plot = diels_alder_irc();
    plot.path_labels = None;
    let jump = |t: usize, k: usize| {
        let track = plot.track(t);
        (plot.track_energy(track, k) - plot.track_energy(track, k - 1)).abs()
    };
    let (t, _) = plot
        .tracks()
        .find(|&(t, _)| jump(t, 1) > 6.)
        .expect("the relaxed reactant's swap");
    assert!((plot.step(t, 1).unwrap() - 0.552).abs() < 1e-3);
    assert!(!plot.joined(t, 1));
    for (t, track) in plot.tracks() {
        for k in 1..plot.samples() {
            if plot.level(track, k - 1) != plot.level(track, k) && plot.joined(t, k) {
                assert!(
                    reshiki::qcdata::walsh::carries_over(plot.step(t, k).unwrap(), jump(t, k)),
                    "{t} {k}"
                );
            }
        }
    }
    // The placed Energy figure draws no 6 eV character line.
    let (mut app, _) = path_of(ScanExample::DielsAlder, |p, d| {
        let fixture = diels_alder_fixture();
        *p = fixture.1;
        *d = fixture.0;
    });
    let before = app.tab.doc.graphics.len();
    send(&mut app, TsAction::OrbitalDiagram(DiagramAction::Place));
    let doc = &app.tab.doc;
    let ticks: Vec<(f64, f32)> = doc
        .annotations
        .iter()
        .filter_map(|a| Some((a.text.replace('−', "-").parse::<f64>().ok()?, a.position.y)))
        .collect();
    let [(e0, y0), (e1, y1)] = [ticks[0], ticks[1]];
    let per_ev = ((y1 - y0) as f64 / (e1 - e0)).abs();
    for g in &doc.graphics[before..] {
        if g.style.pattern != reshiki::graphics::LinePattern::Dashed {
            continue;
        }
        let mut last = None;
        for command in &g.path {
            match *command {
                reshiki::graphics::PathCommand::Move(p) => last = Some(p),
                reshiki::graphics::PathCommand::Line(p) => {
                    if let Some(q) = last {
                        assert!(((p.y - q.y) as f64).abs() / per_ev < 5., "{q:?} → {p:?}");
                    }
                    last = Some(p);
                }
                _ => last = None,
            }
        }
    }
}

#[test]
fn a_crossing_hidden_by_a_coarse_step_is_marked_unresolved() {
    // The [2+2] frontier pair keeps distinct labels and swaps 2/0 → 0/2 across one
    // step, but that step is too coarse to carry either line.
    let plot = labelled(ScanExample::Cycloaddition, |_, d| {
        let pair = frontier_pair(d);
        let k = exchange(d, pair);
        let n = d.frames.len();
        for track in &mut d.tracks {
            track.steps = vec![1.; n];
        }
        for t in pair {
            d.tracks[t].steps[k] = 0.4;
        }
    });
    let rings = plot.symmetry_crossings();
    assert!(rings.iter().any(|r| !r.resolved), "{rings:?}");
    assert!(
        rings.iter().all(|r| !r.resolved),
        "no resolved ring across the break"
    );
    let note = plot.symmetry_note(plot.all_range()).unwrap();
    assert!(note.contains("(path too coarse to resolve)"), "{note}");
    let ring = rings[0];
    assert!(note.contains(&format!(
        "crossing between frames {} and {}",
        ring.step,
        ring.step + 1
    )));
}

#[test]
fn a_shared_orbital_triplet_reads_its_alpha_filling() {
    // GFN2 keeps one set of orbitals for a triplet: six α and four β electrons on the
    // frontier, as α and shared β occupations.
    let plot = labelled(ScanExample::Cycloaddition, |_, d| {
        let homo = frontier_pair(d).map(|t| d.tracks[t].levels[0] as usize)[0];
        for f in &mut d.frames {
            let s = &mut f.channels[0];
            let alpha: Vec<f64> = (0..s.occupations.len())
                .map(|l| f64::from(u8::from(l <= homo + 1)))
                .collect();
            s.shared_beta = (0..s.occupations.len())
                .map(|l| f64::from(u8::from(l < homo)))
                .collect();
            s.occupations = alpha;
        }
    });
    let homo = plot.homo(0).unwrap();
    assert_eq!(plot.lumo(0), Some(homo - 1), "two half-filled levels");
    assert!(plot.alpha_only());
    let note = plot.symmetry_note(plot.all_range()).unwrap();
    assert!(note.starts_with("Symmetry of α orbitals"), "{note}");
}

#[test]
fn the_screen_reader_counts_the_rings_drawn() {
    let (mut app, result) = path_of(ScanExample::Cycloaddition, |_, _| {});
    symmetry(&mut app, true);
    let chart = chart(&app, &result);
    let rings = chart.plot.symmetry_crossings().len();
    assert!(rings > 0);
    let name = chart.plot.accessible_name(false, chart.range);
    assert!(
        name.contains(&format!("· {rings} filled–empty crossings")),
        "{name}"
    );
}

#[test]
fn no_circle_sits_on_the_broken_first_step() {
    // The bundled IRC's relaxed reactant is not carried over to the next frame: no
    // crossing is circled across that step, in either view, panel or figure. A pair
    // whose lines both carry over keeps its circle, as anywhere else.
    let plot = diels_alder_irc();
    let first = {
        let (a, b) = (plot.coordinate(0), plot.coordinate(1));
        move |x: f64| (a.min(b)..=a.max(b)).contains(&x)
    };
    assert!(plot.symmetry_crossings().iter().all(|r| !first(r.x)));
    let mut energy = plot.clone();
    energy.path_labels = None;
    let before = energy
        .diagram
        .crossings
        .iter()
        .filter(|c| c.channel == 0 && c.kind != reshiki::qcdata::walsh::CrossingKind::Degenerate)
        .count();
    let near_r: Vec<usize> = energy
        .crossings()
        .filter(|&i| first(energy.crossing_point(i).0))
        .collect();
    assert_eq!(before, 51);
    // The tracker moves a crossing from the step that made it down the narrowing gap:
    // no circle's narrowing stretch may hold a step either line does not carry over.
    let broken = |t: usize, k: usize| !energy.joined(t, k);
    for i in energy.crossings() {
        let c = energy.crossing(i);
        let [a, b] = c.tracks.map(|t| energy.track(t));
        let gap = |k: usize| (energy.track_energy(a, k) - energy.track_energy(b, k)).abs();
        let mut first = c.sample.saturating_sub(1);
        while first > 0 && gap(first - 1) > gap(first) {
            first -= 1;
        }
        let mut last = (c.sample + 1).min(energy.samples() - 1);
        while last + 1 < energy.samples() && gap(last + 1) > gap(last) {
            last += 1;
        }
        for k in first + 1..=last {
            assert!(
                c.tracks.iter().all(|&t| !broken(t, k)),
                "{c:?} across step {k}"
            );
        }
    }
    for &i in &near_r {
        let c = energy.crossing(i);
        for &t in &c.tracks {
            assert!(energy.joined(t, 1), "{c:?}");
        }
        // Never a filled line meeting an empty one at the start of the reaction.
        let [a, b] = c
            .tracks
            .map(|t| symmetry::electrons_class(energy.electrons(false, t, 0)));
        assert_eq!(a, b, "{c:?}");
    }
    // The placed figures of both views circle what their panels circle.
    use reshiki::graphics::PathCommand;
    use reshiki::palette::{Color, Hue, Row};
    let (mut app, result) = path_of(ScanExample::DielsAlder, |p, d| {
        (*d, *p) = diels_alder_fixture();
    });
    for (on, expected) in [(false, near_r.len()), (true, 0)] {
        symmetry(&mut app, on);
        let span = chart(&app, &result).plot.span;
        let before = app.tab.doc.graphics.len();
        send(&mut app, TsAction::OrbitalDiagram(DiagramAction::Place));
        let placed = &app.tab.doc.graphics[before..];
        let xs: Vec<f32> = placed[0]
            .path
            .iter()
            .filter_map(|c| match c {
                PathCommand::Move(p) | PathCommand::Line(p) => Some(p.x),
                _ => None,
            })
            .collect();
        let (left, right) = (
            xs.iter().copied().fold(f32::INFINITY, f32::min),
            xs.iter().copied().fold(f32::NEG_INFINITY, f32::max),
        );
        let coordinate =
            |x: f32| span.0 + f64::from((x - left) / (right - left)) * (span.1 - span.0);
        let rings = placed
            .iter()
            .filter(|g| g.style.stroke == Color::Palette(Hue::Amber, Row::Strong))
            .flat_map(|g| g.path.chunks(6))
            .filter(|ring| {
                let xs: Vec<f32> = ring
                    .iter()
                    .flat_map(|c| match *c {
                        PathCommand::Move(p) | PathCommand::Line(p) => vec![p.x],
                        PathCommand::Cubic(a, b, c) => vec![a.x, b.x, c.x],
                        PathCommand::Close => vec![],
                    })
                    .collect();
                let (lo, hi) = (
                    xs.iter().copied().fold(f32::INFINITY, f32::min),
                    xs.iter().copied().fold(f32::NEG_INFINITY, f32::max),
                );
                first(coordinate((lo + hi) / 2.))
            })
            .count();
        assert_eq!(rings, expected, "symmetry {on}");
    }
}

#[test]
fn the_screen_reader_counts_only_the_rings_in_view() {
    // Zoomed to the frontier, a screen reader hears the circles it can see.
    let mut energy = diels_alder_irc();
    energy.path_labels = None;
    let window = energy.frontier_range();
    let all = energy.crossings().count();
    let seen = energy
        .crossings()
        .filter(|&i| (window.0..=window.1).contains(&energy.crossing_point(i).1))
        .count();
    assert!(seen < all, "{seen} of {all}");
    let name = energy.accessible_name(false, window);
    assert!(
        name.contains(&format!("· {seen} crossings circled")),
        "{name}"
    );
    // The Symmetry view's ring, scrolled out of the window, is not counted.
    let symmetric = labelled(ScanExample::Cycloaddition, |_, _| {});
    let ring = symmetric.symmetry_crossings()[0];
    let above = (ring.energy + 1., ring.energy + 5.);
    let name = symmetric.accessible_name(false, above);
    assert!(name.contains("· 0 filled–empty crossings"), "{name}");
}

#[test]
fn a_search_without_a_path_offers_orbitals_along_the_path() {
    // The thermal [2+2] has no clean saddle: the search keeps only its NEB band, so
    // there is no IRC to draw orbitals on. Its Path tab offers the scan in one click.
    let (mut app, result) = scanned_with(ScanExample::Cycloaddition, |scan| {
        as_path(scan, |_, _| {});
        let search = scan
            .result
            .run
            .as_mut()
            .and_then(|r| r.transition_state.as_mut())
            .unwrap();
        search.irc = None;
    });
    assert!(super::super::super::irc::saved(&result).is_none());
    assert!(app.xtb_orbital_chart(&result, None, true, false).is_none());
    let arrow = app.tab.doc.reactions[0].arrow;
    let shown = app.xtb_shown().unwrap();
    assert_eq!(app.xtb_follow_orbitals_offer(&shown), Some(arrow));
    send(&mut app, TsAction::FollowOrbitals(arrow));
    assert!(app.xtb_scan_running(), "{}", app.status);
}

/// The [2+2] search without a path, its Path tab in the 288 pt inspector: the offer
/// fits, and with RESHIKI_WH_EVIDENCE_DIR set it is saved as a PNG.
#[tokio::test]
#[ignore = "Opt-in renderer check: needs a graphics adapter"]
async fn the_offer_fits_the_inspector() {
    use iced::advanced::widget::{Id, Operation, Tree};
    use iced::advanced::{Layout, Renderer as _, layout, renderer::Headless};
    use iced::{Rectangle, Size, Theme, mouse};
    let (app, _) = scanned_with(ScanExample::Cycloaddition, |scan| {
        as_path(scan, |_, _| {});
        let search = scan
            .result
            .run
            .as_mut()
            .and_then(|r| r.transition_state.as_mut())
            .unwrap();
        search.irc = None;
    });
    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .unwrap();
    let width = 288.;
    let shown = app.xtb_shown().unwrap();
    let mut view: Element<'_, Message> = iced::widget::container(app.xtb_ts_path(&shown, true))
        .width(width)
        .style(|theme: &Theme| iced::widget::container::Style {
            background: Some(theme.palette().background.into()),
            ..Default::default()
        })
        .into();
    let mut tree = Tree::new(view.as_widget());
    let limits = layout::Limits::new(Size::ZERO, Size::new(width, 4000.));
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
    assert!(texts.0.iter().any(|(t, _)| t == "Orbitals along the path"));
    for (text, bounds) in &texts.0 {
        assert!(bounds.x + bounds.width <= width + 0.5, "{text}: {bounds:?}");
    }
    let Some(dir) = std::env::var_os("RESHIKI_WH_EVIDENCE_DIR") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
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
        .save(dir.join("neb-only-2+2-path.png"))
        .unwrap();
}

#[test]
fn thermal_tails_leave_the_frontier_in_place() {
    // A closed shell at finite electronic temperature: 1.999 and 0.001 electrons on
    // the frontier pair are filled and empty, not a shared pair.
    let mut homo = 0;
    let plot = labelled(ScanExample::Cycloaddition, |_, d| {
        let level = frontier_pair(d).map(|t| d.tracks[t].levels[0] as usize)[0];
        homo = level;
        let s = &mut d.frames[0].channels[0];
        s.occupations[level] = 1.999;
        s.occupations[level + 1] = 0.001;
    });
    assert_eq!((plot.homo(0), plot.lumo(0)), (Some(homo), Some(homo + 1)));
}

#[test]
fn each_path_keeps_its_own_view() {
    // Symmetry on A, Symmetry on B, back to A: A opens on Energy, as its controls say.
    let (mut app, a) = path_of(ScanExample::DielsAlder, |_, _| {});
    let mut other = replay(&app.tab.doc, ScanExample::DielsAlder);
    as_path(&mut other, |_, _| {});
    let identity = app.xtb_path_identity(app.tab.doc.reactions[0].arrow);
    app.xtb_scan_store(&other, identity);
    let b = app.tab.doc.science.results.last().unwrap().result.clone();
    assert!(!Arc::ptr_eq(&a, &b));
    open_path(&mut app, &a);
    symmetry(&mut app, true);
    assert!(shows(&app, &a), "A shown");
    open_path(&mut app, &b);
    assert!(shows(&app, &b), "B shown");
    symmetry(&mut app, true);
    assert!(chart(&app, &b).plot.path_labels.is_some());
    open_path(&mut app, &a);
    let (chart, view) = app.xtb_orbital_chart(&a, None, true, false).unwrap();
    assert!(!view.symmetry, "A's controls show Energy");
    assert!(chart.plot.path_labels.is_none(), "and so do its lines");
}

/// Switch to the Woodward–Hoffmann view, letting the label job finish.
fn correlation(app: &mut App) {
    let task = app.update(Message::Xtb(XtbAction::Ts(TsAction::OrbitalDiagram(
        DiagramAction::Correlation(true),
    ))));
    finish(app, task);
}

#[test]
fn the_wh_view_finds_the_2_2_forbidden_and_light_allowed() {
    let (mut app, result) = path_of(ScanExample::Cycloaddition, |_, _| {});
    correlation(&mut app);
    let chart = chart(&app, &result);
    assert!(chart.correlation && chart.plot.path_labels.is_some());
    let c = chart.plot.correlation(false).unwrap();
    let thermal = chart.plot.correlation_text(&c, false);
    assert!(
        thermal.starts_with("Symmetry-forbidden (thermal) · filled"),
        "{thermal}"
    );
    assert!(
        !thermal.contains('Å'),
        "a path verdict names no distance: {thermal}"
    );
    assert!(
        chart.plot.correlation_ring(&c).is_some(),
        "the forbidden crossing is circled"
    );
    // Filled lines start filled, empty lines empty: two electrons each on the filled.
    assert!(c.levels.iter().any(|l| l.electrons == 2) && c.levels.iter().any(|l| l.electrons == 0));
    send(
        &mut app,
        TsAction::OrbitalDiagram(DiagramAction::Light(true)),
    );
    let chart = super::chart(&app, &result);
    assert!(chart.light && chart.correlation);
    let c = chart.plot.correlation(true).unwrap();
    let light = chart.plot.correlation_text(&c, true);
    assert!(light.starts_with("Symmetry-allowed"), "{light}");
    assert_eq!(c.levels.iter().filter(|l| l.electrons == 1).count(), 2);
}

#[test]
fn the_wh_view_finds_the_4_2_allowed_and_light_forbidden() {
    let (mut app, result) = path_of(ScanExample::DielsAlder, |_, _| {});
    correlation(&mut app);
    let plot = chart(&app, &result).plot;
    let c = plot.correlation(false).unwrap();
    assert!(
        plot.correlation_text(&c, false)
            .starts_with("Symmetry-allowed")
    );
    assert_eq!(plot.correlation_ring(&c), None);
    let c = plot.correlation(true).unwrap();
    assert!(
        plot.correlation_text(&c, true)
            .starts_with("Symmetry-forbidden (qualitative promotion)")
    );
}

#[test]
fn a_saddle_without_its_mirror_gets_no_wh_verdict() {
    let (mut app, result) = path_of(ScanExample::Cycloaddition, |_, d| {
        let saddle = d.frames.len() / 2;
        mix_frontier(d, saddle..saddle + 1);
    });
    correlation(&mut app);
    let plot = chart(&app, &result).plot;
    let c = plot.correlation(false).unwrap();
    assert_eq!(
        plot.correlation_text(&c, false),
        "Symmetry is lost at the saddle"
    );
    assert_eq!(plot.correlation_ring(&c), None);
}

#[test]
fn the_switch_moves_between_three_views() {
    let (mut app, result) = path_of(ScanExample::DielsAlder, |_, _| {});
    correlation(&mut app);
    assert!(chart(&app, &result).correlation);
    symmetry(&mut app, true);
    let shown = chart(&app, &result);
    assert!(!shown.correlation && shown.plot.path_labels.is_some());
    symmetry(&mut app, false);
    let shown = chart(&app, &result);
    assert!(!shown.correlation && shown.plot.path_labels.is_none());
}

#[test]
fn place_and_export_draw_the_wh_view() {
    let (mut app, _) = path_of(ScanExample::Cycloaddition, |_, _| {});
    correlation(&mut app);
    let before = app.tab.doc.annotations.len();
    send(&mut app, TsAction::OrbitalDiagram(DiagramAction::Place));
    let texts: Vec<_> = app.tab.doc.annotations[before..]
        .iter()
        .map(|a| a.text.as_str())
        .collect();
    assert!(texts.contains(&"Symmetry-forbidden (thermal)"), "{texts:?}");
    assert!(texts.iter().any(|t| t.ends_with("↑↓")), "{texts:?}");
    assert!(texts.contains(&"R") && texts.contains(&"P"), "{texts:?}");
    let svg = reshiki::scene::svg(&app.tab.doc);
    assert!(svg.contains("Symmetry-forbidden (thermal)"));
}

#[test]
fn a_path_that_misses_the_product_gets_no_wh_verdict() {
    let plot = labelled(ScanExample::Cycloaddition, |path, _| {
        path.reached[1] = reshiki::qcdata::IrcEndpoint::Other;
    });
    let c = plot.correlation(false).unwrap();
    assert_eq!(
        plot.correlation_text(&c, false),
        "The path does not join the drawn reactants and product"
    );
    assert_eq!(plot.correlation_ring(&c), None);
    assert!(c.levels.is_empty() && !c.rigid);
    // A path that returns to the reactant at both ends is no reaction either.
    let plot = labelled(ScanExample::Cycloaddition, |path, _| {
        path.reached = [reshiki::qcdata::IrcEndpoint::Reactant; 2];
    });
    let c = plot.correlation(false).unwrap();
    assert_eq!(
        plot.correlation_text(&c, false),
        "The path does not join the drawn reactants and product"
    );
}

#[test]
fn an_open_shell_path_gets_no_invented_pairs() {
    let plot = labelled(ScanExample::Cycloaddition, |_, d| {
        for f in &mut d.frames {
            let mut beta = f.channels[0].clone();
            for q in &mut beta.occupations {
                *q /= 2.;
            }
            for q in &mut f.channels[0].occupations {
                *q /= 2.;
            }
            f.channels.push(beta);
        }
        let beta: Vec<_> = d
            .tracks
            .iter()
            .cloned()
            .map(|mut t| {
                t.channel = 1;
                t
            })
            .collect();
        d.tracks.extend(beta);
    });
    let c = plot.correlation(false).unwrap();
    assert!(
        c.levels.is_empty(),
        "no bars drawn for occupations it cannot read"
    );
    assert_eq!(
        plot.correlation_text(&c, false),
        "The WH diagram needs a closed-shell path"
    );
}

#[test]
fn light_stays_with_the_wh_view() {
    // WH with Light, then Symmetry: the placed Symmetry figure is the ground state.
    let place = |light_first: bool| {
        let (mut app, _) = path_of(ScanExample::Cycloaddition, |_, _| {});
        if light_first {
            correlation(&mut app);
            send(
                &mut app,
                TsAction::OrbitalDiagram(DiagramAction::Light(true)),
            );
        }
        symmetry(&mut app, true);
        let before = app.tab.doc.graphics.len();
        send(&mut app, TsAction::OrbitalDiagram(DiagramAction::Place));
        app.tab.doc.graphics[before..]
            .iter()
            .map(|g| (g.style.stroke, g.style.pattern, g.style.width_pt.to_bits()))
            .collect::<Vec<_>>()
    };
    assert_eq!(place(true), place(false));
}

#[test]
fn the_wh_view_opens_on_its_own_levels() {
    // A zoom into the deep occupied band in Energy does not leave WH blank.
    let (mut app, result) = path_of(ScanExample::Cycloaddition, |_, _| {});
    send(
        &mut app,
        TsAction::OrbitalDiagram(DiagramAction::Range(Some((-40., -30.)))),
    );
    correlation(&mut app);
    let chart = chart(&app, &result);
    assert_eq!(Some(chart.range), chart.plot.correlation_range(false));
}

#[test]
fn an_undecided_path_draws_no_columns_and_offers_the_rigid_path() {
    let plot = labelled(ScanExample::Cycloaddition, |_, d| {
        let saddle = d.frames.len() / 2;
        mix_frontier(d, saddle..saddle + 1);
    });
    let c = plot.correlation(false).unwrap();
    assert!(matches!(
        c.verdict,
        reshiki::qcdata::walsh::symmetry::Verdict::Unknown { .. }
    ));
    assert!(
        c.levels.is_empty(),
        "no bars at the saddle labelled R and P"
    );
    assert!(c.rigid);
}

#[test]
fn the_columns_name_the_frames_they_read() {
    let full = labelled(ScanExample::Cycloaddition, |_, _| {});
    let c = full.correlation(false).unwrap();
    assert_eq!(c.columns(&full), ["R".to_owned(), "P".to_owned()]);
    // The first two frames lose the mirror: the left column is frame 3.
    let partial = labelled(ScanExample::Cycloaddition, |_, d| mix_frontier(d, 0..2));
    let c = partial.correlation(false).unwrap();
    assert_eq!(*c.range.start(), 2, "{:?}", c.verdict);
    assert_eq!(c.columns(&partial)[0], "Frame 3");
}

#[test]
fn the_descriptions_name_each_orbitals_part_in_the_forming_bonds() {
    let (mut app, result) = path_of(ScanExample::Cycloaddition, |_, _| {});
    correlation(&mut app);
    let plot = chart(&app, &result).plot;
    let c = plot.correlation(false).unwrap();
    let level = &c.levels[0];
    assert!(
        plot.describe(level.track, false)
            .contains("% on the forming bonds at TS‡")
    );
    assert!(correlation::describe(&plot, &c, false).contains("% on the forming bonds"));
}

#[test]
fn recomputed_orbitals_are_labelled_again() {
    // Symmetry on, then the path orbitals are recomputed (a new diagram on the same
    // path): the labels are worked out again instead of staying idle.
    let (mut app, result) = path_of(ScanExample::Cycloaddition, |_, _| {});
    correlation(&mut app);
    let path = super::super::super::irc::saved(&result).unwrap();
    let again = (*path.orbitals.get().unwrap()).clone();
    path.orbitals.publish(Arc::new(again));
    assert_eq!(app.xtb_path_labels(&result, false), Labels::Idle);
    let task = app.xtb_relabel_shown();
    finish(&mut app, task);
    assert!(matches!(
        app.xtb_path_labels(&result, false),
        Labels::Ready(_)
    ));
}

#[test]
fn the_export_command_writes_the_wh_view() {
    use iced::futures::StreamExt;
    let (mut app, _) = path_of(ScanExample::Cycloaddition, |_, _| {});
    correlation(&mut app);
    // Live text, so the file's words can be read back.
    app.appearance.export_svg_live_text = true;
    let task = app.update(Message::Xtb(XtbAction::Ts(TsAction::OrbitalDiagram(
        DiagramAction::Export("svg"),
    ))));
    let mut stream = iced_runtime::task::into_stream(task).unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let mut svg = None;
    while let Some(action) = runtime.block_on(stream.next()) {
        // The tab's export: the file's bytes, before the save dialog.
        if let iced_runtime::Action::Output(Message::Tab(_, message)) = action
            && let Message::ExportReady(export) = *message
        {
            svg = Some(String::from_utf8(export.bytes).unwrap());
        }
    }
    let svg = svg.expect("the export finishes");
    assert!(
        svg.contains("Symmetry-forbidden (thermal)"),
        "the verdict is in the file"
    );
}

#[test]
fn a_canceled_agent_stops_labeling_a_saved_path_without_reporting_an_energy_fallback() {
    use reshiki::path_orbitals::report;
    let (_, result) = path_of(ScanExample::DielsAlder, |_, _| {});
    let search = super::super::super::saved_search(&result).unwrap();
    let path = search.irc.as_ref().unwrap();
    let calls = std::cell::Cell::new(0);
    let view = report::resolve_with_cancel(path, &search.forming_bonds, None, || {
        calls.set(calls.get() + 1);
        true
    });
    assert!(view.is_none());
    assert!(
        calls.get() >= 2,
        "the label computation must check cancellation too"
    );
}

/// `reshiki --cli path-orbitals` reports and exports what the Path tab shows: on the
/// real GFN2-xTB Diels–Alder path, its plot, labels, verdict, JSON and SVG file are
/// the app's.
#[test]
fn the_cli_reports_and_exports_what_the_path_tab_shows() {
    use iced::futures::StreamExt;
    use reshiki::path_orbitals::report::{self, View};
    let (mut app, result) = path_of(ScanExample::DielsAlder, |_, _| {});
    correlation(&mut app);
    let gui = chart(&app, &result).plot;
    let search = super::super::super::saved_search(&result).unwrap();
    let path = search.irc.as_ref().unwrap();
    let forming = &search.forming_bonds;
    let (cli, off) = report::plot(path, forming, View::Wh).unwrap();
    assert_eq!(off, None);
    assert_eq!(cli.mirrors, gui.mirrors);
    assert_eq!(cli.path_labels, gui.path_labels);
    let c = cli.correlation(false).unwrap();
    assert_eq!(Some(&c), gui.correlation(false).as_ref());
    assert_eq!(
        cli.correlation_text(&c, false),
        "Symmetry-allowed · every filled level correlates with a filled level"
    );
    // Headless S/A colouring: every correlated level has a label of S and A letters.
    for level in &c.levels {
        let label = level.label.as_deref().unwrap();
        assert!(label.chars().all(|l| matches!(l, 'S' | 'A')), "{label}");
    }
    let json = |plot| {
        report::json(
            plot,
            path,
            (forming, &search.breaking_bonds),
            (View::Wh, false, None),
            true,
        )
    };
    assert_eq!(json(&cli), json(&gui));
    let value = json(&cli);
    assert_eq!(value["symmetry"]["status"], "labelled");
    assert_eq!(
        value["symmetry"]["correlation"]["verdict"]["kind"],
        "allowed"
    );

    // The app's Export, with the default appearance, against the CLI's figure. The
    // export takes the open document's drawing style; the example keeps its saved
    // legacy style, so the comparison is on a document in the default style.
    app.tab.doc.drawing_style = reshiki::document::Document::default().drawing_style;
    let task = app.update(Message::Xtb(XtbAction::Ts(TsAction::OrbitalDiagram(
        DiagramAction::Export("svg"),
    ))));
    let mut stream = iced_runtime::task::into_stream(task).unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let mut exported = None;
    while let Some(action) = runtime.block_on(stream.next()) {
        if let iced_runtime::Action::Output(Message::Tab(_, message)) = action
            && let Message::ExportReady(export) = *message
        {
            exported = Some(export.bytes);
        }
    }
    // The CLI's own SVG: a new document, so the default style, and no result link.
    let svg = runtime
        .block_on(report::svg(&cli, report::shown(View::Wh, false)))
        .unwrap();
    let exported = exported.expect("the export finishes");
    assert!(exported == svg, "the CLI's SVG is the app's export");
}

/// An open-shell localized orbital names its own spin once, in the CLI as in the tab.
#[test]
fn open_shell_localized_labels_name_their_spin_once() {
    use reshiki::path_orbitals::report::{self, View};
    let (_, result) = path_of(ScanExample::DielsAlder, |p, d| {
        let symbols: Vec<_> = p
            .trajectory
            .numbers
            .iter()
            .map(|&z| reshiki::chemistry::ELEMENTS[usize::from(z)].symbol)
            .collect();
        let geometry = |i| p.orbital_frame(i).map(|frame| frame.positions_angstrom);
        d.localize(geometry, &symbols, || false).unwrap();
    });
    let search = super::super::super::saved_search(&result).unwrap();
    let path = search.irc.as_ref().unwrap();
    let mut diagram = (*path.orbitals.get().unwrap()).clone();
    for frame in &mut diagram.frames {
        frame.channels.push(frame.channels[0].clone());
    }
    diagram.ibos[0].spin = Some(reshiki::qcdata::Spin::Beta);
    path.orbitals.publish(std::sync::Arc::new(diagram));
    let (plot, _) = report::plot(path, &search.forming_bonds, View::Energy).unwrap();
    assert!(plot.unrestricted());
    let json = report::json(
        &plot,
        path,
        (&search.forming_bonds, &search.breaking_bonds),
        (View::Energy, false, None),
        false,
    );
    let label = json["ibos"]["tracks"][0]["label"].as_str().unwrap();
    assert!(label.contains("(β)") && !label.contains('α'), "{label}");
}

/// A path off the mirror reports why it has no labels; the energy view never asks.
#[test]
fn the_cli_reports_why_a_path_has_no_symmetry_labels() {
    use reshiki::path_orbitals::report::{self, View};
    let (_, result) = path_of(ScanExample::DielsAlder, |p, _| twist(p));
    let search = super::super::super::saved_search(&result).unwrap();
    let path = search.irc.as_ref().unwrap();
    let bonds = (&search.forming_bonds[..], &search.breaking_bonds[..]);
    let status = |view| {
        let (plot, off) = report::plot(path, bonds.0, view).unwrap();
        let value = report::json(&plot, path, bonds, (view, false, off.as_deref()), false);
        (value["symmetry"]["status"].clone(), off)
    };
    let (wh, off) = status(View::Wh);
    assert_eq!(wh, "unavailable");
    assert!(off.is_some());
    assert_eq!(
        status(View::Energy),
        (serde_json::json!("not_requested"), None)
    );
    // --diagram wh falls back to the energy view, as the default does, so
    // --light draws and reports the ground state it shows.
    for requested in [None, Some(View::Wh)] {
        let (plot, off, view) = report::resolve(path, bonds.0, requested).unwrap();
        assert_eq!((view, off.is_some()), (View::Energy, true));
        assert!(!report::shown(view, true).light);
        let value = report::json(&plot, path, bonds, (view, true, off.as_deref()), false);
        assert_eq!(
            (&value["view"], &value["light"]),
            (&"energy".into(), &false.into())
        );
        assert_eq!(value["symmetry"]["reason"], serde_json::json!(off));
    }
    let (_, off, view) = report::resolve(path, bonds.0, Some(View::Symmetry)).unwrap();
    assert_eq!((view, off.is_some()), (View::Symmetry, true));
}

/// The localized orbitals headlessly, as the Path tab lists them: along the Diels–Alder
/// IRC two π bonds become the two new σ bonds and the third moves to the middle.
#[test]
fn the_cli_reports_the_diels_alder_localized_orbitals() {
    use reshiki::path_orbitals::report::{self, View};
    let (_, result) = path_of(ScanExample::DielsAlder, |p, d| {
        let symbols: Vec<_> = p
            .trajectory
            .numbers
            .iter()
            .map(|&z| reshiki::chemistry::ELEMENTS[usize::from(z)].symbol)
            .collect();
        let geometry = |i| p.orbital_frame(i).map(|frame| frame.positions_angstrom);
        d.localize(geometry, &symbols, || false).unwrap();
    });
    let search = super::super::super::saved_search(&result).unwrap();
    let path = search.irc.as_ref().unwrap();
    let forming = &search.forming_bonds;
    let (plot, _) = report::plot(path, forming, View::Energy).unwrap();
    let json = report::json(
        &plot,
        path,
        (forming, &search.breaking_bonds),
        (View::Energy, false, None),
        true,
    );
    let ibos = &json["ibos"];
    assert_eq!(ibos["status"], "complete");
    let tracks = ibos["tracks"].as_array().unwrap();
    let kinds = |t: &serde_json::Value| {
        let changes = t["changes"].as_array().unwrap();
        [&changes[0], changes.last().unwrap()].map(|c| c["kind"].as_str().unwrap().to_owned())
    };
    let top: Vec<_> = tracks.iter().take(3).collect();
    let mut found: Vec<_> = top.iter().map(|t| kinds(t)).collect();
    found.sort();
    assert_eq!(
        found,
        [["pi", "pi"], ["pi", "sigma"], ["pi", "sigma"]].map(|k| k.map(str::to_owned)),
        "{:#}",
        serde_json::Value::from(top.into_iter().cloned().collect::<Vec<_>>())
    );
    let samples = plot.samples();
    for t in tracks.iter().take(3) {
        // Each moves about one electron pair: the change table ends near its maximum.
        let change = t["population_change"].as_array().unwrap();
        assert_eq!(change.len(), samples);
        assert_eq!(change[0], 0.);
        assert!(
            change.last().unwrap().as_f64().unwrap() > 0.5,
            "{}",
            t["label"]
        );
        assert_eq!(t["populations"].as_array().unwrap().len(), samples);
        assert!(t["arrow"].is_object(), "{}", t["label"]);
        let rows = t["coefficients"].as_array().unwrap();
        assert_eq!(rows.len(), samples);
        assert!(
            rows.iter()
                .all(|row| row.as_array().is_some_and(|r| !r.is_empty()))
        );
    }
    assert!(ibos["listed"].as_u64().unwrap() >= 3);
    // Every frame splits each doubly occupied track over the localized ones;
    // the HOMO at the start (butadiene's π₂) is all π bonds.
    let frames = json["frames"].as_array().unwrap();
    for frame in frames {
        let weights = &frame["ibo_weights"];
        assert_eq!(weights["status"], "complete");
        let occupied = frame["channels"][0]["occupations"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|q| q.as_f64().unwrap() > 1.)
            .count();
        let rows = weights["rows"].as_array().unwrap();
        assert_eq!(rows.len(), occupied);
        for row in rows {
            let sum = row["sum"].as_f64().unwrap();
            assert!(sum > 0.5 && sum < 1. + 1e-4, "{row}");
        }
    }
    let homo = frames[0]["homo"].as_u64().unwrap();
    let rows = frames[0]["ibo_weights"]["rows"].as_array().unwrap();
    let row = rows
        .iter()
        .find(|r| json["tracks"][r["track"].as_u64().unwrap() as usize]["levels"][0] == homo)
        .unwrap();
    let pi: f64 = (row["weights"].as_object().unwrap().iter())
        .filter(|(rank, _)| {
            let rank: usize = rank.parse().unwrap();
            tracks[rank - 1]["changes"][0]["kind"] == "pi"
        })
        .map(|(_, w)| w.as_f64().unwrap())
        .sum();
    assert!(pi > 0.95, "{row}");
    // `sum` covers the weights below 0.001 that `weights` leaves out, which
    // here add up to more than its rounding in at least one row.
    let d = path.orbitals.get().unwrap();
    let xyz = path
        .orbital_frame(d.frames[0].path_index)
        .unwrap()
        .positions_angstrom;
    let full = d.ibo_makeup(0, &xyz).unwrap().unwrap();
    let mut hidden = 0.;
    for (makeup, row) in full.iter().zip(rows) {
        let sum: f64 = makeup.weights.iter().sum();
        assert!((row["sum"].as_f64().unwrap() - sum).abs() < 1e-6, "{row}");
        hidden = f64::max(hidden, makeup.weights.iter().filter(|&&w| w < 1e-3).sum());
    }
    assert!(hidden > 1e-5, "{hidden}");
    // Light saves keep no coefficients to weigh, localized or not; a path
    // that keeps them but was never localized has not run.
    let mut canonical = (*d).clone();
    canonical.ibos.clear();
    canonical.ibo_warning = None;
    for (diagram, status) in [
        (canonical.clone(), "not_run"),
        (canonical.light(), "unavailable"),
        (d.light(), "unavailable"),
    ] {
        path.orbitals.publish(std::sync::Arc::new(diagram));
        let (plot, _) = report::plot(path, forming, View::Energy).unwrap();
        let json = report::json(
            &plot,
            path,
            (forming, &search.breaking_bonds),
            (View::Energy, false, None),
            false,
        );
        assert_eq!(
            json["frames"][0]["ibo_weights"],
            serde_json::json!({"status": status})
        );
    }
}

#[test]
fn placed_product_bars_take_their_own_labels_color() {
    // Two deep filled levels mix in the last frame: their product bars lose the
    // mirror label, as the panel draws them.
    let (mut app, result) = path_of(ScanExample::Cycloaddition, |_, d| {
        let last = d.frames.len() - 1;
        let s = &mut d.frames[last].channels[0];
        let n = s.energies_hartree.len();
        let homo = s.occupations.iter().filter(|&&q| q > 1.).count() - 1;
        let (head, tail) = s.coefficients.split_at_mut((homo - 1) * n);
        for (a, b) in head[(homo - 2) * n..].iter_mut().zip(&tail[..n]) {
            *a = (*a + *b) * std::f32::consts::FRAC_1_SQRT_2;
        }
    });
    correlation(&mut app);
    let plot = chart(&app, &result).plot;
    let c = plot.correlation(false).unwrap();
    let changed: Vec<_> = c
        .levels
        .iter()
        .filter(|l| l.label != l.product_label)
        .collect();
    assert!(!changed.is_empty(), "{:?}", c.levels);
    let before = app.tab.doc.graphics.len();
    send(&mut app, TsAction::OrbitalDiagram(DiagramAction::Place));
    // The bars are the thickest pens: their horizontal segments, by column.
    let placed = &app.tab.doc.graphics[before..];
    let bar = placed.iter().map(|g| g.style.width_pt).fold(0., f32::max);
    let mut starts = vec![];
    for g in placed.iter().filter(|g| g.style.width_pt == bar) {
        for pair in g.path.windows(2) {
            if let [PathCommand::Move(a), PathCommand::Line(b)] = pair
                && a.y == b.y
            {
                starts.push((a.x, g.style.stroke));
            }
        }
    }
    let middle = starts.iter().map(|s| s.0).sum::<f32>() / starts.len() as f32;
    let mut columns = [vec![], vec![]];
    for (x, color) in starts {
        columns[usize::from(x > middle)].push(color);
    }
    let [left, right] = columns;
    assert!(
        right.iter().any(|c| !left.contains(c)),
        "a product bar keeps the reactant color: {left:?} {right:?}"
    );
}

#[test]
fn the_wh_figure_keys_no_highlights() {
    // An orbital selected and pinned in Energy is not drawn in WH: its figure keys
    // neither.
    let (mut app, result) = path_of(ScanExample::Cycloaddition, |_, _| {});
    let tracks = frontier(&chart(&app, &result).plot);
    for action in [
        DiagramAction::Select(Some(tracks[0])),
        DiagramAction::Pin,
        DiagramAction::Select(Some(tracks[1])),
    ] {
        send(&mut app, TsAction::OrbitalDiagram(action));
    }
    correlation(&mut app);
    let plot = chart(&app, &result).plot;
    let names = [tracks[0], tracks[1]].map(|t| plot.track_name(t));
    let before = app.tab.doc.annotations.len();
    send(&mut app, TsAction::OrbitalDiagram(DiagramAction::Place));
    let texts: Vec<_> = app.tab.doc.annotations[before..]
        .iter()
        .map(|a| a.text.as_str())
        .collect();
    assert!(
        names
            .iter()
            .all(|n| !texts.iter().any(|t| t.starts_with(&format!("{n} · ")))),
        "{names:?} in {texts:?}"
    );
}
