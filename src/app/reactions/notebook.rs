//! The reaction notebook of the drawing in front (#1325): the steps it
//! records, read once from one snapshot off the main thread and saved as
//! JSON from that same snapshot. Nothing here infers roles or edits the
//! drawing; the CLI reads original files.
use super::Action;
use crate::app::{App, Message, document_tab::TabId};
use iced::widget::{column, row, text};
use iced::{Element, Length, Task};
use reshiki::notebook::Notebook;
use std::path::Path;
use std::sync::Arc;

#[cfg(test)]
mod tests;
mod view;

/// The drawing a notebook was read from. File epochs are unique across
/// tabs, so a replaced drawing never matches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Snapshot {
    tab: TabId,
    epoch: u64,
    revision: u64,
}

struct Shown {
    at: Snapshot,
    book: Arc<Notebook>,
    preview: view::Preview,
}

#[derive(Default)]
pub(in crate::app) struct State {
    /// The read still running; a newer read replaces it.
    reading: Option<Snapshot>,
    shown: Option<Shown>,
}

const OVERWRITE_DRAWING: &str = "Choose a file other than the drawing itself";

fn status_summary(book: &Notebook) -> String {
    let count = |n: usize, one: &str| format!("{n} {one}{}", if n == 1 { "" } else { "s" });
    let s = &book.summary;
    let mut line = format!(
        "Reaction notebook · {} · {} ready · {} partial",
        count(book.steps.len(), "step"),
        s.ready,
        s.partial,
    );
    if !s.unassigned_arrows.is_empty() {
        line += &format!(
            " · {}",
            count(s.unassigned_arrows.len(), "unassigned arrow")
        );
    }
    line
}

#[cfg(not(target_arch = "wasm32"))]
fn resolve_path(path: &Path) -> Option<std::path::PathBuf> {
    if let Ok(canonical) = std::fs::canonicalize(path) {
        return Some(canonical);
    }
    let resolved = reshiki::storage::save_destination(path).ok()?;
    if let Ok(canonical) = std::fs::canonicalize(&resolved) {
        return Some(canonical);
    }
    let parent = resolved
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let name = resolved.file_name()?;
    Some(std::fs::canonicalize(parent).ok()?.join(name))
}

/// Whether writing to `target` would overwrite the open drawing at `source`.
/// Runs off the UI thread on desktop, where `storage::write_saved` follows
/// symlinks.
fn targets_drawing(source: &Path, target: &Path) -> bool {
    if source == target {
        return true;
    }
    #[cfg(target_arch = "wasm32")]
    {
        false
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let (Some(source), Some(target)) = (resolve_path(source), resolve_path(target)) else {
            return false;
        };
        source == target
    }
}

fn write_notebook(book: &Notebook, source: Option<&Path>, target: &Path) -> Result<(), String> {
    if source.is_some_and(|source| targets_drawing(source, target)) {
        return Err(OVERWRITE_DRAWING.to_owned());
    }
    let bytes = serde_json::to_vec_pretty(book).map_err(|e| e.to_string())?;
    super::super::files::write(target, &bytes)
}

impl App {
    fn notebook_snapshot(&self) -> Snapshot {
        Snapshot {
            tab: self.tab.id,
            epoch: self.tab.file_epoch,
            revision: self.tab.revision,
        }
    }

    fn current_shown(&self) -> Option<&Shown> {
        let shown = self.tab.reactions.notebook.shown.as_ref()?;
        (shown.at == self.notebook_snapshot()).then_some(shown)
    }

    /// The notebook read from the drawing exactly as it is now.
    fn current_notebook(&self) -> Option<&Arc<Notebook>> {
        self.current_shown().map(|shown| &shown.book)
    }

