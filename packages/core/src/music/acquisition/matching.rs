//! Conservative title-only album listing evidence. This does not prove an edition,
//! track inventory, audio quality, or provider category. Catalog aliases, performer
//! roles and authenticated descriptions are not available at this boundary.
use super::*;
use regex::Regex;
use std::{
    collections::{BTreeSet, HashMap},
    sync::{LazyLock, Mutex},
};
use unicode_casefold::UnicodeCaseFold;
use unicode_normalization::{char::is_combining_mark, UnicodeNormalization};

fn regex(pattern: &'static str) -> Regex {
    // All callers use the finite set of literals in this module. Never cache
    // provider input or build a regular expression for each listing suffix.
    static PATTERNS: LazyLock<Mutex<HashMap<&'static str, Regex>>> =
        LazyLock::new(|| Mutex::new(HashMap::new()));
    PATTERNS
        .lock()
        .expect("music listing pattern cache")
        .entry(pattern)
        .or_insert_with(|| Regex::new(pattern).expect("static music listing pattern"))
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
    let text = normalized(text);
    let compact: String = text.chars().filter(|c| c.is_alphanumeric()).collect();
    if compact.is_empty() {
        text.trim().to_string()
    } else {
        compact
    }
}

const BRACKETS: &str = r"\[[^\[\]]*\]|\([^()]*\)|【[^【】]*】";
const EDITION: &str = r"(?i)\b(?:deluxe|expanded|special|limited|anniversary|remaster(?:ed)?)\b|豪华版|典藏版|纪念版|重制版|周年版";
// Keep the supported audio spellings in sync with audio.rs, while requiring
// the complete suffix to consist of recognized tokens. Unknown text survives.
const QUALITY: &str = r"(?ix)^(?:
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
)+$";

fn versions(text: &str) -> BTreeSet<&'static str> {
    let text = normalized(text);
    [
        ("live", r"\blive\b|现场|演唱会"),
        ("remix", r"\bremix(?:ed)?\b|混音"),
        ("instrumental", r"\binstrumental\b|\bkaraoke\b|伴奏|纯音乐"),
        ("acoustic", r"\bacoustic\b|\bunplugged\b|不插电"),
        ("demo", r"\bdemo\b"),
        (
            "rerecorded",
            r"\btaylor['’]?s version\b|\bre-?record(?:ed|ing)\b|重录",
        ),
    ]
    .into_iter()
    .filter_map(|(name, pattern)| regex(pattern).is_match(&text).then_some(name))
    .collect()
}

#[derive(Default)]
struct Name {
    text: String,
    editions: BTreeSet<String>,
    version_text: String,
    featured: Vec<String>,
    years: Vec<String>,
    original_years: Vec<String>,
    release_years: Vec<String>,
    partial_scope: bool,
    release_type: Option<String>,
}

fn trim(text: &str) -> &str {
    let trimmed =
        text.trim_matches(|c: char| c.is_whitespace() || "-–—_|/《》[]()【】".contains(c));
    if trimmed.is_empty() {
        text.trim()
    } else {
        trimmed
    }
}

fn parse(text: &str) -> Name {
    parse_name(text, true)
}

