use super::*;
use lofty::tag::{ItemValue, Tag, TagItem, TagType};
use lofty::{
    id3::v2::{FrameId, TextInformationFrame},
    TextEncoding,
};
use std::io::Cursor;

fn tagged_file(tags: Vec<Tag>) -> TaggedFile {
    TaggedFile::new(FileType::Flac, FileProperties::default(), tags)
}

fn tagged(key: ItemKey, values: &[&str]) -> Tag {
    let mut tag = Tag::new(TagType::VorbisComments);
    for value in values {
        tag.push_unchecked(TagItem::new(key, ItemValue::Text((*value).into())));
    }
    tag
}

fn id3_bytes(frames: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
    let mut payload = Vec::new();
    for (id, content) in frames {
        payload.extend_from_slice(*id);
        payload.extend_from_slice(&(content.len() as u32).to_be_bytes());
        payload.extend_from_slice(&[0, 0]);
        payload.extend_from_slice(content);
    }
    let length = payload.len() as u32;
    let mut file = b"ID3\x03\0\0".to_vec();
    file.extend_from_slice(&[
        ((length >> 21) & 0x7f) as u8,
        ((length >> 14) & 0x7f) as u8,
        ((length >> 7) & 0x7f) as u8,
        (length & 0x7f) as u8,
    ]);
    file.extend(payload);
    let fixture = include_bytes!("../../../fixtures/audio/mp3-cbr.mp3");
    let start = if fixture.starts_with(b"ID3") {
        10 + synchsafe(&fixture[6..10]).unwrap() as usize
    } else {
        0
    };
    file.extend_from_slice(&fixture[start..]);
    file
}

#[test]
fn native_id3_positions_keep_fractions_invalid_values_and_multiple_numbers() {
    let mut tag = Id3v2Tag::default();
    tag.insert(Frame::Text(TextInformationFrame::new(
        FrameId::Valid("TRCK".into()),
        TextEncoding::UTF8,
        "03/7\x004/8",
    )));
    tag.insert(Frame::Text(TextInformationFrame::new(
        FrameId::Valid("TPOS".into()),
        TextEncoding::UTF8,
        "2/nope",
    )));
    tag.insert_user_text("VERSION".into(), "Live".into());
    let positions = native_id3_positions(Some(&tag));
    let file = TaggedFile::new(FileType::Mpeg, FileProperties::default(), vec![tag.into()]);
    let file = preserve_id3_positions(file, positions);
    let mut evidence = empty_evidence(Path::new("sample.mp3"));
    extract_tags(&file, &mut evidence);
    assert_eq!(evidence.track.numbers, [3, 4]);
    assert_eq!(evidence.track.totals, [7, 8]);
    assert!(evidence.disc.numbers.is_empty());
    assert!(evidence.disc.totals.is_empty());
    assert_eq!(
        evidence
            .tags
            .iter()
            .find(|tag| tag.key == AudioTagKey::TrackNumber)
            .unwrap()
            .values,
        ["03/7", "4/8"]
    );
    assert_eq!(
        evidence
            .tags
            .iter()
            .find(|tag| tag.key == AudioTagKey::DiscNumber)
            .unwrap()
            .values,
        ["2/nope"]
    );
    assert!(evidence
        .warnings
        .iter()
        .any(|warning| warning.code == AudioWarningCode::InvalidNumber));
    assert_eq!(
        evidence
            .tags
            .iter()
            .find(|tag| tag.key == AudioTagKey::Version)
            .unwrap()
            .values,
        ["Live"]
    );
}

#[test]
fn raw_id3_preflight_rejects_replaced_frames_and_accepts_distinct_identity_descriptions() {
    for frames in [
        vec![
            (b"TRCK", b"\x003/7".as_slice()),
            (b"TRCK", b"\x004/8".as_slice()),
        ],
        vec![
            (b"TPOS", b"\x001/2".as_slice()),
            (b"TPOS", b"\x002/2".as_slice()),
        ],
        vec![
            (b"TXXX", b"\x03MusicBrainz Album Id\0first".as_slice()),
            (b"TXXX", b"\x03MusicBrainz Album Id\0second".as_slice()),
        ],
        vec![
            (b"UFID", b"http://musicbrainz.org\0first".as_slice()),
            (b"UFID", b"http://musicbrainz.org\0second".as_slice()),
        ],
    ] {
        assert!(matches!(
            preflight_id3(&mut Cursor::new(id3_bytes(&frames))),
            Err(ParseFailure::ConflictingTag(_))
        ));
    }
    let frames = [
        (b"TXXX", b"\x03MusicBrainz Track Id\0first".as_slice()),
        (
            b"TXXX",
            b"\x03MusicBrainz Release Track Id\0second".as_slice(),
        ),
        (b"TXXX", b"\x03MusicBrainz Album Id\0third".as_slice()),
        (
            b"TXXX",
            b"\x03MusicBrainz Release Group Id\0fourth".as_slice(),
        ),
    ];
    assert!(preflight_id3(&mut Cursor::new(id3_bytes(&frames))).is_ok());
}

