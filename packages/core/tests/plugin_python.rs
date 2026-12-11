//! End-to-end proof that an unmodified Python plugin runs
//! through the user-supplied interpreter and the session protocol host.
use moviepilot_core::models::PluginConfigurationUpdate;
use moviepilot_core::{vault::Vault, Engine, Result};
use serde_json::json;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};
use tempfile::tempdir;

struct EmptyVault;
impl Vault for EmptyVault {
    fn get(&self, _: &str) -> Result<String> {
        Ok(String::new())
    }
    fn set(&self, _: &str, _: &str) -> Result<()> {
        panic!("Plugin sessions must not write application credentials")
    }
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

fn interpreter() -> Option<PathBuf> {
    for name in ["python", "python3"] {
        let Ok(output) = std::process::Command::new(name)
            .args(["-I", "-c", "import sys;print(sys.executable)"])
            .output()
        else {
            continue;
        };
        if output.status.success() {
            return Some(PathBuf::from(
                String::from_utf8(output.stdout).unwrap().trim(),
            ));
        }
    }
    None
}

#[tokio::test]
async fn python_plugin_runs_through_the_session_host() {
    let Some(python) = interpreter() else {
        eprintln!("Python 3 is not installed; skipping the Python bridge test");
        return;
    };
    let shim = Path::new(env!("CARGO_MANIFEST_DIR")).join("../compat");
    assert!(
        shim.join("bridge/host.py").is_file(),
        "the Python compatibility host is missing"
    );
    std::env::set_var("MOVIEPILOT_PYTHON_SHIM", &shim);
    let root = tempdir().unwrap();
    let package = root.path().join("source");
    copy_dir(&shim.join("tests/fixtures/cloud_notify"), &package);
    let engine = Engine::with_vault(&root.path().join("app"), Arc::new(EmptyVault)).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.plugin_python_path = python.to_string_lossy().into_owned();
    engine.save_settings(settings).unwrap();
    let preview = engine
        .preview_plugin(package.to_string_lossy().into())
        .await
        .unwrap();
    let installed = engine.install_plugin(&preview.token).await.unwrap();
    let enabled = engine
        .set_plugin_enabled(&installed.id, &installed.revision, true)
        .await
        .unwrap();
    assert!(
        enabled.error_code.is_none(),
        "manifest was rejected: {:?}",
        enabled.error_code
    );
    // Persist a native revisioned configuration before the Python hook runs.
    // The compatibility data facade must expose only the plain values mapping
    // and carry the revisions back when a legacy plugin updates its settings.
    let current = engine.plugin_configuration("cloud_notify").await.unwrap();
    let mut values = current.values.clone();
    values.insert("ENABLED".into(), json!(true));
    values.insert("TOKEN".into(), json!("token"));
    engine
        .save_plugin_configuration(PluginConfigurationUpdate {
            plugin_id: current.plugin_id,
            installation_revision: current.installation_revision,
            revision: current.revision,
            values,
            secrets: BTreeMap::new(),
        })
        .await
        .unwrap();
    // A daemon-owned service poll initializes the legacy plugin even when no
    // GUI/CLI client has explicitly called `plugin.init`.
    let worker = tokio::spawn(engine.clone().run_plugin_service_worker());
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(3);
    loop {
        let count: Option<serde_json::Value> = engine
            .db
            .get("plugin_data:cloud_notify", "init_count")
            .unwrap()
            .map(|value: serde_json::Value| value["value"].clone());
        if count == Some(json!(1)) || tokio::time::Instant::now() >= deadline {
            assert_eq!(
                count,
                Some(json!(1)),
                "daemon worker did not initialize plugin"
            );
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    worker.abort();
    let _ = worker.await;
    assert_eq!(
        engine
            .invoke_plugin("cloud_notify", "plugin.state", json!({}))
            .await
            .unwrap(),
        json!(true)
    );
    let form = engine
        .invoke_plugin("cloud_notify", "plugin.form", json!({}))
        .await
        .unwrap();
    assert!(
        form.is_array() || form.is_object(),
        "unexpected form: {form}"
    );
    let commands = engine
        .invoke_plugin("cloud_notify", "plugin.commands", json!({}))
        .await
        .unwrap();
    assert!(commands.is_array(), "unexpected commands: {commands}");
    let services = engine
        .invoke_plugin("cloud_notify", "plugin.services", json!({}))
        .await
        .unwrap();
    assert!(services.is_array(), "unexpected services: {services}");
    let routes = engine
        .invoke_plugin("cloud_notify", "plugin.routes", json!({}))
        .await
        .unwrap();
    assert!(routes.is_array(), "unexpected routes: {routes}");
    let status = engine
        .invoke_plugin(
            "cloud_notify",
            "plugin.call",
            json!({"handle": "CloudNotify.status", "args": [], "kwargs": {}}),
        )
        .await
        .unwrap();
    assert_eq!(status["config"], json!({"ENABLED": true, "TOKEN": "token"}));
    engine
        .invoke_plugin(
            "cloud_notify",
            "plugin.call",
            json!({"handle": "CloudNotify.sync", "args": [], "kwargs": {}}),
        )
        .await
        .unwrap();
    let module = engine
        .invoke_plugin("cloud_notify", "plugin.module", json!({}))
        .await
        .unwrap();
    assert_eq!(module["id"], "cloudnotify");
    let dashboard = engine
        .invoke_plugin(
            "cloud_notify",
            "plugin.dashboard",
            json!({"key": "overview", "kwargs": {"limit": 3}}),
        )
        .await
        .unwrap();
    assert_eq!(dashboard["key"], "overview");
    assert_eq!(dashboard["options"]["limit"], 3);
    // The session stays alive across calls and persists plugin data.
    let stored: Option<serde_json::Value> = engine
        .db
        .get("plugin_data:cloud_notify", "init_count")
        .unwrap()
        .map(|value: serde_json::Value| value["value"].clone());
    assert_eq!(stored, Some(json!(1)));
}
