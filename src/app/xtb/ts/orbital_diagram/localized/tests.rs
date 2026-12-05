//! The Localized view on the real GFN2-xTB Claisen path: list, selection, 3D key,
//! warnings, cancel, and candidate curly arrows on the drawn reactant.
use super::super::tests::{act, app_with_diagram, drive, path_surface};
use super::*;
use crate::app::xtb::Action as XtbAction;
use crate::app::xtb::ts::{Action as TsAction, irc};
use reshiki::arrow_anchors::Target;
use reshiki::qcdata::walsh::OrbitalFrame;
use reshiki::qcdata::{BasisSet, IrcPath};
use std::sync::LazyLock;

/// The 30 replayed worker spectra of the Claisen IRC, localized as the job does.
static CLAISEN: LazyLock<WalshDiagram> = LazyLock::new(|| {
    #[derive(serde::Deserialize)]
    struct Capture {
        frames: Vec<OrbitalFrame>,
        basis: BasisSet,
        symbols: Vec<String>,
        xyz: Vec<Vec<[f64; 3]>>,
    }
    let raw = include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/crates/qcdata/tests/fixtures/ibo-claisen-spectra.json.zlib"
    ));
    let json = miniz_oxide::inflate::decompress_to_vec_zlib(raw).unwrap();
    let mut capture: Capture = serde_json::from_slice(&json).unwrap();
    let indices: Vec<_> = capture.frames.iter().map(|f| f.path_index).collect();
    for f in &mut capture.frames {
        f.basis = Some(capture.basis.clone());
    }
    let mut d = WalshDiagram::new(capture.frames);
    let symbols: Vec<_> = capture.symbols.iter().map(String::as_str).collect();
    d.localize(
        |i| Some(capture.xyz[indices.binary_search(&i).ok()?].clone()),
        &symbols,
        || false,
    )
    .unwrap();
    d
});

/// The drawn Claisen reaction whose stored result carries the real IRC and its
/// localized orbitals. Attachment atoms 1–6 are the drawn C1, C2, O3, C4, C5, C6.
fn claisen_app() -> (App, Arc<CalcResult>) {
    let (mut app, _) = app_with_diagram();
    let stored = &mut app.tab.doc.science.results[0];
    let search = Arc::make_mut(&mut stored.result)
        .run
        .as_mut()
        .unwrap()
        .transition_state
        .as_mut()
        .unwrap();
    let path: IrcPath = super::super::evidence::claisen();
    path.orbitals.publish(Arc::new(CLAISEN.clone()));
    search.irc = Some(path);
    let result = stored.result.clone();
    app.drawing_revised(false);
    let _ = app.update(Message::Xtb(XtbAction::Ts(TsAction::IrcSeek(0))));
    assert!(Arc::ptr_eq(&app.xtb_orbital_path().unwrap().0, &result));
    (app, result)
}

/// Complete the canonical stages after localization, as `walsh::calculate`
/// does. The localized fixture alone intentionally has no canonical tracks.
fn mixed_claisen_app() -> (App, Arc<CalcResult>) {
    let (app, result) = claisen_app();
    let path = irc::saved(&result).unwrap();
    let mut diagram = (*path.orbitals.get().unwrap()).clone();
    let geometry = |i| path.orbital_frame(i).map(|frame| frame.positions_angstrom);
    diagram.follow(geometry, || false).unwrap();
    let symbols: Vec<_> = path
        .trajectory
        .numbers
        .iter()
        .map(|&z| reshiki::chemistry::ELEMENTS[usize::from(z)].symbol)
        .collect();
    diagram
        .characterize(path.ts_index, geometry, &symbols, &[[0, 5], [2, 3]], || {
            false
        })
        .unwrap();
    assert!(!diagram.tracks.is_empty());
    assert!(!diagram.ibos.is_empty());
    path.orbitals.publish(Arc::new(diagram));
    (app, result)
}

fn view(app: &App, result: &CalcResult) -> View {
    app.tab.xtb.orbital_diagram.of(irc::saved(result).unwrap())
}

/// Drawing atom of each one-based Claisen atom number, checked by element.
fn drawn(app: &App) -> [u64; 6] {
    let stored = &app.tab.doc.science.results[0];
    let link = app.tab.doc.science.attachment(stored.attachment).unwrap();
    std::array::from_fn(|i| {
        let id = link.atoms[i].unwrap();
        let element = &app.tab.doc.atom(id).unwrap().element;
        assert_eq!(element, if i == 2 { "O" } else { "C" }, "atom {}", i + 1);
        id
    })
}

#[test]
fn the_claisen_list_names_the_three_changing_bonds_first_and_collapses_the_rest() {
    let d = &*CLAISEN;
    let (app, result) = claisen_app();
    let names = app.xtb_ibo_names(&result);
    assert_eq!(listed(d), 5);
    let labels: Vec<_> = d.ibos.iter().take(5).map(|t| label(t, &names)).collect();
    assert_eq!(
        labels,
        [
            "π C5=C6 → π C4=C5 · 0.99 e",
            "π C1=C2 → σ C1–C6 · 0.95 e",
            "σ O3–C4 → π C2=O3 · 0.81 e",
            "n O3 · 0.18 e",
            "σ C2–O3 · 0.11 e",
        ]
    );
    assert_eq!(d.ibos.len() - listed(d), 12);
    assert_eq!(
        changes_text(&d.ibos[1], &names).as_deref(),
        Some("Becomes delocalized C1–C2–C6 at frame 57, then σ C1–C6 at frame 65.")
    );
    // The sparkline starts at zero and ends at the endpoint redistribution.
    let spark = Spark {
        diagram: Arc::new(d.clone()),
        rank: 1,
        span: (0., 1.),
        scale: 1.,
        cursor: None,
        selected: false,
    };
    let values = spark.values();
    assert_eq!(values.len(), 30);
    assert_eq!(values[0].1, 0.);
    assert!((values[29].1 - d.ibos[1].transferred_charge).abs() < 1e-4);
}

