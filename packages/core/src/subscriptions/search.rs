//! Search reservations are keyed by subscription identity, shared by manual and batch runs.
//!
//! Each request also records a durable batch. Counts are projected from the linked jobs:
//! a failure wins, then cancellation, then a skip, otherwise the batch is completed.
//! `resume_cursor` is the next unfinished title. Restart keeps that batch open and
//! continues from the cursor, leaving finished titles unchanged.
use crate::{
    automation,
    db::{write_document, Database},
    models::*,
    service::{id, lock, now},
    AppError, Engine, Result,
};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

const BATCHES: &str = "subscription_search_batches";

fn search_cancelled() -> AppError {
    AppError::new(
        "cancelled",
        "Subscription search cancelled. Accepted downloads are preserved.",
    )
}

fn cancelled(flag: &AtomicBool) -> Result<()> {
    if flag.load(Ordering::Relaxed) {
        Err(search_cancelled())
    } else {
        Ok(())
    }
}
fn searchable(sub: &Subscription) -> Result<()> {
    if !sub.enabled || sub.source == SubscriptionSource::Rss {
        return Err(AppError::new(
            "subscription_search_disabled",
            "Enable scheduled search for this subscription before searching.",
        ));
    }
    Ok(())
}

enum SearchEnd {
    Finished(Result<()>),
    Skipped,
    Deferred {
        pending_site_ids: Vec<String>,
        retry_at: String,
    },
}

pub(crate) struct ArmedSearchTitle {
    subscription: Option<Subscription>,
    job: Job,
    flag: Arc<AtomicBool>,
}

pub(crate) struct ArmedSearchBatch {
    jobs: Vec<ArmedSearchTitle>,
}

fn new_batch(source: SubscriptionSearchTrigger) -> SubscriptionSearchBatch {
    let created_at = now();
    SubscriptionSearchBatch {
        id: id(),
        source,
        state: "queued".into(),
        total_count: 0,
        finished_count: 0,
        failed_count: 0,
        cancelled_count: 0,
        skipped_count: 0,
        processed_count: 0,
        cancel_requested: false,
        can_cancel: false,
        created_at: created_at.clone(),
        updated_at: created_at,
        started_at: None,
        finished_at: None,
        last_error: None,
        resume_cursor: None,
    }
}

fn active_batch(state: &str) -> bool {
    matches!(state, "queued" | "running" | "cancelling")
}

impl Database {
    pub(super) fn record_subscription_search_sources(
        &self,
        job_id: &str,
        summaries: Vec<SearchSourceSummary>,
    ) -> Result<()> {
        self.write_once(|tx| {
            let Some(mut job) = tx.get::<Job>("jobs", job_id)? else {
                return Ok(());
            };
            let Some(context) = job.subscription_search.as_mut() else {
                return Ok(());
            };
            if job.state != "running" {
                return Ok(());
            }
            let mut sources: std::collections::BTreeMap<_, _> =
                std::mem::take(&mut context.sources)
                    .into_iter()
                    .map(|summary| (summary.site_id.clone(), summary))
                    .collect();
            sources.extend(
                summaries
                    .into_iter()
                    .map(|summary| (summary.site_id.clone(), summary)),
            );
            context.sources = sources.into_values().collect();
            context
                .sources
                .sort_unstable_by(|a, b| (&a.name, &a.site_id).cmp(&(&b.name, &b.site_id)));
            write_document(tx, "jobs", job_id, &job)
        })
    }

