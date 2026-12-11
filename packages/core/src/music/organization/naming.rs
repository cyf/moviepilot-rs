use super::{failure, MusicOrganizationWarning, MusicOrganizationWarningCode};
use crate::{
    music::{
        audio::{AudioCodec, AudioContainer, AudioEvidence, AudioQuality, AudioTagKey},
        recognition::MusicFileBinding,
    },
    naming::safe_name,
    AppError, Result,
};
use minijinja::{context, Environment, UndefinedBehavior};
use std::{io::Write, path::Path};

pub const DEFAULT_MUSIC_NAMING_TEMPLATE: &str = "{{ album_artist }}/{{ album }}{% if year %} ({{ year }}){% endif %}/{% if total_discs > 1 %}Disc {{ disc_number }}/{% endif %}{{ track }} - {{ title }}{{ fileExt }}";
const VARIABLES: &[&str] = &[
    "album_artist",
    "artist",
    "artists",
    "album",
    "title",
    "name",
    "title_year",
    "type",
    "poster",
    "year",
    "original_year",
    "disc",
    "disc_number",
    "total_discs",
    "track",
    "track_number",
    "total_tracks",
    "audio_format",
    "audio_lossless",
    "audio_quality",
    "audio_specs",
    "bit_depth",
    "sample_rate",
    "sample_rate_khz",
    "bitrate",
    "bitrate_kbps",
    "duration",
    "isrc",
    "version",
    "fileExt",
    "original_name",
];

fn naming_error(message: impl Into<String>) -> AppError {
    AppError::new("music_naming_template", message)
}

