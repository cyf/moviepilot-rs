use super::*;

#[test]
fn word_ttml_joins_lead_vocals_and_skips_background() {
    let parsed = parse_ttml(
            r#"<tt xmlns="http://www.w3.org/ns/ttml" xmlns:ttm="http://www.w3.org/ns/ttml#metadata" xml:lang="zh">
<body><div>
<p begin="1" end="2">
<span ttm:role="x-bg" begin="1" end="2">Background</span>
<span begin="1" end="1.5">你好</span><span begin="1.5" end="2">世界</span>
</p>
</div></body></tt>"#,
        )
        .unwrap();
    assert_eq!(parsed.plain_lyrics, "你好世界");
    assert_eq!(parsed.synced_lyrics.as_deref(), Some("[00:01.00]你好世界"));
    assert_eq!(parsed.language.as_deref(), Some("zh"));
    assert_eq!(parsed.timed_lines.len(), 1);
    let file = lyricsfile_yaml(
        "Title",
        "Artist",
        parsed.language.as_deref(),
        &parsed.timed_lines,
    )
    .unwrap();
    assert!(file.contains("version: \"1.0\""));
    assert!(file.contains("start_ms: 1000"));
    assert!(file.contains("text: \"你好世界\""));
}

#[test]
fn missing_line_times_fall_back_to_plain_text() {
    let parsed = parse_ttml(
        r#"<tt xmlns="http://www.w3.org/ns/ttml"><body><div>
<p>Only text</p>
</div></body></tt>"#,
    )
    .unwrap();
    assert_eq!(parsed.plain_lyrics, "Only text");
    assert!(parsed.synced_lyrics.is_none());
    assert!(parsed.timed_lines.is_empty());
}

#[test]
fn lyricsfile_quotes_yaml11_ambiguous_tokens() {
    let file = lyricsfile_yaml(
        "No",
        "on",
        None,
        &[TimedLine {
            start_ms: 0,
            end_ms: 1000,
            text: "No".into(),
        }],
    )
    .unwrap();
    assert!(file.contains("title: \"No\""));
    assert!(file.contains("artist: \"on\""));
    assert!(file.contains("text: \"No\""));
}
