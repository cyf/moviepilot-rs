use super::*;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    sync::Semaphore,
    task::{JoinHandle, JoinSet},
};

pub(super) enum Part {
    Data(Vec<u8>),
    Pause,
}
pub(super) fn data(value: impl Into<Vec<u8>>) -> Part {
    Part::Data(value.into())
}
pub(super) fn event(value: Value) -> Part {
    data(format!("data: {value}\r\n\r\n"))
}
fn delta(protocol: ModelProtocol, text: &str) -> Part {
    match protocol {
        ModelProtocol::OpenaiChat => event(
            json!({"choices":[{"index":0,"delta":{"role":"assistant","content":text},"finish_reason":null}]}),
        ),
        ModelProtocol::OpenaiResponses => event(
            json!({"type":"response.output_text.delta","output_index":0,"content_index":0,"delta":text}),
        ),
        _ => unreachable!("OpenAI streaming fixture"),
    }
}
fn finish(protocol: ModelProtocol, text: &str, tool: Option<(&str, &str, Value)>) -> Vec<Part> {
    match protocol {
        ModelProtocol::OpenaiChat => {
            let calls:Vec<_> = tool.into_iter().map(|(id,name,args)|json!({"index":0,"id":id,"type":"function","function":{"name":name,"arguments":args.to_string()}})).collect();
            vec![
                event(
                    json!({"choices":[{"index":0,"delta":{"tool_calls":calls},"finish_reason":if calls.is_empty(){"stop"}else{"tool_calls"}}]}),
                ),
                data("data: [DONE]\r\n\r\n"),
            ]
        }
        ModelProtocol::OpenaiResponses => vec![event(
            json!({"type":"response.completed","response":reply(protocol,text,tool)}),
        )],
        _ => unreachable!("OpenAI streaming fixture"),
    }
}
pub(super) struct StreamServer {
    url: String,
    next: Arc<Semaphore>,
    pub(super) requests: Arc<Mutex<Vec<Value>>>,
    task: JoinHandle<()>,
}
impl Drop for StreamServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}
impl StreamServer {
    async fn new(scripts: Vec<Vec<Part>>, protocol: ModelProtocol) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let next = Arc::new(Semaphore::new(0));
        let requests = Arc::new(Mutex::new(vec![]));
        let (gate, records) = (next.clone(), requests.clone());
        let task = tokio::spawn(async move {
            let mut connections = JoinSet::new();
            for script in scripts {
                let (mut socket, _) = listener.accept().await.unwrap();
                let (gate, records) = (gate.clone(), records.clone());
                connections.spawn(async move {
                    let mut request=Vec::new();
                    let length=loop {
                        let mut buffer=[0;4096];let n=socket.read(&mut buffer).await.unwrap();
                        if n==0{return}request.extend_from_slice(&buffer[..n]);
                        assert!(request.len()<2*1024*1024);
                        if let Some(offset)=request.windows(4).position(|bytes|bytes==b"\r\n\r\n") {
                            let headers=std::str::from_utf8(&request[..offset]).unwrap();
                            let normalized=headers.to_ascii_lowercase();
                            let expected=match protocol {ModelProtocol::Anthropic=>"x-api-key: isolated-model-key",ModelProtocol::Gemini=>"x-goog-api-key: isolated-model-key",_=>"authorization: bearer isolated-model-key"};
                            assert!(normalized.contains(expected));
                            if matches!(protocol,ModelProtocol::Anthropic|ModelProtocol::Gemini){assert!(!normalized.contains("authorization:"));}
                            if protocol==ModelProtocol::Anthropic {assert!(normalized.contains("anthropic-version: 2023-06-01"));}
                            let length:usize=headers.lines().find_map(|line|line.to_ascii_lowercase().strip_prefix("content-length: ").map(|value|value.parse().unwrap())).unwrap();
                            break (offset+4,length)
                        }
                    };
                    while request.len()<length.0+length.1 {
                        let mut buffer=[0;4096];let n=socket.read(&mut buffer).await.unwrap();
                        if n==0{return}request.extend_from_slice(&buffer[..n]);
                    }
                    records.lock().unwrap().push(serde_json::from_slice(&request[length.0..length.0+length.1]).unwrap());
                    if socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n").await.is_err(){return}
                    for part in script {
                        match part {
                            Part::Pause=>{gate.acquire().await.unwrap().forget();},
                            Part::Data(bytes)=>{
                                if socket.write_all(format!("{:x}\r\n",bytes.len()).as_bytes()).await.is_err(){return}
                                if socket.write_all(&bytes).await.is_err(){return}
                                if socket.write_all(b"\r\n").await.is_err(){return}
                            },
                        }
                    }
                    let _=socket.write_all(b"0\r\n\r\n").await;
                });
            }
            while let Some(result) = connections.join_next().await {
                result.unwrap();
            }
        });
        Self {
            url,
            next,
            requests,
            task,
        }
    }
    pub(super) fn advance(&self) {
        self.next.add_permits(1);
    }
}
pub(super) async fn fixture(
    protocol: ModelProtocol,
    scripts: Vec<Vec<Part>>,
) -> (Fixture, StreamServer) {
    let mut f = Fixture::new(protocol).await;
    let server = StreamServer::new(scripts, protocol).await;
    let mut config = f.provider.config.clone();
    config.base_url = server.url.clone();
    f.provider = f
        .engine
        .save_model_provider(config, Some("isolated-model-key".into()))
        .unwrap();
    (f, server)
}
async fn partial(f: &Fixture, id: &str) -> AgentSession {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let session = f.engine.agent_session(id).unwrap();
            if session.messages.iter().any(|message| message.incomplete) {
                return session;
            }
            assert_eq!(session.state, AgentState::Running, "{session:?}");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn both_protocols_checkpoint_streamed_unicode_and_replace_the_partial_message_on_completion()
{
    for protocol in [ModelProtocol::OpenaiChat, ModelProtocol::OpenaiResponses] {
        let mut script = vec![
            data("\u{feff}: keepalive\r\n\r\n"),
            delta(protocol, "Hello 中文"),
            Part::Pause,
            delta(protocol, " 👋"),
        ];
        script.extend(finish(protocol, "Hello 中文 👋", None));
        let (f, server) = fixture(protocol, vec![script]).await;
        let chat = f.session(&[]);
        start(&f.engine, &chat, "Hello");
        let live = partial(&f, &chat.id).await;
        assert_eq!(live.state, AgentState::Running);
        assert_eq!(live.messages.len(), 2);
        assert_eq!(live.messages[1].text, "Hello 中文");
        assert!(live.messages[1].tools.is_empty());
        let stored: Value = f
            .engine
            .db
            .get("agent_sessions", &chat.id)
            .unwrap()
            .unwrap();
        assert_eq!(stored["wire"].as_array().unwrap().len(), 1);
        assert_eq!(stored["session"]["messages"][1]["incomplete"], true);
        server.advance();
        let completed = wait_state(&f.engine, &chat.id, AgentState::Completed).await;
        assert_eq!(completed.messages.len(), 2);
        assert!(!completed.messages[1].incomplete);
        assert_eq!(completed.messages[1].id, live.messages[1].id);
        assert_eq!(completed.messages[1].text, "Hello 中文 👋");
        assert_eq!(server.requests.lock().unwrap()[0]["stream"], true);
        assert!(f.engine.service_tool_history().unwrap().is_empty());
    }
}

#[tokio::test]
async fn split_function_arguments_are_reviewed_only_after_the_terminal_event_and_execute_once() {
    for protocol in [ModelProtocol::OpenaiChat, ModelProtocol::OpenaiResponses] {
        let mut first = vec![delta(protocol, "Review this workflow.")];
        match protocol {
            ModelProtocol::OpenaiChat=>first.push(event(json!({"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"split_call","type":"function","function":{"name":"moviepilot_start_workflow","arguments":"{\"workflow_id\":"}}]},"finish_reason":null}]}))),
            ModelProtocol::OpenaiResponses=>first.push(event(json!({"type":"response.function_call_arguments.delta","item_id":"fc_split_call","output_index":1,"delta":"{\"workflow_id\":"}))),
            _=>unreachable!("OpenAI streaming fixture"),
        }
        first.push(Part::Pause);
        if protocol == ModelProtocol::OpenaiChat {
            first.push(event(json!({"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"function":{"arguments":"\"stream-flow\"}"}}]},"finish_reason":"tool_calls"}]})));
            first.push(data("data: [DONE]\n\n"));
        } else {
            first.extend(finish(
                protocol,
                "Review this workflow.",
                Some((
                    "split_call",
                    "moviepilot_start_workflow",
                    json!({"workflow_id":"stream-flow"}),
                )),
            ));
        }
        let mut second = vec![delta(protocol, "Started.")];
        second.extend(finish(protocol, "Started.", None));
        let (f, server) = fixture(protocol, vec![first, second]).await;
        f.engine
            .save_workflow(Workflow {
                id: "stream-flow".into(),
                name: "Stream flow".into(),
                nodes: vec![WorkflowNode {
                    id: "note".into(),
                    name: "Note".into(),
                    action: WorkflowAction::Notify {
                        message: "Stream-approved action".into(),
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
        let chat = f.session(&["moviepilot_start_workflow"]);
        start(&f.engine, &chat, "Run it");
        let live = partial(&f, &chat.id).await;
        assert!(live.messages[1].tools.is_empty());
        assert!(f.engine.workflow_runs().unwrap().is_empty());
        assert!(f.engine.service_tool_history().unwrap().is_empty());
        server.advance();
        let pending = wait_state(&f.engine, &chat.id, AgentState::AwaitingApproval).await;
        assert_eq!(pending.messages.len(), 2);
        assert!(!pending.messages[1].incomplete);
        assert_eq!(
            pending.messages[1].tools[0].arguments,
            json!({"workflow_id":"stream-flow"})
        );
        assert!(f.engine.workflow_runs().unwrap().is_empty());
        f.engine
            .review_agent_tool(&chat.id, &pending.revision, "split_call", true)
            .unwrap();
        let completed = wait_state(&f.engine, &chat.id, AgentState::Completed).await;
        assert_eq!(completed.messages.len(), 3);
        assert_eq!(
            completed.messages[1].tools[0].state,
            AgentToolState::Completed
        );
        assert_eq!(f.engine.workflow_runs().unwrap().len(), 1);
        let requests = server.requests.lock().unwrap();
        assert_eq!(requests.len(), 2);
        if protocol == ModelProtocol::OpenaiResponses {
            assert_eq!(
                requests[1]["input"][1]["encrypted_content"],
                "opaque-fixture-context"
            );
            assert_eq!(requests[1]["input"][4]["type"], "function_call_output");
        } else {
            assert_eq!(requests[1]["messages"][3]["tool_call_id"], "split_call");
        }
    }
}

#[tokio::test]
async fn cancelled_streams_keep_partial_history_without_reusing_it_in_model_context() {
    for protocol in [ModelProtocol::OpenaiChat, ModelProtocol::OpenaiResponses] {
        let first = vec![delta(protocol, "Unfinished draft"), Part::Pause];
        let mut second = vec![delta(protocol, "Fresh reply")];
        second.extend(finish(protocol, "Fresh reply", None));
        let (f, server) = fixture(protocol, vec![first, second]).await;
        let chat = f.session(&[]);
        start(&f.engine, &chat, "First question");
        let live = partial(&f, &chat.id).await;
        let stopped = f
            .engine
            .stop_agent_session(&chat.id, &live.revision)
            .unwrap();
        assert_eq!(stopped.state, AgentState::Cancelled);
        assert!(stopped.messages[1].incomplete);
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                match f
                    .engine
                    .send_agent_message(&chat.id, &stopped.revision, "New question")
                {
                    Ok(_) => break,
                    Err(error) if error.code == "agent_busy" => {
                        tokio::time::sleep(Duration::from_millis(5)).await
                    }
                    Err(error) => panic!("{error:?}"),
                }
            }
        })
        .await
        .unwrap();
        let completed = wait_state(&f.engine, &chat.id, AgentState::Completed).await;
        assert_eq!(completed.messages.len(), 4);
        assert!(completed.messages[1].incomplete);
        assert!(!completed.messages[3].incomplete);
        let requests = server.requests.lock().unwrap();
        assert_eq!(requests.len(), 2);
        assert!(!requests[1].to_string().contains("Unfinished draft"));
        assert!(requests[1].to_string().contains("New question"));
    }
}

