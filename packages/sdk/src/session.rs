//! Native MoviePilot SDK: persistent plugin sessions speaking the session protocol.
//!
//! A session plugin runs once per session instead of once per call. The session
//! is a newline-delimited JSON-RPC 2.0 conversation over any readable and
//! writable transport, usually the process' own standard input and output. Both
//! directions carry several requests at the same time, so a plugin can answer a
//! host call while one of its own reverse calls is still running.
//!
//! [`serve_session`] runs the conversation; plugin code implements
//! [`SessionHandler`]. Reserved methods are `$/initialize` (host to plugin,
//! answered with the plugin descriptor), `$/describe`, `$/shutdown` and
//! `$/cancel`. Reverse calls travel over the same connection through
//! [`HostHandle`], which every handler receives in [`CallContext`], and push
//! events arrive as `$/event` notifications delivered to
//! [`SessionHandler::on_event`] and to any [`EventReceiver`] registered with
//! [`serve_session_with_events`].
//!
//! ```no_run
//! use moviepilot_sdk::{
//!     CallContext, RpcError, SessionContext, SessionHandler, UnknownMethodBehaviour,
//! };
//! use serde_json::{json, Value};
//!
//! #[derive(Default)]
//! struct Example;
//!
//! impl SessionHandler for Example {
//!     fn initialize(&self, params: Value) -> Result<Value, RpcError> {
//!         let session = SessionContext::from_params(params)?;
//!         Ok(json!({
//!             "plugin": {"id": session.plugin_id, "name": "Example", "version": "1.0.0"},
//!             "methods": [{"method": "example.echo", "input": {"type": "object"}}],
//!             "events": ["download_completed"]
//!         }))
//!     }
//!
//!     fn call(&self, context: &CallContext) -> Result<Value, RpcError> {
//!         match context.method() {
//!             "example.echo" => Ok(context.params().clone()),
//!             "example.search" => {
//!                 let found = context
//!                     .host()
//!                     .call("search_resources", json!({"query": "Example"}))?;
//!                 Ok(json!({"found": found}))
//!             }
//!             _ => Err(RpcError::method_not_found()),
//!         }
//!     }
//!
//!     fn unknown_method(&self) -> UnknownMethodBehaviour {
//!         UnknownMethodBehaviour::ForwardToCall
//!     }
//!
//!     fn shutdown(&self) {
//!         // Release resources here; returning from `serve_session` ends the process.
//!     }
//! }
//!
//! fn main() -> Result<(), moviepilot_sdk::SessionError> {
//!     moviepilot_sdk::serve_session(Example::default())
//! }
//! ```

use crate::{RpcError, DATA_DIR_ENV};
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::{
    collections::{HashMap, VecDeque},
    fmt,
    io::{self, BufRead, BufReader, Read, Write},
    panic::{self, AssertUnwindSafe},
    sync::{
        atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering},
        mpsc::{self, Receiver, Sender},
        Arc, Condvar, Mutex, RwLock,
    },
    thread,
    time::{Duration, Instant},
};

/// Session protocol version this module serves and requires from the host.
pub const SESSION_PROTOCOL_VERSION: u32 = 1;
/// Longest accepted frame in bytes when the host does not negotiate a smaller limit.
pub const DEFAULT_MAX_FRAME_BYTES: usize = 8 * 1024 * 1024;
/// Worker slots granted when the host does not negotiate a smaller limit.
pub const DEFAULT_CONCURRENT_CALLS: usize = 4;
/// Longest `$/shutdown` waits for in-flight calls before it answers.
pub const DEFAULT_SHUTDOWN_DRAIN_TIMEOUT: Duration = Duration::from_secs(10);
/// Queue depth for `$/event` notifications delivered to [`EventReceiver`].
pub const DEFAULT_EVENT_CAPACITY: usize = 256;
/// Longest an abrupt host disconnect waits for in-flight calls.
const DISCONNECT_DRAIN_TIMEOUT: Duration = Duration::from_secs(5);

/// Environment variable carrying the session protocol version.
pub const SESSION_PROTOCOL_ENV: &str = "MOVIEPILOT_SESSION_PROTOCOL";
/// Environment variable carrying the installation id.
pub const PLUGIN_ID_ENV: &str = "MOVIEPILOT_PLUGIN_ID";
/// Environment variable carrying the instance id.
pub const PLUGIN_INSTANCE_ENV: &str = "MOVIEPILOT_PLUGIN_INSTANCE";

/// Reserved host-to-plugin request that starts the session.
pub const METHOD_INITIALIZE: &str = "$/initialize";
/// Reserved host-to-plugin request for the full descriptor.
pub const METHOD_DESCRIBE: &str = "$/describe";
/// Reserved host-to-plugin request that asks the session to release resources.
pub const METHOD_SHUTDOWN: &str = "$/shutdown";
/// Reserved host-to-plugin request that abandons a running call.
pub const METHOD_CANCEL: &str = "$/cancel";
/// Reserved plugin-to-host reverse call into the engine operation catalog.
pub const METHOD_CALL: &str = "$/call";
/// Reserved plugin-to-host reverse call that queues a user notification.
pub const METHOD_NOTIFY: &str = "$/notify";
/// Reserved plugin-to-host reverse call that emits a plugin-defined event.
pub const METHOD_PUBLISH: &str = "$/publish";
/// Reserved host-to-plugin notification carrying a subscribed push event.
pub const METHOD_EVENT: &str = "$/event";

/// JSON-RPC 2.0 error codes used by a session.
pub mod rpc_codes {
    /// The peer sent a frame that is not one valid JSON document (`-32700`).
    pub const PARSE_ERROR: i32 = -32700;
    /// The frame is not a valid JSON-RPC 2.0 request (`-32600`).
    pub const INVALID_REQUEST: i32 = -32600;
    /// No handler serves the requested method (`-32601`).
    pub const METHOD_NOT_FOUND: i32 = -32601;
    /// The parameters are missing or malformed (`-32602`).
    pub const INVALID_PARAMS: i32 = -32602;
    /// The session or the handler could not complete the request (`-32603`).
    pub const INTERNAL_ERROR: i32 = -32603;
    /// The host refused an unauthorized reverse call (`-32003`).
    pub const UNAUTHORIZED: i32 = -32003;
}

impl RpcError {
    /// `-32700`, the frame is not valid JSON.
    #[must_use]
    pub fn parse_error() -> Self {
        Self::new(rpc_codes::PARSE_ERROR, "Invalid JSON.")
    }

    /// `-32600`, the frame is not a valid JSON-RPC 2.0 request.
    #[must_use]
    pub fn invalid_request() -> Self {
        Self::new(rpc_codes::INVALID_REQUEST, "Invalid JSON-RPC request.")
    }

    /// `-32601`, no handler serves this method.
    #[must_use]
    pub fn method_not_found() -> Self {
        Self::new(rpc_codes::METHOD_NOT_FOUND, "Method not found.")
    }

    /// `-32602`, the parameters are missing or malformed.
    #[must_use]
    pub fn invalid_params() -> Self {
        Self::new(rpc_codes::INVALID_PARAMS, "Invalid params.")
    }

    /// `-32603`, an unexpected internal failure.
    #[must_use]
    pub fn internal() -> Self {
        Self::new(rpc_codes::INTERNAL_ERROR, "Internal error.")
    }

    /// `-32003`, the host denies this operation for the plugin.
    #[must_use]
    pub fn unauthorized() -> Self {
        Self::new(rpc_codes::UNAUTHORIZED, "Unauthorized.")
    }
}

