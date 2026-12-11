//! Conversation actions reuse native metadata, coverage and download services.
use super::{
    config::TelegramConnection,
    session::{DestinationChoice, ResourceChoice},
};
use crate::{
    automation,
    downloads::source,
    filters::rules,
    models::*,
    providers::CatalogProvider,
    service::{lock, now},
    AppError, Engine, Result,
};
use std::{
    collections::HashSet,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};

fn changed() -> AppError {
    AppError::new(
        "telegram_selection_changed",
        "The reviewed selection changed. Search again and review the new choices.",
    )
}

fn same_resource(choice: &ResourceChoice, release: &Release) -> bool {
    choice.title == release.title
        && choice.indexer == release.indexer
        && choice.size == release.size
}

impl Engine {
    pub(super) async fn telegram_media(&self, query: &str, language: &str) -> Result<Vec<Media>> {
        ResourceQuery::Text {
            query: query.into(),
        }
        .validate()?;
        let recognized = self.recognition_words(&[])?.recognize(query)?;
        let title = if recognized.title.trim().is_empty() {
            query
        } else {
            &recognized.title
        };
        let provider = self.tmdb()?;
        let mut candidates = Vec::new();
        let mut identities = HashSet::new();
        for kind in ["movie", "tv"] {
            if recognized.season.is_some() && kind == "movie" {
                continue;
            }
            let page = provider
                .browse(
                    &BrowseRequest {
                        source: BrowseSource::Search,
                        kind: kind.into(),
                        query: title.into(),
                        year: recognized.year,
                        ..BrowseRequest::default()
                    },
                    language,
                )
                .await?;
            for media in page.items {
                media.require_tmdb()?;
                if media.id == 0 || media.kind != kind || media.title.trim().is_empty() {
                    return Err(AppError::new(
                        "metadata_response",
                        "Metadata search returned an invalid movie or television identity.",
                    ));
                }
                if identities.insert((media.kind.clone(), media.id)) {
                    candidates.push(media);
                }
            }
        }
        candidates.truncate(100);
        Ok(candidates)
    }

    pub(super) async fn telegram_seasons(&self, media: &Media, language: &str) -> Result<Vec<u32>> {
        media.require_tmdb()?;
        if media.kind == "movie" {
            return Ok(Vec::new());
        }
        if media.kind != "tv" {
            return Err(changed());
        }
        let mut seasons: Vec<u32> = if let Some(group) = &media.episode_group {
            self.tmdb()?
                .episode_group(media.id, group, language)
                .await?
                .seasons
                .into_iter()
                .filter(|value| !value.episodes.is_empty())
                .map(|value| value.season)
                .collect()
        } else {
            self.ordered_rich_details(media, language)
                .await?
                .seasons
                .into_iter()
                .filter(|value| value.episode_count > 0)
                .map(|value| value.season)
                .collect()
        };
        seasons.retain(|value| *value <= 99);
        seasons.sort_unstable();
        seasons.dedup();
        if seasons.is_empty() {
            return Err(AppError::new("subscription_metadata", "No available seasons were returned for this title. Check its metadata before subscribing or downloading."));
        }
        Ok(seasons)
    }

    pub(super) fn telegram_subscription(
        &self,
        media: Media,
        season: Option<u32>,
        upgrade: bool,
    ) -> Result<Subscription> {
        media.require_tmdb()?;
        if (media.kind == "tv") != season.is_some() {
            return Err(changed());
        }
        Subscription::from_tmdb_request(media, season, upgrade)
    }

