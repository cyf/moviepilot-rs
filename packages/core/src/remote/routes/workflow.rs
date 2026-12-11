use super::{api_error, route_api_context, Transport};
use crate::{
    db::run_blocking,
    models::{
        Workflow, WorkflowAction, WorkflowDecision, WorkflowNodeState, WorkflowResolution,
        WorkflowRun, WorkflowRunState, WorkflowTrigger,
    },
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
use std::time::Duration;

pub(super) async fn event_types(State(state): State<Transport>, headers: HeaderMap) -> Response {
    if let Err(response) = route_api_context(&state, &headers) {
        return *response;
    }
    Json([
        json!({"title": "站点已刷新", "value": "site.refreshed"}),
        json!({"title": "整理完成", "value": "transfer.complete"}),
        json!({"title": "订阅已完成", "value": "subscribe.complete"}),
    ])
    .into_response()
}

pub(super) async fn actions(State(state): State<Transport>, headers: HeaderMap) -> Response {
    if let Err(response) = route_api_context(&state, &headers) {
        return *response;
    }
    let medias = ("medias", "媒体");
    let torrents = ("torrents", "资源");
    let downloads = ("downloads", "下载任务");
    let files = ("fileitems", "文件");
    let definitions: [(_, _, _, &[_], &[_], _); 12] = [
        (
            "AddSubscribeAction",
            "添加订阅",
            "根据媒体列表添加订阅",
            &[medias],
            &[],
            json!({}),
        ),
        (
            "AddDownloadAction",
            "添加下载",
            "根据资源列表添加下载任务",
            &[torrents],
            &[downloads],
            json!({}),
        ),
        (
            "FetchDownloadsAction",
            "获取下载任务",
            "获取下载队列中的任务状态",
            &[downloads],
            &[downloads],
            json!({}),
        ),
        (
            "FetchMediasAction",
            "获取媒体数据",
            "获取榜单等媒体数据列表",
            &[],
            &[medias],
            json!({}),
        ),
        (
            "FetchRssAction",
            "获取RSS资源",
            "订阅RSS地址获取资源",
            &[],
            &[torrents],
            json!({}),
        ),
        (
            "FetchTorrentsAction",
            "搜索站点资源",
            "搜索站点种子资源列表",
            &[medias],
            &[torrents],
            json!({}),
        ),
        (
            "FilterMediasAction",
            "过滤媒体数据",
            "对媒体数据列表进行过滤",
            &[medias],
            &[medias],
            json!({}),
        ),
        (
            "FilterTorrentsAction",
            "过滤资源",
            "对资源列表数据进行过滤",
            &[torrents],
            &[torrents],
            json!({}),
        ),
        (
            "ScanFileAction",
            "扫描目录",
            "扫描目录文件到队列",
            &[],
            &[files],
            json!({}),
        ),
        (
            "ScrapeFileAction",
            "刮削文件",
            "刮削媒体信息和图片",
            &[files],
            &[files],
            json!({}),
        ),
        (
            "SendMessageAction",
            "发送消息",
            "发送任务执行消息",
            &[],
            &[],
            json!({"client": []}),
        ),
        (
            "TransferFileAction",
            "整理文件",
            "整理队列中的文件",
            &[downloads, files],
            &[files],
            json!({"source": "downloads"}),
        ),
    ];
    let fields = |values: &[(&str, &str)]| {
        values
            .iter()
            .map(|(name, label)| json!({"name": name, "label": label, "kind": "list"}))
            .collect::<Vec<_>>()
    };
    let mut actions: Vec<_> = definitions.into_iter().map(|(kind, name, description, inputs, outputs, data)| json!({
        "type": kind, "name": name, "description": description, "data": data,
        "contract": {"inputs": fields(inputs), "outputs": fields(outputs), "condition_fields": []}
    })).collect();
    actions.push(json!({"type": "NoteAction", "name": "备注", "description": "给工作流添加备注", "data": {}, "contract": {}}));
    Json(actions).into_response()
}

#[derive(Deserialize)]
pub(super) struct ListQuery {
    state: Option<String>,
    name: Option<String>,
    trigger_type: Option<String>,
    page: Option<usize>,
    count: Option<usize>,
}

pub(super) async fn list(
    State(state): State<Transport>,
    Query(query): Query<ListQuery>,
    headers: HeaderMap,
    uri: axum::http::Uri,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let agent = uri.path().ends_with("/agent");
    let count = query.count.unwrap_or(100).clamp(1, 200);
    let offset = query
        .page
        .unwrap_or(1)
        .saturating_sub(1)
        .saturating_mul(count);
    let result = run_blocking(move || {
        let workflows = engine.workflows()?;
        let runs = engine.workflow_runs()?;
        let search = query.name.as_deref().unwrap_or_default().to_lowercase();
        let mut matching = Vec::new();
        for workflow in workflows {
            if !workflow.name.to_lowercase().contains(&search) {
                continue;
            }
            let reset_at = engine.workflow_reset_at(&workflow.id)?;
            let status = summary(&workflow, &runs, reset_at.as_deref());
            if query
                .state
                .as_deref()
                .is_some_and(|filter| filter != "all" && status["state"] != filter)
                || query
                    .trigger_type
                    .as_deref()
                    .is_some_and(|filter| filter != "all" && status["trigger_type"] != filter)
            {
                continue;
            }
            matching.push((workflow, status));
        }
        let total = matching.len().to_string();
        let values = matching
            .into_iter()
            .skip(offset)
            .take(count)
            .map(|(workflow, summary)| {
                if agent {
                    summary
                } else {
                    full(&engine, workflow, summary)
                }
            })
            .collect::<Vec<_>>();
        Ok((values, total))
    })
    .await;
    match result {
        Ok((items, total)) => ([("x-total-count", total)], Json(items)).into_response(),
        Err(error) => failure(error),
    }
}

pub(super) async fn read(
    State(state): State<Transport>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    match run_blocking(move || {
        let workflow = load(&engine, &id)?;
        let reset_at = engine.workflow_reset_at(&id)?;
        let status = summary(&workflow, &engine.workflow_runs()?, reset_at.as_deref());
        Ok(full(&engine, workflow, status))
    })
    .await
    {
        Ok(value) => Json(value).into_response(),
        Err(error) => failure(error),
    }
}

pub(super) async fn create(State(state): State<Transport>, request: Request<Body>) -> Response {
    save(state, None, request).await
}

pub(super) async fn update(
    State(state): State<Transport>,
    Path(id): Path<String>,
    request: Request<Body>,
) -> Response {
    save(state, Some(id), request).await
}

async fn save(state: Transport, id: Option<String>, request: Request<Body>) -> Response {
    let (engine, _) = match route_api_context(&state, request.headers()) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let bytes = match tokio::time::timeout(
        Duration::from_secs(5),
        to_bytes(request.into_body(), 256 * 1024),
    )
    .await
    {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(_)) => return StatusCode::PAYLOAD_TOO_LARGE.into_response(),
        Err(_) => return StatusCode::REQUEST_TIMEOUT.into_response(),
    };
    let Ok(payload) = serde_json::from_slice::<Value>(&bytes) else {
        return StatusCode::UNPROCESSABLE_ENTITY.into_response();
    };
    match run_blocking(move || {
        let mut definition = engine.legacy_workflow_definition(payload)?;
        if let Some(id) = id {
            let previous = load(&engine, &id)?;
            definition.id = previous.id;
            definition.revision = previous.revision;
            definition.enabled = previous.enabled;
        }
        engine.save_workflow(definition)
    })
    .await
    {
        Ok(workflow) => success(json!({"id": workflow.id})),
        Err(error) => failure(error),
    }
}

