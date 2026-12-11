use super::{api_error, music, parse_media_id, parse_media_provider, route_api_context, Transport};
use crate::{
    models::MetadataProviderKind, music::MusicCatalogSource, providers::CatalogProvider, AppError,
    Engine, Result,
};
use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode, Uri},
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Deserialize)]
pub(super) struct Search {
    title: String,
    #[serde(rename = "type")]
    kind: Option<String>,
    page: Option<u32>,
    count: Option<usize>,
    music_type: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct ScrapeFile {
    path: String,
    #[serde(rename = "type")]
    kind: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct ScrapeQuery {
    media_source: Option<String>,
    media_id: Option<String>,
    type_name: Option<String>,
    episode_group: Option<String>,
    music_type: Option<String>,
}

impl ScrapeQuery {
    fn matches(&self, media: &crate::models::Media) -> bool {
        let kind = match self.type_name.as_deref() {
            None => Some(media.kind.as_str()),
            Some("movie" | "电影") => Some("movie"),
            Some("tv" | "电视剧") => Some("tv"),
            _ => None,
        };
        kind == Some(media.kind.as_str())
            && self
                .media_source
                .as_deref()
                .is_none_or(|source| parse_media_provider(source) == Some(media.provider))
            && self.media_id.as_deref().is_none_or(|id| {
                self.media_source.is_some() && parse_media_id(media.provider, id) == Some(media.id)
            })
            && self
                .episode_group
                .as_deref()
                .is_none_or(|group| media.episode_group.as_deref() == Some(group))
    }
}

pub(super) async fn scrape(
    State(state): State<Transport>,
    headers: HeaderMap,
    Path(storage): Path<String>,
    Query(query): Query<ScrapeQuery>,
    Json(file): Json<ScrapeFile>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(error) => return *error,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let result = async {
        use crate::models::{LibraryAvailability, LibraryItem, ScrapeOptions};
        use std::path::Path;
        if file.path.is_empty() || file.path.len() > 4096 || file.path.chars().any(char::is_control)
        {
            return Err(AppError::new(
                "scrape_source",
                "Choose a media file in a configured storage root.",
            ));
        }
        let music = query
            .type_name
            .as_deref()
            .is_some_and(|kind| matches!(kind, "music" | "音乐"))
            || query.media_source.as_deref() == Some("musicbrainz")
            || crate::music::library::candidate(Path::new(&file.path));
        if music {
            let invalid = || {
                AppError::new(
                    "scrape_identity",
                    "Choose a MusicBrainz recording or album for this audio file.",
                )
            };
            if query
                .media_source
                .as_deref()
                .is_some_and(|source| source != "musicbrainz")
                || query
                    .type_name
                    .as_deref()
                    .is_some_and(|kind| !matches!(kind, "music" | "音乐"))
                || query
                    .music_type
                    .as_deref()
                    .is_some_and(|kind| !matches!(kind, "recording" | "album"))
                || query.episode_group.is_some()
            {
                return Err(invalid());
            }
            let music_id = query.media_id.as_deref();
            let album = query.music_type.as_deref() == Some("album");
            if file.kind.as_deref() == Some("dir") {
                return engine
                    .scrape_music_directory(&storage, &file.path, music_id, album)
                    .await;
            }
            if storage == "local" {
                return engine
                    .scrape_local_music(file.path.into(), music_id, album)
                    .await;
            }
            let source = engine.resolve_scrape_file(&storage, &file.path).await?;
            return engine.scrape_remote_music(source, music_id, album).await;
        }
        if storage == "local" {
            let path = crate::library::path_key(Path::new(&file.path));
            let item = crate::db::run_blocking({
                let engine = engine.clone();
                move || {
                    let items = engine.db.list::<LibraryItem>("library")?;
                    Ok(items.into_iter().find(|item| {
                        item.availability == LibraryAvailability::Present
                            && crate::library::path_key(Path::new(&item.path)) == path
                    }))
                }
            })
            .await?;
            if let Some(item) = item.filter(|item| query.matches(&item.media)) {
                let plan = engine
                    .preview_scrape(
                        &item.id,
                        ScrapeOptions {
                            nfo: true,
                            artwork: true,
                            series_root: None,
                            replace_existing: true,
                            all_season_artwork: false,
                        },
                    )
                    .await?;
                engine.execute_scrape(&plan.id).await?;
                return Ok(());
            }
        }
        {
            let identity = if let (Some(source), Some(id), Some(kind)) = (
                query.media_source.as_deref(),
                query.media_id.as_deref(),
                query.type_name.as_deref(),
            ) {
                let kind = match kind {
                    "movie" | "电影" => "movie",
                    "tv" | "电视剧" => "tv",
                    _ => {
                        return Err(AppError::new(
                            "scrape_identity",
                            "Choose a movie or TV show.",
                        ))
                    }
                };
                if parse_media_provider(source) != Some(MetadataProviderKind::Tmdb) {
                    return Err(AppError::new(
                        "scrape_identity",
                        "Choose a TMDB identity for video scraping.",
                    ));
                }
                let id = parse_media_id(MetadataProviderKind::Tmdb, id)
                    .ok_or_else(|| AppError::new("scrape_identity", "Choose a valid TMDB ID."))?;
                let (provider, language) =
                    engine.metadata_provider_snapshot(Some(MetadataProviderKind::Tmdb))?;
                Some(provider.details(id, kind, &language).await?)
            } else {
                None
            };
            return engine
                .scrape_storage_file(
                    &storage,
                    &file.path,
                    file.kind.as_deref() == Some("dir"),
                    identity,
                    query.episode_group.as_deref(),
                    |media| query.matches(media),
                )
                .await;
        }
    }
    .await;
    match result {
        Ok(()) => Json(json!({"success": true, "message": null, "data": null})).into_response(),
        Err(error) => {
            Json(json!({"success": false, "message": error.message, "data": null})).into_response()
        }
    }
}

pub(super) async fn search(
    State(state): State<Transport>,
    headers: HeaderMap,
    uri: Uri,
    Query(query): Query<Search>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(error) => return *error,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    reply(
        search_media(&engine, query, uri.query().unwrap_or_default())
            .await
            .map(|items| json!(items)),
    )
}

async fn search_media(engine: &Engine, query: Search, raw_query: &str) -> Result<Vec<Value>> {
    let title = query.title.trim();
    let page = query.page.unwrap_or(1);
    let count = query.count.unwrap_or(8);
    if title.is_empty() {
        return Ok(vec![]);
    }
    if title.chars().count() > 200
        || title.chars().any(char::is_control)
        || !(1..=500).contains(&page)
        || !(1..=100).contains(&count)
    {
        return Err(AppError::new(
            "validation",
            "Enter a title and a valid search page.",
        ));
    }
    let mut video_sources = Vec::new();
    let mut music_sources = Vec::new();
    for (_, value) in
        url::form_urlencoded::parse(raw_query.as_bytes()).filter(|(key, _)| key == "media_source")
    {
        for source in value
            .split(',')
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            if let Some(provider) = parse_media_provider(source) {
                if !video_sources.contains(&provider) {
                    video_sources.push(provider);
                }
            } else {
                let provider: MusicCatalogSource = serde_json::from_value(json!(source))
                    .map_err(|_| AppError::new("validation", "Choose a supported media source."))?;
                if !music_sources.contains(&provider) {
                    music_sources.push(provider);
                }
            }
        }
    }
    let kind = query.kind.as_deref().unwrap_or("media");
    if kind == "music" || (kind != "person" && !music_sources.is_empty()) {
        let mut items = Vec::new();
        if music_sources.is_empty() {
            music_sources = engine.active_music_catalog_sources()?;
        }
        if query
            .music_type
            .as_deref()
            .is_none_or(|kind| kind == "recording")
            && music_sources.contains(&MusicCatalogSource::MusicBrainz)
        {
            let recordings = engine.music_recordings(title, page).await?;
            items.extend(recordings.recordings.into_iter().map(|recording| json!({
                "type": "音乐", "music_type": "recording", "media_source": "musicbrainz",
                "media_id": recording.id, "title": recording.title, "artist": recording.artist_name,
                "duration": recording.length_seconds, "release_date": recording.first_release_date,
            })));
        }
        if query.music_type.as_deref() != Some("recording") {
            let catalog = engine
                .search_selected_catalog(title, page, &music_sources)
                .await?;
            match query.music_type.as_deref() {
                Some("artist") => items.extend(
                    catalog
                        .artists
                        .iter()
                        .map(|artist| music::music_artist(artist, MusicCatalogSource::MusicBrainz)),
                ),
                None | Some("album") => items.extend(
                    catalog
                        .albums
                        .iter()
                        .map(|album| music::music_album(album, MusicCatalogSource::MusicBrainz)),
                ),
                _ => {
                    return Err(AppError::new(
                        "validation",
                        "Choose recording, album or artist.",
                    ))
                }
            }
        }
        items.truncate(count);
        return Ok(items);
    }
    let settings = engine.settings()?;
    let offset = (page as usize - 1).saturating_mul(count);
    if video_sources.is_empty() {
        video_sources.push(if kind == "collection" {
            MetadataProviderKind::Tmdb
        } else {
            settings.metadata_provider
        });
    }
    let mut items = Vec::new();
    for source in video_sources {
        let provider = provider_name(source);
        match kind {
            "media" => {
                let (service, language) = engine.metadata_provider_snapshot(Some(source))?;
                let (movies, shows) = tokio::join!(
                    service.discover(title, "movie", &language),
                    service.discover(title, "tv", &language),
                );
                match (movies, shows) {
                    (Ok(movies), Ok(shows)) => {
                        items.extend(movies.into_iter().chain(shows).map(media_value))
                    }
                    (Ok(matches), Err(_)) | (Err(_), Ok(matches)) => {
                        items.extend(matches.into_iter().map(media_value))
                    }
                    (Err(error), Err(_)) => return Err(error),
                }
            }
            "collection" if source == MetadataProviderKind::Tmdb => {
                let found = engine
                    .tmdb()?
                    .search_collections(title, 1, &settings.language)
                    .await?;
                items.extend(found.items.into_iter().map(|collection| json!({
                    "id": collection.id, "media_source": provider, "media_id": collection.id.to_string(),
                    "name": collection.name, "title": collection.name, "overview": collection.overview,
                    "poster_path": collection.poster, "backdrop_path": collection.backdrop,
                })));
            }
            "collection" => {}
            _ => {
                use MetadataProviderKind::{Bangumi, Douban, Tmdb};
                let found = match source {
                    Tmdb => {
                        engine
                            .tmdb()?
                            .search_people(title, 1, &settings.language)
                            .await?
                    }
                    Douban => {
                        engine
                            .douban()?
                            .search_people(title, 1, &settings.language)
                            .await?
                    }
                    Bangumi => {
                        engine
                            .bangumi()?
                            .search_people(title, 1, &settings.language)
                            .await?
                    }
                    _ => continue,
                };
                items.extend(found.items.into_iter().map(|person| json!({
                    "id": person.id, "media_source": provider, "media_id": person.id.to_string(),
                    "name": person.name, "original_name": person.original_name,
                    "known_for_department": person.department, "profile_path": person.profile,
                    "known_for": person.known_for.into_iter().map(media_value).collect::<Vec<_>>(),
                })));
            }
        }
    }
    Ok(items.into_iter().skip(offset).take(count).collect())
}

pub(super) fn provider_name(provider: MetadataProviderKind) -> &'static str {
    match provider {
        MetadataProviderKind::Tmdb => "themoviedb",
        MetadataProviderKind::Douban => "douban",
        MetadataProviderKind::Bangumi => "bangumi",
        MetadataProviderKind::AniList => "anilist",
        MetadataProviderKind::Imdb => "imdb",
        MetadataProviderKind::Tvdb => "tvdb",
    }
}

