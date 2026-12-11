//! Choose episode files inside a larger torrent without downloading the rest.
use crate::{
    recognize::{
        numbered_episodes, recognize_in_season_folder, season_folder_number, words::Words,
    },
    subscriptions::packs,
    torrent, AppError, Result,
};
use std::{collections::BTreeSet, path::Path};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EpisodeFilePlan {
    pub wanted: Vec<String>,
    pub unwanted: Vec<String>,
}

pub(crate) fn selection_failed() -> AppError {
    AppError::new(
        "download_file_selection",
        "Episode file selection could not be confirmed. The torrent was left paused when it was added. Check the downloader before retrying.",
    )
}

pub(crate) async fn confirm_and_resume(
    downloader: &(impl crate::providers::DownloadProvider + ?Sized),
    hash: &str,
    listed: &[(u32, &str)],
    wanted: &[u32],
) -> Result<()> {
    use std::collections::BTreeMap;

    let names: BTreeMap<_, _> = listed.iter().copied().collect();
    let wanted: BTreeSet<_> = wanted.iter().copied().collect();
    let files = downloader
        .content_files(hash)
        .await
        .map_err(|_| selection_failed())?;
    let mut seen = BTreeSet::new();
    if names.is_empty()
        || names.len() != listed.len()
        || files.len() != names.len()
        || files.iter().any(|file| {
            !seen.insert(file.index)
                || names.get(&file.index).copied() != Some(file.name.as_str())
                || (file.priority > 0) != wanted.contains(&file.index)
        })
    {
        return Err(selection_failed());
    }
    downloader
        .control(hash, "resume")
        .await
        .map_err(|_| selection_failed())
}

pub(crate) struct InspectedFile {
    pub path: String,
    pub coverage: BTreeSet<u32>,
    pub selectable: BTreeSet<u32>,
    video: bool,
}

fn classify_path(path: &str, length: u64, season: u32, words: &Words) -> Result<InspectedFile> {
    let normalized = path.replace('\\', "/");
    let fs_path = Path::new(&normalized);
    let video = length > 0 && crate::library::supported(fs_path);
    let mut coverage = BTreeSet::new();
    let mut selectable = BTreeSet::new();
    if length > 0 && !skipped_extra(&normalized) {
        let episodes = episode_numbers(fs_path, season, words);
        if video {
            coverage = episodes?;
            selectable.clone_from(&coverage);
        } else {
            selectable = episodes.unwrap_or_default();
        }
    }
    Ok(InspectedFile {
        path: path.to_string(),
        coverage,
        selectable,
        video,
    })
}

pub(crate) fn inspect(data: &[u8], season: u32, words: &Words) -> Result<Vec<InspectedFile>> {
    torrent::files(data)?
        .into_iter()
        .map(|file| classify_path(&file.path, file.length, season, words))
        .collect()
}

pub(super) fn verify_selected_episodes(
    files: &[super::files::TorrentContentFile],
    season: u32,
    episodes: &[u32],
    words: &Words,
) -> Result<()> {
    let mut selected = BTreeSet::new();
    for file in files.iter().filter(|file| file.priority > 0) {
        let inspected =
            classify_path(&file.name, file.size, season, words).map_err(|_| selection_failed())?;
        if inspected.video && inspected.coverage.is_empty() {
            return Err(selection_failed());
        }
        selected.extend(inspected.coverage);
    }
    let required = episodes.iter().copied().collect::<BTreeSet<_>>();
    if required.is_empty() || selected != required {
        return Err(AppError::new(
            "download_file_selection",
            "Select the requested episode files in the downloader, then confirm the torrent again.",
        ));
    }
    Ok(())
}

pub fn plan_downloader_files(
    listed: &[(u32, &str)],
    season: u32,
    episodes: &[u32],
    words: &Words,
) -> Result<Option<(Vec<u32>, Vec<u32>)>> {
    plan_magnet_episodes(listed, season, episodes, words, false).map(|(plan, _)| plan)
}

pub(crate) fn plan_magnet_episodes(
    listed: &[(u32, &str)],
    season: u32,
    episodes: &[u32],
    words: &Words,
    allow_partial: bool,
) -> Result<SelectedEpisodes<u32>> {
    let mut files = Vec::new();
    for (id, name) in listed {
        files.push((
            *id,
            classify_path(name, 1, season, words).map_err(|error| {
                if error.code == "subscription_pack_incomplete" {
                    selection_failed()
                } else {
                    error
                }
            })?,
        ));
    }
    let (plan, episodes) =
        select_episode_files(files, episodes, allow_partial).ok_or_else(selection_failed)?;
    let plan = plan.map(|(mut wanted, mut unwanted)| {
        wanted.sort_unstable();
        unwanted.sort_unstable();
        (wanted, unwanted)
    });
    Ok((plan, episodes))
}

pub fn episodes_at_or_after(
    data: &[u8],
    season: u32,
    floor: u32,
    words: &Words,
) -> Result<Vec<u32>> {
    let files = inspect(data, season, words)?;
    let mut found = BTreeSet::new();
    for file in files {
        found.extend(
            file.coverage
                .into_iter()
                .filter(|episode| *episode >= floor),
        );
    }
    if found.is_empty() {
        return Err(packs::incomplete());
    }
    Ok(found.into_iter().collect())
}

pub fn plan_episode_files(
    data: &[u8],
    season: u32,
    episodes: &[u32],
    words: &Words,
) -> Result<Option<EpisodeFilePlan>> {
    plan_torrent_episodes(data, season, episodes, words, false).map(|(plan, _)| plan)
}

