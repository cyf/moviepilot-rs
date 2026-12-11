use moviepilot_core::{
    commands::CommandRequest,
    models::*,
    providers::{client, CatalogProvider, Tmdb},
    vault::Vault,
    AppError, Engine, Result,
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
        token: "private-filter-token".into(),
    }
}
fn empty() -> Value {
    json!({"page":1,"total_pages":0,"total_results":0,"results":[]})
}
fn request() -> BrowseRequest {
    BrowseRequest {
        source: BrowseSource::Filtered,
        ..Default::default()
    }
}
async fn options(server: &MockServer) {
    for (route, body) in [
        (
            "/configuration/languages",
            json!([{"iso_639_1":"zh","english_name":"Chinese","name":"中文"},{"iso_639_1":"en","english_name":"English","name":"English"}]),
        ),
        (
            "/configuration/countries",
            json!([{"iso_3166_1":"US","english_name":"United States","native_name":"United States"},{"iso_3166_1":"CN","english_name":"China","native_name":"中国"}]),
        ),
    ] {
        Mock::given(method("GET"))
            .and(path(route))
            .and(header("Authorization", "Bearer private-filter-token"))
            .and(query_param("language", "zh-CN"))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .mount(server)
            .await;
    }
}

#[tokio::test]
async fn complete_movie_filters_are_typed_and_parameter_encoded_without_credential_exposure() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/discover/movie"))
        .and(header("Authorization", "Bearer private-filter-token"))
        .and(query_param("language", "zh-CN"))
        .and(query_param("with_genres", "18|28"))
        .and(query_param("with_original_language", "zh"))
        .and(query_param("with_origin_country", "CN"))
        .and(query_param("vote_average.gte", "7.5"))
        .and(query_param("vote_count.gte", "25"))
        .and(query_param("release_date.gte", "2024-02-29"))
        .and(query_param("release_date.lte", "2026-12-31"))
        .and(query_param("with_keywords", "12,34"))
        .and(query_param("with_watch_providers", "8|9"))
        .and(query_param("watch_region", "US"))
        .and(query_param("sort_by", "vote_average.asc"))
        .respond_with(ResponseTemplate::new(200).set_body_json(empty()))
        .expect(1)
        .mount(&server)
        .await;
    let filters = BrowseFilters {
        original_language: Some("zh".into()),
        origin_country: Some("CN".into()),
        min_rating: Some(7.5),
        min_votes: Some(25),
        release_from: Some("2024-02-29".into()),
        release_to: Some("2026-12-31".into()),
        genre_match: BrowseMatch::Any,
        keyword_ids: vec![12, 34],
        watch_provider_ids: vec![8, 9],
        watch_provider_match: BrowseMatch::Any,
        watch_region: Some("US".into()),
        ..Default::default()
    };
    let result = provider(&server)
        .browse(
            &BrowseRequest {
                sort: BrowseSort::RatingAscending,
                genre_ids: vec![18, 28],
                filters: Some(filters),
                ..request()
            },
            "zh-Hans",
        )
        .await
        .unwrap();
    assert!(result.items.is_empty());
    assert!(!serde_json::to_string(&result)
        .unwrap()
        .contains("private-filter-token"));
    let calls = server.received_requests().await.unwrap();
    assert_eq!(calls.len(), 1);
    let params = calls[0].url.query_pairs().collect::<Vec<_>>();
    assert_eq!(
        params
            .iter()
            .filter(|(key, _)| key == "vote_count.gte")
            .count(),
        1
    );
    assert!(!params
        .iter()
        .any(|(key, _)| key == "filters" || key == "api_key"));
}

