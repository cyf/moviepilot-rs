//! Durable resource handles contain no provider URLs, raw GUIDs or credentials.
use crate::{
    automation,
    db::write_document,
    filters::TextMatcher,
    models::*,
    service::{id, lock, CachedRelease, SiteReference},
    AppError, Engine, Result,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

fn title_patterns(filter: &WorkflowResourceFilter) -> Result<Vec<TextMatcher>> {
    [
        &filter.quality_pattern,
        &filter.resolution_pattern,
        &filter.effect_pattern,
    ]
    .into_iter()
    .filter_map(Option::as_deref)
    .map(|pattern| TextMatcher::new(TextMatchMode::Regex, pattern, ""))
    .collect()
}

#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) struct MediaContext {
    provider: MetadataProviderKind,
    kind: String,
    id: u32,
    group: Option<String>,
    revision: Option<String>,
}

impl From<&Media> for MediaContext {
    fn from(media: &Media) -> Self {
        Self {
            provider: media.provider,
            kind: media.kind.clone(),
            id: media.id,
            group: media.episode_group.clone(),
            revision: media.episode_order_revision.clone(),
        }
    }
}

pub(super) fn media_context(media: Option<&Media>) -> Option<MediaContext> {
    media.map(MediaContext::from)
}

pub(super) type SeasonYears = HashMap<(MediaContext, u32), Option<u32>>;

#[derive(PartialEq, Eq, Hash)]
struct ReleaseMatchKey {
    title: String,
    year: Option<u32>,
    episodic: bool,
    season_conflict: bool,
    tmdb_tv: Option<bool>,
    tmdb_ids: Option<Vec<u32>>,
    imdb_id: Option<String>,
}

