//! Bounded MusicBrainz metadata adapter.

mod credits;
mod recognition;
mod recordings;
pub(crate) use recognition::BatchCatalogQuery;

use crate::{
    music::*,
    providers::http::{checked, endpoint},
    AppError, Result,
};
use reqwest::Client;
use serde_json::Value;
use std::collections::HashSet;
use std::time::Duration;
use tokio::time::Instant;

const MAX_RESPONSE: usize = 4 * 1024 * 1024;
const PAGE_SIZE: u32 = 25;
// The public MusicBrainz service allows at most one request each second per
// application. Share pacing across every engine/provider and include retries.
static NEXT_REQUEST: tokio::sync::Mutex<Option<Instant>> = tokio::sync::Mutex::const_new(None);

pub struct MusicBrainz {
    pub client: Client,
    pub base: String,
}

fn text(value: &Value, key: &str) -> String {
    value[key].as_str().unwrap_or_default().trim().to_string()
}

fn optional_text(value: &Value, key: &str) -> Option<String> {
    let value = text(value, key);
    (!value.is_empty()).then_some(value)
}

fn uuid(value: &Value, key: &str) -> Result<String> {
    let id = text(value, key);
    uuid::Uuid::parse_str(&id)
        .map(|id| id.to_string())
        .map_err(|_| {
            AppError::new(
                "music_response",
                "MusicBrainz returned an invalid identifier.",
            )
        })
}

fn cover(id: &str) -> Option<String> {
    uuid::Uuid::parse_str(id)
        .ok()
        .map(|_| format!("https://coverartarchive.org/release-group/{id}/front-250"))
}

fn artist_credit(value: &Value) -> (Option<String>, String) {
    let Some(rows) = value["artist-credit"].as_array() else {
        return (None, String::new());
    };
    let mut id = None;
    let mut name = String::new();
    for (index, row) in rows.iter().enumerate() {
        if id.is_none() {
            id = row["artist"]
                .get("id")
                .and_then(|v| v.as_str())
                .and_then(|v| uuid::Uuid::parse_str(v).ok().map(|_| v.to_string()));
        }
        let value = row["name"]
            .as_str()
            .or_else(|| row["artist"]["name"].as_str())
            .unwrap_or_default();
        if !value.is_empty() {
            name.push_str(value);
        }
        if let Some(joinphrase) = row["joinphrase"].as_str().filter(|value| !value.is_empty()) {
            name.push_str(joinphrase);
        } else if index + 1 < rows.len() {
            name.push_str(" & ");
        }
    }
    (id, name.trim().to_string())
}

fn artist_names(value: &Value) -> Vec<String> {
    value["artist-credit"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            row["name"]
                .as_str()
                .or_else(|| row["artist"]["name"].as_str())
        })
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .collect()
}

pub(crate) fn album(value: &Value) -> Result<MusicAlbum> {
    let id = uuid(value, "id")?;
    let title = text(value, "title");
    if title.is_empty() || title.chars().count() > 500 {
        return Err(AppError::new(
            "music_response",
            "MusicBrainz returned an invalid album.",
        ));
    }
    let (artist_id, artist_name) = artist_credit(value);
    let release_date = optional_text(value, "first-release-date");
    let track_count = value["track-count"]
        .as_u64()
        .and_then(|v| u32::try_from(v).ok());
    Ok(MusicAlbum {
        id: id.clone(),
        title,
        artist_id,
        artist_name,
        release_date,
        release_type: optional_text(value, "primary-type"),
        track_count,
        cover: cover(&id),
        source: None,
    })
}

fn artist(value: &Value) -> Result<MusicArtist> {
    let id = uuid(value, "id")?;
    let name = text(value, "name");
    if name.is_empty() || name.chars().count() > 500 {
        return Err(AppError::new(
            "music_response",
            "MusicBrainz returned an invalid artist.",
        ));
    }
    Ok(MusicArtist {
        id,
        sort_name: text(value, "sort-name"),
        name,
        country: optional_text(value, "country"),
        disambiguation: optional_text(value, "disambiguation"),
        image: None,
        source: None,
    })
}

fn response_error(message: &str) -> AppError {
    AppError::new("music_response", message)
}

