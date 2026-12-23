use crate::{mcp::Stored, service::lock, Engine, Result};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use tokio::{net::TcpListener, sync::oneshot};

pub(crate) async fn refresh_listener(engine: &Arc<Engine>, stored: &Stored) -> Result<()> {
    let credential_ready = crate::accounts::Accounts::new(&engine.db).initialized()?;
    let ready = !lock(&engine.mcp_runtime)?.stopped && stored.config.enabled && credential_ready;
    let address = stored.config.socket_address()?;
    let previous = {
        let mut runtime = lock(&engine.mcp_runtime)?;
        if ready
            && runtime.address == Some(address)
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
        runtime.address = None;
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
    let listener = match TcpListener::bind(address).await {
        Ok(listener) => listener,
        Err(_) => {
            lock(&engine.mcp_runtime)?.error_code = Some("mcp_bind".into());
            return Ok(());
        }
    };
    let proxies = super::proxy::trusted_proxies().await;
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
    let router = super::transport::router(Arc::downgrade(engine), address, event_hub);
    let router = router
        .layer(axum::middleware::from_fn_with_state(
            proxies,
            super::proxy::identify,
        ))
        .into_make_service_with_connect_info::<super::proxy::Peer>();
    let task = tokio::spawn(async move {
        if axum::serve(super::listener::BoundedListener::new(listener), router)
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
    runtime.address = Some(address);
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
        runtime.address = None;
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
