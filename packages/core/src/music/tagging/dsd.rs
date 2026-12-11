use super::{failure, id3, io::CheckedFile, MusicTagChange};
use crate::{music::audio::AudioContainer, Result};
use lofty::{
    config::{ParseOptions, WriteOptions},
    file::AudioFile,
    id3::v2::{Id3v2Tag, Id3v2Version},
    iff::aiff::AiffFile,
    io::Truncate,
    tag::TagExt,
};
use sha2::{Digest, Sha256};
use std::{
    io::{Cursor, Read, Seek, SeekFrom, Write},
    ops::Range,
};

const MAX_TAG_BYTES: usize = 16 * 1024 * 1024;

struct Layout {
    dsf: bool,
    tag: Range<usize>,
}

fn layout(input: &mut (impl Read + Seek), length: u64) -> Result<Layout> {
    let invalid = || failure("music_tagging_format");
    let (properties, metadata) = crate::music::audio::dsd::probe(input, length)
        .map_err(|_| invalid())?
        .ok_or_else(invalid)?;
    let dsf = properties.container == AudioContainer::Dsf;
    if !dsf {
        input.seek(SeekFrom::Start(4))?;
        let mut size = [0; 8];
        input.read_exact(&mut size)?;
        if u64::from_be_bytes(size).checked_add(12) != Some(length) {
            return Err(invalid());
        }
    }
    let (start, end) = metadata.unwrap_or((length, length));
    if metadata.is_some() && start >= end {
        return Err(invalid());
    }
    let start = usize::try_from(start).map_err(|_| invalid())?;
    let end = usize::try_from(end).map_err(|_| invalid())?;
    if end - start > MAX_TAG_BYTES {
        return Err(failure("music_tagging_limit"));
    }
    Ok(Layout {
        dsf,
        tag: start..end,
    })
}

fn validate_tag(tag: &[u8]) -> Result<()> {
    if tag.is_empty() {
        return Ok(());
    }
    if tag.len() < 10
        || &tag[..3] != b"ID3"
        || !matches!(tag[3], 3 | 4)
        || tag[4..6] != [0, 0]
        || tag[6..10].iter().any(|byte| byte & 0x80 != 0)
    {
        return Err(failure("music_tagging_legacy"));
    }
    let size = tag[6..10]
        .iter()
        .fold(0, |size, byte| (size << 7) | usize::from(*byte));
    if tag
        .get(10 + size..)
        .is_none_or(|tail| tail.iter().any(|byte| *byte != 0))
    {
        return Err(failure("music_tagging_format"));
    }
    id3::validate_v23(tag)?;
    Ok(())
}

pub(super) fn read(input: &mut CheckedFile<'_>, mut options: ParseOptions) -> Result<Id3v2Tag> {
    let layout = layout(input, input.inner.metadata()?.len())?;
    if layout.tag.is_empty() {
        return Ok(Id3v2Tag::new());
    }
    // Lofty exposes the embedded ID3 reader through AIFF. Supply an in-memory
    // AIFF ID3 chunk containing just the tag, independent of the DSD audio.
    let size = layout.tag.len();
    let padding = size % 2;
    let mut chunk = Vec::with_capacity(20 + size + padding);
    chunk.extend_from_slice(b"FORM");
    chunk.extend_from_slice(&((12 + size + padding) as u32).to_be_bytes());
    chunk.extend_from_slice(b"AIFFID3 ");
    chunk.extend_from_slice(&(size as u32).to_be_bytes());
    chunk.resize(20 + size + padding, 0);
    input.seek(SeekFrom::Start(layout.tag.start as u64))?;
    input.read_exact(&mut chunk[20..20 + size])?;
    validate_tag(&chunk[20..20 + size])?;
    let tag = AiffFile::read_from(
        &mut Cursor::new(chunk),
        options.read_properties(false).implicit_conversions(true),
    )
    .map_err(|_| failure("music_tagging_format"))?;
    tag.id3v2()
        .cloned()
        .ok_or_else(|| failure("music_tagging_format"))
}

pub(super) fn signature(bytes: &[u8], hash: &mut Sha256) -> Result<()> {
    let layout = layout(&mut Cursor::new(bytes), bytes.len() as u64)?;
    validate_tag(&bytes[layout.tag.clone()])?;
    if layout.dsf {
        hash.update(&bytes[..12]);
        hash.update(&bytes[28..layout.tag.start]);
    } else {
        hash.update(&bytes[..4]);
        let (before, after) = chunk_edges(&layout.tag);
        hash.update(&bytes[12..before]);
        hash.update(&bytes[after..]);
    }
    Ok(())
}

fn chunk_edges(tag: &Range<usize>) -> (usize, usize) {
    if tag.is_empty() {
        return (tag.start, tag.end);
    }
    (tag.start - 12, tag.end + tag.len() % 2)
}

pub(super) fn save(
    output: &mut CheckedFile<'_>,
    tag: &Id3v2Tag,
    options: WriteOptions,
    changes: &[MusicTagChange],
    cover_changed: bool,
) -> Result<()> {
    let mut original = Vec::new();
    output.read_to_end(&mut original)?;
    let layout = layout(&mut Cursor::new(&original), original.len() as u64)?;
    let old_tag = &original[layout.tag.clone()];
    validate_tag(old_tag)?;
    let mut encoded = Vec::new();
    if tag.original_version() == Id3v2Version::V3 {
        encoded = id3::rewrite_v23(old_tag, tag, changes, cover_changed)?;
    } else {
        tag.dump_to(&mut encoded, options)
            .map_err(|_| failure("music_tagging_format"))?;
    }
    if encoded.is_empty() || encoded.len() > MAX_TAG_BYTES {
        return Err(failure("music_tagging_limit"));
    }
    validate_tag(&encoded)?;
    if layout.dsf {
        let start = layout.tag.start;
        original.truncate(start);
        original.extend_from_slice(&encoded);
        let length = original.len() as u64;
        original[12..20].copy_from_slice(&length.to_le_bytes());
        original[20..28].copy_from_slice(&(start as u64).to_le_bytes());
    } else {
        let (before, after) = chunk_edges(&layout.tag);
        let mut chunk = Vec::with_capacity(12 + encoded.len() + encoded.len() % 2);
        chunk.extend_from_slice(b"ID3 ");
        chunk.extend_from_slice(&(encoded.len() as u64).to_be_bytes());
        chunk.extend_from_slice(&encoded);
        if encoded.len() % 2 != 0 {
            chunk.push(0);
        }
        original.splice(before..after, chunk);
        let length = original.len() as u64 - 12;
        original[4..12].copy_from_slice(&length.to_be_bytes());
    }
    output.rewind()?;
    output.truncate(0)?;
    output.write_all(&original)?;
    Ok(())
}
