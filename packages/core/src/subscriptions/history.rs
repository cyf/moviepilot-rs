//! Completion, notifications and event snapshots commit together; history never deletes media.
use super::activity::{record_change, SubscriptionChangeKind};
use crate::{
    db::{insert_event, record_payload, write_document, Database, WriteTxn},
    models::*,
    service::{id, lock, now},
    AppError, Engine, Result,
};

fn changed() -> AppError {
    AppError::new(
        "subscription_changed",
        "The subscription changed. Reload before archiving.",
    )
}
fn incomplete() -> AppError {
    AppError::new(
        "subscription_incomplete",
        "The selected scope is not complete, needs review, or has no fixed episode total.",
    )
}
fn ready(
    sub: &Subscription,
    progress: &SubscriptionProgress,
    basis: SubscriptionCompletionBasis,
) -> bool {
    if progress.error_code.is_some()
        || !progress
            .total
            .is_some_and(|total| total > 0 && progress.acquired == total)
        || !progress.upcoming_episodes.is_empty()
        || !progress.upgrade_episodes.is_empty()
        || !matches!(
            progress.state,
            SubscriptionProgressState::Downloading | SubscriptionProgressState::Complete
        )
        || sub.quality.allow_upgrades && sub.quality.upgrade_until == 0
    {
        return false;
    }
    basis == SubscriptionCompletionBasis::Acquired
        || progress.state == SubscriptionProgressState::Complete
}

fn enqueue_completion_notification(tx: &mut WriteTxn, notification: &Notification) -> Result<()> {
    let language = tx
        .get::<Settings>("settings", "main")?
        .map(|settings| settings.language)
        .unwrap_or_else(|| "en".into());
    let language = if matches!(language.as_str(), "zh" | "zh-Hans") {
        "zh-Hans"
    } else {
        "en"
    };
    write_document(tx, "notifications", &notification.id, notification)?;
    for channel in tx.list::<NotificationChannel>("notification_channels")? {
        if channel.config.enabled && channel.config.levels.contains(&notification.level) {
            let delivery = NotificationDelivery {
                id: id(),
                notification_id: notification.id.clone(),
                channel_id: channel.config.id.clone(),
                channel_name: channel.config.name.clone(),
                channel_revision: channel.revision,
                language: language.into(),
                state: NotificationDeliveryState::Pending,
                attempts: 0,
                error_code: None,
                next_attempt_at: now(),
                created_at: now(),
                updated_at: now(),
            };
            write_document(tx, "notification_deliveries", &delivery.id, &delivery)?;
        }
    }
    Ok(())
}

impl Database {
    fn complete_subscription(&self, record: &SubscriptionHistory) -> Result<()> {
        self.write_once(|tx| {
            let sub = &record.subscription;
            let latest = tx
                .get::<Subscription>("subscriptions", &sub.id)?
                .ok_or_else(changed)?;
            if latest.revision != sub.revision {
                return Err(changed());
            }
            // A calendar refresh may also publish automation metadata. Do not archive an older scope.
            if sub.episode_policy == EpisodePolicy::Metadata {
                let metadata = tx.get::<SubscriptionMetadata>("subscription_metadata", &sub.id)?;
                if metadata
                    .as_ref()
                    .map(serde_json::to_value)
                    .transpose()?
                    != record
                        .progress
                        .metadata
                        .as_ref()
                        .map(serde_json::to_value)
                        .transpose()?
                {
                    return Err(changed());
                }
            }
            write_document(tx, "subscription_history", &record.id, record)?;
            let event_id = format!("subscription_completed:{}", record.id);
            insert_event(
                tx,
                &event_id,
                WorkflowEventKind::SubscriptionCompleted,
                &record.id,
                &sub.media.title,
            )?;
            // Release URLs, provider credentials, query text and account settings are not event data.
            record_payload(
                tx,
                &event_id,
                &serde_json::json!({
                    "subscription": {"id":sub.id,"media":sub.media,"season":sub.season,"start_episode":sub.start_episode,"end_episode":sub.end_episode,"episode_policy":sub.episode_policy,"quality":sub.quality},
                    "completion": {"id":record.id,"basis":record.basis,"total":record.progress.total,"acquired":record.progress.acquired,"available":record.progress.available,"completed_at":record.completed_at}
                }),
            )?;
            enqueue_completion_notification(
                tx,
                &Notification {
                    id: format!("subscription-completed:{}", record.id),
                    level: "success".into(),
                    message: format!("Subscription completed and archived: {}", sub.media.title),
                    artwork: crate::notifications::catalog_artwork(sub.media.poster.as_deref()),
                    localized_message: Some(LocalizedMessage::SubscriptionCompleted {
                        title: sub.media.title.clone(),
                    }),
                    created_at: record.completed_at.clone(),
                },
            )?;
            tx.delete("subscriptions", &sub.id)?;
            tx.delete("subscription_metadata", &sub.id)?;
            tx.delete("subscription_calendar", &sub.id)?;
            Ok(())
        })
    }

