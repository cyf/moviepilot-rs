//! Exact, bounded credits and recording facts. No release-group fallback.

use super::response_error;
use crate::{music::*, Result};
use serde_json::Value;

const MAX_CREDITS: usize = 128;
const MAX_RELATIONS: usize = 512;

fn string(value: &Value, key: &str, required: bool) -> Result<Option<String>> {
    match value.get(key) {
        None | Some(Value::Null) if !required => Ok(None),
        Some(Value::String(value)) if value.trim().is_empty() && !required => Ok(None),
        Some(Value::String(value))
            if !value.trim().is_empty()
                && value.chars().count() <= 500
                && !value.chars().any(char::is_control) =>
        {
            Ok(Some(value.trim().to_string()))
        }
        _ => Err(response_error(
            "MusicBrainz returned an invalid credit or metadata field.",
        )),
    }
}

fn artist_id(value: &Value) -> Result<Option<String>> {
    string(value, "id", false)?
        .map(|id| {
            uuid::Uuid::parse_str(&id)
                .map(|id| id.to_string())
                .map_err(|_| response_error("MusicBrainz returned an invalid credit artist ID."))
        })
        .transpose()
}

pub(super) fn artist_credits(value: &Value) -> Result<Vec<MusicArtistCredit>> {
    let rows = match value.get("artist-credit") {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(rows)) if rows.len() <= MAX_CREDITS => rows,
        _ => {
            return Err(response_error(
                "MusicBrainz returned invalid artist credits.",
            ))
        }
    };
    rows.iter()
        .map(|row| {
            let artist = &row["artist"];
            let name = string(row, "name", false)?
                .or(string(artist, "name", false)?)
                .ok_or_else(|| response_error("MusicBrainz returned an unnamed artist credit."))?;
            let joinphrase = match row.get("joinphrase") {
                None | Some(Value::Null) => String::new(),
                Some(Value::String(value))
                    if value.chars().count() <= 100 && !value.chars().any(char::is_control) =>
                {
                    value.clone()
                }
                _ => {
                    return Err(response_error(
                        "MusicBrainz returned an invalid artist separator.",
                    ))
                }
            };
            Ok(MusicArtistCredit {
                id: artist_id(artist)?,
                name,
                sort_name: string(artist, "sort-name", false)?,
                joinphrase,
            })
        })
        .collect()
}

fn relations<'a>(value: &'a Value, remaining: &mut usize) -> Result<&'a [Value]> {
    let rows = match value.get("relations") {
        None | Some(Value::Null) => return Ok(&[]),
        Some(Value::Array(rows)) => rows,
        _ => {
            return Err(response_error(
                "MusicBrainz returned invalid recording relations.",
            ))
        }
    };
    *remaining = remaining
        .checked_sub(rows.len())
        .ok_or_else(|| response_error("MusicBrainz returned too many recording relations."))?;
    Ok(rows)
}

fn contributor(relation: &Value, work: bool) -> Result<Option<MusicContributor>> {
    use MusicContributorRole::*;
    let kind = relation["type"]
        .as_str()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let artist = &relation["artist"];
    let ensemble = artist["type"].as_str().is_some_and(|kind| {
        kind.eq_ignore_ascii_case("orchestra") || kind.eq_ignore_ascii_case("choir")
    });
    let role = match (work, kind.as_str()) {
        (true, "composer") => Composer,
        (false, "conductor") => Conductor,
        (false, "orchestra" | "choir") => Orchestra,
        (false, "performer") if ensemble => Orchestra,
        (false, "instrument" | "vocal" | "performer") => Performer,
        _ => return Ok(None),
    };
    if artist.is_null() {
        return Ok(None);
    }
    let name = string(relation, "target-credit", false)?
        .or(string(artist, "name", false)?)
        .ok_or_else(|| response_error("MusicBrainz returned an unnamed contributor."))?;
    let mut attributes = Vec::new();
    match relation.get("attributes") {
        None | Some(Value::Null) => (),
        Some(Value::Array(items)) if items.len() <= 32 => {
            for item in items {
                let value = item
                    .as_str()
                    .filter(|value| {
                        !value.trim().is_empty()
                            && value.chars().count() <= 100
                            && !value.chars().any(char::is_control)
                    })
                    .ok_or_else(|| {
                        response_error("MusicBrainz returned invalid contributor attributes.")
                    })?;
                if !attributes.iter().any(|item| item == value) {
                    attributes.push(value.to_string());
                }
            }
        }
        _ => {
            return Err(response_error(
                "MusicBrainz returned invalid contributor attributes.",
            ))
        }
    }
    if role == Performer && attributes.is_empty() {
        attributes.push(kind);
    }
    Ok(Some(MusicContributor {
        role,
        name,
        artist_id: artist_id(artist)?,
        attributes,
    }))
}

pub(super) fn track_metadata(track: &Value, medium_total: u32) -> Result<MusicTrackMetadata> {
    let recording = &track["recording"];
    let original_date = string(recording, "first-release-date", false)?;
    if original_date
        .as_deref()
        .is_some_and(|value| !metadata::valid_date(value))
    {
        return Err(response_error(
            "MusicBrainz returned an invalid original recording date.",
        ));
    }
    let mut isrcs = Vec::new();
    match recording.get("isrcs") {
        None | Some(Value::Null) => (),
        Some(Value::Array(items)) if items.len() <= MAX_CREDITS => {
            for item in items {
                let value = item
                    .as_str()
                    .filter(|value| metadata::valid_isrc(value))
                    .ok_or_else(|| {
                        response_error("MusicBrainz returned an invalid recording ISRC.")
                    })?;
                if !isrcs.iter().any(|item| item == value) {
                    isrcs.push(value.to_string());
                }
            }
        }
        _ => {
            return Err(response_error(
                "MusicBrainz returned invalid recording ISRCs.",
            ))
        }
    }
    let mut artist_credits = artist_credits(track)?;
    if artist_credits.is_empty() {
        artist_credits = self::artist_credits(recording)?;
    }
    let mut remaining = MAX_RELATIONS;
    let mut contributors = Vec::new();
    for relation in relations(recording, &mut remaining)? {
        if let Some(credit) = contributor(relation, false)? {
            if !contributors.contains(&credit) {
                contributors.push(credit);
            }
        }
        if relation["type"].as_str() == Some("performance") {
            for related in relations(&relation["work"], &mut remaining)? {
                if let Some(credit) = contributor(related, true)? {
                    if !contributors.contains(&credit) {
                        contributors.push(credit);
                    }
                }
            }
        }
    }
    Ok(MusicTrackMetadata {
        total_tracks: (medium_total > 0).then_some(medium_total),
        original_date,
        isrcs,
        artist_credits,
        contributors,
    })
}
