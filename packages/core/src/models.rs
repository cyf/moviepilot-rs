pub use crate::catalog::filters::{BrowseFilters, BrowseMatch};
pub use crate::catalog::options::{CatalogCode, CatalogKeywordPage, CatalogOption, CatalogOptions};
pub use crate::classification::types::*;
pub use crate::downloads::files::{TorrentContent, TorrentContentFile};
pub use crate::downloads::removal::{
    DownloadRemoval, DownloadRemovalBatchFailure, DownloadRemovalBatchPreview,
    DownloadRemovalBatchResult, DownloadRemovalPage, DownloadRemovalPreview, DownloadRemovalState,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct Settings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub http_proxy_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub http_proxy_username: Option<String>,
    /// Reuse successful metadata reads and notification authorization tokens in memory.
    #[serde(default = "default_memory_cache")]
    pub memory_cache: bool,
    #[serde(default)]
    pub recognition_words: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(as = "Option<Vec<String>>", optional)]
    pub custom_release_groups: Vec<String>,
    #[serde(default)]
    pub download_directory: Option<String>,
    pub tmdb_url: String,
    #[serde(default)]
    #[ts(as = "Option<bool>", optional)]
    pub tmdb_original_artwork: bool,
    /// Title discovery/detail source. TMDB remains the default for full
    /// automation compatibility; Bangumi is a credential-free anime source.
    #[serde(default)]
    pub metadata_provider: MetadataProviderKind,
    #[serde(default = "default_bangumi_url")]
    pub bangumi_url: String,
    #[serde(default = "default_anilist_url")]
    pub anilist_url: String,
    #[serde(default = "default_douban_url")]
    pub douban_url: String,
    /// Public Douban Music site origin used for tag pages and the new-release chart.
    #[serde(default = "default_douban_music_url")]
    pub douban_music_url: String,
    #[serde(default = "default_tvdb_url")]
    pub tvdb_url: String,
    /// Credential-free IMDb suggestion endpoint (`…/suggestion/x`).
    #[serde(default = "default_imdb_suggestion_url")]
    pub imdb_suggestion_url: String,
    /// Credential-free IMDb GraphQL endpoint used for title details.
    #[serde(default = "default_imdb_graphql_url")]
    pub imdb_graphql_url: String,
    #[serde(default = "default_musicbrainz_url")]
    pub musicbrainz_url: String,
    #[serde(default = "default_music_release_regions")]
    pub music_release_regions: String,
    #[serde(default = "default_music_release_scripts")]
    pub music_release_scripts: String,
    #[serde(default = "default_music_metadata_to_simplified")]
    pub music_metadata_to_simplified: bool,
    #[serde(default)]
    pub music_lyrics_to_simplified: bool,
    #[serde(default = "default_music_lyrics_policy")]
    pub music_lyrics_policy: crate::music::lyrics::MusicLyricsPolicy,
    #[serde(default = "default_music_cue_enable")]
    pub music_cue_enable: bool,
    /// Cover Art Archive origin used for reviewed embedded cover downloads.
    #[serde(default = "default_coverart_url")]
    pub coverart_url: String,
    /// Credential-free ListenBrainz API origin used for chart/fresh explore.
    #[serde(default = "default_listenbrainz_url")]
    pub listenbrainz_url: String,
    /// Credential-free LRCLIB origin used for remote lyrics lookup.
    #[serde(default = "default_lrclib_url")]
    pub lrclib_url: String,
    /// Credential-free AMLL TTML API origin; empty disables this source.
    #[serde(default = "default_amll_url")]
    pub amll_url: String,
    /// TheAudioDB V1 JSON origin used when `theaudiodb_api_key` is configured.
    #[serde(default = "default_theaudiodb_url")]
    pub theaudiodb_url: String,
    /// Ordered MusicBrainz, TheAudioDB, and Douban Music sources for recognition
    /// and lyrics lookup. Omitted settings keep the catalog search order.
    #[serde(default = "default_music_catalog_sources")]
    pub music_catalog_sources: Vec<crate::music::MusicCatalogSource>,
    pub prowlarr_url: String,
    pub qbittorrent_url: String,
    pub qbittorrent_username: String,
    #[serde(default)]
    pub downloader_kind: DownloaderKind,
    #[serde(default)]
    pub transmission_url: String,
    #[serde(default)]
    pub transmission_username: String,
    #[serde(default)]
    pub rtorrent_url: String,
    #[serde(default)]
    pub rtorrent_username: String,
    pub library_path: String,
    /// Reconcile the local library automatically when files change on disk.
    #[serde(default)]
    pub library_watch_enabled: bool,
    #[serde(default)]
    pub library_auto_import_nfo: bool,
    #[serde(default)]
    pub library_auto_match_movies: bool,
    #[serde(default)]
    pub library_auto_match_tv: bool,
    pub path_mappings: Vec<PathMapping>,
    pub language: String,
    pub theme: String,
    /// Fuwari-style theme color. Every brand token derives from this hue.
    #[serde(default = "default_hue")]
    pub hue: u16,
    #[serde(default = "default_subscription_search_interval_hours")]
    pub subscription_search_interval_hours: u32,
    pub media_server_url: String,
    pub media_server_kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub media_server_scan_paths: Option<Vec<PathMapping>>,
    #[serde(default)]
    pub media_server_sync_enabled: bool,
    #[serde(default)]
    pub naming: NamingRules,
    #[serde(default)]
    pub postprocessing: PostprocessPolicy,
    /// Absolute path of the interpreter used for protocol-v2 Python plugins.
    /// Empty means the Python bridge is unavailable.
    #[serde(default)]
    pub plugin_python_path: String,
    /// Preferred OpenSubtitles language code when a search omits an explicit language.
    /// Empty keeps the provider's unfiltered language behavior.
    #[serde(default)]
    pub subtitle_default_language: String,
    /// When true and `fanart_api_key` is configured, fill missing poster/backdrop URLs from Fanart.tv.
    #[serde(default = "default_true")]
    pub fanart_enable: bool,
    /// Comma-separated Fanart language preference order (for example `zh,en`).
    #[serde(default = "default_fanart_lang")]
    pub fanart_lang: String,
    /// Fanart.tv webservice base URL (`…/v3`).
    #[serde(default = "default_fanart_url")]
    pub fanart_url: String,
}
fn default_true() -> bool {
    true
}
fn default_fanart_lang() -> String {
    "zh,en".into()
}
fn default_fanart_url() -> String {
    "https://webservice.fanart.tv/v3".into()
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            http_proxy_url: None,
            http_proxy_username: None,
            memory_cache: true,
            recognition_words: Default::default(),
            custom_release_groups: Default::default(),
            download_directory: Default::default(),
            tmdb_url: Default::default(),
            tmdb_original_artwork: false,
            metadata_provider: Default::default(),
            bangumi_url: Default::default(),
            anilist_url: Default::default(),
            douban_url: Default::default(),
            douban_music_url: Default::default(),
            tvdb_url: Default::default(),
            imdb_suggestion_url: Default::default(),
            imdb_graphql_url: Default::default(),
            musicbrainz_url: Default::default(),
            music_release_regions: default_music_release_regions(),
            music_release_scripts: default_music_release_scripts(),
            music_metadata_to_simplified: default_music_metadata_to_simplified(),
            music_lyrics_to_simplified: false,
            music_lyrics_policy: default_music_lyrics_policy(),
            music_cue_enable: default_music_cue_enable(),
            coverart_url: Default::default(),
            listenbrainz_url: Default::default(),
            lrclib_url: Default::default(),
            amll_url: Default::default(),
            theaudiodb_url: Default::default(),
            music_catalog_sources: default_music_catalog_sources(),
            prowlarr_url: Default::default(),
            qbittorrent_url: Default::default(),
            qbittorrent_username: Default::default(),
            downloader_kind: Default::default(),
            transmission_url: Default::default(),
            transmission_username: Default::default(),
            rtorrent_url: Default::default(),
            rtorrent_username: Default::default(),
            library_path: Default::default(),
            library_watch_enabled: false,
            library_auto_import_nfo: false,
            library_auto_match_movies: false,
            library_auto_match_tv: false,
            path_mappings: Default::default(),
            language: Default::default(),
            theme: Default::default(),
            hue: Default::default(),
            subscription_search_interval_hours: Default::default(),
            media_server_url: Default::default(),
            media_server_kind: Default::default(),
            media_server_scan_paths: None,
            media_server_sync_enabled: Default::default(),
            naming: Default::default(),
            postprocessing: Default::default(),
            plugin_python_path: Default::default(),
            subtitle_default_language: Default::default(),
            fanart_enable: true,
            fanart_lang: default_fanart_lang(),
            fanart_url: default_fanart_url(),
        }
    }
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum MetadataProviderKind {
    #[default]
    Tmdb,
    Bangumi,
    AniList,
    Douban,
    Tvdb,
    Imdb,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum DownloaderKind {
    #[default]
    Qbittorrent,
    Transmission,
    Rtorrent,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct PostprocessPolicy {
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub site_subtitles: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub site_tv_subtitles: Option<bool>,
    pub scrape: bool,
    pub artwork: bool,
    pub tv_series_directory: String,
}
impl Default for PostprocessPolicy {
    fn default() -> Self {
        Self {
            enabled: false,
            site_subtitles: None,
            site_tv_subtitles: None,
            scrape: false,
            artwork: false,
            tv_series_directory:
                "TV/{{title}}{% if year %} ({{year}}){% endif %} [tmdb-{{tmdbid}}]".into(),
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum PostprocessState {
    Queued,
    Running,
    Review,
    Completed,
    Skipped,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum PostprocessPhase {
    Organization,
    Metadata,
    Complete,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct PostprocessScrape {
    pub item_id: String,
    pub plan_id: Option<String>,
    pub completed: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct PostprocessTask {
    pub id: String,
    pub title: String,
    pub state: PostprocessState,
    pub phase: PostprocessPhase,
    pub policy: PostprocessPolicy,
    pub context_key: String,
    pub organization_plan_id: Option<String>,
    pub scrapes: Vec<PostprocessScrape>,
    pub job_id: Option<String>,
    pub error_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub automatic_retries: Option<u8>,
    pub created_at: String,
    pub updated_at: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct PostprocessDetail {
    pub task: PostprocessTask,
    pub organization: Option<OrganizationPlan>,
    pub scrapes: Vec<ScrapePlan>,
    #[serde(default)]
    pub older_versions: Vec<PostprocessOlderVersion>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct PostprocessOlderVersion {
    pub path: String,
    pub replacement: String,
    pub deletion: crate::storage_browser::StorageDeleteReview,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct NamingRules {
    pub movie: String,
    pub tv: String,
    pub unrecognized_tv: String,
}
impl Default for NamingRules {
    fn default() -> Self {
        Self {
            movie: "Movies/{{title}}{% if year %} ({{year}}){% endif %} [tmdb-{{tmdbid}}]/{{title}}{% if year %} ({{year}}){% endif %}{% if multiple_files %} - {{original_name}}{% endif %}{% if part %}-{{part}}{% endif %}{% if videoFormat %} - {{videoFormat}}{% endif %}{{fileExt}}".into(),
            tv: "TV/{{title}}{% if year %} ({{year}}){% endif %} [tmdb-{{tmdbid}}]/Season {{season}}/{{title}}{% if year %} ({{year}}){% endif %} - {{season_episode}}{% if part %}-{{part}}{% endif %}{{fileExt}}".into(),
            unrecognized_tv: "TV/{{title}}{% if year %} ({{year}}){% endif %} [tmdb-{{tmdbid}}]/{{original_name}}{{fileExt}}".into(),
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct NamingPreviewRequest {
    pub rules: NamingRules,
    pub media: Media,
    pub filename: String,
    pub multiple_files: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ServerLibrary {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub locations: Vec<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ServerMedia {
    pub id: String,
    pub library_id: String,
    pub kind: String,
    pub title: String,
    pub year: String,
    pub overview: String,
    pub tmdb_id: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub episode_tmdb_id: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub imdb_id: Option<String>,
    pub series_id: Option<String>,
    pub series_title: String,
    pub season: Option<u32>,
    pub episodes: Vec<u32>,
    pub paths: Vec<String>,
    pub recognition: ReleaseRecognition,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub music: Option<ServerMusicMetadata>,
}

/// Request a credential-free web link for an item in a configured media server.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ServerMediaPlaybackRequest {
    pub server_id: Option<String>,
    pub item_id: String,
}

/// A provider-generated item link that can be opened by the desktop client.
/// The URL never contains the server credential; providers authenticate in
/// their own web application when required.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ServerMediaPlaybackLink {
    pub server_id: String,
    pub server_name: String,
    pub server_kind: String,
    pub item_id: String,
    pub url: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ServerMediaArtworkRequest {
    pub server_id: Option<String>,
    pub library_id: String,
    pub item_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ServerMediaArtwork {
    pub mime: String,
    pub data: String,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ServerPlaybackRequest {
    pub server_id: Option<String>,
    pub limit: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ServerPlaybackItem {
    pub id: String,
    pub title: String,
    pub series_title: Option<String>,
    pub season: Option<u32>,
    pub episode: Option<u32>,
    pub percent: Option<f64>,
    pub url: String,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize, TS)]
pub struct ServerMediaCounts {
    pub movies: u32,
    pub shows: u32,
    pub episodes: Option<u32>,
    pub music: u32,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MediaStatistics {
    pub totals: ServerMediaCounts,
    pub monthly: ServerMediaCounts,
    pub week: Vec<OrganizationDay>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct OrganizationDay {
    pub date: String,
    pub count: u32,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct OrganizationRecord {
    pub id: String,
    pub title: String,
    pub kind: String,
    pub source: Option<String>,
    pub destination: String,
    pub organized_at: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct OrganizationHistory {
    pub items: Vec<OrganizationRecord>,
    pub page: u32,
    pub pages: u32,
    pub total: u32,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct OrganizationHistorySources {
    pub root: crate::storage_browser::StorageRoot,
    pub entries: Vec<crate::storage_browser::StorageEntry>,
}
#[derive(Debug, Default, Clone, Serialize, Deserialize, TS)]
pub struct DownloaderStatistics {
    pub download_speed: f64,
    pub upload_speed: f64,
    pub downloaded: f64,
    pub uploaded: f64,
    pub free_space: Option<f64>,
}
/// Metadata and stream properties reported by a remote server. These are not
/// verified local track bindings or measured organization receipts.
#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
pub struct ServerMusicMetadata {
    pub album_id: Option<String>,
    pub album_title: String,
    pub artists: Vec<String>,
    pub album_artists: Vec<String>,
    pub track_count: Option<u32>,
    pub disc: Option<u32>,
    pub position: Option<u32>,
    pub release_id: Option<String>,
    pub release_group_id: Option<String>,
    pub recording_id: Option<String>,
    pub release_track_id: Option<String>,
    pub audio: Vec<ServerAudioProperties>,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
pub struct ServerAudioProperties {
    pub codec: String,
    pub sample_rate_hz: Option<u32>,
    pub bit_depth: Option<u32>,
    pub bitrate_bps: Option<u32>,
    pub channels: Option<u32>,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
pub struct ServerLibraryStatus {
    pub server_kind: String,
    pub libraries: Vec<ServerLibrary>,
    pub synced_at: Option<String>,
    pub attempted_at: Option<String>,
    pub error_code: Option<String>,
    pub job_id: Option<String>,
    pub syncing: bool,
    pub current: bool,
    pub enabled: bool,
    pub movies: u32,
    pub shows: u32,
    pub episodes: u32,
    pub matched: u32,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub albums: Option<u32>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub tracks: Option<u32>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct ServerBrowseRequest {
    pub server_id: Option<String>,
    pub library_id: Option<String>,
    pub series_id: Option<String>,
    #[ts(optional = nullable)]
    pub album_id: Option<String>,
    pub query: String,
    pub page: u32,
}
impl Default for ServerBrowseRequest {
    fn default() -> Self {
        Self {
            server_id: None,
            library_id: None,
            series_id: None,
            album_id: None,
            query: String::new(),
            page: 1,
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ServerMediaPage {
    pub items: Vec<ServerMedia>,
    pub page: u32,
    pub total: u32,
    pub pages: u32,
}

/// Query the last complete media-server snapshots for a reviewed title.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ServerMediaAvailabilityRequest {
    pub media: Media,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub season: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ServerEpisodeCoverage {
    pub season: u32,
    pub episodes: Vec<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ServerMediaAvailability {
    pub server_id: String,
    pub server_name: String,
    pub server_kind: String,
    pub current: bool,
    pub synced_at: Option<String>,
    pub exists: bool,
    pub episodes: Vec<ServerEpisodeCoverage>,
}
impl Settings {
    pub fn downloader_url(&self) -> &str {
        match self.downloader_kind {
            DownloaderKind::Qbittorrent => &self.qbittorrent_url,
            DownloaderKind::Transmission => &self.transmission_url,
            DownloaderKind::Rtorrent => &self.rtorrent_url,
        }
    }
    pub fn initial() -> Self {
        Self {
            memory_cache: default_memory_cache(),
            tmdb_url: "https://api.themoviedb.org/3".into(),
            metadata_provider: MetadataProviderKind::Tmdb,
            bangumi_url: default_bangumi_url(),
            anilist_url: default_anilist_url(),
            douban_url: default_douban_url(),
            douban_music_url: default_douban_music_url(),
            tvdb_url: default_tvdb_url(),
            imdb_suggestion_url: default_imdb_suggestion_url(),
            imdb_graphql_url: default_imdb_graphql_url(),
            musicbrainz_url: default_musicbrainz_url(),
            coverart_url: default_coverart_url(),
            listenbrainz_url: default_listenbrainz_url(),
            lrclib_url: default_lrclib_url(),
            amll_url: default_amll_url(),
            theaudiodb_url: default_theaudiodb_url(),
            language: "en".into(),
            theme: "system".into(),
            hue: DEFAULT_HUE,
            subscription_search_interval_hours: default_subscription_search_interval_hours(),
            media_server_kind: "jellyfin".into(),
            ..Default::default()
        }
    }
}
fn default_memory_cache() -> bool {
    true
}

fn default_music_metadata_to_simplified() -> bool {
    true
}

fn default_music_cue_enable() -> bool {
    true
}

fn default_music_lyrics_policy() -> crate::music::lyrics::MusicLyricsPolicy {
    crate::music::lyrics::MusicLyricsPolicy::Upgrade
}
fn default_musicbrainz_url() -> String {
    "https://musicbrainz.org/ws/2".into()
}
fn default_music_release_regions() -> String {
    "CN,TW,HK".into()
}
fn default_music_release_scripts() -> String {
    "Hans,Hant,Latn".into()
}
fn default_coverart_url() -> String {
    crate::providers::DEFAULT_COVERART_URL.into()
}
fn default_listenbrainz_url() -> String {
    crate::providers::DEFAULT_LISTENBRAINZ_URL.into()
}
fn default_lrclib_url() -> String {
    "https://lrclib.net".into()
}
fn default_amll_url() -> String {
    "https://api.amll.dev".into()
}
fn default_theaudiodb_url() -> String {
    "https://www.theaudiodb.com/api/v1/json".into()
}
fn default_music_catalog_sources() -> Vec<crate::music::MusicCatalogSource> {
    use crate::music::MusicCatalogSource::{DoubanMusic, MusicBrainz, TheAudioDb};
    vec![MusicBrainz, TheAudioDb, DoubanMusic]
}
fn default_bangumi_url() -> String {
    "https://api.bgm.tv".into()
}
fn default_anilist_url() -> String {
    "https://graphql.anilist.co".into()
}
fn default_douban_url() -> String {
    "https://frodo.douban.com/api/v2".into()
}
fn default_douban_music_url() -> String {
    crate::providers::DEFAULT_DOUBAN_MUSIC_URL.into()
}
fn default_tvdb_url() -> String {
    "https://api4.thetvdb.com/v4".into()
}
fn default_imdb_suggestion_url() -> String {
    "https://v2.sg.media-imdb.com/suggestion/x".into()
}
fn default_imdb_graphql_url() -> String {
    "https://caching.graphql.imdb.com/".into()
}
fn default_subscription_search_interval_hours() -> u32 {
    24
}
/// Kept in step with `defaultHue` in the frontend appearance module.
pub const DEFAULT_HUE: u16 = 250;
fn default_hue() -> u16 {
    DEFAULT_HUE
}
#[derive(Debug, Clone, Serialize, Deserialize, TS, PartialEq, Eq)]
pub struct PathMapping {
    pub remote: String,
    pub local: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct Media {
    /// Alternate TV episode numbering. None means the provider's aired order.
    /// This context follows accepted downloads and library items across restart.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub episode_group: Option<String>,
    /// Local immutable metadata snapshot used by accepted downloads and plans.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub episode_order_revision: Option<String>,
    /// IDs are local to this provider. Older documents without a source are TMDB.
    #[serde(default)]
    #[ts(as = "Option<MetadataProviderKind>", optional)]
    pub provider: MetadataProviderKind,
    #[serde(default)]
    pub imdb_id: Option<String>,
    #[serde(default)]
    pub facts: MediaFacts,
    pub id: u32,
    pub kind: String,
    pub title: String,
    pub original_title: String,
    /// TMDB alternative titles and translations used when matching a release name.
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub original_language: Option<String>,
    pub year: String,
    pub overview: String,
    pub poster: Option<String>,
    pub backdrop: Option<String>,
    pub rating: f64,
}
impl Media {
    pub fn require_tmdb(&self) -> crate::Result<()> {
        if self.provider != MetadataProviderKind::Tmdb {
            return Err(crate::AppError::new(
                "metadata_identity",
                "This operation requires a reviewed TMDB identity. Search the title in the TMDB catalog before creating automation or organizing files.",
            ));
        }
        crate::episode_groups::validate_selection(self.episode_group.as_deref())?;
        if self
            .episode_order_revision
            .as_ref()
            .is_some_and(|revision| {
                self.episode_group.is_none()
                    || revision.len() != 64
                    || !revision.bytes().all(|byte| byte.is_ascii_hexdigit())
            })
        {
            return Err(crate::AppError::new(
                "episode_group_validation",
                "The saved episode ordering is invalid. Select the episode group again.",
            ));
        }
        if self.episode_group.is_some() && self.kind != "tv" {
            return Err(crate::AppError::new(
                "episode_group_validation",
                "Episode groups require a TMDB television identity.",
            ));
        }
        Ok(())
    }

    pub(crate) fn subscription_key(&self, season: Option<u32>) -> String {
        let season = if self.kind == "tv" {
            season
                .map(|number| format!(":{number}"))
                .unwrap_or_default()
        } else {
            String::new()
        };
        let order = self
            .episode_group
            .as_ref()
            .map(|group| format!(":g:{group}"))
            .unwrap_or_default();
        format!("{}:{}{season}{order}", self.kind, self.id)
    }

    pub(crate) fn same_episode_order(&self, other: &Self) -> bool {
        self.episode_group == other.episode_group
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct CastMember {
    #[serde(default)]
    pub id: Option<u32>,
    pub name: String,
    pub role: String,
    pub order: u32,
    pub thumbnail: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct DoubanComment {
    pub author: Option<String>,
    pub title: Option<String>,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct DoubanCommentPage {
    pub items: Vec<DoubanComment>,
    pub has_more: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MediaMetadata {
    pub media: Media,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub english_title: Option<String>,
    #[serde(default)]
    pub collection: Option<CollectionSummary>,
    pub release_date: String,
    pub tagline: String,
    pub runtime_minutes: Option<u32>,
    pub genres: Vec<String>,
    pub studios: Vec<String>,
    pub countries: Vec<String>,
    pub imdb_id: Option<String>,
    pub tvdb_id: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub douban_id: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub bangumi_id: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub anilist_id: Option<u32>,
    pub directors: Vec<String>,
    pub writers: Vec<String>,
    pub cast: Vec<CastMember>,
    #[serde(default)]
    pub status: ProductionState,
    #[serde(default)]
    pub seasons: Vec<SeasonSummary>,
    #[serde(default)]
    pub episode_count: Option<u32>,
    #[serde(default)]
    pub next_episode: Option<EpisodeAirInfo>,
}
#[derive(Debug, Clone, Copy, Default, Eq, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ProductionState {
    #[default]
    Unknown,
    Planned,
    InProduction,
    Released,
    Returning,
    Ended,
    Cancelled,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct SeasonSummary {
    pub id: u32,
    pub season: u32,
    pub title: String,
    pub overview: String,
    pub episode_count: u32,
    pub air_date: String,
    pub poster: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct EpisodeAirInfo {
    pub season: u32,
    pub episode: u32,
    pub title: String,
    pub air_date: String,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum BrowseSource {
    #[default]
    Trending,
    Popular,
    TopRated,
    Upcoming,
    NowPlaying,
    AiringToday,
    OnTheAir,
    Filtered,
    Search,
    Collection,
    Recommendations,
    Similar,
    PersonCredits,
    DoubanAnimation,
    DoubanWeeklyChinese,
    DoubanWeeklyGlobal,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum BrowseSort {
    #[default]
    Popularity,
    Rating,
    ReleaseDate,
    PopularityAscending,
    RatingAscending,
    ReleaseDateAscending,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct BrowseRequest {
    pub kind: String,
    pub source: BrowseSource,
    pub query: String,
    pub page: u32,
    pub genre_ids: Vec<u32>,
    pub year: Option<u32>,
    pub sort: BrowseSort,
    pub reference_id: Option<u32>,
    #[ts(optional = nullable)]
    pub filters: Option<BrowseFilters>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub provider: Option<MetadataProviderKind>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub douban_sort: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub douban_tags: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub bangumi_category: Option<u8>,
}
impl Default for BrowseRequest {
    fn default() -> Self {
        Self {
            kind: "movie".into(),
            source: BrowseSource::Trending,
            query: String::new(),
            page: 1,
            genre_ids: vec![],
            year: None,
            sort: BrowseSort::Popularity,
            reference_id: None,
            filters: None,
            provider: None,
            douban_sort: None,
            douban_tags: None,
            bangumi_category: None,
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MediaPage {
    pub items: Vec<Media>,
    pub page: u32,
    pub total_pages: u32,
    pub total_results: u32,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct CollectionSummary {
    pub id: u32,
    pub name: String,
    pub overview: String,
    pub poster: Option<String>,
    pub backdrop: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct CollectionPage {
    pub items: Vec<CollectionSummary>,
    pub page: u32,
    pub total_pages: u32,
    pub total_results: u32,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct CollectionDetails {
    pub collection: CollectionSummary,
    pub movies: Vec<Media>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct Genre {
    pub id: u32,
    pub name: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct PersonSummary {
    pub id: u32,
    #[serde(default)]
    pub provider: MetadataProviderKind,
    pub name: String,
    pub original_name: String,
    pub department: String,
    pub profile: Option<String>,
    pub known_for: Vec<Media>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct PersonPage {
    pub items: Vec<PersonSummary>,
    pub page: u32,
    pub total_pages: u32,
    pub total_results: u32,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct PersonDetails {
    pub id: u32,
    pub provider: MetadataProviderKind,
    pub name: String,
    pub biography: String,
    pub birthday: String,
    pub deathday: String,
    pub birthplace: String,
    pub department: String,
    pub profile: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct EpisodeMetadata {
    pub id: u32,
    pub season: u32,
    pub episode: u32,
    pub title: String,
    pub overview: String,
    pub air_date: String,
    pub runtime_minutes: Option<u32>,
    pub rating: f64,
    pub still: Option<String>,
    pub directors: Vec<String>,
    pub writers: Vec<String>,
    pub cast: Vec<CastMember>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct SeasonMetadata {
    pub id: u32,
    pub season: u32,
    pub title: String,
    pub overview: String,
    pub air_date: String,
    pub poster: Option<String>,
    pub episodes: Vec<EpisodeMetadata>,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum TextMatchMode {
    #[default]
    Terms,
    Regex,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ReleaseMatchField {
    Title,
    Description,
    Labels,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct ReleaseRule {
    pub id: String,
    pub name: String,
    pub required: String,
    pub excluded: String,
    pub fields: Vec<ReleaseMatchField>,
    pub min_seeders: u32,
    pub min_size_mib: Option<f64>,
    pub max_size_mib: Option<f64>,
    pub min_age_minutes: Option<f64>,
    pub max_age_minutes: Option<f64>,
    pub download_volume_factor: Option<f64>,
    /// A matching original language accepts the rule before other predicates.
    pub original_languages: Vec<String>,
    /// A matching origin country accepts the rule before other predicates.
    pub origin_countries: Vec<String>,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct ReleaseRuleGroup {
    pub id: String,
    pub name: String,
    pub expression: String,
    pub media_kind: Option<String>,
    /// Restrict a typed group to the effective classification category.
    pub category_id: Option<String>,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct ReleaseRuleCatalog {
    pub revision: String,
    pub rules: Vec<ReleaseRule>,
    pub groups: Vec<ReleaseRuleGroup>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ReleaseRuleLibrary {
    pub catalog: ReleaseRuleCatalog,
    pub builtins: Vec<ReleaseRule>,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct ReleaseRuleFacts {
    pub title: String,
    pub description: String,
    pub labels: Vec<String>,
    pub size: f64,
    pub seeders: u32,
    pub attributes: ReleaseAttributes,
    pub original_language: Option<String>,
    /// Origin countries from media metadata at acceptance.
    pub origin_countries: Vec<String>,
    /// Effective category at acceptance; historical comparisons retain this fact.
    pub category_id: Option<String>,
    /// Acquisition-time instant, retained when historical rules are re-evaluated.
    pub evaluated_at: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ReleaseRulePriority {
    pub fingerprint: String,
    pub catalog_revision: String,
    pub score: u32,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ReleaseRuleGroupMatch {
    pub group_id: String,
    pub level: Option<u32>,
    pub applied: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ReleaseRuleDecision {
    pub matches: bool,
    pub priority: Option<ReleaseRulePriority>,
    pub groups: Vec<ReleaseRuleGroupMatch>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ReleaseRulePreviewRequest {
    pub catalog: ReleaseRuleCatalog,
    pub group_ids: Vec<String>,
    pub release: ReleaseRuleFacts,
    pub media_kind: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ReleaseFilterPreviewRequest {
    #[serde(default)]
    pub text_match_mode: TextMatchMode,
    pub required: String,
    pub excluded: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub labels: Vec<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ReleaseFilterPreview {
    pub required_match: bool,
    pub excluded_match: bool,
    pub matches: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct Release {
    pub guid: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub labels: Vec<String>,
    pub indexer: String,
    pub download_url: String,
    pub size: f64,
    pub seeders: u32,
    pub protocol: String,
    #[serde(default)]
    pub info_hash: Option<String>,
    #[serde(default)]
    pub attributes: ReleaseAttributes,
}
/// Optional public source facts; an absent value is unknown, never normal/free by default.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct ReleaseAttributes {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub tracker_subtitles: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub imdb_id: Option<String>,
    /// Normalized source category evidence; a filename never supplies this fact.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub media_category: Option<ReleaseMediaCategory>,
    pub published_at: Option<String>,
    pub download_volume_factor: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub upload_volume_factor: Option<f64>,
    pub promotion_expires_at: Option<String>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ReleaseMediaCategory {
    Music,
    Video,
    Other,
    Mixed,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum SiteKind {
    #[default]
    NexusPhp,
    Mtorrent,
    TorrentLeech,
    Milkie,
    Yema,
    Tnode,
    Haidan,
    Hddolby,
    Rousi,
    Sunnypt,
    Gazelle,
    Unit3d,
    Iptorrents,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum NexusAccountTemplate {
    #[default]
    Auto,
    Standard,
    Pterclub,
    Keepfrds,
    Sjtu,
    FileList,
}
/// Provider-neutral search intent. IMDb IDs retain leading zeros and their media type.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ResourceQuery {
    Text {
        query: String,
    },
    Categorized {
        query: String,
        kind: ResourceMediaKind,
    },
    TvSeason {
        query: String,
        season: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional = nullable)]
        media: Option<Box<Media>>,
    },
    MovieTitle {
        query: String,
        media: Box<Media>,
    },
    Imdb {
        id: String,
        kind: ResourceMediaKind,
    },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ResourceMediaKind {
    Movie,
    Tv,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum SubscriptionRefreshKind {
    #[serde(alias = "电影")]
    Movie,
    #[serde(alias = "电视剧")]
    Tv,
    #[serde(alias = "音乐")]
    Music,
}

impl SubscriptionRefreshKind {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Movie => "movie",
            Self::Tv => "tv",
            Self::Music => "music",
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct SiteConfig {
    /// Collect unread message bodies during account refresh; opening messages may mark them read.
    pub collect_messages: bool,
    /// Warn below share ratio 1, except for VIP accounts; at most once per UTC day.
    pub warn_low_ratio: bool,
    /// Account-page layout override for NexusPHP mirrors; Auto recognizes known hosts.
    pub account_template: NexusAccountTemplate,
    /// None inherits the application default; explicit legacy selects original settings.
    pub downloader_id: Option<String>,
    /// NexusPHP's site-specific IMDb search_area; None uses ordinary keyword search.
    pub imdb_search_area: Option<u32>,
    pub id: String,
    pub name: String,
    pub url: String,
    pub kind: SiteKind,
    pub enabled: bool,
    pub priority: u32,
    pub user_agent: String,
    pub timeout_seconds: u32,
    pub max_pages: u32,
}
impl Default for SiteConfig {
    fn default() -> Self {
        Self {
            collect_messages: false,
            warn_low_ratio: true,
            account_template: NexusAccountTemplate::Auto,
            downloader_id: None,
            imdb_search_area: None,
            id: String::new(),
            name: String::new(),
            url: String::new(),
            kind: SiteKind::NexusPhp,
            enabled: true,
            priority: 0,
            user_agent: String::new(),
            timeout_seconds: 15,
            max_pages: 1,
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct Site {
    pub config: SiteConfig,
    pub revision: String,
    pub credential_saved: bool,
    pub last_checked: Option<String>,
    pub last_error: Option<String>,
    pub last_results: Option<u32>,
    pub truncated: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct SearchIssue {
    pub site_id: Option<String>,
    pub name: String,
    pub code: String,
    pub retryable: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct SearchSourceSummary {
    pub site_id: Option<String>,
    pub name: String,
    pub state: SearchSourceState,
    pub candidates: Option<u32>,
    pub error_code: Option<String>,
    pub retry_at: Option<String>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum SearchSourceState {
    Completed,
    Limited,
    Failed,
    Deferred,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct SiteSearchDeferral {
    pub site_id: String,
    pub name: String,
    pub retry_at: String,
    pub reason: SiteSearchDeferralReason,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum SiteSearchDeferralReason {
    Busy,
    Cooldown,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct SiteSearchBudgetStatus {
    pub site_id: String,
    pub busy: bool,
    pub retry_at: Option<String>,
    pub consecutive_failures: u32,
    pub success_streak: u32,
    pub last_outcome: Option<String>,
    pub last_error: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ResourceSearchTags {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub title: Option<String>,
    pub season_episode: String,
    pub release_group: Option<String>,
    pub video_codec: Option<String>,
    pub edition: String,
    pub resolution: u32,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ResourceSearchResult {
    pub releases: Vec<Release>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub tags: Option<std::collections::BTreeMap<String, ResourceSearchTags>>,
    pub failures: Vec<SearchIssue>,
    pub truncated: Vec<String>,
    #[serde(default)]
    pub deferred: Vec<SiteSearchDeferral>,
    pub searched: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub next_site_ids: Option<Vec<String>>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct Download {
    pub hash: String,
    pub name: String,
    pub progress: f64,
    pub state: String,
    pub size: f64,
    pub speed: f64,
    pub content_path: String,
    pub category: String,
    #[serde(default)]
    pub tags: Vec<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct DownloadControlFailure {
    pub hash: String,
    pub error_code: String,
    pub message: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct DownloadBatchControlResult {
    pub action: String,
    pub requested: u32,
    pub succeeded: Vec<String>,
    pub failures: Vec<DownloadControlFailure>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum DownloadQueueAction {
    Top,
    Up,
    Down,
    Bottom,
}
impl DownloadQueueAction {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Top => "top",
            Self::Up => "up",
            Self::Down => "down",
            Self::Bottom => "bottom",
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum DownloadTaskState {
    Submitting,
    Awaiting,
    Downloading,
    Paused,
    Checking,
    Moving,
    Completed,
    Error,
    Missing,
    Unmatched,
    Uncertain,
    OutsideCategory,
    ConnectionChanged,
    Untracked,
    Failed,
    Retired,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct DownloadTask {
    #[serde(default)]
    pub downloader_id: Option<String>,
    #[serde(default)]
    pub classification_policy_revision: Option<String>,
    #[serde(default)]
    pub classification: Option<ClassificationSnapshot>,
    #[serde(default)]
    pub recognition_rules: Option<RecognitionSnapshot>,
    #[serde(default)]
    pub requested_directory: Option<String>,
    pub id: String,
    pub release_id: String,
    pub release_title: String,
    pub media: Option<Media>,
    pub info_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub alternate_info_hash: Option<String>,
    pub torrent_hash: Option<String>,
    pub reference: Option<String>,
    pub connection_key: Option<String>,
    pub state: DownloadTaskState,
    pub progress: f64,
    pub downloader_state: Option<String>,
    pub error_code: Option<String>,
    pub content_path: Option<String>,
    pub created_at: String,
    pub accepted_at: Option<String>,
    pub last_seen_at: Option<String>,
    pub checked_at: Option<String>,
    #[serde(default)]
    pub library_item_ids: Vec<String>,
    #[serde(default)]
    pub organized_at: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct DownloadMonitor {
    pub attempted_at: String,
    pub successful_at: Option<String>,
    pub error_code: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct DownloadHistory {
    pub tasks: Vec<DownloadTask>,
    pub monitor: Option<DownloadMonitor>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct DownloadReconciliation {
    pub checked: u32,
    pub matched: u32,
    pub needs_review: u32,
    pub checked_at: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LocalizedMessage {
    BrowserPush {
        #[ts(type = "unknown")]
        payload: serde_json::Value,
    },
    SiteLowRatio {
        site: String,
        ratio: f64,
    },
    SiteUnread {
        site: String,
        count: u32,
    },
    SiteMessage {
        site: String,
        title: String,
        date: String,
        body: String,
    },
    PostprocessReview {
        title: String,
        code: String,
    },
    PostprocessCompleted {
        title: String,
    },
    DownloadAccepted,
    DownloadCompleted {
        title: String,
    },
    DownloadNeedsReview {
        title: String,
        code: String,
    },
    ScrapeProgress {
        completed: u32,
        total: u32,
    },
    ScrapeBatchProgress {
        completed: u32,
        total: u32,
        failed: u32,
    },
    Completed,
    Interrupted,
    Error {
        code: String,
        message: String,
    },
    SubmissionUncertain {
        code: String,
        message: String,
    },
    SubscriptionMatched {
        title: String,
    },
    SubscriptionCompleted {
        title: String,
    },
    SubscriptionFailed {
        title: String,
        code: String,
        message: String,
    },
    RefreshFailed {
        code: String,
        message: String,
    },
    ScrapeRefreshFailed {
        code: String,
        message: String,
    },
    EpisodeUnrecognized {
        filename: String,
    },
    SubtitleSkipped {
        filename: String,
        reason: SubtitleSkipReason,
    },
    SubscriptionSearchSkipped,
    SubscriptionSearchDeferred {
        retry_at: String,
        sites: u32,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct Job {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub state: String,
    pub detail: String,
    #[serde(default)]
    pub localized_detail: Option<LocalizedMessage>,
    pub created_at: String,
    #[serde(default)]
    pub subscription_search: Option<SubscriptionSearch>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct SubscriptionSearch {
    pub subscription_id: String,
    pub revision: String,
    pub trigger: SubscriptionSearchTrigger,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub error_code: Option<String>,
    /// Durable batch that groups this search with the other titles in the same request.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub batch_id: Option<String>,
    /// Zero-based order of this title inside its batch. Restart continues at the first unfinished position.
    #[serde(default)]
    pub position: u32,
    /// On a partial search, only these direct sites remain to be searched after the retry time.
    #[serde(default)]
    pub pending_site_ids: Option<Vec<String>>,
    #[serde(default)]
    pub deferred_until: Option<String>,
    #[serde(default)]
    pub sources: Vec<SearchSourceSummary>,
}
/// User-visible progress for one subscription search request.
///
/// Counts are projected from the linked per-title jobs. `processed_count` is
/// finished + failed + cancelled + skipped. A batch is failed when any task
/// failed, cancelled when any task was cancelled or cancellation was requested,
/// skipped when any task was skipped, and completed otherwise.
/// `resume_cursor` is the subscription id of the next unfinished title.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct SubscriptionSearchBatch {
    pub id: String,
    pub source: SubscriptionSearchTrigger,
    pub state: String,
    pub total_count: u32,
    pub finished_count: u32,
    pub failed_count: u32,
    pub cancelled_count: u32,
    pub skipped_count: u32,
    pub processed_count: u32,
    pub cancel_requested: bool,
    pub can_cancel: bool,
    pub created_at: String,
    pub updated_at: String,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub last_error: Option<String>,
    /// Subscription id of the next title that is still queued or running.
    /// None once every title in the batch has reached a terminal state.
    #[serde(default)]
    pub resume_cursor: Option<String>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum SubscriptionSearchTrigger {
    Manual,
    Scheduled,
    Batch,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct Subscription {
    #[serde(default)]
    pub downloader_id: Option<String>,
    #[serde(default)]
    pub search_imdb: bool,
    #[serde(default)]
    pub category_id: Option<String>,
    #[serde(default)]
    pub custom_words: Vec<String>,
    #[serde(default)]
    pub download_directory: Option<String>,
    pub id: String,
    #[serde(default)]
    pub revision: String,
    pub media: Media,
    pub query: String,
    pub min_seeders: u32,
    pub required: String,
    pub excluded: String,
    #[serde(default)]
    pub text_match_mode: TextMatchMode,
    #[serde(default)]
    pub interval_minutes: Option<u32>,
    pub enabled: bool,
    pub last_run: Option<String>,
    #[serde(default)]
    pub source: SubscriptionSource,
    #[serde(default)]
    pub source_policy: SubscriptionSourcePolicy,
    #[serde(default)]
    pub season: Option<u32>,
    #[serde(default = "first_episode")]
    pub start_episode: u32,
    #[serde(default)]
    pub end_episode: Option<u32>,
    /// When a season-scoped subscription reaches completion, create the next TMDB season if it exists.
    #[serde(default)]
    pub follow_new_seasons: bool,
    #[serde(default)]
    pub quality: QualityPolicy,
    #[serde(default)]
    pub episode_policy: EpisodePolicy,
    #[serde(default)]
    pub completion_policy: SubscriptionCompletionPolicy,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct SubscriptionSourcePolicy {
    /// None follows enabled sites; an empty list selects no direct sites.
    pub site_ids: Option<Vec<String>>,
    pub include_prowlarr: bool,
    pub allow_partial: bool,
    /// None follows enabled feeds; an empty list selects no feeds.
    pub rss_feed_ids: Option<Vec<String>>,
}
impl Default for SubscriptionSourcePolicy {
    fn default() -> Self {
        Self {
            site_ids: None,
            include_prowlarr: true,
            allow_partial: true,
            rss_feed_ids: None,
        }
    }
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum SubscriptionCompletionPolicy {
    #[default]
    KeepWatching,
    ArchiveAcquired,
    ArchiveAvailable,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum SubscriptionCompletionBasis {
    Acquired,
    Available,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct SubscriptionHistory {
    pub id: String,
    pub subscription: Subscription,
    pub progress: SubscriptionProgress,
    pub basis: SubscriptionCompletionBasis,
    pub completed_at: String,
    pub restored_at: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct SubscriptionHistoryRequest {
    pub page: u32,
    pub media_kind: Option<String>,
    pub query: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct SubscriptionHistoryPage {
    pub items: Vec<SubscriptionHistory>,
    pub total: u32,
    pub page: u32,
    pub pages: u32,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum EpisodePolicy {
    #[default]
    Manual,
    Metadata,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct SubscriptionEpisode {
    pub episode: u32,
    pub air_date: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct SubscriptionMetadata {
    pub subscription_id: String,
    pub episodes: Vec<SubscriptionEpisode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub season_air_year: Option<u32>,
    pub refreshed_at: Option<String>,
    pub attempted_at: String,
    pub error_code: Option<String>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum SubscriptionProgressState {
    Searching,
    Downloading,
    Upgrading,
    Waiting,
    Complete,
    Review,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct SubscriptionProgress {
    pub subscription_id: String,
    pub state: SubscriptionProgressState,
    pub total: Option<u32>,
    pub acquired: u32,
    pub available: u32,
    pub missing_episodes: Vec<u32>,
    pub upgrade_episodes: Vec<u32>,
    pub upcoming_episodes: Vec<u32>,
    pub checked_at: String,
    pub metadata: Option<SubscriptionMetadata>,
    pub error_code: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct SubscriptionCalendarRequest {
    pub start: String,
    pub end: String,
    pub subscription_id: Option<String>,
    pub media_kind: Option<String>,
    pub include_paused: bool,
    pub page: u32,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct SubscriptionCalendarEpisode {
    pub season: u32,
    pub episode: u32,
    pub title: String,
    pub air_date: Option<String>,
    pub runtime_minutes: Option<u32>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum CalendarAvailability {
    Missing,
    Partial,
    Available,
    Unknown,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct SubscriptionCalendarEvent {
    pub id: String,
    pub subscription_id: String,
    pub media: Media,
    pub enabled: bool,
    pub date: String,
    pub season: Option<u32>,
    pub episodes: Vec<SubscriptionCalendarEpisode>,
    pub runtime_minutes: Option<u32>,
    pub acquired: u32,
    pub available: u32,
    pub upgrades: u32,
    pub availability: CalendarAvailability,
    pub needs_review: bool,
    pub stale: bool,
    pub snapshot_at: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct SubscriptionCalendarDay {
    pub date: String,
    pub events: u32,
    pub releases: u32,
    pub titles: Vec<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct SubscriptionCalendarIssue {
    pub subscription_id: String,
    pub title: String,
    pub code: String,
    pub attempted_at: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct SubscriptionCalendarPage {
    pub items: Vec<SubscriptionCalendarEvent>,
    pub days: Vec<SubscriptionCalendarDay>,
    pub issues: Vec<SubscriptionCalendarIssue>,
    pub undated: u32,
    pub total: u32,
    pub page: u32,
    pub pages: u32,
    pub today: String,
    pub refresh_needed: bool,
}
fn first_episode() -> u32 {
    1
}
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum SubscriptionSource {
    #[default]
    Search,
    Rss,
    Both,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct QualityPolicy {
    pub rule_groups: Vec<String>,
    pub min_resolution: u32,
    pub max_resolution: u32,
    pub sources: Vec<ReleaseSource>,
    pub allow_upgrades: bool,
    pub upgrade_until: u32,
    pub full_season_upgrades: bool,
}
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, TS,
)]
#[serde(rename_all = "snake_case")]
pub enum ReleaseSource {
    #[default]
    Unknown,
    Cam,
    Dvd,
    Hdtv,
    Webrip,
    Webdl,
    Bluray,
    Remux,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
pub struct ReleaseRecognition {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub imdb_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub tmdb_ids: Option<Vec<u32>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub tmdb_tv: Option<bool>,
    #[serde(default)]
    pub rule_priority: Option<ReleaseRulePriority>,
    #[serde(default)]
    pub rule_facts: Option<ReleaseRuleFacts>,
    pub title: String,
    pub year: Option<u32>,
    pub season: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub season_conflict: Option<bool>,
    pub episodes: Vec<u32>,
    #[serde(default)]
    pub part: Option<String>,
    #[serde(default)]
    pub effect: Option<String>,
    #[serde(default)]
    pub release_group: Option<String>,
    #[serde(default)]
    pub video_codec: Option<String>,
    #[serde(default)]
    pub audio_codec: Option<String>,
    #[serde(default)]
    pub web_source: Option<String>,
    #[serde(default)]
    pub fps: Option<u32>,
    pub resolution: u32,
    pub source: ReleaseSource,
    pub proper: bool,
}

impl ReleaseSource {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Unknown => "",
            Self::Cam => "CAM",
            Self::Dvd => "DVD",
            Self::Hdtv => "HDTV",
            Self::Webrip => "WEBRip",
            Self::Webdl => "WEB-DL",
            Self::Bluray => "Blu-ray",
            Self::Remux => "Remux",
        }
    }
}

impl ReleaseRecognition {
    pub(crate) fn edition(&self) -> String {
        [
            self.source.label(),
            self.effect.as_deref().unwrap_or_default(),
        ]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct RecognitionSnapshot {
    pub version: u32,
    pub words: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(as = "Option<Vec<String>>", optional)]
    pub release_groups: Vec<String>,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct RecognitionPreviewRequest {
    pub title: String,
    pub description: String,
    pub words: Vec<String>,
    pub inherit: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub release_groups: Option<Vec<String>>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct RecognitionPreview {
    pub title: String,
    pub description: String,
    pub applied_lines: Vec<u32>,
    pub recognition: ReleaseRecognition,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AcquisitionScope {
    Movie,
    Episodes { season: u32, episodes: Vec<u32> },
    Season { season: u32 },
    Legacy,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum AcquisitionState {
    Pending,
    Submitted,
    Uncertain,
    Failed,
    Ignored,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct SubscriptionAcquisition {
    #[serde(default)]
    #[ts(optional = nullable)]
    pub episode_group: Option<String>,
    pub id: String,
    pub subscription_id: String,
    #[serde(default)]
    pub media_id: u32,
    #[serde(default)]
    pub media_kind: String,
    pub release_id: String,
    pub release_title: String,
    pub scope: AcquisitionScope,
    pub recognition: ReleaseRecognition,
    pub state: AcquisitionState,
    pub error_code: Option<String>,
    pub created_at: String,
    #[serde(default)]
    pub download_task_id: Option<String>,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
pub struct RssFeedAuth {
    /// `None` retains the saved value; `Some("")` clears it; `Some(value)` replaces it.
    #[serde(default)]
    pub cookie: Option<String>,
    #[serde(default)]
    pub authorization: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct RssFeed {
    pub id: String,
    #[serde(default)]
    pub revision: String,
    pub name: String,
    pub enabled: bool,
    pub interval_minutes: u32,
    pub last_run: Option<String>,
    pub last_error: Option<String>,
    /// True when Cookie or Authorization headers are stored for this feed. Never persisted.
    #[serde(default)]
    pub auth_saved: bool,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum OrganizationFileKind {
    #[default]
    Video,
    Subtitle,
    AudioTrack,
    BlurayFile,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum SubtitleSkipReason {
    Unmatched,
    Ambiguous,
    MissingPair,
    TooLarge,
    UnsafeName,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct OrganizationEntry {
    #[serde(default)]
    pub kind: OrganizationFileKind,
    #[serde(default)]
    pub video_source: Option<String>,
    pub source: String,
    pub destination: String,
    pub size: f64,
    pub collision: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct OrganizationPlan {
    #[serde(default)]
    pub classification: Option<ClassificationSnapshot>,
    pub id: String,
    pub entries: Vec<OrganizationEntry>,
    pub warnings: Vec<String>,
    #[serde(default)]
    pub localized_warnings: Vec<LocalizedMessage>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct LibraryItem {
    /// Accepted destination ownership for libraries outside the profile's default root.
    #[serde(default)]
    pub location: Option<LibraryLocation>,
    #[serde(default)]
    pub classification: Option<ClassificationSnapshot>,
    pub id: String,
    pub media: Media,
    pub path: String,
    pub added_at: String,
    #[serde(default)]
    pub recognition: Option<ReleaseRecognition>,
    #[serde(default)]
    pub availability: LibraryAvailability,
    #[serde(default)]
    pub checked_at: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct LibraryLocation {
    pub root: String,
    pub identity: String,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum LibraryAvailability {
    #[default]
    Unchecked,
    Present,
    Missing,
    Unavailable,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct LibraryFile {
    pub id: String,
    pub path: String,
    pub size: f64,
    pub recognition: ReleaseRecognition,
    pub availability: LibraryAvailability,
    pub library_item_id: Option<String>,
    pub checked_at: String,
    // Checked again before applying an identification after a network request.
    pub signature: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct LibraryScanReport {
    pub root: String,
    pub present: u32,
    pub missing: u32,
    pub unavailable: u32,
    pub unidentified: u32,
    pub skipped_links: u32,
    pub scanned_at: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct LibraryInventory {
    pub files: Vec<LibraryFile>,
    pub last_scan: Option<LibraryScanReport>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ScrapeOptions {
    pub nfo: bool,
    pub artwork: bool,
    pub series_root: Option<String>,
    /// When true, existing NFO/artwork sidecars are replaced after a same-directory backup.
    #[serde(default)]
    pub replace_existing: bool,
    /// When true with a series root, Fanart also fills other existing `Season N` directories.
    #[serde(default)]
    pub all_season_artwork: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum SidecarDisposition {
    Create,
    Preserve,
    /// Existing sidecar will be moved to `backup_path` before writing the new file.
    Replace,
    Written,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ScrapeEntry {
    pub id: String,
    pub path: String,
    pub kind: String,
    pub disposition: SidecarDisposition,
    pub nfo_text: Option<String>,
    pub image_url: Option<String>,
    /// Destination for the previous sidecar when `disposition` is `Replace`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backup_path: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ScrapePlan {
    pub id: String,
    pub item_id: String,
    pub media: Media,
    pub source: String,
    pub language: String,
    pub entries: Vec<ScrapeEntry>,
    pub created_at: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ScrapeResult {
    pub id: String,
    pub job_id: String,
    pub item_id: String,
    pub created: Vec<String>,
    pub preserved: Vec<String>,
    /// Sidecar destinations whose previous files were moved to backups before rewrite.
    #[serde(default)]
    pub replaced: Vec<String>,
    pub completed_at: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct Notification {
    pub id: String,
    pub level: String,
    pub message: String,
    #[serde(default)]
    pub localized_message: Option<LocalizedMessage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub artwork: Option<String>,
    pub created_at: String,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum NotificationChannelKind {
    Desktop,
    Telegram,
    Slack,
    Discord,
    Webhook,
    Qq,
    Wechat,
    WechatClawBot,
    DingTalk,
    Feishu,
    SynologyChat,
    VoceChat,
    WebPush,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum FeishuRecipientType {
    #[default]
    ChatId,
    OpenId,
    UserId,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct NotificationChannelConfig {
    pub id: String,
    pub name: String,
    pub kind: NotificationChannelKind,
    pub endpoint: String,
    pub target: String,
    pub enabled: bool,
    pub levels: Vec<String>,
    pub timeout_seconds: u32,
    #[serde(default)]
    pub feishu_recipient_type: FeishuRecipientType,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct NotificationChannel {
    pub config: NotificationChannelConfig,
    pub revision: String,
    pub credential_saved: bool,
}
// Tokens and complete webhook URLs are input-only and stay in the OS vault.
#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
pub struct NotificationCredential {
    pub token: String,
    pub webhook_url: String,
    #[serde(default)]
    pub signing_secret: String,
    #[serde(default)]
    pub app_id: String,
    #[serde(default)]
    pub app_secret: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub wechat_callback: Option<WechatCallbackCredential>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub slack_app_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub discord_receive: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub clawbot_receive: Option<bool>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct WechatCallbackCredential {
    pub token: String,
    pub encoding_aes_key: String,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum NotificationDeliveryState {
    Pending,
    Sending,
    Sent,
    Failed,
    Uncertain,
    Cancelled,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct NotificationDelivery {
    pub id: String,
    pub notification_id: String,
    pub channel_id: String,
    pub channel_name: String,
    pub channel_revision: String,
    #[serde(default = "notification_language")]
    pub language: String,
    pub state: NotificationDeliveryState,
    pub attempts: u32,
    pub error_code: Option<String>,
    pub next_attempt_at: String,
    pub created_at: String,
    pub updated_at: String,
}
fn notification_language() -> String {
    "en".into()
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct NotificationDeliveryPage {
    pub items: Vec<NotificationDelivery>,
    pub total: u32,
}

/// A local authenticated endpoint that feeds one workflow trigger.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct WebhookConfig {
    pub id: String,
    pub name: String,
    pub workflow_id: String,
    pub enabled: bool,
    pub revision: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct Webhook {
    pub config: WebhookConfig,
    pub token_saved: bool,
    pub endpoint: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct WebhookToken {
    pub webhook: Webhook,
    pub token: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct WebhookReceipt {
    pub id: String,
    pub webhook_id: String,
    pub workflow_id: String,
    pub request_id: String,
    pub event: WorkflowEvent,
    #[ts(type = "unknown")]
    pub payload: serde_json::Value,
    pub received_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct WebhookReceiptPage {
    pub items: Vec<WebhookReceipt>,
    pub page: u32,
    pub total: u32,
    pub pages: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
pub struct Workflow {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub steps: Vec<String>,
    pub enabled: bool,
    #[serde(default)]
    pub nodes: Vec<WorkflowNode>,
    #[serde(default)]
    pub edges: Vec<WorkflowEdge>,
    #[serde(default)]
    pub trigger: WorkflowTrigger,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub max_workers: Option<u32>,
    #[serde(default)]
    pub revision: u32,
}
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WorkflowTrigger {
    #[default]
    Manual,
    Interval {
        minutes: u32,
    },
    Cron {
        expression: String,
    },
    Event {
        event: WorkflowEventKind,
    },
    FilteredEvent {
        event: WorkflowEventKind,
        #[ts(type = "Record<string, unknown>")]
        conditions: serde_json::Map<String, serde_json::Value>,
    },
    Webhook {
        webhook_id: String,
    },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum WorkflowEventKind {
    DownloadCompleted,
    FilesOrganized,
    SubscriptionCompleted,
    SiteRefreshed,
    WebhookReceived,
    MediaServerWebhook,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct WorkflowEvent {
    pub sequence: u32,
    pub kind: WorkflowEventKind,
    pub subject_id: String,
    pub title: String,
    pub created_at: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WorkflowAction {
    SearchResources {
        request: WorkflowResourceSearch,
    },
    FilterResources {
        resources: Vec<WorkflowResource>,
        filter: WorkflowResourceFilter,
    },
    DownloadResources {
        resources: Vec<WorkflowResource>,
        #[serde(default)]
        policy: WorkflowDownloadPolicy,
    },
    FetchMedia {
        request: BrowseRequest,
        max_pages: u32,
        max_items: u32,
    },
    FetchMediaCharts {
        charts: Vec<String>,
    },
    FilterMedia {
        medias: Vec<Media>,
        filter: WorkflowMediaFilter,
    },
    AddSubscriptions {
        medias: Vec<Media>,
        policy: WorkflowSubscriptionPolicy,
    },
    SearchSubscriptions,
    ProcessRss,
    FetchRss {
        feed_id: String,
        max_items: u32,
        #[serde(default)]
        match_media: bool,
        #[serde(default)]
        request: WorkflowRssRequest,
    },
    ReconcileDownloads,
    FetchDownloads {
        task_ids: Vec<String>,
        #[serde(default)]
        wait_seconds: u32,
    },
    AwaitDownloads {
        task_ids: Vec<String>,
        #[serde(default)]
        wait_seconds: u32,
    },
    OrganizeDownloads {
        task_ids: Vec<String>,
    },
    OrganizeIntake {
        entries: Vec<crate::intake::IntakeRevisionRequest>,
    },
    TransferStorage {
        review: Option<crate::storage_browser::StorageTransferReview>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        reviews: Option<Vec<crate::storage_browser::StorageTransferReview>>,
    },
    ScanStorage {
        request: Option<crate::storage_browser::StorageListRequest>,
    },
    ScanStorageChanges {
        request: Option<crate::storage_browser::StorageListRequest>,
    },
    RecognizeStorage {
        #[serde(default)]
        files: Vec<crate::storage_browser::StorageFileDownloadRequest>,
    },
    PreviewStorageOrganization {
        #[serde(default)]
        files: Vec<crate::storage_browser::StorageFileDownloadRequest>,
        target: Option<crate::storage_browser::StorageListRequest>,
    },
    OrganizeStorage {
        #[serde(default)]
        files: Vec<crate::storage_browser::StorageFileDownloadRequest>,
        target: Option<crate::storage_browser::StorageListRequest>,
    },
    ScrapeWebdav {
        #[serde(default)]
        files: Vec<crate::storage_browser::StorageFileDownloadRequest>,
        #[serde(default)]
        artwork: bool,
    },
    ScrapeLibraryFiles {
        batch_id: String,
        item_ids: Vec<String>,
    },
    ScanLibrary,
    RefreshMediaServer,
    Notify {
        message: String,
    },
    NotifyWorkflowResult {
        channel_ids: Vec<String>,
    },
    NotifyWorkflowDefault,
    Note {
        text: String,
    },
    Wait {
        seconds: u32,
    },
    InvokePlugin {
        plugin_id: String,
        method: String,
        #[ts(type = "unknown")]
        params: serde_json::Value,
    },
}
#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct WorkflowMediaFilter {
    pub kind: Option<String>,
    pub min_rating: Option<f64>,
    pub year: Option<u32>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct WorkflowResource {
    pub id: String,
    pub release: Release,
    pub media: Option<Media>,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct WorkflowRssRequest {
    pub timeout_seconds: Option<u32>,
    pub content_type: Option<String>,
    pub referer: Option<String>,
    pub user_agent: Option<String>,
    pub direct: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub use_proxy: Option<bool>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct WorkflowResourceSearch {
    pub search_imdb: bool,
    pub query: String,
    pub medias: Vec<Media>,
    pub site_ids: Option<Vec<String>>,
    pub include_prowlarr: bool,
    pub max_items: u32,
    pub allow_partial: bool,
    pub match_media: bool,
    pub match_keyword_media: bool,
    pub season: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub year: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub kind: Option<String>,
}
impl Default for WorkflowResourceSearch {
    fn default() -> Self {
        Self {
            search_imdb: false,
            query: String::new(),
            medias: vec![],
            site_ids: None,
            include_prowlarr: true,
            max_items: 20,
            allow_partial: false,
            match_media: true,
            match_keyword_media: false,
            season: None,
            year: None,
            kind: None,
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct WorkflowResourceFilter {
    pub rule_groups: Vec<String>,
    pub min_seeders: u32,
    pub required: String,
    pub excluded: String,
    pub text_match_mode: TextMatchMode,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub quality_pattern: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub resolution_pattern: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub effect_pattern: Option<String>,
    pub min_size_gib: Option<f64>,
    pub max_size_gib: Option<f64>,
    pub min_resolution: u32,
    pub max_resolution: u32,
    pub sources: Vec<ReleaseSource>,
    pub order: WorkflowResourceOrder,
    pub limit: u32,
    pub per_media: bool,
}
impl Default for WorkflowResourceFilter {
    fn default() -> Self {
        Self {
            rule_groups: vec![],
            min_seeders: 1,
            required: String::new(),
            excluded: String::new(),
            text_match_mode: TextMatchMode::default(),
            quality_pattern: None,
            resolution_pattern: None,
            effect_pattern: None,
            min_size_gib: None,
            max_size_gib: None,
            min_resolution: 0,
            max_resolution: 0,
            sources: vec![],
            order: WorkflowResourceOrder::Quality,
            limit: 1,
            per_media: true,
        }
    }
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum WorkflowResourceOrder {
    Quality,
    Seeders,
    Smallest,
    Largest,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct WorkflowDownloadPolicy {
    #[serde(default)]
    pub downloader_id: Option<String>,
    pub category_id: Option<String>,
    pub download_directory: Option<String>,
    pub labels: Vec<String>,
    pub rule_groups: Vec<String>,
    pub only_missing: bool,
    pub allow_upgrades: bool,
    pub upgrade_until: u32,
    pub season: Option<u32>,
    pub start_episode: u32,
    pub end_episode: Option<u32>,
}
impl Default for WorkflowDownloadPolicy {
    fn default() -> Self {
        Self {
            downloader_id: None,
            category_id: None,
            download_directory: None,
            labels: Vec::new(),
            rule_groups: vec![],
            only_missing: false,
            allow_upgrades: false,
            upgrade_until: 0,
            season: None,
            start_episode: 1,
            end_episode: None,
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct WorkflowSubscriptionPolicy {
    #[serde(default)]
    pub downloader_id: Option<String>,
    pub search_imdb: bool,
    pub category_id: Option<String>,
    pub custom_words: Vec<String>,
    pub download_directory: Option<String>,
    pub min_seeders: u32,
    pub required: String,
    pub excluded: String,
    pub text_match_mode: TextMatchMode,
    pub interval_minutes: Option<u32>,
    pub enabled: bool,
    pub source: SubscriptionSource,
    pub source_policy: SubscriptionSourcePolicy,
    pub season: Option<u32>,
    pub start_episode: u32,
    pub end_episode: Option<u32>,
    pub quality: QualityPolicy,
    pub episode_policy: EpisodePolicy,
    pub completion_policy: SubscriptionCompletionPolicy,
}
impl Default for WorkflowSubscriptionPolicy {
    fn default() -> Self {
        Self {
            downloader_id: None,
            search_imdb: false,
            category_id: None,
            custom_words: vec![],
            download_directory: None,
            min_seeders: 1,
            required: String::new(),
            excluded: String::new(),
            text_match_mode: TextMatchMode::default(),
            interval_minutes: None,
            enabled: true,
            source: SubscriptionSource::Search,
            source_policy: SubscriptionSourcePolicy::default(),
            season: Some(1),
            start_episode: 1,
            end_episode: None,
            quality: QualityPolicy::default(),
            episode_policy: EpisodePolicy::Manual,
            completion_policy: SubscriptionCompletionPolicy::KeepWatching,
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct WorkflowSubscriptionResult {
    pub created: u32,
    pub existing: u32,
    pub duplicates: u32,
    pub completed: u32,
    pub subscription_ids: Vec<String>,
    pub history_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub unresolved: Option<Vec<Media>>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct WorkflowNode {
    pub id: String,
    pub name: String,
    pub action: WorkflowAction,
    pub join: WorkflowJoin,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub fail_policy: Option<WorkflowFailPolicy>,
    pub max_attempts: u32,
    pub retry_delay_seconds: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub timing: Option<WorkflowActionTiming>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub concurrency_key: Option<String>,
    #[serde(default)]
    pub when: String,
    #[serde(default)]
    pub inputs: std::collections::BTreeMap<String, String>,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
pub struct WorkflowActionTiming {
    pub timeout_seconds: Option<u32>,
    pub retry_backoff: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub poll_interval_seconds: Option<f64>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum WorkflowJoin {
    All,
    Any,
    AnySuccess,
    AllDone,
    FailFast,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum WorkflowFailPolicy {
    Stop,
    Continue,
    Ignore,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum WorkflowCondition {
    Success,
    Failure,
    Always,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct WorkflowEdge {
    pub source: String,
    pub target: String,
    pub condition: WorkflowCondition,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum WorkflowRunState {
    Queued,
    Running,
    Completed,
    Failed,
    Cancelled,
    Interrupted,
    Abandoned,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum WorkflowNodeState {
    Pending,
    Running,
    Succeeded,
    Failed,
    Skipped,
    Cancelled,
    Interrupted,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct WorkflowNodeRun {
    pub node_id: String,
    pub state: WorkflowNodeState,
    pub attempts: u32,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub error_code: Option<String>,
    #[serde(default)]
    pub history: Vec<WorkflowAttempt>,
    #[serde(default)]
    pub output: Option<WorkflowOutput>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct WorkflowOutput {
    #[ts(type = "unknown")]
    pub value: serde_json::Value,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct WorkflowAttempt {
    pub attempt: u32,
    pub state: WorkflowNodeState,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub error_code: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct WorkflowRun {
    pub id: String,
    pub workflow_id: String,
    pub definition: Workflow,
    pub state: WorkflowRunState,
    pub nodes: Vec<WorkflowNodeRun>,
    pub trigger: WorkflowTrigger,
    pub event: Option<WorkflowEvent>,
    #[serde(default)]
    #[ts(optional, type = "unknown")]
    pub webhook_payload: Option<serde_json::Value>,
    pub created_at: String,
    pub finished_at: Option<String>,
    pub resumes: u32,
    #[serde(default)]
    pub reviews: Vec<WorkflowReview>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct WorkflowReview {
    pub node_id: String,
    pub resolution: WorkflowResolution,
    pub reviewed_at: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct WorkflowRunPage {
    pub items: Vec<WorkflowRun>,
    pub page: u32,
    pub total: u32,
    pub pages: u32,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct WorkflowRuntime {
    pub workflow_id: String,
    pub next_run_at: Option<String>,
    pub event_cursor: u32,
    pub last_run_id: Option<String>,
    #[serde(default)]
    pub active_state: Option<WorkflowRunState>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum WorkflowResolution {
    Retry,
    MarkSucceeded,
    Skip,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct WorkflowDecision {
    pub node_id: String,
    pub resolution: WorkflowResolution,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
pub struct PluginManifest {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub sdk_version: u32,
    #[serde(default)]
    pub capabilities: Vec<String>,
    #[serde(default)]
    pub executable: String,
    #[serde(default)]
    pub configuration: Vec<PluginConfigField>,
    #[serde(default)]
    pub events: Vec<PluginEventBinding>,
    /// Session-protocol packages keep one process for many calls and may call back.
    #[serde(default)]
    pub session_protocol: Option<u32>,
    #[serde(default)]
    pub metadata: Option<PluginMetadata>,
    /// Static capabilities advertised to the desktop app center. Dynamic
    /// legacy hooks are still reported by the session descriptor, while this
    /// field lets a package describe its navigation before it is started.
    #[serde(default)]
    pub contributions: PluginContributions,
    /// App-center entries contributed by this package. Paths are package-local
    /// relative routes/assets and are validated before installation.
    #[serde(default)]
    pub menu: Vec<PluginMenuEntry>,
    #[serde(default)]
    pub runtime: Option<PluginRuntime>,
    #[serde(default)]
    pub permissions: Option<PluginPermissions>,
    #[serde(default)]
    pub limits: Option<PluginLimits>,
    /// Upstream plugin display order; lower numbers sort first.
    #[serde(default)]
    pub order: Option<i32>,
    /// Optional plugin configuration namespace.
    #[serde(default)]
    pub plugin_config_prefix: Option<String>,
}

impl PluginManifest {
    /// Whether this installation uses the persistent session protocol. The
    /// presence of `session_protocol` is the switch; there is no alias.
    /// Package generations v2 and v3 are unrelated to this protocol.
    pub fn uses_session(&self) -> bool {
        self.session_protocol.is_some()
    }
    pub fn limits(&self) -> PluginLimits {
        self.limits.unwrap_or_default()
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
pub struct PluginMetadata {
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub author_url: String,
    #[serde(default)]
    pub icon: String,
    #[serde(default)]
    pub labels: Vec<String>,
    #[serde(default)]
    pub homepage: String,
    #[serde(default)]
    pub license: String,
}

/// Static legacy hook declarations from a plugin manifest. A session may
/// expose a narrower set at runtime; these flags are useful for catalogues and
/// install previews that must not start an untrusted process.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct PluginContributions {
    #[serde(default)]
    pub form: bool,
    #[serde(default)]
    pub page: bool,
    #[serde(default)]
    pub commands: bool,
    #[serde(default)]
    pub services: bool,
    #[serde(default)]
    pub routes: bool,
    #[serde(default)]
    pub module: bool,
    #[serde(default)]
    pub actions: bool,
    #[serde(default)]
    pub dashboard: bool,
    #[serde(default)]
    pub dashboard_meta: bool,
    #[serde(default)]
    pub render_mode: bool,
    #[serde(default)]
    pub sidebar_nav: bool,
}

/// One static app-center entry. The route is resolved within the installed
/// plugin and never accepts an absolute URL or filesystem path.
#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
pub struct PluginMenuEntry {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub icon: String,
    /// Relative route or asset path, using `/` as the separator.
    #[serde(alias = "to", alias = "route")]
    pub path: String,
    #[serde(default)]
    pub section: String,
    #[serde(default)]
    pub order: i32,
    /// Optional operation/profile required before this entry is shown.
    #[serde(default)]
    pub permission: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum PluginRuntimeKind {
    Native,
    Python,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct PluginRuntime {
    pub kind: PluginRuntimeKind,
    #[serde(default)]
    pub entry: Option<String>,
    #[serde(default)]
    pub class: Option<String>,
    #[serde(default)]
    pub python: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
pub struct PluginPermissions {
    /// Operation names the plugin may call back into. Empty means the default set.
    #[serde(default)]
    pub operations: Vec<String>,
    #[serde(default)]
    pub network: bool,
    /// Filesystem scope exposed to the plugin. `none` is the declaration
    /// default; existing session plugins continue to receive their private
    /// data directory through the compatibility bridge.
    #[serde(default)]
    pub filesystem: PluginFilesystemPermission,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum PluginFilesystemPermission {
    #[default]
    None,
    DataDir,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct PluginLimits {
    pub call_seconds: u32,
    pub concurrent_calls: u32,
}

impl Default for PluginLimits {
    fn default() -> Self {
        Self {
            call_seconds: 30,
            concurrent_calls: 2,
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct PluginEventBinding {
    pub event: WorkflowEventKind,
    pub method: String,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum PluginDeliveryState {
    Queued,
    Running,
    Succeeded,
    Review,
    Acknowledged,
    Skipped,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct PluginEventAttempt {
    pub installation_revision: String,
    pub configuration_revision: String,
    pub started_at: String,
    pub finished_at: Option<String>,
    pub error_code: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct PluginEventDelivery {
    pub id: String,
    pub revision: String,
    pub plugin_id: String,
    pub plugin_name: String,
    pub method: String,
    pub installation_revision: String,
    pub configuration_revision: String,
    pub event: WorkflowEvent,
    #[ts(type = "unknown")]
    pub data: serde_json::Value,
    pub state: PluginDeliveryState,
    pub attempts: Vec<PluginEventAttempt>,
    pub error_code: Option<String>,
    #[ts(type = "unknown")]
    pub result: Option<serde_json::Value>,
    pub created_at: String,
    pub updated_at: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct PluginEventPage {
    pub items: Vec<PluginEventDelivery>,
    pub page: u32,
    pub pages: u32,
    pub total: u32,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum PluginEventResolution {
    Retry,
    Acknowledge,
    Skip,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
pub struct PluginText {
    pub en: String,
    #[serde(default, rename = "zh-Hans")]
    pub zh_hans: String,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum PluginConfigKind {
    #[default]
    String,
    Secret,
    Boolean,
    Integer,
    Select,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct PluginConfigOption {
    pub value: String,
    pub label: PluginText,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct PluginConfigField {
    pub key: String,
    /// Session plugins may omit labels: their form comes from the plugin itself.
    #[serde(default)]
    pub label: PluginText,
    #[serde(default)]
    pub description: PluginText,
    #[serde(default)]
    pub kind: PluginConfigKind,
    #[serde(default)]
    pub required: bool,
    #[serde(default, rename = "default")]
    #[ts(type = "string | number | boolean | null")]
    pub default_value: Option<serde_json::Value>,
    #[serde(default)]
    #[ts(type = "number | null")]
    pub min: Option<i64>,
    #[serde(default)]
    #[ts(type = "number | null")]
    pub max: Option<i64>,
    #[serde(default)]
    pub options: Vec<PluginConfigOption>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct PluginConfiguration {
    pub plugin_id: String,
    pub installation_revision: String,
    pub revision: String,
    pub fields: Vec<PluginConfigField>,
    #[ts(type = "Record<string, string | number | boolean | null>")]
    pub values: std::collections::BTreeMap<String, serde_json::Value>,
    pub secrets: std::collections::BTreeMap<String, bool>,
    pub invalid_fields: Vec<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct PluginConfigurationUpdate {
    pub plugin_id: String,
    pub installation_revision: String,
    pub revision: String,
    #[ts(type = "Record<string, string | number | boolean | null>")]
    pub values: std::collections::BTreeMap<String, serde_json::Value>,
    /// Missing keys retain a saved secret; null explicitly clears it.
    pub secrets: std::collections::BTreeMap<String, Option<String>>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct PluginInfo {
    pub id: String,
    pub manifest: Option<PluginManifest>,
    pub enabled: bool,
    pub revision: String,
    pub error_code: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct PluginInstallPreview {
    pub token: String,
    pub manifest: PluginManifest,
    pub files: u32,
    pub bytes: f64,
    pub sha256: String,
    pub installed_version: Option<String>,
    pub replacing: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct EngineEvent {
    pub topic: String,
    pub message: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct Dashboard {
    pub subscriptions: u32,
    pub library_items: u32,
    pub active_jobs: u32,
    pub recent_jobs: Vec<Job>,
}
