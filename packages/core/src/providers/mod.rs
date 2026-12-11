//! Provider contracts and adapters. Application services depend on these contracts.
use crate::{models::*, AppError, Result};
use async_trait::async_trait;
use serde_json::Value;

pub mod anilist;
pub mod bangumi;
pub mod cover_art;
pub mod douban;
pub mod douban_music;
pub mod fanart;
mod http;
pub mod imdb;
pub mod listenbrainz;
pub mod media_servers;
pub mod musicbrainz;
pub mod prowlarr;
pub mod qbittorrent;
pub mod rtorrent;
pub(crate) mod theaudiodb;
pub mod tmdb;
mod torrent_settings;
pub mod transmission;
pub mod tvdb;
pub mod xmlrpc;

pub use anilist::AniList;
pub use bangumi::Bangumi;
pub use cover_art::{CoverArtArchive, DEFAULT_COVERART_URL};
pub use douban::Douban;
pub use douban_music::{DoubanMusic, DEFAULT_DOUBAN_MUSIC_URL};
pub use fanart::{Fanart, FanartExtras};
pub(crate) use http::get;
pub use http::{checked, client, endpoint};
pub(crate) use http::{parse_rss_proxy, rss_client};
pub use imdb::Imdb;
pub use listenbrainz::{ListenBrainz, DEFAULT_LISTENBRAINZ_URL};
pub use media_servers::{
    EmbyAccount, EmbyAccountKind, Jellyfin, Kodi, Navidrome, Plex, TrimeMedia, Ugreen, Vyo,
};
pub use musicbrainz::MusicBrainz;
pub use prowlarr::Prowlarr;
pub use qbittorrent::Qbittorrent;
pub use tmdb::Tmdb;
pub use tvdb::Tvdb;

#[async_trait]
pub trait MusicMetadataProvider: Send + Sync {
    async fn search(&self, query: &str, page: u32) -> Result<crate::music::MusicSearchPage>;
    async fn explore(&self, page: u32) -> Result<crate::music::MusicExplorePage>;
    async fn recordings(&self, query: &str, page: u32) -> Result<crate::music::MusicRecordingPage>;
    async fn recording(&self, id: &str) -> Result<crate::music::MusicRecording>;
    async fn recording_releases(
        &self,
        id: &str,
        page: u32,
    ) -> Result<crate::music::MusicRecordingReleasePage>;
    async fn album(&self, id: &str) -> Result<crate::music::MusicAlbumDetails>;
    async fn album_edition(
        &self,
        id: &str,
        release_id: &str,
    ) -> Result<crate::music::MusicAlbumDetails>;
    async fn album_releases(&self, id: &str, page: u32) -> Result<crate::music::MusicReleasePage>;
    async fn artist(&self, id: &str) -> Result<crate::music::MusicArtistDetails>;
    async fn artist_albums(
        &self,
        id: &str,
        page: u32,
        album_type: Option<crate::music::MusicAlbumType>,
    ) -> Result<crate::music::MusicArtistAlbumPage>;
}

