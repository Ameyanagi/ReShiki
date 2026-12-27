use super::*;
use iced::widget::canvas::Program;

#[test]
fn drawing_cursor_follows_the_crosshair_option() {
    let doc = Document::default();
    let mut canvas = chain_canvas(&doc, ChainMode::Straight);
    let bounds = Rectangle::with_size(iced::Size::new(400., 300.));
    let state = State::default();
    assert!(!canvas.guides.crosshair);
    for (enabled, expected) in [
        (false, mouse::Interaction::Idle),
        (true, mouse::Interaction::Crosshair),
        (false, mouse::Interaction::Idle),
    ] {
        canvas.guides.crosshair = enabled;
        for tool in [Tool::Bond(1), Tool::Atom, Tool::Erase] {
            canvas.tool = tool;
            assert_eq!(
                canvas.mouse_interaction(&state, bounds, mouse::Cursor::Available(bounds.center())),
                expected
            );
            assert_eq!(
                canvas.mouse_interaction(&state, bounds, mouse::Cursor::Unavailable),
                mouse::Interaction::None
            );
        }
    }
}

#[test]
fn bracket_superscript_hit_uses_the_documents_text_size() {
    let mut doc = Document::default();
    doc.drawing_style.font_size_pt = 60.;
    let mut bracket = reshiki::graphics::Graphic::dragged(
        1,
        reshiki::graphics::GraphicKind::Brackets,
        World::default(),
        World::new(80., 60.),
        Default::default(),
        BracketSides::Both,
        false,
    );
    bracket.superscript = Some("XXXXX".into());
    let label = bracket
        .superscript_label(&doc.drawing_style.text_style())
        .unwrap();
    let (lo, hi) = label.ink_boxes().last().copied().unwrap();
    let point = lo.lerp(hi, 0.5);
    assert!(!bracket.hit(point, 0.));
    doc.graphics.push(bracket);
    assert_eq!(hit::hit_object(&doc, point, 0.), Some(1));
}

#[test]
fn unbounded_canvas_edges_accept_input_with_or_without_crosshair() -> Result<(), String> {
    let doc = Document::default();
    let bounds = Rectangle::new(Point::new(20., 50.), iced::Size::new(400., 300.));
    for crosshair in [false, true] {
        let mut canvas = chain_canvas(&doc, ChainMode::Straight);
        canvas.tool = Tool::Atom;
        canvas.guides.crosshair = crosshair;
        assert_eq!(canvas.guides.paper(bounds), bounds);
        for p in [Point::new(21., 51.), Point::new(419., 349.)] {
            let mut state = State::default();
            let cursor = mouse::Cursor::Available(p);
            canvas.update(
                &mut state,
                &Event::Mouse(mouse::Event::CursorMoved { position: p }),
                bounds,
                cursor,
            );
            let action = canvas
                .update(
                    &mut state,
                    &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
                    bounds,
                    cursor,
                )
                .ok_or("Edge click should reach the canvas")?;
            let Some(Edit::Click(world)) = action.into_inner().0 else {
                return Err("Expected atom placement".into());
            };
            let expected = canvas
                .camera
                .world(Point::new(p.x - bounds.x, p.y - bounds.y), bounds);
            assert!(world.distance(expected) < 0.001);
        }
    }
    Ok(())
}

#[test]
fn scroll_pans_both_axes_and_command_or_control_zooms_at_pointer() -> Result<(), String> {
    use iced::keyboard::Modifiers;
    let doc = Document::default();
    let bounds = Rectangle::new(Point::new(20., 50.), iced::Size::new(500., 350.));
    for rulers in [false, true] {
        for zoom in [0.5, 2.] {
            let mut canvas = chain_canvas(&doc, ChainMode::Straight);
            canvas.guides.rulers = rulers;
            canvas.camera.zoom = zoom;
            canvas.camera.center = World::new(1000., -2000.);
            let paper = canvas.guides.paper(bounds);
            let local = Point::new(123., 87.);
            let pointer = Point::new(paper.x + local.x, paper.y + local.y);
            let anchor = canvas.camera.world(local, paper);
            let cursor = mouse::Cursor::Available(pointer);
            for (delta, expected_x, expected_y) in [
                (mouse::ScrollDelta::Pixels { x: 24., y: -18. }, 24., -18.),
                (mouse::ScrollDelta::Lines { x: -2., y: 1. }, -80., 40.),
            ] {
                let mut state = State::default();
                let action = canvas
                    .update(
                        &mut state,
                        &Event::Mouse(mouse::Event::WheelScrolled { delta }),
                        bounds,
                        cursor,
                    )
                    .ok_or("Scroll action")?;
                let Some(Edit::Navigate(Navigation::Pan(pan_delta), offset)) =
                    action.into_inner().0
                else {
                    return Err("Unmodified scroll must pan".into());
                };
                assert_eq!(pan_delta, Vector::new(expected_x, expected_y));
                assert_eq!(
                    offset,
                    Vector::new(local.x - paper.width / 2., local.y - paper.height / 2.)
                );
                let mut moved = canvas.camera;
                moved.navigate(Navigation::Pan(pan_delta), offset, 0.005);
                let position = moved.screen(anchor, paper);
                assert!((position.x - local.x - expected_x).abs() < 0.001);
                assert!((position.y - local.y - expected_y).abs() < 0.001);
                for modifiers in [Modifiers::CTRL, Modifiers::COMMAND] {
                    let mut state = State {
                        modifiers,
                        ..Default::default()
                    };
                    let action = canvas
                        .update(
                            &mut state,
                            &Event::Mouse(mouse::Event::WheelScrolled { delta }),
                            bounds,
                            cursor,
                        )
                        .ok_or("Zoom action")?;
                    let Some(Edit::Navigate(Navigation::Zoom(factor), offset)) =
                        action.into_inner().0
                    else {
                        return Err("Modified scroll must zoom".into());
                    };
                    assert_eq!(
                        offset,
                        Vector::new(local.x - paper.width / 2., local.y - paper.height / 2.)
                    );
                    let mut moved = canvas.camera;
                    let target = moved.navigate(Navigation::Zoom(factor), offset, 0.005);
                    assert!(target.distance(anchor) < 0.001);
                    assert!(moved.world(local, paper).distance(anchor) < 0.001);
                    assert!((factor - 1.) * expected_y > 0.);
                }
            }
        }
    }
    Ok(())
}

#[test]
fn rulers_exclude_editing_and_pointer_coordinates_use_the_inset_paper() {
    let doc = Document::default();
    let canvas = MoleculeCanvas {
        tool: Tool::Atom,
        guides: guides::Guides {
            rulers: true,
            crosshair: true,
            ..Default::default()
        },
        ..chain_canvas(&doc, ChainMode::Straight)
    };
    let bounds = Rectangle::new(Point::new(20., 50.), iced::Size::new(400., 300.));
    let mut state = State::default();
    for p in [Point::new(45., 200.), Point::new(200., 63.)] {
        let cursor = mouse::Cursor::Available(p);
        canvas.update(
            &mut state,
            &Event::Mouse(mouse::Event::CursorMoved { position: p }),
            bounds,
            cursor,
        );
        assert!(
            canvas
                .update(
                    &mut state,
                    &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
                    bounds,
                    cursor
                )
                .is_none()
        );
        assert!(state.gesture.is_none());
    }
    let p = Point::new(239., 213.);
    canvas.update(
        &mut state,
        &Event::Mouse(mouse::Event::CursorMoved { position: p }),
        bounds,
        mouse::Cursor::Available(p),
    );
    let click = canvas
        .update(
            &mut state,
            &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
            bounds,
            mouse::Cursor::Available(p),
        )
        .expect("atom click on paper");
    assert!(matches!(
        click.into_inner().0,
        Some(Edit::Click(World { x: 0., y: 0. }))
    ));
    state.modifiers = iced::keyboard::Modifiers::COMMAND;
    let action = canvas
        .update(
            &mut state,
            &Event::Mouse(mouse::Event::WheelScrolled {
                delta: mouse::ScrollDelta::Lines { x: 0., y: 1. },
            }),
            bounds,
            mouse::Cursor::Available(p),
        )
        .expect("zoom on drawing");
    assert!(matches!(
        action.into_inner().0,
        Some(Edit::Navigate(Navigation::Zoom(_), offset)) if offset == Vector::ZERO
    ));
    canvas.update(
        &mut state,
        &Event::Mouse(mouse::Event::CursorLeft),
        bounds,
        mouse::Cursor::Unavailable,
    );
    assert!(state.cursor.is_none());
}

#[test]
fn one_unchanged_canvas_view_emits_camera_independent_mixed_wheel_packets() {
    let doc = Document::default();
    let bounds = Rectangle::new(Point::new(20., 50.), iced::Size::new(500., 350.));
    for zoom in [0.5, 2.] {
        for pan_first in [false, true] {
            for rulers in [false, true] {
                let mut canvas = chain_canvas(&doc, ChainMode::Straight);
                canvas.guides.rulers = rulers;
                canvas.camera = Camera {
                    center: World::new(1000., -2000.),
                    zoom,
                };
                let paper = canvas.guides.paper(bounds);
                let local = Point::new(123., 87.);
                let pointer = Point::new(paper.x + local.x, paper.y + local.y);
                let offset = Vector::new(local.x - paper.width / 2., local.y - paper.height / 2.);
                let mut state = State {
                    cursor: Some(pointer),
                    ..Default::default()
                };
                let pan = mouse::ScrollDelta::Pixels { x: 42., y: -18. };
                let scale = mouse::ScrollDelta::Pixels { x: 0., y: 45. };
                let mut packets = Vec::new();
                // Match Iced: emit the entire event batch from one immutable
                // view before applying any of its messages to the app camera.
                for is_pan in [pan_first, !pan_first] {
                    let modifiers = if is_pan {
                        iced::keyboard::Modifiers::empty()
                    } else {
                        iced::keyboard::Modifiers::COMMAND
                    };
                    canvas.update(
                        &mut state,
                        &Event::Keyboard(iced::keyboard::Event::ModifiersChanged(modifiers)),
                        bounds,
                        mouse::Cursor::Available(pointer),
                    );
                    let action = canvas
                        .update(
                            &mut state,
                            &Event::Mouse(mouse::Event::WheelScrolled {
                                delta: if is_pan { pan } else { scale },
                            }),
                            bounds,
                            mouse::Cursor::Available(pointer),
                        )
                        .unwrap();
                    let Some(Edit::Navigate(navigation, emitted_offset)) = action.into_inner().0
                    else {
                        panic!("Wheel packet")
                    };
                    assert_eq!(emitted_offset, offset);
                    match navigation {
                        Navigation::Pan(delta) => {
                            assert!(is_pan);
                            assert_eq!(delta, Vector::new(42., -18.));
                        }
                        Navigation::Zoom(factor) => {
                            assert!(!is_pan);
                            assert!((factor - 0.135f32.exp()).abs() < 0.00001);
                        }
                        Navigation::Pinch { .. } => panic!("Wheel input cannot emit a touch pinch"),
                    }
                    packets.push((navigation, emitted_offset));
                }
                assert_eq!(canvas.camera.center, World::new(1000., -2000.));
                assert_eq!(canvas.camera.zoom, zoom);
                let mut current = canvas.camera;
                for (navigation, offset) in packets {
                    let target = current.navigate(navigation, offset, 0.005);
                    assert!(current.screen(target, paper).distance(local) < 0.002);
                }
            }
        }
    }
}

#[test]
fn one_unchanged_canvas_view_emits_pointer_motion_after_wheel_in_screen_coordinates() {
    let doc = Document::default();
    let bounds = Rectangle::new(Point::new(20., 50.), iced::Size::new(500., 350.));
    for zoom in [0.5, 2.] {
        for zooming in [false, true] {
            for keyboard_owned in [false, true] {
                let mut canvas = chain_canvas(&doc, ChainMode::Straight);
                canvas.camera = Camera {
                    center: World::new(10., 20.),
                    zoom,
                };
                canvas.keyboard_target = keyboard_owned.then_some(World::new(900., 800.));
                let paper = canvas.guides.paper(bounds);
                let offset = Vector::new(100., -40.);
                let moved_offset = Vector::new(110., -34.);
                let screen = |offset: Vector| {
                    Point::new(
                        paper.x + paper.width / 2. + offset.x,
                        paper.y + paper.height / 2. + offset.y,
                    )
                };
                let pointer = screen(offset);
                let moved = screen(moved_offset);
                let mut state = State {
                    cursor: Some(pointer),
                    modifiers: if zooming {
                        iced::keyboard::Modifiers::COMMAND
                    } else {
                        iced::keyboard::Modifiers::empty()
                    },
                    ..Default::default()
                };
                let wheel = canvas
                    .update(
                        &mut state,
                        &Event::Mouse(mouse::Event::WheelScrolled {
                            delta: if zooming {
                                mouse::ScrollDelta::Pixels { x: 0., y: 45. }
                            } else {
                                mouse::ScrollDelta::Pixels { x: 42., y: -18. }
                            },
                        }),
                        bounds,
                        mouse::Cursor::Available(pointer),
                    )
                    .unwrap()
                    .into_inner()
                    .0
                    .unwrap();
                let motion = canvas
                    .update(
                        &mut state,
                        &Event::Mouse(mouse::Event::CursorMoved { position: moved }),
                        bounds,
                        mouse::Cursor::Available(moved),
                    )
                    .unwrap()
                    .into_inner()
                    .0
                    .unwrap();
                let Edit::Navigate(navigation, wheel_offset) = wheel else {
                    panic!("Wheel packet")
                };
                let Edit::PointerHover(Some(hover_offset)) = motion else {
                    panic!("Native motion packet")
                };
                assert_eq!(wheel_offset, offset);
                assert_eq!(hover_offset, moved_offset);
                // Both packets came from the unchanged old view. Resolve them
                // only now, in the same order as the application message loop.
                let mut current = canvas.camera;
                current.navigate(navigation, wheel_offset, 0.005);
                let hover = current.pointer(hover_offset);
                let local = Point::new(moved.x - paper.x, moved.y - paper.y);
                assert!(current.screen(hover, paper).distance(local) < 0.001);
                assert!(hover.distance(canvas.camera.pointer(hover_offset)) > 0.1);
            }
        }
    }
}

#[test]
fn free_ring_preset_drag_keeps_its_start_as_rotation_anchor() {
    use iced::keyboard::Modifiers;
    let doc = Document::default();
    let canvas = MoleculeCanvas {
        tool: Tool::RingPreset(reshiki::rings::Preset::ChairUp),
        ..chain_canvas(&doc, ChainMode::Straight)
    };
    let close = |a: World, b: World| a.distance(b) < 0.001;
    let Edit::RingPreset(_, anchor, Some(direction), false, false) =
        pointer_gesture(&canvas, Point::new(200., 150.), Point::new(200., 80.))
    else {
        panic!("a free preset drag must orient the ring");
    };
    assert_eq!(anchor, World::default());
    assert!(close(direction, World::new(0., -70.)));
    // Rotation snaps to 15° steps about the press; Option/Alt rotates freely.
    let end = Point::new(270., 140.);
    let Edit::RingPreset(_, anchor, Some(snapped), false, false) =
        pointer_gesture(&canvas, Point::new(200., 150.), end)
    else {
        panic!("a free preset drag must orient the ring");
    };
    assert_eq!(anchor, World::default());
    let length = 70_f32.hypot(10.);
    let angle = (-15_f32).to_radians();
    assert!(close(
        snapped,
        World::new(length * angle.cos(), length * angle.sin())
    ));
    assert!(matches!(
        pointer_gesture_with(&canvas, Point::new(200., 150.), end, Modifiers::ALT),
        Edit::RingPreset(
            _,
            World { x: 0., y: 0. },
            Some(World { x: 70., y: -10. }),
            true,
            false
        )
    ));
    assert!(doc.atoms.is_empty());
}

#[test]
fn regular_ring_drag_snaps_its_rotation_from_empty_space_and_atoms() {
    use iced::keyboard::Modifiers;
    let mut doc = Document::default();
    let a = doc.add_atom("C", World::new(-100., 0.));
    let b = doc.add_atom("C", World::new(-142., 0.));
    doc.add_bond(a, b, 1, "plain");
    let canvas = MoleculeCanvas {
        tool: Tool::Ring,
        ring_size: 6,
        ..chain_canvas(&doc, ChainMode::Straight)
    };
    let close = |a: World, b: World| a.distance(b) < 0.001;
    let at = |angle: f32, length: f32, origin: World| {
        let angle = angle.to_radians();
        origin.offset(length * angle.cos(), length * angle.sin())
    };
    // Empty canvas: the ring starts at the press; its first bond follows the
    // pointer in 15° steps, and Option/Alt keeps the exact direction.
    let end = Point::new(260., 128.);
    let raw = World::new(60., -22.);
    let Edit::Ring(anchor, Some(snapped)) = pointer_gesture(&canvas, Point::new(200., 150.), end)
    else {
        panic!("a free ring drag must orient the ring");
    };
    assert_eq!(anchor, World::default());
    assert!(close(
        snapped,
        at(-15., raw.distance(World::default()), anchor)
    ));
    assert!(matches!(
        pointer_gesture_with(&canvas, Point::new(200., 150.), end, Modifiers::ALT),
        Edit::Ring(World { x: 0., y: 0. }, Some(direction)) if direction == raw
    ));
    let mut placed = doc.clone();
    let ids =
        reshiki::editing::ring_oriented(&mut placed, anchor, 6, false, 10., Some(snapped)).unwrap();
    let position = |id: u64| placed.atom(id).unwrap().position;
    assert!(close(position(ids[0]), anchor));
    assert!(close(position(ids[1]), at(-15., 42., anchor)));
    // From an atom the ring's direction snaps about the atom itself.
    let origin = doc.atom(a).unwrap().position;
    let Edit::Ring(anchor, Some(snapped)) =
        pointer_gesture(&canvas, Point::new(102., 151.), Point::new(102., 221.))
    else {
        panic!("a ring dragged from an atom must orient the ring");
    };
    assert_eq!(anchor, World::new(-98., 1.));
    let raw = World::new(-98., 71.);
    assert!(close(snapped, at(90., origin.distance(raw), origin)));
    assert!(matches!(
        pointer_gesture_with(&canvas, Point::new(102., 151.), Point::new(102., 221.), Modifiers::ALT),
        Edit::Ring(_, Some(direction)) if direction == raw
    ));
    // A short drag from an off-center press keeps its snapped aim beyond the
    // hit radius of the press, so the model does not treat it as a click.
    let press = World::new(-100., 9.);
    let Edit::Ring(anchor, Some(aim)) =
        pointer_gesture(&canvas, Point::new(100., 159.), Point::new(110.5, 159.))
    else {
        panic!("a short drag from an atom must still orient the ring");
    };
    assert_eq!(anchor, press);
    assert!(aim.distance(press) > 10.);
    assert!((chains::direction(origin, aim).to_degrees() - 45.).abs() < 0.001);
}

#[test]
fn regular_ring_drag_preview_and_release_agree_at_different_zooms() {
    use iced::keyboard::Modifiers;
    let source = reshiki::rings::Preset::Regular.document(42., false);
    let a = source.atom(source.bonds[0].a).unwrap().position;
    let b = source.atom(source.bonds[0].b).unwrap().position;
    let anchor = World::new((a.x + b.x) / 2., (a.y + b.y) / 2.);
    let mut cases = vec![
        (source.clone(), anchor, World::default(), true),
        (
            source,
            anchor,
            World::new(anchor.x * 2., anchor.y * 2.),
            false,
        ),
    ];
    let mut phosphorus = Document::default();
    let p = phosphorus.add_atom("P", World::default());
    let carbon = phosphorus.add_atom("C", World::new(-42., 0.));
    phosphorus.add_bond(p, carbon, 1, "plain");
    cases.push((
        phosphorus.clone(),
        World::default(),
        World::new(40., 0.),
        false,
    ));
    let ligand = phosphorus.add_atom("C", World::new(-75., 28.));
    phosphorus.add_bond(carbon, ligand, 1, "plain");
    let anchor = reshiki::attachments::add(
        &mut phosphorus,
        &[carbon, ligand],
        reshiki::attachments::Kind::MultiCenter,
    )
    .unwrap();
    let metal = phosphorus.add_atom("Fe", World::new(-90., -40.));
    phosphorus.add_bond(anchor, metal, 1, "plain");
    cases.push((phosphorus, World::default(), World::new(40., 0.), false));
    for display in ["bold", "dashed"] {
        let mut styled = Document::default();
        let a = styled.add_atom("C", World::new(-30., 0.));
        let b = styled.add_atom("C", World::new(30., 0.));
        styled.add_bond(a, b, 2, display);
        cases.push((styled, World::default(), World::new(0., 40.), false));
    }
    // Empty canvas, off the 15° grid: snapped, or free with Option/Alt.
    cases.push((
        Document::default(),
        World::default(),
        World::new(40., -11.),
        false,
    ));
    for (zoom, modifiers) in [0.5, 1., 2.5]
        .into_iter()
        .flat_map(|zoom| [(zoom, Modifiers::default()), (zoom, Modifiers::ALT)])
    {
        for (source, anchor, end, rejected) in &cases {
            let mut canvas = chain_canvas(source, ChainMode::Straight);
            canvas.tool = Tool::Ring;
            canvas.ring_size = 6;
            canvas.aromatic_ring = false;
            canvas.camera.zoom = zoom;
            canvas.camera.center = *anchor;
            let start = Point::new(200., 150.);
            let finish = Point::new(
                200. + (end.x - anchor.x) * zoom,
                150. + (end.y - anchor.y) * zoom,
            );
            let Edit::Ring(committed_anchor, committed_direction) =
                pointer_gesture_with(&canvas, start, finish, modifiers)
            else {
                panic!("Ring drag must publish its attachment geometry");
            };
            // The preview's gesture, as `placement.rs` computes it.
            let attached = source.nearest(*anchor, 10. / zoom).is_some()
                || reshiki::editing::nearest_bond(source, *anchor, 10. / zoom).is_some();
            let (preview_anchor, preview_direction) =
                canvas.ring_drag(*anchor, *end, attached, modifiers);
            let mut preview = source.clone();
            let expected = reshiki::editing::ring_oriented(
                &mut preview,
                preview_anchor,
                6,
                false,
                10. / zoom,
                preview_direction,
            );
            let mut committed = source.clone();
            let actual = reshiki::editing::ring_oriented(
                &mut committed,
                committed_anchor,
                6,
                false,
                10. / zoom,
                committed_direction,
            );
            assert_eq!(actual, expected);
            assert_eq!(actual.is_err(), *rejected);
            assert_eq!(committed, preview);
            if *rejected {
                assert_eq!(&preview, source);
            } else {
                assert_eq!(
                    &committed.bonds[..source.bonds.len()],
                    source.bonds.as_slice()
                );
            }
        }
    }
}

