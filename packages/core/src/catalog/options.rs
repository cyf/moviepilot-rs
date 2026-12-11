//! Bounded names for discovery filter choices; no provider response reaches the UI.
use crate::{metadata::number, providers::Tmdb, AppError, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;
use ts_rs::TS;

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct CatalogCode {
    pub code: String,
    pub name: String,
    pub native_name: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct CatalogOption {
    pub id: u32,
    pub name: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct CatalogOptions {
    pub languages: Vec<CatalogCode>,
    pub countries: Vec<CatalogCode>,
    pub watch_providers: Vec<CatalogOption>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct CatalogKeywordPage {
    pub items: Vec<CatalogOption>,
    pub page: u32,
    pub total_pages: u32,
    pub total_results: u32,
}
pub(crate) fn validate_options(kind: &str, region: Option<&str>) -> Result<()> {
    super::valid_kind(kind)?;
    if region.is_some_and(|v| !super::filters::country(v)) {
        return Err(super::filters::invalid());
    }
    Ok(())
}
pub(crate) fn validate_keywords(query: &str, page: u32) -> Result<()> {
    if query.trim().is_empty()
        || query.chars().count() > 100
        || query.chars().any(char::is_control)
        || !(1..=500).contains(&page)
    {
        return Err(super::filters::invalid());
    }
    Ok(())
}
fn invalid() -> AppError {
    AppError::new("metadata_response", "Invalid discovery filter choices.")
}
fn name(value: &Value, key: &str, empty: bool) -> Result<String> {
    value[key]
        .as_str()
        .filter(|v| {
            v.len() <= 300 && (empty || !v.trim().is_empty()) && !v.chars().any(char::is_control)
        })
        .map(str::to_owned)
        .ok_or_else(invalid)
}
fn codes(value: &Value, key: &str) -> Result<Vec<CatalogCode>> {
    let rows = value
        .as_array()
        .filter(|v| v.len() <= 400)
        .ok_or_else(invalid)?;
    let mut seen = HashSet::new();
    let mut values = Vec::new();
    for row in rows {
        let code = name(row, key, false)?;
        if !(if key == "iso_639_1" {
            super::filters::language(&code)
        } else {
            super::filters::country(&code)
        }) || !seen.insert(code.clone())
        {
            return Err(invalid());
        }
        values.push(CatalogCode {
            code,
            name: name(row, "english_name", false)?,
            native_name: name(
                row,
                if key == "iso_639_1" {
                    "name"
                } else {
                    "native_name"
                },
                true,
            )?,
        });
    }
    values.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.code.cmp(&b.code)));
    Ok(values)
}
fn options(
    value: &Value,
    id_key: &str,
    name_key: &str,
    limit: usize,
) -> Result<Vec<CatalogOption>> {
    let rows = value
        .as_array()
        .filter(|v| v.len() <= limit)
        .ok_or_else(invalid)?;
    let mut seen = HashSet::new();
    let mut values = Vec::new();
    for row in rows {
        let id = number(row, id_key)
            .filter(|v| *v > 0 && seen.insert(*v))
            .ok_or_else(invalid)?;
        values.push(CatalogOption {
            id,
            name: name(row, name_key, false)?,
        });
    }
    Ok(values)
}
impl Tmdb {
    pub(crate) async fn fetch_catalog_options(
        &self,
        kind: &str,
        region: Option<&str>,
        language: &str,
    ) -> Result<CatalogOptions> {
        validate_options(kind, region)?;
        let path = format!("watch/providers/{kind}");
        let params = region
            .map(|v| vec![("watch_region", v)])
            .unwrap_or_default();
        let (languages, countries, providers) = tokio::try_join!(
            self.json_query("configuration/languages", language, &[]),
            self.json_query("configuration/countries", language, &[]),
            self.json_query(&path, language, &params),
        )?;
        let mut watch_providers =
            options(&providers["results"], "provider_id", "provider_name", 1000)?;
        watch_providers.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
        Ok(CatalogOptions {
            languages: codes(&languages, "iso_639_1")?,
            countries: codes(&countries, "iso_3166_1")?,
            watch_providers,
        })
    }
    pub(crate) async fn fetch_catalog_keywords(
        &self,
        query: &str,
        page: u32,
        language: &str,
    ) -> Result<CatalogKeywordPage> {
        validate_keywords(query, page)?;
        let number_string = page.to_string();
        let value = self
            .json_query(
                "search/keyword",
                language,
                &[("query", query.trim()), ("page", &number_string)],
            )
            .await?;
        if number(&value, "page") != Some(page) {
            return Err(invalid());
        }
        let items = options(&value["results"], "id", "name", 100)?;
        let total_pages = number(&value, "total_pages").ok_or_else(invalid)?.min(500);
        let total_results = number(&value, "total_results").ok_or_else(invalid)?;
        if (total_pages == 0 && (total_results > 0 || !items.is_empty()))
            || (total_results == 0 && !items.is_empty())
            || items.len() as u32 > total_results
        {
            return Err(invalid());
        }
        Ok(CatalogKeywordPage {
            items,
            page,
            total_pages,
            total_results,
        })
    }
}
