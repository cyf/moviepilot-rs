use super::{api_error, route_api_context, Transport};
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    sync::{Arc, Weak},
};
use tokio::task::AbortHandle;

pub(crate) struct Recommendation {
    search: Weak<Value>,
    selection: Vec<usize>,
    job: String,
    state: Value,
    abort: AbortHandle,
}

impl Drop for Recommendation {
    fn drop(&mut self) {
        self.abort.abort();
    }
}

#[derive(Deserialize)]
pub(super) struct Request {
    filtered_indices: Option<Vec<usize>>,
    #[serde(default)]
    check_only: bool,
    #[serde(default)]
    force: bool,
}

fn status(state: &str) -> Value {
    json!({"success": true, "data": {"status": state, "results": []}})
}

pub(super) async fn recommend(
    State(state): State<Transport>,
    headers: HeaderMap,
    Json(request): Json<Request>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    match engine.search_recommendations_enabled() {
        Ok(true) => {}
        Ok(false) => {
            state.search_recommendation.lock().await.take();
            return Json(status("disabled")).into_response();
        }
        Err(error) => {
            return api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                &error.code,
                &error.message,
            )
        }
    }
    let history = engine.api_search_history.get(()).await;
    let Some(history) = history.filter(|history| history["params"]["result_type"] == "torrent")
    else {
        return Json(json!({"success": false, "message": "Search for releases first.", "data": {"status": "error"}})).into_response();
    };
    let Some(results) = history["results"]
        .as_array()
        .filter(|results| !results.is_empty())
    else {
        return Json(json!({"success": false, "message": "Search for releases first.", "data": {"status": "error"}})).into_response();
    };
    let search = Arc::downgrade(&history);
    let mut active = state.search_recommendation.lock().await;
    if active
        .as_ref()
        .is_some_and(|active| !active.search.ptr_eq(&search))
    {
        active.take();
    }
    if request.check_only && !request.force {
        return Json(
            active
                .as_ref()
                .map_or_else(|| status("idle"), |active| active.state.clone()),
        )
        .into_response();
    }
    let mut selection = request
        .filtered_indices
        .filter(|indices| !indices.is_empty())
        .unwrap_or_else(|| (0..results.len()).collect());
    selection.sort_unstable();
    selection.dedup();
    if selection
        .last()
        .is_some_and(|index| *index >= results.len())
    {
        return api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "validation",
            "Choose indices from the current search.",
        );
    }
    if !request.force {
        if let Some(active) = active
            .as_ref()
            .filter(|active| active.selection == selection)
        {
            return Json(active.state.clone()).into_response();
        }
    }
    active.take();
    selection.sort_by_key(|index| {
        std::cmp::Reverse(
            results[*index]["torrent_info"]["seeders"]
                .as_u64()
                .unwrap_or_default(),
        )
    });
    let candidates: Vec<_> = selection.iter().take(100).map(|index| {
        let context = &results[*index];
        let torrent = &context["torrent_info"];
        let title = |value: &Value| value.as_str().unwrap_or_default().chars().take(256).collect::<String>();
        json!({"index": index, "title": title(&torrent["title"]), "media": title(&context["media_info"]["title"]),
            "size": torrent["size"], "seeders": torrent["seeders"], "download_factor": torrent["downloadvolumefactor"]})
    }).collect();
    selection.sort_unstable();
    let allowed: HashSet<_> = candidates
        .iter()
        .filter_map(|item| item["index"].as_u64().map(|index| index as usize))
        .collect();
    let job = crate::service::id();
    let identifier = job.clone();
    let slot = std::sync::Arc::downgrade(&state.search_recommendation);
    let task = tokio::spawn(async move {
        let result = engine.recommend_search_candidates(&json!(candidates)).await;
        if let Some(slot) = slot.upgrade() {
            if let Some(active) = slot
                .lock()
                .await
                .as_mut()
                .filter(|active| active.job == identifier)
            {
                active.state = match result {
                    Ok(indices) => {
                        let mut seen = HashSet::new();
                        let ranked: Vec<_> = indices
                            .into_iter()
                            .filter(|index| allowed.contains(index) && seen.insert(*index))
                            .take(5)
                            .collect();
                        json!({"success": true, "data": {"status": "completed", "results": ranked}})
                    }
                    Err(error) => {
                        json!({"success": false, "message": error.message, "data": {"status": "error"}})
                    }
                };
            }
        }
    });
    *active = Some(Recommendation {
        search,
        selection,
        job,
        state: status("running"),
        abort: task.abort_handle(),
    });
    Json(status("running")).into_response()
}
