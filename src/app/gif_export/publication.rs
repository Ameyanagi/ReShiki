//! Staged animation files and publication after the window accepts a completed job.
use super::*;

#[derive(Debug)]
struct Destination {
    path: PathBuf,
    replace: bool,
}

/// The exact names shown by the picker confirmation. Only previously seen
/// destinations may be replaced, even if another file appears during encoding.
#[derive(Debug)]
pub(super) struct SeparateFiles {
    first_name: Option<PathBuf>,
    files: Vec<Destination>,
}

impl SeparateFiles {
    pub(super) fn inspect<'a>(
        base: &Path,
        labels: impl Iterator<Item = &'a str>,
        extension: &str,
    ) -> Result<Self, String> {
        Self::numbered(
            base,
            labels.enumerate().map(|(i, label)| {
                format!(
                    "-mo-{}_{}",
                    i + 1,
                    encode::orbital_file_name(label, extension)
                )
            }),
        )
    }

    pub(super) fn frames(base: &Path, count: usize) -> Result<Self, String> {
        if count == 0 {
            return Err("There are no frames to export.".into());
        }
        Self::numbered(base, (1..=count).map(|i| format!("-{i:04}.png")))
    }

    pub(super) fn count(&self) -> usize {
        self.files.len()
    }

    fn numbered(base: &Path, suffixes: impl Iterator<Item = String>) -> Result<Self, String> {
        let stem = base
            .file_stem()
            .ok_or("Choose a base filename for the export.")?;
        let mut files = Vec::new();
        let mut first_name = None;
        let mut targets = std::collections::HashSet::new();
        for suffix in suffixes {
            let mut name = stem.to_os_string();
            name.push(suffix);
            let numbered = base.with_file_name(name);
            let path = reshiki::storage::save_destination(&numbered)?;
            first_name.get_or_insert(numbered);
            if !targets.insert(path.canonicalize().unwrap_or_else(|_| path.clone())) {
                return Err(
                    "Two numbered outputs point to the same file. Choose another base filename."
                        .into(),
                );
            }
            let replace = existing_file(&path)?;
            files.push(Destination { path, replace });
        }
        Ok(Self { first_name, files })
    }

    pub(super) fn replacements(&self) -> usize {
        self.files.iter().filter(|file| file.replace).count()
    }
}

fn existing_file(path: &Path) -> Result<bool, String> {
    match std::fs::symlink_metadata(path) {
        Ok(m) if m.is_file() || m.is_symlink() => Ok(true),
        Ok(_) => Err(format!(
            "{} is not a file. Choose another base filename.",
            path.display()
        )),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(format!("Could not check {}. {e}", path.display())),
    }
}

#[derive(Debug)]
pub struct PreparedExport {
    path: PathBuf,
    destinations: Vec<Destination>,
    separate: bool,
    directory: tempfile::TempDir,
    keep_backups: std::sync::atomic::AtomicBool,
    work: Arc<Work>,
}

impl PreparedExport {
    pub(super) fn new(path: PathBuf, work: Arc<Work>) -> Result<Self, String> {
        let destination = reshiki::storage::save_destination(&path)?;
        Self::create(
            path,
            vec![Destination {
                path: destination,
                replace: true,
            }],
            false,
            work,
        )
    }

    pub(super) fn separate(files: SeparateFiles, work: Arc<Work>) -> Result<Self, String> {
        let path = files.first_name.ok_or("Select an orbital to export.")?;
        Self::create(path, files.files, true, work)
    }

    fn create(
        path: PathBuf,
        destinations: Vec<Destination>,
        separate: bool,
        work: Arc<Work>,
    ) -> Result<Self, String> {
        let parent = destinations
            .first()
            .ok_or("Select an orbital to export.")?
            .path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let directory = tempfile::Builder::new()
            .prefix(".reshiki-export-")
            .tempdir_in(parent)
            .map_err(|e| e.to_string())?;
        Ok(Self {
            path,
            destinations,
            separate,
            directory,
            keep_backups: false.into(),
            work,
        })
    }

    pub(super) fn staged(&self) -> PathBuf {
        self.staged_at(0)
    }

    pub(super) fn staged_at(&self, index: usize) -> PathBuf {
        self.directory.path().join(index.to_string())
    }

    pub(super) fn ready(self) -> Result<Arc<Self>, String> {
        #[cfg(unix)]
        for (i, file) in self.destinations.iter().enumerate() {
            if file.replace
                && let Ok(metadata) = std::fs::metadata(&file.path)
            {
                std::fs::set_permissions(self.staged_at(i), metadata.permissions())
                    .map_err(|e| e.to_string())?;
            }
        }
        Ok(Arc::new(self))
    }

    pub(super) fn publish(&self) -> Result<Option<PathBuf>, String> {
        // Cancel and publication are serialized by the window event loop.
        if self.work.state.load(Relaxed) == CANCELED {
            return Ok(None);
        }
        if self.separate {
            self.publish_separate()?;
        } else {
            let dest = self
                .destinations
                .first()
                .ok_or("Missing animation destination.")?;
            std::fs::rename(self.staged(), &dest.path).map_err(|e| e.to_string())?;
        }
        Ok(Some(self.path.clone()))
    }

    fn publish_separate(&self) -> Result<(), String> {
        let mut written = Vec::new();
        for (i, file) in self.destinations.iter().enumerate() {
            let backup = self.directory.path().join(format!("{i}.original"));
            let result = (|| {
                if existing_file(&file.path)? {
                    if !file.replace {
                        return Err(format!(
                            "{} appeared during export. Try again to confirm replacement.",
                            file.path.display()
                        ));
                    }
                    std::fs::rename(&file.path, &backup).map_err(|e| e.to_string())?;
                    written.push((&file.path, Some(backup)));
                } else {
                    // Record a new destination only after its rename succeeds.
                    std::fs::rename(self.staged_at(i), &file.path).map_err(|e| e.to_string())?;
                    written.push((&file.path, None));
                    return Ok(());
                }
                std::fs::rename(self.staged_at(i), &file.path).map_err(|e| e.to_string())
            })();
            if let Err(e) = result {
                let mut message = format!("Could not save {}. {e}", file.path.display());
                for (path, backup) in written.into_iter().rev() {
                    let undo = match backup {
                        Some(original) => std::fs::rename(&original, path).inspect_err(|_| {
                            // A failed restoration must survive staged-file cleanup.
                            message.push_str(&format!(
                                " Original retained at {}.",
                                original.display()
                            ));
                            self.keep_backups.store(true, Relaxed);
                        }),
                        None => std::fs::remove_file(path),
                    };
                    if let Err(undo) = undo {
                        message.push_str(&format!(" Could not restore {}. {undo}", path.display()));
                    }
                }
                return Err(message);
            }
        }
        Ok(())
    }
}

impl Drop for PreparedExport {
    fn drop(&mut self) {
        if self.keep_backups.load(Relaxed) {
            self.directory.disable_cleanup(true);
        } else if self.work.state.load(Relaxed) == CANCELED {
            // Even removing the staged file can block on an unresponsive volume.
            // At shutdown, leave it in place if best-effort cleanup cannot run.
            self.directory.disable_cleanup(true);
            let path = self.directory.path().to_owned();
            let _ = std::thread::Builder::new().spawn(move || {
                let _ = std::fs::remove_dir_all(path);
            });
        }
    }
}

#[cfg(test)]
#[path = "publication_tests.rs"]
mod tests;
