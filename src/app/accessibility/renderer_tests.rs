use super::*;
use iced::advanced::widget::Operation as _;
use iced::advanced::{renderer::Headless, widget::operation};
use iced_runtime::{UserInterface, user_interface::Cache};

fn snapshot(app: &App, renderer: &mut iced::Renderer, size: iced::Size) -> Snapshot {
    let mut ui = UserInterface::build(app.view(), size, Cache::new(), renderer);
    let mut collect = Collect::new(iced::Rectangle::with_size(size));
    ui.operate(renderer, &mut operation::black_box(&mut collect));
    let snapshot = collect.snapshot().clone();
    assert!(
        snapshot.duplicate_ids.is_empty(),
        "{:?}",
        snapshot.duplicate_ids
    );
    NativeTree::default()
        .update(&snapshot, "ReShiki", iced::Rectangle::with_size(size), 2.)
        .expect("the native consumer receives a valid live tree");
    snapshot
}

pub(super) fn assert_keys_palette(snapshot: &Snapshot) {
    let rows = snapshot
        .nodes
        .iter()
        .filter(|node| node.id.starts_with("help-row-"))
        .count();
    assert!(rows > 0);
    let mut controls = snapshot
        .nodes
        .iter()
        .filter(|node| !node.id.starts_with("help-row-"))
        .map(|node| node.id.as_str())
        .collect::<Vec<_>>();
    controls.sort_unstable();
    let mut expected = vec![
        "command-palette-close",
        "command-palette-filter-all",
        "command-palette-filter-edit",
        "command-palette-filter-file",
        "command-palette-filter-insert",
        "command-palette-filter-keys",
        "command-palette-filter-view",
        "help-about",
    ];
    if super::super::xtb::available() {
        expected.extend(["help-example-cycloaddition", "help-example-diels-alder"]);
    }
    expected.extend(["help-examples", "help-search"]);
    assert_eq!(controls, expected);
    for node in &snapshot.nodes {
        assert!(node.enabled, "{node:?}");
        if node.id.starts_with("command-palette-filter-") {
            assert_eq!(node.checked, Some(node.id.ends_with("keys")));
        }
    }
}

