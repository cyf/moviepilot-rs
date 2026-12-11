//! TMDB episode-group catalogs and explicit grouped/aired episode coordinates.
//!
//! Preserve each returned episode array and number it from one. Group season
//! numbers use `order`; original episode IDs and aired coordinates stay intact.
use crate::{
    metadata::{number, parse_episode_metadata},
    models::EpisodeMetadata,
    providers::Tmdb,
    AppError, Result,
};
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;
use ts_rs::TS;

pub(crate) mod service;
#[cfg(test)]
#[path = "../../tests/unit/episode_groups/mod.rs"]
mod tests;

const MAX_GROUPS: usize = 128;
const MAX_SEASONS: usize = 100;
const MAX_EPISODES_PER_SEASON: usize = 999;
const MAX_EPISODES: usize = 10_000;

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct EpisodeGroupSummary {
    pub id: String,
    pub name: String,
    pub description: String,
    pub group_type: u32,
    pub season_count: u32,
    pub episode_count: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct EpisodeGroupDetails {
    pub media_id: u32,
    pub id: String,
    pub name: String,
    pub description: String,
    pub group_type: u32,
    pub seasons: Vec<EpisodeGroupSeason>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct EpisodeGroupSeason {
    pub id: String,
    pub season: u32,
    pub title: String,
    pub episodes: Vec<EpisodeGroupEpisode>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct EpisodeGroupEpisode {
    pub source_season: u32,
    pub source_episode: u32,
    pub episode: EpisodeMetadata,
}

fn invalid() -> AppError {
    AppError::new(
        "episode_group_response",
        "TMDB returned an invalid or inconsistent episode group. Refresh the group before continuing.",
    )
}

fn foreign() -> AppError {
    AppError::new(
        "episode_group_foreign",
        "The episode group does not belong to the selected TV show.",
    )
}

/// Opaque provider IDs are never treated as paths, URLs, or numeric season IDs.
pub fn validate_selection(group: Option<&str>) -> Result<()> {
    if group.is_some_and(|group| {
        group.is_empty()
            || group.len() > 128
            || !group
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"_-".contains(&byte))
    }) {
        return Err(AppError::new(
            "episode_group_validation",
            "Choose a valid episode group or use the default aired ordering.",
        ));
    }
    Ok(())
}

fn identifier(value: &Value) -> Result<String> {
    let id = value.as_str().ok_or_else(invalid)?;
    validate_selection(Some(id)).map_err(|_| invalid())?;
    Ok(id.into())
}

fn text(value: &Value, key: &str, limit: usize) -> Result<String> {
    match value.get(key) {
        None | Some(Value::Null) => Ok(String::new()),
        Some(Value::String(value)) if value.len() <= limit && !value.contains('\0') => {
            Ok(value.clone())
        }
        _ => Err(invalid()),
    }
}

fn count(value: &Value, key: &str, maximum: usize) -> Result<u32> {
    number(value, key)
        .filter(|number| *number as usize <= maximum)
        .ok_or_else(invalid)
}

fn group_type(value: &Value) -> Result<u32> {
    number(value, "type")
        .filter(|value| (1..=7).contains(value))
        .ok_or_else(invalid)
}

fn shallow(value: &Value, depth: usize) -> bool {
    depth <= 32
        && match value {
            Value::Array(values) => values.iter().all(|value| shallow(value, depth + 1)),
            Value::Object(values) => values.values().all(|value| shallow(value, depth + 1)),
            _ => true,
        }
}

fn optional_show_id(value: &Value, media_id: u32) -> Result<()> {
    if value.get("show_id").is_some_and(|id| !id.is_null())
        && number(value, "show_id") != Some(media_id)
    {
        return Err(foreign());
    }
    Ok(())
}

fn episode_details(value: &Value) -> Result<()> {
    text(value, "name", 1024)?;
    text(value, "overview", 16 * 1024)?;
    let date = text(value, "air_date", 10)?;
    if !date.is_empty()
        && (date.len() != 10 || NaiveDate::parse_from_str(&date, "%Y-%m-%d").is_err())
    {
        return Err(invalid());
    }
    if value
        .get("runtime")
        .is_some_and(|runtime| !runtime.is_null())
        && number(value, "runtime").is_none_or(|runtime| runtime > 24 * 60)
    {
        return Err(invalid());
    }
    if value
        .get("vote_average")
        .is_some_and(|rating| !rating.is_null())
        && value["vote_average"]
            .as_f64()
            .is_none_or(|rating| !rating.is_finite() || !(0.0..=10.0).contains(&rating))
    {
        return Err(invalid());
    }
    Ok(())
}

impl Tmdb {
    pub async fn episode_groups(
        &self,
        media_id: u32,
        language: &str,
    ) -> Result<Vec<EpisodeGroupSummary>> {
        if media_id == 0 {
            return Err(AppError::new(
                "episode_group_validation",
                "Select a valid TMDB TV show.",
            ));
        }
        let value = self
            .json_query(&format!("tv/{media_id}/episode_groups"), language, &[])
            .await?;
        if !shallow(&value, 0) || number(&value, "id") != Some(media_id) {
            return Err(invalid());
        }
        let rows = value["results"]
            .as_array()
            .filter(|rows| rows.len() <= MAX_GROUPS)
            .ok_or_else(invalid)?;
        let mut seen = HashSet::new();
        let mut groups = Vec::with_capacity(rows.len());
        for row in rows {
            let id = identifier(&row["id"])?;
            if !seen.insert(id.clone()) {
                return Err(invalid());
            }
            let season_count = count(row, "group_count", MAX_SEASONS)?;
            let episode_count = count(row, "episode_count", MAX_EPISODES)?;
            if season_count == 0 && episode_count != 0 {
                return Err(invalid());
            }
            groups.push(EpisodeGroupSummary {
                id,
                name: text(row, "name", 1024)?,
                description: text(row, "description", 16 * 1024)?,
                group_type: group_type(row)?,
                season_count,
                episode_count,
            });
        }
        Ok(groups)
    }

    /// Membership is checked first; a group URL never substitutes for the show's identity.
    pub async fn episode_group(
        &self,
        media_id: u32,
        group_id: &str,
        language: &str,
    ) -> Result<EpisodeGroupDetails> {
        validate_selection(Some(group_id))?;
        let summary = self
            .episode_groups(media_id, language)
            .await?
            .into_iter()
            .find(|group| group.id == group_id)
            .ok_or_else(foreign)?;
        self.load_episode_group(Some((media_id, &summary)), group_id, language)
            .await
    }

    pub(crate) async fn episode_group_seasons(
        &self,
        group_id: &str,
        language: &str,
    ) -> Result<Vec<EpisodeGroupSeason>> {
        Ok(self
            .load_episode_group(None, group_id, language)
            .await?
            .seasons)
    }

    async fn load_episode_group(
        &self,
        parent: Option<(u32, &EpisodeGroupSummary)>,
        group_id: &str,
        language: &str,
    ) -> Result<EpisodeGroupDetails> {
        validate_selection(Some(group_id))?;
        let value = self
            .json_query(&format!("tv/episode_group/{group_id}"), language, &[])
            .await?;
        let group_type = group_type(&value)?;
        if !shallow(&value, 0)
            || value["id"].as_str() != Some(group_id)
            || parent.is_some_and(|(_, summary)| group_type != summary.group_type)
        {
            return Err(invalid());
        }
        if let Some((media_id, _)) = parent {
            optional_show_id(&value, media_id)?;
        }
        let rows = value["groups"]
            .as_array()
            .filter(|rows| rows.len() <= MAX_SEASONS)
            .ok_or_else(invalid)?;
        if rows.len() as u32 != count(&value, "group_count", MAX_SEASONS)?
            || parent.is_some_and(|(_, summary)| rows.len() as u32 != summary.season_count)
        {
            return Err(invalid());
        }
        let mut season_numbers = HashSet::new();
        let mut season_ids = HashSet::new();
        let mut episode_ids = HashSet::new();
        let mut source_coordinates = HashSet::new();
        let mut seasons = Vec::with_capacity(rows.len());
        let mut total = 0;
        for row in rows {
            let id = identifier(&row["id"])?;
            let season = count(row, "order", 99)?;
            if !season_ids.insert(id.clone()) || !season_numbers.insert(season) {
                return Err(invalid());
            }
            let entries = row["episodes"]
                .as_array()
                .filter(|entries| entries.len() <= MAX_EPISODES_PER_SEASON)
                .ok_or_else(invalid)?;
            total += entries.len();
            if total > MAX_EPISODES {
                return Err(invalid());
            }
            let mut episodes = Vec::with_capacity(entries.len());
            for (index, entry) in entries.iter().enumerate() {
                if let Some((media_id, _)) = parent {
                    optional_show_id(entry, media_id)?;
                }
                let source_season = count(entry, "season_number", 99)?;
                let source_episode = count(entry, "episode_number", MAX_EPISODES_PER_SEASON)?;
                let episode_id = number(entry, "id")
                    .filter(|id| *id != 0)
                    .ok_or_else(invalid)?;
                if source_episode == 0
                    || !episode_ids.insert(episode_id)
                    || !source_coordinates.insert((source_season, source_episode))
                {
                    return Err(invalid());
                }
                episode_details(entry)?;
                episodes.push(EpisodeGroupEpisode {
                    source_season,
                    source_episode,
                    episode: parse_episode_metadata(entry, season, index as u32 + 1),
                });
            }
            seasons.push(EpisodeGroupSeason {
                id,
                season,
                title: text(row, "name", 1024)?,
                episodes,
            });
        }
        if total as u32 != count(&value, "episode_count", MAX_EPISODES)?
            || parent.is_some_and(|(_, summary)| total as u32 != summary.episode_count)
        {
            return Err(invalid());
        }
        Ok(EpisodeGroupDetails {
            media_id: parent.map_or(0, |(media_id, _)| media_id),
            id: group_id.into(),
            name: text(&value, "name", 1024)?,
            description: text(&value, "description", 16 * 1024)?,
            group_type,
            seasons,
        })
    }
}
