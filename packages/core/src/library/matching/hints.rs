use crate::recognize::identity::{BRACED, TMDB};
use crate::{
    models::ReleaseRecognition,
    recognize::{normalized_title, words::Words},
    AppError, Result,
};
use regex::Regex;
use std::{collections::BTreeSet, path::Path, sync::LazyLock};

static IMDB: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"(?i)\btt\d{7,10}\b").ok());
static IMDB_TAG: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?i)[\[{](?:imdb|imdbid)[=:-]tt\d{7,10}[\]}]").ok());

pub(crate) fn imdb_ids(name: &str) -> impl Iterator<Item = String> + '_ {
    IMDB.as_ref()
        .into_iter()
        .flat_map(|regex| regex.find_iter(name))
        .map(|id| id.as_str().to_ascii_lowercase())
}

pub(crate) struct Hints {
    pub recognition: ReleaseRecognition,
    pub tmdb: Option<u32>,
    pub imdb: Option<String>,
    pub season_defaulted: bool,
}
struct Explicit {
    tmdb: BTreeSet<u32>,
    seasons: BTreeSet<u32>,
    episodes: Option<Vec<u32>>,
    movie: bool,
    tv: bool,
}
impl Explicit {
    fn new() -> Self {
        Self {
            tmdb: BTreeSet::new(),
            seasons: BTreeSet::new(),
            episodes: None,
            movie: false,
            tv: false,
        }
    }
}
fn identity_error() -> AppError {
    AppError::new(
        "library_match_identity",
        "Conflicting path identities. Override the search query to resolve this file.",
    )
}
fn span(value: &str) -> Option<(u32, u32)> {
    let (start, end) = value.split_once('-').unwrap_or((value, value));
    let start = start
        .parse::<u32>()
        .ok()
        .filter(|n| (1..=999).contains(n))?;
    let end = end.parse::<u32>().ok().filter(|n| (1..=999).contains(n))?;
    let (start, end) = if start <= end {
        (start, end)
    } else {
        (end, start)
    };
    (end - start < 500).then_some((start, end))
}
fn remember_id(explicit: &mut Explicit, raw: &str) -> Result<()> {
    let id = raw
        .parse::<u32>()
        .map_err(|_| AppError::new("library_match_identity", "Invalid TMDB path identity."))?;
    if id > 0 {
        explicit.tmdb.insert(id);
    }
    Ok(())
}
fn parse_block(body: &str, explicit: &mut Explicit) -> Result<()> {
    for part in body.split(';') {
        let Some((key, value)) = part.split_once('=') else {
            continue;
        };
        let value = value.trim();
        match key.trim().to_ascii_lowercase().as_str() {
            "tmdb" | "tmdbid" => remember_id(explicit, value)?,
            "type" => match value.to_ascii_lowercase().as_str() {
                "movie" | "movies" => explicit.movie = true,
                "tv" => explicit.tv = true,
                _ => {}
            },
            "s" => {
                if let Some(start) = (value == "0")
                    .then_some(0)
                    .or_else(|| span(value).map(|(start, _)| start))
                {
                    explicit.seasons.insert(start);
                }
            }
            "e" => {
                if let Some((start, end)) = span(value) {
                    let episodes: Vec<u32> = (start..=end).collect();
                    if explicit
                        .episodes
                        .as_ref()
                        .is_some_and(|existing| existing != &episodes)
                    {
                        return Err(identity_error());
                    }
                    explicit.episodes = Some(episodes);
                }
            }
            _ => {}
        }
    }
    Ok(())
}
fn read_explicit(text: &str, explicit: &mut Explicit) -> Result<()> {
    if let Some(braced) = BRACED.as_ref() {
        for capture in braced.captures_iter(text) {
            parse_block(&capture[1], explicit)?;
        }
    }
    if let Some(tmdb) = TMDB.as_ref() {
        for capture in tmdb.captures_iter(text) {
            remember_id(explicit, &capture[1])?;
        }
    }
    Ok(())
}
fn stripped(value: &str) -> String {
    let value = BRACED.as_ref().map_or_else(
        || value.to_owned(),
        |braced| braced.replace_all(value, "").into_owned(),
    );
    let value = match TMDB.as_ref() {
        Some(tmdb) => tmdb.replace_all(&value, "").into_owned(),
        None => value,
    };
    let value = IMDB_TAG.as_ref().map_or_else(
        || value.clone(),
        |regex| regex.replace_all(&value, "").into_owned(),
    );
    let value = IMDB.as_ref().map_or_else(
        || value.clone(),
        |regex| regex.replace_all(&value, "").into_owned(),
    );
    value
        .trim_matches(|c: char| c.is_whitespace() || matches!(c, '.' | '_' | '-'))
        .to_owned()
}
/// Windows-style paths can reach the daemon on any platform, for example from a
/// remote library listing, so treat both separators as path separators here.
fn portable(path: &Path) -> std::path::PathBuf {
    let text = path.to_string_lossy();
    if text.contains('\\') {
        std::path::PathBuf::from(text.replace('\\', "/"))
    } else {
        path.to_path_buf()
    }
}

pub(crate) fn infer(root: &Path, path: &Path, words: &Words) -> Result<Hints> {
    let root = portable(root);
    let path = portable(path);
    let disc = crate::organize::bluray_root(&path).filter(|disc| disc.starts_with(&root));
    infer_path(&root, &path, disc, words, Identity::FromPath)
}

