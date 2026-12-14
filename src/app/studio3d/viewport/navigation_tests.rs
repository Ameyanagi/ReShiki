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
fn scrolling_keeps_the_target_under_the_pointer_in_a_panned_view() {
    for (preset, repeat, size) in [
        (Preset::Caffeine, [1; 3], Size::new(940., 730.)),
        (Preset::Pt111Slab, [3, 3, 1], Size::new(420., 290.)),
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
    let mut studio = Studio::new(None, Structure::preset(Preset::Ethanol), None, None, [1; 3]);
    handle_studio_local_action(&mut studio, Action::ViewportSize(Size::ZERO));
    assert!(!studio.viewport_measured);
    handle_studio_local_action(&mut studio, Action::ViewportSize(Size::new(860., 660.)));
    studio.camera.pan = [45., 20.];
    studio.camera.zoom = 2.5;
    handle_studio_local_action(&mut studio, Action::ViewportSize(Size::new(920., 660.)));
    assert_eq!(studio.camera.pan, [45., 20.]);
    assert_eq!(studio.camera.zoom, 2.5);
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
