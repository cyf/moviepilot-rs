use super::super::{storage, BackupVerification};
use super::{error, DatabaseFiles, FileDigest};
use crate::{library::is_link, AppError, Result};
use serde::{de::DeserializeOwned, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{atomic::AtomicBool, Arc},
    time::{Duration, Instant},
};

pub(super) const DB_NAME: &str = "moviepilot.db";
pub(super) const BEFORE_NAME: &str = "before.db";

pub(super) fn deadline() -> Instant {
    Instant::now() + Duration::from_secs(90)
}
pub(super) fn check(at: Instant) -> Result<()> {
    if Instant::now() >= at {
        return Err(AppError::new("backup_timeout", "The offline operation exceeded its time limit. Inspect recovery status before trying again."));
    }
    Ok(())
}
pub(super) fn plain_file(path: &Path) -> Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() && !is_link(&meta) => Ok(Some(meta)),
        Ok(_) => Err(error("restore_files")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(error("restore_files")),
    }
}
pub(super) fn plain_dir(path: &Path) -> Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() && !is_link(&meta) => Ok(Some(meta)),
        Ok(_) => Err(error("restore_files")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(error("restore_files")),
    }
}
pub(super) fn directory(parent: &Path, name: &str, create: bool) -> Result<PathBuf> {
    let path = parent.join(name);
    if create && !path.try_exists().map_err(|_| error("restore_files"))? {
        let builder = fs::DirBuilder::new();
        #[cfg(unix)]
        let builder = {
            use std::os::unix::fs::DirBuilderExt;
            let mut builder = builder;
            builder.mode(0o700);
            builder
        };
        builder.create(&path).map_err(|_| error("restore_files"))?;
    }
    let meta = fs::symlink_metadata(&path).map_err(|_| error("restore_files"))?;
    if !meta.is_dir()
        || is_link(&meta)
        || path
            .canonicalize()
            .map_err(|_| error("restore_files"))?
            .parent()
            != Some(parent)
    {
        return Err(error("restore_files"));
    }
    Ok(path)
}
pub(super) fn sync_directory(path: &Path) -> Result<()> {
    #[cfg(unix)]
    File::open(path)
        .and_then(|file| file.sync_all())
        .map_err(|_| error("restore_files"))?;
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}
pub(super) fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let meta = plain_file(path)?.ok_or_else(|| error("restore_review"))?;
    if meta.len() > 262_144 {
        return Err(error("restore_review"));
    }
    let mut bytes = Vec::new();
    File::open(path)
        .map_err(|_| error("restore_files"))?
        .take(262_145)
        .read_to_end(&mut bytes)
        .map_err(|_| error("restore_files"))?;
    if bytes.len() > 262_144 {
        return Err(error("restore_review"));
    }
    serde_json::from_slice(&bytes).map_err(|_| error("restore_review"))
}
pub(super) fn write_json(path: &Path, value: &impl Serialize) -> Result<()> {
    let parent = path.parent().ok_or_else(|| error("restore_files"))?;
    plain_file(path)?;
    let mut temp = tempfile::NamedTempFile::new_in(parent).map_err(|_| error("restore_files"))?;
    serde_json::to_writer_pretty(&mut temp, value).map_err(|_| error("restore_files"))?;
    temp.as_file()
        .sync_all()
        .map_err(|_| error("restore_files"))?;
    temp.persist(path).map_err(|_| error("restore_files"))?;
    sync_directory(parent)
}
pub(super) fn valid_id(id: &str) -> Result<()> {
    if uuid::Uuid::parse_str(id)
        .ok()
        .is_none_or(|uuid| uuid.to_string() != id)
    {
        return Err(error("restore_review"));
    }
    Ok(())
}
pub(super) fn digest(path: &Path, at: Instant) -> Result<Option<FileDigest>> {
    let Some(_) = plain_file(path)? else {
        return Ok(None);
    };
    let mut file = File::open(path).map_err(|_| error("restore_files"))?;
    let mut hash = Sha256::new();
    let mut size = 0;
    let mut buffer = [0u8; 65536];
    loop {
        check(at)?;
        let count = file.read(&mut buffer).map_err(|_| error("restore_files"))?;
        if count == 0 {
            break;
        }
        hash.update(&buffer[..count]);
        size += count as u64;
    }
    Ok(Some(FileDigest {
        size,
        sha256: hex::encode(hash.finalize()),
    }))
}

