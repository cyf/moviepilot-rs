use super::transport::Transport;
use crate::{control::Response as ControlResponse, AppError, Engine};
use axum::{
    extract::Request,
    http::{header, HeaderMap, HeaderValue, StatusCode, Version},
    middleware::Next,
    response::{IntoResponse, Response},
    Json,
};
use sha2::{Digest, Sha256};
use std::sync::Arc;

pub(super) fn token_matches(headers: &HeaderMap, expected: &str) -> bool {
    if headers.get_all("authorization").iter().count() != 1 {
        return false;
    }
    let Some((scheme, token)) = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split_once(' '))
    else {
        return false;
    };
    scheme.eq_ignore_ascii_case("Bearer") && token_equal(token, expected)
}

pub(super) fn token_equal(token: &str, expected: &str) -> bool {
    if token.len() != 64 {
        return false;
    }
    let a = Sha256::digest(token.as_bytes());
    let b = Sha256::digest(expected.as_bytes());
    a.iter().zip(b).fold(0u8, |diff, (a, b)| diff | (a ^ b)) == 0
}
pub(super) fn accepted(headers: &HeaderMap) -> bool {
    let types = headers
        .get_all("accept")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|s| s.split(','))
        .filter_map(|s| {
            let mut parts = s.split(';');
            let media_type = parts.next()?.trim();
            for parameter in parts {
                let (name, value) = parameter.trim().split_once('=')?;
                if name.trim().eq_ignore_ascii_case("q") && !positive_quality(value.trim()) {
                    return None;
                }
            }
            Some(media_type)
        })
        .collect::<Vec<_>>();
    ["application/json", "text/event-stream"]
        .iter()
        .all(|required| {
            types
                .iter()
                .any(|value| value.eq_ignore_ascii_case(required))
        })
}
pub(super) fn positive_quality(value: &str) -> bool {
    let (whole, fractional) = value.split_once('.').unwrap_or((value, ""));
    if fractional.len() > 3 || !fractional.bytes().all(|v| v.is_ascii_digit()) {
        return false;
    }
    match whole {
        "0" => fractional.bytes().any(|v| v != b'0'),
        "1" => fractional.bytes().all(|v| v == b'0'),
        _ => false,
    }
}

pub(super) fn api_error(status: StatusCode, code: &str, message: &str) -> Response {
    (
        status,
        Json(ControlResponse::from_result(Err(AppError::new(
            code, message,
        )))),
    )
        .into_response()
}

pub(super) fn host_address(value: &str) -> Option<(&str, u16)> {
    if value.len() > 255 || value.contains('/') || value.contains('\\') {
        return None;
    }
    let (host, port) = value.rsplit_once(':')?;
    Some((host, port.parse().ok()?))
}

pub(super) async fn http_authority(mut request: Request, next: Next) -> Response {
    if request.version() == Version::HTTP_2 {
        // HTTP/2 carries the target host in :authority, which Hyper puts in the URI.
        let authority = request.uri().authority().and_then(|authority| {
            let value = authority.as_str();
            let mut hosts = request.headers().get_all(header::HOST).iter();
            let host_matches = hosts.next().is_none_or(|host| {
                host.to_str()
                    .is_ok_and(|host| host.eq_ignore_ascii_case(value))
            });
            if value.contains('@') || !host_matches || hosts.next().is_some() {
                return None;
            }
            HeaderValue::from_str(value).ok()
        });
        // Missing or conflicting authority must fail the existing route-specific Host check.
        request.headers_mut().remove(header::HOST);
        if let Some(authority) = authority {
            request.headers_mut().insert(header::HOST, authority);
        }
    }
    next.run(request).await
}

