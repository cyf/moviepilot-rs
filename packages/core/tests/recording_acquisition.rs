//! Independent recording acquisition contracts exercise HTTP, durable download
//! state and real mapped audio without inventing an album or edition identity.
use moviepilot_core::{
    commands::CommandRequest,
    downloads::connections::DownloaderConfig,
    models::{DownloadTask, DownloadTaskState, DownloaderKind, PathMapping},
    music::{
        acquisition::{MusicAudioPolicy, MusicAudioQuality, MusicResourceRequest},
        recording_acquisition::{MusicRecordingAcquisitionTarget, MusicRecordingResourceSearch},
    },
    vault::Vault,
    AppError, Engine, Result,
};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tempfile::tempdir;
use wiremock::{
    matchers::{method, path, query_param},
    Mock, MockServer, ResponseTemplate,
};

const ARTIST: &str = "056e4f3e-d505-4dad-8ec1-d04f521cbb56";
const RECORDING: &str = "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb";
const OTHER: &str = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
const LIVE: &str = "cccccccc-cccc-cccc-cccc-cccccccccccc";
const HASH: &str = "1111111111111111111111111111111111111111";
const TITLE: &str = "One More Time 夜曲";
const LISTING: &str = "Daft Punk - One More Time 夜曲 FLAC 24bit 96kHz";

#[derive(Default)]
struct MemoryVault(Mutex<HashMap<String, String>>);
impl Vault for MemoryVault {
    fn get(&self, key: &str) -> Result<String> {
        self.0
            .lock()
            .unwrap()
            .get(key)
            .cloned()
            .ok_or_else(|| AppError::new("credentials", "Missing isolated credential"))
    }
    fn set(&self, key: &str, value: &str) -> Result<()> {
        self.0.lock().unwrap().insert(key.into(), value.into());
        Ok(())
    }
}

fn recording(id: &str) -> Value {
    json!({
        "id":id, "title":TITLE, "length":1500, "video":false,
        "first-release-date":"2001-02", "isrcs":["GB1AB9900001"],
        "aliases":[{"name":"夜曲别名"}],
        "artist-credit":[{"name":"Daft Punk", "artist":{"id":ARTIST,"name":"Daft Punk"}}],
        "disambiguation":if id == LIVE { json!("live at Wembley 1986") } else { Value::Null }
    })
}

fn resource(hash: &str, title: &str) -> Value {
    json!({
        "guid":format!("https://tracker.invalid/resource/{hash}?passkey=private-guid"),
        "title":title, "description":"https://tracker.invalid/download?passkey=private-description",
        "indexer":"Recording fixture", "downloadUrl":format!("magnet:?xt=urn:btih:{hash}"),
        "protocol":"torrent", "size":123456, "seeders":8,
        "categories":[{"id":3000,"name":"Audio"}]
    })
}

