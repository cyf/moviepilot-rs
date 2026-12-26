//! Music server reports stay separate from verified local audio receipts.
use moviepilot_core::{
    media_server::connections::{MediaServerConfig, MediaServerInstance},
    models::{Job, ServerBrowseRequest},
    music::{acquisition::MusicAcquisitionTarget, subscriptions::*},
    vault::Vault,
    Engine, Result,
};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tempfile::{tempdir, TempDir};
use wiremock::{
    matchers::{header, method, path, query_param},
    Mock, MockServer, ResponseTemplate,
};

const GROUP: &str = "33333333-3333-4333-8333-333333333333";
const EDITION: &str = "22222222-2222-4222-8222-222222222222";
const OTHER_EDITION: &str = "66666666-6666-4666-8666-666666666666";
const TRACK: &str = "44444444-4444-4444-8444-444444444444";
const TRACK2: &str = "55555555-5555-4555-8555-555555555555";

#[derive(Default)]
struct MemoryVault(Mutex<HashMap<String, String>>);
impl Vault for MemoryVault {
    fn get(&self, key: &str) -> Result<String> {
        Ok(self.0.lock().unwrap().get(key).cloned().unwrap_or_default())
    }
    fn set(&self, key: &str, value: &str) -> Result<()> {
        self.0.lock().unwrap().insert(key.into(), value.into());
        Ok(())
    }
}
struct Fixture {
    _root: TempDir,
    server: MockServer,
    engine: Arc<Engine>,
    target: MusicAcquisitionTarget,
}
impl Fixture {
    async fn new() -> Self {
        let root = tempdir().unwrap();
        let server = MockServer::start().await;
        let engine = Engine::with_vault(root.path(), Arc::new(MemoryVault::default())).unwrap();
        let mut settings = engine.settings().unwrap();
        settings.musicbrainz_url = format!("{}/ws/2", server.uri());
        settings.prowlarr_url = server.uri();
        engine.save_settings(settings).unwrap();
        engine
            .set_secret("prowlarr_key", "private-indexer-key")
            .unwrap();
        let credits = json!([{"name":"Test Artist","artist":{"id":TRACK,"name":"Test Artist"}}]);
        let group =
            json!({"id":GROUP,"title":"Album 夜曲","primary-type":"Album","artist-credit":credits});
        let edition = json!({"id":EDITION,"title":"Album 夜曲","status":"Official","release-group":{"id":GROUP},"artist-credit":credits,
            "media":[{"position":1,"format":"CD","track-count":2,"tracks":[
                {"id":TRACK,"position":1,"number":"1","title":"First","artist-credit":credits,"recording":{"id":TRACK}},
                {"id":TRACK2,"position":2,"number":"2","title":"Second","artist-credit":credits,"recording":{"id":TRACK2}}]}]});
        let recording = json!({"id":TRACK,"title":"Track 0","length":180000,"video":false,"artist-credit":credits});
        for (route, body) in [
            (format!("/ws/2/release-group/{GROUP}"), group),
            (format!("/ws/2/release/{EDITION}"), edition),
            (format!("/ws/2/recording/{TRACK}"), recording),
        ] {
            Mock::given(method("GET"))
                .and(path(route))
                .respond_with(ResponseTemplate::new(200).set_body_json(body))
                .mount(&server)
                .await;
        }
        let target = engine
            .music_acquisition_target(GROUP, EDITION)
            .await
            .unwrap();
        Self {
            _root: root,
            server,
            engine,
            target,
        }
    }
    fn connection(&self, kind: &str, name: &str) -> MediaServerInstance {
        self.engine
            .save_media_server_connection(
                MediaServerConfig {
                    id: String::new(),
                    revision: String::new(),
                    name: name.into(),
                    kind: kind.into(),
                    url: self.server.uri(),
                    enabled: true,
                    sync_enabled: true,
                    sync_interval_minutes: 30,
                    sync_libraries: vec![],
                    scan_paths: None,
                },
                Some("private-server-key".into()),
            )
            .unwrap()
    }
    async fn sync(&self, id: &str) -> Job {
        let job = self.engine.start_server_library_sync_on(Some(id)).unwrap();
        let result = stopped(&self.engine, &job.id).await;
        tokio::time::timeout(Duration::from_secs(3), async {
            while self
                .engine
                .server_library_status_on(Some(id))
                .unwrap()
                .syncing
            {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        result
    }
    fn presence(&self) -> Value {
        serde_json::to_value(self.engine.music_server_presence(&self.target.id).unwrap()).unwrap()
    }
    fn browse(&self, id: &str, album: Option<&str>) -> Value {
        let request = serde_json::from_value::<ServerBrowseRequest>(json!({"server_id":id,"album_id":album,"page":1,"query":"","library_id":null,"series_id":null})).unwrap();
        serde_json::to_value(self.engine.server_library_items(request).unwrap()).unwrap()
    }
    fn subscription(&self, policy: &str, upgrades: bool) -> MusicSubscription {
        let mut config = serde_json::to_value(MusicSubscriptionConfig::default()).unwrap();
        config["enabled"] = json!(true);
        config["server_policy"] = json!(policy);
        config["allow_upgrades"] = json!(upgrades);
        self.engine
            .save_music_subscription(MusicSubscriptionRequest {
                id: None,
                expected_revision: None,
                target_id: self.target.id.clone(),
                config: serde_json::from_value(config).unwrap(),
            })
            .unwrap()
    }
}
async fn stopped(engine: &Engine, id: &str) -> Job {
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let job: Job = engine.db.get("jobs", id).unwrap().unwrap();
            if !matches!(job.state.as_str(), "queued" | "running") {
                return job;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap()
}
fn album(id: &str, title: &str, artist: &str, count: Option<u32>, release: Option<&str>) -> Value {
    json!({"Id":id,"Type":"MusicAlbum","Name":title,"AlbumArtist":artist,"AlbumArtists":[{"Name":artist}],"ChildCount":count,
        "ProviderIds":{"MusicBrainzAlbum":release,"MusicBrainzReleaseGroup":GROUP},"Path":format!("/music/{id}")})
}
fn tracks() -> Vec<Value> {
    [TRACK,TRACK2].into_iter().enumerate().map(|(index, id)|json!({"Id":format!("track{index}"),"Type":"Audio","Name":format!("Track {index}"),
        "AlbumId":"album","Album":"Album 夜曲","AlbumArtist":"Test Artist","Artists":["Test Artist"],"ParentIndexNumber":1,"IndexNumber":index+1,
        "ProviderIds":{"MusicBrainzTrack":id,"MusicBrainzAlbum":EDITION},"Path":format!("/music/album/{index}.flac"),
        "MediaStreams":[{"Type":"Audio","Codec":"flac","SampleRate":96000,"BitDepth":24,"BitRate":2304000}]})).collect()
}
async fn jellyfin(server: &MockServer, albums: Vec<Value>, audio: Vec<Value>) {
    Mock::given(method("GET")).and(path("/Library/VirtualFolders")).and(header("X-Emby-Token","private-server-key"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([{"ItemId":"music","Name":"Music","CollectionType":"music","Locations":["/music"]}]))).mount(server).await;
    for (kind, items) in [("MusicAlbum", albums), ("Audio", audio)] {
        let total = items.len();
        Mock::given(method("GET"))
            .and(path("/Items"))
            .and(query_param("ParentId", "music"))
            .and(query_param("IncludeItemTypes", kind))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"Items":items,"TotalRecordCount":total})),
            )
            .with_priority(10)
            .mount(server)
            .await;
    }
}

