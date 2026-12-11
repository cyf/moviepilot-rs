use moviepilot_core::{models::*, plugins, vault::Vault, Engine, Result};
use serde_json::{json, Value};
use std::{fs, path::PathBuf, sync::Arc};
use tempfile::{tempdir, TempDir};

struct EmptyVault;
impl Vault for EmptyVault {
    fn get(&self, _: &str) -> Result<String> {
        panic!("No credentials in event fixtures")
    }
    fn set(&self, _: &str, _: &str) -> Result<()> {
        panic!("No credentials in event fixtures")
    }
}
struct Fixture {
    root: TempDir,
    package: PathBuf,
    engine: Arc<Engine>,
}
impl Fixture {
    async fn new() -> Self {
        let root = tempdir().unwrap();
        let package = root.path().join("source");
        fs::create_dir(&package).unwrap();
        let source = root.path().join("fixture.rs");
        fs::write(&source,r#"
use std::io::{Read,Write};
fn main(){let mut input=String::new();std::io::stdin().read_to_string(&mut input).unwrap();let data=std::path::PathBuf::from(std::env::var_os("MOVIEPILOT_PLUGIN_DATA_DIR").unwrap());let mut file=std::fs::OpenOptions::new().create(true).append(true).open(data.join("calls")).unwrap();writeln!(file,"{}",input).unwrap();std::fs::write(data.join("started"),"1").unwrap();
if data.join("wait").exists(){std::thread::sleep(std::time::Duration::from_secs(2));}
if data.join("fail").exists(){std::process::exit(2);}
if data.join("large").exists(){println!("{{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":\"{}\"}}","x".repeat(70000));return;}
println!("{{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":null}}");}
"#).unwrap();
        let executable = if cfg!(windows) { "event.exe" } else { "event" };
        let output = std::process::Command::new("rustc")
            .arg(source)
            .arg("-o")
            .arg(package.join(executable))
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let manifest = json!({"id":"events","name":"Event fixture","version":"1.0.0","sdk_version":1,"executable":executable,"capabilities":["on.event"],"events":[{"event":"download_completed","method":"on.event"},{"event":"files_organized","method":"on.event"},{"event":"subscription_completed","method":"on.event"},{"event":"site_refreshed","method":"on.event"}],"configuration":[{"key":"greeting","kind":"string","label":{"en":"Greeting"},"default":"Hello"}]});
        fs::write(package.join("manifest.json"), manifest.to_string()).unwrap();
        let engine = Engine::with_vault(&root.path().join("app"), Arc::new(EmptyVault)).unwrap();
        let preview = engine
            .preview_plugin(package.to_string_lossy().into())
            .await
            .unwrap();
        engine.install_plugin(&preview.token).await.unwrap();
        Self {
            root,
            package,
            engine,
        }
    }
    fn data(&self) -> PathBuf {
        let path = self.engine.root.join("plugin-data/events");
        fs::create_dir_all(&path).unwrap();
        path
    }
    async fn enable(&self, enabled: bool) {
        let info = self
            .engine
            .plugin_catalog()
            .unwrap()
            .into_iter()
            .find(|p| p.id == "events")
            .unwrap();
        self.engine
            .set_plugin_enabled("events", &info.revision, enabled)
            .await
            .unwrap();
    }
    fn event(&self, n: u32, kind: WorkflowEventKind) {
        use moviepilot_core::db::{insert_event, record_payload};
        self.engine
            .db
            .write_once(|tx| {
                let event_id = format!("event:{n}");
                insert_event(
                    tx,
                    &event_id,
                    kind,
                    &format!("subject:{n}"),
                    &format!("Title {n}"),
                )?;
                record_payload(tx, &event_id, &json!({"filename":"中文.mkv","number":n}))?;
                Ok(())
            })
            .unwrap();
    }
    fn history(&self) -> Vec<PluginEventDelivery> {
        let first = self
            .engine
            .plugin_event_history(Some("events".into()), 1)
            .unwrap();
        let mut items = first.items;
        for page in 2..=first.pages {
            items.extend(
                self.engine
                    .plugin_event_history(Some("events".into()), page)
                    .unwrap()
                    .items,
            );
        }
        items.sort_by_key(|d| d.event.sequence);
        items
    }
    fn calls(&self) -> Vec<Value> {
        fs::read_to_string(self.data().join("calls"))
            .unwrap_or_default()
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(|s| serde_json::from_str(s).unwrap())
            .collect()
    }
    async fn resolve(
        &self,
        delivery: &PluginEventDelivery,
        resolution: PluginEventResolution,
    ) -> PluginEventDelivery {
        self.engine
            .resolve_plugin_event(&delivery.id, &delivery.revision, resolution, true)
            .await
            .unwrap()
    }
}

#[tokio::test]
async fn site_refresh_hooks_deliver_the_new_kind_to_a_real_plugin_process_once() {
    let fixture = Fixture::new().await;
    fixture.enable(true).await;
    fixture.event(1, WorkflowEventKind::SiteRefreshed);
    fixture.engine.process_plugin_events().await.unwrap();
    fixture.engine.process_plugin_events().await.unwrap();
    let calls = fixture.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0]["params"]["event"]["kind"], "site_refreshed");
    assert_eq!(fixture.history()[0].state, PluginDeliveryState::Succeeded);
}

