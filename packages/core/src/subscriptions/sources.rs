//! Subscription search scope and RSS routing, shared with workflow-created subscriptions.
use crate::{models::*, AppError, Engine, Result};
use std::{collections::HashSet, sync::atomic::AtomicBool};

#[derive(Clone, Copy)]
pub(crate) struct RssRun<'a> {
    pub feed: &'a RssFeed,
    pub url: &'a str,
    pub site: Option<&'a crate::service::SiteReference>,
}

pub(crate) struct SubscriptionListings<'a> {
    pub releases: Vec<Release>,
    pub rss: Option<RssRun<'a>>,
}

pub(crate) fn accepts_site(policy: &SubscriptionSourcePolicy, id: &str) -> bool {
    policy
        .site_ids
        .as_ref()
        .is_none_or(|ids| ids.iter().any(|site| site == id))
}

#[derive(Default)]
pub(crate) struct SiteListings {
    pub releases: Vec<(String, Vec<Release>)>,
    pub failed: Vec<String>,
}

impl SiteListings {
    pub(crate) fn candidates(&self, policy: &SubscriptionSourcePolicy) -> Vec<Release> {
        if !policy.allow_partial && self.failed.iter().any(|id| accepts_site(policy, id)) {
            return Vec::new();
        }
        self.releases
            .iter()
            .filter(|(id, _)| accepts_site(policy, id))
            .flat_map(|(_, releases)| releases.iter().cloned())
            .collect()
    }
}

#[derive(Clone, Copy)]
pub(crate) struct SubscriptionRun<'a> {
    pub classification: &'a crate::classification::PreparedClassification,
    pub recognition_rules: &'a RecognitionSnapshot,
    pub rule_revision: Option<&'a str>,
    pub sub: &'a Subscription,
    pub cancelled: &'a AtomicBool,
    pub rss: Option<RssRun<'a>>,
}

pub(crate) struct SubscriptionSources {
    pub releases: Vec<Release>,
    pub deferred: Vec<SiteSearchDeferral>,
    pub imdb_id: Option<String>,
}

pub(crate) fn validate(
    policy: &SubscriptionSourcePolicy,
    source: &SubscriptionSource,
) -> Result<()> {
    let valid_ids = |ids: &Option<Vec<String>>| {
        ids.as_ref().is_none_or(|ids| {
            let mut seen = HashSet::new();
            ids.len() <= 100
                && ids.iter().all(|id| {
                    !id.is_empty()
                        && id.trim() == id
                        && id.len() <= 128
                        && !id.chars().any(char::is_control)
                        && seen.insert(id)
                })
        })
    };
    if !valid_ids(&policy.site_ids)
        || !valid_ids(&policy.rss_feed_ids)
        || (*source != SubscriptionSource::Rss
            && !policy.include_prowlarr
            && policy.site_ids.as_ref().is_some_and(Vec::is_empty))
        || (*source != SubscriptionSource::Search
            && policy.rss_feed_ids.as_ref().is_some_and(Vec::is_empty))
    {
        return Err(AppError::new("subscription_sources", "Select at least one source for each active subscription mode. Source IDs must be unique, nonempty and bounded."));
    }
    Ok(())
}

pub(crate) fn accepts_feed(sub: &Subscription, feed_id: &str) -> bool {
    sub.enabled
        && sub.source != SubscriptionSource::Search
        && sub
            .source_policy
            .rss_feed_ids
            .as_ref()
            .is_none_or(|ids| ids.iter().any(|id| id == feed_id))
}

impl Engine {
    pub(crate) fn rss_site_reference(
        &self,
        feed_id: &str,
    ) -> Result<Option<crate::service::SiteReference>> {
        let binding = self
            .db
            .list::<crate::sites::rss::SiteRssBinding>("site_rss")?
            .into_iter()
            .find(|binding| binding.feed_id == feed_id);
        let Some(binding) = binding else {
            return Ok(None);
        };
        let site = self
            .db
            .get::<Site>("sites", &binding.site_id)?
            .filter(|site| site.config.enabled)
            .ok_or_else(|| {
                AppError::new(
                    "site_changed",
                    "The generated feed's site was removed or disabled.",
                )
            })?;
        Ok(Some(crate::service::SiteReference {
            id: site.config.id,
            revision: site.revision,
        }))
    }
    pub(crate) fn check_subscription_search_sources(&self, sub: &Subscription) -> Result<()> {
        if let Some(ids) = &sub.source_policy.site_ids {
            let sites = self.db.list::<Site>("sites")?;
            if ids.iter().any(|id| {
                !sites
                    .iter()
                    .any(|site| site.config.enabled && &site.config.id == id)
            }) {
                return Err(AppError::new(
                    "site_changed",
                    "A selected site was disabled or removed before subscription submission.",
                ));
            }
        }
        Ok(())
    }
    pub(crate) fn check_subscription_feeds(&self, sub: &Subscription) -> Result<()> {
        let feeds = self.rss_feeds()?;
        if sub.source_policy.rss_feed_ids.as_ref().is_some_and(|ids| {
            ids.iter()
                .any(|id| !feeds.iter().any(|feed| feed.enabled && &feed.id == id))
        }) || !feeds
            .iter()
            .any(|feed| feed.enabled && accepts_feed(sub, &feed.id))
        {
            return Err(AppError::new("subscription_feed_unavailable", "A selected RSS feed is paused or removed, or no enabled feeds are configured. Review this subscription's sources."));
        }
        Ok(())
    }

