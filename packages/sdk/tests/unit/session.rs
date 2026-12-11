use super::*;

const TIMEOUT: Duration = Duration::from_secs(10);
const WAIT: Duration = Duration::from_secs(5);
const CANCELLED: i32 = -32800;

/// A bounded N-party rendezvous, so a missing overlap fails the test instead
/// of hanging it.
struct Rendezvous {
    parties: usize,
    state: Mutex<usize>,
    arrived: Condvar,
}

impl Rendezvous {
    fn new(parties: usize) -> Self {
        Self {
            parties,
            state: Mutex::new(0),
            arrived: Condvar::new(),
        }
    }

    fn wait(&self, timeout: Duration) -> bool {
        let mut guard = self.state.lock().expect("rendezvous poisoned");
        *guard += 1;
        self.arrived.notify_all();
        let deadline = Instant::now() + timeout;
        while *guard < self.parties {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                *guard = guard.saturating_sub(1);
                return false;
            }
            guard = self
                .arrived
                .wait_timeout(guard, remaining)
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .0;
        }
        true
    }
}

struct PipeState {
    pending: VecDeque<u8>,
    closed: bool,
}

struct Pipe {
    state: Mutex<PipeState>,
    changed: Condvar,
}

impl Pipe {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(PipeState {
                pending: VecDeque::new(),
                closed: false,
            }),
            changed: Condvar::new(),
        })
    }

    fn close(&self) {
        {
            let mut state = self.state.lock().expect("test pipe poisoned");
            state.closed = true;
        }
        self.changed.notify_all();
    }
}

struct PipeReader(Arc<Pipe>);

impl Read for PipeReader {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let mut state = self.0.state.lock().expect("test pipe poisoned");
        while state.pending.is_empty() && !state.closed {
            state = self
                .0
                .changed
                .wait(state)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
        if state.pending.is_empty() {
            return Ok(0);
        }
        let taken = state.pending.len().min(buffer.len());
        for (index, byte) in state.pending.drain(..taken).enumerate() {
            buffer[index] = byte;
        }
        Ok(taken)
    }
}

struct PipeWriter(Arc<Pipe>);

impl Write for PipeWriter {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        let mut state = self.0.state.lock().expect("test pipe poisoned");
        if state.closed {
            return Err(io::Error::from(io::ErrorKind::BrokenPipe));
        }
        state.pending.extend(buffer.iter().copied());
        self.0.changed.notify_all();
        Ok(buffer.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for PipeWriter {
    fn drop(&mut self) {
        self.0.close();
    }
}

/// A scripted host: answers reverse calls, answers requests out of order,
/// and never blocks longer than `TIMEOUT`.
struct Host {
    next_id: AtomicI64,
    reader: Mutex<PipeReader>,
    writer: Mutex<Option<PipeWriter>>,
    pending_frames: Mutex<VecDeque<Value>>,
    seen: Arc<Mutex<Vec<Value>>>,
    responses: Arc<Mutex<Vec<i64>>>,
    raw: Mutex<Vec<Value>>,
    bytes: Mutex<Vec<u8>>,
}

impl Host {
    fn new() -> (Host, Box<dyn Read + Send>, Box<dyn Write + Send>) {
        let inbound = Pipe::new();
        let outbound = Pipe::new();
        let host = Host {
            next_id: AtomicI64::new(1),
            reader: Mutex::new(PipeReader(Arc::clone(&outbound))),
            writer: Mutex::new(Some(PipeWriter(Arc::clone(&inbound)))),
            pending_frames: Mutex::new(VecDeque::new()),
            seen: Arc::new(Mutex::new(Vec::new())),
            responses: Arc::new(Mutex::new(Vec::new())),
            raw: Mutex::new(Vec::new()),
            bytes: Mutex::new(Vec::new()),
        };
        let reader: Box<dyn Read + Send> = Box::new(PipeReader(inbound));
        let writer: Box<dyn Write + Send> = Box::new(PipeWriter(outbound));
        (host, reader, writer)
    }

    fn send_bytes(&self, bytes: &[u8]) {
        let mut guard = self.writer.lock().expect("host writer poisoned");
        let writer = guard
            .as_mut()
            .expect("the host already closed the plugin input");
        writer.write_all(bytes).expect("the host can write");
        writer.flush().expect("the host can flush");
    }

    fn send(&self, frame: &Value) {
        let mut bytes = serde_json::to_vec(frame).expect("a frame serializes");
        bytes.push(b'\n');
        self.send_bytes(&bytes);
    }

    fn send_raw(&self, text: &str) {
        self.send_bytes(text.as_bytes());
    }

    fn close_stdin(&self) {
        let _ = self.writer.lock().expect("host writer poisoned").take();
    }

    fn send_request(&self, method: &str, params: Value) -> i64 {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        self.send(&json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}));
        id
    }

