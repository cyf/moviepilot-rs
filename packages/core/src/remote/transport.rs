#[path = "routes/mod.rs"]
mod routes;

use crate::{control::events::EventHub, Engine};
use axum::{
    middleware::from_fn,
    routing::{any, get, post},
    Router,
};
use std::{
    sync::{Arc, Weak},
    time::Duration,
};
use tokio::sync::Semaphore;

#[derive(Clone)]
pub(crate) struct Transport {
    pub(crate) engine: Weak<Engine>,
    pub(crate) port: u16,
    pub(crate) published_port: Option<u16>,
    pub(crate) events: Arc<EventHub>,
    pub(crate) api_requests: Arc<Semaphore>,
    pub(crate) event_requests: Arc<Semaphore>,
    pub(crate) login_requests: Arc<Semaphore>,
    pub(crate) login_names: moka::sync::Cache<String, Arc<Semaphore>>,
    pub(crate) web_attachments: moka::sync::Cache<String, routes::web_agent::Attachment>,
    pub(crate) search_recommendation:
        Arc<tokio::sync::Mutex<Option<routes::search_recommendation::Recommendation>>>,
}

pub(crate) fn router(engine: Weak<Engine>, port: u16, events: Arc<EventHub>) -> Router {
    Router::new()
        .route("/mcp", any(super::mcp::handle_mcp))
        .route("/api/v1/mcp", any(super::mcp::handle_mcp))
        .route("/api", any(super::api::handle_api))
        .route("/api/v1", any(super::api::handle_api))
        .route(
            "/api/status",
            get(super::api::handle_api_status).post(super::api::handle_api_status),
        )
        .route(
            "/api/v1/status",
            get(super::api::handle_api_status).post(super::api::handle_api_status),
        )
        .route("/api/v1/openapi.yaml", get(super::api::handle_openapi))
        .route("/api/operations", get(super::api::handle_api_operations))
        .route("/api/v1/operations", get(super::api::handle_api_operations))
        .route("/api/events", post(super::api::handle_api_events))
        .route("/api/v1/events", post(super::api::handle_api_events))
        .route("/api/v1/auth/login", post(super::accounts::login))
        .route(
            "/api/v1/auth/session",
            get(super::accounts::session).delete(super::accounts::logout),
        )
        .route(
            "/api/v1/accounts",
            get(super::accounts::list).post(super::accounts::create),
        )
        .route(
            "/api/v1/accounts/{id}",
            axum::routing::patch(super::accounts::set_access),
        )
        .route(
            "/api/v1/auth/tokens",
            get(super::accounts::list_tokens).post(super::accounts::issue_token),
        )
        .route(
            "/api/v1/auth/tokens/{id}",
            axum::routing::delete(super::accounts::revoke_token),
        )
        .merge(routes::routes())
        .layer(from_fn(super::auth::http_authority))
        .with_state(Transport {
            engine,
            port,
            published_port: std::env::var("MOVIEPILOT_HTTP_PUBLISHED_PORT")
                .ok()
                .and_then(|value| value.parse().ok())
                .filter(|port| *port != 0),
            events,
            api_requests: Arc::new(Semaphore::new(16)),
            event_requests: Arc::new(Semaphore::new(8)),
            login_requests: Arc::new(Semaphore::new(4)),
            login_names: moka::sync::Cache::builder()
                .max_capacity(1024)
                .time_to_idle(Duration::from_secs(120))
                .build(),
            web_attachments: moka::sync::Cache::builder()
                .max_capacity(64 * 1024 * 1024)
                .time_to_live(Duration::from_secs(3600))
                .weigher(|_, attachment: &routes::web_agent::Attachment| {
                    attachment.bytes.len() as u32
                })
                .build(),
            search_recommendation: Arc::new(tokio::sync::Mutex::new(None)),
        })
}

pub(super) use super::auth::{
    api_error, header_token, route_api_context, route_api_token, server_context,
};
