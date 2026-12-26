use super::*;
use crate::{agent::*, tools::ServiceToolCallState, vault::Vault};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Mutex,
    },
};
use tempfile::{tempdir, TempDir};
use wiremock::{matchers::path, Mock, MockServer, Request, Respond, ResponseTemplate};

#[derive(Default)]
struct MemoryVault {
    values: Mutex<HashMap<String, String>>,
    fail: AtomicBool,
}
impl Vault for MemoryVault {
    fn get(&self, key: &str) -> Result<String> {
        self.values
            .lock()
            .unwrap()
            .get(key)
            .filter(|value| !value.is_empty())
            .cloned()
            .ok_or_else(|| failure("credentials"))
    }
    fn set(&self, key: &str, value: &str) -> Result<()> {
        if self.fail.load(Ordering::SeqCst) {
            return Err(failure("credential_store"));
        }
        self.values.lock().unwrap().insert(key.into(), value.into());
        Ok(())
    }
}
fn config(url: &str) -> McpClientConfig {
    McpClientConfig {
        id: String::new(),
        revision: String::new(),
        name: "Remote tools 中文".into(),
        enabled: true,
        transport: McpClientTransport::StreamableHttp,
        url: url.into(),
        command: String::new(),
        arguments: vec![],
        working_directory: String::new(),
        timeout_seconds: 3,
    }
}
fn tool(name: &str) -> Value {
    json!({"name":name,"description":"Fixture external tool","inputSchema":{"type":"object","properties":{"message":{"type":"string"}},"additionalProperties":false}})
}
#[derive(Clone, Default)]
struct Wire {
    calls: Arc<AtomicUsize>,
    changed: Arc<AtomicBool>,
    error: Arc<AtomicBool>,
    pages: Arc<AtomicBool>,
    stream: Arc<AtomicBool>,
    bad_cursor: Arc<AtomicBool>,
}
impl Respond for Wire {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        if request.method.as_str() == "DELETE" {
            return ResponseTemplate::new(204);
        }
        let request: Value = request.body_json().unwrap();
        if request.get("id").is_none() || request.get("method").is_none() {
            return ResponseTemplate::new(202);
        }
        let result = match request["method"].as_str().unwrap() {
            "initialize" => {
                json!({"protocolVersion":"2025-11-25","capabilities":{"tools":{}},"serverInfo":{"name":"Native fixture","version":"1"}})
            }
            "tools/list" => {
                let mut entry = tool(if self.changed.load(Ordering::SeqCst) {
                    "changed"
                } else {
                    "echo"
                });
                if self.bad_cursor.load(Ordering::SeqCst) {
                    json!({"tools":[],"nextCursor":"repeated"})
                } else if self.pages.load(Ordering::SeqCst) && request["params"]["cursor"].is_null()
                {
                    json!({"tools":[entry],"nextCursor":"page:二"})
                } else {
                    if self.pages.load(Ordering::SeqCst) {
                        entry = tool("second")
                    };
                    json!({"tools":[entry]})
                }
            }
            "tools/call" => {
                self.calls.fetch_add(1, Ordering::SeqCst);
                json!({"content":[{"type":"text","text":request["params"]["arguments"]["message"]}],"structuredContent":{"accepted":true},"isError":self.error.load(Ordering::SeqCst)})
            }
            _ => panic!("Unexpected request"),
        };
        let reply = json!({"jsonrpc":"2.0","id":request["id"],"result":result});
        let response = if self.stream.load(Ordering::SeqCst) {
            ResponseTemplate::new(200).set_body_raw(
                format!(
                    ": ping\r\nevent: message\r\ndata: {}\r\n\r\ndata: {reply}\r\n\r\n",
                    json!({"jsonrpc":"2.0","id":"server-ping","method":"ping"})
                ),
                "text/event-stream; charset=utf-8",
            )
        } else {
            ResponseTemplate::new(200).set_body_json(reply)
        };
        if request["method"] == "initialize" {
            response.insert_header("mcp-session-id", "fixture-session")
        } else {
            response
        }
    }
}
struct Fixture {
    root: TempDir,
    engine: Arc<Engine>,
    vault: Arc<MemoryVault>,
    server: MockServer,
    wire: Wire,
    client: McpClient,
}
impl Fixture {
    async fn new() -> Self {
        let root = tempdir().unwrap();
        let vault = Arc::new(MemoryVault::default());
        let engine = Engine::with_vault(root.path(), vault.clone()).unwrap();
        let server = MockServer::start().await;
        let wire = Wire::default();
        Mock::given(path("/mcp"))
            .respond_with(wire.clone())
            .mount(&server)
            .await;
        let client = engine
            .save_mcp_client(
                config(&format!("{}/mcp", server.uri())),
                Some(McpClientCredentials {
                    headers: BTreeMap::from([(
                        "Authorization".into(),
                        "Bearer vault-value".into(),
                    )]),
                    environment: BTreeMap::new(),
                }),
            )
            .unwrap();
        Self {
            root,
            engine,
            vault,
            server,
            wire,
            client,
        }
    }
    async fn discover(&self) -> McpClient {
        self.engine
            .discover_mcp_client(&self.client.config.id, &self.client.config.revision)
            .await
            .unwrap()
    }
    async fn model(&self, alias: &str) -> ModelProvider {
        let alias = alias.to_owned();
        Mock::given(path("/chat/completions")).respond_with(move|request:&Request|{
            let body:Value=request.body_json().unwrap();
            let last=body["messages"].as_array().unwrap().last().unwrap();
            let result=if last["role"]=="tool" {json!({"choices":[{"finish_reason":"stop","message":{"role":"assistant","content":"External tool finished"}}]})}
            else{json!({"choices":[{"finish_reason":"tool_calls","message":{"role":"assistant","content":"Review remote call","tool_calls":[{"id":format!("call-{}",uuid::Uuid::new_v4()),"type":"function","function":{"name":alias,"arguments":"{\"message\":\"中文 result\"}"}}]}}]})};
            ResponseTemplate::new(200).set_body_json(result)
        }).mount(&self.server).await;
        self.engine
            .save_model_provider(
                ModelConfig {
                    id: String::new(),
                    revision: String::new(),
                    name: "Fixture model".into(),
                    enabled: true,
                    protocol: ModelProtocol::OpenaiChat,
                    base_url: self.server.uri(),
                    model: "fixture".into(),
                    credential_required: false,
                    max_output_tokens: 512,
                    stream: false,
                },
                None,
            )
            .unwrap()
    }
}
async fn state(engine: &Engine, id: &str, expected: AgentState) -> AgentSession {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let session = engine.agent_session(id).unwrap();
            if session.state == expected {
                return session;
            }
            if session.state == AgentState::Failed {
                panic!("Unexpected assistant error: {:?}", session.error_code)
            }
            tokio::time::sleep(Duration::from_millis(10)).await
        }
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn settings_credentials_are_versioned_secret_and_transactional_and_target_changes_require_reentry(
) {
    let f = Fixture::new().await;
    let discovered = f.discover().await;
    assert!(discovered.credential_saved);
    assert_eq!(discovered.credential_names, vec!["header:Authorization"]);
    assert!(!serde_json::to_string(&f.engine.mcp_clients().unwrap())
        .unwrap()
        .contains("vault-value"));
    let stored: Value = f
        .engine
        .db
        .get("mcp_clients", &f.client.config.id)
        .unwrap()
        .unwrap();
    assert!(!stored.to_string().contains("vault-value"));
    let mut edited = f.client.config.clone();
    edited.url.push_str("/new");
    assert_eq!(
        f.engine
            .save_mcp_client(edited.clone(), None)
            .unwrap_err()
            .code,
        "mcp_client_credential_target"
    );
    f.vault.fail.store(true, Ordering::SeqCst);
    assert_eq!(
        f.engine
            .save_mcp_client(
                f.client.config.clone(),
                Some(McpClientCredentials {
                    headers: BTreeMap::from([(
                        "Authorization".into(),
                        "Bearer replacement".into()
                    )]),
                    environment: BTreeMap::new()
                })
            )
            .unwrap_err()
            .code,
        "credential_store"
    );
    f.vault.fail.store(false, Ordering::SeqCst);
    f.engine.db.inject_failure(Some(crate::db::WriteFailure {
        reject_put: Some(("mcp_clients".into(), None)),
        reject_delete: None,
    }));
    assert_eq!(
        f.engine
            .save_mcp_client(
                f.client.config.clone(),
                Some(McpClientCredentials {
                    headers: BTreeMap::from([(
                        "Authorization".into(),
                        "Bearer unpublished".into()
                    )]),
                    environment: BTreeMap::new()
                })
            )
            .unwrap_err()
            .code,
        "database"
    );
    assert!(f
        .vault
        .values
        .lock()
        .unwrap()
        .values()
        .all(|value| !value.contains("unpublished")));
    f.engine.db.inject_failure(None);
    assert_eq!(
        f.engine.mcp_clients().unwrap()[0].config.revision,
        f.client.config.revision
    );
    let cleared = f
        .engine
        .save_mcp_client(edited, Some(McpClientCredentials::default()))
        .unwrap();
    assert!(!cleared.credential_saved);
    assert!(cleared.tools.is_empty());
    assert!(cleared.discovered_at.is_none());
    assert_eq!(
        f.engine
            .delete_mcp_client(&cleared.config.id, "stale")
            .unwrap_err()
            .code,
        "mcp_client_changed"
    );
    f.engine
        .delete_mcp_client(&cleared.config.id, &cleared.config.revision)
        .unwrap();
    assert!(f.engine.mcp_clients().unwrap().is_empty());
}

