//! Typed tarpc service over an interprocess local socket.

use super::{
    DaemonStatus, DesktopNotification, EventPage, InitialAdministrator, Lifecycle, Phase,
    MAX_REQUEST_BYTES, MAX_RESPONSE_BYTES,
};
use crate::{AppError, Engine, Result};
use futures_util::{pin_mut, StreamExt};
use interprocess::local_socket::{
    tokio::{prelude::*, Listener as SocketListener, Stream as SocketStream},
    GenericNamespaced, ListenerOptions, Name, ToNsName,
};
use serde_json::Value;
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};
use tarpc::{
    client,
    context::Context,
    serde_transport,
    server::{BaseChannel, Channel},
    tokio_serde::formats::Json,
    tokio_util::codec::length_delimited::LengthDelimitedCodec,
};
use tokio::sync::{watch, Semaphore};

// JSON framing escapes the nested command/result. Accept the six-byte
// worst-case escape expansion so the application-level 16 MiB limits can be
// reported as structured errors instead of being mistaken for transport loss.
const MAX_RPC_FRAME_BYTES: usize = MAX_RESPONSE_BYTES.saturating_mul(6) + 1024 * 1024;
const MAX_CONNECTIONS: usize = 64;

#[tarpc::service]
pub(super) trait LocalControl {
    async fn execute(command: Value) -> std::result::Result<Value, AppError>;
    async fn status() -> std::result::Result<DaemonStatus, AppError>;
    async fn manage_accounts(
        request: crate::accounts::AccountRequest,
    ) -> std::result::Result<Value, AppError>;
    async fn initialize(
        administrator: InitialAdministrator,
    ) -> std::result::Result<crate::accounts::Account, AppError>;
    async fn stop(instance: String, confirmed: bool)
        -> std::result::Result<DaemonStatus, AppError>;
    async fn events(
        cursor: Option<String>,
        wait_seconds: u32,
    ) -> std::result::Result<EventPage, AppError>;
    async fn next_desktop_notification(
    ) -> std::result::Result<Option<DesktopNotification>, AppError>;
    async fn confirm_desktop_notification(
        id: String,
        shown: bool,
    ) -> std::result::Result<(), AppError>;
}

#[derive(Clone)]
pub(super) struct State {
    pub(super) engine: Arc<Engine>,
    pub(super) accepting: Arc<AtomicBool>,
    pub(super) lifecycle: Lifecycle,
    pub(super) requests: Arc<Semaphore>,
    pub(super) lifecycle_requests: Arc<Semaphore>,
    pub(super) event_requests: Arc<Semaphore>,
}

fn rejected(code: &str, message: &str) -> AppError {
    AppError::new(code, message)
}

pub(super) fn socket_name(raw: &str) -> Result<Name<'static>> {
    let Some(suffix) = raw.strip_prefix("moviepilot-") else {
        return Err(super::unavailable());
    };
    if raw.len() > 96
        || suffix.is_empty()
        || !suffix
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    {
        return Err(super::unavailable());
    }
    raw.to_owned()
        .to_ns_name::<GenericNamespaced>()
        .map(Name::into_owned)
        .map_err(|_| super::unavailable())
}

pub(super) fn listener(name: &Name<'_>) -> Result<SocketListener> {
    let options = ListenerOptions::new().name(name.borrow());
    #[cfg(windows)]
    let options = {
        use interprocess::os::windows::{
            local_socket::ListenerOptionsExt, security_descriptor::SecurityDescriptor,
        };
        use widestring::u16cstr;
        let descriptor = SecurityDescriptor::deserialize(u16cstr!("D:P(A;;GA;;;OW)"))?;
        options.security_descriptor(descriptor)
    };
    options.create_tokio().map_err(AppError::from)
}

#[cfg(unix)]
fn authorize_peer(stream: &SocketStream) -> Result<()> {
    // SAFETY: geteuid has no arguments, returns the effective UID, and cannot fail.
    let uid = unsafe { libc::geteuid() };
    if stream.peer_creds()?.euid() == Some(uid) {
        Ok(())
    } else {
        Err(rejected(
            "control_permissions",
            "The local socket belongs to another account.",
        ))
    }
}

