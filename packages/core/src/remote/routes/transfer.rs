use super::{api_error, route_api_context, route_downloaders, NotificationPage, Transport};
use crate::{
    db::run_blocking,
    models::{
        DownloadTask, PostprocessDetail, PostprocessPhase, PostprocessState, PostprocessTask,
    },
    music::processing::{MusicProcessingPhase, MusicProcessingState},
    Engine, Result,
};
use axum::{
    extract::{Path as RoutePath, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

#[derive(Deserialize)]
pub(super) struct FormatRequest {
    fileitem: Option<FormatFile>,
    fileitems: Option<Vec<FormatFile>>,
}

#[derive(Deserialize)]
struct FormatFile {
    path: String,
    storage: Option<String>,
    #[serde(rename = "type")]
    kind: Option<String>,
}

pub(super) async fn episode_rules(State(state): State<Transport>, headers: HeaderMap) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    match run_blocking(move || engine.episode_format_rules()).await {
        Ok(rules) => Json(json!({"success": true, "data": {"value": rules}})).into_response(),
        Err(error) => Json(json!({"success": false, "message": error.message})).into_response(),
    }
}

pub(super) async fn save_episode_rules(
    State(state): State<Transport>,
    headers: HeaderMap,
    Json(rules): Json<Vec<crate::recognize::episode_format::EpisodeRule>>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    match run_blocking(move || engine.save_episode_format_rules(rules)).await {
        Ok(()) => Json(json!({"success": true})).into_response(),
        Err(error) => Json(json!({"success": false, "message": error.message})).into_response(),
    }
}

#[derive(Deserialize)]
pub(super) struct ManualHistory {
    fileitem: Option<FormatFile>,
    fileitems: Option<Vec<FormatFile>>,
    logid: Option<String>,
    logids: Option<Vec<String>>,
}

#[derive(Deserialize)]
pub(super) struct ManualTarget {
    #[serde(flatten)]
    sources: ManualHistory,
    target_storage: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct ManualRequest {
    fileitem: Option<FormatFile>,
    fileitems: Option<Vec<FormatFile>>,
    target_storage: Option<String>,
    target_path: String,
    transfer_type: Option<String>,
    episode_format: Option<String>,
    episode_detail: Option<String>,
    episode_part: Option<String>,
    episode_offset: Option<String>,
    media_source: Option<String>,
    media_id: Option<String>,
    music_type: Option<String>,
    musicbrainz_release_id: Option<String>,
    music_cue_enable: Option<bool>,
    type_name: Option<String>,
    season: Option<u32>,
    episode_group: Option<String>,
    min_filesize: Option<u32>,
    scrape: Option<bool>,
    library_type_folder: Option<bool>,
    library_category_folder: Option<bool>,
    #[serde(default)]
    preview: bool,
    #[serde(default)]
    skip_success: bool,
    #[serde(flatten)]
    options: HashMap<String, Value>,
}

pub(super) async fn manual(
    State(state): State<Transport>,
    headers: HeaderMap,
    Json(request): Json<ManualRequest>,
) -> Response {
    use crate::storage_browser::{
        StorageEntryKind, StorageFileDownloadRequest, StorageListRequest, StorageTransferMode,
    };

    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let result = async {
        if matches!(request.type_name.as_deref(), Some("music" | "音乐"))
            || request.music_type.is_some()
        {
            return manual_music(&engine, request).await;
        }
        let invalid = || {
            crate::AppError::new(
                "validation",
                "Select up to 100 files, a destination, and a transfer mode.",
            )
        };
        let mode = match request.transfer_type.as_deref() {
            None | Some("" | "copy") => StorageTransferMode::Copy,
            Some("move") => StorageTransferMode::Move,
            Some("link") => StorageTransferMode::Link,
            Some("softlink") => StorageTransferMode::Softlink,
            Some("reflink") => StorageTransferMode::Reflink,
            _ => return Err(invalid()),
        };
        let episode_format = [
            request.episode_format.as_deref(),
            request.episode_detail.as_deref(),
            request.episode_part.as_deref(),
            request.episode_offset.as_deref(),
        ]
        .into_iter()
        .flatten()
        .any(|value| !value.is_empty())
        .then(|| {
            crate::recognize::episode_format::EpisodeFormat::new(
                request.episode_format.as_deref(),
                request.episode_detail.as_deref(),
                request.episode_part.as_deref(),
                request.episode_offset.as_deref(),
            )
        })
        .transpose()?;
        let files = request
            .fileitems
            .filter(|files| !files.is_empty())
            .unwrap_or_else(|| request.fileitem.into_iter().collect());
        if files.is_empty()
            || files.len() > 100
            || request.target_path.is_empty()
            || request.options.values().any(|value| match value {
                Value::Null | Value::Bool(false) => false,
                Value::String(value) => !matches!(value.as_str(), "" | "auto" | "自动"),
                Value::Number(value) => value.as_u64() != Some(0),
                Value::Array(values) => !values.is_empty(),
                _ => true,
            })
        {
            return Err(invalid());
        }
        let destination = super::storage::list(
            engine.clone(),
            request.target_storage.as_deref().unwrap_or("local"),
            &request.target_path,
        )
        .await?;
        let target = StorageListRequest {
            root_id: destination.root.id,
            path: destination.path,
            show_hidden: true,
        };
        let mut folders = HashMap::new();
        let skip_tv_extras =
            files.len() > 1 || files.iter().any(|file| file.kind.as_deref() == Some("dir"));
        let mut selected = Vec::new();
        let mut seen_files = std::collections::HashSet::new();
        let mut standalone_sidecars = HashSet::new();
        let mut seen_directories = std::collections::HashSet::new();
        let cancelled = std::sync::atomic::AtomicBool::new(false);
        for file in files {
            if file.path.is_empty() || file.path.len() > 4096 {
                return Err(invalid());
            }
            let path = file.path.replace('\\', "/");
            let storage = file.storage.as_deref().unwrap_or("local");
            if file.kind.as_deref() == Some("dir") {
                if !seen_directories.insert((storage.to_owned(), path.clone())) {
                    continue;
                }
                let page = super::storage::list(engine.clone(), storage, &path).await?;
                let (revision, videos) = engine
                    .scan_transfer_storage(
                        &StorageListRequest {
                            root_id: page.root.id,
                            path: page.path,
                            show_hidden: false,
                        },
                        100,
                        &cancelled,
                    )
                    .await?;
                if revision != page.root.revision {
                    return Err(crate::AppError::new(
                        "storage_changed",
                        "The selected folder changed.",
                    ));
                }
                for video in videos {
                    if seen_files.insert((video.root_id.clone(), video.path.clone())) {
                        selected.push(video);
                    }
                }
                if selected.len() > 100 {
                    return Err(invalid());
                }
                continue;
            }
            let (parent, name) = path.rsplit_once('/').unwrap_or(("", &path));
            let parent = if storage == "local"
                && (parent.is_empty() && path.starts_with('/')
                    || cfg!(windows) && parent.ends_with(':'))
            {
                format!("{parent}/")
            } else {
                parent.into()
            };
            let page = match folders.entry((storage.to_owned(), parent)) {
                std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::hash_map::Entry::Vacant(entry) => {
                    let page =
                        super::storage::list(engine.clone(), storage, &entry.key().1).await?;
                    entry.insert(page)
                }
            };
            let entry = page
                .entries
                .iter()
                .find(|entry| {
                    entry.name == name
                        && matches!(entry.kind, StorageEntryKind::File)
                        && !entry.revision.is_empty()
                })
                .filter(|_| !page.truncated)
                .ok_or_else(invalid)?;
            if crate::organize::supported_sidecar(Path::new(&entry.path)) {
                standalone_sidecars.insert((page.root.id.clone(), entry.path.clone()));
            }
            let source = StorageFileDownloadRequest {
                root_id: page.root.id.clone(),
                root_revision: page.root.revision.clone(),
                path: entry.path.clone(),
                revision: entry.revision.clone(),
            };
            if !seen_files.contains(&(source.root_id.clone(), source.path.clone())) {
                for companion in engine
                    .storage_file_with_sidecars(source, page, &cancelled)
                    .await?
                {
                    if seen_files.insert((companion.root_id.clone(), companion.path.clone())) {
                        selected.push(companion);
                    }
                }
            }
            if selected.len() > 100 {
                return Err(invalid());
            }
        }
        if selected.is_empty() {
            return Err(crate::AppError::new(
                "storage_transfer_source",
                "The selection contains no media files.",
            ));
        }
        let media_id = request
            .media_id
            .as_deref()
            .filter(|id| !id.trim().is_empty());
        let episode_group = request
            .episode_group
            .as_deref()
            .filter(|id| !id.trim().is_empty());
        let season = request.season;
        if season.is_some_and(|season| season > 99) {
            return Err(invalid());
        }
        let requested_kind = match request.type_name.as_deref() {
            Some("movie" | "电影") if season.is_none() && episode_group.is_none() => {
                Some("movie")
            }
            Some("tv" | "电视剧") => Some("tv"),
            None | Some("" | "auto" | "自动") => None,
            _ => return Err(invalid()),
        };
        let media = if let Some(id) = media_id {
            use crate::models::MetadataProviderKind::Tmdb;
            let source = request
                .media_source
                .as_deref()
                .filter(|source| !source.is_empty())
                .map(|source| super::parse_media_provider(source).ok_or_else(invalid))
                .transpose()?
                .unwrap_or(Tmdb);
            if source != Tmdb {
                return Err(invalid());
            }
            let id = super::parse_media_id(source, id).ok_or_else(invalid)?;
            let kind = match requested_kind {
                Some(kind) => kind,
                None => {
                    let path = Path::new(&selected[0].path);
                    let name = if crate::library::supported(path) {
                        crate::organize::recognition_name(path)
                    } else {
                        path.file_name()
                            .and_then(|name| name.to_str())
                            .unwrap_or_default()
                    };
                    let recognition = engine.recognition_words(&[])?.recognize(name)?;
                    if season.is_some()
                        || episode_group.is_some()
                        || recognition.season.is_some()
                        || !recognition.episodes.is_empty()
                    {
                        "tv"
                    } else {
                        "movie"
                    }
                }
            };
            crate::episode_groups::validate_selection(episode_group)?;
            let (provider, language) = engine.metadata_provider_snapshot(Some(source))?;
            let mut media = provider.details(id, kind, &language).await?;
            if media.id != id || media.kind != kind || media.provider != source {
                return Err(invalid());
            }
            media.episode_group = episode_group.map(str::to_owned);
            Some(engine.pin_episode_order(&media).await?)
        } else {
            if episode_group.is_some() {
                return Err(invalid());
            }
            None
        };
        let recognition = crate::workflows::StorageRecognition {
            history: None,
            episode_format: episode_format.as_ref(),
            media: media.as_ref(),
            season,
            kind: requested_kind,
            min_bytes: f64::from(request.min_filesize.unwrap_or_default()) * 1024.0 * 1024.0,
            scrape: request.scrape.unwrap_or(false),
            type_folder: request.library_type_folder,
            media_type_folder: None,
            category_folder: request.library_category_folder.unwrap_or(false),
            category_folders: None,
            skip_success: request.skip_success,
            skip_tv_extras,
            standalone_sidecars,
        };
        engine
            .organize_storage_selection(
                &selected,
                &target,
                &destination.root.revision,
                mode,
                request.preview,
                &recognition,
            )
            .await
    }
    .await;
    match result {
        Ok((success, data)) => {
            Json(json!({"success": success, "message": null, "data": data})).into_response()
        }
        Err(error) => {
            Json(json!({"success": false, "message": error.message, "data": null})).into_response()
        }
    }
}

async fn manual_music(
    engine: &std::sync::Arc<Engine>,
    request: ManualRequest,
) -> Result<(bool, Value)> {
    use crate::music::{
        library::MusicLibraryFile,
        organization::{MusicOrganizationKind, DEFAULT_MUSIC_NAMING_TEMPLATE},
    };

    if request
        .target_storage
        .as_deref()
        .is_some_and(|storage| !matches!(storage, "" | "local"))
        || request
            .transfer_type
            .as_deref()
            .is_some_and(|mode| !matches!(mode, "" | "link" | "copy"))
        || request
            .media_source
            .as_deref()
            .is_some_and(|source| !matches!(source, "" | "musicbrainz"))
        || request
            .music_type
            .as_deref()
            .is_some_and(|kind| !matches!(kind, "" | "album" | "recording"))
    {
        return Err(crate::AppError::new(
            "music_organization_selection",
            "Choose a local destination and confirmed MusicBrainz tracks.",
        ));
    }
    let files = request
        .fileitems
        .filter(|files| !files.is_empty())
        .unwrap_or_else(|| request.fileitem.into_iter().collect());
    if files.is_empty()
        || files.len() > 100
        || files.iter().any(|file| {
            file.storage
                .as_deref()
                .is_some_and(|storage| !matches!(storage, "" | "local"))
                || !Path::new(&file.path).is_absolute()
        })
    {
        return Err(crate::AppError::new(
            "music_organization_selection",
            "Choose up to 100 local music files.",
        ));
    }
    let inventory = engine.db.list::<MusicLibraryFile>("music_library_files")?;
    let album_batch = files.len() > 1
        && files
            .iter()
            .all(|file| file.kind.as_deref() == Some("file"));
    let recording = match request.music_type.as_deref() {
        Some("recording") => true,
        Some("album") => false,
        _ => !album_batch && files.iter().all(|file| file.kind.as_deref() != Some("dir")),
    };
    let mut selected = Vec::new();
    let mut seen = HashSet::new();
    let mut skipped = Vec::new();
    let completed: HashSet<_> = if request.skip_success {
        engine
            .music_organization_history()?
            .into_iter()
            .filter(|entry| entry.kind == MusicOrganizationKind::Audio)
            .map(|entry| entry.file_id)
            .collect()
    } else {
        HashSet::new()
    };
    let min_bytes = f64::from(request.min_filesize.unwrap_or_default()) * 1024.0 * 1024.0;
    for file in files {
        let path = crate::library::path_key(Path::new(&file.path));
        for item in &inventory {
            let candidate = crate::library::path_key(Path::new(&item.path));
            let matches = if file.kind.as_deref() == Some("dir") {
                Path::new(&candidate).starts_with(Path::new(&path))
            } else {
                candidate == path
            };
            if matches && (min_bytes == 0.0 || item.size > min_bytes) && seen.insert(&item.id) {
                if completed.contains(&item.id) {
                    skipped.push(json!({"source": item.path, "state": "skipped", "success": true}));
                } else {
                    selected.push(item.id.clone());
                }
            }
            if seen.len() > 100 {
                return Err(crate::AppError::new(
                    "music_organization_selection",
                    "Choose up to 100 local music files.",
                ));
            }
        }
    }
    if selected.is_empty() && !skipped.is_empty() {
        let total = skipped.len();
        return Ok((
            true,
            json!({"items": skipped, "summary": {"total": total, "success": total, "failed": 0}}),
        ));
    }
    let destination = super::storage::list(engine.clone(), "local", &request.target_path).await?;
    let path = Path::new(&destination.root.path).join(&destination.path);
    let plan = engine
        .preview_music_organization_with(
            selected,
            &path.to_string_lossy(),
            DEFAULT_MUSIC_NAMING_TEMPLATE,
            !album_batch,
            request.transfer_type.as_deref() == Some("copy"),
            move |sources| {
                for source in sources {
                    let candidate = &source.binding.candidate;
                    let media_id = if recording {
                        candidate.track.recording_id.as_deref()
                    } else {
                        Some(candidate.album.id.as_str())
                    };
                    if request
                        .media_id
                        .as_deref()
                        .filter(|id| !id.is_empty())
                        .is_some_and(|id| {
                            !media_id.is_some_and(|actual| actual.eq_ignore_ascii_case(id))
                        })
                        || request
                            .musicbrainz_release_id
                            .as_deref()
                            .filter(|id| !id.is_empty())
                            .is_some_and(|id| !candidate.release.id.eq_ignore_ascii_case(id))
                    {
                        return Err(crate::AppError::new(
                            "music_organization_selection",
                            "Confirm the selected MusicBrainz identity in the Music library.",
                        ));
                    }
                    if request.music_cue_enable == Some(false) && source.cue_sheet.is_some() {
                        return Err(crate::AppError::new(
                            "music_organization_cue",
                            "Enable CUE handling to organize the selected disc image.",
                        ));
                    }
                }
                Ok(())
            },
        )
        .await?;
    let mut items: Vec<_> = plan.entries.iter().map(|entry| json!({
        "source": entry.source, "target": entry.destination,
        "target_dir": Path::new(&entry.destination).parent(),
        "state": if plan.can_execute { "accepted" } else { "manual_review" },
        "success": plan.can_execute,
        "music": {"title": entry.binding.candidate.track.title, "album": entry.binding.candidate.album.title},
    })).collect();
    let success = skipped.len() + if plan.can_execute { items.len() } else { 0 };
    items.extend(skipped);
    let total = items.len();
    let job = if request.preview || !plan.can_execute {
        None
    } else {
        Some(engine.execute_music_organization(&plan.id, true).await?)
    };
    Ok((
        plan.can_execute,
        json!({
            "items": items, "summary": {"total": total, "success": success, "failed": total - success},
            "plan_id": plan.id, "job_id": job.map(|job| job.id),
        }),
    ))
}

pub(super) async fn manual_target(
    State(state): State<Transport>,
    headers: HeaderMap,
    Json(request): Json<ManualTarget>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    review_response(
        run_blocking(move || {
            let empty = json!({"target_storage": null, "target_path": null, "transfer_type": null,
            "scrape": false, "library_type_folder": false, "library_category_folder": false});
            if request
                .target_storage
                .as_deref()
                .is_some_and(|storage| !matches!(storage, "" | "local"))
            {
                return Ok(empty);
            }
            let records = engine.db.video_organization_history()?;
            let sources = manual_sources(request.sources, &records)?;
            let settings = engine.settings()?;
            let folders = engine.intake_sources()?;
            let roots = engine.storage_roots()?;
            let mut target = None;
            for (source, _) in &sources {
                let intake = folders
                    .iter()
                    .filter(|folder| {
                        let key = crate::library::path_key(Path::new(&folder.source_path));
                        Path::new(source).starts_with(key)
                    })
                    .max_by_key(|folder| Path::new(&folder.source_path).components().count());
                let (path, scrape) = if let Some(intake) = intake {
                    (intake.destination_path.as_str(), intake.scrape)
                } else if roots.iter().any(|root| {
                    root.available
                        && matches!(
                            root.kind,
                            crate::storage_browser::StorageRootKind::Downloads
                        )
                        && Path::new(source)
                            .starts_with(crate::library::path_key(Path::new(&root.path)))
                }) {
                    (
                        settings.library_path.as_str(),
                        settings.postprocessing.scrape,
                    )
                } else {
                    return Ok(empty);
                };
                if path.is_empty() || target.is_some_and(|previous| previous != (path, scrape)) {
                    return Ok(empty);
                }
                target = Some((path, scrape));
            }
            Ok(target.map_or(empty, |(path, scrape)| json!({
            "target_storage": "local", "target_path": path, "transfer_type": "copy",
            "scrape": scrape, "library_type_folder": false, "library_category_folder": false,
        })))
        })
        .await,
    )
}

fn manual_sources(
    request: ManualHistory,
    records: &[crate::db::VideoOrganizationRecord],
) -> Result<Vec<(String, bool)>> {
    let ids = request
        .logids
        .filter(|ids| !ids.is_empty())
        .unwrap_or_else(|| request.logid.into_iter().collect());
    if !ids.is_empty() {
        let mut sources = Vec::new();
        for id in ids {
            let record = records
                .iter()
                .find(|record| record.item.id == id)
                .ok_or_else(|| {
                    crate::AppError::new("not_found", "Organization history record not found.")
                })?;
            if let Some(source) = &record.source {
                sources.push((crate::library::path_key(Path::new(source)), false));
            }
        }
        return Ok(sources);
    }
    let files = request
        .fileitems
        .filter(|files| !files.is_empty())
        .unwrap_or_else(|| request.fileitem.into_iter().collect());
    let mut sources = Vec::new();
    for file in files {
        if file
            .storage
            .as_deref()
            .is_some_and(|storage| storage != "local")
            || file.path.trim().is_empty()
            || file.path.len() > 4096
            || file.path.chars().any(char::is_control)
        {
            return Ok(Vec::new());
        }
        sources.push((
            crate::library::path_key(Path::new(&file.path)),
            file.kind.as_deref() == Some("dir"),
        ));
    }
    Ok(sources)
}

pub(super) async fn manual_history(
    State(state): State<Transport>,
    headers: HeaderMap,
    Json(request): Json<ManualHistory>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let result = run_blocking(move || {
        let records = engine.db.video_organization_history()?;
        let sources = manual_sources(request, &records)?;
        let count = records
            .iter()
            .filter(|record| {
                record.source.as_ref().is_some_and(|source| {
                    let source = crate::library::path_key(Path::new(source));
                    sources.iter().any(|(input, folder)| {
                        *input == source || (*folder && Path::new(&source).starts_with(input))
                    })
                })
            })
            .count();
        Ok(json!({"reorganize": count > 0, "history_count": count}))
    })
    .await;
    match result {
        Ok(data) => Json(json!({"success": true, "message": null, "data": data})).into_response(),
        Err(error) => {
            Json(json!({"success": false, "message": error.message, "data": null})).into_response()
        }
    }
}

pub(super) async fn recommend_format(
    State(state): State<Transport>,
    headers: HeaderMap,
    Json(request): Json<FormatRequest>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let result = async {
        use crate::recognize::episode_format::recommendation::{format_error, recommend};
        let selected = request.fileitems.unwrap_or_default();
        let anchor = selected
            .first()
            .or(request.fileitem.as_ref())
            .ok_or_else(format_error)?;
        let storage = anchor.storage.as_deref().unwrap_or("local");
        let path = anchor.path.replace('\\', "/");
        let folder = if anchor.kind.as_deref() == Some("dir") {
            path.as_str()
        } else {
            path.rsplit_once('/').map_or(
                "",
                |(parent, _)| if parent.is_empty() { "/" } else { parent },
            )
        };
        let mut names = std::collections::HashSet::new();
        for file in &selected {
            if file.kind.as_deref() != Some("file")
                || file.storage.as_deref().unwrap_or("local") != storage
            {
                return Err(format_error());
            }
            let path = file.path.replace('\\', "/");
            let (parent, name) = path.rsplit_once('/').unwrap_or(("", &path));
            if (if parent.is_empty() && path.starts_with('/') {
                "/"
            } else {
                parent
            }) != folder
            {
                return Err(format_error());
            }
            names.insert(name.to_owned());
        }
        let page = super::storage::list(engine.clone(), storage, folder).await?;
        if page.truncated {
            return Err(format_error());
        }
        recommend(&engine, page.entries, &names)
    }
    .await;
    match result {
        Ok(data) => Json(json!({"success": true, "message": null, "data": data})).into_response(),
        Err(error) => {
            Json(json!({"success": false, "message": error.message, "data": null})).into_response()
        }
    }
}

#[derive(Deserialize)]
pub(super) struct NameQuery {
    path: String,
    filetype: String,
}

pub(super) async fn name(
    State(state): State<Transport>,
    headers: HeaderMap,
    Query(query): Query<NameQuery>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let result = async {
        use crate::{
            library::matching::hints,
            naming::{self, RenderContext, Renderer},
            AppError,
        };
        if query.path.len() > 4096 || query.path.chars().any(char::is_control) {
            return Err(AppError::new("validation", "Enter a valid media path."));
        }
        let path = query.path.replace('\\', "/");
        let path = Path::new(&path);
        let filename = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| AppError::new("validation", "Enter a media filename."))?;
        let words = engine.recognition_words(&[])?;
        let hints = hints::infer(Path::new(""), path, &words)?;
        let media = super::recognition::find_media(&engine, &hints.recognition, None, hints.tmdb)
            .await?
            .ok_or_else(|| {
                AppError::new("media_not_found", "The media could not be identified.")
            })?;
        let settings = engine.settings()?;
        let catalog = if naming::needs_catalog(&settings.naming, &media) {
            let season = (media.kind == "tv" && naming::needs_season_catalog(&settings.naming))
                .then(|| hints.recognition.season.unwrap_or(1));
            Some(
                engine
                    .naming_catalog(&media, season.as_slice(), &settings.language)
                    .await?,
            )
        } else {
            None
        };
        let customization = engine.naming_customization_matcher()?;
        let output = Renderer::new(&settings.naming)?.path_in_context(
            &settings.naming,
            &media,
            filename,
            false,
            RenderContext {
                recognition: Some(&hints.recognition),
                classification: None,
                catalog: catalog.as_ref(),
                customization: &customization,
            },
        )?;
        let selected = if query.filetype == "dir" {
            let folder = output.parent().unwrap_or(&output);
            if media.kind == "tv"
                && folder
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.to_ascii_lowercase().starts_with("season "))
            {
                folder.parent().unwrap_or(folder)
            } else {
                folder
            }
        } else {
            output.as_path()
        };
        selected
            .file_name()
            .and_then(|name| name.to_str())
            .map(str::to_owned)
            .ok_or_else(|| AppError::new("naming", "The naming template did not produce a name."))
    }
    .await;
    match result {
        Ok(name) => {
            Json(json!({"success": true, "message": null, "data": {"name": name}})).into_response()
        }
        Err(error) => {
            Json(json!({"success": false, "message": error.message, "data": null})).into_response()
        }
    }
}

