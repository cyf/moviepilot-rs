use crate::backend::{Active, Backend};
use std::{sync::Arc, time::Duration};

pub(crate) async fn forward(backend: Arc<Backend>) {
    let mut sessions = backend.subscribe();
    loop {
        let active = sessions.borrow_and_update().clone();
        let Some(Active {
            session,
            connection: client,
        }) = active
        else {
            if sessions.changed().await.is_err() {
                return;
            }
            continue;
        };
        let notification = tokio::select! {
            biased;
            _ = sessions.changed() => continue,
            result = client.next_desktop_notification() => result,
        };
        let notification = match notification {
            Ok(Some(notification)) => notification,
            Ok(None) => continue,
            Err(error) => {
                tracing::debug!(code = %error.code, "Desktop notification polling paused");
                let delay = match error.code.as_str() {
                    "forbidden" | "remote_authentication" | "remote_response" => 60,
                    _ => 2,
                };
                tokio::select! {
                    biased;
                    _ = sessions.changed() => {}
                    () = tokio::time::sleep(Duration::from_secs(delay)) => {}
                }
                continue;
            }
        };
        let shown = if backend.current(session.generation).is_ok() {
            show(notification.body).await
        } else {
            false
        };
        if let Err(error) = client
            .confirm_desktop_notification(notification.id, shown)
            .await
        {
            tracing::debug!(code = %error.code, "Desktop notification confirmation failed");
        }
    }
}

pub(crate) async fn show(body: String) -> bool {
    match tokio::task::spawn_blocking(move || show_native(&body)).await {
        Ok(shown) => shown,
        Err(error) => {
            tracing::warn!(%error, "Desktop notification task failed");
            false
        }
    }
}

fn show_native(body: &str) -> bool {
    #[cfg(windows)]
    if let Err(error) = windows_notifications() {
        tracing::warn!(%error, "Windows notifications unavailable");
        return false;
    }
    #[cfg(target_os = "macos")]
    {
        static APPLICATION: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if !APPLICATION.get_or_init(|| {
            notify_rust::set_application(moviepilot_runtime::APPLICATION_ID).is_ok()
        }) {
            return false;
        }
    }
    let mut notification = notify_rust::Notification::new();
    notification
        .appname("MoviePilot")
        .summary("MoviePilot Desktop")
        .body(body);
    #[cfg(windows)]
    notification.app_id(moviepilot_runtime::APPLICATION_ID);
    match notification.show() {
        Ok(_) => true,
        Err(error) => {
            tracing::warn!(%error, "Desktop notification rejected");
            false
        }
    }
}

#[cfg(windows)]
fn windows_notifications() -> Result<(), Box<dyn std::error::Error>> {
    use moviepilot_runtime::APPLICATION_ID;
    use windows::{
        core::HSTRING,
        Win32::Foundation::ERROR_NOT_FOUND,
        UI::Notifications::{NotificationSetting, ToastNotificationManager},
    };
    use winreg::{enums::HKEY_CURRENT_USER, RegKey};

    // Portable builds have no installer-created Start menu registration.
    let key = format!(r"Software\Classes\AppUserModelId\{APPLICATION_ID}");
    let (identity, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(key)?;
    if identity.get_value::<String, _>("DisplayName").is_err() {
        identity.set_value("DisplayName", &"MoviePilot")?;
    }
    let notifier =
        ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(APPLICATION_ID))?;
    // Windows may not have a per-app setting until the first toast is submitted.
    let setting = match notifier.Setting() {
        Ok(setting) => setting,
        Err(error) if error.code() == ERROR_NOT_FOUND.to_hresult() => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    if setting != NotificationSetting::Enabled {
        return Err(format!("Windows notification setting: {setting:?}").into());
    }
    Ok(())
}
