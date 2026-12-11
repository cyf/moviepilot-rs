//! Bounded OpenSubtitles v1 search and download adapter.
use crate::storage_browser::{StorageFileDownloadRequest, StorageTransferTarget};
use crate::{
    library,
    models::{
        LibraryItem, Media, MetadataProviderKind, OrganizationFileKind, OrganizationPlan,
        PostprocessTask, ReleaseRecognition,
    },
    service::source_signature,
    AppError, Engine, Result,
};
use base64::Engine as _;
use flate2::read::GzDecoder;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    io::{Cursor, Read},
    path::{Path, PathBuf},
    sync::{atomic::AtomicBool, Arc},
};
use ts_rs::TS;
use zip::ZipArchive;

const API: &str = "https://api.opensubtitles.com/api/v1";
const MAX_RESULTS: u32 = 50;
const MAX_PROVIDER_JSON: usize = 4 * 1024 * 1024;
const MAX_BYTES: usize = 32 * 1024 * 1024;
const MAX_TRACKER_SUBTITLE_CANDIDATES: usize = 6;
pub(crate) const MAX_SITE_SUBTITLE_BYTES: usize = 8 * 1024 * 1024;
const SUBTITLE_EXTENSIONS: &[&str] = &[
    "srt", "ass", "ssa", "sup", "vtt", "sub", "idx", "smi", "sami", "ttml", "dfxp",
];

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct SubtitleResult {
    #[ts(type = "number")]
    pub file_id: u64,
    pub file_name: String,
    pub language: String,
    #[ts(type = "number")]
    pub downloads: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct SubtitleDownload {
    pub file_name: String,
    pub content_base64: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(tag = "provider", rename_all = "snake_case")]
pub enum LibrarySubtitleSource {
    OpenSubtitles {
        #[ts(type = "number")]
        file_id: u64,
    },
    Site {
        site_id: String,
        revision: String,
        #[ts(type = "number")]
        file_id: u64,
        file_name: String,
    },
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct SubtitleEpisodes {
    season: u32,
    episodes: Vec<u32>,
}

#[derive(PartialEq, Eq)]
struct SubtitleVideo {
    path: PathBuf,
    signature: String,
    root_identity: String,
    media_id: u32,
    provider: MetadataProviderKind,
    kind: String,
    episode_group: Option<String>,
    episode_order_revision: Option<String>,
    episodes: Option<SubtitleEpisodes>,
}

fn library_video(engine: &Engine, item_id: &str) -> Result<SubtitleVideo> {
    use crate::models::LibraryAvailability::{Present, Unchecked};
    let changed = || {
        AppError::new(
            "subtitle_video_changed",
            "Refresh the library and select the video again.",
        )
    };
    let item = engine
        .db
        .get::<LibraryItem>("library", item_id)?
        .ok_or_else(changed)?;
    if !matches!(item.availability, Present | Unchecked)
        || !library::supported(Path::new(&item.path))
    {
        return Err(changed());
    }
    let settings = engine.settings()?;
    let root = if item.location.is_some() {
        library::item_root(&settings, &item)?
    } else {
        library::trusted_root(&settings.library_path)?.0
    };
    let video = library::checked_file(&root, Path::new(&item.path)).map_err(|_| changed())?;
    let signature = source_signature(&video).map_err(|_| changed())?;
    let episodes = subtitle_episodes(engine, &item.media, item.recognition.as_ref())?;
    Ok(SubtitleVideo {
        path: video,
        signature,
        root_identity: library::root_identity(&root)?,
        media_id: item.media.id,
        provider: item.media.provider,
        kind: item.media.kind,
        episode_group: item.media.episode_group,
        episode_order_revision: item.media.episode_order_revision,
        episodes,
    })
}

fn subtitle_episodes(
    engine: &Engine,
    media: &Media,
    recognition: Option<&ReleaseRecognition>,
) -> Result<Option<SubtitleEpisodes>> {
    let Some((recognition, mut season)) =
        recognition.and_then(|value| value.season.map(|season| (value, season)))
    else {
        return Ok(None);
    };
    if media.kind != "tv"
        || recognition.season_conflict == Some(true)
        || recognition.episodes.is_empty()
    {
        return Ok(None);
    }
    let mut episodes = recognition.episodes.clone();
    episodes.sort_unstable();
    episodes.dedup();
    if let Some(group) = &media.episode_group {
        let Some(revision) = &media.episode_order_revision else {
            return Ok(None);
        };
        media.require_tmdb()?;
        let order = engine.saved_episode_group(media, group, revision)?;
        let Some(grouped) = order.seasons.iter().find(|value| value.season == season) else {
            return Ok(None);
        };
        let mut aired_season = None;
        for episode in &mut episodes {
            let Some(entry) = grouped
                .episodes
                .iter()
                .find(|entry| entry.episode.episode == *episode)
            else {
                return Ok(None);
            };
            if *aired_season.get_or_insert(entry.source_season) != entry.source_season {
                return Ok(None);
            }
            *episode = entry.source_episode;
        }
        season = aired_season.unwrap_or(season);
        episodes.sort_unstable();
    }
    Ok(Some(SubtitleEpisodes { season, episodes }))
}

pub(crate) fn site_subtitle_download(
    bytes: &[u8],
    name: &str,
    preferred_language: &str,
    episodes: Option<&SubtitleEpisodes>,
) -> Result<SubtitleDownload> {
    let (file_name, content) = materialize_subtitle(bytes, name, preferred_language, episodes)?;
    if content.len() > MAX_SITE_SUBTITLE_BYTES {
        return Err(AppError::new("subtitle_limit", "Subtitle exceeds 8 MiB."));
    }
    Ok(SubtitleDownload {
        file_name,
        content_base64: base64::engine::general_purpose::STANDARD.encode(content),
    })
}

fn invalid() -> AppError {
    AppError::new(
        "subtitle_provider",
        "OpenSubtitles returned an invalid response.",
    )
}

fn open_subtitle_results(body: &serde_json::Value) -> Result<Vec<SubtitleResult>> {
    let data = body["data"].as_array().ok_or_else(invalid)?;
    let mut seen = HashSet::new();
    Ok(data
        .iter()
        .filter_map(|entry| {
            let attrs = entry.get("attributes")?;
            Some((attrs, attrs["files"].as_array()?))
        })
        .flat_map(|(attrs, files)| {
            files.iter().filter_map(move |file| {
                let file_id = file["file_id"].as_u64().filter(|id| *id > 0)?;
                let file_name = file["file_name"].as_str()?.trim();
                if file_name.is_empty() {
                    return None;
                }
                Some(SubtitleResult {
                    file_id,
                    file_name: file_name.chars().take(255).collect(),
                    language: attrs["language"].as_str().unwrap_or_default().to_owned(),
                    downloads: attrs["download_count"].as_u64().unwrap_or_default(),
                })
            })
        })
        .filter(|result| seen.insert(result.file_id))
        .take(MAX_RESULTS as usize)
        .collect())
}

fn archive_error(message: &str) -> AppError {
    AppError::new("subtitle_archive", message)
}

fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path).trim()
}

