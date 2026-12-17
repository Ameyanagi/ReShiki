use super::{Document, Point, Primitive, primitives};
use crate::{
    canvas_theme::CanvasTheme,
    document::{Annotation, TextboxBackground},
    graphics::{Effects, Graphic, GraphicKind, GraphicStyle, PathCommand},
    palette::Color,
    typography::{TextFormat, layout},
};

const FILL: Color = Color::Custom([220, 230, 240]);

fn caption(angle: f32, background: Option<TextboxBackground>) -> Annotation {
    Annotation {
        id: 1,
        position: Point::new(10., 20.),
        text: "hν, 25 °C".into(),
        format: TextFormat::default(),
        angle,
        background,
    }
}

/// A fill-only background, as the text panel's fill swatch writes one: the
/// border starts at zero width, so the box paints its fill and nothing else.
fn fill_only(fill: Color, padding_pt: f32) -> TextboxBackground {
    TextboxBackground {
        style: GraphicStyle {
            fill: Some(fill),
            width_pt: 0.,
            ..Default::default()
        },
        padding_pt,
    }
}

/// The corners a path's commands reach, in command order.
fn corners(commands: &[PathCommand]) -> Vec<Point> {
    commands.iter().flat_map(|c| c.points()).collect()
}

fn near(a: Point, b: Point) -> bool {
    a.distance(b) < 1e-3
}

fn same_corners(mut got: Vec<Point>, mut want: Vec<Point>) {
    got.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    want.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    assert_eq!(got.len(), want.len());
    for (got, want) in got.iter().zip(&want) {
        assert!(near(*got, *want), "{got:?} against {want:?}");
    }
}

/// The filled path a backgrounded annotation's box draws, its fill, and the
/// index the first text run must come after.
fn background_path(drawn: &[Primitive]) -> (Vec<Point>, Option<Color>, usize) {
    let index = drawn
        .iter()
        .position(|p| matches!(p, Primitive::Path { filled: true, .. }))
        .expect("a background draws a filled box");
    let Primitive::Path {
        commands, style, ..
    } = &drawn[index]
    else {
        unreachable!()
    };
    // The text follows the box, either as bare runs or as one turned group.
    let first_text = drawn[index + 1..]
        .iter()
        .position(|p| match p {
            Primitive::Text { .. } => true,
            Primitive::Rotated { primitives, .. } => primitives
                .iter()
                .any(|p| matches!(p, Primitive::Text { .. })),
            _ => false,
        })
        .map(|offset| index + 1 + offset)
        .expect("the text follows the box");
    (corners(commands), style.fill, first_text)
}

#[test]
fn an_annotation_without_a_background_draws_exactly_what_it_drew_before() {
    // Parity with the scene before the field existed: text runs alone, and
    // no box primitive anywhere.
    let mut doc = Document::default();
    doc.annotations.push(caption(0., None));
    let drawn = primitives(&doc);
    assert!(!drawn.is_empty());
    assert!(
        drawn.iter().all(|p| matches!(p, Primitive::Text { .. })),
        "{drawn:?}"
    );
}

#[test]
fn a_backgrounded_annotation_paints_its_fill_behind_the_text() {
    let mut doc = Document::default();
    doc.annotations.push(caption(0., Some(fill_only(FILL, 6.))));
    let drawn = primitives(&doc);
    let (corners, fill, text_index) = background_path(&drawn);
    assert_eq!(fill, Some(FILL));

    // The box is the text's minimal bounding box grown by the padding on
    // every side, in world units like the layout it surrounds.
    let a = &doc.annotations[0];
    let l = layout(&a.text, &a.format);
    let pad = crate::style::DEFAULT.world(6.);
    let from = a.position.offset(-pad, -pad);
    let to = a.position.offset(l.width + pad, l.height + pad);
    same_corners(
        corners,
        vec![from, Point::new(to.x, from.y), to, Point::new(from.x, to.y)],
    );

    // The box lies beneath the glyphs: every text run comes after it.
    assert!(drawn[text_index..].iter().all(|p| match p {
        Primitive::Text { .. } => true,
        Primitive::Rotated { .. } => false,
        _ => false,
    }));
}

