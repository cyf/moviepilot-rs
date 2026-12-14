//! Bounded, read-only stream/tag evidence. Filename suffixes never select codecs.
//!
//! Lofty reads metadata and stream headers, not decoded samples: reported stream
//! facts are not proof that every audio frame is intact or that a release is
//! complete. AAC needs a parsed decoder descriptor, not Lofty's mp4a fallback.
//! Blocking filesystem calls themselves cannot be preempted; cancellation and
//! the deadline are checked at each read/seek and after the parser returns.

use super::types::*;
use crate::{AppError, Result};
use lofty::{
    ape::ApeFile,
    config::{apply_global_options, GlobalOptions, ParseOptions, ParsingMode},
    error::{AllocationError, FileParseError, TooMuchDataError},
    file::{AudioFile, FileType, TaggedFile, TaggedFileExt},
    flac::FlacFile,
    id3::v2::{Frame, Id3v2Tag},
    iff::{
        aiff::{AiffCompressionType, AiffFile},
        wav::{WavFile, WavFormat},
    },
    mp4::{Mp4Codec, Mp4File},
    mpeg::{Layer, MpegFile},
    ogg::{tag::VorbisComments, OpusFile, VorbisFile},
    probe::Probe,
    properties::FileProperties,
    tag::{ItemKey, ItemValue, Tag, TagItem, TagType},
};
use std::{
    cell::Cell,
    collections::HashSet,
    error::Error,
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

// Bump the application revision when evidence interpretation changes even if
// the dependency version stays fixed, so saved bindings can detect old probes.
pub const PARSER_VERSION: &str = "moviepilot-audio/2 (lofty 0.26.0)";
const MAX_READ_BYTES: u64 = 32 * 1024 * 1024;
const MAX_OPERATIONS: usize = 100_000;
const MAX_ALLOCATION: usize = 2 * 1024 * 1024;
const MAX_TAG_ITEMS: usize = 4096;
const MAX_FIELD_VALUES: usize = 128;
const MAX_TEXT_BYTES: usize = 2048;
const MAX_EVIDENCE_BYTES: usize = 16 * 1024;
const PROBE_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Clone, Copy)]
enum Stop {
    Cancelled,
    Limit,
    Timeout,
}

#[derive(Debug)]
pub(in crate::music) enum ParseFailure {
    Invalid,
    Limit,
    UnsupportedTag,
    ConflictingTag(Option<AudioTagKey>),
}

enum ParsedTags {
    Lofty(TaggedFile),
    Dsd(Vec<Tag>),
}

fn parse_failure(error: FileParseError) -> ParseFailure {
    let mut cause = error.source();
    while let Some(current) = cause {
        if current.is::<TooMuchDataError>() || current.is::<AllocationError>() {
            return ParseFailure::Limit;
        }
        cause = current.source();
    }
    ParseFailure::Invalid
}

struct BoundedReader<'a, R> {
    inner: R,
    length: u64,
    position: u64,
    bytes: u64,
    operations: usize,
    deadline: Instant,
    cancelled: &'a AtomicBool,
    stopped: Cell<Option<Stop>>,
    io_failed: bool,
}

impl<'a, R> BoundedReader<'a, R> {
    fn new(inner: R, length: u64, cancelled: &'a AtomicBool) -> Self {
        Self {
            inner,
            length,
            position: 0,
            bytes: 0,
            operations: 0,
            deadline: Instant::now() + PROBE_TIMEOUT,
            cancelled,
            stopped: Cell::new(None),
            io_failed: false,
        }
    }

    fn check(&self) -> io::Result<()> {
        let stop = if self.cancelled.load(Ordering::Relaxed) {
            Some(Stop::Cancelled)
        } else if Instant::now() >= self.deadline {
            Some(Stop::Timeout)
        } else {
            self.stopped.get()
        };
        if let Some(stop) = stop {
            self.stopped.set(Some(stop));
            // Interrupted is deliberately avoided: read_exact retries it.
            return Err(io::Error::other("audio probe stopped"));
        }
        Ok(())
    }

    fn operation(&mut self) -> io::Result<()> {
        self.check()?;
        self.operations += 1;
        if self.operations > MAX_OPERATIONS {
            self.stopped.set(Some(Stop::Limit));
            return Err(io::Error::other("audio probe operation limit"));
        }
        Ok(())
    }
}

impl<R: Read> Read for BoundedReader<'_, R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.operation()?;
        if buffer.is_empty() {
            return Ok(0);
        }
        if self.bytes >= MAX_READ_BYTES {
            self.stopped.set(Some(Stop::Limit));
            return Err(io::Error::other("audio probe read limit"));
        }
        let allowed = buffer.len().min((MAX_READ_BYTES - self.bytes) as usize);
        match self.inner.read(&mut buffer[..allowed]) {
            Ok(count) => {
                self.bytes += count as u64;
                self.position += count as u64;
                Ok(count)
            }
            Err(error) => {
                self.io_failed = true;
                Err(error)
            }
        }
    }
}

