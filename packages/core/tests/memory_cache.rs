use moviepilot_core::{
    commands::CommandRequest,
    models::{MetadataProviderKind, Settings},
    vault::Vault,
    AppError, Engine, Result,
};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use wiremock::{
    matchers::{header, path, query_param},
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
        let mut values = self.0.lock().unwrap();
        if value.is_empty() {
            values.remove(key);
        } else {
            values.insert(key.into(), value.into());
        }
        Ok(())
    }
}

fn engine(root: &std::path::Path, server: &MockServer) -> (Arc<Engine>, Arc<MemoryVault>) {
    let vault = Arc::new(MemoryVault::default());
    vault.set("tmdb_token", "cache-test-token").unwrap();
    let engine = Engine::with_vault(root, vault.clone()).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.tmdb_url = server.uri();
    engine.save_settings(settings).unwrap();
    (engine, vault)
}

fn search_page(title: &str) -> Value {
    json!({"results":[{"id":42,"title":title,"name":title,"vote_average":7.5}]})
}

async fn search_mock(server: &MockServer, count: u64) {
    Mock::given(path("/search/movie"))
        .and(query_param("query", "film"))
        .respond_with(ResponseTemplate::new(200).set_body_json(search_page("Film")))
        .expect(count)
        .mount(server)
        .await;
}

#[tokio::test]
async fn old_profiles_default_to_enabled_and_disabled_preference_survives_reopen() {
    assert!(Settings::default().memory_cache);
    let root = tempfile::tempdir().unwrap();
    let vault = Arc::new(MemoryVault::default());
    let engine = Engine::with_vault(root.path(), vault.clone()).unwrap();
    assert!(engine.settings().unwrap().memory_cache);
    let mut old = serde_json::to_value(Settings::initial()).unwrap();
    old.as_object_mut().unwrap().remove("memory_cache");
    engine.db.put("settings", "main", &old).unwrap();
    assert!(engine.settings().unwrap().memory_cache);
    let mut settings = engine.settings().unwrap();
    settings.memory_cache = false;
    engine
        .execute(CommandRequest::SaveSettings { settings })
        .await
        .unwrap();
    assert_eq!(
        engine.execute(CommandRequest::GetSettings).await.unwrap()["memory_cache"],
        false
    );
    drop(engine);
    let reopened = Engine::with_vault(root.path(), vault).unwrap();
    assert!(!reopened.settings().unwrap().memory_cache);
}

#[tokio::test]
async fn disabling_bypasses_reads_and_reenabling_starts_with_empty_cache() {
    let server = MockServer::start().await;
    search_mock(&server, 4).await;
    let root = tempfile::tempdir().unwrap();
    let (engine, _) = engine(root.path(), &server);
    for _ in 0..2 {
        assert_eq!(
            engine.discover("film", "movie").await.unwrap()[0].title,
            "Film"
        );
    }
    let mut settings = engine.settings().unwrap();
    settings.memory_cache = false;
    engine.save_settings(settings.clone()).unwrap();
    for _ in 0..2 {
        engine.discover("film", "movie").await.unwrap();
    }
    settings.memory_cache = true;
    engine.save_settings(settings).unwrap();
    for _ in 0..2 {
        engine.discover("film", "movie").await.unwrap();
    }
}

