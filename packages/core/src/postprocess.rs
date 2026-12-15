//! Opt-in durable post-download processing. Existing file journals remain authoritative.
mod versions;

use crate::{
    library::nfo::TvHints,
    media_server::refresh::RefreshFiles,
    models::*,
    service::{lock, now, SavedPlan},
    AppError, Engine, Result,
};
use chrono::{DateTime, TimeDelta, Utc};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

const RETRY_DELAYS_MINUTES: [i64; 3] = [1, 2, 4];

impl PostprocessTask {
    fn retry_due(&self, now: DateTime<Utc>) -> bool {
        if self.error_code.is_none() || self.error_code.as_deref() == Some("busy") {
            return true;
        }
        let Some(delay) = self
            .automatic_retries
            .and_then(|attempt| attempt.checked_sub(1))
            .and_then(|index| RETRY_DELAYS_MINUTES.get(usize::from(index)))
        else {
            return true;
        };
        DateTime::parse_from_rfc3339(&self.updated_at)
            .is_ok_and(|updated| now.signed_duration_since(updated) >= TimeDelta::minutes(*delay))
    }

    fn awaiting_preview(&self) -> bool {
        match self.phase {
            PostprocessPhase::Organization => self.organization_plan_id.is_none(),
            PostprocessPhase::Metadata => self
                .scrapes
                .iter()
                .find(|scrape| !scrape.completed)
                .is_some_and(|scrape| scrape.plan_id.is_none()),
            PostprocessPhase::Complete => false,
        }
    }
}

enum QueuedProcessing {
    Video(Box<PostprocessTask>),
    Music(Box<crate::music::processing::MusicProcessingTask>),
}

impl QueuedProcessing {
    fn created_at(&self) -> &str {
        match self {
            Self::Video(record) => &record.created_at,
            Self::Music(record) => &record.created_at,
        }
    }
}

pub fn validate_policy(policy: &PostprocessPolicy) -> Result<()> {
    if policy.artwork && !policy.scrape {
        return Err(AppError::new(
            "postprocess_policy",
            "Enable metadata scraping before artwork.",
        ));
    }
    if !policy.tv_series_directory.is_empty() {
        let media = Media {
            episode_group: None,
            episode_order_revision: None,
            provider: Default::default(),
            imdb_id: None,
            facts: Default::default(),
            original_language: None,
            id: 42,
            kind: "tv".into(),
            title: "Example".into(),
            original_title: "Example".into(),
            aliases: Vec::new(),
            year: "2026".into(),
            overview: String::new(),
            poster: None,
            backdrop: None,
            rating: 0.0,
        };
        crate::naming::directory(&policy.tv_series_directory, &media, "Example.S01E02.mkv")?;
    }
    Ok(())
}
fn key(settings: &Settings, phase: PostprocessPhase) -> Result<String> {
    let config = if phase == PostprocessPhase::Organization {
        // Preserve existing qBittorrent preview fingerprints across this provider upgrade.
        let downloader = match settings.downloader_kind {
            DownloaderKind::Qbittorrent => settings.qbittorrent_url.clone(),
            DownloaderKind::Transmission => format!(
                "transmission\0{}",
                crate::providers::transmission::rpc_endpoint(&settings.transmission_url)?
            ),
            DownloaderKind::Rtorrent => format!(
                "rtorrent\0{}",
                crate::providers::rtorrent::rpc_endpoint(&settings.rtorrent_url)?
            ),
        };
        serde_json::to_value((
            &settings.library_path,
            &settings.path_mappings,
            &settings.naming,
            downloader,
            &settings.postprocessing,
        ))?
    } else {
        serde_json::to_value((
            &settings.library_path,
            &settings.language,
            &settings.postprocessing,
        ))?
    };
    Ok(hex::encode(Sha256::digest(serde_json::to_vec(&config)?)))
}
fn stopped(flag: &AtomicBool) -> Result<()> {
    if flag.load(Ordering::Relaxed) {
        Err(AppError::new(
            "cancelled",
            "Post-processing cancelled. Completed files and previews are preserved.",
        ))
    } else {
        Ok(())
    }
}
pub(crate) async fn preview_cancellable<T>(
    flag: &AtomicBool,
    work: impl std::future::Future<Output = Result<T>>,
) -> Result<T> {
    tokio::pin!(work);
    loop {
        stopped(flag)?;
        tokio::select! {result=&mut work=>return result,_=tokio::time::sleep(std::time::Duration::from_millis(100))=>{}}
    }
}

pub(crate) struct MovieIdentification<'a> {
    pub identify_each_movie: bool,
    pub rules: &'a NamingRules,
    pub policy_revision: Option<&'a str>,
}

