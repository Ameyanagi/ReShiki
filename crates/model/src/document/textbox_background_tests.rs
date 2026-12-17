use super::{Annotation, Point, TextboxBackground};
use crate::{
    graphics::{Effects, GraphicStyle},
    palette::Color,
    typography::TextFormat,
};

fn caption(background: Option<TextboxBackground>) -> Annotation {
    Annotation {
        id: 1,
        position: Point::new(10., 20.),
        text: "hν, 25 °C".into(),
        format: TextFormat::default(),
        angle: 0.,
        background,
    }
}

#[test]
fn a_background_survives_a_json_round_trip() {
    // The full style round-trips: a border's stroke, width and pattern, a
    // fill, effects and a corner radius all survive the trip exactly.
    let background = TextboxBackground {
        style: GraphicStyle {
            stroke: Color::Custom([17, 126, 108]),
            fill: Some(Color::Paper),
            width_pt: 0.6,
            pattern: crate::graphics::LinePattern::Dashed,
            effects: Effects {
                opacity: Some(0.5),
                ..Effects::default()
            },
            corner_pt: Some(6.),
            ..Default::default()
        },
        padding_pt: 6.,
    };
    let original = caption(Some(background));
    let json = serde_json::to_string(&original).unwrap();
    assert!(json.contains("\"background\""), "{json}");
    let back: Annotation = serde_json::from_str(&json).unwrap();
    assert_eq!(back, original);

    // A borderless box keeps its zero width through the trip: a flattened
    // style would drop it and read back a shape's visible 0.6 pt line.
    let borderless = caption(Some(TextboxBackground {
        style: GraphicStyle {
            fill: Some(Color::Paper),
            width_pt: 0.,
            ..Default::default()
        },
        padding_pt: 6.,
    }));
    let json = serde_json::to_string(&borderless).unwrap();
    assert!(json.contains("\"width_pt\":0"), "{json}");
    let back: Annotation = serde_json::from_str(&json).unwrap();
    assert_eq!(back, borderless);
    assert_eq!(back.background.unwrap().style.width_pt, 0.);

    // A transparent, unpadded, plain, borderless background round-trips to
    // the same value.
    let plain = caption(Some(TextboxBackground::default()));
    let json = serde_json::to_string(&plain).unwrap();
    let back: Annotation = serde_json::from_str(&json).unwrap();
    assert_eq!(back, plain);

    // A background saved without a style key reads as a borderless box,
    // never as a drawn shape's visible line.
    let missing_style = r#"{"id":1,"position":{"x":10.0,"y":20.0},"text":"hν, 25 °C","background":{"padding_pt":6.0}}"#;
    let back: Annotation = serde_json::from_str(missing_style).unwrap();
    assert_eq!(
        back.background,
        Some(TextboxBackground {
            padding_pt: 6.,
            ..Default::default()
        })
    );
}

#[test]
fn a_plain_background_is_the_one_that_draws_nothing() {
    // The default background is transparent, plain and borderless, so it
    // paints nothing; a fill, an effect or a line of its own makes it draw.
    let plain = TextboxBackground::default();
    assert!(plain.is_plain());
    assert!(
        plain.style.width_pt == 0.,
        "the border starts at zero width"
    );

    let filled = TextboxBackground {
        style: GraphicStyle {
            fill: Some(Color::Paper),
            ..plain.style
        },
        ..plain
    };
    assert!(!filled.is_plain());

    let bordered = TextboxBackground {
        style: GraphicStyle {
            width_pt: 0.6,
            ..plain.style
        },
        ..plain
    };
    assert!(!bordered.is_plain());

    // Padding alone never makes a box draw.
    let padded = TextboxBackground {
        padding_pt: 6.,
        ..plain
    };
    assert!(padded.is_plain());
}

#[test]
fn a_drawing_saved_before_backgrounds_reads_as_none() {
    // Every annotation saved before the field existed carries no key at all.
    let old = r#"{"id":1,"position":{"x":10.0,"y":20.0},"text":"hν, 25 °C"}"#;
    let back: Annotation = serde_json::from_str(old).unwrap();
    assert_eq!(back, caption(None));
    assert_eq!(back.background, None);

    // An annotation without a background saves no background key, exactly
    // as it did before the field existed.
    let json = serde_json::to_string(&caption(None)).unwrap();
    assert!(!json.contains("background"), "{json}");
}
