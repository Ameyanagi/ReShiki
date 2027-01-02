//! The Import tab, and structure or picture files chosen or dropped on the window.
use super::files::Picked;
use super::workspace::{caret, hover_hint, muted_text};
use super::{App, Message};
use crate::canvas::Tool;
use iced::widget::canvas::{self, Geometry, Path as Outline, Stroke};
use iced::widget::{column, container, row, stack, text, text_editor, tooltip};
use iced::{Alignment, Border, Color, Element, Length, Rectangle, Renderer, Task, Theme, mouse};
use reshiki::canvas_theme::CanvasTheme;
use reshiki::chemistry::document::DrawingOptions;
use reshiki::document::{Document, Point};
use reshiki::engine::{ChemistryEngine, LocalEngine, Request};
use reshiki::metafile::PICTURE_EXTENSIONS as PICTURES;
use reshiki::pictures::Picture;
use std::path::{Path, PathBuf};

/// Widget id of the text box, focused whenever the tab opens.
pub(super) const INPUT: &str = "import-input";
pub(super) const SVG_IMPORT: &str = "Import SVG as drawing…";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum InputKind {
    #[default]
    Structure,
    Smarts,
    Name,
}
/// File extensions inserted as structures, with their import format. An SD
/// file is read one record at a time.
const STRUCTURES: [(&str, &str); 9] = [
    ("mol", "mol"),
    ("sdf", "mol"),
    ("rxn", "rxn"),
    ("cdxml", "cdxml"),
    ("cdx", "cdx"),
    ("cds", "cdx"),
    ("smi", "smiles"),
    ("smiles", "smiles"),
    ("smarts", "smarts"),
];

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Example(pub(super) &'static str, pub(super) &'static str);
impl std::fmt::Display for Example {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}
pub(super) const EXAMPLES: [Example; 4] = [
    Example("Ethanol", "CCO"),
    Example("Benzene", "c1ccccc1"),
    Example("Aspirin", "CC(=O)Oc1ccccc1C(=O)O"),
    Example("Caffeine", "Cn1c(=O)c2c(ncn2C)n(C)c1=O"),
];

#[derive(Debug, Clone)]
pub enum Action {
    InputKind(InputKind),
    Edit(text_editor::Action),
    ReplaceText(String),
    Clear,
    /// Opens or closes the Insert ▾ menu.
    Menu(bool),
    ExamplesMenu(bool),
    /// Import into this tab…: chosen files of any mix, drawings included,
    /// are inserted into the drawing in front.
    Choose,
    ChooseSvg,
    SvgRead(Ticket, Result<Vec<Picked>, String>),
    /// Files dropped on the desktop window, imported together.
    Files(Vec<PathBuf>),
    /// Chosen files, or files dropped on the browser page, already read, for
    /// the drawing they were chosen for or dropped on, with why any others
    /// could not be read.
    Read(Ticket, Result<(Vec<Picked>, Vec<String>), String>),
    Hovered(PathBuf),
    Dropped(PathBuf),
    Left,
    Cif(Ticket, Result<super::studio3d::cif::File, String>),
    Loaded(Ticket, Box<Result<Batch, String>>),
}

#[derive(Debug, Clone, Copy)]
pub struct Ticket {
    epoch: u64,
    revision: u64,
    /// Chosen in a dialog: drawings are inserted rather than opened, beside
    /// the ink rather than at the pointer.
    into_tab: bool,
}

/// Drawings read from files, in file order.
#[derive(Debug, Clone, Default)]
pub struct Batch {
    label: String,
    pub(super) drawings: Vec<Document>,
    pub(super) warnings: Vec<String>,
    /// Files left out, each with why; the rest are still inserted.
    pub(super) skipped: Vec<String>,
}

impl Batch {
    /// One drawing and its import warnings.
    pub(super) fn one(drawing: Document, warnings: Vec<String>) -> Self {
        Self {
            drawings: vec![drawing],
            warnings,
            ..Self::default()
        }
    }
}

#[derive(Default)]
pub struct State {
    pub kind: InputKind,
    pub input: text_editor::Content,
    /// Import format of the text in the box, or None while it is blank.
    format: Option<&'static str>,
    pub menu: bool,
    pub examples_menu: bool,
    hovered: Vec<PathBuf>,
    dropped: Vec<PathBuf>,
}
impl State {
    #[cfg(test)]
    pub fn is_blank(&self) -> bool {
        self.format.is_none()
    }
    pub fn set_text(&mut self, value: &str) {
        self.input = text_editor::Content::with_text(value);
        self.format = detect(value);
    }
}

fn detect(text: &str) -> Option<&'static str> {
    (!text.trim().is_empty()).then(|| reshiki::clipboard::text_format(text))
}
fn format_name(format: &str) -> &'static str {
    match format {
        "smarts" => "SMARTS",
        "inchi" => "InChI",
        "rxn" => "RXN",
        "mol" => "MOL",
        "cdxml" => "CDXML",
        "cif" => "CIF",
        "pdb" => "PDB",
        "poscar" => "POSCAR",
        "xyz" => "XYZ",
        "rsmi" => "Reaction SMILES",
        _ => "SMILES",
    }
}

/// File drag events from the window.
pub(super) fn drag_event(event: &iced::window::Event) -> Option<Message> {
    use iced::window::Event as E;
    Some(Message::Imports(match event {
        E::FileHovered(path) => Action::Hovered(path.clone()),
        E::FileDropped(path) => Action::Dropped(path.clone()),
        E::FilesHoveredLeft => Action::Left,
        _ => return None,
    }))
}

#[derive(Debug, PartialEq)]
enum Kind {
    Structure(&'static str),
    Picture,
    Drawing,
    /// A native drawing.
    Document,
    StudioDocument,
    /// A calculation input or output, which opens in its own tab.
    Calculation,
    Unsupported,
}
fn extension(path: &Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
}
pub(super) fn unsupported_file(path: &Path) -> String {
    match extension(path) {
        e if e.is_empty() => "Can't import this file".into(),
        e => format!("Can't import .{e}"),
    }
}
fn kind(path: &Path) -> Kind {
    let extension = extension(path);
    if extension == "json" || super::studio3d::is_studio3d_path(path) {
        Kind::StudioDocument
    } else if let Some((_, format)) = STRUCTURES.iter().find(|(e, _)| *e == extension) {
        Kind::Structure(format)
    } else if let Some(format) =
        reshiki::compatibility::file_format(path).filter(|f| reshiki::crystal::is_crystal_format(f))
    {
        Kind::Structure(format)
    } else if PICTURES.contains(&extension.as_str()) {
        Kind::Picture
    } else if matches!(extension.as_str(), "svg" | "pdf" | "emf") {
        // An EMF this platform can't play still carries a ReShiki drawing.
        Kind::Drawing
    } else if reshiki::compatibility::is_native_extension(&extension) {
        Kind::Document
    } else if super::files::is_qc_file(path, &extension) {
        Kind::Calculation
    } else {
        Kind::Unsupported
    }
}
pub(super) fn name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}
fn describe(paths: &[PathBuf]) -> String {
    match paths {
        [path] => name(path),
        _ => format!("{} files", paths.len()),
    }
}

