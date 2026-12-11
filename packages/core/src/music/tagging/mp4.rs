//! Preserve MP4 sample references when a native metadata writer moves `mdat`.
//!
//! Lofty can create a new ilst without updating stco/co64 in tagless files.
//! Repair only offsets with a proven original mdat-relative location, and only
//! when the encoded offset is either the original or the already-correct one.
//! The caller subsequently verifies the complete immutable-container signature.

use super::{failure, io::CheckedFile};
use crate::{
    library::is_link,
    music::organization::journal::{identity_for_file, FileIdentity},
    Result,
};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

type AtomPath = Vec<([u8; 4], usize)>;

#[derive(Debug)]
struct Table {
    path: AtomPath,
    position: usize,
    width: usize,
    flags: [u8; 4],
    offsets: Vec<u64>,
}

#[derive(Default)]
struct Layout {
    media: Vec<(usize, usize, [u8; 32])>,
    tables: Vec<Table>,
    atoms: usize,
    moov: usize,
}

fn invalid<T>() -> Result<T> {
    Err(failure("music_tagging_format"))
}

fn number(bytes: &[u8]) -> Result<u64> {
    match bytes.len() {
        4 => Ok(u64::from(u32::from_be_bytes(bytes.try_into().unwrap()))),
        8 => Ok(u64::from_be_bytes(bytes.try_into().unwrap())),
        _ => invalid(),
    }
}

fn parse(bytes: &[u8], base: usize, path: &mut AtomPath, layout: &mut Layout) -> Result<()> {
    if path.len() > 12 {
        return invalid();
    }
    let mut position = 0usize;
    let mut occurrences = HashMap::<[u8; 4], usize>::new();
    while position < bytes.len() {
        layout.atoms += 1;
        if layout.atoms > 100_000 {
            return invalid();
        }
        let header = bytes
            .get(position..position + 8)
            .ok_or_else(|| failure("music_tagging_format"))?;
        let kind: [u8; 4] = header[4..8].try_into().unwrap();
        let declared = number(&header[..4])?;
        let header_length = if declared == 1 { 16 } else { 8 };
        let size = match declared {
            0 => bytes.len() - position,
            1 => usize::try_from(number(
                bytes
                    .get(position + 8..position + 16)
                    .ok_or_else(|| failure("music_tagging_format"))?,
            )?)
            .map_err(|_| failure("music_tagging_format"))?,
            value => usize::try_from(value).map_err(|_| failure("music_tagging_format"))?,
        };
        if size < header_length || size > bytes.len() - position {
            return invalid();
        }
        let payload = &bytes[position + header_length..position + size];
        let payload_position = base + position + header_length;
        let occurrence = occurrences.entry(kind).or_default();
        path.push((kind, *occurrence));
        *occurrence += 1;
        match &kind {
            b"moof" | b"mvex" => return Err(failure("music_tagging_legacy")),
            b"mdat" if path.len() == 1 => layout.media.push((
                payload_position,
                payload.len(),
                Sha256::digest(payload).into(),
            )),
            b"moov" if path.len() == 1 => {
                layout.moov += 1;
                parse(payload, payload_position, path, layout)?;
            }
            b"trak" | b"mdia" | b"minf" | b"stbl" => {
                parse(payload, payload_position, path, layout)?
            }
            b"stco" | b"co64" => {
                let head = payload
                    .get(..8)
                    .ok_or_else(|| failure("music_tagging_format"))?;
                let count = number(&head[4..])? as usize;
                let width = if &kind == b"stco" { 4 } else { 8 };
                if count > 100_000 || payload.len() != 8 + count * width {
                    return invalid();
                }
                layout.tables.push(Table {
                    path: path.clone(),
                    position: payload_position + 8,
                    width,
                    flags: head[..4].try_into().unwrap(),
                    offsets: payload[8..]
                        .chunks_exact(width)
                        .map(number)
                        .collect::<Result<_>>()?,
                });
            }
            _ => (),
        }
        path.pop();
        position += size;
    }
    Ok(())
}

