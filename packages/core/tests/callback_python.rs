//! Real durable callback delivery into an unchanged-style optional Python handler.
use moviepilot_core::{
    callbacks::CallbackInput, media_server::connections::MediaServerConfig,
    models::PluginDeliveryState, vault::Vault, Engine, Result,
};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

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
fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_dir() {
            copy(&entry.path(), &to.join(entry.file_name()));
        } else {
            std::fs::copy(entry.path(), to.join(entry.file_name())).unwrap();
        }
    }
}

#[tokio::test]
async fn durable_python_callback_delivery_preserves_upstream_model_and_reviews_handler_failure() {
    let python = ["python", "python3"].iter().find_map(|name| {
        let result = std::process::Command::new(name)
            .args(["-I", "-c", "import sys; print(sys.executable)"])
            .output()
            .ok()?;
        result
            .status
            .success()
            .then(|| PathBuf::from(String::from_utf8(result.stdout).unwrap().trim()))
    });
    let Some(python) = python else {
        eprintln!("Optional Python bridge acceptance requires a user-provided Python interpreter.");
        return;
    };
    let root = tempfile::tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(MemoryVault::default())).unwrap();
    let shim = Path::new(env!("CARGO_MANIFEST_DIR")).join("../compat");
    // Exercise normal host discovery, which a test-only override would mask.
    let mut settings = engine.settings().unwrap();
    settings.plugin_python_path = python.to_string_lossy().into_owned();
    engine.save_settings(settings).unwrap();
    let package = root.path().join("source");
    copy(&shim.join("tests/fixtures/webhook_observer"), &package);
    let preview = engine
        .preview_plugin(package.to_string_lossy().into())
        .await
        .unwrap();
    let plugin = engine.install_plugin(&preview.token).await.unwrap();
    engine
        .set_plugin_enabled(&plugin.id, &plugin.revision, true)
        .await
        .unwrap();
    engine
        .save_media_server_connection(
            MediaServerConfig {
                id: String::new(),
                revision: String::new(),
                name: "Jellyfin".into(),
                kind: "jellyfin".into(),
                url: "http://127.0.0.1:9".into(),
                enabled: true,
                sync_enabled: false,
                sync_interval_minutes: 30,
                sync_libraries: vec![],
                scan_paths: None,
            },
            None,
        )
        .unwrap();
    let token = engine.rotate_media_server_callback_token("").await.unwrap();
    let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let mut config = token.status.config;
    config.enabled = true;
    config.port = socket.local_addr().unwrap().port();
    drop(socket);
    engine
        .save_media_server_callbacks(config, None)
        .await
        .unwrap();
    for fail in [false, true] {
        engine.accept_media_server_callback(&token.token, Some("Jellyfin".into()), CallbackInput {
            body: Some(json!({"NotificationType":"ItemDeleted","ItemId":"42","ItemType":"Movie","Name":"电影","Path":"/media/movie.mkv","Provider_tmdb":"123","Fail":fail})),
            ..Default::default()
        }).await.unwrap();
        engine.process_media_server_callbacks().await.unwrap();
        engine.process_plugin_events().await.unwrap();
        let deliveries = engine
            .plugin_event_history(Some("webhook_observer".into()), 1)
            .unwrap();
        assert_eq!(deliveries.total, if fail { 2 } else { 1 });
        assert_eq!(
            deliveries.items[0].state,
            if fail {
                PluginDeliveryState::Review
            } else {
                PluginDeliveryState::Succeeded
            },
            "{:?}",
            deliveries.items[0]
        );
    }
    let saved: Value = engine
        .db
        .get("plugin_data:webhook_observer", "seen")
        .unwrap()
        .unwrap();
    assert_eq!(saved["value"]["event"], "ItemDeleted");
    assert_eq!(saved["value"]["media_source"], "themoviedb");
    assert_eq!(saved["value"]["media_id"], "123");
    assert!(saved["value"].get("tmdb_id").is_none());
    engine.stop_media_server_callbacks().await.unwrap();
    let plugin = engine
        .plugin_catalog()
        .unwrap()
        .into_iter()
        .find(|p| p.id == "webhook_observer")
        .unwrap();
    engine
        .set_plugin_enabled(&plugin.id, &plugin.revision, false)
        .await
        .unwrap();
}
