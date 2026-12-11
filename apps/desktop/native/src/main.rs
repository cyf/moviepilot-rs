#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#[tauri_runtime_cef::cef_entry_point]
fn main() {
    if let Err(error) = run() {
        eprintln!("MoviePilot Desktop could not start: {error}");
        std::process::exit(1);
    }
}

mod backend;
mod site_login;
use backend::Backend;
use moviepilot_core::{
    commands::CommandRequest,
    models::{EngineEvent, Settings},
    remote::RemoteConnectionStatus,
    AppError,
};
use std::{path::PathBuf, sync::Arc};
use tauri::{
    menu::{Menu, MenuItem},
    tray::TrayIconBuilder,
    AppHandle, Emitter, Manager, WebviewWindow,
};
use tauri_plugin_notification::NotificationExt;
use tokio::sync::Mutex;

struct Startup {
    root: PathBuf,
    gate: Mutex<()>,
}

#[tauri::command]
async fn execute(
    window: WebviewWindow,
    app: AppHandle,
    command: CommandRequest,
) -> Result<serde_json::Value, AppError> {
    main_window(&window)?;
    if let Some(backend) = app.try_state::<Arc<Backend>>() {
        return backend.execute(command).await;
    }
    let startup = app.state::<Startup>();
    let _guard = startup.gate.lock().await;
    if let Some(backend) = app.try_state::<Arc<Backend>>() {
        return backend.execute(command).await;
    }
    if !matches!(command, CommandRequest::GetSettings) {
        return Err(AppError::retryable(
            "daemon_start",
            "Start MoviePilot before running commands.",
        ));
    }
    let backend = Backend::connect(startup.root.clone()).await?;
    let settings = backend.settings().await?;
    let remote = backend.remote_connected().await;
    let response = serde_json::to_value(&settings)?;
    finish_startup(&app, backend, &settings, remote)
        .map_err(|error| AppError::new("desktop_start", error.to_string()))?;
    Ok(response)
}

#[tauri::command]
async fn remote_status(
    window: WebviewWindow,
    backend: tauri::State<'_, Arc<Backend>>,
) -> Result<RemoteConnectionStatus, AppError> {
    main_window(&window)?;
    Ok(backend.remote_status().await)
}

#[tauri::command]
async fn connect_remote(
    window: WebviewWindow,
    backend: tauri::State<'_, Arc<Backend>>,
    endpoint: String,
    token: String,
) -> Result<RemoteConnectionStatus, AppError> {
    main_window(&window)?;
    backend.connect_remote(&endpoint, &token).await
}

