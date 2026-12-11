use moviepilot_core::{models::*, vault::Vault, workflows, Engine, Result};
use std::{sync::Arc, time::Duration};
use tempfile::tempdir;
use wiremock::{
    matchers::{method, path},
    Mock, MockServer, ResponseTemplate,
};

struct TestVault;
impl Vault for TestVault {
    fn get(&self, _: &str) -> Result<String> {
        Ok("private-workflow-token".into())
    }
    fn set(&self, _: &str, _: &str) -> Result<()> {
        Ok(())
    }
}
fn node(id: &str, action: WorkflowAction) -> WorkflowNode {
    WorkflowNode {
        id: id.into(),
        name: id.into(),
        action,
        join: WorkflowJoin::All,
        fail_policy: None,
        timing: None,
        max_attempts: 1,
        retry_delay_seconds: 0,
        concurrency_key: None,
        when: String::new(),
        inputs: Default::default(),
    }
}
fn note(id: &str) -> WorkflowNode {
    node(id, WorkflowAction::Notify { message: id.into() })
}

#[tokio::test]
async fn workflow_summary_queues_only_selected_channels() {
    let profile = tempdir().unwrap();
    let engine = Engine::with_vault(profile.path(), Arc::new(TestVault)).unwrap();
    for channel_id in ["selected", "unselected"] {
        let channel = NotificationChannel {
            config: NotificationChannelConfig {
                id: channel_id.into(),
                name: channel_id.into(),
                kind: NotificationChannelKind::Desktop,
                endpoint: String::new(),
                target: String::new(),
                enabled: true,
                levels: vec!["info".into()],
                timeout_seconds: 5,
                feishu_recipient_type: FeishuRecipientType::default(),
            },
            revision: "fixture".into(),
            credential_saved: false,
        };
        engine
            .db
            .put("notification_channels", channel_id, &channel)
            .unwrap();
    }
    let summary = node(
        "summary",
        WorkflowAction::NotifyWorkflowResult {
            channel_ids: vec!["selected".into()],
        },
    );
    let workflow = engine
        .save_workflow(definition(
            vec![
                node(
                    "annotation",
                    WorkflowAction::Note {
                        text: "Review complete".into(),
                    },
                ),
                summary,
            ],
            vec![edge("annotation", "summary", WorkflowCondition::Always)],
        ))
        .unwrap();
    let started = engine.start_workflow(&workflow.id).unwrap();
    let run = stopped(&engine, &started.id).await;
    assert_eq!(run.state, WorkflowRunState::Completed, "{run:?}");
    assert_eq!(
        run.nodes[0].output.as_ref().unwrap().value["note"],
        "Review complete"
    );
    let deliveries = engine.notification_deliveries(0).unwrap().items;
    assert_eq!(deliveries.len(), 1);
    assert_eq!(deliveries[0].channel_id, "selected");
    assert_eq!(deliveries[0].state, NotificationDeliveryState::Pending);
    assert_eq!(
        run.nodes[1].output.as_ref().unwrap().value["notification_id"],
        deliveries[0].notification_id
    );
    let notice: Notification = engine
        .db
        .get("notifications", &deliveries[0].notification_id)
        .unwrap()
        .unwrap();
    assert!(notice.message.contains("1 succeeded"));
}
fn edge(source: &str, target: &str, condition: WorkflowCondition) -> WorkflowEdge {
    WorkflowEdge {
        source: source.into(),
        target: target.into(),
        condition,
    }
}
fn definition(nodes: Vec<WorkflowNode>, edges: Vec<WorkflowEdge>) -> Workflow {
    Workflow {
        id: "flow".into(),
        name: "A workflow".into(),
        nodes,
        edges,
        enabled: true,
        ..Default::default()
    }
}
async fn stopped(engine: &Arc<Engine>, id: &str) -> WorkflowRun {
    tokio::time::timeout(Duration::from_secs(12), async {
        loop {
            let run = engine
                .db
                .get::<WorkflowRun>("workflow_runs", id)
                .unwrap()
                .unwrap();
            if !matches!(
                run.state,
                WorkflowRunState::Queued | WorkflowRunState::Running
            ) {
                return run;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("run did not stop")
}
async fn running_node(engine: &Arc<Engine>, id: &str) -> WorkflowRun {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(run) = engine.workflow_runs().unwrap().into_iter().find(|run| {
                run.nodes
                    .iter()
                    .any(|node| node.node_id == id && node.state == WorkflowNodeState::Running)
            }) {
                return run;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("action did not start")
}
fn notices(engine: &Engine, message: &str) -> usize {
    engine
        .db
        .list::<Notification>("notifications")
        .unwrap()
        .iter()
        .filter(|n| n.message == message)
        .count()
}

#[test]
fn expressions_validate_bounded_json_conditions_without_calls_or_arithmetic() {
    let mut action = note("first");
    for expression in [
        "event is none",
        "(event is none) and run.name == 'A workflow'",
        "outputs['scan'].present > 0 and nodes['scan'].output_available",
        "outputs['old'] is not defined",
    ] {
        action.when = expression.into();
        workflows::validate_graph(&definition(vec![action.clone()], vec![])).unwrap();
    }
    for expression in [
        "range(100000000)",
        "outputs.x.upper()",
        "outputs.x | list",
        "'x' * 100000000",
        "'x' ~ 'y'",
        "1 + 2",
        "settings.token",
        "run.name(",
    ]
    .into_iter()
    .map(String::from)
    .chain([
        "x".repeat(4097),
        format!("{}true{}", "(".repeat(33), ")".repeat(33)),
    ]) {
        action.when = expression;
        assert_eq!(
            workflows::validate_graph(&definition(vec![action.clone()], vec![]))
                .unwrap_err()
                .code,
            "workflow_expression"
        );
    }
    action.when.clear();
    action.inputs.insert("plugin_id".into(), "run.name".into());
    assert_eq!(
        workflows::validate_graph(&definition(vec![action], vec![]))
            .unwrap_err()
            .code,
        "workflow_input"
    );
}

#[tokio::test]
async fn scan_outputs_route_by_dependencies_and_conditions_skip_unmatched_effects() {
    let root = tempdir().unwrap();
    let library = root.path().join("library");
    std::fs::create_dir(&library).unwrap();
    std::fs::write(library.join("Film.2026.mkv"), b"video").unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault)).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.library_path = library.to_string_lossy().into();
    engine.save_settings(settings).unwrap();
    let mut publish = note("publish");
    publish.when = "(outputs.scan.present == 1) and nodes.scan.output_available".into();
    publish.inputs.insert("message".into(), "run.name".into());
    let mut skipped = note("never");
    skipped.when = "outputs.scan.present == 0".into();
    // Store the consumer first: dependencies, rather than array order, determine available data.
    engine
        .save_workflow(definition(
            vec![publish, skipped, node("scan", WorkflowAction::ScanLibrary)],
            vec![
                edge("scan", "publish", WorkflowCondition::Success),
                edge("scan", "never", WorkflowCondition::Success),
            ],
        ))
        .unwrap();
    engine.run_workflow("flow").await.unwrap();
    let run = engine.workflow_runs().unwrap().pop().unwrap();
    assert_eq!(run.nodes[0].state, WorkflowNodeState::Succeeded);
    assert_eq!(run.nodes[1].state, WorkflowNodeState::Skipped);
    assert!(run.nodes[1].output.is_none());
    assert_eq!(run.nodes[2].output.as_ref().unwrap().value["present"], 1);
    assert_eq!(
        run.nodes[0].output.as_ref().unwrap().value["message"],
        "A workflow"
    );
    assert_eq!(notices(&engine, "A workflow"), 1);
    assert_eq!(notices(&engine, "never"), 0);
}

#[tokio::test]
async fn expression_and_input_failures_checkpoint_before_effects_and_support_failure_handlers() {
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault)).unwrap();
    for (index, when, input, code) in [
        (0, "outputs.source.absent", None, "workflow_expression"),
        (1, "'truthy text'", None, "workflow_expression"),
        (2, "true", Some("123"), "workflow_input"),
        (
            3,
            "true",
            Some("outputs.source.absent"),
            "workflow_expression",
        ),
        (
            4,
            "true",
            Some("{'nested': outputs.source.absent}"),
            "workflow_expression",
        ),
    ] {
        let mut target = note("target");
        target.when = when.into();
        if let Some(input) = input {
            target.inputs.insert("message".into(), input.into());
        }
        let mut handler = note("handler");
        handler.when =
            format!("nodes.target.error_code == '{code}' and not nodes.target.output_available");
        let mut flow = definition(
            vec![note("source"), target, handler],
            vec![
                edge("source", "target", WorkflowCondition::Success),
                edge("target", "handler", WorkflowCondition::Failure),
            ],
        );
        flow.id = format!("flow-{index}");
        engine.save_workflow(flow.clone()).unwrap();
        assert_eq!(
            engine.run_workflow(&flow.id).await.unwrap_err().code,
            "workflow_failed"
        );
        let run = engine
            .workflow_runs()
            .unwrap()
            .into_iter()
            .find(|run| run.workflow_id == flow.id)
            .unwrap();
        assert_eq!(run.nodes[1].error_code.as_deref(), Some(code));
        assert_eq!(run.nodes[1].history.len(), 1);
        assert!(run.nodes[1].output.is_none());
        assert_eq!(run.nodes[2].state, WorkflowNodeState::Succeeded);
    }
    assert_eq!(notices(&engine, "target"), 0);
    assert_eq!(notices(&engine, "handler"), 5);
}

#[tokio::test]
async fn unrelated_roots_are_unavailable_and_legacy_outputs_remain_explicitly_unknown() {
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault)).unwrap();
    let mut second = note("second");
    second.when = "outputs.first is not defined and nodes.first is not defined".into();
    engine
        .save_workflow(definition(vec![note("first"), second], vec![]))
        .unwrap();
    engine.run_workflow("flow").await.unwrap();
    assert_eq!(notices(&engine, "second"), 1);
    let run = engine.workflow_runs().unwrap().pop().unwrap();
    let mut legacy = serde_json::to_value(run).unwrap();
    for node in legacy["nodes"].as_array_mut().unwrap() {
        node.as_object_mut().unwrap().remove("output");
    }
    for node in legacy["definition"]["nodes"].as_array_mut().unwrap() {
        node.as_object_mut().unwrap().remove("when");
        node.as_object_mut().unwrap().remove("inputs");
    }
    let legacy: WorkflowRun = serde_json::from_value(legacy).unwrap();
    assert!(legacy.nodes.iter().all(|node| node.output.is_none()));
    assert!(legacy
        .definition
        .nodes
        .iter()
        .all(|node| node.when.is_empty() && node.inputs.is_empty()));
}

