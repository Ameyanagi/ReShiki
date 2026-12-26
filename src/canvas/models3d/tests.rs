use super::*;
use crate::canvas::hit::{hit_selection, selected_model_at};
use crate::canvas::{Camera, Gesture, Handle, SelectionBox, Tool, tests::chain_canvas};
use iced::{Event, Vector, keyboard::Modifiers, mouse, widget::canvas::Program};
use reshiki::chains::ChainMode;
use reshiki::document::Document;
use reshiki::models3d::{Display, ForceField, Hydrogen, Model3d, Placed};

/// Ethanol shown as a 3D model in place, and a separate methane.
fn drawing() -> (Document, Vec<u64>) {
    let mut doc = Document::default();
    let c1 = doc.add_atom("C", World::new(300., 300.));
    let c2 = doc.add_atom("C", World::new(336., 279.));
    let o = doc.add_atom("O", World::new(372., 300.));
    doc.add_bond(c1, c2, 1, "plain");
    doc.add_bond(c2, o, 1, "plain");
    doc.add_atom("C", World::new(600., 300.));
    let placed = |id, xyz| Placed { id, xyz };
    let model = Model3d::new(
        &doc,
        vec![
            placed(c1, [-1.2, -0.2, 0.1]),
            placed(c2, [0.1, 0.5, -0.1]),
            placed(o, [1.2, -0.3, 0.2]),
        ],
        vec![Hydrogen {
            parent: c1,
            xyz: [-2.0, 0.4, 0.5],
        }],
        ForceField::Mmff94s,
    );
    doc.models.push(model);
    reshiki::models3d::require_version(&mut doc);
    assert!(models3d::set_display(&mut doc, 0, Display::ThreeD));
    (doc, vec![c1, c2, o])
}

const BOUNDS: Rectangle = Rectangle {
    x: 0.,
    y: 0.,
    width: 800.,
    height: 600.,
};

fn canvas<'a>(doc: &'a Document, selected: &'a [u64]) -> MoleculeCanvas<'a> {
    MoleculeCanvas {
        tool: Tool::Select,
        selected,
        camera: Camera {
            center: World::new(400., 300.),
            zoom: 1.,
        },
        ..chain_canvas(doc, ChainMode::Straight)
    }
}

#[test]
fn hovering_a_linked_view_reuses_the_outline_until_the_model_moves() {
    use crate::canvas::selection::LAYOUT_BUILDS;
    let (mut doc, ids) = drawing();
    assert!(models3d::set_display(&mut doc, 0, Display::Both));
    let state = State::default();
    let cursor = mouse::Cursor::Available(Point::new(10., 10.));
    let hover = |doc: &Document| {
        let mut view = canvas(doc, &ids);
        view.selected_model_view = Some(ids[0]);
        view.mouse_interaction(&state, BOUNDS, cursor)
    };
    let before = LAYOUT_BUILDS.get();
    for _ in 0..3 {
        assert_eq!(hover(&doc), mouse::Interaction::default());
    }
    assert_eq!(LAYOUT_BUILDS.get() - before, 1);
    assert_eq!(state.scene.borrow().comparisons, 3);
    doc.models[0].offset.x += 100.;
    hover(&doc);
    assert_eq!(LAYOUT_BUILDS.get() - before, 2);
}

#[test]
fn both_view_hover_and_press_share_picking_without_reusing_a_stale_target() {
    use crate::canvas::hit::selection_hit_cached;
    let (mut doc, ids) = drawing();
    models3d::set_display(&mut doc, 0, Display::Both);
    let mut state = State::default();
    let mut view = canvas(&doc, &ids);
    view.selected_model_view = Some(ids[0]);
    let center = frame_center(&view);
    let p = view.camera.world(center, BOUNDS);
    let cursor = mouse::Cursor::Available(center);
    assert_eq!(
        view.mouse_interaction(&state, BOUNDS, cursor),
        mouse::Interaction::Grab
    );
    let radius = view.camera.world_len(PICK_RADIUS_PX);
    {
        let _frame = crate::canvas::cache::Frame::begin(&state.scene, &doc);
        let mut cache = state.scene.borrow_mut();
        assert_eq!(selection_hit_cached(&doc, p, radius, &mut cache).ids, ids);
        let retained = cache.model_hit.as_ref().unwrap().2.ids.as_ptr();
        assert_eq!(selection_hit_cached(&doc, p, radius, &mut cache).ids, ids);
        assert_eq!(cache.model_hit.as_ref().unwrap().2.ids.as_ptr(), retained);
        selection_hit_cached(&doc, p, radius * 2., &mut cache);
        assert_eq!(cache.model_hit.as_ref().unwrap().1, radius * 2.);
    }
    let _ = view.update(&mut state, &PRESS, BOUNDS, cursor);
    assert!(matches!(state.gesture, Some(Gesture::Turn(_))));
    let mut cache = state.scene.borrow_mut();
    assert_eq!(cache.turn_model(&doc, &ids), Some(0));
    assert_eq!(cache.turn_model(&doc, &ids[..1]), None);
    assert_eq!(cache.turn_model(&doc, &ids), Some(0));
    doc.models[0].offset.x += 500.;
    let moved = selection_hit_cached(&doc, p, radius, &mut cache);
    assert_eq!(moved.model(), None);
    assert_eq!(moved.ids, hit_selection(&doc, p, radius));
}

