use super::*;

fn bond_fill(xs: &[f32]) -> Primitive {
    let commands = xs
        .iter()
        .flat_map(|&x| {
            [
                PathCommand::Move(World::new(x, 0.)),
                PathCommand::Line(World::new(x + 1., 0.)),
                PathCommand::Line(World::new(x, 10.)),
                PathCommand::Close,
            ]
        })
        .collect();
    Primitive::Path {
        commands,
        style: GraphicStyle {
            fill: Some(reshiki::palette::Color::Ink),
            width_pt: 0.,
            ..Default::default()
        },
        filled: true,
    }
}

#[test]
fn shared_bond_fills_preserve_the_stationary_bands_around_a_moving_model() {
    let model = Primitive::Surface { groups: vec![] };
    let full = [
        bond_fill(&[0., 10., 20.]),
        model.clone(),
        bond_fill(&[30., 40.]),
    ];
    let rest = [bond_fill(&[0., 20.]), bond_fill(&[40.])];
    let moving = [bond_fill(&[10.]), model, bond_fill(&[30.])];
    assert_eq!(removed_layer_splits(&full, &rest, &moving), Some(vec![1]));
}

#[test]
fn a_shared_fill_requires_exact_unambiguous_closed_bond_outlines() {
    let rest = [bond_fill(&[0., 20.])];
    let moving = [bond_fill(&[10.])];
    for xs in [
        &[0., 11., 20.][..], // changed geometry, same bounds
        &[20., 10., 0.],     // stationary contours reordered
        &[0., 10.],          // missing contour
        &[0., 10., 10., 20.],
    ] {
        assert_eq!(removed_layer_splits(&[bond_fill(xs)], &rest, &moving), None);
    }
    let ambiguous = [bond_fill(&[10., 10.])];
    assert_eq!(removed_layer_splits(&ambiguous, &moving, &moving), None);
    let full = [bond_fill(&[0., 10., 20.])];
    let mut changed = moving.clone();
    let Primitive::Path { style, .. } = &mut changed[0] else {
        unreachable!()
    };
    style.stroke = reshiki::palette::Color::Paper;
    style.fill = Some(style.stroke);
    assert_eq!(removed_layer_splits(&full, &rest, &changed), None);

    let mut open = [bond_fill(&[0., 20., 10.])];
    let mut dragged = moving;
    for p in [&mut open[0], &mut dragged[0]] {
        let Primitive::Path { commands, .. } = p else {
            unreachable!()
        };
        commands.pop();
    }
    assert_eq!(removed_layer_splits(&open, &rest, &dragged), None);
}

fn linear_apart(rest: &[Bounds], fragment: &[Bounds]) -> bool {
    enclosing(fragment).is_none_or(|all| {
        rest.iter()
            .filter(|rest| overlap(rest, &all))
            .all(|rest| !fragment.iter().any(|f| overlap(rest, f)))
    })
}

fn indexed_apart(rest: &mut [Bounds], fragment: &[Bounds]) -> bool {
    let index = BoundsTree::new(rest, 0);
    enclosing(fragment).is_none_or(|all| fragment.iter().all(|f| !index.overlaps(rest, f, &all)))
}

#[test]
fn bounds_index_matches_linear_for_touching_and_nonfinite_rectangles() {
    let values = [
        f32::NEG_INFINITY,
        -f32::MAX,
        -1.,
        -0.,
        0.,
        f32::from_bits(1),
        1.,
        f32::MAX,
        f32::INFINITY,
        f32::NAN,
    ];
    let mut rest = Vec::new();
    for &x in &values {
        for &y in &values {
            rest.push((World::new(x, y), World::new(y, x)));
            rest.push((World::new(x, x), World::new(y, y)));
        }
    }
    let original = rest.clone();
    for &x in &values {
        for &y in &values {
            for fragment in [
                vec![],
                vec![(World::new(x, y), World::new(y, x))],
                vec![
                    (World::new(x, x), World::new(y, y)),
                    (World::new(-1., -1.), World::new(0., 0.)),
                ],
            ] {
                assert_eq!(
                    indexed_apart(&mut rest, &fragment),
                    linear_apart(&original, &fragment),
                    "{fragment:?}"
                );
            }
        }
    }
    let touching = (World::new(0., 0.), World::new(1., 1.));
    for corner in [World::new(0., 0.), World::new(1., 1.)] {
        assert!(!indexed_apart(&mut [touching], &[(corner, corner)]));
    }
}

#[test]
fn bounds_index_matches_linear_across_sparse_and_overlapping_layouts() {
    let mut seed = 0xabcde_u64;
    let mut next = || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        ((seed >> 32) % 2000) as f32 - 1000.
    };
    for count in [0, 1, 7, 8, 9, 63, 64, 65, 128, 513] {
        let original: Vec<_> = (0..count)
            .map(|_| {
                let lo = World::new(next(), next());
                (lo, lo.offset(next().abs() / 50., next().abs() / 50.))
            })
            .collect();
        let mut rest = original.clone();
        let index = BoundsTree::new(&mut rest, 0);
        for _ in 0..100 {
            let fragment: Vec<_> = (0..17)
                .map(|_| {
                    let lo = World::new(next(), next());
                    (lo, lo.offset(next().abs() / 25., next().abs() / 25.))
                })
                .collect();
            let actual = enclosing(&fragment)
                .is_none_or(|all| fragment.iter().all(|f| !index.overlaps(&rest, f, &all)));
            assert_eq!(actual, linear_apart(&original, &fragment), "{count}");
        }
    }
}

