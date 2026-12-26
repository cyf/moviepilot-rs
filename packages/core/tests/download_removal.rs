use moviepilot_core::{models::*, vault::Vault, AppError, Engine, Result};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, Weak},
    time::Duration,
};
use tempfile::{tempdir, TempDir};
use wiremock::{
    matchers::{method, path},
    Mock, MockServer, ResponseTemplate,
};

const HASH: &str = "abcdefabcdefabcdefabcdefabcdefabcdefabcd";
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
struct State {
    snapshot: Value,
    snapshot_status: u16,
    delete_status: u16,
    disappear: bool,
    delay: Duration,
    writes: Vec<HashMap<String, String>>,
    engine: Weak<Engine>,
}
struct Fixture {
    root: TempDir,
    server: MockServer,
    vault: Arc<MemoryVault>,
    engine: Arc<Engine>,
    state: Arc<Mutex<State>>,
}
impl Fixture {
    async fn new() -> Self {
        let root = tempdir().unwrap();
        let server = MockServer::start().await;
        let vault = Arc::new(MemoryVault::default());
        let engine = Engine::with_vault(root.path(), vault.clone()).unwrap();
        let mut settings = engine.settings().unwrap();
        settings.qbittorrent_url = server.uri();
        settings.prowlarr_url = server.uri();
        engine.save_settings(settings).unwrap();
        let password = uuid::Uuid::new_v4().simple().to_string();
        engine
            .set_secret("qbittorrent_password", &password)
            .unwrap();
        engine
            .set_secret("prowlarr_key", "isolated-fixture-only")
            .unwrap();
        Mock::given(method("POST"))
            .and(path("/api/v2/auth/login"))
            .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/api/v2/torrents/add"))
            .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
            .mount(&server)
            .await;
        Mock::given(method("GET")).and(path("/api/v1/search"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([{"guid":"opaque", "title":"A Film 2026 1080p", "indexer":"Fixture", "downloadUrl":format!("magnet:?xt=urn:btih:{HASH}"), "protocol":"torrent", "seeders":5, "size":1024}]))).mount(&server).await;
        let state = Arc::new(Mutex::new(State {
            snapshot: json!([{"hash":HASH,"name":"A Film 电影.mkv","progress":0.5,"state":"downloading","size":1024,"content_path":"/remote/A Film 电影.mkv","category":"moviepilot","tags":"one,two"}]),
            snapshot_status: 200,
            delete_status: 200,
            disappear: true,
            delay: Duration::ZERO,
            writes: vec![],
            engine: Arc::downgrade(&engine),
        }));
        let read = state.clone();
        Mock::given(method("GET"))
            .and(path("/api/v2/torrents/info"))
            .respond_with(move |_: &wiremock::Request| {
                let s = read.lock().unwrap();
                ResponseTemplate::new(s.snapshot_status).set_body_json(s.snapshot.clone())
            })
            .mount(&server)
            .await;
        let write = state.clone();
        Mock::given(method("POST"))
            .and(path("/api/v2/torrents/delete"))
            .respond_with(move |request: &wiremock::Request| {
                let mut s = write.lock().unwrap();
                if let Some(engine) = s.engine.upgrade() {
                    let history = engine.download_removals(1).unwrap();
                    assert_eq!(history.items[0].state, DownloadRemovalState::Removing);
                    for task in engine
                        .download_history()
                        .unwrap()
                        .tasks
                        .iter()
                        .filter(|t| t.torrent_hash.as_deref() == Some(HASH))
                    {
                        assert_eq!(task.state, DownloadTaskState::Uncertain);
                        assert_eq!(task.error_code.as_deref(), Some("download_removal_review"));
                        assert!(engine
                            .db
                            .has_claim(&format!("download:{}", task.release_id))
                            .unwrap());
                    }
                }
                s.writes.push(
                    url::form_urlencoded::parse(&request.body)
                        .into_owned()
                        .collect(),
                );
                if s.delete_status == 200 && s.disappear {
                    let hashes = s
                        .writes
                        .last()
                        .and_then(|form| form.get("hashes"))
                        .cloned()
                        .unwrap_or_default();
                    let removed: Vec<_> = hashes.split('|').map(str::to_ascii_lowercase).collect();
                    if let Some(items) = s.snapshot.as_array_mut() {
                        items.retain(|item| {
                            item["hash"].as_str().is_none_or(|hash| {
                                !removed
                                    .iter()
                                    .any(|removed| removed == &hash.to_ascii_lowercase())
                            })
                        });
                    }
                }
                ResponseTemplate::new(s.delete_status).set_delay(s.delay)
            })
            .mount(&server)
            .await;
        Self {
            root,
            server,
            vault,
            engine,
            state,
        }
    }
    async fn tracked(&self) -> DownloadTask {
        let release = self.engine.search("A Film").await.unwrap().remove(0);
        self.engine.submit(&release.guid, None).await.unwrap();
        self.engine.reconcile_downloads().await.unwrap();
        self.task()
    }
    fn task(&self) -> DownloadTask {
        self.engine.download_history().unwrap().tasks.remove(0)
    }
    fn writes(&self) -> usize {
        self.state.lock().unwrap().writes.len()
    }
    async fn preview(&self) -> DownloadRemovalPreview {
        self.engine.preview_download_removal(HASH).await.unwrap()
    }
    async fn confirm(&self, preview: &DownloadRemovalPreview, delete: bool) -> DownloadRemoval {
        self.engine
            .confirm_download_removal(&preview.id, delete, true, delete)
            .await
            .unwrap()
    }
}