    pub(crate) fn check_subscription_feed(
        &self,
        sub: &Subscription,
        run: RssRun<'_>,
    ) -> Result<()> {
        if let Some(site) = run.site {
            self.validate_site_reference(site)?;
        }
        self.check_subscription_feeds(sub)?;
        let current = self.db.get::<RssFeed>("rss_feeds", &run.feed.id)?;
        if !current.is_some_and(|feed| feed.enabled && feed.revision == run.feed.revision)
            || !accepts_feed(sub, &run.feed.id)
            || self.rss_url(&run.feed.id)?.as_str() != run.url
        {
            return Err(AppError::new("subscription_feed_changed", "The RSS feed changed or was paused/removed during this run. Review its configuration before retrying."));
        }
        Ok(())
    }

    pub(crate) async fn search_subscription_sources(
        &self,
        sub: &Subscription,
        pending_site_ids: Option<&[String]>,
        job_id: &str,
    ) -> Result<SubscriptionSources> {
        let policy = &sub.source_policy;
        let pending_site_ids = pending_site_ids.filter(|_| policy.allow_partial);
        let query = self
            .resource_query_for_media(&sub.media, &sub.query, sub.search_imdb)
            .await?;
        // Metadata resolution can outlive a user edit, removal or pause.
        if !self
            .db
            .get::<Subscription>("subscriptions", &sub.id)?
            .is_some_and(|latest| latest.enabled && latest.revision == sub.revision)
        {
            return Err(AppError::new("subscription_changed", "The subscription changed during search preparation. Run it again with its current settings."));
        }
        let (result, summaries) = self
            .search_resources_for_media(
                &query,
                Some(&sub.media),
                Some(sub),
                pending_site_ids.or(policy.site_ids.as_deref()),
                pending_site_ids.is_none() && policy.include_prowlarr,
            )
            .await?;
        self.db
            .record_subscription_search_sources(job_id, summaries)?;
        self.emit("jobs", "Subscription search sources updated");
        if result.searched == 0 {
            if let Some(issue) = result.failures.first() {
                return Err(AppError { code: issue.code.clone(), message: "All selected subscription search sources failed. Review their connection status.".into(), retryable: issue.retryable });
            }
            if !result.deferred.is_empty() {
                return Ok(SubscriptionSources {
                    releases: Vec::new(),
                    deferred: result.deferred,
                    imdb_id: None,
                });
            }
            return Err(AppError::new(
                "site_configuration",
                "No subscription search source is available.",
            ));
        }
        let incomplete = !result.failures.is_empty() || !result.truncated.is_empty();
        if incomplete && !policy.allow_partial {
            let mut error = AppError::new("subscription_search_incomplete", "A selected search source failed or reached its result limit. No resources were submitted. Review source connections or allow partial results.");
            error.retryable = result.failures.iter().any(|issue| issue.retryable);
            return Err(error);
        }
        if policy.allow_partial && (incomplete || !result.deferred.is_empty()) {
            self.notify_localized("warning", "Some subscription sources failed or reached a result limit; using available selected results.", Some(LocalizedMessage::Error { code: "subscription_search_partial".into(), message: "Some subscription sources failed or reached a result limit; using available selected results.".into() }))?;
        }
        Ok(SubscriptionSources {
            imdb_id: match query {
                ResourceQuery::Imdb { id, .. } => Some(id),
                _ => None,
            },
            releases: if result.deferred.is_empty() || policy.allow_partial {
                result.releases
            } else {
                Vec::new()
            },
            deferred: result.deferred,
        })
    }
}
