use super::*;
#[test]
fn cancelled_creation_never_publishes_or_prunes_existing_files() {
    let root = tempfile::tempdir().unwrap();
    let source = crate::db::Database::open(&root.path().join("moviepilot.db")).unwrap();
    let policy = BackupPolicy::default();
    let cancelled = Arc::new(AtomicBool::new(true));
    let result = create(
        &source,
        root.path(),
        &policy,
        BackupTrigger::Manual,
        Utc::now(),
        cancelled,
    );
    assert_eq!(result.unwrap_err().code, "cancelled");
    assert!(!root.path().join("backups").exists() || list(root.path()).unwrap().is_empty());
}

#[test]
fn custom_directory_is_created_and_used_for_listing_and_verification() {
    let root = tempfile::tempdir().unwrap();
    let source = crate::db::Database::open(&root.path().join("moviepilot.db")).unwrap();
    source
        .put("settings", "main", &serde_json::json!({"ok":true}))
        .unwrap();
    let external = root.path().join("external").join("snapshots");
    let custom = external.to_string_lossy().into_owned();
    let policy = BackupPolicy::default();
    let outcome = create_at(
        &source,
        root.path(),
        Some(&custom),
        &policy,
        BackupTrigger::Manual,
        Utc::now(),
        Arc::new(AtomicBool::new(false)),
    )
    .unwrap();
    assert!(external.is_dir());
    let listed = list_at(root.path(), Some(&custom)).unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].name, outcome.artifact.name);
    assert!(
        verify_at(
            root.path(),
            Some(&custom),
            &listed[0].name,
            Arc::new(AtomicBool::new(false)),
        )
        .unwrap()
        .valid
    );
}
