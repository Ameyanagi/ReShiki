use super::*;
use crate::app::studio3d::{Action, Studio, handle_studio_local_action, structure::Preset, view};
use iced::widget::canvas::Program;

fn send(
    studio: &mut Studio,
    state: &mut ViewportState,
    bounds: Rectangle,
    position: Point,
    event: iced::Event,
) {
    let viewport = view::viewport(studio, CanvasTheme::Light, ColorTheme::default());
    if let Some(action) = viewport.update(state, &event, bounds, mouse::Cursor::Available(position))
        && let Some(message) = action.into_inner().0
    {
        handle_studio_local_action(studio, Action::Viewport(message));
    }
}

#[test]
fn fit_keeps_atom_edges_and_group_previews_clear_of_the_display_controls() {
    // A cage-sized chain puts both end atoms exactly on the fit boundary.
    let mut chain = Structure::empty();
    for i in 0_usize..6 {
        chain.add_atom("C", [0., i as f64 * 1.42 - 3.55, 0.], i.checked_sub(1));
    }
    let mut studio = Studio::new(None, chain, None, None, [1; 3]);
    studio.camera.rotation = [1., 0., 0., 0.];
    studio.camera.perspective = 0.;
    for (width, top) in [(440., 112.), (596., 88.), (1212., 48.)] {
        let size = Size::new(width, 480.);
        let bounds = Rectangle::with_size(size);
        studio.viewport_size = size;
        studio.camera.pan = [0., -50.];
        studio.camera.zoom = 2.;
        handle_studio_local_action(&mut studio, Action::FitCamera);
        let mut vp = view::viewport(&studio, CanvasTheme::Light, ColorTheme::default());
        let state = ViewportState::default();
        let p = vp.projection(&state, bounds, false).unwrap();
        let (_, radius, _) = p.sites[0];
        assert!((p.sites[5].0.y - radius - top).abs() < 0.01);
        assert!((p.sites[0].0.y + radius - (size.height - 48.)).abs() < 0.01);
        let preview = [[0., 18., 0.]];
        vp.camera = vp.fit_preview(size, &preview);
        let p = vp.projection(&state, bounds, false).unwrap();
        assert!(p.project_world(preview[0]).0.y >= top + 15.);
        for (center, r, _) in p.sites {
            assert!(center.y - r >= top && center.y + r <= size.height - 48.);
        }
    }
}

#[test]
fn compact_slab_fit_keeps_the_repeated_cell_between_the_controls() {
    let repeat = [3, 2, 1];
    let mut studio = Studio::new(
        None,
        Structure::preset(Preset::Pt111Slab),
        None,
        None,
        repeat,
    );
    let cell = studio.structure.cell.unwrap();
    // Pt(111) side elevation along a, with the surface normal up.
    studio.camera.rotation = [0.5, -0.5, -0.5, -0.5];
    let size = Size::new(380., 320.);
    studio.viewport_size = size;
    handle_studio_local_action(&mut studio, Action::FitCamera);
    let vp = view::viewport(&studio, CanvasTheme::Light, ColorTheme::default());
    let p = vp
        .projection(&ViewportState::default(), Rectangle::with_size(size), false)
        .unwrap();
    let area = fit_area(size);
    for &(center, radius, _) in &p.sites {
        assert!(center.y - radius >= area.y && center.y + radius <= area.y + area.height);
    }
    for a in [0., 3.] {
        for b in [0., 2.] {
            for c in [0., 1.] {
                let corner = p.project_world(cell.cartesian([a, b, c])).0;
                assert!(area.contains(corner), "{corner:?} outside {area:?}");
            }
        }
    }
}

#[test]
fn drawing_picks_reveal_hidden_hydrogens_only_when_selected() {
    use crate::app::App;
    use reshiki::document::Point as World;
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let drawing = app.tab.id;
    let carbon = app.tab.doc.add_atom("C", World::default());
    let oxygen = app.tab.doc.add_atom("O", World::new(42., 0.));
    let hydrogen = app.tab.doc.add_atom("H", World::new(84., 0.));
    app.tab.doc.add_bond(carbon, oxygen, 1, "plain");
    app.tab.doc.add_bond(oxygen, hydrogen, 1, "plain");
    app.set_selection(vec![carbon]);
    let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
    let linked = app.tab.id;
    let _ = app.studio3d_action(Action::ToggleHydrogens);
    for ids in [vec![oxygen], vec![hydrogen], vec![oxygen, hydrogen]] {
        app.select_tab(app.tab_index(drawing).unwrap());
        app.set_selection(ids.clone());
        let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
        assert_eq!(app.tab.id, linked);
        let studio = app.tab.studio3d.as_ref().unwrap();
        assert_eq!(studio.selection.len(), ids.len());
        let vp = view::viewport(studio, CanvasTheme::Light, ColorTheme::default());
        let projection = vp
            .projection(
                &ViewportState::default(),
                Rectangle::with_size(studio.viewport_size),
                false,
            )
            .unwrap();
        for (&index, id) in studio.selection.iter().zip(&ids) {
            assert_eq!(studio.structure.atoms[index].source, Some(*id));
            assert!(
                projection.scene.geometry.sites[index].visible,
                "Invisible pick {id}"
            );
        }
        assert_eq!(studio.show_hydrogens, ids.contains(&hydrogen));
        if studio.show_hydrogens {
            let _ = app.studio3d_action(Action::ToggleHydrogens);
        }
    }
}

