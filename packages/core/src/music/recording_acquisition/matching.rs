//! Listing evidence for one performance, independent of release-group types.
//! A matching title is never downloaded-content or exact-edition proof.
use super::MAX_RESOURCE_TITLE_BYTES;
use crate::{
    models::{Release, ReleaseMediaCategory},
    music::{
        acquisition::{
            MusicResourceMatch, MusicResourceMatchReason as Reason,
            MusicResourceMatchStatus as Status,
        },
        MusicRecording,
    },
};
use regex::Regex;
use std::{
    collections::{BTreeSet, HashMap},
    sync::{LazyLock, Mutex},
};
use unicode_casefold::UnicodeCaseFold;
use unicode_normalization::{char::is_combining_mark, UnicodeNormalization};

fn pattern(value: &'static str) -> Regex {
    static PATTERNS: LazyLock<Mutex<HashMap<&'static str, Regex>>> =
        LazyLock::new(|| Mutex::new(HashMap::new()));
    PATTERNS
        .lock()
        .expect("recording matching pattern cache")
        .entry(value)
        .or_insert_with(|| Regex::new(value).expect("static recording matching pattern"))
        .clone()
}

fn normalized(text: &str) -> String {
    let folded: String = text
        .nfkd()
        .case_fold()
        .filter(|c| !is_combining_mark(*c))
        .collect();
    zhconv::zhconv(&folded, zhconv::Variant::ZhHans)
}

fn key(text: &str) -> String {
    normalized(text)
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect()
}

fn trim(text: &str) -> &str {
    text.trim_matches(|c: char| c.is_whitespace() || "-–—_|/《》[]()【】".contains(c))
}

fn versions(text: &str) -> BTreeSet<&'static str> {
    [
        ("live", r"(?i)\blive\b|现场|演唱会"),
        ("remix", r"(?i)\bremix(?:ed)?\b|混音"),
        ("instrumental", r"(?i)\binstrumental\b|伴奏|纯音乐"),
        ("karaoke", r"(?i)\bkaraoke\b|卡拉ok"),
        ("acoustic", r"(?i)\bacoustic\b|\bunplugged\b|不插电"),
        ("demo", r"(?i)\bdemo\b|样带"),
        (
            "rerecorded",
            r"(?i)\btaylor['’]?s version\b|\bre-?record(?:ed|ing)\b|重录",
        ),
        ("radio", r"(?i)\bradio[ _-]*(?:edit|version)\b|电台版"),
        ("album", r"(?i)\balbum[ _-]*(?:edit|version)\b|专辑版"),
        ("single", r"(?i)\bsingle[ _-]*(?:edit|version)\b|单曲版"),
        ("extended", r"(?i)\bextended\b|加长版"),
        ("mono", r"(?i)\bmono\b|单声道"),
        ("stereo", r"(?i)\bstereo\b|立体声"),
        ("clean", r"(?i)\bclean\b"),
        ("explicit", r"(?i)\bexplicit\b"),
    ]
    .into_iter()
    .filter_map(|(name, regex)| pattern(regex).is_match(text).then_some(name))
    .collect()
}

fn technical(text: &str) -> bool {
    !text.is_empty() && pattern(r"(?ix)^(?:
        wavpack|dsd(?:64|128|256|512)?|sacd|flac|alac|wave|aiff|vorbis|opus|aif|dsf|dff|ape|wav|pcm|mp3|aac|m4a|ogg|wma
        |lossless|lossy|无损音质|无损|有损|hi[\s._-]?res(?:olution)?|高解析|高分辨率音频
        |web[-\s]?dl|webrip|web|cd|vinyl|blu[-\s]?ray|eac|cue|log|digital
        |(?:16|20|24|32)\s*(?:-?\s*bits?|b|位)?\s*[/_-]\s*(?:44[.\s]1|48|88[.\s]2|96|176[.\s]4|192|352[.\s]8|384|705[.\s]6|768)\s*(?:k(?:hz)?)?
        |(?:16|20|24|32)\s*(?:-?\s*bits?|b|位)
        |(?:44(?:[.\s]1)?|48|88(?:[.\s]2)?|96|176(?:[.\s]4)?|192|352(?:[.\s]8)?|384|705(?:[.\s]6)?|768)\s*k(?:hz)?
        |(?:44100|48000|88200|96000|176400|192000|352800|384000|705600|768000)\s*hz
        |[0-9]{1,9}(?:[.][0-9]{1,3})?\s*(?:mbps|mbit/s|kbps|kbits?/s|kb/s|kbits?|bps|bits?/s)
        |(?:64|96|128|160|192|224|256|320|384|512|640|1411|1536|2304|4608)\s*k
        |[\s/+,._-]
    )+$").is_match(text)
}

