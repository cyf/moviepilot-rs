use super::{
    api_context_with, api_error, parse_media_provider, route_api_context, token_equal, Transport,
};
use crate::{
    library::matching::hints,
    models::{Media, MetadataProviderKind, ReleaseRecognition},
    recognize::words::Words,
    AppError, Engine, Result,
};
use axum::{
    extract::{Path as AxumPath, Query, State},
    http::{HeaderMap, StatusCode, Uri},
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{path::Path, sync::atomic::AtomicBool};

pub(super) async fn tmdb_cache(State(state): State<Transport>, headers: HeaderMap) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let mut items = engine.tmdb_recognition_cache.entries().await;
    items.sort_unstable_by(|(left, _), (right, _)| left.cmp(right));
    let recognized = items
        .iter()
        .filter(|(_, entry)| entry.media.is_some())
        .count();
    let data: Vec<_> = items
        .into_iter()
        .map(|(key, entry)| {
            let media = entry.media.as_ref();
            json!({
                "key": key,
                "title": media.map_or(entry.title.as_str(), |media| &media.title),
                "tmdb_id": media.map_or(0, |media| media.id),
                "year": media.map(|media| media.year.clone()).or_else(|| entry.year.map(|year| year.to_string())).unwrap_or_default(),
                "media_type": super::history_kind_name(entry.kind).unwrap_or("unknown"),
                "poster_path": media.and_then(|media| media.poster.as_deref()).unwrap_or_default(),
                "backdrop_path": media.and_then(|media| media.backdrop.as_deref()).unwrap_or_default(),
            })
        })
        .collect();
    Json(json!({
        "success": true,
        "data": {"count": data.len(), "recognized": recognized, "unrecognized": data.len() - recognized,
            "shared_recognized": 0, "shared_recognize_enabled": false, "data": data},
    }))
    .into_response()
}

pub(super) async fn clear_tmdb_cache(
    State(state): State<Transport>,
    headers: HeaderMap,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    engine.tmdb_recognition_cache.clear();
    Json(json!({"success": true, "message": null, "data": null})).into_response()
}

pub(super) async fn delete_tmdb_cache_entry(
    State(state): State<Transport>,
    headers: HeaderMap,
    AxumPath(key): AxumPath<String>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let deleted = engine.tmdb_recognition_cache.remove(key).await.is_some();
    Json(json!({
        "success": deleted,
        "message": (!deleted).then_some("The TMDB recognition cache entry was removed."),
        "data": null,
    }))
    .into_response()
}

