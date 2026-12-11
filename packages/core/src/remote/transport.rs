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
    pub(crate) events: Arc<EventHub>,
    pub(crate) api_requests: Arc<Semaphore>,
    pub(crate) event_requests: Arc<Semaphore>,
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
        .merge(routes::routes())
        .layer(from_fn(super::auth::http_authority))
        .with_state(Transport {
            engine,
            port,
            events,
            api_requests: Arc::new(Semaphore::new(16)),
            event_requests: Arc::new(Semaphore::new(8)),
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

pub(super) use super::auth::{api_context_with, api_error, route_api_context, token_equal};
