use moviepilot_core::{
    commands::CommandRequest,
    models::MetadataProviderKind,
    providers::{client, Douban, MetadataProvider},
    Engine,
};
use serde_json::json;
use std::sync::Arc;
use wiremock::{
    matchers::{method, path, query_param},
    Mock, MockServer, ResponseTemplate,
};

fn provider(server: &MockServer) -> Douban {
    Douban {
        client: client().unwrap(),
        base: server.uri(),
    }
}

fn title(kind: &str) -> serde_json::Value {
    json!({
        "id": 42,
        "subtype": kind,
        "title": "Localized title",
        "original_title": "Original title",
        "year": "2026",
        "intro": "A bounded overview.",
        "pic": {"large": "https://img1.doubanio.com/view/photo/l/public/p123.jpg"},
        "rating": {"value": 8.7},
        "languages": ["English"],
        "genres": ["Drama"],
        "countries": ["United States"],
        "durations": ["120分钟"],
        "directors": [{"name": "Director"}],
        "actors": [{"name": "Actor"}],
        "episodes_count": 8
    })
}

#[tokio::test]
async fn search_maps_douban_items_and_signed_request_parameters() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/search/weixin"))
        .and(query_param("q", "title"))
        .and(query_param("apiKey", "0dad551ec0f84ed02907ff5c42e8ec70"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "items": [{"target": title("movie")}]
        })))
        .expect(1)
        .mount(&server)
        .await;
    let results = provider(&server)
        .discover("title", "movie", "en")
        .await
        .unwrap();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].id, 42);
    assert_eq!(results[0].title, "Localized title");
    assert_eq!(results[0].original_title, "Original title");
    assert_eq!(results[0].rating, 8.7);
}

#[tokio::test]
async fn rich_details_map_people_runtime_and_reject_unsafe_images() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/tv/42"))
        .respond_with(ResponseTemplate::new(200).set_body_json(title("tv")))
        .mount(&server)
        .await;
    let details = provider(&server)
        .rich_details(42, "tv", "zh-Hans")
        .await
        .unwrap();
    assert_eq!(details.media.kind, "tv");
    assert_eq!(details.runtime_minutes, Some(120));
    assert_eq!(details.episode_count, Some(8));
    assert_eq!(details.directors, vec!["Director"]);
    assert_eq!(details.cast[0].name, "Actor");

    server.reset().await;
    let mut unsafe_title = title("movie");
    unsafe_title["pic"]["large"] = json!("https://evil.example/poster.jpg");
    Mock::given(method("GET"))
        .and(path("/movie/42"))
        .respond_with(ResponseTemplate::new(200).set_body_json(unsafe_title))
        .mount(&server)
        .await;
    assert_eq!(
        provider(&server)
            .details(42, "movie", "en")
            .await
            .unwrap_err()
            .code,
        "metadata_response"
    );
}

#[tokio::test]
async fn invalid_and_unsupported_requests_fail_before_network() {
    let server = MockServer::start().await;
    let provider = provider(&server);
    assert_eq!(
        provider.discover("", "movie", "en").await.unwrap_err().code,
        "browse_request"
    );
    assert_eq!(
        provider.season(42, 1, "en").await.unwrap_err().code,
        "metadata_unsupported"
    );
    assert_eq!(
        provider
            .find_by_imdb("invalid", "movie", "en")
            .await
            .unwrap_err()
            .code,
        "validation"
    );
    assert!(server.received_requests().await.unwrap().is_empty());
}

struct NoVault;
impl moviepilot_core::vault::Vault for NoVault {
    fn get(&self, key: &str) -> moviepilot_core::Result<String> {
        panic!("Douban discovery must not read credentials: {key}")
    }
    fn set(&self, _: &str, _: &str) -> moviepilot_core::Result<()> {
        panic!("Douban discovery must not save credentials")
    }
}