#[test]
fn arrow_handle_drag_is_one_edit_and_midpoint_hit_follows_curve() {
    use reshiki::arrows::{ArrowStyle, Preset};
    let mut doc = Document::default();
    doc.arrows.push(reshiki::document::Arrow::new(
        1,
        World::new(-60., 0.),
        World::new(60., 0.),
        Preset::Forward,
        ArrowStyle::default(),
    ));
    let canvas = MoleculeCanvas {
        tool: Tool::Select,
        selected: &[1],
        ..chain_canvas(&doc, ChainMode::Straight)
    };
    assert!(matches!(
        pointer_gesture(&canvas, Point::new(200., 150.), Point::new(200., 95.)),
        Edit::ArrowHandle(1, 2, World { x: 0., y: -55. })
    ));
    assert!(doc.arrows[0].control.is_none());
    doc.arrows[0].edit_handle(2, World::new(0., -55.));
    assert_eq!(hit_object(&doc, World::new(0., -55.), 4.), Some(1));
    assert_eq!(hit_object(&doc, World::new(0., 0.), 4.), None);
    let canvas = MoleculeCanvas {
        tool: Tool::Arrow,
        selected: &[1],
        ..chain_canvas(&doc, ChainMode::Straight)
    };
    assert!(matches!(
        pointer_gesture(&canvas, Point::new(200., 95.), Point::new(200., 95.)),
        Edit::ArrowClick(1)
    ));
    assert!(matches!(
        pointer_gesture(&canvas, Point::new(260., 150.), Point::new(300., 150.)),
        Edit::ArrowHandle(1, 1, World { x: 100., y: 0. })
    ));
}

#[test]
fn mechanism_tangent_drag_preview_release_and_escape_share_fixed_endpoint_geometry() {
    use reshiki::arrows::{ArrowStyle, Preset};
    let mut doc = Document::default();
    doc.arrows.push(reshiki::document::Arrow::new(
        1,
        World::new(-60., 0.),
        World::new(60., 0.),
        Preset::Curved,
        ArrowStyle::default(),
    ));
    let mut canvas = chain_canvas(&doc, ChainMode::Straight);
    canvas.tool = Tool::Select;
    canvas.selected = &[1];
    canvas.camera = Camera {
        center: World::default(),
        zoom: 1.,
    };
    let bounds = Rectangle::new(Point::new(30., 40.), iced::Size::new(400., 300.));
    for index in [3, 4] {
        let from = doc.arrows[0].handles()[index];
        let to = from.offset(-25., -45.);
        let screen = |p| canvas.camera.screen(p, bounds) + iced::Vector::new(bounds.x, bounds.y);
        let cursor = mouse::Cursor::Available(screen(to));
        for cancel in [false, true] {
            let mut state = State::default();
            let mut edits = Vec::new();
            for event in [
                mouse::Event::CursorMoved {
                    position: screen(from),
                },
                mouse::Event::ButtonPressed(mouse::Button::Left),
                mouse::Event::CursorMoved {
                    position: screen(to),
                },
            ] {
                edits.extend(
                    canvas
                        .update(&mut state, &Event::Mouse(event), bounds, cursor)
                        .and_then(|action| action.into_inner().0),
                );
            }
            let preview = canvas.pointer_preview_document(&state, bounds);
            assert_eq!(
                (preview.arrows[0].start, preview.arrows[0].end),
                (doc.arrows[0].start, doc.arrows[0].end)
            );
            assert_eq!(preview.arrows[0].handles()[index], to);
            assert_eq!(doc.arrows[0].cubic, None);
            if cancel {
                let escape = iced::keyboard::Key::Named(iced::keyboard::key::Named::Escape);
                canvas.update(
                    &mut state,
                    &Event::Keyboard(iced::keyboard::Event::KeyPressed {
                        key: escape.clone(),
                        modified_key: escape,
                        physical_key: iced::keyboard::key::Physical::Code(
                            iced::keyboard::key::Code::Escape,
                        ),
                        location: iced::keyboard::Location::Standard,
                        modifiers: Default::default(),
                        text: None,
                        repeat: false,
                    }),
                    bounds,
                    cursor,
                );
                assert!(state.gesture.is_none());
                assert_eq!(canvas.pointer_preview_document(&state, bounds), doc);
            }
            edits.extend(
                canvas
                    .update(
                        &mut state,
                        &Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
                        bounds,
                        cursor,
                    )
                    .and_then(|action| action.into_inner().0),
            );
            let handles: Vec<_> = edits
                .into_iter()
                .filter(|edit| matches!(edit, Edit::ArrowHandle(..)))
                .collect();
            if cancel {
                assert!(handles.is_empty());
            } else {
                let [Edit::ArrowHandle(id, actual_index, p)] = handles.as_slice() else {
                    panic!("Exactly one handle edit");
                };
                assert_eq!((*id, *actual_index, *p), (1, index, to));
                let mut committed = doc.clone();
                committed.arrows[0].edit_handle(*actual_index, *p);
                assert_eq!(committed, preview);
            }
        }
    }
}

#[test]
fn mechanism_tangent_click_does_not_cycle_heads_or_convert_legacy_geometry() {
    use reshiki::arrows::{ArrowStyle, Preset};
    let mut doc = Document::default();
    doc.arrows.push(reshiki::document::Arrow::new(
        1,
        World::new(-60., 0.),
        World::new(60., 0.),
        Preset::Fishhook,
        ArrowStyle::preset(Preset::Fishhook),
    ));
    let mut canvas = chain_canvas(&doc, ChainMode::Straight);
    canvas.tool = Tool::Arrow;
    canvas.selected = &[1];
    canvas.camera = Camera {
        center: World::default(),
        zoom: 1.,
    };
    let bounds = Rectangle::with_size(iced::Size::new(400., 300.));
    for index in [3, 4] {
        let position = canvas.camera.screen(doc.arrows[0].handles()[index], bounds);
        let cursor = mouse::Cursor::Available(position);
        let mut state = State::default();
        for event in [
            mouse::Event::CursorMoved { position },
            mouse::Event::ButtonPressed(mouse::Button::Left),
            mouse::Event::ButtonReleased(mouse::Button::Left),
        ] {
            let edit = canvas
                .update(&mut state, &Event::Mouse(event), bounds, cursor)
                .and_then(|action| action.into_inner().0);
            assert!(!matches!(
                edit,
                Some(Edit::ArrowClick(_) | Edit::ArrowHandle(..))
            ));
        }
        assert_eq!(doc.arrows[0].cubic, None);
    }
}

#[test]
fn template_anchor_preview_hit_tests_atoms_bonds_and_empty_space() {
    use reshiki::templates::Anchor;
    let mut doc = Document::default();
    let a = doc.add_atom("N", World::new(-42., 0.));
    let b = doc.add_atom("C", World::new(42., 0.));
    doc.add_bond(a, b, 1, "plain");
    let preview = TemplateAnchorPreview {
        document: &doc,
        anchor: Anchor::Auto,
        locants: None,
    };
    let bounds = Rectangle::new(Point::new(20., 30.), iced::Size::new(220., 150.));
    let camera = preview.camera(bounds);
    for (point, expected) in [
        (World::new(-42., 0.), Anchor::Atom(a)),
        (World::default(), Anchor::Bond(a, b)),
    ] {
        let p = camera.screen(point, bounds) + Vector::new(bounds.x, bounds.y);
        let action = preview
            .update(
                &mut None,
                &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
                bounds,
                mouse::Cursor::Available(p),
            )
            .unwrap();
        assert_eq!(action.into_inner().0, Some(expected));
    }
    assert!(
        preview
            .update(
                &mut None,
                &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
                bounds,
                mouse::Cursor::Available(Point::new(21., 31.))
            )
            .is_none()
    );
}

#[test]
fn template_source_locants_sit_in_open_gaps_and_join_preview_omits_them() {
    let template = reshiki::templates::LIBRARY
        .iter()
        .find(|t| t.name == "Anthracene")
        .unwrap();
    let doc = &template.document;
    let preview = TemplateAnchorPreview {
        document: doc,
        anchor: reshiki::templates::Anchor::Auto,
        locants: Some(&template.locants),
    };
    let bounds = Rectangle::with_size(iced::Size::new(220., 145.));
    let camera = preview.camera(bounds);
    let labels = preview.locant_labels(camera, bounds);
    assert_eq!(labels.len(), doc.atoms.len());
    // Fusion atoms have three equal 120° gaps; no label may land on bond ink.
    for (locant, p) in &labels {
        for bond in &doc.bonds {
            let a = camera.screen(doc.atom(bond.a).unwrap().position, bounds);
            let b = camera.screen(doc.atom(bond.b).unwrap().position, bounds);
            let (ab, ap) = (b - a, *p - a);
            let t = ((ap.x * ab.x + ap.y * ab.y) / (ab.x * ab.x + ab.y * ab.y)).clamp(0., 1.);
            let gap = (ap - ab * t).x.hypot((ap - ab * t).y);
            assert!(gap > 6., "{locant} is {gap} px from a bond");
        }
    }
    let join_preview = TemplateAnchorPreview {
        locants: None,
        ..preview
    };
    assert!(join_preview.locant_labels(camera, bounds).is_empty());
}

