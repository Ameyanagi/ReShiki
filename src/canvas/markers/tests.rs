use super::*;

#[test]
fn single_hover_matches_full_markers_for_visible_and_hidden_atoms() {
    use reshiki::models3d::Display;
    for display in [Display::Both, Display::ThreeD] {
        let (mut doc, _, other) = crate::canvas::tilt::shown(display);
        doc.contract(&other, "CN", "NC").unwrap();
        for id in doc.all_ids().into_iter().chain([u64::MAX]) {
            assert_eq!(
                Markers::hover(&doc, &[id]),
                Markers::build(&doc, &[id], false, &[])
            );
        }
    }
}

#[test]
fn indexed_markers_preserve_document_and_selection_order_and_abbreviation_visibility() {
    let doc: Document = serde_json::from_str(include_str!(
        "../../../assets/examples/shortcut-examples.rsk"
    ))
    .unwrap();
    let all = doc.all_ids();
    for ids in [
        all.clone(),
        all.iter().step_by(3).copied().collect(),
        vec![],
        vec![all[0], all[0], u64::MAX],
    ] {
        let markers = Markers::new(&doc, &ids);
        let bonds = doc
            .bonds
            .iter()
            .filter(|bond| doc.bond_visible(bond.a, bond.b))
            .filter(|bond| ids.contains(&bond.a) && ids.contains(&bond.b))
            .filter_map(|bond| doc.atom(bond.a).zip(doc.atom(bond.b)))
            .map(|(a, b)| (a.position, b.position))
            .collect::<Vec<_>>();
        let atoms = ids
            .iter()
            .filter_map(|id| doc.atom(*id).filter(|atom| doc.atom_visible(atom.id)))
            .map(|atom| atom.position)
            .collect::<Vec<_>>();
        let grouped = doc.outer_selected_groups(&ids);
        let captions = doc
            .annotations
            .iter()
            .filter(|caption| {
                ids.contains(&caption.id)
                    && !doc.groups.iter().any(|group| {
                        grouped.contains(&group.id) && group.members.contains(&caption.id)
                    })
            })
            .map(|caption| CaptionOutline::Box(caption.id, caption.corners()))
            .collect::<Vec<_>>();
        assert_eq!(markers.bonds, bonds);
        assert_eq!(
            markers
                .atoms
                .iter()
                .map(|(_, atom)| *atom)
                .collect::<Vec<_>>(),
            atoms
        );
        assert_eq!(markers.captions, captions);
    }
}

#[test]
fn two_sided_group_bond_markers_meet_the_visible_label() {
    let mut doc = Document::default();
    let atoms: Vec<_> = (0..4)
        .map(|i| doc.add_atom("C", reshiki::document::Point::new(i as f32 * 42., 0.)))
        .collect();
    for pair in atoms.windows(2) {
        doc.add_bond(pair[0], pair[1], 1, "plain");
    }
    doc.contract(&atoms[1..3], "Link", "").unwrap();
    let markers = Markers::new(&doc, &doc.all_ids());
    assert_eq!(
        markers.bonds,
        vec![
            (World::new(0., 0.), World::new(42., 0.)),
            (World::new(42., 0.), World::new(126., 0.)),
        ]
    );
    assert!(!markers.atoms.iter().any(|(id, _)| *id == atoms[2]));
}

fn cell_caption() -> Document {
    let mut doc = Document::default();
    let mut table = reshiki::graphics::table::editor::dragged(
        100,
        World::new(30., 20.),
        World::new(630., 420.),
        [2, 3],
        1.2,
    )
    .unwrap();
    let frame = table.table.as_ref().unwrap().cells[0]
        .frame(&table)
        .unwrap();
    table.table.as_mut().unwrap().cells[0].members.push(1);
    doc.annotations.push(reshiki::document::Annotation {
        background: None,
        id: 1,
        position: frame.point(World::new(0.05, 0.08)),
        text: "Reaction conditions and solvent".into(),
        format: Default::default(),
        angle: 0.,
    });
    doc.graphics.push(table);
    doc.validate().unwrap();
    doc
}

fn polygon_bounds(points: &[World]) -> (World, World) {
    let first = points[0];
    points.iter().fold((first, first), |(lo, hi), p| {
        (
            World::new(lo.x.min(p.x), lo.y.min(p.y)),
            World::new(hi.x.max(p.x), hi.y.max(p.y)),
        )
    })
}