pub(super) async fn connect(name: &Name<'_>) -> Result<LocalControlClient> {
    let stream = SocketStream::connect(name.borrow())
        .await
        .map_err(|_| super::unavailable())?;
    #[cfg(unix)]
    authorize_peer(&stream)?;
    let framed = LengthDelimitedCodec::builder()
        .max_frame_length(MAX_RPC_FRAME_BYTES)
        .new_framed(stream);
    Ok(LocalControlClient::new(
        client::Config::default(),
        serde_transport::new(framed, Json::default()),
    )
    .spawn())
}

pub(super) fn serve(
    listener: SocketListener,
    state: State,
    mut stop: watch::Receiver<bool>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let connections = Arc::new(Semaphore::new(MAX_CONNECTIONS));
        loop {
            tokio::select! {
                changed = stop.changed() => {
                    if changed.is_err() || *stop.borrow() {
                        break;
                    }
                }
                accepted = listener.accept() => {
                    let stream = match accepted {
                        Ok(stream) => stream,
                        Err(_) => {
                            state.accepting.store(false, Ordering::Release);
                            state.lifecycle.event_hub.wake();
                            state.lifecycle.stop_request.send_replace(true);
                            break;
                        }
                    };
                    let Ok(permit) = connections.clone().try_acquire_owned() else {
                        continue;
                    };
                    let state = state.clone();
                    tokio::spawn(async move {
                        let _permit = permit;
                        serve_connection(stream, state).await;
                    });
                }
            }
        }
    })
}

async fn serve_connection(stream: SocketStream, state: State) {
    #[cfg(unix)]
    if authorize_peer(&stream).is_err() {
        return;
    }
    let framed = LengthDelimitedCodec::builder()
        .max_frame_length(MAX_RPC_FRAME_BYTES)
        .new_framed(stream);
    let transport = serde_transport::new(framed, Json::default());
    let requests = BaseChannel::with_defaults(transport).execute(state.serve());
    pin_mut!(requests);
    while let Some(request) = requests.next().await {
        tokio::spawn(request);
    }
}

impl LocalControl for State {
    async fn manage_accounts(
        self,
        _: Context,
        request: crate::accounts::AccountRequest,
    ) -> Result<Value> {
        self.require_ready()?;
        if !self.accepting.load(Ordering::Acquire) {
            return Err(rejected(
                "control_stopped",
                "The local control listener is shutting down.",
            ));
        }
        let _permit = self
            .requests
            .try_acquire()
            .map_err(|_| rejected("control_busy", "Too many local commands are running."))?;
        crate::db::run_blocking(move || {
            crate::accounts::Accounts::new(&self.engine.db).manage(&request)
        })
        .await
    }

    async fn execute(self, _: Context, command: Value) -> std::result::Result<Value, AppError> {
        if !self.accepting.load(Ordering::Acquire) {
            return Err(rejected(
                "control_stopped",
                "The local control listener is shutting down.",
            ));
        }
        self.require_ready()?;
        let encoded = serde_json::to_vec(&command)?;
        if encoded.len() > MAX_REQUEST_BYTES {
            return Err(rejected(
                "control_input_limit",
                "The command exceeds the 16 MiB input limit.",
            ));
        }
        let object = command
            .as_object()
            .ok_or_else(|| rejected("control_arguments", "Provide one JSON command object."))?;
        if object.keys().any(|key| key != "type" && key != "args") {
            return Err(rejected(
                "control_arguments",
                "Only type and args are accepted in a command.",
            ));
        }
        let name = command["type"]
            .as_str()
            .ok_or_else(|| rejected("control_arguments", "A command type is required."))?;
        let args = command
            .get("args")
            .cloned()
            .unwrap_or_else(|| serde_json::json!({}));
        let request = crate::operations::deserialize(name, &args)?;
        let _permit = self
            .requests
            .try_acquire()
            .map_err(|_| rejected("control_busy", "Too many local commands are running."))?;
        let value = self.engine.execute(request).await?;
        if serde_json::to_vec(&value)?.len() > MAX_RESPONSE_BYTES {
            return Err(rejected(
                "control_output_limit",
                "The result exceeds the 16 MiB output limit. Narrow the query or page; check history before repeating an action.",
            ));
        }
        Ok(value)
    }

