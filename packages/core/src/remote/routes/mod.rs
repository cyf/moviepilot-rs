use super::{api_context_with, api_error, route_api_context, token_equal, Transport};
use crate::{metadata::HttpArtwork, providers::ArtworkProvider, AppError, Engine};
use axum::{
    body::{to_bytes, Body},
    extract::{Query, Request, State},
    http::{header, HeaderMap, HeaderValue, Method, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{sync::Arc, time::Duration};

mod anilist;
mod classification;
mod cookiecloud;
mod dashboard;
mod download;
mod history;
mod identifiers;
mod media;
mod media_server;
mod messages;
mod modules;
mod music;
mod recognition;
mod recommend;
mod rule;
pub(super) mod search_recommendation;
mod site;
mod storage;
mod subscription;
mod subscription_community;
mod subscription_search;
mod system;
mod tools_api;
mod torrent;
mod transfer;
mod user;
pub(super) mod web_agent;
mod workflow;

pub(super) fn routes() -> Router<Transport> {
    Router::new()
        .route("/api/v1/mcp/tools", get(tools_api::list))
        .route("/api/v1/mcp/tools/call", post(tools_api::call))
        .route("/api/v1/mcp/tools/{name}", get(tools_api::detail))
        .route("/api/v1/mcp/tools/{name}/schema", get(tools_api::schema))
        .route("/api/v1/anilist/trending", get(anilist::browse))
        .route("/api/v1/anilist/popular-this-season", get(anilist::browse))
        .route("/api/v1/anilist/discover", get(anilist::browse))
        .route("/api/v1/anilist/credits/{id}", get(anilist::item))
        .route("/api/v1/anilist/recommend/{id}", get(anilist::item))
        .route("/api/v1/anilist/person/{id}", get(anilist::item))
        .route("/api/v1/anilist/person/credits/{id}", get(anilist::item))
        .route("/api/v1/anilist/{id}", get(anilist::item))
        .route("/api/v1/bangumi/{*path}", get(media::provider_item))
        .route("/api/v1/douban/{*path}", get(media::provider_item))
        .route("/api/v1/rule/builtin", get(rule::read))
        .route("/api/v1/rule/custom", get(rule::read).post(rule::create))
        .route("/api/v1/rule/groups", get(rule::read).post(rule::create))
        .route(
            "/api/v1/rule/custom/{id}",
            axum::routing::put(rule::mutate).delete(rule::mutate),
        )
        .route(
            "/api/v1/rule/groups/{*id}",
            axum::routing::put(rule::mutate).delete(rule::mutate),
        )
        .route(
            "/cookiecloud",
            get(cookiecloud::root).post(cookiecloud::root),
        )
        .route(
            "/cookiecloud/",
            get(cookiecloud::root).post(cookiecloud::root),
        )
        .route(
            "/cookiecloud/update",
            post(cookiecloud::upload).options(cookiecloud::preflight),
        )
        .route(
            "/cookiecloud/get/{key}",
            get(cookiecloud::read)
                .post(cookiecloud::read)
                .options(cookiecloud::preflight),
        )
        .route("/api/v1/dashboard/{action}", get(dashboard::read))
        .route(
            "/api/v1/dashboard/schedule/{id}/progress",
            get(dashboard::progress),
        )
        .route(
            "/api/v1/dashboard/schedule2/{id}/progress",
            get(dashboard::progress),
        )
        .route("/api/v1/media/category", get(handle_api_categories))
        .route(
            "/api/v1/media/category/config",
            get(classification::category_config),
        )
        .route(
            "/api/v1/media/classification/policy",
            get(classification::policy).put(classification::publish),
        )
        .route(
            "/api/v1/media/classification/validate",
            post(classification::validate),
        )
        .route(
            "/api/v1/media/classification/preview",
            post(classification::preview),
        )
        .route(
            "/api/v1/media/classification/fields",
            get(classification::fields),
        )
        .route(
            "/api/v1/media/classification/impact",
            post(classification::impact),
        )
        .route(
            "/api/v1/media/classification/history",
            get(classification::history),
        )
        .route(
            "/api/v1/media/classification/rollback/{revision}",
            post(classification::rollback),
        )
        .route("/api/v1/media/source", get(media::sources))
        .route("/api/v1/media/scrape/{storage}", post(media::scrape))
        .route("/api/v1/media/search", get(media::search))
        .route("/api/v1/media/groups/{id}", get(media::groups))
        .route(
            "/api/v1/media/group/seasons/{id}",
            get(media::group_seasons),
        )
        .route("/api/v1/music/explore", get(music::explore))
        .route("/api/v1/music/recognize", post(music::recognize))
        .route("/api/v1/music/library/status", post(music::library_status))
        .route("/api/v1/music/album/{id}", get(music::album))
        .route(
            "/api/v1/music/album/{id}/related",
            get(music::related_albums),
        )
        .route("/api/v1/music/artist/{id}", get(music::artist))
        .route(
            "/api/v1/music/artist/{id}/related",
            get(music::related_artists),
        )
        .route(
            "/api/v1/music/artist/{id}/albums",
            get(music::artist_albums),
        )
        .route(
            "/api/v1/music/cache",
            get(music::cache).delete(music::clear_cache),
        )
        .route(
            "/api/v1/music/cache/{*key}",
            axum::routing::delete(music::delete_cache),
        )
        .route("/api/v1/media/recognize", get(recognition::title))
        .route("/api/v1/media/recognize2", get(recognition::title))
        .route("/api/v1/media/recognize_file", get(recognition::file))
        .route("/api/v1/media/recognize_file2", get(recognition::file))
        .route("/api/v1/media/seasons", get(handle_api_seasons))
        .route("/api/v1/media/{media_id}", get(handle_api_media))
        .route(
            "/api/v1/tmdb/cache",
            get(recognition::tmdb_cache).delete(recognition::clear_tmdb_cache),
        )
        .route(
            "/api/v1/tmdb/cache/{*key}",
            axum::routing::delete(recognition::delete_tmdb_cache_entry),
        )
        .route("/api/v1/tmdb/seasons/{id}", get(handle_api_tmdb_seasons))
        .route(
            "/api/v1/torrent/cache",
            get(torrent::list).delete(torrent::clear),
        )
        .route("/api/v1/torrent/cache/refresh", post(torrent::refresh))
        .route(
            "/api/v1/torrent/cache/{domain}/{hash}",
            axum::routing::delete(torrent::remove),
        )
        .route(
            "/api/v1/torrent/cache/reidentify/{domain}/{hash}",
            post(torrent::reidentify),
        )
        .route("/api/v1/tmdb/{id}/{season}", get(handle_api_tmdb_episodes))
        .route(
            "/api/v1/tmdb/{action}/{id}/{kind}",
            get(handle_api_tmdb_related),
        )
        .route(
            "/api/v1/tmdb/collection/{id}",
            get(handle_api_tmdb_collection),
        )
        .route("/api/v1/tmdb/person/{id}", get(handle_api_tmdb_person))
        .route(
            "/api/v1/tmdb/person/credits/{id}",
            get(handle_api_tmdb_person_credits),
        )
        .route("/api/v1/system/ping", get(handle_api_ping))
        .route("/api/v1/system/modulelist", get(modules::list))
        .route("/api/v1/system/module-catalog", get(modules::catalog))
        .route("/api/v1/system/moduletest/{id}", get(modules::check))
        .route(
            "/api/v1/system/settings",
            get(system::settings_contracts).post(system::update_setting),
        )
        .route(
            "/api/v1/system/settings/catalog",
            get(system::settings_contracts),
        )
        .route(
            "/api/v1/system/settings/describe/{key}",
            get(system::settings_contracts),
        )
        .route("/api/v1/user/current", get(user::current))
        .route(
            "/api/v1/user/config/{key}",
            get(user::read).post(user::save),
        )
        .route(
            "/api/v1/system/nettest/targets",
            get(system::network_targets_list),
        )
        .route("/api/v1/system/nettest", get(system::network_probe))
        .route("/api/v1/system/global", get(system::global))
        .route("/api/v1/system/global/user", get(system::user))
        .route(
            "/api/v1/system/database/backups",
            get(system::backups).post(system::create_backup),
        )
        .route(
            "/api/v1/system/database/backups/{name}/verify",
            post(system::verify_backup),
        )
        .route(
            "/api/v1/system/database/backups/{name}",
            axum::routing::delete(system::delete_backup),
        )
        .route(
            "/api/v1/system/identifiers",
            get(identifiers::read).post(identifiers::update),
        )
        .route(
            "/api/v1/workflow",
            get(workflow::list).post(workflow::create),
        )
        .route(
            "/api/v1/workflow/",
            get(workflow::list).post(workflow::create),
        )
        .route("/api/v1/workflow/agent", get(workflow::list))
        .route("/api/v1/workflow/actions", get(workflow::actions))
        .route("/api/v1/workflow/event_types", get(workflow::event_types))
        .route("/api/v1/workflow/shares", get(workflow::shares))
        .route("/api/v1/workflow/share", post(workflow::publish))
        .route(
            "/api/v1/workflow/share/{id}",
            axum::routing::delete(workflow::withdraw),
        )
        .route("/api/v1/workflow/fork", post(workflow::fork))
        .route(
            "/api/v1/workflow/{id}",
            get(workflow::read)
                .put(workflow::update)
                .delete(workflow::remove),
        )
        .route("/api/v1/workflow/{id}/{action}", post(workflow::control))
        .route("/api/v1/system/runscheduler", get(dashboard::run_schedule))
        .route("/api/v1/system/runscheduler2", get(dashboard::run_schedule))
        .route(
            "/api/v1/system/setting/public/EpisodeFormatRuleTable",
            get(transfer::episode_rules),
        )
        .route(
            "/api/v1/system/setting/public/{key}",
            get(system::public_setting),
        )
        .route(
            "/api/v1/system/setting/EpisodeFormatRuleTable",
            post(transfer::save_episode_rules),
        )
        .route(
            "/api/v1/system/setting/{key}",
            get(system::setting).post(system::save_setting),
        )
        .route(
            "/api/v1/history/download",
            get(handle_download_history).delete(history::remove),
        )
        .route(
            "/api/v1/history/transfer",
            get(handle_transfer_history).delete(history::remove),
        )
        .route(
            "/api/v1/history/transfer/{id}/ai-redo",
            post(history::retry_transfer),
        )
        .route(
            "/api/v1/transfer/queue",
            get(transfer::queue).delete(transfer::remove_queue),
        )
        .route("/api/v1/transfer/name", get(transfer::name))
        .route(
            "/api/v1/history/transfer/all",
            axum::routing::delete(history::clear_transfer),
        )
        .route(
            "/api/v1/history/empty/transfer",
            get(history::clear_transfer),
        )
        .route("/api/v1/transfer/manual", post(transfer::manual))
        .route(
            "/api/v1/transfer/manual/history",
            post(transfer::manual_history),
        )
        .route(
            "/api/v1/transfer/manual/target-path",
            post(transfer::manual_target),
        )
        .route(
            "/api/v1/transfer/episode-format/recommend",
            post(transfer::recommend_format),
        )
        .route("/api/v1/transfer/queue/page", get(transfer::queue_page))
        .route(
            "/api/v1/transfer/tasks/manual-reviews",
            get(transfer::manual_reviews),
        )
        .route(
            "/api/v1/transfer/tasks/{id}/manual-review",
            get(transfer::manual_review).post(transfer::resume_manual_review),
        )
        .route("/api/v1/transfer/now", get(transfer::run))
        .route("/api/v1/mediaserver/{action}", get(handle_api_media_server))
        .route("/api/v1/mediaserver/exists", get(handle_api_media_exists))
        .route(
            "/api/v1/mediaserver/exists_remote",
            post(media_server::existing_episodes),
        )
        .route(
            "/api/v1/mediaserver/notexists",
            post(media_server::missing_media),
        )
        .route(
            "/api/v1/mediaserver/play/{*item_id}",
            get(handle_api_server_play),
        )
        .route("/api/v1/storage/options", get(handle_api_storage_options))
        .route("/api/v1/storage/catalog", get(storage::catalog))
        .route("/api/v1/storage/directories", get(storage::directories))
        .route("/api/v1/storage/list", post(handle_api_storage_list))
        .route("/api/v1/storage/agent/list", post(handle_api_storage_list))
        .route("/api/v1/storage/manage", post(storage::manage))
        .route("/api/v1/storage/{action}", post(storage::access))
        .route(
            "/api/v1/site/",
            get(handle_api_sites).post(site::create).put(site::update),
        )
        .route(
            "/api/v1/site",
            get(handle_api_sites).post(site::create).put(site::update),
        )
        .route(
            "/api/v1/site/{id}",
            get(handle_api_site).delete(site::remove),
        )
        .route("/api/v1/site/mapping", get(site::mapping))
        .route("/api/v1/site/supporting", get(site::supporting))
        .route("/api/v1/site/icon/{id}", get(site::icon))
        .route("/api/v1/site/agent", get(site::agent_sites))
        .route("/api/v1/site/media/{media_type}", get(site::media_sites))
        .route("/api/v1/site/priorities", post(site::priorities))
        .route("/api/v1/site/reset", get(site::reset).post(site::reset))
        .route("/api/v1/site/rss", get(site::rss_sites))
        .route("/api/v1/site/domain/{host}", get(site::domain))
        .route("/api/v1/site/statistic", get(site::access_statistics))
        .route(
            "/api/v1/site/statistic/{host}",
            get(site::access_statistics_for_host),
        )
        .route(
            "/api/v1/site/cookiecloud",
            get(site::sync_cookiecloud).post(site::sync_cookiecloud),
        )
        .route("/api/v1/site/test/{id}", get(site::test))
        .route("/api/v1/site/resource/{id}", get(site::resources))
        .route("/api/v1/site/category/{id}", get(site::categories))
        .route("/api/v1/site/cookie/{id}/set", post(site::set_cookie))
        .route("/api/v1/site/cookie/{id}", post(site::login))
        .route("/api/v1/site/userdata/latest", get(site::latest))
        .route(
            "/api/v1/site/userdata/{id}",
            get(site::history).post(site::refresh),
        )
        .route("/api/v1/search/title", get(handle_api_resource_title))
        .route("/api/v1/search/last", get(handle_api_search_last))
        .route(
            "/api/v1/search/recommend",
            post(search_recommendation::recommend),
        )
        .route(
            "/api/v1/search/last/context",
            get(handle_api_search_last_context),
        )
        .route("/api/v1/search/media/{id}", get(handle_api_resource_media))
        .route(
            "/api/v1/search/title/stream",
            get(handle_api_resource_title_stream),
        )
        .route(
            "/api/v1/search/media/{id}/stream",
            get(handle_api_resource_media_stream),
        )
        .route(
            "/api/v1/search/subtitle/title",
            get(handle_api_subtitle_title),
        )
        .route(
            "/api/v1/search/subtitle/media/{id}",
            get(handle_api_subtitle_media),
        )
        .route(
            "/api/v1/search/subtitle/title/stream",
            get(handle_api_subtitle_title_stream),
        )
        .route(
            "/api/v1/search/subtitle/media/{id}/stream",
            get(handle_api_subtitle_media_stream),
        )
        .route(
            "/api/v1/download/",
            get(handle_api_current_downloads).post(handle_api_submit_download),
        )
        .route(
            "/api/v1/download",
            get(handle_api_current_downloads).post(handle_api_submit_download),
        )
        .route("/api/v1/download/add", post(handle_api_submit_download))
        .route(
            "/api/v1/download/artist-collection",
            post(handle_api_submit_download),
        )
        .route("/api/v1/download/subtitle", post(handle_api_save_subtitle))
        .route("/api/v1/download/clients", get(handle_api_downloaders))
        .route("/api/v1/download/paths", get(handle_api_download_paths))
        .route(
            "/api/v1/download/{hash}/files",
            get(download::files).put(download::set_files),
        )
        .route(
            "/api/v1/download/{hash}/classify-source",
            post(download::classify),
        )
        .route(
            "/api/v1/download/{hash}",
            axum::routing::patch(download::update).delete(download::remove),
        )
        .route(
            "/api/v1/download/start/{hash}",
            get(handle_api_download_start),
        )
        .route(
            "/api/v1/download/stop/{hash}",
            get(handle_api_download_stop),
        )
        .route("/api/v1/subscribe/seerr", post(handle_api_seerr))
        .route(
            "/api/v1/subscribe/popular",
            get(subscription_community::popular),
        )
        .route(
            "/api/v1/subscribe/shares",
            get(subscription_community::shares),
        )
        .route(
            "/api/v1/subscribe/share",
            post(subscription_community::publish),
        )
        .route(
            "/api/v1/subscribe/share/statistics",
            get(subscription_community::statistics),
        )
        .route(
            "/api/v1/subscribe/share/{id}",
            axum::routing::delete(subscription_community::withdraw),
        )
        .route("/api/v1/subscribe/fork", post(subscription_community::fork))
        .route(
            "/api/v1/subscribe/follow",
            get(subscription_community::followed)
                .post(subscription_community::follow)
                .delete(subscription_community::unfollow),
        )
        .route(
            "/api/v1/subscribe/",
            get(handle_api_subscriptions)
                .post(handle_api_subscribe)
                .put(subscription::update),
        )
        .route(
            "/api/v1/subscribe",
            get(handle_api_subscriptions)
                .post(handle_api_subscribe)
                .put(subscription::update),
        )
        .route("/api/v1/subscribe/list", get(handle_api_subscriptions))
        .route(
            "/api/v1/subscribe/refresh",
            get(subscription_search::refresh).post(subscription_search::refresh),
        )
        .route(
            "/api/v1/subscribe/check",
            get(subscription_search::check).post(subscription_search::check),
        )
        .route(
            "/api/v1/subscribe/search",
            get(subscription_search::search_all).post(subscription_search::search_all),
        )
        .route(
            "/api/v1/subscribe/search/{id}",
            get(subscription_search::search_one).post(subscription_search::search_one),
        )
        .route(
            "/api/v1/subscribe/execution/batches",
            get(subscription_search::batches),
        )
        .route(
            "/api/v1/subscribe/execution/batches/{id}",
            get(subscription_search::batch),
        )
        .route(
            "/api/v1/subscribe/execution/batches/{id}/cancel",
            axum::routing::put(subscription_search::cancel),
        )
        .route("/api/v1/subscribe/files/{id}", get(subscription::files))
        .route(
            "/api/v1/subscribe/reset/{id}",
            get(subscription_search::reset).post(subscription_search::reset),
        )
        .route(
            "/api/v1/subscribe/{id}/logs",
            get(subscription_search::logs),
        )
        .route(
            "/api/v1/subscribe/{id}/logs/download",
            get(subscription_search::download_logs),
        )
        .route(
            "/api/v1/subscribe/{id}/activity",
            get(subscription_search::activity),
        )
        .route(
            "/api/v1/subscribe/{id}/activity/{event_id}",
            get(subscription_search::activity_detail),
        )
        .route(
            "/api/v1/subscribe/media/{id}",
            get(subscription::by_media).delete(subscription::delete_by_media),
        )
        .route(
            "/api/v1/subscribe/history/{key}",
            get(subscription::history).delete(subscription::delete_history),
        )
        .route(
            "/api/v1/subscribe/{id}",
            get(handle_api_subscription).delete(handle_api_delete_subscription),
        )
        .route(
            "/api/v1/subscribe/status/{id}",
            axum::routing::put(handle_api_subscription_status),
        )
        .route(
            "/api/v1/message/",
            get(messages::verify).post(handle_api_message),
        )
        .route(
            "/api/v1/message",
            get(messages::verify).post(handle_api_message),
        )
        .route(
            "/api/v1/message/web",
            get(handle_web_history).post(handle_web_message),
        )
        .route("/api/v1/message/agent/stream", post(web_agent::stream))
        .route("/api/v1/message/agent/callback", post(web_agent::callback))
        .route("/api/v1/message/webpush/send", post(messages::browser_push))
        .route("/api/v1/notification/manage", post(messages::manage))
        .route(
            "/api/v1/message/agent/upload",
            post(web_agent::upload).layer(axum::extract::DefaultBodyLimit::max(
                crate::agent::audio::MAX_AUDIO_BYTES + 16 * 1024,
            )),
        )
        .route("/api/v1/message/agent/file/{id}", get(web_agent::file))
        .route("/api/v1/message/agent/commands", get(web_agent::commands))
        .route(
            "/api/v1/message/agent/commands/run",
            post(web_agent::run_command),
        )
        .route("/api/v1/message/agent/sessions", get(web_agent::sessions))
        .route(
            "/api/v1/message/agent/sessions/{session_id}",
            get(web_agent::detail).delete(web_agent::remove),
        )
        .route(
            "/api/v1/message/agent/sessions/{session_id}/display",
            axum::routing::put(web_agent::save_display),
        )
        .route(
            "/api/v1/message/agent/sessions/{session_id}/stop",
            post(web_agent::stop),
        )
        .route("/api/v1/discover/{catalog}", get(handle_api_discover))
        .route("/api/v1/recommend/{catalog}", get(recommend::read))
        .route("/api/v1/recommend/agent", get(recommend::agent))
        .route(
            "/api/v1/message/notification",
            get(handle_api_notifications).delete(handle_api_clear_notifications),
        )
        .route("/api/v1/system/img/{proxy}", get(handle_api_image))
        .route("/api/v1/system/cache/image", get(handle_api_image))
}

async fn handle_api_ping(State(state): State<Transport>, headers: HeaderMap) -> Response {
    if let Err(response) = route_api_context(&state, &headers) {
        return *response;
    }
    Json(json!({"success": true, "message": null, "data": null})).into_response()
}

#[derive(serde::Deserialize, serde::Serialize)]
struct ResourceSearchQuery {
    keyword: Option<String>,
    mtype: Option<String>,
    page: Option<u32>,
    sites: Option<String>,
    media_source: Option<String>,
    area: Option<String>,
    season: Option<u32>,
    episode: Option<u32>,
}

const RELEASE_REFERENCE: &str = "moviepilot-release:";

async fn handle_api_search_last(State(state): State<Transport>, headers: HeaderMap) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let history = engine.api_search_history.get(()).await;
    let results = history
        .as_ref()
        .filter(|history| history["params"]["result_type"] == "torrent")
        .map_or_else(|| json!([]), |history| history["results"].clone());
    Json(results).into_response()
}

async fn handle_api_search_last_context(
    State(state): State<Transport>,
    headers: HeaderMap,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let data = engine.api_search_history.get(()).await;
    Json(json!({
        "success": true, "message": null,
        "data": data.as_deref().cloned().unwrap_or_else(|| json!({"params": {}, "results": []})),
    }))
    .into_response()
}

async fn save_search_history(
    engine: &Engine,
    generation: Option<u64>,
    id: Option<&str>,
    result_type: &str,
    query: &ResourceSearchQuery,
    results: &[Value],
) {
    let Some(generation) = generation else {
        return;
    };
    let mut params = json!(query);
    params["media_id"] = json!(id);
    params["result_type"] = json!(result_type);
    let mut size = 0;
    let latest = results
        .iter()
        .take_while(|result| {
            size += result.to_string().len();
            size <= 4 * 1024 * 1024
        })
        .collect::<Vec<_>>();
    let history = json!({"params": params, "results": latest});
    engine
        .api_search_history
        .insert(generation, (), Arc::new(history))
        .await;
}

async fn handle_api_subtitle_title(
    State(state): State<Transport>,
    headers: HeaderMap,
    Query(query): Query<ResourceSearchQuery>,
) -> Response {
    handle_api_subtitle_search(&state, &headers, None, query).await
}

async fn handle_api_subtitle_media(
    State(state): State<Transport>,
    headers: HeaderMap,
    axum::extract::Path(id): axum::extract::Path<String>,
    Query(query): Query<ResourceSearchQuery>,
) -> Response {
    handle_api_subtitle_search(&state, &headers, Some(&id), query).await
}

async fn handle_api_subtitle_title_stream(
    State(state): State<Transport>,
    headers: HeaderMap,
    Query(query): Query<ResourceSearchQuery>,
) -> Response {
    subtitle_stream(state, headers, None, query)
}

async fn handle_api_subtitle_media_stream(
    State(state): State<Transport>,
    headers: HeaderMap,
    axum::extract::Path(id): axum::extract::Path<String>,
    Query(query): Query<ResourceSearchQuery>,
) -> Response {
    subtitle_stream(state, headers, Some(id), query)
}

fn subtitle_stream(
    state: Transport,
    headers: HeaderMap,
    id: Option<String>,
    query: ResourceSearchQuery,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(permit) = state.api_requests.try_acquire_owned() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let (sender, receiver) = tokio::sync::mpsc::channel::<Value>(8);
    tokio::spawn(async move {
        let _permit = permit;
        let result = tokio::select! {
            _ = sender.closed() => return,
            result = subtitle_results(&engine, id.as_deref(), query, Some(&sender)) => result,
        };
        send_search_completion(&sender, result).await;
    });
    search_stream_response(receiver)
}

async fn handle_api_subtitle_search(
    state: &Transport,
    headers: &HeaderMap,
    id: Option<&str>,
    query: ResourceSearchQuery,
) -> Response {
    let (engine, _) = match route_api_context(state, headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let result = subtitle_results(&engine, id, query, None).await;
    match result {
        Ok(results) if !results.is_empty() => {
            Json(json!({"success": true, "message": null, "data": results})).into_response()
        }
        Ok(_) => Json(json!({"success": false, "message": "No subtitles found.", "data": null}))
            .into_response(),
        Err(error) => {
            Json(json!({"success": false, "message": error.message, "data": null})).into_response()
        }
    }
}

async fn subtitle_results(
    engine: &Engine,
    id: Option<&str>,
    query: ResourceSearchQuery,
    updates: Option<&tokio::sync::mpsc::Sender<Value>>,
) -> crate::Result<Vec<Value>> {
    use crate::models::SiteKind;
    let generation = engine.cache_policy.generation();
    let keyword = if let Some(id) = id {
        let source = query
            .media_source
            .as_deref()
            .and_then(parse_media_provider)
            .ok_or_else(|| AppError::new("validation", "Choose a supported media source."))?;
        let id = parse_media_id(source, id)
            .ok_or_else(|| AppError::new("validation", "Enter a valid media ID."))?;
        let kind = match query.mtype.as_deref() {
            Some("tv" | "电视剧") => "tv",
            Some("movie" | "电影") => "movie",
            None if query.season.is_some() || query.episode.is_some() => "tv",
            None => "movie",
            _ => {
                return Err(AppError::new(
                    "validation",
                    "Choose movie or TV for subtitle search.",
                ))
            }
        };
        let (provider, language) = engine.metadata_provider_snapshot(Some(source))?;
        let media = provider.details(id, kind, &language).await?;
        match (kind, query.season, query.episode) {
            ("tv", season, Some(episode)) => {
                format!("{} S{:02}E{episode:02}", media.title, season.unwrap_or(1))
            }
            ("tv", Some(season), None) => format!("{} S{season:02}", media.title),
            _ => media.title,
        }
    } else {
        query.keyword.clone().unwrap_or_default()
    };
    let sites = query
        .sites
        .as_deref()
        .filter(|sites| !sites.trim().is_empty())
        .map(|sites| {
            sites
                .split(',')
                .map(str::trim)
                .collect::<std::collections::HashSet<_>>()
        });
    let page = query.page.unwrap_or_default().saturating_add(1);
    let mut results = Vec::new();
    let mut last_error = None;
    for site in engine.sites()?.into_iter().filter(|site| {
        site.config.enabled
            && site.credential_saved
            && site.config.kind == SiteKind::Mtorrent
            && sites
                .as_ref()
                .is_none_or(|sites| sites.contains(site.config.id.as_str()))
    }) {
        match engine
            .search_site_subtitles(site.config.id.clone(), site.revision, &keyword, page)
            .await
        {
            Ok(items) => {
                let start = results.len();
                results.extend(items.into_iter().map(|item| json!({
                    "site": site.config.id, "site_name": site.config.name, "subtitle_id": item.file_id.to_string(),
                    "title": item.file_name, "file_name": item.file_name, "language": item.language, "grabs": item.downloads,
                    })));
                if let Some(sender) = updates {
                    for items in results[start..].chunks(25) {
                        if sender
                            .send(json!({"type": "append", "stage": "searching", "items": items}))
                            .await
                            .is_err()
                        {
                            return Err(AppError::new("cancelled", "Subtitle search cancelled."));
                        }
                    }
                }
            }
            Err(error) => last_error = Some(error),
        }
    }
    if results.is_empty() {
        if let Some(error) = last_error {
            return Err(error);
        }
    }
    save_search_history(engine, generation, id, "subtitle", &query, &results).await;
    Ok(results)
}

async fn handle_api_resource_title(
    State(state): State<Transport>,
    headers: HeaderMap,
    Query(query): Query<ResourceSearchQuery>,
) -> Response {
    handle_api_resource_search(&state, &headers, None, query).await
}

async fn handle_api_resource_media(
    State(state): State<Transport>,
    headers: HeaderMap,
    axum::extract::Path(id): axum::extract::Path<String>,
    Query(query): Query<ResourceSearchQuery>,
) -> Response {
    handle_api_resource_search(&state, &headers, Some(&id), query).await
}

async fn handle_api_resource_title_stream(
    State(state): State<Transport>,
    headers: HeaderMap,
    Query(query): Query<ResourceSearchQuery>,
) -> Response {
    resource_stream(state, headers, None, query)
}

async fn handle_api_resource_media_stream(
    State(state): State<Transport>,
    headers: HeaderMap,
    axum::extract::Path(id): axum::extract::Path<String>,
    Query(query): Query<ResourceSearchQuery>,
) -> Response {
    resource_stream(state, headers, Some(id), query)
}

fn resource_stream(
    state: Transport,
    headers: HeaderMap,
    id: Option<String>,
    query: ResourceSearchQuery,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(permit) = state.api_requests.try_acquire_owned() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let (sender, receiver) = tokio::sync::mpsc::channel::<Value>(8);
    tokio::spawn(async move {
        let _permit = permit;
        let request_id = uuid::Uuid::new_v4();
        let topic = format!("resource_search:{request_id}");
        let mut events = engine.events();
        let search = resource_results(&engine, id.as_deref(), query, Some(request_id));
        tokio::pin!(search);
        let mut preview_count = 0;
        let result = loop {
            tokio::select! {
                _ = sender.closed() => return,
                result = &mut search => break result,
                event = events.recv() => {
                    if let Ok(event) = event {
                        if event.topic != topic {
                            continue;
                        }
                        if let Ok(payload) = serde_json::from_str::<Value>(&event.message) {
                            let releases: Vec<crate::models::Release> =
                                serde_json::from_value(payload["releases"].clone()).unwrap_or_default();
                            preview_count += releases.len();
                            let items = releases.into_iter().map(|release| resource_context(release, &None)).collect::<Vec<_>>();
                            let _ = sender.try_send(json!({"type": "append", "stage": "searching", "items": items, "total_items": preview_count}));
                        }
                    }
                }
            }
        };
        send_search_completion(&sender, result).await;
    });
    search_stream_response(receiver)
}

async fn send_search_completion(
    sender: &tokio::sync::mpsc::Sender<Value>,
    result: crate::Result<Vec<Value>>,
) {
    match result {
        Ok(items) => {
            let total = items.len();
            let batch_count = total.div_ceil(25).max(1);
            for batch_index in 0..batch_count {
                let start = batch_index * 25;
                let end = (start + 25).min(total);
                let event = json!({
                    "type": if batch_index == 0 { "replace" } else { "append" },
                    "stage": "filtered", "value": 100, "items": &items[start..end],
                    "total_items": total, "replace_batch": batch_count > 1, "batch_index": batch_index, "batch_count": batch_count,
                });
                if sender.send(event).await.is_err() {
                    return;
                }
            }
            let _ = sender
                .send(json!({"type": "done", "stage": "done", "total_items": total}))
                .await;
        }
        Err(error) => {
            let _ = sender
                .send(json!({"type": "error", "success": false, "message": error.message}))
                .await;
        }
    }
}

fn search_stream_response(receiver: tokio::sync::mpsc::Receiver<Value>) -> Response {
    use axum::response::sse::{Event, KeepAlive, Sse};
    use std::convert::Infallible;
    let stream = futures_util::stream::unfold(receiver, |mut receiver| async move {
        let payload = receiver.recv().await?;
        Some((
            Ok::<_, Infallible>(Event::default().data(payload.to_string())),
            receiver,
        ))
    });
    Sse::new(stream)
        .keep_alive(KeepAlive::default())
        .into_response()
}

async fn handle_api_resource_search(
    state: &Transport,
    headers: &HeaderMap,
    id: Option<&str>,
    query: ResourceSearchQuery,
) -> Response {
    let (engine, _) = match route_api_context(state, headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let result = resource_results(&engine, id, query, None).await;
    match result {
        Ok(results) if !results.is_empty() => {
            Json(json!({"success": true, "message": null, "data": results})).into_response()
        }
        Ok(_) => Json(json!({"success": false, "message": "No resources found.", "data": null}))
            .into_response(),
        Err(error) => {
            Json(json!({"success": false, "message": error.message, "data": null})).into_response()
        }
    }
}

async fn resource_results(
    engine: &Engine,
    id: Option<&str>,
    query: ResourceSearchQuery,
    request_id: Option<uuid::Uuid>,
) -> crate::Result<Vec<Value>> {
    use crate::models::{MetadataProviderKind::Tmdb, ResourceMediaKind, ResourceQuery};
    let generation = engine.cache_policy.generation();
    let kind = match query.mtype.as_deref() {
        Some("movie" | "电影") => Some(ResourceMediaKind::Movie),
        Some("tv" | "电视剧") => Some(ResourceMediaKind::Tv),
        None | Some("") => None,
        _ => {
            return Err(AppError::new(
                "validation",
                "Choose movie or TV for resource search.",
            ))
        }
    };
    let (request, media) = if let Some(id) = id {
        let source = query
            .media_source
            .as_deref()
            .and_then(parse_media_provider)
            .ok_or_else(|| AppError::new("validation", "Choose a supported media source."))?;
        let id = parse_media_id(source, id)
            .ok_or_else(|| AppError::new("validation", "Enter a valid media ID."))?;
        let media_kind = kind.unwrap_or_else(|| {
            if query.season.is_some() {
                ResourceMediaKind::Tv
            } else {
                ResourceMediaKind::Movie
            }
        });
        let (provider, language) = engine.metadata_provider_snapshot(Some(source))?;
        let kind_name = match media_kind {
            ResourceMediaKind::Movie => "movie",
            ResourceMediaKind::Tv => "tv",
        };
        let media = provider.details(id, kind_name, &language).await?;
        let title = if let Some(season) = query.season.filter(|_| media.kind == "tv") {
            format!("{} S{season:02}", media.title)
        } else {
            media.title.clone()
        };
        let request = engine
            .resource_query_for_media(&media, &title, query.area.as_deref() == Some("imdb"))
            .await?;
        (request, (source == Tmdb).then_some(media))
    } else {
        let keyword = query.keyword.clone().unwrap_or_default();
        let request = match kind {
            Some(kind) => ResourceQuery::Categorized {
                query: keyword,
                kind,
            },
            None => ResourceQuery::Text { query: keyword },
        };
        (request, None)
    };
    let sites = query
        .sites
        .as_deref()
        .filter(|sites| !sites.trim().is_empty())
        .map(|sites| {
            sites
                .split(',')
                .map(str::trim)
                .map(str::to_owned)
                .collect::<Vec<_>>()
        });
    let search = engine
        .search_resources_with_progress(
            &request,
            sites.as_deref(),
            sites.is_none(),
            Some(query.page.unwrap_or(0)),
            request_id,
        )
        .await?;
    let media = media.map(|media| {
        json!({
            "media_source": "themoviedb", "media_id": media.id.to_string(), "title": media.title,
            "year": media.year, "type": if media.kind == "movie" { "电影" } else { "电视剧" },
        })
    });
    let results: Vec<_> = search
        .releases
        .into_iter()
        .map(|release| resource_context(release, &media))
        .collect();
    save_search_history(engine, generation, id, "torrent", &query, &results).await;
    Ok(results)
}

fn resource_context(release: crate::models::Release, media: &Option<Value>) -> Value {
    json!({
        "meta_info": null, "media_info": media,
        "torrent_info": {
            "title": release.title, "description": release.description, "size": release.size,
            "seeders": release.seeders, "site_name": release.indexer, "pubdate": release.attributes.published_at,
            "downloadvolumefactor": release.attributes.download_volume_factor,
            "uploadvolumefactor": release.attributes.upload_volume_factor,
            "enclosure": format!("{RELEASE_REFERENCE}{}", release.guid),
        },
    })
}

fn site_response(site: crate::models::Site) -> Value {
    let config = site.config;
    let domain = url::Url::parse(&config.url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned));
    json!({
        "id": config.id, "name": config.name, "domain": domain, "url": config.url,
        "pri": config.priority, "ua": config.user_agent, "timeout": config.timeout_seconds,
        "is_active": config.enabled, "downloader": config.downloader_id, "adapter": config.kind,
    })
}

async fn handle_api_sites(
    State(state): State<Transport>,
    headers: HeaderMap,
    Query(query): Query<NotificationPage>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    match engine.sites() {
        Ok(sites) => site_page(sites, query),
        Err(error) => api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &error.code,
            &error.message,
        ),
    }
}

fn site_page(sites: Vec<crate::models::Site>, query: NotificationPage) -> Response {
    let total = sites.len().to_string();
    let count = query.count.unwrap_or(100).clamp(1, 100);
    let offset = query
        .page
        .unwrap_or(1)
        .saturating_sub(1)
        .saturating_mul(count);
    let sites: Vec<_> = sites
        .into_iter()
        .skip(offset)
        .take(count)
        .map(site_response)
        .collect();
    ([("X-Total-Count", total)], Json(sites)).into_response()
}

async fn handle_api_site(
    State(state): State<Transport>,
    headers: HeaderMap,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    match engine.db.get::<crate::models::Site>("sites", &id) {
        Ok(Some(site)) => Json(site_response(site)).into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &error.code,
            &error.message,
        ),
    }
}

