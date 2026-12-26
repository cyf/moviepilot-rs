use base64::Engine as _;
use moviepilot_core::{
    models::*,
    providers::rtorrent::{rpc_endpoint, Rtorrent},
    providers::{client, DownloadProvider},
    vault::Vault,
    AppError, Engine, Result,
};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    fs,
    sync::{Arc, Mutex, Weak},
    time::Duration,
};
use tempfile::tempdir;
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::TcpListener,
};
use wiremock::{
    matchers::{method, path},
    Mock, MockServer, ResponseTemplate,
};

#[path = "rtorrent/settings.rs"]
mod settings;

const HASH: &str = "ABCDEF1111111111111111111111111111111111";
const OTHER: &str = "2222222222222222222222222222222222222222";

fn db_tree_contains(root: &std::path::Path, needle: &str) -> bool {
    let mut stack = vec![root.join("moviepilot.db")];
    while let Some(path) = stack.pop() {
        if path.is_dir() {
            if let Ok(entries) = std::fs::read_dir(&path) {
                for entry in entries.flatten() {
                    stack.push(entry.path());
                }
            }
        } else if let Ok(bytes) = std::fs::read(&path) {
            if String::from_utf8_lossy(&bytes).contains(needle) {
                return true;
            }
        }
    }
    false
}

