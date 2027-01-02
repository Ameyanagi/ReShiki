use super::{Job, Message, Pending, document_tab::TabId};
use crate::session::Host;
use iced::Task;
use reshiki::engine::Request;
use std::path::PathBuf;

#[cfg(not(target_arch = "wasm32"))]
pub(super) mod orca;

pub(super) mod feedback;
#[cfg(not(target_arch = "wasm32"))]
pub(super) mod watch;

#[cfg(not(target_arch = "wasm32"))]
/// Shows a file in the system's file manager.
pub(super) const SHOW_FILE: &str = if cfg!(target_os = "macos") {
    "Show in Finder"
} else if cfg!(windows) {
    "Show in Explorer"
} else {
    "Open containing folder"
};

#[cfg(not(target_arch = "wasm32"))]
pub(super) async fn reveal_file(path: PathBuf) -> Result<(), String> {
    let show = move || -> std::io::Result<()> {
        #[cfg(target_os = "macos")]
        {
            let status = std::process::Command::new("/usr/bin/open")
                .arg("-R")
                .arg(&path)
                .status()?;
            if !status.success() {
                return Err(std::io::Error::other(format!(
                    "open -R exited with {status}"
                )));
            }
            Ok(())
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // Explorer exits 1 even when it shows the file, so it is not awaited.
            std::process::Command::new("explorer")
                .raw_arg(format!("/select,\"{}\"", path.display()))
                .spawn()
                .map(drop)
        }
        #[cfg(not(any(target_os = "macos", windows)))]
        {
            open::that(path.parent().unwrap_or(&path))
        }
    };
    reshiki::task::spawn_blocking(show)
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| format!("Could not show the file: {error}"))
}

/// The name of Save As in Export, the toolbar and the palette. The browser
/// saves .rsk only.
pub(super) const SAVE_AS: &str = if cfg!(target_arch = "wasm32") {
    "Save as .rsk…"
} else {
    "Save as…"
};

/// The formats Save as offers, by extension and native picker label.
type SaveFormats = [(&'static str, &'static str); 7];
const SAVE_FORMATS: SaveFormats = [
    (reshiki::compatibility::NATIVE_EXTENSION, "ReShiki (.rsk)"),
    ("cdxml", "ChemDraw (.cdxml)"),
    ("cdx", "ChemDraw (.cdx)"),
    ("mol", "MOL (.mol)"),
    ("mol2", "MOL2 structure copy (.mol2)"),
    ("sdf", "SDF copy, one record (.sdf)"),
    ("pdb", "PDB structure copy (.pdb)"),
];

#[cfg(not(target_arch = "wasm32"))]
fn save_formats(chemdraw: crate::appearance::ChemDrawFormat) -> SaveFormats {
    let mut formats = SAVE_FORMATS;
    if chemdraw == crate::appearance::ChemDrawFormat::Cdx {
        formats.swap(1, 2);
    }
    formats
}

fn exchange_format(path: &std::path::Path) -> Option<&'static str> {
    let extension = path.extension()?.to_str()?;
    SAVE_FORMATS[1..]
        .iter()
        .map(|(format, _)| *format)
        .find(|format| extension.eq_ignore_ascii_case(format))
}

fn structure_copy(format: &str) -> bool {
    matches!(format, "mol2" | "sdf" | "pdb")
}

/// Only ChemDraw and MOL can become the tab's file. Other structure
/// formats are copies, since even an SD file's record boundaries are lost.
pub(super) fn kept_format(path: &std::path::Path) -> Option<&'static str> {
    exchange_format(path).filter(|format| !structure_copy(format))
}

/// What each save format keeps of a drawing.
fn format_keeps(format: &str) -> &'static str {
    match format {
        reshiki::compatibility::NATIVE_EXTENSION => {
            "ReShiki keeps the drawing and calculation results."
        }
        "mol" => "MOL keeps the structure only.",
        "sdf" => "One structure record without SD data fields.",
        "mol2" | "pdb" => "Structure only. No isotope labels or stereo wedges.",
        _ => "ChemDraw keeps most of the drawing.",
    }
}

/// Placed spectrum settings a ChemDraw file does not keep: the figures stay
/// as lines and text.
pub(super) fn figure_settings_lost<'a>(
    format: &str,
    doc: &'a reshiki::document::Document,
) -> impl Iterator<Item = &'static str> + 'a {
    let chemdraw = matches!(format, "cdxml" | "cdx");
    [
        (
            doc.graphics.iter().any(|g| g.ir.is_some()),
            "IR figure settings",
        ),
        (
            doc.graphics.iter().any(|g| g.uv.is_some()),
            "UV-Vis figure settings",
        ),
    ]
    .into_iter()
    .filter(move |(present, _)| chemdraw && *present)
    .map(|(_, what)| what)
}

/// What the first Save of a ChemDraw file says: what keeping the format loses
/// from the file (`loss`) and from the drawing, or what the format keeps when
/// that is nothing.
pub(super) fn keep_format_text(
    format: &str,
    loss: reshiki::formats::ChemdrawLoss,
    doc: &reshiki::document::Document,
) -> String {
    let mut lost = Vec::new();
    if format != "mol" {
        for (count, one, many) in [
            (loss.schemes, "reaction scheme", "reaction schemes"),
            (loss.steps, "step", "steps"),
            (loss.pages, "page", "pages"),
            (
                loss.unsupported,
                "object ReShiki draws differently or leaves out",
                "objects ReShiki draws differently or leaves out",
            ),
        ] {
            match count {
                0 => {}
                1 => lost.push(format!("1 {one}")),
                _ => lost.push(format!("{count} {many}")),
            }
        }
        lost.extend(figure_settings_lost(format, doc).map(String::from));
    }
    if format == "mol" && reshiki::purpose::used(doc) {
        lost.push("object purpose".into());
    }
    let notices = if format == "mol" {
        Vec::new()
    } else {
        reshiki::formats::chemdraw_save_notices(doc, format).unwrap_or_else(|error| vec![error])
    };
    if lost.is_empty() && notices.is_empty() {
        return if format == "mol" {
            format_keeps(format).into()
        } else {
            format!("This drawing fits in {}.", format.to_uppercase())
        };
    }
    let import_losses = lost.pop().map(|last| {
        let lost = if lost.is_empty() {
            last
        } else {
            format!("{} and {last}", lost.join(", "))
        };
        format!("Keep as {} loses {lost}.", format.to_uppercase())
    });
    import_losses
        .into_iter()
        .chain(notices)
        .chain(["Save as ReShiki leaves the ChemDraw file unchanged.".into()])
        .collect::<Vec<_>>()
        .join(" ")
}
#[cfg(not(target_arch = "wasm32"))]
const SAVE: &str = "Save";
#[cfg(not(target_arch = "wasm32"))]
const DONT_SAVE: &str = "Don’t Save";
#[cfg(not(target_arch = "wasm32"))]
const ADDIN_SAVE_STATUS: &str = "Saving draft · Waiting for Microsoft 365 to confirm…";
#[cfg(not(target_arch = "wasm32"))]
const OFFICE_SESSION_ENDED: &str =
    "The Office edit session has ended; save this drawing to another file";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg(not(target_arch = "wasm32"))]
pub(super) enum SaveBackend {
    Addin,
    OfficeOle,
    LibreOfficeRetry,
    Atomic,
}

/// Native Office backends on Windows; other platforms use atomic writes
/// for every host except the Microsoft 365 add-in.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn save_backend(host: Option<Host>) -> SaveBackend {
    match host {
        Some(Host::Microsoft365) => SaveBackend::Addin,
        Some(Host::Office) => SaveBackend::OfficeOle,
        Some(Host::LibreOffice) => SaveBackend::LibreOfficeRetry,
        None => SaveBackend::Atomic,
    }
}

/// Asks with the system dialog whether to save `name` before continuing a
/// pending action; the answer arrives as Save, Discard or Cancel. The browser
/// asks in the app instead (prompt.rs).
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn ask_to_save(name: String) -> Task<Message> {
    iced::window::latest().then(move |window| {
        let question = format!("Do you want to save the changes you made to “{name}”?");
        let consequence = "Your changes will be lost if you don’t save them.";
        // macOS alerts show the title in bold above the description; other
        // platforms use the title as the window caption.
        let (title, description) = if cfg!(target_os = "macos") {
            (question, consequence.to_owned())
        } else {
            (
                "Save changes?".to_owned(),
                format!("{question} {consequence}"),
            )
        };
        let dialog = rfd::AsyncMessageDialog::new()
            .set_level(rfd::MessageLevel::Warning)
            .set_title(title)
            .set_description(description)
            .set_buttons(rfd::MessageButtons::YesNoCancelCustom(
                SAVE.into(),
                DONT_SAVE.into(),
                "Cancel".into(),
            ));
        match window {
            Some(id) => iced::window::run(id, move |window| dialog.set_parent(&window).show())
                .then(|answer| Task::perform(answer, save_answer)),
            _ => Task::perform(dialog.show(), save_answer),
        }
    })
}

/// Platforms without custom buttons answer Yes/No/Cancel in the same order.
#[cfg(not(target_arch = "wasm32"))]
fn save_answer(result: rfd::MessageDialogResult) -> Message {
    use rfd::MessageDialogResult as Answer;
    match result {
        Answer::Yes => Message::Save,
        Answer::No => Message::Discard,
        Answer::Custom(label) if label == SAVE => Message::Save,
        Answer::Custom(label) if label == DONT_SAVE => Message::Discard,
        _ => Message::Cancel,
    }
}

/// Keep native file types and filename completion consistent across save dialogs.
#[cfg(not(target_arch = "wasm32"))]
pub(super) async fn save_path(title: &str, name: &str, extension: &str) -> Option<PathBuf> {
    save_path_in(title, name, extension, None).await
}

#[cfg(not(target_arch = "wasm32"))]
async fn save_path_in(
    title: &str,
    name: &str,
    extension: &str,
    directory: Option<&std::path::Path>,
) -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    let original = {
        let extensions: &[&str] = if extension == reshiki::compatibility::NATIVE_EXTENSION {
            reshiki::compatibility::NATIVE_EXTENSIONS
        } else if extension == "rsk3d" {
            // AppKit matches only the final suffix of an explicit .rsk3d.json.
            &["rsk3d", "json"]
        } else {
            &[extension]
        };
        reshiki_macos::save_panel::save_fixed(title, name, directory, extensions).await?
    };
    #[cfg(not(target_os = "macos"))]
    let original = {
        let dialog = rfd::AsyncFileDialog::new()
            .set_title(title)
            .set_file_name(name);
        let dialog = match directory {
            Some(directory) => dialog.set_directory(directory),
            None => dialog,
        };
        let dialog = if extension == reshiki::compatibility::NATIVE_EXTENSION {
            dialog.add_filter("ReShiki drawing", reshiki::compatibility::NATIVE_EXTENSIONS)
        } else if extension == "rsk3d" {
            dialog.add_filter("ReShiki 3D Studio", &["rsk3d", "rsk3d.json"])
        } else {
            dialog.add_filter(extension, &[extension])
        };
        dialog.save_file().await?.path().to_owned()
    };
    let path = reshiki::storage::with_default_extension(&original, extension);
    #[cfg(target_os = "macos")]
    let path = reshiki_macos::save_panel::correct_visible_extension(path);
    confirm_completed_path(&original, path).await
}

#[cfg(not(target_arch = "wasm32"))]
async fn confirm_completed_path(original: &std::path::Path, path: PathBuf) -> Option<PathBuf> {
    // Some platforms do not append the filter suffix. If completion changes the
    // destination, the native dialog has not confirmed overwriting that file.
    if path != original && path.exists() {
        let replace = rfd::AsyncMessageDialog::new()
            .set_title("Replace existing file?")
            .set_description(format!("{} already exists. Replace it?", path.display()))
            .set_buttons(rfd::MessageButtons::YesNo)
            .show()
            .await;
        if replace != rfd::MessageDialogResult::Yes {
            return None;
        }
    }
    Some(path)
}