#[derive(Serialize)]
struct QueueGroup {
    media: Option<Value>,
    season: Option<u32>,
    tasks: Vec<Value>,
}

pub(super) async fn queue(State(state): State<Transport>, headers: HeaderMap) -> Response {
    read(state, headers, None).await
}

#[derive(Deserialize)]
pub(super) struct ReviewPage {
    state: Option<String>,
    page: Option<usize>,
    page_size: Option<usize>,
}

pub(super) async fn manual_reviews(
    State(state): State<Transport>,
    headers: HeaderMap,
    Query(query): Query<ReviewPage>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let wanted = match query.state.as_deref() {
        None | Some("manual_review") => PostprocessState::Review,
        Some("retry_wait") => PostprocessState::Queued,
        _ => {
            return api_error(
                StatusCode::BAD_REQUEST,
                "validation",
                "Choose a transfer review state.",
            )
        }
    };
    let page = query.page.unwrap_or(1).max(1);
    let page_size = query.page_size.unwrap_or(30).clamp(1, 100);
    review_response(
        run_blocking(move || {
            let mut tasks = engine.postprocess_tasks()?;
            tasks.retain(|task| task.state == wanted);
            tasks.sort_unstable_by(|a, b| b.updated_at.cmp(&a.updated_at).then(b.id.cmp(&a.id)));
            let total = tasks.len();
            let mut items = Vec::new();
            for task in tasks
                .into_iter()
                .skip((page - 1).saturating_mul(page_size))
                .take(page_size)
            {
                items.push(review_data(&engine, &engine.postprocess_detail(&task.id)?)?);
            }
            Ok(json!({"items": items, "total": total, "page": page, "page_size": page_size}))
        })
        .await,
    )
}

