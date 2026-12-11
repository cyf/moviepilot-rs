use moviepilot_core::{
    commands::CommandRequest,
    providers::{client, MusicBrainz, MusicMetadataProvider},
    vault::Vault,
    AppError, Engine,
};
use serde_json::{json, Value};
use std::sync::Arc;
use wiremock::{
    matchers::{header, method, path, query_param},
    Mock, MockServer, ResponseTemplate,
};

const ARTIST: &str = "056e4f3e-d505-4dad-8ec1-d04f521cbb56";
const ALBUM: &str = "48117b90-a16e-34ca-a514-19c702df1158";
const RELEASE: &str = "098060d4-ba3c-469d-88b0-08642261c7ab";
const TRACK: &str = "5bc23f28-1b3a-33c7-ac1a-5d78c63cd8d1";

struct NoVault;
impl Vault for NoVault {
    fn get(&self, _: &str) -> moviepilot_core::Result<String> {
        panic!("music metadata must not access credentials")
    }
    fn set(&self, _: &str, _: &str) -> moviepilot_core::Result<()> {
        panic!("music metadata must not write credentials")
    }
}

fn provider(server: &MockServer) -> MusicBrainz {
    MusicBrainz {
        client: client().unwrap(),
        base: format!("{}/ws/2", server.uri()),
    }
}

fn artist() -> Value {
    json!({"id":ARTIST,"name":"Daft Punk 影迷","sort-name":"Daft Punk","country":"FR","disambiguation":"French electronic duo"})
}

fn album() -> Value {
    json!({"id":ALBUM,"title":"Discovery 夜曲","first-release-date":"2001-02-26","primary-type":"Album","artist-credit":[{"name":"Daft Punk 影迷","artist":{"id":ARTIST,"name":"Daft Punk 影迷"}}]})
}

#[tokio::test]
async fn search_preserves_unicode_paging_attribution_and_normalizes_duplicate_results() {
    let server = MockServer::start().await;
    for (route, key, rows, count) in [
        ("artist", "artists", vec![artist(), artist()], 60),
        (
            "release-group",
            "release-groups",
            vec![album(), album()],
            40,
        ),
    ] {
        Mock::given(method("GET"))
            .and(path(format!("/ws/2/{route}")))
            .and(query_param("query", "Discovery 夜曲 & Daft"))
            .and(query_param("limit", "25"))
            .and(query_param("offset", "25"))
            .and(query_param("fmt", "json"))
            .and(header("User-Agent", "MoviePilot-Desktop/0.1"))
            .and(header("Accept", "application/json"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({key:rows,"count":count,"offset":25})),
            )
            .expect(1)
            .mount(&server)
            .await;
    }
    let result = provider(&server)
        .search(" Discovery 夜曲 & Daft ", 2)
        .await
        .unwrap();
    assert_eq!(result.page, 2);
    assert_eq!(result.pages, 3);
    assert_eq!(result.total, 100);
    assert_eq!(result.artists.len(), 1);
    assert_eq!(result.albums.len(), 1);
    assert_eq!(result.artists[0].country.as_deref(), Some("FR"));
    assert_eq!(result.albums[0].artist_id.as_deref(), Some(ARTIST));
    assert_eq!(result.albums[0].artist_name, "Daft Punk 影迷");
    assert_eq!(result.albums[0].release_date.as_deref(), Some("2001-02-26"));
    assert!(result.albums[0]
        .cover
        .as_deref()
        .unwrap()
        .starts_with("https://coverartarchive.org/release-group/"));
    let requests = server.received_requests().await.unwrap();
    assert!(requests
        .iter()
        .all(|request| !request.headers.contains_key("authorization")
            && !request.headers.contains_key("cookie")));
}

#[tokio::test]
async fn explore_uses_public_catalog_queries_without_claiming_a_popularity_chart() {
    let server = MockServer::start().await;
    Mock::given(path("/ws/2/artist"))
        .and(query_param("query", "type:group"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"artists":[artist()],"count":1})),
        )
        .mount(&server)
        .await;
    Mock::given(path("/ws/2/release-group"))
        .and(query_param("query", "primarytype:album"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"release-groups":[album()],"count":1})),
        )
        .mount(&server)
        .await;
    let result = provider(&server).explore(1).await.unwrap();
    assert_eq!(result.artists.len(), 1);
    assert_eq!(result.albums.len(), 1);
}

