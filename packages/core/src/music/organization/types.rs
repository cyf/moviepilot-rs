use crate::{models::Job, music::recognition::MusicFileBinding};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum MusicOrganizationState {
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
pub enum MusicOrganizationEntryState {
    Planned,
    Staged,
    Publishing,
    Completed,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum MusicOrganizationKind {
    Audio,
    CueImage,
    CueSheet,
    Lyrics,
    Artwork,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum MusicTransferMethod {
    Hardlink,
    Copy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum MusicOrganizationWarningCode {
    PartialSelection,
    MissingAlbumArtist,
    UnknownYear,
    UnknownDiscCount,
    CompanionsSkipped,
    AmbiguousArtwork,
    SkippedLink,
    Collision,
    DuplicateDestination,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicOrganizationWarning {
    pub code: MusicOrganizationWarningCode,
    pub path: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicOrganizationEntry {
    pub id: String,
    pub file_id: String,
    pub source: String,
    pub destination: String,
    pub relative_path: String,
    pub kind: MusicOrganizationKind,
    pub binding: MusicFileBinding,
    pub source_signature: String,
    pub state: MusicOrganizationEntryState,
    pub method: Option<MusicTransferMethod>,
    pub error_code: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicOrganizationPlan {
    pub id: String,
    pub revision: String,
    pub created_at: String,
    pub updated_at: String,
    pub destination_root: String,
    pub template: String,
    pub include_companions: bool,
    pub album_id: String,
    pub release_id: String,
    pub entries: Vec<MusicOrganizationEntry>,
    pub warnings: Vec<MusicOrganizationWarning>,
    pub state: MusicOrganizationState,
    pub can_execute: bool,
    pub job: Option<Job>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicOrganizationPage {
    pub items: Vec<MusicOrganizationPlan>,
    pub page: u32,
    pub pages: u32,
    pub total: u32,
    pub default_template: String,
}

/// Publication records describe selected physical files, never album coverage.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicOrganizationDestination {
    pub id: String,
    pub plan_id: String,
    pub entry_id: String,
    pub file_id: String,
    pub release_id: String,
    pub binding_revision: String,
    pub path: String,
    pub kind: MusicOrganizationKind,
    pub method: MusicTransferMethod,
    pub organized_at: String,
}
