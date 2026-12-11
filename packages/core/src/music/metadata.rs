//! Provider-neutral facts captured from the explicitly selected edition/recording.
//!
//! Unknown facts remain absent in older saved identity bindings. A release-group
//! date or credit must never silently become an exact recording/edition fact.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct MusicArtistCredit {
    pub id: Option<String>,
    pub name: String,
    pub sort_name: Option<String>,
    /// Exact credit separator, including spaces; names are never split on it.
    pub joinphrase: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum MusicContributorRole {
    Composer,
    Conductor,
    Orchestra,
    Performer,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct MusicContributor {
    pub role: MusicContributorRole,
    pub name: String,
    pub artist_id: Option<String>,
    pub attributes: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct MusicTrackMetadata {
    /// Count on this track's medium, never the sum across an album's discs.
    pub total_tracks: Option<u32>,
    /// The exact recording's first-release-date; not the release-group's date.
    pub original_date: Option<String>,
    #[serde(default)]
    pub isrcs: Vec<String>,
    #[serde(default)]
    pub artist_credits: Vec<MusicArtistCredit>,
    #[serde(default)]
    pub contributors: Vec<MusicContributor>,
}

/// Calendar-valid MusicBrainz partial dates, without fabricating precision.
pub(crate) fn valid_date(value: &str) -> bool {
    if !matches!(value.len(), 4 | 7 | 10) || !value.is_ascii() {
        return false;
    }
    if value.bytes().enumerate().any(|(index, byte)| {
        if index == 4 || index == 7 {
            byte != b'-'
        } else {
            !byte.is_ascii_digit()
        }
    }) {
        return false;
    }
    let Ok(year) = value[..4].parse::<i32>() else {
        return false;
    };
    let month = value.get(5..7).unwrap_or("01").parse::<u32>();
    let day = value.get(8..10).unwrap_or("01").parse::<u32>();
    year > 0
        && month
            .ok()
            .zip(day.ok())
            .is_some_and(|(month, day)| chrono::NaiveDate::from_ymd_opt(year, month, day).is_some())
}

pub(crate) fn valid_isrc(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 12
        && bytes[..2].iter().all(u8::is_ascii_uppercase)
        && bytes[2..5]
            .iter()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
        && bytes[5..].iter().all(u8::is_ascii_digit)
}

#[cfg(test)]
#[path = "../../tests/unit/music/metadata.rs"]
mod tests;