impl<R: Seek> Seek for BoundedReader<'_, R> {
    fn seek(&mut self, offset: SeekFrom) -> io::Result<u64> {
        self.operation()?;
        let target = match offset {
            SeekFrom::Start(value) => i128::from(value),
            SeekFrom::Current(value) => i128::from(self.position) + i128::from(value),
            SeekFrom::End(value) => i128::from(self.length) + i128::from(value),
        };
        if target < 0 || target > i128::from(self.length) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid audio seek",
            ));
        }
        match self.inner.seek(SeekFrom::Start(target as u64)) {
            Ok(position) => {
                self.position = position;
                Ok(position)
            }
            Err(error) => {
                self.io_failed = true;
                Err(error)
            }
        }
    }
}

fn warning(evidence: &mut AudioEvidence, code: AudioWarningCode, field: Option<AudioTagKey>) {
    if !evidence
        .warnings
        .iter()
        .any(|item| item.code == code && item.field == field)
    {
        evidence.warnings.push(AudioWarning { code, field });
    }
}

fn empty_evidence(path: &Path) -> AudioEvidence {
    AudioEvidence {
        parser_version: PARSER_VERSION.into(),
        status: AudioReadStatus::Failed,
        tags: Vec::new(),
        identity: AudioIdentity::default(),
        track: AudioPosition::default(),
        disc: AudioPosition::default(),
        properties: None,
        warnings: Vec::new(),
        filename: AudioFilenameEvidence {
            source: AudioEvidenceSource::Filename,
            name: path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            directory: path
                .parent()
                .unwrap_or_else(|| Path::new(""))
                .to_string_lossy()
                .into_owned(),
        },
        cue: None,
    }
}

/// Reads only the selected file. Call from a blocking worker, never the UI thread.
pub fn probe(path: &Path, cancelled: &AtomicBool) -> Result<AudioEvidence> {
    probe_file(path, cancelled, None)
}

pub(in crate::music) fn embedded_lyrics(path: &Path) -> Result<Option<String>> {
    let mut lyrics = None;
    probe_file(path, &AtomicBool::new(false), Some(&mut lyrics))?;
    Ok(lyrics)
}

fn probe_file(
    path: &Path,
    cancelled: &AtomicBool,
    lyrics: Option<&mut Option<String>>,
) -> Result<AudioEvidence> {
    if cancelled.load(Ordering::Relaxed) {
        return Err(AppError::new("cancelled", "Audio probing was cancelled."));
    }
    let file = File::open(path)
        .map_err(|_| AppError::new("filesystem", "Could not open the audio file."))?;
    let metadata = file
        .metadata()
        .map_err(|_| AppError::new("filesystem", "Could not inspect the audio file."))?;
    if !metadata.is_file() {
        return Err(AppError::new("filesystem", "Select a regular audio file."));
    }
    let mut evidence = empty_evidence(path);
    let mut reader = BoundedReader::new(file, metadata.len(), cancelled);
    // These options are thread-local in this pinned Lofty release. Compressed
    // ID3 support is disabled at the dependency boundary; artwork is not read.
    apply_global_options(
        GlobalOptions::new()
            .allocation_limit(MAX_ALLOCATION)
            .use_custom_resolvers(false)
            .preserve_format_specific_items(false),
    );
    let options = ParseOptions::new()
        .read_cover_art(false)
        // Vorbis position setters normalize fractions and replace duplicates.
        // Keep the native values so conflicting evidence remains observable.
        .implicit_conversions(false)
        .parsing_mode(ParsingMode::Strict)
        .max_junk_bytes(1024);
    let parsed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        match super::dsd::probe(&mut reader, metadata.len()) {
            Ok(Some((properties, metadata))) => {
                let (tags, unread) = match metadata {
                    Some((start, end)) => match read_dsd_tag(&mut reader, start, end) {
                        Ok(tag) => (vec![tag], false),
                        Err(_) => (vec![], true),
                    },
                    None => (vec![], false),
                };
                return Ok(Some((ParsedTags::Dsd(tags), properties, unread)));
            }
            // A recognized DSD stream whose body cannot be parsed is an
            // unsupported codec, not a failed read: publish no stream facts.
            Err(ParseFailure::Invalid) => return Ok(None),
            Err(error) => return Err(error),
            Ok(None) => {}
        }
        Ok(parse_stream(&mut reader, options)?
            .map(|(file, properties)| (ParsedTags::Lofty(file), properties, false)))
    }));
    // Parser implementations may intentionally ignore an IO error while looking
    // for optional tags. A stopped probe must never become successful evidence.
    let _ = reader.check();
    if let Some(stop) = reader.stopped.get() {
        match stop {
            Stop::Cancelled => {
                return Err(AppError::new("cancelled", "Audio probing was cancelled."))
            }
            Stop::Limit => warning(&mut evidence, AudioWarningCode::ProbeLimit, None),
            Stop::Timeout => warning(&mut evidence, AudioWarningCode::ProbeTimeout, None),
        }
        return Ok(evidence);
    }
    if reader.io_failed {
        return Err(AppError::new(
            "filesystem",
            "Could not read the audio file.",
        ));
    }
    match parsed {
        Ok(Ok(Some((tags, properties, has_unread_tags)))) => {
            evidence.status = AudioReadStatus::Read;
            if let Some(output) = lyrics {
                let tags = match &tags {
                    ParsedTags::Lofty(file) => file.tags(),
                    ParsedTags::Dsd(tags) => tags.as_slice(),
                };
                *output = tags
                    .iter()
                    .find_map(|tag| {
                        [ItemKey::Lyrics, ItemKey::UnsyncLyrics]
                            .iter()
                            .flat_map(|key| tag.get_strings(*key))
                            .map(str::trim)
                            .find(|value| {
                                !value.is_empty()
                                    && value.len() <= 1024 * 1024
                                    && !value.contains('\0')
                            })
                    })
                    .map(str::to_owned);
            }
            match tags {
                ParsedTags::Lofty(file) => extract_tags(&file, &mut evidence),
                ParsedTags::Dsd(tags) => extract_tag_evidence(&tags, &mut evidence),
            }
            if has_unread_tags {
                warning(&mut evidence, AudioWarningCode::UnsupportedTag, None);
            }
            let extension = path
                .extension()
                .and_then(|value| value.to_str())
                .unwrap_or_default()
                .to_ascii_lowercase();
            let expected = match properties.container {
                AudioContainer::Flac => extension == "flac",
                AudioContainer::Mpeg => extension == "mp3",
                AudioContainer::Mp4 => matches!(extension.as_str(), "m4a" | "mp4"),
                AudioContainer::Wav => extension == "wav",
                AudioContainer::Aiff => matches!(extension.as_str(), "aiff" | "aif" | "aifc"),
                AudioContainer::Vorbis => extension == "ogg",
                AudioContainer::Opus => matches!(extension.as_str(), "opus" | "ogg"),
                AudioContainer::Ape => extension == "ape",
                AudioContainer::Dsf => extension == "dsf",
                AudioContainer::Dff => extension == "dff",
            };
            if !extension.is_empty() && !expected {
                warning(&mut evidence, AudioWarningCode::ExtensionMismatch, None);
            }
            evidence.properties = Some(properties);
            if !evidence.warnings.is_empty() {
                evidence.status = AudioReadStatus::Partial;
            }
        }
        Ok(Ok(None)) => {
            evidence.status = AudioReadStatus::Unsupported;
            warning(&mut evidence, AudioWarningCode::UnrecognizedCodec, None);
            if path
                .extension()
                .and_then(|value| value.to_str())
                .is_some_and(|value| value.eq_ignore_ascii_case("cue"))
            {
                warning(&mut evidence, AudioWarningCode::CueNotSupported, None);
            }
        }
        Ok(Err(ParseFailure::Limit)) => warning(&mut evidence, AudioWarningCode::ProbeLimit, None),
        Ok(Err(ParseFailure::UnsupportedTag)) => {
            warning(&mut evidence, AudioWarningCode::UnsupportedTag, None)
        }
        Ok(Err(ParseFailure::ConflictingTag(field))) => {
            warning(&mut evidence, AudioWarningCode::ConflictingTags, field)
        }
        Ok(Err(ParseFailure::Invalid)) | Err(_) => {}
    }
    if cancelled.load(Ordering::Relaxed) {
        return Err(AppError::new("cancelled", "Audio probing was cancelled."));
    }
    if Instant::now() >= reader.deadline {
        evidence = empty_evidence(path);
        warning(&mut evidence, AudioWarningCode::ProbeTimeout, None);
    }
    Ok(evidence)
}

