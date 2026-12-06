//! The xTB results dock gives the keys back to the drawing when it folds away.
use super::*;

/// Send `event` through the real widgets and run what it asks for.
async fn dispatch(ui: &mut Ui, app: &mut App, event: Event, cursor: mouse::Cursor) {
    let (_, messages) = ui.event(app, event, cursor);
    for message in messages {
        let task = app.update(message);
        ui.run_task(app, task).await;
    }
}

/// Click Collapse on the bottom dock's header: the drawing has the keys
/// again, so a Space pressed next leaves the dock collapsed.
#[tokio::test]
#[ignore = "Opt-in renderer input check"]
async fn collapsing_the_results_dock_gives_the_keys_back_to_the_drawing() {
    let mut ui = Ui::new().await;
    let mut app = crate::app::xtb::vibrations::tests::opened();
    app.xtb.dock.inspector = false;
    app.tab.xtb.palette.collapsed = false;
    let at = ui.bounds(&app, "xtb-results-collapse").center();
    let cursor = mouse::Cursor::Available(at);
    for event in [
        mouse::Event::CursorMoved { position: at },
        mouse::Event::ButtonPressed(mouse::Button::Left),
        mouse::Event::ButtonReleased(mouse::Button::Left),
    ] {
        dispatch(&mut ui, &mut app, Event::Mouse(event), cursor).await;
    }
    assert!(app.tab.xtb.palette.collapsed, "the click collapses");
    assert!(ui.focused(&app).is_empty(), "{:?}", ui.focused(&app));
    let space = |pressed: bool| {
        let (key, modified_key, physical_key) = (
            Key::Named(Named::Space),
            Key::Named(Named::Space),
            Physical::Code(Code::Space),
        );
        Event::Keyboard(if pressed {
            keyboard::Event::KeyPressed {
                key,
                modified_key,
                physical_key,
                location: keyboard::Location::Standard,
                modifiers: Modifiers::empty(),
                text: Some(" ".into()),
                repeat: false,
            }
        } else {
            keyboard::Event::KeyReleased {
                key,
                modified_key,
                physical_key,
                location: keyboard::Location::Standard,
                modifiers: Modifiers::empty(),
            }
        })
    };
    for pressed in [true, false] {
        dispatch(&mut ui, &mut app, space(pressed), cursor).await;
    }
    assert!(app.tab.xtb.palette.collapsed, "Space leaves it collapsed");
}