#[test]
fn wrapped_cell_caption_markers_and_cached_handles_follow_the_painted_layout() {
    use crate::canvas::{Handle, SelectionBox, cache::SceneCache, selection::FRAME_PADDING_PX};
    use reshiki::scene::{self, Primitive};
    let doc = cell_caption();
    let before = doc.file_json().unwrap();
    let a = &doc.annotations[0];
    let g = &doc.graphics[0];
    let frame = g.table.as_ref().unwrap().cells[0].frame(g).unwrap();
    let layout = scene::table_annotation_layout(a, frame);
    assert!(layout.height > a.size().1 * 2.);
    assert!(layout.width < a.size().0);
    let cells = scene::table::Layout::selected_annotations(&doc, |id| id == a.id).unwrap();
    let polygon = cells.annotation_polygon(a).unwrap();
    let expected = polygon_bounds(&polygon);
    assert!(expected.0.distance(a.position) < 0.001);
    assert!(
        expected
            .1
            .distance(a.position.offset(layout.width, layout.height))
            < 0.001
    );
    assert_eq!(scene::selection_bounds(&doc, &[a.id]), Some(expected));
    let markers = Markers::new(&doc, &[a.id]);
    assert_eq!(markers.captions, [CaptionOutline::Cell(a.id, polygon)]);

    let camera = Camera::default();
    let bounds = Rectangle::with_size(Size::new(1000., 800.));
    let selection = SelectionBox::new(&doc, &[a.id], camera, bounds).unwrap();
    let right = camera.screen(
        World::new(expected.1.x, (expected.0.y + expected.1.y) / 2.),
        bounds,
    ) + iced::Vector::new(FRAME_PADDING_PX, 0.);
    assert_eq!(selection.hit(right), Some(Handle::Edge(1)));
    let raw = a.bounds();
    let old_right = camera.screen(World::new(raw.1.x, (raw.0.y + raw.1.y) / 2.), bounds)
        + iced::Vector::new(FRAME_PADDING_PX, 0.);
    assert_eq!(selection.hit(old_right), None);
    assert_eq!(
        selection.pivot,
        reshiki::editing::rotation_center(&doc, &[a.id]).unwrap()
    );
    let mut cache = SceneCache::default();
    let (cached_markers, drawing) = cache.render(&doc, &[a.id], &[]);
    assert_eq!(*cached_markers, markers);
    assert_eq!(
        cache
            .selection(&doc, &[a.id], camera, bounds)
            .unwrap()
            .drawn_edge_centers(),
        selection.drawn_edge_centers()
    );
    let Primitive::Clip { primitives, .. } = &drawing[0] else {
        panic!("Cell scene")
    };
    let rows: Vec<_> = primitives
        .iter()
        .filter_map(|p| match p {
            Primitive::Text { position, .. } => Some(position.y),
            _ => None,
        })
        .collect();
    assert!(rows.iter().any(|y| *y > a.position.y + a.size().1));
    assert_eq!(doc.file_json().unwrap(), before);
}