async fn setup(root: &Path, server: &MockServer, vault: Arc<MemoryVault>) -> Arc<Engine> {
    let engine = Engine::with_vault(root, vault).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.musicbrainz_url = format!("{}/ws/2", server.uri());
    settings.prowlarr_url = server.uri();
    settings.qbittorrent_url = server.uri();
    settings.download_directory = Some("/downloads/recordings".into());
    engine.save_settings(settings).unwrap();
    engine
        .set_secret("prowlarr_key", "private-indexer")
        .unwrap();
    let password = uuid::Uuid::new_v4().simple().to_string();
    engine
        .set_secret("qbittorrent_password", &password)
        .unwrap();
    for id in [RECORDING, OTHER, LIVE] {
        Mock::given(method("GET"))
            .and(path(format!("/ws/2/recording/{id}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(recording(id)))
            .mount(server)
            .await;
    }
    Mock::given(method("POST"))
        .and(path("/api/v2/auth/login"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
        .mount(server)
        .await;
    engine
}

async fn target(engine: &Engine) -> MusicRecordingAcquisitionTarget {
    engine
        .music_recording_acquisition_target(RECORDING)
        .await
        .unwrap()
}

async fn search(
    engine: &Engine,
    server: &MockServer,
    target: &str,
    rows: Value,
    policy: MusicAudioPolicy,
) -> MusicRecordingResourceSearch {
    Mock::given(method("GET"))
        .and(path("/api/v1/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(rows))
        .with_priority(1)
        .up_to_n_times(1)
        .mount(server)
        .await;
    engine
        .search_recording_resources_with_policy(target, None, policy)
        .await
        .unwrap()
}

fn request(
    engine: &Engine,
    search: &MusicRecordingResourceSearch,
    index: usize,
) -> MusicResourceRequest {
    let release_id = search.candidates[index].release.guid.clone();
    let destination = engine
        .download_destination(&release_id, None, None)
        .unwrap();
    MusicResourceRequest {
        target_id: search.target.id.clone(),
        release_id,
        directory: None,
        downloader_id: None,
        expected_destination: destination.fingerprint,
        expected_search: search.id.clone(),
        allow_candidate: false,
    }
}

async fn accept(server: &MockServer, expected: u64) {
    Mock::given(method("POST"))
        .and(path("/api/v2/torrents/add"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
        .expect(expected)
        .mount(server)
        .await;
}

fn hires() -> MusicAudioPolicy {
    MusicAudioPolicy {
        qualities: vec![MusicAudioQuality::Hires],
        format_pattern: Some("^flac$".into()),
        min_bit_depth: Some(24),
        min_sample_rate_hz: Some(96000),
        ..Default::default()
    }
}

fn status(search: &MusicRecordingResourceSearch, index: usize) -> Value {
    serde_json::to_value(&search.candidates[index].matching).unwrap()["status"].clone()
}

#[tokio::test]
async fn recording_targets_need_no_album_and_equal_titles_do_not_merge_distinct_recordings() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let vault = Arc::new(MemoryVault::default());
    let engine = setup(root.path(), &server, vault.clone()).await;
    let before = vault.0.lock().unwrap().clone();
    let a = target(&engine).await;
    let b = engine
        .music_recording_acquisition_target(OTHER)
        .await
        .unwrap();
    assert_ne!(a.id, b.id);
    assert_eq!(a.recording.title, b.recording.title);
    assert_ne!(a.recording.id, b.recording.id);
    assert_eq!(a.recording.id, RECORDING);
    assert_eq!(a.recording.first_release_date.as_deref(), Some("2001-02"));
    assert_eq!(a.recording.metadata.total_tracks, None);
    let serialized = serde_json::to_value(&a).unwrap();
    for absent in ["album", "release", "tracks", "tracks_complete"] {
        assert!(
            serialized.get(absent).is_none(),
            "recording invented {absent}"
        );
    }
    assert_eq!(engine.music_acquisitions(1).unwrap().total, 0);
    assert_eq!(engine.music_recording_acquisitions(1).unwrap().total, 0);
    assert!(engine
        .db
        .list::<Value>("download_tasks")
        .unwrap()
        .is_empty());
    assert_eq!(*vault.0.lock().unwrap(), before);
    let calls = server.received_requests().await.unwrap();
    assert_eq!(calls.len(), 2);
    assert!(calls
        .iter()
        .all(|call| call.url.path().contains("/recording/")));
    assert!(calls
        .iter()
        .all(|call| !call.headers.contains_key("authorization")));
    for invalid in [
        "",
        "not-an-id",
        "../../recording",
        "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbb\nbb",
    ] {
        assert!(engine
            .music_recording_acquisition_target(invalid)
            .await
            .is_err());
    }
    assert_eq!(server.received_requests().await.unwrap().len(), 2);
    let normalized = engine
        .music_recording_acquisition_target(&format!("\n{}\t", RECORDING.to_uppercase()))
        .await
        .unwrap();
    assert_eq!(normalized.recording.id, RECORDING);
    assert_eq!(server.received_requests().await.unwrap().len(), 3);
}

#[tokio::test]
async fn normalized_source_category_artist_aliases_versions_and_explicit_identity_are_independent()
{
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server, Arc::default()).await;
    let target = target(&engine).await;
    let titles = [LISTING,
        "Other Artist - One More Time 夜曲 FLAC 24bit 96kHz",
        "Daft Punk - One More Time 夜曲 (Live) FLAC 24bit 96kHz",
        "Daft Punk - One More Time 夜曲 (Remix) FLAC 24bit 96kHz",
        "Daft Punk - 夜曲别名 FLAC 24bit 96kHz",
        "Daft Punk - One More Time 夜曲 FLAC MusicBrainz Recording ID: aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa",
        LISTING, LISTING, LISTING];
    let mut rows = titles
        .iter()
        .enumerate()
        .map(|(index, title)| resource(&format!("{:040x}", index + 1), title))
        .collect::<Vec<_>>();
    rows[6]["categories"] = json!([]);
    rows[7]["categories"] = json!([{"id":2000}]);
    rows[8]["categories"] = json!([{"id":3000},{"id":5000}]);
    let found = search(
        &engine,
        &server,
        &target.id,
        json!(rows),
        MusicAudioPolicy::default(),
    )
    .await;
    let facts = serde_json::to_value(&found).unwrap();
    assert_eq!(found.candidates.len(), 9);
    for (index, expected) in [
        (0, "matched"),
        (1, "rejected"),
        (2, "rejected"),
        (3, "rejected"),
        (4, "matched"),
        (5, "rejected"),
        (6, "candidate"),
        (7, "rejected"),
        (8, "rejected"),
    ] {
        assert_eq!(
            status(&found, index),
            json!(expected),
            "{}: {:?}",
            titles[index],
            found.candidates[index].matching
        );
    }
    assert_eq!(
        facts["candidates"][0]["release"]["attributes"]["media_category"],
        "music"
    );
    assert_eq!(
        facts["candidates"][6]["matching"]["reasons"],
        json!(["category_unverified"])
    );
    assert_eq!(
        facts["candidates"][8]["release"]["attributes"]["media_category"],
        "mixed"
    );
    assert_eq!(found.query, format!("Daft Punk {TITLE}"));
    assert!(found.candidates[0].release.download_url.is_empty());
    assert!(found.candidates[0].release.description.is_empty());
    for private in ["private-", "passkey", "magnet:"] {
        assert!(!facts.to_string().contains(private));
    }
}

#[tokio::test]
async fn a_live_recording_requires_its_own_performance_context_without_using_album_types() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server, Arc::default()).await;
    let target = engine
        .music_recording_acquisition_target(LIVE)
        .await
        .unwrap();
    let titles = [
        LISTING,
        "Daft Punk - One More Time 夜曲 (Live at Wembley 1986) FLAC",
        "Daft Punk - One More Time 夜曲 (Live at Wembley 1987) FLAC",
        "Daft Punk - One More Time 夜曲 (Remix) FLAC",
    ];
    let found = search(
        &engine,
        &server,
        &target.id,
        json!(titles
            .iter()
            .enumerate()
            .map(|(i, title)| resource(&format!("{:040x}", i + 1), title))
            .collect::<Vec<_>>()),
        MusicAudioPolicy::default(),
    )
    .await;
    for (index, expected) in [
        (0, "candidate"),
        (1, "matched"),
        (2, "rejected"),
        (3, "rejected"),
    ] {
        assert_eq!(status(&found, index), json!(expected), "{}", titles[index]);
    }
    assert!(
        serde_json::to_value(&found.candidates[0].matching).unwrap()["reasons"]
            .as_array()
            .unwrap()
            .contains(&json!("recording_version_unverified"))
    );
}

#[tokio::test]
async fn candidate_consent_never_overrides_audio_policy_or_conflicting_identity() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server, Arc::default()).await;
    let target = target(&engine).await;
    let mut uncertain = resource(HASH, LISTING);
    uncertain["categories"] = json!([]);
    let found = search(
        &engine,
        &server,
        &target.id,
        json!([
            uncertain,
            resource(
                "2222222222222222222222222222222222222222",
                "Daft Punk - Unrelated FLAC 24bit 96kHz"
            ),
            resource(
                "3333333333333333333333333333333333333333",
                "Daft Punk - One More Time 夜曲 MP3 128kbps"
            )
        ]),
        hires(),
    )
    .await;
    assert_eq!(
        engine
            .submit_recording_resource_reviewed(request(&engine, &found, 0))
            .await
            .unwrap_err()
            .code,
        "music_resource_review"
    );
    for (index, code) in [(1, "music_resource_rejected"), (2, "music_resource_policy")] {
        let mut blocked = request(&engine, &found, index);
        blocked.allow_candidate = true;
        assert_eq!(
            engine
                .submit_recording_resource_reviewed(blocked)
                .await
                .unwrap_err()
                .code,
            code
        );
    }
    assert_eq!(engine.music_recording_acquisitions(1).unwrap().total, 0);
    accept(&server, 1).await;
    let mut confirmed = request(&engine, &found, 0);
    confirmed.allow_candidate = true;
    engine
        .submit_recording_resource_reviewed(confirmed)
        .await
        .unwrap();
    let history = engine.music_recording_acquisitions(1).unwrap();
    assert!(history.items[0].review.allow_candidate);
    assert_eq!(history.items[0].review.policy, hires());
    assert_eq!(
        serde_json::to_value(&history.items[0].review.candidate.matching).unwrap()["status"],
        "candidate"
    );
}

#[tokio::test]
async fn recording_identity_review_task_and_duplicate_claim_are_atomic_before_remote_submission() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let vault = Arc::new(MemoryVault::default());
    let engine = setup(root.path(), &server, vault.clone()).await;
    let target = target(&engine).await;
    let found = search(
        &engine,
        &server,
        &target.id,
        json!([resource(HASH, LISTING)]),
        hires(),
    )
    .await;
    let weak = Arc::downgrade(&engine);
    let search_id = found.id.clone();
    let target_id = target.id.clone();
    Mock::given(method("POST"))
        .and(path("/api/v2/torrents/add"))
        .respond_with(move |call: &wiremock::Request| {
            let engine = weak.upgrade().unwrap();
            let history = engine.music_recording_acquisitions(1).unwrap();
            assert_eq!(history.total, 1);
            let item = &history.items[0];
            assert_eq!(item.target.recording.id, RECORDING);
            assert_eq!(item.target.id, target_id);
            assert_eq!(item.review.search_id, search_id);
            assert_eq!(item.review.policy, hires());
            assert_eq!(item.task.state, DownloadTaskState::Submitting);
            assert!(item.task.media.is_none());
            assert!(engine
                .db
                .has_claim(&format!("download:{}", item.task.release_id))
                .unwrap());
            assert_eq!(engine.music_acquisitions(1).unwrap().total, 0);
            let fields = url::form_urlencoded::parse(&call.body)
                .into_owned()
                .collect::<HashMap<_, _>>();
            assert_eq!(fields["savepath"], "/downloads/recordings");
            assert_eq!(fields["tags"], item.task.reference.as_deref().unwrap());
            ResponseTemplate::new(200).set_body_string("Ok.")
        })
        .expect(1)
        .mount(&server)
        .await;
    let job = engine
        .submit_recording_resource_reviewed(request(&engine, &found, 0))
        .await
        .unwrap();
    let before = serde_json::to_value(engine.music_recording_acquisitions(1).unwrap()).unwrap();
    assert_eq!(before["items"][0]["task"]["id"], job.id);
    assert_eq!(before["items"][0]["task"]["state"], "awaiting");
    assert_eq!(
        engine.music_download_source(&job.id).unwrap_err().code,
        "music_download_incomplete"
    );
    drop(engine);
    let engine = Engine::with_vault(root.path(), vault).unwrap();
    assert_eq!(
        serde_json::to_value(engine.music_recording_acquisitions(1).unwrap()).unwrap(),
        before
    );
    let encoded = before.to_string();
    for private in ["private-", "passkey", "magnet:", "downloadUrl"] {
        assert!(!encoded.contains(private));
    }
}

#[tokio::test]
async fn cross_target_membership_provider_cache_destination_and_catalog_changes_require_new_reviews(
) {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server, Arc::default()).await;
    let a = target(&engine).await;
    let b = target(&engine).await;
    let found = search(
        &engine,
        &server,
        &a.id,
        json!([resource(HASH, LISTING)]),
        MusicAudioPolicy::default(),
    )
    .await;
    let original = request(&engine, &found, 0);
    let mut foreign = original.clone();
    foreign.target_id = b.id;
    assert_eq!(
        engine
            .submit_recording_resource_reviewed(foreign)
            .await
            .unwrap_err()
            .code,
        "music_resource_membership"
    );
    accept(&server, 0).await;
    engine
        .set_secret("prowlarr_key", "changed-credential")
        .unwrap();
    assert_eq!(
        engine
            .submit_recording_resource_reviewed(original.clone())
            .await
            .unwrap_err()
            .code,
        "music_resource_changed"
    );
    engine
        .set_secret("prowlarr_key", "private-indexer")
        .unwrap();
    Mock::given(path("/api/v1/search"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!([resource(HASH, "Changed recording MP3")])),
        )
        .with_priority(1)
        .up_to_n_times(1)
        .mount(&server)
        .await;
    engine.search("Changed recording").await.unwrap();
    assert_eq!(
        engine
            .submit_recording_resource_reviewed(original)
            .await
            .unwrap_err()
            .code,
        "music_resource_changed"
    );
    let current = search(
        &engine,
        &server,
        &a.id,
        json!([resource(HASH, LISTING)]),
        MusicAudioPolicy::default(),
    )
    .await;
    let reviewed = request(&engine, &current, 0);
    let mut settings = engine.settings().unwrap();
    settings.download_directory = Some("/changed-destination".into());
    engine.save_settings(settings).unwrap();
    assert_eq!(
        engine
            .submit_recording_resource_reviewed(reviewed)
            .await
            .unwrap_err()
            .code,
        "download_destination_changed"
    );
    let mut settings = engine.settings().unwrap();
    settings.musicbrainz_url = format!("{}/changed", server.uri());
    engine.save_settings(settings).unwrap();
    assert_eq!(
        engine
            .search_recording_resources_with_policy(&a.id, None, MusicAudioPolicy::default())
            .await
            .unwrap_err()
            .code,
        "music_recording_catalog_changed"
    );
    assert_eq!(engine.music_recording_acquisitions(1).unwrap().total, 0);
}

#[tokio::test]
async fn obsolete_searches_cannot_replace_the_latest_policy_or_authorize_submission() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server, Arc::default()).await;
    let target = target(&engine).await;
    let signal = Arc::new(AtomicBool::new(false));
    let entered = signal.clone();
    Mock::given(path("/api/v1/search"))
        .and(query_param("query", "Slow query"))
        .respond_with(move |_: &wiremock::Request| {
            entered.store(true, Ordering::SeqCst);
            ResponseTemplate::new(200)
                .set_body_json(json!([resource(HASH, LISTING)]))
                .set_delay(Duration::from_millis(250))
        })
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/api/v1/search"))
        .and(query_param("query", "Current query"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([resource(HASH, LISTING)])))
        .expect(1)
        .mount(&server)
        .await;
    let runner = engine.clone();
    let target_id = target.id.clone();
    let old = tokio::spawn(async move {
        runner
            .search_recording_resources_with_policy(
                &target_id,
                Some("Slow query"),
                MusicAudioPolicy::default(),
            )
            .await
    });
    tokio::time::timeout(Duration::from_secs(3), async {
        while !signal.load(Ordering::SeqCst) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let latest = engine
        .search_recording_resources_with_policy(&target.id, Some("Current query"), hires())
        .await
        .unwrap();
    assert_eq!(
        old.await.unwrap().unwrap_err().code,
        "music_resource_changed"
    );
    let saved: Value = engine
        .db
        .get("music_recording_resource_searches", &target.id)
        .unwrap()
        .unwrap();
    assert_eq!(saved["id"], latest.id);
    assert_eq!(saved["policy"], serde_json::to_value(hires()).unwrap());
    let mut obsolete = request(&engine, &latest, 0);
    obsolete.expected_search = uuid::Uuid::new_v4().to_string();
    assert_eq!(
        engine
            .submit_recording_resource_reviewed(obsolete)
            .await
            .unwrap_err()
            .code,
        "music_resource_changed"
    );
    accept(&server, 1).await;
    engine
        .submit_recording_resource_reviewed(request(&engine, &latest, 0))
        .await
        .unwrap();
}

#[tokio::test]
async fn invalid_policy_queries_and_provider_authentication_do_not_mutate_download_state() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server, Arc::default()).await;
    let target = target(&engine).await;
    let before = server.received_requests().await.unwrap().len();
    for query in [String::new(), "x".repeat(201), "recording\nsecret".into()] {
        assert_eq!(
            engine
                .search_recording_resources_with_policy(
                    &target.id,
                    Some(&query),
                    MusicAudioPolicy::default()
                )
                .await
                .unwrap_err()
                .code,
            "music_query"
        );
    }
    let invalid = MusicAudioPolicy {
        format_pattern: Some("[".into()),
        ..Default::default()
    };
    assert_eq!(
        engine
            .search_recording_resources_with_policy(&target.id, None, invalid)
            .await
            .unwrap_err()
            .code,
        "music_audio_policy"
    );
    assert_eq!(server.received_requests().await.unwrap().len(), before);
    Mock::given(path("/api/v1/search"))
        .respond_with(ResponseTemplate::new(401).set_body_string("private-provider-body"))
        .expect(1)
        .mount(&server)
        .await;
    let found = engine
        .search_recording_resources_with_policy(
            &target.id,
            Some("Reviewed recording"),
            MusicAudioPolicy::default(),
        )
        .await
        .unwrap();
    assert_eq!(found.query, "Reviewed recording");
    assert!(found.candidates.is_empty());
    assert_eq!(found.searched, 0);
    assert_eq!(found.failures[0].code, "authentication");
    assert!(!serde_json::to_string(&found)
        .unwrap()
        .contains("private-provider-body"));
    assert!(engine
        .db
        .list::<Value>("download_tasks")
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn definite_authentication_failure_preserves_recording_review_and_releases_duplicate_claim() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server, Arc::default()).await;
    let target = target(&engine).await;
    let found = search(
        &engine,
        &server,
        &target.id,
        json!([resource(HASH, LISTING)]),
        MusicAudioPolicy::default(),
    )
    .await;
    let rejected = Arc::new(AtomicBool::new(true));
    let reject = rejected.clone();
    Mock::given(path("/api/v2/auth/login"))
        .respond_with(move |_: &wiremock::Request| {
            if reject.load(Ordering::SeqCst) {
                ResponseTemplate::new(403)
            } else {
                ResponseTemplate::new(200).set_body_string("Ok.")
            }
        })
        .with_priority(1)
        .mount(&server)
        .await;
    let original = request(&engine, &found, 0);
    assert_eq!(
        engine
            .submit_recording_resource_reviewed(original.clone())
            .await
            .unwrap_err()
            .code,
        "authentication"
    );
    let first = engine.music_recording_acquisitions(1).unwrap();
    assert_eq!(first.items[0].task.state, DownloadTaskState::Failed);
    assert_eq!(first.items[0].review.search_id, found.id);
    assert!(!engine
        .db
        .has_claim(&format!("download:{}", original.release_id))
        .unwrap());
    rejected.store(false, Ordering::SeqCst);
    accept(&server, 1).await;
    engine
        .submit_recording_resource_reviewed(original)
        .await
        .unwrap();
    assert_eq!(engine.music_recording_acquisitions(1).unwrap().total, 2);
}

