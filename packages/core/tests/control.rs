use moviepilot_core::{
    control::{self, Client, RuntimeLease},
    models::{
        NotificationChannel, NotificationChannelConfig, NotificationChannelKind,
        NotificationDelivery, NotificationDeliveryState,
    },
    vault::Vault,
    AppError, Engine, Result,
};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tempfile::TempDir;

struct NoVault;
impl Vault for NoVault {
    fn get(&self, _: &str) -> Result<String> {
        Err(AppError::new(
            "credentials",
            "Fixture credential unavailable",
        ))
    }
    fn set(&self, _: &str, _: &str) -> Result<()> {
        Ok(())
    }
}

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
            .ok_or_else(|| AppError::new("credentials", "Fixture credential unavailable"))
    }
    fn set(&self, key: &str, value: &str) -> Result<()> {
        if self.fail.load(Ordering::Relaxed) {
            return Err(AppError::new(
                "credential_store",
                "Fixture credential store is unavailable",
            ));
        }
        let mut values = self.values.lock().unwrap();
        if value.is_empty() {
            values.remove(key);
        } else {
            values.insert(key.into(), value.into());
        }
        Ok(())
    }
}

struct Fixture {
    root: TempDir,
    lease: RuntimeLease,
    engine: Arc<Engine>,
    server: Option<control::ControlServer>,
}

impl Fixture {
    async fn new() -> Self {
        Self::with_vault(Arc::new(NoVault)).await
    }

    async fn with_vault(vault: Arc<dyn Vault>) -> Self {
        let root = tempfile::tempdir().unwrap();
        let lease = RuntimeLease::acquire(root.path()).unwrap();
        let engine = Engine::with_vault(root.path(), vault).unwrap();
        let server = control::start(engine.clone(), &lease).await.unwrap();
        Self {
            root,
            lease,
            engine,
            server: Some(server),
        }
    }

    fn discovery(&self) -> PathBuf {
        self.root.path().join("run/control.json")
    }
}

#[tokio::test]
async fn daemon_setup_allows_only_local_status_and_initialization_until_ready() {
    use moviepilot_core::accounts::Role;

    let root = tempfile::tempdir().unwrap();
    let lease = RuntimeLease::acquire(root.path()).unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(NoVault)).unwrap();
    let server = control::start_daemon(engine.clone(), &lease).await.unwrap();
    let client = Client::connect(root.path()).unwrap();
    let initial_status = client.status().await.unwrap();
    assert_eq!(initial_status.state, "setup_required");
    let request = json!({"type": "get_settings"});
    assert_eq!(
        client.execute(&request).await.unwrap_err().code,
        "setup_required"
    );
    assert_eq!(
        client.events(None, 0).await.unwrap_err().code,
        "setup_required"
    );
    assert_eq!(
        client.next_desktop_notification().await.unwrap_err().code,
        "setup_required"
    );
    assert_eq!(client.stop(true).await.unwrap_err().code, "setup_required");
    let password = uuid::Uuid::new_v4().simple().to_string();
    let short_password = &password[..7];
    assert_eq!(
        client
            .initialize("owner".into(), short_password.into())
            .await
            .unwrap_err()
            .code,
        "password_invalid"
    );
    let (result, ()) = tokio::join!(
        client.initialize("owner".into(), password.as_str().into()),
        async {
            server.initialized().await;
            assert_eq!(client.status().await.unwrap().state, "starting");
            server.mark_ready();
        }
    );
    let account = result.unwrap();
    assert_eq!(account.role, Role::SuperAdmin);
    let status = client.status().await.unwrap();
    assert_eq!(status.state, "running");
    assert_eq!(status.instance, initial_status.instance);
    assert!(client.execute(&request).await.is_ok());
    assert_eq!(
        client
            .initialize("second".into(), password.as_str().into())
            .await
            .unwrap_err()
            .code,
        "already_initialized"
    );
    server.shutdown().await;
    drop(engine);

    let engine = Engine::with_vault(root.path(), Arc::new(NoVault)).unwrap();
    let server = control::start_daemon(engine, &lease).await.unwrap();
    server.initialized().await;
    let restarted = Client::connect(root.path()).unwrap();
    assert_eq!(restarted.status().await.unwrap().state, "starting");
    server.mark_ready();
    assert!(restarted.execute(&request).await.is_ok());
    server.shutdown().await;
}

