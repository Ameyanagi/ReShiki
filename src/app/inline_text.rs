//! In-place caption drafts. Applying is one document edit; Escape is nonmutating.
use super::{App, Message};
use crate::canvas::layered::canvas;
use iced::widget::{Space, column, container, mouse_area, opaque, row, stack, text, text_editor};
use iced::{Alignment, Border, Color, Element, Length, Task};
use reshiki::{
    document::{Annotation, Document, Point},
    typography::{Script, StyleChange, TextAlign, TextFormat, TextStyle},
};

/// Write new text into an annotation. Turned text grows about the centre it
/// turns about, and a compound number keeps its centre over the molecule it
/// numbers, so neither drifts sideways as the text length changes.
pub(super) fn set_label_text(
    label: &mut Annotation,
    text: String,
    format: TextFormat,
    stays_centred: bool,
) {
    let centre = label.centre();
    label.text = text;
    label.format = format;
    if label.angle != 0. || stays_centred {
        let (w, h) = label.size();
        label.position = centre.offset(-w / 2., -h / 2.);
    }
}

const PLACEHOLDER: &str = "Type a label…";

#[derive(Debug, Clone)]
pub enum Action {
    Begin(Option<u64>, Point),
    Finish(bool),
    Undo(bool),
    ReplaceText(String),
}
#[derive(Clone)]
struct Revision {
    text: String,
    format: TextFormat,
    auto_formula: bool,
}
pub struct State {
    pub(super) session: iced::widget::Id,
    original: Option<Annotation>,
    position: Point,
    epoch: u64,
    past: Vec<Revision>,
    future: Vec<Revision>,
    auto_formula: bool,
    /// What a new callout's text points at; its leader is added with the
    /// text, so one Undo removes both.
    pub(super) callout: Option<reshiki::leaders::Target>,
    /// The closed shape new text goes into, centred and wrapped inside it.
    shape: Option<u64>,
}
impl super::DocumentTab {
    /// A caption draft that differs from the text it started with.
    pub(super) fn inline_changed(&self) -> bool {
        self.inline_text
            .as_ref()
            .is_some_and(|s| match &s.original {
                Some(a) => a.text != self.caption || a.format != self.caption_format,
                None => !self.caption.trim().is_empty(),
            })
    }
}
impl App {
    pub(super) fn auto_format_caption(&mut self) {
        if self
            .tab
            .inline_text
            .as_ref()
            .is_some_and(|s| s.auto_formula)
        {
            let formula = reshiki::typography::is_formula(&self.tab.caption);
            self.tab.caption_format.style.formula = formula;
            for span in &mut self.tab.caption_format.spans {
                span.style.formula = formula;
            }
        }
    }
    pub(super) fn manual_caption_format(&mut self) {
        if let Some(state) = &mut self.tab.inline_text {
            state.auto_formula = false;
        }
    }
    pub(super) fn text_history_available(&self, redo: bool) -> Option<bool> {
        self.tab.inline_text.as_ref().map(|s| {
            if redo {
                !s.future.is_empty()
            } else {
                !s.past.is_empty()
            }
        })
    }
    pub(super) fn inline_label_id(&self) -> Option<u64> {
        self.tab
            .inline_text
            .as_ref()?
            .original
            .as_ref()
            .map(|a| a.id)
    }
    pub(super) fn inline_checkpoint(&mut self) {
        if let Some(state) = &mut self.tab.inline_text {
            state.past.push(Revision {
                text: self.tab.caption.clone(),
                format: self.tab.caption_format.clone(),
                auto_formula: state.auto_formula,
            });
            state.future.clear();
            if state.past.len() > 100 {
                state.past.remove(0);
            }
            self.tab.autosaved_revision = None;
            self.tab.autosave.edited_draft();
        }
    }
    pub(super) fn inline_candidate(&self) -> Result<Document, String> {
        self.inline_snapshot(true)
    }
    fn inline_snapshot(&self, validate: bool) -> Result<Document, String> {
        let Some(state) = &self.tab.inline_text else {
            return Ok(self.tab.doc.clone());
        };
        if state.epoch != self.tab.file_epoch {
            return Err("The drawing changed. Cancel this text draft before continuing.".into());
        }
        if let Some(original) = &state.original
            && self
                .tab
                .doc
                .annotations
                .iter()
                .find(|a| a.id == original.id)
                != Some(original)
        {
            return Err("This label changed elsewhere. Copy your draft or cancel before editing the updated label.".into());
        }
        self.tab.caption_format.validate(&self.tab.caption)?;
        let mut text = self.tab.caption.clone();
        let mut format = self.tab.caption_format.clone();
        reshiki::typography::normalize_subscript_digits(&mut text, &mut format);
        let mut doc = self.tab.doc.clone();
        match (&state.original, self.tab.caption.trim().is_empty()) {
            (Some(original), true) => doc.delete(&[original.id]),
            (Some(original), false) => {
                let stays_centred = doc
                    .compound_numbers
                    .iter()
                    .any(|n| n.annotation == original.id);
                if let Some(label) = doc.annotations.iter_mut().find(|a| a.id == original.id) {
                    set_label_text(label, text, format, stays_centred);
                }
            }
            (None, false) => {
                let id = doc.next_id();
                doc.annotations.push(Annotation {
                    background: None,
                    angle: 0.,
                    id,
                    position: state.position,
                    text,
                    format,
                });
                if let Some(target) = &state.callout {
                    reshiki::leaders::keep_on_page(&mut doc, id, target);
                    reshiki::graphics::table::inherit_attachment(
                        &self.tab.doc,
                        &mut doc,
                        &[id],
                        &target.ids(),
                    )?;
                    reshiki::leaders::attach(&mut doc, id, target.clone())?;
                }
                if let Some(shape) = doc.graphics.iter_mut().find(|g| Some(g.id) == state.shape) {
                    shape.text = Some(id);
                }
                if let Some(shape) = state.shape {
                    reshiki::graphics::table::inherit_attachment(
                        &self.tab.doc,
                        &mut doc,
                        &[id],
                        &[shape],
                    )?;
                }
            }
            (None, true) => {}
        }
        // Text in a shape is centred as it is drawn, also in a save made
        // mid-draft.
        reshiki::compound_numbers::pin_edits(&mut doc);
        reshiki::shape_text::reconcile_changes(&mut doc, &self.tab.doc);
        if validate {
            doc.validate()?;
        }
        Ok(doc)
    }
    pub(super) fn recovery_document(&self) -> Document {
        // Full validation runs on the recovery worker; building a caption draft
        // only needs its local format/identity checks on the event-loop thread.
        self.inline_snapshot(false)
            .unwrap_or_else(|_| self.tab.doc.clone())
    }
    pub(super) fn finish_inline(&mut self, apply: bool) -> bool {
        if self.tab.inline_text.is_none() {
            return true;
        }
        if apply {
            let document = match self.inline_candidate() {
                Ok(doc) => doc,
                Err(error) => {
                    self.error = true;
                    self.status = error;
                    return false;
                }
            };
            let id = self.tab.inline_text.as_ref().map(|s| {
                s.original
                    .as_ref()
                    .map(|a| a.id)
                    .unwrap_or_else(|| self.tab.doc.next_id())
            });
            let before = self.tab.doc.clone();
            self.tab.doc = document;
            self.tab.selected = id
                .into_iter()
                .filter(|id| self.tab.doc.annotations.iter().any(|a| a.id == *id))
                .collect();
            self.tab
                .key_object
                .refresh(&self.tab.doc, &self.tab.selected);
            self.tab.caption_target = self.tab.selected.first().copied();
            self.tab.inline_text = None;
            if self.tab.doc != before {
                self.changed(before);
            }
            if let Some(label) = self
                .tab
                .doc
                .annotations
                .iter()
                .find(|a| Some(a.id) == self.tab.caption_target)
            {
                let paper = self.guides.paper(iced::Rectangle::with_size(self.viewport));
                self.tab.camera.center = reveal_label(self.tab.camera, paper.size(), label);
            }
        } else {
            self.tab.inline_text = None;
            self.error = false;
            self.status = "Text edit canceled".into();
        }
        self.tab.autosaved_revision = None;
        self.tab.autosave.edited_draft();
        self.tool = crate::canvas::Tool::Select;
        self.tab
            .selected
            .retain(|id| self.tab.doc.all_ids().contains(id));
        let inspector = (self.inspector_open, self.inspector_tab);
        self.sync_typography();
        (self.inspector_open, self.inspector_tab) = inspector;
        true
    }
    /// Edit a caption, or the text a closed shape holds. A shape without text
    /// starts an empty centred line inside it; empty text adds nothing.
    pub(super) fn begin_text(&mut self, id: u64) -> Task<Message> {
        let shape = self
            .tab
            .doc
            .graphics
            .iter()
            .find(|g| g.id == id && reshiki::shape_text::supports(g))
            .cloned();
        let Some(shape) = shape else {
            return self.inline_action(Action::Begin(Some(id), Point::default()));
        };
        if shape.text.is_some() {
            return self.inline_action(Action::Begin(shape.text, Point::default()));
        }
        let task = self.inline_action(Action::Begin(None, Point::default()));
        if let Some(state) = self.tab.inline_text.as_mut() {
            self.tab.caption_format.alignment = TextAlign::Center;
            self.tab.caption_format.width_pt = Some(reshiki::shape_text::width_pt(&shape));
            state.position = reshiki::shape_text::start(&shape, &self.tab.caption_format);
            state.shape = Some(id);
        }
        task
    }
    pub(super) fn inline_action(&mut self, action: Action) -> Task<Message> {
        match action {
            Action::Begin(id, position) => {
                if !self.finish_inline(true) {
                    return Task::none();
                }
                if let Some(editor) = id.and_then(|id| self.compound_caption_editor(id)) {
                    return self.compound_labels_action(editor);
                }
                let original = id
                    .and_then(|id| self.tab.doc.annotations.iter().find(|a| a.id == id))
                    .cloned();
                if id.is_some() && original.is_none() {
                    return Task::none();
                }
                self.tab.caption = original
                    .as_ref()
                    .map(|a| a.text.clone())
                    .unwrap_or_default();
                self.tab.caption_format = original
                    .as_ref()
                    .map(|a| a.format.clone())
                    .unwrap_or_else(|| TextFormat {
                        style: self.tab.caption_format.style.clone(),
                        ..Default::default()
                    });
                self.tab.caption_target = id;
                self.tab.selected = id.into_iter().collect();
                self.tab
                    .key_object
                    .refresh(&self.tab.doc, &self.tab.selected);
                self.tab.caption_editor = text_editor::Content::with_text(&self.tab.caption);
                // A property caption's name line opens selected: typing renames
                // the molecule and keeps the caption linked.
                let name_line = id.is_some_and(|id| {
                    self.tab.doc.property_captions.iter().any(|link| {
                        link.annotation == Some(id)
                            && link.properties.first()
                                == Some(&reshiki::linked_properties::Property::Name)
                    })
                });
                let editor = &mut self.tab.caption_editor;
                if name_line {
                    editor.perform(text_editor::Action::Move(
                        text_editor::Motion::DocumentStart,
                    ));
                    editor.perform(text_editor::Action::Select(text_editor::Motion::End));
                } else {
                    editor.perform(text_editor::Action::Move(text_editor::Motion::DocumentEnd));
                }
                self.tab.inline_text = Some(State {
                    session: iced::widget::Id::unique(),
                    auto_formula: original.is_none()
                        && self.tab.caption_format.style.script
                            == reshiki::typography::Script::Normal,
                    position: original.as_ref().map(|a| a.position).unwrap_or(position),
                    original,
                    epoch: self.tab.file_epoch,
                    past: vec![],
                    future: vec![],
                    callout: None,
                    shape: None,
                });
                self.palette = None;
                self.tab.hover = None;
                self.tab.fit_to_view = false;
                self.error = false;
                self.status = format!(
                    "Editing text · {} applies · Esc cancels",
                    super::shortcuts::keys(iced::keyboard::Modifiers::COMMAND, "Enter")
                );
                self.sync_style_inputs();
                return iced::widget::operation::focus("inline-caption");
            }
            Action::ReplaceText(value) => {
                if self.tab.inline_text.is_some() {
                    self.caption_action(text_editor::Action::SelectAll);
                    self.caption_action(text_editor::Action::Edit(text_editor::Edit::Paste(
                        std::sync::Arc::new(value),
                    )));
                }
            }
            Action::Finish(apply) => {
                self.finish_inline(apply);
            }
            Action::Undo(redo) => {
                if let Some(state) = &mut self.tab.inline_text {
                    let current = Revision {
                        text: self.tab.caption.clone(),
                        format: self.tab.caption_format.clone(),
                        auto_formula: state.auto_formula,
                    };
                    let revision = if redo {
                        state.future.pop()
                    } else {
                        state.past.pop()
                    };
                    if let Some(revision) = revision {
                        if redo {
                            state.past.push(current);
                        } else {
                            state.future.push(current);
                        }
                        self.tab.caption = revision.text;
                        self.tab.caption_format = revision.format;
                        state.auto_formula = revision.auto_formula;
                        self.tab.caption_editor =
                            text_editor::Content::with_text(&self.tab.caption);
                        self.tab
                            .caption_editor
                            .perform(text_editor::Action::Move(text_editor::Motion::DocumentEnd));
                        self.tab.autosaved_revision = None;
                        self.tab.autosave.edited_draft();
                        self.sync_style_inputs();
                    }
                }
            }
        }
        Task::none()
    }
    pub(super) fn with_inline_text<'a>(
        &'a self,
        base: Element<'a, Message>,
    ) -> Element<'a, Message> {
        let Some(state) = &self.tab.inline_text else {
            return base;
        };
        let paper = self.guides.paper(iced::Rectangle::with_size(self.viewport));
        let position = self.tab.camera.screen(state.position, paper);
        let size = (self.tab.caption_format.style.size() * self.tab.camera.zoom).clamp(12., 56.);
        // Size an empty editor for its placeholder so the hint never wraps out of view.
        let natural = reshiki::typography::layout(
            if self.tab.caption.is_empty() {
                PLACEHOLDER
            } else {
                &self.tab.caption
            },
            &self.tab.caption_format,
        );
        let old = state
            .original
            .as_ref()
            .map(Annotation::size)
            .unwrap_or_default();
        let condition_arrow = state
            .original
            .as_ref()
            .and_then(|original| {
                let label = self
                    .tab
                    .doc
                    .arrow_labels
                    .iter()
                    .find(|label| label.annotation == original.id)?;
                self.tab
                    .doc
                    .arrows
                    .iter()
                    .find(|arrow| arrow.id == label.arrow)
            })
            .map(|arrow| {
                let mid = self
                    .tab
                    .camera
                    .screen(arrow.start.lerp(arrow.end, 0.5), paper);
                iced::Point::new(paper.x + mid.x, paper.y + mid.y)
            });
        let complex = complex_format(&self.tab.caption_format) && self.viewport.height >= 240.;
        let extra = match (complex, condition_arrow.is_some()) {
            (false, _) => 40.,
            (true, false) => 120.,
            // Include the preview, footer and outer padding in the fixed popup.
            (true, true) => 124.,
        };
        let bounds = editor_bounds(
            self.viewport,
            iced::Rectangle::new(
                iced::Point::new(paper.x + position.x, paper.y + position.y),
                iced::Size::new(old.0 * self.tab.camera.zoom, old.1 * self.tab.camera.zoom),
            ),
            natural.width.max(old.0) * self.tab.camera.zoom + 36.,
            (natural.height * self.tab.camera.zoom + 20.).max(size * 1.5 + 16.),
            extra,
            condition_arrow,
            // Centred text, and turned text, edit centred over it.
            self.tab.caption_format.alignment == TextAlign::Center
                || state.original.as_ref().is_some_and(|a| a.angle != 0.),
        );
        let x = bounds.x;
        let y = bounds.y;
        let width = bounds.width;
        let editor_height = (bounds.height - extra).max(24.);
        let editor = text_editor(&self.tab.caption_editor)
            .id("inline-caption")
            .font(iced::Font::with_name(reshiki::style::font_name(
                &self.tab.caption_format.style.family,
            )))
            .size(size)
            .line_height(self.tab.caption_format.line_spacing)
            .padding(7)
            .height(editor_height)
            .placeholder(PLACEHOLDER)
            .on_action(Message::CaptionAction)
            .highlight_with::<CaptionHighlighter>(
                {
                    // The editor draws display colors directly.
                    let palette = reshiki::palette::Palette::of(&self.tab.doc);
                    let mut format = self.tab.caption_format.clone();
                    format.style.color =
                        reshiki::palette::Color::Custom(palette.rgb(format.style.color));
                    for span in &mut format.spans {
                        span.style.color =
                            reshiki::palette::Color::Custom(palette.rgb(span.style.color));
                    }
                    (self.tab.caption.clone(), format)
                },
                |style, _| {
                    let [r, g, b] = style.color.rgb();
                    iced::advanced::text::highlighter::Format {
                        color: Some(Color::from_rgb8(r, g, b)),
                        font: Some(iced::Font {
                            family: iced::font::Family::Name(reshiki::style::font_name(
                                &style.family,
                            )),
                            weight: if style.bold {
                                iced::font::Weight::Bold
                            } else {
                                iced::font::Weight::Normal
                            },
                            style: if style.italic {
                                iced::font::Style::Italic
                            } else {
                                iced::font::Style::Normal
                            },
                            ..Default::default()
                        }),
                    }
                },
            )
            .key_binding(|key| self.inline_key_binding(key))
            .style(move |_, _| text_editor::Style {
                background: crate::appearance::color(
                    self.tab.doc.canvas_theme.is_dark(),
                    Color::WHITE,
                )
                .into(),
                border: Border::default(),
                placeholder: crate::appearance::color(
                    self.tab.doc.canvas_theme.is_dark(),
                    super::workspace::muted(),
                ),
                value: crate::appearance::color(self.tab.doc.canvas_theme.is_dark(), Color::BLACK),
                selection: crate::appearance::color(
                    self.tab.doc.canvas_theme.is_dark(),
                    Color::from_rgb8(193, 224, 216),
                ),
            });
        let editor = reshiki::accessibility::editor(
            "inline-caption",
            "Caption text",
            self.tab.caption.clone(),
            editor,
            |value| Message::InlineText(Action::ReplaceText(value)),
        );
        let mut body = column![editor].spacing(5);
        if complex {
            let preview = Document {
                canvas_theme: self.tab.doc.canvas_theme,
                color_theme: self.tab.doc.color_theme,
                annotations: vec![Annotation {
                    background: None,
                    angle: 0.,
                    id: 1,
                    position: Point::default(),
                    text: self.tab.caption.clone(),
                    format: self.tab.caption_format.clone(),
                }],
                ..Default::default()
            };
            body = body
                .push(
                    text("Appearance")
                        .size(10)
                        .style(super::workspace::muted_text),
                )
                .push(
                    canvas(crate::canvas::OwnedDrawingPreview(preview))
                        .width(Length::Fill)
                        .height(62),
                );
        }
        body = body.push(
            row![
                text("Esc to cancel")
                    .size(10)
                    .style(super::workspace::muted_text),
                Space::new().width(Length::Fill),
                iced::widget::tooltip(
                    reshiki::accessibility::button(
                        "inline-caption-done",
                        "Apply caption text",
                        text("Done ↵").size(11)
                    )
                    .on_press(Message::InlineText(Action::Finish(true)))
                    .style(super::workspace::control(true)),
                    super::workspace::keyed_text(
                        "Apply",
                        Some(super::shortcuts::keys(
                            iced::keyboard::Modifiers::COMMAND,
                            "Enter"
                        )),
                        ""
                    ),
                    iced::widget::tooltip::Position::Top,
                )
            ]
            .align_y(Alignment::Center)
            .padding([2, 7]),
        );
        let popup = container(body).width(width).padding(2).style(|theme| {
            crate::appearance::container(
                theme,
                container::Style {
                    background: Some(Color::WHITE.into()),
                    border: Border {
                        color: Color::from_rgb8(93, 158, 140),
                        width: 1.,
                        radius: 5.into(),
                    },
                    shadow: crate::appearance::surface_shadow(iced::Shadow {
                        color: Color::from_rgba8(20, 40, 35, 0.1),
                        offset: iced::Vector::new(0., 3.),
                        blur_radius: 12.,
                    }),
                    ..Default::default()
                },
            )
        });
        let popup = if condition_arrow.is_some() {
            // Placement uses the full surface, including the formatting preview.
            popup.height(bounds.height)
        } else {
            popup
        };
        stack![
            base,
            mouse_area(
                container(Space::new())
                    .width(Length::Fill)
                    .height(Length::Fill)
            )
            .on_press(Message::InlineText(Action::Finish(true))),
            container(opaque(popup)).padding(iced::Padding {
                left: x,
                top: y,
                right: 4.,
                bottom: 4.
            })
        ]
        .into()
    }

    pub(super) fn inline_key_binding(
        &self,
        key: text_editor::KeyPress,
    ) -> Option<text_editor::Binding<Message>> {
        if !matches!(key.status, text_editor::Status::Focused { .. }) {
            return text_editor::Binding::from_key_press(key);
        }
        use iced::keyboard::{Key, key::Named};
        let custom = if let Some(script) = script_key(&key) {
            Some(Message::TextStyle(StyleChange::Script(
                self.toggled_caption_script(script),
            )))
        } else {
            match &key.key {
                Key::Named(Named::Escape) => Some(Message::InlineText(Action::Finish(false))),
                Key::Named(Named::Enter) if key.modifiers.command() => {
                    Some(Message::InlineText(Action::Finish(true)))
                }
                Key::Character(c) if key.modifiers.command() && !key.modifiers.alt() => {
                    match c.to_ascii_lowercase().as_str() {
                        "l" if key.modifiers.shift() => {
                            Some(Message::TextAlign(reshiki::typography::TextAlign::Left))
                        }
                        "c" if key.modifiers.shift() => {
                            Some(Message::TextAlign(reshiki::typography::TextAlign::Center))
                        }
                        "r" if key.modifiers.shift() => {
                            Some(Message::TextAlign(reshiki::typography::TextAlign::Right))
                        }
                        "j" if key.modifiers.shift() => Some(Message::TextAlign(
                            reshiki::typography::TextAlign::Justified,
                        )),
                        "f" => Some(Message::TextStyle(StyleChange::Formula(
                            !self.current_text_style().formula,
                        ))),
                        "z" => Some(Message::InlineText(Action::Undo(key.modifiers.shift()))),
                        "b" => Some(Message::TextStyle(StyleChange::Bold(
                            !self.current_text_style().bold,
                        ))),
                        "i" => Some(Message::TextStyle(StyleChange::Italic(
                            !self.current_text_style().italic,
                        ))),
                        "u" => Some(Message::TextStyle(StyleChange::Underline(
                            !self.current_text_style().underline,
                        ))),
                        _ => None,
                    }
                }
                _ => None,
            }
        };
        custom
            .map(text_editor::Binding::Custom)
            .or_else(|| text_editor::Binding::from_key_press(key))
    }
}

