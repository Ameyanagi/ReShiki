use super::*;
use crate::app::xtb::Action as XtbAction;
use reshiki::qcdata::HARTREE_TO_EV;
use reshiki::qcdata::walsh::{
    AtomPopulation, Crossing, OrbitalCache, OrbitalCharacter, OrbitalFrame, OrbitalLabel,
    PairPopulation, Spectrum,
};

const LEVELS: usize = 12;
pub(in crate::app) const HOMO: usize = 5;

fn label(kind: OrbitalKind, name: &str, atoms: [usize; 2]) -> OrbitalLabel {
    OrbitalLabel {
        kind,
        name: name.into(),
        atoms: atoms
            .map(|atom| AtomPopulation {
                atom,
                population: 0.4,
            })
            .to_vec(),
        pair: Some(PairPopulation {
            atoms,
            population: 0.2,
        }),
    }
}

/// Twelve levels at three samples. The HOMO and LUMO characters exchange
/// order between the saddle and the product, with an avoided crossing.
pub(in crate::app::xtb) fn diagram(coordinates: &[f64]) -> WalshDiagram {
    let energy = |k: usize, r: usize| -> f64 {
        let mut e = -20. + 2. * r as f64 + 0.3 * k as f64;
        if r == HOMO {
            e += [0., 0.6, -0.4][k];
        }
        if r == HOMO + 1 {
            e += [0., -0.6, 0.4][k];
        }
        e / HARTREE_TO_EV
    };
    let frames = coordinates
        .iter()
        .enumerate()
        .map(|(k, &coordinate)| OrbitalFrame {
            path_index: k,
            coordinate,
            basis: None,
            channels: vec![Spectrum {
                energies_hartree: (0..LEVELS).map(|r| energy(k, r)).collect(),
                occupations: (0..LEVELS)
                    .map(|r| if r <= HOMO { 2. } else { 0. })
                    .collect(),
                shared_beta: vec![],
                coefficients: vec![],
            }],
        })
        .collect();
    let mut d = WalshDiagram::new(frames);
    d.tracks = (0..LEVELS)
        .map(|r| {
            let levels = match r {
                HOMO => vec![HOMO as u32, HOMO as u32, HOMO as u32 + 1],
                r if r == HOMO + 1 => vec![r as u32, r as u32, HOMO as u32],
                r => vec![r as u32; 3],
            };
            CharacterTrack {
                channel: 0,
                levels,
                steps: vec![],
                character: (r == HOMO).then(|| OrbitalCharacter {
                    label: label(OrbitalKind::Pi, "π C1–C2", [0, 1]),
                    reacting_weight: 0.71,
                    energy_span_hartree: 1.6 / HARTREE_TO_EV,
                    score_hartree: 0.04,
                }),
                start_character: (r == HOMO).then(|| label(OrbitalKind::Pi, "π C1–C2", [0, 1])),
                end_character: (r == HOMO).then(|| label(OrbitalKind::Sigma, "σ C1–C6", [0, 5])),
            }
        })
        .collect();
    d.crossings = vec![Crossing {
        channel: 0,
        lower_level: HOMO as u32,
        sample: 1,
        tracks: [HOMO, HOMO + 1],
        frame_index: 1,
        gap_hartree: 0.8 / HARTREE_TO_EV,
        kind: CrossingKind::AvoidedCandidate,
    }];
    d
}

pub(in crate::app::xtb) fn app_with_diagram() -> (App, Arc<CalcResult>) {
    let (mut app, _) = super::super::tests::irc_profile::finished();
    let _ = app.update(Message::Xtb(XtbAction::Palette(
        crate::app::xtb::palette::Action::Show,
    )));
    let result = app.tab.doc.science.results[0].result.clone();
    let path = irc::saved(&result).unwrap();
    path.orbitals
        .publish(Arc::new(diagram(&path.arc_lengths_sqrt_amu_bohr)));
    (app, result)
}

pub(in crate::app::xtb) fn act(app: &mut App, action: Action) {
    let _ = app.update(action.into());
}

fn chart(app: &App, result: &CalcResult) -> Chart {
    app.xtb_orbital_chart(result, app.xtb_irc_frame(), true, false)
        .unwrap()
        .0
}

#[test]
fn labels_come_from_structured_character() {
    let d = diagram(&[-1., 0., 1.]);
    let path_plot = Plot {
        diagram: Arc::new(d),
        ts: 1,
        span: (-1., 1.),
        ends: ["R", "P"],
        mirrors: vec![],
        bond: None,
        path_labels: None,
    };
    assert_eq!(path_plot.track_name(HOMO), "π C1=C2 → σ C1–C6");
    assert_eq!(
        path_plot.describe(HOMO, false),
        "π C1=C2 → σ C1–C6 · occupied · moves 3.0 eV · 71% on reacting atoms"
    );
    assert_eq!(path_plot.track_name(HOMO + 1), "LUMO");
    assert_eq!(path_plot.track_name(HOMO - 2), "HOMO−2");
    assert_eq!(path_plot.occupancy_word(HOMO + 1, false), "empty");
    assert_eq!(
        path_plot.crossing_text(0),
        "Possible avoided crossing · π C1=C2 → σ C1–C6 ↔ LUMO · ΔE 0.80 eV"
    );
}

#[test]
fn frontier_window_keeps_homo_minus_four_to_lumo_plus_four() {
    let (mut app, result) = app_with_diagram();
    let plot = chart(&app, &result).plot;
    let (lo, hi) = plot.frontier_range();
    let (all_lo, all_hi) = plot.all_range();
    assert!(lo > all_lo && hi < all_hi);
    for k in 0..plot.samples() {
        for r in HOMO - 4..=HOMO + 5 {
            assert!((lo..=hi).contains(&plot.energy(k, r)));
        }
        assert!(plot.energy(k, 0) < lo && plot.energy(k, LEVELS - 1) > hi);
    }
    act(&mut app, Action::Frontier);
    assert_eq!(chart(&app, &result).range, (lo, hi));
    act(&mut app, Action::Frontier);
    assert_eq!(chart(&app, &result).range, (all_lo, all_hi));
}

#[test]
fn wheel_zoom_stays_inside_all_levels_and_zooming_out_returns_to_all() {
    let full = (-20., 4.);
    let range = zoomed(full, full, -8., 0.5).unwrap();
    assert!((range.1 - range.0 - 12.).abs() < 1e-9);
    assert!((range.0 - -14.).abs() < 1e-9, "{range:?}");
    // Zooming at an edge keeps the window inside the full range.
    let edge = zoomed((-20., -10.), full, -20., 0.5).unwrap();
    assert_eq!(edge.0, -20.);
    assert!(zoomed(range, full, -8., 3.).is_none());
    assert!(
        zoomed(full, full, -8., 1e-9).unwrap().1 - zoomed(full, full, -8., 1e-9).unwrap().0
            >= MIN_WINDOW - 1e-12
    );
}

