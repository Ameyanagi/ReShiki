//! Figure export preserves drawable content independently of molecular validation.
use super::{App, Message};
use iced::Task;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Origin {
    Drawing,
    Selection,
    Other,
}

#[derive(Debug, Clone)]
pub struct Saved {
    pub path: PathBuf,
    pub details: Vec<String>,
    pub recent: Option<Recent>,
}

/// The last successful picture export. Its destination belongs to the drawing
/// that chose it; a new drawing only inherits the dialog's starting folder.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Recent {
    path: PathBuf,
    recipe: Recipe,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Recipe {
    format: String,
    pages: bool,
    editable: bool,
    background: crate::appearance::Background,
    custom_background: [u8; 3],
    dpi: crate::appearance::Dpi,
    svg_live_text: bool,
    source: Option<PathBuf>,
    #[serde(skip)]
    origin: Option<(super::document_tab::TabId, u64)>,
}

/// Resolved once for the inspector. A write or Save as always checks again.
pub(super) struct SourceHint {
    epoch: u64,
    path: PathBuf,
    resolved: Option<PathBuf>,
}

impl Recipe {
    fn format(&self) -> Option<&'static str> {
        match self.format.as_str() {
            "png" => Some("png"),
            "pdf" => Some("pdf"),
            "svg" => Some("svg"),
            "svg-office" => Some("svg-office"),
            #[cfg(windows)]
            "emf" => Some("emf"),
            _ => None,
        }
    }
    fn belongs_to(&self, tab: &super::document_tab::DocumentTab) -> bool {
        self.belongs_to_platform(tab, cfg!(target_arch = "wasm32"))
    }
    fn belongs_to_platform(&self, tab: &super::document_tab::DocumentTab, browser: bool) -> bool {
        if self.origin == Some((tab.id, tab.file_epoch)) {
            return true;
        }
        let (Some(source), Some(path)) = (&self.source, &tab.path) else {
            return false;
        };
        if browser || !source.is_absolute() {
            return false;
        }
        let mut cached = tab.export_source.borrow_mut();
        let hint = match cached.as_ref() {
            Some(hint) if hint.epoch == tab.file_epoch && hint.path == *path => hint,
            _ => cached.insert(SourceHint {
                epoch: tab.file_epoch,
                path: path.clone(),
                resolved: source_identity(path),
            }),
        };
        hint.resolved.as_ref() == Some(source)
    }
}

/// Relative startup paths mean different drawings in different working
/// directories. Remember their resolved identity, never the spelling alone.
fn source_identity(path: &Path) -> Option<PathBuf> {
    #[cfg(test)]
    SOURCE_LOOKUPS.set(SOURCE_LOOKUPS.get() + 1);
    if path.is_absolute() {
        source_identity_in(path, Path::new(""))
    } else {
        source_identity_in(path, &std::env::current_dir().ok()?)
    }
}

