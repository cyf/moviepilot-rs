//! TMDB metadata adapter; catalog and rich metadata parsing live in their service modules.
use super::MetadataProvider;
use crate::{models::*, AppError, Result};
use async_trait::async_trait;
use reqwest::Client;
use serde_json::Value;

enum CatalogIdentity {
    Tmdb(u32),
    Imdb(String),
}

fn catalog_identity(query: &str, kind: &str) -> Result<Option<CatalogIdentity>> {
    let query = query.trim();
    if let Some(id) = crate::search::imdb_title_id(query) {
        return Ok(Some(CatalogIdentity::Imdb(id)));
    }
    if let Ok(url) = url::Url::parse(query) {
        if url.scheme() == "https" && url.username().is_empty() && url.password().is_none() {
            if let Some(mut segments) = url.path_segments() {
                let section = segments.next();
                let id = segments.next().unwrap_or_default();
                match url.host_str() {
                    Some("themoviedb.org" | "www.themoviedb.org") if section == Some(kind) => {
                        let id = id.split('-').next().unwrap_or_default();
                        if let Some(id) = id.parse::<u32>().ok().filter(|id| *id > 0) {
                            return Ok(Some(CatalogIdentity::Tmdb(id)));
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    let (tags, _) = crate::recognize::identity::tmdb_tags(query);
    match tags.ids.as_slice() {
        [] => Ok(None),
        [id] if !tags.conflict && tags.tv.is_none_or(|tv| tv == (kind == "tv")) => {
            Ok(Some(CatalogIdentity::Tmdb(*id)))
        }
        _ => Err(AppError::new(
            "browse_request",
            "Check the TMDB tags and selected media type.",
        )),
    }
}

pub struct Tmdb {
    pub client: Client,
    pub base: String,
    pub token: String,
}
impl Tmdb {
    pub(crate) async fn lookup_catalog_identity(
        &self,
        query: &str,
        kind: &str,
        language: &str,
    ) -> Result<Option<Vec<Media>>> {
        let Some(identity) = catalog_identity(query, kind)? else {
            return Ok(None);
        };
        let items = match identity {
            CatalogIdentity::Imdb(id) => self.find_by_imdb(&id, kind, language).await?,
            CatalogIdentity::Tmdb(id) => {
                let value = self.title_record(id, kind, language).await?;
                if value["adult"] == true {
                    Vec::new()
                } else {
                    vec![crate::catalog::parse_media(&value, kind)?]
                }
            }
        };
        Ok(Some(items))
    }

    async fn title_record(&self, id: u32, kind: &str, language: &str) -> Result<Value> {
        if id == 0 || !["movie", "tv"].contains(&kind) {
            return Err(AppError::new(
                "validation",
                "Select a valid movie or TV title.",
            ));
        }
        let value = self
            .json_query(
                &format!("{kind}/{id}"),
                language,
                &[(
                    "append_to_response",
                    "external_ids,alternative_titles,translations",
                )],
            )
            .await?;
        if crate::metadata::number(&value, "id") != Some(id) {
            return Err(AppError::new(
                "invalid_data",
                "Metadata response does not match the selected title.",
            ));
        }
        Ok(value)
    }

    pub(crate) async fn find_show_by_tvdb(&self, id: u32, language: &str) -> Result<Vec<Media>> {
        let mut matches = self
            .find_external(&id.to_string(), "tvdb_id", "tv", language)
            .await?;
        for media in &mut matches {
            if media.facts.tvdb_id.is_some_and(|reported| reported != id) {
                return Err(AppError::new(
                    "metadata_response",
                    "TMDB returned a conflicting TVDB identity.",
                ));
            }
            media.facts.tvdb_id = Some(id);
        }
        Ok(matches)
    }

    pub(crate) async fn match_show_by_tvdb(
        &self,
        tvdb: u32,
        tmdb: Option<u32>,
        imdb: Option<&str>,
        language: &str,
    ) -> Result<Vec<Media>> {
        let mut shows = self.find_show_by_tvdb(tvdb, language).await?;
        if let Some(tmdb) = tmdb {
            shows.retain(|media| media.id == tmdb);
        }
        if let Some(imdb) = imdb {
            let matches = self.find_by_imdb(imdb, "tv", language).await?;
            shows.retain(|show| matches.iter().any(|media| media.id == show.id));
            for show in &mut shows {
                show.imdb_id = Some(imdb.to_owned());
            }
        }
        if shows.is_empty() && (tmdb.is_some() || imdb.is_some()) {
            return Err(AppError::new(
                "metadata_identity",
                "The TVDB ID could not be matched to the other series IDs.",
            ));
        }
        Ok(shows)
    }

    pub(crate) async fn find_external(
        &self,
        id: &str,
        source: &str,
        kind: &str,
        language: &str,
    ) -> Result<Vec<Media>> {
        let value = self
            .json_query(
                &format!("find/{id}"),
                language,
                &[("external_source", source)],
            )
            .await?;
        let key = if kind == "tv" {
            "tv_results"
        } else {
            "movie_results"
        };
        let rows = value[key]
            .as_array()
            .filter(|rows| rows.len() <= 100)
            .ok_or_else(|| {
                AppError::new(
                    "metadata_response",
                    "Invalid external identity lookup results.",
                )
            })?;
        let mut seen = std::collections::HashSet::new();
        let mut items = Vec::new();
        for row in rows.iter().filter(|row| row["adult"] != true) {
            let item = crate::catalog::parse_media(row, kind)?;
            if seen.insert(item.id) {
                items.push(item);
            }
        }
        Ok(items)
    }
}

#[async_trait]
impl MetadataProvider for Tmdb {
    async fn find_by_imdb(&self, imdb: &str, kind: &str, language: &str) -> Result<Vec<Media>> {
        if !["movie", "tv"].contains(&kind) || !crate::search::valid_imdb_id(imdb) {
            return Err(AppError::new(
                "validation",
                "Select a valid IMDb identity and media kind.",
            ));
        }
        let mut matches = self.find_external(imdb, "imdb_id", kind, language).await?;
        for media in &mut matches {
            if media.imdb_id.as_deref().is_some_and(|id| id != imdb) {
                return Err(AppError::new(
                    "metadata_response",
                    "TMDB returned a conflicting IMDb identity.",
                ));
            }
            media.imdb_id = Some(imdb.to_owned());
        }
        Ok(matches)
    }
    async fn rich_details(&self, id: u32, kind: &str, language: &str) -> Result<MediaMetadata> {
        self.fetch_metadata(id, kind, language).await
    }
    async fn season(&self, id: u32, season: u32, language: &str) -> Result<SeasonMetadata> {
        self.fetch_season(id, season, language).await
    }
    async fn details(&self, id: u32, kind: &str, language: &str) -> Result<Media> {
        let value = self.title_record(id, kind, language).await?;
        crate::catalog::parse_media(&value, kind)
    }
    async fn discover(&self, query: &str, kind: &str, language: &str) -> Result<Vec<Media>> {
        if !["movie", "tv"].contains(&kind) || query.chars().count() > 200 {
            return Err(AppError::new(
                "browse_request",
                "Select movies or TV and a query of at most 200 characters.",
            ));
        }
        if let Some(items) = self.lookup_catalog_identity(query, kind, language).await? {
            return Ok(items);
        }
        let path = if query.trim().is_empty() {
            format!("trending/{kind}/week")
        } else {
            format!("search/{kind}")
        };
        let (title, year) = crate::catalog::title_search_query(query, kind);
        let year = year.map(|(key, year)| (key, year.to_string()));
        let mut params = vec![
            ("query", title.as_ref()),
            ("page", "1"),
            ("include_adult", "false"),
        ];
        if let Some((key, year)) = &year {
            params.push((*key, year.as_str()));
        }
        let value = self.json_query(&path, language, &params).await?;
        let rows = value["results"]
            .as_array()
            .filter(|rows| rows.len() <= 100)
            .ok_or_else(|| AppError::new("metadata_response", "Invalid discovery results."))?;
        rows.iter()
            .filter(|row| row["adult"].as_bool() != Some(true))
            .map(|row| crate::catalog::parse_media(row, kind))
            .collect()
    }
}
