use moviepilot_core::{
    catalog,
    models::*,
    providers::{client, CatalogProvider, MetadataProvider, Tmdb},
};
use serde_json::{json, Value};
use wiremock::{
    matchers::{header, method, path, query_param},
    Mock, MockServer, ResponseTemplate,
};

fn provider(server: &MockServer) -> Tmdb {
    Tmdb {
        client: client().unwrap(),
        base: server.uri(),
        token: "private-catalog-token".into(),
    }
}
fn row(id: u32) -> Value {
    json!({"id":id,"title":format!("Film {id}"),"name":format!("Show {id}"),"release_date":"2026-03-01","first_air_date":"2025-02-01","vote_average":8.4,"poster_path":"/poster.jpg","backdrop_path":"//other.example/image.jpg"})
}
fn page(rows: Vec<Value>) -> Value {
    json!({"page":1,"total_pages":1,"total_results":rows.len(),"results":rows})
}

#[tokio::test]
async fn localized_paging_filters_and_search_keep_wire_details_in_rust() {
    let server = MockServer::start().await;
    let tmdb = provider(&server);
    Mock::given(method("GET"))
        .and(path("/discover/movie"))
        .and(header("Authorization", "Bearer private-catalog-token"))
        .and(query_param("language", "zh-CN"))
        .and(query_param("page", "2"))
        .and(query_param("include_adult", "false"))
        .and(query_param("with_genres", "18,28"))
        .and(query_param("primary_release_year", "2026"))
        .and(query_param("sort_by", "vote_average.desc"))
        .and(query_param("vote_count.gte", "100"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"page":2,"total_pages":900,"total_results":18000,"results":[row(42),row(42)]}),
        ))
        .expect(1)
        .mount(&server)
        .await;
    let result = tmdb
        .browse(
            &BrowseRequest {
                source: BrowseSource::Filtered,
                page: 2,
                genre_ids: vec![18, 28],
                year: Some(2026),
                sort: BrowseSort::Rating,
                ..Default::default()
            },
            "zh-Hans",
        )
        .await
        .unwrap();
    assert_eq!(result.page, 2);
    assert_eq!(result.total_pages, 500);
    assert_eq!(result.items.len(), 1);
    assert_eq!(
        result.items[0].poster.as_deref(),
        Some("https://image.tmdb.org/t/p/w500/poster.jpg")
    );
    assert!(result.items[0].backdrop.is_none());
    assert!(!serde_json::to_string(&result)
        .unwrap()
        .contains("private-catalog-token"));
    Mock::given(path("/discover/tv"))
        .and(query_param("language", "en-US"))
        .and(query_param("first_air_date_year", "2025"))
        .and(query_param("sort_by", "first_air_date.desc"))
        .respond_with(ResponseTemplate::new(200).set_body_json(page(vec![row(43)])))
        .expect(1)
        .mount(&server)
        .await;
    let result = tmdb
        .browse(
            &BrowseRequest {
                kind: "tv".into(),
                source: BrowseSource::Filtered,
                year: Some(2025),
                sort: BrowseSort::ReleaseDate,
                ..Default::default()
            },
            "en",
        )
        .await
        .unwrap();
    assert_eq!(result.items[0].title, "Show 43");
    Mock::given(path("/search/movie"))
        .and(query_param("query", "测试 & Film"))
        .respond_with(ResponseTemplate::new(200).set_body_json(page(vec![])))
        .expect(1)
        .mount(&server)
        .await;
    assert!(tmdb
        .browse(
            &BrowseRequest {
                source: BrowseSource::Search,
                query: " 测试 & Film ".into(),
                ..Default::default()
            },
            "en"
        )
        .await
        .unwrap()
        .items
        .is_empty());
}

