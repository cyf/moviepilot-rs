use moviepilot_core::{
    commands::CommandRequest,
    models::Settings,
    music::{MusicLyricsQuery, DEFAULT_THEAUDIODB_URL},
    vault::Vault,
    AppError, Engine, Result,
};
use serde_json::json;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};
use wiremock::{
    matchers::{method, path, query_param},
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

#[tokio::test]
async fn theaudiodb_search_returns_plain_lyrics_for_exact_title_artist_album() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/fixture-key/searchtrack.php"))
        .and(query_param("t", "Fixture Song"))
        .and(query_param("s", "Fixture Artist"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "track": [{
                "idTrack": "99",
                "strTrack": "Fixture Song",
                "strArtist": "Fixture Artist",
                "strAlbum": "Fixture Album",
                "strTrackLyrics": "line one\nline two"
            }]
        })))
        .mount(&server)
        .await;

    let root = tempfile::tempdir().unwrap();
    let vault = Arc::new(MemoryVault::default());
    vault.set("theaudiodb_api_key", "fixture-key").unwrap();
    let engine = Engine::with_vault(root.path(), vault).unwrap();
    let mut settings = Settings::initial();
    settings.theaudiodb_url = server.uri();
    settings.lrclib_url = String::new();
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
                duration_seconds: None,
                isrc: String::new(),
                version: String::new(),
            },
        })
        .await
        .unwrap();
    assert_eq!(value["lyrics"]["provider"], "theaudiodb");
    assert_eq!(value["lyrics"]["provider_id"], "99");
    assert_eq!(value["lyrics"]["match_score"], 85);
    assert_eq!(value["lyrics"]["plain_lyrics"], "line one\nline two");
    assert!(value["lyrics"]["synced_lyrics"].is_null());
}

#[tokio::test]
async fn theaudiodb_skips_without_api_key() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/fixture-key/searchtrack.php"))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&server)
        .await;

    let root = tempfile::tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(MemoryVault::default())).unwrap();
    let mut settings = Settings::initial();
    settings.theaudiodb_url = server.uri();
    settings.lrclib_url = String::new();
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
                album: String::new(),
                duration_seconds: None,
                isrc: String::new(),
                version: String::new(),
            },
        })
        .await
        .unwrap();
    assert!(value["lyrics"].is_null());
}

#[tokio::test]
async fn default_theaudiodb_origin_is_public_service() {
    assert_eq!(Settings::initial().theaudiodb_url, DEFAULT_THEAUDIODB_URL);
}