pub(super) fn digest_tree(path: &Path, at: Instant) -> Result<Option<FileDigest>> {
    let Some(_) = plain_dir(path)? else {
        return Ok(None);
    };
    let mut entries = Vec::new();
    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        check(at)?;
        for entry in fs::read_dir(&dir).map_err(|_| error("restore_files"))? {
            let entry = entry.map_err(|_| error("restore_files"))?;
            let child = entry.path();
            if child.is_dir() {
                stack.push(child);
            } else {
                entries.push(child);
            }
        }
    }
    entries.sort();
    let mut hash = Sha256::new();
    let mut size = 0u64;
    for file in entries {
        check(at)?;
        let rel = file
            .strip_prefix(path)
            .map_err(|_| error("restore_files"))?
            .to_string_lossy();
        hash.update(rel.as_bytes());
        hash.update([0]);
        let mut handle = File::open(&file).map_err(|_| error("restore_files"))?;
        let mut buffer = [0u8; 65536];
        loop {
            let count = handle
                .read(&mut buffer)
                .map_err(|_| error("restore_files"))?;
            if count == 0 {
                break;
            }
            hash.update(&buffer[..count]);
            size += count as u64;
        }
    }
    Ok(Some(FileDigest {
        size,
        sha256: hex::encode(hash.finalize()),
    }))
}

pub(super) fn fingerprints(root: &Path, at: Instant) -> Result<DatabaseFiles> {
    Ok(DatabaseFiles {
        database: digest_tree(&root.join(DB_NAME), at)?,
        wal: None,
        shm: None,
        journal: None,
    })
}

pub(super) fn copy_bytes(source: &Path, dest: &mut File, at: Instant) -> Result<()> {
    plain_file(source)?.ok_or_else(|| error("restore_files"))?;
    let mut source = File::open(source).map_err(|_| error("restore_files"))?;
    let mut buffer = [0u8; 65536];
    loop {
        check(at)?;
        let count = source
            .read(&mut buffer)
            .map_err(|_| error("restore_files"))?;
        if count == 0 {
            break;
        }
        dest.write_all(&buffer[..count])
            .map_err(|_| error("restore_files"))?;
    }
    dest.sync_all().map_err(|_| error("restore_files"))
}

fn create_private_dir(path: &Path) -> Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path).map_err(|_| error("restore_files"))
}

pub(super) fn copy_tree(source: &Path, dest: &Path, at: Instant) -> Result<()> {
    plain_dir(source)?.ok_or_else(|| error("restore_files"))?;
    if dest.exists() {
        fs::remove_dir_all(dest).map_err(|_| error("restore_files"))?;
    }
    create_private_dir(dest)?;
    let mut stack = vec![source.to_path_buf()];
    while let Some(dir) = stack.pop() {
        check(at)?;
        for entry in fs::read_dir(&dir).map_err(|_| error("restore_files"))? {
            let entry = entry.map_err(|_| error("restore_files"))?;
            let path = entry.path();
            let relative = path
                .strip_prefix(source)
                .map_err(|_| error("restore_files"))?;
            let target = dest.join(relative);
            if path.is_dir() {
                create_private_dir(&target)?;
                stack.push(path);
            } else {
                if let Some(parent) = target.parent() {
                    create_private_dir(parent)?;
                }
                let mut options = OpenOptions::new();
                options.write(true).create_new(true);
                #[cfg(unix)]
                {
                    use std::os::unix::fs::OpenOptionsExt;
                    options.mode(0o600);
                }
                let mut out = options.open(&target).map_err(|_| error("restore_files"))?;
                copy_bytes(&path, &mut out, at)?;
            }
        }
    }
    sync_directory(dest)
}

pub(super) fn remove_tree(path: &Path) -> Result<()> {
    match plain_dir(path)? {
        Some(_) => fs::remove_dir_all(path).map_err(|_| error("restore_files")),
        None => Ok(()),
    }
}

pub(super) fn verify(path: &Path, at: Instant) -> Result<BackupVerification> {
    storage::verify_path(path, Arc::new(AtomicBool::new(false)), at)
}

pub(super) fn snapshot_path(root: &Path, name: &str) -> Result<PathBuf> {
    storage::resolve(root, name)
}
