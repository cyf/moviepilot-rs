use super::{api_error, route_api_context, StorageListItem, Transport};
use crate::{
    db::run_blocking,
    storage_browser::{
        StorageCreateDirectoryRequest, StorageDeleteRequest, StorageEntryKind,
        StorageFileDownloadRequest, StorageImagePreviewRequest, StorageListRequest, StoragePage,
        StorageRemoteFileDownloadRequest, StorageRemoteListRequest, StorageRenameRequest,
        StorageRootKind,
    },
    AppError, Engine, Result,
};
use axum::{
    body::{to_bytes, Body},
    extract::{Path, Query, Request, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use base64::Engine as _;
use serde::Deserialize;
use serde_json::json;
use std::{path::Path as FilePath, sync::Arc, time::Duration};

#[derive(Deserialize)]
pub(super) struct ManageRequest {
    target: String,
    action: String,
}

pub(super) async fn manage(
    State(state): State<Transport>,
    headers: HeaderMap,
    Json(request): Json<ManageRequest>,
) -> Response {
    use crate::storage_browser::AliPanAuthorizationStatus as Status;

    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let result = async {
        if request.action == "support_transtype" {
            let kind = match request.target.as_str() {
                "local" | "smb" | "rclone" | "alist" | "alistgo" | "alipan" | "u115" | "webdav" => {
                    request.target
                }
                id => engine
                    .storage_connections()?
                    .into_iter()
                    .find(|connection| connection.config.id == id)
                    .map(|connection| connection.config.kind)
                    .ok_or_else(|| AppError::new(
                        "storage_connection_validation",
                        "Choose a storage connection.",
                    ))?,
            };
            let types = if kind == "local" {
                json!({"copy": "复制", "move": "移动", "link": "硬链接", "softlink": "软链接", "reflink": "引用链接"})
            } else {
                json!({"copy": "复制", "move": "移动"})
            };
            return Ok(json!({"transtype": types}));
        }
        if request.action == "usage" && request.target == "local" {
            let usage = engine.storage_usage().await?;
            return Ok(
                usage.map_or_else(|| json!({"total": 0, "available": 0}), |usage| json!(usage))
            );
        }
        let mut connections = engine
            .storage_connections()?
            .into_iter()
            .map(|connection| connection.config)
            .filter(|config| {
                config.enabled && (config.kind == request.target || config.id == request.target)
            });
        let config = connections
            .next()
            .filter(|_| connections.next().is_none())
            .ok_or_else(|| {
                AppError::new(
                    "storage_connection_validation",
                    "Choose one enabled storage connection.",
                )
            })?;
        match (config.kind.as_str(), request.action.as_str()) {
            (_, "usage") => Ok(json!(engine.remote_storage_usage(&config.id).await?)),
            ("alipan", "generate_qrcode") | ("u115", "generate_qrcode") => {
                let authorization = if config.kind == "alipan" {
                    engine.begin_alipan_authorization(&config.id).await?
                } else {
                    engine.begin_u115_authorization(&config.id).await?
                };
                let code_url = authorization.image.map_or(authorization.qr_url, |image| {
                    format!("data:{};base64,{}", image.mime_type, image.data)
                });
                Ok(json!({"codeUrl": code_url}))
            }
            ("u115", "generate_auth_url") => {
                let (url, state) = engine
                    .begin_u115_browser_session(&config.id, "https://movie-pilot.org")
                    .await?;
                Ok(json!({"authUrl": url, "state": state}))
            }
            ("alipan", "check_login") => {
                let (status, tip) = match engine.poll_alipan_authorization(&config.id).await? {
                    Status::Waiting => ("WaitLogin", "Scan the QR code."),
                    Status::Scanned => ("ScanSuccess", "Confirm authorization on your device."),
                    Status::Connected => ("LoginSuccess", "Authorization complete."),
                    Status::Expired => ("QrCodeExpired", "The QR code expired."),
                };
                Ok(json!({"status": status, "tip": tip}))
            }
            ("u115", "check_login") => {
                let status = match engine.poll_u115_authorization(&config.id).await? {
                    Status::Waiting => 0,
                    Status::Scanned => 1,
                    Status::Connected => 2,
                    Status::Expired => -1,
                };
                Ok(json!({"status": status}))
            }
            ("alipan" | "u115", "reset_config") => {
                run_blocking(move || engine.reset_storage_authorization(config)).await?;
                Ok(json!({}))
            }
            _ => Err(AppError::new(
                "storage_connection_validation",
                "This storage action is unavailable.",
            )),
        }
    }
    .await;
    match result {
        Ok(data) => Json(json!({"success": true, "message": null, "data": data})).into_response(),
        Err(error) => {
            Json(json!({"success": false, "message": error.message, "data": null})).into_response()
        }
    }
}

pub(super) async fn catalog(State(state): State<Transport>, headers: HeaderMap) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    Json(engine.storage_catalog()).into_response()
}

#[derive(Default, serde::Deserialize)]
pub(super) struct DirectoryQuery {
    directory_type: Option<String>,
    storage_type: Option<String>,
    name: Option<String>,
}

pub(super) async fn directories(
    State(state): State<Transport>,
    headers: HeaderMap,
    Query(query): Query<DirectoryQuery>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    match run_blocking(move || configured_directories(&engine, query)).await {
        Ok(data) => Json(json!({"success": true, "message": null, "data": data})).into_response(),
        Err(error) => {
            Json(json!({"success": false, "message": error.message, "data": null})).into_response()
        }
    }
}

pub(super) fn configured_directories(
    engine: &Engine,
    query: DirectoryQuery,
) -> Result<Vec<serde_json::Value>> {
    let kind = query.directory_type.as_deref().unwrap_or("all");
    let storage = query.storage_type.as_deref().unwrap_or("all");
    if !matches!(kind, "download" | "library" | "all")
        || !matches!(storage, "local" | "remote" | "all")
    {
        return Err(AppError::new(
            "validation",
            "Choose a valid directory and storage type.",
        ));
    }
    let mut rows = if kind == "library" || storage == "remote" {
        Vec::new()
    } else {
        super::download_paths(&engine)?
    };
    if kind != "download" && storage != "remote" {
        let settings = engine.settings()?;
        if !settings.library_path.is_empty() {
            rows.push(json!({
                "name": "Library", "library_storage": "local", "library_path": settings.library_path,
                "monitor_type": settings.postprocessing.enabled.then_some("downloader"),
                "scraping": settings.postprocessing.enabled && settings.postprocessing.scrape,
            }));
        }
        for source in engine.intake_sources()? {
            rows.push(json!({
                "name": source.name, "storage": "local", "library_storage": "local",
                "download_path": source.source_path, "library_path": source.destination_path,
                "media_type": source.kind.as_deref().and_then(super::history_kind_name),
                "monitor_type": source.monitoring_enabled.then_some("monitor"),
                "scraping": source.scrape,
            }));
        }
        let music = engine.music_processing_policy()?.policy;
        if !music.destination_root.is_empty() {
            rows.push(json!({"name": "Music", "library_storage": "local",
                "library_path": music.destination_root, "media_type": "音乐"}));
        }
    }
    let roots = engine.storage_roots()?;
    let locate = |id: &str, path: &str| {
        let root = roots.iter().find(|root| root.id == id && root.available)?;
        if matches!(root.kind, StorageRootKind::Remote) {
            let (_, id) = root.id.split_once(':')?;
            Some((id.to_owned(), format!("/{}", path.trim_matches('/')), true))
        } else {
            let relative = crate::storage_browser::filesystem::relative(path).ok()?;
            Some((
                "local".into(),
                FilePath::new(&root.path)
                    .join(relative)
                    .to_string_lossy()
                    .into_owned(),
                false,
            ))
        }
    };
    for workflow in engine.workflows()? {
        let Ok(monitors) = crate::workflows::storage_monitors(&workflow) else {
            continue;
        };
        for (source, target) in monitors {
            let Some((source_id, source_path, source_remote)) =
                locate(&source.root_id, &source.path)
            else {
                continue;
            };
            let (target_id, target_path) = target.map_or(("library", ""), |target| {
                (target.root_id.as_str(), target.path.as_str())
            });
            let Some((target_id, target_path, target_remote)) = locate(target_id, target_path)
            else {
                continue;
            };
            let remote = match kind {
                "download" => source_remote,
                "library" => target_remote,
                _ => source_remote || target_remote,
            };
            if (storage == "remote" && !remote) || (storage == "local" && remote) {
                continue;
            }
            rows.push(json!({"name": workflow.name, "storage": source_id, "download_path": source_path,
                "library_storage": target_id, "library_path": target_path,
                "monitor_type": workflow.enabled.then_some("monitor"), "monitor_mode": "polling", "transfer_type": "copy"}));
        }
    }
    if let Some(name) = query
        .name
        .map(|name| name.to_lowercase())
        .filter(|name| !name.is_empty())
    {
        rows.retain(|row| {
            row["name"]
                .as_str()
                .is_some_and(|value| value.to_lowercase().contains(&name))
        });
    }
    Ok(rows)
}

pub(super) async fn list(engine: Arc<Engine>, storage: &str, path: &str) -> Result<StoragePage> {
    if storage == "local" {
        let path = path.to_owned();
        return run_blocking(move || {
            let path = FilePath::new(&path);
            let roots = engine.storage_roots()?;
            let selected = roots
                .iter()
                .filter(|root| root.available && !matches!(root.kind, StorageRootKind::Remote))
                .filter_map(|root| {
                    path.strip_prefix(&root.path)
                        .ok()
                        .map(|relative| (root, relative))
                })
                .min_by_key(|(_, relative)| relative.components().count());
            let (root, relative) = selected.ok_or_else(|| {
                AppError::new(
                    "storage_unavailable",
                    "Choose a configured local storage directory.",
                )
            })?;
            engine.storage_list(StorageListRequest {
                root_id: root.id.clone(),
                path: relative.to_string_lossy().replace('\\', "/"),
                show_hidden: true,
            })
        })
        .await;
    }
    let mut connections = engine
        .storage_connections()?
        .into_iter()
        .filter(|connection| {
            connection.config.enabled
                && [
                    connection.config.id.as_str(),
                    connection.config.name.as_str(),
                    connection.config.kind.as_str(),
                ]
                .contains(&storage)
        });
    let connection = connections
        .next()
        .filter(|_| connections.next().is_none())
        .ok_or_else(|| {
            AppError::new(
                "storage_unavailable",
                "Choose a configured storage connection by its unique name or ID.",
            )
        })?;
    engine
        .storage_remote_list(StorageRemoteListRequest {
            connection_id: connection.config.id,
            path: path.trim_start_matches('/').to_owned(),
        })
        .await
}

#[derive(serde::Deserialize)]
pub(super) struct StorageActionQuery {
    name: Option<String>,
    new_name: Option<String>,
    recursive: Option<bool>,
}

pub(super) async fn access(
    State(state): State<Transport>,
    Path(action): Path<String>,
    Query(query): Query<StorageActionQuery>,
    request: Request<Body>,
) -> Response {
    let (engine, _) = match route_api_context(&state, request.headers()) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    if !matches!(
        action.as_str(),
        "mkdir" | "rename" | "image" | "download" | "delete"
    ) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let body = match tokio::time::timeout(
        Duration::from_secs(5),
        to_bytes(request.into_body(), 32 * 1024),
    )
    .await
    {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(_)) => return StatusCode::PAYLOAD_TOO_LARGE.into_response(),
        Err(_) => return StatusCode::REQUEST_TIMEOUT.into_response(),
    };
    let Ok(item) = serde_json::from_slice::<StorageListItem>(&body) else {
        return api_error(
            StatusCode::BAD_REQUEST,
            "validation",
            "Send a storage name and path.",
        );
    };
    match perform(engine, &action, query, item).await {
        Ok(response) => response,
        Err(error) if matches!(action.as_str(), "mkdir" | "rename" | "delete") => {
            Json(json!({"success": false, "message": error.message, "data": null})).into_response()
        }
        Err(error) => {
            let status = match error.code.as_str() {
                "storage_not_found" => StatusCode::NOT_FOUND,
                "storage_changed" => StatusCode::CONFLICT,
                "storage_download_size" | "storage_size" => StatusCode::PAYLOAD_TOO_LARGE,
                _ => StatusCode::BAD_REQUEST,
            };
            api_error(status, &error.code, &error.message)
        }
    }
}

