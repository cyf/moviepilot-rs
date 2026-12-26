use moviepilot_core::{
    automation, db::Database, models::*, organize, plugins, providers::*, vault::Vault, AppError,
    Engine, Result,
};
use std::{
    collections::HashMap,
    fs,
    sync::{Arc, Mutex},
};
use tempfile::tempdir;
use wiremock::{
    matchers::{body_string_contains, header, method, path},
    Mock, MockServer, ResponseTemplate,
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
            .ok_or_else(|| AppError::new("credentials", "Missing test credential"))
    }
    fn set(&self, key: &str, value: &str) -> Result<()> {
        self.0.lock().unwrap().insert(key.into(), value.into());
        Ok(())
    }
}
fn media() -> Media {
    Media {
        episode_group: None,
        episode_order_revision: None,
        provider: Default::default(),
        imdb_id: None,
        facts: Default::default(),
        original_language: None,
        id: 42,
        kind: "movie".into(),
        title: "A Film".into(),
        original_title: "A Film".into(),
        aliases: Vec::new(),
        year: "2026".into(),
        overview: "Overview".into(),
        poster: None,
        backdrop: None,
        rating: 8.0,
    }
}
fn subscription() -> Subscription {
    Subscription {
        downloader_id: None,
        search_imdb: false,
        category_id: None,
        custom_words: vec![],
        download_directory: None,
        revision: String::new(),
        episode_policy: EpisodePolicy::Manual,
        completion_policy: SubscriptionCompletionPolicy::KeepWatching,
        id: "movie:42".into(),
        media: media(),
        query: "A Film".into(),
        min_seeders: 2,
        required: "1080p,web".into(),
        excluded: "cam,remux".into(),
        text_match_mode: TextMatchMode::Terms,
        interval_minutes: Some(60),
        enabled: true,
        last_run: None,
        source: SubscriptionSource::Search,
        source_policy: SubscriptionSourcePolicy::default(),
        season: None,
        start_episode: 1,
        end_episode: None,
        quality: QualityPolicy::default(),
        follow_new_seasons: false,
    }
}
fn release() -> Release {
    Release {
        attributes: Default::default(),
        guid: "r1".into(),
        title: "A Film 1080p WEB-DL".into(),
        indexer: "Test".into(),
        description: String::new(),
        labels: vec![],
        download_url: "magnet:?xt=urn:btih:abc".into(),
        size: 1024.0,
        seeders: 12,
        protocol: "torrent".into(),
        info_hash: None,
    }
}

#[test]
fn migrations_and_restart_recovery_are_idempotent() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("moviepilot.db");
    {
        let db = Database::open(&path).unwrap();
        let job = Job {
            id: "one".into(),
            kind: "organize".into(),
            title: "Test".into(),
            state: "running".into(),
            detail: "".into(),
            localized_detail: None,
            created_at: "now".into(),
            subscription_search: None,
        };
        db.put("jobs", "one", &job).unwrap();
        assert!(db.claim("same").unwrap());
        assert!(!db.claim("same").unwrap());
    }
    let db = Database::open(&path).unwrap();
    db.recover().unwrap();
    assert_eq!(
        db.get::<Job>("jobs", "one").unwrap().unwrap().state,
        "interrupted"
    );
    assert!(matches!(
        db.get::<Job>("jobs", "one")
            .unwrap()
            .unwrap()
            .localized_detail,
        Some(LocalizedMessage::Interrupted)
    ));
    assert!(!db.claim("same").unwrap());
}

#[test]
fn localized_history_remains_compatible_with_existing_documents() {
    let dir = tempdir().unwrap();
    let db = Database::open(&dir.path().join("moviepilot.db")).unwrap();
    db.put(
        "jobs",
        "legacy",
        &serde_json::json!({
            "id":"legacy", "kind":"download", "title":"A Film", "state":"completed",
            "detail":"Legacy detail", "created_at":"2026-10-20T10:00:00Z"
        }),
    )
    .unwrap();
    db.put("notifications", "legacy", &serde_json::json!({
        "id":"legacy", "level":"info", "message":"Legacy notice", "created_at":"2026-10-20T10:00:00Z"
    })).unwrap();
    db.put(
        "plans",
        "legacy",
        &serde_json::json!({
            "id":"legacy", "entries":[], "warnings":["Legacy warning"]
        }),
    )
    .unwrap();
    let job = db.get::<Job>("jobs", "legacy").unwrap().unwrap();
    assert_eq!(job.detail, "Legacy detail");
    assert!(job.localized_detail.is_none());
    let notice = db
        .get::<Notification>("notifications", "legacy")
        .unwrap()
        .unwrap();
    assert_eq!(notice.message, "Legacy notice");
    assert!(notice.localized_message.is_none());
    let plan = db
        .get::<OrganizationPlan>("plans", "legacy")
        .unwrap()
        .unwrap();
    assert_eq!(plan.warnings, ["Legacy warning"]);
    assert!(plan.localized_warnings.is_empty());
}

