use super::*;
use reshiki::graphics::{Effects, GraphicStyle};

fn selected_caption() -> App {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.doc = Document::default();
    app.tab.doc.annotations = vec![
        Annotation {
            background: None,
            angle: 0.,
            id: 1,
            position: Point::new(20., 30.),
            text: "First label".into(),
            format: Default::default(),
        },
        Annotation {
            background: None,
            angle: 0.,
            id: 2,
            position: Point::new(200., 30.),
            text: "Other label".into(),
            format: Default::default(),
        },
    ];
    app.tab.saved = app.tab.doc.clone();
    app.tab.selected = vec![1];
    app.sync_typography();
    app
}

/// A borderless background painting `fill` with `effects`, the shape the
/// text panel writes: its style carries no line of its own.
fn painted(fill: Option<Paint>, effects: Effects) -> TextboxBackground {
    TextboxBackground {
        style: GraphicStyle {
            fill,
            effects,
            ..TextboxBackground::default().style
        },
        ..Default::default()
    }
}

/// One commit is one undo step: undo restores `before`, redo restores the
/// document the controls produced.
fn one_undo(app: &mut App, before: &Document) {
    assert!(!app.error, "{}", app.status);
    let after = app.tab.doc.clone();
    assert_ne!(&after, before);
    let _ = app.update(Message::Undo);
    assert_eq!(&app.tab.doc, before, "one undo step");
    let _ = app.update(Message::Redo);
    assert_eq!(app.tab.doc, after);
}

#[test]
fn a_fill_swatch_writes_the_background_fill_as_one_undo_step() {
    let mut app = selected_caption();
    let unselected = app.tab.doc.annotations[1].clone();
    let before = app.tab.doc.clone();
    let revision = app.tab.revision;
    let color = Paint::Custom([17, 126, 108]);
    let _ = app.update(Message::TextBackground(Action::Style(GraphicChange::Fill(
        Some(color),
    ))));
    assert_eq!(
        app.tab.doc.annotations[0].background,
        Some(painted(Some(color), Effects::default()))
    );
    assert_eq!(app.tab.doc.annotations[1], unselected);
    assert_eq!(app.tab.revision, revision + 1);
    one_undo(&mut app, &before);

    // The typed hex entry writes the same background.
    let before = app.tab.doc.clone();
    let _ = app.update(Message::TextBackground(Action::Fill("#DCEFE9".into())));
    assert_eq!(app.tab.doc, before, "typing updates only the draft");
    let _ = app.update(Message::TextBackground(Action::ApplyFill));
    assert_eq!(
        app.tab.doc.annotations[0].background,
        Some(painted(
            Some(Paint::Custom([220, 239, 233])),
            Effects::default()
        ))
    );
    one_undo(&mut app, &before);
}

#[test]
fn choosing_transparent_clears_the_background() {
    let mut app = selected_caption();
    let color = Paint::Paper;
    let _ = app.update(Message::TextBackground(Action::Style(GraphicChange::Fill(
        Some(color),
    ))));
    let before = app.tab.doc.clone();
    let _ = app.update(Message::TextBackground(Action::Style(GraphicChange::Fill(
        None,
    ))));
    assert_eq!(app.tab.doc.annotations[0].background, None);
    one_undo(&mut app, &before);

    // An effect keeps a transparent box, so removing the fill leaves the
    // shadow behind rather than clearing the whole background.
    let mut app = selected_caption();
    let _ = app.update(Message::TextBackground(Action::Style(GraphicChange::Fill(
        Some(color),
    ))));
    let _ = app.update(Message::TextBackground(Action::Style(
        GraphicChange::Shadow(Some(reshiki::graphics::Effects::SHADOW_PT)),
    )));
    let before = app.tab.doc.clone();
    let _ = app.update(Message::TextBackground(Action::Style(GraphicChange::Fill(
        None,
    ))));
    assert_eq!(
        app.tab.doc.annotations[0].background,
        Some(painted(
            None,
            Effects {
                shadow_pt: Some(reshiki::graphics::Effects::SHADOW_PT),
                ..Default::default()
            }
        ))
    );
    one_undo(&mut app, &before);
}

