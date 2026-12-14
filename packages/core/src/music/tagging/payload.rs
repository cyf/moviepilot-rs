//! Encoded payload and non-tag container proof, independent of Lofty properties.
use super::{failure, io::CheckedFile};
use crate::Result;
use sha2::{Digest, Sha256};
use std::{fs::File, io::Read, path::Path, sync::atomic::AtomicBool};

fn invalid<T>() -> Result<T> {
    Err(failure("music_tagging_format"))
}
fn u32be(bytes: &[u8]) -> Result<u32> {
    Ok(u32::from_be_bytes(
        bytes
            .try_into()
            .map_err(|_| failure("music_tagging_format"))?,
    ))
}
fn u64be(bytes: &[u8]) -> Result<u64> {
    Ok(u64::from_be_bytes(
        bytes
            .try_into()
            .map_err(|_| failure("music_tagging_format"))?,
    ))
}

#[derive(Clone, Copy)]
struct Atom<'a> {
    kind: &'a [u8],
    payload: &'a [u8],
    start: usize,
}
fn atoms(bytes: &[u8], base: usize) -> Result<Vec<Atom<'_>>> {
    let mut position = 0;
    let mut found = Vec::new();
    while position < bytes.len() {
        if found.len() >= 100_000 || bytes.len() - position < 8 {
            return invalid();
        }
        let size = u32be(&bytes[position..position + 4])? as usize;
        let header = if size == 1 { 16 } else { 8 };
        let size = if size == 1 {
            usize::try_from(u64be(
                bytes
                    .get(position + 8..position + 16)
                    .ok_or_else(|| failure("music_tagging_format"))?,
            )?)
            .map_err(|_| failure("music_tagging_format"))?
        } else if size == 0 {
            bytes.len() - position
        } else {
            size
        };
        if size < header || size > bytes.len() - position {
            return invalid();
        }
        found.push(Atom {
            kind: &bytes[position + 4..position + 8],
            payload: &bytes[position + header..position + size],
            start: base + position + header,
        });
        position += size;
    }
    Ok(found)
}

