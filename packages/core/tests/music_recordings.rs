use moviepilot_core::{
    commands::CommandRequest,
    music::MusicContributorRole,
    providers::{client, MusicBrainz, MusicMetadataProvider},
    vault::Vault,
    Engine,
};
use serde_json::{json, Value};
use std::{sync::Arc, time::Duration};
use wiremock::{
    matchers::{header, method, path, query_param},
    Mock, MockServer, ResponseTemplate,
};

const ARTIST: &str = "056e4f3e-d505-4dad-8ec1-d04f521cbb56";
const GUEST: &str = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
const RECORDING: &str = "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb";
const ALBUM: &str = "48117b90-a16e-34ca-a514-19c702df1158";
const RELEASE: &str = "098060d4-ba3c-469d-88b0-08642261c7ab";
const OTHER_RELEASE: &str = "cccccccc-cccc-cccc-cccc-cccccccccccc";

struct NoVault;
impl Vault for NoVault {
    fn get(&self, _: &str) -> moviepilot_core::Result<String> {
        panic!("public recording metadata must not access credentials")
    }
    fn set(&self, _: &str, _: &str) -> moviepilot_core::Result<()> {
        panic!("recording reads must not write credentials")
    }
}

fn provider(server: &MockServer) -> MusicBrainz {
    MusicBrainz {
        client: client().unwrap(),
        base: format!("{}/ws/2", server.uri()),
    }
}

fn credit() -> Value {
    json!([
        {"name":"Daft Punk 影迷","joinphrase":" feat. ","artist":{"id":ARTIST,"name":"Daft Punk","sort-name":"Daft Punk"}},
        {"name":"Guest","artist":{"id":GUEST,"name":"Guest","sort-name":"Guest, The"}}
    ])
}

fn recording() -> Value {
    json!({
        "id":RECORDING,"title":"One More Time 夜曲","disambiguation":"live, Paris 2007",
        "length":320840,"first-release-date":"2007-11-19","video":false,
        "artist-credit":credit(),"isrcs":["GB1AB9900001","GB1AB9900001"],
        "aliases":[{"name":"夜曲"},{"name":"夜曲"},{"name":"One More Time"}],
        "genres":[{"name":"electronic"},{"name":"electronic"}],
        "relations":[
            {"type":"conductor","artist":{"id":ARTIST,"name":"Conductor"}},
            {"type":"instrument","attributes":["piano"],"artist":{"id":GUEST,"name":"Pianist"}},
            {"type":"performance","work":{"relations":[
                {"type":"composer","artist":{"id":ARTIST,"name":"Composer"}}
            ]}}
        ]
    })
}

fn release() -> Value {
    json!({
        "id":RELEASE,"title":"Live 日本盤","date":"2008-02","country":"JP","status":"Official",
        "packaging":"Jewel Case","artist-credit":credit(),
        "release-group":{"id":ALBUM,"title":"Live","first-release-date":"2007","primary-type":"Album","artist-credit":credit()},
        "media":[{"position":1,"format":"CD","track-count":5},{"position":2,"format":"CD","track-count":4}]
    })
}

async fn command(engine: &Arc<Engine>, value: Value) -> moviepilot_core::Result<Value> {
    engine
        .execute(serde_json::from_value::<CommandRequest>(value).unwrap())
        .await
}

#[tokio::test]
async fn recording_search_keeps_unicode_paging_credits_and_entity_identity() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/ws/2/recording"))
        .and(query_param("query", "One More Time 夜曲 & Daft"))
        .and(query_param("offset", "25"))
        .and(query_param("limit", "25"))
        .and(query_param("fmt", "json"))
        .and(header("User-Agent", "MoviePilot-Desktop/0.1"))
        .and(header("Accept", "application/json"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "recordings":[recording(),recording()],"count":64,"offset":25
        })))
        .expect(1)
        .mount(&server)
        .await;
    let page = provider(&server)
        .recordings(" One More Time 夜曲 & Daft ", 2)
        .await
        .unwrap();
    assert_eq!((page.page, page.pages, page.total), (2, 3, 64));
    assert_eq!(page.recordings.len(), 1);
    let item = &page.recordings[0];
    assert_eq!(item.id, RECORDING);
    assert_ne!(item.id, RELEASE);
    assert_eq!(item.title, "One More Time 夜曲");
    assert_eq!(item.artist_id.as_deref(), Some(ARTIST));
    assert_eq!(item.artist_name, "Daft Punk 影迷 feat. Guest");
    assert_eq!(item.length_seconds, Some(320));
    assert_eq!(item.video, Some(false));
    assert_eq!(item.metadata.isrcs, ["GB1AB9900001"]);
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    assert!(!requests[0].headers.contains_key("authorization"));
    assert!(!requests[0].headers.contains_key("cookie"));
}

