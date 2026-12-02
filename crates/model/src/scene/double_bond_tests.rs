use super::*;
use crate::bonds::DoublePosition;

fn chain(points: &[(f32, f32)], edges: &[(usize, usize, u8)]) -> Document {
    let mut doc = Document::default();
    let ids: Vec<_> = points
        .iter()
        .map(|&(x, y)| doc.add_atom("C", Point::new(x, y)))
        .collect();
    for &(a, b, order) in edges {
        doc.add_bond(ids[a], ids[b], order, "plain");
    }
    doc
}

/// Euclidean distance to the measured glyph's conservative ink silhouette,
/// independent of the renderer's ray/box intersection arithmetic.
fn glyph_distance(point: Point, ((lo, hi), radius): ((Point, Point), f32)) -> f32 {
    let x = (point.x - (lo.x + hi.x) * 0.5).abs() - (hi.x - lo.x) * 0.5 + radius;
    let y = (point.y - (lo.y + hi.y) * 0.5).abs() - (hi.y - lo.y) * 0.5 + radius;
    x.max(0.).hypot(y.max(0.)) + x.max(y).min(0.) - radius
}

fn rotated_carbonyl(degrees: f32, reversed: bool) -> Document {
    let mut doc = chain(&[(0., 0.), (42., 0.)], &[(0, 1, 2)]);
    doc.atoms[1].element = "O".into();
    doc.drawing_style.font_family = "Liberation Sans".into();
    if reversed {
        doc.bonds[0].reverse();
    }
    let ids = doc.all_ids();
    crate::editing::transform_about(&mut doc, &ids, Point::default(), 1., degrees);
    doc
}

fn rendered_double_rails(doc: &Document) -> Vec<(Point, Point, f32)> {
    let rails: Vec<_> = primitives(doc)
        .into_iter()
        .filter_map(|part| match part {
            Primitive::Line(a, b, width) => Some((a, b, width)),
            _ => None,
        })
        .collect();
    assert_eq!(
        rails.len(),
        2,
        "The full scene must retain both double rails"
    );
    rails
}

#[test]
fn rotating_carbonyl_rails_do_not_stop_at_empty_oxygen_box_corners() {
    crate::atom_labels::test_support::with_fonts(|| {
        for reversed in [false, true] {
            for degrees in (0..360).step_by(15) {
                let doc = rotated_carbonyl(degrees as f32, reversed);
                assert!(
                    (doc.atoms[0].position.distance(doc.atoms[1].position) - 42.).abs() < 0.001
                );
                let oxygen = &doc.atoms[1];
                let shapes = atom_label_ink_shapes(oxygen, &doc);
                assert_eq!(shapes.len(), 1, "The fixture must have just the O glyph");
                let shape = shapes[0];
                assert!(shape.1 > 5., "The pinned O must have rounded corners");
                let saved = doc.clone();
                let rails = rendered_double_rails(&doc);
                let margin = doc.drawing_style.world(doc.drawing_style.margin_width_pt);
                for (a, b, width) in rails {
                    let end = if a.distance(oxygen.position) < b.distance(oxygen.position) {
                        a
                    } else {
                        b
                    };
                    let distance = glyph_distance(end, shape);
                    assert!(
                        distance <= margin + width * 0.5 + 0.15,
                        "Excess O gap: angle={degrees}, reversed={reversed}, distance={distance}, margin={margin}, width={width}"
                    );
                    assert!(
                        distance >= width * 0.5 - 0.03,
                        "The round rail cap overlaps O ink: angle={degrees}, reversed={reversed}"
                    );
                }
                assert_eq!(doc, saved, "Rendering must leave the bond geometry intact");
            }
        }
    });
}

#[test]
fn rotating_double_rails_keep_both_round_and_rectangular_labels_clear() {
    crate::atom_labels::test_support::with_fonts(|| {
        for first in ["O", "N"] {
            for degrees in (0..360).step_by(15) {
                let mut doc = chain(&[(0., 0.), (70., 0.)], &[(0, 1, 2)]);
                doc.atoms[0].element = first.into();
                doc.atoms[1].element = "O".into();
                doc.drawing_style.font_family = "Liberation Sans".into();
                let ids = doc.all_ids();
                crate::editing::transform_about(
                    &mut doc,
                    &ids,
                    Point::default(),
                    1.,
                    degrees as f32,
                );
                let first_shapes = atom_label_ink_shapes(&doc.atoms[0], &doc);
                if first == "N" {
                    assert!(first_shapes.iter().all(|(_, radius)| *radius < 0.1));
                }
                let shapes: Vec<_> = first_shapes
                    .into_iter()
                    .chain(atom_label_ink_shapes(&doc.atoms[1], &doc))
                    .collect();
                let rails = rendered_double_rails(&doc);
                // Sampling each actual scene stroke also covers its round caps.
                // Unlike a length invariant, this remains valid for upright N/O
                // glyphs whose visible outlines change with the bond direction.
                for (a, b, width) in rails {
                    for step in 0..=200 {
                        let t = step as f32 / 200.;
                        let point = a.offset((b.x - a.x) * t, (b.y - a.y) * t);
                        for &shape in &shapes {
                            assert!(
                                glyph_distance(point, shape) >= width * 0.5 - 0.03,
                                "Rail ink overlaps {first}=O label: angle={degrees}, point={point:?}"
                            );
                        }
                    }
                }
            }
        }
    });
}

