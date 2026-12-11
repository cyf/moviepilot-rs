//! Declarative forms remain data, while revisions and vault storage
//! are enforced by the shared engine boundary.
use moviepilot_core::{
    plugins::{PluginUiUpdate, PluginUiView},
    vault::Vault,
    Engine, Result,
};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs,
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};
use tempfile::tempdir;

#[derive(Default)]
struct MemoryVault(Mutex<BTreeMap<String, String>>);
impl Vault for MemoryVault {
    fn get(&self, key: &str) -> Result<String> {
        Ok(self.0.lock().unwrap().get(key).cloned().unwrap_or_default())
    }
    fn set(&self, key: &str, value: &str) -> Result<()> {
        self.0.lock().unwrap().insert(key.into(), value.into());
        Ok(())
    }
}
fn interpreter() -> Option<String> {
    ["python", "python3"].into_iter().find_map(|name| {
        let output = std::process::Command::new(name)
            .args(["-I", "-c", "import sys;print(sys.executable)"])
            .output()
            .ok()?;
        output
            .status
            .success()
            .then(|| String::from_utf8(output.stdout).unwrap().trim().to_owned())
    })
}
fn copy_dir(source: &Path, destination: &Path) {
    fs::create_dir_all(destination).unwrap();
    for entry in fs::read_dir(source).unwrap() {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &destination.join(entry.file_name()));
        } else {
            fs::copy(entry.path(), destination.join(entry.file_name())).unwrap();
        }
    }
}
fn update(snapshot: &moviepilot_core::plugins::PluginUiSnapshot) -> PluginUiUpdate {
    PluginUiUpdate {
        plugin_id: snapshot.plugin_id.clone(),
        installation_revision: snapshot.installation_revision.clone(),
        revision: snapshot.revision.clone(),
        schema_revision: snapshot.schema_revision.clone(),
        model: snapshot.model.clone(),
        secrets: BTreeMap::new(),
    }
}