    pub(super) async fn telegram_resources(
        &self,
        media: &Media,
        season: Option<u32>,
        force: bool,
        language: &str,
    ) -> Result<Vec<ResourceChoice>> {
        let sub = self.telegram_subscription(media.clone(), season, false)?;
        let metadata = if let Some(season) = season {
            let ordered = self.ordered_season(media, season, language).await?;
            if ordered.season != season
                || ordered.episodes.is_empty()
                || ordered.episodes.iter().any(|episode| {
                    episode.episode == 0
                        || episode.episode > 999
                        || !episode.air_date.is_empty()
                            && chrono::NaiveDate::parse_from_str(&episode.air_date, "%Y-%m-%d")
                                .is_err()
                })
            {
                return Err(AppError::new("subscription_metadata", "Season metadata has no valid episode coordinates. Refresh it before selecting a resource."));
            }
            Some(SubscriptionMetadata {
                subscription_id: sub.id.clone(),
                season_air_year: crate::subscriptions::progress::season_air_year(
                    &ordered.air_date,
                    ordered
                        .episodes
                        .iter()
                        .map(|episode| (episode.episode, episode.air_date.as_str())),
                ),
                episodes: ordered
                    .episodes
                    .into_iter()
                    .map(|episode| SubscriptionEpisode {
                        episode: episode.episode,
                        air_date: (!episode.air_date.is_empty()).then_some(episode.air_date),
                    })
                    .collect(),
                refreshed_at: Some(now()),
                attempted_at: now(),
                error_code: None,
            })
        } else {
            None
        };
        let mut coverage = self.acquisition_coverage(&sub).await?;
        if let Some(metadata) = &metadata {
            crate::subscriptions::progress::bound_pack_coverage(&sub, metadata, &mut coverage);
        }
        let query = season.map_or_else(
            || media.title.clone(),
            |value| format!("{} S{value:02}", media.title),
        );
        let result = self
            .search_resources_with_query(&ResourceQuery::Text { query })
            .await?;
        if result.searched == 0 {
            return Err(AppError::new(
                "search_configuration",
                "Configure and enable an indexer or site before searching.",
            ));
        }
        if !result.failures.is_empty() || !result.truncated.is_empty() {
            return Err(AppError::new("search_incomplete", "Some sources failed or truncated their results. Test the configured connections and retry the search."));
        }
        let rules = self.release_rules(&[])?;
        let matcher = automation::subscription_matcher(&sub)?;
        let mut candidates = Vec::new();
        for release in result.releases {
            let Some(recognition) = rules.recognize(&release, Some(media), None)? else {
                continue;
            };
            if !matcher.matches_recognized(&release, &recognition)? {
                continue;
            }
            let Some(scope) = crate::subscriptions::progress::tracked_scope(
                &sub,
                metadata.as_ref(),
                &recognition,
            ) else {
                continue;
            };
            if automation::pending_overlap(&sub, &scope, &coverage)
                || !force && !automation::eligible(&sub, &recognition, &scope, &coverage)
            {
                continue;
            }
            candidates.push((release, recognition));
        }
        candidates.sort_by(|(a, ar), (b, br)| {
            rules::rank(br)
                .cmp(&rules::rank(ar))
                .then_with(|| b.seeders.cmp(&a.seeders))
                .then_with(|| a.guid.cmp(&b.guid))
        });
        Ok(candidates
            .into_iter()
            .take(100)
            .map(|(release, _)| ResourceChoice {
                id: release.guid,
                title: release.title,
                indexer: release.indexer,
                size: release.size,
                seeders: release.seeders,
            })
            .collect())
    }

