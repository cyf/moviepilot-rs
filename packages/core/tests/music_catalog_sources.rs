use moviepilot_core::{
    commands::CommandRequest,
    models::Settings,
    music::{
        lyrics::{lookup, LyricsSources, MusicLyricsQuery},
        MusicCatalogSource,
    },
    vault::Vault,
    AppError, Engine, Result,
};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};
use wiremock::{
    matchers::{method, path, query_param},
    Mock, MockServer, ResponseTemplate,
};

const MB_ALBUM: &str = "48117b90-a16e-34ca-a514-19c702df1158";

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

struct Fixture {
    _root: tempfile::TempDir,
    engine: Arc<Engine>,
    server: MockServer,
}

async fn fixture(api_key: Option<&str>) -> Fixture {
    let server = MockServer::start().await;
    let root = tempfile::tempdir().unwrap();
    let vault = Arc::new(MemoryVault::default());
    if let Some(api_key) = api_key {
        vault.set("theaudiodb_api_key", api_key).unwrap();
    }
    let engine = Engine::with_vault(root.path(), vault).unwrap();
    let mut settings = Settings::initial();
    settings.musicbrainz_url = format!("{}/ws/2", server.uri());
    settings.theaudiodb_url = server.uri();
    settings.douban_url = server.uri();
    engine
        .execute(CommandRequest::SaveSettings { settings })
        .await
        .unwrap();
    Fixture {
        _root: root,
        engine,
        server,
    }
}

async fn save_sources(engine: &Engine, sources: Vec<MusicCatalogSource>) {
    let mut settings = engine.settings().unwrap();
    settings.music_catalog_sources = sources;
    engine.save_settings(settings).unwrap();
}

fn mb_album() -> Value {
    json!({
        "id": MB_ALBUM,
        "title": "Discovery",
        "primary-type": "Album",
        "first-release-date": "2001-02-26"
    })
}

fn douban_album() -> Value {
    json!({
        "subjects": [{
            "id": "1401853",
            "type": "music",
            "title": "范特西",
            "card_subtitle": "周杰伦"
        }]
    })
}

async fn mount_musicbrainz(server: &MockServer, status: u16) {
    let body = if status == 200 {
        json!({"release-groups": [mb_album()], "count": 1, "offset": 0})
    } else {
        json!({})
    };
    Mock::given(method("GET"))
        .and(path("/ws/2/artist"))
        .and(query_param("query", "Coldplay"))
        .respond_with(ResponseTemplate::new(status).set_body_json(json!({
            "artists": [],
            "count": 0,
            "offset": 0
        })))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/ws/2/release-group"))
        .and(query_param("query", "Coldplay"))
        .respond_with(ResponseTemplate::new(status).set_body_json(body))
        .mount(server)
        .await;
}

async fn mount_douban(server: &MockServer) {
    Mock::given(method("GET"))
        .and(path("/search/subjects"))
        .and(query_param("type", "music"))
        .and(query_param("q", "Coldplay"))
        .and(query_param("start", "0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(douban_album()))
        .mount(server)
        .await;
}

async fn mount_theaudiodb(server: &MockServer, expect: u64) {
    Mock::given(method("GET"))
        .and(path("/fixture-key/search.php"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"artists": null})))
        .expect(expect)
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/fixture-key/searchalbum.php"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"album": null})))
        .expect(expect)
        .mount(server)
        .await;
}

#[tokio::test]
async fn missing_catalog_preference_keeps_the_search_order() {
    let mut value = serde_json::to_value(Settings::initial()).unwrap();
    value
        .as_object_mut()
        .unwrap()
        .remove("music_catalog_sources");
    let settings: Settings = serde_json::from_value(value).unwrap();
    assert_eq!(
        settings.music_catalog_sources,
        vec![
            MusicCatalogSource::MusicBrainz,
            MusicCatalogSource::TheAudioDb,
            MusicCatalogSource::DoubanMusic,
        ]
    );
}