#[tokio::test]
async fn keep_files_journals_before_post_is_idempotent_and_retains_claims_until_explicit_retry() {
    let f = Fixture::new().await;
    let task = f.tracked().await;
    let acquisition = json!({"id":"acquisition","subscription_id":"movie:42","media_id":42,"media_kind":"movie","release_id":task.release_id,"release_title":"A Film","scope":{"kind":"movie"},"recognition":moviepilot_core::recognize::recognize("A Film 2026 1080p"),"state":"submitted","error_code":null,"created_at":task.created_at,"download_task_id":task.id});
    f.engine
        .db
        .put("subscription_acquisitions", "acquisition", &acquisition)
        .unwrap();
    let preview = f.preview().await;
    assert_eq!(preview.download.hash, HASH);
    assert!(preview.delete_files_supported);
    assert_eq!(f.writes(), 0);
    assert_eq!(f.engine.download_removals(1).unwrap().total, 0);
    let record = f.confirm(&preview, false).await;
    assert_eq!(record.state, DownloadRemovalState::Removed);
    assert!(!record.delete_files);
    assert_eq!(f.task().state, DownloadTaskState::Missing);
    assert_eq!(f.task().error_code.as_deref(), Some("download_removed"));
    assert_eq!(
        f.state.lock().unwrap().writes[0]
            .get("deleteFiles")
            .unwrap(),
        "false"
    );
    assert_eq!(
        f.state.lock().unwrap().writes[0].get("hashes").unwrap(),
        HASH
    );
    f.engine.reconcile_downloads().await.unwrap();
    assert_eq!(f.task().error_code.as_deref(), Some("download_removed"));
    let acquisition: SubscriptionAcquisition = f
        .engine
        .db
        .get("subscription_acquisitions", "acquisition")
        .unwrap()
        .unwrap();
    assert_eq!(acquisition.state, AcquisitionState::Uncertain);
    assert!(f
        .engine
        .db
        .has_claim(&format!("download:{}", task.release_id))
        .unwrap());
    assert_eq!(f.confirm(&preview, false).await.id, record.id);
    assert_eq!(
        f.engine
            .confirm_download_removal(&preview.id, true, true, true)
            .await
            .unwrap_err()
            .code,
        "download_removal_changed"
    );
    assert_eq!(f.writes(), 1);
    f.engine.allow_download_retry(&task.id, true).await.unwrap();
    f.engine.reconcile_downloads().await.unwrap();
    assert_eq!(f.task().state, DownloadTaskState::Retired);
    assert!(!f
        .engine
        .db
        .has_claim(&format!("download:{}", task.release_id))
        .unwrap());
    let acquisition: SubscriptionAcquisition = f
        .engine
        .db
        .get("subscription_acquisitions", "acquisition")
        .unwrap()
        .unwrap();
    assert_eq!(acquisition.state, AcquisitionState::Ignored);
}

