use super::*;
use std::collections::HashSet;

fn validate_items(items: &[MenuItem], commands: &mut Vec<Command>, system: &mut Vec<SystemAction>) {
    for item in items {
        match item {
            MenuItem::Command {
                command,
                title,
                shortcut,
            } => {
                assert!(!title.is_empty());
                if let Some(shortcut) = shortcut {
                    assert!(!shortcut.key.is_empty());
                    let _ = (
                        shortcut.modifiers.command,
                        shortcut.modifiers.shift,
                        shortcut.modifiers.option,
                        shortcut.modifiers.control,
                    );
                }
                commands.push(*command);
            }
            MenuItem::System {
                title,
                action,
                shortcut,
            } => {
                assert!(!title.is_empty());
                if let Some(shortcut) = shortcut {
                    assert!(!shortcut.key.is_empty());
                    let _ = (
                        shortcut.modifiers.command,
                        shortcut.modifiers.shift,
                        shortcut.modifiers.option,
                        shortcut.modifiers.control,
                    );
                }
                system.push(*action);
            }
            MenuItem::Services { title } => assert!(!title.is_empty()),
            MenuItem::Submenu { title, items } => {
                assert!(!title.is_empty());
                assert!(!items.is_empty());
                validate_items(items, commands, system);
            }
            MenuItem::Separator => {}
        }
    }
}

#[test]
fn top_level_menu_titles_and_roles_match_macos_conventions() {
    let spec = menu_spec();
    let titles: Vec<_> = spec.iter().map(|menu| menu.title).collect();
    assert_eq!(
        titles,
        vec![
            crate::branding::NAME,
            "File",
            "Edit",
            "View",
            "Structure",
            "Arrange",
            "Window",
            "Help",
        ]
    );
    assert_eq!(spec[0].role, MenuRole::Application);
    assert_eq!(spec[6].role, MenuRole::Window);
    assert_eq!(spec[7].role, MenuRole::Help);
    assert!(!spec[0].passthrough_keys);
    assert!(!spec[6].passthrough_keys);
    for section in &spec[1..6] {
        assert!(
            section.passthrough_keys,
            "{} menu must pass shortcuts through to Iced when closed",
            section.title
        );
    }
    assert!(spec[7].passthrough_keys);
}

#[test]
fn every_command_has_a_unique_round_tripping_id_and_appears_once_in_menu_spec() {
    let mut ids = HashSet::new();
    for &command in Command::ALL {
        let id = command.id();
        assert!(ids.insert(id), "duplicate menu command id {id}");
        assert_eq!(Command::from_id(id), Some(command));
    }
    assert_eq!(Command::from_id(u32::MAX), None);

    let spec = menu_spec();
    let mut listed = Vec::new();
    let mut system = Vec::new();
    for section in &spec {
        validate_items(&section.items, &mut listed, &mut system);
    }
    assert!(system.contains(&SystemAction::Hide));
    assert!(system.contains(&SystemAction::Minimize));
    assert!(system.contains(&SystemAction::ToggleFullScreen));
    let unique: HashSet<_> = listed.iter().copied().collect();
    assert_eq!(
        listed.len(),
        unique.len(),
        "menu spec must not list the same command twice"
    );
    assert_eq!(
        unique.len(),
        Command::ALL.len(),
        "every Command variant must appear in menu_spec()"
    );
}

#[test]
fn every_command_resolves_to_a_real_dispatch_action() {
    let (app, _) = App::new();
    for &command in Command::ALL {
        match resolve(&app, command) {
            Dispatch::Messages(messages) => {
                assert!(
                    !messages.is_empty(),
                    "menu command {command:?} resolved to no messages"
                );
            }
            Dispatch::Quit => assert_eq!(command, Command::Quit),
        }
    }
}