#[tokio::test]
async fn custom_directories_require_capability_and_are_quoted_as_one_rtorrent_argument() {
    let server = MockServer::start().await;
    let state = rpc(&server, "/RPC2").await;
    let provider = connect(&server).await;
    assert_eq!(
        provider
            .submit_with_reference(&release(), "moviepilot-fixture", Some("/remote/custom"))
            .await
            .unwrap_err()
            .code,
        "downloader_directory"
    );
    assert_eq!(calls(&state, "load.start"), 0);
    state
        .lock()
        .unwrap()
        .methods
        .as_array_mut()
        .unwrap()
        .push(json!("d.directory.set"));
    let provider = connect(&server).await;
    provider
        .submit_with_reference(
            &release(),
            "moviepilot-fixture",
            Some(r#"/remote/电影 "quotes";comma,$literal/back\slash"#),
        )
        .await
        .unwrap();
    let request = state
        .lock()
        .unwrap()
        .calls
        .iter()
        .find(|call| method_name(call) == "load.start")
        .unwrap()
        .clone();
    assert!(request.contains(r#"d.directory.set=&quot;/remote/电影 \&quot;quotes\&quot;;comma,$literal/back\\slash&quot;"#));
    assert_eq!(calls(&state, "load.start"), 1);
    assert_eq!(calls(&state, "d.directory.set"), 0); // No follow-up move or path mutation.
}

#[tokio::test]
async fn raw_torrent_loading_requires_capability_encodes_bytes_and_never_retries_writes() {
    use base64::Engine as _;
    let server = MockServer::start().await;
    let state = rpc(&server, "/RPC2").await;
    let provider = connect(&server).await;
    let metainfo=b"d4:infod6:lengthi5e4:name15:A.Film.2026.mkv12:piece lengthi16e6:pieces20:12345678901234567890ee";
    let mut release = release();
    release.info_hash = Some(moviepilot_core::torrent::info_hash(metainfo).unwrap());
    assert_eq!(
        provider
            .submit_torrent(&release, metainfo, "moviepilot-test", None)
            .await
            .unwrap_err()
            .code,
        "downloader_payload"
    );
    assert_eq!(calls(&state, "load.raw_start"), 0);
    state
        .lock()
        .unwrap()
        .methods
        .as_array_mut()
        .unwrap()
        .push(json!("load.raw_start"));
    state
        .lock()
        .unwrap()
        .methods
        .as_array_mut()
        .unwrap()
        .push(json!("d.directory.set"));
    let provider = connect(&server).await;
    provider
        .submit_torrent(
            &release,
            metainfo,
            "moviepilot-test",
            Some("/remote/电影 & TV"),
        )
        .await
        .unwrap();
    let request = state
        .lock()
        .unwrap()
        .calls
        .iter()
        .find(|s| method_name(s) == "load.raw_start")
        .unwrap()
        .clone();
    let encoded = request
        .split_once("<base64>")
        .unwrap()
        .1
        .split_once("</base64>")
        .unwrap()
        .0;
    assert_eq!(
        base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .unwrap(),
        metainfo
    );
    assert!(request.contains("d.custom1.set=&quot;moviepilot,moviepilot-test&quot;"));
    assert!(!request.contains("PRIVATE"));
    assert!(request.contains("d.directory.set=&quot;/remote/电影 &amp; TV&quot;"));
    state.lock().unwrap().write_status = 500;
    assert!(provider
        .submit_torrent(&release, metainfo, "moviepilot-failed", None)
        .await
        .is_err());
    assert_eq!(calls(&state, "load.raw_start"), 2);
}
const METHODS: &[&str] = &[
    "d.multicall2",
    "load.start",
    "d.start",
    "d.stop",
    "d.custom1.set",
    "d.hash",
    "d.name",
    "d.size_bytes",
    "d.completed_bytes",
    "d.down.rate",
    "d.state",
    "d.complete",
    "d.base_path",
    "d.custom1",
    "d.is_active",
    "d.is_open",
    "d.hashing",
    "d.hashing_failed",
];

#[derive(Default)]
struct MemoryVault(Mutex<HashMap<String, String>>);
impl Vault for MemoryVault {
    fn get(&self, key: &str) -> Result<String> {
        self.0
            .lock()
            .unwrap()
            .get(key)
            .cloned()
            .ok_or_else(|| AppError::new("credentials", "Missing credential"))
    }
    fn set(&self, key: &str, value: &str) -> Result<()> {
        self.0.lock().unwrap().insert(key.into(), value.into());
        Ok(())
    }
}
// Fixtures produce literal protocol envelopes independently of the application's codec.
fn xml(value: &Value) -> String {
    let body = match value {
        Value::String(text) => format!("<string>{}</string>", quick_xml::escape::escape(text)),
        Value::Number(number) => format!("<i8>{number}</i8>"),
        Value::Array(values) => format!(
            "<array><data>{}</data></array>",
            values.iter().map(xml).collect::<String>()
        ),
        _ => panic!("Unexpected fixture value: {value}"),
    };
    format!("<value>{body}</value>")
}
fn response(value: &Value) -> String {
    format!("<?xml version=\"1.0\"?><methodResponse><params><param>{}</param></params></methodResponse>",xml(value))
}
fn method_name(request: &str) -> &str {
    request
        .split_once("<methodName>")
        .unwrap()
        .1
        .split_once("</methodName>")
        .unwrap()
        .0
}
fn torrent(hash: &str, done: u64, tags: &str) -> Value {
    json!([
        hash,
        "A.Film.2026.mkv",
        1024,
        done,
        102,
        1,
        if done >= 1024 { 1 } else { 0 },
        "/remote/downloads/A.Film.2026.mkv",
        tags,
        1,
        1,
        0,
        0
    ])
}
struct RpcState {
    calls: Vec<String>,
    methods: Value,
    torrents: Value,
    read_status: u16,
    write_status: u16,
    read_body: Option<String>,
    write_body: Option<String>,
    expected_auth: Option<String>,
    engine: Option<Weak<Engine>>,
    file_rows: Value,
    file_progress_fault: bool,
    erase_observed: bool,
}
impl Default for RpcState {
    fn default() -> Self {
        Self {
            calls: vec![],
            methods: json!(METHODS),
            torrents: json!([]),
            read_status: 200,
            write_status: 200,
            read_body: None,
            write_body: None,
            expected_auth: None,
            engine: None,
            file_rows: json!([]),
            file_progress_fault: false,
            erase_observed: false,
        }
    }
}
impl RpcState {
    fn reply(&mut self, request: String) -> (u16, String) {
        let name = method_name(&request).to_owned();
        self.calls.push(request.clone());
        match name.as_str() {
            "system.client_version" => (200, response(&json!("0.9.8"))),
            "system.listMethods" => (200, response(&self.methods)),
            "d.multicall2" => {
                assert!(request.contains(
                    "<string></string></value></param><param><value><string>main</string>"
                ));
                assert!(request.contains("<string>d.hashing_failed=</string>"));
                (
                    self.read_status,
                    self.read_body
                        .clone()
                        .unwrap_or_else(|| response(&self.torrents)),
                )
            }
            "load.start" | "load.normal" | "load.raw" | "load.raw_start" => {
                if let Some(app) = self.engine.as_ref().and_then(Weak::upgrade) {
                    let task = app
                        .download_history()
                        .unwrap()
                        .tasks
                        .into_iter()
                        .find(|t| t.state == DownloadTaskState::Submitting)
                        .unwrap();
                    assert!(request.contains(&format!(
                        "d.custom1.set=&quot;moviepilot,{}&quot;",
                        task.reference.unwrap()
                    )));
                    assert_eq!(
                        app.db
                            .list::<Job>("jobs")
                            .unwrap()
                            .iter()
                            .filter(|j| j.state == "running")
                            .count(),
                        1
                    );
                }
                (
                    self.write_status,
                    self.write_body
                        .clone()
                        .unwrap_or_else(|| response(&json!(0))),
                )
            }
            "f.multicall" if self.file_progress_fault && request.contains("f.completed_chunks=") => (
                200,
                "<methodResponse><fault><value><struct><member><name>faultCode</name><value><int>1</int></value></member><member><name>faultString</name><value>Unsupported field</value></member></struct></value></fault></methodResponse>".into(),
            ),
            "f.multicall" => (200, response(&self.file_rows)),
            "f.priority.set" | "d.update_priorities" => (
                self.write_status,
                self.write_body
                    .clone()
                    .unwrap_or_else(|| response(&json!(0))),
            ),
            "d.erase" if self.erase_observed && self.write_status == 200 => {
                self.torrents.as_array_mut().unwrap().retain(|row| {
                    !request.contains(row[0].as_str().unwrap())
                });
                (200, response(&json!(0)))
            }
            "d.start" | "d.stop" | "d.erase" => (
                self.write_status,
                self.write_body
                    .clone()
                    .unwrap_or_else(|| response(&json!(0))),
            ),
            _ => panic!("Unexpected method: {name}"),
        }
    }
}
async fn rpc(server: &MockServer, endpoint: &str) -> Arc<Mutex<RpcState>> {
    let state = Arc::new(Mutex::new(RpcState::default()));
    let shared = state.clone();
    Mock::given(method("POST"))
        .and(path(endpoint))
        .respond_with(move |request: &wiremock::Request| {
            let mut state = shared.lock().unwrap();
            assert_eq!(
                request.headers.get("content-type").unwrap(),
                "text/xml; charset=utf-8"
            );
            if state.expected_auth.as_ref().is_some_and(|expected| {
                request
                    .headers
                    .get("authorization")
                    .and_then(|h| h.to_str().ok())
                    != Some(expected.as_str())
            }) {
                return ResponseTemplate::new(401);
            }
            let (status, body) = state.reply(String::from_utf8(request.body.clone()).unwrap());
            ResponseTemplate::new(status).set_body_string(body)
        })
        .mount(server)
        .await;
    state
}
async fn connect(server: &MockServer) -> Rtorrent {
    Rtorrent::connect(client().unwrap(), &server.uri(), "", None)
        .await
        .unwrap()
}
fn calls(state: &Arc<Mutex<RpcState>>, method: &str) -> usize {
    state
        .lock()
        .unwrap()
        .calls
        .iter()
        .filter(|request| method_name(request) == method)
        .count()
}
fn release() -> Release {
    serde_json::from_value(json!({"guid":"test","title":"A Film","indexer":"Test","download_url":"https://tracker.invalid/电影?a=1&passkey=private-release","size":1024,"seeders":2,"protocol":"torrent"})).unwrap()
}
fn media() -> Media {
    serde_json::from_value(json!({"id":42,"kind":"movie","title":"A Film","original_title":"A Film","year":"2026","overview":"","poster":null,"backdrop":null,"rating":8})).unwrap()
}
fn engine(root: &std::path::Path, server: &MockServer, vault: Arc<MemoryVault>) -> Arc<Engine> {
    let app = Engine::with_vault(root, vault).unwrap();
    let mut settings = app.settings().unwrap();
    settings.downloader_kind = DownloaderKind::Rtorrent;
    settings.rtorrent_url = server.uri();
    settings.prowlarr_url = server.uri();
    settings.library_path = root.join("Library").to_string_lossy().into_owned();
    app.save_settings(settings).unwrap();
    app.set_secret("prowlarr_key", "private-indexer").unwrap();
    app
}
async fn search(app: &Engine, server: &MockServer) -> String {
    Mock::given(method("GET")).and(path("/api/v1/search")).respond_with(ResponseTemplate::new(200).set_body_json(json!([{"guid":"private-guid","title":"A Film 2026 1080p WEB-DL","downloadUrl":"https://tracker.invalid/download?passkey=private-release","seeders":5,"size":1024,"protocol":"torrent","indexer":"Test"}]))).mount(server).await;
    app.search("A Film").await.unwrap().remove(0).guid
}

#[tokio::test]
async fn endpoints_authentication_required_methods_and_read_timeouts_are_validated() {
    for (input, expected) in [
        ("http://localhost:5000", "http://localhost:5000/RPC2"),
        ("https://host/proxy/rpc/", "https://host/proxy/rpc/"),
        ("scgi://localhost", "scgi://localhost:5000/RPC2"),
        (
            "scgi+unix:///run/rTorrent%20socket",
            "scgi+unix:///run/rTorrent%20socket",
        ),
    ] {
        assert_eq!(rpc_endpoint(input).unwrap(), expected);
    }
    for input in [
        "ftp://host/rpc",
        "https://user:private@host/RPC2",
        "http://host/?key=private",
        "http://host/#private",
        "scgi+unix://host/run/socket",
        "scgi+unix:///",
        "scgi+unix:///run/%00socket",
    ] {
        assert_eq!(rpc_endpoint(input).unwrap_err().code, "rtorrent_endpoint");
    }
    let server = MockServer::start().await;
    let state = rpc(&server, "/proxy/RPC2").await;
    let password = uuid::Uuid::new_v4().simple().to_string();
    let wrong_password = uuid::Uuid::new_v4().simple().to_string();
    state.lock().unwrap().expected_auth = Some(format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(format!("user:{password}"))
    ));
    let endpoint = format!("{}/proxy/RPC2", server.uri());
    assert_eq!(
        Rtorrent::connect(client().unwrap(), &endpoint, "user", Some(wrong_password))
            .await
            .err()
            .unwrap()
            .code,
        "authentication"
    );
    let provider = Rtorrent::connect(client().unwrap(), &endpoint, "user", Some(password.clone()))
        .await
        .unwrap();
    provider.downloads().await.unwrap();
    state.lock().unwrap().methods = json!(["load.start", "d.multicall2"]);
    assert_eq!(
        Rtorrent::connect(client().unwrap(), &endpoint, "user", Some(password))
            .await
            .err()
            .unwrap()
            .code,
        "rtorrent_capabilities"
    );
    let slow = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_delay(Duration::from_millis(100)))
        .mount(&slow)
        .await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_millis(15))
        .build()
        .unwrap();
    assert_eq!(
        Rtorrent::connect(client, &slow.uri(), "", None)
            .await
            .err()
            .unwrap()
            .code,
        "timeout"
    );
    #[cfg(windows)]
    assert_eq!(
        Rtorrent::connect(
            moviepilot_core::providers::client().unwrap(),
            "scgi+unix:///run/rtorrent.sock",
            "",
            None
        )
        .await
        .err()
        .unwrap()
        .code,
        "rtorrent_transport"
    );
}

