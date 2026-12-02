use super::*;
use crate::app::xtb::Action as XtbAction;
use reshiki::qcdata::HARTREE_TO_EV;
use reshiki::qcdata::walsh::{
    AtomPopulation, Crossing, OrbitalCache, OrbitalCharacter, OrbitalFrame, OrbitalLabel,
    PairPopulation, Spectrum,
};

const LEVELS: usize = 12;
const HOMO: usize = 5;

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
pub(super) fn diagram(coordinates: &[f64]) -> WalshDiagram {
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

fn app_with_diagram() -> (App, Arc<CalcResult>) {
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

fn act(app: &mut App, action: Action) {
    let _ = app.update(send(action));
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
    };
    assert_eq!(path_plot.track_name(HOMO), "π C1=C2 → σ C1–C6");
    assert_eq!(
        path_plot.describe(HOMO),
        "π C1=C2 → σ C1–C6 · occupied · moves 3.0 eV · 71% on reacting atoms"
    );
    assert_eq!(path_plot.track_name(HOMO + 1), "LUMO");
    assert_eq!(path_plot.track_name(HOMO - 2), "HOMO−2");
    assert_eq!(path_plot.occupancy_word(HOMO + 1), "empty");
    assert_eq!(
        path_plot.crossing_text(0),
        "Avoided crossing · π C1=C2 → σ C1–C6 ↔ LUMO · ΔE 0.80 eV"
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
        hover.starts_with("Avoided crossing") && hover.contains("ΔE 0.80 eV"),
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
    act(&mut app, Action::Pin);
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
        "0123456789abcdef".into(),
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
