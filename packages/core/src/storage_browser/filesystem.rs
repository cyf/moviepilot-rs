use super::{digest, display, failure};
use crate::{
    library::{is_link, root_identity},
    Result,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs,
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};
use ts_rs::TS;

const MAX_ENTRIES: usize = 20_000;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum StorageEntryKind {
    File,
    Directory,
    Symlink,
    Other,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct StorageEntry {
    pub path: String,
    pub name: String,
    pub kind: StorageEntryKind,
    pub size: f64,
    pub modified_at: Option<String>,
    pub hidden: bool,
    pub revision: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct StorageDeleteReview {
    pub root_id: String,
    pub root_revision: String,
    pub path: String,
    pub revision: String,
    pub files: u32,
    pub directories: u32,
    pub bytes: f64,
    pub created_at: String,
}
pub(super) fn name(name: &str) -> Result<()> {
    let stem = name.split('.').next().unwrap_or_default().to_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ["COM", "LPT"].iter().any(|prefix| {
            stem.strip_prefix(prefix).is_some_and(|n| {
                matches!(
                    n,
                    "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            })
        });
    if name.is_empty()
        || name.len() > 255
        || name.trim() != name
        || name.ends_with('.')
        || name
            .chars()
            .any(|c| c.is_control() || "/\\<>:\"|?*".contains(c))
        || reserved
        || name == "."
        || name == ".."
    {
        return Err(failure("storage_name"));
    }
    Ok(())
}
pub(crate) fn relative(value: &str) -> Result<PathBuf> {
    if value.len() > 4096 || value.contains('\\') || value.starts_with('/') {
        return Err(failure("storage_path"));
    }
    let mut result = PathBuf::new();
    for part in value.split('/').filter(|part| !part.is_empty()) {
        name(part).map_err(|_| failure("storage_path"))?;
        result.push(part);
    }
    if result
        .components()
        .any(|part| !matches!(part, Component::Normal(_)))
    {
        return Err(failure("storage_path"));
    }
    Ok(result)
}
pub(super) fn existing(root: &Path, relative: &Path) -> Result<PathBuf> {
    let mut current = root.to_path_buf();
    for component in relative.components() {
        let Component::Normal(part) = component else {
            return Err(failure("storage_path"));
        };
        current.push(part);
        let metadata = fs::symlink_metadata(&current)?;
        if is_link(&metadata) || !(metadata.is_file() || metadata.is_dir()) {
            return Err(failure("storage_link"));
        }
    }
    let canonical = current.canonicalize()?;
    if !canonical.starts_with(root) {
        return Err(failure("storage_path"));
    }
    Ok(canonical)
}
/// Retain configured paths even while their final directory is unavailable.
/// The lexical form protects the configuration itself; projecting through the
/// longest accessible ancestor also protects targets reached through aliases.
pub(super) fn protected_paths(path: &Path) -> Result<Vec<PathBuf>> {
    if !path.is_absolute() {
        return Err(failure("storage_unavailable"));
    }
    fn normalize(path: &Path) -> PathBuf {
        let mut normalized = PathBuf::new();
        for component in path.components() {
            match component {
                Component::CurDir => {}
                Component::ParentDir => {
                    normalized.pop();
                }
                _ => normalized.push(component),
            }
        }
        normalized
    }
    let mut paths = vec![normalize(path)];
    let components: Vec<_> = path.components().collect();
    for count in (1..=components.len()).rev() {
        let ancestor: PathBuf = components[..count].iter().collect();
        if let Ok(mut canonical) = ancestor.canonicalize() {
            for component in &components[count..] {
                canonical.push(component);
            }
            let projected = normalize(&canonical);
            if !paths.contains(&projected) {
                paths.push(projected);
            }
            break;
        }
    }
    Ok(paths)
}
pub(crate) fn signature(path: &Path) -> Result<String> {
    let meta = fs::symlink_metadata(path)?;
    if is_link(&meta) || !(meta.is_dir() || meta.is_file()) {
        return Err(failure("storage_link"));
    }
    digest(&(
        root_identity(path)?,
        meta.len(),
        meta.is_dir(),
        format!("{:?}", meta.modified()?),
        format!("{:?}", meta.created().ok()),
    ))
}
pub(super) fn cancel(flag: &AtomicBool) -> Result<()> {
    if flag.load(Ordering::Relaxed) {
        return Err(crate::AppError::new(
            "cancelled",
            "Deletion cancelled. Review the remaining files before starting a new deletion.",
        ));
    }
    Ok(())
}
pub(super) fn list(
    directory: &Path,
    relative: &Path,
    show_hidden: bool,
) -> Result<(Vec<StorageEntry>, bool)> {
    let mut entries = Vec::new();
    for (visited, item) in fs::read_dir(directory)?.enumerate() {
        if visited >= MAX_ENTRIES {
            return Err(failure("storage_limit"));
        }
        let item = item?;
        let Some(label) = item.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let meta = fs::symlink_metadata(item.path())?;
        #[cfg(windows)]
        let hidden = {
            use std::os::windows::fs::MetadataExt;
            label.starts_with('.') || meta.file_attributes() & 2 != 0
        };
        #[cfg(not(windows))]
        let hidden = label.starts_with('.');
        if !show_hidden && hidden {
            continue;
        }
        let kind = if is_link(&meta) {
            StorageEntryKind::Symlink
        } else if meta.is_dir() {
            StorageEntryKind::Directory
        } else if meta.is_file() {
            StorageEntryKind::File
        } else {
            StorageEntryKind::Other
        };
        entries.push(StorageEntry {
            path: display(&relative.join(&label)),
            name: label,
            kind,
            size: meta.len() as f64,
            modified_at: meta
                .modified()
                .ok()
                .map(|t| chrono::DateTime::<chrono::Utc>::from(t).to_rfc3339()),
            hidden,
            revision: if name(&item.file_name().to_string_lossy()).is_ok() {
                signature(&item.path()).unwrap_or_default()
            } else {
                String::new()
            },
        });
    }
    entries.sort_by_key(|entry| {
        (
            !matches!(entry.kind, StorageEntryKind::Directory),
            entry.name.to_lowercase(),
            entry.name.clone(),
        )
    });
    Ok((entries, false))
}
#[derive(Serialize)]
pub(crate) struct TreeEntry {
    pub relative: PathBuf,
    pub signature: String,
    pub identity: String,
    pub directory: bool,
    #[serde(skip)]
    pub size: u64,
}
#[derive(Serialize)]
struct Ancestor {
    path: PathBuf,
    identity: String,
}
pub(crate) struct Snapshot {
    pub entries: Vec<TreeEntry>,
    ancestors: Vec<Ancestor>,
    pub revision: String,
    pub files: u32,
    pub directories: u32,
    pub bytes: f64,
}
pub(crate) fn tree(root: &Path, relative: &Path, flag: &AtomicBool) -> Result<Snapshot> {
    fn walk(
        root: &Path,
        path: &Path,
        depth: usize,
        snapshot: &mut Snapshot,
        flag: &AtomicBool,
    ) -> Result<()> {
        cancel(flag)?;
        if depth > 32 || snapshot.entries.len() >= MAX_ENTRIES {
            return Err(failure("storage_limit"));
        }
        let meta = fs::symlink_metadata(path)?;
        let revision = signature(path)?;
        let relative = path
            .strip_prefix(root)
            .map_err(|_| failure("storage_path"))?
            .to_path_buf();
        snapshot.entries.push(TreeEntry {
            relative,
            signature: revision,
            identity: root_identity(path)?,
            directory: meta.is_dir(),
            size: meta.len(),
        });
        if meta.is_dir() {
            snapshot.directories += 1;
            let mut children = Vec::new();
            for entry in fs::read_dir(path)? {
                cancel(flag)?;
                if children.len() >= MAX_ENTRIES {
                    return Err(failure("storage_limit"));
                }
                children.push(entry?.path());
            }
            children.sort();
            for child in children {
                walk(root, &child, depth + 1, snapshot, flag)?;
            }
        } else {
            snapshot.files += 1;
            snapshot.bytes += meta.len() as f64;
        }
        Ok(())
    }
    let mut result = Snapshot {
        entries: Vec::new(),
        ancestors: Vec::new(),
        revision: String::new(),
        files: 0,
        directories: 0,
        bytes: 0.0,
    };
    let target = existing(root, relative)?;
    let mut current = root.to_path_buf();
    result.ancestors.push(Ancestor {
        path: current.clone(),
        identity: root_identity(&current)?,
    });
    for part in relative.components() {
        cancel(flag)?;
        current.push(part);
        result.ancestors.push(Ancestor {
            path: current.clone(),
            identity: root_identity(&current)?,
        });
    }
    walk(&target, &target, 0, &mut result, flag)?;
    result.revision = digest(&(&result.ancestors, &result.entries))?;
    Ok(result)
}
/// Remove only reviewed entries, in reverse tree order. Identity checks also
/// cover directories whose metadata changes legitimately as children disappear.
/// A newly added file makes remove_dir fail and is never recursively deleted.
pub(crate) fn remove_reviewed(
    root: &Path,
    relative: &Path,
    snapshot: &Snapshot,
    flag: &AtomicBool,
    mut progress: impl FnMut(usize) -> Result<()>,
) -> Result<()> {
    let identities: HashMap<_, _> = snapshot
        .entries
        .iter()
        .map(|entry| (&entry.relative, entry.identity.as_str()))
        .collect();
    for (index, entry) in snapshot.entries.iter().rev().enumerate() {
        cancel(flag)?;
        for ancestor in &snapshot.ancestors {
            if root_identity(&ancestor.path).map_err(|_| failure("storage_changed"))?
                != ancestor.identity
            {
                return Err(failure("storage_changed"));
            }
        }
        let mut ancestor = PathBuf::new();
        for part in entry.relative.components() {
            ancestor.push(part);
            let identity = identities
                .get(&ancestor)
                .ok_or_else(|| failure("storage_changed"))?;
            if root_identity(&root.join(relative).join(&ancestor))
                .map_err(|_| failure("storage_changed"))?
                != *identity
            {
                return Err(failure("storage_changed"));
            }
        }
        let path = existing(root, &relative.join(&entry.relative))?;
        if root_identity(&path)? != entry.identity
            || !entry.directory && signature(&path)? != entry.signature
        {
            return Err(failure("storage_changed"));
        }
        cancel(flag)?;
        if entry.directory {
            fs::remove_dir(path)?;
        } else {
            fs::remove_file(path)?;
        }
        progress(index + 1)?;
    }
    Ok(())
}
pub(super) fn rename_noreplace(source: &Path, destination: &Path) -> Result<()> {
    #[cfg(windows)]
    let result = {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::MoveFileExW;
        let source: Vec<u16> = source.as_os_str().encode_wide().chain(Some(0)).collect();
        let destination: Vec<u16> = destination
            .as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect();
        // std::fs::rename uses REPLACE_EXISTING on Windows. Zero flags are
        // intentional: the kernel must reject a concurrently created target.
        if unsafe { MoveFileExW(source.as_ptr(), destination.as_ptr(), 0) } != 0 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    };
    #[cfg(unix)]
    let result = {
        use std::os::unix::ffi::OsStrExt;
        let source = std::ffi::CString::new(source.as_os_str().as_bytes())
            .map_err(|_| failure("storage_path"))?;
        let destination = std::ffi::CString::new(destination.as_os_str().as_bytes())
            .map_err(|_| failure("storage_path"))?;
        #[cfg(target_os = "linux")]
        // SAFETY: Both paths are live NUL-terminated strings. The kernel call
        // provides atomic no-replace semantics on glibc and musl.
        let code = unsafe {
            libc::syscall(
                libc::SYS_renameat2,
                libc::AT_FDCWD,
                source.as_ptr(),
                libc::AT_FDCWD,
                destination.as_ptr(),
                libc::RENAME_NOREPLACE,
            )
        };
        #[cfg(target_os = "macos")]
        let code =
            unsafe { libc::renamex_np(source.as_ptr(), destination.as_ptr(), libc::RENAME_EXCL) };
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        let code = -1;
        if code == 0 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    };
    result.map_err(|error| match error.kind() {
        std::io::ErrorKind::AlreadyExists => failure("storage_exists"),
        std::io::ErrorKind::CrossesDevices => crate::AppError::new(
            "storage_cross_device",
            "The source and destination are on different filesystems.",
        ),
        _ => error.into(),
    })
}

#[cfg(test)]
#[path = "../../tests/unit/storage_browser/filesystem.rs"]
mod tests;