#[test]
fn raw_id3_keeps_separate_identities_fractions_and_v1_v2_conflicts() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("tagged.mp3");
    let mut bytes = id3_bytes(&[
        (
            b"UFID",
            b"http://musicbrainz.org\x0011111111-1111-4111-8111-111111111111",
        ),
        (
            b"TXXX",
            b"\x03MusicBrainz Release Track Id\x0044444444-4444-4444-8444-444444444444",
        ),
        (
            b"TXXX",
            b"\x03MusicBrainz Album Id\x0022222222-2222-4222-8222-222222222222",
        ),
        (
            b"TXXX",
            b"\x03MusicBrainz Release Group Id\x0033333333-3333-4333-8333-333333333333",
        ),
        (b"TIT2", b"\x03New title"),
        (b"TRCK", b"\x0003/7"),
    ]);
    let mut v1 = [0; 128];
    v1[..3].copy_from_slice(b"TAG");
    v1[3..12].copy_from_slice(b"Old title");
    v1[93..97].copy_from_slice(b"2026");
    v1[125] = 0;
    v1[126] = 4;
    bytes.extend_from_slice(&v1);
    std::fs::write(&path, bytes).unwrap();
    let evidence = probe(&path, &AtomicBool::new(false)).unwrap();
    assert_eq!(evidence.status, AudioReadStatus::Partial);
    assert_eq!(
        evidence.identity.recording_ids,
        ["11111111-1111-4111-8111-111111111111"]
    );
    assert_eq!(
        evidence.identity.release_track_ids,
        ["44444444-4444-4444-8444-444444444444"]
    );
    assert_eq!(
        evidence.identity.release_ids,
        ["22222222-2222-4222-8222-222222222222"]
    );
    assert_eq!(
        evidence.identity.release_group_ids,
        ["33333333-3333-4333-8333-333333333333"]
    );
    let titles: Vec<&str> = evidence
        .tags
        .iter()
        .filter(|tag| tag.key == AudioTagKey::Title)
        .flat_map(|tag| tag.values.iter().map(String::as_str))
        .collect();
    assert!(titles.contains(&"New title"));
    assert!(titles.contains(&"Old title"));
    assert_eq!(evidence.track.numbers, [3, 4]);
    assert_eq!(evidence.track.totals, [7]);
    assert!(evidence
        .tags
        .iter()
        .any(|tag| tag.key == AudioTagKey::TrackNumber
            && tag.values.iter().any(|value| value == "03/7")));
    assert_eq!(evidence.properties.unwrap().codec, AudioCodec::Mp3);
}

#[test]
fn raw_id3_ambiguous_shapes_fail_closed_with_no_trusted_evidence() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("duplicate.mp3");
    std::fs::write(
        &path,
        id3_bytes(&[(b"TRCK", b"\x003/7"), (b"TRCK", b"\x004/8")]),
    )
    .unwrap();
    let evidence = probe(&path, &AtomicBool::new(false)).unwrap();
    assert_eq!(evidence.status, AudioReadStatus::Failed);
    assert!(evidence.tags.is_empty());
    assert!(evidence.identity.release_ids.is_empty());
    assert!(evidence.track.numbers.is_empty());
    assert!(evidence.properties.is_none());
    assert!(evidence
        .warnings
        .iter()
        .any(|warning| warning.code == AudioWarningCode::ConflictingTags));
    for flags in [0x80, 0x40] {
        let mut bytes = id3_bytes(&[(b"TRCK", b"\x003/7")]);
        bytes[5] = flags;
        assert!(matches!(
            preflight_id3(&mut Cursor::new(bytes)),
            Err(ParseFailure::UnsupportedTag)
        ));
    }
    let mut bytes = id3_bytes(&[(b"TRCK", b"\x003/7")]);
    bytes[19] = 0x40; // ID3v2.3 frame encryption.
    assert!(matches!(
        preflight_id3(&mut Cursor::new(bytes)),
        Err(ParseFailure::UnsupportedTag)
    ));
}

