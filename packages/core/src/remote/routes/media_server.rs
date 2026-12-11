use super::{api_error, route_api_context, TmdbPage, Transport};
use crate::{
    db::run_blocking,
    models::{Media, MetadataProviderKind::Tmdb, ServerMedia, ServerMediaAvailabilityRequest},
    AppError, Engine, Result,
};
use axum::{
    body::{to_bytes, Body},
    extract::{Query, Request, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::Duration,
};

#[derive(Deserialize)]
struct MediaQuery {
    media_id: Option<Value>,
    media_source: Option<String>,
    tmdb_id: Option<u32>,
    #[serde(rename = "type")]
    kind: Option<String>,
    season: Option<u32>,
    episode_group: Option<String>,
    music_type: Option<String>,
    seasons: Option<BTreeMap<u32, BTreeSet<u32>>>,
}

pub(super) fn music_inventory_match(item: &ServerMedia, id: &str, entity: Option<&str>) -> bool {
    let Some(music) = item.music.as_ref() else {
        return false;
    };
    let matches_id =
        |value: Option<&str>| value.is_some_and(|value| value.eq_ignore_ascii_case(id));
    match entity {
        Some("recording" | "track") => {
            item.kind == "track" && matches_id(music.recording_id.as_deref())
        }
        Some("album") => {
            matches!(item.kind.as_str(), "album" | "track")
                && (matches_id(music.release_group_id.as_deref())
                    || matches_id(music.release_id.as_deref()))
        }
        None => {
            music_inventory_match(item, id, Some("album"))
                || music_inventory_match(item, id, Some("recording"))
        }
        _ => false,
    }
}

pub(super) async fn existing_episodes(
    State(state): State<Transport>,
    request: Request<Body>,
) -> Response {
    read(state, request, None).await
}

pub(super) async fn missing_media(
    State(state): State<Transport>,
    Query(page): Query<TmdbPage>,
    request: Request<Body>,
) -> Response {
    read(state, request, Some(page)).await
}

async fn read(state: Transport, request: Request<Body>, page: Option<TmdbPage>) -> Response {
    let (engine, _) = match route_api_context(&state, request.headers()) {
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
    let bytes = match tokio::time::timeout(
        Duration::from_secs(5),
        to_bytes(request.into_body(), 64 * 1024),
    )
    .await
    {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(_)) => {
            return api_error(
                StatusCode::PAYLOAD_TOO_LARGE,
                "remote_input_limit",
                "The media request is too large.",
            )
        }
        Err(_) => {
            return api_error(
                StatusCode::REQUEST_TIMEOUT,
                "remote_timeout",
                "The media request did not arrive in time.",
            )
        }
    };
    let Ok(query) = serde_json::from_slice::<MediaQuery>(&bytes) else {
        return api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "validation",
            "Send a valid media object.",
        );
    };
    match coverage(engine, query, page).await {
        Ok(value) => Json(value).into_response(),
        Err(error) => {
            let status = match error.code.as_str() {
                "validation"
                | "music_id"
                | "episode_group_validation"
                | "episode_group_foreign" => StatusCode::UNPROCESSABLE_ENTITY,
                "server_inventory_stale" => StatusCode::SERVICE_UNAVAILABLE,
                _ => StatusCode::BAD_GATEWAY,
            };
            api_error(status, &error.code, &error.message)
        }
    }
}

