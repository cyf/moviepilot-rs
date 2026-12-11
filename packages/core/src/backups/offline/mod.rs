//! Offline, reviewed Fjall database replacement. No engine, provider, scheduler or vault is opened here.
mod files;
#[cfg(test)]
#[path = "../../../tests/unit/backups/offline/mod.rs"]
mod tests;
use super::{storage, BackupPage, BackupVerification, DatabaseBackup};
use crate::{library::is_link, profile::Lease, AppError, Result};
use chrono::{DateTime, Utc};
use files::*;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{atomic::AtomicBool, Arc},
    time::Instant,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileDigest {
    pub size: u64,
    pub sha256: String,
}
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DatabaseFiles {
    pub database: Option<FileDigest>,
    pub wal: Option<FileDigest>,
    pub shm: Option<FileDigest>,
    pub journal: Option<FileDigest>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RestoreReview {
    pub format: u32,
    pub id: String,
    pub profile: String,
    pub artifact: DatabaseBackup,
    pub snapshot: FileDigest,
    pub schema_version: u32,
    pub current: DatabaseFiles,
    pub created_at: String,
    pub expires_at: String,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RestorePhase {
    Publishing,
    RollingBack,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RestoreAttempt {
    pub review: RestoreReview,
    pub phase: RestorePhase,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RestoreState {
    Restored,
    RolledBack,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RestoreResult {
    pub review_id: String,
    pub state: RestoreState,
    pub backup: String,
    pub preserved_directory: String,
    pub completed_at: String,
}
#[derive(Debug, Serialize, Deserialize)]
pub struct RestoreStatus {
    pub pending: Option<RestoreAttempt>,
    pub directory: String,
}
#[derive(Clone, Copy)]
pub enum RecoveryDecision {
    Finish,
    Rollback,
}

fn error(code: &str) -> AppError {
    let message = match code {
        "restore_confirmation" => "Confirm offline database replacement explicitly. Quit all app instances, including the tray, before proceeding.",
        "restore_profile" => "Choose an existing absolute application profile directory. Links and junctions are not supported for recovery directories or database files.",
        "restore_review" => "Choose a valid recovery review from this profile. Generate a new preview if the review has expired or its preparation failed.",
        "restore_changed" => "The snapshot or current database files changed after review. Nothing was replaced. Generate a new preview.",
        "restore_pending" => "A database restore is incomplete. Use recovery status, then explicitly finish a published replacement or roll back to its preserved files before opening the app.",
        "restore_files" => "Recovery files could not be accessed or synchronized safely. Inspect recovery status and preserve the recovery directory before trying again.",
        _ => "The recovery operation could not be completed. Inspect recovery status before trying again.",
    };
    AppError::new(code, message)
}

struct Profile {
    root: PathBuf,
    recovery: PathBuf,
    _lease: Lease,
}
impl Profile {
    fn open(root: &Path) -> Result<Self> {
        if !root.is_absolute() {
            return Err(error("restore_profile"));
        }
        let meta = fs::symlink_metadata(root).map_err(|_| error("restore_profile"))?;
        if !meta.is_dir() || is_link(&meta) {
            return Err(error("restore_profile"));
        }
        let root = root.canonicalize().map_err(|_| error("restore_profile"))?;
        let lease = Lease::exclusive(&root.join(DB_NAME))?;
        let recovery = directory(&root, "recovery", true)?;
        Ok(Self {
            root,
            recovery,
            _lease: lease,
        })
    }
    fn idle(&self) -> Result<()> {
        if plain_file(&self.recovery.join("pending.json"))?.is_some() {
            return Err(error("restore_pending"));
        }
        Ok(())
    }
    fn operation(&self, id: &str, create: bool) -> Result<PathBuf> {
        valid_id(id)?;
        directory(&self.recovery, id, create)
    }
    fn validate(&self, review: &RestoreReview) -> Result<()> {
        valid_id(&review.id)?;
        storage::parse_name(&review.artifact.name)?;
        if review.format != 1
            || review.profile != self.root.to_string_lossy()
            || review.schema_version == 0
        {
            return Err(error("restore_review"));
        }
        Ok(())
    }
    fn pending(&self) -> Result<RestoreAttempt> {
        let attempt: RestoreAttempt = read_json(&self.recovery.join("pending.json"))?;
        self.validate(&attempt.review)?;
        self.operation(&attempt.review.id, false)?;
        Ok(attempt)
    }
    fn finish(&self, attempt: &RestoreAttempt, state: RestoreState) -> Result<RestoreResult> {
        let operation = self.operation(&attempt.review.id, false)?;
        let result = RestoreResult {
            review_id: attempt.review.id.clone(),
            state,
            backup: attempt.review.artifact.name.clone(),
            preserved_directory: operation.to_string_lossy().into_owned(),
            completed_at: Utc::now().to_rfc3339(),
        };
        write_json(&operation.join("result.json"), &result)?;
        fs::remove_file(self.recovery.join("pending.json")).map_err(|_| error("restore_files"))?;
        sync_directory(&self.recovery)?;
        Ok(result)
    }
}

/// Every engine takes a shared profile lease before checking this marker or opening the database.
pub(crate) fn ensure_startup_ready(root: &Path) -> Result<()> {
    let recovery = root.join("recovery");
    match fs::symlink_metadata(&recovery) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Ok(meta) if meta.is_dir() && !is_link(&meta) => {}
        _ => return Err(error("restore_pending")),
    }
    match fs::symlink_metadata(recovery.join("pending.json")) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        _ => Err(error("restore_pending")),
    }
}
pub fn list(root: &Path, page: u32) -> Result<BackupPage> {
    if !(1..=500).contains(&page) {
        return Err(error("validation"));
    }
    let profile = Profile::open(root)?;
    let items = storage::list(&profile.root)?;
    Ok(BackupPage {
        page,
        total: items.len() as u32,
        items: items
            .into_iter()
            .skip(((page - 1) * 20) as usize)
            .take(20)
            .collect(),
    })
}
pub fn verify_backup(root: &Path, name: &str) -> Result<BackupVerification> {
    let profile = Profile::open(root)?;
    storage::verify(&profile.root, name, Arc::new(AtomicBool::new(false)))
}
pub fn status(root: &Path) -> Result<RestoreStatus> {
    let profile = Profile::open(root)?;
    let pending = if plain_file(&profile.recovery.join("pending.json"))?.is_some() {
        Some(profile.pending()?)
    } else {
        None
    };
    Ok(RestoreStatus {
        pending,
        directory: profile.recovery.to_string_lossy().into_owned(),
    })
}
pub fn preview(root: &Path, name: &str) -> Result<RestoreReview> {
    let profile = Profile::open(root)?;
    profile.idle()?;
    let at = deadline();
    let source = snapshot_path(&profile.root, name)?;
    let snapshot = digest(&source, at)?.ok_or_else(|| error("backup_missing"))?;
    let verified = verify(&source, at)?;
    if !verified.valid {
        return Err(error("backup_invalid"));
    }
    if digest(&source, at)?.as_ref() != Some(&snapshot) {
        return Err(error("restore_changed"));
    }
    let (trigger, created_at) = storage::parse_name(name)?;
    let now = Utc::now();
    let review = RestoreReview {
        format: 1,
        id: uuid::Uuid::new_v4().to_string(),
        profile: profile.root.to_string_lossy().into_owned(),
        artifact: DatabaseBackup {
            name: name.into(),
            created_at: created_at.to_rfc3339(),
            size: snapshot.size,
            trigger,
        },
        snapshot,
        schema_version: verified
            .schema_version
            .ok_or_else(|| error("backup_invalid"))?,
        current: fingerprints(&profile.root, at)?,
        created_at: now.to_rfc3339(),
        expires_at: (now + chrono::Duration::minutes(15)).to_rfc3339(),
    };
    let reviews = directory(&profile.recovery, "reviews", true)?;
    write_json(&reviews.join(format!("{}.json", review.id)), &review)?;
    Ok(review)
}
pub fn restore(root: &Path, review_id: &str, confirmed_offline: bool) -> Result<RestoreResult> {
    if !confirmed_offline {
        return Err(error("restore_confirmation"));
    }
    valid_id(review_id)?;
    let profile = Profile::open(root)?;
    profile.idle()?;
    let operation_path = profile.recovery.join(review_id);
    if fs::symlink_metadata(&operation_path).is_ok() {
        let operation = profile.operation(review_id, false)?;
        let result: RestoreResult = read_json(&operation.join("result.json"))?;
        if result.review_id != review_id {
            return Err(error("restore_review"));
        }
        return Ok(result);
    }
    let reviews = directory(&profile.recovery, "reviews", false)?;
    let review: RestoreReview = read_json(&reviews.join(format!("{review_id}.json")))?;
    profile.validate(&review)?;
    if review.id != review_id
        || DateTime::parse_from_rfc3339(&review.expires_at).map_err(|_| error("restore_review"))?
            <= Utc::now()
    {
        return Err(error("restore_review"));
    }
    let at = deadline();
    let source = snapshot_path(&profile.root, &review.artifact.name)?;
    if digest(&source, at)?.as_ref() != Some(&review.snapshot)
        || fingerprints(&profile.root, at)? != review.current
    {
        return Err(error("restore_changed"));
    }
    if !verify(&source, at)?.valid {
        return Err(error("backup_invalid"));
    }
    let operation = profile.operation(review_id, true)?;
    let mut staged_archive = tempfile::Builder::new()
        .prefix(".restore-")
        .suffix(".mpbak")
        .tempfile_in(&profile.root)
        .map_err(|_| error("restore_files"))?;
    copy_bytes(&source, staged_archive.as_file_mut(), at)?;
    if digest(staged_archive.path(), at)?.as_ref() != Some(&review.snapshot)
        || !verify(staged_archive.path(), at)?.valid
    {
        return Err(error("restore_changed"));
    }
    let before = operation.join(BEFORE_NAME);
    if plain_dir(&profile.root.join(DB_NAME))?.is_some() {
        copy_tree(&profile.root.join(DB_NAME), &before, at)?;
    }
    if fingerprints(&profile.root, at)? != review.current {
        return Err(error("restore_changed"));
    }
    let attempt = RestoreAttempt {
        review,
        phase: RestorePhase::Publishing,
    };
    write_json(&profile.recovery.join("pending.json"), &attempt)?;
    let extracted = tempfile::Builder::new()
        .prefix(".restore-db-")
        .tempdir_in(&profile.root)
        .map_err(|_| error("restore_files"))?;
    storage::unzip_archive(staged_archive.path(), extracted.path())?;
    remove_tree(&profile.root.join(DB_NAME))?;
    let final_db = profile.root.join(DB_NAME);
    fs::rename(extracted.path(), &final_db).map_err(|_| error("restore_files"))?;
    // Keep tempdir from trying to delete the renamed path.
    std::mem::forget(extracted);
    sync_directory(&profile.root)?;
    require_published(&profile, &attempt, at)?;
    let _ = staged_archive;
    profile.finish(&attempt, RestoreState::Restored)
}
fn require_published(profile: &Profile, attempt: &RestoreAttempt, at: Instant) -> Result<()> {
    let live = profile.root.join(DB_NAME);
    if plain_dir(&live)?.is_none() || !verify_live_db(&live, at)? {
        return Err(error("restore_pending"));
    }
    let expected = snapshot_tree_digest(profile, &attempt.review.artifact.name, at)?;
    if digest_tree(&live, at)? != expected {
        return Err(error("restore_pending"));
    }
    Ok(())
}

/// Open a copy so verification never mutates the live `moviepilot.db` tree.
fn verify_live_db(path: &Path, at: Instant) -> Result<bool> {
    check(at)?;
    let temp = tempfile::Builder::new()
        .prefix(".verify-live-")
        .tempdir()
        .map_err(|_| error("restore_files"))?;
    copy_tree(path, temp.path(), at)?;
    let db = fjall::OptimisticTxDatabase::builder(temp.path())
        .open()
        .map_err(|_| error("backup_invalid"))?;
    let valid = db.keyspace_exists("meta") && db.keyspace_exists("claims");
    drop(db);
    Ok(valid)
}

fn snapshot_tree_digest(profile: &Profile, name: &str, at: Instant) -> Result<Option<FileDigest>> {
    let archive = storage::resolve(&profile.root, name)?;
    let temp = tempfile::Builder::new()
        .prefix(".snapshot-digest-")
        .tempdir()
        .map_err(|_| error("restore_files"))?;
    storage::unzip_archive(&archive, temp.path())?;
    digest_tree(temp.path(), at)
}
pub fn recover(
    root: &Path,
    decision: RecoveryDecision,
    confirmed_offline: bool,
) -> Result<RestoreResult> {
    if !confirmed_offline {
        return Err(error("restore_confirmation"));
    }
    let profile = Profile::open(root)?;
    let mut attempt = profile.pending()?;
    let at = deadline();
    match decision {
        RecoveryDecision::Finish => {
            if attempt.phase != RestorePhase::Publishing {
                return Err(error("restore_pending"));
            }
            require_published(&profile, &attempt, at)?;
            profile.finish(&attempt, RestoreState::Restored)
        }
        RecoveryDecision::Rollback => {
            let operation = profile.operation(&attempt.review.id, false)?;
            let before = operation.join(BEFORE_NAME);
            if digest_tree(&before, at)? != attempt.review.current.database {
                return Err(error("restore_changed"));
            }
            let observed = directory(
                &operation,
                &format!("observed-{}", uuid::Uuid::new_v4()),
                true,
            )?;
            if plain_dir(&profile.root.join(DB_NAME))?.is_some() {
                copy_tree(&profile.root.join(DB_NAME), &observed.join(DB_NAME), at)?;
            }
            attempt.phase = RestorePhase::RollingBack;
            write_json(&profile.recovery.join("pending.json"), &attempt)?;
            remove_tree(&profile.root.join(DB_NAME))?;
            if plain_dir(&before)?.is_some() {
                copy_tree(&before, &profile.root.join(DB_NAME), at)?;
            }
            sync_directory(&profile.root)?;
            if fingerprints(&profile.root, at)? != attempt.review.current {
                return Err(error("restore_pending"));
            }
            profile.finish(&attempt, RestoreState::RolledBack)
        }
    }
}
