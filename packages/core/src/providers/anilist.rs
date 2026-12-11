//! Bounded AniList GraphQL metadata adapter.
//!
//! AniList exposes public anime catalogue queries without an API key. The
//! provider maps its stable numeric anime IDs into the provider-neutral
//! media model and deliberately keeps unsupported IMDb/season operations
//! explicit instead of guessing cross-provider identities.

use super::MetadataProvider;
use crate::{
    metadata::bounded_bytes,
    models::*,
    providers::http::{checked, endpoint},
    AppError, Result,
};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use reqwest::Client;
use serde_json::{json, Value};

const MAX_RESPONSE: usize = 4 * 1024 * 1024;
const PAGE_SIZE: u32 = 20;

pub struct AniList {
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
        _ => Err(invalid("AniList returned invalid metadata text.")),
    }
}

fn number(value: &Value, key: &str) -> Result<u32> {
    value[key]
        .as_u64()
        .and_then(|value| u32::try_from(value).ok())
        .filter(|value| *value > 0)
        .ok_or_else(|| invalid("AniList returned an invalid media identity."))
}

fn title(value: &Value, language: &str, key: &str) -> Result<String> {
    let titles = value
        .get(key)
        .and_then(Value::as_object)
        .ok_or_else(|| invalid("AniList returned no title."))?;
    let english = titles
        .get("english")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
    let romaji = titles
        .get("romaji")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
    let native = titles
        .get("native")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
    let selected = if language.starts_with("zh") {
        native
    } else {
        english
    };
    let selected = if selected.is_empty() {
        if !romaji.is_empty() {
            romaji
        } else {
            native
        }
    } else {
        selected
    };
    if selected.is_empty()
        || selected.chars().count() > 500
        || selected.chars().any(char::is_control)
    {
        return Err(invalid("AniList returned an invalid media title."));
    }
    Ok(selected.to_owned())
}

fn original_title(value: &Value) -> Result<String> {
    let titles = value
        .get("title")
        .and_then(Value::as_object)
        .ok_or_else(|| invalid("AniList returned no original title."))?;
    let value = ["romaji", "native", "english"]
        .into_iter()
        .find_map(|key| titles.get(key).and_then(Value::as_str))
        .unwrap_or_default()
        .trim();
    if value.is_empty() || value.chars().count() > 500 || value.chars().any(char::is_control) {
        return Err(invalid("AniList returned an invalid original title."));
    }
    Ok(value.to_owned())
}

fn kind(value: &Value) -> Result<&'static str> {
    match value["format"].as_str() {
        Some("MOVIE") => Ok("movie"),
        Some("TV") | Some("TV_SHORT") | Some("SPECIAL") | Some("ONA") | Some("OVA") => Ok("tv"),
        _ => Err(invalid("AniList returned an unsupported anime format.")),
    }
}

fn image(value: &Value, key: &str) -> Result<Option<String>> {
    let Some(raw) = value.get(key).and_then(|value| {
        value
            .as_str()
            .or_else(|| value.get("large").and_then(Value::as_str))
            .filter(|value| !value.is_empty())
    }) else {
        return Ok(None);
    };
    let parsed =
        url::Url::parse(raw).map_err(|_| invalid("AniList returned an invalid image URL."))?;
    if parsed.scheme() != "https"
        || !matches!(
            parsed.host_str(),
            Some("s4.anilist.co") | Some("img.anili.st")
        )
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
        || parsed.path().is_empty()
    {
        return Err(invalid("AniList returned an unsafe image URL."));
    }
    Ok(Some(parsed.to_string()))
}

fn year(value: &Value) -> Result<String> {
    let year = value["startDate"]["year"]
        .as_u64()
        .and_then(|year| u32::try_from(year).ok());
    Ok(year
        .filter(|year| (1800..=2200).contains(year))
        .map(|year| year.to_string())
        .unwrap_or_default())
}

fn rating(value: &Value) -> Result<f64> {
    let score = value["averageScore"]
        .as_u64()
        .map(|score| score as f64 / 10.0)
        .unwrap_or_default();
    if !(0.0..=10.0).contains(&score) {
        return Err(invalid("AniList returned an invalid rating."));
    }
    Ok(score)
}

fn description(value: &Value) -> Result<String> {
    let raw = text(value, "description", 50_000)?;
    let mut plain = String::with_capacity(raw.len());
    let mut in_tag = false;
    for character in raw.chars() {
        match character {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            _ if !in_tag => plain.push(character),
            _ => {}
        }
    }
    let plain = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    if plain.chars().count() > 20_000 {
        return Err(invalid("AniList returned an oversized description."));
    }
    Ok(plain)
}

