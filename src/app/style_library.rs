//! Named drawing styles the user saved or imported, one file each in the
//! application data folder. A style's name identifies it.
use super::{App, settings_page::Section};
use crate::appearance::{JournalPresetDefault, Settings};
use reshiki::{document_styles, storage, style::DrawingStyle};
use std::path::{Path, PathBuf};

const EXTENSION: &str = "reshiki-style";

struct Entry {
    style: DrawingStyle,
    /// None while only appearance.json has it, and in tests without a folder.
    path: Option<PathBuf>,
}

#[derive(Default)]
pub struct State {
    entries: Vec<Entry>,
    dir: Option<PathBuf>,
    /// Style files this version cannot read. They stay where they are.
    unreadable: usize,
}

impl State {
    pub(super) fn load(settings: &Settings) -> Self {
        if cfg!(test) {
            return Self::default();
        }
        reshiki::compatibility::data_directory_location()
            .map(|data| Self::load_from(data.path.join("styles"), settings))
            .unwrap_or_default()
    }

    pub(super) fn load_from(dir: PathBuf, settings: &Settings) -> Self {
        let mut paths = storage::read_dir(&dir).unwrap_or_default();
        paths.retain(|path| path.extension().is_some_and(|x| x == EXTENSION));
        paths.sort();
        let mut state = Self {
            dir: Some(dir),
            ..Self::default()
        };
        let mut styles = Vec::new();
        for path in paths {
            let style = storage::read(&path)
                .map_err(|e| e.to_string())
                .and_then(|bytes| document_styles::load_bytes(&path, bytes));
            match style {
                Ok(style) => styles.push((path, style)),
                Err(_) => state.unreadable += 1,
            }
        }
        // A file copied into the folder can repeat a name. The default style
        // keeps its own, and otherwise the first file does.
        styles.sort_by_key(|(path, style)| {
            settings.default_style_file.is_none()
                || settings.default_style_file != file_name(path)
                || settings.default_journal_preset
                    != Some(JournalPresetDefault::Custom(style.name.clone()))
        });
        for (path, mut style) in styles {
            if state.get(&style.name).is_some() {
                style.name = names(&alias(&style.name, &path))
                    .find(|name| state.get(name).is_none())
                    .unwrap_or_default();
            }
            state.insert(style, Some(path));
        }
        state
    }

    /// The saved styles by name.
    pub(super) fn styles(&self) -> impl Iterator<Item = &DrawingStyle> {
        self.entries.iter().map(|entry| &entry.style)
    }

    pub(super) fn get(&self, name: &str) -> Option<&DrawingStyle> {
        self.styles().find(|style| style.name == name)
    }

    /// Whether the style `name` is the default. Another file's style with the
    /// default's name is not; a default of earlier versions has only a name.
    fn is_default(&self, name: &str, settings: &Settings) -> bool {
        settings.default_journal_preset == Some(JournalPresetDefault::Custom(name.into()))
            && (settings.default_style_file.is_none()
                || settings.default_style_file == self.file_name(name))
    }

    /// The saved style that new drawings start with, unless its file is missing
    /// or cannot be read.
    pub(super) fn default_style(&self, settings: &Settings) -> Option<&DrawingStyle> {
        self.styles()
            .find(|style| self.is_default(&style.name, settings))
    }

    /// Whether `name` is a built-in style's, and so cannot name a new one. An
    /// imported style may already have it.
    pub(super) fn reserved(&self, name: &str) -> bool {
        crate::appearance::builtin_style_name(name) && self.get(name).is_none()
    }

