use moviepilot_core::{
    downloads::connections::DownloaderConfig,
    models::{DownloadTask, DownloadTaskState, DownloaderKind, Job, PathMapping},
    music::acquisition::{
        MusicAcquisitionTarget, MusicAudioPolicy, MusicAudioPolicyReason, MusicAudioQuality,
        MusicResourceEdition, MusicResourceMatchReason, MusicResourceMatchStatus,
        MusicResourceRequest,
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
const ALBUM: &str = "48117b90-a16e-34ca-a514-19c702df1158";
const RELEASE: &str = "098060d4-ba3c-469d-88b0-08642261c7ab";
const TRACK: &str = "5bc23f28-1b3a-33c7-ac1a-5d78c63cd8d1";
const RECORDING: &str = "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb";
const FOREIGN: &str = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
const HASH: &str = "1111111111111111111111111111111111111111";

#[derive(Default)]
struct MemoryVault(Mutex<HashMap<String, String>>);

// Downloader lifecycle fixtures deliberately use the latest search unless the
// scenario captures a specific MusicResourceRequest. Production submissions
// always require an explicit search identity through that request.
trait FixtureSubmission {
    async fn submit_music_resource(
        &self,
        target_id: &str,
        resource_id: &str,
        directory: Option<String>,
        downloader_id: Option<&str>,
        expected_destination: &str,
    ) -> Result<Job>;
}
impl FixtureSubmission for Engine {
    async fn submit_music_resource(
        &self,
        target_id: &str,
        resource_id: &str,
        directory: Option<String>,
        downloader_id: Option<&str>,
        expected_destination: &str,
    ) -> Result<Job> {
        let search: Option<Value> = self.db.get("music_resource_searches", target_id)?;
        let expected_search = search
            .as_ref()
            .and_then(|value| value["id"].as_str())
            .unwrap_or("missing")
            .to_string();
        self.submit_music_resource_reviewed(MusicResourceRequest {
            target_id: target_id.into(),
            release_id: resource_id.into(),
            directory,
            downloader_id: downloader_id.map(str::to_string),
            expected_destination: expected_destination.into(),
            expected_search,
            allow_candidate: false,
        })
        .await
    }
}
impl Vault for MemoryVault {
    fn get(&self, key: &str) -> Result<String> {
        self.0
            .lock()
            .unwrap()
            .get(key)
            .cloned()
            .ok_or_else(|| AppError::new("credentials", "Credential missing"))
    }
    fn set(&self, key: &str, value: &str) -> Result<()> {
        self.0.lock().unwrap().insert(key.into(), value.into());
        Ok(())
    }
}

fn credits() -> Value {
    json!([{"name":"Daft Punk","artist":{"id":ARTIST,"name":"Daft Punk"}}])
}

fn album() -> Value {
    json!({"id":ALBUM,"title":"Discovery 夜曲","primary-type":"Album",
        "first-release-date":"2001-02-26","artist-credit":credits(),
        "releases":[{"id":RELEASE,"date":"2001","status":"Official"}]})
}

fn edition() -> Value {
    json!({"id":RELEASE,"title":"Discovery 夜曲 日本版","date":"2001-03-14","country":"JP",
        "status":"Official","release-group":{"id":ALBUM},"artist-credit":credits(),
        "media":[{"position":1,"format":"CD","track-count":1,"tracks":[
            {"id":TRACK,"position":1,"number":"A1","title":"One More Time","length":120000,
            "artist-credit":credits(),"recording":{"id":RECORDING}}]}]})
}

fn resource(hash: &str, title: &str) -> Value {
    json!({"guid":"https://tracker.invalid/private-guid?passkey=private-guid-key",
        "title":title,"description":"https://tracker.invalid/download?passkey=private-description-key",
        "indexer":"Music Tracker","downloadUrl":format!("magnet:?xt=urn:btih:{hash}"),
        "protocol":"torrent","size":123456,"seeders":8})
}

async fn setup(root: &Path, server: &MockServer, vault: Arc<MemoryVault>) -> Arc<Engine> {
    let engine = Engine::with_vault(root, vault).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.musicbrainz_url = format!("{}/ws/2", server.uri());
    settings.prowlarr_url = server.uri();
    settings.qbittorrent_url = server.uri();
    settings.download_directory = Some("/downloads/music".into());
    engine.save_settings(settings).unwrap();
    engine
        .set_secret("prowlarr_key", "private-indexer-key")
        .unwrap();
    let password = uuid::Uuid::new_v4().simple().to_string();
    engine
        .set_secret("qbittorrent_password", &password)
        .unwrap();
    Mock::given(method("GET"))
        .and(path(format!("/ws/2/release-group/{ALBUM}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(album()))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/ws/2/release/{RELEASE}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(edition()))
        .mount(server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v2/auth/login"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
        .mount(server)
        .await;
    engine
}

async fn target(engine: &Engine) -> MusicAcquisitionTarget {
    engine
        .music_acquisition_target(ALBUM, RELEASE)
        .await
        .unwrap()
}

async fn search_rows(server: &MockServer, rows: Value) {
    Mock::given(method("GET"))
        .and(path("/api/v1/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(rows))
        .with_priority(1)
        .up_to_n_times(1)
        .mount(server)
        .await;
}

async fn find(engine: &Engine, server: &MockServer, target_id: &str) -> String {
    search_rows(
        server,
        json!([resource(
            HASH,
            "Daft Punk Discovery 夜曲 日本版 FLAC 24bit 96kHz"
        )]),
    )
    .await;
    engine
        .search_music_resources(target_id, None)
        .await
        .unwrap()
        .candidates
        .remove(0)
        .release
        .guid
}

fn reviewed(engine: &Engine, release_id: &str) -> String {
    engine
        .download_destination(release_id, None, None)
        .unwrap()
        .fingerprint
}

fn reviewed_request(
    engine: &Engine,
    target_id: &str,
    resource_id: &str,
    search_id: &str,
) -> MusicResourceRequest {
    MusicResourceRequest {
        target_id: target_id.into(),
        release_id: resource_id.into(),
        directory: None,
        downloader_id: None,
        expected_destination: reviewed(engine, resource_id),
        expected_search: search_id.into(),
        allow_candidate: false,
    }
}

fn hires_policy() -> MusicAudioPolicy {
    MusicAudioPolicy {
        qualities: vec![MusicAudioQuality::Hires],
        format_pattern: Some("^flac$".into()),
        min_bit_depth: Some(24),
        min_sample_rate_hz: Some(96000),
        ..Default::default()
    }
}

#[tokio::test]
async fn an_older_search_response_cannot_replace_the_latest_reviewed_policy() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server, Arc::default()).await;
    let target = target(&engine).await;
    let entered = Arc::new(AtomicBool::new(false));
    let signal = entered.clone();
    Mock::given(method("GET"))
        .and(path("/api/v1/search"))
        .and(query_param("query", "Slow search"))
        .respond_with(move |_: &wiremock::Request| {
            signal.store(true, Ordering::SeqCst);
            ResponseTemplate::new(200)
                .set_body_json(json!([resource(
                    HASH,
                    "Daft Punk Discovery 夜曲 日本版 FLAC 24bit 96kHz"
                )]))
                .set_delay(Duration::from_millis(300))
        })
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v1/search"))
        .and(query_param("query", "Fast search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([resource(
            HASH,
            "Daft Punk Discovery 夜曲 日本版 FLAC 24bit 96kHz"
        )])))
        .expect(1)
        .mount(&server)
        .await;
    let runner = engine.clone();
    let target_id = target.id.clone();
    let older = tokio::spawn(async move {
        runner
            .search_music_resources(&target_id, Some("Slow search"))
            .await
    });
    tokio::time::timeout(Duration::from_secs(3), async {
        while !entered.load(Ordering::SeqCst) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let current = engine
        .search_music_resources_with_policy(&target.id, Some("Fast search"), hires_policy())
        .await
        .unwrap();
    assert_eq!(
        older.await.unwrap().unwrap_err().code,
        "music_resource_changed"
    );
    let saved: Value = engine
        .db
        .get("music_resource_searches", &target.id)
        .unwrap()
        .unwrap();
    assert_eq!(saved["id"], current.id);
    assert_eq!(
        saved["policy"],
        serde_json::to_value(hires_policy()).unwrap()
    );
    accept(&server, 1).await;
    engine
        .submit_music_resource_reviewed(reviewed_request(
            &engine,
            &target.id,
            &current.candidates[0].release.guid,
            &current.id,
        ))
        .await
        .unwrap();
    assert_eq!(
        engine.music_acquisitions(1).unwrap().items[0]
            .review
            .as_ref()
            .unwrap()
            .search_id,
        current.id
    );
}

#[tokio::test]
async fn oversized_listing_evidence_is_rejected_without_matching_a_truncated_preview() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server, Arc::default()).await;
    let target = target(&engine).await;
    let title = format!(
        "Daft Punk Discovery 夜曲 日本版 FLAC 24bit 96kHz {}",
        "x".repeat(1024 * 1024)
    );
    search_rows(&server, json!([resource(HASH, &title)])).await;
    let found = engine
        .search_music_resources(&target.id, None)
        .await
        .unwrap();
    let candidate = &found.candidates[0];
    assert_eq!(
        candidate.matching.status,
        MusicResourceMatchStatus::Rejected
    );
    assert_eq!(
        candidate.matching.reasons,
        [MusicResourceMatchReason::EvidenceLimit]
    );
    assert!(candidate.release.title.chars().count() <= 513);
    assert!(candidate.release.title.ends_with('…'));
    assert!(candidate.audio.codecs.is_empty());
    assert!(candidate.audio.quality.is_none());
    assert!(serde_json::to_vec(&found).unwrap().len() < 10_000);
    let saved: Value = engine
        .db
        .get("music_resource_searches", &target.id)
        .unwrap()
        .unwrap();
    assert!(serde_json::to_vec(&saved).unwrap().len() < 10_000);
    let request = MusicResourceRequest {
        target_id: target.id,
        release_id: candidate.release.guid.clone(),
        directory: None,
        downloader_id: None,
        expected_destination: "unreviewed".into(),
        expected_search: found.id,
        allow_candidate: true,
    };
    assert_eq!(
        engine
            .submit_music_resource_reviewed(request)
            .await
            .unwrap_err()
            .code,
        "music_resource_rejected"
    );
    assert_eq!(engine.music_acquisitions(1).unwrap().total, 0);
}

#[tokio::test]
async fn replacing_the_reviewed_search_during_authentication_prevents_remote_submission() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server, Arc::default()).await;
    let target = target(&engine).await;
    let resource_id = find(&engine, &server, &target.id).await;
    let original: Value = engine
        .db
        .get("music_resource_searches", &target.id)
        .unwrap()
        .unwrap();
    let search_id = original["id"].as_str().unwrap().to_string();
    let request = reviewed_request(&engine, &target.id, &resource_id, &search_id);
    let weak = Arc::downgrade(&engine);
    let target_id = target.id.clone();
    Mock::given(method("POST"))
        .and(path("/api/v2/auth/login"))
        .respond_with(move |_: &wiremock::Request| {
            let engine = weak.upgrade().unwrap();
            let mut search: Value = engine
                .db
                .get("music_resource_searches", &target_id)
                .unwrap()
                .unwrap();
            search["id"] = json!(uuid::Uuid::new_v4().to_string());
            search["policy"] = serde_json::to_value(hires_policy()).unwrap();
            engine
                .db
                .put("music_resource_searches", &target_id, &search)
                .unwrap();
            ResponseTemplate::new(200).set_body_string("Ok.")
        })
        .with_priority(1)
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/api/v2/torrents/add"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;
    assert_eq!(
        engine
            .submit_music_resource_reviewed(request)
            .await
            .unwrap_err()
            .code,
        "music_resource_changed"
    );
    let history = engine.music_acquisitions(1).unwrap();
    let item = &history.items[0];
    assert_eq!(item.task.state, DownloadTaskState::Failed);
    assert_eq!(item.review.as_ref().unwrap().search_id, search_id);
    assert_eq!(
        item.review.as_ref().unwrap().policy,
        MusicAudioPolicy::default()
    );
}

#[tokio::test]
async fn strict_search_separates_album_matching_from_audio_claims_and_policy_rejections() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server, Arc::default()).await;
    let target = target(&engine).await;
    let titles = [
        "Daft Punk - Discovery 夜曲 日本版 FLAC 24bit 96kHz",
        "Daft Punk - Discovery 夜曲 日本版 (Live) FLAC 24bit 96kHz",
        "Daft Punk - Discovery 夜曲 日本版 Collection FLAC 24bit 96kHz",
        "Daft Punk - Discovery 夜曲 日本版 MP3 128kbps",
        "Daft Punk - Discovery 夜曲 日本版",
        "Daft Punk - Discovery 夜曲 日本版 FLAC MP3 24bit 96kHz",
    ];
    search_rows(
        &server,
        json!(titles
            .iter()
            .enumerate()
            .map(|(i, title)| resource(&format!("{:040x}", i + 1), title))
            .collect::<Vec<_>>()),
    )
    .await;
    let found = engine
        .search_music_resources_with_policy(&target.id, None, hires_policy())
        .await
        .unwrap();
    assert_eq!(found.policy, hires_policy());
    assert_eq!(found.matching_version, 1);
    assert!(uuid::Uuid::parse_str(&found.id).is_ok());
    let row = |title: &str| {
        found
            .candidates
            .iter()
            .find(|value| value.release.title == title)
            .unwrap()
    };
    assert_eq!(
        row(titles[0]).matching.status,
        MusicResourceMatchStatus::Matched
    );
    assert!(row(titles[0]).policy_evaluation.accepted);
    assert_eq!(
        row(titles[1]).matching.status,
        MusicResourceMatchStatus::Candidate
    );
    assert!(row(titles[1])
        .matching
        .reasons
        .contains(&MusicResourceMatchReason::VersionMismatch));
    assert_eq!(
        row(titles[2]).matching.status,
        MusicResourceMatchStatus::Rejected
    );
    assert!(row(titles[2]).policy_evaluation.accepted);
    assert!(!row(titles[3]).policy_evaluation.accepted);
    assert!(row(titles[3])
        .policy_evaluation
        .reasons
        .contains(&MusicAudioPolicyReason::QualityNotAllowed));
    assert!(row(titles[4])
        .policy_evaluation
        .reasons
        .contains(&MusicAudioPolicyReason::QualityUnknown));
    assert!(row(titles[5])
        .policy_evaluation
        .reasons
        .contains(&MusicAudioPolicyReason::QualityConflict));
    assert!(found
        .candidates
        .iter()
        .all(|row| row.edition == MusicResourceEdition::Unproven));
    assert_eq!(engine.music_acquisitions(1).unwrap().total, 0);
}