#[test]
fn retained_bounds_follow_translucent_foreground_edits_and_undo() {
    use reshiki::graphics::{GraphicKind, GraphicStyle};
    let mut doc = Document::default();
    let a = doc.add_atom("C", World::new(-400., 0.));
    let b = doc.add_atom("N", World::new(-360., 0.));
    doc.add_bond(a, b, 1, "plain");
    // Invisible, distant atoms force the retained drawing to use its index.
    for i in 0..80 {
        doc.add_atom("*", World::new(2000. + i as f32 * 40., 2000.));
    }
    let mut foreground = Graphic::dragged(
        doc.next_id(),
        GraphicKind::Rectangle,
        World::new(-20., -40.),
        World::new(80., 40.),
        GraphicStyle::default(),
        Default::default(),
        false,
    );
    foreground.layer = 1;
    foreground.style.fill = Some(reshiki::palette::Color::Ink);
    foreground.style.effects.opacity = Some(0.4);
    doc.graphics.push(foreground);
    let saved = doc.clone();
    let camera = Camera {
        zoom: 1.,
        ..Default::default()
    };
    let mut cache = SceneCache::default();
    let mut moved = |doc: &Document, dy| {
        let mut preview = doc.clone();
        preview.translate(&[a, b], 400., dy);
        Fragment::new(
            &mut cache,
            doc,
            &preview,
            camera,
            Some(World::new(400., dy)),
        )
    };
    assert!(moved(&doc, 0.).is_none(), "foreground ink meets the move");
    let first = moved(&doc, 200.).unwrap().remainder;
    assert!(first.index.is_some());
    assert!(Rc::ptr_eq(&first, &moved(&doc, 201.).unwrap().remainder));
    doc.graphics[0].origin = doc.graphics[0].origin.offset(0., 200.);
    assert!(
        moved(&doc, 200.).is_none(),
        "an edit moved foreground ink into the preview"
    );
    doc = saved;
    let restored = moved(&doc, 200.).unwrap().remainder;
    assert!(
        !Rc::ptr_eq(&first, &restored),
        "undo rebuilt the retained index"
    );
    assert!(Rc::ptr_eq(&restored, &moved(&doc, 201.).unwrap().remainder));
}

#[test]
fn free_figure_plan_requires_rigid_disjoint_ink() {
    let mut doc = Document::from_json(include_bytes!(
        "../../../../tests/fixtures/canvas-performance/placed-figures.rsk"
    ))
    .unwrap();
    let mo = doc.graphics.iter().position(|g| g.mo.is_some()).unwrap();
    let ids = [doc.graphics[mo].id];
    let target = FigureTarget::Artwork(Cow::Borrowed(&ids));
    let camera = Camera::default();
    let bounds = Rectangle::with_size(iced::Size::new(1480., 980.));
    let plan = SceneCache::default()
        .figure_plan(&doc, &target, camera, bounds)
        .unwrap();
    let delta = World::new(42., 8.);
    let mut preview = doc.clone();
    preview.translate(&ids, delta.x, delta.y);
    assert!(plan.at(&target, &doc, &preview, camera, delta).is_some());
    preview.annotations[0].position.x += 1.;
    let fresh = SceneCache::default()
        .figure_plan(&doc, &target, camera, bounds)
        .unwrap();
    assert!(fresh.at(&target, &doc, &preview, camera, delta).is_none());
    let mut overlapping = doc.clone();
    let delta = World::new(-740., 100.);
    overlapping.translate(&ids, delta.x, delta.y);
    assert!(
        plan.at(&target, &doc, &overlapping, camera, delta)
            .is_none()
    );

    let members = &doc.groups[0].members;
    assert!(independent_artwork(&doc, members).is_some());
    assert!(independent_artwork(&doc, &members[..members.len() - 1]).is_none());
    doc.page_layout = Some(Default::default());
    assert!(
        SceneCache::default()
            .figure_plan(&doc, &target, camera, bounds)
            .is_none()
    );
}