#[tokio::test]
async fn desktop_deliveries_take_the_result_reported_over_local_control() {
    let fixture = Fixture::new().await;
    let engine = &fixture.engine;
    let client = Client::connect(fixture.root.path()).unwrap();
    let channel = NotificationChannel {
        config: NotificationChannelConfig {
            id: "desktop".into(),
            name: "Desktop".into(),
            kind: NotificationChannelKind::Desktop,
            endpoint: String::new(),
            target: String::new(),
            enabled: true,
            levels: vec!["info".into()],
            timeout_seconds: 5,
            feishu_recipient_type: Default::default(),
        },
        revision: "fixture".into(),
        credential_saved: false,
    };
    engine
        .db
        .put("notification_channels", "desktop", &channel)
        .unwrap();
    for (accepted, expected) in [
        (true, NotificationDeliveryState::Sent),
        (false, NotificationDeliveryState::Failed),
    ] {
        let delivery = engine.test_notification_channel("desktop").unwrap();
        assert_eq!(delivery.state, NotificationDeliveryState::Pending);
        let present = async {
            let notification = client.next_desktop_notification().await.unwrap().unwrap();
            assert!(!notification.body.is_empty());
            assert_eq!(
                client
                    .confirm_desktop_notification("unrelated".into(), true)
                    .await
                    .unwrap_err()
                    .code,
                "notification_desktop_expired"
            );
            client
                .confirm_desktop_notification(notification.id, accepted)
                .await
                .unwrap();
        };
        let processed = engine.process_notification_queue();
        let (count, ()) = tokio::join!(processed, present);
        assert_eq!(count.unwrap(), 1);
        let status = engine
            .db
            .get::<NotificationDelivery>("notification_deliveries", &delivery.id)
            .unwrap()
            .unwrap();
        assert_eq!(status.state, expected);
    }

    let delivery = engine.test_notification_channel("desktop").unwrap();
    assert_eq!(engine.process_notification_queue().await.unwrap(), 1);
    let status = engine
        .db
        .get::<NotificationDelivery>("notification_deliveries", &delivery.id)
        .unwrap()
        .unwrap();
    assert_eq!(status.state, NotificationDeliveryState::Failed);
    assert_eq!(status.error_code.as_deref(), Some("notification_desktop"));
    assert!(engine
        .notifications()
        .unwrap()
        .iter()
        .any(|notification| notification.id == delivery.notification_id));
}

