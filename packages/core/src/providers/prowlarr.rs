//! Prowlarr resource search adapter.
use super::{endpoint, get, string, IndexerProvider};
use crate::{
    models::{Release, ResourceMediaKind, ResourceQuery},
    AppError, Result,
};
use async_trait::async_trait;
use reqwest::Client;
use serde_json::Value;

fn media_category(value: &Value) -> Option<crate::models::ReleaseMediaCategory> {
    // Prowlarr normalizes tracker categories to the Torznab hierarchy.
    // Names can be localized and tracker-native numeric IDs are not used.
    crate::filters::facts::torznab_categories(
        value
            .as_array()?
            .iter()
            .map(|item| item.get("id").and_then(Value::as_u64)),
    )
}

fn magnet_link(value: &str, base: &url::Url, indexer_id: Option<u64>) -> bool {
    let Ok(link) = url::Url::parse(value) else {
        return false;
    };
    if link.scheme() == "magnet" {
        return link
            .query_pairs()
            .any(|(name, value)| name == "xt" && !value.is_empty());
    }
    let Some(id) = indexer_id.filter(|id| *id > 0) else {
        return false;
    };
    link.origin() == base.origin()
        && link.username().is_empty()
        && link.password().is_none()
        && link.fragment().is_none()
        && link.path() == format!("{}/{id}/download", base.path().trim_end_matches('/'))
        && link
            .query_pairs()
            .any(|(name, value)| name == "link" && !value.is_empty())
}

pub struct Prowlarr {
    pub client: Client,
    pub base: String,
    pub key: String,
}
#[async_trait]
impl IndexerProvider for Prowlarr {
    async fn search(&self, query: &str) -> Result<Vec<Release>> {
        self.search_query(&ResourceQuery::Text {
            query: query.into(),
        })
        .await
    }
    async fn search_query(&self, query: &ResourceQuery) -> Result<Vec<Release>> {
        query.validate()?;
        let (keyword, kind) = match query {
            ResourceQuery::Text { .. }
            | ResourceQuery::Categorized { .. }
            | ResourceQuery::TvSeason { .. }
            | ResourceQuery::MovieTitle { .. } => (query.keyword().to_owned(), "search"),
            ResourceQuery::Imdb { id, kind } => (
                format!("{{imdbid:{id}}}"),
                match kind {
                    ResourceMediaKind::Movie => "movie",
                    ResourceMediaKind::Tv => "tvsearch",
                },
            ),
        };
        let mut params = vec![("query", keyword.as_str()), ("type", kind)];
        if let Some(kind) = query.media_kind() {
            params.push((
                "categories",
                match kind {
                    ResourceMediaKind::Movie => "2000",
                    ResourceMediaKind::Tv => "5000",
                },
            ));
        }
        let search_url = endpoint(&self.base, "api/v1/search")?;
        let base = url::Url::parse(&self.base)
            .map_err(|_| AppError::new("configuration", "Enter a valid Prowlarr URL."))?;
        let response = get(
            &self.client,
            &search_url,
            &[("X-Api-Key", &self.key)],
            &params,
        )
        .await?;
        let body = crate::metadata::bounded_bytes(response, 8 * 1024 * 1024).await?;
        let values: Vec<Value> = serde_json::from_slice(&body).map_err(|_| {
            AppError::new(
                "site_response",
                "Prowlarr returned an invalid search response.",
            )
        })?;
        if values.len() > 10000 {
            return Err(AppError::new(
                "site_limit",
                "Prowlarr returned too many search results. Narrow the query.",
            ));
        }
        Ok(values
            .iter()
            .map(|v| {
                let flags = v["indexerFlags"].as_array();
                let has_flag = |name| {
                    flags.is_some_and(|flags| flags.iter().any(|flag| flag.as_str() == Some(name)))
                };
                let download_url = v["downloadUrl"]
                    .as_str()
                    .filter(|url| !url.trim().is_empty())
                    .or_else(|| {
                        v["magnetUrl"]
                            .as_str()
                            .filter(|url| magnet_link(url, &base, v["indexerId"].as_u64()))
                    })
                    .unwrap_or_default()
                    .to_owned();
                Release {
                    guid: string(v, "guid"),
                    title: string(v, "title"),
                    description: crate::filters::description_text(&string(v, "description")),
                    labels: v["labels"]
                        .as_array()
                        .map(|labels| {
                            labels
                                .iter()
                                .filter_map(|label| label.as_str().map(str::to_owned))
                                .collect()
                        })
                        .unwrap_or_default(),
                    indexer: string(v, "indexer"),
                    download_url,
                    size: v["size"].as_f64().unwrap_or_default(),
                    seeders: v["seeders"].as_u64().unwrap_or_default() as u32,
                    protocol: string(v, "protocol"),
                    info_hash: v["infoHash"].as_str().map(str::to_owned),
                    attributes: crate::models::ReleaseAttributes {
                        imdb_id: crate::search::reported_imdb_id(&v["imdbId"]),
                        media_category: media_category(&v["categories"]),
                        published_at: v["publishDate"]
                            .as_str()
                            .and_then(crate::filters::facts::timestamp),
                        download_volume_factor: if has_flag("freeleech") || has_flag("neutralleech")
                        {
                            Some(0.0)
                        } else if has_flag("halfleech") {
                            Some(0.5)
                        } else {
                            None
                        },
                        upload_volume_factor: match (
                            has_flag("neutralleech"),
                            has_flag("doubleupload"),
                        ) {
                            (true, false) => Some(0.0),
                            (false, true) => Some(2.0),
                            _ => None,
                        },
                        ..Default::default()
                    },
                }
            })
            .filter(|r| r.protocol == "torrent" && !r.download_url.is_empty())
            .filter(|release| match query {
                ResourceQuery::Imdb { id, .. } => release
                    .attributes
                    .imdb_id
                    .as_ref()
                    .is_none_or(|found| found == id),
                _ => true,
            })
            .collect())
    }
}
