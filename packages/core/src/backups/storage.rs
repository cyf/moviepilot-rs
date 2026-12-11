//! Consistent Fjall snapshots published into the profile's managed backup directory.
use super::*;
use crate::{
    db::{keys, CURRENT_SCHEMA_VERSION},
    library::is_link,
};
use fjall::{Database as FjallDb, KeyspaceCreateOptions, PersistMode, Readable};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use zip::{write::SimpleFileOptions, CompressionMethod, ZipArchive, ZipWriter};

const ARTIFACT_SUFFIX: &str = ".mpbak";

pub(super) fn directory(root: &Path, custom: Option<&str>) -> Result<PathBuf> {
    let custom = custom.filter(|value| !value.trim().is_empty());
    let path = custom
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("backups"));
    if !path.is_absolute() {
        return Err(error("backup_directory"));
    }
    match fs::symlink_metadata(&path) {
        Ok(meta) if !meta.is_dir() || is_link(&meta) => return Err(error("backup_directory")),
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if custom.is_some() {
                fs::create_dir_all(&path).map_err(|_| error("backup_directory"))?;
            } else {
                let builder = fs::DirBuilder::new();
                #[cfg(unix)]
                let builder = {
                    use std::os::unix::fs::DirBuilderExt;
                    let mut builder = builder;
                    builder.mode(0o700);
                    builder
                };
                match builder.create(&path) {
                    Ok(()) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                    Err(_) => return Err(error("backup_directory")),
                }
            }
            let meta = fs::symlink_metadata(&path).map_err(|_| error("backup_directory"))?;
            if !meta.is_dir() || is_link(&meta) {
                return Err(error("backup_directory"));
            }
        }
        Err(_) => return Err(error("backup_directory")),
    }
    let canonical = path.canonicalize().map_err(|_| error("backup_directory"))?;
    if custom.is_none()
        && canonical.parent()
            != Some(
                root.canonicalize()
                    .map_err(|_| error("backup_directory"))?
                    .as_path(),
            )
    {
        return Err(error("backup_directory"));
    }
    if tempfile::Builder::new()
        .prefix(".moviepilot-backup-check-")
        .tempfile_in(&canonical)
        .is_err()
    {
        return Err(error("backup_directory"));
    }
    Ok(canonical)
}

pub(super) fn parse_name(name: &str) -> Result<(BackupTrigger, DateTime<Utc>)> {
    let body = name
        .strip_prefix("moviepilot-desktop-")
        .and_then(|v| v.strip_suffix(ARTIFACT_SUFFIX))
        .ok_or_else(|| error("backup_name"))?;
    let (trigger, body) = body.split_once('-').ok_or_else(|| error("backup_name"))?;
    let trigger = match trigger {
        "manual" => BackupTrigger::Manual,
        "scheduled" => BackupTrigger::Scheduled,
        "upgrade" => BackupTrigger::Upgrade,
        _ => return Err(error("backup_name")),
    };
    let (date, key) = body.split_once('-').ok_or_else(|| error("backup_name"))?;
    if date.len() != 19
        || uuid::Uuid::parse_str(key)
            .ok()
            .is_none_or(|v| v.to_string() != key)
    {
        return Err(error("backup_name"));
    }
    let at = chrono::NaiveDateTime::parse_from_str(date, "%Y%m%dT%H%M%S%3fZ")
        .map_err(|_| error("backup_name"))?
        .and_utc();
    Ok((trigger, at))
}

fn artifact(path: &Path, name: &str) -> Result<DatabaseBackup> {
    let (trigger, at) = parse_name(name)?;
    let meta = fs::symlink_metadata(path).map_err(|e| {
        error(if e.kind() == std::io::ErrorKind::NotFound {
            "backup_missing"
        } else {
            "backup_file"
        })
    })?;
    if !meta.is_file() || is_link(&meta) {
        return Err(error("backup_file"));
    }
    Ok(DatabaseBackup {
        name: name.into(),
        created_at: at.to_rfc3339(),
        size: meta.len(),
        trigger,
    })
}

