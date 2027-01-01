use super::*;
use crate::canvas::{Camera, EquipmentAuthoring, Tool, TubeBend, World, tests::chain_canvas};
use iced::widget::canvas::Program;
use reshiki::{chains::ChainMode, document::Document};

fn edits(action: Option<Action<Edit>>) -> Vec<Edit> {
    match action.and_then(|action| action.into_inner().0) {
        Some(Edit::Touch(edits)) => edits,
        Some(edit) => vec![edit],
        None => vec![],
    }
}

fn send(
    canvas: &MoleculeCanvas<'_>,
    state: &mut State,
    bounds: Rectangle,
    event: touch::Event,
) -> Vec<Edit> {
    // Touch positions must work even when the mouse cursor is elsewhere.
    edits(canvas.update(
        state,
        &Event::Touch(event),
        bounds,
        mouse::Cursor::Available(Point::new(-100., -100.)),
    ))
}

fn bend_canvas(doc: &Document) -> MoleculeCanvas<'_> {
    let mut canvas = chain_canvas(doc, ChainMode::Straight);
    canvas.tool = Tool::Select;
    canvas.tube_bend = Some(TubeBend {
        token: (9, 4),
        pivot: World::default(),
        leg: Some([World::new(20., 0.), World::new(100., 0.)]),
        can_rotate: true,
    });
    canvas
}

fn screen(canvas: &MoleculeCanvas<'_>, bounds: Rectangle, world: World) -> Point {
    let paper = canvas.guides.paper(bounds);
    canvas.camera.screen(world, paper) + Vector::new(paper.x, paper.y)
}

#[test]
fn owning_touch_continues_a_bend_and_lift_commits_once_at_its_own_position() {
    let doc = Document::default();
    let bounds = Rectangle::new(Point::new(20., 50.), iced::Size::new(500., 350.));
    for rulers in [false, true] {
        for zoom in [0.5, 2.] {
            let mut canvas = bend_canvas(&doc);
            canvas.guides.rulers = rulers;
            canvas.camera.zoom = zoom;
            let mut state = State::default();
            let owner = touch::Finger(7);
            let start = screen(&canvas, bounds, World::new(60., 0.));
            assert!(
                send(
                    &canvas,
                    &mut state,
                    bounds,
                    touch::Event::FingerPressed {
                        id: owner,
                        position: start
                    }
                )
                .is_empty()
            );
            let first = send(
                &canvas,
                &mut state,
                bounds,
                touch::Event::FingerMoved {
                    id: owner,
                    position: screen(&canvas, bounds, World::new(55., 15.)),
                },
            );
            assert!(
                first
                    .iter()
                    .any(|edit| matches!(edit, Edit::TubeBendDrag { token: (9, 4), .. }))
            );
            assert!(state.tube_bend_capture.is_some());
            assert!(state.touch.owns_mouse());
            // A finger that never pressed on this canvas cannot lift the owner.
            for event in [
                touch::Event::FingerPressed {
                    id: touch::Finger(99),
                    position: Point::ORIGIN,
                },
                touch::Event::FingerMoved {
                    id: touch::Finger(99),
                    position: start,
                },
                touch::Event::FingerLifted {
                    id: touch::Finger(99),
                    position: start,
                },
            ] {
                assert!(send(&canvas, &mut state, bounds, event).is_empty());
            }
            assert!(state.tube_bend_capture.is_some());
            let moved = World::new(50., 25.);
            let motion = send(
                &canvas,
                &mut state,
                bounds,
                touch::Event::FingerMoved {
                    id: owner,
                    position: screen(&canvas, bounds, moved),
                },
            );
            assert!(
                matches!(motion.last(), Some(Edit::TubeBendDrag { token: (9, 4), at }) if at.distance(moved) < 1e-4)
            );
            let final_at = World::new(40., 35.);
            let released = send(
                &canvas,
                &mut state,
                bounds,
                touch::Event::FingerLifted {
                    id: owner,
                    position: screen(&canvas, bounds, final_at),
                },
            );
            assert_eq!(
                released
                    .iter()
                    .filter(|edit| matches!(edit, Edit::TubeBendFinish { .. }))
                    .count(),
                1
            );
            assert!(
                matches!(released.last(), Some(Edit::TubeBendFinish { token: (9, 4), at: Some(at) }) if at.distance(final_at) < 1e-4)
            );
            assert!(
                !released
                    .iter()
                    .any(|edit| matches!(edit, Edit::TubeBendAbort { .. }))
            );
            assert!(state.tube_bend_capture.is_none());
            assert!(state.touch.fingers.is_empty());
            assert!(!state.touch.mouse_down);
            assert!(state.cursor.is_none());
        }
    }
}

#[test]
fn losing_the_owning_finger_aborts_the_bend_instead_of_committing_a_release() {
    let doc = Document::default();
    let canvas = bend_canvas(&doc);
    let bounds = Rectangle::with_size(iced::Size::new(500., 350.));
    for blur in [false, true] {
        let mut state = State::default();
        let owner = touch::Finger(3);
        let start = screen(&canvas, bounds, World::new(60., 0.));
        send(
            &canvas,
            &mut state,
            bounds,
            touch::Event::FingerPressed {
                id: owner,
                position: start,
            },
        );
        send(
            &canvas,
            &mut state,
            bounds,
            touch::Event::FingerMoved {
                id: owner,
                position: screen(&canvas, bounds, World::new(50., 20.)),
            },
        );
        assert!(state.tube_bend_capture.is_some());
        let result = if blur {
            edits(canvas.update(
                &mut state,
                &Event::Window(iced::window::Event::Unfocused),
                bounds,
                mouse::Cursor::Unavailable,
            ))
        } else {
            send(
                &canvas,
                &mut state,
                bounds,
                touch::Event::FingerLost {
                    id: owner,
                    position: screen(&canvas, bounds, World::new(35., 40.)),
                },
            )
        };
        assert!(matches!(
            result.as_slice(),
            [Edit::TubeBendAbort { token: (9, 4) }]
        ));
        assert!(state.tube_bend_capture.is_none());
        assert!(state.touch.fingers.is_empty());
        assert!(state.cursor.is_none());
        assert!(
            send(
                &canvas,
                &mut state,
                bounds,
                touch::Event::FingerLifted {
                    id: owner,
                    position: start
                }
            )
            .is_empty()
        );
    }
}