#[tokio::test]
async fn manual_acknowledgment_cannot_override_unrelated_titles_or_failed_audio_policy() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server, Arc::default()).await;
    let target = target(&engine).await;
    search_rows(
        &server,
        json!([
            resource(
                HASH,
                "Daft Punk - Discovery 夜曲 日本版 (Live) FLAC 24bit 96kHz"
            ),
            resource(
                "2222222222222222222222222222222222222222",
                "Daft Punk - Unrelated FLAC 24bit 96kHz"
            ),
            resource(
                "3333333333333333333333333333333333333333",
                "Daft Punk - Discovery 夜曲 日本版 MP3 128kbps"
            )
        ]),
    )
    .await;
    let found = engine
        .search_music_resources_with_policy(&target.id, None, hires_policy())
        .await
        .unwrap();
    let unresolved = found
        .candidates
        .iter()
        .find(|row| row.matching.status == MusicResourceMatchStatus::Candidate)
        .unwrap();
    let request = reviewed_request(&engine, &target.id, &unresolved.release.guid, &found.id);
    assert_eq!(
        engine
            .submit_music_resource_reviewed(request.clone())
            .await
            .unwrap_err()
            .code,
        "music_resource_review"
    );
    for (row, code) in found.candidates.iter().filter_map(|row| {
        if row.matching.status == MusicResourceMatchStatus::Rejected {
            Some((row, "music_resource_rejected"))
        } else if !row.policy_evaluation.accepted {
            Some((row, "music_resource_policy"))
        } else {
            None
        }
    }) {
        let mut blocked = reviewed_request(&engine, &target.id, &row.release.guid, &found.id);
        blocked.allow_candidate = true;
        assert_eq!(
            engine
                .submit_music_resource_reviewed(blocked)
                .await
                .unwrap_err()
                .code,
            code
        );
    }
    assert_eq!(engine.music_acquisitions(1).unwrap().total, 0);
    accept(&server, 1).await;
    let mut confirmed = request;
    confirmed.allow_candidate = true;
    engine
        .submit_music_resource_reviewed(confirmed)
        .await
        .unwrap();
    let history = engine.music_acquisitions(1).unwrap();
    let review = history.items[0].review.as_ref().unwrap();
    assert!(review.allow_candidate);
    assert_eq!(
        review.candidate.matching.status,
        MusicResourceMatchStatus::Candidate
    );
    assert_eq!(review.policy, hires_policy());
}