async fn handle_api_storage_options(
    State(state): State<Transport>,
    headers: HeaderMap,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    match engine.storage_options() {
        Ok(options) => Json(options).into_response(),
        Err(error) => api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &error.code,
            &error.message,
        ),
    }
}

#[derive(serde::Deserialize)]
struct StorageListQuery {
    sort: Option<String>,
    keyword: Option<String>,
}

#[derive(serde::Deserialize)]
struct StorageListItem {
    storage: Option<String>,
    path: Option<String>,
}

fn natural_filename_key(name: &str) -> Vec<(usize, String)> {
    static PARTS: std::sync::LazyLock<Option<regex::Regex>> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"[0-9]+|[^0-9]+").ok());
    let Some(parts) = PARTS.as_ref() else {
        return vec![(0, name.to_lowercase())];
    };
    let name = name.to_lowercase();
    parts
        .find_iter(&name)
        .map(|part| part.as_str())
        .map(|part| {
            if part.as_bytes()[0].is_ascii_digit() {
                let digits = part.trim_start_matches('0');
                (
                    digits.len().max(1),
                    if digits.is_empty() { "0" } else { digits }.to_owned(),
                )
            } else {
                (0, part.to_owned())
            }
        })
        .collect()
}

async fn handle_api_storage_list(
    State(state): State<Transport>,
    Query(query): Query<StorageListQuery>,
    request: Request<Body>,
) -> Response {
    use crate::storage_browser::{StorageEntryKind, StorageRootKind};
    use std::path::Path;
    let (parts, body) = request.into_parts();
    let (engine, _) = match route_api_context(&state, &parts.headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let item = match tokio::time::timeout(Duration::from_secs(5), to_bytes(body, 32 * 1024)).await {
        Ok(Ok(bytes)) => serde_json::from_slice::<StorageListItem>(&bytes).ok(),
        Ok(Err(_)) => return StatusCode::PAYLOAD_TOO_LARGE.into_response(),
        Err(_) => return StatusCode::REQUEST_TIMEOUT.into_response(),
    };
    let Some(item) = item else {
        return api_error(
            StatusCode::BAD_REQUEST,
            "validation",
            "Send a storage name and directory path.",
        );
    };
    let storage = item.storage.as_deref().unwrap_or("local");
    let path = item.path.as_deref().unwrap_or("/");
    let pattern = query
        .keyword
        .as_deref()
        .filter(|keyword| !keyword.is_empty())
        .map(|keyword| {
            if keyword.len() > 500 {
                return Err(AppError::new(
                    "validation",
                    "Enter a shorter filename filter.",
                ));
            }
            let mut regex = String::from("(?i)^");
            for token in keyword.chars() {
                match token {
                    '*' => regex.push_str(".*"),
                    '?' => regex.push('.'),
                    ch => regex.push_str(&regex::escape(&ch.to_string())),
                }
            }
            regex.push('$');
            regex::Regex::new(&regex)
                .map_err(|_| AppError::new("validation", "Enter a valid filename filter."))
        })
        .transpose();
    let result = async {
        let pattern = pattern?;
        let mut page = storage::list(engine, storage, path).await?;
        let remote = matches!(page.root.kind, StorageRootKind::Remote);
        let storage_name = if remote { &page.root.name } else { "local" };
        page.entries.retain(|entry| {
            matches!(entry.kind, StorageEntryKind::Directory | StorageEntryKind::File)
                && pattern.as_ref().is_none_or(|pattern| pattern.is_match(&entry.name))
        });
        if query.sort.as_deref() == Some("name") {
            page.entries.sort_by_cached_key(|entry| natural_filename_key(&entry.name));
        } else {
            page.entries.sort_by(|left, right| right.modified_at.cmp(&left.modified_at));
        }
        Ok::<_, AppError>(page.entries.into_iter().map(|entry| {
            let name = Path::new(&entry.name);
            let path = if remote {
                format!("/{}", entry.path)
            } else {
                Path::new(&page.root.path).join(&entry.path).to_string_lossy().replace('\\', "/")
            };
            let modified = entry.modified_at.as_deref().and_then(|value| chrono::DateTime::parse_from_rfc3339(value).ok())
                .map(|value| value.timestamp_millis() as f64 / 1000.0);
            json!({
                "path": path, "storage": storage_name, "name": entry.name,
                "type": if matches!(entry.kind, StorageEntryKind::Directory) { "dir" } else { "file" },
                "basename": name.file_stem().and_then(|part| part.to_str()),
                "extension": name.extension().and_then(|part| part.to_str()),
                "size": entry.size, "modify_time": modified,
            })
        }).collect::<Vec<_>>())
    }.await;
    match result {
        Ok(items) => Json(items).into_response(),
        Err(error) => api_error(StatusCode::BAD_REQUEST, &error.code, &error.message),
    }
}

#[derive(serde::Deserialize)]
struct MessageQuery {
    source: Option<String>,
    token: Option<String>,
    #[serde(flatten)]
    wechat: Option<crate::notifications::WechatCallback>,
}

async fn handle_api_message(
    State(state): State<Transport>,
    Query(query): Query<MessageQuery>,
    request: Request<Body>,
) -> Response {
    let (parts, body) = request.into_parts();
    let headers = &parts.headers;
    let context = if headers.contains_key("x-telegram-bot-api-secret-token") {
        api_context_with(&state, headers, |expected| {
            let name = "x-telegram-bot-api-secret-token";
            headers.get_all(name).iter().count() == 1
                && headers
                    .get(name)
                    .and_then(|value| value.to_str().ok())
                    .is_some_and(|token| {
                        let secret =
                            hex::encode(Sha256::digest(format!("telegram-webhook:{expected}")));
                        token_equal(token, &secret)
                    })
        })
    } else {
        messages::callback_context(&state, headers, query.token.as_deref())
    };
    let (engine, _) = match context {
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
    let bytes = match tokio::time::timeout(Duration::from_secs(5), to_bytes(body, 64 * 1024)).await
    {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(_)) => {
            return api_error(
                StatusCode::PAYLOAD_TOO_LARGE,
                "remote_input_limit",
                "The incoming message is too large.",
            )
        }
        Err(_) => {
            return api_error(
                StatusCode::REQUEST_TIMEOUT,
                "remote_timeout",
                "The incoming message did not arrive in time.",
            )
        }
    };
    if !headers.contains_key("x-telegram-bot-api-secret-token") {
        if let Some(callback) = query.wechat {
            return match crate::db::run_blocking(move || {
                engine.admit_wechat_callback(query.source.as_deref(), &callback, &bytes)
            })
            .await
            {
                Ok(()) => "success".into_response(),
                Err(error) => messages::admitted(Err(error)),
            };
        }
    }
    if !headers.contains_key("x-telegram-bot-api-secret-token")
        && headers
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| {
                value.split(';').next() == Some("application/x-www-form-urlencoded")
            })
    {
        return messages::synology(&engine, query.source.as_deref(), &bytes);
    }
    let payload = match serde_json::from_slice::<Value>(&bytes).and_then(|value| match value {
        Value::String(encoded) => serde_json::from_str(&encoded),
        value => Ok(value),
    }) {
        Ok(payload) => payload,
        Err(_) => {
            return api_error(
                StatusCode::BAD_REQUEST,
                "telegram_request",
                "Send a Telegram update as JSON.",
            )
        }
    };
    if !headers.contains_key("x-telegram-bot-api-secret-token") && payload.get("from_uid").is_some()
    {
        return messages::voce(&engine, query.source.as_deref(), &payload);
    }
    match engine.admit_telegram_webhook(query.source.as_deref(), &payload) {
        Ok(()) => Json(json!({"success": true, "message": null, "data": null})).into_response(),
        Err(error) => {
            let status = match error.code.as_str() {
                "telegram_request" => StatusCode::BAD_REQUEST,
                "telegram_disabled" | "telegram_changed" => StatusCode::CONFLICT,
                "telegram_capacity" => StatusCode::TOO_MANY_REQUESTS,
                _ => StatusCode::SERVICE_UNAVAILABLE,
            };
            api_error(status, &error.code, &error.message)
        }
    }
}

