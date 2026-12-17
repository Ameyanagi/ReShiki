//! Bound selection invariants and capture exact arrangement outputs before edits.
use super::*;
use crate::{
    atom_labels::{Number, number_style},
    document::{Annotation, Arrow},
    graphics::{BracketSides, Graphic, GraphicKind, GraphicStyle, LinePattern},
    grouping::Group,
    palette::Color,
};

fn geometry() -> Document {
    let mut doc = Document::default();
    for (x, y) in [(0., 0.), (100., 80.), (240., -40.)] {
        let a = doc.add_atom("N", Point::new(x, y));
        let b = doc.add_atom("O", Point::new(x + 42., y));
        doc.add_bond(a, b, 1, "bold");
        doc.bonds.last_mut().unwrap().highlight = Some(Color::Custom([190, 230, 240]));
        doc.bonds.last_mut().unwrap().cip_label = Some("E".into());
        doc.bonds.last_mut().unwrap().indicator.show = Some(true);
        let atom = doc.atom_mut(a).unwrap();
        atom.charge = 1;
        atom.isotope = 15;
        atom.explicit_h = 2;
        atom.no_implicit = true;
        atom.display.number = Some(Number {
            text: format!("{a}"),
            offset: Some(Point::new(-18., 24.)),
            style: number_style(),
        });
        atom.display.highlight = Some(Color::Custom([240, 225, 190]));
    }
    doc.annotations.push(Annotation {
        background: None,
        angle: 0.,
        id: doc.next_id(),
        position: Point::new(-20., 90.),
        text: "NH2 · grouped caption".into(),
        format: Default::default(),
    });
    doc.annotations[0].format.style.underline = true;
    doc.arrows.push(Arrow {
        arc: None,
        start_anchor: None,
        end_anchor: None,
        id: doc.next_id(),
        start: Point::new(130., 130.),
        end: Point::new(260., 130.),
        kind: "forward".into(),
        control: Some(Point::new(160., 240.)),
        cubic: None,
        nodes: Vec::new(),
        style: None,
        purpose: Default::default(),
    });
    doc.graphics.push(Graphic::dragged(
        doc.next_id(),
        GraphicKind::Ellipse,
        Point::new(310., -60.),
        Point::new(360., 80.),
        GraphicStyle::default(),
        BracketSides::Both,
        false,
    ));
    doc.validate().unwrap();
    doc
}

fn fixtures() -> Vec<(&'static str, Document)> {
    let plain = geometry();
    let mut nested = plain.clone();
    nested.group_selection(&[1, 7]).unwrap();
    nested.group_selection(&[1, 8]).unwrap();
    nested.validate().unwrap();
    let mut attachments = plain.clone();
    crate::attachments::add(
        &mut attachments,
        &[3, 4],
        crate::attachments::Kind::MultiCenter,
    )
    .unwrap();
    crate::attachments::add(
        &mut attachments,
        &[5, 6],
        crate::attachments::Kind::Variable,
    )
    .unwrap();
    attachments.validate().unwrap();
    // Crossing memberships are invalid to save, but groups/arrange are public
    // operations and have never required a validated Document.
    let mut overlap = plain.clone();
    overlap.groups = vec![
        Group {
            id: 10,
            members: vec![1, 2, 7],
            integral: false,
            layout: None,
        },
        Group {
            id: 11,
            members: vec![2, 7, 8],
            integral: false,
            layout: None,
        },
    ];
    let mut ties = Document::default();
    for (x, y) in [(0., 0.), (0., 0.), (0., 50.), (50., 0.)] {
        ties.add_atom("N", Point::new(x, y));
    }
    let gallery: Document = serde_json::from_str(include_str!(
        "../../../../assets/examples/shortcut-examples.rsk"
    ))
    .unwrap();
    vec![
        ("geometry", plain),
        ("nested", nested),
        ("attachments", attachments),
        ("overlap", overlap),
        ("ties", ties),
        ("gallery", gallery),
    ]
}

fn selections(doc: &Document) -> [Vec<u64>; 7] {
    let all = doc.all_ids();
    let reversed: Vec<_> = all.iter().rev().copied().collect();
    let duplicated: Vec<_> = all.iter().chain(&reversed).copied().collect();
    let dangling: Vec<_> = std::iter::once(u64::MAX)
        .chain(all.iter().copied())
        .collect();
    [
        all,
        reversed,
        duplicated,
        dangling,
        vec![],
        vec![u64::MAX],
        vec![1],
    ]
}

#[test]
fn group_bounds_stay_disjoint_for_selection_edge_cases() {
    for (name, original) in fixtures() {
        for ids in selections(&original) {
            let units = groups(&original, &ids);
            let mut seen = HashSet::new();
            for id in units.iter().flatten() {
                assert!(seen.insert(*id), "{name}: overlapping output units {ids:?}");
            }
            assert_eq!(seen, ids.iter().copied().collect());
            let seeds: Vec<_> = units
                .iter()
                .map(|unit| ids.iter().position(|id| *id == unit[0]).unwrap())
                .collect();
            assert!(
                seeds.windows(2).all(|pair| pair[0] < pair[1]),
                "{name}: seed ordering changed"
            );
            for (unit, extent) in units
                .iter()
                .zip(crate::scene::selections_bounds(&original, &units))
            {
                assert_eq!(
                    extent,
                    crate::scene::selection_bounds(&original, unit),
                    "{name}: {ids:?}"
                );
            }
        }
    }
}

