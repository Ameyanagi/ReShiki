//! Focus rings on both columns of the tool palette must fit its scroll viewport.
use super::*;
use iced::advanced::widget::{Id, operation};

#[tokio::test]
#[ignore = "Opt-in renderer focus-ring check"]
async fn first_palette_row_keeps_its_focus_ring_when_selection_changes() {
    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .unwrap();
    for size in [Size::new(1280., 820.), crate::MIN_DESKTOP_SIZE] {
        for mode in [
            crate::appearance::Mode::Light,
            crate::appearance::Mode::Dark,
        ] {
            for tool in [Tool::Select, Tool::Lasso] {
                let (mut app, _) = App::new();
                app.appearance.mode = mode;
                open(&mut app, benzene());
                app.tool = tool;
                let id = format!("tool-{tool:?}");
                let mut tree = Tree::empty();
                for (index, selected) in [false, true, false].into_iter().enumerate() {
                    app.tab.selected = if selected {
                        app.tab.doc.all_ids()
                    } else {
                        vec![]
                    };
                    pass(&app, &mut renderer, &mut tree, size, None);
                    let viewport = Rectangle::with_size(size);
                    let theme = app.theme();
                    let mut view = app.view();
                    tree.diff(view.as_widget());
                    let node = view.as_widget_mut().layout(
                        &mut tree,
                        &renderer,
                        &layout::Limits::new(size, size),
                    );
                    if index == 0 {
                        view.as_widget_mut().operate(
                            &mut tree,
                            Layout::new(&node),
                            &renderer,
                            &mut operation::focusable::focus::<()>(Id::from(id.clone())),
                        );
                    }
                    let mut collect = reshiki::accessibility::Collect::new(viewport);
                    view.as_widget_mut().operate(
                        &mut tree,
                        Layout::new(&node),
                        &renderer,
                        &mut operation::black_box(&mut collect),
                    );
                    let button = collect
                        .snapshot()
                        .nodes
                        .iter()
                        .find(|n| n.id == id)
                        .unwrap();
                    assert!(button.focused, "{id} keeps focus through selection changes");
                    renderer.reset(viewport);
                    view.as_widget().draw(
                        &tree,
                        &mut renderer,
                        &theme,
                        &renderer::Style {
                            text_color: theme.palette().text,
                        },
                        Layout::new(&node),
                        mouse::Cursor::Unavailable,
                        &viewport,
                    );
                    for scale in [1., 2.] {
                        let pixels = Headless::screenshot(
                            &mut renderer,
                            Size::new((size.width * scale) as u32, (size.height * scale) as u32),
                            scale,
                            theme.palette().background,
                        );
                        let pixel = |x: f32, y: f32| {
                            let index = ((y * scale) as usize * (size.width * scale) as usize
                                + (x * scale) as usize)
                                * 4;
                            &pixels[index..index + 4]
                        };
                        let bounds = button.bounds;
                        let side = pixel(bounds.x - 2., bounds.center_y());
                        let accent = theme.extended_palette().primary.strong.color.into_rgba8();
                        assert!(
                            side.iter().zip(accent).all(|(a, b)| a.abs_diff(b) <= 1),
                            "{id}: side pixel {side:?} must be the focus accent {accent:?}",
                        );
                        assert_eq!(
                            pixel(bounds.center_x(), bounds.y - 2.),
                            side,
                            "{tool:?}, {mode:?}, {size:?}, selected {selected}, scale {scale}: top of focus ring must match its side",
                        );
                    }
                }
            }
        }
    }
}
