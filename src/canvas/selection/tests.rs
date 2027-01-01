use super::*;

fn phenylalanine() -> Document {
    Document::from_json(include_bytes!(
        "../../../tests/fixtures/phenylalanine-rotation.rsk"
    ))
    .unwrap()
}

#[test]
fn rotated_empty_rectangle_handles_enclose_the_chosen_cycle_outline() {
    use reshiki::{
        cycles::{Cycle, Shape},
        graphics::{Graphic, GraphicKind},
    };
    let mut g = Graphic::dragged(
        1,
        GraphicKind::Ellipse,
        World::new(10., 20.),
        World::new(130., 100.),
        Default::default(),
        Default::default(),
        false,
    );
    g.axis_x = World::new(120., 80.);
    g.axis_y = World::new(-60., 90.);
    g.cycle = Some(Box::new(Cycle {
        shape: Shape::Rectangle,
        ..Default::default()
    }));
    let pad = g.style.width() * 0.5;
    let mut doc = Document::default();
    doc.graphics.push(g);
    let camera = Camera {
        zoom: 2.,
        ..Camera::default()
    };
    let bounds = Rectangle::with_size(Size::new(1000., 800.));
    let selection = SelectionBox::new(&doc, &[1], camera, bounds).unwrap();
    let lo = World::new(-50. - pad, 20. - pad);
    let hi = World::new(130. + pad, 190. + pad);
    assert_eq!(
        selection.corners,
        [lo, World::new(hi.x, lo.y), hi, World::new(lo.x, hi.y)]
    );
    assert!(selection.resizable);
    let top_left = camera.screen(lo, bounds);
    let bottom_right = camera.screen(hi, bounds);
    let grips = selection.grips();
    assert_eq!(
        grips[0],
        Point::new(top_left.x - FRAME_PADDING_PX, top_left.y - FRAME_PADDING_PX)
    );
    assert_eq!(
        grips[2],
        Point::new(
            bottom_right.x + FRAME_PADDING_PX,
            bottom_right.y + FRAME_PADDING_PX
        )
    );
}

#[test]
fn rotating_display_frames_and_readouts_keep_upright_label_ink_clear() {
    let source = phenylalanine();
    let ids = source.all_ids();
    let camera = Camera {
        zoom: 2.,
        ..Camera::default()
    };
    let bounds = Rectangle::with_size(Size::new(1600., 1000.));
    let selection = SelectionBox::new(&source, &ids, camera, bounds).unwrap();
    for degrees in [30_f32, 45., 60.] {
        let mut preview = source.clone();
        rotate(&mut preview, &ids, selection.pivot, 1., degrees);
        let display = selection.rotating_preview(&preview, &ids, degrees);
        assert_eq!(
            display.pivot, selection.pivot,
            "Only the display extents change"
        );
        let ink = scene::label_ink_boxes(&scene::primitives(&preview));
        assert!(!ink.is_empty());
        let (s, c) = (-degrees).to_radians().sin_cos();
        for &(lo, hi) in &ink {
            for p in [lo, World::new(hi.x, lo.y), hi, World::new(lo.x, hi.y)] {
                let x = display.pivot.x + (p.x - display.pivot.x) * c - (p.y - display.pivot.y) * s;
                let y = display.pivot.y + (p.x - display.pivot.x) * s + (p.y - display.pivot.y) * c;
                assert!(
                    x >= display.corners[0].x - 0.001 && x <= display.corners[2].x + 0.001,
                    "{degrees}° label ink escapes horizontally"
                );
                assert!(
                    y >= display.corners[0].y - 0.001 && y <= display.corners[2].y + 0.001,
                    "{degrees}° label ink escapes vertically"
                );
            }
        }
        let screen_ink: Vec<_> = ink
            .into_iter()
            .map(|(lo, hi)| {
                let lo = camera.screen(lo, bounds);
                let hi = camera.screen(hi, bounds);
                Rectangle::new(lo, Size::new(hi.x - lo.x, hi.y - lo.y))
            })
            .collect();
        let label = screen_ink[0];
        let mut pointers = vec![Point::new(label.x - 12., label.y - 15.)];
        let grip = selection.rotation_grip();
        let pivot = camera.screen(selection.pivot, bounds);
        let (s, c) = degrees.to_radians().sin_cos();
        let dx = grip.x - pivot.x;
        let dy = grip.y - pivot.y;
        let radius = (dx * dx + dy * dy).sqrt();
        for distance in [radius, 230.] {
            pointers.push(Point::new(
                pivot.x + (dx * c - dy * s) * distance / radius,
                pivot.y + (dx * s + dy * c) * distance / radius,
            ));
        }
        for pointer in pointers {
            let rect = rotation_readout_bounds(pointer, bounds.size(), &screen_ink);
            assert!(
                screen_ink.iter().all(|ink| !rect.intersects(ink)),
                "{degrees}° readout covers label ink"
            );
        }
        let released = SelectionBox::new(&preview, &ids, camera, bounds).unwrap();
        let (lo, hi) = scene::selection_bounds(&preview, &ids).unwrap();
        assert_eq!(
            released.corners,
            [lo, World::new(hi.x, lo.y), hi, World::new(lo.x, hi.y)]
        );
    }
    assert_eq!(
        source,
        phenylalanine(),
        "Overlay queries leave the source untouched"
    );
}