fn media(value: &Value, expected_kind: Option<&str>, language: &str) -> Result<Media> {
    let actual_kind = kind(value)?;
    if expected_kind.is_some_and(|expected| expected != actual_kind) {
        return Err(invalid(
            "AniList format does not match the requested media kind.",
        ));
    }
    Ok(Media {
        episode_group: None,
        episode_order_revision: None,
        provider: MetadataProviderKind::AniList,
        id: number(value, "id")?,
        kind: actual_kind.to_owned(),
        title: title(value, language, "title")?,
        original_title: original_title(value)?,
        aliases: ["romaji", "native", "english"]
            .into_iter()
            .filter_map(|key| text(&value["title"], key, 500).ok())
            .filter(|title| !title.is_empty())
            .collect(),
        original_language: Some("ja".to_owned()),
        year: year(value)?,
        overview: description(value)?,
        poster: image(value, "coverImage")?,
        backdrop: image(value, "bannerImage")?,
        rating: rating(value)?,
        imdb_id: None,
        facts: MediaFacts::default(),
    })
}

fn list_text(value: &Value, key: &str, limit: usize) -> Result<Vec<String>> {
    let rows = value
        .get(key)
        .and_then(Value::as_array)
        .filter(|rows| rows.len() <= limit)
        .ok_or_else(|| invalid("AniList returned an invalid metadata list."))?;
    let mut values = Vec::new();
    for row in rows {
        let value = row
            .as_str()
            .ok_or_else(|| invalid("AniList returned an invalid metadata value."))?
            .trim();
        if value.is_empty() || value.chars().any(char::is_control) || value.chars().count() > 200 {
            return Err(invalid("AniList returned invalid metadata text."));
        }
        if !values.iter().any(|existing| existing == value) {
            values.push(value.to_owned());
        }
    }
    Ok(values)
}

fn names(value: &Value, limit: usize) -> Result<Vec<String>> {
    let rows = value
        .as_array()
        .filter(|rows| rows.len() <= limit)
        .ok_or_else(|| invalid("AniList returned an invalid credit list."))?;
    let mut values = Vec::new();
    for row in rows {
        let name = row["node"]["name"]["full"]
            .as_str()
            .or_else(|| row["node"]["name"]["native"].as_str())
            .unwrap_or_default()
            .trim();
        if !name.is_empty()
            && !name.chars().any(char::is_control)
            && name.chars().count() <= 300
            && !values.iter().any(|existing| existing == name)
        {
            values.push(name.to_owned());
        }
    }
    Ok(values)
}

fn status(value: &Value) -> ProductionState {
    match value["status"].as_str() {
        Some("FINISHED") => ProductionState::Ended,
        Some("RELEASING") => ProductionState::Returning,
        Some("NOT_YET_RELEASED") => ProductionState::Planned,
        Some("CANCELLED") => ProductionState::Cancelled,
        _ => ProductionState::Unknown,
    }
}

fn next_episode(value: &Value) -> Option<EpisodeAirInfo> {
    let episode = value["nextAiringEpisode"]["episode"]
        .as_u64()
        .and_then(|episode| u32::try_from(episode).ok())
        .filter(|episode| *episode > 0 && *episode <= 9999)?;
    let timestamp = value["nextAiringEpisode"]["airingAt"].as_i64()?;
    let date = DateTime::<Utc>::from_timestamp(timestamp, 0)?
        .format("%Y-%m-%d")
        .to_string();
    Some(EpisodeAirInfo {
        season: 1,
        episode,
        title: String::new(),
        air_date: date,
    })
}

async fn graphql(client: &Client, base: &str, query: &str, variables: Value) -> Result<Value> {
    let url = endpoint(base, "")?;
    let response = client
        .post(url)
        .json(&json!({"query": query, "variables": variables}))
        .send()
        .await?;
    let response = checked(response).await?;
    let value: Value = serde_json::from_slice(&bounded_bytes(response, MAX_RESPONSE).await?)?;
    if value["errors"]
        .as_array()
        .is_some_and(|errors| !errors.is_empty())
    {
        return Err(invalid("AniList rejected the metadata query."));
    }
    value
        .get("data")
        .cloned()
        .ok_or_else(|| invalid("AniList returned no metadata data."))
}

