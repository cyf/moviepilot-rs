use super::*;
use wiremock::{
    matchers::{method, path, query_param},
    Mock, MockServer, ResponseTemplate,
};

#[tokio::test]
async fn eastgame_uses_imdb_area_for_single_ids_and_title_area_for_keywords() {
    let server = MockServer::start().await;
    let mut provider = DirectSite::new(
        SiteConfig {
            name: "TLF".into(),
            url: format!("http://pt.eastgame.org:{}/", server.address().port()),
            ..Default::default()
        },
        None,
    )
    .unwrap();
    provider.client = Client::builder()
        .no_proxy()
        .resolve("pt.eastgame.org", *server.address())
        .build()
        .unwrap();
    let html =
        r#"<table class="torrents"><tr><th>Name</th><th>Size</th><th>Seeders</th></tr></table>"#;
    for (keyword, area) in [
        ("tt0049406", "4"),
        ("Rear Window", "0"),
        ("tt0049406 tt0044081", "0"),
    ] {
        Mock::given(method("GET"))
            .and(path("/torrents.php"))
            .and(query_param("search", keyword))
            .and(query_param("search_area", area))
            .respond_with(ResponseTemplate::new(200).set_body_string(html))
            .expect(1)
            .mount(&server)
            .await;
        assert!(provider
            .search_page(keyword, 0)
            .await
            .unwrap()
            .releases
            .is_empty());
    }
    provider.config.imdb_search_area = Some(2);
    assert_eq!(provider.nexus_search_area("tt0049406", true), 2);
}
