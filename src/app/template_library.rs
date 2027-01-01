use super::{App, InspectorTab, Message};
use crate::canvas::Tool;
use iced::Task;
use reshiki::{
    document::Document,
    editing,
    template_library::{Library, SaveOutcome, standard_path},
    templates::{Anchor, Connection, LIBRARY},
};
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
};

mod import;
pub use import::Batch;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Filter {
    #[default]
    All,
    Mine,
    Favorites,
}
impl std::fmt::Display for Filter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::All => "All",
            Self::Mine => "My templates",
            Self::Favorites => "Favorites",
        })
    }
}
#[derive(Debug, Clone)]
pub enum Action {
    Browse,
    Forward,
    Search(String),
    InsertQuery,
    AddMenu(bool),
    SearchAll,
    Filter(Filter),
    Collection(String),
    Name(String),
    Category(String),
    BeginSave,
    EditDetails,
    SaveDetails,
    CancelDetails,
    Replace,
    Remove,
    Restore,
    Favorite(usize),
    Anchor(Anchor),
    Connection(Connection),
    RememberAnchor,
    Repeat(bool),
    Import,
    Imported(Result<Option<Box<Batch>>, String>),
    Export,
    Reload,
    Finished(u64, Result<Box<Transaction>, String>),
    WarningAcknowledged(u64),
}
#[derive(Clone)]
struct Location {
    query: String,
    filter: Filter,
    collection: String,
    template: Option<String>,
    anchor: Anchor,
    connection: Connection,
    scroll: f32,
}

pub fn categories(template: &reshiki::templates::Template) -> impl Iterator<Item = &str> {
    let builtin = template.id.starts_with("builtin:");
    let aromatic = builtin
        && matches!(template.group.as_str(), "Rings" | "Heterocycles")
        && template
            .smiles
            .chars()
            .any(|c| matches!(c, 'c' | 'n' | 'o' | 's' | 'p' | 'b'));
    let primary = if aromatic {
        "Aromatics"
    } else if builtin && template.group == "Rings" {
        "Cycloalkanes"
    } else {
        &template.group
    };
    let heterocycle = (aromatic
        && (template.group == "Heterocycles"
            || template
                .smiles
                .chars()
                .any(|c| matches!(c, 'n' | 'o' | 's' | 'p' | 'b'))))
    .then_some("Heterocycles");
    [Some(primary), heterocycle].into_iter().flatten()
}

/// Match both printed and plain-text von Baeyer superscript locants.
fn search_fold(text: &str) -> String {
    text.chars()
        .filter(|c| !matches!(c, '^' | '{' | '}'))
        // Superscript digits, written as escapes so no interface font needs them.
        .map(|c| match c {
            '\u{2070}' | '\u{2074}'..='\u{2079}' => char::from(b'0' + (c as u32 - 0x2070) as u8),
            '\u{00B9}' => '1',
            '\u{00B2}' => '2',
            '\u{00B3}' => '3',
            _ => c,
        })
        .flat_map(char::to_lowercase)
        .collect()
}

pub(super) fn anchor_label(template: &reshiki::templates::Template, anchor: Anchor) -> String {
    let atom_label = |id| {
        let locant = template.locants.get(&id)?;
        let atom = template.document.atom(id)?;
        Some(format!("{}-{locant}", atom.element))
    };
    match anchor {
        Anchor::Atom(id) => atom_label(id).map(|label| format!("Attach at {label}")),
        Anchor::Bond(a, b) => atom_label(a)
            .zip(atom_label(b))
            .map(|(a, b)| format!("Attach at {a}–{b}")),
        Anchor::Auto => None,
    }
    .unwrap_or_else(|| anchor.to_string())
}

/// A draft stays bound to its drawing or library entry even if another
/// template is placed from the command palette while the panel is open.
#[derive(Clone)]
pub(super) enum Editor {
    New { drawing: Box<Document>, whole: bool },
    Details(String),
    Import(Box<Batch>),
}

