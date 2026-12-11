//! Recording identities and their paged release contexts. These catalogs do not
//! identify a release track, establish a download target or prove file coverage.

use super::{album, artist_credit, browse_rows, count, credits, release, response_error, uuid};
use super::{MusicBrainz, PAGE_SIZE};
use crate::{music::*, Result};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

const RECORDING_INCLUDES: &str =
    "artists+isrcs+artist-rels+work-rels+work-level-rels+aliases+genres";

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
            "MusicBrainz returned an invalid recording field.",
        )),
    }
}

fn names(value: &Value, key: &str) -> Result<Vec<String>> {
    let rows = match value.get(key) {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(rows)) if rows.len() <= 128 => rows,
        _ => {
            return Err(response_error(
                "MusicBrainz returned invalid recording aliases or genres.",
            ))
        }
    };
    let mut names = Vec::new();
    for row in rows {
        let name = string(row, "name", true)?.ok_or_else(|| {
            response_error("MusicBrainz returned an unnamed recording alias or genre.")
        })?;
        if !names.contains(&name) {
            names.push(name);
        }
    }
    Ok(names)
}

fn recording(value: &Value) -> Result<MusicRecording> {
    let id = uuid(value, "id")?;
    let title = string(value, "title", true)?
        .ok_or_else(|| response_error("MusicBrainz returned an unnamed recording."))?;
    let length_seconds = match value.get("length") {
        None | Some(Value::Null) => None,
        Some(length) => Some(
            length
                .as_u64()
                .and_then(|length| u32::try_from(length / 1000).ok())
                .ok_or_else(|| {
                    response_error("MusicBrainz returned an invalid recording duration.")
                })?,
        ),
    };
    let video = match value.get("video") {
        None | Some(Value::Null) => None,
        Some(Value::Bool(video)) => Some(*video),
        _ => {
            return Err(response_error(
                "MusicBrainz returned an invalid recording video flag.",
            ))
        }
    };
    // Reuse the exact recording metadata parser without assigning a medium's
    // track total to this independent entity.
    let metadata = credits::track_metadata(&json!({ "recording": value }), 0)?;
    let (artist_id, artist_name) = artist_credit(value);
    Ok(MusicRecording {
        id,
        title,
        artist_id,
        artist_name,
        length_seconds,
        disambiguation: string(value, "disambiguation", false)?,
        first_release_date: metadata.original_date.clone(),
        video,
        aliases: names(value, "aliases")?,
        genres: names(value, "genres")?,
        metadata,
    })
}

fn search_rows(value: &Value, offset: u32) -> Result<(&[Value], u32, u32)> {
    let rows = value["recordings"]
        .as_array()
        .filter(|rows| rows.len() <= PAGE_SIZE as usize)
        .ok_or_else(|| response_error("MusicBrainz returned an invalid recording search page."))?;
    let total = count(value, "count")?;
    if count(value, "offset")? != offset {
        return Err(response_error(
            "MusicBrainz returned a different recording search page.",
        ));
    }
    if (!rows.is_empty() && offset >= total)
        || (offset < total && rows.len() as u32 > total - offset)
    {
        return Err(response_error(
            "MusicBrainz returned an inconsistent recording count.",
        ));
    }
    Ok((rows, total.div_ceil(PAGE_SIZE).clamp(1, 500), total))
}

fn release_context(value: &Value) -> Result<MusicRecordingRelease> {
    let group = value
        .get("release-group")
        .filter(|value| value.is_object())
        .ok_or_else(|| {
            response_error("MusicBrainz omitted the recording release's album identity.")
        })?;
    string(group, "title", true)?;
    for field in ["first-release-date", "primary-type"] {
        string(group, field, false)?;
    }
    for field in ["title", "date", "country", "status", "packaging"] {
        string(value, field, field == "title")?;
    }
    if let Some(media) = value.get("media").and_then(Value::as_array) {
        for medium in media {
            string(medium, "format", false)?;
        }
    }
    let album = album(group)?;
    credits::artist_credits(group)?;
    let release = release(value, None)?;
    // Dates retain their provider precision. Invalid dates cannot become UI
    // evidence merely because the album/release IDs were well formed.
    if release
        .date
        .as_deref()
        .is_some_and(|date| !metadata::valid_date(date))
        || album
            .release_date
            .as_deref()
            .is_some_and(|date| !metadata::valid_date(date))
    {
        return Err(response_error(
            "MusicBrainz returned an invalid recording release date.",
        ));
    }
    Ok(MusicRecordingRelease { album, release })
}

impl MusicBrainz {
    pub(super) async fn search_recordings(
        &self,
        value: &str,
        requested_page: u32,
    ) -> Result<MusicRecordingPage> {
        let query = crate::music::query(value)?;
        let page = crate::music::page(requested_page)?;
        let offset = (page - 1) * PAGE_SIZE;
        let value = self
            .json(
                "recording",
                &[
                    ("query", query),
                    ("fmt", "json".into()),
                    ("limit", PAGE_SIZE.to_string()),
                    ("offset", offset.to_string()),
                ],
            )
            .await?;
        let (rows, pages, total) = search_rows(&value, offset)?;
        let mut seen = HashSet::new();
        let mut recordings = Vec::new();
        for row in rows {
            let recording = recording(row)?;
            if seen.insert(recording.id.clone()) {
                recordings.push(recording);
            }
        }
        Ok(MusicRecordingPage {
            recordings,
            page,
            pages,
            total,
        })
    }

    pub(super) async fn recording_details(&self, value: &str) -> Result<MusicRecording> {
        let id = crate::music::id(value)?;
        let value = self
            .json(
                &format!("recording/{id}"),
                &[("inc", RECORDING_INCLUDES.into()), ("fmt", "json".into())],
            )
            .await?;
        let recording = recording(&value)?;
        if recording.id != id {
            return Err(response_error(
                "MusicBrainz returned a different recording.",
            ));
        }
        Ok(recording)
    }

    pub(super) async fn browse_recording_releases(
        &self,
        value: &str,
        requested_page: u32,
    ) -> Result<MusicRecordingReleasePage> {
        let recording_id = crate::music::id(value)?;
        let page = crate::music::page(requested_page)?;
        let offset = (page - 1) * PAGE_SIZE;
        let value = self
            .json(
                "release",
                &[
                    ("recording", recording_id.clone()),
                    ("inc", "release-groups+media+artist-credits".into()),
                    ("limit", PAGE_SIZE.to_string()),
                    ("offset", offset.to_string()),
                    ("fmt", "json".into()),
                ],
            )
            .await?;
        let (rows, pages, total) = browse_rows(&value, "release", offset)?;
        let mut seen = HashMap::new();
        let mut releases = Vec::new();
        for row in rows {
            let context = release_context(row)?;
            match seen.insert(context.release.id.clone(), context.album.id.clone()) {
                Some(album_id) if album_id != context.album.id => {
                    return Err(response_error(
                        "MusicBrainz returned conflicting recording release ownership.",
                    ));
                }
                None => releases.push(context),
                Some(_) => (),
            }
        }
        Ok(MusicRecordingReleasePage {
            recording_id,
            releases,
            page,
            pages,
            total,
        })
    }
}