async fn handle_api_seerr(State(state): State<Transport>, request: Request<Body>) -> Response {
    use crate::models::{MetadataProviderKind, Subscription};
    let (mut parts, body) = request.into_parts();
    // Seerr sends the configured token as the entire Authorization value.
    if parts.headers.get_all(header::AUTHORIZATION).iter().count() == 1 {
        if let Some(token) = parts.headers[header::AUTHORIZATION]
            .to_str()
            .ok()
            .filter(|value| value.len() == 64)
        {
            if let Ok(mut value) = HeaderValue::from_str(&format!("Bearer {token}")) {
                value.set_sensitive(true);
                parts.headers.insert(header::AUTHORIZATION, value);
            }
        }
    }
    let (engine, _) = match route_api_context(&state, &parts.headers) {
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
    let payload =
        match tokio::time::timeout(Duration::from_secs(5), to_bytes(body, 64 * 1024)).await {
            Ok(Ok(bytes)) => serde_json::from_slice::<Value>(&bytes).ok(),
            Ok(Err(_)) => {
                return api_error(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "remote_input_limit",
                    "The Seerr notification is too large.",
                )
            }
            Err(_) => {
                return api_error(
                    StatusCode::REQUEST_TIMEOUT,
                    "remote_timeout",
                    "The Seerr notification did not arrive in time.",
                )
            }
        };
    let Some(payload) = payload.filter(Value::is_object) else {
        return api_error(
            StatusCode::BAD_REQUEST,
            "validation",
            "Send a Seerr JSON notification.",
        );
    };
    let rejected = |message: &str| {
        Json(json!({"success": false, "message": message, "data": null})).into_response()
    };
    if !matches!(
        payload["notification_type"].as_str(),
        Some("MEDIA_APPROVED" | "MEDIA_AUTO_APPROVED")
    ) {
        return rejected("Unsupported notification type.");
    }
    let media = &payload["media"];
    let id = media["tmdbId"]
        .as_u64()
        .and_then(|id| u32::try_from(id).ok())
        .or_else(|| media["tmdbId"].as_str()?.parse().ok());
    let Some(id) = id.filter(|id| *id != 0) else {
        return rejected("A TMDB ID is required.");
    };
    if payload["subject"]
        .as_str()
        .is_none_or(|subject| subject.trim().is_empty())
    {
        return rejected("A request subject is required.");
    }
    let (kind, seasons) = match media["media_type"].as_str() {
        Some("movie") => ("movie", vec![None]),
        Some("tv") => {
            let seasons = payload["extra"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|entry| entry["name"].as_str() == Some("Requested Seasons"))
                .and_then(|entry| entry["value"].as_str())
                .unwrap_or_default()
                .split(',')
                .filter_map(|season| {
                    season
                        .trim()
                        .parse::<u32>()
                        .ok()
                        .filter(|season| *season <= 99)
                })
                .map(Some)
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .collect();
            ("tv", seasons)
        }
        _ => return rejected("A movie or TV request is required."),
    };
    let result: crate::Result<()> = async {
        if seasons.is_empty() {
            return Ok(());
        }
        let (provider, language) =
            engine.metadata_provider_snapshot(Some(MetadataProviderKind::Tmdb))?;
        let media = provider.details(id, kind, &language).await?;
        let subscriptions = seasons
            .into_iter()
            .map(|season| Subscription::from_tmdb_request(media.clone(), season, false))
            .collect::<crate::Result<Vec<_>>>()?;
        let storage_engine = engine.clone();
        let created = crate::db::run_blocking(move || {
            let created = storage_engine
                .db
                .create_subscriptions_if_absent(subscriptions)?;
            storage_engine.import_legacy_acquisitions()?;
            storage_engine.import_download_tasks()?;
            Ok(created)
        })
        .await?;
        if created > 0 {
            engine.emit("subscriptions", "Subscriptions created");
        }
        Ok(())
    }
    .await;
    match result {
        Ok(()) => Json(json!({"success": true, "message": null, "data": null})).into_response(),
        Err(error) => api_error(StatusCode::BAD_GATEWAY, &error.code, &error.message),
    }
}

fn subscription_response(sub: crate::models::Subscription) -> Value {
    let media_id = if sub.media.provider == crate::models::MetadataProviderKind::Imdb {
        sub.media
            .imdb_id
            .clone()
            .unwrap_or_else(|| format!("tt{:07}", sub.media.id))
    } else {
        sub.media.id.to_string()
    };
    json!({
        "id": sub.id, "media_id": media_id, "media_source": media_provider_name(sub.media.provider),
        "name": sub.media.title, "type": if sub.media.kind == "movie" { "电影" } else { "电视剧" },
        "year": sub.media.year, "season": sub.season, "start_episode": sub.start_episode,
        "poster": sub.media.poster, "backdrop": sub.media.backdrop, "description": sub.media.overview,
        "vote": sub.media.rating, "keyword": sub.query, "episode_group": sub.media.episode_group,
        "include": sub.required, "exclude": sub.excluded, "save_path": sub.download_directory,
        "state": if sub.enabled { "R" } else { "S" }, "last_search": sub.last_run,
        "search_interval": sub.interval_minutes.filter(|interval| interval % 60 == 0).map(|interval| interval / 60),
        "search_imdbid": u8::from(sub.search_imdb), "best_version": u8::from(sub.quality.allow_upgrades),
        "best_version_full": u8::from(sub.quality.full_season_upgrades), "filter_groups": sub.quality.rule_groups,
    })
}

async fn handle_api_subscriptions(
    State(state): State<Transport>,
    headers: HeaderMap,
    Query(query): Query<NotificationPage>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    match crate::db::run_blocking(move || {
        let mut subscriptions = engine.subscriptions()?;
        subscriptions.sort_by(|a, b| a.media.title.cmp(&b.media.title).then(a.id.cmp(&b.id)));
        let total = subscriptions.len().to_string();
        let count = query.count.unwrap_or(100).clamp(1, 100);
        let offset = query
            .page
            .unwrap_or(1)
            .saturating_sub(1)
            .saturating_mul(count);
        let page: Vec<_> = subscriptions.into_iter().skip(offset).take(count).collect();
        let ids = page
            .iter()
            .map(|subscription| subscription.id.as_str())
            .collect();
        let mut statuses = subscription_search::latest_status(&engine, &ids)?;
        let page: Vec<_> = page
            .into_iter()
            .map(|subscription| {
                let status = statuses.remove(&subscription.id);
                let mut response = subscription_response(subscription);
                response["execution_status"] = status.unwrap_or(Value::Null);
                response
            })
            .collect();
        Ok((total, page))
    })
    .await
    {
        Ok((total, page)) => ([("X-Total-Count", total)], Json(page)).into_response(),
        Err(error) => api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &error.code,
            &error.message,
        ),
    }
}

