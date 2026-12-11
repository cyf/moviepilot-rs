//! Reviewed generation of private tracker feeds. URLs never cross the command boundary.
mod mtorrent;
mod parser;
mod torrentleech;
mod types;
use crate::{
    models::*,
    providers::SiteProvider,
    service::{id, lock, now},
    AppError, Engine, Result,
};
pub(super) use mtorrent::{extract as mtorrent_extract, payload as mtorrent_payload};
pub(super) use parser::{endpoint, extract, parameters};

pub(crate) fn supports_generated_rss(config: &crate::models::SiteConfig) -> bool {
    match config.kind {
        SiteKind::NexusPhp | SiteKind::Hddolby => true,
        SiteKind::Unit3d => url::Url::parse(&config.url).is_ok_and(|url| {
            url.host_str()
                .is_some_and(|host| host.trim_start_matches("www.") == "monikadesign.uk")
        }),
        _ => false,
    }
}
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};
pub(super) use torrentleech::extract as torrentleech_extract;
pub(crate) use types::SiteRssBinding;
pub use types::{SiteRssOptions, SiteRssPreview, SiteRssResult, SiteRssReview};

struct Pending {
    preview: SiteRssPreview,
    url: String,
    source: Option<SiteRssBinding>,
}

#[cfg(test)]
#[path = "../../../tests/unit/sites/rss/mod.rs"]
mod tests;

#[derive(Default)]
pub(crate) struct Reviews {
    pending: HashMap<String, Pending>,
}
fn failure(code: &str) -> AppError {
    AppError::new(code, "Generate a fresh RSS preview from the site's current connection. Private feed addresses remain in the OS credential store.")
}
fn cancel(flag: &AtomicBool) -> Result<()> {
    if flag.load(Ordering::Relaxed) {
        Err(failure("cancelled"))
    } else {
        Ok(())
    }
}
impl Engine {
    fn rss_site(&self, site_id: &str, revision: Option<&str>) -> Result<Site> {
        let site = self
            .db
            .get::<Site>("sites", site_id)?
            .ok_or_else(|| failure("site_rss_changed"))?;
        if revision.is_some_and(|rev| site.revision != rev) || !site.config.enabled {
            return Err(failure("site_rss_changed"));
        }
        if !supports_generated_rss(&site.config)
            && !matches!(
                site.config.kind,
                SiteKind::Mtorrent | SiteKind::TorrentLeech
            )
        {
            return Err(failure("site_rss_unsupported"));
        }
        if !site.credential_saved {
            return Err(failure("credentials"));
        }
        Ok(site)
    }
    pub fn start_site_rss(self: &Arc<Self>, site_id: &str) -> Result<Job> {
        self.launch_site_rss(site_id, None).map(|(job, _)| job)
    }

    pub(crate) async fn generate_cookiecloud_site_rss(
        self: &Arc<Self>,
        site_id: &str,
        cancelled: Arc<AtomicBool>,
        config_revision: String,
    ) -> Result<()> {
        if self
            .db
            .get::<SiteRssBinding>("site_rss", site_id)?
            .is_some()
        {
            return Ok(());
        }
        let (_, worker) = self.launch_site_rss(site_id, Some((cancelled, config_revision)))?;
        worker.await.map_err(|_| failure("site_rss_interrupted"))?
    }