    fn send_notification(&self, method: &str, params: Value) {
        self.send(&json!({"jsonrpc":"2.0","method":method,"params":params}));
    }

    /// Reads the next frame straight from the plugin, ignoring the buffer.
    /// Reads the next frame from the plugin, keeping any bytes that arrived
    /// with it for the following call.
    fn next_frame(&self) -> Option<Value> {
        let deadline = Instant::now() + TIMEOUT;
        let mut chunk = [0u8; 8192];
        loop {
            let Some(line) = self.take_line() else {
                if Instant::now() > deadline {
                    panic!("timed out waiting for a plugin frame");
                }
                let read = {
                    let mut reader = self.reader.lock().expect("host reader poisoned");
                    reader.read(&mut chunk)
                };
                match read {
                    Ok(0) => return None,
                    Ok(read) => self
                        .bytes
                        .lock()
                        .expect("host byte buffer poisoned")
                        .extend_from_slice(&chunk[..read]),
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                    Err(error) => panic!("the host could not read: {error}"),
                }
                continue;
            };
            if line.iter().all(u8::is_ascii_whitespace) {
                continue;
            }
            let frame: Value = serde_json::from_slice(&line)
                .unwrap_or_else(|error| panic!("the plugin wrote an invalid frame: {error}"));
            self.raw
                .lock()
                .expect("host raw frame log poisoned")
                .push(frame.clone());
            return Some(frame);
        }
    }

    fn take_line(&self) -> Option<Vec<u8>> {
        let mut bytes = self.bytes.lock().expect("host byte buffer poisoned");
        let position = bytes.iter().position(|byte| *byte == b'\n')?;
        Some(bytes.drain(..=position).collect())
    }

    fn raw_frames(&self) -> Vec<Value> {
        self.raw
            .lock()
            .expect("host raw frame log poisoned")
            .clone()
    }

    /// Answers a plugin request; `true` when the frame was not a response.
    fn route(&self, frame: &Value) -> bool {
        let Some(method) = frame.get("method").and_then(Value::as_str) else {
            return false;
        };
        self.seen
            .lock()
            .expect("host seen list poisoned")
            .push(frame.clone());
        let Some(id) = frame.get("id").and_then(Value::as_i64) else {
            return true;
        };
        let reply = match method {
            METHOD_CALL => {
                let operation = frame["params"]["operation"].as_str().unwrap_or_default();
                if operation.starts_with("delete") {
                    json!({"jsonrpc":"2.0","id":id,"error":{"code":rpc_codes::UNAUTHORIZED,"message":"The operation is not granted to this plugin."}})
                } else {
                    json!({"jsonrpc":"2.0","id":id,"result":{"operation":operation,"matched":2}})
                }
            }
            METHOD_NOTIFY | METHOD_PUBLISH => {
                json!({"jsonrpc":"2.0","id":id,"result":{"accepted":true}})
            }
            _ => return true,
        };
        self.send(&reply);
        true
    }

    /// Waits for the response to `wanted`, answering reverse calls on the way
    /// and parking any other response for a later call.
    fn wait_for(&self, wanted: i64) -> Value {
        let mut parked: VecDeque<Value> = std::mem::take(
            &mut *self
                .pending_frames
                .lock()
                .expect("host frame buffer poisoned"),
        );
        let mut scan = parked.len();
        let mut seen: Vec<i64> = Vec::new();
        let deadline = Instant::now() + TIMEOUT;
        let found = loop {
            let fresh = scan == 0;
            let frame = if scan > 0 {
                scan -= 1;
                parked.pop_front()
            } else {
                if Instant::now() > deadline {
                    panic!(
                            "timed out waiting for the response to request {wanted}; this call saw responses {seen:?}, the plugin sent {} frames overall",
                            self.raw_frames().len()
                        );
                }
                self.next_frame()
            };
            let Some(frame) = frame else {
                panic!("the plugin closed before answering request {wanted}");
            };
            if self.route(&frame) {
                continue;
            }
            let is_response = frame.get("result").is_some() || frame.get("error").is_some();
            let Some(id) = frame.get("id").and_then(Value::as_i64) else {
                continue;
            };
            if !is_response {
                continue;
            }
            if fresh {
                seen.push(id);
            }
            if id == wanted {
                break frame;
            }
            parked.push_back(frame);
        };
        self.responses
            .lock()
            .expect("host response order poisoned")
            .extend(seen);
        let mut buffer = self
            .pending_frames
            .lock()
            .expect("host frame buffer poisoned");
        for frame in parked.into_iter().rev() {
            buffer.push_front(frame);
        }
        found
    }