#[test]
fn template_source_locants_clear_atom_labels_and_preview_edges_near_their_atoms() {
    reshiki::style::add_font(
        include_bytes!("../../crates/model/fonts/LiberationSans-Regular.ttf").to_vec(),
    )
    .unwrap();
    let mut failures = Vec::new();
    for template in reshiki::templates::LIBRARY
        .iter()
        .filter(|t| !t.locants.is_empty())
    {
        // Measure labels with a repository font, even on CI machines without Arial.
        let mut doc = template.document.clone();
        doc.drawing_style.font_family = "Liberation Sans".into();
        for style in doc.atoms.iter_mut().filter_map(|a| a.text_style.as_mut()) {
            style.family = "Liberation Sans".into();
        }
        let preview = TemplateAnchorPreview {
            document: &doc,
            anchor: reshiki::templates::Anchor::Auto,
            locants: Some(&template.locants),
        };
        let bounds = Rectangle::with_size(iced::Size::new(220., 145.));
        let camera = preview.camera(bounds);
        let label_boxes: Vec<_> = doc
            .atoms
            .iter()
            .filter_map(|a| reshiki::scene::atom_label_ink_bounds(a, &doc))
            .map(|(lo, hi)| {
                let (lo, hi) = (camera.screen(lo, bounds), camera.screen(hi, bounds));
                Rectangle::new(lo, iced::Size::new(hi.x - lo.x, hi.y - lo.y))
            })
            .collect();
        let labels = preview.locant_labels(camera, bounds);
        assert_eq!(labels.len(), template.locants.len(), "{}", template.name);
        let numbered: Vec<_> = doc
            .atoms
            .iter()
            .filter(|a| template.locants.contains_key(&a.id))
            .collect();
        let boxes: Vec<_> = labels
            .iter()
            .map(|&(locant, p)| {
                // Font-independent upper bound for centered 9 px text.
                let half_width = locant.chars().count() as f32 * 2.75;
                Rectangle::new(
                    Point::new(p.x - half_width, p.y - 4.5),
                    iced::Size::new(half_width * 2., 9.),
                )
            })
            .collect();
        for (i, (&(locant, _), rect)) in labels.iter().zip(&boxes).enumerate() {
            let name = &template.name;
            if !bounds.contains(rect.position())
                || !bounds.contains(Point::new(rect.x + rect.width, rect.y + rect.height))
            {
                failures.push(format!("{name} / {locant}: clipped"));
            }
            if label_boxes.iter().any(|label| rect.intersects(label)) {
                failures.push(format!("{name} / {locant}: covers an atom label"));
            }
            if boxes[i + 1..].iter().any(|other| rect.intersects(other)) {
                failures.push(format!("{name} / {locant}: overlaps another locant"));
            }
            let p = labels[i].1;
            let owner = camera.screen(numbered[i].position, bounds);
            if numbered
                .iter()
                .any(|other| p.distance(camera.screen(other.position, bounds)) < p.distance(owner))
            {
                failures.push(format!("{name} / {locant}: nearer another numbered atom"));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn aromatic_drag_carries_the_same_xyz_as_the_live_preview() -> Result<(), String> {
    use reshiki::projection::growth::{self, Plane};
    let mut doc = reshiki::rings::Preset::Benzene.document(42., false);
    let ids = doc.all_ids();
    reshiki::projection::tilt(&mut doc, &ids, 55., false);
    let atom = doc.atoms.get(1).ok_or("Ring atom")?;
    let plane = Plane::at(&doc, atom.id).ok_or("Plane")?;
    let cursor = plane.outward(84.).ok_or("Cursor")?.position;
    let expected = plane
        .endpoint(cursor, BondDrawing::default())
        .ok_or("Preview")?;
    for tool in [Tool::Atom, Tool::Bond(1)] {
        let mut canvas = chain_canvas(&doc, ChainMode::Straight);
        canvas.tool = tool;
        let press = Point::new(200. + atom.position.x, 150. + atom.position.y);
        let release = Point::new(200. + cursor.x, 150. + cursor.y);
        let Edit::PlaneBond(id, end) = pointer_gesture(&canvas, press, release) else {
            return Err("Expected a bond with retained depth".into());
        };
        assert_eq!(id, atom.id);
        assert_eq!(end, expected);
        assert!(end.depth.abs() > 1.);
        let (preview, added) =
            growth::place(&doc, id, end, "C", reshiki::bonds::BondPreset::Single)?;
        assert_eq!(preview.atom(added).ok_or("Added")?.depth, end.depth);
    }
    // Connecting an existing atom keeps its existing coordinates/depth.
    let (p, target) = bond_target_with(
        &doc,
        atom.position,
        doc.atoms.first().ok_or("Target")?.position,
        Some(atom.id),
        12.,
        BondDrawing::default(),
    );
    assert_eq!(target, doc.atoms.first().map(|a| a.id));
    assert_eq!(p, doc.atoms.first().ok_or("Target")?.position);
    Ok(())
}

#[test]
fn bond_preview_commit_and_cancel_do_not_reuse_another_sources_plane() -> Result<(), String> {
    let mut doc = reshiki::rings::Preset::Benzene.document(42., false);
    let ids = doc.all_ids();
    reshiki::projection::tilt(&mut doc, &ids, 55., false);
    let source = doc.atoms[1].id;
    let origin = doc.atoms[1].position;
    let plane = reshiki::projection::growth::Plane::at(&doc, source).ok_or("Plane")?;
    let cursor = plane.outward(84.).ok_or("Cursor")?.position;
    let expected = plane
        .endpoint(cursor, BondDrawing::default())
        .ok_or("Endpoint")?;
    let other = doc.add_atom("C", World::new(120., -50.));
    let original = doc.clone();
    let bounds = Rectangle::with_size(iced::Size::new(400., 300.));
    let mut canvas = chain_canvas(&doc, ChainMode::Straight);
    canvas.tool = Tool::Atom;
    for cancel in [false, true] {
        let mut state = State {
            gesture: Some(Gesture::Draw {
                start: origin,
                pressed: origin,
                id: Some(source),
                text: None,
            }),
            cursor: Some(canvas.camera.screen(cursor, bounds)),
            ..Default::default()
        };
        let preview = canvas.bonded_atom_preview_document(&state, bounds);
        assert_eq!(
            preview.atoms.last().ok_or("Preview atom")?.depth,
            expected.depth
        );
        if cancel {
            state.end_gesture();
        } else {
            let edit = canvas
                .update(
                    &mut state,
                    &Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
                    bounds,
                    mouse::Cursor::Available(canvas.camera.screen(cursor, bounds)),
                )
                .and_then(|action| action.into_inner().0)
                .ok_or("Release")?;
            assert!(
                matches!(edit, Edit::PlaneBond(id, endpoint) if id == source && endpoint == expected)
            );
        }
        let start = doc.atom(other).ok_or("Other source")?.position;
        let cursor = World::new(180., -80.);
        state.gesture = Some(Gesture::Draw {
            start,
            pressed: start,
            id: Some(other),
            text: None,
        });
        state.cursor = Some(canvas.camera.screen(cursor, bounds));
        let preview = canvas.bonded_atom_preview_document(&state, bounds);
        assert_eq!(preview.atoms.last().ok_or("Other preview atom")?.depth, 0.);
        let edit = canvas
            .update(
                &mut state,
                &Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
                bounds,
                mouse::Cursor::Available(canvas.camera.screen(cursor, bounds)),
            )
            .and_then(|action| action.into_inner().0)
            .ok_or("Other release")?;
        assert!(matches!(edit, Edit::Bond(_, end, Some(id), None)
            if id == other && end == BondDrawing::default().endpoint(start, cursor)));
        assert!(state.gesture.is_none());
    }
    assert_eq!(doc, original);
    Ok(())
}

#[test]
fn r_group_drag_previews_the_label_it_places() -> Result<(), String> {
    use reshiki::atom_text::{Mode, apply};
    let mut doc = Document::default();
    let atom = doc.add_atom("C", World::default());
    let mut canvas = chain_canvas(&doc, ChainMode::Straight);
    canvas.tool = Tool::Atom;
    canvas.element = "*";
    canvas.atom_label = Some("R");
    let bounds = Rectangle::new(Point::ORIGIN, iced::Size::new(400., 300.));
    let (start, end) = (Point::new(200., 150.), Point::new(255., 178.));
    let mut state = State::default();
    for event in [
        mouse::Event::CursorMoved { position: start },
        mouse::Event::ButtonPressed(mouse::Button::Left),
        mouse::Event::CursorMoved { position: end },
    ] {
        canvas.update(
            &mut state,
            &Event::Mouse(event),
            bounds,
            mouse::Cursor::Available(end),
        );
    }
    let Edit::Bond(_, b, Some(_), None) = pointer_gesture(&canvas, start, end) else {
        return Err("Atom drag must create a bond edit".into());
    };
    let (placed, id) = reshiki::editing::add_bonded_atom(&doc, atom, b, None, "*")?;
    assert_eq!(
        canvas.bonded_atom_preview_document(&state, bounds),
        apply(&placed, id, "R", Mode::Text)?
    );
    Ok(())
}

#[test]
fn atom_click_and_drag_use_distinct_edits_and_bond_constraints() -> Result<(), String> {
    let mut doc = Document::default();
    let atom = doc.add_atom("C", World::default());
    let mut canvas = chain_canvas(&doc, ChainMode::Straight);
    canvas.tool = Tool::Atom;
    canvas.element = "O";
    let start = Point::new(200., 150.);
    assert!(matches!(
        pointer_gesture(&canvas, start, start),
        Edit::Click(_)
    ));
    let Edit::Bond(a, b, Some(id), None) = pointer_gesture(&canvas, start, Point::new(255., 178.))
    else {
        return Err("Atom drag must create a bond edit".into());
    };
    assert_eq!(id, atom);
    assert!((a.distance(b) - 42.).abs() < 0.001);
    let angle = (b.y - a.y).atan2(b.x - a.x).to_degrees();
    assert!((angle - 30.).abs() < 0.001);
    let bounds = Rectangle::new(Point::ORIGIN, iced::Size::new(400., 300.));
    let mut state = State {
        modifiers: iced::keyboard::Modifiers::ALT,
        ..Default::default()
    };
    let end = Point::new(255., 178.);
    for event in [
        mouse::Event::CursorMoved { position: start },
        mouse::Event::ButtonPressed(mouse::Button::Left),
        mouse::Event::CursorMoved { position: end },
    ] {
        canvas.update(
            &mut state,
            &Event::Mouse(event),
            bounds,
            mouse::Cursor::Available(end),
        );
    }
    let edit = canvas
        .update(
            &mut state,
            &Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
            bounds,
            mouse::Cursor::Available(end),
        )
        .and_then(|a| a.into_inner().0)
        .ok_or("Missing free drag")?;
    assert!(
        matches!(edit, Edit::Bond(_, p, Some(_), None) if p.distance(World::new(55.,28.)) < 0.001),
        "{edit:?}"
    );
    Ok(())
}

#[test]
fn ring_modifier_draws_a_circle_and_does_not_change_chairs_or_haworth() -> Result<(), String> {
    use reshiki::rings::Preset;
    let modifier = if cfg!(target_os = "macos") {
        iced::keyboard::Modifiers::LOGO
    } else {
        iced::keyboard::Modifiers::CTRL
    };
    let doc = Document::default();
    for (tool, size) in [
        (Tool::Ring, 7),
        (Tool::RingPreset(Preset::Benzene), 6),
        (Tool::RingPreset(Preset::Cyclopentadiene), 5),
    ] {
        let mut canvas = chain_canvas(&doc, ChainMode::Straight);
        canvas.tool = tool;
        canvas.ring_size = 7;
        let bounds = Rectangle::new(Point::ORIGIN, iced::Size::new(400., 300.));
        let p = Point::new(200., 150.);
        let mut state = State {
            modifiers: modifier,
            ..Default::default()
        };
        for event in [
            mouse::Event::CursorMoved { position: p },
            mouse::Event::ButtonPressed(mouse::Button::Left),
        ] {
            canvas.update(
                &mut state,
                &Event::Mouse(event),
                bounds,
                mouse::Cursor::Available(p),
            );
        }
        let edit = canvas
            .update(
                &mut state,
                &Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
                bounds,
                mouse::Cursor::Available(p),
            )
            .and_then(|a| a.into_inner().0)
            .ok_or("Missing ring gesture")?;
        assert!(matches!(edit, Edit::DelocalizedRing(_, _, n) if n == size));
    }
    for preset in [
        Preset::ChairUp,
        Preset::ChairDown,
        Preset::HaworthFive,
        Preset::HaworthSix,
    ] {
        assert_eq!(
            delocalized_ring_size(Tool::RingPreset(preset), 6, modifier),
            None
        );
    }
    assert_eq!(
        delocalized_ring_size(Tool::Ring, 6, iced::keyboard::Modifiers::empty()),
        None
    );
    Ok(())
}

/// A flat Cp ring whose five contacts to Fe are drawn as one centre line.
pub(crate) fn add_cp_ring(doc: &mut Document, center: World) -> (u64, [u64; 5]) {
    let fe = doc.add_atom("Fe", center.offset(0., 120.));
    let ring = std::array::from_fn(|i| {
        let (s, c) = (std::f32::consts::TAU * i as f32 / 5.).sin_cos();
        doc.add_atom("C", center.offset(60. * c, 40. * s))
    });
    doc.atom_mut(ring[0]).unwrap().charge = -1;
    for i in 0..5 {
        doc.add_bond(ring[i], ring[(i + 1) % 5], 4, "plain");
        doc.add_bond(ring[i], fe, 5, "plain");
    }
    (fe, ring)
}

pub(super) fn chain_canvas(doc: &Document, mode: ChainMode) -> MoleculeCanvas<'_> {
    static STYLE: std::sync::LazyLock<GraphicStyle> =
        std::sync::LazyLock::new(GraphicStyle::default);
    MoleculeCanvas {
        pointer: None,
        selection_scope: (0, 0),
        selection_inspector_inset: 0.,
        phone: false,
        inspector_overlay_width: 0.,
        nmr: None,
        color_pick: false,
        locant_highlight: &[],
        ms_label_threshold: 50,
        ms_ion: Default::default(),
        point_highlight: vec![],
        problem_atom: None,
        reaction_preview: None,
        reviewing_pair: false,
        optimizer: None,
        equipment_authoring: None,
        tube_bend: None,
        keyboard_target: None,
        keyboard_marker: false,
        morph: None,
        model_generation: None,
        result_label: None,
        bond_changes: vec![],
        outdated_models: vec![],
        outdated_figures: vec![],
        element: "C",
        atom_label: None,
        joining: None,
        hidden_annotation: None,
        doc,
        selected: &[],
        key_object: &[],
        selected_model_view: None,
        tool: Tool::Chain(mode),
        camera: Camera {
            center: World::default(),
            zoom: 1.,
        },
        grid: false,
        guides: Default::default(),
        smart_guides: true,
        ring_size: 6,
        aromatic_ring: false,
        template_connection: reshiki::templates::Connection::Auto,
        template: None,
        piece: None,
        icon: None,
        connect: None,
        arrows: ArrowOptions {
            preset: Default::default(),
            style: &reshiki::arrows::ArrowStyle::DEFAULT,
            source: None,
            attach_targets: true,
            arc: None,
        },
        graphics: GraphicOptions {
            table_grid: reshiki::graphics::table::editor::DEFAULT_GRID,
            table_cell: None,
            constrain: false,
            arc: Default::default(),
            style: &STYLE,
            point: None,
            phase: Default::default(),
            flipped: false,
            attach: true,
            snap: true,
            bracket_sides: BracketSides::Both,
            superscript: None,
            revision: 0,
            profile_animation: None,
            path_animation: None,
            playback_speed: Default::default(),
        },
        bond_drawing: Default::default(),
        chain_drawing: Default::default(),
    }
}

#[test]
fn mo_diagram_level_click_requires_an_already_selected_diagram_and_no_drag() {
    use reshiki::graphics::{Graphic, MoDiagram};
    use reshiki::orbital_levels::Column;
    use reshiki::qcdata::Spin;
    use std::ops::ControlFlow;

    let mut doc = Document::default();
    let atom = doc.add_atom("C", World::default());
    let id = doc.next_id();
    let mo = MoDiagram::new(
        atom,
        "result".into(),
        vec![Column {
            spin: Spin::Alpha,
            label: String::new(),
            energies_ev: vec![-2., 1.],
            occupations: vec![2., 0.],
            occupied: Some(1),
        }],
    );
    let (w, h) = mo.natural_size(&doc.drawing_style);
    doc.graphics.push(Graphic::mo_diagram(
        id,
        World::new(50., 0.),
        World::new(w, h),
        mo,
        GraphicStyle::default(),
    ));
    let (_, labels) = doc.graphics[0].mo_parts(&doc.drawing_style);
    let point = labels
        .iter()
        .find(|a| a.text.starts_with("HOMO"))
        .unwrap()
        .centre();
    let mut canvas = chain_canvas(&doc, ChainMode::Straight);
    canvas.tool = Tool::Select;
    let mut state = State::default();
    let bounds = Rectangle::with_size(iced::Size::new(800., 600.));
    let selected = [id];
    assert!(
        matches!(canvas.release_move(&mut state, point, vec![id], vec![id], point, bounds), ControlFlow::Continue(Edit::Select(ids)) if ids == selected)
    );
    canvas.selected = &selected;
    assert!(
        matches!(canvas.release_move(&mut state, point, vec![id], vec![id], point, bounds), ControlFlow::Continue(Edit::MoLevelClick(hit, 0, 0)) if hit == id)
    );
    assert!(matches!(
        canvas.release_move(
            &mut state,
            point,
            vec![id],
            vec![id],
            point.offset(30., 0.),
            bounds
        ),
        ControlFlow::Continue(Edit::Move(..))
    ));
}

fn tilt_pointer(
    canvas: &MoleculeCanvas<'_>,
    state: &mut State,
    event: mouse::Event,
) -> Option<Edit> {
    let bounds = Rectangle::new(Point::new(20., 30.), iced::Size::new(400., 300.));
    canvas
        .update(
            state,
            &Event::Mouse(event),
            bounds,
            mouse::Cursor::Unavailable,
        )
        .and_then(|action| action.into_inner().0)
}

#[test]
fn tilt_drag_preserves_partial_selection_and_has_zoom_independent_snapping() -> Result<(), String> {
    let mut doc = Document::default();
    let ring = reshiki::editing::ring(&mut doc, World::default(), 6, true, 5.);
    let selected: Vec<_> = ring.iter().take(3).copied().collect();
    let atom = doc
        .atom(*selected.first().ok_or("selected atom")?)
        .ok_or("atom")?;
    let before = doc.clone();
    for zoom in [0.5, 1., 2.] {
        let mut canvas = chain_canvas(&doc, ChainMode::Straight);
        canvas.tool = Tool::Tilt;
        canvas.selected = &selected;
        canvas.camera.zoom = zoom;
        let mut state = State {
            modifiers: iced::keyboard::Modifiers::SHIFT,
            ..Default::default()
        };
        let start = Point::new(220. + atom.position.x * zoom, 180. + atom.position.y * zoom);
        tilt_pointer(
            &canvas,
            &mut state,
            mouse::Event::CursorMoved { position: start },
        );
        tilt_pointer(
            &canvas,
            &mut state,
            mouse::Event::ButtonPressed(mouse::Button::Left),
        );
        assert!(matches!(&state.gesture, Some(Gesture::Tilt(drag)) if drag.ids == selected));
        let end = Point::new(start.x + 36., start.y - 26.);
        let motion = tilt_pointer(
            &canvas,
            &mut state,
            mouse::Event::CursorMoved { position: end },
        );
        assert!(motion.is_none(), "Motion must only redraw the preview");
        assert_eq!(doc, before);
        let edit = tilt_pointer(
            &canvas,
            &mut state,
            mouse::Event::ButtonReleased(mouse::Button::Left),
        );
        assert!(matches!(edit, Some(Edit::Tilt { ids, x: 15., y: 15. }) if ids == selected));
        assert!(state.gesture.is_none());
    }
    Ok(())
}

#[test]
fn tilt_click_selects_a_molecule_without_rotating_and_blank_drag_selects() -> Result<(), String> {
    let mut doc = Document::default();
    let a = doc.add_atom("N", World::new(-30., 0.));
    let b = doc.add_atom("C", World::new(30., 0.));
    doc.add_bond(a, b, 1, "plain");
    let mut canvas = chain_canvas(&doc, ChainMode::Straight);
    canvas.tool = Tool::Tilt;
    let mut state = State::default();
    for (start, end, expected) in [
        (Point::new(190., 180.), Point::new(191., 180.), vec![a, b]),
        (Point::new(170., 145.), Point::new(270., 210.), vec![a, b]),
        (Point::new(350., 300.), Point::new(350., 300.), vec![]),
    ] {
        tilt_pointer(
            &canvas,
            &mut state,
            mouse::Event::CursorMoved { position: start },
        );
        tilt_pointer(
            &canvas,
            &mut state,
            mouse::Event::ButtonPressed(mouse::Button::Left),
        );
        tilt_pointer(
            &canvas,
            &mut state,
            mouse::Event::CursorMoved { position: end },
        );
        let edit = tilt_pointer(
            &canvas,
            &mut state,
            mouse::Event::ButtonReleased(mouse::Button::Left),
        )
        .ok_or("selection edit")?;
        let Edit::Select(mut ids) = edit else {
            return Err("A click must not rotate".into());
        };
        ids.sort_unstable();
        assert_eq!(ids, expected);
    }
    Ok(())
}

#[test]
fn tilt_drag_on_a_molecule_shown_in_3d_or_both_tilts_it() {
    use reshiki::models3d::Display;
    for display in [Display::Both, Display::ThreeD] {
        let (doc, molecule, drawn) = tilt::shown(display);
        let mut canvas = chain_canvas(&doc, ChainMode::Straight);
        canvas.tool = Tool::Tilt;
        let mixed = [molecule, drawn].concat();
        for (selected, expected) in [
            (&[][..], &molecule[..]),
            (&molecule[..], &molecule[..]),
            (&mixed[..], &mixed[..]),
        ] {
            canvas.selected = selected;
            let mut state = State::default();
            for event in [
                mouse::Event::CursorMoved {
                    position: Point::new(200., 180.),
                },
                mouse::Event::ButtonPressed(mouse::Button::Left),
                mouse::Event::CursorMoved {
                    position: Point::new(230., 200.),
                },
            ] {
                tilt_pointer(&canvas, &mut state, event);
            }
            let edit = tilt_pointer(
                &canvas,
                &mut state,
                mouse::Event::ButtonReleased(mouse::Button::Left),
            );
            let Some(Edit::Tilt { mut ids, x, y }) = edit else {
                panic!("{display:?} {selected:?}: expected a tilt, got {edit:?}");
            };
            ids.sort_unstable();
            // Pressing a drawn atom of a molecule shown as Both tilts that atom,
            // which turns its whole model.
            if display == Display::Both && selected.is_empty() {
                assert!(!ids.is_empty() && ids.iter().all(|id| molecule.contains(id)));
            } else {
                assert_eq!(ids, expected, "{display:?}");
            }
            assert_eq!((x, y), (-10., 15.));
        }
    }
}

#[test]
fn aromatic_ring_interior_opens_its_menu_and_starts_tilt_without_prior_selection()
-> Result<(), String> {
    let mut doc = Document::default();
    let mut ids = reshiki::editing::ring(&mut doc, World::default(), 6, true, 5.);
    ids.sort_unstable();
    let mut canvas = chain_canvas(&doc, ChainMode::Straight);
    canvas.tool = Tool::Tilt;
    let mut state = State::default();
    let center = Point::new(220., 180.);
    tilt_pointer(
        &canvas,
        &mut state,
        mouse::Event::CursorMoved { position: center },
    );
    let edit = tilt_pointer(
        &canvas,
        &mut state,
        mouse::Event::ButtonPressed(mouse::Button::Right),
    )
    .ok_or("context menu")?;
    let Edit::ContextMenu { mut selected, .. } = edit else {
        return Err("Expected context menu".into());
    };
    selected.sort_unstable();
    assert_eq!(selected, ids);
    tilt_pointer(
        &canvas,
        &mut state,
        mouse::Event::ButtonPressed(mouse::Button::Left),
    );
    let Some(Gesture::Tilt(drag)) = &state.gesture else {
        return Err("Expected tilt from ring interior".into());
    };
    let mut selected = drag.ids.clone();
    selected.sort_unstable();
    assert_eq!(selected, ids);
    Ok(())
}

#[test]
fn tilt_cancel_focus_loss_outside_release_and_tool_switch_do_not_commit() {
    let doc = reshiki::rings::Preset::Regular.document(42., false);
    let selected = doc.all_ids();
    let mut canvas = chain_canvas(&doc, ChainMode::Straight);
    canvas.tool = Tool::Tilt;
    canvas.selected = &selected;
    let bounds = Rectangle::new(Point::new(20., 30.), iced::Size::new(400., 300.));
    for cancel in [
        Event::Keyboard(iced::keyboard::Event::KeyPressed {
            key: iced::keyboard::Key::Named(iced::keyboard::key::Named::Escape),
            modified_key: iced::keyboard::Key::Named(iced::keyboard::key::Named::Escape),
            physical_key: iced::keyboard::key::Physical::Code(iced::keyboard::key::Code::Escape),
            location: iced::keyboard::Location::Standard,
            modifiers: iced::keyboard::Modifiers::empty(),
            text: None,
            repeat: false,
        }),
        Event::Window(iced::window::Event::Unfocused),
    ] {
        let mut state = State {
            gesture: Some(Gesture::Tilt(tilt::TiltDrag {
                ids: selected.clone(),
                start: Point::new(200., 150.),
            })),
            cursor: Some(Point::new(250., 160.)),
            ..Default::default()
        };
        canvas.update(&mut state, &cancel, bounds, mouse::Cursor::Unavailable);
        assert!(state.gesture.is_none());
        assert!(
            tilt_pointer(
                &canvas,
                &mut state,
                mouse::Event::ButtonReleased(mouse::Button::Left)
            )
            .is_none()
        );
    }
    for (tool, position) in [
        (Tool::Tilt, Point::new(500., 150.)),
        (Tool::Select, Point::new(250., 160.)),
    ] {
        canvas.tool = tool;
        let mut state = State {
            gesture: Some(Gesture::Tilt(tilt::TiltDrag {
                ids: selected.clone(),
                start: Point::new(200., 150.),
            })),
            cursor: Some(position),
            ..Default::default()
        };
        assert!(
            tilt_pointer(
                &canvas,
                &mut state,
                mouse::Event::ButtonReleased(mouse::Button::Left)
            )
            .is_none()
        );
        assert!(state.gesture.is_none());
    }
}

#[test]
fn dragging_redraws_the_canvas_without_publishing_intermediate_application_updates() {
    let mut doc = Document::default();
    let atom = doc.add_atom("C", World::default());
    let mut canvas = chain_canvas(&doc, ChainMode::Straight);
    canvas.tool = Tool::Select;
    let bounds = Rectangle::with_size(iced::Size::new(400., 300.));
    let mut state = State::default();
    let start = Point::new(200., 150.);
    let end = Point::new(260., 180.);
    let cursor = mouse::Cursor::Available(end);
    canvas.update(
        &mut state,
        &Event::Mouse(mouse::Event::CursorMoved { position: start }),
        bounds,
        cursor,
    );
    canvas.update(
        &mut state,
        &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
        bounds,
        cursor,
    );
    for x in 201..=260 {
        let action = canvas
            .update(
                &mut state,
                &Event::Mouse(mouse::Event::CursorMoved {
                    position: Point::new(x as f32, 180.),
                }),
                bounds,
                cursor,
            )
            .unwrap();
        assert!(action.into_inner().0.is_none());
    }
    let action = canvas
        .update(
            &mut state,
            &Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
            bounds,
            cursor,
        )
        .unwrap();
    assert!(matches!(action.into_inner().0, Some(Edit::Move(ids, 60., 30.)) if ids == vec![atom]));
    assert_eq!(doc.atom(atom).unwrap().position, World::default());
}

#[test]
fn centroid_drag_moves_ligand_and_point_edit_mode_moves_only_the_point() -> Result<(), String> {
    let mut doc = Document::default();
    let metal = doc.add_atom("Fe", World::default());
    let (doc, _) = reshiki::hotkeys::atom_edit(&doc, metal, "j", 42.).ok_or("Shortcut")??;
    let anchor = doc
        .atoms
        .iter()
        .find(|a| a.attachment.is_some())
        .ok_or("Point")?;
    let mut canvas = chain_canvas(&doc, ChainMode::Straight);
    let bounds = Rectangle::with_size(iced::Size::new(400., 300.));
    let start = canvas.camera.screen(anchor.position, bounds);
    let end = Point::new(start.x + 35., start.y + 25.);
    for tool in [Tool::Select, Tool::EditPoints] {
        canvas.tool = tool;
        let mut state = State {
            modifiers: iced::keyboard::Modifiers::ALT,
            ..Default::default()
        };
        canvas.update(
            &mut state,
            &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
            bounds,
            mouse::Cursor::Available(start),
        );
        let Some(Gesture::Move {
            ids: preview_ids, ..
        }) = &state.gesture
        else {
            return Err("Missing drag preview".into());
        };
        let preview_ids = preview_ids.clone();
        let result = canvas
            .update(
                &mut state,
                &Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
                bounds,
                mouse::Cursor::Available(end),
            )
            .and_then(|action| action.into_inner().0)
            .ok_or("Missing move")?;
        let Edit::Move(ids, dx, dy) = result else {
            return Err("Expected move".into());
        };
        assert_eq!(ids, preview_ids);
        assert!((dx - 35.).abs() < 0.001 && (dy - 25.).abs() < 0.001);
        if tool == Tool::Select {
            assert_eq!(ids.len(), 6);
            assert!(anchor.centroid.iter().all(|id| ids.contains(id)));
            assert!(!ids.contains(&metal));
        } else {
            assert_eq!(ids, vec![anchor.id]);
        }
        let mut preview = doc.clone();
        preview.translate(&preview_ids, dx, dy);
        let mut committed = doc.clone();
        committed.translate(&ids, dx, dy);
        assert_eq!(preview, committed);
        assert_eq!(committed.atom(metal), doc.atom(metal));
    }
    Ok(())
}

#[test]
fn bonded_move_release_uses_constraints_and_live_option_override() -> Result<(), String> {
    let mut doc = Document::default();
    let a = doc.add_atom("C", World::default());
    let b = doc.add_atom("O", World::new(42., 0.));
    doc.add_bond(a, b, 1, "plain");
    let mut canvas = chain_canvas(&doc, ChainMode::Straight);
    canvas.tool = Tool::Select;
    let bounds = Rectangle::with_size(iced::Size::new(400., 300.));
    for free in [false, true] {
        let mut state = State {
            gesture: Some(Gesture::Move {
                start: World::new(44., 1.),
                ids: vec![b],
                clicked: vec![b],
            }),
            ..Default::default()
        };
        let end = Point::new(279., 183.);
        if free {
            canvas.update(
                &mut state,
                &Event::Keyboard(iced::keyboard::Event::ModifiersChanged(
                    iced::keyboard::Modifiers::ALT,
                )),
                bounds,
                mouse::Cursor::Available(end),
            );
        }
        let result = canvas
            .update(
                &mut state,
                &Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
                bounds,
                mouse::Cursor::Available(end),
            )
            .and_then(|action| action.into_inner().0)
            .ok_or("Missing release edit")?;
        let Edit::Move(ids, dx, dy) = result else {
            return Err("Expected movement".into());
        };
        let requested = World::new(35., 32.);
        let preview = movement::delta(
            &doc,
            &[b],
            requested,
            canvas.bond_drawing.unconstrained(free),
        );
        assert_eq!(ids, vec![b]);
        assert_eq!(World::new(dx, dy), preview);
        if free {
            assert_eq!(preview, requested);
        } else {
            assert!((World::new(42. + dx, dy).distance(World::default()) - 42.).abs() < 0.001);
        }
    }
    assert_eq!(doc.atom(b).ok_or("atom")?.position, World::new(42., 0.));
    Ok(())
}

#[test]
fn secondary_click_selects_its_target_and_preserves_an_existing_multi_selection() {
    let mut doc = Document::default();
    let a = doc.add_atom("C", World::default());
    let b = doc.add_atom("N", World::new(60., 0.));
    let mut canvas = chain_canvas(&doc, ChainMode::Straight);
    canvas.tool = Tool::Select;
    let selected = [a, b];
    canvas.selected = &selected;
    let bounds = Rectangle::with_size(iced::Size::new(400., 300.));
    let mut state = State::default();
    for (point, expected, expected_hit) in [
        (Point::new(200., 150.), vec![a, b], vec![a]),
        (Point::new(350., 250.), vec![], vec![]),
    ] {
        let cursor = mouse::Cursor::Available(point);
        canvas.update(
            &mut state,
            &Event::Mouse(mouse::Event::CursorMoved { position: point }),
            bounds,
            cursor,
        );
        let action = canvas
            .update(
                &mut state,
                &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)),
                bounds,
                cursor,
            )
            .unwrap();
        assert!(
            matches!(action.into_inner().0, Some(Edit::ContextMenu { selected, position, hit, .. }) if selected == expected && position == point && hit == expected_hit)
        );
        assert!(state.gesture.is_none());
    }
}

#[test]
fn auto_chain_held_press_previews_only_start_but_click_commits_hexane() {
    let doc = Document::default();
    let canvas = chain_canvas(&doc, ChainMode::Straight);
    let bounds = Rectangle::with_size(iced::Size::new(400., 300.));
    let cursor = mouse::Cursor::Available(Point::new(200., 150.));
    let mut state = State::default();
    canvas.update(
        &mut state,
        &Event::Mouse(mouse::Event::CursorMoved {
            position: Point::new(200., 150.),
        }),
        bounds,
        cursor,
    );
    canvas.update(
        &mut state,
        &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
        bounds,
        cursor,
    );
    let Some(Gesture::Chain {
        start,
        pressed,
        points,
        snaking,
        dragged,
        ..
    }) = &state.gesture
    else {
        panic!("Held chain press")
    };
    let (preview, target) = canvas.chain_plan(
        (*start, *pressed),
        (None, None),
        points,
        (*snaking, *dragged, true),
        *pressed,
        state.modifiers,
    );
    assert_eq!(preview, vec![*start]);
    assert_eq!(target, None);
    for (distance, count) in [(40., 2), (75., 3), (110., 4)] {
        let (preview, _) = canvas.chain_plan(
            (*start, *pressed),
            (None, None),
            points,
            (false, true, true),
            start.offset(distance, 0.),
            state.modifiers,
        );
        assert_eq!(preview.len(), count);
    }
    let edit = canvas
        .update(
            &mut state,
            &Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
            bounds,
            cursor,
        )
        .unwrap()
        .into_inner()
        .0
        .unwrap();
    let Edit::Chain {
        points,
        source,
        target,
        ..
    } = edit
    else {
        panic!("Click chain")
    };
    assert_eq!(points.len(), 6);
    let (committed, _) = chains::place(&doc, &points, source, target, 8.).unwrap();
    let molecule = reshiki::chemistry::document::prepare(&committed).unwrap();
    let facts = molecule.state.graph.atom_facts().unwrap();
    assert_eq!(
        reshiki::chemistry::properties(&facts).unwrap().formula,
        "C6H14"
    );
}

#[test]
fn chain_click_and_fast_drag_keep_attachment_count_and_preview_geometry() {
    let mut doc = Document::default();
    let source = doc.add_atom("N", World::new(-120., 0.));
    let target = doc.add_atom("O", World::new(120., 0.));
    let mut canvas = chain_canvas(&doc, ChainMode::Straight);
    canvas.chain_drawing.atoms = Some(7);
    let Edit::Chain {
        points,
        source: a,
        source_text: None,
        target: b,
    } = pointer_gesture(&canvas, Point::new(80., 150.), Point::new(320., 150.))
    else {
        panic!("chain gesture")
    };
    assert_eq!((a, b), (Some(source), Some(target)));
    assert_eq!(points.len(), 7);
    let (preview, preview_target) = canvas.chain_plan(
        (World::new(-120., 0.), World::new(-120., 0.)),
        (Some(source), None),
        &[World::new(-120., 0.)],
        (false, true, true),
        World::new(120., 0.),
        iced::keyboard::Modifiers::empty(),
    );
    assert_eq!(preview, points);
    assert_eq!(preview_target, b);
    canvas.chain_drawing.atoms = Some(4);
    let Edit::Chain {
        points,
        source: a,
        source_text: None,
        target: b,
    } = pointer_gesture(&canvas, Point::new(84., 153.), Point::new(84., 153.))
    else {
        panic!("attached click")
    };
    assert_eq!(a, Some(source));
    assert_eq!(b, None);
    assert_eq!(points.len(), 4);
    assert_eq!(points[0], doc.atom(source).unwrap().position);

    let initial = chains::straight(
        World::default(),
        World::new(200., 0.),
        false,
        BondDrawing::default(),
        ChainDrawing {
            atoms: Some(6),
            ..Default::default()
        },
        false,
    );
    let (doc, ids) = chains::place(&Document::default(), &initial, None, None, 8.).unwrap();
    let canvas = chain_canvas(&doc, ChainMode::Straight);
    let last = *initial.last().unwrap();
    let (extension, _) = canvas.chain_plan(
        (last, last),
        (ids.last().copied(), None),
        &[last],
        (false, false, false),
        last,
        iced::keyboard::Modifiers::empty(),
    );
    assert_eq!(extension.len(), 6);
    assert!(extension.iter().all(|p| p.y.abs() <= 21.001));
    assert!(extension.windows(2).all(|p| p[1].x > p[0].x));
}

#[test]
fn snaking_gesture_bends_with_control_and_cancels_on_focus_loss() {
    let doc = Document::default();
    let canvas = chain_canvas(&doc, ChainMode::Straight);
    let bounds = Rectangle::new(Point::ORIGIN, iced::Size::new(600., 500.));
    let mut state = State::default();
    let positions = [
        Point::new(100., 280.),
        Point::new(325., 280.),
        Point::new(325., 80.),
    ];
    let cursor = mouse::Cursor::Available(positions[2]);
    canvas.update(
        &mut state,
        &Event::Mouse(mouse::Event::CursorMoved {
            position: positions[0],
        }),
        bounds,
        cursor,
    );
    canvas.update(
        &mut state,
        &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
        bounds,
        cursor,
    );
    canvas.update(
        &mut state,
        &Event::Mouse(mouse::Event::CursorMoved {
            position: positions[1],
        }),
        bounds,
        cursor,
    );
    canvas.update(
        &mut state,
        &Event::Keyboard(iced::keyboard::Event::ModifiersChanged(
            iced::keyboard::Modifiers::CTRL,
        )),
        bounds,
        cursor,
    );
    canvas.update(
        &mut state,
        &Event::Mouse(mouse::Event::CursorMoved {
            position: positions[2],
        }),
        bounds,
        cursor,
    );
    let Some(Gesture::Chain {
        points, snaking, ..
    }) = &state.gesture
    else {
        panic!()
    };
    assert!(*snaking);
    assert!(points.len() > 7);
    assert!(points.last().unwrap().y < -100.);
    canvas.update(
        &mut state,
        &Event::Window(iced::window::Event::Unfocused),
        bounds,
        cursor,
    );
    assert!(
        canvas
            .update(
                &mut state,
                &Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
                bounds,
                cursor
            )
            .is_none()
    );
    assert!(doc.atoms.is_empty());
}

#[test]
fn attachment_bond_drag_reaches_beyond_the_ring_and_snaps_to_metal() -> Result<(), String> {
    let mut doc = Document::default();
    let members = reshiki::editing::ring(&mut doc, World::new(0., 0.), 6, true, 5.);
    let point =
        reshiki::attachments::add(&mut doc, &members, reshiki::attachments::Kind::MultiCenter)?;
    let start = doc.atom(point).ok_or("Missing attachment")?.position;
    let settings = BondDrawing::default();
    for degrees in (0..360).step_by(30) {
        let angle = (degrees as f32).to_radians();
        let cursor = start.offset(126. * angle.cos(), 126. * angle.sin());
        let (end, target) = bond_target_with(&doc, start, cursor, Some(point), 8., settings);
        assert!(target.is_none());
        assert!((end.distance(start) - 126.).abs() < 0.01);
    }
    let metal = doc.add_atom("Fe", start.offset(110., 91.));
    let target = doc.atom(metal).ok_or("Missing metal")?.position;
    assert_eq!(
        bond_target_with(&doc, start, target, Some(point), 8., settings),
        (target, Some(metal))
    );
    assert_eq!(
        bond_target_with(&doc, target, start, Some(metal), 8., settings),
        (start, Some(point))
    );
    assert!(settings.fixed_length);
    Ok(())
}

#[test]
fn alt_temporarily_frees_bond_constraints_without_changing_tool_preferences() {
    let doc = Document::default();
    let mut canvas = chain_canvas(&doc, ChainMode::Straight);
    canvas.tool = Tool::Bond(1);
    let bounds = Rectangle::new(Point::ORIGIN, iced::Size::new(400., 300.));
    let mut state = State::default();
    let start = Point::new(120., 150.);
    let end = Point::new(246., 202.);
    let cursor = mouse::Cursor::Available(end);
    canvas.update(
        &mut state,
        &Event::Keyboard(iced::keyboard::Event::ModifiersChanged(
            iced::keyboard::Modifiers::ALT,
        )),
        bounds,
        cursor,
    );
    for event in [
        mouse::Event::CursorMoved { position: start },
        mouse::Event::ButtonPressed(mouse::Button::Left),
        mouse::Event::CursorMoved { position: end },
    ] {
        canvas.update(&mut state, &Event::Mouse(event), bounds, cursor);
    }
    let edit = canvas
        .update(
            &mut state,
            &Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
            bounds,
            cursor,
        )
        .unwrap()
        .into_inner()
        .0
        .unwrap();
    let Edit::Bond(a, b, None, None) = edit else {
        panic!()
    };
    assert_eq!(a, World::new(-80., 0.));
    assert_eq!(b, World::new(46., 52.));
    assert!(canvas.bond_drawing.fixed_length && canvas.bond_drawing.fixed_angles);
}

#[test]
fn freeform_selection_tracks_events_adds_subtracts_and_cancels() {
    let mut doc = Document::default();
    doc.add_atom("C", World::new(-50., 0.));
    doc.add_atom("O", World::new(50., 0.));
    let canvas = MoleculeCanvas {
        selected: &[2],
        tool: Tool::Lasso,
        ..chain_canvas(&doc, ChainMode::Straight)
    };
    let bounds = Rectangle::new(Point::ORIGIN, iced::Size::new(400., 300.));
    let points = [
        Point::new(100., 100.),
        Point::new(190., 100.),
        Point::new(190., 190.),
        Point::new(100., 190.),
        Point::new(100., 100.),
    ];
    for (mods, expected) in [
        (iced::keyboard::Modifiers::empty(), vec![1]),
        (iced::keyboard::Modifiers::SHIFT, vec![2, 1]),
    ] {
        let mut state = State {
            modifiers: mods,
            ..Default::default()
        };
        for (i, p) in points.iter().enumerate() {
            canvas.update(
                &mut state,
                &Event::Mouse(mouse::Event::CursorMoved { position: *p }),
                bounds,
                mouse::Cursor::Available(*p),
            );
            if i == 0 {
                canvas.update(
                    &mut state,
                    &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
                    bounds,
                    mouse::Cursor::Available(*p),
                );
            }
        }
        let result = canvas
            .update(
                &mut state,
                &Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
                bounds,
                mouse::Cursor::Available(points[0]),
            )
            .unwrap()
            .into_inner()
            .0
            .unwrap();
        let Edit::Select(ids) = result else {
            panic!("expected region selection")
        };
        assert_eq!(ids, expected);
    }
    assert_eq!(
        region_selection(
            &doc,
            &[1, 2],
            &[
                World::new(-100., -50.),
                World::new(0., -50.),
                World::new(0., 50.),
                World::new(-100., 50.)
            ],
            iced::keyboard::Modifiers::ALT
        ),
        vec![2]
    );
    let mut state = State {
        gesture: Some(Gesture::Lasso {
            points: vec![World::default()],
        }),
        ..Default::default()
    };
    canvas.update(
        &mut state,
        &Event::Window(iced::window::Event::Unfocused),
        bounds,
        mouse::Cursor::Unavailable,
    );
    assert!(state.gesture.is_none());
    assert_eq!(doc.atoms.len(), 2);
}

#[test]
fn shift_box_and_lasso_toggle_and_alt_subtracts_only() {
    let mut doc = Document::default();
    let a = doc.add_atom("C", World::new(-60., 0.));
    let b = doc.add_atom("O", World::new(0., 0.));
    let c = doc.add_atom("N", World::new(60., 0.));
    let bounds = Rectangle::new(Point::ORIGIN, iced::Size::new(400., 300.));
    let drag_region = |tool, selected: &[u64], mods, from: World, to: World| {
        let canvas = MoleculeCanvas {
            selected,
            tool,
            ..chain_canvas(&doc, ChainMode::Straight)
        };
        let p0 = canvas.camera.screen(from, bounds);
        let p1 = canvas.camera.screen(World::new(to.x, from.y), bounds);
        let p2 = canvas.camera.screen(to, bounds);
        let p3 = canvas.camera.screen(World::new(from.x, to.y), bounds);
        let mut state = State {
            modifiers: mods,
            ..Default::default()
        };
        canvas.update(
            &mut state,
            &Event::Mouse(mouse::Event::CursorMoved { position: p0 }),
            bounds,
            mouse::Cursor::Available(p0),
        );
        canvas.update(
            &mut state,
            &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
            bounds,
            mouse::Cursor::Available(p0),
        );
        let path: &[Point] = match tool {
            Tool::Select => &[p2],
            Tool::Lasso => &[p1, p2, p3, p0],
            _ => unreachable!(),
        };
        for p in path {
            canvas.update(
                &mut state,
                &Event::Mouse(mouse::Event::CursorMoved { position: *p }),
                bounds,
                mouse::Cursor::Available(*p),
            );
        }
        let preview = canvas.region_preview(&state, bounds);
        let last = *path.last().unwrap();
        let Edit::Select(ids) = canvas
            .update(
                &mut state,
                &Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
                bounds,
                mouse::Cursor::Available(last),
            )
            .unwrap()
            .into_inner()
            .0
            .unwrap()
        else {
            panic!("expected region selection")
        };
        assert_eq!(preview, Some(ids.clone()));
        ids
    };

    for tool in [Tool::Select, Tool::Lasso] {
        // Shift adds unselected items.
        assert_eq!(
            drag_region(
                tool,
                &[c],
                iced::keyboard::Modifiers::SHIFT,
                World::new(-90., -40.),
                World::new(-30., 40.),
            ),
            vec![c, a]
        );
        // Shift deselects already-selected items.
        assert_eq!(
            drag_region(
                tool,
                &[a, b, c],
                iced::keyboard::Modifiers::SHIFT,
                World::new(-30., -40.),
                World::new(30., 40.),
            ),
            vec![a, c]
        );
        // Shift XORs a mixed region (b deselected, a added, c outside kept).
        assert_eq!(
            drag_region(
                tool,
                &[b, c],
                iced::keyboard::Modifiers::SHIFT,
                World::new(-90., -40.),
                World::new(30., 40.),
            ),
            vec![c, a]
        );
        // Alt subtracts only on a mixed region (b removed, unselected a NOT added).
        for mods in [
            iced::keyboard::Modifiers::ALT,
            iced::keyboard::Modifiers::ALT | iced::keyboard::Modifiers::SHIFT,
        ] {
            assert_eq!(
                drag_region(
                    tool,
                    &[b, c],
                    mods,
                    World::new(-90., -40.),
                    World::new(30., 40.),
                ),
                vec![c]
            );
        }
    }
}

#[test]
fn shift_box_starting_inside_active_selection_box_deselects_one_molecule() {
    let mut doc = Document::default();
    let m1a = doc.add_atom("C", World::new(-120., -15.));
    let m1b = doc.add_atom("C", World::new(-80., 15.));
    doc.add_bond(m1a, m1b, 1, "plain");
    let m2a = doc.add_atom("C", World::new(-20., -15.));
    let m2b = doc.add_atom("C", World::new(20., 15.));
    doc.add_bond(m2a, m2b, 1, "plain");
    let m3a = doc.add_atom("C", World::new(80., -15.));
    let m3b = doc.add_atom("C", World::new(120., 15.));
    doc.add_bond(m3a, m3b, 1, "plain");

    let all = [m1a, m1b, m2a, m2b, m3a, m3b];
    let bounds = Rectangle::new(Point::ORIGIN, iced::Size::new(500., 300.));
    let canvas = MoleculeCanvas {
        selected: &all,
        tool: Tool::Select,
        ..chain_canvas(&doc, ChainMode::Straight)
    };
    // Empty space inside the active 3-molecule selection box, just left of molecule 2.
    let start_world = World::new(-45., -25.);
    let end_world = World::new(45., 25.);
    let start = canvas.camera.screen(start_world, bounds);
    let end = canvas.camera.screen(end_world, bounds);

    // Confirm start is actually inside the active selection box and hits no object.
    assert!(hit_selection(&doc, start_world, pick::PICK_RADIUS_PX).is_empty());
    let mut check_state = State::default();
    assert!(
        check_state
            .scene
            .get_mut()
            .selection(&doc, &all, canvas.camera, bounds)
            .is_some_and(|selection| selection.contains(start))
    );

    let mut state = State {
        modifiers: iced::keyboard::Modifiers::SHIFT,
        ..Default::default()
    };
    canvas.update(
        &mut state,
        &Event::Mouse(mouse::Event::CursorMoved { position: start }),
        bounds,
        mouse::Cursor::Available(start),
    );
    canvas.update(
        &mut state,
        &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
        bounds,
        mouse::Cursor::Available(start),
    );
    assert!(matches!(state.gesture, Some(Gesture::Select { .. })));
    canvas.update(
        &mut state,
        &Event::Mouse(mouse::Event::CursorMoved { position: end }),
        bounds,
        mouse::Cursor::Available(end),
    );
    assert_eq!(
        canvas.region_preview(&state, bounds),
        Some(vec![m1a, m1b, m3a, m3b])
    );

    let Edit::Select(ids) = canvas
        .update(
            &mut state,
            &Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
            bounds,
            mouse::Cursor::Available(end),
        )
        .unwrap()
        .into_inner()
        .0
        .unwrap()
    else {
        panic!("expected region selection")
    };
    assert_eq!(ids, vec![m1a, m1b, m3a, m3b]);
}

#[test]
fn group_clicks_move_all_members_and_alt_selects_a_member() {
    let mut doc = Document::default();
    doc.add_atom("C", World::new(-50., 0.));
    doc.add_atom("O", World::new(50., 0.));
    doc.group_selection(&[1, 2]).unwrap();
    let canvas = MoleculeCanvas {
        tool: Tool::Select,
        ..chain_canvas(&doc, ChainMode::Straight)
    };
    let result = pointer_gesture(&canvas, Point::new(150., 150.), Point::new(170., 170.));
    let Edit::Move(ids, dx, dy) = result else {
        panic!("expected group move")
    };
    assert_eq!(ids, vec![1, 2]);
    assert_eq!((dx, dy), (20., 20.));
    let mut state = State {
        modifiers: iced::keyboard::Modifiers::ALT,
        ..Default::default()
    };
    let bounds = Rectangle::new(Point::ORIGIN, iced::Size::new(400., 300.));
    let cursor = mouse::Cursor::Available(Point::new(150., 150.));
    canvas.update(
        &mut state,
        &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
        bounds,
        cursor,
    );
    let result = canvas
        .update(
            &mut state,
            &Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
            bounds,
            cursor,
        )
        .unwrap()
        .into_inner()
        .0
        .unwrap();
    let Edit::Select(ids) = result else {
        panic!("expected member selection")
    };
    assert_eq!(ids, vec![1]);

    // Alt-drag edits a member immediately, even when its group is selected.
    let selected = [1, 2];
    let canvas = MoleculeCanvas {
        selected: &selected,
        ..canvas
    };
    canvas.update(
        &mut state,
        &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
        bounds,
        cursor,
    );
    let result = canvas
        .update(
            &mut state,
            &Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
            bounds,
            mouse::Cursor::Available(Point::new(175., 150.)),
        )
        .unwrap()
        .into_inner()
        .0
        .unwrap();
    let Edit::Move(ids, dx, dy) = result else {
        panic!("expected member move")
    };
    assert_eq!(ids, vec![1]);
    assert_eq!((dx, dy), (25., 0.));
}

#[test]
fn a_second_click_in_a_selected_group_designates_its_member_and_a_drag_moves_it_alone() {
    let mut doc = Document::default();
    doc.add_atom("C", World::new(-50., 0.));
    doc.add_atom("O", World::new(50., 0.));
    doc.group_selection(&[1, 2]).unwrap();
    let bounds = Rectangle::new(Point::ORIGIN, iced::Size::new(400., 300.));
    // One pointer state throughout: the clicks come faster than a double-click.
    let mut state = State::default();
    let mut click = |canvas: &MoleculeCanvas<'_>, to: Point| {
        canvas.update(
            &mut state,
            &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
            bounds,
            mouse::Cursor::Available(Point::new(150., 150.)),
        );
        canvas
            .update(
                &mut state,
                &Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
                bounds,
                mouse::Cursor::Available(to),
            )
            .unwrap()
            .into_inner()
            .0
            .unwrap()
    };
    let canvas = MoleculeCanvas {
        tool: Tool::Select,
        ..chain_canvas(&doc, ChainMode::Straight)
    };
    let Edit::Select(ids) = click(&canvas, Point::new(150., 150.)) else {
        panic!("expected group selection")
    };
    assert_eq!(ids, vec![1, 2]);
    let canvas = MoleculeCanvas {
        selected: &ids,
        ..canvas
    };
    // The second plain click designates the member as the key object.
    let Edit::DesignateKeyObject(member) = click(&canvas, Point::new(150., 150.)) else {
        panic!("expected member designation")
    };
    assert_eq!(member, vec![1]);
    let canvas = MoleculeCanvas {
        selected: &member,
        ..canvas
    };
    let Edit::Move(moved, ..) = click(&canvas, Point::new(175., 150.)) else {
        panic!("expected member move")
    };
    assert_eq!(moved, vec![1]);
}