#[test]
fn rotating_carbonyl_visible_rail_tips_remain_mechanism_arrow_targets() {
    crate::atom_labels::test_support::with_fonts(|| {
        for reversed in [false, true] {
            for degrees in [0., 15., 30., 45., 60., 75., 90., 135., 225., 315.] {
                let doc = rotated_carbonyl(degrees, reversed);
                let oxygen = &doc.atoms[1];
                let boxes = atom_label_ink_boxes(oxygen, &doc);
                for (a, b, _) in rendered_double_rails(&doc) {
                    let (tip, other) = if a.distance(oxygen.position) < b.distance(oxygen.position)
                    {
                        (a, b)
                    } else {
                        (b, a)
                    };
                    // Use real scene ink just inside the round cap, rather than
                    // guessing where the end should be from clipping helpers.
                    let step = 0.1 / tip.distance(other);
                    let point = tip.offset((other.x - tip.x) * step, (other.y - tip.y) * step);
                    assert!(boxes.iter().all(|(lo, hi)| {
                        point.x < lo.x || point.x > hi.x || point.y < lo.y || point.y > hi.y
                    }));
                    let picked = crate::arrow_anchors::pick(&doc, point, 0.02);
                    assert!(
                        matches!(
                            picked,
                            Some(crate::arrow_anchors::Pick::Bond { a: 1, b: 2, .. })
                        ),
                        "Visible C=O tip was not a bond target: angle={degrees}, reversed={reversed}, point={point:?}, picked={picked:?}"
                    );
                }
            }
        }
    });
}

#[test]
fn rotating_carbonyl_small_margins_keep_label_box_ownership() {
    crate::atom_labels::test_support::with_fonts(|| {
        for margin in [0., 0.001, 0.2] {
            for degrees in (0..360).step_by(15) {
                let mut doc = rotated_carbonyl(degrees as f32, false);
                doc.drawing_style.margin_width_pt = margin;
                let oxygen = &doc.atoms[1];
                let boxes = atom_label_ink_boxes(oxygen, &doc);
                for (a, b, _) in rendered_double_rails(&doc) {
                    for step in 0..=200 {
                        let t = step as f32 / 200.;
                        let point = a.offset((b.x - a.x) * t, (b.y - a.y) * t);
                        assert!(
                            boxes.iter().all(|(lo, hi)| {
                                point.x <= lo.x + 0.01
                                    || point.x >= hi.x - 0.01
                                    || point.y <= lo.y + 0.01
                                    || point.y >= hi.y - 0.01
                            }),
                            "A rail center entered label-owned ink bounds: angle={degrees}, margin={margin}, point={point:?}"
                        );
                    }
                }
                let (lo, hi) = boxes[0];
                let inset = (hi.x - lo.x).min(hi.y - lo.y) * 0.02;
                let corner = lo.offset(inset, inset);
                assert!(glyph_distance(corner, atom_label_ink_shapes(oxygen, &doc)[0]) > 0.);
                assert!(matches!(
                    crate::arrow_anchors::pick(&doc, corner, 0.02),
                    Some(crate::arrow_anchors::Pick::Atom(2))
                ));
            }
        }
    });
}

