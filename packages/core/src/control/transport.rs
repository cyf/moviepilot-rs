//! Private HTTP listener for media-server and workflow webhook ingress.

use super::{Phase, RuntimeLease};
use crate::{AppError, Engine};
use axum::{
    body::{to_bytes, Body},
    extract::{Request, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response as HttpResponse},
    routing::any,
    Json, Router,
};
use serde_json::Value;
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio::sync::Semaphore;

#[derive(Clone)]
struct Transport {
    engine: Arc<Engine>,
    port: u16,
    requests: Arc<Semaphore>,
    _lease: RuntimeLease,
    accepting: Arc<AtomicBool>,
    phase: tokio::sync::watch::Receiver<Phase>,
}

pub(super) fn router(
    engine: Arc<Engine>,
    port: u16,
    lease: RuntimeLease,
    accepting: Arc<AtomicBool>,
    phase: tokio::sync::watch::Receiver<Phase>,
) -> Router {
    Router::new()
        .route("/webhooks/{id}", any(handle))
        .with_state(Transport {
            engine,
            port,
            requests: Arc::new(Semaphore::new(16)),
            _lease: lease,
            accepting,
            phase,
        })
}

fn error(status: StatusCode, code: &str, message: &str) -> HttpResponse {
    (
        status,
        Json(super::Response::from_result(Err(AppError::new(
            code, message,
        )))),
    )
        .into_response()
}

fn bearer(headers: &HeaderMap) -> Option<&str> {
    if headers.get_all("authorization").iter().count() != 1 {
        return None;
    }
    headers
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split_once(' '))
        .filter(|(scheme, token)| scheme.eq_ignore_ascii_case("Bearer") && !token.is_empty())
        .map(|(_, token)| token)
}

async fn handle(State(state): State<Transport>, request: Request<Body>) -> HttpResponse {
    if *state.phase.borrow() != Phase::Ready {
        return error(
            StatusCode::SERVICE_UNAVAILABLE,
            "setup_required",
            "The daemon is not ready to accept webhook deliveries.",
        );
    }
    if !state.accepting.load(Ordering::Acquire) {
        return error(
            StatusCode::SERVICE_UNAVAILABLE,
            "control_stopped",
            "The local webhook listener is shutting down.",
        );
    }
    let host = format!("127.0.0.1:{}", state.port);
    let headers = request.headers().clone();
    if headers.get_all("host").iter().count() != 1
        || headers.get("host").and_then(|value| value.to_str().ok()) != Some(host.as_str())
        || headers.contains_key("origin")
    {
        return error(
            StatusCode::FORBIDDEN,
            "control_origin",
            "Local webhooks accept non-browser requests to their loopback address only.",
        );
    }
    let webhook_id = request
        .uri()
        .path()
        .strip_prefix("/webhooks/")
        .filter(|id| !id.is_empty() && !id.contains('/'))
        .map(str::to_owned);
    let Some(webhook_id) = webhook_id else {
        return error(
            StatusCode::NOT_FOUND,
            "webhook_not_found",
            "Use /webhooks/{id} for webhook deliveries.",
        );
    };
    let Ok(_permit) = state.requests.try_acquire() else {
        return error(
            StatusCode::TOO_MANY_REQUESTS,
            "webhook_busy",
            "Too many webhook deliveries are running.",
        );
    };
    if request.uri().query().is_some() || headers.contains_key("content-encoding") {
        return error(
            StatusCode::BAD_REQUEST,
            "webhook_arguments",
            "Send uncompressed JSON with a bearer token; query parameters are not accepted.",
        );
    }
    if request.method() != axum::http::Method::POST {
        return error(
            StatusCode::METHOD_NOT_ALLOWED,
            "webhook_method",
            "Use POST for webhook deliveries.",
        );
    }
    let Some(token) = bearer(&headers).map(str::to_owned) else {
        return error(
            StatusCode::UNAUTHORIZED,
            "webhook_authentication",
            "A webhook bearer token is required.",
        );
    };
    if headers.get_all("content-type").iter().count() != 1
        || headers
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .is_none_or(|value| {
                !value
                    .split(';')
                    .next()
                    .unwrap_or_default()
                    .trim()
                    .eq_ignore_ascii_case("application/json")
            })
    {
        return error(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "webhook_content_type",
            "Webhook deliveries must use application/json.",
        );
    }
    if headers.get_all("idempotency-key").iter().count() > 1
        || headers.get_all("x-webhook-request-id").iter().count() > 1
        || (headers.contains_key("idempotency-key") && headers.contains_key("x-webhook-request-id"))
    {
        return error(
            StatusCode::BAD_REQUEST,
            "webhook_arguments",
            "Provide one Idempotency-Key or X-Webhook-Request-Id header.",
        );
    }
    let request_id = headers
        .get("idempotency-key")
        .or_else(|| headers.get("x-webhook-request-id"))
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    if request_id.is_none()
        && (headers.contains_key("idempotency-key") || headers.contains_key("x-webhook-request-id"))
    {
        return error(
            StatusCode::BAD_REQUEST,
            "webhook_arguments",
            "Request IDs must contain visible ASCII characters.",
        );
    }
    let bytes = match tokio::time::timeout(
        Duration::from_secs(5),
        to_bytes(request.into_body(), crate::webhooks::MAX_PAYLOAD_BYTES),
    )
    .await
    {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(_)) => {
            return error(
                StatusCode::PAYLOAD_TOO_LARGE,
                "webhook_input_limit",
                "Webhook payloads are limited to 32 KiB.",
            )
        }
        Err(_) => {
            return error(
                StatusCode::REQUEST_TIMEOUT,
                "webhook_input_timeout",
                "The webhook body did not arrive in time.",
            )
        }
    };
    let payload = match serde_json::from_slice::<Value>(&bytes) {
        Ok(payload) => payload,
        Err(_) => {
            return error(
                StatusCode::BAD_REQUEST,
                "webhook_arguments",
                "Webhook payload must be a JSON value.",
            )
        }
    };
    if !state.accepting.load(Ordering::Acquire) {
        return error(
            StatusCode::SERVICE_UNAVAILABLE,
            "control_stopped",
            "The local webhook listener is shutting down.",
        );
    }
    let result = state
        .engine
        .receive_webhook(&webhook_id, &token, request_id.as_deref(), payload);
    match result {
        Ok(receipt) => (
            StatusCode::OK,
            Json(super::Response::from_result(Ok(serde_json::to_value(
                receipt,
            )
            .unwrap_or(Value::Null)))),
        )
            .into_response(),
        Err(error) => (
            match error.code.as_str() {
                "webhook_authentication" => StatusCode::UNAUTHORIZED,
                "webhook_disabled" | "webhook_workflow" | "webhook_conflict" => {
                    StatusCode::CONFLICT
                }
                "webhook_validation" => StatusCode::BAD_REQUEST,
                "webhook_busy" => StatusCode::TOO_MANY_REQUESTS,
                _ => StatusCode::INTERNAL_SERVER_ERROR,
            },
            Json(super::Response::from_result(Err(error))),
        )
            .into_response(),
    }
}