pub(super) fn allowed_host(headers: &HeaderMap, bind_address: &str, port: u16) -> bool {
    if headers.get_all("host").iter().count() != 1 {
        return false;
    }
    let Some(value) = headers.get("host").and_then(|value| value.to_str().ok()) else {
        return false;
    };
    let Some((host, requested_port)) = host_address(value) else {
        return false;
    };
    if requested_port != port {
        return false;
    }
    if matches!(bind_address, "0.0.0.0" | "::") {
        return true;
    }
    let normalized = host.trim_matches(['[', ']']);
    if normalized == bind_address {
        return true;
    }
    matches!(bind_address, "127.0.0.1" | "::1")
        && matches!(normalized, "127.0.0.1" | "localhost" | "::1")
}

pub(super) fn api_context(
    state: &Transport,
    headers: &HeaderMap,
) -> std::result::Result<(Arc<Engine>, crate::mcp::Stored), Box<Response>> {
    api_context_with(state, headers, |token| token_matches(headers, token))
}

pub(super) fn api_context_with(
    state: &Transport,
    headers: &HeaderMap,
    authorized: impl FnOnce(&str) -> bool,
) -> std::result::Result<(Arc<Engine>, crate::mcp::Stored), Box<Response>> {
    let engine = state.engine.upgrade().ok_or_else(|| {
        Box::new(api_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "remote_stopped",
            "The remote MoviePilot server is stopping.",
        ))
    })?;
    if !crate::service::lock(&engine.mcp_runtime)
        .is_ok_and(|runtime| !runtime.stopped && runtime.port == Some(state.port))
    {
        return Err(Box::new(api_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "remote_stopped",
            "The remote MoviePilot server is unavailable.",
        )));
    }
    let stored = engine.stored_mcp().map_err(|_| {
        Box::new(api_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "remote_configuration",
            "The remote server configuration is unavailable.",
        ))
    })?;
    if !stored.config.enabled || stored.config.port != state.port {
        return Err(Box::new(api_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "remote_stopped",
            "Remote API and MCP access is disabled.",
        )));
    }
    if !allowed_host(headers, &stored.config.bind_address, state.port) {
        return Err(Box::new(api_error(
            StatusCode::FORBIDDEN,
            "remote_host",
            "The request Host header does not match the configured server address.",
        )));
    }
    if headers.contains_key("origin") {
        return Err(Box::new(api_error(
            StatusCode::FORBIDDEN,
            "remote_origin",
            "Remote API and MCP requests must be sent by a non-browser client.",
        )));
    }
    let token = engine.mcp_secret(&stored).ok().flatten().ok_or_else(|| {
        Box::new(api_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "remote_credentials",
            "The remote access token is unavailable.",
        ))
    })?;
    if !authorized(&token) {
        return Err(Box::new(
            (
                StatusCode::UNAUTHORIZED,
                [("WWW-Authenticate", "Bearer realm=\"MoviePilot API\"")],
                Json(ControlResponse::from_result(Err(AppError::new(
                    "remote_authentication",
                    "The remote access token is missing or invalid.",
                )))),
            )
                .into_response(),
        ));
    }
    Ok((engine, stored))
}

pub(super) fn json_content_type(headers: &HeaderMap) -> bool {
    headers.get_all("content-type").iter().count() == 1
        && headers
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| {
                value
                    .split(';')
                    .next()
                    .unwrap_or_default()
                    .trim()
                    .eq_ignore_ascii_case("application/json")
            })
}

pub(super) fn route_api_context(
    state: &Transport,
    headers: &HeaderMap,
) -> std::result::Result<(Arc<Engine>, crate::mcp::Stored), Box<Response>> {
    if headers.contains_key(header::AUTHORIZATION)
        || headers.get_all("x-api-key").iter().count() != 1
    {
        return api_context(state, headers);
    }
    let mut headers = headers.clone();
    if let Some(token) = headers
        .get("x-api-key")
        .and_then(|value| value.to_str().ok())
        .filter(|token| token.len() == 64)
    {
        if let Ok(mut value) = HeaderValue::from_str(&format!("Bearer {token}")) {
            value.set_sensitive(true);
            headers.insert(header::AUTHORIZATION, value);
        }
    }
    api_context(state, &headers)
}