#[tokio::test]
async fn actual_subscription_completion_delivers_one_process_callback_and_survives_history_deletion(
) {
    let fixture = Fixture::new().await;
    fixture.enable(true).await;
    let sub: moviepilot_core::models::Subscription=serde_json::from_value(json!({"id":"","media":{"id":42,"kind":"movie","title":"Completed title","original_title":"Completed title","year":"2026","overview":"","poster":null,"backdrop":null,"rating":8},"query":"private query","min_seeders":0,"required":"","excluded":"","interval_minutes":60,"enabled":true,"last_run":null,"completion_policy":"archive_acquired"})).unwrap();
    fixture.engine.save_subscription(sub).unwrap();
    let sub = fixture.engine.subscriptions().unwrap().remove(0);
    let acquisition = SubscriptionAcquisition {
        episode_group: None,
        id: "completion-fixture".into(),
        subscription_id: sub.id.clone(),
        media_id: 42,
        media_kind: "movie".into(),
        release_id: "opaque".into(),
        release_title: "Completed.Title.1080p".into(),
        scope: AcquisitionScope::Movie,
        recognition: moviepilot_core::recognize::recognize("Completed.Title.1080p"),
        state: AcquisitionState::Submitted,
        error_code: None,
        created_at: chrono::Utc::now().to_rfc3339(),
        download_task_id: None,
    };
    fixture
        .engine
        .db
        .put("subscription_acquisitions", &acquisition.id, &acquisition)
        .unwrap();
    assert_eq!(
        fixture
            .engine
            .reconcile_subscription_completions()
            .await
            .unwrap(),
        1
    );
    let history = fixture
        .engine
        .subscription_history(&SubscriptionHistoryRequest {
            page: 1,
            media_kind: None,
            query: String::new(),
        })
        .unwrap()
        .items
        .remove(0);
    fixture
        .engine
        .delete_subscription_history(&history.id)
        .unwrap();
    fixture.engine.collect_plugin_events().await.unwrap();
    fixture.engine.process_plugin_events().await.unwrap();
    fixture.engine.process_plugin_events().await.unwrap();
    let delivery = fixture.history().remove(0);
    assert_eq!(
        delivery.event.kind,
        WorkflowEventKind::SubscriptionCompleted
    );
    assert_eq!(delivery.state, PluginDeliveryState::Succeeded);
    assert_eq!(delivery.attempts.len(), 1);
    assert_eq!(delivery.data["completion"]["id"], history.id);
    assert_eq!(delivery.data["completion"]["available"], 0);
    assert!(!delivery.data.to_string().contains("private query"));
    assert_eq!(fixture.calls().len(), 1);
    assert_eq!(
        fixture.calls()[0]["params"]["event"]["subject_id"],
        history.id
    );
    let reopened = Engine::with_vault(&fixture.engine.root, Arc::new(EmptyVault)).unwrap();
    reopened.process_plugin_events().await.unwrap();
    assert_eq!(fixture.calls().len(), 1);
}