#[test]
fn filled_background_leaves_atoms_and_bonds_selectable() {
    let mut doc = Document::default();
    let a = doc.add_atom("C", World::new(-20., 0.));
    let b = doc.add_atom("O", World::new(20., 0.));
    doc.add_bond(a, b, 1, "plain");
    let mut g = Graphic::dragged(
        3,
        reshiki::graphics::GraphicKind::Rectangle,
        World::new(-50., -50.),
        World::new(50., 50.),
        GraphicStyle::default(),
        BracketSides::Both,
        false,
    );
    g.style.fill = Some(reshiki::palette::Color::Custom([220, 239, 233]));
    doc.graphics.push(g);
    assert_eq!(hit_selection(&doc, World::new(-20., 0.), 5.), vec![a]);
    assert_eq!(hit_selection(&doc, World::default(), 5.), vec![a, b]);
    assert_eq!(hit_selection(&doc, World::new(0., 30.), 5.), vec![3]);
    doc.graphics[0].layer = 1;
    assert_eq!(hit_selection(&doc, World::default(), 5.), vec![3]);
}

#[test]
fn a_3d_model_takes_clicks_over_what_it_is_painted_above() {
    let mut doc = Document::default();
    let a = doc.add_atom("C", World::new(-20., 0.));
    let b = doc.add_atom("O", World::new(20., 0.));
    doc.add_bond(a, b, 1, "plain");
    let atoms = [(a, [-0.7, 0., 0.]), (b, [0.7, 0., 0.])]
        .map(|(id, xyz)| reshiki::models3d::Placed { id, xyz })
        .to_vec();
    let model = reshiki::models3d::Model3d::new(
        &doc,
        atoms,
        vec![],
        reshiki::models3d::ForceField::Mmff94s,
    );
    doc.models.push(model);
    reshiki::models3d::set_display(&mut doc, 0, reshiki::models3d::Display::ThreeD);
    let mut g = Graphic::dragged(
        3,
        reshiki::graphics::GraphicKind::Rectangle,
        World::new(-50., -50.),
        World::new(50., 50.),
        GraphicStyle::default(),
        BracketSides::Both,
        false,
    );
    g.layer = -1;
    g.style.fill = Some(reshiki::palette::Color::Custom([220, 239, 233]));
    doc.graphics.push(g);
    assert_eq!(hit_selection(&doc, World::new(0., 8.), 5.), vec![a, b]);
    doc.graphics[0].layer = 1;
    assert_eq!(hit_selection(&doc, World::new(0., 8.), 5.), vec![3]);
}

#[test]
fn edit_points_skips_marks_and_indicators_of_a_molecule_shown_in_3d() {
    use reshiki::models3d::{Display, set_display};
    let mut doc = Document::default();
    let a = doc.add_atom("C", World::new(-20., 0.));
    let b = doc.add_atom("O", World::new(20., 0.));
    doc.add_bond(a, b, 1, "plain");
    let atom = doc.atom_mut(a).unwrap();
    atom.display.number = Some(reshiki::atom_labels::Number {
        text: "1".into(),
        offset: None,
        style: reshiki::atom_labels::number_style(),
    });
    atom.marks.push(reshiki::scientific::AtomMark {
        id: Some(1),
        kind: reshiki::scientific::MarkKind::LonePair,
        offset: World::new(-15., -15.),
        angle: 0.,
        size_pt: None,
    });
    let atoms = [(a, [-0.7, 0., 0.]), (b, [0.7, 0., 0.])]
        .map(|(id, xyz)| reshiki::models3d::Placed { id, xyz })
        .to_vec();
    let model = reshiki::models3d::Model3d::new(
        &doc,
        atoms,
        vec![],
        reshiki::models3d::ForceField::Mmff94s,
    );
    doc.models.push(model);
    let [indicator] = reshiki::atom_labels::indicators(&doc).try_into().unwrap();
    let bounds = Rectangle::with_size(iced::Size::new(400., 300.));
    let selected = [a, b];
    let press = |doc: &Document, at: World| {
        let mut canvas = chain_canvas(doc, ChainMode::Straight);
        canvas.tool = Tool::EditPoints;
        canvas.selected = &selected;
        let mut state = State::default();
        let cursor = canvas.camera.screen(at, bounds);
        canvas.update(
            &mut state,
            &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
            bounds,
            mouse::Cursor::Available(cursor),
        );
        state.gesture
    };
    let mark = World::new(-35., -15.);
    for display in [Display::TwoD, Display::Both, Display::ThreeD] {
        set_display(&mut doc, 0, display);
        let hidden = display == Display::ThreeD;
        assert_eq!(
            matches!(press(&doc, mark), Some(Gesture::AtomMark { .. })),
            !hidden,
            "{display:?}"
        );
        assert_eq!(
            matches!(
                press(&doc, indicator.center),
                Some(Gesture::AtomIndicator { .. })
            ),
            !hidden,
            "{display:?}"
        );
    }
}

