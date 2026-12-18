use crate::{
    automation,
    db::{Database, VideoOrganizationRecord},
    media_server::refresh::RefreshFiles,
    models::*,
    organize, plugins,
    providers::*,
    vault::{ProfileVault, Vault},
    AppError, Result,
};
use futures_util::{stream, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
};
use tokio::sync::{broadcast, Semaphore};

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct SavedPlan {
    #[serde(default)]
    pub(crate) organization_epoch: Option<String>,
    #[serde(default)]
    pub(crate) torrent_manifest: Option<TorrentPlanManifest>,
    #[serde(default)]
    pub(crate) recognition_rules: Option<RecognitionSnapshot>,
    pub(crate) plan: OrganizationPlan,
    pub(crate) media: Media,
    pub(crate) library_root: String,
    pub(crate) source_signatures: HashMap<String, String>,
    #[serde(default)]
    pub(crate) reused_files: HashMap<String, crate::db::OrganizedDownloadFile>,
    #[serde(default)]
    pub(crate) download_task_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) completed_download_task_id: Option<String>,
    #[serde(default)]
    pub(crate) intake: Option<crate::intake::PlanGuard>,
    #[serde(default)]
    pub(crate) recognition_overrides: HashMap<String, ReleaseRecognition>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub(crate) tv_sidecars: HashMap<String, crate::library::nfo::TvHints>,
    #[serde(default)]
    pub(crate) movie_identities: HashMap<String, MovieIdentity>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) identified_tv: Option<(u32, Option<u32>)>,
    #[serde(default)]
    pub(crate) location: Option<LibraryLocation>,
}
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct MovieIdentity {
    pub media: Media,
    pub classification: Option<ClassificationSnapshot>,
}

impl SavedPlan {
    pub(crate) fn movie_identity(&self, entry: &OrganizationEntry) -> Option<&MovieIdentity> {
        self.movie_identities
            .get(entry.video_source.as_deref().unwrap_or(&entry.source))
    }

    pub(crate) fn entry_media(&self, entry: &OrganizationEntry) -> &Media {
        self.movie_identity(entry)
            .map_or(&self.media, |identity| &identity.media)
    }
}
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct TorrentPlanManifest {
    downloader_id: String,
    connection_key: String,
    hash: String,
    revision: String,
}
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct SiteReference {
    pub id: String,
    pub revision: String,
}
#[derive(Clone)]
pub(crate) struct CachedRelease {
    pub release: Release,
    pub origin: Option<SiteReference>,
}

const MAX_RELEASE_HANDLES: usize = 10_000;

#[derive(Default)]
pub(crate) struct ReleaseHandles {
    entries: HashMap<String, CachedRelease>,
    order: VecDeque<String>,
}

impl ReleaseHandles {
    pub(crate) fn get(&self, key: &str) -> Option<&CachedRelease> {
        self.entries.get(key)
    }

    pub(crate) fn insert(&mut self, key: String, release: CachedRelease) {
        if self.entries.insert(key.clone(), release).is_none() {
            self.order.push_back(key);
            if self.order.len() > MAX_RELEASE_HANDLES {
                if let Some(oldest) = self.order.pop_front() {
                    self.entries.remove(&oldest);
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "../tests/unit/release_handles.rs"]
mod release_handles;

pub struct Engine {
    pub db: Arc<Database>,
    pub root: PathBuf,
    // Runtime hosts install a lease before accepting commands. Detached jobs
    // retain ownership for as long as they retain this engine.
    pub(crate) runtime_lease: Mutex<Option<crate::control::RuntimeLease>>,
    pub(crate) vault: Arc<dyn Vault>,
    pub(crate) http: reqwest::Client,
    events: broadcast::Sender<EngineEvent>,
    pub(crate) cache_policy: Arc<crate::cache::CachePolicy>,
    pub(crate) metadata_cache: Arc<crate::cache::MetadataCache>,
    pub(crate) tmdb_recognition_cache:
        crate::cache::MemoryCache<String, crate::recognize::TmdbRecognitionEntry>,
    pub(crate) music_cover_cache: crate::cache::MemoryCache<(String, String), Arc<Vec<u8>>>,
    pub(crate) api_search_history: crate::cache::MemoryCache<(), Arc<serde_json::Value>>,
    pub(crate) torrent_cache: crate::sites::cache::TorrentCache,
    pub(crate) music_recognition_cache: crate::music::recognition::MusicRecognitionCache,
    pub(crate) releases: Mutex<ReleaseHandles>,
    pub(crate) cancellations: Mutex<HashMap<String, Arc<AtomicBool>>>,
    pub(crate) subscription_searches: Mutex<HashMap<String, (String, Arc<AtomicBool>)>>,
    pub(crate) subscription_search_resume: Mutex<Vec<crate::subscriptions::ArmedSearchBatch>>,
    pub(crate) music_subscription_searches: Mutex<HashMap<String, (String, Arc<AtomicBool>)>>,
    pub(crate) music_recording_subscription_searches:
        Mutex<HashMap<String, (String, Arc<AtomicBool>)>>,
    pub(crate) workflow_gate: Mutex<()>,
    pub(crate) workflow_execution_gate: Semaphore,
    pub(crate) automation_gate: Arc<Semaphore>,
    pub(crate) download_gate: Semaphore,
    pub(crate) downloader_config_gate: Mutex<()>,
    pub(crate) backup_gate: Arc<Semaphore>,
    pub(crate) torrent_settings_reviews: Mutex<crate::downloads::settings::Reviews>,
    pub(crate) download_removal_reviews: Mutex<crate::downloads::removal::Reviews>,
    pub(crate) organization_gate: Arc<Semaphore>,
    pub(crate) intake_config_gate: Mutex<()>,
    pub(crate) intake_scan_gate: Arc<Semaphore>,
    pub(crate) intake_manual_gate: Arc<Semaphore>,
    pub(crate) intake_monitor_gate: Arc<Semaphore>,
    pub(crate) intake_execution_gate: Arc<Semaphore>,
    pub(crate) storage_config_gate: Mutex<()>,
    pub(crate) alipan_runtime: tokio::sync::Mutex<crate::storage_browser::AliPanRuntime>,
    pub(crate) u115_authorizations:
        tokio::sync::Mutex<HashMap<String, crate::storage_browser::U115Pending>>,
    pub(crate) music_scan_gate: Arc<Semaphore>,
    pub(crate) server_sync_gate: Arc<Semaphore>,
    pub(crate) server_config_gate: Mutex<()>,
    pub(crate) postprocess_gate: Arc<Semaphore>,
    pub(crate) music_processing_config_gate: Mutex<()>,
    pub(crate) site_config_gate: Mutex<()>,
    pub(crate) webhook_config_gate: Mutex<()>,
    pub(crate) callback_config_gate: tokio::sync::RwLock<()>,
    pub(crate) callback_runtime: Mutex<crate::callbacks::listener::Runtime>,
    pub(crate) callback_processing_gate: Semaphore,
    pub(crate) site_search_gate: Arc<Semaphore>,
    pub(crate) site_statistics_gate: Arc<Semaphore>,
    pub(crate) cookiecloud_gate: Arc<Semaphore>,
    pub(crate) cookiecloud_config_gate: Mutex<()>,
    pub(crate) cookiecloud_reviews: Mutex<crate::sites::cookiecloud::Reviews>,
    pub(crate) rss_config_gate: Mutex<()>,
    pub(crate) site_rss_reviews: Mutex<crate::sites::rss::Reviews>,
    pub(crate) notification_config_gate: Mutex<()>,
    pub(crate) notification_gate: Semaphore,
    pub(crate) notification_wakeup: tokio::sync::Notify,
    pub(crate) messaging_config_gate: Mutex<()>,
    pub(crate) messaging_gate: Semaphore,
    pub(crate) messaging_wakeup: tokio::sync::Notify,
    pub(crate) plugin_gate: Arc<tokio::sync::RwLock<()>>,
    pub(crate) plugin_execution_gate: Semaphore,
    pub(crate) plugin_event_gate: Semaphore,
    pub(crate) plugin_initialization_gate: Semaphore,
    /// Live protocol-v2 sessions, keyed by installation ID.
    pub(crate) plugin_sessions: tokio::sync::Mutex<HashMap<String, Arc<plugins::Session>>>,
    /// Session-backed legacy plugins are initialized once per live session.
    ///
    /// `init_plugin` is a lifecycle hook rather than a user action. Keeping
    /// this state beside the session map lets daemon workers initialize a
    /// plugin before polling its services or delivering an event, while still
    /// allowing an explicit `plugin.init` call from the UI/CLI to retain its
    /// normal semantics.
    pub(crate) plugin_initialized: tokio::sync::Mutex<std::collections::HashSet<String>>,
    pub(crate) desktop_notifications: crate::notifications::desktop::DesktopNotifications,
    pub(crate) notification_tokens: crate::notifications::TokenCache,
    pub(crate) service_tool_gate: Semaphore,
    pub(crate) model_config_gate: Mutex<()>,
    pub(crate) mcp_client_config_gate: Mutex<()>,
    pub(crate) mcp_client_gate: Semaphore,
    pub(crate) agent_gate: Mutex<HashMap<String, tokio::sync::watch::Sender<bool>>>,
    pub(crate) agent_execution_gate: Arc<Semaphore>,
    pub(crate) mcp_config_gate: tokio::sync::RwLock<()>,
    pub(crate) mcp_request_gate: Semaphore,
    pub(crate) mcp_cancellations: Mutex<HashMap<String, Vec<Arc<tokio::sync::Notify>>>>,
    pub(crate) mcp_runtime: Mutex<crate::mcp::Runtime>,
}
pub(crate) fn organized_video_paths(plan: &OrganizationPlan) -> Vec<String> {
    plan.entries
        .iter()
        .filter(|entry| entry.kind == OrganizationFileKind::Video)
        .map(|entry| entry.destination.clone())
        .collect()
}

pub(crate) fn now() -> String {
    chrono::Utc::now().to_rfc3339()
}
pub(crate) fn id() -> String {
    uuid::Uuid::new_v4().to_string()
}
pub(crate) fn source_signature(path: &Path) -> Result<String> {
    let metadata = std::fs::metadata(path)?;
    let modified = metadata
        .modified()?
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| {
            AppError::new(
                "filesystem",
                "Source file has an unsupported modification timestamp.",
            )
        })?;
    Ok(format!(
        "{}:{}:{}",
        std::fs::canonicalize(path)?.to_string_lossy(),
        metadata.len(),
        modified.as_nanos()
    ))
}
pub(crate) fn lock<T>(value: &Mutex<T>) -> Result<std::sync::MutexGuard<'_, T>> {
    value
        .lock()
        .map_err(|_| AppError::new("internal", "Application state lock unavailable."))
}

/// Resolved inputs for one call into a plugin session.
pub(crate) struct PluginSessionCall<'a> {
    pub root: &'a std::path::Path,
    pub plugin: &'a crate::models::PluginManifest,
    pub method: &'a str,
    pub params: serde_json::Value,
    pub data: &'a std::path::Path,
    pub context: serde_json::Value,
}

impl Engine {
    pub fn open(root: &Path) -> Result<Arc<Self>> {
        let vault = ProfileVault::new(root);
        vault.verify_on_open()?;
        Self::with_vault(root, Arc::new(vault))
    }

    pub fn open_managed(root: &Path) -> Result<Arc<Self>> {
        let vault = ProfileVault::new(root);
        vault.ensure_initialized()?;
        Self::with_vault(root, Arc::new(vault))
    }

