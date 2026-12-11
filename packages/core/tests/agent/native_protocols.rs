use super::streaming::{data, event, fixture, Part};
use super::*;
use wiremock::matchers::method;

const NATIVE: [ModelProtocol; 2] = [ModelProtocol::Anthropic, ModelProtocol::Gemini];
fn generation_path(protocol: ModelProtocol) -> &'static str {
    match protocol {
        ModelProtocol::Anthropic => "/messages",
        ModelProtocol::Gemini => "/models/user-selected-model:streamGenerateContent",
        _ => unreachable!(),
    }
}
fn workflow(f: &Fixture) {
    f.engine
        .save_workflow(Workflow {
            id: "native-flow".into(),
            name: "Native protocol workflow".into(),
            nodes: vec![WorkflowNode {
                id: "note".into(),
                name: "Note".into(),
                action: WorkflowAction::Notify {
                    message: "Native protocol approved action".into(),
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
}
fn start_message() -> Part {
    event(
        json!({"type":"message_start","message":{"type":"message","role":"assistant","content":[],"stop_reason":null}}),
    )
}
fn text_start(index: u64, text: &str) -> Part {
    event(
        json!({"type":"content_block_start","index":index,"content_block":{"type":"text","text":text}}),
    )
}
fn block_stop(index: u64) -> Part {
    event(json!({"type":"content_block_stop","index":index}))
}
fn message_stop(reason: &str) -> Vec<Part> {
    vec![
        event(
            json!({"type":"message_delta","delta":{"stop_reason":reason},"usage":{"output_tokens":12}}),
        ),
        event(json!({"type":"message_stop"})),
    ]
}
fn google_chunk(parts: Vec<Value>, finish: bool) -> Part {
    let mut candidate = json!({"index":0,"content":{"role":"model","parts":parts}});
    if finish {
        candidate["finishReason"] = json!("STOP");
    }
    event(json!({"candidates":[candidate]}))
}
fn simple(protocol: ModelProtocol, text: &str) -> Vec<Part> {
    match protocol {
        ModelProtocol::Anthropic => {
            let mut parts = vec![start_message(), text_start(0, text), block_stop(0)];
            parts.extend(message_stop("end_turn"));
            parts
        }
        ModelProtocol::Gemini => vec![google_chunk(vec![json!({"text":text})], true)],
        _ => unreachable!(),
    }
}
fn paused_text(protocol: ModelProtocol, text: &str) -> Vec<Part> {
    match protocol {
        ModelProtocol::Anthropic => vec![start_message(), text_start(0, text), Part::Pause],
        ModelProtocol::Gemini => vec![google_chunk(vec![json!({"text":text})], false), Part::Pause],
        _ => unreachable!(),
    }
}
async fn wait_partial(f: &Fixture, id: &str) -> AgentSession {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let session = f.engine.agent_session(id).unwrap();
            if session.messages.iter().any(|message| message.incomplete) {
                return session;
            }
            assert_eq!(session.state, AgentState::Running, "{session:?}");
            tokio::time::sleep(Duration::from_millis(5)).await
        }
    })
    .await
    .unwrap()
}
async fn wait_stream_request(server: &super::streaming::StreamServer) {
    tokio::time::timeout(Duration::from_secs(5), async {
        while server.requests.lock().unwrap().is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await
        }
    })
    .await
    .unwrap();
}
fn results(body: &Value, protocol: ModelProtocol) -> Vec<&Value> {
    match protocol {
        ModelProtocol::Anthropic => body["messages"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|message| message["content"].as_array().unwrap())
            .filter(|part| part["type"] == "tool_result")
            .collect(),
        ModelProtocol::Gemini => body["contents"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|message| message["parts"].as_array().unwrap())
            .filter_map(|part| part.get("functionResponse"))
            .collect(),
        _ => unreachable!(),
    }
}

#[tokio::test]
async fn native_json_protocols_preserve_private_context_and_call_real_services_after_exact_action_review(
) {
    for protocol in NATIVE {
        let f = Fixture::new(protocol).await;
        workflow(&f);
        f.script(vec![
            reply(
                protocol,
                "Checking.",
                Some(("native_read", "moviepilot_dashboard", json!({}))),
            ),
            reply(
                protocol,
                "Review the workflow.",
                Some((
                    "native_action",
                    "moviepilot_start_workflow",
                    json!({"workflow_id":"native-flow"}),
                )),
            ),
            reply(protocol, "Started.", None),
        ])
        .await;
        let chat = f.session(&["moviepilot_dashboard", "moviepilot_start_workflow"]);
        start(
            &f.engine,
            &chat,
            "Run my workflow after checking the dashboard.",
        );
        let pending = wait_state(&f.engine, &chat.id, AgentState::AwaitingApproval).await;
        assert_eq!(
            pending.messages[1].tools[0].result.as_ref().unwrap()["data"]["library_items"],
            0
        );
        assert!(f.engine.workflow_runs().unwrap().is_empty());
        f.engine
            .review_agent_tool(&chat.id, &pending.revision, "native_action", true)
            .unwrap();
        let completed = wait_state(&f.engine, &chat.id, AgentState::Completed).await;
        assert_eq!(completed.messages.last().unwrap().text, "Started.");
        assert_eq!(f.engine.workflow_runs().unwrap().len(), 1);
        assert!(!serde_json::to_string(&completed)
            .unwrap()
            .contains("private reasoning"));
        assert!(!serde_json::to_string(&completed)
            .unwrap()
            .contains("opaque-"));
        let requests = f.server.received_requests().await.unwrap();
        assert_eq!(requests.len(), 3);
        for request in &requests {
            assert!(!request.headers.contains_key("authorization"));
            assert!(!request.url.query().unwrap_or_default().contains("key"));
            let key = if protocol == ModelProtocol::Anthropic {
                "x-api-key"
            } else {
                "x-goog-api-key"
            };
            assert_eq!(request.headers[key], "isolated-model-key");
            if protocol == ModelProtocol::Anthropic {
                assert_eq!(request.headers["anthropic-version"], "2023-06-01");
            }
        }
        let first: Value = requests[0].body_json().unwrap();
        let second: Value = requests[1].body_json().unwrap();
        let third: Value = requests[2].body_json().unwrap();
        if protocol == ModelProtocol::Anthropic {
            assert_eq!(first["max_tokens"], 4096);
            assert_eq!(
                first["messages"][0]["content"][0]["text"],
                "Run my workflow after checking the dashboard."
            );
            assert_eq!(first["tools"][0]["input_schema"]["type"], "object");
            assert_eq!(first["tool_choice"]["disable_parallel_tool_use"], true);
            assert_eq!(
                second["messages"][1]["content"][0]["signature"],
                "opaque-anthropic-signature"
            );
            assert_eq!(results(&second, protocol)[0]["tool_use_id"], "native_read");
            assert_eq!(results(&third, protocol)[1]["is_error"], false);
        } else {
            assert_eq!(first["generationConfig"]["maxOutputTokens"], 4096);
            assert_eq!(
                first["contents"][0]["parts"][0]["text"],
                "Run my workflow after checking the dashboard."
            );
            assert_eq!(
                first["tools"][0]["functionDeclarations"][0]["parametersJsonSchema"]["type"],
                "object"
            );
            assert_eq!(
                second["contents"][1]["parts"][2]["thoughtSignature"],
                "opaque-gemini-function"
            );
            assert_eq!(results(&second, protocol)[0]["id"], "native_read");
            assert_eq!(
                results(&second, protocol)[0]["response"]["data"]["library_items"],
                0
            );
        }
    }
}

#[tokio::test]
async fn gemini_calls_without_native_ids_get_local_review_ids_and_grouped_responses_without_fabricated_provider_ids(
) {
    let protocol = ModelProtocol::Gemini;
    let f = Fixture::new(protocol).await;
    let calls = json!({"candidates":[{"finishReason":"STOP","content":{"role":"model","parts":[{"functionCall":{"name":"moviepilot_dashboard","args":{}}},{"functionCall":{"name":"moviepilot_dashboard","args":{}}},{"functionCall":{"name":"moviepilot_start_workflow","args":{"workflow_id":"native-flow"}},"thoughtSignature":"signed-function"}]}}]});
    f.script(vec![calls, reply(protocol, "Declined.", None)])
        .await;
    let chat = f.session(&["moviepilot_dashboard", "moviepilot_start_workflow"]);
    start(&f.engine, &chat, "Check and run");
    let pending = wait_state(&f.engine, &chat.id, AgentState::AwaitingApproval).await;
    let calls = &pending.messages[1].tools;
    let ids: std::collections::HashSet<_> = calls.iter().map(|call| call.id.as_str()).collect();
    assert_eq!(ids.len(), 3);
    assert_eq!(calls[0].state, AgentToolState::Completed);
    assert_eq!(calls[1].state, AgentToolState::Completed);
    f.engine
        .review_agent_tool(&chat.id, &pending.revision, &calls[2].id, false)
        .unwrap();
    let completed = wait_state(&f.engine, &chat.id, AgentState::Completed).await;
    assert_eq!(completed.messages[1].tools[2].state, AgentToolState::Denied);
    assert!(f.engine.workflow_runs().unwrap().is_empty());
    assert_eq!(f.engine.service_tool_history().unwrap().len(), 2);
    let body: Value = f.server.received_requests().await.unwrap()[1]
        .body_json()
        .unwrap();
    assert_eq!(body["contents"].as_array().unwrap().len(), 3);
    assert_eq!(body["contents"][2]["parts"].as_array().unwrap().len(), 3);
    assert!(results(&body, protocol)
        .iter()
        .all(|result| result.get("id").is_none()));
    assert_eq!(
        results(&body, protocol)[2]["response"]["error"]["code"],
        "agent_denied"
    );
    assert_eq!(
        body["contents"][1]["parts"][2]["thoughtSignature"],
        "signed-function"
    );
}

#[tokio::test]
async fn native_model_catalogs_follow_bounded_cursors_and_filter_google_embedding_models() {
    for protocol in NATIVE {
        let f = Fixture::new(protocol).await;
        Mock::given(method("GET")).and(path("/models")).respond_with(move|request:&wiremock::Request|{
            let query:HashMap<_,_>=request.url.query_pairs().into_owned().collect();
            let page=if protocol==ModelProtocol::Anthropic{query.get("after_id")}else{query.get("pageToken")};
            let body=if protocol==ModelProtocol::Anthropic {
                assert_eq!(query.get("limit").map(String::as_str),Some("1000"));
                if let Some(page)=page {assert_eq!(page,"opaque token&x");json!({"data":[{"id":"model-a"},{"id":"model-c"}],"has_more":false})}else{json!({"data":[{"id":"model-b"},{"id":"model-a"}],"has_more":true,"last_id":"opaque token&x"})}
            }else {
                assert_eq!(query.get("pageSize").map(String::as_str),Some("1000"));
                if let Some(page)=page {assert_eq!(page,"opaque token&x");json!({"models":[{"name":"models/model-a","supportedGenerationMethods":["generateContent"]},{"name":"models/model-c","supportedGenerationMethods":["generateContent"]},{"name":"models/model-b","supportedGenerationMethods":["generateContent"]}]})}else{json!({"models":[{"name":"models/model-b","supportedGenerationMethods":["generateContent"]},{"name":"models/embed","supportedGenerationMethods":["embedContent"]}],"nextPageToken":"opaque token&x"})}
            };ResponseTemplate::new(200).set_body_json(body)
        }).expect(2).mount(&f.server).await;
        assert_eq!(
            f.engine.model_catalog(&f.provider.config.id).await.unwrap(),
            ["model-a", "model-b", "model-c"]
        );
        for request in f.server.received_requests().await.unwrap() {
            let key = if protocol == ModelProtocol::Anthropic {
                "x-api-key"
            } else {
                "x-goog-api-key"
            };
            assert_eq!(request.headers[key], "isolated-model-key");
            assert!(!request.headers.contains_key("authorization"));
            assert!(!request.url.query().unwrap().contains("isolated-model-key"));
        }
    }
}

#[tokio::test]
async fn native_profiles_can_explicitly_use_no_auth_and_model_tests_never_execute_tools() {
    for protocol in NATIVE {
        let f = Fixture::new(protocol).await;
        let mut config = f.provider.config.clone();
        config.credential_required = false;
        f.engine.save_model_provider(config, None).unwrap();
        Mock::given(method("GET"))
            .and(path("/models"))
            .respond_with(ResponseTemplate::new(200).set_body_json(
                if protocol == ModelProtocol::Anthropic {
                    json!({"data":[],"has_more":false})
                } else {
                    json!({"models":[]})
                },
            ))
            .expect(1)
            .mount(&f.server)
            .await;
        Mock::given(method("POST"))
            .and(path(generation_path(protocol)))
            .respond_with(ResponseTemplate::new(200).set_body_json(reply(protocol, "OK", None)))
            .expect(1)
            .mount(&f.server)
            .await;
        assert!(f
            .engine
            .model_catalog(&f.provider.config.id)
            .await
            .unwrap()
            .is_empty());
        assert_eq!(
            f.engine
                .test_model_provider(&f.provider.config.id)
                .await
                .unwrap()
                .reply,
            "OK"
        );
        for request in f.server.received_requests().await.unwrap() {
            assert!(!request.headers.contains_key("authorization"));
            assert!(!request.headers.contains_key("x-api-key"));
            assert!(!request.headers.contains_key("x-goog-api-key"));
            if request.method == wiremock::http::Method::POST {
                let body: Value = request.body_json().unwrap();
                assert!(body.get("tools").is_none());
            }
        }
        assert!(f.engine.service_tool_history().unwrap().is_empty());
    }
}

#[tokio::test]
async fn native_streams_checkpoint_visible_text_and_preserve_thinking_signatures_privately_across_turns(
) {
    for protocol in NATIVE {
        let first = if protocol == ModelProtocol::Anthropic {
            let mut parts = vec![
                start_message(),
                event(
                    json!({"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":"","signature":""}}),
                ),
                event(
                    json!({"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"private stream reasoning"}}),
                ),
                event(
                    json!({"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":"signed-"}}),
                ),
                event(
                    json!({"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":"thinking"}}),
                ),
                block_stop(0),
                text_start(1, "Hello 中文"),
                Part::Pause,
                event(
                    json!({"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":" 👋"}}),
                ),
                block_stop(1),
            ];
            parts.extend(message_stop("end_turn"));
            parts
        } else {
            vec![
                google_chunk(
                    vec![
                        json!({"text":"private stream reasoning","thought":true,"thoughtSignature":"signed-thinking"}),
                        json!({"text":"Hello 中文"}),
                    ],
                    false,
                ),
                Part::Pause,
                google_chunk(
                    vec![
                        json!({"text":" 👋"}),
                        json!({"text":"","thoughtSignature":"signed-final-text"}),
                    ],
                    true,
                ),
            ]
        };
        let (f, server) = fixture(protocol, vec![first, simple(protocol, "Follow-up")]).await;
        let chat = f.session(&[]);
        start(&f.engine, &chat, "Question");
        let live = wait_partial(&f, &chat.id).await;
        assert_eq!(live.messages[1].text, "Hello 中文");
        assert_eq!(live.state, AgentState::Running);
        assert!(!serde_json::to_string(&live)
            .unwrap()
            .contains("private stream reasoning"));
        server.advance();
        let done = wait_state(&f.engine, &chat.id, AgentState::Completed).await;
        assert_eq!(done.messages[1].id, live.messages[1].id);
        assert_eq!(done.messages[1].text, "Hello 中文 👋");
        assert!(!done.messages[1].incomplete);
        start(&f.engine, &done, "Follow up");
        wait_state(&f.engine, &chat.id, AgentState::Completed).await;
        let body = server.requests.lock().unwrap()[1].clone();
        if protocol == ModelProtocol::Anthropic {
            assert_eq!(
                body["messages"][1]["content"][0]["signature"],
                "signed-thinking"
            );
        } else {
            assert_eq!(
                body["contents"][1]["parts"][0]["thoughtSignature"],
                "signed-thinking"
            );
            assert_eq!(
                body["contents"][1]["parts"][3]["thoughtSignature"],
                "signed-final-text"
            );
            assert_eq!(body["contents"][1]["parts"].as_array().unwrap().len(), 4);
        }
    }
}