/// What dropping or choosing these files does.
#[derive(Debug, PartialEq)]
enum Plan {
    /// The files this tab can import; any others are skipped.
    Insert(Vec<PathBuf>),
    Studio {
        path: PathBuf,
        new_tab: bool,
    },
    /// Drawings and calculations, each opened in a tab.
    Open(Vec<PathBuf>),
    Reject(String),
}
/// An ORCA input paired with an explicitly selected XYZ geometry file.
fn is_orca_xyz_pair(paths: &[PathBuf]) -> bool {
    let is_pair = |inp: &Path, xyz: &Path| {
        kind(inp) == Kind::Calculation
            && extension(inp) == "inp"
            && kind(xyz) == Kind::Structure("xyz")
            && extension(xyz) == "xyz"
    };
    matches!(paths, [a, b] if is_pair(a, b) || is_pair(b, a))
}
/// Drawings dropped alone open; with structures or pictures, or chosen with
/// Import into this tab, they are inserted too. Calculation files open in
/// their own tabs and never mix with files to insert, except an ORCA `.inp`
/// selected together with its `.xyz` companion.
fn plan(paths: &[PathBuf], into_tab: bool) -> Plan {
    let supported: Vec<_> = paths
        .iter()
        .filter(|p| kind(p) != Kind::Unsupported)
        .cloned()
        .collect();
    let opens = |p: &PathBuf| match kind(p) {
        Kind::Calculation | Kind::StudioDocument => true,
        Kind::Document => !into_tab,
        _ => false,
    };
    let all_open = is_orca_xyz_pair(&supported) || supported.iter().all(opens);
    let calculations = supported.iter().any(|p| kind(p) == Kind::Calculation);
    match paths.iter().find(|p| kind(p) == Kind::Unsupported) {
        Some(path) if all_open => Plan::Reject(unsupported_file(path)),
        _ if all_open => Plan::Open(supported),
        _ if supported.iter().any(|p| kind(p) == Kind::StudioDocument) => {
            Plan::Reject("Open Studio files apart from files to insert".into())
        }
        _ if calculations => {
            Plan::Reject("Open calculation files apart from structures and pictures".into())
        }
        _ => Plan::Insert(supported),
    }
}
/// Why each file of a kind this tab can't import is skipped.
fn unsupported(paths: &[PathBuf]) -> Vec<String> {
    paths
        .iter()
        .filter(|p| kind(p) == Kind::Unsupported)
        .map(|p| format!("Can't import {}", name(p)))
        .collect()
}
impl Plan {
    fn label(&self) -> String {
        match self {
            Plan::Insert(paths) => format!("Drop to insert · {}", describe(paths)),
            Plan::Studio { path, new_tab } => {
                let target = if *new_tab {
                    "a new Studio tab"
                } else {
                    "this Studio tab"
                };
                format!("Drop to import into {target} · {}", name(path))
            }
            Plan::Open(paths) => format!("Drop to open · {}", describe(paths)),
            Plan::Reject(reason) => reason.clone(),
        }
    }
}

fn unnamed_label(files: usize) -> String {
    match files {
        1 => "Drop to open or insert".into(),
        n => format!("Drop to open or insert · {n} files"),
    }
}

/// Structure file contents as the engine reads them: binary CDX as base64.
pub(super) fn contents(format: &str, bytes: Vec<u8>) -> Result<String, String> {
    reshiki::compatibility::import_text(format, bytes)
}

/// A drawing holding just this picture, sized as a newly inserted picture.
fn picture_drawing(picture: &Picture) -> Document {
    let mut drawing = Document::default();
    let id = drawing.next_id();
    drawing.graphics.push(picture.graphic(id, Point::default()));
    drawing
}

async fn read(
    engine: &LocalEngine,
    file: Picked,
    options: DrawingOptions,
    canvas_theme: CanvasTheme,
) -> Result<(Document, Vec<String>), String> {
    match kind(&file.path) {
        kind @ (Kind::Picture | Kind::Drawing) => {
            let extension = extension(&file.path);
            // Inserted only for the drawing it carries.
            let vector = kind == Kind::Drawing;
            if file.contents.len() > reshiki::pictures::MAX_BYTES {
                return Err(if vector {
                    "File exceeds 16 MB"
                } else {
                    "Picture exceeds 16 MB"
                }
                .into());
            }
            let mut warnings = vec![];
            let file = if vector || matches!(extension.as_str(), "png" | "emf") {
                let (file, payload) = reshiki::task::spawn_blocking(move || {
                    let payload = reshiki::payload::read(&file.contents);
                    (file, payload)
                })
                .await
                .map_err(|e| e.to_string())?;
                match payload {
                    Some(Ok(drawing)) => {
                        let warning =
                            format!("Restored the editable drawing from {}", name(&file.path));
                        return Ok((
                            reshiki::canvas_theme::for_native_paste(drawing, canvas_theme),
                            vec![warning],
                        ));
                    }
                    Some(Err(error)) if vector => {
                        return Err(format!(
                            "This {} carries a ReShiki drawing that could not be read: {error}",
                            extension.to_ascii_uppercase()
                        ));
                    }
                    Some(Err(error)) => warnings.push(format!(
                        "Inserted as a picture: its editable drawing could not be read ({error})"
                    )),
                    None if vector => {
                        let plain = if extension == "svg" {
                            format!(" · Use {SVG_IMPORT}")
                        } else {
                            String::new()
                        };
                        return Err(format!(
                            "This {} has no ReShiki drawing to import{plain}",
                            extension.to_ascii_uppercase()
                        ));
                    }
                    None => {}
                }
                file
            } else {
                file
            };
            let picture = reshiki::metafile::open_bytes(&file.path, file.contents).await?;
            if picture.emf().is_some() {
                warnings.push(reshiki::metafile::EMF_IMPORT_NOTICE.into());
            }
            Ok((picture_drawing(&picture), warnings))
        }
        Kind::Structure(format) => {
            if file.contents.len() as u64 > limit(&file.path) {
                return Err("File exceeds 16 MB".into());
            }
            let mut request = Request::import(format, &contents(format, file.contents)?);
            request.drawing_options = Some(options);
            let response = engine.execute(request).await?;
            let drawing = response.document.ok_or("The file contains no drawing")?;
            if reshiki::scene::selection_bounds(&drawing, &drawing.all_ids()).is_none() {
                return Err("The file contains no drawing".into());
            }
            Ok((drawing, response.warnings))
        }
        // Inserted from GitHub, with Import into this tab, or dropped with
        // structures or pictures; dropped alone, a drawing opens instead.
        Kind::Document => {
            let drawing = reshiki::task::spawn_blocking(move || {
                Document::from_native_file(&file.contents).map_err(|e| e.to_string())
            })
            .await
            .map_err(|e| e.to_string())??;
            if reshiki::scene::selection_bounds(&drawing, &drawing.all_ids()).is_none() {
                return Err("The file contains no drawing".into());
            }
            Ok((
                reshiki::canvas_theme::for_native_paste(drawing, canvas_theme),
                vec![],
            ))
        }
        Kind::StudioDocument => Err("Open Studio files in their own tab".into()),
        Kind::Calculation => Err("Open calculation files in their own tab".into()),
        Kind::Unsupported => Err("Unsupported file type".into()),
    }
}
/// An SD file's records, or any file's one drawing, as one drawing: each
/// beside the one before, centered on the same line. Also how many of them
/// it holds, of how many: a record that no longer fits is left out.
pub(super) fn side_by_side(drawings: Vec<Document>) -> Option<(Document, usize, usize)> {
    let total = drawings.len();
    let mut drawings = drawings.into_iter();
    let mut doc = drawings.next()?;
    let mut placed = 1;
    if total == 1 {
        return Some((doc, placed, total));
    }
    let bounds = |doc: &Document| reshiki::scene::selection_bounds(doc, &doc.all_ids());
    let Some((mut top, mut right)) = bounds(&doc) else {
        return Some((doc, placed, total));
    };
    let gap = doc.drawing_style.bond_length_world;
    for part in drawings {
        let Some((lo, hi)) = bounds(&part) else {
            continue;
        };
        let offset = Point::new(right.x + gap - lo.x, (top.y + right.y - lo.y - hi.y) / 2.);
        // The inserted record is translated as a unit. Extend the occupied
        // area only on success, without laying out the entire sheet again.
        if !reshiki::editing::append_preserving_layout(&mut doc, &part, offset).is_empty() {
            placed += 1;
            right.x = hi.x + offset.x;
            top.y = top.y.min(lo.y + offset.y);
            right.y = right.y.max(hi.y + offset.y);
        }
    }
    Some((doc, placed, total))
}
/// Borrow each SD record up to and including its delimiter. Opening just
/// one conformer stops at that record, without copying the rest of the file.
pub(super) fn sd_records(text: &str) -> impl Iterator<Item = &str> {
    let (mut start, mut end) = (0, 0);
    text.split_inclusive('\n')
        .chain(std::iter::once(""))
        .filter_map(move |line| {
            end += line.len();
            if !line.is_empty() && !line.starts_with("$$$$") {
                return None;
            }
            let record = text.get(start..end)?;
            start = end;
            (!record.trim().is_empty()).then_some(record)
        })
}