fn count(value: &Value, key: &str) -> Result<u32> {
    value[key]
        .as_u64()
        .and_then(|value| u32::try_from(value).ok())
        .ok_or_else(|| response_error("MusicBrainz returned an invalid result count."))
}

fn browse_rows<'a>(value: &'a Value, kind: &str, offset: u32) -> Result<(&'a [Value], u32, u32)> {
    browse_rows_with_limit(value, kind, offset, PAGE_SIZE)
}

fn browse_rows_with_limit<'a>(
    value: &'a Value,
    kind: &str,
    offset: u32,
    limit: u32,
) -> Result<(&'a [Value], u32, u32)> {
    let rows = value[format!("{kind}s")]
        .as_array()
        .filter(|rows| rows.len() <= limit as usize)
        .ok_or_else(|| response_error("MusicBrainz returned an invalid catalog page."))?;
    let total = count(value, &format!("{kind}-count"))?;
    if count(value, &format!("{kind}-offset"))? != offset {
        return Err(response_error(
            "MusicBrainz returned a different catalog page.",
        ));
    }
    if (!rows.is_empty() && offset >= total)
        || (offset < total && rows.len() as u32 > total - offset)
    {
        return Err(response_error(
            "MusicBrainz returned an inconsistent catalog count.",
        ));
    }
    Ok((rows, total.div_ceil(limit).clamp(1, 500), total))
}

fn release(value: &Value, fallback_title: Option<&str>) -> Result<MusicRelease> {
    let id = uuid(value, "id")?;
    let title = optional_text(value, "title")
        .or_else(|| fallback_title.map(str::to_string))
        .filter(|title| !title.is_empty() && title.chars().count() <= 500)
        .ok_or_else(|| response_error("MusicBrainz returned an invalid release title."))?;
    let mut formats = Vec::new();
    let mut track_count = None;
    let mut disc_count = None;
    if let Some(media) = value.get("media") {
        let media = media
            .as_array()
            .filter(|media| media.len() <= 1000)
            .ok_or_else(|| response_error("MusicBrainz returned invalid release media."))?;
        let mut total = 0u32;
        let mut discs = HashSet::new();
        for (index, medium) in media.iter().enumerate() {
            if !discs.insert(position(medium, index)?) {
                return Err(response_error(
                    "MusicBrainz returned duplicate disc positions.",
                ));
            }
            total = total
                .checked_add(count(medium, "track-count")?)
                .ok_or_else(|| response_error("MusicBrainz returned too many tracks."))?;
            if let Some(format) = optional_text(medium, "format") {
                if !formats.contains(&format) {
                    formats.push(format);
                }
            }
        }
        track_count = (!media.is_empty()).then_some(total);
        if !media.is_empty() && (1..=media.len() as u32).all(|disc| discs.contains(&disc)) {
            disc_count = Some(media.len() as u32);
        }
    }
    let exact_artist = artist_credit(value).1;
    let exact_artists = artist_names(value);
    Ok(MusicRelease {
        cover: Some(format!(
            "https://coverartarchive.org/release/{id}/front-250"
        )),
        id,
        title,
        date: optional_text(value, "date"),
        country: optional_text(value, "country"),
        script: optional_text(&value["text-representation"], "script"),
        status: optional_text(value, "status"),
        packaging: optional_text(value, "packaging"),
        formats,
        track_count,
        artist_name: (!exact_artist.is_empty()).then_some(exact_artist),
        artist_names: (!exact_artists.is_empty()).then_some(exact_artists),
        disc_count,
        artist_credits: match credits::artist_credits(value)? {
            credits if credits.is_empty() => None,
            credits => Some(credits),
        },
    })
}

fn position(value: &Value, fallback: usize) -> Result<u32> {
    match value.get("position") {
        None | Some(Value::Null) => Ok(fallback as u32 + 1),
        Some(position) => position
            .as_u64()
            .and_then(|position| u32::try_from(position).ok())
            .filter(|position| *position > 0)
            .ok_or_else(|| response_error("MusicBrainz returned an invalid track position.")),
    }
}