    fn begin_subscription_search(&self, sub: &Subscription, job: &mut Job) -> Result<()> {
        self.write_once(|tx| {
            let mut latest: Subscription = tx.get("subscriptions", &sub.id)?.ok_or_else(|| {
                AppError::new(
                    "subscription_changed",
                    "The subscription was removed. Refresh and try again.",
                )
            })?;
            let search = job.subscription_search.as_mut().ok_or_else(|| {
                AppError::new(
                    "subscription_search",
                    "The search job is missing its subscription.",
                )
            })?;
            if latest.revision != sub.revision || search.revision != latest.revision {
                return Err(AppError::new(
                    "subscription_changed",
                    "The subscription changed while this search was queued. Start a new search.",
                ));
            }
            searchable(&latest)?;
            let started = now();
            if search.started_at.is_none() && search.pending_site_ids.is_none() {
                latest.last_run = Some(started.clone());
            }
            job.state = "running".into();
            search.started_at.get_or_insert(started);
            write_document(tx, "subscriptions", &sub.id, &latest)?;
            write_document(tx, "jobs", &job.id, job)?;
            Ok(())
        })
    }

    fn put_subscription_search(&self, job: &Job, batch: &SubscriptionSearchBatch) -> Result<()> {
        self.write_once(|tx| {
            write_document(tx, "jobs", &job.id, job)?;
            write_document(tx, BATCHES, &batch.id, batch)?;
            Ok(())
        })
    }

    fn jobs_for_search_batch(&self, batch_id: &str) -> Result<Vec<Job>> {
        Ok(self
            .list::<Job>("jobs")?
            .into_iter()
            .filter(|job| {
                job.subscription_search
                    .as_ref()
                    .and_then(|search| search.batch_id.as_deref())
                    == Some(batch_id)
            })
            .collect())
    }

    /// Recompute one batch from its jobs. Interrupted searches count as failures.
    pub(crate) fn refresh_subscription_search_batch(&self, batch_id: &str) -> Result<()> {
        self.write_once(|tx| {
            let Some(mut batch) = tx.get::<SubscriptionSearchBatch>(BATCHES, batch_id)? else {
                return Ok(());
            };
            let jobs = tx.list::<Job>("jobs")?;
            let mut finished = 0_u32;
            let mut failed = 0_u32;
            let mut cancelled = 0_u32;
            let mut skipped = 0_u32;
            let mut running = 0_u32;
            let mut started_at = batch.started_at.clone();
            let mut last_error: Option<String> = None;
            let mut error_at = String::new();
            let mut unfinished = Vec::new();
            for job in jobs {
                let context = job.subscription_search.as_ref();
                if context.and_then(|search| search.batch_id.as_deref()) != Some(batch_id) {
                    continue;
                }
                match job.state.as_str() {
                    "completed" => finished += 1,
                    "failed" | "interrupted" => failed += 1,
                    "cancelled" => cancelled += 1,
                    "skipped" => skipped += 1,
                    "running" => running += 1,
                    _ => {}
                }
                if matches!(job.state.as_str(), "queued" | "running") {
                    if let Some(search) = context {
                        unfinished.push((
                            search.position,
                            job.id.clone(),
                            search.subscription_id.clone(),
                        ));
                    }
                }
                if let Some(at) = context.and_then(|search| search.started_at.clone()) {
                    if started_at.as_ref().is_none_or(|current| at < *current) {
                        started_at = Some(at);
                    }
                }
                if matches!(job.state.as_str(), "failed" | "interrupted" | "cancelled") {
                    if let Some(code) = context.and_then(|search| search.error_code.clone()) {
                        let at = context
                            .and_then(|search| search.finished_at.clone())
                            .unwrap_or_default();
                        if last_error.is_none() || at >= error_at {
                            last_error = Some(code);
                            error_at = at;
                        }
                    }
                }
            }
            let processed = finished + failed + cancelled + skipped;
            let updated_at = now();
            if processed >= batch.total_count {
                batch.state = if failed > 0 {
                    "failed"
                } else if cancelled > 0 || batch.cancel_requested {
                    "cancelled"
                } else if skipped > 0 {
                    "skipped"
                } else {
                    "completed"
                }
                .into();
                batch.finished_at = Some(updated_at.clone());
                batch.can_cancel = false;
            } else if batch.cancel_requested {
                batch.state = "cancelling".into();
                batch.finished_at = None;
                batch.can_cancel = false;
            } else if running > 0 {
                batch.state = "running".into();
                batch.finished_at = None;
                batch.can_cancel = true;
            } else {
                batch.state = "queued".into();
                batch.finished_at = None;
                batch.can_cancel = true;
            }
            batch.finished_count = finished;
            batch.failed_count = failed;
            batch.cancelled_count = cancelled;
            batch.skipped_count = skipped;
            batch.processed_count = processed;
            batch.started_at = started_at;
            batch.last_error = if failed > 0 || cancelled > 0 {
                last_error
            } else {
                None
            };
            unfinished.sort();
            batch.resume_cursor = if processed >= batch.total_count {
                None
            } else {
                unfinished
                    .first()
                    .map(|(_, _, subscription_id)| subscription_id.clone())
            };
            batch.updated_at = updated_at;
            write_document(tx, BATCHES, batch_id, &batch)?;
            Ok(())
        })
    }