#[tokio::test]
async fn jellyfin_and_emby_sync_music_browse_tracks_without_local_coverage() {
    for kind in ["jellyfin", "emby"] {
        let f = Fixture::new().await;
        let connection = f.connection(kind, "Music server");
        jellyfin(
            &f.server,
            vec![album(
                "album",
                "Album 夜曲",
                "Test Artist",
                Some(2),
                Some(EDITION),
            )],
            tracks(),
        )
        .await;
        assert_eq!(f.sync(&connection.config.id).await.state, "completed");
        let status = serde_json::to_value(
            f.engine
                .server_library_status_on(Some(&connection.config.id))
                .unwrap(),
        )
        .unwrap();
        assert_eq!(status["albums"], 1);
        assert_eq!(status["tracks"], 2);
        let roots = f.browse(&connection.config.id, None);
        assert_eq!(roots["total"], 1);
        assert_eq!(roots["items"][0]["kind"], "album");
        let audio = f.browse(&connection.config.id, Some("album"));
        assert_eq!(audio["total"], 2);
        assert_eq!(audio["items"][0]["kind"], "track");
        assert!(audio["items"][0]["music"].is_object());
        assert_eq!(audio["items"][0]["music"]["recording_id"], TRACK);
        assert_eq!(audio["items"][0]["music"]["release_track_id"], Value::Null);
        assert_eq!(
            audio["items"][0]["music"]["audio"][0]["sample_rate_hz"],
            96000
        );
        assert_eq!(
            audio["items"][0]["music"]["audio"][0]["bitrate_bps"],
            2304000
        );
        let presence = f.presence();
        assert_eq!(presence["current"], true);
        assert_eq!(presence["reported_present"], true);
        assert_eq!(presence["exact_edition_present"], true);
        assert_eq!(presence["sources"][0]["albums"][0]["edition"], "exact");
        let coverage = f.engine.music_album_coverage(&f.target.id).unwrap();
        assert_eq!(coverage.present_tracks, 0);
        assert!(!coverage.complete);
        let persisted = serde_json::to_string(
            &f.engine
                .db
                .list::<Value>(&format!("server_items:{}", connection.config.id))
                .unwrap(),
        )
        .unwrap();
        assert!(!persisted.contains("private-server-key"));
    }
}

