//! ID3v2.3 edits splice only owned frames. Unrelated bytes never pass through a
//! version converter (which would discard private or newer extension frames).
use super::{failure, MusicTagChange};
use crate::Result;
use lofty::{
    config::WriteOptions,
    id3::v2::{Frame, FrameId, Id3v2Tag, KeyValueFrame},
    tag::TagExt,
    TextEncoding,
};
use std::borrow::Cow;

struct RawFrame<'a> {
    id: &'a [u8],
    bytes: &'a [u8],
    payload: &'a [u8],
    readonly: bool,
}
struct RawTag<'a> {
    frames: Vec<RawFrame<'a>>,
    padding: &'a [u8],
    tail: &'a [u8],
}
fn legacy<T>() -> Result<T> {
    Err(failure("music_tagging_legacy"))
}
fn malformed<T>() -> Result<T> {
    Err(failure("music_tagging_format"))
}
fn parse(bytes: &[u8]) -> Result<RawTag<'_>> {
    if bytes.len() < 10 || &bytes[..3] != b"ID3" || bytes[3] != 3 {
        return malformed();
    }
    // Extended headers, tag unsynchronisation, experimental flags, and unknown
    // revision semantics must be supported explicitly before they are edited.
    if bytes[4] != 0 || bytes[5] != 0 || bytes[6..10].iter().any(|b| b & 0x80 != 0) {
        return legacy();
    }
    let size = bytes[6..10]
        .iter()
        .fold(0usize, |size, byte| (size << 7) | usize::from(*byte));
    let end = 10 + size;
    if end > bytes.len() {
        return malformed();
    }
    let mut position = 10;
    let mut frames = Vec::new();
    while position < end && bytes[position] != 0 {
        if frames.len() >= 100_000 || end - position < 10 {
            return malformed();
        }
        let header = &bytes[position..position + 10];
        if !header[..4]
            .iter()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
        {
            return malformed();
        }
        // Status flags are retained verbatim on untouched frames. Format flags
        // require decompression/decryption/grouping handling and are rejected.
        if header[8] & !0xe0 != 0 || header[9] != 0 {
            return legacy();
        }
        let length = u32::from_be_bytes(header[4..8].try_into().unwrap()) as usize;
        if length == 0 || length > end - position - 10 {
            return malformed();
        }
        let next = position + 10 + length;
        frames.push(RawFrame {
            id: &header[..4],
            bytes: &bytes[position..next],
            payload: &bytes[position + 10..next],
            readonly: header[8] & 0x20 != 0,
        });
        position = next;
    }
    if bytes[position..end].iter().any(|byte| *byte != 0) {
        return malformed();
    }
    Ok(RawTag {
        frames,
        padding: &bytes[position..end],
        tail: &bytes[end..],
    })
}

pub(super) fn validate_v23(bytes: &[u8]) -> Result<bool> {
    if bytes.get(..3) != Some(b"ID3") || bytes.get(3) != Some(&3) {
        return Ok(false);
    }
    parse(bytes)?;
    Ok(true)
}

fn native_match(frame: &Frame<'_>, field: &str) -> bool {
    match field {
        "title" => frame.id_str() == "TIT2",
        "artists" => frame.id_str() == "TPE1",
        "album" => frame.id_str() == "TALB",
        "album_artists" => frame.id_str() == "TPE2",
        "date" => frame.id_str() == "TDRC",
        "original_date" => frame.id_str() == "TDOR",
        "track_number" | "track_total" => frame.id_str() == "TRCK",
        "disc_number" | "disc_total" => frame.id_str() == "TPOS",
        "isrcs" => frame.id_str() == "TSRC",
        "composers" => frame.id_str() == "TCOM",
        "conductors" => frame.id_str() == "TPE3",
        "performers" => frame.id_str() == "TMCL",
        "musicbrainz_recording_id" => {
            matches!(frame, Frame::UniqueFileIdentifier(value) if value.owner == "http://musicbrainz.org")
        }
        _ => {
            matches!(frame, Frame::UserText(value) if custom(field).iter().any(|description| value.description.eq_ignore_ascii_case(description)))
        }
    }
}
fn custom(field: &str) -> &'static [&'static str] {
    match field {
        "musicbrainz_release_id" => &["MusicBrainz Album Id"],
        "musicbrainz_release_group_id" => &["MusicBrainz Release Group Id"],
        "musicbrainz_release_track_id" => &["MusicBrainz Release Track Id"],
        "orchestras" => &["ORCHESTRA", "ENSEMBLE"],
        _ => &[],
    }
}