#[cfg(not(target_arch = "wasm32"))]
fn save_as_target(path: &std::path::Path, selected: Option<&str>) -> Result<PathBuf, String> {
    if let Some(format) =
        selected.filter(|format| *format != reshiki::compatibility::NATIVE_EXTENSION)
    {
        return Ok(path.with_extension(format));
    }
    match path.extension() {
        None => Ok(reshiki::storage::with_default_extension(
            path,
            reshiki::compatibility::NATIVE_EXTENSION,
        )),
        Some(extension)
            if extension
                .to_str()
                .is_some_and(reshiki::compatibility::is_native_extension)
                || exchange_format(path).is_some() =>
        {
            Ok(path.to_owned())
        }
        Some(_) => Err("Choose a ReShiki, CDXML, CDX, MOL, MOL2, SDF or PDB file name".into()),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn pick_save_as(
    name: String,
    directory: Option<PathBuf>,
    chemdraw: crate::appearance::ChemDrawFormat,
) -> Task<Result<Option<PathBuf>, String>> {
    let formats = save_formats(chemdraw);
    #[cfg(target_os = "macos")]
    let picked = iced::window::latest().then(move |id| {
        let Some(id) = id else {
            return Task::done(Ok(None));
        };
        let formats = formats.map(|(extension, name)| reshiki_macos::save_panel::Format {
            extension,
            name,
            description: format_keeps(extension),
        });
        let (name, directory) = (name.clone(), directory.clone());
        iced::window::run(id, move |window| {
            reshiki_macos::save_panel::choose(window, &name, directory.as_deref(), formats)
        })
        .then(|result| {
            Task::future(async move {
                result?
                    .await
                    .map_err(|_| "The Save panel closed".to_owned())
            })
        })
        .map(|result| result.map(|path| path.map(|path| (path.confirmed, None, path.corrected))))
    });

    #[cfg(not(target_os = "macos"))]
    let picked = {
        // Windows adds the suffix for its selected type to a bare name.
        #[cfg(windows)]
        let name = std::path::Path::new(&name)
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy();
        let mut dialog = rfd::AsyncFileDialog::new()
            .set_title("Save drawing")
            .set_file_name(name.to_string());
        if let Some(directory) = &directory {
            dialog = dialog.set_directory(directory);
        }
        for (extension, label) in formats {
            dialog = dialog.add_filter(label, &[extension]);
        }
        iced::window::latest().then(move |id| {
            let dialog = dialog.clone();
            let Some(id) = id else {
                return Task::done(Ok(None));
            };
            #[cfg(target_os = "linux")]
            {
                let (name, directory) = (name.clone(), directory.clone());
                iced::window::run(id, move |window| {
                    let parent = window.window_handle().ok().and_then(|handle| {
                        let display = window.display_handle().ok().map(|display| display.as_raw());
                        iced::futures::executor::block_on(ashpd::WindowIdentifier::from_raw_handle(
                            &handle.as_raw(),
                            display.as_ref(),
                        ))
                    });
                    (parent, dialog.set_parent(&window))
                })
                .then(move |(parent, dialog)| {
                    Task::future(pick_linux_save_as(
                        parent,
                        name.clone(),
                        directory.clone(),
                        formats,
                        dialog,
                    ))
                })
            }
            #[cfg(not(target_os = "linux"))]
            iced::window::run(id, move |window| dialog.set_parent(&window).save_file())
                .then(Task::future)
                .map(|file| Ok::<_, String>(file.map(|file| (file.path().to_owned(), None))))
        })
    };

    #[cfg(not(target_os = "macos"))]
    let picked = picked.map(|result| {
        result.map(|choice| choice.map(|(path, format)| (path, format, None::<PathBuf>)))
    });

    picked.then(|result| {
        Task::future(async move {
            let Some((path, format, corrected)) = result? else {
                return Ok(None);
            };
            let completed = save_as_target(corrected.as_deref().unwrap_or(&path), format)?;
            #[cfg(target_os = "macos")]
            let completed = reshiki_macos::save_panel::correct_visible_extension(completed);
            Ok(confirm_completed_path(&path, completed).await)
        })
    })
}

#[cfg(target_os = "linux")]
async fn pick_linux_save_as(
    parent: Option<ashpd::WindowIdentifier>,
    name: String,
    directory: Option<PathBuf>,
    formats: SaveFormats,
    fallback: rfd::AsyncFileDialog,
) -> Result<Option<(PathBuf, Option<&'static str>)>, String> {
    use ashpd::desktop::{
        ResponseError,
        file_chooser::{Choice, SaveFileRequest},
    };
    // File filters alone only affect what the portal lists. A picker choice
    // returns the selected format even when the filename is still unchanged.
    let choice = formats.into_iter().fold(
        Choice::new("format", "Format", reshiki::compatibility::NATIVE_EXTENSION),
        |choice, (extension, name)| choice.insert(extension, name),
    );
    let request = SaveFileRequest::default()
        .identifier(parent)
        .title("Save drawing")
        .current_name(name.as_str())
        .choice(choice)
        .current_folder::<PathBuf>(directory)
        .map_err(|error| error.to_string())?
        .send()
        .await;
    let response = match request {
        Ok(request) => request.response(),
        Err(_) => {
            return Ok(fallback
                .save_file()
                .await
                .map(|file| (file.path().to_owned(), None)));
        }
    };
    let response = match response {
        Ok(response) => response,
        Err(ashpd::Error::Response(ResponseError::Cancelled)) => return Ok(None),
        Err(error) => return Err(error.to_string()),
    };
    let path = response
        .uris()
        .first()
        .and_then(|uri| uri.to_file_path().ok())
        .ok_or("The Save panel did not return a local file")?;
    let format = response.choices().iter().find_map(|(id, selected)| {
        (id == "format")
            .then(|| {
                formats
                    .iter()
                    .find(|(extension, _)| *extension == selected)
                    .map(|(extension, _)| *extension)
            })
            .flatten()
    });
    Ok(Some((path, format)))
}

/// The browser downloads saved files under the suggested name; see [`write`].
#[cfg(target_arch = "wasm32")]
pub(super) async fn save_path(_title: &str, name: &str, extension: &str) -> Option<PathBuf> {
    Some(reshiki::storage::with_default_extension(
        std::path::Path::new(name),
        extension,
    ))
}

#[cfg(target_arch = "wasm32")]
async fn save_path_in(
    title: &str,
    name: &str,
    extension: &str,
    _directory: Option<&std::path::Path>,
) -> Option<PathBuf> {
    save_path(title, name, extension).await
}

/// Write a saved file atomically in place.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn write(path: &std::path::Path, bytes: &[u8]) -> Result<(), String> {
    reshiki::storage::write_saved(path, bytes)
}

/// The browser has no files to write; a save downloads under the file's name.
#[cfg(target_arch = "wasm32")]
pub(super) fn write(path: &std::path::Path, bytes: &[u8]) -> Result<(), String> {
    crate::web::download(path, bytes)
}

/// A chosen or dropped file: its path on the desktop, or just its name in
/// the browser, which has no paths, and its contents.
#[derive(Clone)]
pub struct Picked {
    pub path: PathBuf,
    pub contents: Vec<u8>,
    #[cfg(target_arch = "wasm32")]
    pub handle: Option<wasm_bindgen::JsValue>,
}

impl std::fmt::Debug for Picked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({} bytes)", self.path.display(), self.contents.len())
    }
}

/// How many bytes of a file to read. A loader with a size limit refuses a file
/// read to one byte past it, so a huge file is never read whole.
pub(super) type Limit = fn(&std::path::Path) -> u64;

/// How much of a `size`-byte file to read under `limit`: all of it, or one
/// byte past the limit, which is enough for the loader to refuse it.
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub(crate) fn read_length(size: u64, limit: u64) -> u64 {
    size.min(limit.saturating_add(1))
}

/// Files the user chooses, read up to `limit`. An empty list when they
/// cancel. `filter` names a kind of file and its extensions; the dialog then
/// offers just those.
#[cfg(not(target_arch = "wasm32"))]
pub(super) async fn pick(
    title: &str,
    filter: Option<(&str, &[&str])>,
    multiple: bool,
    limit: Limit,
) -> Result<Vec<Picked>, String> {
    read_paths(pick_paths(title, filter, multiple).await, limit).await
}

#[cfg(not(target_arch = "wasm32"))]
async fn pick_paths(title: &str, filter: Option<(&str, &[&str])>, multiple: bool) -> Vec<PathBuf> {
    let mut dialog = rfd::AsyncFileDialog::new().set_title(title);
    if let Some((name, extensions)) = filter {
        dialog = dialog.add_filter(name, extensions);
    }
    let files = if multiple {
        dialog.pick_files().await
    } else {
        dialog.pick_file().await.map(|file| vec![file])
    };
    files
        .unwrap_or_default()
        .iter()
        .map(|file| file.path().to_path_buf())
        .collect()
}

/// Import into the drawing can still use the files that were read successfully.
pub(super) async fn pick_import(
    title: &str,
    filter: Option<(&str, &[&str])>,
    multiple: bool,
    limit: Limit,
) -> Result<(Vec<Picked>, Vec<String>), String> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        read_import_paths(pick_paths(title, filter, multiple).await, limit).await
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = title;
        let mut skipped = Vec::new();
        let extensions = filter.map_or(&[][..], |(_, extensions)| extensions);
        let files = crate::web::pick(extensions, multiple, limit, Some(&mut skipped)).await?;
        Ok((files, skipped))
    }
}

/// The browser's own file chooser, with no dialog of its own; see
/// [`crate::web::pick`]. Its files are already in memory.
#[cfg(target_arch = "wasm32")]
pub(super) async fn pick(
    _title: &str,
    filter: Option<(&str, &[&str])>,
    multiple: bool,
    limit: Limit,
) -> Result<Vec<Picked>, String> {
    let extensions = filter.map_or(&[][..], |(_, extensions)| extensions);
    crate::web::pick(extensions, multiple, limit, None).await
}

/// Opens `path` for reading. Anything but a regular file is refused before it
/// is opened: opening a named pipe with no writer would wait forever.
fn open(path: &std::path::Path) -> std::io::Result<std::fs::File> {
    if !std::fs::metadata(path)?.is_file() {
        return Err(std::io::Error::other("not a regular file"));
    }
    std::fs::File::open(path)
}

fn read_picked(path: PathBuf, limit: Limit) -> Result<Picked, String> {
    use std::io::Read;
    let mut contents = Vec::new();
    open(&path)
        .and_then(|file| {
            file.take(limit(&path).saturating_add(1))
                .read_to_end(&mut contents)
        })
        .map_err(|e| {
            let name = path.file_name().unwrap_or(path.as_os_str());
            format!("Could not read {}: {e}", name.to_string_lossy())
        })?;
    Ok(Picked {
        path,
        contents,
        #[cfg(target_arch = "wasm32")]
        handle: None,
    })
}