fn parse_stream<R: Read + Seek>(
    reader: &mut R,
    options: ParseOptions,
) -> std::result::Result<Option<(TaggedFile, AudioProperties)>, ParseFailure> {
    let probe = Probe::new(&mut *reader)
        .options(options)
        .guess_file_type()
        .map_err(|_| ParseFailure::Invalid)?;
    let kind = probe.file_type();
    reader.rewind().map_err(|_| ParseFailure::Invalid)?;
    if matches!(
        kind,
        Some(FileType::Flac | FileType::Mpeg | FileType::Wav | FileType::Aiff | FileType::Ape)
    ) {
        preflight_id3(reader)?;
        reader.rewind().map_err(|_| ParseFailure::Invalid)?;
    }
    let (file, stream, container, codec) = match kind {
        Some(FileType::Flac) => {
            let file = FlacFile::read_from(reader, options).map_err(parse_failure)?;
            let stream = FileProperties::from(*file.properties());
            let positions = native_id3_positions(file.id3v2());
            // Lofty recognizes SUBTITLE but drops the widely used native
            // Vorbis VERSION field. Keep both as version evidence.
            let versions = vorbis_version_items(file.vorbis_comments());
            let mut file = preserve_id3_positions(file, positions);
            restore_vorbis_versions(&mut file, versions);
            (file, stream, AudioContainer::Flac, AudioCodec::Flac)
        }
        Some(FileType::Mpeg) => {
            let file = MpegFile::read_from(reader, options).map_err(parse_failure)?;
            if *file.properties().layer() != Layer::Layer3 {
                return Ok(None);
            }
            let stream = FileProperties::from(*file.properties());
            let positions = native_id3_positions(file.id3v2());
            (
                preserve_id3_positions(file, positions),
                stream,
                AudioContainer::Mpeg,
                AudioCodec::Mp3,
            )
        }
        Some(FileType::Mp4) => {
            let file = Mp4File::read_from(reader, options).map_err(parse_failure)?;
            let properties = file.properties();
            if properties.is_drm_protected() {
                return Ok(None);
            }
            let codec = match properties.codec() {
                Some(Mp4Codec::AAC) if properties.audio_object_type().is_some() => AudioCodec::Aac,
                Some(Mp4Codec::ALAC) => AudioCodec::Alac,
                _ => return Ok(None),
            };
            let stream = FileProperties::from(properties.clone());
            (file.into(), stream, AudioContainer::Mp4, codec)
        }
        Some(FileType::Wav) => {
            let file = WavFile::read_from(reader, options).map_err(parse_failure)?;
            if !matches!(
                file.properties().format(),
                WavFormat::PCM | WavFormat::IEEE_FLOAT
            ) {
                return Ok(None);
            }
            let stream = FileProperties::from(*file.properties());
            let positions = native_id3_positions(file.id3v2());
            (
                preserve_id3_positions(file, positions),
                stream,
                AudioContainer::Wav,
                AudioCodec::Pcm,
            )
        }
        Some(FileType::Aiff) => {
            let file = AiffFile::read_from(reader, options).map_err(parse_failure)?;
            let compression = file.properties().compression_type();
            let trusted = match compression {
                None => true,
                Some(kind) => matches!(
                    kind,
                    AiffCompressionType::None
                        | AiffCompressionType::sowt
                        | AiffCompressionType::fl32
                        | AiffCompressionType::fl64
                        | AiffCompressionType::FL32
                ),
            };
            if !trusted {
                return Ok(None);
            }
            let stream = FileProperties::from(file.properties().clone());
            let positions = native_id3_positions(file.id3v2());
            (
                preserve_id3_positions(file, positions),
                stream,
                AudioContainer::Aiff,
                AudioCodec::Pcm,
            )
        }
        Some(FileType::Vorbis) => {
            let file = VorbisFile::read_from(reader, options).map_err(parse_failure)?;
            let stream = FileProperties::from(*file.properties());
            let versions = vorbis_version_items(Some(file.vorbis_comments()));
            let mut file: TaggedFile = file.into();
            restore_vorbis_versions(&mut file, versions);
            (file, stream, AudioContainer::Vorbis, AudioCodec::Vorbis)
        }
        Some(FileType::Opus) => {
            let file = OpusFile::read_from(reader, options).map_err(parse_failure)?;
            let stream = FileProperties::from(*file.properties());
            let versions = vorbis_version_items(Some(file.vorbis_comments()));
            let mut file: TaggedFile = file.into();
            restore_vorbis_versions(&mut file, versions);
            (file, stream, AudioContainer::Opus, AudioCodec::Opus)
        }
        Some(FileType::Ape) => {
            let file = ApeFile::read_from(reader, options).map_err(parse_failure)?;
            let stream = FileProperties::from(file.properties().clone());
            let positions = native_id3_positions(file.id3v2());
            (
                preserve_id3_positions(file, positions),
                stream,
                AudioContainer::Ape,
                AudioCodec::Ape,
            )
        }
        _ => return Ok(None),
    };
    let properties = stream_properties(&stream, container, codec);
    // A container marker plus tags is not sufficient audio evidence.
    if properties.sample_rate.is_none() || properties.channels.is_none() {
        return Err(ParseFailure::Invalid);
    }
    Ok(Some((file, properties)))
}