pub(super) fn signature(path: &Path, flag: &AtomicBool) -> Result<String> {
    let mut reader = CheckedFile::new(File::open(path)?, flag)?;
    let mut bytes = Vec::new();
    reader.read_to_end(&mut bytes)?;
    reader.check()?;
    let mut hash = Sha256::new();
    if bytes.starts_with(b"fLaC") {
        let mut position = 4;
        loop {
            let header = bytes
                .get(position..position + 4)
                .ok_or_else(|| failure("music_tagging_format"))?;
            let kind = header[0] & 0x7f;
            let length = (usize::from(header[1]) << 16)
                | (usize::from(header[2]) << 8)
                | usize::from(header[3]);
            let block = bytes
                .get(position + 4..position + 4 + length)
                .ok_or_else(|| failure("music_tagging_format"))?;
            if kind == 4 {
                validate_vorbis(block, false, false)?;
            }
            if !matches!(kind, 1 | 4 | 6) {
                hash.update([kind]);
                hash.update(block);
            }
            position += 4 + length;
            if header[0] & 0x80 != 0 {
                break;
            }
        }
        if position >= bytes.len() {
            return invalid();
        }
        hash.update(&bytes[position..]);
    } else if bytes.get(4..8) == Some(b"ftyp") {
        let top = atoms(&bytes, 0)?;
        let media: Vec<_> = top
            .iter()
            .filter(|a| a.kind == b"mdat")
            .map(|a| (a.start, a.payload.len()))
            .collect();
        if media.is_empty() {
            return invalid();
        }
        for atom in top {
            match atom.kind {
                b"moov" => mp4_children(atom.payload, atom.start, &media, &mut hash, 0)?,
                b"free" | b"skip" | b"wide" => {}
                _ => {
                    hash.update(atom.kind);
                    hash.update(atom.payload);
                }
            }
        }
    } else if bytes.starts_with(b"OggS") {
        ogg_signature(&bytes, &mut hash)?;
    } else if bytes.starts_with(b"RIFF") || bytes.starts_with(b"FORM") {
        iff_signature(&bytes, &mut hash)?;
    } else if bytes.starts_with(b"MAC ") {
        ape_signature(&bytes, &mut hash)?;
    } else if bytes.starts_with(b"DSD ") || bytes.starts_with(b"FRM8") {
        super::dsd::signature(&bytes, &mut hash)?;
    } else {
        let mut position = 0;
        if bytes.starts_with(b"ID3") {
            if super::id3::validate_v23(&bytes)? {
                let size = bytes[6..10]
                    .iter()
                    .fold(0usize, |n, b| (n << 7) | usize::from(*b));
                hash.update(&bytes[size + 10..]);
                return Ok(hex::encode(hash.finalize()));
            }
            if bytes.len() < 10
                || bytes[3] != 4
                || bytes[5] != 0
                || bytes[6..10].iter().any(|b| b & 0x80 != 0)
            {
                return Err(failure("music_tagging_legacy"));
            }
            let size = bytes[6..10]
                .iter()
                .fold(0usize, |n, b| (n << 7) | usize::from(*b));
            position = size + 10;
            if position > bytes.len() {
                return invalid();
            }
            let mut frame = 10;
            while frame < position && bytes[frame] != 0 {
                let header = bytes
                    .get(frame..frame + 10)
                    .filter(|_| frame + 10 <= position)
                    .ok_or_else(|| failure("music_tagging_format"))?;
                if header[4..8].iter().any(|b| b & 0x80 != 0) || header[8] != 0 || header[9] != 0 {
                    return Err(failure("music_tagging_legacy"));
                }
                let size = header[4..8]
                    .iter()
                    .fold(0usize, |n, b| (n << 7) | usize::from(*b));
                if size == 0 || frame + 10 + size > position {
                    return invalid();
                }
                frame += 10 + size;
            }
            if bytes[frame..position].iter().any(|b| *b != 0) {
                return invalid();
            }
        }
        if bytes.get(position) != Some(&0xff)
            || bytes.get(position + 1).is_none_or(|b| b & 0xe0 != 0xe0)
        {
            return invalid();
        }
        // Includes Xing/LAME/gapless bytes and untouched trailing ID3v1/APEv2.
        hash.update(&bytes[position..]);
    }
    Ok(hex::encode(hash.finalize()))
}

fn ape_signature(bytes: &[u8], hash: &mut Sha256) -> Result<()> {
    let end = bytes.len();
    let tag_end = if end >= 128 && bytes.get(end - 128..end - 125) == Some(b"TAG") {
        end - 128
    } else {
        end
    };
    let mut audio_end = tag_end;
    if let Some(footer) = tag_end
        .checked_sub(32)
        .and_then(|offset| bytes.get(offset..tag_end))
        .filter(|footer| footer.starts_with(b"APETAGEX"))
    {
        let size =
            |field: &[u8]| u32::from_le_bytes(field.try_into().expect("four-byte APE tag field"));
        let length = size(&footer[12..16]) as usize;
        let flags = size(&footer[20..24]);
        if size(&footer[8..12]) != 2000 || length < 32 || flags & 0x6000_0000 != 0 {
            return invalid();
        }
        audio_end = tag_end
            .checked_sub(length)
            .ok_or_else(|| failure("music_tagging_format"))?;
        if flags & 0x8000_0000 != 0 {
            audio_end = audio_end
                .checked_sub(32)
                .ok_or_else(|| failure("music_tagging_format"))?;
            let header = &bytes[audio_end..audio_end + 32];
            if !header.starts_with(b"APETAGEX")
                || header[8..20] != footer[8..20]
                || size(&header[20..24]) & 0x2000_0000 == 0
            {
                return invalid();
            }
        }
    }
    if audio_end < 32 {
        return invalid();
    }
    hash.update(&bytes[..audio_end]);
    hash.update(&bytes[tag_end..]);
    Ok(())
}

