use super::{probe::ParseFailure, types::*};
use std::io::{Read, Seek, SeekFrom};

type Result<T> = std::result::Result<T, ParseFailure>;
type Metadata = Option<(u64, u64)>;

pub(in crate::music) fn probe<R: Read + Seek>(
    stream: &mut R,
    length: u64,
) -> Result<Option<(AudioProperties, Metadata)>> {
    if length < 4 {
        return Ok(None);
    }
    let magic = read::<4>(stream)?;
    stream.rewind().map_err(|_| ParseFailure::Invalid)?;
    match &magic {
        b"DSD " => dsf(stream, length).map(Some),
        b"FRM8" => dff(stream, length),
        _ => Ok(None),
    }
}

fn dsf<R: Read + Seek>(stream: &mut R, length: u64) -> Result<(AudioProperties, Metadata)> {
    let head = read::<28>(stream)?;
    if le64(&head[4..12]) != 28 || le64(&head[12..20]) != length {
        return Err(ParseFailure::Invalid);
    }
    let metadata = le64(&head[20..28]);
    let format = read::<52>(stream)?;
    if &format[..4] != b"fmt " || le64(&format[4..12]) != 52 || le32(&format[16..20]) != 0 {
        return Err(ParseFailure::Invalid);
    }
    let channels = le32(&format[24..28]);
    let sample_rate = le32(&format[28..32]);
    let samples = le64(&format[36..44]);
    let bits = le32(&format[32..36]);
    let data = read::<12>(stream)?;
    let end = 80_u64
        .checked_add(le64(&data[4..12]))
        .ok_or(ParseFailure::Invalid)?;
    let required = samples
        .div_ceil(8)
        .checked_mul(channels.into())
        .ok_or(ParseFailure::Invalid)?;
    if &data[..4] != b"data"
        || !matches!(bits, 1 | 8)
        || samples == 0
        || end > length
        || end.saturating_sub(92) < required
        || (metadata != 0 && !(end..length).contains(&metadata))
    {
        return Err(ParseFailure::Invalid);
    }
    Ok((
        properties(
            AudioContainer::Dsf,
            sample_rate,
            channels,
            samples as f64,
            None,
        )?,
        (metadata != 0).then_some((metadata, length)),
    ))
}

fn dff<R: Read + Seek>(stream: &mut R, length: u64) -> Result<Option<(AudioProperties, Metadata)>> {
    let header = read::<16>(stream)?;
    if &header[12..16] != b"DSD " {
        stream.rewind().map_err(|_| ParseFailure::Invalid)?;
        return Ok(None);
    }
    let end = 12_u64
        .checked_add(be64(&header[4..12]))
        .filter(|end| *end <= length)
        .ok_or(ParseFailure::Invalid)?;
    let mut properties_chunk = None;
    let mut audio = None;
    let mut dst = None;
    let mut tagged = None;
    walk(stream, 16, end, |stream, id, start, stop| {
        match id {
            b"PROP" if stop - start >= 4 && read::<4>(stream)? == *b"SND " => {
                let mut rate = None;
                let mut channels = None;
                walk(stream, start + 4, stop, |stream, id, start, stop| {
                    match id {
                        b"FS  " if stop - start == 4 => {
                            rate = Some(u32::from_be_bytes(read::<4>(stream)?))
                        }
                        b"CHNL" if stop - start >= 2 => {
                            channels = Some(u32::from(u16::from_be_bytes(read::<2>(stream)?)))
                        }
                        _ => {}
                    }
                    Ok(())
                })?;
                properties_chunk = rate.zip(channels);
            }
            b"DSD " => audio = Some(stop - start),
            b"DST " => walk(stream, start, stop, |stream, id, start, frame_end| {
                if id == b"FRTE" && frame_end - start == 6 {
                    let frames = u32::from_be_bytes(read::<4>(stream)?);
                    let frame_rate = u16::from_be_bytes(read::<2>(stream)?);
                    if frames != 0 && frame_rate != 0 {
                        dst = Some((f64::from(frames) / f64::from(frame_rate), stop - start));
                    }
                }
                Ok(())
            })?,
            b"ID3 " if tagged.is_none() => tagged = Some((start, stop)),
            b"ID3 " => return Err(ParseFailure::Invalid),
            _ => {}
        }
        Ok(())
    })?;
    let (rate, channels) = properties_chunk.ok_or(ParseFailure::Invalid)?;
    let (samples, compressed_rate) = match (audio, dst) {
        (Some(bytes), None) if bytes > 0 && channels > 0 => {
            (bytes as f64 * 8.0 / f64::from(channels), None)
        }
        (None, Some((seconds, bytes))) => (
            seconds * f64::from(rate),
            Some((bytes as f64 * 8.0 / seconds) as u32),
        ),
        _ => return Err(ParseFailure::Invalid),
    };
    Ok(Some((
        properties(
            AudioContainer::Dff,
            rate,
            channels,
            samples,
            compressed_rate,
        )?,
        tagged,
    )))
}

fn walk<R: Read + Seek>(
    stream: &mut R,
    mut offset: u64,
    end: u64,
    mut visit: impl FnMut(&mut R, &[u8; 4], u64, u64) -> Result<()>,
) -> Result<()> {
    while offset < end {
        let start = offset
            .checked_add(12)
            .filter(|start| *start <= end)
            .ok_or(ParseFailure::Invalid)?;
        stream
            .seek(SeekFrom::Start(offset))
            .map_err(|_| ParseFailure::Invalid)?;
        let id = read::<4>(stream)?;
        let length = u64::from_be_bytes(read::<8>(stream)?);
        let stop = start
            .checked_add(length)
            .filter(|stop| *stop <= end)
            .ok_or(ParseFailure::Invalid)?;
        visit(stream, &id, start, stop)?;
        offset = stop
            .checked_add(length % 2)
            .filter(|next| *next <= end)
            .ok_or(ParseFailure::Invalid)?;
    }
    Ok(())
}

fn properties(
    container: AudioContainer,
    rate: u32,
    channels: u32,
    samples: f64,
    bitrate: Option<u32>,
) -> Result<AudioProperties> {
    if !(1..=32).contains(&channels) || !(1_000_000..=100_000_000).contains(&rate) || samples <= 0.0
    {
        return Err(ParseFailure::Invalid);
    }
    Ok(AudioProperties {
        source: AudioEvidenceSource::Stream,
        container,
        codec: AudioCodec::Dsd,
        duration_ms: Some(samples * 1000.0 / f64::from(rate)),
        sample_rate: Some(rate),
        bit_depth: Some(1),
        bitrate_bps: bitrate.or_else(|| rate.checked_mul(channels)),
        channels: Some(channels as u8),
        lossless: Some(true),
        quality: Some(AudioQuality::Hires),
    })
}

fn read<const N: usize>(stream: &mut impl Read) -> Result<[u8; N]> {
    let mut data = [0; N];
    stream
        .read_exact(&mut data)
        .map_err(|_| ParseFailure::Invalid)?;
    Ok(data)
}

fn le32(bytes: &[u8]) -> u32 {
    u32::from_le_bytes(bytes.try_into().expect("four-byte DSF field"))
}

fn le64(bytes: &[u8]) -> u64 {
    u64::from_le_bytes(bytes.try_into().expect("eight-byte DSF field"))
}

fn be64(bytes: &[u8]) -> u64 {
    u64::from_be_bytes(bytes.try_into().expect("eight-byte DSDIFF field"))
}
