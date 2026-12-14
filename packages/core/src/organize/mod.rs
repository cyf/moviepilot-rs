use crate::{library::nfo::TvHints, models::*, AppError, Result};
mod bluray;
pub(crate) mod download_history;
pub(crate) mod exclusions;
mod subtitles;
pub(crate) use bluray::{recognition_name, stream_root as bluray_root};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};
pub(crate) use subtitles::{
    audio_track, downloaded_sidecar_name, subtitle_folder, subtitle_video_stems,
    supported as supported_subtitle, tag as subtitle_tag, workflow_sidecar_name,
    workflow_sidecar_suffix,
};

pub(crate) fn supported_sidecar(path: &Path) -> bool {
    supported_subtitle(path) || audio_track(path)
}

pub(crate) fn bluray_files(root: &Path) -> Result<Vec<PathBuf>> {
    subtitles::Inventory::disc_files(root)
}

pub(crate) struct MovieNaming {
    pub media: Media,
    pub classification: Option<ClassificationSnapshot>,
    pub catalog: Option<crate::naming::NamingCatalog>,
}

pub(crate) fn movie_files(
    source: &Path,
    torrent_files: Option<&HashMap<String, bool>>,
    exclusions: &[fancy_regex::Regex],
) -> Result<Vec<PathBuf>> {
    let mut inventory = subtitles::Inventory::collect(source, true)?;
    inventory.restrict_torrent_files(torrent_files)?;
    let mut videos = Vec::new();
    for file in inventory.selected(source, torrent_files) {
        if !exclusions::blocked(exclusions, &file.to_string_lossy())? {
            videos.push(file);
        }
    }
    'discs: for disc in inventory.discs {
        if exclusions::blocked(exclusions, &disc.root.to_string_lossy())? {
            continue;
        }
        for file in &disc.files {
            if exclusions::blocked(exclusions, &file.to_string_lossy())? {
                continue 'discs;
            }
        }
        videos.push(disc.video);
    }
    Ok(videos)
}

pub(crate) fn recognize_movie_source(
    file: &Path,
    words: &crate::recognize::words::Words,
) -> Result<ReleaseRecognition> {
    let name = recognition_name(file);
    let mut recognized = words.recognize(name)?;
    if let Some((mut folder, auxiliary)) = movie_release_folder(file, words, &recognized)? {
        if auxiliary {
            recognized.title = std::mem::take(&mut folder.title);
            recognized.tmdb_ids = recognized.tmdb_ids.or(folder.tmdb_ids.take());
            if let Some(disc) = numbered_disc_label(name).or_else(|| disc_directory_number(file)) {
                recognized.part = Some(format!("CD{disc}"));
            }
        }
        recognized.year = recognized.year.or(folder.year);
        inherit_release_quality(&mut recognized, folder);
    }
    Ok(recognized)
}

fn movie_release_folder(
    file: &Path,
    words: &crate::recognize::words::Words,
    recognized: &ReleaseRecognition,
) -> Result<Option<(ReleaseRecognition, bool)>> {
    if bluray_root(file).is_some()
        || recognized.tmdb_tv == Some(true)
        || recognized.season_conflict == Some(true)
        || recognized.season.is_some()
        || !recognized.episodes.is_empty()
    {
        return Ok(None);
    }
    let name = recognition_name(file);
    let title = crate::recognize::normalized_title(&recognized.title);
    let disc_directory = disc_directory_number(file);
    for (depth, parent) in file.ancestors().skip(1).take(2).enumerate() {
        let Some(parent) = parent.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if depth == 0 && disc_directory.is_some() {
            continue;
        }
        let folder = words.recognize(parent)?;
        let at_release_root = depth == usize::from(disc_directory.is_some());
        let numbered_disc = (disc_directory.is_some() || numbered_disc_label(name).is_some())
            && !folder.title.is_empty()
            && (folder.year.is_some() || folder.tmdb_ids.is_some());
        let auxiliary = at_release_root
            && (numbered_disc
                || ((recognized.title.is_empty() || recognized.title == name)
                    && crate::recognize::auxiliary_filename_uses_parent(name, parent)));
        let same_title =
            !title.is_empty() && title == crate::recognize::normalized_title(&folder.title);
        let year_conflict = recognized
            .year
            .zip(folder.year)
            .is_some_and(|(file, folder)| file != folder);
        let identity_conflict = recognized
            .tmdb_ids
            .as_ref()
            .zip(folder.tmdb_ids.as_ref())
            .is_some_and(|(file, folder)| file != folder);
        if folder.tmdb_tv == Some(true)
            || folder.season_conflict == Some(true)
            || folder.season.is_some()
            || !folder.episodes.is_empty()
            || year_conflict
            || identity_conflict
            || !(auxiliary || same_title)
        {
            continue;
        }
        return Ok(Some((folder, auxiliary)));
    }
    Ok(None)
}