    async fn status(self, _: Context) -> std::result::Result<DaemonStatus, AppError> {
        Ok(self.lifecycle.status())
    }

    async fn initialize(
        self,
        _: Context,
        administrator: InitialAdministrator,
    ) -> Result<crate::accounts::Account> {
        let _permit = self.lifecycle_requests.try_acquire().map_err(|_| {
            rejected(
                "control_busy",
                "Too many local lifecycle commands are running.",
            )
        })?;
        if !self.accepting.load(Ordering::Acquire)
            || *self.lifecycle.phase.borrow() != Phase::SetupRequired
        {
            return Err(rejected(
                "already_initialized",
                "The initial administrator already exists or setup is unavailable.",
            ));
        }
        let engine = self.engine.clone();
        let phase = self.lifecycle.phase.clone();
        // Continue publishing the state if the caller disconnects during the durable write.
        let account = crate::db::run_blocking(move || {
            let account = crate::accounts::Accounts::new(&engine.db)
                .initialize(&administrator.username, &administrator.password)?;
            phase.send_replace(Phase::Starting);
            Ok(account)
        })
        .await?;
        let mut phase = self.lifecycle.phase.subscribe();
        phase
            .wait_for(|phase| *phase == Phase::Ready)
            .await
            .map_err(|_| {
                rejected(
                    "control_stopped",
                    "The daemon stopped after saving the administrator.",
                )
            })?;
        Ok(account)
    }

    async fn stop(
        self,
        _: Context,
        instance: String,
        confirmed: bool,
    ) -> std::result::Result<DaemonStatus, AppError> {
        self.require_ready()?;
        if instance != self.lifecycle.instance {
            return Err(rejected(
                "daemon_changed",
                "The daemon instance changed. Reload its status before stopping it.",
            ));
        }
        if !confirmed {
            return Err(rejected(
                "daemon_confirmation",
                "Confirm stopping the daemon. Automation will stop until a client starts it again.",
            ));
        }
        let _permit = self.lifecycle_requests.try_acquire().map_err(|_| {
            rejected(
                "control_busy",
                "Too many local lifecycle commands are running.",
            )
        })?;
        self.lifecycle.stop_request.send_replace(true);
        self.accepting.store(false, Ordering::Release);
        self.lifecycle.event_hub.wake();
        Ok(self.lifecycle.status())
    }

    async fn events(
        self,
        _: Context,
        cursor: Option<String>,
        wait_seconds: u32,
    ) -> std::result::Result<EventPage, AppError> {
        self.require_ready()?;
        if wait_seconds > 25 || cursor.as_ref().is_some_and(|cursor| cursor.len() > 128) {
            return Err(rejected(
                "daemon_arguments",
                "Event polling supports a bounded cursor and wait_seconds from 0 to 25.",
            ));
        }
        let _permit = self
            .event_requests
            .try_acquire()
            .map_err(|_| rejected("control_busy", "Too many event polls are running."))?;
        self.lifecycle
            .event_hub
            .poll(cursor.as_deref(), wait_seconds)
            .await
    }
    async fn next_desktop_notification(self, _: Context) -> Result<Option<DesktopNotification>> {
        self.require_ready()?;
        let _permit = self
            .event_requests
            .try_acquire()
            .map_err(|_| rejected("control_busy", "Too many event polls are running."))?;
        self.engine.desktop_notifications.next().await
    }

    async fn confirm_desktop_notification(self, _: Context, id: String, shown: bool) -> Result<()> {
        self.require_ready()?;
        self.engine.desktop_notifications.confirm(&id, shown)
    }
}

impl State {
    fn require_ready(&self) -> Result<()> {
        match *self.lifecycle.phase.borrow() {
            Phase::Ready => Ok(()),
            Phase::SetupRequired => Err(rejected(
                "setup_required",
                "Create the first administrator using mpc init or the local desktop.",
            )),
            Phase::Starting => Err(AppError::retryable(
                "daemon_starting",
                "The daemon is starting its services.",
            )),
        }
    }
}

pub(super) fn deadline(wait_seconds: u32) -> Duration {
    Duration::from_secs(u64::from(wait_seconds).saturating_add(5))
}

#[cfg(test)]
#[path = "../../tests/unit/control/rpc.rs"]
mod tests;
