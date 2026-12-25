use super::*;
use iced::advanced::{
    Layout, layout,
    renderer::Headless,
    widget::{Id, Operation, Tree, operation},
};
use iced::{Rectangle, Size};
use reshiki::document::Document;

#[test]
fn keyboard_drawing_context_hides_the_unpointed_initial_target() {
    use reshiki::document::Point;
    use reshiki::keyboard_drawing::Target;
    let (mut app, _) = App::new();
    app.tab.doc = Document::default();
    let point = Point::new(0., 0.);
    let id = app.tab.doc.add_atom("C", point);
    app.tab.selected.clear();
    app.tab.file_epoch += 1;
    app.sync_keyboard_drawing();
    assert_eq!(app.keyboard_context_summary(), None);
    app.tab
        .keyboard_drawing
        .pointer_target(point, Target::Atom(id), &app.tab.doc, false);
    assert_eq!(app.keyboard_context_summary(), Some(format!("C #{id}")));
}

#[derive(Default)]
struct StatusBounds {
    message: Option<Rectangle>,
    details: Option<Rectangle>,
}
impl Operation for StatusBounds {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
        operate(self);
    }
    fn container(&mut self, id: Option<&Id>, bounds: Rectangle) {
        if id == Some(&Id::from("status-message")) {
            self.message = Some(bounds);
        } else if id == Some(&Id::from("status-details")) {
            self.details = Some(bounds);
        }
    }
}

#[tokio::test]
#[ignore = "Opt-in native application renderer for measured status-bar layout"]
async fn long_status_keeps_its_full_message_cue_outside_the_clipped_text() {
    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .unwrap();
    let (mut app, _) = App::new();
    app.recovered.clear();
    let shortcut = super::super::shortcuts::keys(Modifiers::COMMAND, "C");
    let refusal = format!(
        "Could not copy CDXML: CDXML/CDX cannot keep text label “MeO” yet · Try {shortcut} for an editable copy · Save as .rsk keeps everything · Clipboard unchanged"
    );
    for width in [crate::MIN_DESKTOP_SIZE.width, 1279., 1280., 1600.] {
        let mut footer_height = None;
        let mut fit_bounds = None;
        for recovery in [false, true] {
            app.recovered = if recovery {
                vec![
                    super::super::recovery_manager::test_draft(reshiki::recovery::Snapshot {
                        document: Document::default(),
                        source: Some("A long recovered document name.rsk".into()),
                        saved_at: 1792845600,
                        studio3d_json: None,
                    })
                    .1,
                ]
            } else {
                vec![]
            };
            for update in [false, true] {
                // Use a fresh update state for each case without executing a request.
                app.updates = super::super::updates::State::new();
                if update {
                    let _ = app.update_action(super::super::updates::Action::Check(true));
                    let _ = app.update_action(super::super::updates::Action::Checked(
                        1,
                        Ok(reshiki::updates::Release {
                            version: "99.0.0".into(),
                        }),
                    ));
                    assert_eq!(app.updates.available(), !crate::branding::LITE);
                }
                for status in [
                    "Ready",
                    refusal.as_str(),
                    "Copied · Review details\nFull notice",
                ] {
                    app.status = status.into();
                    let mut view = app.status_bar();
                    let mut tree = Tree::new(view.as_widget());
                    let node = view.as_widget_mut().layout(
                        &mut tree,
                        &renderer,
                        &layout::Limits::new(Size::ZERO, Size::new(width, 100.)),
                    );
                    let mut bounds = StatusBounds::default();
                    view.as_widget_mut().operate(
                        &mut tree,
                        Layout::new(&node),
                        &renderer,
                        &mut bounds,
                    );
                    let message = bounds.message.unwrap();
                    // One row at every width: the cue appears exactly when the
                    // message does not fit beside the controls.
                    let fits = !status.contains('\n')
                        && super::text_width(status, 11.) <= message.width + 0.5;
                    assert_eq!(
                        bounds.details.is_none(),
                        fits,
                        "{width} {recovery} {update} {status}: {message:?}"
                    );
                    if let Some(details) = bounds.details {
                        assert!(details.x >= message.x + message.width);
                        assert!(details.width > 0. && details.x + details.width <= width);
                        assert!(
                            details.y >= 0. && details.y + details.height <= node.size().height
                        );
                    }
                    assert_eq!(node.size().height, 44., "One footer row at {width}");
                    assert_eq!(
                        *footer_height.get_or_insert(node.size().height),
                        node.size().height,
                        "Notifications changed footer height at {width}"
                    );
                    let size = Size::new(width, 100.);
                    let mut ui = iced_runtime::UserInterface::build(
                        app.status_bar(),
                        size,
                        iced_runtime::user_interface::Cache::new(),
                        &mut renderer,
                    );
                    let mut collect =
                        reshiki::accessibility::Collect::new(Rectangle::with_size(size));
                    ui.operate(&renderer, &mut operation::black_box(&mut collect));
                    let nodes = &collect.snapshot().nodes;
                    let mut ids = vec![
                        "status-view",
                        "status-zoom-out",
                        "status-zoom-in",
                        "status-fit",
                    ];
                    if app.updates.available() {
                        ids.push("status-update");
                    }
                    for id in ids {
                        let control = nodes.iter().find(|node| node.id == id).unwrap();
                        let visible = control.visible_bounds.expect("visible footer control");
                        assert!(
                            (visible.width - control.bounds.width).abs() < 0.1
                                && (visible.height - control.bounds.height).abs() < 0.1,
                            "Clipped {id} at {width}: {visible:?} vs {:?}",
                            control.bounds
                        );
                        assert!(visible.x >= 0. && visible.x + visible.width <= width);
                    }
                    let fit = nodes.iter().find(|node| node.id == "status-fit").unwrap();
                    assert_eq!(
                        *fit_bounds.get_or_insert(fit.bounds),
                        fit.bounds,
                        "Notifications moved Fit at {width}"
                    );
                }
            }
        }
    }
}