#[tokio::test]
async fn event_conditions_and_inputs_use_the_immutable_trigger_snapshot() {
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault)).unwrap();
    let mut publish = note("publish");
    publish.when =
        "event is not none and event.subject_id == 'task' and event.kind == 'download_completed'"
            .into();
    publish
        .inputs
        .insert("message".into(), "event.title".into());
    let mut flow = definition(
        vec![node("wait", WorkflowAction::Wait { seconds: 1 }), publish],
        vec![edge("wait", "publish", WorkflowCondition::Success)],
    );
    flow.trigger = WorkflowTrigger::Event {
        event: WorkflowEventKind::DownloadCompleted,
    };
    engine.save_workflow(flow).unwrap();
    // Manual starts have no event. A false guard skips input evaluation rather than reading null.
    engine.run_workflow("flow").await.unwrap();
    assert_eq!(
        engine.workflow_runs().unwrap()[0].nodes[1].state,
        WorkflowNodeState::Skipped
    );
    engine
        .db
        .write_once(|tx| {
            moviepilot_core::db::insert_event(
                tx,
                "context",
                WorkflowEventKind::DownloadCompleted,
                "task",
                "Snapshot title",
            )?;
            Ok(())
        })
        .unwrap();
    let run = engine
        .schedule_workflows(chrono::Utc::now())
        .await
        .unwrap()
        .pop()
        .unwrap();
    let completed = stopped(&engine, &run.id).await;
    assert_eq!(completed.state, WorkflowRunState::Completed);
    assert_eq!(
        completed.nodes[1].output.as_ref().unwrap().value["message"],
        "Snapshot title"
    );
    assert_eq!(notices(&engine, "Snapshot title"), 1);
}

