pub mod activity;
pub mod calendar;
pub mod community;
mod feeds;
pub mod files;
pub mod history;
pub(crate) mod packs;
pub mod progress;
mod search;
pub(crate) use search::ArmedSearchBatch;
pub mod share;
pub(crate) mod sources;
use crate::{
    automation,
    models::*,
    recognize,
    service::{lock, now},
    AppError, Engine, Result,
};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use ts_rs::TS;

#[derive(Debug, Default, Serialize, Deserialize, TS)]
pub struct SubscriptionOrder {
    pub revision: String,
    pub ids: Vec<String>,
}

impl Engine {
    pub(crate) fn subscription_order(&self) -> Result<SubscriptionOrder> {
        Ok(self
            .db
            .get("subscription_order", "main")?
            .unwrap_or_default())
    }

    pub(crate) fn save_subscription_order(
        &self,
        revision: &str,
        ids: Vec<String>,
    ) -> Result<SubscriptionOrder> {
        if ids.len() > 10_000
            || ids.iter().any(|id| id.is_empty() || id.len() > 512)
            || ids.iter().collect::<HashSet<_>>().len() != ids.len()
        {
            return Err(AppError::new(
                "validation",
                "Provide up to 10,000 distinct subscription IDs.",
            ));
        }
        self.db.write_once(|tx| {
            let old: SubscriptionOrder = tx.get("subscription_order", "main")?.unwrap_or_default();
            if old.revision != revision {
                return Err(AppError::new(
                    "source_changed",
                    "The subscription order changed. Reopen the order editor.",
                ));
            }
            for id in &ids {
                if tx.get_raw("subscriptions", id)?.is_none() {
                    return Err(AppError::new(
                        "subscription_changed",
                        "A subscription was removed. Reopen the order editor.",
                    ));
                }
            }
            let order = SubscriptionOrder {
                revision: crate::service::id(),
                ids,
            };
            tx.put("subscription_order", "main", &order)?;
            Ok(order)
        })
    }
}

impl Subscription {
    pub(crate) fn from_tmdb_request(
        mut media: Media,
        season: Option<u32>,
        upgrade: bool,
    ) -> Result<Self> {
        media.episode_order_revision = None;
        let subscription = Self {
            follow_new_seasons: false,
            id: media.subscription_key(season),
            revision: crate::service::id(),
            query: media.title.clone(),
            episode_policy: if media.kind == "tv" {
                EpisodePolicy::Metadata
            } else {
                EpisodePolicy::Manual
            },
            media,
            season,
            min_seeders: 1,
            required: String::new(),
            excluded: String::new(),
            text_match_mode: TextMatchMode::default(),
            interval_minutes: None,
            enabled: true,
            last_run: None,
            source: SubscriptionSource::Search,
            source_policy: SubscriptionSourcePolicy::default(),
            start_episode: 1,
            end_episode: None,
            quality: QualityPolicy {
                allow_upgrades: upgrade,
                ..QualityPolicy::default()
            },
            completion_policy: SubscriptionCompletionPolicy::KeepWatching,
            downloader_id: None,
            search_imdb: false,
            category_id: None,
            custom_words: Vec::new(),
            download_directory: None,
        };
        automation::validate_subscription(&subscription)?;
        Ok(subscription)
    }
}

impl Engine {
    pub(crate) async fn acquisition_coverage(
        &self,
        sub: &Subscription,
    ) -> Result<Vec<SubscriptionAcquisition>> {
        let server_records = self.server_acquisitions(sub).await?;
        self.acquisition_coverage_with_server_records(sub, server_records)
            .await
    }

