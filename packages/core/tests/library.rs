use moviepilot_core::{db::Database, models::*, vault::Vault, Engine, Result};
use std::{fs, path::Path, sync::Arc, time::Duration};
use tempfile::tempdir;
use wiremock::{
    matchers::{header, method, path, query_param},
    Mock, MockServer, ResponseTemplate,
};

struct TestVault;
impl Vault for TestVault {
    fn get(&self, _: &str) -> Result<String> {
        Ok("test-token".into())
    }
    fn set(&self, _: &str, _: &str) -> Result<()> {
        Ok(())
    }
}
fn setup(root: &Path) -> Arc<Engine> {
    let engine = Engine::with_vault(&root.join("data"), Arc::new(TestVault)).unwrap();
    let library = root.join("Media");
    fs::create_dir(&library).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.library_path = library.to_string_lossy().into_owned();
    engine.save_settings(settings).unwrap();
    engine
}
fn video(engine: &Engine, name: &str) -> std::path::PathBuf {
    let path = Path::new(&engine.settings().unwrap().library_path).join(name);
    fs::write(&path, b"original video contents").unwrap();
    path
}
async fn metadata(engine: &Engine, server: &MockServer, delay: Duration) {
    let mut settings = engine.settings().unwrap();
    settings.tmdb_url = server.uri();
    settings.language = "zh-Hans".into();
    engine.save_settings(settings).unwrap();
    Mock::given(method("GET")).and(path("/tv/42")).and(header("Authorization", "Bearer test-token")).and(query_param("language", "zh-CN"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"id":42,"name":"测试剧集","original_name":"A Show","first_air_date":"2026-01-01","overview":"剧情简介","vote_average":8.2})).set_delay(delay))
        .mount(server).await;
}

#[tokio::test]
async fn scan_identify_reconcile_and_restart_preserve_files_and_history() {
    let root = tempdir().unwrap();
    let engine = setup(root.path());
    let server = MockServer::start().await;
    let file = video(&engine, "A.Show.S01E02E04.1080p.WEB-DL.mkv");
    video(&engine, "Movie.2026.MP4");
    video(&engine, "not-a-video.nfo");
    metadata(&engine, &server, Duration::ZERO).await;
    let report = engine.scan_library().await.unwrap();
    assert_eq!((report.present, report.unidentified), (2, 2));
    let inventory = engine.library_inventory().unwrap();
    let scanned = inventory
        .files
        .iter()
        .find(|f| f.path.ends_with(".mkv"))
        .unwrap();
    assert_eq!(scanned.recognition.episodes, vec![2, 4]);
    assert!(engine.db.list::<LibraryItem>("library").unwrap().is_empty());
    let item = engine
        .identify_library_file(&scanned.id, 42, "tv", Some(1), vec![4, 2, 4])
        .await
        .unwrap();
    assert_eq!(item.media.title, "测试剧集");
    assert_eq!(item.recognition.as_ref().unwrap().episodes, vec![2, 4]);
    assert_eq!(fs::read(&file).unwrap(), b"original video contents");
    // Re-identifying updates the same record rather than adding duplicate coverage.
    let again = engine
        .identify_library_file(&scanned.id, 42, "tv", Some(1), vec![2, 4])
        .await
        .unwrap();
    assert_eq!(again.id, item.id);
    assert_eq!(engine.db.list::<LibraryItem>("library").unwrap().len(), 1);
    fs::remove_file(&file).unwrap();
    let report = engine.scan_library().await.unwrap();
    assert_eq!((report.present, report.missing), (1, 1));
    let items = engine.db.list::<LibraryItem>("library").unwrap();
    assert_eq!(items[0].availability, LibraryAvailability::Missing);
    let data = engine.root.clone();
    drop(engine);
    let engine = Engine::with_vault(&data, Arc::new(TestVault)).unwrap();
    assert_eq!(
        engine
            .library_inventory()
            .unwrap()
            .last_scan
            .unwrap()
            .missing,
        1
    );
    fs::write(&file, b"restored original video contents").unwrap();
    let report = engine.scan_library().await.unwrap();
    assert_eq!(
        (report.present, report.missing, report.unidentified),
        (2, 0, 1)
    );
    let restored = engine.db.list::<LibraryItem>("library").unwrap();
    assert_eq!(restored[0].id, item.id);
    assert_eq!(restored[0].availability, LibraryAvailability::Present);
}

