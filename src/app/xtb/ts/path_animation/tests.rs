use super::*;
use crate::app::xtb::Action as XtbAction;
use crate::app::xtb::ts::orbital_diagram::tests::{
    HOMO, act, app_with_diagram, diagram, sample_key, with_coefficients,
};
use reshiki::graphics::GraphicKind;

fn place(app: &mut App) -> u64 {
    let _ = app.update(Action::Place.into());
    let g = app
        .tab
        .doc
        .graphics
        .iter()
        .find(|g| g.path_animation.is_some())
        .expect("placed path animation");
    g.id
}

fn shown_app() -> (App, Arc<CalcResult>) {
    let (mut app, _) = super::super::tests::irc_profile::finished();
    let _ = app.update(Message::Xtb(XtbAction::Palette(
        crate::app::xtb::palette::Action::Show,
    )));
    let result = app.tab.doc.science.results[0].result.clone();
    (app, result)
}

fn animation(app: &App, id: u64) -> PathAnimation {
    app.tab
        .doc
        .graphics
        .iter()
        .find(|g| g.id == id)
        .and_then(|g| g.path_animation.as_deref())
        .unwrap()
        .clone()
}

#[test]
fn place_animation_is_one_linked_object_and_one_undo_step() {
    let (mut app, result) = shown_app();
    let graphics = app.tab.doc.graphics.len();
    let view = app.xtb_irc_view().unwrap();
    let id = place(&mut app);
    assert_eq!(app.tab.doc.graphics.len(), graphics + 1);
    let a = animation(&app, id);
    let path = irc::saved(&result).unwrap();
    assert_eq!(a.link.result, reshiki::science::result_key(&result));
    assert_eq!(a.link.attachment, app.tab.doc.science.results[0].attachment);
    assert_eq!(
        (a.frames(), a.ts, a.still),
        (path.steps(), path.ts_index, StillFrame::Ts)
    );
    assert_eq!(
        a.still_geometry.frame.positions_angstrom,
        path.frame(path.ts_index).unwrap().positions_angstrom
    );
    // It starts as the Path tab's box shows the path, which matches the drawing.
    assert!(a.reach > 0.);
    assert_eq!(
        (a.rotation, a.style, a.card),
        (view.rotation, view.style, view.card)
    );
    assert_eq!(app.tab.selected, vec![id]);
    assert!(app.tab.doc.validate().is_ok());
    assert!(app.outdated_figures().is_empty());
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc.graphics.len(), graphics);
}

#[test]
fn outdated_after_the_molecule_changes() {
    let (mut app, _) = shown_app();
    let id = place(&mut app);
    let before = app.tab.doc.clone();
    let atom = app.tab.doc.reactions[0].reactants[0].atoms[0];
    app.tab.doc.atom_mut(atom).unwrap().charge += 1;
    app.changed(before);
    assert_eq!(app.outdated_figures(), vec![id]);
}

#[test]
fn playback_ticks_change_only_the_overlay() {
    let (mut app, _) = shown_app();
    let id = place(&mut app);
    let doc = app.tab.doc.clone();
    let revision = app.tab.revision;
    let _ = app.update(Action::Toggle(id).into());
    let view = app.path_animation_overlay().expect("playing overlay");
    assert!(view.playing && !view.ink.is_empty());
    let start = view.frame;
    assert_eq!(start, animation(&app, id).ts);
    let _ = app.update(Action::Tick.into());
    let next = app.path_animation_overlay().unwrap().frame;
    assert_ne!(next, start);
    assert_eq!(app.tab.doc, doc, "ticks never edit the drawing");
    assert_eq!(app.tab.revision, revision);
    // Scrubbing pauses at the chosen frame.
    let _ = app.update(Action::Seek(id, 0).into());
    let view = app.path_animation_overlay().unwrap();
    assert_eq!((view.frame, view.playing), (0, false));
    assert!(app.path_animation_readout(id).0.contains("frame 1 of 3"));
    // Deleting the object ends its session.
    app.tab.selected = vec![id];
    let _ = app.update(Message::Delete);
    assert!(app.path_animation_overlay().is_none());
}

