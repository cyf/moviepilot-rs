use moviepilot_core::{
    commands::CommandRequest,
    music::{
        subscriptions::MusicSubscriptionConfig, MusicAlbumType, MusicArtistSubscriptionResult,
    },
    providers::{client, MusicBrainz, MusicMetadataProvider},
    vault::Vault,
    Engine,
};
use serde_json::{json, Value};
use std::sync::Arc;
use wiremock::{
    matchers::{method, path, query_param},
    Mock, MockServer, ResponseTemplate,
};

const ARTIST: &str = "056e4f3e-d505-4dad-8ec1-d04f521cbb56";
const ALBUM: &str = "48117b90-a16e-34ca-a514-19c702df1158";
const RELEASE: &str = "098060d4-ba3c-469d-88b0-08642261c7ab";
const OTHER: &str = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
const TRACK: &str = "5bc23f28-1b3a-33c7-ac1a-5d78c63cd8d1";
const RECORDING: &str = "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb";

struct NoVault;
impl Vault for NoVault {
    fn get(&self, _: &str) -> moviepilot_core::Result<String> {
        panic!("music catalog must not access credentials")
    }
    fn set(&self, _: &str, _: &str) -> moviepilot_core::Result<()> {
        panic!("music catalog must not write credentials")
    }
}

fn provider(server: &MockServer) -> MusicBrainz {
    MusicBrainz {
        client: client().unwrap(),
        base: format!("{}/ws/2", server.uri()),
    }
}

fn credits(name: &str) -> Value {
    json!([{"name":name,"artist":{"id":ARTIST,"name":name}}])
}

fn album() -> Value {
    json!({"id":ALBUM,"title":"Discovery 夜曲","primary-type":"Album",
        "first-release-date":"2001-02-26","artist-credit":credits("Daft Punk"),
        "releases":[{"id":OTHER,"date":"2001","status":"Official"}]})
}

fn release() -> Value {
    json!({"id":RELEASE,"title":"Discovery 日本版","date":"2001-03-14","country":"JP",
    "status":"Official","packaging":"Jewel Case","release-group":{"id":ALBUM},
    "artist-credit":credits("Daft Punk"),"media":[
        {"position":1,"format":"CD","track-count":1,"tracks":[
            {"id":TRACK,"position":1,"number":"A1","title":"One More Time","length":0,
             "artist-credit":credits("Track credit"),"recording":{"id":RECORDING,"length":120000}}
        ]},
        {"position":2,"format":"CD","track-count":1,"tracks":[
            {"id":OTHER,"position":1,"number":"1","recording":{"id":RECORDING,
                "title":"One More Time (live)","length":121000,"artist-credit":credits("Live credit")}}
        ]}
    ]})
}

async fn mock_album(server: &MockServer) {
    Mock::given(method("GET"))
        .and(path(format!("/ws/2/release-group/{ALBUM}")))
        .and(query_param("inc", "artist-credits+releases"))
        .respond_with(ResponseTemplate::new(200).set_body_json(album()))
        .expect(1)
        .mount(server)
        .await;
}

#[tokio::test]
async fn explicit_edition_preserves_release_recording_and_multidisc_track_identities() {
    let server = MockServer::start().await;
    mock_album(&server).await;
    Mock::given(path(format!("/ws/2/release/{RELEASE}")))
        .and(query_param(
            "inc",
            "recordings+artist-credits+release-groups+isrcs+recording-level-rels+work-rels+work-level-rels+artist-rels",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(release()))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path(format!("/ws/2/release/{OTHER}")))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&server)
        .await;
    let result = provider(&server)
        .album_edition(ALBUM, RELEASE)
        .await
        .unwrap();
    assert_eq!(result.release_id.as_deref(), Some(RELEASE));
    assert!(result.tracks_complete);
    assert_eq!(result.album.id, ALBUM);
    assert_eq!(result.album.track_count, Some(2));
    let edition = result.selected_release.unwrap();
    assert_eq!(edition.title, "Discovery 日本版");
    assert_eq!(edition.date.as_deref(), Some("2001-03-14"));
    assert_eq!(edition.country.as_deref(), Some("JP"));
    assert_eq!(edition.status.as_deref(), Some("Official"));
    assert_eq!(edition.packaging.as_deref(), Some("Jewel Case"));
    assert_eq!(edition.formats, ["CD"]);
    assert_eq!(edition.track_count, Some(2));
    assert!(edition
        .cover
        .unwrap()
        .contains(&format!("/release/{RELEASE}/")));
    assert_eq!(result.tracks[0].id, TRACK);
    assert_eq!(result.tracks[0].recording_id.as_deref(), Some(RECORDING));
    assert_eq!(result.tracks[0].number, "A1");
    assert_eq!(result.tracks[0].disc_number, 1);
    assert_eq!(result.tracks[0].position, 1);
    assert_eq!(result.tracks[0].artist_name, "Track credit");
    assert_eq!(result.tracks[0].length_seconds, Some(0));
    assert_eq!(result.tracks[1].disc_number, 2);
    assert_eq!(result.tracks[1].position, 1);
    assert_eq!(result.tracks[1].artist_name, "Live credit");
    assert_eq!(result.tracks[1].length_seconds, Some(121));
    // Recording IDs may repeat on different release tracks; neither is lost.
    assert_eq!(result.tracks.len(), 2);
}