impl Engine {
    pub fn postprocess_tasks(&self) -> Result<Vec<PostprocessTask>> {
        self.db.list("postprocess")
    }
    fn postprocess_record(&self, id: &str) -> Result<PostprocessTask> {
        self.db
            .get("postprocess", id)?
            .ok_or_else(|| AppError::new("not_found", "Post-processing record not found."))
    }
    pub fn postprocess_detail(&self, id: &str) -> Result<PostprocessDetail> {
        let task = self.postprocess_record(id)?;
        let organization = task
            .organization_plan_id
            .as_ref()
            .map(|id| self.db.get("postprocess_plans", id))
            .transpose()?
            .flatten();
        let ids = task
            .scrapes
            .iter()
            .filter_map(|s| s.plan_id.as_ref())
            .collect::<Vec<_>>();
        let scrapes = self
            .scrape_plans()?
            .into_iter()
            .filter(|plan| ids.contains(&&plan.id))
            .collect();
        let older_versions = self.postprocess_older_versions(&task)?;
        Ok(PostprocessDetail {
            task,
            organization,
            scrapes,
            older_versions,
        })
    }
    fn save_postprocess(&self, record: &mut PostprocessTask) -> Result<()> {
        record.updated_at = now();
        self.db.put("postprocess", &record.id, record)?;
        self.emit("postprocess", "Post-processing updated");
        Ok(())
    }
    fn checkpoint(&self, record: &PostprocessTask, flag: &AtomicBool) -> Result<Settings> {
        stopped(flag)?;
        let settings = if record.phase == PostprocessPhase::Organization {
            let task = self.tracked_postprocess_download(&record.id)?;
            self.task_downloader(&task)?.settings
        } else {
            self.settings()?
        };
        if !settings.postprocessing.enabled {
            return Err(AppError::new(
                "postprocess_disabled",
                "Enable automatic processing in Settings before resuming.",
            ));
        }
        if record.context_key != key(&settings, record.phase)? {
            return Err(AppError::new(
                "postprocess_configuration",
                "Processing settings changed. Review the saved preview or generate a new one.",
            ));
        }
        Ok(settings)
    }
    pub fn schedule_postprocessing(self: &Arc<Self>) -> Result<()> {
        let settings = self.settings()?;
        if !settings.postprocessing.enabled && !self.music_processing_policy()?.policy.enabled {
            return Ok(());
        }
        let Ok(permit) = self.postprocess_gate.clone().try_acquire_owned() else {
            return Ok(());
        };
        let mut tasks = self.db.list::<DownloadTask>("download_tasks")?;
        tasks.sort_by(|a, b| a.created_at.cmp(&b.created_at));
        let mut inserted = 0;
        for task in tasks.into_iter().filter(|task| {
            settings.postprocessing.enabled
                && task.state == DownloadTaskState::Completed
                && task.organized_at.is_none()
        }) {
            // Music identity lives in a separate immutable acquisition record.
            // Its own opt-in policy authorizes music filesystem operations.
            if self.is_music_download(&task.id)? {
                continue;
            }
            let Ok(connection) = self.task_downloader(&task) else {
                continue;
            };
            if task.connection_key.as_deref() != connection.key().ok().as_deref() {
                continue;
            }
            let settings = &connection.settings;
            if self
                .db
                .get::<PostprocessTask>("postprocess", &task.id)?
                .is_none()
            {
                let mut record = PostprocessTask {
                    id: task.id,
                    title: task.release_title,
                    state: PostprocessState::Queued,
                    phase: PostprocessPhase::Organization,
                    policy: settings.postprocessing.clone(),
                    context_key: key(settings, PostprocessPhase::Organization)?,
                    organization_plan_id: None,
                    scrapes: vec![],
                    job_id: None,
                    error_code: None,
                    automatic_retries: None,
                    created_at: now(),
                    updated_at: now(),
                };
                self.save_postprocess(&mut record)?;
                inserted += 1;
                if inserted == 200 {
                    break;
                }
            }
        }
        let mut queue = Vec::new();
        if settings.postprocessing.enabled {
            let now = Utc::now();
            for record in self.postprocess_tasks()? {
                if record.state == PostprocessState::Queued
                    && record.retry_due(now)
                    && !self.is_music_download(&record.id)?
                {
                    queue.push(QueuedProcessing::Video(Box::new(record)));
                }
            }
        }
        queue.extend(
            self.enqueue_music_processing()?
                .into_iter()
                .map(|record| QueuedProcessing::Music(Box::new(record))),
        );
        queue.sort_by(|a, b| a.created_at().cmp(b.created_at()));
        queue.truncate(20);
        if queue.is_empty() {
            return Ok(());
        }
        let engine = self.clone();
        tokio::spawn(async move {
            let _permit = permit;
            for record in queue {
                if engine.organization_gate.available_permits() == 0 {
                    break;
                }
                let result = match record {
                    QueuedProcessing::Video(record) => {
                        if !engine.settings().is_ok_and(|s| s.postprocessing.enabled) {
                            continue;
                        }
                        engine.run_postprocess_record(*record).await
                    }
                    QueuedProcessing::Music(record) => {
                        if !engine
                            .music_processing_policy()
                            .is_ok_and(|s| s.policy.enabled)
                        {
                            continue;
                        }
                        if engine.music_scan_gate.available_permits() == 0 {
                            break;
                        }
                        engine.run_music_processing_record(*record).await
                    }
                };
                if let Err(error) = result {
                    tracing::warn!(code=%error.code,"Post-processing state could not be saved");
                }
            }
        });
        Ok(())
    }
    async fn run_postprocess_record(self: &Arc<Self>, mut record: PostprocessTask) -> Result<()> {
        let job = self.job("postprocess", &record.title)?;
        let flag = Arc::new(AtomicBool::new(false));
        lock(&self.cancellations)?.insert(job.id.clone(), flag.clone());
        record.job_id = Some(job.id.clone());
        record.state = PostprocessState::Running;
        record.error_code = None;
        self.save_postprocess(&mut record)?;
        let result = self.perform_postprocess(&mut record, &flag).await;
        let refresh = self.refresh_postprocess_scrapes(&record).await;
        let result = result.and(refresh);
        lock(&self.cancellations)?.remove(&job.id);
        self.finish(job, &result)?;
        match result {
            Ok(()) => {
                record.state = PostprocessState::Completed;
                record.phase = PostprocessPhase::Complete;
                self.save_postprocess(&mut record)?;
                self.notify_localized(
                    "success",
                    &format!("Download organized: {}", record.title),
                    Some(LocalizedMessage::PostprocessCompleted {
                        title: record.title.clone(),
                    }),
                )?;
            }
            Err(error) => {
                let retries = record.automatic_retries.unwrap_or_default();
                let retry_preview = error.retryable
                    && matches!(
                        error.code.as_str(),
                        "timeout" | "connection" | "service_unavailable"
                    )
                    && record.awaiting_preview()
                    && !flag.load(Ordering::Relaxed)
                    && usize::from(retries) < RETRY_DELAYS_MINUTES.len();
                if retry_preview {
                    record.automatic_retries = Some(retries + 1);
                }
                record.state = if error.code == "busy" || retry_preview {
                    PostprocessState::Queued
                } else {
                    PostprocessState::Review
                };
                record.error_code = Some(error.code.clone());
                self.save_postprocess(&mut record)?;
                if record.state == PostprocessState::Review {
                    self.notify_localized(
                        "warning",
                        &format!("Post-processing needs review: {}", record.title),
                        Some(LocalizedMessage::PostprocessReview {
                            title: record.title.clone(),
                            code: error.code,
                        }),
                    )?;
                }
            }
        }
        Ok(())
    }
    fn tracked_postprocess_download(&self, id: &str) -> Result<DownloadTask> {
        self.db
            .get("download_tasks", id)?
            .ok_or_else(|| AppError::new("not_found", "Download task no longer exists."))
    }

    pub(crate) fn completed_download_for_plan(
        &self,
        plan: &SavedPlan,
    ) -> Result<Option<DownloadTask>> {
        if let Some(id) = &plan.completed_download_task_id {
            return self.tracked_postprocess_download(id).map(Some);
        }
        for id in &plan.download_task_ids {
            if self
                .db
                .get::<PostprocessTask>("postprocess", id)?
                .is_some_and(|record| record.organization_plan_id.as_deref() == Some(&plan.plan.id))
            {
                return self.tracked_postprocess_download(id).map(Some);
            }
        }
        Ok(None)
    }

