//! A preview owns the exact changed copies. Only a confirmed plan may publish
//! them. No file handles or borrowed model data cross the worker boundary.
use reshiki::{
    compound_numbers::{CompoundNumber, CompoundSeries, SeriesChanges, SeriesScope},
    document::{Document, View},
    typography::TextFormat,
};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    io::{Read, Write},
    ops::Range,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use unicode_segmentation::UnicodeSegmentation;

const MAX_FILE: usize = 64 << 20;
const MAX_BATCH: usize = 256 << 20;
const MAX_ENTRIES: usize = 8192;
const OUTPUT: &str = "ReShiki numbered - ";
const OUTPUT_SUFFIX: usize = 8;

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Summary {
    pub inputs: usize,
    pub drawings: usize,
    pub changed_files: usize,
    pub added: usize,
    pub updated: usize,
    pub skipped: usize,
    pub conflicts: usize,
    pub office_background: Option<&'static str>,
}

#[derive(Clone)]
pub(crate) struct Plan {
    pub summary: Summary,
    pub details: Arc<[String]>,
    files: Arc<[Input]>,
    pub(super) series: Arc<CompoundSeries>,
}

impl std::fmt::Debug for Plan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Plan")
            .field("summary", &self.summary)
            .finish_non_exhaustive()
    }
}

impl Plan {
    pub fn can_write(&self) -> bool {
        self.summary.conflicts == 0 && self.summary.changed_files > 0
    }
}

struct Input {
    path: PathBuf,
    relative: PathBuf,
    digest: [u8; 32],
    output: Option<Vec<u8>>,
}

fn check(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Relaxed) {
        return Err("Compound numbering canceled".into());
    }
    Ok(())
}

// A blocked network drive must not keep the editor's runtime alive at exit.
async fn worker<T: Send + 'static>(
    run: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let (send, receive) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name("reshiki-compound-files".into())
        .spawn(move || {
            let _ = send.send(run());
        })
        .map_err(|e| e.to_string())?;
    receive
        .await
        .map_err(|_| "The compound numbering worker stopped")?
}

pub(super) async fn preview(
    paths: Vec<PathBuf>,
    series: CompoundSeries,
    scope: SeriesScope<'static>,
    format: TextFormat,
    cancel: Arc<AtomicBool>,
) -> Result<Plan, String> {
    worker(move || prepare(paths, series, scope, format, &cancel)).await
}

pub(super) async fn write(
    plan: Plan,
    parent: PathBuf,
    cancel: Arc<AtomicBool>,
) -> Result<PathBuf, String> {
    worker(move || publish(&plan, &parent, &cancel)).await
}

fn linked(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // FILE_ATTRIBUTE_REPARSE_POINT also covers directory junctions.
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    metadata.is_symlink()
}

fn native(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(reshiki::compatibility::is_native_extension)
}

fn limit(path: &Path) -> Option<usize> {
    if native(path) {
        return Some(MAX_FILE);
    }
    if let Some(ext) = path.extension().and_then(|s| s.to_str())
        && ["docx", "pptx", "xlsx"]
            .iter()
            .any(|kind| ext.eq_ignore_ascii_case(kind))
    {
        return Some(super::office_package::MAX_PACKAGE);
    }
    None
}

fn read(path: &Path) -> Result<Vec<u8>, String> {
    let max = limit(path).ok_or("Unsupported file type")?;
    let metadata = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if linked(&metadata) || !metadata.is_file() {
        return Err("Expected a regular file".into());
    }
    let mut bytes = Vec::new();
    if metadata.len() <= max as u64 {
        fs::File::open(path)
            .and_then(|f| f.take(max as u64 + 1).read_to_end(&mut bytes))
            .map_err(|e| e.to_string())?;
    }
    if metadata.len() > max as u64 || bytes.len() > max {
        return Err(format!("Exceeds the {} MB file limit", max >> 20));
    }
    Ok(bytes)
}

impl Input {
    fn verified(&self) -> Result<Vec<u8>, String> {
        let bytes = read(&self.path).map_err(|e| format!("{} · {e}", self.path.display()))?;
        let digest: [u8; 32] = Sha256::digest(&bytes).into();
        if digest != self.digest {
            return Err(format!(
                "{} changed. Preview the files again.",
                self.path.display()
            ));
        }
        Ok(bytes)
    }
}

#[derive(Default)]
struct Report {
    summary: Summary,
    details: Vec<String>,
}

impl Report {
    fn skip(&mut self, path: &Path, reason: &str) {
        self.summary.skipped += 1;
        self.details
            .push(format!("{} · Skipped · {reason:.240}", path.display()));
    }
    fn conflict(&mut self, path: &Path, reason: &str) {
        self.summary.conflicts += 1;
        self.details
            .push(format!("{} · Conflict · {reason:.240}", path.display()));
    }
}

