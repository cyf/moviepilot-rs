//! Bounded Douban/Frodo metadata adapter.
//!
//! The adapter keeps the provider-neutral contract deliberately
//! small: title search, title details, and rich movie/TV metadata are mapped
//! into the local model.  Credentials are not required; the public Frodo
//! request signature is generated locally and a user-configurable mirror can
//! be used for deployments where the public endpoint is unavailable.

use super::MetadataProvider;
use crate::{metadata::bounded_bytes, models::*, providers::http::get, AppError, Result};
use async_trait::async_trait;
use hmac::{Hmac, KeyInit, Mac};
use percent_encoding::NON_ALPHANUMERIC;
use reqwest::Client;
use serde_json::{json, Value};
use sha1::Sha1;

const MAX_RESPONSE: usize = 4 * 1024 * 1024;
const PAGE_SIZE: u32 = 20;
const API_KEY: &str = "0dad551ec0f84ed02907ff5c42e8ec70";
const API_SECRET: &[u8] = b"bf7dddc7c9cfe6f7";
const IMDB_LOOKUP_KEY: &str = "0ab215a8b1977939201640fa14c66bab";

pub struct Douban {
    pub client: Client,
    pub base: String,
}

fn invalid(message: &str) -> AppError {
    AppError::new("metadata_response", message)
}

fn text(value: &Value, key: &str, limit: usize) -> Result<String> {
    match value.get(key) {
        None | Some(Value::Null) => Ok(String::new()),
        Some(Value::String(value))
            if value.chars().count() <= limit && !value.chars().any(char::is_control) =>
        {
            Ok(value.trim().to_owned())
        }
        _ => Err(invalid("Douban returned invalid metadata text.")),
    }
}

fn number(value: &Value, key: &str) -> Result<u32> {
    let parsed = match value.get(key) {
        Some(Value::Number(value)) => value.as_u64(),
        Some(Value::String(value)) => value.parse::<u64>().ok(),
        _ => None,
    };
    parsed
        .and_then(|value| u32::try_from(value).ok())
        .filter(|value| *value > 0)
        .ok_or_else(|| invalid("Douban returned an invalid media identity."))
}

fn media_kind(value: &Value) -> Option<&'static str> {
    let source = value
        .get("subtype")
        .or_else(|| value.get("target_type"))
        .or_else(|| value.get("type"))
        .and_then(Value::as_str)?;
    match source {
        "movie" | "film" => Some("movie"),
        "tv" | "teleplay" | "tv_series" => Some("tv"),
        _ => None,
    }
}

fn year(value: &Value) -> String {
    let direct = value.get("year").and_then(|v| match v {
        Value::Number(n) => n.to_string().into(),
        Value::String(s) => Some(s.clone()),
        _ => None,
    });
    let date = value
        .get("release_date")
        .and_then(Value::as_str)
        .or_else(|| {
            value
                .get("pubdate")
                .and_then(|v| v.get(0))
                .and_then(Value::as_str)
        });
    direct
        .or_else(|| date.map(str::to_owned))
        .unwrap_or_default()
        .chars()
        .take(4)
        .collect::<String>()
}

fn rating(value: &Value) -> f64 {
    let score = value
        .get("rating")
        .and_then(|v| v.get("value").or(Some(v)))
        .and_then(|v| v.as_f64().or_else(|| v.as_str()?.parse().ok()))
        .unwrap_or_default();
    if (0.0..=10.0).contains(&score) {
        score
    } else {
        0.0
    }
}