#[test]
fn a_default_light_save_reopens_current_and_plays_from_its_own_frames() {
    let (mut app, _) = shown_app();
    let id = place(&mut app);
    let json = app.tab.doc.file_json().unwrap();
    app.tab.doc = reshiki::document::Document::from_native_file(&json).unwrap();
    let result = app.tab.doc.science.results[0].result.clone();
    assert!(
        !irc::saved(&result).unwrap().has_frames(),
        "the default save is light"
    );
    assert!(app.outdated_figures().is_empty(), "saving is not a change");
    let _ = app.update(Action::Toggle(id).into());
    let start = app.path_animation_overlay().expect("plays").frame;
    let _ = app.update(Action::Tick.into());
    assert_ne!(app.path_animation_overlay().unwrap().frame, start);
    assert!(app.path_animation_readout(id).1.unwrap().contains("ΔE"));
}

#[test]
fn an_outdated_object_stops_and_does_not_start() {
    let (mut app, _) = shown_app();
    let id = place(&mut app);
    let _ = app.update(Action::Toggle(id).into());
    assert!(app.path_animation_overlay().is_some());
    let before = app.tab.doc.clone();
    let atom = app.tab.doc.reactions[0].reactants[0].atoms[0];
    app.tab.doc.atom_mut(atom).unwrap().charge += 1;
    app.changed(before);
    let _ = app.update(Action::Tick.into());
    assert!(app.path_animation_overlay().is_none(), "the session ended");
    let _ = app.update(Action::Toggle(id).into());
    assert!(app.path_animation_overlay().is_none());
    assert_eq!(app.status, OUTDATED);
}

#[test]
fn the_live_frame_also_shows_over_the_irc_preview() {
    let (mut app, _) = super::super::tests::irc_profile::finished();
    let id = place(&mut app);
    let _ = app.update(Action::Toggle(id).into());
    // Back to the xTB panel's Path tab, where Animate IRC is.
    app.inspector_tab = crate::app::InspectorTab::Predict;
    let _ = app.update(Message::Xtb(XtbAction::Ts(super::super::Action::PlayIrc)));
    assert!(app.xtb_irc_preview().is_some(), "Animate IRC runs");
    assert!(
        std::ptr::eq(app.display_document(), &app.tab.doc),
        "Animate IRC plays in the Path tab's box, not in the drawing"
    );
    let frame = app.path_animation_overlay().expect("live frame").frame;
    let _ = app.update(Action::Tick.into());
    assert_ne!(app.path_animation_overlay().unwrap().frame, frame);
}

#[test]
fn arrow_keys_step_and_a_minimized_window_holds_the_timer() {
    let (mut app, _) = shown_app();
    let id = place(&mut app);
    let ts = animation(&app, id).ts;
    let _ = app.update(Action::Step(-1).into());
    assert_eq!(app.path_animation_frame(id), Some((ts - 1, false)));
    let _ = app.update(Action::Toggle(id).into());
    let _ = app.update(Action::Hidden(true).into());
    assert!(app.path_animation.as_ref().unwrap().hidden);
    let _ = app.update(Action::Hidden(false).into());
    assert!(!app.path_animation.as_ref().unwrap().hidden);
}

#[test]
fn an_orbital_chosen_with_a_cold_cache_is_kept_and_built_on_demand() {
    let (mut app, result) = app_with_diagram();
    let path = irc::saved(&result).unwrap();
    let mut d = diagram(&path.arc_lengths_sqrt_amu_bohr);
    with_coefficients(&mut d);
    path.orbitals.publish(Arc::new(d));
    let id = place(&mut app);
    let _ = app.update(Action::Edit(id, Edit::Orbital(Some(PathOrbital::Canonical(HOMO)))).into());
    let a = animation(&app, id);
    let iso = app.tab.xtb.orbitals.appearance().0;
    let key = sample_key(&path.orbitals.get().unwrap(), path, HOMO, a.ts, iso);
    assert_eq!(
        a.surface.as_ref().map(|f| f.orbital.result.as_str()),
        Some(key.as_str()),
        "the still names its mesh before it is built"
    );
    assert!(app.path_animation_orbital_note(&a).is_none());
    if reshiki::models3d::surface::draw::path_registered(&key).is_none() {
        assert_eq!(
            app.tab.xtb.path_surfaces.path_surfaces_building(),
            Some(&key),
            "the still's mesh builds without the Path tab"
        );
    }
    // A light save keeps no coefficients: the object says so.
    let json = app.tab.doc.file_json().unwrap();
    app.tab.doc = reshiki::document::Document::from_native_file(&json).unwrap();
    assert_eq!(
        app.path_animation_orbital_note(&animation(&app, id)),
        Some("Orbital needs full results")
    );
}