#[tokio::test]
async fn saved_outputs_survive_restart_and_review_without_replaying_completed_effects() {
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault)).unwrap();
    let mut last = note("last");
    last.when = "nodes.middle.state == 'succeeded' and not nodes.middle.output_available".into();
    last.inputs
        .insert("message".into(), "outputs.first.message".into());
    engine
        .save_workflow(definition(
            vec![
                note("first"),
                node("middle", WorkflowAction::RefreshMediaServer),
                last,
            ],
            vec![
                edge("first", "middle", WorkflowCondition::Success),
                edge("middle", "last", WorkflowCondition::Success),
            ],
        ))
        .unwrap();
    engine.run_workflow("flow").await.unwrap_err();
    let run = engine.workflow_runs().unwrap().pop().unwrap();
    let output = run.nodes[0].output.as_ref().unwrap().value.clone();
    drop(engine);
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault)).unwrap();
    let resumed = engine
        .resume_workflow(
            &run.id,
            vec![WorkflowDecision {
                node_id: "middle".into(),
                resolution: WorkflowResolution::MarkSucceeded,
            }],
        )
        .unwrap();
    let completed = stopped(&engine, &resumed.id).await;
    assert_eq!(completed.state, WorkflowRunState::Completed);
    assert_eq!(completed.nodes[0].output.as_ref().unwrap().value, output);
    assert_eq!(completed.nodes[0].attempts, 1);
    assert_eq!(
        completed.nodes[2].output.as_ref().unwrap().value["message"],
        "first"
    );
    assert!(completed.nodes[1].output.is_none());
    assert_eq!(notices(&engine, "first"), 2);
}

#[tokio::test]
async fn plugin_json_routes_typed_values_and_preserves_null_with_bounded_results_and_inputs() {
    use std::{fs, process::Command};
    let root = tempdir().unwrap();
    let plugin = root.path().join("plugins/context");
    fs::create_dir_all(&plugin).unwrap();
    let source = root.path().join("context.rs");
    fs::write(
        &source,
        r##"
use std::{io::{self,Read,Write},fs::OpenOptions};
fn main(){
    let mut request=String::new();io::stdin().read_to_string(&mut request).unwrap();
    let path=std::env::current_exe().unwrap().parent().unwrap().join("calls");
    OpenOptions::new().create(true).append(true).open(path).unwrap().write_all(b"x").unwrap();
    let result=if request.contains("oversize"){format!("\"{}\"","x".repeat(65536))}
        else if request.contains("deep"){format!("{}0{}","[".repeat(33),"]".repeat(33))}
        else if request.contains("null_result"){String::from("null")}
        else{request};
    println!(r#"{{"jsonrpc":"2.0","id":1,"result":{result}}}"#);
}"##,
    )
    .unwrap();
    let executable = plugin.join(if cfg!(windows) {
        "context.exe"
    } else {
        "context"
    });
    assert!(Command::new("rustc")
        .arg(&source)
        .arg("-o")
        .arg(&executable)
        .status()
        .unwrap()
        .success());
    fs::write(
        plugin.join("manifest.json"),
        serde_json::to_vec(&PluginManifest {
            events: vec![],
            configuration: vec![],
            id: "context".into(),
            name: "Context".into(),
            version: "1.0.0".into(),
            sdk_version: 1,
            capabilities: vec![
                "echo".into(),
                "null_result".into(),
                "oversize".into(),
                "deep".into(),
            ],
            executable: executable.file_name().unwrap().to_string_lossy().into(),
            ..Default::default()
        })
        .unwrap(),
    )
    .unwrap();
    let call = |id: &str, method: &str, params| {
        node(
            id,
            WorkflowAction::InvokePlugin {
                plugin_id: "context".into(),
                method: method.into(),
                params,
            },
        )
    };
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault)).unwrap();
    let mut second = call("second", "echo", serde_json::json!({"unused":true}));
    second.inputs.insert(
        "params".into(),
        "{'value':outputs.first.params.value,'enabled':true,'items':[1,none,'中文']}".into(),
    );
    engine
        .save_workflow(definition(
            vec![
                call("first", "echo", serde_json::json!({"value":42})),
                second,
                call("null", "null_result", serde_json::json!({})),
            ],
            vec![
                edge("first", "second", WorkflowCondition::Success),
                edge("second", "null", WorkflowCondition::Success),
            ],
        ))
        .unwrap();
    engine.run_workflow("flow").await.unwrap();
    let saved = engine.workflow_runs().unwrap().pop().unwrap();
    assert_eq!(
        saved.nodes[1].output.as_ref().unwrap().value["params"],
        serde_json::json!({"value":42,"enabled":true,"items":[1,null,"中文"]})
    );
    assert!(saved.nodes[2].output.as_ref().unwrap().value.is_null());
    drop(engine);
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault)).unwrap();
    assert!(engine.workflow_runs().unwrap()[0].nodes[2]
        .output
        .as_ref()
        .unwrap()
        .value
        .is_null());
    for method in ["oversize", "deep"] {
        let mut flow = definition(vec![call("large", method, serde_json::json!({}))], vec![]);
        flow.id = method.into();
        engine.save_workflow(flow).unwrap();
        engine.run_workflow(method).await.unwrap_err();
        let run = engine
            .workflow_runs()
            .unwrap()
            .into_iter()
            .find(|run| run.workflow_id == method)
            .unwrap();
        assert_eq!(run.nodes[0].error_code.as_deref(), Some("workflow_output"));
        assert_eq!(run.nodes[0].attempts, 1);
        assert!(run.nodes[0].output.is_none());
    }
    let mut merge = call("merge", "echo", serde_json::json!({}));
    merge.inputs.insert(
        "params".into(),
        "{'a':outputs.first.params,'b':outputs.first.params,'c':outputs.first.params}".into(),
    );
    let mut message = note("message");
    message
        .inputs
        .insert("message".into(), "outputs.first.params.text".into());
    let mut flow = definition(
        vec![
            call(
                "first",
                "echo",
                serde_json::json!({"text":"x".repeat(32000)}),
            ),
            merge,
            message,
        ],
        vec![
            edge("first", "merge", WorkflowCondition::Success),
            edge("first", "message", WorkflowCondition::Success),
        ],
    );
    flow.id = "input-limit".into();
    engine.save_workflow(flow).unwrap();
    engine.run_workflow("input-limit").await.unwrap_err();
    let run = engine
        .workflow_runs()
        .unwrap()
        .into_iter()
        .find(|run| run.workflow_id == "input-limit")
        .unwrap();
    assert!(run.nodes[1..]
        .iter()
        .all(|node| node.error_code.as_deref() == Some("workflow_input")));
    assert_eq!(notices(&engine, "message"), 0);
    assert_eq!(fs::metadata(plugin.join("calls")).unwrap().len(), 6);
}