#[test]
fn arrangement_builds_highlight_joins_once_and_keeps_single_unit_measurement() {
    let original = geometry();
    for (ids, expected) in [
        (original.all_ids(), 1),
        (vec![1, 2], 1),
        (vec![], 0),
        (vec![u64::MAX], 0),
    ] {
        let mut doc = original.clone();
        let before = crate::bond_joins::construction_count();
        arrange(&mut doc, &ids, Arrange::AlignLeft);
        assert_eq!(
            crate::bond_joins::construction_count() - before,
            expected,
            "{ids:?}"
        );
    }
}

fn table_arrangement() -> Document {
    use crate::graphics::table::{Border, Cell, Side, Table};
    let mut doc = Document::default();
    let width_pt = crate::style::DEFAULT.points_per_world() * 2.;
    for (x, y, width, height) in [
        (0., 0., 20., 20.),
        (240., 200., 40., 30.),
        (85., 65., 10., 10.),
        // Partly clipped by its cell: raw child bounds must not enlarge the
        // selected table's arrangement reference.
        (135., 80., 15., 10.),
        (80., 60., 60., 40.),
    ] {
        doc.graphics.push(Graphic::dragged(
            doc.next_id(),
            GraphicKind::Rectangle,
            Point::new(x, y),
            Point::new(x + width, y + height),
            GraphicStyle {
                width_pt,
                ..Default::default()
            },
            BracketSides::Both,
            false,
        ));
    }
    let table = &mut doc.graphics[4];
    table.kind = GraphicKind::Table;
    table.table = Some(Box::new(Table {
        cells: (0..2)
            .map(|i| Cell {
                id: i + 1,
                lo: Point::new(i as f32 * 0.5, 0.),
                hi: Point::new((i + 1) as f32 * 0.5, 1.),
                members: vec![u64::from(i) + 3],
                borders: [Side::Left, Side::Top, Side::Bottom, Side::Right]
                    .map(|side| Border {
                        side,
                        width_pt,
                        color: Color::Ink,
                        pattern: LinePattern::Solid,
                    })
                    .to_vec(),
            })
            .collect(),
    }));
    doc.validate().unwrap();
    doc
}

fn arrangement_fixture_ink_bounds(graphic: &Graphic) -> (Point, Point) {
    let Some(table) = &graphic.table else {
        return graphic.bounds();
    };
    // These native bands are flat-ended strokes whose endpoints already
    // include the adjacent border's outer edge. Selection bounds also pad
    // those endpoints; measure their painted rectangles independently.
    let mut points = table
        .cells
        .iter()
        .flat_map(|cell| cell.border_parts(graphic))
        .flat_map(|part| {
            assert!(part.style.flat_caps && !part.filled);
            let [
                crate::graphics::PathCommand::Move(a),
                crate::graphics::PathCommand::Line(b),
            ] = part.commands.as_slice()
            else {
                panic!("fixture borders must be two-point flat strokes");
            };
            let (dx, dy) = (b.x - a.x, b.y - a.y);
            let scale = part.style.width() * 0.5 / dx.hypot(dy);
            let (nx, ny) = (-dy * scale, dx * scale);
            [
                a.offset(nx, ny),
                a.offset(-nx, -ny),
                b.offset(nx, ny),
                b.offset(-nx, -ny),
            ]
        });
    let first = points.next().unwrap();
    points.fold((first, first), |(lo, hi), point| {
        (
            Point::new(lo.x.min(point.x), lo.y.min(point.y)),
            Point::new(hi.x.max(point.x), hi.y.max(point.y)),
        )
    })
}

fn assert_arrangement_gaps(
    doc: &Document,
    ids: &[u64],
    horizontal: bool,
    expected_reference: f32,
    expected_ink: f32,
) {
    let units: Vec<_> = ids.iter().map(|&id| vec![id]).collect();
    let reference: Vec<_> = crate::scene::selections_bounds(doc, &units)
        .into_iter()
        .map(Option::unwrap)
        .collect();
    let ink: Vec<_> = ids
        .iter()
        .map(|id| {
            arrangement_fixture_ink_bounds(doc.graphics.iter().find(|g| g.id == *id).unwrap())
        })
        .collect();
    let coordinate = |p: Point| if horizontal { p.x } else { p.y };
    for (name, bounds, expected) in [
        ("reference", reference, expected_reference),
        ("ink", ink, expected_ink),
    ] {
        let gaps: Vec<_> = bounds
            .windows(2)
            .map(|pair| coordinate(pair[1].0) - coordinate(pair[0].1))
            .collect();
        assert!(
            gaps.iter().all(|gap| (gap - expected).abs() < 1e-4),
            "{name} gaps {gaps:?}, expected {expected}; bounds {bounds:?}"
        );
    }
}