fn extension(path: &str) -> Option<&str> {
    let name = file_name(path);
    name.rsplit_once('.')
        .filter(|(stem, extension)| !stem.is_empty() && !extension.is_empty())
        .map(|(_, extension)| extension)
}

pub(crate) fn subtitle_extension(name: &str) -> Option<&str> {
    extension(name).filter(|value| {
        SUBTITLE_EXTENSIONS
            .iter()
            .any(|known| known.eq_ignore_ascii_case(value))
    })
}

fn safe_file_name(name: &str, fallback: &str) -> String {
    let candidate = file_name(name);
    let chosen = if candidate.is_empty()
        || candidate == "."
        || candidate == ".."
        || candidate.len() > 255
        || candidate.contains(['/', '\\'])
    {
        fallback
    } else {
        candidate
    };
    if extension(chosen).is_none() {
        if let Some(ext) = extension(fallback) {
            return format!("{chosen}.{ext}");
        }
    }
    chosen.to_owned()
}

fn is_zip(bytes: &[u8]) -> bool {
    bytes.starts_with(b"PK\x03\x04")
        || bytes.starts_with(b"PK\x05\x06")
        || bytes.starts_with(b"PK\x07\x08")
}

fn is_gzip(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0x1f, 0x8b])
}

fn is_rar(bytes: &[u8]) -> bool {
    bytes.starts_with(b"Rar!\x1a\x07\x00") || bytes.starts_with(b"Rar!\x1a\x07\x01\x00")
}

fn language_hint(name: &str, language: &str) -> bool {
    use crate::organize::subtitle_tag;
    let language = language.trim();
    if language.is_empty() {
        return false;
    }
    let language = subtitle_tag(language).unwrap_or(language);
    let normalized = name.replace('_', "-");
    let mut tokens = normalized
        .split(|c: char| !c.is_alphanumeric() && c != '-')
        .filter(|token| !token.is_empty());
    tokens.any(|token| {
        subtitle_tag(token)
            .unwrap_or(token)
            .eq_ignore_ascii_case(language)
            || (subtitle_tag(token).is_none()
                && token.split('-').any(|part| {
                    subtitle_tag(part)
                        .unwrap_or(part)
                        .eq_ignore_ascii_case(language)
                }))
    })
}

fn subtitle_coordinates(name: &str) -> (Option<u32>, Vec<u32>, bool) {
    let name = name.replace('\\', "/");
    let path = Path::new(&name);
    let stem = match extension(&name).map(str::to_ascii_lowercase).as_deref() {
        Some("zip" | "gz" | "rar") => {
            let stem = path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or_default();
            stem.rsplit_once('.')
                .filter(|(_, suffix)| SUBTITLE_EXTENSIONS.contains(suffix))
                .map_or(stem, |(stem, _)| stem)
        }
        _ if subtitle_extension(&name).is_some() => path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or_default(),
        _ => file_name(&name),
    };
    let recognition = crate::recognize::recognize(stem);
    let season = recognition.season.or_else(|| {
        path.ancestors()
            .skip(1)
            .filter_map(|parent| parent.file_name()?.to_str())
            .find_map(crate::recognize::season_folder_number)
    });
    let mut episodes = if recognition.episodes.is_empty() {
        crate::recognize::standalone_episodes(stem).unwrap_or_default()
    } else {
        recognition.episodes
    };
    episodes.sort_unstable();
    episodes.dedup();
    (season, episodes, recognition.season_conflict == Some(true))
}