fn discover(
    mut paths: Vec<PathBuf>,
    report: &mut Report,
    cancel: &AtomicBool,
) -> Result<BTreeMap<PathBuf, PathBuf>, String> {
    let mut inputs = BTreeMap::new();
    let mut seen = HashSet::new();
    let mut roots = HashSet::new();
    paths.sort();
    paths.dedup();
    let mut remaining = MAX_ENTRIES
        .checked_sub(paths.len())
        .ok_or("Select fewer files or folders")?;
    for root in paths {
        let name = root
            .file_name()
            .unwrap_or_else(|| std::ffi::OsStr::new("Drawings"));
        // Distinct dropped roots may have identical names. Allocate their
        // top-level names before walking so nested paths stay intact.
        let mut base = PathBuf::from(name);
        let mut suffix = 1;
        while !roots.insert(base.to_string_lossy().to_lowercase()) {
            suffix += 1;
            let mut renamed = root.file_stem().unwrap_or(name).to_os_string();
            renamed.push(format!(" ({suffix})"));
            if let Some(ext) = root.extension() {
                renamed.push(".");
                renamed.push(ext);
            }
            base = renamed.into();
        }
        let mut pending = vec![(root.clone(), base)];
        while let Some((path, relative)) = pending.pop() {
            check(cancel)?;
            let metadata = match fs::symlink_metadata(&path) {
                Ok(m) => m,
                Err(e) => {
                    report.skip(&path, &e.to_string());
                    continue;
                }
            };
            if linked(&metadata) || !(metadata.is_file() || metadata.is_dir()) {
                report.skip(&path, "Link or special file");
                continue;
            }
            // Skip earlier copies during a folder scan, but accept a numbered
            // folder or a file inside it when the user drops it explicitly.
            if metadata.is_dir()
                && path != root
                && path
                    .file_name()
                    .and_then(|v| v.to_str())
                    .and_then(|name| name.strip_prefix(OUTPUT))
                    .is_some_and(|s| {
                        s.len() == OUTPUT_SUFFIX && s.bytes().all(|b| b.is_ascii_alphanumeric())
                    })
            {
                report.skip(&path, "Previous numbering output");
                continue;
            }
            let canonical = match path.canonicalize() {
                Ok(name) => name,
                Err(e) => {
                    report.skip(&path, &e.to_string());
                    continue;
                }
            };
            if !seen.insert(canonical) {
                continue;
            }
            if metadata.is_dir() {
                let entries = match fs::read_dir(&path) {
                    Ok(entries) => entries,
                    Err(e) => {
                        report.skip(&path, &e.to_string());
                        continue;
                    }
                };
                let mut children = Vec::new();
                for entry in entries {
                    check(cancel)?;
                    remaining = remaining
                        .checked_sub(1)
                        .ok_or("Choose a smaller folder (8,192 entries maximum)")?;
                    match entry {
                        Ok(item) => children.push((item.path(), relative.join(item.file_name()))),
                        Err(e) => report.skip(&path, &e.to_string()),
                    }
                }
                children.sort_unstable();
                pending.extend(children.into_iter().rev());
            } else {
                report.summary.inputs += 1;
                if limit(&path).is_some() {
                    inputs.insert(path, relative);
                } else {
                    report.skip(&path, "Unsupported file type");
                }
            }
        }
    }
    Ok(inputs)
}

pub(super) fn native_bytes(doc: &mut Document, view: Option<View>) -> Result<Vec<u8>, String> {
    // Preserve the input's version and stored results. A normal
    // editor Save may lower the version or discard optional results.
    #[derive(serde::Serialize)]
    struct Native<'a> {
        #[serde(flatten)]
        doc: &'a Document,
        #[serde(skip_serializing_if = "Option::is_none")]
        view: Option<View>,
    }
    doc.require_version(doc.file_version());
    serde_json::to_vec_pretty(&Native { doc, view }).map_err(|e| e.to_string())
}