struct Output(Vec<u8>);
impl Write for Output {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if self.0.len() + bytes.len() > 1024 {
            return Err(std::io::Error::other(
                "Music naming output exceeds 1024 bytes.",
            ));
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

pub(super) fn validate_path(value: &str) -> Result<()> {
    let invalid = || failure("music_naming_path");
    if value.is_empty()
        || value.len() > 1024
        || value.contains('\\')
        || value.split('/').count() > 12
    {
        return Err(invalid());
    }
    for component in value.split('/') {
        if component.is_empty()
            || component == "."
            || component == ".."
            || component.len() > 200
            || safe_name(component) != component
            || component.starts_with(".moviepilot-")
        {
            return Err(invalid());
        }
    }
    Ok(())
}

fn year(value: Option<&str>) -> String {
    value
        .and_then(|value| value.get(..4))
        .filter(|value| value.bytes().all(|v| v.is_ascii_digit()))
        .unwrap_or_default()
        .to_string()
}

pub(super) fn render(
    binding: &MusicFileBinding,
    source: &Path,
    evidence: &AudioEvidence,
    template: &str,
) -> Result<(String, Vec<MusicOrganizationWarning>)> {
    if template.is_empty() || template.len() > 4096 {
        return Err(naming_error(
            "Music naming templates must contain 1–4096 bytes.",
        ));
    }
    let mut env = Environment::new();
    env.set_undefined_behavior(UndefinedBehavior::Strict);
    env.set_recursion_limit(24);
    env.set_fuel(Some(10_000));
    let compiled = env
        .template_from_str(template)
        .map_err(|e| naming_error(e.to_string()))?;
    if compiled
        .undeclared_variables(false)
        .iter()
        .any(|v| !VARIABLES.contains(&v.as_str()) && !env.globals().any(|(key, _)| key == v))
    {
        return Err(naming_error(
            "The music naming template uses an unsupported variable.",
        ));
    }
    let candidate = &binding.candidate;
    let mut warnings = Vec::new();
    let mut warn = |code, message: &str| {
        warnings.push(MusicOrganizationWarning {
            code,
            path: Some(source.to_string_lossy().into_owned()),
            message: message.into(),
        })
    };
    let album_artist = candidate
        .release
        .artist_name
        .as_deref()
        .filter(|v| !v.trim().is_empty());
    if album_artist.is_none() {
        warn(MusicOrganizationWarningCode::MissingAlbumArtist, "Exact edition album artist is unknown; the release-group credit is shown as a naming fallback.");
    }
    let exact_year = year(candidate.release.date.as_deref());
    if exact_year.is_empty() {
        warn(
            MusicOrganizationWarningCode::UnknownYear,
            "Exact edition release year is unknown; original release-group year remains separate.",
        );
    }
    if candidate.release.disc_count.is_none() {
        warn(
            MusicOrganizationWarningCode::UnknownDiscCount,
            "Edition disc count is unknown; disc folders follow the known selected track number.",
        );
    }
    let disc = candidate.track.disc_number.max(1);
    let total_discs = candidate.release.disc_count.unwrap_or(disc).max(disc);
    let extension = source
        .extension()
        .and_then(|v| v.to_str())
        .ok_or_else(|| failure("music_naming_path"))?
        .to_string();
    if extension.is_empty() || !extension.bytes().all(|c| c.is_ascii_alphanumeric()) {
        return Err(failure("music_naming_path"));
    }
    let artists: Vec<_> = candidate
        .track
        .artist_names
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .map(|name| safe_name(name))
        .collect();
    let metadata = candidate.track.metadata.as_ref();
    let audio = evidence.properties.as_ref();
    let audio_format = audio.map(|audio| match audio.codec {
        AudioCodec::Flac => "FLAC",
        AudioCodec::Mp3 => "MP3",
        AudioCodec::Aac => "AAC",
        AudioCodec::Alac => "ALAC",
        AudioCodec::Pcm if audio.container == AudioContainer::Wav => "WAV",
        AudioCodec::Pcm if audio.container == AudioContainer::Aiff => "AIFF",
        AudioCodec::Pcm => "PCM",
        AudioCodec::Vorbis => "VORBIS",
        AudioCodec::Opus => "OPUS",
        AudioCodec::Ape => "APE",
        AudioCodec::Dsd => "DSD",
    });
    let audio_quality = audio
        .and_then(|audio| audio.quality)
        .map(|quality| match quality {
            AudioQuality::Hires => "hires",
            AudioQuality::Lossless => "lossless",
            AudioQuality::Lossy => "lossy",
        });
    let bit_depth = audio.and_then(|audio| audio.bit_depth);
    let sample_rate = audio.and_then(|audio| audio.sample_rate);
    let sample_rate_khz = sample_rate.map(|rate| f64::from(rate) / 1000.0);
    let bitrate = audio.and_then(|audio| audio.bitrate_bps);
    let bitrate_kbps = bitrate.map(|rate| (f64::from(rate) / 1000.0).round_ties_even() as u32);
    let specs = [
        audio_format.map(str::to_owned),
        bit_depth.map(|depth| format!("{depth}-bit")),
        sample_rate_khz.map(|rate| format!("{rate} kHz")),
        bitrate_kbps.map(|rate| format!("{rate} kbps")),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ");
    let album = exact_year
        .is_empty()
        .then_some(candidate.release.title.as_str())
        .unwrap_or_else(|| {
            let suffix = format!(" ({exact_year})");
            candidate
                .release
                .title
                .strip_suffix(&suffix)
                .filter(|title| !title.is_empty())
                .unwrap_or(&candidate.release.title)
        });
    let version = evidence
        .tags
        .iter()
        .find(|tag| tag.key == AudioTagKey::Version)
        .and_then(|tag| tag.values.first())
        .map(|value| safe_name(value));
    let title = safe_name(&candidate.track.title);
    let title_year = if exact_year.is_empty() {
        title.clone()
    } else {
        format!("{title} ({exact_year})")
    };
    let poster = candidate
        .release
        .cover
        .as_deref()
        .or(candidate.album.cover.as_deref());
    let mut output = Output(Vec::new());
    compiled.render_captured_to(context! {
        album_artist => safe_name(album_artist.or_else(|| (!candidate.album.artist_name.trim().is_empty()).then_some(candidate.album.artist_name.as_str())).or_else(|| (!candidate.track.artist_name.trim().is_empty()).then_some(candidate.track.artist_name.as_str())).unwrap_or("Unknown Artist")),
        artist => safe_name(&candidate.track.artist_name),
        artists => artists,
        album => safe_name(album),
        title => &title, name => &title, title_year => title_year, type => "音乐",
        poster => poster.filter(|value| !value.is_empty()).map(safe_name),
        year => exact_year,
        original_year => year(candidate.album.release_date.as_deref()),
        disc => disc, disc_number => disc, total_discs => total_discs,
        track => format!("{:02}", candidate.track.position), track_number => candidate.track.position,
        total_tracks => metadata.and_then(|metadata| metadata.total_tracks).or(candidate.release.track_count),
        audio_format => audio_format, audio_lossless => audio.and_then(|audio| audio.lossless),
        audio_quality => audio_quality, audio_specs => specs,
        bit_depth => bit_depth, sample_rate => sample_rate, sample_rate_khz => sample_rate_khz,
        bitrate => bitrate, bitrate_kbps => bitrate_kbps,
        duration => audio.and_then(|audio| audio.duration_ms).map(|ms| ms / 1000.0).or(candidate.track.length_seconds.map(f64::from)),
        isrc => metadata.and_then(|metadata| metadata.isrcs.first()),
        version => version,
        fileExt => format!(".{extension}"),
        original_name => safe_name(source.file_stem().and_then(|v| v.to_str()).unwrap_or("Untitled")),
    }, &mut output).map_err(|e| naming_error(e.to_string()))?;
    let relative = String::from_utf8(output.0).map_err(|_| failure("music_naming_path"))?;
    validate_path(&relative)?;
    if Path::new(&relative).extension().and_then(|v| v.to_str()) != Some(extension.as_str()) {
        return Err(failure("music_naming_path"));
    }
    Ok((relative, warnings))
}