    pub(crate) async fn identify_download_movies(
        &self,
        files: &[PathBuf],
        words: &crate::recognize::words::Words,
        primary: &Media,
        options: MovieIdentification<'_>,
        flag: &AtomicBool,
    ) -> Result<std::collections::HashMap<String, crate::organize::MovieNaming>> {
        let MovieIdentification {
            identify_each_movie,
            rules,
            policy_revision,
        } = options;
        let mut movies = std::collections::HashMap::new();
        if files.len() < 2 {
            return Ok(movies);
        }
        let settings = self.settings()?;
        let mut nfo_bytes = 0;
        for file in files {
            stopped(flag)?;
            let mut recognized = crate::organize::recognize_movie_source(file, words)?;
            read_movie_identity(file, &mut recognized, &mut nfo_bytes)?;
            if !identify_each_movie && movie_matches(primary, &recognized, MovieMatch::Batch) {
                continue;
            }
            let media = if identify_each_movie
                && movie_matches(primary, &recognized, MovieMatch::Resolved)
            {
                primary.clone()
            } else {
                self.match_workflow_release_media(&recognized, flag)
                    .await?
                    .filter(|media| movie_matches(media, &recognized, MovieMatch::Resolved))
                    .ok_or_else(movie_identity_error)?
            };
            let policy = match policy_revision {
                Some(revision) => self.accepted_classification_policy(revision)?,
                None => self.classification_library()?.state.policy,
            };
            let (media, classification) =
                preview_cancellable(flag, self.classify_media(&media, &policy, None)).await?;
            if policy_revision.is_none() {
                self.check_classification_revision(&policy.revision)?;
            }
            let catalog = if crate::naming::needs_catalog(rules, &media) {
                Some(
                    preview_cancellable(flag, self.naming_catalog(&media, &[], &settings.language))
                        .await?,
                )
            } else {
                None
            };
            movies.insert(
                file.to_string_lossy().into_owned(),
                crate::organize::MovieNaming {
                    media,
                    classification,
                    catalog,
                },
            );
        }
        Ok(movies)
    }

    fn postprocess_scopes(&self, task: &DownloadTask) -> Result<Vec<AcquisitionScope>> {
        Ok(self
            .acquisitions()?
            .into_iter()
            .filter(|a| a.download_task_id.as_ref() == Some(&task.id))
            .map(|a| a.scope)
            .collect())
    }

    pub(crate) fn acquired_season(&self, task: &DownloadTask) -> Result<Option<u32>> {
        let mut season = None;
        for scope in self.postprocess_scopes(task)? {
            let current = match scope {
                AcquisitionScope::Episodes { season, .. } | AcquisitionScope::Season { season } => {
                    season
                }
                _ => return Ok(None),
            };
            if season.is_some_and(|season| season != current) {
                return Ok(None);
            }
            season = Some(current);
        }
        Ok(season)
    }

