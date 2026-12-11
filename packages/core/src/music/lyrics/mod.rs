//! Remote lyrics lookup through credential-free providers.
//!
//! Providers run independently; a failure or empty result from one source does
//! not block the others. The highest match score wins, with provider priority
//! breaking ties (LRCLIB before AMLL when scores are equal).

mod amll;
mod lrclib;
pub(super) mod scrape;
mod theaudiodb;
mod ttml;

pub use amll::{Amll, DEFAULT_AMLL_URL};
pub use lrclib::{Lrclib, DEFAULT_LRCLIB_URL};
pub use scrape::{
    MusicLyricsBatchItem, MusicLyricsBatchResult, MusicLyricsPolicy, MusicLyricsScrapeRequest,
    MusicLyricsScrapeResult,
};
pub use theaudiodb::{TheAudioDb, DEFAULT_THEAUDIODB_URL};

use super::MusicCatalogSource;
use crate::{AppError, Engine, Result};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;
use ts_rs::TS;
use unicode_casefold::UnicodeCaseFold;
use unicode_normalization::{char::is_combining_mark, UnicodeNormalization};

static NON_WORD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[^\w]+").expect("static lyrics normalize pattern"));
static ISRC: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Z]{2}[A-Z0-9]{3}\d{7}$").expect("static ISRC pattern"));

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicLyricsQuery {
    pub title: String,
    pub artist: String,
    #[serde(default)]
    pub album: String,
    #[serde(default)]
    pub duration_seconds: Option<u32>,
    #[serde(default)]
    pub isrc: String,
    #[serde(default)]
    pub version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicLyrics {
    pub provider: String,
    pub provider_id: String,
    pub instrumental: bool,
    pub plain_lyrics: Option<String>,
    pub synced_lyrics: Option<String>,
    #[serde(default)]
    pub lyricsfile: Option<String>,
    pub match_score: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicLyricsLookup {
    pub lyrics: Option<MusicLyrics>,
}

impl MusicLyricsQuery {
    pub fn validate(&self) -> Result<()> {
        for (label, value, max) in [
            ("title", self.title.as_str(), 300usize),
            ("artist", self.artist.as_str(), 300),
            ("album", self.album.as_str(), 300),
            ("version", self.version.as_str(), 120),
            ("isrc", self.isrc.as_str(), 32),
        ] {
            if value.chars().count() > max || value.chars().any(char::is_control) {
                return Err(AppError::new(
                    "validation",
                    format!("Invalid lyrics {label}."),
                ));
            }
        }
        let has_text = !self.title.trim().is_empty() && !self.artist.trim().is_empty();
        let has_isrc = !normalize_isrc(&self.isrc).is_empty();
        if !has_text && !has_isrc {
            return Err(AppError::new(
                "validation",
                "Enter a track title and artist, or a valid ISRC, for lyrics lookup.",
            ));
        }
        if self
            .duration_seconds
            .is_some_and(|value| value == 0 || value > 24 * 60 * 60)
        {
            return Err(AppError::new(
                "validation",
                "Lyrics duration must be between 1 second and 24 hours.",
            ));
        }
        Ok(())
    }

    pub(crate) fn search_title(&self) -> String {
        let title = self.title.trim();
        let version = self.version.trim();
        if version.is_empty() {
            return title.to_owned();
        }
        let suffix = title.rsplit_once([']', '）', ')']).and_then(|(head, _)| {
            head.rsplit_once(['[', '（', '('])
                .map(|(_, inner)| normalize(inner.trim()))
        });
        if suffix.as_deref() == Some(normalize(version).as_str()) {
            title.to_owned()
        } else if title.is_empty() {
            String::new()
        } else {
            format!("{title} ({version})")
        }
    }

    pub(crate) fn artists(&self) -> Vec<String> {
        self.artist
            .split(['/', ';', '、'])
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
            .collect()
    }
}

pub(crate) fn normalize(value: &str) -> String {
    let folded: String = value
        .nfkc()
        .case_fold()
        .filter(|c| !is_combining_mark(*c))
        .collect();
    let hans = zhconv::zhconv(&folded, zhconv::Variant::ZhHans);
    NON_WORD.replace_all(&hans, "").into_owned()
}

pub(crate) fn normalize_isrc(value: &str) -> String {
    let compact: String = value
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .collect::<String>()
        .to_ascii_uppercase();
    if ISRC.is_match(&compact) {
        compact
    } else {
        String::new()
    }
}

fn provider_priority(provider: &str) -> u32 {
    match provider {
        "lrclib" => 20,
        "amll" => 15,
        "theaudiodb" => 10,
        _ => 0,
    }
}

fn pick_best(candidates: Vec<MusicLyrics>) -> Option<MusicLyrics> {
    candidates.into_iter().max_by(|left, right| {
        left.match_score.cmp(&right.match_score).then_with(|| {
            provider_priority(&left.provider).cmp(&provider_priority(&right.provider))
        })
    })
}

pub struct LyricsSources<'a> {
    pub lrclib_url: &'a str,
    pub amll_url: &'a str,
    pub theaudiodb_url: &'a str,
    pub theaudiodb_key: Option<&'a str>,
    /// Saved catalog order. TheAudioDB lyrics run only when that source is present.
    pub catalog_sources: &'a [MusicCatalogSource],
}

pub async fn lookup(
    sources: LyricsSources<'_>,
    query: &MusicLyricsQuery,
) -> Result<MusicLyricsLookup> {
    query.validate()?;
    let mut candidates = Vec::new();
    if !sources.lrclib_url.trim().is_empty()
        && !query.title.trim().is_empty()
        && !query.artist.trim().is_empty()
    {
        match Lrclib::new(sources.lrclib_url)?.lookup(query).await {
            Ok(Some(lyrics)) => candidates.push(lyrics),
            Ok(None) => {}
            Err(error) if error.code == "busy" || error.code == "lyrics_response" => {}
            Err(error) => return Err(error),
        }
    }
    if !sources.amll_url.trim().is_empty() {
        match Amll::new(sources.amll_url)?.lookup(query).await {
            Ok(Some(lyrics)) => candidates.push(lyrics),
            Ok(None) => {}
            Err(error) if error.code == "busy" || error.code == "lyrics_response" => {}
            Err(error) => return Err(error),
        }
    }
    // Catalog lyrics follow the saved source order. LRCLIB and AMLL stay on
    // their own ranking and are not catalog sources. A TheAudioDB failure keeps
    // lyrics already collected and does not block a later catalog source.
    for source in sources.catalog_sources {
        if *source != MusicCatalogSource::TheAudioDb {
            continue;
        }
        let Some(api_key) = sources
            .theaudiodb_key
            .map(str::trim)
            .filter(|value| !value.is_empty())
        else {
            continue;
        };
        if sources.theaudiodb_url.trim().is_empty()
            || query.title.trim().is_empty()
            || query.artist.trim().is_empty()
        {
            continue;
        }
        let provider = match TheAudioDb::new(sources.theaudiodb_url, api_key) {
            Ok(provider) => provider,
            Err(error) => {
                tracing::warn!(source = "theaudiodb", code = %error.code, "Music lyrics source failed");
                continue;
            }
        };
        match provider.lookup(query).await {
            Ok(Some(lyrics)) => candidates.push(lyrics),
            Ok(None) => {}
            Err(error) => {
                tracing::warn!(source = "theaudiodb", code = %error.code, "Music lyrics source failed");
            }
        }
    }
    Ok(MusicLyricsLookup {
        lyrics: pick_best(candidates),
    })
}

impl Engine {
    pub async fn lookup_music_lyrics(&self, query: MusicLyricsQuery) -> Result<MusicLyricsLookup> {
        let settings = self.settings()?;
        let key = self.vault.get("theaudiodb_api_key").ok();
        let catalog_sources = self.active_music_catalog_sources()?;
        lookup(
            LyricsSources {
                lrclib_url: &settings.lrclib_url,
                amll_url: &settings.amll_url,
                theaudiodb_url: &settings.theaudiodb_url,
                theaudiodb_key: key.as_deref(),
                catalog_sources: &catalog_sources,
            },
            &query,
        )
        .await
    }
}
