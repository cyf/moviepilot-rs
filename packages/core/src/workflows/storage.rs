use crate::{
    library::matching::hints,
    media_server::refresh::RefreshFiles,
    metadata::HttpArtwork,
    models::{Job, LibraryItem, LocalizedMessage, WorkflowRun},
    models::{Media, MetadataProviderKind, ReleaseRecognition},
    naming::{self, RenderContext, Renderer},
    organize::{
        subtitle_folder, subtitle_tag, supported_subtitle, workflow_sidecar_name,
        workflow_sidecar_suffix,
    },
    providers::ArtworkProvider,
    recognize::episode_format::{recommendation, EpisodeFormat},
    scrape::{fetch_image, image_extension, movie_artwork},
    storage_browser::{
        is_remote_root, storage_transfer_job_id, OrganizationVideo, StorageEntry, StorageEntryKind,
        StorageFileDownloadRequest, StorageListRequest, StoragePage, StorageRemoteListRequest,
        StorageRenameRequest, StorageRoot, StorageTransferMode, StorageTransferRequest,
        StorageTransferReview, StorageTransferTarget, UploadSource, MANUAL_ORGANIZATION_PREFIX,
        ORGANIZATION_TRANSFERS,
    },
    AppError, Engine, Result,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};
use ts_rs::TS;

const MAX_FILES: usize = 100;
const MAX_MONITORED_FILES: usize = 10_000;
const MAX_FOLDERS: usize = 100;
const MAX_DEPTH: usize = 20;

#[derive(Default)]
pub(crate) struct StorageRecognition<'a> {
    pub episode_format: Option<&'a EpisodeFormat>,
    pub media: Option<&'a Media>,
    pub history: Option<&'a HashMap<String, LibraryItem>>,
    pub season: Option<u32>,
    pub kind: Option<&'a str>,
    pub min_bytes: f64,
    pub scrape: bool,
    pub type_folder: Option<bool>,
    pub media_type_folder: Option<bool>,
    pub category_folder: bool,
    pub category_folders: Option<bool>,
    pub skip_success: bool,
    pub skip_tv_extras: bool,
    pub standalone_subtitles: HashSet<(String, String)>,
}

#[derive(Deserialize, Serialize)]
struct StorageOrganization {
    reviews: Vec<StorageTransferReview>,
    #[serde(default)]
    prerequisites: Vec<Option<usize>>,
    #[serde(default)]
    previously_organized: Vec<StorageFileDownloadRequest>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    previous_destinations: Vec<StorageFileDownloadRequest>,
    unavailable: Vec<Value>,
    unrecognized: Vec<StorageFileDownloadRequest>,
    #[serde(skip)]
    below_minimum: Vec<String>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    scrape: HashMap<usize, (Media, ReleaseRecognition)>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    videos: HashMap<usize, OrganizationVideo>,
}

#[derive(Debug, Serialize, Deserialize, TS)]
pub struct StorageOrganizationMedia {
    pub id: u32,
    #[ts(type = "\"movie\" | \"tv\"")]
    pub kind: String,
    #[ts(optional)]
    pub episode_group: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, TS)]
pub struct StorageOrganizationSource {
    pub source: StorageFileDownloadRequest,
    pub directory: bool,
}

#[derive(Debug, Serialize, Deserialize, TS)]
pub struct StorageEpisodeMapping {
    #[ts(optional)]
    pub season: Option<u32>,
    #[ts(optional)]
    pub pattern: Option<String>,
    #[ts(optional)]
    pub offset: Option<String>,
    #[ts(optional)]
    pub range: Option<String>,
    #[ts(optional)]
    pub part: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, TS)]
pub struct StorageOrganizationRequest {
    pub source: StorageFileDownloadRequest,
    pub directory: bool,
    pub target: StorageListRequest,
    pub target_revision: String,
    #[ts(optional)]
    pub media: Option<StorageOrganizationMedia>,
    #[ts(optional)]
    pub additional_sources: Option<Vec<StorageOrganizationSource>>,
    #[ts(optional)]
    pub scrape: Option<bool>,
    #[ts(optional)]
    pub mode: Option<StorageTransferMode>,
    #[ts(optional)]
    pub minimum_size_mib: Option<u32>,
    #[ts(optional)]
    pub media_type_folder: Option<bool>,
    #[ts(optional)]
    pub category_folders: Option<bool>,
    #[ts(optional)]
    pub skip_previously_organized: Option<bool>,
    #[ts(optional)]
    pub episodes: Option<StorageEpisodeMapping>,
    #[ts(optional)]
    pub history_ids: Option<Vec<String>>,
}

#[derive(Debug, Serialize, Deserialize, TS)]
pub struct StorageOrganizationReview {
    pub id: String,
    pub transfers: Vec<StorageTransferReview>,
    pub skipped_paths: Vec<String>,
}

#[derive(Serialize, Deserialize)]
struct SavedStorageOrganization {
    plan: StorageOrganization,
    created_at: String,
    job_id: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct StorageObservation {
    scope: String,
    root_revision: String,
    revisions: BTreeMap<String, String>,
    run_id: String,
    changes: Vec<StorageFileDownloadRequest>,
}

enum SidecarPayload {
    Nfo(String),
    Artwork(String),
}

fn sidecar_path(root: &str, directory: &str, name: &str) -> String {
    let path = if directory.is_empty() {
        name.into()
    } else {
        format!("{directory}/{name}")
    };
    if ["smb:", "rclone:", "alipan:", "u115:"]
        .iter()
        .any(|prefix| root.starts_with(prefix))
    {
        path.to_lowercase()
    } else {
        path
    }
}

fn series_sidecar_directory(directory: &str, season: u32) -> Option<&str> {
    let (series, folder) = directory.rsplit_once('/')?;
    (!series.is_empty() && crate::recognize::season_folder_number(folder) == Some(season))
        .then_some(series)
}

fn same_scrape_media(first: &Media, second: &Media) -> bool {
    first.kind == second.kind
        && first.id == second.id
        && first.provider == second.provider
        && first.same_episode_order(second)
}

#[derive(Serialize)]
struct RecognizedStorage<'files> {
    matches: Vec<StorageMatch<'files>>,
    unrecognized: Vec<&'files StorageFileDownloadRequest>,
    #[serde(skip)]
    below_minimum: Vec<String>,
    medias: Vec<Media>,
}

#[derive(Serialize)]
struct StorageMatch<'files> {
    file: &'files StorageFileDownloadRequest,
    media: Media,
    season: Option<u32>,
    episodes: Vec<u32>,
    #[serde(skip)]
    recognition: ReleaseRecognition,
    #[serde(skip)]
    bluray: bool,
}

fn scan_limit() -> AppError {
    AppError::new(
        "storage_limit",
        "The folder exceeds the workflow scan limit. Choose a smaller folder.",
    )
}

fn competing_subtitle_video(subtitle: &Path, selected: &Path, other: &Path) -> bool {
    other != selected
        && crate::library::supported(other)
        && workflow_sidecar_suffix(subtitle, other)
            .zip(workflow_sidecar_suffix(subtitle, selected))
            .is_some_and(|(other, selected)| other.0 >= selected.0)
}

pub(crate) fn storage_monitors(
    workflow: &crate::models::Workflow,
) -> Result<Vec<(&StorageListRequest, Option<&StorageListRequest>)>> {
    use crate::models::WorkflowAction;
    let mut scopes = Vec::new();
    for edge in &workflow.edges {
        let Some(scan) = workflow.nodes.iter().find(|node| node.id == edge.source) else {
            continue;
        };
        let Some(organize) = workflow.nodes.iter().find(|node| node.id == edge.target) else {
            continue;
        };
        if let (
            WorkflowAction::ScanStorageChanges { request },
            WorkflowAction::OrganizeStorage { target, .. },
        ) = (&scan.action, &organize.action)
        {
            if scan.inputs.contains_key("request") || organize.inputs.contains_key("target") {
                continue;
            }
            let source = request
                .as_ref()
                .ok_or_else(|| AppError::new("workflow_input", "Choose the folder to monitor."))?;
            scopes.push((source, target.as_ref()));
        }
    }
    Ok(scopes)
}

impl Engine {
    pub async fn recommend_storage_episode_pattern(
        self: &Arc<Self>,
        sources: Vec<StorageOrganizationSource>,
    ) -> Result<String> {
        let [anchor, rest @ ..] = sources.as_slice() else {
            return Err(recommendation::format_error());
        };
        let folder = anchor
            .source
            .path
            .rsplit_once('/')
            .map_or("", |(parent, _)| parent);
        if sources.len() > MAX_FILES
            || (anchor.directory && !rest.is_empty())
            || rest.iter().any(|item| {
                item.directory
                    || item.source.root_id != anchor.source.root_id
                    || item
                        .source
                        .path
                        .rsplit_once('/')
                        .map_or("", |(parent, _)| parent)
                        != folder
            })
        {
            return Err(recommendation::format_error());
        }
        let changed = || AppError::new("storage_changed", "A selected file or folder changed.");
        let cancelled = AtomicBool::new(false);
        let list = |path| StorageListRequest {
            root_id: anchor.source.root_id.clone(),
            path,
            show_hidden: false,
        };
        let mut page = self
            .list_workflow_storage(list(folder.to_owned()), &cancelled)
            .await?;
        if page.truncated {
            return Err(recommendation::format_error());
        }
        let mut names = HashSet::new();
        for item in &sources {
            let source = &item.source;
            if source.root_id != page.root.id
                || source.root_revision != page.root.revision
                || source.revision.is_empty()
            {
                return Err(changed());
            }
            let entry = page
                .entries
                .iter()
                .find(|entry| {
                    entry.path == source.path
                        && entry.revision == source.revision
                        && matches!(
                            (item.directory, entry.kind),
                            (true, StorageEntryKind::Directory) | (false, StorageEntryKind::File)
                        )
                })
                .ok_or_else(changed)?;
            if !rest.is_empty() {
                names.insert(entry.name.clone());
            }
        }
        if anchor.directory {
            page = self
                .list_workflow_storage(list(anchor.source.path.clone()), &cancelled)
                .await?;
            if page.root.id != anchor.source.root_id
                || page.root.revision != anchor.source.root_revision
            {
                return Err(changed());
            }
            if page.truncated {
                return Err(recommendation::format_error());
            }
        }
        Ok(recommendation::recommend(self, page.entries, &names)?.episode_format)
    }

    pub async fn review_storage_organization(
        self: &Arc<Self>,
        request: StorageOrganizationRequest,
    ) -> Result<StorageOrganizationReview> {
        let cancelled = AtomicBool::new(false);
        let additional = request.additional_sources.unwrap_or_default();
        if additional.len() >= MAX_FILES {
            return Err(scan_limit());
        }
        let mode = request.mode.unwrap_or(StorageTransferMode::Copy);
        let scrape = request.scrape.unwrap_or_default();
        if scrape && matches!(mode, StorageTransferMode::Softlink) {
            return Err(AppError::new(
                "storage_transfer_source",
                "Choose a different transfer action to download metadata and artwork.",
            ));
        }
        let primary = StorageOrganizationSource {
            source: request.source,
            directory: request.directory,
        };
        let sources = || std::iter::once(&primary).chain(&additional);
        let history = if let Some(ids) = request.history_ids {
            if request.media.is_some() || request.episodes.is_some() {
                return Err(AppError::new(
                    "metadata_identity",
                    "Choose a saved match or enter a new match.",
                ));
            }
            let (selection, matches) = self.organization_history_selection(&ids).await?;
            let mut entries: HashMap<_, _> = selection
                .entries
                .iter()
                .map(|entry| (entry.path.as_str(), entry))
                .collect();
            let valid = sources().all(|item| {
                item.source.root_id == selection.root.id
                    && item.source.root_revision == selection.root.revision
                    && entries
                        .remove(item.source.path.as_str())
                        .is_some_and(|entry| {
                            entry.revision == item.source.revision
                                && matches!(
                                    (item.directory, entry.kind),
                                    (true, StorageEntryKind::Directory)
                                        | (false, StorageEntryKind::File)
                                )
                        })
            });
            if !valid || !entries.is_empty() {
                return Err(AppError::new(
                    "storage_changed",
                    "The selected history files changed.",
                ));
            }
            for item in matches.values() {
                item.media.require_tmdb()?;
            }
            Some(matches)
        } else {
            None
        };
        let (season, episode_format) = if let Some(episodes) = &request.episodes {
            if !request
                .media
                .as_ref()
                .is_some_and(|media| media.kind == "tv")
                || episodes.season.is_some_and(|season| season > 999)
            {
                return Err(AppError::new(
                    "episode_format",
                    "Choose a TV title and a season from 0 to 999.",
                ));
            }
            (
                episodes.season,
                Some(EpisodeFormat::new(
                    episodes.pattern.as_deref().map(str::trim),
                    episodes.range.as_deref().map(str::trim),
                    episodes.part.as_deref().map(str::trim),
                    episodes.offset.as_deref(),
                )?),
            )
        } else {
            (None, None)
        };
        let invalid_media = || {
            AppError::new(
                "metadata_identity",
                "Choose a valid TMDB movie or TV title.",
            )
        };
        let media = if let Some(selection) = request.media {
            if selection.id == 0 || !matches!(selection.kind.as_str(), "movie" | "tv") {
                return Err(invalid_media());
            }
            if selection.episode_group.is_some() && selection.kind != "tv" {
                return Err(AppError::new(
                    "episode_group_provider",
                    "Episode groups require a TMDB TV show.",
                ));
            }
            crate::episode_groups::validate_selection(selection.episode_group.as_deref())?;
            let (provider, language) =
                self.metadata_provider_snapshot(Some(MetadataProviderKind::Tmdb))?;
            let mut media = provider
                .details(selection.id, &selection.kind, &language)
                .await?;
            if media.id != selection.id
                || media.kind != selection.kind
                || media.provider != MetadataProviderKind::Tmdb
            {
                return Err(invalid_media());
            }
            if let Some(group) = selection.episode_group {
                media.episode_group = Some(group);
                media = self.pin_episode_order(&media).await?;
            }
            Some(media)
        } else {
            None
        };
        let recognition = StorageRecognition {
            standalone_subtitles: std::iter::once(&primary)
                .chain(&additional)
                .filter(|entry| {
                    !entry.directory && supported_subtitle(Path::new(&entry.source.path))
                })
                .map(|entry| (entry.source.root_id.clone(), entry.source.path.clone()))
                .collect(),
            episode_format: episode_format.as_ref(),
            media: media.as_ref(),
            history: history.as_ref(),
            season,
            min_bytes: f64::from(request.minimum_size_mib.unwrap_or_default()) * 1024.0 * 1024.0,
            scrape,
            media_type_folder: request.media_type_folder,
            category_folders: request.category_folders,
            skip_success: request.skip_previously_organized.unwrap_or_default(),
            skip_tv_extras: !additional.is_empty() || primary.directory,
            ..Default::default()
        };
        let files = self
            .storage_organization_files(std::iter::once(primary).chain(additional), &cancelled)
            .await?;
        let plan = self
            .plan_storage_organization(
                None,
                &files,
                &request.target,
                mode,
                Some(&recognition),
                &cancelled,
            )
            .await?;
        if plan
            .reviews
            .iter()
            .any(|review| review.request.target.root_revision != request.target_revision)
        {
            return Err(AppError::new(
                "storage_changed",
                "The destination storage root changed.",
            ));
        }
        let review_id = crate::service::id();
        let mut skipped_paths: Vec<_> = plan
            .unrecognized
            .iter()
            .chain(&plan.previously_organized)
            .map(|file| file.path.clone())
            .collect();
        skipped_paths.extend(
            plan.unavailable
                .iter()
                .filter_map(|entry| entry["file"]["path"].as_str())
                .map(str::to_owned),
        );
        skipped_paths.extend(plan.below_minimum);
        let review = StorageOrganizationReview {
            id: review_id.clone(),
            transfers: plan.reviews.clone(),
            skipped_paths,
        };
        self.db.write(|tx| {
            if tx.list_ids("storage_organization_reviews")?.len() >= 100 {
                return Err(AppError::new(
                    "storage_limit",
                    "The recent organization review limit was reached.",
                ));
            }
            tx.put(
                "storage_organization_reviews",
                &review_id,
                &SavedStorageOrganization {
                    plan: StorageOrganization {
                        reviews: plan.reviews.clone(),
                        prerequisites: plan.prerequisites.clone(),
                        previously_organized: Vec::new(),
                        previous_destinations: Vec::new(),
                        unavailable: Vec::new(),
                        unrecognized: Vec::new(),
                        below_minimum: Vec::new(),
                        scrape: plan.scrape.clone(),
                        videos: plan.videos.clone(),
                    },
                    created_at: crate::service::now(),
                    job_id: None,
                },
            )
        })?;
        Ok(review)
    }