    pub(crate) fn close_interrupted_subscription_search_batches(&self) -> Result<()> {
        for batch in self.list::<SubscriptionSearchBatch>(BATCHES)? {
            if active_batch(&batch.state) {
                self.refresh_subscription_search_batch(&batch.id)?;
            }
        }
        Ok(())
    }

    /// Open batches that were not asked to stop keep their unfinished titles.
    pub(crate) fn resumable_subscription_search_batch_ids(
        &self,
    ) -> Result<std::collections::HashSet<String>> {
        let mut ids = std::collections::HashSet::new();
        for batch in self.list::<SubscriptionSearchBatch>(BATCHES)? {
            if active_batch(&batch.state) && !batch.cancel_requested {
                ids.insert(batch.id);
            }
        }
        Ok(ids)
    }
}

impl Engine {
    fn reserve_subscription_search(
        &self,
        sub: &Subscription,
        trigger: SubscriptionSearchTrigger,
        batch: Option<&mut SubscriptionSearchBatch>,
    ) -> Result<(Job, Arc<AtomicBool>, bool)> {
        let mut searches = lock(&self.subscription_searches)?;
        if let Some((job_id, flag)) = searches.get(&sub.id) {
            let job = self
                .db
                .get("jobs", job_id)?
                .ok_or_else(|| AppError::new("internal", "Search reservation has no job."))?;
            return Ok((job, flag.clone(), false));
        }
        if searches.len() >= 128 {
            return Err(AppError::new(
                "subscription_search_limit",
                "The search queue is full. Wait for a search to finish.",
            ));
        }
        let batch = batch.ok_or_else(|| {
            AppError::new("internal", "A new subscription search requires a batch.")
        })?;
        let position = batch.total_count;
        batch.total_count += 1;
        batch.updated_at = now();
        batch.state = "queued".into();
        batch.can_cancel = !batch.cancel_requested;
        if batch.resume_cursor.is_none() {
            batch.resume_cursor = Some(sub.id.clone());
        }
        let job = Job {
            id: id(),
            kind: "subscription".into(),
            title: sub.media.title.clone(),
            state: "queued".into(),
            detail: String::new(),
            localized_detail: None,
            created_at: now(),
            subscription_search: Some(SubscriptionSearch {
                subscription_id: sub.id.clone(),
                revision: sub.revision.clone(),
                trigger,
                started_at: None,
                finished_at: None,
                error_code: None,
                batch_id: Some(batch.id.clone()),
                position,
                pending_site_ids: None,
                deferred_until: None,
                sources: Vec::new(),
            }),
        };
        let flag = Arc::new(AtomicBool::new(false));
        // Hold the cancellation map until persistence and the identity reservation agree.
        let mut cancellations = lock(&self.cancellations)?;
        self.db.put_subscription_search(&job, batch)?;
        cancellations.insert(job.id.clone(), flag.clone());
        searches.insert(sub.id.clone(), (job.id.clone(), flag.clone()));
        self.emit("jobs", "Subscription search queued");
        Ok((job, flag, true))
    }