#[tokio::test]
async fn native_streamed_function_requests_wait_for_terminal_validation_then_require_action_approval(
) {
    for protocol in NATIVE {
        let first = if protocol == ModelProtocol::Anthropic {
            let mut parts = vec![
                start_message(),
                event(
                    json!({"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"stream-action","name":"moviepilot_start_workflow","input":{}}}),
                ),
                event(
                    json!({"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{\"workflow_id\":"}}),
                ),
                Part::Pause,
                event(
                    json!({"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"\"native-flow\"}"}}),
                ),
                block_stop(0),
            ];
            parts.extend(message_stop("tool_use"));
            parts
        } else {
            vec![
                google_chunk(
                    vec![
                        json!({"functionCall":{"id":"stream-action","name":"moviepilot_start_workflow","args":{"workflow_id":"native-flow"}},"thoughtSignature":"signed-call"}),
                    ],
                    false,
                ),
                Part::Pause,
                google_chunk(vec![], true),
            ]
        };
        let (f, server) = fixture(protocol, vec![first, simple(protocol, "Started")]).await;
        workflow(&f);
        let chat = f.session(&["moviepilot_start_workflow"]);
        start(&f.engine, &chat, "Run it");
        wait_stream_request(&server).await;
        assert_eq!(
            f.engine.agent_session(&chat.id).unwrap().state,
            AgentState::Running
        );
        assert!(f.engine.service_tool_history().unwrap().is_empty());
        assert!(f.engine.workflow_runs().unwrap().is_empty());
        server.advance();
        let pending = wait_state(&f.engine, &chat.id, AgentState::AwaitingApproval).await;
        assert_eq!(
            pending.messages[1].tools[0].arguments,
            json!({"workflow_id":"native-flow"})
        );
        assert!(f.engine.workflow_runs().unwrap().is_empty());
        f.engine
            .review_agent_tool(&chat.id, &pending.revision, "stream-action", true)
            .unwrap();
        let done = wait_state(&f.engine, &chat.id, AgentState::Completed).await;
        assert_eq!(done.messages[1].tools[0].state, AgentToolState::Completed);
        assert_eq!(f.engine.workflow_runs().unwrap().len(), 1);
        let requests = server.requests.lock().unwrap();
        assert_eq!(requests.len(), 2);
        let result = results(&requests[1], protocol)[0];
        if protocol == ModelProtocol::Anthropic {
            assert_eq!(result["tool_use_id"], "stream-action");
        } else {
            assert_eq!(result["id"], "stream-action");
            assert_eq!(
                requests[1]["contents"][1]["parts"][0]["thoughtSignature"],
                "signed-call"
            );
        }
    }
}