pub(crate) fn plan_torrent_episodes(
    data: &[u8],
    season: u32,
    episodes: &[u32],
    words: &Words,
    allow_partial: bool,
) -> Result<(Option<EpisodeFilePlan>, Vec<u32>)> {
    let files = inspect(data, season, words)?
        .into_iter()
        .map(|mut file| (std::mem::take(&mut file.path), file));
    let (plan, episodes) =
        select_episode_files(files, episodes, allow_partial).ok_or_else(packs::incomplete)?;
    Ok((
        plan.map(|(wanted, unwanted)| EpisodeFilePlan { wanted, unwanted }),
        episodes,
    ))
}

type SelectedEpisodes<T> = (Option<(Vec<T>, Vec<T>)>, Vec<u32>);

fn select_episode_files<T>(
    files: impl IntoIterator<Item = (T, InspectedFile)>,
    episodes: &[u32],
    allow_partial: bool,
) -> Option<SelectedEpisodes<T>> {
    let target: BTreeSet<u32> = episodes.iter().copied().collect();
    let mut wanted = Vec::new();
    let mut unwanted = Vec::new();
    let mut wanted_coverage = BTreeSet::new();
    let mut spills = false;
    for (key, file) in files {
        if !file.selectable.is_empty()
            && file
                .selectable
                .iter()
                .all(|episode| target.contains(episode))
        {
            wanted.push(key);
            wanted_coverage.extend(file.coverage);
        } else {
            spills |= file.video;
            unwanted.push(key);
        }
    }
    if wanted_coverage.is_empty() || (!allow_partial && wanted_coverage != target) {
        return None;
    }
    Some((
        spills.then_some((wanted, unwanted)),
        wanted_coverage.into_iter().collect(),
    ))
}

pub fn assign_file_ids(
    listed: &[(u32, &str)],
    plan: &EpisodeFilePlan,
) -> Result<(Vec<u32>, Vec<u32>)> {
    if listed.is_empty() || plan.wanted.is_empty() || plan.unwanted.is_empty() {
        return Err(selection_failed());
    }
    let mut wanted_ids = Vec::new();
    let mut unwanted_ids = Vec::new();
    let mut used_wanted = vec![false; plan.wanted.len()];
    let mut used_unwanted = vec![false; plan.unwanted.len()];
    for (id, name) in listed {
        let wanted_hits = matching(&plan.wanted, name);
        let unwanted_hits = matching(&plan.unwanted, name);
        match (wanted_hits.as_slice(), unwanted_hits.as_slice()) {
            ([index], []) => {
                if used_wanted[*index] {
                    return Err(selection_failed());
                }
                used_wanted[*index] = true;
                wanted_ids.push(*id);
            }
            ([], [index]) => {
                if used_unwanted[*index] {
                    return Err(selection_failed());
                }
                used_unwanted[*index] = true;
                unwanted_ids.push(*id);
            }
            _ => return Err(selection_failed()),
        }
    }
    if used_wanted.iter().any(|used| !used) || used_unwanted.iter().any(|used| !used) {
        return Err(selection_failed());
    }
    wanted_ids.sort_unstable();
    unwanted_ids.sort_unstable();
    Ok((wanted_ids, unwanted_ids))
}

fn matching(paths: &[String], name: &str) -> Vec<usize> {
    paths
        .iter()
        .enumerate()
        .filter(|(_, path)| paths_match(name, path))
        .map(|(index, _)| index)
        .collect()
}

fn paths_match(listed: &str, planned: &str) -> bool {
    let listed = components(listed);
    let planned = components(planned);
    !listed.is_empty()
        && !planned.is_empty()
        && (listed.ends_with(planned.as_slice()) || planned.ends_with(listed.as_slice()))
}

fn components(path: &str) -> Vec<String> {
    path.replace('\\', "/")
        .split('/')
        .filter(|part| !part.is_empty() && *part != ".")
        .map(str::to_owned)
        .collect()
}

fn skipped_extra(path: &str) -> bool {
    path.split('/').any(|part| {
        part.to_ascii_lowercase()
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|word| matches!(word, "sample" | "trailer" | "extras" | "featurettes"))
    })
}

fn stem(path: &Path) -> &str {
    path.file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("")
}

fn episode_numbers(path: &Path, season: u32, words: &Words) -> Result<BTreeSet<u32>> {
    let stem = stem(path);
    let recognized = recognize_in_season_folder(path, stem, words)?;
    if recognized.season_conflict == Some(true)
        || recognized.season.is_some_and(|number| number != season)
    {
        return Err(packs::incomplete());
    }
    let mut folder_season = None;
    for folder in path
        .ancestors()
        .skip(1)
        .filter_map(|parent| parent.file_name()?.to_str())
    {
        let context = words.recognize(folder)?;
        if context.season_conflict == Some(true) {
            return Err(packs::incomplete());
        }
        if let Some(number) = season_folder_number(folder).or(context.season) {
            if number != season {
                return Err(packs::incomplete());
            }
            folder_season = Some(number);
        }
    }
    if !recognized.episodes.is_empty() && recognized.season.or(folder_season).unwrap_or(1) == season
    {
        return Ok(recognized.episodes.into_iter().collect());
    }
    if recognized.season.is_none() {
        if let Some(episodes) = numbered_episodes(stem) {
            return Ok(episodes.into_iter().collect());
        }
    }
    Ok(BTreeSet::new())
}