#[test]
fn cached_model_hits_follow_paint_order_edits_and_hidden_frames() {
    use crate::canvas::{cache::SceneCache, hit::selection_hit_cached};
    use std::rc::Rc;
    let (mut doc, _) = drawing();
    let mut other = doc.models[0].clone();
    other.offset.x += 40.;
    doc.models.push(other);
    let mut cache = SceneCache::default();
    let frames = cache.model_frames(&doc);
    let center = models3d::frame_origin(&doc, &doc.models[1]).unwrap();
    assert_eq!(frames.at(center), Some(1));
    for p in [center, center.offset(-40., 0.), center.offset(500., 0.)] {
        let hit = selection_hit_cached(&doc, p, PICK_RADIUS_PX, &mut cache);
        assert_eq!(hit.ids, hit_selection(&doc, p, PICK_RADIUS_PX));
        assert_eq!(hit.model(), selected_model_at(&doc, p, PICK_RADIUS_PX));
    }
    assert!(Rc::ptr_eq(&frames, &cache.model_frames(&doc)));
    doc.models[1].offset.x += 500.;
    let moved = cache.model_frames(&doc);
    assert_ne!(moved.at(center), Some(1));
    assert_eq!(moved.at(center.offset(500., 0.)), Some(1));
    doc.models[1].display = Display::TwoD;
    assert_eq!(cache.model_frames(&doc).at(center.offset(500., 0.)), None);
}

#[test]
fn pending_model_redraws_at_whole_seconds_without_a_continuous_animation_loop() {
    let (doc, ids) = drawing();
    let mut canvas = canvas(&doc, &ids);
    let started = Instant::now();
    canvas.model_generation = Some(crate::canvas::ModelGeneration {
        atoms: &ids,
        started,
        label: "Generating 3D",
    });
    for millis in [0, 999, 1000, 4250] {
        let now = started + Duration::from_millis(millis);
        let action = canvas
            .update(
                &mut State::default(),
                &Event::Window(iced::window::Event::RedrawRequested(now)),
                BOUNDS,
                mouse::Cursor::Unavailable,
            )
            .unwrap();
        let (message, redraw, status) = action.into_inner();
        assert!(message.is_none());
        assert_eq!(status, iced::event::Status::Ignored);
        let expected = started + Duration::from_secs(millis / 1000 + 1);
        assert!(matches!(redraw, iced::window::RedrawRequest::At(at) if at == expected));
    }
    canvas.model_generation = None;
    assert!(
        canvas
            .update(
                &mut State::default(),
                &Event::Window(iced::window::Event::RedrawRequested(started)),
                BOUNDS,
                mouse::Cursor::Unavailable,
            )
            .is_none()
    );
}

fn send(canvas: &MoleculeCanvas<'_>, state: &mut State, event: Event) -> Option<Edit> {
    canvas
        .update(state, &event, BOUNDS, mouse::Cursor::Unavailable)
        .and_then(|action| action.into_inner().0)
}

fn moved(position: Point) -> Event {
    Event::Mouse(mouse::Event::CursorMoved { position })
}
const PRESS: Event = Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left));
const RELEASE: Event = Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left));

fn frame_center(canvas: &MoleculeCanvas<'_>) -> Point {
    let (lo, hi) = models3d::frame(canvas.doc, &canvas.doc.models[0]).unwrap();
    canvas
        .camera
        .screen(World::new((lo.x + hi.x) / 2., (lo.y + hi.y) / 2.), BOUNDS)
}

#[test]
fn turning_requires_a_shown_model_and_reads_display_changes_without_cached_hits() {
    let (mut doc, atoms) = drawing();
    let state = State::default();
    let point = models3d::frame_origin(&doc, &doc.models[0]).unwrap();
    for display in [Display::ThreeD, Display::TwoD, Display::Both, Display::TwoD] {
        doc.models[0].display = display;
        let mut canvas = canvas(&doc, &atoms);
        if display == Display::Both {
            assert!(canvas.turn_target(&state, point).is_none());
            canvas.selected_model_view = Some(atoms[0]);
        }
        assert_eq!(
            canvas.turn_target(&state, point).is_some(),
            display != Display::TwoD,
            "{display:?}"
        );
    }
    doc.models.clear();
    assert!(canvas(&doc, &atoms).turn_target(&state, point).is_none());
    assert_eq!(
        canvas(&doc, &atoms).mouse_interaction(
            &state,
            BOUNDS,
            mouse::Cursor::Available(canvas(&doc, &atoms).camera.screen(point, BOUNDS)),
        ),
        mouse::Interaction::default(),
        "a 2D molecule still uses ordinary selection interaction"
    );
}

#[test]
fn shift_clicking_a_drawing_atom_does_not_select_a_both_views_sources() {
    let (mut doc, atoms) = drawing();
    assert!(models3d::set_display(&mut doc, 0, Display::Both));
    let other = doc.add_atom("C", World::new(120., 300.));
    for tool in [Tool::Select, Tool::Lasso] {
        for modifiers in [Modifiers::SHIFT, Modifiers::SHIFT | Modifiers::ALT] {
            for clicked in [other, atoms[0]] {
                let mut canvas = canvas(&doc, &atoms);
                canvas.selected_model_view = Some(atoms[0]);
                canvas.tool = tool;
                let point = canvas
                    .camera
                    .screen(doc.atom(clicked).unwrap().position, BOUNDS);
                let mut state = State {
                    modifiers,
                    ..Default::default()
                };
                send(&canvas, &mut state, moved(point));
                send(&canvas, &mut state, PRESS);
                assert!(matches!(
                    &state.gesture,
                    Some(Gesture::Move { ids, .. }) if ids == &[clicked]
                ));
                let edit = send(&canvas, &mut state, RELEASE);
                assert!(matches!(edit, Some(Edit::Select(ids)) if ids == [clicked]));
            }
        }
    }
}