fn iff_signature(bytes: &[u8], hash: &mut Sha256) -> Result<()> {
    let Some(header) = bytes.get(..12) else {
        return invalid();
    };
    let little_endian = &header[..4] == b"RIFF";
    if (little_endian && &header[8..] != b"WAVE")
        || (!little_endian && !matches!(&header[8..], b"AIFF" | b"AIFC"))
    {
        return invalid();
    }
    let size = |field: &[u8]| {
        let field: [u8; 4] = field.try_into().expect("four-byte chunk size");
        if little_endian {
            u32::from_le_bytes(field)
        } else {
            u32::from_be_bytes(field)
        }
    };
    if u64::from(size(&header[4..8])) + 8 != bytes.len() as u64 {
        return invalid();
    }
    hash.update(&header[..4]);
    hash.update(&header[8..]);
    let mut offset = 12;
    let mut metadata = false;
    let mut audio = false;
    let mut format = false;
    while offset < bytes.len() {
        let chunk = bytes
            .get(offset..offset + 8)
            .ok_or_else(|| failure("music_tagging_format"))?;
        let kind = &chunk[..4];
        let length = size(&chunk[4..]) as usize;
        let end = (offset + 8)
            .checked_add(length)
            .ok_or_else(|| failure("music_tagging_format"))?;
        let padded = end
            .checked_add(length % 2)
            .filter(|end| *end <= bytes.len())
            .ok_or_else(|| failure("music_tagging_format"))?;
        if matches!(kind, b"ID3 " | b"id3 ") {
            let tag = &bytes[offset + 8..end];
            if metadata || !tag.starts_with(b"ID3\x04\x00") || tag.len() < 10 {
                return invalid();
            }
            metadata = true;
        } else {
            audio |= if little_endian {
                kind == b"data"
            } else {
                kind == b"SSND"
            } && length > 0;
            format |= if little_endian {
                kind == b"fmt "
            } else {
                kind == b"COMM"
            } && length > 0;
            hash.update(&bytes[offset..padded]);
        }
        offset = padded;
    }
    if !audio || !format {
        return invalid();
    }
    Ok(())
}

fn mp4_children(
    bytes: &[u8],
    base: usize,
    media: &[(usize, usize)],
    hash: &mut Sha256,
    depth: usize,
) -> Result<()> {
    if depth > 12 {
        return invalid();
    }
    for atom in atoms(bytes, base)? {
        match atom.kind {
            b"udta" => validate_metadata(atom.payload, atom.start, depth + 1, hash)?,
            b"meta" => validate_metadata(
                atom.payload
                    .get(4..)
                    .ok_or_else(|| failure("music_tagging_format"))?,
                atom.start + 4,
                depth + 1,
                hash,
            )?,
            b"free" | b"skip" => {}
            b"trak" | b"mdia" | b"minf" | b"stbl" | b"edts" | b"dinf" => {
                hash.update(atom.kind);
                mp4_children(atom.payload, atom.start, media, hash, depth + 1)?;
            }
            b"stco" | b"co64" => {
                let count = u32be(
                    atom.payload
                        .get(4..8)
                        .ok_or_else(|| failure("music_tagging_format"))?,
                )? as usize;
                let width = if atom.kind == b"stco" { 4 } else { 8 };
                if count > 100_000 || atom.payload.len() != 8 + count * width {
                    return invalid();
                }
                hash.update(b"chunk-offsets");
                hash.update(&atom.payload[..8]);
                for item in atom.payload[8..].chunks_exact(width) {
                    let offset = if width == 4 {
                        u64::from(u32be(item)?)
                    } else {
                        u64be(item)?
                    };
                    let (index, (start, _)) = media
                        .iter()
                        .enumerate()
                        .find(|(_, (start, length))| {
                            offset >= *start as u64 && offset < (*start + *length) as u64
                        })
                        .ok_or_else(|| failure("music_tagging_format"))?;
                    hash.update((index as u64).to_be_bytes());
                    hash.update((offset - *start as u64).to_be_bytes());
                }
            }
            _ => {
                hash.update(atom.kind);
                hash.update(atom.payload);
            }
        }
    }
    Ok(())
}