#[test]
fn turned_cell_caption_outlines_clip_the_same_glyph_layout_without_changing_ordinary_text() {
    use reshiki::scene::{self, Primitive};
    let mut doc = cell_caption();
    doc.graphics[0].axis_y = World::new(100., 400.);
    let frame = doc.graphics[0].table.as_ref().unwrap().cells[0]
        .frame(&doc.graphics[0])
        .unwrap();
    doc.annotations[0].position = frame.point(World::new(0.05, 0.05));
    doc.annotations[0].angle = 25.;
    let a = &doc.annotations[0];
    let source = a.clone();
    let layout = scene::table_annotation_layout(a, frame);
    let pivot = a.position.offset(layout.width / 2., layout.height / 2.);
    let corners = [
        a.position,
        a.position.offset(layout.width, 0.),
        a.position.offset(layout.width, layout.height),
        a.position.offset(0., layout.height),
    ]
    .map(|p| p.turned(pivot, a.angle));
    assert!(corners.iter().any(|p| !frame.contains(*p)));
    let cells = scene::table::Layout::new(&doc);
    let expected = cells.polygon(a.id, &corners);
    assert!(
        expected.len() >= 3
            && expected.iter().all(|p| {
                let p = frame.local(*p).unwrap();
                (-0.0001..=1.0001).contains(&p.x) && (-0.0001..=1.0001).contains(&p.y)
            })
    );
    assert_eq!(cells.annotation_polygon(a), Some(expected.clone()));
    assert_eq!(
        Markers::new(&doc, &[a.id]).captions,
        [CaptionOutline::Cell(a.id, expected.clone())]
    );
    assert_eq!(
        scene::selection_bounds(&doc, &[a.id]),
        Some(polygon_bounds(&expected))
    );
    let drawing = scene::primitives(&doc);
    let Primitive::Clip { primitives, .. } = &drawing[0] else {
        panic!("Cell scene")
    };
    let (painted_pivot, painted_angle, runs) = primitives
        .iter()
        .find_map(|p| match p {
            Primitive::Rotated {
                pivot,
                angle,
                primitives,
            } => Some((*pivot, *angle, primitives)),
            _ => None,
        })
        .unwrap();
    assert_eq!((painted_pivot, painted_angle), (pivot, a.angle));
    let mut visible = 0;
    let mut partially_clipped = false;
    let extent = polygon_bounds(&expected);
    for run in runs {
        if let Primitive::Text {
            position,
            text,
            size,
            style,
            ..
        } = run
        {
            for (lo, hi) in reshiki::style::text_ink_boxes(text, *size, style) {
                let quad = [lo, World::new(hi.x, lo.y), hi, World::new(lo.x, hi.y)]
                    .map(|p| position.offset(p.x, p.y).turned(pivot, a.angle));
                let clipped = cells.polygon(a.id, &quad);
                if !clipped.is_empty() {
                    visible += 1;
                    partially_clipped |= quad.iter().any(|p| !frame.contains(*p));
                    assert!(clipped.iter().all(|p| p.x >= extent.0.x - 0.001
                        && p.x <= extent.1.x + 0.001
                        && p.y >= extent.0.y - 0.001
                        && p.y <= extent.1.y + 0.001));
                }
            }
        }
    }
    assert!(visible > 0 && partially_clipped);
    assert_eq!(doc.annotations[0], source);

    let mut hidden = doc.clone();
    hidden.annotations[0].position = World::new(5000., -3000.);
    let before = hidden.file_json().unwrap();
    assert!(Markers::new(&hidden, &[1]).captions.is_empty());
    assert_eq!(scene::selection_bounds(&hidden, &[1]), None);
    assert_eq!(hidden.file_json().unwrap(), before);

    // Releasing ownership restores the exact independent caption box and size.
    doc.graphics[0].table.as_mut().unwrap().cells[0]
        .members
        .clear();
    assert!(scene::table::Layout::selected_annotations(&doc, |_| true).is_none());
    assert_eq!(
        Markers::new(&doc, &[1]).captions,
        [CaptionOutline::Box(source.id, source.corners())]
    );
    assert_eq!(scene::selection_bounds(&doc, &[1]), Some(source.bounds()));
    assert_eq!(doc.annotations[0], source);
}

#[test]
fn selection_halo_uses_atom_centers_when_only_the_offset_rail_is_visible() {
    use reshiki::scene::{self, Primitive};

    reshiki::style::add_font(
        include_bytes!("../../../crates/model/fonts/LiberationSans-Regular.ttf").to_vec(),
    )
    .unwrap();
    let mut doc = Document::default();
    doc.drawing_style.font_family = "Liberation Sans".into();
    // Match the 45-degree crowded N=N in the scene regression.
    let component = doc.drawing_style.bond_length_world * 0.75 * std::f32::consts::FRAC_1_SQRT_2;
    let first = World::default();
    let last = World::new(component, component);
    let a = doc.add_atom("N", first);
    let b = doc.add_atom("N", last);
    doc.add_bond(a, b, 2, "plain");
    doc.bonds[0].double_position = reshiki::bonds::DoublePosition::Right;

    let rails: Vec<_> = scene::primitives(&doc)
        .into_iter()
        .filter_map(|part| match part {
            Primitive::Line(start, end, _) => Some((start, end)),
            _ => None,
        })
        .collect();
    let [(start, end)] = rails.as_slice() else {
        panic!("Expected only the offset stroke, got {rails:?}");
    };
    assert!(start.y > start.x && end.y > end.x);
    assert_eq!(Markers::new(&doc, &[a, b]).bonds, [(first, last)]);
}