#[tokio::test]
async fn movie_discussion_pages_project_comments_and_review_excerpts() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/movie/42/interests"))
        .and(query_param("start", "0"))
        .and(query_param("count", "20"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "start":0, "total":21, "interests":[{"comment":"First impression", "user":{"name":"Viewer"}}],
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/movie/42/reviews"))
        .and(query_param("start", "20"))
        .and(query_param("count", "20"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "start":20, "total":21, "reviews":[{"title":"A review","abstract":"Review excerpt"}],
        })))
        .expect(1)
        .mount(&server)
        .await;
    let root = tempfile::tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(NoVault)).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.douban_url = server.uri();
    engine.save_settings(settings).unwrap();
    let request = |reviews, page| CommandRequest::DoubanComments {
        id: 42,
        kind: "movie".into(),
        reviews,
        page,
    };
    assert_eq!(
        engine.execute(request(false, 1)).await.unwrap(),
        json!({"items":[{"author":"Viewer","title":null,"text":"First impression"}],"has_more":true})
    );
    assert_eq!(
        engine.execute(request(true, 2)).await.unwrap(),
        json!({"items":[{"author":null,"title":"A review","text":"Review excerpt"}],"has_more":false})
    );
    assert_eq!(
        engine.execute(request(false, 501)).await.unwrap_err().code,
        "browse_request"
    );
}

#[tokio::test]
async fn configured_douban_source_dispatches_discovery_without_credentials() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/search/weixin"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"items": [title("movie")]})))
        .mount(&server)
        .await;
    let root = tempfile::tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(NoVault)).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.metadata_provider = MetadataProviderKind::Douban;
    settings.douban_url = server.uri();
    engine.save_settings(settings).unwrap();
    let result = engine
        .execute(CommandRequest::Discover {
            provider: None,
            query: "title".into(),
            kind: "movie".into(),
        })
        .await
        .unwrap();
    assert_eq!(result[0]["id"], 42);
}

struct TmdbVault;
impl moviepilot_core::vault::Vault for TmdbVault {
    fn get(&self, key: &str) -> moviepilot_core::Result<String> {
        assert_eq!(key, "tmdb_token");
        Ok("fixture-token".into())
    }
    fn set(&self, _: &str, _: &str) -> moviepilot_core::Result<()> {
        unreachable!()
    }
}

#[tokio::test]
async fn bilingual_douban_movie_titles_match_tmdb_by_either_name_and_prefer_the_same_year() {
    let server = MockServer::start().await;
    let mut movie = title("movie");
    movie["title"] = json!("银翼杀手 / Blade Runner");
    movie["original_title"] = json!("");
    movie["year"] = json!("1982");
    Mock::given(path("/movie/42"))
        .respond_with(ResponseTemplate::new(200).set_body_json(&movie))
        .expect(1)
        .mount(&server)
        .await;
    for (name, results) in [
        ("银翼杀手 / Blade Runner", json!([])),
        (
            "银翼杀手",
            json!([
                {"id":43,"title":"银翼杀手","release_date":"1983-02-01"},
            ]),
        ),
        (
            "Blade Runner",
            json!([
                {"id":44,"title":"Blade Runner","release_date":"1982-06-25"},
                {"id":45,"title":"Runner","release_date":"1982-04-03"},
            ]),
        ),
    ] {
        Mock::given(path("/search/movie"))
            .and(query_param("query", name))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "page":1,"total_pages":1,"total_results":results.as_array().unwrap().len(),
                "results":results,
            })))
            .expect(1)
            .mount(&server)
            .await;
    }
    let root = tempfile::tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(TmdbVault)).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.douban_url = server.uri();
    settings.tmdb_url = server.uri();
    engine.save_settings(settings).unwrap();
    let selected = serde_json::from_value(json!({
        "id":42,"provider":"douban","kind":"movie","title":"银翼杀手 / Blade Runner",
        "original_title":"","year":"1982","overview":"","rating":0,
    }))
    .unwrap();
    let result = engine
        .execute(CommandRequest::FindTmdbIdentity { media: selected })
        .await
        .unwrap();
    assert_eq!(result.as_array().unwrap().len(), 1);
    assert_eq!(result[0]["id"], 44);
    assert_eq!(result[0]["provider"], "tmdb");
}