fn image(value: &Value) -> Result<Option<String>> {
    let raw = value
        .get("pic")
        .and_then(|pic| pic.get("large").or_else(|| pic.get("normal")))
        .and_then(Value::as_str)
        .or_else(|| value.get("cover_url").and_then(Value::as_str))
        .or_else(|| {
            value
                .get("cover")
                .and_then(|cover| cover.get("url").or_else(|| cover.get("large")))
                .and_then(Value::as_str)
        });
    let Some(raw) = raw.filter(|value| !value.trim().is_empty()) else {
        return Ok(None);
    };
    let parsed =
        url::Url::parse(raw).map_err(|_| invalid("Douban returned an invalid image URL."))?;
    let host = parsed.host_str().unwrap_or_default();
    if parsed.scheme() != "https"
        || !host.ends_with(".doubanio.com")
        || parsed.username() != ""
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
        || parsed.path().is_empty()
    {
        return Err(invalid("Douban returned an unsafe image URL."));
    }
    Ok(Some(parsed.to_string()))
}

fn clean_list(value: &Value, key: &str, limit: usize) -> Result<Vec<String>> {
    let Some(rows) = value.get(key) else {
        return Ok(Vec::new());
    };
    let rows = rows
        .as_array()
        .filter(|rows| rows.len() <= limit)
        .ok_or_else(|| invalid("Douban returned an invalid metadata list."))?;
    let mut result = Vec::new();
    for row in rows {
        let name = row
            .as_str()
            .or_else(|| row.get("name").and_then(Value::as_str))
            .unwrap_or_default()
            .trim();
        if name.is_empty() || name.chars().any(char::is_control) || name.chars().count() > 300 {
            continue;
        }
        if !result.iter().any(|item| item == name) {
            result.push(name.to_owned());
        }
    }
    Ok(result)
}

fn names(value: &Value, key: &str, limit: usize) -> Vec<String> {
    value
        .get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(limit)
        .filter_map(|row| {
            row.get("name")
                .and_then(Value::as_str)
                .filter(|name| !name.trim().is_empty())
                .map(|name| name.trim().to_owned())
        })
        .collect()
}

fn item_value(value: &Value) -> &Value {
    value
        .get("target")
        .filter(|target| target.is_object())
        .unwrap_or(value)
}

fn parse_media(value: &Value, expected_kind: Option<&str>) -> Result<Media> {
    let value = item_value(value);
    let kind = media_kind(value)
        .or(expected_kind)
        .ok_or_else(|| invalid("Douban did not identify the result as a movie or TV title."))?;
    if expected_kind.is_some_and(|expected| expected != kind) {
        return Err(invalid(
            "Douban media type does not match the requested kind.",
        ));
    }
    let title = text(value, "title", 500)?;
    if title.is_empty() {
        return Err(invalid("Douban returned a title without a name."));
    }
    Ok(Media {
        episode_group: None,
        episode_order_revision: None,
        provider: MetadataProviderKind::Douban,
        id: number(value, "id")?,
        kind: kind.to_owned(),
        title,
        original_title: text(value, "original_title", 500)?,
        aliases: Vec::new(),
        original_language: clean_list(value, "languages", 4)?.into_iter().next(),
        year: year(value),
        overview: text(value, "intro", 20_000).or_else(|_| text(value, "card_subtitle", 20_000))?,
        poster: image(value)?,
        backdrop: None,
        rating: rating(value),
        imdb_id: value
            .get("imdb_id")
            .and_then(Value::as_str)
            .filter(|id| crate::search::valid_imdb_id(id))
            .map(str::to_owned),
        facts: MediaFacts::default(),
    })
}

fn signature(path: &str, timestamp: &str) -> String {
    let request_path = url::Url::parse(path)
        .map(|url| url.path().to_owned())
        .unwrap_or_else(|_| path.to_owned());
    let encoded = percent_encoding::percent_encode(request_path.as_bytes(), NON_ALPHANUMERIC);
    let payload = format!("GET&{encoded}&{timestamp}");
    let mut mac = Hmac::<Sha1>::new_from_slice(API_SECRET).expect("fixed HMAC key");
    mac.update(payload.as_bytes());
    base64::Engine::encode(
        &base64::engine::general_purpose::STANDARD,
        mac.finalize().into_bytes(),
    )
}