async fn handle_api_subscription(
    State(state): State<Transport>,
    headers: HeaderMap,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    match engine
        .db
        .get::<crate::models::Subscription>("subscriptions", &id)
    {
        Ok(subscription) => {
            Json(subscription.map_or_else(|| json!({}), subscription_response)).into_response()
        }
        Err(error) => api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &error.code,
            &error.message,
        ),
    }
}

#[derive(serde::Deserialize)]
struct SubscriptionStateQuery {
    state: String,
}

async fn handle_api_subscription_status(
    State(state): State<Transport>,
    headers: HeaderMap,
    axum::extract::Path(id): axum::extract::Path<String>,
    Query(query): Query<SubscriptionStateQuery>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let enabled = match query.state.as_str() {
        "R" | "P" => true,
        "S" => false,
        _ => {
            return Json(json!({"success": false, "message": "Choose R, S or P.", "data": null}))
                .into_response()
        }
    };
    match engine.db.set_subscription_enabled(&id, enabled) {
        Ok(true) => {
            engine.emit("subscriptions", "Subscription status saved");
            Json(json!({"success": true, "message": null, "data": null})).into_response()
        }
        Ok(false) => {
            Json(json!({"success": false, "message": "Subscription not found.", "data": null}))
                .into_response()
        }
        Err(error) => api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &error.code,
            &error.message,
        ),
    }
}

async fn handle_api_delete_subscription(
    State(state): State<Transport>,
    headers: HeaderMap,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let result = engine
        .db
        .get::<crate::models::Subscription>("subscriptions", &id)
        .and_then(|subscription| {
            subscription
                .map(|value| engine.db.remove_subscription_if_current(&value))
                .transpose()
        });
    match result {
        Ok(Some(())) => {
            engine.emit("subscriptions", "Subscription deleted");
            Json(json!({"success": true, "message": null, "data": {"status": "deleted"}}))
                .into_response()
        }
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(error) if error.code == "subscription_changed" => {
            api_error(StatusCode::CONFLICT, &error.code, &error.message)
        }
        Err(error) => api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &error.code,
            &error.message,
        ),
    }
}

#[derive(serde::Deserialize)]
struct SubscribeInput {
    media_source: Option<String>,
    media_id: Option<String>,
    name: Option<String>,
    year: Option<String>,
    #[serde(rename = "type")]
    kind: Option<String>,
    season: Option<u32>,
    start_episode: Option<u32>,
    search_interval: Option<u32>,
    keyword: Option<String>,
    include: Option<String>,
    exclude: Option<String>,
    best_version: Option<u8>,
    best_version_full: Option<u8>,
    search_imdbid: Option<u8>,
}