#[tokio::test]
async fn album_selects_an_official_release_and_loads_real_tracklist_with_zero_and_unknown_lengths()
{
    let server = MockServer::start().await;
    let mut body = album();
    body["releases"] = json!([
        {"id":"aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa","date":"1999","status":"Bootleg"},
        {"id":RELEASE,"date":"2001-02-26","status":"Official"},
    ]);
    Mock::given(path(format!("/ws/2/release-group/{ALBUM}")))
        .and(query_param("inc", "artist-credits+releases"))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path(format!("/ws/2/release/{RELEASE}")))
        .and(query_param("inc", "recordings+artist-credits+release-groups+isrcs+recording-level-rels+work-rels+work-level-rels+artist-rels"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id":RELEASE,"release-group":{"id":ALBUM},"media":[{"track-count":3,"tracks":[
            {"id":TRACK,"number":"1","title":"One More Time","length":320840},
            {"id":"bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb","number":"2","title":"Silence","length":0},
            {"id":"cccccccc-cccc-cccc-cccc-cccccccccccc","number":"3","recording":{"title":"Unknown duration"},"length":null}
        ]}]})))
        .expect(1)
        .mount(&server)
        .await;
    let result = provider(&server).album(ALBUM).await.unwrap();
    assert_eq!(result.release_id.as_deref(), Some(RELEASE));
    assert_eq!(result.album.track_count, Some(3));
    assert!(result.tracks_complete);
    assert_eq!(result.tracks[0].length_seconds, Some(320));
    assert_eq!(result.tracks[1].length_seconds, Some(0));
    assert_eq!(result.tracks[2].length_seconds, None);
}

#[tokio::test]
async fn artist_discography_preserves_identity_and_reports_incomplete_pages() {
    let server = MockServer::start().await;
    Mock::given(path(format!("/ws/2/artist/{ARTIST}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(artist()))
        .mount(&server)
        .await;
    let mut row = album();
    row["artist-credit"] = Value::Null;
    Mock::given(path("/ws/2/release-group"))
        .and(query_param("artist", ARTIST))
        .and(query_param("limit", "100"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"release-groups":[row],"release-group-count":130})),
        )
        .mount(&server)
        .await;
    let result = provider(&server).artist(ARTIST).await.unwrap();
    assert_eq!(result.artist.id, ARTIST);
    assert_eq!(result.albums_total, 130);
    assert!(!result.albums_complete);
    assert_eq!(result.albums[0].artist_id.as_deref(), Some(ARTIST));
    assert_eq!(result.albums[0].artist_name, "Daft Punk 影迷");
    assert!(result.related.is_empty());
}

#[tokio::test]
async fn artist_relations_rank_known_types_and_skip_self_and_invalid_targets() {
    let server = MockServer::start().await;
    let band = "11111111-1111-4111-8111-111111111111";
    let sibling = "22222222-2222-4222-8222-222222222222";
    let other = "33333333-3333-4333-8333-333333333333";
    let mut body = artist();
    body["relations"] = json!([
        {"type": "sibling", "target-type": "artist", "artist": {"id": sibling, "name": "Sibling", "sort-name": "Sibling"}},
        {"type": "member of band", "target-type": "artist", "artist": {"id": band, "name": "Band", "sort-name": "Band", "disambiguation": "group"}},
        {"type": "member of band", "target-type": "artist", "artist": {"id": ARTIST, "name": "Daft Punk 影迷"}},
        {"type": "fan", "target-type": "artist", "artist": {"id": other, "name": "Other", "sort-name": "Other"}},
        {"type": "member of band", "target-type": "url"},
        {"type": "collaboration", "target-type": "artist", "artist": {"id": "not-a-uuid", "name": "Broken"}}
    ]);
    Mock::given(path(format!("/ws/2/artist/{ARTIST}")))
        .and(query_param("inc", "artist-rels"))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .mount(&server)
        .await;
    Mock::given(path("/ws/2/release-group"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"release-groups":[album()],"release-group-count":1})),
        )
        .mount(&server)
        .await;
    let result = provider(&server).artist(ARTIST).await.unwrap();
    assert_eq!(
        result
            .related
            .iter()
            .map(|item| item.name.as_str())
            .collect::<Vec<_>>(),
        vec!["Band", "Sibling", "Other"]
    );
    assert_eq!(result.related[0].disambiguation.as_deref(), Some("group"));
}

#[tokio::test]
async fn malformed_queries_and_ids_fail_before_network_or_vault_access() {
    let root = tempfile::tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(NoVault)).unwrap();
    for request in [
        CommandRequest::MusicSearch {
            query: "".into(),
            page: 1,
        },
        CommandRequest::MusicSearch {
            query: "Album\nSecret".into(),
            page: 1,
        },
        CommandRequest::MusicSearch {
            query: "Album".repeat(60),
            page: 1,
        },
        CommandRequest::MusicSearch {
            query: "Album".into(),
            page: 0,
        },
        CommandRequest::MusicExplore {
            request: moviepilot_core::music::MusicExploreRequest {
                page: 501,
                ..Default::default()
            },
        },
    ] {
        assert_eq!(
            engine.execute(request).await.unwrap_err().code,
            "music_query"
        );
    }
    for request in [
        CommandRequest::MusicAlbum {
            id: "../foreign".into(),
        },
        CommandRequest::MusicArtist {
            id: "https://foreign.example".into(),
        },
    ] {
        assert_eq!(engine.execute(request).await.unwrap_err().code, "music_id");
    }
}