#[test]
fn a_border_write_goes_through_one_undo_step() {
    let mut app = selected_caption();
    let before = app.tab.doc.clone();
    // A width alone gives the box a line of its own, so it draws and saves.
    let _ = app.update(Message::TextBackground(Action::Style(
        GraphicChange::Width(1.2),
    )));
    assert_eq!(
        app.tab.doc.annotations[0].background,
        Some(TextboxBackground {
            style: GraphicStyle {
                width_pt: 1.2,
                ..TextboxBackground::default().style
            },
            ..Default::default()
        })
    );
    one_undo(&mut app, &before);

    // The typed entries write the same border: a color, then a width, each
    // its own undo step.
    let stroke = Paint::Custom([17, 126, 108]);
    let before = app.tab.doc.clone();
    let _ = app.update(Message::TextBackground(Action::Stroke("#117E6C".into())));
    assert_eq!(app.tab.doc, before, "typing updates only the draft");
    let _ = app.update(Message::TextBackground(Action::ApplyStroke));
    assert_eq!(
        app.tab.doc.annotations[0]
            .background
            .clone()
            .map(|b| b.style.stroke),
        Some(stroke)
    );
    one_undo(&mut app, &before);

    let before = app.tab.doc.clone();
    let _ = app.update(Message::TextBackground(Action::Width("2.5".into())));
    let _ = app.update(Message::TextBackground(Action::ApplyWidth));
    assert_eq!(
        app.tab.doc.annotations[0].background,
        Some(TextboxBackground {
            style: GraphicStyle {
                stroke,
                width_pt: 2.5,
                ..TextboxBackground::default().style
            },
            ..Default::default()
        })
    );
    one_undo(&mut app, &before);

    // A zero width removes the line, but the border color chosen earlier
    // stays in the draft until a visible box replaces it.
    let before = app.tab.doc.clone();
    let _ = app.update(Message::TextBackground(Action::Width("0".into())));
    let _ = app.update(Message::TextBackground(Action::ApplyWidth));
    assert_eq!(
        app.tab.doc.annotations[0].background,
        Some(TextboxBackground {
            style: GraphicStyle {
                stroke,
                width_pt: 0.,
                ..TextboxBackground::default().style
            },
            ..Default::default()
        })
    );
    one_undo(&mut app, &before);

    // An out-of-range width reports and keeps the draft and the undo.
    let before = app.tab.doc.clone();
    let _ = app.update(Message::TextBackground(Action::Width("99".into())));
    let _ = app.update(Message::TextBackground(Action::ApplyWidth));
    assert!(app.error);
    assert_eq!(app.status, "Line width must be 0–12 pt");
    assert_eq!(app.tab.text_background_width_input, "99");
    assert_eq!(app.tab.doc, before);

    // A bad stroke color flags the entry without touching the document.
    let _ = app.update(Message::TextBackground(Action::Stroke("nope".into())));
    let _ = app.update(Message::TextBackground(Action::ApplyStroke));
    assert!(app.tab.text_background_color_errors.stroke);
    assert_eq!(app.tab.doc, before);
}

#[test]
fn a_corner_write_rounds_the_background_box() {
    let mut app = selected_caption();
    let _ = app.update(Message::TextBackground(Action::Style(GraphicChange::Fill(
        Some(Paint::Paper),
    ))));
    let before = app.tab.doc.clone();
    let _ = app.update(Message::TextBackground(Action::Corner("6".into())));
    assert_eq!(app.tab.doc, before, "typing updates only the draft");
    let _ = app.update(Message::TextBackground(Action::ApplyCorner));
    assert_eq!(
        app.tab.doc.annotations[0]
            .background
            .clone()
            .unwrap()
            .style
            .corner_pt,
        Some(6.)
    );
    one_undo(&mut app, &before);

    // An empty entry clears the corner, back to square corners.
    let before = app.tab.doc.clone();
    let _ = app.update(Message::TextBackground(Action::Corner(String::new())));
    let _ = app.update(Message::TextBackground(Action::ApplyCorner));
    assert_eq!(
        app.tab.doc.annotations[0]
            .background
            .clone()
            .unwrap()
            .style
            .corner_pt,
        None
    );
    one_undo(&mut app, &before);

    // An out-of-range radius reports without touching the document.
    let before = app.tab.doc.clone();
    let _ = app.update(Message::TextBackground(Action::Corner("1001".into())));
    let _ = app.update(Message::TextBackground(Action::ApplyCorner));
    assert!(app.error);
    assert_eq!(app.status, "Corner radius must be 0–1000 pt");
    assert_eq!(app.tab.doc, before);
}

