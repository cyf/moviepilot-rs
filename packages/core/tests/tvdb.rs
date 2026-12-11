//! Contracts follow TheTVDB v4 OpenAPI: official aired seasons and page/season queries.
use moviepilot_core::{
    commands::CommandRequest,
    library::matching::LibraryMatchSelection,
    models::{LibraryItem, Media, MetadataProviderKind, ScrapeOptions, Subscription},
    providers::{client, MetadataProvider, Tvdb},
    Engine,
};
use serde_json::{json, Value};
use std::sync::Arc;
use wiremock::{
    matchers::{header, method, path, query_param},
    Mock, MockServer, ResponseTemplate,
};

fn provider(server: &MockServer) -> Tvdb {
    Tvdb {
        client: client().unwrap(),
        base: server.uri(),
        token: "token".into(),
    }
}
fn series() -> Value {
    json!({
        "id": 42, "type": "series", "name": "A Series", "originalName": "Original Series",
        "year": 2026, "firstAired": "2026-04-05", "overview": "A bounded series.\nWith a second line.",
        "image": "https://artworks.thetvdb.com/banners/series/42/posters/1.jpg",
        "score": 912345, "genres": [{"name": "Drama"}], "companies": [{"name": "Studio"}],
        "originalCountry": "usa", "characters": [{"personName": "Actor"}],
        "numberOfEpisodes": 2, "averageRuntime": 45, "status": {"name": "Continuing"},
        "translations": {
            "nameTranslations": [{"language": "zho", "name": "一部剧集"}],
            "overviewTranslations": [{"language": "zho", "overview": "中文简介。"}]
        },
        "seasons": [
            {"id": 9901, "number": 1, "type": {"id": 2, "type": "dvd"}, "name": "DVD order"},
            {"id": 4201, "number": 1, "type": {"id": 1, "type": "official"},
             "name": "Season 1", "overview": "The first season.", "numberOfEpisodes": 2,
             "firstAired": "2026-04-05", "image": "https://artworks.thetvdb.com/banners/seasons/4201.jpg"}
        ]
    })
}
fn episode(number: u32) -> Value {
    json!({
        "id": 420100 + number, "seriesId": 42, "seasonNumber": 1, "number": number,
        "name": format!("Episode {number}"), "overview": "The beginning.",
        "aired": "2026-04-05", "runtime": 45, "score": 100000,
        "image": "https://artworks.thetvdb.com/banners/episodes/420101.jpg"
    })
}
async fn mount_series(server: &MockServer, value: Value) {
    Mock::given(method("GET"))
        .and(path("/series/42/extended"))
        .and(query_param("meta", "translations"))
        .and(header("authorization", "Bearer token"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"status": "success", "data": value})),
        )
        .mount(server)
        .await;
}
async fn mount_page(server: &MockServer, page: u32, rows: Vec<Value>, next: Value) {
    Mock::given(method("GET")).and(path("/series/42/episodes/official"))
        .and(query_param("page", page.to_string())).and(query_param("season", "1"))
        .and(header("authorization", "Bearer token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": "success", "data": {"series": {"id": 42}, "episodes": rows}, "links": {"next": next}
        }))).expect(1).mount(server).await;
}

#[tokio::test]
async fn search_handles_real_compound_ids_translations_and_popularity_scores() {
    let server = MockServer::start().await;
    let mut value = series();
    value["id"] = json!("series-42");
    value["tvdb_id"] = json!("42");
    value["translations"] = json!({"zho": "中文片名", "eng": "English title"});
    value["overviews"] = json!({"zho": "中文简介"});
    Mock::given(method("GET"))
        .and(path("/search"))
        .and(query_param("query", "series"))
        .and(query_param("type", "series"))
        .and(header("authorization", "Bearer token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data": [value]})))
        .mount(&server)
        .await;
    let result = provider(&server)
        .discover("series", "tv", "zh-Hans")
        .await
        .unwrap();
    assert_eq!(result[0].id, 42);
    assert_eq!(result[0].provider, MetadataProviderKind::Tvdb);
    assert_eq!(result[0].title, "中文片名");
    assert_eq!(result[0].overview, "中文简介");
    assert_eq!(result[0].year, "2026");
    assert_eq!(
        result[0].rating, 0.0,
        "Popularity is not an audience rating"
    );
}

