//! Resource-listing audio claims and reusable, explicit acceptance policies.
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum MusicAudioQuality {
    Hires,
    Lossless,
    Lossy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum MusicAudioClaimConflict {
    Format,
    Lossless,
    SampleRate,
    BitDepth,
    Bitrate,
}

/// Claims extracted from a listing; never substitute these for measured audio.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct MusicResourceAudioFacts {
    pub codecs: Vec<String>,
    pub lossless: Option<bool>,
    pub sample_rate_hz: Option<u32>,
    pub bit_depth: Option<u32>,
    pub bitrate_bps: Option<u32>,
    pub quality: Option<MusicAudioQuality>,
    pub quality_score: u32,
    pub conflicts: Vec<MusicAudioClaimConflict>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct MusicAudioPolicy {
    /// An empty list allows every tier, including unknown claims.
    /// Lossless includes Hi-Res.
    pub qualities: Vec<MusicAudioQuality>,
    pub format_pattern: Option<String>,
    pub min_bitrate_bps: Option<u32>,
    pub min_bit_depth: Option<u32>,
    pub min_sample_rate_hz: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum MusicAudioPolicyReason {
    InvalidPolicy,
    QualityUnknown,
    QualityConflict,
    QualityNotAllowed,
    FormatUnknown,
    FormatConflict,
    FormatMismatch,
    BitrateUnknown,
    BitrateConflict,
    BitrateBelowMinimum,
    BitDepthUnknown,
    BitDepthConflict,
    BitDepthBelowMinimum,
    SampleRateUnknown,
    SampleRateConflict,
    SampleRateBelowMinimum,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct MusicAudioPolicyEvaluation {
    pub accepted: bool,
    pub reasons: Vec<MusicAudioPolicyReason>,
}