#[test]
fn artwork_outlines_measure_only_selected_arrows_and_graphics() {
    use reshiki::{
        arrows::{ArrowStyle, Preset},
        document::Arrow,
        graphics::{Graphic, GraphicKind},
    };
    let mut doc = Document::default();
    doc.arrows.push(Arrow::new(
        1,
        World::new(0., 0.),
        World::new(90., 30.),
        Preset::Curved,
        ArrowStyle::preset(Preset::Curved),
    ));
    doc.arrows.push(Arrow::new(
        2,
        World::new(20., 15.),
        World::new(70., 15.),
        Preset::Forward,
        ArrowStyle::default(),
    ));
    doc.graphics.push(Graphic::dragged(
        3,
        GraphicKind::Ellipse,
        World::new(30., 0.),
        World::new(70., 40.),
        Default::default(),
        Default::default(),
        false,
    ));
    let selected = Markers::object_outlines(&doc, &[1, 3]);
    assert_eq!(
        selected.artwork,
        [doc.arrows[0].bounds(), doc.graphics[0].bounds()]
    );
    assert!(!Markers::object_outlines(&doc, &[99]).has_object_outlines());
    assert!(!Markers::object_outlines(&doc, &[1]).has_object_outlines());
    assert!(!Markers::object_outlines(&doc, &[3]).has_object_outlines());

    let mut separate = doc.graphics[0].clone();
    separate.id = 4;
    separate.origin.x += 170.;
    let separate_bounds = separate.bounds();
    doc.graphics.push(separate);
    for (id, members) in [(5, vec![1, 2]), (6, vec![1, 2, 3])] {
        doc.groups.push(reshiki::grouping::Group {
            id,
            members,
            integral: false,
            layout: None,
        });
    }
    let outer = reshiki::scene::selection_bounds(&doc, &[1, 2, 3]).unwrap();
    assert!(!Markers::object_outlines(&doc, &[1, 2, 3]).has_object_outlines());
    assert_eq!(
        Markers::object_outlines(&doc, &[1, 2, 3, 4]).artwork,
        [separate_bounds, outer],
    );
    let inner = reshiki::scene::selection_bounds(&doc, &[1, 2]).unwrap();
    assert_eq!(
        Markers::object_outlines(&doc, &[1, 2, 4]).artwork,
        [separate_bounds, inner],
    );
}

#[test]
fn review_grouped_figures_have_one_outline_each() {
    let mut doc = crate::canvas::placed_figures();
    let other = doc.add_atom("C", World::new(100., 100.));
    for graphic in doc
        .graphics
        .iter()
        .filter(|g| g.ir.is_some() || g.uv.is_some() || g.energy_profile.is_some())
    {
        let mut ids = doc.expand_groups(&[graphic.id]);
        assert!(Markers::new(&doc, &ids).captions.is_empty());
        assert!(!Markers::object_outlines(&doc, &ids).has_object_outlines());
        let expected = reshiki::scene::selection_bounds(&doc, &ids).unwrap();
        ids.push(other);
        assert_eq!(
            Markers::object_outlines(&doc, &ids).artwork,
            [expected],
            "figure {}",
            graphic.id
        );
    }
}

#[test]
fn a_group_outline_includes_its_3d_only_model_and_caption() {
    use reshiki::{document::Annotation, grouping::Group, models3d};
    let (mut doc, molecule, _) = crate::canvas::tilt::shown(models3d::Display::ThreeD);
    let caption = Annotation {
        background: None,
        id: doc.next_id(),
        position: World::new(100., 65.),
        text: "3D structure".into(),
        format: Default::default(),
        angle: 0.,
    };
    let ids = [molecule[0], molecule[1], caption.id];
    let mut corners = models3d::frame_corners(&doc, &doc.models[0])
        .unwrap()
        .to_vec();
    corners.extend(caption.corners());
    doc.annotations.push(caption);
    doc.groups.push(Group {
        id: doc.next_id(),
        members: ids.to_vec(),
        integral: false,
        layout: None,
    });

    let other = doc.add_atom("C", World::new(180., 0.));
    let [a, b, caption] = ids;
    assert_eq!(
        Markers::object_outlines(&doc, &[a, b, caption, other]).artwork,
        [polygon_bounds(&corners)]
    );
}

