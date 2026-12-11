use moviepilot_core::{
    commands::CommandRequest,
    models::MetadataProviderKind,
    providers::{client, AniList, MetadataProvider},
    Engine,
};
use serde_json::json;
use std::sync::Arc;
use wiremock::{
    matchers::{method, path},
    Mock, MockServer, ResponseTemplate,
};

fn provider(server: &MockServer) -> AniList {
    AniList {
        client: client().unwrap(),
        base: server.uri(),
    }
}

fn anime(id: u32, format: &str) -> serde_json::Value {
    json!({
        "id": id,
        "format": format,
        "title": {
            "romaji": "Anime Romaji",
            "english": "Anime English",
            "native": "アニメ"
        },
        "startDate": {"year": 2026, "month": 4, "day": 5},
        "description": "<b>A bounded</b> anime description.",
        "coverImage": {"large": "https://s4.anilist.co/file/anilistcdn/media/anime/cover/large/42.jpg"},
        "bannerImage": "https://s4.anilist.co/file/anilistcdn/media/anime/banner/42.jpg",
        "averageScore": 87,
        "episodes": 12,
        "duration": 24,
        "genres": ["Action", "Drama"],
        "countryOfOrigin": "JP",
        "status": "RELEASING",
        "studios": {"nodes": [{"name": "Studio"}]},
        "staff": {"edges": [{"node": {"name": {"full": "Director"}}}]},
        "characters": {"edges": [{"role": "Hero", "node": {"name": {"full": "Character"}}}]},
        "nextAiringEpisode": {"episode": 3, "airingAt": 1775347200}
    })
}

#[tokio::test]
async fn public_search_maps_anilist_formats_titles_and_safe_images() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": {
                "Page": {
                    "media": [anime(42, "TV")],
                    "pageInfo": {"currentPage": 1, "lastPage": 1, "total": 1}
                }
            }
        })))
        .expect(1)
        .mount(&server)
        .await;

    let results = provider(&server)
        .discover("anime", "tv", "en")
        .await
        .unwrap();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].id, 42);
    assert_eq!(results[0].title, "Anime English");
    assert_eq!(results[0].original_title, "Anime Romaji");
    assert_eq!(results[0].year, "2026");
    assert_eq!(results[0].rating, 8.7);
    assert_eq!(
        results[0].poster.as_deref(),
        Some("https://s4.anilist.co/file/anilistcdn/media/anime/cover/large/42.jpg")
    );
}

#[tokio::test]
async fn rich_details_map_credits_runtime_and_next_airing_episode() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"data": {"Media": anime(42, "TV")}})),
        )
        .expect(1)
        .mount(&server)
        .await;

    let details = provider(&server)
        .rich_details(42, "tv", "zh-Hans")
        .await
        .unwrap();
    assert_eq!(details.media.title, "アニメ");
    assert_eq!(details.runtime_minutes, Some(24));
    assert_eq!(details.episode_count, Some(12));
    assert_eq!(details.genres, vec!["Action", "Drama"]);
    assert_eq!(details.directors, vec!["Director"]);
    assert_eq!(details.cast[0].role, "Hero");
    assert_eq!(details.next_episode.as_ref().unwrap().episode, 3);
    assert_eq!(
        details.status,
        moviepilot_core::models::ProductionState::Returning
    );
}

#[tokio::test]
async fn graphql_errors_unsafe_images_and_unsupported_operations_are_actionable() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"errors": [{"message": "private details"}]})),
        )
        .mount(&server)
        .await;
    assert_eq!(
        provider(&server)
            .discover("anime", "tv", "en")
            .await
            .unwrap_err()
            .code,
        "metadata_response"
    );

    server.reset().await;
    let mut unsafe_anime = anime(42, "TV");
    unsafe_anime["coverImage"]["large"] = json!("https://evil.example/image.jpg");
    Mock::given(method("POST"))
        .and(path("/"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({
                "data": {"Page": {"media": [unsafe_anime], "pageInfo": {"currentPage": 1, "lastPage": 1, "total": 1}}}
            })),
        )
        .mount(&server)
        .await;
    assert_eq!(
        provider(&server)
            .discover("anime", "tv", "en")
            .await
            .unwrap_err()
            .code,
        "metadata_response"
    );
    assert_eq!(
        provider(&server)
            .find_by_imdb("tt1234567", "tv", "en")
            .await
            .unwrap_err()
            .code,
        "metadata_unsupported"
    );
    assert_eq!(
        provider(&server)
            .season(42, 1, "en")
            .await
            .unwrap_err()
            .code,
        "metadata_unsupported"
    );
}

struct NoVault;
impl moviepilot_core::vault::Vault for NoVault {
    fn get(&self, key: &str) -> moviepilot_core::Result<String> {
        panic!("AniList discovery must not read credentials: {key}")
    }
    fn set(&self, _: &str, _: &str) -> moviepilot_core::Result<()> {
        panic!("AniList discovery must not save credentials")
    }
}

#[tokio::test]
async fn configured_anilist_source_dispatches_discover_without_credentials() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({
                "data": {"Page": {"media": [anime(42, "TV")], "pageInfo": {"currentPage": 1, "lastPage": 1, "total": 1}}}
            })),
        )
        .expect(1)
        .mount(&server)
        .await;
    let root = tempfile::tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(NoVault)).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.metadata_provider = MetadataProviderKind::AniList;
    settings.anilist_url = server.uri();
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
