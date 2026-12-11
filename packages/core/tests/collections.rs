use moviepilot_core::{
    commands::CommandRequest,
    models::*,
    providers::{client, CatalogProvider, MetadataProvider, Tmdb},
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
        token: "isolated-collection-token".into(),
    }
}
fn collection(id: u32) -> Value {
    json!({"id":id,"name":"电影系列 & Collection","overview":"A collection","poster_path":"/poster.jpg","backdrop_path":"//unsafe.test/image.jpg"})
}
fn movie(id: u32, date: &str) -> Value {
    json!({"id":id,"title":format!("电影 {id}"),"release_date":date,"vote_average":8.5})
}
fn results(rows: Vec<Value>) -> Value {
    json!({"page":1,"total_pages":1,"total_results":rows.len(),"results":rows})
}

#[tokio::test]
async fn collection_search_encodes_names_localizes_authenticates_and_deduplicates() {
    let server = MockServer::start().await;
    Mock::given(method("GET")).and(path("/search/collection"))
        .and(header("Authorization", "Bearer isolated-collection-token"))
        .and(query_param("query", "系列 & Collection"))
        .and(query_param("language", "zh-CN"))
        .and(query_param("include_adult", "false"))
        .and(query_param("page", "2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"page":2,"total_pages":800,"total_results":16000,"results":[collection(7),collection(7),{"adult":true}]})))
        .expect(1).mount(&server).await;
    let page = provider(&server)
        .search_collections("  系列 & Collection  ", 2, "zh-Hans")
        .await
        .unwrap();
    assert_eq!(page.page, 2);
    assert_eq!(page.total_pages, 500);
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].id, 7);
    assert!(page.items[0]
        .poster
        .as_ref()
        .unwrap()
        .ends_with("/poster.jpg"));
    assert!(page.items[0].backdrop.is_none());
    assert!(!serde_json::to_string(&page)
        .unwrap()
        .contains("isolated-collection-token"));
}

#[tokio::test]
async fn complete_membership_is_deduplicated_sorted_by_full_date_and_keeps_undated_films() {
    let server = MockServer::start().await;
    let mut data = collection(7);
    data["parts"] = json!([movie(3,""),movie(2,"2026-09-01"),movie(1,"2026-01-01"),movie(1,"2026-01-01"),{"adult":true}]);
    Mock::given(path("/collection/7"))
        .and(query_param("language", "en-US"))
        .respond_with(ResponseTemplate::new(200).set_body_json(data))
        .expect(1)
        .mount(&server)
        .await;
    let details = provider(&server).collection(7, "en").await.unwrap();
    assert_eq!(details.collection.name, "电影系列 & Collection");
    assert_eq!(
        details.movies.iter().map(|m| m.id).collect::<Vec<_>>(),
        vec![1, 2, 3]
    );
    assert!(details.movies.iter().all(|m| m.kind == "movie"));
    assert!(details.movies[2].year.is_empty());
}

#[tokio::test]
async fn malformed_pages_counts_names_and_member_lists_fail_instead_of_becoming_empty() {
    let server = MockServer::start().await;
    let tmdb = provider(&server);
    for data in [
        json!({"page":2,"total_pages":2,"total_results":2,"results":[]}),
        json!({"page":1,"total_pages":0,"total_results":1,"results":[]}),
        json!({"page":1,"total_pages":1,"total_results":0,"results":[collection(7)]}),
        json!({"page":1,"total_pages":1,"total_results":1,"results":null}),
        results(vec![json!({"id":0,"name":"Invalid"})]),
        results(vec![json!({"id":7,"name":" "})]),
        results(vec![collection(7); 101]),
    ] {
        server.reset().await;
        Mock::given(path("/search/collection"))
            .respond_with(ResponseTemplate::new(200).set_body_json(data))
            .mount(&server)
            .await;
        assert_eq!(
            tmdb.search_collections("Collection", 1, "en")
                .await
                .unwrap_err()
                .code,
            "metadata_response"
        );
    }
    for data in [
        json!({"id":8,"name":"Wrong identity","parts":[]}),
        collection(7),
        json!({"id":7,"name":"Collection","parts":[{"id":1,"name":"TV","media_type":"tv"}]}),
        json!({"id":7,"name":"Collection","parts":[{"id":1,"title":"Movie","release_date":"2026-02-30"}]}),
        json!({"id":7,"name":"Collection","parts":[{"id":0,"title":"Movie"}]}),
    ] {
        server.reset().await;
        Mock::given(path("/collection/7"))
            .respond_with(ResponseTemplate::new(200).set_body_json(data))
            .mount(&server)
            .await;
        assert_eq!(
            tmdb.collection(7, "en").await.unwrap_err().code,
            "metadata_response"
        );
    }
}

#[tokio::test]
async fn bounded_complete_collections_and_explicit_empty_results_are_supported() {
    let server = MockServer::start().await;
    let tmdb = provider(&server);
    for (count, expected) in [(0, None), (1000, None), (1001, Some("metadata_limit"))] {
        server.reset().await;
        let mut data = collection(7);
        data["parts"] = Value::Array((1..=count).map(|id| movie(id, "2026-01-01")).collect());
        Mock::given(path("/collection/7"))
            .respond_with(ResponseTemplate::new(200).set_body_json(data))
            .mount(&server)
            .await;
        let result = tmdb.collection(7, "en").await;
        if let Some(code) = expected {
            assert_eq!(result.unwrap_err().code, code);
        } else {
            assert_eq!(result.unwrap().movies.len(), count as usize);
        }
    }
    Mock::given(path("/search/collection"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"page":1,"total_pages":0,"total_results":0,"results":[]})),
        )
        .mount(&server)
        .await;
    assert!(tmdb
        .search_collections("Unknown", 1, "en")
        .await
        .unwrap()
        .items
        .is_empty());
}

