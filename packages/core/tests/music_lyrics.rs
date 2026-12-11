use moviepilot_core::{
    commands::CommandRequest,
    models::Settings,
    music::{MusicLyricsQuery, DEFAULT_LRCLIB_URL},
    vault::Vault,
    AppError, Engine, Result,
};
use serde_json::json;
use std::sync::Arc;
use wiremock::{
    matchers::{method, path, query_param},
    Mock, MockServer, ResponseTemplate,
};

struct NoVault;

impl Vault for NoVault {
    fn get(&self, _: &str) -> Result<String> {
        Err(AppError::new("credentials", "LRCLIB needs no credentials."))
    }
    fn set(&self, _: &str, _: &str) -> Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn exact_lrclib_get_returns_synced_lyrics_without_search() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/get"))
        .and(query_param("track_name", "Fixture Song"))
        .and(query_param("artist_name", "Fixture Artist"))
        .and(query_param("album_name", "Fixture Album"))
        .and(query_param("duration", "201"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": 42,
            "trackName": "Fixture Song",
            "artistName": "Fixture Artist",
            "albumName": "Fixture Album",
            "duration": 201,
            "instrumental": false,
            "plainLyrics": "line one",
            "syncedLyrics": "[00:01.00]line one"
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/search"))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&server)
        .await;

    let root = tempfile::tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(NoVault)).unwrap();
    let mut settings = Settings::initial();
    settings.lrclib_url = server.uri();
    settings.amll_url = String::new();
    engine
        .execute(CommandRequest::SaveSettings { settings })
        .await
        .unwrap();

    let value = engine
        .execute(CommandRequest::LookupMusicLyrics {
            query: MusicLyricsQuery {
                title: "Fixture Song".into(),
                artist: "Fixture Artist".into(),
                album: "Fixture Album".into(),
                duration_seconds: Some(201),
                isrc: String::new(),
                version: String::new(),
            },
        })
        .await
        .unwrap();
    assert_eq!(value["lyrics"]["provider"], "lrclib");
    assert_eq!(value["lyrics"]["provider_id"], "42");
    assert_eq!(value["lyrics"]["match_score"], 100);
    assert_eq!(value["lyrics"]["synced_lyrics"], "[00:01.00]line one");
}

#[tokio::test]
async fn search_fallback_ranks_compatible_candidates_and_rejects_duration_outliers() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/get"))
        .respond_with(ResponseTemplate::new(404).set_body_json(json!({})))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            {
                "id": 1,
                "trackName": "Song!",
                "artistName": "Artist Feat Guest",
                "albumName": "Wrong",
                "duration": 180,
                "plainLyrics": "wrong duration"
            },
            {
                "id": 2,
                "trackName": "Song!",
                "artistName": "Artist",
                "albumName": "Album",
                "duration": 201,
                "syncedLyrics": "[00:01.00]ok"
            }
        ])))
        .mount(&server)
        .await;

    let root = tempfile::tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(NoVault)).unwrap();
    let mut settings = Settings::initial();
    settings.lrclib_url = server.uri();
    settings.amll_url = String::new();
    engine
        .execute(CommandRequest::SaveSettings { settings })
        .await
        .unwrap();

    let value = engine
        .execute(CommandRequest::LookupMusicLyrics {
            query: MusicLyricsQuery {
                title: "Song".into(),
                artist: "Artist".into(),
                album: "Album".into(),
                duration_seconds: Some(200),
                isrc: String::new(),
                version: String::new(),
            },
        })
        .await
        .unwrap();
    assert_eq!(value["lyrics"]["provider_id"], "2");
    assert_eq!(value["lyrics"]["match_score"], 90);
    assert_eq!(value["lyrics"]["synced_lyrics"], "[00:01.00]ok");
}

#[tokio::test]
async fn default_lrclib_origin_is_public_service() {
    assert_eq!(Settings::initial().lrclib_url, DEFAULT_LRCLIB_URL);
}
