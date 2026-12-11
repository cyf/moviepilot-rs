//! AMLL TTML API: ISRC lookup, strict search matching, and detail download.

use super::ttml::{lyricsfile_yaml, parse_ttml};
use super::{normalize, normalize_isrc, MusicLyrics, MusicLyricsQuery};
use crate::{AppError, Result};
use reqwest::Client;
use serde_json::Value;
use std::time::Duration;

const MAX_BODY: usize = 1024 * 1024;
const PAGE_SIZE: usize = 20;
const DOWNLOAD_LIMIT: usize = 3;
pub const DEFAULT_AMLL_URL: &str = "https://api.amll.dev";

fn text_values(payload: &Value, key: &str) -> Vec<String> {
    payload
        .get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .collect()
}

fn lyric_id(payload: &Value) -> Option<String> {
    match &payload["id"] {
        Value::Number(number) => number
            .as_u64()
            .or_else(|| number.as_i64().and_then(|value| u64::try_from(value).ok()))
            .filter(|value| (1..2u64.pow(53)).contains(value))
            .map(|value| value.to_string()),
        Value::String(value) => value
            .parse::<u64>()
            .ok()
            .filter(|value| (1..2u64.pow(53)).contains(value))
            .map(|value| value.to_string()),
        _ => None,
    }
}

fn match_score(query: &MusicLyricsQuery, payload: &Value) -> u32 {
    let title = query.search_title();
    let artists = query.artists();
    let album = query.album.trim();
    if title.is_empty() || artists.is_empty() {
        return 0;
    }
    let titles: std::collections::HashSet<_> = text_values(payload, "musicNames")
        .into_iter()
        .map(|value| normalize(&value))
        .collect();
    if !titles.contains(&normalize(&title)) {
        return 0;
    }
    let source_artists: std::collections::HashSet<_> = text_values(payload, "artistNames")
        .into_iter()
        .map(|value| normalize(&value))
        .collect();
    let expected_artists: std::collections::HashSet<_> =
        artists.iter().map(|value| normalize(value)).collect();
    if !expected_artists.is_subset(&source_artists) {
        return 0;
    }
    if !album.is_empty() {
        let albums: std::collections::HashSet<_> = text_values(payload, "albumNames")
            .into_iter()
            .map(|value| normalize(&value))
            .collect();
        if !albums.contains(&normalize(album)) {
            return 0;
        }
        return 95;
    }
    90
}

fn to_lyrics(query: &MusicLyricsQuery, payload: &Value, score: u32) -> Option<MusicLyrics> {
    if payload.get("format").and_then(Value::as_str) != Some("ttml") {
        return None;
    }
    let provider_id = lyric_id(payload)?;
    let content = payload.get("lyrics").and_then(Value::as_str)?;
    let parsed = parse_ttml(content)?;
    let title = {
        let search = query.search_title();
        if !search.trim().is_empty() {
            search
        } else {
            text_values(payload, "musicNames")
                .into_iter()
                .next()
                .unwrap_or_default()
        }
    };
    let artist = {
        let artists = query.artists();
        if !artists.is_empty() {
            artists.join(" / ")
        } else {
            text_values(payload, "artistNames").join(" / ")
        }
    };
    if title.trim().is_empty() || artist.trim().is_empty() {
        return None;
    }
    let lyricsfile = if parsed.synced_lyrics.is_some() {
        lyricsfile_yaml(
            &title,
            &artist,
            parsed.language.as_deref(),
            &parsed.timed_lines,
        )
    } else {
        None
    };
    Some(MusicLyrics {
        provider: "amll".into(),
        provider_id,
        instrumental: false,
        plain_lyrics: Some(parsed.plain_lyrics),
        synced_lyrics: parsed.synced_lyrics,
        lyricsfile,
        match_score: score,
    })
}

pub struct Amll {
    client: Client,
    base: url::Url,
}