#[tokio::test]
async fn accepted_policy_and_evidence_are_journaled_before_submission_and_survive_restart() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let vault = Arc::new(MemoryVault::default());
    let engine = setup(root.path(), &server, vault.clone()).await;
    let target = target(&engine).await;
    search_rows(
        &server,
        json!([resource(
            HASH,
            "Daft Punk - Discovery 夜曲 日本版 FLAC 24bit 96kHz"
        )]),
    )
    .await;
    let found = engine
        .search_music_resources_with_policy(&target.id, None, hires_policy())
        .await
        .unwrap();
    let resource_id = found.candidates[0].release.guid.clone();
    let search_id = found.id.clone();
    let weak = Arc::downgrade(&engine);
    Mock::given(method("POST"))
        .and(path("/api/v2/torrents/add"))
        .respond_with(move |_: &wiremock::Request| {
            let engine = weak.upgrade().unwrap();
            let history = engine.music_acquisitions(1).unwrap();
            let item = &history.items[0];
            let review = item.review.as_ref().unwrap();
            assert_eq!(item.task.state, DownloadTaskState::Submitting);
            assert_eq!(review.search_id, search_id);
            assert_eq!(review.policy, hires_policy());
            assert_eq!(
                review.candidate.matching.status,
                MusicResourceMatchStatus::Matched
            );
            assert!(review.candidate.policy_evaluation.accepted);
            assert!(!review.allow_candidate);
            ResponseTemplate::new(200).set_body_string("Ok.")
        })
        .expect(1)
        .mount(&server)
        .await;
    engine
        .submit_music_resource_reviewed(reviewed_request(
            &engine,
            &target.id,
            &resource_id,
            &found.id,
        ))
        .await
        .unwrap();
    let before = serde_json::to_value(
        engine.music_acquisitions(1).unwrap().items[0]
            .review
            .as_ref()
            .unwrap(),
    )
    .unwrap();
    drop(engine);
    let engine = Engine::with_vault(root.path(), vault).unwrap();
    let history = engine.music_acquisitions(1).unwrap();
    assert_eq!(
        serde_json::to_value(history.items[0].review.as_ref().unwrap()).unwrap(),
        before
    );
    assert!(!history.items[0].target.tracks.is_empty());
    for secret in ["private-", "passkey", "magnet:", "downloadUrl"] {
        assert!(
            !before.to_string().contains(secret),
            "credential material was exposed"
        );
    }
}

