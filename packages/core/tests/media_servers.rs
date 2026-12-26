use base64::Engine as _;
use moviepilot_core::commands::CommandRequest;
use moviepilot_core::media_server::connections::{MediaServerConfig, MediaServerInstance};
use moviepilot_core::{models::*, vault::Vault, Engine, Result};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tempfile::tempdir;
use wiremock::{
    matchers::{body_json, header, method, path, query_param},
    Mock, MockServer, ResponseTemplate,
};

fn named(
    engine: &Engine,
    server: &MockServer,
    name: &str,
    libraries: &[&str],
    interval: u32,
) -> MediaServerInstance {
    engine
        .save_media_server_connection(
            MediaServerConfig {
                id: String::new(),
                revision: String::new(),
                name: name.into(),
                kind: "jellyfin".into(),
                url: server.uri(),
                enabled: true,
                sync_enabled: true,
                sync_interval_minutes: interval,
                sync_libraries: libraries.iter().map(|v| (*v).into()).collect(),
                scan_paths: None,
            },
            Some("private-api-token".into()),
        )
        .unwrap()
}

#[tokio::test]
async fn selected_library_refresh_validates_catalog_and_only_writes_to_the_selected_library() {
    for (kind, catalog, auth, library_catalog, verb, refresh, other_refresh) in [
        (
            "jellyfin",
            "/Library/VirtualFolders",
            "X-Emby-Token",
            json!([
                {"ItemId":"1","Name":"Films","CollectionType":"movies","Locations":[]},
                {"ItemId":"2","Name":"TV","CollectionType":"tvshows","Locations":[]}
            ]),
            "POST",
            "/Items/2/Refresh",
            "/Library/Refresh",
        ),
        (
            "emby",
            "/emby/Library/VirtualFolders",
            "X-Emby-Token",
            json!([
                {"ItemId":"1","Name":"Films","CollectionType":"movies","Locations":[]},
                {"ItemId":"2","Name":"TV","CollectionType":"tvshows","Locations":[]}
            ]),
            "POST",
            "/emby/Items/2/Refresh",
            "/emby/Library/Refresh",
        ),
        (
            "plex",
            "/library/sections",
            "X-Plex-Token",
            json!({"MediaContainer":{"Directory":[
                {"key":"1","title":"Films","type":"movie"},
                {"key":"2","title":"TV","type":"show"}
            ]}}),
            "GET",
            "/library/sections/2/refresh",
            "/library/sections/1/refresh",
        ),
    ] {
        let server = MockServer::start().await;
        let root = tempdir().unwrap();
        let engine = engine(root.path(), &server, kind);
        if kind == "emby" {
            let mut settings = engine.settings().unwrap();
            settings.media_server_url = format!("{}/emby", server.uri());
            engine.save_settings(settings).unwrap();
        }
        let execute = |id: &str| {
            engine.execute(CommandRequest::RefreshServerLibraryOn {
                server_id: "legacy".into(),
                library_id: Some(id.into()),
            })
        };
        assert_eq!(execute("../2").await.unwrap_err().code, "server_validation");
        assert!(server.received_requests().await.unwrap().is_empty());
        Mock::given(method("GET"))
            .and(path(catalog))
            .and(header(auth, "private-api-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(library_catalog))
            .expect(3)
            .mount(&server)
            .await;
        Mock::given(method(verb))
            .and(path(other_refresh))
            .respond_with(ResponseTemplate::new(204))
            .expect(0)
            .mount(&server)
            .await;
        for status in [204, 503] {
            let mut write = Mock::given(method(verb))
                .and(path(refresh))
                .and(header(auth, "private-api-token"));
            if verb == "POST" {
                write = write.and(query_param("Recursive", "true"));
            }
            let _write = write
                .respond_with(ResponseTemplate::new(status))
                .expect(1)
                .mount_as_scoped(&server)
                .await;
            let result = execute("2").await;
            assert_eq!(result.is_ok(), status == 204, "{kind}: {result:?}");
        }
        assert_eq!(execute("3").await.unwrap_err().code, "server_validation");
        assert_eq!(server.received_requests().await.unwrap().len(), 5);
    }
}

#[tokio::test]
async fn ugreen_media_service_keeps_its_session_token_off_playback_links() {
    let server = MockServer::start().await;
    let root = tempdir().unwrap();
    let engine = engine(root.path(), &server, "ugreen");
    let password = uuid::Uuid::new_v4().simple().to_string();
    let credentials = json!({"username":"fixture","password":password}).to_string();
    engine.set_secret("media_server_key", &credentials).unwrap();
    Mock::given(method("POST"))
        .and(path("/emby/Users/AuthenticateByName"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(
                json!({"AccessToken":"private-session","UserId":"42","ServerId":"nas"}),
            ),
        )
        .mount(&server)
        .await;
    for (route, response) in [
        ("/emby/Users/42", json!({"Id":42})),
        (
            "/emby/Users/42/Views",
            json!({"Items":[{"Id":"films","Name":"Films","CollectionType":"movies"}]}),
        ),
    ] {
        Mock::given(method("GET"))
            .and(path(route))
            .and(query_param("api_key", "private-session"))
            .respond_with(ResponseTemplate::new(200).set_body_json(response))
            .expect(1)
            .mount(&server)
            .await;
    }
    let film = json!({"Id":"film","Type":"Movie","Name":"Fixture","ProviderIds":{"Tmdb":"456"}});
    for (query, value) in [("ParentId", "films"), ("Ids", "film")] {
        Mock::given(method("GET"))
            .and(path("/emby/Users/42/Items"))
            .and(query_param(query, value))
            .and(query_param("api_key", "private-session"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"TotalRecordCount":1,"Items":[film]})),
            )
            .expect(1)
            .mount(&server)
            .await;
    }
    engine.test_media_server_connection("legacy").await.unwrap();
    assert_eq!(sync_named(&engine, "legacy").await.state, "completed");
    assert_eq!(browse_named(&engine, "legacy").items[0].tmdb_id, Some(456));
    let link = engine
        .server_media_playback_link(ServerMediaPlaybackRequest {
            server_id: Some("legacy".into()),
            item_id: "film".into(),
        })
        .await
        .unwrap();
    assert_eq!(
        link.url,
        format!(
            "{}/web/index.html#!/item?id=film&context=home&serverId=nas",
            server.uri()
        )
    );
    assert_eq!(
        engine
            .refresh_server_library_on("legacy")
            .await
            .unwrap_err()
            .code,
        "server_refresh_unsupported"
    );
}

#[tokio::test]
async fn zspace_uses_account_views_and_inherits_show_identity() {
    let server = MockServer::start().await;
    let root = tempdir().unwrap();
    let engine = engine(root.path(), &server, "zspace");
    let password = uuid::Uuid::new_v4().simple().to_string();
    let credentials = json!({"username":"fixture","password":password.clone()}).to_string();
    engine.set_secret("media_server_key", &credentials).unwrap();
    Mock::given(method("POST"))
        .and(path("/emby/Users/AuthenticateByName"))
        .and(body_json(json!({"Username":"fixture","Pw":password})))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"AccessToken":"private-session","User":{"Id":42}})),
        )
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/emby/Users/42/Views"))
        .and(header("X-Emby-Token", "private-session"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"Items":[{"Id":9,"Name":"TV","CollectionType":"tvshows"}]})),
        )
        .expect(1)
        .mount(&server)
        .await;
    for (kind, item) in [
        (
            "Series",
            json!({"Id":20,"Type":"Series","Name":"Show","ProviderIds":{"Tmdb":"456"}}),
        ),
        (
            "Episode",
            json!({"Id":21,"Type":"Episode","Name":"Episode","SeriesId":20,"ParentIndexNumber":1,"IndexNumber":2}),
        ),
    ] {
        Mock::given(method("GET"))
            .and(path("/emby/Users/42/Items"))
            .and(header("X-Emby-Token", "private-session"))
            .and(query_param("ParentId", "9"))
            .and(query_param("IncludeItemTypes", kind))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"TotalRecordCount":1,"Items":[item]})),
            )
            .expect(1)
            .mount(&server)
            .await;
    }
    Mock::given(method("POST"))
        .and(path("/emby/Library/Refresh"))
        .and(header("X-Emby-Token", "private-session"))
        .respond_with(ResponseTemplate::new(404))
        .expect(1)
        .mount(&server)
        .await;
    assert_eq!(sync_named(&engine, "legacy").await.state, "completed");
    let page = engine
        .server_library_items(ServerBrowseRequest {
            series_id: Some("20".into()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(page.items[0].id, "21");
    assert_eq!(page.items[0].tmdb_id, Some(456));
    Mock::given(path("/emby/Users"))
        .and(header("X-Emby-Token", "private-session"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            {"Id":42,"Name":"fixture"},{"Id":43,"Name":"viewer"}
        ])))
        .expect(3)
        .mount(&server)
        .await;
    let row = |id| json!({"Id":id,"Type":"Movie","Name":"Film","UserData":{"PlayedPercentage":25}});
    for (route, id) in [
        ("/emby/Users/43/Items/Resume", 21),
        ("/emby/Users/43/Items", 22),
        ("/emby/Users/42/Items/Resume", 23),
    ] {
        Mock::given(path(route))
            .and(header("X-Emby-Token", "private-session"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"Items":[row(id)]})))
            .expect(1)
            .mount(&server)
            .await;
    }
    Mock::given(path("/emby/System/Info"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"Id":"zspace-id"})))
        .expect(3)
        .mount(&server)
        .await;
    for (username, latest, id, percent) in [
        ("viewer", false, "21", Some(25.0)),
        ("viewer", true, "22", None),
        ("unknown", false, "23", Some(25.0)),
    ] {
        let items = engine
            .server_playback_for_user(
                ServerPlaybackRequest {
                    server_id: None,
                    limit: 10,
                },
                username,
                latest,
            )
            .await
            .unwrap();
        assert_eq!(items[0].id, id);
        assert_eq!(items[0].percent, percent);
        assert_eq!(
            items[0].url,
            format!(
                "{}/web/index.html#!/item?id={id}&context=home&serverId=zspace-id",
                server.uri()
            )
        );
    }
    assert_eq!(
        engine
            .refresh_server_library_on("legacy")
            .await
            .unwrap_err()
            .code,
        "server_refresh_unsupported"
    );
}