#[tokio::test]
async fn bluray_rescan_selects_the_largest_stream_and_removes_unidentified_companions() {
    let root = tempdir().unwrap();
    let engine = setup(root.path());
    let disc = "Film.2026.BluRay/BDMV/STREAM";
    let library = engine.settings().unwrap().library_path;
    fs::create_dir_all(Path::new(&library).join(disc)).unwrap();
    let bonus = video(&engine, &format!("{disc}/00001.m2ts"));
    let first = engine.scan_library().await.unwrap();
    assert_eq!((first.present, first.unidentified), (1, 1));

    let main = video(&engine, &format!("{disc}/00002.m2ts"));
    fs::write(&main, b"longer main feature fixture").unwrap();
    let report = engine.scan_library().await.unwrap();
    assert_eq!(
        (report.present, report.missing, report.unidentified),
        (1, 0, 1)
    );
    let inventory = engine.library_inventory().unwrap();
    let [file] = inventory.files.as_slice() else {
        panic!("expected a single representative stream");
    };
    assert!(file.path.ends_with("00002.m2ts"));
    assert_eq!(file.recognition.title, "Film");
    assert_eq!(fs::read(&bonus).unwrap(), b"original video contents");
}

#[tokio::test]
async fn failed_and_cancelled_scans_preserve_the_last_complete_inventory() {
    let root = tempdir().unwrap();
    let engine = setup(root.path());
    video(&engine, "Movie.mkv");
    let previous = engine.scan_library().await.unwrap();
    // An offline/missing root must never mark its entire contents missing.
    let settings = engine.settings().unwrap();
    let offline = root.path().join("offline");
    fs::rename(&settings.library_path, &offline).unwrap();
    assert_eq!(engine.scan_library().await.unwrap_err().code, "filesystem");
    assert_eq!(
        engine
            .library_inventory()
            .unwrap()
            .last_scan
            .unwrap()
            .scanned_at,
        previous.scanned_at
    );
    fs::rename(&offline, &settings.library_path).unwrap();
    // Exceeding a traversal limit also leaves the previous snapshot intact.
    let mut deep = Path::new(&settings.library_path).to_path_buf();
    for _ in 0..33 {
        deep = deep.join("d");
        fs::create_dir(&deep).unwrap();
    }
    assert_eq!(
        engine.scan_library().await.unwrap_err().code,
        "library_limit"
    );
    assert_eq!(engine.library_inventory().unwrap().files.len(), 1);
    // Use a wide tree so the running scan can be cancelled through the public job boundary.
    fs::remove_dir_all(Path::new(&settings.library_path).join("d")).unwrap();
    for i in 0..1000 {
        video(&engine, &format!("video{i}.mkv"));
    }
    let mut events = engine.events();
    let scan_engine = engine.clone();
    let scan = tokio::spawn(async move { scan_engine.scan_library().await });
    loop {
        if events.recv().await.unwrap().topic == "jobs" {
            break;
        }
    }
    let mut cancelled = false;
    for _ in 0..100 {
        if let Some(job) = engine
            .db
            .list::<Job>("jobs")
            .unwrap()
            .iter()
            .find(|j| j.kind == "library_scan" && j.state == "running")
        {
            if engine.cancel_job(&job.id).is_ok() {
                cancelled = true;
                break;
            }
        }
        tokio::task::yield_now().await;
    }
    assert!(cancelled);
    assert_eq!(scan.await.unwrap().unwrap_err().code, "cancelled");
    assert_eq!(
        engine
            .library_inventory()
            .unwrap()
            .last_scan
            .unwrap()
            .scanned_at,
        previous.scanned_at
    );
    assert_eq!(engine.library_inventory().unwrap().files.len(), 1);
    assert!(engine
        .db
        .list::<Job>("jobs")
        .unwrap()
        .iter()
        .any(|j| j.state == "cancelled"));
}