#[tokio::test]
async fn rich_details_filter_parallel_season_types_and_localize_with_fallback() {
    let server = MockServer::start().await;
    mount_series(&server, series()).await;
    let metadata = provider(&server)
        .rich_details(42, "tv", "zh-Hans")
        .await
        .unwrap();
    assert_eq!(metadata.media.title, "一部剧集");
    assert_eq!(metadata.media.overview, "中文简介。");
    assert_eq!(metadata.media.provider, MetadataProviderKind::Tvdb);
    assert_eq!(metadata.countries, vec!["usa"]);
    assert_eq!(metadata.runtime_minutes, Some(45));
    assert_eq!(metadata.seasons.len(), 1);
    assert_eq!(metadata.seasons[0].id, 4201);
    assert_eq!(
        provider(&server)
            .details(42, "tv", "en")
            .await
            .unwrap()
            .title,
        "A Series"
    );
}

#[tokio::test]
async fn official_season_collects_all_pages_without_following_server_urls() {
    let server = MockServer::start().await;
    mount_series(&server, series()).await;
    mount_page(
        &server,
        0,
        vec![episode(2)],
        json!("https://untrusted.invalid/stolen?page=1"),
    )
    .await;
    mount_page(&server, 1, vec![episode(1)], Value::Null).await;
    let season = provider(&server).season(42, 1, "en").await.unwrap();
    assert_eq!(
        season.id, 4201,
        "Use the actual season ID, never arithmetic IDs"
    );
    assert_eq!(
        season
            .episodes
            .iter()
            .map(|episode| episode.episode)
            .collect::<Vec<_>>(),
        [1, 2]
    );
    assert_eq!(season.episodes[0].rating, 0.0);
}

#[tokio::test]
async fn invalid_identity_duplicate_or_incomplete_episodes_and_pagination_fail() {
    for (rows, next) in [
        (vec![episode(1), episode(1)], Value::Null),
        (
            {
                let mut row = episode(1);
                row["seasonNumber"] = json!(2);
                vec![row]
            },
            Value::Null,
        ),
        (
            {
                let mut row = episode(1);
                row["seriesId"] = json!(999);
                vec![row]
            },
            Value::Null,
        ),
        (vec![episode(1)], json!("?page=0")),
        (vec![episode(1)], json!("?page=2")),
        (vec![episode(1)], json!(123)),
        (vec![], json!("?page=1")),
        (vec![episode(1)], Value::Null),
    ] {
        let server = MockServer::start().await;
        mount_series(&server, series()).await;
        mount_page(&server, 0, rows, next).await;
        assert_eq!(
            provider(&server)
                .season(42, 1, "en")
                .await
                .unwrap_err()
                .code,
            "metadata_response"
        );
    }
    let server = MockServer::start().await;
    mount_series(&server, series()).await;
    mount_page(&server, 0, vec![episode(1)], json!("?page=1")).await;
    mount_page(&server, 1, vec![episode(1)], Value::Null).await;
    assert_eq!(
        provider(&server)
            .season(42, 1, "en")
            .await
            .unwrap_err()
            .code,
        "metadata_response"
    );
}

#[tokio::test]
async fn excessive_pagination_is_bounded_and_missing_seasons_are_explicit() {
    let server = MockServer::start().await;
    let mut value = series();
    value["seasons"][1]["numberOfEpisodes"] = json!(0);
    mount_series(&server, value).await;
    for page in 0..10 {
        mount_page(
            &server,
            page,
            vec![episode(page + 1)],
            json!(format!("?page={}", page + 1)),
        )
        .await;
    }
    assert_eq!(
        provider(&server)
            .season(42, 1, "en")
            .await
            .unwrap_err()
            .code,
        "metadata_response"
    );
    assert_eq!(
        provider(&server)
            .season(42, 9, "en")
            .await
            .unwrap_err()
            .code,
        "not_found"
    );
}

