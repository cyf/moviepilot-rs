use super::{api_error, media_provider_name, route_api_context, Transport};
use crate::{
    agent::ModelProtocol, backups::DatabaseBackup, db::run_blocking,
    models::NotificationChannelKind, AppError,
};
use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};

struct NetworkTarget<'a> {
    id: &'static str,
    name: &'static str,
    icon: &'static str,
    provider: &'static str,
    endpoint: &'a str,
}

fn network_targets(settings: &crate::models::Settings) -> Vec<NetworkTarget<'_>> {
    [
        (
            "tmdb_api",
            "TMDB API",
            "tmdb",
            "tmdb",
            settings.tmdb_url.as_str(),
        ),
        (
            "tvdb_api",
            "TVDB API",
            "tvdb",
            "tvdb",
            settings.tvdb_url.as_str(),
        ),
        (
            "douban_api",
            "Douban",
            "douban",
            "douban",
            settings.douban_url.as_str(),
        ),
        (
            "bangumi_api",
            "Bangumi",
            "bangumi",
            "bangumi",
            settings.bangumi_url.as_str(),
        ),
        (
            "anilist_api",
            "AniList",
            "anilist",
            "anilist",
            settings.anilist_url.as_str(),
        ),
        (
            "imdb_api",
            "IMDb",
            "imdb",
            "imdb",
            settings.imdb_suggestion_url.as_str(),
        ),
        (
            "prowlarr",
            "Prowlarr",
            "prowlarr",
            "prowlarr",
            settings.prowlarr_url.as_str(),
        ),
    ]
    .into_iter()
    .filter(|(_, _, _, _, endpoint)| !endpoint.is_empty())
    .map(|(id, name, icon, provider, endpoint)| NetworkTarget {
        id,
        name,
        icon,
        provider,
        endpoint,
    })
    .collect()
}

#[derive(Deserialize)]
pub(super) struct NetworkQuery {
    target_id: Option<String>,
    url: Option<String>,
}

pub(super) async fn network_targets_list(
    State(state): State<Transport>,
    headers: HeaderMap,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    match engine.settings() {
        Ok(settings) => {
            let data = network_targets(&settings).into_iter().filter_map(|target| {
                let url = url::Url::parse(target.endpoint).ok()?;
                let address = url.origin().ascii_serialization();
                Some(json!({"id": target.id, "name": target.name, "icon": target.icon, "address": address}))
            }).collect::<Vec<_>>();
            Json(json!({"success": true, "data": data})).into_response()
        }
        Err(error) => api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &error.code,
            &error.message,
        ),
    }
}

pub(super) async fn network_probe(
    State(state): State<Transport>,
    headers: HeaderMap,
    Query(query): Query<NetworkQuery>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let result = async {
        let settings = engine.settings()?;
        let targets = network_targets(&settings);
        let target = if let Some(id) = query.target_id.as_deref() {
            targets.iter().find(|target| target.id == id)
        } else {
            targets
                .iter()
                .find(|target| query.url.as_deref() == Some(target.endpoint))
        }
        .ok_or_else(|| AppError::new("validation", "Choose a configured network test target."))?;
        let start = std::time::Instant::now();
        tokio::time::timeout(
            std::time::Duration::from_secs(20),
            engine.test_connection(target.provider),
        )
        .await
        .map_err(|_| AppError::new("remote_timeout", "The connection check timed out."))??;
        Ok::<_, AppError>(start.elapsed().as_millis() as u64)
    }
    .await;
    match result {
        Ok(time) => Json(json!({"success": true, "data": {"time": time}})).into_response(),
        Err(error) => {
            Json(json!({"success": false, "message": error.message, "data": null})).into_response()
        }
    }
}

#[derive(Deserialize)]
pub(super) struct GlobalQuery {
    token: Option<String>,
}