fn validate_metadata(bytes: &[u8], base: usize, depth: usize, hash: &mut Sha256) -> Result<()> {
    if depth > 12 {
        return invalid();
    }
    for atom in atoms(bytes, base)? {
        match atom.kind {
            b"meta" => validate_metadata(
                atom.payload
                    .get(4..)
                    .ok_or_else(|| failure("music_tagging_format"))?,
                atom.start + 4,
                depth + 1,
                hash,
            )?,
            b"ilst" => {
                for item in atoms(atom.payload, atom.start)? {
                    for child in atoms(item.payload, item.start)? {
                        if child.kind == b"data" && child.payload.get(4..8) != Some(&[0, 0, 0, 0]) {
                            return Err(failure("music_tagging_legacy"));
                        }
                    }
                }
            }
            b"free" | b"skip" => {}
            _ => {
                hash.update(atom.kind);
                hash.update((atom.payload.len() as u64).to_be_bytes());
                hash.update(atom.payload);
            }
        }
    }
    Ok(())
}

fn ogg_signature(bytes: &[u8], hash: &mut Sha256) -> Result<()> {
    let mut offset = 0usize;
    let mut packet = Vec::new();
    let mut packet_index = 0u32;
    let mut codec = None;
    while offset < bytes.len() {
        let header = offsets(bytes, offset, 27)?;
        if &header[..4] != b"OggS" || header[4] != 0 {
            return invalid();
        }
        let segment_count = usize::from(header[26]);
        let table_end = offset
            .checked_add(27)
            .and_then(|start| start.checked_add(segment_count))
            .ok_or_else(|| failure("music_tagging_format"))?;
        let lacing = bytes
            .get(offset + 27..table_end)
            .ok_or_else(|| failure("music_tagging_format"))?;
        let data_length = lacing
            .iter()
            .try_fold(0usize, |total, length| {
                total.checked_add(usize::from(*length))
            })
            .ok_or_else(|| failure("music_tagging_format"))?;
        let data_end = table_end
            .checked_add(data_length)
            .filter(|end| *end <= bytes.len())
            .ok_or_else(|| failure("music_tagging_format"))?;
        let mut data = &bytes[table_end..data_end];
        for length in lacing {
            let length = usize::from(*length);
            packet.extend_from_slice(
                data.get(..length)
                    .ok_or_else(|| failure("music_tagging_format"))?,
            );
            data = &data[length..];
            if length < 255 {
                if packet_index == 0 {
                    codec = if packet.starts_with(b"\x01vorbis") {
                        Some("vorbis")
                    } else if packet.starts_with(b"OpusHead") {
                        Some("opus")
                    } else {
                        return invalid();
                    };
                } else if packet_index == 1 {
                    let comments = match codec {
                        Some("vorbis") => packet.strip_prefix(b"\x03vorbis"),
                        Some("opus") => packet.strip_prefix(b"OpusTags"),
                        _ => None,
                    }
                    .ok_or_else(|| failure("music_tagging_legacy"))?;
                    validate_vorbis(comments, true, codec == Some("vorbis"))?;
                } else {
                    hash.update(packet_index.to_be_bytes());
                    hash.update((packet.len() as u64).to_be_bytes());
                    hash.update(&packet);
                }
                packet_index = packet_index
                    .checked_add(1)
                    .ok_or_else(|| failure("music_tagging_limit"))?;
                packet.clear();
            }
        }
        offset = data_end;
    }
    if offset != bytes.len() || !packet.is_empty() || codec.is_none() {
        return invalid();
    }
    Ok(())
}

fn offsets(bytes: &[u8], start: usize, length: usize) -> Result<&[u8]> {
    bytes
        .get(start..start.saturating_add(length))
        .ok_or_else(|| failure("music_tagging_format"))
}