    fn persist_empty_search_batch(&self, source: SubscriptionSearchTrigger) -> Result<()> {
        let finished_at = now();
        let mut batch = new_batch(source);
        batch.state = "completed".into();
        batch.finished_at = Some(finished_at.clone());
        batch.updated_at = finished_at;
        self.db.put(BATCHES, &batch.id, &batch)?;
        self.emit("jobs", "Subscription search batch completed");
        Ok(())
    }

    pub fn subscription_search_batches(&self, limit: u32) -> Result<Vec<SubscriptionSearchBatch>> {
        if !(1..=20).contains(&limit) {
            return Err(AppError::new(
                "subscription_search_batch_limit",
                "Choose between 1 and 20 recent search batches.",
            ));
        }
        let mut batches = self.db.list::<SubscriptionSearchBatch>(BATCHES)?;
        batches.sort_by(|left, right| {
            right
                .created_at
                .cmp(&left.created_at)
                .then_with(|| right.id.cmp(&left.id))
        });
        batches.truncate(limit as usize);
        Ok(batches)
    }

    pub(crate) fn subscription_search_batch(
        &self,
        id: &str,
    ) -> Result<Option<SubscriptionSearchBatch>> {
        self.db.get(BATCHES, id)
    }

    pub(crate) fn queue_subscription_searches(
        self: &Arc<Self>,
        kind: Option<&str>,
    ) -> Result<(Vec<String>, usize, usize)> {
        let candidates = self.subscriptions()?.into_iter().filter(|sub| {
            kind.is_none_or(|kind| sub.media.kind == kind) && searchable(sub).is_ok()
        });
        let mut batch = new_batch(SubscriptionSearchTrigger::Batch);
        let mut pending = Vec::new();
        let mut batches = Vec::new();
        let mut ongoing = 0;
        for sub in candidates {
            match self.reserve_subscription_search(&sub, batch.source, Some(&mut batch)) {
                Ok((job, flag, created)) => {
                    if let Some(id) = job
                        .subscription_search
                        .as_ref()
                        .and_then(|search| search.batch_id.as_ref())
                    {
                        if !batches.contains(id) {
                            batches.push(id.clone());
                        }
                    }
                    if created {
                        pending.push((sub, job, flag));
                    } else {
                        ongoing += 1;
                    }
                }
                Err(error) if pending.is_empty() && ongoing == 0 => return Err(error),
                Err(error) => {
                    tracing::warn!(code = %error.code, "Subscription search batch partially queued");
                    break;
                }
            }
        }
        let queued = pending.len();
        if queued > 0 {
            let engine = self.clone();
            tokio::spawn(async move {
                let Ok(_permit) = engine.automation_gate.acquire().await else {
                    return;
                };
                if let Err(error) = engine.run_reserved_searches(pending).await {
                    tracing::warn!(code = %error.code, "Subscription search batch interrupted");
                }
            });
        }
        Ok((batches, queued, ongoing))
    }

    pub fn cancel_subscription_search_batch(&self, id: &str) -> Result<SubscriptionSearchBatch> {
        let _searches = lock(&self.subscription_searches)?;
        let mut batch: SubscriptionSearchBatch = self.db.get(BATCHES, id)?.ok_or_else(|| {
            AppError::new(
                "not_found",
                "Search batch not found. Refresh and try again.",
            )
        })?;
        if !active_batch(&batch.state) || batch.cancel_requested {
            return Ok(batch);
        }
        batch.cancel_requested = true;
        batch.can_cancel = false;
        batch.updated_at = now();
        if batch.processed_count < batch.total_count {
            batch.state = "cancelling".into();
            batch.finished_at = None;
        }
        let cancellations = lock(&self.cancellations)?;
        let jobs = self.db.jobs_for_search_batch(id)?;
        self.db.write_once(|tx| {
            write_document(tx, BATCHES, &batch.id, &batch)?;
            for job in &jobs {
                if job.state == "queued" && !cancellations.contains_key(&job.id) {
                    let mut job = job.clone();
                    let error = search_cancelled();
                    job.state = "cancelled".into();
                    job.detail = error.message.clone();
                    job.localized_detail = Some(LocalizedMessage::Error {
                        code: error.code.clone(),
                        message: error.message,
                    });
                    if let Some(search) = &mut job.subscription_search {
                        search.finished_at = Some(batch.updated_at.clone());
                        search.error_code = Some(error.code);
                        search.pending_site_ids = None;
                        search.deferred_until = None;
                    }
                    write_document(tx, "jobs", &job.id, &job)?;
                }
            }
            Ok(())
        })?;
        for job in jobs {
            if let Some(flag) = cancellations.get(&job.id) {
                flag.store(true, Ordering::Relaxed);
            }
        }
        drop(cancellations);
        self.db.refresh_subscription_search_batch(id)?;
        self.emit("jobs", "Subscription search batch cancellation requested");
        self.db.get(BATCHES, id)?.ok_or_else(|| {
            AppError::new("internal", "Search batch disappeared during cancellation.")
        })
    }

