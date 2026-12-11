//! Host side of the native plugin session protocol.
//!
//! A session plugin is one long-lived process. Calls, push events, cancellation
//! and reverse calls share one newline-delimited JSON-RPC session. Batch
//! packages keep the one-request-per-process path in [`super`].
use crate::{
    models::{PluginLimits, PluginManifest},
    operations, AppError, Result,
};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    future::Future,
    path::Path,
    pin::Pin,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, Command},
    sync::{oneshot, Mutex},
};

pub const SESSION_PROTOCOL_VERSION: u32 = 1;
const FRAME_BYTES: usize = 8 * 1024 * 1024;
const HANDSHAKE_SECONDS: u64 = 30;
const DRAIN_SECONDS: u64 = 10;
const CANCEL_GRACE_SECONDS: u64 = 5;
const STDERR_LINES: usize = 200;

/// Operations a plugin may call back into without an explicit grant.
///
/// This is deliberately narrower than the engine's read-only set, which includes
/// settings, model providers, MCP clients and CookieCloud configuration that
/// plugin code must not read.
pub const DEFAULT_OPERATIONS: &[&str] = &[
    "dashboard",
    "jobs",
    "library",
    "library_inventory",
    "intake_entries",
    "intake_entry",
    "download_history",
    "notifications",
    "subscriptions",
];

/// Named permission profile used by manifests that want the public read-only
/// surface without copying the operation list into their package metadata.
pub const READ_ONLY_PUBLIC_OPERATIONS: &[&str] = DEFAULT_OPERATIONS;

/// Compatibility alias for the default plugin policy. Keeping this as a
/// profile makes manifests self-documenting while preserving the old empty
/// declaration behavior.
pub const PLUGIN_DEFAULT_OPERATIONS: &[&str] = DEFAULT_OPERATIONS;

/// Compatibility-only operations that expose the bounded plugin system
/// configuration store. They are never granted by the default policy.
pub const SYSTEM_CONFIG_OPERATIONS: &[&str] = super::system_config::OPERATIONS;

/// Operations that remain engine-only even when a manifest requests them.
const PROTECTED_OPERATIONS: &[&str] = &[
    "get_settings",
    "model_providers",
    "mcp_clients",
    "mcp_client_tools",
    "mcp_state",
    "cookiecloud",
    "secret_status",
    "downloader_connections",
    "media_server_connections",
    "save_media_server_callbacks",
    "rotate_media_server_callback_token",
    "database_backup_state",
    "database_backups",
];

pub(crate) fn is_protected_operation(name: &str) -> bool {
    PROTECTED_OPERATIONS.contains(&name)
}

pub(crate) fn profile_operations(name: &str) -> Option<&'static [&'static str]> {
    match name {
        "read_only_public" => Some(READ_ONLY_PUBLIC_OPERATIONS),
        "plugin_default" => Some(PLUGIN_DEFAULT_OPERATIONS),
        _ => None,
    }
}

/// A reverse call into application services.
pub type ReverseCaller =
    Arc<dyn Fn(String, Value) -> Pin<Box<dyn Future<Output = Result<Value>> + Send>> + Send + Sync>;

type Pending = Arc<Mutex<HashMap<u64, oneshot::Sender<std::result::Result<Value, (i32, String)>>>>>;

/// The subset of application operations one installation may call back into.
#[derive(Debug, Clone)]
pub struct PluginPolicy {
    allowed: HashSet<String>,
    network: bool,
}