#[test]
fn a_turned_annotation_turns_its_box_about_the_text_centre() {
    let mut doc = Document::default();
    doc.annotations
        .push(caption(90., Some(fill_only(FILL, 4.))));
    let drawn = primitives(&doc);
    let (corners, _, _) = background_path(&drawn);

    let a = &doc.annotations[0];
    let l = layout(&a.text, &a.format);
    let pad = crate::style::DEFAULT.world(4.);
    let pivot = a.position.offset(l.width / 2., l.height / 2.);
    let from = a.position.offset(-pad, -pad);
    let to = a.position.offset(l.width + pad, l.height + pad);
    // The upright corners turn about the same pivot the runs turn about.
    same_corners(
        corners,
        [
            from.turned(pivot, 90.),
            Point::new(to.x, from.y).turned(pivot, 90.),
            to.turned(pivot, 90.),
            Point::new(from.x, to.y).turned(pivot, 90.),
        ]
        .to_vec(),
    );
    // The runs ride in a turned group about the same pivot.
    assert!(drawn.iter().any(
        |p| matches!(p, Primitive::Rotated { pivot: run_pivot, angle, .. }
            if *angle == 90. && near(*run_pivot, pivot))
    ));
}

#[test]
fn more_padding_grows_the_box_on_every_side() {
    let bounds_of = |padding_pt: f32| {
        let mut doc = Document::default();
        doc.annotations
            .push(caption(0., Some(fill_only(FILL, padding_pt))));
        let (corners, _, _) = background_path(&primitives(&doc));
        let (mut lo, mut hi) = (Point::new(f32::INFINITY, f32::INFINITY), Point::default());
        for p in &corners {
            lo = Point::new(lo.x.min(p.x), lo.y.min(p.y));
            hi = Point::new(hi.x.max(p.x), hi.y.max(p.y));
        }
        (lo, hi)
    };
    let (tight_lo, tight_hi) = bounds_of(0.);
    let (loose_lo, loose_hi) = bounds_of(10.);
    let grow = crate::style::DEFAULT.world(10.);
    assert!(near(loose_lo, tight_lo.offset(-grow, -grow)));
    assert!(near(loose_hi, tight_hi.offset(grow, grow)));
}

#[test]
fn a_paper_background_resolves_through_the_canvas_theme_like_a_rectangle() {
    // A textbox with a paper fill draws exactly the fill a paper-filled
    // rectangle draws, on either canvas.
    let mut light = Document::default();
    light
        .annotations
        .push(caption(0., Some(fill_only(Color::Paper, 2.))));
    let mut dark = light.clone();
    dark.canvas_theme = CanvasTheme::Dark;

    for doc in [&light, &dark] {
        let mut with_rectangle = doc.clone();
        with_rectangle.graphics.push(Graphic::dragged(
            2,
            GraphicKind::Rectangle,
            Point::new(10., 20.),
            Point::new(40., 32.),
            GraphicStyle {
                fill: Some(Color::Paper),
                ..Default::default()
            },
            Default::default(),
            false,
        ));
        let rectangle_fill = primitives(&with_rectangle)
            .into_iter()
            .find_map(|p| match p {
                Primitive::Path { style, filled, .. } if filled => Some(style.fill),
                _ => None,
            })
            .expect("the rectangle draws its fill");

        let box_fill = primitives(doc)
            .iter()
            .find_map(|p| match p {
                Primitive::Path { style, filled, .. } if *filled => Some(style.fill),
                _ => None,
            })
            .expect("the background draws its fill");
        // The scene resolves the paper fill of both shapes the same way.
        assert_eq!(box_fill, rectangle_fill);

        // Paper shows as the canvas's own paper, exactly as the theme shows
        // it for any drawn shape.
        assert_eq!(
            doc.canvas_theme.color(box_fill.unwrap().rgb()),
            doc.canvas_theme.background()
        );
    }
    assert_eq!(
        CanvasTheme::Light.background(),
        [255, 255, 255],
        "the light canvas keeps white paper"
    );
}