    fn prune_storage_organization_reviews(&self) -> Result<()> {
        let cutoff = (chrono::Utc::now() - chrono::Duration::days(1)).to_rfc3339();
        self.db.write(|tx| {
            for id in tx.list_ids("storage_organization_reviews")? {
                let Some(saved) =
                    tx.get::<SavedStorageOrganization>("storage_organization_reviews", &id)?
                else {
                    continue;
                };
                if let Some(job_id) = saved.job_id {
                    if let Some(job) = tx.get::<Job>("jobs", &job_id)? {
                        if matches!(job.state.as_str(), "queued" | "running") {
                            continue;
                        }
                    }
                    if !job_id.starts_with(MANUAL_ORGANIZATION_PREFIX) {
                        for review in &saved.plan.reviews {
                            let child = storage_transfer_job_id(&job_id, "organize", review)?;
                            if tx.get::<bool>(ORGANIZATION_TRANSFERS, &child)?.is_none()
                                && tx
                                    .get::<Job>("jobs", &child)?
                                    .is_some_and(|job| job.state == "completed")
                            {
                                tx.put(ORGANIZATION_TRANSFERS, &child, &true)?;
                            }
                        }
                    }
                }
                if saved.created_at < cutoff {
                    tx.delete("storage_organization_reviews", &id)?;
                }
            }
            Ok(())
        })
    }

    async fn storage_organization_files(
        self: &Arc<Self>,
        sources: impl Iterator<Item = StorageOrganizationSource>,
        cancelled: &AtomicBool,
    ) -> Result<Vec<StorageFileDownloadRequest>> {
        let mut folders = HashMap::new();
        let mut revisions = HashMap::new();
        let mut files = Vec::new();
        let changed = || AppError::new("storage_changed", "A selected file or folder changed.");
        for StorageOrganizationSource { source, directory } in sources {
            if crate::organize::exclusions::ignored_relative_path(Path::new(&source.path)) {
                continue;
            }
            let parent = source
                .path
                .rsplit_once('/')
                .map_or("", |(parent, _)| parent);
            let page = match folders.entry((source.root_id.clone(), parent.to_owned())) {
                std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::hash_map::Entry::Vacant(entry) => entry.insert(
                    self.list_workflow_storage(
                        StorageListRequest {
                            root_id: source.root_id.clone(),
                            path: parent.into(),
                            show_hidden: true,
                        },
                        cancelled,
                    )
                    .await?,
                ),
            };
            if page.truncated {
                return Err(scan_limit());
            }
            if page.root.id != source.root_id
                || page.root.revision != source.root_revision
                || source.revision.is_empty()
                || !page.entries.iter().any(|entry| {
                    entry.path == source.path
                        && entry.revision == source.revision
                        && matches!(
                            (directory, entry.kind),
                            (true, StorageEntryKind::Directory) | (false, StorageEntryKind::File)
                        )
                })
            {
                return Err(changed());
            }
            let selected = if directory {
                let scan = StorageListRequest {
                    root_id: source.root_id,
                    path: source.path,
                    show_hidden: false,
                };
                let (revision, files) = self
                    .scan_transfer_storage(&scan, MAX_FILES, cancelled)
                    .await?;
                if revision != source.root_revision {
                    return Err(changed());
                }
                files
            } else {
                self.storage_file_with_subtitles(source, page, cancelled)
                    .await?
            };
            for file in selected {
                let key = (file.root_id.clone(), file.path.clone());
                let revision = (file.root_revision.clone(), file.revision.clone());
                match revisions.entry(key) {
                    std::collections::hash_map::Entry::Occupied(entry)
                        if entry.get() == &revision =>
                    {
                        continue
                    }
                    std::collections::hash_map::Entry::Occupied(_) => return Err(changed()),
                    std::collections::hash_map::Entry::Vacant(entry) => entry.insert(revision),
                };
                if files.len() == MAX_FILES {
                    return Err(scan_limit());
                }
                files.push(file);
            }
        }
        Ok(files)
    }

    async fn storage_file_with_subtitles(
        self: &Arc<Self>,
        source: StorageFileDownloadRequest,
        page: &StoragePage,
        cancelled: &AtomicBool,
    ) -> Result<Vec<StorageFileDownloadRequest>> {
        let video = Path::new(&source.path);
        if !crate::library::supported(video) || crate::organize::bluray_root(video).is_some() {
            return Ok(vec![source]);
        }
        let mut directories = page
            .entries
            .iter()
            .filter(|entry| {
                matches!(entry.kind, StorageEntryKind::Directory)
                    && subtitle_folder(Path::new(&entry.name))
            })
            .map(|entry| (entry.path.clone(), 1))
            .collect::<VecDeque<_>>();
        let mut nested_files = Vec::new();
        let mut visited = HashSet::new();
        let video_stem = video
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or_default()
            .to_lowercase();
        while let Some((directory, depth)) = directories.pop_front() {
            if visited.len() == MAX_FOLDERS || !visited.insert(directory.clone()) {
                return Err(scan_limit());
            }
            let listing = self
                .list_workflow_storage(
                    StorageListRequest {
                        root_id: source.root_id.clone(),
                        path: directory.clone(),
                        show_hidden: false,
                    },
                    cancelled,
                )
                .await?;
            if listing.root.id != source.root_id
                || listing.root.revision != source.root_revision
                || listing.path != directory
            {
                return Err(AppError::new(
                    "storage_changed",
                    "The subtitle folder changed. Scan again.",
                ));
            }
            if listing.truncated {
                return Err(scan_limit());
            }
            for entry in listing.entries {
                if matches!(entry.kind, StorageEntryKind::Directory)
                    && depth == 1
                    && (entry.name.to_lowercase() == video_stem
                        || subtitle_tag(&entry.name).is_some())
                {
                    directories.push_back((entry.path, 2));
                } else if matches!(entry.kind, StorageEntryKind::File)
                    && workflow_sidecar_suffix(Path::new(&entry.path), video).is_some()
                {
                    if nested_files.len() == MAX_FILES {
                        return Err(scan_limit());
                    }
                    nested_files.push(entry);
                }
            }
        }
        let mut selected = vec![source.clone()];
        for entry in page.entries.iter().chain(&nested_files).filter(|entry| {
            matches!(entry.kind, StorageEntryKind::File)
                && !entry.revision.is_empty()
                && !crate::organize::exclusions::ignored_name(entry.name.as_ref())
        }) {
            let subtitle = Path::new(&entry.path);
            if workflow_sidecar_suffix(subtitle, video).is_none()
                || page
                    .entries
                    .iter()
                    .filter(|other| {
                        matches!(other.kind, StorageEntryKind::File)
                            && !other.revision.is_empty()
                            && !crate::organize::exclusions::ignored_name(other.name.as_ref())
                    })
                    .any(|other| competing_subtitle_video(subtitle, video, Path::new(&other.path)))
            {
                continue;
            }
            if selected.len() == MAX_FILES {
                return Err(scan_limit());
            }
            selected.push(StorageFileDownloadRequest {
                path: entry.path.clone(),
                revision: entry.revision.clone(),
                ..source.clone()
            });
        }
        Ok(selected)
    }

    pub fn execute_storage_organization(
        self: &Arc<Self>,
        review_id: String,
        confirmed: bool,
    ) -> Result<Job> {
        if !confirmed {
            return Err(AppError::new(
                "storage_confirmation",
                "Review and confirm the organization.",
            ));
        }
        let missing = || AppError::new("storage_changed", "Preview the file organization again.");
        let cancellation = Arc::new(AtomicBool::new(false));
        let mut flags = crate::service::lock(&self.cancellations)?;
        let (job, saved) = self.db.write(|tx| {
            let mut saved = tx
                .get::<SavedStorageOrganization>("storage_organization_reviews", &review_id)?
                .ok_or_else(missing)?;
            if let Some(id) = saved.job_id {
                let job = tx.get::<Job>("jobs", &id)?.ok_or_else(missing)?;
                return Ok((job, None));
            }
            if saved.plan.reviews.is_empty()
                || saved.created_at < (chrono::Utc::now() - chrono::Duration::days(1)).to_rfc3339()
            {
                return Err(missing());
            }
            let job = Job {
                id: format!("{MANUAL_ORGANIZATION_PREFIX}{}", crate::service::id()),
                kind: "storage_transfer".into(),
                title: saved.plan.reviews[0].request.source.path.clone(),
                state: "running".into(),
                detail: String::new(),
                localized_detail: None,
                created_at: crate::service::now(),
                subscription_search: None,
            };
            saved.job_id = Some(job.id.clone());
            tx.put("storage_organization_reviews", &review_id, &saved)?;
            tx.put("jobs", &job.id, &job)?;
            Ok((job, Some(saved)))
        })?;
        let Some(saved) = saved else { return Ok(job) };
        flags.insert(job.id.clone(), cancellation.clone());
        drop(flags);
        let engine = self.clone();
        let running = job.clone();
        tokio::spawn(async move {
            let result = async {
                let output = engine
                    .transfer_workflow_storage_batch(
                        &running.id,
                        "organize",
                        &saved.plan.reviews,
                        &saved.plan.prerequisites,
                        Some(&saved.plan.videos),
                        &cancellation,
                    )
                    .await?;
                let mut scrape_error = None;
                for (index, review) in saved.plan.reviews.iter().enumerate() {
                    let Some((media, recognition)) = saved.plan.scrape.get(&index) else {
                        continue;
                    };
                    if output["transfers"][index]["state"] == "completed" {
                        if let Err(error) = engine
                            .scrape_organized_video(
                                &review.request.target,
                                media,
                                recognition,
                                &cancellation,
                            )
                            .await
                        {
                            if error.code == "cancelled" {
                                return Err(error);
                            }
                            scrape_error.get_or_insert(error);
                        }
                    }
                }
                engine
                    .refresh_organized_storage(&saved.plan, &output, &cancellation)
                    .await?;
                if output["all_completed"] != true {
                    return Err(AppError::new(
                        "storage_transfer",
                        "Some reviewed files could not be transferred.",
                    ));
                }
                scrape_error.map_or(Ok(()), Err)
            }
            .await;
            let _ = engine.finish(running.clone(), &result);
            if let Ok(mut flags) = crate::service::lock(&engine.cancellations) {
                flags.remove(&running.id);
            }
        });
        Ok(job)
    }

    pub(super) fn validate_storage_monitors(
        &self,
        workflow: &crate::models::Workflow,
    ) -> Result<()> {
        let scopes = storage_monitors(workflow)?;
        if scopes.is_empty() {
            return Ok(());
        }
        let roots = self.storage_roots()?;
        let local_scope = |id: &str, path: &str| -> Result<Option<std::path::PathBuf>> {
            let Some(root) = roots
                .iter()
                .find(|root| root.id == id && root.available && !is_remote_root(id))
            else {
                return Ok(None);
            };
            let relative = crate::storage_browser::filesystem::relative(path)?;
            Ok(Some(Path::new(&root.path).canonicalize()?.join(relative)))
        };
        for (source, target) in scopes {
            let (target_root, target_path) = target.map_or(("library", ""), |target| {
                (target.root_id.as_str(), target.path.as_str())
            });
            let overlap = if is_remote_root(&source.root_id) {
                source.root_id == target_root
                    && (source.path.trim_matches('/').is_empty()
                        || crate::storage_browser::contains(
                            Path::new(&source.path.trim_matches('/').to_lowercase()),
                            Path::new(&target_path.trim_matches('/').to_lowercase()),
                        ))
            } else {
                match (
                    local_scope(&source.root_id, &source.path)?,
                    local_scope(target_root, target_path)?,
                ) {
                    (Some(source), Some(target)) => {
                        crate::storage_browser::contains(&source, &target)
                    }
                    _ => false,
                }
            };
            if overlap {
                return Err(AppError::new(
                    "workflow_input",
                    "Choose a destination outside the monitored folder.",
                ));
            }
        }
        Ok(())
    }