fn synchsafe(bytes: &[u8]) -> std::result::Result<u32, ParseFailure> {
    if bytes.len() != 4 || bytes.iter().any(|byte| byte & 0x80 != 0) {
        return Err(ParseFailure::Invalid);
    }
    Ok(bytes
        .iter()
        .fold(0, |value, byte| (value << 7) | u32::from(*byte)))
}

fn id3_description(payload: &[u8]) -> std::result::Result<String, ParseFailure> {
    let Some((&encoding, text)) = payload.split_first() else {
        return Err(ParseFailure::Invalid);
    };
    let description = match encoding {
        0 | 3 => {
            let end = text
                .iter()
                .position(|byte| *byte == 0)
                .ok_or(ParseFailure::Invalid)?;
            if end > MAX_TEXT_BYTES {
                return Err(ParseFailure::Limit);
            }
            if encoding == 0 {
                text[..end].iter().map(|byte| char::from(*byte)).collect()
            } else {
                std::str::from_utf8(&text[..end])
                    .map_err(|_| ParseFailure::Invalid)?
                    .to_string()
            }
        }
        1 | 2 => {
            let (little_endian, text) = if encoding == 1 {
                match text {
                    [0xff, 0xfe, remaining @ ..] => (true, remaining),
                    [0xfe, 0xff, remaining @ ..] => (false, remaining),
                    _ => return Err(ParseFailure::UnsupportedTag),
                }
            } else {
                (false, text)
            };
            let mut units = Vec::new();
            let mut terminated = false;
            for pair in text.as_chunks::<2>().0 {
                let bytes = [pair[0], pair[1]];
                let unit = if little_endian {
                    u16::from_le_bytes(bytes)
                } else {
                    u16::from_be_bytes(bytes)
                };
                if unit == 0 {
                    terminated = true;
                    break;
                }
                if units.len() >= MAX_TEXT_BYTES {
                    return Err(ParseFailure::Limit);
                }
                units.push(unit);
            }
            if !terminated {
                return Err(ParseFailure::Invalid);
            }
            String::from_utf16(&units).map_err(|_| ParseFailure::Invalid)?
        }
        _ => return Err(ParseFailure::UnsupportedTag),
    };
    Ok(description)
}