#[tokio::test]
async fn recording_server_presence_uses_current_paths_identity_and_artist_evidence() {
    let f = Fixture::new().await;
    let connection = f.connection("jellyfin", "Music server");
    let target = f
        .engine
        .music_recording_acquisition_target(TRACK)
        .await
        .unwrap();
    let mut audio = tracks();
    audio[0]["Name"] = json!("Localized recording title");
    audio[1]["Name"] = json!("Track 0");
    let mut untagged = tracks()[0].clone();
    untagged["Id"] = json!("untagged");
    untagged["ProviderIds"] = json!({});
    audio.push(untagged);
    jellyfin(
        &f.server,
        vec![album(
            "album",
            "Album 夜曲",
            "Test Artist",
            Some(2),
            Some(EDITION),
        )],
        audio,
    )
    .await;
    assert_eq!(f.sync(&connection.config.id).await.state, "completed");

    let presence = f
        .engine
        .music_server_recording_presence(&target.id)
        .unwrap();
    assert!(presence.current);
    assert!(presence.reported_present);
    assert_eq!(presence.sources.len(), 1);
    assert_eq!(presence.sources[0].tracks.len(), 2);
    assert_eq!(
        presence.sources[0].tracks[0].recording_id.as_deref(),
        Some(TRACK)
    );
    assert_eq!(
        presence.sources[0].tracks[0].title,
        "Localized recording title"
    );
    assert_eq!(presence.sources[0].tracks[0].artists, vec!["Test Artist"]);
    assert_eq!(presence.sources[0].tracks[1].item_id, "untagged");
    assert!(presence.sources[0].tracks[1].recording_id.is_none());

    let mut virtual_track = tracks()[0].clone();
    virtual_track["Path"] = json!("");
    virtual_track["IsVirtualItem"] = json!(true);
    f.server.reset().await;
    jellyfin(&f.server, vec![], vec![virtual_track]).await;
    assert_eq!(f.sync(&connection.config.id).await.state, "completed");
    let presence = f
        .engine
        .music_server_recording_presence(&target.id)
        .unwrap();
    assert!(presence.current);
    assert!(!presence.reported_present);
    assert!(presence.sources[0].tracks.is_empty());
}

