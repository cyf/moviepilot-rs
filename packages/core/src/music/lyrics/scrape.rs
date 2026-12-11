//! Remote lyrics scrape into same-stem local sidecar companions.

use super::{lookup, LyricsSources, MusicLyrics, MusicLyricsQuery};
use crate::{
    library::{checked_file, path_key},
    models::LibraryAvailability,
    music::{audio::*, library::MusicLibraryFile},
    AppError, Engine, Result,
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::LazyLock,
};
use ts_rs::TS;

const MAX_SIDECAR: u64 = 2 * 1024 * 1024;
const MAX_BATCH: usize = 50;
const BATCH_ITEM_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);
static LRC_MARKER: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"(?:\[(?:\d+:|[A-Za-z][\w-]*:)[^\]\r\n]*\]|<\d+:\d{2}(?:[.:]\d+)?>)")
        .expect("static LRC marker pattern")
});

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum MusicLyricsPolicy {
    Skip,
    MissingOnly,
    Overwrite,
    #[default]
    Upgrade,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicLyricsScrapeRequest {
    pub audio_path: String,
    pub query: MusicLyricsQuery,
    #[serde(default)]
    pub policy: MusicLyricsPolicy,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicLyricsScrapeResult {
    pub status: String,
    pub path: Option<String>,
    pub lyrics: Option<MusicLyrics>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicLyricsBatchItem {
    pub file_id: String,
    pub status: String,
    pub path: Option<String>,
    pub error_code: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicLyricsBatchResult {
    pub items: Vec<MusicLyricsBatchItem>,
    pub saved: u32,
    pub failed: u32,
}

impl MusicLyrics {
    fn sidecar(&self) -> Option<(&'static str, &str)> {
        [
            (".lrc", self.synced_lyrics.as_deref()),
            (".txt", self.plain_lyrics.as_deref()),
            (".lyricsfile.yaml", self.lyricsfile.as_deref()),
        ]
        .into_iter()
        .find_map(|(suffix, content)| {
            content
                .filter(|value| !value.is_empty())
                .map(|value| (suffix, value))
        })
    }

    pub fn extension(&self) -> Option<&'static str> {
        self.sidecar().map(|(suffix, _)| suffix)
    }

    pub(crate) fn quality_rank(&self) -> u32 {
        if self
            .lyricsfile
            .as_ref()
            .is_some_and(|value| !value.is_empty())
        {
            return 4;
        }
        match self.sidecar() {
            Some((".lrc", _)) => 3,
            Some((".txt", _)) => 1,
            _ => 0,
        }
    }
}

pub(in crate::music) fn sidecar_quality(path: &Path) -> u32 {
    let name = path
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("");
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".lyricsfile.yaml") {
        4
    } else if lower.ends_with(".lrc") {
        3
    } else if lower.ends_with(".txt") {
        1
    } else {
        0
    }
}

fn find_existing(audio: &Path) -> Result<Option<PathBuf>> {
    let parent = audio
        .parent()
        .ok_or_else(|| AppError::new("validation", "Audio path has no parent directory."))?;
    let stem = audio
        .file_stem()
        .ok_or_else(|| AppError::new("validation", "Audio path has no file name."))?;
    let stem = stem.to_string_lossy();
    let mut best: Option<(u32, PathBuf)> = None;
    for suffix in [".lrc", ".txt", ".lyricsfile.yaml"] {
        let expected = format!("{stem}{suffix}");
        let mut matches = Vec::new();
        for item in fs::read_dir(parent)? {
            let item = item?;
            if item
                .file_name()
                .to_string_lossy()
                .eq_ignore_ascii_case(&expected)
            {
                matches.push(item.path());
            }
        }
        if matches.len() > 1 {
            return Err(AppError::new(
                "lyrics_sidecar",
                "Competing lyric basenames prevent a safe scrape write.",
            ));
        }
        if let Some(path) = matches.pop() {
            let meta = fs::symlink_metadata(&path)?;
            if meta.file_type().is_symlink() || !meta.is_file() || meta.len() > MAX_SIDECAR {
                continue;
            }
            let quality = sidecar_quality(&path);
            if best.as_ref().is_none_or(|(current, _)| quality > *current) {
                best = Some((quality, path));
            }
        }
    }
    Ok(best.map(|(_, path)| path))
}

fn write_atomic(path: &Path, content: &str) -> Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| AppError::new("validation", "Sidecar path has no parent directory."))?;
    let body = format!("{}\n", content.trim_end());
    if body.len() as u64 > MAX_SIDECAR {
        return Err(AppError::new(
            "lyrics_sidecar",
            "Remote lyrics exceeded the sidecar size limit.",
        ));
    }
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o666));
    }
    let mut temporary = builder.prefix(".lyrics-").tempfile_in(parent)?;
    temporary.write_all(body.as_bytes())?;
    temporary.persist(path).map_err(|error| error.error)?;
    Ok(())
}