/// An SD file's records, each a file of its own; any other file as it is.
pub(super) fn records(file: Picked) -> Vec<Picked> {
    let text = match std::str::from_utf8(&file.contents) {
        Ok(text) if extension(&file.path) == "sdf" => text,
        _ => return vec![file],
    };
    sd_records(text)
        .map(|record| Picked {
            path: file.path.clone(),
            contents: record.as_bytes().to_vec(),
            #[cfg(target_arch = "wasm32")]
            handle: file.handle.clone(),
        })
        .collect()
}
/// The files, or the first reason one could not be read.
pub(super) async fn load(
    engine: LocalEngine,
    files: Vec<Picked>,
    options: DrawingOptions,
    canvas_theme: CanvasTheme,
) -> Result<Batch, String> {
    let batch = load_each(engine, files, options, canvas_theme).await;
    match batch.skipped.first().cloned() {
        Some(error) => Err(error),
        None => Ok(batch),
    }
}
/// Each file read on its own: one that fails is skipped with its reason.
async fn load_each(
    engine: LocalEngine,
    files: Vec<Picked>,
    options: DrawingOptions,
    canvas_theme: CanvasTheme,
) -> Batch {
    let mut batch = Batch::default();
    let mut imported = vec![];
    for file in files.into_iter().flat_map(records) {
        let path = file.path.clone();
        match read(&engine, file, options, canvas_theme).await {
            Ok((drawing, warnings)) => {
                batch.drawings.push(drawing);
                for warning in warnings {
                    if !batch.warnings.contains(&warning) {
                        batch.warnings.push(warning);
                    }
                }
                if !imported.contains(&path) {
                    imported.push(path);
                }
            }
            Err(e) => batch
                .skipped
                .push(format!("Could not import {}: {e}", name(&path))),
        }
    }
    batch.label = describe(&imported);
    batch
}
/// SVG artwork has an explicit entry point: Open still restores embedded drawings.
async fn load_svg(
    files: Vec<Picked>,
    style: reshiki::style::DrawingStyle,
) -> Result<Batch, String> {
    reshiki::task::spawn_blocking(move || {
        let paths: Vec<_> = files.iter().map(|file| file.path.clone()).collect();
        let mut batch = Batch {
            label: describe(&paths),
            ..Default::default()
        };
        for file in files {
            let imported = reshiki::svg_drawing::read(&file.contents, style.clone())
                .map_err(|e| format!("Could not import {}: {e}", name(&file.path)))?;
            batch.drawings.push(imported.drawing);
            if !batch.warnings.contains(&imported.notice) {
                batch.warnings.push(imported.notice);
            }
        }
        Ok(batch)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Picture carriers and the structure formats whose readers stop at 16 MB
/// are bounded; crystal files and drawings are read whole.
pub(super) fn limit(path: &Path) -> u64 {
    match kind(path) {
        Kind::Picture | Kind::Drawing => reshiki::pictures::MAX_BYTES as u64,
        Kind::Structure(format) if !reshiki::crystal::is_crystal_format(format) => {
            reshiki::exchange::LIMIT as u64
        }
        _ => u64::MAX,
    }
}
/// Open bounds program inputs and outputs at the QC reader's limit and other
/// structure files at their [`limit`], as Insert does.
/// Drawings and pictures are read whole.
pub(super) fn open_limit(path: &Path) -> u64 {
    let extension = extension(path);
    if extension == "gbw" {
        super::files::MAX_GBW_BYTES as u64
    } else if matches!(extension.as_str(), "cub" | "cube") {
        reshiki::qcread::cube::MAX_FILE_BYTES as u64
    } else if matches!(extension.as_str(), "xyz" | "json")
        || super::files::is_qc_file(path, &extension)
    {
        // A selected XYZ can also be an ORCA input's geometry. The chooser
        // reads both files before the input can identify its companion.
        reshiki::qcread::MAX_FILE_BYTES as u64
    } else {
        match kind(path) {
            Kind::Structure(_) => limit(path),
            _ => u64::MAX,
        }
    }
}
/// Import into this tab bounds pictures and embedded figures before reading
/// them into memory, leaves unsupported files unread, and keeps calculation
/// limits for files that open.
fn choose_limit(path: &Path) -> u64 {
    match kind(path) {
        Kind::Unsupported => 0,
        Kind::Picture | Kind::Drawing => limit(path),
        _ => open_limit(path),
    }
}
/// No extension filter: VASP files are often named POSCAR or CONTCAR without
/// one. Files this tab can't import are read just past nothing, then skipped.
fn choose(ticket: Ticket) -> Task<Message> {
    let files = super::files::pick_import("Import into this tab", None, true, choose_limit);
    Task::perform(files, move |files| {
        Message::Imports(Action::Read(ticket, files))
    })
}
fn unread_summary(unread: &[String]) -> String {
    match unread {
        [one] => one.clone(),
        [first, ..] => format!("{} files could not be read · {first}", unread.len()),
        [] => String::new(),
    }
}

impl App {
    pub(super) fn drop_limit(&self) -> super::files::Limit {
        if self.active_is_studio3d() {
            |path| match kind(path) {
                Kind::Structure("xyz") => reshiki::qcread::MAX_FILE_BYTES as u64,
                _ => limit(path),
            }
        } else {
            limit
        }
    }

    fn drop_error(&mut self, reason: String) -> Task<Message> {
        if let Some(studio) = &mut self.tab.studio3d {
            studio.import_failed(&reason);
        }
        self.error = true;
        self.status = reason;
        Task::none()
    }

    fn drop_plan(&self, paths: &[PathBuf], into_tab: bool) -> Plan {
        let plan = plan(paths, into_tab);
        let (Some(studio), Plan::Insert(_)) = (&self.tab.studio3d, &plan) else {
            return plan;
        };
        if paths.iter().all(|p| kind(p) == Kind::Structure("cif")) {
            return Plan::Open(paths.to_vec());
        }
        if let [path] = paths
            && matches!(kind(path), Kind::Structure("xyz" | "poscar" | "pdb"))
        {
            return Plan::Studio {
                path: path.clone(),
                new_tab: studio.has_destination(),
            };
        }
        if paths
            .iter()
            .any(|p| matches!(kind(p), Kind::Structure("xyz" | "poscar" | "pdb" | "cif")))
        {
            Plan::Reject("Drop one coordinate file at a time in Studio".into())
        } else {
            Plan::Reject("Drop structures and pictures on a drawing tab to insert them".into())
        }
    }

    /// Drag feedback, which never changes the drawing. The drop itself passes
    /// the same checks as other imports.
    pub(super) fn import_drag(&mut self, action: Action) -> Task<Message> {
        let state = &mut self.imports;
        match action {
            Action::Hovered(path) if !state.hovered.contains(&path) => state.hovered.push(path),
            Action::Left => {
                state.hovered.clear();
                state.dropped.clear();
            }
            Action::Dropped(path) => {
                state.dropped.push(path);
                // Each hovered file arrives as its own drop; import them together.
                if state.dropped.len() >= state.hovered.len() {
                    state.hovered.clear();
                    let paths = std::mem::take(&mut state.dropped);
                    // A dropped github.com link opens.
                    #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
                    if let Some(task) = self.github_dropped(&paths) {
                        return task;
                    }
                    return self.update(Message::Imports(Action::Files(paths)));
                }
            }
            _ => {}
        }
        Task::none()
    }

    /// The drawing in front as it is now, for an import that finishes later.
    /// Files still being read keep only its file epoch.
    pub(super) fn import_ticket(&self) -> Ticket {
        Ticket {
            epoch: self.tab.file_epoch,
            revision: self.tab.revision,
            into_tab: false,
        }
    }

    /// As `import_ticket`, for files still to be chosen or read. The drawing
    /// waits on them until `end_read` sees their result.
    pub(super) fn begin_read(&mut self) -> Ticket {
        self.tab.reading_files += 1;
        self.import_ticket()
    }

    /// If `action` is the result of a `begin_read`, stop waiting on it, whatever
    /// becomes of the files. Called once per result, by the front tab's gates
    /// or the background delivery. A drawing that has replaced theirs never
    /// waited on them.
    pub(super) fn end_read(&mut self, action: &Action) {
        if let Action::Read(ticket, _) | Action::SvgRead(ticket, _) | Action::Cif(ticket, _) =
            action
            && ticket.epoch == self.tab.file_epoch
        {
            self.tab.reading_files = self.tab.reading_files.saturating_sub(1);
        }
    }

    /// Marks the drawing in front busy for a file import, unless it already is.
    fn begin_import(&mut self) -> bool {
        if self.tab.busy {
            self.error = true;
            self.status = "Wait for the current operation, then import again".into();
            return false;
        }
        self.tab.busy = true;
        self.error = false;
        self.status = "Importing…".into();
        true
    }

    /// Outline the canvas while the browser drags this many files over it,
    /// or stop at zero. Their names, and so the plan, come with the drop.
    #[cfg(any(target_arch = "wasm32", test))]
    pub(super) fn browser_drag(&mut self, files: usize) {
        self.imports.hovered = vec![PathBuf::new(); files];
        self.imports.dropped.clear();
    }

    pub(super) fn import_action(&mut self, action: Action) -> Task<Message> {
        match action {
            Action::InputKind(kind) => {
                self.imports.kind = kind;
                self.imports.menu = false;
                self.imports.examples_menu = false;
                if kind != InputKind::Name {
                    self.cancel_name_import();
                }
                return self.focus_import_input();
            }
            Action::Edit(action) => {
                let edit = action.is_edit();
                self.imports.input.perform(action);
                if edit {
                    self.imports.format = detect(&self.imports.input.text());
                }
            }
            Action::ReplaceText(value) => {
                // Use the editor's actual selection/paste path, preserving the
                // same detection and content semantics as keyboard editing.
                self.imports.input.perform(text_editor::Action::SelectAll);
                self.imports
                    .input
                    .perform(text_editor::Action::Edit(text_editor::Edit::Paste(
                        std::sync::Arc::new(value),
                    )));
                self.imports.format = detect(&self.imports.input.text());
            }
            Action::Clear => {
                self.imports.set_text("");
                return self.focus_import_input();
            }
            Action::Menu(open) => {
                self.imports.menu = open;
                self.imports.examples_menu = false;
            }
            Action::ExamplesMenu(open) => {
                self.imports.examples_menu = open;
                self.imports.menu = false;
            }
            Action::Choose => {
                return choose(Ticket {
                    into_tab: true,
                    ..self.begin_read()
                });
            }
            Action::ChooseSvg => {
                let ticket = self.begin_read();
                let files = super::files::pick(
                    SVG_IMPORT,
                    Some(("SVG drawing", &["svg", "svgz"])),
                    false,
                    |_| reshiki::svg_drawing::MAX_BYTES as u64,
                );
                return Task::perform(files, move |files| {
                    Message::Imports(Action::SvgRead(ticket, files))
                });
            }
            Action::SvgRead(_, Err(error)) => {
                self.error = true;
                self.status = error;
            }
            Action::SvgRead(_, Ok(files)) if files.is_empty() => {}
            Action::SvgRead(ticket, Ok(files)) => {
                if ticket.epoch != self.tab.file_epoch || !self.begin_import() {
                    return Task::none();
                }
                let ticket = Ticket {
                    into_tab: true,
                    ..self.import_ticket()
                };
                let style = self.tab.doc.drawing_style.clone();
                return Task::perform(load_svg(files, style), move |result| {
                    Message::Imports(Action::Loaded(ticket, Box::new(result)))
                });
            }
            Action::Files(paths) if paths.is_empty() => {}
            Action::Files(paths)
                if self.tab.studio3d.is_some()
                    && paths.iter().all(|p| kind(p) == Kind::Structure("cif")) =>
            {
                return super::files::open_paths(paths);
            }
            Action::Files(paths)
                if paths.len() == 1 && paths.iter().all(|p| kind(p) == Kind::Structure("cif")) =>
            {
                let ticket = self.begin_read();
                let files = super::files::read_import_paths(paths, limit);
                return Task::perform(files, move |files| {
                    Message::Imports(Action::Read(ticket, files))
                });
            }
            Action::Files(paths) => match self.drop_plan(&paths, false) {
                Plan::Reject(reason) => return self.drop_error(reason),
                Plan::Studio { path, .. } => {
                    let ticket = self.begin_read();
                    let files = super::files::read_import_paths(vec![path], self.drop_limit());
                    return Task::perform(files, move |files| {
                        Message::Imports(Action::Read(ticket, files))
                    });
                }
                Plan::Open(paths) => return super::files::open_paths(paths),
                Plan::Insert(insert) => {
                    let ticket = self.import_ticket();
                    if !self.begin_import() {
                        return Task::none();
                    }
                    let engine = self.engine.clone();
                    let options = self.drawing_options();
                    let canvas_theme = self.tab.doc.canvas_theme;
                    let skipped = unsupported(&paths);
                    let load = async move {
                        let (files, unread) =
                            super::files::read_import_paths(insert, limit).await?;
                        let mut batch = load_each(engine, files, options, canvas_theme).await;
                        batch.skipped.extend(unread);
                        batch.skipped.extend(skipped);
                        Ok(batch)
                    };
                    return Task::perform(load, move |result| {
                        Message::Imports(Action::Loaded(ticket, Box::new(result)))
                    });
                }
            },
            Action::Read(_, Err(error)) => return self.drop_error(error),
            Action::Read(ticket, Ok((_, unread)))
                if self.active_is_studio3d() && !unread.is_empty() =>
            {
                if ticket.epoch == self.tab.file_epoch {
                    return self.drop_error(unread_summary(&unread));
                }
            }
            // Cancelled, or nothing could be read: say why, change nothing.
            Action::Read(ticket, Ok((files, unread))) if files.is_empty() => {
                if !unread.is_empty() && ticket.epoch == self.tab.file_epoch {
                    self.insert_batch(
                        Batch {
                            skipped: unread,
                            ..Batch::default()
                        },
                        false,
                    );
                }
            }
            Action::Read(ticket, Ok((mut files, unread))) => {
                let paths: Vec<_> = files.iter().map(|file| file.path.clone()).collect();
                if unread.is_empty() && paths.iter().all(|p| kind(p) == Kind::Structure("cif")) {
                    if self.tab.studio3d.is_some() {
                        return super::files::open_picked(
                            Ok(files),
                            #[cfg(target_arch = "wasm32")]
                            self.browser_file_handles(),
                        );
                    }
                    if files.len() == 1
                        && let Some(file) = files.pop()
                    {
                        if ticket.epoch != self.tab.file_epoch {
                            return Task::none();
                        }
                        let ticket = self.begin_read();
                        let (path, bytes) = (file.path, file.contents);
                        return Task::perform(
                            async move {
                                reshiki::task::spawn_blocking(move || {
                                    super::studio3d::cif::File::parse(
                                        path,
                                        &contents("cif", bytes)?,
                                    )
                                })
                                .await
                                .map_err(|e| e.to_string())?
                            },
                            move |result| Message::Imports(Action::Cif(ticket, result)),
                        );
                    }
                }
                if !unread.is_empty() && paths.iter().all(|p| kind(p) == Kind::Unsupported) {
                    if ticket.epoch != self.tab.file_epoch {
                        return Task::none();
                    }
                    let mut skipped = unread;
                    skipped.extend(unsupported(&paths));
                    self.insert_batch(
                        Batch {
                            skipped,
                            ..Batch::default()
                        },
                        false,
                    );
                    return Task::none();
                }
                // Unread files were part of a multi-file batch; keep native
                // drawings on the insert path so unread errors stay reported.
                match self.drop_plan(&paths, ticket.into_tab || !unread.is_empty()) {
                    Plan::Reject(reason) => {
                        if ticket.epoch != self.tab.file_epoch {
                            return Task::none();
                        }
                        return self.drop_error(if unread.is_empty() {
                            reason
                        } else {
                            format!("{reason} · {}", unread_summary(&unread))
                        });
                    }
                    Plan::Studio { .. } => {
                        if ticket.epoch != self.tab.file_epoch {
                            return Task::none();
                        }
                        let tab = self.tab.id;
                        let (Some(studio), Some(file)) = (self.tab.studio3d.as_mut(), files.pop())
                        else {
                            return self.drop_error(
                                "Open a Studio tab and drop one structure file.".into(),
                            );
                        };
                        studio.begin_import();
                        return Task::perform(
                            async move {
                                reshiki::task::spawn_blocking(move || {
                                    super::studio3d::prepare_import(file.path, file.contents)
                                })
                                .await
                                .map_err(|e| e.to_string())?
                                .map(Some)
                            },
                            move |result| {
                                Message::Studio3d(super::studio3d::Action::ImportedFile(
                                    tab, result,
                                ))
                            },
                        );
                    }
                    Plan::Open(_) => {
                        let task = super::files::open_picked(
                            Ok(files),
                            #[cfg(target_arch = "wasm32")]
                            self.browser_file_handles(),
                        );
                        if unread.is_empty() {
                            return task;
                        }
                        let error = unread_summary(&unread);
                        return task.chain(Task::done(Message::FilePrepared(Some((
                            PathBuf::new(),
                            Err(error),
                        )))));
                    }
                    Plan::Insert(insert) => {
                        // A drawing opened in this tab meanwhile is not the
                        // one the files were meant for. Edits made while they
                        // were read, such as the caption draft finished just
                        // before this, are kept: the import starts from now.
                        if ticket.epoch != self.tab.file_epoch || !self.begin_import() {
                            return Task::none();
                        }
                        let ticket = Ticket {
                            into_tab: ticket.into_tab,
                            ..self.import_ticket()
                        };
                        let options = self.drawing_options();
                        let canvas_theme = self.tab.doc.canvas_theme;
                        let skipped = unsupported(&paths);
                        files.retain(|file| insert.contains(&file.path));
                        let load = load_each(self.engine.clone(), files, options, canvas_theme);
                        return Task::perform(load, move |mut batch| {
                            batch.skipped.extend(unread);
                            batch.skipped.extend(skipped);
                            Message::Imports(Action::Loaded(ticket, Box::new(Ok(batch))))
                        });
                    }
                }
            }
            Action::Cif(ticket, result) => {
                if ticket.epoch == self.tab.file_epoch {
                    match result {
                        Ok(file) => return self.choose_cif(file, Some(self.import_ticket())),
                        Err(error) => {
                            self.status = error;
                            self.error = true;
                        }
                    }
                }
            }
            Action::Loaded(ticket, result) => {
                if ticket.epoch != self.tab.file_epoch {
                    return Task::none();
                }
                self.tab.busy = false;
                if ticket.revision != self.tab.revision
                    || self.tab.inline_text.is_some()
                    || self.tab.atom_text.is_some()
                    || self.tab.joining.is_some()
                {
                    self.status =
                        "Drawing changed while importing · Import again when ready".into();
                    return Task::none();
                }
                match *result {
                    // Files chosen in a dialog have no drop point.
                    Ok(batch) => self.insert_batch(batch, !ticket.into_tab),
                    Err(error) => {
                        self.error = true;
                        self.status = error;
                    }
                }
            }
            Action::Hovered(_) | Action::Dropped(_) | Action::Left => {
                return self.import_drag(action);
            }
        }
        Task::none()
    }

    pub(super) fn insert_cif(
        &mut self,
        ticket: Ticket,
        mut batch: Batch,
        name: String,
    ) -> Task<Message> {
        if ticket.epoch != self.tab.file_epoch || !self.begin_import() {
            return Task::none();
        }
        batch.label = name;
        self.import_action(Action::Loaded(ticket, Box::new(Ok(batch))))
    }

    /// Inserts the drawings side by side in one row as one Undo step, around
    /// the pointer when `pointer` allows it, and says which files were
    /// skipped and why.
    fn insert_batch(&mut self, batch: Batch, pointer: bool) {
        if batch.drawings.is_empty()
            && let Some(first) = batch.skipped.first()
        {
            self.error = true;
            self.status = match batch.skipped.len() {
                1 => first.clone(),
                n => format!("Imported nothing · {n} files skipped · {first}"),
            };
            return;
        }
        let parts: Option<Vec<_>> = batch
            .drawings
            .iter()
            .map(|d| reshiki::scene::selection_bounds(d, &d.all_ids()).map(|b| (d, b)))
            .collect();
        let Some(parts) = parts.filter(|parts| !parts.is_empty()) else {
            self.error = true;
            self.status = format!(
                "Could not insert {}: a file contains no drawing",
                batch.label
            );
            return;
        };
        let gap = self.tab.doc.drawing_style.bond_length_world;
        let width = parts.iter().map(|(_, (lo, hi))| hi.x - lo.x).sum::<f32>()
            + gap * (parts.len() - 1) as f32;
        let height = parts
            .iter()
            .map(|(_, (lo, hi))| hi.y - lo.y)
            .fold(0., f32::max);
        let at = self.drop_point(width, height, pointer);
        let before = self.tab.doc.clone();
        let mut x = at.x - width / 2.;
        let mut selected = vec![];
        for (drawing, (lo, hi)) in parts {
            let offset = Point::new(x - lo.x, at.y - (lo.y + hi.y) / 2.);
            let ids =
                reshiki::editing::append_preserving_layout(&mut self.tab.doc, drawing, offset);
            if ids.is_empty() {
                self.tab.doc = before;
                self.error = true;
                self.status = format!("Could not insert {}", batch.label);
                return;
            }
            selected.extend(ids);
            x += hi.x - lo.x + gap;
        }
        self.tab.selected = selected;
        self.error = false;
        if !self.adopt_changed_document(before) {
            self.tab.selected.clear();
            return;
        }
        self.tool = Tool::Select;
        self.sync_typography();
        self.sync_graphics();
        self.sync_arrows();
        self.sync_bonds();
        self.reveal_inserted();
        self.status = format!("Inserted {} · Drag to position", batch.label);
        for warning in batch.warnings {
            self.status.push_str(" · ");
            self.status.push_str(&warning);
        }
        if let Some(first) = batch.skipped.first() {
            let n = batch.skipped.len();
            self.status.push_str(&format!(" · {n} skipped · {first}"));
        }
    }

    /// Center for inserted drawings of this size: the pointer while it is over
    /// the canvas and `pointer` allows it, or else the view center, moved
    /// inward so they stay in view. Without a pointer, they go beside the
    /// drawing's ink rather than over it.
    /// Window drag events carry no position; the pointer is known only once the
    /// system reports it again after the drop.
    fn drop_point(&self, width: f32, height: f32, pointer: bool) -> Point {
        let hover = self
            .tab
            .hover
            .filter(|&(_, epoch)| pointer && epoch == self.tab.file_epoch)
            .map(|(at, _)| at);
        let at = hover.unwrap_or(self.tab.camera.center);
        let canvas = Rectangle::with_size(self.viewport);
        let paper = self.guides.paper(canvas);
        let camera = self.tab.camera;
        let world = |x: f32, y: f32| {
            Point::new(
                (x - canvas.width / 2.) / camera.zoom + camera.center.x,
                (y - canvas.height / 2.) / camera.zoom + camera.center.y,
            )
        };
        let lo = world(paper.x, paper.y);
        let hi = world(paper.x + paper.width, paper.y + paper.height);
        // Room for the selection handles, including the rotation handle above.
        let margin = 56. / camera.zoom;
        let fit = |v: f32, size: f32, lo: f32, hi: f32| {
            let (min, max) = (lo + size / 2. + margin, hi - size / 2. - margin);
            if min <= max {
                v.clamp(min, max)
            } else {
                (lo + hi) / 2.
            }
        };
        let at = Point::new(fit(at.x, width, lo.x, hi.x), fit(at.y, height, lo.y, hi.y));
        let doc = &self.tab.doc;
        let Some((lo, hi)) =
            reshiki::scene::selection_bounds(doc, &doc.all_ids()).filter(|_| hover.is_none())
        else {
            return at;
        };
        let gap = doc.drawing_style.bond_length_world;
        let covers = at.x - width / 2. < hi.x + gap
            && at.x + width / 2. > lo.x - gap
            && at.y - height / 2. < hi.y + gap
            && at.y + height / 2. > lo.y - gap;
        if covers {
            Point::new(hi.x + gap + width / 2., (lo.y + hi.y) / 2.)
        } else {
            at
        }
    }

    /// Moves the view only when the new selection would be clipped.
    fn reveal_inserted(&mut self) {
        let Some((lo, hi)) = reshiki::scene::selection_bounds(&self.tab.doc, &self.tab.selected)
        else {
            return;
        };
        self.reveal_if_clipped(lo, hi);
    }

    pub(super) fn import_panel(&self) -> Element<'_, Message> {
        let kind = self.imports.kind;
        let modes = row![
            reshiki::accessibility::button(
                "import-kind-structure",
                "Import structure",
                text("Structure").size(12),
            )
            .checked(kind == InputKind::Structure)
            .style(super::workspace::control(kind == InputKind::Structure))
            .on_press(Message::Imports(Action::InputKind(InputKind::Structure))),
            reshiki::accessibility::button(
                "import-kind-smarts",
                "Import SMARTS query",
                text("SMARTS").size(12),
            )
            .checked(kind == InputKind::Smarts)
            .style(super::workspace::control(kind == InputKind::Smarts))
            .on_press(Message::Imports(Action::InputKind(InputKind::Smarts))),
            reshiki::accessibility::button(
                "import-kind-name",
                "Import chemical name",
                text("Name").size(12),
            )
            .checked(kind == InputKind::Name)
            .style(super::workspace::control(kind == InputKind::Name))
            .on_press(Message::Imports(Action::InputKind(InputKind::Name))),
        ]
        .spacing(4);
        let body = match kind {
            InputKind::Structure | InputKind::Smarts => self.structure_import_panel(),
            InputKind::Name => self.name_import_panel(),
        };
        column![modes, body].spacing(12).into()
    }

    pub(super) fn import_input_id(&self) -> &'static str {
        match self.imports.kind {
            InputKind::Structure | InputKind::Smarts => INPUT,
            InputKind::Name => "import-name",
        }
    }

    /// Reopening Import keeps its draft ready to replace in one paste.
    pub(super) fn focus_import_input(&mut self) -> Task<Message> {
        let focus = iced::widget::operation::focus(self.import_input_id());
        if self.imports.kind != InputKind::Name {
            self.imports.input.perform(text_editor::Action::SelectAll);
            focus
        } else {
            focus.chain(iced::widget::operation::select_all("import-name"))
        }
    }

    fn structure_import_panel(&self) -> Element<'_, Message> {
        let state = &self.imports;
        let ready = state.format.is_some() && !self.tab.busy;
        let smarts = state.kind == InputKind::Smarts;
        let editor = text_editor(&state.input)
            .id(INPUT)
            .placeholder(format!(
                "{}\n{} inserts",
                if smarts {
                    "Paste a SMARTS query, e.g. [#6;R](=[#8])"
                } else {
                    "Paste SMILES, reaction SMILES, InChI, MOL, RXN or CDXML"
                },
                super::shortcuts::keys(iced::keyboard::Modifiers::COMMAND, "Enter")
            ))
            .on_action(|a| Message::Imports(Action::Edit(a)))
            .key_binding(|key| {
                use iced::keyboard::{Key, key::Named};
                if !matches!(key.status, text_editor::Status::Focused { .. }) {
                    return text_editor::Binding::from_key_press(key);
                }
                if key.key == Key::Named(Named::Escape) {
                    // A bare Unfocus deliberately bubbles in Iced. Consume
                    // this field's Escape before drawing Escape clears selection.
                    Some(text_editor::Binding::Sequence(vec![
                        text_editor::Binding::Unfocus,
                    ]))
                } else if key.modifiers.command() && key.key == Key::Named(Named::Enter) {
                    Some(text_editor::Binding::Custom(Message::InsertInput))
                } else {
                    text_editor::Binding::from_key_press(key)
                }
            })
            .height(120)
            .size(12)
            .padding(iced::Padding {
                right: 32.,
                ..iced::Padding::new(8.)
            })
            .wrapping(text::Wrapping::WordOrGlyph)
            .style(crate::appearance::editor_style);
        let editor = reshiki::accessibility::editor(
            INPUT,
            if smarts {
                "SMARTS query to import"
            } else {
                "Structure or reaction to import"
            },
            state.input.text(),
            editor,
            |value| Message::Imports(Action::ReplaceText(value)),
        );
        let clear =
            super::workspace::accessible_command("import-clear", "Clear structure input", "×")
                .padding(0)
                .width(24)
                .height(24)
                .on_press_maybe(
                    (!state.input.text().is_empty()).then_some(Message::Imports(Action::Clear)),
                );
        let editor = stack![
            editor,
            container(hover_hint(
                clear,
                "Clear structure input",
                tooltip::Position::Left
            ))
            .padding(4)
            .width(Length::Fill)
            .align_right(Length::Fill),
        ];
        let split = |content: Element<'static, Message>, message, left: bool| {
            reshiki::accessibility::button(
                if left {
                    "import-insert"
                } else {
                    "import-insert-menu"
                },
                if left {
                    "Insert into drawing"
                } else {
                    "More ways to insert"
                },
                content,
            )
            .padding(if left { [6, 12] } else { [6, 7] })
            .style(move |theme: &Theme, status| {
                let mut style = crate::appearance::primary(theme, status);
                style.border.radius = if left {
                    iced::border::Radius::new(6).right(0)
                } else {
                    iced::border::Radius::new(6).left(0)
                };
                style
            })
            .on_press_maybe(ready.then_some(message))
        };
        let actions = row![
            container(
                text(
                    state
                        .format
                        .map(|f| if smarts {
                            "SMARTS query".into()
                        } else {
                            format!("Detected: {}", format_name(f))
                        })
                        .unwrap_or_default()
                )
                .size(11)
                .style(muted_text)
            )
            .width(Length::Fill),
            row![
                hover_hint(
                    split(text("Insert").size(12).into(), Message::InsertInput, true),
                    format!(
                        "Insert into the drawing · {}",
                        super::shortcuts::keys(iced::keyboard::Modifiers::COMMAND, "Enter")
                    ),
                    tooltip::Position::Top,
                ),
                insert_menu(
                    split(
                        // As tall as the Insert label beside it.
                        caret(9.)
                            .line_height(text::LineHeight::Absolute(15.6.into()))
                            .into(),
                        Message::Imports(Action::Menu(!state.menu)),
                        false
                    ),
                    state.menu,
                    ready
                ),
            ]
            .spacing(1),
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        if smarts {
            return column![
                editor, actions,
                text("Select a query atom and press Enter to edit its predicate. Use Copy as SMARTS to copy the selection or drawing.")
                    .size(11).style(muted_text)
            ].spacing(8).into();
        }
        // 11 px keeps the three controls on one line in the 300 px inspector.
        let field = |id, label| {
            reshiki::accessibility::button(id, label, text(label).size(11))
                .padding([6, 7])
                .style(crate::appearance::secondary)
        };
        let files = row![
            hover_hint(
                field("import-choose-file", "Choose file…")
                    .on_press(Message::Imports(Action::Choose)),
                "Structures, pictures, .rsk drawings, or PNG, SVG, PDF and EMF from ReShiki · Several files go side by side · Others are skipped",
                tooltip::Position::Top,
            ),
            field("import-paste-picture", "Paste picture").on_press_maybe(
                (reshiki::clipboard::available() && !self.tab.clipboard_busy)
                    .then_some(Message::PastePicture)
            ),
            self.import_examples_menu(),
        ]
        .spacing(5);
        let hint = text(
            "Or drop files on the drawing. A .rsk dropped alone or calculation files (including ORCA .inp + .xyz) open in tabs. Unreadable or unsupported files are skipped. Plain SVG artwork: use Import SVG as drawing.",
        )
        .size(11)
        .style(muted_text);
        let svg =
            field("import-svg-drawing", SVG_IMPORT).on_press(Message::Imports(Action::ChooseSvg));
        column![editor, actions, files, svg, hint]
            .spacing(10)
            .into()
    }

    /// Outlines the canvas while files are dragged over the window.
    fn import_examples_menu(&self) -> Element<'_, Message> {
        let open = self.imports.examples_menu;
        let anchor = super::popover::choice_anchor(
            "import-examples",
            "Import examples".into(),
            "Examples".into(),
            11.,
            [6, 7],
            open,
            Message::Imports(Action::ExamplesMenu(!open)),
        );
        let popup = open.then(|| {
            let items = EXAMPLES.into_iter().enumerate().map(|(index, example)| {
                reshiki::accessibility::button(
                    format!("import-example-{index}"),
                    example.0,
                    text(example.0).size(12),
                )
                .padding([6, 10])
                .width(Length::Fill)
                .style(super::workspace::control(false))
                .on_press(Message::Example(example.1))
                .into()
            });
            container(column(items))
                .width(170)
                .padding(5)
                .style(super::color_popover::surface)
                .into()
        });
        Element::new(
            super::popover::popover(anchor, popup, Message::Imports(Action::ExamplesMenu(false)))
                .align_end(),
        )
    }

    /// What dropping the hovered files does, and whether it is refused.
    fn drop_label(&self) -> (bool, String) {
        let hovered = &self.imports.hovered;
        let empty_drawing = self.tab.doc.object_ids().next().is_none()
            && !self.tab.drawing_edit_active()
            && self.tab.mapping.review_pair.is_none();
        // Browser drags have no names until the drop.
        if hovered
            .first()
            .is_some_and(|path| path.as_os_str().is_empty())
        {
            let label = if let Some(studio) = &self.tab.studio3d {
                if studio.has_destination() {
                    "Drop to open a document or import coordinates in a new Studio tab"
                } else {
                    "Drop to open a document or import coordinates in this Studio tab"
                }
                .into()
            } else if empty_drawing {
                "Drop to open".into()
            } else {
                unnamed_label(hovered.len())
            };
            return (false, label);
        }
        if self.tab.studio3d.is_some() && hovered.iter().all(|p| kind(p) == Kind::Structure("cif"))
        {
            return (
                false,
                "Drop to choose a crystal or an isolated molecule".into(),
            );
        }
        if hovered.iter().all(|p| kind(p) == Kind::StudioDocument) {
            return (
                false,
                format!("Drop to open in Studio · {}", describe(hovered)),
            );
        }
        let plan = self.drop_plan(hovered, false);
        let label = match &plan {
            Plan::Reject(reason) => return (true, reason.clone()),
            // An empty drawing is replaced by what is dropped.
            Plan::Insert(paths) | Plan::Open(paths) if empty_drawing => {
                format!("Drop to open · {}", describe(paths))
            }
            _ => plan.label(),
        };
        match unsupported(hovered).len() {
            0 => (false, label),
            n => (false, format!("{label} · {n} skipped")),
        }
    }

    pub(super) fn with_drop_overlay<'a>(
        &'a self,
        base: Element<'a, Message>,
    ) -> Element<'a, Message> {
        let layers = stack![base];
        if self.imports.hovered.is_empty() {
            return layers.into();
        }
        let (error, label) = self.drop_label();
        let zone = Zone {
            error,
            dark: self.tab.doc.canvas_theme.is_dark(),
        };
        let accent = zone.colors(false).0;
        let tag = container(text(label).size(12))
            .padding([6, 9])
            .style(move |theme| {
                crate::appearance::container(
                    theme,
                    container::Style {
                        background: Some(Color::WHITE.into()),
                        border: Border {
                            color: accent,
                            width: 1.,
                            radius: 6.0.into(),
                        },
                        shadow: crate::appearance::surface_shadow(iced::Shadow {
                            color: Color::from_rgba(0., 0., 0., 0.25),
                            offset: iced::Vector::new(0., 6.),
                            blur_radius: 18.,
                        }),
                        ..Default::default()
                    },
                )
            });
        layers
            .push(
                canvas::Canvas::new(zone)
                    .width(Length::Fill)
                    .height(Length::Fill),
            )
            .push(container(tag).center(Length::Fill))
            .into()
    }
}