#[tokio::test]
async fn http_handshake_pagination_session_headers_call_results_and_restart_cache_are_native() {
    let f = Fixture::new().await;
    f.wire.pages.store(true, Ordering::SeqCst);
    let client = f.discover().await;
    assert_eq!(client.tools.len(), 2);
    assert_ne!(client.tools[0].name, client.tools[1].name);
    assert!(client.tools[0].name.len() <= 64);
    assert_eq!(f.engine.mcp_client_tools().unwrap().len(), 2);
    let result = f
        .engine
        .call_mcp_client_tool(&client.tools[0], &json!({"message":"中文 result"}))
        .await
        .unwrap();
    assert_eq!(result["content"][0]["text"], "中文 result");
    assert_eq!(f.wire.calls.load(Ordering::SeqCst), 1);
    let requests = f.server.received_requests().await.unwrap();
    assert!(requests
        .iter()
        .all(|request| request.headers.get("authorization").unwrap() == "Bearer vault-value"));
    for request in requests.iter().filter(|r| r.method.as_str() == "POST") {
        let body: Value = request.body_json().unwrap();
        if body["method"] != "initialize" {
            assert_eq!(
                request.headers.get("mcp-session-id").unwrap(),
                "fixture-session"
            );
            assert_eq!(
                request.headers.get("mcp-protocol-version").unwrap(),
                "2025-11-25"
            );
        }
        assert!(request.url.query().is_none());
    }
    let reopened = Engine::with_vault(f.root.path(), f.vault.clone()).unwrap();
    assert_eq!(reopened.mcp_client_tools().unwrap(), client.tools);
    assert_eq!(
        reopened.service_tool_history().unwrap()[0].state,
        ServiceToolCallState::Completed
    );
}

