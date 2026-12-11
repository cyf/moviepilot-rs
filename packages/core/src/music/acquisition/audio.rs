//! Bounded-regex interpretation of declared resource audio parameters.
//! Every tier and score is a listing claim. Conflicting claims remain unknown
//! rather than winning by order.
use super::audio_types::{
    MusicAudioClaimConflict as Conflict, MusicAudioQuality as Quality, MusicResourceAudioFacts,
};
use regex::Regex;
use std::{collections::BTreeSet, sync::LazyLock};

static FORMAT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)wavpack|dsd(?:64|128|256|512)?|sacd|flac|alac|wave|aiff|vorbis|opus|aif|dsf|dff|ape|wav|pcm|mp3|aac|m4a|ogg|wma").unwrap()
});
static DEPTH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(16|20|24|32)\s*(?:-?\s*bits?|位|b)").unwrap());
static RATE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(44(?:[. ]1)?|48|88(?:[. ]2)?|96|176(?:[. ]4)?|192|352(?:[. ]8)?|384|705(?:[. ]6)?|768)\s*k(?:hz)?").unwrap()
});
static HERTZ: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(44100|48000|88200|96000|176400|192000|352800|384000|705600|768000)\s*hz")
        .unwrap()
});
static PAIR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(16|20|24|32)\s*(?:-?bits?|b|位)?\s*[/_-]\s*(44[. ]1|48|88[. ]2|96|176[. ]4|192|352[. ]8|384|705[. ]6|768)\s*(?:k(?:hz)?)?").unwrap()
});
static BITRATE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)([0-9]{1,9}(?:\.[0-9]{1,3})?)\s*(mbps|mbit/s|kbps|kbits?/s|kb/s|kbits?|bps|bits?/s)",
    )
    .unwrap()
});
static BARE_BITRATE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(64|96|128|160|192|224|256|320|384|512|640|1411|1536|2304|4608)\s*k").unwrap()
});
static LOSSLESS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)lossless|无损音质|无损|無損音質|無損").unwrap());
static HIRES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)hi[ ._-]?res(?:olution)?|高解析|高分辨率音频|高分辨率音頻").unwrap()
});
static LOSSY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)lossy|有损|有損").unwrap());
static TRACK_FRACTION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(?:track|disc|disk|cd|曲目|音轨|音軌)\s*$").unwrap());

fn token_edges(text: &str, start: usize, end: usize) -> bool {
    text[..start]
        .chars()
        .next_back()
        .is_none_or(|c| !c.is_ascii_alphanumeric())
        && text[end..]
            .chars()
            .next()
            .is_none_or(|c| !c.is_ascii_alphanumeric())
}

fn number_edges(text: &str, start: usize, end: usize) -> bool {
    text[..start]
        .chars()
        .next_back()
        .is_none_or(|c| !c.is_ascii_digit())
        && text[end..]
            .chars()
            .next()
            .is_none_or(|c| !c.is_ascii_alphanumeric())
}

fn marker(text: &str, pattern: &Regex) -> bool {
    pattern
        .find_iter(text)
        .any(|m| token_edges(text, m.start(), m.end()))
}

fn khz(value: &str) -> Option<u32> {
    let value = value.replace(' ', ".");
    value
        .parse::<f64>()
        .ok()
        .map(|rate| (rate * 1000.0).round() as u32)
}

fn one(values: &BTreeSet<u32>, conflict: Conflict, conflicts: &mut Vec<Conflict>) -> Option<u32> {
    if values.len() > 1 {
        conflicts.push(conflict);
        None
    } else {
        values.first().copied()
    }
}

fn codec_lossless(codec: &str) -> Option<bool> {
    match codec {
        "dsd" | "flac" | "alac" | "ape" | "wav" | "aiff" | "pcm" | "wavpack" => Some(true),
        "mp3" | "aac" | "ogg" | "opus" | "wma" => Some(false),
        _ => None,
    }
}

