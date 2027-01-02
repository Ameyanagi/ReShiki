use super::{
    App, Message,
    inline_text::{CaptionHighlighter, editor_range, perform_editor_action, script_key},
    workspace::{control, hover_keys, muted_text},
};
use crate::canvas::layered::canvas;
use iced::widget::{Space, column, container, opaque, row, scrollable, text, text_editor, tooltip};
use iced::{Element, Length, Task};
use reshiki::abbreviations::LabelAlignment;
use reshiki::atom_text::{self, Mode};
use reshiki::typography::{Script, ScriptRun, StyleChange, TextFormat, TextStyle};
mod presentation;
const DOUBLE_CLICK_INTERVAL: std::time::Duration = std::time::Duration::from_millis(450);

#[derive(Debug, Clone)]
pub enum Action {
    Begin(Option<u64>),
    /// Put the last committed label on the atom without opening the editor.
    Repeat(u64),
    Reveal(iced::time::Instant),
    Input(String),
    Suggest(String),
    Editor(text_editor::Action),
    Script(Script),
    Mode(Mode),
    Align(LabelAlignment),
    ContractSelection,
    ReverseInput(String),
    Apply,
    Cancel,
}

/// The label that was actually committed, including its chemical/text meaning.
/// Formatting and alignment belong to each target, rather than to this memory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RememberedLabel {
    pub(super) text: String,
    mode: Mode,
    reverse: Option<String>,
}

impl RememberedLabel {
    fn committed(doc: &reshiki::document::Document, id: u64) -> Option<Self> {
        if let Some(group) = doc.abbreviation(id) {
            return Some(Self {
                text: group.label.clone(),
                mode: Mode::Group,
                reverse: Some(group.reverse_label.clone()),
            });
        }
        let atom = doc.atom(id)?;
        if atom.smarts.is_some() {
            return None;
        }
        Some(Self {
            text: atom_text::entry(atom),
            mode: if atom.display.variable.is_some() && !doc.generic.owns_label(id) {
                Mode::Text
            } else {
                Mode::Auto
            },
            reverse: None,
        })
    }
}

pub struct State {
    session: iced::widget::Id,
    present_after: Option<iced::time::Instant>,
    id: u64,
    epoch: u64,
    input: String,
    pub(super) editor: text_editor::Content,
    format: TextFormat,
    mode: Mode,
    query: bool,
    label_edited: bool,
    scripts_edited: bool,
    manual_scripts: bool,
    alignment: LabelAlignment,
    aligned: bool,
    context: Option<(reshiki::document::Point, reshiki::document::Point)>,
    members: Option<Vec<u64>>,
    reverse: String,
    reverse_edited: bool,
    error: Option<String>,
}
impl State {
    /// Whether applying the draft would keep something the user changed.
    pub(super) fn edited(&self) -> bool {
        self.label_edited || self.scripts_edited || self.aligned || self.reverse_edited
    }

    fn scripts_enabled(&self) -> bool {
        !self.query && self.members.is_none() && self.mode != Mode::Group
    }

    fn scripts(&self) -> Vec<ScriptRun> {
        if !self.manual_scripts || !self.scripts_enabled() || self.input.is_empty() {
            return vec![];
        }
        let mut runs: Vec<ScriptRun> = vec![];
        for (start, character) in self.input.char_indices() {
            let script = self.format.at(start).script;
            let end = start + character.len_utf8();
            if let Some(last) = runs.last_mut()
                && last.end == start
                && last.script == script
            {
                last.end = end;
            } else {
                runs.push(ScriptRun { start, end, script });
            }
        }
        // The draft owns valid ranges; all-Normal coverage is the explicit
        // Plain marker, while gaps in other manual runs are Normal.
        reshiki::typography::normalize_label_scripts(&self.input, &runs).unwrap_or(runs)
    }