    fn initialize(&self) -> Value {
        self.initialize_with(initialize_params())
    }

    fn initialize_with(&self, params: Value) -> Value {
        let id = self.send_request(METHOD_INITIALIZE, params);
        let frame = self.wait_for(id);
        assert!(frame.get("error").is_none(), "initialize failed: {frame}");
        frame["result"].clone()
    }

    fn call(&self, method: &str, params: Value) -> Value {
        let id = self.send_request(method, params);
        let frame = self.wait_for(id);
        assert!(
            frame.get("error").is_none(),
            "call {method} failed: {}",
            frame["error"]
        );
        frame["result"].clone()
    }

    fn failure(&self, method: &str, params: Value) -> (i64, String) {
        let id = self.send_request(method, params);
        let frame = self.wait_for(id);
        let error = frame
            .get("error")
            .unwrap_or_else(|| panic!("call {method} unexpectedly succeeded: {frame}"));
        (
            error["code"].as_i64().unwrap_or_default(),
            error["message"].as_str().unwrap_or_default().to_string(),
        )
    }

    fn shutdown(&self) -> Value {
        let id = self.send_request(METHOD_SHUTDOWN, Value::Null);
        self.wait_for(id)
    }

    fn answered(&self, method: &str) -> Vec<Value> {
        self.seen
            .lock()
            .expect("host seen list poisoned")
            .iter()
            .filter(|frame| frame.get("method").and_then(Value::as_str) == Some(method))
            .cloned()
            .collect()
    }

    fn response_order(&self) -> Vec<i64> {
        self.responses
            .lock()
            .expect("host response order poisoned")
            .clone()
    }
}

fn initialize_params() -> Value {
    json!({
        "session_protocol": SESSION_PROTOCOL_VERSION,
        "plugin_id": "test-plugin",
        "instance_id": "test-plugin",
        "language": "en",
        "configuration": {"token": "private", "enabled": true},
        "engine": {"version": "0.1.0"},
        "limits": {"frame_bytes": 8 * 1024 * 1024, "call_seconds": 30, "concurrent_calls": 4},
        "capabilities": {"operations": ["plugin_default"], "network": false, "filesystem": "data_dir"}
    })
}

fn descriptor(methods: &[&str]) -> Value {
    json!({
        "plugin": {"id": "test-plugin", "name": "Test Plugin", "version": "1.0.0"},
        "methods": methods
            .iter()
            .map(|method| json!({"method": method, "input": {"type": "object"}, "output": {"type": "object"}}))
            .collect::<Vec<_>>(),
        "events": ["download_completed"],
        "contributions": {"form": false, "page": false, "commands": false, "services": false, "routes": false}
    })
}

#[derive(Clone)]
struct Tracker {
    log: Arc<Mutex<Vec<String>>>,
    events: Arc<Mutex<Vec<Value>>>,
    cancel_ids: Arc<Mutex<Vec<Value>>>,
    shutdowns: Arc<AtomicUsize>,
    in_flight: Arc<AtomicUsize>,
    peak_in_flight: Arc<AtomicUsize>,
}

impl Tracker {
    fn new() -> Self {
        Self {
            log: Arc::new(Mutex::new(Vec::new())),
            events: Arc::new(Mutex::new(Vec::new())),
            cancel_ids: Arc::new(Mutex::new(Vec::new())),
            shutdowns: Arc::new(AtomicUsize::new(0)),
            in_flight: Arc::new(AtomicUsize::new(0)),
            peak_in_flight: Arc::new(AtomicUsize::new(0)),
        }
    }

    fn record(&self, entry: String) {
        self.log.lock().expect("test log poisoned").push(entry);
    }

    fn entries(&self) -> Vec<String> {
        self.log.lock().expect("test log poisoned").clone()
    }