fn inherit_release_quality(recognized: &mut ReleaseRecognition, folder: ReleaseRecognition) {
    if recognized.resolution == 0 {
        recognized.resolution = folder.resolution;
    }
    if recognized.source == ReleaseSource::Unknown {
        recognized.source = folder.source;
    }
    recognized.effect = recognized.effect.take().or(folder.effect);
    recognized.release_group = recognized.release_group.take().or(folder.release_group);
    recognized.video_codec = recognized.video_codec.take().or(folder.video_codec);
    recognized.audio_codec = recognized.audio_codec.take().or(folder.audio_codec);
    recognized.web_source = recognized.web_source.take().or(folder.web_source);
    recognized.fps = recognized.fps.or(folder.fps);
}

pub(crate) fn apply_folder_quality(
    path: &Path,
    words: &crate::recognize::words::Words,
    media: &Media,
    recognition: &mut ReleaseRecognition,
) -> Result<()> {
    if media.kind == "tv" {
        return apply_tv_folder_quality(path, words, media, recognition);
    }
    if let Some((folder, _)) = movie_release_folder(path, words, recognition)?
        .filter(|(folder, _)| crate::recognize::matches_media_title(media, &folder.title))
    {
        inherit_release_quality(recognition, folder);
    }
    Ok(())
}

fn apply_tv_folder_quality(
    path: &Path,
    words: &crate::recognize::words::Words,
    media: &Media,
    recognition: &mut ReleaseRecognition,
) -> Result<()> {
    let Some(season) = recognition.season else {
        return Ok(());
    };
    if recognition.season_conflict == Some(true) || recognition.episodes.is_empty() {
        return Ok(());
    }
    for parent in path
        .ancestors()
        .skip(1)
        .take(2)
        .filter_map(|parent| parent.file_name()?.to_str())
    {
        let folder = words.recognize(parent)?;
        if folder.season == Some(season)
            && folder.season_conflict != Some(true)
            && folder.tmdb_tv != Some(false)
            && folder
                .tmdb_ids
                .as_deref()
                .is_none_or(|ids| ids == [media.id])
            && (folder.episodes.is_empty()
                || recognition
                    .episodes
                    .iter()
                    .all(|episode| folder.episodes.contains(episode)))
            && crate::recognize::matches_media_title(media, &folder.title)
        {
            inherit_release_quality(recognition, folder);
            break;
        }
    }
    Ok(())
}

fn recognize_source(
    source: &Path,
    file: &Path,
    words: &crate::recognize::words::Words,
    media: &Media,
) -> Result<ReleaseRecognition> {
    if media.kind != "tv" {
        return recognize_movie_source(file, words);
    }
    let name = recognition_name(file);
    let mut recognized = crate::recognize::recognize_in_season_folder(
        bluray_root(file).unwrap_or(file),
        name,
        words,
    )?;
    let numbered = crate::recognize::episode_numbers_only(name);
    let named_episode = recognized.season.is_none()
        && !recognized.episodes.is_empty()
        && crate::recognize::matches_media_title(media, &recognized.title);
    if numbered.is_some() || named_episode {
        for parent in file
            .ancestors()
            .skip(1)
            .take(2)
            .take_while(|parent| parent.starts_with(source))
            .filter_map(|parent| parent.file_name()?.to_str())
        {
            let folder = words.recognize(parent)?;
            if folder.season_conflict == Some(true) {
                recognized.season_conflict = Some(true);
                break;
            }
            if let Some(season) = folder.season.filter(|_| {
                crate::recognize::season_folder_number(parent).is_none()
                    && !folder.title.is_empty()
                    && (numbered.is_some()
                        || crate::recognize::matches_media_title(media, &folder.title))
            }) {
                if recognized.season.is_some_and(|existing| existing != season) {
                    recognized.season_conflict = Some(true);
                } else {
                    recognized.season = Some(season);
                    if let Some(episodes) = numbered {
                        recognized.episodes = episodes;
                        recognized.title = folder.title;
                    }
                }
                break;
            }
        }
    }
    Ok(recognized)
}