#[async_trait]
pub trait MetadataProvider: Send + Sync {
    async fn find_by_imdb(&self, imdb: &str, kind: &str, language: &str) -> Result<Vec<Media>>;
    async fn discover(&self, query: &str, kind: &str, language: &str) -> Result<Vec<Media>>;
    async fn details(&self, id: u32, kind: &str, language: &str) -> Result<Media>;
    async fn rich_details(&self, id: u32, kind: &str, language: &str) -> Result<MediaMetadata>;
    async fn season(&self, id: u32, season: u32, language: &str) -> Result<SeasonMetadata>;
}
#[async_trait]
pub trait CatalogProvider: Send + Sync {
    async fn catalog_options(
        &self,
        kind: &str,
        region: Option<&str>,
        language: &str,
    ) -> Result<CatalogOptions>;
    async fn catalog_keywords(
        &self,
        query: &str,
        page: u32,
        language: &str,
    ) -> Result<CatalogKeywordPage>;
    async fn browse(&self, request: &BrowseRequest, language: &str) -> Result<MediaPage>;
    async fn genres(&self, kind: &str, language: &str) -> Result<Vec<Genre>>;
    async fn person(&self, id: u32, language: &str) -> Result<PersonDetails>;
    async fn search_people(&self, query: &str, page: u32, language: &str) -> Result<PersonPage>;
    async fn search_collections(
        &self,
        query: &str,
        page: u32,
        language: &str,
    ) -> Result<CollectionPage>;
    async fn collection(&self, id: u32, language: &str) -> Result<CollectionDetails>;
}
#[async_trait]
pub trait ArtworkProvider: Send + Sync {
    async fn image(&self, url: &str) -> Result<Vec<u8>>;
}
#[async_trait]
pub trait IndexerProvider: Send + Sync {
    async fn search(&self, query: &str) -> Result<Vec<Release>>;
    async fn search_query(&self, query: &ResourceQuery) -> Result<Vec<Release>>;
}
#[derive(Debug)]
pub struct SiteSearchPage {
    pub releases: Vec<Release>,
    pub has_more: bool,
    /// The response was capped independently of whether another page can be fetched.
    pub truncated: bool,
}
#[async_trait]
pub trait SiteProvider: Send + Sync {
    async fn acknowledge_message(&self, _source_id: &str) -> Result<()> {
        Err(AppError::new(
            "site_messages_unsupported",
            "This adapter does not expose read receipts.",
        ))
    }
    async fn account_statistics(&self) -> Result<crate::sites::statistics::SiteAccount> {
        Err(AppError::new(
            "site_statistics_unsupported",
            "This adapter does not expose account statistics.",
        ))
    }
    async fn rss_feed(&self) -> Result<String> {
        Err(AppError::new(
            "site_rss_unsupported",
            "This site adapter does not generate private RSS feeds.",
        ))
    }
    async fn search_page(&self, query: &str, page: u32) -> Result<SiteSearchPage>;
    async fn search_query_page(&self, query: &ResourceQuery, page: u32) -> Result<SiteSearchPage>;
    async fn torrent(&self, release: &Release) -> Result<Vec<u8>>;
}
#[derive(Clone, Copy)]
pub struct TorrentAdd<'a> {
    pub reference: &'a str,
    pub directory: Option<&'a str>,
    pub labels: &'a [String],
}
impl TorrentAdd<'_> {
    fn validate_labels(self) -> Result<()> {
        validate_download_labels(self.labels)
    }
    fn tags(self) -> String {
        std::iter::once(self.reference)
            .chain(self.labels.iter().map(String::as_str))
            .collect::<Vec<_>>()
            .join(",")
    }
}

pub(crate) fn validate_download_labels(labels: &[String]) -> Result<()> {
    if labels.len() > 32
        || labels.iter().any(|label| {
            let normalized = label.to_ascii_lowercase();
            label.is_empty()
                || label.len() > 128
                || label.trim() != label
                || label.chars().any(char::is_control)
                || label.contains([',', '"', '\\', ';'])
                || normalized == "moviepilot"
                || normalized.starts_with("moviepilot-")
        })
    {
        return Err(AppError::new(
            "download_labels",
            "Choose up to 32 valid torrent labels.",
        ));
    }
    Ok(())
}

#[async_trait]
pub trait DownloadProvider: Send + Sync {
    async fn transfer_statistics(&self) -> Result<DownloaderStatistics> {
        Err(AppError::new(
            "downloader_unsupported",
            "Transfer statistics are unavailable.",
        ))
    }