#[test]
fn chain_doubles_count_substituents_and_respect_the_style_and_explicit_positions() {
    // E-but-2-ene has one substituent on each side. ChemDraw selects the
    // negative side of the stored endpoint order, independent of atom IDs.
    let mut doc = chain(
        &[(0., 0.), (42., 0.), (-21., -36.), (63., 36.), (-21., 36.)],
        &[(0, 1, 2), (0, 2, 1), (1, 3, 1)],
    );
    assert_eq!(
        effective_double_position(&doc, &doc.bonds[0]),
        DoublePosition::Left
    );
    let mut reversed = doc.bonds[0].clone();
    reversed.reverse();
    assert_eq!(
        effective_double_position(&doc, &reversed),
        DoublePosition::Left
    );
    // Two methyl groups below the alkene beat the single methyl above it.
    doc.add_bond(doc.atoms[0].id, doc.atoms[4].id, 1, "plain");
    assert_eq!(
        effective_double_position(&doc, &doc.bonds[0]),
        DoublePosition::Right
    );
    assert_eq!(
        effective_double_position(&doc, &reversed),
        DoublePosition::Left
    );
    doc.bonds[0].order = 7;
    assert_eq!(
        effective_double_position(&doc, &doc.bonds[0]),
        DoublePosition::Right
    );
    doc.drawing_style.center_chain_double_bonds = true;
    assert_eq!(
        effective_double_position(&doc, &doc.bonds[0]),
        DoublePosition::Center
    );
    for position in [
        DoublePosition::Left,
        DoublePosition::Right,
        DoublePosition::Center,
    ] {
        doc.bonds[0].double_position = position;
        assert_eq!(effective_double_position(&doc, &doc.bonds[0]), position);
    }
}

#[test]
fn terminal_carbon_doubles_offset_but_heteroatoms_and_labels_stay_centered() {
    for element in ["C", "O", "N", "S"] {
        let mut doc = chain(&[(0., 0.), (42., 0.), (-21., 36.)], &[(0, 1, 2), (0, 2, 1)]);
        doc.atoms[1].element = element.into();
        assert_eq!(
            effective_double_position(&doc, &doc.bonds[0]),
            if element == "C" {
                DoublePosition::Right
            } else {
                DoublePosition::Center
            },
            "terminal {element}"
        );
        doc.atoms[1].display.carbons = Some(crate::atom_labels::Carbons::All);
        assert_eq!(
            effective_double_position(&doc, &doc.bonds[0]),
            DoublePosition::Center
        );
    }
    let mut doc = chain(&[(0., 0.), (42., 0.), (-21., 36.)], &[(0, 1, 2), (0, 2, 1)]);
    let mut reversed = doc.bonds[0].clone();
    reversed.reverse();
    assert_eq!(
        effective_double_position(&doc, &reversed),
        DoublePosition::Left
    );
    doc.drawing_style.center_chain_double_bonds = true;
    assert_eq!(
        effective_double_position(&doc, &doc.bonds[0]),
        DoublePosition::Center
    );
    doc.drawing_style.center_chain_double_bonds = false;
    doc.bonds[0].order = 3;
    doc.atoms[1].element = "N".into();
    assert_eq!(
        effective_double_position(&doc, &doc.bonds[0]),
        DoublePosition::Center
    );
}

#[test]
fn explicit_terminal_hydrogens_do_not_count_as_alkene_substituents() {
    // Explicit H positions must not outvote the heavy substituent, even when
    // both are drawn on the opposite side of the alkene axis.
    let mut doc = chain(
        &[(0., 0.), (42., 0.), (-21., 36.), (63., -36.), (21., -36.)],
        &[(0, 1, 2), (0, 2, 1), (1, 3, 1), (1, 4, 1)],
    );
    doc.atoms[3].element = "H".into();
    doc.atoms[4].element = "H".into();
    assert_eq!(
        effective_double_position(&doc, &doc.bonds[0]),
        DoublePosition::Right
    );
    doc.atoms[1].element = "N".into();
    assert_eq!(
        effective_double_position(&doc, &doc.bonds[0]),
        DoublePosition::Center
    );
}

#[test]
fn non_covalent_neighbors_leave_terminal_carbonyls_centered() {
    for (order, display) in [(0, "dotted"), (5, "plain")] {
        let mut doc = chain(
            &[(0., 0.), (42., 0.), (-21., -36.), (-21., 36.), (63., 36.)],
            &[(0, 1, 2), (0, 2, 1), (0, 3, 1)],
        );
        doc.atoms[1].element = "O".into();
        doc.atoms[4].element = "N".into();
        doc.atoms[4].label_h = 1;
        // An N-H···O interaction must not make acetone's oxygen substituted.
        doc.add_bond(doc.atoms[4].id, doc.atoms[1].id, order, display);
        assert_eq!(
            effective_double_position(&doc, &doc.bonds[0]),
            DoublePosition::Center,
            "non-covalent order {order}"
        );
    }
}

#[test]
fn non_covalent_neighbors_do_not_vote_on_chain_double_side() {
    for (order, display) in [(0, "dotted"), (5, "plain")] {
        let mut doc = chain(
            &[(0., 0.), (42., 0.), (-21., -36.), (63., 36.), (21., 36.)],
            &[(0, 1, 2), (0, 2, 1), (1, 3, 1)],
        );
        doc.atoms[4].element = "N".into();
        doc.add_bond(doc.atoms[0].id, doc.atoms[4].id, order, display);
        assert_eq!(
            effective_double_position(&doc, &doc.bonds[0]),
            DoublePosition::Left,
            "non-covalent order {order}"
        );
    }
}

