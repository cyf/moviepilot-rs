use super::{
    api_error, downloader_id, format_history_date, parse_media_id, parse_media_provider,
    route_api_context, subscription_response, NotificationPage, Transport,
};
use crate::{
    db::run_blocking,
    models::{EpisodePolicy, Subscription, SubscriptionHistoryRequest, TextMatchMode},
    recognize::{normalized_title, recognize},
    subscriptions::files::SubscriptionEpisodeFiles,
    AppError, Engine, Result,
};
use axum::{
    body::{to_bytes, Body},
    extract::{Path, Query, Request, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::BTreeMap, time::Duration};

pub(super) async fn files(
    State(state): State<Transport>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let sub = match engine.db.get::<Subscription>("subscriptions", &id) {
        Ok(Some(sub)) => sub,
        Ok(None) => return Json(json!({"subscribe": null, "episodes": {}})).into_response(),
        Err(error) => return failure(error),
    };
    match engine.subscription_files(&sub).await {
        Ok(data) => {
            let mut episodes = BTreeMap::<u32, SubscriptionEpisodeFiles>::new();
            for group in data.episodes {
                use std::collections::btree_map::Entry;
                match episodes.entry(group.episode) {
                    Entry::Vacant(entry) => {
                        entry.insert(group.files);
                    }
                    Entry::Occupied(mut entry) => {
                        entry.get_mut().download.extend(group.files.download);
                        entry.get_mut().library.extend(group.files.library);
                    }
                }
            }
            Json(json!({"subscribe": subscription_response(sub), "episodes": episodes}))
                .into_response()
        }
        Err(error) => failure(error),
    }
}

#[derive(Deserialize)]
struct SubscriptionPatch {
    id: String,
    media_source: Option<String>,
    media_id: Option<String>,
    season: Option<u32>,
    keyword: Option<String>,
    include: Option<String>,
    exclude: Option<String>,
    save_path: Option<String>,
    downloader: Option<String>,
    search_interval: Option<u32>,
    start_episode: Option<u32>,
    total_episode: Option<u32>,
    best_version: Option<u8>,
    best_version_full: Option<u8>,
    search_imdbid: Option<u8>,
}

pub(super) async fn update(State(state): State<Transport>, request: Request<Body>) -> Response {
    let (engine, _) = match route_api_context(&state, request.headers()) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let bytes = match tokio::time::timeout(
        Duration::from_secs(5),
        to_bytes(request.into_body(), 32 * 1024),
    )
    .await
    {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(_)) => return StatusCode::PAYLOAD_TOO_LARGE.into_response(),
        Err(_) => return StatusCode::REQUEST_TIMEOUT.into_response(),
    };
    let Ok(fields) = serde_json::from_slice::<Value>(&bytes) else {
        return StatusCode::UNPROCESSABLE_ENTITY.into_response();
    };
    let Ok(patch) = serde_json::from_value::<SubscriptionPatch>(fields.clone()) else {
        return StatusCode::UNPROCESSABLE_ENTITY.into_response();
    };
    match run_blocking(move || apply_patch(&engine, patch, fields)).await {
        Ok(()) => Json(json!({"success": true, "message": null, "data": null})).into_response(),
        Err(error) if error.code == "subscription_changed" => failure(error),
        Err(error) => {
            Json(json!({"success": false, "message": error.message, "data": null})).into_response()
        }
    }
}

