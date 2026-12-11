//! Episode tokens in site subtitles. Count summaries (全12集 / 12集全) are not episodes.
use regex::Regex;
use std::{borrow::Cow, ops::Range, sync::LazyLock};

const EPISODE_SCOPE: &str = r"
    第?\s*[0-9一二三四五六七八九十百两零〇]+\s*
    (?:[集话話期幕]?\s*[-~～至]\s*第?\s*[0-9一二三四五六七八九十百两零〇]+\s*)?
    [集话話期幕]";
static EXCLUSIONS: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(&format!(
        r"(?x)(?:不包含|不包括|不含)\s*(?:第?\s*[0-9一二三四五六七八九十百两零〇]+\s*季(?:\s*{EPISODE_SCOPE})?|{EPISODE_SCOPE})"
    ))
    .ok()
});

pub(super) fn remove_exclusions(text: &str) -> Cow<'_, str> {
    EXCLUSIONS
        .as_ref()
        .map_or_else(|| Cow::Borrowed(text), |regex| regex.replace_all(text, " "))
}

static TOKENS: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(
        r"(?ix)
        (?P<begin>\d{1,3})\s*-\s*(?P<end>\d{1,3})\s*(?:Fin|End|完结)
        |(?:(?P<chinese_begin>[0-9一二三四五六七八九十百两零〇]+)\s*[集话話期幕]?\s*[-~～至]\s*第?\s*)?
        (?P<chinese>[0-9一二三四五六七八九十百两零〇]+)\s*[集话話期幕]
        |(?:Episode\s+|EP?)(?P<english>\d{1,3})",
    )
    .ok()
});
static RANGE_SEPARATOR: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^\s*[集话話期幕]?\s*[-~～至]\s*第?\s*$").ok());

pub(super) fn tokens(text: &str) -> Vec<(Range<usize>, u32)> {
    let mut result = Vec::new();
    let Some(tokens) = TOKENS.as_ref() else {
        return result;
    };
    for captures in tokens.captures_iter(text) {
        let found = captures.get_match();
        let before = text[..found.start()].chars().next_back();
        let after = text[found.end()..].chars().next();
        let english_boundary = |c: char| c.is_ascii_alphanumeric() || c == '_';
        if let Some(chinese) = captures.name("chinese") {
            if before.is_some_and(|c| c.is_ascii_digit())
                || text[..found.start()].trim_end().ends_with(['全', '共'])
                || text[found.end()..].trim_start().starts_with(['全', '共'])
            {
                continue;
            }
            let episode = |value: &str| super::number(value).filter(|n| (1..=999).contains(n));
            let Some(end) = episode(chinese.as_str()) else {
                continue;
            };
            if let Some(begin) = captures.name("chinese_begin") {
                let Some(start) =
                    episode(begin.as_str()).filter(|start| *start <= end && end - start < 500)
                else {
                    continue;
                };
                result.push((begin.range(), start));
            }
            result.push((chinese.range(), end));
        } else if !before.is_some_and(english_boundary) && !after.is_some_and(english_boundary) {
            for name in ["begin", "end", "english"] {
                if let Some(number) = captures.name(name) {
                    if let Some(n) =
                        super::number(number.as_str()).filter(|n| (1..=999).contains(n))
                    {
                        result.push((number.range(), n));
                    }
                }
            }
        }
    }
    result
}

pub(super) fn episodes(text: &str) -> Vec<u32> {
    let tokens = tokens(text);
    let separator = RANGE_SEPARATOR.as_ref();
    let mut result = Vec::new();
    let mut at = 0;
    while at < tokens.len() {
        let (span, n) = &tokens[at];
        if let Some((next_span, next)) = tokens.get(at + 1) {
            if separator.is_some_and(|regex| regex.is_match(&text[span.end..next_span.start])) {
                result.extend(super::range(*n, *next));
                at += 2;
                continue;
            }
        }
        result.push(*n);
        at += 1;
    }
    result.sort_unstable();
    result.dedup();
    result
}