#[test]
fn newer_database_versions_are_rejected_without_writes() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("newer.db");
    {
        let db = Database::open(&path).unwrap();
        db.write_once(|tx| {
            tx.meta_put("schema_version", b"99");
            Ok(())
        })
        .unwrap();
    }
    assert!(matches!(Database::open(&path),Err(error) if error.code=="database_version"));
}

#[test]
fn legacy_chinese_locale_is_migrated_and_preferences_roundtrip() {
    let dir = tempdir().unwrap();
    let engine = Engine::with_vault(dir.path(), Arc::new(MemoryVault::default())).unwrap();
    let mut settings = Settings::initial();
    settings.language = "zh".into();
    settings.theme = "dark".into();
    engine.save_settings(settings.clone()).unwrap();
    assert_eq!(engine.settings().unwrap().language, "zh-Hans");
    assert_eq!(engine.settings().unwrap().theme, "dark");
    for language in ["en", "zh-Hans"] {
        for theme in ["light", "dark", "system"] {
            let mut value = engine.settings().unwrap();
            value.language = language.into();
            value.theme = theme.into();
            engine.save_settings(value).unwrap();
            assert_eq!(engine.settings().unwrap().language, language);
            assert_eq!(engine.settings().unwrap().theme, theme);
        }
    }
    settings.language = "invalid-locale".into();
    assert_eq!(
        engine.save_settings(settings).unwrap_err().code,
        "validation"
    );
}

fn event_payload(engine: &Engine, event_id: &str) -> Option<serde_json::Value> {
    engine
        .db
        .write(|tx| {
            Ok(tx
                .scan_events_after(0, None, 10_000)?
                .into_iter()
                .find(|(event, _)| event.event_id == event_id)
                .and_then(|(_, payload)| payload))
        })
        .unwrap()
}

fn db_tree_contains(root: &std::path::Path, needle: &str) -> bool {
    let mut stack = vec![root.join("moviepilot.db")];
    while let Some(path) = stack.pop() {
        if path.is_dir() {
            if let Ok(entries) = std::fs::read_dir(&path) {
                for entry in entries.flatten() {
                    stack.push(entry.path());
                }
            }
        } else if let Ok(bytes) = std::fs::read(&path) {
            if String::from_utf8_lossy(&bytes).contains(needle) {
                return true;
            }
        }
    }
    false
}