#[tokio::test]
async fn movie_title_fallback_checks_imdb_ids_missing_from_tmdb_search_results() {
    let server = MockServer::start().await;
    let mut movie = title("movie");
    movie["title"] = json!("The Same Title");
    movie["original_title"] = json!("The Same Title");
    movie["imdb_id"] = json!("tt0000042");
    Mock::given(path("/movie/42"))
        .respond_with(ResponseTemplate::new(200).set_body_json(&movie))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/find/tt0000042"))
        .and(query_param("external_source", "imdb_id"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"movie_results": []})))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/search/movie"))
        .and(query_param("query", "The Same Title"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "page": 1, "total_pages": 1, "total_results": 2,
            "results": [
                {"id": 43, "title": "The Same Title", "release_date": "2026-03-01"},
                {"id": 44, "title": "The Same Title", "release_date": "2026-06-01"}
            ]
        })))
        .expect(1)
        .mount(&server)
        .await;
    for (id, imdb) in [(43, "tt0000043"), (44, "tt0000042")] {
        Mock::given(path(format!("/movie/{id}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id": id, "title": "The Same Title", "release_date": "2026-06-01",
                "external_ids": {"imdb_id": imdb}
            })))
            .expect(1)
            .mount(&server)
            .await;
    }
    let root = tempfile::tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(TmdbVault)).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.douban_url = server.uri();
    settings.tmdb_url = server.uri();
    engine.save_settings(settings).unwrap();
    let selected = serde_json::from_value(json!({
        "id": 42, "provider": "douban", "kind": "movie", "title": "The Same Title",
        "original_title": "", "year": "2026", "overview": "", "rating": 0
    }))
    .unwrap();
    let result = engine
        .execute(CommandRequest::FindTmdbIdentity { media: selected })
        .await
        .unwrap();
    assert_eq!(result.as_array().unwrap().len(), 1);
    assert_eq!(result[0]["id"], 44);
    assert_eq!(result[0]["imdb_id"], "tt0000042");
}

#[tokio::test]
async fn alternate_movie_titles_can_resolve_a_same_year_match() {
    let server = MockServer::start().await;
    let mut movie = title("movie");
    movie["title"] = json!("Festival Title");
    movie["original_title"] = json!("");
    Mock::given(path("/movie/42"))
        .respond_with(ResponseTemplate::new(200).set_body_json(&movie))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/search/movie"))
        .and(query_param("query", "Festival Title"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "page": 1, "total_pages": 1, "total_results": 4,
            "results": [
                {"id": 43, "title": "Festival Title", "release_date": "2025-05-01"},
                {"id": 44, "title": "Theatrical Title", "release_date": "2026-02-01"},
                {"id": 45, "title": "Unrelated Title", "release_date": "2026-03-01"},
                {"id": 46, "title": "Older Film", "release_date": "2001-01-01"}
            ]
        })))
        .expect(1)
        .mount(&server)
        .await;
    for (id, name, alias) in [
        (44, "Theatrical Title", "Festival Title"),
        (45, "Unrelated Title", "Different Festival Title"),
    ] {
        Mock::given(path(format!("/movie/{id}")))
            .and(query_param(
                "append_to_response",
                "external_ids,alternative_titles,translations",
            ))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id": id, "title": name, "release_date": "2026-02-01",
                "alternative_titles": {"titles": [{"title": alias}]}
            })))
            .expect(1)
            .mount(&server)
            .await;
    }
    Mock::given(path("/movie/46"))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&server)
        .await;
    let root = tempfile::tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(TmdbVault)).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.douban_url = server.uri();
    settings.tmdb_url = server.uri();
    engine.save_settings(settings).unwrap();
    let selected = serde_json::from_value(json!({
        "id":42,"provider":"douban","kind":"movie","title":"Festival Title",
        "original_title":"","year":"2026","overview":"","rating":0,
    }))
    .unwrap();
    let result = engine
        .execute(CommandRequest::FindTmdbIdentity { media: selected })
        .await
        .unwrap();
    assert_eq!(result.as_array().unwrap().len(), 1);
    assert_eq!(result[0]["id"], 44);
    assert_eq!(result[0]["aliases"], json!(["Festival Title"]));
    server.verify().await;
}
