use moviepilot_core::{
    callbacks::{CallbackInput, CallbackReceiptState, CallbackServer},
    media_server::connections::MediaServerConfig,
    models::{PluginDeliveryState, WorkflowEventKind},
    vault::Vault,
    Engine, Result,
};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    fs,
    sync::{Arc, Mutex},
};
use tempfile::{tempdir, TempDir};

#[derive(Default)]
struct MemoryVault(Mutex<HashMap<String, String>>);
impl Vault for MemoryVault {
    fn get(&self, key: &str) -> Result<String> {
        Ok(self.0.lock().unwrap().get(key).cloned().unwrap_or_default())
    }
    fn set(&self, key: &str, value: &str) -> Result<()> {
        self.0.lock().unwrap().insert(key.into(), value.into());
        Ok(())
    }
}
struct Fixture {
    root: TempDir,
    vault: Arc<MemoryVault>,
    engine: Arc<Engine>,
    token: String,
}
impl Fixture {
    async fn new() -> Self {
        let root = tempdir().unwrap();
        let vault = Arc::new(MemoryVault::default());
        let engine = Engine::with_vault(root.path(), vault.clone()).unwrap();
        let config = engine.media_server_callbacks().unwrap().config;
        let token = engine
            .rotate_media_server_callback_token(&config.revision)
            .await
            .unwrap();
        let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = socket.local_addr().unwrap().port();
        drop(socket);
        let mut config = token.status.config;
        config.enabled = true;
        config.port = port;
        engine
            .save_media_server_callbacks(config, None)
            .await
            .unwrap();
        Self {
            root,
            vault,
            engine,
            token: token.token,
        }
    }
    fn server(&self, name: &str) -> String {
        self.server_at(name, "jellyfin", "http://127.0.0.1:9")
    }
    fn server_at(&self, name: &str, kind: &str, url: &str) -> String {
        self.engine
            .save_media_server_connection(
                MediaServerConfig {
                    id: String::new(),
                    revision: String::new(),
                    name: name.into(),
                    kind: kind.into(),
                    url: url.into(),
                    enabled: true,
                    sync_enabled: false,
                    sync_interval_minutes: 30,
                    sync_libraries: vec![],
                    scan_paths: None,
                },
                None,
            )
            .unwrap()
            .config
            .id
    }
    async fn observe_path(&self, host: &str, path: &str) {
        let source = CallbackServer {
            id: "unconfigured-observation".into(),
            name: "Observation fixture".into(),
            kind: "jellyfin".into(),
            host: host.into(),
            revision: None,
            receipt_id: None,
        };
        self.engine
            .normalize_media_server_callback(
                &source,
                json!({"NotificationType":"ItemAdded","ItemId":"42","Path":path}),
            )
            .await
            .unwrap();
    }
    async fn accept(&self, source: Option<&str>) -> moviepilot_core::callbacks::CallbackReceipt {
        self.engine
            .accept_media_server_callback(&self.token, source.map(str::to_owned), input())
            .await
            .unwrap()
    }
    async fn stop(&self) {
        self.engine.stop_media_server_callbacks().await.unwrap();
    }
}
fn input() -> CallbackInput {
    CallbackInput {
        body: Some(
            json!({"NotificationType":"ItemDeleted","ItemId":"42","ItemType":"Movie","Name":"电影","Path":"/media/电影.mkv","Provider_tmdb":"123"}),
        ),
        ..Default::default()
    }
}
fn deletion_without_path() -> CallbackInput {
    let mut value = input();
    value
        .body
        .as_mut()
        .unwrap()
        .as_object_mut()
        .unwrap()
        .remove("Path");
    value
}
fn events(engine: &Engine) -> Vec<Value> {
    engine
        .db
        .write(|tx| {
            Ok(tx
                .scan_events_after(0, None, 10_000)?
                .into_iter()
                .filter_map(|(_, payload)| payload)
                .collect())
        })
        .unwrap()
}