#[tokio::test]
async fn authentication_redirect_size_and_deadline_errors_remain_actionable() {
    let server = MockServer::start().await;
    let mut tmdb = provider(&server);
    for (response, code) in [
        (
            ResponseTemplate::new(401).set_body_string("isolated-collection-token"),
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
        Mock::given(path("/collection/7"))
            .respond_with(response)
            .expect(1)
            .mount(&server)
            .await;
        let error = tmdb.collection(7, "en").await.unwrap_err();
        assert_eq!(error.code, code);
        assert!(!serde_json::to_string(&error)
            .unwrap()
            .contains("isolated-collection-token"));
        server.verify().await;
    }
    server.reset().await;
    Mock::given(path("/collection/7"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(collection(7))
                .set_delay(std::time::Duration::from_millis(250)),
        )
        .mount(&server)
        .await;
    tmdb.client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_millis(20))
        .build()
        .unwrap();
    assert_eq!(tmdb.collection(7, "en").await.unwrap_err().code, "timeout");
}

#[tokio::test]
async fn metadata_exposes_movie_collection_and_legacy_saved_documents_still_decode() {
    let server = MockServer::start().await;
    let tmdb = provider(&server);
    let mut data = movie(1, "2026-01-01");
    data["belongs_to_collection"] = collection(7);
    Mock::given(path("/movie/1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(data.clone()))
        .mount(&server)
        .await;
    let metadata = tmdb.rich_details(1, "movie", "en").await.unwrap();
    assert_eq!(metadata.collection.as_ref().unwrap().id, 7);
    let mut old = serde_json::to_value(&metadata).unwrap();
    old.as_object_mut().unwrap().remove("collection");
    assert!(serde_json::from_value::<MediaMetadata>(old)
        .unwrap()
        .collection
        .is_none());
    data["name"] = json!("TV show");
    Mock::given(path("/tv/1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(data.clone()))
        .mount(&server)
        .await;
    assert!(tmdb
        .rich_details(1, "tv", "en")
        .await
        .unwrap()
        .collection
        .is_none());
    server.reset().await;
    data["belongs_to_collection"] = json!({"id":0,"name":"Invalid"});
    Mock::given(path("/movie/1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(data))
        .mount(&server)
        .await;
    assert_eq!(
        tmdb.rich_details(1, "movie", "en").await.unwrap_err().code,
        "metadata_response"
    );
}

struct TestVault;
impl Vault for TestVault {
    fn get(&self, _: &str) -> Result<String> {
        Ok("isolated-collection-token".into())
    }
    fn set(&self, _: &str, _: &str) -> Result<()> {
        panic!("Collection reads must not save credentials")
    }
}
struct NoReads;
impl Vault for NoReads {
    fn get(&self, _: &str) -> Result<String> {
        panic!("Invalid requests must not read credentials")
    }
    fn set(&self, _: &str, _: &str) -> Result<()> {
        panic!("Invalid requests must not save credentials")
    }
}
#[tokio::test]
async fn command_boundary_uses_saved_connection_and_language_without_mutating_user_state() {
    let server = MockServer::start().await;
    let root = tempfile::tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault)).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.tmdb_url = server.uri();
    settings.language = "zh-Hans".into();
    engine.save_settings(settings).unwrap();
    Mock::given(path("/search/collection"))
        .and(query_param("language", "zh-CN"))
        .and(query_param("query", "系列"))
        .respond_with(ResponseTemplate::new(200).set_body_json(results(vec![collection(7)])))
        .expect(1)
        .mount(&server)
        .await;
    let mut data = collection(7);
    data["parts"] = json!([movie(1, "2026-01-01")]);
    Mock::given(path("/collection/7"))
        .and(query_param("language", "zh-CN"))
        .respond_with(ResponseTemplate::new(200).set_body_json(data))
        .expect(1)
        .mount(&server)
        .await;
    let search = engine
        .execute(CommandRequest::SearchCollections {
            query: "系列".into(),
            page: 1,
        })
        .await
        .unwrap();
    assert_eq!(search["items"][0]["id"], 7);
    let details = engine
        .execute(CommandRequest::CollectionDetails { id: 7 })
        .await
        .unwrap();
    assert_eq!(details["movies"][0]["id"], 1);
    assert!(engine
        .db
        .list::<Subscription>("subscriptions")
        .unwrap()
        .is_empty());
    assert!(engine.db.list::<Download>("downloads").unwrap().is_empty());
    assert!(engine.db.list::<LibraryItem>("library").unwrap().is_empty());
}

#[tokio::test]
async fn invalid_inputs_are_rejected_before_any_vault_or_network_access() {
    let root = tempfile::tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(NoReads)).unwrap();
    for (query, page) in [
        ("", 1),
        ("  ", 1),
        ("Collection", 0),
        ("Collection", 501),
        (&"影".repeat(201), 1),
    ] {
        assert_eq!(
            engine
                .execute(CommandRequest::SearchCollections {
                    query: query.into(),
                    page
                })
                .await
                .unwrap_err()
                .code,
            "browse_request"
        );
    }
    assert_eq!(
        engine
            .execute(CommandRequest::CollectionDetails { id: 0 })
            .await
            .unwrap_err()
            .code,
        "browse_request"
    );
}
