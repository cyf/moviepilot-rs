use super::*;
use crate::{
    db::write_document,
    models::{DownloadTask, DownloadTaskState, Job, LocalizedMessage, Release, SubscriptionSource},
    music::{
        acquisition::{MusicResourceMatchStatus, MusicResourceRequest},
        recording_acquisition::MusicRecordingResourceSearch,
    },
    subscriptions::sources::{RssRun, SubscriptionListings},
};

/// Discovery can return a previously accepted listing again after restoration.
/// Skip held resources before reserving this run's single external attempt. A
/// torrent learned from metainfo may have a different public listing identity.
fn resource_is_held(engine: &Engine, release: &Release) -> Result<bool> {
    if engine.db.has_claim(&format!("download:{}", release.guid))? {
        return Ok(true);
    }
    let Some(hash) = release.info_hash.as_ref() else {
        return Ok(false);
    };
    let wanted = hash.to_ascii_lowercase();
    for task in engine.db.list::<DownloadTask>("download_tasks")? {
        if matches!(
            task.state,
            DownloadTaskState::Failed | DownloadTaskState::Retired
        ) {
            continue;
        }
        let matches = task
            .info_hash
            .as_deref()
            .is_some_and(|value| value.eq_ignore_ascii_case(&wanted))
            || task
                .torrent_hash
                .as_deref()
                .is_some_and(|value| value.eq_ignore_ascii_case(&wanted));
        if matches {
            return Ok(true);
        }
    }
    Ok(false)
}