/// The Insert ▾ menu, floating under its button like the other menus.
fn insert_menu(
    anchor: reshiki::accessibility::Button<'_, Message>,
    open: bool,
    ready: bool,
) -> Element<'_, Message> {
    let popup = open.then(|| {
        container(
            reshiki::accessibility::button(
                "import-replace",
                "Replace drawing",
                text("Replace drawing").size(12),
            )
            .width(Length::Fill)
            .padding([6, 10])
            .style(super::workspace::control(false))
            .on_press_maybe(ready.then_some(Message::Import)),
        )
        .width(170)
        .padding(5)
        .style(super::color_popover::surface)
        .into()
    });
    Element::new(
        super::popover::popover(
            hover_hint(anchor, "More ways to insert", tooltip::Position::Top),
            popup,
            Message::Imports(Action::Menu(false)),
        )
        .align_end(),
    )
}

/// The dashed drop outline, colored for the canvas it covers.
struct Zone {
    error: bool,
    dark: bool,
}
impl Zone {
    /// Outline and wash colors on the light canvas, or the dark one.
    fn colors(&self, dark: bool) -> (Color, Color) {
        let rgb = Color::from_rgb8;
        match (self.error, dark) {
            (false, false) => (rgb(39, 87, 75), rgb(221, 239, 232)),
            (false, true) => (rgb(124, 199, 176), rgb(29, 58, 49)),
            (true, false) => (rgb(168, 52, 47), rgb(248, 228, 225)),
            (true, true) => (rgb(238, 140, 132), rgb(58, 34, 32)),
        }
    }
}
impl canvas::Program<Message> for Zone {
    type State = ();
    fn draw(
        &self,
        _: &(),
        renderer: &Renderer,
        _: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let (line, wash) = self.colors(self.dark);
        let inset = 10.;
        let zone = Outline::rounded_rectangle(
            iced::Point::new(inset, inset),
            iced::Size::new(
                (bounds.width - 2. * inset).max(0.),
                (bounds.height - 2. * inset).max(0.),
            ),
            8.0.into(),
        );
        frame.fill(&zone, Color { a: 0.55, ..wash });
        frame.stroke(
            &zone,
            Stroke {
                line_dash: canvas::LineDash {
                    segments: &[8., 5.],
                    offset: 0,
                },
                ..Stroke::default().with_width(2.).with_color(line)
            },
        );
        vec![frame.into_geometry()]
    }
}

#[cfg(test)]
mod tests;