#[test]
fn canonical_and_localized_animation_checkboxes_share_selection_and_exact_names() {
    use crate::app::gif_export::Motion;
    use reshiki::graphics::PathOrbital;

    let (mut app, result) = mixed_claisen_app();
    let path = irc::saved(&result).unwrap();
    let plot = Plot::new(path).unwrap();
    let canonical = plot
        .track_at(plot.ts, plot.homo(plot.ts).unwrap())
        .expect("The followed Claisen diagram has a canonical HOMO track");
    let before = app.tab.doc.clone();
    for orbital in [
        PathOrbital::Localized(2),
        PathOrbital::Canonical(canonical),
        PathOrbital::Localized(0),
    ] {
        let _ = app.update(super::super::select_for_export(orbital, true));
    }
    act(&mut app, Action::Localized(true));
    act(&mut app, Action::MoreLocalized(true));
    act(&mut app, Action::Localized(false));
    let selected = app.xtb_orbital_export_selection(&result, path, &plot);
    assert_eq!(
        selected,
        [
            (
                PathOrbital::Canonical(canonical),
                plot.track_name(canonical)
            ),
            (
                PathOrbital::Localized(0),
                "π C5=C6 → π C4=C5 · 0.99 e".into()
            ),
            (
                PathOrbital::Localized(2),
                "σ O3–C4 → π C2=O3 · 0.81 e".into()
            ),
        ]
    );
    let source = app.orbital_export_source().unwrap();
    let Motion::Orbitals(panels) = source.motion else {
        panic!("Expected canonical and localized orbital panels")
    };
    assert_eq!(panels.len(), selected.len());
    for (panel, (orbital, label)) in panels.iter().zip(selected) {
        assert_eq!(panel.label, label);
        assert_eq!(panel.path.animation.orbital, Some(orbital));
        assert!(panel.path.has_orbital());
        assert_eq!(panel.path.animation.frames(), path.steps());
        assert!((0..plot.samples()).all(|sample| {
            surfaces::row(&plot.diagram, orbital, sample)
                .is_some_and(|(coefficients, _)| coefficients.iter().any(|&value| value != 0.))
        }));
    }
    assert_eq!(app.tab.doc, before);
}

#[test]
fn switching_to_localized_selects_a_track_on_the_3d_path_and_back_restores_canonical() {
    let (mut app, result) = claisen_app();
    assert!(!view(&app, &result).localized);
    act(&mut app, Action::Localized(true));
    assert!(view(&app, &result).localized);
    assert!(
        app.xtb_orbital_diagram(&result, Some(0), 200., true, false)
            .is_some()
    );
    act(&mut app, Action::SelectLocalized(Some(1)));
    let v = view(&app, &result);
    assert_eq!(v.shown(), Some(surfaces::Orbital::Localized(1)));
    // The 3D path shows this localized orbital's phase-aligned row at the
    // sample nearest the scrubber, which is back at the saddle.
    let path = irc::saved(&result).unwrap();
    assert_eq!(app.xtb_irc_frame(), Some(path.ts_index));
    let d = path.orbitals.get().unwrap();
    let iso = app.tab.xtb.orbitals.appearance().0;
    let k = d
        .frames
        .iter()
        .position(|f| f.path_index == path.ts_index)
        .expect("a saddle sample");
    let frame = path.orbital_frame(d.frames[k].path_index).unwrap();
    let key = surfaces::key(&d, surfaces::Orbital::Localized(1), k, iso, &frame).unwrap();
    assert_eq!(path_surface(&mut app), Some(key.clone()));
    assert_ne!(
        Some(key),
        surfaces::key(&d, surfaces::Orbital::Localized(0), k, iso, &frame)
    );
    // Out-of-range ranks are ignored; a second click clears the selection.
    act(&mut app, Action::SelectLocalized(Some(99)));
    assert_eq!(view(&app, &result).ibo, None);
    act(&mut app, Action::SelectLocalized(Some(1)));
    act(&mut app, Action::MoreLocalized(true));
    assert!(view(&app, &result).more);
    // Canonical keeps its own selection: none here, so the surface goes.
    act(&mut app, Action::Localized(false));
    assert_eq!(view(&app, &result).shown(), None);
    assert_eq!(path_surface(&mut app), None);
    act(&mut app, Action::Localized(true));
    assert_eq!(
        view(&app, &result).shown(),
        Some(surfaces::Orbital::Localized(1))
    );
    // Another path keeps the Localized choice but none of this path's selection.
    let mut other = app.tab.xtb.orbital_diagram.clone();
    other.cache = reshiki::qcdata::walsh::OrbitalCache::default();
    let fresh = other.of(irc::saved(&result).unwrap());
    assert!(fresh.localized && fresh.ibo.is_none() && !fresh.more);
}

#[test]
fn warnings_use_scrubber_frame_numbers_and_unavailable_paths_show_the_reason() {
    assert_eq!(
        plain("IBOs unavailable: fractional occupations at frame 47"),
        "Localized orbitals unavailable: fractional occupations at frame 48"
    );
    assert_eq!(
        plain(
            "IBO-style localization depends on path direction at frame 120 (beta spin): fresh endpoint score 3.100000, continued score 3.000000"
        ),
        "Localization depends on path direction at frame 121 (beta spin): fresh endpoint score 3.100000, continued score 3.000000"
    );
    let (app, result) = claisen_app();
    let path = irc::saved(&result).unwrap();
    let mut d = CLAISEN.clone();
    d.ibos.clear();
    d.ibo_warning = Some("IBOs unavailable: fractional occupations at frame 47".into());
    assert_eq!(d.ibo_status(), IboStatus::Unavailable);
    path.orbitals.publish(Arc::new(d));
    let mut app = app;
    act(&mut app, Action::Localized(true));
    assert!(
        app.xtb_orbital_diagram(&result, Some(0), 200., true, false)
            .is_some()
    );
}

#[test]
fn an_older_cache_without_localized_orbitals_can_compute_them_and_cancel() {
    use crate::app::xtb::ts::walsh::Action as Walsh;
    let walsh = |app: &mut App, action| {
        let _ = app.update(Message::Xtb(XtbAction::Ts(TsAction::Walsh(action))));
    };
    let (mut app, result) = claisen_app();
    let cache = irc::saved(&result).unwrap().orbitals.clone();
    let mut d = CLAISEN.clone();
    d.ibos.clear();
    assert_eq!(d.ibo_status(), IboStatus::NotRun);
    cache.publish(Arc::new(d));
    assert!(!app.tab.xtb.walsh.busy(&cache));
    walsh(&mut app, Walsh::Compute(result.clone()));
    assert!(app.tab.xtb.walsh.busy(&cache), "a NotRun cache reruns");
    walsh(&mut app, Walsh::Cancel(cache.clone()));
    // The cancel reaches the worker; its late message publishes nothing.
    assert_eq!(cache.get().unwrap().ibo_status(), IboStatus::NotRun);
    // A complete cache with coefficients starts no job.
    let (mut fresh, result) = claisen_app();
    walsh(&mut fresh, Walsh::Compute(result));
    let cache = irc::saved(&fresh.xtb_orbital_path().unwrap().0)
        .unwrap()
        .orbitals
        .clone();
    assert!(!fresh.tab.xtb.walsh.busy(&cache));
}

/// The Place curly arrows message for the shown Claisen result.
fn place(app: &App) -> Action {
    let stored = &app.tab.doc.science.results[0];
    Action::PlaceArrows(super::super::Shown(Arc::downgrade(&stored.result)))
}