#[derive(Default)]
pub(crate) struct TvNaming {
    pub acquisition_season: Option<u32>,
    pub sidecars: HashMap<String, TvHints>,
}

impl TvNaming {
    fn apply(&self, file: &Path, media: &Media, recognized: &mut ReleaseRecognition) {
        if let Some((season, episodes)) = file
            .to_str()
            .and_then(|path| self.sidecars.get(path))
            .and_then(|hints| hints.coordinates.as_ref())
        {
            recognized.season = Some(*season);
            recognized.episodes.clone_from(episodes);
        } else if recognized.season.is_none()
            && recognized.season_conflict != Some(true)
            && !recognized.episodes.is_empty()
            && crate::recognize::matches_media_title(media, &recognized.title)
        {
            recognized.season = self.acquisition_season;
        }
    }
}

pub(crate) fn tv_nfo_matches(
    source: &Path,
    media: &Media,
    words: &crate::recognize::words::Words,
    torrent_files: Option<&HashMap<String, bool>>,
    exclusions: &[fancy_regex::Regex],
    minimum_video_bytes: u64,
) -> Result<HashMap<String, TvHints>> {
    let mut matches = HashMap::new();
    let mut budget = 0;
    for file in movie_files(source, torrent_files, exclusions)? {
        let recognized = recognize_source(source, &file, words, media)?;
        if recognized.season_conflict == Some(true)
            || (recognized.season.is_some() && !recognized.episodes.is_empty())
        {
            continue;
        }
        if bluray_root(&file).is_none()
            && ((source.is_dir() && unnumbered_tv_extra(&file, &recognized))
                || (minimum_video_bytes > 0 && fs::metadata(&file)?.len() <= minimum_video_bytes))
        {
            continue;
        }
        let hints = crate::postprocess::download_tv_evidence(source, &file, &mut budget)?;
        let Some((season, episodes)) = &hints.coordinates else {
            continue;
        };
        let known_show = hints.tmdb == Some(media.id)
            || hints.tmdb.is_none() && hints.tvdb.is_some() && hints.tvdb == media.facts.tvdb_id;
        if known_show
            && hints.episode_group.is_none()
            && recognized.season.is_none_or(|actual| actual == *season)
            && (recognized.episodes.is_empty() || &recognized.episodes == episodes)
        {
            matches.insert(file.to_string_lossy().into_owned(), hints);
        }
    }
    Ok(matches)
}

pub(crate) fn unnumbered_tv_extra(file: &Path, recognition: &ReleaseRecognition) -> bool {
    static EXTRA: std::sync::LazyLock<std::result::Result<regex::Regex, regex::Error>> =
        std::sync::LazyLock::new(|| {
            regex::Regex::new(
                r"(?ix)(?:^|[\s_.\-\[【(])(?:NCOP|NCED|OP|ED|MENU|PV|CM|TRAILER|TV[\s_.-]*SPOT|SP|OVA|OAD|EVENT|IV|INTERVIEW|LOGO|PRODUCER[\s_.-]*LOGO|BEHIND[\s_.-]*THE[\s_.-]*SCENES|FEATURETTE)[0-9]*(?:$|[\s_.\-\]】)])",
            )
        });
    recognition.episodes.is_empty()
        && recognition.season_conflict != Some(true)
        && file
            .file_stem()
            .and_then(|stem| stem.to_str())
            .is_some_and(|stem| EXTRA.as_ref().is_ok_and(|pattern| pattern.is_match(stem)))
}

pub(crate) fn video_seasons(
    source: &Path,
    media: &Media,
    words: &crate::recognize::words::Words,
    torrent_files: Option<&HashMap<String, bool>>,
    tv: &TvNaming,
) -> Result<Vec<u32>> {
    let mut seasons = std::collections::BTreeSet::new();
    let mut inventory = subtitles::Inventory::collect(source, true)?;
    inventory.restrict_torrent_files(torrent_files)?;
    let files = inventory.selected(source, torrent_files);
    for file in files
        .iter()
        .map(PathBuf::as_path)
        .chain(inventory.discs.iter().map(|disc| disc.video.as_path()))
    {
        let mut recognized = recognize_source(source, file, words, media)?;
        tv.apply(file, media, &mut recognized);
        if source.is_dir() && bluray_root(file).is_none() && unnumbered_tv_extra(file, &recognized)
        {
            continue;
        }
        if let Some(season) = recognized
            .season
            .or_else(|| (!recognized.episodes.is_empty()).then_some(1))
        {
            seasons.insert(season);
        }
    }
    Ok(seasons.into_iter().collect())
}
pub fn safe_name(name: &str) -> String {
    crate::naming::safe_name(name)
}
static DISC_NUMBER: std::sync::LazyLock<Option<regex::Regex>> = std::sync::LazyLock::new(|| {
    regex::Regex::new(
        r"(?i)(?:^|[^A-Za-z0-9])(?:disc|disk|dvd|cd)[\s._-]*0*(\d{1,3})(?:[^A-Za-z0-9]|$)",
    )
    .ok()
});