#[tokio::test]
#[ignore = "Opt-in real Studio widget tree and native action routing"]
async fn studio_copied_group_controls_focus_and_activate_only_while_present() {
    use crate::app::studio3d::Action as StudioAction;
    use reshiki::{accessibility::Role, document::Point};

    const SWAP: &str = "studio3d-reverse-copy";
    const COPY: &str = "studio3d-copy-group";
    const REPLACE: &str = "studio3d-attach-copied-group";
    const CLEAR: &str = "studio3d-clear-copied-group";

    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        std::env::var("RESHIKI_PERF_RENDERER").ok().as_deref(),
    )
    .await
    .expect("headless renderer");
    let size = crate::MIN_DESKTOP_SIZE;
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let _ = app.update(Message::WindowSize(size));
    let open_pair = |app: &mut App, a: &str, b: &str| {
        let doc = &mut app.tab.doc;
        let first = doc.add_atom(a, Point::default());
        let second = doc.add_atom(b, Point::new(doc.drawing_style.bond_length_world, 0.));
        doc.add_bond(first, second, 1, "plain");
        app.set_selection(vec![first]);
        let _ = app.studio3d_action(StudioAction::OpenLinkedFromSelection);
        assert!(app.active_is_studio3d());
        app.inspector_open = true;
    };

    // Select All gives a known pick order without synthesizing viewport clicks.
    open_pair(&mut app, "Cl", "F");
    let _ = app.update(Message::SelectAll);
    let initial = snapshot(&app, &mut renderer, size);
    assert!(
        initial
            .nodes
            .iter()
            .any(|n| n.id == COPY && n.name == "Copy group from F #2")
    );

    let mut cache = Cache::new();
    let bounds = iced::Rectangle::with_size(size);
    let mut press = |app: &mut App, id: &str, name: Option<&str>| {
        let mut ui =
            UserInterface::build(app.view(), size, std::mem::take(&mut cache), &mut renderer);
        if name.is_some() {
            let mut focus: Box<dyn iced::advanced::widget::Operation> =
                Box::new(FocusControl::new(id));
            loop {
                ui.operate(&renderer, focus.as_mut());
                let operation::Outcome::Chain(next) = focus.finish() else {
                    break;
                };
                focus = next;
            }
        }
        let mut collect = Collect::new(bounds);
        ui.operate(&renderer, &mut operation::black_box(&mut collect));
        let tree = collect.snapshot();
        assert!(tree.duplicate_ids.is_empty(), "{:?}", tree.duplicate_ids);
        NativeTree::default()
            .update(tree, "ReShiki", bounds, 2.)
            .expect("valid native tree");
        let mut action = activation(id.to_owned());
        ui.operate(&renderer, &mut operation::black_box(&mut action));
        cache = ui.into_cache();
        let Some(name) = name else {
            assert!(!tree.nodes.iter().any(|node| node.id == id), "removed {id}");
            assert!(
                matches!(action.finish(), operation::Outcome::None),
                "stale {id}"
            );
            return;
        };
        let mut focused = tree.nodes.iter().filter(|node| node.focused);
        let node = focused.next().unwrap_or_else(|| panic!("no focus on {id}"));
        assert!(focused.next().is_none(), "multiple controls focused");
        assert_eq!(node.id, id);
        assert_eq!(node.name, name);
        assert_eq!(node.role, Role::Button);
        assert!(node.enabled && node.visible_bounds.is_some(), "{node:?}");
        let operation::Outcome::Some(message @ Message::Studio3d(_)) = action.finish() else {
            panic!("no Studio action for {id}");
        };
        let version = app.accessibility.context_version;
        let _ = app.accessibility_action(Action::Dispatch(version, Box::new(message)));
    };

    press(&mut app, SWAP, Some("Reverse atom order"));
    press(&mut app, COPY, Some("Copy group from Cl #1"));
    assert!(app.studio_group.is_some());
    assert!(!app.tab.studio3d.as_ref().unwrap().can_undo());
    press(&mut app, COPY, None);
    press(&mut app, SWAP, None);

    // The linked ethane opens with the first methyl selected.
    app.add_tab();
    open_pair(&mut app, "C", "C");
    press(&mut app, REPLACE, Some("Replace CH₃ #1 with Cl"));
    assert_eq!(app.tab.studio3d.as_ref().unwrap().title_name(), "CH₃Cl");
    press(&mut app, REPLACE, None);
    let _ = app.update(Message::Undo);
    let studio = app.tab.studio3d.as_ref().unwrap();
    assert_eq!(studio.title_name(), "C₂H₆");
    assert!(!studio.can_undo());

    // Undo restores the target. Clearing the clipboard removes both actions.
    press(&mut app, CLEAR, Some("Clear copied group"));
    assert!(app.studio_group.is_none());
    press(&mut app, CLEAR, None);
    press(&mut app, REPLACE, None);
    assert!(app.tab.studio3d.as_ref().unwrap().can_redo());
}

