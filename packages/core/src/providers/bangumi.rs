//! Bounded Bangumi subject metadata adapter.
//!
//! Bangumi's public v0 API is useful for anime discovery without an API key.
//! The adapter intentionally exposes only title-level metadata through the
//! provider-neutral [`MetadataProvider`] contract; unsupported IMDb lookups
//! and season requests return explicit errors instead of guessing identities.

use super::MetadataProvider;
use crate::{metadata::bounded_bytes, models::*, providers::http::get, AppError, Result};
use async_trait::async_trait;
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use reqwest::Client;
use serde_json::{json, Value};

const PAGE_SIZE: u32 = 20;
const MAX_RESPONSE: usize = 4 * 1024 * 1024;

pub struct Bangumi {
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
        _ => Err(invalid("Bangumi returned invalid subject text.")),
    }
}

fn id(value: &Value) -> Result<u32> {
    value["id"]
        .as_u64()
        .and_then(|value| u32::try_from(value).ok())
        .filter(|value| *value > 0)
        .ok_or_else(|| invalid("Bangumi returned an invalid subject ID."))
}

fn subject_type(value: &Value) -> Result<u32> {
    value["type"]
        .as_u64()
        .and_then(|value| u32::try_from(value).ok())
        .filter(|value| matches!(value, 2 | 6))
        .ok_or_else(|| invalid("Bangumi returned an unsupported subject type."))
}

fn kind_for_type(subject_type: u32) -> &'static str {
    if subject_type == 6 {
        "movie"
    } else {
        "tv"
    }
}

fn image(value: &Value) -> Result<Option<String>> {
    let Some(raw) = value
        .get("images")
        .and_then(Value::as_object)
        .and_then(|images| {
            ["large", "common", "medium", "small", "grid"]
                .into_iter()
                .find_map(|key| images.get(key).and_then(Value::as_str))
        })
        .or_else(|| value.get("image").and_then(Value::as_str))
    else {
        return Ok(None);
    };
    let parsed =
        url::Url::parse(raw).map_err(|_| invalid("Bangumi returned an invalid image URL."))?;
    if parsed.scheme() != "https"
        || parsed.host_str() != Some("lain.bgm.tv")
        || parsed.username() != ""
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
        || parsed.path().is_empty()
    {
        return Err(invalid("Bangumi returned an unsafe image URL."));
    }
    Ok(Some(parsed.to_string()))
}

fn rating(value: &Value) -> Result<f64> {
    let score = value["rating"]["score"].as_f64().unwrap_or_default();
    if !(0.0..=10.0).contains(&score) {
        return Err(invalid("Bangumi returned an invalid rating."));
    }
    Ok(score)
}

fn year(value: &Value) -> Result<String> {
    let date = text(value, "date", 32)?;
    if date.is_empty() {
        return Ok(String::new());
    }
    let year = date
        .get(..4)
        .filter(|value| value.bytes().all(|byte| byte.is_ascii_digit()))
        .ok_or_else(|| invalid("Bangumi returned an invalid release date."))?;
    Ok(year.to_owned())
}

fn media(value: &Value, expected_kind: Option<&str>) -> Result<Media> {
    let subject_type = subject_type(value)?;
    let kind = kind_for_type(subject_type);
    if expected_kind.is_some_and(|expected| expected != kind) {
        return Err(invalid(
            "Bangumi subject type does not match the requested media kind.",
        ));
    }
    let title_cn = text(value, "name_cn", 500)?;
    let title = if title_cn.is_empty() {
        text(value, "name", 500)?
    } else {
        title_cn
    };
    if title.is_empty() {
        return Err(invalid("Bangumi returned a subject without a title."));
    }
    Ok(Media {
        episode_group: None,
        episode_order_revision: None,
        provider: MetadataProviderKind::Bangumi,
        imdb_id: None,
        facts: MediaFacts::default(),
        id: id(value)?,
        kind: kind.to_owned(),
        title,
        original_title: text(value, "name", 500)?,
        aliases: Vec::new(),
        original_language: Some("ja".to_owned()),
        year: year(value)?,
        overview: text(value, "summary", 20_000)?,
        poster: image(value)?,
        backdrop: None,
        rating: rating(value)?,
    })
}