fn disc_number(value: &str) -> Option<u32> {
    let number = DISC_NUMBER
        .as_ref()?
        .captures(value)?
        .get(1)?
        .as_str()
        .parse()
        .ok()?;
    (1..=999).contains(&number).then_some(number)
}

fn numbered_disc_label(name: &str) -> Option<u32> {
    DISC_NUMBER
        .as_ref()?
        .find(name)
        .filter(|label| label.as_str() == name)
        .and_then(|_| disc_number(name))
}

fn disc_directory_number(video: &Path) -> Option<u32> {
    let directory = video.parent()?.file_name()?.to_str()?;
    let number = numbered_disc_label(directory)?;
    let stem = video.file_stem()?.to_str()?;
    let name = crate::recognize::normalized_title(stem);
    (matches!(name.as_str(), "movie" | "video" | "feature" | "main")
        || numbered_disc_label(stem) == Some(number))
    .then_some(number)
}

pub(crate) fn numbered_movie_disc(video: &Path, parent: &Path) -> bool {
    let (disc, name) = match bluray_root(video) {
        Some(disc) => (disc, disc.file_name()),
        None => (video, video.file_stem()),
    };
    (disc.parent() == Some(parent)
        && name
            .and_then(|name| name.to_str())
            .and_then(numbered_disc_label)
            .is_some())
        || (disc == video
            && video.parent().and_then(Path::parent) == Some(parent)
            && disc_directory_number(video).is_some())
}
fn season_disc(value: &str) -> Option<u32> {
    static SEASON_DISC: std::sync::LazyLock<Option<regex::Regex>> =
        std::sync::LazyLock::new(|| {
            regex::Regex::new(r"(?i)(?:^|[^A-Za-z0-9])S\d{1,3}D0*(\d{1,3})(?:[^A-Za-z0-9]|$)").ok()
        });
    let number = SEASON_DISC
        .as_ref()?
        .captures(value)?
        .get(1)?
        .as_str()
        .parse()
        .ok()?;
    (1..=999).contains(&number).then_some(number)
}
pub(crate) fn disc_folder(
    recognized: &ReleaseRecognition,
    file: &Path,
    source_directory: Option<&Path>,
) -> Option<String> {
    let from_part = recognized.part.as_deref().and_then(disc_number);
    let from_path = || {
        let mut names = Vec::new();
        if let Some(source) = source_directory {
            if let Some(name) = source.file_name() {
                names.push(name.to_string_lossy().into_owned());
            }
            if let Ok(relative) = file.strip_prefix(source) {
                if let Some(parent) = relative.parent() {
                    names.extend(parent.components().filter_map(|component| match component {
                        std::path::Component::Normal(name) => {
                            Some(name.to_string_lossy().into_owned())
                        }
                        _ => None,
                    }));
                }
            }
        }
        names
            .iter()
            .rev()
            .find_map(|name| disc_number(name).or_else(|| season_disc(name)))
    };
    from_part
        .or_else(from_path)
        .map(|number| format!("Disc {number}"))
}