#[tokio::test]
async fn tv_dates_six_sort_directions_and_explicit_zero_votes_preserve_legacy_defaults() {
    let server = MockServer::start().await;
    let tmdb = provider(&server);
    for (kind, sort, expected) in [
        ("movie", BrowseSort::Popularity, "popularity.desc"),
        ("movie", BrowseSort::PopularityAscending, "popularity.asc"),
        ("movie", BrowseSort::Rating, "vote_average.desc"),
        ("movie", BrowseSort::RatingAscending, "vote_average.asc"),
        (
            "movie",
            BrowseSort::ReleaseDate,
            "primary_release_date.desc",
        ),
        (
            "movie",
            BrowseSort::ReleaseDateAscending,
            "primary_release_date.asc",
        ),
        ("tv", BrowseSort::ReleaseDate, "first_air_date.desc"),
        ("tv", BrowseSort::ReleaseDateAscending, "first_air_date.asc"),
    ] {
        Mock::given(path(format!("/discover/{kind}")))
            .and(query_param("sort_by", expected))
            .respond_with(ResponseTemplate::new(200).set_body_json(empty()))
            .up_to_n_times(1)
            .expect(1)
            .mount(&server)
            .await;
        tmdb.browse(
            &BrowseRequest {
                kind: kind.into(),
                sort,
                filters: Some(BrowseFilters {
                    min_votes: Some(0),
                    ..Default::default()
                }),
                ..request()
            },
            "en",
        )
        .await
        .unwrap();
    }
    for call in server.received_requests().await.unwrap() {
        assert!(call
            .url
            .query_pairs()
            .any(|(key, value)| key == "vote_count.gte" && value == "0"));
    }
    server.reset().await;
    Mock::given(path("/discover/tv"))
        .and(query_param("first_air_date.gte", "2020-01-01"))
        .and(query_param("first_air_date.lte", "2020-12-31"))
        .and(query_param("first_air_date_year", "2020"))
        .and(query_param("vote_count.gte", "100"))
        .and(query_param("with_keywords", "1|2"))
        .and(query_param("with_watch_providers", "3,4"))
        .respond_with(ResponseTemplate::new(200).set_body_json(empty()))
        .expect(1)
        .mount(&server)
        .await;
    tmdb.browse(
        &BrowseRequest {
            kind: "tv".into(),
            sort: BrowseSort::Rating,
            year: Some(2020),
            filters: Some(BrowseFilters {
                release_from: Some("2020-01-01".into()),
                release_to: Some("2020-12-31".into()),
                keyword_ids: vec![1, 2],
                keyword_match: BrowseMatch::Any,
                watch_provider_ids: vec![3, 4],
                watch_region: Some("CN".into()),
                ..Default::default()
            }),
            ..request()
        },
        "en",
    )
    .await
    .unwrap();
    assert!(!server.received_requests().await.unwrap()[0]
        .url
        .query_pairs()
        .any(|(key, _)| key.starts_with("release_date")));
}

#[tokio::test]
async fn invalid_filter_combinations_fail_before_credentials_or_network() {
    struct NoVault;
    impl Vault for NoVault {
        fn get(&self, _: &str) -> Result<String> {
            panic!("Invalid filters must not access credentials")
        }
        fn set(&self, _: &str, _: &str) -> Result<()> {
            panic!("Read-only discovery must not write credentials")
        }
    }
    let root = tempfile::tempdir().unwrap();
    let engine = Arc::new(Engine::with_vault(root.path(), Arc::new(NoVault)).unwrap());
    for filters in [
        BrowseFilters {
            original_language: Some("zh-Hans".into()),
            ..Default::default()
        },
        BrowseFilters {
            original_language: Some("en&query=x".into()),
            ..Default::default()
        },
        BrowseFilters {
            origin_country: Some("us".into()),
            ..Default::default()
        },
        BrowseFilters {
            min_rating: Some(10.1),
            ..Default::default()
        },
        BrowseFilters {
            min_rating: Some(-0.1),
            ..Default::default()
        },
        BrowseFilters {
            min_rating: Some(f64::NAN),
            ..Default::default()
        },
        BrowseFilters {
            min_rating: Some(f64::INFINITY),
            ..Default::default()
        },
        BrowseFilters {
            min_votes: Some(1_000_000_001),
            ..Default::default()
        },
        BrowseFilters {
            release_from: Some("2025-02-29".into()),
            ..Default::default()
        },
        BrowseFilters {
            release_from: Some("2026-2-01".into()),
            ..Default::default()
        },
        BrowseFilters {
            release_from: Some("1869-12-31".into()),
            ..Default::default()
        },
        BrowseFilters {
            release_from: Some("2026-01-02".into()),
            release_to: Some("2026-01-01".into()),
            ..Default::default()
        },
        BrowseFilters {
            keyword_ids: vec![1, 1],
            ..Default::default()
        },
        BrowseFilters {
            keyword_ids: vec![0],
            ..Default::default()
        },
        BrowseFilters {
            keyword_ids: (1..=21).collect(),
            ..Default::default()
        },
        BrowseFilters {
            watch_provider_ids: vec![1],
            ..Default::default()
        },
        BrowseFilters {
            watch_provider_ids: vec![1, 1],
            watch_region: Some("CN".into()),
            ..Default::default()
        },
        BrowseFilters {
            watch_region: Some("USA".into()),
            ..Default::default()
        },
    ] {
        let error = engine
            .execute(CommandRequest::Browse {
                request: BrowseRequest {
                    filters: Some(filters),
                    ..request()
                },
            })
            .await
            .unwrap_err();
        assert_eq!(error.code, "browse_filters");
    }
    for source in [
        BrowseSource::Trending,
        BrowseSource::Search,
        BrowseSource::Similar,
    ] {
        let req = BrowseRequest {
            source,
            query: if source == BrowseSource::Search {
                "Film".into()
            } else {
                String::new()
            },
            reference_id: if source == BrowseSource::Similar {
                Some(42)
            } else {
                None
            },
            filters: Some(BrowseFilters {
                min_votes: Some(10),
                ..Default::default()
            }),
            ..Default::default()
        };
        assert_eq!(
            engine
                .execute(CommandRequest::Browse { request: req })
                .await
                .unwrap_err()
                .code,
            "browse_filters"
        );
    }
    for (kind, region) in [("music", None), ("movie", Some("us"))] {
        assert!(engine
            .execute(CommandRequest::CatalogOptions {
                kind: kind.into(),
                region: region.map(str::to_owned)
            })
            .await
            .is_err());
    }
    for (query, page) in [("", 1), ("x\n", 1), ("x", 0), ("x", 501)] {
        assert_eq!(
            engine
                .execute(CommandRequest::CatalogKeywords {
                    query: query.into(),
                    page
                })
                .await
                .unwrap_err()
                .code,
            "browse_filters"
        );
    }
    assert!(engine.db.list::<Value>("subscriptions").unwrap().is_empty());
}