async fn bounded_json(response: reqwest::Response) -> Result<Value> {
    let bytes = crate::metadata::bounded_bytes(response, MAX_RESPONSE)
        .await
        .map_err(|error| {
            if error.code == "metadata_limit" {
                AppError::new(
                    "music_response",
                    "MusicBrainz returned an oversized response.",
                )
            } else {
                error
            }
        })?;
    serde_json::from_slice(&bytes)
        .map_err(|_| AppError::new("music_response", "MusicBrainz returned invalid JSON."))
}

impl MusicBrainz {
    pub(crate) async fn artist_album_page(
        &self,
        id: &str,
        page: u32,
        limit: u32,
        album_type: Option<MusicAlbumType>,
    ) -> Result<MusicArtistAlbumPage> {
        let limit = limit.clamp(1, 100);
        let id = crate::music::id(id)?;
        let page = crate::music::page(page)?;
        let offset = (page - 1) * limit;
        let mut query = vec![
            ("artist", id.clone()),
            ("inc", "artist-credits".into()),
            ("limit", limit.to_string()),
            ("offset", offset.to_string()),
            ("fmt", "json".into()),
        ];
        if let Some(filter) = album_type.and_then(MusicAlbumType::filter) {
            query.push(("type", filter.to_string()));
        }
        let value = self.json("release-group", &query).await?;
        let (rows, pages, total) = browse_rows_with_limit(&value, "release-group", offset, limit)?;
        let mut albums = unique_albums(rows)?;
        albums.sort_by(|left, right| right.release_date.cmp(&left.release_date));
        Ok(MusicArtistAlbumPage {
            artist_id: id,
            albums,
            page,
            pages,
            total,
            album_type,
        })
    }

    pub(crate) async fn artist_identity(&self, id: &str) -> Result<MusicArtist> {
        let id = crate::music::id(id)?;
        let value = self
            .json(&format!("artist/{id}"), &[("fmt", "json".into())])
            .await?;
        let artist = artist(&value)?;
        if artist.id != id {
            return Err(AppError::new(
                "music_response",
                "MusicBrainz returned a different artist.",
            ));
        }
        Ok(artist)
    }

    pub(crate) async fn json(&self, path: &str, query: &[(&str, String)]) -> Result<Value> {
        self.json_with_budget(path, query, None).await
    }

    async fn json_with_budget(
        &self,
        path: &str,
        query: &[(&str, String)],
        budget: Option<&mut recognition::RequestBudget<'_>>,
    ) -> Result<Value> {
        self.json_request(path, query, budget, None).await
    }

    /// Recognition treats a vanished release or release group as a missing
    /// catalog entry. Generic catalog reads keep the upstream HTTP status.
    async fn json_missing_with_budget(
        &self,
        path: &str,
        query: &[(&str, String)],
        budget: Option<&mut recognition::RequestBudget<'_>>,
    ) -> Result<Value> {
        self.json_request(path, query, budget, Some("music_not_found"))
            .await
    }

    async fn json_request(
        &self,
        path: &str,
        query: &[(&str, String)],
        mut budget: Option<&mut recognition::RequestBudget<'_>>,
        not_found_code: Option<&'static str>,
    ) -> Result<Value> {
        let url = endpoint(&self.base, path)?;
        let query: Vec<(&str, &str)> = query
            .iter()
            .map(|(key, value)| (*key, value.as_str()))
            .collect();
        for attempt in 0..3 {
            if let Some(budget) = budget.as_deref() {
                budget.available()?;
            }
            let pacing = async {
                let mut next = NEXT_REQUEST.lock().await;
                if let Some(at) = *next {
                    tokio::time::sleep_until(at).await;
                }
                *next = Some(Instant::now() + Duration::from_secs(1));
                Ok(())
            };
            recognition::budgeted(budget.as_deref(), pacing).await?;
            if let Some(budget) = budget.as_deref_mut() {
                budget.attempt()?;
            }
            let request = async {
                let response = self
                    .client
                    .get(&url)
                    .query(&query)
                    .header("Accept", "application/json")
                    .header("User-Agent", "MoviePilot-Desktop/0.1")
                    .timeout(Duration::from_secs(15))
                    .send()
                    .await?;
                if let Some(code) = not_found_code {
                    if response.status() == reqwest::StatusCode::NOT_FOUND {
                        return Err(AppError::new(code, "MusicBrainz did not find this entry."));
                    }
                }
                checked(response).await
            };
            let result = recognition::budgeted(budget.as_deref(), request).await;
            match result {
                Err(error) if error.retryable && attempt < 2 => {
                    recognition::budgeted(budget.as_deref(), async {
                        tokio::time::sleep(Duration::from_millis(300 * (1 << attempt))).await;
                        Ok(())
                    })
                    .await?;
                }
                Ok(response) => {
                    return recognition::budgeted(budget.as_deref(), bounded_json(response)).await
                }
                Err(error) => return Err(error),
            }
        }
        unreachable!()
    }