#[test]
fn reopening_a_picked_drawing_atom_reveals_it_without_resetting_the_camera() {
    use crate::app::App;
    use reshiki::document::Point as World;
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let drawing = app.tab.id;
    let c = app.tab.doc.add_atom("C", World::default());
    let o = app.tab.doc.add_atom("O", World::new(42., 0.));
    app.tab.doc.add_bond(c, o, 1, "plain");
    app.set_selection(vec![c]);
    let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
    let linked = app.tab.id;
    let studio = app.tab.studio3d.as_mut().unwrap();
    let size = Size::new(580., 410.);
    studio.viewport_size = size;
    studio.camera.pan = [1500., -1400.];
    studio.camera.zoom = 2.5;
    let original = studio.camera;
    let mut previous = None;
    for _ in 0..2 {
        app.select_tab(app.tab_index(drawing).unwrap());
        app.set_selection(vec![o]);
        let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
        assert_eq!(app.tab.id, linked);
        let studio = app.tab.studio3d.as_ref().unwrap();
        let vp = view::viewport(studio, CanvasTheme::Light, ColorTheme::default());
        let projection = vp
            .projection(&ViewportState::default(), Rectangle::with_size(size), false)
            .unwrap();
        let (point, _, _) = projection.atom_screen(studio.selection[0]).unwrap();
        assert!(fit_area(size).contains(point), "oxygen at {point:?}");
        assert_eq!(studio.camera.zoom, original.zoom);
        assert_eq!(studio.camera.rotation, original.rotation);
        if let Some(camera) = previous {
            assert_eq!(studio.camera, camera);
        }
        previous = Some(studio.camera);
    }
}

#[test]
fn scrolling_keeps_the_target_under_the_pointer_in_a_panned_view() {
    for (preset, repeat, size) in [
        (Preset::Caffeine, [1; 3], Size::new(940., 730.)),
        (Preset::Caffeine, [1; 3], Size::new(596., 480.)),
        (Preset::Pt111Slab, [3, 3, 1], Size::new(420., 290.)),
        (Preset::Pt111Slab, [3, 3, 1], Size::new(440., 200.)),
        (Preset::Pt111Slab, [3, 3, 1], Size::new(1600., 1200.)),
    ] {
        let bounds = Rectangle::new(Point::new(89., 43.), size);
        let mut studio = Studio::new(None, Structure::preset(preset), None, None, repeat);
        studio.camera.pan = [16., -29.];
        let mut state = ViewportState::default();
        let position = bounds.center() + iced::Vector::new(-51., 38.);
        let local = position - iced::Vector::new(bounds.x, bounds.y);
        let project = |studio: &Studio, state: &ViewportState| {
            view::viewport(studio, CanvasTheme::Light, ColorTheme::default())
                .projection(state, bounds, false)
                .unwrap()
        };
        let target = project(&studio, &state).unproject_to_depth(local, 0.5);
        for (delta, limit) in [
            (mouse::ScrollDelta::Pixels { x: 0., y: 80. }, 16.),
            (mouse::ScrollDelta::Lines { x: 0., y: -3. }, 0.25),
        ] {
            for _ in 0..18 {
                send(
                    &mut studio,
                    &mut state,
                    bounds,
                    position,
                    iced::Event::Mouse(mouse::Event::WheelScrolled { delta }),
                );
                let actual = project(&studio, &state).project_world(target).0;
                assert!(
                    local.distance(actual) < 0.01,
                    "{preset:?} at {}: {local:?} became {actual:?}",
                    studio.camera.zoom
                );
            }
            assert_eq!(studio.camera.zoom, limit);
        }
        assert!(!studio.can_undo());
    }
}

#[test]
fn pan_tracks_motion_outside_the_panel_and_ignores_another_button() {
    let mut studio = Studio::new(None, Structure::preset(Preset::Ethanol), None, None, [1; 3]);
    studio.hover = Some(0);
    let mut state = ViewportState::default();
    let bounds = Rectangle::new(Point::new(89., 43.), Size::new(640., 490.));
    let start = Point::new(bounds.x + 6., bounds.center_y());
    let end = start + iced::Vector::new(-35., 12.);
    for (pos, event) in [
        (start, mouse::Event::ButtonPressed(mouse::Button::Middle)),
        (start, mouse::Event::ButtonPressed(mouse::Button::Left)),
        (start, mouse::Event::ButtonReleased(mouse::Button::Left)),
        (end, mouse::Event::CursorMoved { position: end }),
        (end, mouse::Event::ButtonReleased(mouse::Button::Middle)),
    ] {
        send(
            &mut studio,
            &mut state,
            bounds,
            pos,
            iced::Event::Mouse(event),
        );
    }
    assert_eq!(studio.camera.pan, [-35., 12.]);
    assert_eq!(studio.hover, None);
    assert!(state.drag.is_none() && state.cursor_pos.is_none());
    assert!(studio.selection.is_empty());
}

#[test]
fn releasing_a_move_click_keeps_the_picked_atom_and_its_inspector_fields() {
    let mut structure = Structure::empty();
    structure.add_atom("C", [0.; 3], None);
    structure.add_atom("C", [1.5, 0., 0.], Some(0));
    structure.atoms[1].isotope = Some(13);
    let mut studio = Studio::new(None, structure, None, None, [1; 3]);
    studio.tool = Tool::Move;
    studio.select_atom(0);
    let original = studio.structure.clone();
    let mut state = ViewportState::default();
    let bounds = Rectangle::with_size(Size::new(640., 490.));
    let point = view::viewport(&studio, CanvasTheme::Light, ColorTheme::default())
        .projection(&state, bounds, false)
        .unwrap()
        .atom_screen(1)
        .unwrap()
        .0;
    for event in [
        mouse::Event::ButtonPressed(mouse::Button::Left),
        mouse::Event::ButtonReleased(mouse::Button::Left),
    ] {
        send(
            &mut studio,
            &mut state,
            bounds,
            point,
            iced::Event::Mouse(event),
        );
        assert_eq!(studio.selection, [1]);
        assert_eq!(studio.atom_isotope_input, "13");
    }
    assert!(state.drag.is_none() && studio.dragging_snapshot.is_none());
    assert_eq!(studio.structure, original);
    assert!(!studio.can_undo() && !studio.can_redo());
}

