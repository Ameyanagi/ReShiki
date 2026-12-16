use super::*;
use crate::app::inline_text;
use reshiki::document::Annotation;

fn selected_caption() -> App {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.doc = Document::default();
    app.tab.doc.annotations = vec![
        Annotation {
            background: None,
            angle: 0.,
            id: 1,
            position: Point::new(20., 30.),
            text: "First label".into(),
            format: TextFormat {
                width_pt: Some(120.),
                line_spacing: 1.0,
                ..Default::default()
            },
        },
        Annotation {
            background: None,
            angle: 0.,
            id: 2,
            position: Point::new(200., 30.),
            text: "Other label".into(),
            format: Default::default(),
        },
    ];
    app.tab.saved = app.tab.doc.clone();
    app.tab.selected = vec![1];
    app.sync_typography();
    app
}

fn begin_inline(app: &mut App) {
    let _ = app.update(Message::InlineText(inline_text::Action::Begin(
        Some(1),
        Point::default(),
    )));
    assert!(app.tab.inline_text.is_some());
}

fn assert_document_undo_redo(app: &mut App, before: &Document) {
    assert!(!app.error, "{}", app.status);
    let after = app.tab.doc.clone();
    assert_ne!(&after, before);
    let _ = app.update(Message::Undo);
    assert_eq!(&app.tab.doc, before, "one undo restores the paragraph edit");
    let _ = app.update(Message::Redo);
    assert_eq!(app.tab.doc, after);
    assert_eq!(app.tab.selected, [1]);
}

#[test]
fn selected_caption_spacing_and_width_are_separate_undoable_edits() {
    let mut app = selected_caption();
    let unselected = app.tab.doc.annotations[1].clone();
    let before = app.tab.doc.clone();
    let _ = app.update(Message::TextSpacing(1.5));
    assert_eq!(app.tab.doc.annotations[0].format.line_spacing, 1.5);
    assert_eq!(app.tab.doc.annotations[1], unselected);
    assert_document_undo_redo(&mut app, &before);

    let before = app.tab.doc.clone();
    let revision = app.tab.revision;
    let _ = app.update(Message::TextWidth(" 160 ".into()));
    assert_eq!(app.tab.doc, before, "typing updates only the width draft");
    assert_eq!(app.tab.revision, revision);
    let _ = app.update(Message::ApplyTextWidth);
    assert_eq!(app.tab.doc.annotations[0].format.width_pt, Some(160.));
    assert_eq!(app.tab.text_width_input, "160");
    assert_eq!(app.tab.doc.annotations[1], unselected);
    assert_eq!(app.tab.revision, revision + 1);
    assert_document_undo_redo(&mut app, &before);

    let before = app.tab.doc.clone();
    let _ = app.update(Message::TextWidth("  ".into()));
    let _ = app.update(Message::ApplyTextWidth);
    assert_eq!(app.tab.doc.annotations[0].format.width_pt, None);
    assert!(app.tab.text_width_input.is_empty());
    assert_eq!(app.tab.doc.annotations[1], unselected);
    assert_document_undo_redo(&mut app, &before);
}

#[test]
fn invalid_caption_width_keeps_the_draft_and_document_redo() {
    let mut app = selected_caption();
    let initial = app.tab.doc.clone();
    let _ = app.update(Message::TextSpacing(1.5));
    let _ = app.update(Message::TextWidth("180".into()));
    let _ = app.update(Message::ApplyTextWidth);
    let redo = app.tab.doc.clone();
    let _ = app.update(Message::Undo);
    let before = app.tab.doc.clone();
    let format = app.tab.caption_format.clone();
    let revision = app.tab.revision;
    for draft in ["NaN", "9.9", "2000.1", "160 pt"] {
        let _ = app.update(Message::TextWidth(draft.into()));
        let _ = app.update(Message::ApplyTextWidth);
        assert!(app.error);
        assert_eq!(
            app.status,
            "Text width must be 10–2000 pt, or blank for automatic width"
        );
        assert_eq!(app.tab.text_width_input, draft);
        assert_eq!(app.tab.doc, before);
        assert_eq!(app.tab.caption_format, format);
        assert_eq!(app.tab.revision, revision);
        assert!(app.tab.history.can_undo());
        assert!(app.tab.history.can_redo());
    }
    let _ = app.update(Message::Redo);
    assert_eq!(app.tab.doc, redo);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, initial);
}