#[tokio::test]
async fn provider_or_review_changes_during_authentication_block_remote_mutation() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server, Arc::default()).await;
    let target = target(&engine).await;
    let found = search(
        &engine,
        &server,
        &target.id,
        json!([resource(HASH, LISTING)]),
        MusicAudioPolicy::default(),
    )
    .await;
    let weak = Arc::downgrade(&engine);
    let target_id = target.id.clone();
    Mock::given(path("/api/v2/auth/login"))
        .respond_with(move |_: &wiremock::Request| {
            let engine = weak.upgrade().unwrap();
            let mut saved: Value = engine
                .db
                .get("music_recording_resource_searches", &target_id)
                .unwrap()
                .unwrap();
            saved["id"] = json!(uuid::Uuid::new_v4().to_string());
            engine
                .db
                .put("music_recording_resource_searches", &target_id, &saved)
                .unwrap();
            engine
                .set_secret("prowlarr_key", "changed-during-auth")
                .unwrap();
            ResponseTemplate::new(200).set_body_string("Ok.")
        })
        .with_priority(1)
        .expect(1)
        .mount(&server)
        .await;
    accept(&server, 0).await;
    assert_eq!(
        engine
            .submit_recording_resource_reviewed(request(&engine, &found, 0))
            .await
            .unwrap_err()
            .code,
        "music_resource_changed"
    );
    let item = engine
        .music_recording_acquisitions(1)
        .unwrap()
        .items
        .remove(0);
    assert_eq!(item.task.state, DownloadTaskState::Failed);
    assert_eq!(item.review.search_id, found.id);
}

