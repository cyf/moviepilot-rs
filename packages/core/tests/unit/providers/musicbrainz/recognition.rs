use super::*;
use serde_json::json;
use wiremock::{
    matchers::{method, path, query_param},
    Mock, MockServer, ResponseTemplate,
};

const GROUP: &str = "33333333-3333-4333-8333-333333333333";
const ARTIST: &str = "77777777-7777-4777-8777-777777777777";
const RELEASE: &str = "22222222-2222-4222-8222-222222222222";
const OTHER: &str = "99999999-9999-4999-8999-999999999999";
const TRACK: &str = "44444444-4444-4444-8444-444444444444";
const RECORDING: &str = "11111111-1111-4111-8111-111111111111";

fn group() -> Value {
    json!({"id":GROUP,"title":"Fixture Album 夜曲","first-release-date":"1999-02-03",
            "primary-type":"Album","artist-credit":[{"name":"Group artist","artist":{"id":ARTIST,"name":"Group artist"}}]})
}

fn release(id: &str, expanded_group: bool) -> Value {
    json!({"id":id,"title":"Fixture Edition 日本版","date":"2026-01-01","country":"JP",
    "artist-credit":[{"name":"Edition artist","artist":{"id":ARTIST,"name":"Edition artist"}}],
    "release-group":if expanded_group {group()} else {json!({"id":GROUP})},
    "media":[{"position":1,"format":"CD","track-count":1,"tracks":[{
        "id":TRACK,"position":1,"number":"A1","title":"Track 夜曲","length":120000,
        "recording":{"id":RECORDING,"first-release-date":"1999-02-03","isrcs":["USAAA2600001"]}
    }]}]})
}

fn provider(server: &MockServer) -> MusicBrainz {
    MusicBrainz {
        client: crate::providers::client().unwrap(),
        base: format!("{}/ws/2", server.uri()),
    }
}

async fn detail(server: &MockServer, id: &str, body: Value) {
    Mock::given(method("GET"))
        .and(path(format!("/ws/2/release/{id}")))
        .and(query_param("inc", RELEASE_INCLUDES))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .expect(1)
        .mount(server)
        .await;
}

#[tokio::test]
async fn explicit_edition_uses_exact_release_and_preserves_normalized_metadata() {
    let server = MockServer::start().await;
    detail(&server, RELEASE, release(RELEASE, true)).await;
    Mock::given(path("/ws/2/artist"))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&server)
        .await;
    Mock::given(path("/ws/2/release-group"))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&server)
        .await;
    let result = provider(&server)
        .recognition_editions(
            &BatchCatalogQuery {
                release_id: Some(RELEASE.into()),
                group_id: Some(GROUP.into()),
                album: Some("Must not search".into()),
                ..Default::default()
            },
            &AtomicBool::new(false),
        )
        .await
        .unwrap();
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].album.id, GROUP);
    assert_eq!(result[0].album.artist_name, "Group artist");
    assert_eq!(result[0].release_id.as_deref(), Some(RELEASE));
    assert_eq!(
        result[0]
            .selected_release
            .as_ref()
            .unwrap()
            .artist_name
            .as_deref(),
        Some("Edition artist")
    );
    assert_eq!(result[0].tracks[0].recording_id.as_deref(), Some(RECORDING));
    assert_eq!(result[0].tracks[0].number, "A1");
    assert_eq!(result[0].tracks[0].artist_name, "Edition artist");
    let metadata = result[0].tracks[0].metadata.as_ref().unwrap();
    assert_eq!(metadata.total_tracks, Some(1));
    assert_eq!(metadata.original_date.as_deref(), Some("1999-02-03"));
    assert_eq!(metadata.isrcs, ["USAAA2600001"]);
    assert!(result[0].tracks_complete);
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
}