    fn wait_for_entry(&self, wanted: &str) -> bool {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            if self
                .log
                .lock()
                .expect("test log poisoned")
                .iter()
                .any(|entry| entry == wanted)
            {
                return true;
            }
            if Instant::now() > deadline {
                return false;
            }
            thread::sleep(Duration::from_millis(2));
        }
    }

    fn seen_events(&self) -> Vec<Value> {
        self.events.lock().expect("test event log poisoned").clone()
    }

    fn seen_cancellations(&self) -> Vec<Value> {
        self.cancel_ids
            .lock()
            .expect("test cancel log poisoned")
            .clone()
    }

    fn shutdown_count(&self) -> usize {
        self.shutdowns.load(Ordering::Relaxed)
    }

    fn peak(&self) -> usize {
        self.peak_in_flight.load(Ordering::Relaxed)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Reverse {
    None,
    Echo,
    Typed,
    Denied,
    Notify,
}

struct Stub {
    tracker: Tracker,
    descriptor: Value,
    reverse: Reverse,
    barrier: Option<Arc<Rendezvous>>,
    hold_until_cancel: bool,
    sleep: Option<Duration>,
    describe: bool,
    unknown: UnknownMethodBehaviour,
}

impl Stub {
    fn new(methods: &[&str], tracker: &Tracker) -> Self {
        Self {
            tracker: tracker.clone(),
            descriptor: descriptor(methods),
            reverse: Reverse::None,
            barrier: None,
            hold_until_cancel: false,
            sleep: None,
            describe: false,
            unknown: UnknownMethodBehaviour::Reject,
        }
    }

    fn with_reverse(mut self, reverse: Reverse) -> Self {
        self.reverse = reverse;
        self
    }

    /// Makes every call wait until `parties` calls run at the same time, so a
    /// missing overlap fails the test instead of hanging it.
    fn with_barrier(mut self, parties: usize) -> Self {
        self.barrier = Some(Arc::new(Rendezvous::new(parties)));
        self
    }

    fn with_hold(mut self) -> Self {
        self.hold_until_cancel = true;
        self
    }

    fn with_sleep(mut self, sleep: Duration) -> Self {
        self.sleep = Some(sleep);
        self
    }

    fn with_describe(mut self) -> Self {
        self.describe = true;
        self
    }

    fn with_unknown(mut self, unknown: UnknownMethodBehaviour) -> Self {
        self.unknown = unknown;
        self
    }

    fn serve(&self, context: &CallContext) -> Result<Value, RpcError> {
        if self.hold_until_cancel {
            let deadline = Instant::now() + WAIT;
            while !context.is_cancelled() && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(5));
            }
            return if context.is_cancelled() {
                Err(RpcError::new(CANCELLED, "The host cancelled this call."))
            } else {
                Err(RpcError::internal())
            };
        }
        if let Some(barrier) = &self.barrier {
            if !barrier.wait(WAIT) {
                return Err(RpcError::new(
                    rpc_codes::INTERNAL_ERROR,
                    "the peer call never started",
                ));
            }
        }
        if let Some(sleep) = self.sleep {
            thread::sleep(sleep);
        }
        match self.reverse {
            Reverse::None => Ok(json!({
                "method": context.method(),
                "params": context.params(),
                "plugin_id": context.session().map(|session| session.plugin_id.clone())
            })),
            Reverse::Echo => {
                let value = context
                    .host()
                    .call("search_resources", json!({"query": "Example"}))?;
                Ok(json!({"reverse": value, "params": context.params()}))
            }
            Reverse::Typed => {
                #[derive(serde::Deserialize)]
                struct SearchResult {
                    operation: String,
                    matched: u32,
                }
                let value: SearchResult = context
                    .host()
                    .call_typed("search_resources", json!({"query": "Example"}))?;
                Ok(json!({"operation": value.operation, "matched": value.matched}))
            }
            Reverse::Denied => context
                .host()
                .call("delete_everything", Value::Null)
                .map(|value| json!({"unexpected": value})),
            Reverse::Notify => {
                context.host().notify("Cookie expired", "Example site")?;
                Ok(json!({"notified": true}))
            }
        }
    }
}

impl SessionHandler for Stub {
    fn initialize(&self, params: Value) -> Result<Value, RpcError> {
        let session = SessionContext::from_params(params)?;
        assert_eq!(session.session_protocol, SESSION_PROTOCOL_VERSION);
        assert_eq!(session.configuration["token"], json!("private"));
        assert_eq!(session.limits.frame_bytes, 8 * 1024 * 1024);
        self.tracker.record(format!(
            "initialize:{}:{}:{}:{}:{}",
            session.plugin_id,
            session.session_protocol,
            session.language,
            session.limits.concurrent_calls,
            session.limits.call_seconds.unwrap_or_default()
        ));
        Ok(self.descriptor.clone())
    }

    fn describe(&self) -> Result<Option<Value>, RpcError> {
        if !self.describe {
            return Ok(None);
        }
        Ok(Some(json!({
            "plugin": self.descriptor["plugin"],
            "methods": [{"method": "example.echo", "input": {"type": "object", "properties": {"text": {"type": "string"}}}}]
        })))
    }

    fn call(&self, context: &CallContext) -> Result<Value, RpcError> {
        let running = self.tracker.in_flight.fetch_add(1, Ordering::AcqRel) + 1;
        self.tracker
            .peak_in_flight
            .fetch_max(running, Ordering::Relaxed);
        self.tracker
            .record(format!("{}#{}", context.method(), context.request_id()));
        let outcome = self.serve(context);
        self.tracker.in_flight.fetch_sub(1, Ordering::AcqRel);
        outcome
    }