#[tokio::test]
async fn vyo_sync_preserves_episode_identity_and_queues_refresh() {
    let server = MockServer::start().await;
    let root = tempdir().unwrap();
    let engine = engine(root.path(), &server, "vyo");
    let base = "/api/v1/media-library";
    Mock::given(method("GET"))
        .and(path(format!("{base}/libraries")))
        .and(header("X-API-Key", "private-api-token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"success":true,"data":{"items":[{"id":"shows","name":"Shows","library_type":"tvshows","root_paths":["/shows"]}]}})))
        .expect(3)
        .mount(&server).await;
    let show = json!({"id":"show-1","kind":"Series","title":"Fixture Show","tmdb_id":123});
    for (kinds, parent, items) in [
        ("Movie,Series", None, vec![show.clone()]),
        ("Series", None, vec![show]),
        (
            "Season",
            Some("show-1"),
            vec![json!({"id":"season-2","kind":"Season","season":2})],
        ),
        (
            "Episode",
            Some("season-2"),
            vec![
                json!({"id":"episode-3","kind":"Episode","episode":3,"title":"Episode 3","tmdb_id":456}),
                json!({"id":"missing-4","kind":"Episode","episode":4,"is_missing":true}),
            ],
        ),
    ] {
        let mut matcher = Mock::given(method("GET"))
            .and(path(format!("{base}/items")))
            .and(header("X-API-Key", "private-api-token"))
            .and(query_param("kinds", kinds))
            .and(query_param("library_id", "shows"))
            .and(query_param("page", "1"))
            .and(query_param("page_size", "100"));
        if let Some(parent) = parent {
            matcher = matcher.and(query_param("parent_id", parent));
        }
        matcher
            .respond_with(
                ResponseTemplate::new(200).set_body_json(
                    json!({"success":true,"data":{"total":items.len(),"items":items}}),
                ),
            )
            .expect(1)
            .mount(&server)
            .await;
    }
    Mock::given(method("POST"))
        .and(path(format!("{base}/libraries/shows/scan-task")))
        .and(header("X-API-Key", "private-api-token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"success":true})))
        .expect(1)
        .mount(&server)
        .await;
    engine.test_media_server_connection("legacy").await.unwrap();
    assert_eq!(sync_named(&engine, "legacy").await.state, "completed");
    let page = browse_named(&engine, "legacy");
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].id, "show-1");
    let page = engine
        .server_library_items(ServerBrowseRequest {
            server_id: Some("legacy".into()),
            series_id: Some("show-1".into()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(page.items.len(), 1);
    let episode = page
        .items
        .iter()
        .find(|item| item.kind == "episode")
        .unwrap();
    assert_eq!(episode.id, "episode-3");
    assert_eq!(episode.series_id.as_deref(), Some("show-1"));
    assert_eq!(episode.tmdb_id, Some(123));
    assert_eq!(episode.season, Some(2));
    assert_eq!(episode.episodes, vec![3]);
    engine.refresh_server_library_on("legacy").await.unwrap();
}

#[tokio::test]
async fn trimemedia_sync_signs_login_and_expands_nested_video_inventory() {
    use md5::{Digest, Md5};
    let server = MockServer::start().await;
    let root = tempdir().unwrap();
    let engine = engine(root.path(), &server, "trimemedia");
    let password = uuid::Uuid::new_v4().simple().to_string();
    let credentials =
        json!({"username":"fixture","password":password.clone(),"access_code":"fixture-code"})
            .to_string();
    engine.set_secret("media_server_key", &credentials).unwrap();
    Mock::given(method("GET"))
        .and(path("/c/fixture-code"))
        .respond_with(
            ResponseTemplate::new(302)
                .insert_header("Set-Cookie", "access=accepted; Path=/")
                .insert_header("Location", "/v"),
        )
        .expect(1)
        .mount(&server)
        .await;
    let prefix = "/v/api/v1";
    let routes = [
        (
            "GET",
            format!("{prefix}/sys/version"),
            json!({"version":"fixture"}),
        ),
        (
            "POST",
            "/v/api/v2/user/loginByPassword".into(),
            json!({"token":"session-only"}),
        ),
        ("GET", format!("{prefix}/user/info"), json!({"is_admin":1})),
        (
            "GET",
            format!("{prefix}/mdb/list"),
            json!([{"guid":"shows","name":"TV","category":"TV","dir_list":["/shows"]}]),
        ),
        (
            "GET",
            format!("{prefix}/season/list/series-1"),
            json!([{"guid":"season-1","season_number":1}]),
        ),
        (
            "GET",
            format!("{prefix}/episode/list/season-1"),
            json!([{"guid":"episode-2","type":"Episode","title":"Episode 2","episode_number":2}]),
        ),
    ];
    for (verb, route, data) in routes {
        let mut matcher = Mock::given(method(verb)).and(path(route.as_str()));
        if route.ends_with("loginByPassword") || route.ends_with("sys/version") {
            matcher = matcher.and(header("Cookie", "access=accepted"));
        } else {
            matcher = matcher.and(header("Authorization", "session-only"));
        }
        matcher
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"code":0,"data":data})))
            .expect(1)
            .mount(&server)
            .await;
    }
    for (ancestor, rows) in [
        ("shows", json!([{"guid":"folder-1","type":"Directory"}])),
        (
            "folder-1",
            json!([{"guid":"series-1","type":"TV","title":"Show","trim_id":"tt456","air_date":"2025-01-01"}]),
        ),
    ] {
        Mock::given(method("POST"))
            .and(path(format!("{prefix}/item/list")))
            .and(header("Authorization", "session-only"))
            .and(wiremock::matchers::body_partial_json(
                json!({"ancestor_guid":ancestor,"page":1,"page_size":100}),
            ))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"code":0,"data":{"total":1,"list":rows}})),
            )
            .expect(1)
            .mount(&server)
            .await;
    }
    assert_eq!(sync_named(&engine, "legacy").await.state, "completed");
    let episode = engine
        .server_library_items(ServerBrowseRequest {
            series_id: Some("series-1".into()),
            ..Default::default()
        })
        .unwrap()
        .items
        .remove(0);
    assert_eq!(episode.id, "episode-2");
    assert_eq!(episode.episodes, vec![2]);
    assert_eq!(episode.tmdb_id, Some(456));
    let requests = server.received_requests().await.unwrap();
    let login = requests
        .iter()
        .find(|request| request.url.path().ends_with("loginByPassword"))
        .unwrap();
    let body: Value = serde_json::from_slice(&login.body).unwrap();
    assert_eq!(body["username"], "fixture");
    let expected_password =
        hex::encode(<sha2::Sha256 as sha2::Digest>::digest(password.as_bytes()));
    assert_eq!(body["password"], expected_password);
    let signature = login.headers["authx"].to_str().unwrap();
    let fields: HashMap<_, _> = signature
        .split('&')
        .filter_map(|field| field.split_once('='))
        .collect();
    let digest = hex::encode(Md5::digest(&login.body));
    let expected = Md5::digest(format!("NDzZTVxnRKP8Z0jXg1VAMonaG8akvh_{path}_{nonce}_{timestamp}_{digest}_16CCEB3D-AB42-077D-36A1-F355324E4237", path=login.url.path(), nonce=fields["nonce"], timestamp=fields["timestamp"]));
    assert_eq!(fields["sign"], hex::encode(expected));
}
async fn sync_named(engine: &Arc<Engine>, id: &str) -> Job {
    let job = engine.start_server_library_sync_on(Some(id)).unwrap();
    let job = stopped(engine, &job.id).await;
    // finish() precedes cancellation-map cleanup and permit release.
    let until = Instant::now() + Duration::from_secs(2);
    while engine.server_library_status_on(Some(id)).unwrap().syncing {
        assert!(Instant::now() < until);
        tokio::task::yield_now().await;
    }
    job
}
fn browse_named(engine: &Engine, id: &str) -> ServerMediaPage {
    engine
        .server_library_items(ServerBrowseRequest {
            server_id: Some(id.into()),
            ..Default::default()
        })
        .unwrap()
}

#[derive(Default)]
struct TestVault(Mutex<HashMap<String, String>>);
impl Vault for TestVault {
    fn get(&self, key: &str) -> Result<String> {
        Ok(self
            .0
            .lock()
            .unwrap()
            .get(key)
            .cloned()
            .unwrap_or_else(|| "private-api-token".into()))
    }
    fn set(&self, key: &str, value: &str) -> Result<()> {
        self.0.lock().unwrap().insert(key.into(), value.into());
        Ok(())
    }
}
fn engine(root: &std::path::Path, server: &MockServer, kind: &str) -> Arc<Engine> {
    let engine = Engine::with_vault(root, Arc::new(TestVault::default())).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.media_server_url = server.uri();
    settings.media_server_kind = kind.into();
    settings.media_server_sync_enabled = true;
    engine.save_settings(settings).unwrap();
    engine
}
async fn stopped(engine: &Engine, id: &str) -> Job {
    let deadline = Instant::now() + Duration::from_secs(12);
    loop {
        let job = engine.db.get::<Job>("jobs", id).unwrap().unwrap();
        if job.state != "running" {
            return job;
        }
        assert!(Instant::now() < deadline, "job did not stop");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}
async fn sync(engine: &Arc<Engine>) -> Job {
    let job = engine.start_server_library_sync().unwrap();
    stopped(engine, &job.id).await
}
fn movie(index: u32) -> Value {
    json!({"Id":format!("m{index}"),"Type":"Movie","Name":format!("Film {index:03}"),"ProductionYear":2026,"ProviderIds":{"Tmdb":(1000+index).to_string()},"Path":format!("/Media/Film.{index}.2160p.WEB-DL.mkv"),"MediaStreams":[{"Type":"Video","Width":3840,"Height":1600}]})
}
async fn jellyfin(server: &MockServer, movies: u32) {
    for kind in ["MusicAlbum", "Audio"] {
        Mock::given(method("GET"))
            .and(path("/Items"))
            .and(query_param("ParentId", "music"))
            .and(query_param("IncludeItemTypes", kind))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!({"Items":[],"TotalRecordCount":0})),
            )
            .mount(server)
            .await;
    }
    Mock::given(method("GET")).and(path("/Library/VirtualFolders")).and(header("X-Emby-Token","private-api-token")).respond_with(ResponseTemplate::new(200).set_body_json(json!([
        {"ItemId":"films","Name":"Movies","CollectionType":"movies","Locations":["/Media/Movies"]},
        {"ItemId":"shows","Name":"Television","CollectionType":"tvshows","Locations":["/Media/TV"]},
        {"ItemId":"music","Name":"Music","CollectionType":"music","Locations":[]}
    ]))).mount(server).await;
    for offset in (0..movies.max(1)).step_by(200) {
        Mock::given(method("GET")).and(path("/Items")).and(header("X-Emby-Token","private-api-token")).and(query_param("ParentId","films")).and(query_param("StartIndex",offset.to_string())).and(query_param("IncludeItemTypes","Movie")).and(query_param("CollapseBoxSetItems","false")).and(query_param("Limit","200")).respond_with(ResponseTemplate::new(200).set_body_json(json!({"Items":(offset..(offset+200).min(movies)).map(movie).collect::<Vec<_>>(),"TotalRecordCount":movies}))).mount(server).await;
    }
    Mock::given(method("GET")).and(path("/Items")).and(query_param("ParentId","shows")).and(query_param("IncludeItemTypes","Series")).respond_with(ResponseTemplate::new(200).set_body_json(json!({"Items":[{"Id":"show","Type":"Series","Name":"A Show","ProviderIds":{"Tmdb":"42"},"Path":"/Media/A.Show"}],"TotalRecordCount":1}))).mount(server).await;
    Mock::given(method("GET")).and(path("/Items")).and(query_param("ParentId","shows")).and(query_param("IncludeItemTypes","Episode")).respond_with(ResponseTemplate::new(200).set_body_json(json!({"Items":[
        {"Id":"episode","Type":"Episode","Name":"Two episodes","SeriesId":"show","ProviderIds":{"Tmdb":"99999"},"ParentIndexNumber":1,"IndexNumber":1,"IndexNumberEnd":2,"Path":"/Media/A.Show.S01E01-E02.1080p.WEB-DL.mkv","MediaStreams":[{"Type":"Video","Width":1920,"Height":800}]},
        {"Id":"orphan","Type":"Episode","Name":"Unmatched episode","SeriesId":"unknown","ProviderIds":{"Tmdb":"42"},"ParentIndexNumber":1,"IndexNumber":3,"Path":"/Media/Unknown.mkv"}
    ],"TotalRecordCount":2}))).mount(server).await;
}