#[tokio::test]
async fn snapshots_map_flags_labels_and_exact_paths_and_reject_invalid_rows() {
    let server = MockServer::start().await;
    let state = rpc(&server, "/RPC2").await;
    let provider = connect(&server).await;
    for (started, complete, active, open, checking, failed, done, expected) in [
        (1, 0, 1, 1, 0, 0, 512, "downloading"),
        (1, 0, 0, 1, 0, 0, 512, "stalledDL"),
        (0, 0, 0, 0, 0, 0, 512, "pausedDL"),
        (0, 1, 0, 0, 0, 0, 1024, "pausedUP"),
        (1, 1, 1, 1, 0, 0, 1024, "uploading"),
        (1, 1, 0, 1, 0, 0, 1024, "stalledUP"),
        (1, 1, 1, 1, 3, 0, 1024, "checkingDL"),
        (1, 1, 1, 1, 0, 1, 1024, "error"),
        (1, 1, 1, 1, 0, 0, 512, "unknown"),
        (1, 1, 1, 0, 0, 0, 1024, "unknown"),
    ] {
        let mut row = torrent(HASH, done, "personal, moviepilot, moviepilot-reference");
        for (i, value) in [
            (5, started),
            (6, complete),
            (9, active),
            (10, open),
            (11, checking),
            (12, failed),
        ] {
            row[i] = json!(value)
        }
        state.lock().unwrap().torrents = json!([row, torrent(OTHER, 1024, "personal")]);
        let download = provider.downloads().await.unwrap().remove(0);
        assert_eq!(download.state, expected);
        assert_eq!(download.hash, HASH.to_lowercase());
        assert_eq!(download.content_path, "/remote/downloads/A.Film.2026.mkv");
        assert_eq!(
            download.tags,
            vec!["personal", "moviepilot", "moviepilot-reference"]
        );
        assert_eq!(provider.snapshot().await.unwrap().len(), 2);
    }
    for (i, value) in [
        (0, json!("bad")),
        (1, json!("bad\nname")),
        (2, json!(-1)),
        (5, json!(2)),
        (8, json!(["moviepilot"])),
        (7, json!("bad\0path")),
        (12, json!(2)),
    ] {
        let mut row = torrent(HASH, 1024, "moviepilot");
        row[i] = value;
        state.lock().unwrap().torrents = json!([row]);
        assert_eq!(
            provider.snapshot().await.unwrap_err().code,
            "download_response"
        );
    }
    state.lock().unwrap().torrents = json!([
        torrent(HASH, 1024, "moviepilot"),
        torrent(&HASH.to_lowercase(), 1024, "")
    ]);
    assert!(provider.snapshot().await.is_err());
    state.lock().unwrap().read_body = Some("x".repeat(16 * 1024 * 1024 + 1));
    assert_eq!(
        provider.snapshot().await.unwrap_err().code,
        "download_response"
    );
}

