use super::*;
use crate::{
    db::write_document,
    models::{Release, ResourceSearchResult, RssFeed, Site, SubscriptionSourcePolicy},
    service::{lock, CachedRelease, SiteReference},
    subscriptions::sources::SubscriptionListings,
};
use std::collections::BTreeMap;

const SEARCHES: &str = "music_resource_searches";
const ATTEMPTS: &str = "music_resource_search_attempts";

#[derive(Clone, Serialize, Deserialize)]
pub(crate) enum Source {
    Site(SiteReference),
    Prowlarr(String),
    Rss {
        feed: RssFeed,
        url_fingerprint: String,
        site: Option<SiteReference>,
    },
}

impl Source {
    pub(crate) fn capture(engine: &Engine, cached: &CachedRelease) -> Result<Self> {
        match &cached.origin {
            Some(origin) => {
                engine.validate_site_reference(origin)?;
                Ok(Self::Site(origin.clone()))
            }
            None => Ok(Self::Prowlarr(
                prowlarr_fingerprint(engine)?.ok_or_else(|| failure("music_resource_changed"))?,
            )),
        }
    }

    pub(crate) fn routing_origin(&self) -> Option<&SiteReference> {
        match self {
            Self::Rss { site, .. } => site.as_ref(),
            _ => None,
        }
    }

    pub(crate) fn check(&self, engine: &Engine, cached: &CachedRelease) -> Result<()> {
        match (self, &cached.origin) {
            (Self::Site(expected), Some(origin))
                if expected.id == origin.id && expected.revision == origin.revision =>
            {
                engine.validate_site_reference(expected)?;
            }
            (Self::Prowlarr(expected), None)
                if prowlarr_fingerprint(engine)?.as_ref() == Some(expected) => {}
            (source @ Self::Rss { .. }, None) => source.check_feed(engine)?,
            _ => return Err(failure("music_resource_changed")),
        }
        Ok(())
    }