#[tokio::test]
async fn imdb_lookup_uses_documented_remote_id_query() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/search"))
        .and(query_param("remote_id", "tt1234567"))
        .and(query_param("type", "series"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data": [series()]})))
        .expect(1)
        .mount(&server)
        .await;
    let result = provider(&server)
        .find_by_imdb("tt1234567", "tv", "en")
        .await
        .unwrap();
    assert_eq!(result[0].imdb_id.as_deref(), Some("tt1234567"));
    assert_eq!(result[0].provider, MetadataProviderKind::Tvdb);
}

#[tokio::test]
async fn invalid_inputs_credentials_authentication_and_unsafe_artwork_fail_explicitly() {
    let server = MockServer::start().await;
    let mut provider = provider(&server);
    assert_eq!(
        provider.discover("", "tv", "en").await.unwrap_err().code,
        "browse_request"
    );
    assert_eq!(
        provider
            .find_by_imdb("bad", "tv", "en")
            .await
            .unwrap_err()
            .code,
        "validation"
    );
    assert_eq!(
        provider.season(0, 1, "en").await.unwrap_err().code,
        "validation"
    );
    provider.token.clear();
    assert_eq!(
        provider
            .discover("series", "tv", "en")
            .await
            .unwrap_err()
            .code,
        "credentials"
    );
    assert!(server.received_requests().await.unwrap().is_empty());
    provider.token = "token".into();
    Mock::given(method("GET"))
        .and(path("/search"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;
    assert_eq!(
        provider
            .discover("series", "tv", "en")
            .await
            .unwrap_err()
            .code,
        "authentication"
    );
    server.reset().await;
    let mut value = series();
    value["image"] = json!("https://evil.example/poster.jpg");
    Mock::given(method("GET"))
        .and(path("/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data": [value]})))
        .mount(&server)
        .await;
    assert_eq!(
        provider
            .discover("series", "tv", "en")
            .await
            .unwrap_err()
            .code,
        "metadata_response"
    );
}

struct TestVault;
impl moviepilot_core::vault::Vault for TestVault {
    fn get(&self, key: &str) -> moviepilot_core::Result<String> {
        if [
            "tvdb_token",
            "tmdb_token",
            "prowlarr_key",
            "qbittorrent_password",
        ]
        .contains(&key)
        {
            Ok("token".into())
        } else {
            Err(moviepilot_core::AppError::new("credentials", "missing"))
        }
    }
    fn set(&self, _: &str, _: &str) -> moviepilot_core::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn same_numeric_ids_keep_their_source_after_switching_discovery_settings() {
    let server = MockServer::start().await;
    mount_series(&server, series()).await;
    mount_page(&server, 0, vec![episode(1), episode(2)], Value::Null).await;
    Mock::given(method("GET"))
        .and(path("/tv/42"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": 42, "name": "TMDB title with the same number", "original_name": "TMDB original",
            "first_air_date": "2025-01-01", "overview": "Different title", "vote_average": 8.0,
            "seasons": [], "credits": {"cast": [], "crew": []}
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data": [series()]})))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/search/tv"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"results": [{
                "id": 42, "name": "TMDB search title", "vote_average": 8.0
            }]})),
        )
        .expect(1)
        .mount(&server)
        .await;
    let root = tempfile::tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault)).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.tvdb_url = server.uri();
    settings.tmdb_url = server.uri();
    settings.metadata_provider = MetadataProviderKind::Tvdb;
    engine.save_settings(settings.clone()).unwrap();
    let selected: Vec<Media> = serde_json::from_value(
        engine
            .execute(CommandRequest::Discover {
                provider: None,
                query: "series".into(),
                kind: "tv".into(),
            })
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(selected[0].provider, MetadataProviderKind::Tvdb);
    let explicit_tmdb = engine
        .execute(CommandRequest::Discover {
            query: "series".into(),
            kind: "tv".into(),
            provider: Some(MetadataProviderKind::Tmdb),
        })
        .await
        .unwrap();
    assert_eq!(explicit_tmdb[0]["provider"], "tmdb");
    assert_eq!(explicit_tmdb[0]["title"], "TMDB search title");
    let legacy: CommandRequest = serde_json::from_value(json!({
        "type": "media_details", "args": {"id": 42, "kind": "tv"}
    }))
    .unwrap();
    let tmdb = engine.execute(legacy).await.unwrap();
    assert_eq!(tmdb["media"]["provider"], "tmdb");
    assert_eq!(tmdb["media"]["title"], "TMDB title with the same number");
    settings.metadata_provider = MetadataProviderKind::Tmdb;
    engine.save_settings(settings).unwrap();
    let tvdb = engine
        .execute(CommandRequest::MediaDetails {
            id: selected[0].id,
            kind: "tv".into(),
            provider: Some(selected[0].provider),
        })
        .await
        .unwrap();
    assert_eq!(tvdb["media"]["provider"], "tvdb");
    assert_eq!(tvdb["media"]["title"], "A Series");
    let season = engine
        .execute(CommandRequest::MediaSeason {
            id: 42,
            season: 1,
            provider: Some(MetadataProviderKind::Tvdb),
        })
        .await
        .unwrap();
    assert_eq!(season["id"], 4201);
}