#[derive(Deserialize)]
pub(super) struct TitleQuery {
    title: String,
    subtitle: Option<String>,
    custom_words: Option<String>,
    media_source: Option<String>,
    token: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct FileQuery {
    path: String,
    media_source: Option<String>,
    token: Option<String>,
}

pub(super) async fn title(
    State(state): State<Transport>,
    headers: HeaderMap,
    uri: Uri,
    Query(query): Query<TitleQuery>,
) -> Response {
    let (engine, _) = match context(&state, &headers, &uri, query.token.as_deref()) {
        Ok(value) => value,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let result = async {
        let source = source(query.media_source.as_deref())?;
        let words = match query.custom_words {
            Some(words) => Words::with_release_groups(
                &words.lines().map(str::to_owned).collect::<Vec<_>>(),
                &engine.settings()?.custom_release_groups,
            )?,
            None => engine.recognition_words(&[])?,
        };
        let subtitle = query.subtitle.as_deref().unwrap_or_default();
        let preview = words.preview(&query.title, subtitle)?;
        let media = find_media(&engine, &preview.recognition, source, None).await?;
        let mut meta = meta(
            &preview.recognition,
            &preview.title,
            &preview.description,
            false,
        );
        let rules = words.snapshot().words;
        meta["apply_words"] = json!(preview
            .applied_lines
            .iter()
            .filter_map(|line| { rules.get(line.saturating_sub(1) as usize) })
            .collect::<Vec<_>>());
        Ok((meta, media))
    }
    .await;
    reply(result)
}

pub(super) async fn file(
    State(state): State<Transport>,
    headers: HeaderMap,
    uri: Uri,
    Query(query): Query<FileQuery>,
) -> Response {
    let (engine, _) = match context(&state, &headers, &uri, query.token.as_deref()) {
        Ok(value) => value,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let result = async {
        let source = source(query.media_source.as_deref())?;
        if query.path.len() > 4096 || query.path.chars().any(char::is_control) {
            return Err(AppError::new("storage_path", "Enter a valid media path."));
        }
        let path = query.path.replace('\\', "/");
        let path = Path::new(&path);
        if !crate::library::supported(path) {
            return Ok((Value::Null, None));
        }
        let words = engine.recognition_words(&[])?;
        let hints = hints::infer(Path::new(""), path, &words)?;
        let media = find_media(&engine, &hints.recognition, source, hints.tmdb).await?;
        let title = path
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or_default();
        Ok((meta(&hints.recognition, title, "", true), media))
    }
    .await;
    reply(result)
}

fn context(
    state: &Transport,
    headers: &HeaderMap,
    uri: &Uri,
    token: Option<&str>,
) -> std::result::Result<(std::sync::Arc<Engine>, super::super::super::Stored), Box<Response>> {
    if let Some(token) = token.filter(|_| uri.path().ends_with('2')) {
        return api_context_with(state, headers, |expected| token_equal(token, expected));
    }
    route_api_context(state, headers)
}

fn source(value: Option<&str>) -> Result<Option<MetadataProviderKind>> {
    value
        .filter(|value| !value.is_empty())
        .map(|value| {
            parse_media_provider(value).ok_or_else(|| {
                AppError::new(
                    "metadata_unsupported",
                    "Choose a supported movie or series provider.",
                )
            })
        })
        .transpose()
}

pub(super) async fn find_media(
    engine: &Engine,
    recognized: &ReleaseRecognition,
    source: Option<MetadataProviderKind>,
    tmdb_id: Option<u32>,
) -> Result<Option<Media>> {
    if let Some(id) =
        tmdb_id.filter(|_| source.is_none_or(|source| source == MetadataProviderKind::Tmdb))
    {
        let (provider, language) =
            engine.metadata_provider_snapshot(Some(MetadataProviderKind::Tmdb))?;
        return provider
            .details(id, kind(recognized), &language)
            .await
            .map(Some);
    }
    engine
        .match_release_media_on(recognized, source, &AtomicBool::new(false))
        .await
}

fn kind(value: &ReleaseRecognition) -> &'static str {
    if value.season.is_some() || !value.episodes.is_empty() {
        "tv"
    } else {
        "movie"
    }
}

fn meta(value: &ReleaseRecognition, title: &str, subtitle: &str, is_file: bool) -> Value {
    let begin = value.episodes.first();
    let end = value.episodes.last().filter(|last| Some(*last) != begin);
    let mut season_episode = String::new();
    if kind(value) == "tv" {
        season_episode.push_str(&format!("S{:02}", value.season.unwrap_or(1)));
        if let Some(begin) = begin {
            season_episode.push_str(&format!("E{begin:02}"));
        }
        if let Some(end) = end {
            season_episode.push_str(&format!("-E{end:02}"));
        }
    }
    json!({
        "isfile": is_file, "org_string": title, "title": title, "subtitle": subtitle,
        "type": if kind(value) == "tv" { "电视剧" } else { "电影" },
        "name": value.title, "year": value.year.map(|year| year.to_string()),
        "begin_season": value.season, "begin_episode": begin, "end_episode": end,
        "episode_list": value.episodes, "total_episode": value.episodes.len(),
        "season_episode": season_episode, "part": value.part,
        "resource_type": value.source.label(), "resource_effect": value.effect,
        "resource_pix": (value.resolution != 0).then(|| format!("{}p", value.resolution)),
        "resource_team": value.release_group, "web_source": value.web_source,
        "video_encode": value.video_codec, "audio_encode": value.audio_codec, "edition": value.edition(),
    })
}

fn reply(result: Result<(Value, Option<Media>)>) -> Response {
    match result {
        Ok((meta, media)) => {
            let media = media.map(|media| {
                let source = match media.provider {
                    MetadataProviderKind::Tmdb => "themoviedb",
                    MetadataProviderKind::Douban => "douban",
                    MetadataProviderKind::Bangumi => "bangumi",
                    MetadataProviderKind::AniList => "anilist",
                    MetadataProviderKind::Imdb => "imdb",
                    MetadataProviderKind::Tvdb => "tvdb",
                };
                let native_id = if media.provider == MetadataProviderKind::Imdb {
                    media.imdb_id.clone().unwrap_or_else(|| format!("tt{:07}", media.id))
                } else {
                    media.id.to_string()
                };
                json!({
                    "media_source": source, "media_id": native_id, "title": media.title,
                    "type": if media.kind == "tv" { "电视剧" } else { "电影" },
                    "year": media.year, "original_title": media.original_title, "overview": media.overview,
                    "poster_path": media.poster, "backdrop_path": media.backdrop, "vote_average": media.rating,
                    "imdb_id": media.imdb_id, "tmdb_id": (media.provider == MetadataProviderKind::Tmdb).then_some(media.id),
                })
            });
            Json(json!({"meta_info": meta, "media_info": media, "torrent_info": null}))
                .into_response()
        }
        Err(error) => {
            let status = match error.code.as_str() {
                "metadata_unsupported"
                | "recognition_words"
                | "release_groups"
                | "storage_path"
                | "library_match_identity" => StatusCode::BAD_REQUEST,
                _ => StatusCode::BAD_GATEWAY,
            };
            api_error(status, &error.code, &error.message)
        }
    }
}
