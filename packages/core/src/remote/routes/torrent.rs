use super::{
    history_kind_name, media_provider_name, parse_media_id, parse_media_provider, recognition,
    route_api_context, Transport, RELEASE_REFERENCE,
};
use crate::{
    models::{Media, ReleaseMediaCategory},
    sites::cache::{domain, CachedSite, TorrentMedia},
    AppError, Engine, Result,
};
use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashSet;

fn identity(media: Media) -> TorrentMedia {
    TorrentMedia {
        media_name: media.title,
        media_year: media.year,
        media_type: history_kind_name(&media.kind).unwrap_or("unknown"),
        media_source: media_provider_name(media.provider),
        media_id: match media.provider {
            crate::models::MetadataProviderKind::Imdb => media
                .imdb_id
                .unwrap_or_else(|| format!("tt{:07}", media.id)),
            _ => media.id.to_string(),
        },
        music_type: None,
        poster_path: media.poster,
        backdrop_path: media.backdrop,
    }
}

fn reply(result: Result<Value>) -> Response {
    match result {
        Ok(data) => Json(json!({"success": true, "message": null, "data": data})),
        Err(error) => Json(json!({"success": false, "message": error.message, "data": null})),
    }
    .into_response()
}

pub(super) async fn list(State(state): State<Transport>, headers: HeaderMap) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let result = async {
        let sites = engine.cached_site_torrents().await?;
        let mut domains = HashSet::new();
        let mut data = Vec::new();
        let words = engine.recognition_words(&[])?;
        for site in sites {
            let domain = domain(&site.site);
            domains.insert(domain.clone());
            for entry in site.entries {
                let release = entry.release;
                let mut tags =
                    crate::sites::search_tags(std::slice::from_ref(&release), Some(&words));
                let recognized = tags.remove(&release.guid);
                let mut item = json!({
                    "hash": entry.hash,
                    "domain": domain,
                    "title": release.title,
                    "description": release.description,
                    "size": release.size as u64,
                    "site_name": release.indexer,
                    "pubdate": release.attributes.published_at,
                    "enclosure": format!("{RELEASE_REFERENCE}{}", release.guid),
                    "season_episode": recognized.as_ref().map(|tags| &tags.season_episode),
                    "resource_term": recognized.as_ref().map(|tags| &tags.edition),
                });
                if let (Value::Object(media), Some(target)) =
                    (serde_json::to_value(entry.media)?, item.as_object_mut())
                {
                    target.extend(media);
                }
                data.push(item);
            }
        }
        Ok(json!({"count": data.len(), "sites": domains.len(), "data": data}))
    }
    .await;
    reply(result)
}

pub(super) async fn clear(State(state): State<Transport>, headers: HeaderMap) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_guard) = engine.torrent_cache.gate.try_lock() else {
        return StatusCode::CONFLICT.into_response();
    };
    engine.torrent_cache.entries.clear();
    reply(Ok(Value::Null))
}

pub(super) async fn refresh(State(state): State<Transport>, headers: HeaderMap) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_guard) = engine.torrent_cache.gate.try_lock() else {
        return StatusCode::CONFLICT.into_response();
    };
    match engine.refresh_torrent_cache().await {
        Ok((sites, torrents)) => Json(json!({
            "success": true,
            "message": format!("Refreshed {torrents} torrents across {sites} sites."),
            "data": null,
        }))
        .into_response(),
        Err(error) => reply(Err(error)),
    }
}

async fn find(engine: &Engine, host: &str, hash: &str) -> Result<(CachedSite, usize)> {
    engine
        .cached_site_torrents()
        .await?
        .into_iter()
        .filter(|site| domain(&site.site) == host)
        .find_map(|site| {
            let index = site.entries.iter().position(|entry| entry.hash == hash)?;
            Some((site, index))
        })
        .ok_or_else(|| {
            AppError::new(
                "torrent_cache",
                "Refresh the torrent cache and select a release.",
            )
        })
}

pub(super) async fn remove(
    State(state): State<Transport>,
    headers: HeaderMap,
    Path((host, hash)): Path<(String, String)>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_guard) = engine.torrent_cache.gate.try_lock() else {
        return StatusCode::CONFLICT.into_response();
    };
    let result = async {
        let generation = generation(&engine)?;
        let (mut site, index) = find(&engine, &host, &hash).await?;
        site.entries.remove(index);
        store(&engine, generation, site).await;
        Ok(Value::Null)
    }
    .await;
    reply(result)
}

#[derive(Deserialize)]
pub(super) struct RecognitionQuery {
    media_source: Option<String>,
    media_id: Option<String>,
    music_type: Option<String>,
}