    async fn acquisition_coverage_with_server_records(
        &self,
        sub: &Subscription,
        server_records: Vec<SubscriptionAcquisition>,
    ) -> Result<Vec<SubscriptionAcquisition>> {
        let mut records = self.db.media_acquisitions(&sub.media.kind, sub.media.id)?;
        records.retain(|record| automation::relevant_acquisition(sub, record));
        records.extend(server_records);
        for item in self.available_library_items(&sub.media).await? {
            let recognition = item.recognition.unwrap_or_else(|| {
                recognize::recognize(
                    std::path::Path::new(&item.path)
                        .file_stem()
                        .and_then(|v| v.to_str())
                        .unwrap_or_default(),
                )
            });
            let scope = if sub.media.kind == "movie" {
                AcquisitionScope::Movie
            } else if let Some(season) = recognition.season {
                if recognition.episodes.is_empty() {
                    continue;
                } else {
                    AcquisitionScope::Episodes {
                        season,
                        episodes: recognition.episodes.clone(),
                    }
                }
            } else {
                continue;
            };
            records.push(SubscriptionAcquisition {
                id: format!("library:{}", item.id),
                subscription_id: sub.id.clone(),
                media_id: sub.media.id,
                media_kind: sub.media.kind.clone(),
                episode_group: sub.media.episode_group.clone(),
                release_id: String::new(),
                release_title: item.media.title,
                scope,
                recognition,
                state: AcquisitionState::Submitted,
                error_code: None,
                created_at: item.added_at,
                download_task_id: None,
            });
        }
        for item in self.available_remote_library_files(&sub.media).await? {
            let recognition = item.recognition;
            let scope = if sub.media.kind == "movie" {
                AcquisitionScope::Movie
            } else if let Some(season) = recognition.season.filter(|_| {
                recognition.season_conflict != Some(true) && !recognition.episodes.is_empty()
            }) {
                AcquisitionScope::Episodes {
                    season,
                    episodes: recognition.episodes.clone(),
                }
            } else {
                continue;
            };
            records.push(SubscriptionAcquisition {
                id: format!("library:remote:{}:{}", item.file.root_id, item.file.path),
                subscription_id: sub.id.clone(),
                media_id: sub.media.id,
                media_kind: sub.media.kind.clone(),
                episode_group: sub.media.episode_group.clone(),
                release_id: String::new(),
                release_title: sub.media.title.clone(),
                scope,
                recognition,
                state: AcquisitionState::Submitted,
                error_code: None,
                created_at: now(),
                download_task_id: None,
            });
        }
        // Include interactive/workflow tasks that have not already been journaled as acquisitions.
        for task in self.db.list::<DownloadTask>("download_tasks")? {
            if crate::downloads::terminal(task.state)
                || !task.media.as_ref().is_some_and(|media| {
                    media.id == sub.media.id
                        && media.provider == sub.media.provider
                        && media.kind == sub.media.kind
                        && media.same_episode_order(&sub.media)
                })
                || records
                    .iter()
                    .any(|record| record.download_task_id.as_deref() == Some(&task.id))
            {
                continue;
            }
            let recognition = if let Some(snapshot) = &task.recognition_rules {
                crate::recognize::words::Words::from_snapshot(snapshot)?
                    .recognize(&task.release_title)?
            } else {
                recognize::recognize(&task.release_title)
            };
            let scope = if sub.media.kind == "movie" {
                AcquisitionScope::Movie
            } else {
                // A prior pack can cover episodes outside its original selection bounds.
                let mut unrestricted = sub.clone();
                unrestricted.season = None;
                unrestricted.start_episode = 1;
                unrestricted.end_episode = None;
                automation::scope(&unrestricted, &recognition).unwrap_or(AcquisitionScope::Legacy)
            };
            let state = crate::downloads::acquisition_state(&task, &scope);
            records.push(SubscriptionAcquisition {
                id: format!("task:{}", task.id),
                subscription_id: sub.id.clone(),
                media_id: sub.media.id,
                media_kind: sub.media.kind.clone(),
                episode_group: sub.media.episode_group.clone(),
                release_id: task.release_id,
                release_title: task.release_title,
                scope,
                recognition,
                state,
                error_code: task.error_code,
                created_at: task.created_at,
                download_task_id: Some(task.id),
            });
        }
        if let Some(metadata) = self.subscription_metadata(sub)? {
            crate::subscriptions::progress::bound_pack_coverage(sub, &metadata, &mut records);
        }
        Ok(records)
    }
    pub fn acquisitions(&self) -> Result<Vec<SubscriptionAcquisition>> {
        self.db.list("subscription_acquisitions")
    }
    pub(crate) fn import_legacy_acquisitions(&self) -> Result<()> {
        for sub in self.subscriptions()? {
            let claim = format!("subscription:{}", sub.id);
            if !self.db.has_claim(&claim)? {
                continue;
            }
            let key = format!("legacy:{}", sub.id);
            if self
                .db
                .get::<SubscriptionAcquisition>("subscription_acquisitions", &key)?
                .is_none()
            {
                self.db.put(
                    "subscription_acquisitions",
                    &key,
                    &SubscriptionAcquisition {
                        id: key.clone(),
                        subscription_id: sub.id,
                        media_id: sub.media.id,
                        media_kind: sub.media.kind,
                        episode_group: sub.media.episode_group,
                        release_id: key.clone(),
                        release_title: sub.media.title,
                        scope: AcquisitionScope::Legacy,
                        recognition: ReleaseRecognition::default(),
                        state: AcquisitionState::Uncertain,
                        error_code: Some("legacy_acquisition".into()),
                        created_at: now(),
                        download_task_id: None,
                    },
                )?;
            }
            self.db.unclaim(&claim)?;
        }
        Ok(())
    }
    pub fn resolve_acquisition(&self, acquisition_id: &str, accepted: bool) -> Result<()> {
        self.resolve_acquisition_with_scope(acquisition_id, accepted, None)
    }
    pub fn resolve_acquisition_with_scope(
        &self,
        acquisition_id: &str,
        accepted: bool,
        scope: Option<AcquisitionScope>,
    ) -> Result<()> {
        let _permit = self
            .automation_gate
            .try_acquire()
            .map_err(|_| AppError::new("busy", "Automation is running."))?;
        let _downloads = self
            .download_gate
            .try_acquire()
            .map_err(|_| AppError::new("busy", "A download operation is running."))?;
        let mut record = self
            .db
            .get::<SubscriptionAcquisition>("subscription_acquisitions", acquisition_id)?
            .ok_or_else(|| AppError::new("not_found", "Acquisition not found."))?;
        if record.state != AcquisitionState::Uncertain {
            return Err(AppError::new(
                "validation",
                "Only uncertain submissions need reconciliation.",
            ));
        }
        if !accepted {
            // User confirmed the downloader does not contain this release. Journal that decision before releasing its claim.
            record.state = AcquisitionState::Ignored;
        } else {
            if record.scope == AcquisitionScope::Legacy {
                record.scope = if record.media_kind == "movie" {
                    AcquisitionScope::Movie
                } else {
                    match scope {
                    Some(AcquisitionScope::Season{season}) if season<=99=>AcquisitionScope::Season{season},
                    Some(AcquisitionScope::Episodes{season,episodes}) if season<=99 && !episodes.is_empty() && episodes.len()<=500 && episodes.iter().all(|ep|*ep>0&&*ep<=999)=>AcquisitionScope::Episodes{season,episodes},
                    _=>return Err(AppError::new("acquisition_scope","Specify the season and episodes present in the downloader for this legacy entry.")),
                }
                };
            }
            record.state = AcquisitionState::Submitted;
        }
        record.error_code = None;
        let mut task = record
            .download_task_id
            .as_deref()
            .map(|id| self.db.get::<DownloadTask>("download_tasks", id))
            .transpose()?
            .flatten();
        if let Some(task) = &mut task {
            task.state = if accepted {
                DownloadTaskState::Untracked
            } else {
                DownloadTaskState::Retired
            };
            task.error_code = None;
        }
        self.db.commit_acquisition_review(&record, task.as_ref())?;
        self.emit("subscriptions", "Acquisition reconciled");
        Ok(())
    }
    async fn open_ended_pack_episodes(
        &self,
        release: &Release,
        season: u32,
        floor: u32,
        words: &crate::recognize::words::Words,
        cancelled: &AtomicBool,
    ) -> Result<Vec<u32>> {
        let cached = lock(&self.releases)?
            .get(&release.guid)
            .cloned()
            .ok_or_else(crate::subscriptions::packs::unverified)?;
        let read = self.read_subscription_pack(&cached.release);
        let bytes = tokio::select! {
            biased;
            _ = progress::cancellation(cancelled) => {
                return Err(AppError::new("cancelled", "Subscription search cancelled."));
            }
            result = read => result?,
        };
        crate::downloads::selection::episodes_at_or_after(&bytes, season, floor, words)
    }
    pub(crate) async fn process_candidates(
        &self,
        sub: &Subscription,
        releases: Vec<Release>,
        cancelled: &AtomicBool,
        rss: Option<sources::RssRun<'_>>,
    ) -> Result<()> {
        if cancelled.load(Ordering::Relaxed) {
            return Err(AppError::new("cancelled", "Subscription search cancelled."));
        }
        let metadata = self.prepare_subscription(sub, cancelled).await?;
        let matcher = automation::subscription_matcher(sub)?;
        let rules = self.release_rules_with_words(&sub.quality.rule_groups, &sub.custom_words)?;
        if releases.is_empty() {
            return Ok(());
        }
        let classification_policy = self.classification_library()?.state.policy;
        let classification = tokio::select! {
            result = self.prepare_classification(Some(&sub.media), &classification_policy, sub.category_id.as_deref()) => result?,
            _ = progress::cancellation(cancelled) => return Err(AppError::new("cancelled", "Subscription classification cancelled.")),
        };
        self.check_classification_revision(&classification.revision)?;
        let mut candidates = Vec::new();
        // Finish evaluating the batch before journaling/submitting any candidate.
        for release in releases {
            if cancelled.load(Ordering::Relaxed) {
                return Err(AppError::new("cancelled", "Subscription search cancelled."));
            }
            if let Some(recognized) = rules.recognize(
                &release,
                classification.media.as_ref(),
                classification.snapshot.as_ref(),
            )? {
                if !matcher.matches_recognized(&release, &recognized)? {
                    continue;
                }
                if let Some(scope) = crate::subscriptions::progress::tracked_scope(
                    sub,
                    metadata.as_ref(),
                    &recognized,
                ) {
                    candidates.push((release, recognized, scope));
                } else if let Some(floor) = automation::open_ended_pack_floor(sub, &recognized) {
                    let Some(season) = recognized.season else {
                        continue;
                    };
                    match self
                        .open_ended_pack_episodes(&release, season, floor, rules.words(), cancelled)
                        .await
                    {
                        Ok(episodes) => candidates.push((
                            release,
                            recognized,
                            AcquisitionScope::Episodes { season, episodes },
                        )),
                        Err(error)
                            if matches!(
                                error.code.as_str(),
                                "subscription_pack_incomplete"
                                    | "subscription_pack_unverified"
                                    | "torrent_format"
                            ) => {}
                        Err(error) => return Err(error),
                    }
                }
            }
        }
        candidates.sort_by(|a, b| {
            crate::filters::rules::rank(&b.1)
                .cmp(&crate::filters::rules::rank(&a.1))
                .then_with(|| b.0.seeders.cmp(&a.0.seeders))
                .then_with(|| a.0.guid.cmp(&b.0.guid))
        });
        if candidates.is_empty() {
            return Ok(());
        }
        let mut records = self.acquisition_coverage(sub).await?;
        rules.refresh_records(&mut records)?;
        let mut submitted = 0;
        for (release, recognition, scope) in candidates {
            self.check_rule_revision(rules.revision())?;
            if cancelled.load(Ordering::Relaxed) {
                return Err(AppError::new("cancelled", "Subscription search cancelled."));
            }
            if submitted >= 50 {
                break;
            }
            if !self
                .db
                .get::<Subscription>("subscriptions", &sub.id)?
                .is_some_and(|latest| latest.enabled && latest.revision == sub.revision)
            {
                break;
            }
            let Some(scope) = automation::eligible_scope(sub, &recognition, &scope, &records)
            else {
                continue;
            };
            let record_id = format!("{}:{}", sub.id, release.guid);
            if records.iter().any(|a| {
                a.id == record_id
                    && matches!(
                        a.state,
                        AcquisitionState::Submitted
                            | AcquisitionState::Uncertain
                            | AcquisitionState::Pending
                    )
            }) {
                continue;
            }
            let mut record = SubscriptionAcquisition {
                id: record_id,
                subscription_id: sub.id.clone(),
                media_id: sub.media.id,
                media_kind: sub.media.kind.clone(),
                episode_group: sub.media.episode_group.clone(),
                release_id: release.guid.clone(),
                release_title: release.title.clone(),
                scope,
                recognition,
                state: AcquisitionState::Pending,
                error_code: None,
                created_at: now(),
                download_task_id: None,
            };
            let result = self
                .submit_subscription_release(
                    &release.guid,
                    sub,
                    &mut record,
                    cancelled,
                    rss,
                    crate::downloads::SubscriptionPolicies {
                        rules: &rules,
                        classification: &classification,
                    },
                )
                .await;
            match &result {
                Ok(_) => {
                    record.state = AcquisitionState::Submitted;
                    submitted += 1;
                }
                Err(error) => {
                    record.error_code = Some(error.code.clone());
                    record.state = if self.db.has_claim(&format!("download:{}", release.guid))? {
                        AcquisitionState::Uncertain
                    } else {
                        AcquisitionState::Failed
                    };
                }
            }
            self.db
                .put("subscription_acquisitions", &record.id, &record)?;
            records.retain(|a| a.id != record.id);
            records.push(record);
            // An unverified pack must not hide a lower-ranked complete candidate.
            if let Err(error) = result {
                if !matches!(
                    error.code.as_str(),
                    "subscription_pack_incomplete" | "subscription_pack_unverified"
                ) {
                    return Err(error);
                }
            }
        }
        if cancelled.load(Ordering::Relaxed) {
            return Err(AppError::new(
                "cancelled",
                "Subscription search cancelled. Accepted downloads are preserved.",
            ));
        }
        if submitted > 0 {
            self.notify_localized(
                "success",
                &format!("Subscription matched: {}", sub.media.title),
                Some(LocalizedMessage::SubscriptionMatched {
                    title: sub.media.title.clone(),
                }),
            )?;
        }
        Ok(())
    }
    pub async fn run_rss(&self, force: bool) -> Result<()> {
        // The RSS state machine composes movie, album and recording matchers.
        // Keep that large future on the heap so Tokio's default worker stack is
        // sufficient even when every subscription type participates.
        Box::pin(self.run_rss_inner(force)).await
    }