#[tokio::test]
async fn declared_events_run_real_processes_once_with_immutable_payloads_and_no_disabled_replay() {
    let fixture = Fixture::new().await;
    fixture.event(1, WorkflowEventKind::DownloadCompleted);
    fixture.enable(true).await;
    fixture.event(2, WorkflowEventKind::DownloadCompleted);
    fixture.event(3, WorkflowEventKind::FilesOrganized);
    fixture.engine.collect_plugin_events().await.unwrap();
    fixture.engine.collect_plugin_events().await.unwrap();
    assert_eq!(fixture.history().len(), 2);
    fixture
        .engine
        .db
        .write_once(|tx| {
            use moviepilot_core::db::{delete_payload, record_payload};
            for (event, _) in tx.scan_events_after(0, None, 10_000)? {
                delete_payload(tx, event.sequence)?;
                record_payload(tx, &event.event_id, &json!({}))?;
            }
            Ok(())
        })
        .unwrap();
    fixture.engine.process_plugin_events().await.unwrap();
    fixture.engine.process_plugin_events().await.unwrap();
    let history = fixture.history();
    assert!(history
        .iter()
        .all(|d| d.state == PluginDeliveryState::Succeeded && d.attempts.len() == 1));
    let calls = fixture.calls();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0]["params"]["delivery_id"], history[0].id);
    assert_eq!(calls[0]["params"]["event"]["kind"], "download_completed");
    assert_eq!(calls[1]["params"]["event"]["kind"], "files_organized");
    assert_eq!(calls[0]["params"]["data"]["filename"], "中文.mkv");
    assert_eq!(calls[0]["context"]["configuration"]["greeting"], "Hello");
    assert!(!serde_json::to_string(&history).unwrap().contains("Hello"));
    let reopened = Engine::with_vault(&fixture.engine.root, Arc::new(EmptyVault)).unwrap();
    reopened.process_plugin_events().await.unwrap();
    assert_eq!(fixture.calls().len(), 2);
}

#[tokio::test]
async fn failures_pause_later_events_and_only_confirmed_revision_checked_retry_replays_effects() {
    let fixture = Fixture::new().await;
    fixture.enable(true).await;
    fs::write(fixture.data().join("fail"), "1").unwrap();
    fixture.event(1, WorkflowEventKind::DownloadCompleted);
    fixture.event(2, WorkflowEventKind::DownloadCompleted);
    fixture.engine.process_plugin_events().await.unwrap();
    fixture.engine.process_plugin_events().await.unwrap();
    let history = fixture.history();
    assert_eq!(history[0].state, PluginDeliveryState::Review);
    assert_eq!(history[1].state, PluginDeliveryState::Queued);
    assert_eq!(fixture.calls().len(), 1);
    let first = &history[0];
    assert_eq!(
        fixture
            .engine
            .resolve_plugin_event(
                &first.id,
                &first.revision,
                PluginEventResolution::Retry,
                false
            )
            .await
            .unwrap_err()
            .code,
        "plugin_event_confirmation"
    );
    let retry = fixture.resolve(first, PluginEventResolution::Retry).await;
    assert_eq!(
        fixture
            .engine
            .resolve_plugin_event(
                &first.id,
                &first.revision,
                PluginEventResolution::Skip,
                true
            )
            .await
            .unwrap_err()
            .code,
        "plugin_event_changed"
    );
    fs::remove_file(fixture.data().join("fail")).unwrap();
    fixture.engine.process_plugin_events().await.unwrap();
    let history = fixture.history();
    assert_eq!(history[0].attempts.len(), 2);
    assert_eq!(
        history[0].attempts[0].error_code.as_deref(),
        Some("plugin_failure")
    );
    assert!(history
        .iter()
        .all(|d| d.state == PluginDeliveryState::Succeeded));
    assert_eq!(retry.id, history[0].id);
    assert_eq!(fixture.calls().len(), 3);
}