#[tokio::test]
#[ignore = "Opt-in real App widget tree and overlay check"]
async fn changed_surfaces_expose_live_controls_and_mask_foreground_backgrounds() {
    let mut renderer =
        <iced::Renderer as Headless>::new(iced::Font::default(), iced::Pixels(16.), None)
            .await
            .unwrap();
    for size in [iced::Size::new(1280., 820.), crate::MIN_DESKTOP_SIZE] {
        let (mut app, _) = App::new();
        app.viewport = size;
        let a = app
            .tab
            .doc
            .add_atom("C", reshiki::document::Point::default());
        let b = app
            .tab
            .doc
            .add_atom("O", reshiki::document::Point { x: 42., y: 42. });
        app.tab.selected = vec![a, b];
        app.sync_numeric_transforms();
        app.tab
            .inspector_ui
            .update(super::super::inspector::Action::Section(
                super::super::inspector::Section::Transform,
                true,
            ));
        let tree = snapshot(&app, &mut renderer, size);
        for id in [
            "header-new",
            "header-search",
            "inspector-tab-Templates",
            "inspector-tab-Export",
            "help-open",
            "transform-rotation",
            "transform-width",
            "transform-more",
            "transform-proportions",
            "transform-apply",
        ] {
            assert!(tree.nodes.iter().any(|node| node.id == id), "missing {id}");
        }
        assert!(
            tree.nodes
                .iter()
                .any(|node| node.id == "inspector-tab-Templates" && node.name == "Add tab")
        );
        assert!(
            !tree
                .nodes
                .iter()
                .any(|node| node.id == "inspector-tab-Import")
        );
        assert!(
            tree.nodes
                .iter()
                .find(|node| node.id == "transform-width")
                .unwrap()
                .name
                .contains("pt")
        );
        assert_eq!(
            tree.nodes
                .iter()
                .find(|node| node.id == "transform-more")
                .unwrap()
                .expanded,
            Some(false)
        );
        assert!(!tree.nodes.iter().any(|node| node.id == "transform-tilt-x"));
        app.help_open = true;
        let help = snapshot(&app, &mut renderer, size);
        assert_keys_palette(&help);
        app.help_open = false;
        let _ = app.context_action(super::super::context_menu::Action::Open(
            super::super::context_menu::Page::Arrange,
            200.,
        ));
        let menu = snapshot(&app, &mut renderer, size);
        assert!(!menu.nodes.is_empty());
        assert!(menu.nodes.iter().all(|node| node.id.starts_with("menu-")));
        app.context_menu = None;
        app.inspector_tab = super::super::InspectorTab::Export;
        app.tab
            .inspector_ui
            .update(super::super::inspector::Action::FigureMenu(true));
        let formats = snapshot(&app, &mut renderer, size);
        assert!(!formats.nodes.is_empty());
        assert!(
            formats
                .nodes
                .iter()
                .all(|node| node.id.starts_with("figure-format-"))
        );
        app.tab.inspector_ui.close_menu();
        app.tab
            .inspector_ui
            .update(super::super::inspector::Action::ChemicalMenu(true));
        let chemicals = snapshot(&app, &mut renderer, size);
        assert_eq!(
            chemicals
                .nodes
                .iter()
                .map(|node| node.id.as_str())
                .collect::<Vec<_>>(),
            super::super::inspector::ChemicalFormat::ordered(app.appearance.chemdraw_format)
                .map(|format| format!("chemical-format-{}", format.code()))
        );
        app.tab.inspector_ui.close_menu();
        app.inspector_tab = super::super::InspectorTab::Templates;
        let add = snapshot(&app, &mut renderer, size);
        assert!(
            add.nodes.iter().any(|node| node.id == "add-search"
                && node.role == reshiki::accessibility::Role::TextInput)
        );
        let _ = app.update(Message::Templates(
            super::super::template_library::Action::AddMenu(true),
        ));
        let mut advanced = Activate::<Message>::new("add-advanced-import");
        {
            let mut ui = UserInterface::build(app.view(), size, Cache::new(), &mut renderer);
            ui.operate(&renderer, &mut operation::black_box(&mut advanced));
        }
        let operation::Outcome::Some(message) = advanced.finish() else {
            panic!("Add exposes the advanced Import route");
        };
        let _ = app.update(message);
        assert_eq!(app.inspector_tab, super::super::InspectorTab::Import);
        app.imports.set_text("CCO");
        app.imports.examples_menu = true;
        let examples = snapshot(&app, &mut renderer, size);
        assert_eq!(examples.nodes.len(), 4);
        assert!(
            examples
                .nodes
                .iter()
                .all(|node| node.id.starts_with("import-example-"))
        );
        app.imports.examples_menu = false;
        app.imports.menu = true;
        let insert = snapshot(&app, &mut renderer, size);
        assert_eq!(insert.nodes.len(), 1);
        assert_eq!(insert.nodes[0].id, "import-replace");
        app.imports.menu = false;
        let import = snapshot(&app, &mut renderer, size);
        assert!(
            import.nodes.iter().any(|node| node.id == "import-input"
                && node.role == reshiki::accessibility::Role::TextArea)
        );
        let _ = app.style_menu_action(super::super::color_popover::Action::Color);
        let color = snapshot(&app, &mut renderer, size);
        for id in [
            "color-preset-strong-teal",
            "color-preset-tint-teal",
            "color-library-recent",
            "color-library-document",
            "color-library-saved",
            "color-picker-open",
            "color-input",
            "style-color-apply",
        ] {
            assert!(color.nodes.iter().any(|node| node.id == id), "missing {id}");
        }
        for node in &color.nodes {
            assert!(
                node.id.starts_with("color-") || node.id == "style-color-apply",
                "background control exposed under the color menu: {node:?}"
            );
        }
        app.style_menu = None;
        let _ = app.inline_action(super::super::inline_text::Action::Begin(
            None,
            reshiki::document::Point::default(),
        ));
        let caption = snapshot(&app, &mut renderer, size);
        assert!(caption.nodes.iter().any(|node| node.id == "inline-caption"
            && node.role == reshiki::accessibility::Role::TextArea));
        app.finish_inline(false);
        app.inspector_tab = super::super::InspectorTab::Properties;
        app.tool = crate::canvas::Tool::Graphic(reshiki::graphics::GraphicKind::Arc);
        let arcs = snapshot(&app, &mut renderer, size);
        assert!(arcs.nodes.iter().any(|node| node.id == "arc-start"));
        assert!(arcs.nodes.iter().any(|node| node.id == "arc-sweep"));
        assert!(
            arcs.nodes
                .iter()
                .any(|node| node.id.starts_with("arc-preset-context-"))
        );
        assert!(
            arcs.nodes
                .iter()
                .any(|node| node.id.starts_with("arc-preset-inspector-"))
        );
    }
}

