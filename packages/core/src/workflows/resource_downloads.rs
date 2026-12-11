//! Managed downloads share coverage and upgrade decisions with subscriptions.
use super::resources::{cancellation, cancelled, ResourceReference, SeasonYears};
use crate::{
    automation,
    downloads::{self, WorkflowSubmission},
    models::*,
    providers::{CatalogProvider, MetadataProvider},
    recognize,
    service::now,
    AppError, Engine, Result,
};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    sync::atomic::AtomicBool,
};

pub(super) fn validate_policy(policy: &WorkflowDownloadPolicy) -> Result<()> {
    downloads::directory::validate(policy.download_directory.as_deref())?;
    crate::providers::validate_download_labels(&policy.labels)?;
    downloads::connections::validate_selection(policy.downloader_id.as_deref())?;
    crate::filters::rules::validate_selection(&policy.rule_groups)?;
    if policy.season.is_some_and(|v| v > 99)
        || !(1..=999).contains(&policy.start_episode)
        || policy
            .end_episode
            .is_some_and(|v| v < policy.start_episode || v > 999)
        || ![0, 480, 576, 720, 1080, 2160, 4320].contains(&policy.upgrade_until)
        || (policy.allow_upgrades && !policy.only_missing)
        || (policy.upgrade_until > 0 && !policy.allow_upgrades)
    {
        return Err(AppError::new(
            "workflow_download_policy",
            "Check missing-only mode, upgrade cutoff, season and episode range.",
        ));
    }
    Ok(())
}
fn identity_error() -> AppError {
    AppError::new("workflow_download_identity", "Missing-only downloads require one exact movie or TV identity. Search from an identified media list or narrow the keyword and year.")
}
fn review() -> AppError {
    AppError::new(
        "workflow_download_review",
        "A previous overlapping submission needs review in Downloads before continuing.",
    )
}
fn subscription(media: &Media, policy: &WorkflowDownloadPolicy, batch: &str) -> Subscription {
    let mut sub = super::media::subscription(
        media,
        &WorkflowSubscriptionPolicy {
            season: policy.season,
            start_episode: policy.start_episode,
            end_episode: policy.end_episode,
            quality: QualityPolicy {
                rule_groups: policy.rule_groups.clone(),
                allow_upgrades: policy.allow_upgrades,
                upgrade_until: policy.upgrade_until,
                ..Default::default()
            },
            ..Default::default()
        },
    );
    sub.id = format!("workflow:{batch}:{}", media.subscription_key(policy.season));
    sub
}

impl Engine {
    async fn workflow_download_media(
        &self,
        resource: &WorkflowResource,
        flag: &AtomicBool,
    ) -> Result<Option<Media>> {
        if let Some(media) = resource
            .media
            .as_ref()
            .filter(|media| media.provider == MetadataProviderKind::Tmdb)
        {
            return Ok(Some(media.clone()));
        }
        if let Some(media) = self
            .db
            .get::<Media>("workflow_resource_media", &resource.id)?
        {
            return Ok(Some(media));
        }
        let media = if let Some(source) = &resource.media {
            let matches = tokio::select! {
                result = self.find_tmdb_identity(source) => result?,
                _ = cancellation(flag) => return Err(AppError::new("cancelled", "Media matching cancelled.")),
            };
            let [matched] = matches.as_slice() else {
                return Ok(None);
            };
            matched.clone()
        } else {
            let recognized = self
                .recognition_words(&[])?
                .recognize_release(&resource.release)?;
            self.match_workflow_release_media(&recognized, flag)
                .await?
                .ok_or_else(identity_error)?
        };
        cancelled(flag)?;
        self.db
            .put("workflow_resource_media", &resource.id, &media)?;
        Ok(Some(media))
    }

    pub(crate) async fn match_workflow_release_media(
        &self,
        recognized: &ReleaseRecognition,
        flag: &AtomicBool,
    ) -> Result<Option<Media>> {
        self.match_release_media_on(recognized, Some(MetadataProviderKind::Tmdb), flag)
            .await
    }