#[test]
fn graphic_and_curve_point_drags_publish_one_edit_and_do_not_mutate_preview() {
    let doc = Document::default();
    let style = GraphicStyle::default();
    let mut canvas = MoleculeCanvas {
        tool: Tool::Graphic(reshiki::graphics::GraphicKind::Rectangle),
        ..chain_canvas(&doc, ChainMode::Straight)
    };
    assert!(matches!(
        pointer_gesture(&canvas, Point::new(150., 100.), Point::new(250., 200.)),
        Edit::Graphic(World { x: -50., y: -50. }, World { x: 50., y: 50. }, false)
    ));
    assert!(doc.graphics.is_empty());
    let mut with_curve = doc.clone();
    with_curve.graphics.push(Graphic::dragged(
        1,
        reshiki::graphics::GraphicKind::Curve,
        World::new(-50., 0.),
        World::new(50., 0.),
        style.clone(),
        BracketSides::Both,
        false,
    ));
    canvas.doc = &with_curve;
    canvas.tool = Tool::EditPoints;
    canvas.selected = &[1];
    let original = with_curve.clone();
    assert!(matches!(
        pointer_gesture(&canvas, Point::new(183., 100.), Point::new(200., 80.)),
        Edit::PathPoint {
            id: 1,
            index: 1,
            ..
        }
    ));
    assert_eq!(with_curve, original);

    let mut with_closed_path = with_curve.clone();
    let _ = with_closed_path.graphics[0].edit_point(3, World::new(-50., 0.));
    with_closed_path.graphics[0].path.push(PathCommand::Close);
    canvas.doc = &with_closed_path;
    let original = with_closed_path.clone();
    assert!(
        matches!(
            pointer_gesture(&canvas, Point::new(150., 150.), Point::new(140., 140.)),
            Edit::GraphicPoint(1, 0, _)
        ),
        "coincident closed-path handles must retain first-point priority"
    );
    assert_eq!(with_closed_path, original);

    let mut with_arc = doc.clone();
    with_arc.graphics.push(
        Graphic::dragged(
            1,
            reshiki::graphics::GraphicKind::Arc,
            World::new(-50., -50.),
            World::new(50., 50.),
            style.clone(),
            BracketSides::Both,
            false,
        )
        .with_arc(reshiki::graphics::ArcGeometry {
            start_degrees: 180.,
            sweep_degrees: 360.,
        }),
    );
    canvas.doc = &with_arc;
    let original = with_arc.clone();
    assert!(
        matches!(
            pointer_gesture(&canvas, Point::new(150., 150.), Point::new(200., 100.)),
            Edit::GraphicPoint(1, 1, _)
        ),
        "coincident full-circle endpoints must let the end be dragged open"
    );
    assert_eq!(with_arc, original);
}

#[test]
fn double_click_edits_grouped_labels_but_drag_moves_the_group() {
    let mut doc = Document::default();
    let atom = doc.add_atom("C", World::new(-100., -80.));
    let label = doc.next_id();
    doc.annotations.push(reshiki::document::Annotation {
        background: None,
        angle: 0.,
        id: label,
        position: World::default(),
        text: "Reaction conditions".into(),
        format: Default::default(),
    });
    doc.group_selection(&[atom, label]).unwrap();
    let canvas = MoleculeCanvas {
        tool: Tool::Select,
        ..chain_canvas(&doc, ChainMode::Straight)
    };
    let bounds = Rectangle::new(Point::ORIGIN, iced::Size::new(400., 300.));
    let point = Point::new(230., 160.);
    let cursor = mouse::Cursor::Available(point);
    let mut state = State::default();
    for second in [false, true] {
        canvas.update(
            &mut state,
            &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
            bounds,
            cursor,
        );
        let edit = canvas
            .update(
                &mut state,
                &Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
                bounds,
                cursor,
            )
            .unwrap()
            .into_inner()
            .0
            .unwrap();
        if second {
            assert!(matches!(edit, Edit::BeginText(id) if id == label));
        } else {
            assert!(
                matches!(edit, Edit::Select(ids) if ids.contains(&label) && ids.contains(&atom))
            );
        }
    }
    assert!(
        matches!(pointer_gesture(&canvas, point, Point::new(245., 180.)), Edit::Move(ids, _, _) if ids.contains(&label) && ids.contains(&atom))
    );
}

pub(super) fn pointer_gesture(canvas: &MoleculeCanvas<'_>, start: Point, end: Point) -> Edit {
    pointer_gesture_with(canvas, start, end, Default::default())
}

fn pointer_gesture_with(
    canvas: &MoleculeCanvas<'_>,
    start: Point,
    end: Point,
    modifiers: iced::keyboard::Modifiers,
) -> Edit {
    let mut state = State {
        modifiers,
        ..Default::default()
    };
    let bounds = Rectangle::new(Point::ORIGIN, iced::Size::new(400.0, 300.0));
    let cursor = mouse::Cursor::Available(end);
    for event in [
        mouse::Event::CursorMoved { position: start },
        mouse::Event::ButtonPressed(mouse::Button::Left),
        mouse::Event::CursorMoved { position: end },
    ] {
        canvas.update(&mut state, &Event::Mouse(event), bounds, cursor);
    }
    canvas
        .update(
            &mut state,
            &Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
            bounds,
            cursor,
        )
        .unwrap()
        .into_inner()
        .0
        .unwrap()
}

#[test]
fn template_drag_uses_the_target_bond_and_can_be_cancelled() {
    let mut doc = Document::default();
    let a = doc.add_atom("C", World::new(-30.0, 0.0));
    let b = doc.add_atom("C", World::new(30.0, 0.0));
    doc.add_bond(a, b, 1, "plain");
    let canvas = MoleculeCanvas {
        tool: Tool::Template,
        template: Some((
            &reshiki::templates::LIBRARY[0],
            reshiki::templates::Anchor::Auto,
        )),
        ..chain_canvas(&doc, ChainMode::Straight)
    };
    let start = Point::new(200.0, 150.0);
    let end = Point::new(200.0, 200.0);
    let Edit::Template(anchor, direction) = pointer_gesture(&canvas, start, end) else {
        panic!("expected template placement")
    };
    assert_eq!(anchor, World::default());
    assert_eq!(direction, Some(World::new(0.0, 50.0)));
    // Snap about the actual attachment atom, including an off-center click.
    let origin = doc.atom(a).unwrap().position;
    let pressed = origin.offset(2., 1.);
    let target = origin.offset(52., 23.);
    use iced::keyboard::Modifiers;
    for modifiers in [Modifiers::SHIFT, Modifiers::CTRL] {
        let (anchor, direction) = canvas.template_gesture(pressed, target, modifiers);
        assert_eq!(anchor, pressed);
        let direction = direction.unwrap();
        let expected = BondDrawing {
            fixed_length: false,
            ..Default::default()
        }
        .endpoint(origin, target);
        assert!(direction.distance(expected) < 0.0001);
        assert!((chains::direction(origin, direction).to_degrees() - 30.).abs() < 0.0001);
        assert!(
            canvas
                .template_gesture(pressed, pressed, modifiers)
                .1
                .is_none()
        );
    }
    assert_eq!(
        canvas
            .template_gesture(pressed, target, Modifiers::empty())
            .1,
        Some(target)
    );
    assert_eq!(
        canvas
            .template_gesture(pressed, target, Modifiers::SHIFT | Modifiers::ALT)
            .1,
        Some(target)
    );
    let bounds = Rectangle::new(Point::ORIGIN, iced::Size::new(400., 300.));
    for button in [mouse::Button::Left, mouse::Button::Right] {
        let mut drag = State {
            modifiers: Modifiers::CTRL,
            ..Default::default()
        };
        let cursor = mouse::Cursor::Available(Point::new(252., 173.));
        for event in [
            mouse::Event::CursorMoved {
                position: Point::new(200., 150.),
            },
            mouse::Event::ButtonPressed(button),
            mouse::Event::CursorMoved {
                position: Point::new(252., 173.),
            },
        ] {
            canvas.update(&mut drag, &Event::Mouse(event), bounds, cursor);
        }
        let result = canvas
            .update(
                &mut drag,
                &Event::Mouse(mouse::Event::ButtonReleased(button)),
                bounds,
                cursor,
            )
            .unwrap()
            .into_inner()
            .0
            .unwrap();
        let Edit::Template(anchor, Some(direction)) = result else {
            panic!("Expected constrained template, not pan")
        };
        assert!((chains::direction(anchor, direction).to_degrees() - 30.).abs() < 0.0001);
    }
    let mut state = State::default();
    let bounds = Rectangle::new(Point::ORIGIN, iced::Size::new(400.0, 300.0));
    let cursor = mouse::Cursor::Available(start);
    canvas.update(
        &mut state,
        &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
        bounds,
        cursor,
    );
    canvas.update(
        &mut state,
        &Event::Window(iced::window::Event::Unfocused),
        bounds,
        cursor,
    );
    assert!(
        canvas
            .update(
                &mut state,
                &Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
                bounds,
                cursor
            )
            .is_none()
    );
    assert_eq!(doc.atoms.len(), 2);
}

#[test]
fn selection_handles_resize_and_rotate_without_moving_or_merging_atoms() {
    let mut doc = Document::default();
    let a = doc.add_atom("C", World::new(-20.0, -10.0));
    let b = doc.add_atom("C", World::new(20.0, 10.0));
    doc.add_bond(a, b, 1, "plain");
    let original = doc.clone();
    let canvas = MoleculeCanvas {
        selected: &[a, b],
        tool: Tool::Select,
        ..chain_canvas(&doc, ChainMode::Straight)
    };
    for (start, end, expected_pivot, expected_scale, expected_rotation) in [
        (
            Point::new(232.0, 172.0),
            Point::new(272.0, 192.0),
            World::new(-20.0, -10.0),
            2.0,
            0.0,
        ),
        (
            Point::new(200.0, 100.0),
            Point::new(250.0, 150.0),
            World::default(),
            1.0,
            90.0,
        ),
    ] {
        let Edit::Transform {
            ids,
            pivot,
            scale,
            rotation,
        } = pointer_gesture(&canvas, start, end)
        else {
            panic!("handle must produce a transform, not an atom move");
        };
        assert_eq!(ids, vec![a, b]);
        assert_eq!(pivot, expected_pivot);
        assert!((scale - expected_scale).abs() < 0.001);
        assert!((rotation - expected_rotation).abs() < 0.001);
    }
    assert_eq!(
        doc, original,
        "pointer previews must not mutate the document"
    );
    let mut state = State::default();
    let bounds = Rectangle::new(Point::ORIGIN, iced::Size::new(400.0, 300.0));
    let cursor = mouse::Cursor::Available(Point::new(232.0, 172.0));
    canvas.update(
        &mut state,
        &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
        bounds,
        cursor,
    );
    assert!(matches!(state.gesture, Some(Gesture::Transform(_))));
    canvas.update(
        &mut state,
        &Event::Window(iced::window::Event::Unfocused),
        bounds,
        cursor,
    );
    assert!(state.gesture.is_none());
    assert!(
        canvas
            .update(
                &mut state,
                &Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
                bounds,
                cursor
            )
            .is_none()
    );
}

#[test]
fn bond_midpoints_select_and_drag_both_atoms_without_losing_atom_targets() {
    let mut doc = Document::default();
    let a = doc.add_atom("C", World::new(-21.0, 0.0));
    let b = doc.add_atom("C", World::new(21.0, 0.0));
    doc.add_bond(a, b, 1, "plain");
    assert_eq!(hit_selection(&doc, World::default(), 10.0), vec![a, b]);
    assert_eq!(hit_selection(&doc, World::new(-20.0, 0.0), 10.0), vec![a]);
    let canvas = MoleculeCanvas {
        tool: Tool::Select,
        ..chain_canvas(&doc, ChainMode::Straight)
    };
    assert!(
        matches!(pointer_gesture(&canvas, Point::new(200.0, 150.0), Point::new(200.0, 150.0)), Edit::SelectBond(x, y, _) if (x, y) == (a, b))
    );
    assert!(
        matches!(pointer_gesture(&canvas, Point::new(200.0, 150.0), Point::new(230.0, 170.0)), Edit::Move(ids, 30.0, 20.0) if ids == vec![a, b])
    );
    let selected = [a, b];
    let canvas = MoleculeCanvas {
        selected: &selected,
        ..canvas
    };
    // A plain click on a piece of the 2+ selection designates its key object.
    assert!(
        matches!(pointer_gesture(&canvas, Point::new(179.0, 150.0), Point::new(179.0, 150.0)), Edit::DesignateKeyObject(ids) if ids == vec![a])
    );
    assert!(
        matches!(pointer_gesture(&canvas, Point::new(179.0, 150.0), Point::new(209.0, 170.0)), Edit::Move(ids, 30.0, 20.0) if ids == vec![a, b])
    );
}

#[test]
fn a_plain_click_inside_a_two_selection_designates_the_key_on_clicks_only() {
    let mut doc = Document::default();
    let a = doc.add_atom("C", World::new(-42., 0.));
    let b = doc.add_atom("C", World::new(0., 0.));
    let c = doc.add_atom("C", World::new(42., 0.));
    let canvas = MoleculeCanvas {
        tool: Tool::Select,
        ..chain_canvas(&doc, ChainMode::Straight)
    };
    let selected = [a, b];
    let canvas = MoleculeCanvas {
        selected: &selected,
        ..canvas
    };
    // A plain click on a selected piece designates it as the key object.
    assert!(
        matches!(pointer_gesture(&canvas, Point::new(158., 150.), Point::new(158., 150.)), Edit::DesignateKeyObject(ids) if ids == vec![a])
    );
    // The same gesture dragged past the slop moves the selection instead.
    assert!(
        matches!(pointer_gesture(&canvas, Point::new(158., 150.), Point::new(188., 170.)), Edit::Move(ids, 30., 20.) if ids == vec![a, b])
    );
    // Clicking an unselected object selects it normally, never a key.
    assert!(
        matches!(pointer_gesture(&canvas, Point::new(242., 150.), Point::new(242., 150.)), Edit::Select(ids) if ids == vec![c])
    );
    // An Alt click keeps its ordinary select behaviour.
    assert!(matches!(
        pointer_gesture_with(
            &canvas,
            Point::new(158., 150.),
            Point::new(158., 150.),
            iced::keyboard::Modifiers::ALT,
        ),
        Edit::Select(ids) if ids == vec![a]
    ));
}

#[test]
fn bond_picks_are_distinct_from_two_atoms_selected_with_shift_or_a_region() {
    let mut doc = Document::default();
    let a = doc.add_atom("C", World::new(-42., 0.));
    let b = doc.add_atom("C", World::default());
    let c = doc.add_atom("C", World::new(42., 0.));
    doc.add_bond(a, b, 1, "plain");
    doc.add_bond(b, c, 1, "plain");
    let canvas = MoleculeCanvas {
        tool: Tool::Select,
        ..chain_canvas(&doc, ChainMode::Straight)
    };
    let midpoint = Point::new(179., 150.);
    assert!(matches!(
        pointer_gesture(&canvas, midpoint, midpoint),
        Edit::SelectBond(x, y, _) if (x, y) == (a, b)
    ));
    assert!(matches!(
        pointer_gesture(&canvas, Point::new(145., 135.), Point::new(210., 165.)),
        Edit::Select(ids) if ids == vec![a, b]
    ));
    let selected = [a];
    let selected_canvas = MoleculeCanvas {
        selected: &selected,
        ..canvas
    };
    assert!(matches!(
        pointer_gesture_with(
            &selected_canvas,
            Point::new(200., 150.),
            Point::new(200., 150.),
            iced::keyboard::Modifiers::SHIFT,
        ),
        Edit::Select(ids) if ids == vec![a, b]
    ));
}

#[test]
fn a_bond_click_inside_a_multi_molecule_selection_designates_the_key_not_a_bond_pick() {
    let mut doc = Document::default();
    let a = doc.add_atom("C", World::new(-63., 0.));
    let b = doc.add_atom("C", World::new(-21., 0.));
    doc.add_bond(a, b, 1, "plain");
    let c = doc.add_atom("C", World::new(21., 0.));
    let d = doc.add_atom("C", World::new(63., 0.));
    doc.add_bond(c, d, 1, "plain");
    // All four atoms are selected: the bond at screen x 158 is a piece of the
    // 2+ selection, so the click designates instead of picking the bond.
    let selected = [a, b, c, d];
    let canvas = MoleculeCanvas {
        tool: Tool::Select,
        selected: &selected,
        ..chain_canvas(&doc, ChainMode::Straight)
    };
    assert!(matches!(
        pointer_gesture(&canvas, Point::new(158., 150.), Point::new(158., 150.)),
        Edit::DesignateKeyObject(ids) if ids.len() == 2 && ids.contains(&a) && ids.contains(&b)
    ));
    // The other molecule's bond designates the same way.
    assert!(matches!(
        pointer_gesture(&canvas, Point::new(242., 150.), Point::new(242., 150.)),
        Edit::DesignateKeyObject(ids) if ids.len() == 2 && ids.contains(&c) && ids.contains(&d)
    ));

    // Bond-pick still works when not designating: no selection at all, and a
    // selection the clicked bond covers completely.
    let canvas = MoleculeCanvas {
        tool: Tool::Select,
        ..chain_canvas(&doc, ChainMode::Straight)
    };
    assert!(matches!(
        pointer_gesture(&canvas, Point::new(158., 150.), Point::new(158., 150.)),
        Edit::SelectBond(x, y, _) if (x, y) == (a, b) || (x, y) == (b, a)
    ));
    let pair = [a, b];
    let canvas = MoleculeCanvas {
        tool: Tool::Select,
        selected: &pair,
        ..chain_canvas(&doc, ChainMode::Straight)
    };
    assert!(matches!(
        pointer_gesture(&canvas, Point::new(158., 150.), Point::new(158., 150.)),
        Edit::SelectBond(x, y, _) if (x, y) == (a, b) || (x, y) == (b, a)
    ));
}

#[test]
fn dragging_blank_space_in_the_selection_box_moves_an_open_chain() {
    use iced::keyboard::Modifiers;

    let mut doc = Document::default();
    let selected = [(-36., -21.), (0., -42.), (36., -21.), (36., 21.), (0., 42.)]
        .map(|(x, y)| doc.add_atom("C", World::new(x, y)));
    for pair in selected.windows(2) {
        doc.add_bond(pair[0], pair[1], 1, "plain");
    }
    let canvas = MoleculeCanvas {
        selected: &selected,
        tool: Tool::Select,
        ..chain_canvas(&doc, ChainMode::Straight)
    };
    let delta = World::new(90., 20.);
    // Include a point in the padding between the atom bounds and the outline.
    for start in [World::default(), World::new(-44., 20.)] {
        assert!(hit_selection(&doc, start, pick::PICK_RADIUS_PX).is_empty());
        assert!(hit::ring_at(&doc, start).is_none());
        let end = start.offset(delta.x, delta.y);
        let (edits, preview) = guided_drag(&canvas, start, end, Modifiers::empty());
        assert_eq!(preview.map(|(offset, _)| offset), Some(delta));
        assert!(matches!(edits.last(), Some(Edit::Move(ids, 90., 20.)) if ids == &selected));
    }

    let (edits, _) = guided_drag(
        &canvas,
        World::default(),
        delta,
        Modifiers::COMMAND | Modifiers::SHIFT,
    );
    assert!(matches!(edits.last(), Some(Edit::Duplicate(ids, 90., 0.)) if ids == &selected));

    let blank = Point::new(200., 150.);
    assert!(matches!(pointer_gesture(&canvas, blank, blank), Edit::Select(ids) if ids.is_empty()));
    for (start, mods) in [
        (World::new(-60., 20.), Modifiers::empty()),
        (World::default(), Modifiers::SHIFT),
        (World::default(), Modifiers::ALT),
    ] {
        let (edits, preview) = guided_drag(&canvas, start, start.offset(90., 20.), mods);
        assert!(preview.is_none());
        assert!(matches!(edits.last(), Some(Edit::Select(_))));
    }
}

#[test]
fn keyboard_click_preserves_world_point_and_stationary_screen_motion_does_not_handoff() {
    let mut doc = Document::default();
    let a = doc.add_atom("C", World::new(-21., 0.));
    let b = doc.add_atom("C", World::new(21., 0.));
    doc.add_bond(a, b, 1, "plain");
    let mut canvas = MoleculeCanvas {
        keyboard_target: Some(World::default()),
        tool: Tool::Select,
        ..chain_canvas(&doc, ChainMode::Straight)
    };
    assert!(
        matches!(pointer_gesture(&canvas, Point::new(200., 150.), Point::new(200., 150.)), Edit::SelectBond(x, y, point) if (x, y) == (a, b) && point == World::default())
    );
    let blank_screen = Point::new(50., 50.);
    assert!(
        matches!(pointer_gesture(&canvas, blank_screen, blank_screen), Edit::SelectAt(ids, point) if ids.is_empty() && point == World::new(-150., -100.))
    );
    let mut state = State::default();
    let bounds = Rectangle::new(Point::ORIGIN, iced::Size::new(400., 300.));
    let screen = Point::new(200., 150.);
    let cursor = mouse::Cursor::Available(screen);
    let motion = Event::Mouse(mouse::Event::CursorMoved { position: screen });
    let first = canvas
        .update(&mut state, &motion, bounds, cursor)
        .unwrap()
        .into_inner()
        .0;
    assert!(matches!(first, Some(Edit::PointerHover(Some(offset))) if offset == Vector::ZERO));
    canvas.camera.center = World::new(100., 100.);
    let stationary = canvas
        .update(&mut state, &motion, bounds, cursor)
        .unwrap()
        .into_inner()
        .0;
    assert!(
        stationary.is_none(),
        "A camera change at the same physical pointer must not publish a new hotspot"
    );
    let next = Point::new(201., 150.);
    let moved = canvas
        .update(
            &mut state,
            &Event::Mouse(mouse::Event::CursorMoved { position: next }),
            bounds,
            mouse::Cursor::Available(next),
        )
        .unwrap()
        .into_inner()
        .0;
    assert!(
        matches!(moved, Some(Edit::PointerHover(Some(offset))) if offset == Vector::new(1., 0.))
    );
}

#[test]
fn command_drag_duplicates_and_shift_drag_locks_to_one_axis() {
    use iced::keyboard::Modifiers;
    let mut doc = Document::default();
    let a = doc.add_atom("C", World::new(-21.0, 0.0));
    let b = doc.add_atom("C", World::new(21.0, 0.0));
    let c = doc.add_atom("C", World::new(21.0, 42.0));
    doc.add_bond(a, b, 1, "plain");
    doc.add_bond(b, c, 1, "plain");
    let selected = [a, b, c];
    let canvas = MoleculeCanvas {
        selected: &selected,
        tool: Tool::Select,
        ..chain_canvas(&doc, ChainMode::Straight)
    };
    let (start, end) = (Point::new(200.0, 150.0), Point::new(290.0, 170.0));
    let gesture = |modifiers| pointer_gesture_with(&canvas, start, end, modifiers);
    assert!(
        matches!(gesture(Modifiers::COMMAND), Edit::Duplicate(ids, 90.0, 20.0) if ids == selected)
    );
    assert!(matches!(gesture(Modifiers::SHIFT), Edit::Move(ids, 90.0, 0.0) if ids == selected));
    assert!(
        matches!(gesture(Modifiers::COMMAND | Modifiers::SHIFT), Edit::Duplicate(ids, 90.0, 0.0) if ids == selected)
    );
    let vertical = pointer_gesture_with(&canvas, start, Point::new(215.0, 90.0), Modifiers::SHIFT);
    assert!(matches!(vertical, Edit::Move(ids, 0.0, -60.0) if ids == selected));
    // Duplicating a bonded part of a molecule copies it free of the rest.
    let partial = [b, c];
    let canvas = MoleculeCanvas {
        selected: &partial,
        ..canvas
    };
    assert!(matches!(
        pointer_gesture_with(&canvas, Point::new(221.0, 171.0), Point::new(251.0, 201.0), Modifiers::COMMAND),
        Edit::Duplicate(ids, 30.0, 30.0) if ids == partial
    ));
    // Shift+Option/Alt moves a part still bonded to the rest freely along the axis.
    assert!(matches!(
        pointer_gesture_with(&canvas, Point::new(221.0, 171.0), Point::new(251.0, 181.0), Modifiers::SHIFT | Modifiers::ALT),
        Edit::Move(ids, 30.0, 0.0) if ids.len() == 2 && partial.iter().all(|id| ids.contains(id))
    ));
}

