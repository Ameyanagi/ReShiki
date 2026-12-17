//! A drawing owns the captions. Only an explicit choice reuses another
//! drawing's assignments, and applying a series never edits the source.
use crate::app::{
    App, Message,
    document_tab::TabId,
    help::{Placement, modal, no_modal},
    widgets::{dialog_actions, padded_scrollable, standard_modal_key},
    workspace::{accessible_checkbox, accessible_command, control, error_text, muted_text},
};
use iced::{
    Alignment, Element, Length, Task,
    keyboard::{Key, Modifiers},
    widget::{
        Space, column, operation, row, text,
        text_input::{Cursor, Value, cursor},
    },
};
use reshiki::{
    accessibility::text_input,
    compound_numbers::{self, CompoundReference, CompoundSeries, SeriesChanges, SeriesScope},
    molecule_names::components,
};
use std::{collections::HashMap, fmt};

const LABEL: &str = "compound-label-text";
const CAPTION: &str = "compound-label-caption";
const NUMBER: &str = "{number}";
const START: &str = "compound-label-start";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    New,
    Drawing(TabId, u64, String),
    Last(usize),
}

impl fmt::Display for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::New => f.write_str("New series"),
            Self::Drawing(_, _, name) => f.write_str(name),
            Self::Last(1) => f.write_str("Last series · 1 compound"),
            Self::Last(n) => write!(f, "Last series · {n} compounds"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Selection,
    All,
    Existing,
}

#[derive(Debug, Clone)]
pub enum Action {
    Open(Vec<u64>),
    #[cfg(not(target_arch = "wasm32"))]
    Files,
    Close,
    Source(Source),
    Scope(Scope),
    Start(String),
    Label(String),
    Caption(String),
    Cursor(Cursor),
    InsertNumber,
    Preset(&'static str),
    Local(bool),
    Apply,
}

#[derive(Default)]
pub(in crate::app) struct State {
    dialog: Option<Dialog>,
    pub(super) last: Option<CompoundSeries>,
}

impl State {
    pub(in crate::app) fn close(&mut self) {
        self.dialog = None;
    }

    pub(in crate::app) fn open(&self) -> bool {
        self.dialog.is_some()
    }
}

struct Dialog {
    tab: TabId,
    epoch: u64,
    revision: u64,
    source: Source,
    targets: Vec<Vec<u64>>,
    scope: Scope,
    start: String,
    label: String,
    // A parent may have assigned “3a” to an automatic occurrence. Keep it
    // when editing just the punctuation or yield, even after reopening.
    current_auto: Option<String>,
    caption: String,
    cursor: Option<Cursor>,
    local: bool,
    error: String,
}

impl Dialog {
    fn single(&self) -> Option<&[u64]> {
        match self.targets.as_slice() {
            [atoms] if self.scope == Scope::Selection => Some(atoms),
            _ => None,
        }
    }

    fn parts(&self) -> Result<(&str, &str), &'static str> {
        let (before, after) = self
            .caption
            .split_once(NUMBER)
            .ok_or("Place the cursor in the caption and choose Insert number.")?;
        if after.contains(NUMBER) {
            return Err("Keep one {number} in the caption.");
        }
        Ok((before, after))
    }

    fn reference(&self) -> Result<CompoundReference, String> {
        let (before, after) = self.parts()?;
        Ok(CompoundReference {
            label: self.label.trim().to_owned(),
            automatic: self.label.trim().is_empty(),
            local: self.local,
            before: before.to_owned(),
            after: after.to_owned(),
        })
    }
}

impl Source {
    // Files can reuse the active drawing. Editing that drawing in place
    // must leave its existing assignments available for the user to rename.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn current_drawing(app: &App) -> Option<Self> {
        let tab = &app.tab;
        (!tab.doc.compound_numbers.is_empty())
            .then(|| Self::Drawing(tab.id, tab.file_epoch, "This drawing".into()))
    }

    pub(super) fn series(&self, app: &App, start: &str) -> Result<CompoundSeries, String> {
        if let Source::Last(_) = *self {
            return app
                .compound_labels
                .last
                .clone()
                .ok_or_else(|| "Choose a series.".to_owned());
        }
        let start = start
            .trim()
            .parse::<u64>()
            .map_err(|_| "Enter a positive whole number.")?;
        match *self {
            Source::Drawing(id, epoch, _) => {
                let source = app
                    .strip()
                    .find(|t| t.id == id && t.file_epoch == epoch && !t.busy)
                    .ok_or("Reopen the source drawing or choose another series.")?;
                CompoundSeries::from_source(&source.doc, start)
            }
            _ => CompoundSeries::new(start),
        }
    }
}