    async fn search_kind(
        &self,
        kind: &str,
        value: &str,
        page: u32,
    ) -> Result<(Vec<Value>, u32, u32)> {
        let offset = (page.saturating_sub(1)).saturating_mul(PAGE_SIZE);
        let result = self
            .json(
                kind,
                &[
                    ("query", value.to_string()),
                    ("fmt", "json".into()),
                    ("limit", PAGE_SIZE.to_string()),
                    ("offset", offset.to_string()),
                ],
            )
            .await?;
        let rows = result[if kind == "artist" {
            "artists"
        } else {
            "release-groups"
        }]
        .as_array()
        .ok_or_else(|| {
            AppError::new(
                "music_response",
                "MusicBrainz returned an invalid search page.",
            )
        })?;
        if rows.len() > PAGE_SIZE as usize {
            return Err(AppError::new(
                "music_response",
                "MusicBrainz returned too many results.",
            ));
        }
        let total = result["count"]
            .as_u64()
            .and_then(|v| u32::try_from(v).ok())
            .ok_or_else(|| {
                AppError::new(
                    "music_response",
                    "MusicBrainz returned an invalid result count.",
                )
            })?;
        if result["offset"]
            .as_u64()
            .is_some_and(|value| value != offset as u64)
        {
            return Err(AppError::new(
                "music_response",
                "MusicBrainz returned a different result page.",
            ));
        }
        let pages = total.div_ceil(PAGE_SIZE).clamp(1, 500);
        Ok((rows.clone(), pages, total))
    }
    pub(crate) async fn preferred_album(
        &self,
        id: &str,
        settings: &crate::models::Settings,
    ) -> Result<MusicAlbumDetails> {
        self.album_details(id, None, Some(settings)).await
    }

    async fn album_details(
        &self,
        id: &str,
        requested_release: Option<&str>,
        settings: Option<&crate::models::Settings>,
    ) -> Result<MusicAlbumDetails> {
        let id = crate::music::id(id)?;
        let requested_release = requested_release.map(crate::music::id).transpose()?;
        let value = self
            .json(
                &format!("release-group/{id}"),
                &[
                    ("inc", "artist-credits+releases".into()),
                    ("fmt", "json".into()),
                ],
            )
            .await?;
        let album = album(&value)?;
        if album.id != id {
            return Err(AppError::new(
                "music_response",
                "MusicBrainz returned a different album.",
            ));
        }
        let release_id = if let Some(release_id) = requested_release {
            Some(release_id)
        } else {
            let releases = value["releases"]
                .as_array()
                .filter(|releases| releases.len() <= 1000)
                .ok_or_else(|| response_error("MusicBrainz returned an invalid release list."))?;
            let mut releases = releases.iter().collect::<Vec<_>>();
            releases.sort_by_key(|release| {
                (
                    release["status"].as_str() != Some("Official"),
                    settings.map(|settings| {
                        crate::music::release_preference_key(
                            settings,
                            release["country"].as_str(),
                            release["text-representation"]["script"].as_str(),
                        )
                    }),
                    text(release, "date").is_empty(),
                    text(release, "date"),
                    text(release, "id"),
                )
            });
            releases
                .first()
                .map(|release| uuid(release, "id"))
                .transpose()?
        };
        let release_value = if let Some(release_id) = &release_id {
            Some(
                self.json(
                    &format!("release/{release_id}"),
                    &[
                        ("inc", recognition::RELEASE_INCLUDES.into()),
                        ("fmt", "json".into()),
                    ],
                )
                .await?,
            )
        } else {
            None
        };
        parse_album_details(&value, &id, release_id, release_value.as_ref())
    }
}