// Return strings with their terminal separator removed, preserving empty
// interior values. v2.3 permits Latin-1 and BOM-marked UTF-16 only.
fn strings(payload: &[u8]) -> Result<Vec<String>> {
    let Some((&encoding, bytes)) = payload.split_first() else {
        return malformed();
    };
    let text = match encoding {
        0 => bytes
            .iter()
            .map(|byte| char::from(*byte))
            .collect::<String>(),
        1 => {
            if bytes.len() < 2 || bytes.len() % 2 != 0 {
                return malformed();
            }
            let little = match &bytes[..2] {
                [0xff, 0xfe] => true,
                [0xfe, 0xff] => false,
                _ => return malformed(),
            };
            let words: Vec<_> = bytes[2..]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| {
                    if little {
                        u16::from_le_bytes([pair[0], pair[1]])
                    } else {
                        u16::from_be_bytes([pair[0], pair[1]])
                    }
                })
                .collect();
            String::from_utf16(&words).map_err(|_| failure("music_tagging_format"))?
        }
        _ => return legacy(),
    };
    // A repeated BOM at a string boundary is an encoding marker, not a role.
    let mut result: Vec<_> = text
        .split('\0')
        .map(|value| value.strip_prefix('\u{feff}').unwrap_or(value).to_owned())
        .collect();
    if result.last().is_some_and(String::is_empty) {
        result.pop();
    }
    Ok(result)
}
fn raw_match(frame: &RawFrame<'_>, field: &str) -> Result<bool> {
    if frame.id == b"TXXX" && matches!(field, "date" | "original_date" | "performers") {
        let aliases: &[&str] = match field {
            "date" => &["DATE", "YEAR"],
            "original_date" => &["ORIGINALDATE", "ORIGINALYEAR"],
            _ => &["PERFORMER"],
        };
        if strings(frame.payload)?.first().is_some_and(|description| {
            aliases
                .iter()
                .any(|alias| description.eq_ignore_ascii_case(alias))
        }) {
            return Ok(true);
        }
    }
    let simple = match field {
        "title" => Some(b"TIT2".as_slice()),
        "artists" => Some(b"TPE1".as_slice()),
        "album" => Some(b"TALB".as_slice()),
        "album_artists" => Some(b"TPE2".as_slice()),
        "date" => return Ok(matches!(frame.id, b"TYER" | b"TDAT" | b"TIME" | b"TDRC")),
        "original_date" => return Ok(matches!(frame.id, b"TORY" | b"TDOR")),
        "track_number" | "track_total" => Some(b"TRCK".as_slice()),
        "disc_number" | "disc_total" => Some(b"TPOS".as_slice()),
        "isrcs" => Some(b"TSRC".as_slice()),
        "composers" => Some(b"TCOM".as_slice()),
        "conductors" => Some(b"TPE3".as_slice()),
        "performers" => Some(b"TMCL".as_slice()),
        "musicbrainz_recording_id" => {
            return Ok(frame.id == b"UFID"
                && frame.payload.split(|byte| *byte == 0).next()
                    == Some(b"http://musicbrainz.org"));
        }
        _ => None,
    };
    if let Some(id) = simple {
        return Ok(frame.id == id);
    }
    if frame.id != b"TXXX" || custom(field).is_empty() {
        return Ok(false);
    }
    Ok(strings(frame.payload)?.first().is_some_and(|description| {
        custom(field)
            .iter()
            .any(|value| description.eq_ignore_ascii_case(value))
    }))
}

