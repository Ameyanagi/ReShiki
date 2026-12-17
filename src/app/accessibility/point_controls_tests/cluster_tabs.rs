//! Tab switches while the Studio clipboard owns a keyboard gesture.
use super::*;
use crate::app::studio3d::{Action, InspectorPage, Preset};

#[tokio::test]
async fn studio_cluster_tab_ownership_tiny_skia() {
    ownership("tiny-skia").await;
}

#[tokio::test]
#[ignore = "Requires a wgpu adapter"]
async fn studio_cluster_tab_ownership_wgpu() {
    ownership("wgpu").await;
}

async fn ownership(backend: &str) {
    let size = Size::new(1280., 920.);
    let mut ui = Ui::with_backend(size, Some(backend)).await;
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let _ = app.update(Message::WindowSize(size));
    let open = |app: &mut App, preset| {
        for action in [
            Action::OpenNewTab,
            Action::LoadPreset(preset),
            Action::SelectPage(InspectorPage::Build),
            Action::SelectAllAtoms,
        ] {
            let _ = app.studio3d_action(action);
        }
        app.tab.id
    };
    let source = open(&mut app, Preset::Ethanol);
    ui.focus(&app, "studio3d-copy-cluster");
    let _ = app.update(ui.activate_focused(&app));
    let target = open(&mut app, Preset::Benzene);
    let _ = app.studio3d_action(Action::SelectPage(InspectorPage::Compute));
    let document = |app: &App| {
        app.tab
            .studio3d
            .as_ref()
            .unwrap()
            .to_recovery_json()
            .unwrap()
    };
    let mut expected = document(&app);
    app.select_tab(app.tab_index(source).unwrap());

    let paste = "studio3d-paste-cluster";
    for (id, value) in [
        (paste, None),
        ("studio3d-copy-cluster", None),
        ("studio3d-motion-RotateSelection(true)", None),
        ("studio3d-motion-MoveSelection(true)", None),
        ("studio3d-cluster-axis-Y", None),
        ("studio3d-cluster-angle", Some("15")),
        ("studio3d-cluster-step", Some("0.25")),
        ("studio3d-cluster-height", Some("2.5")),
        ("studio3d-cluster-tilt", Some("0")),
        ("studio3d-cluster-azimuth", Some("0")),
        ("studio3d-cluster-site-Bridge", None),
        ("studio3d-cluster-cancel", None),
        ("studio3d-cluster-apply", None),
    ] {
        if id == "studio3d-cluster-height" {
            // Each slab now has its own editable, uncommitted placement.
            for tab in [target, source] {
                app.select_tab(app.tab_index(tab).unwrap());
                let _ = app.studio3d_action(Action::LoadPreset(Preset::Pt111Slab));
                let _ = app.studio3d_action(Action::BakeSupercell);
                let _ = app.studio3d_action(Action::PasteCluster);
                assert_eq!(app.tab.id, tab);
                if tab == target {
                    expected = document(&app);
                }
            }
        }
        if id == "studio3d-cluster-apply" {
            // Both previews must be valid so a misrouted Enter would place the molecule.
            for tab in [target, source] {
                app.select_tab(app.tab_index(tab).unwrap());
                let _ = app.studio3d_action(Action::SetClusterHeight("5".into()));
                assert!(
                    ui.snapshot(&app)
                        .nodes
                        .iter()
                        .any(|n| n.id == id && n.enabled)
                );
            }
        }
        ui.focus(&app, id);
        let event = if value.is_some() {
            assert!(ui.command(&app, "a", Code::KeyA).1.is_empty());
            character("4", Code::Digit4, Modifiers::empty())
        } else {
            key(Named::Enter, Modifiers::empty(), false)
        };

        let mut tree = UserInterface::build(
            app.view(),
            size,
            std::mem::take(&mut ui.cache),
            &mut ui.renderer,
        );
        let mut messages = Vec::new();
        let _ = tree.update(
            &[key(Named::Tab, Modifiers::CTRL, false), event],
            mouse::Cursor::Unavailable,
            &mut ui.renderer,
            &mut iced::advanced::clipboard::Null,
            &mut messages,
        );
        ui.cache = tree.into_cache();
        assert!(matches!(
            messages.as_slice(),
            [Message::Tabs(_), Message::Studio3d(Action::CellInput(..))]
        ));
        for msg in messages {
            let task = app.update(msg);
            ui.run_task(&mut app, task).await;
        }
        assert_eq!(app.tab.id, target);
        assert_eq!(document(&app), expected, "{id}");
        if id == paste {
            let _ = app.studio3d_action(Action::SelectPage(InspectorPage::Build));
        }
        let snapshot = ui.snapshot(&app);
        let node = snapshot.nodes.iter().find(|n| n.id == id).unwrap();
        assert!(!node.focused, "{id}");
        assert_eq!(node.value.as_deref(), value, "{id}");
        if matches!(
            id,
            "studio3d-cluster-axis-Y" | "studio3d-cluster-site-Bridge"
        ) {
            assert_eq!(node.checked, Some(false), "{id}");
        }
        if id == "studio3d-copy-cluster" {
            // The retained copy button must not replace ethanol with benzene.
            assert_eq!(
                snapshot.nodes.iter().find(|n| n.id == paste).unwrap().name,
                "Paste 9 atoms"
            );
        }
        app.select_tab(app.tab_index(source).unwrap());
    }

    // With explicit focus back on the source, a normal edit still works.
    let height = "studio3d-cluster-height";
    ui.focus(&app, height);
    assert!(ui.command(&app, "a", Code::KeyA).1.is_empty());
    for msg in ui
        .event(&app, character("4", Code::Digit4, Modifiers::empty()))
        .1
    {
        let _ = app.update(msg);
    }
    assert!(
        ui.snapshot(&app)
            .nodes
            .iter()
            .any(|n| n.id == height && n.value.as_deref() == Some("4"))
    );

    // The same copy and slab should work end-to-end without a pointer.
    let _ = app.studio3d_action(Action::CancelCluster);
    keyboard_placement(&mut ui, &mut app).await;
}

