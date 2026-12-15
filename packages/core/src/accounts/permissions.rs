use super::{Access, Principal, Role};

impl Principal {
    pub(crate) fn permits_operation(&self, name: &str) -> bool {
        let scope = match &self.token.access {
            Access::Desktop => true,
            Access::Rest { operations } => operations.contains(name),
            Access::Mcp { .. } => false,
        };
        scope && self.account.role.permits_operation(name)
    }

    pub(crate) fn permits_tool(&self, tool: &crate::tools::ServiceTool) -> bool {
        let Access::Mcp { tools } = &self.token.access else {
            return false;
        };
        if !tools.contains(&tool.name) {
            return false;
        }
        if let Some(operation) = tool.name.strip_prefix("mpc_") {
            return self.account.role.permits_operation(operation);
        }
        tool.read_only || self.account.role != Role::Viewer
    }
}

impl Role {
    fn permits_operation(self, name: &str) -> bool {
        if crate::operations::find(name).is_none() {
            return false;
        }
        // These commands change how clients authenticate or allow an operator to
        // dispatch a different command under the daemon's own authority.
        if matches!(name, "call_service_tool" | "review_agent_tool") {
            return false;
        }
        if matches!(self, Self::Admin | Self::SuperAdmin) {
            return true;
        }
        if matches!(
            name,
            "get_settings"
                | "dashboard"
                | "system_summary"
                | "system_activity"
                | "discover"
                | "browse"
                | "genres"
                | "catalog_options"
                | "catalog_keywords"
                | "media_details"
                | "media_season"
                | "media_episode_groups"
                | "media_episode_group"
                | "search_people"
                | "person_details"
                | "search_collections"
                | "collection_details"
                | "music_explore"
                | "music_search"
                | "music_album"
                | "music_album_edition"
                | "music_album_releases"
                | "music_artist"
                | "music_artist_albums"
                | "music_recordings"
                | "music_recording"
                | "music_recording_releases"
                | "library"
                | "library_inventory"
                | "music_library"
                | "music_library_groups"
                | "subscriptions"
                | "subscription_progress"
                | "subscription_activity"
                | "subscription_calendar"
                | "subscription_history"
                | "music_subscriptions"
                | "music_recording_subscriptions"
                | "download_history"
                | "jobs"
                | "notification_deliveries"
                | "notifications"
        ) {
            return true;
        }
        self == Self::Operator
            && matches!(
                name,
                "search"
                    | "search_resources"
                    | "search_resources_with_query"
                    | "search_resources_progressively"
                    | "downloads"
                    | "downloads_on"
                    | "download_destination"
                    | "submit"
                    | "submit_on"
                    | "submit_reviewed"
                    | "control_download"
                    | "control_download_on"
                    | "batch_control_downloads"
                    | "control_download_queue"
                    | "cancel_job"
                    | "save_subscription"
                    | "set_subscriptions_enabled"
                    | "start_subscription_search"
                    | "run_subscriptions"
                    | "scan_library"
                    | "scan_music_library"
            )
    }
}