fn validate(query: &str, kind: &str) -> Result<()> {
    if !["movie", "tv"].contains(&kind)
        || query.chars().count() > 200
        || query.chars().any(char::is_control)
    {
        return Err(AppError::new(
            "browse_request",
            "Select movies or TV and a query of at most 200 characters.",
        ));
    }
    Ok(())
}

const SEARCH_QUERY: &str = r#"
query ($search: String, $format: MediaFormat, $page: Int!, $perPage: Int!) {
  Page(page: $page, perPage: $perPage) {
    media(search: $search, type: ANIME, format: $format, sort: POPULARITY_DESC) {
      id format title { romaji english native } startDate { year } description
      coverImage { large } bannerImage averageScore
    }
    pageInfo { currentPage lastPage total }
  }
}
"#;

const DETAIL_QUERY: &str = r#"
query ($id: Int!) {
  Media(id: $id, type: ANIME) {
    id format title { romaji english native } startDate { year month day }
    description coverImage { large } bannerImage averageScore episodes duration
    genres countryOfOrigin status
    studios { nodes { name } }
    staff(perPage: 50) { edges { node { name { full native } } } }
    characters(perPage: 50) { edges { role node { name { full native } } } }
    nextAiringEpisode { episode airingAt }
  }
}
"#;

const SUMMARY: &str = "id format title { romaji english native } startDate { year month day } description coverImage { large } bannerImage averageScore";

impl AniList {
    pub(crate) async fn browse_anime(
        &self,
        variables: Value,
        language: &str,
    ) -> Result<Vec<Media>> {
        Ok(self.anime_page(variables, language).await?.items)
    }

    pub(crate) async fn anime_page(&self, variables: Value, language: &str) -> Result<MediaPage> {
        let page = variables["page"].as_u64().unwrap_or(1) as u32;
        let query = format!(
            "query ($page:Int!, $count:Int!, $search:String, $genre:String, $format:MediaFormat, $season:MediaSeason, $seasonYear:Int, $status:MediaStatus, $country:CountryCode, $sort:[MediaSort]) 
             {{ Page(page:$page, perPage:$count) {{ pageInfo {{ total lastPage hasNextPage }}
                media(type:ANIME, isAdult:false, search:$search, genre:$genre, format:$format, season:$season, seasonYear:$seasonYear, status:$status, countryOfOrigin:$country, sort:$sort) {{ {SUMMARY} }} }} }}"
        );
        let data = graphql(&self.client, &self.base, &query, variables).await?;
        let items = anime_rows(&data["Page"]["media"], language)?;
        let info = &data["Page"]["pageInfo"];
        // AniList reports approximate totals. Use hasNextPage when lastPage is missing.
        let total_pages = info["lastPage"]
            .as_u64()
            .and_then(|count| u32::try_from(count).ok())
            .unwrap_or_else(|| page + u32::from(info["hasNextPage"].as_bool() == Some(true)))
            .min(500);
        let total_results = info["total"]
            .as_u64()
            .and_then(|count| u32::try_from(count).ok())
            .unwrap_or(items.len() as u32);
        Ok(MediaPage {
            items,
            page,
            total_pages,
            total_results,
        })
    }

    pub(crate) async fn person_details(&self, id: u32) -> Result<PersonDetails> {
        if id == 0 {
            return Err(AppError::new(
                "validation",
                "Select a valid AniList person.",
            ));
        }
        let query = "query ($id:Int!) { Staff(id:$id) { id name { full native } description(asHtml:false) image { large medium } homeTown dateOfBirth { year month day } dateOfDeath { year month day } } }";
        let data = graphql(&self.client, &self.base, query, json!({"id": id})).await?;
        let value = &data["Staff"];
        let actual = number(value, "id")?;
        if actual != id {
            return Err(invalid("AniList returned a different person identity."));
        }
        let name = text(&value["name"], "full", 300)?;
        let original_name = text(&value["name"], "native", 300)?;
        if name.is_empty() && original_name.is_empty() {
            return Err(invalid("AniList returned an unnamed person."));
        }
        let date = |key: &str| -> Option<String> {
            let date = &value[key];
            Some(format!(
                "{:04}-{:02}-{:02}",
                date["year"].as_u64()?,
                date["month"].as_u64()?,
                date["day"].as_u64()?
            ))
        };
        Ok(PersonDetails {
            id,
            provider: MetadataProviderKind::AniList,
            name: if name.is_empty() {
                original_name.clone()
            } else {
                name
            },
            biography: value["description"]
                .as_str()
                .map(|value| value.chars().take(20_000).collect())
                .unwrap_or_default(),
            birthday: date("dateOfBirth").unwrap_or_default(),
            deathday: date("dateOfDeath").unwrap_or_default(),
            birthplace: text(value, "homeTown", 300)?,
            department: "Voice Acting".into(),
            profile: image(value, "image")?,
        })
    }