fn arrows(app: &App) -> Vec<(Vec<u64>, Vec<u64>)> {
    app.tab
        .doc
        .arrows
        .iter()
        .filter_map(|a| {
            let ends = |t: &Target| t.atoms().collect::<Vec<_>>();
            Some((
                ends(&a.start_anchor.as_ref()?.target),
                ends(&a.end_anchor.as_ref()?.target),
            ))
        })
        .collect()
}

#[test]
fn place_curly_arrows_draws_the_three_claisen_arrows_on_the_reactant_in_one_undo_step() {
    let (mut app, result) = claisen_app();
    let [c1, c2, o3, c4, c5, c6] = drawn(&app);
    let before = app.tab.doc.arrows.len();
    act(&mut app, Action::Localized(true));
    let place = place(&app);
    act(&mut app, place);
    assert!(!app.error, "{}", app.status);
    assert_eq!(
        app.status,
        format!(
            "Placed 3 candidate arrows from the orbital tracks · {} undoes",
            undo_key()
        )
    );
    let sorted = |[a, b]: [u64; 2]| vec![a.min(b), a.max(b)];
    assert_eq!(
        arrows(&app),
        [
            (sorted([c5, c6]), sorted([c4, c5])),
            (sorted([c1, c2]), sorted([c1, c6])),
            (sorted([o3, c4]), sorted([c2, o3])),
        ]
    );
    // The forming bond is not drawn: the head goes between C1 and C6, on an
    // atom-pair anchor that follows both atoms.
    let forming = &app.tab.doc.arrows[before + 1];
    let end = forming.end_anchor.as_ref().unwrap();
    assert_eq!(serde_json::to_value(&end.target).unwrap()["kind"], "pair");
    let midpoint = {
        let (a, b) = (
            app.tab.doc.atom(c1).unwrap().position,
            app.tab.doc.atom(c6).unwrap().position,
        );
        reshiki::document::Point::new((a.x + b.x) / 2., (a.y + b.y) / 2.)
    };
    assert_eq!(end.target.center(&app.tab.doc), Some(midpoint));
    // The saved form reads back as the same link (the model tests a full native save).
    let saved: reshiki::arrow_anchors::Anchor =
        serde_json::from_value(serde_json::to_value(end).unwrap()).unwrap();
    assert_eq!(&saved, end);
    let placed: Vec<_> = app.tab.doc.arrows[before..].iter().map(|a| a.id).collect();
    assert_eq!(app.tab.selected, placed);
    assert!(
        app.tab.doc.arrows[before..]
            .iter()
            .all(|a| a.kind == Preset::Curved.kind())
    );
    // All three arrows are one edit.
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc.arrows.len(), before);
    let _ = result;
}

#[tokio::test]
async fn placing_arrows_returns_focus_to_the_drawing() {
    use iced::advanced::widget::operation::Focusable;
    use iced::futures::StreamExt;
    struct Focus(bool);
    impl Focusable for Focus {
        fn is_focused(&self) -> bool {
            self.0
        }
        fn focus(&mut self) {
            self.0 = true;
        }
        fn unfocus(&mut self) {
            self.0 = false;
        }
    }
    let (mut app, _) = claisen_app();
    let place = place(&app);
    let task = app.xtb_orbital_diagram_action(place);
    let mut stream = iced_runtime::task::into_stream(task).expect("focus task");
    let Some(iced_runtime::Action::Widget(mut operation)) = stream.next().await else {
        panic!("placing must return focus to the drawing");
    };
    let mut list = Focus(true);
    operation.focusable(None, Rectangle::default(), &mut list);
    assert!(!list.is_focused());
    assert_eq!(arrows(&app).len(), 3);
}

#[test]
fn arrows_through_undrawn_atoms_are_skipped_and_named() {
    let (mut app, result) = claisen_app();
    let [_, c2, o3, c4, _, _] = drawn(&app);
    let attachment = app.tab.doc.science.results[0].attachment;
    let plot = Plot::new(irc::saved(&result).unwrap()).unwrap();
    // C6 hidden from the link: both arrows that touch it are skipped.
    let link = app
        .tab
        .doc
        .science
        .attachments
        .iter_mut()
        .find(|l| l.id == attachment)
        .unwrap();
    link.atoms[5] = None;
    app.xtb_place_curly_arrows(&result, attachment, &plot);
    assert!(!app.error);
    assert_eq!(
        app.status,
        format!(
            "Placed 1 candidate arrow from the orbital tracks · 2 skipped · {} undoes\n\
         π C5=C#6 → π C4=C5: C#6 is not drawn\n\
         π C1=C2 → σ C1–C#6: C#6 is not drawn",
            undo_key()
        )
    );
    let sorted = |a: u64, b: u64| vec![a.min(b), a.max(b)];
    assert_eq!(arrows(&app), [(sorted(o3, c4), sorted(c2, o3))]);
    // A link of a different length cannot be read at all and changes nothing.
    let doc = app.tab.doc.clone();
    let link = app
        .tab
        .doc
        .science
        .attachments
        .iter_mut()
        .find(|l| l.id == attachment)
        .unwrap();
    link.atoms.pop();
    let doc_arrows = doc.arrows.len();
    app.xtb_place_curly_arrows(&result, attachment, &plot);
    assert!(app.error);
    assert_eq!(
        app.status,
        "No arrows placed: the path atoms no longer match the drawing"
    );
    assert_eq!(app.tab.doc.arrows.len(), doc_arrows);
}

#[test]
fn scrubbing_the_localized_list_rebuilds_no_sparkline() {
    let (mut app, result) = claisen_app();
    act(&mut app, Action::Localized(true));
    act(&mut app, Action::MoreLocalized(true));
    let frames = irc::saved(&result).unwrap().steps();
    let mut samples = vec![];
    for round in 0..3 {
        for frame in 0..frames {
            let started = std::time::Instant::now();
            std::hint::black_box(app.xtb_orbital_diagram(&result, Some(frame), 200., true, false));
            if round > 0 {
                samples.push(started.elapsed().as_secs_f64() * 1e3);
            }
        }
    }
    samples.sort_by(f64::total_cmp);
    println!(
        "LOCALIZED_VIEW,17 rows,frames={},median_ms {:.4},p95_ms {:.4}",
        samples.len(),
        samples[samples.len() / 2],
        samples[samples.len() * 95 / 100]
    );
}