#[tokio::test]
async fn reads_retry_but_load_and_control_are_single_writes_with_safe_parameters() {
    let server = MockServer::start().await;
    let state = rpc(&server, "/RPC2").await;
    let provider = connect(&server).await;
    state.lock().unwrap().read_status = 503;
    assert_eq!(
        provider.snapshot().await.unwrap_err().code,
        "service_unavailable"
    );
    assert_eq!(calls(&state, "d.multicall2"), 3);
    state.lock().unwrap().write_status = 503;
    assert_eq!(
        provider
            .submit_with_reference(&release(), "moviepilot-123", None)
            .await
            .unwrap_err()
            .code,
        "service_unavailable"
    );
    assert_eq!(calls(&state, "load.start"), 1);
    assert_eq!(
        provider.control(HASH, "pause").await.unwrap_err().code,
        "service_unavailable"
    );
    assert_eq!(calls(&state, "d.stop"), 1);
    state.lock().unwrap().write_status = 200;
    provider
        .control(&HASH.to_lowercase(), "resume")
        .await
        .unwrap();
    assert!(state
        .lock()
        .unwrap()
        .calls
        .last()
        .unwrap()
        .contains(&format!("<string>{HASH}</string>")));
    for reference in ["", "bad;execute", "bad\"tag", "bad,tag"] {
        assert_eq!(
            provider
                .submit_with_reference(&release(), reference, None)
                .await
                .unwrap_err()
                .code,
            "validation"
        );
    }
    assert_eq!(
        provider.control(HASH, "delete").await.unwrap_err().code,
        "validation"
    );
    assert_eq!(
        provider.control("bad", "pause").await.unwrap_err().code,
        "validation"
    );
    let mut local = release();
    local.download_url = "/srv/private.torrent".into();
    assert_eq!(
        provider.submit(&local).await.unwrap_err().code,
        "validation"
    );
    state.lock().unwrap().read_status = 200;
    state.lock().unwrap().torrents = json!([torrent(HASH, 1024, "personal")]);
    let mut duplicate = release();
    duplicate.info_hash = Some(HASH.to_lowercase());
    assert_eq!(
        provider.submit(&duplicate).await.unwrap_err().code,
        "download_present"
    );
    assert_eq!(calls(&state, "load.start"), 1);
    state.lock().unwrap().write_body=Some("<methodResponse><fault><value><struct><member><name>faultCode</name><value><int>1</int></value></member><member><name>faultString</name><value>private-release</value></member></struct></value></fault></methodResponse>".into());
    let error = provider.submit(&release()).await.unwrap_err();
    assert_eq!(error.code, "download_rpc_fault");
    assert!(!error.message.contains("private-release"));
    assert_eq!(calls(&state, "load.start"), 2);
}

async fn scgi_exchange<S: AsyncRead + AsyncWrite + Unpin>(
    socket: &mut S,
    state: &Arc<Mutex<RpcState>>,
    mode: u8,
) {
    let mut digits = Vec::new();
    loop {
        let byte = socket.read_u8().await.unwrap();
        if byte == b':' {
            break;
        }
        digits.push(byte);
        assert!(digits.len() < 10);
    }
    let size: String = String::from_utf8(digits).unwrap();
    let size: usize = size.parse().unwrap();
    assert!(size < 65536);
    let mut headers = vec![0; size];
    socket.read_exact(&mut headers).await.unwrap();
    assert_eq!(socket.read_u8().await.unwrap(), b',');
    let fields = headers.split(|b| *b == 0).collect::<Vec<_>>();
    assert_eq!(fields.last(), Some(&&b""[..]));
    let (pairs, remainder) = fields[..fields.len() - 1].as_chunks::<2>();
    assert!(remainder.is_empty());
    let headers: HashMap<&str, &str> = pairs
        .iter()
        .map(|pair| {
            (
                std::str::from_utf8(pair[0]).unwrap(),
                std::str::from_utf8(pair[1]).unwrap(),
            )
        })
        .collect();
    assert_eq!(headers["SCGI"], "1");
    assert_eq!(headers["REQUEST_METHOD"], "POST");
    assert!(headers["REQUEST_URI"].starts_with('/'));
    let length: usize = headers["CONTENT_LENGTH"].parse().unwrap();
    assert!(length < 1024 * 1024);
    let mut request = vec![0; length];
    socket.read_exact(&mut request).await.unwrap();
    let (status, body) = state
        .lock()
        .unwrap()
        .reply(String::from_utf8(request).unwrap());
    let reply = match mode {
        0 => format!(
            "Status: {status} OK\r\nContent-Type: text/xml\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        ),
        1 => format!("HTTP/1.1 {status} OK\nContent-Type: text/xml\n\n{body}"),
        2 => body,
        3 => format!(
            "Content-Length: {}\r\nContent-Length: {}\r\n\r\n{body}",
            body.len(),
            body.len()
        ),
        4 => format!("Content-Length: {}\r\n\r\n{body}", body.len() + 1),
        5 => format!("Transfer-Encoding: chunked\r\n\r\n{body}"),
        6 => format!("Content-Length: {}\r\n\r\n", 16 * 1024 * 1024 + 1),
        _ => unreachable!(),
    };
    // Split both headers and UTF-8 data across transport reads.
    for chunk in reply.as_bytes().chunks(7) {
        if socket.write_all(chunk).await.is_err() {
            return;
        }
        tokio::task::yield_now().await;
    }
    if mode == 0 {
        // A content length must allow completion without waiting for EOF.
        let mut end = [0];
        let _ = tokio::time::timeout(Duration::from_secs(2), socket.read(&mut end)).await;
    }
}
async fn scgi(mode: u8) -> (String, Arc<Mutex<RpcState>>, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let state = Arc::new(Mutex::new(RpcState::default()));
    let shared = state.clone();
    let handle = tokio::spawn(async move {
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            scgi_exchange(&mut socket, &shared, mode).await;
        }
    });
    (format!("scgi://{address}/RPC2"), state, handle)
}