#[test]
fn losing_focus_commits_the_move_once_and_forgets_the_drag() {
    let mut studio = Studio::new(None, Structure::preset(Preset::Ethanol), None, None, [1; 3]);
    studio.tool = Tool::Move;
    let original = studio.structure.clone();
    let mut state = ViewportState::default();
    let bounds = Rectangle::with_size(Size::new(640., 490.));
    let start = view::viewport(&studio, CanvasTheme::Light, ColorTheme::default())
        .projection(&state, bounds, false)
        .unwrap()
        .atom_screen(0)
        .unwrap()
        .0;
    let end = start + iced::Vector::new(-35., 12.);
    send(
        &mut studio,
        &mut state,
        bounds,
        start,
        iced::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
    );
    send(
        &mut studio,
        &mut state,
        bounds,
        end,
        iced::Event::Mouse(mouse::Event::CursorMoved { position: end }),
    );
    assert_ne!(original, studio.structure);
    let moved = studio.structure.clone();
    send(
        &mut studio,
        &mut state,
        bounds,
        end,
        iced::Event::Window(iced::window::Event::Unfocused),
    );
    assert!(
        state.drag.is_none() && state.cursor_pos.is_none() && studio.dragging_snapshot.is_none()
    );
    send(
        &mut studio,
        &mut state,
        bounds,
        start,
        iced::Event::Mouse(mouse::Event::CursorMoved { position: start }),
    );
    send(
        &mut studio,
        &mut state,
        bounds,
        start,
        iced::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
    );
    assert_eq!(moved, studio.structure);
    handle_studio_local_action(&mut studio, Action::Undo);
    assert_eq!(studio.structure, original);
    assert!(!studio.can_undo());
}

#[test]
fn resizing_through_the_initial_dimensions_preserves_the_camera() {
    use crate::app::{App, Message};

    let (mut app, _) = App::new();
    let _ = app.studio3d_action(Action::OpenNewTab);
    let _ = app.studio3d_action(Action::LoadPreset(Preset::Pt111Slab));
    let owner = app.tab.studio3d.as_ref().unwrap().image_owner;
    let resize = |size| Message::Studio3d(Action::ViewportSize(owner, size));
    let _ = app.update(resize(Size::ZERO));
    assert!(!app.tab.studio3d.as_ref().unwrap().viewport_measured);
    let _ = app.update(resize(Size::new(860., 660.)));
    let studio = app.tab.studio3d.as_mut().unwrap();
    assert!(studio.viewport_measured);
    studio.camera.pan = [45., 20.];
    studio.camera.zoom = 2.5;
    let _ = app.studio3d_action(Action::SetCopyOpacity(0.5));
    let _ = app.update(resize(Size::new(920., 660.)));
    let studio = app.tab.studio3d.as_ref().unwrap();
    assert_eq!(studio.viewport_size, Size::new(920., 660.));
    assert!(studio.active_slider.is_some());
    assert_eq!(studio.camera.pan, [45., 20.]);
    assert_eq!(studio.camera.zoom, 2.5);
}

#[test]
fn a_previous_tabs_measurement_cannot_dismiss_a_menu_or_finish_a_move() {
    use crate::app::{App, Message};

    let (mut app, _) = App::new();
    let _ = app.studio3d_action(Action::OpenNewTab);
    let owner = app.tab.studio3d.as_ref().unwrap().image_owner;
    let stale = || Message::Studio3d(Action::ViewportSize(owner, Size::new(480., 370.)));
    let _ = app.studio3d_action(Action::OpenNewTab);
    let _ = app.studio3d_action(Action::LoadPreset(Preset::Ethanol));
    let _ = app.studio3d_action(Action::Viewport(ViewportEvent::ContextMenu {
        pos: Point::new(80., 55.),
        atom: Some(0),
    }));
    app.view_open = true;
    let _ = app.update(stale());
    let studio = app.tab.studio3d.as_ref().unwrap();
    assert!(!studio.viewport_measured && !studio.is_dirty());
    assert!(app.view_open && studio.context_menu.is_some());
    let current = studio.image_owner;
    let actual = Size::new(720., 570.);
    let _ = app.update(Message::Studio3d(Action::ViewportSize(current, actual)));
    let studio = app.tab.studio3d.as_ref().unwrap();
    assert_eq!(studio.viewport_size, actual);
    assert!(app.view_open && studio.context_menu.is_some());
    app.view_open = false;

    let _ = app.studio3d_action(Action::SetTool(Tool::Move));
    let _ = app.studio3d_action(Action::Viewport(ViewportEvent::BeginAtomDrag {
        index: 0,
        frame: None,
    }));
    let _ = app.studio3d_action(Action::Viewport(ViewportEvent::DragAtom {
        index: 0,
        delta_world: [0.3, 0., 0.],
    }));
    let studio = app.tab.studio3d.as_ref().unwrap();
    let scope = studio.viewport_scope();
    let undo = studio.undo_stack.len();
    let revision = app.tab.revision;
    let _ = app.update(stale());
    let studio = app.tab.studio3d.as_ref().unwrap();
    assert_eq!(studio.viewport_scope(), scope);
    assert_eq!(app.tab.revision, revision);
    assert_eq!(studio.viewport_size, actual);
    assert!(studio.dragging_snapshot.is_some());
    assert_eq!(studio.undo_stack.len(), undo);
    let _ = app.studio3d_gate(&Message::Escape);
    assert!(!app.tab.studio3d.as_ref().unwrap().is_dirty());
}