    /// Removes a style from the library, keeping its file under `.deleted`.
    pub(super) fn remove(&mut self, name: &str) -> Result<(), String> {
        if let (Some(dir), Some(path)) = (&self.dir, self.path(name)) {
            let archive = dir.join(".deleted").join(stamp().to_string());
            storage::create_dir_all(&archive).map_err(|e| e.to_string())?;
            let file = path.file_name().ok_or("Invalid style filename")?;
            if let Err(e) = storage::rename(&path, &archive.join(file))
                && e.kind() != std::io::ErrorKind::NotFound
            {
                return Err(format!("Could not delete the style: {e}"));
            }
        }
        self.entries.retain(|entry| entry.style.name != name);
        Ok(())
    }

    /// Lists a style that appearance.json still holds, renaming it if another
    /// style, listed or in `reserved`, has its name. An equal style that is
    /// already listed, as after an interrupted migration, stands for it.
    fn adopt(&mut self, style: &mut DrawingStyle, reserved: &[String]) {
        let own = style.name.clone();
        for name in names(&own) {
            if name != own && reserved.contains(&name) {
                continue;
            }
            style.name = name;
            match self.get(&style.name) {
                None => {
                    self.insert(style.clone(), None);
                    return;
                }
                Some(saved) if *saved == *style => return,
                Some(_) => {}
            }
        }
    }

    /// The name of the file that holds the style `name`.
    pub(super) fn file_name(&self, name: &str) -> Option<String> {
        file_name(&self.path(name)?)
    }

    fn path(&self, name: &str) -> Option<PathBuf> {
        self.entries
            .iter()
            .find(|entry| entry.style.name == name)
            .and_then(|entry| entry.path.clone())
    }

    fn insert(&mut self, style: DrawingStyle, path: Option<PathBuf>) {
        self.entries.retain(|entry| entry.style.name != style.name);
        self.entries.push(Entry { style, path });
        self.entries.sort_by(|a, b| a.style.name.cmp(&b.style.name));
    }

    /// The file to write `style` to: that of the style listed as `old`, or a
    /// new one that is not `planned` for another style. A file that could not
    /// be read is never replaced. None in tests without a folder.
    fn file(
        &self,
        style: &DrawingStyle,
        old: &str,
        planned: &[(PathBuf, Vec<u8>)],
    ) -> Result<Option<(PathBuf, Vec<u8>)>, String> {
        style.validate()?;
        let Some(dir) = &self.dir else {
            return if cfg!(test) {
                Ok(None)
            } else {
                Err("ReShiki's data folder is not available".into())
            };
        };
        storage::create_dir_all(dir).map_err(|e| e.to_string())?;
        let path = match self.path(old) {
            Some(path) => path,
            None => unused_path(dir, &style.name, planned)?,
        };
        let bytes = document_styles::to_bytes(&path, style)?;
        Ok(Some((path, bytes)))
    }
}

fn file_name(path: &Path) -> Option<String> {
    Some(path.file_name()?.to_str()?.to_owned())
}

/// Whether `path` holds `style`, as when only a later file could not be written.
fn written(path: &Path, style: &DrawingStyle) -> bool {
    storage::read(path)
        .is_ok_and(|bytes| document_styles::to_bytes(path, style).is_ok_and(|new| new == bytes))
}

/// A new file for `name`, such as `style-my-lab.reshiki-style`. The prefix
/// avoids the device names Windows reserves.
fn unused_path(dir: &Path, name: &str, planned: &[(PathBuf, Vec<u8>)]) -> Result<PathBuf, String> {
    let stem: String = std::iter::once("style")
        .chain(
            name.split(|c: char| !c.is_ascii_alphanumeric())
                .filter(|word| !word.is_empty()),
        )
        .collect::<Vec<_>>()
        .join("-")
        .to_ascii_lowercase()
        .chars()
        .take(48)
        .collect();
    (1..1000)
        .map(|n| match n {
            1 => dir.join(format!("{stem}.{EXTENSION}")),
            n => dir.join(format!("{stem}-{n}.{EXTENSION}")),
        })
        .find(|path| {
            planned.iter().all(|(other, _)| other != path)
                && storage::read(path).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        })
        .ok_or_else(|| format!("Could not add a style file to {}", dir.display()))
}

