//! Bounded AMLL TTML → plain / LRC conversion for lead vocals.

use quick_xml::{escape::unescape, events::Event, Reader};
use regex::Regex;
use std::sync::LazyLock;

const MAX_BYTES: usize = 1024 * 1024;
const MAX_DEPTH: usize = 20;
const MAX_NODES: usize = 10_000;

static TIMESTAMP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:[0-9]+:){0,2}[0-9]+(?:\.[0-9]+)?$").expect("ttml time"));

#[derive(Debug, Clone)]
pub struct TimedLine {
    pub start_ms: u32,
    pub end_ms: u32,
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct ParsedLyrics {
    pub plain_lyrics: String,
    pub synced_lyrics: Option<String>,
    pub language: Option<String>,
    pub timed_lines: Vec<TimedLine>,
}

fn yaml_quote(value: &str) -> String {
    format!(
        "\"{}\"",
        value
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('\n', "\\n")
            .replace('\r', "\\r")
    )
}

/// Build a Lyricsfile 1.0 document with always-quoted strings (YAML 1.1-safe).
pub fn lyricsfile_yaml(
    title: &str,
    artist: &str,
    language: Option<&str>,
    lines: &[TimedLine],
) -> Option<String> {
    if title.trim().is_empty() || artist.trim().is_empty() || lines.is_empty() {
        return None;
    }
    let mut out = String::from("version: \"1.0\"\nmetadata:\n");
    out.push_str(&format!("  title: {}\n", yaml_quote(title.trim())));
    out.push_str(&format!("  artist: {}\n", yaml_quote(artist.trim())));
    match language.map(str::trim).filter(|value| !value.is_empty()) {
        Some(language) => out.push_str(&format!("  language: {}\n", yaml_quote(language))),
        None => out.push_str("  language: null\n"),
    }
    out.push_str("lines:\n");
    for line in lines.iter().take(10_000) {
        out.push_str(&format!("- start_ms: {}\n", line.start_ms));
        out.push_str(&format!("  end_ms: {}\n", line.end_ms));
        out.push_str(&format!("  text: {}\n", yaml_quote(&line.text)));
    }
    if out.len() > MAX_BYTES {
        return None;
    }
    Some(out)
}

fn local_name(text: &str) -> &str {
    text.rsplit_once('}').map_or(text, |(_, name)| name)
}

fn attrs_map(attributes: quick_xml::events::attributes::Attributes<'_>) -> Vec<(String, String)> {
    attributes
        .flatten()
        .map(|attribute| {
            let key = attribute.key.into_inner();
            let local = key.rsplit_once(['}', ':']).map_or(key, |(_, local)| local);
            (local.to_owned(), attribute.value.into_owned())
        })
        .collect()
}

fn attr_value<'a>(attrs: &'a [(String, String)], key: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|(local, _)| local == key)
        .map(|(_, value)| value.as_str())
}

fn is_auxiliary(attrs: &[(String, String)]) -> bool {
    attrs.iter().any(|(local, value)| {
        local == "role"
            && value
                .split_whitespace()
                .any(|role| matches!(role, "x-translation" | "x-roman" | "x-bg"))
    })
}

fn timestamp(value: &str) -> Option<u32> {
    let text = value.trim();
    if text.is_empty() || text.len() > 32 || !TIMESTAMP.is_match(text) {
        return None;
    }
    let (integer, fraction) = text.split_once('.').unwrap_or((text, ""));
    let mut seconds: u64 = 0;
    for part in integer.split(':') {
        seconds = seconds.checked_mul(60)?.checked_add(part.parse().ok()?)?;
    }
    let millis: u64 = format!("{fraction:0<3}").get(..3)?.parse().ok()?;
    u32::try_from(seconds.checked_mul(1000)?.checked_add(millis)?).ok()
}

fn format_lrc(ms: u32, text: &str) -> String {
    let total_cs = ms / 10;
    let minutes = total_cs / 6000;
    let seconds = (total_cs % 6000) / 100;
    let centiseconds = total_cs % 100;
    format!("[{minutes:02}:{seconds:02}.{centiseconds:02}]{text}")
}

fn collapse_space(value: &str) -> String {
    let mut out = String::new();
    let mut pending_space = false;
    for ch in value.chars() {
        if ch.is_whitespace() {
            pending_space = true;
            continue;
        }
        if pending_space && !out.is_empty() {
            out.push(' ');
        }
        pending_space = false;
        out.push(ch);
    }
    out
}

