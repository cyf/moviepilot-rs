use super::{api_error, route_api_context, Transport};
use crate::{
    db::run_blocking,
    models::{Job, SubscriptionHistory, SubscriptionSearchBatch},
    subscriptions::activity::{SubscriptionChange, SubscriptionChangeKind},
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
use std::collections::{HashMap, HashSet};
use std::{
    collections::VecDeque,
    convert::Infallible,
    io::{Cursor, Write},
    time::Duration,
};

#[derive(Deserialize)]
pub(super) struct LogQuery {
    length: Option<i32>,
}

pub(super) async fn reset(
    State(state): State<Transport>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    match run_blocking(move || {
        if !engine.db.reset_subscription_progress(&id)? {
            return Err(AppError::new("not_found", "Subscription not found."));
        }
        engine.emit("subscriptions", "Subscription progress reset");
        Ok(())
    })
    .await
    {
        Ok(()) => Json(json!({"success": true, "message": null, "data": null})).into_response(),
        Err(error) => failure(error),
    }
}

pub(super) async fn logs(
    State(state): State<Transport>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<LogQuery>,
) -> Response {
    use axum::response::sse::{Event, KeepAlive, Sse};
    use futures_util::stream;

    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let length = query.length.unwrap_or(100);
    if !(-1..=600).contains(&length) {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let limit = if length == -1 {
        600
    } else {
        length.max(1) as usize
    };
    let (reader, target) = (engine.clone(), id.clone());
    let rows = match run_blocking(move || reader.subscription_log_rows(&target, limit)).await {
        Ok(rows) => rows,
        Err(error) => return failure(error),
    };
    if length == -1 {
        let content = rows
            .into_iter()
            .map(|(_, line)| line)
            .collect::<Vec<_>>()
            .join("\n");
        return ([(axum::http::header::CACHE_CONTROL, "no-store")], content).into_response();
    }
    let Ok(permit) = state.event_requests.clone().try_acquire_owned() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let pending: VecDeque<_> = rows.iter().map(|(_, line)| line.clone()).collect();
    let seen: HashMap<_, _> = rows.into_iter().collect();
    let source = stream::unfold(
        (state, headers, id, seen, pending, permit),
        move |(state, headers, id, mut seen, mut pending, permit)| async move {
            loop {
                if let Some(line) = pending.pop_front() {
                    return Some((
                        Ok::<_, Infallible>(Event::default().data(line)),
                        (state, headers, id, seen, pending, permit),
                    ));
                }
                tokio::time::sleep(Duration::from_secs(5)).await;
                let (engine, _) = route_api_context(&state, &headers).ok()?;
                let target = id.clone();
                let rows = run_blocking(move || engine.subscription_log_rows(&target, limit))
                    .await
                    .ok()?;
                pending.extend(
                    rows.iter()
                        .filter(|(id, line)| seen.get(id) != Some(line))
                        .map(|(_, line)| line.clone()),
                );
                seen = rows.into_iter().collect();
            }
        },
    );
    (
        [
            (axum::http::header::CACHE_CONTROL, "no-store"),
            (
                axum::http::header::HeaderName::from_static("x-accel-buffering"),
                "no",
            ),
        ],
        Sse::new(source).keep_alive(KeepAlive::new().interval(Duration::from_secs(15))),
    )
        .into_response()
}

pub(super) async fn download_logs(
    State(state): State<Transport>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let result = run_blocking(move || {
        let rows = engine.subscription_log_rows(&id, 600)?;
        let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let zip_error = |_| {
            AppError::new(
                "subscription_log",
                "The subscription log could not be archived.",
            )
        };
        archive
            .start_file("subscription.log", zip::write::SimpleFileOptions::default())
            .map_err(zip_error)?;
        for (_, line) in rows {
            writeln!(&mut archive, "{line}")?;
        }
        Ok(archive.finish().map_err(zip_error)?.into_inner())
    })
    .await;
    match result {
        Ok(bytes) => (
            [
                (axum::http::header::CONTENT_TYPE, "application/zip"),
                (
                    axum::http::header::CONTENT_DISPOSITION,
                    "attachment; filename=\"subscription-logs.zip\"",
                ),
                (axum::http::header::CACHE_CONTROL, "no-store"),
            ],
            bytes,
        )
            .into_response(),
        Err(error) => failure(error),
    }
}

pub(super) fn latest_status(
    engine: &Engine,
    ids: &HashSet<&str>,
) -> Result<HashMap<String, Value>> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let mut jobs = engine.db.list::<Job>("jobs")?;
    jobs.retain(|job| {
        job.subscription_search
            .as_ref()
            .is_some_and(|search| ids.contains(search.subscription_id.as_str()))
    });
    jobs.sort_unstable_by(|a, b| b.created_at.cmp(&a.created_at).then(b.id.cmp(&a.id)));
    let mut statuses = HashMap::new();
    for job in jobs {
        let Some(search) = job.subscription_search else {
            continue;
        };
        statuses.entry(search.subscription_id).or_insert_with(|| {
            let next_run = search
                .deferred_until
                .as_ref()
                .filter(|_| job.state == "queued");
            let state = match (job.state.as_str(), next_run) {
                ("queued", Some(_)) => "waiting_site_budget",
                ("interrupted", _) => "failed",
                (state, _) => state,
            };
            json!({
                "state": state, "phase": state, "source": search.trigger,
                "updated_at": search.finished_at.as_ref().or(search.started_at.as_ref())
                    .unwrap_or(&job.created_at),
                "batch_id": search.batch_id, "task_id": job.id, "current_site_id": null,
                "next_run_at": next_run, "error": search.error_code,
                "can_cancel": matches!(job.state.as_str(), "queued" | "running"),
            })
        });
    }
    Ok(statuses)
}

#[derive(Deserialize)]
pub(super) struct Search {
    #[serde(rename = "type", alias = "mtype", alias = "subscription_type")]
    subscription_type: Option<String>,
    limit: Option<u32>,
}

#[derive(Deserialize)]
pub(super) struct ActivityQuery {
    #[serde(default)]
    history: bool,
    kind: Option<String>,
    days: Option<u32>,
    before: Option<String>,
    limit: Option<usize>,
}

pub(super) async fn activity(
    State(state): State<Transport>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<ActivityQuery>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let limit = query.limit.unwrap_or(30);
    if !(1..=100).contains(&limit)
        || query.days.is_some_and(|days| !(1..=365).contains(&days))
        || query.kind.as_deref().is_some_and(|kind| {
            !matches!(
                kind,
                "created" | "updated" | "status" | "completed" | "refresh" | "search"
            )
        })
    {
        return failure(AppError::new(
            "validation",
            "Choose a valid activity filter.",
        ));
    }
    match run_blocking(move || {
        let (id, completed) = engine.subscription_activity_target(&id, query.history)?;
        let cutoff = completed
            .as_ref()
            .map(|record| record.completed_at.as_str());
        let mut events: Vec<_> = engine
            .subscription_changes(&id, cutoff)?
            .into_iter()
            .map(change_activity)
            .filter(|event| {
                query
                    .kind
                    .as_deref()
                    .is_none_or(|kind| event["kind"] == kind)
            })
            .collect();
        if query.kind.as_deref().is_none_or(|kind| kind == "search") {
            events.extend(
                engine
                    .subscription_search_jobs(
                        &id,
                        completed
                            .as_ref()
                            .map(|record| record.completed_at.as_str()),
                    )?
                    .into_iter()
                    .filter_map(|job| search_activity(job, &id, false)),
            );
        }
        if let Some(record) =
            completed.filter(|_| query.kind.as_deref().is_none_or(|kind| kind == "completed"))
        {
            events.push(completion_activity(record, false));
        }
        if let Some(days) = query.days {
            let since = chrono::Utc::now() - chrono::Duration::days(i64::from(days));
            events.retain(|event| {
                event["started_at"]
                    .as_str()
                    .and_then(|value| chrono::DateTime::parse_from_rfc3339(value).ok())
                    .is_some_and(|at| at >= since)
            });
        }
        events.sort_unstable_by(|a, b| {
            b["started_at"]
                .as_str()
                .cmp(&a["started_at"].as_str())
                .then(b["event_id"].as_str().cmp(&a["event_id"].as_str()))
        });
        let offset = if let Some(before) = &query.before {
            events
                .iter()
                .position(|event| event["event_id"].as_str() == Some(before))
                .map(|index| index + 1)
                .ok_or_else(|| AppError::new("validation", "The activity cursor is unavailable."))?
        } else {
            0
        };
        let mut items: Vec<_> = events.into_iter().skip(offset).take(limit + 1).collect();
        let next_cursor = if items.len() > limit {
            items.pop();
            items.last().and_then(|event| event["event_id"].as_str())
        } else {
            None
        };
        Ok(json!({"items": items, "next_cursor": next_cursor}))
    })
    .await
    {
        Ok(page) => Json(page).into_response(),
        Err(error) => failure(error),
    }
}

pub(super) async fn activity_detail(
    State(state): State<Transport>,
    headers: HeaderMap,
    Path((id, event_id)): Path<(String, String)>,
    Query(query): Query<ActivityQuery>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    match run_blocking(move || {
        let (id, completed) = engine.subscription_activity_target(&id, query.history)?;
        if let Some(record) = &completed {
            if record.id == event_id {
                return Ok(completion_activity(record.clone(), true));
            }
        }
        let cutoff = completed
            .as_ref()
            .map(|record| record.completed_at.as_str());
        if let Some(change) = engine
            .subscription_changes(&id, cutoff)?
            .into_iter()
            .find(|change| change.id == event_id)
        {
            return Ok(change_activity(change));
        }
        engine
            .db
            .get::<Job>("jobs", &event_id)?
            .filter(|job| {
                completed
                    .as_ref()
                    .is_none_or(|record| job.created_at <= record.completed_at)
            })
            .and_then(|job| search_activity(job, &id, true))
            .ok_or_else(|| AppError::new("not_found", "Subscription activity not found."))
    })
    .await
    {
        Ok(event) => Json(event).into_response(),
        Err(error) => failure(error),
    }
}

fn search_activity(job: Job, id: &str, detail: bool) -> Option<Value> {
    let search = job
        .subscription_search
        .filter(|search| search.subscription_id == id)?;
    let mut details = json!({
        "phase": job.state, "retry_at": search.deferred_until, "reason": search.error_code,
    });
    if detail {
        details["batch_id"] = json!(search.batch_id);
        details["pending_site_ids"] = json!(search.pending_site_ids);
        details["sources"] = json!(search.sources);
    }
    Some(json!({
        "event_id": job.id, "kind": "search", "source": search.trigger,
        "status": job.state, "started_at": search.started_at.unwrap_or(job.created_at),
        "finished_at": search.finished_at, "counts": {}, "details": details,
        "details_loaded": detail,
    }))
}

fn change_activity(change: SubscriptionChange) -> Value {
    let kind = match change.kind {
        SubscriptionChangeKind::Created => "created",
        SubscriptionChangeKind::Updated | SubscriptionChangeKind::Restored => "updated",
        SubscriptionChangeKind::Paused | SubscriptionChangeKind::Resumed => "status",
    };
    json!({
        "event_id": change.id, "kind": kind, "source": "user", "status": "completed",
        "started_at": change.at, "finished_at": change.at,
        "counts": {}, "details": {"action": change.kind}, "details_loaded": true,
    })
}

fn completion_activity(record: SubscriptionHistory, detail: bool) -> Value {
    json!({
        "event_id": record.id, "kind": "completed", "source": "automatic", "status": "completed",
        "started_at": record.completed_at, "finished_at": record.completed_at,
        "counts": {}, "details": if detail { json!({"basis": record.basis}) } else { json!({}) },
        "details_loaded": detail,
    })
}

pub(super) async fn check(
    State(state): State<Transport>,
    headers: HeaderMap,
    Query(query): Query<Search>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let kind = match kind(&query) {
        Ok(kind) => kind,
        Err(error) => return failure(error),
    };
    let Ok(permit) = state.api_requests.clone().try_acquire_owned() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    tokio::spawn(async move {
        let _permit = permit;
        if let Err(error) = engine.refresh_subscription_catalogs(kind, true).await {
            tracing::warn!(code = %error.code, "Subscription catalog refresh did not finish");
        }
    });
    Json(json!({"success": true, "message": null, "data": null})).into_response()
}

pub(super) async fn refresh(
    State(state): State<Transport>,
    headers: HeaderMap,
    Query(query): Query<Search>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let kind = match query.subscription_type.as_deref() {
        Some("music" | "音乐") => Ok(Some("music")),
        _ => kind(&query),
    };
    let kind = match kind {
        Ok(kind) => kind,
        Err(error) => return failure(error),
    };
    match run_blocking(move || engine.start_subscription_refresh(kind)).await {
        Ok(_) => Json(json!({"success": true, "message": null, "data": null})).into_response(),
        Err(error) => failure(error),
    }
}

pub(super) async fn search_all(
    State(state): State<Transport>,
    headers: HeaderMap,
    Query(query): Query<Search>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let kind = match kind(&query) {
        Ok(kind) => kind,
        Err(error) => return failure(error),
    };
    match run_blocking(move || engine.queue_subscription_searches(kind)).await {
        Ok((batches, queued, ongoing)) => submission(batches, queued, ongoing, false),
        Err(error) => failure(error),
    }
}

pub(super) async fn search_one(
    State(state): State<Transport>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<Search>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let kind = match kind(&query) {
        Ok(kind) => kind,
        Err(error) => return failure(error),
    };
    match run_blocking(move || engine.queue_single_subscription_search(&id, kind)).await {
        Ok((job, created)) => {
            let batches = job
                .subscription_search
                .and_then(|search| search.batch_id)
                .into_iter()
                .collect();
            submission(batches, usize::from(created), usize::from(!created), true)
        }
        Err(error) => failure(error),
    }
}

pub(super) async fn batches(
    State(state): State<Transport>,
    headers: HeaderMap,
    Query(query): Query<Search>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    match run_blocking(move || {
        engine.subscription_search_batches(query.limit.unwrap_or(10).clamp(1, 20))
    })
    .await
    {
        Ok(batches) => Json(batches.into_iter().map(project).collect::<Vec<_>>()).into_response(),
        Err(error) => failure(error),
    }
}

pub(super) async fn batch(
    State(state): State<Transport>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    match run_blocking(move || engine.subscription_search_batch(&id)).await {
        Ok(Some(batch)) => Json(project(batch)).into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => failure(error),
    }
}

pub(super) async fn cancel(
    State(state): State<Transport>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    match run_blocking(move || engine.cancel_subscription_search_batch(&id)).await {
        Ok(batch) => {
            Json(json!({"success": batch.cancel_requested, "message": null, "data": null}))
                .into_response()
        }
        Err(error) => failure(error),
    }
}

fn kind(query: &Search) -> Result<Option<&'static str>> {
    match query.subscription_type.as_deref() {
        None | Some("") => Ok(None),
        Some("movie" | "电影") => Ok(Some("movie")),
        Some("tv" | "电视剧") => Ok(Some("tv")),
        _ => Err(AppError::new(
            "validation",
            "Choose a movie or TV subscription type.",
        )),
    }
}