/// Splice a plain v2.3 tag, retaining unrelated raw frame blobs and the complete
/// MPEG/legacy-tag tail. `edited` supplies only the requested replacement frames.
pub(super) fn rewrite_v23(
    original: &[u8],
    edited: &Id3v2Tag,
    changes: &[MusicTagChange],
    cover: bool,
) -> Result<Vec<u8>> {
    let raw = parse(original)?;
    if changes.iter().any(|change| {
        change.after.is_empty()
            || !edited
                .into_iter()
                .any(|frame| native_match(frame, &change.field))
    }) {
        return Err(failure("music_tagging_metadata"));
    }
    let mut requested = Id3v2Tag::new();
    for frame in edited {
        if (cover && matches!(frame, Frame::Picture(_)))
            || changes
                .iter()
                .any(|change| native_match(frame, &change.field))
        {
            let mut frame = frame.clone();
            // Lofty downgrades UTF-8 APIC to UTF-16 for v2.3, but emits one
            // terminator byte for a missing description. Latin-1 is exact for
            // an empty descriptor and leaves the image bytes unchanged.
            if let Frame::Picture(picture) = &mut frame {
                if picture.picture.description().is_none() {
                    picture.encoding = TextEncoding::Latin1;
                }
            }
            requested.insert(frame);
        }
    }
    // v2.3's standard date/people frames cannot represent every precision or
    // distinguish performance roles. Explicit text mirrors retain the reviewed
    // values while standard TYER/TDAT/TIME/TORY/IPLS remain player compatible.
    for change in changes {
        let description = match change.field.as_str() {
            "date" => "DATE",
            "original_date" => "ORIGINALDATE",
            "performers" => "PERFORMER",
            _ => continue,
        };
        requested.insert_user_text(description.into(), change.after.join("\0"));
    }
    let performer_change = changes.iter().any(|change| change.field == "performers");
    let people_change = changes.iter().any(|change| {
        matches!(
            change.field.as_str(),
            "performers" | "composers" | "conductors" | "orchestras"
        )
    });
    let new_performers: Vec<_> = (&requested)
        .into_iter()
        .filter_map(|frame| match frame {
            Frame::KeyValue(value) if value.id().as_str() == "TMCL" => {
                Some(value.key_value_pairs.iter())
            }
            _ => None,
        })
        .flatten()
        .cloned()
        .collect();
    let mut people = Vec::new();
    let mut original_people = false;
    let mut kept = Vec::new();
    for frame in &raw.frames {
        let mut touched = cover && frame.id == b"APIC";
        for change in changes {
            touched |= raw_match(frame, &change.field)?;
        }
        if frame.id == b"IPLS" && people_change {
            let pairs = strings(frame.payload)?;
            if pairs.len() % 2 != 0 {
                return malformed();
            }
            let mut untouched = Vec::new();
            for pair in pairs.as_chunks::<2>().0 {
                // Keep producer/engineer and unknown role pairs. Only roles
                // explicitly selected by this change belong to the edit.
                let performer_role = performer_change
                    && (pair[0].eq_ignore_ascii_case("performer")
                        || new_performers
                            .iter()
                            .any(|(role, _)| pair[0].eq_ignore_ascii_case(role)));
                let other_changed_role = changes.iter().any(|change| match change.field.as_str() {
                    "composers" => pair[0].eq_ignore_ascii_case("composer"),
                    "conductors" => pair[0].eq_ignore_ascii_case("conductor"),
                    "orchestras" => {
                        pair[0].eq_ignore_ascii_case("orchestra")
                            || pair[0].eq_ignore_ascii_case("ensemble")
                    }
                    _ => false,
                });
                if !performer_role && !other_changed_role {
                    untouched.push((Cow::Owned(pair[0].clone()), Cow::Owned(pair[1].clone())));
                }
            }
            if frame.readonly {
                return legacy();
            }
            people.extend(untouched);
            original_people = true;
            touched = true;
        }
        if touched {
            if frame.readonly {
                return legacy();
            }
        } else {
            kept.extend_from_slice(frame.bytes);
        }
    }
    if original_people {
        people.extend(new_performers);
        requested.retain(|frame| frame.id_str() != "TMCL");
        if !people.is_empty() {
            requested.insert(Frame::KeyValue(KeyValueFrame::new(
                FrameId::Valid(Cow::Borrowed("TIPL")),
                TextEncoding::UTF16,
                people,
            )));
        }
    }
    let mut encoded = Vec::new();
    requested
        .dump_to(
            &mut encoded,
            WriteOptions::new()
                .use_id3v23(true)
                .preferred_padding(0)
                .lossy_text_encoding(false),
        )
        .map_err(|_| failure("music_tagging_metadata"))?;
    if !encoded.is_empty() {
        let replacements = parse(&encoded)?;
        for frame in replacements.frames {
            kept.extend_from_slice(frame.bytes);
        }
    }
    kept.extend_from_slice(raw.padding);
    if kept.len() > 0x0fff_ffff {
        return legacy();
    }
    let size = kept.len() as u32;
    let mut output = b"ID3\x03\0\0".to_vec();
    output.extend_from_slice(&[
        ((size >> 21) & 0x7f) as u8,
        ((size >> 14) & 0x7f) as u8,
        ((size >> 7) & 0x7f) as u8,
        (size & 0x7f) as u8,
    ]);
    output.extend(kept);
    output.extend_from_slice(raw.tail);
    Ok(output)
}

#[cfg(test)]
#[path = "../../../tests/unit/music/tagging/id3.rs"]
mod tests;
