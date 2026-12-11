use super::{api_error, media::media_value, route_api_context, Transport};
use crate::{models::Media, AppError, Result};
use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode, Uri},
    response::{IntoResponse, Response},
    Json,
};
use chrono::Datelike;
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Deserialize)]
pub(super) struct Browse {
    page: Option<u32>,
    count: Option<u32>,
    search: Option<String>,
    genre: Option<String>,
    format: Option<String>,
    season: Option<String>,
    season_year: Option<u32>,
    status: Option<String>,
    country: Option<String>,
    sort: Option<String>,
}

fn media_items(items: Vec<Media>) -> Value {
    json!(items.into_iter().map(media_value).collect::<Vec<_>>())
}

fn respond(result: Result<Value>) -> Response {
    match result {
        Ok(value) => Json(value).into_response(),
        Err(error) => {
            let status = if error.code == "validation" {
                StatusCode::BAD_REQUEST
            } else {
                StatusCode::BAD_GATEWAY
            };
            api_error(status, &error.code, &error.message)
        }
    }
}

pub(super) async fn browse(
    State(state): State<Transport>,
    headers: HeaderMap,
    uri: Uri,
    Query(mut query): Query<Browse>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let result = async {
        match uri.path().rsplit('/').next() {
            Some("trending") => query.sort = Some("TRENDING_DESC".into()),
            Some("popular-this-season") => {
                let now = chrono::Local::now();
                query.season = Some(["WINTER", "SPRING", "SUMMER", "FALL"][(now.month0() / 3) as usize].into());
                query.season_year = Some(now.year() as u32);
                query.sort = Some("POPULARITY_DESC".into());
            }
            _ => {}
        }
        let page = query.page.unwrap_or(1);
        let count = query.count.unwrap_or(20);
        if !(1..=500).contains(&page) || !(1..=50).contains(&count)
            || [query.search.as_deref(), query.genre.as_deref(), query.format.as_deref(),
                query.season.as_deref(), query.status.as_deref(), query.country.as_deref(), query.sort.as_deref()]
                .into_iter().flatten().any(|value| value.len() > 200 || value.chars().any(char::is_control))
        {
            return Err(AppError::new("validation", "Choose a valid AniList page and filters."));
        }
        let upper = |value: Option<String>| value.filter(|value| !value.trim().is_empty()).map(|value| value.trim().to_ascii_uppercase());
        let sort = upper(query.sort).unwrap_or_else(|| "POPULARITY_DESC".into());
        let variables = json!({"page": page, "count": count, "search": query.search, "genre": query.genre,
            "format": upper(query.format), "season": upper(query.season), "seasonYear": query.season_year,
            "status": upper(query.status), "country": upper(query.country), "sort": [sort]});
        Ok(media_items(engine.anilist()?.browse_anime(variables, &engine.settings()?.language).await?))
    }.await;
    respond(result)
}

#[derive(Deserialize)]
pub(super) struct Page {
    page: Option<u32>,
    count: Option<u32>,
}

pub(super) async fn item(
    State(state): State<Transport>,
    headers: HeaderMap,
    uri: Uri,
    Path(id): Path<u32>,
    Query(query): Query<Page>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let result = async {
        let page = query.page.unwrap_or(1);
        let count = query.count.unwrap_or(20);
        if id == 0 || !(1..=500).contains(&page) || !(1..=50).contains(&count) {
            return Err(AppError::new(
                "validation",
                "Choose a valid AniList ID and page.",
            ));
        }
        let provider = engine.anilist()?;
        let language = engine.settings()?.language;
        let path = uri.path().trim_start_matches("/api/v1/anilist/");
        if path.starts_with("person/credits/") || path.starts_with("recommend/") {
            let person = path.starts_with("person/");
            return Ok(media_items(
                provider
                    .related_anime(id, page, count, person, &language)
                    .await?,
            ));
        }
        if path.starts_with("person/") || path.starts_with("credits/") {
            return provider
                .anime_people(id, page, count, path.starts_with("person/"))
                .await;
        }
        Ok(media_value(provider.anime_info(id, &language).await?))
    }
    .await;
    respond(result)
}