#[tokio::test]
async fn interrupted_stream_checkpoints_survive_restart_without_network_replay() {
    let (f, server) = fixture(
        ModelProtocol::OpenaiResponses,
        vec![vec![
            delta(ModelProtocol::OpenaiResponses, "Saved draft"),
            Part::Pause,
        ]],
    )
    .await;
    let chat = f.session(&[]);
    start(&f.engine, &chat, "Question");
    let live = partial(&f, &chat.id).await;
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
    let recovered = Engine::with_vault(f.root.path(), f.vault.clone()).unwrap();
    let interrupted = recovered.agent_session(&chat.id).unwrap();
    assert_eq!(interrupted.state, AgentState::Interrupted);
    assert!(interrupted.messages[1].incomplete);
    assert_eq!(interrupted.messages[1].text, "Saved draft");
    let stored: Value = recovered
        .db
        .get("agent_sessions", &chat.id)
        .unwrap()
        .unwrap();
    assert_eq!(stored["streaming_message"], Value::Null);
    assert_eq!(stored["wire"].as_array().unwrap().len(), 1);
    assert_eq!(server.requests.lock().unwrap().len(), 1);
    assert!(recovered.service_tool_history().unwrap().is_empty());
}

#[tokio::test]
async fn incomplete_and_malformed_streams_never_publish_or_execute_tool_calls_or_retry_generation()
{
    for protocol in [ModelProtocol::OpenaiChat, ModelProtocol::OpenaiResponses] {
        let mut unclosed = vec![delta(protocol, "Unfinished action")];
        if protocol == ModelProtocol::OpenaiChat {
            let mut end = finish(
                protocol,
                "",
                Some((
                    "unsafe",
                    "moviepilot_start_workflow",
                    json!({"workflow_id":"missing"}),
                )),
            );
            end.pop();
            unclosed.extend(end);
        } else {
            unclosed.push(event(json!({"type":"response.output_item.done","item":reply(protocol,"",Some(("unsafe","moviepilot_start_workflow",json!({"workflow_id":"missing"}))))["output"][1]})));
        }
        let scripts = vec![
            unclosed,
            vec![
                delta(protocol, "Partial reply"),
                event(json!({"type":"error","error":{"message":"private provider body"}})),
            ],
            vec![data("data: {malformed}\n\n")],
        ];
        for script in scripts {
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
                .contains("private provider body"));
            assert!(f.engine.workflow_runs().unwrap().is_empty());
            assert!(f.engine.service_tool_history().unwrap().is_empty());
            assert_eq!(server.requests.lock().unwrap().len(), 1);
        }
    }
}