impl PluginPolicy {
    /// Build the policy from the manifest. An empty declaration grants the
    /// default set; explicit names extend it unless they are protected.
    pub fn from_manifest(manifest: &PluginManifest) -> Self {
        let requested = manifest
            .permissions
            .as_ref()
            .map(|permissions| permissions.operations.clone())
            .unwrap_or_default();
        let names = if requested.is_empty() {
            DEFAULT_OPERATIONS
                .iter()
                .map(|name| (*name).to_string())
                .collect()
        } else {
            requested
        };
        let allowed = names
            .into_iter()
            .flat_map(|name| {
                profile_operations(&name)
                    .map(|profile| {
                        profile
                            .iter()
                            .map(|operation| (*operation).to_string())
                            .collect()
                    })
                    .unwrap_or_else(|| vec![name])
            })
            .filter(|name| {
                !PROTECTED_OPERATIONS.contains(&name.as_str())
                    && (operations::find(name).is_some()
                        || SYSTEM_CONFIG_OPERATIONS.contains(&name.as_str()))
            })
            .collect();
        Self {
            allowed,
            network: manifest
                .permissions
                .as_ref()
                .map(|permissions| permissions.network)
                .unwrap_or(true),
        }
    }
    pub fn allows(&self, operation: &str) -> bool {
        // Per-installation storage is scoped to the authenticated session and
        // needs no engine permission.
        super::storage::STORAGE_OPERATIONS.contains(&operation) || self.allowed.contains(operation)
    }
    pub fn network(&self) -> bool {
        self.network
    }
}

/// Configuration for one session, independent of how the process is started.
pub struct SessionConfig {
    pub plugin_id: String,
    pub instance_id: String,
    pub language: String,
    pub configuration: Value,
    pub limits: PluginLimits,
    pub policy: PluginPolicy,
    pub caller: ReverseCaller,
}

/// A live protocol-v2 plugin process.
pub struct Session {
    plugin_id: String,
    writer: Arc<Mutex<ChildStdin>>,
    pending: Pending,
    child: Mutex<Option<Child>>,
    descriptor: Arc<Mutex<Value>>,
    stderr: Arc<Mutex<VecDeque<String>>>,
    next_id: AtomicU64,
    reader: Mutex<Option<tokio::task::JoinHandle<()>>>,
    limits: PluginLimits,
}