pub(super) fn media_value(media: crate::models::Media) -> Value {
    let native_id = match media.provider {
        MetadataProviderKind::Imdb => media
            .imdb_id
            .clone()
            .unwrap_or_else(|| format!("tt{:07}", media.id)),
        _ => media.id.to_string(),
    };
    json!({
        "media_source": provider_name(media.provider), "media_id": native_id,
        "title": media.title, "type": if media.kind == "tv" { "电视剧" } else { "电影" },
        "year": media.year, "original_title": media.original_title, "overview": media.overview,
        "poster_path": media.poster, "backdrop_path": media.backdrop, "vote_average": media.rating,
        "imdb_id": media.imdb_id, "tmdb_id": (media.provider == MetadataProviderKind::Tmdb).then_some(media.id),
    })
}

#[derive(serde::Deserialize)]
pub(super) struct ProviderPage {
    page: Option<usize>,
    count: Option<usize>,
    start: Option<usize>,
}

pub(super) async fn provider_item(
    State(state): State<Transport>,
    headers: HeaderMap,
    axum::extract::Path(path): axum::extract::Path<String>,
    Query(options): Query<ProviderPage>,
    uri: axum::http::Uri,
) -> Response {
    use crate::providers::MetadataProvider;
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let result = async {
        let invalid = || crate::AppError::new("validation", "Choose a valid provider item and page.");
        let id = |id: &str| id.parse::<u32>().ok().filter(|id| *id > 0).ok_or_else(invalid);
        let page = options.page.unwrap_or(1);
        let count = options.count.unwrap_or(20);
        if !(1..=500).contains(&page) || !(1..=50).contains(&count)
            || options.start.is_some_and(|start| start > 25_000)
        {
            return Err(invalid());
        }
        let offset = (page - 1) * count;
        let items = |medias: Vec<crate::models::Media>| {
            json!(medias.into_iter().map(media_value).collect::<Vec<_>>())
        };
        let person = |person: crate::models::PersonDetails| json!({
            "id": person.id, "source": provider_name(person.provider), "name": person.name,
            "media_source": provider_name(person.provider), "media_id": person.id.to_string(),
            "profile_path": person.profile, "biography": person.biography,
            "birthday": person.birthday, "deathday": person.deathday,
            "place_of_birth": person.birthplace, "known_for_department": person.department,
        });
        let parts: Vec<_> = path.split('/').collect();
        if uri.path().starts_with("/api/v1/bangumi/") {
            let provider = engine.bangumi()?;
            return match parts.as_slice() {
                [item] => Ok(media_value(provider.subject_info(id(item)?).await?)),
                ["person", item] => Ok(person(provider.person_details(id(item)?).await?)),
                ["person", "credits", item] => Ok(items(provider.subject_relations(id(item)?, true, offset, count).await?)),
                ["recommend", item] => Ok(items(provider.subject_relations(id(item)?, false, offset, count).await?)),
                ["credits", item] => Ok(json!(provider.voice_credits(id(item)?, offset, count).await?)),
                _ => Err(invalid()),
            };
        }
        let provider = engine.douban()?;
        match parts.as_slice() {
            [item] => Ok(media_value(provider.subject_info(id(item)?).await?)),
            ["person", item] => Ok(person(provider.person_details(id(item)?).await?)),
            ["person", "credits", item] => {
                let id = id(item)?;
                let (films, series) = tokio::try_join!(
                    provider.person_credits(id, "movie", page as u32),
                    provider.person_credits(id, "tv", page as u32),
                )?;
                Ok(items(films.items.into_iter().chain(series.items).take(count).collect()))
            }
            [action, item, kind] => {
                let kind = match *kind {
                    "movie" | "电影" => "movie",
                    "tv" | "电视剧" => "tv",
                    _ => return Err(invalid()),
                };
                let id = id(item)?;
                match *action {
                    "credits" => {
                        let detail = provider.rich_details(id, kind, &engine.settings()?.language).await?;
                        Ok(json!(detail.cast.into_iter().skip(offset).take(count).map(|actor| json!({
                            "id": actor.id, "name": actor.name, "character": actor.role, "profile_path": actor.thumbnail,
                            "source": "douban", "media_source": "douban",
                        })).collect::<Vec<_>>()))
                    }
                    "recommend" => Ok(items(provider.related_titles(id, kind, offset, count).await?)),
                    "reviews" | "interests" => provider.comments(id, kind, *action == "reviews", options.start.unwrap_or_default(), count).await,
                    _ => Err(invalid()),
                }
            }
            _ => Err(invalid()),
        }
    }.await;
    match result {
        Ok(value) => Json(value).into_response(),
        Err(error) => {
            let status = if error.code == "validation" {
                StatusCode::BAD_REQUEST
            } else {
                StatusCode::BAD_GATEWAY
            };
            api_error(status, &error.code, &error.message)
        }
    }
}

