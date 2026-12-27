use super::*;

/// Atoms at `points` joined by `(a, b, order, display)` bonds.
fn drawing(points: &[(f32, f32)], bonds: &[(usize, usize, u8, &str)]) -> Document {
    let mut doc = Document::default();
    let ids: Vec<_> = points
        .iter()
        .map(|&(x, y)| doc.add_atom("C", Point::new(x, y)))
        .collect();
    for &(a, b, order, display) in bonds {
        doc.add_bond(ids[a], ids[b], order, display);
    }
    doc
}

/// A regular ring of `size` bond-length sides about (`x`, `y`).
fn ring_points(size: usize, x: f32, y: f32, turn: f32) -> Vec<(f32, f32)> {
    let side = Document::default().drawing_style.bond_length_world;
    let radius = side / (2. * (std::f32::consts::PI / size as f32).sin());
    (0..size)
        .map(|i| {
            let angle = turn + std::f32::consts::TAU * i as f32 / size as f32;
            (x + radius * angle.cos(), y + radius * angle.sin())
        })
        .collect()
}

fn ring(size: usize, orders: impl Fn(usize) -> u8) -> Document {
    let bonds: Vec<_> = (0..size)
        .map(|i| (i, (i + 1) % size, orders(i), "plain"))
        .collect();
    drawing(&ring_points(size, 0., 0., 0.5), &bonds)
}

fn lines(primitives: &[Primitive]) -> Vec<(Vec<Point>, bool, f32, crate::palette::Color)> {
    primitives
        .iter()
        .filter_map(|p| match p {
            Primitive::Polyline {
                points,
                closed,
                width,
                color,
            } => Some((points.clone(), *closed, *width, *color)),
            _ => None,
        })
        .collect()
}

/// Filled shapes, one per closed subpath.
fn fills(primitives: &[Primitive]) -> Vec<Vec<Point>> {
    let mut shapes = vec![];
    for p in primitives {
        match p {
            Primitive::Polygon(points) => shapes.push(points.clone()),
            Primitive::Path {
                commands,
                filled: true,
                ..
            } => {
                for command in commands {
                    match command {
                        crate::graphics::PathCommand::Move(p) => shapes.push(vec![*p]),
                        crate::graphics::PathCommand::Line(p) => {
                            shapes.last_mut().unwrap().push(*p)
                        }
                        _ => {}
                    }
                }
            }
            Primitive::Opacity { primitive, .. } => {
                shapes.extend(fills(std::slice::from_ref(primitive.as_ref())))
            }
            _ => {}
        }
    }
    shapes
}

fn area(points: &[Point]) -> f32 {
    points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .map(|(a, b)| a.x * b.y - a.y * b.x)
        .sum::<f32>()
        .abs()
        / 2.
}

#[test]
fn rings_export_as_one_closed_mitred_line() {
    for (doc, rails) in [
        (ring(6, |_| 1), 0),
        (ring(6, |i| 1 + (i % 2 == 0) as u8), 3),
    ] {
        let width = doc.drawing_style.line_width();
        assert!(
            !fills(&primitives(&doc)).is_empty(),
            "The canvas still fills the joined outline"
        );
        assert!(lines(&primitives(&doc)).is_empty());
        let vector = vector_primitives(&doc);
        let lines = lines(&vector);
        assert_eq!(lines.len(), 1, "{vector:?}");
        let (points, closed, line_width, _) = &lines[0];
        assert!(closed);
        assert_eq!(points.len(), 6);
        assert_eq!(*line_width, width);
        assert!(fills(&vector).is_empty(), "{vector:?}");
        let inner = vector
            .iter()
            .filter(|p| matches!(p, Primitive::Line(..)))
            .count();
        assert_eq!(inner, rails, "Inner double rails stay lines");
    }
}