#[test]
fn distribution_counts_a_selected_table_and_its_children_once() {
    let original = table_arrangement();
    for (action, delta, gap) in [
        (Arrange::DistributeHorizontal, Point::new(20., 0.), 78.),
        (Arrange::DistributeVertical, Point::new(0., 30.), 68.),
    ] {
        let mut expected = original.clone();
        for graphic in &mut expected.graphics[2..] {
            graphic.origin = graphic.origin.offset(delta.x, delta.y);
        }
        for ids in [vec![5, 1, 2], vec![3, 4, 5, 1, 2], vec![2, 5, 4, 1, 3, 3]] {
            let mut doc = original.clone();
            arrange(&mut doc, &ids, action);
            // The table and both children move by the same offset exactly
            // once; outer objects, ownership and persisted groups stay put.
            assert_eq!(doc, expected, "{action:?}, {ids:?}");
            assert_arrangement_gaps(&doc, &[1, 5, 2], delta.x != 0., gap - 1., gap);
            doc.validate().unwrap();
        }
    }
}

#[test]
fn distribution_of_table_children_without_the_table_remains_independent() {
    let original = table_arrangement();
    let mut expected = original.clone();
    expected.graphics[3].origin.x = 160.;
    let mut doc = original;
    arrange(&mut doc, &[3, 4, 1, 2], Arrange::DistributeHorizontal);
    assert_eq!(doc, expected);
    assert_arrangement_gaps(&doc, &[1, 3, 4, 2], true, 63., 63.);
    doc.validate().unwrap();
}

#[test]
fn distribution_of_ordinary_graphics_keeps_equal_gaps() {
    let mut original = table_arrangement();
    original
        .graphics
        .retain(|graphic| ![3, 4].contains(&graphic.id));
    let middle = &mut original.graphics[2];
    middle.kind = GraphicKind::Rectangle;
    middle.table = None;
    original.validate().unwrap();
    for (action, delta, gap) in [
        (Arrange::DistributeHorizontal, Point::new(20., 0.), 78.),
        (Arrange::DistributeVertical, Point::new(0., 30.), 68.),
    ] {
        let mut expected = original.clone();
        expected.graphics[2].origin = expected.graphics[2].origin.offset(delta.x, delta.y);
        let mut doc = original.clone();
        arrange(&mut doc, &[2, 5, 1], action);
        assert_eq!(doc, expected, "{action:?}");
        assert_arrangement_gaps(&doc, &[1, 5, 2], delta.x != 0., gap, gap);
        doc.validate().unwrap();
    }
}

