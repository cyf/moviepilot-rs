//! TheAudioDB track search with plain `strTrackLyrics` fallback.

use super::{normalize, MusicLyrics, MusicLyricsQuery};
use crate::{AppError, Result};
use reqwest::Client;
use serde_json::Value;
use std::time::Duration;

const MAX_BODY: usize = 1024 * 1024;
pub const DEFAULT_THEAUDIODB_URL: &str = "https://www.theaudiodb.com/api/v1/json";

fn text(value: &Value) -> Option<String> {
    value
        .as_str()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

fn match_score(query: &MusicLyricsQuery, item: &Value) -> u32 {
    let title = query.search_title();
    let artists = query.artists();
    let album = query.album.trim();
    if title.is_empty() || artists.is_empty() {
        return 0;
    }
    let Some(track) = text(&item["strTrack"]).or_else(|| text(&item["name"])) else {
        return 0;
    };
    if normalize(&track) != normalize(&title) {
        let alternate = text(&item["strTrackAlternate"]).unwrap_or_default();
        if alternate.is_empty() || normalize(&alternate) != normalize(&title) {
            return 0;
        }
    }
    let source_artist = text(&item["strArtist"]).unwrap_or_default();
    let expected: std::collections::HashSet<_> =
        artists.iter().map(|value| normalize(value)).collect();
    let mut source = std::collections::HashSet::new();
    if !source_artist.is_empty() {
        source.insert(normalize(&source_artist));
    }
    if !expected.is_subset(&source) {
        return 0;
    }
    if !album.is_empty() {
        let source_album = text(&item["strAlbum"]).unwrap_or_default();
        if source_album.is_empty() || normalize(&source_album) != normalize(album) {
            return 0;
        }
        return 85;
    }
    80
}

fn to_lyrics(item: &Value, score: u32) -> Option<MusicLyrics> {
    let lyrics = text(&item["strTrackLyrics"])?;
    if lyrics.len() > 512 * 1024 {
        return None;
    }
    let provider_id = text(&item["idTrack"])
        .or_else(|| text(&item["id"]))
        .filter(|value| value.chars().all(|c| c.is_ascii_digit()) && value != "0")?;
    Some(MusicLyrics {
        provider: "theaudiodb".into(),
        provider_id,
        instrumental: false,
        plain_lyrics: Some(lyrics),
        synced_lyrics: None,
        lyricsfile: None,
        match_score: score,
    })
}

pub struct TheAudioDb {
    client: Client,
    base: url::Url,
    api_key: String,
}

impl TheAudioDb {
    pub fn new(base_url: &str, api_key: &str) -> Result<Self> {
        let key = api_key.trim();
        if key.is_empty()
            || key.len() > 128
            || key
                .chars()
                .any(|c| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
        {
            return Err(AppError::new(
                "validation",
                "Enter a valid TheAudioDB API key.",
            ));
        }
        let raw = base_url.trim().trim_end_matches('/');
        let base = url::Url::parse(raw)
            .map_err(|_| AppError::new("validation", "Enter a valid TheAudioDB base URL."))?;
        if !matches!(base.scheme(), "http" | "https") || base.host_str().is_none() {
            return Err(AppError::new(
                "validation",
                "TheAudioDB base URL must be an http(s) origin.",
            ));
        }
        let client = Client::builder()
            .timeout(Duration::from_secs(30))
            .connect_timeout(Duration::from_secs(8))
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        Ok(Self {
            client,
            base,
            api_key: key.to_owned(),
        })
    }

    fn endpoint(&self, path: &str) -> Result<url::Url> {
        let joined = format!(
            "{}/{}/{}",
            self.base.as_str().trim_end_matches('/'),
            self.api_key,
            path.trim_start_matches('/')
        );
        url::Url::parse(&joined)
            .map_err(|_| AppError::new("validation", "Invalid TheAudioDB request path."))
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
            return Ok(None);
        }
        if status.as_u16() == 429 || status.as_u16() == 503 {
            return Err(AppError::new(
                "busy",
                "TheAudioDB rate-limited the request. Try again shortly.",
            ));
        }
        if !status.is_success() {
            return Err(AppError::new(
                "lyrics_response",
                "TheAudioDB rejected the lyrics request.",
            ));
        }
        let bytes = response.bytes().await?;
        if bytes.len() > MAX_BODY {
            return Err(AppError::new(
                "lyrics_response",
                "TheAudioDB response exceeded its size limit.",
            ));
        }
        if bytes.is_empty() {
            return Ok(None);
        }
        let payload: Value = serde_json::from_slice(&bytes)
            .map_err(|_| AppError::new("lyrics_response", "TheAudioDB returned invalid JSON."))?;
        if !payload.is_object()
            || payload.get("error").is_some()
            || payload.get("success") == Some(&Value::Bool(false))
        {
            return Err(AppError::new(
                "lyrics_response",
                "TheAudioDB returned an invalid response.",
            ));
        }
        Ok(Some(payload))
    }

    pub async fn lookup(&self, query: &MusicLyricsQuery) -> Result<Option<MusicLyrics>> {
        let title = query.search_title();
        let artists = query.artists();
        if title.is_empty() || artists.is_empty() {
            return Ok(None);
        }
        let Some(payload) = self
            .json(
                "searchtrack.php",
                &[("t", title), ("s", artists[0].clone())],
            )
            .await?
        else {
            return Ok(None);
        };
        let tracks = payload
            .get("track")
            .or_else(|| payload.get("tracks"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut best: Option<MusicLyrics> = None;
        for item in tracks.into_iter().take(50) {
            let score = match match_score(query, &item) {
                0 => continue,
                score => score,
            };
            let Some(lyrics) = to_lyrics(&item, score) else {
                continue;
            };
            if best
                .as_ref()
                .is_none_or(|current| lyrics.match_score > current.match_score)
            {
                best = Some(lyrics);
            }
        }
        Ok(best)
    }
}