#[tokio::test]
async fn recording_detail_uses_recording_facts_without_album_or_track_fallback() {
    let server = MockServer::start().await;
    Mock::given(path(format!("/ws/2/recording/{RECORDING}")))
        .and(query_param(
            "inc",
            "artists+isrcs+artist-rels+work-rels+work-level-rels+aliases+genres",
        ))
        .and(query_param("fmt", "json"))
        .respond_with(ResponseTemplate::new(200).set_body_json(recording()))
        .expect(1)
        .mount(&server)
        .await;
    let item = provider(&server).recording(RECORDING).await.unwrap();
    assert_eq!(item.first_release_date.as_deref(), Some("2007-11-19"));
    assert_eq!(item.disambiguation.as_deref(), Some("live, Paris 2007"));
    assert_eq!(item.metadata.original_date, item.first_release_date);
    assert_eq!(item.aliases, ["夜曲", "One More Time"]);
    assert_eq!(item.genres, ["electronic"]);
    assert_eq!(item.metadata.total_tracks, None);
    assert_eq!(item.metadata.artist_credits.len(), 2);
    assert_eq!(item.metadata.artist_credits[0].joinphrase, " feat. ");
    assert_eq!(item.metadata.artist_credits[1].id.as_deref(), Some(GUEST));
    assert_eq!(
        item.metadata.artist_credits[1].sort_name.as_deref(),
        Some("Guest, The")
    );
    assert_eq!(item.metadata.contributors.len(), 3);
    assert!(item
        .metadata
        .contributors
        .iter()
        .any(|item| { item.role == MusicContributorRole::Composer && item.name == "Composer" }));
    assert!(item.metadata.contributors.iter().any(|item| {
        item.role == MusicContributorRole::Performer && item.attributes == ["piano"]
    }));
}

#[tokio::test]
async fn absent_and_zero_recording_facts_remain_distinct_and_partial_dates_keep_precision() {
    let server = MockServer::start().await;
    for (date, length, expected) in [
        (json!("2000"), json!(0), Some(0)),
        (json!("2000-02"), json!(120001), Some(120)),
        (Value::Null, Value::Null, None),
    ] {
        server.reset().await;
        Mock::given(path(format!("/ws/2/recording/{RECORDING}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id":RECORDING,"title":"Untitled","length":length,"first-release-date":date
            })))
            .mount(&server)
            .await;
        let item = provider(&server).recording(RECORDING).await.unwrap();
        assert_eq!(item.length_seconds, expected);
        assert_eq!(item.first_release_date.as_deref(), date.as_str());
        assert_eq!(item.video, None);
        assert_eq!(item.artist_id, None);
        assert!(item.artist_name.is_empty());
        assert!(item.metadata.isrcs.is_empty());
        assert!(item.metadata.contributors.is_empty());
    }
}