pub struct State {
    back: VecDeque<Location>,
    forward: VecDeque<Location>,
    pub scroll: f32,
    pub library: Library,
    pub path: Option<PathBuf>,
    pub query: String,
    pub(super) add_menu_open: bool,
    pub filter: Filter,
    pub collection: String,
    pub anchor: Anchor,
    pub connection: Connection,
    pub active: bool,
    pub repeat: bool,
    pub name: String,
    pub category: String,
    pub(super) editor: Option<Editor>,
    pub notice: Option<String>,
    pub undo: Option<Library>,
    pending: Option<u64>,
    /// Unique cleanup notices need acknowledgment if this window later exits.
    close_warnings: Vec<String>,
    /// A committed save's warning must be dismissed before close can continue.
    pub(super) pending_warning: Option<u64>,
    importing: bool,
    serial: u64,
    pending_context: Option<Context>,
}
impl Default for State {
    fn default() -> Self {
        Self {
            back: VecDeque::new(),
            forward: VecDeque::new(),
            scroll: 0.,
            library: Library::default(),
            path: None,
            query: String::new(),
            add_menu_open: false,
            filter: Filter::All,
            collection: "All collections".into(),
            anchor: Anchor::Auto,
            connection: Connection::Connect,
            active: false,
            repeat: true,
            name: String::new(),
            category: "My templates".into(),
            editor: None,
            notice: None,
            undo: None,
            pending: None,
            close_warnings: Vec::new(),
            pending_warning: None,
            importing: false,
            serial: 0,
            pending_context: None,
        }
    }
}
impl State {
    fn close_warning(&self) -> Option<String> {
        (!self.close_warnings.is_empty()).then(|| self.close_warnings.join("\n\n"))
    }
    pub(super) fn pending(&self) -> bool {
        self.pending.is_some() || self.pending_warning.is_some() || self.importing
    }
    pub(super) fn begin_draft(&mut self, drawing: Document, whole: bool) {
        self.editor = Some(Editor::New {
            drawing: Box::new(drawing),
            whole,
        });
        self.name.clear();
        self.category = "My templates".into();
    }
    pub(super) fn preview(&self) -> Option<&Document> {
        match self.editor.as_ref()? {
            Editor::New { drawing, .. } => Some(drawing),
            Editor::Details(id) => self
                .library
                .templates
                .iter()
                .find(|t| t.id == *id)
                .map(|t| &t.document),
            Editor::Import(batch) => match batch.library.templates.as_slice() {
                [entry] => Some(&entry.document),
                _ => None,
            },
        }
    }
    fn show_list(&mut self, filter: Filter) {
        self.editor = None;
        self.active = false;
        self.forward.clear();
        self.query.clear();
        self.filter = filter;
        self.collection = "All collections".into();
        self.scroll = 0.;
    }
    fn location(&self, index: usize) -> Location {
        Location {
            query: self.query.clone(),
            filter: self.filter,
            collection: self.collection.clone(),
            template: self
                .active
                .then(|| self.library.get(index).map(|t| t.id.clone()))
                .flatten(),
            anchor: self.anchor,
            connection: self.connection,
            scroll: self.scroll,
        }
    }
    pub fn remember(&mut self, index: usize) {
        if self.back.len() >= 64 {
            self.back.pop_front();
        }
        self.back.push_back(self.location(index));
        self.forward.clear();
        self.scroll = 0.;
    }
    fn restore_location(&mut self, location: Location, index: &mut usize) {
        self.query = location.query;
        self.filter = location.filter;
        self.collection = location.collection;
        self.anchor = location.anchor;
        self.connection = location.connection;
        self.scroll = location.scroll;
        let found = location
            .template
            .and_then(|id| self.library.iter().position(|t| t.id == id));
        self.active = found.is_some();
        if let Some(found) = found {
            *index = found;
        }
        self.editor = None;
        if self.collection != "All collections"
            && !self
                .library
                .iter()
                .any(|t| categories(t).any(|name| name == self.collection))
        {
            self.collection = "All collections".into();
        }
    }
    pub fn can_forward(&self) -> bool {
        !self.forward.is_empty()
    }
    pub fn load() -> Self {
        let mut state = Self {
            notice: reshiki::templates::builtin_error().map(str::to_owned),
            ..Self::default()
        };
        if !cfg!(test) {
            match standard_path() {
                Ok(path) => {
                    match Library::load(&path) {
                        Ok(library) => state.library = library,
                        Err(e) => state.notice = Some(e),
                    };
                    state.path = Some(path);
                }
                Err(e) => state.notice = Some(e),
            }
        }
        state
    }
    pub fn matches(&self, index: usize, t: &reshiki::templates::Template) -> bool {
        let query = search_fold(&self.query);
        (match self.filter {
            Filter::All => true,
            Filter::Mine => index >= LIBRARY.len(),
            Filter::Favorites => self.library.favorite(&t.id),
        }) && (self.collection == "All collections"
            || categories(t).any(|name| name == self.collection))
            && query.split_whitespace().all(|word| {
                categories(t)
                    .chain([t.name.as_str(), t.group.as_str(), t.smiles.as_str()])
                    .chain(t.keywords.iter().map(String::as_str))
                    .chain(t.low_rank_keywords.iter().map(String::as_str))
                    .any(|text| search_fold(text).contains(word))
            })
    }
    pub fn search_rank(&self, t: &reshiki::templates::Template) -> u8 {
        let query = search_fold(self.query.trim());
        let name = search_fold(&t.name);
        if name == query || t.keywords.iter().any(|s| search_fold(s) == query) {
            0
        } else if name.starts_with(&query)
            || t.keywords
                .iter()
                .any(|s| search_fold(s).starts_with(&query))
        {
            1
        } else {
            2
        }
    }
}
/// An owned transaction snapshot. Only a completed checked disk write may
/// replace the visible library; failed saves preserve drafts, navigation and Undo.
#[derive(Debug, Clone)]
pub struct Transaction {
    context: Context,
    library: Library,
    undo: Option<Library>,
    effect: Effect,
    release_warning: Option<String>,
}
#[derive(Debug, Clone)]
enum Effect {
    Saved(Option<usize>),
    Updated { remove: bool, replace: bool },
    Restored,
    Favorite,
    Imported { count: usize, changed: bool },
    Reloaded,
}
#[derive(Debug, Clone, Copy)]
struct Context {
    epoch: u64,
    revision: u64,
    tool: Tool,
    index: usize,
    active: bool,
}
impl Context {
    fn capture(app: &App) -> Self {
        Self {
            epoch: app.tab.file_epoch,
            revision: app.tab.revision,
            tool: app.tool,
            index: app.template_index,
            active: app.templates.active,
        }
    }
    fn current(self, app: &App) -> bool {
        self.epoch == app.tab.file_epoch
            && self.revision == app.tab.revision
            && self.tool == app.tool
            && self.index == app.template_index
            && self.active == app.templates.active
            && app.tab.inline_text.is_none()
            && app.tab.atom_text.is_none()
    }
}
struct Operation {
    context: Context,
    previous: Library,
    path: Option<PathBuf>,
    edit: Edit,
}
enum Edit {
    Save {
        editor: Editor,
        name: String,
        category: String,
    },
    Replace {
        index: usize,
        drawing: Box<Document>,
    },
    Anchor {
        index: usize,
        anchor: Anchor,
    },
    Remove(usize),
    Restore(Library),
    Favorite(String),
    Reload,
}
impl Operation {
    fn handles(action: &Action) -> bool {
        matches!(
            action,
            Action::SaveDetails
                | Action::Replace
                | Action::RememberAnchor
                | Action::Remove
                | Action::Restore
                | Action::Favorite(_)
                | Action::Reload
        )
    }
    fn capture(app: &App, action: Action) -> Result<Option<Self>, String> {
        let state = &app.templates;
        let custom_index = || {
            app.template_index
                .checked_sub(LIBRARY.len())
                .ok_or_else(|| {
                    "This is a built-in template. Save a selection to make your own copy."
                        .to_string()
                })
        };
        let edit = match action {
            Action::SaveDetails => {
                let Some(editor) = state.editor.clone() else {
                    return Ok(None);
                };
                Edit::Save {
                    editor,
                    name: state.name.trim().to_owned(),
                    category: state.category.trim().to_owned(),
                }
            }
            Action::Replace => Edit::Replace {
                index: custom_index()?,
                drawing: Box::new(editing::selection(&app.tab.doc, &app.tab.selected)),
            },
            Action::RememberAnchor => Edit::Anchor {
                index: custom_index()?,
                anchor: state.anchor,
            },
            Action::Remove => Edit::Remove(custom_index()?),
            Action::Restore => match state.undo.clone() {
                Some(library) => Edit::Restore(library),
                None => return Ok(None),
            },
            Action::Favorite(index) => Edit::Favorite(
                state
                    .library
                    .get(index)
                    .ok_or("Choose a template")?
                    .id
                    .clone(),
            ),
            Action::Reload => Edit::Reload,
            _ => return Ok(None),
        };
        Ok(Some(Self {
            context: Context::capture(app),
            previous: state.library.clone(),
            path: state.path.clone(),
            edit,
        }))
    }
    fn execute(self) -> Result<Transaction, String> {
        self.execute_with_save(Library::save_checked)
    }

