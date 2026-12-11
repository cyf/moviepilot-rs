//! Bounded adapters for Emby, Plex, and Jellyfin webhook request envelopes.
use super::CallbackInput;
use crate::{service::lock, Engine};
use axum::{
    body::{to_bytes, Body},
    extract::{Request, State},
    http::{header, HeaderMap, Method, StatusCode},
    response::{IntoResponse, Response},
    routing::any,
    Json, Router,
};
use serde_json::{json, Value};
use std::{collections::BTreeMap, net::SocketAddr, sync::Arc, sync::Weak, time::Duration};
use tokio::sync::Semaphore;

const MAX_BODY: usize = 1024 * 1024;
const MAX_QUERY: usize = 32 * 1024;
const MAX_FIELD: usize = 32 * 1024;
const MAX_FIELDS: usize = 64;

#[derive(Clone)]
struct Transport {
    engine: Weak<Engine>,
    address: SocketAddr,
    requests: Arc<Semaphore>,
}

pub(super) fn router(engine: Weak<Engine>, address: SocketAddr) -> Router {
    Router::new()
        .route("/api/v1/webhook/", any(handle))
        .route("/webhook/", any(handle))
        .with_state(Transport {
            engine,
            address,
            requests: Arc::new(Semaphore::new(16)),
        })
}

fn response(status: StatusCode, code: Option<&str>) -> Response {
    let value = code.map_or_else(
        || json!({"success":true}),
        |code| json!({"success":false,"error":code}),
    );
    (status, [(header::CACHE_CONTROL, "no-store")], Json(value)).into_response()
}

fn unauthorized() -> Response {
    response(StatusCode::UNAUTHORIZED, Some("callback_authentication"))
}

fn decode_component(value: &str) -> std::result::Result<String, ()> {
    let mut decoded = Vec::with_capacity(value.len());
    let mut bytes = value.bytes();
    while let Some(byte) = bytes.next() {
        decoded.push(match byte {
            b'+' => b' ',
            b'%' => {
                let high = bytes.next().and_then(|value| (value as char).to_digit(16));
                let low = bytes.next().and_then(|value| (value as char).to_digit(16));
                match (high, low) {
                    (Some(high), Some(low)) => ((high << 4) | low) as u8,
                    _ => return Err(()),
                }
            }
            value => value,
        });
    }
    String::from_utf8(decoded).map_err(|_| ())
}

fn fields(value: &str, limit: usize) -> std::result::Result<Vec<(String, String)>, ()> {
    if value.len() > limit {
        return Err(());
    }
    let mut pairs = Vec::new();
    for field in value.split('&').filter(|field| !field.is_empty()) {
        if pairs.len() >= MAX_FIELDS {
            return Err(());
        }
        let (name, value) = field.split_once('=').unwrap_or((field, ""));
        let name = decode_component(name)?;
        let value = decode_component(value)?;
        if name.is_empty()
            || name.len() > 120
            || name.chars().any(char::is_control)
            || value.len() > MAX_FIELD
        {
            return Err(());
        }
        pairs.push((name, value));
    }
    Ok(pairs)
}

fn unique(pairs: Vec<(String, String)>) -> std::result::Result<BTreeMap<String, String>, ()> {
    let mut values = BTreeMap::new();
    for (key, value) in pairs {
        if values.insert(key, value).is_some() {
            return Err(());
        }
    }
    Ok(values)
}

fn credential(headers: &HeaderMap, pairs: Option<&[(String, String)]>) -> Option<String> {
    // Repeated credentials are rejected even when an otherwise valid header is present.
    if headers.get_all("x-api-key").iter().count() > 1
        || pairs.is_some_and(|pairs| pairs.iter().filter(|(key, _)| key == "token").count() > 1)
    {
        return None;
    }
    if let Some(header) = headers.get("x-api-key") {
        return header.to_str().ok().map(str::to_owned);
    }
    pairs?
        .iter()
        .find(|(key, _)| key == "token")
        .map(|(_, value)| value.clone())
}