#[derive(Clone, Copy)]
enum SubtitleMatch<'a> {
    Any,
    Prefer(&'a SubtitleEpisodes),
    Require(&'a SubtitleEpisodes),
    Movie {
        stem: &'a str,
        source_stems: &'a HashMap<String, usize>,
    },
}

impl SubtitleMatch<'_> {
    fn requires_match(self) -> bool {
        matches!(self, Self::Require(_) | Self::Movie { .. })
    }

    fn matches_movie(self, name: &str) -> bool {
        let Self::Movie { stem, source_stems } = self else {
            return false;
        };
        let (full, untagged) = crate::organize::subtitle_video_stems(file_name(name));
        let full = full.to_lowercase();
        let untagged = untagged.to_lowercase();
        source_stems.get(stem) == Some(&1)
            && ((stem == full && (full == untagged || !source_stems.contains_key(&untagged)))
                || (stem == untagged && !source_stems.contains_key(&full)))
    }
}

fn pick_subtitle_member<'a>(
    members: &'a [(String, usize)],
    preferred_language: &str,
    matching: SubtitleMatch<'_>,
) -> Result<&'a (String, usize)> {
    let mut exact = Vec::new();
    let mut eligible = Vec::new();
    for member in members {
        if matches!(matching, SubtitleMatch::Movie { .. }) {
            if matching.matches_movie(&member.0) {
                exact.push(member);
            }
            continue;
        }
        if let SubtitleMatch::Prefer(target) | SubtitleMatch::Require(target) = matching {
            let (named_season, episodes, conflict) = subtitle_coordinates(&member.0);
            if conflict
                || named_season.is_some_and(|number| number != target.season)
                || (matching.requires_match() && named_season != Some(target.season))
            {
                continue;
            }
            if episodes == target.episodes {
                exact.push(member);
            }
            if !episodes.is_empty() {
                continue;
            }
        }
        eligible.push(member);
    }
    let candidates = if exact.is_empty() && !matching.requires_match() {
        eligible
    } else {
        exact
    };
    match candidates.as_slice() {
        [] => Err(archive_error(
            "The subtitle archive did not contain a supported subtitle file.",
        )),
        [one] => Ok(*one),
        many => {
            let mut by_language = many
                .iter()
                .copied()
                .filter(|(name, _)| language_hint(name, preferred_language));
            match (by_language.next(), by_language.next()) {
                (Some(one), None) => Ok(one),
                _ => Err(archive_error(
                    "The subtitle archive contains multiple subtitle files. Download a specific release or set a clearer default language.",
                )),
            }
        }
    }
}

fn extract_gzip(bytes: &[u8], archive_name: &str) -> Result<(String, Vec<u8>)> {
    let mut decoder = GzDecoder::new(bytes);
    let mut out = Vec::new();
    decoder
        .by_ref()
        .take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut out)
        .map_err(|_| archive_error("The gzip subtitle archive could not be read."))?;
    if out.len() > MAX_BYTES {
        return Err(AppError::new("subtitle_limit", "Subtitle exceeds 32 MiB."));
    }
    let stem = file_name(archive_name);
    let name = if subtitle_extension(stem).is_some() {
        safe_file_name(stem, "subtitle.srt")
    } else if let Some(stripped) = stem
        .strip_suffix(".gz")
        .or_else(|| stem.strip_suffix(".GZ"))
    {
        safe_file_name(stripped, "subtitle.srt")
    } else {
        "subtitle.srt".into()
    };
    if subtitle_extension(&name).is_none() {
        return Err(archive_error(
            "The gzip archive did not expand to a supported subtitle file.",
        ));
    }
    Ok((name, out))
}

fn extract_zip(
    bytes: &[u8],
    preferred_language: &str,
    matching: SubtitleMatch<'_>,
) -> Result<(String, Vec<u8>)> {
    let mut archive = ZipArchive::new(Cursor::new(bytes))
        .map_err(|_| archive_error("The zip subtitle archive is invalid."))?;
    if archive.len() > 256 {
        return Err(archive_error("The subtitle archive has too many entries."));
    }
    let mut members = Vec::new();
    for index in 0..archive.len() {
        let file = archive
            .by_index(index)
            .map_err(|_| archive_error("The zip subtitle archive could not be read."))?;
        if file.is_dir() {
            continue;
        }
        let raw_name = file
            .enclosed_name()
            .ok_or_else(|| archive_error("The zip subtitle archive contains an unsafe path."))?;
        let name = raw_name
            .to_str()
            .ok_or_else(|| archive_error("The zip subtitle archive contains an unsafe path."))?
            .to_owned();
        if subtitle_extension(&name).is_none() {
            continue;
        }
        if file.size() > MAX_BYTES as u64 {
            return Err(AppError::new("subtitle_limit", "Subtitle exceeds 32 MiB."));
        }
        members.push((name, index));
        if members.len() > 32 {
            return Err(archive_error(
                "The subtitle archive contains too many subtitle files.",
            ));
        }
    }
    let (name, index) = pick_subtitle_member(&members, preferred_language, matching)?;
    let mut out = Vec::new();
    archive
        .by_index(*index)
        .map_err(|_| archive_error("The zip subtitle archive could not be read."))?
        .take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut out)
        .map_err(|_| archive_error("The zip subtitle archive could not be read."))?;
    if out.len() > MAX_BYTES {
        return Err(AppError::new("subtitle_limit", "Subtitle exceeds 32 MiB."));
    }
    Ok((safe_file_name(name, "subtitle.srt"), out))
}

