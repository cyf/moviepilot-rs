use super::{
    auth::{api_error, forbidden, json_content_type, rest_context},
    transport::Transport,
};
use crate::{
    control::{EventPage, Response as ControlResponse},
    remote::RemoteStatus,
    AppError,
};
use axum::{
    body::{to_bytes, Body},
    extract::{Request, State},
    http::{Method, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde_json::{json, Value};
use std::time::Duration;

pub(super) async fn handle_openapi(
    State(state): State<Transport>,
    request: Request<Body>,
) -> Response {
    let (parts, _) = request.into_parts();
    if parts.method != Method::GET {
        return api_error(
            StatusCode::METHOD_NOT_ALLOWED,
            "remote_method",
            "Use GET for the OpenAPI contract.",
        );
    }
    if let Err(response) = rest_context(&state, &parts.headers).await {
        return *response;
    }
    (
        StatusCode::OK,
        [("Content-Type", "application/yaml; charset=utf-8")],
        include_str!("../../assets/openapi.yaml"),
    )
        .into_response()
}

pub(super) async fn handle_api_status(
    State(state): State<Transport>,
    request: Request<Body>,
) -> Response {
    let (parts, _) = request.into_parts();
    if !matches!(parts.method, Method::GET | Method::POST) {
        return api_error(
            StatusCode::METHOD_NOT_ALLOWED,
            "remote_method",
            "Use GET or POST for remote server status.",
        );
    }
    if let Err(response) = rest_context(&state, &parts.headers).await {
        return *response;
    }
    Json(ControlResponse::from_result(Ok(json!(RemoteStatus {
        state: "running".into(),
        version: env!("CARGO_PKG_VERSION").into(),
        instance: state.events.instance().into(),
    }))))
    .into_response()
}

pub(super) async fn handle_api_operations(
    State(state): State<Transport>,
    request: Request<Body>,
) -> Response {
    let (parts, _) = request.into_parts();
    if parts.method != Method::GET {
        return api_error(
            StatusCode::METHOD_NOT_ALLOWED,
            "remote_method",
            "Use GET for the remote operation catalog.",
        );
    }
    let (_, principal) = match rest_context(&state, &parts.headers).await {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let operations: Vec<_> = crate::operations::catalog()
        .iter()
        .filter(|operation| principal.permits_operation(&operation.name))
        .collect();
    Json(ControlResponse::from_result(Ok(json!({
        "total": operations.len(),
        "operations": operations,
    }))))
    .into_response()
}

pub(super) async fn handle_api_events(
    State(state): State<Transport>,
    request: Request<Body>,
) -> Response {
    let (parts, body) = request.into_parts();
    if parts.method != Method::POST {
        return api_error(
            StatusCode::METHOD_NOT_ALLOWED,
            "remote_method",
            "Use POST for remote event polling.",
        );
    }
    let (_, principal) = match rest_context(&state, &parts.headers).await {
        Ok(context) => context,
        Err(response) => return *response,
    };
    if principal.token.access != crate::accounts::Access::Desktop {
        return forbidden();
    }
    if parts.uri.query().is_some() || !json_content_type(&parts.headers) {
        return api_error(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "remote_content_type",
            "Send an uncompressed application/json event request with no query.",
        );
    }
    let Ok(_permit) = state.event_requests.try_acquire() else {
        return api_error(
            StatusCode::TOO_MANY_REQUESTS,
            "remote_busy",
            "Too many remote event polls are running.",
        );
    };
    let bytes = match tokio::time::timeout(Duration::from_secs(5), to_bytes(body, 4096)).await {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(_)) => {
            return api_error(
                StatusCode::PAYLOAD_TOO_LARGE,
                "remote_input_limit",
                "Remote event requests are limited to 4 KiB.",
            )
        }
        Err(_) => {
            return api_error(
                StatusCode::REQUEST_TIMEOUT,
                "remote_timeout",
                "The remote event request did not arrive in time.",
            )
        }
    };
    let value: Value = match serde_json::from_slice::<Value>(&bytes) {
        Ok(value) if value.is_object() => value,
        _ => {
            return api_error(
                StatusCode::BAD_REQUEST,
                "remote_arguments",
                "Provide a JSON object with an optional cursor and wait_seconds.",
            )
        }
    };
    let cursor = value.get("cursor").and_then(Value::as_str);
    let wait_seconds = value
        .get("wait_seconds")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    if value.as_object().is_none_or(|object| {
        object
            .keys()
            .any(|key| key != "cursor" && key != "wait_seconds")
    }) || cursor.is_some_and(|cursor| cursor.len() > 128)
        || wait_seconds > 25
        || value
            .get("cursor")
            .is_some_and(|value| !value.is_null() && !value.is_string())
    {
        return api_error(
            StatusCode::BAD_REQUEST,
            "remote_arguments",
            "Event polling supports an optional cursor up to 128 characters and wait_seconds from 0 to 25.",
        );
    }
    let result = state
        .events
        .poll(cursor, wait_seconds as u32)
        .await
        .and_then(|page: EventPage| Ok(serde_json::to_value(page)?));
    Json(ControlResponse::from_result(result)).into_response()
}

pub(super) async fn handle_api(State(state): State<Transport>, request: Request<Body>) -> Response {
    let (parts, body) = request.into_parts();
    if parts.method != Method::POST {
        return api_error(
            StatusCode::METHOD_NOT_ALLOWED,
            "remote_method",
            "Use POST for remote application commands.",
        );
    }
    let (engine, principal) = match rest_context(&state, &parts.headers).await {
        Ok(context) => context,
        Err(response) => return *response,
    };
    if parts.uri.query().is_some() || !json_content_type(&parts.headers) {
        return api_error(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "remote_content_type",
            "Send an uncompressed application/json command with no query.",
        );
    }
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return api_error(
            StatusCode::TOO_MANY_REQUESTS,
            "remote_busy",
            "Too many remote commands are running.",
        );
    };
    let bytes = match tokio::time::timeout(
        Duration::from_secs(5),
        to_bytes(body, crate::control::MAX_REQUEST_BYTES),
    )
    .await
    {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(_)) => {
            return api_error(
                StatusCode::PAYLOAD_TOO_LARGE,
                "remote_input_limit",
                "The command exceeds the 16 MiB remote input limit.",
            )
        }
        Err(_) => {
            return api_error(
                StatusCode::REQUEST_TIMEOUT,
                "remote_timeout",
                "The remote command body did not arrive in time.",
            )
        }
    };
    let result = async {
        let request: Value = serde_json::from_slice(&bytes).map_err(|_| {
            AppError::new(
                "remote_arguments",
                "Provide one JSON command object with type and optional args.",
            )
        })?;
        let object = request
            .as_object()
            .ok_or_else(|| AppError::new("remote_arguments", "Provide one JSON command object."))?;
        if object.keys().any(|key| key != "type" && key != "args") {
            return Err(AppError::new(
                "remote_arguments",
                "Only type and args are accepted in a remote command.",
            ));
        }
        let name = request["type"]
            .as_str()
            .ok_or_else(|| AppError::new("remote_arguments", "A command type is required."))?;
        if !principal.permits_operation(name) {
            return Err(AppError::new(
                "forbidden",
                "The account or token lacks permission for this operation.",
            ));
        }
        let args = request.get("args").cloned().unwrap_or_else(|| json!({}));
        let command = crate::operations::deserialize(name, &args)?;
        engine.execute(command).await
    }
    .await;
    if result
        .as_ref()
        .is_err_and(|error| error.code == "forbidden")
    {
        return forbidden();
    }
    let response = ControlResponse::from_result(result);
    match serde_json::to_vec(&response) {
        Ok(bytes) if bytes.len() <= crate::control::MAX_RESPONSE_BYTES => (
            StatusCode::OK,
            [("Content-Type", "application/json")],
            bytes,
        )
            .into_response(),
        _ => api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "remote_output_limit",
            "The result exceeds the 16 MiB remote output limit. Narrow the query or page.",
        ),
    }
}