#[tokio::test]
async fn acceptance_is_authenticated_and_source_failures_are_durable_without_events() {
    let f = Fixture::new().await;
    let server = f.server("Living room");
    let err = f
        .engine
        .accept_media_server_callback("wrong", None, input())
        .await
        .unwrap_err();
    assert_eq!(err.code, "callback_authentication");
    assert_eq!(f.engine.media_server_callback_receipts(1).unwrap().total, 0);
    let unknown = f.accept(Some("unknown")).await;
    assert_eq!(unknown.state, CallbackReceiptState::Rejected);
    assert_eq!(unknown.error_code.as_deref(), Some("callback_source"));
    assert!(events(&f.engine).is_empty());
    // Public configuration rejects duplicate names; simulate a legacy/corrupt
    // record so admission's ambiguity guard is exercised independently.
    let mut duplicate: Value = f
        .engine
        .db
        .get("media_server_connections", &server)
        .unwrap()
        .unwrap();
    let duplicate_id = uuid::Uuid::new_v4().to_string();
    duplicate["config"]["id"] = json!(duplicate_id);
    f.engine
        .db
        .put("media_server_connections", &duplicate_id, &duplicate)
        .unwrap();
    let ambiguous = f.accept(Some("Living room")).await;
    assert_eq!(ambiguous.error_code.as_deref(), Some("callback_source"));
    f.stop().await;
}

#[tokio::test]
async fn internal_routing_read_failure_is_not_acknowledged_or_saved_as_a_rejected_delivery() {
    let f = Fixture::new().await;
    f.server("Living room");
    // A stored configuration decoding failure is internal state, even when
    // the sender names another valid server. It must not become HTTP success.
    let broken = uuid::Uuid::new_v4().to_string();
    f.engine
        .db
        .put(
            "media_server_connections",
            &broken,
            &json!({"config":{"id":broken,"kind":false}}),
        )
        .unwrap();
    let error = f
        .engine
        .accept_media_server_callback(&f.token, Some("Living room".into()), input())
        .await
        .unwrap_err();
    assert_eq!(error.code, "invalid_data");
    assert_eq!(f.engine.media_server_callback_receipts(1).unwrap().total, 0);
    assert!(f
        .engine
        .db
        .list::<Value>("callback_inputs")
        .unwrap()
        .is_empty());
    assert!(events(&f.engine).is_empty());
    f.engine
        .db
        .delete("media_server_connections", &broken)
        .unwrap();
    let receipt = f.accept(Some("Living room")).await;
    assert_eq!(receipt.state, CallbackReceiptState::Pending);
    f.engine.process_media_server_callbacks().await.unwrap();
    assert_eq!(events(&f.engine).len(), 1);
    f.stop().await;
}

#[tokio::test]
async fn absent_source_publishes_only_the_first_configured_match_and_preserves_other_hosts_cache() {
    let f = Fixture::new().await;
    let servers = [
        (
            f.server_at("First room", "jellyfin", "http://127.0.0.1:9"),
            "First room",
            "http://127.0.0.1:9",
            "/first/movie.mkv",
        ),
        (
            f.server_at("Second room", "jellyfin", "http://127.0.0.1:10"),
            "Second room",
            "http://127.0.0.1:10",
            "/second/movie.mkv",
        ),
    ];
    for (_, _, host, path) in &servers {
        f.observe_path(host, path).await;
    }
    let mut ordered = servers.iter().collect::<Vec<_>>();
    ordered.sort_by(|left, right| left.0.cmp(&right.0));
    let receipt = f
        .engine
        .accept_media_server_callback(&f.token, None, deletion_without_path())
        .await
        .unwrap();
    f.engine.process_media_server_callbacks().await.unwrap();
    let saved = f
        .engine
        .media_server_callback_receipts(1)
        .unwrap()
        .items
        .remove(0);
    assert_eq!(saved.id, receipt.id);
    assert_eq!(saved.state, CallbackReceiptState::Processed);
    assert_eq!(
        saved.events.len(),
        1,
        "Upstream FIRST_NON_EMPTY publishes one event"
    );
    assert_eq!(saved.events[0].server_name.as_deref(), Some(ordered[0].1));
    assert_eq!(saved.events[0].item_path.as_deref(), Some(ordered[0].3));
    assert_eq!(events(&f.engine).len(), 1);
    f.engine
        .accept_media_server_callback(&f.token, Some(ordered[1].1.into()), deletion_without_path())
        .await
        .unwrap();
    f.engine.process_media_server_callbacks().await.unwrap();
    let second = f
        .engine
        .media_server_callback_receipts(1)
        .unwrap()
        .items
        .remove(0);
    assert_eq!(second.events.len(), 1);
    assert_eq!(
        second.events[0].item_path.as_deref(),
        Some(ordered[1].3),
        "Trying the first server must not consume another host's deletion path"
    );
    assert_eq!(events(&f.engine).len(), 2);
    f.stop().await;
}