#[test]
fn exposed_chain_tips_match_isolated_bonds_in_both_drawing_passes() {
    use resvg::{tiny_skia, usvg};
    let raster = |parts, point: Point| {
        let svg = super::svg::render_part(parts, point.offset(-3., -3.), point.offset(3., 3.));
        let tree = usvg::Tree::from_str(&svg, &usvg::Options::default()).unwrap();
        let mut pixels = tiny_skia::Pixmap::new(192, 192).unwrap();
        resvg::render(
            &tree,
            tiny_skia::Transform::from_scale(32., 32.),
            &mut pixels.as_mut(),
        );
        pixels
    };
    let points = [(0., 0.), (36., -21.), (72., 0.), (36., -63.)];
    for (reverse, branch, order) in [
        (false, false, 1),
        (true, false, 1),
        (false, true, 1),
        (true, true, 2),
    ] {
        let mut bonds = vec![(0, 1, order, "plain"), (1, 2, 1, "plain")];
        if branch {
            bonds.push((1, 3, 1, "plain"));
        }
        if reverse {
            for (a, b, ..) in &mut bonds {
                std::mem::swap(a, b);
            }
        }
        let mut doc = drawing(&points[..if branch { 4 } else { 3 }], &bonds);
        for bond in &mut doc.bonds {
            if order == 2 {
                bond.double_position = crate::bonds::DoublePosition::Left;
            }
            if reverse {
                bond.color = crate::palette::Color::Custom([22, 83, 192]);
            }
        }
        for (index, &(a, b, ..)) in bonds.iter().enumerate() {
            let tip = if a == 1 { b } else { a };
            let mut isolated = doc.clone();
            isolated.bonds = vec![doc.bonds[index].clone()];
            isolated
                .atoms
                .retain(|atom| atom.id == doc.atoms[a].id || atom.id == doc.atoms[b].id);
            for (pass, parts) in [
                ("canvas", primitives as fn(&Document) -> _),
                ("vector", vector_primitives),
            ] {
                let point = doc.atoms[tip].position;
                let expected = raster(parts(&isolated), point);
                let actual = raster(parts(&doc), point);
                let different = expected
                    .pixels()
                    .iter()
                    .zip(actual.pixels())
                    .filter(|(p, q)| p.alpha().abs_diff(q.alpha()) > 100)
                    .count();
                assert!(
                    different < 28,
                    "{pass} tip {tip} with {bonds:?} differs from a round cap by {different} pixels"
                );
            }
        }
    }
}

#[test]
fn chains_join_through_carbons_and_end_flat_at_labels() {
    let mut doc = drawing(
        &[(0., 0.), (26., 15.), (52., 0.), (78., 15.)],
        &[(0, 1, 1, "plain"), (1, 2, 1, "plain"), (2, 3, 1, "plain")],
    );
    doc.atoms[3].element = "O".into();
    let oxygen = doc.atoms[3].position;
    let vector = vector_primitives(&doc);
    let lines = lines(&vector);
    assert_eq!(lines.len(), 1, "{vector:?}");
    let (points, closed, ..) = &lines[0];
    assert!(!closed);
    assert_eq!(points.len(), 4);
    assert_eq!(points[0], doc.atoms[0].position);
    let end = points[3];
    assert!(end != oxygen && end.distance(oxygen) < 26., "Trimmed at O");
    let caps = fills(&vector);
    assert_eq!(caps.len(), 1, "Only the exposed carbon should be rounded");
    let width = doc.drawing_style.line_width();
    assert!(caps[0].iter().all(|p| p.distance(points[0]) < width));
    assert!(caps[0].iter().any(|p| p.x < points[0].x - width * 0.4));
}

#[test]
fn fused_atoms_end_three_lines_without_fills() {
    let mut points = ring_points(6, 0., 0., 0.);
    let side = Document::default().drawing_style.bond_length_world;
    // The second ring shares the edge from vertex 0 to vertex 1.
    let shift = side * 3f32.sqrt();
    let twin = ring_points(6, shift * (30f32.to_radians()).cos(), shift * 0.5, 0.);
    let mut bonds: Vec<_> = (0..6).map(|i| (i, (i + 1) % 6, 1, "plain")).collect();
    let mut index = vec![];
    for p in twin {
        let near = points
            .iter()
            .position(|q| (q.0 - p.0).hypot(q.1 - p.1) < 0.01);
        index.push(near.unwrap_or_else(|| {
            points.push(p);
            points.len() - 1
        }));
    }
    for i in 0..6 {
        let (a, b) = (index[i], index[(i + 1) % 6]);
        if !bonds
            .iter()
            .any(|&(x, y, ..)| (x, y) == (a, b) || (x, y) == (b, a))
        {
            bonds.push((a, b, 1, "plain"));
        }
    }
    assert_eq!(bonds.len(), 11, "Two hexagons sharing one edge");
    let doc = drawing(&points, &bonds);
    let vector = vector_primitives(&doc);
    let mut runs: Vec<_> = lines(&vector)
        .into_iter()
        .map(|(points, closed, ..)| (points.len(), closed))
        .collect();
    runs.sort();
    assert_eq!(runs, [(2, false), (6, false), (6, false)]);
    assert!(fills(&vector).is_empty(), "{vector:?}");
}