#[test]
fn graph_and_schedule_validation_cover_cycles_limits_and_unsafe_retries() {
    let base = definition(
        vec![note("a"), note("b")],
        vec![edge("a", "b", WorkflowCondition::Success)],
    );
    workflows::validate_graph(&base).unwrap();
    let mut invalids = vec![];
    let mut cyclic = base.clone();
    cyclic
        .edges
        .push(edge("b", "a", WorkflowCondition::Success));
    invalids.push(cyclic);
    let mut dangling = base.clone();
    dangling.edges[0].target = "absent".into();
    invalids.push(dangling);
    let mut duplicate = base.clone();
    duplicate.nodes[1].id = "a".into();
    invalids.push(duplicate);
    let mut repeat = base.clone();
    repeat.edges.push(repeat.edges[0].clone());
    invalids.push(repeat);
    let mut unsafe_retry = base.clone();
    unsafe_retry.nodes[0].max_attempts = 2;
    unsafe_retry.nodes[0].retry_delay_seconds = 1;
    invalids.push(unsafe_retry);
    let mut oversize = base.clone();
    oversize.nodes[0].action = WorkflowAction::InvokePlugin {
        plugin_id: "p".into(),
        method: "echo".into(),
        params: serde_json::json!({"data":"x".repeat(65536)}),
    };
    invalids.push(oversize);
    for invalid in invalids {
        assert_eq!(
            workflows::validate_graph(&invalid).unwrap_err().code,
            "workflow_definition"
        );
    }
    for trigger in [
        WorkflowTrigger::Interval { minutes: 0 },
        WorkflowTrigger::Interval { minutes: 10081 },
        WorkflowTrigger::Cron {
            expression: "60 25 * * *".into(),
        },
        WorkflowTrigger::Cron {
            expression: "0 0 * * * *".into(),
        },
    ] {
        assert_eq!(
            workflows::next_run(&trigger, chrono::Utc::now())
                .unwrap_err()
                .code,
            "workflow_schedule"
        );
    }
    let at = chrono::DateTime::parse_from_rfc3339("2026-10-21T10:10:30Z")
        .unwrap()
        .with_timezone(&chrono::Utc);
    let next = workflows::next_run(
        &WorkflowTrigger::Cron {
            expression: "* * * * *".into(),
        },
        at,
    )
    .unwrap()
    .unwrap();
    assert_eq!(
        chrono::DateTime::parse_from_rfc3339(&next)
            .unwrap()
            .timestamp(),
        at.timestamp() + 30
    );
    use chrono::Datelike;
    for (expression, weekday) in [
        ("0 0 * * 0", chrono::Weekday::Mon),
        ("0 0 * * 5-6", chrono::Weekday::Sat),
        ("0 0 * * Mon", chrono::Weekday::Mon),
    ] {
        let next = workflows::next_run(
            &WorkflowTrigger::Cron {
                expression: expression.into(),
            },
            at,
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            chrono::DateTime::parse_from_rfc3339(&next)
                .unwrap()
                .with_timezone(&chrono::Local)
                .weekday(),
            weekday
        );
    }
}

#[test]
fn legacy_definitions_and_history_migrate_without_losing_jobs() {
    let root = tempdir().unwrap();
    let db = moviepilot_core::db::Database::open(&root.path().join("moviepilot.db")).unwrap();
    db.put("workflows","legacy",&serde_json::json!({"id":"legacy","name":"Earlier workflow","steps":["process_rss","refresh_library"],"enabled":true})).unwrap();
    db.put(
        "workflow_legacy_runs",
        "old-run",
        &serde_json::json!({"workflow_id":"legacy","step":1,"state":"interrupted"}),
    )
    .unwrap();
    drop(db);
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault)).unwrap();
    let old = engine.workflows().unwrap().pop().unwrap();
    assert!(old.steps.is_empty());
    assert_eq!(old.nodes.len(), 2);
    assert_eq!(old.edges[0].source, "step-1");
    assert_eq!(old.revision, 1);
    assert!(engine.workflow_runs().unwrap().is_empty());
    assert!(engine
        .db
        .get::<serde_json::Value>("workflow_legacy_runs", "old-run")
        .unwrap()
        .is_some());
    assert_eq!(engine.workflow_runtime().unwrap().len(), 1);
}