async fn rejected(engine: &Engine, token: &str, code: &str) -> Response {
    let _configuration = engine.callback_config_gate.read().await;
    if engine.authorize_media_server_callback(token).is_err() {
        return unauthorized();
    }
    if engine.record_callback_rejection(code).await.is_err() {
        return response(StatusCode::SERVICE_UNAVAILABLE, Some("callback_queue"));
    }
    response(StatusCode::OK, None)
}

async fn handle(State(state): State<Transport>, request: Request<Body>) -> Response {
    let Some(engine) = state.engine.upgrade() else {
        return response(
            StatusCode::SERVICE_UNAVAILABLE,
            Some("callback_unavailable"),
        );
    };
    if !lock(&engine.callback_runtime)
        .is_ok_and(|runtime| runtime.is_running() && runtime.address == Some(state.address))
    {
        return response(
            StatusCode::SERVICE_UNAVAILABLE,
            Some("callback_unavailable"),
        );
    }
    let Ok(_permit) = state.requests.try_acquire() else {
        return response(StatusCode::TOO_MANY_REQUESTS, Some("callback_queue"));
    };
    let (parts, body) = request.into_parts();
    if parts.headers.contains_key(header::ORIGIN) {
        return response(StatusCode::FORBIDDEN, Some("callback_origin"));
    }
    let pairs = fields(parts.uri.query().unwrap_or_default(), MAX_QUERY);
    let Some(token) = credential(&parts.headers, pairs.as_ref().ok().map(Vec::as_slice)) else {
        return unauthorized();
    };
    if engine.authorize_media_server_callback(&token).is_err() {
        return unauthorized();
    }
    if parts.method != Method::POST && parts.method != Method::GET {
        let mut response = response(StatusCode::METHOD_NOT_ALLOWED, Some("callback_method"));
        response.headers_mut().insert(
            header::ALLOW,
            axum::http::HeaderValue::from_static("GET, POST"),
        );
        return response;
    }
    let Ok(mut query) = pairs.and_then(unique) else {
        return rejected(&engine, &token, "callback_payload").await;
    };
    query.remove("token");
    let source = query.remove("source");
    if source.as_ref().is_some_and(|source| {
        source.trim().is_empty() || source.len() > 120 || source.chars().any(char::is_control)
    }) {
        return rejected(&engine, &token, "callback_source").await;
    }
    let bytes = match tokio::time::timeout(Duration::from_secs(10), to_bytes(body, MAX_BODY)).await
    {
        Ok(Ok(bytes)) => bytes,
        _ => return rejected(&engine, &token, "callback_payload").await,
    };
    let (form, body) = match envelope(&parts.headers, &bytes, &parts.method) {
        Ok(decoded) => decoded,
        Err(()) => return rejected(&engine, &token, "callback_payload").await,
    };
    let input = CallbackInput { query, form, body };
    match engine
        .accept_media_server_callback(&token, source, input)
        .await
    {
        Ok(_) => response(StatusCode::OK, None),
        Err(error) if error.code == "callback_authentication" => unauthorized(),
        Err(error) if matches!(error.code.as_str(), "callback_queue" | "callback_busy") => {
            response(StatusCode::SERVICE_UNAVAILABLE, Some("callback_queue"))
        }
        Err(error) if matches!(error.code.as_str(), "callback_payload" | "callback_source") => {
            rejected(&engine, &token, &error.code).await
        }
        Err(_) => response(StatusCode::SERVICE_UNAVAILABLE, Some("callback_queue")),
    }
}

type Envelope = (BTreeMap<String, String>, Option<Value>);

