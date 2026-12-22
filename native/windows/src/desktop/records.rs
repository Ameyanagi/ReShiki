//! Per-user storage for opt-in desktop attachment. Check the opened object
//! before using it, and never repair permissions on a pre-existing path.
use super::{Endpoint, Security, error, own};
use std::{
    ffi::OsString,
    fs::File,
    io,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Path, PathBuf},
    ptr,
};
use windows::{
    Win32::{
        Foundation::{
            BOOL, ERROR_ALREADY_EXISTS, GENERIC_READ, GENERIC_WRITE, HANDLE, WIN32_ERROR,
        },
        Security::{
            ACCESS_ALLOWED_ACE, ACE_HEADER,
            Authorization::{GetSecurityInfo, SE_FILE_OBJECT},
            CONTAINER_INHERIT_ACE, DACL_SECURITY_INFORMATION, EqualSid, GetAce,
            GetSecurityDescriptorControl, GetSecurityDescriptorOwner, OBJECT_INHERIT_ACE,
            OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SE_DACL_PROTECTED,
        },
        Storage::FileSystem::{
            CREATE_NEW, CreateDirectoryW, CreateFileW, FILE_ALL_ACCESS,
            FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
            FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_TYPE_DISK, GetFileType,
        },
        System::{Com::CoTaskMemFree, SystemServices::ACCESS_ALLOWED_ACE_TYPE},
        UI::Shell::{FOLDERID_LocalAppData, KF_FLAG_DEFAULT, SHGetKnownFolderPath},
    },
    core::PCWSTR,
};

pub fn folder() -> io::Result<PathBuf> {
    // SAFETY: Copy the shell's NUL-terminated path before releasing it.
    let folder = unsafe {
        let name =
            SHGetKnownFolderPath(&FOLDERID_LocalAppData, KF_FLAG_DEFAULT, None).map_err(error)?;
        let root = OsString::from_wide(name.as_wide());
        CoTaskMemFree(Some(name.0.cast()));
        PathBuf::from(root).join("ReShiki.Attach")
    };
    private(&folder)?;
    Ok(folder)
}

fn wide_path(path: &Path) -> io::Result<Vec<u16>> {
    let mut name: Vec<_> = path.as_os_str().encode_wide().collect();
    if name.contains(&0) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    name.push(0);
    Ok(name)
}

fn security(directory: bool) -> io::Result<Security> {
    let user = Endpoint::current()?.identity.user;
    let inherit = if directory { "OICI" } else { "" };
    Security::from_sddl(&format!("O:{user}D:P(A;{inherit};FA;;;{user})"))
}

pub fn private(folder: &Path) -> io::Result<()> {
    let security = security(true)?;
    let name = wide_path(folder)?;
    // SAFETY: The name and descriptor stay live throughout creation.
    if let Err(cause) =
        unsafe { CreateDirectoryW(PCWSTR(name.as_ptr()), Some(&security.attributes())) }
        && cause.code() != ERROR_ALREADY_EXISTS.to_hresult()
    {
        return Err(error(cause));
    }
    let file = File::options()
        .read(true)
        .custom_flags((FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS).0)
        .open(folder)?;
    verify(&file, &security, true)
}

pub fn create(path: &Path) -> io::Result<File> {
    let security = security(false)?;
    let name = wide_path(path)?;
    // SAFETY: Windows copies the name and security at creation. Transfer the
    // synchronous, non-inheritable handle exactly once, keeping rename enabled.
    let handle = unsafe {
        CreateFileW(
            PCWSTR(name.as_ptr()),
            (GENERIC_READ | GENERIC_WRITE).0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            Some(&security.attributes()),
            CREATE_NEW,
            FILE_FLAG_OPEN_REPARSE_POINT,
            None,
        )
    }
    .map_err(|cause| match WIN32_ERROR::from_error(&cause) {
        Some(code) => io::Error::from_raw_os_error(code.0 as i32),
        None => error(cause),
    })?;
    let file = File::from(own(handle)?);
    verify(&file, &security, false)?;
    Ok(file)
}

pub fn open(path: &Path) -> io::Result<File> {
    let file = File::options()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)?;
    verify(&file, &security(false)?, false)?;
    Ok(file)
}

