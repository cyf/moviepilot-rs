use super::{
    api_error, format_history_date, route_api_context, site_page, site_response, NotificationPage,
    Transport,
};
use crate::{
    db::run_blocking,
    models::{Job, ResourceMediaKind, ResourceQuery, Site, SiteConfig, SiteKind},
    sites::{statistics::SiteAccountSnapshot, SiteAccessStatistics},
    AppError, Engine, Result,
};
use axum::{
    body::{to_bytes, Body},
    extract::{Path, Query, Request, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;

#[derive(Deserialize)]
pub(super) struct ResourceBrowse {
    keyword: Option<String>,
    mtype: Option<String>,
    page: Option<u32>,
    cat: Option<String>,
}

#[derive(Deserialize)]
struct SiteInput {
    id: Option<String>,
    name: Option<String>,
    url: Option<String>,
    adapter: Option<SiteKind>,
    is_active: Option<bool>,
    pri: Option<u32>,
    ua: Option<String>,
    timeout: Option<u32>,
    downloader: Option<String>,
    cookie: Option<String>,
    apikey: Option<String>,
    token: Option<String>,
}

pub(super) async fn create(State(state): State<Transport>, request: Request<Body>) -> Response {
    save(state, request, false).await
}

pub(super) async fn update(State(state): State<Transport>, request: Request<Body>) -> Response {
    save(state, request, true).await
}

pub(super) async fn reset(State(state): State<Transport>, headers: HeaderMap) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    match run_blocking(move || engine.reset_sites()).await {
        Ok(()) => Json(json!({"success": true, "message": null, "data": null})).into_response(),
        Err(error) => api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &error.code,
            &error.message,
        ),
    }
}

async fn save(state: Transport, request: Request<Body>, update: bool) -> Response {
    let (engine, _) = match route_api_context(&state, request.headers()) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let bytes = match tokio::time::timeout(
        Duration::from_secs(5),
        to_bytes(request.into_body(), 64 * 1024),
    )
    .await
    {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(_)) => return StatusCode::PAYLOAD_TOO_LARGE.into_response(),
        Err(_) => return StatusCode::REQUEST_TIMEOUT.into_response(),
    };
    let Ok(input) = serde_json::from_slice::<SiteInput>(&bytes) else {
        return StatusCode::UNPROCESSABLE_ENTITY.into_response();
    };
    match run_blocking(move || {
        let previous = if update {
            let id = input
                .id
                .as_deref()
                .filter(|id| !id.is_empty())
                .ok_or_else(|| AppError::new("validation", "Choose a site to update."))?;
            Some(load(&engine, id)?)
        } else {
            None
        };
        let mut config = previous
            .as_ref()
            .map_or_else(SiteConfig::default, |site| site.config.clone());
        if let Some(name) = input.name {
            config.name = name;
        }
        if let Some(url) = input.url {
            config.url = url;
        }
        if let Some(adapter) = input.adapter {
            config.kind = adapter;
        } else if previous.is_none() {
            if let Some((name, adapter)) = crate::sites::catalog::lookup(&config.url) {
                config.kind = adapter;
                if config.name.trim().is_empty() {
                    config.name = name.into();
                }
                if matches!(
                    config.url.trim_end_matches('/'),
                    "https://m-team.cc" | "https://kp.m-team.cc"
                ) {
                    config.url = "https://api.m-team.cc/".into();
                }
            }
        }
        if let Some(enabled) = input.is_active {
            config.enabled = enabled;
        }
        if let Some(priority) = input.pri {
            config.priority = priority;
        }
        if let Some(user_agent) = input.ua {
            config.user_agent = user_agent;
        }
        if let Some(timeout) = input.timeout {
            config.timeout_seconds = timeout;
        }
        if let Some(downloader) = input.downloader {
            config.downloader_id = (!downloader.trim().is_empty()).then_some(downloader);
        }
        let secret = match config.kind {
            SiteKind::Mtorrent
            | SiteKind::Milkie
            | SiteKind::Yema
            | SiteKind::Hddolby
            | SiteKind::Rousi
            | SiteKind::Sunnypt
            | SiteKind::Unit3d => input.apikey.or(input.token).or(input.cookie),
            _ => input.cookie.or(input.apikey).or(input.token),
        };
        engine.save_site_revision(
            config,
            secret.as_deref(),
            previous.as_ref().map(|site| site.revision.as_str()),
        )
    })
    .await
    {
        Ok(site) => {
            Json(json!({"success": true, "message": null, "data": null, "id": site.config.id}))
                .into_response()
        }
        Err(error) if matches!(error.code.as_str(), "not_found" | "site_changed") => failure(error),
        Err(error) => {
            Json(json!({"success": false, "message": error.message, "data": null})).into_response()
        }
    }
}