#[tokio::test]
async fn unavailable_selected_edition_never_falls_back_to_the_preferred_release() {
    let server = MockServer::start().await;
    mock_album(&server).await;
    Mock::given(path(format!("/ws/2/release/{RELEASE}")))
        .respond_with(ResponseTemplate::new(404).set_body_string("private details"))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path(format!("/ws/2/release/{OTHER}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(release()))
        .expect(0)
        .mount(&server)
        .await;
    let error = provider(&server)
        .album_edition(ALBUM, RELEASE)
        .await
        .unwrap_err();
    assert_eq!(error.code, "service_response");
    assert!(!error.message.contains("private details"));
}

#[tokio::test]
async fn exact_editions_reject_foreign_or_unproven_album_ownership_and_wrong_release_ids() {
    let server = MockServer::start().await;
    for invalid in [
        {
            let mut row = release();
            row["id"] = json!(OTHER);
            row
        },
        {
            let mut row = release();
            row["release-group"]["id"] = json!(OTHER);
            row
        },
        {
            let mut row = release();
            row.as_object_mut().unwrap().remove("release-group");
            row
        },
    ] {
        server.reset().await;
        mock_album(&server).await;
        Mock::given(path(format!("/ws/2/release/{RELEASE}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(invalid))
            .expect(1)
            .mount(&server)
            .await;
        assert_eq!(
            provider(&server)
                .album_edition(ALBUM, RELEASE)
                .await
                .unwrap_err()
                .code,
            "music_response"
        );
    }
}

#[tokio::test]
async fn release_catalog_uses_real_paging_counts_and_deduplicates_editions() {
    let server = MockServer::start().await;
    Mock::given(path("/ws/2/release"))
        .and(query_param("release-group", ALBUM))
        .and(query_param("inc", "media+artist-credits+release-groups"))
        .and(query_param("limit", "25"))
        .and(query_param("offset", "25"))
        .and(query_param("fmt", "json"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "release-count":60,"release-offset":25,"releases":[release(),release()]
        })))
        .expect(1)
        .mount(&server)
        .await;
    let result = provider(&server).album_releases(ALBUM, 2).await.unwrap();
    assert_eq!(result.album_id, ALBUM);
    assert_eq!((result.page, result.pages, result.total), (2, 3, 60));
    assert_eq!(result.releases.len(), 1);
    assert_eq!(result.releases[0].id, RELEASE);
    assert_eq!(result.releases[0].track_count, Some(2));
}

#[tokio::test]
async fn browse_catalogs_reject_missing_and_inconsistent_counts_offsets_and_foreign_owners() {
    let server = MockServer::start().await;
    for invalid in [
        json!({"releases":[],"release-offset":0}),
        json!({"releases":[],"release-count":0}),
        json!({"releases":[],"release-count":0,"release-offset":25}),
        json!({"releases":[release()],"release-count":0,"release-offset":0}),
        json!({"releases":vec![release();26],"release-count":26,"release-offset":0}),
        {
            let mut row = release();
            row["release-group"]["id"] = json!(OTHER);
            json!({"releases":[row],"release-count":1,"release-offset":0})
        },
        {
            let mut row = release();
            row["id"] = json!("invalid");
            json!({"releases":[row],"release-count":1,"release-offset":0})
        },
    ] {
        server.reset().await;
        Mock::given(path("/ws/2/release"))
            .respond_with(ResponseTemplate::new(200).set_body_json(invalid))
            .mount(&server)
            .await;
        assert_eq!(
            provider(&server)
                .album_releases(ALBUM, 1)
                .await
                .unwrap_err()
                .code,
            "music_response"
        );
    }
    server.reset().await;
    Mock::given(path("/ws/2/release-group"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "release-groups":[album()],"release-group-count":26,"release-group-offset":0
        })))
        .mount(&server)
        .await;
    assert_eq!(
        provider(&server)
            .artist_albums(ARTIST, 2, None)
            .await
            .unwrap_err()
            .code,
        "music_response"
    );
}

#[tokio::test]
async fn artist_catalog_browses_past_100_with_type_filters_and_real_artist_credits() {
    let server = MockServer::start().await;
    let mut collaboration = album();
    collaboration["artist-credit"] = json!([
        {"name":"Guest","joinphrase":" feat. ","artist":{"id":OTHER,"name":"Guest"}},
        {"name":"Daft Punk","artist":{"id":ARTIST,"name":"Daft Punk"}}
    ]);
    Mock::given(path("/ws/2/release-group"))
        .and(query_param("artist", ARTIST))
        .and(query_param("inc", "artist-credits"))
        .and(query_param("limit", "25"))
        .and(query_param("offset", "100"))
        .and(query_param("type", "live"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "release-group-count":130,"release-group-offset":100,
            "release-groups":[collaboration.clone(),collaboration]
        })))
        .expect(1)
        .mount(&server)
        .await;
    let result = provider(&server)
        .artist_albums(ARTIST, 5, Some(MusicAlbumType::Live))
        .await
        .unwrap();
    assert_eq!(result.artist_id, ARTIST);
    assert_eq!((result.page, result.pages, result.total), (5, 6, 130));
    assert_eq!(result.album_type, Some(MusicAlbumType::Live));
    assert_eq!(result.albums.len(), 1);
    assert_eq!(result.albums[0].artist_name, "Guest feat. Daft Punk");
    assert_eq!(result.albums[0].artist_id.as_deref(), Some(OTHER));
}

