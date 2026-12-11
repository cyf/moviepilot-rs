use super::*;

#[test]
fn canonical_aliases_and_dsd_variants_retain_stable_lowercase_names() {
    for (title, canonical) in [
        ("WAVE", "wav"),
        ("AIF", "aiff"),
        ("AIFF", "aiff"),
        ("VORBIS", "ogg"),
        ("OGG", "ogg"),
        ("PCM", "pcm"),
        ("WavPack", "wavpack"),
        ("DSF", "dsd"),
        ("DFF", "dsd"),
        ("SACD", "dsd"),
        ("DSD64", "dsd"),
        ("DSD128", "dsd"),
        ("DSD256", "dsd"),
        ("DSD512", "dsd"),
    ] {
        let facts = audio_facts(title);
        assert_eq!(facts.codecs, [canonical], "{title}");
        assert!(facts.conflicts.is_empty());
        if canonical == "dsd" {
            assert_eq!(facts.quality, Some(Quality::Hires));
            assert_eq!(facts.quality_score, 100);
            assert!(facts.bit_depth.is_none() && facts.sample_rate_hz.is_none());
        }
    }
    assert_eq!(audio_facts("WAVE WAV").codecs, ["wav"]);
    assert!(audio_facts("WAVE WAV").conflicts.is_empty());
}

#[test]
fn explicit_lossless_and_hires_preserve_unknown_parameters_and_m4a_uncertainty() {
    for title in ["Lossless", "Hi-Res", "无损", "無損", "高解析"] {
        let facts = audio_facts(title);
        assert_eq!(facts.lossless, Some(true), "{title}");
        assert_eq!(facts.quality, Some(Quality::Lossless));
        assert_eq!(facts.quality_score, 86);
        assert!(facts.bit_depth.is_none() && facts.sample_rate_hz.is_none());
    }
    let container = audio_facts("M4A 320kbps");
    assert!(container.lossless.is_none() && container.quality.is_none());
    assert_eq!(audio_facts("M4A AAC").lossless, Some(false));
    assert!(audio_facts("M4A ALAC").conflicts.is_empty());
    assert_eq!(audio_facts("WMA lossless").lossless, Some(true));
    assert_eq!(audio_facts("WMA").lossless, Some(false));
    let contradictory = audio_facts("MP3 lossless");
    assert!(contradictory.lossless.is_none() && contradictory.quality.is_none());
    assert!(contradictory.conflicts.contains(&Conflict::Lossless));
}

#[test]
fn compact_bit_depth_and_sample_rate_forms_are_distinct_from_bitrate() {
    for (title, depth, rate) in [
        ("Album.FLAC24bit.96kHz", 24, 96_000),
        ("ALAC [16B-44.1kHz]", 16, 44_100),
        ("PCM 24/96", 24, 96_000),
        ("FLAC 24-192", 24, 192_000),
        ("AIFF 20 bits 88 2 kHz", 20, 88_200),
        ("FLAC 32位 768000 Hz", 32, 768_000),
    ] {
        let facts = audio_facts(title);
        assert_eq!(facts.bit_depth, Some(depth), "{title}");
        assert_eq!(facts.sample_rate_hz, Some(rate), "{title}");
        assert_eq!(facts.bitrate_bps, None, "{title}");
        assert!(facts.conflicts.is_empty(), "{title}");
    }
}

#[test]
fn bitrate_units_and_compact_lossy_claims_do_not_become_sample_rates() {
    for (title, expected) in [
        ("MP3 320kbps", 320_000),
        ("AAC 256 kb/s", 256_000),
        ("MP3.192K", 192_000),
        ("OPUS 128K", 128_000),
        ("PCM 2.304Mbps", 2_304_000),
        ("MP3 320000bps", 320_000),
    ] {
        let facts = audio_facts(title);
        assert_eq!(facts.bitrate_bps, Some(expected), "{title}");
        assert_eq!(facts.sample_rate_hz, None, "{title}");
    }
    assert_eq!(audio_facts("FLAC 192K").sample_rate_hz, Some(192_000));
    assert_eq!(audio_facts("FLAC 192K").bitrate_bps, None);
}

#[test]
fn conflicting_claims_never_choose_first_or_last_values() {
    let facts = audio_facts("FLAC MP3 16bit 24bit 44.1kHz 96kHz 128kbps 320kbps");
    assert_eq!(facts.codecs, ["flac", "mp3"]);
    assert!(facts.lossless.is_none() && facts.quality.is_none());
    assert!(
        facts.bit_depth.is_none() && facts.sample_rate_hz.is_none() && facts.bitrate_bps.is_none()
    );
    assert_eq!(
        facts.conflicts,
        [
            Conflict::Format,
            Conflict::Lossless,
            Conflict::BitDepth,
            Conflict::SampleRate,
            Conflict::Bitrate
        ]
    );
    assert_eq!(facts.quality_score, 0);
    let equal = audio_facts("FLAC 24bit 24-bit 96kHz 96000Hz 320kbps 320000bps");
    assert!(equal.conflicts.is_empty());
    assert_eq!(
        (equal.bit_depth, equal.sample_rate_hz, equal.bitrate_bps),
        (Some(24), Some(96_000), Some(320_000))
    );
}

#[test]
fn boundary_checks_do_not_extract_artist_substrings_years_or_track_counts() {
    for title in [
        "landscape FLACtion MP3player NativeDSD DSDX",
        "Album 2024 16 tracks 320 pages 96 minutes 24/96",
        "FLAC Track 24/96",
        "FLAC disc 16/44.1",
        "Album 2024bit 1996kHz",
    ] {
        let facts = audio_facts(title);
        assert!(
            facts.bit_depth.is_none()
                && facts.sample_rate_hz.is_none()
                && facts.bitrate_bps.is_none(),
            "{title}"
        );
    }
    assert!(audio_facts("landscape FLACtion MP3player NativeDSD DSDX")
        .codecs
        .is_empty());
    assert_eq!(audio_facts("专辑FLAC").codecs, ["flac"]);
}

#[test]
fn quality_tiers_and_scores_match_pinned_thresholds() {
    for (title, tier, score) in [
        ("FLAC", Quality::Lossless, 86),
        ("FLAC 16bit 44.1kHz", Quality::Lossless, 90),
        ("FLAC 24bit 44.1kHz", Quality::Hires, 93),
        ("FLAC 16bit 88.2kHz", Quality::Hires, 93),
        ("FLAC 24bit 96kHz", Quality::Hires, 96),
        ("FLAC 24bit 176.4kHz", Quality::Hires, 98),
        ("FLAC 24bit 192kHz", Quality::Hires, 100),
        ("MP3", Quality::Lossy, 35),
        ("MP3 96kbps", Quality::Lossy, 40),
        ("MP3 128kbps", Quality::Lossy, 50),
        ("MP3 192kbps", Quality::Lossy, 60),
        ("MP3 256kbps", Quality::Lossy, 70),
        ("MP3 320kbps", Quality::Lossy, 80),
    ] {
        let facts = audio_facts(title);
        assert_eq!(facts.quality, Some(tier), "{title}");
        assert_eq!(facts.quality_score, score, "{title}");
    }
    assert_eq!(audio_facts("Unknown").quality_score, 0);
}