    fn execute_with_save(
        self,
        save: impl FnOnce(&Library, &Path, &Library) -> Result<SaveOutcome, String>,
    ) -> Result<Transaction, String> {
        let mut library = self.previous.clone();
        let mut undo = None;
        let effect = match self.edit {
            Edit::Save {
                editor,
                name,
                category,
            } => match editor {
                Editor::New { drawing, .. } => Effect::Saved(Some(library.add(
                    &name,
                    &category,
                    *drawing,
                    Anchor::Auto,
                )?)),
                Editor::Details(id) => {
                    let template = library
                        .templates
                        .iter_mut()
                        .find(|t| t.id == id)
                        .ok_or("That template is no longer in the library")?;
                    template.name = name;
                    template.group = category;
                    Effect::Saved(None)
                }
                Editor::Import(mut batch) => {
                    for drawing in batch
                        .library
                        .templates
                        .iter_mut()
                        .skip(batch.drawings.start)
                    {
                        if batch.drawings.len() == 1 {
                            drawing.name.clone_from(&name);
                        }
                        drawing.group.clone_from(&category);
                    }
                    let count = library.merge(batch.library)?;
                    let changed = count > 0 || library.favorites != self.previous.favorites;
                    if changed {
                        undo = Some(self.previous.clone());
                    }
                    Effect::Imported { count, changed }
                }
            },
            Edit::Replace { index, drawing } => {
                if drawing.all_ids().is_empty() {
                    return Err("Select the revised drawing to replace this template.".into());
                }
                let template = library
                    .templates
                    .get_mut(index)
                    .ok_or("Choose a custom template")?;
                template.document = *drawing;
                template.smiles.clear();
                template.locants.clear();
                template.anchor = Anchor::Auto;
                undo = Some(self.previous.clone());
                Effect::Updated {
                    remove: false,
                    replace: true,
                }
            }
            Edit::Anchor { index, anchor } => {
                library
                    .templates
                    .get_mut(index)
                    .ok_or("Choose a custom template")?
                    .anchor = anchor;
                undo = Some(self.previous.clone());
                Effect::Updated {
                    remove: false,
                    replace: false,
                }
            }
            Edit::Remove(index) => {
                let id = library
                    .templates
                    .get(index)
                    .ok_or("Choose a custom template")?
                    .id
                    .clone();
                library.templates.remove(index);
                library.favorites.retain(|f| *f != id);
                undo = Some(self.previous.clone());
                Effect::Updated {
                    remove: true,
                    replace: false,
                }
            }
            Edit::Restore(previous) => {
                library = previous;
                Effect::Restored
            }
            Edit::Favorite(id) => {
                if library.favorite(&id) {
                    library.favorites.retain(|f| *f != id);
                } else {
                    library.favorites.push(id);
                }
                Effect::Favorite
            }
            Edit::Reload => {
                library = Library::load(
                    self.path
                        .as_ref()
                        .ok_or("Template storage is unavailable")?,
                )?;
                return Ok(Transaction {
                    context: self.context,
                    library,
                    undo,
                    effect: Effect::Reloaded,
                    release_warning: None,
                });
            }
        };
        let release_warning = if matches!(effect, Effect::Imported { changed: false, .. }) {
            None
        } else if let Some(path) = self.path {
            save(&library, &path, &self.previous)?.release_warning
        } else if cfg!(test) {
            library.validate()?;
            None
        } else {
            return Err("Template storage is unavailable".into());
        };
        Ok(Transaction {
            context: self.context,
            library,
            undo,
            effect,
            release_warning,
        })
    }
}

