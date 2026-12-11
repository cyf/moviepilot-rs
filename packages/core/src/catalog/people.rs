//! Name-based person discovery with bounded, provider-neutral summaries.
use super::{invalid, number, parse_media, tmdb_image, HashSet, Tmdb, Value};
use crate::{models::*, AppError, Result};

pub(crate) fn validate_search(query: &str, page: u32) -> Result<()> {
    if query.chars().count() > 200
        || query.chars().any(char::is_control)
        || !(1..=500).contains(&page)
    {
        return Err(AppError::new(
            "browse_request",
            "Enter a person's name (or browse popular people) and a page (1–500).",
        ));
    }
    Ok(())
}
pub(crate) fn validate_id(id: u32) -> Result<()> {
    if id == 0 {
        return Err(AppError::new("browse_request", "Select a valid person."));
    }
    Ok(())
}
fn label(value: &Value, key: &str, required: bool) -> Result<String> {
    let text = match value.get(key) {
        Some(Value::String(value)) => value.as_str(),
        None | Some(Value::Null) if !required => "",
        _ => return Err(invalid("Invalid person name or department.")),
    };
    if text.chars().count() > 300
        || text.chars().any(char::is_control)
        || (required && text.trim().is_empty())
    {
        return Err(invalid("Invalid person name or department."));
    }
    Ok(text.to_owned())
}
fn summary(value: &Value) -> Result<PersonSummary> {
    let id = number(value, "id")
        .filter(|id| *id > 0)
        .ok_or_else(|| invalid("Invalid person identity."))?;
    let mut known_for = Vec::new();
    let mut seen = HashSet::new();
    if let Some(rows) = value.get("known_for").filter(|v| !v.is_null()) {
        let rows = rows
            .as_array()
            .filter(|rows| rows.len() <= 20)
            .ok_or_else(|| invalid("Invalid person known-for titles."))?;
        for row in rows {
            if row["adult"].as_bool() == Some(true) {
                continue;
            }
            let Some(kind @ ("movie" | "tv")) = row["media_type"].as_str() else {
                continue;
            };
            let media = parse_media(row, kind)?;
            if seen.insert((media.kind.clone(), media.id)) {
                known_for.push(media);
            }
        }
    }
    Ok(PersonSummary {
        id,
        provider: MetadataProviderKind::Tmdb,
        name: label(value, "name", true)?,
        original_name: label(value, "original_name", false)?,
        department: label(value, "known_for_department", false)?,
        profile: tmdb_image(value, "profile_path", "w500"),
        known_for,
    })
}
impl Tmdb {
    pub(super) async fn fetch_people(
        &self,
        query: &str,
        page: u32,
        language: &str,
    ) -> Result<PersonPage> {
        validate_search(query, page)?;
        let query = query.trim();
        let page_value = page.to_string();
        let popular = query.is_empty();
        let path = if popular {
            "person/popular"
        } else {
            "search/person"
        };
        let mut params = vec![("page", page_value.as_str()), ("include_adult", "false")];
        if !popular {
            params.push(("query", query));
        }
        let value = self.json_query(path, language, &params).await?;
        if number(&value, "page") != Some(page) {
            return Err(invalid("Person search page does not match the request."));
        }
        let total_pages = number(&value, "total_pages")
            .ok_or_else(|| invalid("Person page count missing."))?
            .min(500);
        let total_results = number(&value, "total_results")
            .ok_or_else(|| invalid("Person result count missing."))?;
        let rows = value["results"]
            .as_array()
            .filter(|rows| rows.len() <= 100)
            .ok_or_else(|| invalid("Invalid person result list."))?;
        if (total_pages == 0 && (total_results > 0 || !rows.is_empty()))
            || (total_results == 0 && !rows.is_empty())
            || (total_results > 0 && page > total_pages)
            || total_results < rows.len() as u32
        {
            return Err(invalid("Inconsistent person search counts."));
        }
        let mut seen = HashSet::new();
        let mut items = Vec::new();
        for row in rows {
            if row["adult"].as_bool() == Some(true) {
                continue;
            }
            let person = summary(row)?;
            if seen.insert(person.id) {
                items.push(person);
            }
        }
        Ok(PersonPage {
            items,
            page,
            total_pages,
            total_results,
        })
    }
}
