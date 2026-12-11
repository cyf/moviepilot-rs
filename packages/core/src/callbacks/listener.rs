//! Replace listeners transactionally; callbacks never share the daemon's control socket.
use super::{config::CallbackConfig, http};
use crate::{service::lock, AppError, Engine, Result};
use std::{
    future::Future,
    io,
    net::SocketAddr,
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::{TcpListener, TcpStream},
    sync::{oneshot, OwnedSemaphorePermit, Semaphore},
    task::JoinHandle,
    time::Sleep,
};

// Bound sockets as well as request handlers: incomplete headers and slow peers
// must not consume unbounded tasks on an explicitly exposed LAN endpoint.
struct BoundedListener {
    listener: TcpListener,
    connections: Arc<Semaphore>,
}

struct Connection {
    stream: TcpStream,
    _permit: OwnedSemaphorePermit,
    deadline: Pin<Box<Sleep>>,
}

impl axum::serve::Listener for BoundedListener {
    type Io = Connection;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Connection, SocketAddr) {
        let permit = self
            .connections
            .clone()
            .acquire_owned()
            .await
            .expect("the connection gate is never closed");
        let (stream, address) = axum::serve::Listener::accept(&mut self.listener).await;
        (
            Connection {
                stream,
                _permit: permit,
                deadline: Box::pin(tokio::time::sleep(Duration::from_secs(30))),
            },
            address,
        )
    }

    fn local_addr(&self) -> io::Result<SocketAddr> {
        self.listener.local_addr()
    }
}

impl Connection {
    fn expired(&mut self, context: &mut Context<'_>) -> bool {
        self.deadline.as_mut().poll(context).is_ready()
    }
}

impl AsyncRead for Connection {
    fn poll_read(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if self.expired(context) {
            return Poll::Ready(Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "The callback connection timed out.",
            )));
        }
        Pin::new(&mut self.stream).poll_read(context, buffer)
    }
}

impl AsyncWrite for Connection {
    fn poll_write(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
        buffer: &[u8],
    ) -> Poll<io::Result<usize>> {
        if self.expired(context) {
            return Poll::Ready(Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "The callback connection timed out.",
            )));
        }
        Pin::new(&mut self.stream).poll_write(context, buffer)
    }

    fn poll_flush(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(context)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(context)
    }
}

#[derive(Default)]
pub(crate) struct Runtime {
    pub(super) stopped: bool,
    pub(super) address: Option<SocketAddr>,
    stop: Option<oneshot::Sender<()>>,
    task: Option<JoinHandle<()>>,
    pub(super) error_code: Option<String>,
}

impl Runtime {
    pub(super) fn is_running(&self) -> bool {
        !self.stopped
            && self.address.is_some()
            && self.task.as_ref().is_some_and(|task| !task.is_finished())
    }

    pub(super) fn matches(&self, config: &CallbackConfig) -> bool {
        self.address.is_some_and(|address| {
            address.port() == config.port && address.ip().to_string() == config.bind_address
        })
    }
}

pub(super) enum Prepared {
    Keep,
    Stop,
    Replace(TcpListener),
}

/// Caller holds callback_config_gate for writing until publication completes.
pub(super) async fn prepare(
    engine: &Arc<Engine>,
    config: &CallbackConfig,
    credential_ready: bool,
) -> Result<Prepared> {
    {
        let runtime = lock(&engine.callback_runtime)?;
        if runtime.stopped || !config.enabled || !credential_ready {
            return Ok(Prepared::Stop);
        }
        if runtime.is_running() && runtime.matches(config) {
            return Ok(Prepared::Keep);
        }
    }
    let address = config
        .bind_address
        .parse::<std::net::IpAddr>()
        .map(|address| SocketAddr::new(address, config.port))
        .map_err(|_| AppError::new("callback_validation", "The saved bind address is invalid."))?;
    if address.port() < 1024
        || address.ip().is_multicast()
        || address.ip() == std::net::IpAddr::V4(std::net::Ipv4Addr::BROADCAST)
    {
        return Err(AppError::new(
            "callback_validation",
            "Choose a local IP address and a port from 1024 to 65535.",
        ));
    }
    let listener = TcpListener::bind(address).await.map_err(|_| {
        AppError::new(
            "callback_bind",
            "Cannot bind the callback address. Check that the address belongs to this computer and the port is available.",
        )
    })?;
    Ok(Prepared::Replace(listener))
}

pub(super) async fn publish(engine: &Arc<Engine>, prepared: Prepared) -> Result<()> {
    let previous = {
        let mut runtime = lock(&engine.callback_runtime)?;
        if matches!(prepared, Prepared::Keep) {
            runtime.error_code = None;
            return Ok(());
        }
        if let Some(stop) = runtime.stop.take() {
            let _ = stop.send(());
        }
        let previous = runtime.task.take();
        runtime.address = None;
        runtime.error_code = None;
        if let Prepared::Replace(listener) = prepared {
            if !runtime.stopped {
                let address = listener.local_addr().map_err(|_| {
                    AppError::new("callback_bind", "The callback socket is unavailable.")
                })?;
                let (stop, receiver) = oneshot::channel();
                let router = http::router(Arc::downgrade(engine), address);
                let task = tokio::spawn(async move {
                    let listener = BoundedListener {
                        listener,
                        connections: Arc::new(Semaphore::new(64)),
                    };
                    if axum::serve(listener, router)
                        .with_graceful_shutdown(async {
                            let _ = receiver.await;
                        })
                        .await
                        .is_err()
                    {
                        tracing::warn!("Media-server callback listener stopped unexpectedly");
                    }
                });
                runtime.address = Some(address);
                runtime.stop = Some(stop);
                runtime.task = Some(task);
            }
        }
        previous
    };
    drain(previous).await;
    Ok(())
}

async fn drain(previous: Option<JoinHandle<()>>) {
    if let Some(mut task) = previous {
        if tokio::time::timeout(Duration::from_secs(3), &mut task)
            .await
            .is_err()
        {
            task.abort();
            let _ = task.await;
        }
    }
}

impl Engine {
    pub async fn start_media_server_callbacks(self: &Arc<Self>) -> Result<super::CallbackStatus> {
        let _configuration = self.callback_config_gate.write().await;
        lock(&self.callback_runtime)?.stopped = false;
        let stored = self.stored_media_server_callbacks()?;
        let credential_ready = self.callback_secret(&stored)?.is_some();
        match prepare(self, &stored.config, credential_ready).await {
            Ok(prepared) => publish(self, prepared).await?,
            Err(error) => lock(&self.callback_runtime)?.error_code = Some(error.code),
        }
        if stored.config.enabled && !credential_ready {
            lock(&self.callback_runtime)?.error_code = Some("callback_credential".into());
        }
        self.media_server_callbacks()
    }

    /// Runtime shutdown preserves the user's opt-in and stable endpoint for the next daemon run.
    pub async fn stop_media_server_callbacks(&self) -> Result<()> {
        let _configuration = self.callback_config_gate.write().await;
        let previous = {
            let mut runtime = lock(&self.callback_runtime)?;
            runtime.stopped = true;
            runtime.address = None;
            runtime.error_code = None;
            if let Some(stop) = runtime.stop.take() {
                let _ = stop.send(());
            }
            runtime.task.take()
        };
        drain(previous).await;
        Ok(())
    }
}

#[cfg(test)]
#[path = "../../tests/unit/callbacks/listener.rs"]
mod tests;