    pub(crate) async fn search_people(&self, query: &str, page: u32) -> Result<PersonPage> {
        crate::catalog::people::validate_search(query, page)?;
        let query = query.trim();
        if query.is_empty() {
            return Err(AppError::new(
                "browse_request",
                "Enter a person's name to search AniList.",
            ));
        }
        let query_text = "query ($search:String!, $page:Int!, $count:Int!) { Page(page:$page, perPage:$count) { pageInfo { lastPage total } staff(search:$search, sort:[SEARCH_MATCH, ID]) { id name { full native } image { large } } } }";
        let data = graphql(
            &self.client,
            &self.base,
            query_text,
            json!({"search": query, "page": page, "count": PAGE_SIZE}),
        )
        .await?;
        let page_value = &data["Page"];
        let rows = page_value["staff"]
            .as_array()
            .filter(|rows| rows.len() <= PAGE_SIZE as usize)
            .ok_or_else(|| invalid("AniList returned an invalid person list."))?;
        let total_results = page_value["pageInfo"]["total"]
            .as_u64()
            .and_then(|value| value.try_into().ok())
            .unwrap_or(rows.len() as u32);
        let total_pages = page_value["pageInfo"]["lastPage"]
            .as_u64()
            .and_then(|value| value.try_into().ok())
            .unwrap_or(page)
            .clamp(1, 500);
        let mut seen = std::collections::HashSet::new();
        let mut items = Vec::new();
        for row in rows {
            let id = number(row, "id")?;
            if !seen.insert(id) {
                continue;
            }
            let name = text(&row["name"], "full", 300)?;
            let original_name = text(&row["name"], "native", 300)?;
            if name.is_empty() && original_name.is_empty() {
                continue;
            }
            items.push(PersonSummary {
                id,
                provider: MetadataProviderKind::AniList,
                name: if name.is_empty() {
                    original_name.clone()
                } else {
                    name
                },
                original_name,
                department: "Voice Acting".into(),
                profile: image(row, "image")?,
                known_for: Vec::new(),
            });
        }
        Ok(PersonPage {
            items,
            page,
            total_pages,
            total_results,
        })
    }

    pub(crate) async fn anime_info(&self, id: u32, language: &str) -> Result<Media> {
        let data = graphql(&self.client, &self.base, DETAIL_QUERY, json!({"id": id})).await?;
        media(&data["Media"], None, language)
    }

    pub(crate) async fn related_anime(
        &self,
        id: u32,
        page: u32,
        count: u32,
        person: bool,
        language: &str,
    ) -> Result<Vec<Media>> {
        let fields = if person {
            "Staff(id:$id) { characterMedia(page:$page, perPage:$count, sort:[POPULARITY_DESC]) { nodes { id } } }"
        } else {
            "Media(id:$id, type:ANIME) { recommendations(page:$page, perPage:$count, sort:[RATING_DESC, ID]) { nodes { mediaRecommendation { id } } } }"
        };
        let query = format!("query ($id:Int!, $page:Int!, $count:Int!) {{ {fields} }}");
        let data = graphql(
            &self.client,
            &self.base,
            &query,
            json!({"id": id, "page": page, "count": count}),
        )
        .await?;
        let rows = if person {
            &data["Staff"]["characterMedia"]["nodes"]
        } else {
            &data["Media"]["recommendations"]["nodes"]
        }
        .as_array()
        .filter(|rows| rows.len() <= count as usize)
        .ok_or_else(|| invalid("AniList returned an invalid list of related titles."))?;
        let mut seen = std::collections::HashSet::new();
        let ids: Vec<_> = rows
            .iter()
            .filter_map(|row| {
                number(
                    if person {
                        row
                    } else {
                        &row["mediaRecommendation"]
                    },
                    "id",
                )
                .ok()
            })
            .filter(|id| seen.insert(*id))
            .collect();
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let query = format!("query ($ids:[Int!]!, $count:Int!) {{ Page(page:1, perPage:$count) {{ media(id_in:$ids, type:ANIME, isAdult:false) {{ {SUMMARY} }} }} }}");
        let data = graphql(
            &self.client,
            &self.base,
            &query,
            json!({"ids": ids, "count": ids.len()}),
        )
        .await?;
        let mut medias: std::collections::HashMap<_, _> =
            anime_rows(&data["Page"]["media"], language)?
                .into_iter()
                .map(|media| (media.id, media))
                .collect();
        Ok(ids
            .into_iter()
            .filter_map(|id| medias.remove(&id))
            .collect())
    }