    pub(crate) fn check_feed(&self, engine: &Engine) -> Result<()> {
        if let Self::Rss {
            feed,
            url_fingerprint,
            site,
        } = self
        {
            let latest: RssFeed = engine
                .db
                .get("rss_feeds", &feed.id)?
                .ok_or_else(|| failure("music_resource_changed"))?;
            let current_site = engine.rss_site_reference(&feed.id)?;
            if !latest.enabled
                || latest.revision != feed.revision
                || fingerprint(&engine.rss_url(&feed.id)?)? != *url_fingerprint
                || fingerprint(&current_site)? != fingerprint(site)?
            {
                return Err(failure("music_resource_changed"));
            }
            if let Some(site) = site {
                engine.validate_site_reference(site)?;
            }
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct Member {
    fingerprint: String,
    source: Source,
    #[serde(default)]
    candidate: Option<MusicResourceCandidate>,
}

#[derive(Serialize, Deserialize)]
struct SavedSearch {
    version: u32,
    #[serde(default)]
    id: String,
    #[serde(default)]
    matching_version: u32,
    #[serde(default)]
    policy: MusicAudioPolicy,
    target_id: String,
    target_fingerprint: String,
    members: BTreeMap<String, Member>,
}

fn prowlarr_fingerprint(engine: &Engine) -> Result<Option<String>> {
    let settings = engine.settings()?;
    if settings.prowlarr_url.is_empty() {
        return Ok(None);
    }
    // Retain partial search failures when this provider has no usable credential.
    let credential = engine.vault.get("prowlarr_key").map_err(|error| error.code);
    Ok(Some(fingerprint(&(settings.prowlarr_url, credential))?))
}

pub(crate) fn providers_fingerprint(engine: &Engine) -> Result<String> {
    let mut sites = engine
        .db
        .list::<Site>("sites")?
        .into_iter()
        .filter(|site| site.config.enabled)
        .map(|site| (site.config.id, site.revision))
        .collect::<Vec<_>>();
    sites.sort();
    fingerprint(&(sites, prowlarr_fingerprint(engine)?))
}

pub(crate) fn resource_fingerprint(cached: &CachedRelease) -> Result<String> {
    fingerprint(&(&cached.release, &cached.origin))
}

pub(crate) fn public_release(cached: &CachedRelease, public_id: &str) -> Release {
    let mut release = cached.release.clone();
    release.guid = public_id.into();
    release.download_url.clear();
    // Provider descriptions can contain authenticated tracker/download links.
    release.description.clear();
    release
}

fn candidate(
    target: &MusicAcquisitionTarget,
    mut release: Release,
    policy: &MusicAudioPolicy,
) -> MusicResourceCandidate {
    let matching = matching::match_resource(target, &release.title);
    let audio = if release.title.len() > MAX_RESOURCE_TITLE_BYTES {
        // Keep a displayable preview while retaining the rejection computed
        // from the complete evidence. Never match a truncated title.
        release.title = release.title.chars().take(512).collect::<String>() + "…";
        MusicResourceAudioFacts::default()
    } else {
        audio::audio_facts(&release.title)
    };
    let policy_evaluation = policy::evaluate(policy, &audio);
    MusicResourceCandidate {
        title_matches: matching.title_matches,
        artist_matches: matching.artist_matches,
        // Matching listing metadata cannot establish exact edition ownership.
        edition: MusicResourceEdition::Unproven,
        release,
        audio,
        matching,
        policy_evaluation,
    }
}

pub(super) async fn search(
    engine: &Engine,
    target_id: &str,
    query: Option<&str>,
    policy: MusicAudioPolicy,
) -> Result<MusicResourceSearch> {
    search_scoped(engine, target_id, query, policy, None, None).await
}

pub(super) async fn search_scoped(
    engine: &Engine,
    target_id: &str,
    query: Option<&str>,
    policy: MusicAudioPolicy,
    scope: Option<&SubscriptionSourcePolicy>,
    listings: Option<SubscriptionListings<'_>>,
) -> Result<MusicResourceSearch> {
    policy::validate(&policy)?;
    if let Some(scope) = scope {
        crate::subscriptions::sources::validate(scope, &crate::models::SubscriptionSource::Search)?;
    }
    let saved = saved_target(engine, target_id, true)?;
    let query = match query {
        Some(query) => crate::music::query(query)?,
        None => {
            let artist = saved
                .target
                .release
                .artist_name
                .as_deref()
                .filter(|value| !value.trim().is_empty())
                .unwrap_or(&saved.target.album.artist_name);
            // Both components are bounded; retain the provider's original script.
            let artist = artist.chars().take(80).collect::<String>();
            let title = saved
                .target
                .release
                .title
                .chars()
                .take(119)
                .collect::<String>();
            crate::music::query(&format!("{artist} {title}"))?
        }
    };
    let providers = providers_fingerprint(engine)?;
    let search_id = id();
    // A newer request supersedes this search even if its response arrives
    // sooner. Failed or abandoned searches require a fresh explicit review.
    engine.db.put(ATTEMPTS, target_id, &search_id)?;
    let feed_source = listings
        .as_ref()
        .and_then(|listings| listings.rss)
        .map(|rss| -> Result<Source> {
            Ok(Source::Rss {
                feed: rss.feed.clone(),
                url_fingerprint: fingerprint(&rss.url)?,
                site: rss.site.cloned(),
            })
        })
        .transpose()?;
    if let Some(source) = &feed_source {
        source.check_feed(engine)?;
    }
    let result = if let Some(listings) = listings {
        ResourceSearchResult {
            releases: listings.releases,
            tags: Default::default(),
            failures: vec![],
            truncated: vec![],
            deferred: vec![],
            searched: 1,
            next_site_ids: None,
        }
    } else if let Some(scope) = scope {
        engine
            .search_music_sites(&query, scope.site_ids.as_deref(), scope.include_prowlarr)
            .await?
    } else {
        engine.search_music_sites(&query, None, true).await?
    };
    if let Some(scope) = scope {
        if result.searched == 0 {
            if let Some(deferred) = result.deferred.first() {
                return Err(crate::AppError {
                    code: "site_search_deferred".into(),
                    message: format!(
                        "The selected site is temporarily busy or cooling down. Try again after {}.",
                        deferred.retry_at
                    ),
                    retryable: true,
                });
            }
            return Err(result
                .failures
                .first()
                .map(|issue| AppError {
                    code: issue.code.clone(),
                    message:
                        "All selected music subscription sources failed. Check their connections."
                            .into(),
                    retryable: issue.retryable,
                })
                .unwrap_or_else(|| {
                    AppError::new(
                        "site_configuration",
                        "No selected music search provider is available.",
                    )
                }));
        }
        if !scope.allow_partial && (!result.failures.is_empty() || !result.truncated.is_empty()) {
            return Err(AppError::new("subscription_search_incomplete", "A selected music search source failed or reached its result limit. No resources were submitted."));
        }
    }
    if providers_fingerprint(engine)? != providers
        || saved_target(engine, target_id, true)?.fingerprint != saved.fingerprint
    {
        return Err(failure("music_resource_changed"));
    }
    let prowlarr = prowlarr_fingerprint(engine)?;
    let cached_releases = {
        let cache = lock(&engine.releases)?;
        result
            .releases
            .into_iter()
            .map(|release| {
                let cached = cache
                    .get(&release.guid)
                    .cloned()
                    .ok_or_else(|| failure("music_resource_changed"))?;
                Ok((release, cached))
            })
            .collect::<Result<Vec<_>>>()?
    };
    let mut prepared = Vec::new();
    for (release, cached) in cached_releases {
        let public = public_release(&cached, &release.guid);
        let mut returned = release;
        returned.description.clear();
        if fingerprint(&public)? != fingerprint(&returned)? {
            return Err(failure("music_resource_changed"));
        }
        let source = if let Some(source) = &feed_source {
            if cached.origin.is_some() {
                return Err(failure("music_resource_changed"));
            }
            source.clone()
        } else {
            match &cached.origin {
                Some(origin) => {
                    engine.validate_site_reference(origin)?;
                    Source::Site(origin.clone())
                }
                None => Source::Prowlarr(
                    prowlarr
                        .clone()
                        .ok_or_else(|| failure("music_resource_changed"))?,
                ),
            }
        };
        prepared.push((public, resource_fingerprint(&cached)?, source));
    }
    let matching_target = saved.target.clone();
    let matching_policy = policy.clone();
    let (members, candidates) = tokio::task::spawn_blocking(move || {
        let mut members = BTreeMap::new();
        let mut candidates = Vec::new();
        for (release, fingerprint, source) in prepared {
            let candidate = candidate(&matching_target, release, &matching_policy);
            members.insert(
                candidate.release.guid.clone(),
                Member {
                    fingerprint,
                    source,
                    candidate: Some(candidate.clone()),
                },
            );
            candidates.push(candidate);
        }
        (members, candidates)
    })
    .await
    .map_err(|_| AppError::new("internal", "The music resource matching worker failed."))?;
    if providers_fingerprint(engine)? != providers
        || saved_target(engine, target_id, true)?.fingerprint != saved.fingerprint
    {
        return Err(failure("music_resource_changed"));
    }
    {
        if let Some(source) = &feed_source {
            source.check_feed(engine)?;
        }
        engine.db.write_once(|tx| {
            if tx.get::<String>(ATTEMPTS, target_id)?.as_deref() != Some(&search_id) {
                return Err(failure("music_resource_changed"));
            }
            write_document(
                tx,
                SEARCHES,
                target_id,
                &SavedSearch {
                    version: 2,
                    id: search_id.clone(),
                    matching_version: MATCHING_VERSION,
                    policy: policy.clone(),
                    target_id: target_id.into(),
                    target_fingerprint: saved.fingerprint.clone(),
                    members,
                },
            )
        })?;
    }
    Ok(MusicResourceSearch {
        id: search_id,
        matching_version: MATCHING_VERSION,
        policy,
        target: saved.target,
        query,
        candidates,
        failures: result.failures,
        truncated: result.truncated,
        searched: result.searched,
    })
}

pub(super) fn prepare_submission(
    engine: &Engine,
    target_id: &str,
    release_id: &str,
    expected_search: &str,
    allow_candidate: bool,
) -> Result<MusicSubmission> {
    let saved = saved_target(engine, target_id, true)?;
    let search: SavedSearch = engine
        .db
        .get(SEARCHES, target_id)?
        .ok_or_else(|| failure("music_resource_membership"))?;
    if search.version != 2
        || search.matching_version != MATCHING_VERSION
        || expected_search != search.id
        || search.target_id != target_id
        || search.target_fingerprint != saved.fingerprint
        || engine.db.get::<String>(ATTEMPTS, target_id)?.as_deref() != Some(&search.id)
    {
        return Err(failure("music_resource_changed"));
    }
    let member = search
        .members
        .get(release_id)
        .ok_or_else(|| failure("music_resource_membership"))?;
    let candidate = member
        .candidate
        .as_ref()
        .ok_or_else(|| failure("music_resource_changed"))?;
    check_decision(candidate, allow_candidate)?;
    let context = MusicSubmission {
        target_id: target_id.into(),
        target_fingerprint: saved.fingerprint,
        release_id: release_id.into(),
        resource_fingerprint: member.fingerprint.clone(),
        source: member.source.clone(),
        review: MusicResourceReview {
            search_id: search.id,
            matching_version: search.matching_version,
            policy: search.policy,
            candidate: candidate.clone(),
            allow_candidate,
            reviewed_at: now(),
        },
        subscription: None,
    };
    let cached = lock(&engine.releases)?
        .get(release_id)
        .cloned()
        .ok_or_else(|| AppError::new("expired_search", "Search again to refresh this resource."))?;
    context.check(engine, &cached)?;
    Ok(context)
}

fn check_decision(candidate: &MusicResourceCandidate, allow_candidate: bool) -> Result<()> {
    if candidate.matching.status == MusicResourceMatchStatus::Rejected {
        return Err(failure("music_resource_rejected"));
    }
    if !candidate.policy_evaluation.accepted {
        return Err(failure("music_resource_policy"));
    }
    if candidate.matching.status == MusicResourceMatchStatus::Candidate && !allow_candidate {
        return Err(failure("music_resource_review"));
    }
    Ok(())
}

impl MusicSubmission {
    pub(crate) fn cancelled(&self) -> Option<&std::sync::atomic::AtomicBool> {
        self.subscription
            .as_ref()
            .map(|guard| guard.cancelled.as_ref())
    }

    pub(crate) fn routing_origin(&self) -> Option<&SiteReference> {
        self.source.routing_origin()
    }

    pub(crate) fn check(&self, engine: &Engine, cached: &CachedRelease) -> Result<()> {
        if let Some(subscription) = &self.subscription {
            subscription.check(engine)?;
        }
        let target = saved_target(engine, &self.target_id, true)?;
        let search: SavedSearch = engine
            .db
            .get(SEARCHES, &self.target_id)?
            .ok_or_else(|| failure("music_resource_changed"))?;
        let rebuilt = candidate(
            &target.target,
            public_release(cached, &self.release_id),
            &self.review.policy,
        );
        if search.version != 2
            || search.id != self.review.search_id
            || engine
                .db
                .get::<String>(ATTEMPTS, &self.target_id)?
                .as_deref()
                != Some(&self.review.search_id)
            || search.target_id != self.target_id
            || search.matching_version != MATCHING_VERSION
            || search.target_fingerprint != self.target_fingerprint
            || self.review.matching_version != MATCHING_VERSION
            || fingerprint(&search.policy)? != fingerprint(&self.review.policy)?
            || fingerprint(&rebuilt)? != fingerprint(&self.review.candidate)?
            || target.fingerprint != self.target_fingerprint
            || resource_fingerprint(cached)? != self.resource_fingerprint
        {
            return Err(failure("music_resource_changed"));
        }
        check_decision(&rebuilt, self.review.allow_candidate)?;
        let latest = lock(&engine.releases)?
            .get(&self.release_id)
            .cloned()
            .ok_or_else(|| {
                AppError::new("expired_search", "Search again to refresh this resource.")
            })?;
        if resource_fingerprint(&latest)? != self.resource_fingerprint {
            return Err(failure("music_resource_changed"));
        }
        self.source.check(engine, cached)
    }
}
