use super::*;
use crate::models::LibraryAvailability;
use crate::music::{
    audio::{AudioReadStatus, AudioWarningCode},
    library::{candidate, MusicLibraryFile, MusicScanReport},
    lyrics::{MusicLyricsPolicy, MusicLyricsQuery},
    organization::{
        self, MusicOrganizationEntryState, MusicOrganizationKind, MusicOrganizationState,
    },
    recognition::{
        image_catalog_tracks, image_cue, MusicBatchFileStatus, MusicBatchRecognitionStatus,
    },
    tagging::{self, MusicTagPolicy, MusicTaggingEntry, MusicTaggingEntryState, MusicTaggingState},
};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    fs,
    time::Duration,
};

fn audio_paths(
    root: &Path,
    path: &Path,
    flag: &AtomicBool,
    visited: &mut usize,
    depth: usize,
    found: &mut BTreeSet<String>,
) -> Result<()> {
    stopped(flag)?;
    *visited += 1;
    if *visited > 100_000 || depth > 32 {
        return Err(failure("music_processing_scope"));
    }
    let metadata = fs::symlink_metadata(path)?;
    if crate::library::is_link(&metadata) {
        return Err(failure("unsafe_path"));
    }
    if metadata.is_dir() {
        for entry in fs::read_dir(path)? {
            audio_paths(root, &entry?.path(), flag, visited, depth + 1, found)?;
        }
    } else if metadata.is_file()
        && candidate(path)
        && !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("cue"))
    {
        let path = crate::library::checked_file(root, path)?;
        found.insert(crate::library::path_key(&path));
        if found.len() > FILE_LIMIT {
            return Err(failure("music_processing_scope"));
        }
    }
    Ok(())
}

impl Engine {
    async fn scrape_processed_music_lyrics(
        &self,
        saved: &mut SavedTask,
        flag: &AtomicBool,
    ) -> Result<()> {
        let policy = self.settings()?.music_lyrics_policy;
        if policy == MusicLyricsPolicy::Skip {
            return Ok(());
        }
        let deadline = tokio::time::Instant::now() + Duration::from_secs(120);
        let destinations = saved.task.destination_ids.clone();
        for id in destinations {
            if saved.lyrics_done.contains(&id) {
                continue;
            }
            self.music_processing_checkpoint(saved, flag)?;
            if tokio::time::Instant::now() >= deadline {
                break;
            }
            let trusted = organization::trusted_destination(self, &id)?;
            tagging::verify_current_destination(self, &trusted, flag)?;
            let outcome = self
                .scrape_organized_music_lyrics(&trusted, policy, deadline, flag, || {
                    self.music_processing_checkpoint(saved, flag)
                })
                .await;
            if let Err(error) = outcome {
                if matches!(
                    error.code.as_str(),
                    "cancelled"
                        | "source_changed"
                        | "music_processing_changed"
                        | "music_processing_disabled"
                ) {
                    return Err(error);
                }
                tracing::debug!(code = %error.code, "Automatic music lyric lookup did not finish");
            }
            saved.lyrics_done.push(id);
            persist(self, saved)?;
        }
        Ok(())
    }

    pub(in crate::music) async fn scrape_organized_music_lyrics(
        &self,
        trusted: &organization::TrustedMusicDestination,
        policy: MusicLyricsPolicy,
        deadline: tokio::time::Instant,
        flag: &AtomicBool,
        before_write: impl FnOnce() -> Result<()> + Send,
    ) -> Result<()> {
        let audio = crate::library::checked_file(
            Path::new(&trusted.root.path),
            Path::new(&trusted.record.path),
        )?;
        let candidate = &trusted.source.binding.candidate;
        let query = MusicLyricsQuery {
            title: candidate.track.title.clone(),
            artist: candidate.track.artist_name.clone(),
            album: candidate.release.title.clone(),
            duration_seconds: candidate.track.length_seconds,
            isrc: candidate
                .track
                .metadata
                .as_ref()
                .and_then(|meta| meta.isrcs.first())
                .cloned()
                .unwrap_or_default(),
            version: String::new(),
        };
        let timeout = deadline.min(tokio::time::Instant::now() + Duration::from_secs(30));
        crate::postprocess::preview_cancellable(flag, async {
            tokio::time::timeout_at(
                timeout,
                self.scrape_music_lyrics_at(audio, &query, policy, before_write),
            )
            .await
            .map_err(|_| AppError::new("lyrics_timeout", "Lyric lookup timed out."))?
        })
        .await
        .map(|_| ())
    }