#[tokio::test]
#[ignore = "Opt-in real App widget tree and overlay check"]
async fn about_names_the_data_folder_with_an_open_button() {
    let mut renderer =
        <iced::Renderer as Headless>::new(iced::Font::default(), iced::Pixels(16.), None)
            .await
            .unwrap();
    let size = iced::Size::new(1280., 820.);
    let (mut app, _) = App::new();
    app.updates.open = true;
    app.updates.data_folder = Some(std::path::PathBuf::from("/home/me/.reshiki"));
    let tree = snapshot(&app, &mut renderer, size);
    let open = tree
        .nodes
        .iter()
        .find(|node| node.id == "updates-data-folder")
        .expect("About has the data folder's Open button");
    assert_eq!(open.name, "Open data folder");
    app.updates.data_warning = Some("Kept your data in /old: could not move it".into());
    let _ = snapshot(&app, &mut renderer, size);
    let _ = app.update(Message::Updates(
        super::super::updates::Action::OpenDataFolder,
    ));
    app.updates.data_folder = None;
    let tree = snapshot(&app, &mut renderer, size);
    assert!(
        !tree
            .nodes
            .iter()
            .any(|node| node.id == "updates-data-folder")
    );
}

#[tokio::test]
#[ignore = "Opt-in Studio inspector accessibility and layout check"]
async fn studio_gallery_can_be_opened_browsed_and_applied_by_native_controls() {
    use crate::app::studio3d::Action as StudioAction;
    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .unwrap();
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let size = crate::MIN_DESKTOP_SIZE;
    let _ = app.update(Message::WindowSize(size));
    let carbon = app
        .tab
        .doc
        .add_atom("C", reshiki::document::Point::default());
    let hydrogen = app
        .tab
        .doc
        .add_atom("H", reshiki::document::Point::new(30., 0.));
    app.tab.doc.add_bond(carbon, hydrogen, 1, "plain");
    app.set_selection(vec![carbon, hydrogen]);
    let _ = app.studio3d_action(StudioAction::OpenLinkedFromSelection);
    let _ = app.studio3d_action(StudioAction::SelectAtomFromList(1));
    app.inspector_open = true;
    let fits = |n: &reshiki::accessibility::Node| {
        n.visible_bounds.is_some_and(|v| {
            (v.width - n.bounds.width).abs() < 0.01 && (v.height - n.bounds.height).abs() < 0.01
        })
    };
    for id in [
        "studio3d-option-SetBuildPalette(FunctionalGroup)",
        "studio3d-category-Rings",
        "studio3d-fragment-Phenyl",
        "studio3d-category-Ligands",
        "studio3d-fragment-Bipy",
        "studio3d-category-Groups",
        "studio3d-fragment-TertButyl",
        "studio3d-attach-fragment",
    ] {
        let tree = snapshot(&app, &mut renderer, size);
        let node = tree
            .nodes
            .iter()
            .find(|n| n.id == id)
            .unwrap_or_else(|| panic!("missing {id}"));
        assert!(fits(node), "{node:?}");
        if id == "studio3d-attach-fragment" {
            assert!(node.name.contains("−tBu"), "{node:?}");
            assert_eq!(
                tree.nodes
                    .iter()
                    .filter(|n| n.id.starts_with("studio3d-fragment-") && fits(n))
                    .count(),
                15
            );
        }
        let mut ui = UserInterface::build(app.view(), size, Cache::new(), &mut renderer);
        let mut action = activation(id.to_owned());
        ui.operate(&renderer, &mut operation::black_box(&mut action));
        let operation::Outcome::Some(Message::Studio3d(message)) = action.finish() else {
            panic!("no Studio action for {id}");
        };
        drop(ui);
        let _ = app.studio3d_action(message);
    }
    assert!(app.tab.studio3d.as_ref().unwrap().can_undo());
    let tree = snapshot(&app, &mut renderer, size);
    assert!(
        tree.nodes
            .iter()
            .any(|n| n.id == "studio3d-attach-fragment" && !n.enabled)
    );
}

