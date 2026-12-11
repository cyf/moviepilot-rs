use moviepilot_core::{
    music::{MusicContributorRole, MusicRelease, MusicTrack},
    providers::{client, MusicBrainz, MusicMetadataProvider},
};
use serde_json::{json, Value};
use wiremock::{
    matchers::{path, query_param},
    Mock, MockServer, ResponseTemplate,
};

const GROUP: &str = "11111111-1111-4111-8111-111111111111";
const RELEASE: &str = "22222222-2222-4222-8222-222222222222";
const TRACK: &str = "33333333-3333-4333-8333-333333333333";
const ARTIST: &str = "44444444-4444-4444-8444-444444444444";

fn credits(name: &str) -> Value {
    json!([{"name":name,"artist":{"id":ARTIST,"name":name}}])
}

fn medium(position: u32, track_id: &str) -> Value {
    json!({"position":position,"format":"CD","track-count":1,"tracks":[{
        "id":track_id,"position":1,"number":"1","title":"Track 夜曲",
        "artist-credit":credits("Track artist"),"length":120000
    }]})
}

async fn details(
    release: Value,
) -> moviepilot_core::Result<moviepilot_core::music::MusicAlbumDetails> {
    let server = MockServer::start().await;
    Mock::given(path(format!("/ws/2/release-group/{GROUP}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id":GROUP,"title":"Album 夜曲","artist-credit":credits("Group artist"),
            "first-release-date":"2001"
        })))
        .mount(&server)
        .await;
    Mock::given(path(format!("/ws/2/release/{RELEASE}")))
        .and(query_param("inc", "recordings+artist-credits+release-groups+isrcs+recording-level-rels+work-rels+work-level-rels+artist-rels"))
        .respond_with(ResponseTemplate::new(200).set_body_json(release))
        .mount(&server)
        .await;
    MusicBrainz {
        client: client().unwrap(),
        base: format!("{}/ws/2", server.uri()),
    }
    .album_edition(GROUP, RELEASE)
    .await
}

fn release() -> Value {
    json!({"id":RELEASE,"title":"Edition 日本版","date":"2026-01-01",
        "release-group":{"id":GROUP},"media":[medium(1, TRACK)]})
}

#[tokio::test]
async fn exact_edition_credits_and_disc_count_remain_distinct_from_group_and_track() {
    let mut edition = release();
    edition["artist-credit"] = json!([
        {"name":"Edition artist","artist":{"id":ARTIST,"name":"Edition artist"},"joinphrase":" feat. "},
        {"name":"合作艺人","artist":{"id":GROUP,"name":"合作艺人"}}
    ]);
    edition["media"]
        .as_array_mut()
        .unwrap()
        .push(medium(2, GROUP));
    let found = details(edition).await.unwrap();
    assert_eq!(found.album.artist_name, "Group artist");
    assert_eq!(found.tracks[0].artist_name, "Track artist");
    let selected = found.selected_release.unwrap();
    assert_eq!(
        selected.artist_name.as_deref(),
        Some("Edition artist feat. 合作艺人")
    );
    assert_eq!(
        selected.artist_names.unwrap(),
        ["Edition artist", "合作艺人"]
    );
    assert_eq!(selected.disc_count, Some(2));
    assert_eq!(selected.date.as_deref(), Some("2026-01-01"));
    assert_eq!(found.album.release_date.as_deref(), Some("2001"));
}

#[tokio::test]
async fn missing_edition_credits_and_sparse_media_do_not_invent_group_artist_or_disc_total() {
    let mut edition = release();
    edition["media"] = json!([medium(2, TRACK)]);
    let found = details(edition).await.unwrap();
    assert_eq!(found.album.artist_name, "Group artist");
    assert_eq!(found.tracks[0].disc_number, 2);
    let selected = found.selected_release.unwrap();
    assert!(selected.artist_name.is_none());
    assert!(selected.artist_names.is_none());
    assert!(selected.disc_count.is_none());
}