#[test]
fn a_full_save_keeps_the_still_frames_orbital() {
    let (mut app, _) = app_with_diagram();
    // Computed coordinates have more digits than the f32 a file keeps.
    let stored = Arc::make_mut(&mut app.tab.doc.science.results[0].result);
    let irc = stored
        .run
        .as_mut()
        .and_then(|run| run.transition_state.as_mut())
        .and_then(|search| search.irc.as_mut())
        .unwrap();
    // The saddle must stay the result's own frame; the others move.
    let width = irc.trajectory.numbers.len() * 3;
    let ts = irc.ts_index;
    for (i, v) in irc.trajectory.positions_angstrom.iter_mut().enumerate() {
        if i / width != ts {
            *v += 1e-9;
        }
    }
    let result = app.tab.doc.science.results[0].result.clone();
    let path = irc::saved(&result).unwrap();
    let mut d = diagram(&path.arc_lengths_sqrt_amu_bohr);
    with_coefficients(&mut d);
    path.orbitals.publish(Arc::new(d));
    let id = place(&mut app);
    let _ = app.update(Action::Edit(id, Edit::Still(StillFrame::Reactant)).into());
    let _ = app.update(Action::Edit(id, Edit::Orbital(Some(PathOrbital::Canonical(HOMO)))).into());
    let chosen = animation(&app, id).surface.expect("still orbital");
    app.tab.doc.science.results[0].keep_full = true;
    let json = app.tab.doc.file_json().unwrap();
    app.tab.doc = reshiki::document::Document::from_native_file(&json).unwrap();
    let a = animation(&app, id);
    assert_eq!(a.surface.as_ref(), Some(&chosen));
    let reopened = app.tab.doc.science.results[0].result.clone();
    let asked = App::xtb_path_figure(
        irc::saved(&reopened).unwrap(),
        PathOrbital::Canonical(HOMO),
        a.still_index(),
        app.path_animation_look(&a),
        false,
    );
    assert_eq!(
        asked.map(|f| f.orbital.result),
        Some(chosen.orbital.result),
        "the reopened path asks for the mesh the still names"
    );
}

#[test]
fn frames_that_differ_from_the_result_read_outdated() {
    let (mut app, _) = shown_app();
    let id = place(&mut app);
    assert!(app.outdated_figures().is_empty());
    // A copy whose kept frames are consistent with themselves but not with
    // the linked result, as from another calculation.
    let before = app.tab.doc.clone();
    let g = app
        .tab
        .doc
        .graphics
        .iter_mut()
        .find(|g| g.id == id)
        .unwrap();
    let a = g.path_animation.as_deref_mut().unwrap();
    a.path.positions = a.path.positions.iter().map(|v| v + 0.5).collect();
    a.source = a.path.fingerprint();
    a.still_geometry.frame = a.path.frame(a.still_index()).unwrap();
    assert!(app.tab.doc.validate().is_ok());
    app.changed(before);
    assert_eq!(app.outdated_figures(), vec![id]);
    let _ = app.update(Action::Toggle(id).into());
    assert!(app.path_animation_overlay().is_none());
}

#[test]
fn a_file_with_damaged_frames_opens_with_a_warning_and_does_not_play() {
    let (mut app, _) = shown_app();
    let id = place(&mut app);
    let mut json: serde_json::Value =
        serde_json::from_slice(&app.tab.doc.file_json().unwrap()).unwrap();
    let graphic = json["graphics"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|g| g["id"] == id)
        .unwrap();
    graphic["path_animation"]["source"] = "0".repeat(32).into();
    let bytes = serde_json::to_vec(&json).unwrap();
    let doc = reshiki::document::Document::from_native_file(&bytes).expect("the drawing opens");
    let status =
        crate::app::files::opened_results_status(std::path::Path::new("claisen.rsk"), &doc)
            .unwrap();
    assert!(
        status.contains("1 reaction animation had damaged frames and was kept as a still picture"),
        "{status}"
    );
    app.tab.doc = doc;
    assert!(animation(&app, id).still_only);
    assert!(
        app.outdated_figures().is_empty(),
        "a still picture has no veil"
    );
    app.tab.selected = vec![id];
    let menu = app.path_animation_menu().unwrap();
    assert_eq!((menu[0].0, menu[0].2), ("Play", false));
    let _ = app.update(Action::Toggle(id).into());
    assert!(app.path_animation_overlay().is_none());
    assert_eq!(app.status, NOT_LINKED);
}