#[test]
fn centroid_only_selection_keeps_handles_without_an_independent_rotation_site() -> Result<(), String>
{
    let mut doc = Document::default();
    let a = doc.add_atom("C", World::new(-60., -40.));
    let b = doc.add_atom("C", World::new(-20., 0.));
    let c = doc.add_atom("C", World::new(40., 40.));
    let d = doc.add_atom("C", World::new(80., 80.));
    let first = reshiki::projection::add_centroid(&mut doc, &[a, b])?;
    let second = reshiki::projection::add_centroid(&mut doc, &[c, d])?;
    let ids = [first, second];
    let before = doc.clone();

    assert_eq!(editing::rotation_center(&doc, &ids), None);
    for zoom in [0.5, 1., 3.] {
        let camera = Camera {
            center: World::new(30., -15.),
            zoom,
        };
        let bounds = Rectangle::new(Point::new(80., 100.), Size::new(400., 300.));
        let selection = SelectionBox::new(&doc, &ids, camera, bounds)
            .ok_or("Two centroid markers must keep their selection box")?;
        // Marker positions are (-40, -20) and (60, 60).
        assert_eq!(selection.pivot, World::new(10., 20.));
        for (i, grip) in selection.grips().into_iter().enumerate() {
            assert_eq!(selection.hit(grip), Some(Handle::Resize(i)));
        }
        for (i, grip) in selection.edge_grips().into_iter().enumerate() {
            assert_eq!(selection.hit(grip), Some(Handle::Edge(i)));
        }
        assert_eq!(
            selection.hit(selection.rotation_grip()),
            Some(Handle::Rotate)
        );
        assert!(SelectionBox::new(&doc, &[first], camera, bounds).is_none());
    }
    assert_eq!(doc, before, "Building and hitting the box must not edit");

    editing::transform(&mut doc, &ids, editing::Transform::Rotate(15.));
    assert_eq!(
        doc, before,
        "Derived markers add no independent rotation site"
    );
    assert_eq!(editing::rotation_center(&doc, &ids), None);
    let camera = Camera::default();
    let bounds = Rectangle::new(Point::ORIGIN, Size::new(400., 300.));
    let selection = SelectionBox::new(&doc, &ids, camera, bounds).unwrap();
    for handle in [Handle::Rotate, Handle::Resize(0), Handle::Edge(0)] {
        let start = match handle {
            Handle::Rotate => camera.world(selection.rotation_grip(), bounds),
            Handle::Resize(i) => selection.corners[i],
            Handle::Edge(i) => selection.edge_points()[i],
        };
        let drag = TransformDrag::new(selection, handle, start, &ids);
        let end = start.offset(30., -20.);
        let mut preview = doc.clone();
        drag.apply(&mut preview, end, false);
        assert_eq!(
            preview, before,
            "Derived-only handles must not preview a temporary edit"
        );
    }
    Ok(())
}