#[test]
fn clicking_selects_lines_hover_names_crossings_and_pin_keeps_a_second_line() {
    let (mut app, result) = app_with_diagram();
    let c = chart(&app, &result);
    let axes = c.axes(Size::new(420., 220.));
    let plot = &c.plot;
    // Midway between R and TS on the lowest level.
    let x = (axes.x(plot.coordinate(0)) + axes.x(plot.coordinate(1))) / 2.;
    let y = (axes.y(plot.energy(0, 0)) + axes.y(plot.energy(1, 0))) / 2.;
    assert_eq!(c.pick(&axes, Point::new(x, y + 2.)), Some(Hit::Track(0)));
    assert_eq!(c.pick(&axes, Point::new(x, y + 20.)), None);
    let (cx, ce) = plot.crossing_point(0);
    let at = Point::new(axes.x(cx), axes.y(ce));
    assert_eq!(c.pick(&axes, at), Some(Hit::Crossing(0)));
    let hover = c.hover_text(&axes, at).unwrap();
    assert!(
        hover.starts_with("Possible avoided crossing") && hover.contains("ΔE 0.80 eV"),
        "{hover}"
    );

    act(&mut app, Action::Select(Some(HOMO)));
    assert_eq!(chart(&app, &result).selected, Some(HOMO));
    act(&mut app, Action::Pin);
    let c = chart(&app, &result);
    assert_eq!((c.selected, c.pinned), (None, Some(HOMO)));
    act(&mut app, Action::Select(Some(HOMO + 1)));
    let c = chart(&app, &result);
    assert_eq!((c.selected, c.pinned), (Some(HOMO + 1), Some(HOMO)));
    act(&mut app, Action::Unpin);
    assert_eq!(chart(&app, &result).pinned, None);
    act(&mut app, Action::Select(None));
    assert_eq!(chart(&app, &result).selected, None);
}

#[test]
fn the_cursor_follows_the_shared_scrubber_and_a_click_seeks_the_nearest_frame() {
    let (mut app, result) = app_with_diagram();
    let path = irc::saved(&result).unwrap();
    let _ = app.update(Message::Xtb(XtbAction::Ts(TsAction::IrcSeek(2))));
    assert_eq!(app.xtb_irc_frame(), Some(2));
    let c = chart(&app, &result);
    assert_eq!(c.cursor, Some(path.arc_lengths_sqrt_amu_bohr[2]));
    let axes = c.axes(Size::new(420., 220.));
    assert_eq!(
        c.seek(&axes, axes.x(path.arc_lengths_sqrt_amu_bohr[1]) + 1.),
        Some(1)
    );
    // A diagram of a different path starts with its own view.
    act(&mut app, Action::Select(Some(HOMO)));
    let other = OrbitalCache::default();
    other.publish(path.orbitals.get().unwrap());
    let mut view = app.tab.xtb.orbital_diagram.clone();
    view.cache = other;
    assert_eq!(view.of(path).selected, None);
}

#[test]
fn placed_diagram_is_one_undo_step_linked_to_its_result_and_outdated_after_edits() {
    let (mut app, result) = app_with_diagram();
    act(&mut app, Action::Select(Some(HOMO)));
    let graphics = app.tab.doc.graphics.len();
    act(&mut app, Action::Place);
    let placed: Vec<_> = app.tab.doc.graphics[graphics..].to_vec();
    let frame = placed.iter().find(|g| g.orbital_path.is_some()).unwrap();
    assert_eq!(
        frame.orbital_path.as_ref().unwrap().result,
        reshiki::science::result_key(&result)
    );
    let group = app.tab.doc.groups.last().unwrap();
    assert!(placed.iter().all(|g| group.members.contains(&g.id)));
    assert_eq!(app.tab.selected, group.members);
    assert!(app.outdated_orbital_diagrams().is_empty());
    // Survives a native save and reopen.
    let reopened =
        reshiki::document::Document::from_native_file(&app.tab.doc.file_json().unwrap()).unwrap();
    assert!(reopened.graphics.iter().any(|g| g.orbital_path.is_some()));

    let before = app.tab.doc.clone();
    let product = app.tab.doc.reactions[0].products[0].atoms[0];
    app.tab.doc.atom_mut(product).unwrap().charge += 1;
    app.changed(before);
    let reactant = app.tab.doc.reactions[0].reactants[0].atoms[0];
    let before = app.tab.doc.clone();
    app.tab.doc.atom_mut(reactant).unwrap().charge += 1;
    app.changed(before);
    assert_eq!(app.outdated_orbital_diagrams(), vec![frame.id]);

    let _ = app.update(Message::Undo);
    let _ = app.update(Message::Undo);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc.graphics.len(), graphics);
}

/// A structural snapshot of the exported figure: what each pen path draws.
#[test]
fn export_snapshot() {
    let d = diagram(&[-2., 0., 2.]);
    let plot = Plot {
        diagram: Arc::new(d),
        ts: 1,
        span: (-2., 2.),
        ends: ["R", "P"],
        mirrors: vec![],
        bond: None,
        path_labels: None,
    };
    let view = View {
        selected: Some(HOMO),
        range: Some(plot.frontier_range()),
        ..View::default()
    };
    let mut doc = reshiki::document::Document::default();
    let figure = figure::build(
        &doc,
        &plot,
        &view,
        ("0123456789abcdef".into(), 1),
        reshiki::document::Point::default(),
    );
    figure.add_to(&mut doc);
    for g in &doc.graphics {
        g.validate().unwrap();
    }
    let summary: Vec<_> = doc
        .graphics
        .iter()
        .map(|g| {
            let moves = g
                .path
                .iter()
                .filter(|c| matches!(c, reshiki::graphics::PathCommand::Move(_)))
                .count();
            format!(
                "{:?} {:?} fill={} moves={moves} link={}",
                g.style.stroke,
                g.style.pattern,
                g.style.fill.is_some(),
                g.orbital_path.is_some()
            )
        })
        .collect();
    let texts: Vec<_> = doc.annotations.iter().map(|a| a.text.as_str()).collect();
    assert_eq!(
        summary,
        [
            // Frame with the result link, then the HOMO–LUMO gap band.
            "Ink Solid fill=false moves=1 link=true",
            "Ink Solid fill=true moves=1 link=false",
            // Ranks 1–10 fall in the frontier window: five virtual, five occupied.
            "Custom([150, 150, 150]) Solid fill=false moves=5 link=false",
            "Ink Solid fill=false moves=5 link=false",
            // Character segments, the selected track and the avoided crossing.
            "Palette(Blue, Strong) Dashed fill=false moves=2 link=false",
            "Palette(Blue, Strong) Solid fill=false moves=1 link=false",
            "Palette(Amber, Strong) Solid fill=false moves=1 link=false",
            // Two energy ticks inside the window.
            "Ink Solid fill=false moves=2 link=false",
            // Legend swatch.
            "Palette(Blue, Strong) Solid fill=false moves=1 link=false",
        ],
        "{summary:#?}"
    );
    assert_eq!(texts.len(), 2 + 1 + 3 + 1, "{texts:?}");
    assert!(texts.contains(&"E (eV)") && texts.contains(&"TS‡"));
    assert!(texts.contains(&"π C1=C2 → σ C1–C6 · occupied"), "{texts:?}");
    let svg = reshiki::scene::svg(&doc);
    assert!(svg.contains("<svg") && svg.contains("TS‡"));
}

fn place(app: &mut App) -> u64 {
    let graphics = app.tab.doc.graphics.len();
    act(app, Action::Place);
    app.tab.doc.graphics[graphics..]
        .iter()
        .find(|g| g.orbital_path.is_some())
        .unwrap()
        .id
}