#[tokio::test]
async fn movie_search_extracts_explicit_years_and_preserves_literal_movie_titles() {
    let server = MockServer::start().await;
    let tmdb = provider(&server);
    Mock::given(path("/search/movie"))
        .and(query_param("query", "Arrival"))
        .and(query_param("primary_release_year", "2016"))
        .and(query_param("page", "2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"page":2,"total_pages":2,"total_results":21,"results":[row(42)]}),
        ))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/search/movie"))
        .and(query_param("query", "Arrival"))
        .and(query_param("primary_release_year", "2016"))
        .and(query_param("page", "1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(page(vec![row(42)])))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/search/movie"))
        .and(query_param("query", "Blade Runner 2049"))
        .respond_with(ResponseTemplate::new(200).set_body_json(page(vec![row(43)])))
        .expect(1)
        .mount(&server)
        .await;

    let results = tmdb
        .browse(
            &BrowseRequest {
                source: BrowseSource::Search,
                query: "Arrival (2016)".into(),
                page: 2,
                ..Default::default()
            },
            "en",
        )
        .await
        .unwrap();
    assert_eq!(results.page, 2);
    assert_eq!(results.items[0].id, 42);
    let results = tmdb
        .discover("Arrival.2016.1080p.BluRay.mkv", "movie", "en")
        .await
        .unwrap();
    assert_eq!(results[0].id, 42);
    let results = tmdb
        .discover("Blade Runner 2049", "movie", "en")
        .await
        .unwrap();
    assert_eq!(results[0].id, 43);
    let requests = server.received_requests().await.unwrap();
    assert!(requests[2]
        .url
        .query_pairs()
        .all(|(key, _)| key != "primary_release_year"));
}