    fn selected_script(&self, script: Script) -> bool {
        if self.input.is_empty() {
            return self.manual_scripts && self.format.style.script == script;
        }
        let range = editor_range(&self.editor, &self.input).unwrap_or(0..self.input.len());
        !range.is_empty()
            && self
                .input
                .char_indices()
                .filter(|(offset, _)| range.contains(offset))
                .all(|(offset, _)| self.format.at(offset).script == script)
    }

    fn editor_action(&mut self, action: text_editor::Action) {
        let action = match action {
            text_editor::Action::Edit(text_editor::Edit::Paste(value)) => {
                text_editor::Action::Edit(text_editor::Edit::Paste(single_line(&value).into()))
            }
            // Return is a popup command, never a line break in the label.
            text_editor::Action::Edit(
                text_editor::Edit::Enter | text_editor::Edit::Insert('\r' | '\n'),
            ) => return,
            action => action,
        };
        if let Some((text, replaced)) = perform_editor_action(&mut self.editor, &self.input, action)
        {
            self.label_edited |= self.input != text;
            if self.manual_scripts {
                self.format.edited(&self.input, &text, replaced);
            } else {
                self.format = label_format(
                    &text,
                    self.format.style.clone(),
                    reshiki::typography::label_runs(&text),
                );
            }
            self.input = text;
            self.error = None;
        }
    }

    fn replace_input(&mut self, value: String) {
        let previous = self.input.clone();
        let previous_format = self.manual_scripts.then(|| self.format.clone());
        self.editor.perform(text_editor::Action::SelectAll);
        self.editor_action(text_editor::Action::Edit(text_editor::Edit::Paste(
            value.into(),
        )));
        if let Some(mut format) = previous_format {
            // Native accessibility supplies the complete updated value rather
            // than an editor selection. Preserve its unchanged text via the
            // format's diff fallback; an appended value inherits the last run.
            format.edited(&previous, &self.input, previous.len()..previous.len());
            self.format = format;
        }
    }

    fn apply_script(&mut self, script: Script) {
        if !self.scripts_enabled() {
            return;
        }
        // Like ChemDraw, the first ⌘−/⌘+ sets the script even where the
        // automatic look already shows it; only a manual script toggles off.
        let script =
            if script != Script::Normal && self.manual_scripts && self.selected_script(script) {
                Script::Normal
            } else {
                script
            };
        self.format.apply(
            &self.input,
            editor_range(&self.editor, &self.input),
            &StyleChange::Script(script),
        );
        self.manual_scripts = true;
        self.scripts_edited = true;
        self.error = None;
    }
}

/// Smallest text size in the Appearance preview of a formatted label.
const PREVIEW_SIZE_PT: f32 = 16.;

/// Context is an opening-time aid. Large drawings use the target-only fallback
/// without asking the scene to measure their complete molecular ink.
fn context_bounds(
    doc: &reshiki::document::Document,
    id: u64,
) -> Option<(reshiki::document::Point, reshiki::document::Point)> {
    if doc.atoms.len() > 64 {
        return None;
    }
    reshiki::scene::selection_bounds(doc, &reshiki::molecule_names::component(doc, id))
}

fn single_line(value: &str) -> String {
    value
        .chars()
        .filter(|c| !matches!(c, '\r' | '\n'))
        .collect()
}

fn label_format(
    text: &str,
    mut style: TextStyle,
    runs: Vec<(std::ops::Range<usize>, Script)>,
) -> TextFormat {
    style.script = Script::Normal;
    style.formula = false;
    let mut format = TextFormat {
        style,
        ..Default::default()
    };
    for (range, script) in runs {
        if script != Script::Normal {
            format.apply(text, Some(range), &StyleChange::Script(script));
        }
    }
    format
}