#[tokio::test]
async fn mismatched_and_malformed_responses_do_not_manufacture_empty_successes() {
    let server = MockServer::start().await;
    let mut wrong = artist();
    wrong["id"] = json!("aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa");
    Mock::given(path(format!("/ws/2/artist/{ARTIST}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(wrong))
        .mount(&server)
        .await;
    assert_eq!(
        provider(&server).artist(ARTIST).await.unwrap_err().code,
        "music_response"
    );
    Mock::given(path(format!("/ws/2/release-group/{ALBUM}")))
        .respond_with(ResponseTemplate::new(200).set_body_string("<html>Private failure</html>"))
        .mount(&server)
        .await;
    let error = provider(&server).album(ALBUM).await.unwrap_err();
    assert_eq!(error.code, "music_response");
    assert!(!error.message.contains("Private failure"));
}

#[tokio::test]
async fn missing_search_counts_and_foreign_album_releases_are_rejected() {
    let server = MockServer::start().await;
    Mock::given(path("/ws/2/artist"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"artists":[]})))
        .mount(&server)
        .await;
    Mock::given(path("/ws/2/release-group"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"release-groups":[],"count":0})),
        )
        .mount(&server)
        .await;
    assert_eq!(
        provider(&server).search("Album", 1).await.unwrap_err().code,
        "music_response"
    );
    let mut row = album();
    row["releases"] = json!([{"id":RELEASE,"status":"Official"}]);
    Mock::given(path(format!("/ws/2/release-group/{ALBUM}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(row))
        .mount(&server)
        .await;
    Mock::given(path(format!("/ws/2/release/{RELEASE}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id":RELEASE,"release-group":{"id":"aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa"},"media":[]})))
        .mount(&server).await;
    assert_eq!(
        provider(&server).album(ALBUM).await.unwrap_err().code,
        "music_response"
    );
}

#[tokio::test]
async fn authentication_failure_is_not_retried_and_public_read_retries_are_bounded() {
    let server = MockServer::start().await;
    Mock::given(path(format!("/ws/2/artist/{ARTIST}")))
        .respond_with(ResponseTemplate::new(401).set_body_string("Private response"))
        .expect(1)
        .mount(&server)
        .await;
    let error: AppError = provider(&server).artist(ARTIST).await.unwrap_err();
    assert_eq!(error.code, "authentication");
    assert!(!error.message.contains("Private response"));
    let attempts = Arc::new(std::sync::Mutex::new(Vec::<std::time::Instant>::new()));
    let seen = attempts.clone();
    Mock::given(path(format!("/ws/2/release-group/{ALBUM}")))
        .respond_with(move |_: &wiremock::Request| {
            seen.lock().unwrap().push(std::time::Instant::now());
            ResponseTemplate::new(503)
        })
        .expect(3)
        .mount(&server)
        .await;
    assert_eq!(
        provider(&server).album(ALBUM).await.unwrap_err().code,
        "service_unavailable"
    );
    let attempts = attempts.lock().unwrap();
    assert_eq!(attempts.len(), 3);
    assert!(attempts
        .windows(2)
        .all(|pair| pair[1].duration_since(pair[0]).as_millis() >= 950));
}

#[tokio::test]
async fn configured_command_endpoint_is_persisted_and_does_not_read_or_write_vault_credentials() {
    let root = tempfile::tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = Engine::with_vault(root.path(), Arc::new(NoVault)).unwrap();
    let mut settings = engine.settings().unwrap();
    assert_eq!(settings.musicbrainz_url, "https://musicbrainz.org/ws/2");
    let mut legacy = serde_json::to_value(&settings).unwrap();
    legacy.as_object_mut().unwrap().remove("musicbrainz_url");
    assert_eq!(
        serde_json::from_value::<moviepilot_core::models::Settings>(legacy)
            .unwrap()
            .musicbrainz_url,
        settings.musicbrainz_url
    );
    settings.musicbrainz_url = format!("{}/ws/2", server.uri());
    // This check is MusicBrainz-only. Leave TheAudioDB and Douban unconfigured
    // so search does not read the vault or call another provider.
    settings.theaudiodb_url = String::new();
    settings.douban_url = String::new();
    engine.save_settings(settings.clone()).unwrap();
    for (route, key, rows) in [
        ("artist", "artists", vec![artist()]),
        ("release-group", "release-groups", vec![album()]),
    ] {
        Mock::given(path(format!("/ws/2/{route}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({key:rows,"count":1})))
            .expect(1)
            .mount(&server)
            .await;
    }
    let result = engine
        .execute(CommandRequest::MusicSearch {
            query: "Daft Punk".into(),
            page: 1,
        })
        .await
        .unwrap();
    assert_eq!(result["artists"][0]["id"], ARTIST);
    assert_eq!(result["albums"][0]["id"], ALBUM);
    drop(engine);
    let reopened = Engine::with_vault(root.path(), Arc::new(NoVault)).unwrap();
    assert_eq!(
        reopened.settings().unwrap().musicbrainz_url,
        settings.musicbrainz_url
    );
    for base in [
        "file:///tmp/music",
        "https://user:password@music.example/ws/2",
        "https://music.example/ws/2?token=secret",
    ] {
        settings.musicbrainz_url = base.into();
        assert_eq!(
            reopened.save_settings(settings.clone()).unwrap_err().code,
            "configuration"
        );
    }
}
