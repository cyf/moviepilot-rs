use crate::models::Job;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum MusicTagPolicy {
    Skip,
    #[default]
    MissingOnly,
    Overwrite,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum MusicTaggingCoverSource {
    #[default]
    Local,
    Release,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum MusicTaggingState {
    Preview,
    Running,
    Completed,
    ReviewRequired,
    Cancelled,
    Failed,
    Discarded,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum MusicTaggingEntryState {
    Planned,
    Noop,
    Staged,
    Replacing,
    Completed,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicTaggingDestination {
    pub id: String,
    pub file_id: String,
    pub path: String,
    pub release_id: String,
    pub binding_revision: String,
    pub generation: String,
    pub organized_at: String,
    pub cover_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicTaggingDestinationPage {
    pub items: Vec<MusicTaggingDestination>,
    pub page: u32,
    pub pages: u32,
    pub total: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicTagChange {
    /// Stable field name; clients may localize it without parsing tag formats.
    pub field: String,
    pub before: Vec<String>,
    pub after: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicTagCoverChange {
    pub before_count: u32,
    pub after_count: u32,
    /// SHA-256 of the frozen, validated image, never an unfetched remote URL.
    pub digest: Option<String>,
    pub replaces_all: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicTaggingEntry {
    pub id: String,
    pub destination_id: String,
    pub path: String,
    pub generation: String,
    pub binding: crate::music::recognition::MusicFileBinding,
    pub changes: Vec<MusicTagChange>,
    pub cover: MusicTagCoverChange,
    pub requires_write: bool,
    pub state: MusicTaggingEntryState,
    pub error_code: Option<String>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicTaggingPlan {
    pub id: String,
    pub revision: String,
    pub created_at: String,
    pub updated_at: String,
    pub text_policy: MusicTagPolicy,
    pub cover_policy: MusicTagPolicy,
    #[serde(default)]
    pub cover_source: MusicTaggingCoverSource,
    pub cover_path: Option<String>,
    pub cover_url: Option<String>,
    pub entries: Vec<MusicTaggingEntry>,
    pub warnings: Vec<String>,
    pub state: MusicTaggingState,
    pub can_execute: bool,
    pub job: Option<Job>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicTaggingPage {
    pub items: Vec<MusicTaggingPlan>,
    pub page: u32,
    pub pages: u32,
    pub total: u32,
}