async fn handle_api_subscribe(State(state): State<Transport>, request: Request<Body>) -> Response {
    use crate::models::{MetadataProviderKind::Tmdb, Subscription, TextMatchMode};
    let (parts, body) = request.into_parts();
    let (engine, _) = match route_api_context(&state, &parts.headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let input = match tokio::time::timeout(Duration::from_secs(5), to_bytes(body, 32 * 1024)).await
    {
        Ok(Ok(bytes)) => serde_json::from_slice::<SubscribeInput>(&bytes).ok(),
        Ok(Err(_)) => return StatusCode::PAYLOAD_TOO_LARGE.into_response(),
        Err(_) => return StatusCode::REQUEST_TIMEOUT.into_response(),
    };
    let Some(input) = input else {
        return api_error(
            StatusCode::BAD_REQUEST,
            "validation",
            "Send a subscription request.",
        );
    };
    let result = async {
        let kind = match input.kind.as_deref() {
            Some("movie" | "电影") => "movie",
            Some("tv" | "电视剧") => "tv",
            None if input.season.is_some() => "tv",
            None => "movie",
            _ => {
                return Err(AppError::new(
                    "validation",
                    "Choose a movie or TV subscription.",
                ))
            }
        };
        let (provider, language) = engine.metadata_provider_snapshot(Some(Tmdb))?;
        let media = match (input.media_source.as_deref(), input.media_id.as_deref()) {
            (Some(source), Some(id)) if parse_media_provider(source) == Some(Tmdb) => {
                let id = parse_media_id(Tmdb, id)
                    .ok_or_else(|| AppError::new("validation", "Provide a valid TMDB ID."))?;
                provider.details(id, kind, &language).await?
            }
            (None, None) => {
                let title = input
                    .name
                    .as_deref()
                    .map(str::trim)
                    .filter(|title| {
                        !title.is_empty()
                            && title.len() <= 500
                            && !title.chars().any(char::is_control)
                    })
                    .ok_or_else(|| AppError::new("validation", "Enter a valid title."))?;
                let mut matches = provider
                    .discover(title, kind, &language)
                    .await?
                    .into_iter()
                    .filter(|media| {
                        media.kind == kind
                            && crate::recognize::matches_media_title(media, title)
                            && input.year.as_deref().is_none_or(|year| year == media.year)
                    });
                let Some(media) = matches.next() else {
                    return Err(AppError::new("not_found", "The title could not be found."));
                };
                if matches.any(|other| other.id != media.id) {
                    return Err(AppError::new(
                        "validation",
                        "Choose the TMDB ID for this title.",
                    ));
                }
                media
            }
            _ => {
                return Err(AppError::new(
                    "validation",
                    "Provide a TMDB source and ID together.",
                ))
            }
        };
        let season = (kind == "tv").then_some(input.season.unwrap_or(1));
        let mut subscription =
            Subscription::from_tmdb_request(media, season, input.best_version == Some(1))?;
        if let Some(keyword) = input.keyword.filter(|keyword| !keyword.trim().is_empty()) {
            subscription.query = keyword;
        }
        subscription.text_match_mode = TextMatchMode::Regex;
        subscription.required = input.include.unwrap_or_default();
        subscription.excluded = input.exclude.unwrap_or_default();
        subscription.start_episode = input.start_episode.unwrap_or(1).max(1);
        subscription.interval_minutes = input.search_interval.map(|hours| hours.saturating_mul(60));
        subscription.quality.full_season_upgrades = input.best_version_full == Some(1);
        subscription.search_imdb = input.search_imdbid == Some(1);
        let id = subscription.id.clone();
        match engine.db.create_subscription_if_absent(subscription) {
            Ok(()) => engine.emit("subscriptions", "Subscription created"),
            Err(error) if error.code == "subscription_exists" => {}
            Err(error) => return Err(error),
        }
        Ok(id)
    }
    .await;
    match result {
        Ok(id) => Json(json!({"success": true, "message": "", "data": {"id": id}})).into_response(),
        Err(error) => {
            Json(json!({"success": false, "message": error.message, "data": null})).into_response()
        }
    }
}

fn route_downloaders(
    engine: &Engine,
) -> crate::Result<Vec<(String, String, crate::models::DownloaderKind)>> {
    use crate::downloads::connections::LEGACY;
    let settings = engine.settings()?;
    let mut clients = Vec::new();
    if !settings.downloader_url().trim().is_empty() {
        clients.push((
            LEGACY.into(),
            downloader_type_name(settings.downloader_kind).into(),
            settings.downloader_kind,
        ));
    }
    clients.extend(
        engine
            .downloader_connections()?
            .instances
            .into_iter()
            .filter(|item| item.config.enabled)
            .map(|item| (item.config.id, item.config.name, item.config.kind)),
    );
    Ok(clients)
}

use crate::downloads::connections::downloader_type_name;

fn downloader_id(engine: &Engine, name: Option<&str>) -> crate::Result<Option<String>> {
    let Some(name) = name.filter(|name| !name.is_empty()) else {
        return Ok(None);
    };
    let clients = route_downloaders(engine)?;
    let mut matches = clients.into_iter().filter(|(_, client, _)| client == name);
    matches
        .next()
        .filter(|_| matches.next().is_none())
        .map(|(id, _, _)| Some(id))
        .ok_or_else(|| {
            AppError::new(
                "downloader_missing",
                "Select a configured downloader by its unique name.",
            )
        })
}

async fn handle_api_submit_download(
    State(state): State<Transport>,
    request: Request<Body>,
) -> Response {
    use crate::models::MetadataProviderKind::Tmdb;
    let (parts, body) = request.into_parts();
    let (engine, _) = match route_api_context(&state, &parts.headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let input = match tokio::time::timeout(Duration::from_secs(5), to_bytes(body, 64 * 1024)).await
    {
        Ok(Ok(bytes)) => serde_json::from_slice::<Value>(&bytes).ok(),
        Ok(Err(_)) => return StatusCode::PAYLOAD_TOO_LARGE.into_response(),
        Err(_) => return StatusCode::REQUEST_TIMEOUT.into_response(),
    };
    let Some(input) = input.filter(Value::is_object) else {
        return api_error(
            StatusCode::BAD_REQUEST,
            "validation",
            "Send a torrent download request.",
        );
    };
    let torrent = &input["torrent_in"];
    let Some(link) = torrent["enclosure"].as_str() else {
        return api_error(
            StatusCode::BAD_REQUEST,
            "validation",
            "Provide a torrent link.",
        );
    };
    let result = async {
        if parts.uri.path().ends_with("/artist-collection") {
            let artist = input["artist_id"]
                .as_str()
                .filter(|id| !id.trim().is_empty())
                .ok_or_else(|| AppError::new("validation", "Choose a MusicBrainz artist."))?;
            if input["media_source"] != "musicbrainz" {
                return Err(AppError::new(
                    "metadata_unsupported",
                    "Choose a MusicBrainz artist.",
                ));
            }
            let release_id = match link.strip_prefix(RELEASE_REFERENCE) {
                Some(id) => id.to_owned(),
                None => {
                    engine
                        .prepare_download_link(link, torrent["title"].as_str().unwrap_or_default())?
                        .guid
                }
            };
            let selected = downloader_id(&engine, input["downloader"].as_str())?;
            let directory =
                engine.resolve_download_path(selected.as_deref(), input["save_path"].as_str())?;
            let destination = engine.download_destination(
                &release_id,
                selected.as_deref(),
                directory.as_deref(),
            )?;
            let job = engine
                .submit_artist_collection(
                    artist,
                    &release_id,
                    directory.as_deref(),
                    selected.as_deref(),
                    &destination.fingerprint,
                )
                .await?;
            return download_added(&engine, job);
        }
        let media = &input["media_in"];
        if !input["music_type"].is_null()
            || matches!(torrent["category"].as_str(), Some("music" | "音乐"))
        {
            return Err(AppError::new(
                "metadata_unsupported",
                "Choose a movie or TV title.",
            ));
        }
        let source = media["media_source"]
            .as_str()
            .or_else(|| input["media_source"].as_str());
        let media_id = media["media_id"]
            .as_str()
            .or_else(|| input["media_id"].as_str());
        if source.is_some() != media_id.is_some() {
            return Err(AppError::new(
                "validation",
                "Provide the media source and ID together.",
            ));
        }
        let release = if let Some(id) = link.strip_prefix(RELEASE_REFERENCE) {
            crate::service::lock(&engine.releases)?
                .get(id)
                .map(|cached| cached.release.clone())
                .ok_or_else(|| {
                    AppError::new(
                        "expired_search",
                        "Search for this torrent again before downloading.",
                    )
                })?
        } else {
            engine.prepare_download_link(link, torrent["title"].as_str().unwrap_or_default())?
        };
        let mut recognition = engine.recognition_words(&[])?.recognize(&release.title)?;
        let kind = match media["type"]
            .as_str()
            .or_else(|| torrent["category"].as_str())
        {
            Some("电影" | "movie") => "movie",
            Some("电视剧" | "tv") => {
                recognition.season = Some(recognition.season.unwrap_or(1));
                "tv"
            }
            _ if recognition.season.is_some() || !recognition.episodes.is_empty() => "tv",
            _ => "movie",
        };
        let media = if let Some((source, id)) = source.zip(media_id) {
            let provider = parse_media_provider(source)
                .filter(|provider| *provider == Tmdb)
                .ok_or_else(|| {
                    AppError::new(
                        "metadata_unsupported",
                        "Choose a TMDB movie or TV identity.",
                    )
                })?;
            let id = parse_media_id(provider, id)
                .ok_or_else(|| AppError::new("validation", "Provide a valid TMDB ID."))?;
            let (provider, language) = engine.metadata_provider_snapshot(Some(provider))?;
            Some(provider.details(id, kind, &language).await?)
        } else {
            let flag = std::sync::atomic::AtomicBool::new(false);
            engine
                .match_workflow_release_media(&recognition, &flag)
                .await?
        };
        if media.is_none() && input["allow_unrecognized"].as_bool() != Some(true) {
            return Ok(json!({
                "success": false, "message": "The torrent title needs a media match.",
                "data": {"requires_confirmation": true},
            }));
        }
        let selected = downloader_id(&engine, input["downloader"].as_str())?;
        let directory =
            engine.resolve_download_path(selected.as_deref(), input["save_path"].as_str())?;
        let job = engine
            .submit_on(&release.guid, media, directory, None, selected.as_deref())
            .await?;
        download_added(&engine, job)
    }
    .await;
    match result {
        Ok(payload) => Json(payload).into_response(),
        Err(error) => {
            Json(json!({"success": false, "message": error.message, "data": null})).into_response()
        }
    }
}

fn download_added(engine: &Engine, job: crate::models::Job) -> crate::Result<Value> {
    let task = engine
        .db
        .get::<crate::models::DownloadTask>("download_tasks", &job.id)?;
    let download_id = task
        .and_then(|task| task.torrent_hash.or(task.info_hash))
        .unwrap_or(job.id);
    Ok(
        json!({"success": true, "message": null, "data": {"download_id": download_id, "requires_confirmation": false}}),
    )
}

async fn handle_api_save_subtitle(
    State(state): State<Transport>,
    request: Request<Body>,
) -> Response {
    use crate::models::MetadataProviderKind::Tmdb;
    use base64::Engine as _;
    use std::path::{Path, PathBuf};
    let (parts, body) = request.into_parts();
    let (engine, _) = match route_api_context(&state, &parts.headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let input = match tokio::time::timeout(Duration::from_secs(5), to_bytes(body, 32 * 1024)).await
    {
        Ok(Ok(bytes)) => serde_json::from_slice::<Value>(&bytes).ok(),
        Ok(Err(_)) => return StatusCode::PAYLOAD_TOO_LARGE.into_response(),
        Err(_) => return StatusCode::REQUEST_TIMEOUT.into_response(),
    };
    let Some(input) = input.filter(Value::is_object) else {
        return api_error(
            StatusCode::BAD_REQUEST,
            "validation",
            "Send a subtitle download request.",
        );
    };
    let result = async {
        let subtitle = &input["subtitle_in"];
        let site_id = subtitle["site"]
            .as_str()
            .ok_or_else(|| AppError::new("validation", "Select a subtitle from an M-Team site."))?;
        let site = engine
            .db
            .get::<crate::models::Site>("sites", site_id)?
            .ok_or_else(|| AppError::new("validation", "Select a configured subtitle site."))?;
        let id = subtitle["subtitle_id"]
            .as_u64()
            .or_else(|| subtitle["subtitle_id"].as_str()?.parse().ok())
            .filter(|id| *id > 0)
            .ok_or_else(|| {
                AppError::new("validation", "Select a subtitle from the search results.")
            })?;
        let directory =
            if let Some(path) = input["save_path"].as_str().filter(|path| !path.is_empty()) {
                PathBuf::from(path)
            } else {
                let media_id = input["media_id"]
                    .as_str()
                    .and_then(|id| parse_media_id(Tmdb, id))
                    .filter(|_| {
                        input["media_source"]
                            .as_str()
                            .and_then(parse_media_provider)
                            == Some(Tmdb)
                    })
                    .ok_or_else(|| {
                        AppError::new(
                            "validation",
                            "Choose a TMDB identity or a local destination folder.",
                        )
                    })?;
                let library = engine.db.list::<crate::models::LibraryItem>("library")?;
                let mut folders = library
                    .iter()
                    .filter(|item| {
                        item.media.id == media_id
                            && item.media.provider == Tmdb
                            && item.availability == crate::models::LibraryAvailability::Present
                    })
                    .filter_map(|item| Path::new(&item.path).parent().map(Path::to_owned))
                    .collect::<std::collections::BTreeSet<_>>();
                if folders.len() != 1 {
                    return Err(AppError::new(
                        "validation",
                        "Choose a local destination folder for this subtitle.",
                    ));
                }
                folders.pop_first().ok_or_else(|| {
                    AppError::new(
                        "validation",
                        "Choose a local destination folder for this subtitle.",
                    )
                })?
            };
        let name = subtitle["file_name"]
            .as_str()
            .or_else(|| subtitle["title"].as_str())
            .unwrap_or_default();
        let download = engine
            .download_site_subtitle(site.config.id, site.revision, id, name)
            .await?;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(download.content_base64)
            .map_err(|_| AppError::new("subtitle_response", "The subtitle could not be read."))?;
        let path = tokio::task::spawn_blocking(move || {
            engine.save_local_subtitle(&directory, &download.file_name, &bytes)
        })
        .await
        .map_err(|_| AppError::new("internal", "The subtitle could not be saved."))??;
        Ok::<_, AppError>(path)
    }
    .await;
    match result {
        Ok(path) => Json(json!({"success": true, "message": null, "data": {"files": [path]}}))
            .into_response(),
        Err(error) => {
            Json(json!({"success": false, "message": error.message, "data": null})).into_response()
        }
    }
}

async fn handle_api_downloaders(State(state): State<Transport>, headers: HeaderMap) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let clients = match route_downloaders(&engine) {
        Ok(clients) => clients,
        Err(error) => {
            return api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                &error.code,
                &error.message,
            )
        }
    };
    let response: Vec<_> = clients
        .into_iter()
        .map(|(_, name, kind)| json!({"name": name, "type": downloader_type_name(kind)}))
        .collect();
    Json(response).into_response()
}

#[derive(serde::Deserialize)]
struct CurrentDownloadsQuery {
    name: Option<String>,
}

async fn handle_api_download_start(
    State(state): State<Transport>,
    method: Method,
    headers: HeaderMap,
    axum::extract::Path(hash): axum::extract::Path<String>,
    Query(query): Query<CurrentDownloadsQuery>,
) -> Response {
    if method != Method::GET {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    handle_api_download_control(&state, &headers, &hash, query.name.as_deref(), "resume").await
}

async fn handle_api_download_stop(
    State(state): State<Transport>,
    method: Method,
    headers: HeaderMap,
    axum::extract::Path(hash): axum::extract::Path<String>,
    Query(query): Query<CurrentDownloadsQuery>,
) -> Response {
    if method != Method::GET {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    handle_api_download_control(&state, &headers, &hash, query.name.as_deref(), "pause").await
}

async fn handle_api_download_control(
    state: &Transport,
    headers: &HeaderMap,
    hash: &str,
    name: Option<&str>,
    action: &str,
) -> Response {
    let (engine, _) = match route_api_context(state, headers) {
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
    let result = async {
        let selected = downloader_id(&engine, name)?;
        engine
            .control_download_on(hash, action, selected.as_deref())
            .await
    }
    .await;
    let message = result.as_ref().err().map(|error| &error.message);
    Json(json!({"success": result.is_ok(), "message": message, "data": null})).into_response()
}

async fn handle_api_current_downloads(
    State(state): State<Transport>,
    headers: HeaderMap,
    Query(query): Query<CurrentDownloadsQuery>,
) -> Response {
    use crate::{downloads::connections::LEGACY, models::DownloaderKind::*};
    use futures_util::{stream, StreamExt};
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
    let result = async {
        let clients = route_downloaders(&engine)?;
        let history = engine.download_history()?;
        let mut tracked = std::collections::HashMap::new();
        for task in &history.tasks {
            if let Some(hash) = task.torrent_hash.as_deref().or(task.info_hash.as_deref()) {
                let key = (task.downloader_id.as_deref().unwrap_or(LEGACY), hash);
                let latest = tracked.entry(key).or_insert(task);
                if task.created_at > latest.created_at {
                    *latest = task;
                }
            }
        }
        let clients = clients.into_iter().filter(|(_, name, _)| {
            query
                .name
                .as_deref()
                .filter(|name| !name.is_empty())
                .is_none_or(|filter| filter == name)
        });
        let snapshots = stream::iter(clients)
            .map(|(id, name, kind)| {
                let engine = &engine;
                async move {
                    let downloads = engine.downloads_on(Some(&id)).await;
                    (id, name, kind, downloads)
                }
            })
            .buffered(4);
        let mut snapshots = std::pin::pin!(snapshots);
        let mut response = Vec::new();
        let mut failure = None;
        let mut connections = 0;
        while let Some((id, name, kind, downloads)) = snapshots.next().await {
            let downloads = match downloads {
                Ok(downloads) => downloads,
                Err(error) => {
                    failure = Some(error);
                    continue;
                }
            };
            connections += 1;
            for download in downloads {
                let active = match kind {
                    Qbittorrent => matches!(
                        download.state.as_str(),
                        "downloading"
                            | "stalledDL"
                            | "metaDL"
                            | "forcedDL"
                            | "queuedDL"
                            | "checkingDL"
                            | "allocating"
                    ),
                    Transmission => matches!(
                        download.state.as_str(),
                        "downloading" | "queuedDL" | "metaDL"
                    ),
                    Rtorrent => download.progress < 1.0,
                };
                if !active {
                    continue;
                }
                let task = tracked.get(&(id.as_str(), download.hash.as_str()));
                let media = task.and_then(|task| task.media.as_ref());
                response.push(json!({
                    "downloader": name, "hash": download.hash, "name": download.name,
                    "title": media.map(|media| &media.title).unwrap_or(&download.name),
                    "year": media.map(|media| &media.year),
                    "size": download.size, "progress": download.progress * 100.0,
                    "path": download.content_path, "content_path": download.content_path,
                    "category": download.category, "tags": download.tags.join(", "),
                    "state": "downloading",
                    "dlspeed": format!("{:.2} KiB/s", download.speed / 1024.0),
                    "media": media.map(|media| json!({
                        "media_source": "themoviedb", "media_id": media.id.to_string(),
                        "type": if media.kind == "movie" { "电影" } else { "电视剧" },
                        "title": media.title, "poster": media.poster,
                        "image": media.poster, "backdrop": media.backdrop,
                    })),
                }));
            }
        }
        if connections == 0 {
            if let Some(error) = failure {
                return Err(error);
            }
        }
        Ok(response)
    }
    .await;
    match result {
        Ok(downloads) => Json(downloads).into_response(),
        Err(error) => api_error(StatusCode::BAD_GATEWAY, &error.code, &error.message),
    }
}

async fn handle_api_download_paths(State(state): State<Transport>, headers: HeaderMap) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    match download_paths(&engine) {
        Ok(paths) => Json(paths).into_response(),
        Err(error) => api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &error.code,
            &error.message,
        ),
    }
}

fn download_paths(engine: &Engine) -> crate::Result<Vec<Value>> {
    use crate::downloads::connections::LEGACY;
    let connections = engine.downloader_connections()?;
    let settings = engine.settings()?;
    let categories = engine.classification_library()?.state.policy.categories;
    let mut directories = Vec::new();
    let mut defaults = std::collections::BTreeSet::new();
    let sources = std::iter::once((LEGACY, settings.download_directory)).chain(
        connections
            .instances
            .iter()
            .filter(|instance| instance.config.enabled)
            .map(|instance| {
                (
                    instance.config.id.as_str(),
                    instance.config.download_directory.clone(),
                )
            }),
    );
    for (id, default) in sources {
        if let Some(default) = default {
            defaults.insert(default);
        }
        directories.extend(
            engine
                .source_directories(Some(id))?
                .directories
                .into_iter()
                .filter(|directory| directory.enabled),
        );
    }
    directories.sort_by(|left, right| {
        left.priority
            .cmp(&right.priority)
            .then_with(|| left.name.cmp(&right.name))
    });
    let mut response = Vec::new();
    for directory in directories {
        defaults.remove(&directory.path);
        let category = categories
            .iter()
            .find(|category| Some(&category.id) == directory.category_id.as_ref());
        let media_type = match directory.media_kind.as_deref() {
            Some("movie") => Some("电影"),
            Some("tv") => Some("电视剧"),
            Some("music") => Some("音乐"),
            _ => None,
        };
        let item = json!({
            "name": directory.name, "storage": "local",
            "download_path": directory.path, "save_path": directory.path,
            "priority": directory.priority, "media_type": media_type,
            "media_category": category.map(|category| &category.name),
            "media_category_id": directory.category_id,
            "download_type_folder": directory.type_folder,
            "download_category_folder": directory.category_folder,
        });
        if !response.contains(&item) {
            response.push(item);
        }
    }
    response.extend(defaults.into_iter().map(|path| {
        json!({
            "name": null, "storage": "local", "download_path": path, "save_path": path,
            "priority": 0, "media_type": null, "media_category": null, "media_category_id": null,
        })
    }));
    Ok(response)
}

#[derive(serde::Deserialize)]
struct NotificationPage {
    page: Option<usize>,
    count: Option<usize>,
}

#[derive(serde::Deserialize)]
struct TransferHistoryQuery {
    title: Option<String>,
    status: Option<bool>,
    page: Option<u32>,
    count: Option<usize>,
}

async fn handle_download_history(
    State(state): State<Transport>,
    headers: HeaderMap,
    Query(query): Query<NotificationPage>,
) -> Response {
    use crate::models::{DownloadTaskState, MetadataProviderKind};
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let mut history = match engine.visible_download_history() {
        Ok(history) => history.tasks,
        Err(error) => {
            return api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                &error.code,
                &error.message,
            )
        }
    };
    history.retain(|task| {
        task.accepted_at.is_some()
            || (task.torrent_hash.is_some() && task.state != DownloadTaskState::Failed)
    });
    history.sort_by(|left, right| {
        right
            .accepted_at
            .as_ref()
            .unwrap_or(&right.created_at)
            .cmp(left.accepted_at.as_ref().unwrap_or(&left.created_at))
            .then_with(|| left.id.cmp(&right.id))
    });
    let total = history.len();
    let page = query.page.unwrap_or(1).max(1);
    let count = query.count.unwrap_or(30).clamp(1, 100);
    let items: Vec<_> = history.into_iter()
        .skip((page - 1).saturating_mul(count))
        .take(count)
        .map(|task| {
            let media = task.media.as_ref();
            let provider = media.map(|item| media_provider_name(item.provider));
            let selection = task.classification.as_ref().and_then(|item| item.effective.as_ref());
            json!({
                "id": task.id,
                "path": task.content_path,
                "type": media.and_then(|item| history_kind_name(&item.kind)),
                "title": media.map(|item| &item.title).unwrap_or(&task.release_title),
                "year": media.map(|item| &item.year),
                "media_source": provider,
                "media_id": media.map(|item| {
                    if item.provider == MetadataProviderKind::Imdb {
                        item.imdb_id.clone().unwrap_or_else(|| format!("tt{:07}", item.id))
                    } else {
                        item.id.to_string()
                    }
                }),
                "poster": media.and_then(|item| item.poster.as_deref()),
                "image": media.and_then(|item| item.backdrop.as_deref()),
                "episode_group": media.and_then(|item| item.episode_group.as_deref()),
                "download_hash": task.torrent_hash.or(task.info_hash),
                "torrent_name": task.release_title,
                "date": format_history_date(task.accepted_at.as_deref().unwrap_or(&task.created_at)),
                "media_category_id": selection.map(|item| &item.category_id),
            })
        }).collect();
    ([("x-total-count", total.to_string())], Json(items)).into_response()
}

async fn handle_transfer_history(
    State(state): State<Transport>,
    headers: HeaderMap,
    Query(query): Query<TransferHistoryQuery>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    if query.status == Some(false) {
        return Json(json!({"success": true, "message": null, "data": {"list": [], "total": 0}}))
            .into_response();
    }
    let page = query.page.unwrap_or(1).max(1);
    let count = query.count.unwrap_or(30).clamp(1, 100);
    match engine.organization_history_page(query.title.as_deref(), None, page, count, false) {
        Ok(history) => {
            let items: Vec<_> = history
                .items
                .into_iter()
                .map(|item| {
                    json!({
                        "id": item.id,
                        "title": item.title,
                        "type": history_kind_name(&item.kind),
                        "src": item.source,
                        "dest": item.destination,
                        "src_storage": item.source.as_ref().map(|_| "local"),
                        "dest_storage": "local",
                        "status": true,
                        "retry_exhausted": false,
                        "auto_paused": false,
                        "date": format_history_date(&item.organized_at),
                    })
                })
                .collect();
            Json(json!({"success": true, "message": null, "data": {
                "list": items, "total": history.total,
            }}))
            .into_response()
        }
        Err(error) => api_error(StatusCode::BAD_REQUEST, &error.code, &error.message),
    }
}

fn history_kind_name(kind: &str) -> Option<&'static str> {
    match kind {
        "movie" => Some("电影"),
        "tv" => Some("电视剧"),
        "music" => Some("音乐"),
        _ => None,
    }
}

