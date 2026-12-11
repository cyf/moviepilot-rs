use super::{api_context_with, api_error, route_api_context, token_equal, Transport};
use crate::notifications::WechatCallback;
use crate::{models::NotificationChannelKind, AppError, Engine, Result};
use axum::{
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::HashMap, sync::Arc};

#[derive(Deserialize)]
pub(super) struct NotificationManage {
    target: String,
    action: String,
    #[serde(default)]
    params: NotificationManageParams,
}

#[derive(Default, Deserialize)]
struct NotificationManageParams {
    source: Option<String>,
    fallback_source: Option<String>,
    refresh_remote: Option<bool>,
    auto_generate_qrcode: Option<bool>,
    receive: Option<bool>,
}

pub(super) async fn manage(
    State(state): State<Transport>,
    headers: HeaderMap,
    Json(request): Json<NotificationManage>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    if !matches!(
        request.target.as_str(),
        "WechatClawBot" | "wechatclawbot" | "wechat_claw_bot" | "微信ClawBot"
    ) {
        return Json(json!({"success": false, "message": "This channel does not support the requested management action.", "data": null})).into_response();
    }
    let params = request.params;
    let source = params
        .fallback_source
        .as_deref()
        .filter(|source| !source.trim().is_empty())
        .or(params
            .source
            .as_deref()
            .filter(|source| !source.trim().is_empty()));
    match engine
        .manage_clawbot_login(
            source,
            &request.action,
            params.refresh_remote.unwrap_or(true),
            params.auto_generate_qrcode.unwrap_or(true),
            params.receive.unwrap_or(false),
        )
        .await
    {
        Ok(data) => {
            Json(json!({"success": true, "message": data["message"], "data": data})).into_response()
        }
        Err(error) => {
            Json(json!({"success": false, "message": error.message, "data": null})).into_response()
        }
    }
}

#[derive(Deserialize)]
pub(super) struct VerifyQuery {
    token: Option<String>,
    source: Option<String>,
    echostr: Option<String>,
    #[serde(flatten)]
    wechat: Option<WechatCallback>,
}

pub(super) fn callback_context(
    state: &Transport,
    headers: &HeaderMap,
    token: Option<&str>,
) -> std::result::Result<(Arc<Engine>, super::super::super::Stored), Box<Response>> {
    match token {
        Some(token)
            if !headers.contains_key("authorization") && !headers.contains_key("x-api-key") =>
        {
            api_context_with(state, headers, |expected| token_equal(token, expected))
        }
        _ => route_api_context(state, headers),
    }
}

pub(super) async fn verify(
    State(state): State<Transport>,
    Query(query): Query<VerifyQuery>,
    headers: HeaderMap,
) -> Response {
    let (engine, _) = match callback_context(&state, &headers, query.token.as_deref()) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    if let Some(challenge) = query.echostr {
        let Some(callback) = query.wechat else {
            return StatusCode::BAD_REQUEST.into_response();
        };
        let Ok(_permit) = state.api_requests.try_acquire() else {
            return StatusCode::TOO_MANY_REQUESTS.into_response();
        };
        return match crate::db::run_blocking(move || {
            engine.verify_wechat_callback(query.source.as_deref(), &callback, &challenge)
        })
        .await
        {
            Ok(plain) => plain.into_response(),
            Err(error) => admitted(Err(error)),
        };
    }
    Json(json!({"status": "OK"})).into_response()
}

#[derive(Deserialize, serde::Serialize)]
pub(super) struct BrowserPush {
    title: Option<String>,
    body: Option<String>,
    icon: Option<String>,
    url: Option<String>,
    data: Option<serde_json::Map<String, Value>>,
}

pub(super) async fn browser_push(
    State(state): State<Transport>,
    headers: HeaderMap,
    Json(input): Json<BrowserPush>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let payload = json!(input);
    let text = [input.title.as_deref(), input.body.as_deref()]
        .into_iter()
        .flatten()
        .filter(|value| !value.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    if text.is_empty() || serde_json::to_vec(&payload).map_or(true, |bytes| bytes.len() > 3600) {
        return api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "validation",
            "Enter a browser notification under 3600 bytes.",
        );
    }
    match crate::db::run_blocking(move || engine.queue_browser_push(payload, text)).await {
        Ok(count) => Json(json!({"success": true, "message": null, "data": {"queued": count}}))
            .into_response(),
        Err(error) => api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &error.code,
            &error.message,
        ),
    }
}

pub(super) fn synology(engine: &Engine, source: Option<&str>, bytes: &[u8]) -> Response {
    let form: HashMap<_, _> = url::form_urlencoded::parse(bytes).into_owned().collect();
    let field = |name| form.get(name).map(String::as_str);
    let result = engine.admit_notification_message(
        source.unwrap_or_default(),
        NotificationChannelKind::SynologyChat,
        field("user_id").unwrap_or_default(),
        None,
        field("token"),
        field("post_id")
            .or_else(|| field("timestamp"))
            .unwrap_or_default(),
        field("text").unwrap_or_default(),
    );
    admitted(result)
}

pub(super) fn voce(engine: &Engine, source: Option<&str>, payload: &Value) -> Response {
    let detail = &payload["detail"];
    if !matches!(detail["type"].as_str(), Some("normal" | "reply"))
        || !matches!(
            detail["content_type"].as_str(),
            Some("text/plain" | "text/markdown")
        )
    {
        return admitted(Ok(()));
    }
    let field = |value: &Value| {
        value
            .as_str()
            .map(str::to_owned)
            .or_else(|| value.as_u64().map(|id| id.to_string()))
    };
    let actor = field(&payload["from_uid"]).unwrap_or_default();
    let group = field(&payload["target"]["gid"]);
    let event = field(&payload["mid"])
        .or_else(|| field(&payload["created_at"]))
        .unwrap_or_default();
    let result = engine.admit_notification_message(
        source.unwrap_or_default(),
        NotificationChannelKind::VoceChat,
        &actor,
        group.as_deref(),
        None,
        &event,
        detail["content"].as_str().unwrap_or_default(),
    );
    admitted(result)
}

pub(super) fn admitted(result: Result<()>) -> Response {
    match result {
        Ok(()) => Json(json!({"success": true, "message": null, "data": null})).into_response(),
        Err(AppError { code, message, .. }) => {
            let status = match code.as_str() {
                "message_forbidden" => StatusCode::FORBIDDEN,
                "message_input" => StatusCode::BAD_REQUEST,
                "message_busy" => StatusCode::TOO_MANY_REQUESTS,
                _ => StatusCode::SERVICE_UNAVAILABLE,
            };
            api_error(status, &code, &message)
        }
    }
}