#[tokio::test]
async fn media_availability_uses_revision_matched_snapshots_and_episode_scope() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = engine(root.path(), &server, "jellyfin");
    jellyfin(&server, 1).await;
    let episodes = json!([
        {"Id":"episode","Type":"Episode","Name":"Two episodes","SeriesId":"show","ProviderIds":{"Tmdb":"101"},"ParentIndexNumber":1,"IndexNumber":1,"IndexNumberEnd":2,"Path":"/Media/A.Show.S01E01-E02.mkv"},
        {"Id":"virtual-s1","Type":"Episode","Name":"Virtual episode","SeriesId":"show","ProviderIds":{"Tmdb":"103"},"ParentIndexNumber":1,"IndexNumber":3,"Path":"/Media/Virtual.S01E03.mkv","IsVirtualItem":true},
        {"Id":"virtual-s2","Type":"Episode","Name":"Virtual episode","SeriesId":"show","ParentIndexNumber":2,"IndexNumber":1,"LocationType":"Virtual"},
        {"Id":"missing-index","Type":"Episode","Name":"Unnumbered episode","SeriesId":"show","ParentIndexNumber":2,"Path":"/Media/Unnumbered.mkv"}
    ]);
    Mock::given(method("GET"))
        .and(path("/Items"))
        .and(query_param("ParentId", "shows"))
        .and(query_param("IncludeItemTypes", "Episode"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "TotalRecordCount": episodes.as_array().unwrap().len(),
            "Items": episodes
        })))
        .with_priority(1)
        .mount(&server)
        .await;
    assert_eq!(sync(&engine).await.state, "completed");

    let movie: Media = serde_json::from_value(json!({
        "provider": "tmdb", "id": 1000, "kind": "movie", "title": "Film 000",
        "original_title": "Film 001", "year": "2026", "overview": "", "poster": null,
        "backdrop": null, "rating": 8.0
    }))
    .unwrap();
    let movie_result = engine
        .server_media_availability(ServerMediaAvailabilityRequest {
            media: movie,
            season: None,
        })
        .unwrap();
    assert_eq!(movie_result.len(), 1);
    assert!(movie_result[0].current);
    assert!(movie_result[0].exists);

    let show: Media = serde_json::from_value(json!({
        "provider": "tmdb", "id": 42, "kind": "tv", "title": "A Show",
        "original_title": "A Show", "year": "2026", "overview": "", "poster": null,
        "backdrop": null, "rating": 8.0
    }))
    .unwrap();
    let show_result = engine
        .server_media_availability(ServerMediaAvailabilityRequest {
            media: show.clone(),
            season: Some(1),
        })
        .unwrap();
    assert!(show_result[0].exists);
    assert_eq!(show_result[0].episodes[0].episodes, vec![1, 2]);
    let missing_season = engine
        .server_media_availability(ServerMediaAvailabilityRequest {
            media: show.clone(),
            season: Some(2),
        })
        .unwrap();
    assert!(!missing_season[0].exists);
    assert!(missing_season[0].episodes.is_empty());
    let whole_show = engine
        .server_media_availability(ServerMediaAvailabilityRequest {
            media: show.clone(),
            season: None,
        })
        .unwrap();
    assert!(whole_show[0].exists);
    assert_eq!(whole_show[0].episodes.len(), 1);

    let mut settings = engine.settings().unwrap();
    settings.tmdb_url = server.uri();
    settings.prowlarr_url = server.uri();
    settings.qbittorrent_url = server.uri();
    settings.qbittorrent_username = "fixture".into();
    engine.save_settings(settings.clone()).unwrap();
    let group =
        json!({"id":"story-order","name":"Story order","type":5,"group_count":1,"episode_count":3});
    Mock::given(path("/tv/42/episode_groups"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id":42,"results":[group]})))
        .mount(&server)
        .await;
    let mut details = group;
    details["groups"] = json!([{
        "id":"story-season","order":2,"episodes":[
            {"id":103,"show_id":42,"season_number":1,"episode_number":3,"air_date":"2020-01-01"},
            {"id":101,"show_id":42,"season_number":1,"episode_number":1,"air_date":"2020-01-02"},
            {"id":102,"show_id":42,"season_number":1,"episode_number":2,"air_date":"2020-01-03"}
        ]
    }]);
    Mock::given(path("/tv/episode_group/story-order"))
        .respond_with(ResponseTemplate::new(200).set_body_json(details))
        .mount(&server)
        .await;
    let mut grouped = show.clone();
    grouped.episode_group = Some("story-order".into());
    let availability = engine
        .execute(CommandRequest::ServerMediaAvailability {
            request: ServerMediaAvailabilityRequest {
                media: grouped.clone(),
                season: Some(2),
            },
        })
        .await
        .unwrap();
    assert_eq!(availability[0]["exists"], true);
    assert_eq!(
        availability[0]["episodes"],
        json!([{"season":2,"episodes":[2]}])
    );
    let state = engine.mcp_state().unwrap();
    let accounts = moviepilot_core::accounts::Accounts::new(&engine.db);
    use moviepilot_core::accounts::Access;
    let password = uuid::Uuid::new_v4().simple().to_string();
    let owner = accounts.initialize("fixture-owner", &password).unwrap();
    let remote = accounts
        .issue_token(
            owner.id,
            Access::Rest {
                operations: ["compatibility_api".into()].into(),
            },
            chrono::TimeDelta::hours(1),
        )
        .unwrap();
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let address = listener.local_addr().unwrap();
    drop(listener);
    let mut config = state.config;
    config.port = address.port();
    config.enabled = true;
    assert!(engine.save_mcp_config(config).await.unwrap().running);
    let client = reqwest::Client::new();
    let query = json!({"media_id":42,"type":"tv","season":2,"episode_group":"story-order"});
    for (path, expected) in [
        ("exists_remote", json!({"2":[2]})),
        (
            "notexists",
            json!([{"season":2,"episodes":[1,3],"total_episode":3,
            "start_episode":1,"require_complete_coverage":false}]),
        ),
    ] {
        let body: Value = client
            .post(format!("http://{address}/api/v1/mediaserver/{path}"))
            .bearer_auth(&remote.token)
            .json(&query)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(body, expected);
    }
    engine
        .save_subscription(
            serde_json::from_value(json!({
            "id":"","media":show,"query":"A Show","min_seeders":0,
                "required":"","excluded":"","enabled":false,"season":1,
                "start_episode":1,"end_episode":2
            }))
            .unwrap(),
        )
        .unwrap();
    let id = engine.subscriptions().unwrap().remove(0).id;
    let files = engine
        .execute(CommandRequest::SubscriptionFiles { id })
        .await
        .unwrap();
    assert_eq!(files["episodes"].as_array().unwrap().len(), 2);
    assert_eq!(
        files["episodes"][1]["files"]["library"][0]["itemid"],
        "episode"
    );

    engine
        .save_subscription(
            serde_json::from_value(json!({
                "id":"","media":grouped,"query":"A Show","min_seeders":0,
                "required":"","excluded":"","enabled":true,"season":2,
                "start_episode":1,"end_episode":3
            }))
            .unwrap(),
        )
        .unwrap();
    let sub = engine
        .subscriptions()
        .unwrap()
        .into_iter()
        .find(|sub| sub.media.episode_group.is_some())
        .unwrap();
    let refresh = engine.start_calendar_refresh(Some(&sub.id)).unwrap();
    assert_eq!(stopped(&engine, &refresh.id).await.state, "completed");
    let before = server.received_requests().await.unwrap().len();
    let calendar = engine
        .subscription_calendar(&SubscriptionCalendarRequest {
            start: "2020-01-01".into(),
            end: "2020-01-03".into(),
            subscription_id: Some(sub.id.clone()),
            media_kind: None,
            include_paused: false,
            page: 1,
        })
        .await
        .unwrap();
    assert_eq!(server.received_requests().await.unwrap().len(), before);
    assert_eq!(calendar.items.len(), 3);
    assert_eq!(calendar.items[1].available, 1);
    assert_eq!(calendar.items[1].episodes[0].episode, 2);
    assert_eq!(calendar.items[0].available + calendar.items[2].available, 0);
    let files = engine
        .execute(CommandRequest::SubscriptionFiles { id: sub.id.clone() })
        .await
        .unwrap();
    for entry in files["episodes"].as_array().unwrap() {
        let library = entry["files"]["library"].as_array().unwrap();
        if entry["episode"] == 2 {
            assert_eq!(library[0]["itemid"], "episode");
        } else {
            assert!(library.is_empty());
        }
    }
    let releases: Vec<_> = [(2, 'a'), (3, 'b')]
        .into_iter()
        .map(|(episode, digit)| {
            let hash = digit.to_string().repeat(40);
            json!({"guid":hash,"title":format!("A.Show.S02E0{episode}.1080p.WEB-DL"),
            "indexer":"Fixture","downloadUrl":format!("magnet:?xt=urn:btih:{hash}"),
            "protocol":"torrent","seeders":10,"size":1000})
        })
        .collect();
    Mock::given(path("/api/v1/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(releases))
        .mount(&server)
        .await;
    Mock::given(path("/api/v2/auth/login"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
        .mount(&server)
        .await;
    Mock::given(path("/api/v2/torrents/add"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
        .expect(1)
        .mount(&server)
        .await;
    assert_eq!(
        engine
            .subscription_progress()
            .await
            .unwrap()
            .into_iter()
            .find(|progress| progress.subscription_id == sub.id)
            .unwrap()
            .acquired,
        1
    );
    engine.run_subscriptions(true).await.unwrap();
    let acquisitions = engine.acquisitions().unwrap();
    assert_eq!(acquisitions.len(), 1);
    assert_eq!(acquisitions[0].state, AcquisitionState::Submitted);
    assert_eq!(
        acquisitions[0].scope,
        AcquisitionScope::Episodes {
            season: 2,
            episodes: vec![3]
        }
    );

    settings.media_server_url = format!("{}/changed", server.uri());
    engine.save_settings(settings).unwrap();
    let stale = engine
        .server_media_availability(ServerMediaAvailabilityRequest {
            media: serde_json::from_value(json!({
                "provider": "tmdb", "id": 1000, "kind": "movie", "title": "Film 000",
                "original_title": "Film 001", "year": "2026", "overview": "", "poster": null,
                "backdrop": null, "rating": 8.0
            }))
            .unwrap(),
            season: None,
        })
        .unwrap();
    assert!(!stale[0].current);
    assert!(!stale[0].exists);
}

#[tokio::test]
async fn artwork_checks_snapshot_scope_and_returns_a_bounded_preview() {
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = engine(root.path(), &server, "emby");
    jellyfin(&server, 1).await;
    assert_eq!(sync(&engine).await.state, "completed");
    let execute = |library_id: &str, item_id: &str| {
        engine.execute(CommandRequest::ServerMediaArtwork {
            request: ServerMediaArtworkRequest {
                server_id: None,
                library_id: library_id.into(),
                item_id: item_id.into(),
            },
        })
    };
    let mut image = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(800, 400)
        .write_to(&mut image, image::ImageFormat::Png)
        .unwrap();
    Mock::given(method("GET"))
        .and(path("/Items/m0/Images/Primary"))
        .and(header("X-Emby-Token", "private-api-token"))
        .and(query_param("maxWidth", "720"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(image.into_inner()))
        .expect(1)
        .mount(&server)
        .await;
    assert!(execute("shows", "m0").await.unwrap().is_null());
    assert_eq!(
        execute("films", "../m0").await.unwrap_err().code,
        "server_validation"
    );
    let preview = execute("films", "m0").await.unwrap();
    assert_eq!(preview["mime"], "image/jpeg");
    assert_eq!(preview["width"], 720);
    assert_eq!(preview["height"], 360);
    assert!(
        image::load_from_memory(&STANDARD.decode(preview["data"].as_str().unwrap()).unwrap())
            .is_ok()
    );
    assert!(execute("shows", "show").await.unwrap().is_null());
    Mock::given(method("GET"))
        .and(path("/Items/episode/Images/Primary"))
        .respond_with(ResponseTemplate::new(200).set_body_string("<html>Invalid artwork</html>"))
        .mount(&server)
        .await;
    assert_eq!(
        execute("shows", "episode").await.unwrap_err().code,
        "artwork_invalid"
    );

    engine
        .set_secret("media_server_key", "different-token")
        .unwrap();
    assert!(execute("films", "m0").await.unwrap().is_null());
}

#[tokio::test]
async fn continue_watching_uses_an_enabled_emby_admin_and_selected_folders() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = engine(root.path(), &server, "emby");
    let mut config = named(&engine, &server, "Continue watching", &["films"], 30).config;
    config.kind = "emby".into();
    let connection = engine
        .save_media_server_connection(config, Some("private-api-token".into()))
        .unwrap();
    Mock::given(method("GET"))
        .and(path("/Library/VirtualFolders"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            {"ItemId":"films","Name":"Films","CollectionType":"movies","Locations":["/Media/Films"]}
        ])))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/Users"))
        .and(header("X-Emby-Token", "private-api-token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            {"Id":10,"Policy":{"IsAdministrator":true,"EnableAllFolders":true,"IsDisabled":true}},
            {"Id":42,"Policy":{"IsAdministrator":true,"EnableAllFolders":true}},
            {"Id":99,"Policy":{"IsAdministrator":true,"EnabledFolders":["films"]}}
        ])))
        .expect(2)
        .mount(&server)
        .await;
    Mock::given(method("GET")).and(path("/Users/42/Items/Resume"))
        .and(header("X-Emby-Token", "private-api-token")).and(query_param("MediaTypes", "Video"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"Items":[
            {"Id":1,"Type":"Movie","Name":"Hidden","Path":"/Media/Films Extra/file.mkv"},
            {"Id":2,"Type":"Movie","Name":"Film","Path":"/Media/Films/film.mkv","UserData":{"PlayedPercentage":43.5}}
        ]}))).expect(1).mount(&server).await;
    let items = engine
        .server_continue_watching(ServerPlaybackRequest {
            server_id: Some(connection.config.id.clone()),
            limit: 12,
        })
        .await
        .unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].id, "2");
    assert_eq!(items[0].percent, Some(43.5));
    assert!(items[0].url.ends_with("#!/details?id=2"));
    Mock::given(method("GET"))
        .and(path("/Users/42/Items/Latest"))
        .and(header("X-Emby-Token", "private-api-token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            {"Id":1,"Type":"Movie","Name":"Hidden","Path":"/Media/Films Extra/file.mkv"},
            {"Id":3,"Type":"Movie","Name":"New film","Path":"/Media/Films/new.mkv"}
        ])))
        .expect(1)
        .mount(&server)
        .await;
    let latest = engine
        .server_recently_added(ServerPlaybackRequest {
            server_id: Some(connection.config.id),
            limit: 20,
        })
        .await
        .unwrap();
    assert_eq!(latest.len(), 1);
    assert_eq!(latest[0].title, "New film");
    assert_eq!(latest[0].percent, None);
}