pub(super) async fn manual_review(
    State(state): State<Transport>,
    headers: HeaderMap,
    RoutePath(id): RoutePath<String>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    review_response(
        run_blocking(move || {
            let detail = engine.postprocess_detail(&id)?;
            if !matches!(
                detail.task.state,
                PostprocessState::Review | PostprocessState::Queued
            ) {
                return Err(crate::AppError::new(
                    "not_found",
                    "Transfer review not found.",
                ));
            }
            review_data(&engine, &detail)
        })
        .await,
    )
}

#[derive(Deserialize)]
pub(super) struct ReviewDecision {
    operation_id: String,
    decision: String,
}

pub(super) async fn resume_manual_review(
    State(state): State<Transport>,
    headers: HeaderMap,
    RoutePath(id): RoutePath<String>,
    Json(request): Json<ReviewDecision>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    review_response(
        run_blocking(move || {
            let detail = engine.postprocess_detail(&id)?;
            let (operation_id, revision) = review_revision(&detail.task);
            if operation_id != request.operation_id || request.decision != "not_applied" {
                return Err(crate::AppError::new(
                    "postprocess_state",
                    "Reload the review and choose retry for an unapplied step.",
                ));
            }
            engine.retry_postprocess_revision(&id, false, Some(&detail.task.updated_at))?;
            Ok(json!({
                "task_id": id, "operation_id": operation_id, "decision": request.decision,
                "state": "retry_wait", "review_revision": revision,
            }))
        })
        .await,
    )
}

