use super::{invalid, validate_config, validate_url};
use crate::{
    metadata::bounded_bytes,
    models::*,
    providers::{checked, SiteProvider, SiteSearchPage},
    torrent::{info_hash, MAX_TORRENT_BYTES},
    AppError, Result,
};
use async_trait::async_trait;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use reqwest::{
    header::{HeaderValue, CONTENT_TYPE, LOCATION},
    Client, Method, RequestBuilder, Response,
};
use serde_json::{json, Value};
use std::time::Duration;
#[path = "gazelle.rs"]
mod gazelle;
#[path = "iptorrents.rs"]
mod iptorrents;
#[path = "statistics/fetch.rs"]
mod statistics;
#[path = "subtitle.rs"]
mod subtitle;
#[path = "totheglory.rs"]
mod totheglory;
#[path = "unit3d.rs"]
mod unit3d;

pub struct DirectSite {
    config: SiteConfig,
    client: Client,
    credential: Option<String>,
    base: url::Url,
}

fn subtitle_number(value: &Value) -> Option<u64> {
    value.as_u64().or_else(|| value.as_str()?.parse().ok())
}

const MTEAM_MOVIES: &[&str] = &["401", "419", "420", "421", "439", "405", "404"];
const MTEAM_TV: &[&str] = &["403", "402", "435", "438", "404", "405"];
const MTEAM_MUSIC: &[&str] = &["434", "406"];

fn mteam_categories(kind: Option<ResourceMediaKind>) -> &'static [&'static str] {
    match kind {
        Some(ResourceMediaKind::Movie) => MTEAM_MOVIES,
        Some(ResourceMediaKind::Tv) => MTEAM_TV,
        None => &[],
    }
}

fn mteam_category(value: &Value) -> Option<ReleaseMediaCategory> {
    let id = subtitle_number(value)?.to_string();
    if MTEAM_MUSIC.contains(&id.as_str()) {
        Some(ReleaseMediaCategory::Music)
    } else if MTEAM_MOVIES.contains(&id.as_str()) || MTEAM_TV.contains(&id.as_str()) {
        Some(ReleaseMediaCategory::Video)
    } else {
        None
    }
}

fn mteam_labels(row: &Value) -> Vec<String> {
    let current = row["labelsNew"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|label| {
            !label.is_empty() && label.len() <= 128 && !label.chars().any(char::is_control)
        })
        .take(32)
        .map(str::to_owned)
        .collect::<Vec<_>>();
    if !current.is_empty() {
        return current;
    }
    let mask = subtitle_number(&row["labels"])
        .filter(|mask| *mask <= 7)
        .unwrap_or_default();
    [("DIY", 1), ("国配", 2), ("中字", 4)]
        .into_iter()
        .filter(|(_, bit)| mask & bit != 0)
        .map(|(label, _)| label.to_owned())
        .collect()
}

impl DirectSite {
    pub(super) async fn browse_categories(
        &self,
        query: &ResourceQuery,
        page: u32,
        categories: &[u64],
    ) -> Result<SiteSearchPage> {
        if self.config.kind == SiteKind::Mtorrent {
            let categories = categories.iter().map(u64::to_string).collect::<Vec<_>>();
            let selected = categories.iter().map(String::as_str).collect::<Vec<_>>();
            return self.mtorrent(query.keyword(), page, &selected).await;
        }
        if categories.is_empty() || categories.len() > 32 || categories.contains(&0) {
            return Err(invalid());
        }
        match self.config.kind {
            SiteKind::NexusPhp if !super::totheglory(&self.config) => {
                return self
                    .nexus(
                        query.keyword(),
                        page,
                        self.nexus_search_area(
                            query.keyword(),
                            matches!(query, ResourceQuery::Imdb { .. }),
                        ),
                        categories,
                    )
                    .await;
            }
            SiteKind::Yema => {
                return self
                    .yema_categories_page(
                        query,
                        page,
                        categories.iter().copied().map(Some).collect(),
                    )
                    .await
            }
            SiteKind::Hddolby => {
                return self.hddolby_categories_page(query, page, categories).await
            }
            SiteKind::Haidan => {
                return self.haidan_query(query, page, categories).await;
            }
            SiteKind::Sunnypt => {
                return self.sunnypt_categories_page(query, page, categories).await
            }
            SiteKind::Rousi => {
                let category = categories
                    .iter()
                    .find_map(|id| {
                        crate::sites::ROUSI_CATEGORIES
                            .iter()
                            .find(|(category, _)| category == id)
                            .map(|(_, name)| *name)
                    })
                    .ok_or_else(invalid)?;
                return self.rousi_category_page(query, page, Some(category)).await;
            }
            _ => {}
        }
        if self.config.kind != SiteKind::TorrentLeech {
            return Err(AppError::new(
                "site_search_category",
                "This site does not support selecting category IDs.",
            ));
        }
        let matching: Vec<_> = categories
            .iter()
            .copied()
            .filter(|category| {
                query
                    .media_kind()
                    .is_none_or(|kind| super::torrentleech::categories(kind).contains(category))
            })
            .collect();
        if matching.is_empty() {
            return Ok(SiteSearchPage {
                releases: Vec::new(),
                truncated: false,
                has_more: false,
            });
        }
        self.torrentleech(query.keyword(), page, &matching).await
    }

    pub(super) async fn browse_page(
        &self,
        kind: Option<ResourceMediaKind>,
        page: u32,
    ) -> Result<SiteSearchPage> {
        if super::totheglory(&self.config) {
            return self.ttg_search("", kind, page).await;
        }
        match (self.config.kind, kind) {
            (SiteKind::Mtorrent, Some(kind)) => {
                self.mtorrent("", page, mteam_categories(Some(kind))).await
            }
            (SiteKind::TorrentLeech, Some(kind)) => {
                self.torrentleech("", page, super::torrentleech::categories(kind))
                    .await
            }
            (SiteKind::Iptorrents, Some(kind)) => self.ipt_search("", Some(kind), page).await,
            (SiteKind::Unit3d, Some(kind)) => {
                self.unit3d_search(
                    &ResourceQuery::Categorized {
                        query: String::new(),
                        kind,
                    },
                    page,
                )
                .await
            }
            (
                SiteKind::Yema
                | SiteKind::Hddolby
                | SiteKind::Sunnypt
                | SiteKind::Rousi
                | SiteKind::Haidan,
                Some(kind),
            ) => {
                self.search_query_page(
                    &ResourceQuery::Categorized {
                        query: String::new(),
                        kind,
                    },
                    page,
                )
                .await
            }
            (_, None) => self.search_page("", page).await,
            _ => Err(AppError::new(
                "site_search_category",
                "This site does not support filtering by media type.",
            )),
        }
    }
    pub(super) async fn subtitle_search(
        &self,
        query: &str,
        page: u32,
    ) -> Result<Vec<crate::subtitles::SubtitleResult>> {
        let request = self
            .request(Method::POST, self.endpoint("api/subtitle/search")?, true)?
            .json(&json!({"keyword": query, "pageNumber": page, "pageSize": 20}));
        let body = self.subtitle_response(request).await?;
        Self::subtitle_rows(&body, 20)
    }

    pub(super) async fn mtorrent_release_subtitles(
        &self,
        release_guid: &str,
    ) -> Result<Vec<crate::subtitles::SubtitleResult>> {
        let id = release_guid
            .strip_prefix(&format!("site:{}:", self.config.id))
            .and_then(|id| id.parse::<u64>().ok())
            .filter(|id| *id > 0)
            .ok_or_else(invalid)?;
        let request = self
            .request(Method::POST, self.endpoint("api/subtitle/list")?, true)?
            .form(&[("id", id)]);
        let body = self.subtitle_response(request).await?;
        Self::subtitle_rows(&body, 100)
    }

    fn subtitle_rows(body: &Value, limit: usize) -> Result<Vec<crate::subtitles::SubtitleResult>> {
        let data = &body["data"];
        let rows = data
            .as_array()
            .or_else(|| {
                ["data", "items", "records", "list"]
                    .into_iter()
                    .find_map(|key| data[key].as_array())
            })
            .ok_or_else(invalid)?;
        Ok(rows
            .iter()
            .take(limit)
            .filter_map(|row| {
                let file_id = subtitle_number(&row["id"])?;
                if file_id == 0 || file_id > 9_007_199_254_740_991 {
                    return None;
                }
                let file_name = ["filename", "fileName", "name"]
                    .into_iter()
                    .filter_map(|key| row[key].as_str())
                    .find(|value| !value.trim().is_empty())
                    .unwrap_or("subtitle");
                Some(crate::subtitles::SubtitleResult {
                    file_id,
                    file_name: file_name.chars().take(255).collect(),
                    language: row["lang"]
                        .as_str()
                        .or_else(|| row["language"].as_str())
                        .unwrap_or_default()
                        .chars()
                        .take(32)
                        .collect(),
                    downloads: subtitle_number(&row["hits"]).unwrap_or_default(),
                })
            })
            .collect())
    }

    pub(super) async fn subtitle_bytes(&self, file_id: u64) -> Result<Vec<u8>> {
        let request = self
            .request(Method::POST, self.endpoint("api/subtitle/genlink")?, true)?
            .form(&[("id", file_id.to_string())]);
        let body = self.subtitle_response(request).await?;
        let credential = body["data"]
            .as_str()
            .filter(|value| !value.is_empty() && value.len() <= 4096)
            .ok_or_else(invalid)?;
        let request = self
            .request(Method::GET, self.endpoint("api/subtitle/dlV2")?, false)?
            .query(&[("credential", credential)]);
        bounded_bytes(
            self.read(request).await?,
            crate::subtitles::MAX_SITE_SUBTITLE_BYTES,
        )
        .await
    }

