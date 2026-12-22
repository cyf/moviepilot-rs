use super::transport::Transport;
use crate::accounts::{Access, Accounts, Principal, Role};
use crate::{control::Response as ControlResponse, AppError, Engine};
use axum::{
    extract::Request,
    http::{header, HeaderMap, HeaderValue, StatusCode, Version},
    middleware::Next,
    response::{IntoResponse, Response},
    Json,
};
use std::sync::Arc;

pub(super) fn bearer(headers: &HeaderMap) -> Option<&str> {
    if headers.get_all("authorization").iter().count() != 1 {
        return None;
    }
    let (scheme, token) = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split_once(' '))?;
    scheme.eq_ignore_ascii_case("Bearer").then_some(token)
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

pub(super) fn allowed_host(
    headers: &HeaderMap,
    bind_address: &str,
    port: u16,
    published_port: Option<u16>,
) -> bool {
    if headers.get_all("host").iter().count() != 1 {
        return false;
    }
    let Some(value) = headers.get("host").and_then(|value| value.to_str().ok()) else {
        return false;
    };
    let Some((host, requested_port)) = host_address(value) else {
        return false;
    };
    if requested_port != port && published_port != Some(requested_port) {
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

pub(super) fn server_context(
    state: &Transport,
    headers: &HeaderMap,
) -> std::result::Result<(Arc<Engine>, crate::mcp::Stored), Box<Response>> {
    let engine = state.engine.upgrade().ok_or_else(|| {
        Box::new(api_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "remote_stopped",
            "The remote MoviePilot server is stopping.",
        ))
    })?;
    if !crate::service::lock(&engine.mcp_runtime)
        .is_ok_and(|runtime| !runtime.stopped && runtime.address == Some(state.address))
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
    if !stored.config.enabled || stored.config.socket_address().ok() != Some(state.address) {
        return Err(Box::new(api_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "remote_stopped",
            "Remote API and MCP access is disabled.",
        )));
    }
    if !allowed_host(
        headers,
        &stored.config.bind_address,
        state.address.port(),
        state.published_port,
    ) {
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
    Ok((engine, stored))
}

pub(super) fn unauthorized() -> Response {
    (
        StatusCode::UNAUTHORIZED,
        [("WWW-Authenticate", "Bearer realm=\"MoviePilot\"")],
        Json(ControlResponse::from_result(Err(AppError::new(
            "remote_authentication",
            "The remote access token is missing, expired or invalid.",
        )))),
    )
        .into_response()
}

pub(super) async fn account_context(
    state: &Transport,
    headers: &HeaderMap,
) -> std::result::Result<(Arc<Engine>, Principal), Box<Response>> {
    let (engine, _) = server_context(state, headers)?;
    let token = bearer(headers).ok_or_else(|| Box::new(unauthorized()))?;
    let worker = engine.clone();
    let token = zeroize::Zeroizing::new(token.to_owned());
    let principal =
        crate::db::run_blocking(move || Accounts::new(&worker.db).authorize_token(&token))
            .await
            .map_err(|_| Box::new(unauthorized()))?;
    Ok((engine, principal))
}

pub(super) async fn rest_context(
    state: &Transport,
    headers: &HeaderMap,
) -> std::result::Result<(Arc<Engine>, Principal), Box<Response>> {
    let (engine, principal) = account_context(state, headers).await?;
    if matches!(principal.token.access, Access::Mcp { .. }) {
        return Err(Box::new(forbidden()));
    }
    Ok((engine, principal))
}

pub(super) fn forbidden() -> Response {
    api_error(
        StatusCode::FORBIDDEN,
        "forbidden",
        "The account or token lacks permission for this operation.",
    )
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
    route_api_identity(state, headers).map(|(engine, stored, _)| (engine, stored))
}

pub(super) fn route_api_identity(
    state: &Transport,
    headers: &HeaderMap,
) -> std::result::Result<(Arc<Engine>, crate::mcp::Stored, Principal), Box<Response>> {
    let token = if headers.contains_key(header::AUTHORIZATION) {
        bearer(headers)
    } else {
        header_token(headers, "x-api-key")
    };
    compatibility_context(state, headers, token)
}

pub(super) fn header_token<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    (headers.get_all(name).iter().count() == 1)
        .then(|| headers.get(name)?.to_str().ok())
        .flatten()
}

pub(super) fn route_api_token(
    state: &Transport,
    headers: &HeaderMap,
    token: Option<&str>,
) -> std::result::Result<(Arc<Engine>, crate::mcp::Stored), Box<Response>> {
    compatibility_context(state, headers, token).map(|(engine, stored, _)| (engine, stored))
}

fn compatibility_context(
    state: &Transport,
    headers: &HeaderMap,
    token: Option<&str>,
) -> std::result::Result<(Arc<Engine>, crate::mcp::Stored, Principal), Box<Response>> {
    let (engine, stored) = server_context(state, headers)?;
    let token = token.ok_or_else(|| Box::new(unauthorized()))?;
    let principal = Accounts::new(&engine.db)
        .authorize_token(token)
        .map_err(|_| Box::new(unauthorized()))?;
    let has_scope = matches!(&principal.token.access, Access::Rest { operations } if operations.contains("compatibility_api"));
    if !has_scope || !matches!(principal.account.role, Role::SuperAdmin | Role::Admin) {
        return Err(Box::new(forbidden()));
    }
    Ok((engine, stored, principal))
}