fn project(batch: SubscriptionSearchBatch) -> Value {
    json!({
        "batch_id": batch.id, "source": batch.source, "state": batch.state, "phase": batch.state,
        "total_count": batch.total_count, "processed_count": batch.processed_count,
        "finished_count": batch.finished_count, "failed_count": batch.failed_count,
        "cancelled_count": batch.cancelled_count, "skipped_count": batch.skipped_count,
        "created_at": batch.created_at, "updated_at": batch.updated_at, "error": batch.last_error,
        "current_subscription_id": batch.resume_cursor, "can_cancel": batch.can_cancel,
    })
}

fn submission(batches: Vec<String>, queued: usize, ongoing: usize, single: bool) -> Response {
    if queued == 0 && ongoing == 0 {
        return Json(json!({"success": false, "message": "There are no subscriptions to search.", "data": null})).into_response();
    }
    Json(json!({
        "success": true, "message": null,
        "data": {
            "batch_id": batches.first(), "batch_ids": batches, "target_count": queued + ongoing,
            "queued_count": queued, "ongoing_count": ongoing, "single": single,
        },
    }))
    .into_response()
}

fn failure(error: AppError) -> Response {
    let status = match error.code.as_str() {
        "validation" => StatusCode::BAD_REQUEST,
        "not_found" => StatusCode::NOT_FOUND,
        "subscription_search_disabled" | "busy" => StatusCode::CONFLICT,
        "subscription_search_limit" => StatusCode::TOO_MANY_REQUESTS,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    };
    api_error(status, &error.code, &error.message)
}
