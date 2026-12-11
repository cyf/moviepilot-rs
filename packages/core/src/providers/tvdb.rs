//! Bounded TVDB v4 metadata adapter.
//!
//! TVDB requires a user-supplied bearer token. The adapter keeps that token in
//! the OS credential vault and exposes title search and rich movie/series
//! details through the provider-neutral metadata contract.

use super::MetadataProvider;
use crate::{metadata::bounded_bytes, models::*, providers::http::get, AppError, Result};
use async_trait::async_trait;
use reqwest::Client;
use serde_json::Value;

const MAX_RESPONSE: usize = 4 * 1024 * 1024;
const PAGE_SIZE: u32 = 20;
const MAX_EPISODE_PAGES: u32 = 10;
const MAX_EPISODES: usize = 1_000;

pub struct Tvdb {
    pub client: Client,
    pub base: String,
    pub token: String,
}

fn invalid(message: &str) -> AppError {
    AppError::new("metadata_response", message)
}

fn text(value: &Value, key: &str, limit: usize) -> Result<String> {
    match value.get(key) {
        None | Some(Value::Null) => Ok(String::new()),
        Some(Value::String(value))
            if value.chars().count() <= limit
                && !value
                    .chars()
                    .any(|c| c.is_control() && !['\r', '\n', '\t'].contains(&c)) =>
        {
            Ok(value.trim().to_owned())
        }
        _ => Err(invalid("TVDB returned invalid metadata text.")),
    }
}

fn number(value: &Value, key: &str) -> Option<u32> {
    match value.get(key) {
        Some(Value::Number(value)) => value.as_u64().and_then(|value| value.try_into().ok()),
        Some(Value::String(value)) => value.parse().ok(),
        _ => None,
    }
}