#[tokio::test]
async fn pending_native_actions_survive_restart_and_stopping_closes_the_wire_before_the_next_prompt(
) {
    for protocol in NATIVE {
        let f = Fixture::new(protocol).await;
        f.script(vec![
            reply(
                protocol,
                "Review",
                Some((
                    "pending",
                    "moviepilot_start_workflow",
                    json!({"workflow_id":"native-flow"}),
                )),
            ),
            reply(protocol, "Cancelled action is not repeated", None),
        ])
        .await;
        let chat = f.session(&["moviepilot_start_workflow"]);
        start(&f.engine, &chat, "Run");
        wait_state(&f.engine, &chat.id, AgentState::AwaitingApproval).await;
        let reopened = Engine::with_vault(f.root.path(), f.vault.clone()).unwrap();
        let pending = reopened.agent_session(&chat.id).unwrap();
        assert_eq!(pending.state, AgentState::AwaitingApproval);
        let stopped = reopened
            .stop_agent_session(&chat.id, &pending.revision)
            .unwrap();
        start(&reopened, &stopped, "New question");
        wait_state(&reopened, &chat.id, AgentState::Completed).await;
        assert!(reopened.service_tool_history().unwrap().is_empty());
        let body: Value = f.server.received_requests().await.unwrap()[1]
            .body_json()
            .unwrap();
        if protocol == ModelProtocol::Anthropic {
            assert_eq!(body["messages"][2]["content"].as_array().unwrap().len(), 2);
            assert_eq!(results(&body, protocol)[0]["is_error"], true);
        } else {
            assert_eq!(body["contents"][2]["parts"].as_array().unwrap().len(), 2);
            assert_eq!(
                results(&body, protocol)[0]["response"]["error"]["code"],
                "agent_cancelled"
            );
        }
    }
}