/// Why a session ended, or why it never started.
#[derive(Debug)]
pub enum SessionError {
    /// The transport failed; the payload is the underlying I/O error.
    Io(io::Error),
    /// The host broke the protocol. The session reported a JSON-RPC error with
    /// this code before closing; the code is usually `-32600` or `-32700`.
    Protocol {
        /// JSON-RPC code reported to the host before closing.
        code: i32,
        /// Why the session closed.
        message: String,
    },
    /// The handler refused `$/initialize`, so the session never started.
    HandlerRefused {
        /// Plugin id taken from the `$/initialize` parameters.
        plugin_id: String,
        /// JSON-RPC code returned to the host.
        code: i32,
        /// Handler message.
        message: String,
    },
    /// The host closed the connection while a reverse call was pending.
    HostUnavailable,
}

impl fmt::Display for SessionError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(formatter, "session transport failed: {error}"),
            Self::Protocol { code, message } => {
                write!(formatter, "session protocol error ({code}): {message}")
            }
            Self::HandlerRefused {
                plugin_id,
                code,
                message,
            } => write!(
                formatter,
                "session plugin {plugin_id} refused initialization ({code}): {message}"
            ),
            Self::HostUnavailable => formatter.write_str("the host closed the session"),
        }
    }
}

impl std::error::Error for SessionError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::Protocol { .. } | Self::HandlerRefused { .. } | Self::HostUnavailable => None,
        }
    }
}

impl From<io::Error> for SessionError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<RpcError> for SessionError {
    fn from(error: RpcError) -> Self {
        Self::Protocol {
            code: error.code,
            message: error.message,
        }
    }
}

/// Session settings a plugin author controls before serving.
#[derive(Debug, Clone)]
pub struct SessionConfig {
    /// Hard ceiling for one inbound frame; the negotiated limit may be smaller.
    pub max_frame_bytes: usize,
    /// Longest `$/shutdown` waits for in-flight calls before it answers.
    pub shutdown_drain_timeout: Duration,
    /// Queue depth for `$/event` notifications delivered to an [`EventReceiver`].
    pub event_capacity: usize,
}

impl Default for SessionConfig {
    fn default() -> Self {
        Self {
            max_frame_bytes: DEFAULT_MAX_FRAME_BYTES,
            shutdown_drain_timeout: DEFAULT_SHUTDOWN_DRAIN_TIMEOUT,
            event_capacity: DEFAULT_EVENT_CAPACITY,
        }
    }
}

impl SessionConfig {
    /// Creates a configuration with the protocol defaults.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the inbound frame ceiling; `0` is raised to `1`.
    #[must_use]
    pub fn with_max_frame_bytes(mut self, max_frame_bytes: usize) -> Self {
        self.max_frame_bytes = max_frame_bytes.max(1);
        self
    }

    /// Sets how long `$/shutdown` waits for in-flight calls before it answers.
    #[must_use]
    pub fn with_shutdown_drain_timeout(mut self, shutdown_drain_timeout: Duration) -> Self {
        self.shutdown_drain_timeout = shutdown_drain_timeout;
        self
    }

    /// Sets the push-event queue depth; events above the depth are dropped.
    #[must_use]
    pub fn with_event_capacity(mut self, event_capacity: usize) -> Self {
        self.event_capacity = event_capacity.max(1);
        self
    }

    /// Creates the push-event pair for [`serve_session_with_events`] with this
    /// configuration's queue depth.
    #[must_use]
    pub fn event_channel(&self) -> (EventSender, EventReceiver) {
        event_channel(self.event_capacity)
    }
}

/// How the session answers a host request for a method the descriptor did not name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UnknownMethodBehaviour {
    /// Answer `-32601`. This is the default.
    #[default]
    Reject,
    /// Pass the method to [`SessionHandler::call`] as well, so a handler can
    /// serve methods it did not list. The method must still appear in the
    /// plugin manifest, which is where the host enforces authorization.
    ForwardToCall,
}

/// The session parameters the host sent with `$/initialize`.
#[derive(Debug, Clone)]
pub struct SessionContext {
    /// Negotiated session protocol version; a session only accepts
    /// [`SESSION_PROTOCOL_VERSION`].
    pub session_protocol: u32,
    /// Installation id of this plugin.
    pub plugin_id: String,
    /// Instance id; equal to [`SessionContext::plugin_id`] for the default instance.
    pub instance_id: String,
    /// Interface language, `en` or `zh-Hans`.
    pub language: String,
    /// Saved plugin configuration. Never echo credentials into a response or a log.
    pub configuration: Map<String, Value>,
    /// Engine version reported by the host, when present.
    pub engine_version: Option<String>,
    /// Negotiated limits.
    pub limits: SessionLimits,
}

impl Default for SessionContext {
    fn default() -> Self {
        Self {
            session_protocol: SESSION_PROTOCOL_VERSION,
            plugin_id: String::new(),
            instance_id: String::new(),
            language: "en".into(),
            configuration: Map::new(),
            engine_version: None,
            limits: SessionLimits::default(),
        }
    }
}

impl SessionContext {
    /// Parses `$/initialize` parameters. A malformed envelope becomes `-32602`.
    pub fn from_params(params: Value) -> Result<Self, RpcError> {
        let object = params.as_object().ok_or_else(RpcError::invalid_params)?;
        let text = |name: &str| -> Option<String> {
            object
                .get(name)
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
        };
        let plugin_id = text("plugin_id").ok_or_else(RpcError::invalid_params)?;
        let session_protocol = object
            .get("session_protocol")
            .and_then(Value::as_u64)
            .and_then(|value| u32::try_from(value).ok())
            .ok_or_else(RpcError::invalid_params)?;
        let configuration = match object.get("configuration") {
            None => Map::new(),
            Some(Value::Object(values)) => values.clone(),
            Some(_) => return Err(RpcError::invalid_params()),
        };
        Ok(Self {
            session_protocol,
            instance_id: text("instance_id").unwrap_or_else(|| plugin_id.clone()),
            language: text("language").unwrap_or_else(|| "en".into()),
            configuration,
            engine_version: object
                .get("engine")
                .and_then(|engine| engine.get("version"))
                .and_then(Value::as_str)
                .map(str::to_string),
            plugin_id,
            limits: SessionLimits::from_params(object.get("limits")),
        })
    }

    /// Reads the session environment variables the host set for this process.
    /// All of them are `None` when the plugin is started by hand.
    #[must_use]
    pub fn environment() -> SessionEnvironment {
        SessionEnvironment {
            session_protocol: read_variable(SESSION_PROTOCOL_ENV),
            plugin_id: read_variable(PLUGIN_ID_ENV),
            data_dir: read_variable(DATA_DIR_ENV),
            instance: read_variable(PLUGIN_INSTANCE_ENV),
        }
    }

    /// Reads one declared configuration value with serde's exact type rules.
    /// Missing values are represented as `Ok(None)`; malformed saved values
    /// become an invalid-parameters error instead of being coerced.
    pub fn configuration_value<T: DeserializeOwned>(
        &self,
        key: &str,
    ) -> Result<Option<T>, RpcError> {
        self.configuration
            .get(key)
            .cloned()
            .map(serde_json::from_value)
            .transpose()
            .map_err(|_| RpcError::invalid_params())
    }
}

fn read_variable(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.is_empty())
}

/// Limits the host negotiated for this session.
#[derive(Debug, Clone)]
pub struct SessionLimits {
    /// Largest accepted frame in bytes. The session enforces it when it is
    /// smaller than [`SessionConfig::max_frame_bytes`].
    pub frame_bytes: usize,
    /// Seconds the host allows one call to run. Reported for information; the
    /// host enforces it by cancelling and then killing the process.
    pub call_seconds: Option<u64>,
    /// How many plugin calls may run at the same time. The session never runs
    /// more calls concurrently than this.
    pub concurrent_calls: usize,
}