pub(super) async fn supporting(State(state): State<Transport>, headers: HeaderMap) -> Response {
    if let Err(response) = route_api_context(&state, &headers) {
        return *response;
    }
    Json(crate::sites::catalog::entries()).into_response()
}

pub(super) async fn mapping(State(state): State<Transport>, headers: HeaderMap) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    match run_blocking(move || {
        let sites = engine.sites()?;
        Ok(sites
            .into_iter()
            .filter_map(|site| site_host(&site).map(|host| (host, site.config.name)))
            .collect::<std::collections::BTreeMap<_, _>>())
    })
    .await
    {
        Ok(mapping) => {
            Json(json!({"success": true, "message": null, "data": mapping})).into_response()
        }
        Err(error) => failure(error),
    }
}

pub(super) async fn icon(
    State(state): State<Transport>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let profile = engine.clone();
    let site = match run_blocking(move || load(&profile, &id)).await {
        Ok(site) => site,
        Err(error) => return failure(error),
    };
    match engine.site_icon(&site).await {
        Ok(icon) => {
            Json(json!({"success": true, "message": null, "data": {"icon": icon}})).into_response()
        }
        Err(error) => {
            Json(json!({"success": false, "message": error.message, "data": null})).into_response()
        }
    }
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "snake_case")]
enum SiteStatus {
    #[default]
    All,
    Active,
    Inactive,
}

#[derive(Deserialize)]
pub(super) struct AgentSites {
    #[serde(default)]
    status: SiteStatus,
    name: Option<String>,
    page: Option<usize>,
    count: Option<usize>,
}

pub(super) async fn agent_sites(
    State(state): State<Transport>,
    headers: HeaderMap,
    Query(query): Query<AgentSites>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let pagination = NotificationPage {
        page: query.page,
        count: query.count,
    };
    let name = query.name.map(|name| name.trim().to_lowercase());
    match run_blocking(move || {
        let mut sites = engine.sites()?;
        sites.retain(|site| {
            let matches_status = match query.status {
                SiteStatus::All => true,
                SiteStatus::Active => site.config.enabled,
                SiteStatus::Inactive => !site.config.enabled,
            };
            matches_status
                && name
                    .as_ref()
                    .is_none_or(|name| site.config.name.to_lowercase().contains(name))
        });
        Ok(sites)
    })
    .await
    {
        Ok(sites) => site_page(sites, pagination),
        Err(error) => failure(error),
    }
}

pub(super) async fn media_sites(
    State(state): State<Transport>,
    headers: HeaderMap,
    Path(media_type): Path<String>,
    Query(pagination): Query<NotificationPage>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let music = match media_type.to_ascii_lowercase().as_str() {
        "music" | "音乐" => true,
        "movie" | "tv" | "电影" | "电视剧" => false,
        _ => {
            return api_error(
                StatusCode::BAD_REQUEST,
                "validation",
                "Choose a movie, TV, or music site list.",
            )
        }
    };
    match run_blocking(move || {
        let mut sites = engine.sites()?;
        sites.retain(|site| {
            site.config.enabled
                && if music {
                    site.config.kind == SiteKind::Gazelle
                        || !crate::sites::music_categories(&site.config).is_empty()
                } else {
                    site.config.kind != SiteKind::Gazelle
                }
        });
        Ok(sites)
    })
    .await
    {
        Ok(sites) => site_page(sites, pagination),
        Err(error) => failure(error),
    }
}

#[derive(Deserialize)]
pub(super) struct Priority {
    id: String,
    pri: u32,
}

