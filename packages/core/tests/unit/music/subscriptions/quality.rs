use super::*;
fn properties(codec: AudioCodec) -> AudioProperties {
    let lossless = matches!(
        codec,
        AudioCodec::Flac | AudioCodec::Alac | AudioCodec::Pcm | AudioCodec::Ape | AudioCodec::Dsd
    );
    AudioProperties {
        source: AudioEvidenceSource::Stream,
        container: match codec {
            AudioCodec::Flac => AudioContainer::Flac,
            AudioCodec::Mp3 => AudioContainer::Mpeg,
            AudioCodec::Aac | AudioCodec::Alac => AudioContainer::Mp4,
            AudioCodec::Pcm => AudioContainer::Wav,
            AudioCodec::Vorbis => AudioContainer::Vorbis,
            AudioCodec::Opus => AudioContainer::Opus,
            AudioCodec::Ape => AudioContainer::Ape,
            AudioCodec::Dsd => AudioContainer::Dsf,
        },
        codec,
        duration_ms: Some(1000.0),
        sample_rate: Some(44_100),
        bit_depth: lossless.then_some(16),
        bitrate_bps: Some(320_000),
        channels: Some(2),
        lossless: Some(lossless),
        quality: Some(if lossless {
            AudioQuality::Lossless
        } else {
            AudioQuality::Lossy
        }),
    }
}

#[test]
fn actual_stream_codecs_and_quality_scores_share_acquisition_policy() {
    for (codec, name, score) in [
        (AudioCodec::Flac, "flac", 90),
        (AudioCodec::Alac, "alac", 90),
        (AudioCodec::Mp3, "mp3", 80),
        (AudioCodec::Aac, "aac", 80),
    ] {
        let facts = measured_facts(&properties(codec));
        assert_eq!(facts.codecs, [name]);
        assert_eq!(facts.quality_score, score);
        let policy = MusicAudioPolicy {
            qualities: vec![MusicAudioQuality::Lossless],
            ..Default::default()
        };
        assert_eq!(
            acquisition::policy::evaluate(&policy, &facts).accepted,
            matches!(codec, AudioCodec::Flac | AudioCodec::Alac)
        );
    }
}

#[test]
fn hires_measurements_and_missing_minima_are_not_inferred_from_names() {
    let mut measured = properties(AudioCodec::Flac);
    measured.bit_depth = Some(24);
    measured.sample_rate = Some(192_000);
    measured.quality = Some(AudioQuality::Hires);
    let policy = MusicAudioPolicy {
        qualities: vec![MusicAudioQuality::Hires],
        min_bit_depth: Some(24),
        min_sample_rate_hz: Some(192_000),
        ..Default::default()
    };
    let facts = measured_facts(&measured);
    assert_eq!(facts.quality_score, 100);
    assert!(acquisition::policy::evaluate(&policy, &facts).accepted);
    measured.bit_depth = None;
    assert!(!acquisition::policy::evaluate(&policy, &measured_facts(&measured)).accepted);
    measured.source = AudioEvidenceSource::Filename;
    assert_eq!(
        measured_facts(&measured),
        MusicResourceAudioFacts::default()
    );
}