#[tokio::test]
async fn review_is_bound_to_search_identity_and_never_adopts_a_new_policy() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server, Arc::default()).await;
    let target = target(&engine).await;
    let resource_id = find(&engine, &server, &target.id).await;
    let saved: Value = engine
        .db
        .get("music_resource_searches", &target.id)
        .unwrap()
        .unwrap();
    let old = reviewed_request(
        &engine,
        &target.id,
        &resource_id,
        saved["id"].as_str().unwrap(),
    );
    search_rows(
        &server,
        json!([resource(
            HASH,
            "Daft Punk Discovery 夜曲 日本版 FLAC 24bit 96kHz"
        )]),
    )
    .await;
    let current = engine
        .search_music_resources_with_policy(&target.id, None, hires_policy())
        .await
        .unwrap();
    assert_ne!(current.id, old.expected_search);
    assert_eq!(
        engine
            .submit_music_resource_reviewed(old)
            .await
            .unwrap_err()
            .code,
        "music_resource_changed"
    );
    assert_eq!(engine.music_acquisitions(1).unwrap().total, 0);
    accept(&server, 1).await;
    engine
        .submit_music_resource_reviewed(reviewed_request(
            &engine,
            &target.id,
            &current.candidates[0].release.guid,
            &current.id,
        ))
        .await
        .unwrap();
    assert_eq!(
        engine.music_acquisitions(1).unwrap().items[0]
            .review
            .as_ref()
            .unwrap()
            .policy,
        hires_policy()
    );
}

#[tokio::test]
async fn invalid_audio_requirements_fail_before_contacting_resource_providers() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server, Arc::default()).await;
    let target = target(&engine).await;
    Mock::given(path("/api/v1/search"))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&server)
        .await;
    for policy in [
        MusicAudioPolicy {
            format_pattern: Some("[".into()),
            ..Default::default()
        },
        MusicAudioPolicy {
            format_pattern: Some("a".repeat(201)),
            ..Default::default()
        },
        MusicAudioPolicy {
            min_bit_depth: Some(0),
            ..Default::default()
        },
    ] {
        assert_eq!(
            engine
                .search_music_resources_with_policy(&target.id, None, policy)
                .await
                .unwrap_err()
                .code,
            "music_audio_policy"
        );
    }
}