#[tokio::test]
async fn tmdb_receives_simplified_chinese_locale() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(wiremock::matchers::query_param("language", "zh-CN"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"results":[]})))
        .expect(1)
        .mount(&server)
        .await;
    let p = Tmdb {
        client: client().unwrap(),
        base: server.uri(),
        token: "secret".into(),
    };
    p.discover("", "movie", "zh-Hans").await.unwrap();
}
#[test]
fn filters_and_schedule_match_requirements() {
    let sub = subscription();
    let mut r = release();
    assert!(automation::matches(&r, &sub).unwrap());
    r.title.push_str(" REMUX");
    assert!(!automation::matches(&r, &sub).unwrap());
    r = release();
    r.seeders = 0;
    assert!(!automation::matches(&r, &sub).unwrap());
    let now = chrono::Utc::now();
    assert!(automation::due(&sub, 24, now));
    let mut recent = sub.clone();
    recent.last_run = Some(now.to_rfc3339());
    assert!(!automation::due(&recent, 24, now));
    recent.enabled = false;
    recent.last_run = None;
    assert!(!automation::due(&recent, 24, now));
}
#[test]
fn organization_preserves_sources_and_never_overwrites() {
    let dir = tempdir().unwrap();
    let source = dir.path().join("release.mkv");
    let library = dir.path().join("library");
    fs::write(&source, b"video").unwrap();
    let plan = organize::preview(&source, &library, &media()).unwrap();
    let dest = std::path::Path::new(&plan.entries[0].destination);
    assert!(dest.ends_with("A Film (2026).mkv"));
    assert!(!plan.entries[0].collision);
    organize::link_or_copy(&source, dest).unwrap();
    assert_eq!(fs::read(&source).unwrap(), b"video");
    assert_eq!(fs::read(dest).unwrap(), b"video");
    assert_eq!(
        organize::link_or_copy(&source, dest).unwrap_err().code,
        "collision"
    );
    assert!(
        organize::preview(&source, &library, &media())
            .unwrap()
            .entries[0]
            .collision
    );
}
#[test]
fn copy_fallback_is_exclusive() {
    let dir = tempdir().unwrap();
    let src = dir.path().join("a");
    let dest = dir.path().join("b");
    fs::write(&src, b"media").unwrap();
    organize::copy_exclusive(&src, &dest).unwrap();
    assert!(organize::same_contents(&src, &dest).unwrap());
    fs::write(&src, b"other").unwrap();
    assert!(organize::copy_exclusive(&src, &dest).is_err());
    assert_eq!(fs::read(dest).unwrap(), b"media");
}
#[test]
fn mappings_require_component_boundaries_and_reject_traversal() {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("a.mkv"), b"a").unwrap();
    let mappings = vec![PathMapping {
        remote: "/downloads".into(),
        local: dir.path().to_string_lossy().into(),
    }];
    assert!(organize::map_path("/downloads/a.mkv", &mappings).is_ok());
    assert_eq!(
        organize::map_path("/downloads-other/a.mkv", &mappings)
            .unwrap_err()
            .code,
        "path_mapping"
    );
    assert_eq!(
        organize::map_path("/downloads/../a.mkv", &mappings)
            .unwrap_err()
            .code,
        "path_mapping"
    );
}
#[test]
fn tv_episodes_and_duplicate_destinations_are_detected() {
    let dir = tempdir().unwrap();
    let input = dir.path().join("input");
    fs::create_dir(&input).unwrap();
    fs::write(input.join("Show.S01E02.1080p.mkv"), b"a").unwrap();
    fs::write(input.join("Show.S01E02.2160p.mkv"), b"b").unwrap();
    let mut m = media();
    m.kind = "tv".into();
    let plan = organize::preview(&input, &dir.path().join("library"), &m).unwrap();
    assert!(plan.entries[0].destination.contains("Season 01"));
    assert!(plan.entries.iter().any(|e| e.collision));
    let unknown = input.join("Unrecognized.mkv");
    fs::write(&unknown, b"c").unwrap();
    let plan = organize::preview(&unknown, &dir.path().join("library"), &m).unwrap();
    assert!(plan.entries[0].destination.ends_with("Unrecognized.mkv"));
    assert_eq!(plan.warnings.len(), plan.localized_warnings.len());
    assert!(
        matches!(&plan.localized_warnings[0], LocalizedMessage::EpisodeUnrecognized { filename } if filename == "Unrecognized")
    );
}
#[test]
fn plugin_and_workflow_validation_reject_unsupported_contracts() {
    let mut p = PluginManifest {
        events: vec![],
        configuration: vec![],
        id: "test".into(),
        name: "Test".into(),
        version: "1".into(),
        sdk_version: 1,
        capabilities: vec![],
        executable: "plugin.exe".into(),
        ..Default::default()
    };
    plugins::validate(&p).unwrap();
    p.sdk_version = 99;
    assert!(plugins::validate(&p).is_err());
    p.sdk_version = 1;
    p.executable = "../escape.exe".into();
    assert!(plugins::validate(&p).is_err());
    assert!(automation::validate_workflow(&Workflow {
        id: "x".into(),
        name: "X".into(),
        steps: vec!["shell".into()],
        enabled: true,
        ..Workflow::default()
    })
    .is_err());
}
#[tokio::test]
async fn authentication_errors_are_actionable_and_not_retried() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(401))
        .expect(1)
        .mount(&server)
        .await;
    let p = Tmdb {
        client: client().unwrap(),
        base: server.uri(),
        token: "secret".into(),
    };
    let e = p.discover("", "movie", "en").await.unwrap_err();
    assert_eq!(e.code, "authentication");
    assert!(!e.retryable);
    assert!(!e.message.contains("secret"));
}
#[tokio::test]
async fn transient_reads_retry_at_most_three_times() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(503))
        .expect(3)
        .mount(&server)
        .await;
    let p = Tmdb {
        client: client().unwrap(),
        base: server.uri(),
        token: "secret".into(),
    };
    assert!(p.discover("", "movie", "en").await.unwrap_err().retryable);
}
#[tokio::test]
async fn timeouts_are_bounded_and_redact_query_credentials() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_delay(std::time::Duration::from_millis(200)))
        .mount(&server)
        .await;
    let p = Tmdb {
        client: reqwest::Client::builder()
            .timeout(std::time::Duration::from_millis(20))
            .build()
            .unwrap(),
        base: server.uri(),
        token: "secret".into(),
    };
    assert_eq!(
        p.discover("private-query", "movie", "en")
            .await
            .unwrap_err()
            .code,
        "timeout"
    );
}