#[test]
fn command_drag_in_point_edit_mode_moves_the_point() -> Result<(), String> {
    let mut doc = Document::default();
    let metal = doc.add_atom("Fe", World::default());
    let (doc, _) = reshiki::hotkeys::atom_edit(&doc, metal, "j", 42.).ok_or("Shortcut")??;
    let anchor = doc
        .atoms
        .iter()
        .find(|a| a.attachment.is_some())
        .ok_or("Point")?;
    let mut canvas = chain_canvas(&doc, ChainMode::Straight);
    canvas.tool = Tool::EditPoints;
    let bounds = Rectangle::with_size(iced::Size::new(400., 300.));
    let start = canvas.camera.screen(anchor.position, bounds);
    let modifiers = iced::keyboard::Modifiers::COMMAND;
    let edit = pointer_gesture_with(&canvas, start, start + Vector::new(35., 25.), modifiers);
    assert!(
        matches!(&edit, Edit::Move(ids, ..) if *ids == vec![anchor.id]),
        "{edit:?}"
    );
    Ok(())
}

#[test]
fn ending_a_command_drag_releases_its_copy() {
    use iced::keyboard::{Event as Key, Location, Modifiers, key};
    let mut doc = Document::default();
    let a = doc.add_atom("C", World::new(-21.0, 0.0));
    let b = doc.add_atom("O", World::new(21.0, 0.0));
    doc.add_bond(a, b, 1, "plain");
    let selected = [a, b];
    let mut canvas = chain_canvas(&doc, ChainMode::Straight);
    canvas.tool = Tool::Select;
    canvas.selected = &selected;
    let bounds = Rectangle::with_size(iced::Size::new(400., 300.));
    let start = canvas.camera.screen(World::new(-21.0, 0.0), bounds);
    let end = start + Vector::new(60., 30.);
    let cursor = mouse::Cursor::Available(end);
    let escape = key::Key::Named(key::Named::Escape);
    for end_drag in [
        Event::Keyboard(Key::KeyPressed {
            key: escape.clone(),
            modified_key: escape.clone(),
            physical_key: key::Physical::Code(key::Code::Escape),
            location: Location::Standard,
            modifiers: Modifiers::COMMAND,
            text: None,
            repeat: false,
        }),
        Event::Window(iced::window::Event::Unfocused),
        Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)),
        Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
    ] {
        let mut state = State {
            modifiers: Modifiers::COMMAND,
            ..Default::default()
        };
        for event in [
            mouse::Event::CursorMoved { position: start },
            mouse::Event::ButtonPressed(mouse::Button::Left),
            mouse::Event::CursorMoved { position: end },
        ] {
            canvas.update(&mut state, &Event::Mouse(event), bounds, cursor);
        }
        assert!(matches!(state.gesture, Some(Gesture::Move { .. })));
        // The drag preview extracts the copy, as drawing a frame does.
        let copy = state.scene.borrow_mut().copy(&doc, &selected);
        assert_eq!(copy.atoms.len(), 2);
        canvas.update(&mut state, &end_drag, bounds, cursor);
        assert!(state.gesture.is_none(), "{end_drag:?}");
        assert_eq!(std::rc::Rc::strong_count(&copy), 1, "{end_drag:?}");
    }
}

#[test]
fn ending_a_move_or_changing_the_document_releases_its_fragment() {
    use iced::keyboard::{Event as Key, Location, Modifiers, key};

    let mut doc = Document::default();
    let a = doc.add_atom("C", World::new(-21., 0.));
    let b = doc.add_atom("O", World::new(21., 0.));
    doc.add_bond(a, b, 1, "plain");
    doc.add_atom("N", World::new(150., 80.));
    let ids = [a, b];
    let part = reshiki::editing::preserved_expansion_selection(&doc, &ids).unwrap();
    let canvas = MoleculeCanvas {
        tool: Tool::Select,
        selected: &ids,
        ..chain_canvas(&doc, ChainMode::Straight)
    };
    let bounds = Rectangle::with_size(iced::Size::new(400., 300.));
    let start = doc.atoms[0].position;
    let cursor = canvas.camera.screen(start.offset(50., 0.), bounds);
    let active_move = || {
        let mut state = State {
            cursor: Some(cursor),
            gesture: Some(Gesture::Move {
                start,
                ids: ids.to_vec(),
                clicked: ids.to_vec(),
            }),
            ..Default::default()
        };
        let cache = state.scene.get_mut();
        cache.moved_part(&doc, &ids, &part);
        cache.moved_geometry = Some(paper::SceneGeometryCache::default());
        state
    };
    let released = |state: &State| {
        let cache = state.scene.borrow();
        cache.retained_moved_scene().is_none() && cache.moved_geometry.is_none()
    };
    let escape = key::Key::Named(key::Named::Escape);
    for event in [
        Event::Keyboard(Key::KeyPressed {
            key: escape.clone(),
            modified_key: escape,
            physical_key: key::Physical::Code(key::Code::Escape),
            location: Location::Standard,
            modifiers: Modifiers::default(),
            text: None,
            repeat: false,
        }),
        Event::Window(iced::window::Event::Unfocused),
        Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)),
        Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Middle)),
        Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
    ] {
        let mut state = active_move();
        canvas.update(&mut state, &event, bounds, mouse::Cursor::Available(cursor));
        assert!(released(&state), "{event:?}");
    }

    let mut state = active_move();
    let mut edited = doc.clone();
    edited.atoms[0].position.x -= 10.;
    // An input lookup can see the edit before the next draw.
    state.scene.get_mut().opacity(&edited);
    assert!(released(&state));
    assert!(matches!(state.gesture, Some(Gesture::Move { .. })));
}

#[test]
fn ring_drag_snaps_at_release_or_keeps_its_initial_attachment() {
    let mut doc = Document::default();
    let a = doc.add_atom("C", World::new(-21.0, 0.0));
    let b = doc.add_atom("C", World::new(21.0, 0.0));
    doc.add_bond(a, b, 1, "plain");
    let canvas = MoleculeCanvas {
        tool: Tool::Ring,
        ring_size: 5,
        ..chain_canvas(&doc, ChainMode::Straight)
    };
    assert!(
        matches!(pointer_gesture(&canvas, Point::new(100.0, 50.0), Point::new(200.0, 150.0)), Edit::Ring(anchor, None) if anchor == World::default())
    );
    assert!(
        matches!(pointer_gesture(&canvas, Point::new(200.0, 150.0), Point::new(200.0, 100.0)), Edit::Ring(anchor, Some(side)) if anchor == World::default() && side == World::new(0.0, -50.0))
    );
}

#[test]
fn leaving_the_canvas_requests_a_redraw_and_leaving_the_window_clears_hover() {
    let doc = Document::default();
    let canvas = MoleculeCanvas {
        tool: Tool::Bond(1),
        ..chain_canvas(&doc, ChainMode::Straight)
    };
    let bounds = Rectangle::new(Point::new(100.0, 100.0), iced::Size::new(400.0, 300.0));
    let mut state = State {
        cursor: Some(Point::new(200.0, 150.0)),
        ..Default::default()
    };
    assert!(
        canvas
            .update(
                &mut state,
                &Event::Mouse(mouse::Event::CursorMoved {
                    position: Point::new(20.0, 20.0)
                }),
                bounds,
                mouse::Cursor::Unavailable
            )
            .is_some()
    );
    canvas.update(
        &mut state,
        &Event::Mouse(mouse::Event::CursorLeft),
        bounds,
        mouse::Cursor::Unavailable,
    );
    assert!(state.cursor.is_none());
}

#[test]
fn short_endpoint_drag_grows_instead_of_snapping_to_its_source() {
    let mut doc = Document::default();
    let source = doc.add_atom("C", World::default());
    let canvas = MoleculeCanvas {
        tool: Tool::Bond(1),
        ..chain_canvas(&doc, ChainMode::Straight)
    };
    let bounds = Rectangle::new(Point::ORIGIN, iced::Size::new(400.0, 300.0));
    let mut state = State::default();
    let end = Point::new(206.0, 150.0);
    let cursor = mouse::Cursor::Available(end);
    for event in [
        mouse::Event::CursorMoved {
            position: Point::new(200.0, 150.0),
        },
        mouse::Event::ButtonPressed(mouse::Button::Left),
        mouse::Event::CursorMoved { position: end },
    ] {
        canvas.update(&mut state, &Event::Mouse(event), bounds, cursor);
    }
    let action = canvas
        .update(
            &mut state,
            &Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
            bounds,
            cursor,
        )
        .unwrap();
    let Some(Edit::Bond(start, end, Some(id), None)) = action.into_inner().0 else {
        panic!("short drag must extend, not connect the source to itself");
    };
    assert_eq!(id, source);
    assert_eq!(start, World::default());
    assert_eq!(end, World::new(42.0, 0.0));
}

#[test]
fn drag_reuses_atoms_at_the_cursor_or_the_snapped_endpoint() {
    let mut doc = Document::default();
    let source = doc.add_atom("C", World::default());
    let target = doc.add_atom("C", World::new(42.0, 0.0));
    for cursor in [World::new(42.0, 3.0), World::new(80.0, 0.0)] {
        let (end, id) = bond_target(&doc, World::default(), cursor, Some(source), 12.0);
        assert_eq!(id, Some(target));
        assert_eq!(end, World::new(42.0, 0.0));
    }
}

#[test]
fn fast_drag_uses_each_motion_event_instead_of_final_cursor_snapshot() {
    let doc = Document::default();
    let canvas = MoleculeCanvas {
        tool: Tool::Bond(1),
        ..chain_canvas(&doc, ChainMode::Straight)
    };
    let mut state = State::default();
    let bounds = Rectangle {
        x: 200.0,
        y: 100.0,
        width: 400.0,
        height: 300.0,
    };
    let origin = Point::new(350.0, 250.0);
    let end = Point::new(410.0, 250.0);
    let snapshot = mouse::Cursor::Available(end);
    for event in [
        mouse::Event::CursorMoved { position: origin },
        mouse::Event::ButtonPressed(mouse::Button::Left),
        mouse::Event::CursorMoved { position: end },
    ] {
        canvas.update(&mut state, &Event::Mouse(event), bounds, snapshot);
    }
    let action = canvas
        .update(
            &mut state,
            &Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
            bounds,
            snapshot,
        )
        .unwrap();
    let Some(Edit::Bond(start, end, None, None)) = action.into_inner().0 else {
        panic!("drag must produce a bond, not a click");
    };
    assert_eq!(start, World::new(-50.0, 0.0));
    assert_eq!(end, World::new(-8.0, 0.0));
}

/// A drag's published edits, and its preview offset and guides just
/// before release, as `draw_paper` computes them.
pub(super) fn guided_drag(
    canvas: &MoleculeCanvas<'_>,
    from: World,
    to: World,
    modifiers: iced::keyboard::Modifiers,
) -> (Vec<Edit>, Option<(World, Vec<Guide>)>) {
    let bounds = Rectangle::with_size(iced::Size::new(400., 300.));
    let (start, end) = (
        canvas.camera.screen(from, bounds),
        canvas.camera.screen(to, bounds),
    );
    let cursor = mouse::Cursor::Available(end);
    let mut state = State {
        modifiers,
        ..Default::default()
    };
    let mut edits = Vec::new();
    let mut send = |state: &mut State, event| {
        let action = canvas.update(state, &Event::Mouse(event), bounds, cursor);
        edits.extend(action.and_then(|a| a.into_inner().0));
    };
    send(&mut state, mouse::Event::CursorMoved { position: start });
    send(&mut state, mouse::Event::ButtonPressed(mouse::Button::Left));
    send(&mut state, mouse::Event::CursorMoved { position: end });
    let p = canvas.camera.world(end, bounds);
    let preview = match &state.gesture {
        Some(Gesture::Move { start, ids, .. }) => Some(canvas.move_delta(
            &state,
            ids,
            World::new(p.x - start.x, p.y - start.y),
            bounds,
        )),
        Some(Gesture::ArrowHandle { id, index, .. }) => canvas
            .doc
            .arrows
            .iter()
            .find(|a| a.id == *id)
            .map(|a| canvas.arrow_end(&state, a, *index, p, bounds)),
        _ => None,
    };
    send(
        &mut state,
        mouse::Event::ButtonReleased(mouse::Button::Left),
    );
    (edits, preview)
}

/// Move or resize a profile through the real canvas, optionally back to its start.
pub(crate) fn profile_animation_gesture(
    doc: &Document,
    id: u64,
    animation: ProfileAnimation<'_>,
    resize: bool,
    commit: bool,
) -> [Vec<Edit>; 3] {
    let selected = [id];
    let mut canvas = chain_canvas(doc, ChainMode::Straight);
    canvas.tool = Tool::Select;
    canvas.selected = &selected;
    canvas.graphics.profile_animation = Some(animation);
    let bounds = Rectangle::with_size(iced::Size::new(1200., 1000.));
    let (lo, hi) = reshiki::scene::selection_bounds(doc, &selected).unwrap();
    canvas.camera.center = lo.lerp(hi, 0.5);
    let start = if resize {
        canvas.camera.screen(hi, bounds) + Vector::new(FRAME_PADDING_PX, FRAME_PADDING_PX)
    } else {
        canvas.camera.screen(lo.lerp(hi, 0.5), bounds)
    };
    let away = start + Vector::new(30., 20.);
    let mut moves = vec![mouse::Event::CursorMoved { position: away }];
    if !commit {
        moves.push(mouse::Event::CursorMoved { position: start });
    }
    let mut state = State::default();
    let groups = [
        vec![
            mouse::Event::CursorMoved { position: start },
            mouse::Event::ButtonPressed(mouse::Button::Left),
        ],
        moves,
        vec![mouse::Event::ButtonReleased(mouse::Button::Left)],
    ];
    let mut phase = 0;
    groups.map(|events| {
        let edits = events.into_iter().filter_map(|event| {
            canvas.update(&mut state, &Event::Mouse(event), bounds, mouse::Cursor::Available(start))
                .and_then(|action| action.into_inner().0)
        }).collect();
        if phase == 0 {
            if resize {
                assert!(matches!(&state.gesture, Some(Gesture::Transform(drag)) if matches!(drag.handle, Handle::Resize(_))));
            } else {
                assert!(matches!(state.gesture, Some(Gesture::Move { .. })));
            }
        } else if phase == 2 {
            assert!(state.gesture.is_none());
        }
        phase += 1;
        edits
    })
}

fn rectangle(doc: &mut Document, lo: World, hi: World) -> u64 {
    let id = doc.next_id();
    doc.graphics.push(Graphic::dragged(
        id,
        GraphicKind::Rectangle,
        lo,
        hi,
        GraphicStyle::default(),
        BracketSides::Both,
        false,
    ));
    id
}

#[test]
fn smart_guides_snap_whole_objects_and_the_preview_matches_the_release() {
    use iced::keyboard::Modifiers;
    let mut doc = Document::default();
    rectangle(&mut doc, World::new(-150., -100.), World::new(-90., -60.));
    let moving = rectangle(&mut doc, World::new(0., 0.), World::new(60., 40.));
    let mut canvas = chain_canvas(&doc, ChainMode::Straight);
    canvas.tool = Tool::Select;
    // Drag by (-3, -97): the top edges end 3 px apart and snap together.
    let (from, to) = (World::new(0., 20.), World::new(-3., -77.));
    let released = |canvas: &MoleculeCanvas<'_>, modifiers| {
        let (edits, preview) = guided_drag(canvas, from, to, modifiers);
        let last = edits.last().cloned();
        let (d, guides) = preview.expect("A move preview");
        let (ids, x, y) = match last {
            Some(Edit::Move(ids, x, y) | Edit::Duplicate(ids, x, y)) => (ids, x, y),
            other => panic!("{other:?}"),
        };
        assert_eq!(ids, [moving]);
        assert_eq!((d.x, d.y), (x, y), "the preview agrees with the release");
        (World::new(x, y), guides)
    };
    let (snapped, guides) = released(&canvas, Modifiers::empty());
    assert_eq!(snapped, World::new(-3., -100.));
    // Same-size objects: one center guide spans both.
    assert!(
        guides
            .iter()
            .any(|g| matches!(g, Guide::Align { axis: Axis::Y, .. })),
        "{guides:?}"
    );
    // Shift keeps the vertical axis and still snaps along it; a copy snaps too.
    assert_eq!(released(&canvas, Modifiers::SHIFT).0, World::new(0., -100.));
    let copy = guided_drag(&canvas, from, to, Modifiers::COMMAND | Modifiers::SHIFT);
    assert!(matches!(copy.0.last(), Some(Edit::Duplicate(_, x, y)) if (*x, *y) == (0., -100.)));
    // Option/Alt, or the setting off, moves freely without guides.
    let (free, guides) = released(&canvas, Modifiers::ALT);
    assert_eq!((free, guides), (World::new(-3., -97.), vec![]));
    canvas.smart_guides = false;
    let (free, guides) = released(&canvas, Modifiers::empty());
    assert_eq!((free, guides), (World::new(-3., -97.), vec![]));
}

#[test]
fn smart_guides_leave_part_of_a_molecule_to_its_bond_constraints() {
    let mut doc = Document::default();
    let a = doc.add_atom("C", World::new(0., 0.));
    let b = doc.add_atom("C", World::new(42., 0.));
    doc.add_bond(a, b, 1, "plain");
    rectangle(&mut doc, World::new(-40., -120.), World::new(0., -80.));
    let mut canvas = chain_canvas(&doc, ChainMode::Straight);
    canvas.tool = Tool::Select;
    let selected = [b];
    canvas.selected = &selected;
    let drag = |canvas: &MoleculeCanvas<'_>| {
        guided_drag(
            canvas,
            World::new(42., 0.),
            World::new(3., -80.),
            Default::default(),
        )
    };
    let (guided, preview) = drag(&canvas);
    canvas.smart_guides = false;
    assert_eq!(
        format!("{:?}", guided.last()),
        format!("{:?}", drag(&canvas).0.last())
    );
    assert!(preview.is_some_and(|(_, guides)| guides.is_empty()));
}

#[test]
fn arrow_ends_snap_along_their_fixed_angle_to_other_objects() {
    let mut doc = Document::default();
    let target = rectangle(&mut doc, World::new(100., -30.), World::new(160., 30.));
    let arrow = doc.next_id();
    doc.arrows.push(reshiki::document::Arrow::new(
        arrow,
        World::new(0., 0.),
        World::new(80., 0.),
        Default::default(),
        Default::default(),
    ));
    let (lo, _) = reshiki::scene::selection_bounds(&doc, &[target]).expect("bounds");
    let mut canvas = chain_canvas(&doc, ChainMode::Straight);
    canvas.tool = Tool::Select;
    let selected = [arrow];
    canvas.selected = &selected;
    let to = World::new(lo.x - 4., 2.);
    let (edits, preview) = guided_drag(&canvas, World::new(80., 0.), to, Default::default());
    let Some(Edit::ArrowHandle(id, 1, end)) = edits.last().cloned() else {
        panic!("{edits:?}");
    };
    assert_eq!(id, arrow);
    assert!((end.x - lo.x).abs() < 1e-3 && end.y.abs() < 1e-3, "{end:?}");
    let (preview, guides) = preview.expect("A handle preview");
    assert_eq!(preview, end);
    // The target's left edge, and its middle line, which the arrow already sits on.
    assert!(
        matches!(
            guides.as_slice(),
            [
                Guide::Align { axis: Axis::X, at: x, .. },
                Guide::Align { axis: Axis::Y, at: y, .. },
            ] if *x == end.x && *y == 0.
        ),
        "{guides:?}"
    );
    // Option/Alt frees the end from both the angle steps and the guides.
    let (edits, _) = guided_drag(
        &canvas,
        World::new(80., 0.),
        to,
        iced::keyboard::Modifiers::ALT,
    );
    assert!(matches!(edits.last(), Some(Edit::ArrowHandle(_, 1, end)) if *end == to));
}

#[test]
fn grid_dots_sit_on_bond_length_steps_from_the_origin() {
    let bounds = Rectangle::with_size(iced::Size::new(400., 300.));
    let at = |zoom| Camera {
        center: World::new(13., -7.),
        zoom,
    };
    let on = |v: f32, step: f32| (v / step - (v / step).round()).abs() < 1e-3;
    // Zoom 1: whole 42-unit steps, with half steps 21 px apart between them.
    let dots = grid_dots(at(1.), bounds, 42.);
    for (p, major) in &dots {
        let w = at(1.).world(*p, bounds);
        assert!(on(w.x, 21.) && on(w.y, 21.), "{w:?}");
        assert_eq!(*major, on(w.x, 42.) && on(w.y, 42.), "{w:?}");
    }
    assert_eq!(dots.len(), 19 * 14);
    assert!(dots.iter().any(|(_, major)| !major));
    // Half steps under 12 px apart are dropped; steps under 10 px hide the grid.
    let zoomed_out = grid_dots(at(0.5), bounds, 42.);
    assert!(!zoomed_out.is_empty() && zoomed_out.iter().all(|(_, major)| *major));
    assert!(grid_dots(at(0.2), bounds, 42.).is_empty());
}

#[test]
fn large_grids_bound_dot_count_without_moving_the_world_origin() {
    for size in [iced::Size::new(3840., 2160.), iced::Size::new(7680., 4320.)] {
        let bounds = Rectangle::with_size(size);
        for step in [10., 24., 42.] {
            let camera = Camera {
                center: World::new(13., -7.),
                zoom: 1.,
            };
            let dots = grid_dots(camera, bounds, step);
            assert!(!dots.is_empty() && dots.len() <= 8192);
            for (point, major) in dots {
                let world = camera.world(point, bounds);
                assert!(major);
                for value in [world.x, world.y] {
                    assert!((value / step - (value / step).round()).abs() < 1e-3);
                }
            }
        }
    }
}

