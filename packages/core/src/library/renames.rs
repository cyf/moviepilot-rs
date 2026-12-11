use super::{check_cancel, checked_file, path_key, LibraryAvailability, LibraryFile, LibraryItem};
use crate::{service::source_signature, storage_browser::filesystem::signature, Result};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::Path,
    sync::atomic::AtomicBool,
};

pub(crate) type FileRevisions = HashMap<String, (String, String)>;

pub(super) fn matches_revision(revisions: &FileRevisions, item_id: &str, path: &Path) -> bool {
    revisions
        .get(item_id)
        .filter(|(key, _)| key == &path_key(path))
        .is_none_or(|(_, previous)| signature(path).is_ok_and(|current| &current == previous))
}

pub(super) fn reconcile(
    files: &HashMap<String, LibraryFile>,
    items: &mut [LibraryItem],
    revisions: &FileRevisions,
    root: &Path,
    cancelled: &AtomicBool,
) -> Result<HashSet<String>> {
    let prefix = format!("{}/", path_key(root));
    let mut claimed = HashMap::new();
    let mut missing = HashMap::new();
    for (index, item) in items.iter().enumerate() {
        check_cancel(cancelled)?;
        let key = path_key(Path::new(&item.path));
        *claimed.entry(key.clone()).or_insert(0) += 1;
        if item.location.is_some() || !key.starts_with(&prefix) || files.contains_key(&key) {
            continue;
        }
        let Some((path, revision)) = revisions.get(&item.id) else {
            continue;
        };
        if path == &key
            && fs::symlink_metadata(&item.path)
                .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
        {
            missing
                .entry(revision.as_str())
                .and_modify(|entry| *entry = None)
                .or_insert(Some((key, index)));
        }
    }

    let mut moved = HashSet::new();
    if missing.is_empty() {
        return Ok(moved);
    }
    let mut matches = HashMap::new();
    for (key, file) in files {
        check_cancel(cancelled)?;
        let path = Path::new(&file.path);
        let Ok(revision) = signature(path) else {
            continue;
        };
        if missing.contains_key(revision.as_str()) {
            matches
                .entry(revision)
                .and_modify(|entry| *entry = None)
                .or_insert_with(|| (!claimed.contains_key(key)).then_some(file));
        }
    }
    for (revision, file) in matches {
        check_cancel(cancelled)?;
        let (Some(file), Some((old_key, index))) =
            (file, missing.remove(revision.as_str()).flatten())
        else {
            continue;
        };
        if claimed.get(&old_key) != Some(&1)
            || !fs::symlink_metadata(&items[index].path)
                .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
        {
            continue;
        }
        let path = Path::new(&file.path);
        if checked_file(root, path).is_ok_and(|path| {
            signature(&path).is_ok_and(|current| current == revision)
                && source_signature(&path).is_ok_and(|current| current == file.signature)
        }) {
            items[index].path = file.path.clone();
            moved.insert(old_key);
        }
    }
    Ok(moved)
}

pub(super) fn capture(
    files: &[LibraryFile],
    items: &[LibraryItem],
    mut previous: FileRevisions,
    root: &Path,
    cancelled: &AtomicBool,
) -> Result<FileRevisions> {
    let prefix = format!("{}/", path_key(root));
    let present: HashMap<_, _> = files
        .iter()
        .filter(|file| file.availability == LibraryAvailability::Present)
        .filter_map(|file| Some((file.library_item_id.as_deref()?, file)))
        .collect();
    let mut revisions = HashMap::new();
    for item in items.iter().filter(|item| item.location.is_none()) {
        check_cancel(cancelled)?;
        let path = Path::new(&item.path);
        let key = path_key(path);
        if !key.starts_with(&prefix) {
            continue;
        }
        if let Some(file) = present.get(item.id.as_str()) {
            let Ok(path) = checked_file(root, Path::new(&file.path)) else {
                continue;
            };
            let Ok(revision) = signature(&path) else {
                continue;
            };
            if source_signature(&path).is_ok_and(|current| current == file.signature) {
                revisions.insert(item.id.clone(), (key, revision));
            }
        } else {
            if let Some(revision) = previous.remove(&item.id).filter(|(old, _)| old == &key) {
                revisions.insert(item.id.clone(), revision);
            }
        }
    }
    Ok(revisions)
}
