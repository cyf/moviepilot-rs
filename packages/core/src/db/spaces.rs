//! Named keyspaces for independent data domains.
use super::codec;
use crate::Result;
use fjall::{KeyspaceCreateOptions, OptimisticTxDatabase, OptimisticTxKeyspace};

#[derive(Clone)]
pub(crate) struct Keyspaces {
    pub meta: OptimisticTxKeyspace,
    pub claims: OptimisticTxKeyspace,
    pub idx: OptimisticTxKeyspace,
    pub events: OptimisticTxKeyspace,
    pub settings: OptimisticTxKeyspace,
    pub catalog: OptimisticTxKeyspace,
    pub jobs: OptimisticTxKeyspace,
    pub downloads: OptimisticTxKeyspace,
    pub library: OptimisticTxKeyspace,
    pub integrations: OptimisticTxKeyspace,
    pub music: OptimisticTxKeyspace,
    pub plugins: OptimisticTxKeyspace,
    pub messaging: OptimisticTxKeyspace,
    pub workflows: OptimisticTxKeyspace,
}

impl Keyspaces {
    pub fn open(db: &OptimisticTxDatabase) -> Result<Self> {
        let open = |name: &str| {
            db.keyspace(name, KeyspaceCreateOptions::default)
                .map_err(codec::map_err)
        };
        Ok(Self {
            meta: open("meta")?,
            claims: open("claims")?,
            idx: open("idx")?,
            events: open("events")?,
            settings: open("settings")?,
            catalog: open("catalog")?,
            jobs: open("jobs")?,
            downloads: open("downloads")?,
            library: open("library")?,
            integrations: open("integrations")?,
            music: open("music")?,
            plugins: open("plugins")?,
            messaging: open("messaging")?,
            workflows: open("workflows")?,
        })
    }

    pub fn for_collection(&self, collection: &str) -> &OptimisticTxKeyspace {
        match collection {
            "settings"
            | "compat_user_preferences"
            | "database_backup"
            | "episode_format_rules"
            | "organization_settings"
            | "recommendation_settings" => &self.settings,
            "subscriptions"
            | "subscription_order"
            | "community"
            | "subscription_acquisitions"
            | "subscription_history"
            | "subscription_season_follows"
            | "subscription_metadata"
            | "subscription_calendar"
            | "subscription_search_batches"
            | "rss_feeds"
            | "rss_cleanup"
            | "rss_credentials"
            | "site_rss"
            | "site_rss_results"
            | "release_rules"
            | "classification"
            | "classification_history"
            | "episode_orders"
            | "workflow_classification" => &self.catalog,
            "jobs" | "job_results" | "download_monitor" => &self.jobs,
            "download_tasks"
            | "download_removals"
            | "torrent_settings"
            | "organization_epoch"
            | "downloader_connections"
            | "downloader_credentials"
            | "downloader_default"
            | "organized_files"
            | "organized_download_files"
            | "storage_transfer_destinations"
            | "hidden_transfer_history"
            | "hidden_download_history" => &self.downloads,
            "library"
            | "library_files"
            | "library_scan"
            | "remote_library_inventory"
            | "storage_organized_videos"
            | "remote_library_watch"
            | "library_match_plans"
            | "library_match_results"
            | "library_classification_plans"
            | "library_classification_results"
            | "scrape_plans"
            | "scrape_batches"
            | "scrape_artifacts"
            | "scrape_history"
            | "intake_entries"
            | "intake_sources"
            | "intake_organized" => &self.library,
            c if c.starts_with("music_") => &self.music,
            c if c.starts_with("telegram_") => &self.messaging,
            c if c.starts_with("plugin_") || c.starts_with("plugin_data:") => &self.plugins,
            c if c.starts_with("workflow_") || c == "workflows" => &self.workflows,
            "sites"
            | "cookiecloud"
            | "cookiecloud_cleanup"
            | "cookiecloud_results"
            | "site_statistics"
            | "site_access_statistics"
            | "site_statistics_policy"
            | "site_account_history"
            | "site_message_receipts"
            | "webhooks"
            | "media_server_connections"
            | "media_server_callbacks"
            | "server_credentials"
            | "server_items"
            | "notification_channels"
            | "notification_deliveries"
            | "notification_inbound"
            | "notifications"
            | "storage_connections"
            | "storage_credentials"
            | "storage_deletions"
            | "storage_transfers"
            | "storage_exports"
            | "storage_export_requests"
            | "mcp"
            | "mcp_clients"
            | "model_providers"
            | "agent_sessions"
            | "service_tool_calls"
            | "postprocess"
            | "postprocess_plans"
            | "callback_receipts"
            | "callback_body_hashes"
            | "callback_inputs"
            | "music_recognition_cache" => {
                if collection.starts_with("music_") {
                    &self.music
                } else {
                    &self.integrations
                }
            }
            _ => &self.integrations,
        }
    }
}
