//! Theme picker and portable library, independent of journal drawing styles.
use super::{App, Message};
use crate::appearance::ColorThemeDefault;
use iced::Task;
use reshiki::{
    canvas_theme::{CanvasTheme, ColorTheme},
    theme_files::{self, ThemeFile},
};
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Choice {
    Builtin(ColorTheme),
    Library { id: String, name: String },
    Manage,
}
impl std::fmt::Display for Choice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Builtin(theme) => theme.fmt(f),
            Self::Library { name, .. } => f.write_str(name),
            Self::Manage => f.write_str("Manage themes…"),
        }
    }
}
#[derive(Debug, Clone)]
pub enum Action {
    Choose(Choice),
    Import,
    Loaded(u64, u64, Result<Option<Box<ThemeFile>>, String>),
    Saved(Result<bool, String>),
}
#[derive(Default)]
pub struct State {
    themes: Vec<ThemeFile>,
    pub(super) serial: u64,
    pub(super) editor: Option<super::theme_generator::Editor>,
    /// Drafts with unsaved edits, left by closing the editor or opening another
    /// theme in it. Each stays until it is resumed or its theme is deleted.
    pub(super) set_aside: Vec<super::theme_generator::Editor>,
    /// Fail the next library writes, as a full or read-only disk does.
    #[cfg(test)]
    pub(super) fail_writes: bool,
}
pub(super) fn directory() -> Result<PathBuf, String> {
    let root = reshiki::compatibility::data_directory_location()?.path;
    Ok(root.join("themes"))
}
impl State {
    pub(super) fn themes(&self) -> &[ThemeFile] {
        &self.themes
    }
    pub fn load() -> Self {
        let mut state = Self::default();
        if !cfg!(test)
            && let Ok(dir) = directory()
        {
            state.load_from(&dir);
        }
        state
    }
    /// Read the library again after another browser tab changed it, keeping
    /// the open theme editor.
    #[cfg(target_arch = "wasm32")]
    pub(super) fn reload(&mut self) {
        let loaded = Self::load();
        self.themes = loaded.themes;
    }
    fn load_from(&mut self, dir: &std::path::Path) {
        let Ok(entries) = reshiki::storage::read_dir(dir) else {
            return;
        };
        let mut themes: Vec<_> = entries
            .into_iter()
            .filter(|p| p.extension().is_some_and(|x| x == "reshiki-theme"))
            .filter_map(|p| theme_files::load(&p).ok().map(|t| (p, t)))
            .collect();
        // Canonical app saves win over older, manually named files with the same ID.
        themes.sort_by_key(|(p, t)| (p.file_stem().is_some_and(|s| s == t.id.as_str()), p.clone()));
        for (_, theme) in themes {
            self.insert(theme);
        }
    }
    pub(super) fn persist(&mut self, theme: ThemeFile) -> Result<(), String> {
        #[cfg(test)]
        if self.fail_writes {
            return Err("The disk is full".into());
        }
        if !cfg!(test) {
            let dir = directory()?;
            reshiki::storage::create_dir_all(&dir).map_err(|e| e.to_string())?;
            theme_files::save(&dir.join(format!("{}.reshiki-theme", theme.id)), &theme)?;
        }
        self.insert(theme);
        Ok(())
    }
    pub(super) fn remove(&mut self, id: &str) -> Result<(), String> {
        if !self.themes.iter().any(|t| t.id == id) {
            return Err("Theme is not in the library".into());
        }
        #[cfg(test)]
        if self.fail_writes {
            return Err("The disk is full".into());
        }
        if !cfg!(test) {
            self.archive_from(&directory()?, id)?;
        }
        self.themes.retain(|t| t.id != id);
        Ok(())
    }
    /// Archive only validated library files with the selected ID. Original imports
    /// and embedded document snapshots are never touched. Keep a recoverable copy.
    fn archive_from(&self, dir: &std::path::Path, id: &str) -> Result<(), String> {
        let entries = match reshiki::storage::read_dir(dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e.to_string()),
        };
        let paths: Vec<_> = entries
            .into_iter()
            .filter(|p| p.extension().is_some_and(|x| x == "reshiki-theme"))
            .filter(|p| theme_files::load(p).is_ok_and(|t| t.id == id))
            .collect();
        if paths.is_empty() {
            return Ok(());
        }
        let stamp = iced::time::SystemTime::now()
            .duration_since(iced::time::SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let archive = dir.join(".deleted").join(stamp.to_string());
        reshiki::storage::create_dir_all(&archive).map_err(|e| e.to_string())?;
        let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
        for path in paths {
            let dest = archive.join(path.file_name().ok_or("Invalid library filename")?);
            if let Err(e) = reshiki::storage::rename(&path, &dest) {
                for (old, new) in moved.iter().rev() {
                    let _ = reshiki::storage::rename(new, old);
                }
                return Err(format!("Could not remove theme: {e}"));
            }
            moved.push((path, dest));
        }
        Ok(())
    }
    pub(super) fn insert(&mut self, theme: ThemeFile) {
        self.themes.retain(|t| t.id != theme.id);
        self.themes.push(theme);
        self.themes
            .sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
    }
}
pub(super) async fn pick_import() -> Result<Option<ThemeFile>, String> {
    let filter = ("ReShiki theme", &["reshiki-theme", "json"][..]);
    let Some(file) = super::files::pick("Import color theme", Some(filter), false, |_| {
        theme_files::LIMIT as u64
    })
    .await?
    .pop() else {
        return Ok(None);
    };
    reshiki::task::spawn_blocking(move || theme_files::from_bytes(&file.contents))
        .await
        .map_err(|e| e.to_string())?
        .map(Some)
}

