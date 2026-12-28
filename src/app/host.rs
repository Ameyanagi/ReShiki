//! Requests from the page that hosts the browser editor; see web.rs.
use super::{App, Message};
use crate::web::{Reply, Request};
use iced::Task;

impl App {
    pub(super) fn host_request(&mut self, request: Request) -> Task<Message> {
        match request {
            // A load the page asked for answers once its drawing is in front,
            // or refuses if a newer load, a switch, an edit or a close came first.
            Request::Load {
                doc,
                warnings,
                name,
                ticket,
            } => {
                let loaded = match &ticket {
                    None => self.host_load(*doc, warnings, name, None),
                    Some(ticket) if !crate::web::latest_load(ticket.load) => {
                        Err("A newer load replaced this one".into())
                    }
                    Some(ticket) if ticket.protect_unsaved => {
                        self.host_load_protected(*doc, warnings, name, &ticket.front)
                    }
                    Some(ticket) => self.host_load(*doc, warnings, name, Some(&ticket.front)),
                };
                // Host requests skip the tail that starts a drawing's labels.
                let task = if loaded.is_ok() {
                    super::tagged(self.sync_drawing_follow_ups(false), self.tab.id)
                } else {
                    Task::none()
                };
                if let Some(ticket) = ticket {
                    crate::web::reply(ticket.reply, loaded.map(|()| Reply::Done));
                }
                return task;
            }
            Request::Snapshot(id, tab) => {
                let doc = self.host_snapshot(tab.as_deref());
                crate::web::reply(id, doc.map(|doc| Reply::Doc(Box::new(doc))));
            }
            Request::MarkSaved {
                reply,
                tab,
                revision,
            } => {
                let marked = self.host_mark_saved(tab.as_deref(), revision.as_deref());
                crate::web::reply(reply, marked.map(|()| Reply::Done));
            }
            Request::Step { reply, .. } if self.read_only => {
                crate::web::reply(reply, Err("The editor is read-only".into()));
            }
            // As the Undo and Redo buttons, through the same gates.
            Request::Step { reply, redo } => {
                let step = if redo { Message::Redo } else { Message::Undo };
                let task = self.update(step);
                crate::web::reply(reply, Ok(Reply::Done));
                return task;
            }
            Request::Theme(dark) => self.host_theme(dark),
            Request::Name(name) => self.host_name(Some(name)),
            Request::Front(id) => crate::web::reply(id, Ok(Reply::Front(self.host_front()))),
            Request::Documents(id) => {
                crate::web::reply(id, Ok(Reply::Documents(self.host_documents())))
            }
            Request::Close => return iced::exit(),
            // The canvas sees the new font when it draws after this update;
            // the interface's text is shaped again with it now.
            Request::Redraw => crate::canvas::prepare_fonts(),
            // As Redraw, once the fonts are in.
            Request::AddFonts(fonts) => {
                crate::web::add_kept_fonts(fonts);
                crate::canvas::prepare_fonts();
            }
            Request::Stored { key, failure } => return self.stored(&key, failure),
            Request::Drag(files) => self.browser_drag(files),
            // Open or insert them as chosen files, through the same checks.
            // The import keeps the tab and drawing the files were dropped
            // on, whichever is in front once they are read.
            Request::Drop(files) => {
                let (id, ticket) = (self.tab.id, self.begin_read());
                let read = crate::web::read_files(files, self.drop_limit());
                return Task::perform(read, move |files| {
                    let read = super::import::Action::Read(ticket, files);
                    Message::Tab(id, Box::new(Message::Imports(read)))
                });
            }
        }
        Task::none()
    }

    /// Read a file in browser storage again after it changed under the app,
    /// so the next save starts from it, and say why a change was not kept.
    fn stored(&mut self, key: &str, failure: Option<String>) -> Task<Message> {
        if key.starts_with("recovery/") {
            self.prune_recovery_owners();
            self.recovered
                .retain(|candidate| reshiki::storage::read(&candidate.path).is_ok());
        }
        if let Some(failure) = failure {
            self.status = failure;
            self.error = true;
            // A draft reported saved was not kept: write it again on the
            // next tick.
            if key.starts_with("recovery/") {
                self.each_tab(|app| {
                    let session = app.tab.recovery.as_ref().map(|r| r.session.as_path());
                    if session.and_then(reshiki::storage::browser::key).as_deref() == Some(key) {
                        app.tab.autosaved_revision = None;
                    }
                });
            }
        }
        match key {
            "appearance.json" => {
                self.appearance = crate::appearance::Settings::load();
                self.sync_theme_preferences();
                self.sync_ruler_unit();
                self.reload_styles();
            }
            "abbreviations.json" => {
                self.abbreviations.catalog_warning = super::abbreviations::load_user_catalog();
            }
            "templates.json" if !self.templates.pending() => {
                let reload = super::template_library::Action::Reload;
                return Task::done(Message::Templates(reload));
            }
            key if key.starts_with("themes/") => {
                self.theme_library.reload();
                self.sync_theme_preferences();
            }
            key if key.starts_with("styles/") => {
                self.reload_styles();
            }
            _ => {}
        }
        Task::none()
    }

    /// List the saved styles again, with any that are back in appearance.json
    /// because their files were not kept. Nothing is written, or a full
    /// storage would refuse it again and again; the next start tries once more.
    fn reload_styles(&mut self) {
        self.style_library = super::style_library::State::load(&self.appearance);
        self.list_legacy_styles();
    }

    /// Interface text that can hold any script: the open tabs' names and the
    /// status, which often names a file.
    pub(crate) fn interface_text(&self) -> impl Iterator<Item = String> + '_ {
        std::iter::once(&self.tab)
            .chain(&self.tabs.background)
            .map(|tab| tab.name())
            .chain([self.status.clone()])
    }

    /// The full status message and the selection summary shown by the tools.
    pub(crate) fn accessible_status(&self) -> String {
        if self.read_only {
            return self.status.clone();
        }
        let selection = self.selection_summary();
        if self.status.is_empty() {
            selection
        } else {
            format!("{} · {selection}", self.status)
        }
    }
}