#[test]
fn a_repaired_still_offers_and_draws_no_orbital() {
    let (mut app, result) = app_with_diagram();
    let path = irc::saved(&result).unwrap();
    let mut d = diagram(&path.arc_lengths_sqrt_amu_bohr);
    with_coefficients(&mut d);
    path.orbitals.publish(Arc::new(d));
    let id = place(&mut app);
    let _ = app.update(Action::Edit(id, Edit::Orbital(Some(PathOrbital::Canonical(HOMO)))).into());
    let placed = animation(&app, id);
    assert!(placed.orbital.is_some() && placed.surface.is_some());
    let mut json: serde_json::Value =
        serde_json::from_slice(&app.tab.doc.file_json().unwrap()).unwrap();
    let graphic = json["graphics"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|g| g["id"] == id)
        .unwrap();
    graphic["path_animation"]["source"] = "0".repeat(32).into();
    let bytes = serde_json::to_vec(&json).unwrap();
    app.tab.doc = reshiki::document::Document::from_native_file(&bytes).unwrap();
    let a = animation(&app, id);
    assert!(a.still_only);
    // The TS still keeps its place; no frame-0 orbital is drawn over it.
    assert_eq!((a.ts, a.still_index()), (placed.ts, placed.still_index()));
    assert_eq!((a.orbital, a.surface.as_ref()), (None, None));
    assert!(app.path_animation_orbitals(id).is_none(), "no selector");
    let _ = app.update(Action::Edit(id, Edit::Orbital(Some(PathOrbital::Canonical(HOMO)))).into());
    // With no orbital, the mesh builder has nothing to build for it.
    assert_eq!(animation(&app, id).orbital, None);
}

#[test]
fn turning_and_resetting_the_view_are_undoable_edits() {
    let (mut app, _) = shown_app();
    let id = place(&mut app);
    let opening = animation(&app, id).rotation;
    let turned = reshiki::models3d::turn(opening, 40., 10., false);
    let _ = app.update(Action::Edit(id, Edit::View(turned)).into());
    assert_eq!(animation(&app, id).rotation, turned);
    // Reset view turns it to the saddle's broadest side.
    let _ = app.update(Action::Edit(id, Edit::ResetView).into());
    let a = animation(&app, id);
    assert_eq!(a.rotation, opening_view(&a.still_geometry));
    let _ = app.update(Message::Undo);
    assert_eq!(animation(&app, id).rotation, turned);
}

#[test]
fn still_frame_is_what_export_and_save_show() {
    let (mut app, result) = shown_app();
    let id = place(&mut app);
    let path = irc::saved(&result).unwrap();
    let _ = app.update(Action::Edit(id, Edit::Still(StillFrame::Reactant)).into());
    let a = animation(&app, id);
    assert_eq!(a.still, StillFrame::Reactant);
    assert_eq!(
        a.still_geometry.frame.positions_angstrom,
        path.frame(0).unwrap().positions_angstrom
    );
    // The scene draws the still frame as 3D balls inside the object, apart
    // from the reaction's own 3D model.
    let g = app.tab.doc.graphics.iter().find(|g| g.id == id).unwrap();
    let (lo, hi) = g.frame_box();
    let inside = reshiki::scene::primitives(&app.tab.doc)
        .into_iter()
        .filter(|p| {
            matches!(p, Primitive::Sphere { center: c, .. }
                if c.x > lo.x && c.x < hi.x && c.y > lo.y && c.y < hi.y)
        })
        .count();
    assert_eq!(inside, a.still_geometry.frame.numbers.len());
    // A playing frame never reaches export.
    let still = reshiki::export::drawing(&app.tab.doc, "svg").unwrap();
    let _ = app.update(Action::Toggle(id).into());
    let _ = app.update(Action::Tick.into());
    assert_eq!(
        reshiki::export::drawing(&app.tab.doc, "svg").unwrap(),
        still
    );
    // CDXML carries the still frame as a picture.
    let cdxml = reshiki::exchange::drawing::write(&app.tab.doc, Default::default()).unwrap();
    assert!(
        cdxml.contains("<embeddedobject") || cdxml.contains("PNG"),
        "{cdxml}"
    );
    // Native save and reopen keep the object.
    let reopened =
        reshiki::document::Document::from_native_file(&app.tab.doc.file_json().unwrap()).unwrap();
    let saved = reopened.graphics.iter().find(|g| g.id == id).unwrap();
    assert_eq!(saved.kind, GraphicKind::PathAnimation);
    assert_eq!(saved.path_animation.as_deref(), Some(&a));
    assert_eq!(
        app.tab.doc.file_version(),
        reshiki::document::PATH_ANIMATIONS
    );
}