fn review_revision(task: &PostprocessTask) -> (String, i64) {
    let revision = chrono::DateTime::parse_from_rfc3339(&task.updated_at)
        .map(|time| time.timestamp_micros())
        .unwrap_or_default();
    (format!("{}-{revision}", task.id), revision)
}

fn review_data(engine: &Engine, detail: &PostprocessDetail) -> Result<Value> {
    let task = &detail.task;
    let download = engine.db.get::<DownloadTask>("download_tasks", &task.id)?;
    let source = detail
        .organization
        .as_ref()
        .and_then(|plan| plan.entries.first())
        .map(|entry| entry.source.as_str())
        .or_else(|| detail.scrapes.first().map(|plan| plan.source.as_str()))
        .or_else(|| {
            download
                .as_ref()
                .and_then(|task| task.content_path.as_deref())
        });
    let (operation_id, revision) = review_revision(task);
    Ok(json!({
        "task_id": task.id,
        "source": {"storage": "local", "path": source.unwrap_or_default()},
        "state": if task.state == PostprocessState::Review { "manual_review" } else { "retry_wait" },
        "step": {"operation_id": operation_id, "kind": task.phase, "intent": {"title": task.title},
            "evidence": null, "error": task.error_code},
        "review_revision": revision,
    }))
}