fn key_binding(key: text_editor::KeyPress) -> Option<text_editor::Binding<Message>> {
    if !matches!(key.status, text_editor::Status::Focused { .. }) {
        return text_editor::Binding::from_key_press(key);
    }
    use iced::keyboard::{Key, key::Named};
    let action = if let Some(script) = script_key(&key) {
        Some(Action::Script(script))
    } else {
        match &key.key {
            Key::Named(Named::Escape) => Some(Action::Cancel),
            Key::Named(Named::Enter) => Some(Action::Apply),
            Key::Character(c)
                if key.modifiers.command()
                    && !key.modifiers.alt()
                    && c.eq_ignore_ascii_case("t") =>
            {
                Some(Action::Script(Script::Normal))
            }
            _ => None,
        }
    };
    // Group drafts consume the shortcut too; apply_script leaves them intact.
    action
        .map(|action| text_editor::Binding::Custom(Message::AtomText(action)))
        .or_else(|| text_editor::Binding::from_key_press(key))
}
impl App {
    /// While the Text tool edits a label, the drawing stays clickable.
    pub(super) fn label_click_through(&self) -> bool {
        self.tab.atom_text.is_some() && self.tool == crate::canvas::Tool::Text
    }

    /// A Text-tool click on an atom opens its label editor, committing any
    /// open label first; a double-click or Option/Alt-click repeats the last.
    pub(super) fn text_tool_atom_click(
        &mut self,
        edit: &crate::canvas::Edit,
    ) -> Option<Task<Message>> {
        self.text_tool_atom_click_at(edit, iced::time::Instant::now())
    }

    fn text_tool_atom_click_at(
        &mut self,
        edit: &crate::canvas::Edit,
        now: iced::time::Instant,
    ) -> Option<Task<Message>> {
        use crate::canvas::Edit;
        let (Edit::Click(p) | Edit::RepeatLabel(p)) = edit else {
            return None;
        };
        let id = crate::canvas::hit_object(&self.tab.doc, *p, 8. / self.tab.camera.zoom)
            .filter(|id| self.tab.doc.atom(*id).is_some())?;
        // Counted here, not in the canvas, whose state the editor resets.
        let double = self.text_click.is_some_and(|(time, last)| {
            last == id && now.duration_since(time) < DOUBLE_CLICK_INTERVAL
        });
        self.text_click = (!double).then_some((now, id));
        if double || matches!(edit, Edit::RepeatLabel(_)) {
            return Some(self.atom_text_action(Action::Repeat(id)));
        }
        let task = self.atom_text_action(Action::Begin(Some(id)));
        if self.last_label.is_some()
            && let Some(state) = &mut self.tab.atom_text
            && state.id == id
            && state.members.is_none()
            && state.error.is_none()
            && !state.edited()
        {
            state.present_after = Some(now + DOUBLE_CLICK_INTERVAL);
        }
        Some(task)
    }