#[test]
fn placed_diagram_follows_the_originating_attachment_and_reaction() {
    let (mut app, result) = app_with_diagram();
    let frame = place(&mut app);
    let link = app.tab.doc.graphics.iter().find(|g| g.id == frame).unwrap();
    assert_eq!(
        link.orbital_path.as_ref().unwrap().attachment,
        app.tab.doc.science.results[0].attachment
    );
    assert!(app.outdated_orbital_diagrams().is_empty());

    // Only the product changes: the path no longer describes the reaction.
    let before = app.tab.doc.clone();
    let product = app.tab.doc.reactions[0].products[0].atoms[0];
    app.tab.doc.atom_mut(product).unwrap().charge += 1;
    app.changed(before);
    assert_eq!(app.outdated_orbital_diagrams(), vec![frame]);
    let _ = app.update(Message::Undo);
    assert!(app.outdated_orbital_diagrams().is_empty());

    // Deleting the arrow leaves no reaction for the path.
    let arrow = app.tab.doc.reactions[0].arrow;
    app.tab.selected = vec![arrow];
    let _ = app.update(Message::Delete);
    assert!(app.tab.doc.arrows.iter().all(|a| a.id != arrow));
    assert_eq!(app.outdated_orbital_diagrams(), vec![frame]);
    let _ = app.update(Message::Undo);
    assert!(app.outdated_orbital_diagrams().is_empty());

    // The same calculation on another attachment does not revive the figure.
    let original = app.tab.doc.science.results.remove(0);
    let mut attachment = app
        .tab
        .doc
        .science
        .attachment(original.attachment)
        .unwrap()
        .clone();
    attachment.id = original.attachment + 1000;
    app.tab.doc.science.attachments.push(attachment);
    app.tab.doc.science.results.push(reshiki::science::Stored {
        attachment: original.attachment + 1000,
        ..original
    });
    assert_eq!(
        reshiki::science::result_key(&app.tab.doc.science.results[0].result),
        reshiki::science::result_key(&result)
    );
    assert_eq!(app.outdated_orbital_diagrams(), vec![frame]);
}

#[tokio::test]
async fn an_unresolved_crossing_ring_exports_to_cdxml_and_back() {
    let mut d = diagram(&[-2., 0., 2.]);
    d.crossings[0].kind = CrossingKind::UnresolvedExchange;
    let plot = Plot {
        diagram: Arc::new(d),
        ts: 1,
        span: (-2., 2.),
        ends: ["R", "P"],
        mirrors: vec![],
        bond: None,
        path_labels: None,
    };
    let mut doc = reshiki::document::Document::default();
    figure::build(
        &doc,
        &plot,
        &View::default(),
        ("0123456789abcdef".into(), 1),
        reshiki::document::Point::default(),
    )
    .add_to(&mut doc);
    let engine = reshiki::engine::LocalEngine::in_process();
    let cdxml = reshiki::formats::write_with_engine(doc.clone(), "cdxml", &engine)
        .await
        .unwrap();
    let (back, _) = reshiki::formats::read_with_warnings(cdxml, "cdxml", &engine)
        .await
        .unwrap();
    assert!(back.graphics.len() >= doc.graphics.len() - 1);
}

fn big_axes(c: &Chart) -> Axes {
    c.axes(Size::new(420., 800.))
}

#[test]
fn clicks_pick_visible_energy_order_lines_too() {
    let (app, result) = app_with_diagram();
    let c = chart(&app, &result);
    let axes = big_axes(&c);
    let plot = &c.plot;
    // A quarter of the way from the saddle to the product on the solid HOMO
    // line, where both character tracks have already moved away.
    let at = |rank: usize| {
        let (x1, x2) = (axes.x(plot.coordinate(1)), axes.x(plot.coordinate(2)));
        let (y1, y2) = (axes.y(plot.energy(1, rank)), axes.y(plot.energy(2, rank)));
        Point::new(x1 + (x2 - x1) * 0.25, y1 + (y2 - y1) * 0.25)
    };
    assert_eq!(c.pick(&axes, at(HOMO)), Some(Hit::Track(HOMO)));
    assert_eq!(c.pick(&axes, at(HOMO + 1)), Some(Hit::Track(HOMO + 1)));
}

fn event(
    c: &Chart,
    state: &mut ChartState,
    size: Size,
    event: mouse::Event,
    at: Point,
) -> Option<Message> {
    use iced::widget::canvas::Program;
    c.update(
        state,
        &iced::Event::Mouse(event),
        Rectangle::with_size(size),
        mouse::Cursor::Available(at),
    )
    .and_then(|action| action.into_inner().0)
}

fn diagram_action(message: Option<Message>) -> Option<Action> {
    match message? {
        Message::Xtb(XtbAction::Ts(TsAction::OrbitalDiagram(action))) => Some(action),
        _ => None,
    }
}

#[test]
fn dragging_from_a_line_pans_and_a_click_selects_on_release() {
    let (app, result) = app_with_diagram();
    let c = chart(&app, &result);
    let size = Size::new(420., 800.);
    let axes = c.axes(size);
    let plot = &c.plot;
    let on = Point::new(
        (axes.x(plot.coordinate(0)) + axes.x(plot.coordinate(1))) / 2.,
        (axes.y(plot.energy(0, 0)) + axes.y(plot.energy(1, 0))) / 2.,
    );
    let mut state = ChartState::default();
    assert!(
        event(
            &c,
            &mut state,
            size,
            mouse::Event::ButtonPressed(mouse::Button::Left),
            on
        )
        .is_none()
    );
    let moved = on + iced::Vector::new(0., 30.);
    let pan = event(
        &c,
        &mut state,
        size,
        mouse::Event::CursorMoved { position: moved },
        moved,
    );
    assert!(matches!(diagram_action(pan), Some(Action::Range(Some(_)))));
    let released = event(
        &c,
        &mut state,
        size,
        mouse::Event::ButtonReleased(mouse::Button::Left),
        moved,
    );
    assert!(diagram_action(released).is_none());

    let mut state = ChartState::default();
    event(
        &c,
        &mut state,
        size,
        mouse::Event::ButtonPressed(mouse::Button::Left),
        on,
    );
    let click = event(
        &c,
        &mut state,
        size,
        mouse::Event::ButtonReleased(mouse::Button::Left),
        on,
    );
    assert_eq!(diagram_action(click), Some(Action::Select(Some(0))));
}

#[test]
fn moving_the_scrubber_keeps_the_cached_diagram() {
    let (mut app, result) = app_with_diagram();
    let theme = Theme::Light;
    let size = Size::new(420., 220.);
    let before = chart(&app, &result).key(size, &theme);
    let _ = app.update(Message::Xtb(XtbAction::Ts(TsAction::IrcSeek(2))));
    let after = chart(&app, &result);
    assert!(after.cursor.is_some());
    assert!(before == after.key(size, &theme));
    // Palettes with the same darkness still redraw in their own colours.
    let palette = |primary| iced::theme::Palette {
        primary,
        ..iced::theme::Palette::LIGHT
    };
    let a = Theme::custom("A", palette(Color::from_rgb(0.1, 0.3, 0.9)));
    let b = Theme::custom("B", palette(Color::from_rgb(0.8, 0.2, 0.1)));
    assert!(after.key(size, &a) != after.key(size, &b));
}