/// `name`, then `name (2)`, `name (3)` and so on.
fn names(name: &str) -> impl Iterator<Item = String> {
    let base = shortened(name, 110);
    std::iter::once(name.to_owned()).chain((2_u32..).map(move |n| format!("{base} ({n})")))
}

/// The name that lists the style file `path` while another file has its name.
/// It comes from the file name, not the order of the files, so that it still
/// means this file after the other one is gone.
fn alias(name: &str, path: &Path) -> String {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    format!("{} ({})", shortened(name, 64), shortened(&stem, 48))
}

/// Whole characters of `text` in at most `bytes`; a style name has up to 120.
fn shortened(text: &str, bytes: usize) -> String {
    let mut text = text.to_owned();
    while text.len() > bytes {
        text.pop();
    }
    text
}

impl App {
    /// Moves the styles that earlier versions kept in appearance.json to their
    /// own files. appearance.json gives them up only once the files are written,
    /// so a failure leaves them there, still listed, for the next start.
    pub(super) fn migrate_saved_styles(&mut self) {
        self.list_legacy_styles();
        let mut settings = self.appearance.clone();
        settings
            .custom_journal_styles
            .retain(|style| style.validate().is_err());
        if settings.custom_journal_styles.len() != self.appearance.custom_journal_styles.len()
            && let Err(error) = self.move_legacy_styles(settings)
        {
            self.status = format!("Styles kept in preferences. {error}");
            self.error = true;
        } else if self.style_library.unreadable > 0 {
            let count = self.style_library.unreadable;
            self.status = format!(
                "Skipped {count} unreadable style file{}",
                if count == 1 { "" } else { "s" },
            );
            self.error = true;
        }
    }

    /// Lists the styles still in appearance.json without writing anything, as
    /// also after the browser could not keep a migration. They and the default
    /// take the names they are listed under; a default with a file is the style
    /// in that file, whatever its name is now.
    pub(super) fn list_legacy_styles(&mut self) {
        let settings = &mut self.appearance;
        let mut default = None;
        if let Some(JournalPresetDefault::Custom(name)) = &settings.default_journal_preset {
            if settings.default_style_file.is_none() {
                default = Some(name.clone());
            } else if let Some(entry) = self.style_library.entries.iter().find(|entry| {
                entry.path.as_deref().and_then(file_name) == settings.default_style_file
            }) {
                settings.default_journal_preset =
                    Some(JournalPresetDefault::Custom(entry.style.name.clone()));
            }
        }
        let reserved: Vec<_> = settings
            .custom_journal_styles
            .iter()
            .map(|style| style.name.clone())
            .collect();
        for style in &mut settings.custom_journal_styles {
            if style.validate().is_err() {
                continue;
            }
            let chosen = default.as_ref() == Some(&style.name);
            self.style_library.adopt(style, &reserved);
            if chosen {
                default = None;
                settings.default_journal_preset =
                    Some(JournalPresetDefault::Custom(style.name.clone()));
            }
        }
    }

    fn move_legacy_styles(&mut self, mut settings: Settings) -> Result<(), String> {
        let mut files: Vec<(PathBuf, Vec<u8>)> = Vec::new();
        let mut moved = Vec::new();
        let unwritten: Vec<_> = self
            .style_library
            .entries
            .iter()
            .filter(|entry| entry.path.is_none())
            .map(|entry| entry.style.clone())
            .collect();
        for style in unwritten {
            let Some((path, bytes)) = self.style_library.file(&style, &style.name, &files)? else {
                continue;
            };
            moved.push((style, path.clone()));
            files.push((path, bytes));
        }
        if settings.default_style_file.is_none()
            && let Some(JournalPresetDefault::Custom(name)) = &settings.default_journal_preset
        {
            settings.default_style_file = moved
                .iter()
                .find(|(style, _)| style.name == *name)
                .and_then(|(_, path)| file_name(path))
                .or_else(|| self.style_library.file_name(name));
        }
        let result = settings.save_with(files);
        for (style, path) in moved {
            if result.is_ok() || written(&path, &style) {
                self.style_library.insert(style, Some(path));
            }
        }
        if result.is_ok() {
            self.appearance = settings;
        }
        result
    }