fn envelope(
    headers: &HeaderMap,
    bytes: &[u8],
    method: &Method,
) -> std::result::Result<Envelope, ()> {
    if headers.get_all(header::CONTENT_TYPE).iter().count() > 1 {
        return Err(());
    }
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .map(|value| value.to_str().map_err(|_| ()))
        .transpose()?
        .unwrap_or_default();
    let media_type = content_type.split(';').next().unwrap_or_default().trim();
    if bytes.is_empty() && (method == Method::GET || media_type.is_empty()) {
        return Ok((BTreeMap::new(), None));
    }
    if media_type.eq_ignore_ascii_case("application/x-www-form-urlencoded") {
        let value = std::str::from_utf8(bytes).map_err(|_| ())?;
        return Ok((unique(fields(value, MAX_BODY)?)?, None));
    }
    if media_type.eq_ignore_ascii_case("multipart/form-data") {
        return Ok((multipart(content_type, bytes)?, None));
    }
    if media_type.eq_ignore_ascii_case("application/json") {
        if bytes.len() > MAX_FIELD {
            return Err(());
        }
        let value: Value = serde_json::from_slice(bytes).map_err(|_| ())?;
        if !value.is_object() {
            return Err(());
        }
        return Ok((BTreeMap::new(), Some(value)));
    }
    Err(())
}

fn multipart(
    content_type: &str,
    bytes: &[u8],
) -> std::result::Result<BTreeMap<String, String>, ()> {
    let mut boundaries = content_type.split(';').skip(1).filter_map(|parameter| {
        let (name, value) = parameter.trim().split_once('=')?;
        name.trim()
            .eq_ignore_ascii_case("boundary")
            .then_some(value.trim())
    });
    let boundary = boundaries.next().ok_or(())?.trim_matches('"');
    if boundaries.next().is_some()
        || boundary.is_empty()
        || boundary.len() > 70
        || !boundary
            .bytes()
            .all(|byte| byte.is_ascii_graphic() && byte != b'"')
    {
        return Err(());
    }
    let marker = format!("--{boundary}");
    let separator = format!("\r\n{marker}");
    let mut remaining = bytes.strip_prefix(marker.as_bytes()).ok_or(())?;
    let mut values = BTreeMap::new();
    let mut count = 0;
    loop {
        if let Some(ending) = remaining.strip_prefix(b"--") {
            return if ending.is_empty() || ending == b"\r\n" {
                Ok(values)
            } else {
                Err(())
            };
        }
        remaining = remaining.strip_prefix(b"\r\n").ok_or(())?;
        let header_end = remaining
            .windows(4)
            .position(|window| window == b"\r\n\r\n")
            .ok_or(())?;
        if header_end > 8192 || count >= MAX_FIELDS {
            return Err(());
        }
        count += 1;
        let headers = std::str::from_utf8(&remaining[..header_end]).map_err(|_| ())?;
        let data = &remaining[header_end + 4..];
        let end = data
            .windows(separator.len())
            .position(|window| window == separator.as_bytes())
            .ok_or(())?;
        let value = &data[..end];
        remaining = &data[end + separator.len()..];
        let mut disposition = None;
        for line in headers.split("\r\n") {
            let (name, value) = line.split_once(':').ok_or(())?;
            if name.eq_ignore_ascii_case("content-disposition")
                && disposition.replace(value.trim()).is_some()
            {
                return Err(());
            }
        }
        let disposition = disposition.ok_or(())?;
        let mut parameters = disposition.split(';');
        if !parameters
            .next()
            .is_some_and(|value| value.trim().eq_ignore_ascii_case("form-data"))
        {
            return Err(());
        }
        let mut name = None;
        let mut attachment = false;
        for parameter in parameters {
            let (key, value) = parameter.trim().split_once('=').ok_or(())?;
            let value = value.trim();
            let value = value
                .strip_prefix('"')
                .and_then(|value| value.strip_suffix('"'))
                .unwrap_or(value);
            if key.trim().eq_ignore_ascii_case("name") {
                if name.replace(value).is_some() {
                    return Err(());
                }
            } else if key.trim().eq_ignore_ascii_case("filename") {
                attachment = true;
            }
        }
        let name = name.ok_or(())?;
        // Plex may send a poster file; its binary contents never enter the durable queue.
        if name == "thumb" || name == "poster" || attachment {
            continue;
        }
        if name.is_empty()
            || name.len() > 120
            || name.chars().any(char::is_control)
            || value.len() > MAX_FIELD
        {
            return Err(());
        }
        let value = std::str::from_utf8(value).map_err(|_| ())?.to_owned();
        if values.insert(name.to_owned(), value).is_some() {
            return Err(());
        }
    }
}
