//! Provider-neutral metadata and bounded TMDB / artwork contracts.
use crate::{
    models::*,
    providers::{endpoint, get, ArtworkProvider, Tmdb},
    AppError, Result,
};
use async_trait::async_trait;
use serde_json::Value;

fn text(v: &Value, key: &str) -> String {
    v[key].as_str().unwrap_or_default().into()
}
pub(crate) fn imdb_id(value: &Value) -> Result<Option<String>> {
    let id = value
        .get("imdb_id")
        .filter(|v| !v.is_null() && *v != "")
        .or_else(|| value.get("external_ids").and_then(|v| v.get("imdb_id")));
    match id {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(id)) if id.is_empty() => Ok(None),
        Some(Value::String(id)) if crate::search::valid_imdb_id(id) => Ok(Some(id.clone())),
        _ => Err(AppError::new(
            "metadata_response",
            "Metadata returned an invalid IMDb ID.",
        )),
    }
}
pub(crate) fn number(v: &Value, key: &str) -> Option<u32> {
    v[key].as_u64().and_then(|v| v.try_into().ok())
}
fn strings(v: &Value, key: &str) -> Vec<String> {
    v.as_array()
        .into_iter()
        .flatten()
        .take(30)
        .filter_map(|v| v[key].as_str().filter(|s| !s.is_empty()).map(str::to_owned))
        .collect()
}
fn crew(v: &Value, jobs: &[&str]) -> Vec<String> {
    let mut names = Vec::new();
    for entry in v.as_array().into_iter().flatten() {
        if jobs.contains(&entry["job"].as_str().unwrap_or_default()) {
            let name = text(entry, "name");
            if !name.is_empty() && !names.contains(&name) && names.len() < 30 {
                names.push(name);
            }
        }
    }
    names
}
pub(crate) fn tmdb_image(v: &Value, key: &str, size: &str) -> Option<String> {
    let file = v[key].as_str()?;
    // TMDB images are a single opaque filename; never accept an arbitrary origin or path.
    let filename = file.strip_prefix('/')?;
    if filename.is_empty()
        || !filename
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
        || !(filename.ends_with(".jpg") || filename.ends_with(".png"))
    {
        return None;
    }
    Some(format!("https://image.tmdb.org/t/p/{size}/{filename}"))
}

fn tmdb_language(language: &str) -> &str {
    match language {
        "zh" | "zh-Hans" => "zh-CN",
        "en" | "en-US" => "en-US",
        code if language_code(code) => code,
        _ => "en-US",
    }
}

fn language_code(value: &str) -> bool {
    value.len() == 2 && value.bytes().all(|byte| byte.is_ascii_lowercase())
}