#[test]
fn a_second_finger_aborts_the_bend_then_uses_normal_navigation_until_all_lift() {
    let doc = Document::default();
    let canvas = bend_canvas(&doc);
    let bounds = Rectangle::with_size(iced::Size::new(500., 350.));
    for first_lifted in [1, 2] {
        let mut state = State::default();
        let start = screen(&canvas, bounds, World::new(60., 0.));
        let second = screen(&canvas, bounds, World::new(-60., 0.));
        send(
            &canvas,
            &mut state,
            bounds,
            touch::Event::FingerPressed {
                id: touch::Finger(1),
                position: start,
            },
        );
        send(
            &canvas,
            &mut state,
            bounds,
            touch::Event::FingerMoved {
                id: touch::Finger(1),
                position: start + Vector::new(-10., 20.),
            },
        );
        assert!(state.tube_bend_capture.is_some());
        let abort = send(
            &canvas,
            &mut state,
            bounds,
            touch::Event::FingerPressed {
                id: touch::Finger(2),
                position: second,
            },
        );
        assert!(matches!(
            abort.as_slice(),
            [Edit::TubeBendAbort { token: (9, 4) }]
        ));
        assert!(state.tube_bend_capture.is_none());
        assert!(state.touch.navigating);
        assert!(!state.touch.mouse_down);
        assert!(state.touch.deadline().is_none());
        let navigation = send(
            &canvas,
            &mut state,
            bounds,
            touch::Event::FingerMoved {
                id: touch::Finger(2),
                position: second + Vector::new(10., 20.),
            },
        );
        assert!(matches!(navigation.as_slice(), [Edit::Navigate(..)]));
        // A third finger is tracked but cannot release or restart the bend.
        let third = screen(&canvas, bounds, World::new(0., -60.));
        let pressed = send(
            &canvas,
            &mut state,
            bounds,
            touch::Event::FingerPressed {
                id: touch::Finger(3),
                position: third,
            },
        );
        assert!(pressed.iter().all(Edit::is_hover));
        assert!(
            send(
                &canvas,
                &mut state,
                bounds,
                touch::Event::FingerMoved {
                    id: touch::Finger(3),
                    position: third + Vector::new(10., 0.),
                }
            )
            .is_empty()
        );
        assert!(
            send(
                &canvas,
                &mut state,
                bounds,
                touch::Event::FingerLost {
                    id: touch::Finger(3),
                    position: third
                }
            )
            .is_empty()
        );
        assert!(
            send(
                &canvas,
                &mut state,
                bounds,
                touch::Event::FingerLifted {
                    id: touch::Finger(first_lifted),
                    position: start,
                }
            )
            .is_empty()
        );
        let remaining = touch::Finger(3 - first_lifted);
        assert!(
            send(
                &canvas,
                &mut state,
                bounds,
                touch::Event::FingerMoved {
                    id: remaining,
                    position: start + Vector::new(0., 60.),
                }
            )
            .is_empty()
        );
        assert!(
            send(
                &canvas,
                &mut state,
                bounds,
                touch::Event::FingerLifted {
                    id: remaining,
                    position: start,
                }
            )
            .is_empty()
        );
        assert!(state.touch.fingers.is_empty());
        assert!(!state.touch.navigating);
    }
}

#[test]
fn unrelated_touch_cannot_release_a_mouse_owned_bend_capture() {
    let doc = Document::default();
    let canvas = bend_canvas(&doc);
    let bounds = Rectangle::with_size(iced::Size::new(500., 350.));
    let start = screen(&canvas, bounds, World::new(60., 0.));
    let moved = screen(&canvas, bounds, World::new(50., 20.));
    let mut state = State::default();
    for event in [
        mouse::Event::CursorMoved { position: start },
        mouse::Event::ButtonPressed(mouse::Button::Left),
        mouse::Event::CursorMoved { position: moved },
    ] {
        canvas.update(
            &mut state,
            &Event::Mouse(event),
            bounds,
            mouse::Cursor::Unavailable,
        );
    }
    assert!(state.tube_bend_capture.is_some());
    assert!(!state.touch.owns_mouse());
    for event in [
        touch::Event::FingerPressed {
            id: touch::Finger(8),
            position: start,
        },
        touch::Event::FingerMoved {
            id: touch::Finger(8),
            position: moved,
        },
        touch::Event::FingerLost {
            id: touch::Finger(8),
            position: moved,
        },
        touch::Event::FingerLifted {
            id: touch::Finger(8),
            position: moved,
        },
    ] {
        assert!(send(&canvas, &mut state, bounds, event).is_empty());
        assert!(state.tube_bend_capture.is_some());
    }
    let final_at = World::new(40., 35.);
    let released = edits(canvas.update(
        &mut state,
        &Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
        bounds,
        mouse::Cursor::Available(screen(&canvas, bounds, final_at)),
    ));
    assert!(
        matches!(released.as_slice(), [Edit::TubeBendFinish { token: (9, 4), at: Some(at) }] if at.distance(final_at) < 1e-4)
    );
    assert!(state.tube_bend_capture.is_none());
}