#[test]
fn linked_plots_keep_their_sources_and_reject_external_geometry() {
    use reshiki::leaders::{Leader, Target};
    let doc = Document::from_json(include_bytes!(
        "../../../../tests/fixtures/canvas-performance/placed-figures.rsk"
    ))
    .unwrap();
    let camera = Camera::default();
    let bounds = Rectangle::with_size(iced::Size::new(1480., 980.));
    let plots = doc
        .graphics
        .iter()
        .filter_map(|g| {
            let source =
                g.mo.as_ref()
                    .filter(|p| p.linked)
                    .and_then(|p| p.molecule)
                    .or_else(|| {
                        g.energy_profile
                            .as_ref()
                            .filter(|p| p.linked)
                            .and_then(|p| p.source)
                    })?;
            Some((g.id, source))
        })
        .collect::<Vec<_>>();
    assert_eq!(plots.len(), 2);
    for (id, source) in plots {
        let selection = [id];
        let target = FigureTarget::Artwork(Cow::Borrowed(&selection));
        let plan = SceneCache::default()
            .figure_plan(&doc, &target, camera, bounds)
            .unwrap();
        let delta = World::new(24., 8.);
        let mut moved = doc.clone();
        moved.translate(&selection, delta.x, delta.y);
        assert!(plan.at(&target, &doc, &moved, camera, delta).is_some());
        moved.translate(&[source], delta.x, delta.y);
        let fresh = SceneCache::default()
            .figure_plan(&doc, &target, camera, bounds)
            .unwrap();
        assert!(fresh.at(&target, &doc, &moved, camera, delta).is_none());
        assert!(independent_artwork(&doc, &[id, source]).is_none());
        let mut connected = doc.clone();
        let anchor = doc
            .atom(source)
            .unwrap_or_else(|| doc.atom(doc.reactions[0].reactants[0].atoms[0]).unwrap());
        let mut leader = Graphic::dragged(
            doc.next_id(),
            reshiki::graphics::GraphicKind::Line,
            doc.graphics.iter().find(|g| g.id == id).unwrap().origin,
            anchor.position,
            Default::default(),
            Default::default(),
            false,
        );
        leader.leader = Some(Leader {
            start: Some(Target::Object { id }),
            end: Some(Target::Atom { atom: anchor.id }),
        });
        connected.graphics.push(leader);
        reshiki::leaders::reconcile(&mut connected);
        let mut shifted = connected.clone();
        shifted.translate(&selection, delta.x, delta.y);
        reshiki::leaders::reconcile(&mut shifted);
        assert_ne!(
            connected.graphics.last(),
            shifted.graphics.last(),
            "leader endpoint follows the moving plot"
        );
        assert!(
            SceneCache::default()
                .figure_plan(&connected, &target, camera, bounds)
                .is_none()
        );
    }
    let reactant = &doc.reactions[0].reactants[0].atoms;
    for id in [reactant[0], doc.models[0].linked_atoms[0]] {
        let plan = EditPlan::new(&doc, id).expect("linked 2D source edit");
        let mut draft = doc.clone();
        draft.atom_mut(id).unwrap().position.x += 1.;
        assert!(plan.at(&doc, &draft, camera).is_some());
        draft.atom_mut(id).unwrap().element = "Xe".into();
        assert!(plan.at(&doc, &draft, camera).is_none());
    }
    let mut surface = doc.clone();
    surface.models[0].surface = Some(
        doc.graphics
            .iter()
            .filter_map(|g| g.mo.as_ref())
            .flat_map(|mo| &mo.pictures)
            .next()
            .unwrap()
            .figure
            .clone(),
    );
    let atom = surface.models[0].linked_atoms[0];
    assert!(
        EditPlan::new(&surface, atom).is_none(),
        "visible calculated surface stays with its full source"
    );
    surface.models[0].display = reshiki::models3d::Display::TwoD;
    assert!(EditPlan::new(&surface, atom).is_some(), "hidden frame");
    let mut inferred = doc.clone();
    inferred.reactions.clear();
    assert!(ScenePart::remainder(&inferred, reactant, false, || unreachable!()).is_none());
    let mut source = doc.models[0].linked_atoms.clone();
    source.sort_unstable();
    assert!(ScenePart::remainder(&doc, &source, false, || unreachable!()).is_none());
}

#[test]
fn unresolved_profile_keeps_the_molecular_ring_preview_split() {
    use reshiki::graphics::mo_diagram::LAYOUTS;
    use reshiki::scene::SCENE_BUILDS;
    let mut base = Document::from_json(include_bytes!(
        "../../../../tests/fixtures/canvas-performance/placed-figures.rsk"
    ))
    .unwrap();
    base.models.clear();
    let anchor = World::new(2000., 600.);
    base.add_atom("C", anchor);
    let camera = Camera::default();
    let bounds = Rectangle::with_size(iced::Size::new(1480., 980.));
    for source in [None, Some(base.next_id())] {
        let mut doc = base.clone();
        let graphic = doc
            .graphics
            .iter_mut()
            .find(|g| g.energy_profile.as_deref().is_some_and(|p| p.linked))
            .unwrap();
        let id = graphic.id;
        let step = &mut graphic.energy_profile.as_mut().unwrap().steps[1];
        // A legacy key with no matching chemistry, or a dangling arrow ID.
        step.source = source;
        step.source_key = Some("0".repeat(64));
        let selection = [id];
        let target = FigureTarget::Artwork(Cow::Borrowed(&selection));
        let plan = SceneCache::default()
            .figure_plan(&doc, &target, camera, bounds)
            .unwrap();
        let delta = World::new(24., 8.);
        let mut moved = doc.clone();
        moved.translate(&selection, delta.x, delta.y);
        assert!(plan.at(&target, &doc, &moved, camera, delta).is_some());

        let mut cache = SceneCache::default();
        let mut ring = |size| {
            let (preview, _) =
                reshiki::editing::ring_placement(&doc, anchor, size, false, 10., None).unwrap();
            SCENE_BUILDS.set(0);
            LAYOUTS.set(0);
            Fragment::new(&mut cache, &doc, &preview, camera, None).expect("attached ring splits")
        };
        let first = ring(5);
        assert!(
            LAYOUTS.get() > 0,
            "the remainder initially paints the plots"
        );
        let next = ring(6);
        assert!(Rc::ptr_eq(&first.remainder, &next.remainder));
        assert_eq!(SCENE_BUILDS.get(), 1, "only the edited molecule is built");
        assert_eq!(LAYOUTS.get(), 0, "the stationary plots stay cached");
    }
}

#[test]
fn partial_and_rigid_drags_of_the_same_model_keep_their_paint_order() {
    use crate::canvas::performance::{drag_audit::rectangle, placed_figures};
    let fixture = placed_figures();
    let ids = &fixture.models[0].linked_atoms;
    let mut doc = reshiki::editing::drag_selection(&fixture, ids).unwrap();
    doc.models[0].display = reshiki::models3d::Display::Both;
    let (_, hi) = doc.bounds();
    for layer in [-2, 2] {
        let mut rect = rectangle(&doc, hi.offset(160., 0.), 80., 140.);
        rect.style.fill = Some(reshiki::palette::Color::Ink);
        rect.style.effects.opacity = Some(0.55);
        rect.layer = layer;
        doc.graphics.push(rect);
    }
    let mut cache = SceneCache::default();
    let camera = Camera {
        zoom: 1.25,
        ..Default::default()
    };
    let delta = World::new(10., 0.);
    let mut drag = |selection: &[u64]| {
        let mut preview = doc.clone();
        preview.translate(selection, delta.x, delta.y);
        Fragment::new(&mut cache, &doc, &preview, camera, Some(delta))
    };
    for _ in 0..2 {
        let partial = drag(&ids[..1]).expect("repaint the edited molecule");
        assert!(partial.after.is_some(), "keep both stationary bands");
        assert!(
            drag(ids).is_none(),
            "use the original painter for a rigid shift"
        );
    }
}

