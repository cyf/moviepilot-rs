//! Credential-free IMDb title search and details.
//!
//! Search uses the public suggestion document. Details use one GraphQL title
//! read for plot, genres, countries, runtime and a bounded credit list.
//! Numeric media IDs are the IMDb
//! `tt` number; values that do not fit in `u32` are rejected.

use super::MetadataProvider;
use crate::{
    metadata::bounded_bytes,
    models::*,
    providers::http::{checked, endpoint, get},
    search::valid_imdb_id,
    AppError, Result,
};
use async_trait::async_trait;
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use reqwest::Client;
use serde_json::{json, Value};

const MAX_RESPONSE: usize = 4 * 1024 * 1024;
const PAGE_SIZE: usize = 20;
const MAX_SUGGESTIONS: usize = 50;

pub struct Imdb {
    pub client: Client,
    pub suggestion: String,
    pub graphql: String,
}

struct TitleRecord {
    media: Media,
    runtime_minutes: Option<u32>,
    genres: Vec<String>,
    countries: Vec<String>,
    directors: Vec<String>,
    writers: Vec<String>,
    cast: Vec<CastMember>,
    seasons: Vec<SeasonSummary>,
}

fn invalid(message: &str) -> AppError {
    AppError::new("metadata_response", message)
}

fn request(message: &str) -> AppError {
    AppError::new("browse_request", message)
}

pub(crate) fn imdb_number(id: &str) -> Result<u32> {
    if !valid_imdb_id(id) {
        return Err(AppError::new(
            "validation",
            "Enter an IMDb ID: tt followed by 7–12 digits.",
        ));
    }
    let number = id[2..]
        .parse::<u64>()
        .ok()
        .and_then(|value| u32::try_from(value).ok())
        .filter(|value| *value > 0)
        .ok_or_else(|| {
            AppError::new(
                "validation",
                "This IMDb ID is outside the supported numeric range. Use TMDB for that title.",
            )
        })?;
    Ok(number)
}

fn canonical(id: u32) -> String {
    format!("tt{id:07}")
}

fn kind_for_qid(qid: &str) -> Option<&'static str> {
    match qid {
        "movie" | "tvMovie" => Some("movie"),
        "tvSeries" | "tvMiniSeries" | "tvShort" | "tvSpecial" => Some("tv"),
        _ => None,
    }
}

fn plain_text(value: &str, limit: usize, message: &str) -> Result<String> {
    let value = value.trim();
    if value.chars().count() > limit || value.chars().any(char::is_control) {
        return Err(invalid(message));
    }
    Ok(value.to_owned())
}

fn year_number(value: Option<&Value>) -> Result<String> {
    let Some(value) = value.filter(|value| !value.is_null()) else {
        return Ok(String::new());
    };
    let year = match value {
        Value::Number(number) => number.as_u64(),
        Value::String(text) => text.parse().ok(),
        _ => None,
    };
    let year = year
        .and_then(|value| u32::try_from(value).ok())
        .filter(|value| (1870..=2100).contains(value))
        .ok_or_else(|| invalid("IMDb returned an invalid release year."))?;
    Ok(year.to_string())
}

fn rating_number(value: Option<&Value>) -> Result<f64> {
    let Some(value) = value.filter(|value| !value.is_null()) else {
        return Ok(0.0);
    };
    let score = value
        .as_f64()
        .or_else(|| value.as_str().and_then(|text| text.parse().ok()));
    match score {
        Some(score) if (0.0..=10.0).contains(&score) => Ok(score),
        _ => Err(invalid("IMDb returned an invalid rating.")),
    }
}

fn image(raw: Option<&str>) -> Result<Option<String>> {
    let Some(raw) = raw.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    let parsed =
        url::Url::parse(raw).map_err(|_| invalid("IMDb returned an invalid image URL."))?;
    let host = parsed.host_str().unwrap_or_default();
    let allowed = matches!(
        host,
        "m.media-amazon.com" | "ia.media-imdb.com" | "images-na.ssl-images-amazon.com"
    );
    if parsed.scheme() != "https"
        || !allowed
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
        || !parsed.path().starts_with('/')
        || parsed.path().contains("..")
    {
        return Err(invalid("IMDb returned an unsafe image URL."));
    }
    Ok(Some(parsed.to_string()))
}