impl Default for SessionLimits {
    fn default() -> Self {
        Self {
            frame_bytes: DEFAULT_MAX_FRAME_BYTES,
            call_seconds: None,
            concurrent_calls: DEFAULT_CONCURRENT_CALLS,
        }
    }
}

impl SessionLimits {
    fn from_params(limits: Option<&Value>) -> Self {
        let number = |name: &str| -> Option<usize> {
            limits
                .and_then(|value| value.get(name))
                .and_then(Value::as_u64)
                .and_then(|value| usize::try_from(value.max(1)).ok())
        };
        Self {
            frame_bytes: number("frame_bytes").unwrap_or(DEFAULT_MAX_FRAME_BYTES),
            call_seconds: limits
                .and_then(|value| value.get("call_seconds"))
                .and_then(Value::as_u64)
                .filter(|value| *value > 0),
            concurrent_calls: number("concurrent_calls").unwrap_or(DEFAULT_CONCURRENT_CALLS),
        }
    }
}

/// The session process environment; see [`SessionContext::environment`].
#[derive(Debug, Clone, Default)]
pub struct SessionEnvironment {
    /// `MOVIEPILOT_SESSION_PROTOCOL`; `Some("1")` inside a session.
    pub session_protocol: Option<String>,
    /// `MOVIEPILOT_PLUGIN_ID`.
    pub plugin_id: Option<String>,
    /// `MOVIEPILOT_PLUGIN_DATA_DIR`, the plugin's private data directory.
    pub data_dir: Option<String>,
    /// `MOVIEPILOT_PLUGIN_INSTANCE`.
    pub instance: Option<String>,
}

/// One in-flight host request, handed to [`SessionHandler::call`].
#[derive(Clone)]
pub struct CallContext {
    method: String,
    id: Value,
    params: Value,
    host: HostHandle,
    cancelled: Cancellation,
    session: Option<Arc<SessionContext>>,
}

impl CallContext {
    /// The method the host asked for.
    pub fn method(&self) -> &str {
        &self.method
    }

    /// The JSON-RPC request id, echoed back by the session. Useful in logs.
    pub fn request_id(&self) -> &Value {
        &self.id
    }

    /// The call parameters; `Value::Null` when the host sent none.
    pub fn params(&self) -> &Value {
        &self.params
    }

    /// Decodes the call parameters with serde's exact type rules.
    pub fn params_as<T: DeserializeOwned>(&self) -> Result<T, RpcError> {
        serde_json::from_value(self.params.clone()).map_err(|_| RpcError::invalid_params())
    }

    /// The connection back to the host engine; see [`HostHandle`].
    pub fn host(&self) -> &HostHandle {
        &self.host
    }

    /// `true` once the host has sent `$/cancel` for this call. Long-running
    /// handlers should poll this and return early.
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.is_cancelled()
    }

    /// The parsed `$/initialize` parameters, or `None` while `$/initialize`
    /// itself is running.
    pub fn session(&self) -> Option<&SessionContext> {
        self.session.as_deref()
    }
}

impl fmt::Debug for CallContext {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("CallContext")
            .field("method", &self.method)
            .field("request_id", &self.id)
            .field("cancelled", &self.cancelled.is_cancelled())
            .finish_non_exhaustive()
    }
}

/// Receives `$/event` push notifications queued by the session, without ever
/// blocking the session itself.
///
/// A clone shares the same queue, so read events from one thread or use
/// [`SessionHandler::on_event`] instead. Poll [`EventReceiver::try_recv`] when
/// the thread also has other work to do.
#[derive(Clone)]
pub struct EventReceiver {
    queue: Arc<EventQueue>,
}

impl EventReceiver {
    /// Waits for the next `$/event` payload, or returns `None` when the session
    /// closed.
    pub fn recv(&self) -> Option<Value> {
        let mut state = self.queue.state.lock().expect("event queue poisoned");
        loop {
            if let Some(event) = state.pending.pop_front() {
                return Some(event);
            }
            if state.closed {
                return None;
            }
            state = self
                .queue
                .changed
                .wait(state)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
    }

    /// Returns the next queued event without waiting; see [`TryRecvError`].
    pub fn try_recv(&self) -> Result<Value, TryRecvError> {
        let mut state = self.queue.state.lock().expect("event queue poisoned");
        match state.pending.pop_front() {
            Some(event) => Ok(event),
            None if state.closed => Err(TryRecvError::Disconnected),
            None => Err(TryRecvError::Empty),
        }
    }

    /// Events discarded because the queue was full.
    #[must_use]
    pub fn dropped_events(&self) -> usize {
        self.queue.dropped.load(Ordering::Relaxed)
    }

    /// How many events the queue can hold at once.
    #[must_use]
    pub fn capacity(&self) -> usize {
        self.queue.capacity
    }
}

impl fmt::Debug for EventReceiver {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("EventReceiver")
            .field("dropped_events", &self.dropped_events())
            .finish_non_exhaustive()
    }
}

/// Why [`EventReceiver::try_recv`] returned no event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TryRecvError {
    /// The session is open and no event is queued.
    Empty,
    /// The session closed; no further event can arrive.
    Disconnected,
}

/// The plugin side of an [`event_channel`] pair; pass it to
/// [`serve_session_with_events`] to queue push events for an [`EventReceiver`].
///
/// The sender is consumed by the session and closing it disconnects the matching
/// [`EventReceiver`], so it is deliberately not `Clone`.
pub struct EventSender {
    queue: Arc<EventQueue>,
}

impl fmt::Debug for EventSender {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("EventSender")
            .field("capacity", &self.queue.capacity)
            .field(
                "dropped_events",
                &self.queue.dropped.load(Ordering::Relaxed),
            )
            .finish_non_exhaustive()
    }
}

struct EventQueueState {
    pending: VecDeque<Value>,
    closed: bool,
}

struct EventQueue {
    state: Mutex<EventQueueState>,
    changed: Condvar,
    capacity: usize,
    dropped: AtomicUsize,
}

impl EventSender {
    /// Queues one event, discarding the oldest queued event when the queue is
    /// full. Returns `false` when the session already closed the queue.
    fn deliver(&self, event: Value) -> bool {
        {
            let mut state = self.queue.state.lock().expect("event queue poisoned");
            if state.closed {
                return false;
            }
            while state.pending.len() >= self.queue.capacity {
                state.pending.pop_front();
                self.queue.dropped.fetch_add(1, Ordering::Relaxed);
            }
            state.pending.push_back(event);
        }
        self.queue.changed.notify_all();
        true
    }

    /// How many events the queue can hold at once.
    #[must_use]
    pub fn capacity(&self) -> usize {
        self.queue.capacity
    }
}

impl Drop for EventSender {
    fn drop(&mut self) {
        {
            let mut state = self.queue.state.lock().expect("event queue poisoned");
            state.closed = true;
        }
        self.queue.changed.notify_all();
    }
}

/// Creates the bounded push-event pair for [`serve_session_with_events`].
///
/// The queue holds at most `capacity` events. When a new event arrives while the
/// queue is full, the oldest queued event is dropped and the newest is kept, so
/// backpressure never stalls the session or the host. [`EventReceiver`] shares
/// one queue: read it from a single thread, or use
/// [`SessionHandler::on_event`] instead.
#[must_use]
pub fn event_channel(capacity: usize) -> (EventSender, EventReceiver) {
    let queue = Arc::new(EventQueue {
        state: Mutex::new(EventQueueState {
            pending: VecDeque::new(),
            closed: false,
        }),
        changed: Condvar::new(),
        capacity: capacity.max(1),
        dropped: AtomicUsize::new(0),
    });
    (
        EventSender {
            queue: Arc::clone(&queue),
        },
        EventReceiver { queue },
    )
}