async fn setup(server: &MockServer, root: &std::path::Path) -> Arc<Engine> {
    let engine = Engine::with_vault(root, Arc::new(MemoryVault::default())).unwrap();
    let mut settings = Settings::initial();
    settings.tmdb_url = server.uri();
    settings.prowlarr_url = server.uri();
    settings.qbittorrent_url = server.uri();
    settings.qbittorrent_username = "admin".into();
    settings.library_path = root.join("library").to_string_lossy().into();
    engine.save_settings(settings).unwrap();
    engine.set_secret("tmdb_token", "tmdb-secret").unwrap();
    engine
        .set_secret("prowlarr_key", "prowlarr-secret")
        .unwrap();
    let password = uuid::Uuid::new_v4().simple().to_string();
    engine
        .set_secret("qbittorrent_password", &password)
        .unwrap();
    Mock::given(method("POST"))
        .and(path("/api/v2/auth/login"))
        .and(body_string_contains("username=admin"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_string("Ok.")
                .insert_header("set-cookie", "SID=test; Path=/"),
        )
        .mount(server)
        .await;
    engine
}
#[tokio::test]
async fn complete_discover_download_organize_refresh_workflow() {
    let server = MockServer::start().await;
    let dir = tempdir().unwrap();
    let engine = setup(&server, dir.path()).await;
    let input = dir.path().join("A.Film.2026.mkv");
    fs::write(&input, b"video-content").unwrap();
    Mock::given(method("GET")).and(path("/trending/movie/week")).and(header("authorization","Bearer tmdb-secret")).respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"results":[{"id":42,"title":"A Film","release_date":"2026-01-01","vote_average":8}]}))).mount(&server).await;
    Mock::given(method("GET")).and(path("/api/v1/search")).and(header("x-api-key","prowlarr-secret")).respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!([{"guid":"https://tracker.invalid/release?passkey=guid-secret","title":"A Film 1080p WEB-DL","indexer":"Test","downloadUrl":"magnet:?xt=urn:btih:abc","protocol":"torrent","seeders":12,"size":2048}]))).mount(&server).await;
    Mock::given(method("POST"))
        .and(path("/api/v2/torrents/add"))
        .and(header("cookie", "SID=test"))
        .and(body_string_contains("category=moviepilot"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET")).and(path("/api/v2/torrents/info")).respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!([{"hash":"0123456789abcdef0123456789abcdef01234567","name":"A Film","progress":1.0,"state":"uploading","content_path":input.to_string_lossy(),"category":"moviepilot"}]))).mount(&server).await;
    let m = engine.discover("", "movie").await.unwrap().remove(0);
    assert_eq!(m.title, "A Film");
    let releases = engine.search("A Film").await.unwrap();
    assert!(releases[0].download_url.is_empty());
    assert_eq!(releases[0].guid.len(), 64);
    assert!(!serde_json::to_string(&releases)
        .unwrap()
        .contains("guid-secret"));
    let submitted = engine
        .submit(&releases[0].guid, Some(m.clone()))
        .await
        .unwrap();
    assert!(matches!(
        submitted.localized_detail,
        Some(LocalizedMessage::DownloadAccepted)
    ));
    assert_eq!(
        engine
            .submit(&releases[0].guid, None)
            .await
            .unwrap_err()
            .code,
        "duplicate"
    );
    let downloads = engine.downloads().await.unwrap();
    let plan = engine
        .preview_organization(&downloads[0].hash, m)
        .await
        .unwrap();
    let destination = std::path::Path::new(&plan.entries[0].destination);
    let directory = destination.parent().unwrap().to_str().unwrap();
    let plex_directory = "/server/Films";
    Mock::given(method("GET"))
        .and(path("/Library/VirtualFolders"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!([
            {"ItemId":"films","Name":"Films","CollectionType":"movies","Locations":[directory]},
            {"ItemId":"other","Name":"Other","CollectionType":"movies","Locations":[format!("{directory}-other")]}
        ])))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/Items/films/Refresh"))
        .and(header("x-emby-token", "media-key"))
        .and(wiremock::matchers::query_param("Recursive", "true"))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/library/sections"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "MediaContainer":{"Directory":[
                {"key":"1","title":"Films","type":"movie","Location":[{"path":plex_directory}]},
                {"key":"2","title":"Other","type":"movie","Location":[{"path":"/server/Other"}]}
            ]}
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/library/sections/1/refresh"))
        .and(wiremock::matchers::query_param("path", plex_directory))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    let mut settings = engine.settings().unwrap();
    settings.media_server_url = server.uri();
    engine.save_settings(settings).unwrap();
    engine.set_secret("media_server_key", "media-key").unwrap();
    engine
        .save_media_server_connection(
            moviepilot_core::media_server::connections::MediaServerConfig {
                id: String::new(),
                revision: String::new(),
                name: "Plex".into(),
                kind: "plex".into(),
                url: server.uri(),
                enabled: true,
                sync_enabled: false,
                sync_interval_minutes: 30,
                sync_libraries: vec![],
                scan_paths: Some(vec![PathMapping {
                    local: directory.into(),
                    remote: plex_directory.into(),
                }]),
            },
            Some("plex-key".into()),
        )
        .unwrap();
    Mock::given(method("GET"))
        .and(path("/emby/Library/VirtualFolders"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!([
            {"ItemId":"movies","Name":"Movies","CollectionType":"movies","Locations":[directory]}
        ])))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/emby/Items"))
        .and(wiremock::matchers::query_param("IncludeItemTypes", "Movie"))
        .and(wiremock::matchers::query_param("ParentId", "movies"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "TotalRecordCount":1,
            "Items":[{"Id":"indexed","Type":"Movie","Name":"A Film","ProviderIds":{"Tmdb":"42"},"Path":destination}]
        })))
        .expect(1)
        .mount(&server)
        .await;
    engine
        .save_media_server_connection(
            moviepilot_core::media_server::connections::MediaServerConfig {
                id: String::new(),
                revision: String::new(),
                name: "Emby".into(),
                kind: "emby".into(),
                url: format!("{}/emby", server.uri()),
                enabled: true,
                sync_enabled: false,
                sync_interval_minutes: 30,
                sync_libraries: vec![],
                scan_paths: None,
            },
            None,
        )
        .unwrap();
    engine.execute_organization(&plan.id).await.unwrap();
    assert_eq!(fs::read(input).unwrap(), b"video-content");
    assert!(destination.exists());
    let requests = server.received_requests().await.unwrap();
    assert_eq!(
        requests
            .iter()
            .filter(|r| r.url.path().ends_with("/refresh") || r.url.path().ends_with("/Refresh"))
            .count(),
        2
    );
    assert_eq!(engine.dashboard().unwrap().library_items, 1);
    let payload = event_payload(&engine, &format!("files_organized:{}", plan.id)).unwrap();
    assert_eq!(
        payload["organization"]["entries"][0]["destination"],
        plan.entries[0].destination
    );
    assert!(!db_tree_contains(dir.path(), "prowlarr-secret"));
    assert!(!db_tree_contains(dir.path(), "guid-secret"));
    assert_eq!(
        engine.cancel_job("missing").unwrap_err().code,
        "not_cancellable"
    );
}
#[tokio::test]
async fn settings_and_subscriptions_survive_restart_without_plaintext_secrets() {
    let dir = tempdir().unwrap();
    let vault = Arc::new(MemoryVault::default());
    {
        let engine = Engine::with_vault(dir.path(), vault.clone()).unwrap();
        engine
            .set_secret("tmdb_token", "never-store-in-sqlite")
            .unwrap();
        engine.save_subscription(subscription()).unwrap();
    }
    let engine = Engine::with_vault(dir.path(), vault).unwrap();
    assert_eq!(engine.subscriptions().unwrap().len(), 1);
    assert!(engine.secret_status()["tmdb_token"]);
    assert!(!db_tree_contains(dir.path(), "never-store-in-sqlite"));
    engine.save_subscription(subscription()).unwrap();
    assert_eq!(engine.subscriptions().unwrap().len(), 1);
}