#[tokio::test]
async fn tvdb_titles_without_a_cross_link_match_by_canonical_title_and_year() {
    let server = MockServer::start().await;
    mount_series(&server, series()).await;
    Mock::given(path("/find/42"))
        .and(query_param("external_source", "tvdb_id"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"tv_results": []})))
        .expect(1)
        .mount(&server)
        .await;
    for (title, results) in [
        ("Original Series", json!([])),
        (
            "A Series",
            json!([
                {"id": 83, "name": "A Series", "first_air_date": "1996-04-05"},
                {"id": 84, "name": "A Series", "first_air_date": "2026-04-05"},
                {"id": 85, "name": "A Different Series", "first_air_date": "2026-04-05"}
            ]),
        ),
    ] {
        Mock::given(path("/search/tv"))
            .and(query_param("query", title))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "page": 1, "total_pages": 1, "total_results": results.as_array().unwrap().len(),
                "results": results
            })))
            .expect(1)
            .mount(&server)
            .await;
    }
    let root = tempfile::tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault)).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.language = "en".into();
    settings.tvdb_url = server.uri();
    settings.tmdb_url = server.uri();
    engine.save_settings(settings).unwrap();
    let media = serde_json::from_value(json!({
        "id": 42, "provider": "tvdb", "kind": "tv", "title": "Old display name",
        "original_title": "", "year": "2025", "overview": "", "rating": 0
    }))
    .unwrap();
    let candidates = engine
        .execute(CommandRequest::FindTmdbIdentity { media })
        .await
        .unwrap();
    assert_eq!(candidates.as_array().unwrap().len(), 1);
    assert_eq!(candidates[0]["id"], 84);
    assert_eq!(candidates[0]["provider"], "tmdb");
}

#[tokio::test]
async fn tvdb_remote_imdb_id_survives_restart_and_acquires_a_matching_release() {
    let server = MockServer::start().await;
    let mut details = series();
    details["remoteIds"] = json!([{"sourceName": "IMDB", "id": "tt1234567"}]);
    mount_series(&server, details).await;
    Mock::given(path("/find/42"))
        .and(query_param("external_source", "tvdb_id"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"tv_results": []})))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/find/tt1234567"))
        .and(query_param("external_source", "imdb_id"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "tv_results": [{"id": 84, "name": "A Series", "first_air_date": "2026-04-05"}]
        })))
        .expect(1)
        .mount(&server)
        .await;
    let root = tempfile::tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault)).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.tvdb_url = server.uri();
    settings.tmdb_url = server.uri();
    settings.prowlarr_url = server.uri();
    settings.qbittorrent_url = server.uri();
    settings.qbittorrent_username = "admin".into();
    engine.save_settings(settings).unwrap();
    let media = serde_json::from_value(json!({
        "id": 42, "provider": "tvdb", "kind": "tv", "title": "A Series",
        "original_title": "Original Series", "year": "2026", "overview": "",
        "poster": null, "backdrop": null, "rating": 0.0
    }))
    .unwrap();
    let candidates = engine
        .execute(CommandRequest::FindTmdbIdentity { media })
        .await
        .unwrap();
    assert_eq!(candidates.as_array().unwrap().len(), 1);
    assert_eq!(candidates[0]["id"], 84);
    assert_eq!(candidates[0]["provider"], "tmdb");
    assert_eq!(candidates[0]["imdb_id"], "tt1234567");
    let subscription = serde_json::from_value(json!({
        "id": "", "media": candidates[0], "query": "A Series", "min_seeders": 1,
        "required": "", "excluded": "", "enabled": true, "last_run": null, "search_imdb": true,
        "source": "search", "season": 1, "start_episode": 1, "end_episode": null, "quality": {}
    }))
    .unwrap();
    engine
        .execute(CommandRequest::SaveSubscription { subscription })
        .await
        .unwrap();
    drop(engine);
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault)).unwrap();
    let saved = engine.subscriptions().unwrap();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].media.provider, MetadataProviderKind::Tmdb);
    assert_eq!(saved[0].media.id, 84);
    assert_eq!(saved[0].media.imdb_id.as_deref(), Some("tt1234567"));
    Mock::given(path("/api/v1/search"))
        .and(query_param("query", "{imdbid:tt1234567}"))
        .and(query_param("type", "tvsearch"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([{
            "guid": "episode", "title": "A.Series.S01E01.1080p.WEB-DL",
            "downloadUrl": "magnet:?xt=urn:btih:1111111111111111111111111111111111111111",
            "indexer": "Test", "size": 1024, "seeders": 10, "protocol": "torrent"
        }])))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v2/auth/login"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v2/torrents/add"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
        .expect(1)
        .mount(&server)
        .await;
    engine.run_subscriptions(true).await.unwrap();
    assert_eq!(engine.acquisitions().unwrap().len(), 1);
    assert_eq!(engine.download_history().unwrap().tasks.len(), 1);
}