pub(super) async fn sources(State(state): State<Transport>, headers: HeaderMap) -> Response {
    if let Err(error) = route_api_context(&state, &headers) {
        return *error;
    }
    let sources = [
        ("TheMovieDb", "themoviedb"),
        ("豆瓣", "douban"),
        ("Bangumi", "bangumi"),
        ("AniList", "anilist"),
        ("IMDb", "imdb"),
        ("TVDB", "tvdb"),
        ("MusicBrainz", "musicbrainz"),
        ("TheAudioDB", "theaudiodb"),
        ("豆瓣音乐", "doubanmusic"),
    ];
    Json(
        sources
            .into_iter()
            .map(|(name, source)| {
                let types: &[&str] = match source {
                    "musicbrainz" | "theaudiodb" | "doubanmusic" => &["音乐"],
                    _ => &["电影", "电视剧"],
                };
                json!({"name": name, "media_source": source, "media_types": types})
            })
            .collect::<Vec<_>>(),
    )
    .into_response()
}

pub(super) async fn groups(
    State(state): State<Transport>,
    Path(id): Path<u32>,
    headers: HeaderMap,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(error) => return *error,
    };
    if id == 0 {
        return Json(json!([])).into_response();
    }
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    reply(engine.media_episode_groups(id, None).await.map(|groups| {
        json!(groups
            .into_iter()
            .map(|group| json!({
                "id": group.id, "name": group.name, "type": group.group_type,
                "description": group.description, "episode_count": group.episode_count,
                "group_count": group.season_count,
            }))
            .collect::<Vec<_>>())
    }))
}

pub(super) async fn group_seasons(
    State(state): State<Transport>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(error) => return *error,
    };
    if crate::episode_groups::validate_selection(Some(&id)).is_err() {
        return Json(json!([])).into_response();
    }
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    reply(
        async {
            let language = engine.settings()?.language;
            let seasons = engine.tmdb()?.episode_group_seasons(&id, &language).await?;
            Ok(json!(seasons
                .into_iter()
                .map(|season| {
                    json!({
                        "season_number": season.season, "name": season.title,
                        "episode_count": season.episodes.len(),
                        "air_date": season.episodes.first().map(|entry| &entry.episode.air_date),
                        "episodes": [],
                    })
                })
                .collect::<Vec<_>>()))
        }
        .await,
    )
}

fn reply(result: Result<Value>) -> Response {
    match result {
        Ok(value) => Json(value).into_response(),
        Err(AppError { code, message, .. }) => {
            let status = if matches!(
                code.as_str(),
                "validation" | "music_query" | "browse_request"
            ) {
                StatusCode::BAD_REQUEST
            } else {
                StatusCode::BAD_GATEWAY
            };
            api_error(status, &code, &message)
        }
    }
}