#[tokio::test]
async fn absent_source_tries_the_legacy_connection_before_named_instances() {
    let f = Fixture::new().await;
    f.server("Named room");
    let mut settings = f.engine.settings().unwrap();
    settings.media_server_url = "http://127.0.0.1:10".into();
    settings.media_server_kind = "jellyfin".into();
    f.engine.save_settings(settings).unwrap();
    f.accept(None).await;
    f.engine.process_media_server_callbacks().await.unwrap();
    let saved = f
        .engine
        .media_server_callback_receipts(1)
        .unwrap()
        .items
        .remove(0);
    assert_eq!(saved.state, CallbackReceiptState::Processed);
    assert_eq!(saved.events.len(), 1);
    assert_eq!(saved.events[0].server_name.as_deref(), Some("legacy"));
    assert_eq!(events(&f.engine).len(), 1);
    f.stop().await;
}

#[tokio::test]
async fn empty_emby_form_data_uses_the_query_event_but_nonempty_invalid_data_does_not() {
    let f = Fixture::new().await;
    f.server_at("Emby room", "emby", "http://127.0.0.1:9");
    for (data, expected_state) in [
        ("", CallbackReceiptState::Processed),
        ("invalid JSON", CallbackReceiptState::Rejected),
    ] {
        let mut value = CallbackInput::default();
        value.form.insert("data".into(), data.into());
        value.query.insert("Event".into(), "library.changed".into());
        f.engine
            .accept_media_server_callback(&f.token, Some("Emby room".into()), value)
            .await
            .unwrap();
        f.engine.process_media_server_callbacks().await.unwrap();
        let saved = f
            .engine
            .media_server_callback_receipts(1)
            .unwrap()
            .items
            .remove(0);
        assert_eq!(saved.state, expected_state);
        if expected_state == CallbackReceiptState::Processed {
            assert_eq!(saved.events.len(), 1);
            assert_eq!(saved.events[0].channel, "emby");
            assert_eq!(saved.events[0].event, "library.changed");
            assert_eq!(
                saved.events[0].json_object,
                json!({"Event":"library.changed"})
            );
        } else {
            assert!(saved.events.is_empty());
            assert_eq!(saved.error_code.as_deref(), Some("callback_payload"));
        }
    }
    assert_eq!(events(&f.engine).len(), 1);
    f.stop().await;
}

#[tokio::test]
async fn transient_deletion_journal_failure_preserves_the_pending_receipt_input_and_consumable_path(
) {
    let f = Fixture::new().await;
    f.server("Living room");
    f.observe_path("http://127.0.0.1:9", "/media/observed.mkv")
        .await;
    let receipt = f
        .engine
        .accept_media_server_callback(
            &f.token,
            Some("Living room".into()),
            deletion_without_path(),
        )
        .await
        .unwrap();
    f.engine
        .db
        .inject_failure(Some(moviepilot_core::db::WriteFailure {
            reject_put: Some(("callback_deleted_paths".into(), None)),
            ..Default::default()
        }));
    let error = f.engine.process_media_server_callbacks().await.unwrap_err();
    assert_eq!(error.code, "database");
    let pending = f
        .engine
        .media_server_callback_receipts(1)
        .unwrap()
        .items
        .remove(0);
    assert_eq!(pending.id, receipt.id);
    assert_eq!(pending.state, CallbackReceiptState::Pending);
    assert!(pending.finished_at.is_none() && pending.error_code.is_none());
    assert!(f
        .engine
        .db
        .get::<Value>("callback_inputs", &receipt.id)
        .unwrap()
        .is_some());
    assert!(events(&f.engine).is_empty());
    f.engine.db.inject_failure(None);
    f.engine.process_media_server_callbacks().await.unwrap();
    f.engine.process_media_server_callbacks().await.unwrap();
    let saved = f
        .engine
        .media_server_callback_receipts(1)
        .unwrap()
        .items
        .remove(0);
    assert_eq!(saved.state, CallbackReceiptState::Processed);
    assert_eq!(saved.events.len(), 1);
    assert_eq!(
        saved.events[0].item_path.as_deref(),
        Some("/media/observed.mkv")
    );
    assert_eq!(events(&f.engine).len(), 1);
    assert!(f
        .engine
        .db
        .get::<Value>("callback_inputs", &receipt.id)
        .unwrap()
        .is_none());
    f.stop().await;
}