fn apply_patch(engine: &Engine, patch: SubscriptionPatch, fields: Value) -> Result<()> {
    let mut sub = engine
        .db
        .get::<Subscription>("subscriptions", &patch.id)?
        .ok_or_else(|| AppError::new("not_found", "Subscription not found."))?;
    let revision = sub.revision.clone();
    let has = |field: &str| fields.get(field).is_some();
    if has("media_source") || has("media_id") {
        let identity = patch
            .media_source
            .as_deref()
            .and_then(parse_media_provider)
            .zip(patch.media_id.as_deref())
            .and_then(|(provider, id)| Some((provider, parse_media_id(provider, id)?)));
        if identity != Some((sub.media.provider, sub.media.id)) {
            return Err(AppError::new(
                "subscription_identity",
                "Create a subscription for the new media identity.",
            ));
        }
    }
    if (has("season") && patch.season != sub.season)
        || fields["episode_group"].as_str().is_some_and(|group| {
            !group.is_empty() && Some(group) != sub.media.episode_group.as_deref()
        })
    {
        return Err(AppError::new(
            "subscription_identity",
            "Create a subscription for the new season or episode order.",
        ));
    }
    if has("keyword") {
        sub.query = patch
            .keyword
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| sub.media.title.clone());
    }
    if has("include") {
        sub.required = patch.include.unwrap_or_default();
        sub.text_match_mode = TextMatchMode::Regex;
    }
    if has("exclude") {
        sub.excluded = patch.exclude.unwrap_or_default();
        sub.text_match_mode = TextMatchMode::Regex;
    }
    if has("save_path") {
        sub.download_directory = patch.save_path.filter(|value| !value.is_empty());
    }
    if has("downloader") {
        sub.downloader_id = downloader_id(engine, patch.downloader.as_deref())?;
    }
    if has("search_interval") {
        sub.interval_minutes = patch
            .search_interval
            .filter(|hours| *hours > 0)
            .map(|hours| hours.saturating_mul(60));
    }
    if let Some(enabled) = patch.search_imdbid {
        sub.search_imdb = enabled == 1;
    }
    if let Some(enabled) = patch.best_version {
        sub.quality.allow_upgrades = enabled == 1;
        if !sub.quality.allow_upgrades {
            sub.quality.full_season_upgrades = false;
        }
    }
    if let Some(enabled) = patch.best_version_full {
        sub.quality.full_season_upgrades = enabled == 1;
    }
    if sub.media.kind == "tv" {
        if let Some(start) = patch.start_episode {
            sub.start_episode = start.max(1);
        }
        if let Some(total) = patch.total_episode.filter(|total| *total > 0) {
            sub.episode_policy = EpisodePolicy::Manual;
            sub.end_episode = Some(sub.start_episode.saturating_add(total - 1));
        }
    }
    engine.save_subscription_revision(sub, Some(&revision))
}

#[derive(Deserialize)]
pub(super) struct MediaQuery {
    media_source: String,
    season: Option<u32>,
    title: Option<String>,
    year: Option<String>,
    mtype: Option<String>,
}

pub(super) async fn by_media(
    State(state): State<Transport>,
    Path(id): Path<String>,
    Query(query): Query<MediaQuery>,
    headers: HeaderMap,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    match run_blocking(move || by_identity(&engine, &id, query, true)).await {
        Ok(items) => Json(
            items
                .into_iter()
                .next()
                .map_or_else(|| json!({}), subscription_response),
        )
        .into_response(),
        Err(error) => failure(error),
    }
}

pub(super) async fn delete_by_media(
    State(state): State<Transport>,
    Path(id): Path<String>,
    Query(query): Query<MediaQuery>,
    headers: HeaderMap,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    match run_blocking(move || {
        let items = by_identity(&engine, &id, query, false)?;
        engine.db.remove_subscriptions_if_current(&items)?;
        if !items.is_empty() {
            engine.emit("subscriptions", "Subscriptions deleted");
        }
        Ok(())
    })
    .await
    {
        Ok(()) => Json(json!({"success": true, "message": null, "data": null})).into_response(),
        Err(error) => failure(error),
    }
}