#[test]
fn molecule_beside_a_model_keeps_its_frame_unless_the_links_or_ink_cross() {
    let mut doc = Document::from_json(include_bytes!(
        "../../../../tests/fixtures/canvas-performance/placed-figures.rsk"
    ))
    .unwrap();
    let a = doc.add_atom("O", World::new(1260., -470.));
    let b = doc.add_atom("N", World::new(1288., -463.));
    doc.add_bond(a, b, 1, "plain");
    let camera = Camera::default();
    let bounds = Rectangle::with_size(iced::Size::new(1480., 980.));
    let delta = World::new(24., 8.);
    let fragment = |doc: &Document| {
        let mut preview = doc.clone();
        preview.translate(&[a], delta.x, delta.y);
        Fragment::new(
            &mut SceneCache::default(),
            doc,
            &preview,
            camera,
            Some(delta),
        )
    };
    let fragment_at_start = fragment(&doc).expect("independent atom edit");
    assert!(
        fragment_at_start
            .remainder
            .scene
            .iter()
            .any(crate::canvas::models3d::is_model)
    );
    assert!(
        !fragment_at_start
            .scene
            .iter()
            .any(crate::canvas::models3d::is_model)
    );

    let id = doc.models[0].linked_atoms[0];
    let target = FigureTarget::ModelView(id);
    let plan = SceneCache::default()
        .figure_plan(&doc, &target, camera, bounds)
        .unwrap();
    let origin = reshiki::models3d::frame_origin(&doc, &doc.models[0]).unwrap();
    let crossing = World::new(
        doc.atom(a).unwrap().position.x - origin.x,
        doc.atom(a).unwrap().position.y - origin.y,
    );
    let mut preview = doc.clone();
    reshiki::models3d::translate(&mut preview, &[id], crossing);
    assert!(plan.at(&target, &doc, &preview, camera, crossing).is_none());
    assert!(
        Fragment::new(
            &mut SceneCache::default(),
            &doc,
            &preview,
            camera,
            Some(crossing)
        )
        .is_none()
    );

    doc.models[0].turning = true;
    assert!(fragment(&doc).is_none());
    doc.models[0].turning = false;
    doc.models[0].morph = Some(0.5);
    assert!(fragment(&doc).is_none());
    doc.models[0].morph = None;
    doc.models[0].linked_atoms.push(b);
    assert!(
        fragment(&doc).is_none(),
        "a stationary model reaches into the edited component"
    );
}

#[test]
fn warm_caption_entering_a_stationary_arrows_label_slot_uses_the_draft() {
    use reshiki::{
        arrows::Preset,
        document::{Annotation, Arrow},
    };
    let mut doc = Document::default();
    let caption = doc.next_id();
    doc.annotations.push(Annotation {
        background: None,
        id: caption,
        position: World::new(40., -240.),
        text: "reagent".into(),
        angle: 0.,
        format: Default::default(),
    });
    doc.arrows.push(Arrow::new(
        doc.next_id(),
        World::default(),
        World::new(120., 0.),
        Preset::Forward,
        Default::default(),
    ));
    let ids = [caption];
    assert!(
        SceneCache::default().translation(&doc, &ids).is_none(),
        "the moving caption can acquire a label slot during this gesture"
    );
    let target = FigureTarget::Artwork(Cow::Borrowed(&ids));
    let camera = Camera::default();
    let bounds = Rectangle::with_size(iced::Size::new(720., 400.));
    let plan = SceneCache::default()
        .figure_plan(&doc, &target, camera, bounds)
        .unwrap();
    for (dy, attaches) in [(20., false), (208., true), (40., false)] {
        let delta = World::new(0., dy);
        let mut preview = doc.clone();
        preview.translate(&ids, delta.x, delta.y);
        super::super::reconcile_preview(&mut preview, &doc);
        assert_eq!(!preview.arrow_labels.is_empty(), attaches);
        assert_eq!(
            plan.at(&target, &doc, &preview, camera, delta).is_none(),
            attaches
        );
    }
}

#[test]
fn moving_a_linked_name_keeps_the_compound_number_in_the_edit() {
    let mut doc = Document::default();
    let at = World::new(40., 40.);
    let atom = doc.add_atom("C", at);
    let name = reshiki::molecule_names::show(
        &mut doc,
        &[atom],
        "methane".into(),
        "C".into(),
        Default::default(),
        false,
    )
    .unwrap();
    reshiki::compound_numbers::number(&mut doc, &[atom], Default::default()).unwrap();
    let number = doc.compound_numbers[0].annotation;
    doc.add_atom("O", World::new(600., 0.));
    let mut moved = doc.clone();
    moved.translate(&[name], 0., 16.);
    reshiki::compound_numbers::preview_layout(&mut moved, &doc);
    let position = |doc: &Document| {
        doc.annotations
            .iter()
            .find(|a| a.id == number)
            .unwrap()
            .position
    };
    assert_ne!(position(&doc), position(&moved));
    let plan = EditPlan::new(&doc, name).expect("a numbered name has a local edit plan");
    let camera = Camera {
        center: at,
        zoom: 1.,
    };
    let fragment = plan
        .at(&doc, &moved, camera)
        .expect("the number travels with its caption");
    fn number_at(scene: &[Primitive]) -> World {
        scene
            .iter()
            .find_map(|p| match p {
                Primitive::Text { position, text, .. } if text == "1" => Some(*position),
                _ => None,
            })
            .expect("painted compound number")
    }
    assert_eq!(
        number_at(&fragment.scene),
        number_at(&scene::primitives(&moved))
    );
}

