use moviepilot_core::{
    models::*,
    vault::Vault,
    workflows::{SharedWorkflow, WorkflowShare},
    Engine, Result,
};
use serde_json::json;
use std::sync::Arc;
use tempfile::tempdir;

struct NoVault;
impl Vault for NoVault {
    fn get(&self, _: &str) -> Result<String> {
        panic!("Workflow sharing must not read credentials")
    }

    fn set(&self, _: &str, _: &str) -> Result<()> {
        panic!("Workflow sharing must not write credentials")
    }
}

fn workflow(name: &str) -> Workflow {
    Workflow {
        id: "source-id".into(),
        name: name.into(),
        enabled: true,
        revision: 7,
        nodes: vec![
            WorkflowNode {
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
            },
            WorkflowNode {
                id: "plugin".into(),
                name: "Plugin".into(),
                action: WorkflowAction::InvokePlugin {
                    plugin_id: "example".into(),
                    method: "run".into(),
                    params: json!({"token":"private"}),
                },
                join: WorkflowJoin::All,
                fail_policy: None,
                timing: None,
                max_attempts: 1,
                retry_delay_seconds: 0,
                concurrency_key: None,
                when: String::new(),
                inputs: Default::default(),
            },
        ],
        edges: vec![WorkflowEdge {
            source: "notify".into(),
            target: "plugin".into(),
            condition: WorkflowCondition::Success,
        }],
        ..Default::default()
    }
}

fn payload(workflows: Vec<Workflow>) -> String {
    serde_json::to_string(&WorkflowShare {
        version: 1,
        workflows: workflows.into_iter().map(SharedWorkflow::from).collect(),
    })
    .unwrap()
}

#[test]
fn export_redacts_identity_runtime_routing_and_plugin_parameters() {
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(NoVault)).unwrap();
    let mut value = workflow("Portable");
    value.nodes[1]
        .inputs
        .insert("params".into(), "'private'".into());
    engine.db.put("workflows", &value.id, &value).unwrap();

    let exported = engine.export_workflows().unwrap();
    for private in ["source-id", "\"revision\"", "\"enabled\":true", "private"] {
        assert!(!exported.contains(private), "Export leaked {private}");
    }
    assert!(exported.contains("\"plugin_id\": \"example\""));
    assert!(exported.contains("\"params\": {}"));
}

#[test]
fn export_redacts_storage_batch_reviews_and_bindings() {
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(NoVault)).unwrap();
    let mut value = workflow("Files");
    value.nodes[1].action = serde_json::from_value(json!({
        "kind":"transfer_storage","reviews":[{
            "request":{"source":{"root_id":"private-storage","root_revision":"source-root","path":"private-source.mkv","revision":"source-file"},
                "target":{"root_id":"library","root_revision":"target-root","directory":"private-directory","name":"movie.mkv"},"mode":"copy"},
            "revision":"review-revision","size":12
        }]
    })).unwrap();
    value.nodes[1]
        .inputs
        .insert("reviews".into(), "webhook.private_reviews".into());
    engine.db.put("workflows", &value.id, &value).unwrap();
    let exported = engine.export_workflows().unwrap();
    assert!(exported.contains("transfer_storage"));
    assert!(!exported.contains("private"));
    assert!(!exported.contains("review-revision"));
}

#[test]
fn preview_and_import_are_paused_and_duplicate_safe() {
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(NoVault)).unwrap();
    let mut configured = workflow("Portable");
    configured.max_workers = Some(2);
    configured.nodes[0].concurrency_key = Some("storage-target".into());
    let share = payload(vec![configured, workflow("portable")]);

    let preview = engine.preview_workflow_import(&share).unwrap();
    assert_eq!((preview.new_count, preview.duplicate_count), (1, 1));
    let result = engine.import_workflow_share(&share).unwrap();
    assert_eq!((result.imported, result.skipped, result.total), (1, 1, 2));
    let imported = engine.workflows().unwrap().pop().unwrap();
    assert!(!imported.enabled);
    assert_eq!(imported.revision, 1);
    assert_eq!(imported.max_workers, Some(2));
    assert_eq!(
        imported.nodes[0].concurrency_key.as_deref(),
        Some("storage-target")
    );
    assert_ne!(imported.id, "source-id");
    assert!(engine
        .workflow_runtime()
        .unwrap()
        .iter()
        .any(|runtime| runtime.workflow_id == imported.id));
}

#[test]
fn malformed_or_cyclic_shares_publish_nothing() {
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(NoVault)).unwrap();
    assert!(engine.preview_workflow_import("not json").is_err());
    let mut cyclic = workflow("Cycle");
    cyclic.edges.push(WorkflowEdge {
        source: "plugin".into(),
        target: "notify".into(),
        condition: WorkflowCondition::Success,
    });
    assert!(engine
        .preview_workflow_import(&payload(vec![cyclic]))
        .is_err());
    assert!(engine.workflows().unwrap().is_empty());
}