#[tokio::test]
async fn concurrent_metadata_reads_share_one_successful_request() {
    let server = MockServer::start().await;
    Mock::given(path("/search/movie"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_delay(Duration::from_millis(30))
                .set_body_json(search_page("Shared")),
        )
        .expect(1)
        .mount(&server)
        .await;
    let root = tempfile::tempdir().unwrap();
    let (engine, _) = engine(root.path(), &server);
    let mut tasks = Vec::new();
    for _ in 0..12 {
        let engine = engine.clone();
        tasks.push(tokio::spawn(async move {
            engine.discover("film", "movie").await.unwrap()
        }));
    }
    for task in tasks {
        assert_eq!(task.await.unwrap()[0].title, "Shared");
    }
}

#[tokio::test]
async fn credentials_are_checked_on_hits_and_rotation_invalidates_cached_results() {
    let server = MockServer::start().await;
    Mock::given(path("/search/movie"))
        .and(header("Authorization", "Bearer cache-test-token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(search_page("Original")))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/search/movie"))
        .and(header("Authorization", "Bearer rotated-token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(search_page("Rotated")))
        .expect(1)
        .mount(&server)
        .await;
    let root = tempfile::tempdir().unwrap();
    let (engine, vault) = engine(root.path(), &server);
    assert_eq!(
        engine.discover("film", "movie").await.unwrap()[0].title,
        "Original"
    );
    vault.set("tmdb_token", "").unwrap();
    assert_eq!(
        engine.discover("film", "movie").await.unwrap_err().code,
        "credentials"
    );
    engine.set_secret("tmdb_token", "rotated-token").unwrap();
    for _ in 0..2 {
        assert_eq!(
            engine.discover("film", "movie").await.unwrap()[0].title,
            "Rotated"
        );
    }
}

#[tokio::test]
async fn failures_are_not_cached_and_success_never_masks_invalid_arguments() {
    let server = MockServer::start().await;
    Mock::given(path("/search/movie"))
        .respond_with(ResponseTemplate::new(401))
        .expect(1)
        .mount(&server)
        .await;
    let root = tempfile::tempdir().unwrap();
    let (engine, _) = engine(root.path(), &server);
    assert!(engine.discover("film", "movie").await.is_err());
    server.verify().await;
    server.reset().await;
    search_mock(&server, 1).await;
    engine.discover("film", "movie").await.unwrap();
    assert_eq!(
        engine
            .discover(&format!("film{}", " ".repeat(201)), "movie")
            .await
            .unwrap_err()
            .code,
        "browse_request"
    );
    engine.discover("film", "movie").await.unwrap();
}

#[tokio::test]
async fn cache_is_isolated_per_engine_profile_and_not_persisted() {
    let server = MockServer::start().await;
    search_mock(&server, 3).await;
    let root = tempfile::tempdir().unwrap();
    let (first, vault) = engine(root.path(), &server);
    first.discover("film", "movie").await.unwrap();
    first.discover("film", "movie").await.unwrap();
    let other = tempfile::tempdir().unwrap();
    let (second, _) = engine(other.path(), &server);
    second.discover("film", "movie").await.unwrap();
    drop(first);
    let reopened = Engine::with_vault(root.path(), vault).unwrap();
    reopened.discover("film", "movie").await.unwrap();
}

#[tokio::test]
async fn providers_endpoints_languages_and_media_kinds_have_separate_entries() {
    let server = MockServer::start().await;
    for (route, language) in [
        ("/search/movie", "en-US"),
        ("/search/tv", "en-US"),
        ("/search/movie", "zh-CN"),
    ] {
        Mock::given(path(route))
            .and(query_param("language", language))
            .respond_with(ResponseTemplate::new(200).set_body_json(search_page(language)))
            .expect(1)
            .mount(&server)
            .await;
    }
    Mock::given(path("/search/subject/film"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"list":[{"id":42,"type":2,"name":"Anime","date":"2026","rating":{"score":7.5}}]})))
        .expect(1).mount(&server).await;
    let root = tempfile::tempdir().unwrap();
    let (engine, _) = engine(root.path(), &server);
    for _ in 0..2 {
        engine.discover("film", "movie").await.unwrap();
    }
    for _ in 0..2 {
        engine.discover("film", "tv").await.unwrap();
    }
    let mut settings = engine.settings().unwrap();
    settings.language = "zh-Hans".into();
    settings.bangumi_url = server.uri();
    engine.save_settings(settings.clone()).unwrap();
    for _ in 0..2 {
        engine.discover("film", "movie").await.unwrap();
    }
    for _ in 0..2 {
        engine
            .discover_on("film", "tv", Some(MetadataProviderKind::Bangumi))
            .await
            .unwrap();
    }
    let other = MockServer::start().await;
    search_mock(&other, 1).await;
    settings.tmdb_url = other.uri();
    engine.save_settings(settings).unwrap();
    for _ in 0..2 {
        engine.discover("film", "movie").await.unwrap();
    }
}

#[tokio::test]
async fn shared_commands_cache_rich_metadata_and_seasons_and_bypass_when_disabled() {
    let server = MockServer::start().await;
    Mock::given(path("/movie/42"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"id":42,"title":"Film","vote_average":7.5})),
        )
        .expect(3)
        .mount(&server)
        .await;
    Mock::given(path("/tv/42/season/1"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"id":101,"season_number":1,"name":"Season 1","episodes":[]})),
        )
        .expect(3)
        .mount(&server)
        .await;
    let root = tempfile::tempdir().unwrap();
    let (engine, _) = engine(root.path(), &server);
    for enabled in [true, false] {
        if !enabled {
            let mut settings = engine.settings().unwrap();
            settings.memory_cache = false;
            engine.save_settings(settings).unwrap();
        }
        for _ in 0..2 {
            let details = engine
                .execute(CommandRequest::MediaDetails {
                    id: 42,
                    kind: "movie".into(),
                    provider: None,
                })
                .await
                .unwrap();
            assert_eq!(details["media"]["title"], "Film");
            let season = engine
                .execute(CommandRequest::MediaSeason {
                    id: 42,
                    season: 1,
                    provider: None,
                })
                .await
                .unwrap();
            assert_eq!(season["id"], 101);
        }
    }
}

#[tokio::test]
async fn service_tool_metadata_details_reuse_the_shared_cache() {
    let server = MockServer::start().await;
    Mock::given(path("/movie/42"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"id":42,"title":"Film","vote_average":7.5})),
        )
        .expect(1)
        .mount(&server)
        .await;
    let root = tempfile::tempdir().unwrap();
    let (engine, _) = engine(root.path(), &server);
    let request = json!({"id":42,"kind":"movie"});

    let first = engine
        .call_service_tool("moviepilot_media_details", &request)
        .await
        .unwrap();
    let second = engine
        .call_service_tool("moviepilot_media_details", &request)
        .await
        .unwrap();
    assert_eq!(first, second);
    assert_eq!(first["media"]["title"], "Film");
}

#[tokio::test]
#[ignore = "manual local metadata-cache microbenchmark"]
async fn metadata_cache_hit_microbenchmark() {
    const HITS: u32 = 1_000;
    let server = MockServer::start().await;
    Mock::given(path("/search/movie"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_delay(Duration::from_millis(20))
                .set_body_json(search_page("Warm")),
        )
        .mount(&server)
        .await;
    let root = tempfile::tempdir().unwrap();
    let (engine, _) = engine(root.path(), &server);

    let cold = Instant::now();
    engine.discover("film", "movie").await.unwrap();
    let cold = cold.elapsed();
    let hot = Instant::now();
    for _ in 0..HITS {
        engine.discover("film", "movie").await.unwrap();
    }
    let hot = hot.elapsed();
    eprintln!(
        "metadata cache benchmark: cold={cold:?}, hot_total={hot:?}, hot_per_call={:?}",
        hot / HITS
    );
}