pub(super) async fn global(Query(query): Query<GlobalQuery>) -> Response {
    if query.token.as_deref() != Some("moviepilot") {
        return StatusCode::FORBIDDEN.into_response();
    }
    Json(json!({"success": true, "data": {
        "TMDB_IMAGE_DOMAIN": "image.tmdb.org",
        "BANGUMI_IMAGE_DOMAIN": "lain.bgm.tv",
        "BANGUMI_PROXY_ENABLE": false,
        "GLOBAL_IMAGE_CACHE": false,
        "BACKEND_VERSION": concat!("v", env!("CARGO_PKG_VERSION")),
    }}))
    .into_response()
}

pub(super) async fn user(State(state): State<Transport>, headers: HeaderMap) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    match run_blocking(move || {
        let settings = engine.settings()?;
        let ready = engine
            .model_providers()?
            .into_iter()
            .filter(|provider| {
                provider.config.enabled
                    && (!provider.config.credential_required || provider.credential_saved)
            })
            .collect::<Vec<_>>();
        let enabled = ready.len() == 1;
        let audio = enabled
            && ready.first().is_some_and(|provider| {
                matches!(
                    provider.config.protocol,
                    ModelProtocol::OpenaiChat | ModelProtocol::OpenaiResponses
                )
            });
        let provider = media_provider_name(settings.metadata_provider);
        Ok(json!({
            "AI_AGENT_ENABLE": enabled,
            "LLM_SUPPORT_AUDIO_INPUT": audio,
            "LLM_SUPPORT_AUDIO_OUTPUT": audio,
            "AI_RECOMMEND_ENABLED": enabled && engine.search_recommendations_enabled()?,
            "RECOGNIZE_SOURCE": provider,
            "SEARCH_SOURCE": provider,
            "MUSIC_CUE_ENABLE": settings.music_cue_enable,
        }))
    })
    .await
    {
        Ok(data) => Json(json!({"success": true, "data": data})).into_response(),
        Err(error) => api_error(StatusCode::SERVICE_UNAVAILABLE, &error.code, &error.message),
    }
}

pub(super) async fn public_setting(
    State(state): State<Transport>,
    Path(key): Path<String>,
    headers: HeaderMap,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let value = run_blocking(move || match key.as_str() {
        "Directories" => Ok(json!(super::storage::configured_directories(
            &engine,
            Default::default()
        )?)),
        "Storages" => Ok(json!(engine
            .storage_connections()?
            .into_iter()
            .filter(|connection| connection.config.enabled)
            .map(
                |connection| json!({"name": connection.config.name, "type": connection.config.kind})
            )
            .collect::<Vec<_>>())),
        "IndexerSites" => Ok(json!(engine
            .sites()?
            .into_iter()
            .filter(|site| site.config.enabled)
            .map(|site| site.config.id)
            .collect::<Vec<_>>())),
        _ => Err(AppError::new("not_found", "The setting is unavailable.")),
    })
    .await;
    match value {
        Ok(value) => Json(json!({"success": true, "data": {"value": value}})).into_response(),
        Err(error) => {
            let status = if error.code == "not_found" {
                StatusCode::NOT_FOUND
            } else {
                StatusCode::INTERNAL_SERVER_ERROR
            };
            api_error(status, &error.code, &error.message)
        }
    }
}

pub(super) async fn setting(
    State(state): State<Transport>,
    Path(key): Path<String>,
    headers: HeaderMap,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let result = run_blocking(move || setting_value(&engine, &key)).await;
    match result {
        Ok(value) => Json(json!({"success": true, "data": {"value": value}})).into_response(),
        Err(error) => api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &error.code,
            &error.message,
        ),
    }
}

