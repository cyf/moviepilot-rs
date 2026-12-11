use moviepilot_core::{
    commands::CommandRequest,
    models::{MetadataProviderKind, Settings},
    providers::{client, Imdb, MetadataProvider},
    Engine,
};
use serde_json::json;
use std::sync::Arc;
use wiremock::{
    matchers::{body_partial_json, method, path},
    Mock, MockServer, ResponseTemplate,
};

fn provider(server: &MockServer) -> Imdb {
    Imdb {
        client: client().unwrap(),
        suggestion: format!("{}/suggestion/x", server.uri()),
        graphql: server.uri(),
    }
}

fn suggestion(id: &str, qid: &str, title: &str) -> serde_json::Value {
    json!({
        "id": id,
        "qid": qid,
        "l": title,
        "y": 1994,
        "i": {"imageUrl": "https://m.media-amazon.com/images/M/poster.jpg"}
    })
}

fn title_payload(id: &str, qid: &str, adult: bool) -> serde_json::Value {
    json!({
        "data": {
            "titles": [{
                "id": id,
                "titleText": {"text": "The Shawshank Redemption"},
                "originalTitleText": {"text": "The Shawshank Redemption"},
                "titleType": {"id": qid},
                "releaseYear": {"year": 1994},
                "primaryImage": {"url": "https://m.media-amazon.com/images/M/poster.jpg"},
                "ratingsSummary": {"aggregateRating": 9.3},
                "plot": {"plotText": {"plainText": "A banker finds hope."}},
                "runtime": {"seconds": 8520},
                "titleGenres": {"genres": [{"genre": {"text": "Drama"}}]},
                "countriesOfOrigin": {"countries": [{"text": "United States"}]},
                "spokenLanguages": {"spokenLanguages": [{"id": "en", "text": "English"}]},
                "isAdult": adult,
                "directors": {"edges": [{"node": {"name": {"nameText": {"text": "Frank Darabont"}}}}]},
                "writers": {"edges": [{"node": {"name": {"nameText": {"text": "Stephen King"}}}}]},
                "cast": {"edges": [{"node": {
                    "name": {"nameText": {"text": "Tim Robbins"}},
                    "characters": [{"name": "Andy Dufresne"}]
                }}]}
            }]
        }
    })
}

#[tokio::test]
async fn suggestion_search_keeps_matching_movies_and_canonical_ids() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/suggestion/x/Shawshank.json"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "d": [
                suggestion("tt0111161", "movie", "The Shawshank Redemption"),
                suggestion("tt0111161", "movie", "Duplicate"),
                suggestion("tt1234567", "tvSeries", "A Show"),
                suggestion("tt7654321", "videoGame", "A Game")
            ]
        })))
        .expect(1)
        .mount(&server)
        .await;

    let page = provider(&server)
        .discover("Shawshank", "movie", "en")
        .await
        .unwrap();
    assert_eq!(page.len(), 1);
    assert_eq!(page[0].provider, MetadataProviderKind::Imdb);
    assert_eq!(page[0].id, 111_161);
    assert_eq!(page[0].imdb_id.as_deref(), Some("tt0111161"));
    assert_eq!(page[0].kind, "movie");
    assert_eq!(page[0].title, "The Shawshank Redemption");
    assert_eq!(page[0].year, "1994");
    assert_eq!(
        page[0].poster.as_deref(),
        Some("https://m.media-amazon.com/images/M/poster.jpg")
    );
}

#[tokio::test]
async fn encoded_queries_are_sent_and_invalid_queries_do_not_use_the_network() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"d": []})))
        .expect(1)
        .mount(&server)
        .await;
    provider(&server)
        .discover("The Show", "tv", "en")
        .await
        .unwrap();
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    assert!(requests[0]
        .url
        .as_str()
        .contains("/suggestion/x/The%20Show.json"));

    let provider = provider(&server);
    for (query, kind) in [("", "movie"), ("Title", "music"), ("bad\u{0001}", "movie")] {
        assert_eq!(
            provider.discover(query, kind, "en").await.unwrap_err().code,
            "browse_request"
        );
    }
    assert_eq!(
        provider
            .find_by_imdb("tt123456789012", "movie", "en")
            .await
            .unwrap_err()
            .code,
        "validation"
    );
    assert_eq!(
        provider.season(111_161, 1, "en").await.unwrap_err().code,
        "metadata_unsupported"
    );
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
}