#[test]
fn touch_taps_and_drags_match_mouse_edits_for_drawing_selection_and_erasing() {
    let mut doc = Document::default();
    doc.add_atom("C", World::new(-60., -30.));
    let bounds = Rectangle::new(Point::new(20., 50.), iced::Size::new(500., 350.));
    for tool in [
        Tool::Bond(1),
        Tool::Chain(ChainMode::Straight),
        Tool::Atom,
        Tool::Select,
        Tool::Lasso,
        Tool::Erase,
    ] {
        for rulers in [false, true] {
            for zoom in [0.5, 2.] {
                let mut canvas = chain_canvas(&doc, ChainMode::Straight);
                canvas.tool = tool;
                canvas.guides.rulers = rulers;
                canvas.camera.zoom = zoom;
                let paper = canvas.guides.paper(bounds);
                let start = canvas.camera.screen(World::new(-60., -30.), paper)
                    + Vector::new(paper.x, paper.y);
                for delta in [Vector::ZERO, Vector::new(70., 20.)] {
                    let end = start + delta;
                    let mut mouse_state = State::default();
                    let mouse_edits: Vec<_> = [
                        mouse::Event::CursorMoved { position: start },
                        mouse::Event::ButtonPressed(mouse::Button::Left),
                        mouse::Event::CursorMoved { position: end },
                        mouse::Event::ButtonReleased(mouse::Button::Left),
                    ]
                    .into_iter()
                    .flat_map(|event| {
                        edits(canvas.update(
                            &mut mouse_state,
                            &Event::Mouse(event),
                            bounds,
                            mouse::Cursor::Unavailable,
                        ))
                    })
                    .filter(|edit| !edit.is_hover())
                    .collect();
                    let mut state = State::default();
                    let touch_edits: Vec<_> = [
                        touch::Event::FingerPressed {
                            id: touch::Finger(7),
                            position: start,
                        },
                        touch::Event::FingerMoved {
                            id: touch::Finger(7),
                            position: end,
                        },
                        touch::Event::FingerLifted {
                            id: touch::Finger(7),
                            position: end,
                        },
                    ]
                    .into_iter()
                    .flat_map(|event| send(&canvas, &mut state, bounds, event))
                    .filter(|edit| !edit.is_hover())
                    .collect();
                    // Erasing also sends the final segment on lift; it is a
                    // zero-length continuation when the last motion was delivered.
                    let touch_edits: Vec<_> = touch_edits
                        .into_iter()
                        .filter(|edit| !matches!(edit, Edit::EraseTo(a, b) if a == b))
                        .collect();
                    let mouse_edits: Vec<_> = mouse_edits
                        .into_iter()
                        .filter(|edit| !matches!(edit, Edit::EraseTo(a, b) if a == b))
                        .collect();
                    assert_eq!(
                        format!("{touch_edits:?}"),
                        format!("{mouse_edits:?}"),
                        "{tool:?}, rulers={rulers}, zoom={zoom}, delta={delta:?}"
                    );
                    assert!(state.gesture.is_none());
                    assert!(state.touch.fingers.is_empty());
                    assert!(state.cursor.is_none());
                }
            }
        }
    }
}

#[test]
fn touch_release_uses_its_own_position_and_lost_releases_a_started_drag() {
    let doc = Document::default();
    let mut canvas = chain_canvas(&doc, ChainMode::Straight);
    canvas.tool = Tool::Bond(1);
    canvas.bond_drawing.fixed_length = false;
    let bounds = Rectangle::with_size(iced::Size::new(400., 300.));
    for lost in [false, true] {
        let mut state = State::default();
        send(
            &canvas,
            &mut state,
            bounds,
            touch::Event::FingerPressed {
                id: touch::Finger(1),
                position: Point::new(200., 150.),
            },
        );
        send(
            &canvas,
            &mut state,
            bounds,
            touch::Event::FingerMoved {
                id: touch::Finger(1),
                position: Point::new(230., 150.),
            },
        );
        let position = Point::new(260., 150.);
        let event = if lost {
            touch::Event::FingerLost {
                id: touch::Finger(1),
                position,
            }
        } else {
            touch::Event::FingerLifted {
                id: touch::Finger(1),
                position,
            }
        };
        let result = send(&canvas, &mut state, bounds, event);
        assert!(
            matches!(result.last(), Some(Edit::Bond(start, end, None, None)) if *start == World::default() && end.x > 50.)
        );
        assert!(state.gesture.is_none());
        assert!(state.touch.fingers.is_empty());
    }
}

#[test]
fn second_finger_cancels_drawing_and_remaining_finger_cannot_resume_it() {
    let doc = Document::default();
    let canvas = chain_canvas(&doc, ChainMode::Straight);
    let bounds = Rectangle::with_size(iced::Size::new(400., 300.));
    for move_first in [false, true] {
        for first_lifted in [1, 2] {
            let mut state = State::default();
            send(
                &canvas,
                &mut state,
                bounds,
                touch::Event::FingerPressed {
                    id: touch::Finger(1),
                    position: Point::new(120., 150.),
                },
            );
            if move_first {
                send(
                    &canvas,
                    &mut state,
                    bounds,
                    touch::Event::FingerMoved {
                        id: touch::Finger(1),
                        position: Point::new(150., 150.),
                    },
                );
                assert!(state.gesture.is_some());
            }
            let result = send(
                &canvas,
                &mut state,
                bounds,
                touch::Event::FingerPressed {
                    id: touch::Finger(2),
                    position: Point::new(250., 150.),
                },
            );
            assert!(result.iter().all(Edit::is_hover));
            assert!(state.gesture.is_none());
            assert!(state.touch.deadline().is_none());
            send(
                &canvas,
                &mut state,
                bounds,
                touch::Event::FingerLifted {
                    id: touch::Finger(first_lifted),
                    position: Point::new(250., 150.),
                },
            );
            let remaining = touch::Finger(3 - first_lifted);
            assert!(
                send(
                    &canvas,
                    &mut state,
                    bounds,
                    touch::Event::FingerMoved {
                        id: remaining,
                        position: Point::new(220., 170.)
                    }
                )
                .is_empty()
            );
            assert!(
                send(
                    &canvas,
                    &mut state,
                    bounds,
                    touch::Event::FingerLifted {
                        id: remaining,
                        position: Point::new(220., 170.)
                    }
                )
                .is_empty()
            );
            assert!(state.touch.fingers.is_empty());
        }
    }
}