#[test]
fn resizing_a_tilted_cp_substituent_from_its_grip_only_moves_the_tip() {
    let doc =
        Document::from_json(include_bytes!("../../../tests/fixtures/cp-bond-resize.rsk")).unwrap();
    let camera = Camera {
        zoom: 1.92,
        ..Camera::default()
    };
    let bounds = Rectangle::with_size(Size::new(860., 680.));
    let ids = [8, 9];
    let selection = SelectionBox::new(&doc, &ids, camera, bounds).unwrap();
    let grip = selection.grips()[1];
    let handle = selection.hit(grip).unwrap();
    let start = camera.world(grip, bounds);
    let anchor = doc.atom(8).unwrap().position;
    let tip = doc.atom(9).unwrap().position;
    for factor in [0.16, 1.5] {
        let drag = TransformDrag::new(selection, handle, start, &ids);
        let target = anchor.lerp(tip, factor);
        let end = start.offset(target.x - tip.x, target.y - tip.y);
        let mut preview = doc.clone();
        drag.apply(&mut preview, end, false);
        assert!(preview.atom(9).unwrap().position.distance(target) < 0.001);
        for atom in doc.atoms.iter().filter(|a| a.id != 9) {
            assert_eq!(preview.atom(atom.id), Some(atom));
        }
        let super::super::Edit::Transform {
            ids,
            pivot,
            scale,
            rotation,
        } = drag.into_edit(end, false)
        else {
            panic!("Expected a proportional resize");
        };
        let mut committed = doc.clone();
        rotate(&mut committed, &ids, pivot, scale, rotation);
        assert_eq!(preview, committed);
    }
}

#[test]
fn side_handles_stretch_one_axis_and_match_committed_geometry() -> Result<(), String> {
    let mut doc = Document::default();
    let a = doc.add_atom("C", World::new(-20., -10.));
    let b = doc.add_atom("C", World::new(20., 10.));
    doc.add_bond(a, b, 1, "plain");
    for zoom in [0.5, 1., 3.] {
        let camera = Camera {
            center: World::new(30., -15.),
            zoom,
        };
        let bounds = Rectangle::new(Point::new(80., 100.), Size::new(400., 300.));
        let selection = SelectionBox::new(&doc, &[a, b], camera, bounds).ok_or("Selection box")?;
        for (i, grip) in selection.edge_grips().into_iter().enumerate() {
            assert!(matches!(selection.hit(grip), Some(Handle::Edge(edge)) if edge == i));
            let start = camera.world(Point::new(grip.x + 2., grip.y - 2.), bounds);
            let drag = TransformDrag::new(selection, Handle::Edge(i), start, &[a, b]);
            assert_eq!(drag.values(start, false), (1., 0.));
            let end = start.offset(drag.corner.x - drag.pivot.x, drag.corner.y - drag.pivot.y);
            assert!((drag.values(end, false).0 - 2.).abs() < 0.001);
            let mut preview = doc.clone();
            drag.apply(&mut preview, end, false);
            let edit = drag.into_edit(end, false);
            let super::super::Edit::ScaleAxes { ids, pivot, x, y } = edit else {
                return Err("Side handle did not emit an axis resize".into());
            };
            let mut committed = doc.clone();
            editing::scale_axes_about(&mut committed, &ids, pivot, x, y);
            assert_eq!(preview, committed);
            for atom in &preview.atoms {
                let old = doc.atom(atom.id).ok_or("Original atom")?;
                if i.is_multiple_of(2) {
                    assert_eq!(atom.position.x, old.position.x);
                } else {
                    assert_eq!(atom.position.y, old.position.y);
                }
            }
            assert_eq!(preview.bonds, doc.bonds);
            assert_eq!(if i.is_multiple_of(2) { x } else { y }, 1.);
        }
    }
    Ok(())
}

#[test]
fn handles_keep_grab_offsets_and_snap_rotation_without_reflecting() {
    let mut doc = Document::default();
    let a = doc.add_atom("C", World::new(-20.0, -10.0));
    let b = doc.add_atom("C", World::new(20.0, 10.0));
    doc.add_bond(a, b, 1, "plain");
    for zoom in [0.5, 1.0, 3.0] {
        let camera = Camera {
            center: World::new(30.0, -15.0),
            zoom,
        };
        let bounds = Rectangle::new(Point::new(80.0, 100.0), Size::new(400.0, 300.0));
        let selection = SelectionBox::new(&doc, &[a, b], camera, bounds).unwrap();
        let grip = selection.grips()[2];
        let start = camera.world(Point::new(grip.x + 3.0, grip.y - 2.0), bounds);
        let drag = TransformDrag::new(selection, Handle::Resize(2), start, &[a, b]);
        assert_eq!(drag.values(start, false), (1.0, 0.0));
        assert!((drag.values(start.offset(40.0, 20.0), false).0 - 2.0).abs() < 0.001);
        assert!(drag.values(start.offset(-100.0, -100.0), false).0 > 0.0);
        let start = camera.world(selection.rotation_grip(), bounds);
        let drag = TransformDrag::new(selection, Handle::Rotate, start, &[a, b]);
        let angle = 22.0_f32.to_radians();
        let radius = start.distance(drag.pivot);
        let end = drag
            .pivot
            .offset(radius * angle.sin(), -radius * angle.cos());
        assert!((drag.values(end, false).1 - 22.0).abs() < 0.001);
        assert_eq!(drag.values(end, true), (1.0, 15.0));
    }
}