fn annotation(text: &str) -> bool {
    !versions(text).is_empty()
        || pattern(r"(?i)\b(?:version|take|edit|mix|remaster(?:ed)?|recording|deluxe|anniversary)\b|版本|重制|录音").is_match(text)
}

#[derive(Default)]
struct Name {
    text: String,
    details: Vec<String>,
}

fn parse(text: &str, strip_year: bool) -> Name {
    let text = normalized(text);
    let brackets = pattern(r"\[[^\[\]]*\]|\([^()]*\)|【[^【】]*】");
    let year = pattern(r"^(?:19|20)\d{2}$");
    let mut parsed = Name::default();
    let mut offset = 0;
    for found in brackets.find_iter(&text) {
        parsed.text.push_str(&text[offset..found.start()]);
        let inner = &found.as_str()[found.as_str().chars().next().unwrap().len_utf8()
            ..found.as_str().len() - found.as_str().chars().last().unwrap().len_utf8()];
        if annotation(inner) {
            parsed.details.push(inner.to_owned());
        } else if !technical(inner.trim()) && !(strip_year && year.is_match(inner.trim())) {
            parsed.text.push_str(found.as_str());
        }
        parsed.text.push(' ');
        offset = found.end();
    }
    parsed.text.push_str(&text[offset..]);
    loop {
        let current = trim(&parsed.text);
        let suffix = current.char_indices().rev().find_map(|(index, _)| {
            (index > 0
                && current[..index].ends_with(|c: char| c.is_whitespace() || "._-/".contains(c))
                && technical(trim(&current[index..])))
            .then_some(index)
        });
        let Some(index) = suffix else { break };
        parsed.text = current[..index].to_owned();
    }
    if let Some(found) = pattern(r"\s+[-/]\s+")
        .find_iter(&parsed.text)
        .find(|found| annotation(&parsed.text[found.end()..]))
    {
        parsed.details.push(parsed.text[found.end()..].to_owned());
        parsed.text.truncate(found.start());
    }
    if strip_year {
        let text = trim(&parsed.text);
        if let Some(found) = pattern(r"(?:\s+|\s+-\s+)(?:19|20)\d{2}\s*$").find(text) {
            if found.start() > 0 {
                parsed.text = text[..found.start()].to_owned();
            }
        }
    }
    parsed.text = trim(&parsed.text).to_owned();
    parsed
}

fn without_artist(text: &str, artist: &str, components: &[&str], suffix: bool) -> Option<String> {
    let text = normalized(text);
    let mut source: Vec<_> = text
        .char_indices()
        .filter(|(_, c)| c.is_alphanumeric())
        .collect();
    let mut expected: Vec<_> = normalized(artist)
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect();
    if expected.is_empty() || source.len() <= expected.len() {
        return None;
    }
    if suffix {
        source.reverse();
        expected.reverse();
    }
    if !source
        .iter()
        .zip(&expected)
        .all(|((_, actual), expected)| actual == expected)
    {
        return None;
    }
    if components.len() > 1 {
        let mut matched = source[..expected.len()].to_vec();
        let mut forward = expected.clone();
        if suffix {
            matched.reverse();
            forward.reverse();
        }
        let mut offset = 0;
        for component in components {
            let component: Vec<_> = key(component).chars().collect();
            if component.is_empty() {
                return None;
            }
            let start = forward[offset..]
                .windows(component.len())
                .position(|part| part == component.as_slice())?
                + offset;
            let end = start + component.len();
            for boundary in [start, end] {
                if boundary > 0 && boundary < matched.len() {
                    let (left, c) = matched[boundary - 1];
                    let (right, _) = matched[boundary];
                    if text[left + c.len_utf8()..right].is_empty() {
                        return None;
                    }
                }
            }
            offset = end;
        }
    }
    let (index, edge) = source[expected.len() - 1];
    let neighbor = if suffix {
        text[..index].chars().next_back()
    } else {
        text[index + edge.len_utf8()..].chars().next()
    };
    // Require an actual separator, including for CJK names: 王菲 must not prove 王菲菲.
    if neighbor.is_some_and(char::is_alphanumeric) {
        return None;
    }
    Some(
        trim(if suffix {
            &text[..index]
        } else {
            &text[index + edge.len_utf8()..]
        })
        .to_owned(),
    )
}

fn dates(text: &str) -> BTreeSet<String> {
    pattern(r"\b(?:19|20)\d{2}(?:[-/]\d{2}(?:[-/]\d{2})?)?\b")
        .find_iter(text)
        .map(|date| date.as_str().to_owned())
        .collect()
}

