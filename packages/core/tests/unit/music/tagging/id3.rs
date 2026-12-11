use super::*;
use lofty::id3::v2::{TextInformationFrame, TimestampFrame, UniqueFileIdentifierFrame};

fn frame(id: &[u8; 4], flags: [u8; 2], payload: &[u8]) -> Vec<u8> {
    let mut bytes = id.to_vec();
    bytes.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    bytes.extend_from_slice(&flags);
    bytes.extend_from_slice(payload);
    bytes
}
fn fixture(frames: &[Vec<u8>]) -> Vec<u8> {
    let mut body = frames.concat();
    body.extend_from_slice(&[0; 16]);
    let size = body.len() as u32;
    let mut bytes = b"ID3\x03\0\0".to_vec();
    bytes.extend_from_slice(&[
        ((size >> 21) & 0x7f) as u8,
        ((size >> 14) & 0x7f) as u8,
        ((size >> 7) & 0x7f) as u8,
        (size & 0x7f) as u8,
    ]);
    bytes.extend(body);
    // Includes encoded audio, Xing/LAME-like bytes and trailing legacy tags.
    bytes.extend_from_slice(b"\xff\xfb\x90\0audio\0Xing\0LAME\xff\0TAGold legacy tagAPETAGEX");
    bytes
}
fn change(field: &str, after: &[&str]) -> MusicTagChange {
    MusicTagChange {
        field: field.into(),
        before: Vec::new(),
        after: after.iter().map(|value| (*value).to_owned()).collect(),
    }
}
fn title_tag() -> Id3v2Tag {
    let mut tag = Id3v2Tag::new();
    tag.insert(Frame::Text(TextInformationFrame::new(
        FrameId::Valid(Cow::Borrowed("TIT2")),
        TextEncoding::UTF8,
        "新标题",
    )));
    tag
}

#[test]
fn title_edit_preserves_opaque_private_readonly_dates_and_complete_audio_tail() {
    let untouched = vec![
        frame(b"PRIV", [0x20, 0], b"vendor\0opaque\xff\0\x80"),
        frame(b"XABC", [0xc0, 0], b"unknown\xffbinary"),
        frame(
            b"IPLS",
            [0, 0],
            b"\0producer\0Producer Name\0violin\0Player\0",
        ),
        frame(b"TYER", [0, 0], b"\x002001"),
        frame(b"TDAT", [0, 0], b"\x000807"),
        frame(b"TIME", [0, 0], b"\x001234"),
        frame(b"TXXX", [0, 0], b"\0MY_CUSTOM_FIELD\0keep me\0"),
    ];
    let mut original_frames = vec![frame(b"TIT2", [0, 0], b"\0old title")];
    original_frames.extend(untouched.iter().cloned());
    let original = fixture(&original_frames);
    let output = rewrite_v23(
        &original,
        &title_tag(),
        &[change("title", &["新标题"])],
        false,
    )
    .unwrap();
    let parsed = parse(&output).unwrap();
    assert_eq!(parsed.tail, parse(&original).unwrap().tail);
    for original in untouched {
        assert!(parsed.frames.iter().any(|frame| frame.bytes == original));
    }
    assert_eq!(
        parsed
            .frames
            .iter()
            .filter(|frame| frame.id == b"TIT2")
            .count(),
        1
    );
    let title = parsed
        .frames
        .iter()
        .find(|frame| frame.id == b"TIT2")
        .unwrap();
    assert_eq!(strings(title.payload).unwrap(), ["新标题"]);
    assert_eq!(output[3], 3);
}

#[test]
fn no_change_preserves_entire_v23_file_byte_for_byte() {
    let bytes = fixture(&[frame(b"PRIV", [0x20, 0], b"owner\0\xff\x80")]);
    assert_eq!(
        rewrite_v23(&bytes, &Id3v2Tag::new(), &[], false).unwrap(),
        bytes
    );
}

#[test]
fn readonly_frame_cannot_be_replaced() {
    let bytes = fixture(&[frame(b"TIT2", [0x20, 0], b"\0read only")]);
    assert_eq!(
        rewrite_v23(&bytes, &title_tag(), &[change("title", &["new"])], false)
            .unwrap_err()
            .code,
        "music_tagging_legacy"
    );
}

#[test]
fn unsupported_headers_format_flags_and_truncated_frames_fail_closed() {
    for flags in [0x80, 0x40, 0x20, 1] {
        let mut bytes = fixture(&[]);
        bytes[5] = flags;
        assert_eq!(
            validate_v23(&bytes).unwrap_err().code,
            "music_tagging_legacy"
        );
    }
    for flags in [0x80, 0x40, 0x20, 1] {
        let bytes = fixture(&[frame(b"PRIV", [0, flags], b"owner\0data")]);
        assert_eq!(
            validate_v23(&bytes).unwrap_err().code,
            "music_tagging_legacy"
        );
    }
    let mut bytes = fixture(&[frame(b"TIT2", [0, 0], b"\0old")]);
    bytes[14..18].copy_from_slice(&u32::MAX.to_be_bytes());
    assert_eq!(
        validate_v23(&bytes).unwrap_err().code,
        "music_tagging_format"
    );
    assert!(!validate_v23(b"plain MPEG").unwrap());
}