pub(crate) fn audio_facts(title: &str) -> MusicResourceAudioFacts {
    let mut facts = MusicResourceAudioFacts::default();
    let mut codecs = BTreeSet::new();
    for matched in FORMAT.find_iter(title) {
        // Compact FLAC24bit is supported; Latin words containing a codec are not.
        let left = title[..matched.start()].chars().next_back();
        let right = title[matched.end()..].chars().next();
        if left.is_some_and(|c| c.is_ascii_alphanumeric())
            || right.is_some_and(|c| c.is_ascii_alphabetic())
        {
            continue;
        }
        let value = matched.as_str().to_ascii_lowercase();
        let canonical = match value.as_str() {
            "dsf" | "dff" | "sacd" => "dsd",
            "wave" => "wav",
            "aif" => "aiff",
            "vorbis" => "ogg",
            value if value.starts_with("dsd") => "dsd",
            value => value,
        };
        codecs.insert(canonical.to_owned());
    }
    let mut concrete = codecs.clone();
    if concrete.contains("aac") || concrete.contains("alac") {
        concrete.remove("m4a");
    }
    if concrete.len() > 1 {
        facts.conflicts.push(Conflict::Format);
    }
    facts.codecs = codecs.into_iter().collect();
    let explicit_lossless = marker(title, &LOSSLESS) || marker(title, &HIRES);
    let explicit_lossy = marker(title, &LOSSY);
    let mut lossless = BTreeSet::new();
    for codec in &facts.codecs {
        // WMA has a legitimate lossless subtype; M4A alone names a container.
        if codec == "wma" && explicit_lossless {
            continue;
        }
        if let Some(value) = codec_lossless(codec) {
            lossless.insert(value);
        }
    }
    if explicit_lossless {
        lossless.insert(true);
    }
    if explicit_lossy {
        lossless.insert(false);
    }
    if lossless.len() > 1 {
        facts.conflicts.push(Conflict::Lossless);
    } else {
        facts.lossless = lossless.first().copied();
    }

    let mut depths = BTreeSet::new();
    let mut rates = BTreeSet::new();
    let mut bitrates = BTreeSet::new();
    for capture in DEPTH.captures_iter(title) {
        let m = capture.get(0).unwrap();
        if number_edges(title, m.start(), m.end()) {
            depths.insert(capture[1].parse::<u32>().unwrap());
        }
    }
    let mut rate_spans = Vec::new();
    for capture in RATE.captures_iter(title) {
        let m = capture.get(0).unwrap();
        let explicit_hertz = m.as_str().to_ascii_lowercase().ends_with("hz");
        if number_edges(title, m.start(), m.end())
            && (explicit_hertz || facts.lossless == Some(true))
        {
            rates.extend(khz(&capture[1]));
            rate_spans.push(m.range());
        }
    }
    for capture in HERTZ.captures_iter(title) {
        let m = capture.get(0).unwrap();
        if number_edges(title, m.start(), m.end()) {
            rates.insert(capture[1].parse::<u32>().unwrap());
        }
    }
    for capture in PAIR.captures_iter(title) {
        let m = capture.get(0).unwrap();
        // Unit-free 24/96 needs explicit audio context, not a track fraction.
        if number_edges(title, m.start(), m.end())
            && !TRACK_FRACTION.is_match(&title[..m.start()])
            && (!facts.codecs.is_empty()
                || explicit_lossless
                || m.as_str().contains(['b', 'B', '位', 'k', 'K']))
        {
            depths.insert(capture[1].parse::<u32>().unwrap());
            rates.extend(khz(&capture[2]));
            rate_spans.push(m.range());
        }
    }
    for capture in BITRATE.captures_iter(title) {
        let m = capture.get(0).unwrap();
        if number_edges(title, m.start(), m.end()) {
            let unit = capture[2].to_ascii_lowercase();
            let factor = if unit.starts_with('m') {
                1_000_000.0
            } else if unit.starts_with('k') {
                1000.0
            } else {
                1.0
            };
            let value = capture[1].parse::<f64>().unwrap() * factor;
            if value > 0.0 && value <= u32::MAX as f64 {
                bitrates.insert(value.round() as u32);
            }
        }
    }
    if !facts.codecs.is_empty() {
        for capture in BARE_BITRATE.captures_iter(title) {
            let m = capture.get(0).unwrap();
            if number_edges(title, m.start(), m.end())
                && !rate_spans
                    .iter()
                    .any(|span| span.start <= m.start() && m.start() < span.end)
            {
                bitrates.insert(capture[1].parse::<u32>().unwrap() * 1000);
            }
        }
    }
    facts.bit_depth = one(&depths, Conflict::BitDepth, &mut facts.conflicts);
    facts.sample_rate_hz = one(&rates, Conflict::SampleRate, &mut facts.conflicts);
    facts.bitrate_bps = one(&bitrates, Conflict::Bitrate, &mut facts.conflicts);
    let quality_conflict = facts.conflicts.iter().any(|conflict| {
        matches!(
            conflict,
            Conflict::Format | Conflict::Lossless | Conflict::BitDepth | Conflict::SampleRate
        )
    });
    facts.quality = if quality_conflict {
        None
    } else if facts.codecs.iter().any(|codec| codec == "dsd")
        || (facts.lossless == Some(true)
            && (facts.bit_depth.is_some_and(|v| v >= 24)
                || facts.sample_rate_hz.is_some_and(|v| v >= 88_200)))
    {
        Some(Quality::Hires)
    } else if facts.lossless == Some(true) {
        Some(Quality::Lossless)
    } else if facts.lossless == Some(false)
        || (facts.codecs.is_empty() && facts.bitrate_bps.is_some())
    {
        Some(Quality::Lossy)
    } else {
        None
    };
    facts.quality_score = quality_score(&facts);
    facts
}

/// Stable 0–100 ranking for explicitly supplied audio facts. It verifies no
/// source bytes and never converts a listing score into measured upgrade proof.
pub fn quality_score(facts: &MusicResourceAudioFacts) -> u32 {
    if !facts.conflicts.is_empty() {
        return 0;
    }
    if facts.codecs.iter().any(|codec| codec == "dsd")
        || (facts.lossless == Some(true)
            && facts.bit_depth.is_some_and(|v| v >= 24)
            && facts.sample_rate_hz.is_some_and(|v| v >= 192_000))
    {
        return 100;
    }
    if facts.lossless == Some(true) {
        let depth = match facts.bit_depth {
            Some(24..) => 5,
            Some(16..) => 2,
            _ => 0,
        };
        let rate = match facts.sample_rate_hz {
            Some(176_400..) => 7,
            Some(88_200..) => 5,
            Some(_) => 2,
            _ => 0,
        };
        return (86 + depth + rate).min(99);
    }
    match facts.bitrate_bps.filter(|value| *value > 0) {
        Some(320_000..) => 80,
        Some(256_000..) => 70,
        Some(192_000..) => 60,
        Some(128_000..) => 50,
        Some(_) => 40,
        None if facts.lossless == Some(false) => 35,
        _ => 0,
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/music/acquisition/audio.rs"]
mod tests;