#[test]
fn menu_actions_update_app_state_through_standard_messages() {
    let (mut app, _) = App::new();
    app.tab.busy = false;

    // View -> Toggle Grid
    let initial_grid = app.grid;
    let Dispatch::Messages(messages) = resolve(&app, Command::ToggleGrid) else {
        panic!("ToggleGrid must resolve to messages");
    };
    for message in messages {
        let _ = app.update(message);
    }
    assert_eq!(app.grid, !initial_grid);

    // View -> Zoom In and Actual Size
    let zoom_before = app.tab.camera.zoom;
    let Dispatch::Messages(messages) = resolve(&app, Command::ZoomIn) else {
        panic!("ZoomIn must resolve to messages");
    };
    for message in messages {
        let _ = app.update(message);
    }
    assert!(app.tab.camera.zoom > zoom_before);

    let Dispatch::Messages(messages) = resolve(&app, Command::ActualSize) else {
        panic!("ActualSize must resolve to messages");
    };
    for message in messages {
        let _ = app.update(message);
    }
    assert!((app.tab.camera.zoom - 1.0).abs() < 1e-4);

    // ReShiki -> About ReShiki opens the About / Updates dialog
    assert!(!app.updates.open);
    let Dispatch::Messages(messages) = resolve(&app, Command::About) else {
        panic!("About must resolve to messages");
    };
    for message in messages {
        let _ = app.update(message);
    }
    assert!(app.updates.open);

    // Close About, then ReShiki -> Settings opens the Settings page
    let _ = app.update(Message::Updates(updates::Action::Show(false)));
    assert!(!app.updates.open);
    let Dispatch::Messages(messages) = resolve(&app, Command::Settings) else {
        panic!("Settings must resolve to messages");
    };
    for message in messages {
        let _ = app.update(message);
    }
    assert!(app.settings.open);

    // Unknown command ID is safely ignored by App::mac_menu_action
    assert_eq!(app.update(Message::MacMenu(None)).units(), 0);
    assert!(
        app.update(Message::MacMenu(Some(Command::ToggleGrid)))
            .units()
            > 0
    );

    // Align Center aligns horizontal (x) centers; Align Middle aligns vertical (y) midpoints.
    assert!(matches!(
        resolve(&app, Command::AlignCenter),
        Dispatch::Messages(ref msgs) if matches!(msgs.as_slice(), [Message::Arrange(Arrange::AlignHorizontal)])
    ));
    assert!(matches!(
        resolve(&app, Command::AlignMiddle),
        Dispatch::Messages(ref msgs) if matches!(msgs.as_slice(), [Message::Arrange(Arrange::AlignVertical)])
    ));

    // Bring to Front / Send to Back route through ObjectToolbar::Layer so both graphics and bonds reorder.
    assert!(matches!(
        resolve(&app, Command::BringToFront),
        Dispatch::Messages(ref msgs) if matches!(msgs.as_slice(), [Message::ObjectToolbar(crate::app::object_toolbar::Action::Layer(true))])
    ));
    assert!(matches!(
        resolve(&app, Command::SendToBack),
        Dispatch::Messages(ref msgs) if matches!(msgs.as_slice(), [Message::ObjectToolbar(crate::app::object_toolbar::Action::Layer(false))])
    ));
}

#[test]
fn import_into_this_tab_preserves_id_and_stays_distinct_from_open() {
    assert_eq!(Command::ImportFile.id(), 103);
    assert_eq!(Command::from_id(103), Some(Command::ImportFile));

    let spec = menu_spec();
    let file = spec.iter().find(|menu| menu.title == "File").unwrap();
    assert!(file.items.iter().any(|item| matches!(
        item,
        MenuItem::Command {
            command: Command::ImportFile,
            title: "Import into This Tab…",
            shortcut: None,
        }
    )));
    assert!(file.items.iter().any(|item| matches!(
        item,
        MenuItem::Command {
            command: Command::Open,
            title: "Open…",
            shortcut: Some(Shortcut {
                key: "o",
                modifiers: Modifiers::CMD,
            }),
        }
    )));

    let (app, _) = App::new();
    assert!(matches!(
        resolve(&app, Command::ImportFile),
        Dispatch::Messages(ref msgs)
            if matches!(msgs.as_slice(), [Message::Imports(import::Action::Choose)])
    ));
    assert!(matches!(
        resolve(&app, Command::Open),
        Dispatch::Messages(ref msgs) if matches!(msgs.as_slice(), [Message::Open])
    ));
}