#[test]
fn every_arrangement_preserves_explicit_geometry_and_stable_ties() {
    // Rectangles avoid host-font metrics. Their two-world-unit strokes add one
    // unit of padding on every side. The first three form one nested group:
    // A=(-1,-1)..(31,21), B=(-1,39)..(21,61), C=(49,-1)..(61,41),
    // D=(80,94)..(102,106). Horizontal gaps are 5; vertical gaps are 3.
    let mut original = Document::default();
    for (index, (x, y, width, height)) in [
        (0., 0., 10., 10.),
        (20., 10., 10., 10.),
        (10., 0., 10., 5.),
        (0., 40., 20., 20.),
        (50., 0., 10., 40.),
        (81., 95., 20., 10.),
        (200., -100., 30., 50.), // Unselected content must stay unchanged.
    ]
    .into_iter()
    .enumerate()
    {
        let mut graphic = Graphic::dragged(
            index as u64 + 1,
            GraphicKind::Rectangle,
            Point::new(x, y),
            Point::new(x + width, y + height),
            GraphicStyle {
                flat_caps: false,
                width_pt: crate::style::DEFAULT.points_per_world() * 2.,
                stroke: Color::Custom([20 + index as u8, 70, 130]),
                fill: Some(Color::Custom([230, 210, 180 + index as u8])),
                pattern: if index % 2 == 0 {
                    LinePattern::Dashed
                } else {
                    LinePattern::Dotted
                },
                effects: Default::default(),
                corner_pt: None,
            },
            BracketSides::Both,
            false,
        );
        graphic.layer = index as i32 - 3;
        graphic.depth = [index as f32, 3., -2.];
        original.graphics.push(graphic);
    }
    original.groups = vec![
        Group {
            id: 8,
            members: vec![1, 2],
            integral: false,
            layout: None,
        },
        Group {
            id: 9,
            members: vec![3, 2, 1],
            integral: true,
            layout: None,
        },
    ];
    original.validate().unwrap();
    assert_eq!(
        crate::scene::selections_bounds(&original, &[vec![1, 2, 3], vec![4], vec![5], vec![6]]),
        [
            ((-1., -1.), (31., 21.)),
            ((-1., 39.), (21., 61.)),
            ((49., -1.), (61., 41.)),
            ((80., 94.), (102., 106.)),
        ]
        .map(|((x, y), (a, b))| Some((Point::new(x, y), Point::new(a, b))))
    );
    // Expected origins for A's first rectangle, B, C and D. The grouped
    // rectangles retain offsets (20,10) and (10,0) from A's first rectangle.
    let cases = [
        (
            Arrange::AlignLeft,
            [(0., 0.), (0., 40.), (0., 0.), (0., 95.)],
        ),
        (
            Arrange::AlignRight,
            [(71., 0.), (81., 40.), (91., 0.), (81., 95.)],
        ),
        (
            Arrange::AlignTop,
            [(0., 0.), (0., 0.), (50., 0.), (81., 0.)],
        ),
        (
            Arrange::AlignBottom,
            [(0., 85.), (0., 85.), (50., 65.), (81., 95.)],
        ),
        (
            Arrange::AlignHorizontal,
            [(35.5, 0.), (40.5, 40.), (45.5, 0.), (40.5, 95.)],
        ),
        (
            Arrange::AlignVertical,
            [(0., 42.5), (0., 42.5), (50., 32.5), (81., 47.5)],
        ),
        (
            Arrange::DistributeHorizontal,
            [(27., 0.), (0., 40.), (64., 0.), (81., 95.)],
        ),
        (
            Arrange::DistributeVertical,
            [(0., 0.), (0., 70.), (50., 25.), (81., 95.)],
        ),
    ];
    for reversed in [false, true] {
        let ids = if reversed {
            vec![6, 5, 2, 4, 3, 1, 5, u64::MAX]
        } else {
            vec![4, 2, 5, 6, 1, 3, 4, u64::MAX]
        };
        assert_eq!(
            groups(&original, &ids),
            if reversed {
                vec![vec![6], vec![5], vec![2, 1, 3], vec![4], vec![u64::MAX]]
            } else {
                vec![vec![4], vec![2, 1, 3], vec![5], vec![6], vec![u64::MAX]]
            }
        );
        for (action, origins) in cases {
            let origins = match (action, reversed) {
                (Arrange::DistributeHorizontal, true) => {
                    [(0., 0.), (37., 40.), (64., 0.), (81., 95.)]
                }
                (Arrange::DistributeVertical, true) => {
                    [(0., 45.), (0., 70.), (50., 0.), (81., 95.)]
                }
                _ => origins,
            }
            .map(|(x, y)| Point::new(x, y));
            let mut expected = original.clone();
            expected.graphics[0].origin = origins[0];
            expected.graphics[1].origin = origins[0].offset(20., 10.);
            expected.graphics[2].origin = origins[0].offset(10., 0.);
            for (graphic, origin) in expected.graphics[3..6].iter_mut().zip(&origins[1..]) {
                graphic.origin = *origin;
            }
            let mut actual = original.clone();
            arrange(&mut actual, &ids, action);
            assert_eq!(actual, expected, "{action:?}, reversed ties: {reversed}");
        }
    }
    for (action, _) in cases {
        for ids in [
            vec![],
            vec![u64::MAX],
            vec![2, 1, 3],
            vec![2, 1, 3, u64::MAX],
        ] {
            let mut actual = original.clone();
            arrange(&mut actual, &ids, action);
            assert_eq!(
                actual, original,
                "{action:?}: fewer than two measurable units {ids:?}"
            );
        }
    }
}

#[test]
#[ignore = "Baseline/candidate exact-document comparison; requires an artifact directory"]
fn arrangement_matches_captured_baseline() {
    let directory = std::path::PathBuf::from(
        std::env::var("RESHIKI_ARRANGE_OUTPUTS")
            .expect("Set RESHIKI_ARRANGE_OUTPUTS to the baseline artifact directory"),
    );
    let capture = std::env::var("RESHIKI_ARRANGE_CAPTURE_BASELINE").as_deref() == Ok("1");
    let fixtures = fixtures();
    let metadata = serde_json::to_value(&fixtures).unwrap();
    if capture {
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(
            directory.join("fixtures.json"),
            serde_json::to_vec(&metadata).unwrap(),
        )
        .unwrap();
    } else {
        let expected: serde_json::Value =
            serde_json::from_slice(&std::fs::read(directory.join("fixtures.json")).unwrap())
                .unwrap();
        assert_eq!(
            metadata, expected,
            "Arrangement fixtures changed after baseline capture"
        );
    }
    let actions = [
        Arrange::AlignLeft,
        Arrange::AlignRight,
        Arrange::AlignTop,
        Arrange::AlignBottom,
        Arrange::AlignHorizontal,
        Arrange::AlignVertical,
        Arrange::DistributeHorizontal,
        Arrange::DistributeVertical,
    ];
    let mut cases = 0;
    for (name, original) in fixtures {
        for (selection, ids) in selections(&original).into_iter().enumerate() {
            for action in actions {
                let mut actual = original.clone();
                arrange(&mut actual, &ids, action);
                let path = directory.join(format!("{name}_{selection}_{action:?}.json"));
                if capture {
                    std::fs::write(&path, serde_json::to_vec(&actual).unwrap()).unwrap();
                } else {
                    let expected: Document =
                        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
                    assert_eq!(actual, expected, "{name}: {action:?}, {ids:?}");
                }
                cases += 1;
            }
        }
    }
    println!(
        "ARRANGE,{cases},{}",
        if capture { "captured" } else { "matched" }
    );
}