#[test]
fn releasing_a_moved_atom_preserves_the_projection_even_after_a_tab_switch() {
    for perspective in [0., 0.14] {
        let mut studio = Studio::new(None, Structure::preset(Preset::Ethanol), None, None, [1; 3]);
        studio.tool = Tool::Move;
        let bounds = Rectangle::with_size(Size::new(850., 660.));
        studio.camera.perspective = perspective;
        studio.camera.rotation = models3d::turn(studio.camera.rotation, 27., 19., false);
        studio.camera.pan = [21., -13.];
        studio.camera.zoom = 1.24;
        let mut state = ViewportState::default();
        let positions = |studio: &Studio, state: &ViewportState| {
            view::viewport(studio, CanvasTheme::Light, ColorTheme::default())
                .projection(state, bounds, state.drag.is_some())
                .unwrap()
                .sites
        };
        let before = positions(&studio, &state);
        let start = before[0].0;
        let end = start + iced::Vector::new(-82., -39.);
        send(
            &mut studio,
            &mut state,
            bounds,
            start,
            iced::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
        );
        let picked = studio.selection[0];
        send(
            &mut studio,
            &mut state,
            bounds,
            end,
            iced::Event::Mouse(mouse::Event::CursorMoved { position: end }),
        );
        let held = positions(&studio, &state);
        for (i, ((p, _, _), (q, _, _))) in before.iter().zip(&held).enumerate() {
            let expected = if i == picked { *p + (end - start) } else { *p };
            assert!(q.distance(expected) < 0.001);
        }
        send(
            &mut studio,
            &mut state,
            bounds,
            end,
            iced::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
        );
        let same = |expected: &[(Point, f32, f32)], actual: &[(Point, f32, f32)]| {
            assert_eq!(actual.len(), expected.len());
            for (i, ((p, r, z), (q, s, w))) in expected.iter().zip(actual).enumerate() {
                assert!(
                    p.distance(*q) < 0.001 && (r - s).abs() < 0.001 && (z - w).abs() < 0.001,
                    "perspective {perspective}, site {i} shifted by {:.2} px",
                    p.distance(*q)
                );
            }
        };
        same(&held, &positions(&studio, &state));
        same(&held, &positions(&studio, &ViewportState::default()));
        handle_studio_local_action(&mut studio, Action::Undo);
        same(&before, &positions(&studio, &state));
        handle_studio_local_action(&mut studio, Action::Redo);
        same(&held, &positions(&studio, &state));
        handle_studio_local_action(&mut studio, Action::FitCamera);
        let fresh = Studio::new(
            None,
            studio.structure.clone(),
            None,
            Some(studio.camera.rotation),
            [1; 3],
        );
        let mut fitted = view::viewport(&fresh, CanvasTheme::Light, ColorTheme::default());
        fitted.camera = studio.camera;
        same(
            &fitted
                .projection(&ViewportState::default(), bounds, false)
                .unwrap()
                .sites,
            &positions(&studio, &state),
        );
    }
}

#[test]
fn dragging_a_mixed_selection_on_a_repeated_slab_keeps_frozen_sites_and_the_cell_still() {
    let mut studio = Studio::new(
        None,
        Structure::preset(Preset::Pt111Slab),
        None,
        None,
        [3, 3, 1],
    );
    studio.tool = Tool::Move;
    let bounds = Rectangle::with_size(Size::new(980., 720.));
    let mut state = ViewportState::default();
    let project = |studio: &Studio, state: &ViewportState| {
        view::viewport(studio, CanvasTheme::Light, ColorTheme::default())
            .projection(state, bounds, state.drag.is_some())
            .unwrap()
            .sites
    };
    let before = studio.structure.clone();
    let sites = project(&studio, &state);
    let frozen = before.atoms.iter().position(|a| a.frozen).unwrap();
    let vp = view::viewport(&studio, CanvasTheme::Light, ColorTheme::default());
    let picked = before
        .atoms
        .iter()
        .enumerate()
        .find(|(i, a)| !a.frozen && vp.pick_atom(&state, sites[*i].0, bounds) == Some(*i))
        .unwrap()
        .0;
    let other = before
        .atoms
        .iter()
        .enumerate()
        .find(|(i, a)| !a.frozen && *i != picked)
        .unwrap()
        .0;
    studio.selection = vec![picked, frozen, other];
    let start = sites[picked].0;
    let end = start + iced::Vector::new(24., -18.);
    send(
        &mut studio,
        &mut state,
        bounds,
        start,
        iced::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
    );
    send(
        &mut studio,
        &mut state,
        bounds,
        end,
        iced::Event::Mouse(mouse::Event::CursorMoved { position: end }),
    );
    let held = project(&studio, &state);
    send(
        &mut studio,
        &mut state,
        bounds,
        end,
        iced::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
    );
    let released = project(&studio, &ViewportState::default());
    assert_eq!(studio.undo_stack.len(), 1);
    assert_eq!(studio.status, "Moved 2 atoms in 3D");
    assert_eq!(studio.structure.cell, before.cell);
    assert_eq!(studio.repeat, [3, 3, 1]);
    assert_eq!(studio.structure.atoms[frozen], before.atoms[frozen]);
    assert_eq!(held.len(), released.len());
    for (i, (p, q)) in held.iter().zip(&released).enumerate() {
        assert!(p.0.distance(q.0) < 0.001, "site {i} moved on release");
    }
    for (i, (was, now)) in sites.iter().zip(&released).enumerate() {
        let expected = if i == picked || i == other {
            was.0 + (end - start)
        } else {
            was.0
        };
        assert!(expected.distance(now.0) < 0.001, "site {i} missed the drag");
    }
    let moved = studio.structure.clone();
    handle_studio_local_action(&mut studio, Action::Undo);
    assert_eq!(studio.structure, before);
    handle_studio_local_action(&mut studio, Action::Redo);
    assert_eq!(studio.structure, moved);
    handle_studio_local_action(&mut studio, Action::SetRepeat(0, 2));
    assert!(studio.interaction_frame.is_none());
}