impl Session {
    /// Start a session and perform the `$/initialize` handshake.
    ///
    /// `command` is prepared by the caller (native executable or interpreter);
    /// this function owns stdin/stdout wiring, environment and deadlines.
    pub async fn open(
        mut command: Command,
        directory: &Path,
        data_dir: &Path,
        config: SessionConfig,
    ) -> Result<Self> {
        std::fs::create_dir_all(data_dir)?;
        let SessionConfig {
            plugin_id,
            instance_id,
            language,
            configuration,
            limits,
            policy,
            caller,
        } = config;
        command
            .current_dir(directory)
            .env(
                "MOVIEPILOT_SESSION_PROTOCOL",
                SESSION_PROTOCOL_VERSION.to_string(),
            )
            .env("MOVIEPILOT_PLUGIN_ID", &plugin_id)
            .env("MOVIEPILOT_PLUGIN_INSTANCE", &instance_id)
            .env("MOVIEPILOT_PLUGIN_DATA_DIR", data_dir)
            .kill_on_drop(true)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        #[cfg(windows)]
        {
            command.creation_flags(0x08000000);
        }
        let mut child = command.spawn()?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| AppError::new("plugin_io", "Plugin input unavailable."))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| AppError::new("plugin_io", "Plugin output unavailable."))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| AppError::new("plugin_io", "Plugin diagnostics unavailable."))?;
        let writer = Arc::new(Mutex::new(stdin));
        let pending: Pending = Arc::new(Mutex::new(HashMap::new()));
        let descriptor = Arc::new(Mutex::new(Value::Null));
        let diagnostics = Arc::new(Mutex::new(VecDeque::with_capacity(STDERR_LINES)));
        let reader = tokio::spawn(read_loop(stdout, writer.clone(), pending.clone(), caller));
        tokio::spawn(drain_stderr(stderr, diagnostics.clone()));
        let session = Self {
            plugin_id: plugin_id.clone(),
            writer,
            pending,
            child: Mutex::new(Some(child)),
            descriptor,
            stderr: diagnostics,
            next_id: AtomicU64::new(1),
            reader: Mutex::new(Some(reader)),
            limits,
        };
        let hello = session
            .call(
                "$/initialize",
                json!({
                    "session_protocol": SESSION_PROTOCOL_VERSION,
                    "plugin_id": plugin_id,
                    "instance_id": instance_id,
                    "language": language,
                    "configuration": configuration,
                    "engine": {"version": env!("CARGO_PKG_VERSION")},
                    "limits": {
                        "frame_bytes": FRAME_BYTES,
                        "call_seconds": limits.call_seconds,
                        "concurrent_calls": limits.concurrent_calls,
                    },
                    "capabilities": {
                        "operations": policy.allowed.iter().collect::<Vec<_>>(),
                        "network": policy.network(),
                        "filesystem": "data_dir",
                    }
                }),
                Duration::from_secs(HANDSHAKE_SECONDS),
            )
            .await?;
        if hello["session_protocol"].as_u64() != Some(SESSION_PROTOCOL_VERSION as u64) {
            session.stop().await;
            return Err(AppError::new(
                "plugin_protocol",
                "Plugin did not negotiate the session protocol.",
            ));
        }
        *session.descriptor.lock().await = hello;
        Ok(session)
    }
    pub fn descriptor(&self) -> Value {
        // The descriptor is written once during the handshake.
        self.descriptor
            .try_lock()
            .map(|value| value.clone())
            .unwrap_or(Value::Null)
    }
    /// Methods the plugin declared in its handshake descriptor.
    pub fn methods(&self) -> Vec<String> {
        self.descriptor()
            .get("methods")
            .and_then(Value::as_array)
            .map(|methods| {
                methods
                    .iter()
                    .filter_map(|method| method.get("method").and_then(Value::as_str))
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default()
    }
    pub fn diagnostics(&self) -> Vec<String> {
        self.stderr
            .try_lock()
            .map(|lines| lines.iter().cloned().collect())
            .unwrap_or_default()
    }
    /// Send one call and wait up to the manifest deadline.
    pub async fn call(&self, method: &str, params: Value, timeout: Duration) -> Result<Value> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (sender, receiver) = oneshot::channel();
        self.pending.lock().await.insert(id, sender);
        if let Err(error) = self
            .send(&json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": method,
                "params": params,
            }))
            .await
        {
            self.pending.lock().await.remove(&id);
            return Err(error);
        }
        match tokio::time::timeout(timeout, receiver).await {
            Ok(Ok(Ok(value))) => Ok(value),
            Ok(Ok(Err((code, message)))) => Err(AppError::new(
                "plugin_response",
                format!("Plugin call failed ({code}): {message}"),
            )),
            Ok(Err(_)) => Err(AppError::new(
                "plugin_session",
                "Plugin session closed before answering.",
            )),
            Err(_) => {
                self.pending.lock().await.remove(&id);
                let _ = self
                    .send(&json!({"jsonrpc":"2.0","method":"$/cancel","params":{"id":id}}))
                    .await;
                Err(AppError::new(
                    "plugin_timeout",
                    "Plugin exceeded its call deadline.",
                ))
            }
        }
    }
    /// Push one event notification. Delivery is fire-and-forget.
    pub async fn push_event(&self, event: &Value, data: &Value) -> Result<()> {
        self.send(&json!({
            "jsonrpc": "2.0",
            "method": "$/event",
            "params": {"event": event, "data": data},
        }))
        .await
    }
    /// Ask the plugin to release resources, wait for the drain window, then stop it.
    pub async fn shutdown(&self) {
        let _ = self
            .call("$/shutdown", json!({}), Duration::from_secs(DRAIN_SECONDS))
            .await;
        self.stop().await;
    }
    async fn stop(&self) {
        if let Some(reader) = self.reader.lock().await.take() {
            reader.abort();
        }
        if let Some(mut child) = self.child.lock().await.take() {
            let _ =
                tokio::time::timeout(Duration::from_secs(CANCEL_GRACE_SECONDS), child.wait()).await;
            let _ = child.kill().await;
            let _ = child.wait().await;
        }
    }
    async fn send(&self, value: &Value) -> Result<()> {
        let mut bytes = serde_json::to_vec(value)?;
        if bytes.len() > FRAME_BYTES {
            return Err(AppError::new(
                "plugin_input",
                "Plugin frame exceeds the negotiated limit.",
            ));
        }
        bytes.push(b'\n');
        let mut writer = self.writer.lock().await;
        writer.write_all(&bytes).await?;
        writer.flush().await?;
        Ok(())
    }
    pub fn plugin_id(&self) -> &str {
        &self.plugin_id
    }
    pub fn limits(&self) -> PluginLimits {
        self.limits
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Ok(mut child) = self.child.try_lock() {
            if let Some(child) = child.as_mut() {
                let _ = child.start_kill();
            }
        }
    }
}

