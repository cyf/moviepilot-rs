use super::{
    auth::{accepted, allowed_host, token_equal, token_matches},
    transport::Transport,
};
use crate::mcp::PROTOCOL_VERSIONS;
use axum::{
    body::{to_bytes, Body},
    extract::{Request, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde_json::{json, Value};
use std::{sync::Arc, time::Duration};

fn error(status: StatusCode, id: Value, code: i32, message: &str) -> Response {
    (
        status,
        Json(json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})),
    )
        .into_response()
}
fn success(id: Value, result: Value) -> Response {
    Json(json!({"jsonrpc":"2.0","id":id,"result":result})).into_response()
}

fn request_key(id: &Value) -> Option<String> {
    if !(id.as_str().is_some_and(|value| value.len() <= 128) || id.is_i64() || id.is_u64()) {
        return None;
    }
    serde_json::to_string(id).ok()
}

fn cancel_requests(engine: &crate::Engine, request_id: &Value) {
    let Some(key) = request_key(request_id) else {
        return;
    };
    let Ok(mut requests) = crate::service::lock(&engine.mcp_cancellations) else {
        return;
    };
    if let Some(cancellations) = requests.remove(&key) {
        for cancellation in cancellations {
            cancellation.notify_one();
        }
    }
}

fn register_cancellation(
    engine: &crate::Engine,
    key: &str,
    cancellation: Arc<tokio::sync::Notify>,
) -> bool {
    let Ok(mut requests) = crate::service::lock(&engine.mcp_cancellations) else {
        return false;
    };
    requests
        .entry(key.to_owned())
        .or_default()
        .push(cancellation);
    true
}

fn unregister_cancellation(
    engine: &crate::Engine,
    key: &str,
    cancellation: &Arc<tokio::sync::Notify>,
) {
    let Ok(mut requests) = crate::service::lock(&engine.mcp_cancellations) else {
        return;
    };
    let remove_key = requests.get_mut(key).is_some_and(|cancellations| {
        cancellations.retain(|entry| !Arc::ptr_eq(entry, cancellation));
        cancellations.is_empty()
    });
    if remove_key {
        requests.remove(key);
    }
}

