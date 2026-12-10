//! The attach folder and each window's lock, socket, key and record in it.
use super::PROTOCOL;
use rustix::fs::{FlockOperation, flock};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, DirBuilder, File, OpenOptions},
    io::{self, Read, Write},
    os::unix::{
        fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    time::Duration,
};

/// The folder's name inside the user's private base folder.
const FOLDER: &str = "reshiki-attach";
/// `sun_path` holds 104 bytes on macOS (108 on Linux), with its NUL.
const MAX_SOCKET_PATH: usize = 103;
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

fn denied(why: &str) -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, why.to_owned())
}

pub(crate) fn uid() -> u32 {
    rustix::process::getuid().as_raw()
}

/// The user ID of the process at the other end of `stream`.
pub(crate) fn peer_uid(stream: &UnixStream) -> io::Result<u32> {
    #[cfg(target_os = "linux")]
    return Ok(rustix::net::sockopt::socket_peercred(stream)?.uid.as_raw());
    #[cfg(target_os = "macos")]
    return reshiki_macos::attach::peer_uid(stream);
}

/// Fails unless the process at the other end of `stream` is this user's.
pub(crate) fn check_peer(stream: &UnixStream) -> io::Result<()> {
    if peer_uid(stream)? == uid() {
        Ok(())
    } else {
        Err(denied("the other process belongs to another user"))
    }
}

/// `N` random bytes from the OS.
pub(crate) fn random<const N: usize>() -> io::Result<[u8; N]> {
    let mut bytes = [0; N];
    File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes)
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The user's private base folder: the folder the OS gives this user for
/// temporary files on macOS; on Linux `XDG_RUNTIME_DIR`, else the cache
/// folder. Never `/tmp` or another shared folder.
fn base() -> io::Result<PathBuf> {
    #[cfg(target_os = "macos")]
    let base = reshiki_macos::attach::user_temp_dir()?;
    #[cfg(target_os = "linux")]
    let base = match std::env::var_os("XDG_RUNTIME_DIR") {
        Some(runtime) => PathBuf::from(runtime),
        None => match std::env::var_os("XDG_CACHE_HOME") {
            Some(cache) => PathBuf::from(cache),
            None => {
                PathBuf::from(std::env::var_os("HOME").ok_or_else(|| denied("no home folder"))?)
                    .join(".cache")
            }
        },
    };
    let meta = fs::metadata(&base)?;
    if !meta.is_dir() || meta.uid() != uid() || meta.mode() & 0o022 != 0 {
        return Err(denied("the base folder is not private to this user"));
    }
    Ok(base)
}

/// The attach folder, made when missing.
pub(crate) fn folder() -> io::Result<PathBuf> {
    let folder = base()?.join(FOLDER);
    private(&folder)?;
    Ok(folder)
}

/// Makes `folder` when missing and fails unless it is a real folder that this
/// user owns and only this user can open.
pub(crate) fn private(folder: &Path) -> io::Result<()> {
    match DirBuilder::new().mode(0o700).create(folder) {
        Err(error) if error.kind() != io::ErrorKind::AlreadyExists => return Err(error),
        _ => {}
    }
    let meta = fs::symlink_metadata(folder)?;
    if !meta.is_dir() || meta.uid() != uid() || meta.mode() & 0o777 != 0o700 {
        return Err(denied("the attach folder is not private to this user"));
    }
    Ok(())
}

fn path(folder: &Path, instance: &str, extension: &str) -> PathBuf {
    folder.join(format!("{instance}.{extension}"))
}

/// A new file only this user can read, never through a symbolic link.
fn create(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
        .open(path)
}

/// Whether some process holds `instance`'s lock: false for a set a crash left.
fn alive(folder: &Path, instance: &str) -> bool {
    let Ok(lock) = File::open(path(folder, instance, "lock")) else {
        return false;
    };
    flock(&lock, FlockOperation::NonBlockingLockShared).is_err()
}

/// The instances with a file named `<instance><suffix>` in `folder`.
fn instances(folder: &Path, suffix: &str) -> io::Result<Vec<String>> {
    Ok(fs::read_dir(folder)?
        .filter_map(|entry| {
            let name = entry.ok()?.file_name().into_string().ok()?;
            name.strip_suffix(suffix).map(str::to_owned)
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
        let Ok(lock) = OpenOptions::new()
            .read(true)
            .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
            .open(&lock_path)
        else {
            continue;
        };
        if flock(&lock, FlockOperation::NonBlockingLockExclusive).is_ok() {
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
            let text = fs::read(path(folder, &instance, "json")).ok()?;
            serde_json::from_slice::<Record>(&text)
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
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
        .open(path(folder, instance, "key"))?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.uid() != uid() || meta.mode() & 0o777 != 0o600 {
        return Err(denied("the key file is not private to this user"));
    }
    let mut key = [0; KEY_BYTES];
    file.read_exact(&mut key)?;
    Ok(key)
}

/// `instance`'s socket.
pub(crate) fn socket(folder: &Path, instance: &str) -> PathBuf {
    path(folder, instance, "sock")
}

/// One window's endpoint, removed when dropped. While it lives, its lock is
/// held, so no other process takes its files for a crash's.
pub(crate) struct Window {
    folder: PathBuf,
    pub(crate) instance: String,
    pub(crate) key: [u8; KEY_BYTES],
    pub(crate) listener: UnixListener,
    _lock: File,
}

impl Window {
    /// Publishes a new endpoint in `folder`, after removing what crashed
    /// windows left there.
    pub(crate) fn open(folder: &Path, title: &str) -> io::Result<Self> {
        private(folder)?;
        remove_stale(folder)?;
        let instance = hex(&random::<8>()?);
        let socket = socket(folder, &instance);
        if socket.as_os_str().len() > MAX_SOCKET_PATH {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "the attach folder's path is too long for a socket",
            ));
        }
        // Locked before it has its name, so a window starting now never
        // takes it for one a crash left.
        let partial_lock = path(folder, &instance, "lock.partial");
        let lock = create(&partial_lock)?;
        flock(&lock, FlockOperation::NonBlockingLockExclusive)?;
        fs::rename(&partial_lock, path(folder, &instance, "lock"))?;
        let key = random::<KEY_BYTES>()?;
        let mut key_file = create(&path(folder, &instance, "key"))?;
        key_file.write_all(&key)?;
        key_file.sync_all()?;
        let listener = UnixListener::bind(&socket)?;
        fs::set_permissions(&socket, fs::Permissions::from_mode(0o600))?;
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