pub(super) fn resolve(root: &Path, name: &str) -> Result<PathBuf> {
    resolve_at(root, None, name)
}

pub(super) fn resolve_at(root: &Path, custom: Option<&str>, name: &str) -> Result<PathBuf> {
    parse_name(name)?;
    let path = directory(root, custom)?.join(name);
    artifact(&path, name)?;
    Ok(path)
}

pub(super) fn list(root: &Path) -> Result<Vec<DatabaseBackup>> {
    list_at(root, None)
}

pub(super) fn list_at(root: &Path, custom: Option<&str>) -> Result<Vec<DatabaseBackup>> {
    let mut items = Vec::new();
    let dir = directory(root, custom)?;
    for (visited, entry) in fs::read_dir(dir)
        .map_err(|_| error("backup_directory"))?
        .enumerate()
    {
        if visited >= 20_000 {
            return Err(error("backup_limit"));
        }
        let entry = entry.map_err(|_| error("backup_directory"))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if parse_name(&name).is_err() {
            continue;
        }
        match artifact(&entry.path(), &name) {
            Ok(item) => items.push(item),
            Err(e) if e.code == "backup_missing" || e.code == "backup_file" => continue,
            Err(e) => return Err(e),
        }
        if items.len() > 10_000 {
            return Err(error("backup_limit"));
        }
    }
    items.sort_by(|a, b| (&b.created_at, &b.name).cmp(&(&a.created_at, &a.name)));
    Ok(items)
}

fn checkpoint(cancelled: &AtomicBool, deadline: Instant) -> Result<()> {
    if cancelled.load(Ordering::Relaxed) {
        return Err(error("cancelled"));
    }
    if Instant::now() >= deadline {
        return Err(error("backup_timeout"));
    }
    Ok(())
}

fn clone_database(
    source: &crate::db::Database,
    dest: &Path,
    cancelled: &AtomicBool,
    deadline: Instant,
) -> Result<()> {
    if dest.exists() {
        fs::remove_dir_all(dest).map_err(|_| error("backup_file"))?;
    }
    fs::create_dir_all(dest).map_err(|_| error("backup_file"))?;
    let backup = FjallDb::builder(dest)
        .open()
        .map_err(|_| error("backup_failed"))?;
    let snap = source.read_tx();
    let names = source.fjall().list_keyspace_names();
    for name in names {
        checkpoint(cancelled, deadline)?;
        let name = name.to_string();
        let src_space = source
            .fjall()
            .keyspace(&name, KeyspaceCreateOptions::default)
            .map_err(|_| error("backup_failed"))?;
        let dst_space = backup
            .keyspace(&name, KeyspaceCreateOptions::default)
            .map_err(|_| error("backup_failed"))?;
        let mut batch = backup.batch();
        let mut pending = 0usize;
        for item in snap.iter(&src_space) {
            checkpoint(cancelled, deadline)?;
            let (key, value) = item.into_inner().map_err(|_| error("backup_failed"))?;
            batch.insert(&dst_space, key, value);
            pending += 1;
            if pending >= 256 {
                batch.commit().map_err(|_| error("backup_failed"))?;
                batch = backup.batch();
                pending = 0;
            }
        }
        if pending > 0 {
            batch.commit().map_err(|_| error("backup_failed"))?;
        }
    }
    backup
        .persist(PersistMode::SyncAll)
        .map_err(|_| error("backup_failed"))?;
    drop(backup);
    Ok(())
}