#[tokio::test]
async fn branches_joins_and_failed_run_locks_follow_durable_action_results() {
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault)).unwrap();
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/Library/Refresh"))
        .respond_with(ResponseTemplate::new(401))
        .expect(1)
        .mount(&server)
        .await;
    let mut settings = engine.settings().unwrap();
    settings.media_server_url = server.uri();
    engine.save_settings(settings).unwrap();
    let mut any = note("any");
    any.join = WorkflowJoin::Any;
    engine
        .save_workflow(definition(
            vec![
                node("refresh", WorkflowAction::RefreshMediaServer),
                note("success"),
                note("failure"),
                note("all"),
                any,
            ],
            vec![
                edge("refresh", "success", WorkflowCondition::Success),
                edge("refresh", "failure", WorkflowCondition::Failure),
                edge("success", "all", WorkflowCondition::Success),
                edge("failure", "all", WorkflowCondition::Success),
                edge("success", "any", WorkflowCondition::Success),
                edge("failure", "any", WorkflowCondition::Success),
            ],
        ))
        .unwrap();
    let run = engine.start_workflow("flow").unwrap();
    let run = stopped(&engine, &run.id).await;
    assert_eq!(run.state, WorkflowRunState::Failed);
    assert_eq!(notices(&engine, "success"), 0);
    assert_eq!(notices(&engine, "failure"), 1);
    assert_eq!(notices(&engine, "all"), 0);
    assert_eq!(notices(&engine, "any"), 1);
    assert_eq!(
        engine.start_workflow("flow").unwrap_err().code,
        "workflow_active"
    );
    assert_eq!(
        engine.delete_workflow("flow").unwrap_err().code,
        "workflow_active"
    );
    assert_eq!(
        engine.resume_workflow(&run.id, vec![]).unwrap_err().code,
        "workflow_review"
    );
    engine.abandon_workflow(&run.id).unwrap();
    engine.delete_workflow("flow").unwrap();
    assert_eq!(
        engine.workflow_runs().unwrap()[0].state,
        WorkflowRunState::Abandoned
    );
    assert_eq!(engine.workflow_run_page(None, 1).unwrap().total, 1);
}

#[tokio::test]
async fn explicit_retry_keeps_completed_actions_and_uses_the_saved_graph() {
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault)).unwrap();
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;
    let mut settings = engine.settings().unwrap();
    settings.media_server_url = server.uri();
    engine.save_settings(settings).unwrap();
    let saved = engine
        .save_workflow(definition(
            vec![
                note("before"),
                node("refresh", WorkflowAction::RefreshMediaServer),
                note("after"),
            ],
            vec![
                edge("before", "refresh", WorkflowCondition::Success),
                edge("refresh", "after", WorkflowCondition::Success),
            ],
        ))
        .unwrap();
    let run = engine.start_workflow("flow").unwrap();
    let run = stopped(&engine, &run.id).await;
    assert_eq!(notices(&engine, "before"), 1);
    assert_eq!(notices(&engine, "after"), 0);
    let mut changed = saved.clone();
    changed.name = "Edited title".into();
    changed.nodes[2].action = WorkflowAction::Notify {
        message: "new content".into(),
    };
    engine.save_workflow(changed).unwrap();
    assert_eq!(
        engine.save_workflow(saved).unwrap_err().code,
        "workflow_changed"
    );
    server.reset().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    engine
        .resume_workflow(
            &run.id,
            vec![WorkflowDecision {
                node_id: "refresh".into(),
                resolution: WorkflowResolution::Retry,
            }],
        )
        .unwrap();
    let run = stopped(&engine, &run.id).await;
    assert_eq!(run.state, WorkflowRunState::Completed);
    assert_eq!(run.resumes, 1);
    assert_eq!(run.definition.name, "A workflow");
    assert_eq!(run.nodes[1].attempts, 2);
    assert_eq!(notices(&engine, "before"), 1);
    assert_eq!(notices(&engine, "after"), 1);
    assert_eq!(notices(&engine, "new content"), 0);
}