/// Read files up to `limit` on a blocking worker.
#[cfg(any(not(target_arch = "wasm32"), test))]
pub(super) async fn read_paths(paths: Vec<PathBuf>, limit: Limit) -> Result<Vec<Picked>, String> {
    reshiki::task::spawn_blocking(move || {
        paths
            .into_iter()
            .map(|path| read_picked(path, limit))
            .collect()
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Report each failed read while keeping the remaining files in drop order.
pub(super) async fn read_import_paths(
    paths: Vec<PathBuf>,
    limit: Limit,
) -> Result<(Vec<Picked>, Vec<String>), String> {
    reshiki::task::spawn_blocking(move || {
        let mut files = Vec::new();
        let mut skipped = Vec::new();
        let mut unread = Vec::new();
        for path in paths {
            match read_picked(path.clone(), limit) {
                Ok(file) => files.push(file),
                Err(error) => {
                    skipped.push(error);
                    unread.push(path);
                }
            }
        }
        check_unread_companions(&mut files, &unread, &mut skipped);
        (files, skipped)
    })
    .await
    .map_err(|e| e.to_string())
}

/// Save bytes through the native dialog, preserving cancellation and write errors.
pub(super) async fn save_bytes(
    title: &str,
    suggested_name: &str,
    extension: &str,
    bytes: &[u8],
    directory: Option<&std::path::Path>,
) -> Result<Option<PathBuf>, String> {
    let Some(path) = save_path_in(title, suggested_name, extension, directory).await else {
        return Ok(None);
    };
    write(&path, bytes)?;
    Ok(Some(path))
}

#[derive(Default)]
pub(super) struct State {
    pub(super) saving: bool,
    /// The tab whose save is in progress.
    pub(super) saving_tab: Option<super::document_tab::TabId>,
}

/// Metadata from the same bytes as the drawing, before a concurrent save
/// can replace the file at the chosen path.
#[derive(Debug, Clone)]
pub struct NativeSource {
    view: Option<reshiki::document::View>,
    #[cfg(not(target_arch = "wasm32"))]
    fingerprint: watch::Fingerprint,
}

#[derive(Debug, Clone)]
pub enum Prepared {
    Native(Box<reshiki::document::Document>, Option<NativeSource>),
    /// A picture's embedded drawing, or the picture itself with the reason
    /// its drawing could not be read.
    Picture(Box<reshiki::document::Document>, Option<String>),
    Import {
        format: &'static str,
        contents: String,
        /// What a save in ChemDraw format loses from this file.
        loss: reshiki::formats::ChemdrawLoss,
    },
    Cif(super::studio3d::cif::File),
    /// An SD file's records, read.
    Records(Box<super::import::Batch>),
    /// A checkpoint awaiting ORCA's desktop converter.
    #[cfg(not(target_arch = "wasm32"))]
    Gbw(std::sync::Arc<Vec<u8>>),
    /// A sampled field file and its 3D geometry.
    Cube(Box<super::cube::Import>),
    /// A geometry and any results read from a calculation.
    Calculation(Box<super::import::Batch>),
    /// The import sheet asks which job or frame to open.
    Frames(Box<super::frames_import::File>),
    /// A saved ReShiki 3D Studio document (`.rsk3d` / `.rsk3d.json`).
    Studio3d(String),
    Phase(std::sync::Arc<super::studio3d::Diagram>),
    #[cfg(target_arch = "wasm32")]
    Browser {
        file: BrowserFile,
        prepared: Box<Prepared>,
    },
}

/// The ownership check is asynchronous. Only apply it while the same tabs
/// still hold the same handles, otherwise a concurrent open can claim the file.
#[cfg(target_arch = "wasm32")]
#[derive(Debug, Clone)]
pub(crate) struct BrowserFile {
    handle: wasm_bindgen::JsValue,
    checked: Vec<(TabId, wasm_bindgen::JsValue)>,
    duplicate: Option<TabId>,
}

#[cfg(target_arch = "wasm32")]
impl BrowserFile {
    pub(super) async fn check(
        handle: wasm_bindgen::JsValue,
        checked: Vec<(TabId, wasm_bindgen::JsValue)>,
    ) -> Result<Self, String> {
        let duplicate = browser_owner(&handle, checked.clone(), crate::web::same_entry).await?;
        Ok(Self {
            handle,
            checked,
            duplicate,
        })
    }

    pub(super) fn recheck(
        &self,
        current: Vec<(TabId, wasm_bindgen::JsValue)>,
    ) -> Option<impl std::future::Future<Output = Result<Self, String>> + use<>> {
        (self.checked != current).then(|| Self::check(self.handle.clone(), current))
    }
}

#[derive(Debug, Clone)]
pub enum Saved {
    #[cfg(not(target_arch = "wasm32"))]
    StructureCopy(PathBuf),
    Written(Written),
    Conflict(TabId),
}

#[derive(Debug, Clone)]
pub struct Written {
    pub path: PathBuf,
    #[cfg(not(target_arch = "wasm32"))]
    fingerprint: Option<watch::Fingerprint>,
    #[cfg(not(target_arch = "wasm32"))]
    #[cfg_attr(
        feature = "desktop-lite",
        expect(dead_code, reason = "ReShiki Lite has no GitHub versions")
    )]
    history: Option<Result<Vec<u8>, String>>,
    #[cfg(not(target_arch = "wasm32"))]
    warnings: Vec<String>,
    /// None means a download handoff, which does not establish a saved file.
    #[cfg(target_arch = "wasm32")]
    pub handle: Option<wasm_bindgen::JsValue>,
    /// The page's `onSave` kept it; see web.rs.
    #[cfg(target_arch = "wasm32")]
    pub hosted: bool,
}

#[cfg(all(test, not(target_arch = "wasm32")))]
impl<T: Into<PathBuf>> From<T> for Saved {
    fn from(path: T) -> Self {
        Self::Written(Written {
            path: path.into(),
            history: None,
            fingerprint: None,
            warnings: Vec::new(),
        })
    }
}

pub type Opened = Option<(PathBuf, Result<Prepared, String>)>;

/// The browser's status while it prepares chosen files on the page's thread.
#[cfg(target_arch = "wasm32")]
pub(super) const OPENING: &str = "Opening…";

/// Native downloads and named saves retain an explicit native suffix.
pub(super) fn native_drawing_name(name: &str) -> String {
    if std::path::Path::new(name)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(reshiki::compatibility::is_native_extension)
    {
        name.into()
    } else {
        format!("{name}.{}", reshiki::compatibility::NATIVE_EXTENSION)
    }
}

pub(super) const MAX_GBW_BYTES: usize = 512 * 1024 * 1024;
const GBW_HELP: &str = "Set RESHIKI_ORCA_PATH to your ORCA installation, or run orca_2mkl name -molden and open name.molden.input";

fn prepare(path: &std::path::Path, contents: Vec<u8>) -> Result<Prepared, String> {
    let extension = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if matches!(extension.as_str(), "png" | "svg" | "pdf" | "emf")
        && let Some(payload) = reshiki::payload::read(&contents)
    {
        Ok(match payload {
            Ok(drawing) => Prepared::Picture(Box::new(drawing), None),
            Err(error) if extension == "png" => Prepared::Picture(
                Box::new(reshiki::pictures::clipboard_document(&contents)?),
                Some(format!("its editable drawing could not be read ({error})")),
            ),
            // Vector previews cannot substitute for a damaged drawing.
            Err(error) => {
                return Err(format!(
                    "This {} carries a ReShiki drawing that could not be read: {error}",
                    extension.to_ascii_uppercase()
                ));
            }
        })
    } else if reshiki::compatibility::is_native_extension(&extension) {
        let doc = reshiki::document::Document::from_native_file(&contents)
            .map_err(|e| format!("Could not open document: {e}"))?;
        #[cfg(not(target_arch = "wasm32"))]
        let fingerprint = watch::Fingerprint::written(&contents);
        Ok(Prepared::Native(
            Box::new(doc),
            Some(NativeSource {
                view: reshiki::document::View::read(&contents),
                #[cfg(not(target_arch = "wasm32"))]
                fingerprint,
            }),
        ))
    } else if super::studio3d::is_studio3d_path(path) {
        let text = String::from_utf8(contents)
            .map_err(|e| format!("3D Studio document is not valid UTF-8: {e}"))?;
        super::studio3d::validate_studio3d_json(&text)?;
        Ok(Prepared::Studio3d(text))
    } else if extension == "json" {
        let text = std::str::from_utf8(&contents).map_err(|_| "Search result must be UTF-8")?;
        super::studio3d::Diagram::parse(text).map(|d| Prepared::Phase(d.into()))
    } else if extension == "gbw" {
        if contents.len() > MAX_GBW_BYTES {
            return Err("The GBW file exceeds 512 MB".into());
        }
        #[cfg(not(target_arch = "wasm32"))]
        return Ok(Prepared::Gbw(std::sync::Arc::new(contents)));
        #[cfg(target_arch = "wasm32")]
        return Err(GBW_HELP.into());
    } else if matches!(extension.as_str(), "cub" | "cube") {
        super::cube::prepare(path, &contents).map(|cube| Prepared::Cube(Box::new(cube)))
    } else if is_qc_file(path, &extension) {
        prepare_qc(path, &contents)
    } else if let Some(file) = super::frames_import::detect(path, &contents) {
        Ok(Prepared::Frames(Box::new(file)))
    } else {
        // An SD file's records are read next, in `records`. Its extension
        // comes first, as for Insert: POSCAR is told by its name.
        let format = (extension == "sdf")
            .then_some("sdf")
            .or_else(|| reshiki::compatibility::file_format(path))
            .or_else(|| matches!(extension.as_str(), "smi" | "smiles").then_some("smiles"))
            .ok_or_else(|| super::import::unsupported_file(path))?;
        if contents.len() as u64 > super::import::limit(path) {
            return Err("File exceeds 16 MB".into());
        }
        let contents = super::import::contents(format, contents)?;
        if format == "cif" {
            return super::studio3d::cif::File::parse(path.to_owned(), &contents)
                .map(Prepared::Cif);
        }
        Ok(Prepared::Import {
            format,
            // The browser has no file to write back.
            loss: if cfg!(target_arch = "wasm32") {
                Default::default()
            } else {
                reshiki::formats::chemdraw_loss(format, &contents)
            },
            contents,
        })
    }
}

const QC_EXTENSIONS: &[&str] = &[
    "log", "out", "fchk", "fch", "molden", "mold", "gjf", "com", "gau", "inp", "gbw", "cub", "cube",
];

/// Q-Chem, Quantum ESPRESSO and other inputs share these with unrelated
/// tools: they open as calculations only when the text is one.
const SNIFFED_QC_EXTENSIONS: &[&str] = &["in", "pw", "pwi", "pwo", "coord", "tmol"];

/// Whether Open reads this name as a quantum chemistry program output or input.
pub(super) fn is_qc_file(path: &std::path::Path, extension: &str) -> bool {
    QC_EXTENSIONS.contains(&extension)
        || extension == "input"
            && super::import::name(path)
                .to_ascii_lowercase()
                .ends_with(".molden.input")
        || sniffed_qc_file(path, extension)
}

/// Confirm shared extensions and program names such as Turbomole's `coord`
/// by content. Existing structure formats such as `OUTCAR.xyz` keep priority.
fn sniffed_qc_file(path: &std::path::Path, extension: &str) -> bool {
    let name = super::import::name(path).to_ascii_lowercase();
    SNIFFED_QC_EXTENSIONS.contains(&extension)
        || name == "coord"
        || name.starts_with("vasprun") && extension == "xml"
        || name.starts_with("outcar")
            && !matches!(extension, "sdf" | "smi" | "smiles")
            && reshiki::compatibility::file_format(path).is_none()
}

/// Read a calculation once, then choose a job or step when there is a choice.
fn prepare_qc(path: &std::path::Path, contents: &[u8]) -> Result<Prepared, String> {
    let name = super::import::name(path);
    let extension = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if sniffed_qc_file(path, &extension) {
        // The readers look at the first megabyte.
        let head = String::from_utf8_lossy(contents.get(..1 << 20).unwrap_or(contents));
        if reshiki::qcread::detect(&name, &head).is_none() {
            return Err(super::import::unsupported_file(path));
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    let file = reshiki::qcread::read_with_companions(path, contents).map_err(|e| e.to_string())?;
    #[cfg(target_arch = "wasm32")]
    let file = reshiki::qcread::read(&name, contents).map_err(|e| e.to_string())?;
    prepare_qc_file(name, file)
}

fn prepare_qc_file(name: String, mut file: reshiki::qcread::QcFile) -> Result<Prepared, String> {
    let index = file.default_job().ok_or("The file has no geometry")?;
    let output = file.format.has_results();
    // An output with results or several geometries asks first: results open
    // only when chosen, else just the final geometry opens.
    if super::frames_import::offers_geometries(file.format)
        && (file.jobs.len() > 1
            || file.jobs.get(index).is_some_and(|job| {
                job.steps.len() > 1 || job.result.as_ref().is_some_and(has_calculated_results)
            }))
    {
        // The sheet offers every geometry, not only the last.
        file.warnings
            .retain(|warning| !warning.starts_with("Read the last of "));
        return Ok(Prepared::Frames(Box::new(
            super::frames_import::File::calculation(name, file),
        )));
    }
    prepare_qc_drawing(file, index, None, output)
}

pub(super) fn has_calculated_results(result: &reshiki::qcdata::CalcResult) -> bool {
    result.energy_hartree.is_some()
        || result.vibrations.is_some()
        || result.orbitals.is_some()
        || !result.charges.is_empty()
        || !result.excited_states.is_empty()
}

/// Open a job at its result's geometry, or open an explicitly picked step.
/// Without results attached, the drawing keeps the step's frame.
pub(super) fn prepare_qc_drawing(
    file: reshiki::qcread::QcFile,
    index: usize,
    step_index: Option<usize>,
    add_2d: bool,
) -> Result<Prepared, String> {
    let jobs = file.jobs.len();
    let output = file.format.has_results();
    let job = file
        .jobs
        .into_iter()
        .nth(index)
        .ok_or("The file has no such job")?;
    let step = match step_index {
        Some(i) => job.steps.get(i),
        None => super::frames_import::job_step(&job),
    }
    .ok_or("The file has no geometry")?;
    let frame = step.frame.clone();
    let (mut drawing, mut warnings, omitted) = qc_step_drawing(step, output, add_2d)?;
    let mut file_warnings = file.warnings;
    let mut notice = if output {
        let formula = super::frames_import::molecule(&frame);
        let kind = job.kind.name();
        let mut notice = if jobs > 1 {
            format!(
                "Job {} of {jobs} opened · {formula} · {kind}",
                job.index + 1
            )
        } else if let Some(i) = step_index.filter(|_| job.steps.len() > 1) {
            format!(
                "Step {} of {} opened · {formula} · {kind}",
                i + 1,
                job.steps.len()
            )
        } else {
            format!("{formula} opened · {kind}")
        };
        if let Some(completion) = &job.completion
            && !matches!(completion, reshiki::qcread::Completion::Normal)
        {
            notice.push_str(&format!(" · {}", completion.name()));
        }
        notice
    } else {
        // Periodic readers keep only the last complete geometry and say how
        // many there were; the notice says it once.
        let kept = file_warnings.iter().enumerate().find_map(|(i, warning)| {
            let count = warning
                .strip_prefix("Read the last of ")?
                .strip_suffix(" complete geometries")?;
            Some((i, count.parse::<usize>().ok()?))
        });
        let count = match kept {
            Some((i, count)) => {
                file_warnings.remove(i);
                count
            }
            None => job.steps.len(),
        };
        let format = file.format.name();
        if step_index.is_none() && count > 1 {
            format!("Last of {count} geometries from the {format} file")
        } else {
            format!("Geometry from the {format} file")
        }
    };
    let mut attached = false;
    if let Some(result) = job.result.filter(has_calculated_results) {
        if frame.hash() == result.frame {
            let frames = result
                .input_frame
                .filter(|hash| *hash != result.frame)
                .and_then(|hash| job.steps.iter().find(|step| step.frame.hash() == hash))
                .map(|step| step.frame.clone())
                .into_iter()
                .collect();
            match reshiki::science::import(&mut drawing, 0, frame.clone(), frames, result) {
                Ok(_) => {
                    attached = true;
                    notice.push_str(" · results available");
                }
                Err(error) => notice.push_str(&format!(
                    " · Results could not be attached ({error}). Check the source geometry and open the file again."
                )),
            }
        } else if let Some(bound) = super::frames_import::result_step_index(&job.steps, &result) {
            notice.push_str(&format!(
                " · Reopen and choose step {} to see the calculation results",
                bound + 1
            ));
        }
    } else if output {
        notice.push_str(" · The file has no calculated results.");
    }
    // Without results the drawing still keeps the exact geometry, charge,
    // spin and cell, as an opened geometry does.
    let kept = attached || keep_frame(&mut drawing, frame);
    if !omitted.is_empty() {
        let label = if kept { "Kept, not drawn" } else { "Not drawn" };
        notice.push_str(&format!(" · {label}: {}", omitted.join(", ")));
    }
    warnings.insert(0, notice);
    warnings.extend(file_warnings);
    let batch = Box::new(super::import::Batch::one(drawing, warnings));
    Ok(if output {
        Prepared::Calculation(batch)
    } else {
        Prepared::Records(batch)
    })
}

/// Open one geometry of a calculation and nothing else, for an optimization
/// opened without its results: the job's last geometry unless `step_index`
/// picks another, both counted in `Job::geometries`, so a Molden [Atoms]
/// reference after the path is never taken for its last step. The drawing keeps the step's atoms, its cell, and its total charge
/// and spin multiplicity; it keeps no other step, no result, no trajectory and
/// none of the file's text, so a saved file holds one frame at most.
///
/// Charge and multiplicity live in the step's exact frame, linked to the 3D
/// model by an attachment with no result: the way `science` already keeps a
/// geometry, saved and checked on reading with no new file field. A periodic
/// model keeps its cell and the frame too: attachments carry no cell, and
/// launching, importing results and moving the model still refuse periodic
/// models.
pub(super) fn prepare_qc_geometry(
    file: reshiki::qcread::QcFile,
    index: usize,
    step_index: Option<usize>,
    add_2d: bool,
) -> Result<Prepared, String> {
    let jobs = file.jobs.len();
    let output = file.format.has_results();
    let job = file
        .jobs
        .into_iter()
        .nth(index)
        .ok_or("The file has no such job")?;
    let geometries = job.geometries();
    let count = geometries.len();
    let i = step_index.unwrap_or(count.saturating_sub(1));
    let step = geometries.get(i).ok_or("The file has no geometry")?;
    let (mut drawing, mut warnings, omitted) = qc_step_drawing(step, output, add_2d)?;
    let mut notice = match step_index {
        None if count > 1 => format!("Last of {count} geometries opened"),
        _ if count > 1 => format!("Step {} of {count} opened", i + 1),
        _ => "Geometry opened".to_string(),
    };
    if jobs > 1 {
        notice = format!("Job {} of {jobs} · {notice}", job.index + 1);
    }
    notice.push_str(&format!(
        " · {} · {} · without calculated results",
        super::frames_import::molecule(&step.frame),
        job.kind.name()
    ));
    if let Some(completion) = &job.completion
        && !matches!(completion, reshiki::qcread::Completion::Normal)
    {
        notice.push_str(&format!(
            " · {}: the job did not finish normally",
            completion.name()
        ));
    }
    let kept = keep_frame(&mut drawing, step.frame.clone());
    if !omitted.is_empty() {
        let label = if kept { "Kept, not drawn" } else { "Not drawn" };
        notice.push_str(&format!(" · {label}: {}", omitted.join(", ")));
    }
    warnings.insert(0, notice);
    warnings.extend(file.warnings);
    let batch = Box::new(super::import::Batch::one(drawing, warnings));
    Ok(if output {
        Prepared::Calculation(batch)
    } else {
        Prepared::Records(batch)
    })
}

/// A step's drawing and its warnings, with the charge and spin it cannot
/// show. Files give the total charge and spin, not which atoms carry them,
/// unless there is one atom. Where a file records neither, the reader's
/// warning says what it assumed.
fn qc_step_drawing(
    step: &reshiki::qcread::Step,
    output: bool,
    add_2d: bool,
) -> Result<(reshiki::document::Document, Vec<String>, Vec<String>), String> {
    let frame = &step.frame;
    // The step's validated cell, when it has one, stays with the drawing.
    let (mut drawing, warnings) = reshiki::calculation_stereo::step_drawing(step)?;
    let mut omitted = Vec::new();
    match drawing.atoms.as_mut_slice() {
        [atom] if frame.numbers.len() == 1 => atom.charge = frame.charge,
        _ if frame.charge != 0 => omitted.push(format!("total charge {:+}", frame.charge)),
        _ => {}
    }
    if frame.multiplicity != 1 {
        omitted.push(format!("spin multiplicity {}", frame.multiplicity));
    }
    if output {
        super::frames_import::fold_calculation_hydrogens(&mut drawing, frame);
    }
    if add_2d {
        add_qc_structure(&mut drawing);
    }
    Ok((drawing, warnings, omitted))
}

/// Link `frame` to the new drawing's 3D model with no result, so its exact
/// geometry, charge and multiplicity are saved and a calculation launched at
/// that charge and spin starts from it. A periodic model keeps it too, while
/// calculations still refuse the model. False when it does not match the frame.
fn keep_frame(drawing: &mut reshiki::document::Document, frame: reshiki::qcdata::Frame) -> bool {
    let Some(model) = drawing.models.first() else {
        return false;
    };
    let atoms = model.frame_sources();
    let ids: Vec<u64> = atoms.iter().flatten().copied().collect();
    if atoms.len() != frame.numbers.len() || ids.is_empty() || frame.validate().is_err() {
        return false;
    }
    let baseline = reshiki::science::baseline(drawing, &ids);
    let hash = frame.hash();
    // A new drawing has no calculation data yet, so ID 1 is free.
    let science = &mut drawing.science;
    science.frames.push(std::sync::Arc::new(frame));
    science.attachments.push(reshiki::science::Attachment {
        id: 1,
        frame: hash,
        atoms,
        baseline,
    });
    true
}

fn add_qc_structure(drawing: &mut reshiki::document::Document) {
    use reshiki::models3d::{Display, set_display};
    set_display(drawing, 0, Display::TwoD);
    let mut request = super::Request::molecule("clean", drawing.clone());
    request.cleanup = Some(reshiki::cleanup::Options {
        keep_orientation: false,
        style_bond_length: true,
        ..Default::default()
    });
    // The XYZ reader already made an opening-view projection for structures
    // the 2D solver cannot lay out.
    if let Ok(cleaned) = reshiki::engine::native_cleanup::prepare(&request) {
        *drawing = cleaned.document;
    }
    set_display(drawing, 0, Display::Both);
}

pub(super) fn nonblank(value: &str) -> Option<&str> {
    let value = value.trim();
    (!value.is_empty()).then_some(value)
}

/// The program as named in the import sheet and the result header.
pub(super) fn program_label(program: &str, version: Option<&str>) -> String {
    match version.and_then(nonblank) {
        Some(version) => {
            let release = if program == "Gaussian" {
                version.split(" Revision ").next().unwrap_or(version)
            } else {
                version
            };
            format!("{program} {release}")
        }
        None => program.into(),
    }
}

/// Every record of an SD file, read as Insert reads them, before the file
/// is reported: files then still open in the order they were chosen.
pub(super) async fn records(
    path: &std::path::Path,
    prepared: Result<Prepared, String>,
) -> Result<Prepared, String> {
    let Ok(Prepared::Import {
        format: "sdf",
        contents,
        ..
    }) = prepared
    else {
        return prepared;
    };
    let file = Picked {
        path: path.to_path_buf(),
        contents: contents.into_bytes(),
        #[cfg(target_arch = "wasm32")]
        handle: None,
    };
    let batch = super::import::load(
        reshiki::engine::LocalEngine::default(),
        vec![file],
        Default::default(),
        reshiki::document::Document::default().canvas_theme,
    )
    .await?;
    Ok(Prepared::Records(Box::new(batch)))
}

/// Reading, decoding and native validation all run on a blocking worker, never
/// on the event loop or an async executor's cooperative thread.
pub(super) async fn read(path: PathBuf) -> Opened {
    let source = path.clone();
    let result = reshiki::task::spawn_blocking(move || {
        let mut contents = Vec::new();
        open(&source)
            .and_then(|file| {
                use std::io::Read;
                file.take(super::import::open_limit(&source).saturating_add(1))
                    .read_to_end(&mut contents)
            })
            .map_err(|e| e.to_string())?;
        prepare(&source, contents)
    })
    .await
    .map_err(|e| e.to_string())
    .and_then(|r| r);
    let result = records(&path, result).await;
    Some((path, result))
}

/// The Open dialog's title. The dialog has no extension filter.
const OPEN_TITLE: &str = "Open drawing or structure";

/// Opens the files the user chooses, each in a tab.
pub(super) fn open_dialog(
    #[cfg(target_arch = "wasm32")] handles: Vec<(
        super::document_tab::TabId,
        wasm_bindgen::JsValue,
    )>,
) -> Task<Message> {
    // The page that opted in chooses the drawing; it opens as a chosen file.
    #[cfg(target_arch = "wasm32")]
    if let Some(callback) = crate::web::open_hook() {
        let open = crate::web::host_open(callback);
        return Task::future(open).then(move |opened| {
            let files = opened.map(|opened| {
                Vec::from_iter(opened.map(|(contents, format, name)| Picked {
                    path: super::host_tabs::opened_path(name.as_deref(), &format, &contents),
                    contents,
                    handle: None,
                }))
            });
            open_picked(files, handles.clone())
        });
    }
    // Accept supported extensions without relying on macOS type
    // registration; the worker validates the content.
    Task::future(pick(OPEN_TITLE, None, true, super::import::open_limit)).then(move |files| {
        open_picked(
            files,
            #[cfg(target_arch = "wasm32")]
            handles.clone(),
        )
    })
}

#[cfg(any(target_arch = "wasm32", test))]
pub(super) async fn browser_owner<H>(
    handle: &H,
    handles: Vec<(TabId, H)>,
    same_entry: impl AsyncFn(&H, &H) -> Result<bool, String>,
) -> Result<Option<TabId>, String> {
    for (id, other) in handles {
        if same_entry(handle, &other).await? {
            return Ok(Some(id));
        }
    }
    Ok(None)
}

/// Opens read files as tabs in this order, or reports why they could not be read.
pub(super) fn open_picked(
    files: Result<Vec<Picked>, String>,
    #[cfg(target_arch = "wasm32")] handles: Vec<(
        super::document_tab::TabId,
        wasm_bindgen::JsValue,
    )>,
) -> Task<Message> {
    match files.map(orca_pairs) {
        Ok(files) => files.into_iter().fold(Task::none(), |task, (file, xyz)| {
            match xyz {
                Some(Ok(xyz)) => {
                    return task.chain(Task::perform(
                        prepare_orca_pair(file, xyz),
                        Message::FilePrepared,
                    ));
                }
                Some(Err(error)) => {
                    return task.chain(Task::done(Message::FilePrepared(Some((
                        file.path,
                        Err(error),
                    )))));
                }
                None => {}
            }
            #[cfg(target_arch = "wasm32")]
            let handles = handles.clone();
            // The browser prepares each file on the page's thread, which holds the page.
            #[cfg(target_arch = "wasm32")]
            let task = task.chain(Task::done(Message::Opening));
            task.chain(Task::perform(
                async move {
                    let (path, result) = prepare_contents(file.path, Ok(file.contents)).await?;
                    #[cfg(target_arch = "wasm32")]
                    let result = match (file.handle, result) {
                        (Some(handle), Ok(prepared))
                            // These imports start an untitled drawing.
                            if !matches!(
                                &prepared,
                                Prepared::Picture(..)
                                    | Prepared::Records(..)
                                    | Prepared::Calculation(..)
                                    | Prepared::Frames(..)
                                    | Prepared::Cif(..)
                                    | Prepared::Cube(..)
                            ) =>
                        {
                            BrowserFile::check(handle, handles).await.map(|file| Prepared::Browser {
                                file,
                                prepared: Box::new(prepared),
                            })
                        }
                        (_, result) => result,
                    };
                    Some((path, result))
                },
                Message::FilePrepared,
            ))
        }),
        Err(error) => Task::done(Message::FilePrepared(Some((PathBuf::new(), Err(error))))),
    }
}

/// The XYZ file an ORCA input reads, or why it cannot be told.
pub(super) type OrcaXyz = Option<Result<std::sync::Arc<Picked>, String>>;

/// A read failure must never turn a different folder's XYZ into the only
/// candidate for an ORCA input. Keep a readable same-folder match, and let
/// any other readable XYZ open separately.
pub(crate) fn check_unread_companions(
    files: &mut Vec<Picked>,
    unread: &[PathBuf],
    skipped: &mut Vec<String>,
) {
    if !unread.iter().any(|path| {
        path.extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("xyz"))
    }) {
        return;
    }
    let readable: std::collections::HashSet<_> =
        files.iter().map(|file| file.path.clone()).collect();
    files.retain(|file| {
        if !file
            .path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("inp"))
        {
            return true;
        }
        let Some(name) = xyz_reference(&String::from_utf8_lossy(&file.contents)) else {
            return true;
        };
        let beside = file.path.with_file_name(&name);
        if !unread.iter().any(|p| super::import::name(p) == name)
            || readable.contains(&beside) && !unread.contains(&beside)
        {
            return true;
        }
        skipped.push(format!(
            "Could not open {} because its geometry file {name} could not be read",
            super::import::name(&file.path)
        ));
        false
    });
}

