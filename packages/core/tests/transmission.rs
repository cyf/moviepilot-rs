use base64::Engine as _;
use moviepilot_core::{
    models::*,
    providers::transmission::{rpc_endpoint, Transmission},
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
use wiremock::{
    matchers::{method, path},
    Mock, MockServer, ResponseTemplate,
};

const HASH: &str = "1111111111111111111111111111111111111111";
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
async fn torrent_file_submission_uses_metainfo_and_labels_without_forwarding_tracker_urls() {
    use base64::Engine as _;
    let server = MockServer::start().await;
    let state = rpc(&server, "/transmission/rpc").await;
    let metainfo=b"d4:infod6:lengthi5e4:name15:A.Film.2026.mkv12:piece lengthi16e6:pieces20:12345678901234567890ee";
    let hash = moviepilot_core::torrent::info_hash(metainfo).unwrap();
    state.lock().unwrap().add_body = json!({"torrent-added":{"hashString":hash}});
    let provider = Transmission::connect(client().unwrap(), &server.uri(), "", None)
        .await
        .unwrap();
    let release = Release {
        attributes: Default::default(),
        guid: "opaque-id".into(),
        title: "Film".into(),
        indexer: "Site".into(),
        description: String::new(),
        labels: vec![],
        download_url: "https://tracker.invalid/file?passkey=PRIVATE".into(),
        size: 5.,
        seeders: 1,
        protocol: "torrent".into(),
        info_hash: Some(hash),
    };
    provider
        .submit_torrent(
            &release,
            metainfo,
            "moviepilot-fixture",
            Some("/remote/电影 & TV"),
        )
        .await
        .unwrap();
    let add = state
        .lock()
        .unwrap()
        .calls
        .iter()
        .find(|v| v["method"] == "torrent-add")
        .unwrap()
        .clone();
    assert_eq!(
        base64::engine::general_purpose::STANDARD
            .decode(add["arguments"]["metainfo"].as_str().unwrap())
            .unwrap(),
        metainfo
    );
    assert!(add["arguments"].get("filename").is_none());
    assert_eq!(add["arguments"]["download-dir"], "/remote/电影 & TV");
    assert_eq!(
        add["arguments"]["labels"],
        json!(["moviepilot", "moviepilot-fixture"])
    );
    assert!(!add.to_string().contains("PRIVATE"));
    state.lock().unwrap().write_status = 500;
    assert!(provider
        .submit_torrent(&release, metainfo, "moviepilot-failed", None)
        .await
        .is_err());
    assert_eq!(
        state
            .lock()
            .unwrap()
            .calls
            .iter()
            .filter(|v| v["method"] == "torrent-add")
            .count(),
        2
    );
}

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
struct RpcState {
    calls: Vec<Value>,
    challenges: u32,
    challenge: u8,
    version: u32,
    expected_auth: Option<String>,
    torrents: Value,
    get_status: u16,
    get_body: Option<Value>,
    write_status: u16,
    add_body: Value,
    write_result: String,
    engine: Option<Weak<Engine>>,
    file_body: Option<Value>,
}
impl Default for RpcState {
    fn default() -> Self {
        Self {
            calls: vec![],
            challenges: 0,
            challenge: 0,
            version: 17,
            expected_auth: None,
            torrents: json!([]),
            get_status: 200,
            get_body: None,
            write_status: 200,
            add_body: json!({"torrent-added":{"hashString":HASH}}),
            write_result: "success".into(),
            engine: None,
            file_body: None,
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
            if let Some(auth) = &state.expected_auth {
                if request
                    .headers
                    .get("authorization")
                    .and_then(|v| v.to_str().ok())
                    != Some(auth.as_str())
                {
                    return ResponseTemplate::new(401);
                }
            }
            if state.challenge != 0
                || request
                    .headers
                    .get("X-Transmission-Session-Id")
                    .and_then(|v| v.to_str().ok())
                    != Some("fixture-session")
            {
                state.challenges += 1;
                return if state.challenge == 1 {
                    ResponseTemplate::new(409)
                } else {
                    ResponseTemplate::new(409)
                        .insert_header("X-Transmission-Session-Id", "fixture-session")
                };
            }
            let body: Value = serde_json::from_slice(&request.body).unwrap();
            state.calls.push(body.clone());
            let name = body["method"].as_str().unwrap();
            let arguments = match name {
                "session-get" => json!({"rpc-version":state.version,"version":"4.0.6"}),
                "torrent-get" => {
                    if state.get_status != 200 {
                        return ResponseTemplate::new(state.get_status);
                    }
                    let wants_files = body["arguments"]["fields"]
                        .as_array()
                        .is_some_and(|fields| fields.iter().any(|field| field == "files"));
                    if wants_files {
                        state
                            .file_body
                            .clone()
                            .unwrap_or_else(|| json!({"torrents":[]}))
                    } else if let Some(body) = &state.get_body {
                        return ResponseTemplate::new(200).set_body_json(body);
                    } else {
                        json!({"torrents":state.torrents})
                    }
                }
                "torrent-add" => {
                    if let Some(engine) = state.engine.as_ref().and_then(Weak::upgrade) {
                        let task = engine
                            .download_history()
                            .unwrap()
                            .tasks
                            .into_iter()
                            .find(|t| t.state == DownloadTaskState::Submitting)
                            .unwrap();
                        assert_eq!(
                            body["arguments"]["labels"],
                            json!(["moviepilot", task.reference.unwrap()])
                        );
                        assert_eq!(
                            engine
                                .db
                                .list::<Job>("jobs")
                                .unwrap()
                                .iter()
                                .filter(|j| j.state == "running")
                                .count(),
                            1
                        );
                    }
                    if state.write_status != 200 {
                        return ResponseTemplate::new(state.write_status);
                    }
                    state.add_body.clone()
                }
                "torrent-set" => {
                    if state.write_status != 200 {
                        return ResponseTemplate::new(state.write_status);
                    }
                    let hash = body["arguments"]["ids"][0].as_str().unwrap_or_default();
                    let position = body["arguments"]["queuePosition"].as_i64();
                    if let (Some(position), Some(torrents)) =
                        (position, state.torrents.as_array_mut())
                    {
                        for torrent in torrents {
                            if torrent["hashString"]
                                .as_str()
                                .is_some_and(|value| value == hash)
                            {
                                torrent["queuePosition"] = json!(position);
                            }
                        }
                    }
                    json!({})
                }
                "torrent-start" | "torrent-stop" | "torrent-remove" => {
                    if state.write_status != 200 {
                        return ResponseTemplate::new(state.write_status);
                    }
                    json!({})
                }
                _ => panic!("Unexpected RPC method: {name}"),
            };
            let result = if matches!(
                name,
                "torrent-add" | "torrent-set" | "torrent-start" | "torrent-stop" | "torrent-remove"
            ) {
                &state.write_result
            } else {
                "success"
            };
            ResponseTemplate::new(200)
                .set_body_json(json!({"arguments":arguments,"result":result,"tag":body["tag"]}))
        })
        .mount(server)
        .await;
    state
}
fn torrent(hash: &str, status: u32, progress: f64, labels: &[&str]) -> Value {
    json!({"hashString":hash,"name":"A.Film.2026.mkv","status":status,"percentDone":progress,
        "totalSize":1024,"rateDownload":102,"downloadDir":"/remote/downloads","labels":labels,
        "error":0,"leftUntilDone":if progress>=1.0{0}else{512},"metadataPercentComplete":1.0})
}
fn release() -> Release {
    serde_json::from_value(json!({"guid":"test","title":"A Film","indexer":"Test","download_url":"https://private.invalid/download?passkey=private-release","size":1024,"seeders":2,"protocol":"torrent"})).unwrap()
}
fn media() -> Media {
    serde_json::from_value(json!({"id":42,"kind":"movie","title":"A Film","original_title":"A Film","year":"2026","overview":"","poster":null,"backdrop":null,"rating":8})).unwrap()
}
async fn connect(server: &MockServer) -> Transmission {
    Transmission::connect(client().unwrap(), &server.uri(), "", None)
        .await
        .unwrap()
}
async fn engine(
    root: &std::path::Path,
    server: &MockServer,
    vault: Arc<MemoryVault>,
) -> Arc<Engine> {
    let engine = Engine::with_vault(root, vault).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.downloader_kind = DownloaderKind::Transmission;
    settings.transmission_url = server.uri();
    settings.prowlarr_url = server.uri();
    settings.library_path = root.join("Library").to_string_lossy().into_owned();
    engine.save_settings(settings).unwrap();
    engine
        .set_secret("prowlarr_key", "private-indexer")
        .unwrap();
    engine
}
async fn search(engine: &Engine, server: &MockServer) -> String {
    Mock::given(method("GET")).and(path("/api/v1/search")).respond_with(ResponseTemplate::new(200)
        .set_body_json(json!([{"guid":"private-guid","title":"A Film 2026 1080p WEB-DL","downloadUrl":"https://tracker.invalid/download?passkey=private-release","seeders":5,"size":1024,"protocol":"torrent","indexer":"Test"}])))
        .mount(server).await;
    engine.search("A Film").await.unwrap().remove(0).guid
}
fn calls(state: &Arc<Mutex<RpcState>>, name: &str) -> usize {
    state
        .lock()
        .unwrap()
        .calls
        .iter()
        .filter(|v| v["method"] == name)
        .count()
}

#[tokio::test]
async fn rpc_endpoint_authentication_session_and_version_are_explicit() {
    assert_eq!(
        rpc_endpoint("http://localhost:9091").unwrap(),
        "http://localhost:9091/transmission/rpc"
    );
    assert_eq!(
        rpc_endpoint("http://localhost:9091/transmission/rpc/").unwrap(),
        "http://localhost:9091/transmission/rpc"
    );
    for url in [
        "ftp://example.org",
        "https://user:private@example.org/rpc",
        "https://example.org/rpc?token=private",
        "https://example.org/rpc#private",
    ] {
        assert_eq!(rpc_endpoint(url).unwrap_err().code, "configuration");
    }
    let server = MockServer::start().await;
    let state = rpc(&server, "/proxy/rpc").await;
    let password = uuid::Uuid::new_v4().simple().to_string();
    let wrong_password = uuid::Uuid::new_v4().simple().to_string();
    state.lock().unwrap().expected_auth = Some(format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(format!("user:{password}"))
    ));
    let provider = Transmission::connect(
        client().unwrap(),
        &format!("{}/proxy/rpc/", server.uri()),
        "user",
        Some(password.clone()),
    )
    .await
    .unwrap();
    provider.downloads().await.unwrap();
    assert_eq!(state.lock().unwrap().challenges, 1);
    assert_eq!(calls(&state, "session-get"), 1);
    assert_eq!(calls(&state, "torrent-get"), 1);
    let error = Transmission::connect(
        client().unwrap(),
        &format!("{}/proxy/rpc", server.uri()),
        "user",
        Some(wrong_password.clone()),
    )
    .await
    .err()
    .unwrap();
    assert_eq!(error.code, "authentication");
    assert!(!error.message.contains(&wrong_password));
    state.lock().unwrap().version = 16;
    assert_eq!(
        Transmission::connect(
            client().unwrap(),
            &format!("{}/proxy/rpc", server.uri()),
            "user",
            Some(password)
        )
        .await
        .err()
        .unwrap()
        .code,
        "downloader_version"
    );
}