#[test]
fn padding_updates_the_background_padding_on_enter() {
    let mut app = selected_caption();
    let color = Paint::Custom([17, 126, 108]);
    let _ = app.update(Message::TextBackground(Action::Style(GraphicChange::Fill(
        Some(color),
    ))));
    let unselected = app.tab.doc.annotations[1].clone();
    let before = app.tab.doc.clone();
    let revision = app.tab.revision;
    let _ = app.update(Message::TextBackground(Action::Padding(" 6.5 ".into())));
    assert_eq!(app.tab.doc, before, "typing updates only the draft");
    let _ = app.update(Message::TextBackground(Action::ApplyPadding));
    assert_eq!(
        app.tab.doc.annotations[0]
            .background
            .clone()
            .map(|b| b.padding_pt),
        Some(6.5)
    );
    assert_eq!(app.tab.text_background_padding_input, "6.5");
    assert_eq!(app.tab.doc.annotations[1], unselected);
    assert_eq!(app.tab.revision, revision + 1);
    one_undo(&mut app, &before);

    // An out-of-range draft reports and keeps both the draft and the undo.
    let before = app.tab.doc.clone();
    let _ = app.update(Message::TextBackground(Action::Padding("NaN".into())));
    let _ = app.update(Message::TextBackground(Action::ApplyPadding));
    assert!(app.error);
    assert_eq!(app.status, format!("Padding must be 0–{MAX_PADDING_PT} pt"));
    assert_eq!(app.tab.text_background_padding_input, "NaN");
    assert_eq!(app.tab.doc, before);
}

#[test]
fn padding_alone_keeps_a_background_that_draws_nothing() {
    // Padding on its own paints nothing, but it lives on so a later fill
    // grows the box from the start.
    let mut app = selected_caption();
    let before = app.tab.doc.clone();
    let _ = app.update(Message::TextBackground(Action::Padding("6".into())));
    let _ = app.update(Message::TextBackground(Action::ApplyPadding));
    let background = app.tab.doc.annotations[0]
        .background
        .clone()
        .expect("padding lives on a background");
    assert!(background.is_plain());
    assert_eq!(background.padding_pt, 6.);
    one_undo(&mut app, &before);
}

#[test]
fn toggling_an_effect_updates_the_background_effects() {
    let mut app = selected_caption();
    let before = app.tab.doc.clone();
    let _ = app.update(Message::TextBackground(Action::Style(
        GraphicChange::Shaded(true),
    )));
    // Shading paints the fill from the stroke's color, as a rectangle's does.
    assert_eq!(
        app.tab.doc.annotations[0].background,
        Some(painted(
            Some(Paint::Ink),
            Effects {
                shaded: true,
                ..Default::default()
            }
        ))
    );
    one_undo(&mut app, &before);

    let before = app.tab.doc.clone();
    let _ = app.update(Message::TextBackground(Action::Style(
        GraphicChange::Shaded(false),
    )));
    // Unshading keeps the fill the shading took on; removing that fill clears
    // the whole background.
    assert_eq!(
        app.tab.doc.annotations[0]
            .background
            .clone()
            .map(|b| b.style.fill),
        Some(Some(Paint::Ink))
    );
    one_undo(&mut app, &before);

    let before = app.tab.doc.clone();
    let _ = app.update(Message::TextBackground(Action::Style(GraphicChange::Fill(
        None,
    ))));
    assert_eq!(app.tab.doc.annotations[0].background, None);
    one_undo(&mut app, &before);

    // The opacity entry fades the box, and 100 removes the fade.
    let _ = app.update(Message::TextBackground(Action::Style(GraphicChange::Fill(
        Some(Paint::Paper),
    ))));
    let before = app.tab.doc.clone();
    let _ = app.update(Message::TextBackground(Action::Opacity("50%".into())));
    let _ = app.update(Message::TextBackground(Action::ApplyOpacity));
    assert_eq!(
        app.tab.doc.annotations[0]
            .background
            .clone()
            .map(|b| b.style.effects.opacity),
        Some(Some(0.5))
    );
    one_undo(&mut app, &before);
}