#[test]
fn long_press_opens_context_without_drawing_and_movement_cancels_timer() {
    let doc = Document::default();
    let bounds = Rectangle::new(Point::new(20., 50.), iced::Size::new(400., 300.));
    for tool in [Tool::Atom, Tool::Erase, Tool::Bond(1)] {
        let mut canvas = chain_canvas(&doc, ChainMode::Straight);
        canvas.tool = tool;
        canvas.guides.rulers = true;
        let position = Point::new(200., 180.);
        let mut state = State::default();
        assert!(
            send(
                &canvas,
                &mut state,
                bounds,
                touch::Event::FingerPressed {
                    id: touch::Finger(1),
                    position
                }
            )
            .is_empty()
        );
        let deadline = state.touch.deadline().unwrap();
        let early = canvas
            .update(
                &mut state,
                &Event::Window(iced::window::Event::RedrawRequested(
                    deadline - Duration::from_millis(1),
                )),
                bounds,
                mouse::Cursor::Unavailable,
            )
            .unwrap()
            .into_inner();
        assert!(early.0.is_none());
        assert_eq!(early.1, iced::window::RedrawRequest::At(deadline));
        let context = edits(canvas.update(
            &mut state,
            &Event::Window(iced::window::Event::RedrawRequested(deadline)),
            bounds,
            mouse::Cursor::Unavailable,
        ));
        assert!(
            matches!(context.as_slice(), [Edit::ContextMenu { position: p, .. }] if *p == Point::new(position.x - bounds.x, position.y - bounds.y))
        );
        assert!(state.gesture.is_none());
        assert!(
            send(
                &canvas,
                &mut state,
                bounds,
                touch::Event::FingerLifted {
                    id: touch::Finger(1),
                    position
                }
            )
            .is_empty()
        );
        let mut state = State::default();
        send(
            &canvas,
            &mut state,
            bounds,
            touch::Event::FingerPressed {
                id: touch::Finger(1),
                position,
            },
        );
        send(
            &canvas,
            &mut state,
            bounds,
            touch::Event::FingerMoved {
                id: touch::Finger(1),
                position: position + Vector::new(10., 0.),
            },
        );
        assert!(state.touch.deadline().is_none());
        let result = edits(canvas.update(
            &mut state,
            &Event::Window(iced::window::Event::RedrawRequested(deadline + LONG_PRESS)),
            bounds,
            mouse::Cursor::Unavailable,
        ));
        assert!(result.is_empty());
    }
}

#[test]
fn outside_unowned_and_cancelled_touches_do_not_edit() {
    let doc = Document::default();
    let canvas = chain_canvas(&doc, ChainMode::Straight);
    let bounds = Rectangle::new(Point::new(20., 50.), iced::Size::new(400., 300.));
    let mut state = State::default();
    for event in [
        touch::Event::FingerPressed {
            id: touch::Finger(1),
            position: Point::ORIGIN,
        },
        touch::Event::FingerMoved {
            id: touch::Finger(9),
            position: Point::new(200., 180.),
        },
        touch::Event::FingerLifted {
            id: touch::Finger(9),
            position: Point::new(200., 180.),
        },
    ] {
        assert!(
            canvas
                .update(
                    &mut state,
                    &Event::Touch(event),
                    bounds,
                    mouse::Cursor::Unavailable
                )
                .is_none()
        );
    }
    let position = Point::new(200., 180.);
    send(
        &canvas,
        &mut state,
        bounds,
        touch::Event::FingerPressed {
            id: touch::Finger(1),
            position,
        },
    );
    assert!(
        send(
            &canvas,
            &mut state,
            bounds,
            touch::Event::FingerLost {
                id: touch::Finger(1),
                position
            }
        )
        .is_empty()
    );
    assert!(state.touch.deadline().is_none());
    send(
        &canvas,
        &mut state,
        bounds,
        touch::Event::FingerPressed {
            id: touch::Finger(1),
            position,
        },
    );
    canvas.update(
        &mut state,
        &Event::Window(iced::window::Event::Unfocused),
        bounds,
        mouse::Cursor::Unavailable,
    );
    assert!(state.touch.fingers.is_empty());
    assert!(state.touch.deadline().is_none());
}

#[test]
fn pinch_and_pan_keep_the_world_anchor_under_the_moving_midpoint_even_at_zoom_limits() {
    let bounds = Rectangle::with_size(iced::Size::new(500., 350.));
    let before = [Point::new(80., 100.), Point::new(200., 100.)];
    for after in [
        [Point::new(60., 100.), Point::new(220., 100.)],
        [Point::new(120., 100.), Point::new(160., 100.)],
        [Point::new(110., 80.), Point::new(230., 80.)],
        [Point::new(50., 70.), Point::new(250., 110.)],
    ] {
        let (navigation, midpoint) = pinch(before, after);
        let offset = Vector::new(
            midpoint.x - bounds.width / 2.,
            midpoint.y - bounds.height / 2.,
        );
        let new_midpoint = Point::new(
            (after[0].x + after[1].x) / 2.,
            (after[0].y + after[1].y) / 2.,
        );
        for zoom in [0.005, 0.5, 2., 5.] {
            let mut camera = Camera {
                center: World::new(1000., -2000.),
                zoom,
            };
            let anchor = camera.world(midpoint, bounds);
            let pointer = camera.navigate(navigation, offset, 0.005);
            let factor = after[0].distance(after[1]) / before[0].distance(before[1]);
            assert!((camera.zoom - (zoom * factor).clamp(0.005, 5.)).abs() < 0.00001);
            assert!(camera.screen(anchor, bounds).distance(new_midpoint) < 0.002);
            assert!(pointer.distance(anchor) < 0.002);
        }
    }
}