pub(crate) fn infer_selected_tv(root: &Path, path: &Path, words: &Words) -> Result<Hints> {
    let root = portable(root);
    let path = portable(path);
    let disc = crate::organize::bluray_root(&path).filter(|disc| disc.starts_with(&root));
    infer_path(&root, &path, disc, words, Identity::SelectedTv)
}

pub(crate) fn infer_disc(root: &Path, disc: &Path, words: &Words) -> Result<Hints> {
    let root = portable(root);
    let disc = portable(disc);
    infer_path(&root, &disc, Some(&disc), words, Identity::FromPath)
}

#[derive(PartialEq)]
enum Identity {
    FromPath,
    SelectedTv,
}

fn infer_path(
    root: &Path,
    path: &Path,
    disc: Option<&Path>,
    words: &Words,
    identity: Identity,
) -> Result<Hints> {
    let stem = disc
        .map_or_else(|| path.file_stem(), Path::file_name)
        .and_then(|v| v.to_str())
        .unwrap_or_default();
    let parents: Vec<_> = disc
        .unwrap_or(path)
        .parent()
        .into_iter()
        .flat_map(Path::ancestors)
        .take_while(|p| *p != root && p.starts_with(root))
        .take(3)
        .filter_map(|p| p.file_name().and_then(|v| v.to_str()))
        .collect();
    let mut explicit = Explicit::new();
    let mut imdb = BTreeSet::new();
    for text in std::iter::once(stem).chain(parents.iter().copied()) {
        read_explicit(text, &mut explicit)?;
        imdb.extend(imdb_ids(text));
    }
    if identity == Identity::SelectedTv {
        explicit.tmdb.clear();
        imdb.clear();
        explicit.movie = false;
        explicit.tv = true;
    }
    if explicit.tmdb.len() > 1
        || imdb.len() > 1
        || explicit.seasons.len() > 1
        || (explicit.movie && explicit.tv)
    {
        return Err(identity_error());
    }
    let clean_stem = stripped(stem);
    let mut recognition = words.recognize(&clean_stem)?;
    if disc.is_none()
        && explicit.tmdb.is_empty()
        && imdb.is_empty()
        && (recognition.title.is_empty() || recognition.title == stem)
        && parents
            .first()
            .is_some_and(|parent| crate::recognize::auxiliary_filename_uses_parent(stem, parent))
    {
        recognition.title.clear();
    }
    // E02 inside Season 01 inside Show (2026) is a common library layout.
    if let Some(episodes) = crate::recognize::standalone_episodes(stem) {
        recognition.episodes = episodes;
        recognition.title.clear();
    }
    let mut parent_title = None;
    for parent in &parents {
        if let Some(season) = crate::recognize::season_folder_number(parent) {
            merge_season(&mut recognition, Some(season));
            continue;
        }
        let parsed = words.recognize(&stripped(parent))?;
        if parsed.season_conflict == Some(true) {
            recognition.season_conflict = Some(true);
        }
        merge_season(&mut recognition, parsed.season);
        if parent_title.is_none() && !parsed.title.is_empty() {
            parent_title = Some((parsed.title, parsed.year));
        }
    }
    if !explicit.movie
        && (recognition.season.is_some() || explicit.tv || !explicit.seasons.is_empty())
        && recognition.episodes.is_empty()
    {
        if let Some(episodes) = crate::recognize::episode_numbers_only(&recognition.title)
            .or_else(|| crate::recognize::episode_numbers_only(&clean_stem))
        {
            recognition.episodes = episodes;
            recognition.title.clear();
            recognition.year = None;
        }
    }
    if let Some((title, year)) = parent_title {
        if recognition.title.is_empty() {
            recognition.title = title;
            recognition.year = recognition.year.or(year);
        } else if recognition.year.is_none()
            && year.is_some()
            && normalized_title(&recognition.title) == normalized_title(&title)
        {
            recognition.year = year;
        }
    }
    recognition.tmdb_tv = if explicit.tv {
        Some(true)
    } else if explicit.movie {
        Some(false)
    } else {
        None
    };
    let season_defaulted = explicit.tv
        && !explicit.movie
        && explicit.seasons.is_empty()
        && recognition.season.is_none()
        && explicit.episodes.is_some();
    if explicit.movie {
        recognition.season = None;
        recognition.episodes.clear();
    } else {
        if let Some(&season) = explicit.seasons.iter().next() {
            merge_season(&mut recognition, Some(season));
            recognition.season = Some(season);
        } else if season_defaulted {
            recognition.season = Some(1);
        }
        if let Some(episodes) = explicit.episodes {
            if !recognition.episodes.is_empty() && recognition.episodes != episodes {
                recognition.season_conflict = Some(true);
            }
            recognition.episodes = episodes;
        }
    }
    Ok(Hints {
        recognition,
        tmdb: explicit.tmdb.into_iter().next(),
        imdb: imdb.into_iter().next(),
        season_defaulted,
    })
}

fn merge_season(recognition: &mut ReleaseRecognition, parent: Option<u32>) {
    if recognition
        .season
        .zip(parent)
        .is_some_and(|(first, second)| first != second)
    {
        recognition.season_conflict = Some(true);
    }
    recognition.season = recognition.season.or(parent);
}

#[cfg(test)]
#[path = "../../../tests/unit/library/matching/hints.rs"]
mod tests;