pub(super) fn match_resource(recording: &MusicRecording, release: &Release) -> MusicResourceMatch {
    let rejected = |reason| MusicResourceMatch {
        status: Status::Rejected,
        reasons: vec![reason],
        title_matches: false,
        artist_matches: false,
    };
    if release.title.len() > MAX_RESOURCE_TITLE_BYTES {
        return rejected(Reason::EvidenceLimit);
    }
    let identity = pattern(
        r"(?i)(?:musicbrainz[ _-]*recording[ _-]*(?:id)?\s*[:=]\s*|https?://(?:www[.])?musicbrainz[.]org/recording/)([0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12})",
    );
    if identity
        .captures_iter(&release.title)
        .any(|value| !value[1].eq_ignore_ascii_case(&recording.id))
    {
        return rejected(Reason::IdentityConflict);
    }
    let title = identity.replace_all(&release.title, "");
    let explicit_identity = identity.is_match(&release.title);
    let components: Vec<_> = recording
        .metadata
        .artist_credits
        .iter()
        .map(|credit| credit.name.as_str())
        .collect();
    let mut variants = Vec::new();
    let parsed_title = parse(&title, false);
    for (text, details) in [
        (&*title, &[][..]),
        (&parsed_title.text, parsed_title.details.as_slice()),
    ] {
        for suffix in [false, true] {
            if let Some(stripped) =
                without_artist(text, &recording.artist_name, &components, suffix)
            {
                variants.push((stripped, true, details.to_vec()));
            }
        }
    }
    variants.push((title.to_string(), false, vec![]));
    let names: Vec<_> = std::iter::once(&recording.title)
        .chain(&recording.aliases)
        .map(|title| parse(title, false))
        .collect();
    let mut found = None;
    for (text, credited, details) in variants {
        for strip_year in [false, true] {
            let mut actual = parse(&text, strip_year);
            actual.details.extend(details.iter().cloned());
            let mut name = names
                .iter()
                .find(|name| !key(&name.text).is_empty() && key(&name.text) == key(&actual.text));
            if name.is_none() {
                if let Some(prefix) =
                    pattern(r"^(?:track\s*)?\d{1,3}[.\s_-]+(.+)$").captures(&actual.text)
                {
                    let stripped = prefix[1].to_owned();
                    name = names.iter().find(|name| key(&name.text) == key(&stripped));
                    if name.is_some() {
                        actual.text = stripped;
                    }
                }
            }
            if let Some(name) = name {
                // Prefer an artist-proven whole-title variant; do not accept a title substring.
                found = Some((actual, name, credited));
                break;
            }
        }
        if found.is_some() {
            break;
        }
    }
    let Some((actual, name, artist_matches)) = found else {
        return rejected(Reason::TitleMismatch);
    };
    let mut reasons = Vec::new();
    let mut reject = false;
    match release.attributes.media_category {
        Some(ReleaseMediaCategory::Music) => {}
        Some(
            ReleaseMediaCategory::Video | ReleaseMediaCategory::Other | ReleaseMediaCategory::Mixed,
        ) => {
            reasons.push(Reason::CategoryConflict);
            reject = true;
        }
        None => reasons.push(Reason::CategoryUnverified),
    }
    if recording.artist_name.trim().is_empty() {
        reasons.push(Reason::TargetArtistMissing);
    } else if !artist_matches {
        reasons.push(Reason::ArtistUnverified);
    }
    let disambiguation = recording
        .disambiguation
        .as_deref()
        .unwrap_or_default()
        .trim();
    let expected_detail = format!("{} {}", name.details.join(" "), disambiguation);
    let actual_detail = actual.details.join(" ");
    let expected_versions = versions(&expected_detail);
    let actual_versions = versions(&actual_detail);
    let expected_dates = dates(&expected_detail);
    let actual_dates = dates(&actual_detail);
    if (!actual_versions.is_empty()
        && actual_versions != expected_versions
        && (!expected_versions.is_empty() || disambiguation.is_empty()))
        || (!expected_dates.is_empty()
            && !actual_dates.is_empty()
            && expected_dates != actual_dates)
    {
        reasons.push(Reason::VersionMismatch);
        reject = true;
    } else if !explicit_identity
        && ((!expected_versions.is_empty() && actual_versions != expected_versions)
            || (!key(&expected_detail).is_empty() && key(&expected_detail) != key(&actual_detail))
            || (key(&expected_detail).is_empty() && !actual.details.is_empty()))
    {
        reasons.push(Reason::RecordingVersionUnverified);
    }
    let status = if reject {
        Status::Rejected
    } else if reasons.is_empty() {
        reasons.push(Reason::Matched);
        Status::Matched
    } else {
        Status::Candidate
    };
    MusicResourceMatch {
        status,
        reasons,
        title_matches: true,
        artist_matches,
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/music/recording_acquisition/matching.rs"]
mod tests;
