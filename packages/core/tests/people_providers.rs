//! Douban and Bangumi person search behind CatalogProvider::search_people routing.
use moviepilot_core::{
    commands::CommandRequest,
    models::{BrowseRequest, BrowseSource, MetadataProviderKind},
    providers::{client, Bangumi, Douban},
    vault::Vault,
    Engine, Result,
};
use serde_json::json;
use std::sync::Arc;
use wiremock::{
    matchers::{body_json, method, path, query_param},
    Mock, MockServer, ResponseTemplate,
};

fn douban(server: &MockServer) -> Douban {
    Douban {
        client: client().unwrap(),
        base: server.uri(),
    }
}

fn bangumi(server: &MockServer) -> Bangumi {
    Bangumi {
        client: client().unwrap(),
        base: server.uri(),
    }
}

#[tokio::test]
async fn douban_person_search_signs_requests_filters_names_and_maps_safe_portraits() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/search/subjects"))
        .and(query_param("type", "person"))
        .and(query_param("q", "赵露思"))
        .and(query_param("start", "0"))
        .and(query_param("count", "20"))
        .and(query_param("apiKey", "0dad551ec0f84ed02907ff5c42e8ec70"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "total": 2,
            "items": [
                {"target_id":"100","target":{
                    "title":"赵露思",
                    "cover_img":{"url":"https://img1.doubanio.com/view/photo/l/public/p100.jpg"}
                }},
                {"target_id":"101","target":{"title":"赵露思（演员）"}},
                {"target_id":"102","target":{"title":"其他人物"}},
                {"target_id":"100","target":{"title":"赵露思"}}
            ]
        })))
        .expect(1)
        .mount(&server)
        .await;

    let page = douban(&server)
        .search_people("赵露思", 1, "zh-Hans")
        .await
        .unwrap();
    assert_eq!(page.page, 1);
    assert_eq!(page.total_results, 2);
    assert_eq!(page.total_pages, 1);
    assert_eq!(page.items.len(), 2);
    assert_eq!(page.items[0].id, 100);
    assert_eq!(page.items[0].provider, MetadataProviderKind::Douban);
    assert_eq!(page.items[0].name, "赵露思");
    assert!(page.items[0]
        .profile
        .as_ref()
        .unwrap()
        .contains("/s/public/p100.jpg"));
    assert_eq!(page.items[1].id, 101);
    assert!(page.items[1].profile.is_none());
}

#[tokio::test]
async fn douban_person_search_rejects_empty_queries_and_unsafe_portraits_are_omitted() {
    let server = MockServer::start().await;
    assert_eq!(
        douban(&server)
            .search_people("", 1, "en")
            .await
            .unwrap_err()
            .code,
        "browse_request"
    );
    Mock::given(method("GET"))
        .and(path("/search/subjects"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "total": 1,
            "items": [{"target_id":7,"target":{
                "title":"Person",
                "cover_img":{"url":"https://evil.example/avatar.jpg"}
            }}]
        })))
        .mount(&server)
        .await;
    let page = douban(&server)
        .search_people("Person", 1, "en")
        .await
        .unwrap();
    assert_eq!(page.items.len(), 1);
    assert!(page.items[0].profile.is_none());
}

#[tokio::test]
async fn bangumi_person_search_posts_keyword_pages_and_maps_careers() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v0/search/persons"))
        .and(query_param("limit", "20"))
        .and(query_param("offset", "20"))
        .and(body_json(json!({"keyword":"神谷浩史"})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "total": 21,
            "limit": 20,
            "offset": 20,
            "data": [{
                "id": 42,
                "name": "神谷浩史",
                "career": ["seiyu", "actor"],
                "images": {"large":"https://lain.bgm.tv/pic/crt/l/person.jpg"}
            },{
                "id": 42,
                "name": "duplicate"
            }]
        })))
        .expect(1)
        .mount(&server)
        .await;

    let page = bangumi(&server)
        .search_people("神谷浩史", 2, "zh-Hans")
        .await
        .unwrap();
    assert_eq!(page.page, 2);
    assert_eq!(page.total_results, 21);
    assert_eq!(page.total_pages, 2);
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].provider, MetadataProviderKind::Bangumi);
    assert_eq!(page.items[0].department, "seiyu");
    assert_eq!(
        page.items[0].profile.as_deref(),
        Some("https://lain.bgm.tv/pic/crt/l/person.jpg")
    );
}