#[tokio::test]
async fn batch_album_presence_scans_once_preserves_order_and_rejects_invalid_targets() {
    let f = Fixture::new().await;
    let connection = f.connection("jellyfin", "Music server");
    let second = f
        .engine
        .music_acquisition_target(GROUP, EDITION)
        .await
        .unwrap();
    jellyfin(
        &f.server,
        vec![album(
            "album",
            "Album 夜曲",
            "Test Artist",
            Some(2),
            Some(EDITION),
        )],
        tracks(),
    )
    .await;
    assert_eq!(f.sync(&connection.config.id).await.state, "completed");

    let page = f
        .engine
        .music_server_presence_batch(&[second.id.clone(), f.target.id.clone()])
        .unwrap();
    assert_eq!(
        page.items
            .iter()
            .map(|item| item.target_id.as_str())
            .collect::<Vec<_>>(),
        vec![second.id.as_str(), f.target.id.as_str()]
    );
    assert!(page.items.iter().all(|item| item.current));
    assert!(page.items.iter().all(|item| item.reported_present));
    assert!(page.items.iter().all(|item| item.exact_edition_present));

    for invalid in [
        vec![],
        vec![f.target.id.clone(), f.target.id.clone()],
        vec!["missing".into(); 501],
    ] {
        assert_eq!(
            f.engine
                .music_server_presence_batch(&invalid)
                .unwrap_err()
                .code,
            "validation"
        );
    }
}

#[tokio::test]
async fn batch_recording_presence_preserves_target_order_and_requires_playable_tracks() {
    let f = Fixture::new().await;
    let connection = f.connection("jellyfin", "Music server");
    let first = f
        .engine
        .music_recording_acquisition_target(TRACK)
        .await
        .unwrap();
    let second = f
        .engine
        .music_recording_acquisition_target(TRACK)
        .await
        .unwrap();
    jellyfin(
        &f.server,
        vec![album(
            "album",
            "Album 夜曲",
            "Test Artist",
            Some(2),
            Some(EDITION),
        )],
        tracks(),
    )
    .await;
    assert_eq!(f.sync(&connection.config.id).await.state, "completed");

    let page = f
        .engine
        .music_server_recording_status(&[second.id.clone(), first.id.clone()])
        .unwrap();
    assert_eq!(
        page.items
            .iter()
            .map(|item| item.target_id.as_str())
            .collect::<Vec<_>>(),
        vec![second.id.as_str(), first.id.as_str()]
    );
    assert!(page.items.iter().all(|item| item.current));
    assert!(page.items.iter().all(|item| item.reported_present));
    assert!(page
        .items
        .iter()
        .all(|item| item.sources[0].tracks.len() == 1));

    for invalid in [
        vec![],
        vec![first.id.clone(), first.id.clone()],
        vec!["missing".into(); 501],
    ] {
        assert_eq!(
            f.engine
                .music_server_recording_status(&invalid)
                .unwrap_err()
                .code,
            "validation"
        );
    }
}

#[tokio::test]
async fn presence_uses_each_album_count_and_artist_without_summing_copies_or_guessing_edition() {
    let f = Fixture::new().await;
    let connection = f.connection("jellyfin", "Music");
    let mut wrong_artist = album("wrongartist", "Album 夜曲", "Other Artist", Some(20), None);
    wrong_artist["ProviderIds"] = json!({});
    let mut wrong_title = album("wrongtitle", "Other Album", "Test Artist", Some(20), None);
    wrong_title["ProviderIds"] = json!({});
    let mut conflicting_group = album(
        "conflict",
        "Album 夜曲",
        "Test Artist",
        Some(20),
        Some(EDITION),
    );
    conflicting_group["ProviderIds"]["MusicBrainzReleaseGroup"] = json!(OTHER_EDITION);
    jellyfin(
        &f.server,
        vec![
            album(
                "partial1",
                "Album 夜曲",
                "Test Artist",
                Some(1),
                Some(EDITION),
            ),
            album(
                "partial2",
                "Album 夜曲",
                "Test Artist",
                Some(1),
                Some(EDITION),
            ),
            wrong_artist,
            album(
                "unknowncount",
                "Album 夜曲",
                "Test Artist",
                None,
                Some(EDITION),
            ),
            wrong_title,
            conflicting_group,
        ],
        vec![],
    )
    .await;
    assert_eq!(f.sync(&connection.config.id).await.state, "completed");
    assert_eq!(f.presence()["reported_present"], false);
    Mock::given(path("/Items")).and(query_param("IncludeItemTypes","MusicAlbum")).respond_with(ResponseTemplate::new(200).set_body_json(json!({"Items":[
        album("unknown","Localized Album","Localized Artist",Some(2),None),
        album("different","Album 夜曲","Test Artist",Some(3),Some(OTHER_EDITION))],"TotalRecordCount":2}))).with_priority(1).mount(&f.server).await;
    assert_eq!(f.sync(&connection.config.id).await.state, "completed");
    let presence = f.presence();
    assert_eq!(presence["reported_present"], true);
    assert_eq!(presence["exact_edition_present"], false);
    let albums = presence["sources"][0]["albums"].as_array().unwrap();
    assert!(albums
        .iter()
        .any(|a| a["edition"] == "unknown" && a["reported_present"] == true));
    assert!(albums
        .iter()
        .any(|a| a["edition"] == "different" && a["reported_present"] == true));

    let mut exact_release = album(
        "exact",
        "Localized Album",
        "Localized Artist",
        Some(2),
        Some(EDITION),
    );
    exact_release["ProviderIds"] = json!({"MusicBrainzAlbum":EDITION});
    f.server.reset().await;
    jellyfin(&f.server, vec![exact_release], vec![]).await;
    assert_eq!(f.sync(&connection.config.id).await.state, "completed");
    assert_eq!(f.presence()["exact_edition_present"], true);
}