/// The panel at the 320 pt inspector width (288 pt of content), the Claisen
/// thumbnails, the sparkline draw cost, and the drawing with placed arrows.
#[tokio::test]
#[ignore = "Opt-in renderer check: needs a graphics adapter; set RESHIKI_ORBITAL_EVIDENCE_DIR for PNGs"]
async fn manual_claisen_localized_panel_and_arrows() {
    use iced::advanced::widget::{Id, Operation, Tree};
    use iced::advanced::{Layout, Renderer as _, layout, renderer::Headless};
    use iced::widget::canvas::Program;
    use reshiki::models3d::surface::draw;
    let (mut app, result) = claisen_app();
    act(&mut app, Action::Localized(true));
    // Prebuild the three thumbnail meshes of rank 2, as the background builder does.
    let path = irc::saved(&result).unwrap();
    let d = path.orbitals.get().unwrap();
    let plot = Plot::new(path).unwrap();
    let iso = app.tab.xtb.orbitals.appearance().0;
    let started = std::time::Instant::now();
    for k in [0, plot.ts, plot.samples() - 1] {
        let frame = path.orbital_frame(d.frames[k].path_index).unwrap();
        let key = surfaces::key(&d, surfaces::Orbital::Localized(1), k, iso, &frame).unwrap();
        let (row, basis) = surfaces::row(&d, surfaces::Orbital::Localized(1), k).unwrap();
        let row: Vec<f64> = row.iter().map(|&c| f64::from(c)).collect();
        let points: Vec<_> = frame
            .positions_angstrom
            .iter()
            .map(|p| p.map(|x| x as f32))
            .collect();
        let meshes = crate::app::xtb::orbitals::compute::meshes(basis, &row, &points, iso).unwrap();
        draw::register_path(key, meshes.0);
    }
    eprintln!("three localized meshes: {:?}", started.elapsed());
    let task = app.update(send(Action::SelectLocalized(Some(1))));
    let ready = |app: &App| {
        app.tab
            .xtb
            .path_surfaces
            .thumbnails(&d, surfaces::Orbital::Localized(1), iso)
            .is_some()
    };
    drive(&mut app, task, ready).await;
    assert!(ready(&app));

    let width = 288.;
    let mut view: Element<'_, Message> = iced::widget::container(
        app.xtb_orbital_diagram(&result, Some(path.ts_index), 200., true, false)
            .unwrap(),
    )
    .width(width)
    .into();
    let mut renderer = <Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .unwrap();
    let mut tree = Tree::new(view.as_widget());
    let limits = layout::Limits::new(iced::Size::ZERO, iced::Size::new(width, 2000.));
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
    let find = |name: &str| {
        texts
            .0
            .iter()
            .find(|(t, _)| t == name)
            .map(|(_, b)| *b)
            .unwrap_or_else(|| panic!("{name}: {:?}", texts.0))
    };
    let title = find("Orbitals");
    assert!(title.height < 20., "the title stays on one line: {title:?}");
    assert!(!title.intersects(&find("Canonical")));
    assert!((find("Localized").y - title.y).abs() < 6., "one header row");
    assert!(find("Place curly arrows").height < 20.);
    for name in [NOTE, CAPTION, "π C1=C2 → σ C1–C6 · 0.95 e", "Show 12 more"] {
        find(name);
    }
    for (text, bounds) in &texts.0 {
        assert!(bounds.x + bounds.width <= width + 0.5, "{text}: {bounds:?}");
    }

    // Sparkline draw: the first frame fills the cache; scrubbing only moves the cursor.
    let spark = |cursor| Spark {
        diagram: d.clone(),
        rank: 1,
        span: plot.span,
        scale: 1.,
        cursor: Some(cursor),
        selected: true,
    };
    let state = SparkState::default();
    let bounds = Rectangle::with_size(iced::Size::new(width, SPARK_HEIGHT));
    let mut timing = vec![];
    for cached in [false, true] {
        let mut samples = vec![];
        for (i, &c) in path.arc_lengths_sqrt_amu_bohr.iter().enumerate() {
            if !cached {
                state.key.set(None);
            }
            let started = std::time::Instant::now();
            std::hint::black_box(spark(c).draw(
                &state,
                &renderer,
                &Theme::Light,
                bounds,
                mouse::Cursor::Unavailable,
            ));
            if i >= 4 {
                samples.push(started.elapsed().as_secs_f64() * 1e3);
            }
        }
        samples.sort_by(f64::total_cmp);
        timing.push(format!(
            "SPARK,cached={cached},frames={},median_ms {:.4},p95_ms {:.4}",
            samples.len(),
            samples[samples.len() / 2],
            samples[samples.len() * 95 / 100]
        ));
    }
    let timing = timing.join("\n");
    eprintln!("{timing}");

    let Some(dir) = std::env::var_os("RESHIKI_ORBITAL_EVIDENCE_DIR") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("claisen-localized-timing.txt"), &timing).unwrap();
    // Settle button states as a live frame does.
    let viewport = Rectangle::with_size(node.size());
    view.as_widget_mut().update(
        &mut tree,
        &iced::Event::Window(iced::window::Event::RedrawRequested(
            std::time::Instant::now(),
        )),
        Layout::new(&node),
        mouse::Cursor::Unavailable,
        &renderer,
        &mut iced::advanced::clipboard::Null,
        &mut iced::advanced::Shell::new(&mut vec![]),
        &viewport,
    );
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
    let physical = iced::Size::new((size.width * 2.) as u32, (size.height * 2.) as u32);
    let pixels = Headless::screenshot(&mut renderer, physical, 2., iced::Color::WHITE);
    image::RgbaImage::from_raw(physical.width, physical.height, pixels)
        .unwrap()
        .save(dir.join("claisen-localized.png"))
        .unwrap();
    drop(view);

    // The reactant as chemists draw it for a [3,3] shift: a hexagon open at C1···C6.
    let atoms = drawn(&app);
    let length = app.tab.doc.drawing_style.bond_length_world;
    let center = app.tab.doc.atom(atoms[0]).unwrap().position;
    for (k, &id) in atoms.iter().enumerate() {
        let angle = (30. + 60. * k as f32).to_radians();
        app.tab.doc.atom_mut(id).unwrap().position = reshiki::document::Point::new(
            center.x + length * angle.cos(),
            center.y - length * angle.sin(),
        );
    }
    let place = place(&app);
    act(&mut app, place);
    assert_eq!(arrows(&app).len(), 3, "{}", app.status);
    let source = &app.tab.doc;
    let doc = reshiki::document::Document {
        drawing_style: source.drawing_style.clone(),
        atoms: source
            .atoms
            .iter()
            .filter(|a| atoms.contains(&a.id))
            .cloned()
            .collect(),
        bonds: source
            .bonds
            .iter()
            .filter(|b| atoms.contains(&b.a) && atoms.contains(&b.b))
            .cloned()
            .collect(),
        arrows: source
            .arrows
            .iter()
            .filter(|a| a.start_anchor.is_some())
            .cloned()
            .collect(),
        ..Default::default()
    };
    let png = reshiki::export::publication(
        &app.engine,
        doc,
        "png",
        false,
        false,
        reshiki::export::Background::Canvas,
        300,
        reshiki::export::FILE_PIXELS,
    )
    .await
    .unwrap();
    std::fs::write(dir.join("claisen-arrows.png"), png.bytes).unwrap();
}

