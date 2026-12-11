use super::*;
use crate::{
    backups::{BackupPolicy, BackupTrigger},
    db::Database,
};
use serde_json::{json, Value};
use tempfile::{tempdir, TempDir};

struct Fixture {
    root: TempDir,
    name: String,
}
impl Fixture {
    fn new() -> Self {
        let root = tempdir().unwrap();
        let db = Database::open(&root.path().join(DB_NAME)).unwrap();
        db.put("fixture", "value", &json!("snapshot")).unwrap();
        db.put("jobs", "unfinished", &json!({"id":"unfinished","kind":"fixture","title":"Pending","state":"running","detail":"","localized_detail":null,"created_at":"2026-01-01T00:00:00Z","subscription_search":null})).unwrap();
        let result = storage::create(
            &db,
            root.path(),
            &BackupPolicy::default(),
            BackupTrigger::Manual,
            Utc::now(),
            Arc::new(AtomicBool::new(false)),
        )
        .unwrap();
        db.put("fixture", "value", &json!("newer")).unwrap();
        drop(db);
        Self {
            root,
            name: result.artifact.name,
        }
    }
    fn path(&self) -> &Path {
        self.root.path()
    }
    fn db(&self) -> PathBuf {
        self.path().join(DB_NAME)
    }
    fn snapshot(&self) -> PathBuf {
        self.path().join("backups").join(&self.name)
    }
    fn facts(&self) -> DatabaseFiles {
        fingerprints(self.path(), deadline()).unwrap()
    }
    fn value(&self) -> Value {
        Database::open(&self.db())
            .unwrap()
            .get("fixture", "value")
            .unwrap()
            .unwrap()
    }
    fn review(&self) -> RestoreReview {
        preview(self.path(), &self.name).unwrap()
    }
    fn edit_review(&self, id: &str, edit: impl FnOnce(&mut Value)) {
        let path = self
            .path()
            .join("recovery/reviews")
            .join(format!("{id}.json"));
        let mut value: Value = read_json(&path).unwrap();
        edit(&mut value);
        write_json(&path, &value).unwrap();
    }
    fn interrupted(&self) -> RestoreAttempt {
        let review = self.review();
        let profile = Profile::open(self.path()).unwrap();
        let operation = profile.operation(&review.id, true).unwrap();
        if plain_dir(&self.db()).unwrap().is_some() {
            copy_tree(&self.db(), &operation.join(BEFORE_NAME), deadline()).unwrap();
        }
        let attempt = RestoreAttempt {
            review,
            phase: RestorePhase::Publishing,
        };
        write_json(&profile.recovery.join("pending.json"), &attempt).unwrap();
        attempt
    }
    fn assert_blocked(&self) {
        assert!(matches!(Database::open(&self.db()), Err(e) if e.code == "restore_pending"));
    }
    fn published(&self) {
        let extracted = tempfile::Builder::new()
            .prefix(".fixture-db-")
            .tempdir_in(self.path())
            .unwrap();
        storage::unzip_archive(&self.snapshot(), extracted.path()).unwrap();
        remove_tree(&self.db()).unwrap();
        fs::rename(extracted.path(), self.db()).unwrap();
        std::mem::forget(extracted);
    }
}

#[test]
fn restore_is_reviewed_source_preserving_and_consumed_reviews_never_replay() {
    let f = Fixture::new();
    fs::write(f.path().join("source.mkv"), b"unchanged media").unwrap();
    fs::create_dir(f.path().join("plugins")).unwrap();
    fs::write(
        f.path().join("plugins/private.json"),
        b"unchanged plugin state",
    )
    .unwrap();
    let before = f.facts();
    let snapshot = fs::read(f.snapshot()).unwrap();
    let review = f.review();
    assert_eq!(review.current, before);
    assert_eq!(f.facts(), before);
    assert_eq!(
        restore(f.path(), &review.id, false).unwrap_err().code,
        "restore_confirmation"
    );
    assert_eq!(f.facts(), before);
    let result = restore(f.path(), &review.id, true).unwrap();
    assert_eq!(result.state, RestoreState::Restored);
    assert_eq!(
        digest_tree(
            &Path::new(&result.preserved_directory).join(BEFORE_NAME),
            deadline()
        )
        .unwrap(),
        before.database
    );
    assert_eq!(fs::read(f.snapshot()).unwrap(), snapshot);
    assert_eq!(f.value(), json!("snapshot"));
    assert!(status(f.path()).unwrap().pending.is_none());
    let db = Database::open(&f.db()).unwrap();
    db.recover().unwrap();
    let job: Value = db.get("jobs", "unfinished").unwrap().unwrap();
    assert_eq!(job["state"], "interrupted");
    db.put("fixture", "value", &json!("edited after restore"))
        .unwrap();
    drop(db);
    assert_eq!(
        restore(f.path(), &review.id, true).unwrap().completed_at,
        result.completed_at
    );
    assert_eq!(f.value(), json!("edited after restore"));
    assert_eq!(
        fs::read(f.path().join("source.mkv")).unwrap(),
        b"unchanged media"
    );
    assert_eq!(
        fs::read(f.path().join("plugins/private.json")).unwrap(),
        b"unchanged plugin state"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&result.preserved_directory)
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
        assert_eq!(
            fs::metadata(Path::new(&result.preserved_directory).join(BEFORE_NAME))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
    }
}