#[tokio::test]
async fn cancelled_native_streams_recover_partial_history_without_replay_or_context_injection() {
    for protocol in NATIVE {
        let (f, server) = fixture(
            protocol,
            vec![
                paused_text(protocol, "Unfinished private draft"),
                simple(protocol, "Fresh reply"),
            ],
        )
        .await;
        let chat = f.session(&[]);
        start(&f.engine, &chat, "First");
        let live = wait_partial(&f, &chat.id).await;
        let checkpoint: Value = f
            .engine
            .db
            .get("agent_sessions", &chat.id)
            .unwrap()
            .unwrap();
        f.engine
            .stop_agent_session(&chat.id, &live.revision)
            .unwrap();
        tokio::time::sleep(Duration::from_millis(30)).await;
        f.engine
            .db
            .put("agent_sessions", &chat.id, &checkpoint)
            .unwrap();
        let reopened = Engine::with_vault(f.root.path(), f.vault.clone()).unwrap();
        let recovered = reopened.agent_session(&chat.id).unwrap();
        assert_eq!(recovered.state, AgentState::Interrupted);
        assert!(recovered.messages[1].incomplete);
        assert_eq!(server.requests.lock().unwrap().len(), 1);
        start(&reopened, &recovered, "New question");
        let done = wait_state(&reopened, &chat.id, AgentState::Completed).await;
        assert!(done.messages[1].incomplete);
        assert_eq!(done.messages[3].text, "Fresh reply");
        assert!(!server.requests.lock().unwrap()[1]
            .to_string()
            .contains("Unfinished private draft"));
        assert!(reopened.service_tool_history().unwrap().is_empty());
    }
}