#[tokio::test]
async fn source_deletion_requires_separate_confirmation_and_explicit_wire_flag() {
    let f = Fixture::new().await;
    let p = f.preview().await;
    for (delete, confirmed, files) in [
        (false, false, false),
        (true, true, false),
        (true, false, true),
    ] {
        assert_eq!(
            f.engine
                .confirm_download_removal(&p.id, delete, confirmed, files)
                .await
                .unwrap_err()
                .code,
            "download_removal_confirmation"
        );
    }
    assert_eq!(f.writes(), 0);
    assert!(f.confirm(&p, true).await.delete_files);
    assert_eq!(
        f.state.lock().unwrap().writes[0]
            .get("deleteFiles")
            .unwrap(),
        "true"
    );
}

#[tokio::test]
async fn changed_identity_or_task_bindings_rejects_without_delete() {
    for (field, value) in [
        ("name", json!("Renamed")),
        ("content_path", json!("/other")),
        ("size", json!(2048)),
        ("category", json!("other")),
        ("tags", json!("three")),
    ] {
        let f = Fixture::new().await;
        let p = f.preview().await;
        f.state.lock().unwrap().snapshot[0][field] = value;
        assert_eq!(
            f.engine
                .confirm_download_removal(&p.id, false, true, false)
                .await
                .unwrap_err()
                .code,
            "download_removal_changed"
        );
        assert_eq!(f.writes(), 0);
    }
    let f = Fixture::new().await;
    let p = f.preview().await;
    f.tracked().await;
    assert_eq!(
        f.engine
            .confirm_download_removal(&p.id, false, true, false)
            .await
            .unwrap_err()
            .code,
        "download_removal_changed"
    );
    assert_eq!(f.writes(), 0);
}

#[tokio::test]
async fn progress_and_tag_order_changes_do_not_invalidate_review() {
    let f = Fixture::new().await;
    let p = f.preview().await;
    {
        let mut s = f.state.lock().unwrap();
        s.snapshot[0]["progress"] = json!(1.0);
        s.snapshot[0]["state"] = json!("uploading");
        s.snapshot[0]["tags"] = json!("two, one");
    }
    assert_eq!(
        f.confirm(&p, false).await.state,
        DownloadRemovalState::Removed
    );
}

#[tokio::test]
async fn connection_or_account_change_rejects_before_authentication() {
    for change_url in [true, false] {
        let f = Fixture::new().await;
        let p = f.preview().await;
        let before = f.server.received_requests().await.unwrap().len();
        let mut settings = f.engine.settings().unwrap();
        if change_url {
            settings.qbittorrent_url = "http://127.0.0.1:1".into();
        } else {
            settings.qbittorrent_username = "other-user".into();
        }
        f.engine.save_settings(settings).unwrap();
        assert_eq!(
            f.engine
                .confirm_download_removal(&p.id, false, true, false)
                .await
                .unwrap_err()
                .code,
            "download_removal_connection"
        );
        assert_eq!(f.server.received_requests().await.unwrap().len(), before);
        assert_eq!(f.writes(), 0);
    }
}