#[tokio::test]
async fn compilation_album_presence_retains_both_album_and_track_artist_credits() {
    let f = Fixture::new().await;
    let connection = f.connection("jellyfin", "Compilation music");
    let mut compilation = album(
        "album",
        "Album 夜曲",
        "Various Artists",
        Some(2),
        Some(EDITION),
    );
    compilation["Artists"] = json!(["Test Artist", "Various Artists"]);
    jellyfin(&f.server, vec![compilation], vec![]).await;
    assert_eq!(f.sync(&connection.config.id).await.state, "completed");
    let presence = f.presence();
    assert_eq!(presence["reported_present"], true);
    assert_eq!(presence["exact_edition_present"], true);
    assert_eq!(
        presence["sources"][0]["albums"][0]["artists"],
        json!(["Various Artists", "Test Artist"])
    );
    assert_eq!(
        f.engine
            .music_album_coverage(&f.target.id)
            .unwrap()
            .present_tracks,
        0
    );
}

#[tokio::test]
async fn connections_isolate_same_item_ids_and_changed_config_invalidates_presence() {
    let f = Fixture::new().await;
    let first = f.connection("jellyfin", "First");
    let second = f.connection("jellyfin", "Second");
    jellyfin(
        &f.server,
        vec![album(
            "album",
            "Album 夜曲",
            "Test Artist",
            Some(2),
            Some(EDITION),
        )],
        vec![],
    )
    .await;
    assert_eq!(f.sync(&first.config.id).await.state, "completed");
    let incomplete = f.presence();
    assert_eq!(incomplete["current"], false);
    assert_eq!(f.sync(&second.config.id).await.state, "completed");
    let complete = f.presence();
    assert_eq!(complete["current"], true);
    assert_eq!(complete["sources"].as_array().unwrap().len(), 2);
    assert_eq!(f.browse(&first.config.id, None)["total"], 1);
    assert_eq!(f.browse(&second.config.id, None)["total"], 1);
    let mut config = first.config.clone();
    config.sync_libraries = vec!["music".into()];
    f.engine.save_media_server_connection(config, None).unwrap();
    let stale = f.presence();
    assert_eq!(stale["current"], false);
    let source = stale["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["server_id"] == first.config.id)
        .unwrap();
    assert_eq!(source["current"], false);
    assert!(source["error_code"].is_string());
}

#[tokio::test]
async fn failed_and_cancelled_music_sync_preserve_last_complete_inventory() {
    let f = Fixture::new().await;
    let connection = f.connection("jellyfin", "Music");
    jellyfin(
        &f.server,
        vec![album(
            "album",
            "Album 夜曲",
            "Test Artist",
            Some(2),
            Some(EDITION),
        )],
        vec![],
    )
    .await;
    assert_eq!(f.sync(&connection.config.id).await.state, "completed");
    let before = f.browse(&connection.config.id, None);
    {
        let _failure = Mock::given(path("/Items"))
            .respond_with(ResponseTemplate::new(401))
            .with_priority(1)
            .mount_as_scoped(&f.server)
            .await;
        assert_eq!(f.sync(&connection.config.id).await.state, "failed");
        assert_eq!(f.browse(&connection.config.id, None), before);
    }
    let _delay = Mock::given(path("/Items"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"Items":[],"TotalRecordCount":0}))
                .set_delay(Duration::from_secs(2)),
        )
        .with_priority(1)
        .mount_as_scoped(&f.server)
        .await;
    let job = f
        .engine
        .start_server_library_sync_on(Some(&connection.config.id))
        .unwrap();
    f.engine.cancel_job(&job.id).unwrap();
    assert_eq!(stopped(&f.engine, &job.id).await.state, "cancelled");
    assert_eq!(f.browse(&connection.config.id, None), before);
}