#[test]
fn a_gradient_choice_adds_from_and_angle_controls() {
    let mut app = selected_caption();
    let _ = app.update(Message::TextBackground(Action::Style(GraphicChange::Fill(
        Some(Paint::Custom([220, 239, 233])),
    ))));
    let before = app.tab.doc.clone();
    let _ = app.update(Message::TextBackground(Action::Style(
        GraphicChange::GradientKind(graphics::gradient_kind(GradientChoice::Linear)),
    )));
    let gradient = app.tab.doc.annotations[0]
        .background
        .clone()
        .unwrap()
        .style
        .effects
        .gradient
        .unwrap();
    assert_eq!(
        gradient.kind,
        reshiki::graphics::GradientKind::Linear { angle: 90. }
    );
    // A new gradient starts in the paper, like the graphic panel's does.
    assert_eq!(gradient.from, reshiki::graphics::Gradient::PAPER);
    one_undo(&mut app, &before);

    // The From entry takes a color like the graphic panel's gradient does.
    let before = app.tab.doc.clone();
    let _ = app.update(Message::TextBackground(Action::GradientFrom(
        "#FFFFFF".into(),
    )));
    let _ = app.update(Message::TextBackground(Action::ApplyGradientFrom));
    assert_eq!(
        app.tab.doc.annotations[0]
            .background
            .clone()
            .unwrap()
            .style
            .effects
            .gradient
            .unwrap()
            .from,
        Paint::Custom([255, 255, 255])
    );
    one_undo(&mut app, &before);
}

#[test]
fn a_mixed_selection_leads_with_the_first_caption_and_edits_them_all() {
    let mut app = selected_caption();
    let second = TextboxBackground {
        padding_pt: 4.,
        ..painted(Some(Paint::Custom([220, 239, 233])), Effects::default())
    };
    app.tab.doc.annotations[1].background = Some(second);
    app.tab.selected = vec![1, 2];
    app.sync_typography();
    // The controls lead with the first selected caption's background.
    assert_eq!(app.tab.text_background, TextboxBackground::default());

    let before = app.tab.doc.clone();
    let color = Paint::Custom([17, 126, 108]);
    let _ = app.update(Message::TextBackground(Action::Style(GraphicChange::Fill(
        Some(color),
    ))));
    for annotation in &app.tab.doc.annotations {
        assert_eq!(
            annotation.background.clone().map(|b| b.style.fill),
            Some(Some(color))
        );
    }
    one_undo(&mut app, &before);
}

#[test]
fn the_document_background_choice_paints_the_box_with_paper() {
    // The shared fill row's "Document background" button emits this control;
    // the text panel maps it through its own From into a background fill.
    let control = Control::Style(GraphicChange::Fill(Some(Paint::Paper)));
    let mut app = selected_caption();
    let unselected = app.tab.doc.annotations[1].clone();
    let before = app.tab.doc.clone();
    let _ = app.update(Message::TextBackground(Action::from(control)));
    assert_eq!(
        app.tab.doc.annotations[0].background,
        Some(painted(Some(Paint::Paper), Effects::default()))
    );
    assert_eq!(app.tab.doc.annotations[1], unselected);
    one_undo(&mut app, &before);
    // The section renders the choice with the fill active.
    let _ = app.text_background_section();
}

#[test]
fn the_armed_eyedropper_renders_in_the_background_section() {
    let mut app = selected_caption();
    let _ = app.update(Message::TextBackground(Action::Pick(
        crate::app::color_pick::Field::Fill,
    )));
    assert_eq!(
        app.tab.color_pick.map(|pick| pick.field),
        Some(crate::app::color_pick::Field::Fill)
    );
    // The section shows the primary-styled eyedropper and its "Picking…" label.
    let _ = app.text_background_section();
}