#[test]
fn placed_figure_names_the_spin_channel_and_clips_the_gap_band_at_the_window() {
    let mut d = diagram(&[-2., 0., 2.]);
    for frame in &mut d.frames {
        let alpha = frame.channels[0].clone();
        for c in &mut frame.channels {
            c.occupations.iter_mut().for_each(|o| *o = o.min(1.));
        }
        frame.channels.push(alpha);
        frame.channels[1]
            .occupations
            .iter_mut()
            .for_each(|o| *o = o.min(1.));
    }
    let plot = Plot {
        diagram: Arc::new(d),
        ts: 1,
        span: (-2., 2.),
        ends: ["R", "P"],
        mirrors: vec![],
        bond: None,
        path_labels: None,
    };
    // The window's top edge passes between the LUMO energies of two samples.
    let lumo = |k| plot.energy(k, HOMO + 1);
    let view = View {
        range: Some((-14., (lumo(0) + lumo(1)) / 2.)),
        ..View::default()
    };
    let mut doc = reshiki::document::Document::default();
    figure::build(
        &doc,
        &plot,
        &view,
        ("0123456789abcdef".into(), 1),
        reshiki::document::Point::default(),
    )
    .add_to(&mut doc);
    assert!(doc.annotations.iter().any(|a| a.text == "E (eV), α"));
    let band = doc
        .graphics
        .iter()
        .find(|g| g.style.fill.is_some())
        .unwrap();
    let xs: Vec<_> = doc.graphics[0]
        .path
        .iter()
        .flat_map(|c| c.points())
        .map(|p| p.x)
        .collect();
    let (left, right) = (
        xs.iter().copied().fold(f32::INFINITY, f32::min),
        xs.iter().copied().fold(f32::NEG_INFINITY, f32::max),
    );
    let sample_x: Vec<_> = (0..3)
        .map(|k| left + (right - left) * k as f32 / 2.)
        .collect();
    assert!(
        band.path
            .iter()
            .flat_map(|c| c.points())
            .any(|p| sample_x.iter().all(|x| (p.x - x).abs() > 0.01)),
        "the band needs a vertex where the LUMO meets the window"
    );
}

#[tokio::test]
async fn placing_returns_focus_to_the_drawing_and_pins_replace() {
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
    let (mut app, result) = app_with_diagram();
    let task = app.xtb_orbital_diagram_action(Action::Place);
    let mut stream = iced_runtime::task::into_stream(task).expect("focus task");
    let Some(iced_runtime::Action::Widget(mut operation)) = stream.next().await else {
        panic!("placing must return focus to the drawing");
    };
    let mut timeline = Focus(true);
    operation.focusable(None, Rectangle::default(), &mut timeline);
    assert!(!timeline.is_focused(), "Left must reach the drawing");

    act(&mut app, Action::Select(Some(HOMO)));
    act(&mut app, Action::Pin);
    act(&mut app, Action::Select(Some(HOMO + 1)));
    act(&mut app, Action::Pin);
    let c = chart(&app, &result);
    assert_eq!((c.selected, c.pinned), (None, Some(HOMO + 1)));
    act(&mut app, Action::Unpin);
    assert_eq!(chart(&app, &result).pinned, None);

    // Frontier is checked only while the window is the frontier window.
    act(&mut app, Action::Frontier);
    assert!(chart(&app, &result).frontier);
    let c = chart(&app, &result);
    act(&mut app, Action::Range(zoomed(c.range, c.full, -9., 0.5)));
    assert!(!chart(&app, &result).frontier);
    act(&mut app, Action::Frontier);
    assert!(chart(&app, &result).frontier);
    assert!(
        chart(&app, &result)
            .plot
            .crossing_text(0)
            .starts_with("Possible avoided crossing")
    );
}

