use super::{api_error, route_api_context, Transport};
use crate::tools::ServiceTool;
use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};

fn project(tool: ServiceTool) -> Value {
    json!({
        "name": tool.name,
        "description": tool.description,
        "inputSchema": tool.input_schema,
    })
}

#[derive(Deserialize)]
pub(super) struct ListQuery {
    page: Option<usize>,
    count: Option<usize>,
}

pub(super) async fn list(
    State(state): State<Transport>,
    headers: HeaderMap,
    Query(query): Query<ListQuery>,
) -> Response {
    let (_, stored) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let count = query.count.unwrap_or(30);
    let page = query.page.unwrap_or(1);
    if !(1..=100).contains(&count) || page == 0 {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let items: Vec<_> = crate::tools::catalog()
        .into_iter()
        .filter(|tool| stored.config.tools.contains(&tool.name))
        .skip(page.saturating_sub(1).saturating_mul(count))
        .take(count)
        .map(project)
        .collect();
    Json(items).into_response()
}

pub(super) async fn detail(
    State(state): State<Transport>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Response {
    read(&state, &headers, &name, false)
}

pub(super) async fn schema(
    State(state): State<Transport>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Response {
    read(&state, &headers, &name, true)
}

fn read(state: &Transport, headers: &HeaderMap, name: &str, schema: bool) -> Response {
    let (_, stored) = match route_api_context(state, headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let tool = stored
        .config
        .tools
        .iter()
        .any(|allowed| allowed == name)
        .then(|| {
            crate::tools::catalog()
                .into_iter()
                .find(|tool| tool.name == name)
        })
        .flatten();
    match tool {
        Some(tool) if schema => Json(tool.input_schema).into_response(),
        Some(tool) => Json(project(tool)).into_response(),
        None => api_error(StatusCode::NOT_FOUND, "not_found", "Tool unavailable."),
    }
}

#[derive(Deserialize)]
pub(super) struct ToolCall {
    tool_name: String,
    #[serde(default)]
    arguments: serde_json::Map<String, Value>,
}

pub(super) async fn call(
    State(state): State<Transport>,
    headers: HeaderMap,
    Json(call): Json<ToolCall>,
) -> Response {
    let (engine, stored) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    if !stored.config.tools.contains(&call.tool_name) {
        return Json(json!({"success": false, "message": "Tool unavailable.", "data": null}))
            .into_response();
    }
    let args = Value::Object(call.arguments);
    match engine.call_service_tool(&call.tool_name, &args).await {
        Ok(data) => {
            Json(json!({"success": true, "data": {"result": data.to_string()}})).into_response()
        }
        Err(error) => {
            Json(json!({"success": false, "message": error.message, "data": null})).into_response()
        }
    }
}