fn simplify_lyrics(content: &str) -> String {
    let mut simplified = String::with_capacity(content.len());
    let mut start = 0;
    for marker in LRC_MARKER.find_iter(content) {
        simplified.push_str(&zhconv::zhconv(
            &content[start..marker.start()],
            zhconv::Variant::ZhHans,
        ));
        simplified.push_str(marker.as_str());
        start = marker.end();
    }
    simplified.push_str(&zhconv::zhconv(&content[start..], zhconv::Variant::ZhHans));
    simplified
}

fn remove_alternates(audio: &Path, keep: &Path) -> Result<()> {
    let parent = audio
        .parent()
        .ok_or_else(|| AppError::new("validation", "Audio path has no parent directory."))?;
    let stem = audio
        .file_stem()
        .ok_or_else(|| AppError::new("validation", "Audio path has no file name."))?
        .to_string_lossy();
    let keep_key = path_key(keep);
    for suffix in [".lrc", ".txt"] {
        let expected = format!("{stem}{suffix}");
        for item in fs::read_dir(parent)? {
            let item = item?;
            if !item
                .file_name()
                .to_string_lossy()
                .eq_ignore_ascii_case(&expected)
            {
                continue;
            }
            let path = item.path();
            let key = path_key(&path);
            if key == keep_key {
                continue;
            }
            let meta = fs::symlink_metadata(&path)?;
            if meta.file_type().is_symlink() || !meta.is_file() {
                continue;
            }
            fs::remove_file(&path)?;
        }
    }
    Ok(())
}

fn authorize_audio(engine: &Engine, raw: &str) -> Result<PathBuf> {
    let settings = engine.settings()?;
    let path = PathBuf::from(raw.trim());
    if !path.is_absolute() {
        return Err(AppError::new(
            "validation",
            "Enter an absolute audio path for lyrics scraping.",
        ));
    }
    let mut roots = Vec::new();
    if !settings.library_path.trim().is_empty() {
        roots.push(PathBuf::from(settings.library_path.trim()));
    }
    if let Some(download) = settings
        .download_directory
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        roots.push(PathBuf::from(download));
    }
    let music_state = engine
        .db
        .get::<serde_json::Value>("music_library_state", "current")?;
    if let Some(root) = music_state
        .as_ref()
        .and_then(|state| state.pointer("/report/root"))
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        roots.push(PathBuf::from(root));
    }
    if roots.is_empty() {
        return Err(AppError::new(
            "configuration",
            "Configure a library or download directory before scraping lyrics.",
        ));
    }
    let mut last = AppError::new("unsafe_path", "Audio is outside authorized directories.");
    for root in roots {
        let Ok(root) = fs::canonicalize(&root) else {
            continue;
        };
        match checked_file(&root, &path) {
            Ok(value) => {
                let meta = fs::symlink_metadata(&value)?;
                if meta.file_type().is_symlink() || !meta.is_file() {
                    return Err(AppError::new(
                        "validation",
                        "Lyrics scrape requires a regular audio file.",
                    ));
                }
                return Ok(value);
            }
            Err(error) => last = error,
        }
    }
    Err(last)
}

fn result(
    status: &str,
    path: Option<PathBuf>,
    lyrics: Option<MusicLyrics>,
) -> MusicLyricsScrapeResult {
    MusicLyricsScrapeResult {
        status: status.into(),
        path: path.map(|value| value.to_string_lossy().into_owned()),
        lyrics,
    }
}