#[tokio::test]
async fn saved_order_changes_recognition_lookup_and_search_keeps_its_merge() {
    let fixture = fixture(None).await;
    save_sources(
        &fixture.engine,
        vec![
            MusicCatalogSource::DoubanMusic,
            MusicCatalogSource::MusicBrainz,
        ],
    )
    .await;
    mount_musicbrainz(&fixture.server, 200).await;
    mount_douban(&fixture.server).await;

    let looked_up = fixture
        .engine
        .lookup_music_catalog("Coldplay", 1)
        .await
        .unwrap();
    assert_eq!(
        looked_up
            .albums
            .iter()
            .map(|album| album.source)
            .collect::<Vec<_>>(),
        vec![
            Some(MusicCatalogSource::DoubanMusic),
            Some(MusicCatalogSource::MusicBrainz),
        ]
    );

    let searched = fixture.engine.music_search("Coldplay", 1).await.unwrap();
    assert_eq!(
        searched.albums[0].source,
        Some(MusicCatalogSource::MusicBrainz)
    );
    assert_eq!(
        searched.albums[1].source,
        Some(MusicCatalogSource::DoubanMusic)
    );
}

#[tokio::test]
async fn unconfigured_theaudiodb_is_skipped_and_a_failed_source_keeps_later_results() {
    let fixture = fixture(None).await;
    mount_theaudiodb(&fixture.server, 0).await;
    mount_musicbrainz(&fixture.server, 503).await;
    mount_douban(&fixture.server).await;

    let looked_up = fixture
        .engine
        .lookup_music_catalog("Coldplay", 1)
        .await
        .unwrap();
    assert_eq!(looked_up.albums.len(), 1);
    assert_eq!(looked_up.albums[0].id, "1401853");
    assert_eq!(
        looked_up.albums[0].source,
        Some(MusicCatalogSource::DoubanMusic)
    );
}

#[tokio::test]
async fn disabled_theaudiodb_is_skipped_even_when_a_key_is_saved() {
    let fixture = fixture(Some("fixture-key")).await;
    save_sources(
        &fixture.engine,
        vec![
            MusicCatalogSource::MusicBrainz,
            MusicCatalogSource::DoubanMusic,
        ],
    )
    .await;
    mount_theaudiodb(&fixture.server, 0).await;
    mount_musicbrainz(&fixture.server, 200).await;

    let looked_up = fixture
        .engine
        .lookup_music_catalog("Coldplay", 1)
        .await
        .unwrap();
    assert_eq!(looked_up.albums[0].id, MB_ALBUM);
    assert!(looked_up
        .albums
        .iter()
        .all(|album| album.source == Some(MusicCatalogSource::MusicBrainz)));
}

#[tokio::test]
async fn lyrics_lookup_skips_a_disabled_catalog_source_and_keeps_results_after_its_failure() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/get"))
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
        .expect(2)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/fixture-key/searchtrack.php"))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&server)
        .await;

    let query = MusicLyricsQuery {
        title: "Fixture Song".into(),
        artist: "Fixture Artist".into(),
        album: "Fixture Album".into(),
        duration_seconds: Some(201),
        isrc: String::new(),
        version: String::new(),
    };
    let skipped = lookup(
        LyricsSources {
            lrclib_url: &server.uri(),
            amll_url: "",
            theaudiodb_url: &server.uri(),
            theaudiodb_key: Some("fixture-key"),
            catalog_sources: &[
                MusicCatalogSource::MusicBrainz,
                MusicCatalogSource::DoubanMusic,
            ],
        },
        &query,
    )
    .await
    .unwrap();
    assert_eq!(skipped.lyrics.unwrap().provider, "lrclib");

    let failed = lookup(
        LyricsSources {
            lrclib_url: &server.uri(),
            amll_url: "",
            theaudiodb_url: "not a url",
            theaudiodb_key: Some("fixture-key"),
            catalog_sources: &[MusicCatalogSource::TheAudioDb],
        },
        &query,
    )
    .await
    .unwrap();
    assert_eq!(failed.lyrics.unwrap().provider, "lrclib");
}