    pub(crate) fn verify_postprocess_scope(
        &self,
        task: &DownloadTask,
        saved: &SavedPlan,
    ) -> Result<()> {
        let plan = &saved.plan;
        if plan.entries.iter().any(|entry| entry.collision) {
            return Err(AppError::new(
                "collision",
                "Resolve destination collisions before processing.",
            ));
        }
        let media = task.media.as_ref().unwrap_or(&saved.media);
        let mapped_tv_source = if media.kind == "tv" {
            let settings = self.task_downloader(task)?.settings;
            task.content_path
                .as_deref()
                .map(|path| crate::organize::map_path(path, &settings.path_mappings))
                .transpose()?
        } else {
            None
        };
        if task.media.is_none() && !saved.tv_sidecars.is_empty() {
            let mut videos = plan
                .entries
                .iter()
                .filter(|entry| entry.kind == OrganizationFileKind::Video);
            let Some(source) = mapped_tv_source.as_ref() else {
                return Err(tv_sidecar_conflict());
            };
            let directory = source.is_dir();
            if videos.clone().count() != saved.tv_sidecars.len()
                || videos.any(|entry| {
                    let video = Path::new(&entry.source);
                    !saved.tv_sidecars.contains_key(&entry.source)
                        || !(source == video || (directory && video.starts_with(source)))
                })
            {
                return Err(tv_sidecar_conflict());
            }
        }
        let scopes = if media.kind == "tv" {
            self.postprocess_scopes(task)?
        } else {
            Vec::new()
        };
        let words = crate::recognize::words::Words::from_snapshot(
            &task
                .recognition_rules
                .clone()
                .unwrap_or(RecognitionSnapshot {
                    version: 1,
                    words: vec![],
                    release_groups: vec![],
                }),
        )?;
        let mut nfo_bytes = 0;
        let multiple_videos = plan
            .entries
            .iter()
            .filter(|entry| entry.kind == OrganizationFileKind::Video)
            .nth(1)
            .is_some();
        for entry in &plan.entries {
            if entry.kind != OrganizationFileKind::Video {
                continue;
            }
            let fallback;
            let recognition =
                if let Some(recognized) = saved.recognition_overrides.get(&entry.source) {
                    recognized
                } else {
                    let file = Path::new(&entry.source);
                    fallback = if media.kind == "tv" {
                        words.recognize(crate::organize::recognition_name(file))?
                    } else {
                        crate::organize::recognize_movie_source(file, &words)?
                    };
                    &fallback
                };
            let video_media = saved.entry_media(entry);
            if recognition
                .tmdb_tv
                .is_some_and(|tv| tv != (video_media.kind == "tv"))
                || recognition.tmdb_ids.as_ref().is_some_and(|ids| {
                    video_media.provider != MetadataProviderKind::Tmdb
                        || ids.as_slice() != [video_media.id]
                })
            {
                return Err(AppError::new(
                    "postprocess_identity",
                    "A video's media tag conflicts with the tracked title. Check the file and organize it manually.",
                ));
            }
            if media.kind != "tv" {
                if recognition.season_conflict == Some(true)
                    || recognition.season.is_some()
                    || !recognition.episodes.is_empty()
                {
                    return Err(AppError::new(
                        "postprocess_identity",
                        "A video has TV episode numbers. Check the file before organizing it as a movie.",
                    ));
                }
                let mut recognized = recognition.clone();
                read_movie_identity(Path::new(&entry.source), &mut recognized, &mut nfo_bytes)?;
                let match_kind = if saved.movie_identity(entry).is_some() {
                    MovieMatch::Resolved
                } else if multiple_videos {
                    MovieMatch::Batch
                } else {
                    let release_year = words
                        .recognize(&task.release_title)
                        .ok()
                        .and_then(|release| release.year);
                    MovieMatch::Single { release_year }
                };
                if !movie_matches(video_media, &recognized, match_kind) {
                    return Err(movie_identity_error());
                }
                continue;
            }
            let Some(season) = recognition.season.filter(|_| {
                recognition.season_conflict != Some(true) && !recognition.episodes.is_empty()
            }) else {
                return Err(AppError::new(
                    "postprocess_episodes",
                    "Confirm the episodes manually before organizing this download.",
                ));
            };
            let imdb = path_imdb_id(crate::organize::recognition_name(Path::new(&entry.source)))?;
            if imdb
                .as_ref()
                .zip(video_media.imdb_id.as_ref())
                .is_some_and(|(actual, expected)| actual != expected)
            {
                return Err(AppError::new(
                    "postprocess_identity",
                    "The video's IMDb ID conflicts with the matched show.",
                ));
            }
            let accepted = saved.tv_sidecars.get(&entry.source);
            let evidence = mapped_tv_source
                .as_ref()
                .map(|source| {
                    download_tv_evidence(source, Path::new(&entry.source), &mut nfo_bytes)
                })
                .transpose()?;
            if accepted.is_some_and(|accepted| evidence.as_ref() != Some(accepted))
                || evidence.is_some_and(|evidence| {
                    evidence.tmdb.is_some_and(|id| id != video_media.id)
                        || evidence
                            .tvdb
                            .zip(video_media.facts.tvdb_id)
                            .is_some_and(|(actual, expected)| actual != expected)
                        || evidence
                            .imdb
                            .as_ref()
                            .zip(video_media.imdb_id.as_ref())
                            .is_some_and(|(actual, expected)| actual != expected)
                        || evidence
                            .episode_group
                            .as_ref()
                            .is_some_and(|group| video_media.episode_group.as_ref() != Some(group))
                        || evidence.coordinates.is_some_and(|(nfo_season, episodes)| {
                            nfo_season != season || episodes != recognition.episodes
                        })
                })
            {
                return Err(tv_sidecar_conflict());
            }
            if let Some((matched_season, year)) = saved.identified_tv {
                if season != matched_season
                    || year.is_some_and(|year| {
                        !crate::recognize::matches_media_title(video_media, &recognition.title)
                            || recognition.year.is_some_and(|file_year| {
                                file_year != year
                                    && video_media.year.parse::<u32>().ok() != Some(file_year)
                            })
                    })
                {
                    return Err(AppError::new(
                        "postprocess_identity",
                        "A video does not match the identified TV season. Check the files and organize manually.",
                    ));
                }
            }
            if !scopes.is_empty()
                && recognition.episodes.iter().any(|episode| {
                    !scopes.iter().any(|scope| match scope {
                        AcquisitionScope::Episodes {
                            season: expected,
                            episodes,
                        } => *expected == season && episodes.contains(episode),
                        AcquisitionScope::Season { season: expected } => *expected == season,
                        _ => false,
                    })
                })
            {
                return Err(AppError::new("postprocess_scope","File episodes do not match the tracked acquisition scope. Organize manually after checking them."));
            }
        }
        Ok(())
    }
    fn recognize_download_source(
        &self,
        task: &DownloadTask,
        selected_video: Option<&Path>,
    ) -> Result<(PathBuf, ReleaseRecognition, bool)> {
        let identity_error = || {
            AppError::new(
                "postprocess_identity",
                "Confirm the matching media and organize manually.",
            )
        };
        let settings = self.task_downloader(task)?.settings;
        let mut source = task
            .content_path
            .as_deref()
            .and_then(|path| crate::organize::map_path(path, &settings.path_mappings).ok())
            .ok_or_else(identity_error)?;
        let words = match &task.recognition_rules {
            Some(snapshot) => crate::recognize::words::Words::from_snapshot(snapshot)?,
            None => crate::recognize::words::Words::new(&[])?,
        };
        let name = if source.is_dir() {
            source
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or_default()
        } else {
            crate::organize::recognition_name(&source)
        };
        let mut recognition = if source.is_dir() {
            words.recognize(name)?
        } else {
            crate::organize::recognize_movie_source(&source, &words)?
        };
        let movie = recognition.tmdb_tv != Some(true)
            && recognition.season.is_none()
            && recognition.episodes.is_empty();
        if !movie {
            recognition.imdb_id = path_imdb_id(name)?;
        }
        let mut has_nfo_identity = movie && read_movie_identity(&source, &mut recognition, &mut 0)?;
        if movie
            && source.is_dir()
            && recognition.tmdb_ids.is_none()
            && recognition.imdb_id.is_none()
        {
            let local_files;
            let video = if let Some(video) = selected_video {
                if !video.starts_with(&source) {
                    return Err(identity_error());
                }
                Some(video)
            } else {
                local_files =
                    crate::organize::movie_files(&source, None, &self.transfer_exclusions()?)?;
                match local_files.as_slice() {
                    [video] => Some(video.as_path()),
                    _ => None,
                }
            };
            if let Some(video) = video {
                let mut identified = crate::organize::recognize_movie_source(video, &words)?;
                let video_is_movie = identified.tmdb_tv != Some(true)
                    && identified.season.is_none()
                    && identified.episodes.is_empty();
                let video_has_nfo =
                    video_is_movie && read_movie_identity(video, &mut identified, &mut 0)?;
                if !video_is_movie {
                    identified.imdb_id = path_imdb_id(crate::organize::recognition_name(video))?;
                }
                if identified.season_conflict != Some(true)
                    && (identified.tmdb_ids.is_some()
                        || identified.imdb_id.is_some()
                        || (identified.year.is_some()
                            && !crate::recognize::normalized_title(&identified.title).is_empty()))
                    && (video_is_movie
                        || (identified.season.is_some() && !identified.episodes.is_empty()))
                {
                    source = video.to_path_buf();
                    recognition = identified;
                    has_nfo_identity = video_has_nfo;
                }
            }
        }
        let has_identity = match recognition.tmdb_ids.as_deref() {
            Some(ids) => ids.len() == 1,
            None => {
                (movie
                    || (recognition.season.is_some()
                        && (source.is_dir() || !recognition.episodes.is_empty())))
                    && (recognition.imdb_id.is_some()
                        || (recognition.year.is_some()
                            && !crate::recognize::normalized_title(&recognition.title).is_empty()))
            }
        };
        if !has_identity || recognition.season_conflict == Some(true) {
            return Err(identity_error());
        }
        Ok((source, recognition, has_nfo_identity))
    }