#[tokio::test]
async fn transmission_41_negotiates_json_rpc_and_keeps_download_semantics() {
    use moviepilot_core::downloads::settings::{TorrentOperation, TorrentSettingsPatch};
    use moviepilot_core::providers::TorrentAdd;

    let server = MockServer::start().await;
    let torrent = json!({
        "hash_string":HASH, "name":"Film.mkv", "download_dir":"/media",
        "percent_done":1.0, "status":6, "metadata_percent_complete":1.0,
        "left_until_done":0, "total_size":10, "rate_download":0, "error":0,
        "labels":["moviepilot"], "queue_position":1, "download_limit":32, "download_limited":true,
        "upload_limit":0, "upload_limited":false, "seed_ratio_mode":0,
        "seed_ratio_limit":0, "seed_idle_mode":0, "seed_idle_limit":0,
        "trackers":[{"announce":"https://tracker.invalid/announce"}],
        "files":[{"name":"Film.mkv", "length":10, "bytes_completed":10}],
        "file_stats":[{"wanted":true}]
    });
    Mock::given(method("POST"))
        .and(path("/transmission/rpc"))
        .respond_with(move |request: &wiremock::Request| {
            let body: Value = serde_json::from_slice(&request.body).unwrap();
            if !request.headers.contains_key("X-Transmission-Session-Id") {
                assert_eq!(body["method"], "session-get");
                return ResponseTemplate::new(409)
                    .insert_header("X-Transmission-Session-Id", "modern-session")
                    .insert_header("X-Transmission-Rpc-Version", "6.0.0");
            }
            assert_eq!(body["jsonrpc"], "2.0");
            assert_eq!(body["id"], 1);
            assert!(body.get("arguments").is_none());
            assert!(body.get("tag").is_none());
            let params = &body["params"];
            assert!(params.is_object());
            let result = match body["method"].as_str().unwrap() {
                "session_get" => json!({"rpc_version_semver":"6.0.0","units":{"speed_bytes":1024}}),
                "torrent_get" => {
                    let fields = params["fields"].as_array().unwrap();
                    let torrent = fields
                        .iter()
                        .map(|field| {
                            let name = field.as_str().unwrap();
                            (name.into(), torrent.get(name).unwrap().clone())
                        })
                        .collect::<serde_json::Map<_, _>>();
                    json!({"torrents":[torrent]})
                }
                "session_stats" => json!({"download_speed":2,"upload_speed":3,
                    "current_stats":{"downloaded_bytes":4,"uploaded_bytes":5}}),
                "torrent_add" => {
                    assert_eq!(params["download_dir"], "/incoming");
                    assert_eq!(params["labels"], json!(["moviepilot", "fixture-label"]));
                    assert_eq!(params["filename"], format!("magnet:?xt=urn:btih:{HASH}"));
                    json!({"torrent_added":{"hash_string":HASH}})
                }
                "torrent_set" => {
                    assert_eq!(params["ids"], json!([HASH]));
                    if let Some(limit) = params.get("download_limit") {
                        assert_eq!(*limit, 64);
                        assert_eq!(params["download_limited"], true);
                    } else {
                        assert_eq!(params["files_wanted"], json!([0]));
                        assert_eq!(params["files_unwanted"], json!([1]));
                    }
                    json!({})
                }
                "torrent_stop" => {
                    return ResponseTemplate::new(200).set_body_json(json!({
                        "jsonrpc":"2.0", "id":1,
                        "error":{"code":1,"message":"private-tracker-token"}
                    }));
                }
                "torrent_start" => return ResponseTemplate::new(503),
                "torrent_remove" => {
                    assert_eq!(params["delete_local_data"], false);
                    json!({})
                }
                name => panic!("unexpected Transmission method {name}"),
            };
            ResponseTemplate::new(200)
                .set_body_json(json!({"jsonrpc":"2.0","id":1,"result":result}))
        })
        .mount(&server)
        .await;
    let provider = connect(&server).await;
    let downloads = provider.snapshot().await.unwrap();
    assert_eq!(downloads[0].content_path, "/media/Film.mkv");
    assert_eq!(downloads[0].state, "uploading");
    assert_eq!(
        provider.transfer_statistics().await.unwrap().downloaded,
        4.0
    );
    let settings = provider.torrent_settings(HASH).await.unwrap();
    assert_eq!(settings.speed_unit, "KiB/s");
    assert_eq!(settings.download_limit, 32);
    provider
        .update_torrent(
            &settings,
            &TorrentSettingsPatch {
                download_limit: Some(64),
                ..Default::default()
            },
            TorrentOperation::DownloadLimit,
        )
        .await
        .unwrap();
    assert_eq!(
        provider.content_files(HASH).await.unwrap()[0].progress_percent,
        Some(100)
    );
    provider.assign_link_files(HASH, &[0], &[1]).await.unwrap();
    let mut release = release();
    release.download_url = format!("magnet:?xt=urn:btih:{HASH}");
    provider
        .submit_link_with(
            &release,
            TorrentAdd {
                reference: "fixture-label",
                directory: Some("/incoming"),
                labels: &[],
            },
        )
        .await
        .unwrap();
    let error = provider.control(HASH, "pause").await.unwrap_err();
    assert_eq!(error.code, "download_rejected");
    assert!(!error.message.contains("private-tracker-token"));
    assert_eq!(
        provider.control(HASH, "resume").await.unwrap_err().code,
        "service_unavailable"
    );
    provider.remove(HASH, false).await.unwrap();
    let requests = server.received_requests().await.unwrap();
    assert_eq!(
        requests
            .iter()
            .filter(|request| {
                serde_json::from_slice::<Value>(&request.body).unwrap()["method"] == "torrent_start"
            })
            .count(),
        1
    );
}