#[tokio::test]
async fn legacy_searches_require_a_fresh_review_but_legacy_acquisitions_remain_readable() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server, Arc::default()).await;
    let target = target(&engine).await;
    let resource_id = find(&engine, &server, &target.id).await;
    accept(&server, 1).await;
    let job = engine
        .submit_music_resource(
            &target.id,
            &resource_id,
            None,
            None,
            &reviewed(&engine, &resource_id),
        )
        .await
        .unwrap();
    let mut record: Value = engine
        .db
        .get("music_acquisitions", &job.id)
        .unwrap()
        .unwrap();
    record["version"] = json!(1);
    record.as_object_mut().unwrap().remove("review");
    engine
        .db
        .put("music_acquisitions", &job.id, &record)
        .unwrap();
    assert!(engine.music_acquisitions(1).unwrap().items[0]
        .review
        .is_none());
    let mut saved: Value = engine
        .db
        .get("music_resource_searches", &target.id)
        .unwrap()
        .unwrap();
    saved["version"] = json!(1);
    for key in ["id", "matching_version", "policy"] {
        saved.as_object_mut().unwrap().remove(key);
    }
    for member in saved["members"].as_object_mut().unwrap().values_mut() {
        member.as_object_mut().unwrap().remove("candidate");
    }
    engine
        .db
        .put("music_resource_searches", &target.id, &saved)
        .unwrap();
    assert_eq!(
        engine
            .submit_music_resource(
                &target.id,
                &resource_id,
                None,
                None,
                &reviewed(&engine, &resource_id)
            )
            .await
            .unwrap_err()
            .code,
        "music_resource_changed"
    );
}

async fn accept(server: &MockServer, expected: u64) {
    Mock::given(method("POST"))
        .and(path("/api/v2/torrents/add"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
        .expect(expected)
        .mount(server)
        .await;
}

#[tokio::test]
async fn edition_search_review_submission_is_typed_sanitized_and_journaled_before_remote_write() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server, Arc::default()).await;
    let target = target(&engine).await;
    assert_eq!(target.album.id, ALBUM);
    assert_eq!(target.release.id, RELEASE);
    assert_eq!(target.tracks[0].id, TRACK);
    assert_eq!(target.tracks[0].recording_id.as_deref(), Some(RECORDING));
    assert!(target.tracks_complete);
    Mock::given(method("GET"))
        .and(path("/api/v1/search"))
        .and(query_param("query", "Daft Punk Discovery 夜曲 日本版"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([resource(
            HASH,
            "Daft Punk Discovery 夜曲 日本版 FLAC 24bit 96kHz"
        )])))
        .expect(1)
        .mount(&server)
        .await;
    let found = engine
        .search_music_resources(&target.id, None)
        .await
        .unwrap();
    assert_eq!(found.searched, 1);
    assert!(found.failures.is_empty());
    let candidate = &found.candidates[0];
    assert!(candidate.title_matches && candidate.artist_matches);
    assert_eq!(candidate.edition, MusicResourceEdition::Unproven);
    assert_eq!(candidate.audio.codecs, ["flac"]);
    assert_eq!(candidate.audio.lossless, Some(true));
    assert_eq!(candidate.audio.bit_depth, Some(24));
    assert_eq!(candidate.audio.sample_rate_hz, Some(96000));
    let public = serde_json::to_string(&found).unwrap();
    for private in ["passkey", "private-guid", "private-indexer-key", "magnet:"] {
        assert!(
            !public.contains(private),
            "public candidate leaked {private}"
        );
    }
    let resource_id = candidate.release.guid.clone();
    let weak = Arc::downgrade(&engine);
    let target_id = target.id.clone();
    Mock::given(method("POST"))
        .and(path("/api/v2/torrents/add"))
        .respond_with(move |request: &wiremock::Request| {
            let engine = weak.upgrade().unwrap();
            let history = engine.music_acquisitions(1).unwrap();
            assert_eq!(history.total, 1);
            let item = &history.items[0];
            assert_eq!(item.target.id, target_id);
            assert_eq!(item.target.release.id, RELEASE);
            assert_eq!(item.task.state, DownloadTaskState::Submitting);
            assert!(item.task.media.is_none());
            assert!(engine
                .db
                .has_claim(&format!("download:{}", item.task.release_id))
                .unwrap());
            let fields: HashMap<_, _> = url::form_urlencoded::parse(&request.body)
                .into_owned()
                .collect();
            assert_eq!(fields["savepath"], "/downloads/music");
            assert_eq!(fields["tags"], item.task.reference.as_deref().unwrap());
            ResponseTemplate::new(200).set_body_string("Ok.")
        })
        .expect(1)
        .mount(&server)
        .await;
    let job = engine
        .submit_music_resource(
            &target.id,
            &resource_id,
            None,
            None,
            &reviewed(&engine, &resource_id),
        )
        .await
        .unwrap();
    let history = engine.music_acquisitions(1).unwrap();
    assert_eq!(history.items[0].task.id, job.id);
    assert_eq!(history.items[0].task.state, DownloadTaskState::Awaiting);
    assert_eq!(
        history.items[0].task.requested_directory.as_deref(),
        Some("/downloads/music")
    );
    assert_eq!(
        engine.music_download_source(&job.id).unwrap_err().code,
        "music_download_incomplete"
    );
}