#[test]
fn optimization_preview_preserves_long_press_timer_and_forgets_touches_on_blur() {
    let doc = Document::default();
    let mut canvas = chain_canvas(&doc, ChainMode::Straight);
    canvas.optimizer = Some(optimization::Context {
        session: 1,
        atoms: &[],
        pins: &[],
        interactive: true,
    });
    let bounds = Rectangle::with_size(iced::Size::new(400., 300.));
    let mut state = State::default();
    send(
        &canvas,
        &mut state,
        bounds,
        touch::Event::FingerPressed {
            id: touch::Finger(1),
            position: Point::new(200., 150.),
        },
    );
    let deadline = state.touch.deadline().unwrap();
    let early = canvas
        .update(
            &mut state,
            &Event::Window(iced::window::Event::RedrawRequested(
                deadline - Duration::from_millis(1),
            )),
            bounds,
            mouse::Cursor::Unavailable,
        )
        .unwrap()
        .into_inner();
    assert_eq!(early.1, iced::window::RedrawRequest::At(deadline));
    canvas.update(
        &mut state,
        &Event::Window(iced::window::Event::Unfocused),
        bounds,
        mouse::Cursor::Unavailable,
    );
    assert!(state.touch.fingers.is_empty());
    assert!(state.touch.deadline().is_none());
}

#[test]
fn batched_two_finger_events_use_current_camera_and_ignore_third_finger() {
    let doc = Document::default();
    let mut canvas = chain_canvas(&doc, ChainMode::Straight);
    canvas.guides.rulers = true;
    let bounds = Rectangle::new(Point::new(20., 50.), iced::Size::new(500., 350.));
    let paper = canvas.guides.paper(bounds);
    let mut state = State::default();
    let original = [Point::new(100., 160.), Point::new(220., 160.)];
    for (id, position) in [
        (1, original[0]),
        (2, original[1]),
        (3, Point::new(300., 200.)),
    ] {
        send(
            &canvas,
            &mut state,
            bounds,
            touch::Event::FingerPressed {
                id: touch::Finger(id),
                position,
            },
        );
    }
    assert!(
        send(
            &canvas,
            &mut state,
            bounds,
            touch::Event::FingerMoved {
                id: touch::Finger(3),
                position: Point::new(350., 250.)
            }
        )
        .is_empty()
    );
    // Emit all packets without rebuilding the canvas view, then apply them.
    let mut packets = Vec::new();
    for (id, position) in [
        (1, Point::new(80., 180.)),
        (2, Point::new(250., 180.)),
        (1, Point::new(100., 160.)),
        (2, Point::new(220., 160.)),
    ] {
        packets.extend(send(
            &canvas,
            &mut state,
            bounds,
            touch::Event::FingerMoved {
                id: touch::Finger(id),
                position,
            },
        ));
    }
    let original_camera = Camera {
        center: World::new(1000., -2000.),
        zoom: 0.5,
    };
    let mut camera = original_camera;
    for edit in packets {
        let Edit::Navigate(navigation, offset) = edit else {
            panic!("touch navigation")
        };
        camera.navigate(navigation, offset, 0.005);
    }
    assert!((camera.zoom - original_camera.zoom).abs() < 0.00001);
    assert!(camera.center.distance(original_camera.center) < 0.001);
    // No local/global origin leaks into the pinch anchor.
    let local = Point::new(original[0].x - paper.x, original[0].y - paper.y);
    assert!(
        camera
            .world(local, paper)
            .distance(original_camera.world(local, paper))
            < 0.001
    );
}

#[test]
fn equipment_authoring_touch_records_only_completed_taps() {
    let doc = Document::default();
    let bounds = Rectangle::new(Point::new(20., 50.), iced::Size::new(500., 350.));
    let mut canvas = chain_canvas(&doc, ChainMode::Straight);
    canvas.tool = Tool::Select;
    canvas.equipment_authoring = Some(EquipmentAuthoring {
        points: &[],
        measuring: true,
        direction: None,
        ..Default::default()
    });
    let start = Point::new(200., 150.);
    let moved = Point::new(235., 170.);
    for scenario in ["tap", "lost", "long press", "drag then pinch"] {
        let mut state = State::default();
        let mut actual = send(
            &canvas,
            &mut state,
            bounds,
            touch::Event::FingerPressed {
                id: touch::Finger(1),
                position: start,
            },
        );
        if scenario == "long press" {
            actual.extend(edits(canvas.touch_long_press(&mut state, bounds)));
        }
        if scenario == "drag then pinch" {
            actual.extend(send(
                &canvas,
                &mut state,
                bounds,
                touch::Event::FingerMoved {
                    id: touch::Finger(1),
                    position: moved,
                },
            ));
            actual.extend(send(
                &canvas,
                &mut state,
                bounds,
                touch::Event::FingerPressed {
                    id: touch::Finger(2),
                    position: Point::new(300., 150.),
                },
            ));
            actual.extend(send(
                &canvas,
                &mut state,
                bounds,
                touch::Event::FingerMoved {
                    id: touch::Finger(2),
                    position: Point::new(320., 160.),
                },
            ));
            actual.extend(send(
                &canvas,
                &mut state,
                bounds,
                touch::Event::FingerLifted {
                    id: touch::Finger(2),
                    position: Point::new(320., 160.),
                },
            ));
        }
        actual.extend(send(
            &canvas,
            &mut state,
            bounds,
            if scenario == "lost" {
                touch::Event::FingerLost {
                    id: touch::Finger(1),
                    position: start,
                }
            } else {
                touch::Event::FingerLifted {
                    id: touch::Finger(1),
                    position: start,
                }
            },
        ));
        let points: Vec<_> = actual
            .into_iter()
            .filter_map(|edit| match edit {
                Edit::EquipmentAuthoringPoint(point) => Some(point),
                _ => None,
            })
            .collect();
        if scenario == "tap" {
            assert_eq!(points.len(), 1);
            let world = canvas
                .camera
                .world(Point::new(start.x - bounds.x, start.y - bounds.y), bounds);
            assert!(points[0].distance(world) < 0.001);
        } else {
            assert!(points.is_empty(), "{scenario}: {points:?}");
        }
    }
}