    pub(crate) async fn identify_download_tv_sidecars(
        &self,
        source: &Path,
        videos: &[PathBuf],
        task: &DownloadTask,
        flag: &AtomicBool,
    ) -> Result<Option<(Media, HashMap<String, TvHints>)>> {
        if videos.is_empty()
            || videos
                .iter()
                .any(|video| crate::organize::bluray_root(video).is_some())
        {
            return Ok(None);
        }
        let directory = source.is_dir();
        let root = if directory {
            source
        } else {
            source.parent().ok_or_else(tv_sidecar_conflict)?
        };
        let mut sidecars = HashMap::new();
        let mut budget = 0;
        for video in videos {
            stopped(flag)?;
            let hints =
                crate::library::nfo::download_episode_hints(root, video, &mut budget, directory)
                    .map_err(|error| {
                        if error.code == "nfo_identity" {
                            tv_sidecar_conflict()
                        } else {
                            error
                        }
                    })?;
            if (hints.tmdb.is_none() && hints.tvdb.is_none()) || hints.coordinates.is_none() {
                return Ok(None);
            }
            sidecars.insert(video.to_string_lossy().into_owned(), hints);
        }
        let words = match &task.recognition_rules {
            Some(snapshot) => crate::recognize::words::Words::from_snapshot(snapshot)?,
            None => crate::recognize::words::Words::new(&[])?,
        };
        let folder_name = source
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|_| directory);
        let folder = folder_name.map(|name| words.recognize(name)).transpose()?;
        let mut imdb_id = folder_name.map(path_imdb_id).transpose()?.flatten();
        let mut tmdb_id = None;
        let mut tvdb_id = None;
        for (video, hints) in &sidecars {
            stopped(flag)?;
            let video = Path::new(video);
            let Some((season, episodes)) = &hints.coordinates else {
                return Err(tv_sidecar_conflict());
            };
            if hints.episode_group.is_some()
                || tmdb_id
                    .zip(hints.tmdb)
                    .is_some_and(|(known, id)| known != id)
                || tvdb_id
                    .zip(hints.tvdb)
                    .is_some_and(|(known, id)| known != id)
            {
                return Err(tv_sidecar_conflict());
            }
            tmdb_id = tmdb_id.or(hints.tmdb);
            tvdb_id = tvdb_id.or(hints.tvdb);
            let (movie_id, movie_imdb) = crate::library::nfo::movie_ids(root, video, &mut budget)?;
            if movie_id.is_some() || movie_imdb.is_some() {
                return Err(tv_sidecar_conflict());
            }
            let name = crate::organize::recognition_name(video);
            let recognition = crate::recognize::recognize_in_season_folder(video, name, &words)?;
            for path in std::iter::once(&recognition).chain(folder.as_ref()) {
                if path.tmdb_tv == Some(false)
                    || path.season_conflict == Some(true)
                    || path.season.is_some_and(|number| number != *season)
                    || (!path.episodes.is_empty() && &path.episodes != episodes)
                {
                    return Err(tv_sidecar_conflict());
                }
                if let Some(ids) = &path.tmdb_ids {
                    let [id] = ids.as_slice() else {
                        return Err(tv_sidecar_conflict());
                    };
                    if tmdb_id.is_some_and(|known| known != *id) {
                        return Err(tv_sidecar_conflict());
                    }
                    tmdb_id = Some(*id);
                }
            }
            for imdb in hints.imdb.iter().cloned().chain(path_imdb_id(name)?) {
                if imdb_id.as_ref().is_some_and(|known| known != &imdb) {
                    return Err(tv_sidecar_conflict());
                }
                imdb_id = Some(imdb);
            }
        }
        if let Some(tvdb) = tvdb_id {
            let language = self.settings()?.language;
            let provider = self.tmdb()?;
            let mut matches = preview_cancellable(
                flag,
                provider.match_show_by_tvdb(tvdb, tmdb_id, imdb_id.as_deref(), &language),
            )
            .await
            .map_err(|error| match error.code.as_str() {
                "metadata_identity" => tv_sidecar_conflict(),
                _ => error,
            })?;
            if matches.len() != 1 {
                return Err(tv_sidecar_conflict());
            }
            let media = matches.pop().ok_or_else(tv_sidecar_conflict)?;
            return Ok(Some((media, sidecars)));
        }
        let recognition = ReleaseRecognition {
            tmdb_ids: tmdb_id.map(|id| vec![id]),
            tmdb_tv: Some(true),
            imdb_id,
            ..Default::default()
        };
        let media = self
            .match_workflow_release_media(&recognition, flag)
            .await?
            .ok_or_else(tv_sidecar_conflict)?;
        Ok(Some((media, sidecars)))
    }

    pub(crate) async fn resolve_unassigned_download(
        &self,
        task: &DownloadTask,
        first_movie: Option<&Path>,
        selected_video: Option<&Path>,
        numbered_discs: bool,
        flag: &AtomicBool,
    ) -> Result<(Media, Option<(u32, Option<u32>)>, bool)> {
        let scoped = self.recognize_download_source(task, selected_video);
        let scoped_tv = scoped.as_ref().is_ok_and(|(_, recognition, _)| {
            recognition.tmdb_tv == Some(true)
                || recognition.season.is_some()
                || !recognition.episodes.is_empty()
        });
        let use_disc_folder = numbered_discs && !scoped_tv && scoped.is_ok();
        if let Some(file) = first_movie.filter(|_| !scoped_tv && !use_disc_folder) {
            let words = crate::recognize::words::Words::from_snapshot(
                &task
                    .recognition_rules
                    .clone()
                    .unwrap_or(RecognitionSnapshot {
                        version: 1,
                        words: vec![],
                        release_groups: vec![],
                    }),
            )?;
            let mut recognition = crate::organize::recognize_movie_source(file, &words)?;
            read_movie_identity(file, &mut recognition, &mut 0)?;
            return self
                .match_workflow_release_media(&recognition, flag)
                .await?
                .filter(|media| movie_matches(media, &recognition, MovieMatch::Resolved))
                .map(|media| (media, None, false))
                .ok_or_else(movie_identity_error);
        }
        let (source, recognition, _) = scoped?;
        let media = self
            .match_workflow_release_media(&recognition, flag)
            .await?
            .ok_or_else(movie_identity_error)?;
        if recognition.tmdb_ids.is_some() || recognition.imdb_id.is_some() {
            let scope = recognition
                .season
                .filter(|_| media.kind == "tv")
                .map(|season| (season, None));
            return Ok((media, scope, use_disc_folder));
        }
        if media.kind == "tv" {
            let (season, year) = recognition
                .season
                .zip(recognition.year)
                .ok_or_else(movie_identity_error)?;
            return Ok((media, Some((season, Some(year))), false));
        }
        if (media.year.parse::<u32>().ok() == recognition.year
            && crate::recognize::matches_media_title(&media, &recognition.title))
            || (source.is_file() && unassigned_movie_year_matches(task, &media, &recognition)?)
        {
            Ok((media, None, use_disc_folder))
        } else {
            Err(movie_identity_error())
        }
    }

    pub(crate) async fn preview_completed_download(
        &self,
        task: &DownloadTask,
        flag: &AtomicBool,
    ) -> Result<OrganizationPlan> {
        let hash = task
            .torrent_hash
            .as_deref()
            .ok_or_else(|| AppError::new("download_identity", "No confirmed torrent hash."))?;
        preview_cancellable(
            flag,
            Box::pin(
                self.preview_download_organization(
                    hash,
                    task.media.clone(),
                    Some(
                        task.downloader_id
                            .as_deref()
                            .unwrap_or(crate::downloads::connections::LEGACY),
                    ),
                    0,
                    Some((task, flag)),
                ),
            ),
        )
        .await
    }

    pub(crate) fn validate_completed_download_plan(
        &self,
        task: &DownloadTask,
        plan: &SavedPlan,
    ) -> Result<()> {
        if task.state != DownloadTaskState::Completed
            || task.connection_key.as_ref() != Some(&self.task_downloader(task)?.key()?)
            || !plan.download_task_ids.contains(&task.id)
        {
            return Err(AppError::new(
                "postprocess_download",
                "Reconcile the original downloader and confirm this torrent has completed.",
            ));
        }
        if task.media.is_none() && plan.movie_identities.is_empty() && plan.tv_sidecars.is_empty() {
            let mut videos = plan
                .plan
                .entries
                .iter()
                .filter(|entry| entry.kind == OrganizationFileKind::Video);
            let selected_video = if plan.torrent_manifest.is_some() {
                let mut files = videos.clone();
                files
                    .next()
                    .filter(|_| files.next().is_none())
                    .map(|entry| Path::new(&entry.source))
            } else {
                None
            };
            let (source, recognition, has_nfo_identity) =
                self.recognize_download_source(task, selected_video)?;
            let video_count = videos.clone().count();
            let single_movie_or_disc_set = video_count == 1
                || (video_count > 1
                    && videos.clone().all(|entry| {
                        crate::organize::numbered_movie_disc(Path::new(&entry.source), &source)
                    }));
            let tv = recognition.season.is_some() || !recognition.episodes.is_empty();
            let matches_source = if has_nfo_identity {
                recognition
                    .tmdb_ids
                    .as_deref()
                    .is_none_or(|ids| ids == [plan.media.id])
                    && recognition
                        .imdb_id
                        .as_ref()
                        .is_none_or(|id| plan.media.imdb_id.as_ref() == Some(id))
                    && single_movie_or_disc_set
            } else if let Some(ids) = recognition.tmdb_ids.as_deref() {
                ids == [plan.media.id]
                    && recognition
                        .imdb_id
                        .as_ref()
                        .is_none_or(|id| plan.media.imdb_id.as_ref() == Some(id))
            } else if let Some(imdb) = recognition.imdb_id.as_ref() {
                plan.media.imdb_id.as_ref() == Some(imdb) && (tv || single_movie_or_disc_set)
            } else if tv {
                plan.identified_tv.is_some_and(|(season, year)| {
                    recognition.season == Some(season)
                        && recognition.year == year
                        && crate::recognize::matches_media_title(&plan.media, &recognition.title)
                        && videos.clone().next().is_some()
                })
            } else {
                let matches_videos = videos.clone().all(|entry| {
                    plan.recognition_overrides
                        .get(&entry.source)
                        .is_none_or(|video| {
                            video.year.is_none_or(|year| {
                                Some(year) == recognition.year
                                    && crate::recognize::matches_media_title(
                                        &plan.media,
                                        &video.title,
                                    )
                            })
                        })
                });
                matches_videos
                    && single_movie_or_disc_set
                    && crate::recognize::matches_media_title(&plan.media, &recognition.title)
                    && (plan.media.year.parse::<u32>().ok() == recognition.year
                        || (source.is_file()
                            && unassigned_movie_year_matches(task, &plan.media, &recognition)?))
            };
            if !matches_source
                || recognition.tmdb_tv.unwrap_or(tv) != (plan.media.kind == "tv")
                || videos.any(|entry| !Path::new(&entry.source).starts_with(&source))
            {
                return Err(movie_identity_error());
            }
        }
        self.verify_postprocess_scope(task, plan)
    }
    async fn perform_postprocess(
        self: &Arc<Self>,
        record: &mut PostprocessTask,
        flag: &Arc<AtomicBool>,
    ) -> Result<()> {
        self.checkpoint(record, flag)?;
        let mut task = self.tracked_postprocess_download(&record.id)?;
        if record.phase == PostprocessPhase::Organization {
            if task.state != DownloadTaskState::Completed
                || task.connection_key.as_ref() != Some(&self.task_downloader(&task)?.key()?)
            {
                return Err(AppError::new(
                    "postprocess_download",
                    "Reconcile the original downloader and confirm this torrent has completed.",
                ));
            }
            if task.organized_at.is_none() {
                if record.organization_plan_id.is_none() {
                    let plan = Box::pin(self.preview_completed_download(&task, flag)).await?;
                    self.db.put("postprocess_plans", &plan.id, &plan)?;
                    record.organization_plan_id = Some(plan.id);
                    self.save_postprocess(record)?;
                }
                let plan_id = record.organization_plan_id.as_deref().ok_or_else(|| {
                    AppError::new("not_found", "Organization preview no longer exists.")
                })?;
                self.checkpoint(record, flag)?;
                self.execute_organization_with_cancel(plan_id, Some(flag.clone()))
                    .await?;
                task = self.tracked_postprocess_download(&record.id)?;
            }
            let captured = self.checkpoint(record, flag)?;
            record.phase = PostprocessPhase::Metadata;
            record.context_key = key(&captured, record.phase)?;
            record.scrapes = task
                .library_item_ids
                .iter()
                .map(|id| PostprocessScrape {
                    item_id: id.clone(),
                    plan_id: None,
                    completed: false,
                })
                .collect();
            self.save_postprocess(record)?;
        }
        if record.policy.site_subtitles == Some(true)
            || record.policy.site_tv_subtitles == Some(true)
        {
            self.attach_tracker_subtitles(&task, record, flag).await?;
        }
        if !record.policy.scrape {
            return stopped(flag);
        }
        if record.scrapes.is_empty() {
            return Err(AppError::new(
                "postprocess_library",
                "No linked library files were recorded. Check the organization history.",
            ));
        }
        for index in 0..record.scrapes.len() {
            if record.scrapes[index].completed {
                continue;
            }
            self.checkpoint(record, flag)?;
            if let Some(id) = record.scrapes[index].plan_id.as_deref() {
                if self.db.get::<ScrapeResult>("scrape_history", id)?.is_some() {
                    record.scrapes[index].completed = true;
                    self.save_postprocess(record)?;
                    continue;
                }
            }
            if record.scrapes[index].plan_id.is_none() {
                let item = self
                    .db
                    .get::<LibraryItem>("library", &record.scrapes[index].item_id)?
                    .ok_or_else(|| {
                        AppError::new(
                            "not_found",
                            "Organized file no longer exists in the library.",
                        )
                    })?;
                let series_root =
                    if item.media.kind == "tv" && !record.policy.tv_series_directory.is_empty() {
                        let filename = Path::new(&item.path)
                            .file_name()
                            .and_then(|v| v.to_str())
                            .ok_or_else(|| {
                            AppError::new("filesystem", "Unsupported filename encoding.")
                        })?;
                        let relative = crate::naming::directory_classified(
                            &record.policy.tv_series_directory,
                            &item.media,
                            filename,
                            item.classification.as_ref(),
                        )?;
                        Some(
                            crate::library::item_root(&self.settings()?, &item)?
                                .join(relative)
                                .to_string_lossy()
                                .into_owned(),
                        )
                    } else {
                        None
                    };
                let plan = self
                    .preview_scrape_with_cancel(
                        &item.id,
                        ScrapeOptions {
                            nfo: true,
                            artwork: record.policy.artwork,
                            series_root,
                            replace_existing: false,
                            all_season_artwork: false,
                        },
                        Some(flag.clone()),
                    )
                    .await?;
                record.scrapes[index].plan_id = Some(plan.id);
                self.save_postprocess(record)?;
            }
            self.checkpoint(record, flag)?;
            let plan_id = record.scrapes[index].plan_id.as_deref().ok_or_else(|| {
                AppError::new("postprocess_scrape", "The scrape plan is missing.")
            })?;
            self.execute_scrape_with_cancel(plan_id, Some(flag.clone()), false)
                .await?;
            record.scrapes[index].completed = true;
            self.save_postprocess(record)?;
        }
        stopped(flag)
    }
    async fn refresh_postprocess_scrapes(&self, record: &PostprocessTask) -> Result<()> {
        let mut completed = Vec::new();
        for scrape in &record.scrapes {
            let Some(plan_id) = scrape.plan_id.as_deref() else {
                continue;
            };
            let Some(result) = self.db.get::<ScrapeResult>("scrape_history", plan_id)? else {
                continue;
            };
            if result.item_id != scrape.item_id
                || (result.created.is_empty() && result.replaced.is_empty())
            {
                continue;
            }
            if let Some(item) = self.db.get::<LibraryItem>("library", &scrape.item_id)? {
                let mut paths = vec![item.path];
                paths.extend(result.created.into_iter().chain(result.replaced));
                completed.push((item.media, paths));
            }
        }
        let paths: Vec<_> = completed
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
    pub fn retry_postprocess(self: &Arc<Self>, id: &str, rebuild: bool) -> Result<()> {
        self.retry_postprocess_revision(id, rebuild, None)
    }

    pub(crate) fn retry_postprocess_revision(
        self: &Arc<Self>,
        id: &str,
        rebuild: bool,
        updated_at: Option<&str>,
    ) -> Result<()> {
        let _permit = self
            .postprocess_gate
            .try_acquire()
            .map_err(|_| AppError::new("busy", "Post-processing is running."))?;
        let mut record = self.postprocess_record(id)?;
        if updated_at.is_some_and(|expected| expected != record.updated_at) {
            return Err(AppError::new(
                "postprocess_state",
                "The review changed. Reload it before retrying.",
            ));
        }
        if record.state != PostprocessState::Review {
            return Err(AppError::new(
                "postprocess_state",
                "Only a review entry can be resumed.",
            ));
        }
        let task = self.tracked_postprocess_download(id)?;
        let settings = if record.phase == PostprocessPhase::Organization {
            self.task_downloader(&task)?.settings
        } else {
            self.settings()?
        };
        if !settings.postprocessing.enabled {
            return Err(AppError::new(
                "postprocess_disabled",
                "Enable automatic processing in Settings before resuming.",
            ));
        }
        if record.phase == PostprocessPhase::Organization && task.organized_at.is_some() {
            record.phase = PostprocessPhase::Metadata;
            record.scrapes = task
                .library_item_ids
                .iter()
                .map(|id| PostprocessScrape {
                    item_id: id.clone(),
                    plan_id: None,
                    completed: false,
                })
                .collect();
            record.context_key = key(&settings, record.phase)?;
        }
        if rebuild && record.phase == PostprocessPhase::Organization {
            if !task.library_item_ids.is_empty() {
                return Err(AppError::new(
                    "postprocess_partial",
                    "Some files were already organized. Resume the saved plan or finish manually.",
                ));
            }
            if let Some(id) = record.organization_plan_id.as_deref() {
                let plan = self.postprocess_detail(&record.id)?.organization;
                if let Some(plan) = plan {
                    for entry in &plan.entries {
                        if self
                            .db
                            .get::<bool>("organized_files", &format!("{id}:{}", entry.destination))?
                            .unwrap_or(false)
                        {
                            return Err(AppError::new("postprocess_partial","Some files were already organized. Resume the saved plan or finish manually."));
                        }
                    }
                }
                self.db.delete("plans", id)?;
            }
            record.organization_plan_id = None;
        } else if rebuild {
            for scrape in &mut record.scrapes {
                if !scrape.completed {
                    if let Some(id) = scrape.plan_id.as_deref() {
                        self.discard_scrape_plan(id)?;
                    }
                    scrape.plan_id = None;
                }
            }
        } else if record.context_key != key(&settings, record.phase)? {
            return Err(AppError::new(
                "postprocess_configuration",
                "Settings changed; generate a new preview after reviewing completed files.",
            ));
        }
        record.context_key = key(&settings, record.phase)?;
        record.policy = settings.postprocessing;
        record.state = PostprocessState::Queued;
        record.error_code = None;
        record.automatic_retries = None;
        self.save_postprocess(&mut record)
    }
    pub fn skip_postprocess(&self, id: &str) -> Result<()> {
        let _permit = self
            .postprocess_gate
            .try_acquire()
            .map_err(|_| AppError::new("busy", "Post-processing is running."))?;
        let mut record = self.postprocess_record(id)?;
        if !matches!(
            record.state,
            PostprocessState::Queued | PostprocessState::Review
        ) {
            return Err(AppError::new(
                "postprocess_state",
                "Only pending or review entries can be skipped.",
            ));
        }
        record.state = PostprocessState::Skipped;
        record.error_code = None;
        self.save_postprocess(&mut record)
    }
}

