//! Staged animation files and publication after the window accepts a completed job.
use super::*;

#[derive(Debug)]
pub struct PreparedExport {
    path: PathBuf,
    destinations: Vec<PathBuf>,
    separate: bool,
    directory: tempfile::TempDir,
    work: Arc<Work>,
}

impl PreparedExport {
    pub(super) fn new(path: PathBuf, work: Arc<Work>) -> Result<Self, String> {
        let destination = reshiki::storage::save_destination(&path)?;
        Self::create(path, vec![destination], false, work)
    }

    pub(super) fn separate<'a>(
        base: PathBuf,
        labels: impl Iterator<Item = &'a str>,
        extension: &str,
        work: Arc<Work>,
    ) -> Result<Self, String> {
        let stem = base
            .file_stem()
            .ok_or("Choose a base filename for the orbitals.")?;
        let mut destinations = Vec::new();
        for (i, label) in labels.enumerate() {
            let mut name = stem.to_os_string();
            name.push(format!(
                "-mo-{}_{}",
                i + 1,
                encode::file_name(label, extension)
            ));
            let path = base.with_file_name(name);
            if path.try_exists().map_err(|e| e.to_string())? || path.is_symlink() {
                return Err(format!(
                    "{} already exists. Choose another base filename.",
                    path.display()
                ));
            }
            destinations.push(path);
        }
        Self::create(base, destinations, true, work)
    }

    fn create(
        path: PathBuf,
        destinations: Vec<PathBuf>,
        separate: bool,
        work: Arc<Work>,
    ) -> Result<Self, String> {
        let parent = destinations
            .first()
            .ok_or("Select an orbital to export.")?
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
        if !self.separate
            && let Some(metadata) = self
                .destinations
                .first()
                .and_then(|p| std::fs::metadata(p).ok())
        {
            std::fs::set_permissions(self.staged(), metadata.permissions())
                .map_err(|e| e.to_string())?;
        }
        Ok(Arc::new(self))
    }

    pub(super) fn publish(&self) -> Result<Option<PathBuf>, String> {
        // Cancel and publication are serialized by the window event loop.
        if self.work.state.load(Relaxed) == CANCELED {
            return Ok(None);
        }
        if self.separate {
            for (i, dest) in self.destinations.iter().enumerate() {
                let result = tempfile::TempPath::try_from_path(self.staged_at(i))
                    .and_then(|staged| staged.persist_noclobber(dest).map_err(|e| e.error));
                if let Err(e) = result {
                    let mut message = format!("Could not save {}. {e}", dest.display());
                    for written in self.destinations.iter().take(i) {
                        if let Err(undo) = std::fs::remove_file(written) {
                            message.push_str(&format!(
                                " Could not remove {}. {undo}",
                                written.display()
                            ));
                        }
                    }
                    return Err(message);
                }
            }
            Ok(self.destinations.first().cloned())
        } else {
            let destination = self
                .destinations
                .first()
                .ok_or("Missing animation destination.")?;
            std::fs::rename(self.staged(), destination).map_err(|e| e.to_string())?;
            Ok(Some(self.path.clone()))
        }
    }
}

impl Drop for PreparedExport {
    fn drop(&mut self) {
        if self.work.state.load(Relaxed) == CANCELED {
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
