use super::{api_error, route_api_context, Transport};
use crate::{
    db::run_blocking,
    music::{
        MusicAlbum, MusicAlbumType, MusicArtist, MusicCatalogSource, MusicExploreMode,
        MusicExploreRequest,
    },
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
use std::sync::Arc;

#[derive(Deserialize)]
pub(super) struct ExploreOptions {
    media_source: Option<MusicCatalogSource>,
    entity: Option<crate::music::MusicExploreEntity>,
}

#[derive(Deserialize)]
pub(super) struct Detail {
    media_source: Option<MusicCatalogSource>,
    musicbrainz_release_id: Option<String>,
    count: Option<usize>,
    page: Option<u32>,
    album_type: Option<MusicAlbumType>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum MusicEntity {
    Recording,
    Album,
}

#[derive(Deserialize)]
pub(super) struct Recognize {
    media_source: MusicCatalogSource,
    media_id: String,
    music_type: Option<MusicEntity>,
}

#[derive(Deserialize)]
pub(super) struct LibraryStatus {
    items: Vec<LibraryAlbum>,
}

#[derive(Deserialize)]
struct LibraryAlbum {
    media_source: MusicCatalogSource,
    media_id: String,
    music_type: MusicEntity,
    total_tracks: Option<u32>,
}

pub(super) async fn library_status(
    State(state): State<Transport>,
    headers: HeaderMap,
    Json(request): Json<LibraryStatus>,
) -> Response {
    let engine = match context(&state, &headers) {
        Ok(engine) => engine,
        Err(response) => return *response,
    };
    if request.items.is_empty()
        || request.items.len() > 500
        || request
            .items
            .iter()
            .any(|item| !matches!(item.music_type, MusicEntity::Album))
    {
        return failure(AppError::new(
            "music_query",
            "Choose between 1 and 500 music albums.",
        ));
    }
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    reply(run_blocking(move || {
        let ids = request.items.iter().map(|item| catalog_id(&item.media_id, item.media_source))
            .collect::<Result<Vec<_>>>()?;
        let group_ids = request.items.iter().zip(&ids)
            .filter(|(item, _)| item.media_source == MusicCatalogSource::MusicBrainz)
            .map(|(_, id)| id.clone()).collect();
        let present = if request.items.iter().any(|item| item.media_source == MusicCatalogSource::MusicBrainz) {
            engine.music_server_release_group_status(&group_ids)?
        } else {
            std::collections::HashMap::new()
        };
        Ok(json!(request.items.into_iter().zip(ids).map(|(item, id)| {
            json!({"media_source": item.media_source, "media_id": item.media_id,
                "exists": item.media_source == MusicCatalogSource::MusicBrainz
                    && present.get(&id).copied().unwrap_or(0) >= item.total_tracks.unwrap_or(1).max(1)})
        }).collect::<Vec<_>>()))
    }).await)
}

pub(super) async fn recognize(
    State(state): State<Transport>,
    headers: HeaderMap,
    Json(query): Json<Recognize>,
) -> Response {
    let engine = match context(&state, &headers) {
        Ok(engine) => engine,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let result = async {
        let source = query.media_source;
        let id = catalog_id(&query.media_id, source)?;
        let recording_only = matches!(query.music_type, Some(MusicEntity::Recording));
        if source == MusicCatalogSource::MusicBrainz
            && !matches!(query.music_type, Some(MusicEntity::Album))
        {
            match engine.music_recording(&id).await {
                Ok(recording) => {
                    let artists = recording.metadata.artist_credits.iter()
                        .map(|credit| credit.name.clone()).collect::<Vec<_>>();
                    let artists = if artists.is_empty() { names(&recording.artist_name) } else { artists };
                    return Ok(json!({
                        "type": "音乐", "music_type": "recording", "media_source": source,
                        "media_id": recording.id, "title": recording.title,
                        "artist": recording.artist_name, "artists": artists,
                        "artist_ids": recording.metadata.artist_credits.iter().filter_map(|credit| credit.id.as_deref()).collect::<Vec<_>>(),
                        "duration": recording.length_seconds, "release_date": recording.first_release_date,
                        "year": year(recording.first_release_date.as_deref()),
                        "genres": recording.genres, "title_aliases": recording.aliases,
                        "isrc": recording.metadata.isrcs.first(),
                    }));
                }
                Err(error) if error.code != "music_not_found" || recording_only => return Err(error),
                Err(_) => {}
            }
        }
        if recording_only {
            return Err(unsupported());
        }
        let album = engine.music_album(&id).await?;
        let mut value = music_album(&album.album, source);
        value["musicbrainz_release_id"] = json!(album.release_id);
        Ok(value)
    }.await;
    reply(result)
}

pub(super) async fn explore(
    State(state): State<Transport>,
    headers: HeaderMap,
    Query(query): Query<ExploreOptions>,
    Query(mut request): Query<MusicExploreRequest>,
) -> Response {
    let engine = match context(&state, &headers) {
        Ok(engine) => engine,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    use crate::music::MusicExploreEntity::{Album, Recording};
    let source = query
        .media_source
        .unwrap_or(MusicCatalogSource::MusicBrainz);
    match source {
        MusicCatalogSource::MusicBrainz
            if matches!(
                request.mode,
                MusicExploreMode::Chart | MusicExploreMode::Fresh
            ) =>
        {
            request.entity = if request.mode == MusicExploreMode::Fresh {
                Album
            } else {
                query.entity.unwrap_or(Recording)
            };
        }
        MusicCatalogSource::DoubanMusic => {
            request.mode = MusicExploreMode::Douban;
            request.entity = Album;
        }
        _ => return failure(unsupported()),
    }
    reply(engine.music_explore(request).await.map(|page| {
        json!(page.items.into_iter().map(|item| {
            let kind = match item.entity { Album => "album", Recording => "recording" };
            json!({
                "type": "音乐", "music_type": kind, "media_source": source, "media_id": item.id,
                "title": item.title, "artist": item.artist_name, "artists": names(&item.artist_name),
                "artist_ids": item.artist_id.into_iter().collect::<Vec<_>>(), "album": item.album,
                "release_date": item.release_date, "year": year(item.release_date.as_deref()),
                "cover_url": item.cover, "poster_path": item.cover, "listen_count": item.listen_count,
            })
        }).collect::<Vec<_>>())
    }))
}

pub(super) async fn album(
    State(state): State<Transport>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Query(query): Query<Detail>,
) -> Response {
    album_request(state, id, headers, query, false).await
}

pub(super) async fn related_albums(
    State(state): State<Transport>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Query(query): Query<Detail>,
) -> Response {
    album_request(state, id, headers, query, true).await
}

async fn album_request(
    state: Transport,
    id: String,
    headers: HeaderMap,
    query: Detail,
    related: bool,
) -> Response {
    let engine = match context(&state, &headers) {
        Ok(engine) => engine,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let source = query
        .media_source
        .unwrap_or(MusicCatalogSource::MusicBrainz);
    let result = async {
        let id = catalog_id(&id, source)?;
        let details = match query.musicbrainz_release_id.as_deref() {
            None => engine.music_album(&id).await?,
            Some(release) if source == MusicCatalogSource::MusicBrainz => engine.music_album_edition(&id, release).await?,
            Some(_) => return Err(unsupported()),
        };
        if related {
            return Ok(json!(details.related.iter().take(count(&query, 24)).map(|album| music_album(album, source)).collect::<Vec<_>>()));
        }
        let mut value = music_album(&details.album, source);
        value["musicbrainz_release_id"] = json!(details.release_id);
        value["tracks"] = json!(details.tracks.iter().map(|track| {
            json!({
                "type": "音乐", "music_type": "recording",
                "media_source": source, "media_id": track.recording_id,
                "musicbrainz_release_track_id": (source == MusicCatalogSource::MusicBrainz).then_some(&track.id),
                "title": track.title, "artist": track.artist_name,
                "artists": track.artist_names.clone().unwrap_or_else(|| names(&track.artist_name)),
                "album": details.album.title, "album_id": native_id(&details.album.id),
                "disc_number": track.disc_number, "track_number": track.position, "duration": track.length_seconds,
            })
        }).collect::<Vec<_>>());
        Ok(value)
    }.await;
    reply(result)
}

pub(super) async fn artist(
    State(state): State<Transport>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Query(query): Query<Detail>,
) -> Response {
    artist_request(state, id, headers, query, "artist").await
}

pub(super) async fn related_artists(
    State(state): State<Transport>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Query(query): Query<Detail>,
) -> Response {
    artist_request(state, id, headers, query, "related").await
}

pub(super) async fn artist_albums(
    State(state): State<Transport>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Query(query): Query<Detail>,
) -> Response {
    artist_request(state, id, headers, query, "albums").await
}

async fn artist_request(
    state: Transport,
    id: String,
    headers: HeaderMap,
    query: Detail,
    action: &str,
) -> Response {
    let engine = match context(&state, &headers) {
        Ok(engine) => engine,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let source = query
        .media_source
        .unwrap_or(MusicCatalogSource::MusicBrainz);
    let result = async {
        let id = catalog_id(&id, source)?;
        if action == "albums" && source == MusicCatalogSource::MusicBrainz {
            let albums = engine
                .musicbrainz()?
                .artist_album_page(
                    &id,
                    query.page.unwrap_or(1),
                    count(&query, 30) as u32,
                    query.album_type,
                )
                .await?;
            return Ok(json!(albums
                .albums
                .iter()
                .map(|album| music_album(album, source))
                .collect::<Vec<_>>()));
        }
        let details = engine.music_artist(&id).await?;
        match action {
            "artist" => {
                let mut value = music_artist(&details.artist, source);
                value["album_count"] = json!(details.albums_total);
                Ok(value)
            }
            "related" => Ok(json!(details
                .related
                .iter()
                .take(count(&query, 24))
                .map(|artist| music_artist(artist, source))
                .collect::<Vec<_>>())),
            _ => {
                let count = count(&query, 30);
                let offset =
                    (query.page.unwrap_or(1).saturating_sub(1) as usize).saturating_mul(count);
                Ok(json!(details
                    .albums
                    .iter()
                    .skip(offset)
                    .take(count)
                    .map(|album| music_album(album, source))
                    .collect::<Vec<_>>()))
            }
        }
    }
    .await;
    reply(result)
}

pub(super) async fn cache(State(state): State<Transport>, headers: HeaderMap) -> Response {
    let engine = match context(&state, &headers) {
        Ok(engine) => engine,
        Err(response) => return *response,
    };
    match run_blocking(move || engine.music_recognition_cache()).await {
        Ok(cache) => success(json!(cache)),
        Err(error) => failure(error),
    }
}

pub(super) async fn clear_cache(State(state): State<Transport>, headers: HeaderMap) -> Response {
    let engine = match context(&state, &headers) {
        Ok(engine) => engine,
        Err(response) => return *response,
    };
    match run_blocking(move || engine.clear_music_recognition_cache()).await {
        Ok(()) => success(Value::Null),
        Err(error) => failure(error),
    }
}

pub(super) async fn delete_cache(
    State(state): State<Transport>,
    Path(key): Path<String>,
    headers: HeaderMap,
) -> Response {
    let engine = match context(&state, &headers) {
        Ok(engine) => engine,
        Err(response) => return *response,
    };
    match run_blocking(move || engine.delete_music_recognition_cache(&key)).await {
        Ok(()) => success(Value::Null),
        Err(error) if error.code == "music_recognition_cache" => {
            Json(json!({"success": false, "message": error.message, "data": null})).into_response()
        }
        Err(error) => failure(error),
    }
}

fn context(
    state: &Transport,
    headers: &HeaderMap,
) -> std::result::Result<Arc<Engine>, Box<Response>> {
    route_api_context(state, headers).map(|(engine, _)| engine)
}

fn native_id(id: &str) -> &str {
    id.strip_prefix("theaudiodb:").unwrap_or(id)
}

fn catalog_id(id: &str, source: MusicCatalogSource) -> Result<String> {
    match source {
        MusicCatalogSource::MusicBrainz => crate::music::id(id),
        MusicCatalogSource::DoubanMusic
            if !id.is_empty() && id.len() <= 20 && id.bytes().all(|byte| byte.is_ascii_digit()) =>
        {
            Ok(id.into())
        }
        MusicCatalogSource::TheAudioDb => Ok(format!("theaudiodb:{}", native_id(id))),
        _ => Err(unsupported()),
    }
}

fn count(query: &Detail, default: usize) -> usize {
    query.count.unwrap_or(default).clamp(1, 100)
}

fn names(name: &str) -> Vec<String> {
    (!name.trim().is_empty())
        .then(|| name.to_owned())
        .into_iter()
        .collect()
}

fn year(date: Option<&str>) -> Option<u32> {
    date.and_then(|date| date.split('-').next()?.parse().ok())
}

pub(super) fn music_album(album: &MusicAlbum, source: MusicCatalogSource) -> Value {
    let source = album.source.unwrap_or(source);
    let id = native_id(&album.id);
    json!({
        "type": "音乐", "music_type": "album", "media_source": source, "media_id": id,
        "title": album.title, "artist": album.artist_name, "artists": names(&album.artist_name),
        "artist_ids": album.artist_id.as_deref().map(native_id).into_iter().collect::<Vec<_>>(),
        "album": album.title, "album_id": id, "album_type": album.release_type,
        "musicbrainz_release_group_id": (source == MusicCatalogSource::MusicBrainz).then_some(id),
        "release_date": album.release_date, "year": year(album.release_date.as_deref()),
        "total_tracks": album.track_count, "cover_url": album.cover, "poster_path": album.cover,
    })
}

pub(super) fn music_artist(artist: &MusicArtist, source: MusicCatalogSource) -> Value {
    json!({
        "type": "音乐", "music_type": "artist", "media_source": artist.source.unwrap_or(source),
        "media_id": native_id(&artist.id), "name": artist.name, "title": artist.name,
        "sort_name": artist.sort_name, "disambiguation": artist.disambiguation,
        "country": artist.country, "image_url": artist.image, "poster_path": artist.image,
    })
}

fn success(data: Value) -> Response {
    Json(json!({"success": true, "message": null, "data": data})).into_response()
}

fn reply(result: Result<Value>) -> Response {
    match result {
        Ok(value) => Json(value).into_response(),
        Err(error) => failure(error),
    }
}

fn failure(error: AppError) -> Response {
    let status = match error.code.as_str() {
        "music_query" | "music_identity" | "music_source" => StatusCode::UNPROCESSABLE_ENTITY,
        "not_found" | "music_not_found" => StatusCode::NOT_FOUND,
        _ => StatusCode::BAD_GATEWAY,
    };
    api_error(status, &error.code, &error.message)
}

fn unsupported() -> AppError {
    AppError::new(
        "music_source",
        "Choose a music provider that supports this operation.",
    )
}
