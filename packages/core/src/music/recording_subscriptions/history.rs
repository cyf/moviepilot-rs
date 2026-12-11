use super::*;
use crate::{
    db::{insert_event, record_payload, write_document, WriteTxn},
    models::{LocalizedMessage, Notification, WorkflowEventKind},
    music::subscriptions::MusicSubscriptionHistoryRequest,
};

fn history_error(code: &str) -> AppError {
    let message = match code {
        "music_recording_subscription_history_confirmation" => {
            "Confirm this recording subscription history operation."
        }
        "music_recording_subscription_history_not_found" => {
            "This recording subscription history entry no longer exists."
        }
        "music_recording_subscription_restore_conflict" => {
            "This recording already has an active subscription or run."
        }
        "music_recording_subscription_history_query" => {
            "Choose a valid page and a history search of at most 160 characters."
        }
        _ => "This recording subscription history changed. Reload it before continuing.",
    };
    AppError::new(code, message)
}

fn active_run(tx: &WriteTxn, subscription_id: &str) -> Result<bool> {
    Ok(tx
        .list::<MusicRecordingSubscriptionRun>(RUNS)?
        .into_iter()
        .any(|run| {
            run.subscription_id == subscription_id
                && matches!(
                    run.state,
                    MusicSubscriptionRunState::Queued | MusicSubscriptionRunState::Running
                )
        }))
}

