//! Fanart.tv fill-missing poster/backdrop URLs and media-level scrape aliases.
use crate::{models::MediaMetadata, providers::http::get, AppError, Result};
use reqwest::Client;
use serde_json::Value;

const DEFAULT_BASE: &str = "https://webservice.fanart.tv/v3";

pub struct Fanart {
    pub client: Client,
    pub base: String,
    pub api_key: String,
    pub languages: Vec<String>,
}

/// Per-season Fanart URLs collected from a show inventory (season 1–99).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FanartSeasonArt {
    pub season: u32,
    pub poster: Option<String>,
    pub banner: Option<String>,
    pub thumb: Option<String>,
}

/// Extra scrape destinations from Fanart (media-level aliases and confirmed-season art).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FanartExtras {
    pub banner: Option<String>,
    pub clearart: Option<String>,
    pub thumb: Option<String>,
    pub logo: Option<String>,
    /// Movie disc art (`moviedisc` / `cdart`).
    pub disc: Option<String>,
    /// Landscape image; movies/TV media level, falls back from/to thumb when one is missing.
    pub landscape: Option<String>,
    /// Poster for the confirmed TV season (`seasonposter` filtered by season number).
    pub season_poster: Option<String>,
    /// Banner for the confirmed TV season (`seasonbanner`).
    pub season_banner: Option<String>,
    /// Landscape thumb for the confirmed TV season (`seasonthumb`).
    pub season_thumb: Option<String>,
    /// Bounded inventory of season artwork for optional multi-season dumps.
    pub season_inventory: Vec<FanartSeasonArt>,
}

impl Fanart {
    pub fn new(client: Client, api_key: String, languages: Vec<String>) -> Self {
        Self {
            client,
            base: DEFAULT_BASE.into(),
            api_key,
            languages,
        }
    }

    /// Fill empty poster/backdrop and return media-level aliases plus an optional season poster.
    pub async fn enrich(
        &self,
        metadata: &mut MediaMetadata,
        season: Option<u32>,
    ) -> Result<FanartExtras> {
        let Some(payload) = self.fetch(metadata).await? else {
            return Ok(FanartExtras::default());
        };
        let movie = metadata.media.kind == "movie";
        if metadata.media.poster.is_none() {
            let key = if movie { "movieposter" } else { "tvposter" };
            if let Some(url) = pick_best(payload.get(key), &self.languages) {
                metadata.media.poster = Some(url);
            }
        }
        if metadata.media.backdrop.is_none() {
            let key = if movie {
                "moviebackground"
            } else {
                "showbackground"
            };
            if let Some(url) = pick_best(payload.get(key), &self.languages) {
                metadata.media.backdrop = Some(url);
            }
        }
        let mut extras = media_extras(&payload, movie, &self.languages);
        if !movie {
            extras.season_inventory = season_inventory(&payload, &self.languages);
            if let Some(number) = season {
                extras.season_poster =
                    season_image(payload.get("seasonposter"), number, &self.languages);
                extras.season_banner =
                    season_image(payload.get("seasonbanner"), number, &self.languages);
                extras.season_thumb =
                    season_image(payload.get("seasonthumb"), number, &self.languages);
            }
        }
        Ok(extras)
    }

    /// Fill empty poster/backdrop only; never overwrite TMDB (or prior) URLs.
    pub async fn fill_missing(&self, metadata: &mut MediaMetadata) -> Result<()> {
        let _ = self.enrich(metadata, None).await?;
        Ok(())
    }

    async fn fetch(&self, metadata: &MediaMetadata) -> Result<Option<Value>> {
        let Some((path, id)) = query_id(metadata) else {
            return Ok(None);
        };
        let url = format!("{}/{}/{}", self.base.trim_end_matches('/'), path, id);
        let response = match get(
            &self.client,
            &url,
            &[],
            &[("api_key", self.api_key.as_str())],
        )
        .await
        {
            Ok(response) => response,
            Err(error) if matches!(error.code.as_str(), "authentication" | "service_response") => {
                return Ok(None);
            }
            Err(error) => return Err(error),
        };
        let body = response.bytes().await?;
        if body.len() > 4 * 1024 * 1024 {
            return Err(AppError::new(
                "service_response",
                "Fanart response exceeds the size limit.",
            ));
        }
        let payload: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
        if payload.get("status").and_then(Value::as_str) == Some("error") {
            return Ok(None);
        }
        Ok(Some(payload))
    }
}