#[tokio::test]
async fn control_credential_updates_refresh_indicators_with_safe_events_only_after_publication() {
    let vault = Arc::new(MemoryVault::default());
    let fixture = Fixture::with_vault(vault.clone()).await;
    let client = Client::connect(fixture.root.path()).unwrap();
    let mut events = fixture.engine.events();
    let start = client.events(None, 0).await.unwrap();
    assert_eq!(
        client
            .execute(&json!({"type":"secret_status"}))
            .await
            .unwrap()["tmdb_token"],
        false
    );
    let value = "private-control-credential-value";
    assert_eq!(
        client
            .execute(&json!({"type":"set_secret","args":{"key":"tmdb_token","value":value}}))
            .await
            .unwrap(),
        Value::Null
    );
    assert_eq!(vault.get("tmdb_token").unwrap(), value);
    assert_eq!(
        client
            .execute(&json!({"type":"secret_status"}))
            .await
            .unwrap()["tmdb_token"],
        true
    );
    let event = tokio::time::timeout(Duration::from_secs(1), events.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        serde_json::to_value(event).unwrap(),
        json!({"topic":"settings","message":"Credentials updated"})
    );
    let page = client.events(Some(&start.cursor), 1).await.unwrap();
    assert!(!page.reset);
    assert_eq!(page.events.len(), 1);
    let published = serde_json::to_string(&page.events).unwrap();
    assert!(!published.contains("tmdb_token"));
    assert!(!published.contains(value));
    vault.fail.store(true, Ordering::Relaxed);
    let error=client.execute(&json!({"type":"set_secret","args":{"key":"tmdb_token","value":"rejected-private-value"}})).await.unwrap_err();
    assert_eq!(error.code, "credential_store");
    assert_eq!(error.message, "Fixture credential store is unavailable");
    assert_eq!(vault.get("tmdb_token").unwrap(), value);
    assert_eq!(
        client
            .execute(&json!({"type":"secret_status"}))
            .await
            .unwrap()["tmdb_token"],
        true
    );
    assert!(matches!(
        events.try_recv(),
        Err(tokio::sync::broadcast::error::TryRecvError::Empty)
    ));
    assert!(client
        .events(Some(&page.cursor), 0)
        .await
        .unwrap()
        .events
        .is_empty());
    vault.fail.store(false, Ordering::Relaxed);
    client
        .execute(&json!({"type":"set_secret","args":{"key":"tmdb_token","value":""}}))
        .await
        .unwrap();
    assert_eq!(
        client
            .execute(&json!({"type":"secret_status"}))
            .await
            .unwrap()["tmdb_token"],
        false
    );
    let cleared = tokio::time::timeout(Duration::from_secs(1), events.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        serde_json::to_value(cleared).unwrap(),
        json!({"topic":"settings","message":"Credentials updated"})
    );
    assert!(matches!(
        events.try_recv(),
        Err(tokio::sync::broadcast::error::TryRecvError::Empty)
    ));
}

#[tokio::test]
async fn control_calls_the_same_engine_and_preserves_validation_errors() {
    let fixture = Fixture::new().await;
    let client = Client::connect(fixture.root.path()).unwrap();
    let settings = client
        .execute(&json!({"type":"get_settings"}))
        .await
        .unwrap();
    assert_eq!(
        settings,
        serde_json::to_value(fixture.engine.settings().unwrap()).unwrap()
    );
    let mut settings = fixture.engine.settings().unwrap();
    settings.language = "zh-Hans".into();
    client
        .execute(&json!({"type":"save_settings","args":{"settings":settings}}))
        .await
        .unwrap();
    assert_eq!(fixture.engine.settings().unwrap().language, "zh-Hans");
    assert_eq!(
        client
            .execute(&json!({"type":"music_recording_subscriptions"}))
            .await
            .unwrap(),
        json!([])
    );
    assert_eq!(
        client
            .execute(&json!({"type":"get_settings","args":{"surprise":true}}))
            .await
            .unwrap_err()
            .code,
        "operation_arguments"
    );
    assert_eq!(client.execute(&json!({"type":"delete_music_subscription","args":{"id":"missing","expected_revision":"missing"}})).await.unwrap_err().code, "music_subscription_changed");
    assert_eq!(
        client
            .execute(&json!({"type":"unknown"}))
            .await
            .unwrap_err()
            .code,
        "operation_unknown"
    );
    assert_eq!(
        client
            .execute(&json!({"type":"get_settings","other":"ignored"}))
            .await
            .unwrap_err()
            .code,
        "control_arguments"
    );
}

#[tokio::test]
async fn control_rpc_uses_discovery_without_publishing_a_bearer_token() {
    let fixture = Fixture::new().await;
    let client = Client::connect(fixture.root.path()).unwrap();
    assert!(client
        .execute(&json!({"type":"get_settings"}))
        .await
        .is_ok());

    let mut discovery: Value =
        serde_json::from_slice(&std::fs::read(fixture.discovery()).unwrap()).unwrap();
    assert!(discovery.get("token").is_none());
    discovery["token"] = json!("invalid");
    std::fs::write(fixture.discovery(), serde_json::to_vec(&discovery).unwrap()).unwrap();
    assert_eq!(
        Client::connect(fixture.root.path()).err().unwrap().code,
        "engine_unavailable"
    );
}