    fn cancel(&self, request_id: &Value) {
        self.tracker
            .cancel_ids
            .lock()
            .expect("test cancel log poisoned")
            .push(request_id.clone());
    }

    fn on_event(&self, event: &Value) {
        self.tracker
            .events
            .lock()
            .expect("test event log poisoned")
            .push(event.clone());
    }

    fn shutdown(&self) {
        self.tracker.shutdowns.fetch_add(1, Ordering::Relaxed);
        self.tracker.record("shutdown".to_string());
    }

    fn unknown_method(&self) -> UnknownMethodBehaviour {
        self.unknown
    }
}

struct Refusing;

impl SessionHandler for Refusing {
    fn initialize(&self, _params: Value) -> Result<Value, RpcError> {
        Err(RpcError::unauthorized())
    }

    fn call(&self, _context: &CallContext) -> Result<Value, RpcError> {
        Ok(Value::Null)
    }
}

struct Outcome(Mutex<Option<String>>, Condvar);

impl Outcome {
    fn new() -> Arc<Self> {
        Arc::new(Self(Mutex::new(None), Condvar::new()))
    }

    fn set(&self, label: String) {
        {
            let mut guard = self.0.lock().expect("outcome poisoned");
            *guard = Some(label);
        }
        self.1.notify_all();
    }

    fn wait(&self, timeout: Duration) -> Option<String> {
        let deadline = Instant::now() + timeout;
        let mut guard = self.0.lock().expect("outcome poisoned");
        loop {
            if guard.is_some() {
                return guard.clone();
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return None;
            }
            guard = self
                .1
                .wait_timeout(guard, remaining)
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .0;
        }
    }
}

fn label_of(error: SessionError) -> String {
    match error {
        SessionError::Io(_) => "io".to_string(),
        SessionError::Protocol { code, .. } => format!("protocol:{code}"),
        SessionError::HandlerRefused { code, .. } => format!("refused:{code}"),
        SessionError::HostUnavailable => "host-unavailable".to_string(),
    }
}

fn spawn_session(
    serve: impl FnOnce() -> Result<(), SessionError> + Send + 'static,
) -> Arc<Outcome> {
    let outcome = Outcome::new();
    let reported = Arc::clone(&outcome);
    thread::spawn(move || {
        let label = match serve() {
            Ok(()) => "ok".to_string(),
            Err(error) => label_of(error),
        };
        reported.set(label);
    });
    outcome
}

struct Fixture {
    host: Host,
    outcome: Arc<Outcome>,
    tracker: Tracker,
}

impl Fixture {
    fn new(stub: Stub) -> Self {
        let tracker = stub.tracker.clone();
        let (host, reader, writer) = Host::new();
        let outcome =
            spawn_session(move || serve_session_io(stub, SessionConfig::new(), reader, writer));
        Self {
            host,
            outcome,
            tracker,
        }
    }

    fn finish(&self) -> String {
        let label = self
            .outcome
            .wait(TIMEOUT)
            .unwrap_or_else(|| panic!("the session did not finish in time"));
        assert_eq!(
            self.tracker.shutdown_count(),
            1,
            "shutdown must run exactly once"
        );
        label
    }
}

#[test]
fn initialize_then_several_sequential_calls_share_one_session() {
    let tracker = Tracker::new();
    let stub = Stub::new(&["example.echo"], &tracker).with_describe();
    let fixture = Fixture::new(stub);
    let descriptor = fixture.host.initialize();
    assert_eq!(descriptor["plugin"]["id"], "test-plugin");
    assert_eq!(descriptor["session_protocol"], SESSION_PROTOCOL_VERSION);
    assert!(descriptor["methods"].is_array());
    for index in 1..=3 {
        let result = fixture.host.call("example.echo", json!({"index": index}));
        assert_eq!(result["method"], "example.echo");
        assert_eq!(result["params"]["index"], index);
        assert_eq!(result["plugin_id"], "test-plugin");
    }
    let described = fixture.host.call(METHOD_DESCRIBE, Value::Null);
    assert_eq!(
        described["methods"][0]["input"]["properties"]["text"]["type"],
        "string"
    );
    assert_eq!(
        fixture.host.failure("example.undeclared", json!({})).0,
        rpc_codes::METHOD_NOT_FOUND as i64
    );
    let ack = fixture.host.shutdown();
    assert_eq!(ack["result"], json!({}));
    assert_eq!(fixture.finish(), "ok".to_string());
    let entries = fixture.tracker.entries();
    assert!(entries.contains(&format!(
        "initialize:test-plugin:{SESSION_PROTOCOL_VERSION}:en:4:30"
    )));
    assert_eq!(
        entries
            .iter()
            .filter(|entry| entry.starts_with("example.echo#"))
            .count(),
        3
    );
    assert_eq!(entries.last().map(String::as_str), Some("shutdown"));
}