fn media_provider_name(provider: crate::models::MetadataProviderKind) -> &'static str {
    use crate::models::MetadataProviderKind::*;
    match provider {
        Tmdb => "themoviedb",
        Imdb => "imdb",
        Tvdb => "tvdb",
        Douban => "douban",
        Bangumi => "bangumi",
        AniList => "anilist",
    }
}

fn format_history_date(value: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(value).map_or_else(
        |_| value.to_owned(),
        |date| {
            date.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M:%S")
                .to_string()
        },
    )
}

async fn handle_web_history(
    State(state): State<Transport>,
    headers: HeaderMap,
    Query(query): Query<NotificationPage>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let page = query.page.unwrap_or(1).max(1);
    let count = query.count.unwrap_or(20).clamp(1, 100);
    match engine.web_agent_history() {
        Ok(history) => Json(
            history
                .into_iter()
                .rev()
                .filter(|(item, images)| {
                    matches!(item.role.as_str(), "user" | "assistant")
                        && (!item.text.is_empty() || !images.is_empty())
                })
                .skip((page - 1).saturating_mul(count))
                .take(count)
                .map(|(item, images)| {
                    json!({
                        "channel": "web", "text": item.text, "reg_time": item.created_at,
                        "action": if item.role == "user" { 0 } else { 1 },
                        "image": images.first(),
                        "note": (!images.is_empty()).then(|| json!({"images": images})),
                    })
                })
                .collect::<Vec<_>>(),
        )
        .into_response(),
        Err(error) => api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &error.code,
            &error.message,
        ),
    }
}

#[derive(serde::Deserialize)]
struct WebMessageQuery {
    text: Option<String>,
}

async fn handle_web_message(
    State(state): State<Transport>,
    Query(query): Query<WebMessageQuery>,
    request: Request<Body>,
) -> Response {
    let (parts, body) = request.into_parts();
    let (engine, _) = match route_api_context(&state, &parts.headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let bytes = match tokio::time::timeout(
        Duration::from_secs(5),
        to_bytes(body, crate::agent::MAX_WEB_MESSAGE_BYTES),
    )
    .await
    {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(_)) => return StatusCode::PAYLOAD_TOO_LARGE.into_response(),
        Err(_) => return StatusCode::REQUEST_TIMEOUT.into_response(),
    };
    let payload = if bytes.is_empty() {
        Value::Null
    } else {
        match serde_json::from_slice::<Value>(&bytes) {
            Ok(value) if value.is_object() => value,
            _ => {
                return api_error(
                    StatusCode::BAD_REQUEST,
                    "validation",
                    "Send a JSON message.",
                )
            }
        }
    };
    let image_values = match &payload["images"] {
        Value::Null => Some(Vec::new()),
        Value::String(image) => Some(vec![image.as_str()]),
        Value::Array(images) if images.len() <= 4 => images.iter().map(Value::as_str).collect(),
        _ => None,
    };
    let Some(mut images) = image_values else {
        return api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "agent_attachments",
            "Send JPEG or PNG image data URLs.",
        );
    };
    match &payload["image"] {
        Value::Null => {}
        Value::String(image) if !image.is_empty() => images.push(image),
        _ => {
            return api_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "agent_attachments",
                "Send a JPEG or PNG image data URL.",
            )
        }
    }
    let text = payload["text"]
        .as_str()
        .or(query.text.as_deref())
        .unwrap_or_default();
    match engine.send_web_agent_message(text, &images) {
        Ok(()) => Json(json!({"success": true, "message": null, "data": null})).into_response(),
        Err(error) => {
            let status = match error.code.as_str() {
                "agent_busy" | "agent_changed" => StatusCode::CONFLICT,
                _ => StatusCode::BAD_REQUEST,
            };
            api_error(status, &error.code, &error.message)
        }
    }
}

#[derive(serde::Deserialize)]
struct ServerPlaybackQuery {
    server: Option<String>,
    count: Option<u32>,
    username: Option<String>,
}

#[derive(serde::Deserialize)]
struct MediaExistsQuery {
    title: Option<String>,
    year: Option<String>,
    mtype: Option<String>,
    season: Option<u32>,
    media_source: Option<String>,
    media_id: Option<String>,
}

async fn handle_api_media_exists(
    State(state): State<Transport>,
    headers: HeaderMap,
    Query(query): Query<MediaExistsQuery>,
) -> Response {
    use crate::models::MetadataProviderKind::Tmdb;
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    if query.media_id.is_some() != query.media_source.is_some() {
        return api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "validation",
            "Provide the media source and ID together.",
        );
    }
    if query
        .title
        .as_deref()
        .is_some_and(|title| title.len() > 500 || title.chars().any(char::is_control))
    {
        return api_error(
            StatusCode::BAD_REQUEST,
            "validation",
            "Enter a valid media title.",
        );
    }
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let title = query
        .title
        .as_deref()
        .filter(|title| !title.trim().is_empty())
        .map(crate::recognize::recognize);
    let normalized_title = title
        .as_ref()
        .map(|title| crate::recognize::normalized_title(&title.title));
    let season = query
        .season
        .or_else(|| title.as_ref().and_then(|title| title.season));
    let id = query
        .media_source
        .as_deref()
        .and_then(parse_media_provider)
        .filter(|provider| *provider == Tmdb)
        .zip(query.media_id.as_deref())
        .and_then(|(provider, id)| parse_media_id(provider, id));
    let music_id = query
        .media_source
        .as_deref()
        .filter(|source| source.eq_ignore_ascii_case("musicbrainz"))
        .zip(query.media_id.as_deref())
        .and_then(|(_, id)| crate::music::id(id).ok());
    let result = engine.find_server_inventory_item(|item| {
        let kind = match item.kind.as_str() {
            "episode" | "tv" => "tv",
            "movie" => "movie",
            "album" | "track" => "music",
            _ => return false,
        };
        if !query.mtype.as_deref().is_none_or(|expected| {
            expected.eq_ignore_ascii_case(kind)
                || matches!(
                    (expected, kind),
                    ("电影", "movie") | ("电视剧", "tv") | ("音乐", "music")
                )
        }) || season.is_some_and(|season| item.season != Some(season))
        {
            return false;
        }
        if query.media_id.is_some() {
            if kind == "music" {
                return music_id
                    .as_deref()
                    .is_some_and(|id| media_server::music_inventory_match(item, id, None));
            }
            return id.is_some() && item.tmdb_id == id;
        }
        if kind == "music" && query.mtype.is_none() {
            return false;
        }
        let title = if item.kind == "episode" {
            &item.series_title
        } else {
            &item.title
        };
        query.year.as_deref().is_none_or(|year| year == item.year)
            && normalized_title
                .as_ref()
                .is_some_and(|expected| crate::recognize::normalized_title(title) == *expected)
    });
    match result {
        Ok(item) => {
            let item = item.map_or_else(|| json!({}), |(_, item)| json!({"id": item.id}));
            Json(json!({"success": true, "message": null, "data": {"item": item}})).into_response()
        }
        Err(error) => api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &error.code,
            &error.message,
        ),
    }
}