/// Links the result to the drawn product, as a search started on the product
/// does. Its atoms keep the reactant's numbering through the drawn atom map.
fn product_start(app: &mut App) -> [u64; 6] {
    let attachment = app.tab.doc.science.results[0].attachment;
    let doc = &app.tab.doc;
    let products = &doc.reactions[0].products[0].atoms;
    let ids: [u64; 6] = std::array::from_fn(|i| {
        products
            .iter()
            .copied()
            .find(|&id| doc.atom(id).unwrap().map_num == i as u32 + 1)
            .unwrap()
    });
    let link = app
        .tab
        .doc
        .science
        .attachments
        .iter_mut()
        .find(|l| l.id == attachment)
        .unwrap();
    for (slot, id) in link.atoms.iter_mut().zip(ids) {
        *slot = Some(id);
    }
    ids
}

#[test]
fn a_product_start_search_places_the_arrows_on_the_mapped_reactant() {
    let (mut app, result) = claisen_app();
    let [c1, c2, o3, c4, c5, c6] = drawn(&app);
    let product = product_start(&mut app);
    let attachment = app.tab.doc.science.results[0].attachment;
    let plot = Plot::new(irc::saved(&result).unwrap()).unwrap();
    app.xtb_place_curly_arrows(&result, attachment, &plot);
    assert!(!app.error, "{}", app.status);
    let sorted = |[a, b]: [u64; 2]| vec![a.min(b), a.max(b)];
    let placed = arrows(&app);
    assert_eq!(
        placed,
        [
            (sorted([c5, c6]), sorted([c4, c5])),
            (sorted([c1, c2]), sorted([c1, c6])),
            (sorted([o3, c4]), sorted([c2, o3])),
        ]
    );
    assert!(
        placed
            .iter()
            .flat_map(|(a, b)| a.iter().chain(b))
            .all(|id| !product.contains(id))
    );
    // Without an atom map the reactant cannot be found: nothing is placed.
    let _ = app.update(Message::Undo);
    for atom in &mut app.tab.doc.atoms {
        atom.map_num = 0;
    }
    app.xtb_place_curly_arrows(&result, attachment, &plot);
    assert!(app.error);
    assert_eq!(
        app.status,
        "Arrows go on the reactant · draw it or map the reaction"
    );
    assert!(arrows(&app).is_empty());
}

#[test]
fn an_attachment_outside_the_reaction_is_not_mapped_by_number() {
    let (mut app, _) = claisen_app();
    let product = product_start(&mut app);
    let linked: Vec<_> = product.iter().map(|&id| Some(id)).collect();
    // The mapped atoms are no longer this reaction's product (moved to an
    // agent, say): matching map numbers alone must not pick the reactant.
    let mut reaction = app.tab.doc.reactions[0].clone();
    reaction.products.clear();
    assert_eq!(
        super::reactant_atoms(&app.tab.doc, &reaction, &linked),
        None
    );
}

#[test]
fn a_map_number_repeated_on_the_reactant_maps_nothing_from_the_product() {
    let (mut app, _) = claisen_app();
    let product = product_start(&mut app);
    let linked: Vec<_> = product.iter().map(|&id| Some(id)).collect();
    let reaction = app.tab.doc.reactions[0].clone();
    assert!(super::reactant_atoms(&app.tab.doc, &reaction, &linked).is_some());
    // Two reactant atoms carry map 1: the product's atom 1 names neither.
    let doc = &app.tab.doc;
    let c2 = reaction.reactants[0]
        .atoms
        .iter()
        .copied()
        .find(|&id| doc.atom(id).unwrap().map_num == 2)
        .unwrap();
    app.tab.doc.atom_mut(c2).unwrap().map_num = 1;
    assert_eq!(
        super::reactant_atoms(&app.tab.doc, &reaction, &linked),
        None
    );
}

#[test]
fn place_arrows_checks_the_shown_result_and_its_freshness() {
    let (mut app, _) = claisen_app();
    act(&mut app, Action::Localized(true));
    // Another result, such as a rerun of the same reaction, is refused.
    let other = Arc::new((*app.tab.doc.science.results[0].result).clone());
    act(
        &mut app,
        Action::PlaceArrows(super::super::Shown(Arc::downgrade(&other))),
    );
    assert!(app.error);
    assert_eq!(
        app.status,
        "No arrows placed: this path no longer matches the drawing"
    );
    assert!(arrows(&app).is_empty());
    let before = app.tab.doc.clone();
    let reactant = app.tab.doc.reactions[0].reactants[0].atoms[0];
    app.tab.doc.atom_mut(reactant).unwrap().charge += 1;
    app.changed(before);
    let place = place(&app);
    act(&mut app, place);
    assert!(app.error);
    assert!(arrows(&app).is_empty());
}

#[test]
fn open_shell_tracks_place_fishhook_arrows() {
    let (mut app, result) = claisen_app();
    let mut d = CLAISEN.clone();
    for track in &mut d.ibos {
        track.spin = Some(Spin::Alpha);
    }
    irc::saved(&result).unwrap().orbitals.publish(Arc::new(d));
    let place = place(&app);
    act(&mut app, place);
    assert!(!app.error, "{}", app.status);
    let placed: Vec<_> = app
        .tab
        .doc
        .arrows
        .iter()
        .filter(|a| a.start_anchor.is_some())
        .collect();
    assert_eq!(placed.len(), 3);
    assert!(placed.iter().all(|a| a.kind == Preset::Fishhook.kind()));
}

#[test]
fn arrow_candidates_are_counted_once_per_diagram() {
    let (mut app, result) = claisen_app();
    act(&mut app, Action::Localized(true));
    let path = irc::saved(&result).unwrap();
    let key = |d: &Arc<WalshDiagram>| Arc::as_ptr(d) as usize;
    let d = path.orbitals.get().unwrap();
    let render = |app: &App| {
        app.xtb_orbital_diagram(&result, Some(0), 200., true, false)
            .unwrap();
    };
    render(&app);
    assert_eq!(app.tab.xtb.orbital_diagram.arrows.get(), Some((key(&d), 3)));
    // A sentinel shows that later frames reuse the count.
    app.tab.xtb.orbital_diagram.arrows.set(Some((key(&d), 7)));
    render(&app);
    assert_eq!(app.tab.xtb.orbital_diagram.arrows.get(), Some((key(&d), 7)));
    // A newly published diagram is counted again.
    path.orbitals.publish(Arc::new(CLAISEN.clone()));
    let d = path.orbitals.get().unwrap();
    render(&app);
    assert_eq!(app.tab.xtb.orbital_diagram.arrows.get(), Some((key(&d), 3)));
}

