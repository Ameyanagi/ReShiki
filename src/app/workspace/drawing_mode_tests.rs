//! 2D drawing mode: a short palette that never loses the tool in hand.
use super::*;
use crate::app::{drawing_polish_qa::Ui, settings_page};
use iced::Size;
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

fn drawing_mode(app: &mut App, on: bool) {
    let _ = app.update(Message::Settings(settings_page::Action::DrawingFocus(on)));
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

#[test]
fn drawing_mode_keeps_specialist_commands_out_of_the_row() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tool = Tool::Select;
    let id = app.tab.doc.add_atom("C", Default::default());
    app.set_selection(vec![id]);
    // A new drawing starts in keyboard drawing, which hides its own command.
    let _ = app.update(Message::KeyboardDrawing(
        crate::app::keyboard_drawing::Action::Leave,
    ));
    let has = |app: &App| {
        app.context_commands()
            .iter()
            .any(|command| command.label == "Keyboard drawing")
    };
    assert!(has(&app));
    drawing_mode(&mut app, true);
    assert!(!has(&app));
    // F8 still starts it, and the row then offers its own commands.
    let _ = app.update(Message::KeyboardDrawing(
        crate::app::keyboard_drawing::Action::Toggle,
    ));
    assert!(app.keyboard_drawing_active());
    assert!(!app.context_commands().is_empty());
}

#[tokio::test]
async fn drawing_mode_shows_core_tools_and_the_tool_in_hand() {
    let size = Size::new(1280., 820.);
    let mut ui = Ui::with_backend(size, false, Some("tiny-skia")).await;
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.recovered.clear();
    let _ = app.update(Message::WindowSize(size));
    app.tool = Tool::Select;
    let full = palette(&mut ui, &app);
    drawing_mode(&mut app, true);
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
        assert!(full.iter().any(|(shown, _)| *shown == id), "{id}");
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

    // The tool in hand survives the change of mode in both directions.
    let _ = app.update(Message::Tool(Tool::Graphic(G::Table)));
    ui.activate(&mut app, "palette-all-tools");
    assert!(!app.drawing_focus());
    assert_eq!(app.tool, Tool::Graphic(G::Table));
    assert_eq!(palette(&mut ui, &app), full);
    drawing_mode(&mut app, true);
    assert_eq!(app.tool, Tool::Graphic(G::Table));
    assert_eq!(palette(&mut ui, &app).len(), core.len() + 1);
}

#[tokio::test]
async fn drawing_mode_keeps_tilt_for_a_drawing_with_a_model() {
    let size = Size::new(1280., 820.);
    let mut ui = Ui::with_backend(size, false, Some("tiny-skia")).await;
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.recovered.clear();
    let (doc, _, _) = crate::canvas::tilt::shown(reshiki::models3d::Display::Both);
    app.tab.doc = doc.clone();
    drawing_mode(&mut app, true);
    let shown = palette(&mut ui, &app);
    assert!(shown.iter().any(|(id, _)| id == "tool-Tilt"));
    assert!(!shown.iter().any(|(id, _)| id == "tool-MsScissors"));
    let _ = app.update(Message::Tool(Tool::MsScissors));
    let mut cutting = palette(&mut ui, &app);
    let scissors = cutting.iter().position(|(id, _)| id == "tool-MsScissors");
    cutting.remove(scissors.expect("the tool in hand is shown"));
    assert_eq!(cutting, shown, "MS Scissors moved the tools or the atoms");
    drawing_mode(&mut app, false);
    assert_eq!(app.tab.doc, doc);
    assert!(!app.tab.history.can_undo());
}