#[test]
fn inline_paragraph_controls_keep_local_undo_until_one_document_commit() {
    let mut app = selected_caption();
    let before = app.tab.doc.clone();
    let revision = app.tab.revision;
    begin_inline(&mut app);
    let original = app.tab.caption_format.clone();
    let _ = app.update(Message::TextSpacing(1.5));
    let spaced = app.tab.caption_format.clone();
    let _ = app.update(Message::TextWidth("160".into()));
    let _ = app.update(Message::ApplyTextWidth);
    let wrapped = app.tab.caption_format.clone();
    assert_eq!(wrapped.line_spacing, 1.5);
    assert_eq!(wrapped.width_pt, Some(160.));
    assert_eq!(app.tab.doc, before);
    assert_eq!(app.tab.revision, revision);
    assert!(!app.tab.history.can_undo());

    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.caption_format, spaced);
    let _ = app.update(Message::TextWidth("NaN".into()));
    let _ = app.update(Message::ApplyTextWidth);
    assert!(app.error);
    assert_eq!(app.tab.text_width_input, "NaN");
    assert_eq!(app.tab.caption_format, spaced);
    assert_eq!(app.text_history_available(true), Some(true));
    let _ = app.update(Message::Redo);
    assert_eq!(app.tab.caption_format, wrapped);
    let _ = app.update(Message::Undo);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.caption_format, original);
    let _ = app.update(Message::Redo);
    let _ = app.update(Message::Redo);
    assert_eq!(app.tab.caption_format, wrapped);
    let _ = app.update(Message::TextWidth(" ".into()));
    let _ = app.update(Message::ApplyTextWidth);
    assert_eq!(app.tab.caption_format.width_pt, None);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.caption_format, wrapped);
    let _ = app.update(Message::Redo);
    assert_eq!(app.tab.caption_format.width_pt, None);
    assert_eq!(app.tab.doc, before);
    assert_eq!(app.tab.revision, revision);
    assert!(!app.tab.history.can_undo());

    let _ = app.update(Message::InlineText(inline_text::Action::Finish(true)));
    assert!(app.tab.inline_text.is_none());
    assert_eq!(app.tab.doc.annotations[0].format.line_spacing, 1.5);
    assert_eq!(app.tab.doc.annotations[0].format.width_pt, None);
    assert_eq!(app.tab.doc.annotations[1], before.annotations[1]);
    assert_eq!(app.tab.revision, revision + 1);
    assert_document_undo_redo(&mut app, &before);
    let _ = app.update(Message::Undo);
    assert!(
        !app.tab.history.can_undo(),
        "the session creates one document edit"
    );
}

#[test]
fn typed_yen_commands_replace_utf8_bytes_and_undo_restores_the_original_prefix() {
    use iced::widget::text_editor::{Action, Cursor, Edit, Position};
    for prefix in ["\\", "¥", "￥"] {
        let mut app = selected_caption();
        let original = "前文\n反応 AB";
        let caption = &mut app.tab.doc.annotations[0];
        caption.text = original.into();
        caption.format.apply(
            original,
            Some(original.len() - 1..original.len()),
            &StyleChange::Bold(true),
        );
        app.sync_typography();
        let before = app.tab.doc.clone();
        begin_inline(&mut app);
        app.tab.caption_editor.move_to(Cursor {
            position: Position {
                line: 1,
                column: "反応 A".len(),
            },
            selection: None,
        });
        let command = format!("{prefix}alpha");
        for key in command.chars() {
            let _ = app.update(Message::CaptionAction(Action::Edit(Edit::Insert(key))));
        }
        let expanded = "前文\n反応 AαB";
        assert_eq!(app.tab.caption, expanded, "{prefix}");
        assert_eq!(app.tab.caption_editor.cursor().position.line, 1);
        assert_eq!(
            app.tab.caption_editor.cursor().position.column,
            "反応 Aα".len()
        );
        assert!(app.tab.caption_format.at(expanded.len() - 1).bold);
        app.tab.caption_format.validate(&app.tab.caption).unwrap();
        let format = app.tab.caption_format.clone();
        assert_eq!(app.tab.doc, before, "The inline draft has not committed");
        assert!(!app.tab.history.can_undo());

        let _ = app.update(Message::Undo);
        assert_eq!(app.tab.caption, format!("前文\n反応 A{command}B"));
        app.tab.caption_format.validate(&app.tab.caption).unwrap();
        let _ = app.update(Message::Redo);
        assert_eq!(app.tab.caption, expanded);
        assert_eq!(app.tab.caption_format, format);
        let _ = app.update(Message::InlineText(inline_text::Action::Finish(true)));
        assert_eq!(app.tab.doc.annotations[0].text, expanded);
        assert_eq!(app.tab.doc.annotations[1], before.annotations[1]);
        assert_document_undo_redo(&mut app, &before);
    }
}