#[tokio::test]
#[ignore = "Opt-in Studio tab switch and pointer capture regression"]
async fn studio_tab_switch_ends_the_gesture_in_the_originating_tab() {
    use crate::app::{App, Message, shortcut_focus_tests::Ui};
    use iced::keyboard::{Key, Modifiers, key::Code};
    use iced::mouse::{Button, Event as Mouse};
    use iced::{Event, Vector};

    fn pointer(ui: &mut Ui, app: &mut App, at: Point, event: Mouse) {
        let pressed = matches!(event, Mouse::ButtonPressed(_));
        let (status, messages) = ui.event(app, Event::Mouse(event), mouse::Cursor::Available(at));
        if pressed {
            assert_eq!(status, iced::event::Status::Captured);
        }
        for message in messages {
            let _ = app.update(message);
        }
    }

    async fn switch(ui: &mut Ui, app: &mut App, digit: &str, code: Code) {
        ui.key(
            app,
            Key::Character(digit.into()),
            code,
            Modifiers::COMMAND,
            None,
        )
        .await;
    }

    let motion = |position| Mouse::CursorMoved { position };
    let mut ui = Ui::new().await;
    for (tool, button, via_drawing) in [
        (Tool::Move, Button::Left, false),
        (Tool::Move, Button::Left, true),
        (Tool::Select, Button::Middle, false),
        (Tool::Atom, Button::Left, false),
    ] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        let drawing = app.tab.id;
        for element in ["C", "O"] {
            let _ = app.studio3d_action(Action::OpenNewTab);
            let studio = app.tab.studio3d.as_mut().unwrap();
            studio.tool = tool;
            if tool != Tool::Atom {
                studio.structure.add_atom(element, [0.; 3], None);
            }
        }
        let b = app.tab.id;
        let target = app.tab.studio3d.as_ref().unwrap();
        let untouched = target.structure.clone();
        let camera = target.camera;
        app.select_tab(1);
        let a = app.tab.id;
        let original = app.tab.studio3d.as_ref().unwrap().structure.clone();

        // A zero wheel delta reports the real viewport center without applying
        // a zoom. A lone atom sits there independently of inspector width.
        let probe = Point::new(512., 450.);
        let (_, messages) = ui.event(
            &app,
            Event::Mouse(Mouse::WheelScrolled {
                delta: mouse::ScrollDelta::Lines { x: 0., y: 0. },
            }),
            mouse::Cursor::Available(probe),
        );
        let start = messages
            .into_iter()
            .find_map(|message| match message {
                Message::Studio3d(Action::ViewportInput(
                    _,
                    ViewportEvent::Zoom { offset: [x, y], .. },
                )) => Some(probe - Vector::new(x, y)),
                _ => None,
            })
            .expect("wheel over the Studio viewport");
        pointer(&mut ui, &mut app, start, motion(start));
        pointer(&mut ui, &mut app, start, Mouse::ButtonPressed(button));
        if tool != Tool::Atom {
            let at = start + Vector::new(25., -12.);
            pointer(&mut ui, &mut app, at, motion(at));
        }
        let source = app.tab.studio3d.as_ref().unwrap();
        let moved = source.structure.clone();
        let source_camera = source.camera;
        if tool == Tool::Move {
            assert!(source.dragging_snapshot.is_some());
            assert_ne!(moved, original);
        } else if button == Button::Middle {
            assert_ne!(source.camera.pan, camera.pan);
        }

        // Keep the same Iced widget tree throughout the switch and release.
        if via_drawing {
            switch(&mut ui, &mut app, "1", Code::Digit1).await;
            assert_eq!(app.tab.id, drawing);
        }
        switch(&mut ui, &mut app, "3", Code::Digit3).await;
        assert_eq!(app.tab.id, b);
        let end = if tool == Tool::Atom {
            start
        } else {
            start + Vector::new(60., 18.)
        };
        pointer(&mut ui, &mut app, end, motion(end));
        pointer(&mut ui, &mut app, end, Mouse::ButtonReleased(button));
        let target = app.tab.studio3d.as_ref().unwrap();
        assert_eq!(
            target.structure, untouched,
            "{tool:?} changed the other tab"
        );
        assert_eq!(target.camera, camera);
        assert!(!target.can_undo() && target.dragging_snapshot.is_none());

        switch(&mut ui, &mut app, "2", Code::Digit2).await;
        assert_eq!(app.tab.id, a);
        pointer(&mut ui, &mut app, start, motion(start));
        let source = app.tab.studio3d.as_ref().unwrap();
        assert!(source.dragging_snapshot.is_none());
        assert_eq!(source.structure, moved);
        assert_eq!(source.camera, source_camera);
        assert_eq!(source.undo_stack.len(), usize::from(tool == Tool::Move));
        if tool == Tool::Move {
            let held_frame = source
                .interaction_frame
                .expect("keep the press-time framing");
            let _ = app.update(Message::Undo);
            let source = app.tab.studio3d.as_ref().unwrap();
            assert_eq!(source.structure, original);
            assert!(!source.can_undo());
            assert!(source.interaction_frame.is_none());
            let _ = app.update(Message::Redo);
            let source = app.tab.studio3d.as_ref().unwrap();
            assert_eq!(source.structure, moved);
            assert_eq!(source.interaction_frame, Some(held_frame));
        }
    }
}

#[tokio::test]
#[ignore = "Opt-in Studio Escape and pointer release in one retained UI update"]
async fn escape_cancels_a_studio_move_before_batched_motion_and_release() {
    use crate::app::{App, Message};
    use iced::advanced::renderer::Headless;
    use iced::keyboard::{
        self, Key, Modifiers,
        key::{Code, Named, Physical},
    };
    use iced::mouse::{Button, Event as Mouse};
    use iced::{Event, Vector};
    use iced_runtime::{UserInterface, user_interface::Cache};

    let mut renderer = <Renderer as Headless>::new(iced::Font::DEFAULT, iced::Pixels(16.), None)
        .await
        .expect("headless renderer");
    let size = Size::new(1024., 640.);
    for more_motion in [false, true] {
        let (mut app, _) = App::new();
        let _ = app.update(Message::WindowSize(size));
        let _ = app.studio3d_action(Action::OpenNewTab);
        let studio = app.tab.studio3d.as_mut().unwrap();
        studio.tool = Tool::Move;
        studio.structure.add_atom("C", [0.; 3], None);
        let original = studio.structure.clone();
        let mut cache = Cache::new();
        let mut batch = |app: &App, point, events: &[Event]| {
            let mut ui =
                UserInterface::build(app.view(), size, std::mem::take(&mut cache), &mut renderer);
            let mut messages = Vec::new();
            let (_, statuses) = ui.update(
                events,
                mouse::Cursor::Available(point),
                &mut renderer,
                &mut iced::advanced::clipboard::Null,
                &mut messages,
            );
            cache = ui.into_cache();
            // Ignored keyboard shortcuts arrive via the subscription after
            // the widget messages for the entire batch.
            for (event, status) in events.iter().zip(statuses) {
                if status == iced::event::Status::Ignored
                    && let Event::Keyboard(keyboard::Event::KeyPressed {
                        key,
                        modified_key,
                        modifiers,
                        ..
                    }) = event
                    && let Some(message) =
                        crate::app::shortcuts::key_message(key, modified_key, *modifiers)
                {
                    messages.push(message);
                }
            }
            messages
        };
        // Probe the actual viewport center, where the only atom appears.
        let probe = Point::new(512., 330.);
        let wheel = Event::Mouse(Mouse::WheelScrolled {
            delta: mouse::ScrollDelta::Lines { x: 0., y: 0. },
        });
        let start = batch(&app, probe, &[wheel])
            .into_iter()
            .find_map(|message| match message {
                Message::Studio3d(Action::ViewportInput(
                    _,
                    ViewportEvent::Zoom { offset: [x, y], .. },
                )) => Some(probe - Vector::new(x, y)),
                _ => None,
            })
            .unwrap();
        let end = start + Vector::new(40., 20.);
        for (point, event) in [
            (start, Mouse::ButtonPressed(Button::Left)),
            (end, Mouse::CursorMoved { position: end }),
        ] {
            for message in batch(&app, point, &[Event::Mouse(event)]) {
                let _ = app.update(message);
            }
        }
        let held = app.tab.studio3d.as_ref().unwrap();
        assert!(held.dragging_snapshot.is_some());
        assert_eq!(held.selection, [0]);
        assert_ne!(held.structure, original);
        let scope = held.viewport_scope();
        let mut events = vec![Event::Keyboard(keyboard::Event::KeyPressed {
            key: Key::Named(Named::Escape),
            modified_key: Key::Named(Named::Escape),
            physical_key: Physical::Code(Code::Escape),
            location: keyboard::Location::Standard,
            modifiers: Modifiers::empty(),
            text: None,
            repeat: false,
        })];
        let mut at = end;
        if more_motion {
            at = end + Vector::new(24., 13.);
            events.push(Event::Mouse(Mouse::CursorMoved { position: at }));
        }
        events.push(Event::Mouse(Mouse::ButtonReleased(Button::Left)));
        for message in batch(&app, at, &events) {
            let _ = app.update(message);
        }
        let studio = app.tab.studio3d.as_ref().unwrap();
        assert_eq!(studio.structure, original, "more_motion={more_motion}");
        assert_eq!(studio.selection, [0]);
        assert_eq!(studio.tool, Tool::Move);
        assert!(studio.undo_stack.is_empty() && studio.redo_stack.is_empty());
        assert!(studio.dragging_snapshot.is_none());
        assert_ne!(studio.viewport_scope(), scope);
    }
}