#[test]
fn measured_quality_uses_upstream_thresholds_and_never_treats_lossy_as_hires() {
    for (rate, depth, codec, expected) in [
        (44_100, 16, AudioCodec::Flac, AudioQuality::Lossless),
        (64_000, 20, AudioCodec::Flac, AudioQuality::Lossless),
        (48_000, 24, AudioCodec::Alac, AudioQuality::Hires),
        (88_200, 16, AudioCodec::Flac, AudioQuality::Hires),
        (96_000, 24, AudioCodec::Flac, AudioQuality::Hires),
        (44_100, 16, AudioCodec::Pcm, AudioQuality::Lossless),
        (96_000, 24, AudioCodec::Ape, AudioQuality::Hires),
        (192_000, 32, AudioCodec::Aac, AudioQuality::Lossy),
        (44_100, 0, AudioCodec::Mp3, AudioQuality::Lossy),
        (48_000, 24, AudioCodec::Vorbis, AudioQuality::Lossy),
        (48_000, 24, AudioCodec::Opus, AudioQuality::Lossy),
    ] {
        let stream = FileProperties::new(
            Duration::from_millis(1500),
            Some(512),
            Some(320),
            Some(rate),
            Some(depth),
            Some(2),
            None,
        );
        let facts = stream_properties(&stream, AudioContainer::Flac, codec);
        assert_eq!(facts.quality, Some(expected));
        assert_eq!(facts.duration_ms, Some(1500.0));
        assert_eq!(facts.bitrate_bps, Some(320_000));
        if expected == AudioQuality::Lossy {
            assert_eq!(facts.bit_depth, None);
        }
    }
    let missing = stream_properties(
        &FileProperties::default(),
        AudioContainer::Flac,
        AudioCodec::Flac,
    );
    assert_eq!(missing.duration_ms, None);
    assert_eq!(missing.sample_rate, None);
    assert_eq!(missing.bit_depth, None);
    assert_eq!(missing.bitrate_bps, None);
    assert_eq!(missing.channels, None);
}

#[test]
fn tag_ids_remain_distinct_and_conflicting_raw_values_are_visible() {
    let recording = "11111111-1111-4111-8111-111111111111";
    let release = "22222222-2222-4222-8222-222222222222";
    let group = "33333333-3333-4333-8333-333333333333";
    let track = "44444444-4444-4444-8444-444444444444";
    let file = tagged_file(vec![
        tagged(ItemKey::MusicBrainzRecordingId, &[recording]),
        tagged(ItemKey::MusicBrainzTrackId, &[track]),
        tagged(ItemKey::MusicBrainzReleaseId, &[release, group, "invalid"]),
        tagged(ItemKey::MusicBrainzReleaseGroupId, &[group]),
        tagged(ItemKey::TrackArtist, &["坂本龍一", "Alva Noto"]),
    ]);
    let mut evidence = empty_evidence(Path::new("sample.flac"));
    extract_tags(&file, &mut evidence);
    assert_eq!(evidence.identity.recording_ids, [recording]);
    assert_eq!(evidence.identity.release_track_ids, [track]);
    assert_eq!(evidence.identity.release_group_ids, [group]);
    assert_eq!(evidence.identity.release_ids, [release, group]);
    let release_tag = evidence
        .tags
        .iter()
        .find(|tag| tag.key == AudioTagKey::ReleaseId)
        .unwrap();
    assert_eq!(release_tag.values, [release, group, "invalid"]);
    assert!(evidence
        .warnings
        .iter()
        .any(|item| item.code == AudioWarningCode::ConflictingTags
            && item.field == Some(AudioTagKey::ReleaseId)));
    assert!(evidence
        .warnings
        .iter()
        .any(|item| item.code == AudioWarningCode::InvalidId));
    assert!(!evidence
        .warnings
        .iter()
        .any(|item| item.field == Some(AudioTagKey::Artists)));
}