/// Each file opened together, with the XYZ file it reads its geometry from
/// when it is an ORCA input whose first job's `* xyzfile` line names one of
/// the others by its exact file name: the one in the input's folder, else the
/// only one of that name. Several of that name, none beside the input, is
/// refused for that input. Only the files given are read, never a sibling on
/// disk. Inputs naming the same XYZ file share one copy of it, and a paired
/// XYZ file opens as the inputs' geometry, not in a tab of its own.
pub(super) fn orca_pairs(files: Vec<Picked>) -> Vec<(Picked, OrcaXyz)> {
    use std::sync::Arc;
    let is = |file: &Picked, extension: &str| {
        file.path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case(extension))
    };
    let (xyz, rest): (Vec<_>, Vec<_>) = files
        .into_iter()
        .enumerate()
        .partition(|(_, file)| is(file, "xyz"));
    let xyz: Vec<_> = xyz
        .into_iter()
        .map(|(i, file)| (i, Arc::new(file)))
        .collect();
    let mut opened: Vec<_> = rest
        .into_iter()
        .map(|(i, file)| {
            let name = is(&file, "inp")
                .then(|| xyz_reference(&String::from_utf8_lossy(&file.contents)))
                .flatten();
            let pair = name.and_then(|name| {
                let mut named = xyz
                    .iter()
                    .map(|(_, file)| file)
                    .filter(|xyz| super::import::name(&xyz.path) == name);
                let mut beside = named
                    .clone()
                    .filter(|xyz| xyz.path.parent() == file.path.parent());
                let candidates = if let Some(first) = beside.next() {
                    (first, beside.next())
                } else {
                    (named.next()?, named.next())
                };
                match candidates {
                    (file, None) => Some(Ok(Arc::clone(file))),
                    _ => Some(Err(format!(
                        "Several files are named {name}. Open {} with the matching XYZ file.",
                        super::import::name(&file.path)
                    ))),
                }
            });
            (i, file, pair)
        })
        .collect();
    // Only unpaired XYZ files have no other owner. Each matched file is
    // still held by its input(s) in `opened`.
    opened.extend(
        xyz.into_iter()
            .filter_map(|(i, file)| Arc::try_unwrap(file).ok().map(|file| (i, file, None))),
    );
    opened.sort_by_key(|(i, ..)| *i);
    opened
        .into_iter()
        .map(|(_, file, pair)| (file, pair))
        .collect()
}