    pub(super) fn notebook_action(&mut self, action: Action) -> Task<Message> {
        match action {
            Action::ReadNotebook => {
                let at = self.notebook_snapshot();
                let state = &mut self.tab.reactions.notebook;
                if state.reading == Some(at) {
                    return Task::none();
                }
                state.reading = Some(at);
                let doc = self.tab.doc.clone();
                Task::perform(
                    async move {
                        reshiki::task::spawn_blocking(move || {
                            Arc::new(reshiki::notebook::extract(&doc))
                        })
                        .await
                        .map_err(|e| e.to_string())
                    },
                    move |book| Message::Reaction(Action::NotebookRead(at, book)),
                )
            }
            Action::NotebookRead(at, book) => {
                // The tab may have gone to the back, or closed, meanwhile.
                self.in_tab(at.tab, |app| app.notebook_read(at, book));
                Task::none()
            }
            Action::SelectStep(index) => {
                let Some(step) = self.current_notebook().and_then(|b| b.steps.get(index)) else {
                    return Task::none();
                };
                let (arrow, ids) = (step.id, step.drawing_ids());
                self.remember_reaction(arrow);
                self.set_selection(ids);
                Task::none()
            }
            Action::SaveNotebook => {
                let Some(book) = self.current_notebook().cloned() else {
                    return Task::none();
                };
                let name = self.tab.name();
                let stem = Path::new(&name)
                    .file_stem()
                    .map_or(name.clone(), |s| s.to_string_lossy().into_owned());
                let name = format!("{stem} notebook.json");
                let source = self.tab.path.clone();
                Task::perform(
                    async move {
                        let Some(path) =
                            super::super::files::save_path("Save reaction notebook", &name, "json")
                                .await
                        else {
                            return Ok(None);
                        };
                        let target = path.clone();
                        reshiki::task::spawn_blocking(move || {
                            write_notebook(&book, source.as_deref(), &target)
                        })
                        .await
                        .map_err(|e| e.to_string())??;
                        Ok(Some(super::super::figure_export::Saved {
                            path,
                            details: vec![],
                            recent: None,
                        }))
                    },
                    Message::Exported,
                )
            }
            _ => Task::none(),
        }
    }

    /// Show a finished read unless a newer read or an edit overtook it.
    fn notebook_read(&mut self, at: Snapshot, book: Result<Arc<Notebook>, String>) {
        let current = self.notebook_snapshot();
        let state = &mut self.tab.reactions.notebook;
        if state.reading != Some(at) {
            return;
        }
        state.reading = None;
        if at != current {
            return;
        }
        match book {
            Ok(book) => {
                let preview = view::Preview::from_notebook(&book);
                self.error = false;
                self.status = status_summary(&book);
                state.shown = Some(Shown { at, book, preview });
            }
            Err(error) => {
                self.error = true;
                self.status = format!("Could not read the reaction notebook: {error}");
            }
        }
    }

    pub(in crate::app) fn notebook_section(&self) -> Element<'_, Message> {
        use crate::app::workspace::{accessible_command, muted_text, section};
        let now = self.notebook_snapshot();
        let state = &self.tab.reactions.notebook;
        let reading = state.reading == Some(now);
        // A replaced drawing forgets its notebook; an edited one offers Refresh.
        let shown = state
            .shown
            .as_ref()
            .filter(|shown| shown.at.epoch == now.epoch);
        let current = self.current_shown();
        let read = Message::Reaction(Action::ReadNotebook);
        let save = Message::Reaction(Action::SaveNotebook);
        let label = match (reading, shown) {
            (true, _) => "Reading steps…",
            (false, Some(_)) => "Refresh notebook",
            (false, None) => "Preview notebook",
        };
        let mut body = column![
            section("Reaction notebook"),
            text("The steps this drawing records, as it is now. Nothing is inferred or changed.")
                .size(11)
                .width(Length::Fill)
                .wrapping(text::Wrapping::WordOrGlyph)
                .style(muted_text),
            row![
                accessible_command("notebook.read", label, label)
                    .owner(now.epoch)
                    .on_press_maybe((!reading).then_some(read))
                    .width(Length::Fill),
                accessible_command(
                    "notebook.save",
                    "Save reaction notebook as JSON",
                    "Save JSON…"
                )
                .owner(now.epoch)
                .on_press_maybe(current.is_some().then_some(save))
                .width(Length::Fill),
            ]
            .spacing(4),
        ]
        .spacing(6);
        if let Some(shown) = current {
            body = body.push(view::rows(&shown.preview, now.epoch));
        } else if shown.is_some() {
            body = body.push(
                text("The drawing changed. Refresh to read its steps again.")
                    .size(11)
                    .width(Length::Fill)
                    .wrapping(text::Wrapping::WordOrGlyph)
                    .style(muted_text),
            );
        }
        body.into()
    }
}