async fn drain_stderr(stderr: tokio::process::ChildStderr, lines: Arc<Mutex<VecDeque<String>>>) {
    let mut reader = BufReader::new(stderr).lines();
    while let Ok(Some(line)) = reader.next_line().await {
        let mut lines = lines.lock().await;
        if lines.len() == STDERR_LINES {
            lines.pop_front();
        }
        lines.push_back(line);
    }
}

/// Dispatch responses to waiting callers and answer reverse calls. Both
/// directions share the stream, so this task must never block on engine work.
async fn read_loop(
    stdout: tokio::process::ChildStdout,
    writer: Arc<Mutex<ChildStdin>>,
    pending: Pending,
    caller: ReverseCaller,
) {
    let mut reader = BufReader::new(stdout);
    let mut buffer = Vec::new();
    loop {
        buffer.clear();
        match reader.read_until(b'\n', &mut buffer).await {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        if buffer.len() > FRAME_BYTES {
            break;
        }
        let Ok(message) = serde_json::from_slice::<Value>(&buffer) else {
            continue;
        };
        if let Some(method) = message.get("method").and_then(Value::as_str) {
            let id = message.get("id").cloned();
            let params = message.get("params").cloned().unwrap_or(Value::Null);
            let response = match (id.is_some(), method) {
                (false, "$/event") => continue,
                (false, _) => continue,
                (true, "$/call") => {
                    let operation = params
                        .get("operation")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    let arguments = params
                        .get("arguments")
                        .cloned()
                        .unwrap_or_else(|| json!({}));
                    match caller(operation, arguments).await {
                        Ok(value) => json!({"jsonrpc":"2.0","id":id,"result":value}),
                        Err(error) => {
                            let code = if error.code == "plugin_permission" {
                                -32003
                            } else {
                                -32000
                            };
                            json!({"jsonrpc":"2.0","id":id,"error":{
                                "code": code,
                                "message": error.message,
                                "data": {"code": error.code},
                            }})
                        }
                    }
                }
                (true, "$/notify") => match caller("plugin_notify".into(), params).await {
                    Ok(value) => json!({"jsonrpc":"2.0","id":id,"result":value}),
                    Err(error) => json!({"jsonrpc":"2.0","id":id,"error":{
                        "code": -32000,
                        "message": error.message,
                        "data": {"code": error.code},
                    }}),
                },
                (true, "$/publish") => match caller("plugin_publish".into(), params).await {
                    Ok(value) => json!({"jsonrpc":"2.0","id":id,"result":value}),
                    Err(error) => json!({"jsonrpc":"2.0","id":id,"error":{
                        "code": -32000,
                        "message": error.message,
                        "data": {"code": error.code},
                    }}),
                },
                (true, other) => json!({"jsonrpc":"2.0","id":id,"error":{
                    "code": -32601,
                    "message": format!("Unsupported host method: {other}"),
                }}),
            };
            let mut bytes = match serde_json::to_vec(&response) {
                Ok(bytes) => bytes,
                Err(_) => break,
            };
            if bytes.len() > FRAME_BYTES {
                break;
            }
            bytes.push(b'\n');
            let mut writer = writer.lock().await;
            if writer.write_all(&bytes).await.is_err() || writer.flush().await.is_err() {
                break;
            }
            continue;
        }
        if let Some(id) = message.get("id").and_then(Value::as_u64) {
            if let Some(sender) = pending.lock().await.remove(&id) {
                let outcome = match message.get("error") {
                    Some(error) => Err((
                        error.get("code").and_then(Value::as_i64).unwrap_or(-32603) as i32,
                        error
                            .get("message")
                            .and_then(Value::as_str)
                            .unwrap_or("plugin error")
                            .to_string(),
                    )),
                    None => Ok(message.get("result").cloned().unwrap_or(Value::Null)),
                };
                let _ = sender.send(outcome);
            }
        }
    }
}

#[cfg(test)]
#[path = "../../tests/unit/plugins/session.rs"]
mod tests;