/// The file named by an ORCA input's `* xyzfile charge multiplicity name`
/// line, read as qcread reads it: in the first job only, before `$new_job`.
fn xyz_reference(input: &str) -> Option<String> {
    fn words(text: &str) -> impl Iterator<Item = &str> {
        text.split(|c: char| c.is_ascii_whitespace() || c == ',')
            .filter(|s| !s.is_empty())
    }
    for row in input.lines() {
        let row = row.split('#').next().unwrap_or_default().trim();
        if row.eq_ignore_ascii_case("$new_job") {
            break;
        }
        let Some(star) = row.strip_prefix('*') else {
            continue;
        };
        let mut fields = words(star);
        if !fields
            .next()
            .is_some_and(|kind| kind.eq_ignore_ascii_case("xyzfile"))
        {
            continue;
        }
        let name = match star.split_once('"') {
            Some((head, tail)) => (words(head).count() == 3)
                .then(|| tail.strip_suffix('"'))
                .flatten(),
            None => fields.nth(2).filter(|_| fields.next().is_none()),
        };
        return name
            .filter(|s| !s.trim().is_empty() && !s.contains('"'))
            .map(str::to_owned);
    }
    None
}

/// An ORCA input with the XYZ file it names, both opened by the user.
async fn prepare_orca_pair(input: Picked, xyz: std::sync::Arc<Picked>) -> Opened {
    let path = input.path.clone();
    let result = reshiki::task::spawn_blocking(move || {
        let file = reshiki::qcread::read_orca_with_xyz(
            &input.contents,
            &super::import::name(&xyz.path),
            &xyz.contents,
        )
        .map_err(|e| e.to_string())?;
        prepare_qc_file(super::import::name(&input.path), file)
    })
    .await
    .map_err(|e| e.to_string())
    .and_then(|r| r);
    Some((path, result))
}

/// Reads files one after another, so they open as tabs in this order.
pub(super) fn open_paths(paths: Vec<PathBuf>) -> Task<Message> {
    // An ORCA input may read its geometry from another of these files.
    #[cfg(not(target_arch = "wasm32"))]
    if ["inp", "xyz"].iter().all(|extension| {
        paths.iter().any(|path| {
            path.extension()
                .is_some_and(|e| e.eq_ignore_ascii_case(extension))
        })
    }) {
        let read = read_import_paths(paths, super::import::open_limit);
        return Task::future(read).then(|read| match read {
            Ok((files, skipped)) => skipped
                .into_iter()
                .fold(Task::none(), |task, error| {
                    task.chain(Task::done(Message::FilePrepared(Some((
                        PathBuf::new(),
                        Err(error),
                    )))))
                })
                .chain(open_picked(Ok(files))),
            Err(error) => open_picked(Err(error)),
        });
    }
    paths.into_iter().fold(Task::none(), |task, path| {
        task.chain(Task::perform(read(path), Message::FilePrepared))
    })
}

pub(super) async fn prepare_contents(path: PathBuf, contents: Result<Vec<u8>, String>) -> Opened {
    let source = path.clone();
    // Let "Opening…" show before this holds the page's thread. Two frames:
    // the first can be drawn before the app has taken the `Opening` message.
    #[cfg(target_arch = "wasm32")]
    for _ in 0..2 {
        crate::web::after_paint().await;
    }
    #[cfg(target_arch = "wasm32")]
    if source
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(reshiki::compatibility::is_native_extension)
    {
        let opened = match contents {
            Ok(data) => {
                let cancel = reshiki::browser_worker::Cancel::default();
                reshiki::browser_render::native::read(data, &cancel)
                    .await
                    .map(|(doc, view)| Prepared::Native(Box::new(doc), Some(NativeSource { view })))
                    .map_err(|error| format!("Could not open document: {error}"))
            }
            Err(error) => Err(error),
        };
        return Some((path, opened));
    }
    let result = reshiki::task::spawn_blocking(move || prepare(&source, contents?))
        .await
        .map_err(|e| e.to_string())
        .and_then(|r| r);
    let result = records(&path, result).await;
    Some((path, result))
}

pub(super) fn open_contents(file: Option<(PathBuf, Result<Vec<u8>, String>)>) -> Task<Message> {
    if let Some((path, contents)) = file {
        return Task::perform(prepare_contents(path, contents), Message::FilePrepared);
    }
    Task::none()
}

impl super::App {
    pub(super) fn drawing_save_target(&self, save_as: bool) -> (Option<PathBuf>, String) {
        let path = if save_as { None } else { self.tab.path.clone() };
        let name = self.document_name();
        // A file Save writes back keeps its name; an imported "co2.cif", or
        // an "a.sdf" opened from GitHub, suggests "co2.rsk".
        let writable = self.tab.path.as_deref().is_some_and(|path| {
            kept_format(path).is_some()
                || path
                    .extension()
                    .and_then(|extension| extension.to_str())
                    .is_some_and(reshiki::compatibility::is_native_extension)
        });
        let name = if writable {
            name
        } else {
            let stem = std::path::Path::new(&name)
                .file_stem()
                .map_or(name.clone(), |s| s.to_string_lossy().into_owned());
            format!("{stem}.{}", reshiki::compatibility::NATIVE_EXTENSION)
        };
        (path, name)
    }

    /// A named edit opens beside the saved drawing without asking for a path.
    pub(super) fn open_drawing_named(&mut self, name: String) -> Task<Message> {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(path) = self
            .tab
            .path
            .as_ref()
            .and_then(|path| path.parent())
            .map(|parent| parent.join(&name))
            .filter(|path| path.is_file())
        {
            return Task::perform(read(path), Message::FilePrepared);
        }
        self.status = format!("{name} not found next to the current drawing");
        self.error = true;
        Task::none()
    }

    /// Every finished save of a tab still open, in front or behind it, comes
    /// here, with that tab in front.
    pub(super) fn file_saved(
        &mut self,
        epoch: u64,
        snapshot: Box<reshiki::document::Document>,
        result: Result<Option<Saved>, String>,
    ) -> iced::Task<super::Message> {
        #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
        let mut result = result;
        #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
        let written = match &mut result {
            Ok(Some(Saved::Written(saved))) if epoch == self.tab.file_epoch => {
                // Before a close, count the write as unsent so it asks whether to send it.
                self.github_unread(&saved.path);
                saved
                    .history
                    .take()
                    .map(|history| (saved.path.clone(), history))
            }
            _ => None,
        };
        #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
        let saved = matches!(&result, Ok(Some(Saved::Written(_)))) && epoch == self.tab.file_epoch;
        let task = self.drawing_saved(epoch, snapshot, result);
        #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
        let task = iced::Task::batch([task, self.github_saved(saved, written)]);
        task
    }