#[test]
fn the_key_object_split_its_own_bonds_and_atom_ids_out_of_the_selection() {
    let mut doc = Document::default();
    let atoms: Vec<_> = (0..3)
        .map(|i| doc.add_atom("C", reshiki::document::Point::new(i as f32 * 42., 0.)))
        .collect();
    for pair in atoms.windows(2) {
        doc.add_bond(pair[0], pair[1], 1, "plain");
    }
    let ids = doc.all_ids();
    let key = [atoms[0], atoms[1]];

    let plain = Markers::new(&doc, &ids);
    assert_eq!(plain.key_bonds, []);
    assert!(plain.key.is_empty());

    let markers = Markers::with_key(&doc, &ids, &key);
    assert_eq!(markers.bonds, [(World::new(42., 0.), World::new(84., 0.))]);
    assert_eq!(
        markers.key_bonds,
        [(World::new(0., 0.), World::new(42., 0.))]
    );
    assert_eq!(markers.atoms.len(), plain.atoms.len());
    assert!(markers.key.contains(&atoms[0]) && markers.key.contains(&atoms[1]));

    // Key ids outside the selection never mark anything.
    let outside = Markers::with_key(&doc, &ids, &[u64::MAX]);
    assert_eq!(outside.bonds, plain.bonds);
    assert!(outside.key_bonds.is_empty());
    assert!(outside.key.is_empty());
}

#[test]
fn a_graphic_key_object_gets_key_artwork_and_leaves_the_teal_outline() {
    use reshiki::{
        arrows::{ArrowStyle, Preset},
        document::Arrow,
        graphics::{Graphic, GraphicKind},
    };
    let mut doc = Document::default();
    doc.arrows.push(Arrow::new(
        1,
        World::new(0., 0.),
        World::new(90., 30.),
        Preset::Curved,
        ArrowStyle::default(),
    ));
    doc.graphics.push(Graphic::dragged(
        3,
        GraphicKind::Rectangle,
        World::new(-20., -20.),
        World::new(60., 40.),
        Default::default(),
        Default::default(),
        false,
    ));
    let ids = [1, 3];
    let plain = Markers::object_outlines(&doc, &ids);
    assert_eq!(
        plain.artwork,
        [doc.arrows[0].bounds(), doc.graphics[0].bounds()]
    );

    // The key graphic's extents carry the key treatment, and the teal object
    // outline skips it so only the key's own artwork remains outlined.
    let keyed = Markers::with_key(&doc, &ids, &[3]);
    assert_eq!(keyed.key_artwork, [doc.graphics[0].bounds()]);
    let outlines = Markers::object_outlines_with_key(&doc, &ids, &[3]);
    assert_eq!(outlines.artwork, [doc.arrows[0].bounds()]);

    // An arrow key works the same way.
    let keyed = Markers::with_key(&doc, &ids, &[1]);
    assert_eq!(keyed.key_artwork, [doc.arrows[0].bounds()]);
    let outlines = Markers::object_outlines_with_key(&doc, &ids, &[1]);
    assert_eq!(outlines.artwork, [doc.graphics[0].bounds()]);

    // A chemical key leaves the artwork outlines untouched: groups keep their
    // existing behavior.
    let outlines = Markers::object_outlines_with_key(&doc, &ids, &[99]);
    assert_eq!(outlines.artwork, plain.artwork);
    let keyed = Markers::with_key(&doc, &ids, &[99]);
    assert!(keyed.key_artwork.is_empty());
}

