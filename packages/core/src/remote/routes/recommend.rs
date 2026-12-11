use super::{api_error, history_kind_name, media_provider_name, route_api_context, Transport};
use crate::{
    models::{
        BrowseFilters, BrowseMatch, BrowseRequest, BrowseSort, BrowseSource, Media,
        MetadataProviderKind,
    },
    music::{MusicCatalogSource, MusicExploreEntity, MusicExploreMode, MusicExploreRequest},
    providers::CatalogProvider,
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

#[derive(Clone, Default, Deserialize)]
pub(super) struct RecommendationQuery {
    page: Option<u32>,
    count: Option<u32>,
    sort: Option<String>,
    tags: Option<String>,
    sort_by: Option<String>,
    with_genres: Option<String>,
    with_original_language: Option<String>,
    with_keywords: Option<String>,
    with_watch_providers: Option<String>,
    watch_region: Option<String>,
    vote_average: Option<f64>,
    vote_count: Option<u32>,
    release_date: Option<String>,
}

impl From<super::DiscoveryQuery> for RecommendationQuery {
    fn from(query: super::DiscoveryQuery) -> Self {
        Self {
            page: query.page,
            count: query.count,
            sort: query.sort,
            tags: query.tags,
            sort_by: query.sort_by,
            with_genres: query.with_genres,
            with_original_language: query.with_original_language,
            with_keywords: query.with_keywords,
            with_watch_providers: query.with_watch_providers,
            watch_region: query.watch_region,
            vote_average: query.vote_average,
            vote_count: query.vote_count,
            release_date: query.release_date,
        }
    }
}

#[derive(Deserialize)]
pub(super) struct AgentQuery {
    source: Option<String>,
    media_type: Option<String>,
    music_type: Option<String>,
    page: Option<u32>,
    range_name: Option<String>,
    sort_by: Option<String>,
    days: Option<u32>,
    fresh_sort: Option<String>,
    past: Option<bool>,
    future: Option<bool>,
    min_listen_count: Option<u32>,
    with_cover: Option<bool>,
}

pub(super) async fn agent(
    State(state): State<Transport>,
    headers: HeaderMap,
    Query(query): Query<AgentQuery>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    match agent_recommendations(&engine, query).await {
        Ok(data) => Json(json!({"success": true, "message": null, "data": data})).into_response(),
        Err(error) => {
            Json(json!({"success": false, "message": error.message, "data": null})).into_response()
        }
    }
}

async fn agent_recommendations(engine: &Engine, query: AgentQuery) -> Result<Vec<Value>> {
    const COUNT: u32 = 20;
    let source = query.source.as_deref().unwrap_or("tmdb_trending");
    let kind = match query.media_type.as_deref().unwrap_or("all") {
        "movie" | "电影" => "movie",
        "tv" | "电视剧" => "tv",
        "music" | "音乐" => "music",
        "all" => "all",
        _ => return Err(invalid()),
    };
    let page = query.page.unwrap_or(1).max(1);
    if matches!(source, "listenbrainz_chart" | "listenbrainz_fresh") {
        let fresh = source == "listenbrainz_fresh";
        let entity = match query.music_type.as_deref() {
            None if !fresh => MusicExploreEntity::Recording,
            None | Some("album") => MusicExploreEntity::Album,
            Some("recording") if !fresh => MusicExploreEntity::Recording,
            _ => return Err(invalid()),
        };
        if !matches!(kind, "all" | "music") {
            return Err(invalid());
        }
        let request = MusicExploreRequest {
            mode: if fresh {
                MusicExploreMode::Fresh
            } else {
                MusicExploreMode::Chart
            },
            entity,
            page,
            count: COUNT,
            range_name: query.range_name.unwrap_or_else(|| "this_month".into()),
            sort_by: query.sort_by.unwrap_or_else(|| "listen_count.desc".into()),
            days: query.days.unwrap_or(14),
            sort: query.fresh_sort.unwrap_or_else(|| "release_date".into()),
            past: query.past.unwrap_or(true),
            future: query.future.unwrap_or(true),
            min_listen_count: query.min_listen_count.unwrap_or_default(),
            with_cover: query.with_cover.unwrap_or_default(),
            ..Default::default()
        };
        let result = engine.music_explore(request).await?;
        return Ok(result
            .items
            .into_iter()
            .map(|item| {
                let entity = match item.entity {
                    MusicExploreEntity::Album => "album",
                    MusicExploreEntity::Recording => "recording",
                };
                let artist_ids: Vec<_> = item.artist_id.into_iter().collect();
                let year = item.release_date.as_deref().and_then(|date| date.get(..4)?.parse::<u32>().ok());
                json!({
                    "media_source": "musicbrainz", "media_id": item.id, "type": "music",
                    "music_type": entity, "title": item.title, "artist": item.artist_name,
                    "artists": [item.artist_name], "artist_ids": artist_ids,
                    "album": item.album, "album_id": (entity == "album").then_some(&item.id),
                    "cover": item.cover, "poster_path": item.cover, "release_date": item.release_date,
                    "year": year, "listen_count": item.listen_count,
                    "detail_link": format!("https://musicbrainz.org/{}/{}", if entity == "album" { "release-group" } else { "recording" }, item.id),
                })
            })
            .collect());
    }
    if kind == "music" || source.starts_with("music_") {
        return Err(invalid());
    }
    let query = RecommendationQuery {
        page: Some(page),
        count: Some(COUNT),
        with_original_language: (source == "tmdb_tvs").then(|| "zh|en|ja|ko".into()),
        ..Default::default()
    };
    let mut items = if source == "douban_hot" {
        let mut items = Vec::new();
        if matches!(kind, "all" | "movie") {
            items.extend(recommendations(engine, "douban_movie_hot", query.clone()).await?);
        }
        if matches!(kind, "all" | "tv") {
            items.extend(recommendations(engine, "douban_tv_hot", query).await?);
        }
        items
    } else {
        recommendations(engine, source, query).await?
    };
    items.truncate(COUNT as usize);
    Ok(items.into_iter().map(|item| {
        let kind = match item["type"].as_str() {
            Some("电影") => Some("movie"),
            Some("电视剧") => Some("tv"),
            _ => None,
        };
        let source = item["media_source"].as_str();
        let id = item["media_id"].as_str().unwrap_or_default();
        let detail_link = match source {
            Some("themoviedb") => kind.map(|kind| format!("https://www.themoviedb.org/{kind}/{id}")),
            Some("douban") => Some(format!("https://movie.douban.com/subject/{id}/")),
            Some("bangumi") => Some(format!("https://bgm.tv/subject/{id}")),
            _ => None,
        };
        json!({
            "title": item["title"], "en_title": item["en_title"], "year": item["year"],
            "type": kind, "season": item["season"], "imdb_id": item["imdb_id"],
            "tmdb_id": (source == Some("themoviedb")).then_some(id),
            "douban_id": (source == Some("douban")).then_some(id),
            "bangumi_id": (source == Some("bangumi")).then_some(id),
            "anilist_id": (source == Some("anilist")).then_some(id),
            "media_source": source, "media_id": item["media_id"], "vote_average": item["vote_average"],
            "poster_path": item["poster_path"], "detail_link": detail_link,
        })
    }).collect())
}

pub(super) async fn read(
    State(state): State<Transport>,
    Path(catalog): Path<String>,
    Query(query): Query<RecommendationQuery>,
    headers: HeaderMap,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    match recommendations(&engine, &catalog, query).await {
        Ok(items) => Json(items).into_response(),
        Err(error) => {
            let status = match error.code.as_str() {
                "not_found" => StatusCode::NOT_FOUND,
                "validation" | "browse_request" | "browse_filters" => StatusCode::BAD_REQUEST,
                _ => StatusCode::BAD_GATEWAY,
            };
            api_error(status, &error.code, &error.message)
        }
    }
}

pub(super) async fn recommendations(
    engine: &Engine,
    catalog: &str,
    query: RecommendationQuery,
) -> Result<Vec<Value>> {
    use BrowseSource::*;
    use MetadataProviderKind::*;
    let page = query.page.unwrap_or(1);
    let count = query.count.unwrap_or(30);
    if !(1..=500).contains(&page) || !(1..=100).contains(&count) {
        return Err(invalid());
    }
    if catalog == "source" {
        return Ok(Vec::new());
    }
    if matches!(catalog, "music_weekly" | "music_douban") {
        let douban = catalog == "music_douban";
        let source = if douban {
            MusicCatalogSource::DoubanMusic
        } else {
            MusicCatalogSource::MusicBrainz
        };
        let result = engine
            .music_explore(MusicExploreRequest {
                mode: if douban {
                    MusicExploreMode::DoubanChart
                } else {
                    MusicExploreMode::Chart
                },
                range_name: "this_week".into(),
                page,
                count,
                ..Default::default()
            })
            .await?;
        return Ok(result
            .albums
            .iter()
            .map(|album| {
                let mut item = super::music::music_album(album, source);
                item["image"] = item["cover_url"].clone();
                item["cover"] = item["cover_url"].clone();
                item["listen_count"] = json!(result
                    .items
                    .iter()
                    .find(|entry| entry.id == album.id)
                    .and_then(|entry| entry.listen_count));
                item
            })
            .collect());
    }
    let (provider_kind, kind, source) = match catalog {
        "tmdb_trending" => (Tmdb, "all", Trending),
        "tmdb_movies" => (Tmdb, "movie", Filtered),
        "tmdb_tvs" => (Tmdb, "tv", Filtered),
        "douban_movies" => (Douban, "movie", Filtered),
        "douban_tvs" => (Douban, "tv", Filtered),
        "douban_showing" | "douban_movie_showing" => (Douban, "movie", NowPlaying),
        "douban_movie_hot" => (Douban, "movie", Popular),
        "douban_movie_top250" => (Douban, "movie", TopRated),
        "douban_tv_hot" => (Douban, "tv", Popular),
        "douban_tv_animation" => (Douban, "tv", DoubanAnimation),
        "douban_tv_weekly_chinese" => (Douban, "tv", DoubanWeeklyChinese),
        "douban_tv_weekly_global" => (Douban, "tv", DoubanWeeklyGlobal),
        "bangumi_calendar" => (Bangumi, "tv", Trending),
        _ => {
            return Err(AppError::new(
                "not_found",
                "Unknown recommendation catalog.",
            ))
        }
    };
    let mut request = BrowseRequest {
        provider: Some(provider_kind),
        kind: kind.into(),
        source,
        page,
        ..Default::default()
    };
    if provider_kind == Douban && source == Filtered {
        request.douban_sort = query.sort;
        request.douban_tags =
            text(query.tags).map(|tags| tags.split(',').map(str::to_owned).collect());
    } else if provider_kind == Tmdb && source == Filtered {
        request.sort = match query.sort_by.as_deref() {
            None | Some("popularity.desc") => BrowseSort::Popularity,
            Some("popularity.asc") => BrowseSort::PopularityAscending,
            Some("vote_average.desc") => BrowseSort::Rating,
            Some("vote_average.asc") => BrowseSort::RatingAscending,
            Some("primary_release_date.desc" | "release_date.desc" | "first_air_date.desc") => {
                BrowseSort::ReleaseDate
            }
            Some("primary_release_date.asc" | "release_date.asc" | "first_air_date.asc") => {
                BrowseSort::ReleaseDateAscending
            }
            _ => return Err(invalid()),
        };
        let (genres, genre_match) = ids(query.with_genres)?;
        let (keywords, keyword_match) = ids(query.with_keywords)?;
        let (providers, watch_provider_match) = ids(query.with_watch_providers)?;
        let watch_region = match text(query.watch_region) {
            Some(region) => Some(region),
            None if !providers.is_empty() => {
                let language = engine.settings()?.language;
                let region = language
                    .split('-')
                    .skip(1)
                    .find(|part| {
                        part.len() == 2 && part.bytes().all(|byte| byte.is_ascii_alphabetic())
                    })
                    .map(str::to_ascii_uppercase)
                    .unwrap_or_else(|| {
                        if language.starts_with("zh") {
                            "CN".into()
                        } else {
                            "US".into()
                        }
                    });
                Some(region)
            }
            None => None,
        };
        request.genre_ids = genres;
        request.filters = Some(BrowseFilters {
            original_language: text(query.with_original_language),
            min_rating: Some(query.vote_average.unwrap_or_default()),
            min_votes: Some(query.vote_count.unwrap_or_default()),
            release_from: text(query.release_date),
            genre_match,
            keyword_ids: keywords,
            keyword_match,
            watch_region,
            watch_provider_match,
            watch_provider_ids: providers,
            ..Default::default()
        });
    }
    crate::catalog::validate(&request)?;
    let result = match provider_kind {
        Douban => engine.douban()?.browse_chart_page(&request, count).await?,
        Bangumi => engine.bangumi()?.browse_calendar_page(page, count).await?,
        Tmdb => {
            engine
                .tmdb()?
                .browse(&request, &engine.settings()?.language)
                .await?
        }
        _ => return Err(invalid()),
    };
    Ok(result
        .items
        .into_iter()
        .take(count as usize)
        .map(media)
        .collect())
}

fn media(item: Media) -> Value {
    json!({
        "type": history_kind_name(&item.kind), "media_source": media_provider_name(item.provider),
        "media_id": item.id.to_string(), "title": item.title, "original_title": item.original_title,
        "year": item.year, "overview": item.overview, "poster_path": item.poster,
        "backdrop_path": item.backdrop, "vote_average": item.rating, "imdb_id": item.imdb_id,
    })
}

fn text(value: Option<String>) -> Option<String> {
    value.filter(|value| !value.trim().is_empty())
}

fn ids(value: Option<String>) -> Result<(Vec<u32>, BrowseMatch)> {
    let Some(value) = text(value) else {
        return Ok((Vec::new(), BrowseMatch::All));
    };
    let any = value.contains('|');
    if any && value.contains(',') {
        return Err(invalid());
    }
    let values = value
        .split(if any { '|' } else { ',' })
        .map(|id| id.parse::<u32>().map_err(|_| invalid()))
        .collect::<Result<_>>()?;
    Ok((
        values,
        if any {
            BrowseMatch::Any
        } else {
            BrowseMatch::All
        },
    ))
}

fn invalid() -> AppError {
    AppError::new(
        "validation",
        "Check the recommendation filters, page, and result count.",
    )
}