pub(in crate::app) fn modal_key(key: &Key, modifiers: Modifiers) -> Option<Message> {
    standard_modal_key(
        key,
        modifiers,
        Message::CompoundLabels(Action::Close),
        Some(Message::CompoundLabels(Action::Apply)),
    )
}

impl App {
    // Carry the first keystroke in Properties into a draft. Only Apply may
    // change the drawing. Use the stored range even when the note contains
    // another copy of the number.
    pub(in crate::app) fn edit_compound_caption(
        &mut self,
        open: Action,
        action: iced::widget::text_editor::Action,
    ) -> Task<Message> {
        let focus = self.compound_labels_action(open);
        let Some(dialog) = self.compound_labels.dialog.as_mut() else {
            return focus;
        };
        let Ok((before, after)) = dialog.parts() else {
            return focus;
        };
        let text = &self.tab.caption;
        let Some(number) = text
            .strip_prefix(before)
            .and_then(|s| s.strip_suffix(after))
        else {
            return focus;
        };
        let (start, end, tail) = (before.len(), before.len() + number.len(), after.len());
        let mut draft = iced::widget::text_editor::Content::with_text(text);
        draft.move_to(self.tab.caption_editor.cursor());
        let Some((mut value, replaced)) =
            crate::app::inline_text::perform_editor_action(&mut draft, text, action)
        else {
            return focus;
        };
        if value == *text || value.chars().any(char::is_control) {
            return focus;
        }
        let mut caret = draft.cursor().position.column;
        let field = if replaced.start >= start
            && replaced.end <= end
            && replaced.end > start
            && replaced.start < end
        {
            // Editing the number itself is a proposed change to the series.
            dialog.label = value[start..value.len() - tail].to_owned();
            dialog.current_auto = None;
            caret -= start;
            LABEL
        } else {
            if replaced.end <= start {
                let offset = value.len() - tail - number.len();
                value.replace_range(offset..value.len() - tail, NUMBER);
            } else if replaced.start >= end {
                value.replace_range(start..end, NUMBER);
                caret = caret - end + start + NUMBER.len();
            }
            // A selection spanning both number and note can replace the whole
            // template. Apply still requires one live number.
            dialog.caption = value;
            CAPTION
        };
        let content = if field == LABEL {
            &dialog.label
        } else {
            &dialog.caption
        };
        let offset = Value::new(&content[..caret]).len();
        operation::focus(field).chain(operation::move_cursor_to(field, offset))
    }