#[test]
fn a_wedge_neighbour_keeps_the_lines_half_of_their_mitre_filled() {
    let doc = drawing(
        &[(0., 0.), (26., 15.), (52., 0.)],
        &[(0, 1, 1, "plain"), (1, 2, 1, "wedge")],
    );
    let width = doc.drawing_style.line_width();
    let vector = vector_primitives(&doc);
    assert_eq!(lines(&vector).len(), 1);
    let joint = doc.atoms[1].position;
    let (cap, others): (Vec<_>, Vec<_>) = fills(&vector).into_iter().partition(|shape| {
        shape
            .iter()
            .all(|p| p.distance(doc.atoms[0].position) < width)
    });
    assert_eq!(cap.len(), 1, "Only the exposed plain end gets a cap");
    let (open, wedge): (Vec<_>, Vec<_>) = others
        .into_iter()
        .partition(|shape| shape.iter().all(|p| p.distance(joint) < width * 2.));
    assert_eq!(wedge.len(), 1, "The wedge stays filled");
    assert_eq!(open.len(), 1, "{open:?}");
    assert!(area(&open[0]) > 0. && area(&open[0]) < width * width);
}

#[test]
fn colors_split_lines_and_fill_only_the_open_mitre_halves() {
    let mut doc = ring(6, |_| 1);
    doc.bonds[0].color = crate::palette::Color::Custom([200, 0, 0]);
    let width = doc.drawing_style.line_width();
    let vector = vector_primitives(&doc);
    let mut runs: Vec<_> = lines(&vector)
        .into_iter()
        .map(|(points, closed, _, color)| (color, points.len(), closed))
        .collect();
    runs.sort_by_key(|run| run.1);
    assert_eq!(
        runs,
        [
            (crate::palette::Color::Custom([200, 0, 0]), 2, false),
            (crate::palette::Color::Ink, 6, false)
        ]
    );
    let corners = fills(&vector);
    assert_eq!(corners.len(), 4, "Each color fills its part of two corners");
    assert!(corners.iter().all(|shape| area(shape) < width * width));
    // The lines stop past those corners, so neither color covers the other.
    let junctions = [doc.atoms[0].position, doc.atoms[1].position];
    for (points, ..) in lines(&vector) {
        for end in [points[0], points[points.len() - 1]] {
            assert!(
                junctions.iter().all(|j| j.distance(end) > width / 4.),
                "{end:?}"
            );
        }
    }
}

#[test]
fn ketone_rails_stop_on_the_ring_line_with_round_ends() {
    let mut points = ring_points(6, 0., 0., 0.);
    let side = Document::default().drawing_style.bond_length_world;
    let (x, y) = points[0];
    let length = x.hypot(y);
    points.push((x + x / length * side, y + y / length * side));
    let mut bonds: Vec<_> = (0..6).map(|i| (i, (i + 1) % 6, 1, "plain")).collect();
    bonds.push((0, 6, 2, "plain"));
    let mut doc = drawing(&points, &bonds);
    doc.atoms[6].element = "O".into();
    let vector = vector_primitives(&doc);
    assert_eq!(lines(&vector).len(), 1);
    assert!(fills(&vector).is_empty(), "{vector:?}");
    let rails: Vec<_> = vector
        .iter()
        .filter_map(|p| match p {
            Primitive::Line(a, b, _) => Some((*a, *b)),
            _ => None,
        })
        .collect();
    assert_eq!(rails.len(), 2);
    // Each rail's ring end stops on a ring bond's center line.
    let atom = |i: usize| doc.atoms[i].position;
    let off_line = |p: Point, a: Point, b: Point| {
        ((b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x)).abs() / a.distance(b)
    };
    for (a, b) in rails {
        let end = if a.distance(atom(0)) < b.distance(atom(0)) {
            a
        } else {
            b
        };
        let on = [1, 5].map(|i| off_line(end, atom(0), atom(i)));
        assert!(on.iter().any(|d| *d < 1e-3), "{end:?} {on:?}");
    }
}