#[tokio::test]
async fn malformed_recording_facts_and_foreign_identity_cannot_replace_a_detail() {
    let server = MockServer::start().await;
    let mut cases = Vec::new();
    for (field, value) in [
        ("id", json!(RELEASE)),
        ("title", json!("")),
        ("title", json!("bad\nname")),
        ("length", json!(-1)),
        ("length", json!("120000")),
        ("video", json!("false")),
        ("first-release-date", json!("1900-02-29")),
        ("isrcs", json!(["GB-1AB-99-00001"])),
        (
            "artist-credit",
            json!([{"name":"Bad","artist":{"id":"foreign"}}]),
        ),
        ("relations", json!({})),
        ("aliases", json!([{"name":"bad\nname"}])),
        ("genres", json!(["not a genre object"])),
    ] {
        let mut row = recording();
        row[field] = value;
        cases.push(row);
    }
    for row in cases {
        server.reset().await;
        Mock::given(path(format!("/ws/2/recording/{RECORDING}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(row.clone()))
            .expect(1)
            .mount(&server)
            .await;
        assert_eq!(
            provider(&server)
                .recording(RECORDING)
                .await
                .unwrap_err()
                .code,
            "music_response",
            "{row}"
        );
    }
}

#[tokio::test]
async fn linked_editions_preserve_album_and_release_identity_and_real_paging() {
    let server = MockServer::start().await;
    let mut second = release();
    second["id"] = json!(OTHER_RELEASE);
    second["country"] = json!("US");
    second["date"] = json!("2009");
    Mock::given(method("GET"))
        .and(path("/ws/2/release"))
        .and(query_param("recording", RECORDING))
        .and(query_param("inc", "release-groups+media+artist-credits"))
        .and(query_param("offset", "25"))
        .and(query_param("limit", "25"))
        .and(query_param("fmt", "json"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "release-count":80,"release-offset":25,"releases":[release(),release(),second]
        })))
        .expect(1)
        .mount(&server)
        .await;
    let page = provider(&server)
        .recording_releases(RECORDING, 2)
        .await
        .unwrap();
    assert_eq!(page.recording_id, RECORDING);
    assert_eq!((page.page, page.pages, page.total), (2, 4, 80));
    assert_eq!(page.releases.len(), 2);
    assert_eq!(page.releases[0].album.id, ALBUM);
    assert_eq!(page.releases[1].album.id, ALBUM);
    assert_eq!(page.releases[0].release.id, RELEASE);
    assert_eq!(page.releases[1].release.id, OTHER_RELEASE);
    assert_eq!(page.releases[0].album.release_date.as_deref(), Some("2007"));
    assert_eq!(page.releases[0].release.date.as_deref(), Some("2008-02"));
    assert_eq!(page.releases[0].release.track_count, Some(9));
    assert_eq!(page.releases[0].release.disc_count, Some(2));
    assert_eq!(page.releases[0].release.formats, ["CD"]);
    assert!(page.releases[0]
        .release
        .cover
        .as_deref()
        .unwrap()
        .contains(RELEASE));
    assert!(page.releases[0]
        .album
        .cover
        .as_deref()
        .unwrap()
        .contains(ALBUM));
}

#[tokio::test]
async fn malformed_recording_pages_and_unowned_release_contexts_are_rejected() {
    let server = MockServer::start().await;
    for body in [
        json!({"recordings":[]}),
        json!({"recordings":[],"count":0,"offset":25}),
        json!({"recordings":[],"count":-1,"offset":0}),
        json!({"recordings":[recording()],"count":0,"offset":0}),
        json!({"recordings":vec![recording();26],"count":26,"offset":0}),
    ] {
        server.reset().await;
        Mock::given(path("/ws/2/recording"))
            .respond_with(ResponseTemplate::new(200).set_body_json(body.clone()))
            .mount(&server)
            .await;
        assert_eq!(
            provider(&server).recordings("A", 1).await.unwrap_err().code,
            "music_response",
            "{body}"
        );
    }
    let mut missing_group = release();
    missing_group
        .as_object_mut()
        .unwrap()
        .remove("release-group");
    let mut malformed_group = release();
    malformed_group["release-group"]["id"] = json!("../foreign");
    let mut missing_release = release();
    missing_release["id"] = Value::Null;
    for body in [
        json!({"releases":[missing_group],"release-count":1,"release-offset":0}),
        json!({"releases":[malformed_group],"release-count":1,"release-offset":0}),
        json!({"releases":[missing_release],"release-count":1,"release-offset":0}),
        json!({"releases":[],"release-count":0,"release-offset":25}),
        json!({"releases":[],"release-count":0}),
    ] {
        server.reset().await;
        Mock::given(path("/ws/2/release"))
            .respond_with(ResponseTemplate::new(200).set_body_json(body.clone()))
            .mount(&server)
            .await;
        assert_eq!(
            provider(&server)
                .recording_releases(RECORDING, 1)
                .await
                .unwrap_err()
                .code,
            "music_response",
            "{body}"
        );
    }
}

#[tokio::test]
async fn recording_command_preflight_rejects_invalid_inputs_without_http_vault_or_profile_changes()
{
    let root = tempfile::tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = Engine::with_vault(root.path(), Arc::new(NoVault)).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.musicbrainz_url = format!("{}/ws/2", server.uri());
    engine.save_settings(settings.clone()).unwrap();
    let before = serde_json::to_value(settings).unwrap();
    for (request, code) in [
        (
            json!({"type":"music_recordings","args":{"query":" ","page":1}}),
            "music_query",
        ),
        (
            json!({"type":"music_recordings","args":{"query":"歌".repeat(201),"page":1}}),
            "music_query",
        ),
        (
            json!({"type":"music_recordings","args":{"query":"A\nB","page":1}}),
            "music_query",
        ),
        (
            json!({"type":"music_recordings","args":{"query":"A","page":0}}),
            "music_query",
        ),
        (
            json!({"type":"music_recordings","args":{"query":"A","page":501}}),
            "music_query",
        ),
        (
            json!({"type":"music_recording","args":{"id":"../recording"}}),
            "music_id",
        ),
        (
            json!({"type":"music_recording_releases","args":{"id":"bad","page":1}}),
            "music_id",
        ),
        (
            json!({"type":"music_recording_releases","args":{"id":RECORDING,"page":0}}),
            "music_query",
        ),
    ] {
        assert_eq!(
            command(&engine, request.clone()).await.unwrap_err().code,
            code,
            "{request}"
        );
    }
    assert!(server.received_requests().await.unwrap().is_empty());
    assert_eq!(
        serde_json::to_value(engine.settings().unwrap()).unwrap(),
        before
    );
    assert!(engine.subscriptions().unwrap().is_empty());
    assert!(engine.music_subscriptions().unwrap().is_empty());
}

#[tokio::test]
async fn recording_commands_round_trip_the_saved_endpoint_without_creating_application_state() {
    let root = tempfile::tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = Engine::with_vault(root.path(), Arc::new(NoVault)).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.musicbrainz_url = format!("{}/ws/2", server.uri());
    engine.save_settings(settings.clone()).unwrap();
    Mock::given(path("/ws/2/recording"))
        .and(query_param("query", "歌".repeat(200)))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"recordings":[recording()],"count":1,"offset":0})),
        )
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path(format!("/ws/2/recording/{RECORDING}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(recording()))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/ws/2/release"))
        .and(query_param("recording", RECORDING))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(
                json!({"releases":[release()],"release-count":1,"release-offset":0}),
            ),
        )
        .expect(1)
        .mount(&server)
        .await;
    assert_eq!(
        command(
            &engine,
            json!({"type":"music_recordings","args":{"query":"歌".repeat(200),"page":1}})
        )
        .await
        .unwrap()["recordings"][0]["id"],
        RECORDING
    );
    assert_eq!(
        command(
            &engine,
            json!({"type":"music_recording","args":{"id":RECORDING}})
        )
        .await
        .unwrap()["id"],
        RECORDING
    );
    assert_eq!(
        command(
            &engine,
            json!({"type":"music_recording_releases","args":{"id":RECORDING,"page":1}})
        )
        .await
        .unwrap()["releases"][0]["release"]["id"],
        RELEASE
    );
    assert_eq!(
        serde_json::to_value(engine.settings().unwrap()).unwrap(),
        serde_json::to_value(&settings).unwrap()
    );
    assert!(engine.subscriptions().unwrap().is_empty());
    assert!(engine.music_subscriptions().unwrap().is_empty());
    drop(engine);
    let reopened = Engine::with_vault(root.path(), Arc::new(NoVault)).unwrap();
    assert_eq!(
        reopened.settings().unwrap().musicbrainz_url,
        settings.musicbrainz_url
    );
    assert!(reopened.music_subscriptions().unwrap().is_empty());
}