#[test]
fn repeated_asymmetric_rotation_drags_keep_the_pivot_and_preview_geometry() {
    use reshiki::{
        document::{Annotation, Arrow},
        graphics::{Graphic, GraphicKind},
    };
    let points = |doc: &Document| {
        doc.atoms
            .iter()
            .map(|a| a.position)
            .chain(doc.annotations.iter().map(|a| a.position))
            .chain(doc.arrows.iter().flat_map(|a| [a.start, a.end]))
            .chain(
                doc.graphics
                    .iter()
                    .flat_map(|g| g.commands().into_iter().flat_map(|c| c.points())),
            )
            .collect::<Vec<_>>()
    };
    for mixed in [false, true] {
        let mut source = Document::default();
        source.add_atom("C", World::new(-20., -10.));
        source.add_atom("C", World::new(40., 0.));
        source.add_atom("N", World::new(0., 50.));
        let expected_pivot = if mixed {
            source.annotations.push(Annotation {
                background: None,
                angle: 0.,
                id: source.next_id(),
                position: World::new(120., 60.),
                text: "Upright".into(),
                format: Default::default(),
            });
            source.arrows.push(Arrow::new(
                source.next_id(),
                World::new(80., -60.),
                World::new(160., -20.),
                Default::default(),
                Default::default(),
            ));
            source.graphics.push(Graphic::dragged(
                source.next_id(),
                GraphicKind::Rectangle,
                World::new(-140., -40.),
                World::new(-80., 60.),
                Default::default(),
                Default::default(),
                false,
            ));
            // Three atoms, caption, arrow midpoint, rectangle frame center.
            World::new(25., 70. / 6.)
        } else {
            World::new(20. / 3., 40. / 3.)
        };
        let ids = source.all_ids();
        for zoom in [0.5, 1., 3.] {
            let camera = Camera {
                center: World::new(30., -15.),
                zoom,
            };
            let bounds = Rectangle::new(Point::new(80., 100.), Size::new(400., 300.));
            let mut doc = source.clone();
            for _ in 0..6 {
                let selection = SelectionBox::new(&doc, &ids, camera, bounds).unwrap();
                assert!(selection.pivot.distance(expected_pivot) < 0.0001);
                let start = camera.world(selection.rotation_grip(), bounds);
                let drag = TransformDrag::new(selection, Handle::Rotate, start, &ids);
                let (s, c) = 15_f32.to_radians().sin_cos();
                let x = start.x - drag.pivot.x;
                let y = start.y - drag.pivot.y;
                let end = drag.pivot.offset(x * c - y * s, x * s + y * c);
                assert_eq!(drag.values(end, true), (1., 15.));
                let before = doc.clone();
                let mut preview = before.clone();
                drag.apply(&mut preview, end, true);
                assert_eq!(doc, before);
                let super::super::Edit::Transform {
                    ids,
                    pivot,
                    scale,
                    rotation,
                } = drag.into_edit(end, true)
                else {
                    panic!("Rotation must emit a transform");
                };
                editing::transform_about(&mut doc, &ids, pivot, scale, rotation);
                assert_eq!(doc, preview, "Preview and release must use the same pivot");
            }
            // Independent 90-degree oracle, with no call to the production center.
            let expected: Vec<_> = points(&source)
                .into_iter()
                .map(|p| {
                    World::new(
                        expected_pivot.x - (p.y - expected_pivot.y),
                        expected_pivot.y + (p.x - expected_pivot.x),
                    )
                })
                .collect();
            let scale = expected
                .iter()
                .fold(1_f32, |m, p| m.max(p.x.abs()).max(p.y.abs()));
            let epsilon = (8. * f32::EPSILON * scale).max(0.0001);
            for (actual, expected) in points(&doc).into_iter().zip(expected) {
                assert!(
                    actual.distance(expected) <= epsilon,
                    "{actual:?} != {expected:?}"
                );
            }
        }
    }
}

