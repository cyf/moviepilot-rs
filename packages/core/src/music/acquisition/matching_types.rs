use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Evidence from a listing title, independent of downloaded audio or edition proof.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum MusicResourceMatchStatus {
    Matched,
    Candidate,
    Rejected,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum MusicResourceMatchReason {
    Matched,
    TitleMismatch,
    ArtistUnverified,
    TargetArtistMissing,
    VersionMismatch,
    YearMismatch,
    PartialAlbum,
    EditionUnverified,
    FeaturedCreditUnverified,
    IdentityConflict,
    EvidenceLimit,
    CategoryUnverified,
    CategoryConflict,
    RecordingVersionUnverified,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicResourceMatch {
    pub status: MusicResourceMatchStatus,
    pub reasons: Vec<MusicResourceMatchReason>,
    pub title_matches: bool,
    pub artist_matches: bool,
}
