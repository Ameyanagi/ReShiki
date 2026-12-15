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
    doc.annotations.push(caption(
        0.,
        Some(TextboxBackground {
            fill: Some(FILL),
            padding_pt: 6.,
            effects: Effects::default(),
        }),
    ));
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
    doc.annotations.push(caption(
        90.,
        Some(TextboxBackground {
            fill: Some(FILL),
            padding_pt: 4.,
            effects: Effects::default(),
        }),
    ));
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
        doc.annotations.push(caption(
            0.,
            Some(TextboxBackground {
                fill: Some(FILL),
                padding_pt,
                effects: Effects::default(),
            }),
        ));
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
    light.annotations.push(caption(
        0.,
        Some(TextboxBackground {
            fill: Some(Color::Paper),
            padding_pt: 2.,
            effects: Effects::default(),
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
            fill: None,
            padding_pt: 6.,
            effects: Effects::default(),
        }),
    ));
    let drawn = primitives(&doc);
    assert!(
        drawn.iter().all(|p| matches!(p, Primitive::Text { .. })),
        "{drawn:?}"
    );
}
