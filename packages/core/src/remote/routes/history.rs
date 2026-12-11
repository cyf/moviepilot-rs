use super::{api_error, route_api_context, Transport};
use crate::{db::run_blocking, AppError};
use axum::{
    body::to_bytes,
    extract::{Query, Request, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::json;
use std::time::Duration;

#[derive(Deserialize)]
pub(super) struct RemovalOptions {
    deletesrc: Option<bool>,
    deletedest: Option<bool>,
}

#[derive(Deserialize)]
struct Record {
    id: String,
}

pub(super) async fn clear_transfer(State(state): State<Transport>, headers: HeaderMap) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let result = run_blocking(move || {
        let history = engine.db.video_organization_history()?;
        let music = engine.music_organization_history()?;
        engine.db.write_once(|tx| {
            for id in history
                .iter()
                .map(|entry| &entry.item.id)
                .chain(music.iter().map(|entry| &entry.id))
            {
                tx.put("hidden_transfer_history", id, &true)?;
            }
            Ok(())
        })?;
        engine.emit("library", "Organization history cleared");
        Ok(())
    })
    .await;
    match result {
        Ok(()) => Json(json!({"success": true, "message": null, "data": null})).into_response(),
        Err(error) => api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &error.code,
            &error.message,
        ),
    }
}

pub(super) async fn retry_transfer(
    State(state): State<Transport>,
    headers: HeaderMap,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    match run_blocking(move || {
        engine.retry_postprocess(&id, false)?;
        Ok(json!({"progress_key": format!("transfer_retry_{id}")}))
    })
    .await
    {
        Ok(data) => Json(json!({"success": true, "message": null, "data": data})).into_response(),
        Err(error) => {
            Json(json!({"success": false, "message": error.message, "data": null})).into_response()
        }
    }
}

pub(super) async fn remove(
    State(state): State<Transport>,
    Query(query): Query<RemovalOptions>,
    request: Request,
) -> Response {
    let (engine, _) = match route_api_context(&state, request.headers()) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    if query.deletesrc == Some(true) || query.deletedest == Some(true) {
        return api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "storage_delete_review",
            "Review file removal in the File Manager.",
        );
    }
    let download = request.uri().path().ends_with("/download");
    let bytes = match tokio::time::timeout(
        Duration::from_secs(5),
        to_bytes(request.into_body(), 32 * 1024),
    )
    .await
    {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(_)) => return StatusCode::PAYLOAD_TOO_LARGE.into_response(),
        Err(_) => return StatusCode::REQUEST_TIMEOUT.into_response(),
    };
    let Ok(record) = serde_json::from_slice::<Record>(&bytes) else {
        return api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "validation",
            "Choose a history record.",
        );
    };
    let result = run_blocking(move || {
        let missing = || AppError::new("not_found", "The history record was removed.");
        if record.id.is_empty() || record.id.len() > 512 {
            return Err(missing());
        }
        if download {
            engine.remove_download_history(&record.id, true)?;
        } else {
            engine.remove_organization_history(&[record.id], true)?;
        }
        Ok(())
    })
    .await;
    match result {
        Ok(()) => Json(json!({"success": true, "message": null, "data": null})).into_response(),
        Err(error) => {
            Json(json!({"success": false, "message": error.message, "data": null})).into_response()
        }
    }
}
