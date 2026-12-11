//! Persistent exact-edition album subscriptions over the shared download journal.
mod history;
mod quality;
mod runner;
mod store;
mod types;
pub use quality::MusicSubscriptionQuality;
pub(crate) use store::validate_config;
pub use types::*;

use crate::{
    db::{write_document, Database, WriteTxn},
    models::{DownloadTask, DownloadTaskState},
    music::acquisition,
    service::{lock, now},
    AppError, Engine, Result,
};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

const SUBSCRIPTIONS: &str = "music_subscriptions";
const RUNS: &str = "music_subscription_runs";
const ASSOCIATIONS: &str = "music_subscription_acquisitions";
const HISTORY: &str = "music_subscription_history";

fn changed() -> AppError {
    AppError::new(
        "music_subscription_changed",
        "The album subscription changed. Reload it before continuing.",
    )
}
fn cancelled(flag: &AtomicBool) -> Result<()> {
    if flag.load(Ordering::Relaxed) {
        Err(AppError::new(
            "cancelled",
            "Album subscription cancelled. Accepted download attempts are preserved.",
        ))
    } else {
        Ok(())
    }
}

/// Yield an async worker while verifying local receipt digests in production.
/// Synchronous consumers and current-thread contract runtimes remain supported.
fn verify_blocking<T>(work: impl FnOnce() -> Result<T>) -> Result<T> {
    if tokio::runtime::Handle::try_current()
        .is_ok_and(|handle| handle.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread)
    {
        tokio::task::block_in_place(work)
    } else {
        work()
    }
}

/// This guard follows the frozen search through downloader authentication and
/// is checked again directly before the external write.
#[derive(Clone)]
pub(crate) struct SubmissionGuard {
    pub subscription_id: String,
    pub revision: String,
    pub run_id: String,
    pub cancelled: Arc<AtomicBool>,
}
impl SubmissionGuard {
    fn checked_db(&self, db: &Database) -> Result<MusicSubscriptionRun> {
        cancelled(&self.cancelled)?;
        let sub: MusicSubscription = db
            .get(SUBSCRIPTIONS, &self.subscription_id)?
            .ok_or_else(changed)?;
        let run: MusicSubscriptionRun = db.get(RUNS, &self.run_id)?.ok_or_else(changed)?;
        let job: crate::models::Job = db.get("jobs", &self.run_id)?.ok_or_else(changed)?;
        self.validate(&sub, &run, &job)?;
        Ok(run)
    }

    fn checked_tx(&self, tx: &WriteTxn) -> Result<MusicSubscriptionRun> {
        cancelled(&self.cancelled)?;
        let sub: MusicSubscription = tx
            .get(SUBSCRIPTIONS, &self.subscription_id)?
            .ok_or_else(changed)?;
        let run: MusicSubscriptionRun = tx.get(RUNS, &self.run_id)?.ok_or_else(changed)?;
        let job: crate::models::Job = tx.get("jobs", &self.run_id)?.ok_or_else(changed)?;
        self.validate(&sub, &run, &job)?;
        Ok(run)
    }

    fn validate(
        &self,
        sub: &MusicSubscription,
        run: &MusicSubscriptionRun,
        job: &crate::models::Job,
    ) -> Result<()> {
        if !sub.config.enabled
            || sub.revision != self.revision
            || run.state != MusicSubscriptionRunState::Running
            || run.subscription_id != sub.id
            || run.revision != self.revision
            || run.subscription.target.id != sub.target.id
            || job.id != run.id
            || job.kind != "music_subscription"
            || job.state != "running"
        {
            return Err(changed());
        }
        Ok(())
    }

