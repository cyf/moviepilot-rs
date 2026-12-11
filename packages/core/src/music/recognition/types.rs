use super::super::{
    library::MusicLibraryFile, MusicAlbum, MusicAlbumDetails, MusicArtist, MusicRelease, MusicTrack,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum MusicRecognitionField {
    RecordingId,
    ReleaseTrackId,
    ReleaseId,
    ReleaseGroupId,
    Title,
    Artist,
    Album,
    Version,
    Isrc,
    Track,
    Disc,
    Duration,
    Stream,
    Tracklist,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum MusicRecognitionStatus {
    Match,
    Conflict,
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicRecognitionDiagnostic {
    pub field: MusicRecognitionField,
    pub status: MusicRecognitionStatus,
    pub observed: Vec<String>,
    pub candidate: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum MusicRecognitionSource {
    TagIdentity,
    Manual,
    Automatic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum MusicRecognitionReason {
    ReleaseTrackId,
    ReleaseRecording,
    ExplicitSelection,
    AlbumAlignment,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicRecognitionCandidate {
    pub album: MusicAlbum,
    pub release: MusicRelease,
    pub track: MusicTrack,
    pub source: MusicRecognitionSource,
    pub reason: MusicRecognitionReason,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicFileBinding {
    pub id: String,
    pub revision: String,
    pub file_id: String,
    pub source_signature: String,
    pub selected_at: String,
    pub candidate: MusicRecognitionCandidate,
    pub diagnostics: Vec<MusicRecognitionDiagnostic>,
    pub correction: bool,
    pub previous_binding_id: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub cue_track_number: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicCueTrackBinding {
    pub id: String,
    pub revision: String,
    pub file_id: String,
    pub cue_track_number: u32,
    pub source_signature: String,
    pub selected_at: String,
    pub candidate: MusicRecognitionCandidate,
    pub diagnostics: Vec<MusicRecognitionDiagnostic>,
    pub correction: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicCueTrackBindingState {
    pub binding: MusicCueTrackBinding,
    pub stale: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicRecognitionState {
    pub file: MusicLibraryFile,
    pub binding: Option<MusicFileBinding>,
    pub binding_stale: bool,
    pub revision: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub cue_bindings: Option<Vec<MusicCueTrackBindingState>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicRecognitionCandidates {
    pub file_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub fingerprint_recording_id: Option<String>,
    pub artists: Vec<MusicArtist>,
    pub albums: Vec<MusicAlbum>,
    pub editions: Vec<MusicAlbumDetails>,
    pub proposals: Vec<MusicRecognitionCandidate>,
    pub page: u32,
    pub pages: u32,
    pub total: u32,
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicRecognitionReview {
    pub id: String,
    pub file_id: String,
    pub source_signature: String,
    pub expires_at: String,
    pub candidate: MusicRecognitionCandidate,
    pub diagnostics: Vec<MusicRecognitionDiagnostic>,
    pub can_confirm: bool,
    pub requires_correction: bool,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub cue_track_number: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum MusicBatchRecognitionStatus {
    Running,
    Matched,
    Ambiguous,
    NotFound,
    Conflict,
    Failed,
    Cancelled,
    Interrupted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum MusicBatchFileStatus {
    Pending,
    Identified,
    Reused,
    Unresolved,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicBatchRecognitionCandidate {
    pub album: MusicAlbum,
    pub release: MusicRelease,
    pub score: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicBatchRecognitionFile {
    pub file_id: String,
    pub path: String,
    pub status: MusicBatchFileStatus,
    /// The binding at completion; current identity can be reviewed separately.
    pub binding: Option<MusicFileBinding>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicBatchRecognitionRun {
    pub id: String,
    pub job: crate::models::Job,
    pub status: MusicBatchRecognitionStatus,
    pub files: Vec<MusicBatchRecognitionFile>,
    pub candidates: Vec<MusicBatchRecognitionCandidate>,
    pub selected: Option<MusicBatchRecognitionCandidate>,
    pub finished_at: Option<String>,
    pub error_code: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicBatchRecognitionPage {
    pub items: Vec<MusicBatchRecognitionRun>,
    pub page: u32,
    pub pages: u32,
    pub total: u32,
}
