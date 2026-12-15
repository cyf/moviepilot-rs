use super::{backend::Connection, main_window, Backend};
use moviepilot_core::{
    commands::CommandRequest,
    models::{Site, SiteKind},
    AppError,
};
use std::sync::Arc;
use tauri::{
    webview::NewWindowResponse, AppHandle, Manager, State, Url, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder,
};

fn failed() -> AppError {
    AppError::new(
        "site_login",
        "Open the site sign-in window and sign in before saving its cookies.",
    )
}

async fn site(backend: &Connection, id: &str, revision: &str) -> Result<(Site, Url), AppError> {
    let sites: Vec<Site> = serde_json::from_value(backend.execute(CommandRequest::Sites).await?)?;
    let site = sites
        .into_iter()
        .find(|site| site.config.id == id && site.revision == revision)
        .ok_or_else(|| {
            AppError::new(
                "site_changed",
                "The site settings changed. Refresh and try again.",
            )
        })?;
    if !matches!(
        site.config.kind,
        SiteKind::NexusPhp
            | SiteKind::TorrentLeech
            | SiteKind::Tnode
            | SiteKind::Haidan
            | SiteKind::Gazelle
            | SiteKind::Iptorrents
    ) {
        return Err(failed());
    }
    let url = Url::parse(&site.config.url).map_err(|_| failed())?;
    if url.scheme() != "https"
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(failed());
    }
    Ok((site, url))
}

#[tauri::command]
pub(super) async fn open_site_login(
    window: WebviewWindow,
    app: AppHandle,
    backend: State<'_, Arc<Backend>>,
    generation: u64,
    id: String,
    revision: String,
) -> Result<(), AppError> {
    main_window(&window)?;
    let _guard = backend.gate.lock().await;
    let connection = backend.current(generation)?.connection;
    let (site, url) = site(&connection, &id, &revision).await?;
    let label = format!("site-login-{generation}-{id}-{revision}");
    if let Some(existing) = app.get_webview_window(&label) {
        return existing.set_focus().map_err(|_| failed());
    }
    let origin = url.origin();
    let mut builder = WebviewWindowBuilder::new(&app, label, WebviewUrl::External(url))
        .title(site.config.name)
        .incognito(true)
        .on_navigation(move |url| url.origin() == origin)
        .on_new_window(|_, _| NewWindowResponse::Deny);
    if !site.config.user_agent.is_empty() {
        builder = builder.user_agent(&site.config.user_agent);
    }
    builder.build().map_err(|_| failed())?;
    Ok(())
}

#[tauri::command]
pub(super) async fn save_site_login(
    window: WebviewWindow,
    app: AppHandle,
    backend: State<'_, Arc<Backend>>,
    generation: u64,
    id: String,
    revision: String,
) -> Result<(), AppError> {
    main_window(&window)?;
    let _guard = backend.gate.lock().await;
    let connection = backend.current(generation)?.connection;
    let (_, url) = site(&connection, &id, &revision).await?;
    let browser = app
        .get_webview_window(&format!("site-login-{generation}-{id}-{revision}"))
        .ok_or_else(failed)?;
    let cookie_window = browser.clone();
    let cookie = tauri::async_runtime::spawn_blocking(move || -> Result<String, AppError> {
        if cookie_window.url().map_err(|_| failed())?.origin() != url.origin() {
            return Err(failed());
        }
        let cookies = cookie_window.cookies_for_url(url).map_err(|_| failed())?;
        let mut parts = Vec::new();
        for cookie in cookies {
            if !cookie.name().is_empty()
                && !cookie.name().contains([';', '=', '\r', '\n'])
                && !cookie.value().contains([';', '\r', '\n'])
            {
                parts.push(format!("{}={}", cookie.name(), cookie.value()));
            }
        }
        if parts.is_empty() {
            return Err(failed());
        }
        Ok(parts.join("; "))
    })
    .await
    .map_err(|_| failed())??;
    connection
        .execute(CommandRequest::SaveSiteCookie {
            id,
            revision,
            cookie,
            user_agent: None,
        })
        .await?;
    let _ = browser.close();
    Ok(())
}