    async fn subtitle_response(&self, request: RequestBuilder) -> Result<Value> {
        let bytes = bounded_bytes(self.read(request).await?, 1024 * 1024).await?;
        let body: Value = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
        if subtitle_number(&body["code"]) != Some(0) {
            return Err(invalid());
        }
        Ok(body)
    }

    async fn generated_rss(&self) -> Result<String> {
        if self
            .credential
            .as_ref()
            .is_none_or(|value| value.is_empty())
        {
            return Err(AppError::new(
                "credentials",
                match self.config.kind {
                    SiteKind::Mtorrent => "Configure this site's API key before generating RSS.",
                    _ => "Save the site's browser session cookie before generating RSS.",
                },
            ));
        }
        match self.config.kind {
            SiteKind::NexusPhp | SiteKind::Hddolby | SiteKind::Unit3d
                if super::rss::supports_generated_rss(&self.config) =>
            {
                let path = super::rss::endpoint(self.base.host_str().unwrap_or_default());
                // Link generation is a POST. Never automatically replay this operation.
                let response = self
                    .request(Method::POST, self.endpoint(path)?, true)?
                    .form(&super::rss::parameters(&self.config))
                    .send()
                    .await?;
                if response.status().is_redirection() {
                    return Err(AppError::new(
                        "authentication",
                        "The site redirected RSS generation. Refresh its saved browser session.",
                    ));
                }
                let html = self.html_document(checked(response).await?).await?;
                super::rss::extract(&html, &self.config)
            }
            SiteKind::Mtorrent => self.mtorrent_rss().await,
            SiteKind::TorrentLeech => self.torrentleech_rss().await,
            SiteKind::NexusPhp
            | SiteKind::Milkie
            | SiteKind::Yema
            | SiteKind::Tnode
            | SiteKind::Haidan
            | SiteKind::Hddolby
            | SiteKind::Rousi
            | SiteKind::Gazelle
            | SiteKind::Unit3d
            | SiteKind::Iptorrents
            | SiteKind::Sunnypt => Err(AppError::new(
                "site_rss_unsupported",
                "This site adapter does not generate private RSS feeds.",
            )),
        }
    }
    async fn torrentleech_rss(&self) -> Result<String> {
        let home = self
            .html_document(
                self.read(self.request(Method::GET, self.endpoint("")?, true)?)
                    .await?,
            )
            .await?;
        let (id, _) = super::statistics::parse::profile_link(&home, true)?;
        let mut edit = self.endpoint("")?;
        edit.path_segments_mut()
            .map_err(|_| invalid())?
            .pop_if_empty()
            .extend(["profile", &id, "edit"]);
        if edit.origin() != self.base.origin() {
            return Err(invalid());
        }
        let html = self
            .html_document(self.read(self.request(Method::GET, edit, true)?).await?)
            .await?;
        super::rss::torrentleech_extract(&html, &self.config)
    }
    async fn mtorrent_rss(&self) -> Result<String> {
        // Link generation is a POST. Never automatically replay this operation.
        let response = self
            .request(Method::POST, self.endpoint("api/rss/genlink")?, true)?
            .json(&super::rss::mtorrent_payload())
            .send()
            .await?;
        if response.status().is_redirection() {
            return Err(AppError::new(
                "authentication",
                "The site redirected RSS generation. Check the API key and base address.",
            ));
        }
        let value = self.json_document(checked(response).await?).await?;
        let ok = (value["code"].as_str() == Some("0") || value["code"].as_i64() == Some(0))
            || value["message"]
                .as_str()
                .is_some_and(|message| message.eq_ignore_ascii_case("SUCCESS"));
        if !ok {
            return Err(AppError::new(
                "site_api",
                "The site API rejected RSS generation. Check the API key and permissions.",
            ));
        }
        super::rss::mtorrent_extract(&value, &self.config)
    }
    pub fn new(config: SiteConfig, credential: Option<String>) -> Result<Self> {
        validate_config(&config)?;
        let base = validate_url(&config.url)?;
        if credential
            .as_ref()
            .is_some_and(|v| v.len() > 16384 || v.chars().any(char::is_control))
        {
            return Err(AppError::new(
                "site_credentials",
                "Invalid site credential header.",
            ));
        }
        if matches!(
            config.kind,
            SiteKind::Mtorrent
                | SiteKind::Milkie
                | SiteKind::Yema
                | SiteKind::Hddolby
                | SiteKind::Rousi
                | SiteKind::Sunnypt
                | SiteKind::Unit3d
        ) && credential.as_ref().is_none_or(|v| v.is_empty())
        {
            return Err(AppError::new(
                "credentials",
                "Configure this site's API key.",
            ));
        }
        if matches!(
            config.kind,
            SiteKind::TorrentLeech
                | SiteKind::Tnode
                | SiteKind::Haidan
                | SiteKind::Gazelle
                | SiteKind::Iptorrents
        ) && credential.as_ref().is_none_or(|v| v.is_empty())
        {
            return Err(AppError::new(
                "credentials",
                "Configure this site's browser session cookie.",
            ));
        }
        let client = Client::builder()
            .timeout(Duration::from_secs(config.timeout_seconds.into()))
            .connect_timeout(Duration::from_secs(8.min(config.timeout_seconds.into())))
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        Ok(Self {
            config,
            client,
            credential,
            base,
        })
    }
    fn endpoint(&self, path: &str) -> Result<url::Url> {
        url::Url::parse(&format!(
            "{}/{}",
            self.config.url.trim_end_matches('/'),
            path
        ))
        .map_err(|_| invalid())
    }
    fn request(
        &self,
        method: Method,
        url: url::Url,
        authenticated: bool,
    ) -> Result<RequestBuilder> {
        let mut request = self.client.request(method, url).header(
            "User-Agent",
            if self.config.user_agent.is_empty() {
                "MoviePilot-Desktop/0.1"
            } else {
                &self.config.user_agent
            },
        );
        if authenticated {
            request = request.header("Referer", self.base.as_str());
            if let Some(secret) = self.credential.as_ref().filter(|value| !value.is_empty()) {
                let header_value = match self.config.kind {
                    SiteKind::Unit3d => format!("Bearer {secret}"),
                    SiteKind::Rousi if !secret.starts_with("Bearer ") => {
                        format!("Bearer {secret}")
                    }
                    _ => secret.clone(),
                };
                let mut value = HeaderValue::from_str(&header_value).map_err(|_| {
                    AppError::new("site_credentials", "Invalid site credential header.")
                })?;
                value.set_sensitive(true);
                request = request.header(
                    match self.config.kind {
                        SiteKind::Mtorrent | SiteKind::Hddolby | SiteKind::Sunnypt => "x-api-key",
                        SiteKind::Milkie => "x-milkie-auth",
                        SiteKind::Yema | SiteKind::Rousi | SiteKind::Unit3d => "Authorization",
                        _ => "Cookie",
                    },
                    value,
                );
            }
        }
        Ok(request)
    }

    pub(super) async fn icon(&self) -> Result<String> {
        let mut url = self.endpoint("favicon.ico")?;
        let page = self.request(Method::GET, self.base.clone(), true)?;
        if let Ok(response) = self.read(page).await {
            if let (Ok(html), Ok(selector)) = (
                self.html_document(response).await,
                scraper::Selector::parse("link[rel~='icon'][href]"),
            ) {
                let document = scraper::Html::parse_document(&html);
                if let Some(candidate) = document
                    .select(&selector)
                    .filter_map(|element| element.value().attr("href"))
                    .filter_map(|href| self.base.join(href).ok())
                    .find(|candidate| {
                        candidate.origin() == self.base.origin()
                            && candidate.username().is_empty()
                            && candidate.password().is_none()
                    })
                {
                    url = candidate;
                }
            }
        }
        let request = self.request(Method::GET, url.clone(), true)?;
        if let Ok(response) = self.read(request).await {
            if let Ok(bytes) = bounded_bytes(response, 512 * 1024).await {
                if matches!(
                    image::guess_format(&bytes),
                    Ok(image::ImageFormat::Png
                        | image::ImageFormat::Ico
                        | image::ImageFormat::Jpeg
                        | image::ImageFormat::Gif
                        | image::ImageFormat::WebP)
                ) {
                    return Ok(STANDARD.encode(bytes));
                }
            }
        }
        Ok(url.to_string())
    }

