use moviepilot_core::{
    commands::CommandRequest,
    models::MetadataProviderKind,
    providers::{client, Bangumi, MetadataProvider},
    Engine,
};
use serde_json::json;
use std::sync::Arc;
use wiremock::{
    matchers::{method, path, query_param},
    Mock, MockServer, ResponseTemplate,
};

fn provider(server: &MockServer) -> Bangumi {
    Bangumi {
        client: client().unwrap(),
        base: server.uri(),
    }
}

fn subject(id: u32, subject_type: u32) -> serde_json::Value {
    json!({
        "id": id,
        "type": subject_type,
        "name": "Original anime title",
        "name_cn": "动漫标题",
        "date": "2026-04-05",
        "summary": "A bounded summary.",
        "images": {"large": "https://lain.bgm.tv/pic/cover/l/cover.jpg"},
        "rating": {"score": 8.7}
    })
}

#[tokio::test]
async fn public_search_is_localized_to_anime_type_and_maps_bangumi_subjects() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/search/subject/anime"))
        .and(query_param("type", "2"))
        .and(query_param("sort", "match"))
        .and(query_param("limit", "20"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "results": 1,
            "list": [subject(42, 2)]
        })))
        .expect(1)
        .mount(&server)
        .await;

    let page = provider(&server)
        .discover("anime", "tv", "zh-Hans")
        .await
        .unwrap();
    assert_eq!(page.len(), 1);
    assert_eq!(page[0].id, 42);
    assert_eq!(page[0].kind, "tv");
    assert_eq!(page[0].title, "动漫标题");
    assert_eq!(page[0].original_title, "Original anime title");
    assert_eq!(page[0].year, "2026");
    assert_eq!(page[0].rating, 8.7);
    assert_eq!(
        page[0].poster.as_deref(),
        Some("https://lain.bgm.tv/pic/cover/l/cover.jpg")
    );
    assert!(MetadataProviderKind::default() == MetadataProviderKind::Tmdb);
}

#[tokio::test]
async fn details_map_movie_subjects_and_reject_unsafe_artwork() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v0/subjects/7"))
        .respond_with(ResponseTemplate::new(200).set_body_json(subject(7, 6)))
        .expect(1)
        .mount(&server)
        .await;

    let detail = provider(&server).details(7, "movie", "en").await.unwrap();
    assert_eq!(detail.kind, "movie");
    assert_eq!(detail.id, 7);

    server.reset().await;
    let mut unsafe_subject = subject(7, 6);
    unsafe_subject["images"]["large"] = json!("https://evil.example/cover.jpg");
    Mock::given(method("GET"))
        .and(path("/v0/subjects/7"))
        .respond_with(ResponseTemplate::new(200).set_body_json(unsafe_subject))
        .mount(&server)
        .await;
    assert_eq!(
        provider(&server)
            .details(7, "movie", "en")
            .await
            .unwrap_err()
            .code,
        "metadata_response"
    );
}

#[tokio::test]
async fn unsupported_identity_and_invalid_requests_fail_before_network() {
    let server = MockServer::start().await;
    let provider = provider(&server);
    for (query, kind) in [("", "tv"), ("anime", "music")] {
        assert_eq!(
            provider.discover(query, kind, "en").await.unwrap_err().code,
            "browse_request"
        );
    }
    assert_eq!(
        provider
            .find_by_imdb("tt1234567", "movie", "en")
            .await
            .unwrap_err()
            .code,
        "metadata_unsupported"
    );
    assert_eq!(
        provider.season(42, 1, "en").await.unwrap_err().code,
        "metadata_unsupported"
    );
}

struct NoVault;
impl moviepilot_core::vault::Vault for NoVault {
    fn get(&self, key: &str) -> moviepilot_core::Result<String> {
        panic!("Bangumi discovery must not read credentials: {key}")
    }
    fn set(&self, _: &str, _: &str) -> moviepilot_core::Result<()> {
        panic!("Bangumi discovery must not save credentials")
    }
}

#[tokio::test]
async fn configured_bangumi_source_dispatches_discover_without_tmdb_credentials() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/search/subject/anime"))
        .and(query_param("type", "2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "results": 1,
            "list": [subject(42, 2)]
        })))
        .expect(1)
        .mount(&server)
        .await;
    let root = tempfile::tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(NoVault)).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.metadata_provider = MetadataProviderKind::Bangumi;
    settings.bangumi_url = server.uri();
    engine.save_settings(settings).unwrap();
    let result = engine
        .execute(CommandRequest::Discover {
            provider: None,
            query: "anime".into(),
            kind: "tv".into(),
        })
        .await
        .unwrap();
    assert_eq!(result[0]["id"], 42);
}