/// Moving every unit in one pass leaves the drawing one translate per unit
/// would, including collapsed groups, centroid attachments, arrow links kept
/// inside a unit or detached across units, and a caption dragged off its arrow.
#[test]
fn units_translated_together_match_one_translate_per_unit() {
    use crate::arrow_anchors::{Anchor, Target};
    let mut linked = geometry();
    linked.groups = vec![Group {
        id: 10,
        members: vec![1, 2, 8],
        integral: false,
        layout: None,
    }];
    let anchor = |target| {
        Some(Anchor {
            target,
            offset: Point::new(4., 6.),
            direction: Point::new(0., 1.),
            gap: 2.,
        })
    };
    linked.arrows[0].start_anchor = anchor(Target::Atom { atom: 1 });
    linked.arrows[0].end_anchor = anchor(Target::Bond {
        a: 3,
        b: 4,
        fraction: 0.5,
    });
    crate::arrow_anchors::reconcile(&mut linked);
    let mut captioned = geometry();
    captioned
        .arrow_labels
        .push(crate::arrow_labels::ArrowLabel {
            arrow: 8,
            annotation: 7,
            side: crate::arrow_labels::Side::Above,
            gap: None,
        });
    let mut cases = fixtures();
    cases.push(("linked", linked));
    cases.push(("captioned", captioned));
    for (name, doc) in cases {
        let all = doc.all_ids();
        let without_arrows: Vec<_> = all
            .iter()
            .copied()
            .filter(|id| doc.arrows.iter().all(|a| a.id != *id))
            .collect();
        for ids in [all, without_arrows] {
            // An arrow's own unit goes first: a later one would first follow
            // a target that had already moved, then detach from it.
            let mut units = groups(&doc, &ids);
            units.sort_by_key(|unit| doc.arrows.iter().all(|a| !unit.contains(&a.id)));
            let moves: Vec<_> = units
                .into_iter()
                .enumerate()
                .map(|(i, unit)| (unit, i as f32 * 7. - 3., i as f32 * -5. + 2.))
                .collect();
            let mut one_by_one = doc.clone();
            for (unit, dx, dy) in &moves {
                one_by_one.translate(unit, *dx, *dy);
            }
            let mut together = doc.clone();
            together.translate_units(&moves);
            assert_eq!(together, one_by_one, "{name}");
            assert_ne!(together, doc, "{name}");
        }
    }
}

/// An arrow outside the selection is not rewritten: aligning objects that
/// already line up leaves the whole drawing as it was, including a bent
/// arrow whose bend is still implied.
#[test]
fn aligning_aligned_objects_leaves_an_unselected_arrow_untouched() {
    let mut doc = Document::default();
    let mut boxes = vec![];
    for y in [0., 120.] {
        let id = doc.next_id();
        doc.graphics.push(Graphic::dragged(
            id,
            GraphicKind::Rectangle,
            Point::new(10., y),
            Point::new(70., y + 40.),
            GraphicStyle::default(),
            BracketSides::Both,
            false,
        ));
        boxes.push(id);
    }
    doc.arrows.push(Arrow {
        arc: None,
        start_anchor: None,
        end_anchor: None,
        id: doc.next_id(),
        start: Point::new(0., 300.),
        end: Point::new(100., 300.),
        kind: "bent".into(),
        control: None,
        cubic: None,
        nodes: Vec::new(),
        style: None,
        purpose: Default::default(),
    });
    doc.validate().unwrap();
    let before = doc.clone();
    arrange(&mut doc, &boxes, Arrange::AlignLeft);
    assert_eq!(doc, before);
    assert_eq!(doc.arrows[0].control, None);
}

/// Condition text keeps its arrow link when both move together, and text
/// moved apart from its arrow is re-measured or released, whichever unit the
/// arrow and the text fall in.
#[test]
fn labelled_arrows_translated_together_match_one_translate_per_unit() {
    let mut doc = Document::default();
    let mut pairs = vec![];
    for row in 0..4 {
        let y = row as f32 * 150.;
        let arrow = doc.next_id();
        doc.arrows.push(Arrow {
            arc: None,
            start_anchor: None,
            end_anchor: None,
            id: arrow,
            start: Point::new(0., y),
            end: Point::new(160., y),
            kind: "forward".into(),
            control: None,
            cubic: None,
            nodes: Vec::new(),
            style: None,
            purpose: Default::default(),
        });
        let caption = doc.next_id();
        doc.annotations.push(Annotation {
            background: None,
            angle: 0.,
            id: caption,
            position: Point::new(60., y - 30.),
            text: "heat".into(),
            format: Default::default(),
        });
        doc.arrow_labels.push(crate::arrow_labels::ArrowLabel {
            arrow,
            annotation: caption,
            side: crate::arrow_labels::Side::Above,
            gap: None,
        });
        pairs.push((arrow, caption));
    }
    doc.validate().unwrap();
    let [(a0, t0), (a1, t1), (a2, t2), (_, t3)] = pairs[..] else {
        unreachable!()
    };
    let moves = vec![
        // Together: the link stays as it is.
        (vec![a0, t0], 30., 5.),
        // Text alone, nudged away: a custom gap.
        (vec![t1], 0., -12.),
        // Arrow and text in different units, the text to the other side.
        (vec![a2], 10., 0.),
        (vec![t2], 10., 70.),
        // Text carried off the end of its arrow: released.
        (vec![t3], 400., 0.),
        (vec![a1], 0., 0.),
    ];
    let mut one_by_one = doc.clone();
    for (unit, dx, dy) in &moves {
        one_by_one.translate(unit, *dx, *dy);
    }
    let mut together = doc.clone();
    together.translate_units(&moves);
    assert_eq!(together, one_by_one);
    assert_eq!(together.arrow_labels.len(), 3);
    assert_eq!(together.arrow_labels[0], doc.arrow_labels[0]);
    assert!(together.arrow_labels.iter().any(|l| l.gap.is_some()));
    assert!(
        together
            .arrow_labels
            .iter()
            .any(|l| l.annotation == t2 && l.side == crate::arrow_labels::Side::Below)
    );
}