pub(super) async fn priorities(
    State(state): State<Transport>,
    headers: HeaderMap,
    Json(priorities): Json<Vec<Priority>>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    match run_blocking(move || {
        let values: Vec<_> = priorities
            .into_iter()
            .map(|value| (value.id, value.pri))
            .collect();
        engine.update_site_priorities(&values)
    })
    .await
    {
        Ok(()) => Json(json!({"success": true, "message": null, "data": null})).into_response(),
        Err(error) => failure(error),
    }
}

pub(super) async fn remove(
    State(state): State<Transport>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    match run_blocking(move || engine.delete_site(&id)).await {
        Ok(()) => Json(json!({"success": true, "message": null, "data": null})).into_response(),
        Err(error) => failure(error),
    }
}

pub(super) async fn resources(
    State(state): State<Transport>,
    Path(id): Path<String>,
    Query(query): Query<ResourceBrowse>,
    headers: HeaderMap,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let site = match load(&engine, &id) {
        Ok(site) => site,
        Err(error) => return failure(error),
    };
    let keyword = query.keyword.unwrap_or_default();
    let resource = match query.mtype.as_deref() {
        None | Some("" | "music" | "音乐") => ResourceQuery::Text { query: keyword },
        Some("movie" | "电影") => ResourceQuery::Categorized {
            query: keyword,
            kind: ResourceMediaKind::Movie,
        },
        Some("tv" | "电视剧") => ResourceQuery::Categorized {
            query: keyword,
            kind: ResourceMediaKind::Tv,
        },
        _ => {
            return api_error(
                StatusCode::BAD_REQUEST,
                "validation",
                "Choose a movie, TV, or music resource type.",
            )
        }
    };
    let categories = query
        .cat
        .as_deref()
        .filter(|value| !value.trim().is_empty())
        .map_or_else(
            || Ok(Vec::new()),
            |value| {
                value
                    .split(',')
                    .map(|part| part.trim().parse::<u64>())
                    .collect()
            },
        );
    let Ok(mut categories) = categories else {
        return api_error(
            StatusCode::BAD_REQUEST,
            "validation",
            "Provide comma-separated category IDs.",
        );
    };
    if categories.is_empty() && matches!(query.mtype.as_deref(), Some("music" | "音乐")) {
        categories = crate::sites::music_categories(&site.config).to_vec();
        if categories.is_empty() && site.config.kind != SiteKind::Gazelle {
            return api_error(
                StatusCode::BAD_REQUEST,
                "site_search_category",
                "This site does not support browsing music categories.",
            );
        }
    }
    if categories.len() > 32 || categories.contains(&0) {
        return api_error(
            StatusCode::BAD_REQUEST,
            "validation",
            "Provide up to 32 positive category IDs.",
        );
    }
    match engine
        .browse_site_resources(&id, &resource, query.page.unwrap_or_default(), categories)
        .await
    {
        Ok(result) if result.searched > 0 => {
            let rows: Vec<_> = result
                .releases
                .into_iter()
                .map(|release| super::resource_context(release, &None)["torrent_info"].take())
                .collect();
            Json(rows).into_response()
        }
        Ok(result) if !result.deferred.is_empty() => api_error(
            StatusCode::TOO_MANY_REQUESTS,
            "site_busy",
            "The site is waiting for its next permitted request.",
        ),
        Ok(result) => api_error(
            StatusCode::BAD_GATEWAY,
            result
                .failures
                .first()
                .map_or("site_search", |item| item.code.as_str()),
            "The site did not return resources.",
        ),
        Err(error) => api_error(StatusCode::BAD_REQUEST, &error.code, &error.message),
    }
}