#[tokio::test]
async fn continue_watching_uses_plex_token_and_reports_episode_progress() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = engine(root.path(), &server, "plex");
    for (route, response) in [
        (
            "/library/sections",
            json!({"MediaContainer":{"Directory":[{"key":"3","title":"Shows","type":"show"}]}}),
        ),
        (
            "/",
            json!({"MediaContainer":{"machineIdentifier":"plex-home"}}),
        ),
    ] {
        Mock::given(method("GET"))
            .and(path(route))
            .and(header("X-Plex-Token", "private-api-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(response))
            .expect(2)
            .mount(&server)
            .await;
    }
    Mock::given(method("GET")).and(path("/hubs/continueWatching/items"))
        .and(header("X-Plex-Token", "private-api-token")).and(query_param("contentDirectoryID", "3"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"MediaContainer":{"Metadata":[
            {"ratingKey":8,"type":"episode","librarySectionID":3,"title":"Second episode","grandparentTitle":"Show","parentIndex":1,"index":2,"viewOffset":500,"duration":2000},
            {"ratingKey":9,"type":"movie","librarySectionID":4,"title":"Hidden"}
        ]}}))).expect(1).mount(&server).await;
    let items = engine
        .server_continue_watching(ServerPlaybackRequest {
            server_id: None,
            limit: 12,
        })
        .await
        .unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].percent, Some(25.0));
    assert_eq!(items[0].series_title.as_deref(), Some("Show"));
    assert_eq!(items[0].episode, Some(2));
    assert!(items[0]
        .url
        .ends_with("#!/server/plex-home/details?key=/library/metadata/8"));
    Mock::given(method("GET")).and(path("/hubs/promoted"))
        .and(header("X-Plex-Token", "private-api-token"))
        .and(query_param("excludeContinueWatching", "1"))
        .and(query_param("contentDirectoryID", "3"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"MediaContainer":{"Hub":[
            {"librarySectionID":3,"Metadata":[
                {"ratingKey":"10","type":"show","title":"Older","addedAt":100},
                {"ratingKey":"11","type":"show","title":"Newest","addedAt":200},
                {"ratingKey":"12","type":"show","title":"Unselected","librarySectionID":4,"addedAt":300}
            ]}
        ]}}))).expect(1).mount(&server).await;
    let latest = engine
        .server_recently_added(ServerPlaybackRequest {
            server_id: None,
            limit: 2,
        })
        .await
        .unwrap();
    assert_eq!(
        latest
            .iter()
            .map(|item| item.title.as_str())
            .collect::<Vec<_>>(),
        ["Newest", "Older"]
    );
}

#[tokio::test]
async fn plex_artwork_stays_on_its_configured_origin_and_sends_header_auth() {
    use moviepilot_core::providers::{MediaServerProvider, Plex};
    let server = MockServer::start().await;
    let provider = Plex {
        client: moviepilot_core::providers::client().unwrap(),
        base: server.uri(),
        key: "private-plex-token".into(),
    };
    for (id, thumb) in [
        ("1", "/library/metadata/1/thumb/124"),
        (
            "2",
            "https://elsewhere.invalid/library/metadata/2/thumb/124",
        ),
        ("3", "/library/metadata/3/thumb/%2e%2e"),
    ] {
        Mock::given(method("GET"))
            .and(path(format!("/library/metadata/{id}")))
            .and(header("X-Plex-Token", "private-plex-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "MediaContainer":{"Metadata":[{"ratingKey":id,"thumb":thumb}]}
            })))
            .expect(1)
            .mount(&server)
            .await;
    }
    Mock::given(method("GET"))
        .and(path("/library/metadata/1/thumb/124"))
        .and(header("X-Plex-Token", "private-plex-token"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(vec![1, 2, 3]))
        .expect(1)
        .mount(&server)
        .await;
    assert_eq!(provider.artwork("1").await.unwrap(), Some(vec![1, 2, 3]));
    assert_eq!(provider.artwork("2").await.unwrap(), None);
    assert_eq!(provider.artwork("3").await.unwrap(), None);
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 4);
    assert!(requests.iter().all(|request| request.url.query().is_none()));
}

#[tokio::test]
async fn playback_links_are_provider_owned_and_never_include_credentials() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = engine(root.path(), &server, "jellyfin");
    let link = engine
        .server_media_playback_link(ServerMediaPlaybackRequest {
            server_id: None,
            item_id: "movie-1".into(),
        })
        .await
        .unwrap();
    assert_eq!(link.server_kind, "jellyfin");
    assert_eq!(link.item_id, "movie-1");
    assert_eq!(
        link.url,
        format!("{}/web/index.html#!/details?id=movie-1", server.uri())
    );
    assert!(!link.url.contains("private-api-token"));
    assert_eq!(
        engine
            .server_media_playback_link(ServerMediaPlaybackRequest {
                server_id: None,
                item_id: "bad/item".into(),
            })
            .await
            .unwrap_err()
            .code,
        "server_validation"
    );
}

#[tokio::test]
async fn plex_playback_links_use_the_machine_identity_without_forwarding_the_token() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/"))
        .and(header("X-Plex-Token", "private-api-token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "MediaContainer": { "machineIdentifier": "machine-1" }
        })))
        .mount(&server)
        .await;
    let engine = engine(root.path(), &server, "plex");
    let link = engine
        .server_media_playback_link(ServerMediaPlaybackRequest {
            server_id: None,
            item_id: "42".into(),
        })
        .await
        .unwrap();
    assert_eq!(
        link.url,
        format!(
            "{}/web/index.html#!/server/machine-1/details?key=/library/metadata/42",
            server.uri()
        )
    );
    assert!(!link.url.contains("private-api-token"));
}

#[tokio::test]
async fn playback_link_rejects_a_connection_changed_during_provider_lookup() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/"))
        .and(header("X-Plex-Token", "private-api-token"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_delay(Duration::from_millis(150))
                .set_body_json(json!({
                    "MediaContainer": { "machineIdentifier": "machine-1" }
                })),
        )
        .mount(&server)
        .await;
    let replacement = MockServer::start().await;
    let engine = engine(root.path(), &server, "plex");
    let request_engine = engine.clone();
    let pending = tokio::spawn(async move {
        request_engine
            .server_media_playback_link(ServerMediaPlaybackRequest {
                server_id: None,
                item_id: "42".into(),
            })
            .await
    });
    tokio::time::sleep(Duration::from_millis(30)).await;
    let mut settings = engine.settings().unwrap();
    settings.media_server_url = replacement.uri();
    engine.save_settings(settings).unwrap();
    assert_eq!(pending.await.unwrap().unwrap_err().code, "server_changed");
}