#[test]
fn mechanism_attachment_92_pointer_click_bypass_drag_and_escape_dispatch() {
    use reshiki::arrow_anchors::Pick;
    let mut doc = Document::default();
    let atom = doc.add_atom("O", World::default());
    let source = Pick::Atom(atom);
    let mut canvas = chain_canvas(&doc, ChainMode::Straight);
    canvas.tool = Tool::Arrow;
    canvas.arrows.preset = reshiki::arrows::Preset::Curved;
    let point = Point::new(200., 150.);
    assert!(matches!(
        pointer_gesture(&canvas, point, point),
        Edit::ArrowTarget(_, false)
    ));
    assert!(matches!(
        pointer_gesture_with(&canvas, point, point, iced::keyboard::Modifiers::ALT),
        Edit::ArrowTarget(_, true)
    ));
    assert!(matches!(
        pointer_gesture(&canvas, point, Point::new(260., 160.)),
        Edit::Bond(_, _, None, None)
    ));
    canvas.arrows.attach_targets = false;
    assert!(matches!(
        pointer_gesture(&canvas, point, point),
        Edit::Click(_)
    ));
    canvas.arrows.attach_targets = true;
    canvas.arrows.source = Some(&source);
    let mut state = State::default();
    let bounds = Rectangle::with_size(iced::Size::new(400., 300.));
    let event = Event::Keyboard(iced::keyboard::Event::KeyPressed {
        key: iced::keyboard::Key::Named(iced::keyboard::key::Named::Escape),
        modified_key: iced::keyboard::Key::Named(iced::keyboard::key::Named::Escape),
        physical_key: iced::keyboard::key::Physical::Code(iced::keyboard::key::Code::Escape),
        location: iced::keyboard::Location::Standard,
        modifiers: Default::default(),
        text: None,
        repeat: false,
    });
    assert!(matches!(
        canvas
            .update(&mut state, &event, bounds, mouse::Cursor::Available(point))
            .unwrap()
            .into_inner()
            .0,
        Some(Edit::CancelArrowSource)
    ));
}

#[test]
fn mechanism_attachment_92_mark_drag_preview_resolves_same_geometry_as_commit() {
    let mut doc = Document::from_native_file(include_bytes!(
        "../../tests/fixtures/mechanism-attachments-92/before.rsk"
    ))
    .unwrap();
    let source = reshiki::arrow_anchors::pick(&doc, World::new(0., -29.166668), 2.).unwrap();
    reshiki::arrow_anchors::create(
        &mut doc,
        &source,
        &reshiki::arrow_anchors::Pick::Atom(1),
        reshiki::arrows::Preset::Curved,
        reshiki::arrows::ArrowStyle::preset(reshiki::arrows::Preset::Curved),
    )
    .unwrap();
    let bounds = Rectangle::with_size(iced::Size::new(400., 300.));
    let target = World::new(-7., -45.);
    let canvas = chain_canvas(&doc, ChainMode::Straight);
    let screen = canvas.camera.screen(target, bounds);
    let atom = doc.atom(2).unwrap();
    let start = atom
        .position
        .offset(atom.marks[0].offset.x, atom.marks[0].offset.y);
    let state = State {
        gesture: Some(Gesture::AtomMark {
            id: 2,
            index: 0,
            start,
        }),
        cursor: Some(screen),
        ..Default::default()
    };
    let preview = canvas.pointer_preview_document(&state, bounds);
    let mut committed = doc.clone();
    let atom = committed.atom(2).unwrap();
    let placed = reshiki::scientific::orbit_mark(&committed, atom, &atom.marks[0], target, false);
    committed.atom_mut(2).unwrap().marks[0] = placed;
    let _ = reshiki::transaction::reconcile(&mut committed, doc.clone()).unwrap();
    assert_eq!(preview, committed);
    // A click on the handle neither previews nor commits a move.
    let at = canvas.camera.screen(start.offset(0.5, 0.), bounds);
    let mut state = State {
        cursor: Some(at),
        ..state
    };
    let preview = canvas.pointer_preview_document(&state, bounds);
    assert_eq!(preview.atom(2).unwrap().marks, doc.atom(2).unwrap().marks);
    let edit = canvas
        .update(
            &mut state,
            &Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
            bounds,
            mouse::Cursor::Available(at),
        )
        .and_then(|a| a.into_inner().0);
    assert!(edit.is_none(), "{edit:?}");
}

#[test]
fn mechanism_attachment_379_aimed_end_preview_matches_the_commit() {
    let mut doc = Document::default();
    let c = doc.add_atom("C", World::new(0., 0.));
    for (degrees, symbol, order) in [(270f32, "O", 2), (150., "C", 1), (30., "C", 1)] {
        let (s, k) = degrees.to_radians().sin_cos();
        let n = doc.add_atom(symbol, World::new(42. * k, 42. * s));
        doc.add_bond(c, n, order, "plain");
    }
    let o = doc.add_atom("O", World::new(-120., 0.));
    reshiki::scientific::attach(
        doc.atom_mut(o).unwrap(),
        reshiki::scientific::SymbolKind::LonePair,
        World::new(25., 0.),
    )
    .unwrap();
    let source = reshiki::arrow_anchors::pick(&doc, World::new(-95., 0.), 2.).unwrap();
    let id = reshiki::arrow_anchors::create(
        &mut doc,
        &source,
        &reshiki::arrow_anchors::Pick::Atom(c),
        reshiki::arrows::Preset::Curved,
        reshiki::arrows::ArrowStyle::preset(reshiki::arrows::Preset::Curved),
    )
    .unwrap();
    let bounds = Rectangle::with_size(iced::Size::new(400., 300.));
    let canvas = chain_canvas(&doc, ChainMode::Straight);
    // Drag the arrival square up-left, toward the C=O axis.
    let end = doc.arrows[0].end;
    let screen = canvas.camera.screen(end.offset(-11.5, -16.4), bounds);
    let target = canvas.camera.world(screen, bounds);
    let state = State {
        gesture: Some(Gesture::ArrowHandle {
            id,
            index: 4,
            free: false,
            grab: World::default(),
        }),
        cursor: Some(screen),
        ..Default::default()
    };
    let preview = canvas.pointer_preview_document(&state, bounds);
    let mut committed = doc.clone();
    reshiki::arrow_anchors::edit_handle(&mut committed, id, 4, target);
    let _ = reshiki::transaction::reconcile(&mut committed, doc.clone()).unwrap();
    assert_eq!(preview, committed);
    // The aimed end backed away from the bond ink rather than staying put.
    let mut bare = doc.clone();
    bare.arrows[0].edit_handle(4, target);
    assert_ne!(preview.arrows[0].end, bare.arrows[0].end);
}

#[test]
fn arrow_end_drag_preview_keeps_condition_labels_like_the_commit() {
    let mut doc = Document::default();
    doc.arrows.push(reshiki::document::Arrow::new(
        1,
        World::new(0., 0.),
        World::new(120., 0.),
        reshiki::arrows::Preset::Forward,
        reshiki::arrows::ArrowStyle::preset(reshiki::arrows::Preset::Forward),
    ));
    let before = doc.clone();
    let mut text = reshiki::document::Annotation {
        background: None,
        angle: 0.,
        id: 2,
        position: World::default(),
        text: "Pd/C, H2, EtOAc, rt".into(),
        format: Default::default(),
    };
    let (w, h) = text.size();
    text.position = World::new(60. - w / 2., -12. - h / 2.);
    doc.annotations.push(text);
    let _ = reshiki::transaction::reconcile(&mut doc, before).unwrap();
    assert_eq!(doc.arrow_labels.len(), 1);
    let minimum = reshiki::arrow_labels::minimum_length(&doc, 1).unwrap();
    let bounds = Rectangle::with_size(iced::Size::new(400., 300.));
    let start = doc.arrows[0].start;
    let canvas = chain_canvas(&doc, ChainMode::Straight);
    let state = State {
        gesture: Some(Gesture::ArrowHandle {
            id: 1,
            index: 1,
            free: false,
            grab: World::default(),
        }),
        cursor: Some(canvas.camera.screen(start.offset(5., 0.), bounds)),
        ..Default::default()
    };
    let preview = canvas.pointer_preview_document(&state, bounds);
    let arrow = &preview.arrows[0];
    assert_eq!(preview.arrow_labels, doc.arrow_labels);
    assert_eq!(arrow.start, start);
    assert!(arrow.end.x > start.x);
    assert!((arrow.start.distance(arrow.end) - minimum).abs() < 1e-3);
    let mut committed = doc.clone();
    committed.arrows[0].end = arrow.end;
    let _ = reshiki::transaction::reconcile(&mut committed, doc.clone()).unwrap();
    assert_eq!(preview.annotations, committed.annotations);
}

#[test]
fn haloed_labels_painted_over_lower_graphics_select_their_atom() {
    use reshiki::{graphics::GraphicKind, palette::Color, scientific::OrbitalKind};
    let mut doc = Document::default();
    let atom = doc.add_atom("N", World::default());
    doc.atom_mut(atom).unwrap().no_implicit = true;
    let probe = reshiki::scene::primitives(&doc)
        .into_iter()
        .find_map(|primitive| match primitive {
            reshiki::scene::Primitive::Text {
                position,
                text,
                size,
                style,
                ..
            } => reshiki::style::text_ink_boxes(&text, size, &style)
                .first()
                .map(|(lo, hi)| position.offset((lo.x + hi.x) * 0.5, (lo.y + hi.y) * 0.5)),
            _ => None,
        })
        .unwrap();
    let filled = GraphicStyle {
        fill: Some(Color::Ink),
        ..Default::default()
    };
    let mut cover = Graphic::dragged(
        doc.next_id(),
        GraphicKind::Rectangle,
        World::new(-20., -20.),
        World::new(20., 20.),
        filled.clone(),
        BracketSides::Both,
        false,
    );
    cover.layer = 0;
    let cover_id = cover.id;
    doc.graphics.push(cover);
    let mut orbital = Graphic::dragged(
        doc.next_id(),
        GraphicKind::Orbital(OrbitalKind::S),
        World::default(),
        World::new(0., -42.),
        GraphicStyle::default(),
        BracketSides::Both,
        false,
    );
    orbital.layer = 1;
    doc.graphics.push(orbital);
    assert_eq!(
        hit::hit_object(&doc, probe, 1.),
        Some(atom),
        "The label is painted above the rectangle beneath its orbital"
    );
    doc.graphics[0].layer = 2;
    assert_eq!(hit::hit_object(&doc, probe, 1.), Some(cover_id));
}

#[test]
fn marks_raised_with_a_haloed_label_select_their_atom_over_the_orbital() {
    use reshiki::{
        graphics::GraphicKind,
        palette::Color,
        scientific::{OrbitalKind, SymbolKind},
    };
    let mut doc = Document::default();
    let atom = doc.add_atom("N", World::default());
    let a = doc.atom_mut(atom).unwrap();
    a.no_implicit = true;
    reshiki::scientific::attach(a, SymbolKind::LonePair, World::new(0., -18.)).unwrap();
    let mut orbital = Graphic::dragged(
        doc.next_id(),
        GraphicKind::Orbital(OrbitalKind::S),
        World::default(),
        World::new(0., -42.),
        GraphicStyle {
            fill: Some(Color::Ink),
            ..Default::default()
        },
        BracketSides::Both,
        false,
    );
    orbital.layer = 1;
    let orbital_id = orbital.id;
    doc.graphics.push(orbital);
    let a = doc.atom(atom).unwrap();
    let probe = reshiki::graphics::flattened(
        &reshiki::scientific::styled_mark_parts(a, &doc.drawing_style)[0].commands,
    )[0][0];
    assert_eq!(reshiki::scene::atom_label_hit(&doc, probe, 0.), None);
    assert_eq!(
        hit::hit_object(&doc, World::new(0., 30.), 1.),
        Some(orbital_id)
    );
    assert_eq!(
        hit::hit_object(&doc, probe, 1.),
        Some(atom),
        "The mark is painted above the orbital with its label"
    );
}

#[test]
fn readable_foreground_orbital_labels_select_the_atom_and_other_filled_graphics_keep_precedence() {
    use reshiki::{
        graphics::GraphicKind, palette::Color, scene::Primitive, scientific::OrbitalKind,
    };
    let mut doc = Document::default();
    let atom = doc.add_atom("O", World::default());
    doc.atom_mut(atom).unwrap().label_h = 1;
    let probes: Vec<_> = reshiki::scene::primitives(&doc)
        .into_iter()
        .flat_map(|primitive| {
            if let Primitive::Text {
                position,
                text,
                size,
                style,
                ..
            } = primitive
            {
                reshiki::style::text_ink_boxes(&text, size, &style)
                    .into_iter()
                    .map(|(lo, hi)| position.offset((lo.x + hi.x) * 0.5, (lo.y + hi.y) * 0.5))
                    .collect()
            } else {
                Vec::new()
            }
        })
        .collect();
    assert!(probes.len() >= 2, "Probe both O and its H label");
    let orbital = doc.next_id();
    let mut graphic = Graphic::dragged(
        orbital,
        GraphicKind::Orbital(OrbitalKind::S),
        World::default(),
        World::new(0., -42.),
        GraphicStyle::default(),
        BracketSides::Both,
        false,
    );
    graphic.layer = 1;
    assert!(
        probes.iter().all(|&p| graphic.hit(p, 1.)),
        "Original filled orbital geometry covers the labels"
    );
    doc.graphics.push(graphic);
    let before = doc.clone();
    for &probe in &probes {
        assert_eq!(hit::hit_object(&doc, probe, 1.), Some(atom));
    }
    assert_eq!(
        hit::hit_object(&doc, World::new(-30., 0.), 1.),
        Some(orbital)
    );
    assert_eq!(
        doc, before,
        "Hit testing cannot change chemistry or geometry"
    );
    let circle = doc.next_id();
    let mut ordinary = Graphic::dragged(
        circle,
        GraphicKind::Ellipse,
        World::new(-42., -42.),
        World::new(42., 42.),
        GraphicStyle {
            fill: Some(Color::Ink),
            ..Default::default()
        },
        BracketSides::Both,
        false,
    );
    ordinary.layer = 2;
    doc.graphics.push(ordinary);
    for probe in probes {
        assert_eq!(hit::hit_object(&doc, probe, 1.), Some(circle));
    }
}

/// #668: at Fit the whole drawing is on screen. A hover that only moves the
/// pointer must reuse the scene's tessellated geometry instead of rebuilding
/// every bond and label path on each frame.
#[tokio::test]
#[ignore = "Scene geometry reuse; requires a headless renderer"]
async fn pointer_hover_redraw_reuses_scene_geometry_at_fit() {
    let renderer = <Renderer as iced::advanced::renderer::Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .expect("Headless renderer");
    let gallery: Document =
        serde_json::from_str(include_str!("../../assets/examples/shortcut-examples.rsk")).unwrap();
    let mut doc = Document::default();
    for copy in 0..4 {
        reshiki::editing::append(&mut doc, &gallery, World::new(copy as f32 * 1800., 0.));
    }
    let (lo, hi) = doc.bounds();
    let bounds = Rectangle::with_size(iced::Size::new(1600., 968.));
    let mut canvas = chain_canvas(&doc, ChainMode::Straight);
    canvas.tool = Tool::Select;
    canvas.camera = Camera {
        center: World::new((lo.x + hi.x) / 2., (lo.y + hi.y) / 2.),
        zoom: ((bounds.width - 40.) / (hi.x - lo.x)).min((bounds.height - 40.) / (hi.y - lo.y)),
    };
    let mut state = State::default();
    let tessellated = |canvas: &MoleculeCanvas<'_>, state: &State, point: Point| {
        render::DRAWN_PRIMITIVES.with(|n| n.set(0));
        canvas.draw(
            state,
            &renderer,
            &Theme::Light,
            bounds,
            mouse::Cursor::Available(point),
        );
        render::DRAWN_PRIMITIVES.with(std::cell::Cell::get)
    };
    let first = Point::new(400., 400.);
    state.cursor = Some(first);
    let built = tessellated(&canvas, &state, first);
    assert!(built > 1000, "the first draw builds the scene: {built}");
    let moved = Point::new(900., 500.);
    state.cursor = Some(moved);
    assert_eq!(
        tessellated(&canvas, &state, moved),
        0,
        "hover redrew the scene primitives"
    );
    canvas.camera.center.x += 1.;
    assert!(
        tessellated(&canvas, &state, moved) > 0,
        "moving the camera must rebuild the scene geometry"
    );
    assert_eq!(tessellated(&canvas, &state, moved), 0);
    // The audit's P6: each further pan at Fit re-tessellated every bond.
    for _ in 0..8 {
        canvas.camera.center.x += 20. / canvas.camera.zoom;
        canvas.camera.center.y -= 5. / canvas.camera.zoom;
        assert_eq!(
            tessellated(&canvas, &state, moved),
            0,
            "a pan within the retained margin must shift the scene geometry"
        );
    }
    let selected = doc.all_ids();
    canvas.selected = &selected;
    assert_eq!(
        tessellated(&canvas, &state, moved),
        0,
        "selecting after a pan must reuse the drawing geometry"
    );
    assert_eq!(tessellated(&canvas, &state, moved), 0);
    canvas.selected = &[];
    assert_eq!(
        tessellated(&canvas, &state, moved),
        0,
        "clearing the selection must reuse the drawing geometry"
    );
}

mod hover_performance;

#[test]
fn unmarked_atoms_do_not_change_mark_hit_order_and_hidden_marks_stay_hidden() {
    use reshiki::scientific::{SymbolKind, attach, styled_mark_parts};
    let mut doc = Document::default();
    let a = doc.add_atom("N", World::default());
    let b = doc.add_atom("N", World::default());
    for id in [a, b] {
        attach(
            doc.atom_mut(id).unwrap(),
            SymbolKind::LonePair,
            World::new(0., -18.),
        )
        .unwrap();
    }
    let probe = reshiki::graphics::flattened(
        &styled_mark_parts(doc.atom(b).unwrap(), &doc.drawing_style)[0].commands,
    )[0][0];
    let c = doc.add_atom("C", probe);
    assert_eq!(hit::hit_object(&doc, probe, 1.), Some(b));
    doc.abbreviations
        .push(reshiki::abbreviations::Abbreviation {
            exit: None,
            label: "hidden".into(),
            reverse_label: String::new(),
            anchor: c,
            members: vec![c, b],
            alignment: Default::default(),
            label_style: None,
            label_color_override: false,
            highlight: None,
            highlight_style: None,
        });
    assert_eq!(hit::hit_object(&doc, probe, 1.), Some(a));
    doc.abbreviations.clear();
    doc.atom_mut(b).unwrap().marks.clear();
    assert_eq!(hit::hit_object(&doc, probe, 1.), Some(a));
    doc.atom_mut(a).unwrap().marks.clear();
    assert_eq!(hit::hit_object(&doc, probe, 1.), Some(c));
}

#[test]
fn edit_points_drag_a_selected_brackets_repeat_label_but_keep_its_corner_handle() {
    let mut doc = Document::default();
    doc.graphics.push(Graphic::dragged(
        1,
        reshiki::graphics::GraphicKind::Brackets,
        World::new(-60., -40.),
        World::new(40., 30.),
        Default::default(),
        BracketSides::Both,
        false,
    ));
    doc.generic.repeats.push(reshiki::generic::RepeatUnit {
        bracket: Some(1),
        bracket_objects: vec![],
        members: vec![],
        crossings: vec![],
        crossing_brackets: vec![],
        head_count: None,
        usage: "SRU".into(),
        pattern: reshiki::generic::RepeatPattern::HeadToTail,
        count: reshiki::generic::RepeatCount::Indefinite { label: "n".into() },
        label: "n".into(),
        flip: String::new(),
        label_offset: None,
    });
    let (lo, hi) = doc.generic.repeats[0].label_box(&doc).unwrap();
    let mut canvas = chain_canvas(&doc, ChainMode::Straight);
    canvas.tool = Tool::EditPoints;
    canvas.selected = &[1];
    let screen = |p: World| Point::new(p.x + 200., p.y + 150.);
    let label = screen(lo.lerp(hi, 0.5));
    assert!(matches!(
        pointer_gesture(&canvas, label, label + iced::Vector::new(10., -20.)),
        Edit::RepeatLabelMove(1, World { x: 10., y: -20. })
    ));
    let corner = screen(doc.graphics[0].shape_bounds().1);
    assert!(matches!(
        pointer_gesture(&canvas, corner, corner + iced::Vector::new(10., 10.)),
        Edit::GraphicPoint(1, ..)
    ));
    // Unselected, the label is not a handle.
    canvas.selected = &[];
    let mut state = State::default();
    canvas.update(
        &mut state,
        &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
        Rectangle::with_size(iced::Size::new(400., 300.)),
        mouse::Cursor::Available(label),
    );
    assert!(!matches!(
        state.gesture,
        Some(Gesture::RepeatLabelMove { .. })
    ));
}

#[test]
fn edit_points_arrow_shaft_click_adds_a_node_and_node_handles_drag_click_and_free() {
    use iced::keyboard::Modifiers;
    use reshiki::arrows::{ArrowStyle, FIRST_NODE_HANDLE, Preset};
    let mut doc = Document::default();
    let mut arrow = reshiki::document::Arrow::new(
        1,
        World::new(-120., 0.),
        World::new(120., 0.),
        Preset::Curved,
        ArrowStyle::default(),
    );
    let node = arrow.insert_node(World::new(0., -60.)).unwrap();
    assert_eq!(node, FIRST_NODE_HANDLE);
    doc.arrows.push(arrow);
    let mut canvas = chain_canvas(&doc, ChainMode::Straight);
    canvas.tool = Tool::EditPoints;
    canvas.selected = &[1];
    let bounds = Rectangle::new(Point::ORIGIN, iced::Size::new(400.0, 300.0));
    let screen = |p| canvas.camera.screen(p, bounds);
    let arrow = &doc.arrows[0];
    let point = arrow.nodes[0].point;
    let leaving = arrow.nodes[0].controls[1];

    // A press on the shaft, away from every handle, adds a node there.
    let on_shaft = arrow.point(0.25);
    let mut state = State::default();
    let cursor = mouse::Cursor::Available(screen(on_shaft));
    canvas.update(
        &mut state,
        &Event::Mouse(mouse::Event::CursorMoved {
            position: screen(on_shaft),
        }),
        bounds,
        cursor,
    );
    let pressed = canvas
        .update(
            &mut state,
            &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
            bounds,
            cursor,
        )
        .and_then(|action| action.into_inner().0);
    assert!(
        matches!(pressed, Some(Edit::ArrowNodeInsert(1, p)) if p.distance(on_shaft) < 0.01),
        "{pressed:?}"
    );

    let moved = point.offset(10., -20.);
    assert!(matches!(
        pointer_gesture_with(&canvas, screen(point), screen(moved), Modifiers::empty()),
        Edit::ArrowHandle(1, index, p) if index == node && p.distance(moved) < 0.01
    ));
    // A click or drag inside the node, off its centre, keeps the grab offset.
    let inside = point.offset(4., 3.);
    assert!(matches!(
        pointer_gesture_with(&canvas, screen(inside), screen(inside), Modifiers::empty()),
        Edit::ArrowNodeClick(1, index) if index == node
    ));
    assert!(matches!(
        pointer_gesture_with(&canvas, screen(inside), screen(inside.offset(10., -20.)), Modifiers::empty()),
        Edit::ArrowHandle(1, index, p) if index == node && p.distance(moved) < 0.01
    ));
    let target = leaving.offset(15., 25.);
    assert!(matches!(
        pointer_gesture_with(&canvas, screen(leaving), screen(target), Modifiers::ALT),
        Edit::ArrowControlFree(1, index, p) if index == node + 2 && p.distance(target) < 0.01
    ));
}