#[tokio::test]
async fn server_album_policy_suppresses_acquisition_without_fabricating_verified_tracks() {
    let f = Fixture::new().await;
    let connection = f.connection("jellyfin", "Music");
    jellyfin(
        &f.server,
        vec![album("album", "Album 夜曲", "Test Artist", Some(2), None)],
        vec![],
    )
    .await;
    assert_eq!(f.sync(&connection.config.id).await.state, "completed");
    let sub = f.subscription("album", false);
    let job = f.engine.start_music_subscription_search(&sub.id).unwrap();
    assert_eq!(stopped(&f.engine, &job.id).await.state, "completed");
    let progress = serde_json::to_value(f.engine.music_subscription_progress().unwrap()).unwrap();
    assert_eq!(progress[0]["state"], "available");
    assert_eq!(progress[0]["coverage"]["present_tracks"], 0);
    assert_eq!(progress[0]["coverage"]["complete"], false);
    assert_eq!(progress[0]["server_presence"]["reported_present"], true);
    assert!(f
        .engine
        .db
        .list::<Value>("download_tasks")
        .unwrap()
        .is_empty());
    assert!(!f
        .server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .any(|r| r.url.path() == "/api/v1/search"));
}

#[tokio::test]
async fn opted_in_stale_server_stops_before_search_and_upgrade_requires_measured_quality() {
    for upgrades in [false, true] {
        let f = Fixture::new().await;
        let connection = f.connection("jellyfin", "Music");
        if upgrades {
            jellyfin(
                &f.server,
                vec![album(
                    "album",
                    "Album 夜曲",
                    "Test Artist",
                    Some(2),
                    Some(EDITION),
                )],
                vec![],
            )
            .await;
            assert_eq!(f.sync(&connection.config.id).await.state, "completed");
        }
        let sub = f.subscription("edition", upgrades);
        let job = f.engine.start_music_subscription_search(&sub.id).unwrap();
        assert_eq!(stopped(&f.engine, &job.id).await.state, "failed");
        let runs = f.engine.music_subscription_runs(Some(&sub.id), 1).unwrap();
        assert_eq!(
            runs.items[0].error_code.as_deref(),
            Some(if upgrades {
                "music_server_quality_unverified"
            } else {
                "server_inventory_stale"
            })
        );
        assert!(!f
            .server
            .received_requests()
            .await
            .unwrap()
            .iter()
            .any(|r| r.url.path() == "/api/v1/search"));
    }
}