async fn json(client: &Client, base: &str, path: &str, query: &[(&str, &str)]) -> Result<Value> {
    let response = get(client, &crate::providers::endpoint(base, path)?, &[], query).await?;
    serde_json::from_slice(&bounded_bytes(response, MAX_RESPONSE).await?).map_err(Into::into)
}

async fn post_json(
    client: &Client,
    base: &str,
    path: &str,
    query: &[(&str, &str)],
    body: &Value,
) -> Result<Value> {
    let url = crate::providers::endpoint(base, path)?;
    for attempt in 0..3 {
        let result = match client.post(&url).query(query).json(body).send().await {
            Ok(response) => crate::providers::checked(response).await,
            Err(error) => Err(error.into()),
        };
        match result {
            Err(error) if error.retryable && attempt < 2 => {
                tokio::time::sleep(std::time::Duration::from_millis(300 * (1 << attempt))).await;
            }
            Ok(response) => {
                return serde_json::from_slice(&bounded_bytes(response, MAX_RESPONSE).await?)
                    .map_err(Into::into);
            }
            Err(error) => return Err(error),
        }
    }
    unreachable!()
}

fn person_summary(value: &Value) -> Result<PersonSummary> {
    let id = id(value)?;
    let name = text(value, "name", 300)?;
    if name.is_empty() {
        return Err(invalid("Bangumi returned a person without a name."));
    }
    let career = value
        .get("career")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .find(|value| !value.trim().is_empty())
        .unwrap_or_default()
        .to_owned();
    if career.chars().count() > 300 || career.chars().any(char::is_control) {
        return Err(invalid("Bangumi returned an invalid person career."));
    }
    Ok(PersonSummary {
        id,
        provider: MetadataProviderKind::Bangumi,
        name,
        original_name: String::new(),
        department: career,
        profile: image(value)?,
        known_for: Vec::new(),
    })
}

fn person_infobox(value: &Value, key: &str) -> String {
    value
        .get("infobox")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|row| row.get("key").and_then(Value::as_str) == Some(key))
        .and_then(|row| row.get("value"))
        .and_then(|value| match value {
            Value::String(value) => Some(value.as_str()),
            Value::Array(values) => values.iter().find_map(Value::as_str),
            _ => None,
        })
        .unwrap_or_default()
        .trim()
        .chars()
        .take(300)
        .collect()
}

impl Bangumi {
    pub(crate) async fn browse_subjects(&self, request: &BrowseRequest) -> Result<MediaPage> {
        self.browse_subject_page(request, 30).await
    }

    pub(crate) async fn browse_subject_page(
        &self,
        request: &BrowseRequest,
        count: u32,
    ) -> Result<MediaPage> {
        let sort = match request.sort {
            BrowseSort::Popularity | BrowseSort::Rating => "rank",
            BrowseSort::ReleaseDate => "date",
            _ => {
                return Err(AppError::new(
                    "browse_request",
                    "Choose ranking or release date for Bangumi.",
                ))
            }
        };
        if request.filters.is_some() || !request.genre_ids.is_empty() {
            return Err(AppError::new(
                "browse_request",
                "Choose Bangumi category, year and sort filters.",
            ));
        }
        let offset = (request.page - 1) * count;
        let limit = count.to_string();
        let offset_text = offset.to_string();
        let year = request.year.map(|year| year.to_string());
        let category = request
            .bangumi_category
            .map(|category| category.to_string());
        let mut query = vec![
            ("type", "2"),
            ("sort", sort),
            ("limit", &limit),
            ("offset", &offset_text),
        ];
        if let Some(year) = &year {
            query.push(("year", year));
        }
        if let Some(category) = &category {
            query.push(("cat", category));
        }
        let result = json(&self.client, &self.base, "v0/subjects", &query).await?;
        let rows = result["data"]
            .as_array()
            .filter(|rows| rows.len() <= count as usize)
            .ok_or_else(|| invalid("Bangumi returned an invalid subject page."))?;
        let total = result["total"]
            .as_u64()
            .and_then(|total| u32::try_from(total).ok())
            .unwrap_or_else(|| {
                offset + rows.len() as u32 + u32::from(rows.len() == count as usize)
            });
        let items = rows
            .iter()
            .map(|item| media(item, Some("tv")))
            .collect::<Result<_>>()?;
        Ok(MediaPage {
            items,
            page: request.page,
            total_pages: total.div_ceil(count).min(500),
            total_results: total,
        })
    }

