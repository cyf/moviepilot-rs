use crate::{
    mcp::{bind_address, Stored},
    service::lock,
    Engine, Result,
};
use std::{
    net::SocketAddr,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};
use tokio::{net::TcpListener, sync::oneshot};

pub(crate) async fn refresh_listener(engine: &Arc<Engine>, stored: &Stored) -> Result<()> {
    let credential_ready = crate::accounts::Accounts::new(&engine.db).initialized()?;
    let ready = !lock(&engine.mcp_runtime)?.stopped && stored.config.enabled && credential_ready;
    let previous = {
        let mut runtime = lock(&engine.mcp_runtime)?;
        if ready
            && runtime.port == Some(stored.config.port)
            && runtime
                .task
                .as_ref()
                .is_some_and(|task| !task.is_finished())
        {
            runtime.error_code = None;
            return Ok(());
        }
        if let Some(stop) = runtime.stop.take() {
            let _ = stop.send(());
        }
        let previous = runtime.task.take();
        runtime.port = None;
        runtime.error_code =
            (stored.config.enabled && !credential_ready).then(|| "mcp_credentials".into());
        previous
    };
    if let Some(mut task) = previous {
        if tokio::time::timeout(std::time::Duration::from_secs(3), &mut task)
            .await
            .is_err()
        {
            task.abort();
            let _ = task.await;
        }
    }
    if !ready {
        return Ok(());
    }
    let address = bind_address(&stored.config.bind_address)?;
    let listener = match TcpListener::bind(SocketAddr::new(address, stored.config.port)).await {
        Ok(listener) => listener,
        Err(_) => {
            lock(&engine.mcp_runtime)?.error_code = Some("mcp_bind".into());
            return Ok(());
        }
    };
    // A daemon stop can occur while an earlier configuration refresh was
    // draining a listener or binding this socket. Fence publication under
    // the same lock as shutdown so that refresh cannot reopen admission.
    let mut runtime = lock(&engine.mcp_runtime)?;
    if runtime.stopped {
        return Ok(());
    }
    let (stop, receiver) = oneshot::channel();
    let accepting = Arc::new(AtomicBool::new(true));
    let event_hub =
        crate::control::events::EventHub::new(uuid::Uuid::new_v4().to_string(), accepting.clone());
    let event_worker = tokio::spawn(event_hub.clone().capture(engine.events()));
    let router = super::transport::router(Arc::downgrade(engine), stored.config.port, event_hub);
    let task = tokio::spawn(async move {
        if axum::serve(listener, router)
            .with_graceful_shutdown(async {
                let _ = receiver.await;
            })
            .await
            .is_err()
        {
            tracing::warn!("Server-mode listener stopped unexpectedly");
        }
        accepting.store(false, Ordering::Release);
        event_worker.abort();
    });
    runtime.port = Some(stored.config.port);
    runtime.stop = Some(stop);
    runtime.task = Some(task);
    runtime.error_code = None;
    Ok(())
}

/// Stop runtime admission without changing the user's saved configuration.
pub(crate) async fn stop_listener(engine: &Engine) -> Result<()> {
    let previous = {
        let mut runtime = lock(&engine.mcp_runtime)?;
        runtime.stopped = true;
        runtime.port = None;
        runtime.error_code = None;
        if let Some(stop) = runtime.stop.take() {
            let _ = stop.send(());
        }
        runtime.task.take()
    };
    if let Some(mut task) = previous {
        if tokio::time::timeout(std::time::Duration::from_secs(3), &mut task)
            .await
            .is_err()
        {
            task.abort();
            let _ = task.await;
        }
    }
    Ok(())
}