#[test]
fn typed_caption_currency_and_unknown_yen_commands_stay_literal() {
    use iced::widget::text_editor::{Action, Edit};
    let mut app = selected_caption();
    let before = app.tab.doc.clone();
    begin_inline(&mut app);
    let _ = app.update(Message::CaptionAction(Action::SelectAll));
    let text = "価格 ¥500 / ￥３００ / ¥unknown / ￥unknown / \\unknown";
    for key in text.chars() {
        let _ = app.update(Message::CaptionAction(Action::Edit(Edit::Insert(key))));
    }
    assert_eq!(app.tab.caption, text);
    assert_eq!(app.tab.doc, before);
    app.tab.caption_format.validate(&app.tab.caption).unwrap();
}

mod rendered {
    use super::*;
    use iced::advanced::{
        renderer::Headless,
        widget::{Operation, operation},
    };
    use iced::keyboard::{
        self, Key, Modifiers,
        key::{Code, Named, Physical},
    };
    use iced::{Event, Rectangle, Size, mouse};
    use iced_runtime::{UserInterface, user_interface::Cache};

    #[derive(Default)]
    struct Fields {
        spacing_label: Option<Rectangle>,
        width_label: Option<Rectangle>,
        width: Option<Rectangle>,
        has_width_units: bool,
        select_width: bool,
    }
    impl Fields {
        /// The wrap width input sits on the same row as its label; the
        /// background section's padding, line, stroke and fill inputs are on
        /// lower rows and must not be mistaken for it.
        fn shares_label_row(&self, bounds: Rectangle) -> bool {
            self.width_label.is_some_and(|label| {
                bounds.y < label.y + label.height && label.y < bounds.y + bounds.height
            })
        }
    }
    impl Operation for Fields {
        fn traverse(&mut self, children: &mut dyn FnMut(&mut dyn Operation)) {
            children(self);
        }
        fn text(&mut self, _: Option<&iced::widget::Id>, bounds: Rectangle, text: &str) {
            if text == "Line spacing" {
                self.spacing_label = Some(bounds);
            }
            if text == "Wrap width (pt)" {
                self.has_width_units = true;
                self.width_label = Some(bounds);
            }
        }
        fn text_input(
            &mut self,
            _: Option<&iced::widget::Id>,
            bounds: Rectangle,
            state: &mut dyn operation::TextInput,
        ) {
            if !self.shares_label_row(bounds) {
                return;
            }
            assert!(
                self.width.replace(bounds).is_none(),
                "the wrap width row has one input"
            );
            if self.select_width {
                state.select_all();
            }
        }
    }

    struct Ui {
        renderer: iced::Renderer,
        cache: Cache,
        size: Size,
    }
    impl Ui {
        async fn new() -> Self {
            Self {
                renderer: <iced::Renderer as Headless>::new(
                    iced::Font::with_name(reshiki::style::ui_font_family()),
                    iced::Pixels(16.),
                    None,
                )
                .await
                .expect("headless renderer"),
                cache: Cache::new(),
                size: Size::new(280., 440.),
            }
        }
        fn fields(&mut self, app: &App, select_width: bool) -> Fields {
            let mut ui = UserInterface::build(
                app.text_panel(),
                self.size,
                std::mem::take(&mut self.cache),
                &mut self.renderer,
            );
            let mut fields = Fields {
                select_width,
                ..Default::default()
            };
            ui.operate(&self.renderer, &mut fields);
            self.cache = ui.into_cache();
            fields
        }
        fn event(
            &mut self,
            app: &App,
            event: Event,
            cursor: mouse::Cursor,
        ) -> (iced::event::Status, Vec<Message>) {
            let mut ui = UserInterface::build(
                app.text_panel(),
                self.size,
                std::mem::take(&mut self.cache),
                &mut self.renderer,
            );
            let mut messages = Vec::new();
            let (_, statuses) = ui.update(
                &[event],
                cursor,
                &mut self.renderer,
                &mut iced::advanced::clipboard::Null,
                &mut messages,
            );
            self.cache = ui.into_cache();
            (statuses[0], messages)
        }
    }