#[tokio::test]
async fn processed_callback_reaches_a_real_native_plugin_once_with_its_normalized_payload() {
    let f = Fixture::new().await;
    f.server("Living room");
    let package = f.root.path().join("callback-plugin");
    fs::create_dir(&package).unwrap();
    let source = f.root.path().join("callback_plugin.rs");
    fs::write(&source, r#"
use std::io::{Read, Write};
fn main() {
    let mut input = String::new();
    std::io::stdin().read_to_string(&mut input).unwrap();
    let directory = std::path::PathBuf::from(std::env::var_os("MOVIEPILOT_PLUGIN_DATA_DIR").unwrap());
    let mut file = std::fs::OpenOptions::new().create(true).append(true).open(directory.join("calls.jsonl")).unwrap();
    writeln!(file, "{}", input).unwrap();
    println!("{{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":null}}");
}
"#).unwrap();
    let executable = if cfg!(windows) {
        "callback.exe"
    } else {
        "callback"
    };
    let compiled = std::process::Command::new("rustc")
        .arg(&source)
        .arg("-o")
        .arg(package.join(executable))
        .output()
        .unwrap();
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    fs::write(package.join("manifest.json"), json!({"id":"callback-fixture","name":"Callback fixture","version":"1.0.0","sdk_version":1,"executable":executable,"capabilities":["on.event"],"events":[{"event":"media_server_webhook","method":"on.event"}]}).to_string()).unwrap();
    let preview = f
        .engine
        .preview_plugin(package.to_string_lossy().into())
        .await
        .unwrap();
    let installed = f.engine.install_plugin(&preview.token).await.unwrap();
    f.engine
        .set_plugin_enabled(&installed.id, &installed.revision, true)
        .await
        .unwrap();
    let receipt = f.accept(Some("Living room")).await;
    f.engine.process_media_server_callbacks().await.unwrap();
    f.engine.process_plugin_events().await.unwrap();
    f.engine.process_plugin_events().await.unwrap();
    let history = f
        .engine
        .plugin_event_history(Some(installed.id), 1)
        .unwrap();
    assert_eq!(history.total, 1);
    let delivery = &history.items[0];
    assert_eq!(delivery.state, PluginDeliveryState::Succeeded);
    assert_eq!(delivery.attempts.len(), 1);
    assert_eq!(delivery.event.kind, WorkflowEventKind::MediaServerWebhook);
    assert_eq!(delivery.event.subject_id, receipt.id);
    assert_eq!(delivery.data["event"], "ItemDeleted");
    assert_eq!(delivery.data["media_source"], "themoviedb");
    assert_eq!(delivery.data["media_id"], "123");
    assert_eq!(delivery.data["item_path"], "/media/电影.mkv");
    let calls = fs::read_to_string(
        f.engine
            .root
            .join("plugin-data/callback-fixture/calls.jsonl"),
    )
    .unwrap();
    let calls = calls
        .lines()
        .filter(|line| !line.is_empty())
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0]["params"]["data"], delivery.data);
    assert_eq!(calls[0]["params"]["event"]["kind"], "media_server_webhook");
    f.stop().await;
}