fn id3_padding<R: Read>(
    reader: &mut R,
    mut remaining: u64,
) -> std::result::Result<(), ParseFailure> {
    let mut padding = [0; 1024];
    while remaining > 0 {
        let length = remaining.min(padding.len() as u64) as usize;
        reader
            .read_exact(&mut padding[..length])
            .map_err(|_| ParseFailure::Invalid)?;
        if padding[..length].iter().any(|byte| *byte != 0) {
            return Err(ParseFailure::Invalid);
        }
        remaining -= length as u64;
    }
    Ok(())
}

/// Lofty replaces duplicate ID3 frame identities before exposing the parsed tag.
/// Reject that ambiguity before parsing, using the same bounded reader. Tag-level
/// transforms/extended layouts and transformed frames are intentionally rejected:
/// interpreting their raw bytes as ordinary frame headers would hide duplicates.
fn preflight_id3<R: Read + Seek>(reader: &mut R) -> std::result::Result<(), ParseFailure> {
    let mut header = [0; 10];
    reader
        .read_exact(&mut header)
        .map_err(|_| ParseFailure::Invalid)?;
    if &header[..3] != b"ID3" {
        return Ok(());
    }
    let version = header[3];
    if !matches!(version, 2..=4) || header[4] != 0 {
        return Err(ParseFailure::UnsupportedTag);
    }
    let allowed_flags = if version == 2 { 0 } else { 0x20 };
    if header[5] & !allowed_flags != 0 {
        return Err(ParseFailure::UnsupportedTag);
    }
    let size = u64::from(synchsafe(&header[6..10])?);
    let tag_end = 10 + size;
    let mut remaining = size;
    let header_size = if version == 2 { 6 } else { 10 };
    let mut seen = HashSet::new();
    let mut count = 0;
    while remaining >= header_size {
        count += 1;
        if count > MAX_TAG_ITEMS {
            return Err(ParseFailure::Limit);
        }
        let mut frame = [0; 10];
        reader
            .read_exact(&mut frame[..header_size as usize])
            .map_err(|_| ParseFailure::Invalid)?;
        remaining -= header_size;
        let id_len = if version == 2 { 3 } else { 4 };
        if frame[0] == 0 {
            if frame[..header_size as usize].iter().any(|byte| *byte != 0) {
                return Err(ParseFailure::Invalid);
            }
            break;
        }
        let id = &frame[..id_len];
        if !id
            .iter()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
        {
            return Err(ParseFailure::Invalid);
        }
        let length = if version == 2 {
            u32::from_be_bytes([0, frame[3], frame[4], frame[5]])
        } else if version == 4 {
            synchsafe(&frame[4..8])?
        } else {
            u32::from_be_bytes(frame[4..8].try_into().unwrap())
        };
        let length = u64::from(length);
        if length > remaining {
            return Err(ParseFailure::Invalid);
        }
        if version >= 3 {
            let reserved_status = if version == 3 { 0x1f } else { 0x8f };
            if frame[8] & reserved_status != 0 || frame[9] != 0 {
                return Err(ParseFailure::UnsupportedTag);
            }
        }
        let is_user_text = matches!(id, b"TXXX" | b"TXX");
        let is_unique_id = matches!(id, b"UFID" | b"UFI");
        let mut field = None;
        let identity = if is_user_text || is_unique_id {
            if length > MAX_ALLOCATION as u64 {
                return Err(ParseFailure::Limit);
            }
            let mut payload = vec![0; length as usize];
            reader
                .read_exact(&mut payload)
                .map_err(|_| ParseFailure::Invalid)?;
            let description = if is_user_text {
                id3_description(&payload)?.into_bytes()
            } else {
                let end = payload
                    .iter()
                    .position(|byte| *byte == 0)
                    .ok_or(ParseFailure::Invalid)?;
                if end > MAX_TEXT_BYTES {
                    return Err(ParseFailure::Limit);
                }
                payload[..end].to_vec()
            };
            let description_text = String::from_utf8_lossy(&description);
            if is_unique_id && description_text == "http://musicbrainz.org" {
                field = Some(AudioTagKey::RecordingId);
            } else if is_user_text {
                if let Some(key) = ItemKey::from_key(TagType::Id3v2, &description_text) {
                    field = tag_keys()
                        .iter()
                        .find_map(|(field, keys)| keys.contains(&key).then_some(*field));
                }
            }
            let mut identity = if is_user_text { b"TXXX" } else { b"UFID" }.to_vec();
            identity.push(0);
            identity.extend(description);
            Some(identity)
        } else {
            reader
                .seek(SeekFrom::Current(length as i64))
                .map_err(|_| ParseFailure::Invalid)?;
            if id[0] == b'T' {
                let canonical = match id {
                    b"TRK" => "TRCK",
                    b"TPA" => "TPOS",
                    _ => std::str::from_utf8(id).map_err(|_| ParseFailure::Invalid)?,
                };
                if let Some(key) = ItemKey::from_key(TagType::Id3v2, canonical) {
                    field = tag_keys()
                        .iter()
                        .find_map(|(field, keys)| keys.contains(&key).then_some(*field));
                }
                Some(id.to_vec())
            } else {
                None
            }
        };
        if identity.is_some_and(|identity| !seen.insert(identity)) {
            return Err(ParseFailure::ConflictingTag(field));
        }
        remaining -= length;
    }
    id3_padding(reader, remaining)?;
    reader
        .seek(SeekFrom::Start(tag_end))
        .map_err(|_| ParseFailure::Invalid)?;
    let mut next = [0; 3];
    if reader.read(&mut next).map_err(|_| ParseFailure::Invalid)? == next.len() && &next == b"ID3" {
        return Err(ParseFailure::UnsupportedTag);
    }
    Ok(())
}