    pub(super) fn telegram_destinations(
        &self,
        release: &ResourceChoice,
        media: &Media,
    ) -> Result<Vec<DestinationChoice>> {
        media.require_tmdb()?;
        let base = self.download_destination(&release.id, None, None)?;
        let policy = self.source_directories(Some(&base.downloader_id))?;
        let classification = crate::classification::evaluate(
            &self.classification_library()?.state.policy,
            media,
            None,
        )?
        .snapshot
        .effective;
        let mut seen = HashSet::new();
        seen.insert(base.requested_directory.clone());
        let mut choices = vec![DestinationChoice {
            name: base.name.clone(),
            directory: None,
            policy_revision: None,
            choice_id: None,
            destination: base.clone(),
        }];
        let mut directories = policy.directories;
        directories.sort_by(|a, b| b.priority.cmp(&a.priority).then_with(|| a.id.cmp(&b.id)));
        for entry in directories {
            if !entry.enabled
                || entry
                    .media_kind
                    .as_ref()
                    .is_some_and(|kind| kind != &media.kind)
                || entry.category_id.as_ref().is_some_and(|id| {
                    classification
                        .as_ref()
                        .is_none_or(|category| &category.category_id != id)
                })
            {
                continue;
            }
            let mut parts = Vec::new();
            if entry.media_kind.is_none() && entry.type_folder {
                parts.push(media.kind.clone());
            }
            if entry.category_id.is_none() && entry.category_folder {
                if let Some(category) = &classification {
                    parts.extend(category.path.iter().cloned());
                }
            }
            let directory = source::joined(&entry.path, &parts);
            crate::downloads::directory::validate(Some(&directory))?;
            let destination = self.download_destination(
                &release.id,
                Some(&base.downloader_id),
                Some(&directory),
            )?;
            if !seen.insert(destination.requested_directory.clone()) {
                continue;
            }
            choices.push(DestinationChoice {
                name: entry.name,
                directory: Some(directory),
                policy_revision: Some(policy.revision.clone()),
                choice_id: Some(entry.id),
                destination,
            });
            if choices.len() == 16 {
                break;
            }
        }
        Ok(choices)
    }

    pub(super) async fn telegram_submit(
        &self,
        connection: &TelegramConnection,
        media: Media,
        season: Option<u32>,
        release: ResourceChoice,
        destination: DestinationChoice,
    ) -> Result<Job> {
        connection.guard(self, || Ok(()))?;
        let media = self.pin_episode_order(&media).await?;
        let language = self.settings()?.language;
        let recognition_rules = self.recognition_words(&[])?.snapshot();
        let fresh = self
            .telegram_resources(&media, season, true, &language)
            .await?;
        if !fresh.iter().any(|value| {
            value.id == release.id
                && value.title == release.title
                && value.indexer == release.indexer
                && value.size == release.size
        }) {
            return Err(changed());
        }
        self.check_recognition_words(&recognition_rules, &[])?;
        let current = self.telegram_destinations(&release, &media)?;
        if !current.iter().any(|choice| {
            choice.choice_id == destination.choice_id
                && choice.policy_revision == destination.policy_revision
                && choice.directory == destination.directory
                && choice.destination.downloader_id == destination.destination.downloader_id
                && choice.destination.fingerprint == destination.destination.fingerprint
        }) {
            return Err(changed());
        }
        let cached = lock(&self.releases)?
            .get(&release.id)
            .cloned()
            .ok_or_else(changed)?;
        // Public handles can be refreshed by concurrent searches. Pin exactly the
        // selected facts without persisting private tracker URLs in the session.
        if !same_resource(&release, &cached.release) {
            return Err(changed());
        }
        connection.guard(self, || Ok(()))?;
        let flag = AtomicBool::new(false);
        let submit = self.submit_telegram_reviewed(
            &release.id,
            media,
            &destination.destination,
            destination.directory.as_deref(),
            crate::downloads::TelegramSubmission {
                connection,
                cancelled: &flag,
                cached,
                directory_policy_revision: destination.policy_revision.as_deref(),
                directory_choice_id: destination.choice_id.as_deref(),
                recognition_rules,
            },
        );
        tokio::pin!(submit);
        let mut interval = tokio::time::interval(Duration::from_millis(50));
        loop {
            tokio::select! {
                result = &mut submit => return result,
                _ = interval.tick() => {
                    if !connection.current(self).unwrap_or(false) { flag.store(true, Ordering::Relaxed); }
                }
            }
        }
    }