    fn key(key: Key, code: Code, text: Option<&str>) -> Event {
        Event::Keyboard(keyboard::Event::KeyPressed {
            modified_key: key.clone(),
            key,
            physical_key: Physical::Code(code),
            location: keyboard::Location::Standard,
            modifiers: Modifiers::empty(),
            text: text.map(Into::into),
            repeat: false,
        })
    }

    #[tokio::test]
    #[ignore = "Opt-in headless caption inspector controls; requires a renderer"]
    async fn caption_controls_publish_spacing_width_and_enter_in_both_modes() {
        for inline in [false, true] {
            let mut app = selected_caption();
            if inline {
                begin_inline(&mut app);
            }
            let mut ui = Ui::new().await;
            let fields = ui.fields(&app, false);
            assert!(fields.has_width_units);
            let label = fields.spacing_label.expect("line spacing label");
            let cursor = mouse::Cursor::Available(iced::Point::new(
                label.x + label.width + 8.,
                label.center_y(),
            ));
            // Iced supports Command+wheel to select the next dropdown value.
            assert!(
                ui.event(
                    &app,
                    Event::Keyboard(keyboard::Event::ModifiersChanged(Modifiers::COMMAND)),
                    cursor
                )
                .1
                .is_empty()
            );
            let (status, mut messages) = ui.event(
                &app,
                Event::Mouse(mouse::Event::WheelScrolled {
                    delta: mouse::ScrollDelta::Lines { x: 0., y: -1. },
                }),
                cursor,
            );
            assert_eq!(status, iced::event::Status::Captured);
            assert_eq!(messages.len(), 1);
            assert!(
                matches!(messages[0], Message::TextSpacing(value) if value == 1.2),
                "the next spacing after the fixture's 1.0 is 1.2: {messages:?}"
            );
            let _ = app.update(messages.remove(0));
            assert!(
                ui.event(
                    &app,
                    Event::Keyboard(keyboard::Event::ModifiersChanged(Modifiers::empty())),
                    cursor
                )
                .1
                .is_empty()
            );

            let width = ui.fields(&app, false).width.expect("wrap width input");
            let (status, messages) = ui.event(
                &app,
                Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
                mouse::Cursor::Available(width.center()),
            );
            assert_eq!(status, iced::event::Status::Captured);
            assert!(messages.is_empty(), "clicking the input only focuses it");
            // Select after focusing: TextInput::focus moves its cursor to the end.
            ui.fields(&app, true);
            for (text, code) in [
                ("1", Code::Digit1),
                ("6", Code::Digit6),
                ("0", Code::Digit0),
            ] {
                let (status, mut messages) = ui.event(
                    &app,
                    key(Key::Character(text.into()), code, Some(text)),
                    mouse::Cursor::Unavailable,
                );
                assert_eq!(status, iced::event::Status::Captured);
                assert_eq!(messages.len(), 1);
                assert!(matches!(&messages[0], Message::TextWidth(_)));
                let _ = app.update(messages.remove(0));
            }
            assert_eq!(app.tab.text_width_input, "160");
            let (status, mut messages) = ui.event(
                &app,
                key(Key::Named(Named::Enter), Code::Enter, None),
                mouse::Cursor::Unavailable,
            );
            assert_eq!(status, iced::event::Status::Captured);
            assert_eq!(messages.len(), 1);
            assert!(matches!(messages[0], Message::ApplyTextWidth));
            let _ = app.update(messages.remove(0));
            assert_eq!(app.tab.caption_format.line_spacing, 1.2);
            assert_eq!(app.tab.caption_format.width_pt, Some(160.));
            if inline {
                assert_eq!(
                    app.tab.doc, app.tab.saved,
                    "controls retain the inline draft"
                );
                assert!(!app.tab.history.can_undo());
            } else {
                assert_eq!(app.tab.doc.annotations[0].format.line_spacing, 1.2);
                assert_eq!(app.tab.doc.annotations[0].format.width_pt, Some(160.));
                app.select_tool(Tool::Text);
                assert_eq!(app.tab.selected, [1]);
                let fields = ui.fields(&app, false);
                assert!(fields.spacing_label.is_some());
                assert!(
                    fields.width.is_some(),
                    "selected text retains its editing controls"
                );
                assert!(fields.has_width_units);
                app.set_selection(vec![]);
                let fields = ui.fields(&app, false);
                assert!(fields.spacing_label.is_none());
                assert!(
                    fields.width.is_none(),
                    "Text tool without a selected caption shows the placement panel"
                );
                assert!(!fields.has_width_units);
            }
        }
    }
}