#[tokio::test]
async fn streamed_http_handles_sse_ping_unicode_and_exact_response_ids() {
    let f = Fixture::new().await;
    f.wire.stream.store(true, Ordering::SeqCst);
    let client = f.discover().await;
    let value = f
        .engine
        .call_mcp_client_tool(&client.tools[0], &json!({"message":"分片 中文"}))
        .await
        .unwrap();
    assert_eq!(value["content"][0]["text"], "分片 中文");
    let requests = f.server.received_requests().await.unwrap();
    assert!(requests.iter().any(|request| request
        .body_json::<Value>()
        .is_ok_and(|body| body["id"] == "server-ping" && body["result"] == json!({}))));
}

#[tokio::test]
async fn changed_removed_disabled_and_unselected_remote_tools_never_reach_tools_call() {
    let f = Fixture::new().await;
    let client = f.discover().await;
    let binding = &client.tools[0];
    f.wire.changed.store(true, Ordering::SeqCst);
    assert_eq!(
        f.engine
            .call_mcp_client_tool(binding, &json!({}))
            .await
            .unwrap_err()
            .code,
        "mcp_client_changed"
    );
    assert_eq!(f.wire.calls.load(Ordering::SeqCst), 0);
    let mut config = client.config.clone();
    config.enabled = false;
    let disabled = f.engine.save_mcp_client(config, None).unwrap();
    assert!(f.engine.mcp_client_tools().unwrap().is_empty());
    assert_eq!(
        f.engine
            .call_mcp_client_tool(binding, &json!({}))
            .await
            .unwrap_err()
            .code,
        "mcp_client_changed"
    );
    f.engine
        .delete_mcp_client(&disabled.config.id, &disabled.config.revision)
        .unwrap();
    assert_eq!(
        f.engine
            .call_mcp_client_tool(binding, &json!({}))
            .await
            .unwrap_err()
            .code,
        "mcp_client_missing"
    );
    let model = f.model(&binding.name).await;
    let chat = f
        .engine
        .create_agent_session(&model.config.id, "Unselected", vec![])
        .unwrap();
    f.engine
        .send_agent_message(&chat.id, &chat.revision, "Attempt remote")
        .unwrap();
    let completed = state(&f.engine, &chat.id, AgentState::Completed).await;
    assert_eq!(
        completed.messages[1].tools[0].error_code.as_deref(),
        Some("tool_unknown")
    );
    assert_eq!(f.wire.calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn actual_assistant_requires_exact_review_for_external_reads_and_preserves_results_and_denials(
) {
    let f = Fixture::new().await;
    let client = f.discover().await;
    let binding = &client.tools[0];
    let model = f.model(&binding.name).await;
    for allow in [true, false] {
        let chat = f
            .engine
            .create_agent_session(
                &model.config.id,
                "Reviewed remote",
                vec![binding.name.clone()],
            )
            .unwrap();
        f.engine
            .send_agent_message(&chat.id, &chat.revision, "Use remote tool")
            .unwrap();
        let pending = state(&f.engine, &chat.id, AgentState::AwaitingApproval).await;
        let call = &pending.messages[1].tools[0];
        assert_eq!(
            call.source_label.as_deref(),
            Some("Remote tools 中文 / echo")
        );
        assert_eq!(f.wire.calls.load(Ordering::SeqCst), usize::from(!allow));
        assert_eq!(
            f.engine
                .review_agent_tool(&chat.id, "stale", &call.id, true)
                .unwrap_err()
                .code,
            "agent_changed"
        );
        f.engine
            .review_agent_tool(&chat.id, &pending.revision, &call.id, allow)
            .unwrap();
        let completed = state(&f.engine, &chat.id, AgentState::Completed).await;
        assert_eq!(
            completed.messages[1].tools[0].state,
            if allow {
                AgentToolState::Completed
            } else {
                AgentToolState::Denied
            }
        );
        assert_eq!(
            completed.messages.last().unwrap().text,
            "External tool finished"
        );
        if allow {
            assert_eq!(
                completed.messages[1].tools[0].result.as_ref().unwrap()["data"]["content"][0]
                    ["text"],
                "中文 result"
            );
        }
    }
    assert_eq!(f.wire.calls.load(Ordering::SeqCst), 1);
    let history = f.engine.service_tool_history().unwrap();
    assert_eq!(
        history[0].source_label.as_deref(),
        Some("Remote tools 中文 / echo")
    );
    assert_eq!(history.len(), 1);
    assert!(!serde_json::to_string(&history)
        .unwrap()
        .contains("中文 result"));
    assert!(!serde_json::to_string(
        &f.server
            .received_requests()
            .await
            .unwrap()
            .iter()
            .filter(|r| r.url.path() == "/chat/completions")
            .map(|r| r.body_json::<Value>().unwrap())
            .collect::<Vec<_>>()
    )
    .unwrap()
    .contains("vault-value"));
}

#[tokio::test]
async fn pending_approval_survives_restart_and_stop_or_connection_change_cannot_replay_it() {
    let f = Fixture::new().await;
    let client = f.discover().await;
    let binding = &client.tools[0];
    let model = f.model(&binding.name).await;
    let chat = f
        .engine
        .create_agent_session(
            &model.config.id,
            "Restart pending",
            vec![binding.name.clone()],
        )
        .unwrap();
    f.engine
        .send_agent_message(&chat.id, &chat.revision, "Read external")
        .unwrap();
    let pending = state(&f.engine, &chat.id, AgentState::AwaitingApproval).await;
    let reopened = Engine::with_vault(f.root.path(), f.vault.clone()).unwrap();
    assert_eq!(
        reopened.agent_session(&chat.id).unwrap().state,
        AgentState::AwaitingApproval
    );
    assert_eq!(f.wire.calls.load(Ordering::SeqCst), 0);
    reopened
        .save_mcp_client(client.config.clone(), None)
        .unwrap();
    reopened
        .review_agent_tool(
            &chat.id,
            &pending.revision,
            &pending.messages[1].tools[0].id,
            true,
        )
        .unwrap();
    let completed = state(&reopened, &chat.id, AgentState::Completed).await;
    assert_eq!(
        completed.messages[1].tools[0].error_code.as_deref(),
        Some("mcp_client_changed")
    );
    assert_eq!(f.wire.calls.load(Ordering::SeqCst), 0);
    let rediscovered = reopened
        .discover_mcp_client(
            &client.config.id,
            &reopened.mcp_clients().unwrap()[0].config.revision,
        )
        .await
        .unwrap();
    let chat = reopened
        .create_agent_session(
            &model.config.id,
            "Stop pending",
            vec![rediscovered.tools[0].name.clone()],
        )
        .unwrap();
    reopened
        .send_agent_message(&chat.id, &chat.revision, "Read external")
        .unwrap();
    let pending = state(&reopened, &chat.id, AgentState::AwaitingApproval).await;
    reopened
        .stop_agent_session(&chat.id, &pending.revision)
        .unwrap();
    assert_eq!(f.wire.calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn external_tool_errors_retain_content_for_the_model_without_retries() {
    let f = Fixture::new().await;
    let client = f.discover().await;
    f.wire.error.store(true, Ordering::SeqCst);
    let model = f.model(&client.tools[0].name).await;
    let chat = f
        .engine
        .create_agent_session(
            &model.config.id,
            "Tool error",
            vec![client.tools[0].name.clone()],
        )
        .unwrap();
    f.engine
        .send_agent_message(&chat.id, &chat.revision, "Call external")
        .unwrap();
    let pending = state(&f.engine, &chat.id, AgentState::AwaitingApproval).await;
    f.engine
        .review_agent_tool(
            &chat.id,
            &pending.revision,
            &pending.messages[1].tools[0].id,
            true,
        )
        .unwrap();
    let completed = state(&f.engine, &chat.id, AgentState::Completed).await;
    let call = &completed.messages[1].tools[0];
    assert_eq!(call.state, AgentToolState::Failed);
    assert_eq!(call.error_code.as_deref(), Some("mcp_client_tool"));
    assert_eq!(call.result.as_ref().unwrap()["data"]["isError"], true);
    assert_eq!(f.wire.calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn invalid_or_repeated_catalogs_keep_the_last_successful_tools_and_auth_errors_hide_bodies() {
    let f = Fixture::new().await;
    let discovered = f.discover().await;
    f.wire.bad_cursor.store(true, Ordering::SeqCst);
    assert_eq!(
        f.engine
            .discover_mcp_client(&f.client.config.id, &f.client.config.revision)
            .await
            .unwrap_err()
            .code,
        "mcp_client_response"
    );
    assert_eq!(f.engine.mcp_client_tools().unwrap(), discovered.tools);
    f.server.reset().await;
    Mock::given(path("/mcp"))
        .respond_with(ResponseTemplate::new(401).set_body_string("vault-value secret body"))
        .mount(&f.server)
        .await;
    let error = f
        .engine
        .discover_mcp_client(&f.client.config.id, &f.client.config.revision)
        .await
        .unwrap_err();
    assert_eq!(error.code, "authentication");
    assert!(!error.message.contains("vault-value"));
}

#[tokio::test]
async fn redirects_and_untrusted_sse_endpoints_never_forward_saved_headers() {
    let f = Fixture::new().await;
    let other = MockServer::start().await;
    f.server.reset().await;
    Mock::given(path("/mcp"))
        .respond_with(ResponseTemplate::new(302).insert_header("location", other.uri()))
        .mount(&f.server)
        .await;
    assert!(f
        .engine
        .discover_mcp_client(&f.client.config.id, &f.client.config.revision)
        .await
        .is_err());
    assert!(other.received_requests().await.unwrap().is_empty());
    f.server.reset().await;
    Mock::given(path("/sse"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            format!("event: endpoint\ndata: {}/messages\n\n", other.uri()),
            "text/event-stream",
        ))
        .mount(&f.server)
        .await;
    let mut config = config(&format!("{}/sse", f.server.uri()));
    config.transport = McpClientTransport::Sse;
    let client = f
        .engine
        .save_mcp_client(
            config,
            Some(McpClientCredentials {
                headers: BTreeMap::from([("Authorization".into(), "Bearer vault-value".into())]),
                environment: BTreeMap::new(),
            }),
        )
        .unwrap();
    assert_eq!(
        f.engine
            .discover_mcp_client(&client.config.id, &client.config.revision)
            .await
            .unwrap_err()
            .code,
        "mcp_client_response"
    );
    assert!(other.received_requests().await.unwrap().is_empty());
}

#[test]
fn configuration_validation_rejects_ambiguous_targets_protocol_headers_and_invalid_environment() {
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(MemoryVault::default())).unwrap();
    for url in [
        "file:///tmp/mcp",
        "https://user:pass@example.com/mcp",
        "https://example.com/mcp?key=secret",
        "https://example.com/mcp#secret",
    ] {
        assert_eq!(
            engine.save_mcp_client(config(url), None).unwrap_err().code,
            "mcp_client_configuration"
        );
    }
    for key in [
        "Host",
        "Content-Length",
        "Mcp-Session-Id",
        "mcp-protocol-version",
        "Accept",
        "Proxy-Authorization",
        "bad\nname",
    ] {
        assert!(engine
            .save_mcp_client(
                config("https://example.com/mcp"),
                Some(McpClientCredentials {
                    headers: BTreeMap::from([(key.into(), "value".into())]),
                    environment: BTreeMap::new()
                })
            )
            .is_err());
    }
    let mut process = config("");
    process.transport = McpClientTransport::Stdio;
    process.command = "server".into();
    process.working_directory = "relative".into();
    assert!(engine.save_mcp_client(process.clone(), None).is_err());
    process.working_directory.clear();
    assert!(engine
        .save_mcp_client(
            process,
            Some(McpClientCredentials {
                headers: BTreeMap::new(),
                environment: BTreeMap::from([("1_INVALID".into(), "value".into())])
            })
        )
        .is_err());
}

fn stdio_program() -> &'static std::path::Path {
    static PROGRAM: std::sync::OnceLock<(TempDir, std::path::PathBuf)> = std::sync::OnceLock::new();
    &PROGRAM.get_or_init(||{
        let root=tempdir().unwrap();let source=root.path().join("mcp.rs");let executable=root.path().join(if cfg!(windows){"mcp.exe"}else{"mcp"});
        fs::write(&source,r#"
use std::io::{BufRead,Write};
fn main(){
    let args:Vec<_>=std::env::args().collect();
    let trace=&args[1];let mode=&args[2];
    eprintln!("discarded private stderr");
    for line in std::io::stdin().lock().lines(){
        let line=line.unwrap();
        let mut file=std::fs::OpenOptions::new().create(true).append(true).open(trace).unwrap();writeln!(file,"{}",line).unwrap();
        let Some(id)=line.split("\"id\":\"").nth(1).and_then(|s|s.split('"').next())else{continue};
        let result=if line.contains("\"method\":\"initialize\"") {
            "{\"protocolVersion\":\"2025-11-25\",\"capabilities\":{\"tools\":{}},\"serverInfo\":{\"name\":\"Rust stdio fixture\"}}".to_owned()
        }else if line.contains("\"method\":\"tools/list\"") {
            if mode=="invalid"{println!("invalid stdout");std::io::stdout().flush().unwrap();continue}
            if mode=="oversize"{std::io::stdout().write_all(&vec![b'x';1_048_577]).unwrap();std::io::stdout().flush().unwrap();continue}
            "{\"tools\":[{\"name\":\"echo\",\"description\":\"Rust stdio fixture\",\"inputSchema\":{\"type\":\"object\"}}]}".to_owned()
        }else if line.contains("\"method\":\"tools/call\"") {
            if mode=="hang"{loop{std::thread::sleep(std::time::Duration::from_secs(60));}}
            let env=std::env::var("MCP_FIXTURE_SECRET").ok().as_deref()==Some("vault-value");
            let args=args[3]=="spaces ; & $() 中文";
            format!("{{\"content\":[{{\"type\":\"text\",\"text\":\"stdio 中文\"}}],\"structuredContent\":{{\"environment_ok\":{env},\"arguments_ok\":{args}}}}}")
        }else{continue};
        println!("{{\"jsonrpc\":\"2.0\",\"id\":\"{id}\",\"result\":{result}}}");std::io::stdout().flush().unwrap();
    }
}
"#).unwrap();
        let output=std::process::Command::new("rustc").args(["--edition","2021"]).arg(&source).arg("-o").arg(&executable).output().unwrap();
        assert!(output.status.success(),"{}",String::from_utf8_lossy(&output.stderr));(root,executable)
    }).1
}
fn process_config(root: &std::path::Path, mode: &str) -> McpClientConfig {
    let mut config = config("");
    config.transport = McpClientTransport::Stdio;
    config.command = stdio_program().to_string_lossy().into_owned();
    config.arguments = vec![
        root.join("requests").to_string_lossy().into_owned(),
        mode.into(),
        "spaces ; & $() 中文".into(),
    ];
    config.working_directory = root.to_string_lossy().into_owned();
    config.timeout_seconds = 1;
    config
}

#[tokio::test]
async fn real_stdio_process_receives_exact_arguments_vault_environment_and_native_tool_requests() {
    let root = tempdir().unwrap();
    let vault = Arc::new(MemoryVault::default());
    let engine = Engine::with_vault(&root.path().join("app"), vault).unwrap();
    let client = engine
        .save_mcp_client(
            process_config(root.path(), "normal"),
            Some(McpClientCredentials {
                headers: BTreeMap::new(),
                environment: BTreeMap::from([("MCP_FIXTURE_SECRET".into(), "vault-value".into())]),
            }),
        )
        .unwrap();
    let discovered = engine
        .discover_mcp_client(&client.config.id, &client.config.revision)
        .await
        .unwrap();
    let value = engine
        .call_mcp_client_tool(&discovered.tools[0], &json!({"message":"forwarded 中文"}))
        .await
        .unwrap();
    assert_eq!(value["content"][0]["text"], "stdio 中文");
    assert_eq!(
        value["structuredContent"],
        json!({"environment_ok":true,"arguments_ok":true})
    );
    let trace = fs::read_to_string(root.path().join("requests")).unwrap();
    assert!(!trace.contains("vault-value"));
    assert!(trace.contains("forwarded 中文"));
    assert_eq!(
        trace
            .lines()
            .filter(|line| line.contains("tools/call"))
            .count(),
        1
    );
}

#[tokio::test]
async fn malformed_oversized_and_timed_out_processes_fail_without_tool_replay() {
    for mode in ["invalid", "oversize", "hang"] {
        let root = tempdir().unwrap();
        let engine =
            Engine::with_vault(&root.path().join("app"), Arc::new(MemoryVault::default())).unwrap();
        let client = engine
            .save_mcp_client(process_config(root.path(), mode), None)
            .unwrap();
        let result = engine
            .discover_mcp_client(&client.config.id, &client.config.revision)
            .await;
        if mode == "hang" {
            let discovered = result.unwrap();
            let error = engine
                .call_mcp_client_tool(&discovered.tools[0], &json!({}))
                .await
                .unwrap_err();
            assert_eq!(error.code, "mcp_client_timeout");
            assert_eq!(
                engine.service_tool_history().unwrap()[0].state,
                ServiceToolCallState::Failed
            );
            let trace = fs::read_to_string(root.path().join("requests")).unwrap();
            assert_eq!(
                trace
                    .lines()
                    .filter(|line| line.contains("tools/call"))
                    .count(),
                1
            );
        } else {
            assert_eq!(result.unwrap_err().code, "mcp_client_response");
            assert!(engine.mcp_client_tools().unwrap().is_empty());
        }
    }
}

#[tokio::test]
async fn outbound_client_interoperates_with_the_actual_authenticated_rust_mcp_service() {
    let root = tempdir().unwrap();
    let host = Engine::with_vault(root.path(), Arc::new(MemoryVault::default())).unwrap();
    let accounts = crate::accounts::Accounts::new(&host.db);
    use crate::accounts::Access;
    let password = uuid::Uuid::new_v4().simple().to_string();
    let owner = accounts.initialize("fixture-owner", &password).unwrap();
    let token = accounts
        .issue_token(
            owner.id,
            Access::Mcp {
                tools: ["moviepilot_dashboard".into()].into(),
            },
            chrono::TimeDelta::hours(1),
        )
        .unwrap();
    let port = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let rest = accounts
        .issue_token(
            owner.id,
            Access::Rest {
                operations: ["compatibility_api".into()].into(),
            },
            chrono::TimeDelta::hours(1),
        )
        .unwrap();
    let mut config_host = host.mcp_state().unwrap().config;
    config_host.port = port;
    config_host.enabled = true;
    config_host.tools = vec!["moviepilot_dashboard".into()];
    let state = host.save_mcp_config(config_host).await.unwrap();
    assert!(state.running);
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let storage_options = format!("http://127.0.0.1:{port}/api/v1/storage/options");
    assert_eq!(
        http.get(&storage_options).send().await.unwrap().status(),
        reqwest::StatusCode::UNAUTHORIZED
    );
    let options = http
        .get(&storage_options)
        .header("x-api-key", &rest.token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<serde_json::Value>()
        .await
        .unwrap();
    assert_eq!(
        options,
        serde_json::to_value(host.storage_options().unwrap()).unwrap()
    );
    for host in [
        "media.example.com",
        "media.example.com:443",
        "localhost:8090",
    ] {
        let request = || http.get(&storage_options).header("Host", host);
        assert_eq!(
            request().send().await.unwrap().status(),
            reqwest::StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            request()
                .header("x-api-key", &rest.token)
                .send()
                .await
                .unwrap()
                .status(),
            reqwest::StatusCode::OK
        );
    }
    let f = Fixture::new().await;
    let client = f
        .engine
        .save_mcp_client(
            config(&format!("http://127.0.0.1:{port}/mcp")),
            Some(McpClientCredentials {
                headers: BTreeMap::from([(
                    "Authorization".into(),
                    format!("Bearer {}", token.token),
                )]),
                environment: BTreeMap::new(),
            }),
        )
        .unwrap();
    let discovered = f
        .engine
        .discover_mcp_client(&client.config.id, &client.config.revision)
        .await
        .unwrap();
    assert_eq!(discovered.tools.len(), 1);
    assert_eq!(discovered.tools[0].original_name, "moviepilot_dashboard");
    let result = f
        .engine
        .call_mcp_client_tool(&discovered.tools[0], &json!({}))
        .await
        .unwrap();
    assert_eq!(result["isError"], false);
    assert_eq!(result["structuredContent"]["data"]["library_items"], 0);
    let mut saved = host.mcp_state().unwrap().config;
    saved.enabled = false;
    host.save_mcp_config(saved).await.unwrap();
}

#[derive(Clone, Default)]
struct LegacyFixture {
    sessions: Arc<Mutex<HashMap<String, tokio::sync::mpsc::Sender<Vec<u8>>>>>,
    calls: Arc<AtomicUsize>,
}
async fn legacy_events(
    axum::extract::State(state): axum::extract::State<LegacyFixture>,
    headers: axum::http::HeaderMap,
) -> axum::response::Response {
    assert_eq!(headers.get("authorization").unwrap(), "Bearer vault-value");
    let id = id();
    let (sender, receiver) = tokio::sync::mpsc::channel(32);
    sender
        .send(format!("event: endpoint\r\ndata: /messages?session={id}\r\n\r\n").into_bytes())
        .await
        .unwrap();
    state.sessions.lock().unwrap().insert(id, sender);
    let stream = futures_util::stream::unfold(receiver, |mut receiver| async move {
        receiver
            .recv()
            .await
            .map(|bytes| (Ok::<_, std::io::Error>(bytes), receiver))
    });
    axum::http::Response::builder()
        .header("content-type", "text/event-stream; charset=utf-8")
        .body(axum::body::Body::from_stream(stream))
        .unwrap()
}
async fn legacy_message(
    axum::extract::State(state): axum::extract::State<LegacyFixture>,
    uri: axum::http::Uri,
    headers: axum::http::HeaderMap,
    axum::Json(body): axum::Json<Value>,
) -> axum::http::StatusCode {
    assert_eq!(headers.get("authorization").unwrap(), "Bearer vault-value");
    if body.get("id").is_none() {
        assert_eq!(headers.get("mcp-protocol-version").unwrap(), "2024-11-05");
        return axum::http::StatusCode::ACCEPTED;
    }
    let result = match body["method"].as_str().unwrap() {
        "initialize" => {
            json!({"protocolVersion":"2024-11-05","capabilities":{"tools":{}},"serverInfo":{"name":"Legacy fixture"}})
        }
        "tools/list" => json!({"tools":[tool("echo")]}),
        "tools/call" => {
            state.calls.fetch_add(1, Ordering::SeqCst);
            json!({"content":[{"type":"text","text":body["params"]["arguments"]["message"]}]})
        }
        _ => panic!("Unexpected legacy method"),
    };
    let id = uri.query().unwrap().strip_prefix("session=").unwrap();
    let sender = state.sessions.lock().unwrap().get(id).unwrap().clone();
    let frame = format!(
        "event: message\r\ndata: {}\r\n\r\n",
        json!({"jsonrpc":"2.0","id":body["id"],"result":result})
    )
    .into_bytes();
    tokio::spawn(async move {
        for chunk in frame.chunks(7) {
            if sender.send(chunk.to_vec()).await.is_err() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    });
    axum::http::StatusCode::ACCEPTED
}

#[tokio::test]
async fn legacy_sse_negotiates_old_protocol_and_reads_fragmented_unicode_on_a_same_origin_endpoint()
{
    let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = LegacyFixture::default();
    let router = axum::Router::new()
        .route("/sse", axum::routing::get(legacy_events))
        .route("/messages", axum::routing::post(legacy_message))
        .with_state(server.clone());
    let task = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(MemoryVault::default())).unwrap();
    let mut config = config(&format!("http://127.0.0.1:{port}/sse"));
    config.transport = McpClientTransport::Sse;
    let client = engine
        .save_mcp_client(
            config,
            Some(McpClientCredentials {
                headers: BTreeMap::from([("Authorization".into(), "Bearer vault-value".into())]),
                environment: BTreeMap::new(),
            }),
        )
        .unwrap();
    let discovered = engine
        .discover_mcp_client(&client.config.id, &client.config.revision)
        .await
        .unwrap();
    assert_eq!(discovered.tools.len(), 1);
    assert_eq!(server.calls.load(Ordering::SeqCst), 0);
    let result = engine
        .call_mcp_client_tool(
            &discovered.tools[0],
            &json!({"message":"跨字节分片 Unicode"}),
        )
        .await
        .unwrap();
    assert_eq!(result["content"][0]["text"], "跨字节分片 Unicode");
    assert_eq!(server.calls.load(Ordering::SeqCst), 1);
    task.abort();
}

#[tokio::test]
async fn malformed_correlated_results_and_unsupported_versions_fail_discovery_without_publishing_tools(
) {
    let f = Fixture::new().await;
    for mode in [
        "id",
        "version",
        "schema",
        "duplicate",
        "oversize",
        "rpc",
        "truncated",
    ] {
        f.server.reset().await;
        Mock::given(path("/mcp")).respond_with(move|request:&Request|{
            if request.method.as_str()=="DELETE"{return ResponseTemplate::new(204)}
            let body:Value=request.body_json().unwrap();if body.get("id").is_none(){return ResponseTemplate::new(202)}
            let init=body["method"]=="initialize";
            let result=if init{json!({"protocolVersion":if mode=="version"{"future-unsupported"}else{"2025-11-25"},"capabilities":{"tools":{}},"serverInfo":{"name":"Fixture"}})}else{match mode {
                "schema"=>json!({"tools":[{"name":"invalid","inputSchema":[]}]}),
                "duplicate"=>json!({"tools":[tool("same"),tool("same")]}),
                "oversize"=>json!({"tools":[{"name":"big","inputSchema":{"type":"object","description":"x".repeat(33000)}}]}),
                _=>json!({"tools":[tool("echo")]}),
            }};
            let response=if mode=="rpc"{json!({"jsonrpc":"2.0","id":body["id"],"error":{"code":-32603,"message":"private provider text"}})}else{json!({"jsonrpc":"2.0","id":if mode=="id"{json!("wrong-id")}else{body["id"].clone()},"result":result})};
            if mode=="truncated"{ResponseTemplate::new(200).set_body_raw(format!("data: {response}"),"text/event-stream")}
            else{ResponseTemplate::new(200).set_body_json(response)}
        }).mount(&f.server).await;
        let error = f
            .engine
            .discover_mcp_client(&f.client.config.id, &f.client.config.revision)
            .await
            .unwrap_err();
        assert!(!error.message.contains("private provider text"));
        assert!(f.engine.mcp_client_tools().unwrap().is_empty());
    }
}

#[tokio::test]
async fn stopping_an_accepted_remote_call_interrupts_history_and_restart_never_replays_it() {
    let f = Fixture::new().await;
    let client = f.discover().await;
    let model = f.model(&client.tools[0].name).await;
    // Keep the external response uncertain after its request has already been accepted.
    f.server.reset().await;
    let accepted = Arc::new(AtomicUsize::new(0));
    let remote_calls = accepted.clone();
    let wire = f.wire.clone();
    Mock::given(path("/mcp"))
        .respond_with(move |request: &Request| {
            if request
                .body_json::<Value>()
                .is_ok_and(|body| body["method"] == "tools/call")
            {
                remote_calls.fetch_add(1, Ordering::SeqCst);
                return ResponseTemplate::new(200)
                    .set_delay(Duration::from_secs(10))
                    .set_body_json(json!({}));
            }
            wire.respond(request)
        })
        .mount(&f.server)
        .await;
    // Reinstall the model route after resetting only this fixture's server.
    f.model(&client.tools[0].name).await;
    let chat = f
        .engine
        .create_agent_session(
            &model.config.id,
            "Stop running MCP",
            vec![client.tools[0].name.clone()],
        )
        .unwrap();
    f.engine
        .send_agent_message(&chat.id, &chat.revision, "Call remote")
        .unwrap();
    let pending = state(&f.engine, &chat.id, AgentState::AwaitingApproval).await;
    f.engine
        .review_agent_tool(
            &chat.id,
            &pending.revision,
            &pending.messages[1].tools[0].id,
            true,
        )
        .unwrap();
    tokio::time::timeout(Duration::from_secs(3), async {
        while accepted.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await
        }
    })
    .await
    .unwrap();
    let current = f.engine.agent_session(&chat.id).unwrap();
    f.engine
        .stop_agent_session(&chat.id, &current.revision)
        .unwrap();
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if f.engine
                .service_tool_history()
                .unwrap()
                .iter()
                .all(|call| call.state != ServiceToolCallState::Running)
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await
        }
    })
    .await
    .unwrap();
    assert_eq!(
        f.engine.service_tool_history().unwrap()[0].state,
        ServiceToolCallState::Interrupted
    );
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if f.server
                .received_requests()
                .await
                .unwrap()
                .iter()
                .any(|request| {
                    request
                        .body_json::<Value>()
                        .is_ok_and(|body| body["method"] == "notifications/cancelled")
                })
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let reopened = Engine::with_vault(f.root.path(), f.vault.clone()).unwrap();
    assert_eq!(
        reopened.agent_session(&chat.id).unwrap().state,
        AgentState::Cancelled
    );
    assert_eq!(accepted.load(Ordering::SeqCst), 1);
}
