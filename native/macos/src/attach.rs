//! The two macOS calls live attach needs that no safe wrapper offers.
use std::{
    ffi::OsString,
    io,
    os::{
        fd::AsRawFd,
        unix::{ffi::OsStringExt, net::UnixStream},
    },
    path::PathBuf,
};

/// The user ID of the process at the other end of `stream`.
pub fn peer_uid(stream: &UnixStream) -> io::Result<u32> {
    let mut uid: libc::uid_t = 0;
    let mut gid: libc::gid_t = 0;
    // SAFETY: `stream` keeps the descriptor open for this call, and both
    // pointers are to live locals of the right types.
    let result = unsafe { libc::getpeereid(stream.as_raw_fd(), &mut uid, &mut gid) };
    if result == 0 {
        Ok(uid)
    } else {
        Err(io::Error::last_os_error())
    }
}

/// This user's private temporary folder as the OS resolves it, not as
/// `$TMPDIR` says.
pub fn user_temp_dir() -> io::Result<PathBuf> {
    let name = libc::_CS_DARWIN_USER_TEMP_DIR;
    // SAFETY: a null buffer of length 0 only asks for the length needed.
    let length = unsafe { libc::confstr(name, std::ptr::null_mut(), 0) };
    if length == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut buffer = vec![0u8; length];
    // SAFETY: `buffer` holds `length` bytes, the most confstr writes.
    let written = unsafe { libc::confstr(name, buffer.as_mut_ptr().cast(), length) };
    if written == 0 || written > length {
        return Err(io::Error::last_os_error());
    }
    // The length counts the terminating NUL.
    buffer.truncate(written - 1);
    Ok(PathBuf::from(OsString::from_vec(buffer)))
}