    pub(crate) async fn match_release_media_on(
        &self,
        recognized: &ReleaseRecognition,
        source: Option<MetadataProviderKind>,
        flag: &AtomicBool,
    ) -> Result<Option<Media>> {
        if recognized.season_conflict == Some(true) {
            return Ok(None);
        }
        let tv = recognized.season.is_some() || !recognized.episodes.is_empty();
        if tv && recognized.tmdb_tv == Some(false) {
            return Ok(None);
        }
        let kind = if recognized.tmdb_tv.unwrap_or(tv) {
            "tv"
        } else {
            "movie"
        };
        let settings = self.settings()?;
        let source = source.unwrap_or_else(|| {
            if recognized.tmdb_ids.is_some() {
                MetadataProviderKind::Tmdb
            } else {
                settings.metadata_provider
            }
        });
        let language = settings.language;
        if recognized.tmdb_ids.is_some() || recognized.imdb_id.is_some() {
            let provider = self.metadata_provider_for(source)?;
            let media = if let Some(imdb) = &recognized.imdb_id {
                let matches = tokio::select! {
                    result = provider.find_by_imdb(imdb, kind, &language) => result?,
                    _ = cancellation(flag) => return Err(AppError::new("cancelled", "Media recognition cancelled.")),
                };
                match matches.as_slice() {
                    [media]
                        if recognized.tmdb_ids.as_deref().is_none_or(|ids| {
                            source == MetadataProviderKind::Tmdb && ids == [media.id]
                        }) =>
                    {
                        let mut media = media.clone();
                        media.imdb_id = Some(imdb.clone());
                        Some(media)
                    }
                    _ => None,
                }
            } else if let (MetadataProviderKind::Tmdb, Some([id])) =
                (source, recognized.tmdb_ids.as_deref())
            {
                let media = tokio::select! {
                    result = provider.details(*id, kind, &language) => result?,
                    _ = cancellation(flag) => return Err(AppError::new("cancelled", "Media recognition cancelled.")),
                };
                (media.id == *id).then_some(media)
            } else {
                None
            };
            let media = media.filter(|media| media.kind == kind && media.provider == source);
            if let Some(media) = &media {
                super::media::validate_medias(std::slice::from_ref(media))?;
            }
            cancelled(flag)?;
            return Ok(media);
        }
        if recognize::normalized_title(&recognized.title).is_empty() {
            return Ok(None);
        }
        let tmdb = (source == MetadataProviderKind::Tmdb)
            .then(|| self.tmdb())
            .transpose()?;
        let season_year = if kind == "tv" && tmdb.is_some() {
            recognized.season.zip(recognized.year)
        } else {
            None
        };
        let cache = if let (Some(tmdb), Some(generation)) = (&tmdb, self.cache_policy.generation())
        {
            let scope = (
                &tmdb.base,
                &language,
                kind,
                &recognized.title,
                recognized.year,
                season_year.map(|(season, _)| season),
            );
            let key = crate::cache::digest_hex(&crate::cache::sha256_json(&scope)?);
            if let Some(entry) = self.tmdb_recognition_cache.get(key.clone()).await {
                cancelled(flag)?;
                return Ok(entry.media);
            }
            Some((generation, key))
        } else {
            None
        };
        let provider = tmdb
            .is_none()
            .then(|| self.metadata_provider_for(source))
            .transpose()?;
        let mut matches = Vec::new();
        let mut nearby = Vec::new();
        let mut season_candidates = Vec::new();
        let mut seen = HashSet::new();
        let mut remaining_pages = 5;
        let queries = if tmdb.is_some() {
            recognize::tmdb_title_queries(&recognized.title)
        } else {
            recognize::release_title_parts(&recognized.title)
                .into_iter()
                .map(str::to_owned)
                .collect()
        };
        'titles: for title in queries {
            let mut page = 1;
            loop {
                if remaining_pages == 0 {
                    return Ok(None);
                }
                remaining_pages -= 1;
                let request = BrowseRequest {
                    kind: kind.into(),
                    source: BrowseSource::Search,
                    query: title.clone(),
                    page,
                    ..Default::default()
                };
                let result = tokio::select! {
                    result = async {
                        if let Some(tmdb) = &tmdb {
                            let result = tmdb.browse(&request, &language).await?;
                            Ok((result.items, result.total_pages))
                        } else {
                            let provider = provider.as_ref().ok_or_else(|| {
                                AppError::new("internal", "The metadata provider is unavailable.")
                            })?;
                            let items = provider.discover(&request.query, kind, &language).await?;
                            Ok::<_, AppError>((items, 1))
                        }
                    } => result?,
                    _ = cancellation(flag) => return Err(AppError::new("cancelled", "Media recognition cancelled.")),
                };
                let (items, total_pages) = result;
                for media in items {
                    if media.kind != kind
                        || !recognize::matches_media_title(&media, &recognized.title)
                        || !seen.insert(media.id)
                    {
                        continue;
                    }
                    let year = media.year.parse::<u32>().ok();
                    if season_year.is_some() {
                        season_candidates.push(media.clone());
                    }
                    if recognized
                        .year
                        .is_none_or(|required| year == Some(required))
                    {
                        matches.push(media);
                    } else if kind == "movie"
                        && recognized
                            .year
                            .zip(year)
                            .is_some_and(|(required, actual)| required.abs_diff(actual) == 1)
                    {
                        nearby.push(media);
                    }
                }
                if total_pages > 5 || season_candidates.len() > 5 {
                    return Ok(None);
                }
                if matches.len() > 1 && season_year.is_none() {
                    matches.clear();
                    nearby.clear();
                    break 'titles;
                }
                if page >= total_pages {
                    break;
                }
                page += 1;
            }
        }
        if let (Some(tmdb), Some((season, year))) = (&tmdb, season_year) {
            if season_candidates.len() > 1 || matches.is_empty() {
                let mut by_season = Vec::new();
                for media in season_candidates {
                    let details = tokio::select! {
                        result = tmdb.rich_details(media.id, "tv", &language) => result?,
                        _ = cancellation(flag) => return Err(AppError::new("cancelled", "Media recognition cancelled.")),
                    };
                    if details.seasons.iter().any(|summary| {
                        summary.season == season
                            && chrono::NaiveDate::parse_from_str(&summary.air_date, "%Y-%m-%d")
                                .is_ok_and(|date| chrono::Datelike::year(&date) == year as i32)
                    }) {
                        by_season.push(details.media);
                    }
                }
                if !by_season.is_empty() {
                    matches = by_season;
                }
            }
        }
        let media = match (matches.len(), nearby.len()) {
            (1, _) => matches.pop(),
            (0, 1) => nearby.pop(),
            _ => None,
        };
        if let Some(media) = &media {
            super::media::validate_medias(std::slice::from_ref(media))?;
        }
        cancelled(flag)?;
        if let Some((generation, key)) = cache {
            self.tmdb_recognition_cache
                .insert(
                    generation,
                    key,
                    recognize::TmdbRecognitionEntry {
                        title: recognized.title.clone(),
                        year: recognized.year,
                        kind,
                        media: media.clone(),
                    },
                )
                .await;
        }
        Ok(media)
    }
    fn record_workflow_skip(
        &self,
        key: &str,
        resource: &WorkflowResource,
        media: &Media,
        reason: &str,
    ) -> Result<()> {
        self.db.put("workflow_download_skips", key, &json!({"resource_id":resource.id,"release_id":resource.release.guid,"media_id":media.id,"media_kind":media.kind,"episode_group":media.episode_group,"reason":reason}))
    }
    async fn workflow_download_scope(
        &self,
        sub: &Subscription,
        recognition: &ReleaseRecognition,
        scope: &AcquisitionScope,
        flag: &AtomicBool,
    ) -> Result<Option<AcquisitionScope>> {
        let mut records = tokio::select! {
            result = self.acquisition_coverage(sub) => result?,
            _ = cancellation(flag) => return Err(AppError::new("cancelled", "Coverage check cancelled.")),
        };
        self.release_rules(&sub.quality.rule_groups)?
            .refresh_records(&mut records)?;
        if automation::pending_overlap(sub, scope, &records) {
            return Err(review());
        }
        Ok(automation::eligible_scope(
            sub,
            recognition,
            scope,
            &records,
        ))
    }
    fn pin_workflow_downloader(
        &self,
        batch_id: &str,
        directory_override: Option<&str>,
        selected: Option<&str>,
    ) -> Result<(String, String, Option<String>)> {
        let connection = self.resolve_downloader(selected)?;
        let settings = &connection.settings;
        let current = connection.account_key()?;
        let saved = self
            .db
            .get::<String>("workflow_download_connections", batch_id)?;
        let previous = saved.as_ref().unwrap_or(&current);
        if &current != previous {
            return Err(AppError::new(
                "download_connection_changed",
                "The workflow downloader changed.",
            ));
        }
        let directory = downloads::directory::resolve(
            settings.download_directory.as_deref(),
            directory_override,
        )?;
        match self.db.get::<Option<String>>("workflow_download_directories", batch_id)? {
            Some(previous) if previous != directory => return Err(AppError::new("download_destination_changed", "The workflow download directory changed. Start a new run after reviewing existing downloads.")),
            None if saved.is_some() && directory.is_some() => return Err(AppError::new("download_destination_changed", "This older batch has no saved download directory. Start a new run after reviewing existing downloads.")),
            _ => {},
        }
        self.db.write_once(|tx| {
            crate::db::write_document(tx, "workflow_download_connections", batch_id, &current)?;
            crate::db::write_document(tx, "workflow_download_directories", batch_id, &directory)?;
            Ok(())
        })?;
        Ok((current, connection.key()?, directory))
    }
    pub(super) async fn download_workflow_resources(
        &self,
        run_id: &str,
        node_id: &str,
        resources: &[WorkflowResource],
        policy: &WorkflowDownloadPolicy,
        flag: &AtomicBool,
    ) -> Result<Value> {
        validate_policy(policy)?;
        let rules = self.release_rules(&policy.rule_groups)?;
        let rule_revision = self.pin_workflow_rule_revision(run_id, rules.revision())?;
        cancelled(flag)?;
        if resources.is_empty() {
            return self.workflow_download_output(run_id, node_id);
        }
        let classification_revision =
            self.pin_workflow_classification(run_id, &format!("{run_id}:{node_id}"))?;
        // Serialize managed decisions with subscriptions and RSS. Cancellation can interrupt this wait.
        let _permit = if policy.only_missing {
            Some(tokio::select! {
                result = self.automation_gate.acquire() => result.map_err(|_| AppError::new("internal", "Automation gate closed."))?,
                _ = cancellation(flag) => return Err(AppError::new("cancelled", "Download action cancelled.")),
            })
        } else {
            None
        };
        let batch_id = format!("{run_id}:{node_id}");
        if let Some(previous) = self
            .db
            .get::<WorkflowDownloadPolicy>("workflow_download_policies", &batch_id)?
        {
            if serde_json::to_value(previous)? != serde_json::to_value(policy)? {
                return Err(AppError::new("workflow_download_policy_changed", "The download policy changed after this batch started. Start a new workflow run."));
            }
        }
        self.db
            .put("workflow_download_policies", &batch_id, policy)?;
        // Resolve every identity before any downloader write, including inputs supplied by expressions.
        let references = resources
            .iter()
            .map(|resource| self.resource_reference(run_id, resource))
            .collect::<Result<Vec<ResourceReference>>>()?;
        let mut candidates = Vec::new();
        let mut unresolved = Vec::new();
        let mut classifications = HashMap::new();
        let mut season_years = SeasonYears::new();
        let classification_policy = self.classification_library()?.state.policy;
        if classification_policy.revision != classification_revision {
            self.check_classification_revision(&classification_revision)?;
        }
        for reference in references {
            cancelled(flag)?;
            let media = if policy.only_missing {
                let Some(media) = self
                    .workflow_download_media(&reference.resource, flag)
                    .await?
                else {
                    unresolved.push(reference);
                    continue;
                };
                Some(media)
            } else {
                reference.resource.media.clone()
            };
            let key = super::resources::media_context(media.as_ref());
            if !classifications.contains_key(&key) {
                let classification = tokio::select! {
                    result = self.prepare_classification(media.as_ref(), &classification_policy, policy.category_id.as_deref()) => result?,
                    _ = cancellation(flag) => return Err(AppError::new("cancelled", "Workflow classification cancelled.")),
                };
                classifications.insert(key.clone(), classification);
            }
            let classification = classifications[&key].clone();
            let media = classification.media.clone();
            let Some(recognized) = rules.recognize(
                &reference.resource.release,
                media.as_ref(),
                classification.snapshot.as_ref(),
            )?
            else {
                continue;
            };
            let selected = if policy.only_missing {
                let media = media.as_ref().ok_or_else(identity_error)?;
                let sub = subscription(media, policy, &batch_id);
                automation::validate_subscription(&sub)?;
                let unrestricted =
                    subscription(media, &WorkflowDownloadPolicy::default(), &batch_id);
                let year = self
                    .workflow_season_year(media, &recognized, &mut season_years, flag)
                    .await?;
                // A wrong title/type is an error; a recognized title outside selected episodes is a skip.
                if automation::scope_with_season_year(&unrestricted, &recognized, year).is_none() {
                    return Err(identity_error());
                }
                let scope = automation::scope_with_season_year(&sub, &recognized, year);
                Some((sub, scope))
            } else {
                None
            };
            candidates.push((reference, media, recognized, selected, classification));
        }
        self.check_classification_revision(&classification_policy.revision)?;
        if policy.only_missing || !policy.rule_groups.is_empty() {
            candidates.sort_by(|a, b| {
                crate::filters::rules::rank(&b.2)
                    .cmp(&crate::filters::rules::rank(&a.2))
                    .then_with(|| {
                        b.0.resource
                            .release
                            .seeders
                            .cmp(&a.0.resource.release.seeders)
                    })
                    .then_with(|| a.0.resource.id.cmp(&b.0.resource.id))
            });
        }
        // Validate the whole batch before publishing routing state or accepting
        // a torrent. One GUID cannot silently select between episode layouts.
        let mut contexts = HashMap::new();
        for (reference, media, _, _, _) in &candidates {
            let context = super::resources::media_context(media.as_ref());
            if contexts
                .get(&reference.resource.release.guid)
                .is_some_and(|prior| prior != &context)
            {
                return Err(AppError::new("download_order_conflict", "The same torrent appears with different media identities or episode orderings. Select one context before downloading."));
            }
            contexts.insert(reference.resource.release.guid.clone(), context);
        }
        if unresolved
            .iter()
            .any(|reference| contexts.contains_key(&reference.resource.release.guid))
            || (candidates.is_empty() && !unresolved.is_empty())
        {
            return Err(identity_error());
        }
        for reference in unresolved {
            let resource = &reference.resource;
            let media = resource.media.as_ref().ok_or_else(identity_error)?;
            let key = format!("{batch_id}:{}", resource.id);
            self.record_workflow_skip(&key, resource, media, "unresolved_identity")?;
        }
        // Older nodes have one connection pin for the entire batch. Persist the
        // routing version before any new pin, including mixed site/default batches.
        let routing_version = self.db.get::<u32>("workflow_download_routing", &batch_id)?;
        let legacy_batch = routing_version.is_none()
            && self
                .db
                .get::<String>("workflow_download_connections", &batch_id)?
                .is_some();
        if routing_version.is_none() && !legacy_batch {
            self.db
                .put("workflow_download_routing", &batch_id, &1_u32)?;
        }
        let mut seen = HashSet::new();
        for (reference, media, recognition, selected, classification) in candidates {
            cancelled(flag)?;
            let resource = &reference.resource;
            if !seen.insert(resource.release.guid.clone()) {
                continue;
            }
            let key = format!("{batch_id}:{}", resource.id);
            let site = reference.site();
            let downloader_id =
                self.release_downloader_selection(policy.downloader_id.as_deref(), site)?;
            // A node may download from sites routed to different instances. Retain an older
            // node-wide pin when present so upgrading cannot silently retarget a saved batch.
            let route_key = match (policy.downloader_id.as_ref(), site, downloader_id.as_ref()) {
                (None, Some(site), Some(_)) if !legacy_batch => {
                    format!("{batch_id}:site:{}", site.id)
                }
                _ => batch_id.clone(),
            };
            self.db.delete("workflow_download_skips", &key)?;
            let previous =
                if let Some(task_id) = self.db.get::<String>("workflow_download_attempts", &key)? {
                    Some(
                        self.db
                            .get::<DownloadTask>("download_tasks", &task_id)?
                            .ok_or_else(review)?,
                    )
                } else {
                    self.download_history()?.tasks.into_iter().find(|task| {
                        task.release_id == resource.release.guid && !downloads::terminal(task.state)
                    })
                };
            if let Some(task) = previous {
                if match (&media, &task.media) {
                    (Some(expected), Some(accepted)) => {
                        expected.provider != accepted.provider
                            || expected.kind != accepted.kind
                            || expected.id != accepted.id
                            || !expected.same_episode_order(accepted)
                            || expected
                                .episode_order_revision
                                .as_ref()
                                .is_some_and(|revision| {
                                    accepted.episode_order_revision.as_ref() != Some(revision)
                                })
                    }
                    (None, None) => false,
                    _ => true,
                } {
                    return Err(AppError::new(
                        "workflow_download_review",
                        "The existing download has a different media identity or episode ordering. Review it before reusing this resource.",
                    ));
                }
                if task.classification != classification.snapshot
                    || task.classification_policy_revision != classification.accepted_revision
                {
                    return Err(AppError::new("classification_changed", "The existing download has a different accepted classification. Review it before reusing the resource."));
                }
                self.db.put("workflow_download_attempts", &key, &task.id)?;
                let (_, connection, directory) = self.pin_workflow_downloader(
                    &route_key,
                    policy.download_directory.as_deref(),
                    downloader_id.as_deref(),
                )?;
                if task.requested_directory != directory {
                    return Err(AppError::new("download_destination_changed", "The existing download was requested in another directory. Review it before reusing this resource."));
                }
                if task.connection_key.as_deref() != Some(&connection) {
                    return Err(AppError::new(
                        "download_connection_changed",
                        "The saved download belongs to another connection.",
                    ));
                }
                if downloads::needs_review(task.state)
                    || task.state == DownloadTaskState::Submitting
                {
                    return Err(review());
                }
                if !downloads::terminal(task.state) {
                    continue;
                }
            }
            if let Some((sub, scope)) = &selected {
                let Some(scope) = scope else {
                    self.record_workflow_skip(&key, resource, &sub.media, "outside_scope")?;
                    continue;
                };
                if self
                    .workflow_download_scope(sub, &recognition, scope, flag)
                    .await?
                    .is_none()
                {
                    self.record_workflow_skip(&key, resource, &sub.media, "covered")?;
                    continue;
                }
            }
            let (connection_key, _, requested_directory) = self.pin_workflow_downloader(
                &route_key,
                policy.download_directory.as_deref(),
                downloader_id.as_deref(),
            )?;
            let cached = self.resolve_workflow_resource(&reference, flag).await?;
            cancelled(flag)?;
            // Files or server inventory can change during the network refresh.
            let mut acquisition = if let Some((sub, Some(scope))) = &selected {
                let Some(scope) = self
                    .workflow_download_scope(sub, &recognition, scope, flag)
                    .await?
                else {
                    self.record_workflow_skip(&key, resource, &sub.media, "covered")?;
                    continue;
                };
                Some(SubscriptionAcquisition {
                    id: format!("workflow:{key}"),
                    subscription_id: sub.id.clone(),
                    media_id: sub.media.id,
                    media_kind: sub.media.kind.clone(),
                    episode_group: sub.media.episode_group.clone(),
                    release_id: resource.release.guid.clone(),
                    release_title: resource.release.title.clone(),
                    scope,
                    recognition: recognition.clone(),
                    state: AcquisitionState::Pending,
                    error_code: None,
                    created_at: now(),
                    download_task_id: None,
                })
            } else {
                None
            };
            cancelled(flag)?;
            // Complete an active submission future so its atomic intent records get the external outcome.
            self.submit_workflow_release(
                &resource.release.guid,
                media,
                WorkflowSubmission {
                    downloader_id,
                    classification,
                    download_directory: policy.download_directory.clone(),
                    requested_directory,
                    labels: policy.labels.clone(),
                    key,
                    connection_key,
                    cached,
                    rule_revision: rule_revision.clone(),
                    run_id: run_id.into(),
                    node_id: node_id.into(),
                    resource_id: resource.id.clone(),
                    rule_groups: policy.rule_groups.clone(),
                    rule_priority: recognition.rule_priority.clone(),
                },
                acquisition.as_mut(),
            )
            .await?;
        }
        self.workflow_download_output(run_id, node_id)
    }
}
