use super::{App, Message};
use iced::Task;
#[cfg(not(windows))]
use reshiki::printing as dialog;
#[cfg(windows)]
use reshiki::printing::windows as dialog;
use reshiki::printing::{Outcome, Scope};

#[derive(Debug, Clone, Copy)]
pub struct Ticket {
    serial: u64,
    epoch: u64,
    revision: u64,
}
#[derive(Debug, Clone)]
pub enum Action {
    Start(Scope),
    InvalidSnapshot(Ticket, String),
    Prepared(Ticket, Result<dialog::Prepared, String>),
    Finished(Ticket, Result<Outcome, String>),
}
#[derive(Default)]
pub struct State {
    next: u64,
    pub active: Option<u64>,
}

fn print_title(path: Option<&std::path::Path>, scope: Scope) -> String {
    let mut title = path
        .and_then(|p| p.file_stem())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Untitled drawing".into());
    if scope == Scope::Selection {
        title.push_str(" — Selection");
    }
    title
}

fn dialog_status(browser: bool) -> &'static str {
    if browser {
        "Opening browser print dialog…"
    } else {
        "Print dialog open"
    }
}

fn completion_status(outcome: Outcome, browser: bool) -> &'static str {
    if browser {
        // Browsers do not report whether the user printed or canceled.
        "Browser print dialog requested"
    } else if outcome.completed {
        "Print operation completed"
    } else {
        "Print canceled or not completed"
    }
}

impl App {
    /// A closed drawing no longer needs its pending print dialog or status.
    pub(super) fn discard_print_result(&mut self, action: Action) {
        if let Action::InvalidSnapshot(ticket, _)
        | Action::Prepared(ticket, _)
        | Action::Finished(ticket, _) = action
            && self.printing.active == Some(ticket.serial)
        {
            self.printing.active = None;
        }
    }

    fn finish_print(&mut self, ticket: Ticket, result: Result<Outcome, String>) {
        self.finish_print_for(ticket, result, cfg!(target_arch = "wasm32"));
    }

    fn finish_print_for(&mut self, ticket: Ticket, result: Result<Outcome, String>, browser: bool) {
        if self.printing.active != Some(ticket.serial) {
            return;
        }
        self.printing.active = None;
        if ticket.epoch != self.tab.file_epoch || ticket.revision != self.tab.revision {
            return;
        }
        match result {
            Ok(outcome) => {
                self.error = false;
                self.status = completion_status(outcome, browser).into();
            }
            Err(error) => {
                self.error = true;
                self.status = format!("Could not print: {error}");
            }
        }
    }
    pub(super) fn print_action(&mut self, action: Action) -> Task<Message> {
        match action {
            Action::Start(scope) => {
                if self.printing.active.is_some() {
                    self.status = "A print dialog is already open or being prepared".into();
                    return Task::none();
                }
                if !reshiki::printing::available() {
                    self.status = "Export a page PDF to print on this system".into();
                    return Task::none();
                }
                if scope == Scope::Selection && self.tab.selected.is_empty() {
                    self.error = true;
                    self.status = "Select drawing objects to print.".into();
                    return Task::none();
                }
                if self.tab.doc.object_ids().next().is_none() {
                    self.error = true;
                    self.status = "There is nothing to print.".into();
                    return Task::none();
                }
                // Capture the applied pages and selection now. Validation, layout
                // and the full-scene overflow check run with the print renderer.
                let source = self.tab.doc.clone();
                let ids = (scope == Scope::Selection).then(|| self.tab.selected.clone());
                let snapshot = move || {
                    reshiki::printing::snapshot_from(
                        std::borrow::Cow::Owned(source),
                        ids.as_deref().unwrap_or_default(),
                        scope,
                    )
                };
                self.printing.next = self.printing.next.wrapping_add(1);
                let ticket = Ticket {
                    serial: self.printing.next,
                    epoch: self.tab.file_epoch,
                    revision: self.tab.revision,
                };
                self.printing.active = Some(ticket.serial);
                self.error = false;
                self.status = "Preparing print preview…".into();
                let title = print_title(self.tab.path.as_deref(), scope);
                #[cfg(target_arch = "wasm32")]
                let engine = self.engine.clone();
                return Task::perform(
                    async move {
                        #[cfg(target_arch = "wasm32")]
                        {
                            crate::web::after_paint().await;
                            match snapshot() {
                                Ok(doc) => Action::Prepared(
                                    ticket,
                                    reshiki::printing::prepare_browser(&engine, doc, title).await,
                                ),
                                Err(error) => Action::InvalidSnapshot(ticket, error),
                            }
                        }
                        #[cfg(not(target_arch = "wasm32"))]
                        reshiki::task::spawn_blocking(move || match snapshot() {
                            Ok(doc) => Action::Prepared(ticket, dialog::prepare(doc, title)),
                            Err(error) => Action::InvalidSnapshot(ticket, error),
                        })
                        .await
                        .unwrap_or_else(|error| Action::Prepared(ticket, Err(error.to_string())))
                    },
                    Message::Printing,
                );
            }
            Action::InvalidSnapshot(ticket, error) => {
                if self.printing.active != Some(ticket.serial) {
                    return Task::none();
                }
                self.printing.active = None;
                if ticket.epoch != self.tab.file_epoch || ticket.revision != self.tab.revision {
                    return Task::none();
                }
                // Keep any typed page settings. A background failure may
                // report its error but must not open a panel in another tab.
                if self.tab.doc.page_layout.is_none() && self.tabs.temporary_depth == 0 {
                    if self.tab.pages.editor.is_some() {
                        self.inspector_open = true;
                        self.inspector_tab = super::InspectorTab::Pages;
                    } else {
                        let _ = self.page_action(super::pages::Action::Open);
                    }
                }
                self.error = true;
                self.status = error;
            }
            Action::Prepared(ticket, result) => {
                if self.printing.active != Some(ticket.serial) {
                    return Task::none();
                }
                match result {
                    Ok(job) => {
                        if ticket.epoch == self.tab.file_epoch
                            && ticket.revision == self.tab.revision
                        {
                            self.error = false;
                            self.status = dialog_status(cfg!(target_arch = "wasm32")).into();
                        }
                        return Task::perform(dialog::show_dialog(job), move |result| {
                            Message::Printing(Action::Finished(ticket, result))
                        });
                    }
                    Err(error) => self.finish_print(ticket, Err(error)),
                }
            }
            Action::Finished(ticket, result) => {
                let panel_closed = self.printing.active == Some(ticket.serial);
                self.finish_print(ticket, result);
                // The macOS print panel leaves the editor window inactive.
                if panel_closed && cfg!(target_os = "macos") {
                    return iced::window::latest().and_then(iced::window::gain_focus);
                }
            }
        }
        Task::none()
    }
}

#[cfg(test)]
mod tests;
