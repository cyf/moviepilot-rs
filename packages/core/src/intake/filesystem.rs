use super::*;
use crate::library::{checked_directory, checked_file, path_key, root_identity, trusted_root};
use sha2::{Digest, Sha256};
use std::{fs, path::PathBuf};

pub(super) fn overlaps(a: &Path, b: &Path) -> bool {
    let a = path_key(a);
    let b = path_key(b);
    a == b || a.starts_with(&(b.clone() + "/")) || b.starts_with(&(a + "/"))
}
pub(super) fn roots(source: &SavedSource) -> Result<(PathBuf, PathBuf)> {
    let (input, input_id) =
        trusted_root(&source.source.source_path).map_err(|_| failure("intake_root_changed"))?;
    let (output, output_id) = trusted_root(&source.source.destination_path)
        .map_err(|_| failure("intake_root_changed"))?;
    if input_id != source.source_identity
        || output_id != source.destination_identity
        || overlaps(&input, &output)
    {
        return Err(failure("intake_root_changed"));
    }
    Ok((input, output))
}
pub(super) fn version(root: &Path, path: &Path) -> Result<String> {
    checked_file(root, path)?;
    Ok(hex::encode(Sha256::digest(format!(
        "{}:{}",
        root_identity(path)?,
        crate::service::source_signature(path)?
    ))))
}

pub(super) fn observation(root: &Path, path: &Path, flag: &AtomicBool) -> Result<(String, f64)> {
    if !fs::symlink_metadata(path)?.is_dir() {
        return Ok((version(root, path)?, fs::metadata(path)?.len() as f64));
    }
    checked_directory(root, path)?;
    let mut fingerprint = Sha256::new();
    fingerprint.update(root_identity(path)?.as_bytes());
    let mut size = 0u64;
    for file in crate::organize::bluray_files(path)? {
        cancel(flag)?;
        if crate::organize::exclusions::temporary_download(&file) {
            return Err(failure("intake_source_changed"));
        }
        let relative = file
            .strip_prefix(path)
            .map_err(|_| failure("intake_source_changed"))?;
        let file_version = version(root, &file)?;
        fingerprint.update(serde_json::to_vec(&(relative, file_version))?);
        size = size.saturating_add(fs::metadata(&file)?.len());
    }
    Ok((hex::encode(fingerprint.finalize()), size as f64))
}

pub(super) fn check_entry(source: &SavedSource, record: &SavedEntry) -> Result<(PathBuf, PathBuf)> {
    check_entry_with_member(source, record, None)
}

pub(super) fn check_entry_with_member(
    source: &SavedSource,
    record: &SavedEntry,
    member: Option<&Path>,
) -> Result<(PathBuf, PathBuf)> {
    let roots = roots(source)?;
    if source.source.revision != record.entry.source_revision
        || source.source_identity != record.source_identity
        || source.destination_identity != record.destination_identity
    {
        return Err(failure("intake_changed"));
    }
    let path = Path::new(&record.entry.path);
    if let Some(member) = member.filter(|_| path.is_dir()) {
        checked_directory(&roots.0, path)?;
        if !member.starts_with(path) {
            return Err(failure("intake_source_changed"));
        }
    } else if observation(&roots.0, path, &AtomicBool::new(false))?.0 != record.entry.version {
        return Err(failure("intake_source_changed"));
    }
    Ok(roots)
}
fn ignored(path: &Path, metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & (0x2 | 0x4) != 0 {
            return true;
        }
    }
    #[cfg(not(windows))]
    let _ = metadata;
    let name = path
        .file_name()
        .and_then(|v| v.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    crate::organize::exclusions::ignored_name(std::ffi::OsStr::new(&name))
        || name.starts_with('$')
        || name == "system volume information"
        || crate::organize::exclusions::temporary_download(path)
}
pub(super) fn enumerate(root: &Path, flag: &AtomicBool) -> Result<Vec<PathBuf>> {
    fn walk(
        root: &Path,
        path: &Path,
        depth: usize,
        visited: &mut usize,
        files: &mut Vec<PathBuf>,
        flag: &AtomicBool,
    ) -> Result<()> {
        cancel(flag)?;
        *visited += 1;
        if depth > 20 || *visited > 100_000 || files.len() >= 10_000 {
            return Err(failure("intake_limit"));
        }
        let metadata = fs::symlink_metadata(path)?;
        if crate::library::is_link(&metadata) || (path != root && ignored(path, &metadata)) {
            return Ok(());
        }
        if metadata.is_dir() {
            for entry in fs::read_dir(path)? {
                walk(root, &entry?.path(), depth + 1, visited, files, flag)?;
            }
        } else if metadata.is_file() && crate::library::supported(path) {
            checked_file(root, path)?;
            files.push(path.to_path_buf());
        }
        Ok(())
    }
    let mut files = Vec::new();
    let mut visited = 0;
    walk(root, root, 0, &mut visited, &mut files, flag)?;
    for file in &mut files {
        if let Some(disc) = crate::organize::bluray_root(file).filter(|disc| disc.starts_with(root))
        {
            *file = disc.to_path_buf();
        }
    }
    files.sort();
    files.dedup();
    Ok(files)
}