pub(super) async fn handle_mcp(State(state): State<Transport>, request: Request<Body>) -> Response {
    let Some(engine) = state.engine.upgrade() else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    if !crate::service::lock(&engine.mcp_runtime)
        .is_ok_and(|runtime| !runtime.stopped && runtime.port == Some(state.port))
    {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    let Ok(_request_permit) = engine.mcp_request_gate.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let Ok(_gate) = engine.mcp_config_gate.try_read() else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let Ok(stored) = engine.stored_mcp() else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    if !stored.config.enabled || stored.config.port != state.port {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    let (parts, body) = request.into_parts();
    if !allowed_host(&parts.headers, &stored.config.bind_address, state.port) {
        return StatusCode::FORBIDDEN.into_response();
    }
    if parts.headers.contains_key("origin") {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Ok(Some(token)) = engine.mcp_secret(&stored) else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let api_key = parts.uri.path() == "/api/v1/mcp"
        && !parts.headers.contains_key("authorization")
        && parts.headers.get_all("x-api-key").iter().count() == 1
        && parts
            .headers
            .get("x-api-key")
            .and_then(|header| header.to_str().ok())
            .is_some_and(|header| token_equal(header, &token));
    if !api_key && !token_matches(&parts.headers, &token) {
        return (
            StatusCode::UNAUTHORIZED,
            [("WWW-Authenticate", "Bearer realm=\"MoviePilot MCP\"")],
        )
            .into_response();
    }
    if parts.method != axum::http::Method::POST {
        return (StatusCode::METHOD_NOT_ALLOWED, [("Allow", "POST")]).into_response();
    }
    if !accepted(&parts.headers) {
        return StatusCode::NOT_ACCEPTABLE.into_response();
    }
    if parts.headers.get_all("content-type").iter().count() != 1
        || parts
            .headers
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .is_none_or(|v| {
                !v.split(';')
                    .next()
                    .unwrap_or_default()
                    .trim()
                    .eq_ignore_ascii_case("application/json")
            })
    {
        return StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response();
    }
    if parts.headers.get_all("mcp-protocol-version").iter().count() > 1
        || parts.headers.get("mcp-protocol-version").is_some_and(|v| {
            v.to_str()
                .ok()
                .is_none_or(|version| !PROTOCOL_VERSIONS.contains(&version))
        })
    {
        return error(
            StatusCode::BAD_REQUEST,
            Value::Null,
            -32600,
            "Unsupported MCP protocol version.",
        );
    }
    let bytes = match tokio::time::timeout(Duration::from_secs(5), to_bytes(body, 65536)).await {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(_)) => return StatusCode::PAYLOAD_TOO_LARGE.into_response(),
        Err(_) => return StatusCode::REQUEST_TIMEOUT.into_response(),
    };
    let message: Value = match serde_json::from_slice(&bytes) {
        Ok(value) => value,
        Err(_) => {
            return error(
                StatusCode::BAD_REQUEST,
                Value::Null,
                -32700,
                "Invalid JSON.",
            )
        }
    };
    let Some(object) = message.as_object() else {
        return error(
            StatusCode::BAD_REQUEST,
            Value::Null,
            -32600,
            "Expected a single JSON-RPC message.",
        );
    };
    let id = message.get("id").cloned();
    let valid_id = id.as_ref().is_none_or(|id| {
        id.as_str().is_some_and(|id| id.len() <= 128) || id.is_i64() || id.is_u64()
    });
    if message["jsonrpc"] != "2.0" || !valid_id {
        return error(
            StatusCode::BAD_REQUEST,
            Value::Null,
            -32600,
            "Invalid JSON-RPC envelope.",
        );
    }
    if !object.contains_key("method")
        && (object.contains_key("result") || object.contains_key("error"))
    {
        return StatusCode::ACCEPTED.into_response();
    }
    let Some(method) = message["method"].as_str() else {
        return error(
            StatusCode::BAD_REQUEST,
            id.unwrap_or(Value::Null),
            -32600,
            "A method is required.",
        );
    };
    let params = message.get("params").cloned().unwrap_or_else(|| json!({}));
    if id.is_none() && method.starts_with("notifications/") {
        if method == "notifications/cancelled" && params.is_object() {
            cancel_requests(&engine, &params["requestId"]);
        }
        return StatusCode::ACCEPTED.into_response();
    }
    if !params.is_object() {
        return error(
            StatusCode::BAD_REQUEST,
            id.unwrap_or(Value::Null),
            -32602,
            "Parameters must be an object.",
        );
    }
    if id.is_none() {
        return error(
            StatusCode::BAD_REQUEST,
            Value::Null,
            -32600,
            "Tool and initialization requests require an ID.",
        );
    }
    let id = id.unwrap_or(Value::Null);
    match method {
        "initialize" => {
            if params["protocolVersion"].as_str().is_none()
                || !params["capabilities"].is_object()
                || params["clientInfo"]["name"].as_str().is_none()
                || params["clientInfo"]["version"].as_str().is_none()
            {
                return error(
                    StatusCode::OK,
                    id,
                    -32602,
                    "Invalid initialization parameters.",
                );
            }
            let version = params["protocolVersion"]
                .as_str()
                .filter(|v| PROTOCOL_VERSIONS.contains(v))
                .unwrap_or(PROTOCOL_VERSIONS[0]);
            success(
                id,
                json!({"protocolVersion":version,"capabilities":{"tools":{"listChanged":false},"resources":{"subscribe":false,"listChanged":false},"prompts":{"listChanged":false}},"serverInfo":{"name":"MoviePilot Desktop","version":env!("CARGO_PKG_VERSION")},"instructions":"Only tools selected in the desktop application are exposed. Action tools use existing application jobs and journals. Check history after interruptions before repeating actions."}),
            )
        }
        "ping" => success(id, json!({})),
        "resources/list" => success(
            id,
            json!({"resources":[{"uri":"moviepilot://dashboard","name":"dashboard","title":"MoviePilot dashboard","description":"Current local dashboard totals and recent jobs.","mimeType":"application/json"}]}),
        ),
        "resources/templates/list" => success(id, json!({"resourceTemplates": []})),
        "prompts/list" => success(
            id,
            json!({"prompts":[{"name":"discover_media","title":"Discover media","description":"Find movie or TV titles through the enabled discovery providers.","arguments":[{"name":"query","description":"Title or person query.","required":true},{"name":"kind","description":"movie or tv.","required":false}]}]}),
        ),
        "prompts/get" => match params["name"].as_str() {
            None => error(StatusCode::OK, id, -32602, "A prompt name is required."),
            Some("discover_media") => {
                let arguments = params["arguments"].as_object();
                let query = arguments
                    .and_then(|values| values.get("query"))
                    .and_then(Value::as_str)
                    .unwrap_or("the requested title");
                let kind = arguments
                    .and_then(|values| values.get("kind"))
                    .and_then(Value::as_str)
                    .unwrap_or("movie or TV");
                success(
                    id,
                    json!({"description":"Discover a title and inspect its metadata before taking any action.","messages":[{"role":"user","content":{"type":"text","text":format!("Find {kind} media matching {query:?}. Use the discovery tools, compare candidates, and return the selected title with its provider and identifier. Do not submit a download until the user confirms the candidate.")}}]}),
                )
            }
            Some(_) => error(StatusCode::OK, id, -32602, "Unknown prompt."),
        },
        "resources/read" => {
            if params["uri"] != "moviepilot://dashboard" {
                error(StatusCode::OK, id, -32602, "Unknown resource URI.")
            } else {
                match engine.dashboard() {
                    Ok(value) => success(
                        id,
                        json!({"contents":[{"uri":"moviepilot://dashboard","mimeType":"application/json","text":serde_json::to_string(&value).unwrap_or_default()}]}),
                    ),
                    Err(app_error) => error(StatusCode::OK, id, -32000, &app_error.message),
                }
            }
        }
        "tools/list" => {
            let mut tools: Vec<_> = crate::tools::catalog()
                .into_iter()
                .filter(|tool| stored.config.tools.contains(&tool.name))
                .collect();
            let compact = parts
                .headers
                .get("x-mcp-schema-mode")
                .and_then(|value| value.to_str().ok())
                .is_some_and(|value| value.trim().eq_ignore_ascii_case("compact"));
            let mut revision = stored.config.revision;
            if compact {
                for tool in &mut tools {
                    if crate::mcp::compact_schema(&mut tool.input_schema).is_err() {
                        return error(
                            StatusCode::OK,
                            id,
                            -32603,
                            "Tool schemas could not be prepared.",
                        );
                    }
                }
                revision.push_str("/compact");
            }
            match crate::mcp::tool_page(&tools, &revision, params.get("cursor")) {
                Ok(page) => success(id, page),
                Err(_) => error(
                    StatusCode::OK,
                    id,
                    -32602,
                    "Reload the tool list from its first page.",
                ),
            }
        }
        "tools/call" => {
            let Some(name) = params["name"].as_str() else {
                return error(StatusCode::OK, id, -32602, "A tool name is required.");
            };
            if !stored.config.tools.iter().any(|allowed| allowed == name) {
                return error(
                    StatusCode::OK,
                    id,
                    -32602,
                    "Unknown or disabled tool. Review tool access in MoviePilot Desktop.",
                );
            }
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            if !args.is_object() {
                return error(
                    StatusCode::OK,
                    id,
                    -32602,
                    "Tool arguments must be an object.",
                );
            }
            let Some(request_key) = request_key(&id) else {
                return error(
                    StatusCode::BAD_REQUEST,
                    Value::Null,
                    -32600,
                    "Invalid JSON-RPC envelope.",
                );
            };
            let cancellation = Arc::new(tokio::sync::Notify::new());
            if !register_cancellation(&engine, &request_key, cancellation.clone()) {
                return StatusCode::SERVICE_UNAVAILABLE.into_response();
            }
            let result = tokio::select! {
                result = engine.call_service_tool(name, &args) => Some(result),
                _ = cancellation.notified() => None,
            };
            unregister_cancellation(&engine, &request_key, &cancellation);
            let Some(result) = result else {
                return StatusCode::ACCEPTED.into_response();
            };
            let (structured, is_error) = match result {
                Ok(data) => (json!({"data":data}), false),
                Err(error) => (json!({"error":error}), true),
            };
            let text = serde_json::to_string(&structured).unwrap_or_default();
            success(
                id,
                json!({"content":[{"type":"text","text":text}],"structuredContent":structured,"isError":is_error}),
            )
        }
        _ => error(StatusCode::OK, id, -32601, "Unknown method."),
    }
}