    pub(crate) async fn anime_people(
        &self,
        id: u32,
        page: u32,
        count: u32,
        person: bool,
    ) -> Result<Value> {
        if person {
            let query = "query ($id:Int!) { Staff(id:$id) { id name { full native } image { large medium } description(asHtml:false) homeTown dateOfBirth {year month day} dateOfDeath {year month day} } }";
            let data = graphql(&self.client, &self.base, query, json!({"id": id})).await?;
            return person_value(&data["Staff"], None);
        }
        let query = "query ($id:Int!, $page:Int!, $count:Int!) { Media(id:$id, type:ANIME) { characters(page:$page, perPage:$count, sort:[ROLE, RELEVANCE]) { edges { node { name { full native } } voiceActors(language:JAPANESE, sort:[RELEVANCE]) { id name { full native } image { large medium } } } } } }";
        let data = graphql(
            &self.client,
            &self.base,
            query,
            json!({"id": id, "page": page, "count": count}),
        )
        .await?;
        let edges = data["Media"]["characters"]["edges"]
            .as_array()
            .ok_or_else(|| invalid("AniList returned invalid credits."))?;
        let credits = edges
            .iter()
            .take(count as usize)
            .flat_map(|edge| {
                let character = edge["node"]["name"]["full"].as_str();
                edge["voiceActors"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .take(10)
                    .map(move |actor| person_value(actor, character))
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(json!(credits))
    }
}

fn anime_rows(value: &Value, language: &str) -> Result<Vec<Media>> {
    let rows = value
        .as_array()
        .filter(|rows| rows.len() <= 50)
        .ok_or_else(|| invalid("AniList returned an invalid list."))?;
    let mut seen = std::collections::HashSet::new();
    let mut items = Vec::new();
    for row in rows {
        if row.is_null() || kind(row).is_err() {
            continue;
        }
        let item = media(row, None, language)?;
        if seen.insert(item.id) {
            items.push(item);
        }
    }
    Ok(items)
}

fn person_value(value: &Value, character: Option<&str>) -> Result<Value> {
    let id = number(value, "id")?;
    let full_name = text(&value["name"], "full", 300)?;
    let native_name = text(&value["name"], "native", 300)?;
    let name = if full_name.is_empty() {
        &native_name
    } else {
        &full_name
    };
    if name.is_empty() {
        return Err(invalid("AniList returned an unnamed person."));
    }
    let date = |key: &str| -> Option<String> {
        let date = &value[key];
        Some(format!(
            "{:04}-{:02}-{:02}",
            date["year"].as_u64()?,
            date["month"].as_u64()?,
            date["day"].as_u64()?
        ))
    };
    Ok(
        json!({"id": id, "source": "anilist", "media_source": "anilist", "media_id": id.to_string(),
        "name": name, "original_name": native_name, "character": character,
        "known_for_department": "Voice Acting", "profile_path": image(value, "image")?,
        "biography": value["description"].as_str().map(|text| text.chars().take(8000).collect::<String>()),
        "place_of_birth": text(value, "homeTown", 300)?, "birthday": date("dateOfBirth"), "deathday": date("dateOfDeath")}),
    )
}

#[async_trait]
impl MetadataProvider for AniList {
    async fn find_by_imdb(&self, _imdb: &str, _kind: &str, _language: &str) -> Result<Vec<Media>> {
        Err(AppError::new(
            "metadata_unsupported",
            "AniList does not provide IMDb identity lookup. Select TMDB for IMDb searches.",
        ))
    }

    async fn discover(&self, query: &str, kind: &str, language: &str) -> Result<Vec<Media>> {
        validate(query, kind)?;
        let format = if kind == "movie" { "MOVIE" } else { "TV" };
        let data = graphql(
            &self.client,
            &self.base,
            SEARCH_QUERY,
            json!({
                "search": (!query.trim().is_empty()).then(|| query.trim()),
                "format": format,
                "page": 1,
                "perPage": PAGE_SIZE
            }),
        )
        .await?;
        let rows = data["Page"]["media"]
            .as_array()
            .filter(|rows| rows.len() <= PAGE_SIZE as usize)
            .ok_or_else(|| invalid("AniList returned an invalid search list."))?;
        let mut seen = std::collections::HashSet::new();
        rows.iter()
            .map(|row| media(row, Some(kind), language))
            .filter_map(|item| match item {
                Ok(item) if seen.insert(item.id) => Some(Ok(item)),
                Ok(_) => None,
                Err(error) => Some(Err(error)),
            })
            .collect()
    }

    async fn details(&self, id: u32, kind: &str, language: &str) -> Result<Media> {
        if id == 0 || !["movie", "tv"].contains(&kind) {
            return Err(AppError::new(
                "validation",
                "Select a valid AniList subject and media kind.",
            ));
        }
        let data = graphql(&self.client, &self.base, DETAIL_QUERY, json!({"id": id})).await?;
        let value = data
            .get("Media")
            .filter(|value| !value.is_null())
            .ok_or_else(|| invalid("AniList did not return the selected media."))?;
        media(value, Some(kind), language)
    }

    async fn rich_details(&self, id: u32, kind: &str, language: &str) -> Result<MediaMetadata> {
        if id == 0 || !["movie", "tv"].contains(&kind) {
            return Err(AppError::new(
                "validation",
                "Select a valid AniList subject and media kind.",
            ));
        }
        let data = graphql(&self.client, &self.base, DETAIL_QUERY, json!({"id": id})).await?;
        let value = data
            .get("Media")
            .filter(|value| !value.is_null())
            .ok_or_else(|| invalid("AniList did not return the selected media."))?;
        let media = media(value, Some(kind), language)?;
        let runtime_minutes = value["duration"]
            .as_u64()
            .and_then(|value| u32::try_from(value).ok())
            .filter(|value| *value > 0);
        let mut cast = Vec::new();
        for (index, row) in value["characters"]["edges"]
            .as_array()
            .into_iter()
            .flatten()
            .take(50)
            .enumerate()
        {
            let name = row["node"]["name"]["full"]
                .as_str()
                .or_else(|| row["node"]["name"]["native"].as_str())
                .unwrap_or_default()
                .trim();
            if !name.is_empty() && !name.chars().any(char::is_control) {
                cast.push(CastMember {
                    id: None,
                    name: name.to_owned(),
                    role: text(row, "role", 200).unwrap_or_default(),
                    order: index as u32,
                    thumbnail: image(&row["node"], "image")?,
                });
            }
        }
        let country = value["countryOfOrigin"]
            .as_str()
            .filter(|value| {
                value.len() <= 3 && value.bytes().all(|byte| byte.is_ascii_alphabetic())
            })
            .map(str::to_owned)
            .into_iter()
            .collect();
        let metadata_id = media.id;
        Ok(MediaMetadata {
            english_title: None,
            media,
            collection: None,
            release_date: value["startDate"]["year"]
                .as_u64()
                .map(|year| {
                    format!(
                        "{year:04}-{:02}-{:02}",
                        value["startDate"]["month"].as_u64().unwrap_or(1),
                        value["startDate"]["day"].as_u64().unwrap_or(1)
                    )
                })
                .unwrap_or_default(),
            tagline: String::new(),
            runtime_minutes,
            genres: list_text(value, "genres", 30)?,
            studios: value["studios"]["nodes"]
                .as_array()
                .into_iter()
                .flatten()
                .take(30)
                .filter_map(|row| row["name"].as_str().map(str::to_owned))
                .collect(),
            countries: country,
            imdb_id: None,
            tvdb_id: None,
            douban_id: None,
            bangumi_id: None,
            anilist_id: Some(metadata_id),
            directors: names(&value["staff"]["edges"], 50).unwrap_or_default(),
            writers: Vec::new(),
            cast,
            status: status(value),
            seasons: Vec::new(),
            episode_count: value["episodes"]
                .as_u64()
                .and_then(|value| u32::try_from(value).ok()),
            next_episode: next_episode(value),
        })
    }

    async fn season(&self, _id: u32, _season: u32, _language: &str) -> Result<SeasonMetadata> {
        Err(AppError::new(
            "metadata_unsupported",
            "AniList episode groups are not available through this adapter. Select TMDB for season metadata.",
        ))
    }
}