#[test]
fn non_covalent_neighbors_do_not_trim_an_explicit_carbonyl_offset() {
    for (order, display) in [(0, "dotted"), (5, "plain")] {
        let mut doc = chain(&[(0., 0.), (42., 0.), (-21., 36.)], &[(0, 1, 2), (0, 2, 1)]);
        doc.atoms[1].element = "O".into();
        doc.bonds[0].double_position = DoublePosition::Right;
        let donor = doc.add_atom("N", Point::new(63., 36.));
        let expected = bond_rails(&FaceIndex::new(&doc), &doc.bonds[0])[1].trim;
        assert_eq!(expected.1, 0.);
        doc.add_bond(donor, doc.atoms[1].id, order, display);
        assert_eq!(
            bond_rails(&FaceIndex::new(&doc), &doc.bonds[0])[1].trim,
            expected,
            "non-covalent order {order}"
        );
    }
}

#[test]
fn unsubstituted_ethene_stays_centered() {
    let doc = chain(&[(0., 0.), (42., 0.)], &[(0, 1, 2)]);
    assert_eq!(
        effective_double_position(&doc, &doc.bonds[0]),
        DoublePosition::Center
    );
}

#[test]
fn attached_ring_center_takes_precedence_over_the_substituent_majority() {
    // A six-ring above a styryl alkene, joined through a single bond. Two
    // substituents below would otherwise select the opposite side.
    let doc = chain(
        &[
            (0., 0.),
            (42., 0.),
            (-21., -36.),
            (63., 36.),
            (-21., 36.),
            (-63., -36.),
            (-84., -72.),
            (-63., -108.),
            (-21., -108.),
            (0., -72.),
        ],
        &[
            (0, 1, 2),
            (0, 2, 1),
            (1, 3, 1),
            (0, 4, 1),
            (2, 5, 1),
            (5, 6, 2),
            (6, 7, 1),
            (7, 8, 2),
            (8, 9, 1),
            (9, 2, 2),
        ],
    );
    assert_eq!(
        effective_double_position(&doc, &doc.bonds[0]),
        DoublePosition::Left
    );
}

fn fused() -> Document {
    chain(
        &[
            (0., 0.),
            (42., 0.),
            (55., -40.),
            (21., -64.),
            (-13., -40.),
            (63., 36.),
            (42., 72.),
            (0., 72.),
            (-21., 36.),
        ],
        &[
            (0, 1, 2),
            (1, 2, 1),
            (2, 3, 2),
            (3, 4, 1),
            (4, 0, 1),
            (1, 5, 1),
            (5, 6, 2),
            (6, 7, 1),
            (7, 8, 2),
            (8, 0, 1),
        ],
    )
}

#[test]
fn fusion_doubles_prefer_unsaturation_then_six_members() {
    let mut doc = fused();
    assert_eq!(
        effective_double_position(&doc, &doc.bonds[0]),
        DoublePosition::Right
    );
    doc.bonds[8].order = 1;
    // Equal counts still prefer the six-ring, over the old smallest five-ring.
    assert_eq!(
        effective_double_position(&doc, &doc.bonds[0]),
        DoublePosition::Right
    );
    doc.bonds[6].order = 1;
    assert_eq!(
        effective_double_position(&doc, &doc.bonds[0]),
        DoublePosition::Left
    );
    // Aromatic bonds contribute to the same count as Kekule doubles.
    doc.bonds[6].order = 4;
    doc.bonds[8].order = 4;
    assert_eq!(
        effective_double_position(&doc, &doc.bonds[0]),
        DoublePosition::Right
    );
}

#[test]
fn small_ring_inner_rail_endpoints_follow_bisectors_and_large_rings_keep_their_trim() {
    for (size, alternating) in [(3, false), (4, false), (5, false), (6, false), (6, true)] {
        let mut doc = Document::default();
        let half_angle = std::f32::consts::PI / size as f32;
        let radius = 21. / half_angle.sin();
        let ids: Vec<_> = (0..size)
            .map(|i| {
                let angle = -std::f32::consts::FRAC_PI_2 - half_angle + 2. * half_angle * i as f32;
                doc.add_atom(
                    "C",
                    Point::new(
                        21. + radius * angle.cos(),
                        radius * half_angle.cos() + radius * angle.sin(),
                    ),
                )
            })
            .collect();
        for i in 0..size {
            doc.add_bond(
                ids[i],
                ids[(i + 1) % size],
                if i == 0 || alternating && i % 2 == 0 {
                    2
                } else {
                    1
                },
                "plain",
            );
        }
        let spacing = doc.drawing_style.bond_length_world * doc.drawing_style.bond_spacing_ratio;
        let theta = std::f32::consts::PI - 2. * half_angle;
        let trim = if size <= 4 {
            spacing / (theta / 2.).tan()
        } else {
            spacing * 0.75
        };
        let expected = (Point::new(trim, spacing), Point::new(42. - trim, spacing));
        assert!(
            primitives(&doc)
                .iter()
                .any(|p| matches!(p, Primitive::Line(a, b, _)
            if a.distance(expected.0) < 0.001 && b.distance(expected.1) < 0.001)),
            "{size}-ring rail missed angle bisectors"
        );
    }
}