#[test]
fn shift_double_clicking_a_drawing_fragment_excludes_the_selected_both_views_sources() {
    let (mut doc, atoms) = drawing();
    assert!(models3d::set_display(&mut doc, 0, Display::Both));
    let a = doc.add_atom("C", World::new(120., 300.));
    let b = doc.add_atom("C", World::new(162., 300.));
    doc.add_bond(a, b, 1, "plain");
    for tool in [Tool::Select, Tool::Lasso] {
        let mut canvas = canvas(&doc, &atoms);
        canvas.selected_model_view = Some(atoms[0]);
        canvas.tool = tool;
        let point = canvas.camera.screen(doc.atom(a).unwrap().position, BOUNDS);
        let mut state = State {
            modifiers: Modifiers::SHIFT,
            ..Default::default()
        };
        let (_, first) = drag(&canvas, &mut state, point, &[]);
        let Some(Edit::Select(selected)) = first else {
            panic!("{first:?}");
        };
        assert_eq!(selected, [a]);
        canvas.selected = &selected;
        canvas.selected_model_view = None;
        let (_, second) = drag(&canvas, &mut state, point, &[]);
        assert!(matches!(second, Some(Edit::Select(ids)) if ids == [a, b]));
    }
}

#[test]
fn shift_double_click_uses_the_winning_hit_over_a_both_model_frame() {
    use reshiki::arrows::ArrowStyle;
    use reshiki::document::Arrow;

    let (mut doc, atoms) = drawing();
    assert!(models3d::set_display(&mut doc, 0, Display::Both));
    let other = doc.atoms[3].id;
    let center = models3d::frame_origin(&doc, &doc.models[0]).unwrap();
    let underneath = doc.add_atom("C", center);
    let shaft = center.offset(0., 24.);
    let arrow = doc.next_id();
    doc.arrows.push(Arrow::new(
        arrow,
        shaft.offset(-100., 0.),
        shaft.offset(100., 0.),
        Default::default(),
        ArrowStyle::DEFAULT,
    ));
    let reach = PICK_RADIUS_PX;
    assert_eq!(
        super::super::hit::hit_object(&doc, center, reach),
        Some(underneath)
    );
    assert_eq!(selected_model_at(&doc, center, reach), Some(atoms[0]));
    assert_eq!(hit_selection(&doc, shaft, reach), [arrow]);
    let (lo, hi) = models3d::frame(&doc, &doc.models[0]).unwrap();
    assert!((lo.y..hi.y).contains(&shaft.y));

    let selection = [other];
    let mut canvas = canvas(&doc, &selection);
    let mut state = State {
        modifiers: Modifiers::SHIFT,
        ..Default::default()
    };
    let frame = canvas.camera.screen(center, BOUNDS);
    let (_, first) = drag(&canvas, &mut state, frame, &[]);
    assert!(matches!(first, Some(Edit::SelectModelView(id)) if id == atoms[0]));
    assert!(state.shift_click.is_none());
    canvas.selected = &atoms;
    canvas.selected_model_view = Some(atoms[0]);
    let (_, second) = drag(&canvas, &mut state, frame, &[]);
    assert!(matches!(second, Some(Edit::SelectModelView(id)) if id == atoms[0]));
    assert!(state.shift_click.is_none());

    canvas.selected = &selection;
    canvas.selected_model_view = None;
    let point = canvas.camera.screen(shaft, BOUNDS);
    let (_, first) = drag(&canvas, &mut state, point, &[]);
    let Some(Edit::Select(selected)) = first else {
        panic!("{first:?}");
    };
    assert_eq!(selected, [other, arrow]);
    canvas.selected = &selected;
    let (_, second) = drag(&canvas, &mut state, point, &[]);
    assert!(matches!(second, Some(Edit::Select(ids)) if ids == [other, arrow]));
}

#[test]
fn shift_clicking_drawing_atoms_still_adds_and_removes_them_with_a_both_view_present() {
    let (mut doc, atoms) = drawing();
    assert!(models3d::set_display(&mut doc, 0, Display::Both));
    let other = doc.add_atom("C", World::new(120., 300.));
    for (selected, clicked, expected) in [
        (vec![other], atoms[0], vec![other, atoms[0]]),
        (vec![other, atoms[0]], atoms[0], vec![other]),
    ] {
        let canvas = canvas(&doc, &selected);
        let point = canvas
            .camera
            .screen(doc.atom(clicked).unwrap().position, BOUNDS);
        let mut state = State {
            modifiers: Modifiers::SHIFT,
            ..Default::default()
        };
        send(&canvas, &mut state, moved(point));
        send(&canvas, &mut state, PRESS);
        let edit = send(&canvas, &mut state, RELEASE);
        assert!(matches!(edit, Some(Edit::Select(ids)) if ids == expected));
    }
}