fn zip_directory(src: &Path, dest: &Path) -> Result<()> {
    let file = fs::File::create(dest).map_err(|_| error("backup_file"))?;
    let mut zip = ZipWriter::new(file);
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let mut stack = vec![src.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir).map_err(|_| error("backup_file"))? {
            let entry = entry.map_err(|_| error("backup_file"))?;
            let path = entry.path();
            let name = path
                .strip_prefix(src)
                .map_err(|_| error("backup_file"))?
                .to_string_lossy()
                .replace('\\', "/");
            if path.is_dir() {
                zip.add_directory(format!("{name}/"), options)
                    .map_err(|_| error("backup_file"))?;
                stack.push(path);
            } else {
                zip.start_file(&name, options)
                    .map_err(|_| error("backup_file"))?;
                let mut input = fs::File::open(&path).map_err(|_| error("backup_file"))?;
                let mut buf = Vec::new();
                input
                    .read_to_end(&mut buf)
                    .map_err(|_| error("backup_file"))?;
                zip.write_all(&buf).map_err(|_| error("backup_file"))?;
            }
        }
    }
    zip.finish().map_err(|_| error("backup_file"))?;
    Ok(())
}

pub(super) fn unzip_archive(archive: &Path, dest: &Path) -> Result<()> {
    if dest.exists() {
        fs::remove_dir_all(dest).map_err(|_| error("backup_file"))?;
    }
    fs::create_dir_all(dest).map_err(|_| error("backup_file"))?;
    let file = fs::File::open(archive).map_err(|_| error("backup_file"))?;
    let mut zip = ZipArchive::new(file).map_err(|_| error("backup_invalid"))?;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|_| error("backup_invalid"))?;
        let name = entry
            .enclosed_name()
            .ok_or_else(|| error("backup_invalid"))?
            .to_path_buf();
        let out = dest.join(&name);
        if entry.is_dir() {
            fs::create_dir_all(&out).map_err(|_| error("backup_file"))?;
        } else {
            if let Some(parent) = out.parent() {
                fs::create_dir_all(parent).map_err(|_| error("backup_file"))?;
            }
            let mut outfile = fs::File::create(&out).map_err(|_| error("backup_file"))?;
            std::io::copy(&mut entry, &mut outfile).map_err(|_| error("backup_file"))?;
        }
    }
    Ok(())
}

pub(super) fn verify_path(
    path: &Path,
    cancelled: Arc<AtomicBool>,
    deadline: Instant,
) -> Result<BackupVerification> {
    checkpoint(&cancelled, deadline)?;
    let invalid = || BackupVerification {
        valid: false,
        method: "fjall_schema_check".into(),
        schema_version: None,
    };
    let temp = tempfile::Builder::new()
        .prefix(".verify-")
        .tempdir()
        .map_err(|_| error("backup_file"))?;
    let db_dir = temp.path().join("db");
    if unzip_archive(path, &db_dir).is_err() {
        return Ok(invalid());
    }
    checkpoint(&cancelled, deadline)?;
    let Ok(db) = FjallDb::builder(&db_dir).open() else {
        return Ok(invalid());
    };
    let Ok(meta) = db.keyspace("meta", KeyspaceCreateOptions::default) else {
        return Ok(invalid());
    };
    let version = match meta.get(keys::meta_schema()) {
        Ok(Some(bytes)) => std::str::from_utf8(&bytes)
            .ok()
            .and_then(|s| s.parse::<u32>().ok()),
        _ => None,
    };
    let valid = version.is_some_and(|v| v > 0 && v <= CURRENT_SCHEMA_VERSION)
        && db.keyspace_exists("claims")
        && db.keyspace_exists("events");
    drop(db);
    checkpoint(&cancelled, deadline)?;
    Ok(BackupVerification {
        valid,
        method: "fjall_schema_check".into(),
        schema_version: version,
    })
}

pub(super) fn verify(
    root: &Path,
    name: &str,
    cancelled: Arc<AtomicBool>,
) -> Result<BackupVerification> {
    verify_at(root, None, name, cancelled)
}