#[tokio::test]
async fn restart_requires_review_of_running_effects_without_replaying_completed_actions() {
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault)).unwrap();
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(204).set_delay(Duration::from_secs(2)))
        .expect(1)
        .mount(&server)
        .await;
    let mut settings = engine.settings().unwrap();
    settings.media_server_url = server.uri();
    engine.save_settings(settings).unwrap();
    engine
        .save_workflow(definition(
            vec![
                note("first"),
                node("refresh", WorkflowAction::RefreshMediaServer),
                note("last"),
            ],
            vec![
                edge("first", "refresh", WorkflowCondition::Success),
                edge("refresh", "last", WorkflowCondition::Success),
            ],
        ))
        .unwrap();
    let runner = engine.clone();
    let process = tokio::spawn(async move { runner.run_workflow("flow").await });
    let run = running_node(&engine, "refresh").await;
    // Ensure the server received the write, then simulate process loss before its reply.
    tokio::time::timeout(Duration::from_secs(2), async {
        while server.received_requests().await.unwrap().is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    process.abort();
    let _ = process.await;
    drop(engine);
    let restored = Engine::with_vault(root.path(), Arc::new(TestVault)).unwrap();
    let interrupted = restored.workflow_runs().unwrap().pop().unwrap();
    assert_eq!(interrupted.state, WorkflowRunState::Interrupted);
    assert_eq!(interrupted.nodes[0].state, WorkflowNodeState::Succeeded);
    assert_eq!(interrupted.nodes[1].state, WorkflowNodeState::Interrupted);
    assert!(restored
        .schedule_workflows(chrono::Utc::now())
        .await
        .unwrap()
        .is_empty());
    restored
        .resume_workflow(
            &run.id,
            vec![WorkflowDecision {
                node_id: "refresh".into(),
                resolution: WorkflowResolution::MarkSucceeded,
            }],
        )
        .unwrap();
    let complete = stopped(&restored, &run.id).await;
    assert_eq!(complete.state, WorkflowRunState::Completed);
    assert_eq!(notices(&restored, "first"), 1);
    assert_eq!(notices(&restored, "last"), 1);
    assert_eq!(
        restored
            .db
            .get::<Job>("jobs", &run.id)
            .unwrap()
            .unwrap()
            .state,
        "completed"
    );
}

#[tokio::test]
async fn independent_branches_overlap_and_shared_resources_serialize_before_join() {
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault)).unwrap();
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/Library/Refresh"))
        .respond_with(ResponseTemplate::new(204).set_delay(Duration::from_millis(300)))
        .expect(2)
        .mount(&server)
        .await;
    let mut settings = engine.settings().unwrap();
    settings.media_server_url = server.uri();
    engine.save_settings(settings).unwrap();
    engine
        .save_workflow(definition(
            vec![
                node("first", WorkflowAction::RefreshMediaServer),
                node("second", WorkflowAction::RefreshMediaServer),
                node("wait", WorkflowAction::Wait { seconds: 2 }),
                note("joined"),
            ],
            vec![
                edge("second", "joined", WorkflowCondition::Success),
                edge("wait", "joined", WorkflowCondition::Success),
            ],
        ))
        .unwrap();
    let run = engine.start_workflow("flow").unwrap();
    let running = running_node(&engine, "wait").await;
    let state = |id: &str| {
        running
            .nodes
            .iter()
            .find(|node| node.node_id == id)
            .unwrap()
            .state
    };
    assert_eq!(state("first"), WorkflowNodeState::Running);
    assert_eq!(state("second"), WorkflowNodeState::Pending);
    assert_eq!(state("joined"), WorkflowNodeState::Pending);
    let run = stopped(&engine, &run.id).await;
    assert_eq!(run.state, WorkflowRunState::Completed);
    assert_eq!(notices(&engine, "joined"), 1);
    server.verify().await;
}

#[tokio::test]
async fn configured_workers_and_action_keys_limit_ready_actions() {
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault)).unwrap();
    let mut definition = definition(
        ["first", "same-key", "independent", "overflow"]
            .into_iter()
            .map(|id| node(id, WorkflowAction::Wait { seconds: 1 }))
            .collect(),
        vec![],
    );
    definition.max_workers = Some(0);
    assert!(workflows::validate_graph(&definition).is_err());
    definition.max_workers = Some(2);
    definition.nodes[0].concurrency_key = Some("invalid key".into());
    assert!(workflows::validate_graph(&definition).is_err());
    definition.nodes[0].concurrency_key = Some("shared-target".into());
    definition.nodes[1].concurrency_key = Some("shared-target".into());
    engine.save_workflow(definition).unwrap();
    let run = engine.start_workflow("flow").unwrap();
    let running = running_node(&engine, "independent").await;
    assert_eq!(running.definition.max_workers, Some(2));
    assert_eq!(running.nodes[0].state, WorkflowNodeState::Running);
    assert_eq!(running.nodes[1].state, WorkflowNodeState::Pending);
    assert_eq!(running.nodes[3].state, WorkflowNodeState::Pending);
    let run = stopped(&engine, &run.id).await;
    assert_eq!(run.state, WorkflowRunState::Completed);
    assert!(run.nodes.iter().all(|node| node.attempts == 1));
}

#[tokio::test]
async fn duplicate_starts_are_excluded_and_cancelled_waits_can_resume() {
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault)).unwrap();
    engine
        .save_workflow(definition(
            vec![
                node("wait", WorkflowAction::Wait { seconds: 2 }),
                node("other-wait", WorkflowAction::Wait { seconds: 2 }),
                note("later"),
            ],
            vec![
                edge("wait", "later", WorkflowCondition::Success),
                edge("other-wait", "later", WorkflowCondition::Success),
            ],
        ))
        .unwrap();
    let run = engine.start_workflow("flow").unwrap();
    assert_eq!(
        engine.start_workflow("flow").unwrap_err().code,
        "workflow_active"
    );
    running_node(&engine, "other-wait").await;
    engine.cancel_job(&run.id).unwrap();
    let run = stopped(&engine, &run.id).await;
    assert_eq!(run.state, WorkflowRunState::Cancelled);
    for node in &run.nodes {
        assert_eq!(node.state, WorkflowNodeState::Cancelled);
    }
    assert_eq!(notices(&engine, "later"), 0);
    engine.resume_workflow(&run.id, vec![]).unwrap();
    let run = stopped(&engine, &run.id).await;
    assert_eq!(run.state, WorkflowRunState::Completed);
    assert_eq!(notices(&engine, "later"), 1);
}