async fn handle_api_server_play(
    State(state): State<Transport>,
    headers: HeaderMap,
    axum::extract::Path(item_id): axum::extract::Path<String>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let result = async {
        let Some((server_id, _)) = engine.find_server_inventory_item(|item| item.id == item_id)?
        else {
            return Err(AppError::new(
                "not_found",
                "This item is absent from the synchronized libraries.",
            ));
        };
        engine
            .server_media_playback_link(crate::models::ServerMediaPlaybackRequest {
                server_id: Some(server_id),
                item_id,
            })
            .await
    }
    .await;
    match result {
        Ok(link) => Json(json!({"success": true, "message": null, "data": {
            "url": link.url, "item_id": link.item_id, "server_id": link.server_id, "server_type": link.server_kind,
        }})).into_response(),
        Err(error) => Json(json!({"success": false, "message": error.message, "data": null})).into_response(),
    }
}

async fn handle_api_media_server(
    State(state): State<Transport>,
    headers: HeaderMap,
    axum::extract::Path(action): axum::extract::Path<String>,
    Query(query): Query<ServerPlaybackQuery>,
) -> Response {
    use crate::{media_server::connections::LEGACY, models::ServerPlaybackRequest};
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let result = async {
        let settings = engine.settings()?;
        let mut servers = Vec::new();
        if !settings.media_server_url.is_empty() {
            servers.push((
                LEGACY.into(),
                settings.media_server_kind.clone(),
                settings.media_server_kind,
            ));
        }
        servers.extend(
            engine
                .media_server_connections()?
                .into_iter()
                .filter(|server| server.config.enabled)
                .map(|server| (server.config.id, server.config.name, server.config.kind)),
        );
        if action == "clients" {
            return Ok(servers
                .into_iter()
                .map(|(_, name, kind)| json!({"name": name, "type": kind}))
                .collect::<Vec<_>>());
        }
        let Some(server) = query.server.as_deref().filter(|server| !server.is_empty()) else {
            return Err(AppError::new("validation", "Choose a media server."));
        };
        let mut matching = servers
            .into_iter()
            .filter(|(id, name, _)| server == id || server == name);
        let Some((id, name, kind)) = matching.next().filter(|_| matching.next().is_none()) else {
            return Err(AppError::new(
                "validation",
                "Choose a configured media server by its unique name or ID.",
            ));
        };
        if action == "library" {
            let libraries = engine.media_server_libraries(&id).await?;
            return Ok(libraries
                .into_iter()
                .map(|library| {
                    json!({
                        "server": name, "id": library.id, "item_id": library.id,
                        "server_id": id, "name": library.name, "path": library.locations,
                        "type": library.kind, "server_type": kind,
                    })
                })
                .collect());
        }
        let latest = action == "latest";
        let request = ServerPlaybackRequest {
            server_id: Some(id.clone()),
            limit: query.count.unwrap_or(if latest { 20 } else { 12 }),
        };
        let items = if let Some(username) = query
            .username
            .as_deref()
            .filter(|name| !name.trim().is_empty())
        {
            engine
                .server_playback_for_user(request, username, latest)
                .await?
        } else if latest {
            engine.server_recently_added(request).await?
        } else {
            engine.server_continue_watching(request).await?
        };
        Ok(items
            .into_iter()
            .map(|item| {
                json!({
                    "id": item.id, "item_id": item.id, "server_id": id, "title": item.title,
                    "subtitle": item.series_title, "link": item.url, "percent": item.percent,
                    "season": item.season, "episode": item.episode,
                    "server_type": kind,
                })
            })
            .collect())
    };
    if !matches!(
        action.as_str(),
        "clients" | "library" | "latest" | "playing"
    ) {
        return StatusCode::NOT_FOUND.into_response();
    }
    match result.await {
        Ok(items) => Json(items).into_response(),
        Err(error) if error.code == "validation" || error.code == "server_validation" => {
            api_error(StatusCode::BAD_REQUEST, &error.code, &error.message)
        }
        Err(error) => api_error(StatusCode::BAD_GATEWAY, &error.code, &error.message),
    }
}

#[derive(serde::Deserialize)]
struct ClearNotificationsQuery {
    #[serde(default)]
    scope: crate::notifications::InboxScope,
}

async fn handle_api_clear_notifications(
    State(state): State<Transport>,
    headers: HeaderMap,
    Query(query): Query<ClearNotificationsQuery>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    match engine.clear_notification_scope(query.scope) {
        Ok([all, system, media]) => Json(json!({
            "success": true, "message": null,
            "data": {"clear_before": {"all": all, "system": system, "media": media}},
        }))
        .into_response(),
        Err(error) => api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &error.code,
            &error.message,
        ),
    }
}

async fn handle_api_notifications(
    State(state): State<Transport>,
    headers: HeaderMap,
    Query(query): Query<NotificationPage>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let page = query.page.unwrap_or(1);
    let count = query.count.unwrap_or(20);
    if !(1..=500).contains(&page) || !(1..=100).contains(&count) {
        return api_error(
            StatusCode::BAD_REQUEST,
            "validation",
            "Choose page 1–500 and up to 100 notifications.",
        );
    }
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return api_error(
            StatusCode::TOO_MANY_REQUESTS,
            "remote_busy",
            "Too many remote requests are running.",
        );
    };
    let mut messages = match engine.notifications() {
        Ok(messages) => messages,
        Err(error) => {
            return api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                &error.code,
                &error.message,
            )
        }
    };
    messages.sort_by(|left, right| {
        right
            .created_at
            .cmp(&left.created_at)
            .then_with(|| right.id.cmp(&left.id))
    });
    let response: Vec<_> = messages.into_iter().skip((page - 1) * count).take(count).map(|item| {
        let (title, body) = item.message.split_once('\n').unwrap_or((&item.message, ""));
        json!({"title": title, "text": body, "image": item.artwork, "reg_time": item.created_at, "action": 1})
    }).collect();
    Json(response).into_response()
}

#[derive(Default, serde::Deserialize)]
struct SeasonQuery {
    media_source: Option<String>,
    media_id: Option<String>,
    title: Option<String>,
    year: Option<String>,
    season: Option<u32>,
}

async fn handle_api_tmdb_seasons(
    state: State<Transport>,
    headers: HeaderMap,
    axum::extract::Path(id): axum::extract::Path<u32>,
) -> Response {
    handle_api_seasons(
        state,
        headers,
        Query(SeasonQuery {
            media_source: Some("themoviedb".into()),
            media_id: Some(id.to_string()),
            ..Default::default()
        }),
    )
    .await
}

#[derive(serde::Deserialize)]
struct EpisodeQuery {
    episode_group: Option<String>,
}

#[derive(serde::Deserialize)]
struct TmdbPage {
    page: Option<usize>,
    count: Option<usize>,
}

fn tmdb_media_list(items: Vec<crate::models::Media>, query: TmdbPage) -> Response {
    let count = query.count.unwrap_or(20).clamp(1, 100);
    let offset = query
        .page
        .unwrap_or(1)
        .saturating_sub(1)
        .saturating_mul(count);
    Json(items.into_iter().skip(offset).take(count).map(|media| json!({
        "media_source": "themoviedb", "media_id": media.id.to_string(), "tmdb_id": media.id,
        "type": if media.kind == "movie" { "电影" } else { "电视剧" },
        "title": media.title, "original_title": media.original_title, "year": media.year,
        "overview": media.overview, "poster_path": media.poster, "backdrop_path": media.backdrop,
        "vote_average": media.rating, "imdb_id": media.imdb_id, "names": media.aliases,
    })).collect::<Vec<_>>()).into_response()
}