#[test]
fn returning_to_the_same_tab_rejects_queued_clicks_and_stale_hover() {
    use crate::app::{App, Message, tabs};

    let (mut app, _) = App::new();
    let _ = app.studio3d_action(Action::OpenNewTab);
    let _ = app.studio3d_action(Action::LoadPreset(Preset::Benzene));
    let _ = app.studio3d_action(Action::SelectAtomFromList(0));
    let _ = app.studio3d_action(Action::NudgeSelected([0.2, 0., 0.]));
    assert!(app.dirty(), "closing will offer to save the edit");
    let _ = app.studio3d_action(Action::SetTool(Tool::Atom));
    let bounds = Rectangle::with_size(Size::new(680., 550.));
    let mut state = ViewportState::default();
    let pos = Point::new(48., 112.);
    for close in [false, true] {
        let studio = app.tab.studio3d.as_mut().unwrap();
        studio.hover = Some(0);
        let scope = studio.viewport_scope();
        let before = studio.structure.clone();
        let undo = studio.undo_stack.len();
        send(
            studio,
            &mut state,
            bounds,
            pos,
            iced::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
        );
        state.last_click = Some((Instant::now(), 0, pos, 1));
        if close {
            let _ = app.tab_action(tabs::Action::Close(None));
            assert!(app.pending.is_some());
            let _ = app.update(Message::Cancel);
        } else {
            // There is no intervening update to the canvas between these two shortcuts.
            app.select_tab(0);
            app.select_tab(1);
        }
        let _ = app.studio3d_action(Action::ViewportInput(
            scope,
            ViewportEvent::ClickEmpty {
                world: [9., 1., 0.],
                snap_anchor: None,
                additive: false,
            },
        ));
        let studio = app.tab.studio3d.as_mut().unwrap();
        assert!(studio.hover.is_none());
        send(
            studio,
            &mut state,
            bounds,
            pos,
            iced::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
        );
        assert!(state.drag.is_none() && state.last_click.is_none() && state.cursor_pos.is_none());
        assert_eq!(studio.structure, before);
        assert_eq!(studio.undo_stack.len(), undo);
    }
}

#[test]
fn motion_without_an_atom_press_cannot_change_a_structure() {
    let mut studio = Studio::new(None, Structure::preset(Preset::Ethanol), None, None, [1; 3]);
    let original = studio.structure.clone();
    studio.handle_viewport_event(ViewportEvent::DragAtom {
        index: 0,
        delta_world: [1., 2., 3.],
    });
    assert_eq!(studio.structure, original);
    assert!(!studio.is_dirty() && !studio.can_undo());
}

#[test]
fn undo_while_holding_a_move_only_undoes_the_move() {
    use crate::app::{App, Message};
    let (mut app, _) = App::new();
    let _ = app.studio3d_action(Action::OpenNewTab);
    let _ = app.studio3d_action(Action::LoadPreset(Preset::Benzene));
    let _ = app.studio3d_action(Action::SetTool(Tool::Move));
    let before = app.tab.studio3d.as_ref().unwrap().structure.clone();
    for event in [
        ViewportEvent::BeginAtomDrag {
            index: 0,
            frame: None,
        },
        ViewportEvent::DragAtom {
            index: 0,
            delta_world: [1., 0., 0.],
        },
    ] {
        let _ = app.studio3d_action(Action::Viewport(event));
    }
    let moved = app.tab.studio3d.as_ref().unwrap().structure.clone();
    assert_ne!(before, moved);
    let _ = app.update(Message::Undo);
    let _ = app.studio3d_action(Action::Viewport(ViewportEvent::EndAtomDrag));
    let current = app.tab.studio3d.as_ref().unwrap();
    assert_eq!(current.structure.atoms.len(), before.atoms.len());
    assert_eq!(current.structure, before);
    assert!(!current.is_dirty());
    let _ = app.update(Message::Redo);
    assert_eq!(app.tab.studio3d.as_ref().unwrap().structure, moved);
}