fn year(value: &Value) -> String {
    value
        .get("year")
        .and_then(|value| match value {
            Value::String(value) => Some(value.clone()),
            Value::Number(value) => value.as_u64().map(|value| value.to_string()),
            _ => None,
        })
        .or_else(|| {
            value
                .get("firstAired")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .unwrap_or_default()
        .chars()
        .take(4)
        .collect()
}

fn language_code(language: &str) -> &str {
    match language.split(['-', '_']).next().unwrap_or("en") {
        "zh" => "zho",
        "en" => "eng",
        "ja" => "jpn",
        "ko" => "kor",
        _ => "eng",
    }
}

fn localized_text(value: &Value, key: &str, language: &str, limit: usize) -> Result<String> {
    let code = language_code(language);
    let translations = value.get("translations");
    let search_key = if key == "overview" {
        "overviews"
    } else {
        "translations"
    };
    let translated = value
        .get(search_key)
        .and_then(|map| map.get(code))
        .and_then(Value::as_str)
        .or_else(|| {
            let list_key = if key == "overview" {
                "overviewTranslations"
            } else {
                "nameTranslations"
            };
            translations
                .and_then(|map| map.get(list_key))
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .find(|row| row.get("language").and_then(Value::as_str) == Some(code))
                .and_then(|row| row.get(key))
                .and_then(Value::as_str)
        });
    if let Some(translated) = translated.filter(|text| !text.trim().is_empty()) {
        text(&serde_json::json!({key: translated}), key, limit)
    } else {
        text(value, key, limit)
    }
}

fn rating(value: &Value) -> f64 {
    // TVDB's score is popularity, not a 0–10 audience rating.
    value
        .get("averageRating")
        .and_then(Value::as_f64)
        .filter(|rating| (0.0..=10.0).contains(rating))
        .unwrap_or_default()
}

fn image(value: &Value) -> Result<Option<String>> {
    image_from_keys(value, &["image", "image_url", "poster", "still"])
}

fn backdrop(value: &Value) -> Result<Option<String>> {
    image_from_keys(value, &["backdrop", "background", "fanart"])
}

fn image_from_keys(value: &Value, keys: &[&str]) -> Result<Option<String>> {
    let raw = keys.iter().find_map(|key| {
        value
            .get(*key)
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
    });
    let Some(raw) = raw else { return Ok(None) };
    let parsed =
        url::Url::parse(raw).map_err(|_| invalid("TVDB returned an invalid image URL."))?;
    if parsed.scheme() != "https"
        || !matches!(
            parsed.host_str(),
            Some("artworks.thetvdb.com") | Some("thetvdb.com") | Some("www.thetvdb.com")
        )
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
        || parsed.path().is_empty()
    {
        return Err(invalid("TVDB returned an unsafe image URL."));
    }
    Ok(Some(parsed.to_string()))
}

fn episode(value: &Value, series_id: u32, season: u32, language: &str) -> Result<EpisodeMetadata> {
    if number(value, "seriesId").is_some_and(|actual| actual != series_id) {
        return Err(invalid("TVDB returned an episode from another series."));
    }
    let actual_season = number(value, "seasonNumber")
        .or_else(|| number(value, "season_number"))
        .ok_or_else(|| invalid("TVDB returned an episode without a season number."))?;
    if actual_season != season {
        return Err(invalid("TVDB returned an episode from another season."));
    }
    let episode_number = number(value, "number")
        .or_else(|| number(value, "episodeNumber"))
        .or_else(|| number(value, "episode_number"))
        .filter(|number| *number > 0 && *number <= 999)
        .ok_or_else(|| invalid("TVDB returned an invalid episode number."))?;
    let id = number(value, "id")
        .filter(|id| *id > 0)
        .ok_or_else(|| invalid("TVDB returned an invalid episode identity."))?;
    let title = localized_text(value, "name", language, 500)?;
    let title = if title.is_empty() {
        format!("Episode {episode_number}")
    } else {
        title
    };
    let cast = list_names(value, "characters", 30)
        .into_iter()
        .enumerate()
        .map(|(order, name)| CastMember {
            id: None,
            name,
            role: String::new(),
            order: order as u32,
            thumbnail: None,
        })
        .collect();
    Ok(EpisodeMetadata {
        id,
        season,
        episode: episode_number,
        title,
        overview: localized_text(value, "overview", language, 20_000)?,
        air_date: value
            .get("aired")
            .or_else(|| value.get("airDate"))
            .or_else(|| value.get("air_date"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        runtime_minutes: number(value, "runtime"),
        rating: rating(value),
        still: image(value)?,
        directors: list_names(value, "directors", 30),
        writers: list_names(value, "writers", 30),
        cast,
    })
}

fn kind(value: &Value) -> Option<&'static str> {
    match value
        .get("type")
        .or_else(|| value.get("objectType"))
        .and_then(Value::as_str)
    {
        Some("movie") | Some("movies") => Some("movie"),
        Some("series") | Some("tv") | Some("show") => Some("tv"),
        _ => None,
    }
}

fn list_names(value: &Value, key: &str, limit: usize) -> Vec<String> {
    value
        .get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(limit)
        .filter_map(|item| {
            item.as_str()
                .or_else(|| item.get("name").and_then(Value::as_str))
                .or_else(|| item.get("personName").and_then(Value::as_str))
                .map(str::trim)
                .filter(|name| !name.is_empty() && !name.chars().any(char::is_control))
                .map(str::to_owned)
        })
        .collect()
}

fn seasons(value: &Value) -> Result<Vec<SeasonSummary>> {
    let Some(rows) = value.get("seasons").and_then(Value::as_array) else {
        return Ok(Vec::new());
    };
    if rows.len() > 1_000 {
        return Err(invalid("TVDB returned too many seasons."));
    }
    let mut seen = std::collections::HashSet::new();
    let mut seasons = Vec::with_capacity(rows.len());
    for row in rows {
        // Extended series records contain parallel DVD/absolute/alternate
        // seasons with the same numbers. Match the official aired ordering.
        if !official_season(row) {
            continue;
        }
        let season = number(row, "number")
            .or_else(|| number(row, "seasonNumber"))
            .or_else(|| number(row, "season_number"))
            .filter(|season| *season <= 99 && seen.insert(*season))
            .ok_or_else(|| invalid("TVDB returned an invalid or duplicate season number."))?;
        let id = number(row, "id")
            .filter(|id| *id > 0)
            .ok_or_else(|| invalid("TVDB returned an invalid season identity."))?;
        let title = text(row, "name", 500).unwrap_or_default();
        let episode_count = number(row, "numberOfEpisodes")
            .or_else(|| number(row, "episodeCount"))
            .or_else(|| number(row, "episode_count"))
            .unwrap_or_default();
        seasons.push(SeasonSummary {
            id,
            season,
            title: if title.is_empty() {
                format!("Season {season}")
            } else {
                title
            },
            overview: text(row, "overview", 20_000).unwrap_or_default(),
            episode_count,
            air_date: row
                .get("firstAired")
                .or_else(|| row.get("airDate"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            poster: image(row)?,
        });
    }
    seasons.sort_by_key(|season| season.season);
    Ok(seasons)
}

fn official_season(row: &Value) -> bool {
    row.get("type").is_some_and(|kind| {
        kind.get("type").and_then(Value::as_str) == Some("official")
            || (kind.get("type").is_none() && number(kind, "id") == Some(1))
    })
}

fn media(value: &Value, expected_kind: Option<&str>, language: &str) -> Result<Media> {
    let actual = kind(value)
        .or(expected_kind)
        .ok_or_else(|| invalid("TVDB did not identify the result as a movie or TV series."))?;
    if expected_kind.is_some_and(|expected| expected != actual) {
        return Err(invalid(
            "TVDB media type does not match the requested kind.",
        ));
    }
    let title = localized_text(value, "name", language, 500)?;
    if title.is_empty() {
        return Err(invalid("TVDB returned a title without a name."));
    }
    let id = number(value, "id")
        .or_else(|| number(value, "tvdb_id"))
        .filter(|id| *id > 0)
        .ok_or_else(|| invalid("TVDB returned an invalid media identity."))?;
    Ok(Media {
        episode_group: None,
        episode_order_revision: None,
        provider: MetadataProviderKind::Tvdb,
        id,
        kind: actual.to_owned(),
        title,
        original_title: text(value, "originalName", 500)
            .or_else(|_| text(value, "original_title", 500))?,
        aliases: Vec::new(),
        original_language: value
            .get("originalLanguage")
            .and_then(Value::as_str)
            .map(str::to_owned),
        year: year(value),
        overview: localized_text(value, "overview", language, 20_000)?,
        poster: image(value)?,
        backdrop: backdrop(value)?,
        rating: rating(value),
        imdb_id: imdb_id(value).map(str::to_owned),
        facts: MediaFacts::default(),
    })
}

fn imdb_id(value: &Value) -> Option<&str> {
    if let Some(id) = ["imdb_id", "imdbId"]
        .into_iter()
        .filter_map(|key| value[key].as_str())
        .find(|id| crate::search::valid_imdb_id(id))
    {
        return Some(id);
    }
    let mut ids = value["remoteIds"]
        .as_array()?
        .iter()
        .filter(|row| {
            row["sourceName"]
                .as_str()
                .is_some_and(|name| name.eq_ignore_ascii_case("IMDb"))
        })
        .filter_map(|row| row["id"].as_str())
        .filter(|id| crate::search::valid_imdb_id(id));
    let id = ids.next()?;
    ids.all(|other| other == id).then_some(id)
}

async fn json(
    client: &Client,
    base: &str,
    token: &str,
    path: &str,
    query: &[(&str, &str)],
) -> Result<Value> {
    if token.trim().is_empty() {
        return Err(AppError::new(
            "credentials",
            "Configure the TVDB bearer token before requesting metadata.",
        ));
    }
    let auth = format!("Bearer {token}");
    let response = get(
        client,
        &crate::providers::endpoint(base, path)?,
        &[("Authorization", auth.as_str())],
        query,
    )
    .await?;
    let value: Value = serde_json::from_slice(&bounded_bytes(response, MAX_RESPONSE).await?)?;
    if value
        .get("status")
        .and_then(Value::as_str)
        .is_some_and(|status| status != "success")
    {
        return Err(invalid("TVDB reported an unsuccessful metadata response."));
    }
    Ok(value)
}

fn validate(query: &str, kind: &str) -> Result<()> {
    if !["movie", "tv"].contains(&kind)
        || query.trim().is_empty()
        || query.chars().count() > 200
        || query.chars().any(char::is_control)
    {
        return Err(AppError::new(
            "browse_request",
            "TVDB searches need a movie or TV kind and a query of 1–200 characters.",
        ));
    }
    Ok(())
}

impl Tvdb {
    pub(crate) async fn search_page(
        &self,
        query: &str,
        kind: &str,
        page: u32,
        language: &str,
    ) -> Result<MediaPage> {
        validate(query, kind)?;
        if !(1..=500).contains(&page) {
            return Err(AppError::new(
                "browse_request",
                "TVDB search pages must be between 1 and 500.",
            ));
        }
        let tvdb_type = if kind == "movie" { "movie" } else { "series" };
        let value = json(
            &self.client,
            &self.base,
            &self.token,
            "search",
            &[
                ("query", query.trim()),
                ("type", tvdb_type),
                ("page", &page.to_string()),
                ("limit", "20"),
            ],
        )
        .await?;
        let rows = value
            .get("data")
            .and_then(Value::as_array)
            .filter(|rows| rows.len() <= PAGE_SIZE as usize)
            .ok_or_else(|| invalid("TVDB returned an invalid search list."))?;
        let mut seen = std::collections::HashSet::new();
        let items = rows
            .iter()
            .map(|row| media(row, Some(kind), language))
            .filter_map(|item| match item {
                Ok(item) if seen.insert(item.id) => Some(Ok(item)),
                Ok(_) => None,
                Err(error) => Some(Err(error)),
            })
            .collect::<Result<Vec<_>>>()?;
        let links = value.get("links");
        let reported_total = links.and_then(|links| number(links, "total_items"));
        let total_results = reported_total.unwrap_or_else(|| {
            (page.saturating_sub(1) * PAGE_SIZE).saturating_add(items.len() as u32)
        });
        let total_pages = links
            .and_then(|links| number(links, "total_pages"))
            .filter(|pages| *pages > 0 && *pages <= 500)
            .or_else(|| {
                (!items.is_empty() && items.len() == PAGE_SIZE as usize)
                    .then_some(page.saturating_add(1).min(500))
            })
            .unwrap_or(page.max(1));
        Ok(MediaPage {
            items,
            page,
            total_pages,
            total_results,
        })
    }
}

#[async_trait]
impl MetadataProvider for Tvdb {
    async fn find_by_imdb(&self, imdb: &str, kind: &str, language: &str) -> Result<Vec<Media>> {
        if !crate::search::valid_imdb_id(imdb) || !["movie", "tv"].contains(&kind) {
            return Err(AppError::new(
                "validation",
                "Select a valid IMDb ID and media kind.",
            ));
        }
        let tvdb_type = if kind == "tv" { "series" } else { "movie" };
        let value = json(
            &self.client,
            &self.base,
            &self.token,
            "search",
            &[("remote_id", imdb), ("type", tvdb_type), ("limit", "20")],
        )
        .await?;
        let rows = value
            .get("data")
            .and_then(Value::as_array)
            .filter(|rows| rows.len() <= PAGE_SIZE as usize)
            .ok_or_else(|| invalid("TVDB returned an invalid IMDb lookup list."))?;
        let mut seen = std::collections::HashSet::new();
        let mut results = Vec::new();
        for row in rows {
            let mut item = media(row, Some(kind), language)?;
            if item.imdb_id.as_deref().is_some_and(|actual| actual != imdb) {
                return Err(invalid("TVDB returned a conflicting IMDb identity."));
            }
            item.imdb_id = Some(imdb.to_owned());
            if seen.insert(item.id) {
                results.push(item);
            }
        }
        Ok(results)
    }

    async fn discover(&self, query: &str, kind: &str, language: &str) -> Result<Vec<Media>> {
        Ok(self.search_page(query, kind, 1, language).await?.items)
    }

    async fn details(&self, id: u32, kind: &str, language: &str) -> Result<Media> {
        if id == 0 || !["movie", "tv"].contains(&kind) || self.token.trim().is_empty() {
            return Err(AppError::new(
                "validation",
                "Select a valid TVDB title and token.",
            ));
        }
        let path = if kind == "movie" { "movies" } else { "series" };
        let value = json(
            &self.client,
            &self.base,
            &self.token,
            &format!("{path}/{id}/extended"),
            &[("meta", "translations")],
        )
        .await?;
        let value = value.get("data").unwrap_or(&value);
        let result = media(value, Some(kind), language)?;
        if result.id != id {
            return Err(invalid("TVDB returned a different title identity."));
        }
        Ok(result)
    }

    async fn rich_details(&self, id: u32, kind: &str, language: &str) -> Result<MediaMetadata> {
        if id == 0 || !["movie", "tv"].contains(&kind) || self.token.trim().is_empty() {
            return Err(AppError::new(
                "validation",
                "Select a valid TVDB title and token.",
            ));
        }
        let path = if kind == "movie" { "movies" } else { "series" };
        let value = json(
            &self.client,
            &self.base,
            &self.token,
            &format!("{path}/{id}/extended"),
            &[("meta", "translations")],
        )
        .await?;
        let value = value.get("data").unwrap_or(&value);
        let media = media(value, Some(kind), language)?;
        if media.id != id {
            return Err(invalid("TVDB returned a different title identity."));
        }
        let episode_count =
            number(value, "numberOfEpisodes").or_else(|| number(value, "episodesCount"));
        let status = value
            .get("status")
            .and_then(|status| status.get("name").or(Some(status)))
            .and_then(Value::as_str)
            .unwrap_or_default();
        let status = match status.to_ascii_lowercase().as_str() {
            "continuing" | "upcoming" => ProductionState::Returning,
            "ended" | "finale" => ProductionState::Ended,
            "planned" | "not yet released" => ProductionState::Planned,
            "canceled" | "cancelled" => ProductionState::Cancelled,
            _ => ProductionState::Released,
        };
        let countries = if let Some(country) = value.get("originalCountry").and_then(Value::as_str)
        {
            vec![country.to_owned()]
        } else {
            list_names(value, "originalCountry", 20)
        };
        Ok(MediaMetadata {
            english_title: None,
            imdb_id: media.imdb_id.clone(),
            media,
            collection: None,
            release_date: value
                .get("firstAired")
                .or_else(|| value.get("releaseDate"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            tagline: text(value, "tagline", 2_000).unwrap_or_default(),
            runtime_minutes: number(value, "averageRuntime").or_else(|| number(value, "runtime")),
            genres: list_names(value, "genres", 30),
            studios: list_names(value, "companies", 30),
            countries,
            tvdb_id: Some(id),
            douban_id: None,
            bangumi_id: None,
            anilist_id: None,
            directors: list_names(value, "directors", 30),
            writers: list_names(value, "writers", 30),
            cast: list_names(value, "characters", 30)
                .into_iter()
                .enumerate()
                .map(|(order, name)| CastMember {
                    id: None,
                    name,
                    role: String::new(),
                    order: order as u32,
                    thumbnail: None,
                })
                .collect(),
            status,
            seasons: seasons(value)?,
            episode_count,
            next_episode: None,
        })
    }

    async fn season(&self, id: u32, season: u32, language: &str) -> Result<SeasonMetadata> {
        if id == 0 || season > 99 {
            return Err(AppError::new(
                "validation",
                "Select a valid TVDB series and season.",
            ));
        }
        let series = json(
            &self.client,
            &self.base,
            &self.token,
            &format!("series/{id}/extended"),
            &[("meta", "translations")],
        )
        .await?;
        let series = series
            .get("data")
            .ok_or_else(|| invalid("TVDB omitted series metadata."))?;
        if number(series, "id") != Some(id) {
            return Err(invalid("TVDB returned a different series identity."));
        }
        let summary = seasons(series)?
            .into_iter()
            .find(|summary| summary.season == season)
            .ok_or_else(|| {
                AppError::new(
                    "not_found",
                    "TVDB has no official aired season with this number.",
                )
            })?;
        let mut episodes = Vec::new();
        let mut seen_ids = std::collections::HashSet::new();
        let mut seen_numbers = std::collections::HashSet::new();
        for page in 0..MAX_EPISODE_PAGES {
            let page_text = page.to_string();
            let season_text = season.to_string();
            let response = json(
                &self.client,
                &self.base,
                &self.token,
                &format!("series/{id}/episodes/official"),
                &[("season", &season_text), ("page", &page_text)],
            )
            .await?;
            let data = response
                .get("data")
                .ok_or_else(|| invalid("TVDB omitted episode data."))?;
            if data
                .get("series")
                .is_some_and(|series| number(series, "id") != Some(id))
            {
                return Err(invalid("TVDB returned episodes for another series."));
            }
            let rows = data
                .get("episodes")
                .and_then(Value::as_array)
                .filter(|rows| rows.len() <= 500)
                .ok_or_else(|| invalid("TVDB returned an invalid episode page."))?;
            if episodes.len() + rows.len() > MAX_EPISODES {
                return Err(invalid("This season exceeds the bounded episode limit."));
            }
            for row in rows {
                let item = episode(row, id, season, language)?;
                if !seen_ids.insert(item.id) || !seen_numbers.insert(item.episode) {
                    return Err(invalid("TVDB repeated an episode across pages."));
                }
                episodes.push(item);
            }
            let next = response.get("links").and_then(|links| links.get("next"));
            let has_next = match next {
                None => {
                    if rows.len() == 500 {
                        return Err(invalid("TVDB omitted pagination for a full episode page."));
                    }
                    false
                }
                Some(Value::Null) => false,
                Some(Value::String(value)) if value.is_empty() => false,
                Some(Value::String(value)) => {
                    // The server's URL is pagination metadata, never an authenticated
                    // request target. Construct every request against the configured base.
                    let configured = url::Url::parse(&crate::providers::endpoint(&self.base, "")?)
                        .map_err(|_| invalid("Invalid configured TVDB URL."))?;
                    let next = configured
                        .join(value)
                        .map_err(|_| invalid("Invalid episode pagination."))?;
                    let pages = next
                        .query_pairs()
                        .filter(|(key, _)| key == "page")
                        .map(|(_, value)| value.parse::<u32>())
                        .collect::<Vec<_>>();
                    if pages.len() != 1
                        || pages[0].as_ref().ok() != Some(&(page + 1))
                        || rows.is_empty()
                        || page + 1 >= MAX_EPISODE_PAGES
                    {
                        return Err(invalid(
                            "TVDB returned inconsistent or excessive episode pagination.",
                        ));
                    }
                    true
                }
                Some(_) => return Err(invalid("TVDB returned invalid episode pagination.")),
            };
            if !has_next {
                if summary.episode_count > 0 && episodes.len() != summary.episode_count as usize {
                    return Err(invalid(
                        "The episode list does not match the reviewed official season count.",
                    ));
                }
                episodes.sort_by_key(|episode| episode.episode);
                return Ok(SeasonMetadata {
                    id: summary.id,
                    season,
                    title: summary.title,
                    overview: summary.overview,
                    air_date: if summary.air_date.is_empty() {
                        episodes
                            .first()
                            .map(|episode| episode.air_date.clone())
                            .unwrap_or_default()
                    } else {
                        summary.air_date
                    },
                    poster: summary.poster,
                    episodes,
                });
            }
        }
        Err(invalid(
            "This season exceeds the bounded episode page limit.",
        ))
    }
}