/// Scrubber frame cost at 120 levels and 30 samples on the headless renderer.
#[tokio::test]
#[ignore = "timing; prints median/p95 ms per cursor move"]
async fn manual_orbital_scrub_timing() {
    use iced::advanced::renderer::Headless;
    use iced::widget::canvas::Program;
    let coordinates: Vec<_> = (0..30).map(|k| f64::from(k) - 14.5).collect();
    let levels = 120;
    let mut d = diagram(&coordinates[..3]);
    d.crossings.clear();
    d.frames = coordinates
        .iter()
        .enumerate()
        .map(|(k, &coordinate)| reshiki::qcdata::walsh::OrbitalFrame {
            path_index: k,
            coordinate,
            basis: None,
            channels: vec![Spectrum {
                energies_hartree: (0..levels)
                    .map(|r| {
                        (-40. + 0.4 * r as f64 + 0.05 * (k as f64 * 0.3 + r as f64).sin())
                            / HARTREE_TO_EV
                    })
                    .collect(),
                occupations: (0..levels).map(|r| if r < 60 { 2. } else { 0. }).collect(),
                shared_beta: vec![],
                coefficients: vec![],
            }],
        })
        .collect();
    d.tracks = (0..levels)
        .map(|r| CharacterTrack {
            channel: 0,
            levels: vec![r as u32; 30],
            steps: vec![],
            character: None,
            start_character: None,
            end_character: None,
        })
        .collect();
    let plot = Plot {
        diagram: Arc::new(d),
        ts: 15,
        span: (coordinates[0], coordinates[29]),
        ends: ["R", "P"],
        mirrors: vec![],
        bond: None,
        path_labels: None,
    };
    let full = plot.all_range();
    let renderer = <Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .unwrap();
    let bounds = Rectangle::with_size(Size::new(560., 240.));
    let state = ChartState::default();
    let mut samples = vec![];
    for i in 0..64 {
        let chart = Chart {
            plot: plot.clone(),
            range: full,
            full,
            selected: Some(40),
            pinned: None,
            cursor: Some(coordinates[i % 30]),
            frames: coordinates.clone(),
            stale: false,
            frontier: false,
            light: false,
            correlation: false,
        };
        let started = std::time::Instant::now();
        std::hint::black_box(chart.draw(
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
    println!(
        "SCRUB,{levels} levels,median_ms {:.3},p95_ms {:.3}",
        samples[samples.len() / 2],
        samples[samples.len() * 95 / 100]
    );
}

/// One s function per level on the first atom, with identity coefficients.
pub(in crate::app::xtb) fn with_coefficients(d: &mut WalshDiagram) {
    use reshiki::qcdata::{BasisSet, Shell};
    for frame in &mut d.frames {
        frame.basis = Some(BasisSet {
            shells: (0..LEVELS)
                .map(|i| Shell {
                    atom: 0,
                    l: 0,
                    pure: false,
                    exponents_per_bohr2: vec![0.4 + 0.1 * i as f64],
                    coefficients: vec![1.],
                })
                .collect(),
        });
        frame.channels[0].coefficients = (0..LEVELS * LEVELS)
            .map(|i| if i % (LEVELS + 1) == 0 { 1. } else { 0. })
            .collect();
    }
}

pub(super) fn path_surface(app: &mut App) -> Option<String> {
    app.xtb_irc_model_mut()?
        .surface
        .as_ref()
        .map(|f| f.orbital.result.clone())
}

/// Run a task's outputs through the app until `stop` holds or the outputs end.
pub(super) async fn drive(app: &mut App, task: iced::Task<Message>, stop: impl Fn(&App) -> bool) {
    use iced::futures::StreamExt;
    let Some(mut stream) = iced_runtime::task::into_stream(task) else {
        return;
    };
    while !stop(app) {
        match stream.next().await {
            Some(iced_runtime::Action::Output(message)) => {
                let _ = app.update(message);
            }
            Some(_) => {}
            None => return,
        }
    }
}

pub(in crate::app::xtb) fn sample_key(
    diagram: &WalshDiagram,
    path: &IrcPath,
    track: usize,
    k: usize,
    iso: f32,
) -> String {
    surfaces::key(
        diagram,
        surfaces::Orbital::Canonical(track),
        k,
        iso,
        &path.orbital_frame(k).unwrap(),
    )
    .unwrap()
}

#[tokio::test]
async fn the_selected_orbital_follows_the_path_animation_and_fills_the_thumbnails() {
    use reshiki::models3d::surface::draw;
    let (mut app, result) = app_with_diagram();
    let path = irc::saved(&result).unwrap();
    let mut d = diagram(&path.arc_lengths_sqrt_amu_bohr);
    with_coefficients(&mut d);
    path.orbitals.publish(Arc::new(d));
    let diagram = path.orbitals.get().unwrap();
    let iso = app.tab.xtb.orbitals.appearance().0;
    let keys: Vec<_> = (0..3)
        .map(|k| sample_key(&diagram, path, HOMO, k, iso))
        .collect();
    assert!(keys[0] != keys[1] && keys[1] != keys[2]);

    let _ = app.update(Message::Xtb(XtbAction::Ts(TsAction::IrcSeek(0))));
    act(&mut app, Action::Select(Some(HOMO)));
    // The nearest sample is shown, and its mesh is the first one built.
    assert_eq!(path_surface(&mut app), Some(keys[0].clone()));
    assert_eq!(
        app.tab.xtb.path_surfaces.path_surfaces_building(),
        Some(&keys[0])
    );
    let built = |app: &mut App, k: usize| {
        let frame = path.orbital_frame(k).unwrap();
        let points: Vec<_> = frame
            .positions_angstrom
            .iter()
            .map(|p| p.map(|x| x as f32))
            .collect();
        let row: Vec<f64> = diagram
            .point(&diagram.tracks[HOMO], k)
            .unwrap()
            .coefficients
            .unwrap()
            .iter()
            .map(|&c| f64::from(c))
            .collect();
        let meshes = crate::app::xtb::orbitals::compute::meshes(
            diagram.frames[k].basis.as_ref().unwrap(),
            &row,
            &points,
            iso,
        )
        .unwrap();
        act(
            app,
            Action::Surface(keys[k].clone(), Ok(surfaces::Built(meshes.0))),
        );
    };
    built(&mut app, 0);
    assert!(draw::path_registered(&keys[0]).is_some());
    // Scrubbing ahead of the builds keeps the nearest built orbital on screen.
    let _ = app.update(Message::Xtb(XtbAction::Ts(TsAction::IrcSeek(2))));
    assert_eq!(path_surface(&mut app), Some(keys[0].clone()));
    built(&mut app, 2);
    let _ = app.update(Message::Xtb(XtbAction::Ts(TsAction::IrcSeek(2))));
    assert_eq!(path_surface(&mut app), Some(keys[2].clone()));
    // A step draws the coarse mesh. Its own one-shot timer, SETTLE after the
    // step, brings in the fine mesh without any other input.
    let started = std::time::Instant::now();
    let task = app.update(Message::Xtb(XtbAction::Ts(TsAction::IrcSeek(1))));
    assert!(app.xtb_irc_model_mut().unwrap().turning);
    act(&mut app, Action::Range(None));
    assert!(app.xtb_irc_model_mut().unwrap().turning);
    drive(&mut app, task, |app| !app.tab.xtb.path_surfaces.settling()).await;
    // The timer sets the lower bound. The upper one only rules out a much later
    // settle: a shared CI runner can add a few hundred milliseconds of its own.
    let settled = started.elapsed();
    assert!(
        settled >= surfaces::SETTLE
            && settled < surfaces::SETTLE + std::time::Duration::from_secs(2),
        "{settled:?}"
    );
    assert!(!app.xtb_irc_model_mut().unwrap().turning);
    let plot = chart(&app, &result).plot;
    assert!(
        app.tab
            .xtb
            .path_surfaces
            .thumbnails(&plot.diagram, surfaces::Orbital::Canonical(HOMO), iso)
            .is_none()
    );
    // The thumbnail scenes are drawn off the UI thread.
    let task = app.update(
        Action::Surface(keys[1].clone(), {
            let frame = path.orbital_frame(1).unwrap();
            let points: Vec<_> = frame
                .positions_angstrom
                .iter()
                .map(|p| p.map(|x| x as f32))
                .collect();
            let row: Vec<f64> = diagram
                .point(&diagram.tracks[HOMO], 1)
                .unwrap()
                .coefficients
                .unwrap()
                .iter()
                .map(|&c| f64::from(c))
                .collect();
            Ok(surfaces::Built(
                crate::app::xtb::orbitals::compute::meshes(
                    diagram.frames[1].basis.as_ref().unwrap(),
                    &row,
                    &points,
                    iso,
                )
                .unwrap()
                .0,
            ))
        })
        .into(),
    );
    assert!(
        app.tab
            .xtb
            .path_surfaces
            .thumbnails(&plot.diagram, surfaces::Orbital::Canonical(HOMO), iso)
            .is_none()
    );
    let thumbnails = |app: &App| {
        app.tab
            .xtb
            .path_surfaces
            .thumbnails(&plot.diagram, surfaces::Orbital::Canonical(HOMO), iso)
            .is_some()
    };
    drive(&mut app, task, thumbnails).await;
    assert!(thumbnails(&app));
    act(&mut app, Action::Select(None));
    assert_eq!(path_surface(&mut app), None);
}

pub(in crate::app) fn surface_app() -> (App, Arc<CalcResult>, Arc<WalshDiagram>) {
    let (mut app, result) = app_with_diagram();
    let path = irc::saved(&result).unwrap();
    let mut d = diagram(&path.arc_lengths_sqrt_amu_bohr);
    with_coefficients(&mut d);
    path.orbitals.publish(Arc::new(d));
    let _ = app.update(Message::Xtb(XtbAction::Ts(TsAction::IrcSeek(0))));
    (app, result.clone(), path.orbitals.get().unwrap())
}

#[test]
fn animation_selection_survives_view_switches_and_uses_display_order() {
    let (mut app, result, _) = surface_app();
    let before = app.tab.doc.clone();
    for id in [HOMO + 1, HOMO, HOMO, usize::MAX] {
        let _ = app.update(select_for_export(surfaces::Orbital::Canonical(id), true));
    }
    act(&mut app, Action::Localized(true));
    act(&mut app, Action::Localized(false));
    for view in [
        crate::app::xtb::results::View::Summary,
        crate::app::xtb::results::View::Path,
    ] {
        let _ = app.update(Message::Xtb(XtbAction::Palette(
            crate::app::xtb::palette::Action::View(view),
        )));
    }
    let path = irc::saved(&result).unwrap();
    let plot = Plot::new(path).unwrap();
    assert_eq!(
        app.xtb_orbital_export_selection(&result, path, &plot),
        [
            (
                surfaces::Orbital::Canonical(HOMO),
                "π C1=C2 → σ C1–C6".into()
            ),
            (surfaces::Orbital::Canonical(HOMO + 1), "LUMO".into()),
        ]
    );
    let _ = app.update(select_for_export(surfaces::Orbital::Canonical(HOMO), false));
    assert_eq!(
        app.xtb_orbital_export_selection(&result, path, &plot),
        [(surfaces::Orbital::Canonical(HOMO + 1), "LUMO".into())]
    );
    assert_eq!(app.tab.doc, before);
}

#[test]
fn changing_results_clears_animation_selection_even_when_they_share_a_diagram() {
    let (mut app, result, _) = surface_app();
    let _ = app.update(select_for_export(surfaces::Orbital::Canonical(HOMO), true));
    let other = Arc::new((*result).clone());
    let path = irc::saved(&result).unwrap();
    assert!(path.orbitals.shares(&irc::saved(&other).unwrap().orbitals));
    app.tab.doc.science.results[0].result = other.clone();
    app.xtb_show_result(&other);
    let _ = app.xtb_path_orbitals_sync();
    assert!(app.tab.xtb.orbital_diagram.exports.is_empty());
    app.tab.doc.science.results[0].result = result.clone();
    app.xtb_show_result(&result);
    let _ = app.xtb_path_orbitals_sync();
    assert!(app.tab.xtb.orbital_diagram.exports.is_empty());
    assert_eq!(
        app.orbital_export_source().err(),
        Some("Select one or more orbitals to export.")
    );
}

#[test]
fn orbital_animation_source_snapshots_frames_coefficients_and_the_dock_view() {
    use crate::app::gif_export::Motion;
    use reshiki::models3d::Style;

    let (mut app, result, diagram) = surface_app();
    for id in [HOMO + 1, HOMO] {
        let _ = app.update(select_for_export(surfaces::Orbital::Canonical(id), true));
    }
    app.xtb_set_path_style(Style::Stick);
    app.xtb_irc_viewer_action(irc::viewer::Action::Turn(27., -13.));
    app.xtb_irc_viewer_action(irc::viewer::Action::Zoom(1.5));
    let camera = app.xtb_irc_view().unwrap().rotation;
    assert_ne!(app.xtb_irc_model().unwrap().rotation, camera);
    app.tab.doc.canvas_theme = reshiki::canvas_theme::CanvasTheme::Dark;
    let before = app.tab.doc.clone();
    let revision = app.tab.revision;
    let source = app.orbital_export_source().unwrap();
    assert_eq!(source.zoom, 1.5);
    assert_eq!(source.doc.canvas_theme, app.tab.doc.canvas_theme);
    assert_eq!(app.tab.doc, before);
    assert_eq!(app.tab.revision, revision);
    let Motion::Orbitals(panels) = source.motion else {
        panic!("Expected the selected orbital animations")
    };
    assert_eq!(panels.len(), 2);
    assert_eq!(panels[0].label, "π C1=C2 → σ C1–C6");
    assert_eq!(panels[1].label, "LUMO");
    for (panel, id) in panels.iter().zip([HOMO, HOMO + 1]) {
        assert_eq!(panel.path.animation.rotation, camera);
        assert_eq!(panel.path.animation.style, Style::Stick);
        assert_eq!(
            panel.path.animation.orbital,
            Some(surfaces::Orbital::Canonical(id))
        );
        assert!(panel.path.has_orbital());
        assert_eq!(panel.path.orbital_samples(), diagram.frames.len());
    }
    assert!(Arc::ptr_eq(
        &panels[0].path.animation.path.positions,
        &panels[1].path.animation.path.positions,
    ));
    let geometry = panels[0].path.geometry(0).unwrap();
    let path = irc::saved(&result).unwrap();
    path.orbitals.publish(Arc::new(super::tests::diagram(
        &path.arc_lengths_sqrt_amu_bohr,
    )));
    // Publishing a replacement diagram after opening cannot change the worker's coefficients.
    let mut meshes = std::collections::HashMap::new();
    assert!(panels[0].path.orbital(0, &mut meshes).is_ok());
    let replacement = Arc::make_mut(&mut app.tab.doc.science.results[0].result);
    let saved = replacement
        .run
        .as_mut()
        .unwrap()
        .transition_state
        .as_mut()
        .unwrap()
        .irc
        .as_mut()
        .unwrap();
    saved.trajectory.positions_angstrom[0] += 50.;
    assert_eq!(panels[0].path.geometry(0).unwrap(), geometry);
}

#[test]
fn orbital_animation_without_a_dock_preview_uses_the_paths_initial_view() {
    use crate::app::gif_export::Motion;

    let (mut app, _, _) = surface_app();
    let _ = app.update(select_for_export(surfaces::Orbital::Canonical(HOMO), true));
    app.xtb_irc_leave();
    app.tab.xtb.palette.irc_viewer = Default::default();
    assert!(app.xtb_irc_model().is_none());
    let source = app.orbital_export_source().unwrap();
    let Motion::Orbitals(panels) = source.motion else {
        panic!("Expected an orbital animation")
    };
    let path = &panels[0].path;
    let points: Vec<_> = path
        .geometry(path.animation.ts)
        .unwrap()
        .frame
        .positions_angstrom
        .iter()
        .map(|point| point.map(|v| v as f32))
        .collect();
    assert_eq!(
        path.animation.rotation,
        reshiki::models3d::initial_rotation(&points)
    );
    assert_eq!(path.animation.style, reshiki::models3d::Style::default());
}

#[test]
fn orbital_animation_keeps_the_camera_after_leaving_the_path_tab() {
    use crate::app::gif_export::Motion;

    let (mut app, _, _) = surface_app();
    let _ = app.update(select_for_export(surfaces::Orbital::Canonical(HOMO), true));
    app.xtb_irc_viewer_action(irc::viewer::Action::Turn(35., 20.));
    app.xtb_irc_viewer_action(irc::viewer::Action::Zoom(0.75));
    let view = app.xtb_irc_view().unwrap();
    app.xtb_irc_leave();
    assert!(app.xtb_irc_model().is_none());
    let source = app.orbital_export_source().unwrap();
    let Motion::Orbitals(panels) = source.motion else {
        panic!("Expected an orbital animation")
    };
    assert_eq!(panels[0].path.animation.rotation, view.rotation);
    assert_eq!(panels[0].path.animation.style, view.style);
    assert_eq!(source.zoom, view.zoom);
}

#[test]
fn orbital_animation_source_requires_a_selection_and_full_orbital_data() {
    let (mut app, _) = app_with_diagram();
    assert_eq!(
        app.orbital_export_source().err(),
        Some("Select one or more orbitals to export.")
    );
    let _ = app.update(select_for_export(surfaces::Orbital::Canonical(HOMO), true));
    assert_eq!(
        app.orbital_export_source().err(),
        Some("Orbital animations need full results. Compute path orbitals again.")
    );
}

#[test]
fn stored_xyz_animation_reach_uses_ball_and_stick_units_in_every_style() {
    use crate::app::gif_export::Motion;
    use reshiki::models3d::Style;

    let (mut app, _, _) = surface_app();
    let _ = app.update(select_for_export(surfaces::Orbital::Canonical(HOMO), true));
    for style in Style::ALL {
        app.xtb_set_path_style(style);
        let source = app.orbital_export_source().unwrap();
        let Motion::Orbitals(panels) = source.motion else {
            panic!("Expected an orbital animation")
        };
        let animation = &panels[0].path.animation;
        let expected_style = match style {
            Style::Wireframe | Style::Ellipsoids => Style::BallStick,
            style => style,
        };
        assert_eq!(animation.style, expected_style);
        let geometries = crate::app::xtb::ts::path_animation::geometries(&animation.path).unwrap();
        let standard = geometries
            .iter()
            .map(|geometry| {
                reshiki::graphics::path_animation::frame_reach(geometry, Style::BallStick).unwrap()
            })
            .fold(0., f32::max);
        assert!(
            (animation.reach - standard).abs() < 1e-5,
            "{style:?}: {} vs {standard}",
            animation.reach
        );
    }
}

#[test]
fn mesh_keys_include_the_sample_geometry_and_basis() {
    let (_, result, diagram) = surface_app();
    let path = irc::saved(&result).unwrap();
    let frame = path.orbital_frame(0).unwrap();
    let key = |d: &WalshDiagram, frame: &reshiki::qcdata::Frame| {
        surfaces::key(d, surfaces::Orbital::Canonical(HOMO), 0, 0.05, frame).unwrap()
    };
    let mut moved = frame.clone();
    for p in &mut moved.positions_angstrom {
        p[0] += 1.;
    }
    assert_ne!(key(&diagram, &frame), key(&diagram, &moved));
    let mut other = (*diagram).clone();
    other.frames[0].basis.as_mut().unwrap().shells[0].exponents_per_bohr2[0] *= 2.;
    assert_ne!(key(&diagram, &frame), key(&other, &frame));
}

#[test]
fn one_path_surface_builds_at_a_time_and_the_newest_selection_is_next() {
    let (mut app, result, diagram) = surface_app();
    let path = irc::saved(&result).unwrap();
    let iso = app.tab.xtb.orbitals.appearance().0;
    act(&mut app, Action::Select(Some(HOMO)));
    let first = sample_key(&diagram, path, HOMO, 0, iso);
    assert_eq!(
        app.tab.xtb.path_surfaces.path_surfaces_building(),
        Some(&first)
    );
    // Quick changes start no further threads while the first build runs.
    act(&mut app, Action::Select(Some(HOMO - 1)));
    act(&mut app, Action::Select(Some(HOMO - 2)));
    assert_eq!(
        app.tab.xtb.path_surfaces.path_surfaces_building(),
        Some(&first)
    );
    // When it finishes, the newest selection builds next; HOMO−1 is dropped.
    act(&mut app, Action::Surface(first, Err("superseded".into())));
    assert_eq!(
        app.tab.xtb.path_surfaces.path_surfaces_building(),
        Some(&sample_key(&diagram, path, HOMO - 2, 0, iso))
    );
}

#[tokio::test]
async fn pausing_playback_settles_to_the_full_detail_orbital() {
    let (mut app, _, _) = surface_app();
    act(&mut app, Action::Select(Some(HOMO)));
    if !app.xtb_irc_playing() {
        let _ = app.update(Message::Xtb(XtbAction::Ts(TsAction::PlayIrc)));
    }
    assert!(app.xtb_irc_playing());
    // A built mesh, so the playback model shows a surface.
    assert!(app.xtb_irc_model_mut().unwrap().turning);
    let task = app.update(Message::Xtb(XtbAction::Ts(TsAction::PlayIrc)));
    assert!(!app.xtb_irc_playing());
    drive(&mut app, task, |app| !app.tab.xtb.path_surfaces.settling()).await;
    assert!(!app.tab.xtb.path_surfaces.settling());
}

#[test]
fn copying_a_placed_diagram_keeps_its_path_result() {
    let (mut app, _) = app_with_diagram();
    act(&mut app, Action::Select(Some(HOMO)));
    place(&mut app);
    let whole = reshiki::science::for_figures(&app.tab.doc);
    assert_eq!(whole.results.len(), 1, "a copy of the whole drawing");
    let part = reshiki::editing::selection(&app.tab.doc, &app.tab.doc.all_ids());
    assert_eq!(part.science.results.len(), 1, "a copied selection");
    let (mut other, _) = app_with_diagram();
    let before = other.tab.doc.clone();
    reshiki::editing::append(
        &mut other.tab.doc,
        &part,
        reshiki::document::Point::new(0., 800.),
    );
    other.changed(before);
    let link = other
        .tab
        .doc
        .graphics
        .iter()
        .find_map(|g| g.orbital_path.as_deref())
        .unwrap();
    assert_ne!(link.attachment, 0);
    assert_eq!(link.attachment, other.tab.doc.science.results[1].attachment);
}

#[test]
fn mesh_completions_reach_their_own_tab_in_the_background() {
    let (mut app, result, diagram) = surface_app();
    let path = irc::saved(&result).unwrap();
    let iso = app.tab.xtb.orbitals.appearance().0;
    act(&mut app, Action::Select(Some(HOMO)));
    let key = sample_key(&diagram, path, HOMO, 0, iso);
    let origin = app.tab.id;
    app.add_tab();
    assert_ne!(app.tab.id, origin);
    let _ = app.update(Message::Tab(
        origin,
        Box::new(Action::Surface(key.clone(), Err("failed".into())).into()),
    ));
    let background = app.tabs.background.iter().find(|t| t.id == origin).unwrap();
    assert_ne!(
        background.xtb.path_surfaces.path_surfaces_building(),
        Some(&key)
    );
    assert!(background.xtb.path_surfaces.failed_keys().contains(&key));
    assert!(app.tab.xtb.path_surfaces.failed_keys().is_empty());
}

#[test]
fn inserting_a_drawing_with_a_placed_diagram_remaps_its_attachment() {
    let (mut source, _) = app_with_diagram();
    act(&mut source, Action::Select(Some(HOMO)));
    place(&mut source);
    let (mut app, _) = app_with_diagram();
    let before = app.tab.doc.clone();
    let ids = reshiki::editing::append(
        &mut app.tab.doc,
        &source.tab.doc,
        reshiki::document::Point::new(0., 800.),
    );
    assert!(!ids.is_empty());
    app.changed(before);
    let results = &app.tab.doc.science.results;
    assert_eq!(results.len(), 2);
    assert_ne!(results[0].attachment, results[1].attachment);
    let link = app
        .tab
        .doc
        .graphics
        .iter()
        .find_map(|g| g.orbital_path.as_deref())
        .unwrap();
    assert_eq!(link.attachment, results[1].attachment);
}

#[test]
fn tooltips_wrap_and_stay_inside_a_narrow_panel() {
    let text = "Possible avoided crossing · σ* C5–C6 → σ* C2–O3 ↔ σ* C1–C2 → σ* C4–C5 · ΔE 0.09 eV";
    let bounds = Size::new(288., 200.);
    let (size, lines) = tooltip_layout(text, bounds.width);
    assert!(lines.len() > 1 && size.width <= bounds.width - 4.);
    assert_eq!(lines.join(" "), text);
    for point in [
        Point::new(286., 10.),
        Point::new(2., 198.),
        Point::new(144., 100.),
    ] {
        let at = tooltip_origin(point, size, bounds, None);
        assert!(
            at.x >= 2. && at.x + size.width <= bounds.width - 2.,
            "{at:?}"
        );
        assert!(
            at.y >= 2. && at.y + size.height <= bounds.height - 2.,
            "{at:?}"
        );
    }
}

#[test]
fn plain_wheel_scrolls_the_panel_and_command_wheel_zooms() {
    let (app, result) = app_with_diagram();
    let c = chart(&app, &result);
    let size = Size::new(288., 200.);
    let at = Point::new(150., 100.);
    let wheel = mouse::Event::WheelScrolled {
        delta: mouse::ScrollDelta::Lines { x: 0., y: 1. },
    };
    let mut state = ChartState::default();
    assert!(event(&c, &mut state, size, wheel, at).is_none());
    for modifiers in [
        iced::keyboard::Modifiers::COMMAND,
        iced::keyboard::Modifiers::CTRL,
    ] {
        let mut state = ChartState::default();
        use iced::widget::canvas::Program;
        let _ = c.update(
            &mut state,
            &iced::Event::Keyboard(iced::keyboard::Event::ModifiersChanged(modifiers)),
            Rectangle::with_size(size),
            mouse::Cursor::Available(at),
        );
        assert!(matches!(
            diagram_action(event(&c, &mut state, size, wheel, at)),
            Some(Action::Range(Some(_)))
        ));
    }
}

/// The section in the default 320 pt inspector: 288 pt of content.
#[tokio::test]
#[ignore = "Opt-in renderer check: needs a graphics adapter; set RESHIKI_ORBITAL_EVIDENCE_DIR for a PNG"]
async fn the_section_fits_the_default_inspector() {
    use iced::advanced::widget::{Id, Operation, Tree};
    use iced::advanced::{Layout, Renderer as _, layout, renderer::Headless};
    let (mut app, result) = app_with_diagram();
    act(&mut app, Action::Select(Some(HOMO)));
    let width = 288.;
    let mut view: Element<'_, Message> = iced::widget::container(
        app.xtb_orbital_diagram(&result, Some(1), 200., true, false)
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
    assert!(!title.intersects(&find("Frontier")));
    assert!(find("PNG…").y < 70., "both header rows sit above the plot");
    for (text, bounds) in &texts.0 {
        assert!(bounds.x + bounds.width <= width + 0.5, "{text}: {bounds:?}");
    }
    if let Some(dir) = std::env::var_os("RESHIKI_ORBITAL_EVIDENCE_DIR") {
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
        let pixels = Headless::screenshot(&mut renderer, physical, 2., Color::WHITE);
        image::RgbaImage::from_raw(physical.width, physical.height, pixels)
            .unwrap()
            .save(std::path::Path::new(&dir).join("inspector-320.png"))
            .unwrap();
    }
}

#[test]
fn scan_uses_decreasing_angstroms_for_the_axis_and_midpoint() {
    let (_, result) = app_with_diagram();
    let mut path = irc::saved(&result).unwrap().clone();
    path.forming_distances_angstrom = vec![3.6, 2.4, 1.5];
    let mut d = diagram(&path.forming_distances_angstrom);
    d.symmetry = Some(
        serde_json::from_value(serde_json::json!({
            "mirrors":[],"expectations":"","samples":3,"unavailable":"No common mirror"
        }))
        .unwrap(),
    );
    path.orbitals.publish(Arc::new(d));
    let plot = Plot::new(&path).unwrap();
    assert_eq!(plot.span, (3.6, 1.5));
    assert_eq!(
        plot.axis_labels(),
        ["R · 3.60\u{a0}Å", "Forming distance (Å)", "P · 1.50\u{a0}Å"]
    );
    assert_eq!(plot.reference_label(), "Midpoint");
    let axes = Axes::new(Size::new(500., 200.), plot.span, (-10., 10.));
    assert!(axes.x(3.6) < axes.x(2.4) && axes.x(2.4) < axes.x(1.5));
}

#[test]
fn projected_product_axis_and_energy_use_the_same_endpoint_label() {
    let (_, result) = app_with_diagram();
    let mut result = (*result).clone();
    result.task = reshiki::qcdata::Task::FormingBondScan;
    let run = result
        .run
        .as_mut()
        .unwrap()
        .transition_state
        .as_mut()
        .unwrap();
    run.endpoint_energies_hartree = Some([-5., -5.01]);
    let path = run.irc.as_mut().unwrap();
    path.forming_distances_angstrom = vec![3.6, 2.4, 1.5];
    path.product_projection_angstrom = Some(0.1234);
    let mut d = diagram(&path.forming_distances_angstrom);
    d.symmetry = Some(
        serde_json::from_value(serde_json::json!({
            "mirrors":[], "expectations":"", "samples":3, "unavailable":"No common mirror"
        }))
        .unwrap(),
    );
    path.orbitals.publish(Arc::new(d));
    let plot = Plot::new(path).unwrap();
    assert_eq!(plot.axis_labels()[2], "P (symmetrized) · 1.50\u{a0}Å");
    let unit = crate::appearance::EnergyUnit::KcalPerMol;
    let rows = super::super::view::path_rows(&result, None, unit, None);
    assert!(rows.contains(&(
        "P (symmetrized) ΔE".into(),
        unit.format(-0.01 * reshiki::qcdata::KCAL_PER_HARTREE)
    )));
}

#[tokio::test]
async fn frontier_tracks_are_visible_before_the_full_list_and_light_rows_explain_why() {
    let (mut app, result, diagram) = surface_app();
    let _ = app.update(Message::Xtb(XtbAction::Palette(
        crate::app::xtb::palette::Action::View(crate::app::xtb::results::View::Path),
    )));
    let mut ui = crate::app::drawing_polish_qa::Ui::new(iced::Size::new(1120., 760.), false).await;
    let snap = ui.semantics(&app);
    assert!(
        snap.nodes
            .iter()
            .any(|n| n.id == format!("xtb-orbitals-export-canonical-{HOMO}"))
    );
    assert!(
        !snap
            .nodes
            .iter()
            .any(|n| n.id == "xtb-orbitals-export-canonical-0")
    );
    ui.activate(&mut app, "xtb-orbitals-more-tracks");
    assert!(
        ui.semantics(&app)
            .nodes
            .iter()
            .any(|n| n.id == "xtb-orbitals-export-canonical-0")
    );
    let _ = app.update(select_for_export(surfaces::Orbital::Canonical(HOMO), true));
    let path = irc::saved(&result).unwrap();
    path.orbitals.publish(Arc::new(diagram.light()));
    let snap = ui.semantics(&app);
    assert!(
        snap.nodes
            .iter()
            .any(|n| n.id == "xtb-orbitals-export-animation" && !n.enabled)
    );
    assert!(snap.nodes.iter().any(|n| n.checked == Some(true)
        && !n.enabled
        && n.name.contains("Compute path orbitals with full results")));
}

#[test]
fn exported_open_shell_tracks_carry_the_spin_channel_in_the_panel_label() {
    let (mut app, result, diagram) = surface_app();
    let mut diagram = (*diagram).clone();
    for frame in &mut diagram.frames {
        frame.channels.push(frame.channels[0].clone());
    }
    let path = irc::saved(&result).unwrap();
    path.orbitals.publish(Arc::new(diagram));
    let _ = app.update(select_for_export(surfaces::Orbital::Canonical(HOMO), true));
    let selected = app.xtb_orbital_export_selection(&result, path, &Plot::new(path).unwrap());
    assert!(selected[0].1.starts_with("α "));
}

#[test]
fn selecting_an_unrelated_canvas_molecule_keeps_the_original_result_ticks() {
    let (mut app, result, _) = surface_app();
    let chosen = surfaces::Orbital::Canonical(HOMO);
    let _ = app.update(select_for_export(chosen, true));
    let selected = app.tab.selected.clone();
    let other = app
        .tab
        .doc
        .add_atom("O", reshiki::document::Point::new(800., 0.));
    app.tab.selected = vec![other];
    assert!(app.xtb_shown_entry().is_none());
    let _ = app.xtb_path_orbitals_sync();
    app.tab.selected = selected;
    let _ = app.xtb_path_orbitals_sync();
    let path = irc::saved(&result).unwrap();
    assert_eq!(
        app.xtb_orbital_export_selection(&result, path, &Plot::new(path).unwrap())[0].0,
        chosen
    );
}
