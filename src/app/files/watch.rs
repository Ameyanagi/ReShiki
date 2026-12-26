//! Follow the front native drawing on disk. Watching the directories of the
//! file and of every link on the way to it also catches editors that rename a
//! temporary sibling into place and links that move to another file or folder.
//! A background tab checks its file again when it returns to the front.
use crate::app::{App, Message, document_tab::TabId};
use iced::{
    Subscription, Task,
    futures::{SinkExt, Stream, stream},
};
use notify::{EventKind, RecursiveMode, Watcher, event::ModifyKind};
use reshiki::document::{Document, View};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{self, BufRead, BufReader, Read, Seek},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

type Checksum = [u8; 32];
const LIMIT: u64 = 512 << 20;
pub(super) const CONFLICT: &str = "File changed on disk · Use Save As to keep both versions";
const INTERRUPTED: &str = "File watch interrupted · Retrying automatically";
const UNREADABLE: &str = "Could not reload the drawing";
const RETRY: Duration = Duration::from_secs(1);
const RETRY_MAX: Duration = Duration::from_secs(30);

mod fingerprint;
pub(in crate::app) use fingerprint::Fingerprint;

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
    interrupted: bool,
}

#[derive(Debug, Clone)]
pub enum Event {
    Changed(Target),
    /// Nothing is watching the file until the next retry, so check it now.
    Interrupted(Target),
    Loaded(Ticket, Result<Reload, String>),
}

#[derive(Debug, Clone)]
pub enum Reload {
    SameDrawing(Fingerprint),
    Replacement(Fingerprint, Box<Document>),
}

/// Every file or folder link on the way to the drawing, then the file itself.
fn link_chain(path: &Path) -> Vec<PathBuf> {
    let parts = |path: &Path| -> Vec<_> {
        let parts = path.components().rev();
        parts.map(|part| part.as_os_str().to_owned()).collect()
    };
    let mut rest = parts(&std::path::absolute(path).unwrap_or_else(|_| path.to_owned()));
    let mut chain = Vec::new();
    let mut current = PathBuf::new();
    // A loop ends here too. Its links stay watched until one is repaired.
    let mut links = 0..40;
    while let Some(part) = rest.pop() {
        if part == ".." {
            current.pop();
            continue;
        }
        let next = current.join(part);
        if let Ok(target) = std::fs::read_link(&next)
            && links.next().is_some()
        {
            // Skip system aliases such as /tmp. FSEvents would report the whole disk.
            if cfg!(windows) || rest.is_empty() || current.parent().is_some() {
                chain.push(next);
            }
            rest.extend(parts(&target));
        } else {
            current = next;
        }
    }
    chain.push(current);
    chain
}

/// Signals `true` once the watcher can no longer be trusted.
fn register(
    chain: &[PathBuf],
    tx: tokio::sync::watch::Sender<bool>,
) -> notify::Result<notify::RecommendedWatcher> {
    let mut folders = Vec::new();
    for path in chain {
        let folder = path
            .parent()
            .filter(|dir| !dir.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
            .canonicalize()?;
        if !folders.contains(&folder) {
            folders.push(folder);
        }
    }
    let names: Vec<_> = chain
        .iter()
        .filter_map(|path| path.file_name().map(ToOwned::to_owned))
        .collect();
    let watched = folders.clone();
    let mut watcher = notify::recommended_watcher(move |result: notify::Result<notify::Event>| {
        let Ok(event) = result else {
            tx.send_replace(true);
            return;
        };
        // A watch does not follow its folder through removal or a rename.
        if matches!(
            event.kind,
            EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(_))
        ) && event.paths.iter().any(|path| watched.contains(path))
        {
            tx.send_replace(true);
        } else if event.need_rescan()
            || (!matches!(event.kind, EventKind::Access(_))
                && event.paths.iter().any(|path| {
                    path.file_name()
                        .is_some_and(|name| names.iter().any(|n| n == name))
                }))
        {
            tx.send_modify(|_| {});
        }
    })?;
    for folder in &folders {
        watcher.watch(folder, RecursiveMode::NonRecursive)?;
    }
    Ok(watcher)
}

