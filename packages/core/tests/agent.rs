use moviepilot_core::{
    agent::*, models::*, tools::ServiceToolCallState, vault::Vault, AppError, Engine, Result,
};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tempfile::{tempdir, TempDir};
use wiremock::{
    matchers::{header, path},
    Mock, MockServer, ResponseTemplate,
};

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
            .filter(|v| !v.is_empty())
            .cloned()
            .ok_or_else(|| AppError::new("credentials", "Missing fixture secret"))
    }
    fn set(&self, key: &str, value: &str) -> Result<()> {
        if self.fail.load(Ordering::SeqCst) {
            return Err(AppError::new(
                "credential_store",
                "Fixture vault unavailable",
            ));
        }
        self.values.lock().unwrap().insert(key.into(), value.into());
        Ok(())
    }
}
fn config(base: &str, protocol: ModelProtocol) -> ModelConfig {
    ModelConfig {
        id: String::new(),
        revision: String::new(),
        name: "Fixture model".into(),
        enabled: true,
        protocol,
        base_url: base.into(),
        model: "user-selected-model".into(),
        credential_required: true,
        max_output_tokens: 4096,
        stream: true,
    }
}
struct Fixture {
    root: TempDir,
    engine: Arc<Engine>,
    vault: Arc<MemoryVault>,
    server: MockServer,
    provider: ModelProvider,
}
impl Fixture {
    async fn new(protocol: ModelProtocol) -> Self {
        let root = tempdir().unwrap();
        let vault = Arc::new(MemoryVault::default());
        let engine = Engine::with_vault(root.path(), vault.clone()).unwrap();
        let server = MockServer::start().await;
        let provider = engine
            .save_model_provider(
                config(&server.uri(), protocol),
                Some("isolated-model-key".into()),
            )
            .unwrap();
        Self {
            root,
            engine,
            vault,
            server,
            provider,
        }
    }
    fn session(&self, tools: &[&str]) -> AgentSession {
        self.engine
            .create_agent_session(
                &self.provider.config.id,
                "Conversation 中文",
                tools.iter().map(|s| s.to_string()).collect(),
            )
            .unwrap()
    }
    async fn script(&self, responses: Vec<Value>) {
        let count = responses.len() as u64;
        let next = AtomicUsize::new(0);
        Mock::given(path(match self.provider.config.protocol {
            ModelProtocol::OpenaiChat => "/chat/completions",
            ModelProtocol::OpenaiResponses => "/responses",
            ModelProtocol::Anthropic => "/messages",
            ModelProtocol::Gemini => "/models/user-selected-model:streamGenerateContent",
        }))
        .and(header(
            match self.provider.config.protocol {
                ModelProtocol::Anthropic => "x-api-key",
                ModelProtocol::Gemini => "x-goog-api-key",
                _ => "authorization",
            },
            match self.provider.config.protocol {
                ModelProtocol::Anthropic | ModelProtocol::Gemini => "isolated-model-key",
                _ => "Bearer isolated-model-key",
            },
        ))
        .respond_with(move |_: &wiremock::Request| {
            ResponseTemplate::new(200).set_body_json(
                responses
                    .get(next.fetch_add(1, Ordering::SeqCst))
                    .cloned()
                    .unwrap_or_else(|| json!({"unexpected":true})),
            )
        })
        .expect(count)
        .mount(&self.server)
        .await;
    }
}
fn reply(protocol: ModelProtocol, text: &str, tool: Option<(&str, &str, Value)>) -> Value {
    match protocol {
        ModelProtocol::OpenaiChat => {
            let calls:Vec<_>=tool.into_iter().map(|(id,name,args)|json!({"id":id,"type":"function","function":{"name":name,"arguments":args.to_string()}})).collect();
            json!({"choices":[{"finish_reason":if calls.is_empty(){"stop"}else{"tool_calls"},"message":{"role":"assistant","content":text,"tool_calls":calls}}]})
        }
        ModelProtocol::OpenaiResponses => {
            let mut output = vec![
                json!({"type":"reasoning","id":"rs_fixture","summary":[],"encrypted_content":"opaque-fixture-context"}),
            ];
            if let Some((id, name, args)) = tool {
                output.push(json!({"type":"function_call","id":format!("fc_{id}"),"call_id":id,"name":name,"arguments":args.to_string(),"status":"completed"}));
            }
            if !text.is_empty() {
                output.push(json!({"type":"message","role":"assistant","id":"msg_fixture","status":"completed","content":[{"type":"output_text","text":text,"annotations":[]}]}));
            }
            json!({"status":"completed","output":output})
        }
        ModelProtocol::Anthropic => {
            let mut content = vec![
                json!({"type":"thinking","thinking":"private reasoning","signature":"opaque-anthropic-signature"}),
            ];
            if !text.is_empty() {
                content.push(json!({"type":"text","text":text}));
            }
            let has_tool = tool.is_some();
            if let Some((id, name, args)) = tool {
                content.push(json!({"type":"tool_use","id":id,"name":name,"input":args}));
            }
            json!({"type":"message","role":"assistant","content":content,"stop_reason":if has_tool {"tool_use"}else{"end_turn"}})
        }
        ModelProtocol::Gemini => {
            let mut parts = vec![
                json!({"text":"private reasoning","thought":true,"thoughtSignature":"opaque-gemini-reasoning"}),
            ];
            if !text.is_empty() {
                parts.push(json!({"text":text}));
            }
            if let Some((id, name, args)) = tool {
                parts.push(json!({"functionCall":{"id":id,"name":name,"args":args},"thoughtSignature":"opaque-gemini-function"}));
            }
            json!({"candidates":[{"index":0,"finishReason":"STOP","content":{"role":"model","parts":parts}}]})
        }
    }
}
async fn wait_state(engine: &Engine, id: &str, state: AgentState) -> AgentSession {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let session = engine.agent_session(id).unwrap();
            if session.state == state {
                return session;
            }
            assert!(
                !matches!(
                    session.state,
                    AgentState::Failed | AgentState::Cancelled | AgentState::Interrupted
                ),
                "{session:?}"
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap()
}
async fn wait_failure(engine: &Engine, id: &str) -> AgentSession {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let s = engine.agent_session(id).unwrap();
            if s.state == AgentState::Failed {
                return s;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap()
}
async fn wait_requests(server: &MockServer, count: usize) {
    tokio::time::timeout(Duration::from_secs(3), async {
        while server.received_requests().await.unwrap().len() < count {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap()
}
fn start(engine: &Arc<Engine>, session: &AgentSession, prompt: &str) -> AgentSession {
    engine
        .send_agent_message(&session.id, &session.revision, prompt)
        .unwrap()
}

#[tokio::test]
async fn model_configuration_credentials_revisions_and_failed_publication_preserve_the_old_version()
{
    let f = Fixture::new(ModelProtocol::OpenaiChat).await;
    let original = f.provider.config.clone();
    assert!(f.provider.credential_saved);
    assert!(!serde_json::to_string(&f.engine.model_providers().unwrap())
        .unwrap()
        .contains("isolated-model-key"));
    let mut moved = original.clone();
    moved.base_url = "http://127.0.0.1:1".into();
    assert_eq!(
        f.engine.save_model_provider(moved, None).unwrap_err().code,
        "model_credential_target"
    );
    f.vault.fail.store(true, Ordering::SeqCst);
    assert_eq!(
        f.engine
            .save_model_provider(original.clone(), Some("new-key".into()))
            .unwrap_err()
            .code,
        "credential_store"
    );
    f.vault.fail.store(false, Ordering::SeqCst);
    f.engine
        .db
        .inject_failure(Some(moviepilot_core::db::WriteFailure {
            reject_put: Some(("model_providers".into(), None)),
            ..Default::default()
        }));
    assert_eq!(
        f.engine
            .save_model_provider(original.clone(), Some("unpublished-key".into()))
            .unwrap_err()
            .code,
        "database"
    );
    assert!(!f
        .vault
        .values
        .lock()
        .unwrap()
        .values()
        .any(|value| value == "unpublished-key"));
    assert_eq!(
        f.engine.model_providers().unwrap()[0].config.revision,
        original.revision
    );
    f.engine.db.inject_failure(None);
    let retained = f
        .engine
        .save_model_provider(original.clone(), None)
        .unwrap();
    assert!(retained.credential_saved);
    assert_eq!(
        f.engine
            .save_model_provider(original, Some("stale-key".into()))
            .unwrap_err()
            .code,
        "model_changed"
    );
    let cleared = f
        .engine
        .save_model_provider(retained.config, Some(String::new()))
        .unwrap();
    assert!(!cleared.credential_saved);
    assert!(!f
        .vault
        .values
        .lock()
        .unwrap()
        .values()
        .any(|value| value == "isolated-model-key"));
    let session = f
        .engine
        .create_agent_session(&cleared.config.id, "No credential", vec![])
        .unwrap();
    assert_eq!(
        f.engine
            .send_agent_message(&session.id, &session.revision, "hello")
            .unwrap_err()
            .code,
        "model_credentials"
    );
    assert!(f
        .engine
        .agent_session(&session.id)
        .unwrap()
        .messages
        .is_empty());
    let mut disabled = cleared.config;
    disabled.enabled = false;
    let disabled = f.engine.save_model_provider(disabled, None).unwrap();
    assert_eq!(
        f.engine
            .test_model_provider(&disabled.config.id)
            .await
            .unwrap_err()
            .code,
        "model_disabled"
    );
    f.engine
        .delete_model_provider(&disabled.config.id, &disabled.config.revision)
        .unwrap();
    assert!(f.engine.model_providers().unwrap().is_empty());
}

#[tokio::test]
async fn both_model_protocols_use_real_tools_and_preserve_their_conversation_wire_formats() {
    for protocol in [ModelProtocol::OpenaiChat, ModelProtocol::OpenaiResponses] {
        let f = Fixture::new(protocol).await;
        f.script(vec![
            reply(
                protocol,
                "",
                Some(("dashboard_call", "moviepilot_dashboard", json!({}))),
            ),
            reply(protocol, "Your library has zero items. 媒体库为空。", None),
            reply(protocol, "Still zero.", None),
        ])
        .await;
        let session = f.session(&["moviepilot_dashboard"]);
        start(&f.engine, &session, "How many library items?");
        let done = wait_state(&f.engine, &session.id, AgentState::Completed).await;
        assert_eq!(done.messages.len(), 3);
        assert_eq!(done.messages[1].tools[0].state, AgentToolState::Completed);
        assert_eq!(
            done.messages[1].tools[0].result.as_ref().unwrap()["data"]["library_items"],
            0
        );
        assert_eq!(
            f.engine.service_tool_history().unwrap()[0].state,
            ServiceToolCallState::Completed
        );
        start(&f.engine, &done, "And now?");
        wait_state(&f.engine, &session.id, AgentState::Completed).await;
        let requests = f.server.received_requests().await.unwrap();
        let first: Value = requests[0].body_json().unwrap();
        let second: Value = requests[1].body_json().unwrap();
        assert_eq!(first["model"], "user-selected-model");
        assert_eq!(first["store"], false);
        assert_eq!(first["stream"], true);
        assert_eq!(first["parallel_tool_calls"], false);
        if protocol == ModelProtocol::OpenaiChat {
            assert_eq!(
                first["tools"][0]["function"]["name"],
                "moviepilot_dashboard"
            );
            assert_eq!(second["messages"][3]["tool_call_id"], "dashboard_call");
        } else {
            assert_eq!(first["tools"][0]["name"], "moviepilot_dashboard");
            assert!(second["input"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v["encrypted_content"] == "opaque-fixture-context"));
            assert!(second["input"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v["type"] == "function_call_output" && v["call_id"] == "dashboard_call"));
        }
        assert!(!serde_json::to_string(&done)
            .unwrap()
            .contains("opaque-fixture-context"));
        let stored = f.engine.db.list::<Value>("agent_sessions").unwrap();
        assert!(!serde_json::to_string(&stored)
            .unwrap()
            .contains("isolated-model-key"));
    }
}

#[tokio::test]
async fn action_tools_wait_for_exact_review_and_denial_does_not_execute_them() {
    let protocol = ModelProtocol::OpenaiChat;
    let f = Fixture::new(protocol).await;
    let workflow = f
        .engine
        .save_workflow(Workflow {
            id: "agent-flow".into(),
            name: "Agent flow".into(),
            nodes: vec![WorkflowNode {
                id: "note".into(),
                name: "Note".into(),
                action: WorkflowAction::Notify {
                    message: "Agent-reviewed workflow".into(),
                },
                join: WorkflowJoin::All,
                fail_policy: None,
                timing: None,
                max_attempts: 1,
                retry_delay_seconds: 0,
                concurrency_key: None,
                when: String::new(),
                inputs: Default::default(),
            }],
            ..Default::default()
        })
        .unwrap();
    f.script(vec![
        reply(
            protocol,
            "I can run the saved workflow.",
            Some((
                "denied_call",
                "moviepilot_start_workflow",
                json!({"workflow_id":workflow.id}),
            )),
        ),
        reply(protocol, "Declined.", None),
        reply(
            protocol,
            "Run the workflow?",
            Some((
                "approved_call",
                "moviepilot_start_workflow",
                json!({"workflow_id":workflow.id}),
            )),
        ),
        reply(protocol, "Workflow started.", None),
    ])
    .await;
    let session = f.session(&["moviepilot_start_workflow"]);
    start(&f.engine, &session, "Run my workflow");
    let pending = wait_state(&f.engine, &session.id, AgentState::AwaitingApproval).await;
    assert!(f.engine.workflow_runs().unwrap().is_empty());
    assert!(f.engine.service_tool_history().unwrap().is_empty());
    assert_eq!(
        f.engine
            .review_agent_tool(&pending.id, &pending.revision, "wrong_call", true)
            .unwrap_err()
            .code,
        "agent_changed"
    );
    f.engine
        .review_agent_tool(&pending.id, &pending.revision, "denied_call", false)
        .unwrap();
    let denied = wait_state(&f.engine, &pending.id, AgentState::Completed).await;
    assert_eq!(denied.messages[1].tools[0].state, AgentToolState::Denied);
    assert!(f.engine.workflow_runs().unwrap().is_empty());
    start(&f.engine, &denied, "Yes, run it this time");
    let pending = wait_state(&f.engine, &session.id, AgentState::AwaitingApproval).await;
    f.engine
        .review_agent_tool(&pending.id, &pending.revision, "approved_call", true)
        .unwrap();
    let completed = wait_state(&f.engine, &pending.id, AgentState::Completed).await;
    assert_eq!(
        completed.messages[4].tools[0].state,
        AgentToolState::Completed
    );
    assert_eq!(f.engine.workflow_runs().unwrap().len(), 1);
    assert_eq!(
        f.engine
            .review_agent_tool(&pending.id, &pending.revision, "approved_call", true)
            .unwrap_err()
            .code,
        "agent_changed"
    );
}

#[tokio::test]
async fn unselected_tools_are_returned_as_failures_without_host_execution() {
    let protocol = ModelProtocol::OpenaiResponses;
    let f = Fixture::new(protocol).await;
    f.script(vec![
        reply(
            protocol,
            "",
            Some((
                "unexpected_action",
                "moviepilot_start_workflow",
                json!({"workflow_id":"anything"}),
            )),
        ),
        reply(protocol, "That tool is unavailable.", None),
    ])
    .await;
    let session = f.session(&[]);
    start(&f.engine, &session, "Hello");
    let done = wait_state(&f.engine, &session.id, AgentState::Completed).await;
    assert_eq!(
        done.messages[1].tools[0].error_code.as_deref(),
        Some("tool_unknown")
    );
    assert!(f.engine.workflow_runs().unwrap().is_empty());
    assert!(f.engine.service_tool_history().unwrap().is_empty());
    let request: Value = f.server.received_requests().await.unwrap()[0]
        .body_json()
        .unwrap();
    assert!(request.get("tools").is_none());
}

#[tokio::test]
async fn stopping_a_model_request_is_prompt_and_does_not_retry_generation() {
    let f = Fixture::new(ModelProtocol::OpenaiChat).await;
    Mock::given(path("/chat/completions"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(reply(ModelProtocol::OpenaiChat, "Late reply", None))
                .set_delay(Duration::from_secs(20)),
        )
        .expect(1)
        .mount(&f.server)
        .await;
    let session = f.session(&[]);
    start(&f.engine, &session, "Slow question");
    wait_requests(&f.server, 1).await;
    let running = f.engine.agent_session(&session.id).unwrap();
    let cancelled = f
        .engine
        .stop_agent_session(&running.id, &running.revision)
        .unwrap();
    assert_eq!(cancelled.state, AgentState::Cancelled);
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let now = f.engine.agent_session(&session.id).unwrap();
            match f.engine.delete_agent_session(&now.id, &now.revision) {
                Ok(()) => break,
                Err(error) if error.code == "agent_busy" => {
                    tokio::time::sleep(Duration::from_millis(5)).await
                }
                Err(error) => panic!("{error:?}"),
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(f.server.received_requests().await.unwrap().len(), 1);
}

#[tokio::test]
async fn cancellation_during_a_read_tool_records_interruption_and_keeps_wire_history_consistent() {
    let f = Fixture::new(ModelProtocol::OpenaiChat).await;
    let metadata = MockServer::start().await;
    let mut settings = f.engine.settings().unwrap();
    settings.tmdb_url = metadata.uri();
    f.engine.save_settings(settings).unwrap();
    f.engine
        .set_secret("tmdb_token", "isolated-metadata-key")
        .unwrap();
    Mock::given(path("/movie/42"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"id":42,"title":"Late"}))
                .set_delay(Duration::from_secs(20)),
        )
        .expect(1)
        .mount(&metadata)
        .await;
    f.script(vec![reply(
        ModelProtocol::OpenaiChat,
        "",
        Some((
            "details",
            "moviepilot_media_details",
            json!({"id":42,"kind":"movie"}),
        )),
    )])
    .await;
    let session = f.session(&["moviepilot_media_details"]);
    start(&f.engine, &session, "Get details");
    wait_requests(&metadata, 1).await;
    let running = f.engine.agent_session(&session.id).unwrap();
    let cancelled = f
        .engine
        .stop_agent_session(&running.id, &running.revision)
        .unwrap();
    assert_eq!(
        cancelled.messages[1].tools[0].state,
        AgentToolState::Interrupted
    );
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if f.engine.service_tool_history().unwrap()[0].state
                == ServiceToolCallState::Interrupted
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    let stored: Value = f
        .engine
        .db
        .get("agent_sessions", &session.id)
        .unwrap()
        .unwrap();
    assert_eq!(
        stored["wire"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|v| v["tool_call_id"] == "details")
            .count(),
        1
    );
    assert_eq!(f.server.received_requests().await.unwrap().len(), 1);
}

#[tokio::test]
async fn restart_recovers_running_calls_without_replay_and_preserves_pending_reviews() {
    let protocol = ModelProtocol::OpenaiResponses;
    let f = Fixture::new(protocol).await;
    f.script(vec![
        reply(
            protocol,
            "",
            Some((
                "review",
                "moviepilot_cancel_job",
                json!({"id":"unavailable-job"}),
            )),
        ),
        reply(protocol, "I will not repeat the interrupted action.", None),
    ])
    .await;
    let session = f.session(&["moviepilot_cancel_job"]);
    start(&f.engine, &session, "Stop a job");
    let pending = wait_state(&f.engine, &session.id, AgentState::AwaitingApproval).await;
    let reopened = Engine::with_vault(f.root.path(), f.vault.clone()).unwrap();
    assert_eq!(
        reopened.agent_session(&pending.id).unwrap().state,
        AgentState::AwaitingApproval
    );
    let mut stored: Value = reopened
        .db
        .get("agent_sessions", &pending.id)
        .unwrap()
        .unwrap();
    stored["session"]["state"] = json!("running");
    stored["session"]["messages"][1]["tools"][0]["state"] = json!("running");
    reopened
        .db
        .put("agent_sessions", &pending.id, &stored)
        .unwrap();
    drop(reopened);
    let recovered = Engine::with_vault(f.root.path(), f.vault.clone()).unwrap();
    let interrupted = recovered.agent_session(&pending.id).unwrap();
    assert_eq!(interrupted.state, AgentState::Interrupted);
    assert_eq!(
        interrupted.messages[1].tools[0].state,
        AgentToolState::Interrupted
    );
    assert!(recovered.service_tool_history().unwrap().is_empty());
    start(&recovered, &interrupted, "Continue with a new question");
    let done = wait_state(&recovered, &pending.id, AgentState::Completed).await;
    assert_eq!(done.messages.len(), 4);
    assert!(recovered.service_tool_history().unwrap().is_empty());
    let request: Value = f.server.received_requests().await.unwrap()[1]
        .body_json()
        .unwrap();
    assert_eq!(
        request["input"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|v| v["type"] == "function_call_output" && v["call_id"] == "review")
            .count(),
        1
    );
}

#[tokio::test]
async fn provider_edits_during_generation_prevent_later_tool_execution() {
    let protocol = ModelProtocol::OpenaiChat;
    let f = Fixture::new(protocol).await;
    Mock::given(path("/chat/completions"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(reply(
                    protocol,
                    "",
                    Some(("call", "moviepilot_dashboard", json!({}))),
                ))
                .set_delay(Duration::from_millis(250)),
        )
        .expect(1)
        .mount(&f.server)
        .await;
    let session = f.session(&["moviepilot_dashboard"]);
    start(&f.engine, &session, "Dashboard");
    wait_requests(&f.server, 1).await;
    let mut config = f.provider.config.clone();
    config.model = "edited-model".into();
    f.engine.save_model_provider(config, None).unwrap();
    let failed = wait_failure(&f.engine, &session.id).await;
    assert_eq!(failed.error_code.as_deref(), Some("model_changed"));
    assert!(f.engine.service_tool_history().unwrap().is_empty());
}

#[tokio::test]
async fn invalid_responses_fail_without_retries_and_step_limits_bound_model_loops() {
    let protocol = ModelProtocol::OpenaiChat;
    for response in [
        json!({"choices":[{"finish_reason":"length","message":{"content":"partial"}}]}),
        json!({"choices":[{"finish_reason":"stop","message":{}}]}),
        json!({"choices":[{"finish_reason":"tool_calls","message":{"tool_calls":[{"id":"call","type":"function","function":{"name":"moviepilot_dashboard","arguments":"not-json"}}]}}]}),
    ] {
        let f = Fixture::new(protocol).await;
        f.script(vec![response]).await;
        let session = f.session(&[]);
        start(&f.engine, &session, "Hello");
        let failed = wait_failure(&f.engine, &session.id).await;
        assert!(matches!(
            failed.error_code.as_deref(),
            Some("model_response" | "model_incomplete")
        ));
        assert!(f.engine.service_tool_history().unwrap().is_empty());
    }
    let f = Fixture::new(protocol).await;
    f.script(
        (0..12)
            .map(|n| {
                reply(
                    protocol,
                    "",
                    Some((&format!("loop_{n}"), "unknown_tool", json!({}))),
                )
            })
            .collect(),
    )
    .await;
    let session = f.session(&[]);
    start(&f.engine, &session, "Loop");
    let failed = wait_failure(&f.engine, &session.id).await;
    assert_eq!(failed.error_code.as_deref(), Some("agent_step_limit"));
    assert_eq!(f.server.received_requests().await.unwrap().len(), 12);
}

#[tokio::test]
async fn provider_catalog_connection_test_and_errors_use_bounded_authenticated_requests() {
    for protocol in [ModelProtocol::OpenaiResponses, ModelProtocol::OpenaiChat] {
        let f = Fixture::new(protocol).await;
        Mock::given(path("/models"))
            .and(header("authorization", "Bearer isolated-model-key"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"data":[{"id":"b"},{"id":"a"},{"id":"a"}]})),
            )
            .expect(1)
            .mount(&f.server)
            .await;
        f.script(vec![reply(protocol, "OK", None)]).await;
        assert_eq!(
            f.engine.model_catalog(&f.provider.config.id).await.unwrap(),
            vec!["a", "b"]
        );
        assert_eq!(
            f.engine
                .test_model_provider(&f.provider.config.id)
                .await
                .unwrap()
                .reply,
            "OK"
        );
    }
    let f = Fixture::new(ModelProtocol::OpenaiChat).await;
    Mock::given(path("/chat/completions"))
        .respond_with(ResponseTemplate::new(401).set_body_string("PRIVATE_PROVIDER_ERROR"))
        .expect(1)
        .mount(&f.server)
        .await;
    let error = f
        .engine
        .test_model_provider(&f.provider.config.id)
        .await
        .unwrap_err();
    assert_eq!(error.code, "authentication");
    assert!(!error.message.contains("PRIVATE_PROVIDER_ERROR"));
}

#[tokio::test]
async fn local_no_auth_models_session_paging_revisions_and_context_validation_are_explicit() {
    let f = Fixture::new(ModelProtocol::OpenaiChat).await;
    let mut config = f.provider.config.clone();
    config.credential_required = false;
    let local = f.engine.save_model_provider(config, None).unwrap();
    assert!(!local.credential_saved);
    Mock::given(path("/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(reply(
            ModelProtocol::OpenaiChat,
            "Local response",
            None,
        )))
        .expect(1)
        .mount(&f.server)
        .await;
    let session = f.session(&[]);
    let renamed = f
        .engine
        .rename_agent_session(&session.id, &session.revision, "Renamed")
        .unwrap();
    assert_eq!(
        f.engine
            .delete_agent_session(&session.id, &session.revision)
            .unwrap_err()
            .code,
        "agent_changed"
    );
    assert_eq!(
        f.engine
            .send_agent_message(&renamed.id, &renamed.revision, &"x".repeat(16385))
            .unwrap_err()
            .code,
        "agent_validation"
    );
    start(&f.engine, &renamed, "Hello");
    let done = wait_state(&f.engine, &session.id, AgentState::Completed).await;
    assert!(!f.server.received_requests().await.unwrap()[0]
        .headers
        .contains_key("authorization"));
    for n in 0..30 {
        f.engine
            .create_agent_session(&local.config.id, &format!("Session {n}"), vec![])
            .unwrap();
    }
    let page = f.engine.agent_sessions(1).unwrap();
    assert_eq!(page.total, 31);
    assert_eq!(page.items.len(), 30);
    assert_eq!(f.engine.agent_sessions(2).unwrap().items.len(), 1);
    assert!(f.engine.agent_sessions(0).is_err());
    f.engine
        .delete_agent_session(&done.id, &done.revision)
        .unwrap();
    assert_eq!(f.engine.agent_sessions(1).unwrap().total, 30);
}

#[tokio::test]
async fn duplicate_tool_ids_and_changed_review_targets_never_repeat_host_actions() {
    let protocol = ModelProtocol::OpenaiChat;
    let f = Fixture::new(protocol).await;
    f.script(vec![
        reply(
            protocol,
            "",
            Some(("same_id", "moviepilot_dashboard", json!({}))),
        ),
        reply(
            protocol,
            "",
            Some(("same_id", "moviepilot_dashboard", json!({}))),
        ),
    ])
    .await;
    let session = f.session(&["moviepilot_dashboard"]);
    start(&f.engine, &session, "Read dashboard");
    let failed = wait_failure(&f.engine, &session.id).await;
    assert_eq!(failed.error_code.as_deref(), Some("model_response"));
    assert_eq!(f.engine.service_tool_history().unwrap().len(), 1);
    let f = Fixture::new(protocol).await;
    f.script(vec![reply(
        protocol,
        "",
        Some(("review", "moviepilot_cancel_job", json!({"id":"any-job"}))),
    )])
    .await;
    let session = f.session(&["moviepilot_cancel_job"]);
    start(&f.engine, &session, "Cancel job");
    let pending = wait_state(&f.engine, &session.id, AgentState::AwaitingApproval).await;
    let mut changed = f.provider.config.clone();
    changed.enabled = false;
    f.engine.save_model_provider(changed, None).unwrap();
    f.engine
        .review_agent_tool(&pending.id, &pending.revision, "review", true)
        .unwrap();
    let failed = wait_failure(&f.engine, &pending.id).await;
    assert_eq!(failed.error_code.as_deref(), Some("model_disabled"));
    assert_eq!(
        failed.messages[1].tools[0].state,
        AgentToolState::Interrupted
    );
    assert!(f.engine.service_tool_history().unwrap().is_empty());
}

#[tokio::test]
async fn two_worker_limit_rejects_extra_turns_before_persistence_and_releases_on_stop() {
    let f = Fixture::new(ModelProtocol::OpenaiChat).await;
    Mock::given(path("/chat/completions"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(reply(ModelProtocol::OpenaiChat, "Late", None))
                .set_delay(Duration::from_secs(20)),
        )
        .expect(3)
        .mount(&f.server)
        .await;
    let first = f.session(&[]);
    let second = f.session(&[]);
    let third = f.session(&[]);
    start(&f.engine, &first, "First");
    start(&f.engine, &second, "Second");
    wait_requests(&f.server, 2).await;
    assert_eq!(
        f.engine
            .model_catalog(&f.provider.config.id)
            .await
            .unwrap_err()
            .code,
        "agent_busy"
    );
    assert_eq!(
        f.engine
            .test_model_provider(&f.provider.config.id)
            .await
            .unwrap_err()
            .code,
        "agent_busy"
    );
    assert_eq!(
        f.engine
            .send_agent_message(&third.id, &third.revision, "Third")
            .unwrap_err()
            .code,
        "agent_busy"
    );
    assert!(f
        .engine
        .agent_session(&third.id)
        .unwrap()
        .messages
        .is_empty());
    for session in [&first, &second] {
        let current = f.engine.agent_session(&session.id).unwrap();
        f.engine
            .stop_agent_session(&current.id, &current.revision)
            .unwrap();
    }
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            match f
                .engine
                .send_agent_message(&third.id, &third.revision, "Third")
            {
                Ok(_) => break,
                Err(e) if e.code == "agent_busy" => {
                    tokio::time::sleep(Duration::from_millis(5)).await
                }
                Err(e) => panic!("{e:?}"),
            }
        }
    })
    .await
    .unwrap();
    wait_requests(&f.server, 3).await;
    let current = f.engine.agent_session(&third.id).unwrap();
    f.engine
        .stop_agent_session(&current.id, &current.revision)
        .unwrap();
}

#[tokio::test]
async fn provider_validation_and_conversation_context_limits_fail_before_network_access() {
    let f = Fixture::new(ModelProtocol::OpenaiChat).await;
    for address in [
        "http://user:password@localhost/v1",
        "https://example.invalid/v1?secret=key",
        "file:///models",
        "invalid",
    ] {
        let mut invalid = config(address, ModelProtocol::OpenaiChat);
        invalid.credential_required = false;
        assert_eq!(
            f.engine
                .save_model_provider(invalid, None)
                .unwrap_err()
                .code,
            "configuration"
        );
    }
    let mut invalid = config(&f.server.uri(), ModelProtocol::OpenaiChat);
    invalid.max_output_tokens = 0;
    assert_eq!(
        f.engine
            .save_model_provider(invalid, None)
            .unwrap_err()
            .code,
        "agent_validation"
    );
    let session = f.session(&[]);
    let mut saved: Value = f
        .engine
        .db
        .get("agent_sessions", &session.id)
        .unwrap()
        .unwrap();
    saved["wire"] = json!([{"role":"user","content":"x".repeat(901*1024)}]);
    f.engine
        .db
        .put("agent_sessions", &session.id, &saved)
        .unwrap();
    assert_eq!(
        f.engine
            .send_agent_message(&session.id, &session.revision, "More")
            .unwrap_err()
            .code,
        "agent_context_limit"
    );
    assert!(f.server.received_requests().await.unwrap().is_empty());
    assert!(f
        .engine
        .agent_session(&session.id)
        .unwrap()
        .messages
        .is_empty());
}

#[tokio::test]
async fn conversations_can_switch_to_a_matching_protocol_after_provider_removal() {
    let protocol = ModelProtocol::OpenaiChat;
    let f = Fixture::new(protocol).await;
    f.script(vec![
        reply(protocol, "First response", None),
        reply(protocol, "Second model response", None),
    ])
    .await;
    let session = f.session(&[]);
    start(&f.engine, &session, "First question");
    let done = wait_state(&f.engine, &session.id, AgentState::Completed).await;
    f.engine
        .delete_model_provider(&f.provider.config.id, &f.provider.config.revision)
        .unwrap();
    assert_eq!(
        f.engine
            .send_agent_message(&done.id, &done.revision, "Second question")
            .unwrap_err()
            .code,
        "model_missing"
    );
    let other = f
        .engine
        .save_model_provider(
            config(&f.server.uri(), ModelProtocol::OpenaiResponses),
            Some("isolated-model-key".into()),
        )
        .unwrap();
    assert_eq!(
        f.engine
            .set_agent_provider(&done.id, &done.revision, &other.config.id)
            .unwrap_err()
            .code,
        "agent_protocol_changed"
    );
    let mut replacement = config(&f.server.uri(), protocol);
    replacement.model = "second-selected-model".into();
    let replacement = f
        .engine
        .save_model_provider(replacement, Some("isolated-model-key".into()))
        .unwrap();
    assert_eq!(
        f.engine
            .set_agent_provider(&done.id, &session.revision, &replacement.config.id)
            .unwrap_err()
            .code,
        "agent_changed"
    );
    let switched = f
        .engine
        .set_agent_provider(&done.id, &done.revision, &replacement.config.id)
        .unwrap();
    assert_eq!(switched.messages.len(), 2);
    assert_eq!(switched.state, AgentState::Ready);
    start(&f.engine, &switched, "Second question");
    let completed = wait_state(&f.engine, &done.id, AgentState::Completed).await;
    assert_eq!(completed.messages.len(), 4);
    let request: Value = f.server.received_requests().await.unwrap()[1]
        .body_json()
        .unwrap();
    assert_eq!(request["model"], "second-selected-model");
    assert_eq!(request["messages"][1]["content"], "First question");
}

#[path = "agent/streaming.rs"]
mod streaming;

#[path = "agent/native_protocols.rs"]
mod native_protocols;