pub(super) async fn remove(
    State(state): State<Transport>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    match run_blocking(move || {
        load(&engine, &id)?;
        engine.delete_workflow(&id)
    })
    .await
    {
        Ok(()) => success(Value::Null),
        Err(error) => failure(error),
    }
}

#[derive(Deserialize)]
pub(super) struct RunQuery {
    from_begin: Option<bool>,
}

pub(super) async fn control(
    State(state): State<Transport>,
    Path((id, action)): Path<(String, String)>,
    Query(query): Query<RunQuery>,
    headers: HeaderMap,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let result = match action.as_str() {
        "run" if query.from_begin != Some(false) => engine
            .start_workflow(&id)
            .map(|run| json!({"run_id": run.id})),
        "run" => run_blocking(move || resume(&engine, &id)).await,
        "reset" => {
            let mut result = Ok(Value::Null);
            for attempt in 0..=20 {
                let (engine, id) = (engine.clone(), id.clone());
                result =
                    run_blocking(move || engine.reset_workflow(&id).map(|()| Value::Null)).await;
                if attempt == 20
                    || !result
                        .as_ref()
                        .is_err_and(|error| error.code == "workflow_active")
                {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
            result
        }
        "start" | "pause" => {
            run_blocking(move || {
                let mut workflow = load(&engine, &id)?;
                workflow.enabled = action == "start";
                engine.save_workflow(workflow)?;
                Ok(Value::Null)
            })
            .await
        }
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    match result {
        Ok(data) => success(data),
        Err(error) => failure(error),
    }
}

fn resume(engine: &std::sync::Arc<Engine>, id: &str) -> Result<Value> {
    load(engine, id)?;
    let reset_at = engine.workflow_reset_at(id)?;
    let Some(run) = engine
        .workflow_runs()?
        .into_iter()
        .filter(|run| {
            run.workflow_id == id && reset_at.as_ref().is_none_or(|at| &run.created_at > at)
        })
        .max_by(|left, right| (&left.created_at, &left.id).cmp(&(&right.created_at, &right.id)))
    else {
        return engine
            .start_workflow(id)
            .map(|run| json!({"run_id": run.id}));
    };
    if run.state == WorkflowRunState::Completed {
        return engine
            .start_workflow(id)
            .map(|run| json!({"run_id": run.id}));
    }
    let requires_review = || {
        AppError::new(
            "workflow_review",
            "Open the interrupted workflow run and choose how to resume its actions.",
        )
    };
    let mut decisions = Vec::new();
    for action in &run.nodes {
        if !matches!(
            action.state,
            WorkflowNodeState::Failed | WorkflowNodeState::Interrupted
        ) {
            continue;
        }
        let node = run
            .definition
            .nodes
            .iter()
            .find(|node| node.id == action.node_id)
            .ok_or_else(requires_review)?;
        if !matches!(
            node.action,
            WorkflowAction::Note { .. }
                | WorkflowAction::Wait { .. }
                | WorkflowAction::FetchMedia { .. }
                | WorkflowAction::FetchMediaCharts { .. }
                | WorkflowAction::FilterMedia { .. }
                | WorkflowAction::SearchResources { .. }
                | WorkflowAction::FilterResources { .. }
                | WorkflowAction::ScanStorage { .. }
                | WorkflowAction::ScanStorageChanges { .. }
                | WorkflowAction::RecognizeStorage { .. }
                | WorkflowAction::PreviewStorageOrganization { .. }
                | WorkflowAction::FetchDownloads { .. }
                | WorkflowAction::AwaitDownloads { .. }
                | WorkflowAction::FetchRss { .. }
        ) {
            return Err(requires_review());
        }
        decisions.push(WorkflowDecision {
            node_id: node.id.clone(),
            resolution: WorkflowResolution::Retry,
        });
    }
    engine
        .resume_workflow(&run.id, decisions)
        .map(|run| json!({"run_id": run.id}))
}

fn load(engine: &Engine, id: &str) -> Result<Workflow> {
    engine
        .db
        .get("workflows", id)?
        .ok_or_else(|| AppError::new("not_found", "The workflow was removed."))
}

#[derive(Deserialize)]
pub(super) struct ShareQuery {
    name: Option<String>,
    page: Option<u32>,
    count: Option<u32>,
}

pub(super) async fn shares(
    State(state): State<Transport>,
    headers: HeaderMap,
    Query(query): Query<ShareQuery>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    match engine
        .community_workflow_page(
            query.name.as_deref().unwrap_or_default(),
            query.page.unwrap_or(1),
            query.count.unwrap_or(30).clamp(1, 100),
        )
        .await
    {
        Ok(shares) => Json(
            shares
                .into_iter()
                .map(|share| {
                    let mut data = share
                        .payload
                        .as_deref()
                        .and_then(|payload| serde_json::from_str::<Value>(payload).ok())
                        .unwrap_or_else(|| json!({"name": share.title}));
                    data["id"] = json!(share.id);
                    data["share_title"] = json!(share.title);
                    data["share_comment"] = json!(share.comment);
                    data["share_user"] = json!(share.author);
                    data["count"] = json!(share.uses);
                    data["owned"] = json!(share.owned);
                    data
                })
                .collect::<Vec<_>>(),
        )
        .into_response(),
        Err(error) => api_error(StatusCode::BAD_GATEWAY, &error.code, &error.message),
    }
}

#[derive(Deserialize)]
pub(super) struct PublishRequest {
    id: String,
    share_title: String,
    share_comment: Option<String>,
    share_user: String,
}

pub(super) async fn publish(
    State(state): State<Transport>,
    headers: HeaderMap,
    Json(input): Json<PublishRequest>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let result = async {
        let workflow = load(&engine, &input.id)?;
        engine
            .publish_community_workflow(
                &workflow.id,
                workflow.revision,
                &input.share_title,
                input.share_comment.as_deref().unwrap_or_default(),
                &input.share_user,
            )
            .await
    }
    .await;
    match result {
        Ok(()) => success(Value::Null),
        Err(error) => failure(error),
    }
}

pub(super) async fn withdraw(
    State(state): State<Transport>,
    headers: HeaderMap,
    Path(id): Path<u32>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    match engine.withdraw_community_workflow(id).await {
        Ok(()) => success(Value::Null),
        Err(error) => failure(error),
    }
}

pub(super) async fn fork(
    State(state): State<Transport>,
    headers: HeaderMap,
    Json(payload): Json<Value>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    match run_blocking(move || engine.import_workflow_share(&payload.to_string())).await {
        Ok(result) => success(json!(result)),
        Err(error) => failure(error),
    }
}

fn summary(workflow: &Workflow, runs: &[WorkflowRun], reset_at: Option<&str>) -> Value {
    let matching = runs.iter().filter(|run| {
        run.workflow_id == workflow.id && reset_at.is_none_or(|at| run.created_at.as_str() > at)
    });
    let count = matching.clone().count();
    let last = matching.max_by(|left, right| left.created_at.cmp(&right.created_at));
    let state = if let Some(run) = last.filter(|run| {
        matches!(
            run.state,
            WorkflowRunState::Queued | WorkflowRunState::Running
        )
    }) {
        if run.state == WorkflowRunState::Queued {
            "W"
        } else {
            "R"
        }
    } else if !workflow.enabled {
        "P"
    } else {
        match last.map(|run| run.state) {
            Some(WorkflowRunState::Completed) => "S",
            Some(WorkflowRunState::Failed | WorkflowRunState::Interrupted) => "F",
            _ => "W",
        }
    };
    let trigger = match workflow.trigger {
        WorkflowTrigger::Interval { .. } | WorkflowTrigger::Cron { .. } => "timer",
        WorkflowTrigger::Event { .. }
        | WorkflowTrigger::FilteredEvent { .. }
        | WorkflowTrigger::Webhook { .. } => "event",
        WorkflowTrigger::Manual => "manual",
    };
    json!({
        "id": workflow.id, "name": workflow.name, "trigger_type": trigger, "state": state,
        "run_count": count, "last_time": last.map(|run| super::format_history_date(&run.created_at)),
    })
}

fn full(engine: &Engine, workflow: Workflow, mut summary: Value) -> Value {
    if let Ok(Value::Object(definition)) = engine.legacy_workflow_projection(workflow.clone()) {
        if let Some(summary) = summary.as_object_mut() {
            summary.extend(definition);
        }
    } else {
        summary["actions"] = json!(workflow.nodes);
        summary["flows"] = json!(workflow.edges);
    }
    summary
}

fn success(data: Value) -> Response {
    Json(json!({"success": true, "message": null, "data": data})).into_response()
}

fn failure(error: AppError) -> Response {
    if error.code == "not_found" {
        return api_error(StatusCode::NOT_FOUND, &error.code, &error.message);
    }
    Json(json!({"success": false, "message": error.message, "data": null})).into_response()
}