#[tokio::test]
async fn localized_filter_choices_are_bounded_named_and_region_specific() {
    let server = MockServer::start().await;
    options(&server).await;
    Mock::given(path("/watch/providers/tv"))
        .and(query_param("watch_region","CN"))
        .and(query_param("language","zh-CN"))
        .and(header("Authorization","Bearer private-filter-token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"results":[{"provider_id":9,"provider_name":"Prime","logo_path":"private-wire-field"},{"provider_id":8,"provider_name":"Netflix"}]}))).expect(1).mount(&server).await;
    let result = provider(&server)
        .catalog_options("tv", Some("CN"), "zh-Hans")
        .await
        .unwrap();
    assert_eq!(
        result
            .languages
            .iter()
            .map(|v| v.code.as_str())
            .collect::<Vec<_>>(),
        ["zh", "en"]
    );
    assert_eq!(result.countries[0].native_name, "中国");
    assert_eq!(result.watch_providers[0].name, "Netflix");
    let public = serde_json::to_string(&result).unwrap();
    for private in [
        "private-wire-field",
        "private-filter-token",
        "provider_id",
        "iso_639_1",
    ] {
        assert!(!public.contains(private));
    }
    assert_eq!(server.received_requests().await.unwrap().len(), 3);
}

#[tokio::test]
async fn malformed_choice_responses_never_publish_a_partial_catalog() {
    for (route, body) in [
        (
            "/configuration/languages",
            json!([{"iso_639_1":"en","english_name":"English","name":""},{"iso_639_1":"en","english_name":"English","name":""}]),
        ),
        (
            "/configuration/countries",
            json!([{"iso_3166_1":"us","english_name":"US","native_name":""}]),
        ),
        (
            "/configuration/languages",
            json!([{"iso_639_1":"en","english_name":"","name":""}]),
        ),
        (
            "/configuration/languages",
            json!(vec![
                json!({"iso_639_1":"en","english_name":"English","name":""});
                401
            ]),
        ),
        (
            "/watch/providers/movie",
            json!({"results":[{"provider_id":0,"provider_name":"Bad"}]}),
        ),
        (
            "/watch/providers/movie",
            json!({"results":[{"provider_id":8,"provider_name":"One"},{"provider_id":8,"provider_name":"Duplicate"}]}),
        ),
        (
            "/watch/providers/movie",
            json!({"results":vec![json!({"provider_id":8,"provider_name":"Large"});1001]}),
        ),
    ] {
        let server = MockServer::start().await;
        options(&server).await;
        Mock::given(path("/watch/providers/movie"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"results":[]})))
            .mount(&server)
            .await;
        Mock::given(path(route))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .with_priority(1)
            .mount(&server)
            .await;
        assert_eq!(
            provider(&server)
                .catalog_options("movie", None, "zh-Hans")
                .await
                .unwrap_err()
                .code,
            "metadata_response"
        );
    }
}