    fn drawing_saved(
        &mut self,
        epoch: u64,
        snapshot: Box<reshiki::document::Document>,
        result: Result<Option<Saved>, String>,
    ) -> iced::Task<super::Message> {
        self.file_io.saving = false;
        self.file_io.saving_tab = None;
        let snapshot = *snapshot;
        // The write still releases the serial save slot, but its dialog and
        // error belong to the document that started it.
        if epoch != self.tab.file_epoch {
            return iced::Task::none();
        }
        if !matches!(&result, Ok(Some(Saved::Written(_)))) {
            self.office.closing.retain(|id| *id != self.tab.id);
        }
        if result.is_err() {
            self.cancel_close();
        }
        match result {
            #[cfg(not(target_arch = "wasm32"))]
            Ok(Some(Saved::StructureCopy(path))) => {
                self.cancel_close();
                self.pending = None;
                self.file_export_succeeded(&path);
                self.status = export_status(&path, &[], false);
                self.status.push_str(" · Structure only");
                if self.dirty() {
                    self.status.push_str(" · Save as .rsk to keep your edits");
                }
                self.error = false;
            }
            Ok(Some(Saved::Conflict(owner))) => {
                self.cancel_close();
                self.pending = None;
                self.status = "File already open in another tab · Choose a different name".into();
                self.error = true;
                self.save_conflict(owner);
            }
            Ok(Some(Saved::Written(saved))) => {
                #[cfg(target_arch = "wasm32")]
                let path = {
                    // The page keeps the drawing; the tab keeps its name.
                    if saved.hosted {
                        self.tab.mark_saved(snapshot);
                        self.status = "Document saved".into();
                        self.error = false;
                        return self.after_save();
                    }
                    let Some(handle) = saved.handle else {
                        self.pending = None;
                        self.status = download_status(
                            &saved.path.file_name().unwrap_or_default().to_string_lossy(),
                        );
                        self.error = false;
                        return Task::none();
                    };
                    self.tab.file_handle = Some(handle);
                    saved.path
                };
                #[cfg(not(target_arch = "wasm32"))]
                let path = saved.path;
                // Save As in ChemDraw format writes figures as plain lines and text.
                let lost: Vec<_> = kept_format(&path)
                    .map(|format| figure_settings_lost(format, &snapshot).collect())
                    .unwrap_or_default();
                // Continue the save dialog's action only when nothing is left unsaved.
                self.tab.mark_saved(snapshot);
                if self
                    .tab
                    .office
                    .as_ref()
                    .is_some_and(|binding| !binding.same_path(&path))
                {
                    self.detach_office();
                }
                let rebound_export = self.rebind_recent_export(&path);
                self.tab.path = Some(path);
                #[cfg(not(target_arch = "wasm32"))]
                self.follow_disk(saved.fingerprint);
                // A file saved in a format keeps it without asking.
                self.tab.keep_format = true;
                self.tab.untitled_name = None;
                self.status = if self.office_document() {
                    if self
                        .tab
                        .office
                        .as_ref()
                        .is_some_and(|binding| binding.host == Host::LibreOffice)
                    {
                        "Saved for LibreOffice · Check the update in the document"
                    } else {
                        "Drawing updated in Office · Save the Office document"
                    }
                    .into()
                } else {
                    "Document saved".into()
                };
                if !lost.is_empty() {
                    self.status
                        .push_str(&format!(" · ChemDraw keeps no {}", lost.join(" or ")));
                }
                #[cfg(not(target_arch = "wasm32"))]
                if !saved.warnings.is_empty() {
                    self.status.push_str(" · Check format details\n");
                    self.status.push_str(&saved.warnings.join("\n"));
                }
                self.error = false;
                if rebound_export.is_err() {
                    self.status
                        .push_str(" · Could not remember export settings");
                }
                return self.after_save();
            }
            // A cancelled Save As or a failed save also cancels the dialog's action.
            Ok(None) => self.pending = None,
            Err(e) => {
                self.pending = None;
                #[cfg(not(target_arch = "wasm32"))]
                if e == watch::CONFLICT {
                    self.disk_save_conflict();
                }
                self.status = e;
                self.error = true;
            }
        }
        iced::Task::none()
    }

    /// After a save kept the drawing: go on with the save dialog's action when
    /// nothing is left unsaved, or ask again about edits made meanwhile.
    fn after_save(&mut self) -> iced::Task<super::Message> {
        if !self.dirty() {
            self.clear_recovery();
            if let Some(action) = self.pending.take() {
                return self.perform(action);
            }
        } else if self.pending.is_some() {
            // Edits made during the write need another answer before
            // New, Open or Close can continue.
            #[cfg(target_arch = "wasm32")]
            {
                self.prompt = Some(super::prompt::Prompt::Save(self.document_name()));
            }
            #[cfg(not(target_arch = "wasm32"))]
            return ask_to_save(self.document_name());
        }
        iced::Task::none()
    }

    /// Opens a read file in a new tab, or in the tab in front if it is an
    /// unchanged empty Untitled drawing. A file that is already open brings
    /// its tab to the front.
    pub(super) fn file_prepared(&mut self, opened: Opened) -> iced::Task<super::Message> {
        if self.updates.restarting {
            return iced::Task::none();
        }
        // The file may open in another tab, which would park this status.
        #[cfg(target_arch = "wasm32")]
        if self.status == OPENING {
            self.status = super::READY.into();
        }
        let Some((path, result)) = opened else {
            return iced::Task::none();
        };
        let calculation = matches!(&result, Ok(Prepared::Calculation(_)));
        match result {
            #[cfg(target_arch = "wasm32")]
            Ok(Prepared::Browser { file, prepared }) => {
                if let Some(check) = file.recheck(self.browser_file_handles()) {
                    return Task::perform(
                        async move {
                            let result =
                                check.await.map(|file| Prepared::Browser { file, prepared });
                            Some((path, result))
                        },
                        Message::FilePrepared,
                    );
                }
                let BrowserFile {
                    handle, duplicate, ..
                } = file;
                if self.open_browser_duplicate(duplicate) {
                    return Task::none();
                }
                // An import may complete in the background. Only the new
                // tab owns the handle, and only after a successful parse.
                if matches!(*prepared, Prepared::Phase(_)) {
                    return self.file_prepared(Some((path, Ok(*prepared))));
                }
                if let Prepared::Studio3d(text) = *prepared {
                    if let Some(tab) = self.open_studio3d_from_file(path, text) {
                        tab.file_handle = Some(handle);
                    }
                    return Task::none();
                }
                let task = self.file_prepared(Some((path, Ok(*prepared))));
                self.tab.file_handle = Some(handle);
                return task;
            }
            Err(error) => {
                self.file_open_failed(&error);
                self.status = error;
                self.error = true;
            }
            #[cfg(not(target_arch = "wasm32"))]
            Ok(Prepared::Gbw(bytes)) => {
                self.clear_file_open_error();
                return self.start_gbw(path, bytes);
            }
            Ok(Prepared::Cube(cube)) => return self.open_cube(&path, *cube),
            // Side by side, as an unsaved drawing with the file's name: Save
            // cannot write an SD file back.
            Ok(Prepared::Records(batch) | Prepared::Calculation(batch)) => {
                let name = super::import::name(&path);
                let Some((doc, placed, total)) = super::import::side_by_side(batch.drawings) else {
                    let error = format!("Could not open {name}: it has no structure");
                    self.file_open_failed(&error);
                    self.status = error;
                    self.error = true;
                    return Task::none();
                };
                self.open_target(None);
                self.show_opened(doc, None);
                self.file_opened(&path);
                if let Some(stored) = self.tab.doc.science.results.last()
                    && (!calculation || has_calculated_results(&stored.result))
                {
                    let result = stored.result.clone();
                    self.tab
                        .xtb
                        .uv_vis
                        .remember_companions(&result, &batch.warnings);
                    self.xtb_show_result(&result);
                    if path
                        .extension()
                        .is_some_and(|extension| extension.eq_ignore_ascii_case("gbw"))
                        && result.orbitals.is_some()
                    {
                        let _ = self.xtb_action(super::xtb::Action::Palette(
                            super::xtb::palette::Action::View(super::xtb::View::Orbitals),
                        ));
                    }
                }
                self.tab.untitled_name = Some(name);
                self.tab.mark_saved(reshiki::document::Document::default());
                // A record that no longer fits in one drawing is left out, and
                // the status says so in amber, as an open from GitHub does.
                if placed < total {
                    self.status =
                        format!("Opened {placed} of {total} structures · The rest don't fit");
                }
                if calculation {
                    self.status.clear();
                }
                for warning in batch.warnings {
                    if !self.status.is_empty() {
                        self.status.push_str(" · ");
                    }
                    if let Some(status) = warning.strip_suffix(" · results available") {
                        self.status.push_str(status);
                        self.status.push_str(if self.xtb.dock.inspector {
                            " · results at the right"
                        } else {
                            " · results below"
                        });
                    } else {
                        self.status.push_str(&warning);
                    }
                }
                #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
                if placed < total {
                    self.github.amber = Some(self.status.clone());
                }
            }
            Ok(Prepared::Cif(file)) => {
                return self.choose_cif(file, None);
            }
            Ok(Prepared::Frames(file)) => {
                self.clear_file_open_error();
                // One sheet at a time: files opened together wait their turn.
                if self.frames_import.is_some() || !self.frames_queue.is_empty() {
                    self.frames_queue.push_back((path, *file));
                } else {
                    return self.ask_frames_import(path, *file);
                }
            }
            Ok(Prepared::Phase(diagram)) => {
                #[cfg(not(feature = "desktop-lite"))]
                self.open_phase_diagram(diagram);
                #[cfg(feature = "desktop-lite")]
                {
                    drop(diagram);
                    self.studio_file_needs_full(path);
                }
                return Task::none();
            }
            Ok(Prepared::Studio3d(text)) => {
                #[cfg(not(feature = "desktop-lite"))]
                self.open_studio3d_from_file(path, text);
                #[cfg(feature = "desktop-lite")]
                {
                    drop(text);
                    self.studio_file_needs_full(path);
                }
                return Task::none();
            }
            Ok(Prepared::Import {
                format,
                contents,
                loss,
            }) => {
                // A ChemDraw or MOL file stays the tab's file, as a drawing does.
                let tabs = self.strip().count();
                if !self
                    .open_target(Some(path.as_path()).filter(|path| kept_format(path).is_some()))
                {
                    return Task::none();
                }
                if self.strip().count() > tabs {
                    self.tabs.opening.push((self.tab.id, self.tab.file_epoch));
                }
                self.tab.chemdraw_loss = loss;
                let task = self.run(
                    super::Request::import(format, &contents),
                    super::Job::ImportFile(path),
                );
                #[cfg(any(windows, target_os = "linux"))]
                self.desktop_import_started();
                return task;
            }
            Ok(Prepared::Native(doc, source)) => {
                #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
                let kept = self.github_opened(&path);
                #[cfg(any(target_arch = "wasm32", feature = "desktop-lite"))]
                let kept = iced::Task::none();
                if self.open_target(Some(&path)) {
                    self.file_opened(&path);
                    self.show_opened(*doc, Some(path));
                    #[cfg(not(target_arch = "wasm32"))]
                    self.follow_disk(source.as_ref().map(|s| s.fingerprint));
                    if let Some(view) = source.and_then(|s| s.view) {
                        self.restore_view(view);
                    }
                }
                return kept;
            }
            Ok(Prepared::Picture(doc, warning)) => {
                self.open_target(None);
                self.show_opened(*doc, None);
                self.file_opened(&path);
                self.tab.untitled_name = path
                    .file_stem()
                    .map(|name| name.to_string_lossy().into_owned());
                self.tab.mark_saved(reshiki::document::Document::default());
                let name = path
                    .file_name()
                    .unwrap_or(path.as_os_str())
                    .to_string_lossy();
                self.status = match warning {
                    None => format!("Opened the editable drawing from {name}"),
                    Some(warning) => format!("Opened {name} as a picture: {warning}"),
                };
            }
        }
        iced::Task::none()
    }

