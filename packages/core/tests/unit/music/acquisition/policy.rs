use super::super::audio::audio_facts;
use super::*;

#[test]
fn default_policy_preserves_manual_review_of_unknown_and_conflicting_claims() {
    for title in [
        "Unknown album",
        "FLAC MP3 16bit 24bit 44.1kHz 96kHz 128kbps 320kbps",
    ] {
        assert!(evaluate(&MusicAudioPolicy::default(), &audio_facts(title)).accepted);
    }
}

#[test]
fn lossless_includes_hires_and_explicit_quality_sets_are_respected() {
    let policy = MusicAudioPolicy {
        qualities: vec![Quality::Lossless],
        ..Default::default()
    };
    for title in ["FLAC", "FLAC 24bit 96kHz", "DSD256"] {
        assert!(evaluate(&policy, &audio_facts(title)).accepted, "{title}");
    }
    assert_eq!(
        evaluate(&policy, &audio_facts("MP3 320kbps")).reasons,
        [Reason::QualityNotAllowed]
    );
    assert_eq!(
        evaluate(&policy, &audio_facts("M4A")).reasons,
        [Reason::QualityUnknown]
    );
    assert_eq!(
        evaluate(&policy, &audio_facts("FLAC MP3")).reasons,
        [Reason::QualityConflict]
    );
    let hires = MusicAudioPolicy {
        qualities: vec![Quality::Hires],
        ..Default::default()
    };
    assert_eq!(
        evaluate(&hires, &audio_facts("FLAC 16bit 44.1kHz")).reasons,
        [Reason::QualityNotAllowed]
    );
}

#[test]
fn format_policy_uses_case_insensitive_normalized_names_and_rejects_unknown_or_conflict() {
    let policy = MusicAudioPolicy {
        format_pattern: Some("^(FLAC|AIFF|OGG)$".into()),
        ..Default::default()
    };
    for title in ["FLAC", "AIF", "Vorbis"] {
        assert!(evaluate(&policy, &audio_facts(title)).accepted);
    }
    assert_eq!(
        evaluate(&policy, &audio_facts("MP3")).reasons,
        [Reason::FormatMismatch]
    );
    assert_eq!(
        evaluate(&policy, &audio_facts("Unknown")).reasons,
        [Reason::FormatUnknown]
    );
    assert_eq!(
        evaluate(&policy, &audio_facts("FLAC ALAC")).reasons,
        [Reason::FormatConflict]
    );
}

#[test]
fn numeric_minima_are_inclusive_and_all_failures_are_typed() {
    let policy = MusicAudioPolicy {
        min_bitrate_bps: Some(320_000),
        min_bit_depth: Some(24),
        min_sample_rate_hz: Some(96_000),
        ..Default::default()
    };
    assert!(evaluate(&policy, &audio_facts("FLAC 24bit 96kHz 320kbps")).accepted);
    assert_eq!(
        evaluate(&policy, &audio_facts("FLAC 16bit 44.1kHz 319kbps")).reasons,
        [
            Reason::BitrateBelowMinimum,
            Reason::BitDepthBelowMinimum,
            Reason::SampleRateBelowMinimum
        ]
    );
    assert_eq!(
        evaluate(&policy, &audio_facts("FLAC")).reasons,
        [
            Reason::BitrateUnknown,
            Reason::BitDepthUnknown,
            Reason::SampleRateUnknown
        ]
    );
    assert_eq!(
        evaluate(
            &policy,
            &audio_facts("FLAC 16bit 24bit 44.1kHz 96kHz 128kbps 320kbps")
        )
        .reasons,
        [
            Reason::BitrateConflict,
            Reason::BitDepthConflict,
            Reason::SampleRateConflict
        ]
    );
    let only_rate = MusicAudioPolicy {
        min_sample_rate_hz: Some(44_100),
        ..Default::default()
    };
    assert!(
        evaluate(&only_rate, &audio_facts("FLAC MP3 44.1kHz")).accepted,
        "an unrelated format conflict does not erase an unambiguous sample-rate claim"
    );
}

#[test]
fn invalid_or_unbounded_patterns_fail_before_evaluation() {
    for pattern in [
        "[",
        "(?=FLAC)",
        "(FLAC)\\1",
        "",
        "FLAC\n",
        &"x".repeat(201),
        "(?:[a-z]{10000}){10000}",
    ] {
        let policy = MusicAudioPolicy {
            format_pattern: Some(pattern.into()),
            ..Default::default()
        };
        assert_eq!(
            validate(&policy).unwrap_err().code,
            "music_audio_policy",
            "{pattern}"
        );
        assert_eq!(
            evaluate(&policy, &audio_facts("FLAC")).reasons,
            [Reason::InvalidPolicy]
        );
    }
    assert!(validate(&MusicAudioPolicy {
        format_pattern: Some("x".repeat(200)),
        ..Default::default()
    })
    .is_ok());
    assert_eq!(
        validate(&MusicAudioPolicy {
            min_bit_depth: Some(0),
            ..Default::default()
        })
        .unwrap_err()
        .code,
        "music_audio_policy"
    );
}