fn review_response(result: Result<Value>) -> Response {
    match result {
        Ok(data) => Json(json!({"success": true, "message": null, "data": data})).into_response(),
        Err(error) => {
            let status = match error.code.as_str() {
                "not_found" => StatusCode::NOT_FOUND,
                "busy" | "postprocess_state" => StatusCode::CONFLICT,
                _ => StatusCode::BAD_REQUEST,
            };
            api_error(status, &error.code, &error.message)
        }
    }
}

#[derive(Deserialize)]
pub(super) struct QueueFile {
    path: String,
}

pub(super) async fn remove_queue(
    State(state): State<Transport>,
    headers: HeaderMap,
    Json(file): Json<QueueFile>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let path = file.path;
    if path.trim().is_empty() || path.len() > 4096 || path.chars().any(char::is_control) {
        return api_error(
            StatusCode::BAD_REQUEST,
            "validation",
            "Choose a queued source path.",
        );
    }
    let result = run_blocking(move || {
        let tasks: HashMap<_, _> = engine
            .download_history()?
            .tasks
            .into_iter()
            .map(|task| (task.id.clone(), task))
            .collect();
        let mut matching = Vec::new();
        for item in engine.postprocess_tasks()?.into_iter().filter(|item| {
            item.phase == PostprocessPhase::Organization
                && matches!(
                    item.state,
                    PostprocessState::Queued | PostprocessState::Running
                )
        }) {
            if tasks
                .get(&item.id)
                .and_then(|task| task.content_path.as_deref())
                == Some(path.as_str())
            {
                matching.push((
                    item.id,
                    item.state == PostprocessState::Running,
                    item.job_id,
                    None,
                ));
            }
        }
        for item in engine
            .active_music_processing()?
            .into_iter()
            .filter(|item| {
                matches!(
                    item.phase,
                    MusicProcessingPhase::Scan
                        | MusicProcessingPhase::Recognition
                        | MusicProcessingPhase::Organization
                )
            })
        {
            let source = item
                .source
                .as_ref()
                .map(|source| source.path.as_str())
                .or_else(|| {
                    tasks
                        .get(&item.task_id)
                        .and_then(|task| task.content_path.as_deref())
                });
            if source == Some(path.as_str()) {
                matching.push((
                    item.task_id,
                    item.state == MusicProcessingState::Running,
                    item.job_id,
                    Some(item.revision),
                ));
            }
        }
        match matching.as_slice() {
            [(_, true, Some(job), _)] => engine.cancel_job(job),
            [(id, false, _, Some(revision))] => engine.skip_music_processing(id, revision),
            [(id, false, _, None)] => engine.skip_postprocess(id),
            [] => Ok(()),
            _ => Err(crate::AppError::new(
                "transfer_queue",
                "The queue changed or multiple tasks use this path.",
            )),
        }
    })
    .await;
    match result {
        Ok(()) => Json(json!({"success": true, "message": null, "data": null})).into_response(),
        Err(error) => api_error(StatusCode::CONFLICT, &error.code, &error.message),
    }
}

