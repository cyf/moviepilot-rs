use moviepilot_core::{
    commands::CommandRequest,
    models::Settings,
    music::{MusicExploreEntity, MusicExploreMode, MusicExploreRequest},
    Engine,
};
use serde_json::json;
use wiremock::{
    matchers::{method, path, query_param},
    Mock, MockServer, ResponseTemplate,
};

struct Fixture {
    _root: tempfile::TempDir,
    engine: std::sync::Arc<Engine>,
}

async fn fixture(server: &MockServer) -> Fixture {
    let root = tempfile::tempdir().unwrap();
    let engine = Engine::open(root.path()).unwrap();
    let mut settings = Settings::initial();
    settings.listenbrainz_url = format!("{}/1", server.uri());
    engine
        .execute(CommandRequest::SaveSettings { settings })
        .await
        .unwrap();
    Fixture {
        _root: root,
        engine,
    }
}

#[tokio::test]
async fn chart_maps_album_rows_filters_min_listens_and_sorts_listen_count() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/1/stats/sitewide/release-groups"))
        .and(query_param("range", "this_week"))
        .and(query_param("offset", "0"))
        .and(query_param("count", "30"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "payload": {
                "release_groups": [
                    {
                        "release_group_mbid": "11111111-1111-4111-8111-111111111111",
                        "release_group_name": "Below Minimum",
                        "artist_name": "A",
                        "artist_mbids": ["22222222-2222-4222-8222-222222222222"],
                        "listen_count": 2
                    },
                    {
                        "release_group_mbid": "33333333-3333-4333-8333-333333333333",
                        "release_group_name": "Covered Low",
                        "artist_name": "B",
                        "artist_mbids": ["44444444-4444-4444-8444-444444444444"],
                        "caa_release_mbid": "55555555-5555-4555-8555-555555555555",
                        "listen_count": 10
                    },
                    {
                        "release_group_mbid": "66666666-6666-4666-8666-666666666666",
                        "release_group_name": "Covered High",
                        "artist_name": "C",
                        "artist_mbids": ["77777777-7777-4777-8777-777777777777"],
                        "caa_release_mbid": "88888888-8888-4888-8888-888888888888",
                        "listen_count": 90
                    }
                ]
            }
        })))
        .mount(&server)
        .await;

    let fixture = fixture(&server).await;
    let page = fixture
        .engine
        .music_explore(MusicExploreRequest {
            mode: MusicExploreMode::Chart,
            entity: MusicExploreEntity::Album,
            range_name: "this_week".into(),
            sort_by: "listen_count.asc".into(),
            with_cover: false,
            min_listen_count: 5,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(page.albums.len(), 2);
    assert_eq!(page.items[0].title, "Covered Low");
    assert_eq!(page.items[1].title, "Covered High");
    assert!(page.items[0]
        .cover
        .as_deref()
        .unwrap()
        .contains("55555555-5555-4555-8555-555555555555"));
}

#[tokio::test]
async fn recording_chart_uses_sitewide_recordings_and_page_offset() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/1/stats/sitewide/recordings"))
        .and(query_param("range", "this_month"))
        .and(query_param("offset", "30"))
        .and(query_param("count", "30"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "payload": {
                "recordings": [{
                    "recording_mbid": "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
                    "track_name": "Fixture Track",
                    "artist_name": "Fixture Artist",
                    "artist_mbids": ["bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb"],
                    "release_name": "Fixture Album",
                    "listen_count": 12
                }]
            }
        })))
        .mount(&server)
        .await;

    let fixture = fixture(&server).await;
    let page = fixture
        .engine
        .music_explore(MusicExploreRequest {
            mode: MusicExploreMode::Chart,
            entity: MusicExploreEntity::Recording,
            page: 2,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(page.recordings.len(), 1);
    assert_eq!(page.items[0].title, "Fixture Track");
    assert_eq!(page.items[0].listen_count, Some(12));
}

#[tokio::test]
async fn empty_stats_204_returns_an_empty_page() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/1/stats/sitewide/release-groups"))
        .respond_with(ResponseTemplate::new(204))
        .mount(&server)
        .await;
    let fixture = fixture(&server).await;
    let page = fixture
        .engine
        .music_explore(MusicExploreRequest::default())
        .await
        .unwrap();
    assert!(page.items.is_empty());
    assert!(page.albums.is_empty());
}

#[tokio::test]
async fn fresh_releases_slice_a_full_window_locally() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/1/explore/fresh-releases/"))
        .and(query_param("days", "7"))
        .and(query_param("sort", "release_date"))
        .and(query_param("past", "true"))
        .and(query_param("future", "false"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "payload": {
                "releases": (0..5).map(|i| json!({
                    "release_group_mbid": format!("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaa{i}"),
                    "release_name": format!("Fresh {i}"),
                    "artist_credit_name": "Fresh Artist",
                    "artist_mbids": ["bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb"],
                    "release_date": format!("2026-01-0{}", i + 1),
                    "caa_release_mbid": format!("cccccccc-cccc-4ccc-8ccc-ccccccccccc{i}")
                })).collect::<Vec<_>>()
            }
        })))
        .mount(&server)
        .await;

    let fixture = fixture(&server).await;
    let page = fixture
        .engine
        .music_explore(MusicExploreRequest {
            mode: MusicExploreMode::Fresh,
            days: 7,
            past: true,
            future: false,
            count: 2,
            page: 2,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(page.total, Some(5));
    assert_eq!(page.pages, 3);
    assert_eq!(page.albums.len(), 2);
    assert_eq!(page.albums[0].title, "Fresh 2");
}