    pub(crate) fn start_subscription_refresh(
        self: &Arc<Self>,
        kind: Option<&'static str>,
    ) -> Result<Job> {
        let permit = self
            .automation_gate
            .clone()
            .try_acquire_owned()
            .map_err(|_| AppError::new("busy", "Automation is running."))?;
        let job = self.job("subscription_refresh", "Refresh subscriptions")?;
        let flag = Arc::new(AtomicBool::new(false));
        lock(&self.cancellations)?.insert(job.id.clone(), flag.clone());
        let engine = self.clone();
        let running = job.clone();
        tokio::spawn(async move {
            let _permit = permit;
            let result = Box::pin(engine.refresh_subscriptions_from_sites(kind, &flag)).await;
            if let Ok(mut flags) = lock(&engine.cancellations) {
                flags.remove(&running.id);
            }
            if let Err(error) = engine.finish(running, &result) {
                tracing::warn!(code = %error.code, "Could not finish subscription refresh job");
            }
            engine.emit("subscriptions", "Subscription refresh finished");
        });
        Ok(job)
    }

    async fn refresh_subscriptions_from_sites(
        &self,
        kind: Option<&str>,
        flag: &Arc<AtomicBool>,
    ) -> Result<()> {
        let subs: Vec<_> = self
            .subscriptions()?
            .into_iter()
            .filter(|sub| {
                sub.enabled
                    && sub.source != SubscriptionSource::Rss
                    && kind.is_none_or(|kind| sub.media.kind == kind)
            })
            .collect();
        let mut albums = Vec::new();
        let mut recordings = Vec::new();
        if matches!(kind, None | Some("music")) {
            albums = self.music_subscriptions()?;
            albums.retain(|sub| sub.config.enabled && sub.config.source != SubscriptionSource::Rss);
            recordings = self.music_recording_subscriptions()?;
            recordings
                .retain(|sub| sub.config.enabled && sub.config.source != SubscriptionSource::Rss);
        }
        let policies = subs
            .iter()
            .map(|sub| &sub.source_policy)
            .chain(albums.iter().map(|sub| &sub.config.source_policy))
            .chain(recordings.iter().map(|sub| &sub.config.source_policy))
            .collect::<Vec<_>>();
        let mut listings = sources::SiteListings::default();
        for site in self.sites()? {
            let id = site.config.id;
            if !site.config.enabled
                || !policies
                    .iter()
                    .any(|policy| sources::accepts_site(policy, &id))
            {
                continue;
            }
            // The site service owns its lease and completes it even if the caller disconnects.
            if flag.load(Ordering::Relaxed) {
                return Err(AppError::new(
                    "cancelled",
                    "Subscription refresh cancelled.",
                ));
            }
            let include_music = albums
                .iter()
                .any(|sub| sources::accepts_site(&sub.config.source_policy, &id))
                || recordings
                    .iter()
                    .any(|sub| sources::accepts_site(&sub.config.source_policy, &id));
            match self.latest_site_resources(&id, include_music).await {
                Ok(result) if result.searched > 0 => {
                    self.observe_site_torrents(&id, Some(&site.revision), &result.releases)
                        .await;
                    listings.releases.push((id, result.releases));
                }
                _ => listings.failed.push(id),
            }
        }
        let mut last_error = None;
        for sub in &subs {
            if flag.load(Ordering::Relaxed) {
                return Err(AppError::new(
                    "cancelled",
                    "Subscription refresh cancelled.",
                ));
            }
            let candidates = listings.candidates(&sub.source_policy);
            if !candidates.is_empty() {
                let result = async {
                    let resolved = self.resolve_library_ids(sub, flag).await?;
                    let sub = resolved.as_ref().unwrap_or(sub);
                    self.process_candidates(sub, candidates, flag, None).await
                }
                .await;
                if let Err(error) = result {
                    tracing::warn!(code = %error.code, "Subscription refresh could not process a title");
                    last_error = Some(error);
                }
            }
        }
        let album_error = self
            .refresh_music_subscriptions(albums, &listings, flag)
            .await
            .err();
        let recording_error = self
            .refresh_music_recording_subscriptions(recordings, &listings, flag)
            .await
            .err();
        if let Some(error) = recording_error.or(album_error).or(last_error) {
            return Err(error);
        }
        if !listings.failed.is_empty() {
            return Err(AppError::retryable(
                "site_search",
                "Some sites could not refresh their latest releases.",
            ));
        }
        Ok(())
    }