#[test]
fn each_studio_remembers_its_own_placement_plane_across_tab_switches() {
    use crate::app::App;
    let (mut app, _) = App::new();
    let bounds = Rectangle::with_size(Size::new(810., 620.));
    let point = Point::new(52., 120.);
    let mut state = ViewportState::default();
    let placement = |studio: &Studio, state: &ViewportState| {
        let vp = view::viewport(studio, CanvasTheme::Light, ColorTheme::default());
        let projection = vp.projection(state, bounds, false).unwrap();
        vp.compute_empty_placement(state, &projection, point, false)
            .world
    };
    let mut positions = Vec::new();
    for dy in [4., -6.] {
        let _ = app.studio3d_action(Action::OpenNewTab);
        let _ = app.studio3d_action(Action::LoadPreset(Preset::Benzene));
        let _ = app.studio3d_action(Action::SetTool(Tool::Atom));
        let studio = app.tab.studio3d.as_mut().unwrap();
        send(
            studio,
            &mut state,
            bounds,
            point,
            iced::Event::Keyboard(iced::keyboard::Event::ModifiersChanged(
                iced::keyboard::Modifiers::ALT,
            )),
        );
        let initial = placement(studio, &state);
        send(
            studio,
            &mut state,
            bounds,
            point,
            iced::Event::Mouse(mouse::Event::WheelScrolled {
                delta: mouse::ScrollDelta::Lines { x: 0., y: dy },
            }),
        );
        let adjusted = placement(studio, &state);
        let actual = studio.camera.rotate_vec(sub3(adjusted, initial))[2];
        assert!((actual - f64::from(dy) * 0.25).abs() < 1e-5, "{actual}");
        positions.push(adjusted);
    }
    for (index, expected) in positions.into_iter().enumerate() {
        app.select_tab(index + 1);
        let studio = app.tab.studio3d.as_mut().unwrap();
        send(
            studio,
            &mut state,
            bounds,
            point,
            iced::Event::Keyboard(iced::keyboard::Event::ModifiersChanged(
                iced::keyboard::Modifiers::empty(),
            )),
        );
        assert_eq!(placement(studio, &state), expected);
        let n = studio.structure.atoms.len();
        for event in [
            mouse::Event::ButtonPressed(mouse::Button::Left),
            mouse::Event::ButtonReleased(mouse::Button::Left),
        ] {
            send(studio, &mut state, bounds, point, iced::Event::Mouse(event));
        }
        assert_eq!(studio.structure.atoms[n].xyz, expected);
    }
}

#[test]
fn loading_a_new_preset_discards_the_old_press_before_it_can_place_an_atom() {
    use crate::app::App;
    let (mut app, _) = App::new();
    let _ = app.studio3d_action(Action::OpenNewTab);
    let _ = app.studio3d_action(Action::LoadPreset(Preset::Benzene));
    let _ = app.studio3d_action(Action::SetTool(Tool::Atom));
    let id = app.tab.id;
    let bounds = Rectangle::with_size(Size::new(810., 620.));
    let point = Point::new(52., 120.);
    let mut state = ViewportState::default();
    let studio = app.tab.studio3d.as_mut().unwrap();
    send(
        studio,
        &mut state,
        bounds,
        point,
        iced::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
    );
    assert!(state.drag.is_some());
    let _ = app.studio3d_action(Action::LoadPreset(Preset::Caffeine));
    assert_eq!(app.tab.id, id);
    let studio = app.tab.studio3d.as_mut().unwrap();
    let before = studio.structure.clone();
    let history = studio.undo_stack.len();
    send(
        studio,
        &mut state,
        bounds,
        point,
        iced::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
    );
    assert_eq!(studio.structure, before);
    assert_eq!(studio.undo_stack.len(), history);
}

#[test]
fn shortcuts_end_a_held_move_before_changing_the_tool_or_camera() {
    use crate::app::{App, Message};

    for (key, next) in [
        (Message::ContextKey("v".into()), Tool::Select),
        (Message::ContextKey("s".into()), Tool::BoxSelect),
        (Message::ContextKey("l".into()), Tool::Lasso),
        (Message::Fit, Tool::Move),
        (Message::Escape, Tool::Move),
        #[cfg(not(target_arch = "wasm32"))]
        (Message::Save, Tool::Move),
        #[cfg(not(target_arch = "wasm32"))]
        (Message::SaveAs, Tool::Move),
    ] {
        let (mut app, _) = App::new();
        let _ = app.studio3d_action(Action::OpenNewTab);
        let _ = app.studio3d_action(Action::LoadPreset(Preset::Benzene));
        let _ = app.studio3d_action(Action::SetTool(Tool::Move));
        let bounds = Rectangle::with_size(Size::new(810., 620.));
        let mut state = ViewportState::default();
        let studio = app.tab.studio3d.as_mut().unwrap();
        let scope = studio.viewport_scope();
        let original = studio.structure.clone();
        let n = studio.undo_stack.len();
        let start = view::viewport(studio, CanvasTheme::Light, ColorTheme::default())
            .projection(&state, bounds, false)
            .unwrap()
            .atom_screen(0)
            .unwrap()
            .0;
        let end = start + iced::Vector::new(46., -27.);
        send(
            studio,
            &mut state,
            bounds,
            start,
            iced::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
        );
        send(
            studio,
            &mut state,
            bounds,
            end,
            iced::Event::Mouse(mouse::Event::CursorMoved { position: end }),
        );
        let moved = studio.structure.clone();
        assert_ne!(moved, original);
        let cancel = matches!(key, Message::Escape);
        let fit = matches!(key, Message::Fit);
        let _ = app.update(key);
        let studio = app.tab.studio3d.as_ref().unwrap();
        assert!(studio.dragging_snapshot.is_none());
        assert_eq!(studio.tool, next);
        if fit {
            assert!(studio.interaction_frame.is_none());
        }
        let camera = studio.camera;
        // A move queued before the command and a live move after it must
        // both leave the geometry and the new camera alone.
        let _ = app.studio3d_action(Action::ViewportInput(
            scope,
            ViewportEvent::DragAtom {
                index: 0,
                delta_world: [1., 0., 0.],
            },
        ));
        let studio = app.tab.studio3d.as_mut().unwrap();
        for event in [
            mouse::Event::CursorMoved { position: start },
            mouse::Event::ButtonReleased(mouse::Button::Left),
        ] {
            send(studio, &mut state, bounds, start, iced::Event::Mouse(event));
        }
        assert_eq!(studio.camera, camera);
        assert_eq!(studio.undo_stack.len(), n + usize::from(!cancel));
        if cancel {
            assert_eq!(studio.structure, original);
            assert!(!studio.is_dirty());
            assert_eq!(studio.status, "Move canceled");
        } else {
            assert_eq!(studio.structure, moved);
            let _ = app.update(Message::Undo);
            assert_eq!(app.tab.studio3d.as_ref().unwrap().structure, original);
        }
    }
}