/// Every text of the Localized panel at the 320 pt inspector width.
async fn panel_texts(app: &App, result: &Arc<CalcResult>) -> Vec<String> {
    use iced::advanced::widget::{Id, Operation, Tree};
    use iced::advanced::{Layout, layout, renderer::Headless};
    let mut view: Element<'_, Message> = iced::widget::container(
        app.xtb_orbital_diagram(result, Some(0), 200., true, false)
            .unwrap(),
    )
    .width(288.)
    .into();
    let renderer = <Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .unwrap();
    let mut tree = Tree::new(view.as_widget());
    let limits = layout::Limits::new(iced::Size::ZERO, iced::Size::new(288., 2000.));
    let node = view.as_widget_mut().layout(&mut tree, &renderer, &limits);
    #[derive(Default)]
    struct Texts(Vec<String>);
    impl Operation for Texts {
        fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
            operate(self);
        }
        fn text(&mut self, _: Option<&Id>, _: Rectangle, content: &str) {
            self.0.push(content.to_owned());
        }
    }
    let mut texts = Texts::default();
    view.as_widget_mut()
        .operate(&mut tree, Layout::new(&node), &renderer, &mut texts);
    texts.0
}

#[tokio::test]
#[ignore = "Opt-in renderer check: needs a graphics adapter"]
async fn a_failed_upgrade_of_an_older_cache_shows_its_error_in_the_localized_panel() {
    use crate::app::xtb::ts::walsh::Action as Walsh;
    let walsh = |app: &mut App, action| {
        let _ = app.update(Message::Xtb(XtbAction::Ts(TsAction::Walsh(action))));
    };
    let (mut app, result) = claisen_app();
    let cache = irc::saved(&result).unwrap().orbitals.clone();
    let mut d = CLAISEN.clone();
    d.ibos.clear();
    cache.publish(Arc::new(d));
    act(&mut app, Action::Localized(true));
    // The replaced path's job ends; this path's upgrade then runs and fails.
    let old = app.tab.xtb.walsh.active_serial().unwrap();
    walsh(&mut app, Walsh::Compute(result.clone()));
    walsh(&mut app, Walsh::Done(old, Err("canceled".into())));
    let serial = app.tab.xtb.walsh.active_serial().unwrap();
    assert_ne!(serial, old);
    walsh(
        &mut app,
        Walsh::Done(serial, Err("IRC frame 3: SCF did not converge".into())),
    );
    assert!(!app.tab.xtb.walsh.busy(&cache));
    let texts = panel_texts(&app, &result).await;
    assert!(
        texts
            .iter()
            .any(|t| t == "IRC frame 3: SCF did not converge"),
        "{texts:?}"
    );
    assert!(texts.iter().any(|t| t == "Compute"), "{texts:?}");
}

#[test]
fn a_later_step_places_its_arrows_on_its_own_reactant() {
    use crate::app::xtb::ts::card::tests::{assign, molecule};
    let (mut app, result) = claisen_app();
    let drawn = drawn(&app);
    // A → B → C: an earlier step makes this path's reactant B. Listed first, its
    // reaction also holds B's atoms, as a product.
    let doc = &mut app.tab.doc;
    let earlier = molecule(
        doc,
        &[("C", 1), ("C", 2), ("O", 3), ("C", 4), ("C", 5), ("C", 6)],
        &[(1, 2, 2), (2, 3, 1), (3, 4, 1), (4, 5, 1), (5, 6, 2)],
    );
    let b: std::collections::BTreeMap<u32, u64> = (1..=6).zip(drawn).collect();
    assign(doc, &[&earlier], &[&b]);
    doc.reactions.rotate_right(1);
    let attachment = app.tab.doc.science.results[0].attachment;
    let plot = Plot::new(irc::saved(&result).unwrap()).unwrap();
    app.xtb_place_curly_arrows(&result, attachment, &plot);
    assert!(!app.error, "{}", app.status);
    let placed = arrows(&app);
    assert_eq!(placed.len(), 3, "{}", app.status);
    assert!(
        placed
            .iter()
            .flat_map(|(a, b)| a.iter().chain(b))
            .all(|id| drawn.contains(id)),
        "{placed:?}"
    );
}

#[test]
fn a_path_that_does_not_start_at_the_reactant_places_nothing() {
    let (mut app, _) = claisen_app();
    let stored = &mut app.tab.doc.science.results[0];
    Arc::make_mut(&mut stored.result)
        .run
        .as_mut()
        .unwrap()
        .transition_state
        .as_mut()
        .unwrap()
        .irc
        .as_mut()
        .unwrap()
        .reached[0] = reshiki::qcdata::IrcEndpoint::Other;
    let (result, attachment) = (stored.result.clone(), stored.attachment);
    let plot = Plot::new(irc::saved(&result).unwrap()).unwrap();
    app.xtb_place_curly_arrows(&result, attachment, &plot);
    assert!(app.error);
    assert_eq!(app.status, "Arrows need a path that starts at the reactant");
    assert!(arrows(&app).is_empty());
}

#[test]
fn labels_use_the_drawn_reactant_numbers_when_atom_ids_differ_from_the_map() {
    let (mut app, result) = claisen_app();
    // Path atoms 1–6 are drawn with map numbers 6–1, as when the drawing's
    // atom order differs from its map.
    let drawn = drawn(&app);
    // Names cached before the edit must not survive it.
    let _ = app.xtb_ibo_names(&result);
    let before = app.tab.doc.clone();
    for (i, id) in drawn.iter().enumerate() {
        app.tab.doc.atom_mut(*id).unwrap().map_num = 6 - i as u32;
    }
    app.changed(before);
    let d = &*CLAISEN;
    let names = app.xtb_ibo_names(&result);
    let shown: Vec<_> = names[..7].iter().map(Name::to_string).collect();
    assert_eq!(shown, ["C6", "C5", "O4", "C3", "C2", "C1", "H#7"]);
    assert_eq!(label(&d.ibos[0], &names), "π C1=C2 → π C2=C3 · 0.99 e");
    assert_eq!(label(&d.ibos[1], &names), "π C5=C6 → σ C1–C6 · 0.95 e");
    assert_eq!(label(&d.ibos[2], &names), "σ C3–O4 → π O4=C5 · 0.81 e");
    assert_eq!(label(&d.ibos[3], &names), "n O4 · 0.18 e");
    assert_eq!(
        changes_text(&d.ibos[1], &names).as_deref(),
        Some("Becomes delocalized C1–C5–C6 at frame 57, then σ C1–C6 at frame 65.")
    );
    // Skipped arrows use the same names.
    let attachment = app.tab.doc.science.results[0].attachment;
    let plot = Plot::new(irc::saved(&result).unwrap()).unwrap();
    // Unlink path atom 6 as an edit would, so the cached names refresh.
    let before = app.tab.doc.clone();
    let link = app
        .tab
        .doc
        .science
        .attachments
        .iter_mut()
        .find(|l| l.id == attachment)
        .unwrap();
    link.atoms[5] = None;
    app.changed(before);
    app.xtb_place_curly_arrows(&result, attachment, &plot);
    assert!(
        app.status.ends_with("π C5=C6 → σ C6–C#6: C#6 is not drawn"),
        "{}",
        app.status
    );
}

