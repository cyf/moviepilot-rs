//! Music metadata models and MusicBrainz-backed application services.
//!
//! MusicBrainz is deliberately used as a public, credential-free metadata
//! source.  The command boundary exposes normalized models rather than the
//! provider's JSON shape so the desktop UI can remain provider agnostic.

pub mod acquisition;
pub mod audio;
mod catalog;
pub mod coverage;
pub mod download;
pub mod library;
pub mod lyrics;
pub mod metadata;
pub mod organization;
pub mod processing;
pub mod recognition;
pub mod recording_acquisition;
pub mod recording_subscriptions;
pub mod subscriptions;
pub mod tagging;
pub use lyrics::{
    MusicLyrics, MusicLyricsBatchItem, MusicLyricsBatchResult, MusicLyricsLookup,
    MusicLyricsPolicy, MusicLyricsQuery, MusicLyricsScrapeRequest, MusicLyricsScrapeResult,
    DEFAULT_AMLL_URL, DEFAULT_LRCLIB_URL, DEFAULT_THEAUDIODB_URL,
};
pub use metadata::*;

pub use crate::providers::douban_music::DEFAULT_DOUBAN_MUSIC_URL;
pub use crate::providers::listenbrainz::DEFAULT_LISTENBRAINZ_URL;
use crate::{
    providers::{
        douban_music::{self, DoubanMusic},
        listenbrainz::{self, ListenBrainz},
        MusicBrainz, MusicMetadataProvider,
    },
    AppError, Engine, Result,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Provider that produced a catalog search row. Detail and explore payloads
/// leave this empty; search stamps the provider that owns `id`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub enum MusicCatalogSource {
    #[serde(rename = "musicbrainz")]
    MusicBrainz,
    #[serde(rename = "theaudiodb")]
    TheAudioDb,
    #[serde(rename = "doubanmusic")]
    DoubanMusic,
}

/// Drop duplicates and keep the first occurrence. Unknown values never reach
/// this list; serde rejects them before settings are saved.
pub(crate) fn normalize_music_catalog_sources(
    sources: &[MusicCatalogSource],
) -> Vec<MusicCatalogSource> {
    let mut normalized = Vec::with_capacity(sources.len().min(3));
    for source in sources {
        if !normalized.contains(source) {
            normalized.push(*source);
        }
    }
    normalized
}

fn catalog_source_name(source: MusicCatalogSource) -> &'static str {
    match source {
        MusicCatalogSource::MusicBrainz => "musicbrainz",
        MusicCatalogSource::TheAudioDb => "theaudiodb",
        MusicCatalogSource::DoubanMusic => "doubanmusic",
    }
}

fn accept_catalog_group(
    groups: &mut Vec<MusicSearchPage>,
    failure: &mut Option<AppError>,
    source: &str,
    result: Result<Option<MusicSearchPage>>,
) {
    match result {
        Ok(Some(page)) => groups.push(page),
        Ok(None) => {}
        Err(error) => {
            tracing::warn!(source, code = %error.code, "Music source search failed");
            if failure.is_none() {
                *failure = Some(error);
            }
        }
    }
}