#[tokio::test]
async fn transmission_can_negotiate_json_rpc_when_the_proxy_strips_the_version_header() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/transmission/rpc"))
        .respond_with(|request: &wiremock::Request| {
            if !request.headers.contains_key("X-Transmission-Session-Id") {
                return ResponseTemplate::new(409)
                    .insert_header("X-Transmission-Session-Id", "proxy-session");
            }
            let body: Value = serde_json::from_slice(&request.body).unwrap();
            match body["method"].as_str().unwrap() {
                "session-get" => ResponseTemplate::new(200).set_body_json(json!({
                    "jsonrpc":"2.0","id":null,
                    "error":{"code":-32600,"message":"Invalid Request"}
                })),
                "session_get" => ResponseTemplate::new(200).set_body_json(json!({
                    "jsonrpc":"2.0","id":1,"result":{"rpc_version_semver":"6.0.1"}
                })),
                method => panic!("unexpected Transmission method {method}"),
            }
        })
        .expect(3)
        .mount(&server)
        .await;
    connect(&server).await;
}

#[tokio::test]
async fn failed_session_negotiation_is_bounded_and_reads_retry_but_writes_do_not() {
    let server = MockServer::start().await;
    let state = rpc(&server, "/transmission/rpc").await;
    state.lock().unwrap().challenge = 1;
    assert_eq!(
        Transmission::connect(client().unwrap(), &server.uri(), "", None)
            .await
            .err()
            .unwrap()
            .code,
        "download_session"
    );
    assert_eq!(state.lock().unwrap().challenges, 1);
    state.lock().unwrap().challenge = 2;
    assert_eq!(
        Transmission::connect(client().unwrap(), &server.uri(), "", None)
            .await
            .err()
            .unwrap()
            .code,
        "download_session"
    );
    assert_eq!(state.lock().unwrap().challenges, 3);
    state.lock().unwrap().challenge = 0;
    let provider = connect(&server).await;
    state.lock().unwrap().get_status = 503;
    assert_eq!(
        provider.snapshot().await.unwrap_err().code,
        "service_unavailable"
    );
    assert_eq!(calls(&state, "torrent-get"), 3);
    state.lock().unwrap().write_status = 503;
    assert_eq!(
        provider.submit(&release()).await.unwrap_err().code,
        "service_unavailable"
    );
    assert_eq!(calls(&state, "torrent-add"), 1);
    assert_eq!(
        provider.control(HASH, "pause").await.unwrap_err().code,
        "service_unavailable"
    );
    assert_eq!(calls(&state, "torrent-stop"), 1);
    let timeout_client = reqwest::Client::builder()
        .timeout(Duration::from_millis(15))
        .build()
        .unwrap();
    let slow = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_delay(Duration::from_millis(100)))
        .mount(&slow)
        .await;
    assert_eq!(
        Transmission::connect(timeout_client, &slow.uri(), "", None)
            .await
            .err()
            .unwrap()
            .code,
        "timeout"
    );
}