/// Selecting every atom of one collapsed group expands that group once, not
/// once per selected atom, and still moves all of it.
#[test]
fn a_fully_selected_collapsed_group_moves_as_one() {
    let mut doc = Document::default();
    let chain: Vec<_> = (0..40)
        .map(|i| doc.add_atom("C", Point::new(i as f32 * 35., (i % 2) as f32 * 20.)))
        .collect();
    for pair in chain.windows(2) {
        doc.add_bond(pair[0], pair[1], 1, "plain");
    }
    doc.contract(&chain[1..], "R", "R").unwrap();
    let lone = doc.add_atom("O", Point::new(-200., 300.));
    for ids in [chain.clone(), vec![chain[5]]] {
        let moves = vec![(ids, 7., -3.), (vec![lone], -2., 4.)];
        let mut one_by_one = doc.clone();
        for (unit, dx, dy) in &moves {
            one_by_one.translate(unit, *dx, *dy);
        }
        let mut together = doc.clone();
        together.translate_units(&moves);
        assert_eq!(together, one_by_one);
        assert_eq!(
            together.atom(chain[39]).unwrap().position,
            doc.atom(chain[39]).unwrap().position.offset(7., -3.)
        );
    }
}

/// Extents along x of the unit `id` belongs to.
fn span(doc: &Document, id: u64) -> (f32, f32) {
    let unit = groups(doc, &doc.all_ids())
        .into_iter()
        .find(|unit| unit.contains(&id))
        .unwrap();
    let (lo, hi) = crate::scene::selection_bounds(doc, &unit).unwrap();
    (lo.x, hi.x)
}

/// Acetic acid (1) + (16) ethanol (5) -> ethyl acetate (8) + (20) water (14),
/// with a caption under each molecule and a condition over the arrow.
fn esterification() -> Document {
    Document::from_json(include_bytes!(
        "../../../../tests/fixtures/esterification-scheme.rsk"
    ))
    .unwrap()
}

/// The captions make the scheme wider than its span, so distributing it
/// overlaps its units. Each `+` is not spaced with them: it stays between
/// the two molecules it separates, which move apart to clear it.
#[test]
fn distributing_a_reaction_keeps_each_plus_between_its_molecules() {
    let mut doc = esterification();
    let all = doc.all_ids();
    arrange(&mut doc, &all, Arrange::DistributeHorizontal);
    for [left, plus, right] in [[1, 16, 5], [8, 20, 14]] {
        let (left, plus, right) = (span(&doc, left), span(&doc, plus), span(&doc, right));
        assert!(
            left.1 < plus.0 && plus.1 < right.0,
            "{left:?} {plus:?} {right:?}"
        );
    }
    doc.validate().unwrap();
}

/// Distributing other objects, even with one caption or one molecule of a
/// reaction, moves nothing that is not selected and leaves the reaction's
/// signs as drawn, including a `+` that touches a molecule.
#[test]
fn distributing_part_of_a_reaction_moves_only_the_selection() {
    let mut doc = esterification();
    doc.annotations[1].position.x += 20.;
    let condition = doc.annotations[3].id;
    let ethanol = vec![5, 6, 7];
    let notes: Vec<_> = [0., 50., 300.]
        .into_iter()
        .map(|x| {
            let id = doc.next_id();
            doc.annotations.push(Annotation {
                background: None,
                angle: 0.,
                id,
                position: Point::new(x, 400.),
                text: "note".into(),
                format: Default::default(),
            });
            id
        })
        .collect();
    for part in [vec![], vec![condition], ethanol] {
        let selected = [notes.clone(), part].concat();
        let mut spaced = doc.clone();
        arrange(&mut spaced, &selected, Arrange::DistributeHorizontal);
        assert_ne!(spaced, doc);
        for (after, before) in spaced.atoms.iter().zip(&doc.atoms) {
            assert!(after == before || selected.contains(&after.id));
        }
        for (after, before) in spaced.annotations.iter().zip(&doc.annotations) {
            assert!(after == before || selected.contains(&after.id));
        }
    }
}

/// A molecule grouped with its caption, or with a `+`, is spaced as one
/// object: the group keeps its shape and the reaction's signs are spaced as
/// plain objects.
#[test]
fn distributing_a_reaction_keeps_its_groups_together() {
    for members in [vec![1, 2, 3, 4, 15], vec![5, 6, 7, 16]] {
        let mut doc = esterification();
        let id = doc.next_id();
        doc.groups.push(Group {
            id,
            members,
            integral: false,
            layout: None,
        });
        let all = doc.all_ids();
        let before = doc.clone();
        arrange(&mut doc, &all, Arrange::DistributeHorizontal);
        assert_ne!(doc, before);
        // The same spacing a drawing without reaction roles gets.
        let mut plain = before.clone();
        plain.reactions.clear();
        arrange(&mut plain, &all, Arrange::DistributeHorizontal);
        plain.reactions = doc.reactions.clone();
        assert_eq!(doc, plain);
    }
}