#[tauri::command]
async fn disconnect_remote(
    window: WebviewWindow,
    backend: tauri::State<'_, Arc<Backend>>,
) -> Result<RemoteConnectionStatus, AppError> {
    main_window(&window)?;
    backend.disconnect_remote().await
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
            remote_status,
            connect_remote,
            disconnect_remote,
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
            app.manage(Startup {
                root,
                gate: Mutex::new(()),
            });
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == "main" && window.try_state::<Arc<Backend>>().is_some() {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .run(tauri::generate_context!())
}

fn finish_startup(
    app: &AppHandle,
    backend: Arc<Backend>,
    settings: &Settings,
    remote: bool,
) -> tauri::Result<()> {
    if let Some(window) = app.get_webview_window("main") {
        window.set_theme(window_theme(&settings.theme))?;
    }
    let chinese = settings.language == "zh-Hans";
    let show = MenuItem::with_id(
        app,
        "show",
        if chinese {
            "打开 MoviePilot"
        } else {
            "Open MoviePilot"
        },
        true,
        None::<&str>,
    )?;
    let quit = MenuItem::with_id(
        app,
        "quit",
        if chinese {
            "退出桌面客户端"
        } else {
            "Quit desktop"
        },
        true,
        None::<&str>,
    )?;
    let start_daemon = MenuItem::with_id(
        app,
        "start_daemon",
        if remote && chinese {
            "重新连接远程服务器"
        } else if remote {
            "Reconnect remote server"
        } else if chinese {
            "启动后台服务"
        } else {
            "Start daemon"
        },
        true,
        None::<&str>,
    )?;
    let stop_daemon = MenuItem::with_id(
        app,
        "stop_daemon",
        if remote && chinese {
            "退出桌面客户端"
        } else if remote {
            "Quit desktop client"
        } else if chinese {
            "停止后台服务并退出"
        } else {
            "Stop daemon and quit"
        },
        true,
        None::<&str>,
    )?;
    let menu = Menu::with_items(app, &[&show, &start_daemon, &quit, &stop_daemon])?;
    let event_backend = backend.clone();
    let handle = app.clone();
    let forward_events = async move {
        let mut cursor = None;
        let mut backoff = 250u64;
        loop {
            match event_backend.events(cursor.as_deref()).await {
                Ok(page) => {
                    backoff = 250;
                    cursor = Some(page.cursor);
                    let mut events = page.events;
                    if page.reset {
                        let _ = handle.emit(
                            "engine-event",
                            EngineEvent {
                                topic: "refresh".into(),
                                message: "Refresh application state".into(),
                            },
                        );
                        events.push(EngineEvent {
                            topic: "settings".into(),
                            message: "Reload daemon preferences".into(),
                        });
                    }
                    for event in events {
                        if event.topic == "settings" {
                            if let Ok(settings) = event_backend.settings().await {
                                let remote = event_backend.remote_connected().await;
                                if let Some(window) = handle.get_webview_window("main") {
                                    let _ = window.set_theme(window_theme(&settings.theme));
                                }
                                let chinese = settings.language == "zh-Hans";
                                let _ = show.set_text(if chinese {
                                    "打开 MoviePilot"
                                } else {
                                    "Open MoviePilot"
                                });
                                let _ = quit.set_text(if chinese {
                                    "退出桌面客户端"
                                } else {
                                    "Quit desktop"
                                });
                                let _ = start_daemon.set_text(if chinese {
                                    if remote {
                                        "重新连接远程服务器"
                                    } else {
                                        "启动后台服务"
                                    }
                                } else {
                                    if remote {
                                        "Reconnect remote server"
                                    } else {
                                        "Start daemon"
                                    }
                                });
                                let _ = stop_daemon.set_text(if chinese {
                                    if remote {
                                        "退出桌面客户端"
                                    } else {
                                        "停止后台服务并退出"
                                    }
                                } else {
                                    if remote {
                                        "Quit desktop client"
                                    } else {
                                        "Stop daemon and quit"
                                    }
                                });
                            }
                        }
                        let _ = handle.emit("engine-event", event);
                    }
                }
                Err(_) => {
                    cursor = None;
                    tokio::time::sleep(std::time::Duration::from_millis(backoff)).await;
                    backoff = (backoff * 2).min(5000);
                    if event_backend.reconnect().await.is_ok() {
                        let _ = handle.emit(
                            "engine-event",
                            EngineEvent {
                                topic: "refresh".into(),
                                message: "Daemon connection restored".into(),
                            },
                        );
                    }
                }
            }
        }
    };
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
    TrayIconBuilder::new()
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
                    if stop && backend.remote_connected().await {
                        handle.exit(0);
                        return;
                    }
                    let result = if stop {
                        backend.stop().await
                    } else {
                        backend.start().await
                    };
                    match result {
                        Ok(()) if stop => handle.exit(0),
                        Ok(()) => {
                            let _ = handle.emit(
                                "engine-event",
                                EngineEvent {
                                    topic: "refresh".into(),
                                    message: "Daemon started".into(),
                                },
                            );
                        }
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
        .build(app)?;
    app.manage(backend);
    tauri::async_runtime::spawn(forward_events);
    tracing::info!("Desktop client connected to daemon");
    Ok(())
}