#[test]
fn clicking_a_diagram_line_shows_it_on_the_path_animation() {
    let (mut app, _) = app_with_diagram();
    let id = place(&mut app);
    app.tab.selected.clear();
    act(
        &mut app,
        crate::app::xtb::ts::orbital_diagram::Action::Select(Some(HOMO)),
    );
    assert_eq!(
        animation(&app, id).orbital,
        Some(PathOrbital::Canonical(HOMO))
    );
    let _ = app.update(Action::Edit(id, Edit::Orbital(None)).into());
    assert_eq!(animation(&app, id).orbital, None);
}

/// Headless canvas renders of a path animation of the real GFN2-xTB Claisen
/// IRC below the drawn reaction: still TS with its bar, a playing frame, a
/// turned view, another style, and the exported PNG (still frame, no bar).
#[tokio::test]
#[ignore = "Opt-in evidence renders; set RESHIKI_PATH_ANIMATION_EVIDENCE"]
async fn manual_path_animation_evidence() {
    use crate::canvas::{Camera, MoleculeCanvas, PathAnimationView, PreviewStyles};
    use iced::advanced::{Renderer as _, graphics::geometry::Renderer as _, renderer::Headless};
    use iced::{Rectangle, Renderer, Size, Theme, mouse, widget::canvas::Program};
    let directory = std::path::PathBuf::from(
        std::env::var_os("RESHIKI_PATH_ANIMATION_EVIDENCE")
            .expect("RESHIKI_PATH_ANIMATION_EVIDENCE"),
    );
    std::fs::create_dir_all(&directory).unwrap();
    let path = crate::app::xtb::ts::orbital_diagram::evidence::claisen();
    let link = OrbitalPathLink {
        result: "claisen".into(),
        attachment: 1,
    };
    let kept = path_frames(&path, None).unwrap();
    let frames = geometries(&kept).unwrap();
    let ts = path.ts_index;
    let reach = frames
        .iter()
        .filter_map(|g| reshiki::graphics::path_animation::frame_reach(g, Style::default()))
        .fold(0., f32::max);
    let still = frames[ts].clone();
    let animation = PathAnimation {
        link,
        source: kept.fingerprint(),
        path: kept,
        ts,
        ends: path.reached,
        reach,
        still: StillFrame::Ts,
        rotation: opening_view(&still),
        still_geometry: still,
        style: Style::default(),
        orbital: None,
        orbital_label: String::new(),
        surface: None,
        panels: vec![],
        include_structure: false,
        show_labels: true,
        card: true,
        turn: false,
        still_only: false,
        repaired: false,
    };
    let mut doc = reshiki::document::Document::default();
    let bond = doc.drawing_style.bond_length_world;
    let (width, height) = (SIZE.0 * bond, SIZE.1 * bond);
    let center = Point::new(0., 0.);
    let id = doc.next_id();
    doc.graphics.push(Graphic::path_animation(
        id, center, width, height, animation,
    ));
    let mut renderer = <Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .expect("Headless renderer");
    let size = Size::new(840_u32, 680);
    let bounds = Rectangle::with_size(Size::new(size.width as f32 / 2., size.height as f32 / 2.));
    let graphic_style = reshiki::graphics::GraphicStyle::default();
    let arrow_style = reshiki::arrows::ArrowStyle::default();
    let (all_lo, all_hi) = reshiki::scene::selection_bounds(&doc, &doc.all_ids()).unwrap();
    let camera = Camera {
        center: all_lo.lerp(all_hi, 0.5),
        zoom: ((bounds.width - 60.) / (all_hi.x - all_lo.x))
            .min((bounds.height - 60.) / (all_hi.y - all_lo.y)),
    };
    let mut render =
        |doc: &reshiki::document::Document, view: Option<PathAnimationView<'_>>, name: &str| {
            let selected = [id];
            let mut canvas = MoleculeCanvas::preview(
                doc,
                &selected,
                camera,
                PreviewStyles {
                    bond_drawing: Default::default(),
                    chain_drawing: Default::default(),
                    arrow_preset: Default::default(),
                    arrow_style: &arrow_style,
                    orbital_phase: Default::default(),
                    graphic_style: &graphic_style,
                    bracket_sides: reshiki::graphics::BracketSides::Both,
                },
            );
            canvas.tool = crate::canvas::Tool::Select;
            canvas.graphics.path_animation = view;
            renderer.reset(bounds);
            for layer in canvas.draw(
                &Default::default(),
                &renderer,
                &Theme::Light,
                bounds,
                mouse::Cursor::Unavailable,
            ) {
                // Each canvas layer is its own renderer layer, as the canvas widget draws it.
                renderer.with_layer(bounds, |renderer| renderer.draw_geometry(layer));
            }
            let pixels = Headless::screenshot(&mut renderer, size, 2., iced::Color::WHITE);
            image::RgbaImage::from_raw(size.width, size.height, pixels)
                .unwrap()
                .save(directory.join(name))
                .unwrap();
        };
    render(&doc, None, "1-placed-ts-still.png");
    let g = doc.graphics.iter().find(|g| g.id == id).unwrap().clone();
    let a = g.path_animation.as_deref().unwrap().clone();
    let frame = ts / 3;
    let ink = frame_primitives(&g, &a, &frames[frame], a.rotation, None, true, &doc);
    render(
        &doc,
        Some(PathAnimationView {
            id,
            ink: &ink,
            geometry: &frames[frame],
            surface: None,
            panel_surfaces: &[],
            frame,
            playing: true,
        }),
        "2-playing-toward-reactant.png",
    );
    let mut turned = doc.clone();
    if let Some(a) = turned
        .graphics
        .iter_mut()
        .find(|g| g.id == id)
        .and_then(|g| g.path_animation.as_deref_mut())
    {
        a.rotation = reshiki::models3d::turn(a.rotation, 140., -40., false);
    }
    render(&turned, None, "3-turned-by-drag.png");
    let mut stick = turned.clone();
    if let Some(a) = stick
        .graphics
        .iter_mut()
        .find(|g| g.id == id)
        .and_then(|g| g.path_animation.as_deref_mut())
    {
        a.style = Style::Stick;
        a.card = false;
    }
    render(&stick, None, "4-stick-no-background.png");
    std::fs::write(
        directory.join("5-export-still.png"),
        reshiki::export::drawing(&doc, "png").unwrap(),
    )
    .unwrap();
    std::fs::write(
        directory.join("path-animation.rsk"),
        doc.file_json().unwrap(),
    )
    .unwrap();
}