/// Calls the host engine over the session connection.
///
/// Reverse calls are answered by the same reader loop that receives host
/// requests, so any number of them can be in flight while handlers run: each
/// call blocks only its own thread, never the session. Handlers normally use
/// [`CallContext::host`]; [`HostHandle::clone_for_background_use`] makes a
/// handle for a plugin-owned thread.
#[derive(Clone)]
pub struct HostHandle {
    shared: Arc<Shared>,
}

impl HostHandle {
    /// Calls an engine operation and waits for its result.
    ///
    /// `operation` names an entry in the engine operation catalog and must be
    /// granted to this plugin; a denied operation returns an error with code
    /// [`rpc_codes::UNAUTHORIZED`]. Errors the host reports keep their code and
    /// message, so a plugin can branch on them.
    ///
    /// # Errors
    ///
    /// Returns the host's JSON-RPC error, or `-32603` when the session closed or
    /// the frame could not be written.
    pub fn call(&self, operation: &str, arguments: Value) -> Result<Value, RpcError> {
        let mut params = Map::new();
        params.insert("operation".into(), json!(operation));
        params.insert("arguments".into(), arguments);
        self.request(METHOD_CALL, Value::Object(params))
    }

    /// Calls an engine operation with a serializable argument and decodes its
    /// result into the requested type.
    ///
    /// This keeps provider wire formats at the plugin boundary while retaining
    /// the same authorization, cancellation and frame limits as [`Self::call`].
    pub fn call_typed<A: Serialize, T: DeserializeOwned>(
        &self,
        operation: &str,
        arguments: A,
    ) -> Result<T, RpcError> {
        let arguments = serde_json::to_value(arguments).map_err(|_| RpcError::invalid_params())?;
        let value = self.call(operation, arguments)?;
        serde_json::from_value(value).map_err(|_| {
            RpcError::new(
                rpc_codes::INTERNAL_ERROR,
                "The host returned an invalid operation result.",
            )
        })
    }

    /// Queues a user notification through the engine notification queue and
    /// waits until the host accepts it.
    ///
    /// # Errors
    ///
    /// See [`HostHandle::call`].
    pub fn notify(&self, title: &str, text: &str) -> Result<(), RpcError> {
        self.notify_on_channel("auto", title, text).map(|_| ())
    }

    /// Queues a user notification on a named channel; `channel` may be `auto`.
    ///
    /// # Errors
    ///
    /// See [`HostHandle::call`].
    pub fn notify_on_channel(
        &self,
        channel: &str,
        title: &str,
        text: &str,
    ) -> Result<Value, RpcError> {
        self.request(
            METHOD_NOTIFY,
            json!({"title": title, "text": text, "channel": channel}),
        )
    }

    /// Emits a plugin-defined event. Delivery is host-controlled and the payload
    /// is never echoed back to the publishing plugin.
    ///
    /// # Errors
    ///
    /// See [`HostHandle::call`].
    pub fn publish(&self, name: &str, data: Value) -> Result<Value, RpcError> {
        self.request(METHOD_PUBLISH, json!({"name": name, "data": data}))
    }

    /// Sends any request over the `$/`-prefixed space and waits for its reply.
    ///
    /// The reserved reverse calls above are usually enough; use this only for
    /// protocol additions the host supports.
    ///
    /// # Errors
    ///
    /// See [`HostHandle::call`].
    pub fn request(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        if !self.is_alive() {
            return Err(host_unavailable());
        }
        let id = self.shared.next_id.fetch_add(1, Ordering::Relaxed);
        let key = id.to_string();
        let (sender, receiver) = mpsc::channel();
        self.shared
            .pending
            .lock()
            .expect("pending reverse calls poisoned")
            .insert(key.clone(), sender);
        let frame = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        if let Err(error) = write_frame(&self.shared.writer, &frame) {
            self.forget(&key);
            return Err(RpcError::new(
                rpc_codes::INTERNAL_ERROR,
                format!("The session could not write the reverse call: {error}"),
            ));
        }
        match receiver.recv() {
            Ok(HostReply::Ok(value)) => Ok(value),
            Ok(HostReply::Err(error)) => Err(error),
            Err(_) => {
                self.forget(&key);
                Err(host_unavailable())
            }
        }
    }

    /// A handle for reverse calls made outside a handler, such as from a
    /// plugin-owned worker thread. Returns `None` once the session closed.
    #[must_use]
    pub fn clone_for_background_use(&self) -> Option<HostHandle> {
        self.is_alive().then(|| self.clone())
    }

    /// `true` while the connection to the host is open.
    #[must_use]
    pub fn is_alive(&self) -> bool {
        self.shared.alive.load(Ordering::Acquire)
    }

    /// The negotiated inbound frame ceiling in bytes.
    #[must_use]
    pub fn max_frame_bytes(&self) -> usize {
        self.shared.frame_limit.load(Ordering::Relaxed).max(1)
    }

    /// The process id, for diagnostics in the plugin's own stderr log.
    #[must_use]
    pub fn process_id(&self) -> u32 {
        std::process::id()
    }

    fn forget(&self, key: &str) {
        self.shared
            .pending
            .lock()
            .expect("pending reverse calls poisoned")
            .remove(key);
    }
}

impl fmt::Debug for HostHandle {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("HostHandle")
            .field("alive", &self.is_alive())
            .field("max_frame_bytes", &self.max_frame_bytes())
            .finish_non_exhaustive()
    }
}

/// Implemented by session plugin code. Implementations must be usable from
/// several threads at once: `$/initialize` runs on the session's dispatcher
/// thread, every host call runs on its own worker thread, and push events run on
/// the dispatcher. All methods take `&self`, so keep mutable state in
/// interior-mutable fields such as `Mutex` or `Arc`.
pub trait SessionHandler: Send + Sync + 'static {
    /// Answers `$/initialize` with the plugin descriptor, or refuses the session.
    ///
    /// The session adds `"session_protocol": 1` to an object descriptor and
    /// requires `"plugin": {"id": ...}`. Use [`SessionContext::from_params`] on
    /// `params` to read the negotiated limits and saved configuration.
    ///
    /// # Errors
    ///
    /// Any error is reported to the host and closes the session; the host marks
    /// the plugin `load_failed`.
    fn initialize(&self, params: Value) -> Result<Value, RpcError>;

    /// Serves one host call. Use [`CallContext::host`] for reverse calls and
    /// [`CallContext::is_cancelled`] to abandon long work.
    ///
    /// # Errors
    ///
    /// The error is returned to the host as this call's JSON-RPC error.
    fn call(&self, context: &CallContext) -> Result<Value, RpcError>;

    /// Releases resources. Called exactly once, on `$/shutdown` or when the host
    /// closes the connection, before the serve function returns. Keep it short:
    /// the host terminates the process after its drain window.
    fn shutdown(&self) {}

    /// Answers `$/describe` with the descriptor plus full JSON Schemas.
    /// `Ok(None)`, the default, answers `-32601` instead.
    ///
    /// # Errors
    ///
    /// The error is returned to the host.
    fn describe(&self) -> Result<Option<Value>, RpcError> {
        Ok(None)
    }

    /// Notified that the host asked to cancel the request with this id. The
    /// session already flags [`CallContext::is_cancelled`]; implement this to
    /// signal worker threads the plugin owns.
    fn cancel(&self, _request_id: &Value) {}

    /// Delivers a `$/event` push notification. This runs on the session's
    /// dispatcher thread, so it must not block; register an [`EventReceiver`]
    /// with [`serve_session_with_events`] to consume events elsewhere. Both may
    /// be used together, and each sink then sees every event.
    fn on_event(&self, _event: &Value) {}

    /// Called once after `$/initialize` succeeded, with a handle for reverse
    /// calls that do not belong to a host request, such as scheduled work.
    fn on_ready(&self, _host: &HostHandle) {}

    /// Controls whether a method missing from the descriptor is rejected or
    /// passed to [`SessionHandler::call`].
    fn unknown_method(&self) -> UnknownMethodBehaviour {
        UnknownMethodBehaviour::default()
    }
}