pub(super) struct CaptionHighlighter {
    settings: (String, TextFormat),
    line: usize,
}

/// Script shortcuts shared by the caption and atom-label editors.
/// Checks the modifier-resolved key first so shifted layouts such as JIS
/// (`Shift+-` -> `=`, `Shift+;` -> `+`) and German (`Shift+0` -> `=`) resolve
/// to superscript rather than falling through or matching `-`.
pub(super) fn script_key(key: &text_editor::KeyPress) -> Option<Script> {
    if !key.modifiers.command() || key.modifiers.alt() {
        return None;
    }
    use iced::keyboard::{
        Key,
        key::{Code, Physical},
    };
    match key.modified_key.as_ref() {
        Key::Character("+" | "=") => return Some(Script::Superscript),
        Key::Character("-") => return Some(Script::Subscript),
        _ => {}
    }
    match key.physical_key {
        Physical::Code(Code::NumpadAdd) => return Some(Script::Superscript),
        Physical::Code(Code::NumpadSubtract) => return Some(Script::Subscript),
        _ => {}
    }
    if !key.modifiers.shift() {
        match key.key.as_ref() {
            Key::Character("+" | "=") => return Some(Script::Superscript),
            Key::Character("-") => return Some(Script::Subscript),
            _ => {}
        }
    }
    None
}