#[tokio::test]
async fn interval_schedules_collapse_missed_ticks_and_respect_pause_across_restart() {
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault)).unwrap();
    let mut value = definition(vec![note("timer")], vec![]);
    value.trigger = WorkflowTrigger::Interval { minutes: 5 };
    let value = engine.save_workflow(value).unwrap();
    let due = chrono::DateTime::parse_from_rfc3339(
        engine.workflow_runtime().unwrap()[0]
            .next_run_at
            .as_ref()
            .unwrap(),
    )
    .unwrap()
    .with_timezone(&chrono::Utc);
    assert!(engine
        .schedule_workflows(due - chrono::Duration::seconds(1))
        .await
        .unwrap()
        .is_empty());
    let late = due + chrono::Duration::hours(2);
    let runs = engine.schedule_workflows(late).await.unwrap();
    assert_eq!(runs.len(), 1);
    stopped(&engine, &runs[0].id).await;
    assert!(engine.schedule_workflows(late).await.unwrap().is_empty());
    assert_eq!(notices(&engine, "timer"), 1);
    let mut paused = value;
    paused.enabled = false;
    engine.save_workflow(paused).unwrap();
    drop(engine);
    let restored = Engine::with_vault(root.path(), Arc::new(TestVault)).unwrap();
    assert!(restored
        .schedule_workflows(late + chrono::Duration::days(1))
        .await
        .unwrap()
        .is_empty());
    assert!(restored.workflow_runtime().unwrap()[0]
        .next_run_at
        .is_none());
}

#[tokio::test]
async fn event_cursor_is_consumed_with_the_run_and_pending_events_wait_for_review() {
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault)).unwrap();
    let event = |engine: &Engine, id: &str| {
        engine
            .db
            .write_once(|tx| {
                moviepilot_core::db::insert_event(
                    tx,
                    id,
                    WorkflowEventKind::DownloadCompleted,
                    "task",
                    "A download",
                )?;
                Ok(())
            })
            .unwrap();
    };
    event(&engine, "old");
    let mut value = definition(
        vec![node(
            "plugin",
            WorkflowAction::InvokePlugin {
                plugin_id: "absent".into(),
                method: "echo".into(),
                params: serde_json::json!({}),
            },
        )],
        vec![],
    );
    value.trigger = WorkflowTrigger::Event {
        event: WorkflowEventKind::DownloadCompleted,
    };
    engine.save_workflow(value).unwrap();
    assert!(engine
        .schedule_workflows(chrono::Utc::now())
        .await
        .unwrap()
        .is_empty());
    event(&engine, "one");
    event(&engine, "two");
    let runs = engine.schedule_workflows(chrono::Utc::now()).await.unwrap();
    assert_eq!(runs.len(), 1);
    let failed = stopped(&engine, &runs[0].id).await;
    assert_eq!(failed.nodes[0].error_code.as_deref(), Some("not_found"));
    assert_eq!(failed.event.as_ref().unwrap().sequence, 2);
    assert!(engine
        .schedule_workflows(chrono::Utc::now())
        .await
        .unwrap()
        .is_empty());
    engine
        .resume_workflow(
            &failed.id,
            vec![WorkflowDecision {
                node_id: "plugin".into(),
                resolution: WorkflowResolution::Skip,
            }],
        )
        .unwrap();
    stopped(&engine, &failed.id).await;
    drop(engine);
    let restored = Engine::with_vault(root.path(), Arc::new(TestVault)).unwrap();
    let next = restored
        .schedule_workflows(chrono::Utc::now())
        .await
        .unwrap();
    assert_eq!(next.len(), 1);
    assert_eq!(next[0].event.as_ref().unwrap().sequence, 3);
    stopped(&restored, &next[0].id).await;
}

#[tokio::test]
async fn run_history_is_paged_and_completed_snapshots_survive_definition_deletion() {
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault)).unwrap();
    engine
        .save_workflow(definition(vec![note("page")], vec![]))
        .unwrap();
    for _ in 0..23 {
        engine.run_workflow("flow").await.unwrap();
    }
    let first = engine.workflow_run_page(Some("flow"), 1).unwrap();
    let second = engine.workflow_run_page(Some("flow"), 2).unwrap();
    assert_eq!(first.items.len(), 20);
    assert_eq!(first.total, 23);
    assert_eq!(first.pages, 2);
    assert_eq!(second.items.len(), 3);
    assert_ne!(first.items[0].id, second.items[0].id);
    engine.delete_workflow("flow").unwrap();
    assert_eq!(engine.workflow_run_page(None, 1).unwrap().total, 23);
    assert_eq!(
        engine.workflow_run_page(None, 0).unwrap_err().code,
        "workflow_definition"
    );
}