async fn json(client: &Client, base: &str, path: &str, query: &[(&str, String)]) -> Result<Value> {
    let timestamp = chrono::Utc::now().format("%Y%m%d").to_string();
    let mut query = query.to_vec();
    query.extend([
        ("apiKey", API_KEY.to_owned()),
        ("os_rom", "android".to_owned()),
        ("_ts", timestamp.clone()),
        (
            "_sig",
            signature(
                &format!("{}/{}", base.trim_end_matches('/'), path),
                &timestamp,
            ),
        ),
    ]);
    let params = query
        .iter()
        .map(|(key, value)| (*key, value.as_str()))
        .collect::<Vec<_>>();
    let response = get(
        client,
        &crate::providers::endpoint(base, path)?,
        &[],
        &params,
    )
    .await?;
    serde_json::from_slice(&bounded_bytes(response, MAX_RESPONSE).await?).map_err(Into::into)
}

fn validate(query: &str, kind: &str) -> Result<()> {
    if !["movie", "tv"].contains(&kind)
        || query.trim().is_empty()
        || query.chars().count() > 200
        || query.chars().any(char::is_control)
    {
        return Err(AppError::new(
            "browse_request",
            "Douban searches need a movie or TV kind and a query of 1–200 characters.",
        ));
    }
    Ok(())
}

fn search_rows(value: &Value) -> Result<&[Value]> {
    value
        .get("items")
        .or_else(|| value.get("subjects"))
        .and_then(Value::as_array)
        .filter(|rows| rows.len() <= PAGE_SIZE as usize)
        .map(Vec::as_slice)
        .ok_or_else(|| invalid("Douban returned an invalid search list."))
}

fn person_profile(value: &Value) -> Option<String> {
    let cover_img = value
        .get("cover_img")
        .and_then(|cover| cover.get("url"))
        .and_then(Value::as_str)
        .map(|url| url.replace("/l/public/", "/s/public/"));
    let cover = value.get("cover").and_then(|cover| {
        ["large", "normal", "small"].into_iter().find_map(|key| {
            cover.get(key).and_then(|entry| match entry {
                Value::String(url) => Some(url.as_str()),
                Value::Object(map) => map.get("url").and_then(Value::as_str),
                _ => None,
            })
        })
    });
    cover_img
        .or_else(|| cover.map(str::to_owned))
        .and_then(|raw| {
            let mut wrapper = serde_json::Map::new();
            wrapper.insert(
                "pic".into(),
                Value::Object({
                    let mut pic = serde_json::Map::new();
                    pic.insert("large".into(), Value::String(raw));
                    pic
                }),
            );
            image(&Value::Object(wrapper)).ok().flatten()
        })
}

fn douban_person_id(value: &Value) -> Result<u32> {
    let parsed = value
        .get("target_id")
        .or_else(|| value.get("id"))
        .and_then(|value| match value {
            Value::Number(value) => value.as_u64(),
            Value::String(value) => value.parse::<u64>().ok(),
            _ => None,
        })
        .and_then(|value| u32::try_from(value).ok())
        .filter(|value| *value > 0);
    parsed.ok_or_else(|| invalid("Douban returned an invalid person identity."))
}

fn person_summary(value: &Value, query: &str) -> Result<Option<PersonSummary>> {
    let target = item_value(value);
    let name = text(target, "title", 300)?;
    if name.is_empty() || !name.contains(query) {
        return Ok(None);
    }
    Ok(Some(PersonSummary {
        id: douban_person_id(value)?,
        provider: MetadataProviderKind::Douban,
        name,
        original_name: String::new(),
        department: String::new(),
        profile: person_profile(target),
        known_for: Vec::new(),
    }))
}