impl Amll {
    pub fn new(base_url: &str) -> Result<Self> {
        let raw = base_url.trim().trim_end_matches('/');
        if raw.is_empty() {
            return Err(AppError::new("validation", "Enter a valid AMLL base URL."));
        }
        let base = url::Url::parse(raw)
            .map_err(|_| AppError::new("validation", "Enter a valid AMLL base URL."))?;
        if !matches!(base.scheme(), "http" | "https") || base.host_str().is_none() {
            return Err(AppError::new(
                "validation",
                "AMLL base URL must be an http(s) origin.",
            ));
        }
        let client = Client::builder()
            .timeout(Duration::from_secs(10))
            .connect_timeout(Duration::from_secs(8))
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        Ok(Self { client, base })
    }

    fn endpoint(&self, path: &str) -> Result<url::Url> {
        self.base
            .join(path.trim_start_matches('/'))
            .map_err(|_| AppError::new("validation", "Invalid AMLL request path."))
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
                "AMLL rate-limited the request. Try again shortly.",
            ));
        }
        if !status.is_success() {
            return Err(AppError::new(
                "lyrics_response",
                "AMLL rejected the lyrics request.",
            ));
        }
        let bytes = response.bytes().await?;
        if bytes.len() > MAX_BODY {
            return Err(AppError::new(
                "lyrics_response",
                "AMLL response exceeded its size limit.",
            ));
        }
        let payload: Value = serde_json::from_slice(&bytes)
            .map_err(|_| AppError::new("lyrics_response", "AMLL returned invalid JSON."))?;
        if payload.get("status").and_then(Value::as_u64) != Some(200) {
            return Ok(None);
        }
        Ok(payload.get("data").cloned().filter(Value::is_object))
    }

    async fn get_by_id(&self, id: &str) -> Result<Option<Value>> {
        self.json("v1/lyrics/get", &[("id", id.to_owned())]).await
    }

    async fn get_by_isrc(&self, isrc: &str) -> Result<Option<Value>> {
        self.json("v1/lyrics/get", &[("isrc", isrc.to_owned())])
            .await
    }

    async fn search(&self, query: &MusicLyricsQuery) -> Result<Option<Value>> {
        let title = query.search_title();
        let artists = query.artists();
        if title.is_empty() || artists.is_empty() {
            return Ok(None);
        }
        let mut params = vec![
            ("musicName", title),
            ("page", "1".into()),
            ("pageSize", PAGE_SIZE.to_string()),
            ("artistName", artists[0].clone()),
        ];
        let album = query.album.trim();
        if !album.is_empty() {
            params.push(("albumName", album.to_owned()));
        }
        self.json("v1/lyrics/search", &params).await
    }

    pub async fn lookup(&self, query: &MusicLyricsQuery) -> Result<Option<MusicLyrics>> {
        let isrc = normalize_isrc(&query.isrc);
        if !isrc.is_empty() {
            if let Some(payload) = self.get_by_isrc(&isrc).await? {
                let isrcs: std::collections::HashSet<_> = text_values(&payload, "isrcs")
                    .into_iter()
                    .map(|value| normalize_isrc(&value))
                    .collect();
                if isrcs.contains(&isrc) {
                    if let Some(lyrics) = to_lyrics(query, &payload, 100) {
                        return Ok(Some(lyrics));
                    }
                }
            }
        }

        let Some(response) = self.search(query).await? else {
            return Ok(None);
        };
        let items = response
            .get("items")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut requested = std::collections::HashSet::new();
        for item in items.into_iter().take(PAGE_SIZE) {
            if match_score(query, &item) == 0 {
                continue;
            }
            let Some(identifier) = lyric_id(&item) else {
                continue;
            };
            if !requested.insert(identifier.clone()) {
                continue;
            }
            if let Some(payload) = self.get_by_id(&identifier).await? {
                if lyric_id(&payload).as_deref() == Some(identifier.as_str()) {
                    let score = match_score(query, &payload);
                    if score > 0 {
                        if let Some(lyrics) = to_lyrics(query, &payload, score) {
                            return Ok(Some(lyrics));
                        }
                    }
                }
            }
            if requested.len() >= DOWNLOAD_LIMIT {
                break;
            }
        }
        Ok(None)
    }
}