pub(super) async fn run(State(state): State<Transport>, headers: HeaderMap) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    match engine.schedule_postprocessing() {
        Ok(()) => Json(json!({"success": true, "message": null, "data": null})).into_response(),
        Err(error) => {
            Json(json!({"success": false, "message": error.message, "data": null})).into_response()
        }
    }
}

pub(super) async fn queue_page(
    State(state): State<Transport>,
    headers: HeaderMap,
    Query(query): Query<NotificationPage>,
) -> Response {
    read(state, headers, Some(query)).await
}

async fn read(state: Transport, headers: HeaderMap, page: Option<NotificationPage>) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return api_error(
            StatusCode::TOO_MANY_REQUESTS,
            "remote_busy",
            "Too many remote requests are running.",
        );
    };
    match run_blocking(move || snapshot(&engine)).await {
        Ok(items) => match page {
            None => Json(items).into_response(),
            Some(query) => {
                let page = query.page.unwrap_or(1);
                let count = query.count.unwrap_or(100);
                if page == 0 || !(1..=200).contains(&count) {
                    return api_error(
                        StatusCode::UNPROCESSABLE_ENTITY,
                        "validation",
                        "Choose a positive page and a count between 1 and 200.",
                    );
                }
                let total = items.len();
                let items: Vec<_> = items
                    .into_iter()
                    .skip((page - 1).saturating_mul(count))
                    .take(count)
                    .collect();
                Json(json!({"items": items, "total": total, "page": page, "count": count}))
                    .into_response()
            }
        },
        Err(error) => api_error(StatusCode::SERVICE_UNAVAILABLE, &error.code, &error.message),
    }
}