    pub(crate) fn check(&self, engine: &Engine) -> Result<()> {
        let run = self.checked_db(&engine.db)?;
        acquisition::load_target(engine, &run.subscription.target.id)?;
        let progress =
            verify_blocking(|| engine.music_progress_for(&run.subscription, &self.cancelled))?;
        if run.baseline_fingerprint.as_deref() != Some(evidence_fingerprint(&progress)?.as_str()) {
            return Err(AppError::new(
                "music_subscription_library_changed",
                "Local album evidence or participating media server settings or inventory changed. Start a new subscription run.",
            ));
        }
        if progress
            .active_task_ids
            .iter()
            .any(|id| !run.submitted_task_ids.contains(id))
        {
            return Err(AppError::new("music_subscription_pending", "Another download already holds this album edition. Review or finish that attempt first."));
        }
        Ok(())
    }
    pub(crate) fn persist(&self, tx: &mut WriteTxn, task: &DownloadTask) -> Result<()> {
        let mut run = self.checked_tx(tx)?;
        // A single album run may begin at most one external download attempt.
        if !run.submitted_task_ids.is_empty() || task.media.is_some() {
            return Err(changed());
        }
        run.submitted_task_ids.push(task.id.clone());
        write_document(tx, RUNS, &run.id, &run)?;
        write_document(
            tx,
            ASSOCIATIONS,
            &task.id,
            &serde_json::json!({
                "version":1,"task_id":task.id,"subscription_id":self.subscription_id,
                "revision":self.revision,"run_id":self.run_id,"target_id":run.subscription.target.id,
                "created_at":task.created_at,"baseline_fingerprint":run.baseline_fingerprint,
                "baseline_highest_score":run.baseline_highest_score,"upgrade":run.upgrade
            }),
        )
    }
}

/// Includes interactive and prior-subscription acquisitions for this exact
/// endpoint/group/edition, even if they used a different target snapshot ID.
fn edition_tasks(engine: &Engine, sub: &MusicSubscription) -> Result<Vec<DownloadTask>> {
    let endpoint = acquisition::target_endpoint(engine, &sub.target.id)?;
    #[derive(serde::Deserialize)]
    struct Acq {
        target_id: String,
        task_id: String,
    }
    #[derive(serde::Deserialize)]
    struct SavedTarget {
        target: acquisition::MusicAcquisitionTarget,
        endpoint: String,
    }
    let mut tasks = Vec::new();
    for acq in engine.db.list::<Acq>("music_acquisitions")? {
        let Some(saved) = engine
            .db
            .get::<SavedTarget>("music_acquisition_targets", &acq.target_id)?
        else {
            continue;
        };
        if saved.target.album.id != sub.target.album.id
            || saved.target.release.id != sub.target.release.id
            || saved.endpoint != endpoint
        {
            continue;
        }
        if let Some(task) = engine
            .db
            .get::<DownloadTask>("download_tasks", &acq.task_id)?
        {
            tasks.push(task);
        }
    }
    tasks.sort_by(|a, b| {
        a.created_at
            .cmp(&b.created_at)
            .then_with(|| a.id.cmp(&b.id))
    });
    Ok(tasks)
}

fn evidence_fingerprint(progress: &MusicSubscriptionProgress) -> Result<String> {
    let coverage = progress.coverage.as_ref().ok_or_else(changed)?;
    acquisition::fingerprint(&(
        &coverage.album_id,
        &coverage.release_id,
        coverage.expected_tracks,
        coverage.catalog_complete,
        coverage.complete,
        &coverage.warnings,
        &coverage.tracks,
        &progress.quality,
        &progress.server_presence.as_ref().map(|presence| {
            (
                presence.current,
                presence.reported_present,
                presence.exact_edition_present,
                &presence.sources,
            )
        }),
    ))
}

fn completed_generation(
    engine: &Engine,
    task: &DownloadTask,
    coverage: &crate::music::coverage::MusicAlbumCoverage,
    quality: &MusicSubscriptionQuality,
    fingerprint: &str,
) -> Result<bool> {
    if !coverage.complete || quality.unknown_tracks > 0 {
        return Ok(false);
    }
    let association: Option<serde_json::Value> = engine.db.get(ASSOCIATIONS, &task.id)?;
    if let Some(association) = association {
        if association["baseline_fingerprint"].as_str() == Some(fingerprint) {
            return Ok(false);
        }
        if association["upgrade"].as_bool() == Some(true)
            && association["baseline_highest_score"]
                .as_u64()
                .is_none_or(|previous| {
                    quality
                        .lowest_score
                        .is_none_or(|score| u64::from(score) <= previous)
                })
        {
            return Ok(false);
        }
    }
    let created = chrono::DateTime::parse_from_rfc3339(&task.created_at).map_err(|_| changed())?;
    for track in &coverage.tracks {
        let mut published_after = false;
        for destination in &track.destinations {
            let receipt: Option<crate::music::organization::MusicOrganizationDestination> =
                engine.db.get(
                    "music_organization_destinations",
                    &destination.destination_id,
                )?;
            if receipt
                .and_then(|receipt| {
                    chrono::DateTime::parse_from_rfc3339(&receipt.organized_at).ok()
                })
                .is_some_and(|time| time >= created)
            {
                published_after = true;
            }
        }
        if !published_after {
            return Ok(false);
        }
    }
    Ok(true)
}

