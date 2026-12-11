use super::*;
fn config(url: &str) -> SiteConfig {
    SiteConfig {
        url: url.into(),
        kind: crate::models::SiteKind::Mtorrent,
        ..Default::default()
    }
}
#[test]
fn accepts_rss_subdomain_fetch_urls_for_the_same_tracker_family() {
    let value = json!({"data":{"dlUrl":"https://rss.m-team.cc/api/rss/fetch?dl=1&pageSize=50&sign=PRIVATE&t=1&tkeys=ttitle&uid=42"}});
    assert_eq!(
        extract(&value, &config("https://api.m-team.cc")).unwrap(),
        "https://rss.m-team.cc/api/rss/fetch?dl=1&pageSize=50&sign=PRIVATE&t=1&tkeys=ttitle&uid=42"
    );
}
#[test]
fn rejects_foreign_hosts_and_non_fetch_paths() {
    let site = config("https://api.m-team.cc");
    assert_eq!(
        extract(
            &json!({"data":{"dlUrl":"https://rss.other.cc/api/rss/fetch?sign=x&uid=1"}}),
            &site
        )
        .unwrap_err()
        .code,
        "site_rss_origin"
    );
    assert_eq!(
        extract(
            &json!({"data":{"dlUrl":"https://rss.m-team.cc/api/rss/other?sign=x&uid=1"}}),
            &site
        )
        .unwrap_err()
        .code,
        "site_rss_response"
    );
    assert_eq!(
        extract(
            &json!({"data":{"dlUrl":"https://rss.m-team.cc/api/rss/fetch?pageSize=50"}}),
            &site
        )
        .unwrap_err()
        .code,
        "site_rss_response"
    );
}
