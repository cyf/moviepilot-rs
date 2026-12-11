//! Reviewed, offline NFO imports. A selected batch publishes atomically after revalidation.
mod parse;
mod types;
pub use types::*;

use crate::{
    db::write_document,
    library::{checked_file, library_root, path_key, supported},
    models::*,
    recognize::words::Words,
    service::{id, lock, now, source_signature},
    AppError, Engine, Result,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

fn failure(code: &str) -> AppError {
    AppError::new(
        code,
        "Review the NFO preview and scan again if the library or its sidecars changed.",
    )
}
fn cancel(flag: &AtomicBool) -> Result<()> {
    if flag.load(Ordering::Relaxed) {
        Err(failure("cancelled"))
    } else {
        Ok(())
    }
}
fn selection(ids: &[String]) -> Result<()> {
    if ids.is_empty()
        || ids.len() > 200
        || ids.iter().any(|v| v.is_empty() || v.len() > 128)
        || ids.iter().collect::<HashSet<_>>().len() != ids.len()
    {
        return Err(failure("nfo_selection"));
    }
    Ok(())
}
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Source {
    path: PathBuf,
    signature: String,
    hash: String,
}
#[derive(Clone, Serialize, Deserialize)]
struct Accepted {
    file: LibraryFile,
    previous: Option<LibraryItem>,
    sources: Vec<Source>,
}
#[derive(Clone, Serialize, Deserialize)]
struct SavedPlan {
    plan: NfoImportPlan,
    policy_revision: String,
    accepted: HashMap<String, Accepted>,
}
struct Candidate {
    media: Media,
    season: Option<u32>,
    episodes: Vec<u32>,
    sources: Vec<Source>,
}
fn read(root: &Path, path: &Path, budget: &mut usize) -> Result<(Vec<parse::Document>, Source)> {
    let path = checked_file(root, path)?;
    let signature = source_signature(&path)?;
    let mut bytes = Vec::new();
    fs::File::open(&path)?
        .take(1024 * 1024 + 1)
        .read_to_end(&mut bytes)?;
    *budget = budget.saturating_add(bytes.len());
    if bytes.len() > 1024 * 1024 || *budget > 16 * 1024 * 1024 {
        return Err(failure("nfo_limit"));
    }
    if source_signature(&checked_file(root, &path)?)? != signature {
        return Err(failure("nfo_changed"));
    }
    let docs = parse::documents(&bytes)?;
    let source = Source {
        path,
        signature,
        hash: hex::encode(Sha256::digest(&bytes)),
    };
    Ok((docs, source))
}
fn sidecar(root: &Path, path: PathBuf) -> Result<Option<PathBuf>> {
    let mut found = HashMap::new();
    for path in [path.clone(), path.with_extension("NFO")] {
        match fs::symlink_metadata(&path) {
            Ok(_) => {
                let path = checked_file(root, &path)?;
                found.insert(path_key(&path), path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    if found.len() > 1 {
        return Err(failure("nfo_identity"));
    }
    Ok(found.into_values().next())
}

fn generic_movie_sidecar(
    root: &Path,
    video: &Path,
    disc: Option<&Path>,
) -> Result<Option<PathBuf>> {
    let directory = disc
        .or_else(|| video.parent())
        .ok_or_else(|| failure("nfo_missing"))?;
    let path = sidecar(root, directory.join("movie.nfo"))?;
    if let Some(disc) = disc {
        return match (path, disc.file_name()) {
            (None, Some(name)) if name != "episode" => {
                let mut name = name.to_os_string();
                name.push(".nfo");
                sidecar(root, disc.join(name))
            }
            (path, _) => Ok(path),
        };
    }
    if path.is_none() {
        return Ok(path);
    }
    let mut videos = 0;
    for (visited, entry) in fs::read_dir(directory)?.enumerate() {
        if visited >= 100_000 {
            return Err(failure("nfo_limit"));
        }
        let entry = entry?;
        if !crate::organize::exclusions::ignored_name(&entry.file_name())
            && supported(&entry.path())
            && !entry.file_type()?.is_dir()
        {
            videos += 1;
        }
        if videos > 1 {
            return Err(failure("nfo_identity"));
        }
    }
    Ok(path)
}

pub(crate) fn movie_ids(
    root: &Path,
    video: &Path,
    budget: &mut usize,
) -> Result<(Option<u32>, Option<String>)> {
    let path = if video.is_dir() {
        generic_movie_sidecar(root, video, Some(video))?
    } else {
        match sidecar(root, video.with_extension("nfo"))? {
            Some(path) => Some(path),
            None => {
                let disc =
                    crate::organize::bluray_root(video).filter(|path| path.starts_with(root));
                match generic_movie_sidecar(root, video, disc) {
                    Ok(path) => path,
                    Err(error) if error.code == "nfo_identity" => None,
                    Err(error) => return Err(error),
                }
            }
        }
    };
    let Some(path) = path else {
        return Ok((None, None));
    };
    let docs = match read(root, &path, budget) {
        Ok((docs, _)) => docs,
        Err(error) if error.code == "nfo_invalid" => return Ok((None, None)),
        Err(error) => return Err(error),
    };
    match docs.as_slice() {
        [doc] if doc.kind == "movie" => Ok((doc.identity()?, doc.imdb_id()?)),
        _ => Ok((None, None)),
    }
}

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct TvHints {
    pub tmdb: Option<u32>,
    pub imdb: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tvdb: Option<u32>,
    pub coordinates: Option<(u32, Vec<u32>)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub episode_group: Option<String>,
}

pub(crate) fn tv_hints(root: &Path, video: &Path, budget: &mut usize) -> Result<TvHints> {
    read_tv_hints(root, video, budget, false, false)
}

pub(crate) fn episode_hints(root: &Path, video: &Path, budget: &mut usize) -> Result<TvHints> {
    read_tv_hints(root, video, budget, true, false)
}

pub(crate) fn download_tv_hints(
    root: &Path,
    video: &Path,
    budget: &mut usize,
    include_root: bool,
) -> Result<TvHints> {
    read_tv_hints(root, video, budget, false, include_root)
}

pub(crate) fn download_episode_hints(
    root: &Path,
    video: &Path,
    budget: &mut usize,
    include_root: bool,
) -> Result<TvHints> {
    read_tv_hints(root, video, budget, true, include_root)
}

fn read_tv_hints(
    root: &Path,
    video: &Path,
    budget: &mut usize,
    require_episode: bool,
    include_root: bool,
) -> Result<TvHints> {
    let disc = if video.is_dir() {
        Some(video)
    } else {
        crate::organize::bluray_root(video).filter(|path| path.starts_with(root))
    };
    let episode = if video.is_dir() {
        sidecar(root, video.join("episode.nfo"))?
    } else {
        match (sidecar(root, video.with_extension("nfo"))?, disc) {
            (None, Some(disc)) => sidecar(root, disc.join("episode.nfo"))?,
            (path, _) => path,
        }
    };
    let mut hints = TvHints::default();
    let mut episode_group = None;
    if let Some(path) = episode {
        match read(root, &path, budget) {
            Ok((docs, _)) if docs.iter().any(|doc| doc.kind == "episodedetails") => {
                let (season, episodes, show_id) = parse::episodes(&docs)?;
                hints.tmdb = show_id;
                hints.coordinates = Some((season, episodes));
                episode_group = parse::episode_group(&docs)?;
            }
            Ok(_) => {}
            Err(error) if error.code == "nfo_invalid" => {}
            Err(error) => return Err(error),
        }
    }
    if require_episode && hints.coordinates.is_none() {
        return Ok(hints);
    }
    let parent = disc
        .unwrap_or(video)
        .parent()
        .ok_or_else(|| failure("nfo_missing"))?;
    for directory in parent.ancestors().take(3) {
        if !directory.starts_with(root) || (!include_root && directory == root) {
            break;
        }
        let Some(path) = sidecar(root, directory.join("tvshow.nfo"))? else {
            continue;
        };
        let (docs, _) = match read(root, &path, budget) {
            Ok(value) => value,
            Err(error) if error.code == "nfo_invalid" => break,
            Err(error) => return Err(error),
        };
        let [show] = docs.as_slice() else {
            return Err(failure("nfo_identity"));
        };
        if show.kind != "tvshow" {
            return Err(failure("nfo_identity"));
        }
        let tmdb = show.identity()?;
        let group = show.episode_group()?;
        if hints.tmdb.zip(tmdb).is_some_and(|(a, b)| a != b)
            || episode_group
                .as_ref()
                .zip(group.as_ref())
                .is_some_and(|(a, b)| a != b)
        {
            return Err(failure("nfo_identity"));
        }
        hints.tmdb = hints.tmdb.or(tmdb);
        hints.imdb = show.imdb_id()?;
        if tmdb.is_none() && hints.imdb.is_none() {
            hints.tvdb = show.tvdb_id()?;
        }
        episode_group = episode_group.or(group);
        break;
    }
    hints.episode_group = episode_group;
    Ok(hints)
}

fn parent_show(root: &Path, video: &Path, budget: &mut usize) -> Result<Option<(Media, Source)>> {
    for directory in video
        .parent()
        .into_iter()
        .flat_map(Path::ancestors)
        .take(33)
    {
        if !directory.starts_with(root) {
            break;
        }
        if let Some(path) = sidecar(root, directory.join("tvshow.nfo"))? {
            let (docs, source) = read(root, &path, budget)?;
            let [show] = docs.as_slice() else {
                return Err(failure("nfo_identity"));
            };
            if show.kind != "tvshow" {
                return Err(failure("nfo_identity"));
            }
            return Ok(Some((parse::local_media(show)?, source)));
        }
    }
    Ok(None)
}

fn show_candidate(
    root: &Path,
    video: &Path,
    words: &Words,
    budget: &mut usize,
) -> Result<Candidate> {
    let hints =
        super::matching::hints::infer(root, video, words).map_err(|_| failure("nfo_identity"))?;
    let recognition = hints.recognition;
    let season = recognition.season.ok_or_else(|| failure("nfo_missing"))?;
    let episodes = recognition.episodes;
    if episodes.is_empty() {
        return Err(failure("nfo_missing"));
    }
    let directory = crate::organize::bluray_root(video).unwrap_or(video);
    let contradictory_season = directory
        .parent()
        .and_then(Path::file_name)
        .and_then(|name| name.to_str())
        .and_then(crate::recognize::season_folder_number)
        .is_some_and(|folder_season| folder_season != season);
    if season > 99
        || episodes.len() > 500
        || episodes.iter().any(|episode| !(1..=999).contains(episode))
        || recognition.season_conflict == Some(true)
        || contradictory_season
    {
        return Err(failure("nfo_identity"));
    }
    let (media, source) =
        parent_show(root, directory, budget)?.ok_or_else(|| failure("nfo_missing"))?;
    if hints
        .tmdb
        .is_some_and(|id| media.provider != MetadataProviderKind::Tmdb || id != media.id)
        || hints
            .imdb
            .as_ref()
            .zip(media.imdb_id.as_ref())
            .is_some_and(|(path, show)| path != show)
    {
        return Err(failure("nfo_identity"));
    }
    Ok(Candidate {
        media,
        season: Some(season),
        episodes,
        sources: vec![source],
    })
}

fn candidate(root: &Path, video: &Path, words: &Words, budget: &mut usize) -> Result<Candidate> {
    let disc = crate::organize::bluray_root(video).filter(|path| path.starts_with(root));
    let direct = match (sidecar(root, video.with_extension("nfo"))?, disc) {
        (None, Some(disc)) => sidecar(root, disc.join("episode.nfo"))?,
        (direct, _) => direct,
    };
    let generic = direct.is_none();
    let nfo = match direct {
        Some(path) => path,
        None => match generic_movie_sidecar(root, video, disc)? {
            Some(path) => path,
            None => return show_candidate(root, video, words, budget),
        },
    };
    let (docs, source) = read(root, &nfo, budget)?;
    if generic && (docs.len() != 1 || docs[0].kind != "movie") {
        return Err(failure("nfo_identity"));
    }
    if docs.len() == 1 && docs[0].kind == "movie" {
        return Ok(Candidate {
            media: parse::local_media(&docs[0])?,
            season: None,
            episodes: vec![],
            sources: vec![source],
        });
    }
    let (season, episodes, episode_show_id) = parse::episodes(&docs)?;
    let episode_group = parse::episode_group(&docs)?;
    if let Some((mut media, show_source)) = parent_show(root, video, budget)? {
        if episode_show_id
            .is_some_and(|id| media.provider != MetadataProviderKind::Tmdb || id != media.id)
            || (media.provider != MetadataProviderKind::Tmdb && episode_group.is_some())
            || matches!((&media.episode_group, &episode_group), (Some(show), Some(episode)) if show != episode)
        {
            return Err(failure("nfo_identity"));
        }
        media.episode_group = episode_group.or(media.episode_group);
        return Ok(Candidate {
            media,
            season: Some(season),
            episodes,
            sources: vec![source, show_source],
        });
    }
    let media = standalone_episode_media(&docs, episode_show_id, episode_group)?;
    Ok(Candidate {
        media,
        season: Some(season),
        episodes,
        sources: vec![source],
    })
}

fn standalone_episode_media(
    docs: &[parse::Document],
    show_id: Option<u32>,
    episode_group: Option<String>,
) -> Result<Media> {
    // With no show sidecar every block must explicitly bind to the same parent.
    let show_id = show_id.ok_or_else(|| failure("nfo_identity"))?;
    if docs
        .iter()
        .any(|doc| doc.identity().ok().flatten() != Some(show_id))
    {
        return Err(failure("nfo_identity"));
    }
    let title = parse::show_title(docs)?;
    // Episode plots, release years and ratings do not describe the series.
    let media = Media {
        episode_group,
        episode_order_revision: None,
        provider: Default::default(),
        id: show_id,
        kind: "tv".into(),
        title,
        original_title: String::new(),
        aliases: Vec::new(),
        year: String::new(),
        overview: String::new(),
        poster: None,
        backdrop: None,
        rating: 0.0,
        imdb_id: None,
        facts: MediaFacts::default(),
        original_language: None,
    };
    if media.title.trim().is_empty()
        || media.title.len() > 200
        || media.title.chars().any(char::is_control)
    {
        return Err(failure("nfo_identity"));
    }
    Ok(media)
}

pub(super) enum SidecarIdentity {
    Tmdb(Box<Media>),
    Imdb {
        id: String,
        kind: &'static str,
        tmdb: Option<u32>,
        episode_group: Option<String>,
        offline: Option<Box<Media>>,
    },
    Tvdb {
        id: u32,
        tmdb: Option<u32>,
        episode_group: Option<String>,
        offline: Option<Box<Media>>,
    },
}

fn show_identity(
    bytes: &[u8],
    episode_show_id: Option<u32>,
    episode_group: Option<String>,
) -> Result<SidecarIdentity> {
    let docs = parse::documents(bytes)?;
    let [show] = docs.as_slice() else {
        return Err(failure("nfo_identity"));
    };
    if show.kind != "tvshow" {
        return Err(failure("nfo_identity"));
    }
    let tmdb = show.identity()?;
    let show_group = show.episode_group()?;
    if matches!((&show_group, &episode_group), (Some(a), Some(b)) if a != b)
        || episode_show_id
            .zip(tmdb)
            .is_some_and(|(episode_id, id)| episode_id != id)
    {
        return Err(failure("nfo_identity"));
    }
    let episode_group = episode_group.or(show_group);
    if let Some(id) = tmdb {
        let mut media = parse::media(show, id, None)?;
        media.episode_group = episode_group;
        return Ok(SidecarIdentity::Tmdb(Box::new(media)));
    }
    let offline = if episode_show_id.is_none() && episode_group.is_none() {
        parse::local_media(show).ok().map(Box::new)
    } else {
        None
    };
    if let Some(id) = show.imdb_id()? {
        Ok(SidecarIdentity::Imdb {
            id,
            kind: "tv",
            tmdb: episode_show_id,
            offline,
            episode_group,
        })
    } else {
        Ok(SidecarIdentity::Tvdb {
            id: show.tvdb_id()?.ok_or_else(|| failure("nfo_identity"))?,
            tmdb: episode_show_id,
            offline,
            episode_group,
        })
    }
}

pub(super) fn direct_identity(
    bytes: Option<&[u8]>,
    show_sidecar: Option<&[u8]>,
    recognition: &mut ReleaseRecognition,
) -> Result<SidecarIdentity> {
    let Some(bytes) = bytes else {
        let show = show_sidecar.ok_or_else(|| failure("nfo_missing"))?;
        if recognition.season.is_none() || recognition.episodes.is_empty() {
            return Err(failure("nfo_identity"));
        }
        return show_identity(show, None, None);
    };
    let docs = parse::documents(bytes)?;
    if let [doc] = docs.as_slice() {
        if doc.kind == "movie" && recognition.season.is_none() && recognition.episodes.is_empty() {
            if let Some(id) = doc.identity()? {
                return Ok(SidecarIdentity::Tmdb(Box::new(parse::media(
                    doc, id, None,
                )?)));
            }
            doc.episode_group()?;
            let id = doc.imdb_id()?.ok_or_else(|| failure("nfo_identity"))?;
            return Ok(SidecarIdentity::Imdb {
                id,
                kind: "movie",
                tmdb: None,
                episode_group: None,
                offline: parse::local_media(doc).ok().map(Box::new),
            });
        }
    }
    let (season, episodes, show_id) = parse::episodes(&docs)?;
    if recognition.season.is_some_and(|value| value != season)
        || (!recognition.episodes.is_empty() && recognition.episodes != episodes)
    {
        return Err(failure("nfo_identity"));
    }
    let group = parse::episode_group(&docs)?;
    let identity = if let Some(bytes) = show_sidecar {
        show_identity(bytes, show_id, group)?
    } else {
        SidecarIdentity::Tmdb(Box::new(standalone_episode_media(&docs, show_id, group)?))
    };
    recognition.season = Some(season);
    recognition.episodes = episodes;
    Ok(identity)
}
fn equal<T: Serialize>(a: &T, b: &T) -> Result<bool> {
    Ok(serde_json::to_value(a)? == serde_json::to_value(b)?)
}

pub(super) fn match_unidentified(
    root: &Path,
    files: &mut [LibraryFile],
    registered: &HashSet<String>,
    words: &Words,
    policy: &ClassificationPolicy,
    flag: &AtomicBool,
) -> Result<(Vec<LibraryItem>, Option<String>)> {
    let mut items = Vec::new();
    let mut budget = 0;
    for file in files {
        cancel(flag)?;
        if file.availability != LibraryAvailability::Present
            || file.library_item_id.is_some()
            || registered.contains(&path_key(Path::new(&file.path)))
        {
            continue;
        }
        let Ok(path) = checked_file(root, Path::new(&file.path)) else {
            continue;
        };
        let result = candidate(root, &path, words, &mut budget);
        if budget > 16 * 1024 * 1024 {
            return Ok((items, Some(file.path.clone())));
        }
        let Ok(candidate) = result else {
            continue;
        };
        let Ok(hints) = super::matching::hints::infer(root, &path, words) else {
            continue;
        };
        let mut recognition = hints.recognition;
        if hints.tmdb.is_some_and(|id| {
            candidate.media.provider != MetadataProviderKind::Tmdb || id != candidate.media.id
        }) || hints
            .imdb
            .zip(candidate.media.imdb_id.as_ref())
            .is_some_and(|(path, nfo)| &path != nfo)
            || recognition
                .tmdb_tv
                .is_some_and(|tv| tv != (candidate.media.kind == "tv"))
            || recognition.season_conflict == Some(true)
            || recognition
                .season
                .is_some_and(|season| Some(season) != candidate.season)
            || (!recognition.episodes.is_empty() && recognition.episodes != candidate.episodes)
            || source_signature(&path).ok().as_ref() != Some(&file.signature)
            || candidate.sources.iter().any(|source| {
                checked_file(root, &source.path)
                    .and_then(|path| source_signature(&path))
                    .ok()
                    .as_ref()
                    != Some(&source.signature)
            })
        {
            continue;
        }
        let classification = policy
            .enabled
            .then(|| {
                crate::classification::evaluate(policy, &candidate.media, None)
                    .map(|value| value.snapshot)
            })
            .transpose()?;
        recognition.season = candidate.season;
        recognition.episodes = candidate.episodes;
        let item = LibraryItem {
            location: None,
            classification,
            id: id(),
            media: candidate.media,
            path: file.path.clone(),
            added_at: file.checked_at.clone(),
            recognition: Some(recognition),
            availability: LibraryAvailability::Present,
            checked_at: Some(file.checked_at.clone()),
        };
        file.library_item_id = Some(item.id.clone());
        items.push(item);
    }
    Ok((items, None))
}

impl Engine {
    pub fn nfo_import_plans(&self) -> Result<Vec<NfoImportPlan>> {
        Ok(self
            .db
            .list::<SavedPlan>("nfo_import_plans")?
            .into_iter()
            .map(|v| v.plan)
            .collect())
    }
    pub fn nfo_import_history(&self) -> Result<Vec<NfoImportResult>> {
        Ok(self
            .db
            .list::<NfoImportResult>("nfo_import_results")?
            .into_iter()
            .take(20)
            .collect())
    }
    pub fn discard_nfo_import(&self, plan_id: &str) -> Result<()> {
        let _permit = self
            .organization_gate
            .try_acquire()
            .map_err(|_| failure("busy"))?;
        self.db.delete("nfo_import_plans", plan_id)?;
        self.emit("library", "NFO preview discarded");
        Ok(())
    }
    pub async fn preview_nfo_import(
        self: &Arc<Self>,
        file_ids: Vec<String>,
    ) -> Result<NfoImportPlan> {
        selection(&file_ids)?;
        let permit = self
            .organization_gate
            .clone()
            .try_acquire_owned()
            .map_err(|_| failure("busy"))?;
        let job = self.job("nfo_import_preview", "NFO")?;
        let flag = Arc::new(AtomicBool::new(false));
        lock(&self.cancellations)?.insert(job.id.clone(), flag.clone());
        let engine = self.clone();
        let result = tokio::task::spawn_blocking(move || -> Result<NfoImportPlan> {
            let _permit = permit;
            let root = library_root(&engine.settings()?.library_path)?;
            let policy = engine.classification_library()?.state.policy;
            let words = engine.recognition_words(&[])?;
            let mut plan = NfoImportPlan {
                id: id(),
                root: root.to_string_lossy().into_owned(),
                created_at: now(),
                entries: vec![],
            };
            let mut accepted = HashMap::new();
            let mut budget = 0;
            for file_id in file_ids {
                cancel(&flag)?;
                let file = engine
                    .db
                    .get::<LibraryFile>("library_files", &file_id)?
                    .ok_or_else(|| failure("not_found"))?;
                let previous = file
                    .library_item_id
                    .as_deref()
                    .map(|id| engine.db.get::<LibraryItem>("library", id))
                    .transpose()?
                    .flatten();
                let mut entry = NfoImportEntry {
                    file_id: file_id.clone(),
                    path: file.path.clone(),
                    replaces: previous.as_ref().map(|v| v.media.clone()),
                    sources: vec![],
                    media: None,
                    season: None,
                    episodes: vec![],
                    classification: None,
                    error_code: None,
                };
                let result = (|| -> Result<()> {
                    let path = checked_file(&root, Path::new(&file.path))?;
                    if file.availability != LibraryAvailability::Present
                        || source_signature(&path)? != file.signature
                    {
                        return Err(failure("nfo_changed"));
                    }
                    let candidate = candidate(&root, &path, &words, &mut budget)?;
                    let classification = if policy.enabled {
                        Some(
                            crate::classification::evaluate(&policy, &candidate.media, None)?
                                .snapshot,
                        )
                    } else {
                        None
                    };
                    entry.sources = candidate
                        .sources
                        .iter()
                        .map(|s| s.path.to_string_lossy().into_owned())
                        .collect();
                    entry.media = Some(candidate.media);
                    entry.season = candidate.season;
                    entry.episodes = candidate.episodes;
                    entry.classification = classification;
                    accepted.insert(
                        file_id,
                        Accepted {
                            file,
                            previous,
                            sources: candidate.sources,
                        },
                    );
                    Ok(())
                })();
                if let Err(error) = result {
                    if budget > 16 * 1024 * 1024 {
                        return Err(failure("nfo_limit"));
                    }
                    entry.error_code = Some(error.code);
                }
                plan.entries.push(entry);
            }
            cancel(&flag)?;
            if library_root(&engine.settings()?.library_path)? != root {
                return Err(failure("nfo_changed"));
            }
            engine.check_classification_revision(&policy.revision)?;
            if engine.nfo_import_plans()?.len() >= 20 {
                return Err(failure("nfo_plan_limit"));
            }
            engine.db.put(
                "nfo_import_plans",
                &plan.id,
                &SavedPlan {
                    plan: plan.clone(),
                    policy_revision: policy.revision,
                    accepted,
                },
            )?;
            engine.emit("library", "NFO preview ready");
            Ok(plan)
        })
        .await
        .map_err(|_| failure("internal"))
        .and_then(|v| v);
        lock(&self.cancellations)?.remove(&job.id);
        self.finish(job, &result.as_ref().map(|_| ()).map_err(Clone::clone))?;
        result
    }
    pub async fn execute_nfo_import(
        self: &Arc<Self>,
        plan_id: String,
        mut file_ids: Vec<String>,
    ) -> Result<NfoImportResult> {
        selection(&file_ids)?;
        file_ids.sort();
        if let Some(result) = self
            .db
            .get::<NfoImportResult>("nfo_import_results", &plan_id)?
        {
            if result.file_ids == file_ids {
                return Ok(result);
            }
            return Err(failure("nfo_selection"));
        }
        let permit = self
            .organization_gate
            .clone()
            .try_acquire_owned()
            .map_err(|_| failure("busy"))?;
        let saved: SavedPlan = self
            .db
            .get("nfo_import_plans", &plan_id)?
            .ok_or_else(|| failure("not_found"))?;
        let job = self.job("nfo_import", "NFO")?;
        let flag = Arc::new(AtomicBool::new(false));
        lock(&self.cancellations)?.insert(job.id.clone(), flag.clone());
        let engine = self.clone();
        let result = tokio::task::spawn_blocking(move || -> Result<NfoImportResult> {
            let _permit = permit;
            let root = library_root(&engine.settings()?.library_path)?;
            if root != Path::new(&saved.plan.root) {
                return Err(failure("nfo_changed"));
            }
            let words = engine.recognition_words(&[])?;
            let mut result = NfoImportResult {
                plan_id: plan_id.clone(),
                file_ids: file_ids.clone(),
                items: vec![],
                completed_at: now(),
            };
            let mut files = Vec::new();
            let mut budget = 0;
            for file_id in &file_ids {
                cancel(&flag)?;
                let accepted = saved
                    .accepted
                    .get(file_id)
                    .ok_or_else(|| failure("nfo_selection"))?;
                let entry = saved
                    .plan
                    .entries
                    .iter()
                    .find(|entry| &entry.file_id == file_id)
                    .ok_or_else(|| failure("nfo_selection"))?;
                let path = checked_file(&root, Path::new(&accepted.file.path))?;
                if source_signature(&path)? != accepted.file.signature {
                    return Err(failure("nfo_changed"));
                }
                let candidate = candidate(&root, &path, &words, &mut budget)
                    .map_err(|_| failure("nfo_changed"))?;
                if candidate.sources != accepted.sources
                    || !equal(&Some(candidate.media), &entry.media)?
                    || candidate.season != entry.season
                    || candidate.episodes != entry.episodes
                {
                    return Err(failure("nfo_changed"));
                }
                let mut file = accepted.file.clone();
                let mut recognition = file.recognition.clone();
                recognition.season = entry.season;
                recognition.episodes = entry.episodes.clone();
                let item = LibraryItem {
                    location: accepted.previous.as_ref().and_then(|p| p.location.clone()),
                    id: accepted
                        .previous
                        .as_ref()
                        .map(|v| v.id.clone())
                        .unwrap_or_else(id),
                    media: entry
                        .media
                        .clone()
                        .ok_or_else(|| failure("nfo_selection"))?,
                    classification: entry.classification.clone(),
                    path: file.path.clone(),
                    added_at: accepted
                        .previous
                        .as_ref()
                        .map(|v| v.added_at.clone())
                        .unwrap_or_else(now),
                    recognition: Some(recognition),
                    availability: LibraryAvailability::Present,
                    checked_at: Some(now()),
                };
                file.library_item_id = Some(item.id.clone());
                files.push(file);
                result.items.push(item);
            }
            // The transaction rechecks state before publishing every selected match together.
            let result = engine.db.write_once(|tx| {
                let settings: Settings = tx.get("settings", "main")?.unwrap_or_default();
                let policy: ClassificationState =
                    tx.get("classification", "state")?.unwrap_or_default();
                if library_root(&settings.library_path)? != root
                    || policy.policy.revision != saved.policy_revision
                {
                    return Err(failure("nfo_changed"));
                }
                if tx.get::<SavedPlan>("nfo_import_plans", &plan_id)?.is_none() {
                    return Err(failure("not_found"));
                }
                for ((file_id, file), item) in file_ids.iter().zip(&files).zip(&result.items) {
                    cancel(&flag)?;
                    let accepted = &saved.accepted[file_id];
                    if source_signature(&checked_file(&root, Path::new(&accepted.file.path))?)?
                        != accepted.file.signature
                    {
                        return Err(failure("nfo_changed"));
                    }
                    for source in &accepted.sources {
                        if source_signature(&checked_file(&root, &source.path)?)?
                            != source.signature
                        {
                            return Err(failure("nfo_changed"));
                        }
                    }
                    let current: Option<LibraryFile> = tx.get("library_files", file_id)?;
                    let previous: Option<LibraryItem> = accepted
                        .previous
                        .as_ref()
                        .map(|v| tx.get("library", &v.id))
                        .transpose()?
                        .flatten();
                    if !equal(&current, &Some(accepted.file.clone()))?
                        || !equal(&previous, &accepted.previous)?
                    {
                        return Err(failure("nfo_changed"));
                    }
                    write_document(tx, "library_files", file_id, file)?;
                    write_document(tx, "library", &item.id, item)?;
                }
                cancel(&flag)?;
                write_document(tx, "nfo_import_results", &plan_id, &result)?;
                tx.delete("nfo_import_plans", &plan_id)?;
                Ok(result)
            })?;
            engine.emit("library", "NFO matches imported");
            Ok(result)
        })
        .await
        .map_err(|_| failure("internal"))
        .and_then(|v| v);
        lock(&self.cancellations)?.remove(&job.id);
        self.finish(job, &result.as_ref().map(|_| ()).map_err(Clone::clone))?;
        result
    }
}