#[tokio::test]
async fn tcp_scgi_handles_byte_lengths_fragmentation_eof_and_content_length() {
    for mode in 0..3 {
        let (endpoint, state, server) = scgi(mode).await;
        let provider = tokio::time::timeout(
            Duration::from_secs(3),
            Rtorrent::connect(
                client().unwrap(),
                &endpoint,
                "ignored",
                Some("ignored".into()),
            ),
        )
        .await
        .unwrap()
        .unwrap();
        state.lock().unwrap().torrents = json!([torrent(HASH, 1024, "moviepilot")]);
        assert_eq!(
            provider.downloads().await.unwrap()[0].content_path,
            "/remote/downloads/A.Film.2026.mkv"
        );
        provider
            .submit_with_reference(&release(), "moviepilot-123", None)
            .await
            .unwrap();
        provider.control(HASH, "pause").await.unwrap();
        assert_eq!(calls(&state, "load.start"), 1);
        server.abort();
    }
    for mode in 3..7 {
        let (endpoint, _, server) = scgi(mode).await;
        assert_eq!(
            Rtorrent::connect(client().unwrap(), &endpoint, "", None)
                .await
                .err()
                .unwrap()
                .code,
            "download_response"
        );
        server.abort();
    }
    let (endpoint, state, server) = scgi(0).await;
    let provider = Rtorrent::connect(client().unwrap(), &endpoint, "", None)
        .await
        .unwrap();
    state.lock().unwrap().read_status = 401;
    assert_eq!(
        provider.snapshot().await.unwrap_err().code,
        "authentication"
    );
    assert_eq!(calls(&state, "d.multicall2"), 1);
    state.lock().unwrap().read_status = 503;
    assert_eq!(
        provider.snapshot().await.unwrap_err().code,
        "service_unavailable"
    );
    assert_eq!(calls(&state, "d.multicall2"), 4);
    server.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn unix_scgi_uses_percent_decoded_socket_paths() {
    let dir = tempdir().unwrap();
    let socket = dir.path().join("rtorrent test.sock");
    let listener = tokio::net::UnixListener::bind(&socket).unwrap();
    let state = Arc::new(Mutex::new(RpcState::default()));
    let shared = state.clone();
    let server = tokio::spawn(async move {
        for _ in 0..3 {
            let (mut socket, _) = listener.accept().await.unwrap();
            scgi_exchange(&mut socket, &shared, 0).await;
        }
    });
    let endpoint = format!(
        "scgi+unix://{}",
        socket.to_string_lossy().replace(' ', "%20")
    );
    let provider = Rtorrent::connect(client().unwrap(), &endpoint, "", None)
        .await
        .unwrap();
    assert!(provider.snapshot().await.unwrap().is_empty());
    server.await.unwrap();
}

#[tokio::test]
async fn journal_precedes_loading_and_tags_recover_after_restart_without_secret_urls() {
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let state = rpc(&server, "/RPC2").await;
    let vault = Arc::new(MemoryVault::default());
    let app = engine(dir.path(), &server, vault.clone());
    state.lock().unwrap().engine = Some(Arc::downgrade(&app));
    let release = search(&app, &server).await;
    app.submit(&release, Some(media())).await.unwrap();
    let task = app.download_history().unwrap().tasks.remove(0);
    assert_eq!(task.state, DownloadTaskState::Awaiting);
    assert_eq!(
        app.submit(&release, None).await.unwrap_err().code,
        "duplicate"
    );
    state.lock().unwrap().torrents = json!([torrent(
        HASH,
        512,
        &format!("moviepilot,{}", task.reference.as_ref().unwrap())
    )]);
    app.reconcile_downloads().await.unwrap();
    assert_eq!(app.download_history().unwrap().tasks[0].progress, 0.5);
    state.lock().unwrap().read_status = 401;
    assert!(app.reconcile_downloads().await.is_err());
    assert_eq!(app.download_history().unwrap().tasks[0].progress, 0.5);
    drop(app);
    let app = Engine::with_vault(dir.path(), vault).unwrap();
    state.lock().unwrap().read_status = 200;
    state.lock().unwrap().torrents = json!([torrent(
        HASH,
        1024,
        &format!("moviepilot,{}", task.reference.as_ref().unwrap())
    )]);
    app.reconcile_downloads().await.unwrap();
    assert_eq!(
        app.download_history().unwrap().tasks[0].state,
        DownloadTaskState::Completed
    );
    state.lock().unwrap().torrents = json!([torrent(HASH, 1024, task.reference.as_ref().unwrap())]);
    app.reconcile_downloads().await.unwrap();
    assert_eq!(
        app.download_history().unwrap().tasks[0].state,
        DownloadTaskState::OutsideCategory
    );
    assert_eq!(
        app.allow_download_retry(&task.id, true)
            .await
            .unwrap_err()
            .code,
        "download_present"
    );
    assert_eq!(calls(&state, "load.start"), 1);
    let documents = app
        .db
        .list::<Value>("download_tasks")
        .unwrap()
        .iter()
        .map(Value::to_string)
        .collect::<String>();
    assert!(!documents.contains("private-release"));
    assert!(!documents.contains("private-indexer"));
}

#[tokio::test]
async fn failed_writes_keep_claims_and_switching_provider_or_endpoint_requires_review() {
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let state = rpc(&server, "/RPC2").await;
    let vault = Arc::new(MemoryVault::default());
    let app = engine(dir.path(), &server, vault.clone());
    let release = search(&app, &server).await;
    state.lock().unwrap().write_status = 503;
    assert_eq!(
        app.submit(&release, None).await.unwrap_err().code,
        "service_unavailable"
    );
    let task = app.download_history().unwrap().tasks.remove(0);
    assert_eq!(task.state, DownloadTaskState::Uncertain);
    drop(app);
    let app = Engine::with_vault(dir.path(), vault).unwrap();
    assert_eq!(calls(&state, "load.start"), 1);
    state.lock().unwrap().torrents = json!([torrent(
        HASH,
        1024,
        &format!("moviepilot,{}", task.reference.as_ref().unwrap())
    )]);
    let mut settings = app.settings().unwrap();
    settings.rtorrent_url = format!("{}/other/RPC2", server.uri());
    app.save_settings(settings).unwrap();
    let other = rpc(&server, "/other/RPC2").await;
    other.lock().unwrap().torrents = state.lock().unwrap().torrents.clone();
    app.reconcile_downloads().await.unwrap();
    assert_eq!(
        app.download_history().unwrap().tasks[0].state,
        DownloadTaskState::ConnectionChanged
    );
    assert_eq!(
        app.allow_download_retry(&task.id, true)
            .await
            .unwrap_err()
            .code,
        "download_connection_changed"
    );
    let mut settings = app.settings().unwrap();
    settings.downloader_kind = DownloaderKind::Transmission;
    settings.transmission_url = server.uri();
    app.save_settings(settings).unwrap();
    Mock::given(method("POST")).and(path("/transmission/rpc")).respond_with(|request:&wiremock::Request|{let body:Value=serde_json::from_slice(&request.body).unwrap();ResponseTemplate::new(200).set_body_json(json!({"tag":body["tag"],"result":"success","arguments":if body["method"]=="session-get"{json!({"rpc-version":17})}else{json!({"torrents":[]})}}))}).mount(&server).await;
    app.reconcile_downloads().await.unwrap();
    assert_eq!(
        app.download_history().unwrap().tasks[0].state,
        DownloadTaskState::ConnectionChanged
    );
    let mut settings = app.settings().unwrap();
    settings.downloader_kind = DownloaderKind::Rtorrent;
    settings.rtorrent_url = format!("{}/RPC2", server.uri());
    app.save_settings(settings).unwrap();
    app.reconcile_downloads().await.unwrap();
    assert_eq!(
        app.download_history().unwrap().tasks[0].state,
        DownloadTaskState::Completed
    );
    assert_eq!(calls(&state, "load.start"), 1);
}

#[tokio::test]
async fn independent_credentials_remain_in_the_vault_and_scgi_needs_no_password() {
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let state = rpc(&server, "/RPC2").await;
    let vault = Arc::new(MemoryVault::default());
    let app = engine(dir.path(), &server, vault.clone());
    let password = uuid::Uuid::new_v4().simple().to_string();
    state.lock().unwrap().expected_auth = Some(format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(format!("user:{password}"))
    ));
    let mut settings = app.settings().unwrap();
    settings.rtorrent_username = "user".into();
    app.save_settings(settings).unwrap();
    assert_eq!(
        app.test_connection("downloader").await.unwrap_err().code,
        "credentials"
    );
    app.set_secret("rtorrent_password", &password).unwrap();
    let mut settings = app.settings().unwrap();
    settings.rtorrent_url = settings.rtorrent_url.replacen("http://", "HTTP://", 1);
    app.save_settings(settings).unwrap();
    app.test_connection("downloader").await.unwrap();
    assert!(app.secret_status()["rtorrent_password"]);
    assert!(!serde_json::to_string(&app.settings().unwrap())
        .unwrap()
        .contains(&password));
    assert!(!db_tree_contains(
        dir.path(),
        &format!("\"rtorrent_password\":\"{password}\"")
    ));
    let (endpoint, _, socket) = scgi(0).await;
    let mut settings = app.settings().unwrap();
    settings.rtorrent_url = endpoint;
    app.save_settings(settings).unwrap();
    app.test_connection("rtorrent").await.unwrap();
    socket.abort();
    let mut legacy = serde_json::to_value(app.settings().unwrap()).unwrap();
    for key in ["downloader_kind", "rtorrent_url", "rtorrent_username"] {
        legacy.as_object_mut().unwrap().remove(key);
    }
    app.db.put("settings", "main", &legacy).unwrap();
    assert_eq!(
        app.settings().unwrap().downloader_kind,
        DownloaderKind::Qbittorrent
    );
    assert!(app.settings().unwrap().rtorrent_url.is_empty());
}