    pub(crate) async fn browse_calendar(&self, page: u32) -> Result<MediaPage> {
        self.browse_calendar_page(page, 30).await
    }

    pub(crate) async fn browse_calendar_page(&self, page: u32, limit: u32) -> Result<MediaPage> {
        let limit = limit as usize;
        let value = json(&self.client, &self.base, "calendar", &[]).await?;
        let days = value
            .as_array()
            .filter(|days| days.len() <= 7)
            .ok_or_else(|| invalid("Bangumi returned an invalid airing calendar."))?;
        let mut rows = Vec::new();
        for day in days {
            let items = day["items"]
                .as_array()
                .filter(|items| items.len() <= 200)
                .ok_or_else(|| invalid("Bangumi returned an invalid airing day."))?;
            rows.extend(items);
        }
        let count = rows.len();
        let mut items = Vec::new();
        for item in rows
            .into_iter()
            .skip((page as usize - 1) * limit)
            .take(limit)
        {
            let mut item = item.clone();
            let Some(object) = item.as_object_mut() else {
                return Err(invalid("Bangumi returned an invalid airing entry."));
            };
            object.entry("type").or_insert(2.into());
            if let Some(date) = object.get("air_date").cloned() {
                object.entry("date").or_insert(date);
            }
            if let Some(images) = object.get_mut("images").and_then(Value::as_object_mut) {
                for image in images.values_mut() {
                    if let Some(path) = image
                        .as_str()
                        .and_then(|url| url.strip_prefix("http://lain.bgm.tv/"))
                    {
                        *image = Value::String(format!("https://lain.bgm.tv/{path}"));
                    }
                }
            }
            items.push(media(&item, Some("tv"))?);
        }
        Ok(MediaPage {
            items,
            page,
            total_pages: count.div_ceil(limit) as u32,
            total_results: count as u32,
        })
    }

