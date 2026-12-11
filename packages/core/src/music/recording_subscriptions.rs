//! Recording automation completes on durable downloader acceptance. Listing
//! claims remain explicitly separate from measured audio and local publication.
mod history;
mod runner;
mod store;
mod types;
pub use types::*;

use crate::{
    db::{write_document, Database, WriteTxn},
    models::{DownloadTask, DownloadTaskState},
    music::{
        acquisition, recording_acquisition,
        subscriptions::{MusicSubscriptionRunState, MusicSubscriptionTrigger},
    },
    service::{id, lock, now},
    AppError, Engine, Result,
};
use serde::{Deserialize, Serialize};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

const SUBSCRIPTIONS: &str = "music_recording_subscriptions";
const RUNS: &str = "music_recording_subscription_runs";
const ASSOCIATIONS: &str = "music_recording_subscription_acquisitions";
const HISTORY: &str = "music_recording_subscription_history";

fn changed() -> AppError {
    AppError::new(
        "music_recording_subscription_changed",
        "The recording subscription changed. Reload it before continuing.",
    )
}
fn cancelled(flag: &AtomicBool) -> Result<()> {
    if flag.load(Ordering::Relaxed) {
        Err(AppError::new(
            "cancelled",
            "Recording subscription cancelled. Existing download attempts are preserved.",
        ))
    } else {
        Ok(())
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Association {
    version: u32,
    task_id: String,
    subscription_id: String,
    revision: String,
    activation: String,
    run_id: String,
    target_id: String,
    created_at: String,
}

/// The same frozen guard is checked before authentication and the external write.
#[derive(Clone)]
pub(crate) struct SubmissionGuard {
    pub subscription_id: String,
    pub revision: String,
    pub activation: String,
    pub run_id: String,
    pub cancelled: Arc<AtomicBool>,
}
impl SubmissionGuard {
    fn checked_db(&self, db: &Database) -> Result<MusicRecordingSubscriptionRun> {
        cancelled(&self.cancelled)?;
        let sub: MusicRecordingSubscription = db
            .get(SUBSCRIPTIONS, &self.subscription_id)?
            .ok_or_else(changed)?;
        let run: MusicRecordingSubscriptionRun = db.get(RUNS, &self.run_id)?.ok_or_else(changed)?;
        let job: crate::models::Job = db.get("jobs", &self.run_id)?.ok_or_else(changed)?;
        self.validate(&sub, &run, &job)?;
        Ok(run)
    }

    fn checked_tx(&self, tx: &WriteTxn) -> Result<MusicRecordingSubscriptionRun> {
        cancelled(&self.cancelled)?;
        let sub: MusicRecordingSubscription = tx
            .get(SUBSCRIPTIONS, &self.subscription_id)?
            .ok_or_else(changed)?;
        let run: MusicRecordingSubscriptionRun = tx.get(RUNS, &self.run_id)?.ok_or_else(changed)?;
        let job: crate::models::Job = tx.get("jobs", &self.run_id)?.ok_or_else(changed)?;
        self.validate(&sub, &run, &job)?;
        Ok(run)
    }

    fn validate(
        &self,
        sub: &MusicRecordingSubscription,
        run: &MusicRecordingSubscriptionRun,
        job: &crate::models::Job,
    ) -> Result<()> {
        if !sub.config.enabled
            || sub.revision != self.revision
            || sub.activation != self.activation
            || run.state != MusicSubscriptionRunState::Running
            || run.subscription_id != sub.id
            || run.revision != self.revision
            || run.activation != self.activation
            || run.subscription.target.id != sub.target.id
            || job.id != run.id
            || job.kind != "music_recording_subscription"
            || job.state != "running"
        {
            return Err(changed());
        }
        Ok(())
    }

    pub(crate) fn check(&self, engine: &Engine) -> Result<()> {
        let run = self.checked_db(&engine.db)?;
        let target = recording_acquisition::load_target(engine, &run.subscription.target.id)?;
        if serde_json::to_value(target)? != serde_json::to_value(&run.subscription.target)? {
            return Err(changed());
        }
        let progress = engine.recording_progress_for(&run.subscription)?;
        let highest = accepted_for(engine, &run.subscription, false)?;
        if highest.as_ref().map(|a| a.listing_score) != run.baseline_listing_score
            || acceptance_fingerprint(highest.as_ref())? != run.baseline_acceptance_fingerprint
        {
            return Err(AppError::new(
                "music_recording_subscription_baseline_changed",
                "The accepted recording listing changed. Start a new run.",
            ));
        }
        if progress
            .active_task_ids
            .iter()
            .any(|id| !run.submitted_task_ids.contains(id))
        {
            return Err(AppError::new("music_recording_subscription_pending", "Another download already holds this recording. Review or finish that attempt first."));
        }
        Ok(())
    }
    pub(crate) fn persist(&self, tx: &mut WriteTxn, task: &DownloadTask) -> Result<()> {
        let mut run = self.checked_tx(tx)?;
        if !run.submitted_task_ids.is_empty() || task.media.is_some() {
            return Err(changed());
        }
        run.submitted_task_ids.push(task.id.clone());
        write_document(tx, RUNS, &run.id, &run)?;
        write_document(
            tx,
            ASSOCIATIONS,
            &task.id,
            &Association {
                version: 1,
                task_id: task.id.clone(),
                subscription_id: self.subscription_id.clone(),
                revision: self.revision.clone(),
                activation: self.activation.clone(),
                run_id: self.run_id.clone(),
                target_id: run.subscription.target.id,
                created_at: task.created_at.clone(),
            },
        )
    }
}

/// Include independent and older snapshot acquisitions of this native identity.
fn recording_tasks(engine: &Engine, sub: &MusicRecordingSubscription) -> Result<Vec<DownloadTask>> {
    let endpoint = recording_acquisition::target_endpoint(engine, &sub.target.id)?;
    #[derive(Deserialize)]
    struct Acq {
        target_id: String,
        task_id: String,
    }
    #[derive(Deserialize)]
    struct SavedTarget {
        target: recording_acquisition::MusicRecordingAcquisitionTarget,
        endpoint: String,
    }
    let mut tasks = Vec::new();
    for acq in engine.db.list::<Acq>("music_recording_acquisitions")? {
        let Some(saved) = engine
            .db
            .get::<SavedTarget>("music_recording_acquisition_targets", &acq.target_id)?
        else {
            continue;
        };
        if saved.target.recording.id != sub.target.recording.id || saved.endpoint != endpoint {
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

fn accepted_for(
    engine: &Engine,
    sub: &MusicRecordingSubscription,
    eligible_only: bool,
) -> Result<Option<MusicRecordingDownloadAcceptance>> {
    let mut associations: Vec<Association> = engine
        .db
        .list(ASSOCIATIONS)?
        .into_iter()
        .filter(|association: &Association| {
            association.subscription_id == sub.id && association.activation == sub.activation
        })
        .collect();
    associations.sort_by(|a, b| a.task_id.cmp(&b.task_id));
    let mut best: Option<MusicRecordingDownloadAcceptance> = None;
    for association in associations {
        if association.version != 1 || association.target_id != sub.target.id {
            return Err(changed());
        }
        let run: MusicRecordingSubscriptionRun = engine
            .db
            .get(RUNS, &association.run_id)?
            .ok_or_else(changed)?;
        if run.subscription_id != sub.id
            || run.activation != sub.activation
            || run.revision != association.revision
            || run.subscription.target.id != association.target_id
            || !run.submitted_task_ids.contains(&association.task_id)
        {
            return Err(changed());
        }
        let acquisition =
            recording_acquisition::acquisition_for_task(engine, &association.task_id)?;
        let Some(accepted_at) = acquisition.task.accepted_at.clone() else {
            continue;
        };
        let accepted = chrono::DateTime::parse_from_rfc3339(&accepted_at).map_err(|_| changed())?;
        let created =
            chrono::DateTime::parse_from_rfc3339(&association.created_at).map_err(|_| changed())?;
        if accepted < created
            || acquisition.task.created_at != association.created_at
            || acquisition.target.id != sub.target.id
            || acquisition.review.allow_candidate
            || acquisition.review.candidate.matching.status
                != acquisition::MusicResourceMatchStatus::Matched
            || !acquisition.review.candidate.policy_evaluation.accepted
            || !acquisition.review.candidate.audio.conflicts.is_empty()
        {
            return Err(changed());
        }
        let score = acquisition.review.candidate.audio.quality_score;
        if score > 100 {
            return Err(changed());
        }
        let acceptance = MusicRecordingDownloadAcceptance {
            task: acquisition.task,
            review: acquisition.review,
            accepted_at,
            listing_score: score,
        };
        if eligible_only && !satisfies(sub, &acceptance)? {
            continue;
        }
        if best.as_ref().is_none_or(|previous| {
            score > previous.listing_score
                || score == previous.listing_score && acceptance.accepted_at < previous.accepted_at
        }) {
            best = Some(acceptance);
        }
    }
    Ok(best)
}

fn acceptance_fingerprint(
    acceptance: Option<&MusicRecordingDownloadAcceptance>,
) -> Result<Option<String>> {
    acceptance
        .map(|a| {
            acquisition::fingerprint(&(&a.task.id, &a.review, &a.accepted_at, a.listing_score))
        })
        .transpose()
}

fn satisfies(
    sub: &MusicRecordingSubscription,
    acceptance: &MusicRecordingDownloadAcceptance,
) -> Result<bool> {
    let candidate = &acceptance.review.candidate;
    Ok(
        acquisition::policy::evaluate(&sub.config.audio_policy, &candidate.audio).accepted
            && candidate.release.seeders >= sub.config.min_seeders
            && crate::filters::TextMatcher::new(
                sub.config.text_match_mode,
                &sub.config.required,
                &sub.config.excluded,
            )?
            .matches(&candidate.release)?,
    )
}

impl Engine {
    fn recording_progress_for(
        &self,
        sub: &MusicRecordingSubscription,
    ) -> Result<MusicRecordingSubscriptionProgress> {
        let best = accepted_for(self, sub, true)?;
        let tasks = recording_tasks(self, sub)?;
        let pending = tasks
            .into_iter()
            .filter(|task| {
                !crate::downloads::terminal(task.state)
                    && task.state != DownloadTaskState::Completed
            })
            .collect::<Vec<_>>();
        let accepted = best
            .as_ref()
            .map(|a| satisfies(sub, a))
            .transpose()?
            .unwrap_or(false);
        let complete = accepted
            && (!sub.config.allow_upgrades
                || best.as_ref().is_some_and(|a| {
                    a.listing_score >= sub.config.upgrade_until_score.unwrap_or(100)
                }));
        let state = if !sub.config.enabled {
            MusicRecordingSubscriptionState::Paused
        } else if complete {
            MusicRecordingSubscriptionState::Complete
        } else if pending.iter().any(|task| {
            crate::downloads::needs_review(task.state) || task.state == DownloadTaskState::Untracked
        }) {
            MusicRecordingSubscriptionState::Review
        } else if !pending.is_empty() {
            MusicRecordingSubscriptionState::Downloading
        } else if accepted && sub.config.allow_upgrades {
            MusicRecordingSubscriptionState::Upgrading
        } else {
            MusicRecordingSubscriptionState::Searching
        };
        Ok(MusicRecordingSubscriptionProgress {
            subscription_id: sub.id.clone(),
            revision: sub.revision.clone(),
            activation: sub.activation.clone(),
            state,
            best_accepted: best,
            active_task_ids: pending.iter().map(|task| task.id.clone()).collect(),
            active_job_id: lock(&self.music_recording_subscription_searches)?
                .get(&sub.id)
                .map(|(id, _)| id.clone()),
            error_code: None,
        })
    }
    pub fn music_recording_subscription_progress(
        &self,
        id: &str,
    ) -> Result<MusicRecordingSubscriptionProgress> {
        let sub = self.db.get(SUBSCRIPTIONS, id)?.ok_or_else(changed)?;
        self.recording_progress_for(&sub)
    }
    pub fn music_recording_subscription_progresses(
        &self,
    ) -> Result<Vec<MusicRecordingSubscriptionProgress>> {
        self.music_recording_subscriptions()?
            .into_iter()
            .map(|sub| match self.recording_progress_for(&sub) {
                Ok(progress) => Ok(progress),
                Err(error) => Ok(MusicRecordingSubscriptionProgress {
                    subscription_id: sub.id.clone(),
                    revision: sub.revision,
                    activation: sub.activation,
                    state: if sub.config.enabled {
                        MusicRecordingSubscriptionState::Error
                    } else {
                        MusicRecordingSubscriptionState::Paused
                    },
                    best_accepted: sub.best_accepted,
                    active_task_ids: Vec::new(),
                    active_job_id: lock(&self.music_recording_subscription_searches)?
                        .get(&sub.id)
                        .map(|(id, _)| id.clone()),
                    error_code: Some(error.code),
                }),
            })
            .collect()
    }
}