#[test]
fn selecting_an_orbital_shows_it_on_the_3d_path_before_any_scrubbing() {
    let (mut app, result) = claisen_app();
    app.tab.xtb.palette.irc_playback = None;
    assert_eq!(app.xtb_irc_frame(), None);
    act(&mut app, Action::Localized(true));
    act(&mut app, Action::SelectLocalized(Some(1)));
    // At the scrubber's frame: the saddle, before anything plays.
    let path = irc::saved(&result).unwrap();
    assert_eq!(app.xtb_irc_frame(), Some(path.ts_index));
    let d = path.orbitals.get().unwrap();
    let k = d
        .frames
        .iter()
        .position(|f| f.path_index == path.ts_index)
        .expect("a saddle sample");
    let frame = path.orbital_frame(d.frames[k].path_index).unwrap();
    let iso = app.tab.xtb.orbitals.appearance().0;
    assert_eq!(
        path_surface(&mut app),
        surfaces::key(&d, surfaces::Orbital::Localized(1), k, iso, &frame)
    );
    // Switching views with a remembered selection does not reopen it.
    app.tab.xtb.palette.irc_playback = None;
    act(&mut app, Action::Localized(false));
    act(&mut app, Action::Localized(true));
    assert_eq!(app.xtb_irc_frame(), None);
    // A canonical line with coefficients opens the 3D path the same way.
    let (mut app, _, _) = super::super::tests::surface_app();
    app.tab.xtb.palette.irc_playback = None;
    act(&mut app, Action::Select(Some(super::super::tests::HOMO)));
    let ts = irc::saved(&app.tab.doc.science.results[0].result)
        .unwrap()
        .ts_index;
    assert_eq!(app.xtb_irc_frame(), Some(ts));
}

#[test]
fn a_light_save_selection_keeps_the_endpoint_preview() {
    let (mut app, result) = claisen_app();
    irc::saved(&result)
        .unwrap()
        .orbitals
        .publish(Arc::new(CLAISEN.light()));
    app.tab.xtb.palette.irc_playback = None;
    act(&mut app, Action::Localized(true));
    act(&mut app, Action::SelectLocalized(Some(1)));
    assert_eq!(view(&app, &result).ibo, Some(1));
    assert_eq!(app.xtb_irc_frame(), None, "no surface, so no bare frame 1");
    // Canonical lines without coefficients likewise.
    let (mut app, _) = app_with_diagram();
    app.tab.xtb.palette.irc_playback = None;
    act(&mut app, Action::Select(Some(super::super::tests::HOMO)));
    assert_eq!(app.xtb_irc_frame(), None);
}

#[test]
fn atoms_without_a_drawn_map_number_carry_a_marked_calculation_index() {
    let (mut app, result) = claisen_app();
    let drawn = drawn(&app);
    let names = |app: &App| -> Vec<String> {
        app.xtb_ibo_names(&result)
            .iter()
            .map(Name::to_string)
            .collect()
    };
    let renumber = |app: &mut App, numbers: [u32; 6]| {
        let before = app.tab.doc.clone();
        for (id, number) in drawn.iter().zip(numbers) {
            app.tab.doc.atom_mut(*id).unwrap().map_num = number;
        }
        app.changed(before);
    };
    // Implicit hydrogens are not drawn. A drawn H₂ elsewhere carries map
    // numbers 7 and 8; the path's hydrogens must not read as those atoms.
    let before = app.tab.doc.clone();
    let h2 = super::super::super::card::tests::molecule(
        &mut app.tab.doc,
        &[("H", 7), ("H", 8)],
        &[(7, 8, 1)],
    );
    assert_eq!(h2.len(), 2);
    app.changed(before);
    let all = names(&app);
    assert_eq!(&all[5..8], ["C6", "H#7", "H#8"]);
    assert!(all.iter().all(|n| n != "H7" && n != "H8"), "{all:?}");
    // The index is stable when the largest map number changes.
    renumber(&mut app, [20, 2, 3, 4, 5, 6]);
    assert_eq!(
        &names(&app)[..7],
        ["C20", "C2", "O3", "C4", "C5", "C6", "H#7"]
    );
    // Cleared reactant maps (a stale path): every atom is marked, while the
    // product still carries C1…C6.
    renumber(&mut app, [0; 6]);
    assert_eq!(&names(&app)[..3], ["C#1", "C#2", "O#3"]);
    assert_eq!(
        label(&CLAISEN.ibos[1], &app.xtb_ibo_names(&result)),
        "π C#1=C#2 → σ C#1–C#6 · 0.95 e"
    );
    // Partly mapped: no two atoms share a name.
    renumber(&mut app, [2, 0, 0, 0, 0, 0]);
    assert_eq!(&names(&app)[..3], ["C2", "C#2", "O#3"]);
    // A repeated map number names nothing: every atom is marked.
    renumber(&mut app, [1, 1, 3, 4, 5, 6]);
    assert_eq!(&names(&app)[..3], ["C#1", "C#2", "O#3"]);
}

#[tokio::test]
#[ignore = "Opt-in renderer check: needs a graphics adapter"]
async fn the_marked_index_is_explained_only_when_a_row_shows_one() {
    let caption = "#n = atom n of the calculation (no unique map number)";
    let (mut app, result) = claisen_app();
    act(&mut app, Action::Localized(true));
    let texts = panel_texts(&app, &result).await;
    assert!(!texts.iter().any(|t| t == caption), "{texts:?}");
    let before = app.tab.doc.clone();
    for id in drawn(&app) {
        app.tab.doc.atom_mut(id).unwrap().map_num = 0;
    }
    app.changed(before);
    let texts = panel_texts(&app, &result).await;
    assert!(texts.iter().any(|t| t == caption), "{texts:?}");
}

#[test]
fn a_change_of_character_shows_even_when_both_ends_read_alike() {
    use reshiki::qcdata::walsh::{IboChange, IboCharacter};
    let character = |atoms: Vec<usize>| IboCharacter {
        kind: IboKind::Pi,
        name: String::new(),
        atoms,
    };
    let mut track = CLAISEN.ibos[0].clone();
    track.changes = vec![
        IboChange {
            frame: 0,
            character: character(vec![0, 1]),
        },
        IboChange {
            frame: 5,
            character: character(vec![0, 2]),
        },
    ];
    // Atoms 2 and 3 share a name only in this contrived table.
    let name = |number| Name {
        symbol: "C",
        number,
        drawn: true,
    };
    let names = [name(1), name(2), name(2)];
    assert!(label(&track, &names).starts_with("π C1=C2 → π C1=C2"));
}