#[tokio::test]
async fn bangumi_person_search_rejects_empty_queries_and_inconsistent_totals() {
    let server = MockServer::start().await;
    assert_eq!(
        bangumi(&server)
            .search_people("  ", 1, "en")
            .await
            .unwrap_err()
            .code,
        "browse_request"
    );
    Mock::given(method("POST"))
        .and(path("/v0/search/persons"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "total": 0,
            "data": [{"id":1,"name":"Person"}]
        })))
        .mount(&server)
        .await;
    assert_eq!(
        bangumi(&server)
            .search_people("Person", 1, "en")
            .await
            .unwrap_err()
            .code,
        "metadata_response"
    );
}

#[tokio::test]
async fn douban_person_details_and_filmography_preserve_provider_facts_and_paging() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/elessar/subject/100"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": 100,
            "title": "赵露思",
            "extra": {
                "short_info": "Chinese actress.",
                "info": [
                    ["出生日期", "1998-11-09"],
                    ["出生地", "四川成都"],
                    ["职业", "演员"]
                ]
            },
            "cover_img": {"url":"https://img1.doubanio.com/view/photo/l/public/p100.jpg"},
            "modules": [{
                "type": "work_collections",
                "payload": {"id": 9001}
            }]
        })))
        .expect(2)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/elessar/work_collections/9001/works"))
        .and(query_param("sortby", "time"))
        .and(query_param("collection_title", "影视"))
        .and(query_param("start", "20"))
        .and(query_param("count", "20"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "total": 21,
            "works": [{
                "subject": {
                    "id": 101,
                    "type": "tv",
                    "title": "Fixture Show",
                    "card_subtitle": "A television work."
                }
            }]
        })))
        .expect(1)
        .mount(&server)
        .await;

    let provider = douban(&server);
    let details = provider.person_details(100).await.unwrap();
    assert_eq!(details.provider, MetadataProviderKind::Douban);
    assert_eq!(details.name, "赵露思");
    assert_eq!(details.biography, "Chinese actress.");
    assert_eq!(details.birthday, "1998-11-09");
    assert_eq!(details.birthplace, "四川成都");
    assert_eq!(details.department, "演员");
    assert!(details
        .profile
        .as_deref()
        .unwrap()
        .contains("/s/public/p100.jpg"));

    let credits = provider.person_credits(100, "tv", 2).await.unwrap();
    assert_eq!(credits.page, 2);
    assert_eq!(credits.total_results, 21);
    assert_eq!(credits.total_pages, 2);
    assert_eq!(credits.items.len(), 1);
    assert_eq!(credits.items[0].id, 101);
    assert_eq!(credits.items[0].kind, "tv");
    assert_eq!(credits.items[0].provider, MetadataProviderKind::Douban);
}

#[tokio::test]
async fn bangumi_person_details_and_filmography_handle_real_and_anime_subjects() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v0/persons/42"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": 42,
            "name": "神谷浩史",
            "career": ["seiyu", "actor"],
            "summary": "Japanese voice actor.",
            "birth_day": "1975-01-28",
            "images": {"large":"https://lain.bgm.tv/pic/crt/l/person.jpg"},
            "infobox": [{"key":"出生地","value":"日本"}]
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v0/persons/42/subjects"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            {
                "id": 7,
                "type": 2,
                "name": "Anime",
                "name_cn": "动画",
                "date": "2026-01-01",
                "image": "https://lain.bgm.tv/pic/cover/l/anime.jpg"
            },
            {
                "id": 8,
                "type": 6,
                "name": "Real Film",
                "date": "2025-01-01"
            },
            {
                "id": 9,
                "type": 3,
                "name": "Music"
            }
        ])))
        .expect(2)
        .mount(&server)
        .await;

    let provider = bangumi(&server);
    let details = provider.person_details(42).await.unwrap();
    assert_eq!(details.provider, MetadataProviderKind::Bangumi);
    assert_eq!(details.name, "神谷浩史");
    assert_eq!(details.biography, "Japanese voice actor.");
    assert_eq!(details.birthday, "1975-01-28");
    assert_eq!(details.birthplace, "日本");
    assert_eq!(details.department, "seiyu");
    assert!(details.profile.as_deref().unwrap().ends_with("/person.jpg"));

    let television = provider.person_credits(42, "tv", 1).await.unwrap();
    assert_eq!(television.total_results, 1);
    assert_eq!(television.items[0].id, 7);
    assert_eq!(
        television.items[0].poster.as_deref(),
        Some("https://lain.bgm.tv/pic/cover/l/anime.jpg")
    );
    let movies = provider.person_credits(42, "movie", 1).await.unwrap();
    assert_eq!(movies.total_results, 1);
    assert_eq!(movies.items[0].id, 8);
}