#[test]
fn feedback_invalid_element_preserves_the_status_and_accepts_a_correction() {
    let (mut app, _) = App::new();
    app.status = "Ready to draw".into();
    let _ = app.update(Message::Tool(Tool::Atom));
    let _ = app.update(Message::CustomElement("?".into()));
    let _ = app.update(Message::ApplyElement);
    assert_eq!(app.status, "Ready to draw");
    assert!(!app.error);
    assert!(app.custom_element_invalid);
    let _ = app.update(Message::Tool(Tool::Select));
    let _ = app.update(Message::Tool(Tool::Atom));
    assert!(!app.custom_element_invalid);
    let _ = app.update(Message::CustomElement("Si".into()));
    assert!(!app.custom_element_invalid);
    let _ = app.update(Message::ApplyElement);
    assert_eq!(app.element, "Si");
}

#[tokio::test]
async fn atom_tool_feedback_does_not_resize_the_drawing() {
    let mut renderer =
        <iced::Renderer as Headless>::new(iced::Font::default(), iced::Pixels(16.), None)
            .await
            .unwrap();
    let (mut app, _) = App::new();
    app.tab.fit_to_view = false;
    app.inspector_open = false;
    app.recovered.clear();
    let size = Size::new(1024., 700.);
    let _ = app.update(Message::WindowSize(size));
    let directory = tempfile::tempdir().unwrap();
    let image = directory.path().join("atom-tool.png");
    let settle = |app: &mut App, renderer: &mut _| {
        super::layout_snapshots::snapshot(app, renderer, size, &image);
        app.viewport
    };
    let _ = app.update(Message::Tool(Tool::Select));
    let original = settle(&mut app, &mut renderer);
    let _ = app.update(Message::Tool(Tool::Atom));
    assert_eq!(settle(&mut app, &mut renderer), original);
    let _ = app.update(Message::CustomElement("?".into()));
    let _ = app.update(Message::ApplyElement);
    assert!(app.custom_element_invalid);
    assert_eq!(settle(&mut app, &mut renderer), original);
}

