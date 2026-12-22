//! Follow the front native drawing on disk. Watching the directory also
//! catches editors that replace the file by renaming a temporary sibling.
//! A background tab checks its file again when it returns to the front.
use crate::app::{App, Message, document_tab::TabId};
use iced::{
    Subscription, Task,
    futures::{SinkExt, Stream, stream},
};
use notify::{EventKind, RecursiveMode, Watcher};
use reshiki::document::{Document, View};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{self, BufRead, BufReader, Read, Seek},
    path::{Path, PathBuf},
    time::Duration,
};

type Checksum = [u8; 32];
const LIMIT: u64 = 512 << 20;
pub(super) const CONFLICT: &str = "File changed on disk · Use Save As to keep both versions";

mod fingerprint;
pub(super) use fingerprint::Fingerprint;

/// Save preflight must work even for drawings above the automatic reload limit.
fn file_fingerprint(file: &File) -> io::Result<Checksum> {
    let mut input = BufReader::with_capacity(64 * 1024, file);
    let mut hash = Sha256::new();
    loop {
        let chunk = input.fill_buf()?;
        if chunk.is_empty() {
            return Ok(hash.finalize().into());
        }
        hash.update(chunk);
        let read = chunk.len();
        input.consume(read);
    }
}

#[derive(Debug, Clone, Hash, PartialEq, Eq)]
pub struct Target {
    tab: TabId,
    epoch: u64,
    path: PathBuf,
}

#[derive(Debug, Clone, Hash, PartialEq, Eq)]
pub struct Ticket {
    target: Target,
    saved: Fingerprint,
    generation: u64,
    revision: u64,
}

pub(in crate::app) struct State {
    target: Target,
    saved: Fingerprint,
    generation: u64,
    pending: bool,
    conflict: bool,
}

#[derive(Debug, Clone)]
pub enum Event {
    Changed(Target),
    Loaded(Ticket, Result<Reload, String>),
}

#[derive(Debug, Clone)]
pub enum Reload {
    SameDrawing(Fingerprint),
    Replacement(Fingerprint, Box<Document>),
}