#[cfg(test)]
std::thread_local! {
    static SOURCE_LOOKUPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn source_identity_in(path: &Path, directory: &Path) -> Option<PathBuf> {
    let path = directory.join(path);
    path.canonicalize()
        .or_else(|_| std::path::absolute(path))
        .ok()
}

impl Recent {
    fn settings_path() -> Result<PathBuf, String> {
        Ok(reshiki::compatibility::data_directory_location()?
            .path
            .join("recent-export.json"))
    }
    pub(super) fn load() -> Option<Self> {
        if cfg!(test) {
            return None;
        }
        Self::load_from(&Self::settings_path().ok()?)
    }
    fn load_from(path: &Path) -> Option<Self> {
        let mut recent: Self = serde_json::from_slice(&reshiki::storage::read(path).ok()?).ok()?;
        // A relative source from an older record has lost its original cwd.
        // Keep the folder hint, but do not authorize rewriting its target.
        if recent
            .recipe
            .source
            .as_ref()
            .is_some_and(|source| !source.is_absolute())
        {
            recent.recipe.source = None;
        }
        recent.recipe.format()?;
        if !cfg!(target_arch = "wasm32") && !recent.path.is_absolute() {
            return None;
        }
        Some(recent)
    }
    fn save(&self) -> Result<(), String> {
        if cfg!(test) {
            return Ok(());
        }
        self.save_to(&Self::settings_path()?)
    }
    fn save_to(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            reshiki::storage::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        reshiki::storage::write_atomic(path, &serde_json::to_vec(self).map_err(|e| e.to_string())?)
    }
    pub(super) fn label(&self) -> String {
        let name = self.path.file_name().unwrap_or_default().to_string_lossy();
        let format = super::export_format_label(&self.recipe.format);
        let options = if self.recipe.format == "png" {
            format!("{format} · up to {} dpi", self.recipe.dpi.get())
        } else if self.recipe.pages {
            format!("{format} · all pages")
        } else {
            format
        };
        format!("Export again: {name} ({options})")
    }
}

#[derive(Debug, Clone, Copy)]
pub enum Kind {
    Figure,
    Structure,
    Nmr,
    Xtb,
    Irc,
    Ir,
    Uv,
}

#[derive(Debug, Clone)]
pub struct Prepared {
    pub bytes: Vec<u8>,
    pub format: &'static str,
    /// The suggested file name: the drawing's name, or "Molecule" while untitled.
    pub name: String,
    pub details: Vec<String>,
    pub kind: Kind,
    pub(super) origin: Origin,
    recipe: Option<Recipe>,
    directory: Option<PathBuf>,
}

fn extension(format: &'static str) -> &'static str {
    match format {
        "svg-office" => "svg",
        format => format,
    }
}

impl Prepared {
    pub(super) fn new(
        bytes: Vec<u8>,
        format: &'static str,
        stem: Option<String>,
        details: Vec<String>,
        kind: Kind,
    ) -> Self {
        let name = format!(
            "{}.{}",
            stem.as_deref().unwrap_or("Molecule"),
            extension(format)
        );
        Self {
            bytes,
            format,
            name,
            details,
            kind,
            origin: Origin::Other,
            recipe: None,
            directory: None,
        }
    }

    pub(super) fn start(self) -> Task<Message> {
        if cfg!(target_arch = "wasm32") {
            Task::done(Message::ExportReady(self))
        } else {
            let name = self.name.clone();
            self.save(name)
        }
    }

    pub(super) fn completed(self, result: Result<Option<PathBuf>, String>) -> Message {
        let result = match result {
            Err(error) if matches!(self.kind, Kind::Figure | Kind::Structure) => {
                return Message::FileFeedback(super::files::feedback::Action::ExportWriteFailed(
                    error,
                    std::sync::Arc::new(self),
                ));
            }
            result => result,
        };
        let result = result.map(|path| {
            path.map(|path| Saved {
                recent: self.recipe.map(|recipe| Recent {
                    path: path.clone(),
                    recipe,
                }),
                path,
                details: self.details,
            })
        });
        match self.kind {
            Kind::Figure => Message::FigureExported(result),
            Kind::Structure => Message::Exported(result),
            Kind::Nmr => Message::Nmr(super::nmr::Action::Exported(
                result.map(|saved| saved.map(|saved| saved.path)),
            )),
            Kind::Xtb => Message::Xtb(super::xtb::Action::Palette(
                super::xtb::palette::Action::Exported(result),
            )),
            Kind::Irc => Message::Xtb(super::xtb::Action::Palette(
                super::xtb::palette::Action::IrcExported(result),
            )),
            Kind::Ir => Message::Xtb(super::xtb::Action::Palette(
                super::xtb::palette::Action::IrExported(
                    result.map(|saved| saved.map(|saved| saved.path)),
                ),
            )),
            Kind::Uv => Message::Xtb(super::xtb::Action::Palette(
                super::xtb::palette::Action::UvExported(result),
            )),
        }
    }

    /// Reuse an explicitly named destination; unlike normal Export this has no
    /// file dialog. Browsers start another download under the remembered name.
    fn save_again(self, path: PathBuf) -> Task<Message> {
        Task::perform(
            async move {
                let result = super::files::write(&path, &self.bytes).map(|()| Some(path));
                self.completed(result)
            },
            std::convert::identity,
        )
    }

    pub(super) fn save(self, name: String) -> Task<Message> {
        Task::perform(
            async move {
                let title = match self.kind {
                    Kind::Nmr => "Export predicted NMR shifts".into(),
                    Kind::Xtb => "Export calculation results".into(),
                    Kind::Ir => "Export IR spectrum".into(),
                    Kind::Uv => "Export UV-Vis spectrum".into(),
                    Kind::Irc => "Export IRC (XYZ)".into(),
                    _ => format!("Export {}", super::export_format_label(self.format)),
                };
                let result = super::files::save_bytes(
                    &title,
                    &name,
                    extension(self.format),
                    &self.bytes,
                    self.directory.as_deref(),
                )
                .await;
                self.completed(result)
            },
            std::convert::identity,
        )
    }
}

impl App {
    /// The browser asks for a name only while the drawing is untitled.
    pub(super) fn export_ready(&mut self, export: Prepared, browser: bool) -> Task<Message> {
        let name = export.name.clone();
        if browser && self.tab.path.is_none() && self.prompt.is_none() {
            self.prompt = Some(super::prompt::Prompt::Download {
                name,
                action: super::prompt::Download::Export {
                    tab: self.tab.id,
                    export,
                },
            });
            return self.focus_download_name();
        }
        export.save(name)
    }

    pub(super) fn export_figure(
        &mut self,
        format: &'static str,
        pages: bool,
        editable: bool,
    ) -> Task<Message> {
        self.export_figure_background(
            format,
            pages,
            editable,
            self.appearance.export_background,
            if pages {
                Origin::Other
            } else {
                Origin::Drawing
            },
        )
    }

    pub(super) fn selection_picture_message(&self) -> Message {
        Message::ExportSelectionFigure(self.tab.inspector_ui.figure.code(), self.export_editable())
    }

    pub(super) fn picture_export_enabled(&self) -> bool {
        !self.tab.busy && self.figure_exporting.is_none()
    }

    pub(super) fn export_panel_figure(
        &mut self,
        format: &'static str,
        editable: bool,
        selection_only: bool,
    ) -> Task<Message> {
        if !self.picture_export_enabled() || (selection_only && self.tab.selected.is_empty()) {
            return Task::none();
        }
        let origin = if selection_only {
            Origin::Selection
        } else {
            Origin::Drawing
        };
        self.export_figure_background(
            format,
            false,
            editable,
            self.export_picture_background(),
            origin,
        )
    }

    fn export_figure_background(
        &mut self,
        format: &'static str,
        pages: bool,
        editable: bool,
        background: crate::appearance::Background,
        origin: Origin,
    ) -> Task<Message> {
        if self.figure_exporting.is_some() {
            return Task::none();
        }
        self.figure_exporting = Some(origin);
        self.error = false;
        let label = super::export_format_label(format);
        self.status = format!("Preparing {label} export…");
        self.prepare_figure_background(format, pages, editable, background, origin)
            .then(|result| match result {
                Ok(export) => export.start(),
                Err(error) => Task::done(Message::FigureExported(Err(error))),
            })
    }

    #[cfg(test)]
    fn prepare_figure(
        &self,
        format: &'static str,
        pages: bool,
        editable: bool,
    ) -> Task<Result<Prepared, String>> {
        self.prepare_figure_background(
            format,
            pages,
            editable,
            self.appearance.export_background,
            Origin::Other,
        )
    }

    fn prepare_figure_background(
        &self,
        format: &'static str,
        pages: bool,
        editable: bool,
        background: crate::appearance::Background,
        origin: Origin,
    ) -> Task<Result<Prepared, String>> {
        let recipe = Recipe {
            format: format.into(),
            pages,
            editable,
            background,
            custom_background: self.appearance.custom_background,
            dpi: self.appearance.export_dpi,
            svg_live_text: self.appearance.export_svg_live_text,
            source: if cfg!(target_arch = "wasm32") {
                None
            } else {
                self.tab.path.as_deref().and_then(source_identity)
            },
            origin: Some((self.tab.id, self.tab.file_epoch)),
        };
        self.prepare_recipe(recipe, origin)
    }

    fn prepare_recipe(&self, recipe: Recipe, origin: Origin) -> Task<Result<Prepared, String>> {
        let Some(format) = recipe.format() else {
            return Task::done(Err("This export format is unavailable.".into()));
        };
        let render_format = if format == "svg" && !recipe.svg_live_text {
            "svg-office"
        } else {
            format
        };
        let selection = (origin == Origin::Selection).then(|| self.tab.selected.clone());
        let doc = self
            .tab
            .xtb
            .orbitals
            .export_snapshot(self.tab.doc.clone(), selection.as_deref());
        let engine = self.engine.clone();
        let mut stem = self.export_stem();
        if selection.is_some() {
            stem = Some(format!(
                "{}-selection",
                stem.as_deref().unwrap_or("Molecule")
            ));
        }
        let background = recipe.background.paper(recipe.custom_background);
        let dpi = recipe.dpi.get();
        let pages = recipe.pages;
        let editable = recipe.editable;
        let directory = self
            .recent_export
            .as_ref()
            .and_then(|recent| recent.path.parent())
            .map(Path::to_path_buf);
        Task::perform(
            async move {
                // Let the busy status paint before serialization or a local fallback.
                #[cfg(target_arch = "wasm32")]
                crate::web::after_paint().await;
                #[cfg(target_arch = "wasm32")]
                use reshiki::browser_render::publication_scoped;
                #[cfg(not(target_arch = "wasm32"))]
                use reshiki::export::publication_scoped;
                let p = publication_scoped(
                    &engine,
                    doc,
                    selection.as_deref(),
                    render_format,
                    pages,
                    editable,
                    background,
                    dpi,
                    reshiki::export::FILE_PIXELS,
                )
                .await?;
                let mut prepared = Prepared::new(p.bytes, format, stem, p.details, Kind::Figure);
                prepared.origin = origin;
                // A selection belongs to this click, not to a repeat target.
                prepared.recipe = selection.is_none().then_some(recipe);
                prepared.directory = directory;
                Ok::<_, String>(prepared)
            },
            std::convert::identity,
        )
    }

    pub(super) fn repeat_export(&self) -> Option<&Recent> {
        self.recent_export
            .as_ref()
            .filter(|recent| recent.recipe.belongs_to(&self.tab))
    }

    // External changes (e.g. a redirected symlink) need not change the tab.
    fn checked_repeat_export(&mut self) -> Option<Recent> {
        self.tab.export_source.take();
        self.repeat_export().cloned()
    }

    pub(super) fn export_again(&mut self) -> Task<Message> {
        if self.tab.busy || self.figure_exporting.is_some() {
            return Task::none();
        }
        let Some(recent) = self.checked_repeat_export() else {
            return Task::none();
        };
        self.figure_exporting = Some(Origin::Drawing);
        self.error = false;
        self.status = "Preparing export…".into();
        let mut recipe = recent.recipe;
        recipe.origin = Some((self.tab.id, self.tab.file_epoch));
        recipe.source = if cfg!(target_arch = "wasm32") {
            None
        } else {
            self.tab.path.as_deref().and_then(source_identity)
        };
        self.prepare_recipe(recipe, Origin::Drawing)
            .then(move |result| {
                let path = recent.path.clone();
                match result {
                    Ok(export) => export.save_again(path),
                    Err(error) => Task::done(Message::FigureExported(Err(error))),
                }
            })
    }

    /// A successful Save as names the same drawing; retain its repeat target.
    /// An unrelated tab cannot take ownership of the previous export.
    pub(super) fn rebind_recent_export(&mut self, path: &Path) -> Result<(), String> {
        let Some(mut recent) = self.checked_repeat_export() else {
            return Ok(());
        };
        recent.recipe.origin = Some((self.tab.id, self.tab.file_epoch));
        recent.recipe.source = if cfg!(target_arch = "wasm32") {
            None
        } else {
            source_identity(path)
        };
        self.remember_export(recent)
    }

    fn remember_completed_export(&mut self, mut recent: Recent) -> Result<(), String> {
        // Save as may finish while this picture is still being prepared.
        if recent.recipe.origin == Some((self.tab.id, self.tab.file_epoch)) {
            recent.recipe.source = if cfg!(target_arch = "wasm32") {
                None
            } else {
                self.tab.path.as_deref().and_then(source_identity)
            };
        }
        self.remember_export(recent)
    }

    pub(super) fn remember_export(&mut self, recent: Recent) -> Result<(), String> {
        let remembered = recent.save();
        self.recent_export = Some(recent);
        remembered
    }

    pub(super) fn figure_exported(&mut self, result: Result<Option<Saved>, String>) {
        self.figure_exporting = None;
        match result {
            Ok(Some(saved)) => {
                self.file_export_succeeded(&saved.path);
                self.status = super::files::export_status(
                    &saved.path,
                    &saved.details,
                    cfg!(target_arch = "wasm32"),
                );
                self.error = false;
                if let Some(recent) = saved.recent
                    && self.remember_completed_export(recent).is_err()
                {
                    self.status
                        .push_str(" · Could not remember export settings");
                }
            }
            Ok(None) => {
                self.status = "Export canceled".into();
                self.error = false;
            }
            Err(error) => {
                self.file_export_failed(&error, None);
                self.status = error;
                self.error = true;
            }
        }
    }
}

#[cfg(test)]
mod tests;
