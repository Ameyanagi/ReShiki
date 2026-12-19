use super::*;
#[test]
fn aromatic_circle_tilts_with_ring_without_losing_radius_or_connectivity() {
    let mut doc = Document::default();
    let ids = crate::editing::ring(&mut doc, Point::default(), 6, true, 5.);
    let original = circles(&doc);
    let radius = original[0].radius;
    let bonds = doc.bonds.clone();
    crate::projection::tilt(&mut doc, &ids, 60., true);
    let tilted = circles(&doc);
    assert_eq!(tilted.len(), 1);
    assert!((tilted[0].radius - radius).abs() < 0.001);
    let ellipse = tilted[0].graphic();
    // Measure the ellipse itself: drawing bounds also include the stroke
    // and Bézier control points, which are not its projected radii.
    let width = ellipse.axis_x.x.hypot(ellipse.axis_y.x);
    let height = ellipse.axis_x.y.hypot(ellipse.axis_y.y);
    assert!((height / width - 0.5).abs() < 0.001);
    assert_eq!(doc.bonds, bonds);
}

#[test]
fn resizing_a_substituent_about_its_ring_atom_keeps_the_projected_ellipse() {
    let mut source = Document::default();
    let ring = crate::editing::ring(&mut source, Point::default(), 5, true, 5.);
    let anchor = ring[0];
    let start = source.atom(anchor).unwrap().position;
    let tip = source.add_atom("C", start.offset(42., 0.));
    source.add_bond(anchor, tip, 1, "plain");
    let all = source.all_ids();
    crate::projection::tilt(&mut source, &all, 65., false);
    let pivot = source.atom(anchor).unwrap();
    let end = source.atom(tip).unwrap();
    let ellipse = &circles(&source)[0];
    assert!(ellipse.projected_axes.is_some() && pivot.depth.abs() > 1.);

    for (ids, scale) in [([anchor, tip], 0.16), ([tip, anchor], 1.5)] {
        let mut doc = source.clone();
        crate::editing::transform_about(&mut doc, &ids, pivot.position, scale, 0.);
        assert_eq!(circles(&doc)[0].graphic(), ellipse.graphic());
        assert_eq!(doc.atom(anchor), Some(pivot));
        let moved = doc.atom(tip).unwrap();
        let expected = pivot.position.lerp(end.position, scale);
        assert!(moved.position.distance(expected) < 0.001);
        assert!((moved.depth - pivot.depth - (end.depth - pivot.depth) * scale).abs() < 0.001);
        assert_eq!(doc.bonds, source.bonds);
    }
}