fn extract_rar(
    bytes: &[u8],
    preferred_language: &str,
    matching: SubtitleMatch<'_>,
) -> Result<(String, Vec<u8>)> {
    let mut limits = rar_reader::Limits::default();
    limits.max_memory = 64 * 1024 * 1024;
    limits.max_entry_size = MAX_BYTES as u64;
    limits.max_total_size = MAX_BYTES as u64;
    limits.max_entries = 256;
    limits.max_volumes = 1;
    limits.sfx_search = 0;
    let unreadable = || archive_error("The RAR subtitle archive could not be read.");
    let mut archive =
        rar_reader::Archive::with_limits(Cursor::new(bytes), limits).map_err(|_| unreadable())?;
    if archive.is_multi_volume() {
        return Err(unreadable());
    }
    let mut members = Vec::new();
    for (index, entry) in archive.entries().iter().enumerate() {
        if !entry.is_file() {
            continue;
        }
        let name = entry
            .sanitized_path()
            .map_err(|_| archive_error("The RAR subtitle archive contains an unsafe path."))?;
        if subtitle_extension(&name).is_none() {
            continue;
        }
        if entry.size > MAX_BYTES as u64 {
            return Err(AppError::new("subtitle_limit", "Subtitle exceeds 32 MiB."));
        }
        members.push((name, index));
        if members.len() > 32 {
            return Err(archive_error(
                "The subtitle archive contains too many subtitle files.",
            ));
        }
    }
    let (name, index) = pick_subtitle_member(&members, preferred_language, matching)?;
    let bytes = archive.extract_to_vec(*index).map_err(|_| unreadable())?;
    Ok((safe_file_name(name, "subtitle.srt"), bytes))
}

pub(crate) fn materialize_subtitle(
    bytes: &[u8],
    file_name: &str,
    preferred_language: &str,
    episodes: Option<&SubtitleEpisodes>,
) -> Result<(String, Vec<u8>)> {
    materialize(
        bytes,
        file_name,
        preferred_language,
        episodes.map_or(SubtitleMatch::Any, SubtitleMatch::Prefer),
    )
}

fn materialize(
    bytes: &[u8],
    file_name: &str,
    preferred_language: &str,
    matching: SubtitleMatch<'_>,
) -> Result<(String, Vec<u8>)> {
    if bytes.len() > MAX_BYTES {
        return Err(AppError::new("subtitle_limit", "Subtitle exceeds 32 MiB."));
    }
    if is_zip(bytes) || extension(file_name).is_some_and(|ext| ext.eq_ignore_ascii_case("zip")) {
        return extract_zip(bytes, preferred_language, matching);
    }
    if is_rar(bytes) || extension(file_name).is_some_and(|ext| ext.eq_ignore_ascii_case("rar")) {
        return extract_rar(bytes, preferred_language, matching);
    }
    if let SubtitleMatch::Require(target) = matching {
        let (named_season, episodes, conflict) = subtitle_coordinates(file_name);
        if conflict || named_season != Some(target.season) || episodes != target.episodes {
            return Err(archive_error(
                "The subtitle does not match the video's episodes.",
            ));
        }
    }
    let (name, bytes) = if is_gzip(bytes)
        || extension(file_name).is_some_and(|ext| ext.eq_ignore_ascii_case("gz"))
    {
        extract_gzip(bytes, file_name)?
    } else {
        (safe_file_name(file_name, "subtitle.srt"), bytes.to_vec())
    };
    if matches!(matching, SubtitleMatch::Movie { .. }) && !matching.matches_movie(&name) {
        return Err(archive_error(
            "The subtitle does not identify the movie file.",
        ));
    }
    if subtitle_extension(&name).is_none() {
        return Err(archive_error(
            "Downloaded content is not a supported subtitle file.",
        ));
    }
    Ok((name, bytes))
}

fn subtitle_language(language: Option<&str>) -> Result<&str> {
    let language = language.unwrap_or_default().trim();
    if language.len() > 16
        || !language
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    {
        return Err(AppError::new(
            "validation",
            "Choose a video and a valid subtitle language.",
        ));
    }
    Ok(language)
}

fn subtitle_bytes(download: &SubtitleDownload) -> Result<Vec<u8>> {
    base64::engine::general_purpose::STANDARD
        .decode(&download.content_base64)
        .map_err(|_| AppError::new("subtitle_response", "The subtitle could not be read."))
}