#[tokio::test]
async fn kodi_json_rpc_sync_maps_movies_shows_and_episodes() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault::default())).unwrap();
    let password = uuid::Uuid::new_v4().simple().to_string();
    let credentials = format!("kodi-user:{password}");
    let connection = engine
        .save_media_server_connection(
            MediaServerConfig {
                id: String::new(),
                revision: String::new(),
                name: "Kodi".into(),
                kind: "kodi".into(),
                url: server.uri(),
                enabled: true,
                sync_enabled: true,
                sync_interval_minutes: 30,
                sync_libraries: vec![],
                scan_paths: None,
            },
            Some(credentials.clone()),
        )
        .unwrap();
    let auth = format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(credentials)
    );
    Mock::given(method("POST"))
        .and(path("/jsonrpc"))
        .and(header("Authorization", auth.as_str()))
        .and(body_json(
            json!({"jsonrpc":"2.0","id":"moviepilot","method":"JSONRPC.Ping","params":{}}),
        ))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"jsonrpc":"2.0","id":"moviepilot","result":"pong"})),
        )
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/jsonrpc"))
        .and(header("Authorization", auth.as_str()))
        .and(body_json(json!({"jsonrpc":"2.0","id":"moviepilot","method":"VideoLibrary.GetSources","params":{"media":"video"}})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"jsonrpc":"2.0","id":"moviepilot","result":{"sources":[{"file":"/media"}]}})))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/jsonrpc"))
        .and(header("Authorization", auth.as_str()))
        .and(body_json(json!({"jsonrpc":"2.0","id":"moviepilot","method":"VideoLibrary.GetMovies","params":{"limits":{"start":0,"end":200},"properties":["title","year","premiered","plot","file","uniqueid","streamdetails","tvshowid","tvshowtitle","season","episode"],"sort":{"method":"title","order":"ascending"}}})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"jsonrpc":"2.0","id":"moviepilot","result":{"limits":{"start":0,"end":1,"total":1},"movies":[{"movieid":1,"title":"Kodi Film","year":2026,"plot":"A film","file":"/media/Kodi.Film.1080p.mkv","uniqueid":{"tmdb":"42"},"streamdetails":{"video":[{"width":1920,"height":1080}]}}]}})))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/jsonrpc"))
        .and(header("Authorization", auth.as_str()))
        .and(body_json(json!({"jsonrpc":"2.0","id":"moviepilot","method":"VideoLibrary.GetTVShows","params":{"limits":{"start":0,"end":200},"properties":["title","year","premiered","plot","file","uniqueid","streamdetails","tvshowid","tvshowtitle","season","episode"],"sort":{"method":"title","order":"ascending"}}})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"jsonrpc":"2.0","id":"moviepilot","result":{"limits":{"start":0,"end":1,"total":1},"tvshows":[{"tvshowid":2,"title":"Kodi Show","plot":"A show","file":"/media/Kodi.Show","uniqueid":{"tmdb":"43","imdb":"tt0000043"}}]}})))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/jsonrpc"))
        .and(header("Authorization", auth.as_str()))
        .and(body_json(json!({"jsonrpc":"2.0","id":"moviepilot","method":"VideoLibrary.GetEpisodes","params":{"limits":{"start":0,"end":200},"properties":["title","year","premiered","plot","file","uniqueid","streamdetails","tvshowid","tvshowtitle","season","episode"],"sort":{"method":"title","order":"ascending"}}})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"jsonrpc":"2.0","id":"moviepilot","result":{"limits":{"start":0,"end":1,"total":1},"episodes":[{"episodeid":3,"tvshowid":2,"tvshowtitle":"Kodi Show","title":"Episode 1","season":1,"episode":1,"file":"/media/Kodi.Show.S01E01.1080p.mkv","streamdetails":{"video":[{"width":1920,"height":1080}]}}]}})))
        .mount(&server)
        .await;
    engine
        .test_media_server_connection(&connection.config.id)
        .await
        .unwrap();
    assert_eq!(
        sync_named(&engine, &connection.config.id).await.state,
        "completed"
    );
    let status = engine
        .server_library_status_on(Some(&connection.config.id))
        .unwrap();
    assert_eq!(
        (status.movies, status.shows, status.episodes, status.matched),
        (1, 1, 1, 2)
    );
    let episodes = engine
        .server_library_items(ServerBrowseRequest {
            server_id: Some(connection.config.id.clone()),
            series_id: Some("2".into()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(episodes.items[0].tmdb_id, Some(43));
    assert_eq!(episodes.items[0].imdb_id.as_deref(), Some("tt0000043"));
    assert_eq!(episodes.items[0].episodes, vec![1]);
}

#[tokio::test]
async fn navidrome_subsonic_sync_maps_music_folders_albums_and_tracks() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault::default())).unwrap();
    let password = uuid::Uuid::new_v4().simple().to_string();
    let credentials = format!("music-user:{password}");
    let connection = engine
        .save_media_server_connection(
            MediaServerConfig {
                id: String::new(),
                revision: String::new(),
                name: "Navidrome".into(),
                kind: "navidrome".into(),
                url: server.uri(),
                enabled: true,
                sync_enabled: true,
                sync_interval_minutes: 30,
                sync_libraries: vec![],
                scan_paths: None,
            },
            Some(credentials),
        )
        .unwrap();
    let common = |route: &str| {
        Mock::given(method("GET"))
            .and(path(route))
            .and(query_param("u", "music-user"))
            .and(query_param("f", "json"))
    };
    common("/rest/ping.view")
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "subsonic-response": {"status":"ok","version":"1.16.1"}
        })))
        .mount(&server)
        .await;
    common("/rest/getMusicFolders.view")
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "subsonic-response": {
                "status":"ok",
                "musicFolders":{"musicFolder":[{"id":1,"name":"Music"}]}
            }
        })))
        .mount(&server)
        .await;
    common("/rest/getAlbumList2.view")
        .and(query_param("musicFolderId", "1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "subsonic-response": {
                "status":"ok",
                "albumList2":{"album":[
                    {"id":10,"name":"Album","artist":"Artist","albumArtist":"Artist","year":2026,"songCount":1,"mbzAlbumId":"11111111-1111-1111-1111-111111111111"}
                ]}
            }
        })))
        .mount(&server)
        .await;
    common("/rest/getAlbum.view")
        .and(query_param("id", "10"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "subsonic-response": {
                "status":"ok",
                "album":{
                    "id":10,
                    "name":"Album",
                    "artist":"Artist",
                    "albumArtist":"Artist",
                    "year":2026,
                    "songCount":1,
                    "mbzAlbumId":"11111111-1111-1111-1111-111111111111",
                    "song":[{
                        "id":11,
                        "title":"Track",
                        "album":"Album",
                        "artist":"Artist",
                        "albumArtist":"Artist",
                        "albumId":10,
                        "track":1,
                        "path":"/music/Album/01 Track.flac",
                        "suffix":"flac",
                        "bitRate":900,
                        "samplingRate":96000,
                        "mbzRecordingId":"22222222-2222-2222-2222-222222222222"
                    }]
                }
            }
        })))
        .mount(&server)
        .await;
    engine
        .test_media_server_connection(&connection.config.id)
        .await
        .unwrap();
    assert_eq!(
        sync_named(&engine, &connection.config.id).await.state,
        "completed"
    );
    let status = engine
        .server_library_status_on(Some(&connection.config.id))
        .unwrap();
    assert_eq!((status.albums, status.tracks), (Some(1), Some(1)));
    let page = engine
        .server_library_items(ServerBrowseRequest {
            server_id: Some(connection.config.id.clone()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(page.items.len(), 1);
    let tracks = engine
        .server_library_items(ServerBrowseRequest {
            server_id: Some(connection.config.id.clone()),
            album_id: Some("10".into()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(tracks.items.len(), 1);
    let track = &tracks.items[0];
    assert_eq!(track.paths, vec!["/music/Album/01 Track.flac"]);
    assert_eq!(
        track
            .music
            .as_ref()
            .and_then(|music| music.recording_id.as_deref()),
        Some("22222222-2222-2222-2222-222222222222")
    );
}

#[tokio::test]
async fn jellyfin_and_emby_sync_pages_inherit_show_identity_and_survive_restart() {
    for kind in ["jellyfin", "emby"] {
        let root = tempdir().unwrap();
        let server = MockServer::start().await;
        let engine = engine(root.path(), &server, kind);
        jellyfin(&server, 201).await;
        assert_eq!(sync(&engine).await.state, "completed");
        let status = engine.server_library_status().unwrap();
        assert!(status.current);
        assert_eq!(status.libraries.len(), 3);
        assert_eq!(
            (status.movies, status.shows, status.episodes, status.matched),
            (201, 1, 2, 202)
        );
        let page = engine
            .server_library_items(ServerBrowseRequest {
                page: 5,
                ..Default::default()
            })
            .unwrap();
        assert_eq!((page.total, page.pages, page.items.len()), (202, 5, 2));
        let episodes = engine
            .server_library_items(ServerBrowseRequest {
                series_id: Some("show".into()),
                library_id: Some("shows".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(episodes.items.len(), 1);
        assert_eq!(episodes.items[0].tmdb_id, Some(42));
        assert_eq!(episodes.items[0].episodes, vec![1, 2]);
        assert_eq!(episodes.items[0].recognition.resolution, 1080);
        let orphan = engine
            .server_library_items(ServerBrowseRequest {
                series_id: Some("unknown".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(orphan.items[0].tmdb_id, None);
        let text =
            serde_json::to_string(&engine.db.list::<Value>("server_items").unwrap()).unwrap();
        assert!(!text.contains("private-api-token"));
        drop(engine);
        let engine = Engine::with_vault(root.path(), Arc::new(TestVault::default())).unwrap();
        assert!(engine.server_library_status().unwrap().current);
        assert_eq!(
            engine
                .server_library_items(ServerBrowseRequest::default())
                .unwrap()
                .total,
            202
        );
        let version = engine
            .db
            .write_once(|tx| {
                Ok(tx
                    .meta_get("schema_version")?
                    .and_then(|bytes| String::from_utf8(bytes.to_vec()).ok())
                    .and_then(|text| text.parse::<u32>().ok()))
            })
            .unwrap();
        assert_eq!(version, Some(1));
    }
}

#[tokio::test]
async fn plex_uses_header_auth_json_guids_versions_episode_parents_and_non_retried_refresh() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = engine(root.path(), &server, "plex");
    Mock::given(method("GET"))
        .and(path("/"))
        .and(header("X-Plex-Token", "private-api-token"))
        .and(header("Accept", "application/json"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"MediaContainer":{"machineIdentifier":"machine"}})),
        )
        .mount(&server)
        .await;
    engine.test_connection("media_server").await.unwrap();
    Mock::given(method("GET")).and(path("/library/sections")).and(header("X-Plex-Token","private-api-token")).respond_with(ResponseTemplate::new(200).set_body_json(json!({"MediaContainer":{"Directory":[{"key":"1","title":"Movies","type":"movie","Location":[{"path":"/movies"}]},{"key":"2","title":"TV","type":"show"}]}}))).mount(&server).await;
    let film = json!({"ratingKey":"film","type":"movie","title":"Plex Film","year":2026,"Guid":[{"id":"tmdb://42"}],"Media":[{"width":1920,"height":1080,"Part":[{"file":"/Plex.Film.1080p.Remux.mkv"}]},{"width":3840,"height":1600,"Part":[{"file":"/Plex.Film.2160p.WEB-DL.mkv"}]},{"width":7680,"height":4320,"Part":[{"file":"https://stream.invalid/film"}]}]});
    let show = json!({"ratingKey":"show","type":"show","title":"Plex Show","Guid":[{"id":"tvdb://12"},{"id":"tmdb://43"},{"id":"imdb://tt0000043"}]});
    let episode = json!({"ratingKey":"ep","type":"episode","title":"Episode 1","grandparentRatingKey":"show","parentIndex":0,"index":1,"Guid":[{"id":"tmdb://98765"}],"Media":[{"videoResolution":"1080","Part":[{"file":"/Plex.Show.S00E01.mkv"}]}]});
    for (section, kind, item) in [("1", "1", film), ("2", "2", show), ("2", "4", episode)] {
        Mock::given(method("GET"))
            .and(path(format!("/library/sections/{section}/all")))
            .and(query_param("type", kind))
            .and(query_param("includeGuids", "1"))
            .and(query_param("X-Plex-Container-Start", "0"))
            .and(query_param("X-Plex-Container-Size", "200"))
            .respond_with(ResponseTemplate::new(200).set_body_json(
                json!({"MediaContainer":{"offset":0,"totalSize":1,"size":1,"Metadata":[item]}}),
            ))
            .mount(&server)
            .await;
    }
    assert_eq!(sync(&engine).await.state, "completed");
    let roots = engine
        .server_library_items(ServerBrowseRequest::default())
        .unwrap();
    let film = roots.items.iter().find(|i| i.kind == "movie").unwrap();
    assert_eq!(film.recognition.resolution, 2160);
    assert_eq!(film.recognition.source, ReleaseSource::Webdl);
    assert_eq!(film.paths.len(), 2);
    let episode = engine
        .server_library_items(ServerBrowseRequest {
            series_id: Some("show".into()),
            ..Default::default()
        })
        .unwrap()
        .items
        .remove(0);
    assert_eq!(episode.tmdb_id, Some(43));
    assert_eq!(episode.imdb_id.as_deref(), Some("tt0000043"));
    assert_eq!(episode.season, Some(0));
    let failed_refresh = Mock::given(method("GET"))
        .and(path("/library/sections/1/refresh"))
        .and(header("X-Plex-Token", "private-api-token"))
        .respond_with(ResponseTemplate::new(503))
        .expect(1)
        .mount_as_scoped(&server)
        .await;
    assert_eq!(
        engine.refresh_library().await.unwrap_err().code,
        "service_unavailable"
    );
    drop(failed_refresh);
    for section in ["1", "2"] {
        Mock::given(method("GET"))
            .and(path(format!("/library/sections/{section}/refresh")))
            .respond_with(ResponseTemplate::new(200))
            .expect(1)
            .mount(&server)
            .await;
    }
    engine.refresh_library().await.unwrap();
    assert!(server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .all(|request| !request.url.as_str().contains("private-api-token")));
}

#[tokio::test]
async fn failed_auth_changing_paging_duplicates_and_oversized_data_preserve_the_previous_snapshot()
{
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = engine(root.path(), &server, "jellyfin");
    jellyfin(&server, 1).await;
    assert_eq!(sync(&engine).await.state, "completed");
    let previous = engine.server_library_status().unwrap().synced_at;
    for (response, code) in [
        (
            ResponseTemplate::new(401).set_body_string("private-provider-error"),
            "authentication",
        ),
        (
            ResponseTemplate::new(200)
                .set_body_json(json!({"Items":[movie(1),movie(1)],"TotalRecordCount":2})),
            "server_response",
        ),
        (
            ResponseTemplate::new(200).set_body_json(json!({"Items":[],"TotalRecordCount":1})),
            "server_response",
        ),
        (
            ResponseTemplate::new(200).set_body_string("x".repeat(6 * 1024 * 1024 + 1)),
            "server_response",
        ),
    ] {
        server.reset().await;
        Mock::given(method("GET"))
            .and(path("/Library/VirtualFolders"))
            .respond_with(ResponseTemplate::new(200).set_body_json(
                json!([{"ItemId":"films","Name":"Movies","CollectionType":"movies"}]),
            ))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/Items"))
            .respond_with(response)
            .expect(1)
            .mount(&server)
            .await;
        let job = sync(&engine).await;
        assert_eq!(job.state, "failed");
        assert!(!job.detail.contains("private-provider-error"));
        let status = engine.server_library_status().unwrap();
        assert_eq!(status.error_code.as_deref(), Some(code));
        assert_eq!(status.synced_at, previous);
        assert_eq!(
            engine
                .server_library_items(ServerBrowseRequest::default())
                .unwrap()
                .total,
            2
        );
    }
    server.reset().await;
    Mock::given(method("GET"))
        .and(path("/Library/VirtualFolders"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(
                json!([{"ItemId":"films","Name":"Movies","CollectionType":"movies"}]),
            ),
        )
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/Items"))
        .and(query_param("StartIndex", "0"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"Items":[movie(2)],"TotalRecordCount":2})),
        )
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/Items"))
        .and(query_param("StartIndex", "1"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"Items":[movie(3)],"TotalRecordCount":3})),
        )
        .mount(&server)
        .await;
    assert_eq!(sync(&engine).await.state, "failed");
    assert_eq!(engine.server_library_status().unwrap().synced_at, previous);
}

#[tokio::test]
async fn cancellation_and_connection_changes_cannot_publish_partial_or_wrong_server_results() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = engine(root.path(), &server, "jellyfin");
    jellyfin(&server, 1).await;
    assert_eq!(sync(&engine).await.state, "completed");
    let previous = engine.server_library_status().unwrap().synced_at;
    server.reset().await;
    Mock::given(method("GET"))
        .and(path("/Library/VirtualFolders"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!([]))
                .set_delay(Duration::from_secs(5)),
        )
        .mount(&server)
        .await;
    let job = engine.start_server_library_sync().unwrap();
    assert_eq!(engine.start_server_library_sync().unwrap_err().code, "busy");
    tokio::time::sleep(Duration::from_millis(40)).await;
    let started = Instant::now();
    engine.cancel_job(&job.id).unwrap();
    assert_eq!(stopped(&engine, &job.id).await.state, "cancelled");
    // Cancellation must interrupt the pending HTTP response; allow loaded CI hosts time to run.
    assert!(started.elapsed() < Duration::from_secs(2));
    assert_eq!(engine.server_library_status().unwrap().synced_at, previous);
    server.reset().await;
    Mock::given(method("GET"))
        .and(path("/Library/VirtualFolders"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .mount(&server)
        .await;
    let job = engine.start_server_library_sync().unwrap();
    engine
        .set_secret("media_server_key", "rotated-token")
        .unwrap();
    assert_eq!(stopped(&engine, &job.id).await.state, "failed");
    let status = engine.server_library_status().unwrap();
    assert!(!status.current);
    assert_eq!(status.synced_at, previous);
    assert_eq!(
        engine
            .server_library_items(ServerBrowseRequest::default())
            .unwrap()
            .total,
        2
    );
}

#[tokio::test]
async fn restart_preserves_inventory_and_marks_an_inflight_sync_interrupted() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = engine(root.path(), &server, "jellyfin");
    jellyfin(&server, 1).await;
    let mut job = sync(&engine).await;
    job.state = "running".into();
    engine.db.put("jobs", &job.id, &job).unwrap();
    drop(engine);
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault::default())).unwrap();
    let status = engine.server_library_status().unwrap();
    assert!(!status.syncing);
    assert_eq!(
        status.error_code.as_deref(),
        Some("server_sync_interrupted")
    );
    assert_eq!(status.movies, 1);
    assert_eq!(
        engine
            .db
            .get::<Job>("jobs", &job.id)
            .unwrap()
            .unwrap()
            .state,
        "interrupted"
    );
    assert_eq!(sync(&engine).await.state, "completed");
    assert!(engine.server_library_status().unwrap().error_code.is_none());
}

#[tokio::test]
async fn movie_upgrade_uses_the_best_filesystem_version_in_the_server_inventory() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = engine(root.path(), &server, "jellyfin");
    jellyfin(&server, 0).await;
    let mut film = movie(0);
    film["ProviderIds"] = json!({"Imdb":"tt0001000"});
    let mut different_film = movie(1);
    different_film["ProviderIds"]["Imdb"] = json!("tt0001000");
    film["Path"] = json!("/Media/Film.1080p.WEB-DL.mkv");
    film["MediaStreams"] = json!([{"Type":"Video","Width":1920,"Height":1080}]);
    film["MediaSources"] = json!([
        {"Path":"/Media/Film.720p.WEB-DL.mkv","MediaStreams":[{"Type":"Video","Width":1280,"Height":720}]},
        {"Path":"https://stream.invalid/film","MediaStreams":[{"Type":"Video","Width":7680,"Height":4320}]}
    ]);
    Mock::given(method("GET"))
        .and(path("/Items"))
        .and(query_param("ParentId", "films"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"Items":[film,different_film],"TotalRecordCount":2})),
        )
        .with_priority(1)
        .mount(&server)
        .await;
    assert_eq!(sync(&engine).await.state, "completed");
    let movie = engine
        .server_library_items(ServerBrowseRequest::default())
        .unwrap()
        .items
        .into_iter()
        .find(|item| item.id == "m0")
        .unwrap();
    assert_eq!(movie.recognition.resolution, 1080);
    assert_eq!(movie.paths.len(), 2);
    assert_eq!(movie.tmdb_id, None);
    assert_eq!(movie.imdb_id.as_deref(), Some("tt0001000"));

    let mut settings = engine.settings().unwrap();
    settings.prowlarr_url = server.uri();
    settings.qbittorrent_url = server.uri();
    settings.qbittorrent_username = "admin".into();
    engine.save_settings(settings).unwrap();
    let sub: Subscription = serde_json::from_value(json!({
        "id":"","media":{"id":1000,"kind":"movie","title":"Film","original_title":"Film","year":"2026","overview":"","poster":null,"backdrop":null,"rating":0,"imdb_id":"tt0001000"},
        "query":"Film","min_seeders":0,"required":"","excluded":"","enabled":true
    })).unwrap();
    assert!(
        engine
            .server_media_availability(ServerMediaAvailabilityRequest {
                media: sub.media.clone(),
                season: None,
            })
            .unwrap()[0]
            .exists
    );
    engine.save_subscription(sub).unwrap();
    engine.run_subscriptions(true).await.unwrap();
    assert!(engine.acquisitions().unwrap().is_empty());
    assert!(server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .all(|request| { request.url.path() != "/api/v1/search" }));
    let mut upgrade = engine.subscriptions().unwrap().remove(0);
    upgrade.quality.allow_upgrades = true;
    upgrade.quality.upgrade_until = 2160;
    engine.save_subscription(upgrade).unwrap();
    let releases = [1080, 2160].map(|resolution| {
        let hash = if resolution == 1080 { "a" } else { "b" }.repeat(40);
        json!({"guid":format!("film-{resolution}"),"title":format!("Film.2026.{resolution}p.WEB-DL"),"indexer":"Test","downloadUrl":format!("magnet:?xt=urn:btih:{hash}"),"protocol":"torrent","seeders":10,"size":1000})
    });
    Mock::given(method("GET"))
        .and(path("/api/v1/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(releases))
        .mount(&server)
        .await;
    for endpoint in ["/api/v2/auth/login", "/api/v2/torrents/add"] {
        Mock::given(method("POST"))
            .and(path(endpoint))
            .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
            .expect(1)
            .mount(&server)
            .await;
    }
    engine.run_subscriptions(true).await.unwrap();
    engine.run_subscriptions(true).await.unwrap();
    let acquisitions = engine.acquisitions().unwrap();
    assert_eq!(acquisitions.len(), 1);
    assert_eq!(acquisitions[0].recognition.resolution, 2160);
}

#[tokio::test]
async fn subscriptions_use_exact_remote_episode_coverage_quality_upgrades_and_freshness() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = engine(root.path(), &server, "jellyfin");
    jellyfin(&server, 1).await;
    for (kind, items) in [
        (
            "Series",
            json!([{"Id":"show","Type":"Series","Name":"A Show","ProviderIds":{"Imdb":"tt0000042"},"Path":"/Media/A.Show"}]),
        ),
        (
            "Episode",
            json!([
                {"Id":"episode","Type":"Episode","Name":"Two episodes","SeriesId":"show","ProviderIds":{"Imdb":"tt0000099"},"ParentIndexNumber":1,"IndexNumber":1,"IndexNumberEnd":2,"Path":"/Media/A.Show.S01E01-E02.1080p.WEB-DL.mkv"},
                {"Id":"orphan","Type":"Episode","Name":"Orphan","SeriesId":"unknown","ProviderIds":{"Imdb":"tt0000042"},"ParentIndexNumber":1,"IndexNumber":3,"Path":"/Media/Unknown.mkv"}
            ]),
        ),
    ] {
        Mock::given(method("GET"))
            .and(path("/Items"))
            .and(query_param("ParentId", "shows"))
            .and(query_param("IncludeItemTypes", kind))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "TotalRecordCount": items.as_array().unwrap().len(),
                "Items": items
            })))
            .with_priority(1)
            .mount(&server)
            .await;
    }
    assert_eq!(sync(&engine).await.state, "completed");
    let mut settings = engine.settings().unwrap();
    settings.prowlarr_url = server.uri();
    settings.qbittorrent_url = server.uri();
    settings.qbittorrent_username = "admin".into();
    engine.save_settings(settings).unwrap();
    let sub:Subscription=serde_json::from_value(json!({"id":"tv42","media":{"id":42,"kind":"tv","title":"A Show","original_title":"A Show","year":"2026","overview":"","poster":null,"backdrop":null,"rating":0,"imdb_id":"tt0000042"},"query":"A Show","min_seeders":0,"required":"","excluded":"","interval_minutes":60,"enabled":true,"last_run":null,"season":1,"start_episode":1,"end_episode":2,"quality":{"allow_upgrades":true,"upgrade_until":2160}})).unwrap();
    let available = engine
        .server_media_availability(ServerMediaAvailabilityRequest {
            media: sub.media.clone(),
            season: Some(1),
        })
        .unwrap();
    assert_eq!(available[0].episodes[0].episodes, vec![1, 2]);
    engine.save_subscription(sub).unwrap();
    let release = |res: u32| json!([{"guid":format!("release{res}"),"title":format!("A.Show.S01E01-E02.{res}p.WEB-DL"),"indexer":"Test","downloadUrl":format!("magnet:?xt=urn:btih:{}",if res==1080 {"a".repeat(40)} else {"b".repeat(40)}),"protocol":"torrent","seeders":10,"size":1000}]);
    let search = Mock::given(method("GET"))
        .and(path("/api/v1/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(release(1080)))
        .mount_as_scoped(&server)
        .await;
    engine.run_subscriptions(true).await.unwrap();
    assert!(engine.acquisitions().unwrap().is_empty());
    drop(search);
    Mock::given(method("GET"))
        .and(path("/api/v1/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(release(2160)))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v2/auth/login"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v2/torrents/add"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
        .expect(1)
        .mount(&server)
        .await;
    // Stale inventory blocks new acquisitions instead of treating an unknown library as empty.
    let mut snapshot: Value = engine
        .db
        .get("server_library", "snapshot")
        .unwrap()
        .unwrap();
    let saved = snapshot["status"]["synced_at"].clone();
    snapshot["status"]["synced_at"] = json!("2020-01-01T00:00:00Z");
    engine
        .db
        .put("server_library", "snapshot", &snapshot)
        .unwrap();
    engine.run_subscriptions(true).await.unwrap();
    assert!(engine.acquisitions().unwrap().is_empty());
    assert!(engine.db.list::<Job>("jobs").unwrap().iter().any(|j|matches!(&j.localized_detail,Some(LocalizedMessage::Error{code,..}) if code=="server_inventory_stale")));
    snapshot["status"]["synced_at"] = saved;
    engine
        .db
        .put("server_library", "snapshot", &snapshot)
        .unwrap();
    engine.run_subscriptions(true).await.unwrap();
    assert_eq!(engine.acquisitions().unwrap().len(), 1);
    engine.run_subscriptions(true).await.unwrap();
    assert_eq!(engine.acquisitions().unwrap().len(), 1);
}

#[test]
fn invalid_configuration_and_browse_inputs_are_rejected() {
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault::default())).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.media_server_kind = "unsupported".into();
    assert_eq!(
        engine.save_settings(settings).unwrap_err().code,
        "validation"
    );
    for request in [
        ServerBrowseRequest {
            page: 0,
            ..Default::default()
        },
        ServerBrowseRequest {
            library_id: Some("../secret".into()),
            ..Default::default()
        },
        ServerBrowseRequest {
            query: "x".repeat(201),
            ..Default::default()
        },
    ] {
        assert_eq!(
            engine.server_library_items(request).unwrap_err().code,
            "validation"
        );
    }
}

#[tokio::test]
async fn mixed_libraries_preserve_virtual_metadata_without_coverage_or_stream_credentials() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = engine(root.path(), &server, "emby");
    Mock::given(method("GET")).and(path("/Library/VirtualFolders")).respond_with(ResponseTemplate::new(200).set_body_json(json!([{"ItemId":"mixed","Name":"Mixed","CollectionType":null,"Locations":["/Media","https://stream.invalid/?token=private-stream-token"]}]))).mount(&server).await;
    let mut virtual_movie = movie(0);
    virtual_movie["IsVirtualItem"] = json!(true);
    let mut stream_movie = movie(1);
    stream_movie["Path"] = json!("https://stream.invalid/?token=private-stream-token");
    Mock::given(method("GET")).and(path("/Items")).and(query_param("IncludeItemTypes","Movie,Series")).and(query_param("IsMissing","false")).respond_with(ResponseTemplate::new(200).set_body_json(json!({"Items":[virtual_movie,stream_movie,{"Id":"show","Type":"Series","Name":"A Show","ProviderIds":{"Tmdb":"42"}}],"TotalRecordCount":3}))).mount(&server).await;
    Mock::given(method("GET"))
        .and(path("/Items"))
        .and(query_param("IncludeItemTypes", "Episode"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"Items":[],"TotalRecordCount":0})),
        )
        .mount(&server)
        .await;
    assert_eq!(sync(&engine).await.state, "completed");
    let status = engine.server_library_status().unwrap();
    assert_eq!((status.movies, status.shows, status.matched), (2, 1, 0));
    assert_eq!(status.libraries[0].locations, vec!["/Media"]);
    let page = engine
        .server_library_items(ServerBrowseRequest::default())
        .unwrap();
    assert!(page.items.iter().all(|i| i.paths.is_empty()));
    assert!(!serde_json::to_string(&page)
        .unwrap()
        .contains("private-stream-token"));
}