#[test]
fn figure_member_and_peers_keep_the_drawing_shading_budget() {
    use reshiki::graphics::{BracketSides, GraphicKind, GraphicStyle};
    let mut doc = Document::default();
    for i in 0..900_u64 {
        let kind = if i < 2 {
            GraphicKind::Ellipse
        } else {
            GraphicKind::Rectangle
        };
        let at = World::new(i as f32 * 800., 0.);
        let mut style = GraphicStyle::default();
        style.effects.shaded = true;
        style.fill = (i < 2).then_some(reshiki::palette::Color::Ink);
        doc.graphics.push(Graphic::dragged(
            i + 1,
            kind,
            at,
            at.offset(260., 220.),
            style,
            BracketSides::Both,
            false,
        ));
    }
    doc.group_selection(&[1, 2]).unwrap();
    let mut moved = doc.clone();
    moved.translate(&[1], 20., 10.);
    let mut contact = ContactPlan::new(&doc, 1).unwrap();
    let plan = contact.plan(&doc, &moved, 1, Camera::default()).unwrap();
    EDIT_COPIES.set(0);
    let fragment = plan.at(&doc, &moved, Camera::default()).unwrap();
    let peer = fragment
        .peers
        .expect("member has cleared the other ellipse");
    let reference = |id| {
        let mut part = Document::default();
        part.graphics
            .push(moved.graphics.iter().find(|g| g.id == id).unwrap().clone());
        scene::drag_component(&moved, &part).unwrap().len()
    };
    let mut alone = Document::default();
    alone.graphics.push(moved.graphics[0].clone());
    assert!(reference(1) < scene::drag_component(&alone, &alone).unwrap().len());
    assert_eq!(
        (fragment.scene.len(), peer.scene.len(), EDIT_COPIES.get()),
        (reference(1), reference(2), 1)
    );
}

/// Put a stationary group member in contact with other stationary ink. A
/// disjoint member remains separable even when its entire group is not.
#[test]
fn changing_contact_keeps_overlapping_stationary_peers_together() {
    use reshiki::graphics::{GraphicKind, GraphicStyle};
    use reshiki::palette::Color;
    let mut base = Document::default();
    for (id, x, fill) in [
        (1, -350., Color::Ink),
        (2, 200., Color::Custom([40, 95, 175])),
        (3, 215., Color::Custom([205, 80, 35])),
    ] {
        let at = World::new(x, 0.);
        base.graphics.push(Graphic::dragged(
            id,
            GraphicKind::Ellipse,
            at,
            at.offset(70., 65.),
            GraphicStyle {
                fill: Some(fill),
                ..Default::default()
            },
            Default::default(),
            false,
        ));
    }
    base.group_selection(&[1, 2]).unwrap();
    let mut draft = base.clone();
    draft.translate(&[1], 10., 7.);
    EDIT_COPIES.set(0);
    let mut cache = SceneCache::default();
    let moved = Fragment::edit(
        &mut cache,
        &base,
        &draft,
        Camera::default(),
        1,
        Some(World::new(10., 7.)),
    )
    .unwrap();
    assert!(!moved.scene.is_empty());
    let mut retained = moved.remainder.scene.to_vec();
    if let Some(peers) = &moved.peers {
        retained.extend_from_slice(&peers.scene);
    }
    retained.extend_from_slice(&moved.scene);
    assert_eq!(
        differing_pixels(&retained, &scene::primitives(&draft)),
        0,
        "stationary overlap differs from the full scene"
    );
    assert!(
        moved.peers.is_none(),
        "both stationary graphics share a layer"
    );
    assert_eq!(
        EDIT_COPIES.get(),
        1,
        "only the disjoint group member is copied"
    );
}

#[test]
fn changing_contact_refreshes_the_group_and_then_returns_to_the_molecule() {
    use reshiki::graphics::GraphicKind;
    let mut base = Document::default();
    let a = base.add_atom("O", World::new(0., 0.));
    let b = base.add_atom("C", World::new(0., 30.));
    base.add_bond(a, b, 1, "plain");
    for y in [-220., 220.] {
        let mut ids = Vec::new();
        for x in [-25., 25.] {
            let at = World::new(x, y);
            let id = base.next_id();
            let mut g = Graphic::dragged(
                id,
                GraphicKind::Rectangle,
                at,
                at.offset(50., 30.),
                Default::default(),
                Default::default(),
                false,
            );
            g.style.fill = Some(reshiki::palette::Color::Custom([152, 38, 101]));
            base.graphics.push(g);
            ids.push(id);
        }
        base.group_selection(&ids).unwrap();
    }
    // The first contact cannot be split. A later contact with either grouped
    // figure can, and leaving both figures should paint just the molecule.
    base.add_atom("Cl", World::new(250., 0.));
    for numbered in [false, true] {
        if numbered {
            reshiki::compound_numbers::number(&mut base, &[a, b], Default::default()).unwrap();
        }
        let mut cache = SceneCache::default();
        for (delta, group) in [
            (World::new(250., 0.), None),
            (World::new(0., -216.), Some(true)),
            (World::new(0., 226.), Some(true)),
            (World::new(24., 5.), Some(false)),
        ] {
            let mut draft = base.clone();
            draft.translate(&[a], delta.x, delta.y);
            reshiki::compound_numbers::preview_layout(&mut draft, &base);
            let result =
                Fragment::edit(&mut cache, &base, &draft, Camera::default(), a, Some(delta));
            if let Some(with_group) = group {
                let ink = result.unwrap_or_else(|| {
                    panic!("lost local repaint numbered={numbered} delta={delta:?}")
                });
                let rectangles = ink
                    .scene
                    .iter()
                    .filter(|primitive| {
                        let Primitive::Path {
                            style,
                            filled: true,
                            ..
                        } = primitive
                        else {
                            return false;
                        };
                        style.fill == Some(reshiki::palette::Color::Custom([152, 38, 101]))
                    })
                    .count();
                assert_eq!(
                    rectangles >= 2,
                    with_group,
                    "numbered={numbered} delta={delta:?} rectangles={rectangles}"
                );
            } else {
                assert!(result.is_none());
            }
        }
    }
}