#[tokio::test]
async fn ms_scissors_protects_the_hidden_selection_and_drawing_history_until_done() {
    use crate::{app::drawing_polish_qa::Ui, canvas::Tool};
    use reshiki::document::Point;

    let (mut app, _) = App::new();
    app.tab.busy = false;
    let before = app.tab.doc.clone();
    let atom = app.tab.doc.add_atom("C", Point::default());
    app.changed(before);
    let before = app.tab.doc.clone();
    app.tab.doc.add_atom("O", Point::new(60., 0.));
    app.changed(before);
    let _ = app.update(Message::Undo);
    assert!(app.tab.history.can_undo() && app.tab.history.can_redo());
    app.set_selection(vec![atom]);
    app.inspector_open = true;
    app.inspector_tab = InspectorTab::Properties;
    let original = app.tab.doc.clone();
    let revision = app.tab.revision;
    let mut ui = Ui::new(iced::Size::new(1280., 820.), false).await;
    let edit = |app: &mut App, command| {
        let Dispatch::Messages(messages) = resolve(app, command) else {
            panic!()
        };
        for message in messages {
            let _ = app.update(message);
        }
    };
    for tool in [Tool::MsScissors, Tool::Select] {
        let _ = app.update(Message::Tool(tool));
        let snapshot = ui.semantics(&app);
        for id in ["header-undo", "header-redo", "selection-delete"] {
            let node = snapshot.nodes.iter().find(|n| n.id == id).expect(id);
            assert_eq!(node.enabled, tool == Tool::Select, "{id}");
        }
        if tool == Tool::MsScissors {
            for command in [Command::Undo, Command::Redo, Command::Delete, Command::Cut] {
                edit(&mut app, command);
                assert_eq!(app.tab.revision, revision, "{command:?}");
                assert_eq!(app.tab.doc, original);
                assert_eq!(app.tab.selected, [atom]);
                assert!(!app.tab.clipboard_busy);
            }
            let _ = app.update(Message::Shortcut(shortcuts::Action::DeleteKey));
            assert_eq!(app.tab.doc, original);
            assert_eq!(app.tab.selected, [atom]);
        }
    }
    edit(&mut app, Command::Redo);
    assert_eq!(app.tab.doc.atoms.len(), 2);
    edit(&mut app, Command::Undo);
    assert_eq!(app.tab.doc.atoms.len(), 1);
    edit(&mut app, Command::Delete);
    assert!(app.tab.doc.atoms.is_empty());
}

#[cfg(feature = "desktop-lite")]
#[test]
fn lite_opens_predict_only_for_results_or_work_the_drawing_has() {
    use reshiki::document::Point;

    let (mut app, _) = App::new();
    app.tab.busy = false;
    let a = app.tab.doc.add_atom("C", Point::default());
    let b = app.tab.doc.add_atom("C", Point::new(42., 0.));
    app.tab.doc.add_bond(a, b, 1, "plain");
    app.set_selection(vec![a, b]);
    let predict = || Message::MacMenu(Some(Command::PanelPredict));
    assert_eq!(app.update(predict()).units(), 0);
    assert!(!app.tab.nmr.is_pending());
    assert!(app.status.contains("no saved results"), "{}", app.status);

    let _ = app.update(Message::Nmr(crate::app::nmr::Action::Open));
    assert!(app.show_predict_tab());
    assert!(app.update(predict()).units() > 0);
}