#[test]
fn rotation_readout_shows_the_applied_angle_and_the_step_keys() {
    let [angle, hint] = rotation_readout(22.4);
    assert_eq!(angle, "Rotate 22°");
    assert_eq!(rotation_readout(-0.3)[0], "Rotate 0°");
    assert_eq!(rotation_readout(-15.)[0], "Rotate -15°");
    assert!(hint.starts_with("Shift: 15° steps · "));
    let keys = if cfg!(target_os = "macos") {
        "⌥←/→ 1° · ⌥↑/↓ 15°"
    } else {
        "Alt+←/→ 1° · Alt+↑/↓ 15°"
    };
    assert!(hint.ends_with(keys), "{hint}");
}

#[test]
fn a_molecule_shown_in_3d_keeps_rotation_and_corners_but_not_edges() {
    use reshiki::models3d::{Display, ForceField, Model3d, Placed};
    let mut doc = Document::default();
    let a = doc.add_atom("C", World::new(-20., -10.));
    let b = doc.add_atom("C", World::new(20., 10.));
    doc.add_bond(a, b, 1, "plain");
    let placed = [(a, [-0.75, 0., 0.]), (b, [0.75, 0., 0.])]
        .map(|(id, xyz)| Placed { id, xyz })
        .to_vec();
    doc.models
        .push(Model3d::new(&doc, placed, vec![], ForceField::Mmff94s));
    reshiki::models3d::require_version(&mut doc);
    let camera = Camera::default();
    let bounds = Rectangle::new(Point::ORIGIN, Size::new(400., 300.));
    let c = doc.add_atom("N", World::new(80., 0.));
    // Corners resize a shown model's frame; a drawing mixed with one does not resize.
    for (display, ids, corners, edges) in [
        (Display::TwoD, &[a, b][..], true, true),
        (Display::Both, &[a, b][..], true, true),
        (Display::ThreeD, &[a, b][..], true, false),
        (Display::ThreeD, &[a, b, c][..], false, false),
    ] {
        reshiki::models3d::set_display(&mut doc, 0, display);
        let selection = SelectionBox::new(&doc, ids, camera, bounds).unwrap();
        let grip = selection.grips()[0];
        assert_eq!(selection.hit(grip) == Some(Handle::Resize(0)), corners);
        assert!((0..4).all(|i| selection.edge_enabled(i) == edges));
        // Rotation rolls a model shown only in 3D.
        assert_eq!(
            selection.hit(selection.rotation_grip()),
            Some(Handle::Rotate)
        );
    }
}

#[test]
fn rotating_rolls_a_model_shown_only_in_3d_and_turns_the_drawing() {
    let (doc, molecule, drawn) = crate::canvas::tilt::shown(reshiki::models3d::Display::ThreeD);
    let ids = [molecule, drawn].concat();
    let camera = Camera::default();
    let bounds = Rectangle::new(Point::ORIGIN, Size::new(400., 300.));
    let selection = SelectionBox::new(&doc, &ids, camera, bounds).unwrap();
    // The pivot is the drawn pair's centre, not the hidden drawing's.
    assert_eq!(selection.pivot, World::new(220., 7.5));
    let start = camera.world(selection.rotation_grip(), bounds);
    assert_eq!(
        selection.hit(selection.rotation_grip()),
        Some(Handle::Rotate)
    );
    let drag = TransformDrag::new(selection, Handle::Rotate, start, &ids);
    let end = start.offset(60., 40.);
    let mut preview = doc.clone();
    drag.apply(&mut preview, end, false);
    for id in molecule {
        assert_eq!(preview.atom(id), doc.atom(id));
    }
    for id in drawn {
        assert_ne!(preview.atom(id), doc.atom(id));
    }
    assert_ne!(preview.models[0].rotation, doc.models[0].rotation);
    // The commit applies the same rotation to the whole selection.
    let super::super::Edit::Transform {
        ids: committed,
        pivot,
        scale,
        rotation,
    } = drag.into_edit(end, false)
    else {
        panic!("a rotation commits a transform");
    };
    assert_eq!(committed, ids);
    let mut commit = doc.clone();
    rotate(&mut commit, &committed, pivot, scale, rotation);
    assert_eq!(commit, preview);
    // Alone, the model rolls about its own place: the frame stays put.
    let selection = SelectionBox::new(&doc, &molecule, camera, bounds).unwrap();
    let start = camera.world(selection.rotation_grip(), bounds);
    let drag = TransformDrag::new(selection, Handle::Rotate, start, &molecule);
    let mut alone = doc.clone();
    drag.apply(&mut alone, start.offset(60., 40.), false);
    assert_ne!(alone.models[0].rotation, doc.models[0].rotation);
    assert_eq!(alone.atoms, doc.atoms);
}