#[tokio::test]
async fn unsupported_identities_cannot_be_saved_or_used_as_tmdb_organization_paths() {
    let server = MockServer::start().await;
    mount_series(&server, series()).await;
    let media = provider(&server).details(42, "tv", "en").await.unwrap();
    let root = tempfile::tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault)).unwrap();
    let subscription: Subscription = serde_json::from_value(json!({
        "id": "", "media": media, "query": "A Series", "min_seeders": 1,
        "required": "", "excluded": "", "enabled": true, "last_run": null,
        "source": "search", "season": 1, "start_episode": 1, "end_episode": null, "quality": {}
    }))
    .unwrap();
    assert_eq!(
        engine.save_subscription(subscription).unwrap_err().code,
        "metadata_identity"
    );
    assert_eq!(
        engine
            .preview_organization("unreachable", media)
            .await
            .unwrap_err()
            .code,
        "metadata_identity"
    );
    assert!(engine.subscriptions().unwrap().is_empty());
}

#[tokio::test]
async fn persisted_non_tmdb_reviews_cannot_reenter_tmdb_scrape_organizer_or_library_matching() {
    let server = MockServer::start().await;
    mount_series(&server, series()).await;
    let media = provider(&server).details(42, "tv", "en").await.unwrap();
    let temporary = tempfile::tempdir().unwrap();
    let engine = Engine::with_vault(temporary.path(), Arc::new(TestVault)).unwrap();
    let item: LibraryItem = serde_json::from_value(json!({
        "id": "foreign-item", "media": media, "path": "unreachable.mkv", "added_at": "2026-01-01"
    }))
    .unwrap();
    engine.db.put("library", &item.id, &item).unwrap();
    assert_eq!(
        engine
            .preview_scrape(
                &item.id,
                ScrapeOptions {
                    nfo: true,
                    artwork: false,
                    series_root: None,
                    replace_existing: false,
                    all_season_artwork: false,
                }
            )
            .await
            .unwrap_err()
            .code,
        "metadata_identity"
    );
    engine
        .db
        .put(
            "plans",
            "old-plan",
            &json!({
                "media": media, "library_root": "", "source_signatures": {},
                "plan": {"id": "old-plan", "entries": [], "warnings": []}
            }),
        )
        .unwrap();
    assert_eq!(
        engine
            .execute_organization("old-plan")
            .await
            .unwrap_err()
            .code,
        "metadata_identity"
    );
    engine.db.put("scrape_plans", "old-scrape", &json!({
        "plan": {"id": "old-scrape", "item_id": item.id, "media": media, "source": "unreachable.mkv",
                 "language": "en", "entries": [], "created_at": "2026-01-01"},
        "item": item, "root": "", "signature": "", "series_root": null
    })).unwrap();
    assert_eq!(
        engine.execute_scrape("old-scrape").await.unwrap_err().code,
        "metadata_identity"
    );
    engine.db.put("library_match_plans", "old-match", &json!({
        "plan": {"id": "old-match", "root": "", "language": "en", "created_at": "2026-01-01", "entries": [{
            "file_id": "file", "path": "unreachable.mkv", "query": "A Series", "kind": "tv", "year": 2026,
            "season": 1, "episodes": [1], "candidates": [media], "recommended_id": 42,
            "truncated": false, "replaces": null, "error": null
        }]}, "policy_revision": "", "metadata_url": "", "accepted": {}
    })).unwrap();
    assert_eq!(
        engine
            .execute_library_matches(
                "old-match".into(),
                vec![LibraryMatchSelection {
                    file_id: "file".into(),
                    media_id: 42,
                    season: Some(1),
                    episodes: vec![1],
                }]
            )
            .await
            .unwrap_err()
            .code,
        "metadata_identity"
    );
}

#[test]
fn old_media_defaults_to_tmdb_and_new_documents_preserve_their_source() {
    let value = json!({"id": 42, "kind": "tv", "title": "Old title", "original_title": "",
        "year": "2026", "overview": "", "poster": null, "backdrop": null, "rating": 0.0});
    let mut media: Media = serde_json::from_value(value).unwrap();
    assert_eq!(media.provider, MetadataProviderKind::Tmdb);
    media.provider = MetadataProviderKind::Tvdb;
    let restored: Media = serde_json::from_value(serde_json::to_value(media).unwrap()).unwrap();
    assert_eq!(restored.provider, MetadataProviderKind::Tvdb);
}
