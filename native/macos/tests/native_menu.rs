//! Exercise the native macOS menu bar on the real main thread.
#[cfg(target_os = "macos")]
fn main() -> Result<(), String> {
    use objc2_app_kit::{
        NSApplication, NSEvent, NSEventModifierFlags, NSEventType, NSMenuDelegate,
    };
    use objc2_foundation::{MainThreadMarker, NSPoint, NSString};
    use reshiki_macos::menu::{Item, KeyEquivalent, MenuRole, Modifiers, SystemAction, TopMenu};

    let main = MainThreadMarker::new().ok_or("native_menu must run on the main thread")?;
    let cmd = Modifiers {
        command: true,
        ..Modifiers::default()
    };
    let menus = vec![
        TopMenu {
            title: "ReShiki",
            role: MenuRole::Application,
            passthrough_keys: false,
            items: vec![
                Item::Command {
                    id: 1,
                    title: "About ReShiki",
                    shortcut: None,
                },
                Item::Separator,
                Item::Services { title: "Services" },
                Item::Separator,
                Item::System {
                    title: "Hide ReShiki",
                    action: SystemAction::Hide,
                    shortcut: Some(KeyEquivalent {
                        key: "h",
                        modifiers: cmd,
                    }),
                },
                Item::Separator,
                Item::Command {
                    id: 99,
                    title: "Quit ReShiki",
                    shortcut: Some(KeyEquivalent {
                        key: "q",
                        modifiers: cmd,
                    }),
                },
            ],
        },
        TopMenu {
            title: "Edit",
            role: MenuRole::Standard,
            passthrough_keys: true,
            items: vec![
                Item::Command {
                    id: 10,
                    title: "Copy",
                    shortcut: Some(KeyEquivalent {
                        key: "c",
                        modifiers: cmd,
                    }),
                },
                Item::Submenu {
                    title: "Copy As",
                    items: vec![Item::Command {
                        id: 11,
                        title: "SMILES",
                        shortcut: Some(KeyEquivalent {
                            key: "c",
                            modifiers: Modifiers {
                                command: true,
                                option: true,
                                ..Modifiers::default()
                            },
                        }),
                    }],
                },
            ],
        },
        TopMenu {
            title: "Window",
            role: MenuRole::Window,
            passthrough_keys: false,
            items: vec![Item::System {
                title: "Minimize",
                action: SystemAction::Minimize,
                shortcut: Some(KeyEquivalent {
                    key: "m",
                    modifiers: cmd,
                }),
            }],
        },
        TopMenu {
            title: "Help",
            role: MenuRole::Help,
            passthrough_keys: true,
            items: vec![Item::Command {
                id: 20,
                title: "Help & Shortcuts",
                shortcut: Some(KeyEquivalent {
                    key: "?",
                    modifiers: cmd,
                }),
            }],
        },
    ];

    let (guard, mut rx) = reshiki_macos::menu::install(&menus)?;
    let app = NSApplication::sharedApplication(main);
    let menubar = app.mainMenu().ok_or("mainMenu was not installed")?;
    assert_eq!(menubar.numberOfItems(), 4);
    assert!(app.servicesMenu().is_some());
    assert!(app.windowsMenu().is_some());
    assert!(app.helpMenu().is_some());

    let edit_top = menubar
        .itemAtIndex(1)
        .ok_or("missing Edit top-level menu item")?;
    let edit_menu = edit_top.submenu().ok_or("missing Edit submenu")?;
    assert_eq!(edit_menu.title().to_string(), "Edit");
    let copy_item = edit_menu.itemAtIndex(0).ok_or("missing Copy menu item")?;
    let copy_as_item = edit_menu
        .itemAtIndex(1)
        .ok_or("missing Copy As submenu item")?;
    let copy_as_menu = copy_as_item.submenu().ok_or("missing Copy As submenu")?;
    let smiles_item = copy_as_menu
        .itemAtIndex(0)
        .ok_or("missing SMILES menu item")?;

    // While menus are closed, passthrough key equivalents are cleared so AppKit
    // never intercepts Cmd+C / Opt+Cmd+C before Iced's text inputs and canvas.
    assert_eq!(copy_item.keyEquivalent().to_string(), "");
    assert_eq!(smiles_item.keyEquivalent().to_string(), "");

    let key_event = |chars: &str, flags: NSEventModifierFlags| -> Result<_, String> {
        let s = NSString::from_str(chars);
        NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
            NSEventType::KeyDown,
            NSPoint::new(0.0, 0.0),
            flags,
            0.0,
            0,
            None,
            &s,
            &s,
            false,
            0,
        )
        .ok_or_else(|| format!("could not synthesize key event for {chars:?}"))
    };

    let cmd_c = key_event("c", NSEventModifierFlags::Command)?;
    assert!(
        !menubar.performKeyEquivalent(&cmd_c),
        "Cmd+C must pass through to Iced instead of being intercepted by Edit menu"
    );
    assert!(rx.try_recv().is_err());

    let opt_cmd_c = key_event(
        "c",
        NSEventModifierFlags::Command | NSEventModifierFlags::Option,
    )?;
    assert!(
        !menubar.performKeyEquivalent(&opt_cmd_c),
        "Opt+Cmd+C must pass through to Iced"
    );
    assert!(rx.try_recv().is_err());

    // Opening a menu restores all shortcut badges for visual display.
    let delegate = edit_menu
        .delegate()
        .ok_or("Edit menu missing shortcut delegate")?;
    delegate.menuWillOpen(&edit_menu);
    assert_eq!(copy_item.keyEquivalent().to_string(), "c");
    assert_eq!(
        copy_item.keyEquivalentModifierMask(),
        NSEventModifierFlags::Command
    );
    assert_eq!(smiles_item.keyEquivalent().to_string(), "c");
    assert_eq!(
        smiles_item.keyEquivalentModifierMask(),
        NSEventModifierFlags::Command | NSEventModifierFlags::Option
    );

    // Clicking Edit -> Copy and Edit -> Copy As -> SMILES delivers their IDs.
    edit_menu.performActionForItemAtIndex(0);
    assert_eq!(rx.try_recv().ok(), Some(10));
    copy_as_menu.performActionForItemAtIndex(0);
    assert_eq!(rx.try_recv().ok(), Some(11));

    // Closing the menu clears passthrough key equivalents again.
    delegate.menuDidClose(&edit_menu);
    assert_eq!(copy_item.keyEquivalent().to_string(), "");
    assert!(!menubar.performKeyEquivalent(&cmd_c));
    assert!(rx.try_recv().is_err());

    // Key equivalent on the Application menu (Cmd+Q) IS handled by AppKit and
    // delivers the Quit command id 99.
    let cmd_q = key_event("q", NSEventModifierFlags::Command)?;
    assert!(
        menubar.performKeyEquivalent(&cmd_q),
        "Cmd+Q must be handled by the Application menu"
    );
    assert_eq!(rx.try_recv().ok(), Some(99));

    drop(guard);
    assert!(app.mainMenu().is_none());
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn main() {}