impl Engine {
    fn update_running_recording_run(
        &self,
        id: &str,
        update: impl FnOnce(&mut MusicRecordingSubscriptionRun),
    ) -> Result<()> {
        self.db.write_once(|tx| {
            let mut run: MusicRecordingSubscriptionRun = tx.get(RUNS, id)?.ok_or_else(changed)?;
            let job: Job = tx.get("jobs", id)?.ok_or_else(changed)?;
            if run.state != MusicSubscriptionRunState::Running
                || job.id != run.id
                || job.kind != "music_recording_subscription"
                || job.state != "running"
            {
                return Err(changed());
            }
            update(&mut run);
            write_document(tx, RUNS, id, &run)
        })
    }
    fn reserve_recording_run(
        &self,
        sub: &MusicRecordingSubscription,
        trigger: MusicSubscriptionTrigger,
        inherited: Option<Arc<AtomicBool>>,
    ) -> Result<(Job, Arc<AtomicBool>, bool)> {
        let mut searches = lock(&self.music_recording_subscription_searches)?;
        if let Some((job_id, flag)) = searches.get(&sub.id) {
            let job = self.db.get("jobs", job_id)?.ok_or_else(changed)?;
            return Ok((job, flag.clone(), false));
        }
        if searches.len() >= 128 {
            return Err(AppError::new(
                "music_recording_subscription_limit",
                "The recording search queue is full. Wait for a run to finish.",
            ));
        }
        let job = Job {
            id: id(),
            kind: "music_recording_subscription".into(),
            title: sub.target.recording.title.clone(),
            state: "queued".into(),
            detail: String::new(),
            localized_detail: None,
            created_at: now(),
            subscription_search: None,
        };
        let run = MusicRecordingSubscriptionRun {
            id: job.id.clone(),
            subscription_id: sub.id.clone(),
            revision: sub.revision.clone(),
            activation: sub.activation.clone(),
            trigger,
            state: MusicSubscriptionRunState::Queued,
            subscription: sub.clone(),
            created_at: job.created_at.clone(),
            started_at: None,
            finished_at: None,
            search_id: None,
            considered: 0,
            baseline_listing_score: None,
            baseline_acceptance_fingerprint: None,
            submitted_task_ids: vec![],
            error_code: None,
        };
        let flag = inherited.unwrap_or_else(|| Arc::new(AtomicBool::new(false)));
        let mut cancellations = lock(&self.cancellations)?;
        self.db.write_once(|tx| {
            let latest: MusicRecordingSubscription =
                tx.get(SUBSCRIPTIONS, &sub.id)?.ok_or_else(changed)?;
            if !latest.config.enabled
                || latest.revision != sub.revision
                || latest.activation != sub.activation
            {
                return Err(changed());
            }
            write_document(tx, "jobs", &job.id, &job)?;
            write_document(tx, RUNS, &run.id, &run)
        })?;
        cancellations.insert(job.id.clone(), flag.clone());
        searches.insert(sub.id.clone(), (job.id.clone(), flag.clone()));
        self.emit(
            "music_recording_subscriptions",
            "Recording subscription queued",
        );
        Ok((job, flag, true))
    }
    fn begin_recording_run(
        &self,
        sub: &MusicRecordingSubscription,
        job: &Job,
        flag: &AtomicBool,
    ) -> Result<()> {
        let _cancellations = lock(&self.cancellations)?;
        cancelled(flag)?;
        self.db.write_once(|tx| {
            let mut latest: MusicRecordingSubscription =
                tx.get(SUBSCRIPTIONS, &sub.id)?.ok_or_else(changed)?;
            let mut run: MusicRecordingSubscriptionRun =
                tx.get(RUNS, &job.id)?.ok_or_else(changed)?;
            let durable: Job = tx.get("jobs", &job.id)?.ok_or_else(changed)?;
            if !latest.config.enabled
                || latest.revision != sub.revision
                || latest.activation != sub.activation
                || run.state != MusicSubscriptionRunState::Queued
                || durable.id != run.id
                || durable.kind != "music_recording_subscription"
                || durable.state != "queued"
            {
                return Err(changed());
            }
            run.started_at = Some(now());
            run.state = MusicSubscriptionRunState::Running;
            if matches!(
                run.trigger,
                MusicSubscriptionTrigger::Manual
                    | MusicSubscriptionTrigger::Scheduled
                    | MusicSubscriptionTrigger::Batch
            ) {
                latest.last_run = run.started_at.clone();
            }
            let mut running = job.clone();
            running.state = "running".into();
            write_document(tx, SUBSCRIPTIONS, &sub.id, &latest)?;
            write_document(tx, RUNS, &run.id, &run)?;
            write_document(tx, "jobs", &job.id, &running)
        })
    }
    fn finish_recording_run(
        &self,
        sub: &MusicRecordingSubscription,
        queued: Job,
        result: &Result<()>,
    ) -> Result<()> {
        let mut searches = lock(&self.music_recording_subscription_searches)?;
        let outcome = self.db.write_once(|tx| {
            let mut run: MusicRecordingSubscriptionRun =
                tx.get(RUNS, &queued.id)?.ok_or_else(changed)?;
            let mut job: Job = tx.get("jobs", &queued.id)?.ok_or_else(changed)?;
            if matches!(
                run.state,
                MusicSubscriptionRunState::Queued | MusicSubscriptionRunState::Running
            ) {
                if job.state != "queued" && job.state != "running" {
                    run.state = MusicSubscriptionRunState::Interrupted;
                    run.finished_at = Some(now());
                    run.error_code = Some("music_recording_subscription_interrupted".into());
                    write_document(tx, RUNS, &run.id, &run)?;
                    return Ok(());
                }
                run.state = match result {
                    Ok(()) => MusicSubscriptionRunState::Completed,
                    Err(error) if error.code == "cancelled" => {
                        MusicSubscriptionRunState::Cancelled
                    }
                    Err(_) => MusicSubscriptionRunState::Failed,
                };
                run.finished_at = Some(now());
                run.error_code = result.as_ref().err().map(|error| error.code.clone());
                write_document(tx, RUNS, &run.id, &run)?;
                job.state = match run.state {
                    MusicSubscriptionRunState::Completed => "completed",
                    MusicSubscriptionRunState::Cancelled => "cancelled",
                    _ => "failed",
                }
                .into();
                job.detail = result
                    .as_ref()
                    .err()
                    .map(|error| error.message.clone())
                    .unwrap_or_else(|| {
                        "Recording subscription run finished. Accepted downloads are separate from verified local files.".into()
                    });
                job.localized_detail = Some(match result {
                    Ok(()) => LocalizedMessage::Completed,
                    Err(error) => LocalizedMessage::Error {
                        code: error.code.clone(),
                        message: error.message.clone(),
                    },
                });
                write_document(tx, "jobs", &job.id, &job)?;
                if let Some(mut latest) =
                    tx.get::<MusicRecordingSubscription>(SUBSCRIPTIONS, &sub.id)?
                {
                    if latest.revision == sub.revision && latest.activation == sub.activation {
                        latest.last_error = run.error_code.clone();
                        write_document(tx, SUBSCRIPTIONS, &sub.id, &latest)?;
                    }
                }
            }
            Ok(())
        });
        if searches
            .get(&sub.id)
            .is_some_and(|(id, _)| id == &queued.id)
        {
            searches.remove(&sub.id);
            lock(&self.cancellations)?.remove(&queued.id);
        }
        self.emit(
            "music_recording_subscriptions",
            "Recording subscription run finished",
        );
        self.emit("jobs", "Recording subscription run finished");
        outcome
    }
    pub fn start_music_recording_subscription_search(
        self: &Arc<Self>,
        subscription_id: &str,
    ) -> Result<Job> {
        let sub: MusicRecordingSubscription = self
            .db
            .get(SUBSCRIPTIONS, subscription_id)?
            .ok_or_else(changed)?;
        if !sub.config.enabled || sub.config.source == SubscriptionSource::Rss {
            return Err(AppError::new(
                "music_recording_subscription_search_disabled",
                "Enable recording search mode before searching this subscription.",
            ));
        }
        store::validate(&sub.config)?;
        let (job, flag, created) =
            self.reserve_recording_run(&sub, MusicSubscriptionTrigger::Manual, None)?;
        if created {
            let engine = self.clone();
            let queued = job.clone();
            tokio::spawn(async move {
                let result=async {
                    let _permit=tokio::select! {biased;
                        _=crate::subscriptions::progress::cancellation(&flag)=>return cancelled(&flag),
                        permit=engine.automation_gate.acquire()=>permit.map_err(|_|AppError::new("internal","Automation is unavailable."))?,
                    };
                    engine.execute_recording_run(&sub,&queued,flag.clone(),None).await
                }.await;
                if let Err(error) = engine.finish_recording_run(&sub, queued, &result) {
                    tracing::error!(code=%error.code,"Could not finish recording subscription run");
                }
                if let Err(error) = engine.reconcile_music_recording_subscription_completions() {
                    tracing::warn!(code=%error.code,"Recording completion deferred");
                }
            });
        }
        Ok(job)
    }
    async fn execute_recording_run(
        &self,
        sub: &MusicRecordingSubscription,
        job: &Job,
        flag: Arc<AtomicBool>,
        listings: Option<SubscriptionListings<'_>>,
    ) -> Result<()> {
        self.begin_recording_run(sub, job, &flag)?;
        store::validate(&sub.config)?;
        let progress = self.recording_progress_for(sub)?;
        if !matches!(
            progress.state,
            MusicRecordingSubscriptionState::Searching | MusicRecordingSubscriptionState::Upgrading
        ) {
            return Ok(());
        }
        let highest = accepted_for(self, sub, false)?;
        let baseline = acceptance_fingerprint(highest.as_ref())?;
        self.update_running_recording_run(&job.id, |run| {
            run.baseline_listing_score = highest.as_ref().map(|a| a.listing_score);
            run.baseline_acceptance_fingerprint = baseline;
        })?;
        let query = (!sub.config.query.is_empty()).then_some(sub.config.query.as_str());
        let rss = listings.as_ref().and_then(|listings| listings.rss);
        let search = tokio::select! {biased;
            _=crate::subscriptions::progress::cancellation(&flag)=>return cancelled(&flag),
            result=self.search_recording_resources_scoped(&sub.target.id,query,sub.config.audio_policy.clone(),listings.is_none().then_some(&sub.config.source_policy),listings)=>result?,
        };
        self.process_recording_search(sub, job, &flag, search, rss)
            .await
    }
    async fn process_recording_search(
        &self,
        sub: &MusicRecordingSubscription,
        job: &Job,
        flag: &Arc<AtomicBool>,
        search: MusicRecordingResourceSearch,
        rss: Option<RssRun<'_>>,
    ) -> Result<()> {
        self.update_running_recording_run(&job.id, |run| {
            run.search_id = Some(search.id.clone());
            run.considered = search.candidates.len() as u32;
        })?;
        let matcher = crate::filters::TextMatcher::new(
            sub.config.text_match_mode,
            &sub.config.required,
            &sub.config.excluded,
        )?;
        let mut candidates = search.candidates;
        let highest = accepted_for(self, sub, false)?;
        candidates.sort_by(|a, b| {
            b.audio
                .quality_score
                .cmp(&a.audio.quality_score)
                .then_with(|| b.release.seeders.cmp(&a.release.seeders))
                .then_with(|| a.release.guid.cmp(&b.release.guid))
        });
        for candidate in candidates {
            cancelled(flag)?;
            if candidate.matching.status != MusicResourceMatchStatus::Matched
                || !candidate.policy_evaluation.accepted
                || !candidate.audio.conflicts.is_empty()
                || candidate.release.seeders < sub.config.min_seeders
                || !matcher.matches(&candidate.release)?
            {
                continue;
            }
            if sub.config.allow_upgrades
                && highest
                    .as_ref()
                    .is_some_and(|best| candidate.audio.quality_score <= best.listing_score)
            {
                continue;
            }
            if resource_is_held(self, &candidate.release)? {
                continue;
            }
            let guard = SubmissionGuard {
                subscription_id: sub.id.clone(),
                revision: sub.revision.clone(),
                activation: sub.activation.clone(),
                run_id: job.id.clone(),
                cancelled: flag.clone(),
            };
            guard.check(self)?;
            let cached_origin = lock(&self.releases)?
                .get(&candidate.release.guid)
                .and_then(|cached| cached.origin.clone());
            let effective = self.release_downloader_selection(
                sub.config.downloader_id.as_deref(),
                rss.and_then(|rss| rss.site).or(cached_origin.as_ref()),
            )?;
            let destination = self.download_destination(
                &candidate.release.guid,
                effective.as_deref(),
                sub.config.download_directory.as_deref(),
            )?;
            return self
                .submit_recording_subscription_resource(
                    MusicResourceRequest {
                        target_id: sub.target.id.clone(),
                        release_id: candidate.release.guid,
                        directory: sub.config.download_directory.clone(),
                        downloader_id: effective,
                        expected_destination: destination.fingerprint,
                        expected_search: search.id,
                        allow_candidate: false,
                    },
                    guard,
                )
                .await
                .map(|_| ());
        }
        Ok(())
    }
    pub async fn run_music_recording_subscriptions(&self, force: bool) -> Result<()> {
        let permit = self
            .automation_gate
            .try_acquire()
            .map_err(|_| AppError::new("busy", "Automation is running."))?;
        let default = self.settings()?.subscription_search_interval_hours;
        for sub in self.music_recording_subscriptions()? {
            if !sub.config.enabled
                || sub.config.source == SubscriptionSource::Rss
                || !force && !store::due(&sub, default, chrono::Utc::now())
            {
                continue;
            }
            let trigger = if force {
                MusicSubscriptionTrigger::Batch
            } else {
                MusicSubscriptionTrigger::Scheduled
            };
            let (job, flag, created) = match self.reserve_recording_run(&sub, trigger, None) {
                Ok(result) => result,
                Err(error) if error.code == "music_recording_subscription_changed" => continue,
                Err(error) => return Err(error),
            };
            if !created {
                continue;
            }
            let result = self.execute_recording_run(&sub, &job, flag, None).await;
            self.finish_recording_run(&sub, job, &result)?;
            if let Err(error) = result {
                tracing::warn!(code=%error.code,subscription=%sub.id,"Recording subscription search failed");
            }
        }
        drop(permit);
        self.reconcile_music_recording_subscription_completions()?;
        Ok(())
    }
    pub(crate) async fn refresh_music_recording_subscriptions(
        &self,
        subscriptions: Vec<MusicRecordingSubscription>,
        listings: &crate::subscriptions::sources::SiteListings,
        flag: &Arc<AtomicBool>,
    ) -> Result<()> {
        let mut last_error = None;
        for sub in subscriptions {
            cancelled(flag)?;
            let releases = listings.candidates(&sub.config.source_policy);
            if releases.is_empty() {
                continue;
            }
            let (job, child_flag, created) = match self.reserve_recording_run(
                &sub,
                MusicSubscriptionTrigger::Refresh,
                Some(flag.clone()),
            ) {
                Ok(result) => result,
                Err(error) if error.code == "music_recording_subscription_changed" => continue,
                Err(error) => return Err(error),
            };
            if !created {
                continue;
            }
            let result = Box::pin(self.execute_recording_run(
                &sub,
                &job,
                child_flag,
                Some(SubscriptionListings {
                    releases,
                    rss: None,
                }),
            ))
            .await;
            self.finish_recording_run(&sub, job, &result)?;
            if let Err(error) = result {
                tracing::warn!(code=%error.code, "Subscription refresh could not process a music title");
                last_error = Some(error);
            }
        }
        last_error.map_or(Ok(()), Err)
    }