#[test]
fn a_transparent_background_with_no_effects_draws_nothing() {
    let mut doc = Document::default();
    doc.annotations.push(caption(
        0.,
        Some(TextboxBackground {
            padding_pt: 6.,
            ..Default::default()
        }),
    ));
    let drawn = primitives(&doc);
    assert!(
        drawn.iter().all(|p| matches!(p, Primitive::Text { .. })),
        "{drawn:?}"
    );
}

#[test]
fn a_border_draws_its_stroke_around_the_padded_box() {
    // A background whose style carries a line draws it as an unfilled outline
    // with the background's own stroke and width, over the padded text bounds.
    let mut doc = Document::default();
    let stroke = Color::Custom([17, 126, 108]);
    doc.annotations.push(caption(
        0.,
        Some(TextboxBackground {
            style: GraphicStyle {
                stroke,
                width_pt: 1.2,
                ..Default::default()
            },
            padding_pt: 3.,
        }),
    ));
    let drawn = primitives(&doc);
    let index = drawn
        .iter()
        .position(|p| matches!(p, Primitive::Path { filled: false, .. }))
        .expect("the border draws an unfilled outline");
    let Primitive::Path {
        commands, style, ..
    } = &drawn[index]
    else {
        unreachable!()
    };
    assert_eq!(style.stroke, stroke);
    assert_eq!(style.width_pt, 1.2);

    // The outline sits on the padded text bounds, and the glyphs follow it.
    let a = &doc.annotations[0];
    let l = layout(&a.text, &a.format);
    let pad = crate::style::DEFAULT.world(3.);
    let from = a.position.offset(-pad, -pad);
    let to = a.position.offset(l.width + pad, l.height + pad);
    same_corners(
        corners(commands),
        vec![from, Point::new(to.x, from.y), to, Point::new(from.x, to.y)],
    );
    assert!(
        drawn[index + 1..]
            .iter()
            .all(|p| matches!(p, Primitive::Text { .. }))
    );
}

#[test]
fn a_stored_corner_radius_rounds_the_box_like_a_rounded_rectangle() {
    let commands_with = |corner_pt: Option<f32>| {
        let mut doc = Document::default();
        doc.annotations.push(caption(
            0.,
            Some(TextboxBackground {
                style: GraphicStyle {
                    fill: Some(FILL),
                    width_pt: 0.,
                    corner_pt,
                    ..Default::default()
                },
                padding_pt: 2.,
            }),
        ));
        let drawn = primitives(&doc);
        let index = drawn
            .iter()
            .position(|p| matches!(p, Primitive::Path { filled: true, .. }))
            .expect("the box draws its fill");
        let Primitive::Path { commands, .. } = &drawn[index] else {
            unreachable!()
        };
        commands.clone()
    };
    // A background without a stored corner radius keeps square corners.
    let square = commands_with(None);
    assert!(
        !square.iter().any(|c| matches!(c, PathCommand::Cubic(..))),
        "{square:?}"
    );
    // A stored radius rounds them, the way a rounded rectangle's do, and the
    // rounded box still covers the same padded bounds.
    let rounded = commands_with(Some(8.));
    assert!(
        rounded.iter().any(|c| matches!(c, PathCommand::Cubic(..))),
        "{rounded:?}"
    );
    let bounds = |commands: &[PathCommand]| {
        let (mut lo, mut hi) = (Point::new(f32::INFINITY, f32::INFINITY), Point::default());
        for p in corners(commands) {
            lo = Point::new(lo.x.min(p.x), lo.y.min(p.y));
            hi = Point::new(hi.x.max(p.x), hi.y.max(p.y));
        }
        (lo, hi)
    };
    let (square_lo, square_hi) = bounds(&square);
    let (rounded_lo, rounded_hi) = bounds(&rounded);
    assert!(
        near(rounded_lo, square_lo),
        "{rounded_lo:?} vs {square_lo:?}"
    );
    assert!(near(rounded_hi, square_hi));
}