#[tokio::test]
async fn all_states_labels_remote_paths_and_controls_map_through_the_shared_contract() {
    let server = MockServer::start().await;
    let state = rpc(&server, "/transmission/rpc").await;
    let provider = connect(&server).await;
    for (status, progress, expected) in [
        (0, 0.5, "pausedDL"),
        (0, 1.0, "pausedUP"),
        (1, 1.0, "checkingDL"),
        (2, 1.0, "checkingDL"),
        (3, 1.0, "queuedDL"),
        (4, 1.0, "downloading"),
        (5, 1.0, "queuedUP"),
        (6, 1.0, "uploading"),
        (6, 0.5, "unknown"),
        (99, 1.0, "unknown"),
    ] {
        state.lock().unwrap().torrents = json!([torrent(
            HASH,
            status,
            progress,
            &["moviepilot", "moviepilot-reference"]
        )]);
        let result = provider.downloads().await.unwrap().remove(0);
        assert_eq!(result.state, expected);
        assert_eq!(result.content_path, "/remote/downloads/A.Film.2026.mkv");
        assert_eq!(result.tags, vec!["moviepilot", "moviepilot-reference"]);
    }
    let mut value = torrent(HASH, 6, 1.0, &["moviepilot"]);
    value["error"] = json!(3);
    state.lock().unwrap().torrents = json!([value]);
    assert_eq!(provider.downloads().await.unwrap()[0].state, "error");
    let mut value = torrent(HASH, 4, 0.0, &["moviepilot"]);
    value["metadataPercentComplete"] = json!(0.2);
    state.lock().unwrap().torrents = json!([value]);
    assert_eq!(provider.downloads().await.unwrap()[0].state, "metaDL");
    let mut value = torrent(HASH, 6, 1.0, &["moviepilot"]);
    value["downloadDir"] = json!("Z:\\Downloads");
    state.lock().unwrap().torrents = json!([value, torrent(OTHER, 6, 1.0, &["other"])]);
    assert_eq!(
        provider.downloads().await.unwrap()[0].content_path,
        "Z:/Downloads/A.Film.2026.mkv"
    );
    assert_eq!(provider.downloads().await.unwrap().len(), 1);
    assert_eq!(provider.snapshot().await.unwrap().len(), 2);
    provider.control(HASH, "pause").await.unwrap();
    provider.control(HASH, "resume").await.unwrap();
    assert_eq!(calls(&state, "torrent-stop"), 1);
    assert_eq!(calls(&state, "torrent-start"), 1);
    assert_eq!(
        provider.control(HASH, "delete").await.unwrap_err().code,
        "validation"
    );
    assert_eq!(
        provider.control("invalid", "pause").await.unwrap_err().code,
        "validation"
    );
}