/// Serves a session over the process standard input and output.
///
/// Returns when the host shuts the session down, closes the connection, or
/// breaks the protocol. [`SessionHandler::shutdown`] runs first in every case;
/// the process is expected to exit once this returns.
///
/// # Errors
///
/// See [`serve_session_with_config`].
pub fn serve_session(handler: impl SessionHandler) -> Result<(), SessionError> {
    serve_session_with_config(handler, SessionConfig::default())
}

/// Serves a session over standard input and output with explicit settings.
///
/// # Errors
///
/// See [`serve_session`].
pub fn serve_session_with_config(
    handler: impl SessionHandler,
    config: SessionConfig,
) -> Result<(), SessionError> {
    // `Stdin`/`Stdout` are the thread-safe handles; the locked guards are not
    // `Send`, so the session takes the handles and guards writes itself.
    serve_session_io(
        handler,
        config,
        Box::new(io::stdin()),
        Box::new(io::stdout()),
    )
}

/// Serves a session over one bidirectional stream, such as a socket.
///
/// The stream is cloned for the reading half, so it must be `Clone` and each
/// half must be usable concurrently; `TcpStream` and Unix socket pairs qualify.
///
/// # Errors
///
/// See [`serve_session`].
pub fn serve_session_stream<S>(handler: impl SessionHandler, stream: S) -> Result<(), SessionError>
where
    S: Read + Write + Clone + Send + 'static,
{
    let reader: Box<dyn Read + Send> = Box::new(stream.clone());
    let writer: Box<dyn Write + Send> = Box::new(stream);
    serve_session_io(handler, SessionConfig::default(), reader, writer)
}

/// Serves a session over an explicit readable and writable transport.
///
/// Useful for an embedded host, an in-memory bridge, and tests. The function
/// blocks and serves until the session ends; the reading half runs on its own
/// thread.
///
/// # Errors
///
/// See [`serve_session`].
pub fn serve_session_io(
    handler: impl SessionHandler,
    config: SessionConfig,
    reader: Box<dyn Read + Send>,
    writer: Box<dyn Write + Send>,
) -> Result<(), SessionError> {
    serve_session_with_events(handler, config, reader, writer, None)
}

/// Serves a session and queues `$/event` notifications for an [`EventReceiver`].
///
/// Pass the [`EventSender`] half of an [`event_channel`] pair here and keep the
/// [`EventReceiver`] half to read events on any thread. `events` is `None` when
/// the plugin consumes events through [`SessionHandler::on_event`] only.
///
/// # Errors
///
/// See [`serve_session`].
pub fn serve_session_with_events(
    handler: impl SessionHandler,
    config: SessionConfig,
    reader: Box<dyn Read + Send>,
    writer: Box<dyn Write + Send>,
    events: Option<EventSender>,
) -> Result<(), SessionError> {
    let handler = Arc::new(handler) as Arc<dyn SessionHandler>;
    let maximum = config.max_frame_bytes.max(1);
    let shared = Arc::new(Shared {
        writer: Mutex::new(writer),
        next_id: AtomicI64::new(1),
        pending: Mutex::new(HashMap::new()),
        alive: AtomicBool::new(true),
        initialized: AtomicBool::new(false),
        frame_limit: AtomicUsize::new(maximum),
        maximum,
    });
    let session = Arc::new(RwLock::new(None::<Arc<SessionContext>>));
    let (inbox, receiver) = mpsc::channel::<Frame>();
    {
        let shared = Arc::clone(&shared);
        let session = Arc::clone(&session);
        thread::Builder::new()
            .name("moviepilot-session-reader".into())
            .spawn(move || read_loop(reader, shared, session, inbox))
    }
    .map_err(SessionError::Io)?;
    let mut dispatcher = Dispatcher::new(handler, shared, session, events, config);
    dispatcher.run(receiver)
}

fn host_unavailable() -> RpcError {
    RpcError::new(rpc_codes::INTERNAL_ERROR, "The host closed the session.")
}

/// Everything the session shares between its threads.
struct Shared {
    writer: Mutex<Box<dyn Write + Send>>,
    next_id: AtomicI64,
    pending: Mutex<HashMap<String, Sender<HostReply>>>,
    alive: AtomicBool,
    initialized: AtomicBool,
    frame_limit: AtomicUsize,
    maximum: usize,
}

enum HostReply {
    Ok(Value),
    Err(RpcError),
}

/// A host request or notification the dispatcher has to act on.
struct Request {
    method: String,
    params: Value,
    id: Option<Value>,
}

enum Frame {
    Request(Request),
    Event {
        params: Value,
        id: Option<Value>,
    },
    /// The reader stopped. `None` means the host closed the connection cleanly.
    Finished(Option<FinishReason>),
}

enum FinishReason {
    Io(io::Error),
    Protocol { code: i32, message: String },
}

/// Cancellation state of one in-flight host request.
#[derive(Clone, Default)]
struct Cancellation(Arc<AtomicBool>);

impl Cancellation {
    fn new() -> Self {
        Self(Arc::new(AtomicBool::new(false)))
    }

    fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }

    fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

/// Host requests that can still be cancelled.
struct CancelRegistry {
    entries: Mutex<HashMap<String, Cancellation>>,
}

impl CancelRegistry {
    fn register(&self, id: &Value) -> Cancellation {
        let cancellation = Cancellation::new();
        self.entries
            .lock()
            .expect("cancel registry poisoned")
            .insert(id_key(id), cancellation.clone());
        cancellation
    }

    fn cancel(&self, id: &Value) -> bool {
        let found = self
            .entries
            .lock()
            .expect("cancel registry poisoned")
            .get(&id_key(id))
            .cloned();
        match found {
            Some(cancellation) => {
                cancellation.cancel();
                true
            }
            None => false,
        }
    }

    fn forget(&self, id: &Value) {
        self.entries
            .lock()
            .expect("cancel registry poisoned")
            .remove(&id_key(id));
    }
}

fn id_key(id: &Value) -> String {
    id.to_string()
}

/// Counting semaphore for the negotiated `concurrent_calls` worker slots.
struct Semaphore {
    state: Mutex<SemaphoreState>,
    available: Condvar,
}

struct SemaphoreState {
    permits: usize,
    closed: bool,
}

struct Permit {
    slots: Option<Arc<Semaphore>>,
}

impl Semaphore {
    fn new(permits: usize) -> Self {
        Self {
            state: Mutex::new(SemaphoreState {
                permits: permits.max(1),
                closed: false,
            }),
            available: Condvar::new(),
        }
    }

    fn acquire(self: &Arc<Self>) -> Option<Permit> {
        let mut state = self.state.lock().expect("session semaphore poisoned");
        loop {
            if state.closed {
                return None;
            }
            if state.permits > 0 {
                state.permits -= 1;
                return Some(Permit {
                    slots: Some(Arc::clone(self)),
                });
            }
            state = self
                .available
                .wait(state)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
    }

    fn close(&self) {
        {
            let mut state = self.state.lock().expect("session semaphore poisoned");
            state.closed = true;
        }
        self.available.notify_all();
    }

    fn release(&self) {
        {
            let mut state = self.state.lock().expect("session semaphore poisoned");
            state.permits += 1;
        }
        self.available.notify_all();
    }
}

impl Drop for Permit {
    fn drop(&mut self) {
        if let Some(slots) = self.slots.take() {
            slots.release();
        }
    }
}

/// In-flight call tracking, so shutdown can wait for the calls it started.
struct Workers {
    running: AtomicUsize,
    idle: Condvar,
    guard: Mutex<()>,
}

impl Workers {
    fn new() -> Self {
        Self {
            running: AtomicUsize::new(0),
            idle: Condvar::new(),
            guard: Mutex::new(()),
        }
    }

