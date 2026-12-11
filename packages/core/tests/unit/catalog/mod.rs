use super::*;
use serde_json::json;

#[test]
fn details_keep_distinct_alternative_titles_and_translations() {
    let media = parse_media(
        &json!({
            "id": 42,
            "title": "The Three-Body Problem",
            "original_title": "三体",
            "release_date": "2026-01-01",
            "overview": "",
            "vote_average": 8.0,
            "alternative_titles": {"titles": [
                {"title": "三体"},
                {"title": "3 Body Problem"},
                {"title": "The Three-Body Problem"}
            ]},
            "translations": {"translations": [
                {"data": {"title": "Le Problème à trois corps"}},
                {"data": {"title": "3 Body Problem"}}
            ]}
        }),
        "movie",
    )
    .unwrap();
    assert_eq!(
        media.aliases,
        vec![
            "3 Body Problem".to_string(),
            "Le Problème à trois corps".to_string()
        ]
    );
}
