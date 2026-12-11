//! Direct tracker configuration, revisioned credentials and aggregated resource search.
mod adapter;
pub mod budget;
pub(crate) mod cache;
pub(crate) mod catalog;
pub mod cookiecloud;
mod login;
mod nexus;
pub mod rss;
pub mod statistics;
mod torrentleech;
use crate::{
    db::write_document,
    models::*,
    providers::{IndexerProvider, SiteProvider, SiteSearchPage},
    recognize::{self, words::Words},
    service::{id, lock, now, CachedRelease, SiteReference},
    sites::budget::SiteSearchBudgetClaim,
    AppError, Engine, Result,
};
pub use adapter::DirectSite;

#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) struct TrackerSubtitleSource {
    pub(crate) site: SiteReference,
    pub(crate) release_guid: String,
}

#[derive(Clone)]
enum SiteCategories {
    Default,
    Explicit(Vec<u64>),
    IncludeMusic,
    Music,
}

const HHANCLUB_MUSIC_CATEGORIES: &[u64] = &[410, 411];

fn hhanclub(config: &SiteConfig) -> bool {
    config.kind == SiteKind::NexusPhp
        && url::Url::parse(&config.url).is_ok_and(|url| {
            url.host_str()
                .is_some_and(|host| host == "hhanclub.net" || host.ends_with(".hhanclub.net"))
        })
}

pub(crate) fn music_categories(config: &SiteConfig) -> &'static [u64] {
    match config.kind {
        SiteKind::Mtorrent => &[434, 406],
        SiteKind::TorrentLeech => &[16, 31],
        SiteKind::Yema => &[8, 16],
        SiteKind::Hddolby | SiteKind::Haidan => &[406, 408],
        SiteKind::Rousi => &[5],
        SiteKind::NexusPhp if hhanclub(config) => HHANCLUB_MUSIC_CATEGORIES,
        _ => &[],
    }
}
const ROUSI_CATEGORIES: &[(u64, &str)] = &[
    (1, "movie"),
    (2, "tv"),
    (3, "documentary"),
    (4, "animation"),
    (5, "music"),
    (6, "variety"),
];

pub(crate) fn browse_categories(kind: SiteKind) -> &'static [(u64, &'static str)] {
    match kind {
        SiteKind::TorrentLeech => torrentleech::CATEGORY_NAMES,
        SiteKind::Rousi => ROUSI_CATEGORIES,
        SiteKind::Yema => &[
            (4, "Movies"),
            (5, "TV 5"),
            (6, "TV 6"),
            (13, "TV 13"),
            (14, "TV 14"),
            (15, "TV 15"),
            (17, "TV 17"),
            (8, "Music 8"),
            (16, "Music 16"),
        ],
        SiteKind::Hddolby | SiteKind::Haidan => &[
            (401, "Movies"),
            (402, "TV 402"),
            (403, "TV 403"),
            (404, "TV 404"),
            (405, "Video 405"),
            (406, "Music 406"),
            (408, "Music 408"),
        ],
        SiteKind::Mtorrent => &[
            (401, "Movie 401"),
            (419, "Movie 419"),
            (420, "Movie 420"),
            (421, "Movie 421"),
            (439, "Movie 439"),
            (402, "TV 402"),
            (403, "TV 403"),
            (435, "TV 435"),
            (438, "TV 438"),
            (404, "Video 404"),
            (405, "Video 405"),
            (434, "Lossless music"),
            (406, "Concerts"),
        ],
        _ => &[],
    }
}
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    time::{Duration, Instant},
};

#[derive(Default, Deserialize, Serialize)]
pub(crate) struct SiteAccessStatistics {
    pub url: String,
    pub success: u64,
    pub fail: u64,
    pub total_millis: u64,
    pub last_success: bool,
    pub updated_at: String,
}

pub(crate) fn search_tags(
    releases: &[Release],
    words: Option<&Words>,
) -> BTreeMap<String, ResourceSearchTags> {
    releases
        .iter()
        .map(|release| {
            let metadata = words
                .and_then(|words| words.recognize_release(release).ok())
                .unwrap_or_else(|| recognize::recognize(&release.title));
            let mut season_episode = metadata
                .season
                .or_else(|| (!metadata.episodes.is_empty()).then_some(1))
                .map(|season| format!("S{season:02}"))
                .unwrap_or_default();
            if let Some(first) = metadata.episodes.first() {
                season_episode.push_str(&format!("E{first:02}"));
                if let Some(last) = metadata.episodes.last().filter(|last| *last != first) {
                    season_episode.push_str(&format!("-E{last:02}"));
                }
            }
            let edition = metadata.edition();
            (
                release.guid.clone(),
                ResourceSearchTags {
                    title: (!metadata.title.is_empty()).then_some(metadata.title),
                    season_episode,
                    release_group: metadata.release_group,
                    video_codec: metadata.video_codec,
                    edition,
                    resolution: metadata.resolution,
                },
            )
        })
        .collect()
}

fn recognize_search_release(release: &Release, words: Option<&Words>) -> ReleaseRecognition {
    let mut recognized = words
        .and_then(|words| words.recognize_release(release).ok())
        .unwrap_or_else(|| recognize::recognize(&release.title));
    if recognized.imdb_id.is_none() {
        recognized.imdb_id = release
            .attributes
            .imdb_id
            .as_deref()
            .filter(|id| crate::search::valid_imdb_id(id))
            .map(str::to_owned);
    }
    recognized
}

fn matches_search_scope(
    release: &Release,
    query: &ResourceQuery,
    words: Option<&Words>,
    alternate_tv: Option<(&Media, Option<u32>)>,
) -> bool {
    if !matches!(
        query,
        ResourceQuery::TvSeason { .. } | ResourceQuery::MovieTitle { .. }
    ) && alternate_tv.is_none()
    {
        return true;
    }
    let recognized = recognize_search_release(release, words);
    match query {
        ResourceQuery::TvSeason { season, media, .. } => {
            recognized.season_conflict != Some(true)
                && recognized.tmdb_tv != Some(false)
                && crate::automation::aired_release_season(&recognized) == Some(*season)
                && media.as_deref().is_none_or(|media| {
                    crate::automation::matches_release_identity(media, &recognized, recognized.year)
                })
        }
        ResourceQuery::MovieTitle { media, .. } => {
            recognized.season.is_none()
                && recognized.episodes.is_empty()
                && crate::automation::matches_release_identity(media, &recognized, None)
        }
        ResourceQuery::Text { .. } => alternate_tv.is_none_or(|(media, season)| {
            crate::automation::aired_release_season(&recognized)
                .is_some_and(|found| season.is_none_or(|season| season == found))
                && crate::automation::matches_release_identity(media, &recognized, recognized.year)
        }),
        _ => true,
    }
}

