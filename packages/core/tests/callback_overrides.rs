//! Plugin webhook_parser overrides and optional body-dedup for media-server callbacks.
use moviepilot_core::{
    callbacks::{CallbackConfig, CallbackInput, CallbackReceiptState, WEBHOOK_PARSER_CAPABILITY},
    media_server::connections::MediaServerConfig,
    vault::Vault,
    AppError, Engine, Result,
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
    engine: Arc<Engine>,
    token: String,
}

impl Fixture {
    async fn new() -> Self {
        let root = tempdir().unwrap();
        let vault = Arc::new(MemoryVault::default());
        let engine = Engine::with_vault(root.path(), vault).unwrap();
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
            engine,
            token: token.token,
        }
    }

    fn server(&self, name: &str) {
        self.engine
            .save_media_server_connection(
                MediaServerConfig {
                    id: String::new(),
                    revision: String::new(),
                    name: name.into(),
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
    }

    async fn enable_body_dedup(&self) {
        let mut config = self.engine.media_server_callbacks().unwrap().config;
        config.body_dedup = true;
        self.engine
            .save_media_server_callbacks(config, None)
            .await
            .unwrap();
    }

    async fn install_parser_plugin(&self, returns_null: bool) {
        let package = self.root.path().join("parser-plugin");
        fs::create_dir(&package).unwrap();
        let source = self.root.path().join("parser_plugin.rs");
        let source_code = if returns_null {
            r#"
use std::io::{Read, Write};
fn main() {
    let mut input = String::new();
    std::io::stdin().read_to_string(&mut input).unwrap();
    println!("{{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":null}}");
}
"#
        } else {
            r#"
use std::io::{Read, Write};
fn main() {
    let mut input = String::new();
    std::io::stdin().read_to_string(&mut input).unwrap();
    assert!(input.contains("webhook_parser"));
    println!("{{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{{\"event\":\"plugin.playback\",\"channel\":\"plugin\",\"server_name\":\"Override\",\"item_type\":\"MOV\",\"item_name\":\"Plugin Arrival\",\"item_id\":\"plugin-42\",\"media_source\":\"themoviedb\",\"media_id\":\"329865\",\"json_object\":{{\"source\":\"plugin\"}}}}}}");
}
"#
        };
        fs::write(&source, source_code).unwrap();
        let executable = if cfg!(windows) {
            "parser.exe"
        } else {
            "parser"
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
        fs::write(
            package.join("manifest.json"),
            json!({
                "id":"parser-fixture",
                "name":"Parser fixture",
                "version":"1.0.0",
                "sdk_version":1,
                "executable":executable,
                "capabilities":[WEBHOOK_PARSER_CAPABILITY],
                "order":1
            })
            .to_string(),
        )
        .unwrap();
        let preview = self
            .engine
            .preview_plugin(package.to_string_lossy().into())
            .await
            .unwrap();
        let installed = self.engine.install_plugin(&preview.token).await.unwrap();
        self.engine
            .set_plugin_enabled(&installed.id, &installed.revision, true)
            .await
            .unwrap();
    }

    fn jellyfin_input() -> CallbackInput {
        CallbackInput {
            query: Default::default(),
            form: Default::default(),
            body: Some(json!({
                "NotificationType":"PlaybackStop",
                "ItemId":"movie-copy",
                "ItemType":"Movie",
                "Name":"Arrival",
                "Year":2016,
                "Provider_tmdb":"329865"
            })),
        }
    }
}

#[tokio::test]
async fn plugin_webhook_parser_overrides_built_in_normalization() {
    let f = Fixture::new().await;
    f.server("Living room");
    f.install_parser_plugin(false).await;
    let receipt = f
        .engine
        .accept_media_server_callback(
            &f.token,
            Some("Living room".into()),
            Fixture::jellyfin_input(),
        )
        .await
        .unwrap();
    f.engine.process_media_server_callbacks().await.unwrap();
    let saved = f
        .engine
        .media_server_callback_receipts(1)
        .unwrap()
        .items
        .into_iter()
        .find(|item| item.id == receipt.id)
        .unwrap();
    assert_eq!(saved.state, CallbackReceiptState::Processed);
    assert_eq!(saved.events.len(), 1);
    assert_eq!(saved.events[0].event, "plugin.playback");
    assert_eq!(saved.events[0].channel, "plugin");
    assert_eq!(saved.events[0].item_name.as_deref(), Some("Plugin Arrival"));
    assert_eq!(saved.events[0].media_id.as_deref(), Some("329865"));
}

#[tokio::test]
async fn null_plugin_parser_falls_through_to_built_in_jellyfin() {
    let f = Fixture::new().await;
    f.server("Living room");
    f.install_parser_plugin(true).await;
    let receipt = f
        .engine
        .accept_media_server_callback(
            &f.token,
            Some("Living room".into()),
            Fixture::jellyfin_input(),
        )
        .await
        .unwrap();
    f.engine.process_media_server_callbacks().await.unwrap();
    let saved = f
        .engine
        .media_server_callback_receipts(1)
        .unwrap()
        .items
        .into_iter()
        .find(|item| item.id == receipt.id)
        .unwrap();
    assert_eq!(saved.state, CallbackReceiptState::Processed);
    assert_eq!(saved.events[0].event, "PlaybackStop");
    assert_eq!(saved.events[0].channel, "jellyfin");
}

#[tokio::test]
async fn optional_body_dedup_reuses_the_prior_receipt_for_identical_payloads() {
    let f = Fixture::new().await;
    f.server("Living room");
    f.enable_body_dedup().await;
    let first = f
        .engine
        .accept_media_server_callback(
            &f.token,
            Some("Living room".into()),
            Fixture::jellyfin_input(),
        )
        .await
        .unwrap();
    let second = f
        .engine
        .accept_media_server_callback(
            &f.token,
            Some("Living room".into()),
            Fixture::jellyfin_input(),
        )
        .await
        .unwrap();
    assert_eq!(first.id, second.id);
    assert_eq!(f.engine.media_server_callback_receipts(1).unwrap().total, 1);
    let mut altered = Fixture::jellyfin_input();
    altered.body.as_mut().unwrap()["Name"] = json!("Different");
    let third = f
        .engine
        .accept_media_server_callback(&f.token, Some("Living room".into()), altered)
        .await
        .unwrap();
    assert_ne!(third.id, first.id);
    assert_eq!(f.engine.media_server_callback_receipts(1).unwrap().total, 2);
}

#[tokio::test]
async fn body_dedup_stays_off_by_default() {
    let f = Fixture::new().await;
    f.server("Living room");
    assert!(!f.engine.media_server_callbacks().unwrap().config.body_dedup);
    let first = f
        .engine
        .accept_media_server_callback(
            &f.token,
            Some("Living room".into()),
            Fixture::jellyfin_input(),
        )
        .await
        .unwrap();
    let second = f
        .engine
        .accept_media_server_callback(
            &f.token,
            Some("Living room".into()),
            Fixture::jellyfin_input(),
        )
        .await
        .unwrap();
    assert_ne!(first.id, second.id);
    assert_eq!(f.engine.media_server_callback_receipts(1).unwrap().total, 2);
}

#[tokio::test]
async fn defaults_expose_body_dedup_disabled() {
    assert!(!CallbackConfig::default().body_dedup);
    let _ = AppError::new("ok", "ok");
    let _ = Value::Null;
}
