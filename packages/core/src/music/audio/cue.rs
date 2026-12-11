//! Bounded CUE-sheet parsing for local evidence. Parsing never splits or rewrites audio.
use super::{AudioCue, AudioCueFile, AudioCueKind, AudioCueTrack};
use crate::{AppError, Result};
use std::{
    fs,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

const MAX_BYTES: u64 = 1024 * 1024;
const MAX_LINE_BYTES: usize = 8192;
const MAX_LINES: usize = 20_000;
const MAX_FILES: usize = 128;
const MAX_TRACKS: usize = 512;

fn invalid() -> AppError {
    AppError::new(
        "cue_invalid",
        "The CUE sheet is malformed or has an unsupported structure.",
    )
}

fn limit() -> AppError {
    AppError::new(
        "cue_limit",
        "The CUE sheet exceeds the 1 MiB, 128-file, 512-track or line limits.",
    )
}

fn cancelled(flag: &AtomicBool) -> Result<()> {
    if flag.load(Ordering::Relaxed) {
        Err(AppError::new("cancelled", "CUE parsing was cancelled."))
    } else {
        Ok(())
    }
}

fn tokens(line: &str) -> Result<Vec<String>> {
    let mut values = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut escaped = false;
    for character in line.chars() {
        if escaped {
            current.push(character);
            escaped = false;
        } else if quoted && character == '\\' {
            escaped = true;
        } else if character == '"' {
            quoted = !quoted;
        } else if character.is_whitespace() && !quoted {
            if !current.is_empty() {
                values.push(std::mem::take(&mut current));
            }
        } else {
            current.push(character);
        }
    }
    if quoted || escaped {
        return Err(invalid());
    }
    if !current.is_empty() {
        values.push(current);
    }
    Ok(values)
}

fn safe_file(value: &str) -> Result<String> {
    let normalized = value.replace('\\', "/");
    if normalized.is_empty()
        || normalized.len() > 1024
        || normalized.starts_with('/')
        || normalized.chars().any(char::is_control)
        || normalized
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return Err(invalid());
    }
    Ok(normalized)
}

fn frame(value: &str) -> Result<u32> {
    let mut parts = value.split(':');
    let minutes = parts.next().and_then(|value| value.parse::<u32>().ok());
    let seconds = parts.next().and_then(|value| value.parse::<u32>().ok());
    let frames = parts.next().and_then(|value| value.parse::<u32>().ok());
    if parts.next().is_some()
        || minutes.is_none()
        || seconds.is_none()
        || frames.is_none()
        || seconds.is_some_and(|value| value > 59)
        || frames.is_some_and(|value| value > 74)
    {
        return Err(invalid());
    }
    minutes
        .unwrap()
        .checked_mul(60 * 75)
        .and_then(|value| {
            seconds
                .unwrap()
                .checked_mul(75)
                .and_then(|s| value.checked_add(s))
        })
        .and_then(|value| value.checked_add(frames.unwrap()))
        .ok_or_else(invalid)
}

#[derive(Default)]
struct TrackBuilder {
    number: u32,
    title: String,
    performer: Option<String>,
    file_index: u32,
    start: Option<u32>,
    pregap: Option<u32>,
    isrc: Option<String>,
}

impl TrackBuilder {
    fn finish(self) -> Result<AudioCueTrack> {
        let start_frames = self.start.or(self.pregap).ok_or_else(invalid)?;
        Ok(AudioCueTrack {
            number: self.number,
            title: if self.title.trim().is_empty() {
                format!("Track {:02}", self.number)
            } else {
                self.title.trim().to_owned()
            },
            performer: self.performer,
            file_index: self.file_index,
            start_frames,
            duration_frames: None,
            isrc: self.isrc,
        })
    }
}