async fn coverage(engine: Arc<Engine>, query: MediaQuery, page: Option<TmdbPage>) -> Result<Value> {
    let invalid = || {
        AppError::new(
            "validation",
            "Provide a TMDB movie or TV identity and a valid season when applicable.",
        )
    };
    let is_music_kind = |kind: &str| kind.eq_ignore_ascii_case("music") || kind == "音乐";
    let music = query.kind.as_deref().is_some_and(is_music_kind)
        || query
            .media_source
            .as_deref()
            .is_some_and(|source| source.eq_ignore_ascii_case("musicbrainz"));
    if music {
        if query
            .kind
            .as_deref()
            .is_some_and(|kind| !is_music_kind(kind))
            || query.season.is_some()
            || query.episode_group.is_some()
            || query
                .media_source
                .as_deref()
                .is_some_and(|source| !source.eq_ignore_ascii_case("musicbrainz"))
            || !matches!(
                query.music_type.as_deref(),
                None | Some("album" | "recording" | "track")
            )
        {
            return Err(AppError::new(
                "validation",
                "Choose a MusicBrainz album or recording.",
            ));
        }
        let id = query
            .media_id
            .as_ref()
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::new("validation", "Provide the MusicBrainz identifier."))
            .and_then(crate::music::id)?;
        if page.is_none() {
            return Ok(json!({}));
        }
        let entity = query.music_type;
        let item = run_blocking(move || {
            engine.find_server_inventory_item(|item| {
                music_inventory_match(item, &id, entity.as_deref())
            })
        })
        .await?;
        return Ok(if item.is_some() {
            json!([])
        } else {
            json!([missing(None, Vec::new(), 0, 0)])
        });
    }
    let kind = match (query.kind.as_deref(), query.season) {
        (_, Some(0..=99)) | (Some("电视剧" | "tv" | "TV" | "tvshow"), None) => "tv",
        (Some("电影" | "movie" | "Movie"), None) => "movie",
        _ => return Err(invalid()),
    };
    let group = query.episode_group.filter(|group| !group.is_empty());
    if query
        .media_source
        .as_deref()
        .is_some_and(|source| super::parse_media_provider(source) != Some(Tmdb))
        || (group.is_some() && kind != "tv")
        || query.seasons.as_ref().is_some_and(|seasons| {
            seasons.len() > 100
                || seasons
                    .iter()
                    .any(|(season, episodes)| *season > 99 || episodes.len() > 10_000)
        })
    {
        return Err(invalid());
    }
    crate::episode_groups::validate_selection(group.as_deref())?;
    let id = match query.media_id.as_ref() {
        Some(Value::String(id)) => id.parse::<u32>().ok(),
        Some(value) => value.as_u64().and_then(|id| id.try_into().ok()),
        None => query.tmdb_id,
    }
    .filter(|id| *id > 0 && query.tmdb_id.is_none_or(|original| original == *id))
    .ok_or_else(invalid)?;
    let media = Media {
        id,
        kind: kind.into(),
        provider: Tmdb,
        episode_group: group,
        episode_order_revision: None,
        imdb_id: None,
        facts: Default::default(),
        title: String::new(),
        original_title: String::new(),
        aliases: Vec::new(),
        original_language: None,
        year: String::new(),
        overview: String::new(),
        poster: None,
        backdrop: None,
        rating: 0.0,
    };
    let season = query.season;
    let (snapshots, group) = engine
        .check_server_media_availability(ServerMediaAvailabilityRequest { media, season })
        .await?;
    if snapshots.iter().any(|snapshot| !snapshot.current) {
        return Err(AppError::new(
            "server_inventory_stale",
            "Synchronize the configured media servers before checking episode coverage.",
        ));
    }
    let exists = snapshots.iter().any(|snapshot| snapshot.exists);
    let mut present = BTreeMap::<u32, BTreeSet<u32>>::new();
    for snapshot in snapshots {
        for coverage in snapshot.episodes {
            present
                .entry(coverage.season)
                .or_default()
                .extend(coverage.episodes);
        }
    }
    let Some(page) = page else {
        if let Some(season) = query.season.filter(|_| exists) {
            present.entry(season).or_default();
        }
        return Ok(json!(present));
    };
    if kind == "movie" {
        return Ok(if exists {
            json!([])
        } else {
            json!([missing(None, Vec::new(), 0, 0)])
        });
    }
    let expected = match query.seasons.filter(|seasons| !seasons.is_empty()) {
        Some(seasons) => seasons,
        None if group.is_some() => {
            let mut expected = BTreeMap::<u32, BTreeSet<u32>>::new();
            for (season, episode) in group.into_iter().flat_map(|group| group.into_values()) {
                expected.entry(season).or_default().insert(episode);
            }
            expected
        }
        None => {
            let (provider, language) = engine.metadata_provider_snapshot(Some(Tmdb))?;
            let seasons = if let Some(season) = query.season {
                vec![season]
            } else {
                provider
                    .rich_details(id, "tv", &language)
                    .await?
                    .seasons
                    .into_iter()
                    .filter(|season| (1..=99).contains(&season.season) && season.episode_count > 0)
                    .map(|season| season.season)
                    .collect()
            };
            let mut expected = BTreeMap::new();
            use futures_util::{stream, StreamExt};
            let mut loads = stream::iter(seasons.into_iter().map(|season| {
                let provider = &provider;
                let language = &language;
                async move { provider.season(id, season, language).await }
            }))
            .buffer_unordered(4);
            while let Some(season) = loads.next().await {
                let season = season?;
                expected.insert(
                    season.season,
                    season
                        .episodes
                        .into_iter()
                        .map(|episode| episode.episode)
                        .collect(),
                );
            }
            expected
        }
    };
    let items = expected.into_iter().filter_map(|(season, expected)| {
        if expected.is_empty() || query.season.is_some_and(|selected| selected != season) {
            return None;
        }
        let total = expected.len();
        if let Some(existing) = present.get(&season).filter(|episodes| !episodes.is_empty()) {
            let absent: Vec<_> = expected.difference(existing).copied().collect();
            let start = *absent.first()?;
            Some(missing(Some(season), absent, total, start))
        } else {
            Some(missing(Some(season), Vec::new(), total, *expected.first()?))
        }
    });
    let count = page.count.unwrap_or(200).clamp(1, 200);
    let offset = page
        .page
        .unwrap_or(1)
        .saturating_sub(1)
        .saturating_mul(count);
    Ok(json!(items.skip(offset).take(count).collect::<Vec<_>>()))
}

fn missing(season: Option<u32>, episodes: Vec<u32>, total: usize, start: u32) -> Value {
    json!({
        "season": season, "episodes": episodes, "total_episode": total,
        "start_episode": start, "require_complete_coverage": false,
    })
}