fn subtitle_search_filters(query: &str) -> Vec<(&'static str, String)> {
    static EPISODE_QUERY: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)^(.+?)\s+S([0-9]{1,2})(?:E([0-9]{1,3}))?$")
            .expect("valid season and episode pattern")
    });
    let query = query.trim();
    let coordinates = EPISODE_QUERY.captures(query).filter(|parts| {
        parts
            .get(3)
            .is_none_or(|episode| episode.as_str().bytes().any(|digit| digit != b'0'))
    });
    let title = coordinates
        .as_ref()
        .and_then(|parts| parts.get(1))
        .map_or(query, |title| title.as_str());
    let imdb = crate::search::imdb_title_id(title)
        .and_then(|id| id[2..].parse::<u64>().ok())
        .filter(|id| *id > 0);
    let mut filters = vec![match (imdb, coordinates.is_some()) {
        (Some(id), true) => ("parent_imdb_id", id.to_string()),
        (Some(id), false) => ("imdb_id", id.to_string()),
        (None, _) => ("query", title.to_owned()),
    }];
    if let Some(parts) = coordinates {
        filters.push(("type", "episode".into()));
        filters.push(("season_number", parts[2].into()));
        if let Some(episode) = parts.get(3) {
            filters.push(("episode_number", episode.as_str().into()));
        }
    }
    filters
}

fn tracker_subtitles_enabled(policy: &crate::models::PostprocessPolicy, kind: &str) -> bool {
    match kind {
        "movie" => policy.site_subtitles == Some(true),
        "tv" => policy.site_tv_subtitles == Some(true),
        _ => false,
    }
}

type RankedSubtitle<'a> = ((bool, bool), &'a SubtitleResult);
type TrackerPayload = (u64, (String, Vec<u8>));

fn tracker_candidates<'a>(
    candidates: &'a [SubtitleResult],
    preferred: &str,
    matching: SubtitleMatch<'_>,
) -> Vec<RankedSubtitle<'a>> {
    let mut ranked = candidates
        .iter()
        .filter_map(|candidate| {
            let exact = if let SubtitleMatch::Require(target) = matching {
                let (named_season, episodes, conflict) = subtitle_coordinates(&candidate.file_name);
                if conflict
                    || named_season.is_some_and(|value| value != target.season)
                    || (!episodes.is_empty() && episodes != target.episodes)
                {
                    return None;
                }
                episodes == target.episodes
            } else if matches!(matching, SubtitleMatch::Movie { .. }) {
                let exact = matching.matches_movie(&candidate.file_name);
                if !exact
                    && candidates.len() != 1
                    && !extension(&candidate.file_name).is_some_and(|ext| {
                        ["zip", "rar"]
                            .iter()
                            .any(|kind| ext.eq_ignore_ascii_case(kind))
                    })
                {
                    return None;
                }
                exact
            } else {
                false
            };
            let preferred = language_hint(&candidate.language, preferred)
                || language_hint(&candidate.file_name, preferred);
            Some(((exact, preferred), candidate))
        })
        .collect::<Vec<_>>();
    ranked.sort_by_key(|(rank, candidate)| (std::cmp::Reverse(*rank), candidate.file_id));
    if !matches!(matching, SubtitleMatch::Require(_)) {
        if matches!(ranked.as_slice(), [(first, _), (second, _), ..] if first == second) {
            ranked.clear();
        }
        ranked.truncate(1);
    }
    ranked
}

impl Engine {
    async fn match_tracker_subtitle<'a>(
        &self,
        source: &crate::sites::TrackerSubtitleSource,
        flag: &AtomicBool,
        ranked: &[RankedSubtitle<'a>],
        matching: SubtitleMatch<'_>,
        preferred: &str,
        payloads: &mut VecDeque<TrackerPayload>,
    ) -> Result<Option<(String, Vec<u8>, &'a SubtitleResult)>> {
        let mut remaining = MAX_TRACKER_SUBTITLE_CANDIDATES;
        for tier in ranked.chunk_by(|left, right| left.0 == right.0) {
            if tier.len() > remaining {
                break;
            }
            remaining -= tier.len();
            let mut found = None;
            let mut ambiguous = false;
            for &(_, candidate) in tier {
                let position = payloads.iter().position(|(id, _)| *id == candidate.file_id);
                let data = match position.and_then(|position| payloads.remove(position)) {
                    Some(data) => data,
                    None => (
                        candidate.file_id,
                        crate::postprocess::preview_cancellable(
                            flag,
                            self.fetch_tracker_subtitle(source, candidate.file_id),
                        )
                        .await?,
                    ),
                };
                let (_, (archive_name, archive_bytes)) = &data;
                let result = materialize(archive_bytes, archive_name, preferred, matching);
                if payloads.len() == MAX_TRACKER_SUBTITLE_CANDIDATES {
                    payloads.pop_front();
                }
                payloads.push_back(data);
                let (name, bytes) = match result {
                    Ok(file) => file,
                    Err(error) if error.code == "subtitle_archive" => continue,
                    Err(error) => return Err(error),
                };
                if bytes.len() > MAX_SITE_SUBTITLE_BYTES {
                    return Err(AppError::new("subtitle_limit", "Subtitle exceeds 8 MiB."));
                }
                let preferred_member = language_hint(&name, preferred);
                match &found {
                    Some((_, _, _, true)) if !preferred_member => {}
                    Some((_, _, _, previous)) if *previous == preferred_member => ambiguous = true,
                    _ => {
                        found = Some((name, bytes, candidate, preferred_member));
                        ambiguous = false;
                    }
                }
            }
            if ambiguous {
                return Ok(None);
            }
            if let Some((name, bytes, candidate, _)) = found {
                return Ok(Some((name, bytes, candidate)));
            }
        }
        Ok(None)
    }

