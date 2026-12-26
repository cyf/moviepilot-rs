use moviepilot_core::{models::*, vault::Vault, AppError, Engine, Result};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    fs,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tempfile::tempdir;
use wiremock::{
    matchers::{method, path},
    Mock, MockServer, ResponseTemplate,
};

const HASH: &str = "1111111111111111111111111111111111111111";
const OTHER: &str = "2222222222222222222222222222222222222222";
#[derive(Default)]
struct MemoryVault(Mutex<HashMap<String, String>>);
impl Vault for MemoryVault {
    fn get(&self, key: &str) -> Result<String> {
        self.0
            .lock()
            .unwrap()
            .get(key)
            .cloned()
            .ok_or_else(|| AppError::new("credentials", "Missing credential"))
    }
    fn set(&self, key: &str, value: &str) -> Result<()> {
        self.0.lock().unwrap().insert(key.into(), value.into());
        Ok(())
    }
}
fn media() -> Media {
    serde_json::from_value(json!({"id":42,"kind":"movie","title":"A Film","original_title":"A Film","year":"2026","overview":"","poster":null,"backdrop":null,"rating":8})).unwrap()
}
async fn setup(
    root: &std::path::Path,
    server: &MockServer,
    vault: Arc<MemoryVault>,
) -> Arc<Engine> {
    let engine = Engine::with_vault(root, vault).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.prowlarr_url = server.uri();
    settings.qbittorrent_url = server.uri();
    settings.library_path = root.join("Library").to_string_lossy().into_owned();
    engine.save_settings(settings).unwrap();
    engine
        .set_secret("prowlarr_key", "private-indexer-key")
        .unwrap();
    let password = uuid::Uuid::new_v4().simple().to_string();
    engine
        .set_secret("qbittorrent_password", &password)
        .unwrap();
    Mock::given(method("POST"))
        .and(path("/api/v2/auth/login"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
        .mount(server)
        .await;
    engine
}
async fn search(engine: &Engine, server: &MockServer, hash: Option<&str>) -> String {
    let url = hash
        .map(|hash| format!("magnet:?xt=urn:btih:{hash}"))
        .unwrap_or_else(|| "https://tracker.invalid/download?passkey=private-url".into());
    Mock::given(method("GET")).and(path("/api/v1/search")).respond_with(ResponseTemplate::new(200).set_body_json(json!([{"guid":"private-guid","title":"A Film 2026 1080p WEB-DL","indexer":"Test","downloadUrl":url,"protocol":"torrent","seeders":10,"size":1024}]))).mount(server).await;
    engine.search("A Film").await.unwrap().remove(0).guid
}
async fn accept(server: &MockServer, count: u64) {
    Mock::given(method("POST"))
        .and(path("/api/v2/torrents/add"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
        .expect(count)
        .mount(server)
        .await;
}
type Snapshot = Arc<Mutex<(u16, Value)>>;
async fn snapshot(server: &MockServer) -> Snapshot {
    let data = Arc::new(Mutex::new((200, json!([]))));
    let response = data.clone();
    Mock::given(method("GET"))
        .and(path("/api/v2/torrents/info"))
        .respond_with(move |_: &wiremock::Request| {
            let (status, body) = response.lock().unwrap().clone();
            ResponseTemplate::new(status).set_body_json(body)
        })
        .mount(server)
        .await;
    data
}
fn torrent(hash: &str, state: &str, progress: f64, reference: Option<&str>) -> Value {
    json!({"hash":hash,"name":"Renamed torrent","state":state,"progress":progress,"category":"moviepilot","tags":reference.unwrap_or(""),"content_path":"/downloads/film.mkv"})
}
fn only_task(engine: &Engine) -> DownloadTask {
    engine.download_history().unwrap().tasks.remove(0)
}

#[tokio::test]
async fn v2_magnets_track_the_downloader_hash_and_hybrids_keep_the_v1_identity() {
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let vault = Arc::new(MemoryVault::default());
    let engine = setup(dir.path(), &server, vault.clone()).await;
    let data = snapshot(&server).await;
    let v2 = format!("{HASH}{}", "AB".repeat(12));
    let magnet = format!("magnet:?xt=urn:btmh:1220{v2}&dn=A+Film");
    let hybrid = format!("magnet:?xt=urn:btmh:1220{v2}&xt=urn:btih:{OTHER}");
    assert_eq!(
        engine
            .prepare_download_link(&hybrid, "")
            .unwrap()
            .info_hash
            .as_deref(),
        Some(OTHER)
    );
    let conflicting = format!("{magnet}&xt=urn:btmh:1220{HASH}{}", "CD".repeat(12));
    assert_eq!(
        engine
            .prepare_download_link(&conflicting, "")
            .unwrap_err()
            .code,
        "torrent_identity"
    );
    let release = engine.prepare_download_link(&magnet, "").unwrap();
    assert_eq!(release.info_hash.as_deref(), Some(HASH));
    Mock::given(method("POST"))
        .and(path("/api/v2/torrents/add"))
        .respond_with(move |request: &wiremock::Request| {
            let fields: HashMap<_, _> = url::form_urlencoded::parse(&request.body)
                .into_owned()
                .collect();
            assert_eq!(fields.get("urls"), Some(&magnet));
            ResponseTemplate::new(200).set_body_string("Ok.")
        })
        .expect(1)
        .mount(&server)
        .await;
    engine.submit(&release.guid, Some(media())).await.unwrap();
    assert_eq!(only_task(&engine).info_hash.as_deref(), Some(HASH));
    drop(engine);

    let engine = Engine::with_vault(dir.path(), vault).unwrap();
    *data.lock().unwrap() = (200, json!([torrent(HASH, "uploading", 1.0, None)]));
    engine.reconcile_downloads().await.unwrap();
    let task = only_task(&engine);
    assert_eq!(task.state, DownloadTaskState::Completed);
    assert_eq!(task.torrent_hash.as_deref(), Some(HASH));
}

#[tokio::test]
async fn persisted_hybrid_identity_matches_the_v2_observation_and_blocks_both_duplicate_links() {
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let vault = Arc::new(MemoryVault::default());
    let engine = setup(dir.path(), &server, vault.clone()).await;
    let data = snapshot(&server).await;
    accept(&server, 1).await;
    let sha256 = format!("{OTHER}{}", "ab".repeat(12));
    let v1_link = format!("magnet:?xt=urn:btih:{HASH}");
    let v2_link = format!("magnet:?xt=urn:btmh:1220{sha256}");
    let hybrid = format!("{v1_link}&xt=urn:btmh:1220{sha256}");
    let release = engine.prepare_download_link(&hybrid, "").unwrap();
    engine.submit(&release.guid, Some(media())).await.unwrap();
    drop(engine);

    let engine = Engine::with_vault(dir.path(), vault).unwrap();
    assert_eq!(
        only_task(&engine).alternate_info_hash.as_deref(),
        Some(sha256.as_str())
    );
    *data.lock().unwrap() = (200, json!([torrent(OTHER, "uploading", 1.0, None)]));
    engine.reconcile_downloads().await.unwrap();
    let task = only_task(&engine);
    assert_eq!(task.state, DownloadTaskState::Completed);
    assert_eq!(task.torrent_hash.as_deref(), Some(OTHER));
    for link in [&v1_link, &v2_link] {
        let release = engine.prepare_download_link(link, "").unwrap();
        assert_eq!(
            engine
                .submit(&release.guid, Some(media()))
                .await
                .unwrap_err()
                .code,
            "duplicate"
        );
    }
    assert_eq!(engine.download_history().unwrap().tasks.len(), 1);
}

#[tokio::test]
async fn url_only_submissions_journal_before_post_track_tags_across_restart_and_link_organization()
{
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let vault = Arc::new(MemoryVault::default());
    let engine = setup(dir.path(), &server, vault.clone()).await;
    let release = search(&engine, &server, None).await;
    let weak = Arc::downgrade(&engine);
    Mock::given(method("POST"))
        .and(path("/api/v2/torrents/add"))
        .respond_with(move |request: &wiremock::Request| {
            let engine = weak.upgrade().unwrap();
            let task = only_task(&engine);
            assert_eq!(task.state, DownloadTaskState::Submitting);
            assert!(engine
                .db
                .has_claim(&format!("download:{}", task.release_id))
                .unwrap());
            let fields: HashMap<_, _> = url::form_urlencoded::parse(&request.body)
                .into_owned()
                .collect();
            assert_eq!(fields.get("tags"), task.reference.as_ref());
            assert_eq!(fields.get("category").unwrap(), "moviepilot");
            ResponseTemplate::new(200).set_body_string("Ok.")
        })
        .expect(1)
        .mount(&server)
        .await;
    engine.submit(&release, None).await.unwrap();
    let task = only_task(&engine);
    assert_eq!(task.state, DownloadTaskState::Awaiting);
    assert!(task.info_hash.is_none());
    let reference = task.reference.unwrap();
    drop(engine);
    let engine = Engine::with_vault(dir.path(), vault.clone()).unwrap();
    let data = snapshot(&server).await;
    let source = dir.path().join("A.Film.2026.1080p.WEB-DL.mkv");
    fs::write(&source, b"video-content").unwrap();
    let mut remote = torrent(HASH, "uploading", 1.0, Some(&reference));
    remote["content_path"] = json!(source.to_string_lossy());
    *data.lock().unwrap() = (200, json!([remote]));
    engine.reconcile_downloads().await.unwrap();
    engine.reconcile_downloads().await.unwrap();
    assert_eq!(only_task(&engine).state, DownloadTaskState::Completed);
    assert_eq!(
        engine
            .db
            .list::<Notification>("notifications")
            .unwrap()
            .len(),
        1
    );
    let plan = engine.preview_organization(HASH, media()).await.unwrap();
    let mut other_media = media();
    other_media.id = 43;
    other_media.title = "Another Film".into();
    let stale_plan = engine
        .preview_organization(HASH, other_media)
        .await
        .unwrap();
    // Identification is committed only when the user confirms organization.
    assert!(only_task(&engine).media.is_none());
    // A delayed snapshot must not overwrite organization links committed during its request.
    let entered = Arc::new(AtomicBool::new(false));
    let signal = entered.clone();
    let delayed = data.clone();
    Mock::given(method("GET"))
        .and(path("/api/v2/torrents/info"))
        .respond_with(move |_: &wiremock::Request| {
            signal.store(true, Ordering::SeqCst);
            ResponseTemplate::new(200)
                .set_body_json(delayed.lock().unwrap().1.clone())
                .set_delay(Duration::from_millis(150))
        })
        .with_priority(1)
        .mount(&server)
        .await;
    let runner = engine.clone();
    let checking = tokio::spawn(async move { runner.reconcile_downloads().await });
    tokio::time::timeout(Duration::from_secs(3), async {
        while !entered.load(Ordering::SeqCst) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    engine.execute_organization(&plan.id).await.unwrap();
    checking.await.unwrap().unwrap();
    let task = only_task(&engine);
    assert_eq!(task.media.as_ref().unwrap().id, 42);
    assert_eq!(task.library_item_ids.len(), 1);
    assert!(task.organized_at.is_some());
    assert!(engine
        .db
        .get::<LibraryItem>("library", &task.library_item_ids[0])
        .unwrap()
        .is_some());
    assert_eq!(fs::read(source).unwrap(), b"video-content");
    let events = engine
        .db
        .write(|tx| tx.scan_events_after(0, None, 10_000))
        .unwrap();
    let payload = events
        .iter()
        .find(|(event, _)| {
            matches!(
                event.kind,
                moviepilot_core::models::WorkflowEventKind::DownloadCompleted
            )
        })
        .and_then(|(_, payload)| payload.clone())
        .unwrap();
    assert_eq!(payload["download"]["torrent_hash"], HASH);
    assert!(
        payload["download"]["media"].is_null(),
        "Later organization must not relabel the completion snapshot"
    );
    assert!(!payload.to_string().contains("private-"));
    assert_eq!(
        events
            .iter()
            .filter(|(event, _)| {
                matches!(
                    event.kind,
                    moviepilot_core::models::WorkflowEventKind::DownloadCompleted
                )
            })
            .count(),
        1
    );
    assert_eq!(
        events
            .iter()
            .filter(|(event, _)| {
                matches!(
                    event.kind,
                    moviepilot_core::models::WorkflowEventKind::FilesOrganized
                )
            })
            .count(),
        1
    );
    // An older preview with a different title must fail before publishing files.
    assert_eq!(
        engine
            .execute_organization(&stale_plan.id)
            .await
            .unwrap_err()
            .code,
        "source_changed"
    );
    assert!(stale_plan
        .entries
        .iter()
        .all(|entry| !std::path::Path::new(&entry.destination).exists()));
    let after_stale_plan = only_task(&engine);
    assert_eq!(after_stale_plan.media.as_ref().unwrap().id, 42);
    assert_eq!(after_stale_plan.library_item_ids, task.library_item_ids);
    assert_eq!(after_stale_plan.organized_at, task.organized_at);
    let password = vault
        .0
        .lock()
        .unwrap()
        .get("qbittorrent_password")
        .unwrap()
        .clone();
    let serialized = serde_json::to_string(&engine.download_history().unwrap()).unwrap();
    assert!(!serialized.contains("private-url"));
    assert!(!serialized.contains("private-guid"));
    assert!(!serialized.contains(&password));
    use moviepilot_core::commands::CommandRequest;
    let remove = |confirmed| CommandRequest::RemoveDownloadHistory {
        task_id: task.id.clone(),
        confirmed,
    };
    assert_eq!(
        engine.execute(remove(false)).await.unwrap_err().code,
        "confirmation_required"
    );
    assert_eq!(
        engine
            .execute(CommandRequest::DownloadHistory)
            .await
            .unwrap()["tasks"][0]["id"],
        task.id
    );
    engine.execute(remove(true)).await.unwrap();
    drop(engine);
    let engine = Engine::with_vault(dir.path(), Arc::new(MemoryVault::default())).unwrap();
    let restored = only_task(&engine);
    assert_eq!(restored.media.as_ref().unwrap().id, 42);
    assert_eq!(restored.library_item_ids, task.library_item_ids);
    assert_eq!(restored.organized_at, task.organized_at);
    assert_eq!(
        engine
            .execute(CommandRequest::DownloadHistory)
            .await
            .unwrap()["tasks"],
        json!([])
    );
    let file: LibraryItem = engine
        .db
        .get("library", &restored.library_item_ids[0])
        .unwrap()
        .unwrap();
    assert_eq!(fs::read(file.path).unwrap(), b"video-content");
    assert!(engine
        .db
        .has_claim(&format!("download:{}", task.release_id))
        .unwrap());
}

#[tokio::test]
async fn hash_matching_rejects_conflicting_tags_and_detects_category_changes_and_missing_torrents()
{
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(dir.path(), &server, Arc::new(MemoryVault::default())).await;
    let release = search(&engine, &server, Some(HASH)).await;
    accept(&server, 1).await;
    engine.submit(&release, None).await.unwrap();
    let reference = only_task(&engine).reference.unwrap();
    let data = snapshot(&server).await;
    *data.lock().unwrap() = (
        200,
        json!([
            torrent(HASH, "downloading", 0.4, None),
            torrent(OTHER, "downloading", 0.2, Some(&reference))
        ]),
    );
    engine.reconcile_downloads().await.unwrap();
    assert_eq!(
        only_task(&engine).error_code.as_deref(),
        Some("download_identity")
    );
    *data.lock().unwrap() = (200, json!([torrent(HASH, "downloading", 0.4, None)]));
    engine.reconcile_downloads().await.unwrap();
    assert_eq!(only_task(&engine).state, DownloadTaskState::Downloading);
    let mut moved = torrent(HASH, "uploading", 1.0, None);
    moved["category"] = json!("other");
    *data.lock().unwrap() = (200, json!([moved]));
    engine.reconcile_downloads().await.unwrap();
    assert_eq!(only_task(&engine).state, DownloadTaskState::OutsideCategory);
    assert_eq!(
        engine
            .allow_download_retry(&only_task(&engine).id, true)
            .await
            .unwrap_err()
            .code,
        "download_present"
    );
    *data.lock().unwrap() = (200, json!([]));
    engine.reconcile_downloads().await.unwrap();
    assert_eq!(only_task(&engine).state, DownloadTaskState::Missing);
    assert!(engine.db.has_claim(&format!("download:{release}")).unwrap());
}

#[tokio::test]
async fn ambiguous_first_observations_do_not_create_acceptance_but_prior_acknowledgments_survive() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server, Arc::new(MemoryVault::default())).await;
    let release = search(&engine, &server, Some(HASH)).await;
    accept(&server, 1).await;
    engine.submit(&release, None).await.unwrap();
    let mut tagged = only_task(&engine);
    let acknowledged = tagged.accepted_at.clone().unwrap();
    let tag = tagged.reference.clone().unwrap();
    // A crash lost the response for one tag-only request while another intent
    // knew the info hash. One observed torrent can match both pieces of evidence.
    tagged.accepted_at = None;
    tagged.state = DownloadTaskState::Uncertain;
    tagged.info_hash = None;
    tagged.torrent_hash = None;
    let mut hashed = tagged.clone();
    hashed.id = uuid::Uuid::new_v4().to_string();
    hashed.release_id = "separate-uncertain-intent".into();
    hashed.reference = None;
    hashed.info_hash = Some(HASH.into());
    engine
        .db
        .put("download_tasks", &tagged.id, &tagged)
        .unwrap();
    engine
        .db
        .put("download_tasks", &hashed.id, &hashed)
        .unwrap();
    let data = snapshot(&server).await;
    *data.lock().unwrap() = (200, json!([torrent(HASH, "downloading", 0.25, Some(&tag))]));
    engine.reconcile_downloads().await.unwrap();
    for task in engine.download_history().unwrap().tasks {
        assert_eq!(task.state, DownloadTaskState::Uncertain);
        assert_eq!(task.error_code.as_deref(), Some("download_identity"));
        assert_eq!(
            task.accepted_at, None,
            "An ambiguous sighting is not acceptance"
        );
    }
    // Acknowledgment is historical evidence. Later ambiguous sightings must
    // neither manufacture acceptance for another intent nor erase that evidence.
    hashed.accepted_at = Some(acknowledged.clone());
    engine
        .db
        .put("download_tasks", &hashed.id, &hashed)
        .unwrap();
    engine.reconcile_downloads().await.unwrap();
    let tasks = engine.download_history().unwrap().tasks;
    assert_eq!(
        tasks
            .iter()
            .find(|task| task.id == hashed.id)
            .unwrap()
            .accepted_at
            .as_deref(),
        Some(acknowledged.as_str())
    );
    assert_eq!(
        tasks
            .iter()
            .find(|task| task.id == tagged.id)
            .unwrap()
            .accepted_at,
        None
    );
    // Once the competing intent is resolved, a unique observation can confirm
    // the remaining request without making another external torrent-add call.
    engine.db.delete("download_tasks", &hashed.id).unwrap();
    engine.reconcile_downloads().await.unwrap();
    let recovered = only_task(&engine);
    assert_eq!(recovered.state, DownloadTaskState::Downloading);
    assert!(recovered.accepted_at.is_some());
}

#[tokio::test]
async fn full_progress_during_checks_moves_errors_or_unknown_states_is_not_completion() {
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(dir.path(), &server, Arc::new(MemoryVault::default())).await;
    let release = search(&engine, &server, Some(HASH)).await;
    accept(&server, 1).await;
    engine.submit(&release, None).await.unwrap();
    let data = snapshot(&server).await;
    for (state, expected) in [
        ("checkingUP", DownloadTaskState::Checking),
        ("checkingResumeData", DownloadTaskState::Checking),
        ("moving", DownloadTaskState::Moving),
        ("missingFiles", DownloadTaskState::Error),
        ("error", DownloadTaskState::Error),
        ("futureState", DownloadTaskState::Uncertain),
        ("metaDL", DownloadTaskState::Downloading),
        ("pausedDL", DownloadTaskState::Paused),
    ] {
        *data.lock().unwrap() = (200, json!([torrent(HASH, state, 1.0, None)]));
        engine.reconcile_downloads().await.unwrap();
        assert_eq!(only_task(&engine).state, expected, "{state}");
        assert_eq!(
            engine
                .preview_organization(HASH, media())
                .await
                .unwrap_err()
                .code,
            "incomplete"
        );
    }
    for state in [
        "uploading",
        "stalledUP",
        "stoppedUP",
        "pausedUP",
        "forcedUP",
    ] {
        *data.lock().unwrap() = (200, json!([torrent(HASH, state, 1.0, None)]));
        engine.reconcile_downloads().await.unwrap();
        assert_eq!(only_task(&engine).state, DownloadTaskState::Completed);
    }
}

#[tokio::test]
async fn failed_or_malformed_snapshots_preserve_observations_and_claims() {
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(dir.path(), &server, Arc::new(MemoryVault::default())).await;
    let release = search(&engine, &server, Some(HASH)).await;
    accept(&server, 1).await;
    engine.submit(&release, None).await.unwrap();
    let data = snapshot(&server).await;
    *data.lock().unwrap() = (200, json!([torrent(HASH, "downloading", 0.5, None)]));
    engine.reconcile_downloads().await.unwrap();
    let before = only_task(&engine);
    let success = engine
        .download_history()
        .unwrap()
        .monitor
        .unwrap()
        .successful_at;
    for (status, body, code) in [
        (401, json!([]), "authentication"),
        (200, json!({"error":"not a snapshot"}), "download_response"),
        (
            200,
            json!([
                torrent(HASH, "downloading", 0.5, None),
                torrent(HASH, "downloading", 0.6, None)
            ]),
            "download_response",
        ),
        (
            200,
            json!([{"hash":HASH,"name":"Film","state":"uploading"}]),
            "download_response",
        ),
    ] {
        *data.lock().unwrap() = (status, body);
        assert_eq!(engine.reconcile_downloads().await.unwrap_err().code, code);
        let task = only_task(&engine);
        assert_eq!(task.state, before.state);
        assert_eq!(task.last_seen_at, before.last_seen_at);
        assert_eq!(task.progress, 0.5);
        let monitor = engine.download_history().unwrap().monitor.unwrap();
        assert_eq!(monitor.successful_at, success);
        assert_eq!(monitor.error_code.as_deref(), Some(code));
        assert!(engine.db.has_claim(&format!("download:{release}")).unwrap());
    }
}

#[tokio::test]
async fn unknown_identity_requires_binding_or_confirmed_absence_and_retired_attempts_stay_closed() {
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(dir.path(), &server, Arc::new(MemoryVault::default())).await;
    let release = search(&engine, &server, None).await;
    accept(&server, 2).await;
    engine.submit(&release, None).await.unwrap();
    let mut task = only_task(&engine);
    task.accepted_at = Some((chrono::Utc::now() - chrono::Duration::minutes(10)).to_rfc3339());
    engine.db.put("download_tasks", &task.id, &task).unwrap();
    let data = snapshot(&server).await;
    let mut same_name = torrent(HASH, "downloading", 0.25, None);
    same_name["name"] = json!(task.release_title);
    *data.lock().unwrap() = (200, json!([same_name]));
    engine.reconcile_downloads().await.unwrap();
    assert_eq!(only_task(&engine).state, DownloadTaskState::Unmatched);
    assert!(only_task(&engine).torrent_hash.is_none());
    assert_eq!(
        engine
            .allow_download_retry(&task.id, false)
            .await
            .unwrap_err()
            .code,
        "download_confirmation"
    );
    engine.bind_download(&task.id, HASH).await.unwrap();
    assert_eq!(only_task(&engine).state, DownloadTaskState::Downloading);
    assert_eq!(
        engine
            .allow_download_retry(&task.id, true)
            .await
            .unwrap_err()
            .code,
        "download_present"
    );
    *data.lock().unwrap() = (200, json!([]));
    engine.reconcile_downloads().await.unwrap();
    engine.allow_download_retry(&task.id, true).await.unwrap();
    assert!(!engine.db.has_claim(&format!("download:{release}")).unwrap());
    engine.submit(&release, None).await.unwrap();
    *data.lock().unwrap() = (200, json!([torrent(HASH, "uploading", 1.0, None)]));
    engine.reconcile_downloads().await.unwrap();
    let retired = engine
        .download_history()
        .unwrap()
        .tasks
        .into_iter()
        .find(|t| t.id == task.id)
        .unwrap();
    assert_eq!(retired.state, DownloadTaskState::Retired);
    assert!(engine.db.has_claim(&format!("download:{release}")).unwrap());
}

#[tokio::test]
async fn subscriptions_follow_download_state_and_review_without_losing_task_links() {
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(dir.path(), &server, Arc::new(MemoryVault::default())).await;
    let _release = search(&engine, &server, Some(HASH)).await;
    let weak = Arc::downgrade(&engine);
    Mock::given(method("POST"))
        .and(path("/api/v2/torrents/add"))
        .respond_with(move |_: &wiremock::Request| {
            let engine = weak.upgrade().unwrap();
            let record = engine.acquisitions().unwrap().remove(0);
            assert_eq!(record.state, AcquisitionState::Pending);
            let task: DownloadTask = engine
                .db
                .get("download_tasks", record.download_task_id.as_ref().unwrap())
                .unwrap()
                .unwrap();
            assert_eq!(task.state, DownloadTaskState::Submitting);
            let job: Job = engine.db.get("jobs", &task.id).unwrap().unwrap();
            assert_eq!(job.state, "running");
            ResponseTemplate::new(200).set_body_string("Ok.")
        })
        .expect(2)
        .mount(&server)
        .await;
    let sub:Subscription=serde_json::from_value(json!({"id":"","media":media(),"query":"A Film 2026","min_seeders":0,"required":"","excluded":"","interval_minutes":60,"enabled":true,"last_run":null})).unwrap();
    engine.save_subscription(sub).unwrap();
    engine.run_subscriptions(true).await.unwrap();
    let task = only_task(&engine);
    let acquired = engine.acquisitions().unwrap().remove(0);
    assert_eq!(acquired.download_task_id.as_deref(), Some(task.id.as_str()));
    assert_eq!(acquired.state, AcquisitionState::Submitted);
    let data = snapshot(&server).await;
    *data.lock().unwrap() = (200, json!([torrent(HASH, "uploading", 1.0, None)]));
    engine.reconcile_downloads().await.unwrap();
    *data.lock().unwrap() = (200, json!([]));
    engine.reconcile_downloads().await.unwrap();
    assert_eq!(
        engine.acquisitions().unwrap()[0].state,
        AcquisitionState::Uncertain
    );
    engine.run_subscriptions(true).await.unwrap();
    assert_eq!(engine.download_history().unwrap().tasks.len(), 1);
    engine.allow_download_retry(&task.id, true).await.unwrap();
    assert_eq!(
        engine.acquisitions().unwrap()[0].state,
        AcquisitionState::Ignored
    );
    engine.run_subscriptions(true).await.unwrap();
    assert_eq!(engine.download_history().unwrap().tasks.len(), 2);
    assert_ne!(
        engine.acquisitions().unwrap()[0]
            .download_task_id
            .as_deref(),
        Some(task.id.as_str())
    );
}

#[tokio::test]
async fn restart_recovers_submission_intent_and_does_not_repeat_post() {
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let vault = Arc::new(MemoryVault::default());
    let engine = setup(dir.path(), &server, vault.clone()).await;
    let release = search(&engine, &server, Some(HASH)).await;
    accept(&server, 1).await;
    engine.submit(&release, None).await.unwrap();
    let mut task = only_task(&engine);
    task.state = DownloadTaskState::Submitting;
    task.accepted_at = None;
    engine.db.put("download_tasks", &task.id, &task).unwrap();
    engine
        .db
        .update::<Job>("jobs", &task.id, |job| job.state = "running".into())
        .unwrap();
    drop(engine);
    let engine = Engine::with_vault(dir.path(), vault).unwrap();
    assert_eq!(only_task(&engine).state, DownloadTaskState::Uncertain);
    assert_eq!(
        engine
            .db
            .get::<Job>("jobs", &task.id)
            .unwrap()
            .unwrap()
            .state,
        "interrupted"
    );
    assert!(engine.db.has_claim(&format!("download:{release}")).unwrap());
    let data = snapshot(&server).await;
    *data.lock().unwrap() = (200, json!([torrent(HASH, "downloading", 0.25, None)]));
    engine.reconcile_downloads().await.unwrap();
    assert_eq!(only_task(&engine).state, DownloadTaskState::Downloading);
}

#[tokio::test]
async fn downloader_address_changes_cannot_match_or_release_an_old_servers_claim() {
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(dir.path(), &server, Arc::new(MemoryVault::default())).await;
    let release = search(&engine, &server, Some(HASH)).await;
    accept(&server, 1).await;
    engine.submit(&release, None).await.unwrap();
    let task = only_task(&engine);
    let other = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v2/auth/login"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
        .mount(&other)
        .await;
    let data = snapshot(&other).await;
    *data.lock().unwrap() = (200, json!([torrent(HASH, "uploading", 1.0, None)]));
    let mut settings = engine.settings().unwrap();
    settings.qbittorrent_url = other.uri();
    engine.save_settings(settings.clone()).unwrap();
    engine.reconcile_downloads().await.unwrap();
    assert_eq!(
        only_task(&engine).state,
        DownloadTaskState::ConnectionChanged
    );
    assert_eq!(
        engine.bind_download(&task.id, HASH).await.unwrap_err().code,
        "download_connection_changed"
    );
    assert_eq!(
        engine
            .allow_download_retry(&task.id, true)
            .await
            .unwrap_err()
            .code,
        "download_connection_changed"
    );
    assert!(engine.db.has_claim(&format!("download:{release}")).unwrap());
    let original = snapshot(&server).await;
    *original.lock().unwrap() = (200, json!([torrent(HASH, "uploading", 1.0, None)]));
    settings.qbittorrent_url = server.uri();
    engine.save_settings(settings).unwrap();
    engine.reconcile_downloads().await.unwrap();
    assert_eq!(only_task(&engine).state, DownloadTaskState::Completed);
}

#[tokio::test]
async fn definite_failures_release_claims_but_ambiguous_writes_preserve_the_journal() {
    for (login, add, body, expected, claimed) in [
        (401, 200, "Ok.", DownloadTaskState::Failed, false),
        (200, 400, "Rejected", DownloadTaskState::Failed, false),
        (200, 200, "Fails.", DownloadTaskState::Failed, false),
        (200, 500, "", DownloadTaskState::Uncertain, true),
    ] {
        let dir = tempdir().unwrap();
        let server = MockServer::start().await;
        let engine = setup(dir.path(), &server, Arc::new(MemoryVault::default())).await;
        if login != 200 {
            Mock::given(method("POST"))
                .and(path("/api/v2/auth/login"))
                .respond_with(ResponseTemplate::new(login))
                .with_priority(1)
                .mount(&server)
                .await;
        }
        Mock::given(method("POST"))
            .and(path("/api/v2/torrents/add"))
            .respond_with(ResponseTemplate::new(add).set_body_string(body))
            .expect(if login == 200 { 1 } else { 0 })
            .mount(&server)
            .await;
        let release = search(&engine, &server, Some(HASH)).await;
        assert!(engine.submit(&release, None).await.is_err());
        let task = only_task(&engine);
        assert_eq!(task.state, expected);
        assert_eq!(
            engine.db.has_claim(&format!("download:{release}")).unwrap(),
            claimed
        );
        assert_eq!(
            engine
                .db
                .get::<Job>("jobs", &task.id)
                .unwrap()
                .unwrap()
                .state,
            "failed"
        );
    }
}

#[tokio::test]
async fn legacy_acquisitions_share_an_imported_task_but_keep_explicit_episode_scope_review() {
    use sha2::{Digest, Sha256};
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let vault = Arc::new(MemoryVault::default());
    let engine = setup(dir.path(), &server, vault.clone()).await;
    drop(engine);
    let db = moviepilot_core::db::Database::open(&dir.path().join("moviepilot.db")).unwrap();
    let release = hex::encode(Sha256::digest(format!("btih:{HASH}").as_bytes()));
    for (id, scope, state) in [
        ("legacy", json!({"kind":"legacy"}), "uncertain"),
        (
            "episode",
            json!({"kind":"episodes","season":1,"episodes":[1]}),
            "submitted",
        ),
    ] {
        let body = json!({"id":id,"subscription_id":"tv:42:1","media_id":42,"media_kind":"tv","release_id":release,"release_title":"A Show S01E01 1080p WEB-DL","scope":scope,"recognition":{"title":"A Show","year":null,"season":1,"episodes":[1],"resolution":1080,"source":"webdl","proper":false},"state":state,"error_code":null,"created_at":"2026-10-20T00:00:00Z"});
        db.put("subscription_acquisitions", id, &body).unwrap();
    }
    assert!(db.claim(&format!("download:{release}")).unwrap());
    drop(db);
    let engine = Engine::with_vault(dir.path(), vault.clone()).unwrap();
    assert_eq!(engine.download_history().unwrap().tasks.len(), 1);
    let records = engine.acquisitions().unwrap();
    assert_eq!(records[0].download_task_id, records[1].download_task_id);
    let data = snapshot(&server).await;
    *data.lock().unwrap() = (200, json!([torrent(HASH, "uploading", 1.0, None)]));
    engine.reconcile_downloads().await.unwrap();
    let records = engine.acquisitions().unwrap();
    assert_eq!(
        records.iter().find(|a| a.id == "legacy").unwrap().state,
        AcquisitionState::Uncertain
    );
    assert_eq!(
        records.iter().find(|a| a.id == "episode").unwrap().state,
        AcquisitionState::Submitted
    );
    engine
        .resolve_acquisition_with_scope(
            "legacy",
            true,
            Some(AcquisitionScope::Episodes {
                season: 1,
                episodes: vec![2],
            }),
        )
        .unwrap();
    engine.reconcile_downloads().await.unwrap();
    *data.lock().unwrap() = (200, json!([]));
    engine.reconcile_downloads().await.unwrap();
    engine.resolve_acquisition("legacy", false).unwrap();
    engine.reconcile_downloads().await.unwrap();
    assert!(engine
        .acquisitions()
        .unwrap()
        .iter()
        .all(|record| record.state == AcquisitionState::Ignored));
    assert!(!engine.db.has_claim(&format!("download:{release}")).unwrap());
    drop(engine);
    let engine = Engine::with_vault(dir.path(), vault).unwrap();
    assert_eq!(engine.download_history().unwrap().tasks.len(), 1);
    assert_eq!(only_task(&engine).state, DownloadTaskState::Retired);
}
