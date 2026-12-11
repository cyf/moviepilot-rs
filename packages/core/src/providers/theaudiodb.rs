//! Credential-aware TheAudioDB album and artist search.
//!
//! A catalog keyword is not a parsed artist-plus-album pair, so artist search
//! uses `search.php?s=` and album search uses `searchalbum.php?a=`. Native ids
//! stay TheAudioDB numbers. `strMusicBrainzID` is never copied into `id`.

use super::{checked, endpoint};
use crate::{
    metadata::bounded_bytes,
    music::{
        MusicAlbum, MusicAlbumDetails, MusicArtist, MusicArtistDetails, MusicCatalogSource,
        MusicSearchPage, MusicTrack,
    },
    AppError, Result,
};
use reqwest::Client;
use serde_json::Value;
use std::collections::HashSet;

const MAX_BODY: usize = 1024 * 1024;
const LIMIT: usize = 25;

pub(crate) struct TheAudioDbCatalog {
    client: Client,
    base: String,
    api_key: String,
}

impl TheAudioDbCatalog {
    pub(crate) async fn album(&self, id: &str) -> Result<MusicAlbumDetails> {
        let id = detail_id(id)?;
        let params = [("m", id)];
        let (header, tracks) = tokio::join!(
            self.rows("album.php", &params),
            self.rows("track.php", &params)
        );
        let mut album = unique_albums(&header?)
            .into_iter()
            .find(|album| album.id == id)
            .ok_or_else(missing)?;
        let tracks_complete = tracks.is_ok();
        let tracks = tracks
            .ok()
            .map(|payload| {
                let mut seen = HashSet::new();
                payload
                    .get("track")
                    .or_else(|| payload.get("tracks"))
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .take(500)
                    .enumerate()
                    .filter_map(|(index, row)| {
                        if numeric_id(row, &["idAlbum"]).is_some_and(|album| album != id) {
                            return None;
                        }
                        let id = numeric_id(row, &["idTrack", "id"])?;
                        if !seen.insert(id.clone()) {
                            return None;
                        }
                        let number = |key| {
                            text(row, &[key])
                                .and_then(|value| value.parse::<u32>().ok())
                                .filter(|number| *number != 0)
                        };
                        let position = number("intTrackNumber").unwrap_or(index as u32 + 1);
                        Some(MusicTrack {
                            id,
                            recording_id: None,
                            title: text(row, &["strTrack", "name"])?,
                            number: position.to_string(),
                            disc_number: number("intCD").unwrap_or(1),
                            position,
                            artist_name: text(row, &["strArtist"])
                                .unwrap_or_else(|| album.artist_name.clone()),
                            length_seconds: number("intDuration").map(|ms| ms / 1000),
                            artist_names: None,
                            metadata: None,
                        })
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        album.track_count = tracks_complete.then_some(tracks.len() as u32);
        Ok(MusicAlbumDetails {
            album,
            release_id: None,
            selected_release: None,
            tracks,
            tracks_complete,
            related: vec![],
        })
    }

    pub(crate) async fn artist(&self, id: &str) -> Result<MusicArtistDetails> {
        let id = detail_id(id)?;
        let params = [("i", id)];
        let (header, albums) = tokio::join!(
            self.rows("artist.php", &params),
            self.rows("album.php", &params)
        );
        let artist = unique_artists(&header?)
            .into_iter()
            .find(|artist| artist.id == id)
            .ok_or_else(missing)?;
        let mut items = Vec::new();
        let mut total = 0;
        let mut seen = HashSet::new();
        let loaded = albums.is_ok();
        if let Ok(payload) = albums {
            for mut album in payload
                .get("album")
                .or_else(|| payload.get("albums"))
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(album_from)
            {
                if album.artist_id.as_deref().is_some_and(|id| id != artist.id)
                    || !seen.insert(album.id.clone())
                {
                    continue;
                }
                total += 1;
                if items.len() < 500 {
                    album.artist_id = Some(artist.id.clone());
                    items.push(album);
                }
            }
        }
        Ok(MusicArtistDetails {
            artist,
            albums_complete: loaded && total == items.len() as u32,
            albums_total: total,
            albums: items,
            related: vec![],
        })
    }

    pub(crate) fn new(client: Client, base_url: &str, api_key: &str) -> Result<Self> {
        let api_key = api_key.trim();
        if api_key.is_empty()
            || api_key.len() > 128
            || api_key
                .chars()
                .any(|c| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
        {
            return Err(AppError::new(
                "validation",
                "Enter a valid TheAudioDB API key.",
            ));
        }
        endpoint(base_url, "search.php")?;
        Ok(Self {
            client,
            base: base_url.trim().trim_end_matches('/').to_string(),
            api_key: api_key.to_string(),
        })
    }

    pub(crate) async fn search(&self, query: &str) -> Result<MusicSearchPage> {
        let artist_params = [("s", query)];
        let album_params = [("a", query)];
        let (artists, albums) = tokio::join!(
            self.rows("search.php", &artist_params),
            self.rows("searchalbum.php", &album_params),
        );
        let (artists, albums) = match (artists, albums) {
            (Ok(artists), Ok(albums)) => (artists, albums),
            (Ok(artists), Err(error)) => {
                tracing::warn!(
                    source = "theaudiodb",
                    endpoint = "searchalbum.php",
                    code = %error.code,
                    "TheAudioDB album search failed"
                );
                (artists, Value::Null)
            }
            (Err(error), Ok(albums)) => {
                tracing::warn!(
                    source = "theaudiodb",
                    endpoint = "search.php",
                    code = %error.code,
                    "TheAudioDB artist search failed"
                );
                (Value::Null, albums)
            }
            (Err(error), Err(_)) => return Err(error),
        };
        let artists = unique_artists(&artists);
        let albums = unique_albums(&albums);
        let total = u32::try_from(artists.len().saturating_add(albums.len())).unwrap_or(u32::MAX);
        Ok(MusicSearchPage {
            artists,
            albums,
            page: 1,
            pages: 1,
            total,
        })
    }

    async fn rows(&self, path: &str, query: &[(&str, &str)]) -> Result<Value> {
        let url = endpoint(&self.base, &format!("{}/{path}", self.api_key))?;
        let response = self
            .client
            .get(&url)
            .header("Accept", "application/json")
            .header("User-Agent", "MoviePilot-Desktop/0.1")
            .query(query)
            .send()
            .await?;
        if response.status().as_u16() == 404 {
            return Ok(Value::Null);
        }
        let response = checked(response).await?;
        let bytes = bounded_bytes(response, MAX_BODY).await?;
        if bytes.is_empty() {
            return Ok(Value::Null);
        }
        let payload: Value = serde_json::from_slice(&bytes).map_err(|_| {
            AppError::new("music_response", "TheAudioDB returned an invalid response.")
        })?;
        if payload.is_null() {
            return Ok(Value::Null);
        }
        if !payload.is_object() || rejected(&payload) {
            return Err(AppError::new(
                "music_response",
                "TheAudioDB returned an invalid response.",
            ));
        }
        Ok(payload)
    }
}

fn detail_id(id: &str) -> Result<&str> {
    let id = id.trim();
    if id != "0" && (1..=16).contains(&id.len()) && id.bytes().all(|byte| byte.is_ascii_digit()) {
        Ok(id)
    } else {
        Err(AppError::new(
            "music_identity",
            "Choose a valid TheAudioDB catalog ID.",
        ))
    }
}

fn missing() -> AppError {
    AppError::new(
        "music_identity",
        "The selected TheAudioDB entry was not found.",
    )
}

fn rejected(payload: &Value) -> bool {
    match payload.get("error") {
        Some(Value::Null) | None => {}
        Some(Value::String(text)) if text.trim().is_empty() => {}
        Some(_) => return true,
    }
    payload.get("success") == Some(&Value::Bool(false))
}

fn entities<'a>(payload: &'a Value, keys: &[&str]) -> Vec<&'a Value> {
    if !payload.is_object() {
        return Vec::new();
    }
    for key in keys {
        match payload.get(*key) {
            Some(Value::Array(items)) => {
                return items
                    .iter()
                    .filter(|item| item.is_object())
                    .take(50)
                    .collect();
            }
            Some(item @ Value::Object(_)) => return vec![item],
            _ => {}
        }
    }
    Vec::new()
}

fn unique_artists(payload: &Value) -> Vec<MusicArtist> {
    let mut seen = HashSet::new();
    entities(payload, &["artists", "artist"])
        .into_iter()
        .filter_map(artist_from)
        .filter(|artist| seen.insert(artist.id.clone()))
        .take(LIMIT)
        .collect()
}

fn unique_albums(payload: &Value) -> Vec<MusicAlbum> {
    let mut seen = HashSet::new();
    entities(payload, &["album", "albums"])
        .into_iter()
        .filter_map(album_from)
        .filter(|album| seen.insert(album.id.clone()))
        .take(LIMIT)
        .collect()
}

fn artist_from(item: &Value) -> Option<MusicArtist> {
    let id = numeric_id(item, &["idArtist", "id"])?;
    let name = text(item, &["strArtist", "name"])?;
    let alternate = text(item, &["strArtistAlternate"]);
    Some(MusicArtist {
        id,
        sort_name: name.clone(),
        name,
        country: text(item, &["strCountry"]),
        disambiguation: alternate,
        image: http_url(
            item,
            &["strArtistThumb", "strArtistWideThumb", "strArtistCutout"],
        ),
        source: Some(MusicCatalogSource::TheAudioDb),
    })
}

fn album_from(item: &Value) -> Option<MusicAlbum> {
    let id = numeric_id(item, &["idAlbum", "id"])?;
    let title = text(item, &["strAlbum", "name"])?;
    Some(MusicAlbum {
        id,
        title,
        artist_id: numeric_id(item, &["idArtist"]),
        artist_name: text(item, &["strArtist"]).unwrap_or_default(),
        release_date: text(item, &["strReleaseDate", "intYearReleased"]),
        release_type: text(item, &["strReleaseFormat"]),
        track_count: None,
        cover: http_url(
            item,
            &[
                "strAlbumThumbHQ",
                "strAlbumThumb",
                "strAlbum3DCase",
                "strAlbumCDart",
            ],
        ),
        source: Some(MusicCatalogSource::TheAudioDb),
    })
}

fn numeric_id(item: &Value, keys: &[&str]) -> Option<String> {
    let text = text(item, keys)?;
    if text != "0"
        && (1..=16).contains(&text.len())
        && text.bytes().all(|byte| byte.is_ascii_digit())
    {
        Some(text)
    } else {
        None
    }
}

fn text(item: &Value, keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|key| {
        let value = item.get(*key)?;
        let text = match value {
            Value::String(text) => text.trim().to_string(),
            Value::Number(number) if number.is_i64() || number.is_u64() => number.to_string(),
            _ => return None,
        };
        if text.is_empty() || text.chars().count() > 500 || text.chars().any(char::is_control) {
            None
        } else {
            Some(text)
        }
    })
}

fn http_url(item: &Value, keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|key| {
        let text = text(item, &[*key])?;
        let url = url::Url::parse(&text).ok()?;
        matches!(url.scheme(), "http" | "https").then_some(text)
    })
}