    pub(in crate::app) fn compound_labels_action(&mut self, action: Action) -> Task<Message> {
        if let Action::Open(mut seeds) = action {
            let tab = &self.tab;
            if tab.busy || tab.studio3d.is_some() || tab.doc.atoms.is_empty() {
                self.status = "Open a drawing with molecules to label.".into();
                return Task::none();
            }
            if seeds.is_empty() {
                seeds.clone_from(&tab.selected);
            }
            let mut caption_hit = false;
            // Selecting a caption should open its own reference rather than
            // starting a new series for the entire drawing.
            if !seeds.is_empty() && !tab.doc.compound_numbers.is_empty() {
                let links: HashMap<_, _> = tab
                    .doc
                    .compound_numbers
                    .iter()
                    .filter_map(|n| Some((n.annotation, *n.atoms.first()?)))
                    .collect();
                for id in &mut seeds {
                    if let Some(&atom) = links.get(id) {
                        caption_hit = true;
                        *id = atom;
                    }
                }
            }
            let targets = components(&tab.doc, seeds);
            let old = match targets.as_slice() {
                [atoms] => compound_numbers::label(&tab.doc, atoms),
                _ => None,
            };
            let reference = old.and_then(|link| link.reference.as_ref());
            let scope = if targets.is_empty() {
                Scope::All
            } else {
                Scope::Selection
            };
            let single = targets.len() == 1;
            self.compound_labels.dialog = Some(Dialog {
                tab: tab.id,
                epoch: tab.file_epoch,
                revision: tab.revision,
                source: Source::New,
                scope,
                targets,
                start: old
                    .filter(|link| link.is_automatic())
                    .and_then(|link| link.label_text().parse::<u64>().ok())
                    .unwrap_or(1)
                    .to_string(),
                current_auto: reference.filter(|r| r.automatic).map(|r| r.label.clone()),
                label: old
                    .filter(|link| !link.is_automatic())
                    .map_or_else(String::new, |link| link.label_text().to_owned()),
                caption: reference.map_or_else(
                    || NUMBER.into(),
                    |r| format!("{}{NUMBER}{}", r.before, r.after),
                ),
                cursor: None,
                error: String::new(),
                local: reference.is_some_and(|r| r.local),
            });
            return operation::focus(if !single {
                START
            } else if caption_hit && reference.is_some() {
                CAPTION
            } else {
                LABEL
            });
        }
        #[cfg(not(target_arch = "wasm32"))]
        if matches!(action, Action::Files) {
            let (source, start) = match self.compound_labels.dialog.take() {
                Some(d) => (d.source, d.start),
                None => (
                    Source::current_drawing(self).unwrap_or(Source::New),
                    "1".into(),
                ),
            };
            return self.compound_batch_action(super::batch::Action::Open(source, start));
        }
        let Some(mut dialog) = self.compound_labels.dialog.take() else {
            return Task::none();
        };
        let mut task = Task::none();
        dialog.error.clear();
        if matches!(
            action,
            Action::Source(_) | Action::Scope(_) | Action::Start(_) | Action::Label(_)
        ) {
            dialog.current_auto = None;
        }
        match action {
            Action::Open(_) | Action::Close => return Task::none(),
            #[cfg(not(target_arch = "wasm32"))]
            Action::Files => return Task::none(),
            Action::Source(source) => dialog.source = source,
            Action::Scope(scope) => dialog.scope = scope,
            Action::Start(start) => dialog.start = start,
            Action::Label(label) => dialog.label = label,
            Action::Caption(value) => dialog.caption = value,
            Action::Cursor(cursor) => dialog.cursor = Some(cursor),
            Action::InsertNumber => {
                // Iced counts graphemes. A byte offset would split captions
                // with e.g. a Greek letter or combining mark before the caret.
                let value = Value::new(&dialog.caption);
                let (start, end) = match dialog.cursor.map(|cursor| cursor.state(&value)) {
                    Some(cursor::State::Index(i)) => (i, i),
                    Some(cursor::State::Selection { start, end }) => {
                        (start.min(end), start.max(end))
                    }
                    None => (value.len(), value.len()),
                };
                let before = value.until(start).to_string();
                let after = value.select(end, value.len()).to_string();
                dialog.caption = format!("{before}{NUMBER}{after}");
                task = operation::focus(CAPTION)
                    .chain(operation::move_cursor_to(CAPTION, start + NUMBER.len()));
            }
            Action::Preset(pattern) => {
                dialog.caption = pattern.into();
                dialog.cursor = None;
                // Place the caret inside the empty note, ready for typing.
                let caret = pattern.find("()").map_or(pattern.len(), |i| i + 1);
                task = operation::focus(CAPTION).chain(operation::move_cursor_to(CAPTION, caret));
            }
            Action::Local(yes) => dialog.local = yes,
            Action::Apply => match self.apply_compound_labels(&dialog) {
                Ok(()) => return Task::none(),
                Err(error) => dialog.error = error,
            },
        }
        self.compound_labels.dialog = Some(dialog);
        task
    }

    fn apply_compound_labels(&mut self, dialog: &Dialog) -> Result<(), String> {
        if self.tab.busy
            || self.tab.id != dialog.tab
            || self.tab.file_epoch != dialog.epoch
            || self.tab.revision != dialog.revision
        {
            return Err(
                "The drawing changed. Reopen Compound labels to use the current selection.".into(),
            );
        }
        if let Some(atoms) = dialog.single()
            && (dialog.local || dialog.current_auto.is_some())
        {
            let mut reference = dialog.reference()?;
            if dialog.local && reference.automatic {
                return Err("Enter a label for this occurrence.".into());
            }
            if let Some(label) = &dialog.current_auto {
                reference.label.clone_from(label);
            }
            if !self.edit_captions(|doc, format, _| {
                compound_numbers::set_reference(doc, atoms, format, reference)
            }) {
                return Err(self.status.clone());
            }
            self.status = if dialog.local {
                "Updated this occurrence only"
            } else {
                "Updated compound label formatting"
            }
            .into();
            return Ok(());
        }
        let mut series = dialog.source.series(self, &dialog.start)?;
        let mut changes = SeriesChanges::default();
        if !self.edit_captions(|doc, format, _| {
            changes = if let Some(atoms) = dialog.single() {
                series.edit(doc, atoms, format, dialog.reference()?)?
            } else {
                let seeds: Vec<_> = dialog
                    .targets
                    .iter()
                    .filter_map(|a| a.first().copied())
                    .collect();
                let scope = match dialog.scope {
                    Scope::Selection => SeriesScope::Selected(&seeds),
                    Scope::All => SeriesScope::All,
                    Scope::Existing => SeriesScope::Existing,
                };
                series.apply(doc, scope, format)?
            };
            Ok(())
        }) {
            return Err(self.status.clone());
        }
        self.status = format!(
            "Compound labels · {} added · {} updated",
            changes.added, changes.updated
        );
        if !series.is_empty() {
            self.compound_labels.last = Some(series);
        }
        Ok(())
    }

