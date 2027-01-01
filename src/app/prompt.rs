//! Questions the app asks in its own dialog: whether to save a drawing before
//! closing it, whether to keep its format, and notices to acknowledge. The
//! desktop asks about unsaved changes with the system's dialogs; the browser's
//! confirm() has only OK and Cancel, so the browser build asks here instead.
use super::{
    App, Message,
    help::{Placement, modal, no_modal},
    workspace::muted_text,
};
use iced::keyboard::{Key, Modifiers, key::Named};
use iced::widget::{column, container, row, scrollable, text};
use iced::{Alignment, Element, Length};

#[derive(Debug, Clone)]
#[cfg_attr(
    not(any(target_arch = "wasm32", test)),
    expect(
        dead_code,
        reason = "In-app prompts are constructed by the browser and desktop tests"
    )
)]
pub(super) enum Prompt {
    /// Save, Don’t Save or Cancel for the drawing with this name, before the
    /// pending action goes on.
    Save(String),
    Download {
        name: String,
        action: Download,
    },
    /// The first Save of a ChemDraw or MOL file: keep this format, or save
    /// as a ReShiki drawing.
    KeepFormat(&'static str),
    SaveConflict {
        owner: super::document_tab::TabId,
        name: String,
    },
    /// Only Save all continues the original save.
    LargeResults {
        /// The document asked about; another in front cancels.
        tab: super::document_tab::TabId,
        epoch: u64,
        bytes: usize,
        lighter: Option<(usize, usize)>,
        then: Box<Message>,
    },
    /// A notice with one OK button, which sends `then`.
    Notice {
        title: String,
        text: String,
        then: Box<Message>,
    },
}

#[derive(Debug, Clone)]
pub(super) enum Download {
    #[cfg(target_arch = "wasm32")]
    Drawing,
    Export {
        tab: super::document_tab::TabId,
        export: super::figure_export::Prepared,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    /// Save, or OK for a notice; Enter.
    Save,
    DontSave,
    /// Cancel; Escape or a click outside the dialog. A notice takes it as OK.
    Cancel,
}

impl Prompt {
    /// The message that answers the question, as the system dialog's would.
    pub(super) fn answer(self, answer: Answer) -> Message {
        match self {
            Self::Save(_) => match answer {
                Answer::Save => Message::Save,
                Answer::DontSave => Message::Discard,
                Answer::Cancel => Message::Cancel,
            },
            Self::KeepFormat(_) => match answer {
                Answer::Save => Message::SaveFormat(reshiki::compatibility::NATIVE_EXTENSION),
                Answer::DontSave => Message::KeepFormat,
                _ => Message::Cancel,
            },
            Self::Notice { then, .. } => *then,
            Self::SaveConflict { owner, .. } => match answer {
                Answer::Save => Message::Tabs(super::tabs::Action::Select(owner)),
                _ => Message::Cancel,
            },
            // App::xtb_size_answer handles the separate copy.
            Self::LargeResults { then, .. } => match answer {
                Answer::Save => *then,
                _ => Message::Cancel,
            },
            Self::Download { name, action } => {
                let save = answer == Answer::Save && !name.trim().is_empty();
                match action {
                    #[cfg(target_arch = "wasm32")]
                    Download::Drawing => {
                        if save {
                            Message::SaveDownload(name)
                        } else {
                            Message::Cancel
                        }
                    }
                    Download::Export { tab, export } => Message::Tab(
                        tab,
                        Box::new(if save {
                            Message::SaveExport(name, export)
                        } else {
                            export.completed(Ok(None))
                        }),
                    ),
                }
            }
        }
    }
}

/// Enter answers with the default button and Escape cancels; other keys stay
/// in the dialog.
pub(super) fn modal_key(key: &Key, modifiers: Modifiers) -> Option<Message> {
    if !modifiers.is_empty() {
        return None;
    }
    match key {
        Key::Named(Named::Enter) => Some(Message::Prompt(Answer::Save)),
        Key::Named(Named::Escape) => Some(Message::Prompt(Answer::Cancel)),
        _ => None,
    }
}

impl App {
    pub(super) fn with_prompt<'a>(&'a self, base: Element<'a, Message>) -> Element<'a, Message> {
        let Some(prompt) = &self.prompt else {
            return no_modal(base);
        };
        let button = |id: &str, label: &str, answer, primary| {
            reshiki::accessibility::button(id.to_owned(), label, text(label.to_owned()).size(13))
                .padding([7, 14])
                .on_press(Message::Prompt(answer))
                .style(move |theme, status| {
                    if primary {
                        crate::appearance::primary(theme, status)
                    } else if answer == Answer::Cancel {
                        iced::widget::button::text(theme, status)
                    } else {
                        crate::appearance::outline(theme, status)
                    }
                })
        };
        let (title, description, buttons) = match prompt {
            Prompt::Download { action, .. } => (
                match action {
                    #[cfg(target_arch = "wasm32")]
                    Download::Drawing => "Download drawing",
                    Download::Export { .. } => "Download export",
                }
                .into(),
                "Choose a file name. Downloading keeps any edits marked as unsaved.".into(),
                row![button("prompt-download", "Download", Answer::Save, true)],
            ),
            Prompt::Save(name) => (
                format!("Do you want to save the changes you made to “{name}”?"),
                "Your changes will be lost if you don’t save them.".to_owned(),
                row![
                    button("prompt-dont-save", "Don’t Save", Answer::DontSave, false)
                        .style(crate::appearance::destructive),
                    button("prompt-cancel", "Cancel", Answer::Cancel, false),
                    button("prompt-save", "Save", Answer::Save, true),
                ],
            ),
            Prompt::KeepFormat(format) => (
                format!(
                    "Save {}",
                    std::path::Path::new(&self.document_name())
                        .file_stem()
                        .unwrap_or_default()
                        .to_string_lossy()
                ),
                super::files::keep_format_text(format, self.tab.chemdraw_loss, &self.tab.doc),
                row![
                    button("prompt-cancel", "Cancel", Answer::Cancel, false),
                    button(
                        "prompt-keep-format",
                        &format!("Keep as {}", format.to_uppercase()),
                        Answer::DontSave,
                        false
                    ),
                    button("prompt-save", "Save as ReShiki", Answer::Save, true),
                ],
            ),
            Prompt::SaveConflict { name, .. } => (
                format!("“{name}” is already open"),
                "Choose a different name to save a copy.".into(),
                row![
                    button("prompt-cancel", "Cancel", Answer::Cancel, false),
                    button("prompt-switch-tab", "Switch to tab", Answer::Save, true),
                ],
            ),
            Prompt::LargeResults { bytes, lighter, .. } => {
                let title = format!("Save {} of results?", super::xtb::result_size(*bytes));
                let mut buttons = row![button("prompt-cancel", "Cancel", Answer::Cancel, false)];
                if let Some((_, after)) = lighter {
                    let label = format!("Save lighter copy ({})", super::xtb::result_size(*after));
                    buttons = buttons.push(button(
                        "prompt-make-lighter",
                        &label,
                        Answer::DontSave,
                        false,
                    ));
                }
                buttons = buttons.push(button("prompt-save-as-is", "Save all", Answer::Save, true));
                let description = "A lighter copy keeps energies and final geometries. It omits intermediate optimization coordinates, gradients, Hessians, vibration modes, unpinned orbital coefficients, small bond orders and some reaction path data. The original stays open and unchanged.";
                (title, description.into(), buttons)
            }
            Prompt::Notice { title, text, .. } => (
                title.clone(),
                text.clone(),
                row![button("prompt-ok", "OK", Answer::Save, true),],
            ),
        };
        let header = row![
            reshiki::accessibility::static_text(
                "prompt-title",
                title.clone(),
                text(title)
                    .size(15)
                    .width(Length::Fill)
                    .wrapping(text::Wrapping::WordOrGlyph),
            ),
            reshiki::accessibility::button("prompt-close", "Close dialog", text("×").size(20))
                .width(32)
                .height(32)
                .padding(0)
                .style(crate::appearance::secondary)
                .on_press(Message::Prompt(Answer::Cancel)),
        ]
        .spacing(8)
        .align_y(Alignment::Start);
        let show_body = !description.is_empty() || matches!(prompt, Prompt::Download { .. });
        let mut body = column![(!description.is_empty()).then(|| {
            reshiki::accessibility::static_text(
                "prompt-description",
                description.clone(),
                text(description)
                    .size(13)
                    .width(Length::Fill)
                    .style(muted_text)
                    .wrapping(text::Wrapping::WordOrGlyph),
            )
        }),]
        .spacing(10);
        if let Prompt::Download { name, .. } = prompt {
            body = body.push(
                iced::widget::text_input("File name", name)
                    .id("download-name")
                    .on_input(Message::DownloadName)
                    .on_submit(Message::Prompt(Answer::Save)),
            );
        }
        let body = container(
            scrollable(body)
                .id("prompt-scroll")
                .height(Length::Shrink)
                .direction(scrollable::Direction::Vertical(
                    scrollable::Scrollbar::new().spacing(8),
                )),
        )
        .max_height(self.window_size.height * 0.5);
        let footer = container(
            buttons
                .spacing(8)
                .align_y(Alignment::Center)
                .wrap()
                .vertical_spacing(8)
                .align_x(Alignment::End),
        )
        .align_right(Length::Fill);
        let content = container(column![header, show_body.then_some(body), footer].spacing(10))
            .id("prompt-content");
        let width = if matches!(prompt, Prompt::LargeResults { .. }) {
            520.
        } else {
            440.
        };
        modal(
            base,
            content.into(),
            width,
            f32::INFINITY,
            if cfg!(target_os = "macos") {
                Placement::Top
            } else {
                Placement::Fit
            },
            Message::Prompt(Answer::Cancel),
        )
    }
}

#[cfg(test)]
mod tests;