#[test]
fn a_both_model_has_its_own_pick_move_preview_and_context_outline() {
    let (mut doc, atoms) = drawing();
    assert!(models3d::set_display(&mut doc, 0, Display::Both));
    let frame = models3d::frame_corners(&doc, &doc.models[0]).unwrap();
    assert!(reshiki::selection_region::objects(&doc, &frame).is_empty());
    let mut canvas = canvas(&doc, &atoms);
    let mut state = State::default();
    let center = frame_center(&canvas);
    send(&canvas, &mut state, moved(center));
    send(&canvas, &mut state, PRESS);
    assert!(
        matches!(send(&canvas, &mut state, RELEASE), Some(Edit::SelectModelView(id)) if id == atoms[0])
    );

    send(&canvas, &mut state, PRESS);
    send(&canvas, &mut state, moved(center + Vector::new(-45., 36.)));
    let preview = canvas.model_preview_document(&state, BOUNDS);
    let Some(Edit::MoveModelView(id, delta)) = send(&canvas, &mut state, RELEASE) else {
        panic!("an unselected 3D frame must move independently");
    };
    let mut committed = doc.clone();
    models3d::translate(&mut committed, &[id], delta);
    assert_eq!(preview, committed);
    assert_eq!(committed.atoms, doc.atoms);
    assert_eq!(committed.models[0].atoms, doc.models[0].atoms);

    canvas.selected_model_view = Some(atoms[0]);
    let outline = outline_edges(&canvas)[0];
    send(&canvas, &mut state, moved(outline));
    let right_press = Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right));
    assert!(matches!(
        send(&canvas, &mut state, right_press),
        Some(Edit::ContextMenu { selected, hit, .. }) if selected == atoms && hit.is_empty()
    ));
}

#[test]
fn crystal_copies_select_the_model_without_becoming_editable_atoms() {
    use crate::canvas::hit::{bond_target, hit_object};
    use reshiki::models3d::Cell;
    use reshiki::scene::{self, Primitive};

    let (mut doc, atoms) = drawing();
    let mut crystal = doc.models[0].clone().with_cell(
        &doc,
        Some(Cell {
            vectors: [[8., 0., 0.], [0., 7., 0.], [0., 0., 6.]],
            crossing: vec![],
        }),
        vec![],
    );
    for atom in &mut crystal.atoms {
        atom.xyz = atom.xyz.map(|x| x + 2.);
    }
    crystal.rotation = [1., 0., 0., 0.];
    crystal.perspective = 0.;
    crystal.repeat = [2, 1, 1];
    doc.models[0] = crystal;
    let before = doc.clone();
    let run = scene::primitives(&doc);
    let originals: Vec<_> = run
        .iter()
        .filter_map(|p| match p {
            Primitive::Sphere { center, radius, .. } => Some((*center, *radius)),
            _ => None,
        })
        .collect();
    let copy = run
        .iter()
        .filter_map(|p| match p {
            Primitive::Opacity { alpha, primitive } if *alpha == 0.55 => match primitive.as_ref() {
                Primitive::Sphere { center, .. } => Some(*center),
                _ => None,
            },
            _ => None,
        })
        .find(|p| originals.iter().all(|(c, r)| c.distance(*p) > r + 3.))
        .expect("a visible copy away from every original atom");
    assert!(!originals.is_empty());
    assert_eq!(doc, before, "copies are only scene geometry");
    assert_eq!(doc.nearest(copy, 2.), None);
    assert_eq!(hit_object(&doc, copy, 2.), None);
    assert_eq!(
        bond_target(&doc, copy.offset(-30., 0.), copy, None, 2.).1,
        None,
        "a copy cannot become a bond endpoint"
    );
    assert_eq!(hit_selection(&doc, copy, 2.), atoms);
    assert_eq!(
        canvas(&doc, &atoms).turn_target(&State::default(), copy),
        Some((0, atoms.clone())),
        "the copied part of the selected model still turns the whole model"
    );
    let mut erased = doc.clone();
    reshiki::erasing::stroke(&mut erased, copy, copy, 0.1);
    assert_eq!(erased, doc, "a display-only copy is not erasable");
    let original = originals[0].0;
    reshiki::erasing::stroke(&mut erased, original, original, 0.1);
    assert!(atoms.iter().all(|id| erased.atom(*id).is_none()));
}

/// Press at `from`, move through `path`, release at the last point.
fn drag(
    canvas: &MoleculeCanvas<'_>,
    state: &mut State,
    from: Point,
    path: &[Point],
) -> (Option<[f32; 4]>, Option<Edit>) {
    send(canvas, state, moved(from));
    send(canvas, state, PRESS);
    let mut preview = None;
    for p in path {
        send(canvas, state, moved(*p));
        if let Some(Gesture::Turn(turn)) = &state.gesture {
            let mut doc = canvas.doc.clone();
            preview_turn(&mut doc, turn, *p, state.modifiers.shift());
            preview = Some(doc.models[0].rotation);
        }
    }
    (preview, send(canvas, state, RELEASE))
}

#[test]
fn dragging_a_selected_model_turns_it_and_the_preview_is_the_commit() {
    let (doc, atoms) = drawing();
    let canvas = canvas(&doc, &atoms);
    let start = doc.models[0].rotation;
    let c = frame_center(&canvas);
    for roll in [false, true] {
        let mut state = State {
            modifiers: if roll {
                Modifiers::SHIFT
            } else {
                Modifiers::default()
            },
            ..Default::default()
        };
        let path = [
            c + Vector::new(1., 0.),
            c + Vector::new(20., 6.),
            c + Vector::new(31., -4.),
        ];
        let (preview, edit) = drag(&canvas, &mut state, c, &path);
        let Some(Edit::ModelView {
            atoms: turned,
            rotation,
        }) = edit
        else {
            panic!("{edit:?}");
        };
        assert_eq!(turned, atoms);
        assert_eq!(preview, Some(rotation), "the preview is the commit");
        // Within the slop nothing turns; then each step turns from the last.
        let expected = models3d::turn(models3d::turn(start, 20., 6., roll), 11., -10., roll);
        assert_eq!(rotation, expected);
    }
}

