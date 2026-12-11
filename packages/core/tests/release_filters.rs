use moviepilot_core::{
    filters::{self, TextMatcher},
    models::*,
};
use serde_json::json;

fn preview(
    mode: TextMatchMode,
    required: &str,
    excluded: &str,
    title: &str,
) -> ReleaseFilterPreview {
    filters::preview(&ReleaseFilterPreviewRequest {
        text_match_mode: mode,
        required: required.into(),
        excluded: excluded.into(),
        title: title.into(),
        description: String::new(),
        labels: vec![],
    })
    .unwrap()
}

#[test]
fn legacy_terms_keep_all_includes_any_excludes_and_title_only_matching() {
    let matcher = TextMatcher::new(TextMatchMode::Terms, " 三体, WEB-DL, ,", "CAM, REMUX").unwrap();
    assert!(
        matcher
            .evaluate("三体 web-dl", "CAM", &["REMUX".into()])
            .unwrap()
            .matches
    );
    assert!(!matcher.evaluate("三体", "WEB-DL", &[]).unwrap().matches);
    assert!(
        !matcher
            .evaluate("三体 WEB-DL remux", "", &[])
            .unwrap()
            .matches
    );
    assert!(preview(TextMatchMode::Terms, " , ", " , ", "Anything").matches);
    assert!(!preview(TextMatchMode::Terms, "1080p|2160p", "", "1080p").matches);
    let legacy: WorkflowResourceFilter =
        serde_json::from_value(json!({"required":"1080p, WEB-DL"})).unwrap();
    assert_eq!(legacy.text_match_mode, TextMatchMode::Terms);
    assert_eq!(
        WorkflowSubscriptionPolicy::default().text_match_mode,
        TextMatchMode::Terms
    );
}

#[test]
fn regex_supports_alternation_lookarounds_backreferences_and_unicode_case() {
    let policy = TextMatcher::new(
        TextMatchMode::Regex,
        r"(?=.*三体)(?=.*(?:1080p|2160p))(?=.*WEB[ .-]?DL)",
        r"\b(CAM|TS)\b",
    )
    .unwrap();
    assert!(
        policy
            .evaluate("三体.2160P.web-dl", "", &[])
            .unwrap()
            .matches
    );
    assert!(
        !policy
            .evaluate("三体.720p.web-dl", "", &[])
            .unwrap()
            .matches
    );
    assert!(
        !policy
            .evaluate("三体.1080p.web-dl.CAM", "", &[])
            .unwrap()
            .matches
    );
    assert!(preview(TextMatchMode::Regex, r"(?<=WEB-)DL\b", "", "web-dl").matches);
    assert!(preview(TextMatchMode::Regex, r"\b(\w+)-\1\b", "", "Group-GROUP").matches);
    assert!(preview(TextMatchMode::Regex, "ÉTÉ", "", "été").matches);
    assert!(!preview(TextMatchMode::Regex, "1080p,WEB-DL", "", "1080p WEB-DL").matches);
    assert!(preview(TextMatchMode::Regex, "1080p,WEB-DL", "", "1080p,WEB-DL").matches);
}

#[test]
fn regex_uses_available_description_and_labels_and_reports_each_rule() {
    let matcher = TextMatcher::new(TextMatchMode::Regex, "国语|中字", "加长版").unwrap();
    let value = matcher
        .evaluate("Example", "国语配音", &["加长版".into()])
        .unwrap();
    assert!(value.required_match);
    assert!(value.excluded_match);
    assert!(!value.matches);
    assert!(
        matcher
            .evaluate("Example", "", &["中字".into()])
            .unwrap()
            .matches
    );
    let blank = preview(TextMatchMode::Regex, "", "", "Anything");
    assert!(blank.required_match && !blank.excluded_match && blank.matches);
}

#[test]
fn invalid_rules_and_utf8_limits_are_explicit_errors() {
    for (required, excluded, code) in [
        ("[", "", "filter_required_regex"),
        ("", "(?=", "filter_excluded_regex"),
        ("a{1000000000}", "", "filter_required_regex"),
    ] {
        assert_eq!(
            TextMatcher::new(TextMatchMode::Regex, required, excluded)
                .err()
                .unwrap()
                .code,
            code
        );
    }
    assert_eq!(
        TextMatcher::new(TextMatchMode::Terms, &"中".repeat(1334), "")
            .err()
            .unwrap()
            .code,
        "filter_pattern_limit"
    );
    let matcher = TextMatcher::new(TextMatchMode::Regex, "", "").unwrap();
    assert!(
        matcher
            .evaluate("", "", &["x".repeat(32766)])
            .unwrap()
            .matches
    );
    assert!(
        matcher
            .evaluate("", "", &["x".repeat(16382), "y".repeat(16383)])
            .unwrap()
            .matches
    );
    assert_eq!(
        matcher
            .evaluate("", "", &["x".repeat(32767)])
            .unwrap_err()
            .code,
        "filter_input_limit"
    );
    assert_eq!(
        matcher
            .evaluate("Example", &"中".repeat(11000), &[])
            .unwrap_err()
            .code,
        "filter_input_limit"
    );
    assert_eq!(
        matcher
            .evaluate("", "", &["x".repeat(32768)])
            .unwrap_err()
            .code,
        "filter_input_limit"
    );
    // Legacy title-only rules ignore unused descriptions.
    assert!(
        TextMatcher::new(TextMatchMode::Terms, "", "")
            .unwrap()
            .evaluate("Example", &"x".repeat(65536), &[])
            .unwrap()
            .matches
    );
}

#[test]
fn excessive_backtracking_fails_instead_of_becoming_a_nonmatch() {
    let matcher = TextMatcher::new(TextMatchMode::Regex, r"^(a|aa)+\1$", "").unwrap();
    assert_eq!(
        matcher
            .evaluate(&format!("{}!", "a".repeat(64)), "", &[])
            .unwrap_err()
            .code,
        "filter_match_limit"
    );
    // An include miss must not hide an exclude rule's evaluation failure.
    let matcher = TextMatcher::new(TextMatchMode::Regex, "never", r"^(a|aa)+\1$").unwrap();
    assert_eq!(
        matcher
            .evaluate(&format!("{}?", "a".repeat(64)), "", &[])
            .unwrap_err()
            .code,
        "filter_match_limit"
    );
}

#[test]
fn rss_carries_visible_description_and_categories_without_matching_html() {
    let xml = r#"<rss><channel><item><title>Example</title><description><![CDATA[<b>国语</b> 配音]]></description><category>中字</category><category>Free</category><enclosure url="magnet:?xt=urn:btih:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa" type="application/x-bittorrent"/></item></channel></rss>"#;
    let releases =
        moviepilot_core::rss::parse(xml.as_bytes(), "https://tracker.invalid/feed", "Fixture")
            .unwrap();
    assert_eq!(releases[0].description, "国语 配音");
    assert_eq!(releases[0].labels, vec!["中字", "Free"]);
    assert!(TextMatcher::new(TextMatchMode::Regex, "国语.*中字", "<b>")
        .unwrap()
        .matches(&releases[0])
        .unwrap());
}