/// One live slot paints in the canvas scene: starting a path animation ends a
/// playing energy-profile animation, and starting the profile ends the path's.
#[test]
fn a_path_and_a_profile_animation_never_play_at_once() {
    use crate::app::profile_animation::Action as Profile;
    let (mut app, _) = shown_app();
    let path = place(&mut app);
    let (doc, profile) = crate::app::profile_animation::tests::claisen();
    let mut g = doc
        .graphics
        .iter()
        .find(|g| g.id == profile)
        .unwrap()
        .clone();
    g.id = app.tab.doc.next_id();
    let profile = g.id;
    let before = app.tab.doc.clone();
    app.tab.doc.graphics.push(g);
    app.changed(before);
    let play_profile = |app: &mut App| {
        app.set_selection(vec![profile]);
        let _ = app.update(Message::ProfileAnimation(Profile::Toggle));
        crate::app::profile_animation::tests::finish_hold(app);
    };
    play_profile(&mut app);
    assert!(app.profile_animation_overlay().is_some());
    let _ = app.update(Action::Toggle(path).into());
    assert!(app.path_animation_overlay().is_some());
    assert!(
        app.profile_animation_overlay().is_none(),
        "the path ends the profile's playback"
    );
    play_profile(&mut app);
    assert!(app.profile_animation_overlay().is_some());
    assert!(
        app.path_animation_overlay().is_none(),
        "the profile ends the path's playback"
    );
}