#[test]
fn chemical_name_formatting_replaces_selected_annotation_spans_in_one_undo() {
    let mut app = selected_caption();
    app.tab.doc.annotations.push(Annotation {
        background: None,
        angle: 0.,
        id: 3,
        position: Point::default(),
        text: "Unselected".into(),
        format: Default::default(),
    });
    for label in app.tab.doc.annotations.iter_mut().take(2) {
        label.text = "N,N-diethyl-1H-indole".into();
        label.format.style.family = "Built-in test metrics".into();
        label.format.style.bold = true;
        label.format.style.size_pt = 14.;
        label.format.style.color = Paint::Custom([120, 40, 80]);
        label.format.style.formula = true;
        label.format.spans = vec![reshiki::typography::TextSpan {
            start: 0,
            end: label.text.len(),
            style: TextStyle {
                underline: true,
                ..Default::default()
            },
        }];
    }
    app.tab.selected = vec![1, 2];
    let before = app.tab.doc.clone();
    let _ = app.update(Message::FormatChemicalName);
    assert!(!app.error, "{}", app.status);
    for (label, original) in app
        .tab
        .doc
        .annotations
        .iter()
        .zip(&before.annotations)
        .take(2)
    {
        assert_eq!(label.text, "N,N-diethyl-1H-indole");
        assert_eq!(label.format.style, original.format.style);
        assert_eq!(label.format.width_pt, original.format.width_pt);
        assert_eq!(label.format.line_spacing, original.format.line_spacing);
        assert_eq!(
            label
                .format
                .spans
                .iter()
                .map(|span| &label.text[span.start..span.end])
                .collect::<Vec<_>>(),
            ["N", "N", "H"]
        );
        for span in &label.format.spans {
            assert!(span.style.italic && span.style.bold && !span.style.formula);
            assert_eq!(span.style.family, original.format.style.family);
            assert_eq!(span.style.color, original.format.style.color);
            assert_eq!(span.style.size_pt, 14.);
        }
    }
    assert_eq!(app.tab.doc.annotations[2], before.annotations[2]);
    let after = app.tab.doc.clone();
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
    assert!(!app.tab.history.can_undo());
    let _ = app.update(Message::Redo);
    assert_eq!(app.tab.doc, after);
}

#[test]
fn chemical_name_formatting_is_stable_when_applied_again_to_superscript_spans() {
    let mut app = selected_caption();
    app.tab.doc.annotations[0].text = "N1,N'-5lambda^6-3a^1-tricyclo[3.2.2.0^{1,5}]nonane".into();
    let before = app.tab.doc.clone();
    let _ = app.update(Message::FormatChemicalName);
    assert!(!app.error, "{}", app.status);
    let formatted = app.tab.doc.clone();
    assert_eq!(
        formatted.annotations[0].text,
        "N1,N′-5λ6-3a1-tricyclo[3.2.2.01,5]nonane"
    );
    assert_eq!(
        formatted.annotations[0]
            .format
            .spans
            .iter()
            .filter(|span| span.style.script == Script::Superscript)
            .map(|span| &formatted.annotations[0].text[span.start..span.end])
            .collect::<Vec<_>>(),
        ["1", "6", "1", "1,5"]
    );
    let _ = app.update(Message::FormatChemicalName);
    assert_eq!(app.tab.doc, formatted);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
    assert!(!app.tab.history.can_undo());
}

#[test]
fn chemical_name_formatting_refreshes_properties_draft_before_the_next_edit() {
    use iced::widget::text_editor::{Action, Edit, Motion};
    let mut app = selected_caption();
    app.tab.doc.annotations[0].text = "N,N'-diethylmethanamine".into();
    app.sync_typography();
    let _ = app.update(Message::FormatChemicalName);
    let formatted = app.tab.doc.annotations[0].clone();
    assert_eq!(app.tab.caption, formatted.text);
    assert_eq!(app.tab.caption_editor.text(), formatted.text);
    assert_eq!(app.tab.caption_format, formatted.format);
    app.caption_action(Action::Move(Motion::DocumentEnd));
    app.caption_action(Action::Edit(Edit::Insert('!')));
    assert_eq!(
        app.tab.doc.annotations[0].text,
        format!("{}!", formatted.text)
    );
    assert_eq!(
        app.tab.doc.annotations[0].format.spans,
        formatted.format.spans
    );
}