struct NoVault;
impl Vault for NoVault {
    fn get(&self, key: &str) -> Result<String> {
        panic!("person provider fixtures must not read credentials: {key}")
    }
    fn set(&self, _: &str, _: &str) -> Result<()> {
        panic!("person provider fixtures must not save credentials")
    }
}

#[tokio::test]
async fn search_people_command_routes_douban_and_bangumi_by_metadata_provider() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/search/subjects"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "total": 1,
            "items": [{"target_id":9,"target":{"title":"Actor"}}]
        })))
        .mount(&server)
        .await;
    let root = tempfile::tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(NoVault)).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.metadata_provider = MetadataProviderKind::Douban;
    settings.douban_url = server.uri();
    engine.save_settings(settings).unwrap();
    let page = engine
        .execute(CommandRequest::SearchPeople {
            query: "Actor".into(),
            page: 1,
        })
        .await
        .unwrap();
    assert_eq!(page["items"][0]["id"], 9);
    assert_eq!(page["items"][0]["provider"], "douban");

    server.reset().await;
    Mock::given(method("POST"))
        .and(path("/v0/search/persons"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "total": 1,
            "data": [{"id":8,"name":"Actor","career":["actor"]}]
        })))
        .mount(&server)
        .await;
    let mut settings = engine.settings().unwrap();
    settings.metadata_provider = MetadataProviderKind::Bangumi;
    settings.bangumi_url = server.uri();
    engine.save_settings(settings).unwrap();
    let page = engine
        .execute(CommandRequest::SearchPeople {
            query: "Actor".into(),
            page: 1,
        })
        .await
        .unwrap();
    assert_eq!(page["items"][0]["id"], 8);
    assert_eq!(page["items"][0]["provider"], "bangumi");
}

#[tokio::test]
async fn person_commands_route_details_and_filmography_by_explicit_provider() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/elessar/subject/9"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id":9,
            "title":"Douban Actor",
            "extra":{"short_info":"Biography","info":[["职业","演员"]]},
            "modules":[{"type":"work_collections","payload":{"id":90}}]
        })))
        .expect(2)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/elessar/work_collections/90/works"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "total":1,
            "works":[{"subject":{"id":10,"type":"movie","title":"Douban Film"}}]
        })))
        .expect(1)
        .mount(&server)
        .await;
    let root = tempfile::tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(NoVault)).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.douban_url = server.uri();
    engine.save_settings(settings).unwrap();

    let details = engine
        .execute(CommandRequest::PersonDetails {
            id: 9,
            provider: Some(MetadataProviderKind::Douban),
        })
        .await
        .unwrap();
    assert_eq!(details["provider"], "douban");
    assert_eq!(details["department"], "演员");
    let credits = engine
        .execute(CommandRequest::Browse {
            request: BrowseRequest {
                kind: "movie".into(),
                source: BrowseSource::PersonCredits,
                reference_id: Some(9),
                provider: Some(MetadataProviderKind::Douban),
                ..BrowseRequest::default()
            },
        })
        .await
        .unwrap();
    assert_eq!(credits["items"][0]["provider"], "douban");
    assert_eq!(credits["items"][0]["title"], "Douban Film");

    server.reset().await;
    Mock::given(method("GET"))
        .and(path("/v0/persons/42"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id":42,
            "name":"Bangumi Actor",
            "career":["actor"],
            "summary":"Bangumi biography"
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v0/persons/42/subjects"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([{
            "id":11,
            "type":2,
            "name":"Bangumi Show"
        }])))
        .expect(1)
        .mount(&server)
        .await;
    let mut settings = engine.settings().unwrap();
    settings.bangumi_url = server.uri();
    engine.save_settings(settings).unwrap();
    let details = engine
        .execute(CommandRequest::PersonDetails {
            id: 42,
            provider: Some(MetadataProviderKind::Bangumi),
        })
        .await
        .unwrap();
    assert_eq!(details["provider"], "bangumi");
    assert_eq!(details["biography"], "Bangumi biography");
    let credits = engine
        .execute(CommandRequest::Browse {
            request: BrowseRequest {
                kind: "tv".into(),
                source: BrowseSource::PersonCredits,
                reference_id: Some(42),
                provider: Some(MetadataProviderKind::Bangumi),
                ..BrowseRequest::default()
            },
        })
        .await
        .unwrap();
    assert_eq!(credits["items"][0]["provider"], "bangumi");
    assert_eq!(credits["items"][0]["title"], "Bangumi Show");
}