fn best_tmdb_image(rows: &Value, size: &str) -> Option<String> {
    rows.as_array()?
        .iter()
        .filter_map(|row| {
            let url = tmdb_image(row, "file_path", size)?;
            let rating = row["vote_average"].as_f64().unwrap_or_default();
            let votes = row["vote_count"].as_u64().unwrap_or_default();
            Some((url, rating, votes))
        })
        .max_by(|left, right| {
            left.1
                .total_cmp(&right.1)
                .then_with(|| left.2.cmp(&right.2))
                .then_with(|| right.0.cmp(&left.0))
        })
        .map(|(url, _, _)| url)
}
fn cast(v: &Value) -> Vec<CastMember> {
    v.as_array()
        .into_iter()
        .flatten()
        .take(30)
        .filter(|v| v["name"].as_str().is_some_and(|s| !s.is_empty()))
        .enumerate()
        .map(|(i, v)| CastMember {
            id: number(v, "id").filter(|id| *id > 0),
            name: text(v, "name"),
            role: text(v, "character"),
            order: number(v, "order").unwrap_or(i as u32),
            thumbnail: tmdb_image(v, "profile_path", "w185"),
        })
        .collect()
}
pub(crate) async fn bounded_bytes(
    mut response: reqwest::Response,
    limit: usize,
) -> Result<Vec<u8>> {
    if response.content_length().is_some_and(|v| v > limit as u64) {
        return Err(AppError::new(
            "metadata_limit",
            "Metadata or artwork exceeds its size limit.",
        ));
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if bytes.len() + chunk.len() > limit {
            return Err(AppError::new(
                "metadata_limit",
                "Metadata or artwork exceeds its size limit.",
            ));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

/// Callers validate the identity and coordinates before parsing shared episode details.
pub(crate) fn parse_episode_metadata(ep: &Value, season: u32, episode: u32) -> EpisodeMetadata {
    EpisodeMetadata {
        id: number(ep, "id").unwrap_or_default(),
        season,
        episode,
        title: text(ep, "name"),
        overview: text(ep, "overview"),
        air_date: text(ep, "air_date"),
        runtime_minutes: number(ep, "runtime"),
        rating: ep["vote_average"].as_f64().unwrap_or_default(),
        still: tmdb_image(ep, "still_path", "w1280"),
        directors: crew(&ep["crew"], &["Director"]),
        writers: crew(&ep["crew"], &["Writer", "Screenplay", "Story"]),
        cast: cast(&ep["guest_stars"]),
    }
}

impl Tmdb {
    pub(crate) async fn prefer_original_artwork(
        &self,
        media: &mut Media,
        language: &str,
    ) -> Result<()> {
        let Some(original) = media.original_language.as_deref().filter(|original| {
            language_code(original) && tmdb_language(original) != tmdb_language(language)
        }) else {
            return Ok(());
        };
        let value = self
            .json_query(&format!("{}/{}", media.kind, media.id), original, &[])
            .await?;
        if number(&value, "id") != Some(media.id) {
            return Err(AppError::new(
                "metadata_response",
                "TMDB artwork does not match the selected title.",
            ));
        }
        if let Some(poster) = tmdb_image(&value, "poster_path", "w500") {
            media.poster = Some(poster);
        }
        if let Some(backdrop) = tmdb_image(&value, "backdrop_path", "w1280") {
            media.backdrop = Some(backdrop);
        }
        Ok(())
    }

    pub(crate) async fn fill_main_artwork(&self, media: &mut Media, language: &str) -> Result<()> {
        let mut languages = if matches!(language, "zh" | "zh-Hans") {
            vec!["zh", "en", "null"]
        } else {
            vec!["en", "null"]
        };
        if let Some(original) = media
            .original_language
            .as_deref()
            .filter(|original| language_code(original) && !languages.contains(original))
        {
            languages.push(original);
        }
        let languages = languages.join(",");
        let images = self
            .json_query(
                &format!("{}/{}/images", media.kind, media.id),
                language,
                &[("include_image_language", &languages)],
            )
            .await?;
        if number(&images, "id") != Some(media.id) {
            return Err(AppError::new(
                "metadata_response",
                "TMDB artwork does not match the selected title.",
            ));
        }
        if media.poster.is_none() {
            media.poster = best_tmdb_image(&images["posters"], "w500");
        }
        if media.backdrop.is_none() {
            media.backdrop = best_tmdb_image(&images["backdrops"], "w1280");
        }
        Ok(())
    }

    async fn metadata_json(&self, path: &str, language: &str, append: &str) -> Result<Value> {
        self.json_query(path, language, &[("append_to_response", append)])
            .await
    }
    pub(crate) async fn json_query(
        &self,
        path: &str,
        language: &str,
        query: &[(&str, &str)],
    ) -> Result<Value> {
        let auth = format!("Bearer {}", self.token);
        let language = tmdb_language(language);
        let mut params = query.to_vec();
        params.push(("language", language));
        let response = get(
            &self.client,
            &endpoint(&self.base, path)?,
            &[("Authorization", &auth)],
            &params,
        )
        .await?;
        Ok(serde_json::from_slice(
            &bounded_bytes(response, 4 * 1024 * 1024).await?,
        )?)
    }
    pub(crate) async fn fetch_metadata(
        &self,
        id: u32,
        kind: &str,
        language: &str,
    ) -> Result<MediaMetadata> {
        if id == 0 || !["movie", "tv"].contains(&kind) {
            return Err(AppError::new(
                "validation",
                "Select a valid movie or TV title.",
            ));
        }
        let mut v = self
            .metadata_json(
                &format!("{kind}/{id}"),
                language,
                if kind == "tv" {
                    "credits,external_ids,content_ratings,alternative_titles,translations"
                } else {
                    "credits,external_ids,release_dates,alternative_titles,translations"
                },
            )
            .await?;
        let region = if matches!(language, "zh" | "zh-Hans") {
            "CN"
        } else {
            "US"
        };
        let ratings = if kind == "tv" {
            &v["content_ratings"]["results"]
        } else {
            &v["release_dates"]["results"]
        };
        let rating = [Some(region), Some("US"), None]
            .into_iter()
            .find_map(|region| {
                ratings
                    .as_array()?
                    .iter()
                    .filter(|entry| region.is_none_or(|region| entry["iso_3166_1"] == region))
                    .find_map(|entry| {
                        if kind == "tv" {
                            entry["rating"]
                                .as_str()
                                .filter(|s| !s.trim().is_empty())
                                .map(str::to_owned)
                        } else {
                            entry["release_dates"]
                                .as_array()?
                                .iter()
                                .find_map(|release| {
                                    release["certification"]
                                        .as_str()
                                        .filter(|s| !s.trim().is_empty())
                                        .map(str::to_owned)
                                })
                        }
                    })
            });
        if let Some(rating) = rating {
            v["content_rating"] = Value::String(rating);
        }
        let tv = kind == "tv";
        let title = text(&v, if tv { "name" } else { "title" });
        if number(&v, "id") != Some(id) || title.trim().is_empty() {
            return Err(AppError::new(
                "invalid_data",
                "Metadata response does not match the selected title.",
            ));
        }
        let release_date = text(&v, if tv { "first_air_date" } else { "release_date" });
        let english_title = v["translations"]["translations"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|row| row["iso_3166_1"] == "US" && row["iso_639_1"] == "en")
            .filter_map(|row| row["data"][if tv { "name" } else { "title" }].as_str())
            .map(str::trim)
            .find(|title| {
                !title.is_empty()
                    && title.chars().count() <= 200
                    && !title.chars().any(char::is_control)
            })
            .map(str::to_owned);
        Ok(MediaMetadata {
            media: crate::catalog::parse_media(&v, kind)?,
            english_title,
            collection: if !tv && !v["belongs_to_collection"].is_null() {
                Some(crate::catalog::collections::summary(
                    &v["belongs_to_collection"],
                )?)
            } else {
                None
            },
            release_date,
            tagline: text(&v, "tagline"),
            runtime_minutes: number(&v, "runtime").or_else(|| {
                v["episode_run_time"]
                    .as_array()?
                    .first()?
                    .as_u64()?
                    .try_into()
                    .ok()
            }),
            genres: strings(&v["genres"], "name"),
            studios: strings(&v["production_companies"], "name"),
            countries: strings(&v["production_countries"], "name"),
            imdb_id: imdb_id(&v)?,
            tvdb_id: number(&v["external_ids"], "tvdb_id"),
            douban_id: None,
            bangumi_id: None,
            anilist_id: None,
            directors: crew(&v["credits"]["crew"], &["Director"]),
            writers: crew(&v["credits"]["crew"], &["Writer", "Screenplay", "Story"]),
            cast: cast(&v["credits"]["cast"]),
            status: match text(&v, "status").as_str() {
                "Rumored" | "Planned" | "Pilot" => ProductionState::Planned,
                "In Production" | "Post Production" => ProductionState::InProduction,
                "Released" => ProductionState::Released,
                "Returning Series" => ProductionState::Returning,
                "Ended" => ProductionState::Ended,
                "Canceled" | "Cancelled" => ProductionState::Cancelled,
                _ => ProductionState::Unknown,
            },
            seasons: if tv {
                parse_seasons(&v["seasons"])?
            } else {
                vec![]
            },
            episode_count: number(&v, "number_of_episodes"),
            next_episode: if v["next_episode_to_air"].is_object() {
                let ep = &v["next_episode_to_air"];
                Some(EpisodeAirInfo {
                    season: number(ep, "season_number")
                        .filter(|n| *n <= 99)
                        .ok_or_else(|| {
                            AppError::new("metadata_response", "Invalid next episode season.")
                        })?,
                    episode: number(ep, "episode_number")
                        .filter(|n| *n > 0 && *n <= 999)
                        .ok_or_else(|| {
                            AppError::new("metadata_response", "Invalid next episode number.")
                        })?,
                    title: text(ep, "name"),
                    air_date: text(ep, "air_date"),
                })
            } else {
                None
            },
        })
    }
    pub(crate) async fn fetch_season(
        &self,
        id: u32,
        season: u32,
        language: &str,
    ) -> Result<SeasonMetadata> {
        if id == 0 || season > 99 {
            return Err(AppError::new(
                "library_episodes",
                "Select a valid show and season.",
            ));
        }
        let v = self
            .metadata_json(&format!("tv/{id}/season/{season}"), language, "")
            .await?;
        let invalid_season = || {
            AppError::new(
                "invalid_data",
                "Season response does not match the selected season.",
            )
        };
        if number(&v, "season_number") != Some(season) {
            return Err(invalid_season());
        }
        let id = number(&v, "id")
            .filter(|&id| id != 0)
            .ok_or_else(invalid_season)?;
        let entries = v["episodes"].as_array().ok_or_else(invalid_season)?;
        let mut seen = std::collections::HashSet::new();
        let mut episodes = Vec::new();
        for ep in entries {
            let episode = number(ep, "episode_number")
                .ok_or_else(|| AppError::new("invalid_data", "Episode number missing."))?;
            if episode == 0
                || episode > 999
                || number(ep, "season_number") != Some(season)
                || !seen.insert(episode)
                || number(ep, "id").is_none_or(|v| v == 0)
            {
                return Err(AppError::new(
                    "invalid_data",
                    "Season contains invalid or duplicate episode metadata.",
                ));
            }
            episodes.push(parse_episode_metadata(ep, season, episode));
        }
        Ok(SeasonMetadata {
            id,
            season,
            title: text(&v, "name"),
            overview: text(&v, "overview"),
            air_date: text(&v, "air_date"),
            poster: tmdb_image(&v, "poster_path", "w500"),
            episodes,
        })
    }
}

fn parse_seasons(value: &Value) -> Result<Vec<SeasonSummary>> {
    if value.is_null() {
        return Ok(vec![]);
    }
    let rows = value
        .as_array()
        .filter(|v| v.len() <= 100)
        .ok_or_else(|| AppError::new("metadata_response", "Invalid season list."))?;
    let mut seen = std::collections::HashSet::new();
    let mut seasons = Vec::new();
    for row in rows {
        let season = number(row, "season_number")
            .filter(|n| *n <= 99 && seen.insert(*n))
            .ok_or_else(|| {
                AppError::new("metadata_response", "Invalid or duplicate season number.")
            })?;
        seasons.push(SeasonSummary {
            id: number(row, "id")
                .filter(|n| *n > 0)
                .ok_or_else(|| AppError::new("metadata_response", "Invalid season ID."))?,
            season,
            title: text(row, "name"),
            overview: text(row, "overview"),
            episode_count: number(row, "episode_count")
                .filter(|n| *n <= 999)
                .ok_or_else(|| {
                    AppError::new("metadata_response", "Invalid season episode count.")
                })?,
            air_date: text(row, "air_date"),
            poster: tmdb_image(row, "poster_path", "w500"),
        });
    }
    seasons.sort_by_key(|s| s.season);
    Ok(seasons)
}

/// Images are public resources; application credentials are never attached to these requests.
pub struct HttpArtwork {
    pub client: reqwest::Client,
    /// Allowed image origins (for example TMDB and Fanart CDNs).
    pub origins: Vec<String>,
}

impl HttpArtwork {
    pub fn default_origins() -> Vec<String> {
        vec![
            "https://image.tmdb.org".into(),
            "https://assets.fanart.tv".into(),
        ]
    }

    fn allowed(&self, parsed: &url::Url) -> bool {
        if !matches!(parsed.scheme(), "http" | "https")
            || !parsed.username().is_empty()
            || parsed.password().is_some()
            || parsed.query().is_some()
            || parsed.fragment().is_some()
        {
            return false;
        }
        self.origins.iter().any(|origin| {
            url::Url::parse(origin)
                .ok()
                .is_some_and(|allowed| parsed.origin() == allowed.origin())
        })
    }
}

#[async_trait]
impl ArtworkProvider for HttpArtwork {
    async fn image(&self, url: &str) -> Result<Vec<u8>> {
        let parsed = url::Url::parse(url)
            .map_err(|_| AppError::new("artwork_invalid", "Invalid artwork URL."))?;
        if !self.allowed(&parsed) {
            return Err(AppError::new(
                "artwork_invalid",
                "Artwork URL is outside the configured provider origins.",
            ));
        }
        bounded_bytes(get(&self.client, url, &[], &[]).await?, 16 * 1024 * 1024).await
    }
}