#[tokio::test]
async fn read_action_retries_are_bounded_and_writes_never_retry_automatically() {
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault)).unwrap();
    let server = MockServer::start().await;
    // Authentication errors are definite and must not retry even when read retries are configured.
    Mock::given(path("/api/v2/auth/login"))
        .respond_with(ResponseTemplate::new(403))
        .expect(1)
        .mount(&server)
        .await;
    let mut settings = engine.settings().unwrap();
    settings.qbittorrent_url = server.uri();
    settings.qbittorrent_username = "user".into();
    engine.save_settings(settings).unwrap();
    let mut read = node("check", WorkflowAction::ReconcileDownloads);
    engine.db.put("download_tasks","test",&serde_json::json!({"id":"test","release_id":"release","release_title":"A release","media":null,"info_hash":null,"torrent_hash":null,"reference":null,"connection_key":null,"state":"untracked","progress":0,"downloader_state":null,"error_code":null,"content_path":null,"created_at":"2026-10-21T00:00:00Z","accepted_at":null,"last_seen_at":null,"checked_at":null})).unwrap();
    read.max_attempts = 3;
    read.retry_delay_seconds = 1;
    engine
        .save_workflow(definition(vec![read], vec![]))
        .unwrap();
    let run = engine.start_workflow("flow").unwrap();
    let run = stopped(&engine, &run.id).await;
    assert_eq!(run.nodes[0].attempts, 1);
    assert_eq!(run.state, WorkflowRunState::Failed);
    assert!(!serde_json::to_string(&run)
        .unwrap()
        .contains("private-workflow-token"));
    engine.abandon_workflow(&run.id).unwrap();
    server.verify().await;
    server.reset().await;
    Mock::given(path("/api/v2/auth/login"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
        .expect(3)
        .mount(&server)
        .await;
    Mock::given(path("/api/v2/torrents/info"))
        .respond_with(ResponseTemplate::new(503))
        .expect(9)
        .mount(&server)
        .await;
    let retry = engine.start_workflow("flow").unwrap();
    let retry = stopped(&engine, &retry.id).await;
    assert_eq!(retry.nodes[0].attempts, 3);
    assert_eq!(retry.nodes[0].history.len(), 3);
    assert_eq!(
        retry.nodes[0].error_code.as_deref(),
        Some("service_unavailable")
    );
    server.verify().await;
    server.reset().await;
    engine.abandon_workflow(&retry.id).unwrap();
    let mut value = engine.workflows().unwrap().pop().unwrap();
    value.nodes = vec![node("write", WorkflowAction::RefreshMediaServer)];
    engine.save_workflow(value).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.media_server_url = server.uri();
    engine.save_settings(settings).unwrap();
    Mock::given(method("POST"))
        .and(path("/Library/Refresh"))
        .respond_with(ResponseTemplate::new(503))
        .expect(1)
        .mount(&server)
        .await;
    let write = engine.start_workflow("flow").unwrap();
    let write = stopped(&engine, &write.id).await;
    assert_eq!(write.nodes[0].attempts, 1);
    assert_eq!(write.state, WorkflowRunState::Failed);
}

#[tokio::test]
async fn execution_capacity_bounds_concurrent_runs_and_queued_runs_can_cancel() {
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault)).unwrap();
    let mut ids = Vec::new();
    for index in 0..5 {
        let mut value = definition(
            vec![node("wait", WorkflowAction::Wait { seconds: 3 })],
            vec![],
        );
        value.id = format!("flow-{index}");
        engine.save_workflow(value.clone()).unwrap();
        ids.push(engine.start_workflow(&value.id).unwrap().id);
    }
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let runs = engine.workflow_runs().unwrap();
            let running = runs
                .iter()
                .filter(|run| run.state == WorkflowRunState::Running)
                .count();
            if running == 4 {
                assert_eq!(
                    runs.iter()
                        .filter(|run| run.state == WorkflowRunState::Queued)
                        .count(),
                    1
                );
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    for id in &ids {
        engine.cancel_job(id).unwrap();
    }
    for id in &ids {
        assert_eq!(
            stopped(&engine, id).await.state,
            WorkflowRunState::Cancelled
        );
    }
}

#[tokio::test]
async fn real_plugin_processes_complete_or_fail_without_losing_workflow_checkpoints() {
    use std::{fs, io::Write, process::Command};
    let root = tempdir().unwrap();
    let plugin = root.path().join("plugins").join("fixture");
    fs::create_dir_all(&plugin).unwrap();
    let source = root.path().join("fixture.rs");
    let mut file = fs::File::create(&source).unwrap();
    file.write_all(br#"use std::io::{self,Read};fn main(){let mut request=String::new();io::stdin().read_to_string(&mut request).unwrap();if request.contains("fail"){std::process::exit(7)}println!("{{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{{\"ok\":true}}}}");}"#).unwrap();
    drop(file);
    let executable = plugin.join(if cfg!(windows) {
        "fixture.exe"
    } else {
        "fixture"
    });
    let status = Command::new("rustc")
        .arg(&source)
        .arg("-o")
        .arg(&executable)
        .status()
        .unwrap();
    assert!(status.success());
    fs::write(
        plugin.join("manifest.json"),
        serde_json::to_vec(&PluginManifest {
            events: vec![],
            configuration: vec![],
            id: "fixture".into(),
            name: "Fixture plugin".into(),
            version: "1.0.0".into(),
            sdk_version: 1,
            capabilities: vec!["echo".into(), "fail".into()],
            executable: executable
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned(),
            ..Default::default()
        })
        .unwrap(),
    )
    .unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault)).unwrap();
    engine
        .save_workflow(definition(
            vec![
                node(
                    "echo",
                    WorkflowAction::InvokePlugin {
                        plugin_id: "fixture".into(),
                        method: "echo".into(),
                        params: serde_json::json!({"value":"hello"}),
                    },
                ),
                node(
                    "fail",
                    WorkflowAction::InvokePlugin {
                        plugin_id: "fixture".into(),
                        method: "fail".into(),
                        params: serde_json::json!({}),
                    },
                ),
                note("last"),
            ],
            vec![
                edge("echo", "fail", WorkflowCondition::Success),
                edge("fail", "last", WorkflowCondition::Success),
            ],
        ))
        .unwrap();
    let run = engine.start_workflow("flow").unwrap();
    let run = stopped(&engine, &run.id).await;
    assert_eq!(run.nodes[0].state, WorkflowNodeState::Succeeded);
    assert_eq!(run.nodes[1].error_code.as_deref(), Some("plugin_failure"));
    assert_eq!(run.nodes[1].history[0].state, WorkflowNodeState::Failed);
    engine
        .resume_workflow(
            &run.id,
            vec![WorkflowDecision {
                node_id: "fail".into(),
                resolution: WorkflowResolution::MarkSucceeded,
            }],
        )
        .unwrap();
    let run = stopped(&engine, &run.id).await;
    assert_eq!(run.state, WorkflowRunState::Completed);
    assert_eq!(run.nodes[0].attempts, 1);
    assert_eq!(run.nodes[1].attempts, 1);
    assert_eq!(run.reviews.len(), 1);
    assert_eq!(notices(&engine, "last"), 1);
}
