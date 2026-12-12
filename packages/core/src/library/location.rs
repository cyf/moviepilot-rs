//! Physical root ownership is captured at admission and checked at every later write.
use super::*;

pub(crate) fn root_identity(path: &Path) -> Result<String> {
    let metadata = fs::symlink_metadata(path)?;
    if is_link(&metadata) {
        return Err(AppError::new(
            "intake_path",
            "Linked or reparse paths are not allowed.",
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Ok(format!("{}:{}", metadata.dev(), metadata.ino()))
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::{
            Foundation::{CloseHandle, INVALID_HANDLE_VALUE},
            Storage::FileSystem::{
                CreateFileW, GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
                FILE_FLAG_BACKUP_SEMANTICS, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
                OPEN_EXISTING,
            },
        };
        let name: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        // No inherited handle; open metadata only and allow ordinary filesystem activity.
        let handle = unsafe {
            CreateFileW(
                name.as_ptr(),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS,
                std::ptr::null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            return Err(std::io::Error::last_os_error().into());
        }
        let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
        let success = unsafe { GetFileInformationByHandle(handle, &mut info) };
        let error = std::io::Error::last_os_error();
        unsafe {
            CloseHandle(handle);
        }
        if success == 0 {
            return Err(error.into());
        }
        if info.dwFileAttributes & 0x400 != 0 {
            return Err(AppError::new(
                "intake_path",
                "Linked or reparse paths are not allowed.",
            ));
        }
        Ok(format!(
            "{}:{}:{}",
            info.dwVolumeSerialNumber, info.nFileIndexHigh, info.nFileIndexLow
        ))
    }
    #[cfg(not(any(unix, windows)))]
    {
        Ok(format!("{:?}", metadata.created()?))
    }
}

pub(crate) fn trusted_root(path: &str) -> Result<(PathBuf, String)> {
    let path = Path::new(path);
    if !path.is_absolute()
        || path
            .components()
            .any(|part| matches!(part, std::path::Component::ParentDir))
    {
        return Err(AppError::new(
            "intake_path",
            "Choose an absolute directory without parent traversal.",
        ));
    }
    // Ancestors may be platform aliases (macOS `/var`, Windows 8.3 names), but
    // the selected directory itself must be real.
    if is_link(&fs::symlink_metadata(path)?) {
        return Err(AppError::new(
            "intake_path",
            "Every directory component must be a real local directory.",
        ));
    }
    let root = fs::canonicalize(path)?;
    let mut component_path = PathBuf::new();
    for component in root.components() {
        component_path.push(component);
        if matches!(component, std::path::Component::Prefix(_)) {
            continue;
        }
        let metadata = fs::symlink_metadata(&component_path)?;
        if is_link(&metadata) || !metadata.is_dir() {
            return Err(AppError::new(
                "intake_path",
                "Every directory component must be a real local directory.",
            ));
        }
    }
    let identity = root_identity(&root)?;
    Ok((root, identity))
}

pub(crate) fn item_root(settings: &Settings, item: &LibraryItem) -> Result<PathBuf> {
    if let Some(location) = &item.location {
        let (root, identity) = trusted_root(&location.root)?;
        if identity != location.identity {
            return Err(AppError::new(
                "intake_root_changed",
                "The accepted library directory was replaced. Review the intake source.",
            ));
        }
        checked_file(&root, Path::new(&item.path))?;
        Ok(root)
    } else {
        library_root(&settings.library_path)
    }
}