async fn handle_api_tmdb_related(
    State(state): State<Transport>,
    headers: HeaderMap,
    axum::extract::Path((action, id, kind)): axum::extract::Path<(String, u32, String)>,
    Query(page): Query<TmdbPage>,
) -> Response {
    use crate::{
        models::{BrowseRequest, BrowseSource, MetadataProviderKind::Tmdb},
        providers::CatalogProvider,
    };
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let kind = match kind.as_str() {
        "movie" | "电影" => "movie",
        "tv" | "电视剧" => "tv",
        _ => return Json(json!([])).into_response(),
    };
    let request = match action.as_str() {
        "recommend" => BrowseSource::Recommendations,
        "similar" => BrowseSource::Similar,
        "credits" => {
            let Ok(_permit) = state.api_requests.try_acquire() else {
                return StatusCode::TOO_MANY_REQUESTS.into_response();
            };
            let result = async {
                let (provider, language) = engine.metadata_provider_snapshot(Some(Tmdb))?;
                provider.rich_details(id, kind, &language).await
            }
            .await;
            return match result {
                Ok(details) => Json(
                    details
                        .cast
                        .into_iter()
                        .skip(page.page.unwrap_or(1).saturating_sub(1).saturating_mul(20))
                        .take(20)
                        .map(|cast| {
                            json!({
                                "source": "themoviedb", "id": cast.id, "name": cast.name,
                                "character": cast.role, "profile_path": cast.thumbnail,
                            })
                        })
                        .collect::<Vec<_>>(),
                )
                .into_response(),
                Err(error) => api_error(StatusCode::BAD_GATEWAY, &error.code, &error.message),
            };
        }
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let result = async {
        let provider = engine.tmdb()?;
        let language = engine.settings()?.language;
        provider
            .browse(
                &BrowseRequest {
                    kind: kind.into(),
                    provider: Some(Tmdb),
                    source: request,
                    reference_id: Some(id),
                    ..Default::default()
                },
                &language,
            )
            .await
    }
    .await;
    match result {
        Ok(media) => tmdb_media_list(media.items, page),
        Err(error) => api_error(StatusCode::BAD_GATEWAY, &error.code, &error.message),
    }
}

async fn handle_api_tmdb_collection(
    State(state): State<Transport>,
    headers: HeaderMap,
    axum::extract::Path(id): axum::extract::Path<u32>,
    Query(page): Query<TmdbPage>,
) -> Response {
    use crate::providers::CatalogProvider;
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let result = async {
        engine
            .tmdb()?
            .collection(id, &engine.settings()?.language)
            .await
    }
    .await;
    match result {
        Ok(collection) => tmdb_media_list(collection.movies, page),
        Err(error) => api_error(StatusCode::BAD_GATEWAY, &error.code, &error.message),
    }
}

async fn handle_api_tmdb_person(
    State(state): State<Transport>,
    headers: HeaderMap,
    axum::extract::Path(id): axum::extract::Path<u32>,
) -> Response {
    use crate::providers::CatalogProvider;
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let result = async {
        engine
            .tmdb()?
            .person(id, &engine.settings()?.language)
            .await
    }
    .await;
    match result {
        Ok(person) => Json(json!({
            "source": "themoviedb", "id": person.id, "name": person.name,
            "profile_path": person.profile,
            "place_of_birth": person.birthplace, "known_for_department": person.department,
            "birthday": person.birthday, "deathday": person.deathday, "biography": person.biography,
        }))
        .into_response(),
        Err(error) => api_error(StatusCode::BAD_GATEWAY, &error.code, &error.message),
    }
}

async fn handle_api_tmdb_person_credits(
    State(state): State<Transport>,
    headers: HeaderMap,
    axum::extract::Path(id): axum::extract::Path<u32>,
    Query(page): Query<TmdbPage>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let result = async {
        let provider = engine.tmdb()?;
        let credits = provider
            .json_query(
                &format!("person/{id}/combined_credits"),
                &engine.settings()?.language,
                &[],
            )
            .await?;
        let rows = credits["cast"]
            .as_array()
            .filter(|rows| rows.len() <= 10_000)
            .filter(|_| credits["id"].as_u64() == Some(u64::from(id)))
            .ok_or_else(|| {
                AppError::new("metadata_response", "TMDB returned invalid cast credits.")
            })?;
        let mut movies_and_tv = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for row in rows {
            let Some((kind, date_field)) = (match row["media_type"].as_str() {
                Some("movie") => Some(("movie", "release_date")),
                Some("tv") => Some(("tv", "first_air_date")),
                _ => None,
            }) else {
                continue;
            };
            let media = crate::catalog::parse_media(row, kind)?;
            if seen.insert((kind, media.id)) {
                movies_and_tv.push((row[date_field].as_str().unwrap_or_default(), media));
            }
        }
        movies_and_tv.sort_by(|left, right| right.0.cmp(left.0));
        Ok::<_, AppError>(movies_and_tv.into_iter().map(|(_, media)| media).collect())
    }
    .await;
    match result {
        Ok(items) => tmdb_media_list(
            items,
            TmdbPage {
                count: None,
                ..page
            },
        ),
        Err(error) => api_error(StatusCode::BAD_GATEWAY, &error.code, &error.message),
    }
}

async fn handle_api_tmdb_episodes(
    State(state): State<Transport>,
    headers: HeaderMap,
    axum::extract::Path((id, season)): axum::extract::Path<(u32, u32)>,
    Query(query): Query<EpisodeQuery>,
) -> Response {
    use crate::models::MetadataProviderKind::Tmdb;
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
    let episodes = async {
        if let Some(group) = query
            .episode_group
            .as_deref()
            .filter(|group| !group.is_empty())
        {
            let group = engine.media_episode_group(id, group, Some(Tmdb)).await?;
            return Ok::<_, AppError>(
                group
                    .seasons
                    .into_iter()
                    .find(|entry| entry.season == season)
                    .into_iter()
                    .flat_map(|season| season.episodes.into_iter().map(|entry| entry.episode))
                    .collect::<Vec<_>>(),
            );
        }
        let (provider, language) = engine.metadata_provider_snapshot(Some(Tmdb))?;
        Ok(provider.season(id, season, &language).await?.episodes)
    }
    .await;
    match episodes {
        Ok(episodes) => Json(
            episodes
                .into_iter()
                .map(|episode| {
                    let crew = episode
                        .directors
                        .into_iter()
                        .map(|name| json!({"name": name, "job": "Director"}))
                        .chain(
                            episode
                                .writers
                                .into_iter()
                                .map(|name| json!({"name": name, "job": "Writer"})),
                        )
                        .collect::<Vec<_>>();
                    let cast = episode
                        .cast
                        .into_iter()
                        .map(|member| {
                            json!({
                                "id": member.id, "name": member.name, "character": member.role,
                                "order": member.order, "profile_path": member.thumbnail,
                            })
                        })
                        .collect::<Vec<_>>();
                    json!({
                        "air_date": episode.air_date, "episode_number": episode.episode,
                        "season_number": episode.season, "name": episode.title,
                        "overview": episode.overview, "runtime": episode.runtime_minutes,
                        "still_path": episode.still, "vote_average": episode.rating,
                        "crew": crew, "guest_stars": cast,
                    })
                })
                .collect::<Vec<_>>(),
        )
        .into_response(),
        Err(error) => api_error(StatusCode::BAD_GATEWAY, &error.code, &error.message),
    }
}

async fn handle_api_seasons(
    State(state): State<Transport>,
    headers: HeaderMap,
    Query(query): Query<SeasonQuery>,
) -> Response {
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
    let seasons = async {
        use crate::models::MetadataProviderKind::Tmdb;
        let (provider_kind, id) = if query.media_id.is_some() || query.media_source.is_some() {
            let identity = query.media_source.as_deref().and_then(parse_media_provider)
                .zip(query.media_id.as_deref())
                .and_then(|(provider, id)| parse_media_id(provider, id).map(|id| (provider, id)));
            let Some(identity) = identity else {
                return Ok(vec![]);
            };
            identity
        } else {
            let Some(title) = query.title.as_deref().map(str::trim).filter(|title| !title.is_empty()) else {
                return Ok(vec![]);
            };
            if title.len() > 500 || title.chars().any(char::is_control) {
                return Err(AppError::new("validation", "Enter a valid TV title."));
            }
            let kind = engine.settings()?.metadata_provider;
            let (provider, language) = engine.metadata_provider_snapshot(Some(kind))?;
            let mut matches = provider.discover(title, "tv", &language).await?
                .into_iter()
                .filter(|media| {
                    media.kind == "tv"
                        && crate::recognize::matches_media_title(media, title)
                        && query.year.as_deref().is_none_or(|year| media.year == year)
                });
            let Some(media) = matches.next() else {
                return Ok(vec![]);
            };
            if matches.any(|candidate| candidate.id != media.id) {
                return Ok(vec![]);
            }
            (kind, media.id)
        };
        let (provider, language) = engine.metadata_provider_snapshot(Some(provider_kind))?;
        let details = provider.rich_details(id, "tv", &language).await?;
        let mut seasons: Vec<Value> = details.seasons.into_iter()
            .filter(|season| query.season.is_none_or(|filter| filter == season.season))
            .map(|season| json!({
                "id": season.id, "air_date": season.air_date, "episode_count": season.episode_count,
                "name": season.title, "overview": season.overview,
                "poster_path": season.poster.or_else(|| (provider_kind != Tmdb).then(|| details.media.poster.clone()).flatten()),
                "season_number": season.season, "episodes": [],
            })).collect();
        if seasons.is_empty() && provider_kind != Tmdb {
            let season = query.season.unwrap_or(1);
            seasons.push(json!({
                "season_number": season, "name": format!("第 {season} 季"),
                "poster_path": details.media.poster, "air_date": details.release_date,
                "overview": details.media.overview, "vote_average": details.media.rating,
            }));
        }
        Ok(seasons)
    }
    .await;
    match seasons {
        Ok(seasons) => Json(seasons).into_response(),
        Err(error) if error.code == "validation" => {
            api_error(StatusCode::BAD_REQUEST, &error.code, &error.message)
        }
        Err(error) => api_error(StatusCode::BAD_GATEWAY, &error.code, &error.message),
    }
}

fn parse_media_provider(value: &str) -> Option<crate::models::MetadataProviderKind> {
    use crate::models::MetadataProviderKind::*;
    match value {
        "themoviedb" | "tmdb" => Some(Tmdb),
        "douban" => Some(Douban),
        "bangumi" => Some(Bangumi),
        "anilist" => Some(AniList),
        "imdb" => Some(Imdb),
        "tvdb" => Some(Tvdb),
        _ => None,
    }
}

fn parse_media_id(provider: crate::models::MetadataProviderKind, id: &str) -> Option<u32> {
    let id = if provider == crate::models::MetadataProviderKind::Imdb
        && crate::search::valid_imdb_id(id)
    {
        &id[2..]
    } else {
        id
    };
    id.parse().ok().filter(|id| *id > 0)
}

#[derive(serde::Deserialize)]
struct DiscoveryQuery {
    sort: Option<String>,
    tags: Option<String>,
    cat: Option<u8>,
    year: Option<u32>,
    page: Option<u32>,
    count: Option<u32>,
    r#type: Option<u8>,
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

async fn handle_api_discover(
    State(state): State<Transport>,
    headers: HeaderMap,
    axum::extract::Path(catalog): axum::extract::Path<String>,
    Query(query): Query<DiscoveryQuery>,
) -> Response {
    use crate::models::{BrowseRequest, BrowseSort, BrowseSource, MetadataProviderKind};
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    if catalog == "source" {
        return Json(Vec::<Value>::new()).into_response();
    }
    if matches!(catalog.as_str(), "tmdb_movies" | "tmdb_tvs") {
        let Ok(_permit) = state.api_requests.try_acquire() else {
            return StatusCode::TOO_MANY_REQUESTS.into_response();
        };
        return match recommend::recommendations(&engine, &catalog, query.into()).await {
            Ok(items) => Json(items).into_response(),
            Err(error)
                if matches!(
                    error.code.as_str(),
                    "validation" | "browse_request" | "browse_filters"
                ) =>
            {
                api_error(StatusCode::BAD_REQUEST, &error.code, &error.message)
            }
            Err(error) => api_error(StatusCode::BAD_GATEWAY, &error.code, &error.message),
        };
    }
    let mut request = BrowseRequest {
        source: BrowseSource::Filtered,
        page: query.page.unwrap_or(1),
        ..Default::default()
    };
    match catalog.as_str() {
        "douban_movies" | "douban_tvs" => {
            request.kind = if catalog == "douban_movies" {
                "movie"
            } else {
                "tv"
            }
            .into();
            request.provider = Some(MetadataProviderKind::Douban);
            request.douban_sort = query.sort;
            request.douban_tags = query
                .tags
                .filter(|tags| !tags.is_empty())
                .map(|tags| tags.split(',').map(str::to_owned).collect());
        }
        "bangumi" if query.r#type.unwrap_or(2) == 2 => {
            request.kind = "tv".into();
            request.provider = Some(MetadataProviderKind::Bangumi);
            request.bangumi_category = query.cat;
            request.year = query.year;
            request.sort = match query.sort.as_deref() {
                Some("date") => BrowseSort::ReleaseDate,
                None | Some("rank") => BrowseSort::Rating,
                _ => {
                    return api_error(
                        StatusCode::BAD_REQUEST,
                        "browse_request",
                        "Choose ranking or release date for Bangumi.",
                    )
                }
            };
        }
        _ => {
            return api_error(
                StatusCode::BAD_REQUEST,
                "metadata_unsupported",
                "Choose a supported catalog.",
            )
        }
    }
    let count = query.count.unwrap_or(30);
    if !(1..=100).contains(&count) {
        return api_error(
            StatusCode::BAD_REQUEST,
            "browse_request",
            "Choose up to 100 results per page.",
        );
    }
    if let Err(error) = crate::catalog::validate(&request) {
        return api_error(StatusCode::BAD_REQUEST, &error.code, &error.message);
    }
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return api_error(
            StatusCode::TOO_MANY_REQUESTS,
            "remote_busy",
            "Too many remote requests are running.",
        );
    };
    let result = async {
        if request.provider == Some(MetadataProviderKind::Bangumi) {
            engine.bangumi()?.browse_subject_page(&request, count).await
        } else {
            engine.douban()?.browse_chart_page(&request, count).await
        }
    }
    .await;
    match result {
        Ok(page) => Json(
            page.items
                .into_iter()
                .map(|media| {
                    json!({
                        "media_source": media_provider_name(media.provider),
                        "media_id": media.id.to_string(),
                        "type": if media.kind == "movie" { "电影" } else { "电视剧" },
                        "title": media.title, "original_title": media.original_title,
                        "year": media.year, "overview": media.overview, "poster_path": media.poster,
                        "vote_average": media.rating, "imdb_id": media.imdb_id,
                    })
                })
                .collect::<Vec<_>>(),
        )
        .into_response(),
        Err(error) => api_error(StatusCode::BAD_GATEWAY, &error.code, &error.message),
    }
}

#[derive(serde::Deserialize)]
struct MediaQuery {
    media_source: String,
    type_name: String,
}

async fn handle_api_media(
    State(state): State<Transport>,
    headers: HeaderMap,
    axum::extract::Path(id): axum::extract::Path<String>,
    Query(query): Query<MediaQuery>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Some(provider) = parse_media_provider(&query.media_source) else {
        return api_error(
            StatusCode::BAD_REQUEST,
            "metadata_unsupported",
            "Choose a supported movie or series provider.",
        );
    };
    let kind = match query.type_name.as_str() {
        "movie" | "电影" => "movie",
        "tv" | "电视剧" => "tv",
        _ => {
            return api_error(
                StatusCode::BAD_REQUEST,
                "validation",
                "Select a movie or TV title.",
            )
        }
    };
    let Some(id) = parse_media_id(provider, &id) else {
        return Json(json!({})).into_response();
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return api_error(
            StatusCode::TOO_MANY_REQUESTS,
            "remote_busy",
            "Too many remote requests are running.",
        );
    };
    let result = async {
        let (provider, language) = engine.metadata_provider_snapshot(Some(provider))?;
        provider.rich_details(id, kind, &language).await
    }
    .await;
    match result {
        Ok(details) => {
            use crate::models::MetadataProviderKind::*;
            let media = details.media;
            let source = if provider == Tmdb {
                "themoviedb"
            } else {
                &query.media_source
            };
            let media_id = if provider == Imdb {
                media.imdb_id.clone().unwrap_or_else(|| id.to_string())
            } else {
                id.to_string()
            };
            Json(json!({
                "media_source": source, "media_id": media_id,
                "type": if kind == "movie" { "电影" } else { "电视剧" },
                "title": media.title, "original_title": media.original_title,
                "year": media.year, "overview": media.overview,
                "original_language": media.original_language, "vote_average": media.rating,
                "imdb_id": details.imdb_id.or(media.imdb_id), "tvdb_id": details.tvdb_id,
                "tmdb_id": (provider == Tmdb).then_some(id),
                "douban_id": (provider == Douban).then(|| id.to_string()),
                "bangumi_id": (provider == Bangumi).then_some(id),
                "anilist_id": (provider == AniList).then_some(id),
                "poster_path": media.poster, "backdrop_path": media.backdrop,
                "release_date": details.release_date, "names": media.aliases,
            }))
            .into_response()
        }
        Err(error) => api_error(StatusCode::BAD_GATEWAY, &error.code, &error.message),
    }
}

async fn handle_api_categories(State(state): State<Transport>, request: Request<Body>) -> Response {
    let (engine, _) = match route_api_context(&state, request.headers()) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let policy = match engine.classification_library() {
        Ok(library) => library.state.policy,
        Err(error) => {
            return api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                &error.code,
                &error.message,
            )
        }
    };
    let mut groups = std::collections::BTreeMap::from([
        ("电影", Vec::new()),
        ("电视剧", Vec::new()),
        ("音乐", Vec::new()),
    ]);
    for category in policy
        .categories
        .into_iter()
        .filter(|category| category.enabled)
    {
        let names = match category.media_kind.as_str() {
            "movie" => groups.get_mut("电影"),
            "tv" => groups.get_mut("电视剧"),
            "music" => groups.get_mut("音乐"),
            _ => None,
        };
        if let Some(names) = names {
            if !names.contains(&category.name) {
                names.push(category.name);
            }
        }
    }
    Json(groups).into_response()
}

async fn handle_api_image(State(state): State<Transport>, request: Request<Body>) -> Response {
    let (parts, _) = request.into_parts();
    let (engine, _) = match route_api_context(&state, &parts.headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let query = parts.uri.query().unwrap_or_default();
    let image_key = if parts.uri.path().ends_with("/cache/image") {
        "url"
    } else {
        "imgurl"
    };
    if query.len() > 2048 {
        return api_error(
            StatusCode::BAD_REQUEST,
            "artwork_invalid",
            "Enter a supported artwork URL.",
        );
    }
    let mut sources =
        url::form_urlencoded::parse(query.as_bytes()).filter(|(key, _)| key == image_key);
    let Some((_, image_url)) = sources.next().filter(|(_, value)| !value.is_empty()) else {
        return api_error(
            StatusCode::BAD_REQUEST,
            "artwork_invalid",
            "Enter a supported artwork URL.",
        );
    };
    if sources.next().is_some() {
        return api_error(
            StatusCode::BAD_REQUEST,
            "artwork_invalid",
            "Enter one artwork URL.",
        );
    }
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return api_error(
            StatusCode::TOO_MANY_REQUESTS,
            "remote_busy",
            "Too many remote requests are running.",
        );
    };
    let provider = HttpArtwork {
        client: engine.http.clone(),
        origins: HttpArtwork::default_origins(),
    };
    let bytes = match provider.image(&image_url).await {
        Ok(bytes) => bytes,
        Err(error) if error.code == "artwork_invalid" => {
            return api_error(StatusCode::BAD_REQUEST, &error.code, &error.message);
        }
        Err(_) => {
            return api_error(
                StatusCode::BAD_GATEWAY,
                "artwork_unavailable",
                "The image provider is unavailable.",
            )
        }
    };
    let content_type = match image::guess_format(&bytes) {
        Ok(image::ImageFormat::Jpeg) => "image/jpeg",
        Ok(image::ImageFormat::Png) => "image/png",
        Ok(image::ImageFormat::WebP) => "image/webp",
        _ => {
            return api_error(
                StatusCode::BAD_GATEWAY,
                "artwork_invalid",
                "The provider returned an unsupported image.",
            )
        }
    };
    let etag = format!("\"{}\"", hex::encode(Sha256::digest(&bytes)));
    let matches = parts
        .headers
        .get_all("if-none-match")
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .map(str::trim)
        .any(|value| value == "*" || value.strip_prefix("W/").unwrap_or(value) == etag);
    let cache = ("cache-control", "private, no-cache");
    if matches {
        return (StatusCode::NOT_MODIFIED, [cache, ("etag", etag.as_str())]).into_response();
    }
    (
        [
            cache,
            ("etag", etag.as_str()),
            ("content-type", content_type),
            ("x-content-type-options", "nosniff"),
        ],
        bytes,
    )
        .into_response()
}