#[tokio::test]
async fn subscriptions_download_organize_scrape_and_refresh_through_the_shared_pipeline() {
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let state = rpc(&server, "/RPC2").await;
    state
        .lock()
        .unwrap()
        .methods
        .as_array_mut()
        .unwrap()
        .push(json!("d.directory.set"));
    let vault = Arc::new(MemoryVault::default());
    let app = engine(dir.path(), &server, vault.clone());
    search(&app, &server).await;
    app.set_secret("tmdb_token", "private-metadata").unwrap();
    app.set_secret("media_server_key", "private-server")
        .unwrap();
    let sub:Subscription=serde_json::from_value(json!({"id":"","media":media(),"query":"A Film 2026","min_seeders":1,"required":"1080p","excluded":"CAM","interval_minutes":60,"enabled":true,"last_run":null,"download_directory":"/remote/downloads"})).unwrap();
    app.save_subscription(sub).unwrap();
    app.run_subscriptions(true).await.unwrap();
    app.run_subscriptions(true).await.unwrap();
    assert_eq!(calls(&state, "load.start"), 1);
    let task = app.download_history().unwrap().tasks.remove(0);
    assert_eq!(
        task.requested_directory.as_deref(),
        Some("/remote/downloads")
    );
    assert!(state
        .lock()
        .unwrap()
        .calls
        .iter()
        .find(|call| method_name(call) == "load.start")
        .unwrap()
        .contains("d.directory.set=&quot;/remote/downloads&quot;"));
    assert_eq!(
        app.acquisitions().unwrap()[0].download_task_id.as_deref(),
        Some(task.id.as_str())
    );
    fs::create_dir(dir.path().join("Downloads")).unwrap();
    let source = dir.path().join("Downloads/A.Film.2026.mkv");
    fs::write(&source, b"rtorrent-video").unwrap();
    let mut settings = app.settings().unwrap();
    settings.path_mappings = vec![PathMapping {
        remote: "/remote/downloads".into(),
        local: dir.path().join("Downloads").to_string_lossy().into_owned(),
    }];
    settings.tmdb_url = server.uri();
    settings.media_server_url = server.uri();
    settings.postprocessing.enabled = true;
    settings.postprocessing.scrape = true;
    app.save_settings(settings).unwrap();
    state.lock().unwrap().torrents = json!([torrent(
        HASH,
        1024,
        &format!("moviepilot,{}", task.reference.as_ref().unwrap())
    )]);
    Mock::given(method("GET")).and(path("/movie/42")).respond_with(ResponseTemplate::new(200).set_body_json(json!({"id":42,"title":"A Film","original_title":"A Film","release_date":"2026-01-01","overview":"A plot","credits":{"cast":[],"crew":[]},"external_ids":{"imdb_id":"tt0000042"}}))).mount(&server).await;
    Mock::given(method("POST"))
        .and(path("/Library/Refresh"))
        .respond_with(ResponseTemplate::new(204))
        .expect(2)
        .mount(&server)
        .await;
    app.reconcile_downloads().await.unwrap();
    app.schedule_postprocessing().unwrap();
    let record = tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            if let Some(record) = app.postprocess_tasks().unwrap().into_iter().find(|r| {
                matches!(
                    r.state,
                    PostprocessState::Completed | PostprocessState::Review
                )
            }) {
                break record;
            }
            tokio::time::sleep(Duration::from_millis(10)).await
        }
    })
    .await
    .unwrap();
    assert_eq!(record.state, PostprocessState::Completed, "{record:?}");
    let task = app.download_history().unwrap().tasks.remove(0);
    assert!(task.organized_at.is_some());
    let item: LibraryItem = app
        .db
        .get("library", &task.library_item_ids[0])
        .unwrap()
        .unwrap();
    assert_eq!(fs::read(&item.path).unwrap(), b"rtorrent-video");
    assert_eq!(fs::read(source).unwrap(), b"rtorrent-video");
    assert!(
        fs::read_to_string(std::path::Path::new(&item.path).with_extension("nfo"))
            .unwrap()
            .contains("tt0000042")
    );
    drop(app);
    let app = Engine::with_vault(dir.path(), vault).unwrap();
    app.run_subscriptions(true).await.unwrap();
    app.schedule_postprocessing().unwrap();
    assert_eq!(
        app.postprocess_tasks().unwrap()[0].state,
        PostprocessState::Completed
    );
    assert_eq!(calls(&state, "load.start"), 1);
}