fn layout(bytes: &[u8]) -> Result<Layout> {
    if bytes.get(4..8) != Some(b"ftyp") {
        return invalid();
    }
    let mut layout = Layout::default();
    parse(bytes, 0, &mut Vec::new(), &mut layout)?;
    if layout.moov != 1 || layout.media.is_empty() || layout.tables.is_empty() {
        return invalid();
    }
    Ok(layout)
}

fn repairs(before: &[u8], after: &[u8], flag: &AtomicBool) -> Result<Vec<(usize, Vec<u8>)>> {
    let old = layout(before)?;
    let new = layout(after)?;
    if old.media.len() != new.media.len()
        || old.tables.len() != new.tables.len()
        || old
            .media
            .iter()
            .zip(&new.media)
            .any(|(old, new)| old.1 != new.1 || old.2 != new.2)
    {
        return invalid();
    }
    let mut result = Vec::new();
    for table in &old.tables {
        if flag.load(Ordering::Relaxed) {
            return Err(failure("cancelled"));
        }
        let output = new
            .tables
            .iter()
            .find(|other| other.path == table.path)
            .ok_or_else(|| failure("music_tagging_format"))?;
        if output.width != table.width
            || output.flags != table.flags
            || output.offsets.len() != table.offsets.len()
        {
            return invalid();
        }
        let mut encoded = Vec::with_capacity(output.offsets.len() * output.width);
        for (&offset, &written) in table.offsets.iter().zip(&output.offsets) {
            let (index, media) = old
                .media
                .iter()
                .enumerate()
                .find(|(_, media)| offset >= media.0 as u64 && offset < (media.0 + media.1) as u64)
                .ok_or_else(|| failure("music_tagging_format"))?;
            let expected = new.media[index].0 as u64 + (offset - media.0 as u64);
            if written != expected && written != offset {
                return invalid();
            }
            if output.width == 4 {
                encoded.extend_from_slice(
                    &u32::try_from(expected)
                        .map_err(|_| failure("music_tagging_format"))?
                        .to_be_bytes(),
                );
            } else {
                encoded.extend_from_slice(&expected.to_be_bytes());
            }
        }
        if output.offsets != table.offsets
            || old.media.iter().zip(&new.media).any(|(a, b)| a.0 != b.0)
        {
            result.push((output.position, encoded));
        }
    }
    Ok(result)
}

pub(super) fn repair(
    original: &Path,
    staged: &Path,
    flag: &AtomicBool,
    stage_identity: &FileIdentity,
    forbidden: &FileIdentity,
) -> Result<()> {
    let metadata = fs::symlink_metadata(staged)?;
    if is_link(&metadata) || !metadata.is_file() {
        return Err(failure("music_tagging_journal"));
    }
    // Retain the verified handle through both parsing and patching. Reopening
    // by pathname after calculating offsets could target a swapped hardlink.
    let mut file = CheckedFile::new(
        OpenOptions::new().read(true).write(true).open(staged)?,
        flag,
    )?;
    let opened = identity_for_file(&file.inner)?;
    if &opened != stage_identity || &opened == forbidden {
        return Err(failure("music_tagging_journal"));
    }
    let mut input = CheckedFile::new(File::open(original)?, flag)?;
    let mut before = Vec::new();
    input.read_to_end(&mut before)?;
    input.check()?;
    let mut after = Vec::new();
    file.read_to_end(&mut after)?;
    file.check()?;
    let changes = repairs(&before, &after, flag)?;
    if changes.is_empty() {
        return Ok(());
    }
    for (position, bytes) in changes {
        file.seek(SeekFrom::Start(position as u64))?;
        file.write_all(&bytes)?;
    }
    file.flush()?;
    file.inner.sync_all()?;
    Ok(())
}

#[cfg(test)]
#[path = "../../../tests/unit/music/tagging/mp4.rs"]
mod tests;