async fn perform(
    engine: Arc<Engine>,
    action: &str,
    query: StorageActionQuery,
    item: StorageListItem,
) -> Result<Response> {
    let storage = item.storage.as_deref().unwrap_or("local");
    let path = item
        .path
        .as_deref()
        .ok_or_else(|| AppError::new("validation", "Choose a file or directory."))?;
    if action == "mkdir" {
        let page = list(engine.clone(), storage, path).await?;
        let remote = matches!(page.root.kind, StorageRootKind::Remote);
        let request = StorageCreateDirectoryRequest {
            root_id: page.root.id,
            root_revision: page.root.revision,
            path: page.path,
            name: query.name.unwrap_or_default(),
        };
        if remote {
            engine.create_storage_remote_directory(request).await?;
        } else {
            run_blocking(move || engine.create_storage_directory(request)).await?;
        }
        return Ok(success());
    }
    if query.recursive == Some(true) {
        return Err(AppError::new(
            "storage_rename",
            "Choose a single file or directory to rename.",
        ));
    }
    let path = path.trim_end_matches(['/', '\\']).replace('\\', "/");
    let (parent, name) = path.rsplit_once('/').unwrap_or(("", path.as_str()));
    let parent = match parent {
        "" if storage == "local" && path.starts_with('/') => "/".into(),
        parent if storage == "local" && cfg!(windows) && parent.ends_with(':') => {
            format!("{parent}/")
        }
        parent => parent.to_owned(),
    };
    let page = list(engine.clone(), storage, &parent).await?;
    let entry = page
        .entries
        .into_iter()
        .find(|entry| {
            entry.name == name
                && matches!(
                    entry.kind,
                    StorageEntryKind::File | StorageEntryKind::Directory
                )
        })
        .ok_or_else(|| {
            AppError::new("storage_not_found", "The file or directory was not found.")
        })?;
    let root = page.root;
    let remote = matches!(root.kind, StorageRootKind::Remote);
    if action == "delete" {
        let request = StorageListRequest {
            root_id: root.id,
            path: entry.path,
            show_hidden: true,
        };
        let review = if remote {
            engine.preview_storage_remote_delete(request).await?
        } else {
            let engine = engine.clone();
            run_blocking(move || engine.preview_storage_delete(request)).await?
        };
        if review.root_revision != root.revision {
            return Err(AppError::new(
                "storage_changed",
                "Storage configuration changed. Select the entry again.",
            ));
        }
        let job = engine.delete_storage_entry(StorageDeleteRequest {
            root_id: review.root_id,
            root_revision: review.root_revision,
            path: review.path,
            revision: review.revision,
            confirmed: true,
        })?;
        let job_id = job.id;
        let finished = tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                let job = engine
                    .db
                    .get::<crate::models::Job>("jobs", &job_id)?
                    .ok_or_else(|| {
                        AppError::new("storage_delete", "The deletion job is unavailable.")
                    })?;
                if !matches!(job.state.as_str(), "queued" | "running") {
                    return Ok::<_, AppError>(job);
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        })
        .await;
        return match finished {
            Ok(Ok(job)) if job.state == "completed" => Ok(success()),
            Ok(Ok(job)) => Err(AppError::new("storage_delete", job.detail)),
            Ok(Err(error)) => Err(error),
            Err(_) => Ok((
                StatusCode::ACCEPTED,
                Json(json!({
                    "success": true, "message": null, "data": {"job_id": job_id},
                })),
            )
                .into_response()),
        };
    }
    if action == "rename" {
        let request = StorageRenameRequest {
            root_id: root.id,
            root_revision: root.revision,
            path: entry.path,
            revision: entry.revision,
            name: query.new_name.unwrap_or_default(),
        };
        if remote {
            engine.rename_storage_remote_entry(request).await?;
        } else {
            run_blocking(move || engine.rename_storage_entry(request)).await?;
        }
        return Ok(success());
    }
    let (mime, data) = if action == "image" {
        let request = StorageImagePreviewRequest {
            root_id: root.id,
            root_revision: root.revision,
            path: entry.path,
            revision: entry.revision,
        };
        let preview = if remote {
            engine.preview_storage_remote_image(request).await?
        } else {
            run_blocking(move || engine.preview_storage_image(request)).await?
        };
        (preview.mime_type, preview.data)
    } else {
        let file = if remote {
            let (_, connection_id) = root.id.split_once(':').ok_or_else(|| {
                AppError::new(
                    "storage_unavailable",
                    "The storage connection is unavailable.",
                )
            })?;
            engine
                .download_storage_remote_file(StorageRemoteFileDownloadRequest {
                    connection_id: connection_id.to_owned(),
                    path: entry.path,
                    revision: entry.revision,
                })
                .await?
        } else {
            let request = StorageFileDownloadRequest {
                root_id: root.id,
                root_revision: root.revision,
                path: entry.path,
                revision: entry.revision,
            };
            run_blocking(move || engine.download_storage_file(request)).await?
        };
        (file.mime_type, file.data)
    };
    let data = base64::engine::general_purpose::STANDARD
        .decode(data)
        .map_err(|_| AppError::new("storage_read", "The file contents could not be read."))?;
    let disposition = if action == "image" {
        "inline"
    } else {
        "attachment"
    };
    Ok((
        [
            (header::CONTENT_TYPE, mime.as_str()),
            (header::CONTENT_DISPOSITION, disposition),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        data,
    )
        .into_response())
}

fn success() -> Response {
    Json(json!({"success": true, "message": null, "data": null})).into_response()
}