    pub fn start_subscription_search(self: &Arc<Self>, subscription_id: &str) -> Result<Job> {
        self.start_subscription_search_with_revision(subscription_id, None, None)
            .map(|(job, _)| job)
    }

    pub(crate) fn queue_single_subscription_search(
        self: &Arc<Self>,
        subscription_id: &str,
        kind: Option<&str>,
    ) -> Result<(Job, bool)> {
        self.start_subscription_search_with_revision(subscription_id, None, kind)
    }

    pub(crate) fn start_subscription_search_reviewed(
        self: &Arc<Self>,
        subscription_id: &str,
        expected_revision: &str,
    ) -> Result<Job> {
        self.start_subscription_search_with_revision(subscription_id, Some(expected_revision), None)
            .map(|(job, _)| job)
    }

    fn start_subscription_search_with_revision(
        self: &Arc<Self>,
        subscription_id: &str,
        expected_revision: Option<&str>,
        kind: Option<&str>,
    ) -> Result<(Job, bool)> {
        let sub: Subscription = self
            .db
            .get("subscriptions", subscription_id)?
            .filter(|sub: &Subscription| kind.is_none_or(|kind| sub.media.kind == kind))
            .ok_or_else(|| AppError::new("not_found", "Subscription not found."))?;
        if expected_revision.is_some_and(|revision| revision != sub.revision) {
            return Err(AppError::new(
                "subscription_changed",
                "The subscription changed. Refresh and try again.",
            ));
        }
        searchable(&sub)?;
        let mut batch = new_batch(SubscriptionSearchTrigger::Manual);
        let (job, flag, created) = self.reserve_subscription_search(
            &sub,
            SubscriptionSearchTrigger::Manual,
            Some(&mut batch),
        )?;
        if created {
            let engine = self.clone();
            let queued = job.clone();
            tokio::spawn(async move {
                let result = async {
                    let permit = tokio::select! {
                        biased;
                        _ = super::progress::cancellation(&flag) => return SearchEnd::Finished(cancelled(&flag)),
                        permit = engine.automation_gate.acquire() => permit,
                    };
                    if permit.is_err() {
                        return SearchEnd::Finished(Err(AppError::new(
                            "internal",
                            "Automation is unavailable.",
                        )));
                    }
                    engine
                        .execute_subscription_search(&sub, &queued, &flag)
                        .await
                }
                .await;
                if let Err(error) = engine.finish_subscription_search(&sub.id, queued, result) {
                    tracing::error!(code=%error.code, "Could not finish subscription search");
                }
            });
        } else {
            self.persist_empty_search_batch(SubscriptionSearchTrigger::Manual)?;
        }
        Ok((job, created))
    }