#[tokio::test]
async fn transmission_queue_priority_uses_reported_positions_and_single_writes() {
    let server = MockServer::start().await;
    let state = rpc(&server, "/transmission/rpc").await;
    let provider = connect(&server).await;
    let mut first = torrent(HASH, 4, 0.5, &["moviepilot"]);
    first["queuePosition"] = json!(1);
    let mut second = torrent(OTHER, 4, 0.5, &["moviepilot"]);
    second["queuePosition"] = json!(2);
    let mut inactive = torrent(&"3".repeat(40), 0, 0.0, &["moviepilot"]);
    inactive["queuePosition"] = json!(-1);
    state.lock().unwrap().torrents = json!([first, second, inactive]);

    provider.queue_control(HASH, "bottom").await.unwrap();
    provider.queue_control(HASH, "up").await.unwrap();
    provider.queue_control(HASH, "top").await.unwrap();
    let calls = state.lock().unwrap().calls.clone();
    let sets = calls
        .iter()
        .filter(|call| call["method"] == "torrent-set")
        .map(|call| call["arguments"].clone())
        .collect::<Vec<_>>();
    assert_eq!(
        sets,
        vec![
            json!({"ids":[HASH],"queuePosition":3}),
            json!({"ids":[HASH],"queuePosition":2}),
            json!({"ids":[HASH],"queuePosition":0}),
        ]
    );
    assert_eq!(
        calls
            .iter()
            .filter(|call| call["method"] == "torrent-get")
            .count(),
        3
    );
    state.lock().unwrap().torrents = json!([]);
    assert_eq!(
        provider.queue_control(HASH, "down").await.unwrap_err().code,
        "download_queue_state"
    );
}

#[tokio::test]
async fn malformed_oversized_and_duplicate_snapshots_cannot_publish_partial_observations() {
    let server = MockServer::start().await;
    let state = rpc(&server, "/transmission/rpc").await;
    let provider = connect(&server).await;
    for (field, value) in [
        ("hashString", json!("bad")),
        ("percentDone", json!(1.1)),
        ("labels", json!(null)),
        ("labels", json!([5])),
        ("name", json!("../outside.mkv")),
        ("leftUntilDone", json!(-1)),
        ("metadataPercentComplete", json!(2.0)),
    ] {
        let mut value_torrent = torrent(HASH, 6, 1.0, &["moviepilot"]);
        value_torrent[field] = value;
        state.lock().unwrap().torrents = json!([value_torrent]);
        assert_eq!(
            provider.snapshot().await.unwrap_err().code,
            "download_response"
        );
    }
    state.lock().unwrap().torrents = json!([
        torrent(HASH, 6, 1.0, &["moviepilot"]),
        torrent(HASH, 6, 1.0, &[])
    ]);
    assert_eq!(
        provider.snapshot().await.unwrap_err().code,
        "download_response"
    );
    for invalid in [
        json!({}),
        json!({"result":"success","arguments":{},"tag":2}),
        json!({"result":"success","arguments":{"torrents":null},"tag":1}),
        json!({"result":"private-release","arguments":{},"tag":1}),
    ] {
        state.lock().unwrap().get_body = Some(invalid);
        let error = provider.snapshot().await.unwrap_err();
        assert!(["download_response", "download_rpc"].contains(&error.code.as_str()));
        assert!(!error.message.contains("private-release"));
    }
    state.lock().unwrap().get_body = Some(
        json!({"result":"success","arguments":{"torrents":[],"padding":"x".repeat(16*1024*1024)},"tag":1}),
    );
    assert_eq!(
        provider.snapshot().await.unwrap_err().code,
        "download_response"
    );
}