impl Engine {
    fn music_progress_for(
        &self,
        sub: &MusicSubscription,
        flag: &AtomicBool,
    ) -> Result<MusicSubscriptionProgress> {
        cancelled(flag)?;
        let active_job_id = lock(&self.music_subscription_searches)?
            .get(&sub.id)
            .map(|(id, _)| id.clone());
        let mut result = MusicSubscriptionProgress {
            subscription_id: sub.id.clone(),
            revision: sub.revision.clone(),
            state: MusicSubscriptionState::Searching,
            coverage: None,
            quality: None,
            active_task_ids: Vec::new(),
            active_job_id,
            error_code: None,
            server_presence: None,
        };
        let coverage = self.music_album_coverage_cancelled(&sub.target.id, flag)?;
        let quality = quality::evaluate(self, &coverage, &sub.config.audio_policy, flag)?;
        let verified_complete = coverage.complete && quality.policy_satisfied;
        let server_policy = sub.config.server_policy.unwrap_or_default();
        let server_presence = if server_policy == MusicServerPolicy::Ignore {
            None
        } else {
            Some(self.music_server_presence(&sub.target.id)?)
        };
        let server_present = server_presence.as_ref().is_some_and(|presence| {
            presence.current
                && match server_policy {
                    MusicServerPolicy::Album => presence.reported_present,
                    MusicServerPolicy::Edition => presence.exact_edition_present,
                    MusicServerPolicy::Ignore => false,
                }
        });
        let server_error = if server_presence
            .as_ref()
            .is_some_and(|presence| !presence.current)
        {
            Some("server_inventory_stale".to_string())
        } else if server_present && sub.config.allow_upgrades && !verified_complete {
            Some("music_server_quality_unverified".to_string())
        } else {
            None
        };
        result.server_presence = server_presence;
        let tasks = edition_tasks(self, sub)?;
        result.coverage = Some(coverage.clone());
        result.quality = Some(quality.clone());
        let fingerprint = evidence_fingerprint(&result)?;
        let mut pending = Vec::new();
        for task in &tasks {
            cancelled(flag)?;
            if !crate::downloads::terminal(task.state)
                && (task.state != DownloadTaskState::Completed
                    || !completed_generation(self, task, &coverage, &quality, &fingerprint)?)
            {
                pending.push(task);
            }
        }
        result.active_task_ids = pending.iter().map(|task| task.id.clone()).collect();
        result.state = if !sub.config.enabled {
            MusicSubscriptionState::Paused
        } else if pending.iter().any(|task| {
            crate::downloads::needs_review(task.state) || task.state == DownloadTaskState::Untracked
        }) {
            MusicSubscriptionState::Review
        } else if !pending.is_empty() {
            MusicSubscriptionState::Downloading
        } else if server_error.as_deref() == Some("server_inventory_stale") {
            MusicSubscriptionState::Error
        } else if server_error.is_some() {
            MusicSubscriptionState::Review
        } else if verified_complete {
            if sub.config.allow_upgrades
                && quality
                    .lowest_score
                    .is_none_or(|score| score < sub.config.upgrade_until_score.unwrap_or(100))
            {
                MusicSubscriptionState::Upgrading
            } else {
                MusicSubscriptionState::Complete
            }
        } else if server_present {
            MusicSubscriptionState::Available
        } else {
            MusicSubscriptionState::Searching
        };
        result.coverage = Some(coverage);
        result.quality = Some(quality);
        result.error_code = server_error;
        Ok(result)
    }
    pub fn music_subscription_progress(&self) -> Result<Vec<MusicSubscriptionProgress>> {
        self.music_subscriptions()?
            .into_iter()
            .map(
                |sub| match self.music_progress_for(&sub, &AtomicBool::new(false)) {
                    Ok(progress) => Ok(progress),
                    Err(error) => Ok(MusicSubscriptionProgress {
                        subscription_id: sub.id.clone(),
                        revision: sub.revision.clone(),
                        state: if sub.config.enabled {
                            MusicSubscriptionState::Error
                        } else {
                            MusicSubscriptionState::Paused
                        },
                        coverage: None,
                        quality: None,
                        active_task_ids: vec![],
                        active_job_id: lock(&self.music_subscription_searches)?
                            .get(&sub.id)
                            .map(|(id, _)| id.clone()),
                        error_code: Some(error.code),
                        server_presence: None,
                    }),
                },
            )
            .collect()
    }
}
