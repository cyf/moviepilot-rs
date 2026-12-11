use crate::{
    models::{DownloadTask, Release, SearchIssue},
    music::{
        acquisition::{
            MusicAudioPolicy, MusicAudioPolicyEvaluation, MusicResourceAudioFacts,
            MusicResourceMatch,
        },
        MusicRecording,
    },
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Immutable provider-fetched performance identity, independent of any edition.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicRecordingAcquisitionTarget {
    pub id: String,
    pub recording: MusicRecording,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicRecordingResourceCandidate {
    pub release: Release,
    pub audio: MusicResourceAudioFacts,
    pub matching: MusicResourceMatch,
    pub policy_evaluation: MusicAudioPolicyEvaluation,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicRecordingResourceSearch {
    pub id: String,
    pub matching_version: u32,
    pub policy: MusicAudioPolicy,
    pub target: MusicRecordingAcquisitionTarget,
    pub query: String,
    pub candidates: Vec<MusicRecordingResourceCandidate>,
    pub failures: Vec<SearchIssue>,
    pub truncated: Vec<String>,
    pub searched: u32,
}

/// Listing evidence does not prove downloaded content, library coverage or an edition.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicRecordingResourceReview {
    pub search_id: String,
    pub matching_version: u32,
    pub policy: MusicAudioPolicy,
    pub candidate: MusicRecordingResourceCandidate,
    pub allow_candidate: bool,
    pub reviewed_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicRecordingAcquisition {
    pub id: String,
    pub target: MusicRecordingAcquisitionTarget,
    pub task: DownloadTask,
    pub review: MusicRecordingResourceReview,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicRecordingAcquisitionPage {
    pub items: Vec<MusicRecordingAcquisition>,
    pub page: u32,
    pub pages: u32,
    pub total: u32,
}