pub(super) async fn rss_sites(
    State(state): State<Transport>,
    headers: HeaderMap,
    Query(query): Query<NotificationPage>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    match run_blocking(move || {
        use crate::sites::rss::SiteRssBinding;
        use std::collections::HashSet;

        let feeds: HashSet<_> = engine
            .rss_feeds()?
            .into_iter()
            .filter(|feed| feed.enabled)
            .map(|feed| feed.id)
            .collect();
        let configured: HashSet<_> = engine
            .db
            .list::<SiteRssBinding>("site_rss")?
            .into_iter()
            .filter(|binding| feeds.contains(&binding.feed_id))
            .map(|binding| binding.site_id)
            .collect();
        let sites: Vec<_> = engine
            .sites()?
            .into_iter()
            .filter(|site| configured.is_empty() || configured.contains(&site.config.id))
            .collect();
        let total = sites.len().to_string();
        let count = query.count.unwrap_or(100).clamp(1, 100);
        let skip = query
            .page
            .unwrap_or(1)
            .saturating_sub(1)
            .saturating_mul(count);
        let page: Vec<_> = sites
            .into_iter()
            .skip(skip)
            .take(count)
            .map(site_response)
            .collect();
        Ok((total, page))
    })
    .await
    {
        Ok((total, page)) => ([("X-Total-Count", total)], Json(page)).into_response(),
        Err(error) => failure(error),
    }
}

pub(super) async fn categories(
    State(state): State<Transport>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let result = async {
        let site = load(&engine, &id)?;
        Ok(engine
            .site_browse_categories(&site)
            .await?
            .into_iter()
            .map(|(id, name)| json!({"id": id, "cat": id.to_string(), "desc": name}))
            .collect::<Vec<_>>())
    }
    .await;
    match result {
        Ok(categories) => Json(categories).into_response(),
        Err(error) => failure(error),
    }
}

#[derive(Deserialize)]
struct CookieInput {
    cookie: String,
    ua: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct SiteLogin {
    username: String,
    password: String,
    code: Option<String>,
}

pub(super) async fn login(
    State(state): State<Transport>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(input): Json<SiteLogin>,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let site = match load(&engine, &id) {
        Ok(site) => site,
        Err(error) => return failure(error),
    };
    let result = tokio::time::timeout(
        Duration::from_secs(60),
        engine.login_site(
            site,
            &input.username,
            &input.password,
            input.code.as_deref(),
        ),
    )
    .await;
    match result {
        Ok(Ok(())) => Json(json!({"success": true, "data": null})).into_response(),
        Ok(Err(error)) => {
            Json(json!({"success": false, "message": error.message, "data": null})).into_response()
        }
        Err(_) => api_error(
            StatusCode::REQUEST_TIMEOUT,
            "site_login",
            "Site sign-in timed out.",
        ),
    }
}

pub(super) async fn set_cookie(
    State(state): State<Transport>,
    Path(id): Path<String>,
    request: Request<Body>,
) -> Response {
    let (engine, _) = match route_api_context(&state, request.headers()) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let bytes = match tokio::time::timeout(
        Duration::from_secs(5),
        to_bytes(request.into_body(), 32 * 1024),
    )
    .await
    {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(_)) => return StatusCode::PAYLOAD_TOO_LARGE.into_response(),
        Err(_) => return StatusCode::REQUEST_TIMEOUT.into_response(),
    };
    let Ok(input) = serde_json::from_slice::<CookieInput>(&bytes) else {
        return api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "validation",
            "Send a browser cookie.",
        );
    };
    match run_blocking(move || {
        let mut site = load(&engine, &id)?;
        if let Some(ua) = input.ua.filter(|ua| !ua.trim().is_empty()) {
            site.config.user_agent = ua;
        }
        engine.save_site_revision(site.config, Some(input.cookie.trim()), Some(&site.revision))?;
        Ok(())
    })
    .await
    {
        Ok(()) => Json(json!({"success": true, "message": null, "data": null})).into_response(),
        Err(error) if error.code == "not_found" || error.code == "site_changed" => failure(error),
        Err(error) => {
            Json(json!({"success": false, "message": error.message, "data": null})).into_response()
        }
    }
}

pub(super) async fn access_statistics(
    State(state): State<Transport>,
    Query(query): Query<NotificationPage>,
    headers: HeaderMap,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    match run_blocking(move || access_rows(&engine)).await {
        Ok(items) => {
            let (rows, total) = page(items, query.page, query.count);
            ([("x-total-count", total)], Json(rows)).into_response()
        }
        Err(error) => failure(error),
    }
}