    async fn run_rss_inner(&self, force: bool) -> Result<()> {
        let _permit = self
            .automation_gate
            .try_acquire()
            .map_err(|_| AppError::new("busy", "Automation is running."))?;
        let mut subs = Vec::new();
        for sub in self.subscriptions()? {
            if !sub.enabled || sub.source == SubscriptionSource::Search {
                continue;
            }
            if let Err(error) = self.check_subscription_feeds(&sub) {
                let job = self.job("rss", &sub.media.title)?;
                self.finish(job, &Err::<(), _>(error))?;
            } else {
                subs.push(sub);
            }
        }
        for feed in self.rss_feeds()? {
            if !feed.enabled || (!force && !crate::rss::feed_due(&feed, chrono::Utc::now())) {
                continue;
            }
            let job = self.job("rss", &feed.name)?;
            let cancelled = Arc::new(AtomicBool::new(false));
            lock(&self.cancellations)?.insert(job.id.clone(), cancelled.clone());
            let result = async {
                let site = self.rss_site_reference(&feed.id)?;
                let (url, header_map) = self.rss_credential(&feed.id)?;
                let headers: Vec<_> = header_map
                    .iter()
                    .map(|(name, value)| (name.as_str(), value.as_str()))
                    .collect();
                let raw = tokio::select! {
                    biased;
                    _ = progress::cancellation(&cancelled) => return Err(AppError::new("cancelled", "RSS processing cancelled.")),
                    result = crate::rss::fetch(&self.http, &url, &feed.name, &headers) => result?,
                };
                let releases = self.cache_releases(raw)?;
                if cancelled.load(Ordering::Relaxed) {
                    return Err(AppError::new("cancelled", "RSS processing cancelled."));
                }
                if let Some(site) = &site {
                    self.observe_site_torrents(&site.id, Some(&site.revision), &releases).await;
                }
                self.process_music_subscription_feed(
                    releases.clone(),
                    sources::RssRun { feed: &feed, url: &url, site: site.as_ref() },
                    cancelled.clone(),
                ).await?;
                self.process_music_recording_subscription_feed(
                    releases.clone(),
                    sources::RssRun { feed: &feed, url: &url, site: site.as_ref() },
                    cancelled.clone(),
                ).await?;
                for sub in &subs {
                    if sources::accepts_feed(sub, &feed.id) {
                        self.check_subscription_feed(sub, sources::RssRun { feed: &feed, url: &url, site: site.as_ref() })?;
                        let resolved = self.resolve_library_ids(sub, &cancelled).await?;
                        let sub = resolved.as_ref().unwrap_or(sub);
                        let metadata = self.prepare_subscription(sub, &cancelled).await?;
                        if !self
                            .subscription_needs_search(sub, metadata.as_ref())
                            .await?
                        {
                            continue;
                        }
                        self.process_candidates(sub, releases.clone(), &cancelled, Some(sources::RssRun { feed: &feed, url: &url, site: site.as_ref() }))
                            .await?;
                    }
                }
                Ok(())
            }
            .await;
            lock(&self.cancellations)?.remove(&job.id);
            self.finish(job, &result)?;
            // Configuration saves stage vault writes before committing. Serialize
            // status publication so a save cannot overwrite a just-finished run.
            let _config = lock(&self.rss_config_gate)?;
            self.db.update::<RssFeed>("rss_feeds", &feed.id, |latest| {
                if latest.revision == feed.revision {
                    latest.last_run = Some(now());
                    latest.last_error = result.as_ref().err().map(|e| e.code.clone());
                }
            })?;
        }
        self.emit("subscriptions", "RSS processing finished");
        drop(_permit);
        match self.reconcile_music_recording_subscription_completions() {
            Ok(_) => {}
            Err(error) if error.code == "busy" => {}
            Err(error) => return Err(error),
        }
        Ok(())
    }
}