#[tokio::test]
async fn automatic_sync_respects_opt_in_retry_intervals_and_connection_changes() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = engine(root.path(), &server, "jellyfin");
    Mock::given(method("GET"))
        .and(path("/Library/VirtualFolders"))
        .respond_with(ResponseTemplate::new(401))
        .expect(2)
        .mount(&server)
        .await;
    engine.schedule_server_sync().unwrap();
    let first = engine.server_library_status().unwrap().job_id.unwrap();
    assert_eq!(stopped(&engine, &first).await.state, "failed");
    engine.schedule_server_sync().unwrap();
    assert_eq!(
        engine.server_library_status().unwrap().job_id.as_deref(),
        Some(first.as_str())
    );
    // Even the first failed sync observes the retry interval; a changed token starts a new connection immediately.
    engine.set_secret("media_server_key", "new-token").unwrap();
    engine.schedule_server_sync().unwrap();
    let second = engine.server_library_status().unwrap().job_id.unwrap();
    assert_ne!(first, second);
    assert_eq!(stopped(&engine, &second).await.state, "failed");
    let mut monitor: Value = engine.db.get("server_library", "monitor").unwrap().unwrap();
    monitor["attempted_at"] = json!("2020-01-01T00:00:00Z");
    engine
        .db
        .put("server_library", "monitor", &monitor)
        .unwrap();
    let mut settings = engine.settings().unwrap();
    settings.media_server_sync_enabled = false;
    engine.save_settings(settings).unwrap();
    engine.schedule_server_sync().unwrap();
    assert_eq!(
        engine.server_library_status().unwrap().job_id.as_deref(),
        Some(second.as_str())
    );
    server.reset().await;
    jellyfin(&server, 0).await;
    let mut settings = engine.settings().unwrap();
    settings.media_server_sync_enabled = true;
    engine.save_settings(settings).unwrap();
    engine
        .set_secret("media_server_key", "private-api-token")
        .unwrap();
    engine.schedule_server_sync().unwrap();
    let third = engine.server_library_status().unwrap().job_id.unwrap();
    assert_eq!(stopped(&engine, &third).await.state, "completed");
    engine.schedule_server_sync().unwrap();
    assert_eq!(
        engine.server_library_status().unwrap().job_id.as_deref(),
        Some(third.as_str())
    );
}