fn parse_name(text: &str, listing: bool) -> Name {
    let text = normalized(text);
    let mut result = Name::default();
    // Only explicit MusicBrainz markers are removed; arbitrary UUIDs stay text.
    let identity = regex(
        r"(?i)(?:musicbrainz[ _-]*(?:release[ _-]*group|release)[ _-]*(?:id)?\s*[:=]\s*|https?://(?:www[.])?musicbrainz[.]org/(?:release-group|release)/)[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}",
    );
    let text = identity.replace_all(&text, "");
    let labels = regex(r"\b(original(?: release)?|release)\s*(?:year)?\s*[:=]\s*((?:19|20)\d{2})");
    for captures in labels.captures_iter(&text) {
        if captures[1].starts_with("original") {
            result.original_years.push(captures[2].to_string());
        } else {
            result.release_years.push(captures[2].to_string());
        }
    }
    let text = labels.replace_all(&text, "");
    let bracket = regex(BRACKETS);
    let edition = regex(EDITION);
    let year = regex(r"^(?:19|20)\d{2}$");
    let featured = regex(r"^(?:feat(?:uring)?[.]?|ft[.]?)\s+(.+)$");
    let mut cleaned = String::new();
    let mut offset = 0;
    for found in bracket.find_iter(&text) {
        cleaned.push_str(&text[offset..found.start()]);
        let inner = &found.as_str()[found.as_str().chars().next().unwrap().len_utf8()
            ..found.as_str().len() - found.as_str().chars().last().unwrap().len_utf8()];
        let inner = inner.trim();
        if let Some(credit) = featured.captures(inner) {
            result.featured.push(credit[1].to_string());
        } else if edition.is_match(inner) {
            result.editions.insert(key(inner));
        } else if !versions(inner).is_empty() {
            result.version_text.push_str(inner);
            result.version_text.push(' ');
        } else if listing && year.is_match(inner) {
            result.years.push(inner.to_string());
        } else if matches!(inner, "single" | "ep" | "album") {
            result.release_type = Some(inner.to_string());
        } else if regex(r"^(?:cd|disc|disk)\s*\d{1,2}$").is_match(inner) {
            result.partial_scope = true;
        } else if !technical(inner) {
            cleaned.push_str(found.as_str());
        }
        cleaned.push(' ');
        offset = found.end();
    }
    cleaned.push_str(&text[offset..]);
    // Strip only standalone technical suffixes, never words within a name.
    loop {
        let current = trim(&cleaned);
        let mut removed = false;
        for (index, _) in current.char_indices().rev() {
            if index == 0
                || !current[..index].ends_with(|c: char| c.is_whitespace() || "._-/".contains(c))
            {
                continue;
            }
            if technical(trim(&current[index..])) {
                cleaned = current[..index].to_string();
                removed = true;
                break;
            }
        }
        if !removed {
            break;
        }
    }
    // A bare recording suffix must retain its dates as version evidence.
    let bare = regex(r"\s+[-/]\s+");
    let bare_version = regex(
        r"^(?:live\b|remix\b|instrumental\b|acoustic\b|unplugged\b|demo\b|karaoke\b|re-?record(?:ed|ing)\b|taylor['’]?s version\b|现场|混音|伴奏|不插电|重录)",
    );
    if let Some(found) = bare
        .find_iter(&cleaned)
        .find(|found| bare_version.is_match(&cleaned[found.end()..]))
    {
        result.version_text.push_str(&cleaned[found.end()..]);
        cleaned = cleaned[..found.start()].to_string();
    }
    let trailing_year = regex(r"(?:\s+|\s+-\s+)((?:19|20)\d{2})\s*$");
    if let Some(found) = trailing_year.captures(trim(&cleaned)).filter(|_| listing) {
        result.years.push(found[1].to_string());
        cleaned = trim(&cleaned)[..found.get(0).unwrap().start()].to_string();
    }
    result.text = cleaned.trim().to_string();
    result
}

fn technical(text: &str) -> bool {
    !text.is_empty() && regex(QUALITY).is_match(text)
}

fn cjk(c: char) -> bool {
    matches!(c as u32, 0x3040..=0x30ff | 0x3400..=0x9fff | 0xac00..=0xd7af)
}