    pub(crate) async fn process_music_recording_subscription_feed(
        &self,
        releases: Vec<Release>,
        rss: RssRun<'_>,
        flag: Arc<AtomicBool>,
    ) -> Result<()> {
        for sub in self.music_recording_subscriptions()? {
            cancelled(&flag)?;
            if !sub.config.enabled
                || sub.config.source == SubscriptionSource::Search
                || sub
                    .config
                    .source_policy
                    .rss_feed_ids
                    .as_ref()
                    .is_some_and(|ids| !ids.iter().any(|id| id == &rss.feed.id))
            {
                continue;
            }
            let (job, child_flag, created) = match self.reserve_recording_run(
                &sub,
                MusicSubscriptionTrigger::Rss,
                Some(flag.clone()),
            ) {
                Ok(result) => result,
                Err(error) if error.code == "music_recording_subscription_changed" => continue,
                Err(error) => return Err(error),
            };
            if !created {
                continue;
            }
            let result = Box::pin(self.execute_recording_run(
                &sub,
                &job,
                child_flag,
                Some(SubscriptionListings {
                    releases: releases.clone(),
                    rss: Some(rss),
                }),
            ))
            .await;
            self.finish_recording_run(&sub, job, &result)?;
            if let Err(error) = result {
                if matches!(
                    error.code.as_str(),
                    "database" | "invalid_data" | "cancelled"
                ) {
                    return Err(error);
                }
                tracing::warn!(code=%error.code,subscription=%sub.id,"Recording RSS subscription failed; continuing other subscriptions");
            }
        }
        Ok(())
    }
}
