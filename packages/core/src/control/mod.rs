//! Authenticated local control plane shared by the desktop host and `mpc`.
//!
//! A runtime lease is acquired before opening an engine. Clients connect to that
//! engine rather than opening a second database and running startup recovery.
pub(crate) mod events;
mod files;
mod rpc;
mod transport;

use crate::{AppError, Engine, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    fs::File,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
use tokio::{
    net::TcpListener,
    sync::{oneshot, watch, Mutex},
    task::JoinHandle,
};

const DISCOVERY_VERSION: u32 = 4;
const DISCOVERY_FILE: &str = "control.json";
pub const MAX_REQUEST_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_RESPONSE_BYTES: usize = 16 * 1024 * 1024;

struct LeaseInner {
    root: PathBuf,
    _file: File,
    started: AtomicBool,
    service: bool,
}

#[derive(Clone)]
pub struct RuntimeLease(Arc<LeaseInner>);

impl RuntimeLease {
    /// Reserve the profile before `Engine::open` performs restart recovery.
    pub fn acquire(root: &Path) -> Result<Self> {
        Self::acquire_with_mode(root, false)
    }

    pub fn acquire_service(root: &Path) -> Result<Self> {
        Self::acquire_with_mode(root, true)
    }

    fn acquire_with_mode(root: &Path, service: bool) -> Result<Self> {
        std::fs::create_dir_all(root)?;
        let root = root.canonicalize()?;
        let run = files::runtime_directory(&root)?;
        let file = files::open_lease(&run.join("engine.lock"))?;
        file.try_lock().map_err(|_| AppError::new("engine_running", "This profile already has a running daemon. Connect with mpc call, or use mpc daemon stop before starting another host."))?;
        #[cfg(unix)]
        files::set_runtime_permissions(&run, service)?;
        Ok(Self(Arc::new(LeaseInner {
            root,
            _file: file,
            started: AtomicBool::new(false),
            service,
        })))
    }

    pub fn profile(&self) -> &Path {
        &self.0.root
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Discovery {
    version: u32,
    name: String,
    port: u16,
}

#[derive(Clone)]
struct Lifecycle {
    instance: String,
    event_hub: Arc<events::EventHub>,
    stop_request: watch::Sender<bool>,
    phase: watch::Sender<Phase>,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Phase {
    SetupRequired,
    Starting,
    Ready,
}

struct ListenerExit {
    stop_request: watch::Sender<bool>,
    accepting: Arc<AtomicBool>,
    event_hub: Arc<events::EventHub>,
}

impl Drop for ListenerExit {
    fn drop(&mut self) {
        // A terminal listener error, panic or cancellation must wake the host;
        // otherwise its automation would run without an available control API.
        self.accepting.store(false, Ordering::Release);
        self.event_hub.wake();
        self.stop_request.send_replace(true);
    }
}

impl Lifecycle {
    fn status(&self) -> DaemonStatus {
        DaemonStatus {
            state: if *self.stop_request.borrow() {
                "stopping"
            } else {
                match *self.phase.borrow() {
                    Phase::SetupRequired => "setup_required",
                    Phase::Starting => "starting",
                    Phase::Ready => "running",
                }
            }
            .into(),
            pid: std::process::id(),
            version: env!("CARGO_PKG_VERSION").into(),
            instance: self.instance.clone(),
        }
    }
}

impl Discovery {
    fn endpoint(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }
}

/// Publish the address of the loopback webhook listener.
pub(crate) fn webhook_endpoint(profile: &Path, webhook_id: &str) -> Option<String> {
    let path = profile.join("run").join(DISCOVERY_FILE);
    let bytes = files::read_discovery(&path, true).ok()?;
    let discovery: Discovery = serde_json::from_slice(&bytes).ok()?;
    (discovery.version == DISCOVERY_VERSION && discovery.port != 0)
        .then(|| discovery.endpoint(&format!("/webhooks/{webhook_id}")))
}

/// Owns the listener, private endpoint publication, and runtime lease.
pub struct ControlServer {
    stop: Option<oneshot::Sender<()>>,
    task: Option<JoinHandle<()>>,
    rpc_task: Option<JoinHandle<()>>,
    discovery: PathBuf,
    _lease: RuntimeLease,
    accepting: Arc<AtomicBool>,
    stop_request: watch::Receiver<bool>,
    stop_signal: watch::Sender<bool>,
    event_hub: Arc<events::EventHub>,
    event_task: JoinHandle<()>,
    phase: watch::Sender<Phase>,
}

impl ControlServer {
    pub fn mark_ready(&self) {
        self.phase.send_replace(Phase::Ready);
    }

    pub async fn initialized(&self) {
        let mut phase = self.phase.subscribe();
        let _ = phase.wait_for(|phase| *phase != Phase::SetupRequired).await;
    }

    pub async fn stop_requested(&self) {
        let mut receiver = self.stop_request.clone();
        loop {
            if *receiver.borrow_and_update() {
                return;
            }
            if receiver.changed().await.is_err() {
                return;
            }
        }
    }

    pub async fn shutdown(mut self) {
        self.remove_discovery();
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(mut task) = self.task.take() {
            if tokio::time::timeout(Duration::from_secs(3), &mut task)
                .await
                .is_err()
            {
                task.abort();
                let _ = task.await;
            }
        }
        if let Some(mut task) = self.rpc_task.take() {
            if tokio::time::timeout(Duration::from_secs(3), &mut task)
                .await
                .is_err()
            {
                task.abort();
                let _ = task.await;
            }
        }
    }

    fn remove_discovery(&self) {
        self.accepting.store(false, Ordering::Release);
        self.event_hub.wake();
        self.stop_signal.send_replace(true);
        let _ = std::fs::remove_file(&self.discovery);
    }
}

impl Drop for ControlServer {
    fn drop(&mut self) {
        self.remove_discovery();
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(task) = self.task.take() {
            task.abort();
        }
        if let Some(task) = self.rpc_task.take() {
            task.abort();
        }
        self.event_task.abort();
        self._lease.0.started.store(false, Ordering::Release);
    }
}

pub async fn start(engine: Arc<Engine>, lease: &RuntimeLease) -> Result<ControlServer> {
    start_with_phase(engine, lease, Phase::Ready).await
}

pub async fn start_daemon(engine: Arc<Engine>, lease: &RuntimeLease) -> Result<ControlServer> {
    let phase = if crate::accounts::Accounts::new(&engine.db).initialized()? {
        Phase::Starting
    } else {
        Phase::SetupRequired
    };
    start_with_phase(engine, lease, phase).await
}

async fn start_with_phase(
    engine: Arc<Engine>,
    lease: &RuntimeLease,
    phase: Phase,
) -> Result<ControlServer> {
    if engine.root.canonicalize()? != lease.profile() {
        return Err(AppError::new(
            "control_profile",
            "The runtime lease belongs to a different profile.",
        ));
    }
    // Engine services may spawn jobs that outlive their HTTP request or host
    // listener. Keep ownership until the last engine reference is gone.
    {
        let mut engine_lease = crate::service::lock(&engine.runtime_lease)?;
        if engine_lease.is_none() {
            *engine_lease = Some(lease.clone());
        }
    }
    if lease
        .0
        .started
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return Err(AppError::new(
            "control_running",
            "This engine already has a local control listener.",
        ));
    }
    let result = start_inner(engine, lease, phase).await;
    if result.is_err() {
        lease.0.started.store(false, Ordering::Release);
    }
    result
}

async fn start_inner(
    engine: Arc<Engine>,
    lease: &RuntimeLease,
    phase: Phase,
) -> Result<ControlServer> {
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await?;
    let port = listener.local_addr()?.port();
    let accepting = Arc::new(AtomicBool::new(true));
    let instance = uuid::Uuid::new_v4().to_string();
    let event_hub = events::EventHub::new(instance.clone(), accepting.clone());
    let event_receiver = engine.events();
    let (stop_request, stop_receiver) = watch::channel(false);
    let lifecycle = Lifecycle {
        instance,
        event_hub: event_hub.clone(),
        stop_request,
        phase: watch::channel(phase).0,
    };
    let socket_name = format!("moviepilot-{}", uuid::Uuid::new_v4().simple());
    let service = lease.0.service;
    let name = rpc::endpoint(&socket_name, lease.profile(), service)?;
    let rpc_listener = rpc::listener(&name, service)?;
    #[cfg(unix)]
    if service {
        use std::os::unix::fs::PermissionsExt;
        // The service-owned directory already limits access to its group.
        std::fs::set_permissions(
            lease.profile().join("run").join(&socket_name),
            std::fs::Permissions::from_mode(0o660),
        )?;
    }
    let rpc_state = rpc::State {
        engine: engine.clone(),
        accepting: accepting.clone(),
        lifecycle: lifecycle.clone(),
        requests: Arc::new(tokio::sync::Semaphore::new(16)),
        lifecycle_requests: Arc::new(tokio::sync::Semaphore::new(16)),
        event_requests: Arc::new(tokio::sync::Semaphore::new(8)),
        service,
    };
    let listener_exit = ListenerExit {
        stop_request: lifecycle.stop_request.clone(),
        accepting: accepting.clone(),
        event_hub: event_hub.clone(),
    };
    let router = transport::router(
        engine,
        port,
        lease.clone(),
        accepting.clone(),
        lifecycle.phase.subscribe(),
    );
    let discovery = lease.profile().join("run").join(DISCOVERY_FILE);
    files::publish(
        &discovery,
        &serde_json::to_vec(&Discovery {
            version: DISCOVERY_VERSION,
            name: socket_name,
            port,
        })?,
        service,
    )?;
    let (stop, receiver) = oneshot::channel();
    let event_task = tokio::spawn(event_hub.clone().capture(event_receiver));
    let rpc_task = rpc::serve(rpc_listener, rpc_state, stop_receiver.clone(), service);
    let task = tokio::spawn(async move {
        let _exit = listener_exit;
        if axum::serve(listener, router)
            .with_graceful_shutdown(async {
                let _ = receiver.await;
            })
            .await
            .is_err()
        {
            tracing::warn!("Local control listener stopped unexpectedly");
        }
    });
    Ok(ControlServer {
        stop: Some(stop),
        task: Some(task),
        rpc_task: Some(rpc_task),
        discovery,
        _lease: lease.clone(),
        accepting,
        stop_request: stop_receiver,
        stop_signal: lifecycle.stop_request,
        event_hub,
        event_task,
        phase: lifecycle.phase,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DaemonStatus {
    pub state: String,
    pub pid: u32,
    pub version: String,
    pub instance: String,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct InitialAdministrator {
    username: String,
    password: String,
}

impl std::fmt::Debug for InitialAdministrator {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("InitialAdministrator")
    }
}

impl Drop for InitialAdministrator {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.password.zeroize();
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EventPage {
    pub instance: String,
    pub cursor: String,
    pub reset: bool,
    pub events: Vec<crate::models::EngineEvent>,
}

pub use crate::notifications::desktop::DesktopNotification;

/// Inspect an existing runtime lease without creating a profile or opening Fjall.
pub fn is_running(profile: &Path) -> Result<bool> {
    match std::fs::symlink_metadata(profile.join("run").join("engine.lock")) {
        Ok(_) => files::engine_running(profile),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

#[derive(Serialize)]
pub struct Response {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<AppError>,
}

impl Response {
    pub fn from_result(result: Result<Value>) -> Self {
        match result {
            Ok(data) => Self {
                ok: true,
                data: Some(data),
                error: None,
            },
            Err(error) => Self {
                ok: false,
                data: None,
                error: Some(error),
            },
        }
    }
}

/// Local clients never replay an operation after a transport failure.
#[derive(Clone)]
pub struct Client {
    discovery: Discovery,
    profile: PathBuf,
    rpc: Arc<Mutex<Option<rpc::LocalControlClient>>>,
    service: bool,
}

impl Client {
    pub fn profile(&self) -> &Path {
        &self.profile
    }
    pub fn connect(profile: &Path) -> Result<Self> {
        Self::connect_with_mode(profile, false)
    }

    pub fn connect_service(profile: &Path) -> Result<Self> {
        Self::connect_with_mode(profile, true)
    }

    pub fn reconnect(&self) -> Result<Self> {
        Self::connect_with_mode(&self.profile, self.service)
    }

    fn connect_with_mode(profile: &Path, service: bool) -> Result<Self> {
        let path = profile.join("run").join(DISCOVERY_FILE);
        let bytes = if service {
            files::read_discovery(&path, true)?
        } else {
            files::read_discovery(&path, false).map_err(|_| unavailable())?
        };
        if !service && !files::engine_running(profile).map_err(|_| unavailable())? {
            return Err(unavailable());
        }
        let discovery: Discovery = serde_json::from_slice(&bytes).map_err(|_| unavailable())?;
        if discovery.version != DISCOVERY_VERSION
            || discovery.port == 0
            || rpc::endpoint(&discovery.name, profile, service).is_err()
        {
            return Err(unavailable());
        }
        Ok(Self {
            discovery,
            profile: profile.into(),
            rpc: Arc::new(Mutex::new(None)),
            service,
        })
    }

    pub async fn execute(&self, command: &Value) -> Result<Value> {
        self.validate_discovery()?;
        if serde_json::to_vec(command)?.len() > MAX_REQUEST_BYTES {
            return Err(AppError::new(
                "control_input_limit",
                "The command exceeds the 16 MiB input limit.",
            ));
        }
        let client = self.rpc_client().await?;
        let mut context = tarpc::context::current();
        context.deadline = Instant::now() + Duration::from_secs(24 * 60 * 60);
        match client.execute(context, command.clone()).await {
            Ok(Ok(value)) => Ok(value),
            Ok(Err(error)) => Err(error),
            Err(error) => Err(self.rpc_failed(error).await),
        }
    }

    pub async fn status(&self) -> Result<DaemonStatus> {
        self.validate_discovery()?;
        let client = self.rpc_client().await?;
        let mut context = tarpc::context::current();
        context.deadline = Instant::now() + Duration::from_secs(5);
        match client.status(context).await {
            Ok(Ok(status)) => Ok(status),
            Ok(Err(error)) => Err(error),
            Err(error) => Err(self.rpc_failed(error).await),
        }
    }

    pub async fn manage_accounts(&self, request: crate::accounts::AccountRequest) -> Result<Value> {
        self.validate_discovery()?;
        let client = self.rpc_client().await?;
        let mut context = tarpc::context::current();
        context.deadline = Instant::now() + Duration::from_secs(30);
        match client.manage_accounts(context, request).await {
            Ok(result) => result,
            Err(error) => Err(self.rpc_failed(error).await),
        }
    }

    pub async fn initialize(
        &self,
        username: String,
        password: String,
    ) -> Result<crate::accounts::Account> {
        let administrator = InitialAdministrator { username, password };
        self.validate_discovery()?;
        let client = self.rpc_client().await?;
        let mut context = tarpc::context::current();
        context.deadline = Instant::now() + Duration::from_secs(30);
        match client.initialize(context, administrator).await {
            Ok(result) => result,
            Err(error) => Err(self.rpc_failed(error).await),
        }
    }

    pub async fn stop(&self, confirmed: bool) -> Result<DaemonStatus> {
        if self.service {
            return Err(AppError::new(
                "service_managed",
                "Stop the MoviePilot service with the system service manager.",
            ));
        }
        self.validate_discovery()?;
        let status = self.status().await?;
        let client = self.rpc_client().await?;
        let mut context = tarpc::context::current();
        context.deadline = Instant::now() + Duration::from_secs(5);
        match client.stop(context, status.instance, confirmed).await {
            Ok(Ok(status)) => Ok(status),
            Ok(Err(error)) => Err(error),
            Err(error) => Err(self.rpc_failed(error).await),
        }
    }

    pub async fn events(&self, cursor: Option<&str>, wait_seconds: u32) -> Result<EventPage> {
        self.validate_discovery()?;
        let client = self.rpc_client().await?;
        let mut context = tarpc::context::current();
        context.deadline = Instant::now() + rpc::deadline(wait_seconds);
        match client
            .events(context, cursor.map(str::to_owned), wait_seconds)
            .await
        {
            Ok(Ok(page)) => Ok(page),
            Ok(Err(error)) => Err(error),
            Err(error) => Err(self.rpc_failed(error).await),
        }
    }

    pub async fn next_desktop_notification(&self) -> Result<Option<DesktopNotification>> {
        self.validate_discovery()?;
        let client = self.rpc_client().await?;
        let mut context = tarpc::context::current();
        context.deadline =
            Instant::now() + rpc::deadline(crate::notifications::desktop::POLL_SECONDS);
        match client.next_desktop_notification(context).await {
            Ok(result) => result,
            Err(error) => Err(self.rpc_failed(error).await),
        }
    }

    pub async fn confirm_desktop_notification(&self, id: String, shown: bool) -> Result<()> {
        self.validate_discovery()?;
        let client = self.rpc_client().await?;
        let mut context = tarpc::context::current();
        context.deadline = Instant::now() + Duration::from_secs(5);
        match client
            .confirm_desktop_notification(context, id, shown)
            .await
        {
            Ok(result) => result,
            Err(error) => Err(self.rpc_failed(error).await),
        }
    }

    fn validate_discovery(&self) -> Result<()> {
        let current: Discovery = serde_json::from_slice(
            &files::read_discovery(&self.profile.join("run").join(DISCOVERY_FILE), self.service)
                .map_err(|_| unavailable())?,
        )
        .map_err(|_| unavailable())?;
        if !self.service && !files::engine_running(&self.profile).map_err(|_| unavailable())? {
            return Err(unavailable());
        }
        if current.version != DISCOVERY_VERSION
            || current.name != self.discovery.name
            || current.port != self.discovery.port
        {
            return Err(AppError::new(
                "engine_changed",
                "The engine restarted. Reconnect before sending another command.",
            ));
        }
        Ok(())
    }

    async fn rpc_client(&self) -> Result<rpc::LocalControlClient> {
        let mut client = self.rpc.lock().await;
        if let Some(client) = client.as_ref() {
            return Ok(client.clone());
        }
        let name = rpc::endpoint(&self.discovery.name, &self.profile, self.service)?;
        let connected = rpc::connect(&name, &self.profile, self.service).await?;
        *client = Some(connected.clone());
        Ok(connected)
    }

    async fn rpc_failed(&self, error: tarpc::client::RpcError) -> AppError {
        *self.rpc.lock().await = None;
        if matches!(error, tarpc::client::RpcError::DeadlineExceeded) {
            AppError::retryable(
                "daemon_timeout",
                "The daemon did not respond before its lifecycle deadline. Inspect its status and daily log before retrying.",
            )
        } else {
            interrupted()
        }
    }
}

fn unavailable() -> AppError {
    AppError::new("engine_unavailable", "No running daemon was found for this profile. Start it with mpc --profile PATH daemon start.")
}

fn interrupted() -> AppError {
    AppError::new("control_interrupted", "The engine connection ended without a confirmed result. Check jobs and history before repeating an action; it may already have been accepted.")
}

#[cfg(test)]
#[path = "../../tests/unit/control/mod.rs"]
mod tests;
