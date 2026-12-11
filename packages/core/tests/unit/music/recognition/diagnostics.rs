use super::*;

#[test]
fn duration_boundary_uses_eight_percent_of_catalog_and_ten_second_floor() {
    assert!(!duration_conflict(110_000.0, 100_000.0));
    assert!(duration_conflict(110_000.1, 100_000.0));
    assert!(!duration_conflict(90_000.0, 100_000.0));
    assert!(duration_conflict(89_999.9, 100_000.0));
    assert!(!duration_conflict(324_000.0, 300_000.0));
    assert!(duration_conflict(324_000.1, 300_000.0));
    assert!(!duration_conflict(276_000.0, 300_000.0));
    assert!(duration_conflict(275_999.9, 300_000.0));
}

#[test]
fn version_markers_preserve_live_remix_details_without_guessing_from_ordinary_subtitles() {
    assert_eq!(version("Song (Live at Tokyo 2026)"), ["Live at Tokyo 2026"]);
    assert_eq!(version("Song [Radio Edit]"), ["Radio Edit"]);
    assert_eq!(version("Song (Club Remix)"), ["Club Remix"]);
    assert!(version("Song (夜曲)").is_empty());
}