pub(super) fn verify_at(
    root: &Path,
    custom: Option<&str>,
    name: &str,
    cancelled: Arc<AtomicBool>,
) -> Result<BackupVerification> {
    verify_path(
        &resolve_at(root, custom, name)?,
        cancelled,
        Instant::now() + Duration::from_secs(90),
    )
}

pub(super) fn delete_at(root: &Path, custom: Option<&str>, name: &str) -> Result<()> {
    fs::remove_file(resolve_at(root, custom, name)?).map_err(|_| error("backup_file"))?;
    Ok(())
}

fn prune(
    root: &Path,
    custom: Option<&str>,
    policy: &BackupPolicy,
    keep: &str,
    at: DateTime<Utc>,
) -> (u32, Option<String>) {
    let items = match list_at(root, custom) {
        Ok(items) => items,
        Err(_) => return (0, Some("backup_retention".into())),
    };
    let mut removed = 0;
    let mut retained = 1;
    for item in items {
        if item.name == keep {
            continue;
        }
        let expired = policy.retention_days > 0
            && DateTime::parse_from_rfc3339(&item.created_at).is_ok_and(|created| {
                created < at - chrono::Duration::days(policy.retention_days.into())
            });
        if expired || policy.max_count > 0 && retained >= policy.max_count {
            if delete_at(root, custom, &item.name).is_err() {
                return (removed, Some("backup_retention".into()));
            }
            removed += 1;
        } else {
            retained += 1;
        }
    }
    (removed, None)
}

#[cfg(test)]
#[path = "../../tests/unit/backups/storage/support.rs"]
mod test_api;
#[cfg(test)]
pub(super) use test_api::create;

pub(super) fn create_at(
    source: &crate::db::Database,
    root: &Path,
    custom: Option<&str>,
    policy: &BackupPolicy,
    trigger: BackupTrigger,
    at: DateTime<Utc>,
    cancelled: Arc<AtomicBool>,
) -> Result<BackupOutcome> {
    let deadline = Instant::now() + Duration::from_secs(90);
    checkpoint(&cancelled, deadline)?;
    let dir = directory(root, custom)?;
    let staging = tempfile::Builder::new()
        .prefix(".backup-db-")
        .tempdir_in(&dir)
        .map_err(|_| error("backup_file"))?;
    clone_database(source, staging.path(), &cancelled, deadline)?;
    let archive = tempfile::Builder::new()
        .prefix(".backup-")
        .suffix(ARTIFACT_SUFFIX)
        .tempfile_in(&dir)
        .map_err(|_| error("backup_file"))?;
    zip_directory(staging.path(), archive.path())?;
    drop(staging);
    if !verify_path(archive.path(), cancelled.clone(), deadline)?.valid {
        return Err(error("backup_invalid"));
    }
    checkpoint(&cancelled, deadline)?;
    archive
        .as_file()
        .sync_all()
        .map_err(|_| error("backup_file"))?;
    let kind = match trigger {
        BackupTrigger::Manual => "manual",
        BackupTrigger::Scheduled => "scheduled",
        BackupTrigger::Upgrade => "upgrade",
    };
    let name = format!(
        "moviepilot-desktop-{kind}-{}-{}{ARTIFACT_SUFFIX}",
        at.format("%Y%m%dT%H%M%S%3fZ"),
        id()
    );
    checkpoint(&cancelled, deadline)?;
    archive
        .persist_noclobber(dir.join(&name))
        .map_err(|_| error("backup_file"))?;
    #[cfg(unix)]
    fs::File::open(&dir)
        .and_then(|directory| directory.sync_all())
        .map_err(|_| error("backup_file"))?;
    let published = artifact(&resolve_at(root, custom, &name)?, &name)?;
    let (pruned, retention_error) = prune(root, custom, policy, &name, at);
    Ok(BackupOutcome {
        artifact: published,
        pruned,
        retention_error,
    })
}

#[cfg(test)]
#[path = "../../tests/unit/backups/storage.rs"]
mod tests;