#[test]
fn equipment_trial_touch_drag_cancels_for_pinch_or_lost_finger_without_resuming() {
    use reshiki::graphics::{Graphic, GraphicKind};
    let mut doc = Document::default();
    doc.graphics.push(Graphic::dragged(
        1,
        GraphicKind::Rectangle,
        World::new(-40., -30.),
        World::new(40., 30.),
        Default::default(),
        Default::default(),
        false,
    ));
    let bounds = Rectangle::new(Point::new(20., 50.), iced::Size::new(500., 350.));
    for scenario in ["lift", "lost", "pinch"] {
        let mut canvas = chain_canvas(&doc, ChainMode::Straight);
        canvas.camera.zoom = 2.;
        canvas.guides.rulers = true;
        canvas.equipment_authoring = Some(EquipmentAuthoring {
            trial: Some((1, World::default(), 41)),
            ..Default::default()
        });
        let paper = canvas.guides.paper(bounds);
        let start =
            canvas.camera.screen(World::new(40., 10.), paper) + Vector::new(paper.x, paper.y);
        let moved = start + Vector::new(40., 20.);
        let mut state = State::default();
        assert!(
            send(
                &canvas,
                &mut state,
                bounds,
                touch::Event::FingerPressed {
                    id: touch::Finger(1),
                    position: start
                }
            )
            .is_empty()
        );
        let drag: Vec<_> = send(
            &canvas,
            &mut state,
            bounds,
            touch::Event::FingerMoved {
                id: touch::Finger(1),
                position: moved,
            },
        )
        .into_iter()
        .filter(|edit| !edit.is_hover())
        .collect();
        assert!(
            matches!(drag.as_slice(), [Edit::EquipmentAuthoringTestStart(41),
            Edit::EquipmentAuthoringTest { at, epoch: 41, reach: 7., finish: false }]
            if at.distance(World::new(20., 10.)) < 0.001)
        );
        assert!(state.equipment_trial.is_some());
        if scenario == "lift" {
            let lifted = send(
                &canvas,
                &mut state,
                bounds,
                touch::Event::FingerLifted {
                    id: touch::Finger(1),
                    position: moved,
                },
            );
            assert!(matches!(lifted.last(), Some(Edit::EquipmentAuthoringTest {
                at, epoch: 41, finish: true, .. }) if at.distance(World::new(20., 10.)) < 0.001));
        } else {
            let event = if scenario == "lost" {
                touch::Event::FingerLost {
                    id: touch::Finger(1),
                    position: moved,
                }
            } else {
                touch::Event::FingerPressed {
                    id: touch::Finger(2),
                    position: Point::new(350., 150.),
                }
            };
            let cancelled = send(&canvas, &mut state, bounds, event);
            assert!(matches!(
                cancelled.as_slice(),
                [Edit::EquipmentAuthoringTestCancel(41), Edit::Hover(None)]
            ));
            assert!(state.equipment_trial.is_none());
            if scenario == "pinch" {
                assert!(matches!(
                    send(
                        &canvas,
                        &mut state,
                        bounds,
                        touch::Event::FingerMoved {
                            id: touch::Finger(2),
                            position: Point::new(370., 170.)
                        }
                    )
                    .as_slice(),
                    [Edit::Navigate(Navigation::Pinch { .. }, _)]
                ));
                send(
                    &canvas,
                    &mut state,
                    bounds,
                    touch::Event::FingerLifted {
                        id: touch::Finger(2),
                        position: Point::new(370., 170.),
                    },
                );
                let remaining = send(
                    &canvas,
                    &mut state,
                    bounds,
                    touch::Event::FingerMoved {
                        id: touch::Finger(1),
                        position: moved + Vector::new(30., 0.),
                    },
                );
                assert!(remaining.is_empty());
                assert!(
                    send(
                        &canvas,
                        &mut state,
                        bounds,
                        touch::Event::FingerLifted {
                            id: touch::Finger(1),
                            position: moved
                        }
                    )
                    .is_empty()
                );
            }
        }
        assert!(state.equipment_trial.is_none());
        assert!(state.touch.fingers.is_empty());
        assert!(!state.touch.mouse_down);
    }
}

fn phone_canvas(doc: &Document, tool: Tool) -> MoleculeCanvas<'_> {
    MoleculeCanvas {
        tool,
        phone: true,
        ..chain_canvas(doc, ChainMode::Straight)
    }
}

/// Two atoms 60 px apart and the bond between them.
fn bonded() -> Document {
    let mut doc = Document::default();
    let a = doc.add_atom("C", World::new(-30., 0.));
    let b = doc.add_atom("C", World::new(30., 0.));
    doc.add_bond(a, b, 1, "");
    doc
}

#[test]
fn a_phone_tap_reaches_the_atom_or_bond_it_means() {
    let doc = bonded();
    let bounds = Rectangle::new(Point::new(20., 50.), iced::Size::new(390., 500.));
    for (tool, tap, target) in [
        // Beside an atom, on either side of its bond.
        (Tool::Atom, (-30., 18.), (-30., 0.)),
        (Tool::Select, (-46., 0.), (-30., 0.)),
        // Near the middle of the bond.
        (Tool::Select, (4., 12.), (4., 0.)),
        (Tool::Bond(1), (4., 12.), (4., 0.)),
        // On empty paper.
        (Tool::Atom, (0., 60.), (0., 60.)),
        (Tool::Bond(1), (0., 60.), (0., 60.)),
    ] {
        let mut canvas = phone_canvas(&doc, tool);
        let at = |(x, y)| screen(&canvas, bounds, World::new(x, y));
        let (tap, target) = (at(tap), at(target));
        let paper = canvas.guides.paper(bounds);
        assert!(
            canvas.aim(tap, paper, false).distance(target) < 0.1,
            "{tool:?}"
        );
        // Other layouts keep the exact point.
        canvas.phone = false;
        assert_eq!(canvas.aim(tap, paper, false), tap);
    }
}

