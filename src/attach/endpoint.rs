//! Per-window locks, keys and records in the user's private attach folder.
use super::PROTOCOL;
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, TryLockError},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};

#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub(crate) use unix::{check_peer, folder, private, random, socket};
#[cfg(unix)]
use unix::{create, open, private_key};

#[cfg(windows)]
use reshiki_windows::desktop::{
    attach,
    records::{create, open, open as private_key},
};
#[cfg(windows)]
pub(crate) use reshiki_windows::desktop::{
    attach::random,
    records::{folder, private},
};

/// How old a lock without its name must be before cleanup takes it for one a
/// crash left; a window that is starting locks its own within moments.
const PARTIAL_AGE: Duration = Duration::from_secs(10);
/// Bytes in a key.
pub(crate) const KEY_BYTES: usize = 32;

/// What a window publishes beside its socket. It holds no secret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Record {
    pub(crate) instance: String,
    pub(crate) pid: u32,
    pub(crate) build: String,
    pub(crate) protocol: [u32; 2],
    pub(crate) title: String,
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn path(folder: &Path, instance: &str, extension: &str) -> PathBuf {
    folder.join(format!("{instance}.{extension}"))
}

/// Whether some process holds `instance`'s lock: false for a set a crash left.
fn alive(folder: &Path, instance: &str) -> bool {
    let Ok(lock) = open(&path(folder, instance, "lock")) else {
        return false;
    };
    matches!(lock.try_lock_shared(), Err(TryLockError::WouldBlock))
}

/// The instances with a file named `<instance><suffix>` in `folder`.
fn instances(folder: &Path, suffix: &str) -> io::Result<Vec<String>> {
    Ok(fs::read_dir(folder)?
        .filter_map(|entry| {
            let name = entry.ok()?.file_name().into_string().ok()?;
            let id = name.strip_suffix(suffix)?;
            #[cfg(windows)]
            if id.len() != 16 || !id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
                return None;
            }
            Some(id.to_owned())
        })
        .collect())
}

/// Removes every set whose lock no process holds, under that lock, and every
/// lock a crash left before it had its name: unlocked, and older than
/// [`PARTIAL_AGE`], so one a window just created and has not locked yet stays.
fn remove_stale(folder: &Path) -> io::Result<()> {
    let named = instances(folder, ".lock")?
        .into_iter()
        .map(|id| (id, "lock"));
    let old = |id: &String| {
        fs::symlink_metadata(path(folder, id, "lock.partial"))
            .and_then(|meta| meta.modified())
            .is_ok_and(|modified| modified.elapsed().is_ok_and(|age| age > PARTIAL_AGE))
    };
    let unnamed = instances(folder, ".lock.partial")?
        .into_iter()
        .filter(old)
        .map(|id| (id, "lock.partial"));
    for (instance, extension) in named.chain(unnamed).collect::<Vec<_>>() {
        let lock_path = path(folder, &instance, extension);
        let Ok(lock) = open(&lock_path) else {
            continue;
        };
        if lock.try_lock().is_ok() {
            for extension in ["sock", "key", "json", "json.partial"] {
                let _ = fs::remove_file(path(folder, &instance, extension));
            }
            let _ = fs::remove_file(&lock_path);
        }
    }
    Ok(())
}

/// The records of the windows running now, in `folder`.
pub(crate) fn live(folder: &Path) -> io::Result<Vec<Record>> {
    let mut records: Vec<Record> = instances(folder, ".lock")?
        .into_iter()
        .filter(|instance| alive(folder, instance))
        .filter_map(|instance| {
            let file = open(&path(folder, &instance, "json")).ok()?;
            serde_json::from_reader::<_, Record>(io::BufReader::new(file.take(64 * 1024)))
                .ok()
                .filter(|record| record.instance == instance)
        })
        .collect();
    records.sort_by(|a, b| a.instance.cmp(&b.instance));
    Ok(records)
}

/// `instance`'s key, read only from a regular file this user owns and only
/// this user can read, never through a symbolic link.
pub(crate) fn key(folder: &Path, instance: &str) -> io::Result<[u8; KEY_BYTES]> {
    let mut file = private_key(&path(folder, instance, "key"))?;
    let mut key = [0; KEY_BYTES];
    file.read_exact(&mut key)?;
    Ok(key)
}

/// One window's endpoint, removed when dropped. While it lives, its lock is
/// held, so no other process takes its files for a crash's.
pub(crate) struct Window {
    folder: PathBuf,
    pub(crate) instance: String,
    pub(crate) key: [u8; KEY_BYTES],
    #[cfg(unix)]
    pub(crate) listener: std::os::unix::net::UnixListener,
    #[cfg(windows)]
    pub(crate) listener: Option<attach::Listener>,
    _lock: File,
}

impl Window {
    /// Publishes a new endpoint in `folder`, after removing what crashed
    /// windows left there.
    pub(crate) fn open(folder: &Path, title: &str) -> io::Result<Self> {
        private(folder)?;
        remove_stale(folder)?;
        let bytes = random::<8>()?;
        let instance = hex(&bytes);
        // Locked before it has its name, so a window starting now never
        // takes it for one a crash left.
        let partial_lock = path(folder, &instance, "lock.partial");
        let lock = create(&partial_lock)?;
        lock.try_lock()?;
        fs::rename(&partial_lock, path(folder, &instance, "lock"))?;
        let key = random::<KEY_BYTES>()?;
        let mut key_file = create(&path(folder, &instance, "key"))?;
        key_file.write_all(&key)?;
        key_file.sync_all()?;
        #[cfg(unix)]
        let listener = unix::listen(folder, &instance)?;
        #[cfg(windows)]
        let listener = Some(attach::listen(u64::from_be_bytes(bytes))?);
        let record = Record {
            instance: instance.clone(),
            pid: std::process::id(),
            build: reshiki::updates::CURRENT_VERSION.to_owned(),
            protocol: PROTOCOL,
            title: title.to_owned(),
        };
        // Written whole, then renamed, so a reader never sees half of it.
        let partial = path(folder, &instance, "json.partial");
        create(&partial)?.write_all(&serde_json::to_vec(&record)?)?;
        fs::rename(&partial, path(folder, &instance, "json"))?;
        Ok(Self {
            folder: folder.to_owned(),
            instance,
            key,
            listener,
            _lock: lock,
        })
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        for extension in ["json", "sock", "key", "lock"] {
            let _ = fs::remove_file(path(&self.folder, &self.instance, extension));
        }
    }
}