pub(super) async fn access_statistics_for_host(
    State(state): State<Transport>,
    Path(host): Path<String>,
    headers: HeaderMap,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let candidate = if host.contains("://") {
        host
    } else {
        format!("https://{host}")
    };
    let domain = url::Url::parse(&candidate)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned));
    match run_blocking(move || {
        Ok(access_rows(&engine)?.into_iter().find(|row| {
            domain
                .as_deref()
                .is_some_and(|host| row["domain"].as_str() == Some(host))
        }))
    })
    .await
    {
        Ok(row) => Json(
            row.unwrap_or_else(|| json!({"success": 0, "fail": 0, "seconds": 0, "lst_state": 0})),
        )
        .into_response(),
        Err(error) => failure(error),
    }
}

fn access_rows(engine: &Engine) -> Result<Vec<Value>> {
    let mut rows = Vec::new();
    for site in engine.sites()? {
        let Some(stats) = engine
            .db
            .get::<SiteAccessStatistics>("site_access_statistics", &site.config.id)?
            .filter(|stats| stats.url == site.config.url)
        else {
            continue;
        };
        let seconds = stats
            .total_millis
            .checked_div(stats.success)
            .unwrap_or_default()
            / 1000;
        rows.push(json!({
            "domain": site_host(&site), "success": stats.success, "fail": stats.fail,
            "seconds": seconds, "lst_state": u8::from(!stats.last_success),
            "lst_mod_date": format_history_date(&stats.updated_at),
        }));
    }
    Ok(rows)
}

pub(super) async fn sync_cookiecloud(
    State(state): State<Transport>,
    headers: HeaderMap,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    match engine.start_cookiecloud(true) {
        Ok(job) => Json(json!({"success": true, "message": null, "data": {"job_id": job.id}}))
            .into_response(),
        Err(error) => {
            Json(json!({"success": false, "message": error.message, "data": null})).into_response()
        }
    }
}

pub(super) async fn domain(
    State(state): State<Transport>,
    Path(host): Path<String>,
    headers: HeaderMap,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let candidate = if host.contains("://") {
        host.clone()
    } else {
        format!("https://{host}")
    };
    let expected = url::Url::parse(&candidate)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned));
    match run_blocking(move || {
        Ok(engine.sites()?.into_iter().find(|site| {
            expected
                .as_deref()
                .is_some_and(|host| site_host(site).as_deref() == Some(host))
        }))
    })
    .await
    {
        Ok(Some(site)) => Json(site_response(site)).into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => failure(error),
    }
}

pub(super) async fn test(
    State(state): State<Transport>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    match engine.test_site(&id).await {
        Ok(_) => Json(json!({"success": true, "message": null, "data": null})).into_response(),
        Err(error) if error.code == "not_found" => failure(error),
        Err(error) => {
            Json(json!({"success": false, "message": error.message, "data": null})).into_response()
        }
    }
}

pub(super) async fn latest(
    State(state): State<Transport>,
    Query(query): Query<NotificationPage>,
    headers: HeaderMap,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    match run_blocking(move || {
        let sites: std::collections::HashMap<_, _> = engine
            .sites()?
            .into_iter()
            .map(|site| (site.config.id.clone(), site))
            .collect();
        let items = engine
            .site_statistics(None)?
            .into_iter()
            .filter_map(|row| Some(project(sites.get(&row.site_id)?, row.latest?, row.stale)))
            .collect();
        Ok(items)
    })
    .await
    {
        Ok(items) => {
            let (rows, total) = page(items, query.page, query.count);
            ([("x-total-count", total)], Json(rows)).into_response()
        }
        Err(error) => failure(error),
    }
}

#[derive(Deserialize)]
pub(super) struct HistoryQuery {
    page: Option<usize>,
    count: Option<usize>,
    workdate: Option<String>,
}