#[tokio::test]
async fn identification_rejects_changed_files_invalid_episode_scope_and_wrong_metadata() {
    let root = tempdir().unwrap();
    let engine = setup(root.path());
    let server = MockServer::start().await;
    let file = video(&engine, "A.Show.S01E01.mkv");
    engine.scan_library().await.unwrap();
    let scanned = &engine.library_inventory().unwrap().files[0];
    assert_eq!(
        engine
            .identify_library_file(&scanned.id, 42, "tv", None, vec![1])
            .await
            .unwrap_err()
            .code,
        "library_episodes"
    );
    assert_eq!(
        engine
            .identify_library_file(&scanned.id, 42, "tv", Some(1), vec![0])
            .await
            .unwrap_err()
            .code,
        "library_episodes"
    );
    fs::write(&file, b"changed video data").unwrap();
    assert_eq!(
        engine
            .identify_library_file(&scanned.id, 42, "tv", Some(1), vec![1])
            .await
            .unwrap_err()
            .code,
        "source_changed"
    );
    engine.scan_library().await.unwrap();
    let mut settings = engine.settings().unwrap();
    settings.tmdb_url = server.uri();
    engine.save_settings(settings).unwrap();
    Mock::given(path("/tv/42"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(serde_json::json!({"id":99,"name":"Wrong title"})),
        )
        .mount(&server)
        .await;
    assert_eq!(
        engine
            .identify_library_file(&scanned.id, 42, "tv", Some(1), vec![1])
            .await
            .unwrap_err()
            .code,
        "invalid_data"
    );
    assert!(engine.db.list::<LibraryItem>("library").unwrap().is_empty());
}

#[tokio::test]
async fn changes_during_metadata_lookup_cannot_apply_a_stale_match() {
    let root = tempdir().unwrap();
    let engine = setup(root.path());
    let server = MockServer::start().await;
    let file = video(&engine, "A.Show.S01E01.mkv");
    engine.scan_library().await.unwrap();
    metadata(&engine, &server, Duration::from_millis(250)).await;
    let scanned = engine.library_inventory().unwrap().files[0].clone();
    let worker = engine.clone();
    let identification = tokio::spawn(async move {
        worker
            .identify_library_file(&scanned.id, 42, "tv", Some(1), vec![1])
            .await
    });
    tokio::time::timeout(Duration::from_secs(2), async {
        while server.received_requests().await.unwrap().is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(engine.scan_library().await.unwrap_err().code, "busy");
    fs::write(&file, b"replaced while retrieving metadata").unwrap();
    assert_eq!(
        identification.await.unwrap().unwrap_err().code,
        "source_changed"
    );
    assert!(engine.db.list::<LibraryItem>("library").unwrap().is_empty());
}

#[tokio::test]
async fn links_and_junctions_are_not_traversed_or_identified() {
    let root = tempdir().unwrap();
    let engine = setup(root.path());
    let outside = root.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("external.mkv"), b"external").unwrap();
    let link = Path::new(&engine.settings().unwrap().library_path).join("linked");
    #[cfg(windows)]
    assert!(std::process::Command::new("cmd.exe")
        .args(["/C", "mklink", "/J"])
        .arg(&link)
        .arg(&outside)
        .output()
        .unwrap()
        .status
        .success());
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, &link).unwrap();
    let report = engine.scan_library().await.unwrap();
    assert_eq!(report.present, 0);
    assert_eq!(report.skipped_links, 1);
    assert!(engine.library_inventory().unwrap().files.is_empty());
    assert_eq!(fs::read(outside.join("external.mkv")).unwrap(), b"external");
    #[cfg(windows)]
    fs::remove_dir(link).unwrap();
    #[cfg(unix)]
    fs::remove_file(link).unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn opted_in_library_watcher_reconciles_changes_without_organizing_files() {
    let root = tempdir().unwrap();
    let engine = setup(root.path());
    assert!(!engine.settings().unwrap().library_watch_enabled);
    let mut settings = engine.settings().unwrap();
    settings.library_watch_enabled = true;
    engine.save_settings(settings).unwrap();
    let watched = engine.clone();
    let worker = tokio::spawn(async move { watched.run_library_watcher().await });
    tokio::time::sleep(Duration::from_millis(100)).await;
    let file = video(&engine, "Watcher.Movie.2026.mkv");
    let file_key = fs::canonicalize(&file)
        .unwrap()
        .to_string_lossy()
        .into_owned();
    tokio::time::timeout(Duration::from_secs(6), async {
        loop {
            if engine
                .library_inventory()
                .unwrap()
                .files
                .iter()
                .any(|item| item.path == file_key)
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(fs::read(&file).unwrap(), b"original video contents");
    fs::remove_file(&file).unwrap();
    tokio::time::timeout(Duration::from_secs(6), async {
        loop {
            if engine
                .library_inventory()
                .unwrap()
                .files
                .iter()
                .any(|item| {
                    item.path == file_key && item.availability == LibraryAvailability::Missing
                })
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap();
    worker.abort();
    assert!(worker.await.unwrap_err().is_cancelled());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn disabled_library_watcher_leaves_inventory_untouched() {
    let root = tempdir().unwrap();
    let engine = setup(root.path());
    let watched = engine.clone();
    let worker = tokio::spawn(async move { watched.run_library_watcher().await });
    video(&engine, "Disabled.Watcher.2026.mkv");
    tokio::time::sleep(Duration::from_millis(2200)).await;
    assert!(engine.library_inventory().unwrap().files.is_empty());
    worker.abort();
    assert!(worker.await.unwrap_err().is_cancelled());
}

#[test]
fn migration_four_preserves_legacy_identity_and_starts_availability_unchecked() {
    let root = tempdir().unwrap();
    let path = root.path().join("moviepilot.db");
    let db = Database::open(&path).unwrap();
    db.put(
        "library",
        "old",
        &serde_json::json!({
            "id":"old",
            "media":{"id":42,"kind":"movie","title":"A Film","original_title":"A Film","year":"2026","overview":"","poster":null,"backdrop":null,"rating":0},
            "path":"/media/A.mkv",
            "added_at":"2026-01-01T00:00:00Z"
        }),
    )
    .unwrap();
    let item = db.list::<LibraryItem>("library").unwrap().remove(0);
    assert_eq!(item.id, "old");
    assert_eq!(item.media.id, 42);
    assert_eq!(item.availability, LibraryAvailability::Unchecked);
    drop(db);
    let db = Database::open(&path).unwrap();
    assert_eq!(db.list::<LibraryItem>("library").unwrap().len(), 1);
}
