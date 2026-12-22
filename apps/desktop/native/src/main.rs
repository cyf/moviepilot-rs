#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#[tauri_runtime_cef::cef_entry_point]
fn main() {
    if let Err(error) = run() {
        eprintln!("MoviePilot Desktop could not start: {error}");
        std::process::exit(1);
    }
}

mod backend;
mod desktop_notification;
mod site_login;
use backend::{Backend, Selection, Session, Target};
use moviepilot_core::{
    accounts::{Account, AccountRequest},
    commands::CommandRequest,
    models::{EngineEvent, Settings},
    AppError,
};
#[cfg(debug_assertions)]
use std::path::PathBuf;
use std::sync::Arc;
use tauri::{
    menu::{Menu, MenuItem},
    tray::TrayIconBuilder,
    AppHandle, Emitter, Manager, WebviewWindow,
};
use tauri_plugin_notification::NotificationExt;

#[tauri::command]
async fn execute(
    window: WebviewWindow,
    backend: tauri::State<'_, Arc<Backend>>,
    generation: u64,
    command: CommandRequest,
) -> Result<serde_json::Value, AppError> {
    main_window(&window)?;
    // Check the session after queueing so a server switch invalidates pending commands.
    let _permit = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        backend.commands.acquire(),
    )
    .await
    .map_err(|_| AppError::retryable("control_busy", "The desktop is busy. Please try again."))?
    .map_err(|_| AppError::new("desktop_closed", "The desktop is shutting down."))?;
    let result = backend
        .current(generation)?
        .connection
        .execute(command)
        .await;
    backend.current(generation)?;
    result
}

#[tauri::command]
async fn server_selection(
    window: WebviewWindow,
    backend: tauri::State<'_, Arc<Backend>>,
    switching: Option<bool>,
) -> Result<Selection, AppError> {
    main_window(&window)?;
    Ok(backend.selection(switching.unwrap_or_default()).await)
}

#[tauri::command]
async fn active_account(
    window: WebviewWindow,
    backend: tauri::State<'_, Arc<Backend>>,
    generation: u64,
) -> Result<Option<Account>, AppError> {
    main_window(&window)?;
    let result = match &backend.current(generation)?.connection {
        backend::Connection::Local(_) => Ok(None),
        backend::Connection::Remote(client) => client.account().await.map(Some),
    };
    backend.current(generation)?;
    result
}

#[tauri::command]
async fn manage_accounts(
    window: WebviewWindow,
    backend: tauri::State<'_, Arc<Backend>>,
    generation: u64,
    request: AccountRequest,
) -> Result<serde_json::Value, AppError> {
    main_window(&window)?;
    let result = match &backend.current(generation)?.connection {
        backend::Connection::Local(client) => client.manage_accounts(request).await,
        backend::Connection::Remote(client) => client.manage_accounts(&request).await,
    };
    backend.current(generation)?;
    result
}

#[tauri::command]
async fn initialize_local(
    window: WebviewWindow,
    backend: tauri::State<'_, Arc<Backend>>,
    username: String,
    password: String,
) -> Result<(), AppError> {
    main_window(&window)?;
    backend.initialize_local(username, password).await
}

#[tauri::command]
async fn select_server(
    window: WebviewWindow,
    app: AppHandle,
    backend: tauri::State<'_, Arc<Backend>>,
    target: Target,
    endpoint: Option<String>,
    username: Option<String>,
    password: Option<String>,
) -> Result<Session, AppError> {
    main_window(&window)?;
    let session = backend.select(target, endpoint, username, password).await?;
    let prefix = format!("site-login-{}-", session.generation);
    for (label, child) in app.webview_windows() {
        if label.starts_with("site-login-") && !label.starts_with(&prefix) {
            if let Err(error) = child.close() {
                tracing::warn!(%error, "Could not close the previous server's sign-in window");
            }
        }
    }
    Ok(session)
}

fn main_window(window: &WebviewWindow) -> Result<(), AppError> {
    if window.label() == "main" {
        Ok(())
    } else {
        Err(AppError::new(
            "desktop_window",
            "Open this action in MoviePilot.",
        ))
    }
}

fn window_theme(value: &str) -> Option<tauri::Theme> {
    match value {
        "light" => Some(tauri::Theme::Light),
        "dark" => Some(tauri::Theme::Dark),
        _ => None,
    }
}