pub fn parse_cue_bytes(_path: &Path, bytes: &[u8], flag: &AtomicBool) -> Result<AudioCue> {
    if bytes.len() as u64 > MAX_BYTES {
        return Err(limit());
    }
    let text = std::str::from_utf8(bytes).map_err(|_| invalid())?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut files = Vec::new();
    let mut tracks = Vec::new();
    let mut title = None;
    let mut performer = None;
    let mut current_file = None;
    let mut current = None::<TrackBuilder>;
    let mut seen_tracks = std::collections::HashSet::new();
    for (line_index, raw) in text.lines().enumerate() {
        cancelled(flag)?;
        if line_index >= MAX_LINES || raw.len() > MAX_LINE_BYTES {
            return Err(limit());
        }
        let line = raw.trim();
        if line.is_empty() || line.starts_with("REM ") {
            continue;
        }
        let values = tokens(line)?;
        let Some(command) = values.first() else {
            continue;
        };
        match command.to_ascii_uppercase().as_str() {
            "FILE" => {
                if let Some(track) = current.take() {
                    tracks.push(track.finish()?);
                }
                if files.len() >= MAX_FILES || values.len() < 2 {
                    return Err(if files.len() >= MAX_FILES {
                        limit()
                    } else {
                        invalid()
                    });
                }
                files.push(AudioCueFile {
                    name: safe_file(&values[1])?,
                    format: values
                        .get(2)
                        .map(|value| value.to_ascii_uppercase())
                        .unwrap_or_else(|| "WAVE".into()),
                });
                current_file = Some((files.len() - 1) as u32);
            }
            "TRACK" => {
                if let Some(track) = current.take() {
                    tracks.push(track.finish()?);
                }
                if tracks.len() >= MAX_TRACKS
                    || values.len() < 3
                    || !values[2].eq_ignore_ascii_case("AUDIO")
                {
                    return Err(if tracks.len() >= MAX_TRACKS {
                        limit()
                    } else {
                        invalid()
                    });
                }
                let number = values[1].parse::<u32>().map_err(|_| invalid())?;
                if number == 0 || !seen_tracks.insert(number) {
                    return Err(invalid());
                }
                current = Some(TrackBuilder {
                    number,
                    file_index: current_file.ok_or_else(invalid)?,
                    ..Default::default()
                });
            }
            "TITLE" => {
                let value = values.get(1).cloned().ok_or_else(invalid)?;
                if let Some(track) = current.as_mut() {
                    track.title = value;
                } else {
                    title = Some(value);
                }
            }
            "PERFORMER" => {
                let value = values.get(1).cloned().ok_or_else(invalid)?;
                if let Some(track) = current.as_mut() {
                    track.performer = Some(value);
                } else {
                    performer = Some(value);
                }
            }
            "ISRC" => {
                let value = values.get(1).cloned().ok_or_else(invalid)?;
                if value.len() > 32 {
                    return Err(invalid());
                }
                current.as_mut().ok_or_else(invalid)?.isrc = Some(value);
            }
            "INDEX" => {
                let track = current.as_mut().ok_or_else(invalid)?;
                let number = values.get(1).and_then(|value| value.parse::<u32>().ok());
                let offset = values.get(2).map(|value| frame(value)).transpose()?;
                match (number, offset) {
                    (Some(1), Some(value)) => track.start = Some(value),
                    (Some(0), Some(value)) => track.pregap = Some(value),
                    _ => return Err(invalid()),
                }
            }
            "CATALOG" | "CDTEXTFILE" | "FLAGS" | "SONGWRITER" | "PREGAP" | "POSTGAP" => {}
            _ if command.eq_ignore_ascii_case("REM") => {}
            _ => {}
        }
    }
    if let Some(track) = current {
        tracks.push(track.finish()?);
    }
    if files.is_empty() || tracks.is_empty() {
        return Err(invalid());
    }
    for index in 0..tracks.len() {
        let Some(next) = tracks.get(index + 1) else {
            continue;
        };
        if next.file_index == tracks[index].file_index {
            let duration = next
                .start_frames
                .checked_sub(tracks[index].start_frames)
                .filter(|value| *value > 0)
                .ok_or_else(invalid)?;
            tracks[index].duration_frames = Some(duration);
        }
    }
    Ok(AudioCue {
        kind: if files.len() == 1 && tracks.len() > 1 {
            AudioCueKind::Image
        } else {
            AudioCueKind::Tracks
        },
        title,
        performer,
        files,
        tracks,
    })
}

pub fn parse_cue_file(path: &Path, flag: &AtomicBool) -> Result<AudioCue> {
    let metadata = fs::metadata(path)?;
    if !metadata.is_file() || metadata.len() > MAX_BYTES {
        return Err(limit());
    }
    let bytes = fs::read(path)?;
    parse_cue_bytes(path, &bytes, flag)
}
