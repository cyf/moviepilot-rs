use super::MusicSubscriptionQuality;
use crate::{
    models::{SubscriptionSource, SubscriptionSourcePolicy, TextMatchMode},
    music::{
        acquisition::{MusicAcquisitionTarget, MusicAudioPolicy},
        coverage::MusicAlbumCoverage,
    },
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum MusicServerPolicy {
    #[default]
    Ignore,
    Album,
    Edition,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct MusicSubscriptionConfig {
    pub enabled: bool,
    /// Empty uses the selected edition's artist and title.
    pub query: String,
    pub source: SubscriptionSource,
    pub source_policy: SubscriptionSourcePolicy,
    pub interval_minutes: Option<u32>,
    pub audio_policy: MusicAudioPolicy,
    pub allow_upgrades: bool,
    /// The pinned 0–100 audio score, not a quality-tier ordinal.
    pub upgrade_until_score: Option<u32>,
    pub min_seeders: u32,
    pub required: String,
    pub excluded: String,
    pub text_match_mode: TextMatchMode,
    pub downloader_id: Option<String>,
    pub download_directory: Option<String>,
    /// Missing legacy policies retain verified-local-only behavior.
    #[ts(optional = nullable)]
    pub server_policy: Option<MusicServerPolicy>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicSubscriptionRequest {
    pub id: Option<String>,
    pub expected_revision: Option<String>,
    pub target_id: String,
    pub config: MusicSubscriptionConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicSubscription {
    pub id: String,
    pub revision: String,
    pub target: MusicAcquisitionTarget,
    pub config: MusicSubscriptionConfig,
    pub created_at: String,
    pub last_run: Option<String>,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum MusicSubscriptionState {
    Paused,
    Searching,
    Downloading,
    Review,
    Upgrading,
    Complete,
    Available,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicSubscriptionProgress {
    pub subscription_id: String,
    pub revision: String,
    pub state: MusicSubscriptionState,
    pub coverage: Option<MusicAlbumCoverage>,
    pub quality: Option<MusicSubscriptionQuality>,
    pub active_task_ids: Vec<String>,
    pub active_job_id: Option<String>,
    pub error_code: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub server_presence: Option<crate::media_server::music::MusicServerPresence>,
}

/// Remote availability never establishes verified local files or measured quality.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum MusicSubscriptionCompletionBasis {
    VerifiedLocal,
    MediaServer,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicSubscriptionHistory {
    pub id: String,
    pub revision: String,
    /// Frozen configuration and exact catalog edition at completion.
    pub subscription: MusicSubscription,
    pub progress: MusicSubscriptionProgress,
    pub basis: MusicSubscriptionCompletionBasis,
    pub completed_at: String,
    /// Most recent resubscription; the original completion snapshot stays intact.
    pub restored_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicSubscriptionHistoryRequest {
    pub page: u32,
    pub query: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicSubscriptionHistoryPage {
    pub items: Vec<MusicSubscriptionHistory>,
    pub total: u32,
    pub page: u32,
    pub pages: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum MusicSubscriptionTrigger {
    Manual,
    Scheduled,
    Batch,
    Rss,
    Refresh,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum MusicSubscriptionRunState {
    Queued,
    Running,
    Completed,
    Failed,
    Cancelled,
    Interrupted,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicSubscriptionRun {
    pub id: String,
    pub subscription_id: String,
    pub revision: String,
    pub trigger: MusicSubscriptionTrigger,
    pub state: MusicSubscriptionRunState,
    /// Immutable configuration accepted for this execution.
    pub subscription: MusicSubscription,
    pub created_at: String,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub search_id: Option<String>,
    pub considered: u32,
    pub baseline_fingerprint: Option<String>,
    pub baseline_highest_score: Option<u32>,
    pub upgrade: bool,
    /// Attempts are associated before external submission, including uncertain
    /// or failed outcomes. Read each download task for its current state.
    pub submitted_task_ids: Vec<String>,
    pub error_code: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicSubscriptionRunPage {
    pub items: Vec<MusicSubscriptionRun>,
    pub page: u32,
    pub pages: u32,
    pub total: u32,
}
