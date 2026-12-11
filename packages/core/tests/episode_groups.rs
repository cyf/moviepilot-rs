//! Contracts for TMDB's opaque group IDs, group coordinates, and aired identities.
use moviepilot_core::{
    episode_groups::validate_selection,
    providers::{client, MetadataProvider, Tmdb},
};
use serde_json::{json, Value};
use std::time::Duration;
use wiremock::{
    matchers::{header, method, path, query_param},
    Mock, MockServer, ResponseTemplate,
};

const GROUP: &str = "5eb730dfca7ec6001f7beb51";
const TOKEN: &str = "private-episode-group-fixture-token";

fn provider(server: &MockServer) -> Tmdb {
    Tmdb {
        client: client().unwrap(),
        base: server.uri(),
        token: TOKEN.into(),
    }
}

fn summary() -> Value {
    json!({
        "id": GROUP, "name": "Story order", "description": "Episodes across aired seasons.",
        "type": 5, "group_count": 2, "episode_count": 3,
    })
}

fn catalog() -> Value {
    json!({"id":42,"results":[summary()]})
}

fn episode(id: u32, season: u32, episode: u32) -> Value {
    json!({
        "id":id, "show_id":42, "season_number":season, "episode_number":episode,
        "name":format!("Episode {id}"),"overview":"An episode overview.","air_date":"2026-03-04",
        "runtime":45,"vote_average":8.5,"still_path":"/episode.jpg",
        "crew":[{"name":"Director","job":"Director"},{"name":"Writer","job":"Writer"}],
        "guest_stars":[{"id":100,"name":"Guest","character":"A role","order":0}],
    })
}

fn details() -> Value {
    let mut first = episode(204, 2, 4);
    first["order"] = json!(99);
    let mut second = episode(103, 1, 3);
    second["order"] = json!(0);
    json!({
        "id":GROUP,"name":"Story order","description":"Episodes across aired seasons.",
        "type":5,"group_count":2,"episode_count":3,
        "groups":[
            {"id":"group-season-main","order":2,"name":"Main story","episodes":[first,second]},
            {"id":"group-season-specials","order":0,"name":"Specials","episodes":[episode(5,0,5)]},
        ],
    })
}

