#[path = "common/backup_archive.rs"]
mod backup_archive;
use backup_archive::{open_backup_database, tamper_backup_schema_version, unzip_mpbak};
use moviepilot_core::{
    backups::*,
    db::{Database, WriteFailure, CURRENT_SCHEMA_VERSION},
    models::Job,
    vault::Vault,
    AppError, Engine, Result,
};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};
use tempfile::{tempdir, TempDir};

#[derive(Default)]
struct IsolatedVault(AtomicUsize);
impl Vault for IsolatedVault {
    fn get(&self, _: &str) -> Result<String> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Err(AppError::new(
            "credentials",
            "Fixture does not expose credentials",
        ))
    }
    fn set(&self, _: &str, _: &str) -> Result<()> {
        panic!("Backups must not write to a credential store")
    }
}
struct Fixture {
    root: TempDir,
    engine: Arc<Engine>,
    vault: Arc<IsolatedVault>,
}
impl Fixture {
    fn new() -> Self {
        let root = tempdir().unwrap();
        let vault = Arc::new(IsolatedVault::default());
        let engine = Engine::with_vault(root.path(), vault.clone()).unwrap();
        Self {
            root,
            engine,
            vault,
        }
    }
    fn db_path(&self) -> PathBuf {
        self.root.path().join("moviepilot.db")
    }
    async fn create(&self) -> DatabaseBackup {
        let job = self.engine.start_database_backup().unwrap();
        let state = wait(&self.engine, &job).await;
        assert_eq!(
            state.last_job.unwrap().state,
            "completed",
            "{:?}",
            state.error_code
        );
        state.last_result.unwrap().artifact
    }
    fn policy(&self, change: impl FnOnce(&mut BackupPolicy)) {
        let mut state = self.engine.database_backup_state().unwrap();
        change(&mut state.policy);
        self.engine
            .save_database_backup_policy(state.policy, &state.revision)
            .unwrap();
    }
    fn path(&self, name: &str) -> PathBuf {
        self.root.path().join("backups").join(name)
    }
}
async fn wait(engine: &Arc<Engine>, job: &Job) -> BackupState {
    tokio::time::timeout(Duration::from_secs(120), async {
        loop {
            let state = engine.database_backup_state().unwrap();
            if state
                .last_job
                .as_ref()
                .is_some_and(|j| j.id == job.id && j.state != "running")
            {
                return state;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap()
}
fn restore_profile_from_backup(profile: &Path, archive: &Path) {
    std::fs::create_dir_all(profile.join("plugins")).unwrap();
    unzip_mpbak(archive, &profile.join("moviepilot.db"));
}

#[tokio::test]
async fn wal_snapshot_is_standalone_verified_and_can_reopen_without_copying_media_or_vault() {
    let f = Fixture::new();
    let reads = f.vault.0.load(Ordering::SeqCst);
    f.engine
        .db
        .put(
            "fixture",
            "unchanged",
            &json!({"label":"电影 & TV","epoch":42}),
        )
        .unwrap();
    let source = f.root.path().join("source.mkv");
    fs::write(&source, b"source media bytes").unwrap();
    let artifact = f.create().await;
    assert!(artifact.size > 0);
    let checked = f
        .engine
        .verify_database_backup(&artifact.name)
        .await
        .unwrap();
    assert!(checked.valid);
    assert_eq!(checked.schema_version, Some(CURRENT_SCHEMA_VERSION));
    let (_guard, backup_db) = open_backup_database(&f.path(&artifact.name));
    assert_eq!(
        backup_db
            .get::<Value>("fixture", "unchanged")
            .unwrap()
            .unwrap(),
        json!({"label":"电影 & TV","epoch":42})
    );
    assert!(!f.path(&artifact.name).with_extension("wal").exists());
    let restored = tempdir().unwrap();
    restore_profile_from_backup(restored.path(), &f.path(&artifact.name));
    let reopened = Engine::with_vault(restored.path(), Arc::new(IsolatedVault::default())).unwrap();
    assert_eq!(
        reopened
            .db
            .get::<Value>("fixture", "unchanged")
            .unwrap()
            .unwrap()["epoch"],
        42
    );
    assert_eq!(fs::read(source).unwrap(), b"source media bytes");
    assert_eq!(f.vault.0.load(Ordering::SeqCst), reads);
    assert_eq!(f.engine.database_backups(1).await.unwrap().total, 1);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(f.path(&artifact.name))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }
}

#[tokio::test]
async fn concurrent_writer_transactions_do_not_produce_mixed_snapshot_facts() {
    let f = Fixture::new();
    f.engine.db.put("consistency", "a", &json!(0)).unwrap();
    f.engine.db.put("consistency", "b", &json!(0)).unwrap();
    let db = f.engine.db.clone();
    let stop = Arc::new(AtomicBool::new(false));
    let signal = stop.clone();
    let writer = std::thread::spawn(move || {
        for epoch in 1..1000 {
            if signal.load(Ordering::Relaxed) {
                break;
            }
            let _ = db.write_once(|tx| {
                tx.put("consistency", "a", &json!(epoch))?;
                tx.put("consistency", "b", &json!(epoch))?;
                Ok(())
            });
            std::thread::yield_now();
        }
    });
    let artifact = f.create().await;
    stop.store(true, Ordering::Relaxed);
    writer.join().unwrap();
    let (_guard, backup_db) = open_backup_database(&f.path(&artifact.name));
    let values = ["a", "b"]
        .into_iter()
        .map(|id| {
            backup_db
                .get::<Value>("consistency", id)
                .unwrap()
                .unwrap()
                .to_string()
        })
        .collect::<Vec<_>>();
    assert_eq!(values.len(), 2);
    assert_eq!(values[0], values[1]);
    assert!(
        f.engine
            .verify_database_backup(&artifact.name)
            .await
            .unwrap()
            .valid
    );
}

#[tokio::test]
async fn manual_creation_works_with_automation_disabled_and_names_never_collide() {
    let f = Fixture::new();
    let state = f.engine.database_backup_state().unwrap();
    assert!(!state.policy.enabled);
    assert!(state.policy.on_upgrade);
    assert!(state.next_run.is_none());
    let first = f.create().await;
    let second = f.create().await;
    assert_ne!(first.name, second.name);
    assert_eq!(f.engine.database_backups(1).await.unwrap().total, 2);
    assert!(matches!(first.trigger, BackupTrigger::Manual));
}

#[tokio::test]
async fn corruption_empty_databases_future_versions_and_missing_artifacts_do_not_touch_active_state(
) {
    let f = Fixture::new();
    let artifact = f.create().await;
    let path = f.path(&artifact.name);
    fs::write(&path, b"not a database").unwrap();
    assert!(
        !f.engine
            .verify_database_backup(&artifact.name)
            .await
            .unwrap()
            .valid
    );
    fs::remove_file(&path).unwrap();
    fs::write(&path, [0u8; 64]).unwrap();
    assert!(
        !f.engine
            .verify_database_backup(&artifact.name)
            .await
            .unwrap()
            .valid
    );
    fs::remove_file(&path).unwrap();
    assert_eq!(
        f.engine
            .verify_database_backup(&artifact.name)
            .await
            .unwrap_err()
            .code,
        "backup_missing"
    );
    let artifact = f.create().await;
    tamper_backup_schema_version(&f.path(&artifact.name), 99);
    let result = f
        .engine
        .verify_database_backup(&artifact.name)
        .await
        .unwrap();
    assert!(!result.valid);
    assert_eq!(result.schema_version, Some(99));
    assert!(Database::open(&f.db_path()).is_ok());
}

#[tokio::test]
async fn managed_names_confirmation_and_pagination_are_validated_before_file_effects() {
    let f = Fixture::new();
    let artifact = f.create().await;
    f.engine
        .save_settings(f.engine.settings().unwrap())
        .unwrap();
    let before = f
        .engine
        .db
        .get::<Value>("settings", "main")
        .unwrap()
        .unwrap();
    for name in [
        "../moviepilot.db",
        "moviepilot.db",
        "/tmp/other.sqlite",
        "x\\..\\moviepilot.db",
        "",
        "moviepilot-desktop-manual-invalid.sqlite",
    ] {
        assert_eq!(
            f.engine
                .verify_database_backup(name)
                .await
                .unwrap_err()
                .code,
            "backup_name"
        );
        assert_eq!(
            f.engine
                .delete_database_backup(name, true)
                .await
                .unwrap_err()
                .code,
            "backup_name"
        );
    }
    for page in [0, 501, u32::MAX] {
        assert_eq!(
            f.engine.database_backups(page).await.unwrap_err().code,
            "validation"
        );
    }
    assert_eq!(
        f.engine
            .delete_database_backup(&artifact.name, false)
            .await
            .unwrap_err()
            .code,
        "backup_confirmation"
    );
    assert!(f.path(&artifact.name).exists());
    f.engine
        .delete_database_backup(&artifact.name, true)
        .await
        .unwrap();
    assert!(!f.path(&artifact.name).exists());
    assert_eq!(
        f.engine
            .db
            .get::<Value>("settings", "main")
            .unwrap()
            .unwrap(),
        before
    );
}

#[tokio::test]
async fn listing_excludes_unowned_files_and_preserves_them_during_retention() {
    let f = Fixture::new();
    f.policy(|p| p.max_count = 1);
    let first = f.create().await;
    fs::write(f.root.path().join("backups/keep.txt"), b"unowned").unwrap();
    fs::write(
        f.root.path().join("backups/.backup-abandoned.sqlite"),
        b"unfinished",
    )
    .unwrap();
    let second = f.create().await;
    assert!(!f.path(&first.name).exists());
    assert!(f.path(&second.name).exists());
    assert_eq!(f.engine.database_backups(1).await.unwrap().total, 1);
    assert_eq!(
        fs::read(f.root.path().join("backups/keep.txt")).unwrap(),
        b"unowned"
    );
    assert_eq!(
        fs::read(f.root.path().join("backups/.backup-abandoned.sqlite")).unwrap(),
        b"unfinished"
    );
    assert_eq!(
        f.engine
            .database_backup_state()
            .unwrap()
            .last_result
            .unwrap()
            .pruned,
        1
    );
}

#[tokio::test]
async fn age_retention_uses_artifact_dates_and_zero_disables_each_limit() {
    let f = Fixture::new();
    f.policy(|p| {
        p.max_count = 0;
        p.retention_days = 0;
    });
    let first = f.create().await;
    let now = chrono::DateTime::parse_from_rfc3339(&first.created_at).unwrap();
    let older = now - chrono::Duration::days(40);
    let old_name = first.name.replace(
        &now.format("%Y%m%dT%H%M%S%3fZ").to_string(),
        &older.format("%Y%m%dT%H%M%S%3fZ").to_string(),
    );
    fs::rename(f.path(&first.name), f.path(&old_name)).unwrap();
    f.create().await;
    assert!(f.path(&old_name).exists());
    f.policy(|p| p.retention_days = 30);
    f.create().await;
    assert!(!f.path(&old_name).exists());
    assert_eq!(f.engine.database_backups(1).await.unwrap().total, 2);
}

#[tokio::test]
async fn policy_revisions_validation_and_manual_retention_are_explicit() {
    let f = Fixture::new();
    let old = f.engine.database_backup_state().unwrap();
    let mut policy = old.policy.clone();
    policy.enabled = true;
    let saved = f
        .engine
        .save_database_backup_policy(policy.clone(), &old.revision)
        .unwrap();
    assert!(saved.next_run.is_some());
    assert_ne!(saved.revision, old.revision);
    assert_eq!(
        f.engine
            .save_database_backup_policy(policy.clone(), &old.revision)
            .unwrap_err()
            .code,
        "backup_conflict"
    );
    for cron in ["invalid", "0 0 0 * * *", "* * * * 7", "0 0 31 2 *"] {
        policy.cron = cron.into();
        assert_eq!(
            f.engine
                .save_database_backup_policy(policy.clone(), &saved.revision)
                .unwrap_err()
                .code,
            "backup_policy"
        );
    }
    policy.cron = String::new();
    let saved = f
        .engine
        .save_database_backup_policy(policy, &saved.revision)
        .unwrap();
    assert!(saved.next_run.is_none());
    let first = f.create().await;
    f.policy(|p| p.max_count = 1);
    assert!(f.path(&first.name).exists());
}

#[tokio::test]
async fn schedules_persist_exact_due_times_skip_disabled_and_collapse_missed_occurrences() {
    let f = Fixture::new();
    assert!(f
        .engine
        .schedule_database_backup(chrono::Utc::now())
        .unwrap()
        .is_none());
    f.policy(|p| {
        p.enabled = true;
        p.cron = "* * * * *".into();
    });
    let state = f.engine.database_backup_state().unwrap();
    let due = chrono::DateTime::parse_from_rfc3339(state.next_run.as_ref().unwrap())
        .unwrap()
        .with_timezone(&chrono::Utc);
    assert!(f
        .engine
        .schedule_database_backup(due - chrono::Duration::seconds(1))
        .unwrap()
        .is_none());
    let exact = f.engine.schedule_database_backup(due).unwrap().unwrap();
    assert_eq!(
        wait(&f.engine, &exact).await.last_job.unwrap().state,
        "completed"
    );
    assert!(f.engine.schedule_database_backup(due).unwrap().is_none());
    let job = f
        .engine
        .schedule_database_backup(due + chrono::Duration::hours(2))
        .unwrap()
        .unwrap();
    let outcome = wait(&f.engine, &job).await;
    assert!(matches!(
        outcome.last_result.unwrap().artifact.trigger,
        BackupTrigger::Scheduled
    ));
    assert!(f
        .engine
        .schedule_database_backup(due + chrono::Duration::hours(2))
        .unwrap()
        .is_none());
    let restarted = Engine::with_vault(f.root.path(), f.vault.clone()).unwrap();
    assert_eq!(restarted.database_backups(1).await.unwrap().total, 2);
    assert!(restarted
        .schedule_database_backup(due + chrono::Duration::hours(2))
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn publication_failure_preserves_previous_artifacts_and_job_failure_survives_restart() {
    let f = Fixture::new();
    let first = f.create().await;
    // Block publication without moving the active SQLite database (which Windows locks).
    let directory = f.root.path().join("backups");
    let saved = f.root.path().join("saved-backups");
    fs::rename(&directory, &saved).unwrap();
    fs::write(&directory, b"not a directory").unwrap();
    let job = f.engine.start_database_backup().unwrap();
    let state = wait(&f.engine, &job).await;
    assert_eq!(state.last_job.unwrap().state, "failed");
    assert_eq!(state.error_code.as_deref(), Some("backup_directory"));
    assert!(saved.join(&first.name).exists());
    fs::remove_file(&directory).unwrap();
    fs::rename(&saved, &directory).unwrap();
    assert_eq!(f.engine.database_backups(1).await.unwrap().total, 1);
    let reopened = Engine::with_vault(f.root.path(), f.vault.clone()).unwrap();
    assert_eq!(
        reopened
            .database_backup_state()
            .unwrap()
            .last_job
            .unwrap()
            .state,
        "failed"
    );
}

#[test]
fn queued_worker_holds_gate_and_cancellation_never_creates_or_prunes_a_snapshot() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .max_blocking_threads(1)
        .build()
        .unwrap();
    runtime.block_on(async {
        let f = Fixture::new();
        let first = f.create().await;
        f.policy(|p| p.max_count = 1);
        let (started, ready) = tokio::sync::oneshot::channel();
        let (release, blocked) = std::sync::mpsc::channel();
        let blocker = tokio::task::spawn_blocking(move || {
            started.send(()).unwrap();
            blocked.recv_timeout(Duration::from_secs(10)).unwrap();
        });
        ready.await.unwrap();
        let job = f.engine.start_database_backup().unwrap();
        assert_eq!(f.engine.start_database_backup().unwrap_err().code, "busy");
        let state = f.engine.database_backup_state().unwrap();
        assert_eq!(
            f.engine
                .save_database_backup_policy(state.policy, &state.revision)
                .unwrap_err()
                .code,
            "busy"
        );
        assert_eq!(
            f.engine
                .verify_database_backup(&first.name)
                .await
                .unwrap_err()
                .code,
            "busy"
        );
        assert_eq!(
            f.engine
                .delete_database_backup(&first.name, true)
                .await
                .unwrap_err()
                .code,
            "busy"
        );
        f.engine.cancel_job(&job.id).unwrap();
        release.send(()).unwrap();
        blocker.await.unwrap();
        let state = wait(&f.engine, &job).await;
        assert_eq!(state.last_job.unwrap().state, "cancelled");
        assert_eq!(f.engine.database_backups(1).await.unwrap().total, 1);
        assert!(f.path(&first.name).exists());
    });
}

#[tokio::test]
async fn journal_failure_prevents_worker_and_checkpoint_failure_keeps_published_snapshot() {
    let f = Fixture::new();
    f.engine.db.inject_failure(Some(WriteFailure {
        reject_put: Some(("jobs".into(), None)),
        ..Default::default()
    }));
    assert!(f.engine.start_database_backup().is_err());
    assert_eq!(f.engine.database_backups(1).await.unwrap().total, 0);
    f.engine.db.inject_failure(None);
    let job = f.engine.start_database_backup().unwrap();
    f.engine.db.inject_failure(Some(WriteFailure {
        reject_put: Some(("jobs".into(), Some(job.id.clone()))),
        ..Default::default()
    }));
    let state = wait(&f.engine, &job).await;
    assert_eq!(state.error_code.as_deref(), Some("backup_interrupted"));
    assert_eq!(f.engine.database_backups(1).await.unwrap().total, 1);
    f.engine.db.inject_failure(None);
    let restarted = Engine::with_vault(f.root.path(), f.vault.clone()).unwrap();
    assert_eq!(
        restarted
            .database_backup_state()
            .unwrap()
            .last_job
            .unwrap()
            .state,
        "interrupted"
    );
    assert_eq!(restarted.database_backups(1).await.unwrap().total, 1);
}

#[tokio::test]
async fn paged_history_and_verified_deletion_keep_active_database_available() {
    let f = Fixture::new();
    for _ in 0..22 {
        f.create().await;
    }
    let first = f.engine.database_backups(1).await.unwrap();
    let second = f.engine.database_backups(2).await.unwrap();
    assert_eq!(first.total, 22);
    assert_eq!(first.items.len(), 20);
    assert_eq!(second.items.len(), 2);
    assert!(first
        .items
        .iter()
        .all(|a| second.items.iter().all(|b| a.name != b.name)));
    assert!(f.engine.database_backups(3).await.unwrap().items.is_empty());
    assert!(f.engine.settings().is_ok());
}

#[tokio::test]
async fn verified_backup_artifacts_report_the_live_fjall_schema_version() {
    let f = Fixture::new();
    let artifact = f.create().await;
    let verified = tokio::time::timeout(Duration::from_secs(120), async {
        loop {
            match f.engine.verify_database_backup(&artifact.name).await {
                Err(error) if error.code == "busy" => {
                    // Job completion is committed before the worker releases the backup gate.
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                result => break result,
            }
        }
    })
    .await
    .unwrap()
    .unwrap();
    assert_eq!(verified.schema_version, Some(CURRENT_SCHEMA_VERSION));
}

#[tokio::test]
async fn future_database_versions_and_invalid_backup_directories_are_rejected_without_side_effects()
{
    let f = Fixture::new();
    f.engine
        .save_settings(f.engine.settings().unwrap())
        .unwrap();
    let settings = f
        .engine
        .db
        .get::<Value>("settings", "main")
        .unwrap()
        .unwrap();
    fs::write(f.root.path().join("backups"), b"not directory").unwrap();
    assert_eq!(
        f.engine.database_backups(1).await.unwrap_err().code,
        "backup_directory"
    );
    assert_eq!(
        f.engine
            .db
            .get::<Value>("settings", "main")
            .unwrap()
            .unwrap(),
        settings
    );
    assert_eq!(
        fs::read(f.root.path().join("backups")).unwrap(),
        b"not directory"
    );

    let future = tempdir().unwrap();
    let engine = Engine::with_vault(future.path(), f.vault.clone()).unwrap();
    engine
        .db
        .write_once(|tx| {
            tx.meta_put("schema_version", b"99");
            Ok(())
        })
        .unwrap();
    drop(engine);
    assert!(
        matches!(Engine::with_vault(future.path(),f.vault.clone()),Err(e) if e.code=="database_version")
    );
}

#[cfg(unix)]
#[tokio::test]
async fn linked_directories_and_artifacts_are_rejected_without_touching_targets() {
    use std::os::unix::fs::symlink;
    let f = Fixture::new();
    let outside = tempdir().unwrap();
    symlink(outside.path(), f.root.path().join("backups")).unwrap();
    assert_eq!(
        f.engine.database_backups(1).await.unwrap_err().code,
        "backup_directory"
    );
    fs::remove_file(f.root.path().join("backups")).unwrap();
    let artifact = f.create().await;
    fs::remove_file(f.path(&artifact.name)).unwrap();
    symlink(f.db_path(), f.path(&artifact.name)).unwrap();
    assert_eq!(
        f.engine
            .verify_database_backup(&artifact.name)
            .await
            .unwrap_err()
            .code,
        "backup_file"
    );
    assert_eq!(
        f.engine
            .delete_database_backup(&artifact.name, true)
            .await
            .unwrap_err()
            .code,
        "backup_file"
    );
    assert!(f.engine.settings().is_ok());
}

#[test]
fn profile_import_requires_a_review_of_the_current_destination_state() {
    let f = Fixture::new();
    let original = f.engine.settings().unwrap();
    f.engine.save_settings(original.clone()).unwrap();
    f.engine
        .db
        .put("jobs", "outside-target", &json!({"state":"completed"}))
        .unwrap();
    let exported = f.engine.export_profile().unwrap();
    let first = f.engine.preview_profile_import(&exported).unwrap();
    assert!(!first.revision.is_empty());
    assert!(first.replace_count > 0);

    f.engine
        .db
        .put(
            "jobs",
            "changed-outside-target",
            &json!({"state":"running"}),
        )
        .unwrap();
    let unchanged = f.engine.preview_profile_import(&exported).unwrap();
    assert_eq!(unchanged.revision, first.revision);

    let mut changed = original.clone();
    changed.subtitle_default_language = "fr".into();
    f.engine.db.put("settings", "main", &changed).unwrap();
    let current = f.engine.preview_profile_import(&exported).unwrap();
    assert_ne!(current.revision, first.revision);
    assert_eq!(
        f.engine
            .import_profile(&exported, &first.revision, true)
            .unwrap_err()
            .code,
        "profile_changed"
    );
    assert_eq!(
        f.engine
            .import_profile(&exported, &current.revision, false)
            .unwrap_err()
            .code,
        "profile_confirmation"
    );
    let result = f
        .engine
        .import_profile(&exported, &current.revision, true)
        .unwrap();
    assert!(result.replaced > 0);
    assert_eq!(result.total, result.imported + result.replaced);
    assert_eq!(
        f.engine.settings().unwrap().subtitle_default_language,
        original.subtitle_default_language
    );
    assert!(f
        .engine
        .db
        .get::<Value>("jobs", "outside-target")
        .unwrap()
        .is_some());
    assert!(f
        .engine
        .db
        .get::<Value>("jobs", "changed-outside-target")
        .unwrap()
        .is_some());
}

#[test]
fn profile_export_is_portable_bounded_and_rejects_future_or_duplicate_state() {
    let f = Fixture::new();
    f.engine
        .save_settings(f.engine.settings().unwrap())
        .unwrap();
    f.engine
        .db
        .put("credentials", "private", &json!({"token":"never-export"}))
        .unwrap();
    f.engine
        .db
        .put("jobs", "private", &json!({"state":"running"}))
        .unwrap();
    let exported = f.engine.export_profile().unwrap();
    assert!(!exported.contains("never-export"));
    let value: Value = serde_json::from_str(&exported).unwrap();
    let documents = value["documents"].as_array().unwrap();
    assert!(documents.iter().all(|document| {
        !matches!(
            document["collection"].as_str(),
            Some("credentials" | "jobs" | "service_tool_calls")
        )
    }));
    assert!(documents
        .iter()
        .any(|document| document["collection"] == "settings"));

    let mut invalid_settings = value.clone();
    invalid_settings["documents"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|document| document["collection"] == "settings")
        .unwrap()["body"]["language"] = json!("unsupported");
    assert_eq!(
        f.engine
            .preview_profile_import(&invalid_settings.to_string())
            .unwrap_err()
            .code,
        "profile_export"
    );

    let mut future = value.clone();
    future["schema_version"] = json!(value["schema_version"].as_u64().unwrap() + 1);
    assert_eq!(
        f.engine
            .preview_profile_import(&future.to_string())
            .unwrap_err()
            .code,
        "profile_schema"
    );

    let mut unknown = value.clone();
    unknown["documents"]
        .as_array_mut()
        .unwrap()
        .push(json!({"collection":"credentials","id":"secret","body":{}}));
    assert_eq!(
        f.engine
            .preview_profile_import(&unknown.to_string())
            .unwrap_err()
            .code,
        "profile_export"
    );

    let mut duplicate = value.clone();
    let first = duplicate["documents"][0].clone();
    duplicate["documents"].as_array_mut().unwrap().push(first);
    assert_eq!(
        f.engine
            .preview_profile_import(&duplicate.to_string())
            .unwrap_err()
            .code,
        "profile_export"
    );
    assert_eq!(
        f.engine
            .preview_profile_import("not-json")
            .unwrap_err()
            .code,
        "profile_export"
    );
    assert_eq!(
        f.engine
            .preview_profile_import(&"x".repeat(8 * 1024 * 1024 + 1))
            .unwrap_err()
            .code,
        "profile_export"
    );
}