fn media_extras(payload: &Value, movie: bool, languages: &[String]) -> FanartExtras {
    let banner_keys = if movie {
        &["moviebanner"][..]
    } else {
        &["tvbanner"][..]
    };
    let clearart_keys = if movie {
        &["hdmovieclearart", "movieart", "hdclearart"][..]
    } else {
        &["hdclearart", "clearart"][..]
    };
    let thumb_keys = if movie {
        &["moviethumb"][..]
    } else {
        &["tvthumb"][..]
    };
    let logo_keys = if movie {
        &["hdmovielogo", "movielogo"][..]
    } else {
        &["hdtvlogo", "clearlogo", "tvlogo"][..]
    };
    let disc = if movie {
        first_best(payload, &["moviedisc", "cdart"], languages)
    } else {
        None
    };
    let thumb = first_best(payload, thumb_keys, languages);
    // Kodi/Fanart scraping aliases thumb ↔ landscape file names when only one exists.
    let landscape = thumb.clone();
    FanartExtras {
        banner: first_best(payload, banner_keys, languages),
        clearart: first_best(payload, clearart_keys, languages),
        thumb,
        logo: first_best(payload, logo_keys, languages),
        disc,
        landscape,
        season_poster: None,
        season_banner: None,
        season_thumb: None,
        season_inventory: Vec::new(),
    }
}

fn season_number(image: &Value) -> Option<u32> {
    match image.get("season")? {
        Value::String(text) => text.parse().ok(),
        Value::Number(number) => u32::try_from(number.as_u64()?).ok(),
        _ => None,
    }
    .filter(|season| (1..=99).contains(season))
}

fn season_inventory(payload: &Value, languages: &[String]) -> Vec<FanartSeasonArt> {
    use std::collections::BTreeSet;
    let mut seasons = BTreeSet::new();
    for key in ["seasonposter", "seasonbanner", "seasonthumb"] {
        if let Some(images) = payload.get(key).and_then(Value::as_array) {
            for image in images {
                if let Some(season) = season_number(image) {
                    seasons.insert(season);
                }
            }
        }
    }
    seasons
        .into_iter()
        .take(40)
        .map(|season| FanartSeasonArt {
            season,
            poster: season_image(payload.get("seasonposter"), season, languages),
            banner: season_image(payload.get("seasonbanner"), season, languages),
            thumb: season_image(payload.get("seasonthumb"), season, languages),
        })
        .filter(|art| art.poster.is_some() || art.banner.is_some() || art.thumb.is_some())
        .collect()
}

fn first_best(payload: &Value, keys: &[&str], languages: &[String]) -> Option<String> {
    keys.iter()
        .find_map(|key| pick_best(payload.get(*key), languages))
}

fn season_image(images: Option<&Value>, season: u32, languages: &[String]) -> Option<String> {
    let images = images?.as_array()?;
    let wanted = season.to_string();
    let filtered: Vec<Value> = images
        .iter()
        .filter(|image| {
            image
                .get("season")
                .map(|value| match value {
                    Value::String(text) => text == &wanted || text.parse::<u32>() == Ok(season),
                    Value::Number(number) => number.as_u64() == Some(u64::from(season)),
                    _ => false,
                })
                .unwrap_or(false)
        })
        .cloned()
        .collect();
    pick_best(Some(&Value::Array(filtered)), languages)
}

fn query_id(metadata: &MediaMetadata) -> Option<(&'static str, u32)> {
    if metadata.media.kind == "movie" {
        Some(("movies", metadata.media.id))
    } else if metadata.media.kind == "tv" {
        metadata.tvdb_id.map(|id| ("tv", id))
    } else {
        None
    }
}

pub fn parse_languages(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty() && part.len() <= 16)
        .map(str::to_owned)
        .take(8)
        .collect()
}

fn pick_best(images: Option<&Value>, languages: &[String]) -> Option<String> {
    let images = images?.as_array()?;
    if images.is_empty() {
        return None;
    }
    let mut preferences = languages.to_vec();
    for fallback in ["zh", "en"] {
        if !preferences.iter().any(|lang| lang == fallback) {
            preferences.push(fallback.into());
        }
    }
    for lang in &preferences {
        if let Some(url) = best_for_lang(images, Some(lang)) {
            return Some(url);
        }
    }
    best_for_lang(images, None)
}

fn best_for_lang(images: &[Value], lang: Option<&str>) -> Option<String> {
    let mut best: Option<(i64, String)> = None;
    for image in images {
        if let Some(expected) = lang {
            if image.get("lang").and_then(Value::as_str) != Some(expected) {
                continue;
            }
        }
        let url = image.get("url").and_then(Value::as_str)?.to_owned();
        if url.is_empty() || url.len() > 2048 || !url.starts_with("https://") {
            continue;
        }
        let likes = image
            .get("likes")
            .and_then(|value| {
                value
                    .as_i64()
                    .or_else(|| value.as_str().and_then(|text| text.parse().ok()))
            })
            .unwrap_or(0);
        if best
            .as_ref()
            .is_none_or(|(best_likes, _)| likes > *best_likes)
        {
            best = Some((likes, url));
        }
    }
    best.map(|(_, url)| url)
}

#[cfg(test)]
#[path = "../../tests/unit/providers/fanart.rs"]
mod tests;
