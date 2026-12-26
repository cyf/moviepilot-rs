use moviepilot_core::{
    models::{DownloadTask, DownloadTaskState, Job, RssFeed, SubscriptionSource},
    music::{
        acquisition::{
            MusicAcquisitionTarget, MusicAudioPolicy, MusicAudioQuality, MusicResourceRequest,
        },
        organization::{MusicOrganizationState, DEFAULT_MUSIC_NAMING_TEMPLATE},
        subscriptions::*,
    },
    vault::Vault,
    AppError, Engine, Result,
};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    fs,
    sync::{Arc, Mutex},
    time::Duration,
};
use tempfile::{tempdir, TempDir};
use wiremock::{
    matchers::{method, path},
    Mock, MockServer, ResponseTemplate,
};

const ALBUM: &str = "33333333-3333-4333-8333-333333333333";
const EDITION: &str = "22222222-2222-4222-8222-222222222222";
const TRACK: &str = "44444444-4444-4444-8444-444444444444";
const TRACK2: &str = "55555555-5555-4555-8555-555555555555";
const TITLE: &str = "Test Artist - Album 夜曲 [FLAC 24bit 96kHz]";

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

fn listing(digit: char, title: &str) -> Value {
    json!({"guid":format!("https://tracker.invalid/private?passkey={digit}"),"title":title,
        "description":"private-description-key","indexer":"Music fixture","protocol":"torrent","size":12345,"seeders":12,
        "downloadUrl":format!("magnet:?xt=urn:btih:{}",digit.to_string().repeat(40))})
}

