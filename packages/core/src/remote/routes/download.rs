use super::{
    api_error, downloader_id, route_api_context, route_downloaders, CurrentDownloadsQuery,
    Transport,
};
use crate::{
    control::Response as ControlResponse,
    downloads::{
        connections::LEGACY,
        removal::DownloadRemovalState,
        settings::{TorrentOperation, TorrentOperationState, TorrentSettingsPatch},
        source::{normalized, SourceOrganizationMode, SourceOrganizationRequest},
    },
    AppError, Engine, Result,
};
use axum::{
    body::{to_bytes, Body},
    extract::{Path, Query, Request, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::BTreeMap, time::Duration};

#[derive(Deserialize)]
pub(super) struct FileQuery {
    downloader_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileSelection {
    revision: String,
    wanted: Vec<u32>,
    confirmed: bool,
}

pub(super) async fn files(
    State(state): State<Transport>,
    Path(hash): Path<String>,
    Query(query): Query<FileQuery>,
    headers: HeaderMap,
) -> Response {
    let (engine, _) = match crate::remote::auth::route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    file_response(
        engine
            .torrent_content(&hash, query.downloader_id.as_deref())
            .await,
    )
}

pub(super) async fn set_files(
    State(state): State<Transport>,
    Path(hash): Path<String>,
    Query(query): Query<FileQuery>,
    request: Request<Body>,
) -> Response {
    let (engine, _) = match crate::remote::auth::route_api_context(&state, request.headers()) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    if !crate::remote::auth::json_content_type(request.headers()) {
        return api_error(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "remote_content_type",
            "Use application/json.",
        );
    }
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let bytes = match tokio::time::timeout(
        Duration::from_secs(5),
        to_bytes(request.into_body(), 128 * 1024),
    )
    .await
    {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(_)) => return StatusCode::PAYLOAD_TOO_LARGE.into_response(),
        Err(_) => return StatusCode::REQUEST_TIMEOUT.into_response(),
    };
    let Ok(input) = serde_json::from_slice::<FileSelection>(&bytes) else {
        return api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "validation",
            "Send a valid file selection.",
        );
    };
    file_response(
        engine
            .set_torrent_content(
                &hash,
                &input.revision,
                &input.wanted,
                input.confirmed,
                query.downloader_id.as_deref(),
            )
            .await,
    )
}

fn file_response(result: Result<crate::downloads::files::TorrentContent>) -> Response {
    let status = match result.as_ref().err().map(|error| error.code.as_str()) {
        None => StatusCode::OK,
        Some("torrent_files_changed" | "torrent_files_unconfirmed" | "busy") => {
            StatusCode::CONFLICT
        }
        Some("validation" | "torrent_files_empty" | "torrent_files_confirmation") => {
            StatusCode::UNPROCESSABLE_ENTITY
        }
        Some(_) => StatusCode::BAD_GATEWAY,
    };
    (
        status,
        Json(ControlResponse::from_result(
            result.and_then(|files| Ok(serde_json::to_value(files)?)),
        )),
    )
        .into_response()
}

#[derive(Deserialize)]
struct ClassifySource {
    downloader: Option<String>,
    mode: Option<String>,
    #[serde(default)]
    execute: bool,
    target_path: Option<String>,
    type_name: Option<String>,
    media_source: Option<String>,
    media_id: Option<String>,
    episode_group: Option<String>,
    media_category: Option<String>,
    smart_rename: Option<bool>,
    expected_current_path: Option<String>,
    expected_target_path: Option<String>,
    expected_content_path: Option<String>,
    expected_root_name: Option<String>,
}

pub(super) async fn classify(
    State(state): State<Transport>,
    Path(hash): Path<String>,
    request: Request<Body>,
) -> Response {
    let (engine, _) = match route_api_context(&state, request.headers()) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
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
    let Ok(input) = serde_json::from_slice::<ClassifySource>(&bytes) else {
        return api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "validation",
            "Send a valid source classification request.",
        );
    };
    match classify_task(&engine, hash, input).await {
        Ok(data) => Json(json!({"success": true, "message": null, "data": data})).into_response(),
        Err(error) => failed(error),
    }
}