#[test]
fn a_phone_bond_drag_starts_at_the_atom_and_other_drags_do_not_jump() {
    let doc = bonded();
    let bounds = Rectangle::new(Point::new(20., 50.), iced::Size::new(390., 500.));
    for (tool, snaps) in [(Tool::Bond(1), true), (Tool::Select, false)] {
        let canvas = phone_canvas(&doc, tool);
        let finger = screen(&canvas, bounds, World::new(-30., 15.));
        let start = canvas.aim(finger, canvas.guides.paper(bounds), true);
        if snaps {
            let atom = screen(&canvas, bounds, World::new(-30., 0.));
            assert!(start.distance(atom) < 0.1);
        } else {
            assert_eq!(start, finger);
        }
    }
}

#[test]
fn a_phone_erases_by_taps_and_never_while_a_finger_moves() {
    let doc = bonded();
    let canvas = phone_canvas(&doc, Tool::Erase);
    let bounds = Rectangle::new(Point::new(20., 50.), iced::Size::new(390., 500.));
    let id = touch::Finger(1);
    let start = screen(&canvas, bounds, World::new(-60., 0.));
    let end = screen(&canvas, bounds, World::new(60., 0.));
    let mut state = State::default();
    // A drag right across the molecule.
    for event in [
        touch::Event::FingerPressed {
            id,
            position: start,
        },
        touch::Event::FingerMoved { id, position: end },
        touch::Event::FingerLifted { id, position: end },
    ] {
        assert!(send(&canvas, &mut state, bounds, event).is_empty());
    }
    let atom = screen(&canvas, bounds, World::new(-30., 0.));
    let pressed = touch::Event::FingerPressed { id, position: atom };
    assert!(send(&canvas, &mut state, bounds, pressed).is_empty());
    let tapped = send(
        &canvas,
        &mut state,
        bounds,
        touch::Event::FingerLifted { id, position: atom },
    );
    assert!(!tapped.is_empty());
}

const PHONE: Rectangle = Rectangle {
    x: 20.,
    y: 50.,
    width: 390.,
    height: 500.,
};

fn pressed(id: u64, position: Point) -> touch::Event {
    let id = touch::Finger(id);
    touch::Event::FingerPressed { id, position }
}
fn moved(id: u64, position: Point) -> touch::Event {
    let id = touch::Finger(id);
    touch::Event::FingerMoved { id, position }
}
fn lifted(id: u64, position: Point) -> touch::Event {
    let id = touch::Finger(id);
    touch::Event::FingerLifted { id, position }
}
fn lost(id: u64, position: Point) -> touch::Event {
    let id = touch::Finger(id);
    touch::Event::FingerLost { id, position }
}

/// No edit beyond hover feedback and moving the view.
fn harmless(edits: &[Edit]) -> bool {
    edits
        .iter()
        .all(|edit| edit.is_hover() || matches!(edit, Edit::Navigate(..)))
}

#[test]
fn a_phone_pinch_whose_second_finger_is_late_never_edits() {
    let doc = bonded();
    for tool in [
        Tool::Atom,
        Tool::Text,
        Tool::Bond(1),
        Tool::Ring,
        Tool::Select,
        Tool::Erase,
    ] {
        let canvas = phone_canvas(&doc, tool);
        // From empty paper, where Atom and Text act on the press, and from an atom.
        for start in [World::new(0., 100.), World::new(-30., 0.)] {
            let start = screen(&canvas, PHONE, start);
            let end = start + Vector::new(30., 0.);
            let second = start + Vector::new(80., 40.);
            let mut state = State::default();
            for event in [
                pressed(1, start),
                moved(1, start + Vector::new(15., 0.)),
                moved(1, end),
                pressed(2, second),
                moved(2, second + Vector::new(20., 20.)),
                lifted(2, second),
                moved(1, start),
                lifted(1, start),
            ] {
                let edits = send(&canvas, &mut state, PHONE, event);
                assert!(harmless(&edits), "{tool:?} {event:?}: {edits:?}");
            }
            assert!(!state.pressed(), "{tool:?}");
        }
    }
}

#[test]
fn a_phone_tap_still_places_an_atom_after_an_ignored_drag() {
    let doc = Document::default();
    let canvas = phone_canvas(&doc, Tool::Atom);
    let at = screen(&canvas, PHONE, World::new(0., 60.));
    let far = at + Vector::new(40., 0.);
    let mut state = State::default();
    for event in [
        pressed(1, at),
        moved(1, far),
        lifted(1, far),
        pressed(2, at),
    ] {
        assert!(harmless(&send(&canvas, &mut state, PHONE, event)));
    }
    let edits = send(&canvas, &mut state, PHONE, lifted(2, at));
    let clicks = edits.iter().filter(|edit| matches!(edit, Edit::Click(_)));
    assert_eq!(clicks.count(), 1, "{edits:?}");
}

#[test]
fn a_finger_lost_on_a_phone_cancels_its_drag() {
    let doc = bonded();
    for tool in [Tool::Bond(1), Tool::Ring, Tool::Select] {
        let canvas = phone_canvas(&doc, tool);
        let start = screen(&canvas, PHONE, World::new(-30., 0.));
        let end = start + Vector::new(0., 60.);
        for cancel in [true, false] {
            let mut state = State::default();
            for event in [
                pressed(1, start),
                moved(1, start + Vector::new(0., 20.)),
                moved(1, end),
            ] {
                assert!(harmless(&send(&canvas, &mut state, PHONE, event)));
            }
            assert!(state.gesture.is_some(), "{tool:?}");
            let last = if cancel { lost(1, end) } else { lifted(1, end) };
            let edits = send(&canvas, &mut state, PHONE, last);
            // The same drag edits when the finger lifts.
            assert_eq!(harmless(&edits), cancel, "{tool:?}: {edits:?}");
            assert!(!state.pressed());
        }
    }
}