#[tokio::test]
async fn legacy_default_policy_ignores_unsynchronized_servers() {
    let f = Fixture::new().await;
    f.connection("jellyfin", "Unsynchronized");
    Mock::given(path("/api/v1/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .expect(1)
        .mount(&f.server)
        .await;
    let config: MusicSubscriptionConfig = serde_json::from_value(json!({"enabled":true})).unwrap();
    assert_eq!(
        config.server_policy.unwrap_or_default(),
        MusicServerPolicy::Ignore
    );
    let sub = f
        .engine
        .save_music_subscription(MusicSubscriptionRequest {
            id: None,
            expected_revision: None,
            target_id: f.target.id.clone(),
            config,
        })
        .unwrap();
    let job = f.engine.start_music_subscription_search(&sub.id).unwrap();
    assert_eq!(stopped(&f.engine, &job.id).await.state, "completed");
}

#[tokio::test]
async fn server_configuration_or_snapshot_change_during_downloader_authentication_blocks_submission(
) {
    for mutation in ["configuration", "snapshot"] {
        let f = Fixture::new().await;
        let connection = f.connection("jellyfin", "Music");
        jellyfin(&f.server, vec![], vec![]).await;
        assert_eq!(f.sync(&connection.config.id).await.state, "completed");
        assert_eq!(f.presence()["current"], true);
        assert_eq!(f.presence()["reported_present"], false);
        Mock::given(method("GET"))
            .and(path("/api/v1/search"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([{
                "guid":"https://tracker.invalid/music/1",
                "title":"Test Artist - Album 夜曲 [FLAC 24bit 96kHz]",
                "indexer":"Music fixture", "protocol":"torrent", "size":12345,
                "seeders":12,
                "downloadUrl":format!("magnet:?xt=urn:btih:{}", "1".repeat(40))
            }])))
            .expect(1)
            .mount(&f.server)
            .await;

        // Hold an actual HTTP authentication response until the test has
        // published the changed server evidence. Notifications avoid relying
        // on a short response delay or timing the two independent workers.
        let authenticating = Arc::new(tokio::sync::Notify::new());
        let release_authentication = Arc::new(tokio::sync::Notify::new());
        let submissions = Arc::new(AtomicUsize::new(0));
        let auth_started = authenticating.clone();
        let auth_release = release_authentication.clone();
        let submitted = submissions.clone();
        let router = axum::Router::new()
            .route(
                "/api/v2/auth/login",
                axum::routing::post(move || {
                    let started = auth_started.clone();
                    let release = auth_release.clone();
                    async move {
                        started.notify_one();
                        tokio::time::timeout(Duration::from_secs(10), release.notified())
                            .await
                            .expect("server evidence mutation did not release authentication");
                        "Ok."
                    }
                }),
            )
            .route(
                "/api/v2/torrents/add",
                axum::routing::post(move || {
                    let submitted = submitted.clone();
                    async move {
                        submitted.fetch_add(1, Ordering::SeqCst);
                        "Ok."
                    }
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let downloader = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let mut settings = f.engine.settings().unwrap();
        settings.qbittorrent_url = format!("http://{address}");
        settings.download_directory = Some("/downloads/music".into());
        f.engine.save_settings(settings).unwrap();
        let password = uuid::Uuid::new_v4().simple().to_string();
        f.engine
            .set_secret("qbittorrent_password", &password)
            .unwrap();
        let sub = f.subscription("album", false);
        let job = f.engine.start_music_subscription_search(&sub.id).unwrap();
        tokio::time::timeout(Duration::from_secs(10), authenticating.notified())
            .await
            .expect("the subscription did not reach downloader authentication");
        assert_eq!(submissions.load(Ordering::SeqCst), 0);
        let before = f.engine.music_subscription_runs(Some(&sub.id), 1).unwrap();
        assert!(before.items[0].baseline_fingerprint.is_some());
        assert_eq!(before.items[0].state, MusicSubscriptionRunState::Running);

        if mutation == "configuration" {
            let mut config = connection.config.clone();
            config.sync_libraries = vec!["music".into()];
            f.engine.save_media_server_connection(config, None).unwrap();
            assert_eq!(f.presence()["current"], false);
        } else {
            Mock::given(method("GET"))
                .and(path("/Items"))
                .and(query_param("IncludeItemTypes", "MusicAlbum"))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                    "Items":[album("album", "Album 夜曲", "Test Artist", Some(2), Some(EDITION))],
                    "TotalRecordCount":1
                })))
                .with_priority(1)
                .mount(&f.server)
                .await;
            assert_eq!(f.sync(&connection.config.id).await.state, "completed");
            assert_eq!(f.presence()["current"], true);
            assert_eq!(f.presence()["reported_present"], true);
        }
        release_authentication.notify_one();

        assert_eq!(stopped(&f.engine, &job.id).await.state, "failed");
        let runs = f.engine.music_subscription_runs(Some(&sub.id), 1).unwrap();
        assert_eq!(runs.items[0].state, MusicSubscriptionRunState::Failed);
        assert_eq!(
            runs.items[0].error_code.as_deref(),
            Some("music_subscription_library_changed"),
            "{mutation}"
        );
        assert_eq!(submissions.load(Ordering::SeqCst), 0, "{mutation}");
        let tasks = f.engine.db.list::<Value>("download_tasks").unwrap();
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0]["state"], "failed");
        assert_eq!(tasks[0]["accepted_at"], Value::Null);
        assert_eq!(
            f.engine
                .music_album_coverage(&f.target.id)
                .unwrap()
                .present_tracks,
            0
        );
        downloader.abort();
    }
}