impl Engine {
    pub async fn scrape_music_library_lyrics_batch(
        &self,
        file_ids: Vec<String>,
        policy: MusicLyricsPolicy,
    ) -> Result<MusicLyricsBatchResult> {
        if file_ids.is_empty()
            || file_ids.len() > MAX_BATCH
            || file_ids
                .iter()
                .collect::<std::collections::HashSet<_>>()
                .len()
                != file_ids.len()
        {
            return Err(AppError::new(
                "music_lyrics_batch",
                "Select between 1 and 50 distinct inventoried audio files.",
            ));
        }
        let total = file_ids.len();
        let mut items = Vec::new();
        let mut saved = 0;
        let mut failed = 0;
        for (index, file_id) in file_ids.into_iter().enumerate() {
            let file = self
                .db
                .get::<MusicLibraryFile>("music_library_files", &file_id)?;
            let Some(file) = file.filter(|file| {
                file.availability == LibraryAvailability::Present
                    && file.evidence.properties.is_some()
            }) else {
                failed += 1;
                items.push(MusicLyricsBatchItem {
                    file_id,
                    status: "unavailable".into(),
                    path: None,
                    error_code: Some("music_lyrics_unavailable".into()),
                });
                continue;
            };
            let query = lyrics_query(&file);
            if query.title.trim().is_empty() || query.artist.trim().is_empty() {
                failed += 1;
                items.push(MusicLyricsBatchItem {
                    file_id,
                    status: "missing_query".into(),
                    path: None,
                    error_code: Some("music_lyrics_query".into()),
                });
                continue;
            }
            let request = MusicLyricsScrapeRequest {
                audio_path: file.path,
                query,
                policy,
            };
            match tokio::time::timeout(BATCH_ITEM_TIMEOUT, self.scrape_music_lyrics(request)).await
            {
                Ok(Ok(result)) => {
                    if matches!(result.status.as_str(), "saved" | "upgraded") {
                        saved += 1;
                    }
                    items.push(MusicLyricsBatchItem {
                        file_id,
                        status: result.status,
                        path: result.path,
                        error_code: None,
                    });
                }
                Ok(Err(error)) => {
                    failed += 1;
                    items.push(MusicLyricsBatchItem {
                        file_id,
                        status: "failed".into(),
                        path: None,
                        error_code: Some(error.code),
                    });
                }
                Err(_) => {
                    failed += 1;
                    items.push(MusicLyricsBatchItem {
                        file_id,
                        status: "timeout".into(),
                        path: None,
                        error_code: Some("lyrics_timeout".into()),
                    });
                }
            }
            if index + 1 < total {
                tokio::time::sleep(std::time::Duration::from_millis(250)).await;
            }
        }
        Ok(MusicLyricsBatchResult {
            items,
            saved,
            failed,
        })
    }

    pub async fn scrape_music_lyrics(
        &self,
        request: MusicLyricsScrapeRequest,
    ) -> Result<MusicLyricsScrapeResult> {
        if request.policy == MusicLyricsPolicy::Skip {
            return Ok(result("disabled", None, None));
        }
        let audio = authorize_audio(self, &request.audio_path)?;
        self.scrape_music_lyrics_at(audio, &request.query, request.policy, || Ok(()))
            .await
    }