impl Engine {
    fn reconcile_recording_snapshot(&self, sub: &MusicRecordingSubscription) -> Result<bool> {
        let settings = serde_json::to_value(self.settings()?)?;
        let saved_target: Option<serde_json::Value> = self
            .db
            .get("music_recording_acquisition_targets", &sub.target.id)?;
        let target = recording_acquisition::load_target(self, &sub.target.id)?;
        if serde_json::to_value(target)? != serde_json::to_value(&sub.target)? {
            return Err(changed());
        }
        let progress = self.recording_progress_for(sub)?;
        let Some(acceptance) = progress.best_accepted else {
            return Ok(false);
        };
        let association: Association = self
            .db
            .get(ASSOCIATIONS, &acceptance.task.id)?
            .ok_or_else(changed)?;
        let saved_run: Option<serde_json::Value> = self.db.get(RUNS, &association.run_id)?;
        let saved_acquisition: Option<serde_json::Value> = self
            .db
            .get("music_recording_acquisitions", &acceptance.task.id)?;
        let complete = progress.state == MusicRecordingSubscriptionState::Complete;
        let _configuration = lock(&self.server_config_gate)?;
        let searches = lock(&self.music_recording_subscription_searches)?;
        if searches.contains_key(&sub.id) {
            return Ok(false);
        }
        let outcome = self.db.write_once(|tx| {
            let Some(mut latest) = tx.get::<MusicRecordingSubscription>(SUBSCRIPTIONS, &sub.id)?
            else {
                return Ok(0u8);
            };
            if serde_json::to_value(&latest)? != serde_json::to_value(sub)?
                || active_run(tx, &sub.id)?
                || serde_json::to_value(
                    tx.get::<crate::models::Settings>("settings", "main")?
                        .unwrap_or_else(crate::models::Settings::initial),
                )? != settings
                || tx.get::<serde_json::Value>(
                    "music_recording_acquisition_targets",
                    &sub.target.id,
                )? != saved_target
                || tx.get::<serde_json::Value>(RUNS, &association.run_id)? != saved_run
                || tx.get::<serde_json::Value>(
                    "music_recording_acquisitions",
                    &acceptance.task.id,
                )? != saved_acquisition
                || serde_json::to_value(
                    tx.get::<Association>(ASSOCIATIONS, &acceptance.task.id)?
                        .ok_or_else(changed)?,
                )? != serde_json::to_value(&association)?
                || serde_json::to_value(
                    tx.get::<DownloadTask>("download_tasks", &acceptance.task.id)?
                        .ok_or_else(changed)?,
                )? != serde_json::to_value(&acceptance.task)?
            {
                return Ok(0u8);
            }
            latest.best_accepted = Some(acceptance.clone());
            if !complete {
                write_document(tx, SUBSCRIPTIONS, &latest.id, &latest)?;
                return Ok(1u8);
            }
            let record = MusicRecordingSubscriptionHistory {
                id: id(),
                revision: id(),
                subscription: latest.clone(),
                acceptance: acceptance.clone(),
                basis: MusicRecordingSubscriptionCompletionBasis::DownloadAccepted,
                completed_at: now(),
                restored_at: None,
            };
            write_document(tx, HISTORY, &record.id, &record)?;
            let event_id = format!("music_recording_subscription_completed:{}", record.id);
            insert_event(
                tx,
                &event_id,
                WorkflowEventKind::SubscriptionCompleted,
                &record.id,
                &sub.target.recording.title,
            )?;
            record_payload(
                tx,
                &event_id,
                &serde_json::json!({
                    "subscription":{"id":sub.id,"kind":"music_recording","recording":{"id":sub.target.recording.id,"title":sub.target.recording.title,"artist_name":sub.target.recording.artist_name},
                        "audio_policy":sub.config.audio_policy,"allow_upgrades":sub.config.allow_upgrades,"upgrade_until_score":sub.config.upgrade_until_score},
                    "completion":{"id":record.id,"basis":record.basis,"task_id":acceptance.task.id,"listing_score":acceptance.listing_score,"accepted_at":acceptance.accepted_at,"completed_at":record.completed_at}
                }),
            )?;
            crate::notifications::enqueue_notification(
                tx,
                &Notification {
                    artwork: None,
                    id: format!("music-recording-subscription-completed:{}", record.id),
                    level: "success".into(),
                    message: format!(
                        "Recording download accepted; subscription archived: {}",
                        sub.target.recording.title
                    ),
                    localized_message: Some(LocalizedMessage::SubscriptionCompleted {
                        title: sub.target.recording.title.clone(),
                    }),
                    created_at: record.completed_at.clone(),
                },
                None,
            )?;
            tx.delete(SUBSCRIPTIONS, &sub.id)?;
            Ok(2u8)
        })?;
        drop(searches);
        match outcome {
            1 => {
                self.emit(
                    "music_recording_subscriptions",
                    "Accepted recording listing baseline updated",
                );
                Ok(false)
            }
            2 => {
                self.notification_wakeup.notify_one();
                self.emit(
                    "music_recording_subscriptions",
                    "Recording subscription completed on accepted download and archived",
                );
                self.emit("notifications", "Recording completion notification queued");
                Ok(true)
            }
            _ => Ok(false),
        }
    }
    pub fn reconcile_music_recording_subscription_completions(&self) -> Result<u32> {
        let _automation = self
            .automation_gate
            .try_acquire()
            .map_err(|_| AppError::new("busy", "Automation is running."))?;
        let _downloads = self
            .download_gate
            .try_acquire()
            .map_err(|_| AppError::new("busy", "A download operation is running."))?;
        let mut count = 0;
        for sub in self
            .music_recording_subscriptions()?
            .into_iter()
            .filter(|sub| sub.config.enabled)
        {
            match self.reconcile_recording_snapshot(&sub) {
                Ok(true) => count += 1,
                Ok(false) => {}
                Err(error)
                    if matches!(
                        error.code.as_str(),
                        "database" | "invalid_data" | "internal"
                    ) =>
                {
                    return Err(error)
                }
                Err(error) => {
                    tracing::warn!(code=%error.code,subscription=%sub.id,"Recording completion deferred; subscription preserved")
                }
            }
        }
        Ok(count)
    }
    pub fn music_recording_subscription_history(
        &self,
        request: &MusicSubscriptionHistoryRequest,
    ) -> Result<MusicRecordingSubscriptionHistoryPage> {
        if !(1..=1_000_000).contains(&request.page)
            || request.query.chars().take(161).count() > 160
            || request.query.chars().any(char::is_control)
        {
            return Err(history_error("music_recording_subscription_history_query"));
        }
        let query = request.query.trim().to_ascii_lowercase();
        let mut items: Vec<MusicRecordingSubscriptionHistory> = self.db.list(HISTORY)?;
        items.retain(|record| {
            let haystack = format!(
                "{} {}",
                record.subscription.target.recording.title,
                record.subscription.target.recording.artist_name
            )
            .to_ascii_lowercase();
            haystack.contains(&query)
        });
        items.sort_by(|a, b| {
            b.completed_at
                .cmp(&a.completed_at)
                .then_with(|| b.id.cmp(&a.id))
        });
        let total = items.len() as u32;
        let start = ((request.page - 1) * 30) as usize;
        let items = items.into_iter().skip(start).take(30).collect();
        Ok(MusicRecordingSubscriptionHistoryPage {
            items,
            total,
            page: request.page,
            pages: total.div_ceil(30).max(1),
        })
    }
    pub fn restore_music_recording_subscription_history(
        &self,
        history_id: &str,
        expected_revision: &str,
        confirmed: bool,
    ) -> Result<MusicRecordingSubscription> {
        if !confirmed {
            return Err(history_error(
                "music_recording_subscription_history_confirmation",
            ));
        }
        let _configuration = lock(&self.server_config_gate)?;
        let captured: MusicRecordingSubscriptionHistory = self
            .db
            .get(HISTORY, history_id)?
            .ok_or_else(|| history_error("music_recording_subscription_history_not_found"))?;
        if expected_revision.is_empty() || captured.revision != expected_revision {
            return Err(history_error(
                "music_recording_subscription_history_changed",
            ));
        }
        let target = recording_acquisition::load_target(self, &captured.subscription.target.id)?;
        let endpoint = recording_acquisition::target_endpoint(self, &target.id)?;
        let canonical = store::canonical(&endpoint, &target)?;
        if canonical != captured.subscription.id
            || serde_json::to_value(&target)?
                != serde_json::to_value(&captured.subscription.target)?
        {
            return Err(history_error(
                "music_recording_subscription_history_changed",
            ));
        }
        let settings = serde_json::to_value(self.settings()?)?;
        let saved_target: Option<serde_json::Value> = self
            .db
            .get("music_recording_acquisition_targets", &target.id)?;
        let mut sub = captured.subscription.clone();
        sub.revision = id();
        sub.activation = id();
        sub.config.enabled = false;
        sub.last_run = None;
        sub.last_error = None;
        sub.best_accepted = None;
        store::validate(&sub.config)?;
        let searches = lock(&self.music_recording_subscription_searches)?;
        let restored = self.db.write_once(|tx| {
            let mut record: MusicRecordingSubscriptionHistory = tx
                .get(HISTORY, history_id)?
                .ok_or_else(|| history_error("music_recording_subscription_history_not_found"))?;
            if serde_json::to_value(&record)? != serde_json::to_value(&captured)?
                || tx.get::<serde_json::Value>("music_recording_acquisition_targets", &target.id)?
                    != saved_target
                || serde_json::to_value(
                    tx.get::<crate::models::Settings>("settings", "main")?
                        .unwrap_or_else(crate::models::Settings::initial),
                )? != settings
            {
                return Err(history_error(
                    "music_recording_subscription_history_changed",
                ));
            }
            if searches.contains_key(&canonical)
                || tx
                    .get::<MusicRecordingSubscription>(SUBSCRIPTIONS, &canonical)?
                    .is_some()
                || active_run(tx, &canonical)?
            {
                return Err(history_error(
                    "music_recording_subscription_restore_conflict",
                ));
            }
            record.restored_at = Some(now());
            record.revision = id();
            write_document(tx, SUBSCRIPTIONS, &sub.id, &sub)?;
            write_document(tx, HISTORY, history_id, &record)?;
            Ok(sub.clone())
        })?;
        self.emit(
            "music_recording_subscriptions",
            "Recording subscription restored paused",
        );
        Ok(restored)
    }
    pub fn delete_music_recording_subscription_history(
        &self,
        history_id: &str,
        expected_revision: &str,
        confirmed: bool,
    ) -> Result<()> {
        if !confirmed {
            return Err(history_error(
                "music_recording_subscription_history_confirmation",
            ));
        }
        self.db.write_once(|tx| {
            let record: MusicRecordingSubscriptionHistory = tx
                .get(HISTORY, history_id)?
                .ok_or_else(|| history_error("music_recording_subscription_history_not_found"))?;
            if expected_revision.is_empty() || record.revision != expected_revision {
                return Err(history_error(
                    "music_recording_subscription_history_changed",
                ));
            }
            tx.delete(HISTORY, history_id)
        })?;
        self.emit(
            "music_recording_subscriptions",
            "Recording subscription completion history deleted",
        );
        Ok(())
    }
}