    pub(super) fn music_processing_checkpoint(
        &self,
        saved: &SavedTask,
        flag: &AtomicBool,
    ) -> Result<()> {
        stopped(flag)?;
        let policy = self.music_processing_policy()?;
        if !policy.policy.enabled {
            return Err(failure("music_processing_disabled"));
        }
        if policy.revision != saved.task.policy_revision || policy.policy != saved.task.policy {
            return Err(failure("music_processing_changed"));
        }
        let context = saved
            .context
            .as_ref()
            .ok_or_else(|| failure("music_processing_changed"))?;
        let task: DownloadTask = self
            .db
            .get("download_tasks", &saved.task.task_id)?
            .ok_or_else(|| failure("music_processing_changed"))?;
        let mut current = store::capture(self, &task, &saved.task.policy)?;
        current.file_ids = context.file_ids.clone();
        if fingerprint(&current)? != fingerprint(context)? {
            return Err(failure("music_processing_changed"));
        }
        for root in &context.allowed_roots {
            journal::check_root(root)?;
        }
        journal::check_root(&context.source_root)?;
        journal::check_root(&context.destination_root)?;
        stopped(flag)
    }

    fn music_processing_scope(
        &self,
        saved: &SavedTask,
        flag: &AtomicBool,
    ) -> Result<Vec<MusicLibraryFile>> {
        let context = saved
            .context
            .as_ref()
            .ok_or_else(|| failure("music_processing_changed"))?;
        let mut paths = BTreeSet::new();
        audio_paths(
            Path::new(&context.source_root.path),
            Path::new(&context.source.path),
            flag,
            &mut 0,
            0,
            &mut paths,
        )?;
        if paths.is_empty() {
            return Err(failure("music_processing_scope"));
        }
        let file_ids = if context.file_ids.is_empty() {
            // Inventory IDs use the normalized absolute path. Load only the
            // exact walked set (at most 100 files), including on the first pass.
            paths
                .iter()
                .map(|path| hex::encode(Sha256::digest(path.as_bytes())))
                .collect::<Vec<_>>()
        } else {
            context.file_ids.clone()
        };
        let files = file_ids
            .iter()
            .map(|id| {
                stopped(flag)?;
                self.db
                    .get::<MusicLibraryFile>("music_library_files", id)?
                    .ok_or_else(|| failure("music_processing_changed"))
            })
            .collect::<Result<Vec<_>>>()?;
        let selected: Vec<_> = files
            .into_iter()
            .filter(|file| paths.contains(&crate::library::path_key(Path::new(&file.path))))
            .collect();
        if selected.len() != paths.len()
            || selected.is_empty()
            || selected.len() > FILE_LIMIT
            || (!context.file_ids.is_empty() && selected.len() != context.file_ids.len())
            || selected.iter().any(|file| {
                file.availability != LibraryAvailability::Present
                    || !matches!(
                        file.evidence.status,
                        AudioReadStatus::Read | AudioReadStatus::Partial
                    )
                    || file.evidence.properties.is_none()
                    || file.evidence.warnings.iter().any(|warning| {
                        (crate::music::library::blocks_automatic_music(
                            &file.evidence,
                            warning.code,
                        ) && !(warning.code == AudioWarningCode::CueLogicalTracks
                            && image_cue(file).is_some()))
                            || matches!(
                                warning.code,
                                AudioWarningCode::ProbeLimit
                                    | AudioWarningCode::ProbeTimeout
                                    | AudioWarningCode::TagLimit
                            )
                    })
            })
        {
            return Err(failure("music_processing_scope"));
        }
        for file in &selected {
            stopped(flag)?;
            crate::library::checked_file(
                Path::new(&context.source_root.path),
                Path::new(&file.path),
            )?;
            if crate::service::source_signature(Path::new(&file.path))? != file.signature {
                return Err(failure("source_changed"));
            }
        }
        Ok(selected)
    }