#[test]
fn dates_retain_full_precision_with_compatible_standard_frames() {
    let original = fixture(&[
        frame(b"TYER", [0, 0], b"\x001999"),
        frame(b"TDAT", [0, 0], b"\x000102"),
        frame(b"TIME", [0, 0], b"\x000102"),
        frame(b"TORY", [0, 0], b"\x001980"),
    ]);
    let mut edited = Id3v2Tag::new();
    for (id, date) in [("TDRC", "2001-07-08T12:34:56"), ("TDOR", "1981-03-04")] {
        edited.insert(Frame::Timestamp(TimestampFrame::new(
            FrameId::Valid(Cow::Borrowed(id)),
            TextEncoding::UTF8,
            date.parse().unwrap(),
        )));
    }
    let output = rewrite_v23(
        &original,
        &edited,
        &[
            change("date", &["2001-07-08T12:34:56"]),
            change("original_date", &["1981-03-04"]),
        ],
        false,
    )
    .unwrap();
    let parsed = parse(&output).unwrap();
    for (id, value) in [
        (b"TYER", "2001"),
        (b"TDAT", "0807"),
        (b"TIME", "1234"),
        (b"TORY", "1981"),
    ] {
        let frames: Vec<_> = parsed
            .frames
            .iter()
            .filter(|frame| frame.id == id)
            .collect();
        assert_eq!(frames.len(), 1);
        assert_eq!(strings(frames[0].payload).unwrap(), [value]);
    }
    let custom: Vec<_> = parsed
        .frames
        .iter()
        .filter(|frame| frame.id == b"TXXX")
        .map(|frame| strings(frame.payload).unwrap())
        .collect();
    assert!(custom.contains(&vec!["DATE".into(), "2001-07-08T12:34:56".into()]));
    assert!(custom.contains(&vec!["ORIGINALDATE".into(), "1981-03-04".into()]));
    assert_eq!(parsed.tail, parse(&original).unwrap().tail);
}

#[test]
fn performer_edit_keeps_producer_engineer_and_unknown_roles() {
    let original = fixture(&[frame(b"IPLS", [0, 0], b"\0producer\0Producer\0engineer\0Engineer\0unknown role\0Unknown\0violin\0Old Player\0performer\0Old Generic\0")]);
    let mut edited = Id3v2Tag::new();
    edited.insert(Frame::KeyValue(KeyValueFrame::new(
        FrameId::Valid(Cow::Borrowed("TMCL")),
        TextEncoding::UTF8,
        vec![(Cow::Borrowed("violin"), Cow::Borrowed("New Player"))],
    )));
    let output = rewrite_v23(
        &original,
        &edited,
        &[change("performers", &["New Player (violin)"])],
        false,
    )
    .unwrap();
    let parsed = parse(&output).unwrap();
    let people: Vec<_> = parsed
        .frames
        .iter()
        .filter(|frame| frame.id == b"IPLS")
        .collect();
    assert_eq!(people.len(), 1);
    assert_eq!(
        strings(people[0].payload).unwrap(),
        [
            "producer",
            "Producer",
            "engineer",
            "Engineer",
            "unknown role",
            "Unknown",
            "violin",
            "New Player"
        ]
    );
    assert!(parsed
        .frames
        .iter()
        .filter(|frame| frame.id == b"TXXX")
        .any(|frame| strings(frame.payload).unwrap() == ["PERFORMER", "New Player (violin)"]));
    assert_eq!(parsed.tail, parse(&original).unwrap().tail);
}

#[test]
fn composer_edit_prunes_only_its_legacy_alias_and_keeps_other_credits() {
    let original = fixture(&[frame(
        b"IPLS",
        [0, 0],
        b"\0composer\0Old Composer\0producer\0Producer\0unknown role\0Unknown\0",
    )]);
    let mut edited = Id3v2Tag::new();
    edited.insert(Frame::Text(TextInformationFrame::new(
        FrameId::Valid(Cow::Borrowed("TCOM")),
        TextEncoding::UTF8,
        "New Composer",
    )));
    let output = rewrite_v23(
        &original,
        &edited,
        &[change("composers", &["New Composer"])],
        false,
    )
    .unwrap();
    let parsed = parse(&output).unwrap();
    let people = parsed
        .frames
        .iter()
        .find(|frame| frame.id == b"IPLS")
        .unwrap();
    assert_eq!(
        strings(people.payload).unwrap(),
        ["producer", "Producer", "unknown role", "Unknown"]
    );
    let composer = parsed
        .frames
        .iter()
        .find(|frame| frame.id == b"TCOM")
        .unwrap();
    assert_eq!(strings(composer.payload).unwrap(), ["New Composer"]);
}

#[test]
fn musicbrainz_updates_preserve_other_ufid_owners_and_custom_fields() {
    let other_ufid = frame(b"UFID", [0x20, 0], b"other.example\0\xffopaque id");
    let other_custom = frame(b"TXXX", [0x20, 0], b"\0MY_FIELD\0keep me");
    let original = fixture(&[
        frame(b"UFID", [0, 0], b"http://musicbrainz.org\0old recording"),
        frame(b"TXXX", [0, 0], b"\0MusicBrainz Album Id\0old release"),
        other_ufid.clone(),
        other_custom.clone(),
    ]);
    let mut edited = Id3v2Tag::new();
    edited.insert(Frame::UniqueFileIdentifier(UniqueFileIdentifierFrame::new(
        "http://musicbrainz.org",
        b"new recording".to_vec(),
    )));
    edited.insert_user_text("MusicBrainz Album Id".into(), "new release".into());
    let output = rewrite_v23(
        &original,
        &edited,
        &[
            change("musicbrainz_recording_id", &["new recording"]),
            change("musicbrainz_release_id", &["new release"]),
        ],
        false,
    )
    .unwrap();
    let parsed = parse(&output).unwrap();
    assert!(parsed.frames.iter().any(|frame| frame.bytes == other_ufid));
    assert!(parsed
        .frames
        .iter()
        .any(|frame| frame.bytes == other_custom));
    assert!(parsed
        .frames
        .iter()
        .any(|frame| frame.id == b"UFID"
            && frame.payload == b"http://musicbrainz.org\0new recording"));
    assert_eq!(parsed.tail, parse(&original).unwrap().tail);
}
