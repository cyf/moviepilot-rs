use super::{api_error, downloader_id, route_api_context, Transport};
use crate::{
    dashboard,
    db::run_blocking,
    models::{WorkflowNodeState, WorkflowRun, WorkflowRunState},
    AppError, Engine, Result,
};
use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde_json::{json, Value};
use std::sync::Arc;

#[derive(serde::Deserialize)]
pub(super) struct DashboardQuery {
    name: Option<String>,
    days: Option<u64>,
}

#[derive(serde::Deserialize)]
pub(super) struct ScheduleRequest {
    jobid: String,
}

pub(super) async fn run_schedule(
    State(state): State<Transport>,
    headers: HeaderMap,
    Query(query): Query<ScheduleRequest>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let result = match query.jobid.as_str() {
        "transfer" => engine.schedule_postprocessing().map(|_| None),
        "cookiecloud" => engine.start_cookiecloud(true).map(|job| Some(job.id)),
        "mediaserver_sync" => engine.start_all_server_library_sync().map(|_| None),
        "sitedata_refresh" => engine.sites().and_then(|sites| {
            let selected = sites
                .into_iter()
                .filter(|site| site.config.enabled)
                .map(|site| site.config.id)
                .collect();
            engine
                .start_site_statistics(selected)
                .map(|job| Some(job.id))
        }),
        "subscribe_search_queue" => engine.resume_subscription_searches().await.map(|_| None),
        "subscribe_search" => {
            tokio::spawn(async move {
                if let Err(error) = engine.run_subscriptions(false).await {
                    tracing::warn!(code = %error.code, "Scheduled subscription search did not finish");
                }
            });
            Ok(None)
        }
        id => engine.start_workflow(id).map(|run| Some(run.id)),
    };
    match result {
        Ok(id) => Json(json!({
            "success": true, "message": null, "data": id.map(|id| json!({"id": id})),
        }))
        .into_response(),
        Err(error) => Json(json!({
            "success": false, "message": error.message, "data": null,
        }))
        .into_response(),
    }
}

pub(super) async fn read(
    State(state): State<Transport>,
    Path(action): Path<String>,
    headers: HeaderMap,
    Query(query): Query<DashboardQuery>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return api_error(
            StatusCode::TOO_MANY_REQUESTS,
            "remote_busy",
            "Too many remote requests are running.",
        );
    };
    match snapshot(engine, &action, query).await {
        Ok(value) => Json(value).into_response(),
        Err(error) => {
            let status = match error.code.as_str() {
                "not_found" => StatusCode::NOT_FOUND,
                "validation" => StatusCode::BAD_REQUEST,
                _ => StatusCode::SERVICE_UNAVAILABLE,
            };
            api_error(status, &error.code, &error.message)
        }
    }
}