    pub(super) fn atom_text_target(&self) -> Option<u64> {
        if let [id] = self.tab.selected.as_slice()
            && self.tab.doc.atom(*id).is_some()
        {
            return Some(*id);
        }
        self.tab
            .doc
            .abbreviations
            .iter()
            .find(|g| {
                g.members.len() == self.tab.selected.len()
                    && g.members.iter().all(|id| self.tab.selected.contains(id))
            })
            .map(|g| g.anchor)
    }
    /// The alignment the label being typed will take.
    pub(super) fn atom_text_alignment(&self) -> Option<LabelAlignment> {
        self.tab.atom_text.as_ref().map(|state| state.alignment)
    }
    pub(super) fn atom_text_action(&mut self, action: Action) -> Task<Message> {
        match action {
            Action::Begin(id) => {
                if self.tab.busy || !self.finish_inline(true) {
                    return Task::none();
                }
                // Like ChemDraw, moving to another atom commits the open
                // label as Enter would. An empty or unchanged draft is just
                // closed; a failed one stays open with its error, not lost.
                if let Some(state) = &self.tab.atom_text {
                    if state.input.trim().is_empty()
                        || !state.label_edited && !state.scripts_edited && !state.aligned
                    {
                        self.tab.atom_text = None;
                    } else {
                        let _ = self.atom_text_action(Action::Apply);
                        if self.tab.atom_text.is_some() {
                            return Task::none();
                        }
                    }
                }
                let Some(id) = id.or_else(|| self.atom_text_target()) else {
                    self.status = "Select one atom, then press Enter to edit its label".into();
                    return Task::none();
                };
                let Some(atom) = self.tab.doc.atom(id) else {
                    return Task::none();
                };
                if !atom.centroid.is_empty() && self.tab.doc.abbreviation(id).is_none() {
                    self.status = "Attachment point · Edit the atom bonded to it instead".into();
                    return Task::none();
                }
                let group = self.tab.doc.abbreviation(id);
                let input = group
                    .map(|g| g.label.clone())
                    .unwrap_or_else(|| atom_text::entry(atom));
                let mut editor = text_editor::Content::with_text(&input);
                editor.perform(text_editor::Action::SelectAll);
                let runs = if group.is_none() && atom.display.variable.is_some() {
                    reshiki::typography::effective_label_runs(&atom.display)
                } else {
                    reshiki::typography::label_runs(&input)
                };
                let format = label_format(
                    &input,
                    atom.text_style
                        .clone()
                        .unwrap_or_else(|| self.tab.doc.drawing_style.text_style()),
                    runs,
                );
                self.tab.atom_text = Some(State {
                    session: iced::widget::Id::unique(),
                    present_after: None,
                    id,
                    epoch: self.tab.file_epoch,
                    input,
                    editor,
                    format,
                    mode: if group.is_some() {
                        Mode::Group
                    } else if atom.display.variable.is_some() {
                        Mode::Text
                    } else {
                        Mode::Auto
                    },
                    error: None,
                    query: atom.smarts.is_some(),
                    label_edited: false,
                    scripts_edited: false,
                    manual_scripts: group.is_none() && !atom.display.label_scripts.is_empty(),
                    alignment: reshiki::atom_labels::alignment(&self.tab.doc, id)
                        .unwrap_or_default(),
                    aligned: false,
                    context: context_bounds(&self.tab.doc, id),
                    members: None,
                    reverse: group.map(|g| g.reverse_label.clone()).unwrap_or_default(),
                    reverse_edited: false,
                });
                self.context_menu = None;
                return iced::widget::operation::focus("atom-text");
            }
            Action::Repeat(id) => {
                // Applied at once without asking; an atom that already shows
                // the label, or one it cannot go on, keeps the editor open.
                let task = self.atom_text_action(Action::Begin(Some(id)));
                if let Some(label) = self.last_label.clone()
                    && let Some(state) = &mut self.tab.atom_text
                    && !state.query
                    && state.id == id
                    && state.members.is_none()
                    && RememberedLabel::committed(&self.tab.doc, id).as_ref() != Some(&label)
                {
                    state.manual_scripts = false;
                    state.replace_input(label.text);
                    state.mode = label.mode;
                    // Identical characters can still have a different meaning,
                    // such as literal Ac, the acetyl group and actinium.
                    state.label_edited = true;
                    if let Some(reverse) = label.reverse {
                        state.reverse = reverse;
                        state.reverse_edited = true;
                    }
                    let _ = self.atom_text_action(Action::Apply);
                }
                if self.tab.atom_text.is_none() {
                    return Task::none();
                }
                return task;
            }
            Action::Input(input) => {
                self.text_click = None;
                if let Some(state) = &mut self.tab.atom_text {
                    state.present_after = None;
                    state.replace_input(input);
                }
            }
            Action::Suggest(label) => {
                if let Some(state) = &mut self.tab.atom_text
                    && state.members.is_none()
                    && atom_text::suggestions(&state.input, state.mode).contains(&label)
                {
                    state.manual_scripts = false;
                    state.scripts_edited = false;
                    state.replace_input(label);
                    state.label_edited = true;
                    state.mode = Mode::Group;
                }
                return iced::widget::operation::focus("atom-text");
            }
            Action::Editor(action) => {
                self.text_click = None;
                if let Some(state) = &mut self.tab.atom_text {
                    state.present_after = None;
                    state.editor_action(action);
                }
            }
            Action::Script(script) => {
                if let Some(state) = &mut self.tab.atom_text {
                    state.present_after = None;
                    state.apply_script(script);
                }
                return iced::widget::operation::focus("atom-text");
            }
            Action::ContractSelection => {
                if self.tab.busy || !self.finish_inline(true) {
                    return Task::none();
                }
                let mut candidate = self.tab.doc.clone();
                match candidate.contract(&self.tab.selected, "Group", "") {
                    Ok(()) => {
                        if let Some(group) = candidate.abbreviations.last() {
                            self.tab.atom_text = Some(State {
                                session: iced::widget::Id::unique(),
                                present_after: None,
                                id: group.anchor,
                                epoch: self.tab.file_epoch,
                                input: String::new(),
                                editor: text_editor::Content::new(),
                                format: TextFormat::default(),
                                mode: Mode::Group,
                                query: false,
                                label_edited: true,
                                scripts_edited: false,
                                manual_scripts: false,
                                alignment: LabelAlignment::Auto,
                                aligned: false,
                                context: context_bounds(&self.tab.doc, group.anchor),
                                members: Some(group.members.clone()),
                                reverse: String::new(),
                                reverse_edited: false,
                                error: None,
                            });
                            self.context_menu = None;
                            return iced::widget::operation::focus("atom-text");
                        }
                    }
                    Err(error) => {
                        self.status = error;
                        self.error = true;
                    }
                }
            }
            Action::ReverseInput(value) => {
                if let Some(state) = &mut self.tab.atom_text {
                    state.present_after = None;
                    state.reverse = value;
                    state.reverse_edited = true;
                    state.error = None;
                }
            }
            Action::Mode(mode) => {
                if let Some(state) = &mut self.tab.atom_text {
                    state.present_after = None;
                    state.label_edited |= state.mode != mode;
                    state.mode = mode;
                    state.error = None;
                }
            }
            Action::Align(alignment) => {
                if let Some(state) = &mut self.tab.atom_text {
                    state.present_after = None;
                    state.aligned |= state.alignment != alignment;
                    state.alignment = alignment;
                }
            }
            Action::Cancel => {
                self.tab.atom_text = None;
                self.last_label = None;
            }
            Action::Reveal(until) => {
                if let Some(state) = &mut self.tab.atom_text
                    && state.present_after == Some(until)
                {
                    state.present_after = None;
                    self.text_click = None;
                }
            }
            Action::Apply => {
                let Some(state) = &self.tab.atom_text else {
                    return Task::none();
                };
                let result = if state.epoch != self.tab.file_epoch {
                    Err("The drawing changed. Cancel and select the atom again.".into())
                } else if !state.label_edited && !state.scripts_edited {
                    Ok(self.tab.doc.clone())
                } else if let Some(members) = &state.members {
                    let mut doc = self.tab.doc.clone();
                    doc.contract(members, &state.input, &state.reverse)
                        .map(|()| doc)
                } else {
                    atom_text::apply_with_scripts(
                        &self.tab.doc,
                        state.id,
                        &state.input,
                        &state.scripts(),
                        state.mode,
                    )
                };
                match result {
                    Ok(mut doc) => {
                        if let Some(group) =
                            doc.abbreviations.iter_mut().find(|g| g.anchor == state.id)
                        {
                            let old = self.tab.doc.abbreviation(state.id);
                            if state.members.is_some()
                                || state.reverse_edited
                                || old.is_some_and(|g| g.label == group.label)
                            {
                                group.reverse_label = state.reverse.trim().into();
                            }
                            // The model preserves explicit placement and may
                            // choose a clearer side for Automatic. Only an
                            // actual alignment edit or contraction overrides it.
                            if state.members.is_some() || state.aligned {
                                group.alignment = state.alignment;
                            }
                        } else if state.aligned {
                            reshiki::atom_labels::set_alignment(
                                &mut doc,
                                state.id,
                                state.alignment,
                            );
                        }
                        if let Err(error) = doc.validate() {
                            if let Some(state) = &mut self.tab.atom_text {
                                state.present_after = None;
                                state.error = Some(error);
                            }
                            return Task::none();
                        }
                        if state.members.is_none() && (state.label_edited || state.reverse_edited) {
                            self.last_label = RememberedLabel::committed(&doc, state.id);
                        }
                        let before = std::mem::replace(&mut self.tab.doc, doc);
                        self.tab.atom_text = None;
                        self.changed(before);
                    }
                    Err(error) => {
                        if let Some(state) = &mut self.tab.atom_text {
                            state.present_after = None;
                            state.error = Some(error);
                        }
                    }
                }
            }
        }
        Task::none()
    }
    pub(super) fn with_atom_text<'a>(&'a self, base: Element<'a, Message>) -> Element<'a, Message> {
        let Some(state) = &self.tab.atom_text else {
            return base;
        };
        // The Text tool keeps the canvas clickable; Select remains modal.
        let click_through = self.label_click_through();
        let editor = text_editor(&state.editor)
            .id("atom-text")
            .font(iced::Font::with_name(reshiki::style::font_name(
                &state.format.style.family,
            )))
            .size(18)
            .padding(10)
            .wrapping(iced::widget::text::Wrapping::None)
            .placeholder(if state.query {
                "[#6;R]"
            } else {
                "N, NH3, C2H5, Boc, Cp*, M…"
            })
            .on_action(|action| Message::AtomText(Action::Editor(action)))
            .key_binding(key_binding)
            // The label's fonts, in the field's own text color for both themes.
            .highlight_with::<CaptionHighlighter>(
                (state.input.clone(), state.format.clone()),
                |style, _| iced::advanced::text::highlighter::Format {
                    color: None,
                    font: Some(iced::Font {
                        family: iced::font::Family::Name(reshiki::style::font_name(&style.family)),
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
                },
            )
            .style(crate::appearance::editor_style);
        let editor = reshiki::accessibility::editor(
            "atom-text",
            if state.query {
                "SMARTS atom predicate"
            } else {
                "Atom or group label"
            },
            state.input.clone(),
            editor,
            |value| Message::AtomText(Action::Input(value)),
        );
        let script_control = |id: &'static str,
                              name: &'static str,
                              label: &'static str,
                              key: &'static str,
                              script| {
            hover_keys(
                reshiki::accessibility::button(id, name, text(label).size(13))
                    .on_press_maybe(
                        state
                            .scripts_enabled()
                            .then_some(Message::AtomText(Action::Script(script))),
                    )
                    .checked(state.scripts_enabled() && state.selected_script(script))
                    .style(control(
                        state.scripts_enabled() && state.selected_script(script),
                    ))
                    .padding([5, 9]),
                name,
                Some(super::shortcuts::keys(
                    iced::keyboard::Modifiers::COMMAND,
                    key,
                )),
                tooltip::Position::Top,
            )
        };
        let mut content = column![
            text(if state.query {
                "Edit SMARTS atom"
            } else if state.members.is_some() {
                "Abbreviate selection"
            } else {
                "Edit atom label"
            })
            .size(20),
            column![
                text(if state.mode == Mode::Group {
                    "Label (facing right)"
                } else {
                    "Label"
                })
                .size(10)
                .style(muted_text),
                editor,
            ]
            .spacing(3),
        ]
        .spacing(12);
        if state.query {
            content = content.push(text("Enter one SMARTS atom. For example, [#6;R] matches a ring carbon and [#6;!R] a non-ring carbon.").size(12).style(muted_text));
        } else {
            content = content.push(
                row![
                    script_control(
                        "atom-text-subscript",
                        "Subscript",
                        "X₂",
                        "-",
                        Script::Subscript
                    ),
                    script_control(
                        "atom-text-superscript",
                        "Superscript",
                        "X²",
                        "+",
                        Script::Superscript
                    ),
                    script_control(
                        "atom-text-plain",
                        "Plain text",
                        "Plain",
                        "T",
                        Script::Normal
                    ),
                ]
                .spacing(6),
            );
            if state.manual_scripts && state.scripts_enabled() {
                let mut preview = reshiki::document::Document {
                    drawing_style: self.tab.doc.drawing_style.clone(),
                    canvas_theme: self.tab.doc.canvas_theme,
                    color_theme: self.tab.doc.color_theme,
                    ..Default::default()
                };
                let id = preview.add_atom("*", reshiki::document::Point::default());
                if let Some(atom) = preview.atom_mut(id) {
                    atom.display.variable = Some(state.input.clone());
                    atom.display.label_scripts = state.scripts();
                    // Enlarged so small raised and lowered characters stay legible.
                    let mut style = state.format.style.clone();
                    style.size_pt = style.size_pt.max(PREVIEW_SIZE_PT);
                    atom.text_style = Some(style);
                }
                content = content.push(
                    column![
                        text("Appearance").size(10).style(muted_text),
                        canvas(crate::canvas::OwnedDrawingPreview(preview))
                            .width(Length::Fill)
                            .height(52),
                    ]
                    .spacing(3),
                );
            }
            let choice = |name, id, list: Element<'a, Message>| {
                container(column![text(name).size(10).style(muted_text), list].spacing(3))
                    .id(id)
                    .width(Length::Fill)
                    .into()
            };
            let mut choices: Vec<Element<'a, Message>> = vec![];
            if state.members.is_none() {
                choices.push(choice(
                    "Label type",
                    "atom-text-mode",
                    crate::appearance::pick_list(
                        [Mode::Auto, Mode::Text, Mode::Group],
                        Some(state.mode),
                        |mode| Message::AtomText(Action::Mode(mode)),
                    )
                    .width(Length::Fill)
                    .into(),
                ));
            }
            choices.push(choice(
                "Alignment",
                "atom-text-alignment",
                crate::appearance::pick_list(LabelAlignment::ALL, Some(state.alignment), |value| {
                    Message::AtomText(Action::Align(value))
                })
                .width(Length::Fill)
                .into(),
            ));
            content = content.push(iced::widget::Column::with_children(choices).spacing(10));
            content = content.push(text(if state.members.is_some() {
                "The selected atoms define this group. Its formula and bonds are retained; expand it to edit the structure."
            } else if state.mode != Mode::Text
                && atom_text::wrong_side(&self.tab.doc, state.id, &state.input)
            {
                atom_text::WRONG_SIDE
            } else { atom_text::description(&state.input, &state.scripts(), state.mode) })
                .size(12)
                .style(muted_text));
            if state.members.is_none() {
                let suggestions = atom_text::suggestions(&state.input, state.mode);
                if !suggestions.is_empty() {
                    let buttons = suggestions.into_iter().map(|label| {
                        reshiki::accessibility::button(
                            format!("atom-text-suggest-{label}"),
                            format!("Use {label} as a chemical abbreviation"),
                            text(format!("Use {label}")).size(12),
                        )
                        .on_press(Message::AtomText(Action::Suggest(label)))
                        .style(control(false))
                        .padding([5, 9])
                        .into()
                    });
                    content = content.push(
                        column![
                            text("Did you mean…").size(12),
                            iced::widget::Column::with_children(buttons).spacing(4)
                        ]
                        .spacing(4),
                    );
                }
            }
        }
        if state.mode != Mode::Text
            && (state.members.is_some() || self.tab.doc.abbreviation(state.id).is_some())
        {
            content = content.push(
                column![
                    text("Label when facing left (optional)")
                        .size(10)
                        .style(muted_text),
                    reshiki::accessibility::text_input(
                        "atom-text-reverse",
                        "Label when facing left (optional)",
                        "Label when facing left (optional)",
                        &state.reverse,
                    )
                    .style(crate::appearance::input_style)
                    .on_input(|s| Message::AtomText(Action::ReverseInput(s)))
                    .on_submit(Message::AtomText(Action::Apply))
                    .padding(8),
                    text("The drawing uses the spelling that suits the bond’s side.")
                        .size(12)
                        .style(muted_text),
                ]
                .spacing(3),
            );
        }
        if let Some(error) = &state.error {
            content = content.push(text(error).size(12).style(crate::appearance::text_color(
                iced::Color::from_rgb8(175, 54, 54),
            )));
        }
        let popup = container(scrollable(
            content.push(
                row![
                    Space::new().width(Length::Fill),
                    reshiki::accessibility::button(
                        "atom-text-cancel",
                        "Cancel atom label edit",
                        "Cancel · Esc"
                    )
                    .on_press(Message::AtomText(Action::Cancel))
                    .style(control(false)),
                    reshiki::accessibility::button(
                        "atom-text-apply",
                        "Apply atom label",
                        "Apply · Enter"
                    )
                    .on_press(Message::AtomText(Action::Apply))
                    .style(crate::appearance::primary),
                ]
                .spacing(8),
            ),
        ))
        .id("atom-text-dialog")
        .padding(22)
        .width(430)
        .style(|theme| {
            crate::appearance::container(
                theme,
                container::Style {
                    background: Some(iced::Color::WHITE.into()),
                    border: iced::Border {
                        radius: 12.into(),
                        width: 1.,
                        color: iced::Color::from_rgb8(213, 224, 220),
                    },
                    ..Default::default()
                },
            )
        });
        let popup = presentation::wrap(opaque(popup), state.present_after);
        let target = self.tab.doc.atom(state.id).map(|atom| atom.position);
        let away = target
            .map(|target| {
                let group = self.tab.doc.abbreviation(state.id);
                self.tab
                    .doc
                    .bonds
                    .iter()
                    .filter_map(|bond| {
                        let other = if bond.a == state.id {
                            bond.b
                        } else if bond.b == state.id {
                            bond.a
                        } else {
                            return None;
                        };
                        if group.is_some_and(|group| group.members.contains(&other)) {
                            return None;
                        }
                        self.tab.doc.atom(other).map(|atom| {
                            iced::Vector::new(
                                target.x - atom.position.x,
                                target.y - atom.position.y,
                            )
                        })
                    })
                    .fold(iced::Vector::ZERO, |sum, direction| sum + direction)
            })
            .unwrap_or(iced::Vector::ZERO);
        Element::new(placement::Anchored::new(
            base,
            popup,
            state.session.clone(),
            target,
            away,
            self.tab.camera,
            self.guides,
            state.context,
            click_through,
        ))
    }
}

// A modal draft must not let unhandled keyboard shortcuts edit the canvas or
// replace the document. Background work and close/save completion still run.
pub(super) fn background(message: &Message) -> bool {
    matches!(
        message,
        Message::Tick
            | Message::Viewport(_)
            | Message::Assistant(_)
            | Message::Updates(_)
            | Message::Close(_)
            | Message::Cancel
            | Message::Discard
            | Message::InspectorAction(super::inspector::Action::RefreshPropertiesFor(_))
    ) || super::results::admitted(super::results::Modal::AtomText, message)
}

mod placement;

/// Marks the actual drawing bounds for the label popup’s layout pass.
pub(super) fn canvas_anchor(base: Element<'_, Message>) -> Element<'_, Message> {
    container(base)
        .id("atom-text-canvas")
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

#[cfg(test)]
mod presentation_tests;
#[cfg(test)]
mod qa_ui;
#[cfg(test)]
mod qa_visuals;
#[cfg(test)]
mod tests;

#[cfg(test)]
mod visual_tests;