#[test]
fn database_leases_exclude_recovery_until_all_connections_are_dropped_and_block_new_engines() {
    let f = Fixture::new();
    let db = Arc::new(Database::open(&f.db()).unwrap());
    let retained = db.clone();
    assert_eq!(preview(f.path(), &f.name).unwrap_err().code, "restore_busy");
    drop(db);
    assert_eq!(status(f.path()).unwrap_err().code, "restore_busy");
    drop(retained);
    assert!(status(f.path()).unwrap().pending.is_none());
    let lease = Profile::open(f.path()).unwrap();
    assert!(matches!(Database::open(&f.db()), Err(e) if e.code == "restore_busy"));
    assert_eq!(Profile::open(f.path()).err().unwrap().code, "restore_busy");
    drop(lease);
    assert_eq!(f.value(), json!("newer"));
}

#[test]
fn changed_active_database_or_snapshot_require_a_new_review_before_effects() {
    for variant in 0..3 {
        let f = Fixture::new();
        let review = f.review();
        match variant {
            0 => {
                fs::write(f.db().join("externally-changed"), b"changed").unwrap();
            }
            1 => {
                fs::write(f.snapshot(), b"changed snapshot").unwrap();
            }
            _ => {
                remove_tree(&f.db()).unwrap();
            }
        }
        let before = f.facts();
        assert_eq!(
            restore(f.path(), &review.id, true).unwrap_err().code,
            "restore_changed"
        );
        assert_eq!(f.facts(), before);
        assert!(status(f.path()).unwrap().pending.is_none());
    }
}

#[test]
fn expired_foreign_malformed_and_unsupported_reviews_never_replace_current_files() {
    for variant in 0..4 {
        let f = Fixture::new();
        let review = f.review();
        let before = f.facts();
        f.edit_review(&review.id, |value| match variant {
            0 => value["expires_at"] = json!("2000-01-01T00:00:00Z"),
            1 => value["profile"] = json!("another profile"),
            2 => value["format"] = json!(99),
            _ => value["id"] = json!("../moviepilot.db"),
        });
        assert_eq!(
            restore(f.path(), &review.id, true).unwrap_err().code,
            "restore_review"
        );
        assert_eq!(f.facts(), before);
    }
    let f = Fixture::new();
    assert_eq!(
        restore(f.path(), "../moviepilot.db", true)
            .unwrap_err()
            .code,
        "restore_review"
    );
    assert_eq!(
        preview(Path::new("relative"), &f.name).unwrap_err().code,
        "restore_profile"
    );
}

#[test]
fn corruption_and_future_schema_archives_fail_preview_without_touching_current() {
    for variant in 0..2 {
        let f = Fixture::new();
        let before = f.facts();
        match variant {
            0 => fs::write(f.snapshot(), b"corrupt snapshot").unwrap(),
            _ => {
                // Pack a future-schema tree without storage::create verification.
                let staging = tempfile::tempdir().unwrap();
                let db_path = staging.path().join(DB_NAME);
                let db = Database::open(&db_path).unwrap();
                db.write_once(|tx| {
                    tx.meta_put(crate::db::keys::meta_schema(), b"99");
                    Ok(())
                })
                .unwrap();
                drop(db);
                let file = fs::File::create(f.snapshot()).unwrap();
                let mut zip = zip::ZipWriter::new(file);
                let options = zip::write::SimpleFileOptions::default();
                let mut stack = vec![db_path.clone()];
                while let Some(dir) = stack.pop() {
                    for entry in fs::read_dir(&dir).unwrap() {
                        let entry = entry.unwrap();
                        let path = entry.path();
                        let name = path
                            .strip_prefix(&db_path)
                            .unwrap()
                            .to_string_lossy()
                            .replace('\\', "/");
                        if path.is_dir() {
                            zip.add_directory(format!("{name}/"), options).unwrap();
                            stack.push(path);
                        } else {
                            zip.start_file(&name, options).unwrap();
                            let bytes = fs::read(&path).unwrap();
                            use std::io::Write;
                            zip.write_all(&bytes).unwrap();
                        }
                    }
                }
                zip.finish().unwrap();
            }
        }
        assert_eq!(
            preview(f.path(), &f.name).unwrap_err().code,
            "backup_invalid"
        );
        assert_eq!(f.facts(), before);
    }
}

