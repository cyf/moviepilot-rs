use moviepilot_core::{
    control::{self, RuntimeLease},
    models::*,
    vault::Vault,
    AppError, Engine, Result,
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashMap},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

const TOKEN: &str = "webhook-private-fixture-token";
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
            .cloned()
            .ok_or_else(|| AppError::new("credentials", "Missing fixture credential"))
    }
    fn set(&self, key: &str, value: &str) -> Result<()> {
        if self.fail.load(Ordering::Relaxed) {
            return Err(AppError::new(
                "credential_store",
                "Fixture vault unavailable",
            ));
        }
        if value.is_empty() {
            self.values.lock().unwrap().remove(key);
        } else {
            self.values
                .lock()
                .unwrap()
                .insert(key.to_string(), value.to_string());
        }
        Ok(())
    }
}
fn workflow(engine: &Engine, name: &str) -> (Workflow, Webhook) {
    let webhook_id = uuid::Uuid::new_v4().to_string();
    let workflow = engine
        .save_workflow(Workflow {
            id: name.to_string(),
            name: name.to_string(),
            enabled: true,
            trigger: WorkflowTrigger::Webhook {
                webhook_id: webhook_id.clone(),
            },
            nodes: vec![WorkflowNode {
                id: "notify".into(),
                name: "Notify".into(),
                action: WorkflowAction::Notify {
                    message: "Placeholder".into(),
                },
                join: WorkflowJoin::All,
                fail_policy: None,
                timing: None,
                max_attempts: 1,
                retry_delay_seconds: 0,
                concurrency_key: None,
                when: String::new(),
                inputs: BTreeMap::from([("message".into(), "webhook.message".into())]),
            }],
            ..Default::default()
        })
        .unwrap();
    let hook = engine
        .save_webhook(
            WebhookConfig {
                id: webhook_id,
                name: format!("{name} hook"),
                workflow_id: workflow.id.clone(),
                enabled: true,
                revision: String::new(),
            },
            Some(TOKEN.into()),
        )
        .unwrap();
    (workflow, hook)
}
async fn finished(engine: &Engine, id: &str) -> WorkflowRun {
    tokio::time::timeout(Duration::from_secs(5), async {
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
    .unwrap()
}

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
async fn authenticated_http_delivery_has_durable_dedup_conflicts_and_scoped_workflow_payload() {
    let root = tempfile::tempdir().unwrap();
    let lease = RuntimeLease::acquire(root.path()).unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(MemoryVault::default())).unwrap();
    let server = control::start(engine.clone(), &lease).await.unwrap();
    let (_workflow, hook) = workflow(&engine, "first");
    let (_, other) = workflow(&engine, "other");
    let endpoint = hook.endpoint.as_ref().unwrap();
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let send = |token: &str| {
        http.post(endpoint)
            .bearer_auth(token)
            .header("Idempotency-Key", "external-42")
            .json(&json!({"message":"Incoming movie event"}))
    };
    let denied = send("wrong-private-token").send().await.unwrap();
    assert_eq!(denied.status(), 401);
    assert_eq!(
        engine.webhook_receipts(&hook.config.id, 1).unwrap().total,
        0
    );
    let response = send(TOKEN).send().await.unwrap();
    assert_eq!(response.status(), 200);
    let accepted: Value = response.json().await.unwrap();
    let duplicate: Value = send(TOKEN).send().await.unwrap().json().await.unwrap();
    assert_eq!(accepted, duplicate);
    assert_eq!(
        engine.webhook_receipts(&hook.config.id, 1).unwrap().total,
        1
    );
    let conflict = http
        .post(endpoint)
        .bearer_auth(TOKEN)
        .header("Idempotency-Key", "external-42")
        .json(&json!({"message":"different"}))
        .send()
        .await
        .unwrap();
    assert_eq!(conflict.status(), 409);
    assert_eq!(
        conflict.json::<Value>().await.unwrap()["error"]["code"],
        "webhook_conflict"
    );
    let scheduled = engine.schedule_workflows(chrono::Utc::now()).await.unwrap();
    assert_eq!(scheduled.len(), 1);
    assert_eq!(scheduled[0].workflow_id, "first");
    let run = finished(&engine, &scheduled[0].id).await;
    assert_eq!(run.state, WorkflowRunState::Completed);
    assert_eq!(
        run.webhook_payload,
        Some(json!({"message":"Incoming movie event"}))
    );
    assert!(engine
        .db
        .list::<Notification>("notifications")
        .unwrap()
        .iter()
        .any(|notice| notice.message == "Incoming movie event"));
    assert_eq!(
        engine.webhook_receipts(&other.config.id, 1).unwrap().total,
        0
    );
    assert!(engine
        .schedule_workflows(chrono::Utc::now())
        .await
        .unwrap()
        .is_empty());
    server.shutdown().await;
}

#[tokio::test]
async fn http_rejects_browser_hosts_methods_query_tokens_ambiguous_headers_and_oversized_payloads()
{
    let root = tempfile::tempdir().unwrap();
    let lease = RuntimeLease::acquire(root.path()).unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(MemoryVault::default())).unwrap();
    let server = control::start(engine.clone(), &lease).await.unwrap();
    let (_, hook) = workflow(&engine, "http-validation");
    let endpoint = hook.endpoint.as_ref().unwrap();
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    assert_eq!(
        http.get(endpoint)
            .bearer_auth(TOKEN)
            .send()
            .await
            .unwrap()
            .status(),
        405
    );
    assert_eq!(
        http.post(endpoint)
            .bearer_auth(TOKEN)
            .header("Origin", "http://evil.test")
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    assert_eq!(
        http.post(endpoint)
            .bearer_auth(TOKEN)
            .header("Host", "evil.test")
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    assert_eq!(
        http.post(format!("{endpoint}?token={TOKEN}"))
            .bearer_auth(TOKEN)
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .status(),
        400
    );
    assert_eq!(
        http.post(endpoint)
            .bearer_auth(TOKEN)
            .header("Content-Type", "text/plain")
            .body("{}")
            .send()
            .await
            .unwrap()
            .status(),
        415
    );
    assert_eq!(
        http.post(endpoint)
            .bearer_auth(TOKEN)
            .header("Idempotency-Key", "one")
            .header("X-Webhook-Request-Id", "two")
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .status(),
        400
    );
    assert_eq!(
        http.post(endpoint)
            .bearer_auth(TOKEN)
            .header("Content-Type", "application/json")
            .body("{")
            .send()
            .await
            .unwrap()
            .status(),
        400
    );
    assert_eq!(
        http.post(endpoint)
            .bearer_auth(TOKEN)
            .json(&json!({"data":"x".repeat(33*1024)}))
            .send()
            .await
            .unwrap()
            .status(),
        413
    );
    assert_eq!(
        engine.webhook_receipts(&hook.config.id, 1).unwrap().total,
        0
    );
    server.shutdown().await;
}

#[test]
fn config_rotation_revision_checks_and_vault_failures_preserve_current_authorization() {
    let root = tempfile::tempdir().unwrap();
    let vault = Arc::new(MemoryVault::default());
    let engine = Engine::with_vault(root.path(), vault.clone()).unwrap();
    let (_, hook) = workflow(&engine, "credentials");
    let mut stale = hook.config.clone();
    stale.revision.clear();
    assert_eq!(
        engine
            .save_webhook(stale, Some("replacement-token-42".into()))
            .unwrap_err()
            .code,
        "webhook_changed"
    );
    vault.fail.store(true, Ordering::Relaxed);
    assert_eq!(
        engine
            .rotate_webhook_token(&hook.config.id, &hook.config.revision)
            .unwrap_err()
            .code,
        "credential_store"
    );
    assert!(engine
        .receive_webhook(
            &hook.config.id,
            TOKEN,
            Some("first"),
            json!({"message":"old token valid"})
        )
        .is_ok());
    vault.fail.store(false, Ordering::Relaxed);
    let rotated = engine
        .rotate_webhook_token(&hook.config.id, &hook.config.revision)
        .unwrap();
    assert_eq!(rotated.token.len(), 64);
    assert_ne!(rotated.webhook.config.revision, hook.config.revision);
    assert_eq!(
        engine
            .receive_webhook(&hook.config.id, TOKEN, None, json!({}))
            .unwrap_err()
            .code,
        "webhook_authentication"
    );
    assert_eq!(
        engine
            .delete_webhook(&hook.config.id, &hook.config.revision)
            .unwrap_err()
            .code,
        "webhook_changed"
    );
    assert!(engine
        .receive_webhook(&hook.config.id, &rotated.token, Some("next"), json!({}))
        .is_ok());
    let mut disabled = rotated.webhook.config.clone();
    disabled.enabled = false;
    let disabled = engine.save_webhook(disabled, None).unwrap();
    assert_eq!(
        engine
            .receive_webhook(&hook.config.id, "bad", None, json!({}))
            .unwrap_err()
            .code,
        "webhook_authentication"
    );
    assert_eq!(
        engine
            .receive_webhook(&hook.config.id, &rotated.token, None, json!({}))
            .unwrap_err()
            .code,
        "webhook_disabled"
    );
    engine
        .delete_webhook(&disabled.config.id, &disabled.config.revision)
        .unwrap();
    assert_eq!(
        engine
            .receive_webhook(&hook.config.id, &rotated.token, None, json!({}))
            .unwrap_err()
            .code,
        "webhook_authentication"
    );
    assert!(!db_tree_contains(root.path(), TOKEN));
}

#[tokio::test]
async fn receipts_and_pending_events_survive_restart_without_replaying_consumed_runs() {
    let root = tempfile::tempdir().unwrap();
    let vault = Arc::new(MemoryVault::default());
    let engine = Engine::with_vault(root.path(), vault.clone()).unwrap();
    let (_, hook) = workflow(&engine, "persistent");
    let first = engine
        .receive_webhook(
            &hook.config.id,
            TOKEN,
            Some("one"),
            json!({"message":"first"}),
        )
        .unwrap();
    let runs = engine.schedule_workflows(chrono::Utc::now()).await.unwrap();
    finished(&engine, &runs[0].id).await;
    let pending = engine
        .receive_webhook(
            &hook.config.id,
            TOKEN,
            Some("two"),
            json!({"message":"second"}),
        )
        .unwrap();
    drop(engine);
    let reopened = Engine::with_vault(root.path(), vault).unwrap();
    let repeated = reopened
        .receive_webhook(
            &hook.config.id,
            TOKEN,
            Some("one"),
            json!({"message":"first"}),
        )
        .unwrap();
    assert_eq!(first.id, repeated.id);
    let runs = reopened
        .schedule_workflows(chrono::Utc::now())
        .await
        .unwrap();
    assert_eq!(runs.len(), 1);
    assert_eq!(
        runs[0].event.as_ref().unwrap().sequence,
        pending.event.sequence
    );
    assert_eq!(
        finished(&reopened, &runs[0].id).await.webhook_payload,
        Some(json!({"message":"second"}))
    );
    assert!(reopened
        .schedule_workflows(chrono::Utc::now())
        .await
        .unwrap()
        .is_empty());
    assert_eq!(reopened.workflow_runs().unwrap().len(), 2);
}

#[test]
fn workflow_and_payload_validation_and_pending_backpressure_do_not_publish_partial_receipts() {
    let root = tempfile::tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(MemoryVault::default())).unwrap();
    let (mut flow, hook) = workflow(&engine, "validation");
    for key in ["", "has space", "has\ncontrol"] {
        assert_eq!(
            engine
                .receive_webhook(&hook.config.id, TOKEN, Some(key), json!({}))
                .unwrap_err()
                .code,
            "webhook_validation"
        );
    }
    let mut nested = json!({});
    for _ in 0..34 {
        nested = json!({"next":nested});
    }
    assert_eq!(
        engine
            .receive_webhook(&hook.config.id, TOKEN, None, nested)
            .unwrap_err()
            .code,
        "webhook_validation"
    );
    flow.enabled = false;
    flow = engine.save_workflow(flow).unwrap();
    assert_eq!(
        engine
            .receive_webhook(&hook.config.id, TOKEN, None, json!({}))
            .unwrap_err()
            .code,
        "webhook_workflow"
    );
    flow.enabled = true;
    engine.save_workflow(flow).unwrap();
    for i in 0..128 {
        engine
            .receive_webhook(
                &hook.config.id,
                TOKEN,
                Some(&format!("request-{i}")),
                json!({"message":"queued"}),
            )
            .unwrap();
    }
    assert_eq!(
        engine
            .receive_webhook(&hook.config.id, TOKEN, Some("overflow"), json!({}))
            .unwrap_err()
            .code,
        "webhook_busy"
    );
    assert_eq!(
        engine.webhook_receipts(&hook.config.id, 1).unwrap().total,
        128
    );
    assert_eq!(
        engine.webhook_receipts(&hook.config.id, 1).unwrap().pages,
        7
    );
    assert!(engine
        .receive_webhook(
            &hook.config.id,
            TOKEN,
            Some("request-0"),
            json!({"message":"queued"})
        )
        .is_ok());
}

#[test]
fn portable_workflow_shares_remove_local_webhook_routes() {
    let root = tempfile::tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(MemoryVault::default())).unwrap();
    let (_, hook) = workflow(&engine, "portable");
    let exported = engine.export_workflows().unwrap();
    assert!(!exported.contains(&hook.config.id));
    assert!(!exported.contains(TOKEN));
    assert!(exported.contains("manual"));
}

