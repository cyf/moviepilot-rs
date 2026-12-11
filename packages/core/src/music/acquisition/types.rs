use super::{
    MusicAudioPolicy, MusicAudioPolicyEvaluation, MusicResourceAudioFacts, MusicResourceMatch,
};
use crate::{
    models::{DownloadTask, Release, SearchIssue},
    music::{MusicAlbum, MusicRelease, MusicTrack},
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// A catalog-fetched edition snapshot. Resource titles never change its identity.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicAcquisitionTarget {
    pub id: String,
    pub album: MusicAlbum,
    pub release: MusicRelease,
    pub tracks: Vec<MusicTrack>,
    pub tracks_complete: bool,
    pub created_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum MusicResourceEdition {
    Unproven,
    Exact,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicResourceCandidate {
    pub release: Release,
    pub audio: MusicResourceAudioFacts,
    pub title_matches: bool,
    pub artist_matches: bool,
    pub edition: MusicResourceEdition,
    pub matching: MusicResourceMatch,
    pub policy_evaluation: MusicAudioPolicyEvaluation,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicResourceSearch {
    pub id: String,
    pub matching_version: u32,
    pub policy: MusicAudioPolicy,
    pub target: MusicAcquisitionTarget,
    pub query: String,
    pub candidates: Vec<MusicResourceCandidate>,
    pub failures: Vec<SearchIssue>,
    pub truncated: Vec<String>,
    pub searched: u32,
}

/// The exact listing evidence and policy accepted before downloader mutation.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicResourceReview {
    pub search_id: String,
    pub matching_version: u32,
    pub policy: MusicAudioPolicy,
    pub candidate: MusicResourceCandidate,
    pub allow_candidate: bool,
    pub reviewed_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicResourceRequest {
    pub target_id: String,
    pub release_id: String,
    pub directory: Option<String>,
    pub downloader_id: Option<String>,
    pub expected_destination: String,
    pub expected_search: String,
    pub allow_candidate: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicAcquisition {
    pub id: String,
    pub target: MusicAcquisitionTarget,
    pub task: DownloadTask,
    pub review: Option<MusicResourceReview>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicAcquisitionPage {
    pub items: Vec<MusicAcquisition>,
    pub page: u32,
    pub pages: u32,
    pub total: u32,
}