#[tokio::test]
async fn plex_music_preserves_album_parent_and_typed_identity_without_trusting_bare_mbid() {
    let f = Fixture::new().await;
    let connection = f.connection("plex", "Plex music");
    Mock::given(path("/library/sections")).and(header("X-Plex-Token","private-server-key")).respond_with(ResponseTemplate::new(200).set_body_json(json!({"MediaContainer":{"Directory":[{"key":"music","title":"Music","type":"artist","Location":[{"path":"/music"}]}]}}))).mount(&f.server).await;
    let albums = vec![
        json!({"ratingKey":"album","type":"album","title":"Album 夜曲","parentTitle":"Test Artist","leafCount":2,"Guid":[{"id":format!("musicbrainz://release/{EDITION}")}]}),
        json!({"ratingKey":"bare","type":"album","title":"Album 夜曲","parentTitle":"Test Artist","leafCount":2,"Guid":[{"id":format!("mbid://{EDITION}")}]}),
    ];
    let audio = vec![
        json!({"ratingKey":"track","type":"track","title":"First","parentRatingKey":"album","parentTitle":"Album 夜曲","grandparentTitle":"Test Artist","parentIndex":1,"index":1,
        "Guid":[{"id":format!("musicbrainz://recording/{TRACK}")}],"Media":[{"audioCodec":"flac","bitrate":2304,"Part":[{"file":"/music/album/first.flac","Stream":[{"streamType":2,"codec":"flac","samplingRate":96000,"bitDepth":24,"channels":2}]}]}]}),
    ];
    for (kind, items) in [("9", albums), ("10", audio)] {
        let count = items.len();
        Mock::given(path("/library/sections/music/all")).and(query_param("type",kind)).and(query_param("includeGuids","1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"MediaContainer":{"offset":0,"totalSize":count,"size":count,"Metadata":items}}))).mount(&f.server).await;
    }
    assert_eq!(f.sync(&connection.config.id).await.state, "completed");
    assert_eq!(f.browse(&connection.config.id, None)["total"], 2);
    let audio = f.browse(&connection.config.id, Some("album"));
    assert_eq!(audio["total"], 1);
    assert_eq!(audio["items"][0]["music"]["album_id"], "album");
    assert_eq!(audio["items"][0]["music"]["recording_id"], TRACK);
    assert_eq!(audio["items"][0]["music"]["release_track_id"], Value::Null);
    let presence = f.presence();
    let albums = presence["sources"][0]["albums"].as_array().unwrap();
    assert!(albums
        .iter()
        .any(|a| a["item_id"] == "album" && a["edition"] == "exact"));
    assert!(albums
        .iter()
        .any(|a| a["item_id"] == "bare" && a["edition"] == "unknown"));
    assert_eq!(
        f.engine
            .music_album_coverage(&f.target.id)
            .unwrap()
            .present_tracks,
        0
    );
}

#[tokio::test]
async fn expired_or_older_snapshot_retains_displayed_reports_but_cannot_establish_availability() {
    let f = Fixture::new().await;
    let connection = f.connection("jellyfin", "Music");
    jellyfin(
        &f.server,
        vec![album(
            "album",
            "Album 夜曲",
            "Test Artist",
            Some(2),
            Some(EDITION),
        )],
        vec![],
    )
    .await;
    assert_eq!(f.sync(&connection.config.id).await.state, "completed");
    let key = format!("{}:snapshot", connection.config.id);
    let saved: Value = f.engine.db.get("server_library", &key).unwrap().unwrap();
    for old_key in [false, true] {
        let mut snapshot = saved.clone();
        if old_key {
            snapshot["key"] = json!("previous-schema-snapshot-key");
        } else {
            snapshot["status"]["synced_at"] = json!("2020-01-01T00:00:00Z");
        }
        f.engine.db.put("server_library", &key, &snapshot).unwrap();
        let presence = f.presence();
        assert_eq!(presence["current"], false);
        assert_eq!(presence["reported_present"], false);
        assert_eq!(presence["exact_edition_present"], false);
        assert_eq!(
            presence["sources"][0]["albums"][0]["reported_present"],
            true
        );
        assert_eq!(
            presence["sources"][0]["error_code"],
            "server_inventory_stale"
        );
        assert_eq!(f.browse(&connection.config.id, None)["total"], 1);
    }
}