#[test]
fn a_stroke_color_chosen_before_a_fill_survives_the_fill() {
    let mut app = selected_caption();
    let stroke = Paint::Custom([17, 126, 108]);
    let before = app.tab.doc.clone();
    // The borderless box keeps zero width and stores the chosen color even
    // though nothing paints yet.
    let _ = app.update(Message::TextBackground(Action::Style(
        GraphicChange::Stroke(stroke),
    )));
    assert_eq!(
        app.tab.doc.annotations[0]
            .background
            .clone()
            .map(|b| (b.style.stroke, b.style.width_pt)),
        Some((stroke, 0.))
    );
    one_undo(&mut app, &before);

    // The later fill keeps the earlier stroke color.
    let fill = Paint::Custom([220, 239, 233]);
    let before = app.tab.doc.clone();
    let _ = app.update(Message::TextBackground(Action::Style(GraphicChange::Fill(
        Some(fill),
    ))));
    assert_eq!(
        app.tab.doc.annotations[0].background,
        Some(TextboxBackground {
            style: GraphicStyle {
                stroke,
                fill: Some(fill),
                ..TextboxBackground::default().style
            },
            ..Default::default()
        })
    );
    one_undo(&mut app, &before);
}

#[test]
fn a_pattern_chosen_before_a_fill_survives_the_fill() {
    let mut app = selected_caption();
    let before = app.tab.doc.clone();
    let _ = app.update(Message::TextBackground(Action::Style(
        GraphicChange::Pattern(reshiki::graphics::LinePattern::Dashed),
    )));
    assert_eq!(
        app.tab.doc.annotations[0]
            .background
            .clone()
            .map(|b| b.style.pattern),
        Some(reshiki::graphics::LinePattern::Dashed)
    );
    one_undo(&mut app, &before);

    let before = app.tab.doc.clone();
    let _ = app.update(Message::TextBackground(Action::Style(GraphicChange::Fill(
        Some(Paint::Custom([220, 239, 233])),
    ))));
    assert_eq!(
        app.tab.doc.annotations[0]
            .background
            .clone()
            .map(|b| b.style.pattern),
        Some(reshiki::graphics::LinePattern::Dashed)
    );
    one_undo(&mut app, &before);
}

#[test]
fn a_corner_chosen_before_a_fill_survives_the_fill() {
    let mut app = selected_caption();
    let before = app.tab.doc.clone();
    let _ = app.update(Message::TextBackground(Action::Style(
        GraphicChange::Corner(Some(6.)),
    )));
    assert_eq!(
        app.tab.doc.annotations[0]
            .background
            .clone()
            .map(|b| b.style.corner_pt),
        Some(Some(6.))
    );
    one_undo(&mut app, &before);

    let before = app.tab.doc.clone();
    let _ = app.update(Message::TextBackground(Action::Style(GraphicChange::Fill(
        Some(Paint::Custom([220, 239, 233])),
    ))));
    assert_eq!(
        app.tab.doc.annotations[0]
            .background
            .clone()
            .map(|b| b.style.corner_pt),
        Some(Some(6.))
    );
    one_undo(&mut app, &before);
}

#[test]
fn a_fully_default_box_still_stores_no_background() {
    let mut app = selected_caption();
    // Every default choice normalizes away, so a plain transparent box with
    // no padding stores as no background at all.
    let before = app.tab.doc.clone();
    let _ = app.update(Message::TextBackground(Action::Style(
        GraphicChange::Stroke(Paint::Ink),
    )));
    assert_eq!(app.tab.doc.annotations[0].background, None);
    let _ = app.update(Message::TextBackground(Action::Style(
        GraphicChange::Pattern(reshiki::graphics::LinePattern::Solid),
    )));
    assert_eq!(app.tab.doc.annotations[0].background, None);
    let _ = app.update(Message::TextBackground(Action::Style(
        GraphicChange::Corner(None),
    )));
    assert_eq!(app.tab.doc.annotations[0].background, None);
    assert_eq!(app.tab.doc, before, "default edits change nothing");
}
