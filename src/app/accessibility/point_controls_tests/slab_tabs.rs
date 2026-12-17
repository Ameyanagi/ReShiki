//! Real Cell widgets in two Studio tabs, including keys delivered in one Iced update.
use super::*;
use crate::app::studio3d::{Action, InspectorPage, Preset};

const GAP: &str = "studio3d-slab-gap";
const EXTRA: &str = "studio3d-slab-extra";
const APPLY: &str = "studio3d-slab-set-gap";

fn open_slab(app: &mut App, gap: &str, extra: &str) {
    for action in [
        Action::OpenNewTab,
        Action::LoadPreset(Preset::Pt111Slab),
        Action::SelectPage(InspectorPage::Cell),
        Action::SetSlabBottomInput(gap.into()),
        Action::SetVacuumInput(extra.into()),
    ] {
        let _ = app.studio3d_action(action);
    }
}

fn value(ui: &mut Ui, app: &App, id: &str) -> String {
    ui.snapshot(app)
        .nodes
        .into_iter()
        .find(|n| n.id == id)
        .unwrap()
        .value
        .unwrap()
}

async fn dispatch(ui: &mut Ui, app: &mut App, messages: Vec<Message>) {
    for message in messages {
        let task = app.update(message);
        ui.run_task(app, task).await;
    }
}

#[tokio::test]
async fn studio_slab_tab_ownership_tiny_skia() {
    ownership("tiny-skia").await;
}

#[tokio::test]
#[ignore = "Requires a wgpu adapter"]
async fn studio_slab_tab_ownership_wgpu() {
    ownership("wgpu").await;
}

async fn ownership(backend: &str) {
    let size = Size::new(1280., 1080.);
    let mut ui = Ui::with_backend(size, Some(backend)).await;
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let _ = app.update(Message::WindowSize(size));
    open_slab(&mut app, "1", "6");
    let source = app.tab.id;
    open_slab(&mut app, "3", "5");
    let target = app.tab.id;
    let bottom = |app: &App| {
        // The first Pt of this preset is in the bottom layer.
        let json = app
            .tab
            .studio3d
            .as_ref()
            .unwrap()
            .to_recovery_json()
            .unwrap();
        let doc: serde_json::Value = serde_json::from_str(&json).unwrap();
        doc["structure"]["atoms"][0]["xyz"][2].as_f64().unwrap()
    };
    app.select_tab(app.tab_index(source).unwrap());
    let next = key(Named::Tab, Modifiers::CTRL, false);
    let previous = key(Named::Tab, Modifiers::CTRL | Modifiers::SHIFT, false);
    let seven = character("7", Code::Digit7, Modifiers::empty());

    for (id, batch) in [
        (GAP, false),
        (EXTRA, false),
        (GAP, true),
        (EXTRA, true),
        (APPLY, true),
    ] {
        ui.focus(&app, id);
        let event = if id == APPLY {
            key(Named::Enter, Modifiers::empty(), false)
        } else {
            assert!(ui.command(&app, "a", Code::KeyA).1.is_empty());
            seven.clone()
        };
        if batch {
            let mut tree = UserInterface::build(
                app.view(),
                size,
                std::mem::take(&mut ui.cache),
                &mut ui.renderer,
            );
            let mut messages = Vec::new();
            let _ = tree.update(
                &[next.clone(), event],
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
            dispatch(&mut ui, &mut app, messages).await;
        } else {
            // A fresh tree must not retain the source's text selection.
            for key in [next.clone(), event] {
                let (_, messages) = ui.event(&app, key);
                dispatch(&mut ui, &mut app, messages).await;
            }
        }
        assert_eq!(app.tab.id, target);
        assert!((bottom(&app) - 2.).abs() < 1e-8);
        if id == APPLY {
            assert!(!ui.snapshot(&app).nodes.iter().any(|n| n.id == APPLY));
            let _ = app.studio3d_action(Action::SelectPage(InspectorPage::Cell));
        }
        assert_eq!(value(&mut ui, &app, GAP), "3");
        assert_eq!(value(&mut ui, &app, EXTRA), "5");
        if id == EXTRA && batch {
            // The next Enter comes from A while B's valid Set gap is hidden.
            let _ = app.studio3d_action(Action::SelectPage(InspectorPage::Build));
        }
        let (_, messages) = ui.event(&app, previous.clone());
        dispatch(&mut ui, &mut app, messages).await;
        assert_eq!(app.tab.id, source);
    }

    assert_eq!(value(&mut ui, &app, GAP), "1");
    assert_eq!(value(&mut ui, &app, EXTRA), "6");
    ui.focus(&app, GAP);
    assert!(ui.command(&app, "a", Code::KeyA).1.is_empty());
    let (_, messages) = ui.event(&app, seven);
    dispatch(&mut ui, &mut app, messages).await;
    assert_eq!(value(&mut ui, &app, GAP), "7");
    ui.focus(&app, APPLY);
    let task = app.update(ui.activate_focused(&app));
    ui.run_task(&mut app, task).await;
    assert!((bottom(&app) - 7.).abs() < 1e-8);
    assert_eq!(value(&mut ui, &app, GAP), "");
}

#[tokio::test]
async fn studio_slab_native_set_value_reaches_both_inputs() {
    let size = crate::MIN_DESKTOP_SIZE;
    let mut ui = Ui::with_backend(size, Some("tiny-skia")).await;
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let _ = app.update(Message::WindowSize(size));
    open_slab(&mut app, "1", "6");
    // No scrolling or disclosure changes before using the slab controls.
    let snapshot = ui.snapshot(&app);
    for id in [
        GAP,
        EXTRA,
        APPLY,
        "studio3d-slab-bottom",
        "studio3d-slab-center",
        "studio3d-slab-side",
        "studio3d-slab-add-vacuum",
    ] {
        let node = snapshot.nodes.iter().find(|n| n.id == id).unwrap();
        let visible = node
            .visible_bounds
            .unwrap_or_else(|| panic!("{id} is offscreen"));
        assert!(
            visible.height + 0.1 >= node.bounds.height && visible.width + 0.1 >= node.bounds.width,
            "{id} is clipped"
        );
    }
    for (id, edit) in [(GAP, "3.25"), (EXTRA, "8.5")] {
        ui.focus(&app, id);
        let snapshot = ui.snapshot(&app);
        let tree = app
            .accessibility
            .tree
            .update(&snapshot, "ReShiki", Rectangle::with_size(size), 1.)
            .unwrap();
        let (target, node) = tree
            .nodes
            .iter()
            .find(|(_, n)| n.author_id() == Some(id))
            .unwrap();
        assert!(node.supports_action(accesskit::Action::SetValue));
        let request = accesskit::ActionRequest {
            action: accesskit::Action::SetValue,
            target_tree: accesskit::TreeId::ROOT,
            target_node: *target,
            data: Some(accesskit::ActionData::Value(edit.into())),
        };
        let task = app.update(Message::Accessibility(super::super::Action::Native(
            app.accessibility.generation,
            app.accessibility.context_version,
            request,
        )));
        ui.run_task(&mut app, task).await;
        assert_eq!(value(&mut ui, &app, id), edit);
    }
}