#[tokio::test]
async fn artist_catalog_preserves_more_than_eight_joined_credits() {
    let server = MockServer::start().await;
    let mut collaboration = album();
    collaboration["artist-credit"] = Value::Array(
        (1..=10)
            .map(|index| {
                json!({
                    "name":format!("Artist {index}"),
                    "joinphrase":if index < 10 { " feat. " } else { "" },
                    "artist":{"id":ARTIST}
                })
            })
            .collect(),
    );
    Mock::given(path("/ws/2/release-group"))
        .and(query_param("artist", ARTIST))
        .and(query_param("inc", "artist-credits"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "release-group-count":1,"release-group-offset":0,
            "release-groups":[collaboration]
        })))
        .expect(1)
        .mount(&server)
        .await;
    let result = provider(&server)
        .artist_albums(ARTIST, 1, None)
        .await
        .unwrap();
    let expected = (1..=10)
        .map(|index| format!("Artist {index}"))
        .collect::<Vec<_>>()
        .join(" feat. ");
    assert_eq!(result.albums[0].artist_name, expected);
    assert_eq!(result.albums[0].artist_id.as_deref(), Some(ARTIST));
}

#[tokio::test]
async fn artist_summary_preserves_collaboration_credits_and_only_falls_back_without_a_name() {
    let server = MockServer::start().await;
    Mock::given(path(format!("/ws/2/artist/{ARTIST}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id":ARTIST,"name":"Daft Punk"
        })))
        .expect(1)
        .mount(&server)
        .await;
    let mut collaboration = album();
    collaboration["artist-credit"] = json!([
        {"name":"Guest","joinphrase":" feat. ","artist":{"id":OTHER,"name":"Guest"}},
        {"name":"Daft Punk","artist":{"id":ARTIST,"name":"Daft Punk"}}
    ]);
    let mut omitted = album();
    omitted["id"] = json!(OTHER);
    omitted.as_object_mut().unwrap().remove("artist-credit");
    let mut name_only = album();
    name_only["id"] = json!(RELEASE);
    name_only["artist-credit"] = json!([{"name":"Independent credited name"}]);
    let mut id_only = album();
    id_only["id"] = json!(TRACK);
    id_only["artist-credit"] = json!([{"artist":{"id":OTHER}}]);
    Mock::given(path("/ws/2/release-group"))
        .and(query_param("artist", ARTIST))
        .and(query_param("inc", "artist-credits"))
        .and(query_param("limit", "100"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "release-group-count":4,
            "release-groups":[collaboration,omitted,name_only,id_only]
        })))
        .expect(1)
        .mount(&server)
        .await;
    let result = provider(&server).artist(ARTIST).await.unwrap();
    assert!(result.albums_complete);
    assert_eq!(result.albums[0].artist_name, "Guest feat. Daft Punk");
    assert_eq!(result.albums[0].artist_id.as_deref(), Some(OTHER));
    assert_eq!(result.albums[1].artist_name, "Daft Punk");
    assert_eq!(result.albums[1].artist_id.as_deref(), Some(ARTIST));
    assert_eq!(result.albums[2].artist_name, "Independent credited name");
    assert_eq!(result.albums[2].artist_id, None);
    assert_eq!(result.albums[3].artist_name, "Daft Punk");
    assert_eq!(result.albums[3].artist_id.as_deref(), Some(ARTIST));
}