fn editor_offset(text: &str, position: text_editor::Position) -> usize {
    (text
        .split_inclusive('\n')
        .take(position.line)
        .map(str::len)
        .sum::<usize>()
        + position.column)
        .min(text.len())
}

/// Resolve source-byte ranges, including word/line selections whose cursor
/// reports an anchor rather than the normalized start of the selection.
pub(super) fn editor_range(
    editor: &text_editor::Content,
    text: &str,
) -> Option<std::ops::Range<usize>> {
    let cursor = editor.cursor();
    let a = editor_offset(text, cursor.position);
    let b = editor_offset(text, cursor.selection?);
    let selected = editor.selection()?;
    if selected.is_empty() {
        return None;
    }
    let start = a.min(b);
    if text.get(start..start + selected.len()) == Some(selected.as_str()) {
        return Some(start..start + selected.len());
    }
    text.match_indices(&selected)
        .min_by_key(|(index, _)| index.abs_diff(start))
        .map(|(index, selected)| index..index + selected.len())
}

/// Perform one editor action and retain the exact replaced range. This avoids
/// assigning the wrong style when an edit deletes one of several equal glyphs.
pub(super) fn perform_editor_action(
    editor: &mut text_editor::Content,
    text: &str,
    action: text_editor::Action,
) -> Option<(String, std::ops::Range<usize>)> {
    let changed = action.is_edit();
    let selection = editor_range(editor, text);
    let deletion = matches!(
        action,
        text_editor::Action::Edit(text_editor::Edit::Backspace | text_editor::Edit::Delete)
    );
    let hint = selection
        .as_ref()
        .map(|range| range.start)
        .unwrap_or_else(|| editor_offset(text, editor.cursor().position));
    editor.perform(action);
    if !changed {
        return None;
    }
    let updated = editor.text();
    let replaced = selection.unwrap_or_else(|| {
        if deletion && updated.len() < text.len() {
            let after = editor_offset(&updated, editor.cursor().position);
            let start = after.min(hint);
            start..start + text.len() - updated.len()
        } else {
            hint..hint
        }
    });
    Some((updated, replaced))
}
impl iced::advanced::text::Highlighter for CaptionHighlighter {
    type Settings = (String, TextFormat);
    type Highlight = TextStyle;
    type Iterator<'a> = std::vec::IntoIter<(std::ops::Range<usize>, TextStyle)>;
    fn new(settings: &Self::Settings) -> Self {
        Self {
            settings: settings.clone(),
            line: 0,
        }
    }
    fn update(&mut self, settings: &Self::Settings) {
        self.settings = settings.clone();
        self.line = 0;
    }
    fn change_line(&mut self, line: usize) {
        self.line = line;
    }
    fn current_line(&self) -> usize {
        self.line
    }
    fn highlight_line(&mut self, line: &str) -> Self::Iterator<'_> {
        let offset: usize = self
            .settings
            .0
            .split_inclusive('\n')
            .take(self.line)
            .map(str::len)
            .sum();
        self.line += 1;
        line.char_indices()
            .map(|(index, c)| {
                let mut style = self.settings.1.at(offset + index).clone();
                style.family = reshiki::style::glyph_metrics(c, &style).0.into();
                (index..index + c.len_utf8(), style)
            })
            .collect::<Vec<_>>()
            .into_iter()
    }
}