#[test]
fn named_server_credentials_revisions_targets_validation_and_interrupted_cleanup() {
    let root = tempdir().unwrap();
    let vault = Arc::new(TestVault::default());
    let engine = Engine::with_vault(root.path(), vault.clone()).unwrap();
    let config = MediaServerConfig {
        id: String::new(),
        revision: String::new(),
        name: " Home ".into(),
        kind: "jellyfin".into(),
        url: "http://127.0.0.1:8096".into(),
        enabled: true,
        sync_enabled: false,
        sync_interval_minutes: 30,
        sync_libraries: vec!["all".into(), "films".into()],
        scan_paths: None,
    };
    let saved = engine
        .save_media_server_connection(config.clone(), Some("secret-one".into()))
        .unwrap();
    assert_eq!(saved.config.name, "Home");
    assert!(saved.config.sync_libraries.is_empty());
    let mut duplicate = config.clone();
    duplicate.name = "home".into();
    assert_eq!(
        engine
            .save_media_server_connection(duplicate, Some("never-written".into()))
            .unwrap_err()
            .code,
        "server_name"
    );
    assert!(!vault
        .0
        .lock()
        .unwrap()
        .values()
        .any(|v| v == "never-written"));
    let mut changed = saved.config.clone();
    changed.url = "http://127.0.0.1:8097".into();
    assert_eq!(
        engine
            .save_media_server_connection(changed.clone(), None)
            .unwrap_err()
            .code,
        "server_credential_target"
    );
    let updated = engine
        .save_media_server_connection(changed, Some("secret-two".into()))
        .unwrap();
    assert_eq!(
        engine
            .save_media_server_connection(saved.config.clone(), None)
            .unwrap_err()
            .code,
        "server_changed"
    );
    assert_eq!(
        engine
            .delete_media_server_connection(&saved.config.id, &saved.config.revision)
            .unwrap_err()
            .code,
        "server_changed"
    );
    let encoded =
        serde_json::to_string(&engine.db.list::<Value>("media_server_connections").unwrap())
            .unwrap();
    assert!(!encoded.contains("secret-one") && !encoded.contains("secret-two"));
    assert!(!vault.0.lock().unwrap().values().any(|v| v == "secret-one"));
    for invalid in [
        MediaServerConfig {
            name: String::new(),
            ..config.clone()
        },
        MediaServerConfig {
            kind: "unknown".into(),
            ..config.clone()
        },
        MediaServerConfig {
            sync_interval_minutes: 0,
            ..config.clone()
        },
        MediaServerConfig {
            sync_interval_minutes: 10081,
            ..config.clone()
        },
        MediaServerConfig {
            sync_libraries: vec!["../bad".into()],
            scan_paths: None,
            ..config.clone()
        },
    ] {
        assert_eq!(
            engine
                .save_media_server_connection(invalid, None)
                .unwrap_err()
                .code,
            "server_validation"
        );
    }
    // A credential written before an interrupted/failed config commit is retired on engine startup.
    let orphan = format!(
        "server_credential:{}:{}",
        uuid::Uuid::new_v4(),
        uuid::Uuid::new_v4()
    );
    engine
        .db
        .put("server_credentials", &orphan, &orphan)
        .unwrap();
    vault.set(&orphan, "orphan-secret").unwrap();
    drop(engine);
    let engine = Engine::with_vault(root.path(), vault.clone()).unwrap();
    assert_eq!(vault.get(&orphan).unwrap(), "");
    assert_eq!(
        engine.media_server_connections().unwrap()[0]
            .config
            .revision,
        updated.config.revision
    );
    engine
        .delete_media_server_connection(&updated.config.id, &updated.config.revision)
        .unwrap();
    assert!(engine.media_server_connections().unwrap().is_empty());
    assert!(!vault.0.lock().unwrap().values().any(|v| v == "secret-two"));
}

#[tokio::test]
async fn same_item_ids_are_isolated_across_legacy_and_named_servers_and_restart() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = engine(root.path(), &server, "jellyfin");
    jellyfin(&server, 2).await;
    let a = named(&engine, &server, "Movies", &["films"], 30).config;
    let b = named(&engine, &server, "Television", &["shows"], 30).config;
    assert_eq!(sync(&engine).await.state, "completed");
    assert_eq!(sync_named(&engine, &a.id).await.state, "completed");
    assert_eq!(sync_named(&engine, &b.id).await.state, "completed");
    assert_eq!(
        engine
            .server_library_items(ServerBrowseRequest::default())
            .unwrap()
            .total,
        3
    );
    assert_eq!(browse_named(&engine, &a.id).total, 2);
    assert_eq!(browse_named(&engine, &b.id).total, 1);
    assert_eq!(
        engine
            .server_library_status_on(Some(&a.id))
            .unwrap()
            .episodes,
        0
    );
    assert_eq!(
        engine
            .server_library_status_on(Some(&b.id))
            .unwrap()
            .episodes,
        2
    );
    drop(engine);
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault::default())).unwrap();
    assert!(
        engine
            .server_library_status_on(Some(&a.id))
            .unwrap()
            .current
    );
    assert_eq!(browse_named(&engine, &a.id).total, 2);
    engine
        .delete_media_server_connection(&a.id, &a.revision)
        .unwrap();
    assert_eq!(
        engine
            .server_library_status_on(Some(&a.id))
            .unwrap_err()
            .code,
        "server_missing"
    );
    assert_eq!(browse_named(&engine, &b.id).total, 1);
    assert_eq!(
        engine
            .server_library_items(ServerBrowseRequest::default())
            .unwrap()
            .total,
        3
    );
}

#[tokio::test]
async fn changed_selected_libraries_failure_disabled_servers_and_cancel_preserve_inventory() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault::default())).unwrap();
    jellyfin(&server, 1).await;
    let mut config = named(&engine, &server, "Home", &["films"], 30).config;
    assert_eq!(sync_named(&engine, &config.id).await.state, "completed");
    config.sync_libraries = vec!["missing".into()];
    config = engine
        .save_media_server_connection(config, None)
        .unwrap()
        .config;
    assert_eq!(sync_named(&engine, &config.id).await.state, "failed");
    assert_eq!(
        engine
            .server_library_status_on(Some(&config.id))
            .unwrap()
            .error_code
            .as_deref(),
        Some("server_libraries_changed")
    );
    assert_eq!(browse_named(&engine, &config.id).total, 1);
    config.sync_libraries = vec!["shows".into()];
    config = engine
        .save_media_server_connection(config, None)
        .unwrap()
        .config;
    server.reset().await;
    Mock::given(method("GET"))
        .and(path("/Library/VirtualFolders"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!([]))
                .set_delay(Duration::from_secs(5)),
        )
        .mount(&server)
        .await;
    let job = engine
        .start_server_library_sync_on(Some(&config.id))
        .unwrap();
    assert_eq!(
        engine
            .delete_media_server_connection(&config.id, &config.revision)
            .unwrap_err()
            .code,
        "busy"
    );
    engine.cancel_job(&job.id).unwrap();
    assert_eq!(stopped(&engine, &job.id).await.state, "cancelled");
    assert_eq!(browse_named(&engine, &config.id).total, 1);
    let job = engine
        .start_server_library_sync_on(Some(&config.id))
        .unwrap();
    config.enabled = false;
    config = engine
        .save_media_server_connection(config, None)
        .unwrap()
        .config;
    engine.cancel_job(&job.id).unwrap();
    stopped(&engine, &job.id).await;
    assert!(
        !engine
            .server_library_status_on(Some(&config.id))
            .unwrap()
            .current
    );
    assert_eq!(
        engine
            .start_server_library_sync_on(Some(&config.id))
            .unwrap_err()
            .code,
        "server_disabled"
    );
    assert_eq!(
        engine
            .test_media_server_connection(&config.id)
            .await
            .unwrap_err()
            .code,
        "server_disabled"
    );
    assert_eq!(browse_named(&engine, &config.id).total, 1);
}