pub fn parse_ttml(content: &str) -> Option<ParsedLyrics> {
    if content.is_empty() || content.len() > MAX_BYTES {
        return None;
    }
    let mut reader = Reader::from_str(content);
    let mut depth = 0usize;
    let mut nodes = 0usize;
    let mut skip_depth: Option<usize> = None;
    let mut in_p = false;
    let mut p_start: Option<u32> = None;
    let mut p_end: Option<u32> = None;
    let mut line = String::new();
    let mut text_run = String::new();
    let mut lines: Vec<(Option<u32>, Option<u32>, String)> = Vec::new();
    let mut saw_tt = false;
    let mut language: Option<String> = None;

    loop {
        let event = reader.read_event().ok()?;
        if !text_run.is_empty() && !matches!(&event, Event::Text(_) | Event::GeneralRef(_)) {
            let text = unescape(&text_run).ok()?;
            if !text.trim().is_empty() || (text.contains(' ') && !text.contains('\n')) {
                let collapsed = collapse_space(&text);
                if !collapsed.is_empty() {
                    line.push_str(&collapsed);
                } else if !line.is_empty() {
                    line.push(' ');
                }
            }
            text_run.clear();
        }
        match event {
            Event::Start(e) => {
                depth += 1;
                nodes += 1;
                if depth > MAX_DEPTH || nodes > MAX_NODES {
                    return None;
                }
                let name = local_name(e.name().into_inner());
                let attrs = attrs_map(e.attributes());
                if skip_depth.is_some() {
                    continue;
                }
                if name == "tt" {
                    saw_tt = true;
                    language = attr_value(&attrs, "lang")
                        .map(str::trim)
                        .filter(|value| !value.is_empty())
                        .map(str::to_owned);
                    continue;
                }
                if !saw_tt {
                    return None;
                }
                if is_auxiliary(&attrs) {
                    skip_depth = Some(depth);
                    continue;
                }
                if name == "p" {
                    in_p = true;
                    p_start = attr_value(&attrs, "begin").and_then(timestamp);
                    p_end = attr_value(&attrs, "end").and_then(timestamp);
                    line.clear();
                }
            }
            Event::Empty(e) => {
                nodes += 1;
                if nodes > MAX_NODES {
                    return None;
                }
                if skip_depth.is_some() || !in_p {
                    continue;
                }
                if local_name(e.name().as_ref()) == "br" {
                    line.push(' ');
                }
            }
            Event::End(e) => {
                let name = local_name(e.name().into_inner());
                if skip_depth == Some(depth) {
                    skip_depth = None;
                }
                if in_p && name == "p" && skip_depth.is_none() {
                    let text = collapse_space(&line).trim().to_owned();
                    if !text.is_empty() {
                        let (start, end) = match (p_start, p_end) {
                            (Some(start), Some(end)) if end > start => (Some(start), Some(end)),
                            _ => (None, None),
                        };
                        lines.push((start, end, text));
                    }
                    in_p = false;
                    line.clear();
                    p_start = None;
                    p_end = None;
                }
                depth = depth.saturating_sub(1);
            }
            Event::Text(text) if in_p && skip_depth.is_none() => text_run.push_str(&text),
            Event::GeneralRef(reference) if in_p && skip_depth.is_none() => {
                text_run.push('&');
                text_run.push_str(&reference);
                text_run.push(';');
            }
            Event::Eof => break,
            _ => {}
        }
    }

    if !saw_tt || lines.is_empty() {
        return None;
    }
    let plain_lyrics = lines
        .iter()
        .map(|(_, _, text)| text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let timed_lines: Vec<TimedLine> = lines
        .iter()
        .filter_map(|(start, end, text)| {
            let start = (*start)?;
            let end = (*end)?;
            (end > start).then(|| TimedLine {
                start_ms: start,
                end_ms: end,
                text: text.clone(),
            })
        })
        .collect();
    let fully_timed = timed_lines.len() == lines.len() && !timed_lines.is_empty();
    let synced = if fully_timed {
        Some(
            timed_lines
                .iter()
                .map(|line| format_lrc(line.start_ms, &line.text))
                .collect::<Vec<_>>()
                .join("\n"),
        )
    } else {
        None
    };
    Some(ParsedLyrics {
        plain_lyrics,
        synced_lyrics: synced,
        language,
        timed_lines: if fully_timed { timed_lines } else { Vec::new() },
    })
}

#[cfg(test)]
#[path = "../../../tests/unit/music/lyrics/ttml.rs"]
mod tests;