pub(crate) fn bluray_destination(
    rendered: &Path,
    media: &Media,
    title: &str,
    recognition: &ReleaseRecognition,
) -> PathBuf {
    let parent = rendered.parent().unwrap_or_else(|| Path::new(""));
    if let Some(number) = recognition
        .part
        .as_deref()
        .and_then(disc_number)
        .or_else(|| disc_number(title).or_else(|| season_disc(title)))
    {
        let folder = format!("Disc {number}");
        return if parent.ends_with(&folder) {
            parent.to_path_buf()
        } else {
            parent.join(folder)
        };
    }
    if media.kind == "tv" || parent.as_os_str().is_empty() || parent == Path::new("Movies") {
        parent.join(safe_name(title))
    } else {
        parent.to_path_buf()
    }
}
pub(crate) fn with_disc_folder(relative: &Path, folder: &str) -> PathBuf {
    if relative
        .components()
        .any(|component| matches!(component, std::path::Component::Normal(name) if name == folder))
    {
        return relative.to_path_buf();
    }
    let Some(name) = relative.file_name() else {
        return relative.to_path_buf();
    };
    let next = relative
        .parent()
        .unwrap_or_else(|| Path::new(""))
        .join(folder)
        .join(name);
    let text = next
        .components()
        .filter_map(|component| match component {
            std::path::Component::Normal(name) => Some(name.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("/");
    let extension = Path::new(name)
        .extension()
        .and_then(|value| value.to_str())
        .map(|value| format!(".{value}"))
        .unwrap_or_default();
    PathBuf::from(
        crate::naming::checked_path(text, &extension)
            .unwrap_or_else(|_| relative.to_string_lossy().replace('\\', "/")),
    )
}
pub fn map_path(remote: &str, mappings: &[PathMapping]) -> Result<PathBuf> {
    let remote = remote.replace('\\', "/");
    let mut mappings = mappings.to_vec();
    mappings.sort_by_key(|m| std::cmp::Reverse(m.remote.len()));
    for m in mappings {
        let prefix = m
            .remote
            .replace('\\', "/")
            .trim_end_matches('/')
            .to_string();
        if !prefix.is_empty() && (remote == prefix || remote.starts_with(&format!("{prefix}/"))) {
            let suffix = remote[prefix.len()..].trim_start_matches('/');
            if suffix.split('/').any(|s| s == ".." || s.contains(':')) {
                return Err(AppError::new(
                    "path_mapping",
                    "Unsafe relative path in downloader response.",
                ));
            }
            let root = fs::canonicalize(&m.local)?;
            let mapped = fs::canonicalize(root.join(suffix))?;
            if !mapped.starts_with(&root) {
                return Err(AppError::new(
                    "path_mapping",
                    "Mapped path escapes its configured directory.",
                ));
            }
            return Ok(mapped);
        }
    }
    // Without mappings, only directly accessible absolute paths are permitted.
    let path = PathBuf::from(remote);
    if path.is_absolute() && path.exists() {
        return Ok(fs::canonicalize(path)?);
    }
    Err(AppError::new(
        "path_mapping",
        "Download is not accessible locally. Configure a download-directory mapping.",
    ))
}
pub fn preview(source: &Path, library: &Path, media: &Media) -> Result<OrganizationPlan> {
    preview_with_rules(source, library, media, &NamingRules::default())
}
pub fn preview_with_rules(
    source: &Path,
    library: &Path,
    media: &Media,
    rules: &NamingRules,
) -> Result<OrganizationPlan> {
    preview_with_recognition_words(
        source,
        library,
        media,
        rules,
        &crate::recognize::words::Words::new(&[])?,
    )
}
pub(crate) fn preview_with_recognition_words(
    source: &Path,
    library: &Path,
    media: &Media,
    rules: &NamingRules,
    words: &crate::recognize::words::Words,
) -> Result<OrganizationPlan> {
    preview_classified(
        source,
        library,
        media,
        rules,
        words,
        None,
        None,
        "",
        &[],
        &[],
    )
}
#[expect(
    clippy::too_many_arguments,
    reason = "The preview boundary carries the complete organization context in one shared call."
)]
pub(crate) fn preview_classified(
    source: &Path,
    library: &Path,
    media: &Media,
    rules: &NamingRules,
    words: &crate::recognize::words::Words,
    classification: Option<&ClassificationSnapshot>,
    catalog: Option<&crate::naming::NamingCatalog>,
    subtitle_language: &str,
    exclusions: &[fancy_regex::Regex],
    customization: &[fancy_regex::Regex],
) -> Result<OrganizationPlan> {
    let (plan, _) = preview_classified_with_recognition(
        source,
        library,
        media,
        rules,
        words,
        classification,
        None,
        None,
        catalog,
        subtitle_language,
        exclusions,
        customization,
        None,
        0,
        None,
    )?;
    Ok(plan)
}
#[expect(
    clippy::too_many_arguments,
    reason = "The preview boundary carries the complete organization context in one shared call."
)]
pub(crate) fn preview_classified_with_recognition(
    source: &Path,
    library: &Path,
    media: &Media,
    rules: &NamingRules,
    words: &crate::recognize::words::Words,
    classification: Option<&ClassificationSnapshot>,
    confirmed: Option<&ReleaseRecognition>,
    torrent_files: Option<&HashMap<String, bool>>,
    catalog: Option<&crate::naming::NamingCatalog>,
    subtitle_language: &str,
    exclusions: &[fancy_regex::Regex],
    customization: &[fancy_regex::Regex],
    movies: Option<&HashMap<String, MovieNaming>>,
    minimum_video_bytes: u64,
    tv: Option<&TvNaming>,
) -> Result<(OrganizationPlan, HashMap<String, ReleaseRecognition>)> {
    media.require_tmdb()?;
    if !library.is_absolute() {
        return Err(AppError::new(
            "configuration",
            "Library path must be absolute.",
        ));
    }
    let mut inventory = subtitles::Inventory::collect(source, confirmed.is_none())?;
    inventory.restrict_torrent_files(torrent_files)?;
    let mut sources = Vec::new();
    for file in inventory.selected(source, torrent_files) {
        if !exclusions::blocked(exclusions, &file.to_string_lossy())?
            && (minimum_video_bytes == 0 || fs::metadata(&file)?.len() > minimum_video_bytes)
        {
            sources.push(file);
        }
    }
    if sources.is_empty() && inventory.discs.is_empty() {
        return Err(AppError::new(
            "no_media",
            "No supported video files were found.",
        ));
    }
    let renderer = crate::naming::Renderer::new(rules)?;
    let mut entries = Vec::new();
    let mut recognitions = HashMap::new();
    let mut destinations = std::collections::HashSet::new();
    let mut warnings = vec![];
    let mut localized_warnings = vec![];
    for file in &sources {
        let movie = movies.and_then(|movies| movies.get(file.to_str()?));
        let (media, classification, catalog) =
            movie.map_or((media, classification, catalog), |movie| {
                (
                    &movie.media,
                    movie.classification.as_ref(),
                    movie.catalog.as_ref(),
                )
            });
        let stem = file
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        let mut recognized = if file.as_path() == source {
            confirmed
                .cloned()
                .map(Ok)
                .unwrap_or_else(|| recognize_source(source, file, words, media))?
        } else {
            recognize_source(source, file, words, media)?
        };
        if let Some(tv) = tv {
            tv.apply(file, media, &mut recognized);
        }
        if media.kind == "tv" && confirmed.is_none() {
            let relative = source
                .parent()
                .and_then(|root| file.strip_prefix(root).ok())
                .unwrap_or(file);
            apply_tv_folder_quality(relative, words, media, &mut recognized)?;
        }
        if media.kind == "tv" && recognized.episodes.is_empty() {
            if source.is_dir() && unnumbered_tv_extra(file, &recognized) {
                continue;
            }
            warnings.push(format!(
                    "Episode could not be recognized: {stem}. Review the destination before organizing."
                ));
            localized_warnings.push(LocalizedMessage::EpisodeUnrecognized {
                filename: stem.into(),
            });
        }
        let filename = file
            .file_name()
            .and_then(|v| v.to_str())
            .ok_or_else(|| AppError::new("naming_path", "Source filename is not valid UTF-8."))?;
        let mut relative = renderer.path_in_context(
            rules,
            media,
            filename,
            sources.len() > 1,
            crate::naming::RenderContext {
                recognition: Some(&recognized),
                classification,
                catalog,
                customization,
            },
        )?;
        if let Some(folder) = disc_folder(&recognized, file, source.is_dir().then_some(source)) {
            relative = with_disc_folder(&relative, &folder);
        }
        let dest = library.join(&relative);
        // Treat case-only differences as collisions even before moving a library to another OS.
        let collision = fs::symlink_metadata(&dest).is_ok()
            || !destinations.insert(dest.to_string_lossy().to_lowercase());
        let source_path = file.to_string_lossy().into_owned();
        recognitions.insert(source_path.clone(), recognized);
        entries.push(OrganizationEntry {
            kind: OrganizationFileKind::Video,
            video_source: None,
            source: source_path,
            destination: dest.to_string_lossy().into(),
            size: fs::metadata(file)?.len() as f64,
            collision,
        });
    }
    'discs: for disc in &inventory.discs {
        let movie = movies.and_then(|movies| movies.get(disc.video.to_str()?));
        let (media, classification, catalog) =
            movie.map_or((media, classification, catalog), |movie| {
                (
                    &movie.media,
                    movie.classification.as_ref(),
                    movie.catalog.as_ref(),
                )
            });
        if exclusions::blocked(exclusions, &disc.root.to_string_lossy())? {
            continue;
        }
        let name = recognition_name(&disc.video);
        let mut recognized = if disc.root == source {
            confirmed
                .cloned()
                .map_or_else(|| recognize_source(source, &disc.video, words, media), Ok)?
        } else {
            recognize_source(source, &disc.video, words, media)?
        };
        if let Some(tv) = tv {
            tv.apply(&disc.video, media, &mut recognized);
        }
        let relative = renderer.path_in_context(
            rules,
            media,
            &format!("{name}.m2ts"),
            false,
            crate::naming::RenderContext {
                recognition: Some(&recognized),
                classification,
                catalog,
                customization,
            },
        )?;
        let root = library.join(bluray_destination(&relative, media, name, &recognized));
        let exists = fs::symlink_metadata(&root).is_ok();
        for file in &disc.files {
            if exclusions::blocked(exclusions, &file.to_string_lossy())? {
                continue 'discs;
            }
        }
        for file in &disc.files {
            let destination = root.join(
                file.strip_prefix(&disc.root)
                    .map_err(|_| AppError::new("source_changed", "Blu-ray folder changed."))?,
            );
            let primary = *file == disc.video;
            let unique = destinations.insert(destination.to_string_lossy().to_lowercase());
            let collision = exists || !unique;
            let source_path = file.to_string_lossy().into_owned();
            if primary {
                recognitions.insert(source_path.clone(), recognized.clone());
            }
            entries.push(OrganizationEntry {
                kind: if primary {
                    OrganizationFileKind::Video
                } else {
                    OrganizationFileKind::BlurayFile
                },
                video_source: (!primary).then(|| disc.video.to_string_lossy().into_owned()),
                source: source_path,
                destination: destination.to_string_lossy().into_owned(),
                size: fs::metadata(file)?.len() as f64,
                collision,
            });
        }
    }
    if entries.is_empty() {
        return Err(AppError::new(
            "no_media",
            "No supported video files were found.",
        ));
    }
    let mut plan = OrganizationPlan {
        classification: classification.cloned(),
        id: uuid::Uuid::new_v4().to_string(),
        entries,
        warnings,
        localized_warnings,
    };
    inventory.append_companions(
        source,
        library,
        &mut plan,
        &mut destinations,
        words,
        subtitle_language,
        exclusions,
    )?;
    validate_entries(&plan)?;
    Ok((plan, recognitions))
}
/// Video signatures remain metadata-based; small companion files also pin their bytes.
pub(crate) fn entry_signature(entry: &OrganizationEntry) -> Result<String> {
    let path = Path::new(&entry.source);
    let before = crate::service::source_signature(path)?;
    if entry.kind != OrganizationFileKind::Subtitle {
        return Ok(before);
    }
    if fs::metadata(path)?.len() > subtitles::MAX_BYTES {
        return Err(AppError::new(
            "organization_limit",
            "Subtitle exceeds 256 MiB.",
        ));
    }
    let mut input = fs::File::open(path)?;
    let mut hash = Sha256::new();
    let mut buffer = [0; 65536];
    let mut count = 0;
    loop {
        let n = input.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        count += n as u64;
        if count > subtitles::MAX_BYTES {
            return Err(AppError::new(
                "source_changed",
                "Subtitle changed during validation.",
            ));
        }
        hash.update(&buffer[..n]);
    }
    if before != crate::service::source_signature(path)? {
        return Err(AppError::new(
            "source_changed",
            "Subtitle changed during validation.",
        ));
    }
    Ok(format!("{before}:{}", hex::encode(hash.finalize())))
}

