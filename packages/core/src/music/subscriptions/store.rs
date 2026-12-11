use super::*;
use crate::{
    db::write_document,
    models::{Job, LocalizedMessage},
    service::id,
};

pub(crate) fn validate_config(config: &MusicSubscriptionConfig) -> Result<()> {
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
        return Err(AppError::new(
            "music_subscription_policy",
            "Choose an interval of 5–525600 minutes and an upgrade score between 1 and 100.",
        ));
    }
    Ok(())
}

pub(super) fn validate(config: &MusicSubscriptionConfig) -> Result<()> {
    validate_config(config)
}

pub(super) fn due(
    sub: &MusicSubscription,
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

impl Engine {
    pub fn music_subscriptions(&self) -> Result<Vec<MusicSubscription>> {
        let mut subscriptions: Vec<MusicSubscription> = self.db.list(SUBSCRIPTIONS)?;
        subscriptions.sort_by(|a, b| {
            a.created_at
                .cmp(&b.created_at)
                .then_with(|| a.id.cmp(&b.id))
        });
        Ok(subscriptions)
    }

    pub fn save_music_subscription(
        &self,
        request: MusicSubscriptionRequest,
    ) -> Result<MusicSubscription> {
        self.save_music_subscription_inner(request, false)
            .map(|(subscription, _)| subscription)
    }

    pub(crate) fn save_artist_album_subscription(
        &self,
        request: MusicSubscriptionRequest,
    ) -> Result<(MusicSubscription, bool)> {
        self.save_music_subscription_inner(request, true)
    }

    fn save_music_subscription_inner(
        &self,
        mut request: MusicSubscriptionRequest,
        preserve_album: bool,
    ) -> Result<(MusicSubscription, bool)> {
        request.config.query = request.config.query.trim().to_owned();
        validate_config(&request.config)?;
        let target = acquisition::load_target(self, &request.target_id)?;
        let endpoint = acquisition::target_endpoint(self, &request.target_id)?;
        if request.config.enabled && request.config.downloader_id.is_some() {
            self.resolve_downloader(request.config.downloader_id.as_deref())?;
        }
        let canonical = format!(
            "album:{}",
            acquisition::fingerprint(&(&endpoint, &target.album.id, &target.release.id))?
        );
        if request.id.as_ref().is_some_and(|id| id != &canonical) {
            return Err(changed());
        }
        let result = self.db.write_once(|tx| {
            if preserve_album {
                let mut existing: Vec<MusicSubscription> = tx
                    .list(SUBSCRIPTIONS)?
                    .into_iter()
                    .filter(|sub: &MusicSubscription| sub.target.album.id == target.album.id)
                    .collect();
                existing.sort_by(|a, b| {
                    a.created_at
                        .cmp(&b.created_at)
                        .then_with(|| a.id.cmp(&b.id))
                });
                for sub in existing {
                    #[derive(serde::Deserialize)]
                    struct SavedTarget {
                        endpoint: String,
                    }
                    if let Some(saved) = tx.get::<SavedTarget>(
                        "music_acquisition_targets",
                        &sub.target.id,
                    )? {
                        if saved.endpoint == endpoint {
                            // Check and create share one transaction, including concurrent
                            // batches resolving different preferred editions of this album.
                            return Ok((sub, false));
                        }
                    }
                }
            }
            let previous: Option<MusicSubscription> = tx.get(SUBSCRIPTIONS, &canonical)?;
            let created_at = match (&previous, &request.id, &request.expected_revision) {
                (Some(previous), Some(_), Some(expected))
                    if previous.revision == *expected && previous.target.id == request.target_id =>
                {
                    previous.created_at.clone()
                }
                (None, None, None) => now(),
                (Some(_), None, _) => {
                    return Err(AppError::new(
                        "music_subscription_duplicate",
                        "This exact album edition is already subscribed. Edit its existing subscription.",
                    ))
                }
                _ => return Err(changed()),
            };
            let subscription = MusicSubscription {
                id: canonical.clone(),
                revision: id(),
                target: target.clone(),
                config: request.config.clone(),
                created_at,
                last_run: previous.as_ref().and_then(|sub| sub.last_run.clone()),
                last_error: None,
            };
            write_document(tx, SUBSCRIPTIONS, &subscription.id, &subscription)?;
            Ok((subscription, true))
        })?;
        self.emit("music_subscriptions", "Album subscription saved");
        Ok(result)
    }

    pub fn delete_music_subscription(&self, id: &str, expected_revision: &str) -> Result<()> {
        self.db.write_once(|tx| {
            let sub: MusicSubscription = tx.get(SUBSCRIPTIONS, id)?.ok_or_else(changed)?;
            if sub.revision != expected_revision {
                return Err(changed());
            }
            tx.delete(SUBSCRIPTIONS, id)
        })?;
        if let Some((_, flag)) = lock(&self.music_subscription_searches)?.get(id) {
            flag.store(true, Ordering::Relaxed);
        }
        self.emit(
            "music_subscriptions",
            "Album subscription removed; download history preserved",
        );
        Ok(())
    }

    pub fn music_subscription_runs(
        &self,
        subscription_id: Option<&str>,
        requested_page: u32,
    ) -> Result<MusicSubscriptionRunPage> {
        let page = crate::music::page(requested_page)?;
        if subscription_id.is_some_and(|id| id.len() > 128 || id.chars().any(char::is_control)) {
            return Err(changed());
        }
        let mut runs: Vec<MusicSubscriptionRun> = self.db.list(RUNS)?;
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
        Ok(MusicSubscriptionRunPage {
            items,
            page,
            pages: total.div_ceil(25).max(1),
            total,
        })
    }

    pub(crate) fn recover_music_subscriptions(&self) -> Result<()> {
        self.db.write_once(|tx| {
            let runs: Vec<MusicSubscriptionRun> = tx.list(RUNS)?;
            for mut run in runs {
                if !matches!(
                    run.state,
                    MusicSubscriptionRunState::Queued | MusicSubscriptionRunState::Running
                ) {
                    continue;
                }
                run.state = MusicSubscriptionRunState::Interrupted;
                run.finished_at = Some(now());
                run.error_code
                    .replace("music_subscription_interrupted".into());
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