#[tokio::test]
async fn invalid_native_json_replies_never_execute_actions_or_retry_generation() {
    for protocol in NATIVE {
        let valid = reply(
            protocol,
            "",
            Some((
                "unsafe",
                "moviepilot_start_workflow",
                json!({"workflow_id":"missing"}),
            )),
        );
        let mut incomplete = valid.clone();
        let mut invalid = valid.clone();
        let mut duplicate = valid.clone();
        if protocol == ModelProtocol::Anthropic {
            incomplete["stop_reason"] = json!("max_tokens");
            invalid["content"][1]["input"] = json!([]);
            let repeated = duplicate["content"][1].clone();
            duplicate["content"].as_array_mut().unwrap().push(repeated);
        } else {
            incomplete["candidates"][0]["finishReason"] = json!("MAX_TOKENS");
            invalid["candidates"][0]["content"]["parts"][1]["functionCall"]["args"] = json!([]);
            let repeated = duplicate["candidates"][0]["content"]["parts"][1].clone();
            duplicate["candidates"][0]["content"]["parts"]
                .as_array_mut()
                .unwrap()
                .push(repeated);
        }
        for body in [
            incomplete,
            invalid,
            duplicate,
            reply(protocol, &"x".repeat(65537), None),
        ] {
            let f = Fixture::new(protocol).await;
            f.script(vec![body]).await;
            let chat = f.session(&["moviepilot_start_workflow"]);
            start(&f.engine, &chat, "Run");
            let failed = wait_failure(&f.engine, &chat.id).await;
            assert!(failed
                .messages
                .iter()
                .all(|message| message.tools.is_empty()));
            assert!(f.engine.service_tool_history().unwrap().is_empty());
            assert_eq!(f.server.received_requests().await.unwrap().len(), 1);
        }
    }
}