    pub(crate) async fn list_workflow_storage(
        self: &Arc<Self>,
        request: StorageListRequest,
        cancelled: &AtomicBool,
    ) -> Result<StoragePage> {
        super::resources::cancelled(cancelled)?;
        if let Some((_, connection_id)) = request
            .root_id
            .split_once(':')
            .filter(|_| is_remote_root(&request.root_id))
        {
            return crate::postprocess::preview_cancellable(
                cancelled,
                self.storage_remote_list(StorageRemoteListRequest {
                    connection_id: connection_id.into(),
                    path: request.path,
                }),
            )
            .await;
        }
        let engine = self.clone();
        tokio::task::spawn_blocking(move || engine.storage_list(request))
            .await
            .map_err(|_| AppError::new("internal", "The folder scan stopped."))?
    }

    pub(super) async fn scan_workflow_storage(
        self: &Arc<Self>,
        request: &StorageListRequest,
        cancelled: &AtomicBool,
    ) -> Result<Value> {
        let (_, files) = self
            .scan_transfer_storage(request, MAX_FILES, cancelled)
            .await?;
        Ok(json!({"files": files}))
    }

    pub(super) async fn scan_workflow_storage_changes(
        self: &Arc<Self>,
        run: &WorkflowRun,
        node_id: &str,
        request: &StorageListRequest,
        cancelled: &AtomicBool,
    ) -> Result<Value> {
        let key = format!("{}:{node_id}", run.workflow_id);
        let scope = crate::storage_browser::digest(request)?;
        let previous = self
            .db
            .get::<StorageObservation>("workflow_storage_observations", &key)?;
        if let Some(previous) = previous
            .as_ref()
            .filter(|value| value.run_id == run.id && value.scope == scope)
        {
            return Ok(json!({"files": previous.changes}));
        }
        let (root_revision, files) = self
            .scan_storage(
                request,
                MAX_MONITORED_FILES,
                workflow_media_file,
                true,
                cancelled,
            )
            .await?;
        let mut previous =
            previous.filter(|value| value.scope == scope && value.root_revision == root_revision);
        if let Some(previous) = previous.as_mut() {
            let retry = self.retryable_monitored_paths(run, node_id, previous)?;
            previous.revisions.retain(|path, _| !retry.contains(path));
        }
        let mut candidates = Vec::new();
        let mut revisions = BTreeMap::new();
        let mut output_size = 12;
        for (file, size) in files {
            let (disc_revision, baselined) = if size.is_none() {
                let Some((revision, baselined)) = self
                    .monitored_disc_revision(request, &file, previous.as_ref(), cancelled)
                    .await?
                else {
                    if let Some(revision) = previous
                        .as_ref()
                        .and_then(|value| value.revisions.get(&file.path))
                    {
                        revisions.insert(file.path, revision.clone());
                    }
                    continue;
                };
                (Some(revision), baselined)
            } else {
                (None, false)
            };
            let revision = disc_revision.as_deref().unwrap_or(&file.revision);
            let current = previous
                .as_ref()
                .and_then(|value| value.revisions.get(&file.path));
            if previous.is_some() && !baselined && current.is_none_or(|current| current != revision)
            {
                let entry_size = serde_json::to_vec(&file)?.len() + 1;
                if candidates.len() == MAX_FILES || output_size + entry_size > 60 * 1024 {
                    if let Some(current) = current {
                        revisions.insert(file.path, current.clone());
                    }
                    continue;
                }
                output_size += entry_size;
                candidates.push((file.clone(), disc_revision.clone()));
            }
            revisions.insert(file.path, disc_revision.unwrap_or(file.revision));
        }
        let mut changes = Vec::new();
        if !candidates.is_empty() {
            super::cancellable_wait(2, cancelled).await?;
            let mut folders = HashMap::new();
            for (file, disc_revision) in candidates {
                let parent = file.path.rsplit_once('/').map_or("", |(parent, _)| parent);
                let page = match folders.entry(parent.to_owned()) {
                    std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                    std::collections::hash_map::Entry::Vacant(entry) => {
                        let page = self
                            .list_workflow_storage(
                                StorageListRequest {
                                    path: parent.into(),
                                    ..request.clone()
                                },
                                cancelled,
                            )
                            .await?;
                        if page.root.id != request.root_id || page.root.revision != root_revision {
                            return Err(AppError::new(
                                "storage_changed",
                                "The storage root changed during the scan.",
                            ));
                        }
                        if page.truncated {
                            return Err(scan_limit());
                        }
                        entry.insert(page)
                    }
                };
                let mut unchanged = page.entries.iter().any(|entry| {
                    matches!(
                        (entry.kind, disc_revision.is_some()),
                        (StorageEntryKind::Directory, true) | (StorageEntryKind::File, false)
                    ) && entry.path == file.path
                        && entry.revision == file.revision
                });
                if unchanged {
                    if let Some(revision) = disc_revision {
                        unchanged = self
                            .monitored_disc_revision(request, &file, None, cancelled)
                            .await?
                            .is_some_and(|(current, _)| current == revision);
                    }
                }
                if unchanged {
                    changes.push(file);
                } else if let Some(revision) = previous
                    .as_ref()
                    .and_then(|value| value.revisions.get(&file.path))
                {
                    revisions.insert(file.path, revision.clone());
                } else {
                    revisions.remove(&file.path);
                }
            }
        }
        let output = json!({"files": changes});
        super::expressions::check_output(&output)?;
        super::resources::cancelled(cancelled)?;
        self.db.put(
            "workflow_storage_observations",
            &key,
            &StorageObservation {
                scope,
                root_revision,
                revisions,
                run_id: run.id.clone(),
                changes,
            },
        )?;
        Ok(output)
    }

    async fn monitored_disc_revision(
        self: &Arc<Self>,
        request: &StorageListRequest,
        disc: &StorageFileDownloadRequest,
        previous: Option<&StorageObservation>,
        cancelled: &AtomicBool,
    ) -> Result<Option<(String, bool)>> {
        let (root_revision, files) = self
            .scan_storage(
                &StorageListRequest {
                    path: disc.path.clone(),
                    ..request.clone()
                },
                2000,
                |_| true,
                false,
                cancelled,
            )
            .await?;
        if root_revision != disc.root_revision {
            return Err(AppError::new(
                "storage_changed",
                "The storage root changed during the scan.",
            ));
        }
        if files
            .iter()
            .any(|(file, _)| crate::organize::exclusions::temporary_download(Path::new(&file.path)))
            || !files.iter().any(|(file, size)| {
                let path = Path::new(&file.path);
                size.is_some_and(|size| size > 0.0)
                    && crate::library::supported(path)
                    && crate::organize::bluray_root(path) == Some(Path::new(&disc.path))
            })
        {
            return Ok(None);
        }
        let revision = crate::storage_browser::digest(&(&disc.revision, &files))?;
        // Preserve the baseline from monitors that recorded each disc member separately.
        let baselined = previous
            .filter(|value| !value.revisions.contains_key(&disc.path))
            .is_some_and(|previous| {
                files
                    .iter()
                    .filter(|(file, _)| workflow_media_file(Path::new(&file.path)))
                    .all(|(file, _)| previous.revisions.get(&file.path) == Some(&file.revision))
            });
        Ok(Some((revision, baselined)))
    }

    fn retryable_monitored_paths(
        &self,
        run: &WorkflowRun,
        scan_id: &str,
        observation: &StorageObservation,
    ) -> Result<HashSet<String>> {
        use crate::models::WorkflowAction::OrganizeStorage;
        let mut retry = HashSet::new();
        if observation.changes.is_empty() {
            return Ok(retry);
        }
        let Some(previous) = self
            .db
            .get::<WorkflowRun>("workflow_runs", &observation.run_id)?
        else {
            return Ok(retry);
        };
        let retryable = |code: Option<&str>| {
            matches!(
                code,
                Some("storage_remote" | "connection" | "timeout" | "service_unavailable" | "busy")
            )
        };
        let mut record = |file: &StorageFileDownloadRequest| {
            for changed in &observation.changes {
                if file.root_id == changed.root_id
                    && file.root_revision == changed.root_revision
                    && (Path::new(&changed.path).starts_with(&file.path)
                        || Path::new(&file.path).starts_with(&changed.path))
                {
                    retry.insert(changed.path.clone());
                }
            }
        };
        for node in run.definition.nodes.iter().filter(|node| {
            matches!(node.action, OrganizeStorage { .. })
                && super::ancestors(&run.definition, &node.id).contains(scan_id)
                && super::ancestors(&previous.definition, &node.id).contains(scan_id)
        }) {
            let Some(attempt) = previous
                .nodes
                .iter()
                .find(|attempt| attempt.node_id == node.id)
            else {
                continue;
            };
            let key = format!("{}:{}", previous.id, node.id);
            let Some(plan) = self
                .db
                .get::<StorageOrganization>("workflow_storage_plans", &key)?
            else {
                if attempt.state == crate::models::WorkflowNodeState::Failed
                    && retryable(attempt.error_code.as_deref())
                {
                    if let Some(definition) = previous.definition.nodes.iter().find(|definition| {
                        definition.id == node.id
                            && matches!(definition.action, OrganizeStorage { .. })
                    }) {
                        let context = super::expressions::context(&previous, &node.id);
                        if let Ok(OrganizeStorage { files, .. }) =
                            super::expressions::action(definition, &context)
                        {
                            files.iter().for_each(&mut record);
                        }
                    }
                }
                continue;
            };
            if let Some(transfers) = attempt
                .output
                .as_ref()
                .and_then(|output| output.value["transfers"].as_array())
            {
                for (item, review) in transfers.iter().zip(plan.reviews) {
                    if item["state"] == "failed" && retryable(item["error_code"].as_str()) {
                        record(&review.request.source);
                    }
                }
            }
            for item in plan.unavailable {
                if retryable(item["error_code"].as_str()) {
                    let file: StorageFileDownloadRequest =
                        serde_json::from_value(item["file"].clone())?;
                    record(&file);
                }
            }
        }
        Ok(retry)
    }

    pub(crate) async fn scan_storage_files(
        self: &Arc<Self>,
        request: &StorageListRequest,
        limit: usize,
        include: fn(&Path) -> bool,
        cancelled: &AtomicBool,
    ) -> Result<(String, Vec<StorageFileDownloadRequest>)> {
        let (revision, files) = self
            .scan_storage_files_with_sizes(request, limit, include, cancelled)
            .await?;
        Ok((revision, files.into_iter().map(|(file, _)| file).collect()))
    }

    pub(crate) async fn scan_storage_files_with_sizes(
        self: &Arc<Self>,
        request: &StorageListRequest,
        limit: usize,
        include: fn(&Path) -> bool,
        cancelled: &AtomicBool,
    ) -> Result<(String, Vec<(StorageFileDownloadRequest, f64)>)> {
        let (revision, files) = self
            .scan_storage(request, limit, include, false, cancelled)
            .await?;
        Ok((
            revision,
            files
                .into_iter()
                .filter_map(|(file, size)| size.map(|size| (file, size)))
                .collect(),
        ))
    }

    pub(crate) async fn scan_transfer_storage(
        self: &Arc<Self>,
        request: &StorageListRequest,
        limit: usize,
        cancelled: &AtomicBool,
    ) -> Result<(String, Vec<StorageFileDownloadRequest>)> {
        let (revision, files) = self
            .scan_storage(request, limit, workflow_media_file, true, cancelled)
            .await?;
        Ok((revision, files.into_iter().map(|(file, _)| file).collect()))
    }

    async fn scan_storage(
        self: &Arc<Self>,
        request: &StorageListRequest,
        limit: usize,
        include: fn(&Path) -> bool,
        group_bluray: bool,
        cancelled: &AtomicBool,
    ) -> Result<(String, Vec<(StorageFileDownloadRequest, Option<f64>)>)> {
        let mut folders = VecDeque::from([(request.path.clone(), 0, None)]);
        let mut seen = HashSet::new();
        let mut files = Vec::new();
        let mut root_revision = None;
        while let Some((path, depth, folder_revision)) = folders.pop_front() {
            if cancelled.load(Ordering::Relaxed) {
                return Err(AppError::new("cancelled", "Workflow cancelled."));
            }
            let page = self
                .list_workflow_storage(
                    StorageListRequest {
                        path,
                        ..request.clone()
                    },
                    cancelled,
                )
                .await?;
            let revision = root_revision.get_or_insert(page.root.revision.clone());
            if page.root.id != request.root_id || *revision != page.root.revision {
                return Err(AppError::new(
                    "storage_changed",
                    "The storage root changed during the scan.",
                ));
            }
            if page.truncated || !seen.insert(page.path.clone()) {
                return Err(scan_limit());
            }
            if group_bluray && !page.path.is_empty() && contains_bluray(&page) {
                if files.len() == limit {
                    return Err(scan_limit());
                }
                let folder_revision = if let Some(revision) = folder_revision {
                    revision
                } else {
                    let parent = page.path.rsplit_once('/').map_or("", |(parent, _)| parent);
                    let parent = self
                        .list_workflow_storage(
                            StorageListRequest {
                                path: parent.into(),
                                ..request.clone()
                            },
                            cancelled,
                        )
                        .await?;
                    if parent.truncated
                        || parent.root.id != request.root_id
                        || &parent.root.revision != revision
                    {
                        return Err(AppError::new(
                            "storage_changed",
                            "The source folder changed during the scan.",
                        ));
                    }
                    parent
                        .entries
                        .into_iter()
                        .find(|entry| {
                            entry.path == page.path
                                && matches!(entry.kind, StorageEntryKind::Directory)
                        })
                        .map(|entry| entry.revision)
                        .ok_or_else(|| {
                            AppError::new(
                                "storage_changed",
                                "The source folder changed during the scan.",
                            )
                        })?
                };
                files.push((
                    StorageFileDownloadRequest {
                        root_id: request.root_id.clone(),
                        root_revision: revision.clone(),
                        path: page.path,
                        revision: folder_revision,
                    },
                    None,
                ));
                continue;
            }
            for entry in page.entries {
                if !request.show_hidden
                    && (entry.hidden
                        || (group_bluray
                            && crate::organize::exclusions::ignored_name(entry.name.as_ref())))
                {
                    continue;
                }
                match entry.kind {
                    StorageEntryKind::Directory => {
                        if depth == MAX_DEPTH || folders.len() + seen.len() >= MAX_FOLDERS {
                            return Err(scan_limit());
                        }
                        folders.push_back((entry.path, depth + 1, Some(entry.revision)));
                    }
                    StorageEntryKind::File
                        if !entry.revision.is_empty() && include(Path::new(&entry.name)) =>
                    {
                        if files.len() == limit {
                            return Err(scan_limit());
                        }
                        files.push((
                            StorageFileDownloadRequest {
                                root_id: request.root_id.clone(),
                                root_revision: revision.clone(),
                                path: entry.path,
                                revision: entry.revision,
                            },
                            Some(entry.size),
                        ));
                    }
                    _ => {}
                }
            }
        }
        files.sort_by(|(left, _), (right, _)| left.path.cmp(&right.path));
        Ok((root_revision.unwrap_or_default(), files))
    }