impl App {
    fn apply_library_transaction(&mut self, transaction: Transaction) {
        let current = transaction.context.current(self);
        let previous_id = self
            .templates
            .library
            .get(self.template_index)
            .map(|t| t.id.clone());
        let state = &mut self.templates;
        state.library = transaction.library;
        // Reopening the same file must not consume the last library undo.
        if !matches!(transaction.effect, Effect::Imported { changed: false, .. }) {
            state.undo = transaction.undo;
        }
        // A cleanup warning follows the committed shared library, even when
        // its originating drawing is no longer the active editing context.
        if let Some(warning) = &transaction.release_warning
            && !state.close_warnings.contains(warning)
        {
            state.close_warnings.push(warning.clone());
        }
        state.notice = transaction.release_warning;
        if !current {
            if matches!(
                transaction.effect,
                Effect::Saved(_) | Effect::Imported { .. }
            ) {
                state.editor = None;
            }
            // The library is shared across drawings, but a completed write must
            // not select a template or change tools in a newer editing context.
            if let Some(index) =
                previous_id.and_then(|id| state.library.iter().position(|t| t.id == id))
            {
                self.template_index = index;
            } else {
                self.template_index = 0;
                state.active = false;
                if self.tool == Tool::Template {
                    self.tool = Tool::Select;
                }
            }
            return;
        }
        if state.collection != "All collections"
            && !state
                .library
                .iter()
                .any(|t| categories(t).any(|name| name == state.collection))
        {
            state.collection = "All collections".into();
        }
        match transaction.effect {
            Effect::Saved(index) => {
                if let Some(index) = index {
                    state.show_list(Filter::Mine);
                    // Back from a new template should show the entry just saved,
                    // even when creation started inside a built-in category.
                    state.remember(self.template_index);
                    self.template_index = index;
                    state.anchor = Anchor::Auto;
                    state.active = true;
                } else {
                    state.editor = None;
                }
                self.status = "Template saved to your library".into();
                self.error = false;
            }
            Effect::Updated { remove, replace } => {
                if remove {
                    state.active = false;
                    self.template_index = 0;
                    self.tool = Tool::Select;
                    state.editor = None;
                }
                if replace {
                    state.anchor = Anchor::Auto;
                }
                self.status = "Library updated · Undo library change is available".into();
                self.error = false;
            }
            Effect::Restored | Effect::Reloaded => {
                state.active = false;
                self.template_index = 0;
                self.tool = Tool::Select;
                if matches!(transaction.effect, Effect::Reloaded) {
                    state.editor = None;
                }
            }
            Effect::Favorite => {}
            Effect::Imported { count, changed } => {
                let favorites_only = matches!(&state.editor, Some(Editor::Import(batch)) if batch.library.templates.is_empty());
                state.show_list(if favorites_only || (changed && count == 0) {
                    Filter::Favorites
                } else {
                    Filter::Mine
                });
                self.status = match count {
                    0 if !changed => "Already in your template library".into(),
                    0 => "Template favorites imported".into(),
                    1 => "Imported 1 new template".into(),
                    _ => format!("Imported {count} new templates"),
                };
                self.error = false;
            }
        }
    }
    pub(super) fn template_action(&mut self, action: Action) -> Task<Message> {
        if matches!(action, Action::InsertQuery) {
            return self.insert_add_query();
        }
        let navigation = matches!(
            &action,
            Action::Browse
                | Action::Forward
                | Action::Collection(_)
                | Action::SearchAll
                | Action::Filter(_)
        );
        let focus_name = matches!(action, Action::BeginSave | Action::EditDetails)
            || matches!(&action, Action::Imported(Ok(Some(batch))) if batch.drawings.len() == 1);
        let previous_query = (navigation || matches!(action, Action::Search(_)))
            .then(|| self.templates.query.clone());
        let reveal = matches!(
            action,
            Action::Browse
                | Action::Forward
                | Action::Collection(_)
                | Action::SearchAll
                | Action::BeginSave
                | Action::EditDetails
                | Action::SaveDetails
                | Action::CancelDetails
                | Action::Remove
                | Action::Restore
                | Action::Imported(Ok(Some(_)) | Err(_))
        );
        if let Err(error) = self.change_library(action) {
            self.templates.notice = Some(error.clone());
            self.status = error;
            self.error = true;
        }
        if previous_query
            .as_ref()
            .is_some_and(|query| query.trim() != self.templates.query.trim())
        {
            self.cancel_add_name();
            self.cancel_add_structure();
        }
        if navigation {
            iced::widget::operation::scroll_to(
                "inspector-content",
                iced::widget::operation::AbsoluteOffset {
                    x: Some(0.),
                    y: Some(self.templates.scroll),
                },
            )
        } else if reveal && self.inspector_open && self.inspector_tab == InspectorTab::Templates {
            let scroll = iced::widget::operation::snap_to(
                "inspector-content",
                iced::widget::operation::RelativeOffset::START,
            );
            if focus_name && self.templates.editor.is_some() {
                scroll.chain(iced::widget::operation::focus("template-name"))
            } else {
                scroll
            }
        } else {
            Task::none()
        }
    }
    pub(super) fn template_finished(
        &mut self,
        serial: u64,
        result: Result<Box<Transaction>, String>,
    ) -> Task<Message> {
        if self.templates.pending != Some(serial) {
            return Task::none();
        }
        self.templates.pending = None;
        if result.is_err() {
            self.cancel_close();
        }
        let current = self
            .templates
            .pending_context
            .take()
            .is_some_and(|context| context.current(self));
        match result {
            Ok(transaction) => self.apply_library_transaction(*transaction),
            Err(error) => {
                self.templates.notice = Some(error.clone());
                if current {
                    self.status = error;
                    self.error = true;
                }
            }
        }
        Task::none()
    }
    pub(super) fn template_close_warning(&mut self) -> Option<Task<Message>> {
        if self.templates.pending_warning.is_some() {
            return Some(Task::none());
        }
        let warning = self.templates.close_warning()?;
        let serial = self.templates.serial;
        // Recovery completion and update_front can both try to finish exit.
        // Keep their gate held until this one native warning is dismissed.
        self.templates.pending_warning = Some(serial);
        #[cfg(target_arch = "wasm32")]
        {
            self.prompt = Some(super::prompt::Prompt::Notice {
                title: WARNING_TITLE.into(),
                text: warning,
                then: Box::new(Message::Templates(Action::WarningAcknowledged(serial))),
            });
            Some(Task::none())
        }
        #[cfg(not(target_arch = "wasm32"))]
        Some(acknowledge_close_warning(serial, warning))
    }
    pub(super) fn template_warning_acknowledged(&mut self, serial: u64) -> Task<Message> {
        if self.templates.pending_warning == Some(serial) {
            self.templates.pending_warning = None;
            self.templates.close_warnings.clear();
        }
        Task::none()
    }
    pub(super) fn template_async(&mut self, action: &Action) -> Option<Task<Message>> {
        if matches!(action, Action::Imported(_)) {
            self.templates.importing = false;
            if matches!(action, Action::Imported(Err(_))) {
                self.cancel_close();
            }
        } else if self.templates.importing {
            self.status = "Opening templates…".into();
            return Some(Task::none());
        }
        if self.templates.pending.is_some() {
            // Serialize library transactions only; canvas editing and unrelated
            // commands remain available while a slow disk write is in flight.
            self.status = "Template library update is in progress".into();
            return Some(Task::none());
        }
        if self.templates.path.is_some() && Operation::handles(action) {
            match Operation::capture(self, action.clone()) {
                Ok(Some(operation)) => {
                    self.templates.serial = self.templates.serial.wrapping_add(1);
                    let serial = self.templates.serial;
                    self.templates.pending = Some(serial);
                    self.templates.pending_context = Some(operation.context);
                    return Some(Task::perform(
                        async move {
                            reshiki::task::spawn_blocking(move || operation.execute().map(Box::new))
                                .await
                                .map_err(|e| e.to_string())
                                .and_then(|r| r)
                        },
                        move |result| Message::Templates(Action::Finished(serial, result)),
                    ));
                }
                Ok(None) => return Some(Task::none()),
                Err(error) => {
                    self.templates.notice = Some(error.clone());
                    self.status = error;
                    self.error = true;
                    return Some(Task::none());
                }
            }
        }
        match action {
            Action::Import => {
                self.templates.importing = true;
                Some(Task::perform(import::pick(self.engine.clone()), |r| {
                    Message::Templates(Action::Imported(r))
                }))
            }
            Action::Export => {
                let library = self.templates.library.clone();
                Some(Task::perform(
                    async move {
                        let Some(path) = super::files::save_path(
                            "Export my templates and favorites",
                            "My templates.reshiki-templates",
                            "reshiki-templates",
                        )
                        .await
                        else {
                            return Ok(None);
                        };
                        let target = path.clone();
                        reshiki::task::spawn_blocking(move || {
                            super::files::write(&target, &library.to_bytes()?)
                        })
                        .await
                        .map_err(|e| e.to_string())??;
                        Ok(Some(super::figure_export::Saved {
                            path,
                            details: vec![],
                            recent: None,
                        }))
                    },
                    Message::Exported,
                ))
            }
            _ => None,
        }
    }
    fn change_library(&mut self, action: Action) -> Result<(), String> {
        let state = &mut self.templates;
        match action {
            Action::Browse => {
                let current = state.location(self.template_index);
                if let Some(previous) = state.back.pop_back() {
                    if state.forward.len() >= 64 {
                        state.forward.pop_front();
                    }
                    state.forward.push_back(current);
                    state.restore_location(previous, &mut self.template_index);
                } else if state.active {
                    state.active = false;
                    state.editor = None;
                } else {
                    state.query.clear();
                    state.collection = "All collections".into();
                    state.filter = Filter::All;
                }
                self.tool = if state.active {
                    Tool::Template
                } else {
                    Tool::Select
                };
            }
            Action::Forward => {
                if let Some(next) = state.forward.pop_back() {
                    if state.back.len() >= 64 {
                        state.back.pop_front();
                    }
                    state.back.push_back(state.location(self.template_index));
                    state.restore_location(next, &mut self.template_index);
                    self.tool = if state.active {
                        Tool::Template
                    } else {
                        Tool::Select
                    };
                }
            }
            Action::Search(s) => state.query = s,
            Action::AddMenu(open) => state.add_menu_open = open,
            Action::InsertQuery => {}
            Action::SearchAll => {
                state.remember(self.template_index);
                state.collection = "All collections".into();
                state.active = false;
                self.tool = Tool::Select;
            }
            Action::Filter(f) => {
                if state.filter == f {
                    return Ok(());
                }
                state.remember(self.template_index);
                state.filter = f;
                state.collection = "All collections".into();
            }
            Action::Collection(s) => {
                state.remember(self.template_index);
                state.collection = s;
                state.query.clear();
                state.filter = Filter::All;
                state.active = false;
                self.tool = Tool::Select;
            }
            Action::Name(s) => state.name = s,
            Action::Category(s) => state.category = s,
            Action::Repeat(on) => state.repeat = on,
            Action::Connection(mode) => {
                state.connection = mode;
                if matches!(
                    (mode, state.anchor),
                    (Connection::FuseBond, Anchor::Atom(_))
                        | (
                            Connection::Connect | Connection::ShareAtom,
                            Anchor::Bond(..)
                        )
                ) {
                    state.anchor = Anchor::Auto;
                }
                self.tool = Tool::Template;
            }
            Action::Anchor(anchor) => {
                if state
                    .library
                    .get(self.template_index)
                    .is_some_and(|t| anchor.valid(&t.document))
                {
                    state.anchor = anchor;
                    if matches!(anchor, Anchor::Bond(..)) {
                        state.connection = Connection::FuseBond;
                    } else if matches!(anchor, Anchor::Atom(_))
                        && state.connection == Connection::FuseBond
                    {
                        state.connection = Connection::Connect;
                    }
                    self.tool = Tool::Template;
                }
            }
            Action::BeginSave => {
                let whole = self.tab.selected.is_empty();
                let doc = if whole {
                    editing::selection(&self.tab.doc, &self.tab.doc.all_ids())
                } else {
                    editing::selection(&self.tab.doc, &self.tab.selected)
                };
                if doc.all_ids().is_empty() {
                    return Err(
                        "Select a fragment, caption or graphic to save as a template.".into(),
                    );
                }
                doc.validate()?;
                state.begin_draft(doc, whole);
                let _ = self.show_inspector_tab(InspectorTab::Templates);
            }
            Action::EditDetails => {
                let t = state
                    .library
                    .get(self.template_index)
                    .ok_or("Choose a template")?;
                state.name = t.name.clone();
                state.category = t.group.clone();
                state.editor = Some(Editor::Details(t.id.clone()));
            }
            Action::CancelDetails => {
                state.editor = None;
            }
            Action::Imported(result) => {
                if let Some(batch) = result? {
                    state.notice = None;
                    state.name = match batch.library.templates.get(batch.drawings.clone()) {
                        Some([drawing]) => drawing.name.clone(),
                        _ => String::new(),
                    };
                    state.category = "My templates".into();
                    state.editor = Some(Editor::Import(batch));
                }
            }
            Action::SaveDetails
            | Action::Replace
            | Action::RememberAnchor
            | Action::Remove
            | Action::Restore
            | Action::Favorite(_)
            | Action::Reload => {
                if let Some(operation) = Operation::capture(self, action)? {
                    let transaction = operation.execute()?;
                    self.apply_library_transaction(transaction);
                }
            }
            Action::Finished(..) | Action::WarningAcknowledged(_) => {}
            Action::Import | Action::Export => {}
        }
        Ok(())
    }
    pub(super) fn scroll_templates(&mut self, y: f32) {
        if self.inspector_tab == InspectorTab::Templates && y.is_finite() {
            self.templates.scroll = y.max(0.);
        }
    }
    pub(super) fn navigate_templates(&mut self, forward: bool) -> Task<Message> {
        if self.inspector_open && self.inspector_tab == InspectorTab::Templates {
            if self.templates.editor.is_some() {
                return if forward {
                    Task::none()
                } else {
                    self.template_message(Action::CancelDetails)
                };
            }
            return self.template_action(if forward {
                Action::Forward
            } else {
                Action::Browse
            });
        }
        Task::none()
    }
    pub(super) fn template_message(&mut self, action: Action) -> Task<Message> {
        if !matches!(action, Action::AddMenu(_)) {
            self.templates.add_menu_open = false;
        }
        if let Some(task) = self.template_async(&action) {
            return task;
        }
        self.template_action(action)
    }
    pub(super) fn insert_template(&mut self, index: usize) {
        if self.templates.library.get(index).is_some() {
            self.cancel_add_name();
            self.cancel_add_structure();
            if !self.templates.active || self.template_index != index {
                self.templates.remember(self.template_index);
            }
        }
        if let Some(template) = self.templates.library.get(index) {
            if !self.templates.active || self.template_index != index {
                self.templates.anchor = template.anchor;
                if matches!(template.anchor, reshiki::templates::Anchor::Bond(..)) {
                    self.templates.connection = reshiki::templates::Connection::FuseBond;
                } else if matches!(template.anchor, reshiki::templates::Anchor::Atom(_))
                    && self.templates.connection == reshiki::templates::Connection::FuseBond
                {
                    self.templates.connection = reshiki::templates::Connection::Connect;
                }
            }
            self.template_index = index;
            self.templates.active = true;
            self.tool = Tool::Template;
            self.error = false;
            self.status = if template.is_layout() {
                format!("{} · Click to place · Esc cancels", template.name)
            } else {
                format!(
                    "{} · {} · Esc cancels",
                    template.name, self.templates.connection
                )
            };
        }
    }
}