    fn restore_subscription_history(&self, key: &str) -> Result<Subscription> {
        self.write_once(|tx| {
            let mut record = tx
                .get::<SubscriptionHistory>("subscription_history", key)?
                .ok_or_else(|| AppError::new("not_found", "Completion history not found."))?;
            if tx
                .get_raw("subscriptions", &record.subscription.id)?
                .is_some()
                || record.restored_at.is_some()
            {
                return Err(AppError::new(
                    "subscription_restore_conflict",
                    "This history was already restored or the title and season are already subscribed.",
                ));
            }
            let mut sub = record.subscription.clone();
            sub.revision = id();
            sub.enabled = false;
            sub.last_run = None;
            crate::automation::validate_subscription(&sub)?;
            record.restored_at = Some(now());
            write_document(tx, "subscriptions", &sub.id, &sub)?;
            record_change(tx, &sub.id, SubscriptionChangeKind::Restored)?;
            write_document(tx, "subscription_history", key, &record)?;
            Ok(sub)
        })
    }
}

impl Engine {
    fn completion_permits(&self) -> Result<Vec<tokio::sync::SemaphorePermit<'_>>> {
        [
            &*self.automation_gate,
            &self.download_gate,
            &*self.organization_gate,
            &*self.server_sync_gate,
        ]
        .into_iter()
        .map(|gate| {
            gate.try_acquire().map_err(|_| {
                AppError::new(
                    "busy",
                    "A library, download or subscription operation is running.",
                )
            })
        })
        .collect()
    }

    async fn complete_subscription_snapshot(
        &self,
        sub: &Subscription,
        basis: SubscriptionCompletionBasis,
    ) -> Result<SubscriptionHistory> {
        let settings = serde_json::to_value(self.settings()?)?;
        let server_context = {
            let _config = lock(&self.server_config_gate)?;
            self.server_coverage_key()?
        };
        let metadata = self.subscription_metadata(sub)?;
        let coverage = self.acquisition_coverage(sub).await?;
        let progress = super::progress::progress(sub, metadata, &coverage);
        if !ready(sub, &progress, basis) {
            return Err(incomplete());
        }
        let record = SubscriptionHistory {
            id: id(),
            subscription: sub.clone(),
            progress,
            basis,
            completed_at: now(),
            restored_at: None,
        };
        {
            let _config = lock(&self.server_config_gate)?;
            if serde_json::to_value(self.settings()?)? != settings
                || self.server_coverage_key()? != server_context
            {
                return Err(changed());
            }
            self.db.complete_subscription(&record)?;
        }
        self.emit("subscriptions", "Subscription completed and archived");
        self.emit(
            "notifications",
            "Subscription completion notification queued",
        );
        if let Err(error) = self.follow_next_season(&record.subscription).await {
            tracing::warn!(code=%error.code, "Next-season follow deferred after archive");
        }
        Ok(record)
    }

    pub async fn complete_subscription(
        &self,
        key: &str,
        revision: &str,
        basis: SubscriptionCompletionBasis,
    ) -> Result<SubscriptionHistory> {
        let _permits = self.completion_permits()?;
        let sub = self
            .db
            .get::<Subscription>("subscriptions", key)?
            .filter(|sub| sub.revision == revision && !revision.is_empty())
            .ok_or_else(changed)?;
        self.complete_subscription_snapshot(&sub, basis).await
    }

    /// Create the next TMDB season subscription when a season-scoped title opts in.
    pub(crate) async fn follow_next_season(
        &self,
        sub: &Subscription,
    ) -> Result<Option<Subscription>> {
        if !sub.follow_new_seasons || sub.media.kind != "tv" {
            return Ok(None);
        }
        sub.media.require_tmdb()?;
        let Some(season) = sub.season.filter(|season| (1..99).contains(season)) else {
            return Ok(None);
        };
        let next = season + 1;
        let next_id = sub.media.subscription_key(Some(next));
        if self
            .db
            .get::<Subscription>("subscriptions", &next_id)?
            .is_some()
        {
            return Ok(None);
        }
        let (provider, language) = self.metadata_provider_snapshot(None)?;
        let details = provider.rich_details(sub.media.id, "tv", &language).await?;
        if !details
            .seasons
            .iter()
            .any(|summary| summary.season == next && summary.episode_count > 0)
        {
            return Ok(None);
        }
        let mut next_sub = sub.clone();
        next_sub.id = next_id;
        next_sub.revision = id();
        next_sub.season = Some(next);
        next_sub.start_episode = 1;
        next_sub.end_episode = None;
        next_sub.enabled = true;
        next_sub.last_run = None;
        match self.db.create_subscription_if_absent(next_sub.clone()) {
            Ok(()) => {
                self.emit("subscriptions", "Next season subscription created");
                Ok(Some(next_sub))
            }
            Err(error) if error.code == "subscription_exists" => Ok(None),
            Err(error) => Err(error),
        }
    }

    pub async fn reconcile_season_follows(&self) -> Result<u32> {
        let mut created = 0;
        for sub in self.subscriptions()? {
            if !sub.enabled || !sub.follow_new_seasons {
                continue;
            }
            let metadata = self.subscription_metadata(&sub)?;
            let coverage = self.acquisition_coverage(&sub).await?;
            let progress = super::progress::progress(&sub, metadata, &coverage);
            if progress.error_code.is_some()
                || progress.state != SubscriptionProgressState::Complete
                || !progress
                    .total
                    .is_some_and(|total| total > 0 && progress.acquired == total)
            {
                continue;
            }
            match self.follow_next_season(&sub).await {
                Ok(Some(_)) => created += 1,
                Ok(None) => {}
                Err(error) => {
                    tracing::warn!(code=%error.code, "Next-season follow deferred")
                }
            }
        }
        Ok(created)
    }

    pub async fn reconcile_subscription_completions(&self) -> Result<u32> {
        let _permits = self.completion_permits()?;
        let mut completed = 0;
        for sub in self.subscriptions()? {
            if !sub.enabled {
                continue;
            }
            let basis = match sub.completion_policy {
                SubscriptionCompletionPolicy::KeepWatching => continue,
                SubscriptionCompletionPolicy::ArchiveAcquired => {
                    SubscriptionCompletionBasis::Acquired
                }
                SubscriptionCompletionPolicy::ArchiveAvailable => {
                    SubscriptionCompletionBasis::Available
                }
            };
            match self.complete_subscription_snapshot(&sub, basis).await {
                Ok(_) => completed += 1,
                Err(error)
                    if error.code == "subscription_incomplete"
                        || error.code == "subscription_changed" => {}
                Err(error) => {
                    tracing::warn!(code=%error.code, "Subscription completion deferred; active subscription preserved")
                }
            }
        }
        let _ = self.reconcile_season_follows().await;
        Ok(completed)
    }

    pub fn subscription_history(
        &self,
        request: &SubscriptionHistoryRequest,
    ) -> Result<SubscriptionHistoryPage> {
        self.subscription_history_page(request, 30)
    }

    pub(crate) fn subscription_history_page(
        &self,
        request: &SubscriptionHistoryRequest,
        count: u32,
    ) -> Result<SubscriptionHistoryPage> {
        if !(1..=1_000_000).contains(&request.page)
            || request.query.len() > 160
            || request.query.chars().any(char::is_control)
            || request
                .media_kind
                .as_ref()
                .is_some_and(|kind| !["movie", "tv"].contains(&kind.as_str()))
        {
            return Err(AppError::new(
                "validation",
                "Select a valid history page, media type and search (up to 160 bytes).",
            ));
        }
        let kind = request.media_kind.as_deref();
        let query = request.query.trim().to_lowercase();
        let mut items = self
            .db
            .list::<SubscriptionHistory>("subscription_history")?;
        items.retain(|record| {
            kind.is_none_or(|kind| record.subscription.media.kind == kind)
                && (query.is_empty()
                    || record
                        .subscription
                        .media
                        .title
                        .to_lowercase()
                        .contains(&query))
        });
        items.sort_by(|left, right| {
            right
                .completed_at
                .cmp(&left.completed_at)
                .then(right.id.cmp(&left.id))
        });
        let total = items.len() as u32;
        let start = (request.page as usize - 1).saturating_mul(count as usize);
        let items = items.into_iter().skip(start).take(count as usize).collect();
        Ok(SubscriptionHistoryPage {
            items,
            total,
            page: request.page,
            pages: total.div_ceil(count).max(1),
        })
    }
    pub fn restore_subscription_history(&self, key: &str) -> Result<Subscription> {
        let sub = self.db.restore_subscription_history(key)?;
        self.emit("subscriptions", "Subscription restored paused");
        Ok(sub)
    }
    pub fn delete_subscription_history(&self, key: &str) -> Result<()> {
        self.db.delete("subscription_history", key)?;
        self.emit("subscriptions", "Subscription completion history deleted");
        Ok(())
    }
}
