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
            "ReShiki",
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