#[tokio::test]
async fn tv_search_accepts_episode_filenames_and_explicit_premiere_years() {
    let server = MockServer::start().await;
    let tmdb = provider(&server);
    Mock::given(path("/search/tv"))
        .and(query_param("query", "A Show"))
        .and(query_param("first_air_date_year", "2025"))
        .and(query_param("page", "2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"page":2,"total_pages":2,"total_results":21,"results":[row(42)]}),
        ))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/search/tv"))
        .and(query_param("query", "A Show"))
        .and(query_param("first_air_date_year", "2025"))
        .and(query_param("page", "1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(page(vec![row(44)])))
        .with_priority(1)
        .expect(2)
        .mount(&server)
        .await;
    Mock::given(path("/search/tv"))
        .and(query_param("query", "A Show"))
        .and(query_param("page", "1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(page(vec![row(42)])))
        .expect(2)
        .mount(&server)
        .await;
    Mock::given(path("/search/tv"))
        .and(query_param("query", "Star Trek: 30 Years and Beyond"))
        .respond_with(ResponseTemplate::new(200).set_body_json(page(vec![row(43)])))
        .expect(1)
        .mount(&server)
        .await;

    let results = tmdb
        .browse(
            &BrowseRequest {
                source: BrowseSource::Search,
                query: "A Show (2025)".into(),
                kind: "tv".into(),
                page: 2,
                ..Default::default()
            },
            "en",
        )
        .await
        .unwrap();
    assert_eq!(results.items[0].id, 42);
    for query in ["A.Show.2026.S02E03.1080p.WEB-DL.mkv", "A Show S02E03"] {
        assert_eq!(tmdb.discover(query, "tv", "en").await.unwrap()[0].id, 42);
    }
    assert_eq!(
        tmdb.discover("Star Trek: 30 Years and Beyond", "tv", "en")
            .await
            .unwrap()[0]
            .id,
        43
    );
    let requests = server.received_requests().await.unwrap();
    for request in &requests[1..] {
        assert!(request
            .url
            .query_pairs()
            .all(|(key, _)| key != "first_air_date_year"));
    }
    for query in ["A Show S02E03 (2025)", "A Show (2025) S02E03"] {
        assert_eq!(tmdb.discover(query, "tv", "en").await.unwrap()[0].id, 44);
    }
}

#[tokio::test]
async fn catalog_search_resolves_pasted_movie_ids_and_links_on_the_configured_provider() {
    let server = MockServer::start().await;
    let tmdb = provider(&server);
    Mock::given(path("/movie/42"))
        .and(query_param("language", "zh-CN"))
        .respond_with(ResponseTemplate::new(200).set_body_json(row(42)))
        .expect(2)
        .mount(&server)
        .await;
    Mock::given(path("/find/tt0000042"))
        .and(query_param("external_source", "imdb_id"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"movie_results":[row(42)]})))
        .expect(2)
        .mount(&server)
        .await;

    for query in [
        "Film.2026.[tmdbid-42].mkv",
        "https://www.themoviedb.org/movie/42-film",
        "https://www.imdb.com/title/tt0000042/",
        "tt0000042",
    ] {
        let result = tmdb
            .browse(
                &BrowseRequest {
                    source: BrowseSource::Search,
                    query: query.into(),
                    ..Default::default()
                },
                "zh-Hans",
            )
            .await
            .unwrap();
        assert_eq!((result.total_pages, result.total_results), (1, 1));
        assert_eq!(result.items[0].id, 42);
        if query.contains("tt0000042") {
            assert_eq!(result.items[0].imdb_id.as_deref(), Some("tt0000042"));
        }
    }
    let error = tmdb
        .discover("Film.[tmdb-42].[tmdb-43]", "movie", "zh-Hans")
        .await
        .unwrap_err();
    assert_eq!(error.code, "browse_request");
    assert_eq!(server.received_requests().await.unwrap().len(), 4);
}

#[tokio::test]
async fn categories_and_reference_routes_match_selected_media() {
    let server = MockServer::start().await;
    let tmdb = provider(&server);
    for (kind, source, route, reference_id) in [
        (
            "movie",
            BrowseSource::Trending,
            "/trending/movie/week",
            None,
        ),
        ("tv", BrowseSource::Popular, "/tv/popular", None),
        ("movie", BrowseSource::TopRated, "/movie/top_rated", None),
        ("movie", BrowseSource::Upcoming, "/movie/upcoming", None),
        (
            "movie",
            BrowseSource::NowPlaying,
            "/movie/now_playing",
            None,
        ),
        ("tv", BrowseSource::AiringToday, "/tv/airing_today", None),
        ("tv", BrowseSource::OnTheAir, "/tv/on_the_air", None),
        (
            "tv",
            BrowseSource::Recommendations,
            "/tv/42/recommendations",
            Some(42),
        ),
        (
            "movie",
            BrowseSource::Similar,
            "/movie/42/similar",
            Some(42),
        ),
    ] {
        Mock::given(path(route))
            .respond_with(ResponseTemplate::new(200).set_body_json(page(vec![])))
            .expect(1)
            .mount(&server)
            .await;
        tmdb.browse(
            &BrowseRequest {
                kind: kind.into(),
                source,
                reference_id,
                ..Default::default()
            },
            "en",
        )
        .await
        .unwrap();
    }
    server.verify().await;
}

#[test]
fn invalid_browse_inputs_are_rejected_before_network_access() {
    let default = BrowseRequest::default();
    let invalid = vec![
        BrowseRequest {
            kind: "../movie".into(),
            ..default.clone()
        },
        BrowseRequest {
            page: 0,
            ..default.clone()
        },
        BrowseRequest {
            page: 501,
            ..default.clone()
        },
        BrowseRequest {
            source: BrowseSource::Search,
            ..default.clone()
        },
        BrowseRequest {
            query: "hidden".into(),
            ..default.clone()
        },
        BrowseRequest {
            source: BrowseSource::Search,
            query: "x".repeat(201),
            ..default.clone()
        },
        BrowseRequest {
            source: BrowseSource::Filtered,
            genre_ids: vec![18, 18],
            ..default.clone()
        },
        BrowseRequest {
            source: BrowseSource::Filtered,
            genre_ids: vec![0],
            ..default.clone()
        },
        BrowseRequest {
            source: BrowseSource::Filtered,
            year: Some(2201),
            ..default.clone()
        },
        BrowseRequest {
            year: Some(2026),
            ..default.clone()
        },
        BrowseRequest {
            sort: BrowseSort::Rating,
            ..default.clone()
        },
        BrowseRequest {
            source: BrowseSource::Upcoming,
            kind: "tv".into(),
            ..default.clone()
        },
        BrowseRequest {
            source: BrowseSource::OnTheAir,
            ..default.clone()
        },
        BrowseRequest {
            source: BrowseSource::Similar,
            ..default.clone()
        },
        BrowseRequest {
            reference_id: Some(42),
            ..default.clone()
        },
    ];
    for request in invalid {
        assert_eq!(
            catalog::validate(&request).unwrap_err().code,
            "browse_request"
        );
    }
}

#[tokio::test]
async fn malformed_oversized_and_failed_responses_do_not_become_valid_empty_pages() {
    let server = MockServer::start().await;
    let tmdb = provider(&server);
    for value in [
        json!({"results":[]}),
        json!({"page":2,"total_pages":1,"total_results":0,"results":[]}),
        json!({"page":1,"total_pages":0,"total_results":1,"results":[row(42)]}),
        page(vec![json!({"id":42})]),
        page(vec![json!({"id":42,"title":"Film","vote_average":11})]),
        page(vec![row(42); 101]),
    ] {
        server.reset().await;
        Mock::given(path("/trending/movie/week"))
            .respond_with(ResponseTemplate::new(200).set_body_json(value))
            .mount(&server)
            .await;
        assert_eq!(
            tmdb.browse(&BrowseRequest::default(), "en")
                .await
                .unwrap_err()
                .code,
            "metadata_response"
        );
    }
    server.reset().await;
    Mock::given(path("/trending/movie/week"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"page":1,"total_pages":1,"total_results":2,"results":[row(42),{"adult":true}]}),
        ))
        .mount(&server)
        .await;
    assert_eq!(
        tmdb.browse(&BrowseRequest::default(), "en")
            .await
            .unwrap()
            .items
            .len(),
        1
    );
    server.reset().await;
    Mock::given(path("/trending/movie/week"))
        .respond_with(ResponseTemplate::new(200).set_body_string("x".repeat(4 * 1024 * 1024 + 1)))
        .mount(&server)
        .await;
    assert_eq!(
        tmdb.browse(&BrowseRequest::default(), "en")
            .await
            .unwrap_err()
            .code,
        "metadata_limit"
    );
    server.reset().await;
    Mock::given(path("/trending/movie/week"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;
    assert_eq!(
        tmdb.browse(&BrowseRequest::default(), "en")
            .await
            .unwrap_err()
            .code,
        "authentication"
    );
}

#[tokio::test]
async fn person_credits_combine_cast_crew_deduplicate_and_page_by_release_date() {
    let server = MockServer::start().await;
    let tmdb = provider(&server);
    let mut cast = (1..=23)
        .map(|id| {
            let mut value = row(id);
            value["media_type"] = json!("movie");
            value["release_date"] = json!(format!("2026-01-{id:02}"));
            value
        })
        .collect::<Vec<_>>();
    let duplicate = cast[22].clone();
    cast.push(json!({"media_type":"tv"}));
    cast.push(json!({"media_type":"movie","adult":true}));
    Mock::given(path("/person/7/combined_credits"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"id":7,"cast":cast,"crew":[duplicate]})),
        )
        .expect(2)
        .mount(&server)
        .await;
    let request = BrowseRequest {
        source: BrowseSource::PersonCredits,
        reference_id: Some(7),
        ..Default::default()
    };
    let first = tmdb.browse(&request, "en").await.unwrap();
    assert_eq!(first.total_results, 23);
    assert_eq!(first.total_pages, 2);
    assert_eq!(first.items.len(), 20);
    assert_eq!(first.items[0].id, 23);
    let second = tmdb
        .browse(&BrowseRequest { page: 2, ..request }, "en")
        .await
        .unwrap();
    assert_eq!(
        second.items.iter().map(|m| m.id).collect::<Vec<_>>(),
        vec![3, 2, 1]
    );
}