#[test]
fn an_unselected_model_or_its_edge_moves_and_alt_or_copy_drags_move() {
    let (mut doc, atoms) = drawing();
    let text = doc.next_id();
    doc.annotations.push(reshiki::document::Annotation {
        background: None,
        angle: 0.,
        id: text,
        position: World::new(100., 100.),
        text: "Note".into(),
        format: Default::default(),
    });
    let with_text = [atoms.clone(), vec![text]].concat();
    let (lo, _) = models3d::frame(&doc, &doc.models[0]).unwrap();
    let edge = canvas(&doc, &atoms)
        .camera
        .screen(lo.offset(-8., 30.), BOUNDS);
    for (selected, from, modifiers) in [
        (&[][..], None, Modifiers::default()),
        // The model with another object moves the whole selection.
        (&with_text[..], None, Modifiers::default()),
        (&atoms[..], Some(edge), Modifiers::default()),
        (&atoms[..], None, Modifiers::ALT),
        (&atoms[..], None, Modifiers::COMMAND),
    ] {
        let canvas = canvas(&doc, selected);
        let from = from.unwrap_or_else(|| frame_center(&canvas));
        let mut state = State {
            modifiers,
            ..Default::default()
        };
        send(&canvas, &mut state, moved(from));
        send(&canvas, &mut state, PRESS);
        assert!(
            matches!(state.gesture, Some(Gesture::Move { .. })),
            "{selected:?} {modifiers:?}"
        );
    }
}

fn outline_edges(canvas: &MoleculeCanvas<'_>) -> [Point; 4] {
    // Probe the frame that is actually drawn. A model's own caption can be
    // selected for movement while remaining outside its resize frame.
    let [top, right, bottom, left] = canvas
        .selection_box(&State::default(), BOUNDS)
        .unwrap()
        .drawn_edge_centers();
    [left, right, top, bottom]
}