#[tokio::test]
#[ignore = "Opt-in native renderer for file feedback inside the drawing"]
async fn feedback_export_reveals_the_written_file() {
    let (mut app, _) = App::new();
    app.recovered.clear();
    let _ = app.update(Message::Exported(Ok(Some(
        crate::app::figure_export::Saved {
            path: "Esterification.svg".into(),
            details: vec![],
            recent: None,
        },
    ))));
    let mut ui = crate::app::drawing_polish_qa::Ui::new(Size::new(1024., 700.), false).await;
    let nodes = ui.semantics(&app).nodes;
    assert!(nodes.iter().any(|node| node.id == "file-feedback-action"));
    assert!(nodes.iter().any(|node| node.id == "file-feedback-dismiss"));
    ui.activate(&mut app, "file-feedback-dismiss");
    assert!(
        !ui.semantics(&app)
            .nodes
            .iter()
            .any(|node| node.id == "file-feedback-action")
    );
}

#[tokio::test]
async fn file_result_stays_inside_the_drawing_workspace() {
    use crate::app::drawing_polish_qa::Ui;
    use crate::appearance::Mode;
    use reshiki::canvas_theme::CanvasTheme;

    #[derive(Default)]
    struct FeedbackBounds {
        toast: Option<Rectangle>,
        status_bar: Option<Rectangle>,
    }
    impl Operation for FeedbackBounds {
        fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
            operate(self);
        }
        fn container(&mut self, id: Option<&Id>, bounds: Rectangle) {
            if id == Some(&Id::new("file-feedback-toast")) {
                self.toast = Some(bounds);
            } else if id == Some(&Id::new("status-bar")) {
                self.status_bar = Some(bounds);
            }
        }
    }

    let mut renderer =
        <iced::Renderer as Headless>::new(iced::Font::default(), iced::Pixels(16.), None)
            .await
            .unwrap();
    let (mut app, _) = App::new();
    app.tab.doc = Document::from_native_file(include_bytes!(
        "../../../tests/fixtures/esterification-scheme.rsk"
    ))
    .unwrap();
    reshiki::atom_labels::refresh::refresh_hydrogens(&Document::default(), &mut app.tab.doc);
    app.recovered.clear();
    app.inspector_open = true;
    app.xtb.dock.inspector = false;
    app.file_open_failed("Esterification.rsk is unreadable");
    for size in [Size::new(1280., 820.), Size::new(1024., 700.)] {
        let _ = app.update(Message::WindowSize(size));
        let mut ui =
            iced_runtime::UserInterface::build(app.view(), size, Default::default(), &mut renderer);
        let mut bounds = FeedbackBounds::default();
        ui.operate(&renderer, &mut bounds);
        let toast = bounds.toast.unwrap();
        assert!(toast.x >= PALETTE_WIDTH);
        assert!(toast.x + toast.width <= size.width - app.inspector_width());
        assert!(toast.y + toast.height <= bounds.status_bar.unwrap().y);
        drop(ui);

        if let Some(dir) = std::env::var_os("RESHIKI_FILE_FEEDBACK_REVIEW_QA") {
            let dir = std::path::PathBuf::from(dir);
            std::fs::create_dir_all(&dir).unwrap();
            app.set_viewport(Size::new(
                size.width - PALETTE_WIDTH - app.inspector_width(),
                size.height - 180.,
            ));
            let _ = app.update(Message::Fit);
            for (theme, mode, canvas) in [
                ("light", Mode::Light, CanvasTheme::Light),
                ("dark", Mode::Dark, CanvasTheme::Dark),
            ] {
                app.appearance.mode = mode;
                app.tab.doc.canvas_theme = canvas;
                let mut ui = Ui::new(size, false).await;
                ui.capture(
                    &app,
                    Some(&dir.join(format!("file-toast-{theme}-{}.png", size.width))),
                );
            }
        }
    }
}