#[tokio::test]
async fn control_rpc_bounds_commands_and_rejects_malformed_values_without_echoing_credentials() {
    let fixture = Fixture::new().await;
    let client = Client::connect(fixture.root.path()).unwrap();
    let oversized = json!({
        "type": "save_settings",
        "args": {"settings": {"padding": "x".repeat(control::MAX_REQUEST_BYTES)}}
    });
    assert_eq!(
        client.execute(&oversized).await.unwrap_err().code,
        "control_input_limit"
    );
    for command in [
        json!(["bad-secret"]),
        json!({"type":5}),
        json!({"type":"save_settings","args":{"secret":"hidden"}}),
        json!({"type":"get_settings","other":"ignored"}),
    ] {
        let error = client.execute(&command).await.unwrap_err();
        assert!(!error.message.contains("hidden"));
        assert!(!error.message.contains("bad-secret"));
    }
}

#[tokio::test]
async fn runtime_lease_stops_a_second_owner_before_recovery_and_survives_listener_lifetime() {
    let mut fixture = Fixture::new().await;
    assert_eq!(
        RuntimeLease::acquire(fixture.root.path())
            .err()
            .unwrap()
            .code,
        "engine_running"
    );
    assert_eq!(
        control::start(fixture.engine.clone(), &fixture.lease)
            .await
            .err()
            .unwrap()
            .code,
        "control_running"
    );
    let other = tempfile::tempdir().unwrap();
    let other_lease = RuntimeLease::acquire(other.path()).unwrap();
    assert_eq!(
        control::start(fixture.engine.clone(), &other_lease)
            .await
            .err()
            .unwrap()
            .code,
        "control_profile"
    );
    let old_name = serde_json::from_slice::<Value>(&std::fs::read(fixture.discovery()).unwrap())
        .unwrap()["name"]
        .as_str()
        .unwrap()
        .to_owned();
    let client = Client::connect(fixture.root.path()).unwrap();
    fixture.server.take().unwrap().shutdown().await;
    assert!(!fixture.discovery().exists());
    assert_eq!(
        client
            .execute(&json!({"type":"get_settings"}))
            .await
            .unwrap_err()
            .code,
        "engine_unavailable"
    );
    assert_eq!(
        RuntimeLease::acquire(fixture.root.path())
            .err()
            .unwrap()
            .code,
        "engine_running"
    );
    let restarted = control::start(fixture.engine.clone(), &fixture.lease)
        .await
        .unwrap();
    let discovery: Value =
        serde_json::from_slice(&std::fs::read(fixture.discovery()).unwrap()).unwrap();
    assert_ne!(discovery["name"].as_str().unwrap(), old_name);
    drop(restarted);
    assert!(!fixture.discovery().exists());
    assert_eq!(
        Client::connect(fixture.root.path()).err().unwrap().code,
        "engine_unavailable"
    );
}

#[test]
fn missing_or_forged_discovery_never_opens_an_engine_database() {
    let root = tempfile::tempdir().unwrap();
    assert_eq!(
        Client::connect(root.path()).err().unwrap().code,
        "engine_unavailable"
    );
    assert!(!root.path().join("moviepilot.db").exists());
    std::fs::create_dir(root.path().join("run")).unwrap();
    std::fs::write(
        root.path().join("run/control.json"),
        r#"{"version":2,"name":"moviepilot-forged","port":1234,"token":"invalid"}"#,
    )
    .unwrap();
    assert_eq!(
        Client::connect(root.path()).err().unwrap().code,
        "engine_unavailable"
    );
    assert!(!root.path().join("moviepilot.db").exists());
}

#[tokio::test]
async fn daemon_status_stop_confirmation_and_shutdown_state_share_local_authentication() {
    let fixture = Fixture::new().await;
    let client = Client::connect(fixture.root.path()).unwrap();
    let status = client.status().await.unwrap();
    assert_eq!(status.state, "running");
    assert_eq!(status.pid, std::process::id());
    assert_eq!(status.version, env!("CARGO_PKG_VERSION"));
    assert!(uuid::Uuid::parse_str(&status.instance).is_ok());
    assert_eq!(
        client.stop(false).await.unwrap_err().code,
        "daemon_confirmation"
    );
    assert!(tokio::time::timeout(
        Duration::from_millis(25),
        fixture.server.as_ref().unwrap().stop_requested()
    )
    .await
    .is_err());
    assert_eq!(client.stop(true).await.unwrap().state, "stopping");
    tokio::time::timeout(
        Duration::from_secs(1),
        fixture.server.as_ref().unwrap().stop_requested(),
    )
    .await
    .unwrap();
    assert_eq!(client.status().await.unwrap().state, "stopping");
    assert_eq!(
        client
            .execute(&json!({"type":"get_settings"}))
            .await
            .unwrap_err()
            .code,
        "control_stopped"
    );
}