    pub fn with_vault(root: &Path, vault: Arc<dyn Vault>) -> Result<Arc<Self>> {
        std::fs::create_dir_all(root)?;
        std::fs::create_dir_all(root.join("plugins"))?;
        let db = Arc::new(Database::open(&root.join("moviepilot.db"))?);
        db.recover()?;
        let cache_policy = Arc::new(crate::cache::CachePolicy::new(
            db.get::<Settings>("settings", "main")?
                .is_none_or(|settings| settings.memory_cache),
        ));
        let (events, _) = broadcast::channel(128);
        let engine = Arc::new(Self {
            db,
            root: root.into(),
            runtime_lease: Mutex::new(None),
            vault,
            http: client()?,
            events,
            metadata_cache: Arc::new(crate::cache::MetadataCache::new(cache_policy.clone())),
            torrent_cache: crate::sites::cache::TorrentCache::new(cache_policy.clone()),
            tmdb_recognition_cache: crate::cache::MemoryCache::new(
                cache_policy.clone(),
                512,
                std::time::Duration::from_secs(300),
            ),
            music_cover_cache: crate::cache::MemoryCache::new(
                cache_policy.clone(),
                64,
                std::time::Duration::from_secs(300),
            ),
            api_search_history: crate::cache::MemoryCache::new(
                cache_policy.clone(),
                1,
                std::time::Duration::from_secs(3600),
            ),
            music_recognition_cache: crate::music::recognition::MusicRecognitionCache::new(
                cache_policy.clone(),
            ),
            notification_tokens: crate::notifications::TokenCache::new(cache_policy.clone()),
            cache_policy,
            releases: Mutex::new(ReleaseHandles::default()),
            cancellations: Mutex::new(HashMap::new()),
            subscription_searches: Mutex::new(HashMap::new()),
            subscription_search_resume: Mutex::new(Vec::new()),
            music_subscription_searches: Mutex::new(HashMap::new()),
            music_recording_subscription_searches: Mutex::new(HashMap::new()),
            workflow_gate: Mutex::new(()),
            workflow_execution_gate: Semaphore::new(4),
            automation_gate: Arc::new(Semaphore::new(1)),
            download_gate: Semaphore::new(1),
            downloader_config_gate: Mutex::new(()),
            backup_gate: Arc::new(Semaphore::new(1)),
            download_removal_reviews: Default::default(),
            torrent_settings_reviews: Default::default(),
            organization_gate: Arc::new(Semaphore::new(1)),
            intake_config_gate: Mutex::new(()),
            intake_scan_gate: Arc::new(Semaphore::new(1)),
            intake_manual_gate: Arc::new(Semaphore::new(4)),
            intake_monitor_gate: Arc::new(Semaphore::new(1)),
            intake_execution_gate: Arc::new(Semaphore::new(1)),
            storage_config_gate: Mutex::new(()),
            alipan_runtime: tokio::sync::Mutex::default(),
            u115_authorizations: tokio::sync::Mutex::default(),
            music_scan_gate: Arc::new(Semaphore::new(1)),
            server_sync_gate: Arc::new(Semaphore::new(1)),
            server_config_gate: Mutex::new(()),
            postprocess_gate: Arc::new(Semaphore::new(1)),
            music_processing_config_gate: Mutex::new(()),
            site_config_gate: Mutex::new(()),
            webhook_config_gate: Mutex::new(()),
            callback_config_gate: tokio::sync::RwLock::new(()),
            callback_runtime: Mutex::new(Default::default()),
            callback_processing_gate: Semaphore::new(1),
            site_search_gate: Arc::new(Semaphore::new(4)),
            site_statistics_gate: Arc::new(Semaphore::new(1)),
            cookiecloud_gate: Arc::new(Semaphore::new(1)),
            cookiecloud_config_gate: Mutex::new(()),
            cookiecloud_reviews: Default::default(),
            rss_config_gate: Mutex::new(()),
            site_rss_reviews: Default::default(),
            notification_config_gate: Mutex::new(()),
            notification_gate: Semaphore::new(1),
            notification_wakeup: tokio::sync::Notify::new(),
            messaging_config_gate: Mutex::new(()),
            messaging_gate: Semaphore::new(1),
            messaging_wakeup: tokio::sync::Notify::new(),
            plugin_gate: Arc::new(tokio::sync::RwLock::new(())),
            plugin_execution_gate: Semaphore::new(4),
            plugin_event_gate: Semaphore::new(1),
            plugin_initialization_gate: Semaphore::new(1),
            plugin_sessions: tokio::sync::Mutex::new(HashMap::new()),
            plugin_initialized: tokio::sync::Mutex::new(std::collections::HashSet::new()),
            desktop_notifications: Default::default(),
            service_tool_gate: Semaphore::new(4),
            model_config_gate: Mutex::new(()),
            mcp_client_config_gate: Mutex::new(()),
            mcp_client_gate: Semaphore::new(4),
            agent_gate: Mutex::new(HashMap::new()),
            agent_execution_gate: Arc::new(Semaphore::new(2)),
            mcp_config_gate: tokio::sync::RwLock::new(()),
            mcp_request_gate: Semaphore::new(8),
            mcp_cancellations: Mutex::new(HashMap::new()),
            mcp_runtime: Mutex::new(Default::default()),
        });
        engine.import_legacy_acquisitions()?;
        engine.import_download_tasks()?;
        engine.cleanup_downloader_credentials()?;
        engine.cleanup_server_credentials()?;
        engine.cleanup_storage_credentials()?;
        engine.recover_download_removals()?;
        engine.recover_torrent_settings()?;
        engine.import_workflows()?;
        engine.recover_workflow_download_outputs()?;
        engine.recover_plugin_packages()?;
        engine.initialize_plugin_events()?;
        engine.recover_cookiecloud_credentials()?;
        engine.recover_rss_credentials()?;
        engine.recover_service_tool_calls()?;
        engine.recover_agent_sessions()?;
        engine.recover_music_subscriptions()?;
        engine.recover_music_recording_subscriptions()?;
        engine.recover_music_processing()?;
        engine.recover_intake()?;
        engine.recover_telegram()?;
        engine.cleanup_interrupted_storage_exports()?;
        engine.arm_subscription_search_resume()?;
        Ok(engine)
    }
    pub fn events(&self) -> broadcast::Receiver<EngineEvent> {
        self.events.subscribe()
    }
    pub fn emit(&self, topic: &str, message: &str) {
        let _ = self.events.send(EngineEvent {
            topic: topic.into(),
            message: message.into(),
        });
    }
    pub fn settings(&self) -> Result<Settings> {
        Ok(self
            .db
            .get("settings", "main")?
            .unwrap_or_else(Settings::initial))
    }
    pub fn save_settings(&self, mut value: Settings) -> Result<()> {
        value.http_proxy_url = value
            .http_proxy_url
            .take()
            .map(|url| url.trim().to_owned())
            .filter(|url| !url.is_empty());
        if let Some(proxy) = &value.http_proxy_url {
            crate::providers::parse_rss_proxy(proxy)?;
        }
        value.http_proxy_username = value
            .http_proxy_username
            .take()
            .filter(|name| !name.is_empty());
        if value.http_proxy_username.as_ref().is_some_and(|name| {
            value.http_proxy_url.is_none()
                || name.len() > 256
                || name.contains(':')
                || name.chars().any(char::is_control)
        }) {
            return Err(AppError::new(
                "configuration",
                "Enter a valid proxy URL and username.",
            ));
        }
        let _intake = lock(&self.intake_config_gate)?;
        crate::recognize::words::Words::with_release_groups(
            &value.recognition_words,
            &value.custom_release_groups,
        )?;
        crate::downloads::directory::validate(value.download_directory.as_deref())?;
        crate::media_server::refresh::validate_scan_paths(
            value.media_server_scan_paths.as_deref().unwrap_or_default(),
        )?;
        let _gate = lock(&self.server_config_gate)?;
        if !(1..=8760).contains(&value.subscription_search_interval_hours) {
            return Err(AppError::new(
                "subscription_interval",
                "The system subscription search interval must be between 1 and 8760 hours.",
            ));
        }
        if value.language == "zh" {
            value.language = "zh-Hans".into();
        }
        // Documents written before the theme color existed clamp to the default.
        if value.hue > 360 {
            value.hue = crate::models::DEFAULT_HUE;
        }
        for base in [
            &value.tmdb_url,
            &value.bangumi_url,
            &value.anilist_url,
            &value.douban_url,
            &value.tvdb_url,
            &value.imdb_suggestion_url,
            &value.imdb_graphql_url,
            &value.musicbrainz_url,
            &value.coverart_url,
            &value.lrclib_url,
            &value.amll_url,
            &value.theaudiodb_url,
            &value.prowlarr_url,
            &value.qbittorrent_url,
            &value.transmission_url,
            &value.media_server_url,
        ] {
            if !base.is_empty() {
                endpoint(base, "")?;
            }
        }
        if !value.rtorrent_url.is_empty() {
            crate::providers::rtorrent::rpc_endpoint(&value.rtorrent_url)?;
        }
        if !["en", "zh-Hans"].contains(&value.language.as_str())
            || !["system", "light", "dark"].contains(&value.theme.as_str())
            || ![
                "jellyfin",
                "emby",
                "plex",
                "kodi",
                "navidrome",
                "vyo",
                "trimemedia",
                "zspace",
                "ugreen",
                "ugreen_internal",
            ]
            .contains(&value.media_server_kind.as_str())
        {
            return Err(AppError::new(
                "validation",
                "Unsupported language, theme or media server.",
            ));
        }
        value.subtitle_default_language = value.subtitle_default_language.trim().to_owned();
        if value.subtitle_default_language.len() > 16
            || value
                .subtitle_default_language
                .chars()
                .any(|c| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
        {
            return Err(AppError::new(
                "validation",
                "Subtitle default language must be a short language code such as en or zh-Hans.",
            ));
        }
        value.fanart_lang = value
            .fanart_lang
            .split(',')
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .take(8)
            .collect::<Vec<_>>()
            .join(",");
        if value.fanart_lang.len() > 64
            || value
                .fanart_lang
                .chars()
                .any(|c| !(c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == ','))
        {
            return Err(AppError::new(
                "validation",
                "Fanart languages must be a short comma-separated list such as zh,en.",
            ));
        }
        if value.fanart_enable || !value.fanart_url.trim().is_empty() {
            crate::providers::endpoint(&value.fanart_url, "/")?;
        }
        if !value.library_path.is_empty() && !Path::new(&value.library_path).is_absolute() {
            return Err(AppError::new(
                "validation",
                "Library path must be absolute.",
            ));
        }
        for mapping in &value.path_mappings {
            if mapping.remote.is_empty() || !Path::new(&mapping.local).is_absolute() {
                return Err(AppError::new(
                    "path_mapping",
                    "Mappings need a remote prefix and an absolute local directory.",
                ));
            }
        }
        value.music_catalog_sources =
            crate::music::normalize_music_catalog_sources(&value.music_catalog_sources);
        crate::music::validate_release_preferences(&value)?;
        crate::naming::validate(&value.naming)?;
        crate::postprocess::validate_policy(&value.postprocessing)?;
        self.db.put("settings", "main", &value)?;
        self.invalidate_memory_cache(value.memory_cache);
        if !value.postprocessing.enabled {
            for record in self.db.list::<PostprocessTask>("postprocess")? {
                if record.state == PostprocessState::Running {
                    if let Some(flag) = record
                        .job_id
                        .as_ref()
                        .and_then(|id| lock(&self.cancellations).ok()?.get(id).cloned())
                    {
                        flag.store(true, Ordering::Relaxed);
                    }
                }
            }
        }
        self.emit("settings", "Settings saved");
        Ok(())
    }
    pub fn set_secret(&self, key: &str, value: &str) -> Result<()> {
        let _gate = lock(&self.server_config_gate)?;
        if key == "http_proxy_password" && !value.is_empty() {
            let settings = self.settings()?;
            let (Some(url), Some(username)) =
                (settings.http_proxy_url, settings.http_proxy_username)
            else {
                return Err(AppError::new(
                    "configuration",
                    "Save the proxy URL and username before entering a password.",
                ));
            };
            self.vault
                .set(key, &serde_json::to_string(&(url, username, value))?)?;
        } else {
            self.vault.set(key, value)?;
        }
        self.invalidate_memory_cache(self.settings()?.memory_cache);
        self.emit("settings", "Credentials updated");
        Ok(())
    }

    pub(crate) fn http_proxy_password(&self, url: &str, username: &str) -> Result<String> {
        let stored = self.vault.get("http_proxy_password")?;
        let (saved_url, saved_username, password) =
            serde_json::from_str::<(String, String, String)>(&stored).map_err(|_| {
                AppError::new("credentials", "Save the password for the current proxy.")
            })?;
        if saved_url != url || saved_username != username || password.is_empty() {
            return Err(AppError::new(
                "credentials",
                "Save the password for the current proxy.",
            ));
        }
        Ok(password)
    }
    /// Apply the runtime effects of settings written by an atomic profile import.
    pub(crate) fn apply_imported_settings(&self, value: &Settings) -> Result<()> {
        self.invalidate_memory_cache(value.memory_cache);
        if !value.postprocessing.enabled {
            for record in self.db.list::<PostprocessTask>("postprocess")? {
                if record.state == PostprocessState::Running {
                    if let Some(flag) = record
                        .job_id
                        .as_ref()
                        .and_then(|id| lock(&self.cancellations).ok()?.get(id).cloned())
                    {
                        flag.store(true, Ordering::Relaxed);
                    }
                }
            }
        }
        self.emit("settings", "Profile settings imported");
        self.emit("refresh", "Profile settings imported");
        Ok(())
    }
    fn invalidate_memory_cache(&self, enabled: bool) {
        self.cache_policy.configure(enabled);
        self.clear_memory_cache();
    }
    pub(crate) fn clear_memory_cache(&self) {
        self.metadata_cache.clear();
        self.tmdb_recognition_cache.clear();
        self.music_cover_cache.clear();
        self.api_search_history.clear();
        self.torrent_cache.entries.clear();
        self.music_recognition_cache.clear_memory();
        self.notification_tokens.clear();
    }
    pub fn secret_status(&self) -> HashMap<String, bool> {
        crate::vault::SECRET_KEYS
            .iter()
            .map(|key| {
                let saved = if *key == "http_proxy_password" {
                    self.settings().ok().is_some_and(|settings| {
                        settings
                            .http_proxy_url
                            .zip(settings.http_proxy_username)
                            .is_some_and(|(url, username)| {
                                self.http_proxy_password(&url, &username).is_ok()
                            })
                    })
                } else {
                    self.vault.get(key).is_ok()
                };
                (key.to_string(), saved)
            })
            .collect()
    }
    pub async fn find_tmdb_identity(&self, media: &Media) -> Result<Vec<Media>> {
        if !matches!(media.kind.as_str(), "movie" | "tv") {
            return Err(AppError::new("validation", "Select a movie or TV title."));
        }
        let language = self.settings()?.language;
        let tvdb = media.provider == MetadataProviderKind::Tvdb && media.id != 0;
        let by_title = media.id != 0
            && matches!(
                media.provider,
                MetadataProviderKind::Douban
                    | MetadataProviderKind::Bangumi
                    | MetadataProviderKind::AniList
            );
        let imdb = media
            .imdb_id
            .as_deref()
            .filter(|id| crate::search::valid_imdb_id(id));
        if let Some(imdb) = imdb {
            let results = self
                .tmdb()?
                .find_by_imdb(imdb, &media.kind, &language)
                .await?;
            if !(by_title || tvdb) || !results.is_empty() {
                return Ok(results);
            }
        }
        if tvdb {
            let tmdb = self.tmdb()?;
            let matches = tmdb
                .find_external(&media.id.to_string(), "tvdb_id", &media.kind, &language)
                .await?;
            if !matches.is_empty() {
                return Ok(matches);
            }
            let source = self
                .tvdb()?
                .details(media.id, &media.kind, &language)
                .await?;
            if let Some(id) = source.imdb_id.as_deref().filter(|id| Some(*id) != imdb) {
                let matches = tmdb.find_by_imdb(id, &media.kind, &language).await?;
                if !matches.is_empty() {
                    return Ok(matches);
                }
            }
            return Self::find_tmdb_title_matches(&tmdb, &source, imdb, &language).await;
        }
        if !by_title {
            return Ok(vec![]);
        }
        let (provider, _) = self.metadata_provider_snapshot(Some(media.provider))?;
        let source = provider.details(media.id, &media.kind, &language).await?;
        let tmdb = self.tmdb()?;
        if let Some(id) = source
            .imdb_id
            .as_deref()
            .filter(|id| Some(*id) != imdb && crate::search::valid_imdb_id(id))
        {
            let results = tmdb.find_by_imdb(id, &source.kind, &language).await?;
            if !results.is_empty() {
                return Ok(results);
            }
        }
        Self::find_tmdb_title_matches(&tmdb, &source, imdb, &language).await
    }

    async fn find_tmdb_title_matches(
        tmdb: &Tmdb,
        source: &Media,
        requested_imdb: Option<&str>,
        language: &str,
    ) -> Result<Vec<Media>> {
        let expected_imdb = source
            .imdb_id
            .as_deref()
            .filter(|id| crate::search::valid_imdb_id(id))
            .or(requested_imdb);
        let season = (source.kind == "tv")
            .then(|| crate::recognize::recognize(&source.title).season)
            .flatten();
        let mut names = Vec::new();
        'titles: for value in [&source.original_title, &source.title]
            .into_iter()
            .chain(&source.aliases)
        {
            let parsed = crate::recognize::recognize(value);
            let title =
                if source.kind == "tv" && parsed.season.is_some() && !parsed.title.is_empty() {
                    parsed.title
                } else {
                    value.trim().to_owned()
                };
            let mut parts = vec![title.as_str()];
            if source.provider == MetadataProviderKind::Douban {
                parts.extend(crate::recognize::release_title_parts(&title));
            }
            for part in parts {
                let normalized = crate::recognize::normalized_title(part);
                if !normalized.is_empty() && !names.iter().any(|(_, name)| *name == normalized) {
                    names.push((part.to_owned(), normalized));
                    if names.len() == 3 {
                        break 'titles;
                    }
                }
            }
        }
        let mut seen = HashSet::new();
        let mut matches = Vec::new();
        let mut nearby = Vec::new();
        let movie_year = (source.kind == "movie")
            .then(|| source.year.parse::<u32>().ok())
            .flatten();
        let same_title = |candidate: &Media| {
            [&candidate.title, &candidate.original_title]
                .into_iter()
                .chain(&candidate.aliases)
                .map(|title| crate::recognize::normalized_title(title))
                .any(|title| names.iter().any(|(_, name)| *name == title))
        };
        let movie_year_distance =
            |candidate: &Media| Some(movie_year?.abs_diff(candidate.year.parse::<u32>().ok()?));
        let mut alternate_title_candidates = Vec::new();
        for (title, _) in &names {
            let request = BrowseRequest {
                kind: source.kind.clone(),
                source: BrowseSource::Search,
                query: title.clone(),
                ..Default::default()
            };
            for mut candidate in tmdb.browse(&request, language).await?.items {
                if !same_title(&candidate) {
                    if let Some(distance @ 0..=1) = movie_year_distance(&candidate) {
                        alternate_title_candidates.push((distance, candidate.id));
                    }
                    continue;
                }
                if !seen.insert(candidate.id) {
                    continue;
                }
                let matching_year = if let Some(season) = season {
                    let details = tmdb
                        .rich_details(candidate.id, &candidate.kind, language)
                        .await?;
                    candidate.imdb_id = details.imdb_id.or(candidate.imdb_id);
                    details.seasons.iter().any(|entry| {
                        entry.season == season
                            && (source.year.is_empty() || entry.air_date.starts_with(&source.year))
                    })
                } else {
                    source.year.is_empty() || candidate.year == source.year
                };
                let nearby_year = movie_year_distance(&candidate) == Some(1);
                if !(matching_year || nearby_year) {
                    continue;
                }
                if let Some(expected) = expected_imdb {
                    if candidate.imdb_id.is_none() && season.is_none() {
                        candidate.imdb_id = tmdb
                            .details(candidate.id, &candidate.kind, language)
                            .await?
                            .imdb_id;
                    }
                    if candidate
                        .imdb_id
                        .as_deref()
                        .is_some_and(|id| id != expected)
                    {
                        continue;
                    }
                }
                if matching_year {
                    matches.push(candidate);
                } else {
                    nearby.push(candidate);
                }
            }
        }
        if matches.is_empty() {
            alternate_title_candidates.sort_by_key(|&(distance, _)| distance);
            let candidates = alternate_title_candidates
                .into_iter()
                .filter_map(|(_, id)| seen.insert(id).then_some(id))
                .take(6);
            let mut details = stream::iter(candidates)
                .map(|id| tmdb.details(id, "movie", language))
                .buffered(3);
            while let Some(result) = details.next().await {
                let candidate = match result {
                    Ok(candidate) => candidate,
                    Err(error) => {
                        tracing::debug!(code=%error.code, "Movie title lookup deferred");
                        continue;
                    }
                };
                if !same_title(&candidate)
                    || expected_imdb.is_some_and(|expected| {
                        candidate
                            .imdb_id
                            .as_deref()
                            .is_some_and(|id| id != expected)
                    })
                {
                    continue;
                }
                match movie_year_distance(&candidate) {
                    Some(0) => matches.push(candidate),
                    Some(1) => nearby.push(candidate),
                    _ => {}
                }
            }
        }
        Ok(if matches.is_empty() { nearby } else { matches })
    }

    pub(crate) fn tmdb(&self) -> Result<Tmdb> {
        Ok(Tmdb {
            client: self.http.clone(),
            base: self.settings()?.tmdb_url,
            token: self.vault.get("tmdb_token")?,
        })
    }
    pub(crate) async fn enrich_scrape_artwork(
        &self,
        metadata: &mut MediaMetadata,
        season: Option<u32>,
        language: &str,
    ) -> Result<crate::providers::FanartExtras> {
        let media = &mut metadata.media;
        if media.provider == MetadataProviderKind::Tmdb && self.settings()?.tmdb_original_artwork {
            let result =
                async { self.tmdb()?.prefer_original_artwork(media, language).await }.await;
            if let Err(error) = result {
                tracing::debug!(code = %error.code, "Could not load original-language TMDB artwork");
            }
        }
        if media.provider == MetadataProviderKind::Tmdb
            && (media.poster.is_none() || media.backdrop.is_none())
        {
            let result = async { self.tmdb()?.fill_main_artwork(media, language).await }.await;
            if let Err(error) = result {
                tracing::debug!(code = %error.code, "Could not fill missing TMDB artwork");
            }
        }
        self.enrich_artwork_from_fanart(metadata, season).await
    }

    /// Fill missing poster/backdrop from Fanart.tv and return media-level scrape aliases.
    pub async fn enrich_artwork_from_fanart(
        &self,
        metadata: &mut MediaMetadata,
        season: Option<u32>,
    ) -> Result<crate::providers::FanartExtras> {
        let settings = self.settings()?;
        if !settings.fanart_enable {
            return Ok(crate::providers::FanartExtras::default());
        }
        let Ok(api_key) = self.vault.get("fanart_api_key") else {
            return Ok(crate::providers::FanartExtras::default());
        };
        if api_key.trim().is_empty() {
            return Ok(crate::providers::FanartExtras::default());
        }
        let client = Fanart {
            client: self.http.clone(),
            base: settings.fanart_url.trim_end_matches('/').to_owned(),
            api_key,
            languages: crate::providers::fanart::parse_languages(&settings.fanart_lang),
        };
        client.enrich(metadata, season).await
    }
    pub(crate) fn bangumi(&self) -> Result<Bangumi> {
        Ok(Bangumi {
            client: self.http.clone(),
            base: self.settings()?.bangumi_url,
        })
    }
    pub(crate) fn anilist(&self) -> Result<AniList> {
        Ok(AniList {
            client: self.http.clone(),
            base: self.settings()?.anilist_url,
        })
    }
    pub(crate) fn douban(&self) -> Result<Douban> {
        Ok(Douban {
            client: self.http.clone(),
            base: self.settings()?.douban_url,
        })
    }
    pub(crate) fn imdb(&self) -> Result<Imdb> {
        let settings = self.settings()?;
        Ok(Imdb {
            client: self.http.clone(),
            suggestion: settings.imdb_suggestion_url,
            graphql: settings.imdb_graphql_url,
        })
    }
    pub(crate) fn tvdb(&self) -> Result<Tvdb> {
        Ok(Tvdb {
            client: self.http.clone(),
            base: self.settings()?.tvdb_url,
            token: self.vault.get("tvdb_token")?,
        })
    }
    pub(crate) fn metadata_provider_for(
        &self,
        provider: MetadataProviderKind,
    ) -> Result<Box<dyn MetadataProvider>> {
        Ok(self.metadata_provider_snapshot(Some(provider))?.0)
    }
    pub(crate) fn metadata_provider_snapshot(
        &self,
        provider: Option<MetadataProviderKind>,
    ) -> Result<(Box<dyn MetadataProvider>, String)> {
        // Snapshot endpoint, credentials and cache generation together. A provider
        // retained across a settings change must never fill the new generation.
        let _gate = lock(&self.server_config_gate)?;
        let settings = self.settings()?;
        let provider = provider.unwrap_or(settings.metadata_provider);
        let (inner, base, credential): (Box<dyn MetadataProvider>, String, String) = match provider
        {
            MetadataProviderKind::Tmdb => {
                let token = self.vault.get("tmdb_token")?;
                let base = settings.tmdb_url;
                (
                    Box::new(Tmdb {
                        client: self.http.clone(),
                        base: base.clone(),
                        token: token.clone(),
                    }),
                    base,
                    token,
                )
            }
            MetadataProviderKind::Bangumi => {
                let base = settings.bangumi_url;
                (
                    Box::new(Bangumi {
                        client: self.http.clone(),
                        base: base.clone(),
                    }),
                    base,
                    String::new(),
                )
            }
            MetadataProviderKind::AniList => {
                let base = settings.anilist_url;
                (
                    Box::new(AniList {
                        client: self.http.clone(),
                        base: base.clone(),
                    }),
                    base,
                    String::new(),
                )
            }
            MetadataProviderKind::Douban => {
                let base = settings.douban_url;
                (
                    Box::new(Douban {
                        client: self.http.clone(),
                        base: base.clone(),
                    }),
                    base,
                    String::new(),
                )
            }
            MetadataProviderKind::Tvdb => {
                let token = self.vault.get("tvdb_token")?;
                let base = settings.tvdb_url;
                (
                    Box::new(Tvdb {
                        client: self.http.clone(),
                        base: base.clone(),
                        token: token.clone(),
                    }),
                    base,
                    token,
                )
            }
            MetadataProviderKind::Imdb => {
                let suggestion = settings.imdb_suggestion_url;
                let graphql = settings.imdb_graphql_url;
                let base = format!("{suggestion}|{graphql}");
                (
                    Box::new(Imdb {
                        client: self.http.clone(),
                        suggestion,
                        graphql,
                    }),
                    base,
                    String::new(),
                )
            }
        };
        // Hash the complete tuple so credentials never appear in cache keys/logs.
        let scope: Arc<str> =
            crate::cache::digest_hex(&crate::cache::sha256_json(&(provider, base, credential))?)
                .into();
        Ok((
            Box::new(crate::cache::CachedMetadata::new(
                inner,
                scope,
                self.cache_policy.generation(),
                self.metadata_cache.clone(),
            )),
            settings.language,
        ))
    }
    pub(crate) fn indexer(&self) -> Result<Prowlarr> {
        Ok(Prowlarr {
            client: self.http.clone(),
            base: self.settings()?.prowlarr_url,
            key: self.vault.get("prowlarr_key")?,
        })
    }
    pub(crate) async fn downloader(&self) -> Result<Box<dyn DownloadProvider>> {
        let connection = self.resolve_downloader(None)?;
        self.downloader_connection(&connection).await
    }
    pub(crate) async fn downloader_at(
        &self,
        settings: &Settings,
    ) -> Result<Box<dyn DownloadProvider>> {
        let key = match settings.downloader_kind {
            DownloaderKind::Qbittorrent => "qbittorrent_password",
            DownloaderKind::Transmission => "transmission_password",
            DownloaderKind::Rtorrent => "rtorrent_password",
        };
        self.downloader_with_key(settings, key).await
    }
    pub(crate) async fn downloader_connection(
        &self,
        connection: &crate::downloads::connections::Connection,
    ) -> Result<Box<dyn DownloadProvider>> {
        self.downloader_with_key(&connection.settings, &connection.credential_key)
            .await
    }
    async fn downloader_with_key(
        &self,
        settings: &Settings,
        key: &str,
    ) -> Result<Box<dyn DownloadProvider>> {
        if key.is_empty()
            && (settings.downloader_kind == DownloaderKind::Qbittorrent
                || (settings.downloader_kind == DownloaderKind::Transmission
                    && !settings.transmission_username.is_empty())
                || (settings.downloader_kind == DownloaderKind::Rtorrent
                    && settings.rtorrent_url.starts_with("http")
                    && !settings.rtorrent_username.is_empty()))
        {
            return Err(AppError::new(
                "credentials",
                "Save the password for this downloader connection in Settings.",
            ));
        }
        if settings.downloader_kind == DownloaderKind::Rtorrent {
            let endpoint = crate::providers::rtorrent::rpc_endpoint(&settings.rtorrent_url)?;
            let password = if settings.rtorrent_username.is_empty() || !endpoint.starts_with("http")
            {
                None
            } else {
                Some(self.vault.get(key)?)
            };
            return Ok(Box::new(
                crate::providers::rtorrent::Rtorrent::connect(
                    client()?,
                    &endpoint,
                    &settings.rtorrent_username,
                    password,
                )
                .await?,
            ));
        }
        if settings.downloader_kind == DownloaderKind::Transmission {
            let password = if settings.transmission_username.is_empty() {
                None
            } else {
                Some(self.vault.get(key)?)
            };
            return Ok(Box::new(
                crate::providers::transmission::Transmission::connect(
                    client()?,
                    &settings.transmission_url,
                    &settings.transmission_username,
                    password,
                )
                .await?,
            ));
        }
        // Each authenticated client has its own cookie jar, isolated from other providers.
        let provider = Qbittorrent {
            client: client()?,
            base: settings.qbittorrent_url.clone(),
        };
        provider
            .login(&settings.qbittorrent_username, &self.vault.get(key)?)
            .await?;
        Ok(Box::new(provider))
    }
    pub async fn discover(&self, query: &str, kind: &str) -> Result<Vec<Media>> {
        self.discover_on(query, kind, None).await
    }
    pub async fn discover_on(
        &self,
        query: &str,
        kind: &str,
        provider: Option<MetadataProviderKind>,
    ) -> Result<Vec<Media>> {
        let (provider, language) = self.metadata_provider_snapshot(provider)?;
        provider.discover(query, kind, &language).await
    }
    pub async fn search(&self, query: &str) -> Result<Vec<Release>> {
        let result = self.search_resources(query).await?;
        if result.searched == 0 {
            if let Some(deferred) = result.deferred.first() {
                return Err(AppError {
                    code: "site_search_deferred".into(),
                    message: format!(
                        "All selected sites are temporarily busy or cooling down. Retry after {}.",
                        deferred.retry_at
                    ),
                    retryable: true,
                });
            }
            if let Some(issue) = result.failures.first() {
                return Err(AppError {
                    code: issue.code.clone(),
                    message: "Resource search failed. Check the configured search providers."
                        .into(),
                    retryable: issue.retryable,
                });
            }
            return Err(AppError::new(
                "site_configuration",
                "No resource search source is available.",
            ));
        }
        Ok(result.releases)
    }
    pub(crate) fn cache_releases(&self, releases: Vec<Release>) -> Result<Vec<Release>> {
        self.cache_sourced_releases(
            releases
                .into_iter()
                .map(|release| CachedRelease {
                    release,
                    origin: None,
                })
                .collect(),
        )
    }
    pub(crate) fn cache_sourced_releases(
        &self,
        releases: Vec<CachedRelease>,
    ) -> Result<Vec<Release>> {
        let mut cache = lock(&self.releases)?;
        let mut result = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for cached in releases {
            let mut release = cached.release;
            let key = Self::release_handle(&mut release, cached.origin.as_ref());
            if !seen.insert(key.clone()) {
                continue;
            }
            cache.insert(
                key.clone(),
                CachedRelease {
                    release: release.clone(),
                    origin: cached.origin,
                },
            );
            // Download URLs may contain API keys; they remain inside the engine.
            release.guid = key;
            release.download_url.clear();
            result.push(release);
        }
        Ok(result)
    }

    pub(crate) fn release_handle(release: &mut Release, origin: Option<&SiteReference>) -> String {
        release.info_hash = crate::recognize::info_hash(release);
        let identity = if let Some(hash) = &release.info_hash {
            format!("btih:{hash}")
        } else if let Some(origin) = origin {
            format!("site:{}:{}\0{}", origin.id, origin.revision, release.guid)
        } else {
            format!("{}\0{}", release.indexer, release.guid)
        };
        hex::encode(Sha256::digest(identity.as_bytes()))
    }
    pub(crate) fn job(&self, kind: &str, title: &str) -> Result<Job> {
        let job = Job {
            id: id(),
            kind: kind.into(),
            title: title.into(),
            state: "running".into(),
            detail: String::new(),
            localized_detail: None,
            created_at: now(),
            subscription_search: None,
        };
        self.db.put("jobs", &job.id, &job)?;
        self.emit("jobs", "Job started");
        Ok(job)
    }
    pub(crate) fn finish(&self, mut job: Job, result: &Result<()>) -> Result<Job> {
        if job.localized_detail.is_none() {
            job.localized_detail = Some(match result {
                Ok(()) => LocalizedMessage::Completed,
                Err(e) => LocalizedMessage::Error {
                    code: e.code.clone(),
                    message: e.message.clone(),
                },
            });
        }
        job.state = match result {
            Ok(()) => "completed",
            Err(e) if e.code == "cancelled" => "cancelled",
            Err(_) => "failed",
        }
        .into();
        let detail = result
            .as_ref()
            .err()
            .map(|e| e.message.clone())
            .unwrap_or_else(|| "Completed successfully".into());
        job.detail = if job.detail.is_empty() {
            detail
        } else {
            format!("{} {detail}", job.detail)
        };
        self.db.put("jobs", &job.id, &job)?;
        self.emit("jobs", &job.title);
        if let Err(e) = result {
            self.notify_localized(
                "error",
                &e.message,
                Some(LocalizedMessage::Error {
                    code: e.code.clone(),
                    message: e.message.clone(),
                }),
            )?;
        }
        Ok(job)
    }
    pub fn notify(&self, level: &str, message: &str) -> Result<()> {
        self.notify_localized(level, message, None)
    }
    pub(crate) fn notify_localized(
        &self,
        level: &str,
        message: &str,
        localized_message: Option<LocalizedMessage>,
    ) -> Result<()> {
        let n = Notification {
            artwork: None,
            id: id(),
            level: level.into(),
            message: message.into(),
            localized_message,
            created_at: now(),
        };
        self.db.queue_notification(&n, None)?;
        self.notification_wakeup.notify_one();
        self.emit("notifications", message);
        Ok(())
    }
    pub async fn downloads(&self) -> Result<Vec<Download>> {
        self.downloader().await?.downloads().await
    }
    pub async fn downloads_on(&self, selected: Option<&str>) -> Result<Vec<Download>> {
        let connection = self.resolve_downloader(selected)?;
        let snapshot = self
            .downloader_connection(&connection)
            .await?
            .downloads()
            .await?;
        self.check_downloader(selected, &connection)?;
        Ok(snapshot)
    }
    pub async fn control_download(&self, hash: &str, action: &str) -> Result<()> {
        self.control_download_on(hash, action, None).await
    }
    pub async fn control_download_on(
        &self,
        hash: &str,
        action: &str,
        selected: Option<&str>,
    ) -> Result<()> {
        crate::downloads::removal::validate_hash(hash)?;
        let connection = self.resolve_downloader(selected)?;
        let provider = self.downloader_connection(&connection).await?;
        self.check_downloader(selected, &connection)?;
        provider.control(hash, action).await
    }
    pub async fn control_download_queue(
        &self,
        hash: &str,
        action: DownloadQueueAction,
        selected: Option<&str>,
    ) -> Result<()> {
        crate::downloads::removal::validate_hash(hash)?;
        let connection = self.resolve_downloader(selected)?;
        let provider = self.downloader_connection(&connection).await?;
        self.check_downloader(selected, &connection)?;
        provider.queue_control(hash, action.as_str()).await
    }
    pub async fn batch_control_downloads(
        &self,
        hashes: &[String],
        action: &str,
        selected: Option<&str>,
    ) -> Result<DownloadBatchControlResult> {
        const MAX_BATCH_SIZE: usize = 100;
        if hashes.is_empty() || hashes.len() > MAX_BATCH_SIZE {
            return Err(AppError::new(
                "download_batch_limit",
                "Select between 1 and 100 torrents.",
            ));
        }
        if !matches!(action, "pause" | "resume" | "recheck") {
            return Err(AppError::new(
                "validation",
                "Choose pause, resume, or recheck.",
            ));
        }
        let mut unique = HashSet::with_capacity(hashes.len());
        for hash in hashes {
            crate::downloads::removal::validate_hash(hash)?;
            if !unique.insert(hash) {
                return Err(AppError::new(
                    "download_batch_duplicate",
                    "Each torrent can appear only once in a batch action.",
                ));
            }
        }

        let connection = self.resolve_downloader(selected)?;
        let provider = self.downloader_connection(&connection).await?;
        self.check_downloader(selected, &connection)?;
        let mut outcomes = stream::iter(hashes.iter().cloned().enumerate().map(|(index, hash)| {
            let provider = provider.as_ref();
            let action = action.to_owned();
            async move {
                let result = provider.control(&hash, &action).await;
                (index, hash, result)
            }
        }))
        .buffer_unordered(4)
        .collect::<Vec<_>>()
        .await;
        outcomes.sort_by_key(|(index, _, _)| *index);

        let mut result = DownloadBatchControlResult {
            action: action.into(),
            requested: hashes.len() as u32,
            succeeded: Vec::new(),
            failures: Vec::new(),
        };
        for (_, hash, outcome) in outcomes {
            match outcome {
                Ok(()) => result.succeeded.push(hash),
                Err(error) => result.failures.push(DownloadControlFailure {
                    hash,
                    error_code: error.code,
                    message: error.message,
                }),
            }
        }
        Ok(result)
    }
    pub async fn test_connection(&self, provider: &str) -> Result<String> {
        match provider {
            "tmdb" => {
                let settings = self.settings()?;
                self.tmdb()?
                    .discover("", "movie", &settings.language)
                    .await?;
            }
            "bangumi" => {
                self.bangumi()?
                    .discover("test", "tv", &self.settings()?.language)
                    .await?;
            }
            "anilist" => {
                self.anilist()?
                    .discover("test", "tv", &self.settings()?.language)
                    .await?;
            }
            "douban" => {
                self.douban()?
                    .discover("test", "movie", &self.settings()?.language)
                    .await?;
            }
            "tvdb" => {
                self.tvdb()?
                    .discover("test", "tv", &self.settings()?.language)
                    .await?;
            }
            "imdb" => {
                self.imdb()?
                    .discover("test", "movie", &self.settings()?.language)
                    .await?;
            }
            "prowlarr" => {
                let p = self.indexer()?;
                checked(
                    p.client
                        .get(endpoint(&p.base, "api/v1/system/status")?)
                        .header("X-Api-Key", p.key)
                        .send()
                        .await?,
                )
                .await?;
            }
            "downloader" => {
                self.downloads().await?;
            }
            "qbittorrent" | "transmission" | "rtorrent" => {
                let mut settings = self.settings()?;
                settings.downloader_kind = match provider {
                    "transmission" => DownloaderKind::Transmission,
                    "rtorrent" => DownloaderKind::Rtorrent,
                    _ => DownloaderKind::Qbittorrent,
                };
                self.downloader_at(&settings).await?.snapshot().await?;
            }
            "media_server" => {
                self.media_server_connection()?.provider.test().await?;
            }
            _ => return Err(AppError::new("validation", "Unknown provider")),
        }
        Ok("Connection successful".into())
    }
    pub async fn preview_organization(&self, hash: &str, media: Media) -> Result<OrganizationPlan> {
        self.preview_organization_on(hash, media, None).await
    }
    pub async fn preview_organization_on(
        &self,
        hash: &str,
        media: Media,
        selected: Option<&str>,
    ) -> Result<OrganizationPlan> {
        self.preview_download_organization(hash, Some(media), selected, 0, None)
            .await
    }

    pub(crate) async fn preview_download_organization(
        &self,
        hash: &str,
        media: Option<Media>,
        selected: Option<&str>,
        minimum_size_mib: u32,
        automatic: Option<(&DownloadTask, &AtomicBool)>,
    ) -> Result<OrganizationPlan> {
        if let Some(media) = &media {
            media.require_tmdb()?;
        }
        let organization_epoch = self.db.get::<String>("organization_epoch", "current")?;
        let connection = self.resolve_downloader(selected)?;
        if self.torrent_move_blocked(&connection.key()?, hash)? {
            return Err(crate::downloads::settings::failure("torrent_move_pending"));
        }
        let provider = self.downloader_connection(&connection).await?;
        let snapshot = provider.downloads().await?;
        let download = snapshot
            .iter()
            .find(|d| d.hash == hash)
            .ok_or_else(|| AppError::new("not_found", "Download not found."))?;
        if crate::downloads::observed_state(download).0 != DownloadTaskState::Completed {
            return Err(AppError::new(
                "incomplete",
                "Wait until the download is complete and available.",
            ));
        }
        self.check_downloader(selected, &connection)?;
        let settings = &connection.settings;
        let connection_key = connection.key()?;
        let source = organize::map_path(&download.content_path, &settings.path_mappings)?;
        let mut torrent_manifest = None;
        let mut torrent_files = None;
        if source.is_dir() {
            let mut files = provider.content_files(hash).await.unwrap_or_default();
            if files.is_empty() {
                let shared = snapshot.iter().filter(|row| row.hash != hash).any(|row| {
                    organize::map_path(&row.content_path, &settings.path_mappings).is_ok_and(
                        |path| {
                            crate::storage_browser::contains(&source, &path)
                                || crate::storage_browser::contains(&path, &source)
                        },
                    )
                });
                if shared {
                    return Err(AppError::new(
                        "torrent_files_unavailable",
                        "A torrent file list is required to organize files from this shared folder.",
                    ));
                }
            } else {
                files.sort_unstable_by_key(|file| file.index);
                torrent_manifest = Some(TorrentPlanManifest {
                    downloader_id: connection
                        .id
                        .clone()
                        .unwrap_or_else(|| crate::downloads::connections::LEGACY.into()),
                    connection_key: connection_key.clone(),
                    hash: hash.into(),
                    revision: crate::downloads::files::revision(&files),
                });
                let directory = source.clone();
                let remote_directory = download.content_path.clone();
                let kind = settings.downloader_kind;
                torrent_files = Some(
                    crate::db::run_blocking(move || {
                        crate::downloads::files::organization_files(
                            &directory,
                            &remote_directory,
                            kind,
                            &files,
                        )
                    })
                    .await?,
                );
            }
        }
        let exclusions = self.transfer_exclusions()?;
        let movie_files = if automatic.is_some()
            && source.is_dir()
            && media.as_ref().is_none_or(|media| media.kind == "movie")
        {
            organize::movie_files(&source, torrent_files.as_ref(), &exclusions)?
        } else {
            Vec::new()
        };
        let identify_each_movie = media.is_none() && movie_files.len() > 1;
        let numbered_discs = identify_each_movie
            && movie_files
                .iter()
                .all(|file| organize::numbered_movie_disc(file, &source));
        let selected_video = match movie_files.as_slice() {
            [video] if torrent_manifest.is_some() => Some(video.as_path()),
            _ => None,
        };
        let mut unassigned_tv_sidecar = None;
        let (mut media, identified_tv, use_disc_folder) = match (media, automatic) {
            (Some(media), _) => (media, None, false),
            (None, Some((task, flag))) => {
                let videos = if movie_files.is_empty() && source.is_file() {
                    std::slice::from_ref(&source)
                } else {
                    movie_files.as_slice()
                };
                if let Some((media, sidecars)) = self
                    .identify_download_tv_sidecars(&source, videos, task, flag)
                    .await?
                {
                    unassigned_tv_sidecar = Some(sidecars);
                    (media, None, false)
                } else {
                    self.resolve_unassigned_download(
                        task,
                        identify_each_movie.then(|| movie_files[0].as_path()),
                        selected_video,
                        numbered_discs,
                        flag,
                    )
                    .await?
                }
            }
            (None, None) => {
                return Err(AppError::new(
                    "postprocess_identity",
                    "Choose a title to organize.",
                ))
            }
        };
        media.require_tmdb()?;
        let identify_each_movie = identify_each_movie && media.kind == "movie" && !use_disc_folder;
        let tasks = self
            .download_history()?
            .tasks
            .into_iter()
            .filter(|task| {
                task.connection_key.as_ref() == Some(&connection_key)
                    && task.torrent_hash.as_deref() == Some(hash)
                    && task
                        .media
                        .as_ref()
                        .is_none_or(|known| known.id == media.id && known.kind == media.kind)
            })
            .collect::<Vec<_>>();
        for task in &tasks {
            if let Some(known) = &task.media {
                if known.provider != media.provider
                    || !known.same_episode_order(&media)
                    || media
                        .episode_order_revision
                        .as_ref()
                        .is_some_and(|revision| {
                            known.episode_order_revision.as_ref() != Some(revision)
                        })
                {
                    return Err(AppError::new("episode_group_changed", "This download was accepted with a different episode ordering. Preserve its selection when organizing."));
                }
                if tasks
                    .iter()
                    .filter_map(|task| task.media.as_ref())
                    .any(|other| other.episode_order_revision != known.episode_order_revision)
                {
                    return Err(AppError::new(
                        "episode_group_changed",
                        "Matched downloads contain conflicting episode ordering snapshots.",
                    ));
                }
                media.episode_order_revision = known.episode_order_revision.clone();
            }
        }
        let classification = if let Some(first) = tasks.first() {
            if tasks.iter().any(|task| {
                task.classification != first.classification
                    || task.classification_policy_revision != first.classification_policy_revision
            }) {
                return Err(AppError::new("classification_changed", "Matched download tasks have conflicting category snapshots. Review their identity before organizing."));
            }
            if let Some(snapshot) = &first.classification {
                Some(snapshot.clone())
            } else if let Some(revision) = &first.classification_policy_revision {
                let policy = self.accepted_classification_policy(revision)?;
                let (enriched, snapshot) = self.classify_media(&media, &policy, None).await?;
                media = enriched;
                snapshot
            } else {
                None
            }
        } else {
            let policy = self.classification_library()?.state.policy;
            let (enriched, classification) = self.classify_media(&media, &policy, None).await?;
            media = enriched;
            self.check_classification_revision(&policy.revision)?;
            classification
        };
        if let Some(snapshot) = &classification {
            crate::classification::validate_snapshot(snapshot, &media)?;
        }
        media = self.pin_episode_order(&media).await?;
        let mut recognition_rules = None;
        for task in &tasks {
            let snapshot = task
                .recognition_rules
                .clone()
                .unwrap_or_else(|| RecognitionSnapshot {
                    version: 1,
                    words: vec![],
                    release_groups: vec![],
                });
            if recognition_rules
                .as_ref()
                .is_some_and(|prior| prior != &snapshot)
            {
                return Err(AppError::new("recognition_changed", "Matched downloads have conflicting recognition rules. Review their identity before organizing."));
            }
            recognition_rules = Some(snapshot);
        }
        let words = if let Some(snapshot) = &recognition_rules {
            crate::recognize::words::Words::from_snapshot(snapshot)?
        } else if tasks.is_empty() {
            self.recognition_words(&[])?
        } else {
            // Legacy accepted tasks were recognized without custom words.
            crate::recognize::words::Words::new(&[])?
        };
        let recognition_rules = Some(words.snapshot());
        let policy_revision = tasks
            .first()
            .and_then(|task| task.classification_policy_revision.clone());
        let acquisition_season = if media.kind == "tv" && media.episode_group.is_none() {
            let tracked = match (automatic, tasks.as_slice()) {
                (Some((task, _)), _) | (None, [task]) if task.media.is_some() => Some(task),
                _ => None,
            };
            tracked
                .map(|task| self.acquired_season(task))
                .transpose()?
                .flatten()
        } else {
            None
        };
        let download_task_ids = tasks.into_iter().map(|task| task.id).collect();
        let library = PathBuf::from(&settings.library_path);
        let media_copy = media.clone();
        let rules = settings.naming.clone();
        let language = settings.language.clone();
        let subtitle_language = settings.subtitle_default_language.clone();
        let minimum_video_bytes = u64::from(minimum_size_mib) * 1024 * 1024;
        let sidecars = if let Some(sidecars) = unassigned_tv_sidecar {
            sidecars
        } else if automatic.is_some_and(|(task, _)| task.media.is_some())
            && media.kind == "tv"
            && media.episode_group.is_none()
        {
            let source = source.clone();
            let media = media.clone();
            let words = words.snapshot();
            let files = torrent_files.clone();
            let exclusions = exclusions.clone();
            crate::db::run_blocking(move || {
                let words = crate::recognize::words::Words::from_snapshot(&words)?;
                organize::tv_nfo_matches(
                    &source,
                    &media,
                    &words,
                    files.as_ref(),
                    &exclusions,
                    minimum_video_bytes,
                )
            })
            .await?
        } else {
            HashMap::new()
        };
        let tv = organize::TvNaming {
            acquisition_season,
            sidecars,
        };
        let catalog = if crate::naming::needs_catalog(&rules, &media) {
            let seasons = if media.kind == "tv" && crate::naming::needs_season_catalog(&rules) {
                organize::video_seasons(&source, &media, &words, torrent_files.as_ref(), &tv)?
            } else {
                Vec::new()
            };
            Some(self.naming_catalog(&media, &seasons, &language).await?)
        } else {
            None
        };
        let customization = self.naming_customization_matcher()?;
        let movies = if let Some((_, flag)) =
            automatic.filter(|_| media.kind == "movie" && !use_disc_folder)
        {
            Box::pin(self.identify_download_movies(
                &movie_files,
                &words,
                &media,
                crate::postprocess::MovieIdentification {
                    identify_each_movie,
                    rules: &rules,
                    policy_revision: policy_revision.as_deref(),
                },
                flag,
            ))
            .await?
        } else {
            HashMap::new()
        };
        let db = self.db.clone();
        let default_upgrade_naming = automatic.is_some_and(|(task, _)| task.media.is_some())
            && match media.kind.as_str() {
                "movie" => rules.movie == NamingRules::default().movie,
                "tv" => rules.tv == NamingRules::default().tv,
                _ => false,
            };
        let (plan, source_signatures, reused_files, recognition_overrides, movie_identities, tv_sidecars) =
            tokio::task::spawn_blocking(move || -> Result<_> {
                let preview = |rules| organize::preview_classified_with_recognition(
                    &source,
                    &library,
                    &media_copy,
                    rules,
                    &words,
                    organize::PreviewOptions {
                        classification: classification.as_ref(),
                        torrent_files: torrent_files.as_ref(),
                        catalog: catalog.as_ref(),
                        subtitle_language: &subtitle_language,
                        exclusions: &exclusions,
                        customization: &customization,
                        movies: Some(&movies),
                        minimum_video_bytes,
                        tv: (media_copy.kind == "tv").then_some(&tv),
                        ..Default::default()
                    },
                );
                let (mut plan, recognitions) = preview(&rules)?;
                let alternate = if default_upgrade_naming
                    && organize::download_history::has_upgrade_collision(&db, &plan, &media_copy, &recognitions)?
                {
                    let mut versioned = rules.clone();
                    let (template, suffix) = if media_copy.kind == "tv" {
                        (&mut versioned.tv, "{% if videoFormat %} - {{videoFormat}}{% endif %}{% if resourceType %} - {{resourceType}}{% endif %}{% if proper %} - PROPER{% endif %}{{fileExt}}")
                    } else {
                        (&mut versioned.movie, "{% if resourceType %} - {{resourceType}}{% endif %}{% if proper %} - PROPER{% endif %}{{fileExt}}")
                    };
                    *template = template.replacen("{{fileExt}}", suffix, 1);
                    preview(&versioned).ok().filter(|(candidate, _)| {
                        candidate.entries.len() == plan.entries.len()
                            && candidate.entries.iter().zip(&plan.entries).all(|(new, old)| new.source == old.source)
                    })
                } else {
                    None
                };
                if use_disc_folder {
                    let selected: HashSet<_> = movie_files.iter().map(PathBuf::as_path).collect();
                    let videos: HashSet<_> = plan.entries.iter()
                        .filter(|entry| entry.kind == OrganizationFileKind::Video)
                        .map(|entry| Path::new(&entry.source))
                        .collect();
                    if videos != selected {
                        return Err(AppError::new("source_changed", "The selected discs changed during recognition. Generate a new preview."));
                    }
                } else if identify_each_movie {
                    let videos = plan.entries.iter().filter(|entry| entry.kind == OrganizationFileKind::Video);
                    if videos.clone().count() != movies.len() || videos.clone().any(|entry| !movies.contains_key(&entry.source)) {
                        return Err(AppError::new("source_changed", "The selected videos changed during recognition. Generate a new preview."));
                    }
                }
                let movie_identities = movies
                    .into_iter()
                    .map(|(file, movie)| {
                        (
                            file,
                            MovieIdentity {
                                media: movie.media,
                                classification: movie.classification,
                            },
                        )
                    })
                    .collect();
                let signatures = plan
                    .entries
                    .iter()
                    .map(|entry| Ok((entry.source.clone(), organize::entry_signature(entry)?)))
                    .collect::<Result<HashMap<_, _>>>()?;
                if let Some((mut candidate, candidate_recognitions)) = alternate {
                    let reused = organize::download_history::reuse_files(
                        &db,
                        &mut candidate,
                        &media_copy,
                        &signatures,
                        &movie_identities,
                    )?;
                    if candidate.entries.iter().all(|entry| !entry.collision) {
                        return Ok((candidate, signatures, reused, candidate_recognitions, movie_identities, tv.sidecars));
                    }
                }
                let reused = organize::download_history::reuse_files(
                    &db,
                    &mut plan,
                    &media_copy,
                    &signatures,
                    &movie_identities,
                )?;
                Ok((plan, signatures, reused, recognitions, movie_identities, tv.sidecars))
            })
            .await
            .map_err(|_| AppError::new("internal", "Organization preview task failed."))??;
        let mut sidecar_seasons = HashMap::new();
        for (season, episodes) in tv_sidecars
            .values()
            .filter_map(|hints| hints.coordinates.as_ref())
        {
            use std::collections::hash_map::Entry;
            let catalog = match sidecar_seasons.entry(*season) {
                Entry::Occupied(entry) => entry.into_mut(),
                Entry::Vacant(entry) => {
                    entry.insert(self.ordered_season(&media, *season, &language).await?)
                }
            };
            if episodes.iter().any(|number| {
                !catalog
                    .episodes
                    .iter()
                    .any(|episode| episode.episode == *number)
            }) {
                return Err(AppError::new(
                    "postprocess_identity",
                    "An episode listed in the TV sidecar is absent from the matched season.",
                ));
            }
        }
        if let Some((season, _)) = identified_tv {
            let ordered = self
                .ordered_season(&media, season, &settings.language)
                .await?;
            if plan
                .entries
                .iter()
                .filter(|entry| entry.kind == OrganizationFileKind::Video)
                .any(|entry| {
                    recognition_overrides
                        .get(&entry.source)
                        .is_none_or(|recognized| {
                            recognized.season != Some(season)
                                || recognized.episodes.is_empty()
                                || recognized.episodes.iter().any(|number| {
                                    !ordered
                                        .episodes
                                        .iter()
                                        .any(|episode| episode.episode == *number)
                                })
                        })
                })
            {
                return Err(AppError::new(
                    "postprocess_identity",
                    "A video does not match the identified season's episode catalog.",
                ));
            }
        }
        if media.episode_group.is_some() {
            let mut seasons = HashMap::new();
            for recognized in plan
                .entries
                .iter()
                .filter_map(|entry| recognition_overrides.get(&entry.source))
            {
                let season = recognized.season.ok_or_else(|| {
                    AppError::new(
                        "episode_group_scope",
                        "Confirm the grouped season before organizing.",
                    )
                })?;
                if let std::collections::hash_map::Entry::Vacant(entry) = seasons.entry(season) {
                    entry.insert(
                        self.ordered_season(&media, season, &settings.language)
                            .await?,
                    );
                }
                if recognized.episodes.is_empty()
                    || recognized.episodes.iter().any(|number| {
                        !seasons[&season]
                            .episodes
                            .iter()
                            .any(|episode| episode.episode == *number)
                    })
                {
                    return Err(AppError::new(
                        "episode_group_scope",
                        "The filename contains episodes absent from the accepted episode group.",
                    ));
                }
            }
        }
        self.check_downloader(selected, &connection)?;
        if self.db.get::<String>("organization_epoch", "current")? != organization_epoch {
            return Err(crate::downloads::settings::failure(
                "torrent_settings_changed",
            ));
        }
        self.db.put(
            "plans",
            &plan.id,
            &SavedPlan {
                intake: None,
                identified_tv,
                recognition_overrides,
                tv_sidecars,
                movie_identities,
                location: None,
                organization_epoch,
                torrent_manifest,
                recognition_rules,
                plan: plan.clone(),
                media,
                library_root: settings.library_path.clone(),
                source_signatures,
                reused_files,
                download_task_ids,
                completed_download_task_id: automatic.map(|(task, _)| task.id.clone()),
            },
        )?;
        Ok(plan)
    }
    pub async fn execute_organization(self: &Arc<Self>, plan_id: &str) -> Result<Job> {
        self.execute_organization_with_cancel(plan_id, None).await
    }
    pub(crate) fn validate_plan_downloads(&self, saved: &SavedPlan) -> Result<()> {
        for task_id in &saved.download_task_ids {
            let task: DownloadTask = self.db.get("download_tasks", task_id)?.ok_or_else(|| {
                AppError::new(
                    "source_changed",
                    "A matched download was removed after preview. Generate a new preview.",
                )
            })?;
            if let Some(known) = &task.media {
                if known.provider != saved.media.provider
                    || known.kind != saved.media.kind
                    || known.id != saved.media.id
                {
                    return Err(AppError::new("source_changed", "A matched download's media identity changed after preview. Generate a new preview."));
                }
                if !known.same_episode_order(&saved.media)
                    || known
                        .episode_order_revision
                        .as_ref()
                        .is_some_and(|revision| {
                            saved.media.episode_order_revision.as_ref() != Some(revision)
                        })
                {
                    return Err(AppError::new("episode_group_changed", "A matched download's episode ordering changed after preview. Generate a new preview."));
                }
            }
        }
        Ok(())
    }
    pub(crate) async fn execute_organization_with_cancel(
        self: &Arc<Self>,
        plan_id: &str,
        flag: Option<Arc<AtomicBool>>,
    ) -> Result<Job> {
        self.execute_organization_authorized(plan_id, flag, false)
            .await
    }
    pub(crate) async fn execute_organization_authorized(
        self: &Arc<Self>,
        plan_id: &str,
        flag: Option<Arc<AtomicBool>>,
        intake_authorized: bool,
    ) -> Result<Job> {
        let permit = self
            .organization_gate
            .clone()
            .try_acquire_owned()
            .map_err(|_| AppError::new("busy", "Another organization is already running."))?;
        let saved: SavedPlan = self.db.get("plans", plan_id)?.ok_or_else(|| {
            AppError::new("not_found", "Preview expired. Generate a new preview.")
        })?;
        saved.media.require_tmdb()?;
        self.validate_plan_downloads(&saved)?;
        if saved.intake.is_some() && !intake_authorized {
            return Err(AppError::new(
                "intake_generic_execution",
                "Execute this organization through its confirmed intake entry.",
            ));
        }
        self.validate_intake_plan(&saved)?;
        if let Some(manifest) = &saved.torrent_manifest {
            let selected = Some(manifest.downloader_id.as_str());
            let connection = self.resolve_downloader(selected)?;
            let changed = || {
                AppError::new(
                    "torrent_files_changed",
                    "The torrent files changed. Create a new organization preview.",
                )
            };
            if connection.key()? != manifest.connection_key {
                return Err(changed());
            }
            let provider = self.downloader_connection(&connection).await?;
            let mut files = provider.content_files(&manifest.hash).await?;
            files.sort_unstable_by_key(|file| file.index);
            if crate::downloads::files::revision(&files) != manifest.revision {
                return Err(changed());
            }
            self.check_downloader(selected, &connection)?;
        }
        if saved.intake.is_none()
            && saved.organization_epoch != self.db.get::<String>("organization_epoch", "current")?
        {
            return Err(crate::downloads::settings::failure(
                "torrent_settings_changed",
            ));
        }
        if saved.plan.entries.iter().any(|e| e.collision) {
            return Err(AppError::new(
                "collision",
                "Resolve destination collisions and create a new preview.",
            ));
        }
        let job = self.job("organize", &saved.media.title)?;
        let cancelled = flag.unwrap_or_else(|| Arc::new(AtomicBool::new(false)));
        lock(&self.cancellations)?.insert(job.id.clone(), cancelled.clone());
        let engine = self.clone();
        let job_id = job.id.clone();
        let all_reused = saved.reused_files.len() == saved.plan.entries.len();
        let mut destinations = HashMap::<u32, (Media, Vec<String>)>::new();
        if !intake_authorized && !all_reused {
            for entry in saved
                .plan
                .entries
                .iter()
                .filter(|entry| entry.kind == OrganizationFileKind::Video)
            {
                let media = saved.entry_media(entry);
                destinations
                    .entry(media.id)
                    .or_insert_with(|| (media.clone(), Vec::new()))
                    .1
                    .push(entry.destination.clone());
            }
        }
        let result = tokio::task::spawn_blocking(move || -> Result<()> {
            let _permit = permit;
            // Serializes source/config edits with the filesystem effects of an accepted intake plan.
            let _intake = if saved.intake.is_some() {
                Some(lock(&engine.intake_config_gate)?)
            } else {
                None
            };
            engine.validate_intake_plan(&saved)?;
            engine.validate_plan_downloads(&saved)?;
            if let Some(snapshot) = &saved.plan.classification {
                crate::classification::validate_snapshot(snapshot, &saved.media)?;
            }
            for identity in saved.movie_identities.values() {
                identity.media.require_tmdb()?;
                if let Some(snapshot) = &identity.classification {
                    crate::classification::validate_snapshot(snapshot, &identity.media)?;
                }
            }
            if let Some(task) = engine.completed_download_for_plan(&saved)? {
                engine.validate_completed_download_plan(&task, &saved)?;
            } else if !saved.movie_identities.is_empty() || saved.identified_tv.is_some() || !saved.tv_sidecars.is_empty() {
                for task_id in &saved.download_task_ids {
                    let task: DownloadTask = engine.db.get("download_tasks", task_id)?.ok_or_else(|| {
                        AppError::new("source_changed", "The download changed after preview.")
                    })?;
                    engine.verify_postprocess_scope(&task, &saved)?;
                }
            }
            organize::validate_entries(&saved.plan)?;
            let exclusions = engine.transfer_exclusions()?;
            let words = crate::recognize::words::Words::from_snapshot(
                &saved
                    .recognition_rules
                    .clone()
                    .unwrap_or(RecognitionSnapshot {
                        version: 1,
                        words: vec![],
                        release_groups: vec![],
                    }),
            )?;
            // Revalidate the whole accepted set before publishing the first file.
            for entry in &saved.plan.entries {
                let source = Path::new(&entry.source);
                engine.validate_intake_plan_member(&saved, Some(source))?;
                engine.validate_plan_downloads(&saved)?;
                if organize::exclusions::blocked(&exclusions, &entry.source)? {
                    return Err(AppError::new("transfer_exclude_words", "An organization exclusion now matches this file. Preview the transfer again."));
                }
                if cancelled.load(Ordering::Relaxed) {
                    return Err(AppError::new("cancelled", "Organization cancelled."));
                }
                if crate::library::is_link(&std::fs::symlink_metadata(source)?)
                    || std::fs::metadata(source)?.len() as f64 != entry.size
                    || saved.source_signatures.get(&entry.source)
                        != Some(&organize::entry_signature(entry)?)
                {
                    return Err(AppError::new(
                        "source_changed",
                        "Source changed since preview; generate a new preview.",
                    ));
                }
                let destination = Path::new(&entry.destination);
                let key = format!("{}:{}", saved.plan.id, entry.destination);
                if let Some(record) = saved.reused_files.get(&entry.destination) {
                    organize::download_history::validate_reuse(&engine.db, &saved, entry, record)?;
                    continue;
                }
                if engine
                    .db
                    .get::<bool>("organized_files", &key)?
                    .unwrap_or(false)
                {
                    if std::fs::symlink_metadata(destination)
                        .is_ok_and(|m| !crate::library::is_link(&m) && m.is_file())
                        && organize::same_contents(source, destination)?
                    {
                        continue;
                    }
                    return Err(AppError::new(
                        "destination_changed",
                        "A previously organized file changed.",
                    ));
                }
                if std::fs::symlink_metadata(destination).is_ok() {
                    return Err(AppError::new(
                        "collision",
                        "Destination already exists; no files were overwritten.",
                    ));
                }
            }
            engine.validate_intake_plan(&saved)?;
            engine.validate_plan_downloads(&saved)?;
            std::fs::create_dir_all(&saved.library_root)?;
            for entry in &saved.plan.entries {
                let source = Path::new(&entry.source);
                let identity = saved.movie_identity(entry);
                let media = saved.entry_media(entry);
                let collection_member = identity.is_some() && media.id != saved.media.id;
                engine.validate_intake_plan_member(&saved, Some(source))?;
                engine.validate_plan_downloads(&saved)?;
                if cancelled.load(Ordering::Relaxed) {
                    return Err(AppError::new(
                        "cancelled",
                        "Organization cancelled. Completed files are preserved.",
                    ));
                }
                if crate::library::is_link(&std::fs::symlink_metadata(source)?)
                    || std::fs::metadata(source)?.len() as f64 != entry.size
                    || saved.source_signatures.get(&entry.source)
                        != Some(&organize::entry_signature(entry)?)
                {
                    return Err(AppError::new(
                        "source_changed",
                        "Source changed since preview; generate a new preview.",
                    ));
                }
                let destination = Path::new(&entry.destination);
                engine.validate_intake_plan(&saved)?;
                organize::prepare_parent(Path::new(&saved.library_root), destination)?;
                let key = format!("{}:{}", saved.plan.id, entry.destination);
                if let Some(record) = saved.reused_files.get(&entry.destination) {
                    organize::download_history::validate_reuse(&engine.db, &saved, entry, record)?;
                    engine.db.record_reused_download_file(
                        &key,
                        &entry.destination,
                        media,
                        record,
                        &saved.download_task_ids,
                        collection_member,
                    )?;
                    continue;
                }
                if engine
                    .db
                    .get::<bool>("organized_files", &key)?
                    .unwrap_or(false)
                {
                    if destination.exists() && organize::same_contents(source, destination)? {
                        continue;
                    }
                    return Err(AppError::new(
                        "destination_changed",
                        "A previously organized file changed.",
                    ));
                }
                engine.validate_intake_plan_member(&saved, Some(source))?;
                let source_revision = (!intake_authorized)
                    .then(|| crate::storage_browser::filesystem::signature(source).ok())
                    .flatten();
                organize::link_or_copy(source, destination)?;
                engine.validate_intake_plan_member(&saved, Some(source))?;
                let file = source_revision.and_then(|revision| {
                    organize::download_history::file_receipt(media, entry, &saved.source_signatures[&entry.source], &revision).ok()
                });
                if entry.kind != OrganizationFileKind::Video {
                    engine.db.record_organized_companion(&key, &entry.destination, file)?;
                    continue;
                }
                let item = LibraryItem {
                    location: saved.location.clone(),
                    classification: identity.map_or_else(|| saved.plan.classification.clone(), |identity| identity.classification.clone()),
                    id: id(),
                    media: media.clone(),
                    path: entry.destination.clone(),
                    added_at: now(),
                    availability: LibraryAvailability::Present,
                    checked_at: Some(now()),
                    recognition: Some(
                        saved
                            .recognition_overrides
                            .get(&entry.source)
                            .cloned()
                            .map(Ok)
                            .unwrap_or_else(|| {
                                words.recognize(organize::recognition_name(source))
                            })?,
                    ),
                };
                engine.db.record_organized_file(
                    &key,
                    &VideoOrganizationRecord {
                        item,
                        source: Some(entry.source.clone()),
                        storage_source: None,
                        moved_to: None,
                        storage_destination: None,
                    },
                    &saved.download_task_ids,
                    file,
                    collection_member,
                )?;
                engine.emit("library", &format!("Organized {}", media.title));
            }
            for task_id in &saved.download_task_ids {
                engine
                    .db
                    .update::<DownloadTask>("download_tasks", task_id, |task| {
                        if task.media.as_ref().is_some_and(|known| {
                            known.id == saved.media.id
                                && known.kind == saved.media.kind
                                && known.same_episode_order(&saved.media)
                                && known.episode_order_revision
                                    == saved.media.episode_order_revision
                        }) {
                            task.organized_at = Some(now());
                        }
                    })?;
            }
            engine.validate_intake_plan(&saved)?;
            engine.db.complete_organization(
                &job_id,
                &saved.plan,
                &saved.media.title,
                intake_authorized,
                !all_reused,
            )?;
            engine.validate_intake_plan(&saved)?;
            Ok(())
        })
        .await
        .map_err(|_| AppError::new("internal", "Organization task failed."))?;
        lock(&self.cancellations)?.remove(&job.id);
        let job = self.finish(job, &result)?;
        result?;
        if !destinations.is_empty() && self.has_media_servers()? {
            let refresh = destinations.into_values().collect::<Vec<_>>();
            if let Err(e) = self
                .refresh_libraries_for_paths(
                    &refresh
                        .iter()
                        .map(|(media, paths)| RefreshFiles {
                            media: Some(media),
                            paths: paths.clone(),
                            sidecars_updated: false,
                        })
                        .collect::<Vec<_>>(),
                )
                .await
            {
                self.notify_localized(
                    "warning",
                    &format!(
                        "Files organized, but media server refresh failed: {}",
                        e.message
                    ),
                    Some(LocalizedMessage::RefreshFailed {
                        code: e.code.clone(),
                        message: e.message.clone(),
                    }),
                )?;
            }
        }
        Ok(job)
    }
    pub fn cancel_job(&self, job_id: &str) -> Result<()> {
        if let Some(flag) = lock(&self.cancellations)?.get(job_id) {
            flag.store(true, Ordering::Relaxed);
            return Ok(());
        }
        Err(AppError::new(
            "not_cancellable",
            "This job is no longer running or does not support cancellation.",
        ))
    }
    pub fn subscriptions(&self) -> Result<Vec<Subscription>> {
        self.db.list("subscriptions")
    }
    pub fn save_subscription(&self, value: Subscription) -> Result<()> {
        self.save_subscription_revision(value, None)
    }
    pub(crate) fn save_subscription_revision(
        &self,
        value: Subscription,
        expected_revision: Option<&str>,
    ) -> Result<()> {
        automation::validate_subscription(&value)?;
        if value.enabled && value.downloader_id.is_some() {
            self.resolve_downloader(value.downloader_id.as_deref())?;
        }
        self.validate_category(value.category_id.as_deref(), &value.media.kind)?;
        self.release_rules(&value.quality.rule_groups)?;
        self.db.store_subscription(value, expected_revision)?;
        self.import_legacy_acquisitions()?;
        self.import_download_tasks()?;
        self.emit("subscriptions", "Subscription saved");
        Ok(())
    }
    pub fn delete_subscription(&self, id: &str) -> Result<()> {
        self.db.remove_subscription(id)?;
        self.emit("subscriptions", "Subscription deleted");
        Ok(())
    }
    pub async fn refresh_library(&self) -> Result<()> {
        self.refresh_media_servers(None).await
    }

    pub(crate) async fn refresh_libraries_for_paths(
        &self,
        paths: &[RefreshFiles<'_>],
    ) -> Result<()> {
        self.refresh_media_servers(Some(paths)).await
    }

    async fn refresh_media_servers(&self, destinations: Option<&[RefreshFiles<'_>]>) -> Result<()> {
        let targets = self.server_targets(false)?;
        if targets.is_empty() {
            return Err(AppError::new(
                "configuration",
                "Configure a media server in Settings.",
            ));
        }
        let count = targets.len();
        let mut failures = Vec::new();
        for target in targets {
            let result = match destinations {
                Some(paths) => self.refresh_server_for_paths(&target, paths).await,
                None => self.refresh_server_library_on(&target).await,
            };
            match result {
                Err(error) => failures.push(error),
                Ok(()) if destinations.is_some() => self.emit("library", "Media server refreshed"),
                Ok(()) => {}
            }
        }
        if count == 1 {
            if let Some(error) = failures.pop() {
                return Err(error);
            }
        } else if !failures.is_empty() {
            return Err(AppError::new("server_refresh_partial", "Some media servers could not be refreshed. Test their connections in Settings; other servers were still attempted."));
        }
        Ok(())
    }
    pub fn dashboard(&self) -> Result<Dashboard> {
        let jobs: Vec<Job> = self.db.list("jobs")?;
        Ok(Dashboard {
            subscriptions: self.subscriptions()?.len() as u32,
            library_items: self.db.list::<LibraryItem>("library")?.len() as u32,
            active_jobs: jobs
                .iter()
                .filter(|j| matches!(j.state.as_str(), "queued" | "running"))
                .count() as u32,
            recent_jobs: jobs.into_iter().take(12).collect(),
        })
    }
    pub fn plugins(&self) -> Result<Vec<PluginManifest>> {
        Ok(self
            .plugin_catalog()?
            .into_iter()
            .filter(|plugin| plugin.enabled && plugin.error_code.is_none())
            .filter_map(|plugin| plugin.manifest)
            .collect())
    }
    pub async fn invoke_plugin(
        self: &Arc<Self>,
        plugin_id: &str,
        method: &str,
        params: serde_json::Value,
    ) -> Result<serde_json::Value> {
        let _permit = self
            .plugin_execution_gate
            .acquire()
            .await
            .map_err(|_| AppError::new("plugin_io", "Plugin host unavailable."))?;
        let _guard = self.plugin_gate.read().await;
        let (root, plugin) = self.resolve_plugin(plugin_id)?;
        let data = self.root.join("plugin-data").join(plugin_id);
        std::fs::create_dir_all(&data)?;
        let context = self.plugin_invocation_context(&plugin)?;
        if plugin.uses_session() {
            return self
                .invoke_plugin_session(PluginSessionCall {
                    root: &root,
                    plugin: &plugin,
                    method,
                    params,
                    data: &data,
                    context,
                })
                .await;
        }
        plugins::invoke_with_context(&root, &plugin, method, params, Some(&data), context).await
    }
    pub(crate) async fn invoke_plugin_session(
        self: &Arc<Self>,
        call: PluginSessionCall<'_>,
    ) -> Result<serde_json::Value> {
        let PluginSessionCall {
            root,
            plugin,
            method,
            params,
            data,
            context,
        } = call;
        let plugin_id = plugin.id.as_str();
        let limits = plugin.limits();
        let timeout = std::time::Duration::from_secs(limits.call_seconds.max(1) as u64);
        let existing = self.plugin_sessions.lock().await.get(plugin_id).cloned();
        let session = match existing {
            Some(session) => session,
            None => {
                let directory = std::fs::canonicalize(root.join(&plugin.id))?;
                let interpreter = self.settings()?.plugin_python_path;
                let interpreter =
                    (!interpreter.trim().is_empty()).then(|| std::path::PathBuf::from(interpreter));
                let command = plugins::plugin_command(&directory, plugin, interpreter.as_deref())?;
                let policy = plugins::PluginPolicy::from_manifest(plugin);
                let caller = self.plugin_reverse_caller(plugin_id, policy.clone());
                let session = Arc::new(
                    plugins::Session::open(
                        command,
                        &directory,
                        data,
                        plugins::SessionConfig {
                            plugin_id: plugin.id.clone(),
                            instance_id: plugin.id.clone(),
                            language: context["language"].as_str().unwrap_or("en").to_string(),
                            configuration: context["configuration"].clone(),
                            limits,
                            policy,
                            caller,
                        },
                    )
                    .await?,
                );
                self.plugin_sessions
                    .lock()
                    .await
                    .insert(plugin_id.to_string(), session.clone());
                session
            }
        };
        let declared = session.methods();
        if !declared.is_empty() && !declared.iter().any(|name| name == method) {
            return Err(AppError::new(
                "plugin_capability",
                "Plugin does not declare this capability.",
            ));
        }
        let result = session.call(method, params, timeout).await;
        if result.is_ok() && method == "plugin.init" {
            // An explicit lifecycle call from the UI/CLI is equivalent to the
            // daemon worker's initialization. Do not run it again on the next
            // service/event poll while this session remains alive.
            if self.plugin_sessions.lock().await.contains_key(plugin_id) {
                self.plugin_initialized
                    .lock()
                    .await
                    .insert(plugin_id.to_owned());
            }
        }
        if result.is_err() {
            self.plugin_sessions.lock().await.remove(plugin_id);
            // A failed call tears down the process-backed session.  Do not
            // leave the lifecycle marker behind: the next daemon-owned
            // service/event call must create a fresh session and run
            // `plugin.init` again before invoking any plugin hook.
            self.plugin_initialized.lock().await.remove(plugin_id);
        }
        result
    }
    /// Drop a live session after a lifecycle or configuration change.
    pub(crate) async fn close_plugin_session(&self, plugin_id: &str) {
        self.plugin_initialized.lock().await.remove(plugin_id);
        if let Some(session) = self.plugin_sessions.lock().await.remove(plugin_id) {
            tokio::spawn(async move { session.shutdown().await });
        }
    }

    /// Initialize a Python compatibility plugin before daemon-owned work.
    ///
    /// Interactive callers may invoke `plugin.init` explicitly; this helper is
    /// used by background workers so a headless daemon initializes the plugin
    /// before daemon-owned work. A daemon-wide permit
    /// serializes concurrent worker wakeups and the marker is cleared whenever
    /// the session is closed by a lifecycle/configuration change.
    pub(crate) async fn ensure_python_plugin_initialized(
        self: &Arc<Self>,
        plugin_id: &str,
    ) -> Result<()> {
        let _permit = self
            .plugin_initialization_gate
            .acquire()
            .await
            .map_err(|_| AppError::new("plugin_io", "Plugin initialization is unavailable."))?;
        {
            let initialized = self.plugin_initialized.lock().await;
            if initialized.contains(plugin_id) {
                return Ok(());
            }
        }
        let info = self
            .plugin_catalog()?
            .into_iter()
            .find(|info| info.id == plugin_id)
            .filter(|info| info.enabled && info.error_code.is_none());
        let Some(info) = info else {
            // Event delivery performs its normal revision/state validation
            // after this lifecycle preflight. A removed or disabled plugin
            // therefore remains eligible for the existing review path rather
            // than being stranded in the queued state here.
            return Ok(());
        };
        let Some(manifest) = info.manifest.as_ref() else {
            return Ok(());
        };
        if manifest
            .runtime
            .as_ref()
            .is_none_or(|runtime| runtime.kind != crate::models::PluginRuntimeKind::Python)
        {
            return Ok(());
        }
        let context = self.plugin_invocation_context(manifest)?;
        self.invoke_plugin(
            plugin_id,
            "plugin.init",
            serde_json::json!({"config": context["configuration"].clone()}),
        )
        .await?;
        self.plugin_initialized
            .lock()
            .await
            .insert(plugin_id.to_owned());
        Ok(())
    }
    /// Reverse calls from a plugin session are authorized per installation and
    /// attributed to that installation in diagnostics.
    fn plugin_reverse_caller(
        self: &Arc<Self>,
        plugin_id: &str,
        policy: plugins::PluginPolicy,
    ) -> plugins::ReverseCaller {
        let engine = self.clone();
        let attribution = format!("plugin:{plugin_id}");
        let plugin_id = plugin_id.to_string();
        std::sync::Arc::new(move |operation, arguments| {
            let engine = engine.clone();
            let attribution = attribution.clone();
            let policy = policy.clone();
            let plugin_id = plugin_id.clone();
            Box::pin(async move {
                if operation == "plugin_notify" {
                    let title = arguments
                        .get("title")
                        .and_then(Value::as_str)
                        .filter(|value| !value.trim().is_empty() && value.len() <= 200)
                        .ok_or_else(|| {
                            AppError::new(
                                "plugin_notification",
                                "Plugin notifications need a title of at most 200 characters.",
                            )
                        })?;
                    let text = arguments
                        .get("text")
                        .and_then(Value::as_str)
                        .filter(|value| !value.trim().is_empty() && value.len() <= 4000)
                        .ok_or_else(|| {
                            AppError::new(
                                "plugin_notification",
                                "Plugin notifications need text of at most 4,000 characters.",
                            )
                        })?;
                    engine.notify("info", &format!("{title}: {text}"))?;
                    return Ok(Value::Null);
                }
                if operation == "plugin_publish" {
                    let event = arguments
                        .get("event")
                        .and_then(Value::as_str)
                        .filter(|value| !value.trim().is_empty() && value.len() <= 128)
                        .ok_or_else(|| {
                            AppError::new(
                                "plugin_event",
                                "Plugin events need a non-empty name of at most 128 characters.",
                            )
                        })?;
                    let data = arguments.get("data").cloned().unwrap_or(Value::Null);
                    if serde_json::to_vec(&data)?.len() > 65_536 {
                        return Err(AppError::new(
                            "plugin_event",
                            "Plugin event data exceeds 64 KiB.",
                        ));
                    }
                    engine.emit("plugins", &format!("{plugin_id} published {event}"));
                    return Ok(Value::Null);
                }
                if !policy.allows(&operation) {
                    return Err(AppError::new(
                        "plugin_permission",
                        "The plugin is not authorized to call this operation.",
                    ));
                }
                tracing::debug!(plugin = %attribution, operation = %operation, "Plugin reverse call");
                match operation.as_str() {
                    "plugin_data_get" => {
                        return plugins::storage::get(&engine.db, &plugin_id, &arguments)
                    }
                    "plugin_data_save" => {
                        return plugins::storage::save(&engine.db, &plugin_id, &arguments)
                    }
                    "plugin_data_del" => {
                        return plugins::storage::delete(&engine.db, &plugin_id, &arguments)
                    }
                    "system_config_get" => {
                        return plugins::system_config::get(&engine.db, &plugin_id, &arguments)
                    }
                    "system_config_set" => {
                        return plugins::system_config::set(&engine.db, &plugin_id, &arguments)
                    }
                    "system_config_delete" => {
                        return plugins::system_config::delete(&engine.db, &plugin_id, &arguments)
                    }
                    // Configuration is installation-scoped. Do not let a
                    // compatibility plugin substitute another plugin's ID in
                    // the generic command payload, even when it has the
                    // explicit configuration capability.
                    "plugin_configuration" => {
                        return engine.plugin_configuration_from_session(&plugin_id)
                    }
                    "save_plugin_configuration" => {
                        return engine
                            .save_plugin_configuration_from_session(&plugin_id, &arguments);
                    }
                    _ => {}
                }
                let command = crate::operations::deserialize(&operation, &arguments)?;
                engine.execute(command).await
            })
                as std::pin::Pin<
                    Box<dyn std::future::Future<Output = Result<serde_json::Value>> + Send>,
                >
        })
    }
    pub async fn run_scheduler(self: Arc<Self>) {
        if let Err(error) = self.resume_subscription_searches().await {
            tracing::warn!(code=%error.code, "Subscription search resume failed");
        }
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(60));
        loop {
            interval.tick().await;
            if let Err(error) = self.arm_subscription_search_resume() {
                tracing::warn!(code=%error.code, "Deferred subscription search resume could not be armed");
            } else if let Err(error) = self.resume_subscription_searches().await {
                tracing::warn!(code=%error.code, "Deferred subscription search resume failed");
            }
            if let Err(e) = self.schedule_database_backup(chrono::Utc::now()) {
                tracing::warn!(code=%e.code,"Database backup scheduling failed");
            }
            if let Err(e) = self.schedule_cookiecloud() {
                tracing::warn!(code=%e.code,"CookieCloud synchronization could not start");
            }
            if let Err(e) = self.schedule_site_statistics() {
                tracing::warn!(code=%e.code,"Site statistics refresh could not start");
            }
            if let Err(e) = self.process_site_message_receipts().await {
                tracing::warn!(code=%e.code,"Site message read receipts deferred");
            }
            if let Err(e) = self.schedule_server_sync() {
                tracing::warn!(code=%e.code,"Media server synchronization could not start");
            }
            if let Err(e) = self.reconcile_downloads().await {
                tracing::warn!(code=%e.code,"Downloader reconciliation failed");
            }
            if let Err(e) = self.schedule_postprocessing() {
                tracing::warn!(code=%e.code,"Post-processing scheduling failed");
            }
            let engine = self.clone();
            match tokio::task::spawn_blocking(move || {
                engine.reconcile_music_subscription_completions()
            })
            .await
            {
                Ok(Ok(_)) => (),
                Ok(Err(error)) => {
                    tracing::warn!(code=%error.code,"Music subscription completion cycle deferred")
                }
                Err(error) => tracing::warn!(%error,"Music subscription completion worker failed"),
            }
            if let Err(e) = self.schedule_workflows(chrono::Utc::now()).await {
                tracing::warn!(code=%e.code,"Workflow scheduling failed");
            }
            if let Err(e) = self.run_subscription_metadata().await {
                tracing::warn!(code=%e.code,"Subscription metadata cycle failed");
            }
            if let Err(e) = self
                .refresh_followed_community_subscriptions_scheduled()
                .await
            {
                tracing::warn!(code=%e.code,"Followed community subscription refresh failed");
            }
            if let Err(e) = self.run_subscriptions(false).await {
                tracing::warn!(code=%e.code,"Scheduler cycle failed");
            }
            if let Err(e) = self.run_music_subscriptions(false).await {
                tracing::warn!(code=%e.code,"Music subscription cycle failed");
            }
            if let Err(e) = self.run_music_recording_subscriptions(false).await {
                tracing::warn!(code=%e.code,"Recording subscription cycle failed");
            }
            if let Err(e) = self.run_rss(false).await {
                tracing::warn!(code=%e.code,"RSS cycle failed");
            }
            if let Err(e) = self.reconcile_subscription_completions().await {
                tracing::warn!(code=%e.code,"Subscription completion cycle deferred");
            }
            if let Err(e) = self.reconcile_music_recording_subscription_completions() {
                tracing::warn!(code=%e.code,"Recording subscription completion cycle deferred");
            }
        }
    }
}