pub(super) async fn reidentify(
    State(state): State<Transport>,
    headers: HeaderMap,
    Path((host, hash)): Path<(String, String)>,
    Query(query): Query<RecognitionQuery>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_guard) = engine.torrent_cache.gate.try_lock() else {
        return StatusCode::CONFLICT.into_response();
    };
    let result = async {
        let generation = generation(&engine)?;
        let (mut site, index) = find(&engine, &host, &hash).await?;
        let release = &site.entries[index].release;
        let music = query.music_type.is_some()
            || release.attributes.media_category == Some(ReleaseMediaCategory::Music)
            || query.media_source.as_deref() == Some("musicbrainz");
        let words = engine.recognition_words(&[])?;
        let recognized = words
            .preview(&release.title, &release.description)?
            .recognition;
        let media = if music {
            identify_music(&engine, &recognized.title, query).await?
        } else {
            let media = match (query.media_source, query.media_id) {
                (None, None) => recognition::find_media(&engine, &recognized, None, None).await?,
                (Some(source), Some(id)) => {
                    let provider = parse_media_provider(&source).ok_or_else(|| {
                        AppError::new("validation", "Choose a metadata provider.")
                    })?;
                    let id = parse_media_id(provider, &id)
                        .ok_or_else(|| AppError::new("validation", "Enter a valid media ID."))?;
                    let kind = if recognized.season.is_some() || !recognized.episodes.is_empty() {
                        "tv"
                    } else {
                        "movie"
                    };
                    let (client, language) = engine.metadata_provider_snapshot(Some(provider))?;
                    Some(client.details(id, kind, &language).await?)
                }
                _ => {
                    return Err(AppError::new(
                        "validation",
                        "Enter both the metadata provider and media ID.",
                    ))
                }
            };
            media.map(identity)
        };
        let response = serde_json::to_value(&media)?;
        site.entries[index].media = media;
        store(&engine, generation, site).await;
        Ok(response)
    }
    .await;
    reply(result)
}

async fn identify_music(
    engine: &Engine,
    title: &str,
    query: RecognitionQuery,
) -> Result<Option<TorrentMedia>> {
    let id = match (query.media_source.as_deref(), query.media_id) {
        (None, None) => None,
        (Some("musicbrainz"), Some(id)) => Some(crate::music::id(&id)?),
        _ => return Err(AppError::new("validation", "Enter a MusicBrainz media ID.")),
    };
    let (name, date, id, cover, kind) = match query.music_type.as_deref().unwrap_or("recording") {
        "album" => {
            let album = if let Some(id) = id {
                engine.music_album(&id).await?.album
            } else {
                let page = engine
                    .search_selected_catalog(
                        title,
                        1,
                        &[crate::music::MusicCatalogSource::MusicBrainz],
                    )
                    .await?;
                let mut matches = page
                    .albums
                    .into_iter()
                    .filter(|album| album.title.eq_ignore_ascii_case(title));
                let Some(album) = matches.next().filter(|_| matches.next().is_none()) else {
                    return Ok(None);
                };
                album
            };
            (
                album.title,
                album.release_date,
                album.id,
                album.cover,
                "album",
            )
        }
        "recording" => {
            let recording = if let Some(id) = id {
                engine.music_recording(&id).await?
            } else {
                let page = engine.music_recordings(title, 1).await?;
                let mut matches = page
                    .recordings
                    .into_iter()
                    .filter(|recording| recording.title.eq_ignore_ascii_case(title));
                let Some(recording) = matches.next().filter(|_| matches.next().is_none()) else {
                    return Ok(None);
                };
                recording
            };
            (
                recording.title,
                recording.first_release_date,
                recording.id,
                None,
                "recording",
            )
        }
        _ => return Err(AppError::new("validation", "Choose a recording or album.")),
    };
    Ok(Some(TorrentMedia {
        media_name: name,
        media_year: date
            .and_then(|date| date.get(..4).map(str::to_owned))
            .unwrap_or_default(),
        media_type: "音乐",
        media_source: "musicbrainz",
        media_id: id,
        music_type: Some(kind),
        poster_path: cover,
        backdrop_path: None,
    }))
}

fn generation(engine: &Engine) -> Result<u64> {
    engine.cache_policy.generation().ok_or_else(|| {
        AppError::new(
            "torrent_cache",
            "Enable memory caching to manage cached torrents.",
        )
    })
}

async fn store(engine: &Engine, generation: u64, site: CachedSite) {
    let id = site.site.config.id.clone();
    engine
        .torrent_cache
        .entries
        .insert(generation, id, site)
        .await;
}