#[tokio::test]
async fn placed_path_play_exposes_the_frame_details_to_assistive_technology() {
    use crate::app::{InspectorTab, drawing_polish_qa::Ui};
    let (mut app, _) = shown_app();
    let id = place(&mut app);
    let _ = app.update(Message::Inspector(InspectorTab::Properties));
    let mut ui = Ui::new(iced::Size::new(1024., 700.), false).await;
    let nodes = ui.semantics(&app).nodes;
    let play = nodes
        .iter()
        .find(|node| node.id == "path-animation-play")
        .unwrap();
    let (summary, detail) = app.path_animation_readout(id);
    assert_eq!(
        play.value.as_deref(),
        Some(format!("{summary}. {}", detail.unwrap()).as_str())
    );
}

#[test]
fn multi_orbital_view_modes_include_structure_labels_and_export_parity() {
    use crate::app::gif_export::Motion;
    let (mut app, result) = app_with_diagram();
    let path = irc::saved(&result).unwrap();
    let mut d = diagram(&path.arc_lengths_sqrt_amu_bohr);
    with_coefficients(&mut d);
    path.orbitals.publish(Arc::new(d));
    let id = place(&mut app);
    let initial = animation(&app, id);
    assert!(!initial.is_multi_orbital());
    assert!(initial.show_labels);

    // Switch to Multi MO: seeds HOMO + LUMO synced panels.
    let _ = app.update(Action::Edit(id, Edit::ViewMode(ViewMode::Multi)).into());
    let multi = animation(&app, id);
    assert!(multi.is_multi_orbital());
    assert!(multi.panels.len() >= 2, "expected frontier orbitals seeded");
    assert!(multi.orbital.is_none());
    assert!(!multi.include_structure);
    let panel_count = multi.panels.len();

    // Include structure alongside the orbitals.
    let _ = app.update(Action::Edit(id, Edit::IncludeStructure(true)).into());
    let with_struct = animation(&app, id);
    assert!(with_struct.include_structure);
    assert_eq!(with_struct.cell_count(), panel_count + 1);

    // Export of a placed multi-orbital animation preserves Structure + orbitals + labels.
    let source = app.placed_export_source(id).expect("multi export source");
    match &source.motion {
        Motion::Orbitals(panels) => {
            assert_eq!(panels.len(), panel_count + 1);
            assert_eq!(panels[0].label, "Structure");
            assert!(panels[0].path.animation.orbital.is_none());
            assert!(panels[1].path.animation.orbital.is_some());
            assert!(!panels[1].label.is_empty());
        }
        _ => panic!("expected Motion::Orbitals for multi-orbital path animation"),
    }

    // Hide labels and verify export reflects show_labels = false.
    let _ = app.update(Action::Edit(id, Edit::ShowLabels(false)).into());
    assert!(!animation(&app, id).show_labels);
    let source_hidden = app.placed_export_source(id).expect("hidden labels export");
    if let Motion::Orbitals(panels) = &source_hidden.motion {
        assert!(panels.iter().all(|p| p.label.is_empty()));
    } else {
        panic!("expected Motion::Orbitals");
    }

    // Switch back to Single MO and then Structure-only.
    let _ = app.update(Action::Edit(id, Edit::ViewMode(ViewMode::Single)).into());
    let single = animation(&app, id);
    assert!(!single.is_multi_orbital());
    assert!(single.orbital.is_some());
    assert!(!single.orbital_label.is_empty());

    let _ = app.update(Action::Edit(id, Edit::ViewMode(ViewMode::Structure)).into());
    let plain = animation(&app, id);
    assert!(!plain.is_multi_orbital());
    assert!(plain.orbital.is_none());
    assert!(!plain.include_structure);
}