#[tokio::test]
async fn truncated_native_streams_and_provider_errors_never_publish_tool_requests_or_private_errors(
) {
    for protocol in NATIVE {
        let first = if protocol == ModelProtocol::Anthropic {
            vec![
                start_message(),
                event(
                    json!({"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"unsafe","name":"moviepilot_start_workflow","input":{"workflow_id":"missing"}}}),
                ),
                block_stop(0),
                event(json!({"type":"message_delta","delta":{"stop_reason":"tool_use"}})),
            ]
        } else {
            vec![google_chunk(
                vec![
                    json!({"functionCall":{"id":"unsafe","name":"moviepilot_start_workflow","args":{"workflow_id":"missing"}}}),
                ],
                false,
            )]
        };
        for script in [
            first,
            vec![event(
                json!({"type":"error","error":{"message":"private-provider-error"}}),
            )],
            vec![data("data: malformed\n\n")],
        ] {
            let (f, server) = fixture(protocol, vec![script]).await;
            let chat = f.session(&["moviepilot_start_workflow"]);
            start(&f.engine, &chat, "Run");
            let failed = wait_failure(&f.engine, &chat.id).await;
            assert!(failed
                .messages
                .iter()
                .all(|message| message.tools.is_empty()));
            assert!(!serde_json::to_string(&failed)
                .unwrap()
                .contains("private-provider-error"));
            assert!(f.engine.service_tool_history().unwrap().is_empty());
            assert_eq!(server.requests.lock().unwrap().len(), 1);
        }
    }
}

#[tokio::test]
async fn native_catalogs_reject_repeated_cursors_instead_of_hiding_truncated_lists() {
    for protocol in NATIVE {
        let f = Fixture::new(protocol).await;
        let body = if protocol == ModelProtocol::Anthropic {
            json!({"data":[],"has_more":true,"last_id":"repeated"})
        } else {
            json!({"models":[],"nextPageToken":"repeated"})
        };
        Mock::given(method("GET"))
            .and(path("/models"))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .expect(2)
            .mount(&f.server)
            .await;
        assert_eq!(
            f.engine
                .model_catalog(&f.provider.config.id)
                .await
                .unwrap_err()
                .code,
            "model_response"
        );
    }
}

#[tokio::test]
async fn gemini_model_paths_are_validated_before_any_network_request_and_prefixes_are_supported() {
    let f = Fixture::new(ModelProtocol::Gemini).await;
    for name in [
        "../secret",
        "models/../secret",
        "models/",
        "model?key=x",
        "model:generateContent",
        "model/other",
        "中文",
    ] {
        let mut config = f.provider.config.clone();
        config.model = name.into();
        assert_eq!(
            f.engine.save_model_provider(config, None).unwrap_err().code,
            "agent_validation"
        );
    }
    assert!(f.server.received_requests().await.unwrap().is_empty());
    let mut config = f.provider.config.clone();
    config.model = "models/user-selected-model".into();
    f.engine.save_model_provider(config, None).unwrap();
    f.script(vec![reply(ModelProtocol::Gemini, "OK", None)])
        .await;
    assert_eq!(
        f.engine
            .test_model_provider(&f.provider.config.id)
            .await
            .unwrap()
            .reply,
        "OK"
    );
    let requests = f.server.received_requests().await.unwrap();
    assert_eq!(
        requests[0].url.path(),
        generation_path(ModelProtocol::Gemini)
    );
    assert_eq!(requests[0].url.query(), Some("alt=sse"));
}

#[tokio::test]
async fn google_long_text_streams_preserve_part_boundaries_past_sixty_four_chunks() {
    let mut script = Vec::new();
    for _ in 0..100 {
        script.push(google_chunk(vec![json!({"text":"chunk "})], false));
    }
    script.push(google_chunk(
        vec![json!({"text":"","thoughtSignature":"final-signature"})],
        true,
    ));
    let (f, _server) = fixture(ModelProtocol::Gemini, vec![script]).await;
    let chat = f.session(&[]);
    start(&f.engine, &chat, "Question");
    let done = wait_state(&f.engine, &chat.id, AgentState::Completed).await;
    assert_eq!(done.messages[1].text, "chunk ".repeat(100));
    let document: Value = f
        .engine
        .db
        .get("agent_sessions", &chat.id)
        .unwrap()
        .unwrap();
    assert_eq!(document["wire"][1]["parts"].as_array().unwrap().len(), 101);
    assert_eq!(
        document["wire"][1]["parts"][100]["thoughtSignature"],
        "final-signature"
    );
}

#[tokio::test]
async fn native_non_streaming_tests_use_json_generation_endpoints_and_bound_tools_to_the_registry()
{
    for protocol in NATIVE {
        let f = Fixture::new(protocol).await;
        let mut config = f.provider.config.clone();
        config.stream = false;
        f.engine.save_model_provider(config, None).unwrap();
        let expected = if protocol == ModelProtocol::Anthropic {
            "/messages"
        } else {
            "/models/user-selected-model:generateContent"
        };
        Mock::given(method("POST"))
            .and(path(expected))
            .respond_with(ResponseTemplate::new(200).set_body_json(reply(protocol, "OK", None)))
            .expect(1)
            .mount(&f.server)
            .await;
        assert_eq!(
            f.engine
                .test_model_provider(&f.provider.config.id)
                .await
                .unwrap()
                .reply,
            "OK"
        );
        let request = &f.server.received_requests().await.unwrap()[0];
        assert!(request.url.query().is_none());
        let body: Value = request.body_json().unwrap();
        assert!(body.get("tools").is_none());
        if protocol == ModelProtocol::Anthropic {
            assert_eq!(body["stream"], false);
        } else {
            assert!(body.get("stream").is_none());
        }
        assert!(f.engine.service_tool_history().unwrap().is_empty());
    }
}

#[tokio::test]
async fn native_catalogs_reject_malformed_cursors_and_stop_at_the_page_limit() {
    for protocol in NATIVE {
        let f = Fixture::new(protocol).await;
        let body = if protocol == ModelProtocol::Anthropic {
            json!({"data":[],"has_more":"true","last_id":"bad"})
        } else {
            json!({"models":[],"nextPageToken":17})
        };
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .expect(1)
            .mount(&f.server)
            .await;
        assert_eq!(
            f.engine
                .model_catalog(&f.provider.config.id)
                .await
                .unwrap_err()
                .code,
            "model_response"
        );
        let f = Fixture::new(protocol).await;
        let count = AtomicUsize::new(0);
        Mock::given(method("GET"))
            .respond_with(move |_: &wiremock::Request| {
                let next = format!("cursor-{}", count.fetch_add(1, Ordering::SeqCst));
                ResponseTemplate::new(200).set_body_json(if protocol == ModelProtocol::Anthropic {
                    json!({"data":[],"has_more":true,"last_id":next})
                } else {
                    json!({"models":[],"nextPageToken":next})
                })
            })
            .expect(20)
            .mount(&f.server)
            .await;
        assert_eq!(
            f.engine
                .model_catalog(&f.provider.config.id)
                .await
                .unwrap_err()
                .code,
            "model_response"
        );
    }
}

#[tokio::test]
async fn native_authentication_errors_omit_provider_bodies_and_redirects_cannot_forward_keys() {
    for protocol in NATIVE {
        for status in [401, 307] {
            let f = Fixture::new(protocol).await;
            Mock::given(method("POST"))
                .and(path(generation_path(protocol)))
                .respond_with(
                    ResponseTemplate::new(status)
                        .insert_header("location", format!("{}/do-not-forward", f.server.uri()))
                        .set_body_string("private-provider-response"),
                )
                .expect(1)
                .mount(&f.server)
                .await;
            let error = f
                .engine
                .test_model_provider(&f.provider.config.id)
                .await
                .unwrap_err();
            assert_eq!(
                error.code,
                if status == 401 {
                    "authentication"
                } else {
                    "service_response"
                }
            );
            assert!(!serde_json::to_string(&error)
                .unwrap()
                .contains("private-provider-response"));
            assert_eq!(f.server.received_requests().await.unwrap().len(), 1);
        }
    }
}

#[tokio::test]
async fn google_optional_empty_fields_allow_zero_argument_tools_and_empty_catalogs() {
    let protocol = ModelProtocol::Gemini;
    let f = Fixture::new(protocol).await;
    f.script(vec![json!({"candidates":[{"finishReason":"STOP","content":{"parts":[{"functionCall":{"name":"moviepilot_dashboard"}}]}}]}),reply(protocol,"OK",None)]).await;
    Mock::given(method("GET"))
        .and(path("/models"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .expect(1)
        .mount(&f.server)
        .await;
    assert!(f
        .engine
        .model_catalog(&f.provider.config.id)
        .await
        .unwrap()
        .is_empty());
    let chat = f.session(&["moviepilot_dashboard"]);
    start(&f.engine, &chat, "Read the dashboard");
    let completed = wait_state(&f.engine, &chat.id, AgentState::Completed).await;
    assert_eq!(
        completed.messages[1].tools[0].state,
        AgentToolState::Completed
    );
    let body: Value = f
        .server
        .received_requests()
        .await
        .unwrap()
        .last()
        .unwrap()
        .body_json()
        .unwrap();
    assert_eq!(body["contents"][1]["role"], "model");
    assert!(results(&body, protocol)[0].get("id").is_none());
    let (f,_server)=fixture(protocol,vec![vec![event(json!({"candidates":[{"content":{"parts":[{"text":"Hello"}]},"finishReason":null}]})),google_chunk(vec![],true)]]).await;
    let chat = f.session(&[]);
    start(&f.engine, &chat, "Read");
    let completed = wait_state(&f.engine, &chat.id, AgentState::Completed).await;
    assert_eq!(completed.messages[1].text, "Hello");
}