const WARNING_TITLE: &str = "Templates saved with a warning";

/// The inspector notice would disappear on close; retain the successful save
/// and let its existing close/restart intent continue after a native warning.
#[cfg(not(target_arch = "wasm32"))]
fn acknowledge_close_warning(serial: u64, warning: String) -> Task<Message> {
    iced::window::latest().then(move |window| {
        let dialog = rfd::AsyncMessageDialog::new()
            .set_level(rfd::MessageLevel::Warning)
            .set_title(WARNING_TITLE)
            .set_description(warning.clone())
            .set_buttons(rfd::MessageButtons::Ok);
        let acknowledged = move |_| Message::Templates(Action::WarningAcknowledged(serial));
        match window {
            Some(id) => iced::window::run(id, move |window| dialog.set_parent(&window).show())
                .then(move |answer| Task::perform(answer, acknowledged)),
            _ => Task::perform(dialog.show(), acknowledged),
        }
    })
}

/// Mouse buttons used by browsers, including native macOS auxiliary button codes.
pub fn navigation_event(event: &iced::Event) -> Option<bool> {
    use iced::mouse;
    match event {
        iced::Event::Mouse(mouse::Event::ButtonPressed(
            mouse::Button::Back | mouse::Button::Other(3),
        )) => Some(false),
        iced::Event::Mouse(mouse::Event::ButtonPressed(
            mouse::Button::Forward | mouse::Button::Other(4),
        )) => Some(true),

        _ => None,
    }
}

#[cfg(test)]
mod navigation_tests;
