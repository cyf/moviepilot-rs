use super::{api_context_with, api_error, route_api_context, token_equal, Transport};
use crate::{db::run_blocking, sites::cookiecloud::LOCAL_UPLOAD_LIMIT, AppError};
use axum::{
    body::{to_bytes, Body},
    extract::{Path, Request, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use flate2::read::GzDecoder;
use serde::Deserialize;
use serde_json::json;
use std::{io::Read, time::Duration};

#[derive(Deserialize)]
struct Upload {
    uuid: String,
    encrypted: String,
}

#[derive(Deserialize)]
struct Password {
    password: String,
}

fn extension_origin(headers: &HeaderMap) -> Option<HeaderValue> {
    if headers.get_all(header::ORIGIN).iter().count() != 1 {
        return None;
    }
    let origin = headers.get(header::ORIGIN)?;
    let url = url::Url::parse(origin.to_str().ok()?).ok()?;
    (matches!(url.scheme(), "chrome-extension" | "moz-extension")
        && url.host_str().is_some()
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
        && matches!(url.path(), "" | "/"))
    .then(|| origin.clone())
}

fn cors(mut response: Response, origin: Option<HeaderValue>) -> Response {
    if let Some(origin) = origin {
        response
            .headers_mut()
            .insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin);
        response
            .headers_mut()
            .insert(header::VARY, HeaderValue::from_static("Origin"));
    }
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

pub(super) async fn preflight(State(state): State<Transport>, mut headers: HeaderMap) -> Response {
    let Some(origin) = extension_origin(&headers) else {
        return StatusCode::FORBIDDEN.into_response();
    };
    headers.remove(header::ORIGIN);
    let (engine, _) = match api_context_with(&state, &headers, |_| true) {
        Ok(value) => value,
        Err(error) => return *error,
    };
    if !engine
        .local_cookiecloud_enabled(state.port)
        .unwrap_or(false)
    {
        return StatusCode::NOT_FOUND.into_response();
    }
    cors(
        (
            StatusCode::NO_CONTENT,
            [
                (header::ACCESS_CONTROL_ALLOW_METHODS, "GET, POST, OPTIONS"),
                (
                    header::ACCESS_CONTROL_ALLOW_HEADERS,
                    "authorization, content-type, content-encoding, x-api-key, x-cookiecloud-auth",
                ),
            ],
        )
            .into_response(),
        Some(origin),
    )
}

pub(super) async fn root(State(state): State<Transport>, headers: HeaderMap) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(value) => value,
        Err(error) => return *error,
    };
    match engine.local_cookiecloud_enabled(state.port) {
        Ok(true) => "MoviePilot CookieCloud".into_response(),
        Ok(false) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => failure(error),
    }
}

pub(super) async fn upload(State(state): State<Transport>, request: Request<Body>) -> Response {
    let (mut parts, body) = request.into_parts();
    let origin = extension_origin(&parts.headers);
    if origin.is_some() {
        parts.headers.remove(header::ORIGIN);
    }
    let context = if parts.headers.contains_key("x-cookiecloud-auth") {
        api_context_with(&state, &parts.headers, |expected| {
            parts.headers.get_all("x-cookiecloud-auth").iter().count() == 1
                && parts
                    .headers
                    .get("x-cookiecloud-auth")
                    .and_then(|header| header.to_str().ok())
                    .is_some_and(|provided| token_equal(provided, expected))
        })
    } else {
        route_api_context(&state, &parts.headers)
    };
    let (engine, _) = match context {
        Ok(value) => value,
        Err(error) => return cors(*error, origin),
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return cors(StatusCode::TOO_MANY_REQUESTS.into_response(), origin);
    };
    let limit = LOCAL_UPLOAD_LIMIT + 1024;
    let bytes = match tokio::time::timeout(Duration::from_secs(10), to_bytes(body, limit)).await {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(_)) => return cors(StatusCode::PAYLOAD_TOO_LARGE.into_response(), origin),
        Err(_) => return cors(StatusCode::REQUEST_TIMEOUT.into_response(), origin),
    };
    let gzip = parts
        .headers
        .get(header::CONTENT_ENCODING)
        .is_some_and(|value| value.as_bytes().eq_ignore_ascii_case(b"gzip"));
    let port = state.port;
    let stored = run_blocking(move || {
        let decoded;
        let payload = if gzip {
            let mut output = Vec::new();
            GzDecoder::new(bytes.as_ref())
                .take((limit + 1) as u64)
                .read_to_end(&mut output)?;
            if output.len() > limit {
                return Err(AppError::new(
                    "cookiecloud_limit",
                    "The CookieCloud upload is too large.",
                ));
            }
            decoded = output;
            decoded.as_slice()
        } else {
            bytes.as_ref()
        };
        let upload: Upload = serde_json::from_slice(payload)
            .map_err(|_| AppError::new("validation", "Send an encrypted CookieCloud snapshot."))?;
        engine.store_local_cookiecloud(port, &upload.uuid, upload.encrypted)
    })
    .await;
    let response = match stored {
        Ok(()) => Json(json!({"action": "done"})).into_response(),
        Err(error) => failure(error),
    };
    cors(response, origin)
}

pub(super) async fn read(
    State(state): State<Transport>,
    Path(key): Path<String>,
    request: Request<Body>,
) -> Response {
    let (mut parts, body) = request.into_parts();
    let origin = extension_origin(&parts.headers);
    if origin.is_some() {
        parts.headers.remove(header::ORIGIN);
    }
    let (engine, _) = match route_api_context(&state, &parts.headers) {
        Ok(value) => value,
        Err(error) => return cors(*error, origin),
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return cors(StatusCode::TOO_MANY_REQUESTS.into_response(), origin);
    };
    let bytes = match tokio::time::timeout(Duration::from_secs(5), to_bytes(body, 8 * 1024)).await {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(_)) => return cors(StatusCode::PAYLOAD_TOO_LARGE.into_response(), origin),
        Err(_) => return cors(StatusCode::REQUEST_TIMEOUT.into_response(), origin),
    };
    let password = if bytes.is_empty() {
        None
    } else {
        match serde_json::from_slice::<Option<Password>>(&bytes) {
            Ok(password) => password.map(|password| password.password),
            Err(_) => return cors(StatusCode::BAD_REQUEST.into_response(), origin),
        }
    };
    let port = state.port;
    let response =
        match run_blocking(move || engine.read_local_cookiecloud(port, &key, password.as_deref()))
            .await
        {
            Ok(snapshot) => Json(snapshot).into_response(),
            Err(error) => failure(error),
        };
    cors(response, origin)
}

fn failure(error: AppError) -> Response {
    let status = match error.code.as_str() {
        "not_found" => StatusCode::NOT_FOUND,
        "cookiecloud_limit" => StatusCode::PAYLOAD_TOO_LARGE,
        _ => StatusCode::BAD_REQUEST,
    };
    api_error(status, &error.code, &error.message)
}