#[tokio::test]
async fn studio_controls_support_native_placement_measurement_and_input_export() {
    use crate::app::studio3d::{self, Action as StudioAction};
    use reshiki::accessibility::Role;
    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        Some("tiny-skia"),
    )
    .await
    .unwrap();
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let size = crate::MIN_DESKTOP_SIZE;
    let _ = app.update(Message::WindowSize(size));
    let _ = app.studio3d_action(StudioAction::OpenNewTab);
    app.inspector_open = true;

    // Resolve the same mapped actions used by the native callback, including
    // inputs that edit a Studio-local value rather than an App message.
    let mut resolve = |app: &App, id: &str, value: Option<&str>| {
        let tree = snapshot(app, &mut renderer, size);
        let node = tree
            .nodes
            .iter()
            .find(|n| n.id == id || (id.ends_with('-') && n.id.starts_with(id)))
            .unwrap_or_else(|| panic!("missing {id}"));
        assert!(node.enabled, "{node:?}");
        let mut op = if let Some(value) = value {
            assert!(node.role.takes_value());
            app.accessibility_set_value(node.id.clone(), value.to_owned())
        } else {
            activation(node.id.clone())
        };
        let mut ui = UserInterface::build(app.view(), size, Cache::new(), &mut renderer);
        ui.operate(&renderer, &mut operation::black_box(&mut op));
        let operation::Outcome::Some(Message::Studio3d(action)) = op.finish() else {
            panic!("no action for {id}");
        };
        action
    };
    for id in ["studio3d-rail-element-C", "studio3d-place-origin"] {
        let action = resolve(&app, id, None);
        let _ = app.studio3d_action(action);
    }
    assert!(app.tab.studio3d.as_ref().unwrap().can_undo());
    for (id, value) in [
        ("studio3d-option-SetPeriodic(true)", None),
        ("studio3d-tab-Cell", None),
        ("studio3d-cell-opacity", Some("75")),
        ("studio3d-export-input", None),
    ] {
        let action = resolve(&app, id, value);
        let _ = app.studio3d_action(action);
    }
    assert!(matches!(
        resolve(&app, "studio3d-save-bundle", None),
        StudioAction::SaveInputBundle
    ));
    let _ = app.studio3d_action(StudioAction::OpenNewTab);
    assert!(matches!(
        resolve(&app, "studio3d-import", None),
        StudioAction::ImportFile
    ));
    let xyz = "3\nA\nO 0 0 0\nH 0.96 0 0\nH 0 0.96 0\n3\nB\nO 1 0 0\nH 2.25 0 0\nH 1 0.96 0\n";
    let _ = app.studio3d_action(StudioAction::ImportedFile(
        app.tab.id,
        studio3d::prepare_import("water.xyz".into(), xyz).map(Some),
    ));
    for (id, value) in [
        ("studio3d-tool-Measure", None),
        ("studio3d-measure-number", Some("1")),
        ("studio3d-measure-pick", None),
        ("studio3d-measure-number", Some("2")),
        ("studio3d-measure-pick", None),
        ("studio3d-result-next-", None),
        ("studio3d-result-apply-", None),
        ("studio3d-export-input", None),
        ("studio3d-field-Method", Some("HF")),
    ] {
        let action = resolve(&app, id, value);
        let _ = app.studio3d_action(action);
    }
    assert!(matches!(
        resolve(&app, "studio3d-save-input", None),
        StudioAction::SaveActiveInput
    ));
    assert!(matches!(
        resolve(&app, "studio3d-send-to-2d", None),
        StudioAction::SendTo2d
    ));
    assert!(matches!(
        resolve(&app, "studio3d-export-trajectory", None),
        StudioAction::ExportTrajectory
    ));
    let tree = snapshot(&app, &mut renderer, size);
    assert!(
        tree.nodes
            .iter()
            .any(|n| n.id == "studio3d-field-Method" && n.value.as_deref() == Some("HF"))
    );
    assert!(tree.nodes.iter().any(|n| n.id == "studio3d-measurement"
        && n.role == Role::Status
        && n.name.contains("1.250 Å")));
    assert!(
        tree.nodes
            .iter()
            .any(|n| n.id == "studio3d-tool-Measure" && n.checked == Some(true))
    );
    assert!(
        tree.nodes
            .iter()
            .any(|n| n.id == "studio3d-input-geometry" && n.name.contains("applied frame 2"))
    );
}
