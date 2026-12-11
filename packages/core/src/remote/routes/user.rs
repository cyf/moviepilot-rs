use super::{api_error, route_api_context, Transport};
use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde_json::{json, Value};

const PREFERENCES: &str = "compat_user_preferences";

fn preference(key: &str) -> bool {
    matches!(
        key,
        "Dashboard"
            | "DashboardOrder"
            | "DashboardGridLayout"
            | "DashboardGridLayoutMobile"
            | "DashboardGridLayoutTablet"
            | "MP_DISCOVER_TAB_ORDER"
            | "Recommend"
            | "SubscribeMovieOrder"
            | "SubscribeTvOrder"
            | "SubscribeMusicOrder"
    )
}

pub(super) async fn current(State(state): State<Transport>, headers: HeaderMap) -> Response {
    if let Err(response) = route_api_context(&state, &headers) {
        return *response;
    }
    Json(json!({"id": 1, "name": "MoviePilot", "email": null, "is_active": true, "is_superuser": true, "avatar": null, "is_otp": false,
        "permissions": {"discovery": true, "search": true, "subscribe": true, "manage": true, "admin": true}, "settings": {}})).into_response()
}

pub(super) async fn read(
    State(state): State<Transport>,
    headers: HeaderMap,
    Path(key): Path<String>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let value = if preference(&key) {
        crate::db::run_blocking(move || engine.db.get::<Value>(PREFERENCES, &key)).await
    } else {
        Ok(None)
    };
    match value {
        Ok(value) => Json(json!({"success": true, "data": {"value": value}})).into_response(),
        Err(error) => api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &error.code,
            &error.message,
        ),
    }
}

pub(super) async fn save(
    State(state): State<Transport>,
    headers: HeaderMap,
    Path(key): Path<String>,
    Json(value): Json<Value>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    if !preference(&key) {
        return StatusCode::NOT_FOUND.into_response();
    }
    if serde_json::to_vec(&value).map_or(true, |bytes| bytes.len() > 65536) {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    }
    match crate::db::run_blocking(move || engine.db.put(PREFERENCES, &key, &value)).await {
        Ok(()) => Json(json!({"success": true, "data": null})).into_response(),
        Err(error) => api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &error.code,
            &error.message,
        ),
    }
}