#[tokio::test]
async fn acknowledged_events_survive_pause_and_hook_removal_and_protect_workflow_routing() {
    let root = tempfile::tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(MemoryVault::default())).unwrap();
    let (mut flow, hook) = workflow(&engine, "queued-lifecycle");
    let receipt = engine
        .receive_webhook(
            &hook.config.id,
            TOKEN,
            Some("accepted-before-pause"),
            json!({"message":"Retained acknowledged event"}),
        )
        .unwrap();
    flow.enabled = false;
    flow = engine.save_workflow(flow).unwrap();
    assert!(engine
        .schedule_workflows(chrono::Utc::now())
        .await
        .unwrap()
        .is_empty());
    let mut replacement = flow.clone();
    replacement.trigger = WorkflowTrigger::Manual;
    assert_eq!(
        engine.save_workflow(replacement).unwrap_err().code,
        "workflow_active"
    );
    assert_eq!(
        engine.delete_workflow(&flow.id).unwrap_err().code,
        "workflow_active"
    );
    engine
        .delete_webhook(&hook.config.id, &hook.config.revision)
        .unwrap();
    flow.enabled = true;
    engine.save_workflow(flow.clone()).unwrap();
    let runs = engine.schedule_workflows(chrono::Utc::now()).await.unwrap();
    assert_eq!(runs.len(), 1);
    let run = finished(&engine, &runs[0].id).await;
    assert_eq!(run.state, WorkflowRunState::Completed);
    assert_eq!(run.event.as_ref().unwrap().sequence, receipt.event.sequence);
    assert_eq!(run.webhook_payload, Some(receipt.payload));
    engine.delete_workflow(&flow.id).unwrap();
}