#[tokio::test]
async fn keyword_search_encodes_names_pages_and_rejects_inconsistent_results() {
    let server = MockServer::start().await;
    Mock::given(path("/search/keyword")).and(query_param("query","测试 & time travel")).and(query_param("page","2")).and(query_param("language","zh-CN"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"page":2,"total_pages":900,"total_results":20000,"results":[{"id":12,"name":"time travel"}]}))).expect(1).mount(&server).await;
    let result = provider(&server)
        .catalog_keywords(" 测试 & time travel ", 2, "zh-Hans")
        .await
        .unwrap();
    assert_eq!(result.items[0].id, 12);
    assert_eq!(result.total_pages, 500);
    for body in [
        json!({"page":2,"total_pages":0,"total_results":0,"results":[]}),
        json!({"page":1,"total_pages":0,"total_results":1,"results":[]}),
        json!({"page":1,"total_pages":1,"total_results":1,"results":[{"id":0,"name":"Bad"}]}),
        json!({"page":1,"total_pages":1,"total_results":2,"results":[{"id":1,"name":"Bad"},{"id":1,"name":"Duplicate"}]}),
        json!({"page":1,"total_pages":1,"total_results":1,"results":[{"id":1,"name":"a\n"}]}),
        json!({"page":1,"total_pages":2,"total_results":101,"results":vec![json!({"id":1,"name":"Large"});101]}),
    ] {
        server.reset().await;
        Mock::given(path("/search/keyword"))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .mount(&server)
            .await;
        assert_eq!(
            provider(&server)
                .catalog_keywords("keyword", 1, "en")
                .await
                .unwrap_err()
                .code,
            "metadata_response"
        );
    }
}

#[tokio::test]
async fn choice_and_keyword_authentication_redirect_and_response_limits_remain_actionable() {
    for mode in ["auth", "redirect", "large"] {
        let server = MockServer::start().await;
        let response = match mode {
            "auth" => ResponseTemplate::new(401),
            "redirect" => ResponseTemplate::new(302)
                .insert_header("Location", "https://other.example/options"),
            _ => ResponseTemplate::new(200).set_body_string("x".repeat(4 * 1024 * 1024 + 1)),
        };
        Mock::given(method("GET"))
            .respond_with(response)
            .mount(&server)
            .await;
        let tmdb = provider(&server);
        for error in [
            tmdb.catalog_options("movie", None, "en").await.unwrap_err(),
            tmdb.catalog_keywords("keyword", 1, "en").await.unwrap_err(),
        ] {
            assert!(
                matches!(
                    error.code.as_str(),
                    "authentication" | "service_response" | "metadata_limit"
                ),
                "{}",
                error.code
            );
            assert!(!serde_json::to_string(&error)
                .unwrap()
                .contains("private-filter-token"));
        }
    }
}

#[test]
fn legacy_requests_and_workflow_snapshots_retain_their_original_filter_semantics() {
    let legacy: BrowseRequest = serde_json::from_value(
        json!({"kind":"movie","source":"filtered","genre_ids":[18],"sort":"rating"}),
    )
    .unwrap();
    assert!(legacy.filters.is_none());
    moviepilot_core::catalog::validate(&legacy).unwrap();
    let updated = BrowseRequest {
        filters: Some(BrowseFilters {
            keyword_ids: vec![12],
            ..Default::default()
        }),
        ..legacy
    };
    let saved = serde_json::to_value(&updated).unwrap();
    let restored: BrowseRequest = serde_json::from_value(saved).unwrap();
    assert_eq!(restored.filters.unwrap().keyword_ids, vec![12]);
    assert!(serde_json::from_value::<BrowseRequest>(
        json!({"filters":{"unknown_wire_parameter":"must not pass through"}})
    )
    .is_err());
    let invalid = AppError::new("browse_filters", "Invalid filters");
    assert!(!invalid.retryable);
}
