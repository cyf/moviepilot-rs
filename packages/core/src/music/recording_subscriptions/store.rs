use super::*;
use crate::{
    db::write_document,
    models::{Job, LocalizedMessage},
};

pub(super) fn validate(config: &MusicRecordingSubscriptionConfig) -> Result<()> {
    acquisition::policy::validate(&config.audio_policy)?;
    crate::subscriptions::sources::validate(&config.source_policy, &config.source)?;
    crate::downloads::connections::validate_selection(config.downloader_id.as_deref())?;
    crate::downloads::directory::validate(config.download_directory.as_deref())?;
    crate::filters::TextMatcher::new(config.text_match_mode, &config.required, &config.excluded)?;
    if !config.query.is_empty() {
        crate::music::query(&config.query)?;
    }
    if config
        .interval_minutes
        .is_some_and(|minutes| !(5..=525600).contains(&minutes))
        || config
            .upgrade_until_score
            .is_some_and(|score| !(1..=100).contains(&score))
    {
        return Err(AppError::new("music_recording_subscription_policy","Choose an interval of 5–525600 minutes and an accepted listing cutoff between 1 and 100."));
    }
    Ok(())
}

pub(super) fn due(
    sub: &MusicRecordingSubscription,
    default_hours: u32,
    at: chrono::DateTime<chrono::Utc>,
) -> bool {
    sub.config.enabled
        && sub
            .last_run
            .as_deref()
            .and_then(|value| chrono::DateTime::parse_from_rfc3339(value).ok())
            .is_none_or(|last| {
                at.signed_duration_since(last).num_minutes()
                    >= i64::from(
                        sub.config
                            .interval_minutes
                            .unwrap_or(default_hours.clamp(1, 8760) * 60),
                    )
            })
}

pub(super) fn canonical(
    endpoint: &str,
    target: &crate::music::recording_acquisition::MusicRecordingAcquisitionTarget,
) -> Result<String> {
    Ok(format!(
        "recording:{}",
        acquisition::fingerprint(&(endpoint, "recording", &target.recording.id))?
    ))
}

impl Engine {
    pub fn music_recording_subscriptions(&self) -> Result<Vec<MusicRecordingSubscription>> {
        let mut subscriptions: Vec<MusicRecordingSubscription> = self.db.list(SUBSCRIPTIONS)?;
        subscriptions.sort_by(|a, b| {
            a.created_at
                .cmp(&b.created_at)
                .then_with(|| a.id.cmp(&b.id))
        });
        Ok(subscriptions)
    }
    pub fn save_music_recording_subscription(
        &self,
        mut request: MusicRecordingSubscriptionRequest,
    ) -> Result<MusicRecordingSubscription> {
        request.config.query = request.config.query.trim().to_owned();
        validate(&request.config)?;
        let _configuration = lock(&self.server_config_gate)?;
        let target = recording_acquisition::load_target(self, &request.target_id)?;
        let endpoint = recording_acquisition::target_endpoint(self, &request.target_id)?;
        if request.config.enabled && request.config.downloader_id.is_some() {
            self.resolve_downloader(request.config.downloader_id.as_deref())?;
        }
        let canonical = canonical(&endpoint, &target)?;
        if request.id.as_ref().is_some_and(|id| id != &canonical) {
            return Err(changed());
        }
        let subscription = self.db.write_once(|tx| {
            let previous: Option<MusicRecordingSubscription> = tx.get(SUBSCRIPTIONS, &canonical)?;
            let (created_at, activation) =
                match (&previous, &request.id, &request.expected_revision) {
                    (Some(previous), Some(_), Some(expected))
                        if previous.revision == *expected
                            && previous.target.id == request.target_id =>
                    {
                        (previous.created_at.clone(), previous.activation.clone())
                    }
                    (None, None, None) => (now(), id()),
                    (Some(_), None, _) => {
                        return Err(AppError::new(
                            "music_recording_subscription_duplicate",
                            "This recording is already subscribed. Edit its existing subscription.",
                        ))
                    }
                    _ => return Err(changed()),
                };
            let subscription = MusicRecordingSubscription {
                id: canonical.clone(),
                revision: id(),
                activation,
                target: target.clone(),
                config: request.config.clone(),
                created_at,
                last_run: previous.as_ref().and_then(|sub| sub.last_run.clone()),
                last_error: None,
                best_accepted: previous.and_then(|sub| sub.best_accepted),
            };
            write_document(tx, SUBSCRIPTIONS, &subscription.id, &subscription)?;
            Ok(subscription)
        })?;
        if let Some((_, flag)) =
            lock(&self.music_recording_subscription_searches)?.get(&subscription.id)
        {
            flag.store(true, Ordering::Relaxed);
        }
        self.emit(
            "music_recording_subscriptions",
            "Recording subscription saved",
        );
        Ok(subscription)
    }
    pub fn delete_music_recording_subscription(
        &self,
        id: &str,
        expected_revision: &str,
    ) -> Result<()> {
        self.db.write_once(|tx| {
            let sub: MusicRecordingSubscription = tx.get(SUBSCRIPTIONS, id)?.ok_or_else(changed)?;
            if sub.revision != expected_revision {
                return Err(changed());
            }
            tx.delete(SUBSCRIPTIONS, id)
        })?;
        if let Some((_, flag)) = lock(&self.music_recording_subscription_searches)?.get(id) {
            flag.store(true, Ordering::Relaxed);
        }
        self.emit(
            "music_recording_subscriptions",
            "Recording subscription removed; download history preserved",
        );
        Ok(())
    }
    pub fn music_recording_subscription_runs(
        &self,
        subscription_id: Option<&str>,
        requested_page: u32,
    ) -> Result<MusicRecordingSubscriptionRunPage> {
        let page = crate::music::page(requested_page)?;
        if subscription_id.is_some_and(|id| id.len() > 128 || id.chars().any(char::is_control)) {
            return Err(changed());
        }
        let mut runs: Vec<MusicRecordingSubscriptionRun> = self.db.list(RUNS)?;
        if let Some(subscription_id) = subscription_id {
            runs.retain(|run| run.subscription_id == subscription_id);
        }
        runs.sort_by(|a, b| {
            b.created_at
                .cmp(&a.created_at)
                .then_with(|| b.id.cmp(&a.id))
        });
        let total = runs.len() as u32;
        let start = ((page - 1) * 25) as usize;
        let items = runs.into_iter().skip(start).take(25).collect();
        Ok(MusicRecordingSubscriptionRunPage {
            items,
            page,
            pages: total.div_ceil(25).max(1),
            total,
        })
    }
    pub(crate) fn recover_music_recording_subscriptions(&self) -> Result<()> {
        self.db.write_once(|tx| {
            let runs: Vec<MusicRecordingSubscriptionRun> = tx.list(RUNS)?;
            for mut run in runs {
                if !matches!(
                    run.state,
                    MusicSubscriptionRunState::Queued | MusicSubscriptionRunState::Running
                ) {
                    continue;
                }
                run.state = MusicSubscriptionRunState::Interrupted;
                run.finished_at = Some(now());
                run.error_code = Some("music_recording_subscription_interrupted".into());
                write_document(tx, RUNS, &run.id, &run)?;
                if let Some(mut job) = tx.get::<Job>("jobs", &run.id)? {
                    job.state = "interrupted".into();
                    job.localized_detail = Some(LocalizedMessage::Interrupted);
                    write_document(tx, "jobs", &job.id, &job)?;
                }
            }
            Ok(())
        })
    }
}
