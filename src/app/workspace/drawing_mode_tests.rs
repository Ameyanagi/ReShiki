//! 2D drawing mode in the full app, and the short workspace of ReShiki Lite.
use super::*;
use crate::app::{drawing_polish_qa::Ui, settings_page};
use iced::Size;

fn ready() -> App {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.recovered.clear();
    app.tool = Tool::Select;
    app
}

async fn window(app: &mut App) -> Ui {
    let size = Size::new(1280., 820.);
    let _ = app.update(Message::WindowSize(size));
    Ui::with_backend(size, false, Some("tiny-skia")).await
}

fn drawing_mode(app: &mut App, on: bool) {
    let _ = app.update(Message::Settings(settings_page::Action::DrawingFocus(on)));
}

fn shows(ui: &mut Ui, app: &App, id: &str) -> bool {
    ui.semantics(app).nodes.iter().any(|node| node.id == id)
}

/// Ids and positions of the palette's tools and then atoms, in reading order.
fn palette(ui: &mut Ui, app: &App) -> Vec<(String, iced::Rectangle)> {
    let snapshot = ui.semantics(app);
    assert!(snapshot.duplicate_ids.is_empty());
    snapshot
        .nodes
        .into_iter()
        .filter(|node| node.id.starts_with("tool-") || node.id.starts_with("element-"))
        .map(|node| (node.id, node.bounds))
        .collect()
}

#[cfg(not(feature = "desktop-lite"))]
#[tokio::test]
async fn drawing_mode_only_drops_tilt_from_the_full_palette() {
    let mut app = ready();
    let mut ui = window(&mut app).await;
    let ids = |ui: &mut Ui, app: &App| {
        palette(ui, app)
            .into_iter()
            .map(|(id, _)| id)
            .collect::<Vec<_>>()
    };
    let mut full = ids(&mut ui, &app);
    assert!(shows(&mut ui, &app, "header-studio-3d"));
    drawing_mode(&mut app, true);
    full.retain(|id| id != "tool-Tilt");
    assert_eq!(ids(&mut ui, &app), full);
    ui.activate(&mut app, "header-full-workspace");
    assert!(!app.drawing_focus());
}

#[cfg(feature = "desktop-lite")]
mod lite {
    use super::*;
    use reshiki::graphics::GraphicKind as G;

    const SPECIALIST: [Tool; 9] = [
        Tool::MsScissors,
        Tool::Chain(reshiki::chains::ChainMode::Snaking),
        Tool::Graphic(G::Line),
        Tool::Graphic(G::Path),
        Tool::Graphic(G::Rectangle),
        Tool::Graphic(G::Table),
        Tool::Graphic(G::Orbital(reshiki::scientific::OrbitalKind::P)),
        Tool::Equipment,
        Tool::Icons,
    ];

    #[tokio::test]
    async fn the_palette_shows_core_tools_and_the_tool_in_hand() {
        let mut app = ready();
        let mut ui = window(&mut app).await;
        let core = palette(&mut ui, &app);
        let expected = [
            Tool::Select,
            Tool::Lasso,
            Tool::Erase,
            Tool::Bond(1),
            Tool::Bond(2),
            Tool::Bond(3),
            app.toolbar.bond,
            Tool::Atom,
            app.toolbar.ring,
            Tool::Chain(reshiki::chains::ChainMode::Straight),
            Tool::Arrow,
            Tool::Text,
            Tool::Graphic(app.toolbar.bracket.kind),
            app.toolbar.symbol,
        ]
        .map(|tool| format!("tool-{tool:?}"));
        assert_eq!(
            core.iter()
                .map(|(id, _)| id.clone())
                .filter(|id| id.starts_with("tool-"))
                .collect::<Vec<_>>(),
            expected
        );

        for tool in SPECIALIST {
            let id = format!("tool-{tool:?}");
            let _ = app.update(Message::Tool(tool));
            assert_eq!(app.tool, tool);
            let mut shown = palette(&mut ui, &app);
            let index = shown.iter().position(|(shown, _)| *shown == id);
            assert_eq!(index, Some(expected.len()), "{id} is not the last tool");
            shown.remove(expected.len());
            assert_eq!(shown, core, "{id} moved the core tools or the atoms");
            let _ = app.update(Message::Tool(Tool::Select));
            assert_eq!(palette(&mut ui, &app), core);
        }
    }