    pub(crate) async fn attach_tracker_subtitles(
        self: &Arc<Self>,
        task: &crate::models::DownloadTask,
        record: &PostprocessTask,
        flag: &Arc<AtomicBool>,
    ) -> Result<()> {
        let Some(source) = self
            .db
            .get::<crate::sites::TrackerSubtitleSource>("download_subtitle_sources", &task.id)?
        else {
            return Ok(());
        };
        let plan = if task.library_item_ids.len() > 1 && record.policy.site_subtitles == Some(true)
        {
            record
                .organization_plan_id
                .as_deref()
                .map(|id| self.db.get::<OrganizationPlan>("postprocess_plans", id))
                .transpose()?
                .flatten()
        } else {
            None
        };
        let planned_movies = plan
            .iter()
            .flat_map(|plan| &plan.entries)
            .filter(|entry| entry.kind == OrganizationFileKind::Video)
            .filter_map(|entry| {
                let stem = Path::new(&entry.source).file_stem()?.to_str()?;
                Some((entry.destination.as_str(), stem.to_lowercase()))
            })
            .collect::<HashMap<_, _>>();
        let mut source_stems = HashMap::new();
        for stem in planned_movies.values() {
            *source_stems.entry(stem.clone()).or_insert(0) += 1;
        }
        let mut targets = Vec::new();
        for item_id in &task.library_item_ids {
            let Some(item) = self.db.get::<LibraryItem>("library", item_id)? else {
                continue;
            };
            if !tracker_subtitles_enabled(&record.policy, &item.media.kind)
                || crate::organize::bluray_root(Path::new(&item.path)).is_some()
            {
                continue;
            }
            let episodes = subtitle_episodes(self, &item.media, item.recognition.as_ref())?;
            if episodes.is_none() && item.media.kind != "movie" {
                continue;
            }
            targets.push((item, episodes));
        }
        if targets.is_empty() {
            return Ok(());
        }

        let preferred = self.settings()?.subtitle_default_language;
        let candidates =
            crate::postprocess::preview_cancellable(flag, self.tracker_subtitles(&source)).await?;
        let mut assignments = targets
            .iter()
            .filter_map(|(item, episodes)| {
                let matching = if let Some(episodes) = episodes {
                    SubtitleMatch::Require(episodes)
                } else if task.library_item_ids.len() == 1 {
                    SubtitleMatch::Any
                } else {
                    SubtitleMatch::Movie {
                        stem: planned_movies.get(item.path.as_str())?,
                        source_stems: &source_stems,
                    }
                };
                let ranked = tracker_candidates(&candidates, &preferred, matching);
                let first_id = ranked.first()?.1.file_id;
                Some((first_id, ranked, item, episodes, matching))
            })
            .collect::<Vec<_>>();
        assignments.sort_by_key(|(first_id, _, _, _, _)| *first_id);

        let mut payloads = VecDeque::new();
        for (_, ranked, item, episodes, matching) in assignments {
            let engine = self.clone();
            let read_id = item.id.clone();
            let expected =
                crate::db::run_blocking(move || library_video(&engine, &read_id)).await?;
            if &expected.episodes != episodes {
                continue;
            }
            let Some((file_name, bytes, candidate)) = self
                .match_tracker_subtitle(&source, flag, &ranked, matching, &preferred, &mut payloads)
                .await?
            else {
                continue;
            };
            let language = crate::organize::subtitle_tag(&candidate.language)
                .unwrap_or_default()
                .to_owned();
            let preferred = preferred.clone();
            let site = source.site.clone();
            let item_id = item.id.clone();
            let item = item.clone();
            let engine = self.clone();
            let flag = flag.clone();
            crate::db::run_blocking(move || {
                let _permit = engine
                    .organization_gate
                    .try_acquire()
                    .map_err(|_| AppError::new("busy", "Another library operation is running."))?;
                let _intake = crate::service::lock(&engine.intake_config_gate)?;
                let settings = engine.settings()?;
                if flag.load(std::sync::atomic::Ordering::Relaxed)
                    || !settings.postprocessing.enabled
                    || !tracker_subtitles_enabled(&settings.postprocessing, &item.media.kind)
                {
                    return Err(AppError::new(
                        "cancelled",
                        "Automatic subtitle download stopped.",
                    ));
                }
                if settings.subtitle_default_language != preferred {
                    return Err(AppError::new(
                        "postprocess_changed",
                        "Subtitle language changed. Review the processing settings.",
                    ));
                }
                let current = engine.db.get::<LibraryItem>("library", &item_id)?;
                if current.is_none_or(|current| {
                    current.media.id != item.media.id
                        || current.media.provider != item.media.provider
                        || current.media.kind != item.media.kind
                        || current
                            .recognition
                            .as_ref()
                            .map(|value| (value.season, &value.episodes))
                            != item
                                .recognition
                                .as_ref()
                                .map(|value| (value.season, &value.episodes))
                        || current.media.episode_group != item.media.episode_group
                        || current.media.episode_order_revision != item.media.episode_order_revision
                }) || library_video(&engine, &item_id)? != expected
                {
                    return Err(AppError::new(
                        "subtitle_video_changed",
                        "The organized video changed.",
                    ));
                }
                engine.validate_site_reference(&site)?;
                let path = expected
                    .path
                    .with_file_name(crate::organize::downloaded_sidecar_name(
                        &expected.path,
                        &file_name,
                        &language,
                        &preferred,
                    )?);
                match crate::scrape::write_exclusive(&path, &bytes) {
                    Ok(()) => engine.emit("library", "Subtitle saved"),
                    Err(error) if error.code == "collision" => {}
                    Err(error) => return Err(error),
                }
                Ok(())
            })
            .await?;
        }
        Ok(())
    }

