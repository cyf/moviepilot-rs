//! Completion, notifications and event snapshots commit together; history never deletes media.
use super::activity::{record_change, SubscriptionChangeKind};
use crate::{
    db::{insert_event, record_payload, write_document, Database, WriteTxn},
    models::*,
    service::{id, lock, now},
    AppError, Engine, Result,
};
use chrono::{DateTime, TimeDelta, Utc};
use serde::{Deserialize, Serialize};

const SEASON_FOLLOWS: &str = "subscription_season_follows";

#[derive(Serialize, Deserialize)]
struct SeasonFollow {
    history_id: String,
    check_after: DateTime<Utc>,
}

fn next_season(sub: &Subscription) -> Option<u32> {
    if !sub.follow_new_seasons
        || sub.media.kind != "tv"
        || sub.media.provider != MetadataProviderKind::Tmdb
    {
        return None;
    }
    sub.season
        .filter(|season| (1..99).contains(season))
        .map(|season| season + 1)
}

fn next_season_subscription(sub: &Subscription, season: u32) -> Subscription {
    let mut next = sub.clone();
    next.id = sub.media.subscription_key(Some(season));
    next.revision = id();
    next.media.episode_order_revision = None;
    next.season = Some(season);
    next.start_episode = 1;
    next.end_episode = None;
    next.enabled = true;
    next.last_run = None;
    if next.quality.full_season_upgrades {
        next.episode_policy = EpisodePolicy::Metadata;
    }
    next
}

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
            if next_season(sub).is_some() {
                tx.put(
                    SEASON_FOLLOWS,
                    &record.id,
                    &SeasonFollow {
                        history_id: record.id.clone(),
                        check_after: Utc::now(),
                    },
                )?;
            }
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
            tx.delete(SEASON_FOLLOWS, key)?;
            Ok(sub)
        })
    }

    fn claim_season_follow(&self, history_id: &str, next: &Subscription) -> Result<bool> {
        let now = Utc::now();
        self.write(|tx| {
            let Some(mut follow) = tx.get::<SeasonFollow>(SEASON_FOLLOWS, history_id)? else {
                return Ok(false);
            };
            if follow.check_after > now {
                return Ok(false);
            }
            if next_season_already_subscribed(tx, next)? {
                tx.delete(SEASON_FOLLOWS, history_id)?;
                return Ok(false);
            }
            follow.check_after = now + TimeDelta::hours(1);
            tx.put(SEASON_FOLLOWS, history_id, &follow)?;
            Ok(true)
        })
    }

    fn publish_season_follow(&self, history_id: &str, next: &Subscription) -> Result<bool> {
        crate::automation::validate_subscription(next)?;
        self.write(|tx| {
            if tx.get_raw(SEASON_FOLLOWS, history_id)?.is_none() {
                return Ok(false);
            }
            let created = !next_season_already_subscribed(tx, next)?
                && super::progress::insert_subscription_if_absent(tx, next)?;
            tx.delete(SEASON_FOLLOWS, history_id)?;
            Ok(created)
        })
    }
}

fn next_season_already_subscribed(tx: &mut WriteTxn, next: &Subscription) -> Result<bool> {
    if tx.get_raw("subscriptions", &next.id)?.is_some() {
        return Ok(true);
    }
    let prefix = format!("hist/media/tv/{}/", next.media.id);
    for (_, id) in tx.idx_prefix(prefix)? {
        let id = std::str::from_utf8(&id)
            .map_err(|_| AppError::new("invalid_data", "Invalid subscription history index."))?;
        if tx
            .get::<SubscriptionHistory>("subscription_history", id)?
            .is_some_and(|record| {
                let completed = record.subscription;
                completed.season == next.season
                    && completed.media.provider == next.media.provider
                    && completed.media.same_episode_order(&next.media)
            })
        {
            return Ok(true);
        }
    }
    Ok(false)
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
        if let Err(error) = self.follow_archived_season(&record).await {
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

    async fn season_is_listed(&self, media: &Media, season: u32) -> Result<bool> {
        if let Some(group) = media.episode_group.as_deref() {
            let details = self
                .media_episode_group(media.id, group, Some(MetadataProviderKind::Tmdb))
                .await?;
            return Ok(details
                .seasons
                .iter()
                .any(|summary| summary.season == season && !summary.episodes.is_empty()));
        }
        let (provider, language) =
            self.metadata_provider_snapshot(Some(MetadataProviderKind::Tmdb))?;
        let details = provider.rich_details(media.id, "tv", &language).await?;
        Ok(details
            .seasons
            .iter()
            .any(|summary| summary.season == season && summary.episode_count > 0))
    }

    async fn follow_archived_season(&self, record: &SubscriptionHistory) -> Result<bool> {
        let sub = &record.subscription;
        let Some(season) = next_season(sub) else {
            return Ok(false);
        };
        let next = next_season_subscription(sub, season);
        let created = self.db.claim_season_follow(&record.id, &next)?
            && self.season_is_listed(&sub.media, season).await?
            && self.db.publish_season_follow(&record.id, &next)?;
        if created {
            self.emit("subscriptions", "Next season subscription created");
        }
        Ok(created)
    }

    async fn follow_active_season(&self, sub: &Subscription, season: u32) -> Result<bool> {
        let next = next_season_subscription(sub, season);
        if self
            .db
            .get::<Subscription>("subscriptions", &next.id)?
            .is_some()
            || !self.season_is_listed(&sub.media, season).await?
        {
            return Ok(false);
        }
        let created = self.db.create_subscriptions_if_absent(vec![next])? != 0;
        if created {
            self.emit("subscriptions", "Next season subscription created");
        }
        Ok(created)
    }

    pub async fn reconcile_season_follows(&self) -> Result<u32> {
        let mut created = 0;
        let now = Utc::now();
        let mut pending = self.db.list::<SeasonFollow>(SEASON_FOLLOWS)?;
        pending.retain(|follow| follow.check_after <= now);
        pending.sort_unstable_by(|a, b| {
            a.check_after
                .cmp(&b.check_after)
                .then(a.history_id.cmp(&b.history_id))
        });
        for follow in pending.into_iter().take(4) {
            let Some(record) = self
                .db
                .get::<SubscriptionHistory>("subscription_history", &follow.history_id)?
            else {
                continue;
            };
            match self.follow_archived_season(&record).await {
                Ok(followed) => created += u32::from(followed),
                Err(error) => {
                    tracing::warn!(code=%error.code, "Archived next-season follow deferred")
                }
            }
        }
        for sub in self.subscriptions()? {
            let Some(season) = next_season(&sub) else {
                continue;
            };
            if !sub.enabled {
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
            match self.follow_active_season(&sub, season).await {
                Ok(followed) => created += u32::from(followed),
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
        if let Err(error) = self.reconcile_season_follows().await {
            tracing::warn!(code=%error.code, "Next-season follow reconciliation deferred");
        }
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
        self.db.write_once(|tx| {
            tx.delete("subscription_history", key)?;
            tx.delete(SEASON_FOLLOWS, key)
        })?;
        self.emit("subscriptions", "Subscription completion history deleted");
        Ok(())
    }
}