impl From<&ReleaseRecognition> for ReleaseMatchKey {
    fn from(release: &ReleaseRecognition) -> Self {
        Self {
            title: release.title.clone(),
            year: release.year,
            episodic: release.season.is_some() || !release.episodes.is_empty(),
            season_conflict: release.season_conflict == Some(true),
            tmdb_tv: release.tmdb_tv,
            tmdb_ids: release.tmdb_ids.clone(),
            imdb_id: release.imdb_id.clone(),
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
enum Source {
    Site(SiteReference),
    Prowlarr(String),
    Rss {
        feed_id: String,
        revision: String,
        site: Option<SiteReference>,
        #[serde(default)]
        request: WorkflowRssRequest,
    },
}
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct ResourceReference {
    run_id: String,
    pub(super) resource: WorkflowResource,
    #[serde(deserialize_with = "saved_query")]
    query: ResourceQuery,
    source: Source,
}
impl ResourceReference {
    pub(super) fn site(&self) -> Option<&SiteReference> {
        match &self.source {
            Source::Site(site) => Some(site),
            Source::Rss { site, .. } => site.as_ref(),
            Source::Prowlarr(_) => None,
        }
    }
}
fn saved_query<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<ResourceQuery, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Saved {
        Legacy(String),
        Typed(ResourceQuery),
    }
    Ok(match Saved::deserialize(deserializer)? {
        Saved::Legacy(query) => ResourceQuery::Text { query },
        Saved::Typed(query) => query,
    })
}
fn invalid() -> AppError {
    AppError::new("workflow_resources", "Check resource input, selected sources, size/quality filters and limits (1–100 results, at most 100 titles).")
}
fn changed() -> AppError {
    AppError::new(
        "workflow_resource_changed",
        "The saved resource or its source changed. Run a new resource search before downloading.",
    )
}
fn rss_headers(request: &WorkflowRssRequest) -> impl Iterator<Item = (&str, &str)> {
    [
        ("Content-Type", request.content_type.as_deref()),
        ("Referer", request.referer.as_deref()),
        ("User-Agent", request.user_agent.as_deref()),
    ]
    .into_iter()
    .filter_map(|(name, value)| {
        value
            .filter(|value| !value.is_empty())
            .map(|value| (name, value))
    })
}
fn validate_rss_request(request: &WorkflowRssRequest) -> Result<()> {
    if request.direct && request.use_proxy == Some(true) {
        return Err(AppError::new(
            "workflow_rss_request",
            "Choose either the configured proxy or a direct connection.",
        ));
    }
    if request
        .timeout_seconds
        .is_some_and(|seconds| !(1..=120).contains(&seconds))
        || rss_headers(request).any(|(_, value)| {
            value.len() > 1024 || reqwest::header::HeaderValue::from_str(value).is_err()
        })
        || request
            .referer
            .as_deref()
            .filter(|value| !value.is_empty())
            .is_some_and(|value| crate::providers::endpoint(value, "").is_err())
    {
        return Err(AppError::new("workflow_rss_request", "Check the RSS timeout and headers. Enter an HTTP(S) referrer without credentials, a query, or a fragment."));
    }
    Ok(())
}
pub(super) fn cancelled(flag: &AtomicBool) -> Result<()> {
    if flag.load(Ordering::Relaxed) {
        Err(AppError::new("cancelled", "Resource action cancelled."))
    } else {
        Ok(())
    }
}
pub(super) async fn cancellation(flag: &AtomicBool) {
    while !flag.load(Ordering::Relaxed) {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}
pub(super) fn validate(action: &WorkflowAction) -> Result<()> {
    match action {
        WorkflowAction::FetchRss {
            feed_id,
            max_items,
            request,
            ..
        } => {
            if (!feed_id.is_empty() && !super::valid_id(feed_id)) || !(1..=100).contains(max_items)
            {
                return Err(invalid());
            }
            validate_rss_request(request)?;
        }
        WorkflowAction::SearchResources { request } => {
            super::media::validate_medias(&request.medias)?;
            if request.medias.len() > 100
                || !(1..=100).contains(&request.max_items)
                || request.query.len() > 500
                || request.query.chars().any(char::is_control)
                || (!request.query.trim().is_empty() && !request.medias.is_empty())
                || (request.search_imdb && !request.query.trim().is_empty())
                || request.season.is_some_and(|season| season > 99)
                || request
                    .year
                    .is_some_and(|year| !(1000..=9999).contains(&year))
                || request
                    .kind
                    .as_deref()
                    .is_some_and(|kind| !matches!(kind, "movie" | "tv"))
                || (request.query.trim().is_empty()
                    && (request.year.is_some() || request.kind.is_some()))
                || request.site_ids.as_ref().is_some_and(|ids| {
                    ids.len() > 64 || ids.iter().any(|id| uuid::Uuid::parse_str(id).is_err())
                })
            {
                return Err(invalid());
            }
            // Empty static input is allowed when medias/request is populated by an expression.
        }
        WorkflowAction::FilterResources { resources, filter } => {
            crate::filters::rules::validate_selection(&filter.rule_groups)?;
            validate_resources(resources)?;
            crate::filters::TextMatcher::new(
                filter.text_match_mode,
                &filter.required,
                &filter.excluded,
            )?;
            title_patterns(filter)?;
            let resolutions = [0, 480, 576, 720, 1080, 2160, 4320];
            if !(1..=100).contains(&filter.limit)
                || !resolutions.contains(&filter.min_resolution)
                || !resolutions.contains(&filter.max_resolution)
                || (filter.max_resolution > 0 && filter.min_resolution > filter.max_resolution)
                || [filter.min_size_gib, filter.max_size_gib]
                    .into_iter()
                    .flatten()
                    .any(|size| !size.is_finite() || !(0.0..=1_000_000.0).contains(&size))
                || filter
                    .min_size_gib
                    .zip(filter.max_size_gib)
                    .is_some_and(|(min, max)| min > max)
            {
                return Err(invalid());
            }
        }
        WorkflowAction::DownloadResources { resources, policy } => {
            validate_resources(resources)?;
            super::resource_downloads::validate_policy(policy)?;
        }
        _ => {}
    }
    Ok(())
}
fn validate_resources(resources: &[WorkflowResource]) -> Result<()> {
    if resources.len() > 100
        || resources.iter().any(|resource| {
            uuid::Uuid::parse_str(&resource.id).is_err()
                || !resource.release.download_url.is_empty()
        })
    {
        return Err(invalid());
    }
    super::expressions::check_output(&serde_json::to_value(resources)?).map_err(|_| invalid())
}
fn same_release(saved: &Release, fresh: &Release) -> bool {
    saved.guid == fresh.guid
        && saved.title == fresh.title
        && saved.description == fresh.description
        && saved.labels == fresh.labels
        && saved.indexer == fresh.indexer
        && saved.size == fresh.size
        && saved.info_hash == fresh.info_hash
        && saved.protocol == fresh.protocol
        && saved.attributes == fresh.attributes
}

fn rss_public_release(feed_id: &str, release: &Release) -> Release {
    let mut public = release.clone();
    let identity = release.info_hash.as_deref().unwrap_or(&release.guid);
    public.guid = hex::encode(Sha256::digest(format!("rss:{feed_id}\0{identity}")));
    public.download_url.clear();
    public
}

impl Engine {
    pub(super) async fn workflow_season_year(
        &self,
        media: &Media,
        release: &ReleaseRecognition,
        years: &mut SeasonYears,
        flag: &AtomicBool,
    ) -> Result<Option<u32>> {
        let Some((season, year)) = release.season.zip(release.year) else {
            return Ok(None);
        };
        if media.kind != "tv"
            || media.provider != MetadataProviderKind::Tmdb
            || automation::matches_release_identity(media, release, None)
            || !automation::matches_release_identity(media, release, Some(year))
        {
            return Ok(None);
        }
        let key = (MediaContext::from(media), season);
        if let Some(year) = years.get(&key) {
            return Ok(*year);
        }
        let language = self.settings()?.language;
        let season = tokio::select! {
            result = self.ordered_season(media, season, &language) => result?,
            _ = cancellation(flag) => return Err(AppError::new("cancelled", "Media matching cancelled.")),
        };
        let year = crate::subscriptions::progress::season_air_year(
            &season.air_date,
            season
                .episodes
                .iter()
                .map(|episode| (episode.episode, episode.air_date.as_str())),
        );
        years.insert(key, year);
        Ok(year)
    }

    async fn read_workflow_feed(
        &self,
        feed: &RssFeed,
        site: Option<&SiteReference>,
        request: &WorkflowRssRequest,
        flag: &AtomicBool,
    ) -> Result<Vec<Release>> {
        if let Some(site) = site {
            self.validate_site_reference(site)?;
        }
        let (url, credentials) = self.rss_credential(&feed.id)?;
        let mut headers: Vec<_> = credentials
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .collect();
        headers.extend(rss_headers(request));
        let timeout = request
            .timeout_seconds
            .map(|seconds| Duration::from_secs(seconds.into()));
        let proxy_settings = if request.use_proxy == Some(true) {
            let settings = self.settings()?;
            let url = settings.http_proxy_url.ok_or_else(|| {
                AppError::new(
                    "configuration",
                    "Set a proxy before running this RSS action.",
                )
            })?;
            Some((url, settings.http_proxy_username))
        } else {
            None
        };
        let proxy = if let Some((url, username)) = &proxy_settings {
            let mut proxy = crate::providers::parse_rss_proxy(url)?;
            if let Some(username) = username {
                let password = self.http_proxy_password(url, username)?;
                proxy = proxy.basic_auth(username, &password);
            }
            Some(proxy)
        } else {
            None
        };
        let custom_client = (request.direct || timeout.is_some() || proxy.is_some())
            .then(|| crate::providers::rss_client(request.direct, timeout, proxy))
            .transpose()?;
        let client = custom_client.as_ref().unwrap_or(&self.http);
        let fetch = async {
            let fetch = crate::rss::fetch(client, &url, &feed.name, &headers);
            match timeout {
                Some(timeout) => tokio::time::timeout(timeout, fetch).await.map_err(|_| {
                    AppError::retryable("rss_timeout", "The RSS request timed out.")
                })?,
                None => fetch.await,
            }
        };
        let mut releases = tokio::select! {
            result = fetch => result?,
            _ = cancellation(flag) => return Err(AppError::new("cancelled", "RSS fetch cancelled.")),
        };
        cancelled(flag)?;
        if let Some((url, username)) = proxy_settings {
            let current = self.settings()?;
            if current.http_proxy_url.as_deref() != Some(&url)
                || current.http_proxy_username != username
            {
                return Err(changed());
            }
        }
        if !self
            .db
            .get::<RssFeed>("rss_feeds", &feed.id)?
            .is_some_and(|current| current.enabled && current.revision == feed.revision)
            || self.rss_credential(&feed.id)? != (url, credentials)
        {
            return Err(changed());
        }
        if let Some(site) = site {
            self.validate_site_reference(site)?;
        }
        for release in &mut releases {
            release.info_hash = crate::recognize::info_hash(release);
        }
        Ok(releases)
    }

    pub(super) async fn fetch_workflow_rss(
        &self,
        run_id: &str,
        feed_id: &str,
        max_items: u32,
        match_media: bool,
        request: &WorkflowRssRequest,
        flag: &AtomicBool,
    ) -> Result<Value> {
        let feed = self
            .db
            .get::<RssFeed>("rss_feeds", feed_id)?
            .filter(|feed| feed.enabled)
            .ok_or_else(|| AppError::new("workflow_resources", "Choose an enabled RSS feed."))?;
        let site = self.rss_site_reference(feed_id)?;
        let releases = self
            .read_workflow_feed(&feed, site.as_ref(), request, flag)
            .await?;
        let words = match_media
            .then(|| self.recognition_words(&[]))
            .transpose()?;
        let mut match_cache: HashMap<_, Option<Media>> = HashMap::new();
        let mut unmatched = 0;
        let mut seen = HashSet::new();
        let mut limited = false;
        let mut references = Vec::new();
        for release in releases {
            cancelled(flag)?;
            let public = rss_public_release(feed_id, &release);
            if !seen.insert(public.guid.clone()) {
                continue;
            }
            if seen.len() > max_items as usize {
                limited = true;
                break;
            }
            let media = if let Some(words) = &words {
                let recognized = words.recognize_release(&release)?;
                let key = ReleaseMatchKey::from(&recognized);
                let matched = if let Some(media) = match_cache.get(&key) {
                    media.clone()
                } else {
                    let media = self.match_workflow_release_media(&recognized, flag).await?;
                    match_cache.insert(key, media.clone());
                    media
                };
                let Some(media) = matched else {
                    unmatched += 1;
                    continue;
                };
                Some(media)
            } else {
                None
            };
            references.push(ResourceReference {
                run_id: run_id.into(),
                query: ResourceQuery::Text {
                    query: String::new(),
                },
                source: Source::Rss {
                    feed_id: feed.id.clone(),
                    revision: feed.revision.clone(),
                    site: site.clone(),
                    request: request.clone(),
                },
                resource: WorkflowResource {
                    id: id(),
                    release: public,
                    media,
                },
            });
        }
        let resources: Vec<_> = references
            .iter()
            .map(|reference| &reference.resource)
            .collect();
        let output = json!({"resources": resources, "count": resources.len(), "limited": limited, "unmatched": unmatched});
        super::expressions::check_output(&output)?;
        cancelled(flag)?;
        self.db.write_once(|tx| {
            for reference in &references {
                write_document(tx, "workflow_resources", &reference.resource.id, reference)?;
            }
            Ok(())
        })?;
        Ok(output)
    }
    pub(crate) fn recover_workflow_download_outputs(&self) -> Result<()> {
        for mut run in self.workflow_runs()? {
            if run.state != WorkflowRunState::Interrupted {
                continue;
            }
            let mut changed = false;
            for node in &mut run.nodes {
                if node.output.is_none()
                    && node.state == WorkflowNodeState::Interrupted
                    && run.definition.nodes.iter().any(|definition| {
                        definition.id == node.node_id
                            && matches!(definition.action, WorkflowAction::DownloadResources { .. })
                    })
                {
                    let value = self.workflow_download_output(&run.id, &node.node_id)?;
                    if value["count"].as_u64().is_some_and(|count| count > 0)
                        || value["skipped_count"]
                            .as_u64()
                            .is_some_and(|count| count > 0)
                    {
                        node.output = Some(WorkflowOutput { value });
                        changed = true;
                    }
                }
            }
            if changed {
                self.db
                    .store_workflow_run(&run, false, None, None, None, None)?;
            }
        }
        Ok(())
    }
    fn prowlarr_fingerprint(&self) -> Result<String> {
        let settings = self.settings()?;
        let secret = self.vault.get("prowlarr_key")?;
        Ok(hex::encode(Sha256::digest(
            format!("{}\0{secret}", settings.prowlarr_url).as_bytes(),
        )))
    }
    pub(super) fn resource_reference(
        &self,
        run_id: &str,
        resource: &WorkflowResource,
    ) -> Result<ResourceReference> {
        let settings = self.settings()?;
        if self
            .db
            .get::<RecognitionSnapshot>("workflow_recognition_rules", run_id)?
            .is_none()
            && (!settings.recognition_words.is_empty()
                || !settings.custom_release_groups.is_empty())
        {
            return Err(AppError::new(
                "recognition_changed",
                "This saved resource has no recognition snapshot. Start a new workflow run.",
            ));
        }
        self.pin_workflow_recognition(run_id)?;
        let reference = self
            .db
            .get::<ResourceReference>("workflow_resources", &resource.id)?
            .ok_or_else(changed)?;
        if reference.run_id != run_id
            || serde_json::to_value(resource)? != serde_json::to_value(&reference.resource)?
        {
            return Err(changed());
        }
        Ok(reference)
    }
    pub(super) async fn search_workflow_resources(
        &self,
        run_id: &str,
        request: &WorkflowResourceSearch,
        flag: &AtomicBool,
    ) -> Result<Value> {
        cancelled(flag)?;
        let words = self.pin_workflow_recognition(run_id)?;
        if request.medias.is_empty() && request.query.trim().is_empty() {
            return Ok(
                json!({"resources":[],"count":0,"searched":0,"failures":[],"deferred":[],"truncated":[],"limited":false}),
            );
        }
        let queries = if request.medias.is_empty() {
            vec![(request.query.trim().to_owned(), None)]
        } else {
            request
                .medias
                .iter()
                .map(|media| {
                    (
                        format!("{} {}", media.title, media.year).trim().to_owned(),
                        Some(media.clone()),
                    )
                })
                .collect()
        };
        let prowlarr = if request.include_prowlarr && !self.settings()?.prowlarr_url.is_empty() {
            self.prowlarr_fingerprint().ok()
        } else {
            None
        };
        let mut resources = Vec::new();
        let mut references = Vec::new();
        let mut failures = Vec::new();
        let mut deferred = Vec::new();
        let mut truncated = Vec::new();
        let mut searched = 0;
        let mut seen = HashSet::new();
        let mut limited = false;
        let mut matches: HashMap<_, Option<Media>> = HashMap::new();
        let mut season_years = SeasonYears::new();
        let mut unmatched = 0;
        for (title_query, media) in queries {
            cancelled(flag)?;
            let query = if let Some(media) = &media {
                tokio::select! {
                    biased;
                    _ = cancellation(flag) => return Err(AppError::new("cancelled", "Resource search cancelled.")),
                    query = self.resource_query_for_media(media, &title_query, request.search_imdb) => query?,
                }
            } else {
                ResourceQuery::Text { query: title_query }
            };
            let result = tokio::select! {
                result = self.search_resources_for_media(&query, media.as_ref(), None, request.site_ids.as_deref(), request.include_prowlarr) => result?.0,
                _ = cancellation(flag) => return Err(AppError::new("cancelled", "Resource search cancelled.")),
            };
            cancelled(flag)?;
            if prowlarr.as_ref().is_some_and(|fingerprint| {
                self.prowlarr_fingerprint().as_ref().ok() != Some(fingerprint)
            }) {
                return Err(changed());
            }
            if result.searched == 0
                || (!request.allow_partial
                    && (!result.failures.is_empty() || !result.deferred.is_empty()))
            {
                let retryable = if result.deferred.is_empty() {
                    !result.failures.is_empty()
                        && result.failures.iter().all(|issue| issue.retryable)
                } else {
                    true
                };
                return Err(AppError {
                    code: "workflow_search_incomplete".into(),
                    message: "Resource search failed or returned partial results. Check source status or explicitly allow partial results.".into(),
                    retryable,
                });
            }
            searched += result.searched;
            failures.extend(result.failures);
            deferred.extend(result.deferred);
            truncated.extend(result.truncated);
            for release in result.releases {
                cancelled(flag)?;
                if resources.len() == request.max_items as usize {
                    limited = true;
                    break;
                }
                let supplied_media = media.is_some();
                let mut media = media.clone();
                if media.is_none()
                    && (request.match_keyword_media
                        || request.year.is_some()
                        || request.season.is_some())
                {
                    let recognized = words.recognize_release(&release)?;
                    if request
                        .year
                        .is_some_and(|year| recognized.year != Some(year))
                        || request.season.is_some_and(|season| {
                            automation::aired_release_season(&recognized) != Some(season)
                        })
                        || recognized.season_conflict == Some(true)
                    {
                        continue;
                    }
                    if request.match_keyword_media {
                        let key = ReleaseMatchKey::from(&recognized);
                        media = if let Some(matched) = matches.get(&key) {
                            matched.clone()
                        } else {
                            if matches.len() == 100 {
                                limited = true;
                                break;
                            }
                            let matched =
                                self.match_workflow_release_media(&recognized, flag).await?;
                            matches.insert(key, matched.clone());
                            matched
                        };
                        if media.is_none() {
                            unmatched += 1;
                            continue;
                        }
                    }
                }
                if let Some((kind, media)) = request.kind.as_deref().zip(media.as_ref()) {
                    if media.kind != kind {
                        continue;
                    }
                }
                if let Some(media) = media
                    .as_ref()
                    .filter(|_| supplied_media && request.match_media)
                {
                    let policy = WorkflowSubscriptionPolicy {
                        season: request.season,
                        ..Default::default()
                    };
                    let recognition = words.recognize_release(&release)?;
                    if request
                        .season
                        .zip(recognition.season)
                        .is_some_and(|(expected, actual)| expected != actual)
                    {
                        continue;
                    }
                    let year = self
                        .workflow_season_year(media, &recognition, &mut season_years, flag)
                        .await?;
                    if automation::scope_with_season_year(
                        &super::media::subscription(media, &policy),
                        &recognition,
                        year,
                    )
                    .is_none()
                    {
                        continue;
                    }
                }
                if !seen.insert((release.guid.clone(), media_context(media.as_ref()))) {
                    continue;
                }
                let cached = lock(&self.releases)?
                    .get(&release.guid)
                    .cloned()
                    .ok_or_else(changed)?;
                let source = match cached.origin {
                    Some(origin) => Source::Site(origin),
                    None => Source::Prowlarr(prowlarr.clone().ok_or_else(changed)?),
                };
                let resource = WorkflowResource {
                    id: id(),
                    release,
                    media: media.clone(),
                };
                references.push(ResourceReference {
                    run_id: run_id.into(),
                    resource: resource.clone(),
                    query: query.clone(),
                    source,
                });
                resources.push(resource);
            }
        }
        truncated.sort();
        truncated.dedup();
        let output = json!({"resources":resources,"count":resources.len(),"searched":searched,"failures":failures,"deferred":deferred,"truncated":truncated,"limited":limited,"unmatched":unmatched});
        super::expressions::check_output(&output)?;
        cancelled(flag)?;
        self.check_recognition_words(&words.snapshot(), &[])?;
        self.db.write_once(|tx| {
            for reference in &references {
                write_document(tx, "workflow_resources", &reference.resource.id, reference)?;
            }
            Ok(())
        })?;
        Ok(output)
    }
    pub(super) async fn filter_workflow_resources(
        &self,
        run_id: &str,
        node_id: &str,
        resources: &[WorkflowResource],
        filter: &WorkflowResourceFilter,
        flag: &AtomicBool,
    ) -> Result<Value> {
        let quality = QualityPolicy {
            min_resolution: filter.min_resolution,
            max_resolution: filter.max_resolution,
            sources: filter.sources.clone(),
            ..Default::default()
        };
        let matcher = automation::ReleaseMatcher::new(
            filter.text_match_mode,
            &filter.required,
            &filter.excluded,
            filter.min_seeders,
            &quality,
        )?;
        let title_patterns = title_patterns(filter)?;
        let rules = self.release_rules(&filter.rule_groups)?;
        self.pin_workflow_rule_revision(run_id, rules.revision())?;
        let policy = if rules.needs_classification() {
            let revision =
                self.pin_workflow_classification(run_id, &format!("{run_id}:{node_id}"))?;
            let policy = self.classification_library()?.state.policy;
            self.check_classification_revision(&revision)?;
            Some(policy)
        } else {
            None
        };
        let mut classifications = HashMap::new();
        let mut selected = Vec::new();
        let mut decisions = Vec::new();
        let mut seen = HashSet::new();
        for resource in resources {
            cancelled(flag)?;
            self.resource_reference(run_id, resource)?;
            let release = &resource.release;
            let mut text_match = matcher.text_matches(release)?;
            for pattern in &title_patterns {
                text_match &= pattern.evaluate_content(&release.title)?.matches;
            }
            let classification = if let Some((policy, media)) =
                policy.as_ref().zip(resource.media.as_ref())
            {
                let key = media_context(Some(media));
                if !classifications.contains_key(&key) {
                    let prepared = tokio::select! {
                        result = self.prepare_classification(Some(media), policy, None) => result?,
                        _ = cancellation(flag) => return Err(AppError::new("cancelled", "Workflow classification cancelled.")),
                    };
                    classifications.insert(key.clone(), prepared);
                }
                classifications.get(&key).cloned()
            } else {
                None
            };
            let media = classification
                .as_ref()
                .and_then(|v| v.media.as_ref())
                .or(resource.media.as_ref());
            let facts = crate::filters::rules::media_facts(
                release,
                media,
                classification.as_ref().and_then(|v| v.snapshot.as_ref()),
            );
            let decision = rules.evaluate(
                &facts,
                resource.media.as_ref().map(|media| media.kind.as_str()),
            )?;
            let recognized = rules.words().recognize_release(release)?;
            let priority = decision
                .priority
                .as_ref()
                .map_or(0, |priority| priority.score);
            decisions.push(json!({"resource_id":resource.id,"decision":decision}));
            if seen.insert((release.guid.clone(), media_context(resource.media.as_ref())))
                && decision.matches
                && text_match
                && matcher.quality_matches(release, &recognized)
                && filter
                    .min_size_gib
                    .is_none_or(|min| release.size >= min * 1073741824.0)
                && filter
                    .max_size_gib
                    .is_none_or(|max| release.size <= max * 1073741824.0)
            {
                selected.push((
                    resource,
                    priority,
                    crate::recognize::quality_score(&recognized),
                    classification,
                ));
            }
        }
        selected.sort_by(|a, b| {
            let priority = b.1.cmp(&a.1);
            let quality = b.2.cmp(&a.2);
            let (a, b) = (&a.0.release, &b.0.release);
            let order = match filter.order {
                WorkflowResourceOrder::Quality => quality.then_with(|| b.seeders.cmp(&a.seeders)),
                WorkflowResourceOrder::Seeders => b.seeders.cmp(&a.seeders),
                WorkflowResourceOrder::Smallest => a.size.total_cmp(&b.size),
                WorkflowResourceOrder::Largest => b.size.total_cmp(&a.size),
            };
            priority.then(order).then_with(|| a.guid.cmp(&b.guid))
        });
        let mut counts = HashMap::new();
        selected.retain(|(resource, _, _, _)| {
            let key = if filter.per_media {
                media_context(resource.media.as_ref())
            } else {
                None
            };
            let count = counts.entry(key).or_insert(0_u32);
            *count += 1;
            *count <= filter.limit
        });
        cancelled(flag)?;
        self.pin_workflow_recognition(run_id)?;
        self.check_rule_revision(rules.revision())?;
        if let Some(policy) = &policy {
            self.check_classification_revision(&policy.revision)?;
        }
        for (resource, _, _, classification) in &selected {
            self.record_workflow_rule_guard(
                run_id,
                node_id,
                resource,
                &filter.rule_groups,
                &rules,
                classification.as_ref(),
            )?;
        }
        let selected: Vec<_> = selected
            .into_iter()
            .map(|(resource, _, _, _)| resource)
            .collect();
        Ok(
            json!({"resources":selected,"count":selected.len(),"input_count":resources.len(),"rule_decisions":decisions}),
        )
    }
    pub(super) async fn resolve_workflow_resource(
        &self,
        reference: &ResourceReference,
        flag: &AtomicBool,
    ) -> Result<CachedRelease> {
        if let Source::Rss {
            feed_id,
            revision,
            site,
            request,
        } = &reference.source
        {
            let feed = self
                .db
                .get::<RssFeed>("rss_feeds", feed_id)?
                .filter(|feed| feed.enabled && &feed.revision == revision)
                .ok_or_else(changed)?;
            let releases = self
                .read_workflow_feed(&feed, site.as_ref(), request, flag)
                .await?;
            let release = releases
                .into_iter()
                .find(|release| {
                    same_release(
                        &reference.resource.release,
                        &rss_public_release(feed_id, release),
                    )
                })
                .ok_or_else(changed)?;
            return Ok(CachedRelease {
                release,
                origin: site.clone(),
            });
        }
        match &reference.source {
            Source::Site(source) => self.validate_site_reference(source)?,
            Source::Prowlarr(fingerprint) if &self.prowlarr_fingerprint()? != fingerprint => {
                return Err(changed())
            }
            _ => {}
        }
        // Always re-search the original source. The public handle never restores a private URL.
        let sites = match &reference.source {
            Source::Site(source) => vec![source.id.clone()],
            _ => vec![],
        };
        let result = tokio::select! {
            result = self.search_resources_for_media(&reference.query,reference.resource.media.as_ref(),None,Some(&sites),matches!(reference.source,Source::Prowlarr(_))) => result?.0,
            _ = cancellation(flag) => return Err(AppError::new("cancelled","Resource refresh cancelled.")),
        };
        if !result.failures.is_empty()
            || !result
                .releases
                .iter()
                .any(|release| same_release(&reference.resource.release, release))
        {
            return Err(changed());
        }
        match &reference.source {
            Source::Site(source) => self.validate_site_reference(source)?,
            Source::Prowlarr(fingerprint) if &self.prowlarr_fingerprint()? != fingerprint => {
                return Err(changed())
            }
            _ => {}
        }
        let cached = lock(&self.releases)?
            .get(&reference.resource.release.guid)
            .cloned()
            .ok_or_else(changed)?;
        let same_source = match (&reference.source, &cached.origin) {
            (Source::Site(source), Some(origin)) => {
                source.id == origin.id && source.revision == origin.revision
            }
            (Source::Prowlarr(_), None) => true,
            _ => false,
        };
        let mut public = cached.release.clone();
        public.guid = reference.resource.release.guid.clone();
        if !same_source || !same_release(&reference.resource.release, &public) {
            return Err(changed());
        }
        Ok(cached)
    }
    pub(super) fn workflow_download_output(&self, run_id: &str, node_id: &str) -> Result<Value> {
        let prefix = format!("{run_id}:{node_id}:");
        let attempts = self
            .db
            .list_id_prefix::<String>("workflow_download_attempts", &prefix)?;
        let total = attempts.len() as u32;
        let mut tasks = Vec::new();
        for (_, task_id) in attempts.into_iter().take(100) {
            if let Some(task) = self.db.get::<DownloadTask>("download_tasks", &task_id)? {
                tasks.push(json!({
                    "task_id": task.id,
                    "release_id": task.release_id,
                    "state": task.state,
                    "error_code": task.error_code
                }));
            }
        }
        let skips = self
            .db
            .list_id_prefix::<Value>("workflow_download_skips", &prefix)?;
        let skipped_count = skips.len() as u32;
        let skipped = skips
            .into_iter()
            .take(100)
            .map(|(_, value)| value)
            .collect::<Vec<_>>();
        let task_ids: Vec<_> = tasks
            .iter()
            .filter_map(|task| task.get("task_id"))
            .collect();
        Ok(json!({
            "task_ids": task_ids,
            "tasks": tasks,
            "count": total,
            "limited": total as usize > tasks.len(),
            "skipped": skipped,
            "skipped_count": skipped_count,
            "skips_limited": skipped_count as usize > skipped.len()
        }))
    }
}