fn tv_sidecar_conflict() -> AppError {
    AppError::new(
        "postprocess_identity",
        "A TV sidecar conflicts with the show's identity or episode numbers. Check the file before organizing it.",
    )
}

pub(crate) fn download_tv_evidence(
    source: &Path,
    video: &Path,
    budget: &mut usize,
) -> Result<crate::library::nfo::TvHints> {
    let directory = source.is_dir();
    let root = if directory {
        Some(source)
    } else {
        source.parent()
    };
    let Some(root) = root.filter(|root| video.starts_with(root)) else {
        return Ok(Default::default());
    };
    crate::library::nfo::download_tv_hints(root, video, budget, directory).map_err(|error| {
        if error.code == "nfo_identity" {
            tv_sidecar_conflict()
        } else {
            error
        }
    })
}

fn movie_identity_error() -> AppError {
    AppError::new(
        "postprocess_identity",
        "A video identifies a different movie. Check the files and organize them individually.",
    )
}

fn read_movie_identity(
    file: &Path,
    recognition: &mut ReleaseRecognition,
    budget: &mut usize,
) -> Result<bool> {
    let (directory, name) = if file.is_dir() {
        (
            file,
            file.file_name()
                .and_then(|name| name.to_str())
                .unwrap_or_default(),
        )
    } else {
        let directory = crate::organize::bluray_root(file)
            .or_else(|| file.parent())
            .ok_or_else(movie_identity_error)?;
        (directory, crate::organize::recognition_name(file))
    };
    let folder_name = directory.file_name().and_then(|value| value.to_str());
    let identity_name = folder_name
        .filter(|folder| crate::recognize::auxiliary_filename_uses_parent(name, folder))
        .unwrap_or(name);
    if let Some(id) = path_imdb_id(identity_name)? {
        if recognition
            .imdb_id
            .as_ref()
            .is_some_and(|known| known != &id)
        {
            return Err(movie_identity_error());
        }
        recognition.imdb_id = Some(id);
    }
    let (tmdb, imdb) = crate::library::nfo::movie_ids(directory, file, budget)?;
    let has_nfo_identity = tmdb.is_some() || imdb.is_some();
    if tmdb.is_some_and(|id| {
        recognition
            .tmdb_ids
            .as_deref()
            .is_some_and(|ids| ids != [id])
    }) || imdb
        .as_ref()
        .zip(recognition.imdb_id.as_ref())
        .is_some_and(|(a, b)| a != b)
    {
        return Err(movie_identity_error());
    }
    if let Some(id) = tmdb {
        recognition.tmdb_ids = Some(vec![id]);
    }
    if imdb.is_some() {
        recognition.imdb_id = imdb;
    }
    Ok(has_nfo_identity)
}