#[tokio::test]
async fn localized_person_genre_and_season_details_validate_identity_and_preserve_legacy_data() {
    let server = MockServer::start().await;
    let tmdb = provider(&server);
    Mock::given(path("/person/7"))
        .and(query_param("language", "zh-CN"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"id":7,"name":"演员","biography":"简介","profile_path":"/actor.jpg"}),
        ))
        .mount(&server)
        .await;
    let person = tmdb.person(7, "zh-Hans").await.unwrap();
    assert_eq!(person.name, "演员");
    assert!(person.profile.unwrap().ends_with("/actor.jpg"));
    Mock::given(path("/genre/tv/list"))
        .and(query_param("language", "zh-CN"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"genres":[{"id":18,"name":"剧情"}]})),
        )
        .mount(&server)
        .await;
    assert_eq!(tmdb.genres("tv", "zh-Hans").await.unwrap()[0].name, "剧情");
    let mut metadata = row(42);
    metadata["status"] = json!("Returning Series");
    metadata["credits"] = json!({"cast":[{"id":7,"name":"演员"}]});
    metadata["seasons"] = json!([
        {"id":102,"season_number":2,"episode_count":8,"name":"第二季"},
        {"id":100,"season_number":0,"episode_count":1,"name":"特别篇"}
    ]);
    metadata["next_episode_to_air"] =
        json!({"season_number":2,"episode_number":9,"name":"下一集","air_date":"2026-11-01"});
    Mock::given(path("/tv/42"))
        .respond_with(ResponseTemplate::new(200).set_body_json(metadata.clone()))
        .mount(&server)
        .await;
    let details = tmdb.rich_details(42, "tv", "zh-Hans").await.unwrap();
    assert_eq!(
        details.seasons.iter().map(|s| s.season).collect::<Vec<_>>(),
        vec![0, 2]
    );
    assert_eq!(details.cast[0].id, Some(7));
    assert_eq!(details.next_episode.as_ref().unwrap().episode, 9);
    assert!(matches!(details.status, ProductionState::Returning));
    let mut old = serde_json::to_value(&details).unwrap();
    for field in ["status", "seasons", "episode_count", "next_episode"] {
        old.as_object_mut().unwrap().remove(field);
    }
    old["cast"][0].as_object_mut().unwrap().remove("id");
    let legacy: MediaMetadata = serde_json::from_value(old).unwrap();
    assert!(legacy.seasons.is_empty());
    assert!(legacy.cast[0].id.is_none());
    server.reset().await;
    metadata["next_episode_to_air"]["season_number"] = json!(100);
    Mock::given(path("/tv/42"))
        .respond_with(ResponseTemplate::new(200).set_body_json(metadata))
        .mount(&server)
        .await;
    assert_eq!(
        tmdb.rich_details(42, "tv", "en").await.unwrap_err().code,
        "metadata_response"
    );
    Mock::given(path("/person/8"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id":7,"name":"Wrong"})))
        .mount(&server)
        .await;
    assert_eq!(
        tmdb.person(8, "en").await.unwrap_err().code,
        "metadata_response"
    );
    Mock::given(path("/genre/movie/list"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(
                json!({"genres":[{"id":18,"name":"Drama"},{"id":18,"name":"Again"}]}),
            ),
        )
        .mount(&server)
        .await;
    assert_eq!(
        tmdb.genres("movie", "en").await.unwrap_err().code,
        "metadata_response"
    );
}
