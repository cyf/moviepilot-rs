use super::*;
use crate::{
    db::write_document,
    models::{Job, LocalizedMessage, Release, SubscriptionSource},
    music::acquisition::{MusicResourceMatchStatus, MusicResourceRequest, MusicResourceSearch},
    service::id,
    subscriptions::sources::{RssRun, SubscriptionListings},
};

impl Engine {
    fn update_running_music_run(
        &self,
        id: &str,
        update: impl FnOnce(&mut MusicSubscriptionRun),
    ) -> Result<()> {
        self.db.write_once(|tx| {
            let mut run: MusicSubscriptionRun = tx.get(RUNS, id)?.ok_or_else(changed)?;
            let job: Job = tx.get("jobs", id)?.ok_or_else(changed)?;
            if run.state != MusicSubscriptionRunState::Running
                || job.id != run.id
                || job.kind != "music_subscription"
                || job.state != "running"
            {
                return Err(changed());
            }
            update(&mut run);
            write_document(tx, RUNS, id, &run)
        })
    }
    fn reserve_music_run(
        &self,
        sub: &MusicSubscription,
        trigger: MusicSubscriptionTrigger,
        inherited_flag: Option<Arc<AtomicBool>>,
    ) -> Result<(Job, Arc<AtomicBool>, bool)> {
        let mut searches = lock(&self.music_subscription_searches)?;
        if let Some((job_id, flag)) = searches.get(&sub.id) {
            let job = self.db.get("jobs", job_id)?.ok_or_else(changed)?;
            return Ok((job, flag.clone(), false));
        }
        if searches.len() >= 128 {
            return Err(AppError::new(
                "music_subscription_limit",
                "The album search queue is full. Wait for a run to finish.",
            ));
        }
        let latest: MusicSubscription = self.db.get(SUBSCRIPTIONS, &sub.id)?.ok_or_else(changed)?;
        if !latest.config.enabled || latest.revision != sub.revision {
            return Err(changed());
        }
        let job = Job {
            id: id(),
            kind: "music_subscription".into(),
            title: sub.target.album.title.clone(),
            state: "queued".into(),
            detail: String::new(),
            localized_detail: None,
            created_at: now(),
            subscription_search: None,
        };
        let run = MusicSubscriptionRun {
            id: job.id.clone(),
            subscription_id: sub.id.clone(),
            revision: sub.revision.clone(),
            trigger,
            state: MusicSubscriptionRunState::Queued,
            subscription: sub.clone(),
            created_at: job.created_at.clone(),
            started_at: None,
            finished_at: None,
            search_id: None,
            considered: 0,
            baseline_fingerprint: None,
            baseline_highest_score: None,
            upgrade: false,
            submitted_task_ids: vec![],
            error_code: None,
        };
        let flag = inherited_flag.unwrap_or_else(|| Arc::new(AtomicBool::new(false)));
        let mut cancellations = lock(&self.cancellations)?;
        self.db.write_once(|tx| {
            write_document(tx, "jobs", &job.id, &job)?;
            write_document(tx, RUNS, &run.id, &run)
        })?;
        cancellations.insert(job.id.clone(), flag.clone());
        searches.insert(sub.id.clone(), (job.id.clone(), flag.clone()));
        self.emit("music_subscriptions", "Album subscription queued");
        Ok((job, flag, true))
    }

