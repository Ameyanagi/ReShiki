use super::*;

fn crossing() -> Document {
    let mut doc = Document::default();
    let a = doc.add_atom("C", Point::new(0., 0.));
    let b = doc.add_atom("C", Point::new(40., 0.));
    doc.add_bond(a, b, 2, "plain");
    let c = doc.add_atom("C", Point::new(20., -30.));
    let d = doc.add_atom("C", Point::new(20., 30.));
    doc.add_bond(c, d, 1, "plain");
    doc.bonds[1].z_order = -1;
    doc
}

#[test]
fn a_foreign_bond_behind_a_hidden_double_clears_only_the_drawn_thin_line() {
    let doc = crossing();
    let width = doc.drawing_style.line_width();
    let rails = Rails::from_segments(
        &doc,
        &doc.bonds[0],
        [(Point::new(0., 0.), Point::new(40., 0.), width * 0.65)].into_iter(),
    );
    let gaps = gaps_with_rails(
        &doc,
        &crate::rear_opacity::Paint::new(&doc),
        |_, _| false,
        &[Some(rails), None],
    );
    assert!(gaps[0].is_empty());
    assert_eq!(gaps[1].len(), 1);
    let radius = width * 1.65 * 0.5
        + doc
            .drawing_style
            .world(doc.drawing_style.crossing_clearance_pt);
    assert!((gaps[1][0].low - (30. - radius)).abs() < 0.001);
    assert!((gaps[1][0].high - (30. + radius)).abs() < 0.001);
}

#[test]
fn already_hidden_cage_intervals_do_not_cut_a_foreign_bond() {
    let doc = crossing();
    let width = doc.drawing_style.line_width();
    for segments in [
        vec![
            (Point::new(0., 0.), Point::new(10., 0.), width * 0.65),
            (Point::new(30., 0.), Point::new(40., 0.), width * 0.65),
        ],
        Vec::new(),
    ] {
        let rails = Rails::from_segments(&doc, &doc.bonds[0], segments.into_iter());
        let gaps = gaps_with_rails(
            &doc,
            &crate::rear_opacity::Paint::new(&doc),
            |_, _| false,
            &[Some(rails), None],
        );
        assert!(gaps.iter().all(Vec::is_empty));
    }
}

#[test]
fn a_foreign_bond_crossing_only_a_cage_inner_rail_cuts_that_rail() {
    let mut doc = crossing();
    let (a, b) = (doc.bonds[1].a, doc.bonds[1].b);
    doc.atom_mut(a).unwrap().position = Point::new(20., 11.);
    doc.atom_mut(b).unwrap().position = Point::new(20., 13.);
    doc.bonds[1].z_order = 1;
    let width = doc.drawing_style.line_width();
    let strokes = [
        (Point::new(0., 0.), Point::new(40., 0.), width),
        (Point::new(10., 12.), Point::new(30., 12.), width),
    ];
    let rails = Rails::from_segments(&doc, &doc.bonds[0], strokes.into_iter());
    let gaps = gaps_with_rails(
        &doc,
        &crate::rear_opacity::Paint::new(&doc),
        |_, _| false,
        &[Some(rails), None],
    );
    let outer = cut(
        vec![Primitive::Line(strokes[0].0, strokes[0].1, width)],
        &gaps[0],
    );
    assert!(matches!(outer.as_slice(), [Primitive::Line(a, b, _)]
        if *a == strokes[0].0 && *b == strokes[0].1));
    let inner = cut(
        vec![Primitive::Line(strokes[1].0, strokes[1].1, width)],
        &gaps[0],
    );
    assert_eq!(inner.len(), 2);
    assert!(
        inner
            .iter()
            .all(|part| matches!(part, Primitive::Line(a, b, _)
        if crate::graphics::segment_distance(Point::new(20., 12.), *a, *b) > width))
    );
}