#[test]
fn figure_contact_with_unrelated_ink_rejects_translation_before_painting() {
    use reshiki::graphics::GraphicKind;
    let mut base = Document::default();
    for (id, x) in [(1, 0.), (2, -180.), (3, 350.)] {
        let at = World::new(x, 0.);
        let mut shape = Graphic::dragged(
            id,
            GraphicKind::Rectangle,
            at,
            at.offset(60., 55.),
            Default::default(),
            Default::default(),
            false,
        );
        shape.style.fill = Some(reshiki::palette::Color::Ink);
        base.graphics.push(shape);
    }
    base.group_selection(&[1, 2]).unwrap();
    let mut contact = ContactPlan::new(&base, 1).unwrap();
    for x in [350., 354.] {
        let mut draft = base.clone();
        draft.translate(&[1], x, 0.);
        let plan = contact.plan(&base, &draft, 1, Camera::default()).unwrap();
        reshiki::scene::SCENE_BUILDS.set(0);
        assert!(plan.at(&base, &draft, Camera::default()).is_none());
        assert_eq!(
            reshiki::scene::SCENE_BUILDS.get(),
            0,
            "the translated member touches stationary ink"
        );
    }
}

#[test]
fn grouped_edit_keeps_a_stationary_atom_label_halo() {
    use reshiki::graphics::{GraphicKind, GraphicStyle};
    use reshiki::scientific::{OrbitalKind, Phase};
    let mut doc = Document::default();
    doc.drawing_style.font_size_pt = 4.;
    let atom = doc.add_atom("O", World::default());
    doc.atom_mut(atom).unwrap().no_implicit = true;
    let (lo, hi) = scene::atom_label_ink_boxes(doc.atom(atom).unwrap(), &doc)[0];
    let style = GraphicStyle::default();
    // The edge of the orbital stroke sits 2.5 world units from the glyph.
    let center = World::new(hi.x + 2.5 + style.width() * 0.5 + 20., (lo.y + hi.y) / 2.);
    let mut orbital = Graphic::dragged(
        doc.next_id(),
        GraphicKind::Orbital(OrbitalKind::S),
        center,
        center.offset(20., 0.),
        style,
        Default::default(),
        false,
    );
    orbital.phase = Phase::Open;
    doc.graphics.push(orbital);
    let rect = doc.next_id();
    doc.graphics.push(Graphic::dragged(
        rect,
        GraphicKind::Rectangle,
        World::new(-150., 0.),
        World::new(-120., 35.),
        Default::default(),
        Default::default(),
        false,
    ));
    doc.group_selection(&[rect, atom]).unwrap();
    let mut draft = doc.clone();
    draft.translate(&[rect], -12., 0.);
    let halos = |scene: &[Primitive]| {
        scene
            .iter()
            .filter_map(|p| match p {
                Primitive::Halo { radius, primitives } => {
                    Some((*radius, scene::label_ink_boxes(primitives)))
                }
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let full = halos(&scene::primitives(&draft));
    assert_eq!(full.len(), 1);
    let fragment = Fragment::edit(
        &mut SceneCache::default(),
        &doc,
        &draft,
        Camera {
            zoom: 5.,
            ..Default::default()
        },
        rect,
        Some(World::new(-12., 0.)),
    )
    .unwrap();
    let mut split = halos(&fragment.remainder.scene);
    if let Some(peers) = &fragment.peers {
        split.extend(halos(&peers.scene));
    }
    split.extend(halos(&fragment.scene));
    assert_eq!(
        split, full,
        "the stationary oxygen keeps its complete halo while the rectangle moves"
    );
}

#[test]
fn grouped_edit_of_an_arrow_endpoint_keeps_the_spectrum_cached() {
    use crate::canvas::cache::Frame;
    use reshiki::arrows::Preset;
    use reshiki::document::Arrow;
    use reshiki::graphics::GraphicKind;
    use std::cell::RefCell;
    let fixture = crate::canvas::placed_figures();
    let mut doc = reshiki::editing::drag_selection(&fixture, &fixture.groups[0].members).unwrap();
    let axis = doc
        .graphics
        .iter()
        .find(|g| g.kind == GraphicKind::Line)
        .unwrap();
    let at = axis.origin.offset(axis.axis_x.x * 0.4, axis.axis_x.y * 0.4);
    let id = doc.next_id();
    doc.arrows.push(Arrow::new(
        id,
        at.offset(0., 150.),
        at.offset(40., 135.),
        Preset::Forward,
        Default::default(),
    ));
    doc.groups[0].members.push(id);
    let obstacle = doc.next_id();
    let mut block = Graphic::dragged(
        obstacle,
        GraphicKind::Rectangle,
        at.offset(0., 320.),
        at.offset(80., 400.),
        Default::default(),
        Default::default(),
        false,
    );
    block.style.fill = Some(reshiki::palette::Color::Ink);
    doc.graphics.push(block);
    let cache = RefCell::default();
    let _frame = Frame::begin(&cache, &doc);
    let mut cache = cache.borrow_mut();
    let camera = Camera::default();
    let mut draft = doc.clone();
    draft.arrows[0].end = at.offset(35., 130.);
    Fragment::edit(&mut cache, &doc, &draft, camera, id, None).unwrap();
    let mut work = Vec::new();
    // First clear, then against unrelated ink, then against the group's own axis.
    for end in [at.offset(40., 120.), at.offset(20., 350.), at] {
        draft.arrows[0].end = end;
        let mut part = Document::default();
        part.arrows.push(draft.arrows[0].clone());
        let arrow = scene::drag_component(&draft, &part).unwrap();
        scene::SCENE_BUILDS.set(0);
        let fragment = Fragment::edit(&mut cache, &doc, &draft, camera, id, None);
        let builds = scene::SCENE_BUILDS.get();
        work.push((fragment.map(|f| f.scene.len() == arrow.len()), builds));
    }
    assert_eq!(work, [(Some(true), 1), (None, 1), (Some(false), 2)]);
}

#[test]
fn cell_plan_replaces_only_the_affine_clip_between_retained_bands() {
    use crate::canvas::performance::drag_audit::{audit_table, rectangle};
    use scene::SCENE_BUILDS;
    let mut doc = Document::default();
    let behind = rectangle(&doc, World::new(-150., 50.), 40., 30.);
    doc.graphics.push(behind);
    let (table, child, point) = audit_table(&mut doc, World::default());
    doc.graphics
        .iter_mut()
        .find(|g| g.id == table)
        .unwrap()
        .axis_y
        .x += 19.;
    let far = rectangle(&doc, World::new(540., 450.), 40., 30.);
    let outside = far.id;
    doc.graphics.push(far);
    let (mut cache, cold, zoomed) =
        crate::canvas::performance::drag_audit::in_one_canvas_generation(|| {
            // Start with a cached resting scene, as in the actual canvas.
            let mut cache = SceneCache::default();
            cache.render(&doc, &[], &[]);
            SCENE_BUILDS.set(0);
            cache.cell_plan(&doc, child, Camera::default()).unwrap();
            let cold = SCENE_BUILDS.get();
            SCENE_BUILDS.set(0);
            cache
                .cell_plan(
                    &doc,
                    child,
                    Camera {
                        zoom: 3.,
                        ..Default::default()
                    },
                )
                .unwrap();
            (cache, cold, SCENE_BUILDS.get())
        });
    assert_eq!(
        (cold, zoomed),
        (0, 0),
        "setting up a cell reuses the base scene"
    );
    let plan = cache.cell_plan(&doc, child, Camera::default()).unwrap();
    for dx in [10., 55., 250., -8.] {
        let mut draft = doc.clone();
        draft.translate(&[child], dx, 2.);
        let fragment = plan.at(&doc, &draft).expect("cell edit");
        assert!(matches!(&*fragment.scene, [Primitive::Clip { .. }]));
        let mut assembled = fragment.remainder.scene.to_vec();
        assembled.extend_from_slice(&fragment.scene);
        assembled.extend_from_slice(&fragment.after.as_ref().unwrap().scene);
        let full = scene::primitives(&draft);
        assert_eq!(assembled, full, "cell at {dx}");
    }
    for id in [outside, table] {
        let mut draft = doc.clone();
        draft.translate(&[id], 3., 8.);
        assert!(
            plan.at(&doc, &draft).is_none(),
            "changed stationary object {id}"
        );
    }
    let overlap = rectangle(&doc, point, 40., 28.);
    doc.graphics.push(overlap);
    assert!(cache.cell_plan(&doc, child, Camera::default()).is_none());
}

fn linked_mo_behind_source() -> Document {
    let doc = crate::canvas::performance::placed_figures();
    let id = doc
        .graphics
        .iter()
        .find(|g| g.mo.as_ref().is_some_and(|mo| mo.linked))
        .unwrap()
        .id;
    let mut ids = doc.models[0].linked_atoms.clone();
    ids.push(id);
    let mut doc = reshiki::editing::drag_selection(&doc, &ids).unwrap();
    doc.models[0].display = reshiki::models3d::Display::TwoD;
    doc.graphics[0].layer = -1;
    doc
}

#[test]
fn source_edit_plan_paints_the_full_svg_at_a_clear_position() {
    let doc = linked_mo_behind_source();
    let id = doc.models[0].linked_atoms[0];
    let plan = EditPlan::new(&doc, id).unwrap();
    let mut draft = doc.clone();
    draft.atom_mut(id).unwrap().position.x += 9.;
    let fragment = plan
        .at(&doc, &draft, Camera::default())
        .expect("clear linked source");
    let mut assembled = fragment.remainder.scene.to_vec();
    assembled.extend_from_slice(&fragment.scene);
    assert!(
        scene::svg_of(&draft, assembled, None)
            == scene::svg_of(&draft, scene::primitives(&draft), None)
    );
}

#[test]
fn a_source_atom_crossing_a_wedge_invalidates_the_retained_pictures() {
    use reshiki::models3d::surface::draw::figure_ready;
    let mut doc = linked_mo_behind_source();
    // Reduce the ester carbonyl to a tetrahedral carbon with three distinct
    // drawn substituents and one implicit hydrogen. Atom 1 is its wedge.
    let bond = doc.bonds.iter_mut().find(|b| b.a == 1 && b.b == 2).unwrap();
    bond.reverse();
    bond.display = "wedge".into();
    doc.bonds
        .iter_mut()
        .find(|b| b.a == 2 && b.b == 3)
        .unwrap()
        .order = 1;
    for (id, x, y) in [(2, 0., 0.), (1, 0., -32.), (3, -26., 18.), (4, 26., 18.)] {
        doc.atom_mut(id).unwrap().position = World::new(x, y);
    }
    let baseline = reshiki::science::baseline(&doc, &doc.models[0].linked_atoms);
    doc.science.attachments[0].baseline = baseline;
    let picture = doc.graphics[0].mo_picture_models(&doc).next().unwrap();
    assert!(figure_ready(&doc, &picture));
    let plan = EditPlan::new(&doc, 3).unwrap();
    let mut draft = doc.clone();
    draft.atom_mut(3).unwrap().position.x -= 2.;
    assert!(plan.at(&doc, &draft, Camera::default()).is_some());
    draft.atom_mut(3).unwrap().position = World::new(47., 18.);
    assert!(
        !figure_ready(&draft, &picture),
        "wedge has changed handedness"
    );
    assert!(plan.at(&doc, &draft, Camera::default()).is_none());
}

fn assembled(fragment: &Fragment) -> Vec<Primitive> {
    let mut assembled = fragment.remainder.scene.to_vec();
    assembled.extend_from_slice(&fragment.scene);
    assembled
}

/// Pixels of `ink` that differ from `reference` over the reference's bounds.
/// A split paints the same disjoint ink in other batches: a part's bonds
/// leave a path they shared with other molecules of their color.
fn differing_pixels(ink: &[Primitive], reference: &[Primitive]) -> usize {
    let (lo, hi) = scene::bounds(reference);
    let pixels = |ink: &[Primitive]| {
        let tree = reshiki::export::parse_svg(scene::svg_part(ink, lo, hi)).unwrap();
        let size = tree.size().to_int_size();
        let mut image = resvg::tiny_skia::Pixmap::new(size.width(), size.height()).unwrap();
        resvg::render(&tree, Default::default(), &mut image.as_mut());
        image
    };
    let (ink, reference) = (pixels(ink), pixels(reference));
    ink.pixels()
        .iter()
        .zip(reference.pixels())
        .filter(|(a, b)| a != b)
        .count()
}

#[test]
fn source_atom_plan_reuses_the_resting_scene_with_full_redraw_parity() {
    let doc = crate::canvas::performance::placed_figures();
    let resting: Rc<[Primitive]> = scene::primitives(&doc).into();
    let camera = Camera::default();
    // Atom 1 is the audit's linked MO source. Other molecules share its bond
    // color, so its bonds come out of shared resting paths. The reactant
    // sources a linked energy profile.
    for id in [1, doc.reactions[0].reactants[0].atoms[0]] {
        let painted = EditPlan::new(&doc, id).expect("linked source edit");
        let mut reads = 0;
        let plan = EditPlan::with_resting(&doc, id, || {
            reads += 1;
            resting.clone()
        })
        .expect("linked source edit");
        assert!(!painted.retained);
        assert!(plan.retained || id != 1, "the audit's source atom");
        assert_eq!(reads, 1);
        for dx in [1., 12., -18.] {
            let mut draft = doc.clone();
            draft.atom_mut(id).unwrap().position.x += dx;
            let (Some(fragment), Some(reference)) = (
                plan.at(&doc, &draft, camera),
                painted.at(&doc, &draft, camera),
            ) else {
                panic!("atom {id} at {dx}: both plans split the same move");
            };
            assert!(
                scene::svg_of(&draft, fragment.remainder.scene.to_vec(), None)
                    == scene::svg_of(&draft, reference.remainder.scene.to_vec(), None),
                "atom {id} at {dx}: retained and painted stationary bands"
            );
            assert_eq!(
                differing_pixels(&assembled(&fragment), &scene::primitives(&draft)),
                0,
                "atom {id} at {dx}: full redraw"
            );
        }
        // Freshness and ordinary edits still refuse the retained band.
        let mut draft = doc.clone();
        draft.atom_mut(id).unwrap().element = "Xe".into();
        assert!(plan.at(&doc, &draft, camera).is_none());
    }
}

#[test]
fn resting_scene_is_used_only_when_the_part_was_found_clear_of_the_rest() {
    use crate::canvas::performance::drag_audit::rectangle;
    let doc = crate::canvas::performance::placed_figures();
    let id = 1;
    // A scene that lacks the part cannot yield the stationary band.
    let plan = EditPlan::with_resting(&doc, id, || Rc::from(Vec::new())).unwrap();
    assert!(!plan.retained);
    // Ink covering the resting atom can interact with it in the resting scene.
    let mut covered = doc.clone();
    covered
        .graphics
        .push(rectangle(&doc, doc.atom(id).unwrap().position, 40., 28.));
    let resting: Rc<[Primitive]> = scene::primitives(&covered).into();
    if let Some(plan) = EditPlan::with_resting(&covered, id, || resting.clone()) {
        assert!(!plan.retained);
    }
}

#[test]
fn a_skipped_plan_does_not_read_the_resting_scene() {
    let mut doc = Document::default();
    let atom = doc.add_atom("C", World::default());
    doc.add_atom("O", World::new(200., 0.));
    // A plain atom move already has its molecular component cache.
    assert!(EditPlan::with_resting(&doc, atom, || unreachable!()).is_none());
}

/// The resting scene shows where automatic hydrogens went with the part in
/// place. A free O pushes the NH₂'s H₂ above the N; once the O moves away,
/// the full redraw returns it to the left.
#[test]
fn resting_scene_is_declined_where_the_part_pushed_stationary_hydrogens() {
    for (x, retained) in [(-35., false), (-300., true)] {
        let mut doc = Document::default();
        let n = doc.add_atom("N", World::new(0., 0.));
        let c = doc.add_atom("C", World::new(60., 0.));
        doc.add_bond(n, c, 1, "plain");
        doc.atom_mut(n).unwrap().label_h = 2;
        let o = doc.add_atom("O", World::new(x, 0.));
        // A logical group makes the lone O's own edit plan admissible.
        doc.group_selection(&[n, c, o]).unwrap();
        let resting: Rc<[Primitive]> = scene::primitives(&doc).into();
        let plan = EditPlan::with_resting(&doc, o, || resting.clone()).expect("grouped atom edit");
        assert_eq!(plan.retained, retained, "O at {x}");
        let mut draft = doc.clone();
        draft.atom_mut(o).unwrap().position = World::new(-400., 0.);
        let fragment = plan
            .at(&doc, &draft, Camera::default())
            .expect("O clear of the NH₂");
        assert_eq!(
            differing_pixels(&assembled(&fragment), &scene::primitives(&draft)),
            0,
            "O from {x}: full redraw"
        );
    }
}