fn native_id3_positions(tag: Option<&Id3v2Tag>) -> Vec<TagItem> {
    let Some(tag) = tag else {
        return Vec::new();
    };
    let mut positions = Vec::new();
    for frame in tag {
        let (key, value) = match frame {
            Frame::Text(text) => match text.id().as_str() {
                "TRCK" => (ItemKey::TrackNumber, text.value.as_ref()),
                "TPOS" => (ItemKey::DiscNumber, text.value.as_ref()),
                _ => continue,
            },
            Frame::UserText(text) => {
                let key = if text.description.eq_ignore_ascii_case("VERSION") {
                    ItemKey::TrackSubtitle
                } else {
                    let Some(key) = ItemKey::from_key(TagType::Id3v2, &text.description) else {
                        continue;
                    };
                    key
                };
                if !matches!(
                    key,
                    ItemKey::TrackNumber
                        | ItemKey::TrackTotal
                        | ItemKey::DiscNumber
                        | ItemKey::DiscTotal
                        | ItemKey::TrackSubtitle
                ) {
                    continue;
                }
                (key, text.content.as_ref())
            }
            _ => continue,
        };
        // ID3v2.4 text values are NUL-separated. A slash inside a value is a
        // number/total pair and must survive until evidence normalization.
        for value in value.split('\0') {
            positions.push(TagItem::new(key, ItemValue::Text(value.to_string())));
        }
    }
    positions
}

fn preserve_id3_positions(file: impl Into<TaggedFile>, positions: Vec<TagItem>) -> TaggedFile {
    let mut file = file.into();
    if !positions.is_empty() {
        if let Some(tag) = file.tag_mut(TagType::Id3v2) {
            // Generic conversion splits valid TRCK/TPOS and can discard invalid
            // fractions. Restore raw fields rather than publish derived totals
            // as if they were separate native tags.
            for key in [
                ItemKey::TrackNumber,
                ItemKey::TrackTotal,
                ItemKey::DiscNumber,
                ItemKey::DiscTotal,
            ] {
                tag.remove_key(key);
            }
            for item in positions {
                tag.push_unchecked(item);
            }
        }
    }
    file
}

fn vorbis_version_items(tag: Option<&VorbisComments>) -> Vec<TagItem> {
    tag.into_iter()
        .flat_map(|tag| tag.get_all("VERSION"))
        .map(|value| TagItem::new(ItemKey::TrackSubtitle, ItemValue::Text(value.to_string())))
        .collect()
}

fn restore_vorbis_versions(file: &mut TaggedFile, versions: Vec<TagItem>) {
    if versions.is_empty() {
        return;
    }
    if let Some(tag) = file.tag_mut(TagType::VorbisComments) {
        for item in versions {
            tag.push_unchecked(item);
        }
    }
}

fn stream_properties(
    stream: &FileProperties,
    container: AudioContainer,
    codec: AudioCodec,
) -> AudioProperties {
    let lossless = matches!(
        codec,
        AudioCodec::Flac | AudioCodec::Alac | AudioCodec::Pcm | AudioCodec::Ape
    );
    let sample_rate = stream.sample_rate().filter(|value| *value > 0);
    let bit_depth = if lossless {
        stream.bit_depth().filter(|value| *value > 0)
    } else {
        None
    };
    let quality = if !lossless {
        AudioQuality::Lossy
    } else if bit_depth.is_some_and(|value| value >= 24)
        || sample_rate.is_some_and(|value| value >= 88_200)
    {
        AudioQuality::Hires
    } else {
        AudioQuality::Lossless
    };
    AudioProperties {
        source: AudioEvidenceSource::Stream,
        container,
        codec,
        duration_ms: (!stream.duration().is_zero())
            .then(|| stream.duration().as_secs_f64() * 1000.0),
        sample_rate,
        bit_depth,
        bitrate_bps: stream
            .audio_bitrate()
            .filter(|value| *value > 0)
            .and_then(|value| value.checked_mul(1000)),
        channels: stream.channels().filter(|value| *value > 0),
        lossless: Some(lossless),
        quality: Some(quality),
    }
}