async fn snapshot(engine: Arc<Engine>, action: &str, query: DashboardQuery) -> Result<Value> {
    Ok(match action {
        "storage" | "storage2" => {
            let usage = engine.storage_usage().await?;
            json!({
                "total_storage": usage.as_ref().map_or(0.0, |item| item.total),
                "used_storage": usage.as_ref().map_or(0.0, |item| (item.total - item.available).max(0.0)),
            })
        }
        "downloader" | "downloader2" => {
            let selected = downloader_id(&engine, query.name.as_deref())?;
            let stats = engine
                .downloader_statistics_for(selected.as_deref())
                .await?
                .unwrap_or_default();
            json!({
                "download_speed": stats.download_speed, "upload_speed": stats.upload_speed,
                "download_size": stats.downloaded, "upload_size": stats.uploaded,
                "free_space": stats.free_space.unwrap_or_default(),
            })
        }
        "statistic" | "statistic2" => {
            let selected = match query.name.as_deref().filter(|_| action == "statistic") {
                None => None,
                Some(name) => {
                    let choices = engine.media_server_connections()?;
                    let mut matches = choices.iter().filter(|entry| {
                        entry.config.enabled
                            && (entry.config.name == name || entry.config.id == name)
                    });
                    let selected = matches
                        .next()
                        .filter(|_| matches.next().is_none())
                        .ok_or_else(|| {
                            AppError::new(
                                "validation",
                                "Choose a configured media server by its unique name or ID.",
                            )
                        })?;
                    Some(selected.config.id.clone())
                }
            };
            let stats = engine.server_media_counts(selected.as_deref()).await?;
            json!({
                "movie_count": stats.totals.movies, "tv_count": stats.totals.shows,
                "episode_count": stats.totals.episodes, "music_count": stats.totals.music,
                "movie_count_month": stats.monthly.movies, "tv_count_month": stats.monthly.shows,
                "episode_count_month": stats.monthly.episodes, "music_count_month": stats.monthly.music,
            })
        }
        "transfer" => {
            let days = query.days.unwrap_or(7);
            let (_, rows) = run_blocking(move || engine.organization_statistics(days)).await?;
            json!(rows.into_iter().filter(|row| row.count > 0).map(|row| row.count).collect::<Vec<_>>())
        }
        "system" => {
            let info = run_blocking(dashboard::summary).await?;
            json!({
                "hostname": info.hostname, "operating_system": info.operating_system,
                "runtime": info.runtime_seconds,
            })
        }
        "memory" | "memory2" => {
            let (info, cached) = run_blocking(|| Ok((dashboard::summary()?, cached_memory()))).await?;
            let usage = if info.total_memory > 0.0 {
                info.daemon_memory / info.total_memory * 100.0
            } else {
                0.0
            };
            json!({
                "total": info.total_memory as u64, "used": info.daemon_memory as u64,
                "available": info.available_memory as u64, "cached": cached, "usage": usage,
            })
        }
        "cpu" | "cpu2" => json!(run_blocking(dashboard::activity).await?.cpu_percent),
        "network" | "network2" => {
            let activity = run_blocking(dashboard::activity).await?;
            json!([
                activity.sent_per_second.round() as u64,
                activity.received_per_second.round() as u64
            ])
        }
        "processes" => json!(run_blocking(dashboard::processes).await?.into_iter().map(|process| {
            json!({
                "pid": process.pid, "name": process.name, "memory": process.memory / (1024.0 * 1024.0),
                "run_time": process.runtime_seconds % 86_400,
            })
        }).collect::<Vec<_>>()),
        "schedule" | "schedule2" => run_blocking(move || {
            let definitions = engine.workflows()?;
            let states = engine.workflow_runtime()?;
            Ok(json!(definitions.into_iter().filter_map(|workflow| {
                let next = states.iter().find(|state| state.workflow_id == workflow.id)?.next_run_at.as_deref()?;
                Some(json!({
                    "id": workflow.id, "name": workflow.name, "provider": "Workflow",
                    "next_run": super::format_history_date(next),
                }))
            }).collect::<Vec<_>>()))
        }).await?,
        _ => return Err(AppError::new("not_found", "Unknown dashboard endpoint.")),
    })
}

pub(super) async fn progress(
    State(state): State<Transport>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    match run_blocking(move || {
        let states = engine.workflow_runtime()?;
        let Some(run_id) = states
            .into_iter()
            .find(|state| state.workflow_id == id)
            .and_then(|state| state.last_run_id)
        else {
            return Ok(None);
        };
        let run: Option<WorkflowRun> = engine.db.get("workflow_runs", &run_id)?;
        Ok(run.map(workflow_progress))
    })
    .await
    {
        Ok(Some(data)) => {
            Json(json!({"success": true, "message": null, "data": data})).into_response()
        }
        Ok(None) => Json(json!({"success": false, "message": "后台服务不存在", "data": null}))
            .into_response(),
        Err(error) => api_error(StatusCode::SERVICE_UNAVAILABLE, &error.code, &error.message),
    }
}

fn workflow_progress(run: WorkflowRun) -> Value {
    let active = matches!(
        run.state,
        WorkflowRunState::Queued | WorkflowRunState::Running
    );
    let status = match run.state {
        WorkflowRunState::Queued => "waiting",
        WorkflowRunState::Running => "running",
        WorkflowRunState::Completed => "success",
        _ => "failed",
    };
    let processed = run
        .nodes
        .iter()
        .filter(|node| {
            !matches!(
                node.state,
                WorkflowNodeState::Pending | WorkflowNodeState::Running
            )
        })
        .count();
    json!({
        "id": run.workflow_id, "name": run.definition.name, "provider": "Workflow",
        "enable": active, "status": status, "started_at": run.created_at,
        "finished_at": run.finished_at, "success": (!active).then_some(run.state == WorkflowRunState::Completed),
        "value": 100.0 * processed as f64 / run.nodes.len().max(1) as f64,
    })
}

fn cached_memory() -> u64 {
    #[cfg(target_os = "linux")]
    {
        if let Ok(info) = std::fs::read_to_string("/proc/meminfo") {
            return info
                .lines()
                .filter_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    matches!(name, "Cached" | "Buffers")
                        .then(|| value.split_whitespace().next()?.parse::<u64>().ok())
                        .flatten()
                })
                .fold(0u64, u64::saturating_add)
                .saturating_mul(1024);
        }
    }
    0
}