#[test]
fn copied_stills_share_one_slot_per_mesh_before_the_window_is_capped() {
    let (_, result) = app_with_diagram();
    let path = irc::saved(&result).unwrap();
    let mut d = diagram(&path.arc_lengths_sqrt_amu_bohr);
    with_coefficients(&mut d);
    path.orbitals.publish(Arc::new(d));
    let plot = super::super::orbital_diagram::Plot::new(path).unwrap();
    let still = |track, iso| MeshSource {
        result: result.clone(),
        plot: plot.clone(),
        orbitals: vec![PathOrbital::Canonical(track)],
        iso,
        still: 1,
        nearby: vec![],
    };
    let sources = [
        still(HOMO, 0.05),
        still(HOMO, 0.05),
        still(HOMO, 0.05),
        still(HOMO + 1, 0.05),
        still(HOMO, 0.08),
        still(HOMO - 1, 0.05),
    ];
    let wanted: Vec<_> = mesh_window(&sources, 3)
        .map(|request| (request.orbital, request.iso))
        .collect();
    assert_eq!(
        wanted,
        [
            (PathOrbital::Canonical(HOMO), 0.05),
            (PathOrbital::Canonical(HOMO + 1), 0.05),
            (PathOrbital::Canonical(HOMO), 0.08),
        ]
    );
}

#[test]
fn multi_orbital_prefetch_settles_and_follows_the_scrubbed_frame() {
    use reshiki::models3d::surface::draw::PATH_LIMIT;
    use reshiki::qcdata::walsh::MAX_SAMPLES;
    use std::collections::HashSet;

    let (app, result) = app_with_diagram();
    let path = irc::saved(&result).unwrap();
    let mut plot = super::super::orbital_diagram::Plot::new(path).unwrap();
    // Give every sample a distinct mesh key using the same three test geometries.
    let mut d = diagram(&path.arc_lengths_sqrt_amu_bohr);
    with_coefficients(&mut d);
    d.frames = d.frames.iter().cycle().take(MAX_SAMPLES).cloned().collect();
    for (k, frame) in d.frames.iter_mut().enumerate() {
        frame.basis.as_mut().unwrap().shells[0].exponents_per_bohr2[0] += k as f64;
    }
    for track in &mut d.tracks {
        track.levels.resize(MAX_SAMPLES, track.levels[0]);
    }
    plot.diagram = Arc::new(d);
    let orbitals = [HOMO - 1, HOMO, HOMO + 1].map(PathOrbital::Canonical);
    let mut sources = [
        MeshSource {
            result: result.clone(),
            plot: plot.clone(),
            orbitals: vec![PathOrbital::Canonical(0)],
            iso: 0.05,
            still: 2,
            nearby: vec![],
        },
        MeshSource {
            result,
            plot,
            orbitals: orbitals.to_vec(),
            iso: 0.05,
            still: MAX_SAMPLES / 2,
            nearby: (0..MAX_SAMPLES).collect(),
        },
    ];
    assert!(MAX_SAMPLES * orbitals.len() > PATH_LIMIT);
    let window = |sources: &[MeshSource], capacity| {
        mesh_window(sources, capacity)
            .map(|request| (request.sample, request.orbital))
            .collect::<Vec<_>>()
    };
    for capacity in [PATH_LIMIT, PATH_LIMIT - MAX_SAMPLES] {
        let wanted = window(&sources, capacity);
        assert_eq!(wanted.len(), capacity);
        assert_eq!(&wanted[..3], &orbitals.map(|o| (0, o)));
        assert_eq!(wanted[3], (2, PathOrbital::Canonical(0)));
        assert_eq!(&wanted[4..7], &orbitals.map(|o| (MAX_SAMPLES / 2, o)));
        let cached: HashSet<_> = wanted.into_iter().collect();
        assert_eq!(cached.len(), capacity);
        assert!(
            window(&sources, capacity)
                .iter()
                .all(|key| cached.contains(key))
        );
        assert!(!cached.contains(&(MAX_SAMPLES - 1, orbitals[0])));
    }
    sources[1].nearby.reverse();
    assert_eq!(
        &window(&sources, PATH_LIMIT)[..3],
        &orbitals.map(|o| (MAX_SAMPLES - 1, o))
    );

    // A paused session settles, but seeking again must invalidate the idle check.
    let mut app = app;
    let id = place(&mut app);
    let _ = app.update(Action::Seek(id, 0).into());
    assert_eq!(
        app.tab.xtb.path_surfaces.placed.as_ref().unwrap().session,
        Some((id, 0))
    );
    let _ = app.update(Action::Seek(id, 2).into());
    assert_eq!(
        app.tab.xtb.path_surfaces.placed.as_ref().unwrap().session,
        Some((id, 2))
    );
}
