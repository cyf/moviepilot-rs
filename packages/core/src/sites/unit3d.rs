use super::*;
use crate::sites::statistics::{parse, SiteAccount};
use std::collections::HashSet;

impl DirectSite {
    pub(super) async fn unit3d_search(
        &self,
        query: &ResourceQuery,
        page: u32,
    ) -> Result<SiteSearchPage> {
        if page >= 5 {
            return Err(AppError::new("validation", "Invalid site search page."));
        }
        let term = match query {
            ResourceQuery::Imdb { id, .. } => ("imdbId", &id[2..]),
            _ => ("name", query.keyword()),
        };
        let kind = query.media_kind();
        let request = self
            .request(Method::GET, self.endpoint("api/torrents/filter")?, true)?
            .header("Accept", "application/json")
            .query(&[term, ("page", &(page + 1).to_string()), ("perPage", "25")]);
        let body = self.json_document(self.read(request).await?).await?;
        let rows = body["data"].as_array().ok_or_else(invalid)?;
        let mut seen = HashSet::new();
        let mut releases = Vec::new();
        for row in rows.iter().take(100) {
            let Some(id) = parse::number(&row["id"])
                .ok()
                .flatten()
                .filter(|id| *id > 0)
            else {
                continue;
            };
            let attributes = &row["attributes"];
            let category = attributes["category"].as_str().map(str::to_ascii_lowercase);
            let video_kind = match category.as_deref() {
                Some("movie" | "movies") => Some(ResourceMediaKind::Movie),
                Some("tv" | "tv show" | "tv shows") => Some(ResourceMediaKind::Tv),
                _ => None,
            };
            let music = category.as_deref() == Some("music");
            if kind.is_some_and(|kind| {
                music
                    || video_kind.is_some_and(|reported| reported != kind)
                    || (video_kind.is_none() && matches!(query, ResourceQuery::Categorized { .. }))
            }) {
                continue;
            }
            let Some(title) = attributes["name"]
                .as_str()
                .filter(|name| !name.trim().is_empty())
            else {
                continue;
            };
            if !seen.insert(id) {
                continue;
            }
            let labels = ["category", "type", "resolution"]
                .into_iter()
                .filter_map(|key| attributes[key].as_str())
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
                .collect();
            let download_volume_factor = attributes["freeleech"]
                .as_str()
                .and_then(|value| value.strip_suffix('%'))
                .and_then(|value| value.parse::<u32>().ok())
                .filter(|value| *value <= 100)
                .map(|value| f64::from(100 - value) / 100.0);
            let media_category = if video_kind.is_some() {
                Some(ReleaseMediaCategory::Video)
            } else if music {
                Some(ReleaseMediaCategory::Music)
            } else {
                None
            };
            releases.push(Release {
                guid: format!("site:{}:{id}", self.config.id),
                title: title.to_owned(),
                description: crate::filters::description_text(
                    attributes["description"].as_str().unwrap_or_default(),
                ),
                labels,
                indexer: self.config.name.clone(),
                download_url: self.endpoint(&format!("api/torrents/{id}"))?.into(),
                size: attributes["size"]
                    .as_f64()
                    .filter(|size| *size >= 0.0)
                    .unwrap_or_default(),
                seeders: attributes["seeders"]
                    .as_u64()
                    .and_then(|count| count.try_into().ok())
                    .unwrap_or_default(),
                protocol: "torrent".into(),
                info_hash: None,
                attributes: ReleaseAttributes {
                    imdb_id: crate::search::reported_imdb_id(&attributes["imdb_id"]),
                    published_at: crate::filters::facts::source_timestamp(
                        &attributes["created_at"],
                    ),
                    download_volume_factor,
                    upload_volume_factor: attributes["double_upload"]
                        .as_bool()
                        .map(|double_upload| if double_upload { 2.0 } else { 1.0 }),
                    media_category,
                    ..Default::default()
                },
            });
        }
        Ok(SiteSearchPage {
            releases,
            has_more: body["links"]["next"].as_str().is_some(),
            truncated: rows.len() > 100,
        })
    }

    pub(super) async fn unit3d_download_url(&self, release: &Release) -> Result<url::Url> {
        let id = release
            .guid
            .strip_prefix(&format!("site:{}:", self.config.id))
            .and_then(|value| value.parse::<u64>().ok())
            .filter(|id| *id > 0)
            .ok_or_else(invalid)?;
        let request = self
            .request(
                Method::GET,
                self.endpoint(&format!("api/torrents/{id}"))?,
                true,
            )?
            .header("Accept", "application/json");
        let body = self.json_document(self.read(request).await?).await?;
        let row = body.get("data").unwrap_or(&body);
        let url = download_url(
            row["attributes"]["download_link"]
                .as_str()
                .ok_or_else(invalid)?,
        )?;
        if url.origin() != self.base.origin() {
            return Err(invalid());
        }
        Ok(url)
    }

    pub(super) async fn unit3d_statistics(&self) -> Result<SiteAccount> {
        let request = self
            .request(Method::GET, self.endpoint("api/user")?, true)?
            .header("Accept", "application/json");
        let body = self.json_document(self.read(request).await?).await?;
        parse::unit3d(body.get("data").unwrap_or(&body))
    }
}