#[tokio::test]
async fn invalid_input_discard_quota_and_restart_previews_never_write() {
    let f = Fixture::new().await;
    for hash in ["", "all", "abc", "111111111111111111111111111111111111111g"] {
        assert_eq!(
            f.engine
                .preview_download_removal(hash)
                .await
                .unwrap_err()
                .code,
            "validation"
        );
    }
    assert!(f.server.received_requests().await.unwrap().is_empty());
    let mut previews = vec![];
    for _ in 0..8 {
        previews.push(f.preview().await);
    }
    assert_eq!(
        f.engine
            .preview_download_removal(HASH)
            .await
            .unwrap_err()
            .code,
        "download_removal_limit"
    );
    f.engine.discard_download_removal(&previews[0].id).unwrap();
    assert_eq!(
        f.engine
            .confirm_download_removal(&previews[0].id, false, true, false)
            .await
            .unwrap_err()
            .code,
        "download_removal_expired"
    );
    f.preview().await;
    let restarted = Engine::with_vault(f.root.path(), f.vault.clone()).unwrap();
    assert_eq!(
        restarted
            .confirm_download_removal(&previews[1].id, false, true, false)
            .await
            .unwrap_err()
            .code,
        "download_removal_expired"
    );
    assert_eq!(f.writes(), 0);
}

#[tokio::test]
async fn still_present_and_failed_writes_require_observation_without_automatic_replay() {
    for status in [200, 500, 302] {
        let f = Fixture::new().await;
        f.tracked().await;
        {
            let mut s = f.state.lock().unwrap();
            s.disappear = false;
            s.delete_status = status;
        }
        let p = f.preview().await;
        let record = f.confirm(&p, false).await;
        assert_eq!(record.state, DownloadRemovalState::Review);
        assert_eq!(f.task().state, DownloadTaskState::Uncertain);
        assert_eq!(
            f.confirm(&p, false).await.state,
            DownloadRemovalState::Review
        );
        assert_eq!(
            f.engine
                .check_download_removal(&record.id)
                .await
                .unwrap()
                .state,
            DownloadRemovalState::Review
        );
        f.state.lock().unwrap().snapshot = json!([]);
        assert_eq!(
            f.engine
                .check_download_removal(&record.id)
                .await
                .unwrap()
                .state,
            DownloadRemovalState::Removed
        );
        assert_eq!(f.task().state, DownloadTaskState::Missing);
        assert_eq!(f.writes(), 1);
    }
}

#[tokio::test]
async fn definite_authentication_rejection_restores_task_without_releasing_claim() {
    let f = Fixture::new().await;
    let task = f.tracked().await;
    f.state.lock().unwrap().delete_status = 403;
    let p = f.preview().await;
    let result = f.confirm(&p, false).await;
    assert_eq!(result.state, DownloadRemovalState::Failed);
    assert_eq!(f.task().state, task.state);
    assert!(f
        .engine
        .db
        .has_claim(&format!("download:{}", task.release_id))
        .unwrap());
    f.engine.reconcile_downloads().await.unwrap();
    assert_eq!(f.task().state, task.state);
    f.engine.check_download_removal(&result.id).await.unwrap();
    assert_eq!(f.writes(), 1);
}

#[tokio::test]
async fn changed_connection_and_failed_observations_leave_uncertain_task_and_never_replay() {
    let f = Fixture::new().await;
    f.tracked().await;
    f.state.lock().unwrap().disappear = false;
    let p = f.preview().await;
    let result = f.confirm(&p, false).await;
    f.state.lock().unwrap().snapshot_status = 401;
    let checked = f.engine.check_download_removal(&result.id).await.unwrap();
    assert_eq!(checked.state, DownloadRemovalState::Review);
    assert_eq!(checked.error_code.as_deref(), Some("authentication"));
    let before = f.server.received_requests().await.unwrap().len();
    let mut settings = f.engine.settings().unwrap();
    settings.qbittorrent_username = "other".into();
    f.engine.save_settings(settings).unwrap();
    assert_eq!(
        f.engine
            .check_download_removal(&result.id)
            .await
            .unwrap()
            .error_code
            .as_deref(),
        Some("download_removal_connection")
    );
    assert_eq!(f.server.received_requests().await.unwrap().len(), before);
    assert_eq!(f.writes(), 1);
}

