//! Movie collection search and complete, bounded membership snapshots.
use super::{invalid, number, parse_media, text, tmdb_image, HashSet, Tmdb, Value};
use crate::{models::*, AppError, Result};

pub(crate) fn validate_search(query: &str, page: u32) -> Result<()> {
    if query.trim().is_empty() || query.chars().count() > 200 || !(1..=500).contains(&page) {
        return Err(AppError::new(
            "browse_request",
            "Enter a collection name (1–200 characters) and a page (1–500).",
        ));
    }
    Ok(())
}
pub(crate) fn validate_id(id: u32) -> Result<()> {
    if id == 0 {
        return Err(AppError::new(
            "browse_request",
            "Select a valid collection.",
        ));
    }
    Ok(())
}

pub(crate) fn summary(value: &Value) -> Result<CollectionSummary> {
    let id = number(value, "id")
        .filter(|id| *id > 0)
        .ok_or_else(|| invalid("Invalid collection identity."))?;
    let name = text(value, "name");
    if name.trim().is_empty() {
        return Err(invalid("Collection name missing."));
    }
    Ok(CollectionSummary {
        id,
        name,
        overview: text(value, "overview"),
        poster: tmdb_image(value, "poster_path", "w500"),
        backdrop: tmdb_image(value, "backdrop_path", "w1280"),
    })
}

impl Tmdb {
    pub(super) async fn fetch_collections(
        &self,
        query: &str,
        page: u32,
        language: &str,
    ) -> Result<CollectionPage> {
        validate_search(query, page)?;
        let value = self
            .json_query(
                "search/collection",
                language,
                &[
                    ("query", query.trim()),
                    ("page", &page.to_string()),
                    ("include_adult", "false"),
                ],
            )
            .await?;
        if number(&value, "page") != Some(page) {
            return Err(invalid(
                "Collection search page does not match the request.",
            ));
        }
        let total_pages = number(&value, "total_pages")
            .ok_or_else(|| invalid("Collection page count missing."))?
            .min(500);
        let total_results = number(&value, "total_results")
            .ok_or_else(|| invalid("Collection result count missing."))?;
        let rows = value["results"]
            .as_array()
            .filter(|rows| rows.len() <= 100)
            .ok_or_else(|| invalid("Invalid collection result list."))?;
        if (total_pages == 0 && (total_results > 0 || !rows.is_empty()))
            || (total_results == 0 && !rows.is_empty())
            || (total_results > 0 && page > total_pages)
            || total_results < rows.len() as u32
        {
            return Err(invalid("Inconsistent collection search counts."));
        }
        let mut seen = HashSet::new();
        let mut items = Vec::new();
        for row in rows {
            if row["adult"].as_bool() == Some(true) {
                continue;
            }
            let item = summary(row)?;
            if seen.insert(item.id) {
                items.push(item);
            }
        }
        Ok(CollectionPage {
            items,
            page,
            total_pages,
            total_results,
        })
    }

    pub(super) async fn fetch_collection(
        &self,
        id: u32,
        language: &str,
    ) -> Result<CollectionDetails> {
        validate_id(id)?;
        let value = self
            .json_query(&format!("collection/{id}"), language, &[])
            .await?;
        let collection = summary(&value)?;
        if collection.id != id {
            return Err(invalid(
                "Collection response does not match the selected collection.",
            ));
        }
        let rows = value["parts"]
            .as_array()
            .ok_or_else(|| invalid("Collection members missing."))?;
        if rows.len() > 1000 {
            return Err(AppError::new(
                "metadata_limit",
                "Collection exceeds 1,000 movies.",
            ));
        }
        let mut seen = HashSet::new();
        let mut entries = Vec::new();
        for row in rows {
            if row["adult"].as_bool() == Some(true) {
                continue;
            }
            if row
                .get("media_type")
                .is_some_and(|v| !v.is_null() && v.as_str() != Some("movie"))
            {
                return Err(invalid("Collection contains a non-movie member."));
            }
            let date = text(row, "release_date");
            if !date.is_empty()
                && (date.len() != 10
                    || chrono::NaiveDate::parse_from_str(&date, "%Y-%m-%d").is_err())
            {
                return Err(invalid("Collection contains an invalid release date."));
            }
            let media = parse_media(row, "movie")?;
            if seen.insert(media.id) {
                entries.push((date, media));
            }
        }
        // Keep unreleased titles without dates after known releases; stable IDs break ties.
        entries.sort_by(|a, b| {
            a.0.is_empty()
                .cmp(&b.0.is_empty())
                .then_with(|| a.0.cmp(&b.0))
                .then_with(|| a.1.id.cmp(&b.1.id))
        });
        Ok(CollectionDetails {
            collection,
            movies: entries.into_iter().map(|(_, media)| media).collect(),
        })
    }
}