#[tokio::test]
async fn recording_reads_isolate_authentication_redirects_oversized_json_and_bounded_retries() {
    let server = MockServer::start().await;
    for (status, code, attempts) in [(401, "authentication", 1), (429, "service_unavailable", 3)] {
        server.reset().await;
        Mock::given(path(format!("/ws/2/recording/{RECORDING}")))
            .respond_with(
                ResponseTemplate::new(status).set_body_string("private-provider-response"),
            )
            .expect(attempts)
            .mount(&server)
            .await;
        let error = provider(&server).recording(RECORDING).await.unwrap_err();
        assert_eq!(error.code, code);
        assert!(!error.message.contains("private-provider-response"));
    }
    server.reset().await;
    let foreign = MockServer::start().await;
    Mock::given(path(format!("/ws/2/recording/{RECORDING}")))
        .respond_with(ResponseTemplate::new(302).insert_header("location", foreign.uri()))
        .expect(1)
        .mount(&server)
        .await;
    assert_eq!(
        provider(&server)
            .recording(RECORDING)
            .await
            .unwrap_err()
            .code,
        "service_response"
    );
    assert!(foreign.received_requests().await.unwrap().is_empty());
    server.reset().await;
    Mock::given(path(format!("/ws/2/recording/{RECORDING}")))
        .respond_with(ResponseTemplate::new(200).set_body_string(" ".repeat(4 * 1024 * 1024 + 1)))
        .expect(1)
        .mount(&server)
        .await;
    assert_eq!(
        provider(&server)
            .recording(RECORDING)
            .await
            .unwrap_err()
            .code,
        "music_response"
    );
}

#[tokio::test]
async fn recording_http_read_deadlines_surface_a_retryable_timeout_with_a_finite_attempt_count() {
    let server = MockServer::start().await;
    Mock::given(path(format!("/ws/2/recording/{RECORDING}")))
        .respond_with(
            ResponseTemplate::new(200)
                .set_delay(Duration::from_millis(300))
                .set_body_json(recording()),
        )
        .expect(3)
        .mount(&server)
        .await;
    let provider = MusicBrainz {
        client: reqwest::Client::builder()
            .read_timeout(Duration::from_millis(40))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap(),
        base: format!("{}/ws/2", server.uri()),
    };
    let error = provider.recording(RECORDING).await.unwrap_err();
    assert_eq!(error.code, "timeout");
    assert!(error.retryable);
}