    pub(super) fn telegram_create_subscription(
        &self,
        connection: &TelegramConnection,
        subscription: &Subscription,
    ) -> Result<()> {
        automation::validate_subscription(subscription)?;
        if subscription.enabled && subscription.downloader_id.is_some() {
            self.resolve_downloader(subscription.downloader_id.as_deref())?;
        }
        self.validate_category(
            subscription.category_id.as_deref(),
            &subscription.media.kind,
        )?;
        self.release_rules(&subscription.quality.rule_groups)?;
        connection.guard(self, || {
            self.db.create_subscription_if_absent(subscription.clone())
        })?;
        self.import_legacy_acquisitions()?;
        self.import_download_tasks()?;
        self.emit("subscriptions", "Subscription created");
        Ok(())
    }

    /// After automatic resource selection, create a normal subscription when the
    /// accepted download still leaves missing coverage for the reviewed title.
    pub(super) async fn telegram_coverage_incomplete(
        &self,
        media: &Media,
        season: Option<u32>,
        language: &str,
    ) -> Result<bool> {
        let sub = self.telegram_subscription(media.clone(), season, false)?;
        let metadata = if let Some(season) = season {
            let ordered = self.ordered_season(media, season, language).await?;
            if ordered.season != season
                || ordered.episodes.is_empty()
                || ordered.episodes.iter().any(|episode| {
                    episode.episode == 0
                        || episode.episode > 999
                        || !episode.air_date.is_empty()
                            && chrono::NaiveDate::parse_from_str(&episode.air_date, "%Y-%m-%d")
                                .is_err()
                })
            {
                return Ok(true);
            }
            Some(SubscriptionMetadata {
                subscription_id: sub.id.clone(),
                season_air_year: crate::subscriptions::progress::season_air_year(
                    &ordered.air_date,
                    ordered
                        .episodes
                        .iter()
                        .map(|episode| (episode.episode, episode.air_date.as_str())),
                ),
                episodes: ordered
                    .episodes
                    .into_iter()
                    .map(|episode| SubscriptionEpisode {
                        episode: episode.episode,
                        air_date: (!episode.air_date.is_empty()).then_some(episode.air_date),
                    })
                    .collect(),
                refreshed_at: Some(now()),
                attempted_at: now(),
                error_code: None,
            })
        } else {
            None
        };
        let mut coverage = self.acquisition_coverage(&sub).await?;
        if let Some(metadata) = &metadata {
            crate::subscriptions::progress::bound_pack_coverage(&sub, metadata, &mut coverage);
        }
        if media.kind == "movie" {
            return Ok(!coverage.iter().any(|record| {
                record.state == AcquisitionState::Submitted
                    && matches!(
                        record.scope,
                        AcquisitionScope::Movie | AcquisitionScope::Legacy
                    )
            }));
        }
        let Some(metadata) = metadata else {
            return Ok(true);
        };
        let Some(season) = season else {
            return Ok(true);
        };
        Ok(metadata.episodes.iter().any(|episode| {
            let target = AcquisitionScope::Episodes {
                season,
                episodes: vec![episode.episode],
            };
            !coverage.iter().any(|record| {
                record.state == AcquisitionState::Submitted
                    && automation::covers(&record.scope, &target)
            })
        }))
    }

    pub(super) fn telegram_delete_subscription(
        &self,
        connection: &TelegramConnection,
        subscription: &Subscription,
    ) -> Result<()> {
        connection.guard(self, || {
            self.db.remove_subscription_if_current(subscription)
        })?;
        self.emit("subscriptions", "Subscription deleted");
        Ok(())
    }

    pub(super) fn telegram_search_subscription(
        self: &Arc<Self>,
        connection: &TelegramConnection,
        subscription: &Subscription,
    ) -> Result<Job> {
        connection.guard(self, || {
            self.start_subscription_search_reviewed(&subscription.id, &subscription.revision)
        })
    }
}