#[tokio::test]
async fn daemon_events_long_poll_exact_engine_messages_and_reset_after_loss_or_restart() {
    let mut fixture = Fixture::new().await;
    let client = Client::connect(fixture.root.path()).unwrap();
    let initial = client.events(None, 0).await.unwrap();
    assert!(initial.reset);
    assert!(initial.events.is_empty());
    assert_eq!(initial.instance, client.status().await.unwrap().instance);
    let poll = {
        let client = client.clone();
        let cursor = initial.cursor.clone();
        tokio::spawn(async move { client.events(Some(&cursor), 25).await })
    };
    tokio::task::yield_now().await;
    fixture.engine.emit("settings", "Exact fixture event");
    let page = tokio::time::timeout(Duration::from_secs(2), poll)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(!page.reset);
    assert_eq!(page.events.len(), 1);
    assert_eq!(page.events[0].topic, "settings");
    assert_eq!(page.events[0].message, "Exact fixture event");
    let empty = client.events(Some(&page.cursor), 0).await.unwrap();
    assert!(!empty.reset);
    assert!(empty.events.is_empty());
    assert_eq!(
        client.events(None, 26).await.unwrap_err().code,
        "daemon_arguments"
    );
    assert!(client.events(Some("malformed"), 0).await.unwrap().reset);
    // The current-thread test emits more than the engine broadcast queue can
    // retain before allowing the collector to run. Its revision must reset.
    for _ in 0..1024 {
        fixture.engine.emit("fixture", "overflow");
    }
    tokio::task::yield_now().await;
    assert!(client.events(Some(&page.cursor), 0).await.unwrap().reset);
    fixture.server.take().unwrap().shutdown().await;
    let restarted = control::start(fixture.engine.clone(), &fixture.lease)
        .await
        .unwrap();
    let fresh = Client::connect(fixture.root.path()).unwrap();
    let restarted_page = fresh.events(Some(&page.cursor), 0).await.unwrap();
    assert!(restarted_page.reset);
    assert_ne!(restarted_page.instance, initial.instance);
    assert_eq!(client.status().await.unwrap_err().code, "engine_changed");
    drop(restarted);
}

#[tokio::test]
async fn shutdown_drains_the_stop_reply_before_exiting() {
    let mut fixture = Fixture::new().await;
    let client = Client::connect(fixture.root.path()).unwrap();
    let server = fixture.server.take().unwrap();
    let shutdown = async {
        server.stop_requested().await;
        server.shutdown().await;
    };
    tokio::pin!(shutdown);
    let reply = tokio::select! {
        result = client.stop(true) => result.unwrap(),
        () = &mut shutdown => panic!("Daemon exited before the stop reply"),
    };
    assert_eq!(reply.state, "stopping");
    assert!(
        tokio::time::timeout(Duration::from_millis(50), &mut shutdown)
            .await
            .is_err()
    );
    drop(client);
    tokio::time::timeout(Duration::from_millis(750), shutdown)
        .await
        .unwrap();
}

#[tokio::test]
async fn daemon_stop_wakes_waiting_event_clients_without_taking_command_slots() {
    let fixture = Fixture::new().await;
    let client = Client::connect(fixture.root.path()).unwrap();
    let page = client.events(None, 0).await.unwrap();
    let polls: Vec<_> = (0..8)
        .map(|_| {
            let client = client.clone();
            let cursor = page.cursor.clone();
            tokio::spawn(async move { client.events(Some(&cursor), 25).await })
        })
        .collect();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    loop {
        match client.events(Some(&page.cursor), 0).await {
            Err(error) if error.code == "control_busy" => break,
            Ok(_) if tokio::time::Instant::now() < deadline => tokio::task::yield_now().await,
            result => panic!("Event polls did not fill their independent bounded gate: {result:?}"),
        }
    }
    assert!(client.execute(&json!({"type":"dashboard"})).await.is_ok());
    client.stop(true).await.unwrap();
    for poll in polls {
        let page = tokio::time::timeout(Duration::from_secs(2), poll)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(page.events.is_empty());
    }
}