    #[tokio::test]
    async fn nothing_offers_or_makes_a_switch_to_a_full_workspace() {
        let mut app = ready();
        let mut ui = window(&mut app).await;
        assert!(app.title().ends_with("— ReShiki Lite"));
        assert!(!shows(&mut ui, &app, "header-full-workspace"));
        assert!(!shows(&mut ui, &app, "header-studio-3d"));

        let saved = app.appearance.clone();
        for on in [true, false] {
            drawing_mode(&mut app, on);
            assert!(app.drawing_focus());
            assert!(app.appearance == saved);
        }
        let _ = app.update(Message::Settings(settings_page::Action::Restore(
            settings_page::Section::Drawing,
        )));
        assert!(app.drawing_focus());

        let _ = app.update(Message::Commands(crate::app::command_palette::Action::Open));
        for name in ["Show all tools", "Use 2D drawing mode"] {
            let listed = app.commands.catalog().iter().any(|c| c.name == name);
            assert!(!listed, "{name}");
        }
        let _ = app.update(Message::Commands(
            crate::app::command_palette::Action::Close,
        ));
        let _ = app.update(Message::Settings(settings_page::Action::Open(Some(
            settings_page::Section::Drawing,
        ))));
        assert!(shows(&mut ui, &app, "settings-smart-guides"));
        assert!(!shows(&mut ui, &app, "settings-drawing-focus"));
        let _ = app.update(Message::Settings(settings_page::Action::Open(Some(
            settings_page::Section::Calculations,
        ))));
        assert!(shows(&mut ui, &app, "settings-model-3d-method-auto"));
        assert!(!shows(&mut ui, &app, "settings-mlip-low-memory"));
        assert!(!app.settings.mlip.probing_hardware);
    }

    #[tokio::test]
    async fn a_model_in_the_file_keeps_tilt_and_studio() {
        let mut app = ready();
        let mut ui = window(&mut app).await;
        let (doc, modeled, _) = crate::canvas::tilt::shown(reshiki::models3d::Display::Both);
        app.tab.doc = doc.clone();
        let shown = palette(&mut ui, &app);
        assert!(shown.iter().any(|(id, _)| id == "tool-Tilt"));
        assert!(!shown.iter().any(|(id, _)| id == "tool-MsScissors"));
        let _ = app.update(Message::Tool(Tool::MsScissors));
        let mut cutting = palette(&mut ui, &app);
        let scissors = cutting.iter().position(|(id, _)| id == "tool-MsScissors");
        cutting.remove(scissors.expect("the tool in hand is shown"));
        assert_eq!(cutting, shown, "MS Scissors moved the tools or the atoms");
        let _ = app.update(Message::Tool(Tool::Select));

        let drawing = app.tab.id;
        app.set_selection(modeled.to_vec());
        assert!(app.main_context_menu_action("Edit in 3D").is_some());
        let _ = app.update(Message::Studio3d(
            crate::app::studio3d::Action::OpenLinkedFromSelection,
        ));
        assert!(app.active_is_studio3d());
        assert!(app.title().ends_with("— ReShiki Lite 3D"));
        assert!(shows(&mut ui, &app, "header-studio-3d"));
        let _ = app.update(Message::Tabs(crate::app::tabs::Action::Select(drawing)));
        assert!(app.drawing_focus());
        ui.activate(&mut app, "header-studio-3d");
        assert!(app.active_is_studio3d());
        // From an empty drawing it goes back to that tab, not to a new Studio.
        let studio = app.tab.id;
        app.add_tab();
        assert!(!app.active_is_studio3d());
        ui.activate(&mut app, "header-studio-3d");
        assert_eq!(app.tab.id, studio);
        let _ = app.update(Message::Tabs(crate::app::tabs::Action::Select(drawing)));
        assert_eq!(app.tab.doc, doc);
        assert!(!app.tab.history.can_undo());
    }

    #[test]
    fn specialist_commands_stay_out_of_the_row() {
        let mut app = ready();
        let id = app.tab.doc.add_atom("C", Default::default());
        app.set_selection(vec![id]);
        // A new drawing starts in keyboard drawing, which hides its own command.
        let _ = app.update(Message::KeyboardDrawing(
            crate::app::keyboard_drawing::Action::Leave,
        ));
        assert!(
            !app.context_commands()
                .iter()
                .any(|command| command.label == "Keyboard drawing")
        );
        // F8 still starts it, and the row then offers its own commands.
        let _ = app.update(Message::KeyboardDrawing(
            crate::app::keyboard_drawing::Action::Toggle,
        ));
        assert!(app.keyboard_drawing_active());
        assert!(!app.context_commands().is_empty());
    }
}
