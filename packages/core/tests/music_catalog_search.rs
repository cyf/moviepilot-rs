use moviepilot_core::{
    commands::CommandRequest, models::Settings, music::MusicCatalogSource, vault::Vault, AppError,
    Engine, Result,
};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};
use wiremock::{
    matchers::{method, path, path_regex, query_param},
    Mock, MockServer, ResponseTemplate,
};

const MB_ARTIST_1: &str = "056e4f3e-d505-4dad-8ec1-d04f521cbb56";
const MB_ARTIST_2: &str = "11111111-1111-4111-8111-111111111111";
const MB_ALBUM_1: &str = "48117b90-a16e-34ca-a514-19c702df1158";
const MB_ALBUM_2: &str = "22222222-2222-4222-8222-222222222222";
const MBID: &str = "cc197bad-dc9c-440d-a5b5-d52ba2e14234";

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
}

async fn fixture(server: &MockServer, api_key: Option<&str>, douban: bool) -> Fixture {
    let root = tempfile::tempdir().unwrap();
    let vault = Arc::new(MemoryVault::default());
    if let Some(api_key) = api_key {
        vault.set("theaudiodb_api_key", api_key).unwrap();
    }
    let engine = Engine::with_vault(root.path(), vault).unwrap();
    let mut settings = Settings::initial();
    settings.musicbrainz_url = format!("{}/ws/2", server.uri());
    settings.theaudiodb_url = server.uri();
    settings.douban_url = if douban { server.uri() } else { String::new() };
    engine
        .execute(CommandRequest::SaveSettings { settings })
        .await
        .unwrap();
    Fixture {
        _root: root,
        engine,
    }
}

fn mb_artist(id: &str, name: &str) -> Value {
    json!({"id": id, "name": name, "sort-name": name, "country": "FR"})
}

fn mb_album(id: &str, title: &str) -> Value {
    json!({"id": id, "title": title, "primary-type": "Album", "first-release-date": "2001-02-26"})
}

async fn mount_musicbrainz(
    server: &MockServer,
    offset: &str,
    artists: Vec<Value>,
    albums: Vec<Value>,
) {
    Mock::given(method("GET"))
        .and(path("/ws/2/artist"))
        .and(query_param("query", "Coldplay"))
        .and(query_param("offset", offset))
        .and(query_param("limit", "25"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "artists": artists,
            "count": artists.len(),
            "offset": offset.parse::<u32>().unwrap()
        })))
        .expect(1)
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/ws/2/release-group"))
        .and(query_param("query", "Coldplay"))
        .and(query_param("offset", offset))
        .and(query_param("limit", "25"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "release-groups": albums,
            "count": albums.len(),
            "offset": offset.parse::<u32>().unwrap()
        })))
        .expect(1)
        .mount(server)
        .await;
}

fn theaudiodb_artists() -> Value {
    json!({
        "artists": [
            {
                "idArtist": "111239",
                "strArtist": "Coldplay",
                "strCountry": "United Kingdom",
                "strMusicBrainzID": MBID,
                "strArtistThumb": "javascript:alert(1)",
                "strArtistWideThumb": "https://img.example/coldplay.jpg"
            },
            {"idArtist": "111239", "strArtist": "Coldplay Duplicate", "strMusicBrainzID": MBID}
        ]
    })
}

fn theaudiodb_albums() -> Value {
    json!({
        "album": [
            {
                "idAlbum": "2109619",
                "idArtist": "111239",
                "strAlbum": "Parachutes",
                "strArtist": "Coldplay",
                "intYearReleased": "2000",
                "strReleaseFormat": "Album",
                "strMusicBrainzID": MB_ALBUM_1,
                "strAlbumThumb": "javascript:alert(1)",
                "strAlbumThumbHQ": "https://img.example/parachutes.jpg"
            },
            {"idAlbum": "2109619", "strAlbum": "Parachutes Duplicate", "strArtist": "Coldplay"},
            {"idAlbum": "111239", "idArtist": "111239", "strAlbum": "Artist Album", "strArtist": "Coldplay"}
        ]
    })
}

fn douban_subjects() -> Value {
    json!({
        "total": 2,
        "subjects": [
            {"id": "1401853", "type": "music", "title": "范特西", "artists": [{"name": "周杰伦"}]},
            {"id": "1401853", "type": "music", "title": "范特西 Again"},
            {"id": "102", "type": "movie", "title": "Film"},
            {"id": MB_ALBUM_1, "type": "music", "title": "Not A Subject"},
            {"id": "", "type": "music", "title": "Missing"},
            {"id": "2109619", "type": "music", "title": "Same Number", "card_subtitle": "Coldplay / 2000"}
        ]
    })
}