fn setting_value(engine: &crate::Engine, key: &str) -> crate::Result<Value> {
    match key {
        "RECOGNIZE_SOURCE" | "SEARCH_SOURCE" => {
            Ok(json!(media_provider_name(engine.settings()?.metadata_provider)))
        }
        "MUSIC_CUE_ENABLE" => Ok(json!(engine.settings()?.music_cue_enable)),
        "AI_RECOMMEND_ENABLED" => Ok(json!(engine.search_recommendations_enabled()?)),
        "TransferExcludeWords" => Ok(json!(engine.transfer_exclude_words()?)),
        "Customization" => Ok(json!(engine.naming_customization()?)),
        "CustomReleaseGroups" => Ok(json!(engine.settings()?.custom_release_groups)),
        "Notifications" => Ok(json!(engine.notification_channels()?.into_iter().map(|channel| {
            let config = channel.config;
            let kind = match config.kind {
                NotificationChannelKind::Desktop => "desktop",
                NotificationChannelKind::Telegram => "telegram",
                NotificationChannelKind::Slack => "slack",
                NotificationChannelKind::Discord => "discord",
                NotificationChannelKind::Webhook => "webhook",
                NotificationChannelKind::Qq => "qqbot",
                NotificationChannelKind::Wechat => "wechat",
                NotificationChannelKind::WechatClawBot => "wechatclawbot",
                NotificationChannelKind::DingTalk => "dingtalk",
                NotificationChannelKind::Feishu => "feishu",
                NotificationChannelKind::SynologyChat => "synologychat",
                NotificationChannelKind::VoceChat => "vocechat",
                NotificationChannelKind::WebPush => "webpush",
            };
            json!({"id": config.id, "name": config.name, "type": kind, "enabled": config.enabled, "config": {}, "switchs": []})
        }).collect::<Vec<_>>())),
        _ => Ok(Value::Null),
    }
}

const SETTINGS: &[(&str, &str, &str, &str, bool)] = &[
    ("RECOGNIZE_SOURCE", "settings", "metadata", "string", false),
    ("SEARCH_SOURCE", "settings", "metadata", "string", false),
    ("MUSIC_CUE_ENABLE", "settings", "music", "boolean", false),
    (
        "AI_RECOMMEND_ENABLED",
        "settings",
        "assistant",
        "boolean",
        true,
    ),
    (
        "TransferExcludeWords",
        "systemconfig",
        "transfer",
        "array",
        true,
    ),
    (
        "Customization",
        "systemconfig",
        "recognition_words",
        "array",
        true,
    ),
    (
        "CustomReleaseGroups",
        "systemconfig",
        "recognition_words",
        "array",
        true,
    ),
    (
        "Notifications",
        "systemconfig",
        "notification",
        "array",
        false,
    ),
];

#[derive(Deserialize)]
pub(super) struct SettingsQuery {
    setting_key: Option<String>,
    keyword: Option<String>,
    group: Option<String>,
    source: Option<String>,
    offset: Option<usize>,
    limit: Option<usize>,
    include_value: Option<bool>,
    include_values: Option<bool>,
}

fn settings_reply(result: crate::Result<Value>) -> Response {
    match result {
        Ok(value) => Json(json!({"success": true, "data": value})),
        Err(error) => Json(json!({"success": false, "message": error.message, "data": null})),
    }
    .into_response()
}