#[tokio::test]
async fn removal_uses_erase_preserves_files_and_never_retries_a_write() {
    let server = MockServer::start().await;
    let state = rpc(&server, "/RPC2").await;
    let provider = connect(&server).await;
    assert_eq!(
        provider.remove("all", false).await.unwrap_err().code,
        "validation"
    );
    assert_eq!(
        provider.remove(HASH, true).await.unwrap_err().code,
        "download_removal_unsupported"
    );
    assert_eq!(calls(&state, "d.erase"), 0);
    provider.remove(HASH, false).await.unwrap();
    state.lock().unwrap().write_status = 500;
    assert!(provider.remove(HASH, false).await.is_err());
    assert_eq!(calls(&state, "d.erase"), 2);
    let s = state.lock().unwrap();
    let request = s
        .calls
        .iter()
        .find(|v| method_name(v) == "d.erase")
        .unwrap();
    assert!(request.contains(&format!("<string>{}</string>", HASH.to_ascii_uppercase())));
    assert!(!request.contains("execute"));
}

#[tokio::test]
async fn mapped_rtorrent_source_deletion_requires_matching_files_and_confirmed_erasure() {
    use moviepilot_core::downloads::removal::DownloadRemovalState;
    let root = tempdir().unwrap();
    let downloads = tempdir().unwrap();
    let name = "A.Film.2026.mkv";
    let file = downloads.path().join(name);
    std::fs::write(&file, [7; 1024]).unwrap();
    let server = MockServer::start().await;
    let rpc_state = rpc(&server, "/RPC2").await;
    let app = engine(root.path(), &server, Arc::new(MemoryVault::default()));
    {
        let mut state = rpc_state.lock().unwrap();
        state.torrents = json!([torrent(HASH, 1024, "")]);
        state.file_rows = json!([[name, 1024, 1]]);
    }
    let unmapped = app.preview_download_removal(HASH).await.unwrap();
    assert!(!unmapped.delete_files_supported);
    let mut settings = app.settings().unwrap();
    settings.path_mappings.push(PathMapping {
        remote: "/remote/downloads".into(),
        local: downloads.path().display().to_string(),
    });
    app.save_settings(settings).unwrap();
    let reviewed = app.preview_download_removal(HASH).await.unwrap();
    assert!(reviewed.delete_files_supported);
    assert!(reviewed.local_source_path.unwrap().ends_with(name));
    std::fs::write(&file, b"replacement").unwrap();
    assert!(app
        .confirm_download_removal(&reviewed.id, true, true, true)
        .await
        .is_err());
    assert_eq!(calls(&rpc_state, "d.erase"), 0);
    std::fs::write(&file, [7; 1024]).unwrap();
    let reviewed = app.preview_download_removal(HASH).await.unwrap();
    let uncertain = app
        .confirm_download_removal(&reviewed.id, true, true, true)
        .await
        .unwrap();
    assert_eq!(uncertain.state, DownloadRemovalState::Review);
    assert!(file.is_file());
    {
        let mut state = rpc_state.lock().unwrap();
        state.torrents = json!([]);
    }
    let checked = app.check_download_removal(&uncertain.id).await.unwrap();
    assert_eq!(checked.state, DownloadRemovalState::Removed);
    assert_eq!(
        checked.error_code.as_deref(),
        Some("download_removal_source_uncertain")
    );
    assert!(file.is_file());
    assert_eq!(calls(&rpc_state, "d.erase"), 1);
    {
        let mut state = rpc_state.lock().unwrap();
        let mut directory = torrent(HASH, 1024, "");
        directory[7] = json!("/remote/downloads/Season");
        state.torrents = json!([directory]);
        state.file_rows = json!([["nested/Episode.mkv", 1024, 1]]);
        state.erase_observed = true;
    }
    let directory = downloads.path().join("Season");
    std::fs::create_dir_all(directory.join("nested")).unwrap();
    std::fs::write(directory.join("nested/Episode.mkv"), [8; 1024]).unwrap();
    std::fs::write(directory.join("Unrelated.txt"), b"keep").unwrap();
    assert!(
        !app.preview_download_removal(HASH)
            .await
            .unwrap()
            .delete_files_supported
    );
    std::fs::remove_file(directory.join("Unrelated.txt")).unwrap();
    let batch = app
        .preview_download_removal_batch(&[HASH.into()], None)
        .await
        .unwrap();
    assert!(batch.delete_files_supported);
    let result = app
        .confirm_download_removal_batch(&batch.id, true, true, true)
        .await
        .unwrap();
    assert_eq!(result.removals[0].state, DownloadRemovalState::Removed);
    assert!(result.removals[0].error_code.is_none());
    assert!(!directory.exists());
    assert!(file.exists());
    assert_eq!(calls(&rpc_state, "d.erase"), 2);
}

