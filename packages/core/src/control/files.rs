use crate::{library::is_link, AppError, Result};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
};

fn private_error() -> AppError {
    AppError::new("control_permissions", "The local runtime directory or credential file could not be opened safely. Check the profile's ownership and permissions.")
}

fn regular(path: &Path) -> Result<()> {
    let metadata = fs::symlink_metadata(path).map_err(|_| private_error())?;
    if !metadata.is_file() || is_link(&metadata) {
        return Err(private_error());
    }
    Ok(())
}

pub(super) fn runtime_directory(root: &Path) -> Result<PathBuf> {
    let run = root.join("run");
    match fs::symlink_metadata(&run) {
        Ok(metadata) if !metadata.is_dir() || is_link(&metadata) => return Err(private_error()),
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                if let Err(error) = fs::DirBuilder::new().mode(0o700).create(&run) {
                    if error.kind() != std::io::ErrorKind::AlreadyExists {
                        return Err(error.into());
                    }
                }
            }
            #[cfg(not(unix))]
            if let Err(error) = fs::create_dir(&run) {
                if error.kind() != std::io::ErrorKind::AlreadyExists {
                    return Err(error.into());
                }
            }
        }
        Err(_) => return Err(private_error()),
    }
    let metadata = fs::symlink_metadata(&run).map_err(|_| private_error())?;
    if !metadata.is_dir() || is_link(&metadata) {
        return Err(private_error());
    }
    Ok(run)
}

#[cfg(unix)]
pub(super) fn set_runtime_permissions(run: &Path, service: bool) -> Result<()> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    if service {
        let metadata = fs::symlink_metadata(run)?;
        // SAFETY: geteuid and getegid take no arguments.
        if metadata.uid() != unsafe { libc::geteuid() }
            || metadata.gid() != unsafe { libc::getegid() }
        {
            return Err(private_error());
        }
    }
    fs::set_permissions(
        run,
        fs::Permissions::from_mode(if service { 0o750 } else { 0o700 }),
    )?;
    Ok(())
}

pub(super) fn open_lease(path: &Path) -> Result<File> {
    match fs::symlink_metadata(path) {
        Ok(_) => regular(path)?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return Err(private_error()),
    }
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options.open(path).map_err(|_| private_error())?;
    regular(path)?;
    Ok(file)
}

pub(super) fn publish(path: &Path, bytes: &[u8], service: bool) -> Result<()> {
    let temporary = path.with_file_name(format!("control-{}.tmp", uuid::Uuid::new_v4().simple()));
    let result = (|| {
        let mut file = create_private(&temporary, service)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        match fs::symlink_metadata(path) {
            Ok(_) => {
                regular(path)?;
                fs::remove_file(path)?;
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Err(private_error()),
        }
        fs::rename(&temporary, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

pub(super) fn read_discovery(path: &Path, service: bool) -> Result<Vec<u8>> {
    let parent = path.parent().ok_or_else(private_error)?;
    let parent_metadata = fs::symlink_metadata(parent).map_err(|_| private_error())?;
    if !parent_metadata.is_dir() || is_link(&parent_metadata) {
        return Err(private_error());
    }
    regular(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let metadata = fs::metadata(path)?;
        let (directory_mask, file_mask) = if service {
            (0o027, 0o037)
        } else {
            (0o077, 0o077)
        };
        if parent_metadata.permissions().mode() & directory_mask != 0
            || metadata.permissions().mode() & file_mask != 0
            || metadata.uid() != parent_metadata.uid()
            || (service && metadata.gid() != parent_metadata.gid())
        {
            return Err(private_error());
        }
    }
    #[cfg(not(unix))]
    let _ = service;
    let file = File::open(path)?;
    if file.metadata()?.len() > 4096 {
        return Err(private_error());
    }
    let mut bytes = Vec::new();
    file.take(4097).read_to_end(&mut bytes)?;
    if bytes.len() > 4096 {
        return Err(private_error());
    }
    Ok(bytes)
}

pub(super) fn engine_running(profile: &Path) -> Result<bool> {
    let path = profile.join("run").join("engine.lock");
    regular(&path)?;
    let file = OpenOptions::new().read(true).write(true).open(path)?;
    // Do not trust endpoint information left by a crashed process. An active
    // host owns an exclusive lease; a free lease means no command can be sent.
    match file.try_lock_shared() {
        Ok(()) => Ok(false),
        Err(error) => match error {
            std::fs::TryLockError::WouldBlock => Ok(true),
            std::fs::TryLockError::Error(error) => Err(error.into()),
        },
    }
}

#[cfg(not(windows))]
fn create_private(path: &Path, service: bool) -> Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        options.mode(0o600);
        let file = options.open(path)?;
        if service {
            file.set_permissions(fs::Permissions::from_mode(0o640))?;
        }
        Ok(file)
    }
    #[cfg(not(unix))]
    {
        let _ = service;
        Ok(options.open(path)?)
    }
}

#[cfg(windows)]
fn create_private(path: &Path, service: bool) -> Result<File> {
    use std::os::windows::{ffi::OsStrExt, io::FromRawHandle};
    use windows_sys::Win32::{
        Foundation::{LocalFree, INVALID_HANDLE_VALUE},
        Security::{
            Authorization::{
                ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
            },
            SECURITY_ATTRIBUTES,
        },
        Storage::FileSystem::{
            CreateFileW, CREATE_NEW, FILE_ATTRIBUTE_NORMAL, FILE_GENERIC_READ, FILE_GENERIC_WRITE,
            FILE_SHARE_READ,
        },
    };
    // Protected DACL: only the file's owner receives access. The credential is
    // created with this ACL, so there is no briefly world-readable publication.
    let sddl = super::rpc::windows_control_acl(service, "GR")?;
    let mut descriptor = std::ptr::null_mut();
    let converted = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            std::ptr::null_mut(),
        )
    };
    if converted == 0 {
        return Err(private_error());
    }
    let attributes = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor,
        bInheritHandle: 0,
    };
    let path: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let handle = unsafe {
        CreateFileW(
            path.as_ptr(),
            FILE_GENERIC_READ | FILE_GENERIC_WRITE,
            FILE_SHARE_READ,
            &attributes,
            CREATE_NEW,
            FILE_ATTRIBUTE_NORMAL,
            std::ptr::null_mut(),
        )
    };
    unsafe {
        LocalFree(descriptor);
    }
    if handle == INVALID_HANDLE_VALUE {
        return Err(private_error());
    }
    Ok(unsafe { File::from_raw_handle(handle) })
}