#[tokio::test]
async fn interrupted_submission_survives_restart_and_blocks_replay_for_a_second_recording() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let vault = Arc::new(MemoryVault::default());
    let engine = setup(root.path(), &server, vault.clone()).await;
    let target = target(&engine).await;
    let found = search(
        &engine,
        &server,
        &target.id,
        json!([resource(HASH, LISTING)]),
        MusicAudioPolicy::default(),
    )
    .await;
    let signal = Arc::new(AtomicBool::new(false));
    let entered = signal.clone();
    Mock::given(path("/api/v2/torrents/add"))
        .respond_with(move |_: &wiremock::Request| {
            entered.store(true, Ordering::SeqCst);
            ResponseTemplate::new(200)
                .set_body_string("Ok.")
                .set_delay(Duration::from_secs(5))
        })
        .expect(1)
        .mount(&server)
        .await;
    let reviewed = request(&engine, &found, 0);
    let runner = engine.clone();
    let pending =
        tokio::spawn(async move { runner.submit_recording_resource_reviewed(reviewed).await });
    tokio::time::timeout(Duration::from_secs(3), async {
        while !signal.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    pending.abort();
    assert!(pending.await.unwrap_err().is_cancelled());
    drop(engine);
    let engine = Engine::with_vault(root.path(), vault).unwrap();
    let history = engine.music_recording_acquisitions(1).unwrap();
    assert_eq!(history.total, 1);
    assert_eq!(history.items[0].task.state, DownloadTaskState::Uncertain);
    assert_eq!(
        history.items[0].task.error_code.as_deref(),
        Some("download_interrupted")
    );
    let next = engine
        .music_recording_acquisition_target(OTHER)
        .await
        .unwrap();
    let repeated = search(
        &engine,
        &server,
        &next.id,
        json!([resource(HASH, LISTING)]),
        MusicAudioPolicy::default(),
    )
    .await;
    assert_eq!(
        engine
            .submit_recording_resource_reviewed(request(&engine, &repeated, 0))
            .await
            .unwrap_err()
            .code,
        "duplicate"
    );
    assert_eq!(engine.music_recording_acquisitions(1).unwrap().total, 1);
}

#[tokio::test]
async fn observed_completion_mapping_and_scan_keep_recordings_out_of_video_and_album_automation() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let vault = Arc::new(MemoryVault::default());
    let engine = setup(root.path(), &server, vault.clone()).await;
    let local = root.path().join("mapped");
    std::fs::create_dir(&local).unwrap();
    let audio = local.join("track.flac");
    let original = include_bytes!("fixtures/audio/flac-16-44100.flac");
    std::fs::write(&audio, original).unwrap();
    let recording_password = uuid::Uuid::new_v4().simple().to_string();
    let downloader = engine
        .save_downloader_connection(
            DownloaderConfig {
                id: String::new(),
                revision: String::new(),
                name: "Recording NAS".into(),
                kind: DownloaderKind::Qbittorrent,
                url: server.uri(),
                username: "recording-user".into(),
                enabled: true,
                download_directory: Some("/remote/music".into()),
                path_mappings: vec![PathMapping {
                    remote: "/remote/music".into(),
                    local: local.to_string_lossy().into_owned(),
                }],
            },
            Some(recording_password),
        )
        .unwrap();
    let target = target(&engine).await;
    let found = search(
        &engine,
        &server,
        &target.id,
        json!([resource(HASH, LISTING)]),
        MusicAudioPolicy::default(),
    )
    .await;
    let mut reviewed = request(&engine, &found, 0);
    reviewed.downloader_id = Some(downloader.config.id.clone());
    reviewed.expected_destination = engine
        .download_destination(&reviewed.release_id, Some(&downloader.config.id), None)
        .unwrap()
        .fingerprint;
    accept(&server, 1).await;
    let job = engine
        .submit_recording_resource_reviewed(reviewed)
        .await
        .unwrap();
    assert_eq!(
        engine.music_download_source(&job.id).unwrap_err().code,
        "music_download_incomplete"
    );
    let task: DownloadTask = engine.db.get("download_tasks", &job.id).unwrap().unwrap();
    Mock::given(path("/api/v2/torrents/info")).respond_with(ResponseTemplate::new(200).set_body_json(json!([{
        "hash":HASH,"name":"track.flac","state":"uploading","progress":1.,"category":"moviepilot",
        "tags":task.reference,"content_path":"/remote/music/track.flac","size":original.len()
    }]))).mount(&server).await;
    engine.reconcile_downloads().await.unwrap();
    let source = engine.music_download_source(&job.id).unwrap();
    assert_eq!(source.target_id, target.id);
    assert!(!source.is_directory);
    assert_eq!(
        Path::new(&source.path),
        std::fs::canonicalize(&audio).unwrap()
    );
    assert_eq!(
        Path::new(&source.scan_root),
        std::fs::canonicalize(&local).unwrap()
    );
    let mut settings = engine.settings().unwrap();
    settings.postprocessing.enabled = true;
    engine.save_settings(settings).unwrap();
    engine.schedule_postprocessing().unwrap();
    assert!(engine.postprocess_tasks().unwrap().is_empty());
    assert_eq!(engine.music_processing_tasks(1).unwrap().total, 0);
    let scan = engine.scan_music_download(&job.id).await.unwrap();
    let scanned = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let page = engine.music_library(1).unwrap();
            if page
                .scan
                .as_ref()
                .is_some_and(|item| item.id == scan.id && item.state == "completed")
            {
                break page;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(scanned.files.len(), 1);
    assert_eq!(
        scanned.files[0]
            .evidence
            .properties
            .as_ref()
            .unwrap()
            .bit_depth,
        Some(16)
    );
    assert_eq!(std::fs::read(&audio).unwrap(), original);
    assert_eq!(engine.music_acquisitions(1).unwrap().total, 0);
    drop(engine);
    let engine = Engine::with_vault(root.path(), vault).unwrap();
    assert_eq!(
        engine.music_download_source(&job.id).unwrap().target_id,
        target.id
    );
    let mut config = downloader.config;
    config.path_mappings.clear();
    let saved = engine.save_downloader_connection(config, None).unwrap();
    assert_eq!(
        engine.music_download_source(&job.id).unwrap_err().code,
        "path_mapping"
    );
    let mut config = saved.config;
    config.url = format!("{}/replacement", server.uri());
    let replacement_password = uuid::Uuid::new_v4().simple().to_string();
    engine
        .save_downloader_connection(config, Some(replacement_password))
        .unwrap();
    assert_eq!(
        engine.music_download_source(&job.id).unwrap_err().code,
        "download_connection_changed"
    );
}

#[tokio::test]
async fn history_is_paged_and_tampered_recording_targets_are_rejected() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server, Arc::default()).await;
    let target = target(&engine).await;
    let found = search(
        &engine,
        &server,
        &target.id,
        json!((1..=26)
            .map(|index| resource(&format!("{index:040x}"), LISTING))
            .collect::<Vec<_>>()),
        MusicAudioPolicy::default(),
    )
    .await;
    accept(&server, 26).await;
    for index in 0..26 {
        engine
            .submit_recording_resource_reviewed(request(&engine, &found, index))
            .await
            .unwrap();
    }
    let first = engine.music_recording_acquisitions(1).unwrap();
    let second = engine.music_recording_acquisitions(2).unwrap();
    assert_eq!(
        (
            first.total,
            first.pages,
            first.items.len(),
            second.items.len()
        ),
        (26, 2, 25, 1)
    );
    assert!(first.items.iter().all(|a| a.id != second.items[0].id));
    assert_eq!(
        engine.music_recording_acquisitions(0).unwrap_err().code,
        "music_query"
    );
    let mut saved: Value = engine
        .db
        .get("music_recording_acquisition_targets", &target.id)
        .unwrap()
        .unwrap();
    saved["target"]["recording"]["id"] = json!(OTHER);
    engine
        .db
        .put("music_recording_acquisition_targets", &target.id, &saved)
        .unwrap();
    assert_eq!(
        engine.music_recording_acquisitions(1).unwrap_err().code,
        "music_recording_acquisition_changed"
    );
    assert_eq!(
        engine
            .search_recording_resources_with_policy(&target.id, None, MusicAudioPolicy::default())
            .await
            .unwrap_err()
            .code,
        "music_recording_acquisition_changed"
    );
}

#[tokio::test]
async fn typed_commands_preserve_recording_scope_and_never_accept_an_album_target_id() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server, Arc::default()).await;
    let command: CommandRequest = serde_json::from_value(
        json!({"type":"music_recording_acquisition_target","args":{"recording_id":RECORDING}}),
    )
    .unwrap();
    let target = engine.execute(command).await.unwrap();
    assert_eq!(target["recording"]["id"], RECORDING);
    let command: CommandRequest =
        serde_json::from_value(json!({"type":"music_recording_acquisitions","args":{"page":1}}))
            .unwrap();
    let history = engine.execute(command).await.unwrap();
    assert_eq!(history["total"], 0);
    let command:CommandRequest=serde_json::from_value(json!({"type":"search_recording_resources","args":{"target_id":uuid::Uuid::new_v4().to_string(),"query":null,"policy":null}})).unwrap();
    assert_eq!(
        engine.execute(command).await.unwrap_err().code,
        "music_recording_acquisition_missing"
    );
}