#[tokio::test]
async fn stream_text_arguments_and_transport_bytes_are_bounded_before_execution() {
    let protocol = ModelProtocol::OpenaiChat;
    let scripts = vec![
        vec![delta(protocol, &"x".repeat(65537))],
        vec![event(
            json!({"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"large","type":"function","function":{"name":"moviepilot_start_workflow","arguments":"x".repeat(32769)}}]},"finish_reason":null}]}),
        )],
        vec![data(format!(":{}\n\n", "x".repeat(2 * 1024 * 1024)))],
        vec![event(
            json!({"choices":[{"index":1,"delta":{"content":"Unexpected choice"},"finish_reason":null}]}),
        )],
    ];
    for script in scripts {
        let (f, server) = fixture(protocol, vec![script]).await;
        let chat = f.session(&["moviepilot_start_workflow"]);
        start(&f.engine, &chat, "Run");
        let failed = wait_failure(&f.engine, &chat.id).await;
        assert_eq!(failed.error_code.as_deref(), Some("model_response"));
        assert!(f.engine.service_tool_history().unwrap().is_empty());
        assert_eq!(server.requests.lock().unwrap().len(), 1);
    }
}

#[tokio::test]
async fn legacy_documents_default_to_streaming_and_json_only_models_can_opt_out() {
    let f = Fixture::new(ModelProtocol::OpenaiChat).await;
    let mut stored: Value = f
        .engine
        .db
        .get("model_providers", &f.provider.config.id)
        .unwrap()
        .unwrap();
    stored["config"].as_object_mut().unwrap().remove("stream");
    f.engine
        .db
        .put("model_providers", &f.provider.config.id, &stored)
        .unwrap();
    assert!(f.engine.model_providers().unwrap()[0].config.stream);
    let mut config = f.provider.config.clone();
    config.stream = false;
    f.engine.save_model_provider(config, None).unwrap();
    f.script(vec![reply(
        ModelProtocol::OpenaiChat,
        "Complete JSON",
        None,
    )])
    .await;
    let chat = f.session(&[]);
    start(&f.engine, &chat, "Question");
    let completed = wait_state(&f.engine, &chat.id, AgentState::Completed).await;
    assert!(!completed.messages[1].incomplete);
    assert_eq!(
        f.server.received_requests().await.unwrap()[0]
            .body_json::<Value>()
            .unwrap()["stream"],
        false
    );
    let mut document: Value = f
        .engine
        .db
        .get("agent_sessions", &chat.id)
        .unwrap()
        .unwrap();
    document
        .as_object_mut()
        .unwrap()
        .remove("streaming_message");
    for message in document["session"]["messages"].as_array_mut().unwrap() {
        message.as_object_mut().unwrap().remove("incomplete");
    }
    f.engine
        .db
        .put("agent_sessions", &chat.id, &document)
        .unwrap();
    assert!(f
        .engine
        .agent_session(&chat.id)
        .unwrap()
        .messages
        .iter()
        .all(|message| !message.incomplete));
}

#[tokio::test]
async fn sse_line_endings_multiline_data_and_fragmented_utf8_are_decoded_without_losing_text() {
    let protocol = ModelProtocol::OpenaiChat;
    let content = "回复 👋";
    let raw=format!("data: {{\"choices\":[{{\"index\":0,\ndata: \"delta\":{{\"content\":\"{content}\"}},\"finish_reason\":null}}]}}\n\n");
    let mut script: Vec<_> = raw
        .as_bytes()
        .chunks(1)
        .map(|byte| data(byte.to_vec()))
        .collect();
    script.push(event(
        json!({"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}),
    ));
    script.push(data(
        "data: {\"choices\":[],\"usage\":{\"total_tokens\":3}}\r\rdata: [DONE]\r\r",
    ));
    let (f, _server) = fixture(protocol, vec![script]).await;
    let chat = f.session(&[]);
    start(&f.engine, &chat, "Question");
    let completed = wait_state(&f.engine, &chat.id, AgentState::Completed).await;
    assert_eq!(completed.messages[1].text, content);
}
