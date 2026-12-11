use super::*;
use crate::models::{WorkflowCondition, WorkflowEdge, WorkflowJoin, WorkflowTrigger};

fn workflow(name: &str) -> Workflow {
    Workflow {
        id: "local-id".into(),
        name: name.into(),
        steps: vec![],
        enabled: true,
        nodes: vec![WorkflowNode {
            id: "notify".into(),
            name: "Notify".into(),
            action: WorkflowAction::Notify {
                message: "hello".into(),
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
        edges: vec![WorkflowEdge {
            source: "notify".into(),
            target: "notify".into(),
            condition: WorkflowCondition::Success,
        }],
        trigger: WorkflowTrigger::Manual,
        max_workers: None,
        revision: 42,
    }
}

#[test]
fn export_removes_identity_and_redacts_plugin_parameters() {
    let value = workflow("Portable");
    let share = shared_workflow(value);
    assert_eq!(share.name, "Portable");
    assert!(serde_json::to_string(&share).unwrap().contains("trigger"));
    assert!(!serde_json::to_string(&share).unwrap().contains("local-id"));
}

#[test]
fn invalid_cycle_is_rejected_during_parse() {
    let profile = tempfile::tempdir().unwrap();
    let engine = Engine::open(profile.path()).unwrap();
    let value = workflow("Cycle");
    let payload = serde_json::to_string(&WorkflowShare {
        version: SHARE_VERSION,
        workflows: vec![shared_workflow(value)],
    })
    .unwrap();
    assert_eq!(
        parse(&engine, &payload).unwrap_err().code,
        "workflow_definition"
    );
}

#[test]
fn upstream_scrape_binds_to_organized_downloads() {
    let shared = super::super::upstream::decode(serde_json::json!({
        "name": "Organize and scrape",
        "actions": [
            {"id": "search", "type": "FetchTorrentsAction", "data": {"name": "A Film"}},
            {"id": "download", "type": "AddDownloadAction"},
            {"id": "check", "type": "FetchDownloadsAction"},
            {"id": "organize", "type": "TransferFileAction", "data": {"source": "downloads"}},
            {"id": "scrape", "type": "ScrapeFileAction"}
        ],
        "flows": [
            {"source": "search", "target": "download"},
            {"source": "download", "target": "check"},
            {"source": "check", "target": "organize"},
            {"source": "organize", "target": "scrape"}
        ]
    }))
    .unwrap();
    assert_eq!(
        shared.nodes[4].inputs["files"],
        "outputs[\"organize\"].files"
    );

    let mut workflow = shared.into_workflow(true).unwrap();
    workflow.nodes[4]
        .inputs
        .insert("files".into(), "outputs['organize'].files".into());
    let exported = shared_workflow(workflow);
    let imported = exported.into_workflow(false).unwrap();
    assert_eq!(
        imported.nodes[4].inputs["files"],
        "outputs['organize'].files"
    );
}

#[test]
fn upstream_scrape_uses_storage_destinations_across_import_and_export() {
    use crate::models::{
        WorkflowNodeRun, WorkflowNodeState, WorkflowOutput, WorkflowRun, WorkflowRunState,
    };
    use serde_json::json;

    let mut payload = json!({
        "name": "Organize and scrape files",
        "actions": [
            {"id": "scan", "type": "ScanFileAction"},
            {"id": "organize", "type": "TransferFileAction", "data": {"source": "files"}},
            {"id": "scrape", "type": "ScrapeFileAction"}
        ],
        "flows": [
            {"source": "scan", "target": "organize"},
            {"source": "organize", "target": "scrape"}
        ]
    });
    let shared = super::super::upstream::decode(payload.clone()).unwrap();
    assert_eq!(
        shared.nodes[2].inputs["files"],
        "outputs[\"organize\"].destinations"
    );

    payload["actions"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "other", "type": "ScanFileAction"}));
    payload["flows"]
        .as_array_mut()
        .unwrap()
        .push(json!({"source": "other", "target": "scrape"}));
    let shared = super::super::upstream::decode(payload).unwrap();
    let exported = shared_workflow(shared.into_workflow(true).unwrap());
    let definition = exported.into_workflow(false).unwrap();
    let completed = |node_id: &str, value| WorkflowNodeRun {
        node_id: node_id.into(),
        state: WorkflowNodeState::Succeeded,
        attempts: 1,
        started_at: None,
        finished_at: None,
        error_code: None,
        history: Vec::new(),
        output: Some(WorkflowOutput { value }),
    };
    let file =
        |path| json!({"root_id":"library", "root_revision":"root", "path":path, "revision":"file"});
    let run = WorkflowRun {
        id: "run".into(),
        workflow_id: definition.id.clone(),
        trigger: definition.trigger.clone(),
        definition,
        state: WorkflowRunState::Running,
        nodes: vec![
            completed("scan", json!({"files":[file("source.mkv")]})),
            completed(
                "organize",
                json!({"files":[file("source.mkv")], "destinations":[file("organized.mkv")]}),
            ),
            completed("other", json!({"files":[file("other.mkv")]})),
        ],
        event: None,
        webhook_payload: None,
        created_at: String::new(),
        finished_at: None,
        resumes: 0,
        reviews: Vec::new(),
    };
    let scrape = &run.definition.nodes[2];
    assert_eq!(scrape.inputs["files"], "merged.scrape_files");
    let context = super::super::expressions::context(&run, &scrape.id);
    let WorkflowAction::ScrapeWebdav { files, .. } =
        super::super::expressions::action(scrape, &context).unwrap()
    else {
        panic!("expected a scrape action");
    };
    assert_eq!(
        files
            .iter()
            .map(|file| file.path.as_str())
            .collect::<Vec<_>>(),
        ["organized.mkv", "other.mkv"]
    );
}