#[tokio::test]
async fn url_only_download_tracks_labels_after_restart_and_organizes_mapped_files() {
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let state = rpc(&server, "/transmission/rpc").await;
    let vault = Arc::new(MemoryVault::default());
    let app = engine(dir.path(), &server, vault.clone()).await;
    state.lock().unwrap().engine = Some(Arc::downgrade(&app));
    let release = search(&app, &server).await;
    app.submit(&release, Some(media())).await.unwrap();
    let task = app.download_history().unwrap().tasks.remove(0);
    assert_eq!(task.state, DownloadTaskState::Awaiting);
    assert_eq!(
        app.submit(&release, None).await.unwrap_err().code,
        "duplicate"
    );
    fs::create_dir(dir.path().join("Downloads")).unwrap();
    let source = dir.path().join("Downloads/A.Film.2026.mkv");
    fs::write(&source, b"video").unwrap();
    let mut settings = app.settings().unwrap();
    settings.path_mappings = vec![PathMapping {
        remote: "/remote/downloads".into(),
        local: dir.path().join("Downloads").to_string_lossy().into_owned(),
    }];
    app.save_settings(settings).unwrap();
    let reference = task.reference.as_deref().unwrap();
    state.lock().unwrap().torrents = json!([torrent(HASH, 4, 0.5, &["moviepilot", reference])]);
    app.reconcile_downloads().await.unwrap();
    assert_eq!(
        app.download_history().unwrap().tasks[0].state,
        DownloadTaskState::Downloading
    );
    drop(app);
    let app = Engine::with_vault(dir.path(), vault).unwrap();
    state.lock().unwrap().torrents = json!([torrent(HASH, 5, 1.0, &["moviepilot", reference])]);
    app.reconcile_downloads().await.unwrap();
    assert_eq!(
        app.download_history().unwrap().tasks[0].state,
        DownloadTaskState::Completed
    );
    let plan = app.preview_organization(HASH, media()).await.unwrap();
    assert_eq!(plan.entries.len(), 1);
    let destination = plan.entries[0].destination.clone();
    app.execute_organization(&plan.id).await.unwrap();
    assert_eq!(fs::read(destination).unwrap(), b"video");
    assert_eq!(fs::read(source).unwrap(), b"video");
    assert!(app.download_history().unwrap().tasks[0]
        .organized_at
        .is_some());
    assert_eq!(calls(&state, "torrent-add"), 1);
    let documents: String = app
        .db
        .list::<Value>("download_tasks")
        .unwrap()
        .iter()
        .map(Value::to_string)
        .collect();
    assert!(!documents.contains("private-release"));
    assert!(!documents.contains("private-indexer"));
}

#[tokio::test]
async fn duplicate_adds_and_uncertain_writes_require_review_and_never_repeat_on_restart() {
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let state = rpc(&server, "/transmission/rpc").await;
    let vault = Arc::new(MemoryVault::default());
    let app = engine(dir.path(), &server, vault.clone()).await;
    let release = search(&app, &server).await;
    state.lock().unwrap().add_body = json!({"torrent-duplicate":{"hashString":HASH}});
    assert_eq!(
        app.submit(&release, Some(media())).await.unwrap_err().code,
        "download_present"
    );
    let task = app.download_history().unwrap().tasks.remove(0);
    assert_eq!(task.state, DownloadTaskState::Uncertain);
    state.lock().unwrap().torrents = json!([torrent(HASH, 6, 1.0, &[])]);
    assert_eq!(
        app.bind_download(&task.id, HASH).await.unwrap_err().code,
        "download_category"
    );
    state.lock().unwrap().torrents = json!([torrent(HASH, 6, 1.0, &["moviepilot"])]);
    app.bind_download(&task.id, HASH).await.unwrap();
    assert_eq!(
        app.allow_download_retry(&task.id, true)
            .await
            .unwrap_err()
            .code,
        "download_present"
    );
    drop(app);
    let app = Engine::with_vault(dir.path(), vault).unwrap();
    app.reconcile_downloads().await.unwrap();
    assert_eq!(
        app.download_history().unwrap().tasks[0].state,
        DownloadTaskState::Completed
    );
    assert_eq!(
        app.submit(&release, None).await.unwrap_err().code,
        "expired_search"
    );
    assert_eq!(calls(&state, "torrent-add"), 1);

    let dir = tempdir().unwrap();
    let app = engine(dir.path(), &server, Arc::new(MemoryVault::default())).await;
    let release = search(&app, &server).await;
    state.lock().unwrap().write_status = 503;
    assert_eq!(
        app.submit(&release, None).await.unwrap_err().code,
        "service_unavailable"
    );
    assert_eq!(
        app.download_history().unwrap().tasks[0].state,
        DownloadTaskState::Uncertain
    );
    assert_eq!(calls(&state, "torrent-add"), 2);
}