fn path_imdb_id(name: &str) -> Result<Option<String>> {
    let mut path_ids = crate::library::matching::hints::imdb_ids(name);
    let id = path_ids.next();
    if path_ids.any(|other| Some(&other) != id.as_ref()) {
        return Err(AppError::new(
            "postprocess_identity",
            "The path contains conflicting IMDb IDs.",
        ));
    }
    Ok(id)
}

enum MovieMatch {
    Single { release_year: Option<u32> },
    Batch,
    Resolved,
}

fn unassigned_movie_year_matches(
    task: &DownloadTask,
    media: &Media,
    file: &ReleaseRecognition,
) -> Result<bool> {
    let adjacent_year = file
        .year
        .zip(media.year.parse::<u32>().ok())
        .is_some_and(|(actual, expected)| actual.abs_diff(expected) == 1);
    if media.kind != "movie" || !adjacent_year {
        return Ok(false);
    }
    let words = match &task.recognition_rules {
        Some(snapshot) => crate::recognize::words::Words::from_snapshot(snapshot)?,
        None => crate::recognize::words::Words::new(&[])?,
    };
    let release = words.recognize(&task.release_title)?;
    let scope = || MovieMatch::Single {
        release_year: release.year,
    };
    Ok(release.year == file.year
        && crate::recognize::matches_media_title(media, &release.title)
        && movie_matches(media, &release, scope())
        && movie_matches(media, file, scope()))
}