#[test]
fn two_plugin_calls_run_at_the_same_time() {
    let tracker = Tracker::new();
    let stub = Stub::new(&["example.echo"], &tracker).with_barrier(2);
    let fixture = Fixture::new(stub);
    fixture.host.initialize();
    let first = fixture
        .host
        .send_request("example.echo", json!({"index": 1}));
    let second = fixture
        .host
        .send_request("example.echo", json!({"index": 2}));
    let first_frame = fixture.host.wait_for(first);
    let second_frame = fixture.host.wait_for(second);
    assert!(first_frame.get("error").is_none(), "{first_frame}");
    assert!(second_frame.get("error").is_none(), "{second_frame}");
    assert_eq!(fixture.tracker.peak(), 2, "the calls must overlap");
    fixture.host.shutdown();
    assert_eq!(fixture.finish(), "ok".to_string());
}

#[test]
fn a_handler_can_call_the_host_while_another_call_is_in_flight() {
    let tracker = Tracker::new();
    let stub = Stub::new(&["example.reverse"], &tracker)
        .with_barrier(2)
        .with_reverse(Reverse::Echo);
    let fixture = Fixture::new(stub);
    fixture.host.initialize();
    let first = fixture
        .host
        .send_request("example.reverse", json!({"index": 1}));
    let second = fixture
        .host
        .send_request("example.reverse", json!({"index": 2}));
    let first_frame = fixture.host.wait_for(first);
    let second_frame = fixture.host.wait_for(second);
    assert_eq!(first_frame["result"]["reverse"]["matched"], 2);
    assert_eq!(second_frame["result"]["reverse"]["matched"], 2);
    assert_eq!(fixture.tracker.peak(), 2);
    let calls = fixture.host.answered(METHOD_CALL);
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0]["params"]["operation"], "search_resources");
    fixture.host.shutdown();
    assert_eq!(fixture.finish(), "ok".to_string());
}

#[test]
fn typed_host_calls_serialize_arguments_and_decode_results() {
    let tracker = Tracker::new();
    let stub = Stub::new(&["example.typed"], &tracker).with_reverse(Reverse::Typed);
    let fixture = Fixture::new(stub);
    fixture.host.initialize();
    assert_eq!(
        fixture.host.call("example.typed", json!({})),
        json!({"operation": "search_resources", "matched": 2})
    );
    let calls = fixture.host.answered(METHOD_CALL);
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0]["params"]["arguments"]["query"], "Example");
    fixture.host.shutdown();
    assert_eq!(fixture.finish(), "ok");
}
#[test]
fn host_refusals_keep_their_json_rpc_code() {
    let tracker = Tracker::new();
    let stub = Stub::new(&["example.denied"], &tracker).with_reverse(Reverse::Denied);
    let fixture = Fixture::new(stub);
    fixture.host.initialize();
    let (code, message) = fixture.host.failure("example.denied", json!({}));
    assert_eq!(code, rpc_codes::UNAUTHORIZED as i64);
    assert!(message.contains("not granted"), "{message}");
    fixture.host.shutdown();
    assert_eq!(fixture.finish(), "ok".to_string());
}

#[test]
fn a_handler_can_send_a_user_notification() {
    let tracker = Tracker::new();
    let stub = Stub::new(&["example.ping"], &tracker).with_reverse(Reverse::Notify);
    let fixture = Fixture::new(stub);
    fixture.host.initialize();
    assert_eq!(
        fixture.host.call("example.ping", json!({})),
        json!({"notified": true})
    );
    let notifications = fixture.host.answered(METHOD_NOTIFY);
    assert_eq!(notifications.len(), 1);
    assert_eq!(notifications[0]["params"]["channel"], "auto");
    assert_eq!(notifications[0]["params"]["title"], "Cookie expired");
    fixture.host.shutdown();
    assert_eq!(fixture.finish(), "ok".to_string());
}