#[tokio::test]
async fn repeated_or_zero_medium_positions_fail_instead_of_supplying_false_naming_facts() {
    for media in [
        vec![medium(1, TRACK), medium(1, GROUP)],
        vec![medium(0, TRACK)],
    ] {
        let mut edition = release();
        edition["media"] = json!(media);
        assert_eq!(details(edition).await.unwrap_err().code, "music_response");
    }
}

#[test]
fn legacy_saved_edition_snapshots_keep_new_facts_unknown() {
    let edition: MusicRelease = serde_json::from_value(json!({
        "id":RELEASE,"title":"Saved edition","date":null,"country":null,
        "status":null,"packaging":null,"formats":[],"track_count":null,"cover":null
    }))
    .unwrap();
    assert!(edition.artist_name.is_none());
    assert!(edition.artist_names.is_none());
    assert!(edition.disc_count.is_none());
    assert!(edition.artist_credits.is_none());
    let track: MusicTrack = serde_json::from_value(json!({
        "id":TRACK,"recording_id":null,"title":"Legacy","number":"1",
        "disc_number":1,"position":1,"artist_name":"Legacy credit","length_seconds":null
    }))
    .unwrap();
    assert!(track.metadata.is_none());
}

#[tokio::test]
async fn track_totals_dates_and_isrcs_come_only_from_the_selected_medium_and_recording() {
    let mut edition = release();
    edition["media"][0]["track-count"] = json!(12);
    edition["media"][0]["tracks"][0]["recording"] = json!({
        "id":ARTIST,"first-release-date":"1996-02-29",
        "isrcs":["GB1AB9600001","USABC2600123","GB1AB9600001"]
    });
    edition["media"]
        .as_array_mut()
        .unwrap()
        .push(medium(2, GROUP));
    let found = details(edition).await.unwrap();
    let facts = found.tracks[0].metadata.as_ref().unwrap();
    assert_eq!(facts.total_tracks, Some(12));
    assert_eq!(facts.original_date.as_deref(), Some("1996-02-29"));
    assert_eq!(facts.isrcs, ["GB1AB9600001", "USABC2600123"]);
    assert_eq!(
        found.selected_release.as_ref().unwrap().track_count,
        Some(13)
    );
    assert_eq!(
        found.selected_release.as_ref().unwrap().date.as_deref(),
        Some("2026-01-01")
    );
    let second = found.tracks[1].metadata.as_ref().unwrap();
    assert_eq!(second.total_tracks, Some(1));
    assert!(second.original_date.is_none());
    assert!(second.isrcs.is_empty());
    assert_eq!(found.album.release_date.as_deref(), Some("2001"));
}

#[tokio::test]
async fn structured_artist_credits_preserve_collaborations_and_exact_separators() {
    let mut edition = release();
    let exact = json!([
        {"name":"AC/DC & Friends","artist":{"id":ARTIST,"name":"AC/DC","sort-name":"AC/DC"},"joinphrase":" presents "},
        {"name":"合唱团","artist":{"id":GROUP,"name":"合唱团","sort-name":"合唱团"},"joinphrase":""}
    ]);
    edition["artist-credit"] = exact.clone();
    edition["media"][0]["tracks"][0]["artist-credit"] = Value::Null;
    edition["media"][0]["tracks"][0]["recording"] = json!({"id":ARTIST,"artist-credit":exact});
    let found = details(edition).await.unwrap();
    let credits = &found.tracks[0].metadata.as_ref().unwrap().artist_credits;
    assert_eq!(credits.len(), 2);
    assert_eq!(credits[0].name, "AC/DC & Friends");
    assert_eq!(credits[0].sort_name.as_deref(), Some("AC/DC"));
    assert_eq!(credits[0].joinphrase, " presents ");
    assert_eq!(credits[1].joinphrase, "");
    assert_eq!(credits[1].id.as_deref(), Some(GROUP));
    assert_eq!(
        found
            .selected_release
            .as_ref()
            .unwrap()
            .artist_credits
            .as_ref()
            .unwrap(),
        credits
    );
}