fn movie_matches(media: &Media, recognition: &ReleaseRecognition, match_kind: MovieMatch) -> bool {
    if media.kind != "movie"
        || recognition.tmdb_tv == Some(true)
        || recognition.season_conflict == Some(true)
        || recognition.season.is_some()
        || !recognition.episodes.is_empty()
    {
        return false;
    }
    let ids = recognition.tmdb_ids.as_deref();
    let imdb = recognition.imdb_id.as_ref().zip(media.imdb_id.as_ref());
    if ids.is_some_and(|ids| media.provider != MetadataProviderKind::Tmdb || ids != [media.id])
        || imdb.is_some_and(|(actual, expected)| actual != expected)
    {
        return false;
    }
    if ids.is_some() || imdb.is_some() {
        return true;
    }
    let years = recognition.year.zip(media.year.parse::<u32>().ok());
    let title_matches = || crate::recognize::matches_media_title(media, &recognition.title);
    match match_kind {
        MovieMatch::Single { release_year } => years.is_none_or(|(actual, expected)| {
            actual == expected
                || (actual.abs_diff(expected) == 1
                    && release_year == Some(actual)
                    && title_matches())
        }),
        MovieMatch::Batch => {
            recognition.imdb_id.is_none()
                && years.is_none_or(|(actual, expected)| actual == expected)
                && (recognition.year.is_none()
                    || crate::recognize::normalized_title(&recognition.title).is_empty()
                    || title_matches())
        }
        MovieMatch::Resolved => {
            years.is_some_and(|(actual, expected)| actual == expected) && title_matches()
        }
    }
}