#[tokio::test]
#[ignore = "Opt-in renderer check: needs a graphics adapter"]
async fn a_long_result_title_never_overlaps_the_dock_commands_in_the_inspector() {
    use iced::advanced::widget::{Id, Operation, Tree};
    use iced::advanced::{Layout, Renderer as _, layout, renderer::Headless};
    let (app, _) = claisen_app();
    let title = "3-(ethenyloxy)prop-1-ene → pent-4-enal";
    let width = 288.;
    let mut view: Element<'_, Message> = iced::widget::container(app.xtb_palette_header(
        title.into(),
        vec![crate::app::xtb::View::Path],
        crate::app::xtb::View::Path,
        true,
    ))
    .width(width)
    .into();
    let renderer = <Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .unwrap();
    let mut tree = Tree::new(view.as_widget());
    let limits = layout::Limits::new(iced::Size::ZERO, iced::Size::new(width, 2000.));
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
    let find = |name: &str| texts.0.iter().find(|(t, _)| t == name).unwrap().1;
    let heading = find(title);
    // The title has the full inspector width, clear of the commands' row.
    assert!(heading.width >= width - 1., "{heading:?}");
    for command in ["Dock bottom", "Close"] {
        let bounds = find(command);
        assert!(
            bounds.y + bounds.height <= heading.y || heading.y + heading.height <= bounds.y,
            "{command}: {bounds:?} vs {heading:?}"
        );
    }
    let Some(dir) = std::env::var_os("RESHIKI_ORBITAL_EVIDENCE_DIR") else {
        return;
    };
    let mut renderer = renderer;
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
    let physical = iced::Size::new((size.width * 2.) as u32, (size.height * 2.) as u32);
    let pixels = Headless::screenshot(&mut renderer, physical, 2., iced::Color::WHITE);
    image::RgbaImage::from_raw(physical.width, physical.height, pixels)
        .unwrap()
        .save(std::path::Path::new(&dir).join("inspector-header.png"))
        .unwrap();
}

/// The Path tab's box turned over the real GFN2-xTB Claisen IBO at the saddle:
/// the cost of one move (ink and its raster) while dragged, which draws the
/// coarse turning mesh, against the same moves at rest with the fine mesh.
/// Run in release mode.
#[tokio::test]
#[ignore = "Opt-in timing over a real orbital; run with --release"]
async fn manual_irc_box_drag_with_a_real_orbital() {
    use crate::app::xtb::ts::irc::viewer::{Action as View, Pointer};
    use iced::advanced::renderer::Headless;
    use iced::widget::canvas::Program;
    use reshiki::models3d::surface::draw;
    let (mut app, result) = claisen_app();
    act(&mut app, Action::Localized(true));
    let path = irc::saved(&result).unwrap();
    let d = path.orbitals.get().unwrap();
    let plot = Plot::new(path).unwrap();
    let iso = app.tab.xtb.orbitals.appearance().0;
    let k = plot.ts;
    let frame = path.orbital_frame(d.frames[k].path_index).unwrap();
    let key = surfaces::key(&d, surfaces::Orbital::Localized(1), k, iso, &frame).unwrap();
    let (row, basis) = surfaces::row(&d, surfaces::Orbital::Localized(1), k).unwrap();
    let row: Vec<f64> = row.iter().map(|&c| f64::from(c)).collect();
    let points: Vec<_> = frame
        .positions_angstrom
        .iter()
        .map(|p| p.map(|x| x as f32))
        .collect();
    let meshes = crate::app::xtb::orbitals::compute::meshes(basis, &row, &points, iso).unwrap();
    draw::register_path(key, meshes.0);
    let _ = app.update(send(Action::SelectLocalized(Some(1))));
    assert_eq!(app.xtb_irc_frame(), Some(path.ts_index));
    assert!(path_surface(&mut app).is_some(), "the box has the orbital");
    let renderer = <Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .unwrap();
    let bounds = Rectangle::with_size(iced::Size::new(240., 260.));
    let mut report = vec![];
    for dragged in [true, false] {
        let mut pointer = Pointer::default();
        pointer.last = dragged.then_some(iced::Point::ORIGIN);
        let (mut times, mut inks) = (vec![], vec![]);
        for _ in 0..80 {
            let _ = app.update(Message::Xtb(XtbAction::Ts(TsAction::IrcView(View::Turn(
                6., 2.,
            )))));
            // Paused and settled: only the drag itself may coarsen the mesh.
            app.xtb_irc_model_mut().unwrap().turning = false;
            let viewer = app.xtb_irc_viewer().unwrap();
            let started = std::time::Instant::now();
            std::hint::black_box(viewer.ink(bounds.width, bounds.height, dragged));
            inks.push(started.elapsed().as_secs_f64() * 1_000.);
            let started = std::time::Instant::now();
            let layers = viewer.draw(
                &pointer,
                &renderer,
                &Theme::Light,
                bounds,
                mouse::Cursor::Unavailable,
            );
            times.push(started.elapsed().as_secs_f64() * 1_000.);
            assert!(!layers.is_empty());
        }
        // The first moves warm caches; time the rest.
        for (name, times) in [("BOX_DRAG", times), ("BOX_INK", inks)] {
            let mut times = times[10..].to_vec();
            times.sort_by(f64::total_cmp);
            report.push(format!(
                "{name},dragged={dragged},moves={},median_ms={:.2},p95_ms={:.2}",
                times.len(),
                times[times.len() / 2],
                times[times.len() * 95 / 100]
            ));
        }
    }
    assert!(path_surface(&mut app).is_some(), "the box drew the orbital");
    for line in report {
        println!("{line}");
    }
}

/// The orbital animation export turns the path as the Path tab's box does.
#[test]
fn the_orbital_export_uses_the_box_view() {
    use crate::app::gif_export::Motion;
    let (mut app, _) = claisen_app();
    let _ = app.update(super::super::select_for_export(
        reshiki::graphics::PathOrbital::Localized(1),
        true,
    ));
    let _ = app.update(Message::Xtb(XtbAction::Ts(TsAction::IrcView(
        crate::app::xtb::ts::irc::viewer::Action::Turn(35., -15.),
    ))));
    let view = app.xtb_irc_view().unwrap();
    let source = app.orbital_export_source().unwrap();
    let Motion::Orbitals(panels) = &source.motion else {
        panic!("an orbital export");
    };
    assert_eq!(panels[0].path.animation.rotation, view.rotation);
}
