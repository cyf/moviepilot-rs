use moviepilot_core::{
    commands::CommandRequest,
    models::*,
    providers::{client, CatalogProvider, Tmdb},
    vault::Vault,
    Engine, Result,
};
use serde_json::{json, Value};
use std::sync::Arc;
use wiremock::{
    matchers::{header, method, path, query_param},
    Mock, MockServer, ResponseTemplate,
};

fn provider(server: &MockServer) -> Tmdb {
    Tmdb {
        client: client().unwrap(),
        base: server.uri(),
        token: "isolated-person-token".into(),
    }
}
fn person(id: u32) -> Value {
    json!({"id":id,"name":"演员 & Person","original_name":"Original name","known_for_department":"Acting","profile_path":"/portrait.jpg","known_for":[
        {"id":1,"media_type":"movie","title":"电影","release_date":"2026-01-01"},
        {"id":1,"media_type":"tv","name":"剧集","first_air_date":"2025-01-01"},
        {"id":1,"media_type":"movie","title":"Duplicate"},
        {"adult":true},{"media_type":"other"}
    ]})
}
fn results(rows: Vec<Value>) -> Value {
    json!({"page":1,"total_pages":1,"total_results":rows.len(),"results":rows})
}

#[tokio::test]
async fn names_are_encoded_localized_authenticated_and_summaries_keep_distinct_media_kinds() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/search/person"))
        .and(header("Authorization", "Bearer isolated-person-token"))
        .and(query_param("query", "演员 & Person"))
        .and(query_param("language", "zh-CN"))
        .and(query_param("include_adult", "false"))
        .and(query_param("page", "2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"page":2,"total_pages":800,"total_results":16000,"results":[person(7),person(7),{"adult":true}]})))
        .expect(1)
        .mount(&server)
        .await;
    let page = provider(&server)
        .search_people("  演员 & Person  ", 2, "zh-Hans")
        .await
        .unwrap();
    assert_eq!(page.page, 2);
    assert_eq!(page.total_pages, 500);
    assert_eq!(page.total_results, 16000);
    assert_eq!(page.items.len(), 1);
    let item = &page.items[0];
    assert_eq!(item.id, 7);
    assert_eq!(item.original_name, "Original name");
    assert_eq!(item.department, "Acting");
    assert_eq!(item.known_for.len(), 2);
    assert_eq!(item.known_for[0].kind, "movie");
    assert_eq!(item.known_for[1].kind, "tv");
    assert!(item.profile.as_ref().unwrap().ends_with("/portrait.jpg"));
    assert!(!serde_json::to_string(&page)
        .unwrap()
        .contains("isolated-person-token"));
}

#[tokio::test]
async fn empty_person_query_uses_tmdb_popular_people_without_a_search_term() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/person/popular"))
        .and(header("Authorization", "Bearer isolated-person-token"))
        .and(query_param("language", "en-US"))
        .and(query_param("include_adult", "false"))
        .and(query_param("page", "1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(results(vec![person(7)])))
        .expect(1)
        .mount(&server)
        .await;

    let page = provider(&server).search_people("", 1, "en").await.unwrap();
    assert_eq!(page.page, 1);
    assert_eq!(page.total_results, 1);
    assert_eq!(page.items[0].id, 7);
}

#[tokio::test]
async fn malformed_pages_and_people_fail_without_returning_partial_results() {
    let server = MockServer::start().await;
    let tmdb = provider(&server);
    for data in [
        json!({"page":2,"total_pages":2,"total_results":2,"results":[]}),
        json!({"page":1,"total_pages":0,"total_results":1,"results":[]}),
        json!({"page":1,"total_pages":1,"total_results":0,"results":[person(7)]}),
        json!({"page":1,"total_pages":1,"total_results":1,"results":null}),
        json!({"page":1,"total_pages":1,"total_results":1,"results":[person(7),person(8)]}),
        results(vec![person(7), json!({"id":0,"name":"Invalid"})]),
        results(vec![json!({"id":7,"name":" "})]),
        results(vec![json!({"id":7,"name":"bad\nname"})]),
        results(vec![json!({"id":7,"name":"人".repeat(301)})]),
        results(vec![json!({"id":7,"name":"Person","original_name":false})]),
        results(vec![json!({"id":7,"name":"Person","known_for":{}})]),
        results(vec![
            json!({"id":7,"name":"Person","known_for":[{"media_type":"movie","id":1}]}),
        ]),
        results(vec![
            json!({"id":7,"name":"Person","known_for":vec![json!({"adult":true});21]}),
        ]),
        results(vec![person(7); 101]),
    ] {
        server.reset().await;
        Mock::given(path("/search/person"))
            .respond_with(ResponseTemplate::new(200).set_body_json(data))
            .mount(&server)
            .await;
        assert_eq!(
            tmdb.search_people("Person", 1, "en")
                .await
                .unwrap_err()
                .code,
            "metadata_response"
        );
    }
}

#[tokio::test]
async fn empty_results_optional_fields_and_safe_portraits_remain_usable() {
    let server = MockServer::start().await;
    let tmdb = provider(&server);
    for portrait in [
        "//unsafe.test/portrait.jpg",
        "https://unsafe.test/portrait.jpg",
        "/../portrait.jpg",
    ] {
        server.reset().await;
        Mock::given(path("/search/person"))
            .respond_with(ResponseTemplate::new(200).set_body_json(results(vec![
                json!({"id":7,"name":"Person","profile_path":portrait}),
            ])))
            .mount(&server)
            .await;
        let page = tmdb.search_people("Person", 1, "en").await.unwrap();
        assert!(page.items[0].profile.is_none());
        assert!(page.items[0].original_name.is_empty());
        assert!(page.items[0].department.is_empty());
        assert!(page.items[0].known_for.is_empty());
    }
    server.reset().await;
    Mock::given(path("/search/person"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"page":1,"total_pages":0,"total_results":0,"results":[]})),
        )
        .mount(&server)
        .await;
    assert!(tmdb
        .search_people("Unknown", 1, "en")
        .await
        .unwrap()
        .items
        .is_empty());
    server.reset().await;
    Mock::given(path("/search/person"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(results(vec![json!({"adult":true})])),
        )
        .mount(&server)
        .await;
    assert!(tmdb
        .search_people("Person", 1, "en")
        .await
        .unwrap()
        .items
        .is_empty());
}

#[tokio::test]
async fn authentication_redirect_size_and_deadline_failures_keep_private_bodies_out_of_errors() {
    let server = MockServer::start().await;
    let mut tmdb = provider(&server);
    for (response, code) in [
        (
            ResponseTemplate::new(401).set_body_string("isolated-person-token"),
            "authentication",
        ),
        (
            ResponseTemplate::new(302).insert_header("Location", "https://example.invalid/"),
            "service_response",
        ),
        (
            ResponseTemplate::new(200).set_body_string("x".repeat(4 * 1024 * 1024 + 1)),
            "metadata_limit",
        ),
    ] {
        server.reset().await;
        Mock::given(path("/search/person"))
            .respond_with(response)
            .expect(1)
            .mount(&server)
            .await;
        let error = tmdb.search_people("Person", 1, "en").await.unwrap_err();
        assert_eq!(error.code, code);
        assert!(!serde_json::to_string(&error)
            .unwrap()
            .contains("isolated-person-token"));
        server.verify().await;
    }
    server.reset().await;
    tmdb.client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_millis(30))
        .build()
        .unwrap();
    Mock::given(path("/search/person"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(results(vec![]))
                .set_delay(std::time::Duration::from_millis(250)),
        )
        .mount(&server)
        .await;
    assert_eq!(
        tmdb.search_people("Person", 1, "en")
            .await
            .unwrap_err()
            .code,
        "timeout"
    );
}

struct TestVault;
impl Vault for TestVault {
    fn get(&self, _: &str) -> Result<String> {
        Ok("isolated-person-token".into())
    }
    fn set(&self, _: &str, _: &str) -> Result<()> {
        panic!("People discovery must not save credentials")
    }
}
struct NoReads;
impl Vault for NoReads {
    fn get(&self, _: &str) -> Result<String> {
        panic!("Invalid inputs must not read credentials")
    }
    fn set(&self, _: &str, _: &str) -> Result<()> {
        panic!("Invalid inputs must not save credentials")
    }
}

#[tokio::test]
async fn real_commands_follow_saved_settings_through_people_details_and_filmography_without_writes()
{
    let server = MockServer::start().await;
    let root = tempfile::tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault)).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.tmdb_url = server.uri();
    settings.language = "zh-Hans".into();
    engine.save_settings(settings.clone()).unwrap();
    let mut details = person(7);
    details["biography"] = json!("A person who makes films.");
    for (route, data) in [
        ("/search/person", results(vec![person(7)])),
        ("/person/7", details),
        (
            "/person/7/combined_credits",
            json!({"id":7,"cast":[{"id":42,"title":"A film","media_type":"movie","release_date":"2026-01-01"}],"crew":[]}),
        ),
    ] {
        Mock::given(path(route))
            .and(query_param("language", "zh-CN"))
            .and(header("Authorization", "Bearer isolated-person-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(data))
            .expect(1)
            .mount(&server)
            .await;
    }
    let search = engine
        .execute(CommandRequest::SearchPeople {
            query: "演员".into(),
            page: 1,
        })
        .await
        .unwrap();
    assert_eq!(search["items"][0]["id"], 7);
    let details = engine
        .execute(CommandRequest::PersonDetails {
            id: 7,
            provider: None,
        })
        .await
        .unwrap();
    assert_eq!(details["biography"], "A person who makes films.");
    let credits = engine
        .execute(CommandRequest::Browse {
            request: BrowseRequest {
                source: BrowseSource::PersonCredits,
                reference_id: Some(7),
                ..Default::default()
            },
        })
        .await
        .unwrap();
    assert_eq!(credits["items"][0]["id"], 42);
    assert!(engine
        .db
        .list::<Subscription>("subscriptions")
        .unwrap()
        .is_empty());
    assert!(engine.db.list::<Download>("downloads").unwrap().is_empty());
    assert!(engine.db.list::<LibraryItem>("library").unwrap().is_empty());
    drop(engine);
    let restored = Engine::with_vault(root.path(), Arc::new(TestVault)).unwrap();
    assert_eq!(restored.settings().unwrap().tmdb_url, settings.tmdb_url);
    assert!(restored
        .db
        .list::<Subscription>("subscriptions")
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn invalid_names_pages_and_person_ids_fail_before_vault_or_http_access() {
    let root = tempfile::tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(NoReads)).unwrap();
    let server = MockServer::start().await;
    let tmdb = provider(&server);
    for (query, page) in [
        ("Person", 0),
        ("Person", 501),
        (&"人".repeat(201), 1),
        ("Person\n", 1),
    ] {
        assert_eq!(
            engine
                .execute(CommandRequest::SearchPeople {
                    query: query.into(),
                    page
                })
                .await
                .unwrap_err()
                .code,
            "browse_request"
        );
        assert_eq!(
            tmdb.search_people(query, page, "en")
                .await
                .unwrap_err()
                .code,
            "browse_request"
        );
    }
    assert_eq!(
        engine
            .execute(CommandRequest::PersonDetails {
                id: 0,
                provider: None,
            })
            .await
            .unwrap_err()
            .code,
        "browse_request"
    );
    assert_eq!(
        tmdb.person(0, "en").await.unwrap_err().code,
        "browse_request"
    );
    assert!(server.received_requests().await.unwrap().is_empty());
}
