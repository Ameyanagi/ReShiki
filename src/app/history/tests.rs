use crate::app::{App, Message};
use reshiki::document::{Annotation, Arrow, Document, History, Point};

/// Undo and Redo show the restored gap of the selected reaction condition,
/// and drop a typed value that was not applied.
#[test]
fn undo_and_redo_refresh_the_arrow_label_gap_input() {
    use crate::app::arrow_labels::Action;
    use reshiki::arrows::{ArrowStyle, Preset};
    let (mut app, _) = App::new();
    let mut doc = Document::default();
    doc.arrows.push(Arrow::new(
        1,
        Point::new(0., 0.),
        Point::new(160., 0.),
        Preset::Forward,
        ArrowStyle::default(),
    ));
    let before = doc.clone();
    doc.annotations.push(Annotation {
        background: None,
        angle: 0.,
        id: 2,
        position: Point::new(20., -40.),
        text: "EtOH, rt".into(),
        format: Default::default(),
    });
    let _ = reshiki::transaction::reconcile(&mut doc, before).unwrap();
    app.tab.doc = doc;
    app.tab.history = History::default();
    app.set_selection(vec![2]);

    let _ = app.update(Message::ArrowLabelGap(Action::Input("3".into())));
    let _ = app.update(Message::ArrowLabelGap(Action::Apply));
    assert_eq!(app.tab.arrow_label_gap_input, "3");
    let _ = app.update(Message::ArrowLabelGap(Action::Input("9".into())));

    let _ = app.update(Message::Undo);
    assert!(app.tab.arrow_label_gap_input.is_empty());
    assert!(!app.tab.arrow_label_gap_edited);
    let _ = app.update(Message::ArrowLabelGap(Action::Input("9".into())));
    let _ = app.update(Message::Redo);
    assert_eq!(app.tab.arrow_label_gap_input, "3");
    assert!(!app.tab.arrow_label_gap_edited);
}

#[tokio::test]
async fn wave_one_undo_and_redo_buttons_name_the_recorded_operation() {
    use crate::app::drawing_polish_qa::Ui;
    let (mut app, _) = App::new();
    let before = app.tab.doc.clone();
    app.tab
        .doc
        .add_atom("O", reshiki::document::Point::default());
    app.changed(before);
    app.tab.history.set_last_operation("Place IR spectrum");
    let mut ui = Ui::new(iced::Size::new(1280., 820.), false).await;
    assert!(
        ui.semantics(&app)
            .nodes
            .iter()
            .any(|n| n.name.starts_with("Undo Place IR spectrum"))
    );
    let _ = app.update(Message::Undo);
    assert_eq!(app.status, "Undo Place IR spectrum");
    assert!(
        ui.semantics(&app)
            .nodes
            .iter()
            .any(|n| n.name.starts_with("Redo Place IR spectrum"))
    );
}

#[tokio::test]
async fn wave_one_command_search_shows_the_recorded_history_edit() {
    use crate::app::{command_palette::Action, drawing_polish_qa::Ui};
    let (mut app, _) = App::new();
    let before = app.tab.doc.clone();
    app.tab
        .doc
        .add_atom("O", reshiki::document::Point::default());
    app.changed(before);
    app.tab.history.set_last_operation("Place IR spectrum");
    let mut ui = Ui::new(iced::Size::new(1024., 700.), false).await;
    let _ = app.update(Message::Commands(Action::Open));
    let _ = app.update(Message::Commands(Action::Query("undo".into())));
    assert!(ui.semantics(&app).nodes.iter().any(|node| {
        node.id.starts_with("command-palette-row-") && node.name == "Undo Place IR spectrum"
    }));
    let _ = app.update(Message::Commands(Action::Close));
    let _ = app.update(Message::Undo);
    let _ = app.update(Message::Commands(Action::Open));
    let _ = app.update(Message::Commands(Action::Query("redo".into())));
    assert!(ui.semantics(&app).nodes.iter().any(|node| {
        node.id.starts_with("command-palette-row-") && node.name == "Redo Place IR spectrum"
    }));
}