fn optional_bool(value: &Value, key: &str) -> Result<bool> {
    match value.get(key) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(value)) => Ok(*value),
        _ => Err(invalid("IMDb returned an invalid adult flag.")),
    }
}

fn string_list(values: &[Value], limit: usize, message: &str) -> Result<Vec<String>> {
    if values.len() > 40 {
        return Err(invalid(message));
    }
    let mut result = Vec::new();
    for value in values {
        let name = value.as_str().unwrap_or("").trim();
        if name.is_empty() {
            continue;
        }
        let name = plain_text(name, 300, message)?;
        if !result.iter().any(|item| item == &name) {
            result.push(name);
        }
        if result.len() == limit {
            break;
        }
    }
    Ok(result)
}

fn credit_names(title: &Value, field: &str, limit: usize) -> Result<Vec<String>> {
    let Some(edges) = title.get(field).and_then(|value| value.get("edges")) else {
        return Ok(Vec::new());
    };
    let edges = edges
        .as_array()
        .filter(|rows| rows.len() <= 20)
        .ok_or_else(|| invalid("IMDb returned invalid credits."))?;
    let mut names = Vec::new();
    for edge in edges {
        let Some(name) = edge
            .pointer("/node/name/nameText/text")
            .and_then(Value::as_str)
        else {
            continue;
        };
        let name = plain_text(name, 300, "IMDb returned an invalid credit name.")?;
        if name.is_empty() || names.iter().any(|item| item == &name) {
            continue;
        }
        names.push(name);
        if names.len() == limit {
            break;
        }
    }
    Ok(names)
}

fn cast_members(title: &Value) -> Result<Vec<CastMember>> {
    let Some(edges) = title.get("cast").and_then(|value| value.get("edges")) else {
        return Ok(Vec::new());
    };
    let edges = edges
        .as_array()
        .filter(|rows| rows.len() <= 20)
        .ok_or_else(|| invalid("IMDb returned an invalid cast list."))?;
    let mut cast = Vec::new();
    for edge in edges {
        let Some(name) = edge
            .pointer("/node/name/nameText/text")
            .and_then(Value::as_str)
        else {
            continue;
        };
        let name = plain_text(name, 300, "IMDb returned an invalid cast name.")?;
        if name.is_empty() {
            continue;
        }
        let role = match edge.pointer("/node/characters") {
            None | Some(Value::Null) => String::new(),
            Some(Value::Array(characters)) => characters
                .first()
                .and_then(|character| character.get("name"))
                .and_then(Value::as_str)
                .map(|role| plain_text(role, 300, "IMDb returned an invalid character name."))
                .transpose()?
                .unwrap_or_default(),
            _ => return Err(invalid("IMDb returned an invalid character list.")),
        };
        let order = u32::try_from(cast.len()).unwrap_or(0);
        cast.push(CastMember {
            id: None,
            name,
            role,
            order,
            thumbnail: None,
        });
        if cast.len() == 12 {
            break;
        }
    }
    Ok(cast)
}

fn media(id: u32, kind: &str, title: String, original: String, year: String) -> Media {
    Media {
        episode_group: None,
        episode_order_revision: None,
        provider: MetadataProviderKind::Imdb,
        imdb_id: Some(canonical(id)),
        facts: MediaFacts::default(),
        id,
        kind: kind.to_owned(),
        title,
        original_title: original,
        aliases: Vec::new(),
        original_language: None,
        year,
        overview: String::new(),
        poster: None,
        backdrop: None,
        rating: 0.0,
    }
}

fn parse_suggestion(value: &Value, kind: &str) -> Result<Option<Media>> {
    if !value.is_object() {
        return Err(invalid("IMDb returned an invalid suggestion."));
    }
    let Some(row_kind) = value
        .get("qid")
        .and_then(Value::as_str)
        .and_then(kind_for_qid)
    else {
        return Ok(None);
    };
    if row_kind != kind || optional_bool(value, "isAdult")? {
        return Ok(None);
    }
    let id = imdb_number(value.get("id").and_then(Value::as_str).unwrap_or_default())?;
    let title = plain_text(
        value.get("l").and_then(Value::as_str).unwrap_or_default(),
        500,
        "IMDb returned an invalid suggestion title.",
    )?;
    if title.is_empty() {
        return Err(invalid("IMDb returned a suggestion without a title."));
    }
    let mut item = media(id, kind, title.clone(), title, year_number(value.get("y"))?);
    item.poster = image(value.pointer("/i/imageUrl").and_then(Value::as_str))?;
    Ok(Some(item))
}