#[tokio::test]
async fn dynamic_python_form_saves_nested_models_vault_secrets_and_self_updates_without_deadlock() {
    let Some(python) = interpreter() else {
        eprintln!("Python unavailable; skipping dynamic form contract test");
        return;
    };
    let shim = Path::new(env!("CARGO_MANIFEST_DIR")).join("../compat");
    std::env::set_var("MOVIEPILOT_PYTHON_SHIM", &shim);
    let root = tempdir().unwrap();
    let package = root.path().join("package");
    copy_dir(&shim.join("tests/fixtures/dynamic_ui"), &package);
    let vault = Arc::new(MemoryVault::default());
    let profile = root.path().join("profile");
    let engine = Engine::with_vault(&profile, vault.clone()).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.plugin_python_path = python;
    engine.save_settings(settings).unwrap();
    let preview = engine
        .preview_plugin(package.to_string_lossy().into())
        .await
        .unwrap();
    let installed = engine.install_plugin(&preview.token).await.unwrap();
    engine
        .set_plugin_enabled(&installed.id, &installed.revision, true)
        .await
        .unwrap();

    // init_plugin performs update_config while the active hook owns a lifecycle
    // read lease. This used to wait forever upgrading that same lease.
    let form = tokio::time::timeout(
        Duration::from_secs(8),
        engine.plugin_ui("dynamic_ui", PluginUiView::Form),
    )
    .await
    .expect("self-save deadlocked")
    .unwrap();
    assert_eq!(form.model["initialized"], true);
    assert_eq!(form.model["nested"]["tags"], json!(["one", "two"]));
    assert_eq!(form.secrets.get("token"), Some(&true));
    assert!(!serde_json::to_string(&form)
        .unwrap()
        .contains("INIT_SECRET_02dd"));
    let initial: Value = engine
        .db
        .get("plugin_configurations", "dynamic_ui")
        .unwrap()
        .unwrap();
    assert!(!initial.to_string().contains("INIT_SECRET_02dd"));
    assert!(vault
        .0
        .lock()
        .unwrap()
        .values()
        .any(|value| value.contains("INIT_SECRET_02dd")));
    assert!(form.unsupported.iter().any(|name| name == "script"));
    assert!(!serde_json::to_string(&form)
        .unwrap()
        .contains("FORM_DEFAULT_SECRET_7db1"));
    let schema: Value = engine
        .db
        .get("plugin_ui_schemas", "dynamic_ui")
        .unwrap()
        .unwrap();
    assert!(!schema.to_string().contains("FORM_DEFAULT_SECRET_7db1"));

    let mut edit = update(&form);
    edit.model["name"] = json!("Changed 中文");
    edit.model["nested"] = json!({"tags":["changed"],"options":{"active":true}});
    edit.secrets
        .insert("token".into(), Some("VAULT_SECRET_b730".into()));
    let stale = edit.clone();
    let saved = engine.save_plugin_ui(edit).await.unwrap();
    assert_eq!(saved.model["name"], "Changed 中文");
    assert_eq!(saved.secrets.get("token"), Some(&true));
    assert!(!serde_json::to_string(&saved)
        .unwrap()
        .contains("VAULT_SECRET_b730"));
    let document: Value = engine
        .db
        .get("plugin_configurations", "dynamic_ui")
        .unwrap()
        .unwrap();
    assert!(!document.to_string().contains("VAULT_SECRET_b730"));
    assert!(vault
        .0
        .lock()
        .unwrap()
        .values()
        .any(|value| value.contains("VAULT_SECRET_b730")));
    assert_eq!(
        engine.save_plugin_ui(stale).await.unwrap_err().code,
        "plugin_configuration_changed"
    );

    let page = engine
        .plugin_ui("dynamic_ui", PluginUiView::Page)
        .await
        .unwrap();
    assert!(page.elements.to_string().contains("A local plugin page"));
    let sidebar = engine.plugin_sidebar_nav("dynamic_ui").await.unwrap();
    assert_eq!(sidebar.len(), 1);
    assert_eq!(sidebar[0].title, "Dynamic UI");
    assert_eq!(sidebar[0].path, "dynamic-ui");
    let metas = engine.plugin_dashboard_meta("dynamic_ui").await.unwrap();
    assert_eq!(
        metas
            .iter()
            .map(|item| item.key.as_str())
            .collect::<Vec<_>>(),
        ["overview", "stats"]
    );
    let dashboard = engine
        .plugin_ui_keyed("dynamic_ui", PluginUiView::Dashboard, "overview")
        .await
        .unwrap();
    assert_eq!(dashboard.view, PluginUiView::Dashboard);
    assert!(dashboard
        .elements
        .to_string()
        .contains("A local plugin dashboard (Overview)"));
    assert_eq!(dashboard.model["title"], "Overview");
    assert_eq!(
        dashboard
            .cols
            .as_ref()
            .map(|cols| (cols.get("cols"), cols.get("md"))),
        Some((Some(&12), Some(&6)))
    );
    assert!(!dashboard.unsupported.iter().any(|v| v == "dashboard:cols"));
    let stats = engine
        .plugin_ui_keyed("dynamic_ui", PluginUiView::Dashboard, "stats")
        .await
        .unwrap();
    assert!(stats
        .elements
        .to_string()
        .contains("A local plugin dashboard (Stats)"));
    engine
        .invoke_plugin("dynamic_ui", "plugin.routes", json!({}))
        .await
        .unwrap();
    let self_saved = tokio::time::timeout(
        Duration::from_secs(8),
        engine.invoke_plugin(
            "dynamic_ui",
            "plugin.call",
            json!({"handle":"DynamicUi.save","args":[],"kwargs":{}}),
        ),
    )
    .await
    .expect("hook self-save deadlocked")
    .unwrap();
    assert_eq!(self_saved["name"], "Self saved");
    assert_eq!(self_saved["token"], "VAULT_SECRET_b730");
    let current = engine
        .plugin_catalog()
        .unwrap()
        .into_iter()
        .find(|plugin| plugin.id == "dynamic_ui")
        .unwrap();
    let disabled = engine
        .set_plugin_enabled("dynamic_ui", &current.revision, false)
        .await
        .unwrap();
    engine
        .set_plugin_enabled("dynamic_ui", &disabled.revision, true)
        .await
        .unwrap();
    drop(engine);
    let restarted = Engine::with_vault(&profile, vault).unwrap();
    let restored = restarted
        .plugin_ui("dynamic_ui", PluginUiView::Form)
        .await
        .unwrap();
    assert_eq!(restored.model["name"], "Self saved");
    assert_eq!(restored.model["nested"]["tags"], json!(["changed"]));
    assert_eq!(restored.secrets.get("token"), Some(&true));
    let mut invalid = update(&restored);
    invalid.model["enabled"] = json!("not a boolean");
    assert_eq!(
        restarted.save_plugin_ui(invalid).await.unwrap_err().code,
        "plugin_ui"
    );
    let mut invalid = update(&restored);
    invalid.schema_revision = "old schema".into();
    assert_eq!(
        restarted.save_plugin_ui(invalid).await.unwrap_err().code,
        "plugin_configuration_changed"
    );
    let mut invalid = update(&restored);
    invalid.installation_revision = "old installation".into();
    assert_eq!(
        restarted.save_plugin_ui(invalid).await.unwrap_err().code,
        "plugin_configuration_changed"
    );
    let mut invalid = update(&restored);
    invalid.model["token"] = json!("accidentally public");
    assert_eq!(
        restarted.save_plugin_ui(invalid).await.unwrap_err().code,
        "plugin_ui"
    );
    restarted
        .invoke_plugin(
            "dynamic_ui",
            "plugin.init",
            json!({"config":{"mode":"html"}}),
        )
        .await
        .unwrap();
    let unsupported = restarted
        .plugin_ui("dynamic_ui", PluginUiView::Form)
        .await
        .unwrap();
    assert_eq!(unsupported.render_mode, "html");
    assert!(unsupported
        .unsupported
        .iter()
        .any(|item| item == "render_mode:html"));
    assert_eq!(
        restarted
            .save_plugin_ui(update(&unsupported))
            .await
            .unwrap_err()
            .code,
        "plugin_ui"
    );
    let before_race: Value = restarted
        .db
        .get("plugin_ui_schemas", "dynamic_ui")
        .unwrap()
        .unwrap();
    restarted
        .invoke_plugin(
            "dynamic_ui",
            "plugin.init",
            json!({"config":{"mutate_render":true}}),
        )
        .await
        .unwrap();
    assert_eq!(
        restarted
            .plugin_ui("dynamic_ui", PluginUiView::Form)
            .await
            .unwrap_err()
            .code,
        "plugin_configuration_changed"
    );
    let after_race: Value = restarted
        .db
        .get("plugin_ui_schemas", "dynamic_ui")
        .unwrap()
        .unwrap();
    assert_eq!(
        before_race, after_race,
        "a stale form must not replace the saved schema"
    );
    restarted
        .invoke_plugin(
            "dynamic_ui",
            "plugin.init",
            json!({"config":{"oversized":true}}),
        )
        .await
        .unwrap();
    assert_eq!(
        restarted
            .plugin_ui("dynamic_ui", PluginUiView::Form)
            .await
            .unwrap_err()
            .code,
        "plugin_ui"
    );
    let latest = restarted
        .plugin_catalog()
        .unwrap()
        .into_iter()
        .find(|plugin| plugin.id == "dynamic_ui")
        .unwrap();
    restarted
        .set_plugin_enabled("dynamic_ui", &latest.revision, false)
        .await
        .unwrap();
}