#[tokio::test]
async fn search_preserves_provider_auth_failures_and_validates_reviewed_queries() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server, Arc::default()).await;
    let target = target(&engine).await;
    Mock::given(path("/api/v1/search"))
        .respond_with(ResponseTemplate::new(401).set_body_string("private-provider-error"))
        .expect(1)
        .mount(&server)
        .await;
    let found = engine
        .search_music_resources(&target.id, Some("Reviewed album query"))
        .await
        .unwrap();
    assert_eq!(found.query, "Reviewed album query");
    assert_eq!(found.searched, 0);
    assert!(found.candidates.is_empty());
    assert_eq!(found.failures[0].code, "authentication");
    assert!(!serde_json::to_string(&found)
        .unwrap()
        .contains("private-provider-error"));
    for invalid in ["".to_string(), "x".repeat(201), "track\npassword".into()] {
        assert_eq!(
            engine
                .search_music_resources(&target.id, Some(&invalid))
                .await
                .unwrap_err()
                .code,
            "music_query"
        );
    }
}

#[tokio::test]
async fn adjacent_conflicting_audio_hints_remain_unknown_and_do_not_prove_an_edition() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server, Arc::default()).await;
    let target = target(&engine).await;
    search_rows(
        &server,
        json!([
            resource(
                HASH,
                "Daft Punk Discovery FLAC/MP3 44.1kHz/96kHz 16bit/24bit"
            ),
            resource(
                "2222222222222222222222222222222222222222",
                "Daft Punk Discovery OGG"
            ),
            resource(
                "3333333333333333333333333333333333333333",
                "Daft Punk Discovery WAV"
            ),
            resource(
                "4444444444444444444444444444444444444444",
                "Daft Punk Discovery WAVPACK 24bit 192kHz"
            )
        ]),
    )
    .await;
    let found = engine
        .search_music_resources(&target.id, None)
        .await
        .unwrap();
    assert_eq!(found.candidates.len(), 4);
    let mixed = &found.candidates[0].audio;
    assert_eq!(mixed.codecs, ["flac", "mp3"]);
    assert_eq!(mixed.lossless, None);
    assert_eq!(mixed.sample_rate_hz, None);
    assert_eq!(mixed.bit_depth, None);
    assert_eq!(found.candidates[1].audio.lossless, Some(false));
    assert_eq!(found.candidates[2].audio.lossless, Some(true));
    assert_eq!(found.candidates[3].audio.codecs, ["wavpack"]);
    assert_eq!(found.candidates[3].audio.lossless, Some(true));
    assert!(found
        .candidates
        .iter()
        .all(|candidate| candidate.edition == MusicResourceEdition::Unproven));
}

#[tokio::test]
async fn foreign_editions_and_cross_target_resource_ids_cannot_be_submitted() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server, Arc::default()).await;
    let target_a = target(&engine).await;
    let target_b = target(&engine).await;
    let resource_id = find(&engine, &server, &target_a.id).await;
    let expected = reviewed(&engine, &resource_id);
    assert_eq!(
        engine
            .submit_music_resource(&target_b.id, &resource_id, None, None, &expected)
            .await
            .unwrap_err()
            .code,
        "music_resource_membership"
    );
    assert_eq!(engine.music_acquisitions(1).unwrap().total, 0);
    let mut wrong = edition();
    wrong["release-group"]["id"] = json!(FOREIGN);
    Mock::given(path(format!("/ws/2/release/{RELEASE}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(wrong))
        .with_priority(1)
        .mount(&server)
        .await;
    assert_eq!(
        engine
            .music_acquisition_target(ALBUM, RELEASE)
            .await
            .unwrap_err()
            .code,
        "music_response"
    );
    assert_eq!(
        engine
            .db
            .list::<Value>("music_acquisition_targets")
            .unwrap()
            .len(),
        2
    );
}

#[tokio::test]
async fn catalog_source_cache_and_reviewed_destination_changes_fail_before_submission() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server, Arc::default()).await;
    let target = target(&engine).await;
    let resource_id = find(&engine, &server, &target.id).await;
    let expected = reviewed(&engine, &resource_id);
    accept(&server, 0).await;
    engine
        .set_secret("prowlarr_key", "new-private-key")
        .unwrap();
    assert_eq!(
        engine
            .submit_music_resource(&target.id, &resource_id, None, None, &expected)
            .await
            .unwrap_err()
            .code,
        "music_resource_changed"
    );
    engine
        .set_secret("prowlarr_key", "private-indexer-key")
        .unwrap();
    search_rows(&server, json!([resource(HASH, "Changed title MP3")])).await;
    engine.search("Changed title").await.unwrap();
    assert_eq!(
        engine
            .submit_music_resource(&target.id, &resource_id, None, None, &expected)
            .await
            .unwrap_err()
            .code,
        "music_resource_changed"
    );
    let resource_id = find(&engine, &server, &target.id).await;
    let expected = reviewed(&engine, &resource_id);
    let mut settings = engine.settings().unwrap();
    settings.download_directory = Some("/downloads/changed".into());
    engine.save_settings(settings).unwrap();
    assert_eq!(
        engine
            .submit_music_resource(&target.id, &resource_id, None, None, &expected)
            .await
            .unwrap_err()
            .code,
        "download_destination_changed"
    );
    let mut settings = engine.settings().unwrap();
    settings.musicbrainz_url = format!("{}/different-catalog", server.uri());
    engine.save_settings(settings).unwrap();
    assert_eq!(
        engine
            .search_music_resources(&target.id, None)
            .await
            .unwrap_err()
            .code,
        "music_acquisition_catalog_changed"
    );
    assert_eq!(engine.music_acquisitions(1).unwrap().total, 0);
}