impl App {
    /// A library choice follows renames and disappears when the theme is removed.
    pub(super) fn sync_theme_preferences(&mut self) -> bool {
        let mut changed = false;
        for choice in [
            &mut self.appearance.default_color_theme,
            &mut self.appearance.last_color_theme,
        ] {
            if let Some(ColorThemeDefault::Library { id, name }) = choice {
                match self.theme_library.themes.iter().find(|t| t.id == *id) {
                    Some(theme) if theme.name == *name => continue,
                    Some(theme) => name.clone_from(&theme.name),
                    None => *choice = None,
                }
                changed = true;
            }
        }
        changed
    }

    pub(super) fn theme_choices(&self) -> (Vec<Choice>, Choice) {
        let mut choices: Vec<_> = ColorTheme::ALL.into_iter().map(Choice::Builtin).collect();
        choices.extend(self.theme_library.themes.iter().map(|t| Choice::Library {
            id: t.id.clone(),
            name: t.name.clone(),
        }));
        let selected = self.tab.doc.custom_theme.as_ref().map_or(
            Choice::Builtin(self.tab.doc.color_theme),
            |t| Choice::Library {
                id: t.id.clone(),
                name: t.name.clone(),
            },
        );
        // A document may retain a deleted theme; show its name as selected,
        // without adding that embedded snapshot back to the saved library menu.
        choices.push(Choice::Manage);
        (choices, selected)
    }
    pub(super) fn theme_file_action(&mut self, action: Action) -> Task<Message> {
        match action {
            Action::Choose(Choice::Manage) => {
                return self.theme_generator_action(super::theme_generator::Action::Open);
            }
            Action::Choose(Choice::Builtin(theme)) => {
                return self.update(Message::ColorTheme(theme));
            }
            Action::Choose(Choice::Library { id, .. }) => {
                let theme = self
                    .theme_library
                    .themes
                    .iter()
                    .find(|t| t.id == id)
                    .cloned()
                    .or_else(|| {
                        self.tab
                            .doc
                            .custom_theme
                            .as_deref()
                            .filter(|t| t.id == id)
                            .cloned()
                    });
                if let Some(theme) = theme {
                    self.apply_theme_file(theme);
                }
            }
            Action::Import => {
                if self.theme_library.editor.is_none() {
                    return Task::none();
                }
                self.theme_library.serial = self.theme_library.serial.wrapping_add(1);
                let (epoch, serial) = (self.tab.file_epoch, self.theme_library.serial);
                return Task::perform(pick_import(), move |result| {
                    Message::ThemeFile(Action::Loaded(
                        epoch,
                        serial,
                        result.map(|theme| theme.map(Box::new)),
                    ))
                });
            }
            Action::Loaded(epoch, serial, result) => {
                if epoch != self.tab.file_epoch || serial != self.theme_library.serial {
                    return Task::none();
                }
                match result {
                    Ok(Some(theme)) => {
                        self.review_imported_theme(*theme);
                    }
                    Ok(None) => {}
                    Err(e) => {
                        self.status = e;
                        self.error = true;
                    }
                }
            }
            Action::Saved(result) => match result {
                Ok(true) => {
                    self.status = "Theme exported · Includes light and dark palettes".into();
                    self.error = false;
                }
                Ok(false) => {}
                Err(e) => {
                    self.status = e;
                    self.error = true;
                }
            },
        }
        Task::none()
    }
    pub(super) fn apply_theme_file(&mut self, theme: ThemeFile) -> bool {
        if !self.finish_inline(true) {
            return false;
        }
        let id = theme.id.clone();
        let name = theme.name.clone();
        let before = self.tab.doc.clone();
        match theme.apply(&mut self.tab.doc) {
            Ok(()) => {
                self.error = false;
                self.changed(before);
                self.sync_color_input();
                if self.error {
                    return false;
                }
                self.status = format!("{name} theme · Light and dark palettes loaded");
                if self.theme_library.themes.iter().any(|theme| theme.id == id) {
                    self.sync_theme_preferences();
                    self.remember_color_theme(ColorThemeDefault::Library { id, name });
                }
                true
            }
            Err(e) => {
                self.status = e;
                self.error = true;
                false
            }
        }
    }
    /// Save an edited theme to the library, use it in the current drawing as one
    /// Undo step, and start future drawings with it. Unlike choosing a theme,
    /// this keeps colors the user set on individual objects. Nothing changes
    /// unless the library file was written.
    pub(super) fn save_theme(&mut self, theme: ThemeFile) -> bool {
        if !self.finish_inline(true) {
            return false;
        }
        let mut themed = reshiki::document::Document::default();
        if let Err(error) = theme
            .clone()
            .apply(&mut themed)
            .and_then(|()| self.theme_library.persist(theme.clone()))
        {
            self.status = format!("Could not save theme: {error}");
            self.error = true;
            return false;
        }
        let before = self.tab.doc.clone();
        self.tab.doc.color_theme = themed.color_theme;
        self.tab.doc.custom_theme = themed.custom_theme;
        self.tab.doc.require_version(themed.version);
        self.error = false;
        self.changed(before);
        self.sync_color_input();
        if self.error {
            return false;
        }
        let ThemeFile { id, name, .. } = theme;
        let choice = ColorThemeDefault::Library { id, name };
        self.appearance.default_color_theme = Some(choice.clone());
        self.appearance.last_color_theme = Some(choice);
        self.save_preference(
            super::settings_page::Section::Appearance,
            "default color theme",
        );
        true
    }
    /// Save hues edited from the drawing, which must still have its original
    /// theme. A library theme is updated from its latest version, so colors
    /// saved since the drawing took its copy stay; any other becomes a new theme.
    /// All hues are taken, as the user saw and accepted them.
    pub(in crate::app) fn save_edited_hues(&mut self, hues: reshiki::palette::Hues) -> bool {
        use super::theme_generator::{fresh_id, unique_name, with_hues};
        if hues == reshiki::palette::Hues::of(&self.tab.doc) {
            return true;
        }
        let library = self.theme_library.themes();
        let embedded = self.tab.doc.custom_theme.as_ref();
        let latest = embedded.and_then(|theme| library.iter().find(|t| t.id == theme.id));
        let theme = latest.cloned().unwrap_or_else(|| {
            let mut theme = ThemeFile::capture(&self.tab.doc);
            theme.id = fresh_id();
            theme.name = if embedded.is_some() {
                unique_name(&theme.name, library)
            } else {
                unique_name(&format!("{} · custom hues", theme.name), library)
            };
            theme
        });
        let theme = with_hues(theme, hues);
        let (id, name) = (theme.id.clone(), theme.name.clone());
        if !self.save_theme(theme) {
            return false;
        }
        // Unsaved drafts of this theme take the new hues, or saving one later
        // would bring the old hues back.
        let State {
            editor, set_aside, ..
        } = &mut self.theme_library;
        for draft in editor.iter_mut().chain(set_aside) {
            draft.take_hues(&id, hues);
        }
        if !self.error {
            self.status = format!("Hues saved in “{name}”");
        }
        true
    }
    pub(super) fn apply_color_theme(&mut self, theme: ColorTheme) {
        if !self.finish_inline(true) {
            return;
        }
        let before = self.tab.doc.clone();
        theme.apply(&mut self.tab.doc);
        self.error = false;
        self.changed(before);
        self.sync_color_input();
        if !self.error {
            self.status = format!("{theme} colors · Journal dimensions unchanged");
            self.remember_color_theme(ColorThemeDefault::Builtin(theme));
        }
    }

    fn remember_color_theme(&mut self, theme: ColorThemeDefault) {
        self.appearance.last_color_theme = Some(theme);
        self.save_preference(
            super::settings_page::Section::Appearance,
            "last color theme",
        );
    }
    pub(super) fn set_canvas_theme(&mut self, theme: CanvasTheme) {
        if !self.finish_inline(true) {
            return;
        }
        if self.tab.doc.canvas_theme != theme {
            // View state: saved with the file, but neither an Undo step nor
            // an unsaved change.
            self.tab.doc.canvas_theme = theme;
            self.drawing_revised(false);
            self.sync_color_input();
            let background = |b: crate::appearance::Background| match b {
                crate::appearance::Background::Canvas => "canvas colors".into(),
                b => b.label().to_lowercase(),
            };
            self.status = format!(
                "{theme} canvas · Exports: {} · Copies: {}",
                background(self.appearance.export_background),
                background(self.appearance.copy_background),
            );
        }
        // An explicit choice also sets the starting canvas for future drawings.
        // Opening a file and Undo/Redo never pass through this preference update.
        self.appearance.canvas_theme = theme;
        self.save_preference(super::settings_page::Section::Appearance, "canvas");
    }
}

#[cfg(test)]
mod tests;
