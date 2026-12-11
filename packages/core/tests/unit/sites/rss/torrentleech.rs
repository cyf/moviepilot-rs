use super::*;
fn config(url: &str) -> SiteConfig {
    SiteConfig {
        url: url.into(),
        kind: crate::models::SiteKind::TorrentLeech,
        ..Default::default()
    }
}
#[test]
fn prefers_the_shortest_enabled_rss_feed_for_the_same_family() {
    let html = r#"
            <div>Latest 24 hours: https://rss.torrentleech.org/aaaaaaaaaaaaaaaaaaaa/categories/8</div>
            <div>Latest top 100: https://rss.torrentleech.org/aaaaaaaaaaaaaaaaaaaa</div>
            <a href="https://rss.other.org/bbbbbbbbbbbbbbbbbbbb">foreign</a>
        "#;
    assert_eq!(
        extract(html, &config("https://www.torrentleech.org")).unwrap(),
        "https://rss.torrentleech.org/aaaaaaaaaaaaaaaaaaaa"
    );
}
#[test]
fn rejects_missing_or_foreign_feeds() {
    assert_eq!(
        extract("<p>no feed</p>", &config("https://www.torrentleech.org"))
            .unwrap_err()
            .code,
        "site_rss_response"
    );
    assert_eq!(
        extract(
            r#"https://rss.foreign.example/aaaaaaaaaaaaaaaaaaaa"#,
            &config("https://www.torrentleech.org")
        )
        .unwrap_err()
        .code,
        "site_rss_origin"
    );
}