    /// Experimental Bangumi `POST /v0/search/persons` name search.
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
                "Enter a person's name to search Bangumi.",
            ));
        }
        let offset = page.saturating_sub(1).saturating_mul(PAGE_SIZE);
        let limit = PAGE_SIZE.to_string();
        let offset_value = offset.to_string();
        let value = post_json(
            &self.client,
            &self.base,
            "v0/search/persons",
            &[("limit", limit.as_str()), ("offset", offset_value.as_str())],
            &serde_json::json!({"keyword": query}),
        )
        .await?;
        let rows = value
            .get("data")
            .and_then(Value::as_array)
            .filter(|rows| rows.len() <= PAGE_SIZE as usize)
            .ok_or_else(|| invalid("Bangumi returned an invalid person search list."))?;
        let mut seen = std::collections::HashSet::new();
        let mut items = Vec::new();
        for row in rows {
            let person = person_summary(row)?;
            if seen.insert(person.id) {
                items.push(person);
            }
        }
        let total_results = value
            .get("total")
            .and_then(Value::as_u64)
            .and_then(|value| u32::try_from(value).ok())
            .ok_or_else(|| invalid("Bangumi person search total is missing."))?;
        let total_pages = if total_results == 0 {
            0
        } else {
            total_results.div_ceil(PAGE_SIZE).min(500)
        };
        if (total_pages == 0 && (total_results > 0 || !items.is_empty()))
            || (total_results == 0 && !items.is_empty())
            || (total_results > 0 && page > total_pages)
            || total_results < offset.saturating_add(items.len() as u32)
        {
            return Err(invalid("Inconsistent Bangumi person search counts."));
        }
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
            &format!("v0/persons/{person_id}"),
            &[],
        )
        .await?;
        if id(&value)? != person_id {
            return Err(invalid(
                "Bangumi person response does not match the selection.",
            ));
        }
        let name = text(&value, "name", 300)?;
        if name.is_empty() {
            return Err(invalid("Bangumi returned a person without a name."));
        }
        let career = value
            .get("career")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .find(|value| !value.trim().is_empty())
            .unwrap_or_default()
            .to_owned();
        let birthplace = ["出生地", "出生地点"]
            .into_iter()
            .map(|key| person_infobox(&value, key))
            .find(|value| !value.is_empty())
            .unwrap_or_default();
        Ok(PersonDetails {
            id: person_id,
            provider: MetadataProviderKind::Bangumi,
            name,
            biography: text(&value, "summary", 20_000)?,
            birthday: text(&value, "birth_day", 32)?,
            deathday: text(&value, "death_day", 32)?,
            birthplace,
            department: career,
            profile: image(&value)?,
        })
    }

    pub(crate) async fn subject_info(&self, id: u32) -> Result<Media> {
        let value = json(&self.client, &self.base, &format!("v0/subjects/{id}"), &[]).await?;
        media(&value, None)
    }

    pub(crate) async fn subject_relations(
        &self,
        id: u32,
        person: bool,
        offset: usize,
        count: usize,
    ) -> Result<Vec<Media>> {
        let path = if person {
            format!("v0/persons/{id}/subjects")
        } else {
            format!("v0/subjects/{id}/subjects")
        };
        let value = json(&self.client, &self.base, &path, &[]).await?;
        let rows = value
            .as_array()
            .ok_or_else(|| invalid("Bangumi returned invalid related titles."))?;
        let mut seen = std::collections::HashSet::new();
        Ok(rows
            .iter()
            .filter_map(|row| media(row.get("subject").unwrap_or(row), None).ok())
            .filter(|item| seen.insert(item.id))
            .skip(offset)
            .take(count)
            .collect())
    }

    pub(crate) async fn voice_credits(
        &self,
        id: u32,
        offset: usize,
        count: usize,
    ) -> Result<Vec<Value>> {
        let value = json(
            &self.client,
            &self.base,
            &format!("v0/subjects/{id}/characters"),
            &[],
        )
        .await?;
        let rows = value
            .as_array()
            .ok_or_else(|| invalid("Bangumi returned invalid voice credits."))?;
        rows.iter()
            .filter_map(|row| Some((row, row["actors"].as_array()?.first()?)))
            .skip(offset)
            .take(count)
            .map(|(character, actor)| {
                let actor_id = self::id(actor)?;
                Ok(
                    json!({"id": actor_id, "source": "bangumi", "media_source": "bangumi",
                    "name": text(actor, "name", 300)?, "character": text(character, "name", 300)?,
                    "profile_path": image(actor)?}),
                )
            })
            .collect()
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
        let value = json(
            &self.client,
            &self.base,
            &format!("v0/persons/{person_id}/subjects"),
            &[],
        )
        .await?;
        let rows = value
            .as_array()
            .filter(|rows| rows.len() <= 10_000)
            .ok_or_else(|| invalid("Bangumi returned an invalid person credit list."))?;
        let mut seen = std::collections::HashSet::new();
        let mut items = Vec::new();
        for row in rows {
            let subject = row
                .get("subject")
                .filter(|subject| subject.is_object())
                .unwrap_or(row);
            let Some(subject_type) = subject.get("type").and_then(Value::as_u64) else {
                return Err(invalid("Bangumi person credit type is missing."));
            };
            if !matches!(subject_type, 2 | 6) {
                continue;
            }
            if kind_for_type(subject_type as u32) != kind {
                continue;
            }
            let item = media(subject, Some(kind))?;
            if seen.insert(item.id) {
                items.push(item);
            }
        }
        let total_results = items.len() as u32;
        let total_pages = total_results.div_ceil(20);
        let items = items
            .into_iter()
            .skip((page as usize - 1) * 20)
            .take(20)
            .collect();
        Ok(MediaPage {
            items,
            page,
            total_pages,
            total_results,
        })
    }
}

