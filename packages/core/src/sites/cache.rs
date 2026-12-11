use crate::{
    cache::{CachePolicy, MemoryCache},
    models::{Release, Site},
    Engine, Result,
};
use futures_util::{stream, StreamExt};
use md5::{Digest, Md5};
use std::{collections::HashSet, sync::Arc, time::Duration};

#[derive(Clone)]
pub(crate) struct TorrentCacheEntry {
    pub hash: String,
    pub release: Release,
    pub media: Option<TorrentMedia>,
}

#[derive(Clone, serde::Serialize)]
pub(crate) struct TorrentMedia {
    pub media_name: String,
    pub media_year: String,
    pub media_type: &'static str,
    pub media_source: &'static str,
    pub media_id: String,
    pub music_type: Option<&'static str>,
    pub poster_path: Option<String>,
    pub backdrop_path: Option<String>,
}

#[derive(Clone)]
pub(crate) struct CachedSite {
    pub site: Site,
    pub entries: Vec<TorrentCacheEntry>,
}

pub(crate) struct TorrentCache {
    pub entries: MemoryCache<String, CachedSite>,
    pub gate: tokio::sync::Mutex<()>,
}

impl TorrentCache {
    pub fn new(policy: Arc<CachePolicy>) -> Self {
        Self {
            entries: MemoryCache::new(policy, 100, Duration::from_secs(3600)),
            gate: tokio::sync::Mutex::new(()),
        }
    }

    async fn record(&self, generation: u64, site: Site, releases: Vec<Release>) -> usize {
        let key = site.config.id.clone();
        let prior = self
            .entries
            .get(key.clone())
            .await
            .filter(|cached| cached.site.revision == site.revision);
        let mut entries = Vec::new();
        let mut seen = HashSet::new();
        for mut release in releases {
            let mut digest = Md5::new();
            digest.update(release.title.as_bytes());
            digest.update(release.description.as_bytes());
            let hash = hex::encode(digest.finalize());
            if !seen.insert(hash.clone()) {
                continue;
            }
            let media = prior
                .as_ref()
                .and_then(|cached| cached.entries.iter().find(|entry| entry.hash == hash))
                .and_then(|entry| entry.media.clone());
            release.download_url.clear();
            entries.push(TorrentCacheEntry {
                hash,
                release,
                media,
            });
            if entries.len() == 100 {
                break;
            }
        }
        let count = entries.len();
        self.entries
            .insert(generation, key, CachedSite { site, entries })
            .await;
        count
    }
}

pub(crate) fn domain(site: &Site) -> String {
    url::Url::parse(&site.config.url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned))
        .unwrap_or_default()
}

impl Engine {
    pub(crate) async fn observe_site_torrents(
        &self,
        id: &str,
        revision: Option<&str>,
        releases: &[Release],
    ) {
        let (Ok(_guard), Some(generation)) = (
            self.torrent_cache.gate.try_lock(),
            self.cache_policy.generation(),
        ) else {
            return;
        };
        let Ok(Some(site)) = self.db.get::<Site>("sites", id) else {
            return;
        };
        if site.config.enabled && revision.is_none_or(|revision| revision == site.revision) {
            self.torrent_cache
                .record(generation, site, releases.to_vec())
                .await;
        }
    }

    pub(crate) async fn cached_site_torrents(&self) -> Result<Vec<CachedSite>> {
        let sites = self.sites()?;
        let mut cached = self.torrent_cache.entries.entries().await;
        cached.retain(|(id, data)| {
            sites.iter().any(|site| {
                site.config.enabled && site.config.id == *id && site.revision == data.site.revision
            })
        });
        cached.sort_unstable_by(|(left, _), (right, _)| left.cmp(right));
        Ok(cached.into_iter().map(|(_, data)| data).collect())
    }

    pub(crate) async fn refresh_torrent_cache(&self) -> Result<(usize, usize)> {
        let generation = self.cache_policy.generation().ok_or_else(|| {
            crate::AppError::new(
                "torrent_cache",
                "Enable memory caching to refresh cached torrents.",
            )
        })?;
        let sites = self.sites()?.into_iter().filter(|site| site.config.enabled);
        let mut results = stream::iter(sites)
            .map(|site| async move {
                let result = self.latest_site_resources(&site.config.id, true).await;
                (site, result)
            })
            .buffer_unordered(4);
        let mut refreshed = 0;
        let mut torrents = 0;
        while let Some((site, result)) = results.next().await {
            let Ok(result) = result else { continue };
            if result.searched == 0 {
                continue;
            }
            refreshed += 1;
            torrents += self
                .torrent_cache
                .record(generation, site, result.releases)
                .await;
        }
        Ok((refreshed, torrents))
    }
}