#[tokio::test]
async fn daemon_event_pages_preserve_order_and_signal_when_a_cursor_falls_out_of_retention() {
    let fixture = Fixture::new().await;
    let client = Client::connect(fixture.root.path()).unwrap();
    let start = client.events(None, 0).await.unwrap();
    for index in 0..300 {
        fixture.engine.emit("fixture", &index.to_string());
        if index % 32 == 0 {
            tokio::task::yield_now().await;
        }
    }
    let mut cursor = start.cursor.clone();
    let mut received = Vec::new();
    loop {
        let page = client.events(Some(&cursor), 0).await.unwrap();
        assert!(!page.reset);
        assert!(page.events.len() <= 128);
        cursor = page.cursor;
        if page.events.is_empty() {
            break;
        }
        received.extend(page.events.into_iter().map(|event| event.message));
    }
    assert_eq!(
        received,
        (0..300).map(|index| index.to_string()).collect::<Vec<_>>()
    );
    for index in 300..800 {
        fixture.engine.emit("fixture", &index.to_string());
        if index % 32 == 0 {
            tokio::task::yield_now().await;
        }
    }
    assert!(client.events(Some(&start.cursor), 0).await.unwrap().reset);
}

#[tokio::test]
async fn stale_discovery_is_not_used_after_its_runtime_lease_has_been_released() {
    let root = tempfile::tempdir().unwrap();
    let lease = RuntimeLease::acquire(root.path()).unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(NoVault)).unwrap();
    let server = control::start(engine.clone(), &lease).await.unwrap();
    let discovery = root.path().join("run/control.json");
    let saved = root.path().join("run/stale.json");
    std::fs::copy(&discovery, &saved).unwrap();
    server.shutdown().await;
    drop(engine);
    drop(lease);
    std::fs::rename(saved, discovery).unwrap();
    assert_eq!(
        Client::connect(root.path()).err().unwrap().code,
        "engine_unavailable"
    );
}

#[tokio::test]
async fn draining_rpc_connections_keep_profile_ownership_until_they_finish() {
    let Fixture {
        root,
        lease,
        engine,
        mut server,
        ..
    } = Fixture::new().await;
    let client = Client::connect(root.path()).unwrap();
    let page = client.events(None, 0).await.unwrap();
    let poll = {
        let client = client.clone();
        tokio::spawn(async move { client.events(Some(&page.cursor), 25).await })
    };
    tokio::task::yield_now().await;
    drop(engine);
    drop(lease);
    server.take().unwrap().shutdown().await;
    assert_eq!(
        RuntimeLease::acquire(root.path()).err().unwrap().code,
        "engine_running"
    );
    let page = tokio::time::timeout(Duration::from_secs(2), poll)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(page.events.is_empty());
    drop(client);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    let next_owner = loop {
        if let Ok(owner) = RuntimeLease::acquire(root.path()) {
            break owner;
        }
        assert!(tokio::time::Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(10)).await;
    };
    drop(next_owner);
}

#[cfg(unix)]
#[tokio::test]
async fn unix_discovery_and_runtime_directory_are_private_and_links_are_rejected() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let fixture = Fixture::new().await;
    assert_eq!(
        std::fs::metadata(fixture.discovery())
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    assert_eq!(
        std::fs::metadata(fixture.root.path().join("run"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    std::fs::set_permissions(fixture.discovery(), std::fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(
        Client::connect(fixture.root.path()).err().unwrap().code,
        "engine_unavailable"
    );
    let other = tempfile::tempdir().unwrap();
    symlink(fixture.root.path().join("run"), other.path().join("run")).unwrap();
    assert_eq!(
        RuntimeLease::acquire(other.path()).err().unwrap().code,
        "control_permissions"
    );
}
