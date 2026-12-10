use super::*;
use crate::{graphics::PathCommand, palette::Color};

fn c60() -> Document {
    Document::from_json(include_bytes!(
        "../../../../tests/fixtures/projected-double-bonds/c60-crossings.rsk"
    ))
    .unwrap()
}

fn cage_lines(parts: &[Primitive]) -> Vec<(usize, Point, Point, Color, f32)> {
    parts
        .iter()
        .enumerate()
        .flat_map(|(index, part)| match part {
            Primitive::Path {
                commands,
                style,
                filled: false,
            } if matches!(style.stroke, Color::Ink | Color::Custom([154, 154, 154])) => commands
                .as_chunks::<2>()
                .0
                .iter()
                .filter_map(|pair| match pair {
                    [PathCommand::Move(a), PathCommand::Line(b)] => {
                        Some((index, *a, *b, style.stroke, style.width()))
                    }
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        })
        .collect()
}

#[test]
fn a_foreign_bond_brought_in_front_cuts_and_paints_above_c60() {
    let original = c60();
    let (_, a, b, _, _) = cage_lines(&primitives(&original))
        .into_iter()
        .filter(|(_, a, b, color, _)| *color == Color::Ink && a.distance(*b) > 20.)
        .max_by(|(_, a, b, _, _), (_, c, d, _, _)| a.distance(*b).total_cmp(&c.distance(*d)))
        .unwrap();
    let at = a.lerp(b, 0.5);
    let length = a.distance(b);
    let (x, y) = ((a.y - b.y) / length, (b.x - a.x) / length);
    let mut doc = original;
    let first = doc.add_atom("C", at.offset(-x * 18., -y * 18.));
    let last = doc.add_atom("C", at.offset(x * 18., y * 18.));
    doc.add_bond(first, last, 1, "plain");
    let bond = doc.bonds.last_mut().unwrap();
    bond.z_order = 1;
    bond.color = Color::Custom([201, 20, 60]);

    for render in [primitives, vector_primitives] {
        let painted = render(&doc);
        let cage = cage_lines(&painted);
        let nearest = cage
            .iter()
            .map(|(_, a, b, _, width)| crate::graphics::segment_distance(at, *a, *b) - width * 0.5)
            .fold(f32::INFINITY, f32::min);
        let required = doc.drawing_style.line_width() * 0.5
            + doc
                .drawing_style
                .world(doc.drawing_style.crossing_clearance_pt);
        assert!(
            nearest >= required - 0.001,
            "foreground foreign bond must leave a real transparent gap in cage ink: {nearest}"
        );
        let foreign = painted
            .iter()
            .position(|part| match part {
                Primitive::Polyline { color, .. } => *color == Color::Custom([201, 20, 60]),
                Primitive::Path { style, .. } => style.stroke == Color::Custom([201, 20, 60]),
                _ => false,
            })
            .expect("foreign bond ink");
        assert!(
            cage.iter().all(|(index, ..)| *index < foreign),
            "Bring to front must paint the foreign bond after the cage"
        );
    }
    let svg = svg_of(&doc, vector_primitives(&doc), None);
    let foreign = svg.find("rgb(201,20,60)").expect("foreign SVG bond");
    for color in ["rgb(0,0,0)", "rgb(154,154,154)"] {
        assert!(
            svg.rfind(&format!("stroke=\"{color}\""))
                .is_some_and(|cage| cage < foreign),
            "SVG must preserve cage-before-foreground paint order"
        );
    }
}