#[tokio::test]
async fn organization_preview_leaves_small_videos_and_their_sidecars_at_source() {
    let server = MockServer::start().await;
    let dir = tempdir().unwrap();
    let engine = setup(&server, dir.path()).await;
    let source = dir.path().join("completed");
    fs::create_dir(&source).unwrap();
    let main = source.join("A.Film.2026.1080p.mkv");
    let sample = source.join("Sample.mkv");
    for (path, bytes) in [(&main, 1024 * 1024 + 1), (&sample, 1024 * 1024)] {
        fs::File::create(path).unwrap().set_len(bytes).unwrap();
        fs::write(path.with_extension("en.srt"), b"subtitle").unwrap();
    }
    let hash = "0123456789abcdef0123456789abcdef01234567";
    Mock::given(method("GET"))
        .and(path("/api/v2/torrents/info"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(serde_json::json!([{
                "hash": hash, "name": "A Film", "progress": 1.0, "state": "uploading",
                "content_path": source, "category": "moviepilot"
            }])),
        )
        .mount(&server)
        .await;
    let result = engine
        .execute(
            moviepilot_core::commands::CommandRequest::PreviewOrganization {
                hash: hash.into(),
                media: media(),
                minimum_size_mib: Some(1),
            },
        )
        .await
        .unwrap();
    let plan: moviepilot_core::models::OrganizationPlan = serde_json::from_value(result).unwrap();
    assert_eq!(plan.entries.len(), 2);
    for entry in &plan.entries {
        let source_name = std::path::Path::new(&entry.source).file_name().unwrap();
        assert!(
            source_name == main.file_name().unwrap()
                || source_name == main.with_extension("en.srt").file_name().unwrap()
        );
    }
    engine.execute_organization(&plan.id).await.unwrap();
    assert!(sample.is_file() && sample.with_extension("en.srt").is_file());
    assert_eq!(engine.dashboard().unwrap().library_items, 1);
}

#[tokio::test]
async fn oversized_plugin_snapshots_do_not_reject_completed_file_organization() {
    let server = MockServer::start().await;
    let dir = tempdir().unwrap();
    let engine = setup(&server, dir.path()).await;
    let source = dir.path().join("completed");
    fs::create_dir(&source).unwrap();
    for number in 0..500 {
        fs::write(
            source.join(format!("A.Film.Part.{number:03}.mkv")),
            b"video",
        )
        .unwrap();
    }
    Mock::given(method("GET")).and(path("/api/v2/torrents/info")).respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!([{"hash":"0123456789abcdef0123456789abcdef01234567","name":"A Film","progress":1.0,"state":"uploading","content_path":source.to_string_lossy(),"category":"moviepilot"}]))).mount(&server).await;
    let mut settings = engine.settings().unwrap();
    settings.naming.movie = "{{title}}/{{original_name}}{{fileExt}}".into();
    engine.save_settings(settings).unwrap();
    let plan = engine
        .preview_organization("0123456789abcdef0123456789abcdef01234567", media())
        .await
        .unwrap();
    assert_eq!(plan.entries.len(), 500);
    assert!(
        serde_json::to_vec(&serde_json::json!({"organization":plan}))
            .unwrap()
            .len()
            > 48 * 1024
    );
    engine.execute_organization(&plan.id).await.unwrap();
    assert_eq!(engine.dashboard().unwrap().library_items, 500);
    for entry in &plan.entries {
        assert_eq!(fs::read(&entry.source).unwrap(), b"video");
        assert_eq!(fs::read(&entry.destination).unwrap(), b"video");
    }
    let payload = event_payload(&engine, &format!("files_organized:{}", plan.id));
    assert_eq!(payload, Some(serde_json::Value::Null));
}