fn validate_request(query: &str, kind: &str, page: u32) -> Result<()> {
    if !["movie", "tv"].contains(&kind)
        || query.trim().is_empty()
        || query.chars().count() > 200
        || query.chars().any(char::is_control)
        || !(1..=500).contains(&page)
    {
        return Err(AppError::new(
            "browse_request",
            "Bangumi searches need a movie or TV kind, a query of 1–200 characters and a page from 1–500.",
        ));
    }
    Ok(())
}

fn parse_search(value: &Value, kind: &str) -> Result<Vec<Media>> {
    let rows = value["list"]
        .as_array()
        .filter(|rows| rows.len() <= PAGE_SIZE as usize)
        .ok_or_else(|| invalid("Bangumi returned an invalid search list."))?;
    let mut seen = std::collections::HashSet::new();
    rows.iter()
        .map(|row| media(row, Some(kind)))
        .filter_map(|item| match item {
            Ok(item) if seen.insert(item.id) => Some(Ok(item)),
            Ok(_) => None,
            Err(error) => Some(Err(error)),
        })
        .collect()
}

#[async_trait]
impl MetadataProvider for Bangumi {
    async fn find_by_imdb(&self, _imdb: &str, _kind: &str, _language: &str) -> Result<Vec<Media>> {
        Err(AppError::new(
            "metadata_unsupported",
            "Bangumi does not provide IMDb identity lookup. Select TMDB for IMDb searches.",
        ))
    }

    async fn discover(&self, query: &str, kind: &str, _language: &str) -> Result<Vec<Media>> {
        validate_request(query, kind, 1)?;
        let subject_type = if kind == "movie" { "6" } else { "2" };
        let value = json(
            &self.client,
            &self.base,
            &format!(
                "search/subject/{}",
                utf8_percent_encode(query.trim(), NON_ALPHANUMERIC)
            ),
            &[("type", subject_type), ("sort", "match"), ("limit", "20")],
        )
        .await?;
        parse_search(&value, kind)
    }

    async fn details(&self, id: u32, kind: &str, _language: &str) -> Result<Media> {
        if id == 0 || !["movie", "tv"].contains(&kind) {
            return Err(AppError::new(
                "validation",
                "Select a valid Bangumi subject and media kind.",
            ));
        }
        let value = json(&self.client, &self.base, &format!("v0/subjects/{id}"), &[]).await?;
        media(&value, Some(kind))
    }

    async fn rich_details(&self, id: u32, kind: &str, language: &str) -> Result<MediaMetadata> {
        let media = self.details(id, kind, language).await?;
        Ok(MediaMetadata {
            english_title: None,
            release_date: media.year.clone(),
            tagline: String::new(),
            runtime_minutes: None,
            genres: Vec::new(),
            studios: Vec::new(),
            countries: Vec::new(),
            imdb_id: None,
            tvdb_id: None,
            douban_id: None,
            bangumi_id: Some(media.id),
            anilist_id: None,
            directors: Vec::new(),
            writers: Vec::new(),
            cast: Vec::new(),
            status: ProductionState::Unknown,
            seasons: Vec::new(),
            episode_count: None,
            next_episode: None,
            media,
            collection: None,
        })
    }

    async fn season(&self, _id: u32, _season: u32, _language: &str) -> Result<SeasonMetadata> {
        Err(AppError::new(
            "metadata_unsupported",
            "Bangumi episode groups are not available through this adapter. Select TMDB for season metadata.",
        ))
    }
}