#[test]
fn canceling_a_move_restores_the_completed_trajectory_without_copying_it() {
    use crate::app::studio3d::compute::{ComputeConfig, ComputeTask, run_local_calculation};
    use crate::app::{App, Message};
    let (mut app, _) = App::new();
    let _ = app.studio3d_action(Action::OpenNewTab);
    let _ = app.studio3d_action(Action::LoadPreset(Preset::Benzene));
    let _ = app.studio3d_action(Action::SetTool(Tool::Move));
    let studio = app.tab.studio3d.as_mut().unwrap();
    let result = run_local_calculation(
        &studio.structure,
        &ComputeConfig {
            task: ComputeTask::SinglePoint,
            ..ComputeConfig::default()
        },
    );
    assert!(!result.frames.is_empty());
    let frames = result.frames.as_ptr();
    studio.compute_result = Some(result);
    studio.compute_source_state_id = Some(studio.geometry_state_id);
    let before = studio.structure.clone();
    let undo = studio.undo_stack.len();

    for cancel in [true, false] {
        for event in [
            ViewportEvent::BeginAtomDrag {
                index: 0,
                frame: None,
            },
            ViewportEvent::DragAtom {
                index: 0,
                delta_world: [0.5, 0., 0.],
            },
            ViewportEvent::DragAtom {
                index: 0,
                delta_world: [-0.1, 0., 0.],
            },
        ] {
            let _ = app.studio3d_action(Action::Viewport(event));
        }
        assert!(app.tab.studio3d.as_ref().unwrap().compute_result.is_none());
        if cancel {
            let _ = app.update(Message::Escape);
            let studio = app.tab.studio3d.as_ref().unwrap();
            assert_eq!(studio.structure, before);
            assert_eq!(
                studio.compute_source_state_id,
                Some(studio.geometry_state_id)
            );
            assert_eq!(
                studio.compute_result.as_ref().unwrap().frames.as_ptr(),
                frames
            );
            assert_eq!(studio.undo_stack.len(), undo);
        } else {
            let _ = app.studio3d_action(Action::Viewport(ViewportEvent::EndAtomDrag));
            let studio = app.tab.studio3d.as_ref().unwrap();
            assert_ne!(studio.structure, before);
            assert!(studio.compute_result.is_none());
            assert!(studio.compute_source_state_id.is_none());
            assert_eq!(studio.undo_stack.len(), undo + 1);
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
async fn recovery_retains_the_last_committed_move_when_escape_cancels_the_next_one() {
    use crate::app::recovery_manager::finish_test_task;
    use crate::app::studio3d::StudioDocument;
    use crate::app::{App, Message};
    use reshiki::recovery::{Recovery, Snapshot};

    for delayed in [false, true] {
        let (mut app, _) = App::new();
        let _ = app.studio3d_action(Action::OpenNewTab);
        let _ = app.studio3d_action(Action::LoadPreset(Preset::Benzene));
        let _ = app.studio3d_action(Action::SetTool(Tool::Move));
        let directory = tempfile::tempdir().unwrap();
        let recovery = Recovery::in_directory(directory.path()).unwrap();
        let path = recovery.session.clone();
        app.tab.recovery = Some(recovery);
        let drag = |app: &mut App, distance| {
            for event in [
                ViewportEvent::BeginAtomDrag {
                    index: 0,
                    frame: None,
                },
                ViewportEvent::DragAtom {
                    index: 0,
                    delta_world: [distance, 0., 0.],
                },
            ] {
                let _ = app.studio3d_action(Action::Viewport(event));
            }
        };
        drag(&mut app, -0.25);
        let _ = app.studio3d_action(Action::Viewport(ViewportEvent::EndAtomDrag));
        let expected = app.tab.studio3d.as_ref().unwrap().structure.atoms[0].xyz;
        drag(&mut app, 0.5);
        assert!(app.tab.studio3d.as_ref().unwrap().is_dirty());
        let held_revision = app.tab.revision;
        app.request_autosave();
        let task = app.start_autosave();
        assert!(task.units() > 0);
        if delayed {
            let _ = app.update(Message::Escape);
            finish_test_task(&mut app, task).await;
        } else {
            finish_test_task(&mut app, task).await;
            let _ = app.update(Message::Escape);
        }
        assert_eq!(
            app.tab.studio3d.as_ref().unwrap().structure.atoms[0].xyz,
            expected
        );
        let saved_x = || {
            let draft: Snapshot = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            let doc = StudioDocument::from_json(&draft.studio3d_json.unwrap()).unwrap();
            doc.structure.atoms[0].xyz[0]
        };
        // Even a crash before another timer tick must not restore the preview.
        assert!((saved_x() - expected[0]).abs() < 1e-10);
        assert_ne!(app.tab.revision, held_revision);
        app.request_autosave();
        let task = app.start_autosave();
        finish_test_task(&mut app, task).await;
        assert!(!app.needs_draft(&app.tab));
        assert!((saved_x() - expected[0]).abs() < 1e-10);

        // Releasing instead of canceling must make the new edit recoverable.
        drag(&mut app, 0.75);
        app.request_autosave();
        let held_task = app.start_autosave();
        assert!(held_task.units() > 0);
        if delayed {
            let _ = app.studio3d_action(Action::Viewport(ViewportEvent::EndAtomDrag));
            finish_test_task(&mut app, held_task).await;
        } else {
            finish_test_task(&mut app, held_task).await;
            let _ = app.studio3d_action(Action::Viewport(ViewportEvent::EndAtomDrag));
        }
        app.request_autosave();
        let task = app.start_autosave();
        finish_test_task(&mut app, task).await;
        assert!((saved_x() - expected[0] - 0.75).abs() < 1e-10);
    }
}