#[tokio::test]
async fn interrupted_calls_require_review_after_restart_and_are_never_automatically_replayed() {
    let fixture = Fixture::new().await;
    fixture.enable(true).await;
    fs::write(fixture.data().join("wait"), "1").unwrap();
    fixture.event(1, WorkflowEventKind::DownloadCompleted);
    let engine = fixture.engine.clone();
    let worker = tokio::spawn(async move { engine.process_plugin_events().await });
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while !fixture.data().join("started").exists() {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    worker.abort();
    let _ = worker.await;
    assert_eq!(fixture.history()[0].state, PluginDeliveryState::Running);
    let reopened = Engine::with_vault(&fixture.engine.root, Arc::new(EmptyVault)).unwrap();
    reopened.process_plugin_events().await.unwrap();
    let interrupted = fixture.history().remove(0);
    assert_eq!(interrupted.state, PluginDeliveryState::Review);
    assert_eq!(
        interrupted.error_code.as_deref(),
        Some("plugin_event_interrupted")
    );
    assert!(interrupted.attempts[0].finished_at.is_some());
    assert_eq!(fixture.calls().len(), 1);
    let acknowledged = reopened
        .resolve_plugin_event(
            &interrupted.id,
            &interrupted.revision,
            PluginEventResolution::Acknowledge,
            true,
        )
        .await
        .unwrap();
    assert_eq!(acknowledged.state, PluginDeliveryState::Acknowledged);
    reopened.process_plugin_events().await.unwrap();
    assert_eq!(fixture.calls().len(), 1);
}

#[tokio::test]
async fn disable_update_and_uninstall_retain_uncollected_events_without_replaying_disabled_intervals(
) {
    let fixture = Fixture::new().await;
    fixture.enable(true).await;
    fixture.event(1, WorkflowEventKind::DownloadCompleted);
    fixture.enable(false).await;
    fixture.event(2, WorkflowEventKind::DownloadCompleted);
    fixture.enable(true).await;
    fixture.event(3, WorkflowEventKind::DownloadCompleted);
    fixture.engine.process_plugin_events().await.unwrap();
    let history = fixture.history();
    assert_eq!(history.len(), 2);
    assert_eq!(history[0].state, PluginDeliveryState::Review);
    assert!(fixture.calls().is_empty());
    fixture
        .resolve(&history[0], PluginEventResolution::Skip)
        .await;
    fixture.engine.process_plugin_events().await.unwrap();
    assert_eq!(fixture.calls().len(), 1);
    fixture.event(4, WorkflowEventKind::FilesOrganized);
    let path = fixture.package.join("manifest.json");
    let mut manifest: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    manifest["version"] = json!("2.0.0");
    fs::write(&path, manifest.to_string()).unwrap();
    let preview = fixture
        .engine
        .preview_plugin(fixture.package.to_string_lossy().into())
        .await
        .unwrap();
    let info = fixture.engine.install_plugin(&preview.token).await.unwrap();
    fixture.engine.collect_plugin_events().await.unwrap();
    let old = fixture.history().pop().unwrap();
    assert_eq!(old.state, PluginDeliveryState::Review);
    fixture.resolve(&old, PluginEventResolution::Retry).await;
    fixture.engine.process_plugin_events().await.unwrap();
    assert_eq!(fixture.calls().len(), 2);
    fixture.event(5, WorkflowEventKind::DownloadCompleted);
    fixture
        .engine
        .uninstall_plugin("events", &info.revision)
        .await
        .unwrap();
    fixture.engine.collect_plugin_events().await.unwrap();
    let removed = fixture.history().pop().unwrap();
    assert_eq!(removed.state, PluginDeliveryState::Review);
    assert_eq!(
        fixture
            .engine
            .resolve_plugin_event(
                &removed.id,
                &removed.revision,
                PluginEventResolution::Retry,
                true
            )
            .await
            .unwrap_err()
            .code,
        "not_found"
    );
    fixture
        .resolve(&removed, PluginEventResolution::Acknowledge)
        .await;
}

#[tokio::test]
async fn changed_settings_require_review_and_retry_uses_the_current_configuration() {
    let fixture = Fixture::new().await;
    fixture.enable(true).await;
    fixture.event(1, WorkflowEventKind::DownloadCompleted);
    fixture.engine.collect_plugin_events().await.unwrap();
    let configuration = fixture.engine.plugin_configuration("events").await.unwrap();
    fixture
        .engine
        .save_plugin_configuration(PluginConfigurationUpdate {
            plugin_id: "events".into(),
            installation_revision: configuration.installation_revision,
            revision: configuration.revision,
            values: [("greeting".into(), json!("你好"))].into(),
            secrets: Default::default(),
        })
        .await
        .unwrap();
    fixture.engine.process_plugin_events().await.unwrap();
    let delivery = fixture.history().remove(0);
    assert_eq!(delivery.state, PluginDeliveryState::Review);
    assert!(delivery.attempts.is_empty());
    assert!(fixture.calls().is_empty());
    fixture
        .resolve(&delivery, PluginEventResolution::Retry)
        .await;
    fixture.engine.process_plugin_events().await.unwrap();
    assert_eq!(
        fixture.calls()[0]["context"]["configuration"]["greeting"],
        "你好"
    );
}

#[tokio::test]
async fn queues_apply_backpressure_without_losing_events_and_bound_terminal_history() {
    let fixture = Fixture::new().await;
    fixture.enable(true).await;
    for n in 1..=140 {
        fixture.event(n, WorkflowEventKind::DownloadCompleted);
    }
    for _ in 0..6 {
        fixture.engine.collect_plugin_events().await.unwrap();
    }
    assert_eq!(fixture.history().len(), 128);
    for delivery in fixture.history() {
        fixture
            .resolve(&delivery, PluginEventResolution::Skip)
            .await;
    }
    fixture.engine.collect_plugin_events().await.unwrap();
    assert_eq!(fixture.history().len(), 140);
    assert_eq!(
        fixture
            .history()
            .iter()
            .filter(|d| d.state == PluginDeliveryState::Queued)
            .count(),
        12
    );
    let mut sample = fixture.history()[0].clone();
    for n in 200..=710 {
        sample.id = format!("terminal:{n}");
        sample.event.sequence = n;
        fixture
            .engine
            .db
            .put("plugin_event_deliveries", &sample.id, &sample)
            .unwrap();
    }
    let queued = fixture
        .history()
        .into_iter()
        .find(|d| d.state == PluginDeliveryState::Queued)
        .unwrap();
    fixture.resolve(&queued, PluginEventResolution::Skip).await;
    let history = fixture.history();
    assert_eq!(
        history
            .iter()
            .filter(|d| d.state == PluginDeliveryState::Skipped)
            .count(),
        500
    );
    assert_eq!(
        history
            .iter()
            .filter(|d| d.state == PluginDeliveryState::Queued)
            .count(),
        11
    );
}

#[tokio::test]
async fn database_failures_roll_back_collection_activation_and_prevent_unjournaled_process_calls() {
    let fixture = Fixture::new().await;
    fixture
        .engine
        .db
        .inject_failure(Some(moviepilot_core::db::WriteFailure {
            reject_put: Some(("plugin_event_subscriptions".into(), None)),
            ..Default::default()
        }));
    let info = fixture.engine.plugin_catalog().unwrap().remove(0);
    assert_eq!(
        fixture
            .engine
            .set_plugin_enabled("events", &info.revision, true)
            .await
            .unwrap_err()
            .code,
        "database"
    );
    assert!(!fixture.engine.plugin_catalog().unwrap()[0].enabled);
    fixture.engine.db.inject_failure(None);
    fixture.enable(true).await;
    fixture.event(1, WorkflowEventKind::DownloadCompleted);
    fixture
        .engine
        .db
        .inject_failure(Some(moviepilot_core::db::WriteFailure {
            reject_put: Some(("plugin_event_deliveries".into(), None)),
            ..Default::default()
        }));
    assert_eq!(
        fixture
            .engine
            .collect_plugin_events()
            .await
            .unwrap_err()
            .code,
        "database"
    );
    assert!(fixture.history().is_empty());
    fixture.engine.db.inject_failure(None);
    fixture.engine.collect_plugin_events().await.unwrap();
    assert_eq!(fixture.history().len(), 1);
    fixture
        .engine
        .db
        .inject_failure(Some(moviepilot_core::db::WriteFailure {
            reject_put: Some(("plugin_event_deliveries".into(), None)),
            ..Default::default()
        }));
    assert_eq!(
        fixture
            .engine
            .process_plugin_events()
            .await
            .unwrap_err()
            .code,
        "database"
    );
    assert!(fixture.calls().is_empty());
    assert_eq!(fixture.history()[0].state, PluginDeliveryState::Queued);
    fixture.engine.db.inject_failure(None);
    fixture.engine.process_plugin_events().await.unwrap();
    assert_eq!(fixture.calls().len(), 1);
}

#[tokio::test]
async fn oversized_or_missing_snapshots_and_large_results_require_review_without_persisting_results(
) {
    let fixture = Fixture::new().await;
    fixture.enable(true).await;
    fixture.event(1, WorkflowEventKind::DownloadCompleted);
    fixture
        .engine
        .db
        .write_once(|tx| {
            use moviepilot_core::db::delete_payload;
            for (event, _) in tx.scan_events_after(0, None, 10_000)? {
                delete_payload(tx, event.sequence)?;
            }
            Ok(())
        })
        .unwrap();
    fixture.engine.process_plugin_events().await.unwrap();
    let missing = fixture.history().remove(0);
    assert_eq!(missing.error_code.as_deref(), Some("plugin_event_payload"));
    assert!(fixture.calls().is_empty());
    assert_eq!(
        fixture
            .engine
            .resolve_plugin_event(
                &missing.id,
                &missing.revision,
                PluginEventResolution::Retry,
                true
            )
            .await
            .unwrap_err()
            .code,
        "plugin_event_payload"
    );
    fixture.resolve(&missing, PluginEventResolution::Skip).await;
    fs::write(fixture.data().join("large"), "1").unwrap();
    fixture.event(2, WorkflowEventKind::DownloadCompleted);
    fixture.engine.process_plugin_events().await.unwrap();
    let large = fixture.history().pop().unwrap();
    assert_eq!(large.error_code.as_deref(), Some("plugin_event_output"));
    assert!(large.result.is_none());
    assert_eq!(fixture.calls().len(), 1);
}

#[tokio::test]
async fn bindings_are_optional_bounded_unique_and_must_reference_declared_capabilities() {
    let fixture = Fixture::new().await;
    let mut value: Value =
        serde_json::from_slice(&fs::read(fixture.package.join("manifest.json")).unwrap()).unwrap();
    value.as_object_mut().unwrap().remove("events");
    let legacy: PluginManifest = serde_json::from_value(value.clone()).unwrap();
    assert!(legacy.events.is_empty());
    plugins::validate(&legacy).unwrap();
    value["events"] = json!([{"event":"download_completed","method":"missing"}]);
    assert_eq!(
        plugins::validate(&serde_json::from_value(value.clone()).unwrap())
            .unwrap_err()
            .code,
        "plugin_event_binding"
    );
    value["events"] = json!([{"event":"download_completed","method":"on.event"},{"event":"download_completed","method":"on.event"}]);
    assert_eq!(
        plugins::validate(&serde_json::from_value(value).unwrap())
            .unwrap_err()
            .code,
        "plugin_event_binding"
    );
    assert!(fixture.root.path().exists());
}

#[tokio::test]
async fn a_failed_result_commit_is_reviewed_on_the_next_worker_cycle_without_repeating_effects() {
    let fixture = Fixture::new().await;
    fixture.enable(true).await;
    fixture.event(1, WorkflowEventKind::DownloadCompleted);
    fs::write(fixture.data().join("wait"), "1").unwrap();
    let engine = fixture.engine.clone();
    let handle = tokio::spawn(async move { engine.process_plugin_events().await });
    for _ in 0..200 {
        if fixture.data().join("started").exists() && fixture.calls().len() == 1 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    fixture
        .engine
        .db
        .inject_failure(Some(moviepilot_core::db::WriteFailure {
            reject_put: Some(("plugin_event_deliveries".into(), None)),
            ..Default::default()
        }));
    assert_eq!(handle.await.unwrap().unwrap_err().code, "database");
    assert_eq!(fixture.calls().len(), 1);
    assert_eq!(fixture.history()[0].state, PluginDeliveryState::Running);
    fixture.engine.db.inject_failure(None);
    fixture.engine.process_plugin_events().await.unwrap();
    assert_eq!(fixture.history()[0].state, PluginDeliveryState::Review);
    assert_eq!(fixture.calls().len(), 1);
}

#[tokio::test]
async fn disabled_lifecycle_waits_for_a_live_event_call_and_concurrent_workers_cannot_replay_it() {
    let fixture = Fixture::new().await;
    fixture.enable(true).await;
    fixture.event(1, WorkflowEventKind::DownloadCompleted);
    fs::write(fixture.data().join("wait"), "1").unwrap();
    let engine = fixture.engine.clone();
    let worker = tokio::spawn(async move { engine.process_plugin_events().await });
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while !fixture.data().join("started").exists() {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(
        fixture
            .engine
            .process_plugin_events()
            .await
            .unwrap_err()
            .code,
        "busy"
    );
    let info = fixture.engine.plugin_catalog().unwrap().remove(0);
    let engine = fixture.engine.clone();
    let disable = tokio::spawn(async move {
        engine
            .set_plugin_enabled(&info.id, &info.revision, false)
            .await
    });
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert!(!disable.is_finished());
    worker.await.unwrap().unwrap();
    assert!(!disable.await.unwrap().unwrap().enabled);
    assert_eq!(fixture.calls().len(), 1);
    assert_eq!(fixture.history()[0].state, PluginDeliveryState::Succeeded);
}

#[tokio::test]
async fn review_backlogs_do_not_starve_other_plugins() {
    let fixture = Fixture::new().await;
    fixture.enable(true).await;
    let other = fixture.root.path().join("other");
    fs::create_dir(&other).unwrap();
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(fixture.package.join("manifest.json")).unwrap()).unwrap();
    let executable = manifest["executable"].as_str().unwrap();
    fs::copy(fixture.package.join(executable), other.join(executable)).unwrap();
    manifest["id"] = json!("other");
    manifest["name"] = json!("Other fixture");
    fs::write(other.join("manifest.json"), manifest.to_string()).unwrap();
    let preview = fixture
        .engine
        .preview_plugin(other.to_string_lossy().into())
        .await
        .unwrap();
    let info = fixture.engine.install_plugin(&preview.token).await.unwrap();
    fixture
        .engine
        .set_plugin_enabled("other", &info.revision, true)
        .await
        .unwrap();
    fs::write(fixture.data().join("fail"), "1").unwrap();
    for n in 1..=34 {
        fixture.event(n, WorkflowEventKind::DownloadCompleted);
    }
    fixture.engine.collect_plugin_events().await.unwrap();
    fixture.engine.collect_plugin_events().await.unwrap();
    fixture.engine.process_plugin_events().await.unwrap();
    fixture.engine.process_plugin_events().await.unwrap();
    fixture.engine.process_plugin_events().await.unwrap();
    let first = fixture
        .engine
        .plugin_event_history(Some("other".into()), 1)
        .unwrap();
    assert_eq!(first.total, 34);
    assert!(first
        .items
        .iter()
        .all(|d| d.state == PluginDeliveryState::Succeeded));
    let second = fixture
        .engine
        .plugin_event_history(Some("other".into()), 2)
        .unwrap();
    assert!(second
        .items
        .iter()
        .all(|d| d.state == PluginDeliveryState::Succeeded));
    assert_eq!(fixture.calls().len(), 1);
    let history = fixture.history();
    assert_eq!(history[0].state, PluginDeliveryState::Review);
    assert!(history[1..]
        .iter()
        .all(|d| d.state == PluginDeliveryState::Queued));
}