    pub(super) async fn recognize_workflow_storage(
        self: &Arc<Self>,
        run_id: &str,
        files: &[StorageFileDownloadRequest],
        cancelled: &AtomicBool,
    ) -> Result<Value> {
        Ok(serde_json::to_value(
            self.recognize_storage_files(Some(run_id), files, None, false, cancelled)
                .await?,
        )?)
    }

    async fn recognize_storage_files<'files>(
        self: &Arc<Self>,
        run_id: Option<&str>,
        files: &'files [StorageFileDownloadRequest],
        manual: Option<&StorageRecognition<'_>>,
        prefer_organized_identity: bool,
        cancelled: &AtomicBool,
    ) -> Result<RecognizedStorage<'files>> {
        if files.len() > MAX_FILES {
            return Err(scan_limit());
        }
        let words = match run_id {
            Some(run_id) => self.pin_workflow_recognition(run_id)?,
            None => self.recognition_words(&[])?,
        };
        let mut folders = HashMap::new();
        let mut seen = HashSet::new();
        let mut matches = Vec::new();
        let mut unrecognized = Vec::new();
        let mut below_minimum = Vec::new();
        let mut media_cache = HashMap::<_, Option<crate::models::Media>>::new();
        let mut episode_orders = HashMap::<_, Media>::new();
        let skip_tv_extras =
            run_id.is_some() || manual.is_some_and(|selection| selection.skip_tv_extras);
        let mut media_ids = HashSet::new();
        let mut medias = Vec::new();
        let mut remote_matches = HashMap::new();
        if manual.is_none_or(|selection| selection.media.is_none() && selection.history.is_none()) {
            let entries: Vec<_> = self
                .saved_remote_library_files(files)?
                .into_iter()
                .filter(|entry| {
                    let media = if prefer_organized_identity {
                        entry.scrape_media()
                    } else {
                        entry.manual_match()
                    };
                    media.is_some_and(|media| {
                        manual
                            .and_then(|selection| selection.kind)
                            .is_none_or(|kind| kind == media.kind)
                    })
                })
                .collect();
            remote_matches.extend(
                entries
                    .iter()
                    .map(|entry| ((entry.file.root_id.clone(), entry.file.path.clone()), None)),
            );
            let verified = crate::postprocess::preview_cancellable(cancelled, async {
                Ok(self.verify_remote_library_files(entries).await)
            })
            .await?;
            for entry in verified {
                remote_matches.insert(
                    (entry.file.root_id.clone(), entry.file.path.clone()),
                    Some(entry),
                );
            }
        }
        for file in files {
            super::resources::cancelled(cancelled)?;
            let (parent, name) = file.path.rsplit_once('/').unwrap_or(("", &file.path));
            if !seen.insert((
                &file.root_id,
                &file.root_revision,
                &file.path,
                &file.revision,
            )) {
                continue;
            }
            let folder = match folders.entry((&file.root_id, parent)) {
                std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::hash_map::Entry::Vacant(entry) => {
                    let page = self
                        .list_workflow_storage(
                            StorageListRequest {
                                root_id: file.root_id.clone(),
                                path: parent.into(),
                                show_hidden: true,
                            },
                            cancelled,
                        )
                        .await?;
                    if page.truncated {
                        return Err(scan_limit());
                    }
                    entry.insert(page)
                }
            };
            let existing = folder
                .entries
                .iter()
                .find(|entry| entry.path == file.path && entry.revision == file.revision);
            let Some(existing) = existing.filter(|_| {
                folder.root.id == file.root_id
                    && folder.root.revision == file.root_revision
                    && !file.revision.is_empty()
            }) else {
                return Err(AppError::new(
                    "storage_changed",
                    "A selected file changed. Scan its folder again.",
                ));
            };
            let disc = match existing.kind {
                StorageEntryKind::Directory => {
                    let directory = self
                        .list_workflow_storage(
                            StorageListRequest {
                                root_id: file.root_id.clone(),
                                path: file.path.clone(),
                                show_hidden: true,
                            },
                            cancelled,
                        )
                        .await?;
                    if directory.root.id != file.root_id
                        || directory.root.revision != file.root_revision
                        || directory.truncated
                    {
                        return Err(AppError::new(
                            "storage_changed",
                            "The selected folder changed.",
                        ));
                    }
                    if !contains_bluray(&directory) {
                        continue;
                    }
                    Some(directory)
                }
                StorageEntryKind::File if crate::library::supported(Path::new(name)) => None,
                _ => continue,
            };
            if disc.is_none()
                && manual.is_some_and(|selection| {
                    selection.min_bytes > 0.0 && existing.size <= selection.min_bytes
                })
            {
                below_minimum.push(file.path.clone());
                continue;
            }
            let organized =
                if prefer_organized_identity && disc.is_none() && !is_remote_root(&file.root_id) {
                    self.organized_storage_item(&folder.root, file)?
                } else {
                    None
                };
            let history = manual.and_then(|selection| selection.history);
            let saved = history.and_then(|matches| matches.get(&file.path));
            if history.is_some() && saved.is_none() {
                unrecognized.push(file);
                continue;
            }
            let remote_match = match remote_matches.get(&(file.root_id.clone(), file.path.clone()))
            {
                Some(Some(entry))
                    if entry.file.root_revision == file.root_revision
                        && entry.file.revision == file.revision =>
                {
                    Some(entry)
                }
                Some(_) => {
                    unrecognized.push(file);
                    continue;
                }
                None => None,
            };
            let bluray = disc.is_some()
                || ((organized.is_some() || remote_match.is_some())
                    && crate::organize::bluray_root(Path::new(&file.path)).is_some());
            let bluray_path;
            let path = if disc.is_some() {
                bluray_path = Path::new(&file.path).with_file_name(format!("{name}.m2ts"));
                bluray_path.as_path()
            } else {
                Path::new(&file.path)
            };
            let explicit_movie = manual
                .and_then(|selection| selection.media)
                .or_else(|| saved.map(|item| &item.media))
                .is_some_and(|media| media.kind == "movie");
            let prior = saved
                .filter(|item| item.recognition.is_some())
                .or(organized.as_ref());
            let (mut recognition, tmdb_id, imdb_id) = if let Some(item) = prior {
                (
                    item.recognition.clone().unwrap_or_default(),
                    Some(item.media.id),
                    item.media.imdb_id.clone(),
                )
            } else if let Some(entry) = remote_match {
                (
                    entry.recognition.clone(),
                    entry.media.as_ref().map(|media| media.id),
                    entry.media.as_ref().and_then(|media| media.imdb_id.clone()),
                )
            } else if explicit_movie {
                (
                    words.recognize(
                        path.file_stem()
                            .and_then(|stem| stem.to_str())
                            .unwrap_or(name),
                    )?,
                    None,
                    None,
                )
            } else {
                let hints = hints::infer(Path::new(""), path, &words)?;
                (hints.recognition, hints.tmdb, hints.imdb)
            };
            let selected_season = manual.and_then(|selection| selection.season);
            if recognition.season_conflict == Some(true)
                && !explicit_movie
                && selected_season.is_none()
            {
                unrecognized.push(file);
                continue;
            }
            if let Some(season) = selected_season {
                recognition.season = Some(season);
                recognition.season_conflict = None;
            }
            if let Some(format) = manual.and_then(|selection| selection.episode_format) {
                if !format.apply(name, &mut recognition)? {
                    unrecognized.push(file);
                    continue;
                }
            }
            let selected_kind = manual
                .and_then(|selection| {
                    selection
                        .kind
                        .or_else(|| selection.media.map(|media| media.kind.as_str()))
                })
                .or_else(|| saved.map(|item| item.media.kind.as_str()));
            match selected_kind {
                Some("movie") => {
                    recognition.season = None;
                    recognition.season_conflict = None;
                    recognition.episodes.clear();
                }
                Some("tv") if recognition.season.is_none() => recognition.season = Some(1),
                _ => (),
            }
            let selected_media = manual
                .and_then(|selection| selection.media)
                .or_else(|| organized.as_ref().map(|item| &item.media))
                .or_else(|| remote_match.and_then(|entry| entry.media.as_ref()))
                .or_else(|| saved.map(|item| &item.media));
            let sidecar_media = if selected_media.is_none()
                && (!prefer_organized_identity || is_remote_root(&file.root_id))
            {
                let mut identified = recognition.clone();
                match self
                    .match_storage_video_sidecars(
                        file,
                        disc.as_ref().unwrap_or(folder),
                        &mut identified,
                        (tmdb_id, imdb_id.as_deref()),
                        cancelled,
                    )
                    .await
                {
                    Ok(Some(media)) if selected_kind.is_none_or(|kind| kind == media.kind) => {
                        recognition = identified;
                        Some(media)
                    }
                    Ok(Some(_)) => {
                        unrecognized.push(file);
                        continue;
                    }
                    Ok(None) => None,
                    Err(error)
                        if matches!(
                            error.code.as_str(),
                            "nfo_invalid" | "nfo_identity" | "nfo_limit" | "storage_download_size"
                        ) =>
                    {
                        unrecognized.push(file);
                        continue;
                    }
                    Err(error) => return Err(error),
                }
            } else {
                None
            };
            recognition.tmdb_ids = tmdb_id.map(|id| vec![id]);
            recognition.imdb_id = imdb_id;
            let key = (
                tmdb_id,
                recognition.imdb_id.clone(),
                recognition.title.clone(),
                recognition.year,
                recognition.season,
                recognition.tmdb_tv.unwrap_or_else(|| {
                    recognition.season.is_some() || !recognition.episodes.is_empty()
                }),
            );
            let media = if let Some(media) = selected_media.cloned().or(sidecar_media) {
                Some(media)
            } else {
                match media_cache.entry(key) {
                    std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                    std::collections::hash_map::Entry::Vacant(entry) => {
                        let media = self
                            .match_workflow_release_media(&recognition, cancelled)
                            .await?;
                        entry.insert(media)
                    }
                }
                .clone()
            };
            if let Some(mut media) = media {
                if skip_tv_extras
                    && media.kind == "tv"
                    && !bluray
                    && crate::organize::unnumbered_tv_extra(path, &recognition)
                {
                    unrecognized.push(file);
                    continue;
                }
                if prior.is_none() && remote_match.is_none() && !bluray {
                    crate::organize::apply_folder_quality(path, &words, &media, &mut recognition)?;
                }
                if media.episode_group.is_some() {
                    let Some(season) = recognition
                        .season
                        .filter(|_| !recognition.episodes.is_empty())
                    else {
                        unrecognized.push(file);
                        continue;
                    };
                    let language = self.settings()?.language;
                    let key = (
                        media.id,
                        media.episode_group.clone(),
                        media.episode_order_revision.clone(),
                    );
                    let pinned = match episode_orders.entry(key) {
                        std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                        std::collections::hash_map::Entry::Vacant(entry) => entry.insert(
                            crate::postprocess::preview_cancellable(
                                cancelled,
                                self.pin_episode_order(&media),
                            )
                            .await?,
                        ),
                    };
                    media.episode_order_revision = pinned.episode_order_revision.clone();
                    let order = match crate::postprocess::preview_cancellable(
                        cancelled,
                        self.ordered_season(&media, season, &language),
                    )
                    .await
                    {
                        Ok(order) => order,
                        Err(error) if error.code == "episode_group_scope" => {
                            unrecognized.push(file);
                            continue;
                        }
                        Err(error) => return Err(error),
                    };
                    if recognition.episodes.iter().any(|episode| {
                        !order.episodes.iter().any(|entry| entry.episode == *episode)
                    }) {
                        unrecognized.push(file);
                        continue;
                    }
                }
                matches.push(StorageMatch {
                    file,
                    media: media.clone(),
                    season: recognition.season,
                    episodes: recognition.episodes.clone(),
                    recognition,
                    bluray,
                });
                if media_ids.insert((media.kind.clone(), media.id, media.episode_group.clone())) {
                    medias.push(media);
                }
            } else {
                unrecognized.push(file);
            }
        }
        super::resources::cancelled(cancelled)?;
        Ok(RecognizedStorage {
            matches,
            unrecognized,
            below_minimum,
            medias,
        })
    }

    fn organized_storage_item(
        &self,
        root: &StorageRoot,
        file: &StorageFileDownloadRequest,
    ) -> Result<Option<LibraryItem>> {
        let relative = crate::storage_browser::filesystem::relative(&file.path)?;
        // Resolve the root first: canonical paths can differ from the configured
        // spelling (for example Windows short names), while records are keyed
        // by the canonical path.
        let Ok((root_path, _)) = crate::library::trusted_root(&root.path) else {
            return Ok(None);
        };
        let path = root_path.join(relative);
        let Some(path) = path.to_str() else {
            return Ok(None);
        };
        let key = crate::library::path_key(Path::new(path));
        let download_id = self
            .db
            .organized_download_file(path)?
            .filter(|receipt| {
                receipt.destination_revision.as_deref() == Some(file.revision.as_str())
            })
            .and_then(|receipt| receipt.library_item_id);
        let id = match download_id {
            Some(id) => id,
            None => {
                let stored = self
                    .db
                    .get::<(String, String)>("storage_organized_videos", &key)?;
                let Some((id, _)) = stored.filter(|(_, revision)| revision == &file.revision)
                else {
                    return Ok(None);
                };
                id
            }
        };
        Ok(self.db.get::<LibraryItem>("library", &id)?.filter(|item| {
            item.media.provider == MetadataProviderKind::Tmdb
                && crate::library::absolute_key(Path::new(&item.path)) == key
        }))
    }

    async fn selected_subtitle_videos(
        self: &Arc<Self>,
        files: &[StorageFileDownloadRequest],
        selection: &StorageRecognition<'_>,
        exclusions: &[fancy_regex::Regex],
        cancelled: &AtomicBool,
    ) -> Result<HashMap<usize, Option<StorageFileDownloadRequest>>> {
        let mut folders = HashMap::new();
        let mut owners = HashMap::new();
        for (index, subtitle) in files.iter().enumerate().filter(|(_, file)| {
            selection
                .standalone_subtitles
                .contains(&(file.root_id.clone(), file.path.clone()))
        }) {
            let path = Path::new(&subtitle.path);
            let parent = path.parent().unwrap_or_else(|| Path::new(""));
            let directories = std::iter::once(parent).chain(
                parent
                    .ancestors()
                    .take(2)
                    .filter(|folder| subtitle_folder(folder))
                    .filter_map(Path::parent),
            );
            let mut candidates = Vec::new();
            for directory in directories {
                let directory = directory.to_str().ok_or_else(|| {
                    AppError::new("storage_path", "The subtitle folder path is invalid.")
                })?;
                let page = match folders.entry((&subtitle.root_id, directory)) {
                    std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                    std::collections::hash_map::Entry::Vacant(entry) => entry.insert(
                        self.list_workflow_storage(
                            StorageListRequest {
                                root_id: subtitle.root_id.clone(),
                                path: directory.into(),
                                show_hidden: false,
                            },
                            cancelled,
                        )
                        .await?,
                    ),
                };
                if page.truncated {
                    return Err(scan_limit());
                }
                if page.root.id != subtitle.root_id || page.root.revision != subtitle.root_revision
                {
                    return Err(AppError::new(
                        "storage_changed",
                        "The subtitle folder changed. Scan again.",
                    ));
                }
                candidates.extend(page.entries.iter().filter_map(|entry| {
                    let video = Path::new(&entry.path);
                    if !matches!(entry.kind, StorageEntryKind::File)
                        || entry.revision.is_empty()
                        || !crate::library::supported(video)
                        || crate::organize::bluray_root(video).is_some()
                    {
                        return None;
                    }
                    let (score, _, _) = workflow_sidecar_suffix(path, video)?;
                    Some((
                        score,
                        StorageFileDownloadRequest {
                            path: entry.path.clone(),
                            revision: entry.revision.clone(),
                            ..subtitle.clone()
                        },
                    ))
                }));
            }
            candidates.sort_unstable_by_key(|(score, _)| std::cmp::Reverse(*score));
            let mut ranked = candidates.into_iter();
            let owner = match ranked.next() {
                Some((score, entry))
                    if ranked.next().is_none_or(|(next, _)| next < score)
                        && !crate::organize::exclusions::blocked(exclusions, &entry.path)? =>
                {
                    Some(entry)
                }
                _ => None,
            };
            owners.insert(index, owner);
        }
        Ok(owners)
    }

    async fn plan_storage_organization(
        self: &Arc<Self>,
        run_id: Option<&str>,
        files: &[StorageFileDownloadRequest],
        target: &StorageListRequest,
        mode: StorageTransferMode,
        manual: Option<&StorageRecognition<'_>>,
        cancelled: &AtomicBool,
    ) -> Result<StorageOrganization> {
        if manual.is_some() {
            self.prune_storage_organization_reviews()?;
        }
        let folder = self
            .list_workflow_storage(target.clone(), cancelled)
            .await?;
        if folder.root.id != target.root_id {
            return Err(AppError::new(
                "storage_changed",
                "The destination storage root changed.",
            ));
        }
        let exclusions = self.transfer_exclusions()?;
        let files = files
            .iter()
            .filter(|file| {
                !crate::organize::exclusions::ignored_relative_path(Path::new(&file.path))
            })
            .cloned()
            .collect::<Vec<_>>();
        let files = self.group_storage_discs(&files, cancelled).await?;
        let mut files = files
            .into_iter()
            .filter_map(|file| {
                match crate::organize::exclusions::blocked(&exclusions, &file.path) {
                    Ok(true) => None,
                    Ok(false) => Some(Ok(file)),
                    Err(error) => Some(Err(error)),
                }
            })
            .collect::<Result<Vec<_>>>()?;
        let mut previously_organized = Vec::new();
        let mut previous_destinations = Vec::new();
        if manual.is_some_and(|request| request.skip_success) {
            let completed_paths = self.completed_storage_organization_paths()?;
            let organized: HashSet<_> = self
                .db
                .video_organization_history()?
                .into_iter()
                .filter_map(|record| record.source)
                .map(|path| crate::library::path_key(Path::new(&path)))
                .collect();
            let roots: HashMap<_, _> = self
                .storage_roots()?
                .into_iter()
                .filter(|root| !is_remote_root(&root.id))
                .map(|root| (root.id, root.path))
                .collect();
            files.retain(|file| {
                let completed = completed_paths.contains(&(
                    file.root_id.clone(),
                    file.root_revision.clone(),
                    file.path.clone(),
                )) || roots.get(&file.root_id).is_some_and(|root| {
                    let path = Path::new(root).join(&file.path);
                    organized.contains(&crate::library::path_key(&path))
                });
                if completed {
                    previously_organized.push(file.clone());
                }
                !completed
            });
        }
        let subtitle_owners = match manual {
            Some(selection) => {
                self.selected_subtitle_videos(&files, selection, &exclusions, cancelled)
                    .await?
            }
            None => HashMap::new(),
        };
        let mut recognition_files = files.clone();
        for owner in subtitle_owners.values().flatten() {
            if !recognition_files
                .iter()
                .any(|file| file.root_id == owner.root_id && file.path == owner.path)
            {
                recognition_files.push(owner.clone());
            }
        }
        let recognized = self
            .recognize_storage_files(run_id, &recognition_files, manual, false, cancelled)
            .await?;
        let settings = self.settings()?;
        let policy = self.classification_library()?.state.policy;
        let renderer = Renderer::new(&settings.naming)?;
        let customization = self.naming_customization_matcher()?;
        let mut destinations = HashSet::new();
        let mut requests = Vec::new();
        let mut reviews = Vec::new();
        let mut prerequisites = Vec::new();
        let mut completed_copies = None;
        let mut unavailable = Vec::new();
        let mut scrape_sources = HashMap::new();
        let mut library_sources = HashMap::new();
        let mut matched_subtitles = HashSet::new();
        let multiple_files = recognized
            .matches
            .iter()
            .filter(|item| !item.bluray)
            .take(2)
            .count()
            > 1;
        for item in recognized.matches {
            let name = item.file.path.rsplit('/').next().unwrap_or_default();
            let bluray_filename;
            let filename = if item.bluray {
                bluray_filename = format!("{name}.m2ts");
                &bluray_filename
            } else {
                name
            };
            let (media, mut classification) = crate::postprocess::preview_cancellable(
                cancelled,
                self.classify_media(&item.media, &policy, None),
            )
            .await?;
            if let (Some(snapshot), Some(include)) = (
                classification.as_mut(),
                manual.and_then(|selection| selection.category_folders),
            ) {
                snapshot.category_folders = include;
            }
            let media = &media;
            let catalog = if naming::needs_catalog(&settings.naming, media) {
                let season = item
                    .season
                    .filter(|_| naming::needs_season_catalog(&settings.naming));
                Some(
                    crate::postprocess::preview_cancellable(
                        cancelled,
                        self.naming_catalog(media, season.as_slice(), &settings.language),
                    )
                    .await?,
                )
            } else {
                None
            };
            let path = renderer.path_in_context(
                &settings.naming,
                media,
                filename,
                multiple_files && !item.bluray,
                RenderContext {
                    recognition: Some(&item.recognition),
                    classification: classification.as_ref(),
                    catalog: catalog.as_ref(),
                    customization: &customization,
                },
            )?;
            let path = if item.bluray {
                crate::organize::bluray_destination(&path, media, name, &item.recognition)
            } else if let Some(disc) = crate::organize::disc_folder(
                &item.recognition,
                Path::new(&item.file.path),
                Some(Path::new("")),
            ) {
                crate::organize::with_disc_folder(&path, &disc)
            } else {
                path
            };
            let path = if let Some(manual) = manual {
                let default_type = if media.kind == "tv" { "TV" } else { "Movies" };
                let mut prefix = std::path::PathBuf::new();
                let path = if let Some(include) = manual.type_folder.or(manual.media_type_folder) {
                    if include {
                        prefix.push(match (manual.type_folder.is_some(), media.kind.as_str()) {
                            (true, "tv") => "电视剧",
                            (true, _) => "电影",
                            (false, _) => default_type,
                        });
                    }
                    path.strip_prefix(default_type).unwrap_or(&path)
                } else {
                    &path
                };
                if manual.category_folder {
                    if let Some(category) = classification
                        .as_ref()
                        .and_then(|snapshot| snapshot.effective.as_ref())
                    {
                        for component in &category.path {
                            prefix.push(crate::storage_browser::filesystem::relative(component)?);
                        }
                    }
                }
                prefix.join(path)
            } else {
                path
            };
            let relative = path.to_string_lossy().replace('\\', "/");
            let (parent, name) = relative.rsplit_once('/').unwrap_or(("", &relative));
            let directory = [folder.path.as_str(), parent]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join("/");
            let target = StorageTransferTarget {
                root_id: folder.root.id.clone(),
                root_revision: folder.root.revision.clone(),
                directory,
                name: name.into(),
            };
            let video = if files
                .iter()
                .any(|file| file.root_id == item.file.root_id && file.path == item.file.path)
            {
                let index = requests.len();
                if manual.is_some_and(|selection| selection.scrape) {
                    scrape_sources.insert(index, (media.clone(), item.recognition.clone()));
                }
                if (run_id.is_some()
                    || target.root_id == "library"
                    || is_remote_root(&target.root_id))
                    && !matches!(mode, StorageTransferMode::Softlink)
                {
                    library_sources.insert(
                        index,
                        OrganizationVideo {
                            media: media.clone(),
                            recognition: item.recognition.clone(),
                            classification,
                            bluray: item.bluray,
                        },
                    );
                }
                requests.push((
                    None,
                    StorageTransferRequest {
                        source: item.file.clone(),
                        mode,
                        target: target.clone(),
                    },
                ));
                Some(index)
            } else {
                None
            };
            if item.bluray {
                continue;
            }
            for (index, subtitle) in files.iter().enumerate().filter(|(_, file)| {
                file.root_id == item.file.root_id && file.root_revision == item.file.root_revision
            }) {
                let subtitle_path = Path::new(&subtitle.path);
                let video_path = Path::new(&item.file.path);
                let explicit = subtitle_owners.get(&index);
                let owns_subtitle = match explicit {
                    Some(Some(owner)) => {
                        owner.path == item.file.path && owner.revision == item.file.revision
                    }
                    Some(None) => video.is_some() && subtitle_path.parent() != video_path.parent(),
                    None => video.is_some(),
                };
                if !owns_subtitle {
                    continue;
                }
                let language = &settings.subtitle_default_language;
                let Some(subtitle_name) =
                    workflow_sidecar_name(subtitle_path, video_path, name, language)
                else {
                    continue;
                };
                if explicit.and_then(Option::as_ref).is_none()
                    && files.iter().chain(&previously_organized).any(|other| {
                        other.root_id == item.file.root_id
                            && other.root_revision == item.file.root_revision
                            && competing_subtitle_video(
                                subtitle_path,
                                video_path,
                                Path::new(&other.path),
                            )
                    })
                {
                    continue;
                }
                if explicit.is_some() {
                    matched_subtitles.insert(index);
                }
                requests.push((
                    video,
                    StorageTransferRequest {
                        source: subtitle.clone(),
                        mode,
                        target: StorageTransferTarget {
                            name: subtitle_name,
                            ..target.clone()
                        },
                    },
                ));
            }
        }
        let mut admitted = HashMap::new();
        let mut scrape = HashMap::new();
        let mut videos = HashMap::new();
        for (index, (video, request)) in requests.into_iter().enumerate() {
            let destination = sidecar_path(
                &request.target.root_id,
                &request.target.directory,
                &request.target.name,
            );
            if !destinations.insert(destination.to_lowercase()) {
                return Err(AppError::new(
                    "storage_exists",
                    "Two files would use the same organization destination.",
                ));
            }
            let prerequisite = if let Some(video) = video {
                let Some(dependency) = admitted.get(&video) else {
                    unavailable.push(json!({
                        "file": request.source, "destination": destination,
                        "error_code": "storage_transfer_source",
                    }));
                    continue;
                };
                *dependency
            } else {
                None
            };
            match crate::postprocess::preview_cancellable(
                cancelled,
                self.preview_storage_organization_transfer(request.clone()),
            )
            .await
            {
                Ok(review) => {
                    if video.is_none() {
                        admitted.insert(index, Some(reviews.len()));
                    }
                    if let Some(source) = scrape_sources.remove(&index) {
                        scrape.insert(reviews.len(), source);
                    }
                    if let Some(video) = library_sources.remove(&index) {
                        videos.insert(reviews.len(), video);
                    }
                    reviews.push(review);
                    prerequisites.push(prerequisite);
                }
                Err(error) if error.code == "cancelled" => return Err(error),
                Err(error) if error.code == "storage_exists" => {
                    if completed_copies.is_none() {
                        completed_copies = Some(self.completed_storage_organization_copies()?);
                    }
                    let signature = crate::storage_browser::digest(&request)?;
                    if let Some(destination) = completed_copies.as_ref().and_then(|copies| copies.get(&signature)) {
                        if let Some(file) = destination {
                            previous_destinations.push(file.clone());
                        }
                        if video.is_none() {
                            admitted.insert(index, None);
                        }
                        previously_organized.push(request.source);
                    } else {
                        unavailable.push(json!({
                            "file": request.source, "destination": destination, "error_code": error.code,
                        }));
                    }
                }
                Err(error) => unavailable.push(
                    json!({"file":request.source,"destination":destination,"error_code":error.code}),
                ),
            }
        }
        self.check_classification_revision(&policy.revision)?;
        Ok(StorageOrganization {
            reviews,
            prerequisites,
            previously_organized,
            previous_destinations,
            unavailable,
            unrecognized: recognized
                .unrecognized
                .into_iter()
                .filter(|video| {
                    files
                        .iter()
                        .any(|file| file.root_id == video.root_id && file.path == video.path)
                })
                .cloned()
                .chain(
                    files
                        .iter()
                        .enumerate()
                        .filter(|(index, _)| {
                            subtitle_owners.contains_key(index)
                                && !matched_subtitles.contains(index)
                        })
                        .map(|(_, file)| file.clone()),
                )
                .collect(),
            below_minimum: recognized.below_minimum,
            scrape,
            videos,
        })
    }

    async fn group_storage_discs(
        self: &Arc<Self>,
        files: &[StorageFileDownloadRequest],
        cancelled: &AtomicBool,
    ) -> Result<Vec<StorageFileDownloadRequest>> {
        let mut selected = Vec::new();
        let mut pages = HashMap::new();
        let mut seen = HashSet::new();
        for file in files {
            let path = Path::new(&file.path);
            let Some(disc) = crate::organize::bluray_root(path)
                .and_then(Path::to_str)
                .filter(|path| !path.is_empty())
            else {
                if seen.insert((file.root_id.clone(), file.path.clone())) {
                    selected.push(file.clone());
                }
                continue;
            };
            let mut entry = None;
            for selected_path in [file.path.as_str(), disc] {
                let parent = selected_path
                    .rsplit_once('/')
                    .map_or("", |(parent, _)| parent);
                let page = match pages.entry((&file.root_id, parent)) {
                    std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                    std::collections::hash_map::Entry::Vacant(entry) => entry.insert(
                        self.list_workflow_storage(
                            StorageListRequest {
                                root_id: file.root_id.clone(),
                                path: parent.into(),
                                show_hidden: true,
                            },
                            cancelled,
                        )
                        .await?,
                    ),
                };
                if page.truncated
                    || page.root.id != file.root_id
                    || page.root.revision != file.root_revision
                {
                    return Err(AppError::new(
                        "storage_changed",
                        "The Blu-ray folder changed.",
                    ));
                }
                entry = Some(
                    page.entries
                        .iter()
                        .find(|entry| {
                            entry.path == selected_path
                                && if selected_path == disc {
                                    matches!(entry.kind, StorageEntryKind::Directory)
                                } else {
                                    matches!(entry.kind, StorageEntryKind::File)
                                        && entry.revision == file.revision
                                }
                        })
                        .cloned()
                        .ok_or_else(|| {
                            AppError::new("storage_changed", "The Blu-ray folder changed.")
                        })?,
                );
            }
            if let Some(entry) =
                entry.filter(|entry| seen.insert((file.root_id.clone(), entry.path.clone())))
            {
                selected.push(StorageFileDownloadRequest {
                    path: entry.path.clone(),
                    revision: entry.revision.clone(),
                    ..file.clone()
                });
            }
        }
        Ok(selected)
    }

    pub(super) async fn preview_workflow_storage_organization(
        self: &Arc<Self>,
        run_id: &str,
        files: &[StorageFileDownloadRequest],
        target: &StorageListRequest,
        cancelled: &AtomicBool,
    ) -> Result<Value> {
        let mut plan = self
            .plan_storage_organization(
                Some(run_id),
                files,
                target,
                StorageTransferMode::Copy,
                None,
                cancelled,
            )
            .await?;
        plan.videos.clear();
        Ok(serde_json::to_value(plan)?)
    }

    pub(super) async fn organize_workflow_storage(
        self: &Arc<Self>,
        run_id: &str,
        node_id: &str,
        files: &[StorageFileDownloadRequest],
        target: &StorageListRequest,
        cancelled: &Arc<AtomicBool>,
    ) -> Result<Value> {
        let key = format!("{run_id}:{node_id}");
        let plan = match self
            .db
            .get::<StorageOrganization>("workflow_storage_plans", &key)?
        {
            Some(plan) => plan,
            None => {
                let plan = self
                    .plan_storage_organization(
                        Some(run_id),
                        files,
                        target,
                        StorageTransferMode::Copy,
                        None,
                        cancelled,
                    )
                    .await?;
                super::resources::cancelled(cancelled)?;
                self.db.put("workflow_storage_plans", &key, &plan)?;
                plan
            }
        };
        let transfer = self
            .transfer_workflow_storage_batch(
                run_id,
                node_id,
                &plan.reviews,
                &plan.prerequisites,
                Some(&plan.videos),
                cancelled,
            )
            .await?;
        self.refresh_organized_storage(&plan, &transfer, cancelled)
            .await?;
        let mut organized = Vec::new();
        let mut destinations = plan.previous_destinations;
        if let Some(transfers) = transfer["transfers"].as_array() {
            for (item, review) in transfers.iter().zip(&plan.reviews) {
                if item["state"] != "completed" {
                    continue;
                }
                if crate::library::supported(Path::new(&review.request.source.path)) {
                    organized.push(&review.request.source);
                }
                if let Some(id) = item["job_id"].as_str() {
                    if let Some(file) = self
                        .db
                        .get::<StorageFileDownloadRequest>("storage_transfer_destinations", id)?
                    {
                        destinations.push(file);
                    }
                }
            }
        }
        organized.extend(
            plan.previously_organized
                .iter()
                .filter(|file| crate::library::supported(Path::new(&file.path))),
        );
        let mut output = json!({
            "files": organized,
            "transfers": transfer["transfers"],
            "all_completed": transfer["all_completed"] == true && plan.unavailable.is_empty() && plan.unrecognized.is_empty(),
            "previously_organized": plan.previously_organized,
            "unavailable": plan.unavailable,
            "unrecognized": plan.unrecognized,
        });
        let mut omitted = 0;
        loop {
            output["destinations"] = json!(destinations);
            output["destinations_omitted"] = json!(omitted);
            if super::expressions::check_output(&output).is_ok() || destinations.pop().is_none() {
                return Ok(output);
            }
            omitted += 1;
        }
    }

    pub(crate) async fn organize_storage_selection(
        self: &Arc<Self>,
        files: &[StorageFileDownloadRequest],
        target: &StorageListRequest,
        target_revision: &str,
        mode: StorageTransferMode,
        preview: bool,
        manual: &StorageRecognition<'_>,
    ) -> Result<(bool, Value)> {
        let cancelled = Arc::new(AtomicBool::new(false));
        let plan = self
            .plan_storage_organization(None, files, target, mode, Some(manual), &cancelled)
            .await?;
        if plan
            .reviews
            .iter()
            .any(|review| review.request.target.root_revision != target_revision)
        {
            return Err(AppError::new(
                "storage_changed",
                "The destination storage root changed.",
            ));
        }
        let results = if preview {
            None
        } else {
            Some(
                self.transfer_workflow_storage_batch(
                    &format!("{MANUAL_ORGANIZATION_PREFIX}{}", crate::service::id()),
                    "manual",
                    &plan.reviews,
                    &plan.prerequisites,
                    Some(&plan.videos),
                    &cancelled,
                )
                .await?,
            )
        };
        let mut items = Vec::new();
        for (index, review) in plan.reviews.iter().enumerate() {
            let result = results.as_ref().map(|results| &results["transfers"][index]);
            let state = result
                .and_then(|value| value["state"].as_str())
                .unwrap_or("accepted");
            let target = &review.request.target;
            let scrape_error = if state == "completed" {
                match plan.scrape.get(&index) {
                    Some((media, recognition)) => self
                        .scrape_organized_video(target, media, recognition, &cancelled)
                        .await
                        .err(),
                    None => None,
                }
            } else {
                None
            };
            items.push(json!({
                "source": review.request.source.path,
                "target": sidecar_path(&target.root_id, &target.directory, &target.name),
                "target_dir": target.directory,
                "state": if state == "interrupted" { "manual_review" } else { state },
                "success": matches!(state, "accepted" | "completed") && scrape_error.is_none(),
                "message": scrape_error.as_ref().map(|error| error.message.as_str())
                    .or_else(|| result.and_then(|value| value["error_code"].as_str())),
            }));
        }
        if let Some(results) = &results {
            self.refresh_organized_storage(&plan, results, &cancelled)
                .await?;
        }
        for file in plan.previously_organized {
            items.push(json!({"source": file.path, "state": "skipped", "success": true}));
        }
        for entry in plan.unavailable {
            items.push(
                json!({"source": entry["file"]["path"], "target": entry["destination"],
                "state": "failed", "success": false, "message": entry["error_code"]}),
            );
        }
        for file in plan.unrecognized {
            items.push(
                json!({"source": file.path, "state": "failed", "success": false,
                "message": "The media could not be identified."}),
            );
        }
        let total = items.len();
        let success = items.iter().filter(|item| item["success"] == true).count();
        let data = if preview {
            json!({"items": items, "summary": {"total": total, "success": success, "failed": total - success}})
        } else {
            json!({"items": items})
        };
        Ok((total > 0 && success == total, data))
    }

    async fn refresh_organized_storage(
        &self,
        plan: &StorageOrganization,
        result: &Value,
        cancelled: &AtomicBool,
    ) -> Result<()> {
        if cancelled.load(Ordering::Relaxed) || !self.has_media_servers()? {
            return Ok(());
        }
        let Some(transfers) = result["transfers"].as_array() else {
            return Ok(());
        };
        let completed_companions: HashSet<_> = plan
            .prerequisites
            .iter()
            .zip(transfers)
            .filter(|(_, transfer)| transfer["state"] == "completed")
            .filter_map(|(prerequisite, _)| *prerequisite)
            .collect();
        let mut items = Vec::new();
        for (index, (review, transfer)) in plan.reviews.iter().zip(transfers).enumerate() {
            if review.request.target.root_id != "library"
                || transfer["state"] != "completed"
                || !plan.videos.contains_key(&index)
            {
                continue;
            }
            if let Some(id) = transfer["job_id"].as_str() {
                if let Some(item) = self.db.get::<LibraryItem>("library", id)? {
                    let sidecars_updated =
                        plan.scrape.contains_key(&index) || completed_companions.contains(&index);
                    items.push((item, sidecars_updated));
                }
            }
        }
        let targets: Vec<_> = items
            .iter()
            .map(|(item, sidecars_updated)| RefreshFiles {
                media: Some(&item.media),
                paths: vec![item.path.clone()],
                sidecars_updated: *sidecars_updated,
            })
            .collect();
        if !targets.is_empty() {
            if let Err(error) = self.refresh_libraries_for_paths(&targets).await {
                self.notify_localized(
                    "warning",
                    &format!(
                        "Files organized, but media server refresh failed: {}",
                        error.message
                    ),
                    Some(LocalizedMessage::RefreshFailed {
                        code: error.code,
                        message: error.message,
                    }),
                )?;
            }
        }
        Ok(())
    }

    async fn scrape_organized_video(
        self: &Arc<Self>,
        target: &StorageTransferTarget,
        media: &Media,
        recognition: &ReleaseRecognition,
        cancelled: &Arc<AtomicBool>,
    ) -> Result<()> {
        let directory = self
            .list_workflow_storage(
                StorageListRequest {
                    root_id: target.root_id.clone(),
                    path: target.directory.clone(),
                    show_hidden: true,
                },
                cancelled,
            )
            .await?;
        let entry = directory
            .entries
            .into_iter()
            .find(|entry| {
                entry.name == target.name
                    && matches!(
                        entry.kind,
                        StorageEntryKind::File | StorageEntryKind::Directory
                    )
                    && !entry.revision.is_empty()
            })
            .filter(|_| !directory.truncated && directory.root.revision == target.root_revision)
            .ok_or_else(|| {
                AppError::new(
                    "storage_changed",
                    "The organized video could not be found for scraping.",
                )
            })?;
        let bluray = matches!(entry.kind, StorageEntryKind::Directory);
        let entry = if bluray {
            self.bluray_stream(
                &target.root_id,
                &target.root_revision,
                entry.path,
                cancelled,
            )
            .await?
        } else {
            entry
        };
        let files = [StorageFileDownloadRequest {
            root_id: target.root_id.clone(),
            root_revision: target.root_revision.clone(),
            path: entry.path,
            revision: entry.revision,
        }];
        let recognized = RecognizedStorage {
            medias: Vec::new(),
            unrecognized: Vec::new(),
            below_minimum: Vec::new(),
            matches: vec![StorageMatch {
                file: &files[0],
                season: recognition.season,
                episodes: recognition.episodes.clone(),
                recognition: recognition.clone(),
                media: media.clone(),
                bluray,
            }],
        };
        let result = self
            .scrape_storage_matches(&files, recognized, true, false, None, cancelled)
            .await?;
        if result["unresolved"]
            .as_array()
            .is_some_and(|files| !files.is_empty())
        {
            return Err(AppError::new(
                "scrape_identity",
                "Choose a season and episode for the organized video.",
            ));
        }
        Ok(())
    }

    pub(super) async fn scrape_workflow_storage(
        self: &Arc<Self>,
        run_id: &str,
        files: &[StorageFileDownloadRequest],
        artwork: bool,
        cancelled: &Arc<AtomicBool>,
    ) -> Result<Value> {
        let recognized = self
            .recognize_storage_files(Some(run_id), files, None, true, cancelled)
            .await?;
        let mut saved = Vec::new();
        let output = self
            .scrape_storage_matches(
                files,
                recognized,
                artwork,
                false,
                Some(&mut saved),
                cancelled,
            )
            .await;
        let refresh = self.refresh_storage_scrapes(saved).await;
        let mut output = output?;
        refresh?;
        let mut scraped = HashMap::new();
        let mut failures = Vec::new();
        let mut seen = HashSet::new();
        for file in files
            .iter()
            .filter(|file| crate::music::library::candidate(Path::new(&file.path)))
        {
            if !seen.insert((&file.root_id, &file.path)) {
                continue;
            }
            super::resources::cancelled(cancelled)?;
            match self.scrape_workflow_music_file(file).await {
                Ok(updated) => {
                    scraped.insert((&file.root_id, &file.path), updated);
                }
                Err(error) => failures.push(json!({"path": file.path, "error_code": error.code})),
            }
        }
        output["files"] = json!(files
            .iter()
            .map(|file| { scraped.get(&(&file.root_id, &file.path)).unwrap_or(file) })
            .collect::<Vec<_>>());
        output["music_scraped"] = json!(files
            .iter()
            .filter(|file| { scraped.contains_key(&(&file.root_id, &file.path)) })
            .map(|file| &file.path)
            .collect::<Vec<_>>());
        output["music_failures"] = json!(failures);
        Ok(output)
    }

    pub(crate) async fn bluray_stream(
        self: &Arc<Self>,
        root_id: &str,
        root_revision: &str,
        mut path: String,
        cancelled: &AtomicBool,
    ) -> Result<StorageEntry> {
        for name in ["BDMV", "STREAM"] {
            let page = self
                .list_workflow_storage(
                    StorageListRequest {
                        root_id: root_id.to_owned(),
                        path,
                        show_hidden: false,
                    },
                    cancelled,
                )
                .await?;
            if page.truncated || page.root.revision != root_revision || page.root.id != root_id {
                return Err(AppError::new(
                    "storage_changed",
                    "The Blu-ray folder changed.",
                ));
            }
            path = page
                .entries
                .into_iter()
                .find(|entry| {
                    matches!(entry.kind, StorageEntryKind::Directory)
                        && entry.name.eq_ignore_ascii_case(name)
                })
                .map(|entry| entry.path)
                .ok_or_else(|| {
                    AppError::new(
                        "scrape_source",
                        "The Blu-ray stream directory could not be found.",
                    )
                })?;
        }
        let page = self
            .list_workflow_storage(
                StorageListRequest {
                    root_id: root_id.to_owned(),
                    path,
                    show_hidden: false,
                },
                cancelled,
            )
            .await?;
        if page.truncated || page.root.revision != root_revision || page.root.id != root_id {
            return Err(AppError::new(
                "storage_changed",
                "The Blu-ray folder changed.",
            ));
        }
        page.entries
            .into_iter()
            .filter(|entry| {
                matches!(entry.kind, StorageEntryKind::File)
                    && crate::library::supported(Path::new(&entry.name))
            })
            .max_by(|left, right| {
                left.size
                    .total_cmp(&right.size)
                    .then_with(|| left.path.cmp(&right.path))
            })
            .ok_or_else(|| {
                AppError::new(
                    "scrape_source",
                    "A Blu-ray video stream could not be found.",
                )
            })
    }

    pub(crate) async fn scrape_storage_file(
        self: &Arc<Self>,
        storage: &str,
        path: &str,
        directory: bool,
        identity: Option<Media>,
        episode_group: Option<&str>,
        matches_identity: impl Fn(&Media) -> bool,
    ) -> Result<()> {
        let mut saved = Vec::new();
        let result = async {
            if !directory {
                let file = self.resolve_scrape_file(storage, path).await?;
                return self
                    .scrape_storage_video(
                        file,
                        identity,
                        episode_group,
                        true,
                        matches_identity,
                        Some(&mut saved),
                    )
                    .await;
            }
            let (root, path) = self.scrape_storage_location(storage, path)?;
            let cancelled = AtomicBool::new(false);
            let request = StorageListRequest {
                root_id: root.id.clone(),
                path,
                show_hidden: false,
            };
            let (revision, files) = self
                .scan_storage(
                    &request,
                    MAX_FILES,
                    crate::library::supported,
                    true,
                    &cancelled,
                )
                .await?;
            if revision != root.revision {
                return Err(AppError::new(
                    "storage_changed",
                    "Reload the storage folder and select it again.",
                ));
            }
            let mut first_error = None;
            let mut written = false;
            let files: Vec<_> = files.into_iter().map(|(file, _)| file).collect();
            for mut file in self.group_storage_discs(&files, &cancelled).await? {
                if !crate::library::supported(Path::new(&file.path)) {
                    let stream = self
                        .bluray_stream(&file.root_id, &file.root_revision, file.path, &cancelled)
                        .await?;
                    file.path = stream.path;
                    file.revision = stream.revision;
                }
                match self
                    .scrape_storage_video(
                        file,
                        identity.clone(),
                        episode_group,
                        true,
                        &matches_identity,
                        Some(&mut saved),
                    )
                    .await
                {
                    Ok(()) => written = true,
                    Err(error) if error.code == "scrape_identity" => {
                        first_error.get_or_insert(error);
                    }
                    Err(error) => return Err(error),
                }
            }
            if written {
                Ok(())
            } else {
                Err(first_error.unwrap_or_else(|| {
                    AppError::new(
                        "scrape_source",
                        "Choose a folder containing a supported video.",
                    )
                }))
            }
        }
        .await;
        let refresh = self.refresh_storage_scrapes(saved).await;
        result.and(refresh)
    }

    pub(crate) async fn resolve_scrape_file(
        self: &Arc<Self>,
        storage: &str,
        path: &str,
    ) -> Result<StorageFileDownloadRequest> {
        let (root, path) = self.scrape_storage_location(storage, path)?;
        let (parent, _) = path.rsplit_once('/').unwrap_or(("", &path));
        let cancelled = Arc::new(AtomicBool::new(false));
        let folder = self
            .list_workflow_storage(
                StorageListRequest {
                    root_id: root.id.clone(),
                    path: parent.into(),
                    show_hidden: true,
                },
                &cancelled,
            )
            .await?;
        if folder.truncated || folder.root.id != root.id || folder.root.revision != root.revision {
            return Err(AppError::new(
                "storage_changed",
                "Reload the storage folder and select the file again.",
            ));
        }
        let entry = folder
            .entries
            .into_iter()
            .find(|entry| {
                matches!(entry.kind, StorageEntryKind::File)
                    && entry.path == path
                    && !entry.revision.is_empty()
            })
            .ok_or_else(|| AppError::new("scrape_source", "Choose an existing media file."))?;
        Ok(StorageFileDownloadRequest {
            root_id: root.id,
            root_revision: root.revision,
            path: entry.path,
            revision: entry.revision,
        })
    }

    pub(crate) fn scrape_storage_location(
        &self,
        storage: &str,
        path: &str,
    ) -> Result<(StorageRoot, String)> {
        let invalid = || {
            AppError::new(
                "scrape_source",
                "Choose one configured writable storage root.",
            )
        };
        let roots = self.storage_roots()?;
        let writable = roots
            .into_iter()
            .filter(|root| root.available && !root.read_only);
        let (root, path) = if storage == "local" {
            writable
                .filter(|root| !is_remote_root(&root.id))
                .filter_map(|root| {
                    let path = Path::new(path).strip_prefix(&root.path).ok()?;
                    Some((root, path.to_str()?.replace('\\', "/")))
                })
                .min_by_key(|(_, path)| path.len())
                .ok_or_else(invalid)?
        } else {
            let mut roots = writable.filter(|root| {
                is_remote_root(&root.id)
                    && (root.id == storage
                        || root.name == storage
                        || root
                            .id
                            .split_once(':')
                            .is_some_and(|(kind, id)| kind == storage || id == storage))
            });
            let root = roots
                .next()
                .filter(|_| roots.next().is_none())
                .ok_or_else(invalid)?;
            let base = root.path.trim_end_matches('/');
            let relative = if path.trim_end_matches('/') == base {
                ""
            } else {
                path.strip_prefix(base)
                    .filter(|rest| rest.starts_with('/'))
                    .unwrap_or(path)
                    .trim_start_matches('/')
            };
            (root, relative.to_owned())
        };
        crate::storage_browser::filesystem::relative(&path)?;
        Ok((root, path))
    }

    pub async fn scrape_remote_library_file(
        self: &Arc<Self>,
        file: StorageFileDownloadRequest,
    ) -> Result<()> {
        let media = self
            .saved_remote_library_media(&file)?
            .filter(|media| media.provider == crate::models::MetadataProviderKind::Tmdb)
            .ok_or_else(|| {
                AppError::new(
                    "scrape_identity",
                    "Identify the remote video with TMDB first.",
                )
            })?;
        self.scrape_storage_video(file, Some(media), None, false, |_| true, None)
            .await
    }

    async fn scrape_storage_video(
        self: &Arc<Self>,
        file: StorageFileDownloadRequest,
        identity: Option<Media>,
        episode_group: Option<&str>,
        replace_existing: bool,
        matches_identity: impl FnOnce(&Media) -> bool,
        saved: Option<&mut Vec<(Media, Vec<String>)>>,
    ) -> Result<()> {
        let remote = is_remote_root(&file.root_id);
        let _permit = remote
            .then(|| self.organization_gate.try_acquire())
            .transpose()
            .map_err(|_| AppError::new("busy", "Another library operation is running."))?;
        let files = [file];
        let cancelled = Arc::new(AtomicBool::new(false));
        let bluray = crate::organize::bluray_root(Path::new(&files[0].path));
        let saved_entry = if remote {
            self.saved_remote_library_file(&files[0])?
        } else {
            None
        };
        let identity = match identity {
            Some(media) => Some(media),
            None => saved_entry
                .as_ref()
                .and_then(|entry| entry.media.clone())
                .filter(|media| media.provider == crate::models::MetadataProviderKind::Tmdb),
        };
        let mut recognized = if let Some(media) = identity {
            let file = &files[0];
            if !crate::library::supported(Path::new(&file.path)) {
                return Err(AppError::new("scrape_source", "Choose a video file."));
            }
            let saved_match = saved_entry.filter(|entry| {
                episode_group.is_none_or(|group| media.episode_group.as_deref() == Some(group))
                    && entry
                        .scrape_media()
                        .is_some_and(|saved| same_scrape_media(saved, &media))
            });
            let recognition = if let Some(entry) = saved_match {
                self.verify_remote_library_files(vec![entry])
                    .await
                    .into_iter()
                    .next()
                    .map(|entry| entry.recognition)
                    .ok_or_else(|| {
                        AppError::new(
                            "storage_changed",
                            "Scan the library again before scraping this file.",
                        )
                    })?
            } else {
                let words = self.recognition_words(&[])?;
                let recognized_path = bluray.map(|disc| {
                    let name = disc.file_name().unwrap_or_default().to_string_lossy();
                    disc.with_file_name(format!("{name}.m2ts"))
                });
                hints::infer(
                    Path::new(""),
                    recognized_path
                        .as_deref()
                        .unwrap_or_else(|| Path::new(&file.path)),
                    &words,
                )?
                .recognition
            };
            if recognition.season_conflict == Some(true) {
                return Err(AppError::new(
                    "scrape_identity",
                    "The file has conflicting season numbers.",
                ));
            }
            RecognizedStorage {
                medias: Vec::new(),
                unrecognized: Vec::new(),
                below_minimum: Vec::new(),
                matches: vec![StorageMatch {
                    file,
                    season: recognition.season,
                    episodes: recognition.episodes.clone(),
                    recognition,
                    media,
                    bluray: bluray.is_some(),
                }],
            }
        } else {
            self.recognize_storage_files(None, &files, None, true, &cancelled)
                .await?
        };
        if bluray.is_some() {
            for item in &mut recognized.matches {
                item.bluray = true;
            }
        }
        if let Some(group) = episode_group {
            crate::episode_groups::validate_selection(Some(group))?;
            if let Some(matched) = recognized.matches.first_mut() {
                if matched.media.kind != "tv" {
                    return Err(AppError::new(
                        "scrape_identity",
                        "Episode groups require a TV show.",
                    ));
                }
                matched.media.episode_group = Some(group.to_owned());
            }
        }
        let recognized_media = recognized.matches.first().map(|matched| &matched.media);
        if !recognized_media.is_some_and(matches_identity) {
            return Err(AppError::new(
                "scrape_identity",
                "The file could not be identified as the requested media.",
            ));
        }
        let result = self
            .scrape_storage_matches(
                &files,
                recognized,
                true,
                replace_existing,
                saved,
                &cancelled,
            )
            .await?;
        if result["unresolved"]
            .as_array()
            .is_some_and(|files| !files.is_empty())
        {
            return Err(AppError::new(
                "scrape_identity",
                "The file could not be identified as the requested media.",
            ));
        }
        Ok(())
    }

    async fn scrape_storage_matches(
        self: &Arc<Self>,
        files: &[StorageFileDownloadRequest],
        recognized: RecognizedStorage<'_>,
        artwork: bool,
        replace_existing: bool,
        saved: Option<&mut Vec<(Media, Vec<String>)>>,
        cancelled: &Arc<AtomicBool>,
    ) -> Result<Value> {
        let language = self.settings()?.language;
        let mut sidecars = Vec::new();
        let mut targets = HashSet::new();
        let mut shared_directories = HashMap::new();
        let mut unresolved: Vec<_> = recognized
            .unrecognized
            .into_iter()
            .map(|file| &file.path)
            .collect();
        for matched in &recognized.matches {
            let (mut directory, filename) = matched
                .file
                .path
                .rsplit_once('/')
                .unwrap_or(("", &matched.file.path));
            let Some(mut stem) = Path::new(filename)
                .file_stem()
                .and_then(|stem| stem.to_str())
            else {
                continue;
            };
            if matched.bluray {
                let Some(root) = crate::organize::bluray_root(Path::new(&matched.file.path))
                    .and_then(Path::to_str)
                else {
                    unresolved.push(&matched.file.path);
                    continue;
                };
                directory = root;
                stem = if matched.media.kind == "tv" {
                    "episode"
                } else {
                    "movie"
                };
            }
            let episode_directory = directory;
            if matched.bluray && matched.media.kind == "tv" {
                directory = directory
                    .rsplit_once('/')
                    .map_or(directory, |(parent, _)| parent);
            }
            let name = format!("{stem}.nfo");
            let write_item_nfo = matched.media.kind != "tv" || !matched.episodes.is_empty();
            if write_item_nfo
                && !targets.insert((
                    &matched.file.root_id,
                    sidecar_path(&matched.file.root_id, episode_directory, &name),
                ))
            {
                return Err(AppError::new(
                    "storage_exists",
                    "Two videos would write the same NFO file.",
                ));
            }
            let series = matched
                .season
                .filter(|_| matched.media.kind == "tv")
                .and_then(|season| {
                    if let Some(series) = series_sidecar_directory(directory, season) {
                        return Some(series);
                    }
                    let folder = directory
                        .rsplit('/')
                        .next()
                        .filter(|name| !name.is_empty())?;
                    let title = crate::recognize::recognize(folder);
                    (title.season.is_none()
                        && title.episodes.is_empty()
                        && title
                            .year
                            .is_none_or(|year| matched.media.year.parse::<u32>() == Ok(year))
                        && title
                            .tmdb_ids
                            .as_deref()
                            .is_none_or(|ids| ids == [matched.media.id])
                        && crate::recognize::matches_media_title(&matched.media, &title.title))
                    .then_some(directory)
                });
            if matched.media.kind == "tv"
                && (matched.season.is_none()
                    || (!write_item_nfo && (!matched.bluray || series.is_none())))
            {
                unresolved.push(&matched.file.path);
                continue;
            }
            if let Some(series) = series {
                if series == directory {
                    let prefix = sidecar_path(&matched.file.root_id, series, "");
                    if recognized.matches.iter().any(|other| {
                        other.file.root_id == matched.file.root_id
                            && !same_scrape_media(&other.media, &matched.media)
                            && sidecar_path(&other.file.root_id, "", &other.file.path)
                                .starts_with(&prefix)
                    }) {
                        return Err(AppError::new(
                            "storage_exists",
                            "Videos from different titles would share a metadata folder.",
                        ));
                    }
                }
                for folder in [directory, series] {
                    let key = (
                        &matched.file.root_id,
                        sidecar_path(&matched.file.root_id, folder, ""),
                    );
                    let media = shared_directories.entry(key).or_insert(&matched.media);
                    if !same_scrape_media(media, &matched.media) {
                        return Err(AppError::new(
                            "storage_exists",
                            "Episodes from different shows would share a metadata folder.",
                        ));
                    }
                }
            }
            let (data, shared_nfo, images) =
                crate::postprocess::preview_cancellable(cancelled, async {
                    let mut metadata = self.ordered_rich_details(&matched.media, &language).await?;
                    if metadata.media.id != matched.media.id
                        || metadata.media.kind != matched.media.kind
                    {
                        return Err(AppError::new(
                            "workflow_input",
                            "Metadata returned a different media identity.",
                        ));
                    }
                    if let Some(season) = matched.season.filter(|_| matched.media.kind == "tv") {
                        let mut season_metadata = self
                            .ordered_season(&matched.media, season, &language)
                            .await?;
                        let episodes = matched
                            .episodes
                            .iter()
                            .map(|number| {
                                season_metadata
                                    .episodes
                                    .iter()
                                    .find(|episode| {
                                        episode.episode == *number && episode.season == season
                                    })
                                    .cloned()
                                    .ok_or_else(|| {
                                        AppError::new(
                                            "scrape_episode_missing",
                                            "TMDB has no metadata for an episode in this file.",
                                        )
                                    })
                            })
                            .collect::<Result<Vec<_>>>()?;
                        let mut images = Vec::new();
                        if artwork {
                            if let Some(episode) = episodes.first() {
                                images.push((
                                    episode_directory,
                                    format!("{stem}-thumb"),
                                    episode.still.clone(),
                                    false,
                                ));
                            }
                            if let Some(series) = series {
                                let fanart = self
                                    .enrich_scrape_artwork(&mut metadata, Some(season), &language)
                                    .await?;
                                if season_metadata.poster.is_none() {
                                    season_metadata.poster = fanart.season_poster;
                                }
                                images.extend([
                                    (series, "poster".into(), metadata.media.poster.clone(), true),
                                    (
                                        series,
                                        "fanart".into(),
                                        metadata.media.backdrop.clone(),
                                        true,
                                    ),
                                    (series, "banner".into(), fanart.banner, true),
                                    (series, "logo".into(), fanart.logo, true),
                                    (series, "clearart".into(), fanart.clearart, true),
                                    (series, "thumb".into(), fanart.thumb, true),
                                    (series, "landscape".into(), fanart.landscape, true),
                                ]);
                                if directory != series {
                                    let poster = if season == 0 {
                                        "season-specials-poster".into()
                                    } else {
                                        format!("season{season:02}-poster")
                                    };
                                    images.extend([
                                        (series, poster, season_metadata.poster.clone(), true),
                                        (
                                            directory,
                                            "poster".into(),
                                            season_metadata.poster.clone(),
                                            true,
                                        ),
                                        (directory, "banner".into(), fanart.season_banner, true),
                                        (
                                            directory,
                                            "thumb".into(),
                                            fanart.season_thumb.clone(),
                                            true,
                                        ),
                                        (directory, "landscape".into(), fanart.season_thumb, true),
                                    ]);
                                }
                            }
                        }
                        let mut shared_nfo = Vec::new();
                        if let Some(series) = series {
                            shared_nfo.push((series, "tvshow.nfo", crate::nfo::media(&metadata)?));
                            if directory != series {
                                shared_nfo.push((
                                    directory,
                                    "season.nfo",
                                    crate::nfo::ordered_season(&metadata, &season_metadata)?,
                                ));
                            }
                        }
                        Ok((
                            if write_item_nfo {
                                Some(crate::nfo::episodes(&metadata, &episodes)?)
                            } else {
                                None
                            },
                            shared_nfo,
                            images,
                        ))
                    } else {
                        let images = if artwork {
                            let fanart = self
                                .enrich_scrape_artwork(&mut metadata, None, &language)
                                .await?;
                            movie_artwork(&metadata, &fanart)
                                .into_iter()
                                .map(|(name, _, url)| {
                                    let basename = if matched.bluray {
                                        name.into()
                                    } else {
                                        format!("{stem}-{name}")
                                    };
                                    (directory, basename, url.map(str::to_owned), false)
                                })
                                .collect()
                        } else {
                            vec![]
                        };
                        Ok((Some(crate::nfo::media(&metadata)?), vec![], images))
                    }
                })
                .await?;
            if data.as_ref().is_some_and(|data| data.len() > 1024 * 1024)
                || shared_nfo
                    .iter()
                    .any(|(_, _, text)| text.len() > 1024 * 1024)
            {
                return Err(AppError::new(
                    "metadata_limit",
                    "Generated NFO exceeds its size limit.",
                ));
            }
            let target = StorageTransferTarget {
                root_id: matched.file.root_id.clone(),
                root_revision: matched.file.root_revision.clone(),
                directory: episode_directory.into(),
                name,
            };
            if let Some(data) = data {
                sidecars.push((matched, target.clone(), SidecarPayload::Nfo(data)));
            }
            for (directory, name, text) in shared_nfo {
                if targets.insert((
                    &matched.file.root_id,
                    sidecar_path(&matched.file.root_id, directory, name),
                )) {
                    sidecars.push((
                        matched,
                        StorageTransferTarget {
                            name: name.into(),
                            directory: directory.into(),
                            ..target.clone()
                        },
                        SidecarPayload::Nfo(text),
                    ));
                }
            }
            for (directory, basename, url, shared) in images {
                if let Some(url) = url {
                    let name = format!("{basename}.{}", image_extension(&url)?);
                    if !targets.insert((
                        &matched.file.root_id,
                        sidecar_path(&matched.file.root_id, directory, &name),
                    )) {
                        if shared {
                            continue;
                        }
                        return Err(AppError::new(
                            "storage_exists",
                            "Two videos would write the same sidecar.",
                        ));
                    }
                    sidecars.push((
                        matched,
                        StorageTransferTarget {
                            name,
                            directory: directory.into(),
                            ..target.clone()
                        },
                        SidecarPayload::Artwork(url),
                    ));
                }
            }
        }
        let provider = HttpArtwork {
            client: self.http.clone(),
            origins: HttpArtwork::default_origins(),
        };
        let mut created = 0;
        let mut preserved = 0;
        let mut refreshed = BTreeMap::new();
        let published: Result<()> = async {
            for (matched, target, data) in sidecars {
                let file = matched.file;
                if !self
                    .publish_sidecar(file, &target, data, &provider, replace_existing, cancelled)
                    .await?
                {
                    preserved += 1;
                    continue;
                }
                created += 1;
                if saved.is_some() && !is_remote_root(&file.root_id) {
                    refreshed
                        .entry((&file.root_id, &file.path))
                        .or_insert_with(|| (matched, Vec::new()))
                        .1
                        .push(sidecar_path(
                            &target.root_id,
                            &target.directory,
                            &target.name,
                        ));
                }
            }
            Ok(())
        }
        .await;
        if let Some(saved) = saved {
            saved.extend(refreshed.into_values().filter_map(|(matched, sidecars)| {
                let file = matched.file;
                let (_, root) = self
                    .storage_root(&file.root_id, Some(&file.root_revision))
                    .ok()?;
                let paths = std::iter::once(file.path.as_str())
                    .chain(sidecars.iter().map(String::as_str))
                    .filter_map(|path| {
                        let relative = crate::storage_browser::filesystem::relative(path).ok()?;
                        root.join(relative).to_str().map(str::to_owned)
                    })
                    .collect();
                Some((matched.media.clone(), paths))
            }));
        }
        published?;
        Ok(json!({
            "files": files,
            "created": created,
            "preserved": preserved,
            "unresolved": unresolved,
        }))
    }

    async fn refresh_storage_scrapes(&self, mut saved: Vec<(Media, Vec<String>)>) -> Result<()> {
        let paths: Vec<_> = saved
            .iter_mut()
            .map(|(media, paths)| RefreshFiles {
                media: Some(media),
                paths: std::mem::take(paths),
                sidecars_updated: true,
            })
            .collect();
        if !paths.is_empty() {
            self.refresh_after_scrape(&paths).await?;
        }
        Ok(())
    }

    async fn publish_sidecar(
        self: &Arc<Self>,
        file: &StorageFileDownloadRequest,
        target: &StorageTransferTarget,
        data: SidecarPayload,
        provider: &dyn ArtworkProvider,
        replace_existing: bool,
        cancelled: &Arc<AtomicBool>,
    ) -> Result<bool> {
        let mut previous = self.sidecar_entry(file, target, cancelled).await?;
        if previous.is_some() && !replace_existing {
            return Ok(false);
        }
        let bytes = match data {
            SidecarPayload::Nfo(text) => text.into_bytes(),
            SidecarPayload::Artwork(url) => {
                let bytes =
                    fetch_image(provider, &url, Path::new(&target.name).into(), cancelled).await?;
                let current = self.sidecar_entry(file, target, cancelled).await?;
                if (previous
                    .as_ref()
                    .map(|entry| (&entry.path, &entry.revision))
                    != current.as_ref().map(|entry| (&entry.path, &entry.revision)))
                    && replace_existing
                {
                    return Err(AppError::new(
                        "storage_changed",
                        "The sidecar changed during scraping.",
                    ));
                }
                previous = current;
                bytes
            }
        };
        if is_remote_root(&target.root_id) {
            if let Some(previous) = previous {
                return if replace_existing {
                    self.replace_remote_file(
                        target,
                        previous,
                        UploadSource::Bytes(bytes),
                        cancelled,
                    )
                    .await
                } else {
                    Ok(false)
                };
            }
            self.create_remote_sidecar(target, bytes, cancelled).await
        } else {
            let engine = self.clone();
            let file = file.clone();
            let target = target.clone();
            let cancelled = cancelled.clone();
            tokio::task::spawn_blocking(move || {
                engine.create_local_sidecar(
                    &file,
                    &target,
                    &bytes,
                    previous.as_ref().filter(|_| replace_existing),
                    &cancelled,
                )
            })
            .await
            .map_err(|_| AppError::new("internal", "The sidecar writer stopped."))?
        }
    }

    pub(crate) async fn replace_remote_file(
        self: &Arc<Self>,
        target: &StorageTransferTarget,
        previous: StorageEntry,
        payload: UploadSource,
        cancelled: &Arc<AtomicBool>,
    ) -> Result<bool> {
        if !matches!(previous.kind, StorageEntryKind::File) || previous.revision.is_empty() {
            return Err(AppError::new(
                "storage_changed",
                "The existing file is not replaceable.",
            ));
        }
        let backup = format!("moviepilot-{}.bak", crate::service::id());
        let rename = StorageRenameRequest {
            root_id: target.root_id.clone(),
            root_revision: target.root_revision.clone(),
            path: previous.path,
            revision: previous.revision,
            name: backup.clone(),
        };
        self.rename_storage_remote_entry_locked(rename.clone())
            .await?;
        let error = match self.create_remote_file(target, payload, cancelled).await {
            Ok(true) => return Ok(true),
            Ok(false) => AppError::new("storage_changed", "A file appeared at the destination."),
            Err(error) => error,
        };
        let page = self
            .list_workflow_storage(
                StorageListRequest {
                    root_id: target.root_id.clone(),
                    path: target.directory.clone(),
                    show_hidden: true,
                },
                &AtomicBool::new(false),
            )
            .await;
        let backup_entry = page
            .ok()
            .filter(|page| {
                !page.truncated
                    && page.root.id == target.root_id
                    && page.root.revision == target.root_revision
            })
            .and_then(|page| {
                page.entries.into_iter().find(|entry| {
                    entry.name == backup && matches!(entry.kind, StorageEntryKind::File)
                })
            });
        if let Some(entry) = backup_entry {
            let restored = self
                .rename_storage_remote_entry_locked(StorageRenameRequest {
                    path: entry.path,
                    revision: entry.revision,
                    name: previous.name,
                    ..rename
                })
                .await;
            if restored.is_ok() {
                return Err(error);
            }
        }
        Err(AppError::new(
            &error.code,
            format!("{} Backup file: {backup}", error.message),
        ))
    }

    pub(crate) async fn sidecar_entry(
        self: &Arc<Self>,
        file: &StorageFileDownloadRequest,
        target: &StorageTransferTarget,
        cancelled: &AtomicBool,
    ) -> Result<Option<StorageEntry>> {
        let source_directory = file.path.rsplit_once('/').map_or("", |(parent, _)| parent);
        let page = self
            .list_workflow_storage(
                StorageListRequest {
                    root_id: file.root_id.clone(),
                    path: source_directory.into(),
                    show_hidden: true,
                },
                cancelled,
            )
            .await?;
        if page.truncated
            || page.root.id != file.root_id
            || page.root.revision != file.root_revision
            || !page.entries.iter().any(|entry| {
                matches!(entry.kind, StorageEntryKind::File)
                    && entry.path == file.path
                    && entry.revision == file.revision
            })
        {
            return Err(AppError::new(
                "storage_changed",
                "A selected file changed. Scan its folder again.",
            ));
        }
        let page = if source_directory == target.directory {
            page
        } else {
            let page = self
                .list_workflow_storage(
                    StorageListRequest {
                        root_id: target.root_id.clone(),
                        path: target.directory.clone(),
                        show_hidden: true,
                    },
                    cancelled,
                )
                .await?;
            if page.truncated
                || page.root.id != target.root_id
                || page.root.revision != target.root_revision
            {
                return Err(AppError::new(
                    "storage_changed",
                    "The artwork folder changed. Scan it again.",
                ));
            }
            page
        };
        let case_insensitive = ["smb:", "rclone:", "alipan:", "u115:"]
            .iter()
            .any(|prefix| target.root_id.starts_with(prefix));
        Ok(page.entries.into_iter().find(|entry| {
            entry.name == target.name
                || case_insensitive && entry.name.to_lowercase() == target.name.to_lowercase()
        }))
    }
}

fn workflow_media_file(path: &Path) -> bool {
    crate::library::supported(path)
        || crate::organize::audio_track(path)
        || crate::music::library::candidate(path)
        || path
            .to_str()
            .and_then(crate::subtitles::subtitle_extension)
            .is_some()
}

fn contains_bluray(page: &StoragePage) -> bool {
    page.entries.iter().any(|entry| {
        matches!(entry.kind, StorageEntryKind::Directory)
            && (entry.name.eq_ignore_ascii_case("BDMV")
                || entry.name.eq_ignore_ascii_case("CERTIFICATE"))
    })
}

#[cfg(test)]
#[path = "../../tests/unit/workflows/storage.rs"]
mod tests;