// Consume a complete affix without allowing Ann→Anna or 王菲→王菲菲
// to prove a title. The remaining complete album name must also match.
fn without_artist(text: &str, artist: &str, components: &[&str], suffix: bool) -> Option<String> {
    let text = normalized(text);
    let artist = normalized(artist);
    let mut source: Vec<(usize, char)> = text
        .char_indices()
        .filter(|(_, c)| c.is_alphanumeric())
        .collect();
    let mut expected: Vec<char> = artist.chars().filter(|c| c.is_alphanumeric()).collect();
    if expected.is_empty() {
        return None;
    }
    if suffix {
        source.reverse();
        expected.reverse();
    }
    if source.len() < expected.len()
        || !source
            .iter()
            .zip(&expected)
            .all(|((_, actual), expected)| actual == expected)
    {
        return None;
    }
    // Known collaboration components retain their word boundaries. Removing
    // punctuation inside a single catalog artist (AC/DC, P!nk) is fine, but
    // ArtistGuest cannot establish the two credits Artist & Guest.
    if components.len() > 1 {
        let forward_expected: Vec<char> = artist.chars().filter(|c| c.is_alphanumeric()).collect();
        let mut matched = source[..expected.len()].to_vec();
        if suffix {
            matched.reverse();
        }
        let mut offset = 0;
        for component in components {
            let component: Vec<char> = normalized(component)
                .chars()
                .filter(|c| c.is_alphanumeric())
                .collect();
            if component.is_empty() {
                return None;
            }
            let start = forward_expected[offset..]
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
    if neighbor.is_some_and(|c| c.is_alphanumeric() && !cjk(c) && !cjk(edge)) {
        return None;
    }
    Some(if suffix {
        trim(&text[..index]).to_string()
    } else {
        trim(
            text[index + edge.len_utf8()..]
                .trim()
                .strip_prefix("- ")
                .unwrap_or(&text[index + edge.len_utf8()..]),
        )
        .trim_start_matches(['的', '之'])
        .to_string()
    })
}

fn identity_conflict(target: &MusicAcquisitionTarget, title: &str) -> bool {
    let pattern = regex(
        r"(?i)(?:musicbrainz[ _-]*(release[ _-]*group|release)[ _-]*(?:id)?\s*[:=]\s*|https?://(?:www[.])?musicbrainz[.]org/(release-group|release)/)([0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12})",
    );
    let title = normalized(title);
    let conflict = pattern.captures_iter(&title).any(|value| {
        let kind = value.get(1).or_else(|| value.get(2)).unwrap().as_str();
        let expected = if kind.contains("group") {
            &target.album.id
        } else {
            &target.release.id
        };
        !value[3].eq_ignore_ascii_case(expected)
    });
    conflict
}

pub(super) fn match_resource(target: &MusicAcquisitionTarget, title: &str) -> MusicResourceMatch {
    use MusicResourceMatchReason as Reason;
    use MusicResourceMatchStatus as Status;
    if title.len() > MAX_RESOURCE_TITLE_BYTES {
        return MusicResourceMatch {
            status: Status::Rejected,
            reasons: vec![Reason::EvidenceLimit],
            title_matches: false,
            artist_matches: false,
        };
    }
    let mut resource = parse(title);
    let album = parse_name(&target.album.title, false);
    let release = parse_name(&target.release.title, false);
    let names = [&album.text, &release.text];
    let artist = target
        .release
        .artist_name
        .as_deref()
        .filter(|name| !name.trim().is_empty())
        .unwrap_or(&target.album.artist_name);
    let credit_names: Vec<&str> = if let Some(credits) = target
        .release
        .artist_credits
        .as_ref()
        .filter(|credits| !credits.is_empty())
    {
        credits.iter().map(|credit| credit.name.as_str()).collect()
    } else {
        target
            .release
            .artist_names
            .as_ref()
            .filter(|names| !names.is_empty())
            .map(|names| names.iter().map(String::as_str).collect())
            .unwrap_or_else(|| vec![artist])
    };
    let strip_artist = |text: &str, suffix| without_artist(text, artist, &credit_names, suffix);
    let is_title =
        |text: &str| !key(text).is_empty() && names.iter().any(|name| key(text) == key(name));
    // A verified credit is removed before interpreting a bare version suffix,
    // so Artist - Live Through This does not become a version of Artist.
    let mut raw_artist_matches = false;
    for suffix in [false, true] {
        if let Some(remainder) = strip_artist(title, suffix) {
            let evidence = parse(&remainder);
            if is_title(&evidence.text) {
                resource = evidence;
                raw_artist_matches = true;
                break;
            }
        }
    }
    // A numeric work name is not a release date. Prefer a complete target name
    // before treating a trailing year as removable listing metadata.
    let literal = parse_name(title, false);
    if is_title(&literal.text)
        || [false, true]
            .into_iter()
            .any(|suffix| strip_artist(&literal.text, suffix).is_some_and(|rest| is_title(&rest)))
    {
        resource.text = literal.text;
        resource.years.clear();
    }
    let mut title_matches = is_title(&resource.text);
    let mut actual_name = resource.text.clone();
    let mut artist_matches = raw_artist_matches;
    let mut partial = resource.partial_scope;
    for suffix in [false, true] {
        if let Some(remainder) = strip_artist(&resource.text, suffix) {
            if is_title(&remainder) {
                title_matches = true;
                artist_matches = true;
                actual_name = remainder.clone();
            } else if let Some(track) =
                regex(r"^(?:track\s*)?\d{1,3}[.\s_-]+(.+)$").captures(&remainder)
            {
                if is_title(&track[1]) {
                    title_matches = true;
                    artist_matches = true;
                    partial = true;
                    actual_name = track[1].to_string();
                }
            }
        }
    }
    let mut reasons = Vec::new();
    let mut status = Status::Candidate;
    if identity_conflict(target, title) {
        reasons.push(Reason::IdentityConflict);
        status = Status::Rejected;
    } else if !title_matches {
        reasons.push(Reason::TitleMismatch);
        status = Status::Rejected;
    } else {
        if artist.trim().is_empty() {
            reasons.push(Reason::TargetArtistMissing);
        } else if !artist_matches {
            reasons.push(Reason::ArtistUnverified);
        }
        let target_type = target.album.release_type.as_deref().map(normalized);
        if partial
            || resource.release_type.as_deref().is_some_and(|kind| {
                matches!(kind, "single" | "ep") && target_type.as_deref() != Some(kind)
            })
        {
            reasons.push(Reason::PartialAlbum);
        }
        let target_versions = versions(&format!(
            "{} {} {}",
            target.release.title,
            target.album.title,
            target.album.release_type.as_deref().unwrap_or_default()
        ));
        if target_versions != versions(&format!("{} {}", actual_name, resource.version_text))
            || dates_conflict(&release.version_text, &resource.version_text)
        {
            reasons.push(Reason::VersionMismatch);
        }
        if resource.editions != release.editions {
            reasons.push(Reason::EditionUnverified);
        }
        let group_year = target
            .album
            .release_date
            .as_deref()
            .and_then(|date| date.get(..4));
        let edition_year = target
            .release
            .date
            .as_deref()
            .and_then(|date| date.get(..4));
        if resource.years.iter().any(|year| {
            group_year.is_some()
                && Some(year.as_str()) != group_year
                && Some(year.as_str()) != edition_year
        }) || resource
            .original_years
            .iter()
            .any(|year| group_year.is_some_and(|expected| expected != year))
            || resource
                .release_years
                .iter()
                .any(|year| edition_year.is_some_and(|expected| expected != year))
        {
            reasons.push(Reason::YearMismatch);
        }
        let known_features: Vec<_> = credit_names
            .into_iter()
            .chain(album.featured.iter().map(String::as_str))
            .chain(release.featured.iter().map(String::as_str))
            .map(key)
            .collect();
        if resource
            .featured
            .iter()
            .any(|credit| !known_features.contains(&key(credit)))
        {
            reasons.push(Reason::FeaturedCreditUnverified);
        }
        if reasons.is_empty() {
            reasons.push(Reason::Matched);
            status = Status::Matched;
        }
    }
    MusicResourceMatch {
        status,
        reasons,
        title_matches,
        artist_matches,
    }
}

fn dates_conflict(expected: &str, actual: &str) -> bool {
    let years = regex(r"(?:19|20)\d{2}");
    let left: BTreeSet<_> = years
        .find_iter(expected)
        .map(|year| year.as_str())
        .collect();
    let right: BTreeSet<_> = years.find_iter(actual).map(|year| year.as_str()).collect();
    if left.len() == 1 && right.len() == 1 && left != right {
        return true;
    }
    let dates = regex(r"((?:19|20)\d{2})[-./年](\d{1,2})[-./月](\d{1,2})");
    let values = |text: &str| -> BTreeSet<(u32, u32, u32)> {
        dates
            .captures_iter(text)
            .map(|date| {
                (
                    date[1].parse().unwrap(),
                    date[2].parse().unwrap(),
                    date[3].parse().unwrap(),
                )
            })
            .collect()
    };
    let (left, right) = (values(expected), values(actual));
    left.len() == 1 && right.len() == 1 && left != right
}

#[cfg(test)]
#[path = "../../../tests/unit/music/acquisition/matching.rs"]
mod tests;