#[test]
fn the_host_can_cancel_a_running_call() {
    let tracker = Tracker::new();
    let stub = Stub::new(&["example.long"], &tracker).with_hold();
    let fixture = Fixture::new(stub);
    fixture.host.initialize();
    let id = fixture
        .host
        .send_request("example.long", json!({"index": 1}));
    assert!(
        fixture
            .tracker
            .wait_for_entry(&format!("example.long#{id}")),
        "the call never reached the handler"
    );
    let cancel = fixture.host.send_request(METHOD_CANCEL, json!({"id": id}));
    let cancelled = fixture.host.wait_for(cancel);
    assert_eq!(cancelled["result"], json!({"cancelled": true}));
    let frame = fixture.host.wait_for(id);
    assert_eq!(
        frame["error"]["code"].as_i64(),
        Some(CANCELLED as i64),
        "{frame}"
    );
    assert_eq!(
        fixture.tracker.seen_cancellations(),
        vec![json!(id)],
        "the handler cancel callback did not run"
    );
    fixture.host.shutdown();
    assert_eq!(fixture.finish(), "ok".to_string());
}

#[test]
fn shutdown_waits_for_in_flight_calls_before_answering() {
    let tracker = Tracker::new();
    let stub = Stub::new(&["example.slow"], &tracker).with_sleep(Duration::from_millis(300));
    let fixture = Fixture::new(stub);
    fixture.host.initialize();
    let call = fixture
        .host
        .send_request("example.slow", json!({"index": 1}));
    let shutdown = fixture.host.send_request(METHOD_SHUTDOWN, Value::Null);
    let ack = fixture.host.wait_for(shutdown);
    assert_eq!(ack["result"], json!({}));
    let answer = fixture.host.wait_for(call);
    assert_eq!(answer["result"]["method"], "example.slow");
    let order = fixture.host.response_order();
    assert_eq!(
        order,
        vec![1, call, shutdown],
        "the in-flight call must be answered before the shutdown ack"
    );
    assert_eq!(fixture.finish(), "ok".to_string());
}

#[test]
fn an_oversized_frame_is_rejected_and_closes_the_session() {
    let tracker = Tracker::new();
    let stub = Stub::new(&["example.echo"], &tracker);
    let (host, reader, writer) = Host::new();
    let outcome = spawn_session(move || {
        serve_session_io(
            stub,
            SessionConfig::new().with_max_frame_bytes(64),
            reader,
            writer,
        )
    });
    host.send_raw(&format!(
        "{}\n",
        json!({"jsonrpc":"2.0","id":1,"method":"example.echo","params":{"pad":"x".repeat(4000)}})
    ));
    let frame = host
        .next_frame()
        .expect("the plugin reports the oversized frame");
    assert_eq!(
        frame["error"]["code"].as_i64(),
        Some(rpc_codes::INVALID_REQUEST as i64)
    );
    assert_eq!(frame.get("id"), Some(&Value::Null));
    assert!(
        host.next_frame().is_none(),
        "the session must close after an oversized frame"
    );
    assert_eq!(outcome.wait(TIMEOUT).as_deref(), Some("protocol:-32600"));
}

#[test]
fn invalid_json_is_reported_as_a_parse_error() {
    let tracker = Tracker::new();
    let stub = Stub::new(&["example.echo"], &tracker);
    let (host, reader, writer) = Host::new();
    let outcome =
        spawn_session(move || serve_session_io(stub, SessionConfig::new(), reader, writer));
    host.send_raw("{ this is not a frame }\n");
    let frame = host
        .next_frame()
        .expect("the plugin reports the parse failure");
    assert_eq!(
        frame["error"]["code"].as_i64(),
        Some(rpc_codes::PARSE_ERROR as i64)
    );
    assert!(host.next_frame().is_none());
    assert_eq!(outcome.wait(TIMEOUT).as_deref(), Some("protocol:-32700"));
}

#[test]
fn a_closed_host_connection_shuts_the_session_down_once() {
    let tracker = Tracker::new();
    let stub = Stub::new(&["example.echo"], &tracker);
    let fixture = Fixture::new(stub);
    fixture.host.initialize();
    assert_eq!(
        fixture.host.call("example.echo", json!({"text": "影视"}))["params"]["text"],
        "影视"
    );
    fixture.host.close_stdin();
    assert_eq!(fixture.finish(), "ok".to_string());
    assert!(fixture
        .tracker
        .entries()
        .iter()
        .any(|entry| entry == "shutdown"));
}