fn parse_search(value: &Value, kind: &str) -> Result<Vec<Media>> {
    let rows = value
        .get("d")
        .and_then(Value::as_array)
        .filter(|rows| rows.len() <= MAX_SUGGESTIONS)
        .ok_or_else(|| invalid("IMDb returned an invalid suggestion list."))?;
    let mut seen = std::collections::HashSet::new();
    let mut items = Vec::new();
    for row in rows {
        if let Some(item) = parse_suggestion(row, kind)? {
            if seen.insert(item.id) {
                items.push(item);
            }
        }
        if items.len() == PAGE_SIZE {
            break;
        }
    }
    Ok(items)
}

fn language_code(title: &Value) -> Result<Option<String>> {
    let Some(languages) = title.pointer("/spokenLanguages/spokenLanguages") else {
        return Ok(None);
    };
    let languages = languages
        .as_array()
        .filter(|rows| rows.len() <= 40)
        .ok_or_else(|| invalid("IMDb returned invalid spoken languages."))?;
    let Some(code) = languages
        .iter()
        .find_map(|language| language.get("id").and_then(Value::as_str))
    else {
        return Ok(None);
    };
    let code = code.trim();
    if code.is_empty() {
        return Ok(None);
    }
    if !(2..=16).contains(&code.len())
        || !code
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '-')
    {
        return Err(invalid("IMDb returned an invalid language code."));
    }
    Ok(Some(code.to_ascii_lowercase()))
}

fn runtime_minutes(title: &Value) -> Result<Option<u32>> {
    let Some(seconds) = title.pointer("/runtime/seconds") else {
        return Ok(None);
    };
    if seconds.is_null() {
        return Ok(None);
    }
    let seconds = seconds
        .as_u64()
        .ok_or_else(|| invalid("IMDb returned an invalid runtime."))?;
    if seconds == 0 {
        return Ok(None);
    }
    let minutes = u32::try_from((seconds + 30) / 60)
        .ok()
        .filter(|minutes| (1..=10_080).contains(minutes))
        .ok_or_else(|| invalid("IMDb returned an invalid runtime."))?;
    Ok(Some(minutes))
}