async fn classify_task(engine: &Engine, hash: String, input: ClassifySource) -> Result<Value> {
    use SourceOrganizationMode::*;
    let invalid = || {
        AppError::new(
            "validation",
            "Select a supported media identity and source directory.",
        )
    };
    let media_kind = match input.type_name.as_deref() {
        Some("电影" | "movie") => Some("movie"),
        Some("电视剧" | "tv") => Some("tv"),
        Some("音乐" | "music") => Some("music"),
        None => None,
        _ => return Err(invalid()),
    };
    let mode = match input.mode.as_deref() {
        Some("manual") => Manual,
        None | Some("recognize") if media_kind == Some("music") => Music,
        None | Some("recognize") => Recognize,
        _ => return Err(invalid()),
    };
    let media_id = match input.media_id.as_deref() {
        None => None,
        Some(id) => Some(
            input
                .media_source
                .as_deref()
                .and_then(super::parse_media_provider)
                .filter(|kind| *kind == crate::models::MetadataProviderKind::Tmdb)
                .and_then(|kind| super::parse_media_id(kind, id))
                .ok_or_else(invalid)?,
        ),
    };
    if input
        .episode_group
        .as_ref()
        .is_some_and(|group| !group.is_empty())
    {
        return Err(invalid());
    }
    let category_id = if let Some(category) = input
        .media_category
        .as_deref()
        .filter(|value| !value.is_empty())
    {
        let policy = engine.classification_library()?.state.policy;
        let mut categories = policy.categories.into_iter().filter(|item| {
            item.enabled
                && media_kind.is_none_or(|kind| item.media_kind == kind)
                && (item.id == category || item.path.join("/") == category)
        });
        Some(
            categories
                .next()
                .filter(|_| categories.next().is_none())
                .ok_or_else(invalid)?
                .id,
        )
    } else {
        None
    };
    let selection = downloader_id(engine, input.downloader.as_deref())?;
    let connection = engine.resolve_downloader(selection.as_deref())?;
    let selected = connection.id.as_deref().unwrap_or(LEGACY);
    let downloader = route_downloaders(engine)?
        .into_iter()
        .find(|(id, _, _)| id == selected)
        .map(|(_, name, _)| name)
        .ok_or_else(|| AppError::new("downloader_missing", "The downloader is unavailable."))?;
    let current = engine.torrent_settings(&hash, Some(selected)).await?;
    let rename_supported = current.capabilities.contains(&TorrentOperation::RenameRoot);
    let details = engine
        .preview_source_organization(SourceOrganizationRequest {
            hash: hash.clone(),
            downloader_id: Some(selected.to_owned()),
            revision: current.revision,
            mode,
            target_path: input.target_path,
            media_id,
            media_kind: media_kind
                .filter(|kind| *kind != "music" || mode == Music)
                .map(str::to_owned),
            category_id,
            smart_rename: input.smart_rename.unwrap_or(true) && rename_supported && mode != Music,
        })
        .await?;
    let summary = details.summary;
    let changed = details.review.is_some();
    let mut relocated = false;
    let mut renamed = false;
    if let Some(review) = details.review {
        if input.execute {
            let differs = |expected: Option<&str>, actual: &str| {
                expected.is_some_and(|expected| normalized(expected) != normalized(actual))
            };
            if differs(
                input.expected_current_path.as_deref(),
                &details.current_path,
            ) || differs(input.expected_target_path.as_deref(), &details.target_path)
                || differs(
                    input.expected_content_path.as_deref(),
                    &current.download.content_path,
                )
                || input
                    .expected_root_name
                    .as_deref()
                    .is_some_and(|name| summary.old_root.as_deref() != Some(name))
            {
                engine.discard_torrent_settings(&review.id)?;
                return Err(AppError::new(
                    "torrent_settings_changed",
                    "The torrent or target directory changed.",
                ));
            }
            let result = engine.confirm_torrent_settings(&review.id, true).await?;
            relocated = result.operations.iter().any(|item| {
                item.operation == TorrentOperation::SavePath
                    && item.state == TorrentOperationState::Accepted
            }) && !result.move_pending;
            renamed = result.operations.iter().any(|item| {
                item.operation == TorrentOperation::RenameRoot
                    && item.state == TorrentOperationState::Accepted
            });
        } else {
            engine.discard_torrent_settings(&review.id)?;
        }
    }
    let rename_required = summary.old_root != summary.new_root;
    Ok(json!({
        "hash": hash, "downloader": downloader, "mode": if mode == Manual { "manual" } else { "recognize" },
        "recognized": summary.title.is_some(), "media_type": summary.media_kind.as_deref().and_then(super::history_kind_name),
        "media_source": summary.media_id.map(|_| "themoviedb"), "media_id": summary.media_id.map(|id| id.to_string()),
        "title": summary.title, "year": summary.year,
        "current_save_path": details.current_path, "target_save_path": details.target_path,
        "current_content_path": current.download.content_path, "category": summary.category.join("/"),
        "current_root_name": summary.old_root, "proposed_root_name": summary.new_root,
        "rename_supported": rename_supported, "rename_required": rename_required, "changed": changed,
        "executed": input.execute && changed, "relocated": relocated, "renamed": renamed,
    }))
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Action {
    Start,
    Stop,
}

#[derive(Deserialize)]
struct Update {
    action: Option<Action>,
    downloader: Option<String>,
    tags: Option<Vec<String>>,
    trackers: Option<Vec<String>>,
    category: Option<String>,
    save_path: Option<String>,
    download_limit: Option<f64>,
    upload_limit: Option<f64>,
    ratio_limit: Option<f64>,
    seeding_time_limit: Option<i32>,
}

pub(super) async fn update(
    State(state): State<Transport>,
    Path(hash): Path<String>,
    request: Request<Body>,
) -> Response {
    let (engine, _) = match route_api_context(&state, request.headers()) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let bytes = match tokio::time::timeout(
        Duration::from_secs(5),
        to_bytes(request.into_body(), 64 * 1024),
    )
    .await
    {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(_)) => return StatusCode::PAYLOAD_TOO_LARGE.into_response(),
        Err(_) => return StatusCode::REQUEST_TIMEOUT.into_response(),
    };
    let Ok(update) = serde_json::from_slice::<Update>(&bytes) else {
        return api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "validation",
            "Send a valid torrent update.",
        );
    };
    match update_task(&engine, &hash, update).await {
        Ok((data, success)) => {
            Json(json!({"success": success, "message": null, "data": data})).into_response()
        }
        Err(error) => failed(error),
    }
}