#[test]
fn push_events_reach_the_handler_and_the_registered_receiver() {
    let tracker = Tracker::new();
    let stub = Stub::new(&["example.echo"], &tracker);
    let (host, reader, writer) = Host::new();
    let config = SessionConfig::new();
    let (sender, receiver) = config.event_channel();
    let outcome = spawn_session(move || {
        serve_session_with_events(stub, config, reader, writer, Some(sender))
    });
    host.initialize();
    host.send_notification(
            METHOD_EVENT,
            json!({"subscription":"download_completed","sequence":12,"event":{"kind":"download_completed","subject_id":"torrent-1","title":"影视"},"data":{"size":1}}),
        );
    // The dispatcher is single-threaded, so a completed call proves the
    // queued notification ahead of it was already delivered.
    assert_eq!(
        host.call("example.echo", json!({"after": 1}))["params"]["after"],
        1
    );
    let queued = receiver.recv().expect("the event is queued");
    assert_eq!(queued["subscription"], "download_completed");
    assert_eq!(queued["event"]["title"], "影视");
    assert_eq!(receiver.try_recv().err(), Some(TryRecvError::Empty));
    assert_eq!(receiver.dropped_events(), 0);
    assert_eq!(tracker.seen_events().len(), 1);
    host.shutdown();
    assert_eq!(
        outcome.wait(TIMEOUT).as_deref(),
        Some("ok"),
        "the session must finish cleanly"
    );
    assert!(
        receiver.recv().is_none(),
        "the receiver closes with the session"
    );
}

#[test]
fn calls_before_initialize_are_refused() {
    let tracker = Tracker::new();
    let stub = Stub::new(&["example.echo"], &tracker);
    let fixture = Fixture::new(stub);
    assert_eq!(
        fixture.host.failure("example.echo", json!({})).0,
        rpc_codes::INVALID_REQUEST as i64
    );
    fixture.host.shutdown();
    assert_eq!(fixture.finish(), "ok".to_string());
}

#[test]
fn a_handler_can_serve_methods_outside_its_descriptor() {
    let tracker = Tracker::new();
    let stub =
        Stub::new(&["example.echo"], &tracker).with_unknown(UnknownMethodBehaviour::ForwardToCall);
    let fixture = Fixture::new(stub);
    fixture.host.initialize();
    assert_eq!(
        fixture.host.call("example.dynamic", json!({"name": 7}))["method"],
        "example.dynamic"
    );
    fixture.host.shutdown();
    assert_eq!(fixture.finish(), "ok".to_string());
}

#[test]
fn the_negotiated_concurrent_call_limit_is_respected() {
    let tracker = Tracker::new();
    let stub = Stub::new(&["example.slow"], &tracker).with_sleep(Duration::from_millis(120));
    let (host, reader, writer) = Host::new();
    let outcome =
        spawn_session(move || serve_session_io(stub, SessionConfig::new(), reader, writer));
    let mut params = initialize_params();
    params["limits"]["concurrent_calls"] = json!(1);
    host.initialize_with(params);
    let first = host.send_request("example.slow", json!({"index": 1}));
    let second = host.send_request("example.slow", json!({"index": 2}));
    assert!(host.wait_for(first)["result"].is_object());
    assert!(host.wait_for(second)["result"].is_object());
    assert_eq!(tracker.peak(), 1, "calls must not overlap");
    host.shutdown();
    assert_eq!(outcome.wait(TIMEOUT).as_deref(), Some("ok"));
}

#[test]
fn a_refused_initialize_ends_the_session_with_the_handler_error() {
    let (host, reader, writer) = Host::new();
    let outcome =
        spawn_session(move || serve_session_io(Refusing, SessionConfig::new(), reader, writer));
    let id = host.send_request(METHOD_INITIALIZE, initialize_params());
    let frame = host.wait_for(id);
    assert_eq!(
        frame["error"]["code"].as_i64(),
        Some(rpc_codes::UNAUTHORIZED as i64)
    );
    assert_eq!(outcome.wait(TIMEOUT).as_deref(), Some("refused:-32003"));
}

#[test]
fn session_context_parsing_and_error_helpers_are_stable() {
    let session = SessionContext::from_params(initialize_params()).expect("valid params");
    assert_eq!(session.instance_id, "test-plugin");
    assert_eq!(session.engine_version.as_deref(), Some("0.1.0"));
    assert_eq!(session.limits.concurrent_calls, 4);
    assert_eq!(
        session.configuration_value::<bool>("enabled").unwrap(),
        Some(true)
    );
    assert_eq!(
        session.configuration_value::<String>("missing").unwrap(),
        None
    );
    let mut missing = initialize_params();
    missing.as_object_mut().expect("object").remove("plugin_id");
    assert_eq!(
        SessionContext::from_params(missing).unwrap_err().code,
        rpc_codes::INVALID_PARAMS
    );
    assert_eq!(
        RpcError::method_not_found().code,
        rpc_codes::METHOD_NOT_FOUND
    );
    assert_eq!(RpcError::unauthorized().code, rpc_codes::UNAUTHORIZED);
    assert_eq!(RpcError::internal().code, rpc_codes::INTERNAL_ERROR);
    assert_eq!(RpcError::parse_error().code, rpc_codes::PARSE_ERROR);
    assert_eq!(RpcError::invalid_request().code, rpc_codes::INVALID_REQUEST);
}