fn complex_format(format: &TextFormat) -> bool {
    format.width_pt.is_some()
        || format.alignment != TextAlign::Left
        || format.style.formula
        || format.style.underline
        || format.style.script != reshiki::typography::Script::Normal
        || format.spans.iter().any(|s| {
            s.style.size_pt != format.style.size_pt
                || s.style.underline
                || s.style.formula
                || s.style.script != reshiki::typography::Script::Normal
        })
}

fn reveal_label(camera: crate::canvas::Camera, viewport: iced::Size, label: &Annotation) -> Point {
    let (width, height) = label.size();
    let reveal = |center: f32, extent: f32, start: f32, size: f32| {
        let available = ((extent - 40.).max(20.) / camera.zoom).max(1.);
        let low = center - available / 2.;
        let high = center + available / 2.;
        if size > available || start < low {
            start + available / 2.
        } else if start + size > high {
            start + size - available / 2.
        } else {
            center
        }
    };
    Point::new(
        reveal(camera.center.x, viewport.width, label.position.x, width),
        reveal(camera.center.y, viewport.height, label.position.y, height),
    )
}
fn editor_bounds(
    viewport: iced::Size,
    label: iced::Rectangle,
    width: f32,
    height: f32,
    extra: f32,
    condition_arrow: Option<iced::Point>,
    centred: bool,
) -> iced::Rectangle {
    let width = width.max(240.).min((viewport.width - 16.).max(24.));
    let height = (height.max(60.) + extra).min((viewport.height - 16.).max(24.));
    let anchor = if let Some(arrow) = condition_arrow {
        let away = label.center() - arrow;
        let normal = away / away.x.hypot(away.y);
        // Separate the entire popup from the label along the arrow's normal.
        // This also puts vertical-arrow editors to the left or right.
        let clearance = ((label.width + width) * normal.x.abs()
            + (label.height + height) * normal.y.abs())
            / 2.
            + 8.;
        let center = label.center() + normal * clearance;
        iced::Point::new(center.x - width / 2., center.y - height / 2.)
    } else if centred {
        iced::Point::new(label.center_x() - width / 2., label.y - 8.)
    } else {
        iced::Point::new(label.x - 8., label.y - 8.)
    };
    iced::Rectangle::new(
        iced::Point::new(
            anchor.x.clamp(8., (viewport.width - width - 8.).max(8.)),
            anchor.y.clamp(8., (viewport.height - height - 8.).max(8.)),
        ),
        iced::Size::new(width, height),
    )
}