#[tokio::test]
async fn all_artist_type_omits_remote_filter_and_empty_later_pages_remain_honest() {
    let server = MockServer::start().await;
    Mock::given(path("/ws/2/release-group"))
        .and(query_param("artist", ARTIST))
        .and(query_param("offset", "12475"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "release-group-count":0,"release-group-offset":12475,"release-groups":[]
        })))
        .expect(1)
        .mount(&server)
        .await;
    let result = provider(&server)
        .artist_albums(ARTIST, 500, Some(MusicAlbumType::All))
        .await
        .unwrap();
    assert_eq!(result.page, 500);
    assert_eq!(result.pages, 1);
    assert_eq!(result.total, 0);
    assert!(result.albums.is_empty());
    let requests = server.received_requests().await.unwrap();
    assert!(!requests[0].url.query_pairs().any(|(key, _)| key == "type"));
}

#[tokio::test]
async fn malformed_catalog_commands_fail_without_network_or_vault_access() {
    let root = tempfile::tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = Engine::with_vault(root.path(), Arc::new(NoVault)).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.musicbrainz_url = format!("{}/ws/2", server.uri());
    engine.save_settings(settings).unwrap();
    for command in [
        CommandRequest::MusicAlbumEdition {
            id: ALBUM.into(),
            release_id: "../bad".into(),
        },
        CommandRequest::MusicAlbumEdition {
            id: "bad".into(),
            release_id: RELEASE.into(),
        },
        CommandRequest::MusicAlbumReleases {
            id: "bad".into(),
            page: 1,
        },
        CommandRequest::MusicArtistAlbums {
            id: "bad".into(),
            page: 1,
            album_type: None,
        },
    ] {
        assert_eq!(engine.execute(command).await.unwrap_err().code, "music_id");
    }
    for page in [0, 501] {
        for command in [
            CommandRequest::MusicAlbumReleases {
                id: ALBUM.into(),
                page,
            },
            CommandRequest::MusicArtistAlbums {
                id: ARTIST.into(),
                page,
                album_type: None,
            },
        ] {
            assert_eq!(
                engine.execute(command).await.unwrap_err().code,
                "music_query"
            );
        }
    }
    for invalid in ["Album", "studio", "../live", "", "live&limit=999"] {
        assert!(serde_json::from_value::<CommandRequest>(json!({
            "type":"music_artist_albums","args":{"id":ARTIST,"page":1,"album_type":invalid}
        }))
        .is_err());
    }
    for valid in [
        "all",
        "album",
        "single",
        "ep",
        "broadcast",
        "other",
        "compilation",
        "soundtrack",
        "live",
        "remix",
    ] {
        assert!(serde_json::from_value::<CommandRequest>(json!({
            "type":"music_artist_albums","args":{"id":ARTIST,"page":1,"album_type":valid}
        }))
        .is_ok());
    }
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn artist_subscription_batch_creates_exact_edition_subscriptions_and_reports_partial_failures(
) {
    let server = MockServer::start().await;
    let root = tempfile::tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(NoVault)).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.musicbrainz_url = format!("{}/ws/2", server.uri());
    engine.save_settings(settings).unwrap();

    Mock::given(method("GET"))
        .and(path(format!("/ws/2/artist/{ARTIST}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": ARTIST, "name": "Daft Punk"
        })))
        .expect(2)
        .mount(&server)
        .await;
    let mut preferred = album();
    preferred["releases"] = json!([{"id":RELEASE,"date":"2001"}]);
    Mock::given(method("GET"))
        .and(path("/ws/2/release-group"))
        .and(query_param("artist", ARTIST))
        .and(query_param("limit", "100"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "release-group-count": 1,
            "release-groups": [preferred.clone()]
        })))
        .expect(0)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/ws/2/release-group/{ALBUM}")))
        .and(query_param("inc", "artist-credits+releases"))
        .respond_with(ResponseTemplate::new(200).set_body_json(preferred))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/ws/2/release/{RELEASE}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(release()))
        .expect(1)
        .mount(&server)
        .await;

    let response = engine
        .execute(CommandRequest::SaveMusicArtistSubscriptions {
            request: moviepilot_core::music::MusicArtistSubscriptionRequest {
                artist_id: ARTIST.into(),
                album_ids: vec![ALBUM.into(), ALBUM.to_uppercase(), OTHER.into()],
                config: MusicSubscriptionConfig {
                    required: "Keep FLAC".into(),
                    ..Default::default()
                },
            },
        })
        .await
        .unwrap();
    let result: MusicArtistSubscriptionResult = serde_json::from_value(response).unwrap();
    assert_eq!(result.artist.id, ARTIST);
    assert_eq!(result.created.len(), 1);
    assert!(result.existing.is_empty());
    assert_eq!(result.created[0].target.album.id, ALBUM);
    assert_eq!(result.created[0].target.release.id, RELEASE);
    assert_eq!(result.failures.len(), 1);
    assert_eq!(result.failures[0].album_id, OTHER);
    assert_eq!(result.failures[0].error_code, "service_response");

    let subscriptions = engine.music_subscriptions().unwrap();
    assert_eq!(subscriptions.len(), 1);
    assert_eq!(subscriptions[0].target.release.id, RELEASE);
    let original = serde_json::to_value(&subscriptions[0]).unwrap();
    drop(engine);
    let engine = Engine::with_vault(root.path(), Arc::new(NoVault)).unwrap();
    let result = engine
        .save_music_artist_subscriptions(moviepilot_core::music::MusicArtistSubscriptionRequest {
            artist_id: ARTIST.into(),
            album_ids: vec![ALBUM.into()],
            config: MusicSubscriptionConfig {
                enabled: true,
                required: "REPLACED".into(),
                ..Default::default()
            },
        })
        .await
        .unwrap();
    assert!(result.created.is_empty());
    assert!(result.failures.is_empty());
    assert_eq!(result.existing.len(), 1);
    assert_eq!(serde_json::to_value(&result.existing[0]).unwrap(), original);
    assert_eq!(
        serde_json::to_value(&engine.music_subscriptions().unwrap()[0]).unwrap(),
        original
    );
}