#[tokio::test]
async fn pending_receipt_survives_restart_and_publishes_exactly_one_frozen_plugin_snapshot() {
    let f = Fixture::new().await;
    f.server("Living room");
    let mut value = input();
    value.query.insert("token".into(), f.token.clone());
    value.query.insert("SOURCE".into(), "ignored".into());
    let receipt = f
        .engine
        .accept_media_server_callback(&f.token, Some("Living room".into()), value)
        .await
        .unwrap();
    assert_eq!(receipt.state, CallbackReceiptState::Pending);
    assert!(events(&f.engine).is_empty());
    let raw: Value = f
        .engine
        .db
        .get("callback_inputs", &receipt.id)
        .unwrap()
        .unwrap();
    assert!(!raw.to_string().contains(&f.token));
    assert!(raw["input"]["query"].as_object().unwrap().is_empty());
    f.stop().await;
    let Fixture {
        root,
        vault,
        engine,
        ..
    } = f;
    drop(engine);
    let engine = Engine::with_vault(root.path(), vault).unwrap();
    engine.process_media_server_callbacks().await.unwrap();
    engine.process_media_server_callbacks().await.unwrap();
    let saved = engine
        .media_server_callback_receipts(1)
        .unwrap()
        .items
        .remove(0);
    assert_eq!(saved.id, receipt.id);
    assert_eq!(saved.state, CallbackReceiptState::Processed);
    assert_eq!(saved.events.len(), 1);
    assert_eq!(saved.events[0].event, "ItemDeleted");
    assert_eq!(saved.events[0].server_name.as_deref(), Some("Living room"));
    let snapshots = events(&engine);
    assert_eq!(snapshots.len(), 1);
    assert_eq!(
        snapshots[0],
        serde_json::to_value(&saved.events[0]).unwrap()
    );
    assert!(engine
        .db
        .get::<Value>("callback_inputs", &receipt.id)
        .unwrap()
        .is_none());
    let kind = engine
        .db
        .write(|tx| {
            Ok(tx
                .scan_events_after(0, None, 10)?
                .into_iter()
                .next()
                .map(|(event, _)| event.kind))
        })
        .unwrap()
        .unwrap();
    assert_eq!(kind, WorkflowEventKind::MediaServerWebhook);
}

#[tokio::test]
async fn event_publication_and_receipt_completion_roll_back_together() {
    let f = Fixture::new().await;
    f.server("Living room");
    let receipt = f.accept(Some("Living room")).await;
    f.engine
        .db
        .inject_failure(Some(moviepilot_core::db::WriteFailure {
            reject_put: Some(("callback_receipts".into(), None)),
            ..Default::default()
        }));
    assert!(f.engine.process_media_server_callbacks().await.is_err());
    assert!(events(&f.engine).is_empty());
    assert_eq!(
        f.engine.media_server_callback_receipts(1).unwrap().items[0].state,
        CallbackReceiptState::Pending
    );
    f.engine.db.inject_failure(None);
    f.engine.process_media_server_callbacks().await.unwrap();
    assert_eq!(events(&f.engine).len(), 1);
    assert_eq!(
        f.engine.media_server_callback_receipts(1).unwrap().items[0].id,
        receipt.id
    );
    f.stop().await;
}

#[tokio::test]
async fn queue_limits_preserve_pending_inputs_and_malformed_payloads_are_observable() {
    let f = Fixture::new().await;
    f.server("Living room");
    for _ in 0..128 {
        assert_eq!(f.accept(None).await.state, CallbackReceiptState::Pending);
    }
    assert_eq!(
        f.engine
            .accept_media_server_callback(&f.token, None, input())
            .await
            .unwrap_err()
            .code,
        "callback_queue"
    );
    let malformed = CallbackInput {
        body: Some(json!({"x":"a".repeat(33*1024)})),
        ..Default::default()
    };
    let receipt = f
        .engine
        .accept_media_server_callback(&f.token, None, malformed)
        .await
        .unwrap();
    assert_eq!(receipt.error_code.as_deref(), Some("callback_payload"));
    assert_eq!(
        f.engine.media_server_callback_receipts(1).unwrap().total,
        129
    );
    assert!(f.engine.media_server_callback_receipts(0).is_err());
    assert_eq!(
        f.engine
            .media_server_callback_receipts(7)
            .unwrap()
            .items
            .len(),
        9
    );
    f.stop().await;
}
