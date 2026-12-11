use crate::music::{
    download::MusicDownloadSource, organization::DEFAULT_MUSIC_NAMING_TEMPLATE,
    tagging::MusicTagPolicy,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct MusicProcessingPolicy {
    pub enabled: bool,
    pub source_roots: Vec<String>,
    pub destination_root: String,
    pub template: String,
    pub include_companions: bool,
    pub tag_policy: MusicTagPolicy,
    pub refresh_media_servers: bool,
}

impl Default for MusicProcessingPolicy {
    fn default() -> Self {
        Self {
            enabled: false,
            source_roots: Vec::new(),
            destination_root: String::new(),
            template: DEFAULT_MUSIC_NAMING_TEMPLATE.into(),
            include_companions: true,
            tag_policy: MusicTagPolicy::Skip,
            refresh_media_servers: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicProcessingSettings {
    pub revision: String,
    pub policy: MusicProcessingPolicy,
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum MusicProcessingState {
    Queued,
    Running,
    Review,
    Completed,
    Skipped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum MusicProcessingPhase {
    Scan,
    Recognition,
    Organization,
    Tags,
    Refresh,
    Complete,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicProcessingTask {
    pub task_id: String,
    pub revision: String,
    pub title: String,
    pub target_id: String,
    pub state: MusicProcessingState,
    pub phase: MusicProcessingPhase,
    pub policy: MusicProcessingPolicy,
    pub policy_revision: String,
    pub source: Option<MusicDownloadSource>,
    pub scan_job_id: Option<String>,
    pub recognition_run_id: Option<String>,
    pub organization_plan_id: Option<String>,
    pub tagging_plan_ids: Vec<String>,
    pub destination_ids: Vec<String>,
    pub job_id: Option<String>,
    pub error_code: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicProcessingPage {
    pub items: Vec<MusicProcessingTask>,
    pub page: u32,
    pub pages: u32,
    pub total: u32,
}
