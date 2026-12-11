//! Typed discovery predicates. TMDB's delimiter and parameter syntax stays here.
use crate::{models::*, AppError, Result};
use chrono::{Datelike, NaiveDate};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use ts_rs::TS;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum BrowseMatch {
    #[default]
    All,
    Any,
}
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(default, deny_unknown_fields)]
pub struct BrowseFilters {
    pub original_language: Option<String>,
    pub origin_country: Option<String>,
    pub min_rating: Option<f64>,
    pub min_votes: Option<u32>,
    pub release_from: Option<String>,
    pub release_to: Option<String>,
    pub genre_match: BrowseMatch,
    pub keyword_ids: Vec<u32>,
    pub keyword_match: BrowseMatch,
    pub watch_provider_ids: Vec<u32>,
    pub watch_provider_match: BrowseMatch,
    pub watch_region: Option<String>,
}
pub(crate) fn invalid() -> AppError {
    AppError::new("browse_filters", "Check discovery language/country codes, dates, score/vote thresholds and selected filter lists. Watch providers require a region.")
}
pub(crate) fn country(code: &str) -> bool {
    code.len() == 2 && code.bytes().all(|c| c.is_ascii_uppercase())
}
pub(crate) fn language(code: &str) -> bool {
    code.len() == 2 && code.bytes().all(|c| c.is_ascii_lowercase())
}
fn valid_date(date: &str) -> bool {
    date.len() == 10
        && NaiveDate::parse_from_str(date, "%Y-%m-%d").is_ok_and(|parsed| {
            (1870..=2200).contains(&parsed.year()) && parsed.format("%Y-%m-%d").to_string() == date
        })
}
fn valid_ids(ids: &[u32]) -> bool {
    ids.len() <= 20 && !ids.contains(&0) && ids.iter().collect::<HashSet<_>>().len() == ids.len()
}
pub(crate) fn validate(request: &BrowseRequest) -> Result<()> {
    let Some(filters) = &request.filters else {
        return Ok(());
    };
    if (request.source != BrowseSource::Filtered && *filters != BrowseFilters::default())
        || filters
            .original_language
            .as_deref()
            .is_some_and(|v| v.len() > 23 || !v.split('|').all(language))
        || filters
            .origin_country
            .as_deref()
            .is_some_and(|v| !country(v))
        || filters.watch_region.as_deref().is_some_and(|v| !country(v))
        || filters
            .min_rating
            .is_some_and(|v| !(0.0..=10.0).contains(&v))
        || filters.min_votes.is_some_and(|v| v > 1_000_000_000)
        || filters
            .release_from
            .as_deref()
            .is_some_and(|v| !valid_date(v))
        || filters
            .release_to
            .as_deref()
            .is_some_and(|v| !valid_date(v))
        || filters
            .release_from
            .as_ref()
            .zip(filters.release_to.as_ref())
            .is_some_and(|(from, to)| from > to)
        || !valid_ids(&filters.keyword_ids)
        || !valid_ids(&filters.watch_provider_ids)
        || (!filters.watch_provider_ids.is_empty() && filters.watch_region.is_none())
    {
        return Err(invalid());
    }
    Ok(())
}
fn ids(values: &[u32], mode: BrowseMatch) -> String {
    values
        .iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(match mode {
            BrowseMatch::All => ",",
            BrowseMatch::Any => "|",
        })
}
pub(crate) fn parameters(request: &BrowseRequest) -> Vec<(String, String)> {
    let filters = request.filters.clone().unwrap_or_default();
    let mut params = vec![(
        "sort_by".into(),
        match request.sort {
            BrowseSort::Popularity => "popularity.desc",
            BrowseSort::PopularityAscending => "popularity.asc",
            BrowseSort::Rating => "vote_average.desc",
            BrowseSort::RatingAscending => "vote_average.asc",
            BrowseSort::ReleaseDate if request.kind == "tv" => "first_air_date.desc",
            BrowseSort::ReleaseDate => "primary_release_date.desc",
            BrowseSort::ReleaseDateAscending if request.kind == "tv" => "first_air_date.asc",
            BrowseSort::ReleaseDateAscending => "primary_release_date.asc",
        }
        .into(),
    )];
    if let Some(votes) = filters.min_votes.or_else(|| {
        matches!(
            request.sort,
            BrowseSort::Rating | BrowseSort::RatingAscending
        )
        .then_some(100)
    }) {
        params.push(("vote_count.gte".into(), votes.to_string()));
    }
    if let Some(year) = request.year {
        params.push((
            if request.kind == "tv" {
                "first_air_date_year"
            } else {
                "primary_release_year"
            }
            .into(),
            year.to_string(),
        ));
    }
    if !request.genre_ids.is_empty() {
        params.push((
            "with_genres".into(),
            ids(&request.genre_ids, filters.genre_match),
        ));
    }
    if let Some(rating) = filters.min_rating {
        params.push(("vote_average.gte".into(), rating.to_string()));
    }
    for (key, value) in [
        ("with_original_language", filters.original_language),
        ("with_origin_country", filters.origin_country),
        ("watch_region", filters.watch_region),
        (
            if request.kind == "tv" {
                "first_air_date.gte"
            } else {
                "release_date.gte"
            },
            filters.release_from,
        ),
        (
            if request.kind == "tv" {
                "first_air_date.lte"
            } else {
                "release_date.lte"
            },
            filters.release_to,
        ),
    ] {
        if let Some(value) = value {
            params.push((key.into(), value));
        }
    }
    if !filters.keyword_ids.is_empty() {
        params.push((
            "with_keywords".into(),
            ids(&filters.keyword_ids, filters.keyword_match),
        ));
    }
    if !filters.watch_provider_ids.is_empty() {
        params.push((
            "with_watch_providers".into(),
            ids(&filters.watch_provider_ids, filters.watch_provider_match),
        ));
    }
    params
}