    pub(super) fn save_style(&mut self, style: DrawingStyle) -> Result<(), String> {
        let name = style.name.clone();
        self.refuse_built_in(&name)?;
        self.write_style(style, &name, false)
    }

    /// Imports `style` as the default, replacing a saved style of its name.
    pub(super) fn import_default_style(&mut self, style: DrawingStyle) -> Result<(), String> {
        let name = style.name.clone();
        self.write_style(style, &name, true)
    }

    /// Drawings keep the style they have, with its old name.
    pub(super) fn rename_style(&mut self, old: &str, new: &str) -> Result<(), String> {
        self.refuse_built_in(new)?;
        let library = &self.style_library;
        let mut style = library
            .get(old)
            .ok_or("This style is no longer saved")?
            .clone();
        if library.get(new).is_some() {
            return Err(format!("A saved style is already named {new}"));
        }
        style.name = new.into();
        self.write_style(style, old, false)
    }

    fn refuse_built_in(&self, name: &str) -> Result<(), String> {
        if self.style_library.reserved(name) {
            return Err(format!("{name} is a built-in style. Type another name."));
        }
        Ok(())
    }

    /// Writes `style` over the saved style `old`, if any. The default follows
    /// it, and appearance.json gives up a copy it still has. If only the style
    /// could be written, it is listed as its file now is.
    fn write_style(&mut self, style: DrawingStyle, old: &str, default: bool) -> Result<(), String> {
        let files: Vec<_> = self
            .style_library
            .file(&style, old, &[])?
            .into_iter()
            .collect();
        let path = files.first().map(|(path, _)| path.clone());
        let mut settings = self.appearance.clone();
        give_up_legacy(&mut settings, old);
        if default || self.style_library.is_default(old, &settings) {
            settings.default_journal_preset =
                Some(JournalPresetDefault::Custom(style.name.clone()));
            settings.default_style_file = path.as_deref().and_then(file_name);
        }
        let result = if settings == self.appearance {
            storage::write_all(&files)
        } else {
            settings.save_with(files)
        };
        if let Err(error) = &result
            && !path.as_deref().is_some_and(|path| written(path, &style))
        {
            return Err(error.clone());
        }
        self.style_library
            .entries
            .retain(|entry| entry.style.name != old);
        self.style_library.insert(style, path);
        match result {
            Ok(()) => {
                self.appearance = settings;
                Ok(())
            }
            Err(error) => {
                self.list_legacy_styles();
                Err(format!(
                    "The style file was saved, but not the preferences: {error}"
                ))
            }
        }
    }

    /// Drawings and the last used style keep their copy. A deleted default
    /// gives way to the last used style.
    pub(super) fn delete_style(&mut self, name: &str) -> Result<(), String> {
        let default = self.style_library.is_default(name, &self.appearance);
        self.style_library.remove(name)?;
        let mut settings = self.appearance.clone();
        give_up_legacy(&mut settings, name);
        if default {
            settings.default_journal_preset = None;
            settings.default_style_file = None;
        }
        if settings != self.appearance {
            self.appearance = settings;
            self.save_preference(Section::Appearance, "default drawing style");
        }
        Ok(())
    }
}

/// Removes the usable copy of the style `name` from the preferences.
fn give_up_legacy(settings: &mut Settings, name: &str) {
    settings
        .custom_journal_styles
        .retain(|style| style.name != name || style.validate().is_err());
}

fn stamp() -> u128 {
    iced::time::SystemTime::now()
        .duration_since(iced::time::SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
}

#[cfg(test)]
mod tests;