#[tokio::test]
async fn group_search_deduplicates_editions_and_fetches_missing_group_once() {
    let server = MockServer::start().await;
    Mock::given(path("/ws/2/release"))
            .and(query_param("query", format!("rgid:{GROUP}")))
            .and(query_param("limit", "25"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"count":3,"offset":0,
                "releases":[{"id":RELEASE,"score":"100"},{"id":RELEASE,"score":"99"},{"id":OTHER,"score":"95"}]})))
            .expect(1).mount(&server).await;
    detail(&server, RELEASE, release(RELEASE, false)).await;
    detail(&server, OTHER, release(OTHER, false)).await;
    Mock::given(path(format!("/ws/2/release-group/{GROUP}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(group()))
        .expect(1)
        .mount(&server)
        .await;
    let result = provider(&server)
        .recognition_editions(
            &BatchCatalogQuery {
                group_id: Some(GROUP.into()),
                titles: vec!["Ignored title".into()],
                ..Default::default()
            },
            &AtomicBool::new(false),
        )
        .await
        .unwrap();
    assert_eq!(result.len(), 2);
    assert_eq!(result[0].release_id.as_deref(), Some(RELEASE));
    assert_eq!(result[1].release_id.as_deref(), Some(OTHER));
    assert_eq!(result[1].album.artist_name, "Group artist");
    assert_eq!(server.received_requests().await.unwrap().len(), 4);
}

#[tokio::test]
async fn album_and_representative_recording_searches_merge_before_five_details() {
    let server = MockServer::start().await;
    let ids = (1..=6)
        .map(|index| format!("{index:08x}-2222-4222-8222-222222222222"))
        .collect::<Vec<_>>();
    let rows = ids
        .iter()
        .map(|id| json!({"id":id,"score":"100"}))
        .collect::<Vec<_>>();
    for query in [
        "release:\"Album\" AND artist:\"Artist\"",
        "release:\"Album\"",
    ] {
        Mock::given(path("/ws/2/release"))
            .and(query_param("query", query))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"count":6,"offset":0,"releases":rows})),
            )
            .expect(1)
            .mount(&server)
            .await;
    }
    Mock::given(path("/ws/2/recording"))
            .and(query_param("query", "(recording:\"First\" OR recording:\"Second\" OR recording:\"Third\") AND artist:\"Artist\""))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"count":1,"offset":0,
                "recordings":[{"id":RECORDING,"score":"100","releases":[{"id":ids[4]}]}]})))
            .expect(1).mount(&server).await;
    for id in ids.iter().take(5) {
        detail(&server, id, release(id, true)).await;
    }
    Mock::given(path(format!("/ws/2/release/{}", ids[5])))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&server)
        .await;
    let result = provider(&server)
        .recognition_editions(
            &BatchCatalogQuery {
                album: Some("Album".into()),
                artist: Some("Artist".into()),
                titles: vec![
                    "First".into(),
                    "Second".into(),
                    "Third".into(),
                    "Fourth".into(),
                ],
                ..Default::default()
            },
            &AtomicBool::new(false),
        )
        .await
        .unwrap();
    assert_eq!(result.len(), 5);
    assert_eq!(result[0].release_id.as_deref(), Some(ids[4].as_str()));
    assert_eq!(server.received_requests().await.unwrap().len(), 8);
}

#[tokio::test]
async fn required_detail_and_cross_identity_errors_never_return_partial_candidates() {
    let server = MockServer::start().await;
    Mock::given(path("/ws/2/release"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"count":2,"offset":0,
                "releases":[{"id":RELEASE},{"id":OTHER}]})),
        )
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path(format!("/ws/2/release/{RELEASE}")))
        .and(query_param("inc", RELEASE_INCLUDES))
        .respond_with(ResponseTemplate::new(200).set_body_json(release(RELEASE, true)))
        .expect(2)
        .mount(&server)
        .await;
    Mock::given(path(format!("/ws/2/release/{OTHER}")))
        .respond_with(ResponseTemplate::new(404).set_body_string("private error"))
        .expect(1)
        .mount(&server)
        .await;
    let error = provider(&server)
        .recognition_editions(
            &BatchCatalogQuery {
                group_id: Some(GROUP.into()),
                ..Default::default()
            },
            &AtomicBool::new(false),
        )
        .await
        .unwrap_err();
    assert_eq!(error.code, "music_not_found");
    assert!(!error.message.contains("private error"));
    let error = provider(&server)
        .recognition_editions(
            &BatchCatalogQuery {
                release_id: Some(RELEASE.into()),
                group_id: Some(OTHER.into()),
                ..Default::default()
            },
            &AtomicBool::new(false),
        )
        .await
        .unwrap_err();
    assert_eq!(error.code, "music_response");
}