enum Contents<'a> {
    Native(Box<Document>, &'a [u8]),
    Office(Box<super::office_package::Package<'a>>),
}

impl<'a> Contents<'a> {
    fn parse(path: &Path, bytes: &'a [u8]) -> Result<Self, String> {
        if native(path) {
            return Ok(Self::Native(Box::new(Document::from_json(bytes)?), bytes));
        }
        super::office_package::read(bytes)
            .map(Box::new)
            .map(Self::Office)
    }

    fn documents(&mut self) -> &mut [Document] {
        match self {
            Self::Native(doc, _) => std::slice::from_mut(doc.as_mut()),
            Self::Office(package) => package.documents_mut(),
        }
    }
}

// Use the template's live field even when the same digits appear in the prose.
fn number_span(link: &CompoundNumber) -> Option<Range<usize>> {
    let reference = link.reference.as_ref()?;
    let start = reference.before.len();
    Some(start..start + reference.label.len())
}

fn excerpt(text: &str, focus: Option<&Range<usize>>) -> String {
    const LIMIT: usize = 24;
    let parts = text.grapheme_indices(true);
    let count = parts.clone().count();
    if count <= LIMIT {
        return text.to_owned();
    }
    // Leave space for an ellipsis at either end. Legacy captions without
    // a separate number keep their opening words.
    let width = LIMIT - 2;
    let middle = focus.map_or(0, |span| {
        let index = |byte| parts.clone().take_while(|(i, _)| *i < byte).count();
        (index(span.start) + index(span.end)) / 2
    });
    let start = middle.saturating_sub(width / 2).min(count - width);
    let mut result = String::new();
    if start > 0 {
        result.push('…');
    }
    result.extend(parts.skip(start).take(width).map(|(_, part)| part));
    if start + width < count {
        result.push('…');
    }
    result
}

fn changed_caption(old: &str, span: Option<&Range<usize>>, link: &CompoundNumber) -> String {
    let mut before = excerpt(old, span);
    let mut after = excerpt(&link.text, number_span(link).as_ref());
    if before == after {
        // The note changed, or the label itself exceeds the preview width.
        // Locate the first differing byte, but cut only on grapheme boundaries.
        let at = old
            .bytes()
            .zip(link.text.bytes())
            .take_while(|(a, b)| a == b)
            .count();
        let focus = at..at;
        before = excerpt(old, Some(&focus));
        after = excerpt(&link.text, Some(&focus));
    }
    if before == after {
        format!("caption changed ({after})")
    } else {
        format!("{before} → {after}")
    }
}

fn prepare(
    paths: Vec<PathBuf>,
    mut series: CompoundSeries,
    scope: SeriesScope<'_>,
    format: TextFormat,
    cancel: &AtomicBool,
) -> Result<Plan, String> {
    check(cancel)?;
    if matches!(scope, SeriesScope::Selected(_)) {
        return Err("Use existing labels or all molecules for a file batch".into());
    }
    let mut report = Report::default();
    let paths = discover(paths, &mut report, cancel)?;
    let mut files = Vec::new();
    let mut total = 0;
    // Decode one file at a time. Every manual label (even in the last
    // embedded drawing) must be reserved before assigning the first one.
    for (path, relative) in paths {
        check(cancel)?;
        let bytes = match read(&path) {
            Ok(bytes) => bytes,
            Err(e) => {
                report.skip(&path, &e);
                continue;
            }
        };
        total += bytes.len();
        if total > MAX_BATCH {
            return Err("Select at most 256 MB of drawings at a time".into());
        }
        let mut contents = match Contents::parse(&path, &bytes) {
            Ok(contents) => contents,
            Err(e) => {
                report.skip(&path, &e);
                continue;
            }
        };
        let unverified_pictures = match &contents {
            Contents::Office(package) => package.unverified_pictures,
            Contents::Native(..) => 0,
        };
        if let Contents::Office(package) = &contents {
            for group in package.native_only.chunks(12) {
                let ids = group
                    .iter()
                    .map(usize::to_string)
                    .collect::<Vec<_>>()
                    .join(", ");
                let noun = if group.len() == 1 {
                    "Drawing"
                } else {
                    "Drawings"
                };
                report.details.push(format!(
                    "{} · {noun} {ids} · Using native Word add-in data. The matching previews contain no separate drawing data and may be out of date.",
                    relative.display()
                ));
            }
        }
        let docs = contents.documents();
        if docs.is_empty() {
            let reason = if unverified_pictures > 0 {
                "No editable ReShiki drawings found. Office may have removed the drawing data from the pictures."
            } else {
                "No embedded ReShiki drawings"
            };
            report.skip(&path, reason);
            continue;
        }
        if unverified_pictures > 0 {
            let noun = if unverified_pictures == 1 {
                "picture"
            } else {
                "pictures"
            };
            report.details.push(format!(
                "{} · {unverified_pictures} {noun} left unchanged · No matching drawing data",
                relative.display()
            ));
        }
        report.summary.drawings += docs.len();
        let mut conflict = None;
        for (i, doc) in docs.iter().enumerate() {
            check(cancel)?;
            if let Err(e) = series.reserve_manual(doc) {
                conflict = Some(format!("Drawing {} · {e}", i + 1));
                break;
            }
        }
        if let Some(reason) = conflict {
            report.conflict(&path, &reason);
            continue;
        }
        files.push(Input {
            path,
            relative,
            digest: Sha256::digest(&bytes).into(),
            output: None,
        });
    }

    let mut office_settings = None;
    let mut prepared = 0;
    for file in &mut files {
        check(cancel)?;
        let bytes = file.verified()?;
        let mut contents = Contents::parse(&file.path, &bytes)?;
        let mut changes = SeriesChanges::default();
        let mut examples = Vec::new();
        let mut conflict = None;
        let drawings = contents.documents();
        let multiple = drawings.len() > 1;
        for (i, doc) in drawings.iter_mut().enumerate() {
            check(cancel)?;
            let previous: HashMap<_, _> = doc
                .compound_numbers
                .iter()
                .map(|link| (link.annotation, (link.text.clone(), number_span(link))))
                .collect();
            let update = match series.apply(doc, scope, format.clone()) {
                Ok(update) => update,
                Err(e) => {
                    conflict = Some(format!("Drawing {} · {e}", i + 1));
                    break;
                }
            };
            changes.added += update.added;
            changes.updated += update.updated;
            let first = examples.len();
            for link in &doc.compound_numbers {
                if examples.len() >= 4 {
                    break;
                }
                let text = link.text.as_str();
                let current = || excerpt(text, number_span(link).as_ref());
                match previous.get(&link.annotation) {
                    None => examples.push(format!("+{}", current())),
                    Some((old, span)) if old != text => {
                        examples.push(changed_caption(old, span.as_ref(), link))
                    }
                    Some((_, None)) if link.is_automatic() => {
                        examples.push(format!("linked {}", current()))
                    }
                    _ => (),
                }
            }
            if multiple && let Some(example) = examples.get_mut(first) {
                *example = format!("Drawing {} · {example}", i + 1);
            }
        }
        if let Some(reason) = conflict {
            report.conflict(&file.path, &reason);
            continue;
        }
        if changes.changed() == 0 {
            report
                .details
                .push(format!("{} · Unchanged", file.relative.display()));
            continue;
        }
        check(cancel)?;
        let output = match contents {
            Contents::Office(package) => {
                let settings =
                    office_settings.get_or_insert_with(crate::appearance::Settings::load);
                if package.has_objects() {
                    report.summary.office_background = Some(settings.copy_background.label());
                }
                package.write(settings)
            }
            Contents::Native(mut doc, source) => native_bytes(&mut doc, View::read(source)),
        }
        .map_err(|e| format!("{} · {e}", file.path.display()))?;
        prepared += output.len();
        if prepared > MAX_BATCH || limit(&file.path).is_none_or(|max| output.len() > max) {
            return Err(format!(
                "{} · Updated copies exceed the size limit",
                file.path.display()
            ));
        }
        file.output = Some(output);
        report.summary.added += changes.added;
        report.summary.updated += changes.updated;
        report.summary.changed_files += 1;
        let labels = if examples.is_empty() {
            String::new()
        } else {
            format!(" · {}", examples.join(" · "))
        };
        report.details.push(format!(
            "{} · {} added, {} updated{labels}",
            file.relative.display(),
            changes.added,
            changes.updated
        ));
    }
    check(cancel)?;
    Ok(Plan {
        summary: report.summary,
        details: report.details.into(),
        files: files.into(),
        series: Arc::new(series),
    })
}

fn publish(plan: &Plan, parent: &Path, cancel: &AtomicBool) -> Result<PathBuf, String> {
    if !plan.can_write() {
        return Err("Resolve conflicts and preview at least one changed file first".into());
    }
    // Unchanged drawings can reserve labels too. Check every input before
    // creating any output, even those that do not need their own copy.
    for file in plan.files.iter() {
        check(cancel)?;
        file.verified()?;
    }
    check(cancel)?;
    let folder = tempfile::Builder::new()
        .prefix(OUTPUT)
        .rand_bytes(OUTPUT_SUFFIX)
        .tempdir_in(parent)
        .map_err(|e| e.to_string())?;
    for file in plan.files.iter() {
        let Some(bytes) = &file.output else {
            continue;
        };
        check(cancel)?;
        let path = folder.path().join(&file.relative);
        let dir = path.parent().ok_or("Missing output directory")?;
        let save = || -> std::io::Result<()> {
            fs::create_dir_all(dir)?;
            let mut staged = reshiki::storage::temporary_in(dir, 0o666)?;
            staged.write_all(bytes)?;
            staged.flush()?;
            staged.persist_noclobber(&path)?;
            Ok(())
        };
        save().map_err(|e| format!("{} · {e}", file.relative.display()))?;
    }
    check(cancel)?;
    Ok(folder.keep())
}

#[cfg(test)]
mod tests;