#[test]
fn a_branch_that_does_not_continue_leaves_the_mitre_to_the_two_that_do() {
    // The branch is listed first, so it reaches the junction first.
    let doc = drawing(
        &[(0., 0.), (15., 25.980762), (30., 0.), (-15., 25.980762)],
        &[(0, 1, 1, "plain"), (0, 2, 1, "plain"), (0, 3, 1, "plain")],
    );
    let vector = vector_primitives(&doc);
    let mut runs: Vec<_> = lines(&vector).into_iter().map(|run| run.0).collect();
    runs.sort_by_key(Vec::len);
    let at = |i: usize| doc.atoms[i].position;
    assert_eq!(runs.len(), 2, "{runs:?}");
    assert_eq!(runs[0], [at(0), at(1)]);
    let mut outer = runs[1].clone();
    if outer[0] != at(2) {
        outer.reverse();
    }
    assert_eq!(outer, [at(2), at(0), at(3)]);
}

#[test]
fn svg_writes_bond_lines_as_butt_mitred_strokes_of_the_line_width() {
    let doc = ring(6, |_| 1);
    let svg = svg_of(&doc, vector_primitives(&doc), None);
    let width = doc.drawing_style.line_width();
    assert!(!svg.contains("<polygon"), "{svg}");
    assert!(!svg.contains("fill=\"rgb"), "{svg}");
    assert!(
        svg.contains(&format!(
            "stroke-width=\"{width}\" stroke-linecap=\"butt\" stroke-linejoin=\"miter\" stroke-miterlimit=\"4\""
        )),
        "{svg}"
    );
    assert!(svg.contains("Z\""), "The ring path closes");
}

/// Two plain bonds meeting at 20°, a corner the outline's mitre shortens.
fn sharp_corner() -> Document {
    let half = 10f32.to_radians();
    drawing(
        &[
            (42. * half.cos(), 42. * half.sin()),
            (0., 0.),
            (42. * half.cos(), -42. * half.sin()),
        ],
        &[(0, 1, 1, "plain"), (1, 2, 1, "plain")],
    )
}

#[test]
fn a_shortened_sharp_corner_keeps_its_filled_tip() {
    let doc = sharp_corner();
    let vector = vector_primitives(&doc);
    assert_eq!(
        lines(&vector).len(),
        2,
        "No bevelled stroke join: {vector:?}"
    );
    let (tip, caps): (Vec<_>, Vec<_>) = fills(&vector)
        .into_iter()
        .partition(|shape| shape.iter().all(|p| p.x < 21.));
    assert_eq!(caps.len(), 2, "The two free ends are rounded");
    assert_eq!(tip.len(), 2, "Each line keeps its half of the tip");
    let reach = tip.iter().flatten().map(|p| p.x).fold(0., f32::min);
    let width = doc.drawing_style.line_width();
    assert!((reach + 2. * width).abs() < 0.01, "{reach} vs {width}");
}

#[test]
fn stroked_bounds_match_the_filled_outlines() {
    for doc in [
        sharp_corner(),
        ring(6, |_| 1),
        ring(5, |_| 1),
        drawing(
            &[(0., 0.), (26., 15.), (52., 0.)],
            &[(0, 1, 1, "plain"), (1, 2, 1, "wedge")],
        ),
    ] {
        let (lo, hi) = bounds(&primitives(&doc));
        let (vlo, vhi) = bounds(&vector_primitives(&doc));
        for (a, b) in [(lo.x, vlo.x), (lo.y, vlo.y), (hi.x, vhi.x), (hi.y, vhi.y)] {
            assert!((a - b).abs() < 1e-3, "{lo:?} {hi:?} vs {vlo:?} {vhi:?}");
        }
    }
}

#[test]
fn crossing_caps_match_isolated_bonds_in_a_chain() {
    let doc = drawing(
        &[(-21., 0.), (21., 0.), (42., 36.373066)],
        &[(0, 1, 1, "plain"), (1, 2, 1, "plain")],
    );
    check_crossing_caps(doc);
}