    async fn fetch_library_subtitle(
        &self,
        source: LibrarySubtitleSource,
        language: &str,
        episode: Option<&SubtitleEpisodes>,
    ) -> Result<SubtitleDownload> {
        let language = (!language.is_empty()).then_some(language);
        match source {
            LibrarySubtitleSource::OpenSubtitles { file_id } => {
                self.download_subtitle_matching(file_id, language, episode)
                    .await
            }
            LibrarySubtitleSource::Site {
                site_id,
                revision,
                file_id,
                file_name,
            } => {
                self.download_site_subtitle_matching(
                    site_id, revision, file_id, &file_name, language, episode,
                )
                .await
            }
        }
    }

    pub async fn save_remote_library_subtitle(
        self: &Arc<Self>,
        file: StorageFileDownloadRequest,
        source: LibrarySubtitleSource,
        language: Option<String>,
    ) -> Result<String> {
        let language = subtitle_language(language.as_deref())?;
        let changed = || {
            AppError::new(
                "subtitle_video_changed",
                "Refresh the library and select the video again.",
            )
        };
        if !library::supported(Path::new(&file.path)) {
            return Err(changed());
        }
        let expected = self.saved_remote_library_file(&file)?.ok_or_else(changed)?;
        let media = expected.media.as_ref().ok_or_else(changed)?;
        if !self.storage_remote_roots()?.iter().any(|root| {
            root.id == file.root_id
                && root.revision == file.root_revision
                && root.available
                && !root.read_only
        }) {
            return Err(AppError::new(
                "storage_transfer_target",
                "Choose a writable storage connection.",
            ));
        }
        let episode = subtitle_episodes(self, media, Some(&expected.recognition))?;
        let download = self
            .fetch_library_subtitle(source, language, episode.as_ref())
            .await?;
        let _permit = self
            .organization_gate
            .try_acquire()
            .map_err(|_| AppError::new("busy", "Another library operation is running."))?;
        let current = self.saved_remote_library_file(&file)?.ok_or_else(changed)?;
        let matches = current.media.as_ref().is_some_and(|matched| {
            matched.id == media.id
                && matched.provider == media.provider
                && matched.kind == media.kind
                && matched.same_episode_order(media)
                && matched.episode_order_revision == media.episode_order_revision
                && current.recognition.season == expected.recognition.season
                && current.recognition.episodes == expected.recognition.episodes
                && current.recognition.season_conflict == expected.recognition.season_conflict
        });
        if !matches
            || self
                .verify_remote_library_files(vec![current])
                .await
                .is_empty()
        {
            return Err(changed());
        }
        let (directory, video) = file.path.rsplit_once('/').unwrap_or(("", &file.path));
        let target = StorageTransferTarget {
            root_id: file.root_id.clone(),
            root_revision: file.root_revision.clone(),
            directory: directory.into(),
            name: crate::organize::downloaded_sidecar_name(
                Path::new(video),
                &download.file_name,
                language,
                &self.settings()?.subtitle_default_language,
            )?,
        };
        let cancelled = AtomicBool::new(false);
        if self
            .sidecar_entry(&file, &target, &cancelled)
            .await?
            .is_some()
            || !self
                .create_remote_sidecar(&target, subtitle_bytes(&download)?, &cancelled)
                .await?
        {
            return Err(AppError::new(
                "collision",
                "A subtitle already exists beside this video.",
            ));
        }
        self.emit("library", "Subtitle saved");
        Ok(if directory.is_empty() {
            target.name
        } else {
            format!("{directory}/{}", target.name)
        })
    }