#[test]
fn dragging_a_clamped_flask_slides_it_along_the_rod_and_leaves_the_stand() -> Result<(), String> {
    use reshiki::equipment::{builtin, placed, solve};
    let mut doc = Document::default();
    let scale = placed::world_per_mm(&doc, placed::DEFAULT_PT_PER_MM);
    for (id, piece, at) in [
        (1, "reshiki/stand", World::new(0., 0.)),
        (2, "reshiki/clamp-3finger", World::new(200., -200.)),
        (3, "reshiki/rbf-100-15", World::new(300., 100.)),
    ] {
        let d = builtin::find(piece).ok_or("piece")?;
        doc.graphics.push(placed::graphic(id, d, at, scale));
    }
    let middle = |doc: &Document, piece: u64, name: &str| -> Option<[f64; 2]> {
        let g = doc.graphics.iter().find(|g| g.id == piece)?;
        let p = solve::ports(g).into_iter().find(|p| p.at.joint == name)?;
        Some([
            p.point[0] + p.dir[0] * p.length / 2.,
            p.point[1] + p.dir[1] * p.length / 2.,
        ])
    };
    for (moving, hold, target, onto) in [(2, "jaw", 3, "neck-grip"), (3, "boss", 1, "rod")] {
        let (a, b) = (
            middle(&doc, 2, hold).ok_or("hold")?,
            middle(&doc, target, onto).ok_or("target")?,
        );
        let ids = solve::closure(&doc, &[moving]);
        doc.translate(&ids, (b[0] - a[0]) as f32, (b[1] - a[1]) as f32);
        solve::snap(&mut doc, &ids, 14., false).ok_or("snap")?;
    }
    assert_eq!(doc.seats.len(), 2);
    let mut canvas = chain_canvas(&doc, ChainMode::Straight);
    canvas.tool = Tool::Select;
    let bounds = Rectangle::with_size(iced::Size::new(1200., 1200.));
    // Press on the bulb, well away from the clamp.
    let flask = doc.graphics.iter().find(|g| g.id == 3).ok_or("flask")?;
    let (lo, hi) = flask.shape_bounds();
    let bulb = World::new((lo.x + hi.x) / 2., lo.y + 0.75 * (hi.y - lo.y));
    assert_eq!(super::hit::hit_object(&doc, bulb, 10.), Some(3));
    let start = canvas.camera.screen(bulb, bounds);
    let mut state = State::default();
    canvas.update(
        &mut state,
        &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
        bounds,
        mouse::Cursor::Available(start),
    );
    let edit = canvas
        .update(
            &mut state,
            &Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
            bounds,
            mouse::Cursor::Available(Point::new(start.x + 25., start.y - 40.)),
        )
        .and_then(|action| action.into_inner().0)
        .ok_or("Missing move")?;
    let Edit::Move(mut ids, dx, dy) = edit else {
        return Err("Expected move".into());
    };
    ids.sort();
    assert_eq!(ids, [2, 3], "the stand stays");
    assert!(dx.abs() < 0.001 && (dy + 40.).abs() < 0.001, "{dx} {dy}");
    Ok(())
}

#[test]
fn a_selected_pieces_handles_switch_a_valve_on_click_and_set_a_level_by_drag() {
    use iced::keyboard::Modifiers;
    use reshiki::equipment::{builtin, eval::Value, placed, solve::adjust};
    let mut doc = Document::default();
    let tube = builtin::find("reshiki/jy-schlenk-tube").unwrap();
    doc.graphics.push(placed::graphic(
        1,
        tube,
        reshiki::document::Point::new(0., 0.),
        1.,
    ));
    let handles = adjust::handles(&doc.graphics[0]);
    let at = |h: &adjust::Handle| World::new(h.at[0] as f32, h.at[1] as f32);
    let valve = at(handles.iter().find(|h| h.toggle).unwrap());
    let edits = select_drag(&doc, &[1], valve, valve, Modifiers::default());
    assert!(
        edits.iter().any(|e| matches!(e, Edit::PieceParam { id: 1, param, value: Value::State(s) } if param == "valve" && s == "open")),
        "{edits:?}"
    );
    let surface = at(handles.iter().find(|h| h.part.is_none()).unwrap());
    let edits = select_drag(
        &doc,
        &[1],
        surface,
        surface.offset(0., -30.),
        Modifiers::default(),
    );
    assert!(
        edits.iter().any(|e| matches!(e, Edit::PieceParam { param, value: Value::Number(n), .. } if param == "fill" && *n > 0.)),
        "{edits:?}"
    );
    // An unselected piece shows no handles, and Option-drag pulls pieces
    // out as before.
    for (selected, modifiers) in [(&[][..], Modifiers::default()), (&[1][..], Modifiers::ALT)] {
        let edits = select_drag(&doc, selected, valve, valve, modifiers);
        assert!(!edits.iter().any(|e| matches!(e, Edit::PieceParam { .. })));
    }
}

#[test]
fn text_in_a_front_shape_picks_its_own_shape_over_a_filled_one_below() {
    use reshiki::graphics::{BracketSides, Graphic, GraphicKind, GraphicStyle};
    let mut doc = Document::default();
    let shape = |id, lo: World, hi: World| {
        let mut g = Graphic::dragged(
            id,
            GraphicKind::Rectangle,
            lo,
            hi,
            GraphicStyle::default(),
            BracketSides::Both,
            false,
        );
        g.layer = 1;
        g
    };
    let mut below = shape(1, World::new(-100., -100.), World::new(100., 100.));
    below.style.fill = Some(reshiki::palette::Color::Custom([220, 239, 233]));
    doc.graphics.push(below);
    doc.graphics
        .push(shape(2, World::new(-40., -20.), World::new(40., 20.)));
    doc.annotations.push(reshiki::document::Annotation {
        background: None,
        angle: 0.,
        id: 3,
        position: World::default(),
        text: "hν".into(),
        format: Default::default(),
    });
    doc.graphics[1].text = Some(3);
    reshiki::shape_text::reconcile(&mut doc);
    let text = doc.annotations[0].clone();
    let (w, h) = text.size();
    let on_text = text.position.offset(w / 2., h / 2.);
    assert_eq!(hit_object(&doc, on_text, 1.), Some(2));
    // Beside the outlined shape the filled one shows.
    assert_eq!(hit_object(&doc, World::new(70., 70.), 1.), Some(1));
}

#[test]
fn equipment_authoring_measurements_own_raw_clicks_over_selected_handles() {
    use reshiki::graphics::{Graphic, GraphicKind, GraphicStyle};
    let mut doc = Document::default();
    doc.graphics.push(Graphic::dragged(
        1,
        GraphicKind::Rectangle,
        World::new(-40., -30.),
        World::new(40., 30.),
        GraphicStyle::default(),
        Default::default(),
        false,
    ));
    let bounds = Rectangle::new(Point::new(20., 50.), iced::Size::new(600., 400.));
    for rulers in [false, true] {
        let mut canvas = chain_canvas(&doc, ChainMode::Straight);
        canvas.selected = &[1];
        canvas.tool = Tool::Select;
        canvas.camera = Camera {
            center: World::new(15., -20.),
            zoom: 2.,
        };
        canvas.guides.rulers = rulers;
        canvas.equipment_authoring = Some(EquipmentAuthoring {
            points: &[],
            measuring: true,
            direction: None,
            ..Default::default()
        });
        let paper = canvas.guides.paper(bounds);
        let mut state = State::default();
        for world in [World::new(-40., -30.), World::new(40., 30.)] {
            let local = canvas.camera.screen(world, paper);
            let pointer = local + iced::Vector::new(paper.x, paper.y);
            let cursor = mouse::Cursor::Available(pointer);
            canvas.update(
                &mut state,
                &Event::Mouse(mouse::Event::CursorMoved { position: pointer }),
                bounds,
                cursor,
            );
            let action = canvas
                .update(
                    &mut state,
                    &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
                    bounds,
                    cursor,
                )
                .unwrap();
            let Some(Edit::EquipmentAuthoringPoint(point)) = action.into_inner().0 else {
                panic!("Measurement owns the handle");
            };
            assert!(point.distance(world) < 0.001, "{point:?} != {world:?}");
            assert!(state.gesture.is_none());
            let released = canvas.update(
                &mut state,
                &Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
                bounds,
                cursor,
            );
            assert!(
                released.and_then(|action| action.into_inner().0).is_none(),
                "No edit on release"
            );
        }
        canvas.equipment_authoring = Some(EquipmentAuthoring {
            points: &[],
            measuring: false,
            direction: None,
            ..Default::default()
        });
        let pointer = Point::new(bounds.center_x(), bounds.center_y());
        let cursor = mouse::Cursor::Available(pointer);
        let action = canvas
            .update(
                &mut state,
                &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
                bounds,
                cursor,
            )
            .unwrap();
        assert!(
            matches!(
                action.into_inner().0,
                Some(Edit::EquipmentAuthoringShape { .. })
            ),
            "The draft owns shape selection without starting a drawing gesture"
        );
        assert!(state.gesture.is_none());
    }
}

fn borderless_table_fixture(degrees: f32, reflected: bool, zero_width: bool) -> Document {
    use reshiki::graphics::table::{Border, Cell, Side, Table};
    let mut doc = Document::default();
    let mut graphic = Graphic::dragged(
        1,
        reshiki::graphics::GraphicKind::Rectangle,
        World::default(),
        World::new(160., 100.),
        Default::default(),
        Default::default(),
        false,
    );
    let (s, c) = degrees.to_radians().sin_cos();
    let sign = if reflected { -1. } else { 1. };
    graphic.axis_x = World::new(160. * c * sign, 160. * s * sign);
    graphic.axis_y = World::new(-100. * s, 100. * c);
    graphic.origin = World::new(
        -(graphic.axis_x.x + graphic.axis_y.x) / 2.,
        -(graphic.axis_x.y + graphic.axis_y.y) / 2.,
    );
    graphic.kind = reshiki::graphics::GraphicKind::Table;
    graphic.layer = 9;
    graphic.table = Some(Box::new(Table {
        cells: [(0., 0.4), (0.6, 1.)]
            .into_iter()
            .enumerate()
            .map(|(i, (lo, hi))| Cell {
                id: i as u32 + 1,
                lo: World::new(lo, 0.),
                hi: World::new(hi, 1.),
                members: if i == 0 { vec![2] } else { vec![] },
                borders: if zero_width {
                    [Side::Left, Side::Top, Side::Bottom, Side::Right]
                        .map(|side| Border {
                            side,
                            width_pt: 0.,
                            color: reshiki::palette::Color::Ink,
                            pattern: Default::default(),
                        })
                        .to_vec()
                } else {
                    vec![]
                },
            })
            .collect(),
    }));
    let position = graphic.table.as_ref().unwrap().cells[0]
        .frame(&graphic)
        .unwrap()
        .point(World::new(0.5, 0.5))
        .offset(-10., -17.5);
    doc.annotations.push(reshiki::document::Annotation {
        background: None,
        id: 2,
        position,
        text: "H".into(),
        format: Default::default(),
        angle: 0.,
    });
    assert!(graphic.commands().is_empty());
    doc.graphics.push(graphic);
    doc.validate().unwrap();
    doc
}

#[test]
fn borderless_table_pointer_selects_transparent_rotated_and_reflected_cells() {
    use reshiki::graphics::table::Frame;
    let bounds = Rectangle::with_size(iced::Size::new(400., 300.));
    for zero_width in [false, true] {
        for (degrees, reflected) in [(0., false), (37., false), (37., true)] {
            let doc = borderless_table_fixture(degrees, reflected, zero_width);
            let frame = Frame::of(&doc.graphics[0]).unwrap();
            let blank = frame.point(World::new(0.8, 0.5));
            assert_eq!(hit::hit_object(&doc, blank, 3.), Some(1));
            assert_eq!(
                hit::hit_selection_cached(&doc, blank, 3., &mut cache::SceneCache::default()),
                vec![1]
            );
            assert!(
                hit_selection(&doc, frame.point(World::new(0.5, 0.5)), 0.).is_empty(),
                "A sparse grid gap is not a cell"
            );
            assert!(hit_selection(&doc, frame.point(World::new(-0.05, 0.5)), 0.).is_empty());
            assert!(hit_selection(&doc, frame.point(World::new(-0.005, 0.5)), 3.).is_empty());
            let canvas = MoleculeCanvas {
                tool: Tool::Select,
                ..chain_canvas(&doc, ChainMode::Straight)
            };
            let cursor = canvas.camera.screen(blank, canvas.guides.paper(bounds));
            assert!(bounds.contains(cursor));
            let mut state = State::default();
            let _ = canvas.update(
                &mut state,
                &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
                bounds,
                mouse::Cursor::Available(cursor),
            );
            let edit = canvas
                .update(
                    &mut state,
                    &Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
                    bounds,
                    mouse::Cursor::Available(cursor),
                )
                .unwrap()
                .into_inner()
                .0
                .unwrap();
            let Edit::Select(ids) = edit else {
                panic!("Expected table selection");
            };
            assert_eq!(ids, vec![1]);
            assert!(
                hit::region_selection(
                    &doc,
                    &[],
                    &frame.corners(),
                    iced::keyboard::Modifiers::empty()
                )
                .contains(&1)
            );
            assert!(doc.graphics[0].commands().is_empty());
        }
    }
}

#[test]
fn borderless_table_surface_keeps_caption_bond_and_unrelated_ink_priority() {
    use reshiki::graphics::table::{Border, Side};
    let mut doc = borderless_table_fixture(0., false, false);
    let caption = doc.annotations[0].position.offset(10., 10.);
    assert_eq!(hit_selection(&doc, caption, 3.), vec![2]);
    let a = doc.add_atom("C", World::new(-70., 30.));
    let b = doc.add_atom("O", World::new(-30., 30.));
    doc.add_bond(a, b, 1, "plain");
    doc.graphics[0].table.as_mut().unwrap().cells[0]
        .members
        .extend([a, b]);
    assert_eq!(hit_selection(&doc, World::new(-70., 30.), 3.), vec![a]);
    assert_eq!(hit_selection(&doc, World::new(-50., 30.), 3.), vec![a, b]);
    let mut cover = Graphic::dragged(
        doc.next_id(),
        reshiki::graphics::GraphicKind::Rectangle,
        World::new(38., -10.),
        World::new(58., 10.),
        Default::default(),
        Default::default(),
        false,
    );
    cover.style.fill = Some(reshiki::palette::Color::Ink);
    cover.layer = -10;
    let lower = cover.id;
    doc.graphics.push(cover.clone());
    cover.id = doc.next_id();
    cover.layer = -9;
    let upper = cover.id;
    doc.graphics.push(cover);
    assert_eq!(hit_selection(&doc, World::new(48., 0.), 3.), vec![upper]);
    doc.graphics[1].layer = -8;
    assert_eq!(hit_selection(&doc, World::new(48., 0.), 3.), vec![lower]);
    assert!(doc.graphics[0].commands().is_empty());
    doc.graphics[0].table.as_mut().unwrap().cells[1]
        .borders
        .push(Border {
            side: Side::Top,
            width_pt: 1.,
            color: reshiki::palette::Color::Ink,
            pattern: Default::default(),
        });
    assert!(!doc.graphics[0].commands().is_empty());
    assert_eq!(hit_selection(&doc, World::new(48., -50.), 3.), vec![1]);
    doc.validate().unwrap();
}

#[test]
fn borderless_table_surface_yields_to_a_visible_3d_model() {
    let mut doc = borderless_table_fixture(0., false, true);
    let a = doc.add_atom("C", World::new(40., 0.));
    let b = doc.add_atom("O", World::new(60., 0.));
    doc.add_bond(a, b, 1, "plain");
    let atoms = [(a, [-0.7, 0., 0.]), (b, [0.7, 0., 0.])]
        .map(|(id, xyz)| reshiki::models3d::Placed { id, xyz })
        .to_vec();
    let model = reshiki::models3d::Model3d::new(
        &doc,
        atoms,
        vec![],
        reshiki::models3d::ForceField::Mmff94s,
    );
    doc.models.push(model);
    reshiki::models3d::set_display(&mut doc, 0, reshiki::models3d::Display::ThreeD);
    let (lo, hi) = reshiki::models3d::frame(&doc, &doc.models[0]).unwrap();
    let probe = lo.lerp(hi, 0.5);
    assert!(
        reshiki::graphics::table::cell_frames(&doc.graphics[0]).any(|frame| frame.contains(probe))
    );
    assert_eq!(hit_selection(&doc, probe, 3.), vec![a, b]);
    assert!(doc.graphics[0].commands().is_empty());
}

#[test]
fn a_press_the_canvas_takes_holds_the_pointer_even_if_the_batch_cursor_left() {
    let doc = Document::default();
    let pointer = super::Pointer::default();
    let canvas = MoleculeCanvas {
        pointer: Some(&pointer),
        ..chain_canvas(&doc, ChainMode::Straight)
    };
    let bounds = Rectangle::with_size(iced::Size::new(800., 600.));
    let mut state = State::default();
    let inside = Point::new(400., 300.);
    canvas.update(
        &mut state,
        &Event::Mouse(mouse::Event::CursorMoved { position: inside }),
        bounds,
        mouse::Cursor::Available(inside),
    );
    // Iced batched the press with later motion: its final cursor is already
    // over the inspector, but the canvas starts the drag at the stored one.
    let beyond = Point::new(900., 300.);
    canvas.update(
        &mut state,
        &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
        bounds,
        mouse::Cursor::Available(beyond),
    );
    assert!(state.gesture.is_some(), "the canvas started a drag");
    assert!(pointer.held());
    canvas.update(
        &mut state,
        &Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
        bounds,
        mouse::Cursor::Available(beyond),
    );
    assert!(state.gesture.is_none());
    assert!(pointer.held(), "the release's own edit is still on its way");
}

#[test]
fn a_cancelled_drag_or_a_touch_press_reports_the_canvas_pressed_exactly_while_held() {
    let mut doc = Document::default();
    doc.add_atom("C", World::new(0., 0.));
    let canvas = MoleculeCanvas {
        tool: Tool::Select,
        ..chain_canvas(&doc, ChainMode::Straight)
    };
    let bounds = Rectangle::with_size(iced::Size::new(400., 300.));
    let atom = Point::new(200., 150.);
    let mut state = State::default();
    canvas.update(
        &mut state,
        &Event::Mouse(mouse::Event::CursorMoved { position: atom }),
        bounds,
        mouse::Cursor::Available(atom),
    );
    canvas.update(
        &mut state,
        &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
        bounds,
        mouse::Cursor::Available(atom),
    );
    assert!(state.selection_press.is_some() && state.pressed());
    // Losing focus cancels the drag, and with it the whole press.
    canvas.update(
        &mut state,
        &Event::Window(iced::window::Event::Unfocused),
        bounds,
        mouse::Cursor::Available(atom),
    );
    assert!(!state.pressed(), "a cancelled drag leaves no press behind");

    // A finger is held from the press the canvas captures, before any motion.
    let mut state = State::default();
    let finger = iced::touch::Finger(0);
    canvas.update(
        &mut state,
        &Event::Touch(iced::touch::Event::FingerPressed {
            id: finger,
            position: atom,
        }),
        bounds,
        mouse::Cursor::Available(atom),
    );
    assert!(state.pressed(), "the touched atom is held");
    canvas.update(
        &mut state,
        &Event::Touch(iced::touch::Event::FingerLifted {
            id: finger,
            position: atom,
        }),
        bounds,
        mouse::Cursor::Available(atom),
    );
    assert!(!state.pressed());
}

#[test]
fn two_finger_navigation_cancels_the_inspector_reveal_from_a_tap() {
    use iced::touch::{Event as Touch, Finger};

    let bounds = Rectangle::with_size(iced::Size::new(1000., 600.));
    let mut doc = Document::default();
    let id = doc.add_atom("O", World::new(400., 0.));
    let canvas = MoleculeCanvas {
        tool: Tool::Select,
        selection_inspector_inset: 320.,
        ..chain_canvas(&doc, ChainMode::Straight)
    };
    let mut state = State::default();
    let touch = |canvas: &MoleculeCanvas<'_>, state: &mut State, event: Touch| {
        canvas
            .update(
                state,
                &Event::Touch(event),
                bounds,
                mouse::Cursor::Unavailable,
            )
            .and_then(|action| action.into_inner().0)
    };
    let atom = Point::new(900., 300.);
    let _ = touch(
        &canvas,
        &mut state,
        Touch::FingerPressed {
            id: Finger(0),
            position: atom,
        },
    );
    let tap = touch(
        &canvas,
        &mut state,
        Touch::FingerLifted {
            id: Finger(0),
            position: atom,
        },
    );
    assert!(
        matches!(tap, Some(Edit::Touch(edits)) if edits.iter().any(|edit| {
            matches!(edit, Edit::SelectBeforeInspector { ids, .. } if ids.as_slice() == [id])
        }))
    );
    let reveal = state
        .selection_reveal
        .as_ref()
        .expect("Tap schedules Properties");
    let (deadline, point, scope) = (reveal.at, reveal.point, reveal.scope);
    let canvas = MoleculeCanvas {
        selected: &[id],
        ..canvas
    };
    for (finger, x) in [(Finger(1), 400.), (Finger(2), 500.)] {
        let _ = touch(
            &canvas,
            &mut state,
            Touch::FingerPressed {
                id: finger,
                position: Point::new(x, 300.),
            },
        );
    }
    assert!(
        state.selection_reveal.is_none(),
        "A new touch press cancels the reveal"
    );
    // Check that motion cancels a reveal independently of the preceding presses.
    state.selection_reveal = Some(SelectionReveal {
        at: deadline,
        ids: vec![id],
        point,
        scope,
    });
    let pinch = touch(
        &canvas,
        &mut state,
        Touch::FingerMoved {
            id: Finger(2),
            position: Point::new(530., 308.),
        },
    );
    assert!(matches!(
        pinch,
        Some(Edit::Navigate(Navigation::Pinch { .. }, _))
    ));

    let expired = canvas.update(
        &mut state,
        &Event::Window(iced::window::Event::RedrawRequested(deadline)),
        bounds,
        mouse::Cursor::Unavailable,
    );
    assert!(
        !matches!(
            expired.and_then(|action| action.into_inner().0),
            Some(Edit::RevealSelection(_))
        ),
        "Properties must stay closed during a pinch"
    );
}