#[test]
fn missing_or_corrupt_active_databases_can_be_replaced_after_review_and_original_bytes_are_kept() {
    for missing in [true, false] {
        let f = Fixture::new();
        if missing {
            remove_tree(&f.db()).unwrap();
        } else {
            remove_tree(&f.db()).unwrap();
            fs::create_dir_all(f.db()).unwrap();
            fs::write(f.db().join("broken"), b"unreadable old database").unwrap();
        }
        let review = f.review();
        let result = restore(f.path(), &review.id, true).unwrap();
        assert_eq!(
            digest_tree(
                &Path::new(&result.preserved_directory).join(BEFORE_NAME),
                deadline()
            )
            .unwrap(),
            review.current.database
        );
        assert_eq!(f.value(), json!("snapshot"));
    }
}

#[test]
fn interrupted_publication_blocks_startup_and_requires_explicit_choice_without_automatic_replay() {
    let f = Fixture::new();
    let attempt = f.interrupted();
    let before = f.facts();
    f.assert_blocked();
    assert_eq!(
        status(f.path()).unwrap().pending.unwrap().review.id,
        attempt.review.id
    );
    assert_eq!(
        recover(f.path(), RecoveryDecision::Rollback, false)
            .unwrap_err()
            .code,
        "restore_confirmation"
    );
    assert_eq!(
        recover(f.path(), RecoveryDecision::Finish, true)
            .unwrap_err()
            .code,
        "restore_pending"
    );
    assert_eq!(f.facts(), before);
    f.assert_blocked();
    let result = recover(f.path(), RecoveryDecision::Rollback, true).unwrap();
    assert_eq!(result.state, RestoreState::RolledBack);
    assert_eq!(f.facts(), before);
    assert_eq!(
        restore(f.path(), &attempt.review.id, true).unwrap().state,
        RestoreState::RolledBack
    );
    assert_eq!(f.value(), json!("newer"));
}

#[test]
fn partial_publish_is_preserved_and_rollback_restores_exact_original_directory() {
    for phase in [RestorePhase::Publishing, RestorePhase::RollingBack] {
        let f = Fixture::new();
        let before = f.facts();
        let mut attempt = f.interrupted();
        attempt.phase = phase;
        write_json(&f.path().join("recovery/pending.json"), &attempt).unwrap();
        remove_tree(&f.db()).unwrap();
        fs::create_dir_all(f.db()).unwrap();
        fs::write(f.db().join("partial"), b"partially replaced database").unwrap();
        f.assert_blocked();
        recover(f.path(), RecoveryDecision::Rollback, true).unwrap();
        assert_eq!(f.facts(), before);
        assert_eq!(f.value(), json!("newer"));
    }
}

#[test]
fn successful_restore_replaces_the_directory_and_uses_snapshot_content() {
    let f = Fixture::new();
    let review = f.review();
    let result = restore(f.path(), &review.id, true).unwrap();
    assert_eq!(
        digest_tree(
            &Path::new(&result.preserved_directory).join(BEFORE_NAME),
            deadline()
        )
        .unwrap(),
        review.current.database
    );
    assert_eq!(f.value(), json!("snapshot"));
}

#[test]
fn published_but_incomplete_replacement_can_be_finished_without_replacing_it_again() {
    let f = Fixture::new();
    let attempt = f.interrupted();
    f.published();
    f.assert_blocked();
    let before = f.facts();
    let result = recover(f.path(), RecoveryDecision::Finish, true).unwrap();
    assert_eq!(result.state, RestoreState::Restored);
    assert_eq!(f.facts(), before);
    assert_eq!(f.value(), json!("snapshot"));
    assert_eq!(
        restore(f.path(), &attempt.review.id, true)
            .unwrap()
            .completed_at,
        result.completed_at
    );
}