pub(crate) fn validate_entries(plan: &OrganizationPlan) -> Result<()> {
    let videos = plan
        .entries
        .iter()
        .filter(|e| e.kind == OrganizationFileKind::Video)
        .map(|e| e.source.as_str())
        .collect::<std::collections::HashSet<_>>();
    if videos.is_empty() || plan.entries.len() > 10000 {
        return Err(AppError::new(
            "organization_limit",
            "Invalid organization file count.",
        ));
    }
    for entry in &plan.entries {
        let valid = match entry.kind {
            OrganizationFileKind::Video => {
                entry.video_source.is_none() && crate::library::supported(Path::new(&entry.source))
            }
            OrganizationFileKind::Subtitle => {
                entry
                    .video_source
                    .as_deref()
                    .is_some_and(|p| videos.contains(p))
                    && subtitles::supported(Path::new(&entry.source))
            }
            OrganizationFileKind::AudioTrack => {
                entry.video_source.as_deref().is_some_and(|video| {
                    videos.contains(video)
                        && subtitles::workflow_sidecar_suffix(
                            Path::new(&entry.source),
                            Path::new(video),
                        )
                        .is_some()
                }) && subtitles::audio_track(Path::new(&entry.source))
            }
            OrganizationFileKind::BlurayFile => {
                entry.video_source.as_deref().is_some_and(|video| {
                    videos.contains(video)
                        && bluray::stream_root(Path::new(video))
                            .is_some_and(|root| Path::new(&entry.source).strip_prefix(root).is_ok())
                })
            }
        };
        if !valid {
            return Err(AppError::new(
                "validation",
                "Invalid companion file association in organization review.",
            ));
        }
    }
    Ok(())
}
/// Create each directory only after checking its parent. A linked directory must not redirect
/// creation outside the library before the final containment check.
pub fn prepare_parent(library: &Path, destination: &Path) -> Result<()> {
    use std::path::Component;
    let unsafe_path = || {
        AppError::new(
            "unsafe_path",
            "Destination escapes the library directory or passes through a linked directory.",
        )
    };
    let relative = destination
        .strip_prefix(library)
        .map_err(|_| unsafe_path())?;
    if relative
        .components()
        .any(|part| !matches!(part, Component::Normal(_)))
    {
        return Err(unsafe_path());
    }
    let root = fs::canonicalize(library)?;
    let mut current = root.clone();
    for part in relative.parent().ok_or_else(unsafe_path)?.components() {
        current.push(part);
        match fs::symlink_metadata(&current) {
            Ok(metadata) => {
                if crate::library::is_link(&metadata) || !metadata.is_dir() {
                    return Err(unsafe_path());
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                fs::create_dir(&current)?;
            }
            Err(error) => return Err(error.into()),
        }
        if !fs::canonicalize(&current)?.starts_with(&root) {
            return Err(unsafe_path());
        }
    }
    Ok(())
}
// create_new and hard_link both fail if the destination exists, including races.
pub fn link_or_copy(source: &Path, destination: &Path) -> Result<&'static str> {
    if destination.exists() {
        return Err(AppError::new(
            "collision",
            "Destination already exists; no files were overwritten.",
        ));
    }
    let parent = destination
        .parent()
        .ok_or_else(|| AppError::new("validation", "Invalid destination"))?;
    fs::create_dir_all(parent)?;
    if fs::hard_link(source, destination).is_ok() {
        return Ok("hardlink");
    }
    copy_exclusive(source, destination)?;
    Ok("copy")
}
pub fn copy_exclusive(source: &Path, destination: &Path) -> Result<()> {
    let mut input = fs::File::open(source)?;
    let mut output = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)?;
    let result = std::io::copy(&mut input, &mut output)
        .and_then(|_| output.flush())
        .and_then(|_| output.sync_all());
    if let Err(e) = result {
        drop(output);
        if let Err(cleanup) = fs::remove_file(destination) {
            tracing::warn!(
                error = %cleanup,
                path = %destination.display(),
                "Failed to remove incomplete destination copy"
            );
        }
        return Err(e.into());
    }
    Ok(())
}
pub fn same_contents(a: &Path, b: &Path) -> Result<bool> {
    same_contents_with_cancel(a, b, &std::sync::atomic::AtomicBool::new(false))
}
pub(crate) fn same_contents_with_cancel(
    a: &Path,
    b: &Path,
    cancellation: &std::sync::atomic::AtomicBool,
) -> Result<bool> {
    if fs::metadata(a)?.len() != fs::metadata(b)?.len() {
        return Ok(false);
    }
    let mut a = fs::File::open(a)?;
    let mut b = fs::File::open(b)?;
    let mut left = [0; 65536];
    let mut right = [0; 65536];
    loop {
        if cancellation.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(AppError::new(
                "cancelled",
                "Organization verification cancelled.",
            ));
        }
        let n = a.read(&mut left)?;
        let m = b.read(&mut right)?;
        if n != m || left[..n] != right[..m] {
            return Ok(false);
        }
        if n == 0 {
            return Ok(true);
        }
    }
}
