//! LRCLIB exact `/api/get` with ranked `/api/search` fallback.

use super::{normalize, MusicLyrics, MusicLyricsQuery};
use crate::{AppError, Result};
use reqwest::Client;
use serde_json::Value;
use std::time::Duration;

const MAX_BODY: usize = 1024 * 1024;
pub const DEFAULT_LRCLIB_URL: &str = "https://lrclib.net";

fn compatible(expected: &str, candidate: &str) -> bool {
    !expected.is_empty()
        && !candidate.is_empty()
        && (expected.contains(candidate) || candidate.contains(expected))
}

fn optional_text(value: &Value) -> Option<String> {
    value
        .as_str()
        .map(str::trim)
        .filter(|value| !value.is_empty() && value.len() <= 512 * 1024)
        .map(str::to_owned)
}

fn optional_duration(value: &Value) -> Option<u32> {
    value
        .as_f64()
        .or_else(|| value.as_u64().map(|value| value as f64))
        .or_else(|| value.as_i64().map(|value| value as f64))
        .or_else(|| value.as_str()?.parse().ok())
        .map(|value| value.round() as i64)
        .and_then(|value| u32::try_from(value).ok())
        .filter(|value| *value > 0 && *value <= 24 * 60 * 60)
}

fn to_lyrics(payload: &Value, match_score: u32) -> Result<Option<MusicLyrics>> {
    if !payload.is_object() || payload.as_object().is_some_and(serde_json::Map::is_empty) {
        return Ok(None);
    }
    let Some(provider_id) = payload["id"]
        .as_u64()
        .or_else(|| {
            payload["id"]
                .as_i64()
                .and_then(|value| u64::try_from(value).ok())
        })
        .or_else(|| payload["id"].as_str()?.parse().ok())
        .filter(|value| *value > 0)
        .map(|value| value.to_string())
    else {
        return Err(AppError::new(
            "lyrics_response",
            "LRCLIB returned an invalid lyrics identity.",
        ));
    };
    let plain_lyrics = optional_text(&payload["plainLyrics"]);
    let synced_lyrics = optional_text(&payload["syncedLyrics"]);
    let instrumental = payload["instrumental"].as_bool().unwrap_or(false);
    if !instrumental && plain_lyrics.is_none() && synced_lyrics.is_none() {
        return Ok(None);
    }
    Ok(Some(MusicLyrics {
        provider: "lrclib".into(),
        provider_id,
        instrumental,
        plain_lyrics,
        synced_lyrics,
        lyricsfile: None,
        match_score,
    }))
}

fn select_result(
    results: &[Value],
    title: &str,
    artist: &str,
    album: &str,
    duration: Option<u32>,
) -> Option<Value> {
    let expected_title = normalize(title);
    let expected_artist = normalize(artist);
    let expected_album = normalize(album);
    let mut ranked = Vec::new();
    for item in results.iter().take(100) {
        if normalize(item["trackName"].as_str().unwrap_or_default()) != expected_title {
            continue;
        }
        let candidate_artist = normalize(item["artistName"].as_str().unwrap_or_default());
        if !compatible(&expected_artist, &candidate_artist) {
            continue;
        }
        let candidate_duration = optional_duration(&item["duration"]);
        if duration
            .zip(candidate_duration)
            .is_some_and(|(expected, candidate)| expected.abs_diff(candidate) > 2)
        {
            continue;
        }
        let mut score = 4;
        if candidate_artist == expected_artist {
            score += 3;
        }
        if !expected_album.is_empty()
            && normalize(item["albumName"].as_str().unwrap_or_default()) == expected_album
        {
            score += 2;
        }
        if duration
            .zip(candidate_duration)
            .is_some_and(|(expected, candidate)| expected.abs_diff(candidate) <= 2)
        {
            score += 3;
        }
        ranked.push((score, item.clone()));
    }
    ranked.sort_by_key(|left| std::cmp::Reverse(left.0));
    ranked.into_iter().next().map(|(_, item)| item)
}

pub struct Lrclib {
    client: Client,
    base: url::Url,
}

impl Lrclib {
    pub fn new(base_url: &str) -> Result<Self> {
        let raw = base_url.trim().trim_end_matches('/');
        let base = url::Url::parse(raw)
            .map_err(|_| AppError::new("validation", "Enter a valid LRCLIB base URL."))?;
        if !matches!(base.scheme(), "http" | "https") || base.host_str().is_none() {
            return Err(AppError::new(
                "validation",
                "LRCLIB base URL must be an http(s) origin.",
            ));
        }
        let client = Client::builder()
            .timeout(Duration::from_secs(20))
            .connect_timeout(Duration::from_secs(8))
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        Ok(Self { client, base })
    }

    fn endpoint(&self, path: &str) -> Result<url::Url> {
        self.base
            .join(path.trim_start_matches('/'))
            .map_err(|_| AppError::new("validation", "Invalid LRCLIB request path."))
    }

    async fn json(&self, path: &str, params: &[(&str, String)]) -> Result<Option<Value>> {
        let response = self
            .client
            .get(self.endpoint(path)?)
            .header("Accept", "application/json")
            .header("User-Agent", "MoviePilot-Desktop/0.1")
            .query(params)
            .send()
            .await?;
        let status = response.status();
        if status.as_u16() == 404 {
            return Ok(Some(Value::Object(Default::default())));
        }
        if status.as_u16() == 429 || status.as_u16() == 503 {
            return Err(AppError::new(
                "busy",
                "LRCLIB rate-limited the request. Try again shortly.",
            ));
        }
        if !status.is_success() {
            return Err(AppError::new(
                "lyrics_response",
                "LRCLIB rejected the lyrics request.",
            ));
        }
        let bytes = response.bytes().await?;
        if bytes.len() > MAX_BODY {
            return Err(AppError::new(
                "lyrics_response",
                "LRCLIB response exceeded its size limit.",
            ));
        }
        Ok(Some(serde_json::from_slice(&bytes).map_err(|_| {
            AppError::new("lyrics_response", "LRCLIB returned invalid JSON.")
        })?))
    }

    pub async fn lookup(&self, query: &MusicLyricsQuery) -> Result<Option<MusicLyrics>> {
        let title = query.title.trim();
        let artist = query.artist.trim();
        let album = query.album.trim();
        if title.is_empty() || artist.is_empty() {
            return Ok(None);
        }
        let mut exact = vec![
            ("track_name", title.to_owned()),
            ("artist_name", artist.to_owned()),
        ];
        if !album.is_empty() {
            exact.push(("album_name", album.to_owned()));
        }
        if let Some(duration) = query.duration_seconds {
            exact.push(("duration", duration.to_string()));
        }
        if let Some(payload) = self.json("api/get", &exact).await? {
            if let Some(lyrics) = to_lyrics(&payload, 100)? {
                return Ok(Some(lyrics));
            }
        }
        let mut search = vec![
            ("track_name", title.to_owned()),
            ("artist_name", artist.to_owned()),
        ];
        if !album.is_empty() {
            search.push(("album_name", album.to_owned()));
        }
        let Some(results) = self.json("api/search", &search).await? else {
            return Ok(None);
        };
        let rows = results.as_array().cloned().unwrap_or_default();
        let Some(payload) = select_result(&rows, title, artist, album, query.duration_seconds)
        else {
            return Ok(None);
        };
        to_lyrics(&payload, 90)
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/music/lyrics/lrclib.rs"]
mod tests;