#[test]
fn the_drawn_model_outline_moves_on_both_sides_at_every_zoom() {
    use reshiki::models3d::{Background, Style};
    for zoom in [0.5, 1., 2.] {
        for display in [Display::ThreeD, Display::Both] {
            for (style, background) in [
                (Style::BallStick, Background::None),
                (Style::SpaceFilling, Background::Card),
            ] {
                let (mut doc, atoms) = drawing();
                doc.models[0].style = style;
                doc.models[0].background = background;
                models3d::set_display(&mut doc, 0, display);
                let mut canvas = canvas(&doc, &atoms);
                canvas.selected_model_view = (display == Display::Both).then_some(atoms[0]);
                canvas.camera.zoom = zoom;
                let inward = [
                    Vector::new(1., 0.),
                    Vector::new(-1., 0.),
                    Vector::new(0., 1.),
                    Vector::new(0., -1.),
                ];
                for (edge, direction) in outline_edges(&canvas).into_iter().zip(inward) {
                    for offset in [-4., 4.] {
                        let from = edge + direction * offset;
                        let mut state = State::default();
                        assert_eq!(
                            canvas.mouse_interaction(
                                &state,
                                BOUNDS,
                                mouse::Cursor::Available(from)
                            ),
                            mouse::Interaction::Move,
                            "zoom {zoom}, {display:?}, {style:?}, point {from:?}"
                        );
                        send(&canvas, &mut state, moved(from));
                        send(&canvas, &mut state, PRESS);
                        match display {
                            Display::Both => assert!(
                                matches!(state.gesture, Some(Gesture::MoveModelView { id, .. }) if id == atoms[0])
                            ),
                            _ => assert!(
                                matches!(&state.gesture, Some(Gesture::Move { ids, .. }) if *ids == atoms)
                            ),
                        }
                        let end = from + Vector::new(60., 25.);
                        send(&canvas, &mut state, moved(end));
                        assert_eq!(
                            canvas.mouse_interaction(&state, BOUNDS, mouse::Cursor::Available(end)),
                            mouse::Interaction::Move
                        );
                        let edit = send(&canvas, &mut state, RELEASE);
                        match display {
                            Display::Both => {
                                let Some(Edit::MoveModelView(id, delta)) = edit else {
                                    panic!("{edit:?}")
                                };
                                assert_eq!(id, atoms[0]);
                                assert!(delta.distance(World::new(60. / zoom, 25. / zoom)) < 0.001);
                            }
                            _ => assert!(matches!(edit, Some(Edit::Move(ids, ..)) if ids == atoms)),
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn inside_the_model_outline_turns_and_corner_handles_still_resize() {
    let (doc, atoms) = drawing();
    let canvas = canvas(&doc, &atoms);
    for (edge, inward) in outline_edges(&canvas).into_iter().zip([
        Vector::new(1., 0.),
        Vector::new(-1., 0.),
        Vector::new(0., 1.),
        Vector::new(0., -1.),
    ]) {
        for offset in [9., 25.] {
            let p = edge + inward * offset;
            let mut state = State::default();
            assert_eq!(
                canvas.mouse_interaction(&state, BOUNDS, mouse::Cursor::Available(p)),
                mouse::Interaction::Grab
            );
            send(&canvas, &mut state, moved(p));
            send(&canvas, &mut state, PRESS);
            assert!(
                matches!(state.gesture, Some(Gesture::Turn(_))),
                "{:?}",
                state.gesture
            );
        }
    }
    let (_, hi) = reshiki::scene::selection_bounds(&doc, &atoms).unwrap();
    let corner = canvas.camera.screen(hi, BOUNDS) + Vector::new(12., 12.);
    let mut state = State::default();
    assert_eq!(
        canvas.mouse_interaction(&state, BOUNDS, mouse::Cursor::Available(corner)),
        Handle::Resize(2).cursor()
    );
    send(&canvas, &mut state, moved(corner));
    send(&canvas, &mut state, PRESS);
    assert!(matches!(state.gesture, Some(Gesture::Transform(_))));
}

#[test]
fn model_outline_keeps_linked_captions_and_modifier_drag_semantics() {
    let (mut doc, atoms) = drawing();
    let name = reshiki::molecule_names::show(
        &mut doc,
        &atoms,
        "ethanol".into(),
        "CCO".into(),
        Default::default(),
        true,
    )
    .unwrap();
    let selected = [atoms, vec![name]].concat();
    let canvas = canvas(&doc, &selected);
    let from = outline_edges(&canvas)[3] + Vector::new(0., -4.);
    for (modifiers, copy) in [
        (Modifiers::default(), false),
        (Modifiers::ALT, false),
        (Modifiers::COMMAND, true),
    ] {
        let mut state = State {
            modifiers,
            ..Default::default()
        };
        assert_eq!(
            canvas.mouse_interaction(&state, BOUNDS, mouse::Cursor::Available(from)),
            if copy {
                mouse::Interaction::Copy
            } else {
                mouse::Interaction::Move
            }
        );
        let (_, edit) = drag(&canvas, &mut state, from, &[from + Vector::new(60., 25.)]);
        let (ids, copied) = match edit {
            Some(Edit::Move(ids, ..)) => (ids, false),
            Some(Edit::Duplicate(ids, ..)) => (ids, true),
            other => panic!("{other:?}"),
        };
        assert_eq!(copied, copy);
        assert_eq!(ids, selected);
    }
}

#[test]
fn an_unselected_model_does_not_gain_a_larger_hit_area() {
    let (doc, atoms) = drawing();
    let selected = canvas(&doc, &atoms);
    let from = outline_edges(&selected)[0] - Vector::new(4., 0.);
    let canvas = canvas(&doc, &[]);
    let mut state = State::default();
    assert_eq!(
        canvas.mouse_interaction(&state, BOUNDS, mouse::Cursor::Available(from)),
        mouse::Interaction::default()
    );
    send(&canvas, &mut state, moved(from));
    send(&canvas, &mut state, PRESS);
    assert!(matches!(state.gesture, Some(Gesture::Select { .. })));
}

#[test]
fn foreground_text_arrows_and_graphics_keep_their_hits_over_the_model_outline() {
    use reshiki::document::{Annotation, Arrow};
    use reshiki::graphics::{Graphic, GraphicKind};
    for kind in 0..4 {
        let (mut doc, atoms) = drawing();
        let selected = canvas(&doc, &atoms);
        let from = outline_edges(&selected)[0] + Vector::new(4., 0.);
        let p = selected.camera.world(from, BOUNDS);
        let id = doc.next_id();
        match kind {
            0 => doc.annotations.push(Annotation {
                background: None,
                angle: 0.,
                id,
                position: p.offset(-10., -7.),
                text: "Foreground".into(),
                format: Default::default(),
            }),
            1 => doc.arrows.push(Arrow {
                arc: None,
                id,
                start: p.offset(-20., 0.),
                end: p.offset(20., 0.),
                start_anchor: None,
                end_anchor: None,
                kind: "forward".into(),
                control: None,
                cubic: None,
                nodes: Vec::new(),
                style: None,
                purpose: Default::default(),
            }),
            _ => {
                let mut graphic = Graphic::dragged(
                    id,
                    GraphicKind::Rectangle,
                    p.offset(-20., 0.),
                    p.offset(20., 20.),
                    Default::default(),
                    Default::default(),
                    false,
                );
                graphic.layer = if kind == 2 { 0 } else { -1 };
                doc.graphics.push(graphic);
            }
        }
        let canvas = canvas(&doc, &atoms);
        let mut state = State::default();
        let cursor = canvas.mouse_interaction(&state, BOUNDS, mouse::Cursor::Available(from));
        if kind == 3 {
            assert_eq!(cursor, mouse::Interaction::Move);
        } else {
            assert_ne!(cursor, mouse::Interaction::Move, "foreground kind {kind}");
        }
        send(&canvas, &mut state, moved(from));
        send(&canvas, &mut state, PRESS);
        let expected = if kind == 3 { atoms } else { vec![id] };
        assert!(
            matches!(state.gesture, Some(Gesture::Move { ref ids, .. }) if *ids == expected),
            "kind {kind}: {:?}",
            state.gesture
        );
    }
}

#[test]
fn a_short_press_in_the_padded_model_interior_still_selects_the_model() {
    let (doc, atoms) = drawing();
    let canvas = canvas(&doc, &atoms);
    let p = outline_edges(&canvas)[0] + Vector::new(9., 0.);
    let (_, edit) = drag(&canvas, &mut State::default(), p, &[]);
    assert!(matches!(edit, Some(Edit::Select(ids) | Edit::SelectAt(ids, _)) if ids == atoms));
}

#[test]
fn a_double_click_restores_the_opening_view() {
    for (display, modifiers) in [
        (Display::ThreeD, Modifiers::empty()),
        (Display::Both, Modifiers::empty()),
        (Display::Both, Modifiers::SHIFT),
    ] {
        let (mut doc, atoms) = drawing();
        models3d::set_display(&mut doc, 0, display);
        let opening = doc.models[0].rotation;
        doc.models[0].rotation = models3d::turn(opening, 50., 20., false);
        let mut canvas = canvas(&doc, &atoms);
        canvas.selected_model_view = (display == Display::Both).then_some(atoms[0]);
        let c = frame_center(&canvas);
        let mut state = State {
            modifiers,
            ..Default::default()
        };
        let (_, first) = drag(&canvas, &mut state, c, &[]);
        match display {
            Display::Both => {
                assert!(matches!(first, Some(Edit::SelectModelView(id)) if id == atoms[0]))
            }
            _ => assert!(
                matches!(first, Some(Edit::Select(_) | Edit::SelectAt(..))),
                "{first:?}"
            ),
        }
        let (_, second) = drag(&canvas, &mut state, c, &[]);
        let Some(Edit::ModelView { rotation, .. }) = second else {
            panic!("{second:?}");
        };
        assert_eq!(rotation, opening);
        assert!(state.shift_click.is_none());
    }
}

#[test]
fn double_click_on_an_unselected_in_place_model_restores_its_view_with_or_without_shift() {
    let (mut doc, atoms) = drawing();
    let opening = doc.models[0].rotation;
    doc.models[0].rotation = models3d::turn(opening, 50., 20., false);
    for modifiers in [Modifiers::empty(), Modifiers::SHIFT] {
        let mut canvas = canvas(&doc, &[]);
        let at = frame_center(&canvas);
        let mut state = State {
            modifiers,
            ..Default::default()
        };
        let (_, first) = drag(&canvas, &mut state, at, &[]);
        let Some(Edit::Select(selected)) = first else {
            panic!("{first:?}");
        };
        assert_eq!(selected, atoms);
        assert!(state.shift_click.is_none());
        canvas.selected = &selected;
        let (_, second) = drag(&canvas, &mut state, at, &[]);
        assert!(
            matches!(second, Some(Edit::ModelView { rotation, atoms: ids })
            if rotation == opening && ids == atoms)
        );
    }
}

/// The turned model draws quickly while dragged, and not before it turns.
#[test]
fn a_model_is_turning_only_while_the_drag_turns_it() {
    let (doc, atoms) = drawing();
    let canvas = canvas(&doc, &atoms);
    let c = frame_center(&canvas);
    let mut state = State::default();
    let turning = |state: &State| {
        canvas
            .model_preview_document(state, BOUNDS)
            .models
            .iter()
            .any(|m| m.turning)
    };
    send(&canvas, &mut state, moved(c));
    send(&canvas, &mut state, PRESS);
    assert!(!turning(&state));
    send(&canvas, &mut state, moved(c + Vector::new(20., 6.)));
    assert!(turning(&state));
    send(&canvas, &mut state, RELEASE);
    assert!(!turning(&state));
}

#[test]
fn a_short_drag_inside_a_selected_model_is_a_click() {
    let (doc, atoms) = drawing();
    let canvas = canvas(&doc, &atoms);
    let c = frame_center(&canvas);
    let mut state = State::default();
    // Under the 3 px turn threshold: the preview stays put, so must the commit.
    let (preview, edit) = drag(&canvas, &mut state, c, &[c + Vector::new(2., 0.)]);
    assert_eq!(preview, Some(doc.models[0].rotation));
    assert!(
        matches!(edit, Some(Edit::Select(_) | Edit::SelectAt(..))),
        "{edit:?}"
    );
}

#[test]
fn corner_handles_resize_the_frame_and_edges_are_hidden() {
    let (doc, atoms) = drawing();
    let canvas = canvas(&doc, &atoms);
    let selection = SelectionBox::new(&doc, &atoms, canvas.camera, BOUNDS).unwrap();
    let (lo, hi) = reshiki::scene::selection_bounds(&doc, &atoms).unwrap();
    let corner = canvas.camera.screen(hi, BOUNDS) + Vector::new(12., 12.);
    assert_eq!(selection.hit(corner), Some(Handle::Resize(2)));
    let bottom = canvas
        .camera
        .screen(World::new((lo.x + hi.x) / 2., hi.y), BOUNDS)
        + Vector::new(0., 12.);
    assert_eq!(selection.hit(bottom), None, "no edge handles");

    let mut state = State::default();
    send(&canvas, &mut state, moved(corner));
    send(&canvas, &mut state, PRESS);
    let end = corner + Vector::new(40., 40.);
    send(&canvas, &mut state, moved(end));
    let Some(Gesture::Transform(drag)) = &state.gesture else {
        panic!("{:?}", state.gesture);
    };
    let mut preview = doc.clone();
    drag.apply(&mut preview, canvas.camera.world(end, BOUNDS), false);
    let Some(Edit::ResizeModels { ids, pivot, scale }) = send(&canvas, &mut state, RELEASE) else {
        panic!("a corner drag resizes the model");
    };
    let mut committed = doc.clone();
    models3d::resize(&mut committed, &ids, pivot, scale);
    assert_eq!(preview, committed);
    assert!(scale > 1. && committed.models[0].size > doc.models[0].size);
    assert_eq!(committed.atoms, doc.atoms);

    // A shown model mixed with another object still has no resize handles.
    let mixed = [atoms.clone(), vec![doc.atoms[3].id]].concat();
    let selection = SelectionBox::new(&doc, &mixed, canvas.camera, BOUNDS).unwrap();
    let (_, hi) = reshiki::scene::selection_bounds(&doc, &mixed).unwrap();
    let corner = canvas.camera.screen(hi, BOUNDS) + Vector::new(12., 12.);
    assert_eq!(selection.hit(corner), None);

    // A model of one drawn atom (methane) resizes too.
    let mut doc = Document::default();
    let c = doc.add_atom("C", World::new(300., 300.));
    let h = |xyz| Hydrogen { parent: c, xyz };
    let hydrogens = vec![
        h([0.6, 0.6, 0.6]),
        h([-0.6, -0.6, 0.6]),
        h([-0.6, 0.6, -0.6]),
        h([0.6, -0.6, -0.6]),
    ];
    let placed = vec![Placed {
        id: c,
        xyz: [0.; 3],
    }];
    doc.models
        .push(Model3d::new(&doc, placed, hydrogens, ForceField::Mmff94s));
    reshiki::models3d::require_version(&mut doc);
    assert!(models3d::set_display(&mut doc, 0, Display::ThreeD));
    let selection = SelectionBox::new(&doc, &[c], canvas.camera, BOUNDS).unwrap();
    let (_, hi) = reshiki::scene::selection_bounds(&doc, &[c]).unwrap();
    let corner = canvas.camera.screen(hi, BOUNDS) + Vector::new(12., 12.);
    assert_eq!(selection.hit(corner), Some(Handle::Resize(2)));
}

#[test]
fn clicking_a_captioned_model_selects_its_name_and_keeps_all_four_frame_handles() {
    let (mut doc, atoms) = drawing();
    let caption = reshiki::molecule_names::show(
        &mut doc,
        &atoms,
        "ethanol".into(),
        "CCO".into(),
        Default::default(),
        true,
    )
    .unwrap();
    let unselected = canvas(&doc, &[]);
    let at = frame_center(&unselected);
    let mut state = State::default();
    send(&unselected, &mut state, moved(at));
    send(&unselected, &mut state, PRESS);
    let clicked = send(&unselected, &mut state, RELEASE).unwrap();
    let selected = match clicked {
        Edit::Select(ids) | Edit::SelectAt(ids, _) => ids,
        other => panic!("A plain click must select the model: {other:?}"),
    };
    assert_eq!(
        selected,
        reshiki::molecule_names::include_annotations(&doc, &atoms)
    );
    assert!(selected.contains(&caption));
    for display in [Display::ThreeD, Display::Both] {
        models3d::set_display(&mut doc, 0, display);
        let ids = if display == Display::Both {
            &atoms
        } else {
            &selected
        };
        for zoom in [0.5, 1., 2.] {
            let mut canvas = canvas(&doc, ids);
            canvas.selected_model_view = (display == Display::Both).then_some(atoms[0]);
            canvas.camera.zoom = zoom;
            let selection = canvas.selection_box(&State::default(), BOUNDS).unwrap();
            let (lo, hi) = models3d::frame_with_panels(&doc, &doc.models[0]).unwrap();
            for (i, (point, offset)) in [
                (lo, Vector::new(-12., -12.)),
                (World::new(hi.x, lo.y), Vector::new(12., -12.)),
                (hi, Vector::new(12., 12.)),
                (World::new(lo.x, hi.y), Vector::new(-12., 12.)),
            ]
            .into_iter()
            .enumerate()
            {
                let grip = canvas.camera.screen(point, BOUNDS) + offset;
                assert_eq!(selection.hit(grip), Some(Handle::Resize(i)));
            }
            let corner = canvas.camera.screen(hi, BOUNDS) + Vector::new(12., 12.);
            let mut state = State::default();
            send(&canvas, &mut state, moved(corner));
            send(&canvas, &mut state, PRESS);
            let end = corner + Vector::new(40., 40.);
            send(&canvas, &mut state, moved(end));
            let Some(Edit::ResizeModels {
                ids: resized,
                scale,
                ..
            }) = send(&canvas, &mut state, RELEASE)
            else {
                panic!("The captioned model's corner must resize its frame");
            };
            assert_eq!(&resized, ids);
            assert!(scale > 1.);
            let mixed = [selected.clone(), vec![doc.atoms[3].id]].concat();
            let mixed_box = SelectionBox::new(&doc, &mixed, canvas.camera, BOUNDS).unwrap();
            assert!(!matches!(mixed_box.hit(corner), Some(Handle::Resize(_))));
        }
    }
}

#[test]
fn a_press_above_a_selected_molecule_selects_on_the_paper() {
    // No Show as bar floats there (#422): the press starts a marquee.
    let (doc, atoms) = drawing();
    let canvas = canvas(&doc, &atoms);
    let (lo, hi) = reshiki::scene::selection_bounds(&doc, &atoms).unwrap();
    let above = World::new((lo.x + hi.x) / 2., lo.y - 70. / canvas.camera.zoom);
    let mut state = State::default();
    send(
        &canvas,
        &mut state,
        moved(canvas.camera.screen(above, BOUNDS)),
    );
    send(&canvas, &mut state, PRESS);
    assert!(
        matches!(state.gesture, Some(Gesture::Select { .. })),
        "{:?}",
        state.gesture
    );
}

#[test]
fn the_morph_redraws_until_it_ends() {
    let (doc, atoms) = drawing();
    let mut canvas = canvas(&doc, &atoms);
    let now = Instant::now();
    let redraw = |canvas: &MoleculeCanvas<'_>, at| {
        canvas
            .update(
                &mut State::default(),
                &Event::Window(iced::window::Event::RedrawRequested(at)),
                BOUNDS,
                mouse::Cursor::Unavailable,
            )
            .is_some()
    };
    assert!(!redraw(&canvas, now));
    canvas.morph = Some((atoms[0], now));
    assert!(redraw(&canvas, now + MORPH / 2));
    assert_eq!(
        canvas.morph(now + MORPH / 2).map(|(id, _)| id),
        Some(atoms[0])
    );
    assert!(!redraw(&canvas, now + MORPH));
}