#[test]
fn an_equipment_piece_keeps_corners_and_rotation_but_not_edges() {
    use reshiki::equipment::{builtin, placed};
    let mut doc = Document::default();
    let id = doc.next_id();
    let scale = placed::world_per_mm(&doc, placed::DEFAULT_PT_PER_MM);
    let flask = builtin::find("reshiki/rbf-100-15").unwrap();
    doc.graphics
        .push(placed::graphic(id, flask, World::new(0., 0.), scale));
    let a = doc.add_atom("C", World::new(80., 0.));
    let b = doc.add_atom("C", World::new(120., 0.));
    doc.add_bond(a, b, 1, "plain");
    let bounds = Rectangle::new(Point::ORIGIN, Size::new(400., 300.));
    // With a molecule beside it the piece still decides: no stretching.
    for ids in [&[id][..], &[id, a, b][..]] {
        let selection = SelectionBox::new(&doc, ids, Camera::default(), bounds).unwrap();
        assert_eq!(selection.hit(selection.grips()[0]), Some(Handle::Resize(0)));
        assert!((0..4).all(|i| !selection.edge_enabled(i)));
        assert_eq!(
            selection.hit(selection.rotation_grip()),
            Some(Handle::Rotate)
        );
    }
    let selection = SelectionBox::new(&doc, &[a, b], Camera::default(), bounds).unwrap();
    assert!((0..4).any(|i| selection.edge_enabled(i)));
}

#[test]
fn cp_centre_line_selection_box_and_rotating_preview_match_whole_ring() {
    let mut doc = Document::default();
    let (fe, ring) = crate::canvas::add_cp_ring(&mut doc, World::default());
    let methyl = doc.add_atom("C", World::new(-75., 0.));
    doc.add_bond(ring[2], methyl, 1, "plain");
    let line = [ring[0], fe];
    let expanded = scene::ring_line_atoms(&doc, &line).unwrap();
    let camera = Camera::default();
    let bounds = Rectangle::new(Point::ORIGIN, Size::new(800., 600.));

    let line_box = SelectionBox::new(&doc, &line, camera, bounds).unwrap();
    let full_box = SelectionBox::new(&doc, &expanded, camera, bounds).unwrap();
    assert_eq!(line_box.corners, full_box.corners);
    assert_eq!(line_box.pivot, full_box.pivot);
    assert_eq!(line_box.grips(), full_box.grips());
    assert_eq!(line_box.edge_grips(), full_box.edge_grips());
    let (pair_lo, pair_hi) = scene::drawing_selection_bounds(&doc, &line, None).unwrap();
    assert!(line_box.corners[2].x - line_box.corners[0].x > pair_hi.x - pair_lo.x + 20.);

    // Rotating preview encloses the full rotated ring + metal.
    let mut preview = doc.clone();
    rotate(&mut preview, &line, line_box.pivot, 1., 35.);
    assert_eq!(
        line_box.rotating_preview(&preview, &line, 35.).corners,
        full_box.rotating_preview(&preview, &expanded, 35.).corners
    );

    // Dragging a corner handle on the centre-line selection matches dragging on the whole ring.
    let start = line_box.corners[2];
    let end = start.offset(30., 20.);
    let mut from_line = doc.clone();
    TransformDrag::new(line_box, Handle::Resize(2), start, &line).apply(&mut from_line, end, false);
    let mut from_full = doc.clone();
    TransformDrag::new(full_box, Handle::Resize(2), start, &expanded).apply(
        &mut from_full,
        end,
        false,
    );
    assert_eq!(from_line, from_full);

    // Ordinary two-atom bond selections remain unexpanded.
    let mut ordinary = Document::default();
    let a = ordinary.add_atom("C", World::new(0., 0.));
    let b = ordinary.add_atom("C", World::new(42., 0.));
    let c = ordinary.add_atom("C", World::new(120., 0.));
    ordinary.add_bond(a, b, 1, "plain");
    ordinary.add_bond(b, c, 1, "plain");
    let pair_box = SelectionBox::new(&ordinary, &[a, b], camera, bounds).unwrap();
    let (lo, hi) = scene::drawing_selection_bounds(&ordinary, &[a, b], None).unwrap();
    assert_eq!(
        pair_box.corners,
        [lo, World::new(hi.x, lo.y), hi, World::new(lo.x, hi.y)]
    );
}