#[tokio::test]
async fn abort_after_journal_recovers_to_review_without_replaying_and_holds_gates() {
    let f = Fixture::new().await;
    f.tracked().await;
    {
        let mut s = f.state.lock().unwrap();
        s.delay = Duration::from_secs(2);
        s.disappear = false;
    }
    let p = f.preview().await;
    let runner = f.engine.clone();
    let id = p.id.clone();
    let running = tokio::spawn(async move {
        runner
            .confirm_download_removal(&id, false, true, false)
            .await
    });
    tokio::time::timeout(Duration::from_secs(3), async {
        while f.writes() == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(
        f.engine
            .preview_download_removal(HASH)
            .await
            .unwrap_err()
            .code,
        "busy"
    );
    assert_eq!(
        f.engine.reconcile_downloads().await.unwrap_err().code,
        "busy"
    );
    running.abort();
    assert!(running.await.unwrap_err().is_cancelled());
    assert_eq!(
        f.engine.download_removals(1).unwrap().items[0].state,
        DownloadRemovalState::Removing
    );
    let restarted = Engine::with_vault(f.root.path(), f.vault.clone()).unwrap();
    assert_eq!(
        restarted.download_removals(1).unwrap().items[0].state,
        DownloadRemovalState::Review
    );
    assert_eq!(
        restarted.download_removals(1).unwrap().items[0]
            .error_code
            .as_deref(),
        Some("download_removal_interrupted")
    );
    restarted.reconcile_downloads().await.unwrap();
    assert_eq!(
        restarted.download_history().unwrap().tasks[0].state,
        DownloadTaskState::Uncertain
    );
    assert_eq!(
        restarted
            .confirm_download_removal(&p.id, false, true, false)
            .await
            .unwrap()
            .state,
        DownloadRemovalState::Review
    );
    assert_eq!(
        restarted.check_download_removal(&p.id).await.unwrap().state,
        DownloadRemovalState::Review
    );
    assert_eq!(f.writes(), 1);
}

#[tokio::test]
async fn atomic_intent_failure_rolls_back_task_and_prevents_external_write() {
    let f = Fixture::new().await;
    let task = f.tracked().await;
    let p = f.preview().await;
    f.engine
        .db
        .inject_failure(Some(moviepilot_core::db::WriteFailure {
            reject_put: Some(("download_tasks".into(), None)),
            ..Default::default()
        }));
    assert!(f
        .engine
        .confirm_download_removal(&p.id, false, true, false)
        .await
        .is_err());
    assert_eq!(f.writes(), 0);
    assert_eq!(f.engine.download_removals(1).unwrap().total, 0);
    assert_eq!(f.task().state, task.state);
    f.engine.db.inject_failure(None);
    assert_eq!(
        f.confirm(&p, false).await.state,
        DownloadRemovalState::Removed
    );
}

#[tokio::test]
async fn failed_checkpoint_after_external_write_retains_intent_and_can_only_observe() {
    let f = Fixture::new().await;
    f.tracked().await;
    f.state.lock().unwrap().delay = Duration::from_secs(2);
    let p = f.preview().await;
    let engine = f.engine.clone();
    let preview_id = p.id.clone();
    let handle = tokio::spawn(async move {
        engine
            .confirm_download_removal(&preview_id, false, true, false)
            .await
    });
    for _ in 0..200 {
        if f.writes() == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    f.engine
        .db
        .inject_failure(Some(moviepilot_core::db::WriteFailure {
            reject_put: Some(("download_removals".into(), None)),
            ..Default::default()
        }));
    assert!(handle.await.unwrap().is_err());
    assert_eq!(f.writes(), 1);
    assert_eq!(f.task().state, DownloadTaskState::Uncertain);
    assert_eq!(
        f.engine.download_removals(1).unwrap().items[0].state,
        DownloadRemovalState::Removing
    );
    assert_eq!(
        f.confirm(&p, false).await.state,
        DownloadRemovalState::Removing
    );
    assert_eq!(f.writes(), 1);
    f.engine.db.inject_failure(None);
    assert_eq!(
        f.engine.check_download_removal(&p.id).await.unwrap().state,
        DownloadRemovalState::Removed
    );
    assert_eq!(f.task().state, DownloadTaskState::Missing);
    assert_eq!(f.writes(), 1);
}

#[tokio::test]
async fn older_outcome_check_cannot_override_newer_removal_or_reconciliation() {
    let f = Fixture::new().await;
    f.tracked().await;
    f.state.lock().unwrap().disappear = false;
    let first = f.confirm(&f.preview().await, false).await;
    assert_eq!(first.state, DownloadRemovalState::Review);
    f.state.lock().unwrap().disappear = true;
    let second = f.confirm(&f.preview().await, false).await;
    assert_eq!(second.state, DownloadRemovalState::Removed);
    f.state.lock().unwrap().snapshot = json!([{"hash":HASH,"name":"Returned torrent","progress":1,"state":"uploading","category":"moviepilot"}]);
    assert_eq!(
        f.engine
            .check_download_removal(&first.id)
            .await
            .unwrap()
            .state,
        DownloadRemovalState::Review
    );
    assert_eq!(f.task().state, DownloadTaskState::Missing);
    f.engine.reconcile_downloads().await.unwrap();
    assert_eq!(f.task().error_code.as_deref(), Some("download_removed"));
    assert_eq!(f.writes(), 2);
}

#[tokio::test]
async fn history_is_paged_and_validates_bounds() {
    let f = Fixture::new().await;
    f.state.lock().unwrap().disappear = false;
    for _ in 0..22 {
        f.confirm(&f.preview().await, false).await;
    }
    let first = f.engine.download_removals(1).unwrap();
    let second = f.engine.download_removals(2).unwrap();
    assert_eq!(first.total, 22);
    assert_eq!(first.items.len(), 20);
    assert_eq!(second.items.len(), 2);
    assert!(first
        .items
        .iter()
        .all(|a| second.items.iter().all(|b| a.id != b.id)));
    assert!(f.engine.download_removals(3).unwrap().items.is_empty());
    for page in [0, 501, u32::MAX] {
        assert_eq!(
            f.engine.download_removals(page).unwrap_err().code,
            "validation"
        );
    }
}

#[tokio::test]
async fn malformed_observation_after_accepted_removal_requires_review() {
    let f = Fixture::new().await;
    f.tracked().await;
    let p = f.preview().await;
    let state = f.state.clone();
    Mock::given(method("POST"))
        .and(path("/api/v2/torrents/delete"))
        .respond_with(move |request: &wiremock::Request| {
            let mut s = state.lock().unwrap();
            s.writes.push(
                url::form_urlencoded::parse(&request.body)
                    .into_owned()
                    .collect(),
            );
            s.snapshot = json!({"invalid":"snapshot"});
            ResponseTemplate::new(200)
        })
        .with_priority(1)
        .mount(&f.server)
        .await;
    let record = f.confirm(&p, false).await;
    assert_eq!(record.state, DownloadRemovalState::Review);
    assert_eq!(record.error_code.as_deref(), Some("download_response"));
    assert_eq!(f.task().state, DownloadTaskState::Uncertain);
    f.state.lock().unwrap().snapshot = json!([]);
    assert_eq!(
        f.engine
            .check_download_removal(&record.id)
            .await
            .unwrap()
            .state,
        DownloadRemovalState::Removed
    );
    assert_eq!(f.writes(), 1);
}

#[tokio::test]
async fn timed_out_provider_removal_is_a_single_write() {
    use moviepilot_core::providers::{qbittorrent::Qbittorrent, DownloadProvider};
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v2/torrents/delete"))
        .respond_with(ResponseTemplate::new(200).set_delay(Duration::from_millis(500)))
        .expect(1)
        .mount(&server)
        .await;
    let provider = Qbittorrent {
        client: reqwest::Client::builder()
            .timeout(Duration::from_millis(250))
            .build()
            .unwrap(),
        base: server.uri(),
    };
    assert!(provider.remove(HASH, false).await.is_err());
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
}

#[tokio::test]
async fn explicit_binding_cannot_reactivate_an_uncertain_or_removed_attempt() {
    for disappear in [false, true] {
        let f = Fixture::new().await;
        let task = f.tracked().await;
        f.state.lock().unwrap().disappear = disappear;
        let p = f.preview().await;
        f.confirm(&p, false).await;
        let before = f.server.received_requests().await.unwrap().len();
        let state = f.task().state;
        let error = f.engine.bind_download(&task.id, HASH).await.unwrap_err();
        assert_eq!(
            error.code,
            if disappear {
                "download_removed"
            } else {
                "download_removal_review"
            }
        );
        assert_eq!(f.task().state, state);
        assert_eq!(f.server.received_requests().await.unwrap().len(), before);
        assert!(f
            .engine
            .db
            .has_claim(&format!("download:{}", task.release_id))
            .unwrap());
    }
}

#[tokio::test]
async fn batch_removal_keeps_present_torrents_skips_changed_ones_and_does_not_replay() {
    let f = Fixture::new().await;
    let second = "b".repeat(40);
    let missing = "c".repeat(40);
    {
        let mut state = f.state.lock().unwrap();
        let mut second_item = state.snapshot[0].clone();
        second_item["hash"] = json!(second);
        second_item["name"] = json!("Second.mkv");
        second_item["content_path"] = json!("/remote/Second.mkv");
        second_item["size"] = json!(2048);
        state.snapshot.as_array_mut().unwrap().push(second_item);
    }
    let preview = f
        .engine
        .preview_download_removal_batch(&[HASH.into(), second.clone(), missing.clone()], None)
        .await
        .unwrap();
    assert_eq!(preview.downloads.len(), 2);
    assert_eq!(preview.missing, vec![missing.clone()]);
    f.state.lock().unwrap().snapshot[1]["name"] = json!("Renamed.mkv");
    f.engine
        .db
        .inject_failure(Some(moviepilot_core::db::WriteFailure {
            reject_put: Some(("download_removal_batches".into(), None)),
            ..Default::default()
        }));
    assert!(f
        .engine
        .confirm_download_removal_batch(&preview.id, false, true, false)
        .await
        .is_err());
    assert_eq!(f.writes(), 1);
    f.engine.db.inject_failure(None);
    let result = f
        .engine
        .confirm_download_removal_batch(&preview.id, false, true, false)
        .await
        .unwrap();
    assert_eq!(result.removals.len(), 1);
    assert_eq!(result.removals[0].state, DownloadRemovalState::Removed);
    assert!(result.removals[0].download.hash.eq_ignore_ascii_case(HASH));
    assert!(result.failures.iter().any(|failure| {
        failure.hash.eq_ignore_ascii_case(&second)
            && failure.error_code == "download_removal_changed"
    }));
    assert!(result
        .failures
        .iter()
        .any(|failure| failure.hash.eq_ignore_ascii_case(&missing)));
    assert_eq!(f.writes(), 1);
    let again = f
        .engine
        .confirm_download_removal_batch(&preview.id, false, true, false)
        .await
        .unwrap();
    assert_eq!(again.removals.len(), 1);
    assert_eq!(f.writes(), 1);
}