#[test]
fn crossing_caps_match_isolated_bonds_in_a_ring() {
    for order in [1, 2] {
        let doc = drawing(
            &[
                (-21., 0.),
                (21., 0.),
                (42., 36.373066),
                (21., 72.74613),
                (-21., 72.74613),
                (-42., 36.373066),
            ],
            &[
                (0, 1, order, "plain"),
                (1, 2, 1, "plain"),
                (2, 3, 1, "plain"),
                (3, 4, 1, "plain"),
                (4, 5, 1, "plain"),
                (5, 0, 1, "plain"),
            ],
        );
        check_crossing_caps(doc);
    }
}

fn check_crossing_caps(mut doc: Document) {
    // Sample both sides of the crossing at high resolution. The atom ends
    // are outside the crop where the joined and isolated bonds can differ.
    use resvg::{tiny_skia, usvg};
    let add_crossing = |doc: &mut Document| {
        let a = doc.add_atom("C", Point::new(0., -21.));
        let b = doc.add_atom("C", Point::new(0., 21.));
        doc.add_bond(a, b, 1, "plain");
    };
    let order = doc.bonds[0].order;
    let mut isolated = drawing(&[(-21., 0.), (21., 0.)], &[(0, 1, order, "plain")]);
    // A ring double bond has its second rail on the inside.
    if order == 2 {
        isolated.bonds[0].double_position = crate::bonds::DoublePosition::Right;
    }
    add_crossing(&mut isolated);
    add_crossing(&mut doc);

    let raster = |parts| {
        let lo = Point::new(-10., -4.);
        let hi = Point::new(10., 12.);
        let svg = super::svg::render_part(parts, lo, hi);
        let tree = usvg::Tree::from_str(&svg, &usvg::Options::default()).unwrap();
        let mut pixels = tiny_skia::Pixmap::new(640, 512).unwrap();
        resvg::render(
            &tree,
            tiny_skia::Transform::from_scale(32., 32.),
            &mut pixels.as_mut(),
        );
        pixels
    };
    for (pass, parts) in [
        ("canvas", primitives as fn(&Document) -> _),
        ("SVG", vector_primitives),
    ] {
        let expected = raster(parts(&isolated));
        let joined = parts(&doc);
        if pass == "SVG" {
            assert!(lines(&joined).iter().any(|(points, ..)| points.len() > 2));
        }
        let actual = raster(joined);
        let different = expected
            .pixels()
            .iter()
            .zip(actual.pixels())
            .filter(|(a, b)| a.alpha().abs_diff(b.alpha()) > 100)
            .count();
        assert!(
            different < 35,
            "{pass}, order {order}: {different} pixels differ near the caps",
        );
    }
}

#[test]
fn crossings_preserve_flat_wedge_and_bold_ends() {
    use crate::{bond_joins::Joins, crossings, graphics::flattened, palette::Color};

    for display in ["wedge", "bold"] {
        let mut doc = drawing(
            &[
                (-21., 0.),
                (21., 0.),
                (42., 36.373066),
                (0., -21.),
                (0., 21.),
            ],
            &[(0, 1, 1, display), (1, 2, 1, "plain"), (3, 4, 1, "plain")],
        );
        let color = Color::Custom([32, 80, 145]);
        doc.bonds[0].color = color;
        let gaps = crossings::gaps(&doc);
        assert_eq!(gaps[0].len(), 1);
        let outline =
            Joins::new(&doc).polygon(&doc.bonds[0], doc.atoms[0].position, doc.atoms[1].position);
        let legacy: Vec<_> = crossings::cut(vec![Primitive::Polygon(outline)], &gaps[0])
            .into_iter()
            .map(|part| {
                let Primitive::Polygon(mut points) = part else {
                    panic!("A flat cut must keep a polygon");
                };
                points.push(points[0]);
                points
            })
            .collect();
        assert_eq!(legacy.len(), 2);
        for parts in [primitives(&doc), vector_primitives(&doc)] {
            let painted: Vec<_> = parts
                .iter()
                .flat_map(|part| match part {
                    Primitive::Path {
                        commands,
                        style,
                        filled: true,
                    } if style.fill == Some(color) => flattened(commands),
                    _ => Vec::new(),
                })
                .collect();
            assert_eq!(
                painted, legacy,
                "{display} must keep its straight cut edges"
            );
        }
    }
}