fn clean(values: Option<Vec<String>>) -> Vec<String> {
    values
        .unwrap_or_default()
        .into_iter()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .collect()
}

fn speed(value: Option<f64>) -> Result<Option<u32>> {
    value
        .map(|value| {
            if !(0.0..=f64::from(u32::MAX)).contains(&value) {
                return Err(AppError::new(
                    "validation",
                    "Provide a nonnegative speed limit in KB/s.",
                ));
            }
            Ok(value.ceil() as u32)
        })
        .transpose()
}

async fn update_task(engine: &Engine, hash: &str, update: Update) -> Result<(Value, bool)> {
    use TorrentOperation::*;
    let patch = TorrentSettingsPatch {
        tags: clean(update.tags),
        trackers: clean(update.trackers),
        category: update.category,
        save_path: update.save_path,
        download_limit: speed(update.download_limit)?,
        upload_limit: speed(update.upload_limit)?,
        ratio_limit: update.ratio_limit,
        seeding_time_limit: update.seeding_time_limit,
        ..Default::default()
    };
    let mut groups = BTreeMap::new();
    if !patch.tags.is_empty() {
        groups.insert("tags", true);
    }
    if !patch.trackers.is_empty() {
        groups.insert("trackers", true);
    }
    if patch.category.is_some() {
        groups.insert("category", true);
    }
    if patch.save_path.is_some() {
        groups.insert("save_path", true);
    }
    if patch.download_limit.is_some()
        || patch.upload_limit.is_some()
        || patch.ratio_limit.is_some()
        || patch.seeding_time_limit.is_some()
    {
        groups.insert("limits", true);
    }
    if groups.is_empty() && update.action.is_none() {
        return Err(AppError::new(
            "validation",
            "Provide at least one torrent setting or action.",
        ));
    }
    let selection = downloader_id(engine, update.downloader.as_deref())?;
    let connection = engine.resolve_downloader(selection.as_deref())?;
    let selected = connection.id.as_deref().unwrap_or(LEGACY);
    let client = route_downloaders(engine)?
        .into_iter()
        .find(|(id, _, _)| id == selected)
        .map(|(_, name, _)| name)
        .ok_or_else(|| AppError::new("downloader_missing", "The downloader is unavailable."))?;
    let mut outcomes = Vec::new();
    if !groups.is_empty() {
        let current = engine.torrent_settings(hash, Some(selected)).await?;
        let review = engine
            .preview_torrent_settings(hash, Some(selected), &current.revision, patch)
            .await?;
        let result = engine.confirm_torrent_settings(&review.id, true).await?;
        for step in result.operations {
            let group = match step.operation {
                Tags | RemoveTags => "tags",
                Trackers => "trackers",
                Category => "category",
                SavePath | RenameRoot | RebindDirectory => "save_path",
                DownloadLimit | UploadLimit | SeedingPolicy | PrepareDownloadLimit
                | PrepareUploadLimit | ActivateLimits => "limits",
            };
            if let Some(success) = groups.get_mut(group) {
                *success &= step.state == TorrentOperationState::Accepted;
            }
        }
        outcomes.extend(groups.into_iter().map(|(operation, success)| json!({
            "operation": operation, "success": success,
            "message": if success { "Updated." } else { "The downloader did not confirm this change." },
        })));
    }
    if let Some(action) = update.action {
        let (operation, native) = match action {
            Action::Start => ("start", "resume"),
            Action::Stop => ("stop", "pause"),
        };
        let result = engine
            .control_download_on(hash, native, Some(selected))
            .await;
        outcomes.push(json!({
            "operation": operation, "success": result.is_ok(),
            "message": result.err().map_or_else(|| "Updated.".into(), |error| error.message),
        }));
    }
    let success = outcomes.iter().all(|outcome| outcome["success"] == true);
    Ok((
        json!({"hash": hash, "downloader": client, "results": outcomes}),
        success,
    ))
}

pub(super) async fn remove(
    State(state): State<Transport>,
    Path(hash): Path<String>,
    headers: HeaderMap,
    Query(query): Query<CurrentDownloadsQuery>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let result = async {
        let selected = downloader_id(&engine, query.name.as_deref())?;
        let preview = engine
            .preview_download_removal_on(&hash, selected.as_deref())
            .await?;
        engine
            .confirm_download_removal(&preview.id, true, true, true)
            .await
    }
    .await;
    match result {
        Ok(result) => Json(json!({
            "success": result.state == DownloadRemovalState::Removed, "message": null, "data": null,
        }))
        .into_response(),
        Err(error) => failed(error),
    }
}

fn failed(error: AppError) -> Response {
    Json(json!({"success": false, "message": error.message, "data": null})).into_response()
}