#[test]
fn positions_preserve_raw_fractions_and_collect_normalized_conflicts() {
    let file = tagged_file(vec![
        tagged(ItemKey::TrackNumber, &["03/7", "3"]),
        tagged(ItemKey::TrackTotal, &["7", "9"]),
        tagged(ItemKey::DiscNumber, &["2/3"]),
        tagged(ItemKey::DiscTotal, &["3"]),
    ]);
    let mut evidence = empty_evidence(Path::new("sample.flac"));
    extract_tags(&file, &mut evidence);
    assert_eq!(evidence.track.numbers, [3]);
    assert_eq!(evidence.track.totals, [7, 9]);
    assert_eq!(evidence.disc.numbers, [2]);
    assert_eq!(evidence.disc.totals, [3]);
    assert_eq!(
        evidence
            .tags
            .iter()
            .find(|tag| tag.key == AudioTagKey::TrackNumber)
            .unwrap()
            .values,
        ["03/7", "3"]
    );
    assert!(evidence
        .warnings
        .iter()
        .any(|item| item.code == AudioWarningCode::ConflictingTags
            && item.field == Some(AudioTagKey::TrackNumber)));
    assert!(!evidence
        .warnings
        .iter()
        .any(|item| item.field == Some(AudioTagKey::DiscNumber)));
    for invalid in ["0", "-1", "a", "3/0", "3/7/9", "100001", "3/"] {
        assert!(!valid_number(invalid));
    }
}

#[test]
fn serialized_tags_are_bounded_and_omitted_ids_cannot_become_trusted_identity() {
    let mut tag = Tag::new(TagType::VorbisComments);
    for index in 0..500 {
        tag.push_unchecked(TagItem::new(
            ItemKey::TrackArtist,
            ItemValue::Text(format!("歌手{index}{}", "夜".repeat(300))),
        ));
    }
    tag.push_unchecked(TagItem::new(
        ItemKey::MusicBrainzReleaseId,
        ItemValue::Text("22222222-2222-4222-8222-222222222222".into()),
    ));
    let mut evidence = empty_evidence(Path::new("sample.flac"));
    extract_tags(&tagged_file(vec![tag]), &mut evidence);
    assert!(serde_json::to_vec(&evidence.tags).unwrap().len() <= MAX_EVIDENCE_BYTES);
    assert!(
        evidence
            .tags
            .iter()
            .map(|tag| tag.values.len())
            .sum::<usize>()
            <= MAX_FIELD_VALUES
    );
    assert!(evidence
        .warnings
        .iter()
        .any(|item| item.code == AudioWarningCode::TagLimit));

    let file = tagged_file(vec![tagged(
        ItemKey::MusicBrainzReleaseId,
        &[
            "22222222-2222-4222-8222-222222222222",
            &"a".repeat(MAX_TEXT_BYTES + 1),
        ],
    )]);
    let mut evidence = empty_evidence(Path::new("sample.flac"));
    extract_tags(&file, &mut evidence);
    assert!(evidence.identity.release_ids.is_empty());
    assert!(evidence
        .tags
        .iter()
        .any(|tag| tag.key == AudioTagKey::ReleaseId));
}

#[test]
fn reader_limits_cancellation_timeout_and_seek_bounds_are_enforced() {
    let cancelled = AtomicBool::new(false);
    let mut reader = BoundedReader::new(Cursor::new(vec![0; 100]), 100, &cancelled);
    assert!(reader.seek(SeekFrom::Start(101)).is_err());
    assert!(reader.seek(SeekFrom::Current(-1)).is_err());
    assert_eq!(reader.seek(SeekFrom::End(0)).unwrap(), 100);
    reader.rewind().unwrap();
    reader.bytes = MAX_READ_BYTES;
    assert!(reader.read(&mut [0]).is_err());
    assert!(matches!(reader.stopped.get(), Some(Stop::Limit)));
    let mut reader = BoundedReader::new(Cursor::new(vec![0; 1]), 1, &cancelled);
    reader.operations = MAX_OPERATIONS;
    assert!(reader.read(&mut [0]).is_err());
    let mut reader = BoundedReader::new(Cursor::new(vec![0; 1]), 1, &cancelled);
    reader.deadline = Instant::now() - Duration::from_millis(1);
    assert!(reader.read(&mut [0]).is_err());
    assert!(matches!(reader.stopped.get(), Some(Stop::Timeout)));
    let mut reader = BoundedReader::new(Cursor::new(vec![0; 1]), 1, &cancelled);
    cancelled.store(true, Ordering::Relaxed);
    assert!(reader.read(&mut [0]).is_err());
    assert!(matches!(reader.stopped.get(), Some(Stop::Cancelled)));
}

#[test]
fn unrecognized_content_is_not_promoted_by_a_filename_or_tag_claim() {
    let mut reader = Cursor::new(b"not audio, even if someone calls this FLAC".to_vec());
    assert!(parse_stream(&mut reader, ParseOptions::new())
        .unwrap()
        .is_none());
    let cancelled = AtomicBool::new(true);
    assert_eq!(
        probe(Path::new("never-opened.flac"), &cancelled)
            .unwrap_err()
            .code,
        "cancelled"
    );
}