fn tag_keys() -> &'static [(AudioTagKey, &'static [ItemKey])] {
    &[
        (AudioTagKey::Title, &[ItemKey::TrackTitle]),
        (
            AudioTagKey::Artists,
            &[ItemKey::TrackArtist, ItemKey::TrackArtists],
        ),
        (AudioTagKey::Album, &[ItemKey::AlbumTitle]),
        (
            AudioTagKey::AlbumArtists,
            &[ItemKey::AlbumArtist, ItemKey::AlbumArtists],
        ),
        (
            AudioTagKey::Date,
            &[ItemKey::RecordingDate, ItemKey::ReleaseDate, ItemKey::Year],
        ),
        (AudioTagKey::OriginalDate, &[ItemKey::OriginalReleaseDate]),
        (AudioTagKey::TrackNumber, &[ItemKey::TrackNumber]),
        (AudioTagKey::TrackTotal, &[ItemKey::TrackTotal]),
        (AudioTagKey::DiscNumber, &[ItemKey::DiscNumber]),
        (AudioTagKey::DiscTotal, &[ItemKey::DiscTotal]),
        (AudioTagKey::Version, &[ItemKey::TrackSubtitle]),
        (AudioTagKey::Genres, &[ItemKey::Genre]),
        (AudioTagKey::RecordingId, &[ItemKey::MusicBrainzRecordingId]),
        (AudioTagKey::ReleaseTrackId, &[ItemKey::MusicBrainzTrackId]),
        (AudioTagKey::ReleaseId, &[ItemKey::MusicBrainzReleaseId]),
        (
            AudioTagKey::ReleaseGroupId,
            &[ItemKey::MusicBrainzReleaseGroupId],
        ),
        (AudioTagKey::Isrc, &[ItemKey::Isrc]),
        (AudioTagKey::Composers, &[ItemKey::Composer]),
        (AudioTagKey::Conductors, &[ItemKey::Conductor]),
        (AudioTagKey::Performers, &[ItemKey::Performer]),
        (AudioTagKey::Lyricists, &[ItemKey::Lyricist]),
        (AudioTagKey::ReleaseType, &[ItemKey::MusicBrainzReleaseType]),
    ]
}

fn extract_tags(file: &TaggedFile, evidence: &mut AudioEvidence) {
    extract_tag_evidence(file.tags(), evidence);
}

fn extract_tag_evidence(tags: &[Tag], evidence: &mut AudioEvidence) {
    let tag_limit_exceeded = tags
        .iter()
        .map(|tag| tag.item_count() as usize)
        .sum::<usize>()
        > MAX_TAG_ITEMS;
    if tag_limit_exceeded {
        warning(evidence, AudioWarningCode::TagLimit, None);
    }
    let mut evidence_bytes = 2usize;
    let mut total_values = 0usize;
    for (key, item_keys) in tag_keys() {
        let mut field_values = HashSet::new();
        let mut omitted = tag_limit_exceeded;
        for tag in tags {
            let mut candidate = AudioTag {
                key: *key,
                values: Vec::new(),
                source: AudioEvidenceSource::Tag,
                tag_type: format!("{:?}", tag.tag_type()),
            };
            for item_key in *item_keys {
                for value in tag.get_strings(*item_key).take(MAX_TAG_ITEMS) {
                    let value = value.trim();
                    if value.is_empty() {
                        continue;
                    }
                    if value.len() > MAX_TEXT_BYTES || total_values >= MAX_FIELD_VALUES {
                        warning(evidence, AudioWarningCode::TagLimit, Some(*key));
                        omitted = true;
                        continue;
                    }
                    if !candidate.values.iter().any(|existing| existing == value) {
                        candidate.values.push(value.to_string());
                        let size =
                            serde_json::to_vec(&candidate).map_or(usize::MAX, |value| value.len());
                        if size.saturating_add(evidence_bytes).saturating_add(1)
                            > MAX_EVIDENCE_BYTES
                        {
                            candidate.values.pop();
                            omitted = true;
                            warning(evidence, AudioWarningCode::TagLimit, Some(*key));
                            continue;
                        }
                        total_values += 1;
                        field_values.insert(value.to_string());
                    }
                }
            }
            if !candidate.values.is_empty() {
                evidence_bytes += serde_json::to_vec(&candidate).map_or(0, |value| value.len()) + 1;
                evidence.tags.push(candidate);
            }
        }
        if is_number(*key) && field_values.iter().any(|value| !valid_number(value)) {
            warning(evidence, AudioWarningCode::InvalidNumber, Some(*key));
        }
        // A retained ID cannot be authoritative when other values of that same
        // field were omitted: the unseen value might contradict it.
        if omitted {
            continue;
        }
        if is_number(*key) {
            record_position(evidence, *key, &field_values);
        }
        if let Some(ids) = identity_values(evidence, *key, &field_values) {
            if ids.len() > 1 {
                warning(evidence, AudioWarningCode::ConflictingTags, Some(*key));
            }
        } else if is_single_value(*key) && field_values.len() > 1 {
            warning(evidence, AudioWarningCode::ConflictingTags, Some(*key));
        }
    }
    for (key, (conflicting, invalid)) in [
        (AudioTagKey::TrackNumber, position_issues(&evidence.track)),
        (AudioTagKey::DiscNumber, position_issues(&evidence.disc)),
    ] {
        if conflicting {
            warning(evidence, AudioWarningCode::ConflictingTags, Some(key));
        }
        if invalid {
            warning(evidence, AudioWarningCode::InvalidNumber, Some(key));
        }
    }
}

