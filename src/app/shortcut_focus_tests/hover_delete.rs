use super::*;
use crate::canvas::Edit;
use reshiki::document::Point;

#[cfg(not(feature = "desktop-lite"))]
#[tokio::test]
#[ignore = "Opt-in real widget focus and hover-delete check"]
async fn focused_text_field_keeps_delete_keys_away_from_hovered_bonds() {
    let mut ui = Ui::new().await;
    let mut app = assistant_app();
    app.tab.busy = false;
    let a = app.tab.doc.add_atom("C", Point::default());
    let b = app.tab.doc.add_atom("C", Point::new(42., 0.));
    app.tab.doc.add_bond(a, b, 1, "plain");
    let bounds = ui.input(&app, "assistant-input").0;
    ui.click(&mut app, bounds.center());
    assert!(ui.input(&app, "assistant-input").1);
    let _ = app.update(Message::Canvas(Edit::Hover(Some(Point::new(21., 0.)))));
    let before = app.tab.doc.clone();
    let revision = app.tab.revision;
    for (named, code) in [
        (Named::Delete, Code::Delete),
        (Named::Backspace, Code::Backspace),
    ] {
        let (status, messages) = ui.event(
            &app,
            press(Key::Named(named), code, Modifiers::empty(), None),
            mouse::Cursor::Unavailable,
        );
        assert_eq!(status, iced::event::Status::Captured);
        assert!(!messages.iter().any(|message| matches!(
            message,
            Message::Delete | Message::Shortcut(shortcuts::Action::DeleteKey)
        )));
        apply(&mut app, messages);
        assert_eq!(app.tab.doc, before);
        assert_eq!(app.tab.revision, revision);
        assert!(!app.tab.history.can_undo());
    }
}

#[tokio::test]
#[ignore = "Opt-in real Properties Delete button check"]
async fn properties_delete_button_removes_only_the_picked_bond() {
    let mut ui = Ui::new().await;
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.fit_to_view = false;
    let a = app.tab.doc.add_atom("C", Point::default());
    let b = app.tab.doc.add_atom("C", Point::new(42., 0.));
    app.tab.doc.add_bond(a, b, 1, "plain");
    let task = app.update(Message::Canvas(Edit::SelectBond(a, b, Point::new(21., 0.))));
    ui.run_task(&mut app, task).await;
    ui.focus_control(&mut app, "selection-delete").await;
    ui.key(
        &mut app,
        Key::Named(Named::Enter),
        Code::Enter,
        Modifiers::empty(),
        None,
    )
    .await;

    assert_eq!(app.tab.doc.atoms.len(), 2);
    assert!(app.tab.doc.bonds.is_empty());
    assert!(app.tab.history.can_undo());
}
