use super::*;
use wiremock::{
    matchers::{header, method, path, query_param},
    Mock, MockServer, ResponseTemplate,
};

const COOKIE: &str = "uid=7; pass=session";
const TORRENT: &[u8] = b"d4:infod6:lengthi5e4:name15:A.Film.2026.mkv12:piece lengthi16e6:pieces20:12345678901234567890ee";
const LISTING: &str = r#"
<table id="torrent_table"><tbody>
<tr id="torrent7">
<td>Movies</td>
<td><div class="name_left"><a href="/t/7/"><b>A Film 2026 1080p WEB-DL<span>Film description</span></b></a></div>
<span class="imdb_rate"><a href="https://www.imdb.com/title/tt0049406/">IMDb</a></span>
<a class="dl_a" href="/dl/7/">Download</a><img alt="free"></td>
<td>1</td><td></td><td>2026-01-02<br>03:04:05</td>
<td></td><td>1.5 GiB</td><td>14</td><td>1,234 / 2</td>
</tr>
</tbody></table>
"#;

#[tokio::test]
async fn movie_and_tv_queries_use_the_tracker_and_fetch_torrents_on_selection() {
    let server = MockServer::start().await;
    let site = SiteConfig {
        id: uuid::Uuid::new_v4().to_string(),
        name: "ToTheGlory".into(),
        url: format!("http://totheglory.im:{}/", server.address().port()),
        ..Default::default()
    };
    let mut provider = DirectSite::new(site, Some(COOKIE.into())).unwrap();
    provider.client = Client::builder()
        .no_proxy()
        .resolve("totheglory.im", *server.address())
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    Mock::given(method("GET"))
        .and(path("/browse.php"))
        .and(header("cookie", COOKIE))
        .and(query_param("c", "M"))
        .and(query_param("page", "0"))
        .and(query_param("search_field", "A Film & Friends"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_string(LISTING.to_owned() + r#"<a href="?c=M&amp;page=1">Next</a>"#),
        )
        .expect(1)
        .mount(&server)
        .await;
    let page = provider.search_page("A Film & Friends", 0).await.unwrap();
    assert!(page.has_more);
    let [release] = page.releases.as_slice() else {
        panic!("expected one release");
    };
    assert_eq!(release.title, "A Film 2026 1080p WEB-DL");
    assert_eq!(release.description, "Film description");
    assert_eq!(release.seeders, 1234);
    assert_eq!(release.size, 1.5 * 1024_f64.powi(3));
    assert_eq!(release.attributes.imdb_id.as_deref(), Some("tt0049406"));
    assert_eq!(release.attributes.download_volume_factor, Some(0.0));
    assert_eq!(
        release.attributes.published_at.as_deref(),
        Some("2026-01-02T03:04:05+08:00")
    );
    assert!(server.received_requests().await.unwrap().len() == 1);
    Mock::given(method("GET"))
        .and(path("/dl/7/"))
        .and(header("cookie", COOKIE))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(TORRENT))
        .expect(1)
        .mount(&server)
        .await;
    assert_eq!(provider.torrent(release).await.unwrap(), TORRENT);

    let keyword = format!("imdb0049406 分类:{}", TV.join(" 分类:"));
    Mock::given(method("GET"))
        .and(path("/browse.php"))
        .and(query_param("page", "1"))
        .and(query_param("search_field", keyword))
        .respond_with(ResponseTemplate::new(200).set_body_string(LISTING))
        .expect(1)
        .mount(&server)
        .await;
    let page = provider
        .search_query_page(
            &ResourceQuery::Imdb {
                id: "tt0049406".into(),
                kind: ResourceMediaKind::Tv,
            },
            1,
        )
        .await
        .unwrap();
    assert!(!page.has_more);
    assert_eq!(
        page.releases[0].attributes.media_category,
        Some(ReleaseMediaCategory::Video)
    );
}

#[test]
fn rejects_download_links_from_another_origin() {
    let address = url::Url::parse("https://totheglory.im/browse.php").unwrap();
    let html = LISTING.replace("/dl/7/", "https://example.com/dl/7/");
    let error = parse(&html, &address, &SiteConfig::default(), None, 0)
        .err()
        .unwrap();
    assert_eq!(error.code, "site_response");
}