#[tokio::test]
async fn independent_scheduler_intervals_retry_failures_without_starving_other_servers() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault::default())).unwrap();
    Mock::given(method("GET"))
        .and(path("/Library/VirtualFolders"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;
    let a = named(&engine, &server, "Fast", &[], 30).config;
    let b = named(&engine, &server, "Slow", &[], 120).config;
    engine.schedule_server_sync().unwrap();
    let first = [&a, &b]
        .into_iter()
        .find(|c| {
            engine
                .server_library_status_on(Some(&c.id))
                .unwrap()
                .job_id
                .is_some()
        })
        .unwrap();
    let job = engine
        .server_library_status_on(Some(&first.id))
        .unwrap()
        .job_id
        .unwrap();
    assert_eq!(stopped(&engine, &job).await.state, "failed");
    engine.schedule_server_sync().unwrap();
    let second = if first.id == a.id { &b } else { &a };
    let second_job = engine
        .server_library_status_on(Some(&second.id))
        .unwrap()
        .job_id
        .unwrap();
    assert_eq!(stopped(&engine, &second_job).await.state, "failed");
    let jobs = engine.db.list::<Job>("jobs").unwrap().len();
    engine.schedule_server_sync().unwrap();
    assert_eq!(engine.db.list::<Job>("jobs").unwrap().len(), jobs);
    for config in [&a, &b] {
        let key = format!("{}:monitor", config.id);
        let mut monitor: Value = engine.db.get("server_library", &key).unwrap().unwrap();
        monitor["attempted_at"] =
            json!((chrono::Utc::now() - chrono::Duration::minutes(60)).to_rfc3339());
        engine.db.put("server_library", &key, &monitor).unwrap();
    }
    let b_job = engine.server_library_status_on(Some(&b.id)).unwrap().job_id;
    engine.schedule_server_sync().unwrap();
    let job = engine
        .server_library_status_on(Some(&a.id))
        .unwrap()
        .job_id
        .unwrap();
    stopped(&engine, &job).await;
    assert_eq!(
        engine.server_library_status_on(Some(&b.id)).unwrap().job_id,
        b_job
    );
}

async fn coverage_server(server: &MockServer, episode: u32, resolution: u32) {
    Mock::given(method("GET"))
        .and(path("/Library/VirtualFolders"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!([{"ItemId":"shows","Name":"TV","CollectionType":"tvshows"}])),
        )
        .mount(server)
        .await;
    Mock::given(method("GET")).and(path("/Items")).and(query_param("IncludeItemTypes", "Series")).respond_with(ResponseTemplate::new(200).set_body_json(json!({"Items":[{"Id":"show","Type":"Series","Name":"A Show","ProviderIds":{"Tmdb":"42"}}],"TotalRecordCount":1}))).mount(server).await;
    Mock::given(method("GET")).and(path("/Items")).and(query_param("IncludeItemTypes", "Episode")).respond_with(ResponseTemplate::new(200).set_body_json(json!({"Items":[{"Id":"same-episode-id","Type":"Episode","Name":"Episode","SeriesId":"show","ParentIndexNumber":1,"IndexNumber":episode,"Path":format!("/TV/A.Show.S01E{episode:02}.{resolution}p.WEB-DL.mkv")}],"TotalRecordCount":1}))).mount(server).await;
}

#[tokio::test]
async fn subscriptions_union_server_episodes_and_qualities_without_double_counting_and_fail_closed()
{
    let root = tempdir().unwrap();
    let one = MockServer::start().await;
    let two = MockServer::start().await;
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault::default())).unwrap();
    coverage_server(&one, 1, 1080).await;
    coverage_server(&two, 2, 2160).await;
    let a = named(&engine, &one, "One", &[], 30).config;
    let b = named(&engine, &two, "Two", &[], 90).config;
    sync_named(&engine, &a.id).await;
    sync_named(&engine, &b.id).await;
    let sub: Subscription = serde_json::from_value(json!({"id":"tv42","media":{"id":42,"kind":"tv","title":"A Show","original_title":"A Show","year":"2026","overview":"","poster":null,"backdrop":null,"rating":0},"query":"A Show","min_seeders":0,"required":"","excluded":"","interval_minutes":60,"enabled":true,"last_run":null,"season":1,"start_episode":1,"end_episode":3,"quality":{"allow_upgrades":true,"upgrade_until":2160}})).unwrap();
    engine.save_subscription(sub).unwrap();
    let p = engine.subscription_progress().await.unwrap().remove(0);
    assert_eq!((p.acquired, p.available), (2, 2));
    assert_eq!(p.missing_episodes, [3]);
    assert_eq!(p.upgrade_episodes, [1]);
    // An opted-in original connection with no URL must not silently disappear from coverage.
    let mut settings = engine.settings().unwrap();
    settings.media_server_sync_enabled = true;
    engine.save_settings(settings).unwrap();
    assert_eq!(
        engine.subscription_progress().await.unwrap()[0]
            .error_code
            .as_deref(),
        Some("configuration")
    );
    let mut settings = engine.settings().unwrap();
    settings.media_server_sync_enabled = false;
    engine.save_settings(settings).unwrap();

    let key = format!("{}:snapshot", b.id);
    let mut snapshot: Value = engine.db.get("server_library", &key).unwrap().unwrap();
    snapshot["status"]["synced_at"] =
        json!((chrono::Utc::now() - chrono::Duration::minutes(100)).to_rfc3339());
    engine.db.put("server_library", &key, &snapshot).unwrap();
    assert_eq!(
        engine.subscription_progress().await.unwrap()[0].available,
        2
    ); // Within twice the 90-minute interval.
    snapshot["status"]["synced_at"] = json!("2020-01-01T00:00:00Z");
    engine.db.put("server_library", &key, &snapshot).unwrap();
    let p = engine.subscription_progress().await.unwrap().remove(0);
    assert_eq!(p.error_code.as_deref(), Some("server_inventory_stale"));
    let mut disabled = b.clone();
    disabled.enabled = false;
    engine.save_media_server_connection(disabled, None).unwrap();
    assert_eq!(
        engine.subscription_progress().await.unwrap()[0].available,
        1
    );
    two.reset().await;
    coverage_server(&two, 1, 2160).await;
    let mut enabled = engine
        .media_server_connections()
        .unwrap()
        .into_iter()
        .find(|s| s.config.id == b.id)
        .unwrap()
        .config;
    enabled.enabled = true;
    engine.save_media_server_connection(enabled, None).unwrap();
    sync_named(&engine, &b.id).await;
    let p = engine.subscription_progress().await.unwrap().remove(0);
    assert_eq!(p.available, 1);
    assert!(p.upgrade_episodes.is_empty());
    assert_eq!(p.missing_episodes, [2, 3]);
}

#[tokio::test]
async fn refresh_attempts_each_enabled_server_once_despite_unrelated_failures() {
    let root = tempdir().unwrap();
    let bad = MockServer::start().await;
    let good = MockServer::start().await;
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault::default())).unwrap();
    let a = named(&engine, &bad, "Unavailable", &[], 30).config;
    let b = named(&engine, &good, "Working", &[], 30).config;
    Mock::given(method("POST"))
        .and(path("/Library/Refresh"))
        .respond_with(ResponseTemplate::new(503))
        .expect(1)
        .mount(&bad)
        .await;
    Mock::given(method("POST"))
        .and(path("/Library/Refresh"))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&good)
        .await;
    assert_eq!(
        engine.refresh_library().await.unwrap_err().code,
        "server_refresh_partial"
    );
    let mut disabled = a;
    disabled.enabled = false;
    engine.save_media_server_connection(disabled, None).unwrap();
    good.reset().await;
    Mock::given(method("POST"))
        .and(path("/Library/Refresh"))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&good)
        .await;
    engine.refresh_server_library_on(&b.id).await.unwrap();
}

#[tokio::test]
async fn named_config_change_during_sync_cannot_publish_and_restart_recovers_its_monitor() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault::default())).unwrap();
    jellyfin(&server, 1).await;
    let mut config = named(&engine, &server, "Home", &["films"], 30).config;
    sync_named(&engine, &config.id).await;
    server.reset().await;
    Mock::given(method("GET"))
        .and(path("/Library/VirtualFolders"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(
                    json!([{"ItemId":"films","Name":"Movies","CollectionType":"movies"}]),
                )
                .set_delay(Duration::from_millis(200)),
        )
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/Items"))
        .and(query_param("ParentId", "films"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"Items":[movie(0),movie(1)],"TotalRecordCount":2})),
        )
        .mount(&server)
        .await;
    let job = engine
        .start_server_library_sync_on(Some(&config.id))
        .unwrap();
    config.name = "Renamed".into();
    config = engine
        .save_media_server_connection(config, None)
        .unwrap()
        .config;
    assert_eq!(stopped(&engine, &job.id).await.state, "failed");
    let monitor: Value = engine
        .db
        .get("server_library", &format!("{}:monitor", config.id))
        .unwrap()
        .unwrap();
    assert_eq!(monitor["error_code"], "server_changed");
    assert_eq!(browse_named(&engine, &config.id).total, 1);
    // A new attempt belongs to the saved revision and remains visible after restart.
    let mut job = sync_named(&engine, &config.id).await;
    assert_eq!(job.state, "completed");
    job.state = "running".into();
    engine.db.put("jobs", &job.id, &job).unwrap();
    drop(engine);
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault::default())).unwrap();
    assert_eq!(
        engine
            .server_library_status_on(Some(&config.id))
            .unwrap()
            .error_code
            .as_deref(),
        Some("server_sync_interrupted")
    );
    assert_eq!(browse_named(&engine, &config.id).total, 2);
}

#[test]
fn failed_server_config_commit_preserves_active_credential_and_cleans_the_orphan_on_restart() {
    let root = tempdir().unwrap();
    let vault = Arc::new(TestVault::default());
    let engine = Engine::with_vault(root.path(), vault.clone()).unwrap();
    let saved = engine
        .save_media_server_connection(
            MediaServerConfig {
                id: String::new(),
                revision: String::new(),
                name: "Home".into(),
                kind: "plex".into(),
                url: "http://localhost:32400".into(),
                enabled: true,
                sync_enabled: false,
                sync_interval_minutes: 30,
                sync_libraries: vec![],
                scan_paths: None,
            },
            Some("active-token".into()),
        )
        .unwrap();
    engine
        .db
        .inject_failure(Some(moviepilot_core::db::WriteFailure {
            reject_put: Some(("media_server_connections".into(), None)),
            ..Default::default()
        }));
    assert!(engine
        .save_media_server_connection(saved.config.clone(), Some("uncommitted-token".into()))
        .is_err());
    assert_eq!(
        engine.media_server_connections().unwrap()[0]
            .config
            .revision,
        saved.config.revision
    );
    assert!(vault
        .0
        .lock()
        .unwrap()
        .values()
        .any(|v| v == "active-token"));
    drop(engine);
    let engine = Engine::with_vault(root.path(), vault.clone()).unwrap();
    assert!(vault
        .0
        .lock()
        .unwrap()
        .values()
        .any(|v| v == "active-token"));
    assert!(!vault
        .0
        .lock()
        .unwrap()
        .values()
        .any(|v| v == "uncommitted-token"));
    assert!(engine.media_server_connections().unwrap()[0].credential_saved);
}
