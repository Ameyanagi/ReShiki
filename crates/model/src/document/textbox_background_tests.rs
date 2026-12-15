use super::{Annotation, Point, TextboxBackground};
use crate::{graphics::Effects, palette::Color, typography::TextFormat};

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
    let background = TextboxBackground {
        fill: Some(Color::Paper),
        padding_pt: 6.,
        effects: Effects {
            opacity: Some(0.5),
            ..Effects::default()
        },
    };
    let original = caption(Some(background));
    let json = serde_json::to_string(&original).unwrap();
    assert!(json.contains("\"background\""), "{json}");
    let back: Annotation = serde_json::from_str(&json).unwrap();
    assert_eq!(back, original);

    // A transparent, unpadded, plain-effects background round-trips to the
    // same value even though every one of its fields saves as absent.
    let plain = caption(Some(TextboxBackground::default()));
    let json = serde_json::to_string(&plain).unwrap();
    let back: Annotation = serde_json::from_str(&json).unwrap();
    assert_eq!(back, plain);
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