fn read_dsd_tag(
    reader: &mut (impl Read + Seek),
    start: u64,
    end: u64,
) -> std::result::Result<Tag, ParseFailure> {
    use id3::Content;
    reader
        .seek(SeekFrom::Start(start))
        .map_err(|_| ParseFailure::Invalid)?;
    let mut header = [0; 10];
    reader
        .read_exact(&mut header)
        .map_err(|_| ParseFailure::Invalid)?;
    if &header[..3] != b"ID3" {
        return Err(ParseFailure::Invalid);
    }
    let length = u64::from(synchsafe(&header[6..10])?) + header.len() as u64;
    if length > MAX_ALLOCATION as u64 || length > end.saturating_sub(start) {
        return Err(ParseFailure::Limit);
    }
    reader
        .seek(SeekFrom::Start(start))
        .map_err(|_| ParseFailure::Invalid)?;
    preflight_id3(reader)?;
    reader
        .seek(SeekFrom::Start(start))
        .map_err(|_| ParseFailure::Invalid)?;
    let native = id3::Tag::read_from2(reader.take(length)).map_err(|_| ParseFailure::Invalid)?;
    let mut tag = Tag::new(TagType::Id3v2);
    for frame in native.frames() {
        let (key, value) = match frame.content() {
            Content::Text(text) => (ItemKey::from_key(TagType::Id3v2, frame.id()), text.as_str()),
            Content::ExtendedText(text) => (
                ItemKey::from_key(TagType::Id3v2, &text.description),
                text.value.as_str(),
            ),
            Content::UniqueFileIdentifier(identifier)
                if identifier.owner_identifier == "http://musicbrainz.org" =>
            {
                (
                    Some(ItemKey::MusicBrainzRecordingId),
                    std::str::from_utf8(&identifier.identifier)
                        .map_err(|_| ParseFailure::Invalid)?,
                )
            }
            _ => continue,
        };
        if let Some(key) = key {
            for value in value.split('\0').filter(|value| !value.is_empty()) {
                tag.push(TagItem::new(key, ItemValue::Text(value.to_owned())));
            }
        }
    }
    Ok(tag)
}

fn position_issues(position: &AudioPosition) -> (bool, bool) {
    (
        position.numbers.len() > 1 || position.totals.len() > 1,
        position
            .numbers
            .iter()
            .any(|number| position.totals.iter().any(|total| number > total)),
    )
}

fn identity_values(
    evidence: &mut AudioEvidence,
    key: AudioTagKey,
    values: &HashSet<String>,
) -> Option<Vec<String>> {
    if !matches!(
        key,
        AudioTagKey::RecordingId
            | AudioTagKey::ReleaseTrackId
            | AudioTagKey::ReleaseId
            | AudioTagKey::ReleaseGroupId
    ) {
        return None;
    }
    let mut ids = Vec::new();
    for value in values {
        match uuid::Uuid::parse_str(value) {
            Ok(id) if !id.is_nil() => ids.push(id.to_string()),
            _ => warning(evidence, AudioWarningCode::InvalidId, Some(key)),
        }
    }
    ids.sort();
    ids.dedup();
    match key {
        AudioTagKey::RecordingId => evidence.identity.recording_ids = ids.clone(),
        AudioTagKey::ReleaseTrackId => evidence.identity.release_track_ids = ids.clone(),
        AudioTagKey::ReleaseId => evidence.identity.release_ids = ids.clone(),
        AudioTagKey::ReleaseGroupId => evidence.identity.release_group_ids = ids.clone(),
        _ => unreachable!(),
    }
    Some(ids)
}

fn is_number(key: AudioTagKey) -> bool {
    matches!(
        key,
        AudioTagKey::TrackNumber
            | AudioTagKey::TrackTotal
            | AudioTagKey::DiscNumber
            | AudioTagKey::DiscTotal
    )
}

fn valid_number(value: &str) -> bool {
    let mut parts = value.split('/');
    let valid = |part: &str| {
        part.parse::<u32>()
            .is_ok_and(|number| (1..=100_000).contains(&number))
    };
    parts.next().is_some_and(valid) && parts.next().is_none_or(valid) && parts.next().is_none()
}

fn is_single_value(key: AudioTagKey) -> bool {
    matches!(
        key,
        AudioTagKey::Title
            | AudioTagKey::Album
            | AudioTagKey::Date
            | AudioTagKey::OriginalDate
            | AudioTagKey::Version
    )
}

fn record_position(evidence: &mut AudioEvidence, key: AudioTagKey, values: &HashSet<String>) {
    let position = if matches!(key, AudioTagKey::TrackNumber | AudioTagKey::TrackTotal) {
        &mut evidence.track
    } else {
        &mut evidence.disc
    };
    let total_only = matches!(key, AudioTagKey::TrackTotal | AudioTagKey::DiscTotal);
    for value in values.iter().filter(|value| valid_number(value)) {
        let mut parts = value.split('/').filter_map(|part| part.parse::<u32>().ok());
        if let Some(first) = parts.next() {
            if total_only {
                position.totals.push(first);
            } else {
                position.numbers.push(first);
            }
        }
        if let Some(total) = parts.next() {
            position.totals.push(total);
        }
    }
    position.numbers.sort_unstable();
    position.numbers.dedup();
    position.totals.sort_unstable();
    position.totals.dedup();
}

#[cfg(test)]
#[path = "../../../tests/unit/music/audio/probe.rs"]
mod tests;