fn primary_covers_search(
    releases: &[Release],
    alternate: &ResourceQuery,
    words: Option<&Words>,
    tv: Option<&Media>,
    subscription: Option<&Subscription>,
) -> bool {
    let season = subscription.and_then(|sub| sub.season);
    let Some((sub, end)) = subscription
        .filter(|_| tv.is_some() && season.is_some())
        .and_then(|sub| sub.end_episode.map(|end| (sub, end)))
    else {
        return releases.iter().any(|release| {
            matches_search_scope(release, alternate, words, tv.map(|m| (m, season)))
        });
    };
    let covered: HashSet<_> = releases
        .iter()
        .filter_map(|release| {
            let recognized = recognize_search_release(release, words);
            if recognized.episodes.is_empty() {
                return None;
            }
            match crate::automation::scope_with_season_year(sub, &recognized, recognized.year) {
                Some(AcquisitionScope::Episodes { episodes, .. }) => Some(episodes),
                _ => None,
            }
        })
        .flatten()
        .collect();
    (sub.start_episode..=end).all(|episode| covered.contains(&episode))
}

async fn search_site_pages(
    provider: &DirectSite,
    query: &ResourceQuery,
    config: &SiteConfig,
    categories: &SiteCategories,
    media_kind: Option<ResourceMediaKind>,
) -> Result<(SiteSearchPage, Option<AppError>)> {
    let categorized = match (query, media_kind, categories) {
        (ResourceQuery::Text { query }, Some(kind), SiteCategories::Default)
            if supports_keyword_category(config) && config.kind != SiteKind::Unit3d =>
        {
            Some(ResourceQuery::Categorized {
                query: query.clone(),
                kind,
            })
        }
        _ => None,
    };
    let query = categorized.as_ref().unwrap_or(query);
    let mut releases = Vec::new();
    let mut ids = HashSet::new();
    let mut more = false;
    let mut truncated = false;
    let mut partial_error = None;
    let music = music_categories(config);
    for page in 0..config.max_pages {
        if page > 0 {
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        let result = if matches!(categories, SiteCategories::Music) && !music.is_empty() {
            provider.browse_categories(query, page, music).await
        } else {
            provider.search_query_page(query, page).await
        };
        let batch = match result {
            Ok(batch) => batch,
            Err(error) if releases.is_empty() => return Err(error),
            Err(error) => {
                partial_error = Some(error);
                break;
            }
        };
        more = batch.has_more;
        truncated |= batch.truncated;
        for release in batch.releases {
            if !ids.insert(release.guid.clone()) {
                return Err(invalid());
            }
            if releases.len() < 1000 {
                releases.push(release);
            } else {
                more = true;
            }
        }
        if !more || releases.len() >= 1000 {
            break;
        }
    }
    Ok((
        SiteSearchPage {
            releases,
            truncated: truncated || (more && partial_error.is_none()),
            has_more: false,
        },
        partial_error,
    ))
}

fn merge_site_pages(mut first: SiteSearchPage, second: SiteSearchPage) -> SiteSearchPage {
    let ids: HashSet<_> = first
        .releases
        .iter()
        .map(|release| release.guid.as_str())
        .collect();
    let additional = second
        .releases
        .into_iter()
        .filter(|release| !ids.contains(release.guid.as_str()))
        .collect::<Vec<_>>();
    first.releases.extend(additional);
    first.has_more |= second.has_more;
    first.truncated |= second.truncated || first.releases.len() > 1000;
    first.releases.truncate(1000);
    first
}

fn totheglory(config: &SiteConfig) -> bool {
    config.kind == SiteKind::NexusPhp
        && url::Url::parse(&config.url)
            .is_ok_and(|url| matches!(url.host_str(), Some("totheglory.im" | "www.totheglory.im")))
}

fn supports_keyword_category(config: &SiteConfig) -> bool {
    matches!(
        config.kind,
        SiteKind::Mtorrent
            | SiteKind::TorrentLeech
            | SiteKind::Milkie
            | SiteKind::Yema
            | SiteKind::Haidan
            | SiteKind::Hddolby
            | SiteKind::Rousi
            | SiteKind::Sunnypt
            | SiteKind::Iptorrents
            | SiteKind::Unit3d
    ) || totheglory(config)
}

fn key(site: &Site) -> String {
    format!("site_credential:{}:{}", site.config.id, site.revision)
}
pub(super) fn invalid() -> AppError {
    AppError::new(
        "site_response",
        "The site returned an unrecognized or malformed search response.",
    )
}
pub(super) fn validate_url(value: &str) -> Result<url::Url> {
    crate::providers::endpoint(value, "")?;
    url::Url::parse(value)
        .map_err(|_| AppError::new("site_configuration", "Enter a valid HTTP(S) site base URL."))
}
pub(super) fn validate_config(config: &SiteConfig) -> Result<()> {
    validate_url(&config.url)?;
    if config.name.trim().is_empty()
        || config.name.len() > 160
        || config.name.chars().any(char::is_control)
        || config.user_agent.len() > 512
        || config.user_agent.chars().any(char::is_control)
        || !(3..=60).contains(&config.timeout_seconds)
        || !(1..=5).contains(&config.max_pages)
        || config.priority > 1000
        || config.url.len() > 2048
        || config.imdb_search_area.is_some_and(|area| area > 100)
    {
        return Err(AppError::new("site_configuration","Check the site name, URL, priority, user agent, timeout (3–60 seconds) and pages (1–5)."));
    }
    Ok(())
}
fn supports_tracker_subtitles(kind: SiteKind) -> bool {
    matches!(kind, SiteKind::NexusPhp | SiteKind::Mtorrent)
}

impl Engine {
    pub fn sites(&self) -> Result<Vec<Site>> {
        let mut sites = self.db.list::<Site>("sites")?;
        for site in &mut sites {
            site.credential_saved = match self.vault.get(&key(site)) {
                Ok(secret) => !secret.is_empty(),
                Err(error) if error.code == "credentials" => false,
                Err(error) => return Err(error),
            };
        }
        sites.sort_by(|a, b| {
            (a.config.priority, &a.config.name, &a.config.id).cmp(&(
                b.config.priority,
                &b.config.name,
                &b.config.id,
            ))
        });
        Ok(sites)
    }
    pub fn save_site(&self, config: SiteConfig, credential: Option<&str>) -> Result<Site> {
        self.save_site_revision(config, credential, None)
    }

    pub(crate) fn save_site_cookie(
        &self,
        id: &str,
        revision: &str,
        cookie: &str,
        user_agent: Option<&str>,
    ) -> Result<Site> {
        let mut config = self
            .db
            .get::<Site>("sites", id)?
            .ok_or_else(|| AppError::new("not_found", "The site was removed."))?
            .config;
        if cookie.trim().is_empty()
            || !matches!(
                config.kind,
                SiteKind::NexusPhp
                    | SiteKind::TorrentLeech
                    | SiteKind::Tnode
                    | SiteKind::Haidan
                    | SiteKind::Gazelle
                    | SiteKind::Iptorrents
            )
        {
            return Err(AppError::new(
                "site_credentials",
                "Choose a cookie-based site and sign in before saving.",
            ));
        }
        if let Some(user_agent) = user_agent {
            config.user_agent = user_agent.to_owned();
        }
        self.save_site_revision(config, Some(cookie), Some(revision))
    }

    pub(crate) fn update_site_priorities(&self, priorities: &[(String, u32)]) -> Result<()> {
        let mut ids = HashSet::new();
        if priorities.is_empty()
            || priorities.len() > 64
            || priorities.iter().any(|(id, priority)| {
                uuid::Uuid::parse_str(id).is_err() || *priority > 1000 || !ids.insert(id)
            })
        {
            return Err(AppError::new(
                "validation",
                "Choose distinct sites and priorities from 0 to 1000.",
            ));
        }
        let _gate = lock(&self.site_config_gate)?;
        self.db.write_once(|tx| {
            for (id, priority) in priorities {
                let mut site: Site = tx
                    .get("sites", id)?
                    .ok_or_else(|| AppError::new("not_found", "The site was removed."))?;
                site.config.priority = *priority;
                write_document(tx, "sites", id, &site)?;
            }
            Ok(())
        })?;
        self.emit("sites", "Site priorities saved");
        Ok(())
    }

    pub(crate) fn save_site_revision(
        &self,
        mut config: SiteConfig,
        credential: Option<&str>,
        expected_revision: Option<&str>,
    ) -> Result<Site> {
        let _downloader_gate = lock(&self.downloader_config_gate)?;
        let _gate = lock(&self.site_config_gate)?;
        validate_config(&config)?;
        self.validate_downloader_reference(config.downloader_id.as_deref())?;
        if credential
            .is_some_and(|value| value.len() > 16384 || value.chars().any(char::is_control))
        {
            return Err(AppError::new(
                "site_credentials",
                "Enter a cookie request header or API key without line breaks.",
            ));
        }
        let old = if config.id.is_empty() {
            if self.db.list::<Site>("sites")?.len() >= 64 {
                return Err(AppError::new(
                    "site_limit",
                    "At most 64 direct sites can be configured.",
                ));
            }
            config.id = id();
            None
        } else {
            if uuid::Uuid::parse_str(&config.id).is_err() {
                return Err(AppError::new("validation", "Invalid site ID."));
            }
            Some(
                self.db
                    .get::<Site>("sites", &config.id)?
                    .ok_or_else(|| AppError::new("not_found", "The site was removed."))?,
            )
        };
        if expected_revision
            .is_some_and(|revision| old.as_ref().is_none_or(|site| site.revision != revision))
        {
            return Err(AppError::new(
                "site_changed",
                "The site settings changed. Refresh and try again.",
            ));
        }
        let secret = if let Some(value) = credential {
            Some(value.to_owned())
        } else if let Some(old) = &old {
            if old.credential_saved
                && (old.config.url != config.url || old.config.kind != config.kind)
            {
                return Err(AppError::new("site_credentials","Replace or explicitly clear the credentials when changing a site's address or adapter."));
            }
            if old.credential_saved {
                Some(self.vault.get(&key(old))?)
            } else {
                None
            }
        } else {
            None
        };
        let site = Site {
            config,
            revision: id(),
            credential_saved: secret.as_ref().is_some_and(|v| !v.is_empty()),
            last_checked: None,
            last_error: None,
            last_results: None,
            truncated: false,
        };
        // Publish a new credential version only with its configuration. A failed database write
        // cannot make an old site address accidentally use a new site's credentials.
        if let Some(secret) = secret.filter(|value| !value.is_empty()) {
            self.vault.set(&key(&site), &secret)?;
        }
        if let Err(error) = self.db.put("sites", &site.config.id, &site) {
            if site.credential_saved {
                let _ = self.vault.set(&key(&site), "");
            }
            return Err(error);
        }
        if let Some(old) = old.filter(|old| old.credential_saved) {
            if self.vault.set(&key(&old), "").is_err() {
                tracing::warn!(
                    "Could not remove an unused site credential version from the OS vault"
                );
            }
        }
        self.emit("sites", "Site saved");
        Ok(site)
    }
    pub fn delete_site(&self, site_id: &str) -> Result<()> {
        let _gate = lock(&self.site_config_gate)?;
        let site = self
            .db
            .get::<Site>("sites", site_id)?
            .ok_or_else(|| AppError::new("not_found", "The site was removed."))?;
        self.db.write_once(|tx| {
            tx.delete("sites", site_id)?;
            tx.delete("site_access_statistics", site_id)?;
            Ok(())
        })?;
        if site.credential_saved {
            self.vault.set(&key(&site), "")?;
        }
        self.emit("sites", "Site removed");
        Ok(())
    }
    pub(crate) fn reset_sites(&self) -> Result<()> {
        let _gate = lock(&self.site_config_gate)?;
        let sites = self.db.write(|tx| {
            let sites = tx.list::<Site>("sites")?;
            for site in &sites {
                tx.delete("sites", &site.config.id)?;
                tx.delete("site_access_statistics", &site.config.id)?;
            }
            Ok(sites)
        })?;
        for site in sites.into_iter().filter(|site| site.credential_saved) {
            if self.vault.set(&key(&site), "").is_err() {
                tracing::warn!("Unused site credentials could not be removed from the OS vault");
            }
        }
        self.torrent_cache.entries.clear();
        self.emit("sites", "Sites reset");
        Ok(())
    }
    fn site_provider(&self, site: &Site) -> Result<DirectSite> {
        let secret = if site.credential_saved {
            Some(self.vault.get(&key(site))?)
        } else {
            None
        };
        DirectSite::new(site.config.clone(), secret)
    }

    pub(crate) async fn site_icon(&self, site: &Site) -> Result<String> {
        self.site_provider(site)?.icon().await
    }

    pub(crate) async fn site_browse_categories(&self, site: &Site) -> Result<Vec<(u64, String)>> {
        if hhanclub(&site.config) {
            return Ok(vec![(410, "Music".into()), (411, "Music Video".into())]);
        }
        if site.config.kind != SiteKind::Sunnypt {
            return Ok(browse_categories(site.config.kind)
                .iter()
                .map(|(id, name)| (*id, (*name).into()))
                .collect());
        }
        let reference = SiteReference {
            id: site.config.id.clone(),
            revision: site.revision.clone(),
        };
        let categories = self.site_provider(site)?.sunnypt_category_list().await?;
        self.site_current(&reference)?;
        Ok(categories
            .into_iter()
            .map(|(id, name, _)| (id, name))
            .collect())
    }

    pub async fn search_site_subtitles(
        &self,
        site_id: String,
        revision: String,
        query: &str,
        page: u32,
    ) -> Result<Vec<crate::subtitles::SubtitleResult>> {
        if query.trim().is_empty() || query.len() > 200 || !(1..=20).contains(&page) {
            return Err(AppError::new(
                "validation",
                "Enter a subtitle search query and a page from 1 to 20.",
            ));
        }
        let reference = SiteReference {
            id: site_id,
            revision,
        };
        let site = self.subtitle_site(&reference)?;
        let results = self
            .site_provider(&site)?
            .subtitle_search(query.trim(), page)
            .await?;
        self.site_current(&reference)?;
        Ok(results)
    }

    pub async fn download_site_subtitle(
        &self,
        site_id: String,
        revision: String,
        file_id: u64,
        file_name: &str,
    ) -> Result<crate::subtitles::SubtitleDownload> {
        self.download_site_subtitle_matching(site_id, revision, file_id, file_name, None, None)
            .await
    }

    pub(crate) async fn download_site_subtitle_matching(
        &self,
        site_id: String,
        revision: String,
        file_id: u64,
        file_name: &str,
        language: Option<&str>,
        episode: Option<&crate::subtitles::SubtitleEpisodes>,
    ) -> Result<crate::subtitles::SubtitleDownload> {
        if file_id == 0 || file_name.len() > 1020 {
            return Err(AppError::new(
                "validation",
                "Select a subtitle from the search results.",
            ));
        }
        let reference = SiteReference {
            id: site_id,
            revision,
        };
        let site = self.subtitle_site(&reference)?;
        let bytes = self.site_provider(&site)?.subtitle_bytes(file_id).await?;
        self.site_current(&reference)?;
        let default_language = self.settings()?.subtitle_default_language;
        crate::subtitles::site_subtitle_download(
            &bytes,
            file_name,
            language.unwrap_or(&default_language),
            episode,
        )
    }

    pub(crate) fn tracker_subtitle_source(
        &self,
        cached: &CachedRelease,
    ) -> Option<TrackerSubtitleSource> {
        let reference = cached.origin.as_ref()?;
        let site = self.site_current(reference).ok()?;
        if !supports_tracker_subtitles(site.config.kind) {
            return None;
        }
        let release_guid = &cached.release.guid;
        let id = release_guid.strip_prefix(&format!("site:{}:", reference.id))?;
        (id.parse::<u64>().ok()? > 0).then(|| TrackerSubtitleSource {
            site: reference.clone(),
            release_guid: release_guid.clone(),
        })
    }

    fn subtitle_release(&self, release_id: &str) -> Result<TrackerSubtitleSource> {
        let cached = lock(&self.releases)?
            .get(release_id)
            .cloned()
            .ok_or_else(|| {
                AppError::new("release_expired", "Search again to refresh this release.")
            })?;
        let reference = cached.origin.ok_or_else(|| {
            AppError::new(
                "subtitle_provider",
                "Release subtitles require a direct NexusPHP or M-Team site.",
            )
        })?;
        Ok(TrackerSubtitleSource {
            site: reference,
            release_guid: cached.release.guid,
        })
    }

    fn subtitle_provider(&self, reference: &SiteReference) -> Result<DirectSite> {
        let site = self.site_current(reference)?;
        if !supports_tracker_subtitles(site.config.kind) {
            return Err(AppError::new(
                "subtitle_provider",
                "Release subtitles require a direct NexusPHP or M-Team site.",
            ));
        }
        self.site_provider(&site)
    }

    pub async fn release_subtitles(
        &self,
        release_id: &str,
    ) -> Result<Vec<crate::subtitles::SubtitleResult>> {
        let source = self.subtitle_release(release_id)?;
        self.tracker_subtitles(&source).await
    }

    pub(crate) async fn tracker_subtitles(
        &self,
        source: &TrackerSubtitleSource,
    ) -> Result<Vec<crate::subtitles::SubtitleResult>> {
        let provider = self.subtitle_provider(&source.site)?;
        let items = if self.site_current(&source.site)?.config.kind == SiteKind::Mtorrent {
            provider
                .mtorrent_release_subtitles(&source.release_guid)
                .await?
        } else {
            provider
                .release_subtitle_links(&source.release_guid)
                .await?
                .into_iter()
                .map(|(item, _)| item)
                .collect()
        };
        self.site_current(&source.site)?;
        Ok(items)
    }

    pub async fn download_release_subtitle(
        &self,
        release_id: &str,
        file_id: u64,
    ) -> Result<crate::subtitles::SubtitleDownload> {
        let source = self.subtitle_release(release_id)?;
        let (name, bytes) = self.fetch_tracker_subtitle(&source, file_id).await?;
        let preferred_language = self.settings()?.subtitle_default_language;
        crate::subtitles::site_subtitle_download(&bytes, &name, &preferred_language, None)
    }

    pub(crate) async fn fetch_tracker_subtitle(
        &self,
        source: &TrackerSubtitleSource,
        file_id: u64,
    ) -> Result<(String, Vec<u8>)> {
        let provider = self.subtitle_provider(&source.site)?;
        let file = if self.site_current(&source.site)?.config.kind == SiteKind::Mtorrent {
            let selected = provider
                .mtorrent_release_subtitles(&source.release_guid)
                .await?
                .into_iter()
                .find(|item| item.file_id == file_id)
                .ok_or_else(|| {
                    AppError::new(
                        "subtitle_selection",
                        "Refresh the release subtitles and select a file.",
                    )
                })?;
            self.site_current(&source.site)?;
            let bytes = provider.subtitle_bytes(file_id).await?;
            (selected.file_name, bytes)
        } else {
            provider
                .fetch_release_subtitle(&source.release_guid, file_id)
                .await?
        };
        self.site_current(&source.site)?;
        Ok(file)
    }

    fn subtitle_site(&self, reference: &SiteReference) -> Result<Site> {
        let site = self.site_current(reference)?;
        if site.config.kind != SiteKind::Mtorrent {
            return Err(AppError::new(
                "validation",
                "Select an M-Team site for subtitle search.",
            ));
        }
        if !site.credential_saved {
            return Err(AppError::new(
                "credentials",
                "Configure the site's API key.",
            ));
        }
        Ok(site)
    }
    fn site_current(&self, reference: &SiteReference) -> Result<Site> {
        let site = self
            .db
            .get::<Site>("sites", &reference.id)?
            .filter(|site| site.revision == reference.revision && site.config.enabled)
            .ok_or_else(|| {
                AppError::new(
                    "site_changed",
                    "The site changed or was disabled. Search again before submitting.",
                )
            })?;
        Ok(site)
    }
    pub(crate) fn validate_site_reference(&self, reference: &SiteReference) -> Result<()> {
        self.site_current(reference).map(|_| ())
    }
    pub(crate) fn site_downloader(&self, reference: &SiteReference) -> Result<Option<String>> {
        Ok(self.site_current(reference)?.config.downloader_id)
    }
    pub(crate) async fn site_torrent(
        &self,
        reference: &SiteReference,
        release: &Release,
    ) -> Result<Vec<u8>> {
        let site = self.site_current(reference)?;
        let bytes = self.site_provider(&site)?.torrent(release).await?;
        self.site_current(reference)?;
        Ok(bytes)
    }
    fn site_observation(
        &self,
        site: &Site,
        result: &Result<SiteSearchPage>,
        partial_error: Option<&AppError>,
        elapsed: Duration,
    ) -> Result<bool> {
        let _gate = lock(&self.site_config_gate)?;
        let Some(mut latest) = self
            .db
            .get::<Site>("sites", &site.config.id)?
            .filter(|latest| latest.revision == site.revision)
        else {
            return Ok(false);
        };
        latest.last_checked = Some(now());
        let error = result.as_ref().err().or(partial_error);
        latest.last_error = error.map(|error| error.code.clone());
        if let Ok(page) = result {
            latest.last_results = Some(page.releases.len() as u32);
            latest.truncated = page.truncated;
        }
        self.db.write_once(|tx| {
            let id = &latest.config.id;
            let mut stats = tx
                .get::<SiteAccessStatistics>("site_access_statistics", id)?
                .filter(|stats| stats.url == latest.config.url)
                .unwrap_or_else(|| SiteAccessStatistics {
                    url: latest.config.url.clone(),
                    ..Default::default()
                });
            if error.is_none() {
                stats.success = stats.success.saturating_add(1);
                stats.total_millis = stats
                    .total_millis
                    .saturating_add(u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX));
            } else {
                stats.fail = stats.fail.saturating_add(1);
            }
            stats.last_success = error.is_none();
            stats.updated_at = latest.last_checked.clone().unwrap_or_default();
            write_document(tx, "sites", id, &latest)?;
            write_document(tx, "site_access_statistics", id, &stats)
        })?;
        self.emit("sites", "Site check finished");
        Ok(true)
    }
    pub async fn test_site(&self, site_id: &str) -> Result<Site> {
        let site = self
            .db
            .get::<Site>("sites", site_id)?
            .ok_or_else(|| AppError::new("not_found", "The site was removed."))?;
        let _permit = self
            .site_search_gate
            .acquire()
            .await
            .map_err(|_| AppError::new("internal", "Site search unavailable."))?;
        let started = Instant::now();
        let result = async {
            let mut page = self.site_provider(&site)?.search_page("", 0).await?;
            page.truncated |= page.has_more;
            Ok(page)
        }
        .await;
        if !self.site_observation(&site, &result, None, started.elapsed())? {
            return Err(AppError::new(
                "site_changed",
                "The site changed during the connection test.",
            ));
        }
        result?;
        self.db
            .get("sites", site_id)?
            .ok_or_else(|| AppError::new("not_found", "The site was removed."))
    }
    pub async fn search_resources(&self, query: &str) -> Result<ResourceSearchResult> {
        self.search_resources_with_query(&ResourceQuery::Text {
            query: query.into(),
        })
        .await
    }
    pub async fn search_resources_with_query(
        &self,
        query: &ResourceQuery,
    ) -> Result<ResourceSearchResult> {
        self.search_resources_scoped(query, None, true).await
    }
    pub(crate) async fn search_resources_scoped(
        &self,
        query: &ResourceQuery,
        site_ids: Option<&[String]>,
        include_prowlarr: bool,
    ) -> Result<ResourceSearchResult> {
        self.search_resources_at(query, site_ids, include_prowlarr, None)
            .await
    }

    pub(crate) async fn search_resources_for_media(
        &self,
        query: &ResourceQuery,
        media: Option<&Media>,
        subscription: Option<&Subscription>,
        site_ids: Option<&[String]>,
        include_prowlarr: bool,
    ) -> Result<(ResourceSearchResult, Vec<SearchSourceSummary>)> {
        query.validate()?;
        self.search_resources_inner(
            (query, media, subscription),
            site_ids,
            include_prowlarr,
            None,
            None,
            SiteCategories::Default,
        )
        .await
    }

    pub(crate) async fn search_resources_at(
        &self,
        query: &ResourceQuery,
        site_ids: Option<&[String]>,
        include_prowlarr: bool,
        page: Option<u32>,
    ) -> Result<ResourceSearchResult> {
        self.search_resources_with_progress(query, site_ids, include_prowlarr, page, None)
            .await
    }

    pub(crate) async fn search_resources_with_progress(
        &self,
        query: &ResourceQuery,
        site_ids: Option<&[String]>,
        include_prowlarr: bool,
        page: Option<u32>,
        request_id: Option<uuid::Uuid>,
    ) -> Result<ResourceSearchResult> {
        query.validate()?;
        self.search_resources_inner(
            (query, None, None),
            site_ids,
            include_prowlarr,
            page,
            request_id,
            SiteCategories::Default,
        )
        .await
        .map(|(result, _)| result)
    }

    pub(crate) async fn browse_site_resources(
        &self,
        site_id: &str,
        query: &ResourceQuery,
        page: u32,
        categories: Vec<u64>,
    ) -> Result<ResourceSearchResult> {
        if !query.keyword().is_empty() {
            query.validate()?;
        }
        let site_ids = [site_id.to_owned()];
        let categories = if categories.is_empty() {
            SiteCategories::Default
        } else {
            SiteCategories::Explicit(categories)
        };
        self.search_resources_inner(
            (query, None, None),
            Some(&site_ids),
            false,
            Some(page),
            None,
            categories,
        )
        .await
        .map(|(result, _)| result)
    }

    pub(crate) async fn latest_site_resources(
        &self,
        site_id: &str,
        include_music: bool,
    ) -> Result<ResourceSearchResult> {
        let query = ResourceQuery::Text {
            query: String::new(),
        };
        self.search_resources_inner(
            (&query, None, None),
            Some(&[site_id.to_owned()]),
            false,
            Some(0),
            None,
            if include_music {
                SiteCategories::IncludeMusic
            } else {
                SiteCategories::Default
            },
        )
        .await
        .map(|(result, _)| result)
    }

    pub(crate) async fn search_music_sites(
        &self,
        query: &str,
        site_ids: Option<&[String]>,
        include_prowlarr: bool,
    ) -> Result<ResourceSearchResult> {
        let query = ResourceQuery::Text {
            query: query.to_owned(),
        };
        query.validate()?;
        self.search_resources_inner(
            (&query, None, None),
            site_ids,
            include_prowlarr,
            None,
            None,
            SiteCategories::Music,
        )
        .await
        .map(|(result, _)| result)
    }

    async fn search_resources_inner(
        &self,
        (query, media, subscription): (&ResourceQuery, Option<&Media>, Option<&Subscription>),
        site_ids: Option<&[String]>,
        include_prowlarr: bool,
        page: Option<u32>,
        request_id: Option<uuid::Uuid>,
        categories: SiteCategories,
    ) -> Result<(ResourceSearchResult, Vec<SearchSourceSummary>)> {
        if page.is_some_and(|page| page >= 5) {
            return Err(AppError::new(
                "validation",
                "Search page must be between 0 and 4.",
            ));
        }
        if let Some(ids) = site_ids {
            let mut seen = HashSet::new();
            if ids.len() > 100
                || !ids.iter().all(|id| {
                    !id.is_empty()
                        && id.len() <= 128
                        && id.trim() == id
                        && !id.chars().any(char::is_control)
                        && seen.insert(id)
                })
            {
                return Err(AppError::new(
                    "site_changed",
                    "Select valid, distinct search sites.",
                ));
            }
        }
        let sites = self
            .db
            .list::<Site>("sites")?
            .into_iter()
            .filter(|site| {
                site.config.enabled && site_ids.is_none_or(|ids| ids.contains(&site.config.id))
            })
            .collect::<Vec<_>>();
        if site_ids.is_some_and(|ids| {
            ids.iter()
                .any(|id| !sites.iter().any(|site| &site.config.id == id))
        }) {
            return Err(AppError::new(
                "site_changed",
                "A selected site was disabled or removed.",
            ));
        }
        let prowlarr =
            page.unwrap_or(0) == 0 && include_prowlarr && !self.settings()?.prowlarr_url.is_empty();
        if sites.is_empty() && !prowlarr {
            return Err(AppError::new(
                "site_configuration",
                "Configure Prowlarr or enable a direct site before searching.",
            ));
        }
        let custom_words = subscription.map_or(&[][..], |sub| sub.custom_words.as_slice());
        let words = self
            .recognition_words(custom_words)
            .ok()
            .map(std::sync::Arc::new);
        let mut tasks = tokio::task::JoinSet::new();
        let mut deferred = Vec::new();
        let mut failures = Vec::new();
        let owner = id();
        let media = match query {
            ResourceQuery::MovieTitle { media, .. } => Some(media.as_ref()),
            ResourceQuery::TvSeason {
                media: Some(media), ..
            } => Some(media.as_ref()),
            _ => media,
        };
        let media_kind = match media.map(|media| media.kind.as_str()) {
            Some("movie") => Some(ResourceMediaKind::Movie),
            Some("tv") => Some(ResourceMediaKind::Tv),
            _ => None,
        };
        let alternate = query.alternate_title_query(media);
        let alternate_tv = media.filter(|media| media.kind == "tv" && alternate.is_some());
        let subscription = subscription
            .filter(|_| alternate_tv.is_some())
            .cloned()
            .map(std::sync::Arc::new);
        for site in sites {
            if page.is_some_and(|page| page >= site.config.max_pages) {
                failures.push(SearchIssue {
                    site_id: Some(site.config.id),
                    name: site.config.name,
                    code: "site_limit".into(),
                    retryable: false,
                });
                continue;
            }
            if matches!(query, ResourceQuery::Categorized { .. })
                && !supports_keyword_category(&site.config)
                && !(site.config.kind == SiteKind::NexusPhp
                    && matches!(categories, SiteCategories::Explicit(_)))
            {
                failures.push(SearchIssue {
                    site_id: Some(site.config.id),
                    name: site.config.name,
                    code: "site_search_category".into(),
                    retryable: false,
                });
                continue;
            }
            let lease = match self.claim_site_search_budget(&site, &owner)? {
                SiteSearchBudgetClaim::Acquired(lease) => lease,
                SiteSearchBudgetClaim::Deferred(value) => {
                    deferred.push(value);
                    continue;
                }
            };
            let alternate = alternate.clone();
            let alternate_tv = alternate_tv.cloned();
            let subscription = subscription.clone();
            let query = if matches!(
                site.config.kind,
                SiteKind::TorrentLeech | SiteKind::Iptorrents
            ) {
                media
                    .and_then(|media| torrentleech::localized_query(query, media))
                    .unwrap_or_else(|| query.clone())
            } else {
                query.clone()
            };
            let words = words.clone();
            let categories = categories.clone();
            let provider = self.site_provider(&site);
            let gate = self.site_search_gate.clone();
            tasks.spawn(async move {
                let mut started = Instant::now();
                let mut partial_error = None;
                let result = async {
                    let _permit = gate
                        .acquire_owned()
                        .await
                        .map_err(|_| AppError::new("internal", "Site search unavailable."))?;
                    started = Instant::now();
                    let provider = provider?;
                    if let Some(page) = page {
                        let alternate = alternate.as_ref().filter(|alternate| {
                            matches!(alternate, ResourceQuery::TvSeason { .. })
                                && recognize::normalized_title(alternate.keyword())
                                    != recognize::normalized_title(query.keyword())
                        });
                        let mut batch = if let Some(alternate) = alternate {
                            let primary = provider.search_query_page(&query, page).await;
                            if primary.as_ref().is_err_and(|error| {
                                matches!(
                                    budget::outcome_for_error(error),
                                    "authentication"
                                        | "forbidden"
                                        | "login_invalid"
                                        | "rate_limited"
                                )
                            }) {
                                return primary;
                            }
                            tokio::time::sleep(Duration::from_millis(500)).await;
                            match (primary, provider.search_query_page(alternate, page).await) {
                                (Ok(primary), Ok(alternate)) => {
                                    merge_site_pages(primary, alternate)
                                }
                                (Ok(batch), Err(error)) | (Err(error), Ok(batch)) => {
                                    partial_error = Some(error);
                                    batch
                                }
                                (Err(error), Err(_)) => return Err(error),
                            }
                        } else if let SiteCategories::Explicit(categories) = categories {
                            provider
                                .browse_categories(&query, page, &categories)
                                .await?
                        } else if query.keyword().is_empty() {
                            let mut batch = provider.browse_page(query.media_kind(), page).await?;
                            let music_categories = music_categories(&site.config);
                            if matches!(categories, SiteCategories::IncludeMusic)
                                && !matches!(
                                    site.config.kind,
                                    SiteKind::Mtorrent | SiteKind::Haidan
                                )
                                && !music_categories.is_empty()
                            {
                                if let Ok(music) = provider
                                    .browse_categories(&query, page, music_categories)
                                    .await
                                {
                                    batch.releases.extend(music.releases);
                                    batch.truncated |= music.truncated;
                                    batch.has_more |= music.has_more;
                                }
                            }
                            batch
                        } else {
                            provider.search_query_page(&query, page).await?
                        };
                        if page + 1 >= site.config.max_pages {
                            batch.truncated |= batch.has_more;
                            batch.has_more = false;
                        }
                        return Ok(batch);
                    }
                    let (batch, error) =
                        search_site_pages(&provider, &query, &site.config, &categories, media_kind)
                            .await?;
                    if error.is_some() {
                        partial_error = error;
                        return Ok(batch);
                    }
                    let Some(alternate) = alternate.filter(|alternate| {
                        recognize::normalized_title(alternate.keyword())
                            != recognize::normalized_title(query.keyword())
                            && !primary_covers_search(
                                &batch.releases,
                                alternate,
                                words.as_deref(),
                                alternate_tv.as_ref(),
                                subscription.as_deref(),
                            )
                    }) else {
                        return Ok(batch);
                    };
                    tokio::time::sleep(Duration::from_millis(500)).await;
                    match search_site_pages(
                        &provider,
                        &alternate,
                        &site.config,
                        &categories,
                        media_kind,
                    )
                    .await
                    {
                        Ok((fallback, error)) => {
                            partial_error = error;
                            Ok(merge_site_pages(fallback, batch))
                        }
                        Err(error) if !batch.releases.is_empty() => {
                            partial_error = Some(error);
                            Ok(batch)
                        }
                        Err(error) => Err(error),
                    }
                }
                .await;
                (
                    Some(site),
                    Some(lease),
                    result,
                    partial_error,
                    started.elapsed(),
                )
            });
        }
        if prowlarr {
            let provider = self.indexer();
            let query = query.to_owned();
            let alternate_tv = alternate_tv.cloned();
            let words = words.clone();
            let gate = self.site_search_gate.clone();
            tasks.spawn(async move {
                let result = async {
                    let _permit = gate
                        .acquire_owned()
                        .await
                        .map_err(|_| AppError::new("internal", "Site search unavailable."))?;
                    let provider = provider?;
                    let mut releases = provider.search_query(&query).await?;
                    if let Some(alternate) = alternate.filter(|scope| {
                        !primary_covers_search(
                            &releases,
                            scope,
                            words.as_deref(),
                            alternate_tv.as_ref(),
                            subscription.as_deref(),
                        )
                    }) {
                        match provider.search_query(&alternate).await {
                            Ok(matches) => releases.extend(matches),
                            Err(error)
                                if releases.is_empty()
                                    || matches!(query, ResourceQuery::MovieTitle { .. }) =>
                            {
                                return Err(error)
                            }
                            Err(error) => {
                                tracing::debug!(code = %error.code, "Original-title search failed")
                            }
                        }
                    }
                    Ok(SiteSearchPage {
                        releases,
                        truncated: false,
                        has_more: false,
                    })
                }
                .await;
                (None, None, result, None, Duration::ZERO)
            });
        }
        let mut batches = Vec::new();
        let mut partial_failures = Vec::new();
        let mut truncated = Vec::new();
        let mut next_site_ids = Vec::new();
        let mut searched = 0;
        while let Some(done) = tasks.join_next().await {
            let (site, lease, mut result, partial_error, elapsed) =
                done.map_err(|_| AppError::new("internal", "A site search task failed."))?;
            let name = site
                .as_ref()
                .map(|site| site.config.name.clone())
                .unwrap_or_else(|| "Prowlarr".into());
            if let Some(site) = &site {
                if !self.site_observation(site, &result, partial_error.as_ref(), elapsed)? {
                    result = Err(AppError::new(
                        "site_changed",
                        "The site changed during search.",
                    ));
                }
            }
            match result {
                Ok(batch) => {
                    if let Some(lease) = &lease {
                        if let Some(error) = partial_error.as_ref().filter(|error| {
                            error.retryable || budget::outcome_for_error(error) != "error"
                        }) {
                            self.finish_site_search_failure(lease, error)?;
                        } else {
                            self.finish_site_search_budget(lease, "success", None)?;
                        }
                    }
                    if let Some(error) = &partial_error {
                        partial_failures.push(SearchIssue {
                            site_id: site.as_ref().map(|site| site.config.id.clone()),
                            name: name.clone(),
                            code: error.code.clone(),
                            retryable: error.retryable,
                        });
                    }
                    searched += 1;
                    if batch.truncated {
                        truncated.push(name.clone());
                    }
                    if batch.has_more {
                        if let Some(site) = &site {
                            next_site_ids.push(site.config.id.clone());
                        }
                    }
                    let origin = site.as_ref().map(|site| SiteReference {
                        id: site.config.id.clone(),
                        revision: site.revision.clone(),
                    });
                    let priority = site
                        .as_ref()
                        .map(|site| site.config.priority)
                        .unwrap_or(1001);
                    let source_id = site
                        .as_ref()
                        .map(|site| site.config.id.clone())
                        .unwrap_or_default();
                    let tracker_subtitles = site
                        .as_ref()
                        .filter(|site| supports_tracker_subtitles(site.config.kind))
                        .map(|_| true);
                    let releases: Vec<_> = batch
                        .releases
                        .into_iter()
                        .filter(|release| {
                            matches_search_scope(release, query, words.as_deref(), None)
                        })
                        .map(|mut release| {
                            release.attributes.tracker_subtitles = tracker_subtitles;
                            CachedRelease {
                                release,
                                origin: origin.clone(),
                            }
                        })
                        .collect();
                    if let Some(request_id) = request_id {
                        let mut previews: Vec<_> = releases
                            .iter()
                            .take(25)
                            .map(|cached| {
                                let mut release = cached.release.clone();
                                release.guid =
                                    Self::release_handle(&mut release, cached.origin.as_ref());
                                release
                            })
                            .collect();
                        let tags = search_tags(&previews, words.as_deref());
                        for release in &mut previews {
                            release.download_url.clear();
                            release.description.clear();
                            release.labels.clear();
                        }
                        let message = serde_json::to_string(&serde_json::json!({
                            "releases": previews,
                            "tags": tags
                        }))?;
                        if message.len() <= 64 * 1024 {
                            self.emit(&format!("resource_search:{request_id}"), &message);
                        }
                    }
                    let summary = SearchSourceSummary {
                        site_id: site.as_ref().map(|site| site.config.id.clone()),
                        name,
                        state: if batch.truncated || partial_error.is_some() {
                            SearchSourceState::Limited
                        } else {
                            SearchSourceState::Completed
                        },
                        candidates: Some(releases.len() as u32),
                        error_code: partial_error.map(|error| error.code),
                        retry_at: None,
                    };
                    batches.push((priority, source_id, summary, releases));
                    batches.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
                    let mut remaining = 5000;
                    for (_, _, source, batch) in &mut batches {
                        if batch.len() > remaining {
                            truncated.push(source.name.clone());
                            source.state = SearchSourceState::Limited;
                            batch.truncate(remaining);
                        }
                        remaining -= batch.len();
                    }
                }
                Err(error) => {
                    if let Some(lease) = &lease {
                        self.finish_site_search_failure(lease, &error)?;
                    }
                    failures.push(SearchIssue {
                        site_id: site.map(|site| site.config.id),
                        name,
                        code: error.code,
                        retryable: error.retryable,
                    });
                }
            }
        }
        batches.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
        failures.sort_by(|a, b| a.name.cmp(&b.name));
        truncated.sort();
        truncated.dedup();
        deferred
            .sort_by(|left, right| (&left.name, &left.site_id).cmp(&(&right.name, &right.site_id)));
        deferred.dedup_by(|left, right| left.site_id == right.site_id);
        let mut summaries = Vec::with_capacity(batches.len() + failures.len() + deferred.len());
        let mut sourced = Vec::new();
        for (_, _, summary, batch) in batches {
            summaries.push(summary);
            sourced.extend(batch);
        }
        summaries.extend(failures.iter().map(|issue| SearchSourceSummary {
            site_id: issue.site_id.clone(),
            name: issue.name.clone(),
            state: SearchSourceState::Failed,
            candidates: None,
            error_code: Some(issue.code.clone()),
            retry_at: None,
        }));
        failures.extend(partial_failures);
        failures.sort_by(|a, b| a.name.cmp(&b.name));
        summaries.extend(deferred.iter().map(|site| SearchSourceSummary {
            site_id: Some(site.site_id.clone()),
            name: site.name.clone(),
            state: SearchSourceState::Deferred,
            candidates: None,
            error_code: None,
            retry_at: Some(site.retry_at.clone()),
        }));
        let releases = self.cache_sourced_releases(sourced)?;
        next_site_ids.sort_unstable();
        let tags = search_tags(&releases, words.as_deref());
        Ok((
            ResourceSearchResult {
                releases,
                tags: (!tags.is_empty()).then_some(tags),
                failures,
                truncated,
                deferred,
                searched,
                next_site_ids: page.map(|_| next_site_ids),
            },
            summaries,
        ))
    }
}