#[tokio::test]
async fn artist_batch_requires_artist_credit_and_accepts_collaborations() {
    let root = tempfile::tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = Engine::with_vault(root.path(), Arc::new(NoVault)).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.musicbrainz_url = format!("{}/ws/2", server.uri());
    engine.save_settings(settings).unwrap();
    for collaboration in [false, true] {
        server.reset().await;
        Mock::given(path(format!("/ws/2/artist/{ARTIST}")))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!({"id":ARTIST,"name":"Daft Punk"})),
            )
            .mount(&server)
            .await;
        let mut group = album();
        group["artist-credit"] = json!([{"name":"Guest","artist":{"id":OTHER,"name":"Guest"}}]);
        group["releases"] = json!([{"id":RELEASE}]);
        let mut edition = release();
        edition["artist-credit"] = if collaboration {
            json!([{"name":"Guest","joinphrase":" feat. ","artist":{"id":OTHER,"name":"Guest"}},
                {"name":"Daft Punk","artist":{"id":ARTIST,"name":"Daft Punk"}}])
        } else {
            group["artist-credit"].clone()
        };
        Mock::given(path(format!("/ws/2/release-group/{ALBUM}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(group))
            .mount(&server)
            .await;
        Mock::given(path(format!("/ws/2/release/{RELEASE}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(edition))
            .mount(&server)
            .await;
        let result = engine
            .save_music_artist_subscriptions(
                moviepilot_core::music::MusicArtistSubscriptionRequest {
                    artist_id: ARTIST.into(),
                    album_ids: vec![ALBUM.into()],
                    config: Default::default(),
                },
            )
            .await
            .unwrap();
        if collaboration {
            assert_eq!(result.created.len(), 1);
            assert!(result.failures.is_empty());
        } else {
            assert!(result.created.is_empty());
            assert_eq!(result.failures[0].error_code, "music_artist_album_mismatch");
            assert!(engine.music_subscriptions().unwrap().is_empty());
        }
    }
}

#[tokio::test]
async fn invalid_artist_batches_fail_before_network_and_publish_no_subscriptions() {
    let root = tempfile::tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = Engine::with_vault(root.path(), Arc::new(NoVault)).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.musicbrainz_url = format!("{}/ws/2", server.uri());
    engine.save_settings(settings).unwrap();
    for (artist_id, album_ids, config, code) in [
        (
            "invalid",
            vec![ALBUM.into()],
            MusicSubscriptionConfig::default(),
            "music_id",
        ),
        (ARTIST, vec![], Default::default(), "music_artist_batch"),
        (
            ARTIST,
            vec![ALBUM.into(); 51],
            Default::default(),
            "music_artist_batch",
        ),
        (
            ARTIST,
            vec!["invalid".into()],
            Default::default(),
            "music_id",
        ),
        (
            ARTIST,
            vec![ALBUM.into()],
            MusicSubscriptionConfig {
                interval_minutes: Some(1),
                ..Default::default()
            },
            "music_subscription_policy",
        ),
    ] {
        let error = engine
            .save_music_artist_subscriptions(
                moviepilot_core::music::MusicArtistSubscriptionRequest {
                    artist_id: artist_id.into(),
                    album_ids,
                    config,
                },
            )
            .await
            .unwrap_err();
        assert_eq!(error.code, code);
    }
    assert!(server.received_requests().await.unwrap().is_empty());
    assert!(engine.music_subscriptions().unwrap().is_empty());
}

#[tokio::test]
async fn concurrent_artist_batches_keep_the_first_subscription_configuration() {
    let root = tempfile::tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = Engine::with_vault(root.path(), Arc::new(NoVault)).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.musicbrainz_url = format!("{}/ws/2", server.uri());
    engine.save_settings(settings).unwrap();
    Mock::given(path(format!("/ws/2/artist/{ARTIST}")))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"id":ARTIST,"name":"Daft Punk"})),
        )
        .expect(2)
        .mount(&server)
        .await;
    let mut group = album();
    group["releases"] = json!([{"id":RELEASE}]);
    Mock::given(path(format!("/ws/2/release-group/{ALBUM}")))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(group)
                .set_delay(std::time::Duration::from_millis(100)),
        )
        .expect(2)
        .mount(&server)
        .await;
    Mock::given(path(format!("/ws/2/release/{RELEASE}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(release()))
        .expect(2)
        .mount(&server)
        .await;
    let request = |required: &str| moviepilot_core::music::MusicArtistSubscriptionRequest {
        artist_id: ARTIST.into(),
        album_ids: vec![ALBUM.into()],
        config: MusicSubscriptionConfig {
            required: required.into(),
            ..Default::default()
        },
    };
    let (first, second) = tokio::join!(
        engine.save_music_artist_subscriptions(request("First")),
        engine.save_music_artist_subscriptions(request("Second")),
    );
    let first = first.unwrap();
    let second = second.unwrap();
    assert_eq!(first.created.len() + second.created.len(), 1);
    assert_eq!(first.existing.len() + second.existing.len(), 1);
    assert!(first.failures.is_empty() && second.failures.is_empty());
    let saved = engine.music_subscriptions().unwrap();
    assert_eq!(saved.len(), 1);
    let created = first.created.first().or(second.created.first()).unwrap();
    let existing = first.existing.first().or(second.existing.first()).unwrap();
    assert_eq!(
        serde_json::to_value(&saved[0]).unwrap(),
        serde_json::to_value(created).unwrap()
    );
    assert_eq!(
        serde_json::to_value(existing).unwrap(),
        serde_json::to_value(created).unwrap()
    );
}
