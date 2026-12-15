use super::{api_error, Transport};
use crate::{accounts::Role, remote::auth::route_api_identity};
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
    let (_, _, principal) = match route_api_identity(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let account = principal.account;
    let super_admin = account.role == Role::SuperAdmin;
    Json(json!({"id": account.id, "name": account.username, "email": null, "is_active": account.enabled, "is_superuser": super_admin, "avatar": null, "is_otp": false,
        "permissions": {"discovery": true, "search": true, "subscribe": true, "manage": true, "admin": super_admin}, "settings": {}})).into_response()
}

pub(super) async fn read(
    State(state): State<Transport>,
    headers: HeaderMap,
    Path(key): Path<String>,
) -> Response {
    let (engine, _, principal) = match route_api_identity(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let value = if preference(&key) {
        let key = format!("{}/{key}", principal.account.id);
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
    let (engine, _, principal) = match route_api_identity(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    if !preference(&key) {
        return StatusCode::NOT_FOUND.into_response();
    }
    if serde_json::to_vec(&value).map_or(true, |bytes| bytes.len() > 65536) {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    }
    let key = format!("{}/{key}", principal.account.id);
    match crate::db::run_blocking(move || engine.db.put(PREFERENCES, &key, &value)).await {
        Ok(()) => Json(json!({"success": true, "data": null})).into_response(),
        Err(error) => api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &error.code,
            &error.message,
        ),
    }
}