    fn started(&self) {
        self.running.fetch_add(1, Ordering::AcqRel);
    }

    fn finished(&self) {
        if self.running.fetch_sub(1, Ordering::AcqRel) == 1 {
            let _guard = self.guard.lock().expect("worker tracker poisoned");
            self.idle.notify_all();
        }
    }

    fn wait_idle(&self, timeout: Duration) {
        let deadline = Instant::now() + timeout;
        let mut guard = self.guard.lock().expect("worker tracker poisoned");
        while self.running.load(Ordering::Acquire) > 0 {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return;
            }
            guard = self
                .idle
                .wait_timeout(guard, remaining)
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .0;
        }
    }
}

/// Writes one frame plus its newline under the transport lock.
fn write_frame(writer: &Mutex<Box<dyn Write + Send>>, frame: &Value) -> io::Result<()> {
    let mut bytes = serde_json::to_vec(frame)?;
    bytes.push(b'\n');
    let mut writer = writer.lock().expect("session writer poisoned");
    writer.write_all(&bytes)?;
    writer.flush()
}

/// Writes one JSON-RPC 2.0 response for `id`.
fn write_reply(
    writer: &Mutex<Box<dyn Write + Send>>,
    id: &Value,
    result: Result<Value, RpcError>,
) -> io::Result<()> {
    let frame = match result {
        Ok(value) => json!({"jsonrpc": "2.0", "id": id, "result": value}),
        Err(error) => json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": {"code": error.code, "message": error.message},
        }),
    };
    write_frame(writer, &frame)
}

enum LineRead {
    Line,
    Eof,
    Over,
    Failed(io::Error),
}