async fn keyboard_placement(ui: &mut Ui, app: &mut App) {
    let paste = "studio3d-paste-cluster";
    let apply = "studio3d-cluster-apply";
    let bridge = "studio3d-cluster-site-Bridge";
    let context = |app: &App| app.tab.studio3d.as_ref().unwrap().accessibility_context();
    let before = context(app);
    ui.focus(app, paste);
    for (digit, code) in [("0", Code::Digit0), ("5", Code::Digit5)] {
        let task = app.update(ui.activate_focused(app));
        ui.run_task(app, task).await;
        ui.assert_focused(app, "studio3d-cluster-site-Top");
        ui.tab(app, false);
        ui.assert_focused(app, bridge);
        let _ = app.update(ui.activate_focused(app));
        assert!(
            ui.snapshot(app)
                .nodes
                .iter()
                .any(|n| n.id == bridge && n.checked == Some(true))
        );
        for id in ["studio3d-cluster-site-Hollow", "studio3d-cluster-height"] {
            ui.tab(app, false);
            ui.assert_focused(app, id);
        }
        assert!(ui.command(app, "a", Code::KeyA).1.is_empty());
        for msg in ui.event(app, character(digit, code, Modifiers::empty())).1 {
            let _ = app.update(msg);
        }
        let valid = digit == "5";
        assert!(
            ui.snapshot(app)
                .nodes
                .iter()
                .any(|n| n.id == apply && n.enabled == valid)
        );
        for id in [
            "studio3d-cluster-tilt",
            "studio3d-cluster-azimuth",
            "studio3d-cluster-cancel",
        ] {
            ui.tab(app, false);
            ui.assert_focused(app, id);
        }
        if valid {
            assert!(matches!(
                ui.activate(app, apply),
                operation::Outcome::Some(Message::Studio3d(Action::ApplyCluster))
            ));
            ui.tab(app, false);
            ui.assert_focused(app, "studio3d-cluster-fit");
            let _ = app.update(ui.activate_focused(app));
            ui.tab(app, false);
            ui.assert_focused(app, apply);
        } else {
            assert!(matches!(ui.activate(app, apply), operation::Outcome::None));
        }
        let task = app.update(ui.activate_focused(app)); // Apply or Cancel
        ui.run_task(app, task).await;
        ui.assert_focused(app, paste);
        if !valid {
            assert_eq!(context(app).0, before.0);
            assert!(context(app).1.is_empty());
        }
    }
    assert_ne!(context(app).0, before.0);
    assert_eq!(context(app).1, (56..65).collect::<Vec<_>>());
    for id in [
        "studio3d-cluster-deselect",
        "studio3d-cluster-axis-X",
        "studio3d-cluster-axis-Y",
        "studio3d-cluster-axis-Z",
        "studio3d-cluster-axis-Normal",
    ] {
        ui.tab(app, false);
        ui.assert_focused(app, id);
    }
    let _ = app.update(ui.activate_focused(app));
    assert!(
        ui.snapshot(app)
            .nodes
            .iter()
            .any(|n| n.id == "studio3d-cluster-axis-Normal" && n.checked == Some(true))
    );
}

#[tokio::test]
async fn studio_cluster_assistive_input_respects_the_pending_placement() {
    let size = Size::new(1280., 920.);
    let mut ui = Ui::with_backend(size, Some("tiny-skia")).await;
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let _ = app.update(Message::WindowSize(size));
    for action in [
        Action::OpenNewTab,
        Action::LoadPreset(Preset::Ethanol),
        Action::SelectPage(InspectorPage::Build),
        Action::SelectAllAtoms,
        Action::CopyCluster,
    ] {
        let _ = app.studio3d_action(action);
    }
    for (field, value) in [
        ("step", "0.4"),
        ("angle", "38"),
        ("height", "4"),
        ("tilt", "14"),
        ("azimuth", "-22"),
    ] {
        if field == "height" {
            for action in [
                Action::OpenNewTab,
                Action::LoadPreset(Preset::Pt111Slab),
                Action::BakeSupercell,
                Action::SelectPage(InspectorPage::Build),
                Action::PasteCluster,
            ] {
                let _ = app.studio3d_action(action);
            }
        }
        let id = format!("studio3d-cluster-{field}");
        let saved = |app: &App| {
            app.tab
                .studio3d
                .as_ref()
                .unwrap()
                .to_recovery_json()
                .unwrap()
        };
        let before = saved(&app);
        let operation::Outcome::Some(edit) = ui.set_value(&app, &id, value) else {
            panic!("expected a live editor for {field}");
        };
        let _ = app.update(edit);
        let snapshot = ui.snapshot(&app);
        let node = snapshot.nodes.iter().find(|n| n.id == id).unwrap();
        assert_eq!(node.value.as_deref(), Some(value), "{id}");
        assert_eq!(
            saved(&app),
            before,
            "editing {field} must not commit coordinates"
        );
    }
}