#[tokio::test]
async fn provider_switching_at_the_same_address_cannot_adopt_an_old_task_or_release_its_claim() {
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let state = rpc(&server, "/transmission/rpc").await;
    let app = engine(dir.path(), &server, Arc::new(MemoryVault::default())).await;
    let release = search(&app, &server).await;
    app.submit(&release, None).await.unwrap();
    let task = app.download_history().unwrap().tasks.remove(0);
    let key = task.connection_key.clone();
    state.lock().unwrap().torrents = json!([torrent(
        HASH,
        6,
        1.0,
        &["moviepilot", task.reference.as_deref().unwrap()]
    )]);
    Mock::given(method("POST"))
        .and(path("/api/v2/auth/login"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v2/torrents/info"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .mount(&server)
        .await;
    let mut settings = app.settings().unwrap();
    settings.downloader_kind = DownloaderKind::Qbittorrent;
    settings.qbittorrent_url = server.uri();
    app.save_settings(settings).unwrap();
    let password = uuid::Uuid::new_v4().simple().to_string();
    app.set_secret("qbittorrent_password", &password).unwrap();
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
    settings.transmission_url = format!("{}/transmission/rpc/", server.uri());
    app.save_settings(settings).unwrap();
    app.reconcile_downloads().await.unwrap();
    assert_eq!(app.download_history().unwrap().tasks[0].connection_key, key);
    assert_eq!(
        app.download_history().unwrap().tasks[0].state,
        DownloadTaskState::Completed
    );
}

#[tokio::test]
async fn failed_checks_preserve_accepted_progress_and_removed_labels_require_review() {
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let state = rpc(&server, "/transmission/rpc").await;
    let app = engine(dir.path(), &server, Arc::new(MemoryVault::default())).await;
    let release = search(&app, &server).await;
    app.submit(&release, None).await.unwrap();
    let task = app.download_history().unwrap().tasks.remove(0);
    state.lock().unwrap().torrents = json!([torrent(
        HASH,
        4,
        0.5,
        &["moviepilot", task.reference.as_deref().unwrap()]
    )]);
    app.reconcile_downloads().await.unwrap();
    state.lock().unwrap().get_status = 401;
    assert_eq!(
        app.reconcile_downloads().await.unwrap_err().code,
        "authentication"
    );
    assert_eq!(app.download_history().unwrap().tasks[0].progress, 0.5);
    state.lock().unwrap().get_status = 200;
    state.lock().unwrap().torrents =
        json!([torrent(HASH, 6, 1.0, &[task.reference.as_deref().unwrap()])]);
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
}

#[tokio::test]
async fn legacy_profiles_keep_qbittorrent_and_transmission_credentials_never_enter_sqlite() {
    let dir = tempdir().unwrap();
    let vault = Arc::new(MemoryVault::default());
    let app = Engine::with_vault(dir.path(), vault.clone()).unwrap();
    let mut value = serde_json::to_value(app.settings().unwrap()).unwrap();
    for key in [
        "downloader_kind",
        "transmission_url",
        "transmission_username",
    ] {
        value.as_object_mut().unwrap().remove(key);
    }
    app.db.put("settings", "main", &value).unwrap();
    assert_eq!(
        app.settings().unwrap().downloader_kind,
        DownloaderKind::Qbittorrent
    );
    assert!(app.settings().unwrap().transmission_url.is_empty());
    let server = MockServer::start().await;
    let state = rpc(&server, "/transmission/rpc").await;
    let password = uuid::Uuid::new_v4().simple().to_string();
    state.lock().unwrap().expected_auth = Some(format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(format!("user:{password}"))
    ));
    let mut settings = app.settings().unwrap();
    settings.downloader_kind = DownloaderKind::Transmission;
    settings.transmission_url = server.uri();
    settings.transmission_username = "user".into();
    app.save_settings(settings).unwrap();
    assert_eq!(
        app.test_connection("downloader").await.unwrap_err().code,
        "credentials"
    );
    app.set_secret("transmission_password", &password).unwrap();
    app.test_connection("downloader").await.unwrap();
    assert!(app.secret_status()["transmission_password"]);
    drop(app);
    let app = Engine::with_vault(dir.path(), vault).unwrap();
    app.test_connection("transmission").await.unwrap();
    assert!(!db_tree_contains(
        dir.path(),
        &format!("\"transmission_password\":\"{password}\"")
    ));
    assert!(!serde_json::to_string(&app.settings().unwrap())
        .unwrap()
        .contains(&password));
}

#[tokio::test]
async fn subscriptions_reconcile_and_automatically_organize_scrape_and_refresh_with_transmission() {
    let dir = tempdir().unwrap();
    let server = MockServer::start().await;
    let state = rpc(&server, "/transmission/rpc").await;
    let vault = Arc::new(MemoryVault::default());
    let app = engine(dir.path(), &server, vault.clone()).await;
    search(&app, &server).await;
    app.set_secret("tmdb_token", "private-metadata").unwrap();
    app.set_secret("media_server_key", "private-server")
        .unwrap();
    let sub: Subscription = serde_json::from_value(json!({"id":"","media":media(),"query":"A Film 2026","min_seeders":1,"required":"1080p","excluded":"CAM","interval_minutes":60,"enabled":true,"last_run":null,"download_directory":"/remote/downloads"})).unwrap();
    app.save_subscription(sub).unwrap();
    app.run_subscriptions(true).await.unwrap();
    app.run_subscriptions(true).await.unwrap();
    assert_eq!(calls(&state, "torrent-add"), 1);
    let task = app.download_history().unwrap().tasks.remove(0);
    assert_eq!(
        task.requested_directory.as_deref(),
        Some("/remote/downloads")
    );
    assert_eq!(
        state
            .lock()
            .unwrap()
            .calls
            .iter()
            .find(|call| call["method"] == "torrent-add")
            .unwrap()["arguments"]["download-dir"],
        "/remote/downloads"
    );
    assert_eq!(
        app.acquisitions().unwrap()[0].download_task_id.as_deref(),
        Some(task.id.as_str())
    );
    fs::create_dir(dir.path().join("Downloads")).unwrap();
    let source = dir.path().join("Downloads/A.Film.2026.mkv");
    fs::write(&source, b"transmission-video").unwrap();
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
        6,
        1.0,
        &["moviepilot", task.reference.as_deref().unwrap()]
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
            tokio::time::sleep(Duration::from_millis(10)).await;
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
    assert_eq!(fs::read(&item.path).unwrap(), b"transmission-video");
    assert_eq!(fs::read(source).unwrap(), b"transmission-video");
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
    assert_eq!(calls(&state, "torrent-add"), 1);
    assert_eq!(app.dashboard().unwrap().library_items, 1);
}

#[tokio::test]
async fn removal_contract_preserves_files_unless_requested_and_never_retries_a_write() {
    let server = MockServer::start().await;
    let state = rpc(&server, "/transmission/rpc").await;
    let provider = connect(&server).await;
    assert_eq!(
        provider.remove("all", true).await.unwrap_err().code,
        "validation"
    );
    provider.remove(HASH, false).await.unwrap();
    provider.remove(HASH, true).await.unwrap();
    state.lock().unwrap().write_status = 500;
    assert!(provider.remove(HASH, false).await.is_err());
    let calls = state
        .lock()
        .unwrap()
        .calls
        .iter()
        .filter(|v| v["method"] == "torrent-remove")
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(calls.len(), 3);
    assert_eq!(
        calls[0]["arguments"],
        json!({"ids":[HASH],"delete-local-data":false})
    );
    assert_eq!(calls[1]["arguments"]["delete-local-data"], true);
}

#[tokio::test]
async fn torrent_file_progress_uses_completed_bytes_and_omits_invalid_totals() {
    let server = MockServer::start().await;
    let state = rpc(&server, "/transmission/rpc").await;
    state.lock().unwrap().file_body = Some(json!({"torrents":[{
        "hashString": HASH,
        "files": [
            {"name":"Half.mkv","length":40,"bytesCompleted":20},
            {"name":"Done.mkv","length":20,"bytesCompleted":20},
            {"name":"Empty.mkv","length":0,"bytesCompleted":0},
            {"name":"Invalid.mkv","length":1,"bytesCompleted":2}
        ],
        "fileStats":[{"wanted":true},{"wanted":true},{"wanted":false},{"wanted":false}]
    }]}));
    let provider = connect(&server).await;
    let files = provider.content_files(HASH).await.unwrap();
    let progress: Vec<_> = files
        .into_iter()
        .map(|file| file.progress_percent)
        .collect();
    assert_eq!(progress, vec![Some(50), Some(100), None, None]);
}

#[tokio::test]
async fn paused_episode_selection_sets_wanted_files_before_starting() {
    use moviepilot_core::downloads::selection::EpisodeFilePlan;
    let server = MockServer::start().await;
    let state = rpc(&server, "/transmission/rpc").await;
    let bytes = episode_torrent();
    let hash = moviepilot_core::torrent::info_hash(&bytes).unwrap();
    let files = moviepilot_core::torrent::files(&bytes).unwrap();
    state.lock().unwrap().add_body = json!({"torrent-added":{"hashString":hash}});
    state.lock().unwrap().file_body = Some(json!({"torrents":[{
        "hashString": hash,
        "files": files.iter().map(|file| json!({"name":file.path,"length":file.length})).collect::<Vec<_>>(),
        "fileStats": [{"wanted":false},{"wanted":true}]
    }]}));
    let provider = Transmission::connect(client().unwrap(), &server.uri(), "", None)
        .await
        .unwrap();
    let mut release = selection_release();
    release.info_hash = Some(hash);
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
    let calls = state.lock().unwrap().calls.clone();
    let add = calls
        .iter()
        .find(|call| call["method"] == "torrent-add")
        .unwrap();
    assert_eq!(add["arguments"]["paused"], true);
    let selection = calls
        .iter()
        .find(|call| call["method"] == "torrent-set")
        .unwrap();
    assert_eq!(selection["arguments"]["files-unwanted"], json!([0]));
    assert_eq!(selection["arguments"]["files-wanted"], json!([1]));
    assert_eq!(
        calls
            .iter()
            .filter(|call| call["method"] == "torrent-start")
            .count(),
        1
    );
}

fn episode_torrent() -> Vec<u8> {
    let entries = ["A.Show.S01E01.mkv", "A.Show.S01E02.mkv"]
        .into_iter()
        .map(|name| format!("d6:lengthi1e4:pathl{}:{name}ee", name.len()))
        .collect::<String>();
    format!("d4:infod5:filesl{entries}e4:name10:A.Show.S0112:piece lengthi16e6:pieces20:12345678901234567890ee")
        .into_bytes()
}

fn selection_release() -> Release {
    serde_json::from_value(json!({"guid":"opaque","title":"A Show","indexer":"Site","download_url":"https://tracker.invalid/file","size":2,"seeders":1,"protocol":"torrent"})).unwrap()
}

#[tokio::test]
async fn paused_magnet_selection_uses_the_infohash_and_file_names() {
    use moviepilot_core::{downloads::selection::plan_downloader_files, recognize::words::Words};
    let server = MockServer::start().await;
    let state = rpc(&server, "/transmission/rpc").await;
    let hash = "3".repeat(40);
    state.lock().unwrap().add_body = json!({"torrent-added":{"hashString":hash}});
    state.lock().unwrap().file_body = Some(json!({"torrents":[{
        "hashString": hash,
        "files": [{"name":"A.Show.S01E01.mkv","length":1},{"name":"A.Show.S01E02.mkv","length":1}]
    }]}));
    let provider = Transmission::connect(client().unwrap(), &server.uri(), "", None)
        .await
        .unwrap();
    let mut release = selection_release();
    release.download_url = format!("magnet:?xt=urn:btih:{hash}");
    let returned = provider
        .add_paused_link(&release, "moviepilot-fixture", None)
        .await
        .unwrap();
    assert_eq!(returned, hash);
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
    let calls = state.lock().unwrap().calls.clone();
    let add = calls
        .iter()
        .find(|call| call["method"] == "torrent-add")
        .unwrap();
    assert_eq!(add["arguments"]["paused"], true);
    assert!(add["arguments"]["filename"]
        .as_str()
        .unwrap()
        .contains(&hash));
    let selection = calls
        .iter()
        .find(|call| call["method"] == "torrent-set")
        .unwrap();
    assert_eq!(selection["arguments"]["files-unwanted"], json!([0]));
    assert_eq!(selection["arguments"]["files-wanted"], json!([1]));
    assert_eq!(
        calls
            .iter()
            .filter(|call| call["method"] == "torrent-start")
            .count(),
        1
    );
}