fn cef_runtime() -> tauri_runtime_cef::Cef {
    let runtime = tauri_runtime_cef::Cef::default();
    #[cfg(debug_assertions)]
    if let Some(profile) = std::env::var_os("MOVIEPILOT_TEST_DATA_DIR")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
    {
        let port = std::env::var("MOVIEPILOT_TEST_DEBUG_PORT")
            .ok()
            .and_then(|port| port.parse::<u16>().ok())
            .filter(|port| *port >= 1024);
        return if let Some(port) = port {
            runtime
                .root_cache_path(profile.join(format!("cef-{port}")))
                .remote_debugging(tauri_runtime_cef::RemoteDebugging::Port {
                    port,
                    allowed_origins: Vec::new(),
                })
        } else {
            runtime.root_cache_path(profile.join("cef"))
        };
    }
    runtime
}

fn run() -> tauri::Result<()> {
    tauri::Builder::default()
        .runtime(cef_runtime())
        .plugin(tauri_plugin_notification::init())
        .invoke_handler(tauri::generate_handler![
            execute,
            server_selection,
            initialize_local,
            active_account,
            manage_accounts,
            select_server,
            site_login::open_site_login,
            site_login::save_site_login
        ])
        .setup(|app| {
            let root = if cfg!(debug_assertions) {
                std::env::var_os("MOVIEPILOT_TEST_DATA_DIR")
                    .map(std::path::PathBuf::from)
                    .unwrap_or(app.path().app_data_dir()?)
            } else {
                app.path().app_data_dir()?
            };
            std::fs::create_dir_all(root.join("logs"))?;
            let logger = tracing_appender::rolling::daily(root.join("logs"), "moviepilot.log");
            let (writer, guard) = tracing_appender::non_blocking(logger);
            app.manage(guard);
            tracing_subscriber::fmt()
                .with_writer(writer)
                .with_ansi(false)
                .with_env_filter(
                    tracing_subscriber::EnvFilter::try_from_default_env()
                        .unwrap_or_else(|_| "moviepilot_core=info,moviepilot_desktop=info".into()),
                )
                .init();
            let backend = Arc::new(Backend::new(root));
            setup_tray(app.handle(), backend.clone())?;
            app.manage(backend);
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == "main"
                    && window.state::<Arc<Backend>>().connected()
                    && window.app_handle().tray_by_id("desktop").is_some()
                {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .run(tauri::generate_context!())
}

fn update_tray(
    app: &AppHandle,
    items: &[MenuItem<tauri::DynRuntime>; 4],
    settings: &Settings,
    remote: bool,
) {
    if let Some(window) = app.get_webview_window("main") {
        if let Err(error) = window.set_theme(window_theme(&settings.theme)) {
            tracing::debug!(%error, "Could not update window theme");
        }
    }
    let chinese = settings.language == "zh-Hans";
    let show = if chinese {
        "打开 MoviePilot"
    } else {
        "Open MoviePilot"
    };
    let quit = if chinese {
        "退出桌面客户端"
    } else {
        "Quit desktop"
    };
    let start = match (chinese, remote) {
        (true, true) => "重新连接远程服务器",
        (false, true) => "Reconnect remote server",
        (true, false) => "启动后台服务",
        (false, false) => "Start daemon",
    };
    let stop = if chinese {
        "停止后台服务并退出"
    } else {
        "Stop daemon and quit"
    };
    for (item, label) in items.iter().zip([show, start, quit, stop]) {
        if let Err(error) = item.set_text(label) {
            tracing::debug!(%error, "Could not update tray label");
        }
    }
    if let Err(error) = items[1].set_enabled(true) {
        tracing::debug!(%error, "Could not update daemon tray control");
    }
    if let Err(error) = items[3].set_enabled(!remote) {
        tracing::debug!(%error, "Could not update daemon tray control");
    }
}
fn setup_tray(app: &AppHandle, backend: Arc<Backend>) -> tauri::Result<()> {
    let show = MenuItem::with_id(app, "show", "Open MoviePilot", true, None::<&str>)?;
    let start = MenuItem::with_id(app, "start_daemon", "Start daemon", false, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit desktop", true, None::<&str>)?;
    let stop = MenuItem::with_id(
        app,
        "stop_daemon",
        "Stop daemon and quit",
        false,
        None::<&str>,
    )?;
    let menu = Menu::with_items(app, &[&show, &start, &quit, &stop])?;
    let items = [show, start, quit, stop];
    let mut pixels = vec![0u8; 32 * 32 * 4];
    for y in 0..32 {
        for x in 0..32 {
            let i = (y * 32 + x) * 4;
            let inside = (6..26).contains(&x) && (7..25).contains(&y);
            pixels[i..i + 4].copy_from_slice(if inside {
                &[36, 196, 142, 255]
            } else {
                &[0, 0, 0, 0]
            });
        }
    }
    let tray = TrayIconBuilder::with_id("desktop")
        .icon(tauri::image::Image::new_owned(pixels, 32, 32))
        .tooltip("MoviePilot Desktop")
        .menu(&menu)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "show" => {
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.show();
                    let _ = window.unminimize();
                    let _ = window.set_focus();
                }
            }
            "quit" => app.exit(0),
            "start_daemon" | "stop_daemon" => {
                let Some(backend) = app
                    .try_state::<Arc<Backend>>()
                    .map(|state| state.inner().clone())
                else {
                    return;
                };
                let handle = app.clone();
                let stop = event.id.as_ref() == "stop_daemon";
                tauri::async_runtime::spawn(async move {
                    let result = backend.control_daemon(stop).await;
                    match result {
                        Ok(()) if stop => handle.exit(0),
                        Ok(()) => {}
                        Err(error) => {
                            tracing::warn!(code=%error.code, "Daemon control failed");
                            let _ = handle
                                .notification()
                                .builder()
                                .title("MoviePilot")
                                .body(error.message)
                                .show();
                        }
                    }
                });
            }
            _ => {}
        })
        .build(app);
    if let Err(error) = tray {
        tracing::warn!(%error, "Desktop tray is unavailable");
    }

    tauri::async_runtime::spawn(desktop_notification::forward(backend.clone()));
    let handle = app.clone();
    let forward_events = async move {
        let mut sessions = backend.subscribe();
        let mut generation = 0;
        let mut cursor = None;
        let mut backoff = 250;
        let mut recovering = false;
        loop {
            let active = sessions.borrow_and_update().clone();
            let Some(active) = active else {
                if sessions.changed().await.is_err() {
                    break;
                }
                continue;
            };
            let session = active.session;
            let remote = session.target == Target::Remote;
            if generation != session.generation {
                generation = session.generation;
                cursor = None;
                backoff = 250;
                recovering = false;
                update_tray(&handle, &items, &session.settings, remote);
            }
            let page = tokio::select! {
                biased;
                _ = sessions.changed() => continue,
                page = active.connection.events(cursor.as_deref()) => page,
            };
            match page {
                Ok(page) => {
                    cursor = Some(page.cursor);
                    backoff = 250;
                    let mut events = page.events;
                    if page.reset || recovering {
                        events.push(refresh_event());
                        events.push(EngineEvent {
                            topic: "settings".into(),
                            message: "Reload daemon preferences".into(),
                        });
                    }
                    recovering = false;
                    for event in events {
                        if event.topic == "settings" {
                            let settings = tokio::select! {
                                biased;
                                _ = sessions.changed() => break,
                                settings = active.connection.settings() => settings,
                            };
                            if let Ok(settings) = settings {
                                if backend.current(generation).is_ok() {
                                    update_tray(&handle, &items, &settings, remote);
                                }
                            }
                        }
                        if backend.current(generation).is_ok() {
                            emit_event(&handle, generation, event);
                        }
                    }
                }
                Err(_) => {
                    cursor = None;
                    recovering = true;
                    tokio::select! {
                        biased;
                        _ = sessions.changed() => continue,
                        () = tokio::time::sleep(std::time::Duration::from_millis(backoff)) => {}
                    }
                    backoff = (backoff * 2).min(5000);
                    if !remote {
                        if let Err(error) = backend.reconnect_local(generation).await {
                            tracing::debug!(code = %error.code, "Daemon reconnect pending");
                        }
                    }
                }
            }
        }
    };
    tauri::async_runtime::spawn(forward_events);
    Ok(())
}

fn refresh_event() -> EngineEvent {
    EngineEvent {
        topic: "refresh".into(),
        message: "Refresh application state".into(),
    }
}

fn emit_event(app: &AppHandle, generation: u64, event: EngineEvent) {
    #[derive(serde::Serialize, Clone)]
    struct ServerEvent {
        generation: u64,
        #[serde(flatten)]
        event: EngineEvent,
    }
    if let Err(error) = app.emit("engine-event", ServerEvent { generation, event }) {
        tracing::debug!(%error, "Could not forward daemon event");
    }
}