struct Fixture {
    root: TempDir,
    server: MockServer,
    engine: Arc<Engine>,
    vault: Arc<MemoryVault>,
    target: MusicAcquisitionTarget,
}
impl Fixture {
    async fn new() -> Self {
        let root = tempdir().unwrap();
        let server = MockServer::start().await;
        let vault = Arc::new(MemoryVault::default());
        let engine = Engine::with_vault(&root.path().join("profile"), vault.clone()).unwrap();
        let mut settings = engine.settings().unwrap();
        settings.musicbrainz_url = format!("{}/ws/2", server.uri());
        settings.prowlarr_url = server.uri();
        settings.qbittorrent_url = server.uri();
        settings.download_directory = Some("/downloads/music".into());
        engine.save_settings(settings).unwrap();
        engine.set_secret("prowlarr_key", "private-key").unwrap();
        let password = uuid::Uuid::new_v4().simple().to_string();
        engine
            .set_secret("qbittorrent_password", &password)
            .unwrap();
        let credits = json!([{"name":"Test Artist","artist":{"id":TRACK,"name":"Test Artist"}}]);
        let group = json!({"id":ALBUM,"title":"Album 夜曲","primary-type":"Album","first-release-date":"2024","artist-credit":credits});
        let edition = json!({"id":EDITION,"title":"Album 夜曲","date":"2024","status":"Official","release-group":{"id":ALBUM},"artist-credit":credits,
            "media":[{"position":1,"format":"CD","track-count":2,"tracks":[
                {"id":TRACK,"position":1,"number":"1","title":"First","length":1500,"artist-credit":credits,"recording":{"id":TRACK}},
                {"id":TRACK2,"position":2,"number":"2","title":"Second","length":1500,"artist-credit":credits,"recording":{"id":TRACK2}}]}]});
        for (route, body) in [
            (format!("/ws/2/release-group/{ALBUM}"), group),
            (format!("/ws/2/release/{EDITION}"), edition),
        ] {
            Mock::given(method("GET"))
                .and(path(route))
                .respond_with(ResponseTemplate::new(200).set_body_json(body))
                .mount(&server)
                .await;
        }
        Mock::given(path("/api/v2/auth/login"))
            .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
            .with_priority(10)
            .mount(&server)
            .await;
        Mock::given(path("/api/v2/torrents/add"))
            .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
            .mount(&server)
            .await;
        let target = engine
            .music_acquisition_target(ALBUM, EDITION)
            .await
            .unwrap();
        Self {
            root,
            server,
            engine,
            vault,
            target,
        }
    }
    fn config() -> MusicSubscriptionConfig {
        MusicSubscriptionConfig {
            enabled: true,
            query: "Test Artist Album 夜曲".into(),
            ..Default::default()
        }
    }
    fn save(&self, config: MusicSubscriptionConfig) -> MusicSubscription {
        self.engine
            .save_music_subscription(MusicSubscriptionRequest {
                id: None,
                expected_revision: None,
                target_id: self.target.id.clone(),
                config,
            })
            .unwrap()
    }
    fn edit(&self, sub: &MusicSubscription, config: MusicSubscriptionConfig) -> MusicSubscription {
        self.engine
            .save_music_subscription(MusicSubscriptionRequest {
                id: Some(sub.id.clone()),
                expected_revision: Some(sub.revision.clone()),
                target_id: sub.target.id.clone(),
                config,
            })
            .unwrap()
    }
    async fn rows(&self, rows: Value, delay: Duration) {
        Mock::given(path("/api/v1/search"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(rows)
                    .set_delay(delay),
            )
            .with_priority(1)
            .mount(&self.server)
            .await;
    }
    async fn requests(&self, route: &str) -> usize {
        self.server
            .received_requests()
            .await
            .unwrap()
            .iter()
            .filter(|request| request.url.path() == route)
            .count()
    }
    async fn requested(&self, route: &str) {
        tokio::time::timeout(Duration::from_secs(10), async {
            while self.requests(route).await == 0 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
    }
    async fn search(&self, sub: &MusicSubscription) -> Job {
        let job = self
            .engine
            .start_music_subscription_search(&sub.id)
            .unwrap();
        stopped(&self.engine, &job.id).await
    }
    fn runs(&self, sub: &MusicSubscription) -> MusicSubscriptionRunPage {
        self.engine
            .music_subscription_runs(Some(&sub.id), 1)
            .unwrap()
    }
    async fn feed(&self, name: &str, digit: char) -> RssFeed {
        Mock::given(path(format!("/{name}"))).respond_with(ResponseTemplate::new(200).set_body_string(format!(
            "<rss><channel><item><title>{TITLE}</title><enclosure url=\"magnet:?xt=urn:btih:{}\"/><seeders>12</seeders></item></channel></rss>",digit.to_string().repeat(40)))).mount(&self.server).await;
        self.engine
            .save_rss_feed(
                RssFeed {
                    id: String::new(),
                    revision: String::new(),
                    name: name.into(),
                    enabled: true,
                    interval_minutes: 5,
                    last_run: None,
                    last_error: None,
                    auth_saved: false,
                },
                Some(&format!(
                    "{}/{name}?passkey=private-feed",
                    self.server.uri()
                )),
            )
            .unwrap();
        self.engine
            .rss_feeds()
            .unwrap()
            .into_iter()
            .find(|feed| feed.name == name)
            .unwrap()
    }
    async fn organize(&self, hires: bool, destination: &str) -> Vec<String> {
        let source = self.root.path().join(if hires {
            "hires-source"
        } else {
            "lossy-source"
        });
        fs::create_dir_all(&source).unwrap();
        let bytes: &[u8] = if hires {
            include_bytes!("fixtures/audio/flac-24-96000.flac")
        } else {
            include_bytes!("fixtures/audio/mp3-cbr.mp3")
        };
        for title in ["First", "Second"] {
            fs::write(
                source.join(format!("{title}.{}", if hires { "flac" } else { "mp3" })),
                bytes,
            )
            .unwrap();
        }
        let scan = self
            .engine
            .scan_music_library(source.to_str().unwrap())
            .await
            .unwrap();
        let job = stopped(&self.engine, &scan.id).await;
        assert_eq!(job.state, "completed", "{}", job.detail);
        let mut files = self.engine.music_library(1).unwrap().files;
        let canonical_source = fs::canonicalize(&source).unwrap();
        files.retain(|file| std::path::Path::new(&file.path).starts_with(&canonical_source));
        files.sort_by(|a, b| a.path.cmp(&b.path));
        assert_eq!(
            files.len(),
            2,
            "The scanned album must contain both fixture tracks"
        );
        for (file, track) in files.iter().zip([TRACK, TRACK2]) {
            let preview = self
                .engine
                .preview_music_recognition(&file.id, ALBUM, EDITION, track)
                .await
                .unwrap();
            assert!(preview.can_confirm, "{:?}", preview.diagnostics);
            self.engine
                .confirm_music_recognition(&preview.id, true, true)
                .await
                .unwrap();
        }
        let destination = self.root.path().join(destination);
        fs::create_dir_all(&destination).unwrap();
        let preview = self
            .engine
            .preview_music_organization(
                files.iter().map(|file| file.id.clone()).collect(),
                destination.to_str().unwrap(),
                DEFAULT_MUSIC_NAMING_TEMPLATE,
                false,
            )
            .await
            .unwrap();
        assert!(preview.can_execute, "{:?}", preview.warnings);
        self.engine
            .execute_music_organization(&preview.id, true)
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                let plan = self.engine.music_organization_plan(&preview.id).unwrap();
                if plan.state != MusicOrganizationState::Running {
                    assert_eq!(
                        plan.state,
                        MusicOrganizationState::Completed,
                        "{:?}",
                        plan.job
                    );
                    return plan
                        .entries
                        .into_iter()
                        .map(|entry| entry.destination)
                        .collect();
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap()
    }
}

async fn stopped(engine: &Engine, id: &str) -> Job {
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let job: Job = engine.db.get("jobs", id).unwrap().unwrap();
            if !matches!(job.state.as_str(), "queued" | "running") {
                return job;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn album_subscription_crud_is_revisioned_deduplicated_and_validated_before_network() {
    let f = Fixture::new().await;
    let sub = f.save(Fixture::config());
    assert_eq!(
        f.engine
            .save_music_subscription(MusicSubscriptionRequest {
                id: None,
                expected_revision: None,
                target_id: f.target.id.clone(),
                config: Fixture::config()
            })
            .unwrap_err()
            .code,
        "music_subscription_duplicate"
    );
    let mut config = sub.config.clone();
    config.enabled = false;
    let edited = f.edit(&sub, config);
    assert_ne!(sub.revision, edited.revision);
    assert_eq!(
        f.engine
            .delete_music_subscription(&sub.id, &sub.revision)
            .unwrap_err()
            .code,
        "music_subscription_changed"
    );
    assert_eq!(
        f.engine
            .start_music_subscription_search(&edited.id)
            .unwrap_err()
            .code,
        "music_subscription_search_disabled"
    );
    let mut invalid = edited.config.clone();
    invalid.audio_policy.format_pattern = Some("[".into());
    assert_eq!(
        f.engine
            .save_music_subscription(MusicSubscriptionRequest {
                id: Some(edited.id.clone()),
                expected_revision: Some(edited.revision.clone()),
                target_id: f.target.id.clone(),
                config: invalid
            })
            .unwrap_err()
            .code,
        "music_audio_policy"
    );
    assert_eq!(f.requests("/api/v1/search").await, 0);
    f.engine
        .delete_music_subscription(&edited.id, &edited.revision)
        .unwrap();
    assert!(f.engine.music_subscriptions().unwrap().is_empty());
}

#[tokio::test]
async fn manual_search_automatically_submits_only_strict_matches_with_atomic_review_history() {
    let f = Fixture::new().await;
    f.rows(
        json!([
            listing('1', "Album 夜曲 FLAC"),
            listing('2', "Test Artist - Other Album FLAC"),
            listing('3', TITLE)
        ]),
        Duration::from_millis(150),
    )
    .await;
    let sub = f.save(Fixture::config());
    let first = f.engine.start_music_subscription_search(&sub.id).unwrap();
    let same = f.engine.start_music_subscription_search(&sub.id).unwrap();
    assert_eq!(first.id, same.id);
    assert_eq!(stopped(&f.engine, &first.id).await.state, "completed");
    assert_eq!(f.requests("/api/v2/torrents/add").await, 1);
    let run = &f.runs(&sub).items[0];
    assert_eq!(run.state, MusicSubscriptionRunState::Completed);
    assert_eq!(run.considered, 3);
    assert_eq!(run.submitted_task_ids.len(), 1);
    assert!(run.baseline_fingerprint.is_some());
    let history = f.engine.music_acquisitions(1).unwrap();
    assert_eq!(history.total, 1);
    let acquisition = &history.items[0];
    let review = acquisition.review.as_ref().unwrap();
    assert!(!review.allow_candidate);
    assert_eq!(review.search_id, run.search_id.as_deref().unwrap());
    assert_eq!(acquisition.task.id, run.submitted_task_ids[0]);
    let association: Value = f
        .engine
        .db
        .get("music_subscription_acquisitions", &acquisition.task.id)
        .unwrap()
        .unwrap();
    assert_eq!(association["run_id"], run.id);
    let progress = &f.engine.music_subscription_progress().unwrap()[0];
    assert_eq!(progress.state, MusicSubscriptionState::Downloading);
    assert!(!progress.coverage.as_ref().unwrap().complete);
    let saved = serde_json::to_string(&f.runs(&sub)).unwrap();
    for private in [
        "private-feed",
        "private-key",
        "private-description-key",
        "magnet:",
        "passkey",
    ] {
        assert!(!saved.contains(private), "{private}");
    }
}

#[tokio::test]
async fn due_searches_inherit_system_interval_and_preserve_distinct_batch_history() {
    let f = Fixture::new().await;
    f.rows(json!([]), Duration::ZERO).await;
    let sub = f.save(Fixture::config());
    f.engine.run_music_subscriptions(false).await.unwrap();
    assert_eq!(f.requests("/api/v1/search").await, 1);
    assert_eq!(
        f.runs(&sub).items[0].trigger,
        MusicSubscriptionTrigger::Scheduled
    );
    f.engine.run_music_subscriptions(false).await.unwrap();
    assert_eq!(f.requests("/api/v1/search").await, 1);
    f.engine.run_music_subscriptions(true).await.unwrap();
    assert_eq!(f.requests("/api/v1/search").await, 2);
    assert_eq!(
        f.runs(&sub).items[0].trigger,
        MusicSubscriptionTrigger::Batch
    );
    let mut saved = f.engine.music_subscriptions().unwrap().remove(0);
    saved.last_run = Some((chrono::Utc::now() - chrono::Duration::hours(25)).to_rfc3339());
    f.engine
        .db
        .put("music_subscriptions", &saved.id, &saved)
        .unwrap();
    f.engine.run_music_subscriptions(false).await.unwrap();
    assert_eq!(f.requests("/api/v1/search").await, 3);
}

#[tokio::test]
async fn deselecting_prowlarr_uses_selected_sources_and_does_not_fall_back_to_it() {
    let f = Fixture::new().await;
    f.rows(json!([listing('1', TITLE)]), Duration::ZERO).await;
    let mut config = Fixture::config();
    config.source_policy.include_prowlarr = false;
    let sub = f.save(config);
    let job = f.search(&sub).await;
    assert_eq!(job.state, "failed");
    assert_eq!(f.requests("/api/v1/search").await, 0);
    assert_eq!(f.requests("/api/v2/torrents/add").await, 0);
}

#[tokio::test]
async fn edits_pause_removal_cancellation_and_recovery_during_auth_never_write() {
    for mutation in ["edit", "pause", "remove", "cancel", "recover"] {
        let f = Fixture::new().await;
        f.rows(json!([listing('1', TITLE)]), Duration::ZERO).await;
        Mock::given(path("/api/v2/auth/login"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_string("Ok.")
                    .set_delay(Duration::from_millis(350)),
            )
            .with_priority(1)
            .mount(&f.server)
            .await;
        let sub = f.save(Fixture::config());
        let job = f.engine.start_music_subscription_search(&sub.id).unwrap();
        f.requested("/api/v2/auth/login").await;
        match mutation {
            "edit" => {
                let mut config = sub.config.clone();
                config.query = "Changed query".into();
                f.edit(&sub, config);
            }
            "pause" => {
                let mut config = sub.config.clone();
                config.enabled = false;
                f.edit(&sub, config);
            }
            "remove" => f
                .engine
                .delete_music_subscription(&sub.id, &sub.revision)
                .unwrap(),
            "cancel" => f.engine.cancel_job(&job.id).unwrap(),
            "recover" => f.engine.db.recover().unwrap(),
            _ => unreachable!(),
        }
        stopped(&f.engine, &job.id).await;
        // A durable interrupted job can precede the still-alive worker's exit.
        tokio::time::sleep(Duration::from_millis(450)).await;
        assert_eq!(f.requests("/api/v2/torrents/add").await, 0, "{mutation}");
        let run = &f.runs(&sub).items[0];
        assert!(
            matches!(
                run.state,
                MusicSubscriptionRunState::Failed
                    | MusicSubscriptionRunState::Cancelled
                    | MusicSubscriptionRunState::Interrupted
            ),
            "{mutation}: {:?}",
            run.state
        );
        if mutation == "recover" {
            let persisted: Job = f.engine.db.get("jobs", &job.id).unwrap().unwrap();
            assert_eq!(persisted.state, "interrupted");
        }
    }
}

#[tokio::test]
async fn pending_completed_and_restart_uncertain_attempts_hold_album_without_repeated_searches() {
    let f = Fixture::new().await;
    f.rows(json!([listing('1', TITLE)]), Duration::ZERO).await;
    let sub = f.save(Fixture::config());
    assert_eq!(f.search(&sub).await.state, "completed");
    let task_id = f.runs(&sub).items[0].submitted_task_ids[0].clone();
    for state in [
        DownloadTaskState::Awaiting,
        DownloadTaskState::Completed,
        DownloadTaskState::Uncertain,
    ] {
        f.engine
            .db
            .update::<DownloadTask>("download_tasks", &task_id, |task| task.state = state)
            .unwrap();
        assert_eq!(f.search(&sub).await.state, "completed");
        assert_eq!(f.requests("/api/v1/search").await, 1);
    }
    let reopened = Engine::with_vault(&f.root.path().join("profile"), f.vault.clone()).unwrap();
    assert_eq!(
        reopened.music_subscription_progress().unwrap()[0].state,
        MusicSubscriptionState::Review
    );
    reopened.run_music_subscriptions(true).await.unwrap();
    assert_eq!(f.requests("/api/v1/search").await, 1);
}

#[tokio::test]
async fn manual_acquisition_through_another_immutable_target_holds_the_same_album_edition() {
    let f = Fixture::new().await;
    f.rows(json!([listing('1', TITLE)]), Duration::ZERO).await;
    let search = f
        .engine
        .search_music_resources(&f.target.id, None)
        .await
        .unwrap();
    let resource = &search.candidates[0].release.guid;
    let destination = f.engine.download_destination(resource, None, None).unwrap();
    let manual = f
        .engine
        .submit_music_resource_reviewed(MusicResourceRequest {
            target_id: f.target.id.clone(),
            release_id: resource.clone(),
            directory: None,
            downloader_id: None,
            expected_destination: destination.fingerprint,
            expected_search: search.id,
            allow_candidate: false,
        })
        .await
        .unwrap();
    let separate = f
        .engine
        .music_acquisition_target(ALBUM, EDITION)
        .await
        .unwrap();
    assert_ne!(separate.id, f.target.id);
    let sub = f
        .engine
        .save_music_subscription(MusicSubscriptionRequest {
            id: None,
            expected_revision: None,
            target_id: separate.id,
            config: Fixture::config(),
        })
        .unwrap();
    assert_eq!(f.search(&sub).await.state, "completed");
    let progress = f.engine.music_subscription_progress().unwrap().remove(0);
    assert_eq!(progress.active_task_ids, [manual.id]);
    assert_eq!(f.requests("/api/v1/search").await, 1);
    assert_eq!(f.requests("/api/v2/torrents/add").await, 1);
}

#[tokio::test]
async fn changed_verified_library_evidence_during_authentication_stops_an_upgrade_before_write() {
    let f = Fixture::new().await;
    let destinations = f.organize(false, "baseline-library").await;
    let mut config = Fixture::config();
    config.allow_upgrades = true;
    config.upgrade_until_score = Some(96);
    let sub = f.save(config);
    f.rows(json!([listing('1', TITLE)]), Duration::ZERO).await;
    Mock::given(path("/api/v2/auth/login"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_string("Ok.")
                .set_delay(Duration::from_millis(350)),
        )
        .with_priority(1)
        .mount(&f.server)
        .await;
    let job = f.engine.start_music_subscription_search(&sub.id).unwrap();
    f.requested("/api/v2/auth/login").await;
    fs::remove_file(&destinations[0]).unwrap();
    assert_eq!(stopped(&f.engine, &job.id).await.state, "failed");
    assert_eq!(
        f.runs(&sub).items[0].error_code.as_deref(),
        Some("music_subscription_library_changed")
    );
    assert_eq!(f.requests("/api/v2/torrents/add").await, 0);
}

#[tokio::test]
async fn actual_rss_feed_selection_submits_once_and_survives_restart_without_music_search() {
    let f = Fixture::new().await;
    let allowed = f.feed("allowed", '1').await;
    f.feed("unselected", '2').await;
    let mut config = Fixture::config();
    config.source = SubscriptionSource::Rss;
    config.source_policy.rss_feed_ids = Some(vec![allowed.id.clone()]);
    let sub = f.save(config);
    assert_eq!(
        f.engine
            .start_music_subscription_search(&sub.id)
            .unwrap_err()
            .code,
        "music_subscription_search_disabled"
    );
    f.engine.run_rss(true).await.unwrap();
    assert_eq!(f.requests("/api/v2/torrents/add").await, 1);
    assert_eq!(f.requests("/api/v1/search").await, 0);
    let run = &f.runs(&sub).items[0];
    assert_eq!(run.trigger, MusicSubscriptionTrigger::Rss);
    assert_eq!(run.submitted_task_ids.len(), 1);
    let reopened = Engine::with_vault(&f.root.path().join("profile"), f.vault.clone()).unwrap();
    reopened.run_rss(true).await.unwrap();
    assert_eq!(f.requests("/api/v2/torrents/add").await, 1);
}

#[tokio::test]
async fn rss_credential_rotation_while_authenticating_blocks_write_and_keeps_feed_fetch_successful()
{
    let f = Fixture::new().await;
    let feed = f.feed("album-feed", '1').await;
    Mock::given(path("/api/v2/auth/login"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_string("Ok.")
                .set_delay(Duration::from_millis(350)),
        )
        .with_priority(1)
        .mount(&f.server)
        .await;
    let mut config = Fixture::config();
    config.source = SubscriptionSource::Rss;
    let sub = f.save(config);
    let engine = f.engine.clone();
    let running = tokio::spawn(async move { engine.run_rss(true).await });
    f.requested("/api/v2/auth/login").await;
    f.engine
        .save_rss_feed(
            feed.clone(),
            Some(&format!("{}/album-feed?passkey=new-secret", f.server.uri())),
        )
        .unwrap();
    running.await.unwrap().unwrap();
    assert_eq!(f.requests("/api/v2/torrents/add").await, 0);
    assert_eq!(
        f.runs(&sub).items[0].state,
        MusicSubscriptionRunState::Failed
    );
    assert!(f
        .engine
        .rss_feeds()
        .unwrap()
        .into_iter()
        .find(|saved| saved.id == feed.id)
        .unwrap()
        .last_error
        .is_none());
}

#[tokio::test]
async fn exact_distinct_measured_receipts_drive_completion_and_real_quality_upgrades() {
    let f = Fixture::new().await;
    let lossy_destinations = f.organize(false, "lossy-library").await;
    let mut config = Fixture::config();
    config.allow_upgrades = true;
    config.upgrade_until_score = Some(96);
    config.audio_policy = MusicAudioPolicy {
        qualities: vec![MusicAudioQuality::Lossless],
        ..Default::default()
    };
    let sub = f.save(config);
    let progress = f.engine.music_subscription_progress().unwrap().remove(0);
    assert!(progress.coverage.as_ref().unwrap().complete);
    assert_eq!(progress.coverage.as_ref().unwrap().present_tracks, 2);
    assert_eq!(progress.quality.as_ref().unwrap().measured_tracks, 2);
    assert!(!progress.quality.as_ref().unwrap().policy_satisfied);
    f.rows(
        json!([
            listing('1', "Test Artist - Album 夜曲 MP3 128kbps"),
            listing('2', TITLE)
        ]),
        Duration::ZERO,
    )
    .await;
    assert_eq!(f.search(&sub).await.state, "completed");
    assert_eq!(f.requests("/api/v2/torrents/add").await, 1);
    let task_id = f.runs(&sub).items[0].submitted_task_ids[0].clone();
    f.engine
        .db
        .update::<DownloadTask>("download_tasks", &task_id, |task| {
            task.state = DownloadTaskState::Completed
        })
        .unwrap();
    assert_eq!(
        f.engine.music_subscription_progress().unwrap()[0].state,
        MusicSubscriptionState::Downloading
    );
    assert_eq!(f.search(&sub).await.state, "completed");
    assert_eq!(f.requests("/api/v1/search").await, 1);
    // Keep the old lower-quality copies: they must not hide current improved
    // proofs when every exact edition track receives a new FLAC publication.
    f.organize(true, "hires-library").await;
    assert!(lossy_destinations
        .iter()
        .all(|destination| std::path::Path::new(destination).is_file()));
    let progress = f.engine.music_subscription_progress().unwrap().remove(0);
    assert_eq!(progress.state, MusicSubscriptionState::Complete);
    assert_eq!(progress.quality.as_ref().unwrap().lowest_score, Some(96));
    assert_eq!(progress.coverage.as_ref().unwrap().present_tracks, 2);
    f.engine.run_music_subscriptions(true).await.unwrap();
    assert_eq!(f.requests("/api/v2/torrents/add").await, 1);
}