/// Four separate rectangles, each its own object. A 2-world-unit stroke adds
/// one unit of padding on every side, so the drawn rect (x,y)-(x+w,y+h) has
/// selection bounds (x-1,y-1)-(x+w+1,y+h+1).
fn key_object_fixture() -> Document {
    let mut original = Document::default();
    for (index, (x, y, width, height)) in [
        (0., 0., 10., 10.),   // A: bounds x -1..11,  y -1..11
        (40., 0., 10., 10.),  // B: bounds x 39..51,  y -1..11 (the key)
        (20., 60., 10., 10.), // C: bounds x 19..31,  y 59..71
        (80., 30., 30., 10.), // D: bounds x 79..111, y 29..41
    ]
    .into_iter()
    .enumerate()
    {
        original.graphics.push(Graphic::dragged(
            index as u64 + 1,
            GraphicKind::Rectangle,
            Point::new(x, y),
            Point::new(x + width, y + height),
            GraphicStyle {
                width_pt: crate::style::DEFAULT.points_per_world() * 2.,
                ..Default::default()
            },
            BracketSides::Both,
            false,
        ));
    }
    original.validate().unwrap();
    original
}

#[test]
fn align_to_key_moves_only_the_non_key_groups_to_the_key_edges() {
    let original = key_object_fixture();
    let ids = vec![1, 2, 3, 4];
    type Edge = fn(&(Point, Point)) -> f32;
    let cases: [(Arrange, Edge); 6] = [
        (Arrange::AlignLeft, |b: &(Point, Point)| b.0.x),
        (Arrange::AlignRight, |b: &(Point, Point)| b.1.x),
        (Arrange::AlignTop, |b: &(Point, Point)| b.0.y),
        (Arrange::AlignBottom, |b: &(Point, Point)| b.1.y),
        (Arrange::AlignHorizontal, |b: &(Point, Point)| {
            (b.0.x + b.1.x) / 2.
        }),
        (Arrange::AlignVertical, |b: &(Point, Point)| {
            (b.0.y + b.1.y) / 2.
        }),
    ];
    for (action, edge) in cases {
        let mut doc = original.clone();
        arrange_to_key(&mut doc, &ids, action, &[2]);
        assert_eq!(
            doc.graphics[1], original.graphics[1],
            "{action:?}: the key object moved"
        );
        let key = crate::scene::selection_bounds(&original, &[2]).unwrap();
        for &id in &[1, 3, 4] {
            let bounds = crate::scene::selection_bounds(&doc, &[id]).unwrap();
            assert_eq!(
                edge(&bounds),
                edge(&key),
                "{action:?}: object {id} is not aligned to the key"
            );
        }
    }
}

#[test]
fn distribute_to_key_pins_the_key_and_packs_each_side_with_the_uniform_gap() {
    // Four 10-unit rectangles in a row. Their selection bounds along x are
    // A -1..11, key B 39..51, C 69..81, D 95..107: span -1..107, sizes 48,
    // four units, so the uniform gap `arrange` would give is (108-48)/3 = 20.
    // The key stays at 39..51; A packs left of it (max at 19) and C, D pack
    // right of it (mins at 71 and 103), each with a gap of 20.
    let mut original = Document::default();
    for (index, x) in [0., 40., 70., 96.].into_iter().enumerate() {
        original.graphics.push(Graphic::dragged(
            index as u64 + 1,
            GraphicKind::Rectangle,
            Point::new(x, 0.),
            Point::new(x + 10., 10.),
            GraphicStyle {
                width_pt: crate::style::DEFAULT.points_per_world() * 2.,
                ..Default::default()
            },
            BracketSides::Both,
            false,
        ));
    }
    original.validate().unwrap();
    let mut expected = original.clone();
    for (graphic, x) in expected.graphics.iter_mut().zip([8., 40., 72., 104.]) {
        graphic.origin = Point::new(x, 0.);
    }
    let mut doc = original.clone();
    arrange_to_key(&mut doc, &[1, 2, 3, 4], Arrange::DistributeHorizontal, &[2]);
    assert_eq!(doc, expected);
    let bounds: Vec<_> = [1, 2, 3, 4]
        .iter()
        .map(|&id| crate::scene::selection_bounds(&doc, &[id]).unwrap())
        .collect();
    for pair in bounds.windows(2) {
        assert!(
            (pair[1].0.x - pair[0].1.x - 20.).abs() < 1e-4,
            "gaps {:?}, expected 20",
            bounds
        );
    }
}