pub(super) async fn history(
    State(state): State<Transport>,
    Path(id): Path<String>,
    Query(query): Query<HistoryQuery>,
    headers: HeaderMap,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let result = run_blocking(move || {
        let site = load(&engine, &id)?;
        let Some(mut row) = engine.site_statistics(Some(&id))?.pop() else {
            return Ok(Vec::new());
        };
        row.history.reverse();
        Ok(row
            .history
            .into_iter()
            .filter(|entry| {
                query
                    .workdate
                    .as_deref()
                    .is_none_or(|date| entry.day == date)
            })
            .map(|entry| project(&site, entry, row.stale))
            .collect())
    })
    .await;
    match result {
        Ok(items) => {
            let (rows, total) = page(items, query.page, query.count);
            (
                [("x-total-count", total)],
                Json(json!({
                    "success": !rows.is_empty(), "message": null, "data": rows,
                })),
            )
                .into_response()
        }
        Err(error) => failure(error),
    }
}

pub(super) async fn refresh(
    State(state): State<Transport>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let (engine, _) = match route_api_context(&state, &headers) {
        Ok(context) => context,
        Err(response) => return *response,
    };
    let Ok(_permit) = state.api_requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let result = async {
        let site = load(&engine, &id)?;
        let launched = engine.start_site_statistics(vec![id.clone()])?;
        let job = tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                let job = engine.db.get::<Job>("jobs", &launched.id)?.ok_or_else(|| {
                    AppError::new("site_statistics", "The refresh job is unavailable.")
                })?;
                if !matches!(job.state.as_str(), "queued" | "running") {
                    return Ok::<_, AppError>(job);
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        })
        .await;
        match job {
            Ok(Ok(job)) if job.state == "completed" => {
                let data = engine
                    .site_statistics(Some(&id))?
                    .pop()
                    .and_then(|row| {
                        row.latest
                            .filter(|entry| entry.observed_at >= launched.created_at)
                            .map(|entry| project(&site, entry, row.stale))
                    })
                    .ok_or_else(|| {
                        AppError::new("site_statistics", "No current account data arrived.")
                    })?;
                Ok((StatusCode::OK, data))
            }
            Ok(Ok(job)) => Err(AppError::new("site_statistics", job.detail)),
            Ok(Err(error)) => Err(error),
            Err(_) => Ok((StatusCode::ACCEPTED, json!({"job_id": launched.id}))),
        }
    }
    .await;
    match result {
        Ok((status, data)) => (
            status,
            Json(json!({"success": true, "message": null, "data": data})),
        )
            .into_response(),
        Err(error) if error.code == "not_found" => failure(error),
        Err(error) => {
            Json(json!({"success": false, "message": error.message, "data": null})).into_response()
        }
    }
}

fn load(engine: &Engine, id: &str) -> Result<Site> {
    engine
        .db
        .get("sites", id)?
        .ok_or_else(|| AppError::new("not_found", "The site was removed."))
}

fn site_host(site: &Site) -> Option<String> {
    url::Url::parse(&site.config.url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned))
}

fn project(site: &Site, row: SiteAccountSnapshot, stale: bool) -> Value {
    let account = row.account;
    json!({
        "domain": site_host(site), "name": site.config.name, "username": account.username,
        "userid": account.user_id, "user_level": account.level, "join_at": account.joined_at,
        "bonus": account.bonus, "upload": account.uploaded, "download": account.downloaded,
        "ratio": account.ratio, "seeding": account.seeding, "leeching": account.leeching,
        "seeding_size": account.seeding_bytes,
        "seeding_info": account.distribution.into_iter().map(|sample| (sample.seeders, sample.bytes)).collect::<Vec<_>>(),
        "message_unread": account.unread_messages,
        "message_unread_contents": account.messages.into_iter().map(|message| {
            json!({"title": message.title, "date": message.date, "content": message.body})
        }).collect::<Vec<_>>(),
        "updated_day": row.day, "updated_time": format_history_date(&row.observed_at), "stale": stale,
    })
}

fn page(items: Vec<Value>, page: Option<usize>, count: Option<usize>) -> (Vec<Value>, String) {
    let total = items.len().to_string();
    let count = count.unwrap_or(100).clamp(1, 200);
    let offset = page.unwrap_or(1).saturating_sub(1).saturating_mul(count);
    (items.into_iter().skip(offset).take(count).collect(), total)
}

fn failure(error: AppError) -> Response {
    let status = match error.code.as_str() {
        "not_found" => StatusCode::NOT_FOUND,
        "site_changed" => StatusCode::CONFLICT,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    };
    api_error(status, &error.code, &error.message)
}