#[tokio::test]
async fn failed_authentication_retains_music_association_and_allows_definite_failure_retry() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server, Arc::default()).await;
    let target = target(&engine).await;
    let resource_id = find(&engine, &server, &target.id).await;
    let expected = reviewed(&engine, &resource_id);
    let rejected = Arc::new(AtomicBool::new(true));
    let status = rejected.clone();
    Mock::given(path("/api/v2/auth/login"))
        .respond_with(move |_: &wiremock::Request| {
            if status.load(Ordering::SeqCst) {
                ResponseTemplate::new(403)
            } else {
                ResponseTemplate::new(200).set_body_string("Ok.")
            }
        })
        .with_priority(1)
        .mount(&server)
        .await;
    assert_eq!(
        engine
            .submit_music_resource(&target.id, &resource_id, None, None, &expected)
            .await
            .unwrap_err()
            .code,
        "authentication"
    );
    let history = engine.music_acquisitions(1).unwrap();
    assert_eq!(history.total, 1);
    assert_eq!(history.items[0].target.id, target.id);
    assert_eq!(history.items[0].task.state, DownloadTaskState::Failed);
    assert!(!engine
        .db
        .has_claim(&format!("download:{resource_id}"))
        .unwrap());
    rejected.store(false, Ordering::SeqCst);
    accept(&server, 1).await;
    engine
        .submit_music_resource(&target.id, &resource_id, None, None, &expected)
        .await
        .unwrap();
    assert_eq!(engine.music_acquisitions(1).unwrap().total, 2);
}

#[tokio::test]
async fn source_changes_during_authentication_are_rechecked_before_remote_write() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server, Arc::default()).await;
    let target = target(&engine).await;
    let resource_id = find(&engine, &server, &target.id).await;
    let expected = reviewed(&engine, &resource_id);
    let weak = Arc::downgrade(&engine);
    Mock::given(path("/api/v2/auth/login"))
        .respond_with(move |_: &wiremock::Request| {
            weak.upgrade()
                .unwrap()
                .set_secret("prowlarr_key", "changed-during-login")
                .unwrap();
            ResponseTemplate::new(200).set_body_string("Ok.")
        })
        .with_priority(1)
        .mount(&server)
        .await;
    accept(&server, 0).await;
    assert_eq!(
        engine
            .submit_music_resource(&target.id, &resource_id, None, None, &expected)
            .await
            .unwrap_err()
            .code,
        "music_resource_changed"
    );
    assert_eq!(
        engine.music_acquisitions(1).unwrap().items[0].task.state,
        DownloadTaskState::Failed
    );
}

#[tokio::test]
async fn duplicate_infohash_cannot_acquire_a_second_music_target() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server, Arc::default()).await;
    let a = target(&engine).await;
    let b = target(&engine).await;
    let resource_id = find(&engine, &server, &a.id).await;
    find(&engine, &server, &b.id).await;
    accept(&server, 1).await;
    let expected = reviewed(&engine, &resource_id);
    engine
        .submit_music_resource(&a.id, &resource_id, None, None, &expected)
        .await
        .unwrap();
    assert_eq!(
        engine
            .submit_music_resource(&b.id, &resource_id, None, None, &expected)
            .await
            .unwrap_err()
            .code,
        "duplicate"
    );
    assert_eq!(engine.music_acquisitions(1).unwrap().total, 1);
    assert_eq!(engine.db.list::<Value>("jobs").unwrap().len(), 1);
}