/// Shared normalization for ordinary catalog browsing and bounded recognition.
/// An expanded release never establishes ownership without a matching group ID.
fn parse_album_details(
    value: &Value,
    expected_album: &str,
    release_id: Option<String>,
    release_value: Option<&Value>,
) -> Result<MusicAlbumDetails> {
    let mut album = album(value)?;
    if album.id != expected_album {
        return Err(response_error("MusicBrainz returned a different album."));
    }
    let mut tracks = Vec::new();
    let mut selected_release = None;
    let mut tracks_complete = false;
    let mut reported_tracks = None;
    if let Some(release_id) = &release_id {
        let release_value = release_value
            .ok_or_else(|| response_error("MusicBrainz omitted the selected release."))?;
        if uuid(release_value, "id")? != *release_id {
            return Err(AppError::new(
                "music_response",
                "MusicBrainz returned a different release.",
            ));
        }
        if uuid(&release_value["release-group"], "id")? != expected_album {
            return Err(AppError::new(
                "music_response",
                "MusicBrainz returned a release for another album.",
            ));
        }
        selected_release = Some(release(release_value, Some(&album.title))?);
        let release_artist = artist_credit(release_value).1;
        let mut seen = HashSet::new();
        let media = release_value["media"].as_array().ok_or_else(|| {
            AppError::new(
                "music_response",
                "MusicBrainz returned an invalid track list.",
            )
        })?;
        if media.len() > 1000 {
            return Err(AppError::new(
                "music_response",
                "MusicBrainz returned too many discs.",
            ));
        }
        let total_tracks = media.iter().try_fold(0u32, |sum, medium| {
            let count = medium["track-count"]
                .as_u64()
                .and_then(|v| u32::try_from(v).ok())
                .ok_or_else(|| {
                    AppError::new(
                        "music_response",
                        "MusicBrainz returned an invalid track count.",
                    )
                })?;
            sum.checked_add(count).ok_or_else(|| {
                AppError::new("music_response", "MusicBrainz returned too many tracks.")
            })
        })?;
        tracks_complete = !media.is_empty() && media.len() <= 20;
        let mut seen_discs = HashSet::new();
        for (disc_index, medium) in media.iter().take(20).enumerate() {
            let disc_number = position(medium, disc_index)?;
            if !seen_discs.insert(disc_number) {
                return Err(response_error(
                    "MusicBrainz returned duplicate disc positions.",
                ));
            }
            let rows = medium["tracks"].as_array().ok_or_else(|| {
                AppError::new(
                    "music_response",
                    "MusicBrainz returned an invalid track list.",
                )
            })?;
            let count = medium["track-count"]
                .as_u64()
                .and_then(|v| u32::try_from(v).ok())
                .unwrap_or(rows.len() as u32);
            tracks_complete &= count as usize == rows.len() && rows.len() <= 200;
            let mut seen_positions = HashSet::new();
            for (track_index, track) in rows.iter().take(200).enumerate() {
                let id = uuid(track, "id")?;
                let position = position(track, track_index)?;
                if !seen.insert(id.clone()) {
                    return Err(response_error(
                        "MusicBrainz returned duplicate release-track identifiers.",
                    ));
                }
                if !seen_positions.insert(position) {
                    return Err(response_error(
                        "MusicBrainz returned duplicate track positions.",
                    ));
                }
                let title = optional_text(track, "title")
                    .unwrap_or_else(|| text(&track["recording"], "title"));
                if title.is_empty() {
                    return Err(AppError::new(
                        "music_response",
                        "MusicBrainz returned an unnamed track.",
                    ));
                }
                let length_seconds = track["length"]
                    .as_u64()
                    .or_else(|| track["recording"]["length"].as_u64())
                    .and_then(|v| u32::try_from(v / 1000).ok());
                let recording_id = track["recording"]
                    .get("id")
                    .map(|_| uuid(&track["recording"], "id"))
                    .transpose()?;
                let artist_name = [
                    artist_credit(track).1,
                    artist_credit(&track["recording"]).1,
                    release_artist.clone(),
                    album.artist_name.clone(),
                ]
                .into_iter()
                .find(|name| !name.is_empty())
                .unwrap_or_default();
                let artist_names = [
                    artist_names(track),
                    artist_names(&track["recording"]),
                    artist_names(release_value),
                    artist_names(value),
                ]
                .into_iter()
                .find(|names| !names.is_empty());
                tracks.push(MusicTrack {
                    id,
                    recording_id,
                    title,
                    number: text(track, "number"),
                    disc_number,
                    position,
                    artist_name,
                    length_seconds,
                    artist_names,
                    metadata: Some(credits::track_metadata(track, count)?),
                });
                if tracks.len() >= 500 {
                    break;
                }
            }
            if tracks.len() >= 500 {
                break;
            }
        }
        reported_tracks = (!media.is_empty()).then_some(total_tracks);
    }
    tracks_complete &= reported_tracks == Some(tracks.len() as u32);
    album.track_count = reported_tracks;
    Ok(MusicAlbumDetails {
        album,
        release_id,
        selected_release,
        tracks,
        tracks_complete,
        related: Vec::new(),
    })
}