    /// One journal entry for each external write, including preparatory provider operations.
    fn torrent_operations(
        &self,
        current: &crate::downloads::settings::TorrentSettings,
        patch: &crate::downloads::settings::TorrentSettingsPatch,
    ) -> Result<Vec<crate::downloads::settings::TorrentOperation>> {
        patch.checked_operations(current)
    }
    async fn root_folder(
        &self,
        _current: &crate::downloads::settings::TorrentSettings,
    ) -> Result<crate::downloads::source::TorrentRootFolder> {
        Err(crate::downloads::source::failure("source_root_unsupported"))
    }
    async fn torrent_settings(
        &self,
        _hash: &str,
    ) -> Result<crate::downloads::settings::TorrentSettings> {
        Err(crate::downloads::settings::failure(
            "torrent_settings_unsupported",
        ))
    }
    async fn update_torrent(
        &self,
        _current: &crate::downloads::settings::TorrentSettings,
        _patch: &crate::downloads::settings::TorrentSettingsPatch,
        _operation: crate::downloads::settings::TorrentOperation,
    ) -> Result<()> {
        Err(crate::downloads::settings::failure(
            "torrent_settings_unsupported",
        ))
    }
    /// Remove exactly one torrent. File deletion must be explicitly requested.
    async fn remove(&self, _hash: &str, _delete_files: bool) -> Result<()> {
        Err(AppError::new(
            "download_removal_unsupported",
            "This downloader does not support torrent removal.",
        ))
    }
    async fn downloads(&self) -> Result<Vec<Download>>;
    /// Includes torrents outside the application category/label for absence checks.
    async fn snapshot(&self) -> Result<Vec<Download>> {
        self.downloads().await
    }
    async fn submit(&self, release: &Release) -> Result<()>;
    async fn submit_with_reference(
        &self,
        release: &Release,
        reference: &str,
        directory: Option<&str>,
    ) -> Result<()> {
        self.submit_link_with(
            release,
            TorrentAdd {
                reference,
                directory,
                labels: &[],
            },
        )
        .await
    }
    async fn submit_link_with(&self, release: &Release, options: TorrentAdd<'_>) -> Result<()> {
        if options.directory.is_some() || !options.labels.is_empty() {
            return Err(AppError::new(
                "downloader_directory",
                "This downloader cannot set a download directory.",
            ));
        }
        self.submit(release).await
    }
    async fn submit_torrent(
        &self,
        release: &Release,
        metainfo: &[u8],
        reference: &str,
        directory: Option<&str>,
    ) -> Result<()> {
        self.submit_torrent_with(
            release,
            metainfo,
            TorrentAdd {
                reference,
                directory,
                labels: &[],
            },
        )
        .await
    }
    async fn submit_torrent_with(
        &self,
        _release: &Release,
        _metainfo: &[u8],
        _options: TorrentAdd<'_>,
    ) -> Result<()> {
        Err(AppError::new(
            "downloader_payload",
            "This downloader does not accept torrent files.",
        ))
    }
    /// Add a magnet or URL paused and return the infohash to select files.
    async fn add_paused_link(
        &self,
        release: &Release,
        reference: &str,
        directory: Option<&str>,
    ) -> Result<String> {
        self.add_paused_link_with(
            release,
            TorrentAdd {
                reference,
                directory,
                labels: &[],
            },
        )
        .await
    }
    async fn add_paused_link_with(
        &self,
        _release: &Release,
        _options: TorrentAdd<'_>,
    ) -> Result<String> {
        Err(AppError::new(
            "download_file_selection",
            "This downloader cannot choose episode files inside a torrent.",
        ))
    }
    /// File index and path after a paused add. Empty means metadata is not ready.
    async fn link_files(&self, _hash: &str) -> Result<Vec<(u32, String)>> {
        Err(AppError::new(
            "download_file_selection",
            "This downloader cannot choose episode files inside a torrent.",
        ))
    }
    /// Current file names, sizes and priorities. Priority zero is not downloaded.
    async fn content_files(
        &self,
        _hash: &str,
    ) -> Result<Vec<crate::downloads::files::TorrentContentFile>> {
        Err(AppError::new(
            "torrent_files_unsupported",
            "This downloader cannot list or change files inside a torrent.",
        ))
    }
    /// Disable and enable file indexes without starting the torrent.
    async fn assign_link_files(
        &self,
        _hash: &str,
        _wanted: &[u32],
        _unwanted: &[u32],
    ) -> Result<()> {
        Err(AppError::new(
            "download_file_selection",
            "This downloader cannot choose episode files inside a torrent.",
        ))
    }
    /// Add a torrent paused, disable files outside the plan, then start it.
    async fn submit_episode_files(
        &self,
        release: &Release,
        metainfo: &[u8],
        reference: &str,
        directory: Option<&str>,
        plan: &crate::downloads::selection::EpisodeFilePlan,
    ) -> Result<()> {
        self.submit_episode_files_with(
            release,
            metainfo,
            TorrentAdd {
                reference,
                directory,
                labels: &[],
            },
            plan,
        )
        .await
    }
    async fn submit_episode_files_with(
        &self,
        _release: &Release,
        _metainfo: &[u8],
        _options: TorrentAdd<'_>,
        _plan: &crate::downloads::selection::EpisodeFilePlan,
    ) -> Result<()> {
        Err(AppError::new(
            "download_file_selection",
            "This downloader cannot choose episode files inside a torrent.",
        ))
    }
    async fn control(&self, hash: &str, action: &str) -> Result<()>;
    async fn queue_control(&self, _hash: &str, _action: &str) -> Result<()> {
        Err(AppError::new(
            "download_queue_unsupported",
            "This downloader does not expose queue priority controls.",
        ))
    }
}
#[async_trait]
pub trait MediaServerProvider: Send + Sync {
    async fn media_counts(&self, _libraries: &[String]) -> Result<ServerMediaCounts> {
        Err(media_servers::playback::unsupported())
    }
    async fn continue_watching(&self, _libraries: &[String]) -> Result<Vec<ServerPlaybackItem>> {
        Err(media_servers::playback::unsupported())
    }
    async fn dashboard_for_user(
        &self,
        _libraries: &[String],
        _username: &str,
        _latest: bool,
    ) -> Result<Vec<ServerPlaybackItem>> {
        Err(media_servers::playback::unsupported())
    }
    async fn recently_added(
        &self,
        _libraries: &[String],
        _limit: u32,
    ) -> Result<Vec<ServerPlaybackItem>> {
        Err(media_servers::playback::unsupported())
    }
    async fn artwork(&self, _item_id: &str) -> Result<Option<Vec<u8>>> {
        Ok(None)
    }
    async fn test(&self) -> Result<()>;
    async fn libraries(&self) -> Result<Vec<ServerLibrary>>;
    async fn page(
        &self,
        library: &ServerLibrary,
        offset: u32,
        episodes: bool,
    ) -> Result<media_servers::ProviderPage>;
    async fn refresh(&self) -> Result<()>;
    async fn libraries_for_refresh(&self) -> Result<Vec<ServerLibrary>> {
        self.libraries().await
    }
    async fn refresh_library(&self, _library_id: &str) -> Result<()> {
        Err(AppError::new(
            "server_refresh_unsupported",
            "This media server does not support refreshing one library remotely.",
        ))
    }
    async fn refresh_library_directory(&self, library_id: &str, _directory: &str) -> Result<()> {
        self.refresh_library(library_id).await
    }
    async fn items_for_refresh(
        &self,
        _library: Option<&ServerLibrary>,
        _media: &Media,
    ) -> Result<Vec<ServerMedia>> {
        Ok(Vec::new())
    }
    /// Return a credential-free web link for an item in the provider UI.
    async fn play_url(&self, _item_id: &str) -> Result<String> {
        Err(AppError::new(
            "server_playback_unsupported",
            "This media server does not expose an item playback link.",
        ))
    }
}
#[async_trait]
pub trait NotificationProvider: Send + Sync {
    async fn send(&self, notification: &Notification, language: &str) -> Result<()>;
}

fn string(v: &Value, key: &str) -> String {
    v[key].as_str().unwrap_or_default().to_string()
}