    async fn read(&self, request: RequestBuilder) -> Result<Response> {
        for attempt in 0..3 {
            let result =
                async {
                    let response = request.try_clone().ok_or_else(invalid)?.send().await?;
                    if response.status().is_redirection() {
                        let login = response
                            .headers()
                            .get(LOCATION)
                            .and_then(|value| value.to_str().ok())
                            .and_then(|value| response.url().join(value).ok())
                            .is_some_and(|url| url.path().to_ascii_lowercase().contains("login"));
                        return Err(AppError::new(
                        if login { "authentication" } else { "site_redirect" },
                        "The site redirected its search. Check the base address and saved session.",
                    ));
                    }
                    checked(response).await
                }
                .await;
            match result {
                Err(error) if error.retryable && attempt < 2 => {
                    tokio::time::sleep(Duration::from_millis(250 * (attempt + 1))).await
                }
                other => return other,
            }
        }
        unreachable!()
    }
    async fn html_document(&self, response: Response) -> Result<String> {
        let encoding = response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| {
                v.split(';')
                    .find_map(|part| part.trim().strip_prefix("charset="))
            })
            .map(|s| s.trim_matches(['\'', '"']).to_owned());
        let bytes = bounded_bytes(response, 8 * 1024 * 1024)
            .await
            .map_err(|error| {
                if error.code == "metadata_limit" {
                    AppError::new("site_limit", "The site page exceeded its size limit.")
                } else {
                    error
                }
            })?;
        let encoding = encoding
            .as_deref()
            .and_then(|label| encoding_rs::Encoding::for_label(label.as_bytes()))
            .unwrap_or(encoding_rs::UTF_8);
        let (html, _, malformed) = encoding.decode(&bytes);
        if malformed {
            return Err(invalid());
        }
        Ok(html.into_owned())
    }
    async fn json_document(&self, response: Response) -> Result<Value> {
        let bytes = bounded_bytes(response, 4 * 1024 * 1024)
            .await
            .map_err(|error| {
                if error.code == "metadata_limit" {
                    AppError::new("site_limit", "The site response exceeded its limit.")
                } else {
                    error
                }
            })?;
        serde_json::from_slice(&bytes).map_err(|_| {
            let body =
                String::from_utf8_lossy(&bytes[..bytes.len().min(65536)]).to_ascii_lowercase();
            if body.trim_start().starts_with('<') {
                if body.contains("cf-challenge")
                    || body.contains("challenge-platform")
                    || body.contains("id=\"challenge-form\"")
                    || body.contains("id='challenge-form'")
                {
                    return AppError::new(
                        "site_challenge",
                        "The site requires browser verification. Update its session cookie.",
                    );
                }
                if body.contains("type=\"password\"") || body.contains("type='password'") {
                    return AppError::new(
                        "authentication",
                        "The site session expired. Update its session cookie.",
                    );
                }
            }
            invalid()
        })
    }
    async fn json(&self, response: Response) -> Result<Value> {
        let value = self.json_document(response).await?;
        if value["code"].as_str() != Some("0") && value["code"].as_i64() != Some(0) {
            return Err(AppError::new(
                "site_api",
                "The site API rejected the request. Check the API key and permissions.",
            ));
        }
        Ok(value)
    }
    async fn mtorrent(
        &self,
        query: &str,
        page: u32,
        categories: &[&str],
    ) -> Result<SiteSearchPage> {
        let keyword = if query.len() > 2
            && query.starts_with("tt")
            && query[2..].bytes().all(|b| b.is_ascii_digit())
        {
            format!("https://www.imdb.com/title/{query}")
        } else {
            query.into()
        };
        let request=self.request(Method::POST,self.endpoint("api/torrent/search")?,true)?.json(&json!({"keyword":keyword,"categories":categories,"pageNumber":page+1,"pageSize":100,"visible":1}));
        let data = self.json(self.read(request).await?).await?;
        let rows = data["data"]["data"]
            .as_array()
            .filter(|v| v.len() <= 100)
            .ok_or_else(invalid)?;
        let mut releases = Vec::new();
        for row in rows {
            let torrent_id = identifier(&row["id"])?;
            let title = row["name"]
                .as_str()
                .filter(|v| {
                    !v.trim().is_empty() && v.len() <= 4096 && !v.chars().any(char::is_control)
                })
                .ok_or_else(invalid)?;
            let size = number(&row["size"])?;
            let seeders =
                u32::try_from(number(&row["status"]["seeders"])?).map_err(|_| invalid())?;
            let (download_volume_factor, promotion_expires_at) = mtorrent_promotion(&row["status"]);
            releases.push(Release {
                guid: format!("site:{}:{torrent_id}", self.config.id),
                title: title.into(),
                description: crate::filters::description_text(
                    row["smallDescr"].as_str().unwrap_or_default(),
                ),
                labels: mteam_labels(row),
                indexer: self.config.name.clone(),
                download_url: self
                    .endpoint(&format!("api/torrent/genDlToken?id={torrent_id}"))?
                    .into(),
                size: size as f64,
                seeders,
                protocol: "torrent".into(),
                info_hash: None,
                attributes: crate::models::ReleaseAttributes {
                    imdb_id: crate::search::reported_imdb_id(&row["imdb"]),
                    published_at: crate::filters::facts::source_timestamp(&row["createdDate"]),
                    promotion_expires_at,
                    download_volume_factor,
                    upload_volume_factor: match row["status"]["discount"].as_str() {
                        Some("_2X" | "_2X_FREE" | "_2X_PERCENT_50") => Some(2.0),
                        Some("NORMAL" | "FREE" | "PERCENT_50" | "PERCENT_70") => Some(1.0),
                        _ => None,
                    },
                    media_category: mteam_category(&row["category"]),
                    ..Default::default()
                },
            });
        }
        let page_number = number(&data["data"]["pageNumber"])?;
        let pages = number(&data["data"]["totalPages"])?;
        if page_number != u64::from(page + 1)
            || pages > 100000
            || !rows.is_empty() && pages < page_number
        {
            return Err(invalid());
        }
        Ok(SiteSearchPage {
            releases,
            has_more: page_number < pages,
            truncated: false,
        })
    }
    async fn milkie(&self, query: &str, page: u32) -> Result<SiteSearchPage> {
        self.milkie_query(
            &ResourceQuery::Text {
                query: query.into(),
            },
            page,
        )
        .await
    }
    async fn milkie_query(&self, query: &ResourceQuery, page: u32) -> Result<SiteSearchPage> {
        let mut request = self
            .request(Method::GET, self.endpoint("api/v1/torrents")?, true)?
            .query(&[
                ("pi", page.to_string()),
                ("ps", "100".into()),
                ("oby", "created_at".into()),
                ("odir", "desc".into()),
            ]);
        let keyword = query.keyword();
        if !keyword.is_empty() {
            request = request.query(&[("query", keyword)]);
        }
        if let Some(kind) = query.media_kind() {
            request = request.query(&[(
                "categories",
                match kind {
                    ResourceMediaKind::Movie => "1",
                    ResourceMediaKind::Tv => "2",
                },
            )]);
        }
        let response = self.read(request).await?;
        let data = self.json_document(response).await?;
        let rows = data["torrents"]
            .as_array()
            .filter(|rows| rows.len() <= 100)
            .ok_or_else(invalid)?;
        let mut releases = Vec::new();
        for row in rows {
            let torrent_id = milkie_id(&row["id"])?;
            let title = row["releaseName"]
                .as_str()
                .filter(|value| {
                    !value.trim().is_empty()
                        && value.len() <= 4096
                        && !value.chars().any(char::is_control)
                })
                .ok_or_else(invalid)?;
            let size = number(&row["size"])?;
            let seeders = u32::try_from(number(&row["seeders"])?).map_err(|_| invalid())?;
            releases.push(Release {
                guid: format!("site:{}:{torrent_id}", self.config.id),
                title: title.into(),
                description: torrent_id.clone(),
                labels: vec![],
                indexer: self.config.name.clone(),
                download_url: self
                    .endpoint(&format!("api/v1/torrents/{torrent_id}/torrent"))?
                    .into(),
                size: size as f64,
                seeders,
                protocol: "torrent".into(),
                info_hash: None,
                attributes: crate::models::ReleaseAttributes {
                    imdb_id: crate::search::reported_imdb_id(&row["externals"]["imdb"]),
                    published_at: crate::filters::facts::source_timestamp(&row["createdAt"]),
                    download_volume_factor: Some(0.0),
                    ..Default::default()
                },
            });
        }
        Ok(SiteSearchPage {
            releases,
            has_more: rows.len() >= 100,
            truncated: false,
        })
    }
    async fn milkie_torrent(&self, release: &Release) -> Result<Vec<u8>> {
        let url = download_url(&release.download_url)?;
        if url.origin() != self.base.origin() {
            return Err(invalid());
        }
        let key = self
            .credential
            .as_deref()
            .filter(|value| !value.is_empty())
            .ok_or_else(|| AppError::new("credentials", "Configure this site's API key."))?;
        let response = self
            .read(self.request(Method::GET, url, true)?.query(&[("key", key)]))
            .await?;
        let bytes = bounded_bytes(response, MAX_TORRENT_BYTES)
            .await
            .map_err(|error| {
                if error.code == "metadata_limit" {
                    AppError::new(
                        "torrent_format",
                        "The torrent file exceeded its size limit.",
                    )
                } else {
                    error
                }
            })?;
        info_hash(&bytes)?;
        Ok(bytes)
    }
    async fn yema(&self, query: &str, page: u32) -> Result<SiteSearchPage> {
        self.yema_query(
            &ResourceQuery::Text {
                query: query.into(),
            },
            page,
        )
        .await
    }
    async fn yema_query(&self, query: &ResourceQuery, page: u32) -> Result<SiteSearchPage> {
        self.yema_categories_page(query, page, yema_categories(query))
            .await
    }
    async fn yema_categories_page(
        &self,
        query: &ResourceQuery,
        page: u32,
        categories: Vec<Option<u64>>,
    ) -> Result<SiteSearchPage> {
        let mut releases = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut has_more = false;
        for category in categories {
            let mut body = json!({
                "pageParam": {"current": page + 1, "pageSize": 40},
                "sorter": {}
            });
            let keyword = query.keyword();
            if !keyword.is_empty() {
                body["keyword"] = json!(keyword);
            }
            if let Some(category_id) = category {
                body["categoryId"] = json!(category_id);
            }
            let request = self
                .request(
                    Method::POST,
                    self.endpoint("openApi/torrent/fetchOpenTorrentList.json")?,
                    true,
                )?
                .header(CONTENT_TYPE, "application/json")
                .json(&body);
            let data = self.json_document(self.read(request).await?).await?;
            if data["success"].as_bool() != Some(true) {
                return Err(AppError::new(
                    "site_api",
                    "The site API rejected the request. Check the API key and permissions.",
                ));
            }
            let rows = data["data"]
                .as_array()
                .filter(|rows| rows.len() <= 40)
                .ok_or_else(invalid)?;
            if rows.len() >= 40 {
                has_more = true;
            }
            for row in rows {
                let torrent_id = identifier(&row["id"])?;
                if !seen.insert(torrent_id.clone()) {
                    continue;
                }
                let title = row["showName"]
                    .as_str()
                    .filter(|value| {
                        !value.trim().is_empty()
                            && value.len() <= 4096
                            && !value.chars().any(char::is_control)
                    })
                    .ok_or_else(invalid)?;
                let size = number(&row["fileSize"])?;
                let seeders = u32::try_from(number(&row["seedNum"])?).map_err(|_| invalid())?;
                let category_id = row["categoryId"].as_u64().or_else(|| {
                    row["categoryId"]
                        .as_str()
                        .and_then(|value| value.parse().ok())
                });
                releases.push(Release {
                    guid: format!("site:{}:{torrent_id}", self.config.id),
                    title: title.into(),
                    description: crate::filters::description_text(
                        row["shortDesc"].as_str().unwrap_or_default(),
                    ),
                    labels: yema_labels(&row["tagList"]),
                    indexer: self.config.name.clone(),
                    download_url: self
                        .endpoint(&format!(
                            "openApi/torrent/generateDownloadKey.json?id={torrent_id}"
                        ))?
                        .into(),
                    size: size as f64,
                    seeders,
                    protocol: "torrent".into(),
                    info_hash: None,
                    attributes: crate::models::ReleaseAttributes {
                        media_category: yema_media_category(category_id),
                        published_at: crate::filters::facts::source_timestamp(&row["listingTime"]),
                        download_volume_factor: yema_download_factor(
                            row["downloadPromotion"].as_str(),
                        ),
                        upload_volume_factor: match row["uploadPromotion"].as_str() {
                            Some("none") => Some(1.0),
                            Some("one_half") => Some(1.5),
                            Some("double_upload") => Some(2.0),
                            _ => None,
                        },
                        promotion_expires_at: crate::filters::facts::source_timestamp(
                            &row["downloadPromotionEndTime"],
                        ),
                        ..Default::default()
                    },
                });
            }
        }
        Ok(SiteSearchPage {
            releases,
            has_more,
            truncated: false,
        })
    }
    async fn yema_torrent(&self, release: &Release) -> Result<Vec<u8>> {
        let torrent_id = release
            .guid
            .strip_prefix(&format!("site:{}:", self.config.id))
            .filter(|value| !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()))
            .ok_or_else(invalid)?;
        // Generating a download token changes external state and is never retried.
        let response = checked(
            self.request(
                Method::POST,
                self.endpoint("openApi/torrent/generateDownloadKey.json")?,
                true,
            )?
            .header(CONTENT_TYPE, "application/json")
            .json(&json!({ "id": torrent_id.parse::<u64>().map_err(|_| invalid())? }))
            .send()
            .await?,
        )
        .await?;
        let value = self.json_document(response).await?;
        if value["success"].as_bool() != Some(true) {
            return Err(AppError::new(
                "site_api",
                "The site API rejected the request. Check the API key and permissions.",
            ));
        }
        let token = value["data"]
            .as_str()
            .filter(|value| {
                !value.is_empty() && value.len() <= 4096 && !value.chars().any(char::is_control)
            })
            .ok_or_else(invalid)?;
        let mut url = self.endpoint("api/torrent/download1")?;
        url.query_pairs_mut().append_pair("token", token);
        if url.origin() != self.base.origin() {
            return Err(invalid());
        }
        if self.base.scheme() == "https" && url.scheme() != "https" {
            return Err(AppError::new(
                "site_redirect",
                "The site generated an insecure download address.",
            ));
        }
        let bytes = bounded_bytes(
            checked(self.request(Method::GET, url, true)?.send().await?).await?,
            MAX_TORRENT_BYTES,
        )
        .await
        .map_err(|error| {
            if error.code == "metadata_limit" {
                AppError::new(
                    "torrent_format",
                    "The torrent file exceeded its size limit.",
                )
            } else {
                error
            }
        })?;
        info_hash(&bytes)?;
        Ok(bytes)
    }
    async fn tnode_csrf(&self) -> Result<String> {
        let html = self
            .html_document(
                self.read(self.request(Method::GET, self.endpoint("")?, true)?)
                    .await?,
            )
            .await?;
        let token = html
            .split(r#"<meta name="x-csrf-token" content=""#)
            .nth(1)
            .and_then(|rest| rest.split('"').next())
            .filter(|value| {
                !value.is_empty() && value.len() <= 512 && !value.chars().any(char::is_control)
            })
            .ok_or_else(|| {
                AppError::new(
                    "authentication",
                    "The site session expired. Update its session cookie.",
                )
            })?;
        Ok(token.to_owned())
    }
    async fn tnode(&self, query: &str, page: u32) -> Result<SiteSearchPage> {
        let token = self.tnode_csrf().await?;
        let search_type = if query.len() > 2
            && query.starts_with("tt")
            && query[2..].bytes().all(|b| b.is_ascii_digit())
        {
            "imdbid"
        } else {
            "title"
        };
        let request = self
            .request(
                Method::POST,
                self.endpoint("api/torrent/advancedSearch")?,
                true,
            )?
            .header("X-CSRF-TOKEN", &token)
            .header(CONTENT_TYPE, "application/json; charset=utf-8")
            .json(&json!({
                "page": page + 1,
                "size": 100,
                "type": search_type,
                "keyword": query,
                "sorter": "id",
                "order": "desc",
                "tags": [],
                "category": [501, 502, 503, 504],
                "medium": [],
                "videoCoding": [],
                "audioCoding": [],
                "resolution": [],
                "group": []
            }));
        let data = self.json_document(self.read(request).await?).await?;
        let rows = data["data"]["torrents"]
            .as_array()
            .filter(|rows| rows.len() <= 100)
            .ok_or_else(invalid)?;
        let mut releases = Vec::new();
        for row in rows {
            let torrent_id = identifier(&row["id"])?;
            let title = row["title"]
                .as_str()
                .filter(|value| {
                    !value.trim().is_empty()
                        && value.len() <= 4096
                        && !value.chars().any(char::is_control)
                })
                .ok_or_else(invalid)?;
            let size = number(&row["size"])?;
            let seeders = u32::try_from(number(&row["seeding"])?).map_err(|_| invalid())?;
            releases.push(Release {
                guid: format!("site:{}:{torrent_id}", self.config.id),
                title: title.into(),
                description: crate::filters::description_text(
                    row["subtitle"].as_str().unwrap_or_default(),
                ),
                labels: vec![],
                indexer: self.config.name.clone(),
                download_url: self
                    .endpoint(&format!("api/torrent/download/{torrent_id}"))?
                    .into(),
                size: size as f64,
                seeders,
                protocol: "torrent".into(),
                info_hash: None,
                attributes: crate::models::ReleaseAttributes {
                    imdb_id: crate::search::reported_imdb_id(&row["imdb"]),
                    published_at: crate::filters::facts::source_timestamp(&row["upload_time"]),
                    download_volume_factor: crate::filters::facts::source_factor(
                        &row["downloadRate"],
                    ),
                    upload_volume_factor: crate::filters::facts::source_factor(&row["uploadRate"]),
                    ..Default::default()
                },
            });
        }
        Ok(SiteSearchPage {
            releases,
            has_more: rows.len() >= 100,
            truncated: false,
        })
    }
    fn hddolby_search_url(&self) -> Result<url::Url> {
        let host = self
            .base
            .host_str()
            .filter(|value| !value.is_empty())
            .ok_or_else(invalid)?;
        // Loopback fixtures keep search on the same origin; live hosts use api.<domain>.
        if host == "localhost" || host.parse::<std::net::IpAddr>().is_ok() {
            return self.endpoint("api/v1/torrent/search");
        }
        let api_host = host
            .strip_prefix("api.")
            .map(|value| format!("api.{value}"))
            .unwrap_or_else(|| format!("api.{host}"));
        if api_host.len() > 253
            || api_host
                .chars()
                .any(|c| !(c.is_ascii_alphanumeric() || c == '.' || c == '-'))
        {
            return Err(invalid());
        }
        url::Url::parse(&format!(
            "{}://{api_host}/api/v1/torrent/search",
            self.base.scheme()
        ))
        .map_err(|_| invalid())
    }
    async fn hddolby(&self, query: &str, page: u32) -> Result<SiteSearchPage> {
        self.hddolby_query(
            &ResourceQuery::Text {
                query: query.into(),
            },
            page,
        )
        .await
    }
    async fn hddolby_query(&self, query: &ResourceQuery, page: u32) -> Result<SiteSearchPage> {
        let categories: &[u64] = match query.media_kind() {
            Some(ResourceMediaKind::Movie) => &[401, 405],
            Some(ResourceMediaKind::Tv) => &[402, 403, 404, 405],
            None => &[401, 402, 403, 404, 405],
        };
        self.hddolby_categories_page(query, page, categories).await
    }
    async fn hddolby_categories_page(
        &self,
        query: &ResourceQuery,
        page: u32,
        categories: &[u64],
    ) -> Result<SiteSearchPage> {
        let request = self
            .request(Method::POST, self.hddolby_search_url()?, true)?
            .header(CONTENT_TYPE, "application/json")
            .json(&json!({
                "keyword": query.keyword(),
                "page_number": page,
                "page_size": 100,
                "categories": categories,
                "visible": 1
            }));
        let data = self.json_document(self.read(request).await?).await?;
        if data.get("error").is_some_and(|error| !error.is_null()) {
            return Err(AppError::new(
                "site_api",
                "The site API rejected the request. Check the API key and permissions.",
            ));
        }
        let rows = data["data"]
            .as_array()
            .filter(|rows| rows.len() <= 100)
            .ok_or_else(invalid)?;
        let mut releases = Vec::new();
        for row in rows {
            let torrent_id = identifier(&row["id"])?;
            let downhash = row["downhash"]
                .as_str()
                .filter(|value| {
                    !value.is_empty()
                        && value.len() <= 512
                        && value
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                })
                .ok_or_else(invalid)?;
            let title = row["name"]
                .as_str()
                .filter(|value| {
                    !value.trim().is_empty()
                        && value.len() <= 4096
                        && !value.chars().any(char::is_control)
                })
                .ok_or_else(invalid)?;
            let size = number(&row["size"])?;
            let seeders = u32::try_from(number(&row["seeders"])?).map_err(|_| invalid())?;
            let category = row["category"].as_u64();
            let mut download = self.endpoint("download.php")?;
            download
                .query_pairs_mut()
                .append_pair("id", &torrent_id)
                .append_pair("downhash", downhash);
            let promotion_until = row["promotion_until"]
                .as_str()
                .filter(|value| !value.is_empty() && !value.starts_with("0000-00-00"));
            releases.push(Release {
                guid: format!("site:{}:{torrent_id}", self.config.id),
                title: title.into(),
                description: crate::filters::description_text(
                    row["small_descr"].as_str().unwrap_or_default(),
                ),
                labels: hddolby_labels(row["tags"].as_str().unwrap_or_default()),
                indexer: self.config.name.clone(),
                download_url: download.into(),
                size: size as f64,
                seeders,
                protocol: "torrent".into(),
                info_hash: None,
                attributes: crate::models::ReleaseAttributes {
                    imdb_id: crate::search::reported_imdb_id(&row["imdb_id"]),
                    media_category: hddolby_media_category(category),
                    published_at: crate::filters::facts::source_timestamp(&row["added"]),
                    download_volume_factor: hddolby_download_factor(
                        row["promotion_time_type"].as_u64().or_else(|| {
                            row["promotion_time_type"]
                                .as_i64()
                                .and_then(|v| u64::try_from(v).ok())
                        }),
                    ),
                    promotion_expires_at: promotion_until
                        .and_then(crate::filters::facts::timestamp),
                    upload_volume_factor: match row["promotion_time_type"].as_u64() {
                        Some(3 | 4 | 6) => Some(2.0),
                        Some(0 | 1 | 2 | 5) => Some(1.0),
                        _ => None,
                    },
                    ..Default::default()
                },
            });
        }
        Ok(SiteSearchPage {
            releases,
            has_more: rows.len() >= 100,
            truncated: false,
        })
    }
    async fn hddolby_torrent(&self, release: &Release) -> Result<Vec<u8>> {
        let url = download_url(&release.download_url)?;
        if url.origin() != self.base.origin() {
            return Err(invalid());
        }
        // downhash authenticates the download; do not attach the API key as a Cookie.
        let bytes = bounded_bytes(
            checked(self.request(Method::GET, url, false)?.send().await?).await?,
            MAX_TORRENT_BYTES,
        )
        .await
        .map_err(|error| {
            if error.code == "metadata_limit" {
                AppError::new(
                    "torrent_format",
                    "The torrent file exceeded its size limit.",
                )
            } else {
                error
            }
        })?;
        info_hash(&bytes)?;
        Ok(bytes)
    }
    async fn sunnypt(&self, query: &str, page: u32) -> Result<SiteSearchPage> {
        self.sunnypt_query(
            &ResourceQuery::Text {
                query: query.into(),
            },
            page,
        )
        .await
    }
    async fn sunnypt_query(&self, query: &ResourceQuery, page: u32) -> Result<SiteSearchPage> {
        let categories = if let Some(kind) = query.media_kind() {
            let kind = match kind {
                ResourceMediaKind::Movie => "movie",
                ResourceMediaKind::Tv => "tv",
            };
            self.sunnypt_category_list()
                .await
                .unwrap_or_default()
                .into_iter()
                .filter(|category| category.2.iter().any(|media_type| media_type == kind))
                .map(|category| category.0)
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        self.sunnypt_categories_page(query, page, &categories).await
    }

    pub(super) async fn sunnypt_category_list(&self) -> Result<Vec<(u64, String, Vec<String>)>> {
        let request = self.request(Method::GET, self.endpoint("categories")?, true)?;
        let body = self.json_document(self.read(request).await?).await?;
        if body["code"] != 0 && body["code"] != "0" {
            return Err(invalid());
        }
        let rows = body["data"]
            .as_array()
            .filter(|rows| rows.len() <= 100)
            .ok_or_else(invalid)?;
        let mut seen = std::collections::HashSet::new();
        Ok(rows
            .iter()
            .filter_map(|row| {
                let id = number(&row["id"])
                    .ok()
                    .filter(|id| *id > 0 && seen.insert(*id))?;
                let name = row["name"]
                    .as_str()
                    .filter(|name| {
                        !name.is_empty() && name.len() <= 256 && !name.chars().any(char::is_control)
                    })
                    .map_or_else(|| id.to_string(), str::to_owned);
                let types = row["media_types"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .filter(|kind| matches!(*kind, "movie" | "tv" | "music"))
                    .map(str::to_owned)
                    .collect();
                Some((id, name, types))
            })
            .collect())
    }
    async fn sunnypt_categories_page(
        &self,
        query: &ResourceQuery,
        page: u32,
        categories: &[u64],
    ) -> Result<SiteSearchPage> {
        let mut request = self
            .request(Method::GET, self.endpoint("torrents")?, true)?
            .query(&[
                ("page", (page + 1).to_string()),
                ("page_size", "100".into()),
                ("sort", "created_at".into()),
                ("order", "desc".into()),
            ]);
        let keyword = query.keyword();
        if !keyword.is_empty() {
            request = request.query(&[("keyword", keyword)]);
        }
        if let Some(kind) = query.media_kind() {
            request = request.query(&[(
                "media_type",
                match kind {
                    ResourceMediaKind::Movie => "movie",
                    ResourceMediaKind::Tv => "tv",
                },
            )]);
        }
        if !categories.is_empty() {
            let categories = categories
                .iter()
                .map(u64::to_string)
                .collect::<Vec<_>>()
                .join(",");
            request = request.query(&[("categories", categories)]);
        }
        let data = self.json_document(self.read(request).await?).await?;
        if data["code"].as_str() != Some("0")
            && data["code"].as_i64() != Some(0)
            && data["code"].as_u64() != Some(0)
        {
            return Err(AppError::new(
                "site_api",
                "The site API rejected the request. Check the API key and permissions.",
            ));
        }
        let rows = data["data"]["items"]
            .as_array()
            .filter(|rows| rows.len() <= 100)
            .ok_or_else(invalid)?;
        let mut releases = Vec::new();
        for row in rows {
            let torrent_id = milkie_id(&row["id"])?;
            let title = row["title"]
                .as_str()
                .filter(|value| {
                    !value.trim().is_empty()
                        && value.len() <= 4096
                        && !value.chars().any(char::is_control)
                })
                .ok_or_else(invalid)?;
            let size = number(&row["size"])?;
            let seeders = u32::try_from(number(&row["seeders"])?).map_err(|_| invalid())?;
            let (download_volume_factor, promotion_expires_at) = rousi_promotion(&row["promotion"]);
            let labels = row["tags"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|tag| {
                    tag.as_str().and_then(|value| {
                        (!value.is_empty()
                            && value.len() <= 64
                            && !value.chars().any(char::is_control))
                        .then(|| value.to_owned())
                    })
                })
                .take(32)
                .collect();
            releases.push(Release {
                guid: format!("site:{}:{torrent_id}", self.config.id),
                title: title.into(),
                description: crate::filters::description_text(
                    row["subtitle"].as_str().unwrap_or_default(),
                ),
                labels,
                indexer: self.config.name.clone(),
                download_url: self
                    .endpoint(&format!("torrents/{torrent_id}/download-token"))?
                    .into(),
                size: size as f64,
                seeders,
                protocol: "torrent".into(),
                info_hash: None,
                attributes: crate::models::ReleaseAttributes {
                    imdb_id: crate::search::reported_imdb_id(&row["imdb_id"]),
                    media_category: match row["media_type"].as_str() {
                        Some("movie" | "tv") => Some(ReleaseMediaCategory::Video),
                        Some("music") => Some(ReleaseMediaCategory::Music),
                        _ => None,
                    },
                    published_at: crate::filters::facts::source_timestamp(&row["created_at"]),
                    download_volume_factor,
                    promotion_expires_at,
                    upload_volume_factor: rousi_upload_factor(&row["promotion"]),
                    ..Default::default()
                },
            });
        }
        Ok(SiteSearchPage {
            releases,
            has_more: rows.len() >= 100,
            truncated: false,
        })
    }
    async fn sunnypt_torrent(&self, release: &Release) -> Result<Vec<u8>> {
        let token_url = download_url(&release.download_url)?;
        if token_url.origin() != self.base.origin() {
            return Err(invalid());
        }
        // Download-token creation changes external state and is never retried.
        let value = self
            .json_document(
                checked(
                    self.request(Method::POST, token_url, true)?
                        .header("Accept", "application/json")
                        .send()
                        .await?,
                )
                .await?,
            )
            .await?;
        if value["code"].as_str() != Some("0")
            && value["code"].as_i64() != Some(0)
            && value["code"].as_u64() != Some(0)
        {
            return Err(AppError::new(
                "site_api",
                "The site API rejected the request. Check the API key and permissions.",
            ));
        }
        let url = download_url(value["data"]["download_url"].as_str().ok_or_else(invalid)?)?;
        if self.base.scheme() == "https" && url.scheme() != "https" {
            return Err(AppError::new(
                "site_redirect",
                "The site generated an insecure download address.",
            ));
        }
        let same_origin = url.origin() == self.base.origin();
        let bytes = bounded_bytes(
            checked(self.request(Method::GET, url, same_origin)?.send().await?).await?,
            MAX_TORRENT_BYTES,
        )
        .await
        .map_err(|error| {
            if error.code == "metadata_limit" {
                AppError::new(
                    "torrent_format",
                    "The torrent file exceeded its size limit.",
                )
            } else {
                error
            }
        })?;
        info_hash(&bytes)?;
        Ok(bytes)
    }
    async fn rousi(&self, query: &str, page: u32) -> Result<SiteSearchPage> {
        self.rousi_query(
            &ResourceQuery::Text {
                query: query.into(),
            },
            page,
        )
        .await
    }
    async fn rousi_query(&self, query: &ResourceQuery, page: u32) -> Result<SiteSearchPage> {
        let category = query.media_kind().map(|kind| match kind {
            ResourceMediaKind::Movie => "movie",
            ResourceMediaKind::Tv => "tv",
        });
        self.rousi_category_page(query, page, category).await
    }
    async fn rousi_category_page(
        &self,
        query: &ResourceQuery,
        page: u32,
        category: Option<&str>,
    ) -> Result<SiteSearchPage> {
        let mut request = self
            .request(Method::GET, self.endpoint("api/v1/torrents")?, true)?
            .query(&[
                ("page", (page + 1).to_string()),
                ("page_size", "100".into()),
            ]);
        let keyword = query.keyword();
        if !keyword.is_empty() {
            request = request.query(&[("keyword", keyword)]);
        }
        if let Some(category) = category {
            request = request.query(&[("category", category)]);
        }
        let data = self.json_document(self.read(request).await?).await?;
        if data["code"].as_i64() != Some(0) && data["code"].as_u64() != Some(0) {
            return Err(AppError::new(
                "site_api",
                "The site API rejected the request. Check the API key and permissions.",
            ));
        }
        let rows = data["data"]["torrents"]
            .as_array()
            .filter(|rows| rows.len() <= 100)
            .ok_or_else(invalid)?;
        let mut releases = Vec::new();
        for row in rows {
            let torrent_id = milkie_id(&row["id"])?;
            let title = row["title"]
                .as_str()
                .filter(|value| {
                    !value.trim().is_empty()
                        && value.len() <= 4096
                        && !value.chars().any(char::is_control)
                })
                .ok_or_else(invalid)?;
            let size = number(&row["size"])?;
            let seeders = u32::try_from(number(&row["seeders"])?).map_err(|_| invalid())?;
            let (download_volume_factor, promotion_expires_at) = rousi_promotion(&row["promotion"]);
            releases.push(Release {
                guid: format!("site:{}:{torrent_id}", self.config.id),
                title: title.into(),
                description: crate::filters::description_text(
                    row["subtitle"].as_str().unwrap_or_default(),
                ),
                labels: vec![],
                indexer: self.config.name.clone(),
                download_url: self
                    .endpoint(&format!("api/v1/torrents/{torrent_id}"))?
                    .into(),
                size: size as f64,
                seeders,
                protocol: "torrent".into(),
                info_hash: None,
                attributes: crate::models::ReleaseAttributes {
                    media_category: rousi_media_category(&row["category"]),
                    published_at: crate::filters::facts::source_timestamp(&row["created_at"]),
                    download_volume_factor,
                    promotion_expires_at,
                    upload_volume_factor: rousi_upload_factor(&row["promotion"]),
                    ..Default::default()
                },
            });
        }
        Ok(SiteSearchPage {
            releases,
            has_more: rows.len() >= 100,
            truncated: false,
        })
    }
    async fn rousi_torrent(&self, release: &Release) -> Result<Vec<u8>> {
        let detail = download_url(&release.download_url)?;
        if detail.origin() != self.base.origin() {
            return Err(invalid());
        }
        let value = self
            .json_document(self.read(self.request(Method::GET, detail, true)?).await?)
            .await?;
        let url = download_url(value["data"]["download_url"].as_str().ok_or_else(invalid)?)?;
        if self.base.scheme() == "https" && url.scheme() != "https" {
            return Err(AppError::new(
                "site_redirect",
                "The site generated an insecure download address.",
            ));
        }
        // Short-lived capability URLs must not receive the API bearer token.
        let same_origin = url.origin() == self.base.origin();
        let bytes = bounded_bytes(
            checked(self.request(Method::GET, url, same_origin)?.send().await?).await?,
            MAX_TORRENT_BYTES,
        )
        .await
        .map_err(|error| {
            if error.code == "metadata_limit" {
                AppError::new(
                    "torrent_format",
                    "The torrent file exceeded its size limit.",
                )
            } else {
                error
            }
        })?;
        info_hash(&bytes)?;
        Ok(bytes)
    }
    async fn haidan(&self, query: &str, page: u32) -> Result<SiteSearchPage> {
        self.haidan_query(
            &ResourceQuery::Text {
                query: query.into(),
            },
            page,
            &[],
        )
        .await
    }
    async fn haidan_query(
        &self,
        query: &ResourceQuery,
        page: u32,
        categories: &[u64],
    ) -> Result<SiteSearchPage> {
        if page != 0 {
            return Err(AppError::new(
                "site_query",
                "HaiDan does not support paged keyword search. Use the first response only.",
            ));
        }
        let keyword = query.keyword();
        let search_area = if keyword.len() > 2
            && keyword.starts_with("tt")
            && keyword[2..].bytes().all(|b| b.is_ascii_digit())
        {
            "4"
        } else {
            "0"
        };
        let categories = if categories.is_empty() {
            match query.media_kind() {
                Some(ResourceMediaKind::Movie) => "401,404,405".into(),
                Some(ResourceMediaKind::Tv) => "402,403,404,405".into(),
                None => String::new(),
            }
        } else {
            categories
                .iter()
                .map(u64::to_string)
                .collect::<Vec<_>>()
                .join(",")
        };
        let mut request = self
            .request(Method::GET, self.endpoint("torrents.php")?, true)?
            .query(&[
                ("isapi", "1"),
                ("search_area", search_area),
                ("search", keyword),
                ("search_mode", "0"),
            ]);
        if !categories.is_empty() {
            request = request.query(&[("cat", categories)]);
        }
        let data = self.json_document(self.read(request).await?).await?;
        if data["code"].as_i64() != Some(0) && data["code"].as_u64() != Some(0) {
            return Err(AppError::new(
                "site_api",
                "The site API rejected the request. Check the session cookie and permissions.",
            ));
        }
        let rows = data["data"].as_object().ok_or_else(invalid)?;
        if rows.len() > 100 {
            return Err(invalid());
        }
        let mut releases = Vec::new();
        for (torrent_id, row) in rows {
            if torrent_id.is_empty()
                || torrent_id.len() > 64
                || !torrent_id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            {
                return Err(invalid());
            }
            let title = row["name"]
                .as_str()
                .filter(|value| {
                    !value.trim().is_empty()
                        && value.len() <= 4096
                        && !value.chars().any(char::is_control)
                })
                .ok_or_else(invalid)?;
            let size = number(&row["size"])?;
            let seeders = u32::try_from(number(&row["seeders"])?).map_err(|_| invalid())?;
            let download_url = row["url"]
                .as_str()
                .ok_or_else(invalid)
                .and_then(download_url)?;
            if download_url.origin() != self.base.origin() {
                return Err(invalid());
            }
            let category = row["category"]
                .as_str()
                .map(str::to_owned)
                .or_else(|| row["category"].as_u64().map(|value| value.to_string()));
            releases.push(Release {
                guid: format!("site:{}:{torrent_id}", self.config.id),
                title: title.into(),
                description: crate::filters::description_text(
                    row["small_descr"].as_str().unwrap_or_default(),
                ),
                labels: vec![],
                indexer: self.config.name.clone(),
                download_url: download_url.into(),
                size: size as f64,
                seeders,
                protocol: "torrent".into(),
                info_hash: None,
                attributes: crate::models::ReleaseAttributes {
                    media_category: haidan_media_category(category.as_deref()),
                    published_at: crate::filters::facts::source_timestamp(&row["added"]),
                    download_volume_factor: haidan_download_factor(row["sp_state"].as_str()),
                    upload_volume_factor: match row["sp_state"].as_str() {
                        Some("3" | "4" | "6") => Some(2.0),
                        Some("1" | "2" | "5" | "7") => Some(1.0),
                        _ => None,
                    },
                    ..Default::default()
                },
            });
        }
        Ok(SiteSearchPage {
            releases,
            has_more: false,
            truncated: false,
        })
    }
    async fn torrentleech(
        &self,
        query: &str,
        page: u32,
        category_ids: &[u64],
    ) -> Result<SiteSearchPage> {
        if super::torrentleech::contains_chinese(query) || !query.is_empty() && page != 0 {
            return Err(AppError::new("site_query", "TorrentLeech requires English/original-title keywords and supports only the first keyword response. Narrow the query."));
        }
        let mut url = self.endpoint("torrents/browse/list")?;
        {
            let mut path = url.path_segments_mut().map_err(|_| invalid())?;
            if !category_ids.is_empty() {
                let ids = category_ids
                    .iter()
                    .map(u64::to_string)
                    .collect::<Vec<_>>()
                    .join(",");
                path.extend(["categories", &ids]);
            }
            if query.is_empty() {
                path.extend(["page", &(page + 1).to_string()]);
            } else {
                if !category_ids.is_empty() {
                    path.extend(["exact", "1"]);
                }
                path.extend(["query", query]);
            }
        }
        let response = self
            .read(
                self.request(Method::GET, url, true)?
                    .header("Accept", "application/json")
                    .header(CONTENT_TYPE, "application/json; charset=utf-8"),
            )
            .await?;
        let value = self.json_document(response).await?;
        super::torrentleech::parse(value, &self.config, query, page, category_ids)
    }
    async fn nexus(
        &self,
        query: &str,
        page: u32,
        search_area: u32,
        categories: &[u64],
    ) -> Result<SiteSearchPage> {
        let hhanclub = super::hhanclub(&self.config);
        let music = hhanclub
            && !categories.is_empty()
            && categories
                .iter()
                .all(|id| super::HHANCLUB_MUSIC_CATEGORIES.contains(id));
        let mut url = self.endpoint(if music { "special.php" } else { "torrents.php" })?;
        url.query_pairs_mut()
            .append_pair("search", query)
            .append_pair("search_area", &search_area.to_string())
            .append_pair("search_mode", "0")
            .append_pair("incldead", "0")
            .append_pair("page", &page.to_string());
        for category in categories {
            if hhanclub {
                url.query_pairs_mut()
                    .append_pair("cat[]", &category.to_string());
            } else {
                url.query_pairs_mut()
                    .append_pair(&format!("cat{category}"), "1");
            }
        }
        let response = self.read(self.request(Method::GET, url, true)?).await?;
        let html = self.html_document(response).await?;
        let mut result = super::nexus::parse(&html, &self.config, page)?;
        if music {
            for release in &mut result.releases {
                release.attributes.media_category = Some(ReleaseMediaCategory::Music);
            }
        }
        Ok(result)
    }

    fn nexus_search_area(&self, keyword: &str, imdb: bool) -> u32 {
        let eastgame = self.base.host_str() == Some("pt.eastgame.org");
        if imdb || (eastgame && crate::search::valid_imdb_id(keyword)) {
            self.config
                .imdb_search_area
                .unwrap_or(if eastgame { 4 } else { 0 })
        } else {
            0
        }
    }
}
#[cfg(test)]
#[path = "../../tests/unit/sites/adapter.rs"]
mod tests;
pub(super) fn number(value: &Value) -> Result<u64> {
    value
        .as_u64()
        .or_else(|| value.as_str().and_then(|v| v.parse().ok()))
        .ok_or_else(invalid)
}
fn milkie_id(value: &Value) -> Result<String> {
    value
        .as_str()
        .filter(|value| {
            !value.is_empty()
                && value.len() <= 64
                && value
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        })
        .map(str::to_owned)
        .or_else(|| number(value).ok().map(|value| value.to_string()))
        .filter(|value| !value.is_empty())
        .ok_or_else(invalid)
}
fn identifier(value: &Value) -> Result<String> {
    let number = number(value)?;
    if number == 0 {
        return Err(invalid());
    }
    Ok(number.to_string())
}
fn download_url(value: &str) -> Result<url::Url> {
    let url = url::Url::parse(value).map_err(|_| invalid())?;
    if !["http", "https"].contains(&url.scheme())
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || value.len() > 16384
    {
        return Err(invalid());
    }
    Ok(url)
}
#[async_trait]
impl SiteProvider for DirectSite {
    async fn acknowledge_message(&self, source_id: &str) -> Result<()> {
        self.statistics_message_receipt(source_id).await
    }
    async fn account_statistics(&self) -> Result<super::statistics::SiteAccount> {
        self.statistics().await
    }
    async fn rss_feed(&self) -> Result<String> {
        self.generated_rss().await
    }
    async fn search_page(&self, query: &str, page: u32) -> Result<SiteSearchPage> {
        if page >= 5 || query.len() > 500 {
            return Err(AppError::new(
                "validation",
                "Invalid site search page or query.",
            ));
        }
        match self.config.kind {
            SiteKind::NexusPhp if super::totheglory(&self.config) => {
                self.ttg_search(query, None, page).await
            }
            SiteKind::NexusPhp => {
                self.nexus(query, page, self.nexus_search_area(query, false), &[])
                    .await
            }
            SiteKind::Mtorrent => self.mtorrent(query, page, &[]).await,
            SiteKind::TorrentLeech => self.torrentleech(query, page, &[]).await,
            SiteKind::Milkie => self.milkie(query, page).await,
            SiteKind::Yema => self.yema(query, page).await,
            SiteKind::Tnode => self.tnode(query, page).await,
            SiteKind::Haidan => self.haidan(query, page).await,
            SiteKind::Hddolby => self.hddolby(query, page).await,
            SiteKind::Rousi => self.rousi(query, page).await,
            SiteKind::Sunnypt => self.sunnypt(query, page).await,
            SiteKind::Gazelle => self.gazelle_search(query, page).await,
            SiteKind::Unit3d => {
                self.unit3d_search(
                    &ResourceQuery::Text {
                        query: query.into(),
                    },
                    page,
                )
                .await
            }
            SiteKind::Iptorrents => self.ipt_search(query, None, page).await,
        }
    }
    async fn search_query_page(&self, query: &ResourceQuery, page: u32) -> Result<SiteSearchPage> {
        query.validate()?;
        if super::totheglory(&self.config) {
            return self
                .ttg_search(query.keyword(), query.media_kind(), page)
                .await;
        }
        if self.config.kind == SiteKind::Unit3d {
            return self.unit3d_search(query, page).await;
        }
        if matches!(query, ResourceQuery::Categorized { .. })
            && !super::supports_keyword_category(&self.config)
        {
            return Err(AppError::new(
                "site_search_category",
                "Choose Keywords to search this source.",
            ));
        }
        let kind = query.media_kind();
        if let (SiteKind::TorrentLeech, Some(kind)) = (self.config.kind, kind) {
            return self
                .torrentleech(query.keyword(), page, super::torrentleech::categories(kind))
                .await;
        }
        if page >= 5 {
            return Err(AppError::new("validation", "Invalid site search page."));
        }
        match self.config.kind {
            SiteKind::Mtorrent => {
                self.mtorrent(query.keyword(), page, mteam_categories(kind))
                    .await
            }
            SiteKind::Iptorrents => self.ipt_search(query.keyword(), kind, page).await,
            SiteKind::NexusPhp if matches!(query, ResourceQuery::Imdb { .. }) => {
                self.nexus(
                    query.keyword(),
                    page,
                    self.nexus_search_area(query.keyword(), true),
                    &[],
                )
                .await
            }
            SiteKind::Milkie => self.milkie_query(query, page).await,
            SiteKind::Yema => self.yema_query(query, page).await,
            SiteKind::Haidan => self.haidan_query(query, page, &[]).await,
            SiteKind::Hddolby => self.hddolby_query(query, page).await,
            SiteKind::Rousi => self.rousi_query(query, page).await,
            SiteKind::Sunnypt => self.sunnypt_query(query, page).await,
            _ => self.search_page(query.keyword(), page).await,
        }
    }
    async fn torrent(&self, release: &Release) -> Result<Vec<u8>> {
        if self.config.kind == SiteKind::Milkie {
            return self.milkie_torrent(release).await;
        }
        if self.config.kind == SiteKind::Yema {
            return self.yema_torrent(release).await;
        }
        if self.config.kind == SiteKind::Hddolby {
            return self.hddolby_torrent(release).await;
        }
        if self.config.kind == SiteKind::Rousi {
            return self.rousi_torrent(release).await;
        }
        if self.config.kind == SiteKind::Sunnypt {
            return self.sunnypt_torrent(release).await;
        }
        let mut url = download_url(&release.download_url)?;
        if url.origin() != self.base.origin() {
            return Err(invalid());
        }
        if self.config.kind == SiteKind::Gazelle {
            url = self.gazelle_download_url(url).await?;
        }
        if self.config.kind == SiteKind::Unit3d {
            url = self.unit3d_download_url(release).await?;
        }
        if self.config.kind == SiteKind::Mtorrent {
            let torrent_id = release
                .guid
                .strip_prefix(&format!("site:{}:", self.config.id))
                .filter(|value| !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()))
                .ok_or_else(invalid)?;
            // Generating a download token changes external state and is never retried.
            let response = checked(
                self.request(Method::POST, self.endpoint("api/torrent/genDlToken")?, true)?
                    .form(&[("id", torrent_id)])
                    .send()
                    .await?,
            )
            .await?;
            let token = self.json(response).await?;
            url = download_url(token["data"].as_str().ok_or_else(invalid)?)?;
            if self.base.scheme() == "https" && url.scheme() != "https" {
                return Err(AppError::new(
                    "site_redirect",
                    "The site generated an insecure download address.",
                ));
            }
        }
        for redirect in 0..=3 {
            let authenticated =
                self.config.kind != SiteKind::Unit3d && url.origin() == self.base.origin();
            let response = self
                .request(Method::GET, url.clone(), authenticated)?
                .send()
                .await?;
            if response.status().is_redirection() {
                if redirect == 3 {
                    return Err(AppError::new(
                        "site_redirect",
                        "The tracker download redirected too many times.",
                    ));
                }
                let next = response
                    .headers()
                    .get(LOCATION)
                    .and_then(|v| v.to_str().ok())
                    .ok_or_else(invalid)?;
                let next = download_url(url.join(next).map_err(|_| invalid())?.as_str())?;
                if self.config.kind == SiteKind::Unit3d && next.origin() != self.base.origin() {
                    return Err(invalid());
                }
                if url.scheme() == "https" && next.scheme() != "https" {
                    return Err(AppError::new(
                        "site_redirect",
                        "The tracker download redirected to an insecure address.",
                    ));
                }
                url = next;
                continue;
            }
            let bytes = bounded_bytes(checked(response).await?, MAX_TORRENT_BYTES)
                .await
                .map_err(|error| {
                    if error.code == "metadata_limit" {
                        AppError::new(
                            "torrent_format",
                            "The torrent file exceeded its size limit.",
                        )
                    } else {
                        error
                    }
                })?;
            info_hash(&bytes)?;
            return Ok(bytes);
        }
        unreachable!()
    }
}

fn rousi_promotion(value: &Value) -> (Option<f64>, Option<String>) {
    if value["is_active"].as_bool() != Some(true) {
        return (None, None);
    }
    (
        crate::filters::facts::source_factor(&value["down_multiplier"]),
        crate::filters::facts::source_timestamp(&value["until"]),
    )
}

fn rousi_upload_factor(value: &Value) -> Option<f64> {
    match value["is_active"].as_bool() {
        Some(true) => crate::filters::facts::source_factor(&value["up_multiplier"]),
        Some(false) => Some(1.0),
        None => None,
    }
}

fn rousi_media_category(value: &Value) -> Option<ReleaseMediaCategory> {
    let slug = value["slug"]
        .as_str()
        .or_else(|| value["name"].as_str())
        .or_else(|| value.as_str())
        .map(|value| value.to_ascii_lowercase())?;
    match slug.as_str() {
        "movie" | "tv" | "documentary" | "animation" | "variety" => {
            Some(ReleaseMediaCategory::Video)
        }
        "music" => Some(ReleaseMediaCategory::Music),
        _ => None,
    }
}

fn hddolby_download_factor(promotion: Option<u64>) -> Option<f64> {
    match promotion {
        Some(2) => Some(0.0),
        Some(5) => Some(0.5),
        Some(7) => Some(0.3),
        Some(6) | Some(1) | Some(3) | Some(4) => Some(1.0),
        Some(0) | None => None,
        Some(_) => Some(1.0),
    }
}

fn hddolby_media_category(category: Option<u64>) -> Option<ReleaseMediaCategory> {
    match category {
        Some(401..=405) => Some(ReleaseMediaCategory::Video),
        Some(406 | 408) => Some(ReleaseMediaCategory::Music),
        _ => None,
    }
}

fn hddolby_labels(tags: &str) -> Vec<String> {
    tags.split([';', ','])
        .filter_map(|tag| {
            Some(
                match tag.trim() {
                    "gf" => "官方",
                    "gy" => "国语",
                    "yy" => "粤语",
                    "ja" => "日语",
                    "ko" => "韩语",
                    "zz" => "中文字幕",
                    "jz" => "禁转",
                    "xz" => "限转",
                    "diy" => "DIY",
                    "sf" => "首发",
                    "yq" => "应求",
                    "m0" => "零魔",
                    "yc" => "原创",
                    "gz" => "官字",
                    "db" => "Dolby Vision",
                    "hdr10" => "HDR10",
                    "hdrm" => "HDR10+",
                    "tx" => "特效",
                    "lz" => "连载",
                    "wj" => "完结",
                    "hdrv" => "HDR Vivid",
                    "hlg" => "HLG",
                    "hq" => "高码率",
                    "hfr" => "高帧率",
                    _ => return None,
                }
                .to_owned(),
            )
        })
        .take(32)
        .collect()
}

fn haidan_download_factor(state: Option<&str>) -> Option<f64> {
    match state {
        Some("2" | "4") => Some(0.0),
        Some("5" | "6") => Some(0.5),
        Some("7") => Some(0.3),
        Some("1" | "3") => Some(1.0),
        _ => None,
    }
}

fn haidan_media_category(category: Option<&str>) -> Option<ReleaseMediaCategory> {
    match category {
        Some("401" | "404" | "405" | "402" | "403") => Some(ReleaseMediaCategory::Video),
        Some("406" | "408") => Some(ReleaseMediaCategory::Music),
        _ => None,
    }
}

fn yema_categories(query: &ResourceQuery) -> Vec<Option<u64>> {
    match query.media_kind() {
        Some(ResourceMediaKind::Movie) => vec![Some(4)],
        Some(ResourceMediaKind::Tv) => {
            vec![Some(5), Some(6), Some(13), Some(14), Some(15), Some(17)]
        }
        None => vec![None],
    }
}

fn yema_download_factor(promotion: Option<&str>) -> Option<f64> {
    match promotion {
        Some("free") => Some(0.0),
        Some("half") => Some(0.5),
        Some("none") => Some(1.0),
        _ => None,
    }
}

fn yema_media_category(category_id: Option<u64>) -> Option<ReleaseMediaCategory> {
    match category_id {
        Some(4 | 5 | 6 | 13 | 14 | 15 | 17) => Some(ReleaseMediaCategory::Video),
        Some(8 | 16) => Some(ReleaseMediaCategory::Music),
        _ => None,
    }
}

fn yema_labels(value: &Value) -> Vec<String> {
    let Some(tags) = value.as_array() else {
        return Vec::new();
    };
    tags.iter()
        .filter_map(|tag| {
            let id = tag
                .as_str()
                .map(str::to_owned)
                .or_else(|| tag.as_u64().map(|value| value.to_string()))?;
            Some(
                match id.as_str() {
                    "1" => "禁转",
                    "2" => "首发",
                    "3" => "官方",
                    "4" => "自制",
                    "5" => "国语",
                    "6" => "中字",
                    "7" => "粤语",
                    "8" => "英字",
                    "9" => "HDR10",
                    "10" => "杜比视界",
                    "11" => "分集",
                    "12" => "完结",
                    _ => return None,
                }
                .to_owned(),
            )
        })
        .take(32)
        .collect()
}

/// Map M-Team discount tokens to download-volume factors. Unknown tokens stay
/// unknown rather than inventing normal credit.
fn mtorrent_discount(value: Option<&str>) -> Option<f64> {
    match value {
        Some("FREE" | "_2X_FREE") => Some(0.0),
        Some("PERCENT_50" | "_2X_PERCENT_50") => Some(0.5),
        Some("PERCENT_70") => Some(0.3),
        Some("NORMAL" | "_2X") => Some(1.0),
        _ => None,
    }
}

/// Apply M-Team base discount, site-wide `promotionRule`, then mall single-free.
/// Unparseable non-empty expiry clears the factor so FREE predicates fail closed.
fn mtorrent_promotion(status: &Value) -> (Option<f64>, Option<String>) {
    let mut factor = mtorrent_discount(status["discount"].as_str());
    let mut expiry = &status["discountEndTime"];
    if status["promotionRule"].is_object() {
        let rule = &status["promotionRule"];
        factor = mtorrent_discount(Some(rule["discount"].as_str().unwrap_or("NORMAL")));
        if !rule["endTime"].is_null() && rule["endTime"] != "" {
            expiry = &rule["endTime"];
        }
    }
    if status["mallSingleFree"]["status"].as_str() == Some("ONGOING") {
        factor = Some(0.0);
        let end = &status["mallSingleFree"]["endDate"];
        if !end.is_null() && end != "" {
            expiry = end;
        }
    }
    let promotion_expires_at = crate::filters::facts::source_timestamp(expiry);
    let unknown_expiry = !expiry.is_null() && expiry != "" && promotion_expires_at.is_none();
    (
        if unknown_expiry { None } else { factor },
        promotion_expires_at,
    )
}