    fn begin_music_run(&self, sub: &MusicSubscription, job: &Job, flag: &AtomicBool) -> Result<()> {
        let _cancellations = lock(&self.cancellations)?;
        cancelled(flag)?;
        self.db.write_once(|tx| {
            let mut latest: MusicSubscription =
                tx.get(SUBSCRIPTIONS, &sub.id)?.ok_or_else(changed)?;
            let mut run: MusicSubscriptionRun = tx.get(RUNS, &job.id)?.ok_or_else(changed)?;
            let durable: Job = tx.get("jobs", &job.id)?.ok_or_else(changed)?;
            if !latest.config.enabled
                || latest.revision != sub.revision
                || run.state != MusicSubscriptionRunState::Queued
                || durable.id != run.id
                || durable.kind != "music_subscription"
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

    fn finish_music_run(
        &self,
        sub: &MusicSubscription,
        queued: Job,
        result: &Result<()>,
    ) -> Result<()> {
        let mut searches = lock(&self.music_subscription_searches)?;
        let outcome = self.db.write_once(|tx| {
            let mut run: MusicSubscriptionRun =
                tx.get(RUNS, &queued.id)?.ok_or_else(changed)?;
            let durable: Job = tx.get("jobs", &queued.id)?.ok_or_else(changed)?;
            // Recovery is a terminal decision; an old worker cannot overwrite it.
            if matches!(
                run.state,
                MusicSubscriptionRunState::Queued | MusicSubscriptionRunState::Running
            ) {
                if durable.state != "queued" && durable.state != "running" {
                    run.state = MusicSubscriptionRunState::Interrupted;
                    run.finished_at = Some(now());
                    run.error_code = Some("music_subscription_interrupted".into());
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
                let mut job = durable;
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
                        "Album subscription run finished; downloader acceptance is separate from local coverage.".into()
                    });
                job.localized_detail = Some(match result {
                    Ok(()) => LocalizedMessage::Completed,
                    Err(error) => LocalizedMessage::Error {
                        code: error.code.clone(),
                        message: error.message.clone(),
                    },
                });
                write_document(tx, "jobs", &job.id, &job)?;
                if let Some(mut latest) = tx.get::<MusicSubscription>(SUBSCRIPTIONS, &sub.id)? {
                    if latest.revision == sub.revision {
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
        self.emit("music_subscriptions", "Album subscription run finished");
        self.emit("jobs", "Album subscription run finished");
        outcome
    }

    pub fn start_music_subscription_search(self: &Arc<Self>, subscription_id: &str) -> Result<Job> {
        let sub: MusicSubscription = self
            .db
            .get(SUBSCRIPTIONS, subscription_id)?
            .ok_or_else(changed)?;
        if !sub.config.enabled || sub.config.source == SubscriptionSource::Rss {
            return Err(AppError::new(
                "music_subscription_search_disabled",
                "Enable album search mode before searching this subscription.",
            ));
        }
        store::validate(&sub.config)?;
        let (job, flag, created) =
            self.reserve_music_run(&sub, MusicSubscriptionTrigger::Manual, None)?;
        if created {
            let engine = self.clone();
            let queued = job.clone();
            tokio::spawn(async move {
                let result=async {
                    let _permit=tokio::select! {biased;
                        _=crate::subscriptions::progress::cancellation(&flag)=>return cancelled(&flag),
                        permit=engine.automation_gate.acquire()=>permit.map_err(|_|AppError::new("internal","Automation is unavailable."))?,
                    };
                    engine.execute_music_run(&sub,&queued,flag.clone(),None).await
                }.await;
                if let Err(error) = engine.finish_music_run(&sub, queued, &result) {
                    tracing::error!(code=%error.code,"Could not finish album subscription run");
                }
            });
        }
        Ok(job)
    }

    async fn execute_music_run(
        &self,
        sub: &MusicSubscription,
        job: &Job,
        flag: Arc<AtomicBool>,
        listings: Option<SubscriptionListings<'_>>,
    ) -> Result<()> {
        self.begin_music_run(sub, job, &flag)?;
        store::validate(&sub.config)?;
        let progress = verify_blocking(|| self.music_progress_for(sub, &flag))?;
        if let Some(code) = &progress.error_code {
            return Err(AppError::new(code, "Review media server synchronization and verified local audio before searching this album."));
        }
        if !matches!(
            progress.state,
            MusicSubscriptionState::Searching | MusicSubscriptionState::Upgrading
        ) {
            return Ok(());
        }
        let baseline = evidence_fingerprint(&progress)?;
        self.update_running_music_run(&job.id, |run| {
            run.baseline_fingerprint = Some(baseline);
            run.baseline_highest_score = progress
                .quality
                .as_ref()
                .and_then(|quality| quality.highest_score);
            run.upgrade = progress
                .coverage
                .as_ref()
                .is_some_and(|coverage| coverage.complete);
        })?;
        let query = (!sub.config.query.is_empty()).then_some(sub.config.query.as_str());
        let rss = listings.as_ref().and_then(|listings| listings.rss);
        let search = tokio::select! {biased;
            _=crate::subscriptions::progress::cancellation(&flag)=>return cancelled(&flag),
            result=async {
                match listings {
                    Some(listings)=>self.snapshot_music_subscription_listings(&sub.target.id,query,sub.config.audio_policy.clone(),listings).await,
                    None=>self.search_music_subscription_resources(&sub.target.id,query,sub.config.audio_policy.clone(),&sub.config.source_policy).await,
                }
            }=>result?,
        };
        self.process_music_search(sub, job, &flag, &progress, search, rss)
            .await
    }

    async fn process_music_search(
        &self,
        sub: &MusicSubscription,
        job: &Job,
        flag: &Arc<AtomicBool>,
        progress: &MusicSubscriptionProgress,
        search: MusicResourceSearch,
        rss: Option<RssRun<'_>>,
    ) -> Result<()> {
        self.update_running_music_run(&job.id, |run| {
            run.search_id = Some(search.id.clone());
            run.considered = search.candidates.len() as u32;
        })?;
        let matcher = crate::filters::TextMatcher::new(
            sub.config.text_match_mode,
            &sub.config.required,
            &sub.config.excluded,
        )?;
        let quality = progress.quality.as_ref().ok_or_else(changed)?;
        let complete = progress
            .coverage
            .as_ref()
            .is_some_and(|coverage| coverage.complete);
        let mut candidates = search.candidates;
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
            if complete
                && quality
                    .highest_score
                    .is_none_or(|current| candidate.audio.quality_score <= current)
            {
                continue;
            }
            if !complete
                && quality
                    .highest_score
                    .is_some_and(|current| candidate.audio.quality_score < current)
            {
                continue;
            }
            let guard = SubmissionGuard {
                subscription_id: sub.id.clone(),
                revision: sub.revision.clone(),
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
                .submit_music_subscription_resource(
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

    pub async fn run_music_subscriptions(&self, force: bool) -> Result<()> {
        let _permit = self
            .automation_gate
            .try_acquire()
            .map_err(|_| AppError::new("busy", "Automation is running."))?;
        let default = self.settings()?.subscription_search_interval_hours;
        for sub in self.music_subscriptions()? {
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
            let (job, flag, created) = match self.reserve_music_run(&sub, trigger, None) {
                Ok(result) => result,
                Err(error) if error.code == "music_subscription_changed" => continue,
                Err(error) => return Err(error),
            };
            if !created {
                continue;
            }
            let result = self.execute_music_run(&sub, &job, flag, None).await;
            self.finish_music_run(&sub, job, &result)?;
            if let Err(error) = result {
                tracing::warn!(code=%error.code,subscription=%sub.id,"Album subscription search failed");
            }
        }
        Ok(())
    }

    pub(crate) async fn refresh_music_subscriptions(
        &self,
        subscriptions: Vec<MusicSubscription>,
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
            let (job, child_flag, created) = match self.reserve_music_run(
                &sub,
                MusicSubscriptionTrigger::Refresh,
                Some(flag.clone()),
            ) {
                Ok(result) => result,
                Err(error) if error.code == "music_subscription_changed" => continue,
                Err(error) => return Err(error),
            };
            if !created {
                continue;
            }
            let result = Box::pin(self.execute_music_run(
                &sub,
                &job,
                child_flag,
                Some(SubscriptionListings {
                    releases,
                    rss: None,
                }),
            ))
            .await;
            self.finish_music_run(&sub, job, &result)?;
            if let Err(error) = result {
                tracing::warn!(code=%error.code, "Subscription refresh could not process a music title");
                last_error = Some(error);
            }
        }
        last_error.map_or(Ok(()), Err)
    }

    pub(crate) async fn process_music_subscription_feed(
        &self,
        releases: Vec<Release>,
        rss: RssRun<'_>,
        flag: Arc<AtomicBool>,
    ) -> Result<()> {
        for sub in self.music_subscriptions()? {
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
            let (job, child_flag, created) = match self.reserve_music_run(
                &sub,
                MusicSubscriptionTrigger::Rss,
                Some(flag.clone()),
            ) {
                Ok(result) => result,
                Err(error) if error.code == "music_subscription_changed" => continue,
                Err(error) => return Err(error),
            };
            if !created {
                continue;
            }
            let result = self
                .execute_music_run(
                    &sub,
                    &job,
                    child_flag,
                    Some(SubscriptionListings {
                        releases: releases.clone(),
                        rss: Some(rss),
                    }),
                )
                .await;
            self.finish_music_run(&sub, job, &result)?;
            if let Err(error) = result {
                if matches!(
                    error.code.as_str(),
                    "database" | "invalid_data" | "cancelled"
                ) {
                    return Err(error);
                }
                tracing::warn!(code=%error.code,subscription=%sub.id,"Album RSS subscription failed; continuing other subscribers");
            }
        }
        Ok(())
    }
}