fn kekule_hexagon(elements: [&str; 2], style: crate::style::DrawingStyle) -> Document {
    let mut doc = Document {
        drawing_style: style,
        ..Document::default()
    };
    let length = doc.drawing_style.bond_length_world;
    let ids = crate::editing::ring(&mut doc, Point::default(), 6, false, length);
    for (index, id) in ids.into_iter().enumerate() {
        let atom = doc.atom_mut(id).unwrap();
        atom.element = elements[index % 2].into();
        atom.no_implicit = atom.element != "C";
        let position = atom.position;
        if atom.element == "P" {
            for angle in [-40_f32, 40.] {
                let (sin, cos) = angle.to_radians().sin_cos();
                let chlorine = doc.add_atom(
                    "Cl",
                    position.offset(
                        position.x * cos - position.y * sin,
                        position.x * sin + position.y * cos,
                    ),
                );
                doc.add_bond(id, chlorine, 1, "plain");
            }
        }
    }
    for index in [0, 2, 4] {
        doc.bonds[index].order = 2;
    }
    doc
}

#[test]
fn kekule_heterocycles_keep_two_visible_rails_in_acs_styles() {
    use crate::arrow_anchors::{self, Pick};

    crate::atom_labels::test_support::with_fonts(|| {
        for preset in [
            include_str!("../../../../presets/drawing/acs-document-1996.reshiki-style"),
            include_str!("../../../../presets/drawing/acs-guidance.reshiki-style"),
        ] {
            let mut style: crate::style::DrawingStyle = serde_json::from_str(preset).unwrap();
            style.font_family = "Liberation Sans".into();
            for elements in [["P", "N"], ["C", "N"], ["B", "N"], ["C", "C"]] {
                let original = kekule_hexagon(elements, style.clone());
                for degrees in [0., 15., 30., 60., 105.] {
                    for reverse in [false, true] {
                        let mut doc = original.clone();
                        let ids = doc.all_ids();
                        crate::editing::transform_about(
                            &mut doc,
                            &ids,
                            Point::default(),
                            1.,
                            degrees,
                        );
                        if reverse {
                            for bond in &mut doc.bonds {
                                bond.reverse();
                            }
                        }
                        let opacity = crate::rear_opacity::Paint::new(&doc);
                        let parts = attachment_ink::rendered_bond_parts(&doc, &opacity);
                        let spacing = style.bond_length_world * style.bond_spacing_ratio;
                        for (index, bond) in
                            doc.bonds.iter().enumerate().filter(|(_, b)| b.order == 2)
                        {
                            let a = doc.atom(bond.a).unwrap();
                            let b = doc.atom(bond.b).unwrap();
                            let length = a.position.distance(b.position);
                            let ux = (b.position.x - a.position.x) / length;
                            let uy = (b.position.y - a.position.y) / length;
                            let across =
                                |p: Point| ux * (p.y - a.position.y) - uy * (p.x - a.position.x);
                            let inside = across(Point::default()).signum();
                            let context = (&style.name, elements, degrees, reverse, index);
                            let (first, last, width) = parts[index]
                                .iter()
                                .find_map(|part| match *part {
                                    Primitive::Line(first, last, width)
                                        if width > 0.
                                            && [first, last].into_iter().all(|p| {
                                                (across(p) - inside * spacing).abs() < 0.002
                                            }) =>
                                    {
                                        Some((first, last, width))
                                    }
                                    _ => None,
                                })
                                .unwrap_or_else(|| panic!("Missing inner rail for {context:?}"));
                            let covers_backbone = |points: &[Point]| {
                                points.iter().any(|&p| across(p) <= 0.002)
                                    && points.iter().any(|&p| across(p) >= -0.002)
                            };
                            assert!(
                                parts[index].iter().any(|part| match part {
                                    Primitive::Line(a, b, width) => {
                                        *width > 0.
                                            && a.distance(*b) > 0.1
                                            && covers_backbone(&[*a, *b])
                                    }
                                    Primitive::Polygon(points) => covers_backbone(points),
                                    Primitive::Path {
                                        commands,
                                        filled: true,
                                        ..
                                    } => {
                                        crate::graphics::flattened(commands)
                                            .iter()
                                            .any(|points| covers_backbone(points))
                                    }
                                    _ => false,
                                }),
                                "Missing backbone ink for {context:?}"
                            );
                            let painted = first.distance(last);
                            assert!(
                                painted >= length * 0.25,
                                "Short inner rail ({painted} / {length}) for {context:?}"
                            );
                            if elements == ["C", "C"] {
                                assert!(
                                    (painted - (length - 1.5 * spacing)).abs() < 0.002,
                                    "{context:?}"
                                );
                            }
                            for atom in [a, b] {
                                let half = width / 2. - 0.01;
                                for (lo, hi) in atom_label_ink_boxes(atom, &doc) {
                                    assert!(
                                        !crate::atom_labels::segment_hits_rect(
                                            first,
                                            last,
                                            lo.offset(-half, -half),
                                            hi.offset(half, half),
                                        ),
                                        "Inner rail overlaps its endpoint label for {context:?}"
                                    );
                                }
                            }
                            if elements == ["P", "N"] {
                                for t in [0.03, 0.97] {
                                    let p = first.lerp(last, t);
                                    assert!(
                                        matches!(
                                            arrow_anchors::pick(&doc, p, 0.1),
                                            Some(Pick::Bond { a, b, .. })
                                                if a == bond.a.min(bond.b) && b == bond.a.max(bond.b)
                                        ),
                                        "Mechanism arrow missed restored rail near t={t} for {context:?}"
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
    });
}

#[test]
fn labelled_chain_doubles_clip_offset_strokes_on_their_own_rays() {
    crate::atom_labels::test_support::with_fonts(|| {
        for (elements, minimum) in [(["P", "N"], 12.), (["N", "N"], 12.), (["C", "N"], 21.)] {
            let mut doc = chain(
                &[(0., 0.), (42., 0.), (-21., 36.), (63., 36.)],
                &[(0, 1, 2), (0, 2, 1), (1, 3, 1)],
            );
            doc.drawing_style.font_family = "Liberation Sans".into();
            for (atom, element) in doc.atoms.iter_mut().zip(elements) {
                atom.element = element.into();
                atom.no_implicit = true;
            }
            if elements[0] != "N" {
                let first = doc.atoms[0].id;
                let branch = doc.add_atom("C", Point::new(-21., -36.));
                doc.add_bond(first, branch, 1, "plain");
                if elements[0] == "P" {
                    let branch = doc.add_atom("C", Point::new(-42., 0.));
                    doc.add_bond(first, branch, 1, "plain");
                } else {
                    doc.atoms[3].element = "O".into();
                }
            }
            let bond = &doc.bonds[0];
            assert_eq!(effective_double_position(&doc, bond), DoublePosition::Right);
            let spacing =
                doc.drawing_style.bond_length_world * doc.drawing_style.bond_spacing_ratio;
            let rail = primitives(&doc).into_iter().find_map(|part| match part {
                Primitive::Line(a, b, _) if a.y == spacing && b.y == spacing => Some((a, b)),
                _ => None,
            });
            let (a, b) = rail.unwrap_or_else(|| panic!("Missing offset rail for {elements:?}"));
            assert!(
                a.distance(b) >= minimum,
                "Short offset rail for {elements:?}"
            );
        }
    });
}

#[test]
fn forced_carbonyl_side_rail_clips_on_its_own_ray() {
    crate::atom_labels::test_support::with_fonts(|| {
        for (reversed, side) in [(false, DoublePosition::Right), (true, DoublePosition::Left)] {
            let mut doc = rotated_carbonyl(35., reversed);
            doc.bonds[0].double_position = side;
            let bond = &doc.bonds[0];
            let (a, b) = doc.atom(bond.a).zip(doc.atom(bond.b)).unwrap();
            let rails = bond_rails(&FaceIndex::new(&doc), bond);
            let (start, end) = rails[1].points(a.position, b.position);
            let length = start.distance(end);
            let (dx, dy) = ((end.x - start.x) / length, (end.y - start.y) / length);
            let oxygen = &doc.atoms[1];
            let margin = doc
                .drawing_style
                .world(doc.drawing_style.margin_width_pt)
                .max(doc.drawing_style.line_width() / 2.);
            let ink = atom_label_ink_boxes(oxygen, &doc);
            assert!(!ink.is_empty());
            let (expected_start, expected_end) = if reversed {
                (label_end(start, dx, dy, &ink, length, margin), end)
            } else {
                (start, label_end(end, -dx, -dy, &ink, length, margin))
            };
            let painted = rendered_double_rails(&doc);
            assert!(
                painted
                    .iter()
                    .any(|(first, last, _)| first.distance(expected_start) < 0.002
                        && last.distance(expected_end) < 0.002),
                "Side rail at {side:?} must run from {expected_start:?} to {expected_end:?}: {painted:?}"
            );
        }
    });
}

#[test]
fn forced_terminal_offset_leaves_the_bare_end_untrimmed() {
    let mut doc = chain(&[(0., 0.), (42., 0.), (-21., 36.)], &[(0, 1, 2), (0, 2, 1)]);
    doc.bonds[0].double_position = DoublePosition::Right;
    let spacing = doc.drawing_style.bond_length_world * doc.drawing_style.bond_spacing_ratio;
    let end = Point::new(42., spacing);
    assert!(
        primitives(&doc)
            .iter()
            .any(|p| matches!(p, Primitive::Line(_, b, _) if b.distance(end) < 0.001))
    );
    let rails = bond_rails(&FaceIndex::new(&doc), &doc.bonds[0]);
    assert_eq!(rails[1].trim, (spacing * 0.75, 0.));
}

#[test]
fn ring_doubles_do_not_walk_long_substituents_for_an_opposite_ring() {
    // Cyclopentene whose double-bond carbons each carry a long chain below.
    let mut doc = chain(
        &[(0., 0.), (42., 0.), (55., -40.), (21., -64.), (-13., -40.)],
        &[(0, 1, 2), (1, 2, 1), (2, 3, 1), (3, 4, 1), (4, 0, 1)],
    );
    for (start, dx) in [(0, -1.), (1, 1.)] {
        let mut previous = doc.atoms[start].id;
        for i in 1..1000 {
            let next = doc.add_atom("C", Point::new(21. + dx * (21. + i as f32), 40.));
            doc.add_bond(previous, next, 1, "plain");
            previous = next;
        }
    }
    let before = RING_SEARCH_VISITS.with(std::cell::Cell::get);
    assert_eq!(
        effective_double_position(&doc, &doc.bonds[0]),
        DoublePosition::Left
    );
    assert!(RING_SEARCH_VISITS.with(std::cell::Cell::get) - before < 100);
}

#[test]
fn crowded_nitrogen_double_keeps_its_offset_stroke_without_a_backbone() {
    use crate::arrow_anchors::{self, Pick};

    crate::atom_labels::test_support::with_fonts(|| {
        let component = STYLE.bond_length_world * 0.75 * std::f32::consts::FRAC_1_SQRT_2;
        let mut doc = chain(&[(0., 0.), (component, component)], &[(0, 1, 2)]);
        doc.drawing_style.font_family = "Liberation Sans".into();
        for atom in &mut doc.atoms {
            atom.element = "N".into();
        }
        let bond = &mut doc.bonds[0];
        bond.double_position = DoublePosition::Right;
        let bond = &doc.bonds[0];
        assert_eq!(bond_segment(&doc, bond, None), None);

        let drawing = primitives(&doc);
        let rails: Vec<_> = drawing
            .iter()
            .filter_map(|part| match part {
                Primitive::Line(first, last, width) => Some((*first, *last, *width)),
                _ => None,
            })
            .collect();
        let [(first, last, width)] = rails.as_slice() else {
            panic!("Expected one surviving stroke, got {rails:?}");
        };
        let spacing = doc.drawing_style.bond_length_world * doc.drawing_style.bond_spacing_ratio;
        for p in [first, last] {
            assert!(((p.y - p.x) * std::f32::consts::FRAC_1_SQRT_2 - spacing).abs() < 0.002);
        }
        assert!(first.distance(*last) > *width);
        let tip = first.lerp(*last, 0.5);
        assert!(matches!(
            arrow_anchors::pick(&doc, tip, 0.1),
            Some(Pick::Bond { a, b, .. }) if (a, b) == (bond.a, bond.b)
        ));
        let on_backbone = tip.lerp(Point::new(tip.y, tip.x), 0.5);
        assert!(!matches!(
            arrow_anchors::pick(&doc, on_backbone, 0.1),
            Some(Pick::Bond { .. })
        ));
    });
}

#[test]
fn labelled_double_preserves_bold_and_dashed_secondary_strokes() {
    use crate::graphics::{LinePattern, PathCommand};

    crate::atom_labels::test_support::with_fonts(|| {
        let mut doc = rotated_carbonyl(35., false);
        for atom in &mut doc.atoms {
            atom.element = "N".into();
            atom.no_implicit = true;
        }
        doc.bonds[0].double_position = DoublePosition::Right;
        for display in ["bold", "dashed"] {
            doc.bonds[0].secondary_display = Some(display.into());
            let drawing = primitives(&doc);
            assert!(drawing.iter().any(|part| matches!(part,
                Primitive::Line(a, b, width) if *width > 0. && a.distance(*b) > 0.1
            )));
            let (first, last, width) = drawing
                .iter()
                .find_map(|part| match (display, part) {
                    ("bold", Primitive::Polygon(vertices)) => {
                        let [a, b, c, d] = vertices.as_slice() else {
                            return None;
                        };
                        Some((a.lerp(*d, 0.5), b.lerp(*c, 0.5), a.distance(*d)))
                    }
                    (
                        "dashed",
                        Primitive::Path {
                            commands,
                            style,
                            filled: false,
                        },
                    ) if style.pattern == LinePattern::Dashed => {
                        let [PathCommand::Move(first), PathCommand::Line(last)] =
                            commands.as_slice()
                        else {
                            return None;
                        };
                        Some((*first, *last, style.width()))
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("Expected a {display} secondary stroke"));
            let style = &doc.drawing_style;
            let expected_width = if display == "bold" {
                style.world(style.bold_width_pt)
            } else {
                style.line_width()
            };
            assert!((width - expected_width).abs() < 0.002);
            assert!(first.distance(last) > width);

            let [a, b] = doc.atoms.as_slice() else {
                unreachable!()
            };
            let spacing = style.bond_length_world * style.bond_spacing_ratio;
            let (sin, cos) = 35_f32.to_radians().sin_cos();
            let shift = |p: Point| p.offset(-sin * spacing, cos * spacing);
            let margin = style.world(style.margin_width_pt).max(width / 2.);
            for (atom, painted, dx, dy) in [(a, first, cos, sin), (b, last, -cos, -sin)] {
                let origin = shift(atom.position);
                let expected = label_end(
                    origin,
                    dx,
                    dy,
                    &atom_label_ink_boxes(atom, &doc),
                    a.position.distance(b.position),
                    margin,
                );
                assert!(
                    origin.distance(expected) > width,
                    "The {display} rail must need clipping"
                );
                assert!(
                    painted.distance(expected) < 0.002,
                    "{display}: {painted:?} vs {expected:?}"
                );
            }
        }
    });
}

#[test]
fn pyridinium_inner_rail_clears_the_printed_charge() {
    crate::atom_labels::test_support::with_fonts(|| {
        let style = crate::style::DrawingStyle {
            font_family: "Liberation Sans".into(),
            ..Default::default()
        };
        let mut doc = kekule_hexagon(["C", "C"], style);
        let nitrogen = doc.bonds[0].a;
        let atom = doc.atom_mut(nitrogen).unwrap();
        atom.element = "N".into();
        atom.charge = 1;
        atom.explicit_h = 1;
        atom.no_implicit = true;
        let ids = doc.all_ids();
        crate::editing::transform_about(&mut doc, &ids, Point::default(), 1., 120.);

        let charge_runs: Vec<_> = atom_label_runs(doc.atom(nitrogen).unwrap(), &doc)
            .into_iter()
            .filter(|run| matches!(run, Primitive::Text { text, .. } if text == "+"))
            .collect();
        let charge = label_ink_boxes(&charge_runs);
        assert!(!charge.is_empty(), "The pyridinium charge must be visible");

        let inner_rail = |doc: &Document| {
            let bond = &doc.bonds[0];
            let a = doc.atom(bond.a).unwrap().position;
            let b = doc.atom(bond.b).unwrap().position;
            let paint = crate::rear_opacity::Paint::new(doc);
            attachment_ink::rendered_bond_parts(doc, &paint)[0]
                .iter()
                .find_map(|part| match *part {
                    Primitive::Line(first, last, width)
                        if crate::graphics::segment_distance(first, a, b) > width =>
                    {
                        Some((first, last, width))
                    }
                    _ => None,
                })
                .expect("Visible inner rail")
        };
        assert!(bond_segment(&doc, &doc.bonds[0], None).is_some());
        let (start, end, width) = inner_rail(&doc);
        assert!(start.distance(end) > width);
        doc.atom_mut(nitrogen).unwrap().display.hide_charge = true;
        let (uncut_start, uncut_end, _) = inner_rail(&doc);
        let length = uncut_start.distance(uncut_end);
        let (dx, dy) = (
            (uncut_end.x - uncut_start.x) / length,
            (uncut_end.y - uncut_start.y) / length,
        );
        let margin = doc
            .drawing_style
            .world(doc.drawing_style.margin_width_pt)
            .max(width / 2.);
        let charge_end = label_end(uncut_start, dx, dy, &charge, length, margin);
        assert!(
            uncut_start.distance(charge_end) > width,
            "Charge must shorten the rail"
        );
        assert!(start.distance(charge_end) < 0.002);
        assert!(end.distance(uncut_end) < 0.002);
    });
}