async fn mount_catalog(server: &MockServer, value: Value) {
    Mock::given(method("GET"))
        .and(path("/tv/42/episode_groups"))
        .and(header("Authorization", format!("Bearer {TOKEN}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(value))
        .mount(server)
        .await;
}

async fn mount_details(server: &MockServer, value: Value) {
    Mock::given(method("GET"))
        .and(path(format!("/tv/episode_group/{GROUP}")))
        .and(header("Authorization", format!("Bearer {TOKEN}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(value))
        .mount(server)
        .await;
}

#[tokio::test]
async fn group_wire_contract_is_localized_and_preserves_array_order_with_original_episode_ids() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/tv/42/episode_groups"))
        .and(query_param("language", "zh-CN"))
        .and(header("Authorization", format!("Bearer {TOKEN}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(catalog()))
        .expect(2)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/tv/episode_group/{GROUP}")))
        .and(query_param("language", "zh-CN"))
        .and(header("Authorization", format!("Bearer {TOKEN}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(details()))
        .expect(1)
        .mount(&server)
        .await;
    let tmdb = provider(&server);
    let summaries = tmdb.episode_groups(42, "zh-Hans").await.unwrap();
    assert_eq!(summaries.len(), 1);
    assert_eq!(summaries[0].id, GROUP);
    assert_eq!(summaries[0].group_type, 5);
    assert_eq!(summaries[0].season_count, 2);
    assert_eq!(summaries[0].episode_count, 3);
    let group = tmdb.episode_group(42, GROUP, "zh-Hans").await.unwrap();
    assert_eq!(group.media_id, 42);
    assert_eq!(group.id, GROUP);
    assert_eq!(
        group
            .seasons
            .iter()
            .map(|season| season.season)
            .collect::<Vec<_>>(),
        vec![2, 0]
    );
    let main = &group.seasons[0];
    assert_eq!(main.id, "group-season-main");
    assert_eq!(main.title, "Main story");
    assert_eq!(
        (
            main.episodes[0].source_season,
            main.episodes[0].source_episode
        ),
        (2, 4)
    );
    assert_eq!(
        (
            main.episodes[1].source_season,
            main.episodes[1].source_episode
        ),
        (1, 3)
    );
    assert_eq!(
        (
            main.episodes[0].episode.season,
            main.episodes[0].episode.episode
        ),
        (2, 1)
    );
    assert_eq!(
        (
            main.episodes[1].episode.season,
            main.episodes[1].episode.episode
        ),
        (2, 2)
    );
    assert_eq!(main.episodes[0].episode.id, 204);
    assert_eq!(main.episodes[1].episode.id, 103);
    assert_eq!(main.episodes[0].episode.directors, vec!["Director"]);
    assert_eq!(main.episodes[0].episode.writers, vec!["Writer"]);
    assert_eq!(main.episodes[0].episode.cast[0].id, Some(100));
    assert_eq!(
        main.episodes[0].episode.still.as_deref(),
        Some("https://image.tmdb.org/t/p/w1280/episode.jpg")
    );
    assert_eq!(group.seasons[1].episodes[0].episode.season, 0);
    assert_eq!(group.seasons[1].episodes[0].episode.episode, 1);
    assert!(!serde_json::to_string(&group).unwrap().contains(TOKEN));
}

#[tokio::test]
async fn default_aired_season_parsing_keeps_the_original_numbers_and_rich_metadata() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/tv/42/season/2"))
        .and(query_param("language", "en-US"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id":4202,"season_number":2,"name":"Season 2","episodes":[episode(204,2,4)]
        })))
        .expect(1)
        .mount(&server)
        .await;
    let aired = provider(&server).season(42, 2, "en").await.unwrap();
    assert_eq!(aired.id, 4202);
    assert_eq!(aired.episodes[0].id, 204);
    assert_eq!(
        (aired.episodes[0].season, aired.episodes[0].episode),
        (2, 4)
    );
    assert_eq!(aired.episodes[0].directors, vec!["Director"]);
    assert_eq!(aired.episodes[0].cast[0].name, "Guest");
}

#[tokio::test]
async fn empty_catalog_is_valid_and_foreign_group_selection_does_not_request_the_group() {
    let server = MockServer::start().await;
    mount_catalog(&server, json!({"id":42,"results":[]})).await;
    let tmdb = provider(&server);
    assert!(tmdb.episode_groups(42, "en").await.unwrap().is_empty());
    assert_eq!(
        tmdb.episode_group(42, GROUP, "en").await.unwrap_err().code,
        "episode_group_foreign"
    );
    assert!(server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .all(|request| request.url.path() == "/tv/42/episode_groups"));
}

#[tokio::test]
async fn malformed_catalogs_wrong_series_duplicate_groups_and_limits_are_rejected() {
    let server = MockServer::start().await;
    let mut wrong_show = catalog();
    wrong_show["id"] = json!(43);
    let mut duplicate = catalog();
    duplicate["results"].as_array_mut().unwrap().push(summary());
    let mut oversized = catalog();
    oversized["results"][0]["episode_count"] = json!(10_001);
    let mut invalid_count = catalog();
    invalid_count["results"][0]["group_count"] = json!(-1);
    let mut invalid_id = catalog();
    invalid_id["results"][0]["id"] = json!(42);
    let mut too_many = catalog();
    too_many["results"] = json!((0..129)
        .map(|number| {
            let mut row = summary();
            row["id"] = json!(format!("group-{number}"));
            row
        })
        .collect::<Vec<_>>());
    let mut deep = catalog();
    let mut nested = json!(true);
    for _ in 0..34 {
        nested = json!({"nested":nested});
    }
    deep["unrelated"] = nested;
    for value in [
        wrong_show,
        duplicate,
        oversized,
        invalid_count,
        invalid_id,
        too_many,
        deep,
        json!({"id":42,"results":null}),
    ] {
        server.reset().await;
        mount_catalog(&server, value).await;
        assert_eq!(
            provider(&server)
                .episode_groups(42, "en")
                .await
                .unwrap_err()
                .code,
            "episode_group_response"
        );
    }
}

#[tokio::test]
async fn malformed_group_details_never_reinterpret_or_truncate_episode_identities() {
    let server = MockServer::start().await;
    let mut wrong_group = details();
    wrong_group["id"] = json!("another-group");
    let mut duplicate_season = details();
    duplicate_season["groups"][1]["order"] = json!(2);
    let mut duplicate_season_id = details();
    duplicate_season_id["groups"][1]["id"] = json!("group-season-main");
    let mut duplicate_episode = details();
    duplicate_episode["groups"][0]["episodes"][1]["id"] = json!(204);
    let mut duplicate_coordinate = details();
    duplicate_coordinate["groups"][0]["episodes"][1]["season_number"] = json!(2);
    duplicate_coordinate["groups"][0]["episodes"][1]["episode_number"] = json!(4);
    let mut invalid_date = details();
    invalid_date["groups"][0]["episodes"][0]["air_date"] = json!("2026-02-30");
    let mut invalid_number = details();
    invalid_number["groups"][0]["episodes"][0]["episode_number"] = json!(0);
    let mut invalid_season = details();
    invalid_season["groups"][0]["order"] = json!(100);
    let mut missing_id = details();
    missing_id["groups"][0]["episodes"][0]["id"] = Value::Null;
    let mut invalid_rating = details();
    invalid_rating["groups"][0]["episodes"][0]["vote_average"] = json!(100);
    let mut mismatched_count = details();
    mismatched_count["episode_count"] = json!(4);
    let mut incomplete = details();
    incomplete["groups"][0]["episodes"]
        .as_array_mut()
        .unwrap()
        .pop();
    for value in [
        wrong_group,
        duplicate_season,
        duplicate_season_id,
        duplicate_episode,
        duplicate_coordinate,
        invalid_date,
        invalid_number,
        invalid_season,
        missing_id,
        invalid_rating,
        mismatched_count,
        incomplete,
    ] {
        server.reset().await;
        mount_catalog(&server, catalog()).await;
        mount_details(&server, value).await;
        assert_eq!(
            provider(&server)
                .episode_group(42, GROUP, "en")
                .await
                .unwrap_err()
                .code,
            "episode_group_response"
        );
    }
}

#[tokio::test]
async fn explicit_cross_show_group_or_episode_ids_are_rejected_and_legacy_omission_is_supported() {
    let server = MockServer::start().await;
    let mut wrong_show = details();
    wrong_show["show_id"] = json!(43);
    let mut wrong_episode = details();
    wrong_episode["groups"][0]["episodes"][0]["show_id"] = json!(43);
    for value in [wrong_show, wrong_episode] {
        server.reset().await;
        mount_catalog(&server, catalog()).await;
        mount_details(&server, value).await;
        assert_eq!(
            provider(&server)
                .episode_group(42, GROUP, "en")
                .await
                .unwrap_err()
                .code,
            "episode_group_foreign"
        );
    }
    server.reset().await;
    mount_catalog(&server, catalog()).await;
    let mut legacy = details();
    for season in legacy["groups"].as_array_mut().unwrap() {
        for episode in season["episodes"].as_array_mut().unwrap() {
            episode.as_object_mut().unwrap().remove("show_id");
        }
    }
    mount_details(&server, legacy).await;
    assert_eq!(
        provider(&server)
            .episode_group(42, GROUP, "en")
            .await
            .unwrap()
            .seasons
            .len(),
        2
    );
}

#[tokio::test]
async fn count_changes_between_membership_and_details_are_reviewed_instead_of_silently_accepted() {
    let server = MockServer::start().await;
    let mut changed_catalog = catalog();
    changed_catalog["results"][0]["episode_count"] = json!(4);
    mount_catalog(&server, changed_catalog).await;
    mount_details(&server, details()).await;
    assert_eq!(
        provider(&server)
            .episode_group(42, GROUP, "en")
            .await
            .unwrap_err()
            .code,
        "episode_group_response"
    );
}

#[tokio::test]
async fn invalid_selections_are_refused_before_any_provider_request() {
    let server = MockServer::start().await;
    let tmdb = provider(&server);
    assert!(validate_selection(None).is_ok());
    for group in [
        "",
        "../secret",
        "group/id",
        "group?token=private",
        "group#fragment",
        " grouped ",
        "非原生标识",
    ] {
        assert_eq!(
            validate_selection(Some(group)).unwrap_err().code,
            "episode_group_validation"
        );
        assert_eq!(
            tmdb.episode_group(42, group, "en").await.unwrap_err().code,
            "episode_group_validation"
        );
    }
    assert!(validate_selection(Some(&"x".repeat(129))).is_err());
    assert_eq!(
        tmdb.episode_groups(0, "en").await.unwrap_err().code,
        "episode_group_validation"
    );
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn oversized_response_bodies_and_missing_group_seasons_are_rejected() {
    let server = MockServer::start().await;
    Mock::given(path("/tv/42/episode_groups"))
        .respond_with(ResponseTemplate::new(200).set_body_string("x".repeat(4 * 1024 * 1024 + 1)))
        .mount(&server)
        .await;
    assert_eq!(
        provider(&server)
            .episode_groups(42, "en")
            .await
            .unwrap_err()
            .code,
        "metadata_limit"
    );
    server.reset().await;
    mount_catalog(&server, catalog()).await;
    let mut value = details();
    value.as_object_mut().unwrap().remove("groups");
    mount_details(&server, value).await;
    assert_eq!(
        provider(&server)
            .episode_group(42, GROUP, "en")
            .await
            .unwrap_err()
            .code,
        "episode_group_response"
    );
}

#[tokio::test]
async fn authentication_and_timeouts_are_actionable_and_do_not_expose_tokens() {
    let server = MockServer::start().await;
    Mock::given(path("/tv/42/episode_groups"))
        .respond_with(ResponseTemplate::new(401).set_body_string(format!("rejected {TOKEN}")))
        .expect(1)
        .mount(&server)
        .await;
    let error = provider(&server)
        .episode_groups(42, "en")
        .await
        .unwrap_err();
    assert_eq!(error.code, "authentication");
    assert!(!error.to_string().contains(TOKEN));
    server.reset().await;
    Mock::given(path("/tv/42/episode_groups"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_delay(Duration::from_millis(100))
                .set_body_json(catalog()),
        )
        .expect(3)
        .mount(&server)
        .await;
    let mut tmdb = provider(&server);
    tmdb.client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_millis(20))
        .build()
        .unwrap();
    let error = tmdb.episode_groups(42, "en").await.unwrap_err();
    assert_eq!(error.code, "timeout");
    assert!(error.retryable);
    assert!(!error.to_string().contains(TOKEN));
}