fn follow(target: &Target) -> impl Stream<Item = Message> + use<> {
    let target = target.clone();
    iced::stream::channel(1, async move |mut output| {
        let mut delay = RETRY;
        loop {
            let started = Instant::now();
            let (tx, mut rx) = tokio::sync::watch::channel(false);
            let path = target.path.clone();
            let watcher = reshiki::task::spawn_blocking(move || {
                let chain = link_chain(&path);
                let watcher = register(&chain, tx)?;
                // A link may have moved while its folders were registered.
                let moved = link_chain(&path) != chain;
                Ok::<_, notify::Error>((watcher, chain, moved))
            })
            .await;
            if let Ok(Ok((_watcher, chain, moved))) = watcher {
                if moved {
                    rx.mark_changed();
                }
                let lost = loop {
                    // The first check, after registration, covers edits during
                    // Open, tab switches, retries and link changes.
                    let changed = Message::Disk(Event::Changed(target.clone()));
                    if output.send(changed).await.is_err() {
                        return;
                    }
                    let closed = rx.changed().await.is_err();
                    // One write can produce several notifications. Read after the burst.
                    tokio::time::sleep(Duration::from_millis(150)).await;
                    let failed = *rx.borrow_and_update();
                    if closed || failed {
                        break true;
                    }
                    let path = target.path.clone();
                    let latest = reshiki::task::spawn_blocking(move || link_chain(&path)).await;
                    if latest.ok().as_ref() != Some(&chain) {
                        break false;
                    }
                };
                if !lost {
                    continue;
                }
            }
            // Only a watcher that lasted earns a quick retry again.
            if started.elapsed() > RETRY_MAX {
                delay = RETRY;
            }
            let interrupted = Message::Disk(Event::Interrupted(target.clone()));
            if output.send(interrupted).await.is_err() {
                return;
            }
            tokio::time::sleep(delay).await;
            delay = (delay * 2).min(RETRY_MAX);
        }
    })
}

impl Ticket {
    fn load(&self) -> Result<Reload, String> {
        // An unattended reload should never ingest an unbounded replacement.
        const OVERSIZE: &str = "Over 512 MB. Close the tab and reopen the file.";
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
        #[cfg(not(feature = "desktop-lite"))]
        if self.github.locate(Some(path)).is_some() || self.github.old(Some(path)).is_some() {
            return;
        }
        if self.tab.office.is_some()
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
            interrupted: false,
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
        let (target, interrupted) = match event {
            Event::Loaded(ticket, result) => return self.disk_loaded(ticket, result),
            Event::Changed(target) => (target, false),
            Event::Interrupted(target) => (target, true),
        };
        let Some(disk) = self.tab.disk.as_mut().filter(|d| d.target == target) else {
            return Task::none();
        };
        disk.generation = disk.generation.wrapping_add(1);
        disk.pending = true;
        if !interrupted {
            disk.interrupted = false;
            // A tab keeps its status while it is in the background.
            if self.status == INTERRUPTED {
                self.status = "File watch resumed".into();
                self.error = false;
            }
        } else if !disk.interrupted && !disk.conflict {
            // Warn once, and never in place of an unresolved conflict.
            disk.interrupted = true;
            self.status = INTERRUPTED.into();
            self.error = true;
        }
        Task::none()
    }

    fn disk_loaded(&mut self, ticket: Ticket, result: Result<Reload, String>) -> Task<Message> {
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
                // The file is back as saved, so its last problem is over.
                if self.status == CONFLICT || self.status.starts_with(UNREADABLE) {
                    self.error = disk.interrupted;
                    self.status = if disk.interrupted {
                        INTERRUPTED.into()
                    } else {
                        "File on disk is unchanged".into()
                    };
                }
                return Task::none();
            }
            Ok(Reload::Replacement(..)) if dirty => {
                disk.conflict = true;
                self.status = CONFLICT.into();
                self.error = true;
                return Task::none();
            }
            Ok(Reload::Replacement(hash, doc)) => (hash, doc),
            // Keep the conflict or retry notice while the file is unreadable.
            Err(_) if disk.conflict || (disk.interrupted && self.status != CONFLICT) => {
                return Task::none();
            }
            Err(error) => {
                self.status = if disk.interrupted {
                    INTERRUPTED.into()
                } else {
                    format!("{UNREADABLE} · {error}")
                };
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
pub(in crate::app) fn before_save(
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