    async fn execute_subscription_search(
        &self,
        sub: &Subscription,
        queued: &Job,
        flag: &AtomicBool,
    ) -> SearchEnd {
        let mut job = queued.clone();
        {
            // Linearize queued cancellation with the atomic start/schedule commit.
            let _cancellations = match lock(&self.cancellations) {
                Ok(guard) => guard,
                Err(error) => return SearchEnd::Finished(Err(error)),
            };
            if let Err(error) = cancelled(flag) {
                return SearchEnd::Finished(Err(error));
            }
            if let Err(error) = self.db.begin_subscription_search(sub, &mut job) {
                return SearchEnd::Finished(Err(error));
            }
        }
        if let Some(batch_id) = job
            .subscription_search
            .as_ref()
            .and_then(|search| search.batch_id.clone())
        {
            if let Err(error) = self.db.refresh_subscription_search_batch(&batch_id) {
                return SearchEnd::Finished(Err(error));
            }
        }
        self.emit("jobs", "Subscription search started");
        self.emit("subscriptions", "Subscription search time updated");
        let resolved = match self.resolve_library_ids(sub, flag).await {
            Ok(resolved) => resolved,
            Err(error) => return SearchEnd::Finished(Err(error)),
        };
        let sub = resolved.as_ref().unwrap_or(sub);
        let metadata = match self.prepare_subscription(sub, flag).await {
            Ok(metadata) => metadata,
            Err(error) => return SearchEnd::Finished(Err(error)),
        };
        let needs = match self.subscription_needs_search(sub, metadata.as_ref()).await {
            Ok(needs) => needs,
            Err(error) => return SearchEnd::Finished(Err(error)),
        };
        if !needs {
            return SearchEnd::Skipped;
        }
        let pending_site_ids = job
            .subscription_search
            .as_ref()
            .and_then(|search| search.pending_site_ids.clone());
        let sources = tokio::select! {
            biased;
            _ = super::progress::cancellation(flag) => return SearchEnd::Finished(cancelled(flag)),
            result = self.search_subscription_sources(sub, pending_site_ids.as_deref(), &job.id) => result,
        };
        let sources = match sources {
            Ok(sources) => sources,
            Err(error) => return SearchEnd::Finished(Err(error)),
        };
        let processed = if sources.releases.is_empty() {
            Ok(())
        } else {
            let mut subscription = sub.clone();
            subscription.media.imdb_id = sources.imdb_id.or(subscription.media.imdb_id);
            self.process_candidates(&subscription, sources.releases, flag, None)
                .await
        };
        if sources.deferred.is_empty() {
            return SearchEnd::Finished(processed);
        }
        if let Err(error) = processed {
            return SearchEnd::Finished(Err(error));
        }
        let retry_times = sources.deferred.iter().map(|site| site.retry_at.as_str());
        let retry_at = if sub.source_policy.allow_partial {
            retry_times.min()
        } else {
            retry_times.max()
        }
        .map_or_else(now, str::to_owned);
        let pending_site_ids = sources
            .deferred
            .into_iter()
            .map(|value| value.site_id)
            .collect();
        SearchEnd::Deferred {
            pending_site_ids,
            retry_at,
        }
    }