    /// Show `doc`, read from `path`, in the target tab with a fresh history.
    pub(super) fn show_opened(&mut self, doc: reshiki::document::Document, path: Option<PathBuf>) {
        self.clear_recovery();
        self.begin_file_epoch();
        self.tab.doc = doc;
        self.sync_drawing_defaults();
        self.tab.styles.editor = None;
        self.theme_library.leave_editor();
        self.tab.mark_saved(self.tab.doc.clone());
        self.tab.path = path;
        self.tab.keep_format = false;
        #[cfg(target_arch = "wasm32")]
        {
            self.tab.file_handle = None;
        }
        self.tab.untitled_name = None;
        self.tab.history = super::History::default();
        self.tab.revision = self.tab.revision.wrapping_add(1);
        self.tab.analysis = None;
        self.tab.labels_dirty = true;
        self.tab.selected.clear();
        self.tab.pages = super::pages::State::default();
        if self.tab.doc.page_layout.is_some() {
            self.fit_pages(Some(0));
        } else {
            self.fit();
        }
        self.status = self
            .tab
            .path
            .as_deref()
            .and_then(|path| opened_results_status(path, &self.tab.doc))
            .unwrap_or_else(|| "Document opened".into());
        let incompatible = self
            .tab
            .doc
            .reactions
            .iter()
            .filter(|reaction| {
                reshiki::reactions::Role::ALL
                    .into_iter()
                    .any(|role| !reaction.participants(role).is_empty())
                    && self.tab.doc.arrows.iter().any(|arrow| {
                        arrow.id == reaction.arrow
                            && reshiki::arrows::Preset::from_kind(&arrow.kind)
                                .reaction_role_refusal()
                                .is_some()
                    })
            })
            .count();
        if incompatible > 0 {
            let (noun, verb) = if incompatible == 1 {
                ("arrow", "has")
            } else {
                ("arrows", "have")
            };
            self.status.push_str(&format!(
                " · Warning: {incompatible} {noun} {verb} incompatible reaction roles"
            ));
        }
        self.error = false;
    }