fn by_identity(
    engine: &Engine,
    id: &str,
    query: MediaQuery,
    fallback: bool,
) -> Result<Vec<Subscription>> {
    let invalid = || AppError::new("validation", "Provide a valid media source and ID.");
    let provider = parse_media_provider(&query.media_source).ok_or_else(invalid)?;
    let id = parse_media_id(provider, id).ok_or_else(invalid)?;
    let kind = match query.mtype.as_deref() {
        Some("电影" | "movie") => Some("movie"),
        Some("电视剧" | "tv") => Some("tv"),
        None => None,
        _ => {
            return Err(AppError::new(
                "validation",
                "Choose a movie or TV media type.",
            ))
        }
    };
    let title = query
        .title
        .as_deref()
        .filter(|title| title.len() <= 500 && !title.trim().is_empty())
        .map(recognize);
    let season = query.season.or_else(|| {
        fallback
            .then(|| title.as_ref().and_then(|title| title.season))
            .flatten()
    });
    let items = engine.subscriptions()?;
    let matches_scope = |item: &&Subscription| {
        season.is_none_or(|season| item.season == Some(season))
            && kind.is_none_or(|kind| item.media.kind == kind)
    };
    let mut matching: Vec<_> = items
        .iter()
        .filter(matches_scope)
        .filter(|item| item.media.provider == provider && item.media.id == id)
        .cloned()
        .collect();
    if fallback && matching.is_empty() && kind.is_some() {
        if let Some(title) = title.as_ref() {
            let name = normalized_title(&title.title);
            if !name.is_empty() {
                matching.extend(
                    items
                        .iter()
                        .filter(matches_scope)
                        .filter(|item| {
                            normalized_title(&item.media.title) == name
                                && query
                                    .year
                                    .as_deref()
                                    .is_none_or(|year| year == item.media.year)
                        })
                        .cloned(),
                );
            }
        }
    }
    matching.sort_by(|left, right| {
        right
            .enabled
            .cmp(&left.enabled)
            .then_with(|| left.season.cmp(&right.season))
            .then_with(|| left.id.cmp(&right.id))
    });
    Ok(matching)
}

pub(super) async fn history(
    State(state): State<Transport>,
    Path(kind): Path<String>,
    Query(query): Query<NotificationPage>,
    headers: HeaderMap,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let kind = match kind.as_str() {
        "电影" | "movie" => "movie",
        "电视剧" | "tv" => "tv",
        _ => return failure(AppError::new("validation", "Choose a movie or TV history.")),
    };
    let request = SubscriptionHistoryRequest {
        page: query.page.unwrap_or(1).clamp(1, 1_000_000) as u32,
        media_kind: Some(kind.into()),
        query: String::new(),
    };
    let count = query.count.unwrap_or(30).clamp(1, 200) as u32;
    match run_blocking(move || engine.subscription_history_page(&request, count)).await {
        Ok(page) => {
            let items: Vec<_> = page
                .items
                .into_iter()
                .map(|row| {
                    let mut item = subscription_response(row.subscription);
                    item["id"] = json!(row.id);
                    item["date"] = json!(format_history_date(&row.completed_at));
                    item["total_episode"] = json!(row.progress.total);
                    item["lack_episode"] = json!(row.progress.missing_episodes.len());
                    item
                })
                .collect();
            ([("x-total-count", page.total.to_string())], Json(items)).into_response()
        }
        Err(error) => failure(error),
    }
}

pub(super) async fn delete_history(
    State(state): State<Transport>,
    Path(key): Path<String>,
    headers: HeaderMap,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    match run_blocking(move || {
        let removed = engine.db.write_once(|tx| {
            if tx.get_raw("subscription_history", &key)?.is_none() {
                return Ok(false);
            }
            tx.delete("subscription_history", &key)?;
            Ok(true)
        })?;
        if removed {
            engine.emit("subscriptions", "Subscription completion history deleted");
        }
        Ok(removed)
    })
    .await
    {
        Ok(true) => Json(json!({"success": true, "message": null, "data": {"status": "deleted"}}))
            .into_response(),
        Ok(false) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => failure(error),
    }
}

fn failure(error: AppError) -> Response {
    let status = match error.code.as_str() {
        "validation" => StatusCode::UNPROCESSABLE_ENTITY,
        "subscription_changed" => StatusCode::CONFLICT,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    };
    api_error(status, &error.code, &error.message)
}