#[tokio::test]
async fn restart_preserves_uncertain_attempt_and_requires_reconciliation_before_retry() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let vault = Arc::new(MemoryVault::default());
    let engine = setup(root.path(), &server, vault.clone()).await;
    let target = target(&engine).await;
    let resource_id = find(&engine, &server, &target.id).await;
    let expected = reviewed(&engine, &resource_id);
    let entered = Arc::new(AtomicBool::new(false));
    let signal = entered.clone();
    Mock::given(path("/api/v2/torrents/add"))
        .respond_with(move |_: &wiremock::Request| {
            signal.store(true, Ordering::SeqCst);
            ResponseTemplate::new(200)
                .set_body_string("Ok.")
                .set_delay(Duration::from_secs(5))
        })
        .expect(1)
        .mount(&server)
        .await;
    let runner = engine.clone();
    let target_id = target.id.clone();
    let resource = resource_id.clone();
    let submission = tokio::spawn(async move {
        runner
            .submit_music_resource(&target_id, &resource, None, None, &expected)
            .await
    });
    tokio::time::timeout(Duration::from_secs(3), async {
        while !entered.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    submission.abort();
    assert!(submission.await.unwrap_err().is_cancelled());
    drop(engine);
    let engine = Engine::with_vault(root.path(), vault).unwrap();
    let history = engine.music_acquisitions(1).unwrap();
    assert_eq!(history.total, 1);
    assert_eq!(history.items[0].target.id, target.id);
    assert_eq!(history.items[0].task.state, DownloadTaskState::Uncertain);
    assert_eq!(
        history.items[0].task.error_code.as_deref(),
        Some("download_interrupted")
    );
    let resource = find(&engine, &server, &target.id).await;
    assert_eq!(
        engine
            .submit_music_resource(
                &target.id,
                &resource,
                None,
                None,
                &reviewed(&engine, &resource)
            )
            .await
            .unwrap_err()
            .code,
        "duplicate"
    );
}

#[tokio::test]
async fn named_downloader_mappings_bridge_only_observed_completed_music_content() {
    let root = tempdir().unwrap();
    let local = root.path().join("mapped");
    let album_dir = local.join("album");
    std::fs::create_dir_all(&album_dir).unwrap();
    let audio = album_dir.join("track.flac");
    std::fs::write(&audio, b"inventory source, no edits").unwrap();
    let server = MockServer::start().await;
    let vault = Arc::new(MemoryVault::default());
    let engine = setup(root.path(), &server, vault.clone()).await;
    let music_password = uuid::Uuid::new_v4().simple().to_string();
    let downloader = engine
        .save_downloader_connection(
            DownloaderConfig {
                id: String::new(),
                revision: String::new(),
                name: "Remote music".into(),
                kind: DownloaderKind::Qbittorrent,
                url: server.uri(),
                username: "music-user".into(),
                enabled: true,
                download_directory: Some("/remote/music".into()),
                path_mappings: vec![PathMapping {
                    remote: "/remote/music".into(),
                    local: local.to_string_lossy().into_owned(),
                }],
            },
            Some(music_password),
        )
        .unwrap();
    let target = target(&engine).await;
    let resource_id = find(&engine, &server, &target.id).await;
    let destination = engine
        .download_destination(
            &resource_id,
            Some(&downloader.config.id),
            Some("/remote/music/album"),
        )
        .unwrap();
    accept(&server, 1).await;
    let job = engine
        .submit_music_resource(
            &target.id,
            &resource_id,
            Some("/remote/music/album".into()),
            Some(&downloader.config.id),
            &destination.fingerprint,
        )
        .await
        .unwrap();
    assert_eq!(
        engine.music_download_source(&job.id).unwrap_err().code,
        "music_download_incomplete"
    );
    let mut task: DownloadTask = engine.db.get("download_tasks", &job.id).unwrap().unwrap();
    assert_eq!(
        task.downloader_id.as_deref(),
        Some(downloader.config.id.as_str())
    );
    task.state = DownloadTaskState::Completed;
    task.content_path = Some("/remote/music/album".into());
    engine.db.put("download_tasks", &task.id, &task).unwrap();
    let source = engine.music_download_source(&task.id).unwrap();
    assert_eq!(
        Path::new(&source.path),
        std::fs::canonicalize(&album_dir).unwrap()
    );
    assert_eq!(
        Path::new(&source.scan_root),
        std::fs::canonicalize(&album_dir).unwrap()
    );
    assert!(source.is_directory);
    task.content_path = Some("/remote/music/album/track.flac".into());
    engine.db.put("download_tasks", &task.id, &task).unwrap();
    let source = engine.music_download_source(&task.id).unwrap();
    assert_eq!(
        Path::new(&source.path),
        std::fs::canonicalize(&audio).unwrap()
    );
    assert_eq!(
        Path::new(&source.scan_root),
        std::fs::canonicalize(&album_dir).unwrap()
    );
    assert!(!source.is_directory);
    drop(engine);
    let engine = Engine::with_vault(root.path(), vault).unwrap();
    assert_eq!(
        engine.music_download_source(&task.id).unwrap().target_id,
        target.id
    );
    let mut config = downloader.config;
    config.path_mappings.clear();
    let downloader = engine.save_downloader_connection(config, None).unwrap();
    assert_eq!(
        engine.music_download_source(&task.id).unwrap_err().code,
        "path_mapping"
    );
    let mut config = downloader.config;
    config.url = format!("{}/changed", server.uri());
    let new_password = uuid::Uuid::new_v4().simple().to_string();
    engine
        .save_downloader_connection(config, Some(new_password))
        .unwrap();
    assert_eq!(
        engine.music_download_source(&task.id).unwrap_err().code,
        "download_connection_changed"
    );
}

#[tokio::test]
async fn persisted_targets_reject_tampering_and_history_pages_remain_bounded() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server, Arc::default()).await;
    let target = target(&engine).await;
    let rows = (1..=26)
        .map(|index| {
            resource(
                &format!("{index:040x}"),
                "Daft Punk Discovery 夜曲 日本版 FLAC",
            )
        })
        .collect::<Vec<_>>();
    search_rows(&server, json!(rows)).await;
    let found = engine
        .search_music_resources(&target.id, None)
        .await
        .unwrap();
    accept(&server, 26).await;
    for candidate in found.candidates {
        let resource_id = candidate.release.guid;
        engine
            .submit_music_resource(
                &target.id,
                &resource_id,
                None,
                None,
                &reviewed(&engine, &resource_id),
            )
            .await
            .unwrap();
    }
    let first = engine.music_acquisitions(1).unwrap();
    let second = engine.music_acquisitions(2).unwrap();
    assert_eq!(
        (
            first.total,
            first.pages,
            first.items.len(),
            second.items.len()
        ),
        (26, 2, 25, 1)
    );
    assert!(!first.items.iter().any(|item| item.id == second.items[0].id));
    let mut settings = engine.settings().unwrap();
    settings.musicbrainz_url = format!("{}/other", server.uri());
    engine.save_settings(settings).unwrap();
    // History is historical fact; acting on its edition requires the original endpoint.
    assert_eq!(engine.music_acquisitions(1).unwrap().total, 26);
    assert_eq!(
        engine
            .music_download_source(&first.items[0].id)
            .unwrap_err()
            .code,
        "music_acquisition_catalog_changed"
    );
    let mut saved: Value = engine
        .db
        .get("music_acquisition_targets", &target.id)
        .unwrap()
        .unwrap();
    saved["target"]["release"]["id"] = json!(FOREIGN);
    engine
        .db
        .put("music_acquisition_targets", &target.id, &saved)
        .unwrap();
    assert_eq!(
        engine.music_acquisitions(1).unwrap_err().code,
        "music_acquisition_changed"
    );
}