    async fn wait_music_processing_child(&self, id: &str, flag: &AtomicBool) -> Result<()> {
        // A parent cancellation propagates to the child, but the shared scheduler
        // permit stays held until the child has stopped its journaled writes.
        loop {
            let job: Job = self
                .db
                .get("jobs", id)?
                .ok_or_else(|| failure("music_processing_changed"))?;
            let active = lock(&self.cancellations)?.contains_key(id);
            if !["running", "queued"].contains(&job.state.as_str()) && !active {
                stopped(flag)?;
                return if job.state == "completed" {
                    Ok(())
                } else {
                    let code = match &job.localized_detail {
                        Some(LocalizedMessage::Error { code, .. }) => code.as_str(),
                        _ => {
                            if job.state == "cancelled" {
                                "cancelled"
                            } else {
                                "music_processing_interrupted"
                            }
                        }
                    };
                    Err(failure(code))
                };
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    async fn drain_music_processing_children(&self, parent_id: &str, flag: &Arc<AtomicBool>) {
        // Failed parent persistence must not detach a filesystem worker. Keep
        // the dispatcher permit until every inherited child has stopped.
        loop {
            let active = match lock(&self.cancellations) {
                Ok(flags) => flags
                    .iter()
                    .any(|(id, child)| id != parent_id && Arc::ptr_eq(child, flag)),
                Err(error) => {
                    tracing::error!(code=%error.code, "Waiting for music child workers after cancellation-state failure");
                    true
                }
            };
            if !active {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    fn verify_music_processing_publications(
        &self,
        saved: &SavedTask,
        flag: &AtomicBool,
    ) -> Result<Vec<String>> {
        self.check_music_processing_publications(saved, flag, None)
    }

    fn verify_music_processing_before_tagging(
        &self,
        saved: &SavedTask,
        flag: &AtomicBool,
    ) -> Result<()> {
        self.music_processing_scope(saved, flag)?;
        let chunks = saved.task.destination_ids.chunks(20).collect::<Vec<_>>();
        if saved.task.tagging_plan_ids.len() > chunks.len()
            || (saved.task.policy.tag_policy == MusicTagPolicy::Skip
                && !saved.task.tagging_plan_ids.is_empty())
        {
            return Err(failure("music_processing_changed"));
        }
        let mut plans = HashSet::new();
        let mut recovering = HashMap::new();
        for (index, id) in saved.task.tagging_plan_ids.iter().enumerate() {
            stopped(flag)?;
            let plan = self.music_tagging_plan(id)?;
            let chunk = chunks[index];
            if !plans.insert(id)
                || plan.text_policy != saved.task.policy.tag_policy
                || plan.cover_policy != MusicTagPolicy::Skip
                || plan.cover_path.is_some()
                || plan.entries.len() != chunk.len()
                || plan.state == MusicTaggingState::Discarded
            {
                return Err(failure("music_processing_changed"));
            }
            let mut destinations = HashSet::new();
            for entry in plan.entries {
                if !chunk.contains(&entry.destination_id)
                    || !destinations.insert(entry.destination_id.clone())
                {
                    return Err(failure("music_processing_changed"));
                }
                if plan.state != MusicTaggingState::Completed
                    && plan.can_execute
                    && entry.requires_write
                    && !matches!(
                        entry.state,
                        MusicTaggingEntryState::Completed | MusicTaggingEntryState::Noop
                    )
                {
                    recovering.insert(entry.destination_id.clone(), entry);
                }
            }
        }
        self.check_music_processing_publications(saved, flag, Some(&recovering))?;
        Ok(())
    }

    fn check_music_processing_publications(
        &self,
        saved: &SavedTask,
        flag: &AtomicBool,
        recovering: Option<&HashMap<String, MusicTaggingEntry>>,
    ) -> Result<Vec<String>> {
        let context = saved
            .context
            .as_ref()
            .ok_or_else(|| failure("music_processing_changed"))?;
        let plan_id = saved
            .task
            .organization_plan_id
            .as_ref()
            .ok_or_else(|| failure("music_processing_changed"))?;
        let plan = self.music_organization_plan(plan_id)?;
        let target = acquisition::target_for_task(self, &saved.task.task_id)?;
        if plan.state != MusicOrganizationState::Completed
            || plan.release_id != target.release.id
            || plan.album_id != target.album.id
        {
            return Err(failure("music_processing_identity"));
        }
        let audio: Vec<_> = plan
            .entries
            .iter()
            .filter(|entry| entry.kind == MusicOrganizationKind::Audio)
            .collect();
        if audio.len() != context.file_ids.len() {
            return Err(failure("music_processing_identity"));
        }
        let mut tracks = HashSet::new();
        let mut files = HashSet::new();
        let mut destinations = Vec::new();
        for entry in audio {
            stopped(flag)?;
            if entry.state != MusicOrganizationEntryState::Completed
                || !context.file_ids.contains(&entry.file_id)
                || !files.insert(entry.file_id.clone())
                || entry.binding.candidate.album.id != target.album.id
                || entry.binding.candidate.release.id != target.release.id
                || !target.tracks.iter().any(|track| {
                    track.id == entry.binding.candidate.track.id
                        && track.disc_number == entry.binding.candidate.track.disc_number
                        && track.position == entry.binding.candidate.track.position
                })
            {
                return Err(failure("music_processing_identity"));
            }
            let trusted = organization::trusted_destination(self, &entry.id)?;
            if trusted.source.cue_sheet.is_some() {
                organization::verify_published_cue(self, plan_id, &entry.file_id, flag)?;
                for track in image_catalog_tracks(self, &trusted.source)? {
                    if !target.tracks.iter().any(|expected| {
                        expected.id == track.id
                            && expected.disc_number == track.disc_number
                            && expected.position == track.position
                    }) || !tracks.insert(track.id)
                    {
                        return Err(failure("music_processing_identity"));
                    }
                }
            } else if !tracks.insert(entry.binding.candidate.track.id.clone()) {
                return Err(failure("music_processing_identity"));
            }
            if let Some(tag) = recovering.and_then(|entries| entries.get(&entry.id)) {
                if tag.path != trusted.record.path
                    || fingerprint(&tag.binding)? != fingerprint(&entry.binding)?
                {
                    return Err(failure("music_processing_changed"));
                }
                journal::check_root(&trusted.root)?;
                crate::music::recognition::check_organization_source(self, &trusted.source)?;
                // Only this parent's unfinished linked write may have an absent
                // or newly published artifact. Its existing tagging journal must
                // prove ownership before resuming; every other receipt is strict.
            } else {
                tagging::verify_current_destination(self, &trusted, flag)?;
            }
            destinations.push(entry.id.clone());
        }
        if tracks.len() != target.tracks.len()
            || (recovering.is_some() && destinations != saved.task.destination_ids)
        {
            return Err(failure("music_processing_identity"));
        }
        Ok(destinations)
    }

    pub(crate) async fn run_music_processing_record(
        self: &Arc<Self>,
        record: MusicProcessingTask,
    ) -> Result<()> {
        let (mut saved, job, flag) = {
            let _gate = lock(&self.music_processing_config_gate)?;
            let mut saved = load(self, &record.task_id)?;
            if saved.task.state != MusicProcessingState::Queued
                || saved.task.revision != record.revision
            {
                return Ok(());
            }
            let policy = self.music_processing_policy()?;
            if !policy.policy.enabled {
                return Ok(());
            }
            let flag = Arc::new(AtomicBool::new(false));
            let job = self.job("music_processing", &saved.task.title)?;
            lock(&self.cancellations)?.insert(job.id.clone(), flag.clone());
            saved.task.job_id = Some(job.id.clone());
            saved.task.state = MusicProcessingState::Running;
            saved.task.error_code = None;
            if let Err(error) = persist(self, &mut saved) {
                lock(&self.cancellations)?.remove(&job.id);
                self.finish(job, &Err(error.clone()))?;
                return Err(error);
            }
            (saved, job, flag)
        };
        let result = self
            .perform_music_processing(&mut saved, flag.clone())
            .await;
        if result.is_err() {
            flag.store(true, Ordering::Relaxed);
        }
        self.drain_music_processing_children(&job.id, &flag).await;
        // Finishing and policy invalidation use the same lock order as cancel_job.
        lock(&self.cancellations)?.remove(&job.id);
        self.finish(job, &result)?;
        saved.task.state = match &result {
            Ok(()) => MusicProcessingState::Completed,
            Err(error) if error.code == "busy" && !store::has_effects(self, &saved)? => {
                MusicProcessingState::Queued
            }
            Err(_) => MusicProcessingState::Review,
        };
        saved.task.error_code = result.as_ref().err().map(|error| error.code.clone());
        persist(self, &mut saved)?;
        match result {
            Ok(()) => self.notify_localized(
                "success",
                &format!("Music organized: {}", saved.task.title),
                Some(LocalizedMessage::PostprocessCompleted {
                    title: saved.task.title,
                }),
            )?,
            Err(error) if saved.task.state == MusicProcessingState::Review => self
                .notify_localized(
                    "warning",
                    &format!("Music processing needs review: {}", saved.task.title),
                    Some(LocalizedMessage::PostprocessReview {
                        title: saved.task.title,
                        code: error.code,
                    }),
                )?,
            Err(_) => (),
        }
        Ok(())
    }

    async fn perform_music_processing(
        self: &Arc<Self>,
        saved: &mut SavedTask,
        flag: Arc<AtomicBool>,
    ) -> Result<()> {
        if saved.context.is_none() {
            let task: DownloadTask = self
                .db
                .get("download_tasks", &saved.task.task_id)?
                .ok_or_else(|| failure("music_processing_changed"))?;
            let context = store::capture(self, &task, &saved.task.policy)?;
            saved.task.target_id = context.source.target_id.clone();
            saved.task.source = Some(context.source.clone());
            saved.context = Some(context);
            persist(self, saved)?;
        }
        self.music_processing_checkpoint(saved, &flag)?;
        if matches!(
            saved.task.phase,
            MusicProcessingPhase::Scan | MusicProcessingPhase::Recognition
        ) && saved.task.organization_plan_id.is_none()
        {
            saved.task.phase = MusicProcessingPhase::Scan;
            persist(self, saved)?;
            let path = saved
                .context
                .as_ref()
                .ok_or_else(|| failure("music_processing_changed"))?
                .source
                .path
                .clone();
            let job = self
                .scan_music_source_with_cancel(&path, flag.clone())
                .await?;
            saved.task.scan_job_id = Some(job.id.clone());
            persist(self, saved)?;
            self.wait_music_processing_child(&job.id, &flag).await?;
            self.music_processing_checkpoint(saved, &flag)?;
            let report: MusicScanReport = self
                .db
                .get("job_results", &job.id)?
                .ok_or_else(|| failure("music_processing_changed"))?;
            if self
                .music_library(1)?
                .last_scan
                .is_none_or(|current| current.revision != report.revision)
            {
                return Err(failure("music_processing_changed"));
            }
            let files = self.music_processing_scope(saved, &flag)?;
            let target = acquisition::target_for_task(self, &saved.task.task_id)?;
            let track_count = match files.as_slice() {
                [file] => image_cue(file).map_or(1, |cue| cue.tracks.len()),
                _ => files.len(),
            };
            if !target.tracks_complete
                || target.tracks.len() != track_count
                || target
                    .release
                    .track_count
                    .is_none_or(|total| total == 0 || total as usize != track_count)
            {
                return Err(failure("music_processing_identity"));
            }
            let ids = files.into_iter().map(|file| file.id).collect::<Vec<_>>();
            saved
                .context
                .as_mut()
                .ok_or_else(|| failure("music_processing_changed"))?
                .file_ids = ids.clone();
            saved.task.phase = MusicProcessingPhase::Recognition;
            persist(self, saved)?;
            let run = self
                .recognize_music_batch_for_target_with_cancel(
                    ids.clone(),
                    target.clone(),
                    flag.clone(),
                )
                .await?;
            saved.task.recognition_run_id = Some(run.id.clone());
            persist(self, saved)?;
            self.wait_music_processing_child(&run.id, &flag).await?;
            self.music_processing_checkpoint(saved, &flag)?;
            let run = self.music_batch_recognition(&run.id)?;
            if run.status != MusicBatchRecognitionStatus::Matched
                || run.files.len() != ids.len()
                || run.files.iter().any(|file| {
                    !matches!(
                        file.status,
                        MusicBatchFileStatus::Identified | MusicBatchFileStatus::Reused
                    ) || file.binding.as_ref().is_none_or(|binding| {
                        binding.candidate.release.id != target.release.id
                            || binding.candidate.album.id != target.album.id
                    })
                })
            {
                return Err(failure("music_processing_identity"));
            }
            self.music_processing_scope(saved, &flag)?;
            let plan = self
                .preview_music_organization(
                    ids,
                    &saved.task.policy.destination_root,
                    &saved.task.policy.template,
                    saved.task.policy.include_companions,
                )
                .await?;
            saved.task.organization_plan_id = Some(plan.id.clone());
            saved.task.phase = MusicProcessingPhase::Organization;
            persist(self, saved)?; // The entire immutable publication journal is linked before any write.
            if !plan.can_execute {
                return Err(failure("music_organization_collision"));
            }
        }
        if saved.task.phase == MusicProcessingPhase::Organization {
            self.music_processing_checkpoint(saved, &flag)?;
            self.music_processing_scope(saved, &flag)?;
            let id = saved
                .task
                .organization_plan_id
                .clone()
                .ok_or_else(|| failure("music_processing_changed"))?;
            let plan = self.music_organization_plan(&id)?;
            if plan.state != MusicOrganizationState::Completed {
                let job = self
                    .execute_music_organization_with_cancel(&id, true, flag.clone())
                    .await?;
                self.wait_music_processing_child(&job.id, &flag).await?;
            }
            self.music_processing_checkpoint(saved, &flag)?;
            saved.task.destination_ids = self.verify_music_processing_publications(saved, &flag)?;
            saved.task.phase = MusicProcessingPhase::Tags;
            persist(self, saved)?;
        }
        if saved.task.phase == MusicProcessingPhase::Tags {
            self.music_processing_checkpoint(saved, &flag)?;
            self.verify_music_processing_before_tagging(saved, &flag)?;
            let image = if let [destination] = saved.task.destination_ids.as_slice() {
                organization::trusted_destination(self, destination)?
                    .source
                    .cue_sheet
                    .is_some()
            } else {
                false
            };
            if !image && saved.task.policy.tag_policy != MusicTagPolicy::Skip {
                let chunks = saved
                    .task
                    .destination_ids
                    .chunks(20)
                    .map(|chunk| chunk.to_vec())
                    .collect::<Vec<_>>();
                for (index, chunk) in chunks.into_iter().enumerate() {
                    self.music_processing_checkpoint(saved, &flag)?;
                    let plan = if let Some(id) = saved.task.tagging_plan_ids.get(index) {
                        self.music_tagging_plan(id)?
                    } else {
                        let plan = self
                            .preview_music_tagging_with_cancel(
                                chunk,
                                saved.task.policy.tag_policy,
                                MusicTagPolicy::Skip,
                                crate::music::tagging::MusicTaggingCoverSource::Local,
                                None,
                                flag.clone(),
                            )
                            .await?;
                        saved.task.tagging_plan_ids.push(plan.id.clone());
                        persist(self, saved)?;
                        plan
                    };
                    if plan.state != MusicTaggingState::Completed {
                        self.music_processing_checkpoint(saved, &flag)?;
                        let job = self
                            .execute_music_tagging_with_cancel(
                                &plan.id,
                                &plan.revision,
                                true,
                                flag.clone(),
                            )
                            .await?;
                        self.wait_music_processing_child(&job.id, &flag).await?;
                    }
                }
            }
            self.verify_music_processing_publications(saved, &flag)?;
            if !image {
                self.scrape_processed_music_lyrics(saved, &flag).await?;
            }
            saved.task.phase = MusicProcessingPhase::Refresh;
            persist(self, saved)?;
        }
        if saved.task.phase == MusicProcessingPhase::Refresh {
            self.music_processing_checkpoint(saved, &flag)?;
            self.verify_music_processing_publications(saved, &flag)?;
            if saved.task.policy.refresh_media_servers {
                let servers = saved
                    .context
                    .as_ref()
                    .ok_or_else(|| failure("music_processing_changed"))?
                    .servers
                    .clone();
                for (id, _) in servers {
                    self.music_processing_checkpoint(saved, &flag)?;
                    tokio::select! {
                        result=self.refresh_server_library_on(&id)=>result?,
                        _=async {while !flag.load(Ordering::Relaxed) {tokio::time::sleep(Duration::from_millis(50)).await;}}=>return Err(failure("cancelled")),
                    }
                    self.music_processing_checkpoint(saved, &flag)?;
                }
            }
            self.music_processing_checkpoint(saved, &flag)?;
            let destinations = self.verify_music_processing_publications(saved, &flag)?;
            let _config = lock(&self.music_processing_config_gate)?;
            self.music_processing_checkpoint(saved, &flag)?;
            let _flags = lock(&self.cancellations)?;
            stopped(&flag)?;
            self.db.write_once(|tx| {
                let mut task: DownloadTask = tx
                    .get("download_tasks", &saved.task.task_id)?
                    .ok_or_else(|| failure("music_processing_changed"))?;
                if task.state != DownloadTaskState::Completed
                    || download_key(&task)?
                        != saved
                            .context
                            .as_ref()
                            .ok_or_else(|| failure("music_processing_changed"))?
                            .task_key
                {
                    return Err(failure("music_processing_changed"));
                }
                // Music receipts remain separate from the movie/TV library_item_ids.
                task.organized_at = Some(now());
                write_document(tx, "download_tasks", &task.id, &task)?;
                saved.task.destination_ids = destinations;
                saved.task.phase = MusicProcessingPhase::Complete;
                saved.task.state = MusicProcessingState::Completed;
                saved.task.revision = id();
                saved.task.updated_at = now();
                write_document(tx, TASKS, &saved.task.task_id, saved)
            })?;
        }
        Ok(())
    }
}