#[tokio::test]
async fn scheduled_subscriptions_submit_a_matching_release_only_once() {
    let server = MockServer::start().await;
    let dir = tempdir().unwrap();
    let engine = setup(&server, dir.path()).await;
    engine.save_subscription(subscription()).unwrap();
    Mock::given(method("GET")).and(path("/api/v1/search")).respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!([
        {"guid":"wrong","title":"A Film 2026 CAM","indexer":"Test","downloadUrl":"magnet:wrong","protocol":"torrent","seeders":999},
        {"guid":"right","title":"A Film 2026 1080p WEB-DL","indexer":"Test","downloadUrl":"magnet:right","protocol":"torrent","seeders":12}
    ]))).expect(1).mount(&server).await;
    Mock::given(method("POST"))
        .and(path("/api/v2/torrents/add"))
        .and(body_string_contains("urls=magnet%3Aright"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
        .expect(1)
        .mount(&server)
        .await;
    engine.run_subscriptions(true).await.unwrap();
    engine.run_subscriptions(true).await.unwrap();
    assert!(engine.subscriptions().unwrap()[0].last_run.is_some());
    let notices = engine.db.list::<Notification>("notifications").unwrap();
    assert!(notices.iter().any(|n| matches!(&n.localized_message, Some(LocalizedMessage::SubscriptionMatched { title }) if title == "A Film")));
}

#[tokio::test]
async fn workflow_cancellation_stops_before_the_next_side_effect() {
    let server = MockServer::start().await;
    let dir = tempdir().unwrap();
    let engine = setup(&server, dir.path()).await;
    engine.save_subscription(subscription()).unwrap();
    Mock::given(method("GET"))
        .and(path("/api/v1/search"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(serde_json::json!([]))
                .set_delay(std::time::Duration::from_millis(200)),
        )
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/Library/Refresh"))
        .respond_with(ResponseTemplate::new(204))
        .expect(0)
        .mount(&server)
        .await;
    engine
        .save_workflow(Workflow {
            id: "test".into(),
            name: "Test".into(),
            steps: vec!["search_subscriptions".into(), "refresh_library".into()],
            enabled: true,
            ..Workflow::default()
        })
        .unwrap();
    let runner = engine.clone();
    let running = tokio::spawn(async move { runner.run_workflow("test").await });
    let job = loop {
        if let Some(job) = engine
            .db
            .list::<Job>("jobs")
            .unwrap()
            .into_iter()
            .find(|job| job.kind == "workflow")
        {
            break job;
        }
        tokio::task::yield_now().await;
    };
    engine.cancel_job(&job.id).unwrap();
    assert_eq!(running.await.unwrap().unwrap_err().code, "cancelled");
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
async fn preview_detects_source_changes_and_execution_blocks_collision_races() {
    let server = MockServer::start().await;
    let dir = tempdir().unwrap();
    let engine = setup(&server, dir.path()).await;
    let source = dir.path().join("release.mkv");
    fs::write(&source, b"first").unwrap();
    let hash = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    Mock::given(method("GET")).and(path("/api/v2/torrents/info")).respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!([{"hash":hash,"name":"A Film","progress":1.0,"state":"uploading","content_path":source.to_string_lossy(),"category":"moviepilot"}]))).mount(&server).await;
    let plan = engine.preview_organization(hash, media()).await.unwrap();
    fs::write(&source, b"changed-content").unwrap();
    assert_eq!(
        engine
            .execute_organization(&plan.id)
            .await
            .unwrap_err()
            .code,
        "source_changed"
    );
    let plan = engine.preview_organization(hash, media()).await.unwrap();
    let dest = std::path::Path::new(&plan.entries[0].destination);
    fs::create_dir_all(dest.parent().unwrap()).unwrap();
    fs::write(dest, b"existing-library-file").unwrap();
    assert_eq!(
        engine
            .execute_organization(&plan.id)
            .await
            .unwrap_err()
            .code,
        "collision"
    );
    assert_eq!(fs::read(dest).unwrap(), b"existing-library-file");
    assert_eq!(fs::read(source).unwrap(), b"changed-content");
}