#[tokio::test]
async fn graphql_details_map_credits_and_reject_unsafe_adult_and_kind() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/"))
        .and(body_partial_json(
            json!({"variables": {"titles": ["tt0111161"]}}),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(title_payload(
            "tt0111161",
            "movie",
            false,
        )))
        .expect(1)
        .mount(&server)
        .await;

    let details = provider(&server)
        .rich_details(111_161, "movie", "en")
        .await
        .unwrap();
    assert_eq!(details.media.provider, MetadataProviderKind::Imdb);
    assert_eq!(details.media.id, 111_161);
    assert_eq!(details.imdb_id.as_deref(), Some("tt0111161"));
    assert_eq!(details.media.original_language.as_deref(), Some("en"));
    assert_eq!(details.media.rating, 9.3);
    assert_eq!(details.runtime_minutes, Some(142));
    assert_eq!(details.genres, vec!["Drama".to_owned()]);
    assert_eq!(details.countries, vec!["United States".to_owned()]);
    assert_eq!(details.directors, vec!["Frank Darabont".to_owned()]);
    assert_eq!(details.writers, vec!["Stephen King".to_owned()]);
    assert_eq!(details.cast[0].name, "Tim Robbins");
    assert_eq!(details.cast[0].role, "Andy Dufresne");
    assert!(details.seasons.is_empty());

    server.reset().await;
    Mock::given(method("POST"))
        .and(path("/"))
        .respond_with(ResponseTemplate::new(200).set_body_json(title_payload(
            "tt0000007",
            "tvSeries",
            false,
        )))
        .expect(2)
        .mount(&server)
        .await;
    let provider = provider(&server);
    assert_eq!(
        provider.details(7, "movie", "en").await.unwrap_err().code,
        "metadata_response"
    );
    assert!(provider
        .find_by_imdb("tt0000007", "movie", "en")
        .await
        .unwrap()
        .is_empty());

    server.reset().await;
    let mut adult = title_payload("tt0111161", "movie", true);
    Mock::given(method("POST"))
        .and(path("/"))
        .respond_with(ResponseTemplate::new(200).set_body_json(adult.clone()))
        .mount(&server)
        .await;
    assert_eq!(
        provider
            .details(111_161, "movie", "en")
            .await
            .unwrap_err()
            .code,
        "metadata_response"
    );

    server.reset().await;
    adult["data"]["titles"][0]["isAdult"] = json!(false);
    adult["data"]["titles"][0]["primaryImage"]["url"] = json!("https://evil.example/poster.jpg");
    Mock::given(method("POST"))
        .and(path("/"))
        .respond_with(ResponseTemplate::new(200).set_body_json(adult))
        .mount(&server)
        .await;
    assert_eq!(
        provider
            .details(111_161, "movie", "en")
            .await
            .unwrap_err()
            .code,
        "metadata_response"
    );
}

struct NoVault;
impl moviepilot_core::vault::Vault for NoVault {
    fn get(&self, key: &str) -> moviepilot_core::Result<String> {
        panic!("IMDb discovery must not read credentials: {key}")
    }
    fn set(&self, _: &str, _: &str) -> moviepilot_core::Result<()> {
        panic!("IMDb discovery must not save credentials")
    }
}

#[tokio::test]
async fn discover_and_details_commands_use_the_imdb_provider() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/suggestion/x/Shawshank.json"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "d": [suggestion("tt0111161", "movie", "The Shawshank Redemption")]
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/"))
        .and(body_partial_json(
            json!({"variables": {"titles": ["tt0111161"]}}),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(title_payload(
            "tt0111161",
            "movie",
            false,
        )))
        .expect(1)
        .mount(&server)
        .await;

    let root = tempfile::tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(NoVault)).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.metadata_provider = MetadataProviderKind::Imdb;
    settings.imdb_suggestion_url = format!("{}/suggestion/x", server.uri());
    settings.imdb_graphql_url = server.uri();
    engine.save_settings(settings).unwrap();

    let found = engine
        .execute(CommandRequest::Discover {
            provider: None,
            query: "Shawshank".into(),
            kind: "movie".into(),
        })
        .await
        .unwrap();
    assert_eq!(found[0]["provider"], "imdb");
    assert_eq!(found[0]["id"], 111_161);
    assert_eq!(found[0]["imdb_id"], "tt0111161");

    let details = engine
        .execute(CommandRequest::MediaDetails {
            id: 111_161,
            kind: "movie".into(),
            provider: Some(MetadataProviderKind::Imdb),
        })
        .await
        .unwrap();
    assert_eq!(details["media"]["provider"], "imdb");
    assert_eq!(details["directors"][0], "Frank Darabont");
    assert_eq!(details["runtime_minutes"], 142);
    assert!(details["seasons"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn saved_settings_without_imdb_urls_keep_the_public_endpoints() {
    let mut value = serde_json::to_value(Settings::initial()).unwrap();
    let object = value.as_object_mut().unwrap();
    object.remove("imdb_suggestion_url");
    object.remove("imdb_graphql_url");
    let settings: Settings = serde_json::from_value(value).unwrap();
    assert_eq!(
        settings.imdb_suggestion_url,
        "https://v2.sg.media-imdb.com/suggestion/x"
    );
    assert_eq!(
        settings.imdb_graphql_url,
        "https://caching.graphql.imdb.com/"
    );
}