#[tokio::test]
async fn retry_attempts_and_pacing_waits_obey_the_same_budget() {
    let server = MockServer::start().await;
    Mock::given(path("/ws/2/release"))
        .respond_with(ResponseTemplate::new(503))
        .expect(2)
        .mount(&server)
        .await;
    let flag = AtomicBool::new(false);
    let mut budget = RequestBudget::new(&flag);
    budget.remaining = 2;
    let error = provider(&server)
        .json_with_budget("release", &[], Some(&mut budget))
        .await
        .unwrap_err();
    assert_eq!(error.code, "music_recognition_budget");
    assert_eq!(budget.remaining, 0);
    let pace_lock = NEXT_REQUEST.lock().await;
    budget.remaining = 8;
    budget.deadline = Instant::now() + Duration::from_millis(30);
    let error = provider(&server)
        .json_with_budget("release", &[], Some(&mut budget))
        .await
        .unwrap_err();
    assert_eq!(error.code, "music_recognition_budget");
    assert_eq!(
        budget.remaining, 8,
        "waiting for pacing is not an HTTP attempt"
    );
    drop(pace_lock);
}

#[tokio::test]
async fn cancellation_stops_inflight_reads_and_preflight_makes_no_request() {
    let server = MockServer::start().await;
    let flag = std::sync::Arc::new(AtomicBool::new(false));
    let cancelled = flag.clone();
    Mock::given(path(format!("/ws/2/release/{RELEASE}")))
        .respond_with(move |_: &wiremock::Request| {
            cancelled.store(true, Ordering::Relaxed);
            ResponseTemplate::new(200)
                .set_body_json(release(RELEASE, true))
                .set_delay(Duration::from_secs(5))
        })
        .expect(1)
        .mount(&server)
        .await;
    let query = BatchCatalogQuery {
        release_id: Some(RELEASE.into()),
        ..Default::default()
    };
    let error = provider(&server)
        .recognition_editions(&query, &flag)
        .await
        .unwrap_err();
    assert_eq!(error.code, "cancelled");
    assert_eq!(
        provider(&server)
            .recognition_editions(&query, &flag)
            .await
            .unwrap_err()
            .code,
        "cancelled"
    );
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
}

#[test]
fn query_plans_escape_literals_and_bounds_do_not_hide_bad_extra_hints() {
    let query = BatchCatalogQuery {
        album: Some("A\" OR release:*".into()),
        artist: Some("B\\C".into()),
        titles: vec![
            "First".into(),
            "first".into(),
            "Second".into(),
            "Third".into(),
        ],
        ..Default::default()
    }
    .normalized()
    .unwrap();
    assert_eq!(query.titles, ["First", "Second", "Third"]);
    assert_eq!(
        query.searches()[0].1,
        "release:\"A\\\" OR release:*\" AND artist:\"B\\\\C\""
    );
    let mut invalid = query;
    invalid.titles.push("ignored\ncontrol".into());
    assert_eq!(
        invalid.normalized().unwrap_err().code,
        "music_recognition_query"
    );
    let mut candidates = Vec::new();
    assert_eq!(
        merge_search(
            &mut candidates,
            &mut HashMap::new(),
            "release",
            &json!({"count":26,"offset":0,"releases":vec![json!({"id":RELEASE});26]})
        )
        .unwrap_err()
        .code,
        "music_response"
    );
}