    pub(in crate::music) async fn scrape_music_lyrics_at(
        &self,
        audio: PathBuf,
        query: &MusicLyricsQuery,
        policy: MusicLyricsPolicy,
        before_write: impl FnOnce() -> Result<()> + Send,
    ) -> Result<MusicLyricsScrapeResult> {
        if policy == MusicLyricsPolicy::Skip {
            return Ok(result("disabled", None, None));
        }
        let existing = find_existing(&audio)?;
        if existing.is_some() && policy == MusicLyricsPolicy::MissingOnly {
            return Ok(result("existing", existing, None));
        }
        query.validate()?;
        let signature = crate::service::source_signature(&audio)?;
        let settings = self.settings()?;
        let key = self.vault.get("theaudiodb_api_key").ok();
        let catalog_sources = self.active_music_catalog_sources()?;
        let source = audio.clone();
        let embedded = tokio::task::spawn_blocking(move || embedded_lyrics(&source))
            .await
            .ok()
            .and_then(|value| value.ok().flatten())
            .map(|text| {
                let synced = LRC_MARKER.find_iter(&text).any(|marker| {
                    marker
                        .as_str()
                        .as_bytes()
                        .get(1)
                        .is_some_and(u8::is_ascii_digit)
                });
                MusicLyrics {
                    provider: "embedded".into(),
                    provider_id: String::new(),
                    instrumental: false,
                    plain_lyrics: (!synced).then(|| text.clone()),
                    synced_lyrics: synced.then_some(text),
                    lyricsfile: None,
                    match_score: 100,
                }
            });
        let lookup = lookup(
            LyricsSources {
                lrclib_url: &settings.lrclib_url,
                amll_url: &settings.amll_url,
                theaudiodb_url: &settings.theaudiodb_url,
                theaudiodb_key: key.as_deref(),
                catalog_sources: &catalog_sources,
            },
            query,
        )
        .await;
        let lyrics = match (embedded, lookup) {
            (Some(local), Ok(remote)) => remote
                .lyrics
                .filter(|remote| {
                    !remote.instrumental && remote.quality_rank() > local.quality_rank()
                })
                .or(Some(local)),
            (Some(local), Err(_)) => Some(local),
            (None, Ok(remote)) => remote.lyrics,
            (None, Err(error)) => return Err(error),
        };
        let Some(lyrics) = lyrics else {
            return Ok(result("missing", existing, None));
        };
        if lyrics.instrumental {
            return Ok(result("instrumental", existing, Some(lyrics)));
        }
        let Some((extension, content)) = lyrics.sidecar() else {
            return Ok(result("missing", existing, Some(lyrics)));
        };
        let existing_quality = existing
            .as_ref()
            .map(|path| sidecar_quality(path))
            .unwrap_or(0);
        let incoming = lyrics.quality_rank();
        if existing_quality > incoming {
            return Ok(result("protected", existing, Some(lyrics)));
        }
        if existing.is_some()
            && existing_quality == incoming
            && policy != MusicLyricsPolicy::Overwrite
        {
            return Ok(result("existing", existing, Some(lyrics)));
        }
        if existing.is_some()
            && existing_quality < incoming
            && !matches!(
                policy,
                MusicLyricsPolicy::Upgrade | MusicLyricsPolicy::Overwrite
            )
        {
            return Ok(result("existing", existing, Some(lyrics)));
        }
        if signature != crate::service::source_signature(&audio)? {
            return Err(AppError::new(
                "source_changed",
                "The audio file changed during lyric lookup.",
            ));
        }
        let mut target = audio.clone();
        target.set_extension(extension.trim_start_matches('.'));
        before_write()?;
        if settings.music_lyrics_to_simplified && matches!(extension, ".lrc" | ".txt") {
            write_atomic(&target, &simplify_lyrics(content))?;
        } else {
            write_atomic(&target, content)?;
        }
        if extension != ".lyricsfile.yaml" {
            if let Some(source) = lyrics
                .lyricsfile
                .as_deref()
                .filter(|source| !source.is_empty())
            {
                let path = audio.with_extension("lyricsfile.yaml");
                write_atomic(&path, source)?;
            }
        }
        if matches!(
            policy,
            MusicLyricsPolicy::Overwrite | MusicLyricsPolicy::Upgrade
        ) {
            remove_alternates(&audio, &target)?;
        }
        let status = if existing.is_some() && incoming > existing_quality {
            "upgraded"
        } else {
            "saved"
        };
        Ok(result(status, Some(target), Some(lyrics)))
    }
}

fn lyrics_query(file: &MusicLibraryFile) -> MusicLyricsQuery {
    let values = |key: AudioTagKey| {
        file.evidence
            .tags
            .iter()
            .filter(|tag| tag.key == key)
            .flat_map(|tag| tag.values.iter())
            .fold(Vec::<String>::new(), |mut values, value| {
                if !values.contains(value) {
                    values.push(value.clone());
                }
                values
            })
    };
    MusicLyricsQuery {
        title: values(AudioTagKey::Title)
            .into_iter()
            .next()
            .unwrap_or_default(),
        artist: values(AudioTagKey::Artists).join(" / "),
        album: values(AudioTagKey::Album)
            .into_iter()
            .next()
            .unwrap_or_default(),
        duration_seconds: file
            .evidence
            .properties
            .as_ref()
            .and_then(|properties| properties.duration_ms)
            .filter(|duration| duration.is_finite() && *duration > 0.0)
            .map(|duration| (duration / 1000.0).round() as u32),
        isrc: values(AudioTagKey::Isrc)
            .into_iter()
            .next()
            .unwrap_or_default(),
        version: values(AudioTagKey::Version)
            .into_iter()
            .next()
            .unwrap_or_default(),
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/music/lyrics/scrape.rs"]
mod tests;