fn finish_catalog_search(
    groups: Vec<MusicSearchPage>,
    failure: Option<AppError>,
    page: u32,
) -> Result<MusicSearchPage> {
    if groups.is_empty() {
        return Err(
            failure.unwrap_or_else(|| AppError::new("music_response", "Music search failed."))
        );
    }
    Ok(catalog::merge_search(groups, page))
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicArtist {
    pub id: String,
    pub name: String,
    pub sort_name: String,
    pub country: Option<String>,
    pub disambiguation: Option<String>,
    pub image: Option<String>,
    /// Catalog search provider. Absent when this artist did not come from `music_search`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub source: Option<MusicCatalogSource>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicAlbum {
    pub id: String,
    pub title: String,
    pub artist_id: Option<String>,
    pub artist_name: String,
    pub release_date: Option<String>,
    pub release_type: Option<String>,
    pub track_count: Option<u32>,
    pub cover: Option<String>,
    /// Catalog search provider. Absent when this album did not come from `music_search`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub source: Option<MusicCatalogSource>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicTrack {
    pub id: String,
    pub recording_id: Option<String>,
    pub title: String,
    pub number: String,
    pub disc_number: u32,
    pub position: u32,
    pub artist_name: String,
    pub length_seconds: Option<u32>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub artist_names: Option<Vec<String>>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub metadata: Option<MusicTrackMetadata>,
}

/// A recording identity is independent of the release-track identities on any
/// album edition on which it appears.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicRecording {
    pub id: String,
    pub title: String,
    pub artist_id: Option<String>,
    pub artist_name: String,
    pub length_seconds: Option<u32>,
    pub disambiguation: Option<String>,
    pub first_release_date: Option<String>,
    pub video: Option<bool>,
    pub aliases: Vec<String>,
    pub genres: Vec<String>,
    pub metadata: MusicTrackMetadata,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicRecordingPage {
    pub recordings: Vec<MusicRecording>,
    pub page: u32,
    pub pages: u32,
    pub total: u32,
}

/// The recording-filtered provider catalog reports this release as a context.
/// It does not establish a medium position or verified local library coverage.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicRecordingRelease {
    pub album: MusicAlbum,
    pub release: MusicRelease,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicRecordingReleasePage {
    pub recording_id: String,
    pub releases: Vec<MusicRecordingRelease>,
    pub page: u32,
    pub pages: u32,
    pub total: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum MusicAlbumType {
    All,
    Album,
    Single,
    Ep,
    Broadcast,
    Other,
    Compilation,
    Soundtrack,
    Live,
    Remix,
}

impl MusicAlbumType {
    pub(crate) fn filter(self) -> Option<&'static str> {
        match self {
            Self::All => None,
            Self::Album => Some("album"),
            Self::Single => Some("single"),
            Self::Ep => Some("ep"),
            Self::Broadcast => Some("broadcast"),
            Self::Other => Some("other"),
            Self::Compilation => Some("compilation"),
            Self::Soundtrack => Some("soundtrack"),
            Self::Live => Some("live"),
            Self::Remix => Some("remix"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicRelease {
    pub id: String,
    pub title: String,
    pub date: Option<String>,
    pub country: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub script: Option<String>,
    pub status: Option<String>,
    pub packaging: Option<String>,
    pub formats: Vec<String>,
    pub track_count: Option<u32>,
    pub cover: Option<String>,
    /// Exact release credits; absent legacy data is not release-group evidence.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub artist_name: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub artist_names: Option<Vec<String>>,
    /// Known contiguous medium count, independent of retained track-list limits.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub disc_count: Option<u32>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub artist_credits: Option<Vec<MusicArtistCredit>>,
}

pub(crate) fn release_preference(
    settings: &crate::models::Settings,
    release: Option<&MusicRelease>,
) -> (usize, usize) {
    release_preference_key(
        settings,
        release.and_then(|value| value.country.as_deref()),
        release.and_then(|value| value.script.as_deref()),
    )
}

pub(crate) fn release_preference_key(
    settings: &crate::models::Settings,
    region: Option<&str>,
    script: Option<&str>,
) -> (usize, usize) {
    let rank = |preferences: &str, actual: Option<&str>| {
        preferences
            .split(',')
            .map(str::trim)
            .position(|value| {
                !value.is_empty()
                    && actual.is_some_and(|actual| value.eq_ignore_ascii_case(actual.trim()))
            })
            .unwrap_or(usize::MAX)
    };
    (
        rank(&settings.music_release_regions, region),
        rank(&settings.music_release_scripts, script),
    )
}

pub(crate) fn validate_release_preferences(settings: &crate::models::Settings) -> Result<()> {
    let valid = |preferences: &str, length: usize| {
        preferences.len() <= 256
            && preferences.split(',').map(str::trim).all(|value| {
                value.is_empty()
                    || value.len() == length && value.bytes().all(|byte| byte.is_ascii_alphabetic())
            })
    };
    if !valid(&settings.music_release_regions, 2) || !valid(&settings.music_release_scripts, 4) {
        return Err(AppError::new(
            "configuration",
            "Enter comma-separated two-letter release regions and four-letter release scripts.",
        ));
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicReleasePage {
    pub album_id: String,
    pub releases: Vec<MusicRelease>,
    pub page: u32,
    pub pages: u32,
    pub total: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicArtistAlbumPage {
    pub artist_id: String,
    pub albums: Vec<MusicAlbum>,
    pub page: u32,
    pub pages: u32,
    pub total: u32,
    pub album_type: Option<MusicAlbumType>,
}

/// A bounded batch of exact-edition album subscriptions created from an
/// artist's discography. Each album is resolved independently so one missing
/// or unavailable edition does not discard successful subscriptions.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicArtistSubscriptionRequest {
    pub artist_id: String,
    pub album_ids: Vec<String>,
    pub config: subscriptions::MusicSubscriptionConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicArtistSubscriptionFailure {
    pub album_id: String,
    pub error_code: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicArtistSubscriptionResult {
    pub artist: MusicArtist,
    pub created: Vec<subscriptions::MusicSubscription>,
    /// Existing album subscriptions are returned unchanged, regardless of their
    /// chosen edition. A batch must never replace their configuration.
    pub existing: Vec<subscriptions::MusicSubscription>,
    pub failures: Vec<MusicArtistSubscriptionFailure>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicSearchPage {
    pub artists: Vec<MusicArtist>,
    pub albums: Vec<MusicAlbum>,
    pub page: u32,
    pub pages: u32,
    pub total: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum MusicExploreMode {
    Chart,
    Fresh,
    Catalog,
    Douban,
    DoubanChart,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum MusicExploreEntity {
    Recording,
    Album,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicExploreRequest {
    #[serde(default = "default_explore_mode")]
    pub mode: MusicExploreMode,
    #[serde(default = "default_explore_entity")]
    pub entity: MusicExploreEntity,
    #[serde(default = "default_explore_page")]
    pub page: u32,
    #[serde(default = "default_explore_count")]
    pub count: u32,
    #[serde(default = "default_explore_range")]
    pub range_name: String,
    #[serde(default = "default_explore_sort_by")]
    pub sort_by: String,
    #[serde(default)]
    pub min_listen_count: u32,
    #[serde(default)]
    pub with_cover: bool,
    #[serde(default = "default_explore_days")]
    pub days: u32,
    #[serde(default = "default_explore_fresh_sort")]
    pub sort: String,
    #[serde(default = "default_true")]
    pub past: bool,
    #[serde(default = "default_true")]
    pub future: bool,
    /// Comma-separated Douban Music tags; empty defaults to `流行`.
    #[serde(default)]
    pub tags: String,
    /// Douban tag sort code: `U` (default), `S`, `R`, or `O`.
    #[serde(default = "default_douban_sort")]
    pub douban_sort: String,
}

impl Default for MusicExploreRequest {
    fn default() -> Self {
        Self {
            mode: default_explore_mode(),
            entity: default_explore_entity(),
            page: default_explore_page(),
            count: default_explore_count(),
            range_name: default_explore_range(),
            sort_by: default_explore_sort_by(),
            min_listen_count: 0,
            with_cover: false,
            days: default_explore_days(),
            sort: default_explore_fresh_sort(),
            past: true,
            future: true,
            tags: String::new(),
            douban_sort: default_douban_sort(),
        }
    }
}

fn default_explore_mode() -> MusicExploreMode {
    MusicExploreMode::Chart
}
fn default_explore_entity() -> MusicExploreEntity {
    MusicExploreEntity::Album
}
fn default_explore_page() -> u32 {
    1
}
fn default_explore_count() -> u32 {
    30
}
fn default_explore_range() -> String {
    "this_month".into()
}
fn default_explore_sort_by() -> String {
    "listen_count.desc".into()
}
fn default_explore_days() -> u32 {
    14
}
fn default_explore_fresh_sort() -> String {
    "release_date".into()
}
fn default_douban_sort() -> String {
    "U".into()
}
fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicExploreItem {
    pub id: String,
    pub entity: MusicExploreEntity,
    pub title: String,
    pub artist_name: String,
    pub artist_id: Option<String>,
    pub album: Option<String>,
    pub cover: Option<String>,
    pub listen_count: Option<u32>,
    pub release_date: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicExplorePage {
    pub artists: Vec<MusicArtist>,
    pub albums: Vec<MusicAlbum>,
    /// ListenBrainz recording-chart rows; empty for album/fresh/catalog modes.
    #[serde(default)]
    pub recordings: Vec<MusicExploreItem>,
    /// Normalized chart/fresh rows used by the explore panel.
    #[serde(default)]
    pub items: Vec<MusicExploreItem>,
    pub page: u32,
    pub pages: u32,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub total: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicAlbumDetails {
    pub album: MusicAlbum,
    pub release_id: Option<String>,
    pub selected_release: Option<MusicRelease>,
    pub tracks: Vec<MusicTrack>,
    pub tracks_complete: bool,
    pub related: Vec<MusicAlbum>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicArtistDetails {
    pub artist: MusicArtist,
    pub albums: Vec<MusicAlbum>,
    pub albums_total: u32,
    pub albums_complete: bool,
    pub related: Vec<MusicArtist>,
}

pub(crate) fn page(value: u32) -> Result<u32> {
    if !(1..=500).contains(&value) {
        return Err(AppError::new(
            "music_query",
            "Select a music result page between 1 and 500.",
        ));
    }
    Ok(value)
}

pub(crate) fn query(value: &str) -> Result<String> {
    let value = value.trim();
    if value.is_empty() || value.chars().count() > 200 || value.chars().any(char::is_control) {
        return Err(AppError::new(
            "music_query",
            "Enter a music search of at most 200 characters.",
        ));
    }
    Ok(value.to_string())
}

pub(crate) fn id(value: &str) -> Result<String> {
    let value = value.trim();
    let id = uuid::Uuid::parse_str(value).map_err(|_| {
        AppError::new(
            "music_id",
            "Select a valid MusicBrainz artist, recording, release-group, or release ID.",
        )
    })?;
    Ok(id.to_string())
}

fn artist_owns_target(target: &acquisition::MusicAcquisitionTarget, artist_id: &str) -> bool {
    target.album.artist_id.as_deref() == Some(artist_id)
        || target
            .release
            .artist_credits
            .as_ref()
            .is_some_and(|credits| {
                credits
                    .iter()
                    .any(|credit| credit.id.as_deref() == Some(artist_id))
            })
}

impl Engine {
    pub(crate) fn musicbrainz(&self) -> Result<MusicBrainz> {
        Ok(MusicBrainz {
            client: self.http.clone(),
            base: self.settings()?.musicbrainz_url,
        })
    }

    pub async fn music_search(&self, value: &str, requested_page: u32) -> Result<MusicSearchPage> {
        let value = query(value)?;
        let page_no = page(requested_page)?;
        // Browse search keeps this fixed order. Recognition and lyrics lookup
        // use the saved list and call the same merge.
        let (musicbrainz, theaudiodb, douban) = tokio::join!(
            self.query_catalog_source(MusicCatalogSource::MusicBrainz, &value, page_no),
            self.query_catalog_source(MusicCatalogSource::TheAudioDb, &value, page_no),
            self.query_catalog_source(MusicCatalogSource::DoubanMusic, &value, page_no),
        );
        let mut groups = Vec::new();
        let mut failure = None;
        accept_catalog_group(&mut groups, &mut failure, "musicbrainz", musicbrainz);
        accept_catalog_group(&mut groups, &mut failure, "theaudiodb", theaudiodb);
        accept_catalog_group(&mut groups, &mut failure, "doubanmusic", douban);
        finish_catalog_search(groups, failure, page_no)
    }

    /// Recognition and lyrics lookup walk the saved source order. Disabled and
    /// unconfigured sources are already omitted. One failure does not discard
    /// a later source; successful pages use the catalog search merge.
    pub async fn lookup_music_catalog(
        &self,
        value: &str,
        requested_page: u32,
    ) -> Result<MusicSearchPage> {
        let value = query(value)?;
        let page_no = page(requested_page)?;
        let sources = self.active_music_catalog_sources()?;
        self.search_selected_catalog(&value, page_no, &sources)
            .await
    }

    pub(crate) fn active_music_catalog_sources(&self) -> Result<Vec<MusicCatalogSource>> {
        let settings = self.settings()?;
        let mut active = Vec::new();
        for source in normalize_music_catalog_sources(&settings.music_catalog_sources) {
            if self.catalog_source_ready(&settings, source) {
                active.push(source);
            }
        }
        Ok(active)
    }

    fn catalog_source_ready(
        &self,
        settings: &crate::models::Settings,
        source: MusicCatalogSource,
    ) -> bool {
        match source {
            MusicCatalogSource::MusicBrainz => !settings.musicbrainz_url.trim().is_empty(),
            MusicCatalogSource::TheAudioDb => {
                !settings.theaudiodb_url.trim().is_empty()
                    && self
                        .vault
                        .get("theaudiodb_api_key")
                        .ok()
                        .is_some_and(|key| !key.trim().is_empty())
            }
            MusicCatalogSource::DoubanMusic => !settings.douban_url.trim().is_empty(),
        }
    }

    pub(crate) async fn search_selected_catalog(
        &self,
        query: &str,
        page_no: u32,
        sources: &[MusicCatalogSource],
    ) -> Result<MusicSearchPage> {
        let mut groups = Vec::new();
        let mut failure = None;
        for source in sources {
            let result = self.query_catalog_source(*source, query, page_no).await;
            accept_catalog_group(
                &mut groups,
                &mut failure,
                catalog_source_name(*source),
                result,
            );
        }
        finish_catalog_search(groups, failure, page_no)
    }

    async fn query_catalog_source(
        &self,
        source: MusicCatalogSource,
        query: &str,
        page_no: u32,
    ) -> Result<Option<MusicSearchPage>> {
        let settings = self.settings()?;
        match source {
            MusicCatalogSource::MusicBrainz => {
                if settings.musicbrainz_url.trim().is_empty() {
                    return Ok(None);
                }
                self.musicbrainz()?
                    .search(query, page_no)
                    .await
                    .map(|page| Some(catalog::stamp(page, MusicCatalogSource::MusicBrainz)))
            }
            MusicCatalogSource::TheAudioDb => {
                self.search_theaudiodb(&settings.theaudiodb_url, query, page_no)
                    .await
            }
            MusicCatalogSource::DoubanMusic => {
                self.search_douban_music(&settings.douban_url, query, page_no)
                    .await
            }
        }
    }

    /// Album and artist search when a TheAudioDB key is saved. A missing key or
    /// empty URL skips the source. Later pages do not repeat the unpaged API.
    async fn search_theaudiodb(
        &self,
        base_url: &str,
        query: &str,
        page_no: u32,
    ) -> Result<Option<MusicSearchPage>> {
        if page_no != 1 || base_url.trim().is_empty() {
            return Ok(None);
        }
        let Some(api_key) = self
            .vault
            .get("theaudiodb_api_key")
            .ok()
            .filter(|key| !key.trim().is_empty())
        else {
            return Ok(None);
        };
        let provider = crate::providers::theaudiodb::TheAudioDbCatalog::new(
            self.http.clone(),
            base_url,
            &api_key,
        )?;
        provider.search(query).await.map(Some)
    }

    /// Keyword search on the Frodo subject route. Tag and chart explore keep
    /// using the public HTML site and are not called from here.
    async fn search_douban_music(
        &self,
        base_url: &str,
        query: &str,
        page_no: u32,
    ) -> Result<Option<MusicSearchPage>> {
        if base_url.trim().is_empty() {
            return Ok(None);
        }
        let provider = DoubanMusic {
            client: self.http.clone(),
            base: base_url.to_string(),
        };
        provider.keyword_search(query, page_no).await.map(Some)
    }

    pub async fn music_explore(&self, request: MusicExploreRequest) -> Result<MusicExplorePage> {
        let page = page(request.page)?;
        let count = request.count.clamp(1, 100);
        match request.mode {
            MusicExploreMode::Catalog => {
                let mut result = self.musicbrainz()?.explore(page).await?;
                result.recordings = Vec::new();
                result.items = Vec::new();
                Ok(result)
            }
            MusicExploreMode::Chart => {
                let provider = ListenBrainz {
                    client: self.http.clone(),
                    base: self.settings()?.listenbrainz_url,
                };
                let items = provider
                    .chart(&request.range_name, request.entity, page, count)
                    .await?;
                let filtered = listenbrainz::filter_items(
                    items,
                    &request.sort_by,
                    request.min_listen_count,
                    request.with_cover,
                    count,
                );
                // Sitewide charts do not return a reliable total; keep paging open while a full page arrives.
                let pages = if filtered.len() as u32 >= count {
                    page.saturating_add(1).max(page)
                } else {
                    page.max(1)
                };
                Ok(listenbrainz::page_from_items(filtered, page, pages))
            }
            MusicExploreMode::Fresh => {
                let provider = ListenBrainz {
                    client: self.http.clone(),
                    base: self.settings()?.listenbrainz_url,
                };
                let all = provider
                    .fresh_releases(request.days, &request.sort, request.past, request.future)
                    .await?;
                let filtered = listenbrainz::filter_items(
                    all,
                    "listen_count.desc",
                    0,
                    request.with_cover,
                    u32::MAX,
                );
                let total = filtered.len() as u32;
                let pages = total.div_ceil(count).max(1);
                let start = page.saturating_sub(1).saturating_mul(count) as usize;
                let window = filtered
                    .into_iter()
                    .skip(start)
                    .take(count as usize)
                    .collect();
                let mut result = listenbrainz::page_from_items(window, page, pages);
                result.total = Some(total);
                Ok(result)
            }
            MusicExploreMode::Douban => {
                let provider = DoubanMusic {
                    client: self.http.clone(),
                    base: self.settings()?.douban_music_url,
                };
                let tags = douban_music::parse_tags(&request.tags);
                let sort = if request.douban_sort.trim().is_empty() {
                    "U"
                } else {
                    request.douban_sort.trim()
                };
                let items = if tags.len() == 1 {
                    let start = page.saturating_sub(1).saturating_mul(count);
                    provider.tag_page(&tags[0], start, count, sort).await?
                } else {
                    let scan = page.saturating_mul(count).saturating_mul(4).clamp(100, 300);
                    let mut pages = Vec::with_capacity(tags.len());
                    for tag in &tags {
                        pages.push(provider.tag_page(tag, 0, scan, sort).await?);
                    }
                    let matched = douban_music::intersect_by_id(pages);
                    let start = page.saturating_sub(1).saturating_mul(count) as usize;
                    matched
                        .into_iter()
                        .skip(start)
                        .take(count as usize)
                        .collect()
                };
                let filtered = douban_music::apply_cover_filter(items, request.with_cover);
                let pages = if filtered.len() as u32 >= count {
                    page.saturating_add(1).max(page)
                } else {
                    page.max(1)
                };
                Ok(douban_music::page_from_items(filtered, page, pages, None))
            }
            MusicExploreMode::DoubanChart => {
                let provider = DoubanMusic {
                    client: self.http.clone(),
                    base: self.settings()?.douban_music_url,
                };
                let all = provider.chart().await?;
                // Chart HTML summaries do not include covers; skip cover filtering.
                let total = all.len() as u32;
                let pages = total.div_ceil(count).max(1);
                let start = page.saturating_sub(1).saturating_mul(count) as usize;
                let window = all.into_iter().skip(start).take(count as usize).collect();
                let mut result = douban_music::page_from_items(window, page, pages, Some(total));
                result.total = Some(total);
                Ok(result)
            }
        }
    }

    pub async fn music_recordings(
        &self,
        value: &str,
        requested_page: u32,
    ) -> Result<MusicRecordingPage> {
        let query = query(value)?;
        let page = page(requested_page)?;
        self.musicbrainz()?.recordings(&query, page).await
    }

    pub async fn music_recording(&self, value: &str) -> Result<MusicRecording> {
        let id = id(value)?;
        self.musicbrainz()?.recording(&id).await
    }

    pub async fn music_recording_releases(
        &self,
        value: &str,
        requested_page: u32,
    ) -> Result<MusicRecordingReleasePage> {
        let id = id(value)?;
        let page = page(requested_page)?;
        self.musicbrainz()?.recording_releases(&id, page).await
    }

    pub async fn music_album(&self, value: &str) -> Result<MusicAlbumDetails> {
        let value = value.trim();
        if let Some(id) = value.strip_prefix("theaudiodb:") {
            return self.theaudiodb()?.album(id).await;
        }
        if douban_music::is_subject_id(value) {
            let provider = DoubanMusic {
                client: self.http.clone(),
                base: self.settings()?.douban_url,
            };
            return provider.album_related(value).await;
        }
        self.musicbrainz()?
            .preferred_album(&id(value)?, &self.settings()?)
            .await
    }

    pub async fn music_artist(&self, value: &str) -> Result<MusicArtistDetails> {
        if let Some(id) = value.trim().strip_prefix("theaudiodb:") {
            return self.theaudiodb()?.artist(id).await;
        }
        self.musicbrainz()?.artist(&id(value)?).await
    }

    fn theaudiodb(&self) -> Result<crate::providers::theaudiodb::TheAudioDbCatalog> {
        let settings = self.settings()?;
        let api_key = self.vault.get("theaudiodb_api_key")?;
        crate::providers::theaudiodb::TheAudioDbCatalog::new(
            self.http.clone(),
            &settings.theaudiodb_url,
            &api_key,
        )
    }

    pub async fn submit_artist_collection(
        &self,
        artist_id: &str,
        release_id: &str,
        directory: Option<&str>,
        downloader_id: Option<&str>,
        destination_fingerprint: &str,
    ) -> Result<crate::models::Job> {
        let artist_id = id(artist_id)?;
        let artist = self.musicbrainz()?.artist_identity(&artist_id).await?;
        if artist.id != artist_id {
            return Err(AppError::new(
                "music_identity",
                "The catalog returned a different artist.",
            ));
        }
        self.submit_music_intent(
            release_id,
            directory,
            downloader_id,
            destination_fingerprint,
            crate::downloads::MusicSubmission::Artist(&artist),
        )
        .await
    }

    pub async fn music_album_edition(
        &self,
        value: &str,
        release: &str,
    ) -> Result<MusicAlbumDetails> {
        let id = id(value)?;
        let release = crate::music::id(release)?;
        self.musicbrainz()?.album_edition(&id, &release).await
    }

    pub async fn music_album_releases(
        &self,
        value: &str,
        requested_page: u32,
    ) -> Result<MusicReleasePage> {
        let id = id(value)?;
        let page = page(requested_page)?;
        let mut result = self.musicbrainz()?.album_releases(&id, page).await?;
        let settings = self.settings()?;
        result
            .releases
            .sort_by_key(|release| release_preference(&settings, Some(release)));
        Ok(result)
    }

    pub async fn music_artist_albums(
        &self,
        value: &str,
        requested_page: u32,
        album_type: Option<MusicAlbumType>,
    ) -> Result<MusicArtistAlbumPage> {
        let id = id(value)?;
        let page = page(requested_page)?;
        self.musicbrainz()?
            .artist_albums(&id, page, album_type)
            .await
    }

    /// Create paused or enabled exact-edition subscriptions for selected
    /// release groups in an artist's catalog. Album resolution is intentionally
    /// bounded and isolated per item; the caller receives partial outcomes and
    /// can retry failures without duplicating completed subscriptions.
    pub async fn save_music_artist_subscriptions(
        &self,
        mut request: MusicArtistSubscriptionRequest,
    ) -> Result<MusicArtistSubscriptionResult> {
        let artist_id = id(&request.artist_id)?;
        if request.album_ids.is_empty() || request.album_ids.len() > 50 {
            return Err(AppError::new(
                "music_artist_batch",
                "Select between 1 and 50 artist albums.",
            ));
        }
        let mut album_ids = std::collections::HashSet::new();
        let mut normalized_ids = Vec::with_capacity(request.album_ids.len());
        for value in request.album_ids {
            let album_id = id(&value)?;
            if album_ids.insert(album_id.clone()) {
                normalized_ids.push(album_id);
            }
        }
        request.config.query = request.config.query.trim().to_owned();
        subscriptions::validate_config(&request.config)?;
        let endpoint = acquisition::endpoint(self)?;
        let artist = self.musicbrainz()?.artist_identity(&artist_id).await?;
        let mut created = Vec::new();
        let mut existing = Vec::new();
        let mut failures = Vec::new();
        for album_id in normalized_ids {
            if acquisition::endpoint(self)? != endpoint {
                failures.push(MusicArtistSubscriptionFailure {
                    album_id,
                    error_code: "music_acquisition_catalog_changed".into(),
                });
                continue;
            }
            // Repeat requests, including after a lost client response, preserve
            // an existing album's exact edition, routing and activation state.
            let prior = self
                .music_subscriptions()?
                .into_iter()
                .find(|subscription| {
                    subscription.target.album.id == album_id
                        && acquisition::target_endpoint(self, &subscription.target.id)
                            .is_ok_and(|saved| saved == endpoint)
                });
            if let Some(subscription) = prior {
                if artist_owns_target(&subscription.target, &artist_id) {
                    existing.push(subscription);
                } else {
                    failures.push(MusicArtistSubscriptionFailure {
                        album_id,
                        error_code: "music_artist_album_mismatch".into(),
                    });
                }
                continue;
            }
            let target = match self.create_music_acquisition_target(&album_id, None).await {
                Ok(target) => target,
                Err(error) => {
                    failures.push(MusicArtistSubscriptionFailure {
                        album_id,
                        error_code: error.code,
                    });
                    continue;
                }
            };
            if !artist_owns_target(&target, &artist_id) {
                failures.push(MusicArtistSubscriptionFailure {
                    album_id,
                    error_code: "music_artist_album_mismatch".into(),
                });
                continue;
            }
            match self.save_artist_album_subscription(subscriptions::MusicSubscriptionRequest {
                id: None,
                expected_revision: None,
                target_id: target.id,
                config: request.config.clone(),
            }) {
                Ok((subscription, true)) => created.push(subscription),
                Ok((subscription, false)) => existing.push(subscription),
                Err(error) => failures.push(MusicArtistSubscriptionFailure {
                    album_id,
                    error_code: error.code,
                }),
            }
        }
        Ok(MusicArtistSubscriptionResult {
            artist,
            created,
            existing,
            failures,
        })
    }
}