pub(super) async fn settings_contracts(
    State(state): State<Transport>,
    headers: HeaderMap,
    uri: axum::http::Uri,
    Query(query): Query<SettingsQuery>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let catalog = uri.path().ends_with("/catalog");
    let describe = uri
        .path()
        .split_once("/describe/")
        .map(|(_, key)| key.to_owned());
    settings_reply(
        run_blocking(move || {
            let offset = query.offset.unwrap_or_default();
            let limit = query.limit.unwrap_or(100);
            if !(1..=500).contains(&limit)
                || query
                    .source
                    .as_deref()
                    .is_some_and(|source| !matches!(source, "settings" | "systemconfig"))
            {
                return Err(AppError::new(
                    "validation",
                    "Check the setting source and result count.",
                ));
            }
            let key = describe.as_ref().or(query.setting_key.as_ref());
            let include_values = !catalog
                && query
                    .include_value
                    .or(query.include_values)
                    .unwrap_or(key.is_some());
            let keyword = query.keyword.map(|keyword| keyword.to_lowercase());
            let records: Vec<_> = SETTINGS
                .iter()
                .filter(|(name, source, group, _, _)| {
                    if let Some(key) = key {
                        return name.eq_ignore_ascii_case(key);
                    }
                    query.source.as_deref().is_none_or(|value| value == *source)
                        && query.group.as_deref().is_none_or(|value| {
                            value == "all" || value == *group || value == *source
                        })
                        && keyword.as_ref().is_none_or(|keyword| {
                            name.to_lowercase().contains(keyword) || group.contains(keyword)
                        })
                })
                .collect();
            if key.is_some() && records.is_empty() {
                return Err(AppError::new("not_found", "The setting is unavailable."));
            }
            let matched_count = records.len();
            let mut items = Vec::new();
            for &(name, source, group, shape, writable) in
                records.into_iter().skip(offset).take(limit)
            {
                let operations = update_operations(name, writable);
                let mut item = json!({
                    "setting_key": name, "source": source, "group": group, "label": name,
                    "generic_write_allowed": writable, "update_operations": operations
                });
                if !catalog {
                    let value = setting_value(&engine, name)?;
                    item["revision"] = json!(crate::db::setting_revision(&value)?);
                    item["definition"] = json!({
                        "declared_type": shape, "generic_write_allowed": writable,
                        "update_operations": operations, "persistence": "database:fjall",
                        "sensitive": name == "Notifications", "value_schema": {"type": shape}
                    });
                    if include_values {
                        item["value"] = value;
                    }
                }
                items.push(item);
            }
            if describe.is_some() {
                return items
                    .pop()
                    .ok_or_else(|| AppError::new("not_found", "The setting is unavailable."));
            }
            Ok(json!({
                "matched_count": matched_count, "returned_count": items.len(), "offset": offset,
                "limit": limit, "has_more": offset.saturating_add(items.len()) < matched_count,
                "include_values": include_values, "show_secrets": false, "settings": items
            }))
        })
        .await,
    )
}

pub(super) async fn save_setting(
    State(state): State<Transport>,
    Path(key): Path<String>,
    headers: HeaderMap,
    Json(value): Json<Value>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    if !SETTINGS.iter().any(|spec| spec.0 == key && spec.4) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let result =
        run_blocking(move || replace_setting(&engine, &key, value, None).map(|_| Value::Null))
            .await;
    if let Err(error) = &result {
        if error.code == "validation" {
            return api_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                &error.code,
                &error.message,
            );
        }
    }
    settings_reply(result)
}

#[derive(Deserialize)]
pub(super) struct SettingsUpdate {
    setting_key: String,
    #[serde(default)]
    value: Value,
    operation: Option<String>,
    expected_revision: Option<String>,
    #[serde(default)]
    match_value: Value,
}

pub(super) async fn update_setting(
    State(state): State<Transport>,
    headers: HeaderMap,
    Json(update): Json<SettingsUpdate>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let result = run_blocking(move || {
        let &(key, source, group, _, _) = SETTINGS
            .iter()
            .find(|spec| spec.0.eq_ignore_ascii_case(&update.setting_key) && spec.4)
            .ok_or_else(|| AppError::new("validation", "Choose a writable system setting."))?;
        let operation = update.operation.as_deref().unwrap_or("replace");
        if !update_operations(key, true).contains(&operation) {
            return Err(AppError::new(
                "validation",
                "Choose an operation supported by this setting.",
            ));
        }
        let (previous, saved) = if operation == "replace" {
            replace_setting(
                &engine,
                key,
                update.value,
                update.expected_revision.as_deref(),
            )?
        } else {
            let current = setting_value(&engine, key)?;
            crate::db::check_setting_revision(&current, update.expected_revision.as_deref())?;
            let revision = crate::db::setting_revision(&current)?;
            let mut items: Vec<String> = serde_json::from_value(current)?;
            let target = update
                .match_value
                .as_str()
                .or_else(|| update.value.as_str())
                .ok_or_else(|| AppError::new("validation", "Provide a text pattern."))?;
            if operation == "remove_list_item" {
                items.retain(|item| item != target);
            } else {
                let value = update
                    .value
                    .as_str()
                    .ok_or_else(|| AppError::new("validation", "Provide a text pattern."))?;
                if let Some(item) = items.iter_mut().find(|item| item.as_str() == target) {
                    *item = value.to_owned();
                } else {
                    items.push(value.to_owned());
                }
            }
            replace_setting(&engine, key, json!(items), Some(&revision))?
        };
        Ok(json!({
            "changed": previous != saved, "operation": operation,
            "setting": {"setting_key": key, "label": key, "source": source, "group": group},
            "previous_revision": crate::db::setting_revision(&previous)?,
            "revision": crate::db::setting_revision(&saved)?,
            "values_redacted": false, "previous_value": previous, "saved_value": saved,
        }))
    })
    .await;
    if let Err(error) = &result {
        if matches!(error.code.as_str(), "setting_changed" | "database_conflict") {
            return api_error(StatusCode::CONFLICT, &error.code, &error.message);
        }
    }
    settings_reply(result)
}