fn verify(file: &File, expected: &Security, directory: bool) -> io::Result<()> {
    let handle = HANDLE(file.as_raw_handle());
    let metadata = file.metadata()?;
    // SAFETY: The file owns this handle for the entire check.
    if unsafe { GetFileType(handle) } != FILE_TYPE_DISK
        || metadata.is_dir() != directory
        || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
    {
        return Err(io::ErrorKind::PermissionDenied.into());
    }

    let mut owner = PSID::default();
    let mut user = PSID::default();
    let mut acl = ptr::null_mut();
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    let mut control = 0;
    // SAFETY: The owner and DACL returned by GetSecurityInfo borrow the
    // LocalFree allocation kept alive by Security. The expected SID likewise
    // borrows the descriptor constructed from our own token.
    unsafe {
        GetSecurityInfo(
            handle,
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            Some(&mut owner),
            None,
            Some(&mut acl),
            None,
            Some(&mut descriptor),
        )
        .ok()
        .map_err(error)?;
        let actual = Security(descriptor);
        GetSecurityDescriptorControl(actual.0, &mut control, &mut 0).map_err(error)?;
        GetSecurityDescriptorOwner(expected.0, &mut user, &mut BOOL::default()).map_err(error)?;
        if owner.is_invalid()
            || EqualSid(owner, user).is_err()
            || control & SE_DACL_PROTECTED.0 == 0
            || acl.is_null()
            || (*acl).AceCount != 1
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        // GetAce returns a typed, variable-length entry in this DACL. Only
        // interpret the mask and inline SID after checking the entry type.
        let mut entry = ptr::null_mut();
        GetAce(acl, 0, &mut entry).map_err(error)?;
        let header = &*entry.cast::<ACE_HEADER>();
        let flags = if directory {
            (CONTAINER_INHERIT_ACE | OBJECT_INHERIT_ACE).0 as u8
        } else {
            0
        };
        let ace = entry.cast::<ACCESS_ALLOWED_ACE>();
        if u32::from(header.AceType) != ACCESS_ALLOWED_ACE_TYPE
            || header.AceFlags != flags
            || (*ace).Mask != FILE_ALL_ACCESS.0
            || EqualSid(PSID((&raw mut (*ace).SidStart).cast()), user).is_err()
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs::{self, TryLockError},
        io::{Read, Write},
        os::windows::fs::{symlink_dir, symlink_file},
    };
    use windows::Win32::Foundation::ERROR_PRIVILEGE_NOT_HELD;

    #[test]
    fn private_files_support_publication_and_locking() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path().join("個人");
        private(&dir)?;
        private(&dir)?;
        let staging = dir.join("staging");
        let record = dir.join("record");
        let mut writer = create(&staging)?;
        writer.write_all(&[42; 32])?;
        assert_eq!(
            create(&staging).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        writer.try_lock()?;
        fs::rename(staging, &record)?;
        let mut reader = open(&record)?;
        assert!(matches!(reader.try_lock(), Err(TryLockError::WouldBlock)));
        writer.unlock()?;
        reader.try_lock()?;
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes)?;
        assert_eq!(bytes, [42; 32]);
        assert!(reader.write_all(&[0]).is_err());
        assert!(private(&record).is_err());
        assert!(open(&dir).is_err());
        Ok(())
    }

    #[test]
    fn rejects_extra_grants_without_repairing_them() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path().join("shared");
        let user = Endpoint::current()?.identity.user;
        let shared =
            Security::from_sddl(&format!("O:{user}D:P(A;OICI;FA;;;{user})(A;OICI;FR;;;WD)"))?;
        let name = wide_path(&dir)?;
        // SAFETY: Both arguments remain valid for the call.
        unsafe {
            CreateDirectoryW(PCWSTR(name.as_ptr()), Some(&shared.attributes())).map_err(error)?;
        }
        let record = dir.join("record");
        fs::write(&record, b"public")?;
        for _ in 0..2 {
            assert_eq!(
                private(&dir).unwrap_err().kind(),
                io::ErrorKind::PermissionDenied
            );
            assert_eq!(
                open(&record).unwrap_err().kind(),
                io::ErrorKind::PermissionDenied
            );
        }
        assert_eq!(fs::read(record)?, b"public");
        Ok(())
    }

    #[test]
    fn rejects_links_even_when_targets_are_private() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path().join("private");
        let link = temp.path().join("link");
        private(&dir)?;
        if let Err(cause) = symlink_dir(&dir, &link) {
            // Developer Mode or the symlink privilege is needed on Windows.
            if cause.raw_os_error() == Some(ERROR_PRIVILEGE_NOT_HELD.0 as i32) {
                return Ok(());
            }
            return Err(cause);
        }
        assert!(private(&link).is_err());
        let record = dir.join("record");
        drop(create(&record)?);
        let alias = dir.join("alias");
        symlink_file(record, &alias)?;
        assert!(open(&alias).is_err());
        Ok(())
    }
}