fn validate_vorbis(bytes: &[u8], ogg: bool, framing_bit: bool) -> Result<()> {
    fn length(bytes: &[u8], position: &mut usize) -> Result<usize> {
        let value = bytes
            .get(*position..*position + 4)
            .ok_or_else(|| failure("music_tagging_format"))?;
        *position += 4;
        Ok(u32::from_le_bytes(
            value
                .try_into()
                .map_err(|_| failure("music_tagging_format"))?,
        ) as usize)
    }
    let mut position = 0;
    let vendor = length(bytes, &mut position)?;
    std::str::from_utf8(
        bytes
            .get(position..position + vendor)
            .ok_or_else(|| failure("music_tagging_format"))?,
    )
    .map_err(|_| failure("music_tagging_legacy"))?;
    position += vendor;
    let count = length(bytes, &mut position)?;
    if count > 4096 {
        return Err(failure("music_tagging_limit"));
    }
    for _ in 0..count {
        let length = length(bytes, &mut position)?;
        let text = std::str::from_utf8(
            bytes
                .get(position..position + length)
                .ok_or_else(|| failure("music_tagging_format"))?,
        )
        .map_err(|_| failure("music_tagging_legacy"))?;
        position += length;
        let (key, _) = text
            .split_once('=')
            .ok_or_else(|| failure("music_tagging_legacy"))?;
        let picture_key = key.eq_ignore_ascii_case("METADATA_BLOCK_PICTURE");
        if key.is_empty()
            || key
                .bytes()
                .any(|b| !(0x20..=0x7d).contains(&b) || b == b'=')
            || key.eq_ignore_ascii_case("COVERART")
            || key.eq_ignore_ascii_case("COVERARTMIME")
            || picture_key && !ogg
        {
            return Err(failure("music_tagging_legacy"));
        }
    }
    if framing_bit && bytes.get(position) == Some(&1) {
        position += 1;
    }
    let trailing = &bytes[position..];
    if !trailing.is_empty() && (!ogg || trailing.iter().any(|&byte| byte != 0)) {
        return Err(failure("music_tagging_legacy"));
    }
    Ok(())
}

pub(super) fn untouched_mp4(
    path: &Path,
    changes: &[super::MusicTagChange],
    cover: bool,
    flag: &AtomicBool,
) -> Result<String> {
    let mut reader = CheckedFile::new(File::open(path)?, flag)?;
    let mut bytes = Vec::new();
    reader.read_to_end(&mut bytes)?;
    if bytes.get(4..8) != Some(b"ftyp") {
        return Ok(String::new());
    }
    fn walk(
        bytes: &[u8],
        base: usize,
        changes: &[super::MusicTagChange],
        cover: bool,
        items: &mut Vec<Vec<u8>>,
        depth: usize,
    ) -> Result<()> {
        if depth > 12 {
            return invalid();
        }
        for atom in atoms(bytes, base)? {
            match atom.kind {
                b"moov" | b"udta" => {
                    walk(atom.payload, atom.start, changes, cover, items, depth + 1)?
                }
                b"meta" => walk(
                    atom.payload
                        .get(4..)
                        .ok_or_else(|| failure("music_tagging_format"))?,
                    atom.start + 4,
                    changes,
                    cover,
                    items,
                    depth + 1,
                )?,
                b"ilst" => {
                    for item in atoms(atom.payload, atom.start)? {
                        let ident = if item.kind == b"----" {
                            let children = atoms(item.payload, item.start)?;
                            let text = |kind: &[u8]| -> Result<String> {
                                let child = children
                                    .iter()
                                    .find(|c| c.kind == kind)
                                    .ok_or_else(|| failure("music_tagging_legacy"))?;
                                if child.payload.get(..4) != Some(&[0, 0, 0, 0]) {
                                    return Err(failure("music_tagging_legacy"));
                                }
                                Ok(std::str::from_utf8(&child.payload[4..])
                                    .map_err(|_| failure("music_tagging_legacy"))?
                                    .into())
                            };
                            lofty::mp4::AtomIdent::Freeform {
                                mean: text(b"mean")?.into(),
                                name: text(b"name")?.into(),
                            }
                        } else {
                            lofty::mp4::AtomIdent::Fourcc(
                                item.kind
                                    .try_into()
                                    .map_err(|_| failure("music_tagging_format"))?,
                            )
                        };
                        if !(cover && item.kind == b"covr")
                            && !changes
                                .iter()
                                .any(|c| super::native::mp4_ident(&c.field) == ident)
                        {
                            let mut raw = item.kind.to_vec();
                            raw.extend(item.payload);
                            items.push(raw);
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
    let mut items = Vec::new();
    walk(&bytes, 0, changes, cover, &mut items, 0)?;
    items.sort();
    super::hash(&items)
}