/// Reads one newline-delimited frame, refusing more than `limit` payload bytes.
fn read_line(
    reader: &mut BufReader<Box<dyn Read + Send>>,
    buffer: &mut Vec<u8>,
    limit: usize,
) -> LineRead {
    loop {
        let outcome = {
            let mut limited = reader.by_ref().take(limit as u64 + 1);
            limited.read_until(b'\n', buffer)
        };
        match outcome {
            Ok(0) => return LineRead::Eof,
            Ok(_) => {
                if matches!(buffer.last(), Some(b'\n')) {
                    buffer.pop();
                    if matches!(buffer.last(), Some(b'\r')) {
                        buffer.pop();
                    }
                    return LineRead::Line;
                }
                if buffer.len() > limit {
                    return LineRead::Over;
                }
                // The transport ended in the middle of a frame.
                return LineRead::Eof;
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return LineRead::Failed(error),
        }
    }
}

/// Reads frames until the transport closes or breaks the protocol, routing host
/// replies to waiting reverse calls and forwarding requests to the dispatcher.
fn read_loop(
    reader: Box<dyn Read + Send>,
    shared: Arc<Shared>,
    session: Arc<RwLock<Option<Arc<SessionContext>>>>,
    inbox: Sender<Frame>,
) {
    let mut reader = BufReader::new(reader);
    let mut buffer = Vec::new();
    loop {
        if !shared.alive.load(Ordering::Acquire) {
            return;
        }
        buffer.clear();
        let limit = shared
            .frame_limit
            .load(Ordering::Relaxed)
            .clamp(1, shared.maximum);
        match read_line(&mut reader, &mut buffer, limit) {
            LineRead::Eof => {
                let _ = inbox.send(Frame::Finished(None));
                return;
            }
            LineRead::Failed(error) => {
                let _ = inbox.send(Frame::Finished(Some(FinishReason::Io(error))));
                return;
            }
            LineRead::Over => {
                let message = format!("Frame exceeds the negotiated limit of {limit} bytes.");
                let _ = write_reply(
                    &shared.writer,
                    &Value::Null,
                    Err(RpcError::new(rpc_codes::INVALID_REQUEST, message.clone())),
                );
                let _ = inbox.send(Frame::Finished(Some(FinishReason::Protocol {
                    code: rpc_codes::INVALID_REQUEST,
                    message,
                })));
                return;
            }
            LineRead::Line => {}
        }
        if buffer.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let parsed: Value = match serde_json::from_slice(&buffer) {
            Ok(value) => value,
            Err(_) => {
                let message = "Frame is not valid JSON.".to_string();
                let _ = write_reply(
                    &shared.writer,
                    &Value::Null,
                    Err(RpcError::new(rpc_codes::PARSE_ERROR, message.clone())),
                );
                let _ = inbox.send(Frame::Finished(Some(FinishReason::Protocol {
                    code: rpc_codes::PARSE_ERROR,
                    message,
                })));
                return;
            }
        };
        let Some(object) = parsed.as_object() else {
            let message = "Frame is not a JSON object.".to_string();
            let _ = write_reply(
                &shared.writer,
                &Value::Null,
                Err(RpcError::new(rpc_codes::INVALID_REQUEST, message.clone())),
            );
            let _ = inbox.send(Frame::Finished(Some(FinishReason::Protocol {
                code: rpc_codes::INVALID_REQUEST,
                message,
            })));
            return;
        };
        if object.get("method").is_none() {
            if object.get("result").is_some() || object.get("error").is_some() {
                route_reply(&shared, &parsed);
            } else {
                let message = "Frame is neither a request nor a response.".to_string();
                let _ = write_reply(
                    &shared.writer,
                    &Value::Null,
                    Err(RpcError::new(rpc_codes::INVALID_REQUEST, message.clone())),
                );
                let _ = inbox.send(Frame::Finished(Some(FinishReason::Protocol {
                    code: rpc_codes::INVALID_REQUEST,
                    message,
                })));
            }
            continue;
        }
        let Some(method) = object.get("method").and_then(Value::as_str) else {
            continue;
        };
        let valid = object
            .get("jsonrpc")
            .map(|value| value.as_str() == Some("2.0"))
            .unwrap_or(false);
        let id = object
            .get("id")
            .filter(|id| id.is_number() || id.is_string())
            .cloned();
        if !valid || method.is_empty() {
            let error = RpcError::invalid_request();
            if let Some(id) = &id {
                let _ = write_reply(&shared.writer, id, Err(error));
            }
            continue;
        }
        let params = object.get("params").cloned().unwrap_or(Value::Null);
        if method == METHOD_EVENT {
            if inbox.send(Frame::Event { params, id }).is_err() {
                return;
            }
            continue;
        }
        if method == METHOD_INITIALIZE && !shared.initialized.load(Ordering::Acquire) {
            match SessionContext::from_params(params.clone()) {
                Ok(context) => {
                    shared.set_frame_limit(context.limits.frame_bytes);
                    if let Ok(mut guard) = session.write() {
                        *guard = Some(Arc::new(context));
                    }
                }
                Err(error) => {
                    if let Some(id) = &id {
                        let _ = write_reply(
                            &shared.writer,
                            id,
                            Err(RpcError::new(error.code, error.message.clone())),
                        );
                    }
                    let _ = inbox.send(Frame::Finished(Some(FinishReason::Protocol {
                        code: error.code,
                        message: error.message,
                    })));
                    return;
                }
            }
        }
        let frame = Frame::Request(Request {
            method: method.to_string(),
            params,
            id,
        });
        if inbox.send(frame).is_err() {
            return;
        }
    }
}

impl Shared {
    fn set_frame_limit(&self, negotiated: usize) {
        self.frame_limit
            .store(negotiated.clamp(1, self.maximum), Ordering::Relaxed);
    }
}
fn route_reply(shared: &Arc<Shared>, parsed: &Value) {
    let Some(id) = parsed.get("id") else { return };
    if !(id.is_number() || id.is_string()) {
        return;
    }
    let pending = shared
        .pending
        .lock()
        .expect("pending reverse calls poisoned")
        .remove(&id_key(id));
    if let Some(sender) = pending {
        let reply = match parsed.get("error") {
            Some(error) => HostReply::Err(host_error(error)),
            None => HostReply::Ok(parsed.get("result").cloned().unwrap_or(Value::Null)),
        };
        let _ = sender.send(reply);
    }
}

/// Keeps the code and message the host reported, so plugins can branch on them.
fn host_error(error: &Value) -> RpcError {
    let code = error
        .get("code")
        .and_then(Value::as_i64)
        .and_then(|code| i32::try_from(code).ok())
        .unwrap_or(rpc_codes::INTERNAL_ERROR);
    let message = error
        .get("message")
        .and_then(Value::as_str)
        .filter(|message| !message.is_empty())
        .unwrap_or("The host refused the reverse call.")
        .to_string();
    RpcError::new(code, message)
}

/// Wakes every pending reverse call with a failure once the session is over.
fn fail_pending(shared: &Arc<Shared>) {
    let pending: Vec<Sender<HostReply>> = shared
        .pending
        .lock()
        .expect("pending reverse calls poisoned")
        .drain()
        .map(|(_, sender)| sender)
        .collect();
    drop(pending);
}

/// Checks the descriptor for a method the host wants to call.
fn declared_method(descriptor: Option<&Value>, method: &str) -> bool {
    descriptor
        .and_then(|descriptor| descriptor.get("methods"))
        .and_then(Value::as_array)
        .is_some_and(|entries| {
            entries.iter().any(|entry| {
                entry
                    .get("method")
                    .and_then(Value::as_str)
                    .is_some_and(|declared| declared == method)
            })
        })
}

/// Requires an object descriptor naming its plugin, and stamps the negotiated
/// session protocol onto it.
fn normalized_descriptor(descriptor: Value, plugin_id: &str) -> Result<Value, String> {
    let Value::Object(mut entries) = descriptor else {
        return Err("The plugin descriptor must be a JSON object.".to_string());
    };
    let named = entries
        .get("plugin")
        .and_then(|plugin| plugin.get("id"))
        .and_then(Value::as_str)
        .is_some_and(|id| !id.is_empty());
    if !named {
        return Err(format!(
            "The plugin descriptor must name its plugin id, expected {plugin_id}."
        ));
    }
    for field in ["methods", "events"] {
        if entries.get(field).is_some_and(|value| !value.is_array()) {
            return Err(format!("The descriptor field {field} must be an array."));
        }
    }
    entries.insert("session_protocol".into(), json!(SESSION_PROTOCOL_VERSION));
    Ok(Value::Object(entries))
}

/// Dispatches host requests to handler workers and answers the reserved methods.
struct Dispatcher {
    handler: Arc<dyn SessionHandler>,
    shared: Arc<Shared>,
    session: Arc<RwLock<Option<Arc<SessionContext>>>>,
    events: Option<EventSender>,
    config: SessionConfig,
    frames: Arc<CancelRegistry>,
    workers: Arc<Workers>,
    host: Option<HostHandle>,
    semaphore: Option<Arc<Semaphore>>,
    descriptor: Option<Value>,
    forward_unknown: bool,
    shutdown_ran: bool,
    stop: bool,
    failure: Option<SessionError>,
    finish: Option<Option<FinishReason>>,
}

impl Dispatcher {
    fn new(
        handler: Arc<dyn SessionHandler>,
        shared: Arc<Shared>,
        session: Arc<RwLock<Option<Arc<SessionContext>>>>,
        events: Option<EventSender>,
        config: SessionConfig,
    ) -> Self {
        Self {
            handler,
            shared,
            session,
            events,
            config,
            frames: Arc::new(CancelRegistry {
                entries: Mutex::new(HashMap::new()),
            }),
            workers: Arc::new(Workers::new()),
            host: None,
            semaphore: None,
            descriptor: None,
            forward_unknown: false,
            shutdown_ran: false,
            stop: false,
            failure: None,
            finish: None,
        }
    }

    fn run(&mut self, receiver: Receiver<Frame>) -> Result<(), SessionError> {
        while let Ok(frame) = receiver.recv() {
            match frame {
                Frame::Finished(reason) => {
                    self.finish = Some(reason);
                    break;
                }
                Frame::Request(request) => self.handle_request(request),
                Frame::Event { params, id } => self.handle_event(params, id),
            }
            if self.stop {
                break;
            }
        }
        if !self.shutdown_ran {
            self.close_session(DISCONNECT_DRAIN_TIMEOUT);
        }
        self.shared.alive.store(false, Ordering::Release);
        fail_pending(&self.shared);
        if let Some(error) = self.failure.take() {
            return Err(error);
        }
        match self.finish.take() {
            None | Some(None) => Ok(()),
            Some(Some(FinishReason::Io(error))) => Err(SessionError::Io(error)),
            Some(Some(FinishReason::Protocol { code, message })) => {
                Err(SessionError::Protocol { code, message })
            }
        }
    }

    fn handle_request(&mut self, request: Request) {
        match request.method.as_str() {
            METHOD_INITIALIZE => self.handle_initialize(request),
            METHOD_DESCRIBE => self.handle_describe(&request),
            METHOD_SHUTDOWN => self.handle_shutdown(&request),
            METHOD_CANCEL => self.handle_cancel(&request),
            _ => self.handle_call(request),
        }
    }

    fn handle_initialize(&mut self, request: Request) {
        if self.host.is_some() {
            let message = "The session is already initialized.".to_string();
            self.respond(
                &request,
                Err(RpcError::new(rpc_codes::INVALID_REQUEST, message.clone())),
            );
            self.failure = Some(SessionError::Protocol {
                code: rpc_codes::INVALID_REQUEST,
                message,
            });
            self.stop = true;
            return;
        }
        let Some(context) = self.session_snapshot() else {
            let message = "The initialize parameters are not usable.".to_string();
            self.respond(
                &request,
                Err(RpcError::new(rpc_codes::INVALID_PARAMS, message.clone())),
            );
            self.failure = Some(SessionError::Protocol {
                code: rpc_codes::INVALID_PARAMS,
                message,
            });
            self.stop = true;
            return;
        };
        if context.session_protocol != SESSION_PROTOCOL_VERSION {
            let message = format!(
                "Unsupported session protocol {}; this SDK serves session protocol {SESSION_PROTOCOL_VERSION}.",
                context.session_protocol
            );
            self.respond(
                &request,
                Err(RpcError::new(rpc_codes::INVALID_REQUEST, message.clone())),
            );
            self.failure = Some(SessionError::Protocol {
                code: rpc_codes::INVALID_REQUEST,
                message,
            });
            self.stop = true;
            return;
        }
        let handler = Arc::clone(&self.handler);
        let params = request.params.clone();
        let outcome = panic::catch_unwind(AssertUnwindSafe(move || handler.initialize(params)));
        match outcome {
            Ok(Ok(descriptor)) => {
                let plugin_id = context.plugin_id.clone();
                match normalized_descriptor(descriptor, &plugin_id) {
                    Ok(descriptor) => {
                        self.descriptor = Some(descriptor.clone());
                        self.respond(&request, Ok(descriptor));
                        self.shared.initialized.store(true, Ordering::Release);
                        self.host = Some(HostHandle {
                            shared: Arc::clone(&self.shared),
                        });
                        self.semaphore =
                            Some(Arc::new(Semaphore::new(context.limits.concurrent_calls)));
                        self.forward_unknown = matches!(
                            self.handler.unknown_method(),
                            UnknownMethodBehaviour::ForwardToCall
                        );
                        let handler = Arc::clone(&self.handler);
                        let host = self.host.clone();
                        if let Some(host) = host {
                            let _ = panic::catch_unwind(AssertUnwindSafe(move || {
                                handler.on_ready(&host);
                            }));
                        }
                    }
                    Err(message) => {
                        self.respond(
                            &request,
                            Err(RpcError::new(rpc_codes::INTERNAL_ERROR, message.clone())),
                        );
                        self.failure = Some(SessionError::Protocol {
                            code: rpc_codes::INTERNAL_ERROR,
                            message,
                        });
                        self.stop = true;
                    }
                }
            }
            Ok(Err(error)) => {
                self.respond(
                    &request,
                    Err(RpcError::new(error.code, error.message.clone())),
                );
                self.failure = Some(SessionError::HandlerRefused {
                    plugin_id: context.plugin_id.clone(),
                    code: error.code,
                    message: error.message,
                });
                self.stop = true;
            }
            Err(_) => {
                let message = "The initialize handler panicked.".to_string();
                self.respond(
                    &request,
                    Err(RpcError::new(rpc_codes::INTERNAL_ERROR, message.clone())),
                );
                self.failure = Some(SessionError::Protocol {
                    code: rpc_codes::INTERNAL_ERROR,
                    message,
                });
                self.stop = true;
            }
        }
    }

    fn handle_describe(&mut self, request: &Request) {
        if self.host.is_none() {
            self.respond(request, Err(RpcError::invalid_request()));
            return;
        }
        let handler = Arc::clone(&self.handler);
        let outcome = panic::catch_unwind(AssertUnwindSafe(move || handler.describe()));
        match outcome {
            Ok(Ok(Some(descriptor))) => self.respond(request, Ok(descriptor)),
            Ok(Ok(None)) => self.respond(
                request,
                Err(RpcError::new(
                    rpc_codes::METHOD_NOT_FOUND,
                    "This plugin does not provide a full description.",
                )),
            ),
            Ok(Err(error)) => self.respond(request, Err(RpcError::new(error.code, error.message))),
            Err(_) => self.respond(
                request,
                Err(RpcError::new(
                    rpc_codes::INTERNAL_ERROR,
                    "The describe handler panicked.",
                )),
            ),
        }
    }

    fn handle_shutdown(&mut self, request: &Request) {
        self.stop = true;
        if let Some(semaphore) = &self.semaphore {
            semaphore.close();
        }
        self.workers.wait_idle(self.config.shutdown_drain_timeout);
        self.close_session(Duration::ZERO);
        self.respond(request, Ok(json!({})));
    }

    fn handle_cancel(&mut self, request: &Request) {
        let request_id = request
            .params
            .get("id")
            .filter(|id| id.is_number() || id.is_string())
            .cloned();
        match request_id {
            Some(request_id) => {
                let known = self.frames.cancel(&request_id);
                let handler = Arc::clone(&self.handler);
                let reported = request_id.clone();
                let _ = panic::catch_unwind(AssertUnwindSafe(move || {
                    handler.cancel(&reported);
                }));
                self.respond(request, Ok(json!({"cancelled": known})));
            }
            None => self.respond(
                request,
                Err(RpcError::new(
                    rpc_codes::INVALID_PARAMS,
                    "Cancel needs the id of a running request.",
                )),
            ),
        }
    }

    fn handle_call(&mut self, request: Request) {
        let Some(host) = self.host.clone() else {
            self.respond(
                &request,
                Err(RpcError::new(
                    rpc_codes::INVALID_REQUEST,
                    "The session is not initialized.",
                )),
            );
            return;
        };
        if self.stop || self.shutdown_ran {
            self.respond(
                &request,
                Err(RpcError::new(
                    rpc_codes::INTERNAL_ERROR,
                    "The session is shutting down.",
                )),
            );
            return;
        }
        if !self.forward_unknown && !declared_method(self.descriptor.as_ref(), &request.method) {
            self.respond(&request, Err(RpcError::method_not_found()));
            return;
        }
        let key_id = request.id.clone().unwrap_or(Value::Null);
        let cancellation = self.frames.register(&key_id);
        let Some(permit) = self.acquire_permit() else {
            self.frames.forget(&key_id);
            self.respond(
                &request,
                Err(RpcError::new(
                    rpc_codes::INTERNAL_ERROR,
                    "The session is shutting down.",
                )),
            );
            return;
        };
        let response_id = request.id.clone();
        let context_session = self.session_snapshot();
        let handler = Arc::clone(&self.handler);
        let shared = Arc::clone(&self.shared);
        let frames = Arc::clone(&self.frames);
        let workers = Arc::clone(&self.workers);
        let worker_key = key_id.clone();
        let worker_response_id = response_id.clone();
        let thread_name = format!("moviepilot-session-{}", request.method);
        self.workers.started();
        let spawned = thread::Builder::new().name(thread_name).spawn(move || {
            let context = CallContext {
                method: request.method,
                id: worker_response_id.clone().unwrap_or(Value::Null),
                params: request.params,
                host,
                cancelled: cancellation,
                session: context_session,
            };
            let outcome = panic::catch_unwind(AssertUnwindSafe(|| handler.call(&context)))
                .unwrap_or_else(|_| Err(RpcError::internal()));
            if let Some(id) = &worker_response_id {
                let _ = write_reply(&shared.writer, id, outcome);
            }
            frames.forget(&worker_key);
            drop(permit);
            workers.finished();
        });
        if let Err(error) = spawned {
            // Dropping the unspawned closure released its permit already.
            self.workers.finished();
            self.frames.forget(&key_id);
            let message = format!("The session could not start a call worker: {error}");
            match response_id {
                Some(id) => {
                    let _ = write_reply(
                        &self.shared.writer,
                        &id,
                        Err(RpcError::new(rpc_codes::INTERNAL_ERROR, message)),
                    );
                }
                None => {
                    self.failure = Some(SessionError::Io(error));
                    self.stop = true;
                }
            }
        }
    }

    fn handle_event(&mut self, params: Value, id: Option<Value>) {
        if let Some(events) = &self.events {
            events.deliver(params.clone());
        }
        let handler = Arc::clone(&self.handler);
        let reported = params;
        let _ = panic::catch_unwind(AssertUnwindSafe(move || handler.on_event(&reported)));
        if let Some(id) = id {
            let _ = write_reply(&self.shared.writer, &id, Ok(json!({})));
        }
    }

    fn acquire_permit(&self) -> Option<Permit> {
        match &self.semaphore {
            Some(semaphore) => Arc::clone(semaphore).acquire(),
            None => Some(Permit { slots: None }),
        }
    }

    /// Stops accepting calls, waits out `drain`, and releases resources once.
    fn close_session(&mut self, drain: Duration) {
        if self.shutdown_ran {
            return;
        }
        self.shutdown_ran = true;
        if let Some(semaphore) = &self.semaphore {
            semaphore.close();
        }
        self.shared.alive.store(false, Ordering::Release);
        fail_pending(&self.shared);
        self.workers.wait_idle(drain);
        let handler = Arc::clone(&self.handler);
        let _ = panic::catch_unwind(AssertUnwindSafe(move || handler.shutdown()));
    }

    fn session_snapshot(&self) -> Option<Arc<SessionContext>> {
        self.session
            .read()
            .ok()
            .and_then(|guard| guard.as_ref().cloned())
    }

    fn respond(&self, request: &Request, result: Result<Value, RpcError>) {
        if let Some(id) = &request.id {
            let _ = write_reply(&self.shared.writer, id, result);
        }
    }
}

#[cfg(test)]
#[path = "../tests/unit/session.rs"]
mod tests;