#[test]
fn changed_replacement_cannot_be_finished_and_rollback_preserves_the_changed_bytes() {
    let f = Fixture::new();
    let attempt = f.interrupted();
    f.published();
    fs::write(f.db().join("unknown-edits"), b"unknown replacement edits").unwrap();
    assert_eq!(
        recover(f.path(), RecoveryDecision::Finish, true)
            .unwrap_err()
            .code,
        "restore_pending"
    );
    let result = recover(f.path(), RecoveryDecision::Rollback, true).unwrap();
    let operation = Path::new(&result.preserved_directory);
    let observed = fs::read_dir(operation)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("observed-")
        })
        .unwrap();
    assert_eq!(
        fs::read(observed.join(DB_NAME).join("unknown-edits")).unwrap(),
        b"unknown replacement edits"
    );
    assert_eq!(
        digest_tree(&operation.join(BEFORE_NAME), deadline()).unwrap(),
        attempt.review.current.database
    );
    assert_eq!(f.value(), json!("newer"));
}

#[test]
fn damaged_preserved_files_or_pending_journals_block_startup_and_never_trigger_blind_restore() {
    let f = Fixture::new();
    let attempt = f.interrupted();
    f.published();
    fs::write(
        Path::new(
            &f.path()
                .join("recovery")
                .join(&attempt.review.id)
                .join(BEFORE_NAME),
        )
        .join("tampered"),
        b"tampered safety copy",
    )
    .unwrap();
    let before = f.facts();
    assert_eq!(
        recover(f.path(), RecoveryDecision::Rollback, true)
            .unwrap_err()
            .code,
        "restore_changed"
    );
    assert_eq!(f.facts(), before);
    f.assert_blocked();
    fs::write(f.path().join("recovery/pending.json"), b"corrupt journal").unwrap();
    assert_eq!(status(f.path()).unwrap_err().code, "restore_review");
    f.assert_blocked();
    assert_eq!(f.facts(), before);
}

#[test]
fn restored_database_opens_at_current_schema_and_recovery_history_stays_outside_restored_db() {
    let f = Fixture::new();
    let review = f.review();
    assert_eq!(review.schema_version, crate::db::CURRENT_SCHEMA_VERSION);
    let result = restore(f.path(), &review.id, true).unwrap();
    let db = Database::open(&f.db()).unwrap();
    let version = db
        .write_once(|tx| {
            Ok(tx
                .meta_get(crate::db::keys::meta_schema())?
                .and_then(|bytes| String::from_utf8(bytes.to_vec()).ok())
                .and_then(|text| text.parse::<u32>().ok()))
        })
        .unwrap();
    assert_eq!(version, Some(crate::db::CURRENT_SCHEMA_VERSION));
    drop(db);
    assert!(Path::new(&result.preserved_directory)
        .join("result.json")
        .exists());
}

#[cfg(unix)]
#[test]
fn links_in_lease_recovery_review_and_active_database_paths_never_touch_external_targets() {
    use std::os::unix::fs::symlink;
    for variant in 0..4 {
        let f = Fixture::new();
        let outside = tempdir().unwrap();
        let marker = outside.path().join("keep");
        fs::write(&marker, b"untouched").unwrap();
        match variant {
            0 => {
                let mut lock_name = std::ffi::OsString::from(DB_NAME);
                lock_name.push(".lock");
                let lock = f.path().join(lock_name);
                fs::remove_file(&lock).unwrap();
                symlink(&marker, &lock).unwrap();
                assert!(matches!(Database::open(&f.db()), Err(e) if e.code == "profile_lock"));
            }
            1 => {
                symlink(outside.path(), f.path().join("recovery")).unwrap();
                f.assert_blocked();
                assert_eq!(status(f.path()).unwrap_err().code, "restore_files");
            }
            2 => {
                remove_tree(&f.db()).unwrap();
                symlink(&marker, f.db()).unwrap();
                assert_eq!(
                    preview(f.path(), &f.name).unwrap_err().code,
                    "restore_files"
                );
            }
            _ => {
                let review = f.review();
                let path = f
                    .path()
                    .join("recovery/reviews")
                    .join(format!("{}.json", review.id));
                fs::remove_file(&path).unwrap();
                symlink(&marker, path).unwrap();
                assert_eq!(
                    restore(f.path(), &review.id, true).unwrap_err().code,
                    "restore_files"
                );
            }
        }
        assert_eq!(fs::read(marker).unwrap(), b"untouched");
    }
}