#[test]
fn distribute_to_key_vertical_anchors_the_key_on_the_y_axis() {
    // The same row stacked along y: bounds A -1..11, key B 29..41, C 59..71,
    // D 86..98. Span -1..98, sizes 48, four units: gap (99-48)/3 = 17. The
    // key stays at 29..41; A packs below it (max at 12), C and D pack above
    // (mins at 58 and 87).
    let mut original = Document::default();
    for (index, y) in [0., 30., 60., 87.].into_iter().enumerate() {
        original.graphics.push(Graphic::dragged(
            index as u64 + 1,
            GraphicKind::Rectangle,
            Point::new(0., y),
            Point::new(10., y + 10.),
            GraphicStyle {
                width_pt: crate::style::DEFAULT.points_per_world() * 2.,
                ..Default::default()
            },
            BracketSides::Both,
            false,
        ));
    }
    original.validate().unwrap();
    let mut expected = original.clone();
    for (graphic, y) in expected.graphics.iter_mut().zip([1., 30., 59., 88.]) {
        graphic.origin = Point::new(0., y);
    }
    let mut doc = original.clone();
    arrange_to_key(&mut doc, &[1, 2, 3, 4], Arrange::DistributeVertical, &[2]);
    assert_eq!(doc, expected);
}

#[test]
fn arrange_to_key_with_an_invalid_key_changes_nothing() {
    let original = key_object_fixture();
    for (ids, key) in [
        (vec![1, 2, 3, 4], vec![]),
        (vec![1, 2, 3, 4], vec![99]),
        (vec![1, 2], vec![2, 99]),
        (vec![], vec![1]),
        // A key covering every group leaves nothing to move.
        (vec![1, 2, 3, 4], vec![1, 2, 3, 4]),
    ] {
        for action in [
            Arrange::AlignLeft,
            Arrange::AlignHorizontal,
            Arrange::AlignVertical,
            Arrange::DistributeHorizontal,
            Arrange::DistributeVertical,
        ] {
            let mut doc = original.clone();
            arrange_to_key(&mut doc, &ids, action, &key);
            assert_eq!(doc, original, "{action:?} {ids:?} key {key:?}");
        }
    }
}

#[test]
fn arrange_to_key_treats_every_group_touching_the_key_ids_as_one_anchor() {
    // One key object made of two bonded atoms plus one rectangle: the whole
    // molecule is the anchor and only the rectangle moves.
    let mut original = Document::default();
    let carbon = original.add_atom("C", Point::new(0., 0.));
    let oxygen = original.add_atom("O", Point::new(30., 0.));
    original.add_bond(carbon, oxygen, 1, "plain");
    let rectangle = original.next_id();
    original.graphics.push(Graphic::dragged(
        rectangle,
        GraphicKind::Rectangle,
        Point::new(100., 50.),
        Point::new(110., 60.),
        GraphicStyle {
            width_pt: crate::style::DEFAULT.points_per_world() * 2.,
            ..Default::default()
        },
        BracketSides::Both,
        false,
    ));
    original.validate().unwrap();
    let key = crate::scene::selection_bounds(&original, &[carbon, oxygen]).unwrap();
    for action in [Arrange::AlignLeft, Arrange::AlignTop] {
        let mut doc = original.clone();
        arrange_to_key(
            &mut doc,
            &[carbon, oxygen, rectangle],
            action,
            &[carbon, oxygen],
        );
        let moved = doc
            .graphics
            .iter()
            .find(|graphic| graphic.id == rectangle)
            .unwrap();
        let bounds = crate::scene::selection_bounds(&doc, &[rectangle]).unwrap();
        assert_eq!(
            if matches!(action, Arrange::AlignLeft) {
                bounds.0.x
            } else {
                bounds.0.y
            },
            if matches!(action, Arrange::AlignLeft) {
                key.0.x
            } else {
                key.0.y
            },
            "{action:?}: the rectangle is not aligned to the key molecule"
        );
        assert_ne!(*moved, original.graphics[0], "{action:?}: nothing moved");
        assert_eq!(
            doc.atoms, original.atoms,
            "{action:?}: the key molecule moved"
        );
        assert_eq!(doc.bonds, original.bonds, "{action:?}: the key bonds moved");
    }
}

/// The key never moves, even when the separator reflow opens a cramped `+`
/// gap: the gap opens on the side the key is not on instead of dragging the
/// key molecule along.
#[test]
fn distribute_to_key_opens_a_cramped_plus_without_moving_the_key() {
    let mut doc = esterification();
    // Crowd the reactant `+` so the reflow must open its gap.
    for (id, x) in [(5, 120.), (6, 156.), (7, 192.)] {
        doc.atom_mut(id).unwrap().position.x = x;
    }
    doc.annotations[3].position.x += 60.; // keep the condition clear of ethanol
    let key = vec![1, 2, 3, 4]; // acetic acid, the first reactant
    let all = doc.all_ids();
    let original = doc.clone();
    arrange_to_key(&mut doc, &all, Arrange::DistributeHorizontal, &key);
    for atom in &doc.atoms {
        if key.contains(&atom.id) {
            assert_eq!(
                atom.position,
                original.atom(atom.id).unwrap().position,
                "key atom {} moved",
                atom.id
            );
        }
    }
    // The reactant gap opens by moving ethanol, the other side of the `+`.
    assert_ne!(
        doc.atom(5).unwrap().position,
        original.atom(5).unwrap().position
    );
    doc.validate().unwrap();
}