    pub(super) fn compound_series_picker<'a>(
        &'a self,
        selected: &Source,
        current_drawing: Option<Source>,
        start: &str,
        choose: fn(Source) -> Message,
        set_start: fn(String) -> Message,
    ) -> Element<'a, Message> {
        let mut sources = vec![Source::New];
        sources.extend(current_drawing);
        sources.extend(
            self.strip()
                .enumerate()
                .filter(|(_, t)| {
                    t.id != self.tab.id
                        && !t.busy
                        && t.studio3d.is_none()
                        && !t.doc.compound_numbers.is_empty()
                })
                .map(|(i, t)| {
                    Source::Drawing(t.id, t.file_epoch, format!("Tab {} · {}", i + 1, t.name()))
                }),
        );
        if let Some(last) = &self.compound_labels.last {
            sources.push(Source::Last(last.len()));
        }
        let picker = crate::appearance::pick_list(sources.clone(), Some(selected.clone()), choose)
            .padding([7, 9])
            .text_size(13)
            .width(Length::Fill);
        let source = reshiki::accessibility::select(
            "compound-label-source",
            "Use labels from",
            sources,
            selected.to_string(),
            choose,
            picker,
        );
        let mut numbering = row![
            column![text("Use labels from").size(12).style(muted_text), source]
                .spacing(4)
                .width(Length::Fill)
        ]
        .spacing(12);
        if !matches!(selected, Source::Last(_)) {
            numbering = numbering.push(
                column![
                    text("Start at").size(12).style(muted_text),
                    text_input(START, "Start at", "1", start)
                        .style(crate::appearance::input_style)
                        .size(13)
                        .padding([7, 9])
                        .on_input(set_start)
                ]
                .spacing(4)
                .width(108),
            );
        }
        numbering.into()
    }

    pub(in crate::app) fn with_compound_labels<'a>(
        &'a self,
        base: Element<'a, Message>,
    ) -> Element<'a, Message> {
        let Some(d) = &self.compound_labels.dialog else {
            return no_modal(base);
        };
        let send = Message::CompoundLabels;
        let mut scopes = row![].spacing(5).align_y(Alignment::Center);
        for (scope, id, title, enabled) in [
            (
                Scope::Selection,
                "selection",
                "Selection",
                !d.targets.is_empty(),
            ),
            (Scope::All, "all", "All molecules", true),
            (
                Scope::Existing,
                "existing",
                "Existing labels",
                !self.tab.doc.compound_numbers.is_empty(),
            ),
        ] {
            scopes = scopes.push(
                accessible_command(format!("compound-label-{id}"), title, title)
                    .checked(d.scope == scope)
                    .style(control(d.scope == scope))
                    .on_press_maybe(enabled.then_some(send(Action::Scope(scope)))),
            );
        }
        let mut form = column![scopes].spacing(11);
        let input = |id: &'static str,
                     title: &'static str,
                     placeholder: &str,
                     value: &str,
                     make: fn(String) -> Action| {
            column![
                text(title).size(12).style(muted_text),
                text_input(id, title, placeholder, value)
                    .style(crate::appearance::input_style)
                    .size(13)
                    .padding([7, 9])
                    .on_input(move |v| send(make(v)))
            ]
            .spacing(4)
            .width(Length::Fill)
        };
        if !(d.single().is_some() && d.local) {
            form = form.push(self.compound_series_picker(
                &d.source,
                None,
                &d.start,
                |s| Message::CompoundLabels(Action::Source(s)),
                |v| Message::CompoundLabels(Action::Start(v)),
            ));
        }
        let parts = d.parts();
        if d.single().is_some() {
            let number = if d.label.trim().is_empty() {
                d.current_auto.as_deref().unwrap_or("#")
            } else {
                d.label.trim()
            };
            let example = if number.chars().count() <= 6 {
                number
            } else {
                "#"
            };
            let mut presets = row![].spacing(5).align_y(Alignment::Center);
            for (id, title, pattern, caption) in [
                ("plain", "Number only", NUMBER, example.to_owned()),
                (
                    "wrapped",
                    "Number in parentheses",
                    "({number})",
                    format!("({example})"),
                ),
                (
                    "note",
                    "Number followed by a note",
                    "{number} ()",
                    format!("{example} (…)"),
                ),
            ] {
                presets = presets.push(
                    accessible_command(format!("compound-label-{id}"), title, caption)
                        .on_press(send(Action::Preset(pattern))),
                );
            }
            let insert = accessible_command(
                "compound-label-insert",
                "Insert number at cursor",
                "Insert number",
            )
            .on_press_maybe((!d.caption.contains(NUMBER)).then_some(send(Action::InsertNumber)));
            let caption = text_input(
                CAPTION,
                "Custom caption",
                "Product {number} (81%)",
                &d.caption,
            )
            .style(crate::appearance::input_style)
            .size(13)
            .padding([7, 9])
            .on_input(move |v| send(Action::Caption(v)))
            .on_cursor_change(|c| Message::CompoundLabels(Action::Cursor(c)));
            let preview = match parts {
                Ok((before, after)) => text(format!("{before}{number}{after}")).size(16),
                Err(error) => text(error).size(12).style(error_text),
            };
            form = form
                .push(
                    row![
                        input(
                            LABEL,
                            "Compound number",
                            if d.local {
                                "3a"
                            } else {
                                d.current_auto.as_deref().unwrap_or("Automatic")
                            },
                            &d.label,
                            Action::Label
                        ),
                        accessible_checkbox(
                            "compound-label-local",
                            "This occurrence only",
                            d.local,
                            Some(send(Action::Local(!d.local)))
                        )
                    ]
                    .spacing(15)
                    .align_y(Alignment::Center),
                )
                .push(
                    column![
                        row![
                            text("Custom caption").size(12).style(muted_text),
                            Space::new().width(Length::Fill),
                            presets
                        ]
                        .align_y(Alignment::Center),
                        row![caption, insert].spacing(7).align_y(Alignment::Center)
                    ]
                    .spacing(5),
                )
                .push(
                    row![text("Preview").size(12).style(muted_text), preview]
                        .spacing(12)
                        .align_y(Alignment::Center),
                );
        }
        let hint = if d.single().is_some() && d.local {
            "Place {number} anywhere in this caption. This number is reserved for this occurrence only."
        } else if d.single().is_some() {
            "Place {number} anywhere in the caption. Matching structures share the number and keep their own surrounding text."
        } else {
            "Identical structures share a label. New numbers follow reading order and skip reserved labels. Open another labeled drawing to reuse its series."
        };
        form = form.push(text(hint).size(12).style(muted_text));
        if !d.error.is_empty() {
            form = form.push(text(d.error.as_str()).size(12).style(error_text));
        }
        let secondary: Vec<Element<'_, Message>> = vec![
            #[cfg(not(target_arch = "wasm32"))]
            accessible_command(
                "compound-label-files",
                "Number compounds in files",
                "Number files…",
            )
            .on_press(send(Action::Files))
            .into(),
        ];
        let footer = dialog_actions(
            secondary,
            accessible_command("compound-label-cancel", "Cancel", "Cancel")
                .on_press(send(Action::Close)),
            accessible_command(
                "compound-label-apply",
                "Apply compound labels",
                "Apply labels",
            )
            .style(crate::appearance::primary)
            .on_press_maybe((d.single().is_none() || parts.is_ok()).then_some(send(Action::Apply))),
        );
        let content = column![
            text("Compound labels").size(21),
            padded_scrollable(form.width(Length::Fill)).height(Length::Shrink),
            footer,
        ]
        .spacing(18);
        modal(
            base,
            content.into(),
            556.,
            520.,
            Placement::Fit,
            send(Action::Close),
        )
    }
}