async fn mount_theaudiodb(
    server: &MockServer,
    artists: ResponseTemplate,
    albums: ResponseTemplate,
) {
    Mock::given(method("GET"))
        .and(path("/fixture-key/search.php"))
        .and(query_param("s", "Coldplay"))
        .respond_with(artists)
        .expect(1)
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/fixture-key/searchalbum.php"))
        .and(query_param("a", "Coldplay"))
        .respond_with(albums)
        .expect(1)
        .mount(server)
        .await;
}

async fn mount_douban(server: &MockServer, start: &str, body: Value) {
    Mock::given(method("GET"))
        .and(path("/search/subjects"))
        .and(query_param("type", "music"))
        .and(query_param("q", "Coldplay"))
        .and(query_param("start", start))
        .and(query_param("count", "20"))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .expect(1)
        .mount(server)
        .await;
}

#[tokio::test]
async fn search_interleaves_sources_and_keeps_native_ids() {
    let server = MockServer::start().await;
    mount_musicbrainz(
        &server,
        "0",
        vec![
            mb_artist(MB_ARTIST_1, "Coldplay"),
            mb_artist(MB_ARTIST_2, "Coldplay Live"),
        ],
        vec![
            mb_album(MB_ALBUM_1, "Discovery"),
            mb_album(MB_ALBUM_2, "Homework"),
        ],
    )
    .await;
    mount_theaudiodb(
        &server,
        ResponseTemplate::new(200).set_body_json(theaudiodb_artists()),
        ResponseTemplate::new(200).set_body_json(theaudiodb_albums()),
    )
    .await;
    mount_douban(&server, "0", douban_subjects()).await;
    let fixture = fixture(&server, Some("fixture-key"), true).await;

    let result = fixture.engine.music_search(" Coldplay ", 1).await.unwrap();
    let artists: Vec<_> = result
        .artists
        .iter()
        .map(|artist| (artist.source, artist.id.as_str(), artist.name.as_str()))
        .collect();
    assert_eq!(
        artists,
        vec![
            (
                Some(MusicCatalogSource::MusicBrainz),
                MB_ARTIST_1,
                "Coldplay"
            ),
            (Some(MusicCatalogSource::TheAudioDb), "111239", "Coldplay"),
            (
                Some(MusicCatalogSource::MusicBrainz),
                MB_ARTIST_2,
                "Coldplay Live"
            ),
        ]
    );
    assert_eq!(
        result.artists[1].image.as_deref(),
        Some("https://img.example/coldplay.jpg")
    );
    assert_ne!(result.artists[1].id, MBID);

    let albums: Vec<_> = result
        .albums
        .iter()
        .map(|album| (album.source, album.id.as_str(), album.title.as_str()))
        .collect();
    assert_eq!(
        albums,
        vec![
            (
                Some(MusicCatalogSource::MusicBrainz),
                MB_ALBUM_1,
                "Discovery"
            ),
            (
                Some(MusicCatalogSource::TheAudioDb),
                "2109619",
                "Parachutes"
            ),
            (Some(MusicCatalogSource::DoubanMusic), "1401853", "范特西"),
            (
                Some(MusicCatalogSource::MusicBrainz),
                MB_ALBUM_2,
                "Homework"
            ),
            (
                Some(MusicCatalogSource::TheAudioDb),
                "111239",
                "Artist Album"
            ),
            (
                Some(MusicCatalogSource::DoubanMusic),
                "2109619",
                "Same Number"
            ),
        ]
    );
    assert_eq!(result.albums[1].artist_id.as_deref(), Some("111239"));
    assert_eq!(
        result.albums[1].cover.as_deref(),
        Some("https://img.example/parachutes.jpg")
    );
    assert_eq!(result.albums[1].release_date.as_deref(), Some("2000"));
    assert_eq!(result.albums[2].artist_name, "周杰伦");
    assert_eq!(
        serde_json::to_value(result.albums[1].source).unwrap(),
        json!("theaudiodb")
    );
    assert_eq!(
        serde_json::to_value(result.albums[2].source).unwrap(),
        json!("doubanmusic")
    );
}

