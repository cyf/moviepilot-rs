use super::{media_extras, parse_languages, pick_best, season_image, season_inventory};
use serde_json::json;

#[test]
fn language_preference_then_likes() {
    let images = json!([
        {"url":"https://assets.fanart.tv/en.jpg","lang":"en","likes":"9"},
        {"url":"https://assets.fanart.tv/zh.jpg","lang":"zh","likes":"2"},
        {"url":"https://assets.fanart.tv/other.jpg","lang":"ja","likes":"99"}
    ]);
    assert_eq!(
        pick_best(Some(&images), &parse_languages("zh,en")).as_deref(),
        Some("https://assets.fanart.tv/zh.jpg")
    );
    assert_eq!(
        pick_best(Some(&images), &[]).as_deref(),
        Some("https://assets.fanart.tv/zh.jpg")
    );
}

#[test]
fn rejects_non_https_candidates() {
    let images = json!([{"url":"http://assets.fanart.tv/x.jpg","lang":"en","likes":"9"}]);
    assert!(pick_best(Some(&images), &["en".into()]).is_none());
}

#[test]
fn media_aliases_prefer_hd_clearart_and_skip_season_keys() {
    let payload = json!({
        "moviebanner": [{"url":"https://assets.fanart.tv/banner.jpg","lang":"en","likes":"1"}],
        "movieart": [{"url":"https://assets.fanart.tv/art.jpg","lang":"en","likes":"1"}],
        "hdmovieclearart": [{"url":"https://assets.fanart.tv/clear.jpg","lang":"en","likes":"2"}],
        "moviethumb": [{"url":"https://assets.fanart.tv/thumb.jpg","lang":"zh","likes":"1"}],
        "seasonposter": [{"url":"https://assets.fanart.tv/season.jpg","lang":"en","likes":"9","season":"1"}],
        "hdmovielogo": [{"url":"https://assets.fanart.tv/logo.png","lang":"en","likes":"9"}]
    });
    let extras = media_extras(&payload, true, &parse_languages("zh,en"));
    assert_eq!(
        extras.banner.as_deref(),
        Some("https://assets.fanart.tv/banner.jpg")
    );
    assert_eq!(
        extras.clearart.as_deref(),
        Some("https://assets.fanart.tv/clear.jpg")
    );
    assert_eq!(
        extras.thumb.as_deref(),
        Some("https://assets.fanart.tv/thumb.jpg")
    );
    assert_eq!(
        extras.logo.as_deref(),
        Some("https://assets.fanart.tv/logo.png")
    );
    assert!(extras.disc.is_none());
    assert_eq!(
        extras.landscape.as_deref(),
        Some("https://assets.fanart.tv/thumb.jpg")
    );
    assert!(extras.season_poster.is_none());
    assert!(extras.season_banner.is_none());
    assert!(extras.season_thumb.is_none());
}

#[test]
fn movie_disc_prefers_moviedisc_over_cdart() {
    let payload = json!({
        "cdart": [{"url":"https://assets.fanart.tv/cd.png","lang":"en","likes":"9"}],
        "moviedisc": [{"url":"https://assets.fanart.tv/disc.png","lang":"en","likes":"1"}]
    });
    let extras = media_extras(&payload, true, &parse_languages("en"));
    assert_eq!(
        extras.disc.as_deref(),
        Some("https://assets.fanart.tv/disc.png")
    );
    assert!(media_extras(&payload, false, &parse_languages("en"))
        .disc
        .is_none());
}

#[test]
fn season_image_filters_by_season_then_language() {
    let images = json!([
        {"url":"https://assets.fanart.tv/s2-en.jpg","lang":"en","likes":"9","season":"2"},
        {"url":"https://assets.fanart.tv/s1-zh.jpg","lang":"zh","likes":"1","season":"1"},
        {"url":"https://assets.fanart.tv/s1-en.jpg","lang":"en","likes":"5","season":1}
    ]);
    assert_eq!(
        season_image(Some(&images), 1, &parse_languages("zh,en")).as_deref(),
        Some("https://assets.fanart.tv/s1-zh.jpg")
    );
    assert_eq!(
        season_image(Some(&images), 2, &parse_languages("zh,en")).as_deref(),
        Some("https://assets.fanart.tv/s2-en.jpg")
    );
    assert!(season_image(Some(&images), 9, &parse_languages("en")).is_none());
}

#[test]
fn season_inventory_lists_distinct_seasons_with_art() {
    let payload = json!({
        "seasonposter": [
            {"url":"https://assets.fanart.tv/s1.jpg","lang":"en","likes":"1","season":"1"},
            {"url":"https://assets.fanart.tv/s2.jpg","lang":"en","likes":"1","season":"2"}
        ],
        "seasonbanner": [
            {"url":"https://assets.fanart.tv/s2-banner.jpg","lang":"en","likes":"1","season":2}
        ],
        "seasonthumb": []
    });
    let inventory = season_inventory(&payload, &parse_languages("en"));
    assert_eq!(inventory.len(), 2);
    assert_eq!(inventory[0].season, 1);
    assert_eq!(
        inventory[0].poster.as_deref(),
        Some("https://assets.fanart.tv/s1.jpg")
    );
    assert_eq!(inventory[1].season, 2);
    assert_eq!(
        inventory[1].banner.as_deref(),
        Some("https://assets.fanart.tv/s2-banner.jpg")
    );
}