fn snapshot(engine: &Engine) -> Result<Vec<QueueGroup>> {
    let clients: HashMap<_, _> = route_downloaders(engine)?
        .into_iter()
        .map(|(id, name, _)| (id, name))
        .collect();
    let mut downloads: HashMap<_, _> = engine
        .download_history()?
        .tasks
        .into_iter()
        .map(|task| (task.id.clone(), task))
        .collect();
    let mut video = engine.postprocess_tasks()?;
    video.sort_by(|left, right| {
        left.created_at
            .cmp(&right.created_at)
            .then(left.id.cmp(&right.id))
    });
    let mut groups: Vec<QueueGroup> = Vec::new();
    let mut media_groups = HashMap::new();
    for item in video {
        if item.phase != PostprocessPhase::Organization
            || !matches!(
                item.state,
                PostprocessState::Queued | PostprocessState::Running
            )
        {
            continue;
        }
        let Some(download) = downloads.remove(&item.id) else {
            continue;
        };
        let season = download
            .media
            .as_ref()
            .filter(|media| media.kind == "tv")
            .and_then(|_| crate::recognize::recognize(&download.release_title).season);
        let group = if let Some(media) = download.media.as_ref() {
            let key = (
                media.provider,
                media.kind.clone(),
                media.id,
                season,
                media.episode_group.clone(),
            );
            *media_groups.entry(key).or_insert_with(|| {
                let index = groups.len();
                groups.push(QueueGroup {
                    media: Some(json!({
                        "media_source": super::media_provider_name(media.provider),
                        "media_id": media.id.to_string(), "title": media.title, "year": media.year,
                        "title_year": if media.year.is_empty() { media.title.clone() } else { format!("{} ({})", media.title, media.year) },
                        "type": super::history_kind_name(&media.kind),
                        "poster_path": media.poster,
                        "episode_run_time": media.facts.runtime.filter(|_| media.kind == "tv").into_iter().collect::<Vec<_>>(),
                        "origin_country": media.facts.countries.as_deref().unwrap_or_default(),
                    })),
                    season,
                    tasks: Vec::new(),
                });
                index
            })
        } else {
            groups.push(QueueGroup {
                media: None,
                season,
                tasks: Vec::new(),
            });
            groups.len() - 1
        };
        groups[group].tasks.push(task_json(
            &download,
            None,
            item.state == PostprocessState::Running,
            &clients,
        ));
    }
    let mut music = engine.active_music_processing()?;
    music.sort_by(|left, right| {
        left.created_at
            .cmp(&right.created_at)
            .then(left.task_id.cmp(&right.task_id))
    });
    for item in music {
        if !matches!(
            item.phase,
            MusicProcessingPhase::Scan
                | MusicProcessingPhase::Recognition
                | MusicProcessingPhase::Organization
        ) {
            continue;
        }
        let Some(download) = downloads.remove(&item.task_id) else {
            continue;
        };
        let source = item
            .source
            .as_ref()
            .map(|source| (source.path.as_str(), source.is_directory));
        groups.push(QueueGroup {
            media: Some(json!({"title": item.title, "type": "音乐"})),
            season: None,
            tasks: vec![task_json(
                &download,
                source,
                item.state == MusicProcessingState::Running,
                &clients,
            )],
        });
    }
    Ok(groups)
}

fn task_json(
    download: &DownloadTask,
    source: Option<(&str, bool)>,
    running: bool,
    clients: &HashMap<String, String>,
) -> Value {
    let path = source
        .map(|(path, _)| path)
        .or(download.content_path.as_deref());
    let name = path
        .and_then(|path| path.rsplit(['/', '\\']).find(|part| !part.is_empty()))
        .unwrap_or(&download.release_title);
    let downloader = download
        .downloader_id
        .as_deref()
        .unwrap_or(crate::downloads::connections::LEGACY);
    json!({
        "fileitem": {
            "path": path, "name": name,
            "storage": source.map(|_| "local"),
            "type": source.map(|(_, directory)| if directory { "dir" } else { "file" }),
            "extension": Path::new(name).extension().and_then(|value| value.to_str()),
        },
        "downloader": clients.get(downloader),
        "download_hash": download.torrent_hash.as_deref().or(download.info_hash.as_deref()),
        "state": if running { "running" } else { "waiting" },
    })
}