    pub async fn save_library_subtitle(
        self: &Arc<Self>,
        item_id: String,
        source: LibrarySubtitleSource,
        language: Option<String>,
    ) -> Result<String> {
        let language = subtitle_language(language.as_deref())?;
        if item_id.is_empty() || item_id.len() > 128 {
            return Err(AppError::new(
                "validation",
                "Choose a video and a valid subtitle language.",
            ));
        }
        let expected = {
            let engine = self.clone();
            let item_id = item_id.clone();
            crate::db::run_blocking(move || library_video(&engine, &item_id)).await?
        };
        let download = self
            .fetch_library_subtitle(source, language, expected.episodes.as_ref())
            .await?;
        let language = language.to_owned();
        let engine = self.clone();
        crate::db::run_blocking(move || {
            let _permit = engine
                .organization_gate
                .try_acquire()
                .map_err(|_| AppError::new("busy", "Another library operation is running."))?;
            let _intake = crate::service::lock(&engine.intake_config_gate)?;
            let video = &expected.path;
            let bytes = subtitle_bytes(&download)?;
            let name = crate::organize::downloaded_sidecar_name(
                video,
                &download.file_name,
                &language,
                &engine.settings()?.subtitle_default_language,
            )?;
            let path = video.with_file_name(name);
            if library_video(&engine, &item_id)? != expected {
                return Err(AppError::new(
                    "subtitle_video_changed",
                    "Refresh the library and select the video again.",
                ));
            }
            crate::scrape::write_exclusive(&path, &bytes)?;
            engine.emit("library", "Subtitle saved");
            Ok(path.to_string_lossy().into_owned())
        })
        .await
    }

    pub async fn search_subtitles(
        &self,
        query: &str,
        language: Option<&str>,
        page: u32,
    ) -> Result<Vec<SubtitleResult>> {
        if query.trim().is_empty() || query.len() > 200 || !(1..=20).contains(&page) {
            return Err(AppError::new(
                "validation",
                "Enter a subtitle search query and a page from 1 to 20.",
            ));
        }
        let key = self.vault.get("opensubtitles_key")?;
        let default_language = self.settings()?.subtitle_default_language;
        let language = language
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .or_else(|| {
                let value = default_language.trim();
                (!value.is_empty()).then_some(value)
            });
        let mut request = self
            .http
            .get(format!("{API}/subtitles"))
            .header("Api-Key", key)
            .header("User-Agent", "MoviePilotDesktop v0.1")
            .query(&[
                ("page", page.to_string().as_str()),
                ("order_by", "download_count"),
            ])
            .query(&subtitle_search_filters(query));
        if let Some(language) = language {
            if language.len() > 16 {
                return Err(AppError::new(
                    "validation",
                    "Subtitle language is too long.",
                ));
            }
            request = request.query(&[("languages", language)]);
        }
        let response = request.send().await?.error_for_status()?;
        let body = crate::metadata::bounded_bytes(response, MAX_PROVIDER_JSON).await?;
        open_subtitle_results(&serde_json::from_slice(&body).map_err(|_| invalid())?)
    }

    pub async fn download_subtitle(&self, file_id: u64) -> Result<SubtitleDownload> {
        self.download_subtitle_matching(file_id, None, None).await
    }

    async fn download_subtitle_matching(
        &self,
        file_id: u64,
        language: Option<&str>,
        episode: Option<&SubtitleEpisodes>,
    ) -> Result<SubtitleDownload> {
        if file_id == 0 {
            return Err(AppError::new(
                "validation",
                "Subtitle file ID must be positive.",
            ));
        }
        let key = self.vault.get("opensubtitles_key")?;
        let preferred_language = self.settings()?.subtitle_default_language;
        let response = self
            .http
            .post(format!("{API}/download"))
            .header("Api-Key", key)
            .header("User-Agent", "MoviePilotDesktop v0.1")
            .json(&serde_json::json!({"file_id": file_id}))
            .send()
            .await?
            .error_for_status()?;
        let body: serde_json::Value = response.json().await?;
        let link = body["link"].as_str().ok_or_else(invalid)?;
        let url = url::Url::parse(link).map_err(|_| invalid())?;
        if url.scheme() != "https"
            || !url.host_str().is_some_and(|host| {
                host == "opensubtitles.com" || host.ends_with(".opensubtitles.com")
            })
        {
            return Err(invalid());
        }
        let name = body["file_name"]
            .as_str()
            .filter(|name| !name.is_empty() && name.len() <= 255 && !name.contains(['/', '\\']))
            .unwrap_or("subtitle.srt")
            .to_owned();
        let bytes = self
            .http
            .get(url)
            .send()
            .await?
            .error_for_status()?
            .bytes()
            .await?;
        if bytes.len() > MAX_BYTES {
            return Err(AppError::new("subtitle_limit", "Subtitle exceeds 32 MiB."));
        }
        let (file_name, content) = materialize_subtitle(
            &bytes,
            &name,
            language.unwrap_or(preferred_language.trim()),
            episode,
        )?;
        Ok(SubtitleDownload {
            file_name,
            content_base64: base64::engine::general_purpose::STANDARD.encode(content),
        })
    }
}

#[cfg(test)]
#[path = "../tests/unit/subtitles.rs"]
mod tests;
