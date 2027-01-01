//! Per-user Unix endpoints and local peer checks.
use std::{
    fs::{self, DirBuilder, File, OpenOptions},
    io::{self, Read},
    os::unix::{
        fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
};

/// The folder's name inside the user's private base folder.
const FOLDER: &str = "reshiki-attach";
/// `sun_path` holds 104 bytes on macOS (108 on Linux), with its NUL.
const MAX_SOCKET_PATH: usize = 103;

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

/// A new file only this user can read, never through a symbolic link.
pub(super) fn create(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
        .open(path)
}

pub(super) fn open(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
        .open(path)
}

pub(super) fn private_key(path: &Path) -> io::Result<File> {
    let file = open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.uid() != uid() || meta.mode() & 0o777 != 0o600 {
        return Err(denied("the key file is not private to this user"));
    }
    Ok(file)
}

/// `instance`'s socket.
pub(crate) fn socket(folder: &Path, instance: &str) -> PathBuf {
    super::path(folder, instance, "sock")
}

pub(super) fn listen(folder: &Path, instance: &str) -> io::Result<UnixListener> {
    let socket = socket(folder, instance);
    if socket.as_os_str().len() > MAX_SOCKET_PATH {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the attach folder's path is too long for a socket",
        ));
    }
    let listener = UnixListener::bind(&socket)?;
    fs::set_permissions(&socket, fs::Permissions::from_mode(0o600))?;
    Ok(listener)
}