#[test]
fn a_new_canvas_scope_drops_a_phone_press_and_its_late_lift() {
    let doc = bonded();
    for drag in [false, true] {
        let mut canvas = phone_canvas(&doc, Tool::Bond(1));
        let start = screen(&canvas, PHONE, World::new(-30., 0.));
        let end = start + Vector::new(0., 60.);
        let mut state = State::default();
        canvas.sync_pointer(&mut state);
        send(&canvas, &mut state, PHONE, pressed(1, start));
        if drag {
            send(&canvas, &mut state, PHONE, moved(1, end));
            assert!(state.gesture.is_some());
        }
        // What the app does when the phone turns or a sheet opens.
        canvas.selection_scope.0 += 1;
        canvas.sync_pointer(&mut state);
        assert!(!state.pressed());
        assert!(state.touch.deadline().is_none());
        for event in [moved(1, end), lifted(1, end)] {
            assert!(send(&canvas, &mut state, PHONE, event).is_empty());
        }
        // The next tap is an ordinary one, not the rest of a pinch.
        send(&canvas, &mut state, PHONE, pressed(2, start));
        assert!(!harmless(&send(
            &canvas,
            &mut state,
            PHONE,
            lifted(2, start)
        )));
    }
}

#[test]
fn a_phone_lift_far_from_its_press_is_not_a_tap() {
    let doc = bonded();
    for tool in [
        Tool::Erase,
        Tool::Atom,
        Tool::Text,
        Tool::Ring,
        Tool::Select,
        Tool::Bond(1),
    ] {
        let mut canvas = phone_canvas(&doc, tool);
        let start = screen(&canvas, PHONE, World::new(-30., 0.));
        let near = start + Vector::new(0., 3.);
        let far = start + Vector::new(0., 50.);
        let mut state = State::default();
        // The browser joins the last move to the lift, after a small move or none.
        for event in [
            pressed(1, start),
            moved(1, near),
            lifted(1, far),
            pressed(2, start),
            lifted(2, far),
        ] {
            let edits = send(&canvas, &mut state, PHONE, event);
            assert!(harmless(&edits), "{tool:?} {event:?}: {edits:?}");
        }
        assert!(!state.pressed(), "{tool:?}");
        assert!(state.touch.deadline().is_none());

        // A finger that only trembles still taps.
        send(&canvas, &mut state, PHONE, pressed(3, start));
        let edits = send(&canvas, &mut state, PHONE, lifted(3, near));
        assert!(!harmless(&edits), "{tool:?}");

        // Elsewhere such a lift still ends a drag.
        if tool == Tool::Bond(1) {
            canvas.phone = false;
            let mut state = State::default();
            send(&canvas, &mut state, PHONE, pressed(1, start));
            let edits = send(&canvas, &mut state, PHONE, lifted(1, far));
            assert!(!harmless(&edits));
        }
    }
}

/// Sends the events and counts the Fits among their edits.
fn fits(
    canvas: &MoleculeCanvas<'_>,
    state: &mut State,
    events: impl IntoIterator<Item = touch::Event>,
) -> usize {
    events
        .into_iter()
        .flat_map(|event| send(canvas, state, PHONE, event))
        .filter(|edit| matches!(edit, Edit::Fit))
        .count()
}

fn tap(at: Point) -> [touch::Event; 2] {
    [pressed(1, at), lifted(1, at)]
}

#[test]
fn a_double_tap_on_empty_phone_paper_fits_once_and_only_in_select() {
    let doc = bonded();
    for (phone, tool) in [
        (true, Tool::Select),
        (true, Tool::Bond(1)),
        (true, Tool::Atom),
        (true, Tool::Ring),
        (true, Tool::Text),
        (true, Tool::Erase),
        (false, Tool::Select),
    ] {
        let mut canvas = phone_canvas(&doc, tool);
        canvas.phone = phone;
        let at = screen(&canvas, PHONE, World::new(0., 100.));
        let mut state = State::default();
        // Fingers rarely land twice on one point. A third tap starts over.
        let taps = [at, at + Vector::new(6., 4.), at];
        let fits = taps.map(|at| fits(&canvas, &mut state, tap(at)));
        let fit = usize::from(phone && tool == Tool::Select);
        assert_eq!(fits, [0, fit, 0], "{phone} {tool:?}");
    }
}

#[test]
fn other_touches_between_two_taps_do_not_fit() {
    let doc = bonded();
    let canvas = phone_canvas(&doc, Tool::Select);
    let at = |x, y| screen(&canvas, PHONE, World::new(x, y));
    let (blank, atom, bond) = (at(0., 100.), at(-30., 0.), at(0., 0.));
    let far = blank + Vector::new(60., 0.);
    let drag = vec![pressed(1, blank), moved(1, far), lifted(1, far)];
    let pinch = vec![
        pressed(1, blank),
        pressed(2, far),
        moved(2, far + Vector::new(20., 0.)),
        lifted(2, far),
        lifted(1, blank),
    ];
    for (name, between) in [
        ("atom", tap(atom).to_vec()),
        ("bond", tap(bond).to_vec()),
        ("drag", drag),
        ("pinch", pinch),
        ("lost", vec![pressed(1, blank), lost(1, blank)]),
    ] {
        let mut state = State::default();
        let events = tap(blank).into_iter().chain(between).chain(tap(blank));
        assert_eq!(fits(&canvas, &mut state, events), 0, "{name}");
    }
    // Two taps on the molecule, or on paper but far apart.
    for (first, second) in [(atom, atom), (bond, bond), (blank, far)] {
        let events = tap(first).into_iter().chain(tap(second));
        assert_eq!(fits(&canvas, &mut State::default(), events), 0);
    }
}

#[test]
fn a_double_tap_fits_after_a_tap_on_the_molecule() {
    let doc = bonded();
    let canvas = phone_canvas(&doc, Tool::Select);
    let at = |x, y| screen(&canvas, PHONE, World::new(x, y));
    for picked in [at(-30., 0.), at(0., 0.)] {
        let mut state = State::default();
        let blank = at(0., 100.);
        // The tap on the atom or bond is not the first of the pair.
        let fits = [picked, blank, blank].map(|at| fits(&canvas, &mut state, tap(at)));
        assert_eq!(fits, [0, 0, 1]);
    }
}