#[test]
fn crossings_round_the_plain_junction_underlay() {
    use crate::{
        bond_joins::Joins, crossings, graphics::PathCommand, palette::Color, rear_opacity::Paint,
    };

    let mut doc = drawing(
        &[(0., 0.), (42., 0.), (21., -36.373066), (21., 36.373066)],
        &[(0, 1, 1, "plain"), (0, 2, 1, "plain"), (0, 3, 1, "plain")],
    );
    doc.bonds[0].color = Color::Custom([32, 80, 145]);
    let width = doc.drawing_style.line_width();
    let x = width * 2.15
        + doc
            .drawing_style
            .world(doc.drawing_style.crossing_clearance_pt);
    let first = doc.add_atom("C", Point::new(x, -2.));
    let last = doc.add_atom("C", Point::new(x, 2.));
    doc.add_bond(first, last, 1, "plain");

    let junctions = Joins::new(&doc).junctions();
    assert_eq!(junctions.len(), 1);
    let gaps = crossings::gaps(&doc);
    assert_eq!(gaps[0].len(), 1);
    let mut underlay = Vec::new();
    push_junctions(
        &mut underlay,
        &mut Joined::default(),
        junctions,
        &gaps,
        &doc,
        &Paint::new(&doc),
    );
    let [
        Primitive::Path {
            commands,
            filled: true,
            ..
        },
    ] = underlay.as_slice()
    else {
        panic!("Expected the mixed-colour junction underlay");
    };
    assert_eq!(
        commands
            .iter()
            .filter(|command| matches!(command, PathCommand::Cubic(..)))
            .count(),
        2,
        "The surviving underlay edge needs the same cap as its bond",
    );
}

#[test]
fn crossings_round_the_joined_dative_shaft() {
    use crate::{bond_joins::Joins, bonds::DATIVE, crossings, palette::Color};

    let mut doc = drawing(
        &[
            (-21., 0.),
            (21., 0.),
            (-42., 36.373066),
            (0., -21.),
            (0., 21.),
        ],
        &[
            (0, 1, DATIVE, "plain"),
            (0, 2, 1, "plain"),
            (3, 4, 1, "plain"),
        ],
    );
    let color = Color::Custom([32, 80, 145]);
    doc.bonds[0].color = color;
    doc.bonds[0].projection = true;
    assert!(Joins::new(&doc).needed(&doc.bonds[0]));
    assert_eq!(crossings::gaps(&doc)[0].len(), 1);

    for (pass, parts) in [
        ("canvas", primitives(&doc)),
        ("SVG", vector_primitives(&doc)),
    ] {
        let curves = parts
            .iter()
            .filter_map(|part| match part {
                Primitive::Path {
                    commands,
                    style,
                    filled: true,
                } if style.fill == Some(color) => Some(commands),
                _ => None,
            })
            .flatten()
            .filter(|command| matches!(command, crate::graphics::PathCommand::Cubic(..)))
            .count();
        assert_eq!(curves, 4, "{pass} must round both cut ends of the shaft");
    }
}

#[test]
fn crossings_preserve_the_flat_dative_head() {
    use crate::{bonds::DATIVE, crossings};

    let mut doc = drawing(&[(-21., 0.), (21., 0.)], &[(0, 1, DATIVE, "plain")]);
    let head = primitives(&doc)
        .into_iter()
        .find(|part| matches!(part, Primitive::Polygon(_)))
        .expect("Dative head");
    let a = doc.add_atom("C", Point::new(19., -21.));
    let b = doc.add_atom("C", Point::new(19., 21.));
    doc.add_bond(a, b, 1, "plain");
    let gaps = crossings::gaps(&doc);
    assert_eq!(gaps[0].len(), 1);
    let legacy_head = crossings::cut(vec![head], &gaps[0]);
    assert!(
        !legacy_head.is_empty(),
        "The crossing clips the dative head"
    );
    for parts in [primitives(&doc), vector_primitives(&doc)] {
        assert_eq!(
            parts
                .into_iter()
                .filter(|part| matches!(part, Primitive::Polygon(_)))
                .collect::<Vec<_>>(),
            legacy_head
        );
    }
}
