use chrono::{Duration, Utc};
use moviepilot_core::{models::*, recognize, vault::Vault, AppError, Engine, Result};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    path::Path,
    sync::{Arc, Mutex},
};
use tempfile::tempdir;
use wiremock::{
    matchers::{method, path, query_param},
    Mock, MockGuard, MockServer, ResponseTemplate,
};

#[derive(Default)]
struct MemoryVault(Mutex<HashMap<String, String>>);
impl Vault for MemoryVault {
    fn get(&self, key: &str) -> Result<String> {
        self.0
            .lock()
            .unwrap()
            .get(key)
            .cloned()
            .ok_or_else(|| AppError::new("credentials", "Missing fixture credential"))
    }
    fn set(&self, key: &str, value: &str) -> Result<()> {
        self.0.lock().unwrap().insert(key.into(), value.into());
        Ok(())
    }
}
fn sub() -> Subscription {
    serde_json::from_value(json!({"id":"tv:42:1","media":{"id":42,"kind":"tv","title":"A Show","original_title":"A Show","year":"2026","overview":"","poster":null,"backdrop":null,"rating":8},"query":"A Show","min_seeders":0,"required":"","excluded":"","interval_minutes":60,"enabled":true,"last_run":null,"season":1,"episode_policy":"metadata"})).unwrap()
}
async fn setup(root: &Path, server: &MockServer, vault: Arc<MemoryVault>) -> Arc<Engine> {
    let engine = Engine::with_vault(root, vault).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.tmdb_url = server.uri();
    settings.prowlarr_url = server.uri();
    settings.qbittorrent_url = server.uri();
    settings.qbittorrent_username = "test".into();
    settings.memory_cache = false;
    engine.save_settings(settings).unwrap();
    engine.set_secret("tmdb_token", "fixture-secret").unwrap();
    engine.set_secret("prowlarr_key", "fixture-secret").unwrap();
    let password = uuid::Uuid::new_v4().simple().to_string();
    engine
        .set_secret("qbittorrent_password", &password)
        .unwrap();
    Mock::given(method("POST"))
        .and(path("/api/v2/auth/login"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_string("Ok.")
                .insert_header("set-cookie", "SID=test; Path=/"),
        )
        .mount(server)
        .await;
    engine.save_subscription(sub()).unwrap();
    engine
}
fn date(days: i64) -> String {
    (Utc::now().date_naive() + Duration::days(days)).to_string()
}
fn season(episodes: &[(u32, Option<String>)]) -> Value {
    json!({"id":100,"season_number":1,"name":"Season 1","episodes":episodes.iter().map(|(n,d)| json!({"id":100+n,"season_number":1,"episode_number":n,"name":format!("Episode {n}"),"air_date":d})).collect::<Vec<_>>()})
}
async fn catalog(server: &MockServer, episodes: &[(u32, Option<String>)]) -> MockGuard {
    Mock::given(path("/tv/42/season/1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(season(episodes)))
        .mount_as_scoped(server)
        .await
}
fn release(title: &str, digit: char) -> Value {
    let hash = digit.to_string().repeat(40);
    json!({"guid":hash,"title":title,"downloadUrl":format!("magnet:?xt=urn:btih:{hash}"),"indexer":"Fixture","size":1024,"seeders":10,"protocol":"torrent"})
}
async fn search(server: &MockServer, releases: Vec<Value>, submissions: u64) {
    Mock::given(path("/api/v1/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(releases))
        .mount(server)
        .await;
    Mock::given(path("/api/v2/torrents/add"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
        .expect(submissions)
        .mount(server)
        .await;
}
async fn status(engine: &Engine) -> SubscriptionProgress {
    engine.subscription_progress().await.unwrap().remove(0)
}
fn acquisition(engine: &Engine, title: &str, scope: AcquisitionScope, created_at: String) {
    let record = SubscriptionAcquisition {
        episode_group: None,
        id: "fixture".into(),
        subscription_id: "tv:42:1".into(),
        media_id: 42,
        media_kind: "tv".into(),
        release_id: "fixture".into(),
        release_title: title.into(),
        scope,
        recognition: recognize::recognize(title),
        state: AcquisitionState::Submitted,
        error_code: None,
        created_at,
        download_task_id: None,
    };
    engine
        .db
        .put("subscription_acquisitions", &record.id, &record)
        .unwrap();
}
async fn wait_for_request(server: &MockServer, expected: &str) {
    for _ in 0..100 {
        if server
            .received_requests()
            .await
            .unwrap()
            .iter()
            .any(|r| r.url.path() == expected)
        {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("Expected request {expected}");
}

#[tokio::test]
async fn real_search_submission_can_archive_and_restore_without_resubmitting_existing_acquisitions()
{
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let vault = Arc::new(MemoryVault::default());
    let engine = setup(dir.path(), &server, vault.clone()).await;
    let _catalog = catalog(&server, &[(1, Some(date(-2))), (3, Some(date(-1)))]).await;
    search(
        &server,
        vec![release("A.Show.S01E01E03.1080p.WEB-DL", 'd')],
        1,
    )
    .await;
    let mut sub = engine.subscriptions().unwrap().remove(0);
    sub.completion_policy = SubscriptionCompletionPolicy::ArchiveAcquired;
    engine.save_subscription(sub).unwrap();
    engine.run_subscriptions(true).await.unwrap();
    assert_eq!(engine.acquisitions().unwrap().len(), 1);
    assert_eq!(
        engine.reconcile_subscription_completions().await.unwrap(),
        1
    );
    let history = engine
        .subscription_history(&SubscriptionHistoryRequest {
            page: 1,
            media_kind: None,
            query: String::new(),
        })
        .unwrap()
        .items
        .remove(0);
    assert_eq!(history.progress.total, Some(2));
    assert_eq!(history.progress.acquired, 2);
    assert_eq!(history.progress.available, 0);
    drop(engine);
    let engine = Engine::with_vault(dir.path(), vault).unwrap();
    let mut restored = engine.restore_subscription_history(&history.id).unwrap();
    assert!(!restored.enabled);
    restored.enabled = true;
    restored.completion_policy = SubscriptionCompletionPolicy::KeepWatching;
    engine.save_subscription(restored).unwrap();
    engine.run_subscriptions(true).await.unwrap();
    assert_eq!(engine.acquisitions().unwrap().len(), 1);
    assert_eq!(engine.download_history().unwrap().tasks.len(), 1);
}

#[tokio::test]
async fn episode_catalog_persists_across_restart_and_uses_saved_language() {
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let vault = Arc::new(MemoryVault::default());
    let engine = setup(dir.path(), &server, vault.clone()).await;
    let mut settings = engine.settings().unwrap();
    settings.language = "zh-Hans".into();
    engine.save_settings(settings).unwrap();
    Mock::given(path("/tv/42/season/1"))
        .and(query_param("language", "zh-CN"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(season(&[(3, None), (1, Some(date(-1)))])),
        )
        .expect(1)
        .mount(&server)
        .await;
    let metadata = engine
        .refresh_subscription_metadata("tv:42:1")
        .await
        .unwrap();
    assert_eq!(
        metadata
            .episodes
            .iter()
            .map(|v| v.episode)
            .collect::<Vec<_>>(),
        [1, 3]
    );
    assert!(metadata.refreshed_at.is_some());
    let revision = engine.subscriptions().unwrap()[0].revision.clone();
    assert!(!revision.is_empty());
    drop(engine);
    let reopened = Engine::with_vault(dir.path(), vault).unwrap();
    let progress = status(&reopened).await;
    assert_eq!(progress.total, Some(2));
    assert_eq!(progress.missing_episodes, [1, 3]);
    assert_eq!(progress.state, SubscriptionProgressState::Searching);
    assert_eq!(reopened.subscriptions().unwrap()[0].revision, revision);
}

#[tokio::test]
async fn scheduled_pack_covers_only_current_episodes_and_keeps_future_episodes_open() {
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(dir.path(), &server, Arc::new(MemoryVault::default())).await;
    let mut subscription = engine.subscriptions().unwrap().remove(0);
    subscription.media.year = "2019".into();
    engine.save_subscription(subscription).unwrap();
    let first_air_date = date(-2);
    let season_year = &first_air_date[..4];
    let _catalog = catalog(
        &server,
        &[(3, Some(first_air_date.clone())), (5, Some(date(2)))],
    )
    .await;
    search(
        &server,
        vec![
            release("A.Show.2018.S01.2160p.WEB-DL", 'c'),
            release(&format!("A.Show.{season_year}.S01.1080p.WEB-DL"), 'a'),
            release("A.Show.S01E05.1080p.WEB-DL", 'b'),
        ],
        1,
    )
    .await;
    Mock::given(path("/api/v2/torrents/info"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .mount(&server)
        .await;
    Mock::given(path("/api/v2/torrents/files"))
        .and(query_param("hash", "a".repeat(40)))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            {"index":0,"name":"A.Show.S01E03.mkv","priority":1},
            {"index":1,"name":"A.Show.S01E05.mkv","priority":0}
        ])))
        .expect(2)
        .mount(&server)
        .await;
    Mock::given(path("/api/v2/app/webapiVersion"))
        .respond_with(ResponseTemplate::new(200).set_body_string("2.8.3"))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v2/torrents/filePrio"))
        .respond_with(ResponseTemplate::new(200))
        .expect(2)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v2/torrents/start"))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;
    engine.run_subscriptions(true).await.unwrap();
    let records = engine.acquisitions().unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].state, AcquisitionState::Submitted, "{records:?}");
    assert_eq!(
        records[0].recognition.year.unwrap().to_string(),
        season_year
    );
    assert_eq!(
        records[0].scope,
        AcquisitionScope::Episodes {
            season: 1,
            episodes: vec![3]
        }
    );
    let progress = status(&engine).await;
    assert_eq!(progress.acquired, 1);
    assert_eq!(progress.available, 0);
    assert_eq!(progress.state, SubscriptionProgressState::Waiting);
    assert_eq!(progress.upcoming_episodes, [5]);
    assert_eq!(
        progress
            .metadata
            .and_then(|metadata| metadata.season_air_year),
        season_year.parse().ok()
    );
    engine.run_subscriptions(true).await.unwrap();
    assert_eq!(engine.acquisitions().unwrap().len(), 1);
}

#[tokio::test]
async fn rss_only_subscriptions_refresh_catalogs_and_ignore_future_episode_releases() {
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(dir.path(), &server, Arc::new(MemoryVault::default())).await;
    let mut subscription = engine.subscriptions().unwrap().remove(0);
    subscription.source = SubscriptionSource::Rss;
    subscription.media.year = "2019".into();
    engine.save_subscription(subscription).unwrap();
    let season_year = "2022";
    let mut metadata = season(&[(1, Some("2023-01-01".into())), (2, Some(date(1)))]);
    metadata["air_date"] = json!("2022-12-31");
    Mock::given(path("/tv/42/season/1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(metadata))
        .expect(1)
        .mount(&server)
        .await;
    engine.run_subscription_metadata().await.unwrap();
    engine.run_subscription_metadata().await.unwrap();
    assert_eq!(
        server
            .received_requests()
            .await
            .unwrap()
            .iter()
            .filter(|r| r.url.path() == "/tv/42/season/1")
            .count(),
        1
    );
    let xml=format!("<rss version=\"2.0\"><channel>{}</channel></rss>",[(1,'a',season_year),(2,'b',season_year),(1,'c',"2018")].iter().map(|(ep,d,year)|format!("<item><title>A.Show.{year}.S01E{ep:02}.1080p.WEB-DL</title><guid>{d}</guid><enclosure url=\"magnet:?xt=urn:btih:{}\" length=\"1024\" type=\"application/x-bittorrent\"/></item>",d.to_string().repeat(40))).collect::<String>());
    Mock::given(path("/feed"))
        .respond_with(ResponseTemplate::new(200).set_body_string(xml))
        .mount(&server)
        .await;
    Mock::given(path("/api/v2/torrents/add"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
        .expect(1)
        .mount(&server)
        .await;
    engine
        .save_rss_feed(
            RssFeed {
                revision: String::new(),
                id: String::new(),
                name: "Fixture".into(),
                enabled: true,
                interval_minutes: 15,
                last_run: None,
                last_error: None,
                auth_saved: false,
            },
            Some(&format!("{}/feed", server.uri())),
        )
        .unwrap();
    engine.run_rss(true).await.unwrap();
    let acquisitions = engine.acquisitions().unwrap();
    assert_eq!(acquisitions.len(), 1);
    assert_eq!(
        acquisitions[0].recognition.year.unwrap().to_string(),
        season_year
    );
    assert_eq!(status(&engine).await.missing_episodes, [2]);
}

#[tokio::test]
async fn library_availability_and_upgrade_completion_are_distinct_from_submission() {
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(dir.path(), &server, Arc::new(MemoryVault::default())).await;
    let mut subscription = engine.subscriptions().unwrap().remove(0);
    subscription.episode_policy = EpisodePolicy::Manual;
    subscription.end_episode = Some(2);
    engine.save_subscription(subscription.clone()).unwrap();
    let scope = AcquisitionScope::Episodes {
        season: 1,
        episodes: vec![1, 2],
    };
    acquisition(
        &engine,
        "A.Show.S01E01E02.1080p.WEB-DL",
        scope.clone(),
        Utc::now().to_rfc3339(),
    );
    assert_eq!(
        status(&engine).await.state,
        SubscriptionProgressState::Downloading
    );
    let library = dir.path().join("library");
    std::fs::create_dir(&library).unwrap();
    let video = library.join("A.Show.S01E01E02.1080p.WEB-DL.mkv");
    std::fs::write(&video, b"fixture video").unwrap();
    let mut settings = engine.settings().unwrap();
    settings.library_path = library.to_string_lossy().into_owned();
    engine.save_settings(settings).unwrap();
    let mut item = LibraryItem {
        location: None,
        classification: None,
        id: "file".into(),
        media: subscription.media.clone(),
        path: video.to_string_lossy().into_owned(),
        added_at: Utc::now().to_rfc3339(),
        recognition: Some(recognize::recognize("A.Show.S01E01E02.1080p.WEB-DL")),
        availability: LibraryAvailability::Present,
        checked_at: None,
    };
    engine.db.put("library", &item.id, &item).unwrap();
    assert_eq!(
        status(&engine).await.state,
        SubscriptionProgressState::Complete
    );
    subscription.quality.allow_upgrades = true;
    subscription.quality.upgrade_until = 2160;
    engine.save_subscription(subscription).unwrap();
    assert_eq!(
        status(&engine).await.state,
        SubscriptionProgressState::Upgrading
    );
    acquisition(
        &engine,
        "A.Show.S01E01E02.2160p.WEB-DL",
        scope,
        Utc::now().to_rfc3339(),
    );
    let progress = status(&engine).await;
    assert_eq!(progress.available, 2);
    assert_eq!(progress.state, SubscriptionProgressState::Downloading);
    item.recognition = Some(recognize::recognize("A.Show.S01E01E02.2160p.WEB-DL"));
    engine.db.put("library", &item.id, &item).unwrap();
    assert_eq!(
        status(&engine).await.state,
        SubscriptionProgressState::Complete
    );
    std::fs::remove_file(video).unwrap();
    assert_eq!(status(&engine).await.available, 0);
    assert_eq!(
        status(&engine).await.state,
        SubscriptionProgressState::Downloading
    );
}

#[tokio::test]
async fn smaller_catalogs_preserve_expected_episodes_and_block_false_completion() {
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(dir.path(), &server, Arc::new(MemoryVault::default())).await;
    let first = catalog(&server, &[(1, Some(date(-2))), (2, Some(date(-1)))]).await;
    engine
        .refresh_subscription_metadata("tv:42:1")
        .await
        .unwrap();
    drop(first);
    let smaller = catalog(&server, &[(1, Some(date(-2)))]).await;
    assert_eq!(
        engine
            .refresh_subscription_metadata("tv:42:1")
            .await
            .unwrap_err()
            .code,
        "subscription_metadata_decrease"
    );
    engine.run_subscriptions(true).await.unwrap();
    let progress = status(&engine).await;
    assert_eq!(progress.total, Some(2));
    assert_eq!(progress.state, SubscriptionProgressState::Review);
    assert_eq!(progress.metadata.unwrap().episodes.len(), 2);
    assert!(engine.acquisitions().unwrap().is_empty());
    drop(smaller);
    let _restored = catalog(
        &server,
        &[(1, Some(date(-2))), (2, Some(date(-1))), (3, None)],
    )
    .await;
    engine
        .refresh_subscription_metadata("tv:42:1")
        .await
        .unwrap();
    assert_eq!(status(&engine).await.total, Some(3));
    assert_eq!(
        status(&engine).await.state,
        SubscriptionProgressState::Searching
    );
}

#[tokio::test]
async fn stale_catalogs_do_not_drive_downloads_and_failure_retains_last_success() {
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(dir.path(), &server, Arc::new(MemoryVault::default())).await;
    let first = catalog(&server, &[(1, None)]).await;
    let mut metadata = engine
        .refresh_subscription_metadata("tv:42:1")
        .await
        .unwrap();
    drop(first);
    Mock::given(path("/tv/42/season/1"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;
    assert_eq!(
        engine
            .refresh_subscription_metadata("tv:42:1")
            .await
            .unwrap_err()
            .code,
        "authentication"
    );
    let progress = status(&engine).await;
    assert_eq!(progress.total, Some(1));
    assert_eq!(progress.error_code.as_deref(), Some("authentication"));
    metadata.refreshed_at = Some((Utc::now() - Duration::hours(25)).to_rfc3339());
    metadata.attempted_at = Utc::now().to_rfc3339();
    engine
        .db
        .put("subscription_metadata", "tv:42:1", &metadata)
        .unwrap();
    engine.run_subscriptions(true).await.unwrap();
    assert_eq!(
        status(&engine).await.state,
        SubscriptionProgressState::Review
    );
    assert!(engine.acquisitions().unwrap().is_empty());
    assert!(!server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .any(|r| r.url.path() == "/api/v1/search"));
}

#[tokio::test]
async fn an_old_season_pack_does_not_cover_later_aired_episodes() {
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(dir.path(), &server, Arc::new(MemoryVault::default())).await;
    let _catalog = catalog(&server, &[(1, Some(date(-10))), (2, Some(date(-1)))]).await;
    acquisition(
        &engine,
        "A.Show.S01.1080p.WEB-DL",
        AcquisitionScope::Season { season: 1 },
        (Utc::now() - Duration::days(2)).to_rfc3339(),
    );
    search(&server, vec![release("A.Show.S01E02.1080p.WEB-DL", 'c')], 1).await;
    engine.run_subscriptions(true).await.unwrap();
    let records = engine.acquisitions().unwrap();
    assert_eq!(records.len(), 2);
    assert_eq!(status(&engine).await.acquired, 2);
}

#[tokio::test]
async fn empty_catalog_waits_without_searching_and_non_contiguous_numbers_have_no_phantom_episodes()
{
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(dir.path(), &server, Arc::new(MemoryVault::default())).await;
    let empty = catalog(&server, &[]).await;
    engine.run_subscriptions(true).await.unwrap();
    assert_eq!(
        status(&engine).await.state,
        SubscriptionProgressState::Waiting
    );
    assert_eq!(status(&engine).await.total, None);
    drop(empty);
    let _catalog = catalog(&server, &[(1, None), (3, None)]).await;
    engine
        .refresh_subscription_metadata("tv:42:1")
        .await
        .unwrap();
    search(
        &server,
        vec![
            release("A.Show.S01E02.1080p.WEB-DL", 'b'),
            release("A.Show.S01E03.1080p.WEB-DL", 'c'),
        ],
        1,
    )
    .await;
    engine.run_subscriptions(true).await.unwrap();
    assert_eq!(engine.acquisitions().unwrap().len(), 1);
    assert_eq!(status(&engine).await.missing_episodes, [1]);
    assert_eq!(status(&engine).await.total, Some(2));
}

#[tokio::test]
async fn delayed_metadata_cannot_overwrite_edits_or_recreate_deleted_subscriptions() {
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(dir.path(), &server, Arc::new(MemoryVault::default())).await;
    Mock::given(path("/tv/42/season/1"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(season(&[(1, None)]))
                .set_delay(std::time::Duration::from_millis(200)),
        )
        .mount(&server)
        .await;
    let worker = engine.clone();
    let pending =
        tokio::spawn(async move { worker.refresh_subscription_metadata("tv:42:1").await });
    wait_for_request(&server, "/tv/42/season/1").await;
    let mut subscription = engine.subscriptions().unwrap().remove(0);
    let before = subscription.revision.clone();
    subscription.query = "An edited query".into();
    engine.save_subscription(subscription).unwrap();
    assert_eq!(
        pending.await.unwrap().unwrap_err().code,
        "subscription_changed"
    );
    assert!(engine
        .db
        .get::<SubscriptionMetadata>("subscription_metadata", "tv:42:1")
        .unwrap()
        .is_none());
    assert_ne!(engine.subscriptions().unwrap()[0].revision, before);
    let worker = engine.clone();
    let pending =
        tokio::spawn(async move { worker.refresh_subscription_metadata("tv:42:1").await });
    for _ in 0..100 {
        if server.received_requests().await.unwrap().len() >= 2 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    engine.delete_subscription("tv:42:1").unwrap();
    engine.save_subscription(sub()).unwrap();
    assert_eq!(
        pending.await.unwrap().unwrap_err().code,
        "subscription_changed"
    );
    assert!(engine
        .db
        .get::<SubscriptionMetadata>("subscription_metadata", "tv:42:1")
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn metadata_refresh_can_be_cancelled_before_any_submission() {
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(dir.path(), &server, Arc::new(MemoryVault::default())).await;
    Mock::given(path("/tv/42/season/1"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(season(&[(1, None)]))
                .set_delay(std::time::Duration::from_secs(2)),
        )
        .mount(&server)
        .await;
    let worker = engine.clone();
    let pending =
        tokio::spawn(async move { worker.refresh_subscription_metadata("tv:42:1").await });
    wait_for_request(&server, "/tv/42/season/1").await;
    let jobs: Vec<Job> = engine.db.list("jobs").unwrap();
    let job = jobs
        .iter()
        .find(|j| j.kind == "subscription_metadata" && j.state == "running")
        .unwrap();
    engine.cancel_job(&job.id).unwrap();
    assert_eq!(pending.await.unwrap().unwrap_err().code, "cancelled");
    assert!(engine
        .db
        .get::<SubscriptionMetadata>("subscription_metadata", "tv:42:1")
        .unwrap()
        .is_none());
    assert!(engine.acquisitions().unwrap().is_empty());
}

#[tokio::test]
async fn metadata_subscription_search_cancellation_interrupts_the_http_read() {
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(dir.path(), &server, Arc::new(MemoryVault::default())).await;
    let _catalog = catalog(&server, &[(1, None)]).await;
    engine
        .refresh_subscription_metadata("tv:42:1")
        .await
        .unwrap();
    Mock::given(path("/api/v1/search"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(vec![release("A.Show.S01E01.1080p.WEB-DL", 'a')])
                .set_delay(std::time::Duration::from_secs(2)),
        )
        .mount(&server)
        .await;
    let worker = engine.clone();
    let pending = tokio::spawn(async move { worker.run_subscriptions(true).await });
    wait_for_request(&server, "/api/v1/search").await;
    let jobs: Vec<Job> = engine.db.list("jobs").unwrap();
    let job = jobs
        .iter()
        .find(|j| j.kind == "subscription" && j.state == "running")
        .unwrap();
    engine.cancel_job(&job.id).unwrap();
    tokio::time::timeout(std::time::Duration::from_millis(500), pending)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(engine.acquisitions().unwrap().is_empty());
    assert_eq!(
        engine
            .db
            .get::<Job>("jobs", &job.id)
            .unwrap()
            .unwrap()
            .state,
        "cancelled"
    );
}

#[tokio::test]
async fn completed_known_scope_reopens_when_the_episode_catalog_grows() {
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(dir.path(), &server, Arc::new(MemoryVault::default())).await;
    let first = catalog(&server, &[(1, Some(date(-2)))]).await;
    engine
        .refresh_subscription_metadata("tv:42:1")
        .await
        .unwrap();
    let library = dir.path().join("library");
    std::fs::create_dir(&library).unwrap();
    let video = library.join("A.Show.S01E01.1080p.WEB-DL.mkv");
    std::fs::write(&video, b"video").unwrap();
    let mut settings = engine.settings().unwrap();
    settings.library_path = library.to_string_lossy().into_owned();
    engine.save_settings(settings).unwrap();
    let item = LibraryItem {
        location: None,
        classification: None,
        id: "episode-one".into(),
        media: sub().media,
        path: video.to_string_lossy().into_owned(),
        added_at: Utc::now().to_rfc3339(),
        recognition: Some(recognize::recognize("A.Show.S01E01.1080p.WEB-DL")),
        availability: LibraryAvailability::Present,
        checked_at: None,
    };
    engine.db.put("library", &item.id, &item).unwrap();
    assert_eq!(
        status(&engine).await.state,
        SubscriptionProgressState::Complete
    );
    assert!(engine.subscriptions().unwrap()[0].enabled);
    drop(first);
    let _grown = catalog(&server, &[(1, Some(date(-2))), (2, Some(date(-1)))]).await;
    let mut snapshot = engine
        .db
        .get::<SubscriptionMetadata>("subscription_metadata", "tv:42:1")
        .unwrap()
        .unwrap();
    snapshot.attempted_at = (Utc::now() - Duration::hours(2)).to_rfc3339();
    engine
        .db
        .put("subscription_metadata", "tv:42:1", &snapshot)
        .unwrap();
    engine.run_subscription_metadata().await.unwrap();
    let progress = status(&engine).await;
    assert_eq!(progress.total, Some(2));
    assert_eq!(progress.available, 1);
    assert_eq!(progress.state, SubscriptionProgressState::Searching);
    search(&server, vec![release("A.Show.S01E02.1080p.WEB-DL", 'e')], 1).await;
    engine.run_subscriptions(true).await.unwrap();
    assert_eq!(engine.acquisitions().unwrap().len(), 1);
    assert_eq!(
        status(&engine).await.state,
        SubscriptionProgressState::Downloading
    );
}

#[tokio::test]
async fn first_catalog_authentication_failure_requires_review_without_inventing_totals() {
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(dir.path(), &server, Arc::new(MemoryVault::default())).await;
    Mock::given(path("/tv/42/season/1"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;
    assert_eq!(
        engine
            .refresh_subscription_metadata("tv:42:1")
            .await
            .unwrap_err()
            .code,
        "authentication"
    );
    let progress = status(&engine).await;
    assert_eq!(progress.state, SubscriptionProgressState::Review);
    assert_eq!(progress.error_code.as_deref(), Some("authentication"));
    assert_eq!(progress.total, None);
}

#[tokio::test]
async fn undated_episodes_in_an_old_pack_require_review_instead_of_duplicate_submission() {
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(dir.path(), &server, Arc::new(MemoryVault::default())).await;
    let _catalog = catalog(&server, &[(1, None)]).await;
    acquisition(
        &engine,
        "A.Show.S01.1080p.WEB-DL",
        AcquisitionScope::Season { season: 1 },
        Utc::now().to_rfc3339(),
    );
    search(&server, vec![release("A.Show.S01E01.1080p.WEB-DL", 'd')], 0).await;
    engine.run_subscriptions(true).await.unwrap();
    let progress = status(&engine).await;
    assert_eq!(progress.state, SubscriptionProgressState::Review);
    assert_eq!(
        progress.error_code.as_deref(),
        Some("subscription_pack_review")
    );
    assert_eq!(engine.acquisitions().unwrap().len(), 1);
    let mut subscription = engine.subscriptions().unwrap().remove(0);
    subscription.episode_policy = EpisodePolicy::Manual;
    subscription.end_episode = Some(1);
    engine.save_subscription(subscription).unwrap();
    engine.run_subscriptions(true).await.unwrap();
    assert_eq!(status(&engine).await.acquired, 1);
    assert_eq!(engine.acquisitions().unwrap().len(), 1);
}

#[tokio::test]
async fn disabled_subscriptions_do_not_refresh_and_manual_bounds_need_no_metadata() {
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(dir.path(), &server, Arc::new(MemoryVault::default())).await;
    let mut subscription = engine.subscriptions().unwrap().remove(0);
    subscription.enabled = false;
    engine.save_subscription(subscription.clone()).unwrap();
    engine.run_subscription_metadata().await.unwrap();
    engine.run_subscriptions(true).await.unwrap();
    assert!(server.received_requests().await.unwrap().is_empty());
    subscription.episode_policy = EpisodePolicy::Manual;
    subscription.enabled = true;
    subscription.end_episode = Some(2);
    engine.save_subscription(subscription).unwrap();
    assert_eq!(status(&engine).await.total, Some(2));
    assert_eq!(
        status(&engine).await.state,
        SubscriptionProgressState::Searching
    );
    assert_eq!(
        engine
            .refresh_subscription_metadata("tv:42:1")
            .await
            .unwrap_err()
            .code,
        "subscription_policy"
    );
    let mut invalid = sub();
    invalid.end_episode = Some(2);
    assert_eq!(
        engine.save_subscription(invalid).unwrap_err().code,
        "subscription_policy"
    );
    assert!(server.received_requests().await.unwrap().is_empty());
}