#[tokio::test]
async fn failed_source_keeps_the_other_results_and_a_missing_key_skips_theaudiodb() {
    let server = MockServer::start().await;
    mount_musicbrainz(
        &server,
        "0",
        vec![mb_artist(MB_ARTIST_1, "Coldplay")],
        vec![mb_album(MB_ALBUM_1, "Discovery")],
    )
    .await;
    Mock::given(method("GET"))
        .and(path("/fixture-key/search.php"))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/fixture-key/searchalbum.php"))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&server)
        .await;
    mount_douban(
        &server,
        "0",
        json!({"subjects": [{"id": "1401853", "type": "music", "title": "范特西"}]}),
    )
    .await;
    let fixture = fixture(&server, None, true).await;

    let result = fixture.engine.music_search("Coldplay", 1).await.unwrap();
    assert_eq!(result.artists.len(), 1);
    assert_eq!(
        result.artists[0].source,
        Some(MusicCatalogSource::MusicBrainz)
    );
    assert_eq!(result.albums.len(), 2);
    assert_eq!(result.albums[0].id, MB_ALBUM_1);
    assert_eq!(result.albums[1].id, "1401853");
    assert_eq!(
        result.albums[1].source,
        Some(MusicCatalogSource::DoubanMusic)
    );
}

#[tokio::test]
async fn theaudiodb_and_musicbrainz_failures_do_not_drop_successful_sources() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/ws/2/artist"))
        .respond_with(ResponseTemplate::new(400))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/ws/2/release-group"))
        .respond_with(ResponseTemplate::new(400))
        .mount(&server)
        .await;
    mount_theaudiodb(
        &server,
        ResponseTemplate::new(200).set_body_json(theaudiodb_artists()),
        ResponseTemplate::new(400),
    )
    .await;
    mount_douban(
        &server,
        "0",
        json!({"subjects": [{"id": "1401853", "type": "music", "title": "范特西"}]}),
    )
    .await;
    let fixture = fixture(&server, Some("fixture-key"), true).await;

    let result = fixture.engine.music_search("Coldplay", 1).await.unwrap();
    assert!(result
        .artists
        .iter()
        .all(|artist| artist.source == Some(MusicCatalogSource::TheAudioDb)));
    assert_eq!(result.artists[0].id, "111239");
    assert!(result
        .albums
        .iter()
        .all(|album| album.source == Some(MusicCatalogSource::DoubanMusic)));
    assert_eq!(result.albums[0].id, "1401853");
    assert_ne!(result.artists[0].id, MBID);
}

#[tokio::test]
async fn douban_failure_keeps_musicbrainz_when_theaudiodb_is_not_configured() {
    let server = MockServer::start().await;
    mount_musicbrainz(
        &server,
        "0",
        vec![mb_artist(MB_ARTIST_1, "Coldplay")],
        vec![mb_album(MB_ALBUM_1, "Discovery")],
    )
    .await;
    Mock::given(method("GET"))
        .and(path("/search/subjects"))
        .respond_with(ResponseTemplate::new(400))
        .expect(1)
        .mount(&server)
        .await;
    let fixture = fixture(&server, None, true).await;
    let result = fixture.engine.music_search("Coldplay", 1).await.unwrap();
    assert_eq!(result.artists[0].id, MB_ARTIST_1);
    assert_eq!(result.albums[0].id, MB_ALBUM_1);
    assert!(result.albums.iter().all(|album| album.id != "1401853"));
}

#[tokio::test]
async fn every_configured_source_failing_returns_an_error() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/ws/2/artist"))
        .respond_with(ResponseTemplate::new(400))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/ws/2/release-group"))
        .respond_with(ResponseTemplate::new(400))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/search/subjects"))
        .respond_with(ResponseTemplate::new(400))
        .mount(&server)
        .await;
    let fixture = fixture(&server, None, true).await;
    let error = fixture
        .engine
        .music_search("Coldplay", 1)
        .await
        .expect_err("all sources failed");
    assert!(!error.code.is_empty());
}

#[tokio::test]
async fn later_pages_do_not_repeat_the_unpaged_theaudiodb_search() {
    let server = MockServer::start().await;
    mount_musicbrainz(
        &server,
        "25",
        vec![mb_artist(MB_ARTIST_2, "Coldplay Live")],
        vec![mb_album(MB_ALBUM_2, "Homework")],
    )
    .await;
    Mock::given(method("GET"))
        .and(path_regex(r"/[^/]+/search(album)?\.php"))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&server)
        .await;
    mount_douban(
        &server,
        "20",
        json!({"subjects": [{"id": "300", "type": "music", "title": "第二页"}]}),
    )
    .await;
    let fixture = fixture(&server, Some("fixture-key"), true).await;
    let result = fixture.engine.music_search("Coldplay", 2).await.unwrap();
    assert_eq!(result.page, 2);
    assert!(result
        .artists
        .iter()
        .all(|artist| artist.source == Some(MusicCatalogSource::MusicBrainz)));
    assert_eq!(result.albums[0].id, MB_ALBUM_2);
    assert_eq!(result.albums[1].id, "300");
    assert_eq!(
        result.albums[1].source,
        Some(MusicCatalogSource::DoubanMusic)
    );
}