    /// Show the opened drawing as it was saved, unless that view shows none
    /// of it (or of its pages): then it stays fitted.
    fn restore_view(&mut self, view: reshiki::document::View) {
        // A view saved in a larger window shows only part of it on a phone.
        if self.phone_layout() {
            return;
        }
        let camera = crate::canvas::Camera {
            center: view.center,
            // The range the camera itself keeps; reveals go down to 0.001.
            zoom: view.zoom.clamp(0.001, 5.),
        };
        let paper = self.guides.paper(iced::Rectangle::with_size(self.viewport));
        let (half_x, half_y) = (
            camera.world_len(paper.width / 2.),
            camera.world_len(paper.height / 2.),
        );
        let layout = self.tab.doc.page_layout.as_ref();
        let pages: Vec<_> = layout
            .map(|layout| {
                (0..layout.count())
                    .filter_map(|i| layout.bounds(i))
                    .collect()
            })
            .unwrap_or_default();
        let shown = |(lo, hi): &(reshiki::document::Point, reshiki::document::Point)| {
            (lo.x - half_x..=hi.x + half_x).contains(&camera.center.x)
                && (lo.y - half_y..=hi.y + half_y).contains(&camera.center.y)
        };
        if !std::iter::once(self.tab.doc.bounds())
            .chain(pages.iter().copied())
            .any(|bounds| shown(&bounds))
        {
            return;
        }
        // Page controls act on the page nearest the middle of the view.
        let away = |(lo, hi): &(reshiki::document::Point, reshiki::document::Point)| {
            lo.lerp(*hi, 0.5).distance(camera.center)
        };
        if let Some((page, _)) = pages
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| away(a).total_cmp(&away(b)))
        {
            self.tab.pages.active = page;
        }
        self.tab.camera = camera;
        self.tab.pages.fit = None;
        self.tab.fit_to_view = false;
    }

    /// Save, or Save as in `format`. The first Save of a ChemDraw or MOL file
    /// asks whether to keep its format.
    pub(super) fn save_drawing(&mut self, save_as: Option<&'static str>) -> Task<Message> {
        self.front_pending();
        if save_as.is_none()
            && !self.tab.keep_format
            && let Some(format) = self.tab.path.as_deref().and_then(kept_format)
        {
            self.prompt = Some(super::prompt::Prompt::KeepFormat(format));
            return Task::none();
        }
        // Results above 5 MB: asked once per document, before an .rsk save.
        let native = save_as.map_or_else(
            || self.tab.path.as_deref().and_then(kept_format).is_none(),
            |format| format == reshiki::compatibility::NATIVE_EXTENSION,
        );
        if native && self.xtb_size_question(save_as.map_or(Message::Save, Message::SaveFormat)) {
            return Task::none();
        }
        self.save_drawing_to(
            save_as.is_some(),
            None,
            save_as.unwrap_or(reshiki::compatibility::NATIVE_EXTENSION),
            #[cfg(not(target_arch = "wasm32"))]
            None,
            #[cfg(target_arch = "wasm32")]
            None,
        )
    }

    /// Save as opens one system panel. The browser saves .rsk only.
    pub(super) fn save_as(&mut self) -> Task<Message> {
        #[cfg(target_arch = "wasm32")]
        return self.save_drawing(Some(reshiki::compatibility::NATIVE_EXTENSION));
        #[cfg(not(target_arch = "wasm32"))]
        {
            if self.file_io.saving {
                self.status = "A document save is already in progress".into();
                return Task::none();
            }
            let tab = self.tab.id;
            let epoch = self.tab.file_epoch;
            let name = self.drawing_save_target(true).1;
            let name = std::path::Path::new(&name)
                .with_extension(reshiki::compatibility::NATIVE_EXTENSION)
                .to_string_lossy()
                .into_owned();
            let directory = self
                .tab
                .path
                .as_deref()
                .and_then(std::path::Path::parent)
                .filter(|path| !path.as_os_str().is_empty())
                .map(std::path::Path::to_owned);
            self.file_io.saving = true;
            self.file_io.saving_tab = Some(tab);
            pick_save_as(name, directory, self.appearance.chemdraw_format)
                .map(move |result| Message::SaveAsPicked(tab, epoch, result))
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn save_as_picked(
        &mut self,
        tab: super::document_tab::TabId,
        epoch: u64,
        result: Result<Option<PathBuf>, String>,
    ) -> Task<Message> {
        if self.file_io.saving_tab != Some(tab) {
            return Task::none();
        }
        self.file_io.saving = false;
        self.file_io.saving_tab = None;
        let Some(index) = self
            .strip()
            .position(|drawing| drawing.id == tab && drawing.file_epoch == epoch)
        else {
            return Task::none();
        };
        let path = match result {
            Ok(Some(path)) => path,
            Ok(None) => return Task::none(),
            Err(error) => {
                self.status = format!("Could not save the drawing: {error}");
                self.error = true;
                return Task::none();
            }
        };
        self.select_tab(index);
        if exchange_format(&path).is_none()
            && self.xtb_size_question(Message::SaveAsPath(path.clone()))
        {
            return Task::none();
        }
        self.save_as_path(path)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn save_as_path(&mut self, path: PathBuf) -> Task<Message> {
        self.save_drawing_to(
            true,
            None,
            reshiki::compatibility::NATIVE_EXTENSION,
            Some(path),
        )
    }

    /// Save writes this ChemDraw or MOL file in its own format from now on.
    pub(super) fn keep_format(&mut self) -> Task<Message> {
        self.front_pending();
        self.tab.keep_format = true;
        self.save_drawing(None)
    }

    pub(super) fn save_drawing_named(&mut self, name: String) -> Task<Message> {
        let then = Message::Xtb(super::xtb::Action::Palette(
            super::xtb::palette::Action::SaveNamed(name.clone()),
        ));
        if self.xtb_size_question(then) {
            return Task::none();
        }
        self.save_drawing_to(
            true,
            Some(name),
            reshiki::compatibility::NATIVE_EXTENSION,
            #[cfg(not(target_arch = "wasm32"))]
            None,
            #[cfg(target_arch = "wasm32")]
            None,
        )
    }

    // showSaveFilePicker can truncate its selection before returning the
    // handle. We cannot check isSameEntry first, so offer a download when
    // another open document could be overwritten by the picker itself.
    #[cfg(target_arch = "wasm32")]
    pub(super) fn can_pick_save_target(&self) -> bool {
        crate::web::can_save_file()
            && !self
                .tabs
                .background
                .iter()
                .any(|tab| tab.file_handle.is_some())
    }

    #[cfg(target_arch = "wasm32")]
    pub(super) fn save_download(&mut self, name: String) -> Task<Message> {
        if self.active_is_studio3d() {
            let name = name.trim();
            let name = if super::studio3d::is_studio3d_path(std::path::Path::new(name)) {
                name.to_owned()
            } else {
                format!("{name}.rsk3d.json")
            };
            return self.save_studio3d_document(true, Some(name));
        }
        self.save_drawing_to(
            true,
            None,
            reshiki::compatibility::NATIVE_EXTENSION,
            Some(name),
        )
    }

    fn save_drawing_to(
        &mut self,
        save_as: bool,
        name: Option<String>,
        #[cfg_attr(target_arch = "wasm32", expect(unused_variables))] format: &'static str,
        #[cfg(not(target_arch = "wasm32"))] destination: Option<PathBuf>,
        #[cfg(target_arch = "wasm32")] download_name: Option<String>,
    ) -> Task<Message> {
        #[cfg(not(target_arch = "wasm32"))]
        let office = self.tab.office.clone();
        #[cfg(not(target_arch = "wasm32"))]
        let office_host = office
            .as_ref()
            .filter(|_| self.office_document() && !save_as)
            .map(|binding| binding.host);
        let (path, suggested_name) = match name {
            Some(name) => (None, name),
            None => self.drawing_save_target(save_as),
        };
        #[cfg(not(target_arch = "wasm32"))]
        let path = destination.or(path);
        #[cfg(not(target_arch = "wasm32"))]
        let baseline = if save_as { None } else { self.save_baseline() };
        // Save as from "caffeine.cdxml", or in another format, renames the suggestion.
        #[cfg(not(target_arch = "wasm32"))]
        let suggested_name = if path.is_none()
            && (format != reshiki::compatibility::NATIVE_EXTENSION
                || kept_format(std::path::Path::new(&suggested_name)).is_some())
        {
            std::path::Path::new(&suggested_name)
                .with_extension(format)
                .to_string_lossy()
                .into_owned()
        } else {
            suggested_name
        };
        #[cfg(not(target_arch = "wasm32"))]
        let engine = self.engine.clone();
        if self.file_io.saving {
            // Only this tab's own save can go on with the dialog's action.
            if self.file_io.saving_tab != Some(self.tab.id) {
                self.pending = None;
            }
            self.status = "A document save is already in progress".into();
            return Task::none();
        }
        // The page that opted in keeps the drawing in place of a download.
        #[cfg(target_arch = "wasm32")]
        let hosted = crate::web::save_hook().map(|callback| {
            let details = crate::web::SaveDetails {
                // The user's command, even when a drawing with no name yet
                // makes Save ask where, as Save As does.
                save_as,
                // The page gets a native drawing, whatever the tab's file.
                name: if std::path::Path::new(&suggested_name)
                    .extension()
                    .and_then(|extension| extension.to_str())
                    .is_some_and(reshiki::compatibility::is_native_extension)
                {
                    suggested_name.clone()
                } else {
                    std::path::Path::new(&suggested_name)
                        .with_extension(reshiki::compatibility::NATIVE_EXTENSION)
                        .to_string_lossy()
                        .into_owned()
                },
                document: self.tab.id.0.to_string(),
                revision: super::host_tabs::revision(&self.tab),
            };
            (callback, details)
        });
        #[cfg(target_arch = "wasm32")]
        let can_pick = self.can_pick_save_target();
        #[cfg(target_arch = "wasm32")]
        if hosted.is_none()
            && download_name.is_none()
            && !can_pick
            && (save_as || path.is_none() || self.tab.file_handle.is_none())
        {
            self.prompt = Some(super::prompt::Prompt::Download {
                name: suggested_name,
                action: super::prompt::Download::Drawing,
            });
            return self.focus_download_name();
        }
        self.file_io.saving = true;
        self.file_io.saving_tab = Some(self.tab.id);
        #[cfg(not(target_arch = "wasm32"))]
        if office_host == Some(Host::Microsoft365) {
            self.status = ADDIN_SAVE_STATUS.into();
            self.error = false;
        }
        let snapshot = std::sync::Arc::new(self.tab.doc.clone());
        let save_snapshot = self.tab.xtb.orbitals.save_snapshot((*snapshot).clone());
        #[cfg(not(target_arch = "wasm32"))]
        let export_snapshot = std::sync::Arc::clone(&snapshot);
        #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
        let github_root = self.github.root.clone();
        let view = Some(reshiki::document::View {
            center: self.tab.camera.center,
            zoom: self.tab.camera.zoom,
        });
        let epoch = self.tab.file_epoch;
        let tab = self.tab.id;
        #[cfg(not(target_arch = "wasm32"))]
        let open_paths = self.open_file_paths();
        #[cfg(target_arch = "wasm32")]
        let mut handles = self.browser_file_handles();
        #[cfg(target_arch = "wasm32")]
        handles.retain(|(id, _)| *id != tab);
        #[cfg(target_arch = "wasm32")]
        let handle = if !save_as && path.is_some() {
            self.tab.file_handle.clone()
        } else {
            None
        };
        Task::perform(
            async move {
                #[cfg(target_arch = "wasm32")]
                {
                    let cancel = reshiki::browser_worker::Cancel::default();
                    let bytes =
                        reshiki::browser_render::native::save(&save_snapshot, view, &cancel);
                    if let Some((callback, details)) = hosted {
                        let path = PathBuf::from(&details.name);
                        let bytes = bytes.await?;
                        let kept = crate::web::host_save(&callback, &bytes, details).await?;
                        return Ok(kept.then_some(Saved::Written(Written {
                            path,
                            handle: None,
                            hosted: true,
                        })));
                    }
                    let handle = if let Some(handle) = handle {
                        Some(handle)
                    } else if download_name.is_none() && can_pick {
                        let Some(handle) = crate::web::save_file_picker(
                            &native_drawing_name(&suggested_name),
                            "ReShiki drawing",
                            reshiki::compatibility::NATIVE_EXTENSIONS,
                        )
                        .await?
                        else {
                            return Ok(None);
                        };
                        Some(handle)
                    } else {
                        None
                    };
                    if let Some(handle) = &handle {
                        crate::web::request_write_permission(handle).await?;
                    }
                    let path = if let Some(handle) = &handle {
                        use wasm_bindgen::JsValue;
                        if let Some(owner) =
                            browser_owner(handle, handles, crate::web::same_entry).await?
                        {
                            return Ok(Some(Saved::Conflict(owner)));
                        }
                        let name = js_sys::Reflect::get(handle, &JsValue::from_str("name"))
                            .ok()
                            .and_then(|name| name.as_string())
                            .ok_or("The save file has no name")?;
                        if native_drawing_name(&name) != name {
                            return Err(
                                "Choose a file name ending in .rsk to save the drawing".into()
                            );
                        }
                        PathBuf::from(name)
                    } else {
                        PathBuf::from(native_drawing_name(
                            download_name.as_deref().unwrap_or(&suggested_name).trim(),
                        ))
                    };
                    let bytes = bytes.await?;
                    if let Some(handle) = &handle {
                        crate::web::write_file(handle, &bytes).await?;
                    } else {
                        write(&path, &bytes)?;
                    }
                    Ok(Some(Saved::Written(Written {
                        path,
                        handle,
                        hosted: false,
                    })))
                }
                #[cfg(not(target_arch = "wasm32"))]
                {
                    let path = if let Some(p) = path {
                        p
                    } else {
                        let Some(path) = save_path("Save drawing", &suggested_name, format).await
                        else {
                            return Ok(None);
                        };
                        path
                    };
                    // A Save As spelling that names the same host file still uses
                    // its original authorized path and acknowledgement protocol.
                    let path = office
                        .as_ref()
                        .filter(|binding| binding.same_path(&path))
                        .map_or(path.clone(), |binding| binding.path.clone());
                    let exchange = exchange_format(&path);
                    if exchange.is_some() && export_snapshot.has_smarts() {
                        return Err("Save as .rsk to keep the SMARTS query".into());
                    }
                    let copy = exchange.filter(|format| structure_copy(format));
                    if let Some((owner, _)) = open_paths.into_iter().find(|(id, other)| {
                        (*id != tab || copy.is_some()) && crate::session::same_file(other, &path)
                    }) {
                        if owner == tab {
                            return Err("Choose another name for the structure copy".into());
                        }
                        return Ok(Some(Saved::Conflict(owner)));
                    }
                    // A drawing kept in a GitHub repository is shared: each
                    // person's view stays out of its commits and versions.
                    #[cfg(not(feature = "desktop-lite"))]
                    let github = github_root.as_deref().is_some_and(|root| {
                        reshiki::github::workcopy::locate(root, &path).is_some()
                    });
                    #[cfg(feature = "desktop-lite")]
                    let github = false;
                    let view = view.filter(|_| !github);
                    // A ChemDraw or MOL file is written by the chemistry engine.
                    let (exported, export_history, warnings) = match exchange {
                        Some(format) if copy.is_none() => {
                            // History opens native drawings, including for working copies saved in other formats.
                            let history = github.then(|| std::sync::Arc::clone(&export_snapshot));
                            let (bytes, warnings) = reshiki::formats::write_with_details(
                                std::sync::Arc::unwrap_or_clone(export_snapshot),
                                format,
                                &engine,
                                reshiki::formats::SvgText::Live,
                            )
                            .await?;
                            (Some(bytes), history, warnings)
                        }
                        _ => (None, None, Vec::new()),
                    };
                    let saved = reshiki::task::spawn_blocking(move || {
                        let native = exchange.is_none();
                        let bytes = match (copy, exported) {
                            (Some(format), _) => {
                                reshiki::structure_files::write(&save_snapshot, format)?
                            }
                            (_, Some(bytes)) => bytes,
                            (_, None) => save_snapshot.file_json_with_view(view)?,
                        };
                        #[cfg(any(windows, target_os = "linux"))]
                        let _target_owner = if office.as_ref().is_some_and(|binding| {
                            binding.lease.is_some() && binding.same_path(&path)
                        }) {
                            None // The GUI owns this lease's fence, including this clone.
                        } else {
                            Some(crate::desktop::write_target(&path)?)
                        };
                        let office_host = if let Some(binding) =
                            office.as_ref().filter(|binding| binding.same_path(&path))
                        {
                            if !binding.writable() {
                                return Err(OFFICE_SESSION_ENDED.to_owned());
                            }
                            Some(binding.host)
                        } else {
                            None
                        };
                        let fingerprint = if native && !github && office_host.is_none() {
                            let fingerprint = watch::Fingerprint::written(&bytes);
                            watch::before_save(&path, baseline)?;
                            Some(fingerprint)
                        } else {
                            None
                        };
                        if save_backend(office_host) == SaveBackend::Addin {
                            reshiki::office_addin::save(&path, &bytes)?;
                        } else {
                            #[cfg(windows)]
                            super::windows_libreoffice_save::save(&path, &bytes, office_host)?;
                            #[cfg(not(windows))]
                            write(&path, &bytes)?;
                        }
                        if copy.is_some() {
                            return Ok(Saved::StructureCopy(path));
                        }
                        let history = github.then(|| match export_history {
                            Some(doc) => doc.file_json(),
                            None => Ok(bytes),
                        });
                        Ok(Saved::Written(Written {
                            path,
                            fingerprint,
                            history,
                            warnings,
                        }))
                    })
                    .await
                    .map_err(|error| error.to_string())??;
                    Ok(Some(saved))
                }
            },
            move |result| {
                Message::Saved(
                    epoch,
                    Box::new(std::sync::Arc::unwrap_or_clone(snapshot)),
                    result,
                )
            },
        )
    }

    pub(super) fn discard_pending(&mut self) -> Task<Message> {
        self.front_pending();
        match self.pending.take() {
            Some(Pending::CloseTab(id)) if id == self.tab.id => {
                return self.close_active_tab();
            }
            Some(Pending::CloseWindow(window, id, mut discarded)) => {
                discarded.push(id);
                return self.close_window(window, discarded);
            }
            _ => {}
        }
        Task::none()
    }

    pub(super) fn export_drawing(&mut self, format: &'static str) -> Task<Message> {
        if ["svg", "svg-office", "pdf", "png"].contains(&format) || cfg!(windows) && format == "emf"
        {
            return self.export_figure(format, false, self.appearance.export_editable_drawing);
        }
        let mut request = Request::molecule("export", self.tab.doc.clone());
        request.format = Some(format.into());
        self.run(request, Job::Export(format))
    }

    pub(super) fn structure_exported(
        &mut self,
        result: Result<Option<super::figure_export::Saved>, String>,
    ) {
        match result {
            Ok(Some(saved)) => {
                self.file_export_succeeded(&saved.path);
                // The other ChemDraw format served this one file.
                let chemical = self.tab.inspector_ui.chemical;
                if chemical.chemdraw()
                    && saved
                        .path
                        .extension()
                        .is_some_and(|e| e.eq_ignore_ascii_case(chemical.code()))
                {
                    self.tab.inspector_ui.chemical = self.appearance.chemdraw_format.into();
                }
                self.status =
                    export_status(&saved.path, &saved.details, cfg!(target_arch = "wasm32"));
                self.error = false;
            }
            Ok(None) => {
                self.status = "Export canceled".into();
                self.error = false;
            }
            Err(e) => {
                self.file_export_failed(&e, None);
                self.status = e;
                self.error = true;
            }
        }
    }
}

/// Drive the real parse worker after a unit test dispatches a legacy/Finder
/// Opened event.
#[cfg(test)]
pub(super) fn finish_dispatched_open(
    app: &mut super::App,
    path: PathBuf,
    contents: Result<Vec<u8>, String>,
) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let opened = runtime.block_on(prepare_contents(path, contents));
    let _ = app.update(super::Message::FilePrepared(opened));
}

#[cfg(test)]
pub(super) mod tests;

#[cfg(test)]
mod performance;

/// A browser download can still be blocked or cancelled after this handoff.
fn download_status(filename: &str) -> String {
    format!("Downloaded {filename}")
}

/// A native open names the file, its saved results, and anything outdated.
pub(in crate::app) fn opened_results_status(
    path: &std::path::Path,
    doc: &reshiki::document::Document,
) -> Option<String> {
    let plural = |n: usize| if n == 1 { "" } else { "s" };
    let damaged = reshiki::graphics::path_animation::repaired_warning(doc);
    let results = doc.science.results.len();
    let outdated_models = reshiki::models3d::check_staleness(doc, 0..doc.models.len())
        .into_iter()
        .filter(|&(_, stale)| stale)
        .count();
    if results == 0 && outdated_models == 0 && damaged.is_none() {
        return None;
    }
    let outdated_results = doc
        .science
        .results
        .iter()
        .filter(|stored| {
            doc.science
                .attachment(stored.attachment)
                .is_some_and(|link| link.freshness(doc) == reshiki::science::Freshness::Stale)
        })
        .count();
    let name = path
        .file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy();
    let mut parts = vec![format!("Opened {name}")];
    if results > 0 {
        let mut text = format!("{results} calculation result{}", plural(results));
        if outdated_results > 0 {
            text.push_str(&format!(" ({outdated_results} outdated)"));
        }
        parts.push(text);
    }
    if outdated_models > 0 {
        parts.push(format!(
            "{outdated_models} outdated 3D model{}",
            plural(outdated_models)
        ));
    }
    if outdated_results + outdated_models > 0 {
        parts.push("drawing changed".into());
    }
    parts.extend(damaged);
    Some(parts.join(" · "))
}

pub(super) fn export_status(path: &std::path::Path, details: &[String], browser: bool) -> String {
    let filename = path.file_name().unwrap_or_default().to_string_lossy();
    let mut status = if browser {
        download_status(&filename)
    } else {
        format!("Exported {filename}")
    };
    for detail in details {
        status.push_str(" · ");
        status.push_str(detail);
    }
    status
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[test]
fn wave_one_open_picker_has_a_short_title() {
    assert_eq!(OPEN_TITLE, "Open drawing or structure");
}
