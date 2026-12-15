use super::*;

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
        Some(TextboxBackground {
            fill: Some(color),
            ..Default::default()
        })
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
        Some(TextboxBackground {
            fill: Some(Paint::Custom([220, 239, 233])),
            ..Default::default()
        })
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
        Some(TextboxBackground {
            fill: None,
            effects: reshiki::graphics::Effects {
                shadow_pt: Some(reshiki::graphics::Effects::SHADOW_PT),
                ..Default::default()
            },
            ..Default::default()
        })
    );
    one_undo(&mut app, &before);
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
        app.tab.doc.annotations[0].background.map(|b| b.padding_pt),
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
fn toggling_an_effect_updates_the_background_effects() {
    let mut app = selected_caption();
    let before = app.tab.doc.clone();
    let _ = app.update(Message::TextBackground(Action::Style(
        GraphicChange::Shaded(true),
    )));
    // Shading paints the fill from the stroke's color, as a rectangle's does.
    assert_eq!(
        app.tab.doc.annotations[0].background,
        Some(TextboxBackground {
            fill: Some(Paint::Ink),
            effects: reshiki::graphics::Effects {
                shaded: true,
                ..Default::default()
            },
            ..Default::default()
        })
    );
    one_undo(&mut app, &before);

    let before = app.tab.doc.clone();
    let _ = app.update(Message::TextBackground(Action::Style(
        GraphicChange::Shaded(false),
    )));
    // Unshading keeps the fill the shading took on; removing that fill clears
    // the whole background.
    assert_eq!(
        app.tab.doc.annotations[0].background.map(|b| b.fill),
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
            .map(|b| b.effects.opacity),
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
        .unwrap()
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
            .unwrap()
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
    let second = reshiki::document::TextboxBackground {
        fill: Some(Paint::Custom([220, 239, 233])),
        padding_pt: 4.,
        effects: Default::default(),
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
        assert_eq!(annotation.background.map(|b| b.fill), Some(Some(color)));
    }
    one_undo(&mut app, &before);
}