#[async_trait::async_trait]
impl crate::providers::MusicMetadataProvider for MusicBrainz {
    async fn recordings(&self, query: &str, page: u32) -> Result<MusicRecordingPage> {
        self.search_recordings(query, page).await
    }

    async fn recording(&self, id: &str) -> Result<MusicRecording> {
        self.recording_details(id).await
    }

    async fn recording_releases(&self, id: &str, page: u32) -> Result<MusicRecordingReleasePage> {
        self.browse_recording_releases(id, page).await
    }

    async fn search(&self, value: &str, page: u32) -> Result<MusicSearchPage> {
        let value = crate::music::query(value)?;
        let page = crate::music::page(page)?;
        let ((artist_rows, artist_pages, artist_total), (album_rows, album_pages, album_total)) = tokio::try_join!(
            self.search_kind("artist", &value, page),
            self.search_kind("release-group", &value, page),
        )?;
        Ok(MusicSearchPage {
            artists: unique_artists(&artist_rows)?,
            albums: unique_albums(&album_rows)?,
            page,
            pages: artist_pages.max(album_pages),
            total: artist_total.saturating_add(album_total),
        })
    }

    async fn explore(&self, page: u32) -> Result<MusicExplorePage> {
        let page = crate::music::page(page)?;
        let ((artist_rows, artist_pages, _), (album_rows, album_pages, _)) = tokio::try_join!(
            self.search_kind("artist", "type:group", page),
            self.search_kind("release-group", "primarytype:album", page),
        )?;
        Ok(MusicExplorePage {
            artists: unique_artists(&artist_rows)?,
            albums: unique_albums(&album_rows)?,
            recordings: Vec::new(),
            items: Vec::new(),
            page,
            pages: artist_pages.max(album_pages),
            total: None,
        })
    }

    async fn album(&self, id: &str) -> Result<MusicAlbumDetails> {
        self.album_details(id, None, None).await
    }

    async fn album_edition(&self, id: &str, release_id: &str) -> Result<MusicAlbumDetails> {
        self.album_details(id, Some(release_id), None).await
    }

    async fn album_releases(&self, id: &str, page: u32) -> Result<MusicReleasePage> {
        let id = crate::music::id(id)?;
        let page = crate::music::page(page)?;
        let offset = (page - 1) * PAGE_SIZE;
        let value = self
            .json(
                "release",
                &[
                    ("release-group", id.clone()),
                    ("inc", "media+artist-credits+release-groups".into()),
                    ("limit", PAGE_SIZE.to_string()),
                    ("offset", offset.to_string()),
                    ("fmt", "json".into()),
                ],
            )
            .await?;
        let (rows, pages, total) = browse_rows(&value, "release", offset)?;
        let mut seen = HashSet::new();
        let mut releases = Vec::new();
        for row in rows {
            // Some MusicBrainz proxies omit release-group in browse responses.
            // When supplied, it is authoritative and must match this catalog.
            if let Some(owner) = row.get("release-group") {
                if uuid(owner, "id")? != id {
                    return Err(response_error(
                        "MusicBrainz returned a release for another album.",
                    ));
                }
            }
            let release = release(row, None)?;
            if seen.insert(release.id.clone()) {
                releases.push(release);
            }
        }
        Ok(MusicReleasePage {
            album_id: id,
            releases,
            page,
            pages,
            total,
        })
    }