/// Finish the current label before commands that change its editing context.
/// Background results and view/typography controls keep the draft intact.
pub(super) fn commits_draft(message: &Message) -> bool {
    if matches!(
        message,
        Message::Labels(super::atom_labels::Action::LocantsFinished(..))
    ) || matches!(message, Message::Equipment(a) if a.completes())
    {
        return false;
    }
    matches!(
        message,
        Message::Pages(
            super::pages::Action::Show
                | super::pages::Action::Open
                | super::pages::Action::Apply
                | super::pages::Action::Remove
                | super::pages::Action::Center(_)
                | super::pages::Action::Export
        ) | Message::Printing(super::printing::Action::Start(_))
            | Message::Imports(
                super::import::Action::Files(_)
                    | super::import::Action::Read(..)
                    | super::import::Action::SvgRead(..)
            )
            | Message::Pictures(
                super::pictures::Action::Replace
                    | super::pictures::Action::Resize(_)
                    | super::pictures::Action::RestoreAspect
            )
            | Message::Tool(_)
            | Message::Palette(_)
            | Message::ContextKey(_)
            | Message::Commands(
                super::command_palette::Action::Run(_) | super::command_palette::Action::Submit
            )
            | Message::Help(super::help::Action::Run(_))
            | Message::Shortcut(
                super::shortcuts::Action::FixedLength
                    | super::shortcuts::Action::FixedAngles
                    | super::shortcuts::Action::Nudge(..)
                    | super::shortcuts::Action::DeleteKey
                    | super::shortcuts::Action::Join
                    | super::shortcuts::Action::MergeAtoms
                    | super::shortcuts::Action::CopyText(_)
            )
            | Message::New
            | Message::Open
            | Message::OpenShortcutExamples
            | Message::OpenScanExample(_)
            | Message::Tabs(
                super::tabs::Action::Select(_)
                    | super::tabs::Action::Cycle(_)
                    | super::tabs::Action::Number(_)
                    | super::tabs::Action::Close(_)
            )
            | Message::Save
            | Message::SaveAs
            | Message::SaveFormat(_)
            | Message::KeepFormat
            | Message::Close(_)
            | Message::Export(_)
            | Message::ExportAgain
            | Message::ExportFigure(..)
            | Message::ExportSelectionFigure(..)
            | Message::Copy(_)
            | Message::CopyImage
            | Message::CopyForOffice
            | Message::CopyImageOn(..)
            | Message::CopyAs(_)
            | Message::CopySmiles
            | Message::CopyAnalysis
            | Message::CopyChemicalText
            | Message::FormatChemicalName
            | Message::AddCallout
            | Message::ToggleProperty(..)
            | Message::ShowMasses(..)
            | Message::NumberCompound(..)
            | Message::CompoundLabels(..)
            | Message::RenumberCompounds
            | Message::PropertyPlaces(..)
            | Message::Paste
            | Message::PastePicture
            | Message::Duplicate
            | Message::Delete
            | Message::SelectAll
            | Message::InvertSelection
            | Message::Group
            | Message::Ungroup
            | Message::IntegralGroup(_)
            | Message::AddFrame(_)
            | Message::BracketIon
            | Message::DrawChargeSeparated(_)
            | Message::NormalizeDepiction
            | Message::ObjectToolbar(super::object_toolbar::Action::Layer(_))
            | Message::Transform(_)
            | Message::Arrange(_)
            | Message::Cleanup(
                super::cleanup::Action::Begin
                    | super::cleanup::Action::Scheme
                    | super::cleanup::Action::ToWedge
                    | super::cleanup::Action::ToFischer,
            )
            | Message::Analyze
            | Message::Stereo(
                super::stereo::Action::Select(_)
                    | super::stereo::Action::Results(_)
                    | super::stereo::Action::Reverse
                    | super::stereo::Action::Redraw
                    | super::stereo::Action::Invert
                    | super::stereo::Action::IupacStyleNotes(_),
            )
            | Message::Import
            | Message::InsertInput
            | Message::Example(_)
            | Message::Restore
            | Message::Element(_)
            | Message::ApplyElement
            | Message::InsertTemplate(_)
            | Message::Templates(_)
            | Message::Equipment(_)
            | Message::Icons(
                super::icon_browser::Action::Search(_)
                    | super::icon_browser::Action::Filter(_)
                    | super::icon_browser::Action::Pick(_)
                    | super::icon_browser::Action::Arm(_)
                    | super::icon_browser::Action::Close
            )
            | Message::AromaticDisplay
            | Message::MakeIonic
            | Message::CenterRingCharge
            | Message::ToggleAromaticRing
            | Message::RingSize(_)
            | Message::AromaticRing(_)
            | Message::ArrowStyle(_)
            | Message::Abbreviations(_)
            | Message::Generic(
                super::generic::Action::Expand
                    | super::generic::Action::ExpandComponent(_)
                    | super::generic::Action::DefineRepeat(_)
                    | super::generic::Action::ClearRepeat(_)
            )
            | Message::Labels(_)
            | Message::Charge(_)
            | Message::ApplyIsotope
            | Message::SetIsotope(_)
            | Message::AtomRadical(_)
            | Message::RemoveMark(..)
            | Message::RotateMark(..)
            | Message::ApplyBondPreset(_)
            | Message::SetBondDative(_)
            | Message::BondPosition(_)
            | Message::ReverseBonds
            | Message::Purpose(_)
            | Message::BondDepth(_)
            | Message::Figure(
                super::figure_panels::Action::Wrap
                    | super::figure_panels::Action::ApplyTitles
                    | super::figure_panels::Action::Place(_)
                    | super::figure_panels::Action::Rounded(_)
                    | super::figure_panels::Action::Border(_)
                    | super::figure_panels::Action::AddDivider(_)
                    | super::figure_panels::Action::ApplyDivider(_)
                    | super::figure_panels::Action::RemoveDivider(_)
                    | super::figure_panels::Action::Fit
                    | super::figure_panels::Action::Arrange(_)
                    | super::figure_panels::Action::ApplyColumns
                    | super::figure_panels::Action::ApplyGutter
                    | super::figure_panels::Action::Align(_)
            )
            | Message::Table(super::tables::Action::Edit(
                _,
                super::tables::CellAction::AddText
                    | super::tables::CellAction::ApplyWidth
                    | super::tables::CellAction::AssignSelection
                    | super::tables::CellAction::ReleaseSelection
                    | super::tables::CellAction::SelectTable
                    | super::tables::CellAction::SelectContents
                    | super::tables::CellAction::Done
            ))
            | Message::Tlc(
                super::tlc::Action::Apply(..)
                    | super::tlc::Action::Toggle(..)
                    | super::tlc::Action::Paint(..)
                    | super::tlc::Action::AddLane(..)
                    | super::tlc::Action::DeleteLane(..)
                    | super::tlc::Action::AddSpot(..)
                    | super::tlc::Action::DeleteSpot(..)
            )
            | Message::IrFigure(
                super::ir_figure::Action::Draft(..) | super::ir_figure::Action::Edit(..)
            )
            | Message::Graphics(
                super::graphics::Action::Style(_)
                    | super::graphics::Action::Superscript(_)
                    | super::graphics::Action::ApplySuperscript,
            )
            | Message::ArrowAction(_)
            | Message::ArrowLabelGap(
                super::arrow_labels::Action::Apply
                    | super::arrow_labels::Action::Auto
                    | super::arrow_labels::Action::Detach
            )
            | Message::Assistant(super::assistant::Action::Send | super::assistant::Action::Retry)
    ) || matches!(message, Message::Canvas(edit) if !edit.is_camera() && !edit.is_hover() && !matches!(edit, crate::canvas::Edit::BeginTransform(_)))
}

#[cfg(test)]
mod tests;
