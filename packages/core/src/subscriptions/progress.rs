//! Subscription episode catalogs and live progress share the automation coverage rules.
use super::activity::{classify_update, record_change, SubscriptionChangeKind};
use crate::{
    automation,
    db::{write_document, Database, WriteTxn},
    models::*,
    service::{id, lock, now},
    AppError, Engine, Result,
};
use chrono::{DateTime, Datelike, NaiveDate, Utc};
use std::collections::BTreeMap;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

fn changed() -> AppError {
    AppError::new(
        "subscription_changed",
        "The subscription changed. Refresh and try again.",
    )
}

fn validate_selection(revisions: &BTreeMap<String, String>) -> Result<()> {
    if revisions.is_empty()
        || revisions.len() > 1000
        || revisions
            .iter()
            .any(|(id, revision)| id.is_empty() || id.len() > 512 || revision.len() > 128)
    {
        return Err(AppError::new(
            "validation",
            "Select up to 1,000 subscriptions.",
        ));
    }
    Ok(())
}

fn delete_subscription_records(tx: &mut WriteTxn, id: &str) -> Result<()> {
    tx.delete("subscriptions", id)?;
    tx.delete("subscription_metadata", id)?;
    tx.delete("subscription_calendar", id)
}
fn cancelled(flag: &AtomicBool) -> Result<()> {
    if flag.load(Ordering::Relaxed) {
        Err(AppError::new(
            "cancelled",
            "Subscription operation cancelled.",
        ))
    } else {
        Ok(())
    }
}
pub(crate) async fn cancellation(flag: &AtomicBool) {
    while !flag.load(Ordering::Relaxed) {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}
fn recent(value: Option<&str>, minutes: i64) -> bool {
    value
        .and_then(|v| DateTime::parse_from_rfc3339(v).ok())
        .is_some_and(|v| (0..minutes).contains(&Utc::now().signed_duration_since(v).num_minutes()))
}
fn usable(metadata: &SubscriptionMetadata) -> bool {
    recent(metadata.refreshed_at.as_deref(), 24 * 60)
        && metadata.error_code.as_deref() != Some("subscription_metadata_decrease")
}
fn future(episode: &SubscriptionEpisode) -> bool {
    episode
        .air_date
        .as_deref()
        .and_then(|v| NaiveDate::parse_from_str(v, "%Y-%m-%d").ok())
        .is_some_and(|v| v > Utc::now().date_naive())
}

fn air_year(date: &str) -> Option<u32> {
    let date = NaiveDate::parse_from_str(date, "%Y-%m-%d").ok()?;
    u32::try_from(date.year()).ok().filter(|year| *year > 0)
}

pub(crate) fn season_air_year<'a>(
    date: &str,
    episode_dates: impl Iterator<Item = (u32, &'a str)>,
) -> Option<u32> {
    air_year(date).or_else(|| {
        episode_dates
            .filter_map(|(number, date)| Some((number, air_year(date)?)))
            .min_by_key(|(number, _)| *number)
            .map(|(_, year)| year)
    })
}

fn subscription_identity_prefix(value: &Subscription) -> String {
    let season = value
        .season
        .map(|n| n.to_string())
        .unwrap_or_else(|| "_".into());
    let group = value.media.episode_group.as_deref().unwrap_or("_");
    format!(
        "sub/identity/{}/{}/{}/{}",
        value.media.kind, value.media.id, season, group
    )
}

pub(super) fn insert_subscription_if_absent(
    tx: &mut WriteTxn,
    value: &Subscription,
) -> Result<bool> {
    if tx.get_raw("subscriptions", &value.id)?.is_some()
        || !tx
            .idx_prefix(subscription_identity_prefix(value))?
            .is_empty()
    {
        return Ok(false);
    }
    write_document(tx, "subscriptions", &value.id, value)?;
    record_change(tx, &value.id, SubscriptionChangeKind::Created)?;
    Ok(true)
}

impl Database {
    /// Interactive creation must never overwrite an existing canonical identity.
    pub(crate) fn create_subscription_if_absent(&self, value: Subscription) -> Result<()> {
        if self.create_subscriptions_if_absent(vec![value])? == 0 {
            return Err(AppError::new(
                "subscription_exists",
                "This title and season are already subscribed. Manage the existing subscription instead.",
            ));
        }
        Ok(())
    }

    pub(crate) fn create_subscriptions_if_absent(
        &self,
        mut values: Vec<Subscription>,
    ) -> Result<usize> {
        for value in &mut values {
            automation::validate_subscription(value)?;
            if value.id != value.media.subscription_key(value.season) || value.revision.is_empty() {
                return Err(changed());
            }
            value.media.episode_order_revision = None;
        }
        self.write(|tx| {
            let mut created = 0;
            for value in &values {
                created += usize::from(insert_subscription_if_absent(tx, value)?);
            }
            Ok(created)
        })
    }

    /// Check the reviewed policy and remove its metadata in the same transaction.
    pub(crate) fn remove_subscription_if_current(&self, value: &Subscription) -> Result<()> {
        self.remove_subscriptions_if_current(std::slice::from_ref(value))
    }

    pub(crate) fn remove_subscriptions_if_current(&self, values: &[Subscription]) -> Result<()> {
        if values.is_empty() {
            return Ok(());
        }
        self.write_once(|tx| {
            for value in values {
                let latest = tx
                    .get::<Subscription>("subscriptions", &value.id)?
                    .ok_or_else(changed)?;
                if latest.revision != value.revision
                    || latest.media.id != value.media.id
                    || latest.media.kind != value.media.kind
                    || latest.season != value.season
                    || !latest.media.same_episode_order(&value.media)
                {
                    return Err(changed());
                }
                delete_subscription_records(tx, &value.id)?;
            }
            Ok(())
        })
    }

    pub(crate) fn store_subscription(
        &self,
        mut value: Subscription,
        expected_revision: Option<&str>,
    ) -> Result<()> {
        self.write_once(|tx| {
            let canonical = value.media.subscription_key(value.season);
            value.media.episode_order_revision = None;
            let key = if value.id.is_empty() {
                canonical.as_str()
            } else {
                value.id.as_str()
            };
            let mut previous = tx.get::<Subscription>("subscriptions", key)?;
            if previous.is_none() && expected_revision.is_none() && key != canonical {
                previous = tx.get::<Subscription>("subscriptions", &canonical)?;
            }
            if let Some(previous) = &previous {
                if expected_revision.is_some_and(|expected| expected != previous.revision) {
                    return Err(changed());
                }
                if previous.media.id != value.media.id
                    || previous.media.kind != value.media.kind
                    || previous.season != value.season
                    || !previous.media.same_episode_order(&value.media)
                {
                    return Err(AppError::new(
                        "subscription_identity",
                        "Create a separate subscription for a different title, season or episode ordering.",
                    ));
                }
                value.last_run.clone_from(&previous.last_run);
                value.id.clone_from(&previous.id);
            } else {
                if expected_revision.is_some() {
                    return Err(changed());
                }
                value.id = canonical;
                value.last_run = None;
            }
            value.revision = id();
            if value.episode_policy != EpisodePolicy::Metadata {
                tx.delete("subscription_metadata", &value.id)?;
            }
            write_document(tx, "subscriptions", &value.id, &value)?;
            let change = match previous {
                Some(previous) => classify_update(previous, &value)?,
                None => Some(SubscriptionChangeKind::Created),
            };
            if let Some(kind) = change {
                record_change(tx, &value.id, kind)?;
            }
            Ok(())
        })
    }
    pub(crate) fn remove_subscription(&self, key: &str) -> Result<()> {
        self.write_once(|tx| delete_subscription_records(tx, key))
    }

    pub(crate) fn set_subscription_enabled(&self, key: &str, enabled: bool) -> Result<bool> {
        self.write(|tx| {
            let Some(mut subscription) = tx.get::<Subscription>("subscriptions", key)? else {
                return Ok(false);
            };
            if subscription.enabled != enabled {
                subscription.enabled = enabled;
                subscription.revision = id();
                write_document(tx, "subscriptions", key, &subscription)?;
                let kind = if enabled {
                    SubscriptionChangeKind::Resumed
                } else {
                    SubscriptionChangeKind::Paused
                };
                record_change(tx, key, kind)?;
            }
            Ok(true)
        })
    }

    pub(crate) fn reset_subscription_progress(&self, key: &str) -> Result<bool> {
        self.write(|tx| {
            let Some(mut subscription) = tx.get::<Subscription>("subscriptions", key)? else {
                return Ok(false);
            };
            let was_paused = !subscription.enabled;
            subscription.enabled = true;
            subscription.last_run = None;
            subscription.revision = id();
            tx.delete("subscription_metadata", key)?;
            tx.delete("subscription_calendar", key)?;
            write_document(tx, "subscriptions", key, &subscription)?;
            if was_paused {
                record_change(tx, key, SubscriptionChangeKind::Resumed)?;
            }
            Ok(true)
        })
    }
    fn commit_subscription_metadata(
        &self,
        sub: &Subscription,
        metadata: &SubscriptionMetadata,
        calendar: Option<&crate::subscriptions::calendar::CalendarSnapshot>,
    ) -> Result<()> {
        self.write_once(|tx| {
            let latest = tx
                .get::<Subscription>("subscriptions", &sub.id)?
                .ok_or_else(changed)?;
            if latest.revision != sub.revision || latest.episode_policy != EpisodePolicy::Metadata {
                return Err(changed());
            }
            write_document(tx, "subscription_metadata", &sub.id, metadata)?;
            if let Some(calendar) = calendar {
                write_document(tx, "subscription_calendar", &sub.id, calendar)?;
            }
            Ok(())
        })
    }

    fn update_subscription_media(&self, sub: &Subscription, media: Media) -> Result<()> {
        self.write_once(|tx| {
            let mut latest = tx
                .get::<Subscription>("subscriptions", &sub.id)?
                .ok_or_else(changed)?;
            if latest.revision != sub.revision {
                return Err(changed());
            }
            latest.media = media;
            write_document(tx, "subscriptions", &sub.id, &latest)
        })
    }
}

impl Engine {
    pub(crate) fn delete_subscriptions(&self, revisions: &BTreeMap<String, String>) -> Result<u32> {
        validate_selection(revisions)?;
        self.db.write_once(|tx| {
            for (key, revision) in revisions {
                let current = tx.get::<Subscription>("subscriptions", key)?;
                if !current.is_some_and(|item| &item.revision == revision) {
                    return Err(changed());
                }
                delete_subscription_records(tx, key)?;
            }
            Ok(())
        })?;
        self.emit("subscriptions", "Subscriptions deleted");
        Ok(revisions.len() as u32)
    }

    pub(crate) fn set_subscriptions_enabled(
        &self,
        revisions: &BTreeMap<String, String>,
        enabled: bool,
    ) -> Result<u32> {
        validate_selection(revisions)?;
        if enabled {
            for (id, revision) in revisions {
                let value = self
                    .db
                    .get::<Subscription>("subscriptions", id)?
                    .filter(|value| &value.revision == revision)
                    .ok_or_else(changed)?;
                if !value.enabled {
                    automation::validate_subscription(&value)?;
                    if value.downloader_id.is_some() {
                        self.resolve_downloader(value.downloader_id.as_deref())?;
                    }
                    self.validate_category(value.category_id.as_deref(), &value.media.kind)?;
                    self.release_rules(&value.quality.rule_groups)?;
                }
            }
        }
        let count = self.db.write_once(|tx| {
            let mut count = 0;
            for (key, revision) in revisions {
                let mut value = tx
                    .get::<Subscription>("subscriptions", key)?
                    .filter(|value| &value.revision == revision)
                    .ok_or_else(changed)?;
                if value.enabled == enabled {
                    continue;
                }
                value.enabled = enabled;
                value.revision = id();
                write_document(tx, "subscriptions", key, &value)?;
                record_change(
                    tx,
                    key,
                    if enabled {
                        SubscriptionChangeKind::Resumed
                    } else {
                        SubscriptionChangeKind::Paused
                    },
                )?;
                count += 1;
            }
            Ok(count)
        })?;
        if count > 0 {
            self.emit("subscriptions", "Subscription status updated");
        }
        Ok(count)
    }

    pub(crate) fn subscription_metadata(
        &self,
        sub: &Subscription,
    ) -> Result<Option<SubscriptionMetadata>> {
        if sub.episode_policy == EpisodePolicy::Metadata {
            self.db.get("subscription_metadata", &sub.id)
        } else {
            Ok(None)
        }
    }
    pub(crate) async fn refresh_episode_catalog(
        &self,
        sub: &Subscription,
        flag: &AtomicBool,
    ) -> Result<SubscriptionMetadata> {
        automation::validate_subscription(sub)?;
        let season_number = sub
            .season
            .filter(|_| sub.episode_policy == EpisodePolicy::Metadata)
            .ok_or_else(|| {
                AppError::new(
                    "subscription_policy",
                    "Enable metadata tracking for a specific TV season first.",
                )
            })?;
        cancelled(flag)?;
        let mut snapshot = self
            .subscription_metadata(sub)?
            .unwrap_or(SubscriptionMetadata {
                subscription_id: sub.id.clone(),
                episodes: vec![],
                season_air_year: None,
                refreshed_at: None,
                attempted_at: now(),
                error_code: None,
            });
        let language = self.settings()?.language;
        let result = async {
            let season = tokio::select! {
                biased;
                _ = cancellation(flag) => return Err(AppError::new("cancelled", "Episode catalog refresh cancelled.")),
                result = self.ordered_season(&sub.media, season_number, &language) => result?,
            };
            let mut episodes = Vec::new();
            for episode in &season.episodes {
                let air_date = if episode.air_date.is_empty() { None } else {
                    NaiveDate::parse_from_str(&episode.air_date, "%Y-%m-%d").map_err(|_| AppError::new("invalid_data", "Invalid episode air date."))?;
                    Some(episode.air_date.clone())
                };
                episodes.push(SubscriptionEpisode { episode: episode.episode, air_date });
            }
            episodes.sort_by_key(|v| v.episode);
            // A transient smaller response must never turn missing episodes into completion.
            if snapshot.episodes.iter().any(|old| !episodes.iter().any(|v| v.episode == old.episode)) {
                return Err(AppError::new("subscription_metadata_decrease", "The episode catalog became smaller. Previous totals are preserved. Refresh again or choose manual episode bounds after checking TMDB."));
            }
            let calendar = crate::subscriptions::calendar::CalendarSnapshot::from_ordered(sub, &season, &language);
            crate::subscriptions::calendar::validate_snapshot(&calendar)?;
            let year = season_air_year(
                &season.air_date,
                season.episodes.iter().map(|episode| (episode.episode, episode.air_date.as_str())),
            );
            Ok((episodes, calendar, year))
        }.await;
        cancelled(flag)?;
        snapshot.attempted_at = now();
        match &result {
            Ok((episodes, _, season_air_year)) => {
                snapshot.episodes = episodes.clone();
                snapshot.season_air_year = *season_air_year;
                snapshot.refreshed_at = Some(now());
                snapshot.error_code = None;
            }
            Err(error) => snapshot.error_code = Some(error.code.clone()),
        }
        self.db.commit_subscription_metadata(
            sub,
            &snapshot,
            result.as_ref().ok().map(|(_, calendar, _)| calendar),
        )?;
        self.emit("subscriptions", "Subscription episode catalog updated");
        result?;
        Ok(snapshot)
    }
    pub async fn refresh_subscription_metadata(&self, key: &str) -> Result<SubscriptionMetadata> {
        let _permit = self
            .automation_gate
            .try_acquire()
            .map_err(|_| AppError::new("busy", "Automation is running."))?;
        let sub = self
            .db
            .get::<Subscription>("subscriptions", key)?
            .ok_or_else(|| AppError::new("not_found", "Subscription not found."))?;
        self.refresh_episode_catalog_job(&sub).await
    }
    async fn refresh_episode_catalog_job(
        &self,
        sub: &Subscription,
    ) -> Result<SubscriptionMetadata> {
        let job = self.job("subscription_metadata", &sub.media.title)?;
        let flag = Arc::new(AtomicBool::new(false));
        lock(&self.cancellations)?.insert(job.id.clone(), flag.clone());
        let result = self.refresh_episode_catalog(sub, &flag).await;
        lock(&self.cancellations)?.remove(&job.id);
        self.finish(job, &result.as_ref().map(|_| ()).map_err(Clone::clone))?;
        result
    }
    pub async fn run_subscription_metadata(&self) -> Result<()> {
        self.refresh_subscription_catalogs(None, false).await
    }

    async fn refresh_subscription_title(&self, sub: &Subscription) -> Result<()> {
        let (provider, language) = self.metadata_provider_snapshot(Some(sub.media.provider))?;
        let mut media = provider
            .details(sub.media.id, &sub.media.kind, &language)
            .await?;
        if media.id != sub.media.id
            || media.kind != sub.media.kind
            || media.provider != sub.media.provider
        {
            return Err(AppError::new(
                "metadata_identity",
                "The returned metadata does not match the subscription.",
            ));
        }
        media.episode_group = sub.media.episode_group.clone();
        media.episode_order_revision = sub.media.episode_order_revision.clone();
        media.imdb_id = media.imdb_id.or_else(|| sub.media.imdb_id.clone());
        media.facts.tvdb_id = media.facts.tvdb_id.or(sub.media.facts.tvdb_id);
        self.db.update_subscription_media(sub, media)?;
        self.emit("subscriptions", "Subscription metadata refreshed");
        Ok(())
    }

    pub(super) async fn resolve_library_ids(
        &self,
        sub: &Subscription,
        flag: &AtomicBool,
    ) -> Result<Option<Subscription>> {
        let needs_imdb = sub.media.imdb_id.is_none();
        let needs_tvdb = sub.media.kind == "tv" && sub.media.facts.tvdb_id.is_none();
        if sub.media.provider != MetadataProviderKind::Tmdb || !(needs_imdb || needs_tvdb) {
            return Ok(None);
        }
        let missing_id = |media: &Media| {
            let missing = match media.provider {
                MetadataProviderKind::Imdb => needs_imdb,
                MetadataProviderKind::Tvdb => needs_tvdb,
                _ => false,
            };
            missing && media.kind == sub.media.kind && media.same_episode_order(&sub.media)
        };
        let local = self.db.list::<LibraryItem>("library")?.iter().any(|item| {
            item.availability == LibraryAvailability::Present && missing_id(&item.media)
        });
        if !local && !self.has_remote_library_identity(missing_id)? {
            return Ok(None);
        }

        let lookup = async {
            let (provider, language) = self.metadata_provider_snapshot(Some(sub.media.provider))?;
            provider
                .details(sub.media.id, &sub.media.kind, &language)
                .await
        };
        let result = tokio::select! {
            biased;
            _ = cancellation(flag) => return Err(AppError::new("cancelled", "Subscription search cancelled.")),
            result = lookup => result,
        };
        let media = match result {
            Ok(media)
                if media.id == sub.media.id
                    && media.provider == sub.media.provider
                    && media.kind == sub.media.kind =>
            {
                media
            }
            Ok(_) => return Ok(None),
            Err(error) => {
                tracing::debug!(code=%error.code, "Could not resolve the subscription's external IDs");
                return Ok(None);
            }
        };
        if !(needs_imdb && media.imdb_id.is_some() || needs_tvdb && media.facts.tvdb_id.is_some()) {
            return Ok(None);
        }
        cancelled(flag)?;
        let mut resolved = sub.clone();
        resolved.media.imdb_id = resolved.media.imdb_id.or(media.imdb_id);
        resolved.media.facts.tvdb_id = resolved.media.facts.tvdb_id.or(media.facts.tvdb_id);
        self.db
            .update_subscription_media(sub, resolved.media.clone())?;
        self.emit("subscriptions", "Subscription metadata refreshed");
        Ok(Some(resolved))
    }

    pub(crate) async fn refresh_subscription_catalogs(
        &self,
        kind: Option<&str>,
        force: bool,
    ) -> Result<()> {
        let _permit = self
            .automation_gate
            .try_acquire()
            .map_err(|_| AppError::new("busy", "Automation is running."))?;
        for sub in self.subscriptions()? {
            if (!force && !sub.enabled) || kind.is_some_and(|kind| sub.media.kind != kind) {
                continue;
            }
            if force {
                if let Err(error) = self.refresh_subscription_title(&sub).await {
                    tracing::warn!(code=%error.code, "Subscription title refresh failed");
                }
            }
            if sub.episode_policy != EpisodePolicy::Metadata {
                continue;
            }
            if !force
                && self.subscription_metadata(&sub)?.is_some_and(|v| {
                    recent(
                        Some(&v.attempted_at),
                        if v.error_code.is_some() { 5 } else { 60 },
                    )
                })
            {
                continue;
            }
            if let Err(error) = self.refresh_episode_catalog_job(&sub).await {
                tracing::warn!(code=%error.code, "Subscription episode catalog refresh failed");
            }
        }
        Ok(())
    }
    pub(crate) async fn prepare_subscription(
        &self,
        sub: &Subscription,
        flag: &AtomicBool,
    ) -> Result<Option<SubscriptionMetadata>> {
        cancelled(flag)?;
        if sub.episode_policy != EpisodePolicy::Metadata {
            return Ok(None);
        }
        let mut snapshot = self.subscription_metadata(sub)?;
        let due = snapshot.as_ref().is_none_or(|v| {
            !recent(
                Some(&v.attempted_at),
                if v.error_code.is_some() { 5 } else { 60 },
            )
        });
        if due {
            match self.refresh_episode_catalog(sub, flag).await {
                Ok(value) => snapshot = Some(value),
                Err(error) if error.code != "cancelled" && error.code != "subscription_changed" => {
                    snapshot = self.subscription_metadata(sub)?;
                    if !snapshot.as_ref().is_some_and(usable) {
                        return Err(error);
                    }
                }
                Err(error) => return Err(error),
            }
        }
        let snapshot = snapshot.filter(usable).ok_or_else(|| {
            AppError::new(
                "subscription_metadata_stale",
                "Refresh the subscription episode catalog before searching.",
            )
        })?;
        Ok(Some(snapshot))
    }
    pub async fn subscription_progress(&self) -> Result<Vec<SubscriptionProgress>> {
        let mut result = Vec::new();
        for sub in self.subscriptions()? {
            let metadata = self.subscription_metadata(&sub)?;
            let coverage = self.acquisition_coverage(&sub).await;
            let mut progress = progress(
                &sub,
                metadata,
                coverage.as_ref().map(Vec::as_slice).unwrap_or_default(),
            );
            if let Err(error) = coverage {
                progress.error_code = Some(error.code);
                progress.state = SubscriptionProgressState::Review;
            }
            result.push(progress);
        }
        Ok(result)
    }
    pub(crate) async fn subscription_needs_search(
        &self,
        sub: &Subscription,
        metadata: Option<&SubscriptionMetadata>,
    ) -> Result<bool> {
        let records = self.acquisition_coverage(sub).await?;
        if sub.episode_policy == EpisodePolicy::Manual {
            return Ok(!automation::subscription_done(sub, &records));
        }
        let status = progress(sub, metadata.cloned(), &records);
        Ok(matches!(
            status.state,
            SubscriptionProgressState::Searching | SubscriptionProgressState::Upgrading
        ) || (status.state == SubscriptionProgressState::Review
            && status.error_code.is_none()
            && (!status.missing_episodes.is_empty() || !status.upgrade_episodes.is_empty())))
    }
}

pub(crate) fn tracked_scope(
    sub: &Subscription,
    metadata: Option<&SubscriptionMetadata>,
    recognition: &ReleaseRecognition,
) -> Option<AcquisitionScope> {
    let season_year = metadata
        .filter(|snapshot| sub.season.is_some() && usable(snapshot))
        .and_then(|snapshot| {
            snapshot.season_air_year.or_else(|| {
                season_air_year(
                    "",
                    snapshot.episodes.iter().filter_map(|episode| {
                        Some((episode.episode, episode.air_date.as_deref()?))
                    }),
                )
            })
        });
    let scope = automation::scope_with_season_year(sub, recognition, season_year)?;
    if sub.quality.full_season_upgrades {
        return super::packs::full_scope(sub, metadata, &scope);
    }
    if sub.episode_policy == EpisodePolicy::Manual {
        return Some(scope);
    }
    let episodes: Vec<_> = metadata?
        .episodes
        .iter()
        .filter(|v| v.episode >= sub.start_episode && !future(v))
        .map(|v| v.episode)
        .collect();
    match scope {
        AcquisitionScope::Season { season } if !episodes.is_empty() => {
            Some(AcquisitionScope::Episodes { season, episodes })
        }
        AcquisitionScope::Episodes {
            season,
            episodes: requested,
        } if requested.iter().all(|v| episodes.contains(v)) => Some(AcquisitionScope::Episodes {
            season,
            episodes: requested,
        }),
        _ => None,
    }
}
// A pack acquired before a later episode was announced/aired cannot claim that new episode.
pub(crate) fn bound_pack_coverage(
    sub: &Subscription,
    metadata: &SubscriptionMetadata,
    records: &mut Vec<SubscriptionAcquisition>,
) {
    if sub.episode_policy != EpisodePolicy::Metadata {
        return;
    }
    let mut reviews = Vec::new();
    for record in records.iter_mut() {
        if !automation::relevant_acquisition(sub, record) {
            continue;
        }
        if let AcquisitionScope::Season { season } = record.scope {
            if sub.season != Some(season) {
                continue;
            }
            let acquired_date = DateTime::parse_from_rfc3339(&record.created_at)
                .ok()
                .map(|v| v.date_naive());
            let unknown: Vec<_> = metadata
                .episodes
                .iter()
                .filter(|v| {
                    v.episode >= sub.start_episode
                        && (v.air_date.is_none() || acquired_date.is_none())
                })
                .map(|v| v.episode)
                .collect();
            if !unknown.is_empty()
                && matches!(
                    record.state,
                    AcquisitionState::Submitted
                        | AcquisitionState::Pending
                        | AcquisitionState::Uncertain
                )
            {
                let mut review = record.clone();
                review.id = format!("pack-review:{}", record.id);
                review.scope = AcquisitionScope::Episodes {
                    season,
                    episodes: unknown,
                };
                review.state = AcquisitionState::Uncertain;
                review.error_code = Some("subscription_pack_review".into());
                reviews.push(review);
            }
            let episodes = metadata
                .episodes
                .iter()
                .filter(|v| {
                    v.air_date
                        .as_deref()
                        .and_then(|v| NaiveDate::parse_from_str(v, "%Y-%m-%d").ok())
                        .zip(acquired_date)
                        .is_some_and(|(air, acquired)| air <= acquired)
                })
                .map(|v| v.episode)
                .collect();
            record.scope = AcquisitionScope::Episodes { season, episodes };
        }
    }
    records.extend(reviews);
}
fn targets(
    sub: &Subscription,
    metadata: Option<&SubscriptionMetadata>,
    records: &[SubscriptionAcquisition],
) -> Vec<AcquisitionScope> {
    if sub.media.kind == "movie" {
        return vec![AcquisitionScope::Movie];
    }
    if let Some(season) = sub.season {
        let numbers: Vec<u32> = if sub.episode_policy == EpisodePolicy::Metadata {
            metadata
                .into_iter()
                .flat_map(|v| &v.episodes)
                .filter(|v| v.episode >= sub.start_episode)
                .map(|v| v.episode)
                .collect()
        } else if let Some(end) = sub.end_episode {
            (sub.start_episode..=end).collect()
        } else {
            vec![]
        };
        if !numbers.is_empty() {
            return numbers
                .into_iter()
                .map(|episode| AcquisitionScope::Episodes {
                    season,
                    episodes: vec![episode],
                })
                .collect();
        }
    }
    // Without a bound, show observed coverage, while keeping the subscription open.
    let mut observed = std::collections::BTreeSet::new();
    for record in records {
        if let AcquisitionScope::Episodes { season, episodes } = &record.scope {
            if sub.season.is_none_or(|v| v == *season) {
                for episode in episodes.iter().filter(|v| {
                    **v >= sub.start_episode && sub.end_episode.is_none_or(|end| **v <= end)
                }) {
                    observed.insert((*season, *episode));
                }
            }
        }
    }
    observed
        .into_iter()
        .map(|(season, episode)| AcquisitionScope::Episodes {
            season,
            episodes: vec![episode],
        })
        .collect()
}
fn episode(scope: &AcquisitionScope) -> Option<u32> {
    if let AcquisitionScope::Episodes { episodes, .. } = scope {
        episodes.first().copied()
    } else {
        None
    }
}
pub(super) fn progress(
    sub: &Subscription,
    metadata: Option<SubscriptionMetadata>,
    records: &[SubscriptionAcquisition],
) -> SubscriptionProgress {
    let relevant: Vec<_> = records
        .iter()
        .filter(|v| automation::relevant_acquisition(sub, v))
        .filter(|v| v.scope != AcquisitionScope::Legacy)
        .cloned()
        .collect();
    let targets = targets(sub, metadata.as_ref(), &relevant);
    let total = if sub.media.kind == "movie"
        || (sub.season.is_some()
            && (sub.end_episode.is_some()
                || (sub.episode_policy == EpisodePolicy::Metadata
                    && metadata.as_ref().is_some_and(|v| !v.episodes.is_empty()))))
    {
        Some(targets.len() as u32)
    } else {
        None
    };
    let upcoming: Vec<_> = metadata
        .iter()
        .flat_map(|v| &v.episodes)
        .filter(|v| v.episode >= sub.start_episode && future(v))
        .map(|v| v.episode)
        .collect();
    let mut status = SubscriptionProgress {
        subscription_id: sub.id.clone(),
        state: SubscriptionProgressState::Searching,
        total,
        acquired: 0,
        available: 0,
        missing_episodes: vec![],
        upgrade_episodes: vec![],
        upcoming_episodes: upcoming,
        checked_at: now(),
        error_code: metadata.as_ref().and_then(|v| v.error_code.clone()),
        metadata,
    };
    let metadata_unusable = sub.episode_policy == EpisodePolicy::Metadata
        && !status.metadata.as_ref().is_some_and(usable);
    if metadata_unusable {
        status
            .error_code
            .get_or_insert("subscription_metadata_stale".into());
    }
    let mut due_missing = false;
    let mut upgrading = false;
    let mut available_ready = 0;
    let mut review = records.iter().any(|v| {
        v.scope == AcquisitionScope::Legacy
            && automation::relevant_acquisition(sub, v)
            && matches!(
                v.state,
                AcquisitionState::Submitted
                    | AcquisitionState::Pending
                    | AcquisitionState::Uncertain
            )
    });
    for target in &targets {
        let covered: Vec<_> = relevant
            .iter()
            .filter(|v| automation::covers(&v.scope, target))
            .collect();
        if covered
            .iter()
            .any(|v| v.error_code.as_deref() == Some("subscription_pack_review"))
        {
            status.error_code = Some("subscription_pack_review".into());
        }
        review |= covered.iter().any(|v| {
            matches!(
                v.state,
                AcquisitionState::Pending | AcquisitionState::Uncertain
            )
        });
        let accepted: Vec<_> = covered
            .into_iter()
            .filter(|v| v.state == AcquisitionState::Submitted)
            .collect();
        let acquired = !accepted.is_empty();
        let available = accepted
            .iter()
            .any(|v| v.id.starts_with("library:") || v.id.starts_with("server:"));
        if accepted.iter().any(|v| {
            (v.id.starts_with("library:") || v.id.starts_with("server:"))
                && (!sub.quality.allow_upgrades
                    || (sub.quality.upgrade_until > 0
                        && v.recognition.resolution >= sub.quality.upgrade_until))
        }) {
            available_ready += 1;
        }
        status.acquired += u32::from(acquired);
        status.available += u32::from(available);
        if !acquired {
            if let Some(number) = episode(target) {
                status.missing_episodes.push(number);
            }
            due_missing |= !episode(target).is_some_and(|v| status.upcoming_episodes.contains(&v));
        }
        if acquired
            && sub.quality.allow_upgrades
            && (sub.quality.upgrade_until == 0
                || !accepted
                    .iter()
                    .any(|v| v.recognition.resolution >= sub.quality.upgrade_until))
        {
            upgrading = true;
            if let Some(number) = episode(target) {
                status.upgrade_episodes.push(number);
            }
        }
    }
    status.state = if review
        || metadata_unusable
        || status.error_code.as_deref().is_some_and(|v| {
            v == "subscription_metadata_decrease" || v == "subscription_metadata_stale"
        }) {
        SubscriptionProgressState::Review
    } else if due_missing {
        SubscriptionProgressState::Searching
    } else if upgrading {
        SubscriptionProgressState::Upgrading
    } else if !status.upcoming_episodes.is_empty() || targets.is_empty() {
        SubscriptionProgressState::Waiting
    } else if status.total.is_some_and(|v| v > 0 && available_ready == v) {
        SubscriptionProgressState::Complete
    } else if available_ready < status.acquired {
        SubscriptionProgressState::Downloading
    } else {
        SubscriptionProgressState::Searching
    };
    status
}
