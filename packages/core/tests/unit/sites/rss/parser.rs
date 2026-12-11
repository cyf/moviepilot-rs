use super::*;
fn config(url: &str) -> SiteConfig {
    SiteConfig {
        url: url.into(),
        ..Default::default()
    }
}
#[test]
fn upstream_site_parameter_variants_match_complete_domain_boundaries() {
    let common = parameters(&config("https://tracker.example/prefix"));
    for (domain, expected) in [
        ("hdchina.org", vec![("rsscart", "0")]),
        ("audiences.me", vec![("torrent_type", "1"), ("exp", "180")]),
        (
            "u2.dmhy.org",
            vec![("inclautochecked", "1"), ("trackerssl", "1")],
        ),
        ("leaves.red", vec![("paid", "2"), ("search_mode", "0")]),
        (
            "shadowflow.org",
            vec![("paid", "0"), ("search_mode", "0"), ("showrows", "30")],
        ),
        ("pttime.org", vec![("showrows", "10")]),
        ("hddolby.com", vec![("exp", "180")]),
        ("hdhome.org", vec![("exp", "180")]),
        ("pthome.net", vec![("exp", "180")]),
        ("ptsbao.club", vec![("size", "0")]),
        ("hdtime.org", vec![("search_mode", "0")]),
    ] {
        for host in [domain.to_owned(), format!("www.{domain}")] {
            let values = parameters(&config(&format!("https://{host}")));
            for entry in &expected {
                assert!(values.contains(entry), "{host}: {entry:?}");
            }
        }
        assert_eq!(
            parameters(&config(&format!("https://{domain}.example.com"))),
            common
        );
    }
    assert!(!parameters(&config("https://pttime.org"))
        .iter()
        .any(|(key, _)| *key == "search_mode"));
}
#[test]
fn site_selectors_relative_urls_and_html_entities_follow_upstream_variants() {
    for (base, html, expected) in [
            ("https://nexus.example/prefix", "<a class='faqlink other' href='faq.php'>FAQ</a><a class='faqlink' href='rss.php?key=one&amp;rows=50'>RSS</a><a class='faqlink' href='rss.php?key=last'>RSS</a>", "https://nexus.example/prefix/rss.php?key=last"),
            ("https://ourbits.club", "<a class='gen_rsslink' href='/rss.php?key=one&amp;rows=50'>RSS</a>", "https://ourbits.club/rss.php?key=one&rows=50"),
            ("https://et8.org", "<div id='outer'><table><tr><td><a href='/rss.php?key=one'>RSS</a></td></tr></table></div>", "https://et8.org/rss.php?key=one"),
            ("https://hares.top", "<div id='layui-layer100001'><p><a href='/rss.php?key=one'>RSS</a></p></div>", "https://hares.top/rss.php?key=one"),
            ("https://pttime.org", "<div id='outer'><table><tr><td> RSS: https://pttime.org/rss.php?key=one&amp;rows=10 </td></tr></table></div>", "https://pttime.org/rss.php?key=one&rows=10"),
        ] { assert_eq!(extract(html, &config(base)).unwrap(), expected); }
}