fn person_extra(value: &Value, keys: &[&str]) -> String {
    value
        .get("extra")
        .and_then(|extra| extra.get("info"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find_map(|row| {
            let row = row.as_array()?;
            let key = row.first()?.as_str()?;
            if !keys.contains(&key) {
                return None;
            }
            row.get(1)?.as_str()
        })
        .unwrap_or_default()
        .trim()
        .chars()
        .take(300)
        .collect()
}

impl Douban {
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
                "Douban search pages must be between 1 and 500.",
            ));
        }
        if crate::search::valid_imdb_id(query.trim()) {
            let items = self.find_by_imdb(query.trim(), kind, language).await?;
            return Ok(MediaPage {
                total_results: items.len() as u32,
                total_pages: 1,
                page: 1,
                items,
            });
        }
        let start = (page - 1) * PAGE_SIZE;
        let value = json(
            &self.client,
            &self.base,
            "search/weixin",
            &[
                ("q", query.trim().to_owned()),
                ("start", start.to_string()),
                ("count", PAGE_SIZE.to_string()),
            ],
        )
        .await?;
        let mut seen = std::collections::HashSet::new();
        let items = search_rows(&value)?
            .iter()
            .map(|row| parse_media(row, Some(kind)))
            .filter_map(|item| match item {
                Ok(item) if seen.insert(item.id) => Some(Ok(item)),
                Ok(_) => None,
                Err(error) => Some(Err(error)),
            })
            .collect::<Result<Vec<_>>>()?;
        let reported = value
            .get("total")
            .and_then(Value::as_u64)
            .and_then(|value| u32::try_from(value).ok());
        let total_results = reported.unwrap_or_else(|| start.saturating_add(items.len() as u32));
        let total_pages = reported
            .map(|total| total.div_ceil(PAGE_SIZE).max(1))
            .unwrap_or_else(|| {
                if items.len() == PAGE_SIZE as usize {
                    page.saturating_add(1).min(500)
                } else {
                    page.max(1)
                }
            });
        Ok(MediaPage {
            items,
            page,
            total_results,
            total_pages,
        })
    }

    pub(crate) async fn browse_chart(&self, request: &BrowseRequest) -> Result<MediaPage> {
        self.browse_chart_page(request, 30).await
    }

    pub(crate) async fn browse_chart_page(
        &self,
        request: &BrowseRequest,
        count: u32,
    ) -> Result<MediaPage> {
        let path = match (request.kind.as_str(), request.source) {
            ("movie", BrowseSource::NowPlaying) => "subject_collection/movie_showing/items",
            ("movie", BrowseSource::Popular) => "subject_collection/movie_hot_gaia/items",
            ("movie", BrowseSource::TopRated) => "subject_collection/movie_top250/items",
            ("tv", BrowseSource::Popular) => "subject_collection/tv_hot/items",
            ("tv", BrowseSource::DoubanAnimation) => "subject_collection/tv_animation/items",
            ("tv", BrowseSource::DoubanWeeklyChinese) => {
                "subject_collection/tv_chinese_best_weekly/items"
            }
            ("tv", BrowseSource::DoubanWeeklyGlobal) => {
                "subject_collection/tv_global_best_weekly/items"
            }
            ("movie", BrowseSource::Filtered) => "movie/recommend",
            ("tv", BrowseSource::Filtered) => "tv/recommend",
            _ => {
                return Err(AppError::new(
                    "metadata_unsupported",
                    "Choose a supported Douban chart.",
                ))
            }
        };
        if request.filters.is_some()
            || request.year.is_some()
            || !request.genre_ids.is_empty()
            || request.sort != BrowseSort::Popularity
        {
            return Err(AppError::new(
                "browse_request",
                "Use the default filters for this Douban chart.",
            ));
        }
        let start = (request.page - 1) * count;
        let mut query = vec![("start", start.to_string()), ("count", count.to_string())];
        if request.source == BrowseSource::Filtered {
            query.extend([
                ("sort", request.douban_sort.as_deref().unwrap_or("R").into()),
                (
                    "tags",
                    request.douban_tags.as_deref().unwrap_or_default().join(","),
                ),
            ]);
        }
        let value = json(&self.client, &self.base, path, &query).await?;
        let rows = value["subject_collection_items"]
            .as_array()
            .or_else(|| value["items"].as_array())
            .or_else(|| value["recommendations"].as_array())
            .filter(|rows| rows.len() <= count as usize)
            .ok_or_else(|| invalid("Douban returned an invalid chart page."))?;
        let total = value["total"]
            .as_u64()
            .and_then(|total| u32::try_from(total).ok())
            .unwrap_or_else(|| start + rows.len() as u32 + u32::from(rows.len() == count as usize));
        let mut items: Vec<Media> = rows
            .iter()
            .map(|row| parse_media(row, Some(&request.kind)))
            .collect::<Result<_>>()?;
        if request.source == BrowseSource::Filtered {
            items.retain(|item| {
                item.poster.as_deref().is_some_and(|poster| {
                    ![
                        "movie_large.jpg",
                        "tv_normal.png",
                        "tv_normal.jpg",
                        "tv_large.jpg",
                    ]
                    .iter()
                    .any(|placeholder| poster.contains(placeholder))
                })
            });
        }
        Ok(MediaPage {
            items,
            page: request.page,
            total_pages: total.div_ceil(count),
            total_results: total,
        })
    }

    /// Name-based person search through Frodo `search/subjects?type=person`.
    pub async fn search_people(
        &self,
        query: &str,
        page: u32,
        _language: &str,
    ) -> Result<PersonPage> {
        crate::catalog::people::validate_search(query, page)?;
        let query = query.trim();
        if query.is_empty() {
            return Err(AppError::new(
                "browse_request",
                "Enter a person's name to search Douban.",
            ));
        }
        let start = page.saturating_sub(1).saturating_mul(PAGE_SIZE);
        let value = json(
            &self.client,
            &self.base,
            "search/subjects",
            &[
                ("type", "person".into()),
                ("q", query.to_owned()),
                ("start", start.to_string()),
                ("count", PAGE_SIZE.to_string()),
            ],
        )
        .await?;
        let rows = search_rows(&value)?;
        let mut seen = std::collections::HashSet::new();
        let mut items = Vec::new();
        for row in rows {
            let Some(person) = person_summary(row, query)? else {
                continue;
            };
            if seen.insert(person.id) {
                items.push(person);
            }
        }
        let reported = value
            .get("total")
            .and_then(Value::as_u64)
            .and_then(|value| u32::try_from(value).ok());
        let total_results = reported.unwrap_or_else(|| start.saturating_add(items.len() as u32));
        let total_pages = match reported {
            Some(0) => 0,
            Some(total) => total.div_ceil(PAGE_SIZE).clamp(1, 500),
            None if items.len() as u32 >= PAGE_SIZE => page.saturating_add(1).min(500),
            None => page.max(1),
        };
        Ok(PersonPage {
            items,
            page,
            total_pages,
            total_results,
        })
    }

    pub async fn person_details(&self, person_id: u32) -> Result<PersonDetails> {
        crate::catalog::people::validate_id(person_id)?;
        let value = json(
            &self.client,
            &self.base,
            &format!("elessar/subject/{person_id}"),
            &[],
        )
        .await?;
        if douban_person_id(&value)? != person_id {
            return Err(invalid(
                "Douban person response does not match the selection.",
            ));
        }
        let name = text(&value, "title", 300)?;
        if name.is_empty() {
            return Err(invalid("Douban returned a person without a name."));
        }
        Ok(PersonDetails {
            id: person_id,
            provider: MetadataProviderKind::Douban,
            name,
            biography: value
                .get("extra")
                .and_then(|extra| extra.get("short_info"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim()
                .to_owned(),
            birthday: person_extra(&value, &["出生日期", "生日"]),
            deathday: person_extra(&value, &["逝世日期", "去世日期"]),
            birthplace: person_extra(&value, &["出生地", "出生地点"]),
            department: person_extra(&value, &["职业"]),
            profile: person_profile(&value),
        })
    }

    pub(crate) async fn subject_info(&self, id: u32) -> Result<Media> {
        if let Ok(media) = self.details(id, "movie", "").await {
            return Ok(media);
        }
        self.details(id, "tv", "").await
    }

    pub(crate) async fn related_titles(
        &self,
        id: u32,
        kind: &str,
        start: usize,
        count: usize,
    ) -> Result<Vec<Media>> {
        let value = self
            .subject_page(id, kind, "recommendations", start, count)
            .await?;
        let rows = value
            .as_array()
            .or_else(|| value["items"].as_array())
            .ok_or_else(|| invalid("Douban returned invalid recommendations."))?;
        Ok(rows
            .iter()
            .take(count)
            .filter_map(|row| parse_media(item_value(row), Some(kind)).ok())
            .collect())
    }

    pub(crate) async fn comments(
        &self,
        id: u32,
        kind: &str,
        reviews: bool,
        start: usize,
        count: usize,
    ) -> Result<Value> {
        let action = if reviews { "reviews" } else { "interests" };
        let value = self.subject_page(id, kind, action, start, count).await?;
        let items: Vec<_> = value[action]
            .as_array()
            .into_iter()
            .flatten()
            .take(count)
            .map(|row| {
                let author = &row["user"];
                let identity = |value: &Value| {
                    value
                        .as_str()
                        .map(str::to_owned)
                        .or_else(|| value.as_u64().map(|id| id.to_string()))
                };
                let author = author.is_object().then(|| {
                    json!({"id": identity(&author["id"]),
                "name": author["name"], "avatar": author["avatar"], "url": author["url"]})
                });
                let mut item = json!({"id": identity(&row["id"]), "rating": row["rating"]["value"],
                "create_time": row["create_time"], "author": author,
                "url": row["url"].as_str().or_else(|| row["sharing_url"].as_str())});
                if reviews {
                    for field in ["title", "abstract", "useful_count", "comments_count"] {
                        item[field] = row[field].clone();
                    }
                } else {
                    item["comment"] = row["comment"].clone();
                    item["vote_count"] = row["vote_count"].clone();
                }
                item
            })
            .collect();
        Ok(
            json!({"start": value["start"].as_u64().unwrap_or(start as u64),
            "count": value["count"].as_u64().unwrap_or(items.len() as u64),
            "total": value["total"].as_u64().unwrap_or(items.len() as u64), "items": items}),
        )
    }

    pub(crate) async fn comment_page(
        &self,
        id: u32,
        kind: &str,
        reviews: bool,
        page: u32,
    ) -> Result<DoubanCommentPage> {
        let count = PAGE_SIZE as usize;
        let start = (page as usize - 1) * count;
        let value = self.comments(id, kind, reviews, start, count).await?;
        if value["start"].as_u64() != Some(start as u64) {
            return Err(invalid("Douban returned a different comment page."));
        }
        let rows = value["items"]
            .as_array()
            .ok_or_else(|| invalid("Douban returned invalid comments."))?;
        let copy_text = |value: &Value, limit: usize| {
            value
                .as_str()
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(|text| text.chars().take(limit).collect::<String>())
        };
        let items = rows
            .iter()
            .filter_map(|row| {
                Some(DoubanComment {
                    author: copy_text(&row["author"]["name"], 150),
                    title: copy_text(&row["title"], 300),
                    text: copy_text(&row[if reviews { "abstract" } else { "comment" }], 8_000)?,
                })
            })
            .collect();
        let has_more = page < 500
            && !rows.is_empty()
            && (start + rows.len()) < value["total"].as_u64().unwrap_or_default() as usize;
        Ok(DoubanCommentPage { items, has_more })
    }

    async fn subject_page(
        &self,
        id: u32,
        kind: &str,
        action: &str,
        start: usize,
        count: usize,
    ) -> Result<Value> {
        json(
            &self.client,
            &self.base,
            &format!("{kind}/{id}/{action}"),
            &[("start", start.to_string()), ("count", count.to_string())],
        )
        .await
    }

    pub async fn person_credits(&self, person_id: u32, kind: &str, page: u32) -> Result<MediaPage> {
        crate::catalog::people::validate_id(person_id)?;
        crate::catalog::people::validate_search("person", page)?;
        if !["movie", "tv"].contains(&kind) {
            return Err(AppError::new(
                "browse_request",
                "Select a movie or TV filmography.",
            ));
        }
        let detail = json(
            &self.client,
            &self.base,
            &format!("elessar/subject/{person_id}"),
            &[],
        )
        .await?;
        if douban_person_id(&detail)? != person_id {
            return Err(invalid(
                "Douban person response does not match the selection.",
            ));
        }
        let collection_id = detail
            .get("modules")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .find(|module| module.get("type").and_then(Value::as_str) == Some("work_collections"))
            .and_then(|module| module.get("payload"))
            .and_then(|payload| payload.get("id"))
            .and_then(|id| match id {
                Value::Number(value) => value.as_u64(),
                Value::String(value) => value.parse().ok(),
                _ => None,
            })
            .and_then(|id| u32::try_from(id).ok())
            .filter(|id| *id > 0);
        let Some(collection_id) = collection_id else {
            return Ok(MediaPage {
                items: Vec::new(),
                page,
                total_pages: 0,
                total_results: 0,
            });
        };
        let start = page.saturating_sub(1).saturating_mul(20);
        let value = json(
            &self.client,
            &self.base,
            &format!("elessar/work_collections/{collection_id}/works"),
            &[
                ("sortby", "time".into()),
                ("collection_title", "影视".into()),
                ("start", start.to_string()),
                ("count", "20".into()),
            ],
        )
        .await?;
        let works = value
            .get("works")
            .and_then(Value::as_array)
            .filter(|works| works.len() <= 20)
            .ok_or_else(|| invalid("Douban returned an invalid person credit list."))?;
        let mut seen = std::collections::HashSet::new();
        let mut items = Vec::new();
        for work in works {
            let subject = work
                .get("subject")
                .filter(|subject| subject.is_object())
                .ok_or_else(|| invalid("Douban person credit subject is missing."))?;
            if media_kind(subject).is_some_and(|value| value != kind) {
                continue;
            }
            let item = parse_media(subject, Some(kind))?;
            if seen.insert(item.id) {
                items.push(item);
            }
        }
        let reported = value
            .get("total")
            .and_then(|value| match value {
                Value::Number(value) => value.as_u64(),
                Value::String(value) => value.parse().ok(),
                _ => None,
            })
            .and_then(|value| u32::try_from(value).ok());
        let total_results = reported.unwrap_or_else(|| start.saturating_add(items.len() as u32));
        let total_pages = match reported {
            Some(0) => 0,
            Some(total) => total.div_ceil(20).clamp(1, 500),
            None if items.len() == 20 => page.saturating_add(1).min(500),
            None => page.max(1),
        };
        Ok(MediaPage {
            items,
            page,
            total_pages,
            total_results,
        })
    }
}

#[async_trait]
impl MetadataProvider for Douban {
    async fn find_by_imdb(&self, imdb: &str, kind: &str, _language: &str) -> Result<Vec<Media>> {
        if !crate::search::valid_imdb_id(imdb) || !matches!(kind, "movie" | "tv") {
            return Err(AppError::new(
                "validation",
                "Select a valid IMDb identity and media kind.",
            ));
        }
        let url = crate::providers::endpoint(&self.base, &format!("movie/imdb/{imdb}"))?;
        let response = self
            .client
            .post(url)
            .form(&[("apikey", IMDB_LOOKUP_KEY)])
            .send()
            .await?;
        if response.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(vec![]);
        }
        let response = crate::providers::checked(response).await?;
        let mut value: Value =
            serde_json::from_slice(&bounded_bytes(response, MAX_RESPONSE).await?)?;
        if value["id"].is_null() || media_kind(&value).is_some_and(|reported| reported != kind) {
            return Ok(vec![]);
        }
        if let Some(identifier) = value["id"].as_str() {
            if let Some(identifier) = identifier.strip_prefix(&format!("{kind}/")) {
                value["id"] = Value::String(identifier.to_owned());
            }
        }
        let mut media = parse_media(&value, Some(kind))?;
        if media
            .imdb_id
            .as_deref()
            .is_some_and(|reported| reported != imdb)
        {
            return Ok(vec![]);
        }
        media.imdb_id = Some(imdb.into());
        Ok(vec![media])
    }

    async fn discover(&self, query: &str, kind: &str, language: &str) -> Result<Vec<Media>> {
        validate(query, kind)?;
        if crate::search::valid_imdb_id(query.trim()) {
            return self.find_by_imdb(query.trim(), kind, language).await;
        }
        let value = json(
            &self.client,
            &self.base,
            "search/weixin",
            &[
                ("q", query.trim().to_owned()),
                ("start", "0".into()),
                ("count", PAGE_SIZE.to_string()),
            ],
        )
        .await?;
        let mut seen = std::collections::HashSet::new();
        search_rows(&value)?
            .iter()
            .map(|row| parse_media(row, Some(kind)))
            .filter_map(|item| match item {
                Ok(item) if seen.insert(item.id) => Some(Ok(item)),
                Ok(_) => None,
                Err(error) => Some(Err(error)),
            })
            .collect()
    }

    async fn details(&self, id: u32, kind: &str, _language: &str) -> Result<Media> {
        if id == 0 || !["movie", "tv"].contains(&kind) {
            return Err(AppError::new(
                "validation",
                "Select a valid Douban title and media kind.",
            ));
        }
        let value = json(&self.client, &self.base, &format!("{kind}/{id}"), &[]).await?;
        parse_media(&value, Some(kind))
    }

    async fn rich_details(&self, id: u32, kind: &str, _language: &str) -> Result<MediaMetadata> {
        if id == 0 || !["movie", "tv"].contains(&kind) {
            return Err(AppError::new(
                "validation",
                "Select a valid Douban title and media kind.",
            ));
        }
        let value = json(&self.client, &self.base, &format!("{kind}/{id}"), &[]).await?;
        let media = parse_media(&value, Some(kind))?;
        let release_date = value
            .get("release_date")
            .and_then(Value::as_str)
            .or_else(|| {
                value
                    .get("pubdate")
                    .and_then(|v| v.get(0))
                    .and_then(Value::as_str)
            })
            .unwrap_or(&media.year)
            .to_owned();
        let runtime_minutes = value
            .get("durations")
            .and_then(Value::as_array)
            .and_then(|rows| rows.first())
            .and_then(Value::as_str)
            .and_then(|value| {
                let digits = value
                    .chars()
                    .take_while(char::is_ascii_digit)
                    .collect::<String>();
                (!digits.is_empty()).then(|| digits.parse().ok()).flatten()
            });
        let metadata_id = media.id;
        Ok(MediaMetadata {
            english_title: None,
            media,
            collection: None,
            release_date,
            tagline: String::new(),
            runtime_minutes,
            genres: clean_list(&value, "genres", 30)?,
            studios: clean_list(&value, "production_companies", 30)?,
            countries: clean_list(&value, "countries", 30)?,
            imdb_id: value
                .get("imdb_id")
                .and_then(Value::as_str)
                .filter(|id| crate::search::valid_imdb_id(id))
                .map(str::to_owned),
            tvdb_id: None,
            douban_id: Some(metadata_id),
            bangumi_id: None,
            anilist_id: None,
            directors: names(&value, "directors", 30),
            writers: names(&value, "writers", 30),
            cast: names(&value, "actors", 30)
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
            status: ProductionState::Released,
            seasons: Vec::new(),
            episode_count: value
                .get("episodes_count")
                .and_then(Value::as_u64)
                .and_then(|value| u32::try_from(value).ok()),
            next_episode: None,
        })
    }

    async fn season(&self, _id: u32, _season: u32, _language: &str) -> Result<SeasonMetadata> {
        Err(AppError::new(
            "metadata_unsupported",
            "Douban does not expose stable season episode metadata. Select TMDB for episode details.",
        ))
    }
}
