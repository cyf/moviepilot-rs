use super::{api_error, route_api_context, Transport};
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize)]
pub(super) struct Update {
    #[serde(default)]
    identifiers: Vec<String>,
    expected_identifiers: Option<Vec<String>>,
}

pub(super) async fn read(State(state): State<Transport>, headers: HeaderMap) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    match engine.settings() {
        Ok(settings) => reply(settings.recognition_words),
        Err(error) => api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &error.code,
            &error.message,
        ),
    }
}

pub(super) async fn update(
    State(state): State<Transport>,
    headers: HeaderMap,
    Json(request): Json<Update>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    match engine.replace_recognition_words(
        &request.identifiers,
        request.expected_identifiers.as_deref(),
    ) {
        Ok(()) => reply(request.identifiers),
        Err(error) => {
            let status = match error.code.as_str() {
                "recognition_changed" => StatusCode::CONFLICT,
                "recognition_words" => StatusCode::UNPROCESSABLE_ENTITY,
                _ => StatusCode::INTERNAL_SERVER_ERROR,
            };
            api_error(status, &error.code, &error.message)
        }
    }
}

fn reply(identifiers: Vec<String>) -> Response {
    Json(json!({
        "success": true,
        "message": null,
        "data": {"count": identifiers.len(), "identifiers": identifiers},
    }))
    .into_response()
}