#[test]
fn a_box_with_effects_and_a_border_draws_shadow_fill_and_stroke_together() {
    // A background carrying fill, a border, a shadow and a corner draws them
    // all at once: the flat shadow first, then one filled outline path whose
    // commands round the corner, over the padded text bounds.
    let mut doc = Document::default();
    let stroke = Color::Custom([17, 126, 108]);
    doc.annotations.push(caption(
        0.,
        Some(TextboxBackground {
            style: GraphicStyle {
                stroke,
                fill: Some(FILL),
                width_pt: 1.2,
                effects: Effects {
                    shadow_pt: Some(Effects::SHADOW_PT),
                    ..Default::default()
                },
                corner_pt: Some(6.),
                ..Default::default()
            },
            padding_pt: 4.,
        }),
    ));
    let drawn = primitives(&doc);

    // The shadow paints first, flat, exactly like a shadowed rectangle's.
    let shadow = drawn
        .iter()
        .position(|p| {
            matches!(
                p,
                Primitive::Path {
                    style, filled: true, ..
                } if style.fill == Some(Color::Custom(crate::graphics::SHADOW_RGB))
            )
        })
        .expect("the shadow paints beneath the box");

    // The box itself is one filled path carrying the fill and the stroke,
    // its commands rounding the stored corner.
    let index = drawn[shadow + 1..]
        .iter()
        .position(|p| matches!(p, Primitive::Path { filled: true, .. }))
        .map(|offset| shadow + 1 + offset)
        .expect("the box paints over its shadow");
    let Primitive::Path {
        commands, style, ..
    } = &drawn[index]
    else {
        unreachable!()
    };
    assert_eq!(style.fill, Some(FILL));
    assert_eq!(style.stroke, stroke);
    assert_eq!(style.width_pt, 1.2);
    assert!(
        commands.iter().any(|c| matches!(c, PathCommand::Cubic(..))),
        "{commands:?}"
    );

    // The glyphs follow the box.
    assert!(
        drawn[index + 1..]
            .iter()
            .all(|p| matches!(p, Primitive::Text { .. }))
    );
}

#[test]
fn a_paper_stroked_background_resolves_like_a_rectangle_stroke() {
    // A textbox with a paper stroke draws the stroke a paper-stroked
    // rectangle draws, on either canvas, and the canvas theme resolves it to
    // the canvas color the same way.
    let mut light = Document::default();
    light.annotations.push(caption(
        0.,
        Some(TextboxBackground {
            style: GraphicStyle {
                stroke: Color::Paper,
                width_pt: 1.2,
                ..Default::default()
            },
            padding_pt: 2.,
        }),
    ));
    let mut dark = light.clone();
    dark.canvas_theme = CanvasTheme::Dark;

    for doc in [&light, &dark] {
        let mut with_rectangle = doc.clone();
        with_rectangle.graphics.push(Graphic::dragged(
            2,
            GraphicKind::Rectangle,
            Point::new(10., 20.),
            Point::new(40., 32.),
            GraphicStyle {
                stroke: Color::Paper,
                width_pt: 1.2,
                ..Default::default()
            },
            Default::default(),
            false,
        ));
        let rectangle_stroke = primitives(&with_rectangle)
            .into_iter()
            .find_map(|p| match p {
                Primitive::Path { style, .. } => Some(style.stroke),
                _ => None,
            })
            .expect("the rectangle draws its stroke");

        let box_stroke = primitives(doc)
            .iter()
            .find_map(|p| match p {
                Primitive::Path { style, .. } => Some(style.stroke),
                _ => None,
            })
            .expect("the background draws its stroke");
        // The scene resolves the paper stroke of both shapes the same way.
        assert_eq!(box_stroke, rectangle_stroke);

        // Paper shows as the canvas's own paper, exactly as the theme shows
        // it for any drawn shape.
        assert_eq!(
            doc.canvas_theme.color(box_stroke.rgb()),
            doc.canvas_theme.background()
        );
    }
}