    fn finish_subscription_search(
        &self,
        subscription_id: &str,
        queued: Job,
        result: SearchEnd,
    ) -> Result<()> {
        // Keep terminal persistence and reservation release indivisible to new requests.
        let mut searches = lock(&self.subscription_searches)?;
        let result = match searches.get(subscription_id) {
            Some((_, flag))
                if matches!(result, SearchEnd::Deferred { .. }) && flag.load(Ordering::Relaxed) =>
            {
                SearchEnd::Finished(Err(search_cancelled()))
            }
            _ => result,
        };
        let outcome = (|| {
            let mut job: Job = self.db.get("jobs", &queued.id)?.unwrap_or(queued);
            let batch_id = job
                .subscription_search
                .as_ref()
                .and_then(|search| search.batch_id.clone());
            match result {
                SearchEnd::Skipped => {
                    if let Some(context) = &mut job.subscription_search {
                        context.finished_at = Some(now());
                        context.error_code = None;
                        context.pending_site_ids = None;
                        context.deferred_until = None;
                    }
                    job.state = "skipped".into();
                    job.detail = "Nothing left to search for this subscription.".into();
                    job.localized_detail = Some(LocalizedMessage::SubscriptionSearchSkipped);
                    self.db.put("jobs", &job.id, &job)?;
                    self.emit("jobs", &job.title);
                }
                SearchEnd::Deferred {
                    pending_site_ids,
                    retry_at,
                } => {
                    if let Some(context) = &mut job.subscription_search {
                        context.finished_at = None;
                        context.error_code = Some("site_search_deferred".into());
                        context.pending_site_ids = Some(pending_site_ids.clone());
                        context.deferred_until = Some(retry_at.clone());
                    }
                    job.state = "queued".into();
                    job.detail = "Waiting for deferred site search budgets.".into();
                    job.localized_detail = Some(LocalizedMessage::SubscriptionSearchDeferred {
                        retry_at,
                        sites: pending_site_ids.len() as u32,
                    });
                    self.db.put("jobs", &job.id, &job)?;
                    self.emit("jobs", &job.title);
                }
                SearchEnd::Finished(result) => {
                    if matches!(
                        job.localized_detail,
                        Some(LocalizedMessage::SubscriptionSearchDeferred { .. })
                    ) {
                        job.localized_detail = None;
                        job.detail.clear();
                    }
                    if let Some(context) = &mut job.subscription_search {
                        context.finished_at = Some(now());
                        context.error_code = result.as_ref().err().map(|error| error.code.clone());
                        context.pending_site_ids = None;
                        context.deferred_until = None;
                    }
                    self.finish(job, &result)?;
                }
            }
            if let Some(batch_id) = batch_id {
                self.db.refresh_subscription_search_batch(&batch_id)?;
            }
            Ok(())
        })();
        // Always release the in-memory reservation, including persistence/notification failures.
        if let Some((job_id, _)) = searches.remove(subscription_id) {
            lock(&self.cancellations)?.remove(&job_id);
        }
        self.emit("subscriptions", "Subscription search finished");
        outcome
    }

    async fn run_reserved_searches(
        &self,
        pending: Vec<(Subscription, Job, Arc<AtomicBool>)>,
    ) -> Result<()> {
        for (sub, job, flag) in pending {
            let result = self.execute_subscription_search(&sub, &job, &flag).await;
            self.finish_subscription_search(&sub.id, job, result)?;
        }
        Ok(())
    }

    pub async fn run_subscriptions(&self, force: bool) -> Result<()> {
        let _permit = self
            .automation_gate
            .try_acquire()
            .map_err(|_| AppError::new("busy", "Automation is running."))?;
        let default_hours = self.settings()?.subscription_search_interval_hours;
        let trigger = if force {
            SubscriptionSearchTrigger::Batch
        } else {
            SubscriptionSearchTrigger::Scheduled
        };
        let candidates: Vec<Subscription> = self
            .subscriptions()?
            .into_iter()
            .filter(|sub| {
                searchable(sub).is_ok()
                    && (force || automation::due(sub, default_hours, chrono::Utc::now()))
            })
            .collect();
        if candidates.is_empty() {
            self.emit("subscriptions", "Subscription searches finished");
            return Ok(());
        }
        let mut batch = new_batch(trigger);
        let mut pending = Vec::new();
        let mut reserve_error = None;
        for sub in &candidates {
            match self.reserve_subscription_search(sub, trigger, Some(&mut batch)) {
                Ok((job, flag, true)) => pending.push((sub.clone(), job, flag)),
                Ok((_, _, false)) => {}
                Err(error) => {
                    reserve_error = Some(error);
                    break;
                }
            }
        }
        if pending.is_empty() {
            if force && reserve_error.is_none() {
                self.persist_empty_search_batch(trigger)?;
            }
            self.emit("subscriptions", "Subscription searches finished");
            if let Some(error) = reserve_error {
                return Err(error);
            }
            return Ok(());
        }
        self.run_reserved_searches(pending).await?;
        self.emit("subscriptions", "Subscription searches finished");
        if let Some(error) = reserve_error {
            return Err(error);
        }
        Ok(())
    }