fn follow(target: &Target) -> impl Stream<Item = Message> + use<> {
    let target = target.clone();
    iced::stream::channel(1, async move |mut output| {
        let (tx, mut rx) = tokio::sync::mpsc::channel(1);
        let path = target.path.clone();
        let watcher = reshiki::task::spawn_blocking(move || {
            let resolved = reshiki::storage::save_destination(&path).unwrap_or(path);
            let name = resolved.file_name().map(ToOwned::to_owned);
            let mut watcher =
                notify::recommended_watcher(move |result: notify::Result<notify::Event>| {
                    if result.is_ok_and(|event| {
                        event.need_rescan()
                            || (!matches!(event.kind, EventKind::Access(_))
                                && event
                                    .paths
                                    .iter()
                                    .any(|path| path.file_name() == name.as_deref()))
                    }) {
                        let _ = tx.try_send(());
                    }
                })?;
            let parent = resolved
                .parent()
                .filter(|dir| !dir.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            watcher.watch(parent, RecursiveMode::NonRecursive)?;
            Ok::<_, notify::Error>(watcher)
        })
        .await;
        // Check after registration to cover edits during Open and tab switches.
        let changed = || Message::Disk(Event::Changed(target.clone()));
        if output.send(changed()).await.is_err() {
            return;
        }
        let Ok(Ok(_watcher)) = watcher else { return };
        while rx.recv().await.is_some() {
            // One write can produce several notifications. Read after the burst.
            tokio::time::sleep(Duration::from_millis(150)).await;
            let _ = rx.try_recv();
            if output.send(changed()).await.is_err() {
                return;
            }
        }
    })
}

impl Ticket {
    fn load(&self) -> Result<Reload, String> {
        // An unattended reload should never ingest an unbounded replacement.
        const OVERSIZE: &str = "Over 512 MB. Open the file manually.";
        let file = super::open(&self.target.path).map_err(|error| error.to_string())?;
        if file.metadata().is_ok_and(|meta| meta.len() > LIMIT) {
            if file_fingerprint(&file).map_err(|e| e.to_string())? == self.saved.bytes {
                return Ok(Reload::SameDrawing(self.saved));
            }
            return Err(OVERSIZE.into());
        }
        let mut bytes = Vec::new();
        file.take(LIMIT + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() as u64 > LIMIT {
            return Err(OVERSIZE.into());
        }
        let hash: Checksum = Sha256::digest(&bytes).into();
        if hash == self.saved.bytes {
            return Ok(Reload::SameDrawing(self.saved));
        }
        let fingerprint = Fingerprint::from_hash(&bytes, hash);
        if fingerprint.matches(self.saved) {
            return Ok(Reload::SameDrawing(fingerprint));
        }
        let doc = Box::new(Document::from_native_file(&bytes)?);
        Ok(Reload::Replacement(fingerprint, doc))
    }
}

fn read(ticket: &Ticket) -> impl Stream<Item = Message> + use<> {
    let ticket = ticket.clone();
    stream::once(async move {
        let requested = ticket.clone();
        let result = reshiki::task::spawn_blocking(move || requested.load())
            .await
            .map_err(|e| e.to_string())
            .and_then(|r| r);
        Message::Disk(Event::Loaded(ticket, result))
    })
}

impl App {
    pub(super) fn follow_disk(&mut self, hash: Option<Fingerprint>) {
        let previous = self.tab.disk.take();
        let (Some(saved), Some(path)) = (hash, self.tab.path.as_deref()) else {
            return;
        };
        if self.tab.office.is_some()
            || self.github.locate(Some(path)).is_some()
            || self.github.old(Some(path)).is_some()
            || !path
                .extension()
                .and_then(|s| s.to_str())
                .is_some_and(reshiki::compatibility::is_native_extension)
        {
            return;
        }
        let target = Target {
            tab: self.tab.id,
            epoch: self.tab.file_epoch,
            path: path.to_owned(),
        };
        // A write can be followed immediately by a second, external write.
        // The same subscription stays alive across Save, so keep any notice
        // that arrived while the save task held off reloads.
        let (generation, pending) = previous
            .filter(|disk| disk.target == target)
            .map(|disk| (disk.generation, disk.pending))
            .unwrap_or_default();
        self.tab.disk = Some(State {
            target,
            saved,
            generation,
            pending,
            conflict: false,
        });
    }

    fn watched_file(&self) -> Option<&State> {
        let disk = self.tab.disk.as_ref()?;
        (self.tab.office.is_none()
            && self.tab.file_epoch == disk.target.epoch
            && self.tab.id == disk.target.tab
            && self.tab.path.as_ref() == Some(&disk.target.path))
        .then_some(disk)
    }

    pub(super) fn save_baseline(&self) -> Option<(PathBuf, Fingerprint)> {
        let disk = self.watched_file()?;
        Some((disk.target.path.clone(), disk.saved))
    }

    pub(super) fn disk_save_conflict(&mut self) {
        if let Some(disk) = &mut self.tab.disk {
            disk.conflict = true;
        }
    }

    fn disk_ticket(&self) -> Option<Ticket> {
        let disk = self.watched_file()?;
        if !(disk.pending || disk.conflict && !self.tab.shown_dirty())
            || self.modal_dialog_open()
            || self.agent_busy(self.tab.id).is_some()
        {
            return None;
        }
        Some(Ticket {
            target: disk.target.clone(),
            saved: disk.saved,
            generation: disk.generation,
            revision: self.tab.revision,
        })
    }

    pub(in crate::app) fn disk_subscription(&self) -> Subscription<Message> {
        let Some(disk) = self.watched_file() else {
            return Subscription::none();
        };
        let events = Subscription::run_with(disk.target.clone(), follow);
        match self.disk_ticket() {
            None => events,
            Some(ticket) => Subscription::batch([events, Subscription::run_with(ticket, read)]),
        }
    }

    pub(in crate::app) fn disk_event(&mut self, event: Event) -> Task<Message> {
        let Event::Loaded(ticket, result) = event else {
            if let Event::Changed(target) = event
                && let Some(disk) = self.tab.disk.as_mut()
                && disk.target == target
            {
                disk.generation = disk.generation.wrapping_add(1);
                disk.pending = true;
            }
            return Task::none();
        };
        if self.disk_ticket().as_ref() != Some(&ticket) {
            return Task::none();
        }
        let dirty = self.dirty();
        let Some(disk) = self.tab.disk.as_mut() else {
            return Task::none();
        };
        disk.pending = false;
        // A temporary read error must not forget an unresolved conflict.
        // Once clean, wait for a new notification instead of retrying in a loop.
        disk.conflict &= dirty && result.is_err();
        let (hash, doc) = match result {
            Ok(Reload::SameDrawing(hash)) => {
                disk.saved = hash;
                return Task::none();
            }
            Ok(Reload::Replacement(..)) if dirty => {
                disk.conflict = true;
                self.status = CONFLICT.into();
                self.error = true;
                return Task::none();
            }
            Ok(Reload::Replacement(hash, doc)) => (hash, doc),
            Err(error) => {
                self.status = format!("Could not reload the drawing · {error}");
                self.error = true;
                return Task::none();
            }
        };
        let camera = self.tab.camera;
        self.show_opened(*doc, Some(ticket.target.path));
        self.follow_disk(Some(hash));
        self.restore_view(View {
            center: camera.center,
            zoom: camera.zoom,
        });
        self.status = match self.status.strip_prefix("Opened ") {
            Some(what) => format!("Reloaded {what}"),
            None => self
                .status
                .replacen("Document opened", "Reloaded changes from disk", 1),
        };
        self.sync_keyboard_drawing();
        Task::batch([
            crate::app::tagged(self.sync_drawing_follow_ups(false), self.tab.id),
            self.accessibility_refresh(),
        ])
    }
}

/// Check on the writing thread even if the notification is still in flight.
pub(super) fn before_save(
    path: &Path,
    baseline: Option<(PathBuf, Fingerprint)>,
) -> Result<(), String> {
    if let Some((source, expected)) = baseline
        && crate::session::same_file(&source, path)
        && path.try_exists().map_err(|e| e.to_string())?
    {
        let mut file = super::open(path).map_err(|e| e.to_string())?;
        if file_fingerprint(&file).map_err(|e| e.to_string())? != expected.bytes {
            // A view-only rewrite can land before the directory notification.
            if expected.drawing.is_none() || file.metadata().is_ok_and(|m| m.len() > LIMIT) {
                return Err(CONFLICT.into());
            }
            file.rewind().map_err(|e| e.to_string())?;
            let mut bytes = Vec::new();
            file.take(LIMIT + 1)
                .read_to_end(&mut bytes)
                .map_err(|e| e.to_string())?;
            if !expected.matches(Fingerprint::written(&bytes)) {
                return Err(CONFLICT.into());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
