use crate::backend::{Active, Backend, Connection};
use std::{sync::Arc, time::Duration};

pub(crate) async fn forward(backend: Arc<Backend>) {
    let mut sessions = backend.subscribe();
    loop {
        let active = sessions.borrow_and_update().clone();
        let Some(Active {
            session,
            connection: Connection::Local(client),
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
                tokio::select! {
                    biased;
                    _ = sessions.changed() => {}
                    () = tokio::time::sleep(Duration::from_secs(1)) => {}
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
    notification.show().is_ok()
}