fn update_operations(name: &str, writable: bool) -> &'static [&'static str] {
    match (name, writable) {
        (_, false) => &[],
        ("TransferExcludeWords", true) => &["replace", "upsert_list_item", "remove_list_item"],
        (_, true) => &["replace"],
    }
}

fn replace_setting(
    engine: &crate::Engine,
    key: &str,
    value: Value,
    expected: Option<&str>,
) -> crate::Result<(Value, Value)> {
    if key == "AI_RECOMMEND_ENABLED" {
        let enabled = value
            .as_bool()
            .ok_or_else(|| AppError::new("validation", "Use a boolean value."))?;
        return Ok((
            json!(engine.set_search_recommendations_enabled(enabled, expected)?),
            value,
        ));
    }
    let patterns = match value {
        Value::Null => Vec::new(),
        Value::String(value) if matches!(key, "Customization" | "CustomReleaseGroups") => {
            value.lines().map(str::to_owned).collect()
        }
        value => serde_json::from_value::<Vec<String>>(value)
            .map_err(|_| AppError::new("validation", "Provide a list of patterns."))?,
    };
    let previous = match key {
        "Customization" => engine.save_naming_customization(&patterns, expected)?,
        "CustomReleaseGroups" => engine.save_custom_release_groups(&patterns, expected)?,
        "TransferExcludeWords" => engine.save_transfer_exclude_words(&patterns, expected)?,
        _ => {
            return Err(AppError::new(
                "validation",
                "Choose a writable system setting.",
            ))
        }
    };
    Ok((json!(previous), json!(patterns)))
}

fn artifact(backup: DatabaseBackup) -> Value {
    json!({
        "name": backup.name, "db_type": "fjall",
        "created_at": backup.created_at, "size": backup.size,
    })
}

fn backup_error(error: AppError) -> Response {
    let status = match error.code.as_str() {
        "busy" => StatusCode::CONFLICT,
        "backup_name" => StatusCode::BAD_REQUEST,
        "backup_missing" => StatusCode::NOT_FOUND,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    };
    api_error(status, &error.code, &error.message)
}

pub(super) async fn backups(State(state): State<Transport>, headers: HeaderMap) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    match engine.database_backup_artifacts().await {
        Ok(items) => Json(items.into_iter().map(artifact).collect::<Vec<_>>()).into_response(),
        Err(error) => backup_error(error),
    }
}

pub(super) async fn create_backup(State(state): State<Transport>, headers: HeaderMap) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    match engine.create_database_backup().await {
        Ok(backup) => Json(artifact(backup)).into_response(),
        Err(error) => backup_error(error),
    }
}

pub(super) async fn verify_backup(
    State(state): State<Transport>,
    Path(name): Path<String>,
    headers: HeaderMap,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    match engine.verify_database_backup(&name).await {
        Ok(result) => Json(json!({"valid": result.valid, "method": result.method})).into_response(),
        Err(error) => backup_error(error),
    }
}

pub(super) async fn delete_backup(
    State(state): State<Transport>,
    Path(name): Path<String>,
    headers: HeaderMap,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    match engine.delete_database_backup(&name, true).await {
        Ok(()) => Json(json!({"success": true})).into_response(),
        Err(error) => backup_error(error),
    }
}