    async fn artist_albums(
        &self,
        id: &str,
        page: u32,
        album_type: Option<MusicAlbumType>,
    ) -> Result<MusicArtistAlbumPage> {
        self.artist_album_page(id, page, PAGE_SIZE, album_type)
            .await
    }

    async fn artist(&self, id: &str) -> Result<MusicArtistDetails> {
        let id = crate::music::id(id)?;
        let value = self
            .json(
                &format!("artist/{id}"),
                &[("inc", "artist-rels".into()), ("fmt", "json".into())],
            )
            .await?;
        let artist = artist(&value)?;
        if artist.id != id {
            return Err(AppError::new(
                "music_response",
                "MusicBrainz returned a different artist.",
            ));
        }
        let related = related_artists(&value, &id);
        let release_groups = self
            .json(
                "release-group",
                &[
                    ("artist", id),
                    ("inc", "artist-credits".into()),
                    ("limit", "100".into()),
                    ("fmt", "json".into()),
                ],
            )
            .await?;
        let rows = release_groups["release-groups"]
            .as_array()
            .filter(|rows| rows.len() <= 100)
            .ok_or_else(|| {
                AppError::new(
                    "music_response",
                    "MusicBrainz returned an invalid discography.",
                )
            })?;
        let total = release_groups["release-group-count"]
            .as_u64()
            .and_then(|value| u32::try_from(value).ok())
            .ok_or_else(|| {
                AppError::new(
                    "music_response",
                    "MusicBrainz returned an invalid discography count.",
                )
            })?;
        let mut albums = unique_albums(rows)?;
        for album in &mut albums {
            if album.artist_name.is_empty() {
                album.artist_id = Some(artist.id.clone());
                album.artist_name = artist.name.clone();
            }
        }
        let albums_complete = albums.len() as u32 == total;
        Ok(MusicArtistDetails {
            artist,
            albums,
            albums_total: total,
            albums_complete,
            related,
        })
    }
}

const ARTIST_RELATION_PRIORITY: &[&str] = &[
    "member of band",
    "subgroup",
    "collaboration",
    "founder",
    "artist rename",
    "supporting musician",
    "conductor position",
    "involved with",
    "teacher",
    "sibling",
    "parent",
    "married",
];

fn related_artists(value: &Value, self_id: &str) -> Vec<MusicArtist> {
    let Some(relations) = value.get("relations").and_then(Value::as_array) else {
        return Vec::new();
    };
    let fallback = ARTIST_RELATION_PRIORITY.len();
    let mut ranked = Vec::new();
    let mut seen = HashSet::new();
    seen.insert(self_id.to_string());
    for relation in relations {
        if relation.get("target-type").and_then(Value::as_str) != Some("artist") {
            continue;
        }
        let Some(target) = relation.get("artist") else {
            continue;
        };
        let Ok(parsed) = artist(target) else {
            continue;
        };
        if !seen.insert(parsed.id.clone()) {
            continue;
        }
        let kind = relation.get("type").and_then(Value::as_str).unwrap_or("");
        let priority = ARTIST_RELATION_PRIORITY
            .iter()
            .position(|item| *item == kind)
            .unwrap_or(fallback);
        ranked.push((priority, parsed.name.to_lowercase(), parsed));
    }
    ranked.sort_by(|left, right| left.0.cmp(&right.0).then(left.1.cmp(&right.1)));
    ranked
        .into_iter()
        .take(24)
        .map(|(_, _, artist)| artist)
        .collect()
}

fn unique_albums(rows: &[Value]) -> Result<Vec<MusicAlbum>> {
    let mut seen = HashSet::new();
    Ok(rows
        .iter()
        .map(album)
        .collect::<Result<Vec<_>>>()?
        .into_iter()
        .filter(|album| seen.insert(album.id.clone()))
        .collect())
}

fn unique_artists(rows: &[Value]) -> Result<Vec<MusicArtist>> {
    let mut seen = HashSet::new();
    Ok(rows
        .iter()
        .map(artist)
        .collect::<Result<Vec<_>>>()?
        .into_iter()
        .filter(|artist| seen.insert(artist.id.clone()))
        .collect())
}