    fn launch_site_rss(
        self: &Arc<Self>,
        site_id: &str,
        automatic: Option<(Arc<AtomicBool>, String)>,
    ) -> Result<(Job, tokio::task::JoinHandle<Result<()>>)> {
        let site = self.rss_site(site_id, None)?;
        let source = self.db.get::<SiteRssBinding>("site_rss", site_id)?;
        if automatic.is_some() && source.is_some() {
            return Err(failure("site_rss_changed"));
        }
        let provider = self.site_provider(&site)?;
        let permit = self
            .site_search_gate
            .clone()
            .try_acquire_owned()
            .map_err(|_| failure("busy"))?;
        let existing_feed = source
            .as_ref()
            .map(|source| self.db.get::<RssFeed>("rss_feeds", &source.feed_id))
            .transpose()?
            .flatten();
        let job = self.job("site_rss", &site.config.name)?;
        let flag = automatic
            .as_ref()
            .map(|(flag, _)| flag.clone())
            .unwrap_or_else(|| Arc::new(AtomicBool::new(false)));
        lock(&self.cancellations)?.insert(job.id.clone(), flag.clone());
        let engine = self.clone();
        let task = job.clone();
        let worker = tokio::spawn(async move {
            let result = async {
                cancel(&flag)?;
                let read = async {
                    let url = provider.rss_feed().await?;
                    // Passkey feeds must work without borrowing the browser session.
                    let client = reqwest::Client::builder()
                        .redirect(reqwest::redirect::Policy::none())
                        .timeout(Duration::from_secs(site.config.timeout_seconds.into()))
                        .build()?;
                    let releases = crate::rss::fetch(&client, &url, &site.config.name, &[]).await?;
                    Ok::<_, AppError>((url, releases))
                };
                let (url, releases) = tokio::select! {
                    result = tokio::time::timeout(Duration::from_secs(site.config.timeout_seconds.into()), read) => result.map_err(|_| failure("timeout"))??,
                    _ = async { while !flag.load(Ordering::Relaxed) { tokio::time::sleep(Duration::from_millis(25)).await; } } => return Err(failure("cancelled")),
                };
                cancel(&flag)?;
                let at = chrono::Utc::now();
                let preview = SiteRssPreview {
                    id: task.id.clone(), site_id: site.config.id.clone(), site_revision: site.revision.clone(), site_name: site.config.name.clone(),
                    host: url::Url::parse(&url).map_err(|_| failure("site_rss_response"))?.host_str().unwrap_or_default().into(),
                    created_at: at.to_rfc3339(), expires_at: (at + chrono::Duration::minutes(5)).to_rfc3339(),
                    item_count: releases.len() as u32, samples: releases.iter().take(5).map(|release| release.title.chars().filter(|c| !c.is_control()).take(200).collect()).collect(), existing_feed,
                };
                {
                    let _sites = lock(&engine.site_config_gate)?;
                    engine.rss_site(&site.config.id, Some(&site.revision))?;
                    let mut cache = lock(&engine.site_rss_reviews)?;
                    cache.pending.retain(|_, pending| pending.preview.expires_at > now());
                    if cache.pending.len() >= 8 { return Err(failure("site_rss_limit")); }
                    cache.pending.insert(task.id.clone(), Pending { preview, url, source });
                }
                if let Some((_, revision)) = automatic {
                    let saved = (|| {
                        let _cookiecloud = lock(&engine.cookiecloud_config_gate)?;
                        engine.check_cookiecloud_revision(&revision)?;
                        cancel(&flag)?;
                        engine.save_site_rss(&task.id, SiteRssOptions {
                            name: site.config.name, enabled: true, interval_minutes: 15,
                        })
                    })();
                    if saved.is_err() {
                        engine.discard_site_rss(&task.id)?;
                    }
                    saved?;
                }
                Ok(())
            }.await;
            if let Ok(mut flags) = lock(&engine.cancellations) {
                flags.remove(&task.id);
            }
            drop(permit);
            let finished = engine.finish(task, &result);
            result.and(finished.map(|_| ()))
        });
        Ok((job, worker))
    }
    pub fn site_rss_review(&self, job_id: &str) -> Result<SiteRssReview> {
        let job = self
            .db
            .get::<Job>("jobs", job_id)?
            .filter(|job| job.kind == "site_rss")
            .ok_or_else(|| failure("not_found"))?;
        let mut cache = lock(&self.site_rss_reviews)?;
        cache
            .pending
            .retain(|_, pending| pending.preview.expires_at > now());
        Ok(SiteRssReview {
            job,
            preview: cache
                .pending
                .get(job_id)
                .map(|pending| pending.preview.clone()),
        })
    }
    pub fn discard_site_rss(&self, preview_id: &str) -> Result<()> {
        lock(&self.site_rss_reviews)?.pending.remove(preview_id);
        Ok(())
    }
    pub fn save_site_rss(
        &self,
        preview_id: &str,
        options: SiteRssOptions,
    ) -> Result<SiteRssResult> {
        let _sites = lock(&self.site_config_gate)?;
        let _feeds = lock(&self.rss_config_gate)?;
        if let Some(result) = self
            .db
            .get::<SiteRssResult>("site_rss_results", preview_id)?
        {
            if result.feed.name == options.name.trim()
                && result.feed.enabled == options.enabled
                && result.feed.interval_minutes == options.interval_minutes
            {
                return Ok(result);
            }
            return Err(failure("site_rss_changed"));
        }
        let mut cache = lock(&self.site_rss_reviews)?;
        let pending = cache
            .pending
            .get(preview_id)
            .filter(|pending| pending.preview.expires_at > now())
            .ok_or_else(|| failure("site_rss_expired"))?;
        let site = self.rss_site(
            &pending.preview.site_id,
            Some(&pending.preview.site_revision),
        )?;
        if self.db.get::<SiteRssBinding>("site_rss", &site.config.id)? != pending.source {
            return Err(failure("site_rss_changed"));
        }
        let feed = match &pending.preview.existing_feed {
            Some(feed) => self
                .db
                .get::<RssFeed>("rss_feeds", &feed.id)?
                .filter(|current| current.revision == feed.revision)
                .ok_or_else(|| failure("site_rss_changed"))?,
            None => RssFeed {
                id: String::new(),
                revision: String::new(),
                name: String::new(),
                enabled: false,
                interval_minutes: 15,
                last_run: None,
                last_error: None,
                auth_saved: false,
            },
        };
        let mut feed = RssFeed {
            name: options.name.trim().into(),
            enabled: options.enabled,
            interval_minutes: options.interval_minutes,
            ..feed
        };
        let creating = feed.id.is_empty();
        // persist_rss_feed uses empty IDs for new records and the previous revision
        // for updates; result/binding require the identity before the transaction.
        if creating {
            feed.id = id();
        }
        let mut result = SiteRssResult {
            preview_id: preview_id.into(),
            site_id: site.config.id.clone(),
            feed: feed.clone(),
            completed_at: now(),
        };
        result.feed.revision = id();
        let source = SiteRssBinding {
            site_id: site.config.id,
            site_revision: site.revision,
            feed_id: feed.id.clone(),
        };
        let saved =
            self.persist_rss_feed(feed, Some(&pending.url), None, Some(&source), Some(&result))?;
        result.feed = saved;
        cache.pending.remove(preview_id);
        Ok(result)
    }
}
