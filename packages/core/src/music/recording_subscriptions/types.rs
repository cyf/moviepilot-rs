use crate::{
    models::{DownloadTask, SubscriptionSource, SubscriptionSourcePolicy, TextMatchMode},
    music::{
        acquisition::MusicAudioPolicy,
        recording_acquisition::{MusicRecordingAcquisitionTarget, MusicRecordingResourceReview},
        subscriptions::{MusicSubscriptionRunState, MusicSubscriptionTrigger},
    },
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct MusicRecordingSubscriptionConfig {
    pub enabled: bool,
    pub query: String,
    pub source: SubscriptionSource,
    pub source_policy: SubscriptionSourcePolicy,
    pub interval_minutes: Option<u32>,
    pub audio_policy: MusicAudioPolicy,
    pub allow_upgrades: bool,
    /// Accepted listing claim score (0–100), separate from measured audio quality.
    pub upgrade_until_score: Option<u32>,
    pub min_seeders: u32,
    pub required: String,
    pub excluded: String,
    pub text_match_mode: TextMatchMode,
    pub downloader_id: Option<String>,
    pub download_directory: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicRecordingSubscriptionRequest {
    pub id: Option<String>,
    pub expected_revision: Option<String>,
    pub target_id: String,
    pub config: MusicRecordingSubscriptionConfig,
}

/// Downloader acceptance establishes neither local files nor measured audio quality.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicRecordingDownloadAcceptance {
    pub task: DownloadTask,
    pub review: MusicRecordingResourceReview,
    pub accepted_at: String,
    pub listing_score: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicRecordingSubscription {
    pub id: String,
    pub revision: String,
    /// A new activation prevents prior archived attempts completing restoration.
    pub activation: String,
    pub target: MusicRecordingAcquisitionTarget,
    pub config: MusicRecordingSubscriptionConfig,
    pub created_at: String,
    pub last_run: Option<String>,
    pub last_error: Option<String>,
    pub best_accepted: Option<MusicRecordingDownloadAcceptance>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum MusicRecordingSubscriptionState {
    Paused,
    Searching,
    Downloading,
    Review,
    Upgrading,
    Complete,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicRecordingSubscriptionProgress {
    pub subscription_id: String,
    pub revision: String,
    pub activation: String,
    pub state: MusicRecordingSubscriptionState,
    pub best_accepted: Option<MusicRecordingDownloadAcceptance>,
    pub active_task_ids: Vec<String>,
    pub active_job_id: Option<String>,
    pub error_code: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicRecordingSubscriptionRun {
    pub id: String,
    pub subscription_id: String,
    pub revision: String,
    pub activation: String,
    pub trigger: MusicSubscriptionTrigger,
    pub state: MusicSubscriptionRunState,
    pub subscription: MusicRecordingSubscription,
    pub created_at: String,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub search_id: Option<String>,
    pub considered: u32,
    pub baseline_listing_score: Option<u32>,
    pub baseline_acceptance_fingerprint: Option<String>,
    pub submitted_task_ids: Vec<String>,
    pub error_code: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicRecordingSubscriptionRunPage {
    pub items: Vec<MusicRecordingSubscriptionRun>,
    pub page: u32,
    pub pages: u32,
    pub total: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum MusicRecordingSubscriptionCompletionBasis {
    DownloadAccepted,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicRecordingSubscriptionHistory {
    pub id: String,
    pub revision: String,
    pub subscription: MusicRecordingSubscription,
    pub acceptance: MusicRecordingDownloadAcceptance,
    pub basis: MusicRecordingSubscriptionCompletionBasis,
    pub completed_at: String,
    pub restored_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicRecordingSubscriptionHistoryPage {
    pub items: Vec<MusicRecordingSubscriptionHistory>,
    pub total: u32,
    pub page: u32,
    pub pages: u32,
}