#[test]
fn a_graphics_only_selection_with_a_key_paints_the_key_treatment() {
    use reshiki::{
        arrows::{ArrowStyle, Preset},
        document::Arrow,
        graphics::{Graphic, GraphicKind},
    };
    let mut doc = Document::default();
    doc.arrows.push(Arrow::new(
        1,
        World::new(0., 0.),
        World::new(90., 30.),
        Preset::Curved,
        ArrowStyle::default(),
    ));
    doc.graphics.push(Graphic::dragged(
        3,
        GraphicKind::Rectangle,
        World::new(-20., -20.),
        World::new(60., 40.),
        Default::default(),
        Default::default(),
        false,
    ));
    let ids = [1, 3];

    // A graphics-only selection has no atom markers, bonds or captions, so
    // draw_selection would skip these markers entirely: the key graphic would
    // render as de-selected. Key artwork alone must count as selection ink.
    let keyed = Markers::with_key(&doc, &ids, &[3]);
    assert!(keyed.atoms.is_empty());
    assert!(keyed.bonds.is_empty());
    assert!(keyed.captions.is_empty());
    assert!(keyed.artwork.is_empty());
    assert!(keyed.key.contains(&3));
    assert_eq!(keyed.key_artwork, [doc.graphics[0].bounds()]);
    assert!(keyed.has_selection_ink());

    // An arrow key paints the same way.
    let keyed = Markers::with_key(&doc, &ids, &[1]);
    assert_eq!(keyed.key_artwork, [doc.arrows[0].bounds()]);
    assert!(keyed.has_selection_ink());

    // Without a designation there is no key artwork, and the atom-free
    // markers paint nothing: the teal object_outlines layer stays in charge.
    let plain = Markers::with_key(&doc, &ids, &[]);
    assert!(!plain.has_selection_ink());

    // The non-key graphic keeps its teal outline; the key graphic's is
    // skipped so purple and teal never double-draw under each other.
    let outlines = Markers::object_outlines_with_key(&doc, &ids, &[3]);
    assert_eq!(outlines.artwork, [doc.arrows[0].bounds()]);
    let outlines = Markers::object_outlines_with_key(&doc, &ids, &[1]);
    assert_eq!(outlines.artwork, [doc.graphics[0].bounds()]);
}

#[test]
fn a_standalone_text_key_anchors_the_badge_on_its_caption_extents() {
    use reshiki::document::Annotation;
    let mut doc = Document::default();
    let atom = doc.add_atom("C", World::new(0., 0.));
    doc.annotations.push(Annotation {
        background: None,
        id: doc.next_id(),
        position: World::new(120., 60.),
        text: "align here".into(),
        format: Default::default(),
        angle: 0.,
    });
    let text = doc.annotations[0].id;
    let ids = doc.all_ids();
    let camera = Camera::default();
    let bounds = Rectangle::with_size(Size::new(1000., 800.));
    let screen_corners: [Point; 4] = doc.annotations[0]
        .corners()
        .map(|p| camera.screen(p, bounds));
    let text_extent =
        screen_corners
            .iter()
            .fold((screen_corners[0], screen_corners[0]), |(lo, hi), p| {
                (
                    Point::new(lo.x.min(p.x), lo.y.min(p.y)),
                    Point::new(hi.x.max(p.x), hi.y.max(p.y)),
                )
            });

    // The keyed text keeps its annotation id on the outline, so the draw
    // loop strokes it in KEY instead of the teal OUTLINE.
    let keyed = Markers::with_key(&doc, &ids, &[text]);
    assert_eq!(
        keyed.captions,
        [CaptionOutline::Box(text, doc.annotations[0].corners())]
    );

    // The badge measures the keyed text: a text-only key has no atom markers
    // or artwork, so the caption extents must anchor the badge on their own.
    let text_only = Markers::with_key(&doc, &[text], &[text]);
    assert!(text_only.atoms.is_empty());
    assert!(text_only.key_artwork.is_empty());
    assert_eq!(text_only.key_bounds(camera, bounds), Some(text_extent));

    // A mixed key folds the text extents in with the atom's.
    let both = Markers::with_key(&doc, &ids, &[atom, text]);
    let atom_screen = camera.screen(World::new(0., 0.), bounds);
    let expected = (
        Point::new(
            text_extent.0.x.min(atom_screen.x),
            text_extent.0.y.min(atom_screen.y),
        ),
        Point::new(
            text_extent.1.x.max(atom_screen.x),
            text_extent.1.y.max(atom_screen.y),
        ),
    );
    assert_eq!(both.key_bounds(camera, bounds), Some(expected));

    // An unkeyed caption never anchors the badge: an atom-only key stays on
    // the atom even though the text outline is selected.
    let atom_key = Markers::with_key(&doc, &ids, &[atom]);
    assert_eq!(
        atom_key.key_bounds(camera, bounds),
        Some((atom_screen, atom_screen))
    );
}
