use super::*;

async fn wait_for_scan(engine: &Engine, job: &Job) -> MusicLibraryPage {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let page = engine.music_library(1).unwrap();
            let finished = page.scan.as_ref().is_some_and(|current| {
                current.id == job.id && !["queued", "running"].contains(&current.state.as_str())
            });
            if finished && !lock(&engine.cancellations).unwrap().contains_key(&job.id) {
                assert_eq!(page.scan.as_ref().unwrap().state, "completed");
                return page;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn single_file_scan_does_not_inventory_or_reconcile_siblings() {
    let workspace = tempfile::tempdir().unwrap();
    let source = workspace.path().join("music");
    fs::create_dir(&source).unwrap();
    let selected = source.join("selected.cue");
    let sibling = source.join("sibling.cue");
    fs::write(&selected, b"selected").unwrap();
    fs::write(&sibling, b"sibling").unwrap();
    let engine = Engine::open(&workspace.path().join("state")).unwrap();
    let job = engine
        .scan_music_library(source.to_str().unwrap())
        .await
        .unwrap();
    assert_eq!(wait_for_scan(&engine, &job).await.total, 2);

    fs::remove_file(&sibling).unwrap();
    let job = engine
        .scan_music_library(source.to_str().unwrap())
        .await
        .unwrap();
    assert_eq!(
        wait_for_scan(&engine, &job)
            .await
            .last_scan
            .unwrap()
            .missing,
        1
    );
    fs::write(source.join("unselected.cue"), b"unselected").unwrap();
    let flag = Arc::new(AtomicBool::new(false));
    lock(&engine.cancellations)
        .unwrap()
        .insert("parent".into(), flag.clone());
    let job = engine
        .scan_music_source_with_cancel(selected.to_str().unwrap(), flag.clone())
        .await
        .unwrap();
    let snapshot = wait_for_scan(&engine, &job).await;
    assert_eq!(snapshot.total, 1);
    assert_eq!(
        snapshot.files[0].path,
        fs::canonicalize(&selected).unwrap().to_string_lossy()
    );
    let report = snapshot.last_scan.unwrap();
    assert_eq!(
        report.root,
        fs::canonicalize(&source).unwrap().to_string_lossy()
    );
    assert_eq!(report.visited, 1);
    assert_eq!(report.missing, 0);
    engine.cancel_job("parent").unwrap();
    assert!(flag.load(Ordering::Relaxed));
}

#[tokio::test]
async fn inherited_cancellation_rejects_nested_scans_and_tagging_before_jobs_are_created() {
    let workspace = tempfile::tempdir().unwrap();
    let engine = Engine::open(workspace.path()).unwrap();
    let flag = Arc::new(AtomicBool::new(true));
    lock(&engine.cancellations)
        .unwrap()
        .insert("parent".into(), flag.clone());
    assert_eq!(
        engine
            .scan_music_source_with_cancel("missing", flag.clone())
            .await
            .unwrap_err()
            .code,
        "cancelled"
    );
    assert_eq!(
        engine
            .scan_music_library_with_cancel("missing", flag.clone())
            .await
            .unwrap_err()
            .code,
        "cancelled"
    );
    assert_eq!(
        engine
            .execute_music_tagging_with_cancel("missing", "missing", true, flag.clone())
            .await
            .unwrap_err()
            .code,
        "cancelled"
    );
    assert_eq!(
        engine
            .preview_music_tagging_with_cancel(
                vec!["missing".into()],
                super::super::tagging::MusicTagPolicy::MissingOnly,
                super::super::tagging::MusicTagPolicy::Skip,
                super::super::tagging::MusicTaggingCoverSource::Local,
                None,
                flag.clone(),
            )
            .await
            .unwrap_err()
            .code,
        "cancelled"
    );
    assert!(engine
        .db
        .list::<serde_json::Value>("music_tagging_plans")
        .unwrap()
        .is_empty());
    assert!(engine.db.list::<Job>("jobs").unwrap().is_empty());
    assert!(lock(&engine.cancellations).unwrap().contains_key("parent"));
}

#[test]
fn single_file_walker_refuses_a_directory_replacement() {
    let workspace = tempfile::tempdir().unwrap();
    let replacement = workspace.path().join("selected.cue");
    fs::create_dir(&replacement).unwrap();
    fs::write(replacement.join("unselected.cue"), b"unselected").unwrap();
    let flag = AtomicBool::new(false);
    let mut walker = Walker {
        root: workspace.path(),
        flag: &flag,
        single_file: true,
        cue_enabled: true,
        started: Instant::now(),
        files: vec![],
        cues: HashMap::new(),
        visited: 0,
        skipped_links: 0,
        checked_at: now(),
    };
    assert_eq!(
        walker.walk(&replacement, 0).unwrap_err().code,
        "source_changed"
    );
    assert!(walker.files.is_empty());
    assert_eq!(walker.visited, 1);
}