fn nested_texts(title: &Value, pointer: &str, message: &str, limit: usize) -> Result<Vec<String>> {
    let Some(values) = title.pointer(pointer) else {
        return Ok(Vec::new());
    };
    let values = values.as_array().ok_or_else(|| invalid(message))?;
    let names = values
        .iter()
        .filter_map(|value| {
            value
                .pointer("/genre/text")
                .or_else(|| value.get("text"))
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .map(Value::String)
        .collect::<Vec<_>>();
    string_list(&names, limit, message)
}

fn parse_title(value: &Value) -> Result<TitleRecord> {
    if value
        .get("errors")
        .and_then(Value::as_array)
        .is_some_and(|errors| !errors.is_empty())
    {
        return Err(invalid("IMDb rejected the title query."));
    }
    let titles = value
        .pointer("/data/titles")
        .and_then(Value::as_array)
        .filter(|titles| titles.len() == 1)
        .ok_or_else(|| invalid("IMDb returned an unexpected title list."))?;
    let title = titles
        .first()
        .filter(|title| title.is_object())
        .ok_or_else(|| invalid("IMDb returned an invalid title."))?;
    if optional_bool(title, "isAdult")? {
        return Err(invalid(
            "IMDb marked this title as adult content, so it is not shown.",
        ));
    }
    let kind = title
        .pointer("/titleType/id")
        .and_then(Value::as_str)
        .and_then(kind_for_qid)
        .ok_or_else(|| invalid("IMDb did not identify this title as a movie or TV series."))?;
    let id = imdb_number(title.get("id").and_then(Value::as_str).unwrap_or_default())?;
    let expected_id = canonical(id);
    if title.get("id").and_then(Value::as_str) != Some(expected_id.as_str()) {
        return Err(invalid(
            "IMDb returned a title ID that does not match the request.",
        ));
    }
    let name = plain_text(
        title
            .pointer("/titleText/text")
            .and_then(Value::as_str)
            .unwrap_or_default(),
        500,
        "IMDb returned an invalid title.",
    )?;
    if name.is_empty() {
        return Err(invalid("IMDb returned a title without a name."));
    }
    let original = plain_text(
        title
            .pointer("/originalTitleText/text")
            .and_then(Value::as_str)
            .unwrap_or_default(),
        500,
        "IMDb returned an invalid original title.",
    )?;
    let mut item = media(
        id,
        kind,
        name,
        original,
        year_number(title.pointer("/releaseYear/year"))?,
    );
    item.original_language = language_code(title)?;
    item.overview = plain_text(
        title
            .pointer("/plot/plotText/plainText")
            .and_then(Value::as_str)
            .unwrap_or_default(),
        20_000,
        "IMDb returned an invalid plot.",
    )?;
    item.poster = image(title.pointer("/primaryImage/url").and_then(Value::as_str))?;
    item.rating = rating_number(title.pointer("/ratingsSummary/aggregateRating"))?;
    let genres = nested_texts(
        title,
        "/titleGenres/genres",
        "IMDb returned invalid genres.",
        20,
    )?;
    let countries = title
        .pointer("/countriesOfOrigin/countries")
        .map(|countries| {
            countries
                .as_array()
                .ok_or_else(|| invalid("IMDb returned invalid countries."))
                .and_then(|countries| {
                    let names = countries
                        .iter()
                        .filter_map(|country| country.get("text").and_then(Value::as_str))
                        .map(|name| Value::String(name.to_owned()))
                        .collect::<Vec<_>>();
                    string_list(&names, 20, "IMDb returned invalid countries.")
                })
        })
        .transpose()?
        .unwrap_or_default();
    let mut seasons: Vec<_> = title
        .pointer("/episodes/seasons")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|value| episode_number(&value["number"]))
        .filter(|season| *season <= 999)
        .map(|season| SeasonSummary {
            id: season,
            season,
            title: String::new(),
            overview: String::new(),
            episode_count: 0,
            air_date: String::new(),
            poster: None,
        })
        .collect();
    seasons.sort_by_key(|season| season.season);
    seasons.dedup_by_key(|season| season.season);
    Ok(TitleRecord {
        media: item,
        runtime_minutes: runtime_minutes(title)?,
        genres,
        countries,
        directors: credit_names(title, "directors", 5)?,
        writers: credit_names(title, "writers", 5)?,
        cast: cast_members(title)?,
        seasons,
    })
}

fn validate_query(query: &str, kind: &str) -> Result<()> {
    if !["movie", "tv"].contains(&kind)
        || query.trim().is_empty()
        || query.chars().count() > 200
        || query.chars().any(char::is_control)
    {
        return Err(request(
            "IMDb searches need a movie or TV kind and a query of 1–200 characters.",
        ));
    }
    Ok(())
}

async fn suggestion(client: &Client, base: &str, query: &str) -> Result<Value> {
    let path = format!(
        "{}.json",
        utf8_percent_encode(query.trim(), NON_ALPHANUMERIC)
    );
    let response = get(client, &endpoint(base, &path)?, &[], &[]).await?;
    serde_json::from_slice(&bounded_bytes(response, MAX_RESPONSE).await?).map_err(Into::into)
}

async fn graphql_title(client: &Client, base: &str, id: u32) -> Result<TitleRecord> {
    let value = graphql(
        client,
        base,
        TITLE_QUERY,
        json!({"titles": [canonical(id)]}),
    )
    .await?;
    let title = parse_title(&value)?;
    if title.media.id != id {
        return Err(invalid(
            "IMDb returned a title ID that does not match the request.",
        ));
    }
    Ok(title)
}

async fn graphql(client: &Client, base: &str, query: &str, variables: Value) -> Result<Value> {
    let url = endpoint(base, "")?;
    let response = client
        .post(url)
        .header("accept", "application/json")
        .header("x-imdb-client-name", "imdb-web-next-localized")
        .json(&json!({
            "query": query,
            "variables": variables
        }))
        .send()
        .await?;
    let response = checked(response).await?;
    Ok(serde_json::from_slice(
        &bounded_bytes(response, MAX_RESPONSE).await?,
    )?)
}

const TITLE_QUERY: &str = r#"
query TitleDetails($titles: [ID!]!) {
  titles(ids: $titles) {
    id
    episodes { seasons { number } }
    titleText { text }
    originalTitleText { text }
    titleType { id }
    releaseYear { year }
    primaryImage { url }
    ratingsSummary { aggregateRating }
    plot { plotText { plainText } }
    runtime { seconds }
    titleGenres { genres { genre { text } } }
    countriesOfOrigin { countries { text } }
    spokenLanguages { spokenLanguages { id text } }
    isAdult
    directors: credits(first: 5, filter: {categories: ["director"]}) {
      edges { node { name { nameText { text } } } }
    }
    writers: credits(first: 5, filter: {categories: ["writer"]}) {
      edges { node { name { nameText { text } } } }
    }
    cast: credits(first: 12, filter: {categories: ["actor", "actress"]}) {
      edges { node { name { nameText { text } } characters { name } } }
    }
  }
}
"#;

#[async_trait]
impl MetadataProvider for Imdb {
    async fn find_by_imdb(&self, imdb: &str, kind: &str, _language: &str) -> Result<Vec<Media>> {
        if !["movie", "tv"].contains(&kind) {
            return Err(AppError::new(
                "validation",
                "Select a movie or TV kind for an IMDb lookup.",
            ));
        }
        let id = imdb_number(imdb)?;
        let record = graphql_title(&self.client, &self.graphql, id).await?;
        if record.media.kind == kind && record.media.id == id {
            Ok(vec![record.media])
        } else {
            Ok(Vec::new())
        }
    }

    async fn discover(&self, query: &str, kind: &str, language: &str) -> Result<Vec<Media>> {
        validate_query(query, kind)?;
        if let Some(id) = crate::search::imdb_title_id(query) {
            return self.find_by_imdb(&id, kind, language).await;
        }
        let value = suggestion(&self.client, &self.suggestion, query).await?;
        parse_search(&value, kind)
    }

    async fn details(&self, id: u32, kind: &str, _language: &str) -> Result<Media> {
        Ok(self.load(id, kind).await?.media)
    }

    async fn rich_details(&self, id: u32, kind: &str, _language: &str) -> Result<MediaMetadata> {
        let record = self.load(id, kind).await?;
        Ok(MediaMetadata {
            english_title: None,
            release_date: record.media.year.clone(),
            tagline: String::new(),
            runtime_minutes: record.runtime_minutes,
            genres: record.genres,
            studios: Vec::new(),
            countries: record.countries,
            imdb_id: record.media.imdb_id.clone(),
            tvdb_id: None,
            douban_id: None,
            bangumi_id: None,
            anilist_id: None,
            directors: record.directors,
            writers: record.writers,
            cast: record.cast,
            status: ProductionState::Unknown,
            seasons: record.seasons,
            episode_count: None,
            next_episode: None,
            media: record.media,
            collection: None,
        })
    }

    async fn season(&self, id: u32, season: u32, _language: &str) -> Result<SeasonMetadata> {
        if id == 0 || season > 999 {
            return Err(request("Select an IMDb title and a season number."));
        }
        self.load_season(id, season).await
    }
}

const EPISODES_QUERY: &str = r#"
query TitleEpisodes($titles: [ID!]!, $first: Int!, $after: ID) {
  titles(ids: $titles) {
    id
    episodes {
      episodes(first: $first, after: $after) {
        edges { node {
          id
          titleText { text }
          primaryImage { url }
          series { episodeNumber { episodeNumber seasonNumber } }
          runtime { seconds }
          plot { plotText { plainText } }
          ratingsSummary { aggregateRating }
          releaseDate { day month year }
        } }
        pageInfo { hasNextPage endCursor }
      }
    }
  }
}
"#;

fn episode_number(value: &Value) -> Option<u32> {
    value
        .as_u64()
        .and_then(|value| u32::try_from(value).ok())
        .or_else(|| value.as_str()?.parse().ok())
}

impl Imdb {
    async fn load_season(&self, id: u32, season: u32) -> Result<SeasonMetadata> {
        let title_id = canonical(id);
        let mut cursor: Option<String> = None;
        let mut seen = std::collections::HashSet::new();
        let mut episodes = std::collections::BTreeMap::new();
        for _ in 0..50 {
            let data = graphql(
                &self.client,
                &self.graphql,
                EPISODES_QUERY,
                json!({"titles": [&title_id], "first": 100, "after": cursor}),
            )
            .await?;
            let title = &data["data"]["titles"][0];
            if title["id"].as_str() != Some(title_id.as_str()) {
                return Err(invalid("IMDb returned episodes for a different title."));
            }
            let connection = &title["episodes"]["episodes"];
            let rows = connection["edges"]
                .as_array()
                .filter(|rows| rows.len() <= 100)
                .ok_or_else(|| invalid("IMDb returned invalid episode results."))?;
            for row in rows {
                let node = &row["node"];
                let numbers = &node["series"]["episodeNumber"];
                if episode_number(&numbers["seasonNumber"]) != Some(season) {
                    continue;
                }
                let Some(episode) = episode_number(&numbers["episodeNumber"]) else {
                    continue;
                };
                let Some(episode_id) = node["id"]
                    .as_str()
                    .and_then(|value| imdb_number(value).ok())
                else {
                    continue;
                };
                let date = &node["releaseDate"];
                let air_date = episode_number(&date["year"])
                    .zip(episode_number(&date["month"]))
                    .zip(episode_number(&date["day"]))
                    .and_then(|((year, month), day)| {
                        chrono::NaiveDate::from_ymd_opt(year as i32, month, day)
                    })
                    .map(|value| value.to_string())
                    .unwrap_or_default();
                episodes.entry(episode).or_insert(EpisodeMetadata {
                    id: episode_id,
                    season,
                    episode,
                    title: plain_text(
                        node["titleText"]["text"].as_str().unwrap_or_default(),
                        500,
                        "Invalid IMDb episode title.",
                    )?,
                    overview: plain_text(
                        node["plot"]["plotText"]["plainText"]
                            .as_str()
                            .unwrap_or_default(),
                        20_000,
                        "Invalid IMDb episode plot.",
                    )?,
                    air_date,
                    runtime_minutes: runtime_minutes(node)?,
                    rating: rating_number(node.pointer("/ratingsSummary/aggregateRating"))?,
                    still: image(node["primaryImage"]["url"].as_str())?,
                    directors: vec![],
                    writers: vec![],
                    cast: vec![],
                });
            }
            if connection["pageInfo"]["hasNextPage"] == false {
                let episodes: Vec<_> = episodes.into_values().collect();
                let air_date = episodes
                    .iter()
                    .find(|episode| !episode.air_date.is_empty())
                    .map(|episode| episode.air_date.clone())
                    .unwrap_or_default();
                return Ok(SeasonMetadata {
                    id,
                    season,
                    title: String::new(),
                    overview: String::new(),
                    air_date,
                    poster: None,
                    episodes,
                });
            }
            cursor = connection["pageInfo"]["endCursor"]
                .as_str()
                .filter(|value| {
                    !value.is_empty() && value.len() <= 1024 && seen.insert((*value).to_owned())
                })
                .map(str::to_owned);
            if cursor.is_none() {
                return Err(invalid("IMDb returned an invalid episode cursor."));
            }
        }
        Err(invalid(
            "IMDb episode results exceed the supported page limit.",
        ))
    }
}

fn parse_title_kind(record: &TitleRecord, kind: &str) -> Result<()> {
    if record.media.kind == kind {
        Ok(())
    } else {
        Err(invalid(
            "IMDb title type does not match the requested movie or TV kind.",
        ))
    }
}

impl Imdb {
    async fn load(&self, id: u32, kind: &str) -> Result<TitleRecord> {
        if id == 0 || !["movie", "tv"].contains(&kind) {
            return Err(AppError::new(
                "validation",
                "Select a valid IMDb title and media kind.",
            ));
        }
        let record = graphql_title(&self.client, &self.graphql, id).await?;
        parse_title_kind(&record, kind)?;
        Ok(record)
    }
}