#[tokio::test]
async fn reviewed_file_selection_checks_readback_and_rejects_invalid_file_rows() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let state = rpc(&server, "/RPC2").await;
    let app = engine(root.path(), &server, Arc::new(MemoryVault::default()));
    state.lock().unwrap().file_rows = json!([
        ["First.mkv", 30, 2, 1, 4],
        ["Second.mkv", 40, 0, 0, 4],
        ["Extra.mkv", 10, 0, 0, 0]
    ]);
    let content = app.torrent_content(HASH, None).await.unwrap();
    assert_eq!(content.files[0].priority, 2);
    assert_eq!(content.files[0].progress_percent, Some(25));
    assert_eq!(content.files[1].progress_percent, Some(0));
    assert_eq!(content.files[2].progress_percent, None);
    state.lock().unwrap().file_rows[0][3] = json!(2);
    let later = app.torrent_content(HASH, None).await.unwrap();
    assert_eq!(later.files[0].progress_percent, Some(50));
    assert_eq!(later.revision, content.revision);
    let error = app
        .set_torrent_content(HASH, &content.revision, &[1], true, None)
        .await
        .unwrap_err();
    assert_eq!(error.code, "torrent_files_unconfirmed");
    {
        let mut rpc = state.lock().unwrap();
        let writes = rpc
            .calls
            .iter()
            .filter(|call| method_name(call) == "f.priority.set")
            .collect::<Vec<_>>();
        assert_eq!(writes.len(), 2);
        assert!(writes[0].contains(&format!("{}:f0", HASH.to_ascii_uppercase())));
        assert!(writes[1].contains(&format!("{}:f1", HASH.to_ascii_uppercase())));
        assert_eq!(
            rpc.calls
                .iter()
                .filter(|call| method_name(call) == "d.update_priorities")
                .count(),
            1
        );
        rpc.file_rows = json!([["First.mkv", 30, "invalid"]]);
    }
    assert_eq!(
        app.torrent_content(HASH, None).await.unwrap_err().code,
        "torrent_files_unavailable"
    );
    {
        let mut rpc = state.lock().unwrap();
        rpc.file_progress_fault = true;
        rpc.file_rows = json!([["First.mkv", 30, 2]]);
    }
    let legacy = app.torrent_content(HASH, None).await.unwrap();
    assert_eq!(legacy.files[0].progress_percent, None);
}

#[tokio::test]
async fn paused_episode_selection_sets_priorities_before_starting() {
    use moviepilot_core::downloads::selection::EpisodeFilePlan;
    let server = MockServer::start().await;
    let state = rpc(&server, "/RPC2").await;
    for method in [
        "load.raw",
        "f.multicall",
        "f.priority.set",
        "d.update_priorities",
    ] {
        state
            .lock()
            .unwrap()
            .methods
            .as_array_mut()
            .unwrap()
            .push(json!(method));
    }
    let bytes = episode_torrent();
    let hash = moviepilot_core::torrent::info_hash(&bytes).unwrap();
    let files = moviepilot_core::torrent::files(&bytes).unwrap();
    state.lock().unwrap().file_rows = json!(files
        .iter()
        .enumerate()
        .map(|(index, file)| json!([file.path, file.length, index]))
        .collect::<Vec<_>>());
    let provider = connect(&server).await;
    let mut release = release();
    release.info_hash = Some(hash.clone());
    provider
        .submit_episode_files(
            &release,
            &bytes,
            "moviepilot-fixture",
            None,
            &EpisodeFilePlan {
                wanted: vec![files[1].path.clone()],
                unwanted: vec![files[0].path.clone()],
            },
        )
        .await
        .unwrap();
    assert_eq!(calls(&state, "load.raw"), 1);
    assert_eq!(calls(&state, "load.raw_start"), 0);
    assert_eq!(calls(&state, "d.update_priorities"), 1);
    assert_eq!(calls(&state, "d.start"), 1);
    let priorities: Vec<_> = state
        .lock()
        .unwrap()
        .calls
        .iter()
        .filter(|call| method_name(call) == "f.priority.set")
        .cloned()
        .collect();
    assert_eq!(priorities.len(), 2);
    assert!(priorities[0].contains(&format!("{}:f0", hash.to_ascii_uppercase())));
    assert!(priorities[0].contains("<i8>0</i8>"));
    assert!(priorities[1].contains(&format!("{}:f1", hash.to_ascii_uppercase())));
    assert!(priorities[1].contains("<i8>1</i8>"));
}

#[tokio::test]
async fn paused_magnet_selection_loads_without_starting_until_priorities_are_set() {
    use moviepilot_core::{downloads::selection::plan_downloader_files, recognize::words::Words};
    let server = MockServer::start().await;
    let state = rpc(&server, "/RPC2").await;
    for method in [
        "load.normal",
        "f.multicall",
        "f.priority.set",
        "d.update_priorities",
    ] {
        state
            .lock()
            .unwrap()
            .methods
            .as_array_mut()
            .unwrap()
            .push(json!(method));
    }
    let hash = "4".repeat(40);
    state.lock().unwrap().file_rows = json!([["A.Show.S01E01.mkv"], ["A.Show.S01E02.mkv"]]);
    let provider = connect(&server).await;
    let mut release = release();
    release.download_url = format!("magnet:?xt=urn:btih:{hash}");
    let returned = provider
        .add_paused_link(&release, "moviepilot-fixture", None)
        .await
        .unwrap();
    assert_eq!(returned, hash);
    assert_eq!(calls(&state, "load.normal"), 1);
    assert_eq!(calls(&state, "load.start"), 0);
    let listed = provider.link_files(&returned).await.unwrap();
    let listed = listed
        .iter()
        .map(|(id, name)| (*id, name.as_str()))
        .collect::<Vec<_>>();
    let (wanted, unwanted) = plan_downloader_files(&listed, 1, &[2], &Words::new(&[]).unwrap())
        .unwrap()
        .unwrap();
    provider
        .assign_link_files(&returned, &wanted, &unwanted)
        .await
        .unwrap();
    provider.control(&returned, "resume").await.unwrap();
    assert_eq!(calls(&state, "d.start"), 1);
    let priorities: Vec<_> = state
        .lock()
        .unwrap()
        .calls
        .iter()
        .filter(|call| method_name(call) == "f.priority.set")
        .cloned()
        .collect();
    assert!(priorities[0].contains(&format!("{}:f0", hash.to_ascii_uppercase())));
    assert!(priorities[0].contains("<i8>0</i8>"));
    assert!(priorities[1].contains(&format!("{}:f1", hash.to_ascii_uppercase())));
}

fn episode_torrent() -> Vec<u8> {
    let entries = ["A.Show.S01E01.mkv", "A.Show.S01E02.mkv"]
        .into_iter()
        .map(|name| format!("d6:lengthi1e4:pathl{}:{name}ee", name.len()))
        .collect::<String>();
    format!("d4:infod5:filesl{entries}e4:name10:A.Show.S0112:piece lengthi16e6:pieces20:12345678901234567890ee")
        .into_bytes()
}
