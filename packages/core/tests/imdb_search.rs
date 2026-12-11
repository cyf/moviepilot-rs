use moviepilot_core::{
    models::*,
    providers::{self, IndexerProvider, MetadataProvider, Prowlarr, SiteProvider, Tmdb},
    sites::DirectSite,
};
use serde_json::json;
use wiremock::{
    matchers::{method, path, query_param},
    Mock, MockServer, ResponseTemplate,
};

#[tokio::test]
async fn prowlarr_imdb_requests_use_public_query_tokens_and_media_types() {
    let server = MockServer::start().await;
    for kind in [ResourceMediaKind::Movie, ResourceMediaKind::Tv] {
        Mock::given(method("GET"))
            .and(path("/api/v1/search"))
            .and(query_param("query", "{imdbid:tt0000042}"))
            .and(query_param(
                "type",
                if kind == ResourceMediaKind::Movie {
                    "movie"
                } else {
                    "tvsearch"
                },
            ))
            .and(query_param(
                "categories",
                if kind == ResourceMediaKind::Movie {
                    "2000"
                } else {
                    "5000"
                },
            ))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
            .expect(1)
            .mount(&server)
            .await;
    }
    Mock::given(path("/api/v1/search"))
        .and(query_param("query", "电影 & ?#"))
        .and(query_param("type", "search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .expect(1)
        .mount(&server)
        .await;
    let provider = Prowlarr {
        client: providers::client().unwrap(),
        base: server.uri(),
        key: "isolated-key".into(),
    };
    for kind in [ResourceMediaKind::Movie, ResourceMediaKind::Tv] {
        provider
            .search_query(&ResourceQuery::Imdb {
                id: "tt0000042".into(),
                kind,
            })
            .await
            .unwrap();
    }
    provider.search("  电影 & ?#  ").await.unwrap();
    for request in server.received_requests().await.unwrap() {
        assert!(request
            .url
            .query_pairs()
            .all(|(key, _)| matches!(key.as_ref(), "query" | "type" | "categories")));
        assert_eq!(request.headers["x-api-key"], "isolated-key");
    }
}

#[tokio::test]
async fn categorized_keyword_searches_send_torznab_parent_categories() {
    let server = MockServer::start().await;
    let provider = Prowlarr {
        client: providers::client().unwrap(),
        base: server.uri(),
        key: "isolated-key".into(),
    };
    for (kind, category) in [
        (ResourceMediaKind::Movie, "2000"),
        (ResourceMediaKind::Tv, "5000"),
    ] {
        Mock::given(path("/api/v1/search"))
            .and(query_param("query", "中文 & Title"))
            .and(query_param("type", "search"))
            .and(query_param("categories", category))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
            .expect(1)
            .mount(&server)
            .await;
        provider
            .search_query(&ResourceQuery::Categorized {
                query: " 中文 & Title ".into(),
                kind,
            })
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn keyword_categories_use_the_direct_sites_supported_wire_format() {
    let server = MockServer::start().await;
    Mock::given(path("/api/v1/torrents"))
        .and(query_param("query", "A Show"))
        .and(query_param("categories", "2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "torrents": [] })))
        .expect(1)
        .mount(&server)
        .await;
    let query = ResourceQuery::Categorized {
        query: "A Show".into(),
        kind: ResourceMediaKind::Tv,
    };
    for kind in [SiteKind::Milkie, SiteKind::NexusPhp] {
        let site = DirectSite::new(
            SiteConfig {
                url: server.uri(),
                name: "Fixture".into(),
                kind,
                ..Default::default()
            },
            Some("fixture".into()),
        )
        .unwrap();
        let result = site.search_query_page(&query, 0).await;
        if kind == SiteKind::Milkie {
            assert!(result.unwrap().releases.is_empty());
        } else {
            assert_eq!(result.unwrap_err().code, "site_search_category");
        }
    }
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
}

#[tokio::test]
async fn malformed_search_intents_never_reach_a_provider() {
    let server = MockServer::start().await;
    let provider = Prowlarr {
        client: providers::client().unwrap(),
        base: server.uri(),
        key: "isolated-key".into(),
    };
    for id in [
        "tt42",
        "TT0000042",
        "tt0000042 ",
        "tt１２３４５６７",
        "tt1234567890123",
        "https://www.imdb.com/title/tt0000042/",
        "tt0000042&apiKey=x",
    ] {
        let result = provider
            .search_query(&ResourceQuery::Imdb {
                id: id.into(),
                kind: ResourceMediaKind::Movie,
            })
            .await;
        assert_eq!(result.unwrap_err().code, "resource_query", "{id}");
    }
    for query in ["".into(), " \n ".into(), "a".repeat(501)] {
        assert_eq!(
            provider.search(&query).await.unwrap_err().code,
            "resource_query"
        );
    }
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn nexus_imdb_area_is_site_specific_and_does_not_change_title_searches() {
    let server = MockServer::start().await;
    let html = r#"<table class="torrents"><tr><td class="colhead">Name</td><td class="colhead">Size</td><td class="colhead"><img alt="Seeders" src="seeders.gif"></td></tr><tr><td><a href="details.php?id=42" title="A Film 2026 1080p">A Film</a><a href="download.php?id=42">Download</a></td><td>1 GiB</td><td>5</td></tr></table>"#;
    Mock::given(path("/torrents.php"))
        .respond_with(ResponseTemplate::new(200).set_body_string(html))
        .expect(3)
        .mount(&server)
        .await;
    for area in [Some(4), None] {
        let site = DirectSite::new(
            SiteConfig {
                name: "Fixture".into(),
                url: server.uri(),
                imdb_search_area: area,
                ..Default::default()
            },
            None,
        )
        .unwrap();
        site.search_query_page(
            &ResourceQuery::Imdb {
                id: "tt0000042".into(),
                kind: ResourceMediaKind::Movie,
            },
            0,
        )
        .await
        .unwrap();
        if area.is_some() {
            site.search_query_page(
                &ResourceQuery::Text {
                    query: "A Film".into(),
                },
                0,
            )
            .await
            .unwrap();
        }
    }
    let requests = server.received_requests().await.unwrap();
    for (request, (query, area)) in
        requests
            .iter()
            .zip([("tt0000042", "4"), ("A Film", "0"), ("tt0000042", "0")])
    {
        let params = request
            .url
            .query_pairs()
            .collect::<std::collections::HashMap<_, _>>();
        assert_eq!(params["search"], query);
        assert_eq!(params["search_area"], area);
    }
}

#[tokio::test]
async fn movie_and_tv_metadata_preserve_imdb_ids_and_reject_malformed_values() {
    let server = MockServer::start().await;
    let tmdb = Tmdb {
        client: providers::client().unwrap(),
        base: server.uri(),
        token: "isolated-token".into(),
    };
    for kind in ["movie", "tv"] {
        Mock::given(path(format!("/{kind}/42")))
            .and(query_param("append_to_response", "external_ids,alternative_titles,translations"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id":42,"title":"A Film","name":"A Show","external_ids":{"imdb_id":"tt0000042"}})))
            .expect(1).mount(&server).await;
        assert_eq!(
            tmdb.details(42, kind, "en")
                .await
                .unwrap()
                .imdb_id
                .as_deref(),
            Some("tt0000042")
        );
    }
    for (id, value) in [
        (43, json!(null)),
        (44, json!("")),
        (45, json!("bad-id")),
        (46, json!(42)),
    ] {
        Mock::given(path(format!("/movie/{id}")))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"id":id,"title":"A Film","imdb_id":value})),
            )
            .mount(&server)
            .await;
        let result = tmdb.details(id, "movie", "en").await;
        if id < 45 {
            assert!(result.unwrap().imdb_id.is_none());
        } else {
            assert_eq!(result.unwrap_err().code, "metadata_response");
        }
    }
}