    /// Register in-memory cancellation flags for unfinished titles in open batches.
    pub(crate) fn arm_subscription_search_resume(&self) -> Result<()> {
        let mut searches = lock(&self.subscription_searches)?;
        let mut batches = self.db.list::<SubscriptionSearchBatch>(BATCHES)?;
        batches.retain(|batch| active_batch(&batch.state) && !batch.cancel_requested);
        batches.sort_by(|left, right| {
            left.created_at
                .cmp(&right.created_at)
                .then(left.id.cmp(&right.id))
        });
        let mut loaded = Vec::new();
        for batch in batches {
            let mut jobs = self.db.jobs_for_search_batch(&batch.id)?;
            jobs.sort_by(|left, right| search_order(left).cmp(&search_order(right)));
            let mut ready = Vec::new();
            for job in jobs {
                if !matches!(job.state.as_str(), "queued" | "running") {
                    continue;
                }
                let Some(search) = &job.subscription_search else {
                    continue;
                };
                if search.deferred_until.as_deref().is_some_and(|retry_at| {
                    chrono::DateTime::parse_from_rfc3339(retry_at)
                        .is_ok_and(|retry_at| retry_at > chrono::Utc::now())
                }) {
                    continue;
                }
                let subscription = self.db.get("subscriptions", &search.subscription_id)?;
                ready.push((subscription, job));
            }
            if !ready.is_empty() {
                loaded.push(ready);
            }
        }
        let mut prepared = Vec::new();
        {
            let mut cancellations = lock(&self.cancellations)?;
            for jobs in loaded {
                let mut titles = Vec::new();
                for (subscription, job) in jobs {
                    let Some(search) = job.subscription_search.clone() else {
                        continue;
                    };
                    if searches.contains_key(&search.subscription_id) {
                        continue;
                    }
                    let flag = Arc::new(AtomicBool::new(false));
                    cancellations.insert(job.id.clone(), flag.clone());
                    searches.insert(search.subscription_id, (job.id.clone(), flag.clone()));
                    titles.push(ArmedSearchTitle {
                        subscription,
                        job,
                        flag,
                    });
                }
                if !titles.is_empty() {
                    prepared.push(ArmedSearchBatch { jobs: titles });
                }
            }
        }
        lock(&self.subscription_search_resume)?.extend(prepared);
        Ok(())
    }

    /// Continue every armed batch from its next unfinished title.
    pub async fn resume_subscription_searches(&self) -> Result<()> {
        let armed = {
            let mut pending = lock(&self.subscription_search_resume)?;
            std::mem::take(&mut *pending)
        };
        if armed.is_empty() || armed.iter().all(|batch| batch.jobs.is_empty()) {
            return Ok(());
        }
        let _permit = self
            .automation_gate
            .acquire()
            .await
            .map_err(|_| AppError::new("internal", "Automation is unavailable."))?;
        for batch in armed {
            for title in batch.jobs {
                let Some(subscription) = title.subscription else {
                    let subscription_id = title
                        .job
                        .subscription_search
                        .as_ref()
                        .map(|search| search.subscription_id.clone())
                        .unwrap_or_default();
                    if let Err(error) = self.finish_subscription_search(
                        &subscription_id,
                        title.job,
                        SearchEnd::Finished(Err(AppError::new(
                            "not_found",
                            "Subscription not found.",
                        ))),
                    ) {
                        tracing::error!(code=%error.code, "Could not close a resumed subscription search");
                    }
                    continue;
                };
                let result = self
                    .execute_subscription_search(&subscription, &title.job, &title.flag)
                    .await;
                if let Err(error) =
                    self.finish_subscription_search(&subscription.id, title.job, result)
                {
                    tracing::error!(code=%error.code, "Could not finish resumed subscription search");
                }
            }
        }
        Ok(())
    }
}

fn search_order(job: &Job) -> (u32, &str) {
    let position = job
        .subscription_search
        .as_ref()
        .map(|search| search.position)
        .unwrap_or(0);
    (position, job.id.as_str())
}
