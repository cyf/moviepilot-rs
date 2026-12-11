use super::{route_api_context, Transport};
use crate::{
    models::Subscription,
    subscriptions::community::{CommunitySubscriptionFilters, CommunitySubscriptionTemplate},
    AppError, Engine, Result,
};
use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

#[derive(Deserialize)]
pub(super) struct SharesQuery {
    name: Option<String>,
    page: Option<u32>,
    count: Option<u32>,
    genre_id: Option<u32>,
    min_rating: Option<f64>,
    max_rating: Option<f64>,
    sort_type: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct PopularQuery {
    stype: String,
    page: Option<u32>,
    count: Option<u32>,
    min_sub: Option<u32>,
    genre_id: Option<u32>,
    min_rating: Option<f64>,
    max_rating: Option<f64>,
    sort_type: Option<String>,
}

pub(super) async fn popular(
    State(state): State<Transport>,
    headers: HeaderMap,
    Query(query): Query<PopularQuery>,
) -> Response {
    let engine = match context(&state, &headers) {
        Ok(engine) => engine,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let stype = match query.stype.as_str() {
        "movie" | "电影" => "电影",
        "tv" | "电视剧" => "电视剧",
        "music" | "音乐" => "音乐",
        _ => return StatusCode::BAD_REQUEST.into_response(),
    };
    let page = query.page.unwrap_or(1);
    let count = query.count.unwrap_or(30);
    let filters = CommunitySubscriptionFilters {
        genre_id: query.genre_id,
        min_rating: query.min_rating,
        max_rating: query.max_rating,
        sort_type: query.sort_type,
    };
    if !(1..=500).contains(&page) || !(1..=100).contains(&count) {
        return StatusCode::BAD_REQUEST.into_response();
    }
    if let Err(error) = filters.validate() {
        return super::api_error(StatusCode::BAD_REQUEST, &error.code, &error.message);
    }
    let result = async {
        let response = engine
            .http
            .get("https://movie-pilot.org/subscribe/statistic")
            .header("User-Agent", "MoviePilot Desktop")
            .timeout(std::time::Duration::from_secs(15))
            .query(&[
                ("stype", stype),
                ("page", &page.to_string()),
                ("count", &count.to_string()),
            ])
            .query(&filters)
            .send()
            .await?;
        let body = crate::metadata::bounded_bytes(
            crate::providers::checked(response).await?,
            2 * 1024 * 1024,
        )
        .await?;
        let rows: Vec<Value> = serde_json::from_slice(&body)?;
        Ok::<_, AppError>(
            rows.iter()
                .take(count as usize)
                .filter_map(|row| popular_item(row, query.min_sub.unwrap_or_default()))
                .collect::<Vec<_>>(),
        )
    }
    .await;
    match result {
        Ok(rows) => Json(rows).into_response(),
        Err(error) => super::api_error(StatusCode::BAD_GATEWAY, &error.code, &error.message),
    }
}

fn popular_item(row: &Value, minimum: u32) -> Option<Value> {
    let number = |value: &Value| {
        value
            .as_f64()
            .or_else(|| value.as_str()?.trim().parse().ok())
            .filter(|number| number.is_finite())
    };
    let count = number(&row["count"]).unwrap_or_default() as u32;
    if count < minimum {
        return None;
    }
    let kind = match row["type"].as_str()? {
        "movie" | "电影" => "电影",
        "tv" | "电视剧" => "电视剧",
        "music" | "音乐" => "音乐",
        _ => return None,
    };
    let season = number(&row["season"])
        .filter(|season| (0.0..=999.0).contains(season))
        .map(|season| season as u32);
    let name = row["name"].as_str().unwrap_or_default();
    let title = match season {
        None | Some(1) => name.to_owned(),
        Some(0) => format!("{name} 第零季"),
        Some(season) => format!(
            "{name} 第{}季",
            crate::recognize::words::chinese_format(season)
        ),
    };
    let source = row["media_source"]
        .as_str()
        .and_then(|source| match source {
            "musicbrainz" => Some("musicbrainz"),
            "theaudiodb" => Some("theaudiodb"),
            "doubanmusic" | "douban_music" => Some("doubanmusic"),
            _ => super::parse_media_provider(source).map(super::media_provider_name),
        });
    let id = row["media_id"]
        .as_str()
        .map(str::to_owned)
        .or_else(|| row["media_id"].as_u64().map(|id| id.to_string()));
    Some(json!({
        "media_source": source, "media_id": id, "type": kind,
        "title": title, "year": number(&row["year"]).map(|year| (year as i64).to_string()), "season": season,
        "overview": row["description"], "vote_average": number(&row["vote"]).unwrap_or_default(),
        "poster_path": row["poster"], "backdrop_path": row["backdrop"], "popularity": count,
    }))
}

#[derive(Deserialize)]
pub(super) struct Publish {
    subscribe_id: String,
    share_title: String,
    #[serde(default)]
    share_comment: String,
    share_user: String,
}

#[derive(Deserialize)]
pub(super) struct Fork {
    id: Option<u32>,
    media_source: Option<String>,
    media_id: Option<String>,
    tmdb_id: Option<u32>,
    #[serde(rename = "type")]
    kind: String,
    season: Option<u32>,
    total_episode: Option<u32>,
    keyword: Option<String>,
    include: Option<String>,
    exclude: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct AuthorQuery {
    share_uid: Option<String>,
}

fn context(
    state: &Transport,
    headers: &HeaderMap,
) -> std::result::Result<Arc<Engine>, Box<Response>> {
    route_api_context(state, headers).map(|(engine, _)| engine)
}

fn reply(result: Result<Value>) -> Response {
    match result {
        Ok(data) => Json(json!({"success": true, "data": data})).into_response(),
        Err(error) => {
            Json(json!({"success": false, "message": error.message, "data": null})).into_response()
        }
    }
}

#[derive(Deserialize, serde::Serialize)]
struct ShareStatistics {
    share_user: Option<String>,
    share_count: Option<u32>,
    total_reuse_count: Option<u32>,
}

pub(super) async fn statistics(State(state): State<Transport>, headers: HeaderMap) -> Response {
    let engine = match context(&state, &headers) {
        Ok(engine) => engine,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let result = async {
        let response = engine
            .http
            .get("https://movie-pilot.org/subscribe/share/statistics")
            .timeout(std::time::Duration::from_secs(10))
            .send()
            .await?;
        let bytes =
            crate::metadata::bounded_bytes(crate::providers::checked(response).await?, 1024 * 1024)
                .await?;
        Ok::<_, AppError>(serde_json::from_slice::<Vec<ShareStatistics>>(&bytes)?)
    }
    .await;
    match result {
        Ok(data) => Json(data).into_response(),
        Err(error) => reply(Err(error)),
    }
}

pub(super) async fn shares(
    State(state): State<Transport>,
    headers: HeaderMap,
    Query(query): Query<SharesQuery>,
) -> Response {
    let engine = match context(&state, &headers) {
        Ok(engine) => engine,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let filters = CommunitySubscriptionFilters {
        genre_id: query.genre_id,
        min_rating: query.min_rating,
        max_rating: query.max_rating,
        sort_type: query.sort_type,
    };
    match engine.community_subscriptions_page(query.name.as_deref().unwrap_or_default(), query.page.unwrap_or(1), query.count.unwrap_or(30), filters).await {
        Ok(shares) => Json(shares.into_iter().map(|share| {
            let mut row = json!({"id": share.id, "share_title": share.title, "name": share.name, "share_comment": share.comment,
                "share_user": share.author, "share_uid": share.author_id, "count": share.uses, "owned": share.owned});
            if let Some(template) = share.template {
                row["type"] = json!(super::history_kind_name(&template.kind));
                row["media_source"] = json!("themoviedb");
                row["media_id"] = json!(template.tmdb_id.to_string());
                row["tmdb_id"] = json!(template.tmdb_id);
                row["season"] = json!(template.season);
                row["total_episode"] = json!(template.total_episodes);
                row["keyword"] = json!(template.query);
                row["include"] = json!(template.required);
                row["exclude"] = json!(template.excluded);
            }
            row
        }).collect::<Vec<_>>()).into_response(),
        Err(error) => reply(Err(error)),
    }
}

pub(super) async fn publish(
    State(state): State<Transport>,
    headers: HeaderMap,
    Json(input): Json<Publish>,
) -> Response {
    let engine = match context(&state, &headers) {
        Ok(engine) => engine,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let result = async {
        let sub = engine
            .db
            .get::<Subscription>("subscriptions", &input.subscribe_id)?
            .ok_or_else(|| AppError::new("not_found", "The subscription no longer exists."))?;
        engine
            .publish_community_subscription(
                &sub.id,
                &sub.revision,
                &input.share_title,
                &input.share_comment,
                &input.share_user,
            )
            .await?;
        Ok(Value::Null)
    }
    .await;
    reply(result)
}

pub(super) async fn withdraw(
    State(state): State<Transport>,
    Path(id): Path<u32>,
    headers: HeaderMap,
) -> Response {
    let engine = match context(&state, &headers) {
        Ok(engine) => engine,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    reply(
        engine
            .withdraw_community_subscription(id)
            .await
            .map(|()| Value::Null),
    )
}

pub(super) async fn fork(
    State(state): State<Transport>,
    headers: HeaderMap,
    Json(input): Json<Fork>,
) -> Response {
    let engine = match context(&state, &headers) {
        Ok(engine) => engine,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let result = async {
        let invalid = || {
            AppError::new(
                "validation",
                "Choose a shared TMDB movie or television subscription.",
            )
        };
        let kind = match input.kind.as_str() {
            "movie" | "电影" => "movie",
            "tv" | "电视剧" => "tv",
            _ => return Err(invalid()),
        };
        if input
            .media_source
            .as_deref()
            .is_some_and(|source| !matches!(source, "tmdb" | "themoviedb"))
        {
            return Err(invalid());
        }
        let tmdb_id = input
            .tmdb_id
            .or_else(|| input.media_id.as_deref()?.parse().ok())
            .filter(|id| *id > 0)
            .ok_or_else(invalid)?;
        let sub = engine
            .community_subscription_draft(CommunitySubscriptionTemplate {
                tmdb_id,
                kind: kind.into(),
                season: input.season,
                total_episodes: input.total_episode,
                query: input.keyword.unwrap_or_default(),
                required: input.include.unwrap_or_default(),
                excluded: input.exclude.unwrap_or_default(),
            })
            .await?;
        let id = sub.media.subscription_key(sub.season);
        if let Some(share_id) = input.id {
            engine.save_community_subscription(share_id, sub).await?;
        } else {
            engine.save_subscription(sub)?;
        }
        Ok(json!({"id": id}))
    }
    .await;
    reply(result)
}

pub(super) async fn followed(State(state): State<Transport>, headers: HeaderMap) -> Response {
    let engine = match context(&state, &headers) {
        Ok(engine) => engine,
        Err(response) => return *response,
    };
    match engine.followed_community_authors() {
        Ok(authors) => Json(authors).into_response(),
        Err(error) => reply(Err(error)),
    }
}

pub(super) async fn follow(
    State(state): State<Transport>,
    headers: HeaderMap,
    Query(query): Query<AuthorQuery>,
) -> Response {
    change_follow(state, headers, query, true)
}

pub(super) async fn unfollow(
    State(state): State<Transport>,
    headers: HeaderMap,
    Query(query): Query<AuthorQuery>,
) -> Response {
    change_follow(state, headers, query, false)
}

fn change_follow(
    state: Transport,
    headers: HeaderMap,
    query: AuthorQuery,
    following: bool,
) -> Response {
    let engine = match context(&state, &headers) {
        Ok(engine) => engine,
        Err(response) => return *response,
    };
    let result = query
        .share_uid
        .filter(|uid| !uid.is_empty())
        .map_or(Ok(()), |uid| {
            engine.follow_community_author(&uid, following)
        });
    reply(result.map(|()| Value::Null))
}