#[tokio::test]
async fn explicit_track_credits_win_and_release_group_credits_are_never_recording_facts() {
    let mut edition = release();
    edition["artist-credit"] = credits("Edition artist");
    edition["media"][0]["tracks"][0]["recording"] =
        json!({"id":ARTIST,"artist-credit":credits("Recording artist")});
    let found = details(edition.clone()).await.unwrap();
    assert_eq!(
        found.tracks[0].metadata.as_ref().unwrap().artist_credits[0].name,
        "Track artist"
    );
    edition["media"][0]["tracks"][0]["artist-credit"] = Value::Null;
    edition["media"][0]["tracks"][0]["recording"] = json!({"id":ARTIST});
    let found = details(edition).await.unwrap();
    assert!(found.tracks[0]
        .metadata
        .as_ref()
        .unwrap()
        .artist_credits
        .is_empty());
}

#[tokio::test]
async fn classical_roles_are_recording_scoped_and_work_composers_do_not_replace_performers() {
    let mut edition = release();
    edition["media"][0]["tracks"][0]["recording"] = json!({"id":ARTIST,"relations":[
        {"type":"performance","work":{"relations":[
            {"type":"composer","target-credit":"作曲者原名","artist":{"id":GROUP,"name":"Canonical composer"}},
            {"type":"lyricist","artist":{"id":ARTIST,"name":"Lyricist"}}
        ]}},
        {"type":"conductor","artist":{"id":ARTIST,"name":"Conductor"}},
        {"type":"performer","artist":{"id":ARTIST,"name":"Choir","type":"Choir"}},
        {"type":"instrument","attributes":["piano","guest","piano"],"artist":{"id":ARTIST,"name":"A / B & C"}},
        {"type":"vocal","attributes":[],"artist":{"id":ARTIST,"name":"Vocalist"}},
        {"type":"producer","artist":{"id":ARTIST,"name":"Producer"}},
        {"type":"engineer","artist":{"id":ARTIST,"name":"Engineer"}},
        {"type":"composer","artist":{"id":ARTIST,"name":"Unscoped composer"}}
    ]});
    edition["media"]
        .as_array_mut()
        .unwrap()
        .push(medium(2, GROUP));
    let found = details(edition).await.unwrap();
    let contributors = &found.tracks[0].metadata.as_ref().unwrap().contributors;
    assert_eq!(contributors.len(), 5);
    assert_eq!(contributors[0].role, MusicContributorRole::Composer);
    assert_eq!(contributors[0].name, "作曲者原名");
    assert_eq!(contributors[1].role, MusicContributorRole::Conductor);
    assert_eq!(contributors[2].role, MusicContributorRole::Orchestra);
    assert_eq!(contributors[3].role, MusicContributorRole::Performer);
    assert_eq!(contributors[3].name, "A / B & C");
    assert_eq!(contributors[3].attributes, ["piano", "guest"]);
    assert_eq!(contributors[4].attributes, ["vocal"]);
    assert!(found.tracks[1]
        .metadata
        .as_ref()
        .unwrap()
        .contributors
        .is_empty());
}

#[tokio::test]
async fn malformed_recording_facts_fail_before_any_metadata_can_be_reviewed() {
    for recording in [
        json!({"id":ARTIST,"first-release-date":"1900-02-29"}),
        json!({"id":ARTIST,"isrcs":["GB-ABC-26-00123"]}),
        json!({"id":ARTIST,"isrcs":"USABC2600123"}),
        json!({"id":ARTIST,"relations":"unbounded raw text"}),
        json!({"id":ARTIST,"relations":[{"type":"conductor","artist":{"id":"foreign-id","name":"Conductor"}}]}),
        json!({"id":ARTIST,"artist-credit":[{"name":"Bad\nCredit"}]}),
    ] {
        let mut edition = release();
        edition["media"][0]["tracks"][0]["artist-credit"] = Value::Null;
        edition["media"][0]["tracks"][0]["recording"] = recording;
        assert_eq!(details(edition).await.unwrap_err().code, "music_response");
    }
}
