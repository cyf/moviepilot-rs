use moviepilot_core::{
    messaging::{TelegramAllowedPair, TelegramConfig},
    models::{
        FeishuRecipientType, NotificationChannel, NotificationChannelConfig,
        NotificationChannelKind, NotificationCredential,
    },
    vault::Vault,
    AppError, Engine, Result,
};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tempfile::{tempdir, TempDir};
use wiremock::{
    matchers::{method, path},
    Mock, MockServer, ResponseTemplate,
};

const TOKEN: &str = "PRIVATE_TELEGRAM_TOKEN";

#[derive(Default)]
struct MemoryVault {
    values: Mutex<HashMap<String, String>>,
    writes: AtomicUsize,
}

impl Vault for MemoryVault {
    fn get(&self, key: &str) -> Result<String> {
        self.values
            .lock()
            .unwrap()
            .get(key)
            .cloned()
            .ok_or_else(|| AppError::new("credentials", "PRIVATE_MISSING_CREDENTIAL"))
    }

    fn set(&self, key: &str, value: &str) -> Result<()> {
        self.writes.fetch_add(1, Ordering::Relaxed);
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
    engine: Arc<Engine>,
    vault: Arc<MemoryVault>,
}

impl Fixture {
    fn new() -> Self {
        let root = tempdir().unwrap();
        let vault = Arc::new(MemoryVault::default());
        let engine = Engine::with_vault(root.path(), vault.clone()).unwrap();
        Self {
            root,
            engine,
            vault,
        }
    }

    fn channel(&self, endpoint: &str, enabled: bool, token: Option<&str>) -> NotificationChannel {
        self.engine
            .save_notification_channel(
                NotificationChannelConfig {
                    id: String::new(),
                    name: "Telegram fixture".into(),
                    kind: NotificationChannelKind::Telegram,
                    endpoint: endpoint.into(),
                    target: "42".into(),
                    enabled,
                    levels: vec!["info".into()],
                    timeout_seconds: 3,
                    feishu_recipient_type: FeishuRecipientType::ChatId,
                },
                token.map(|token| NotificationCredential {
                    token: token.into(),
                    ..Default::default()
                }),
            )
            .unwrap()
    }

    fn receiver(&self, channel: &NotificationChannel, enabled: bool) -> TelegramConfig {
        TelegramConfig {
            revision: self.engine.telegram_status().unwrap().config.revision,
            channel_id: Some(channel.config.id.clone()),
            enabled,
            allowed_pairs: vec![pair("-1001234567890", "9007199254740993")],
        }
    }
}

fn pair(chat: &str, user: &str) -> TelegramAllowedPair {
    TelegramAllowedPair {
        chat_id: chat.into(),
        user_id: user.into(),
    }
}

#[test]
fn receiver_defaults_off_and_preserves_decimal_identifiers_across_restart() {
    let fixture = Fixture::new();
    let status = fixture.engine.telegram_status().unwrap();
    assert_eq!(status.config, TelegramConfig::default());
    assert!(!status.ready);
    assert!(!status.polling);
    assert!(status.error_code.is_none());
    assert!(status.bot.is_none());
    let saved = fixture
        .engine
        .save_telegram_config(TelegramConfig {
            allowed_pairs: vec![pair("-9223372036854775808", "9223372036854775807")],
            ..status.config
        })
        .unwrap();
    assert!(!saved.config.revision.is_empty());
    assert_eq!(fixture.vault.writes.load(Ordering::Relaxed), 0);
    let root = fixture.root;
    let vault = fixture.vault;
    drop(fixture.engine);
    let reopened = Engine::with_vault(root.path(), vault).unwrap();
    assert_eq!(reopened.telegram_status().unwrap().config, saved.config);
}

#[test]
fn authorization_pairs_reject_noncanonical_zero_overflow_duplicates_and_excess_entries() {
    let fixture = Fixture::new();
    let before = fixture.engine.telegram_status().unwrap().config;
    for value in [
        "",
        "0",
        "-0",
        "+42",
        "042",
        " 42",
        "42 ",
        "1e3",
        "9223372036854775808",
        "-9223372036854775809",
    ] {
        for allowed in [pair(value, "42"), pair("-42", value)] {
            let error = fixture
                .engine
                .save_telegram_config(TelegramConfig {
                    allowed_pairs: vec![allowed],
                    ..before.clone()
                })
                .unwrap_err();
            assert_eq!(error.code, "telegram_configuration", "{value:?}");
            assert_eq!(fixture.engine.telegram_status().unwrap().config, before);
        }
    }
    for pairs in [
        vec![pair("-42", "-1")],
        vec![pair("-42", "42"), pair("-42", "42")],
        (1..=65).map(|id| pair(&id.to_string(), "42")).collect(),
    ] {
        assert!(fixture
            .engine
            .save_telegram_config(TelegramConfig {
                allowed_pairs: pairs,
                ..before.clone()
            })
            .is_err());
        assert_eq!(fixture.engine.telegram_status().unwrap().config, before);
    }
    let allowed_pairs = (1..=64).map(|id| pair(&format!("-{id}"), "42")).collect();
    assert_eq!(
        fixture
            .engine
            .save_telegram_config(TelegramConfig {
                allowed_pairs,
                ..before
            })
            .unwrap()
            .config
            .allowed_pairs
            .len(),
        64
    );
}

#[test]
fn enabling_requires_a_current_enabled_telegram_channel_credentials_and_allowed_pair() {
    let fixture = Fixture::new();
    let before = fixture.engine.telegram_status().unwrap().config;
    let missing = NotificationChannel {
        config: NotificationChannelConfig {
            id: uuid::Uuid::new_v4().to_string(),
            name: "Missing fixture".into(),
            kind: NotificationChannelKind::Telegram,
            endpoint: "http://127.0.0.1:9".into(),
            target: "42".into(),
            enabled: true,
            levels: vec!["info".into()],
            timeout_seconds: 3,
            feishu_recipient_type: FeishuRecipientType::ChatId,
        },
        revision: String::new(),
        credential_saved: false,
    };
    let disabled = fixture.channel("http://127.0.0.1:9", false, Some(TOKEN));
    let uncredentialed = fixture.channel("http://127.0.0.1:9", true, None);
    for channel in [&missing, &disabled, &uncredentialed] {
        assert!(fixture
            .engine
            .save_telegram_config(fixture.receiver(channel, true))
            .is_err());
        assert_eq!(fixture.engine.telegram_status().unwrap().config, before);
    }
    let channel = fixture.channel("http://127.0.0.1:9", true, Some(TOKEN));
    let mut config = fixture.receiver(&channel, true);
    config.allowed_pairs.clear();
    assert_eq!(
        fixture
            .engine
            .save_telegram_config(config)
            .unwrap_err()
            .code,
        "telegram_configuration"
    );
    let mut wrong = channel.config.clone();
    wrong.id.clear();
    wrong.kind = NotificationChannelKind::Desktop;
    wrong.endpoint.clear();
    wrong.target.clear();
    let wrong = fixture
        .engine
        .save_notification_channel(wrong, None)
        .unwrap();
    assert!(fixture
        .engine
        .save_telegram_config(fixture.receiver(&wrong, true))
        .is_err());
    assert_eq!(fixture.engine.telegram_status().unwrap().config, before);
}

#[test]
fn saves_compare_revisions_and_channel_rotation_requires_an_explicit_receiver_rebind() {
    let fixture = Fixture::new();
    let channel = fixture.channel("http://127.0.0.1:9", true, Some(TOKEN));
    let initial = fixture.receiver(&channel, true);
    let saved = fixture
        .engine
        .save_telegram_config(initial.clone())
        .unwrap();
    assert!(saved.ready);
    assert_eq!(
        fixture
            .engine
            .save_telegram_config(initial)
            .unwrap_err()
            .code,
        "telegram_changed"
    );
    fixture
        .engine
        .save_notification_channel(
            channel.config,
            Some(NotificationCredential {
                token: "PRIVATE_ROTATED_TOKEN".into(),
                ..Default::default()
            }),
        )
        .unwrap();
    let changed = fixture.engine.telegram_status().unwrap();
    assert!(!changed.ready);
    assert_eq!(changed.error_code.as_deref(), Some("telegram_changed"));
    assert_eq!(changed.config, saved.config);
    let rebound = fixture.engine.save_telegram_config(changed.config).unwrap();
    assert!(rebound.ready);
    assert_ne!(rebound.config.revision, saved.config.revision);
    fixture
        .engine
        .delete_notification_channel(rebound.config.channel_id.as_deref().unwrap())
        .unwrap();
    assert!(!fixture.engine.telegram_status().unwrap().ready);
    let disabled = fixture
        .engine
        .save_telegram_config(TelegramConfig {
            enabled: false,
            ..rebound.config
        })
        .unwrap();
    assert!(!disabled.ready);
    assert!(disabled.error_code.is_none());
}

#[test]
fn missing_or_invalid_vault_entries_disable_readiness_without_copied_secrets() {
    let fixture = Fixture::new();
    let channel = fixture.channel("http://127.0.0.1:9", true, Some(TOKEN));
    let writes = fixture.vault.writes.load(Ordering::Relaxed);
    let saved = fixture
        .engine
        .save_telegram_config(fixture.receiver(&channel, true))
        .unwrap();
    assert!(saved.ready);
    let status_json = serde_json::to_string(&saved).unwrap();
    assert!(!status_json.contains(TOKEN));
    assert!(!status_json.contains("http://"));
    let stored: Value = fixture
        .engine
        .db
        .get("telegram_config", "main")
        .unwrap()
        .unwrap();
    assert!(!stored.to_string().contains(TOKEN));
    assert!(!stored.to_string().contains("http://"));
    assert_eq!(fixture.vault.writes.load(Ordering::Relaxed), writes);
    let key = format!(
        "notification_credential:{}:{}",
        channel.config.id, channel.revision
    );
    fixture
        .vault
        .values
        .lock()
        .unwrap()
        .insert(key, "PRIVATE_BROKEN_JSON".into());
    let invalid = fixture.engine.telegram_status().unwrap();
    assert!(!invalid.ready);
    assert!(!serde_json::to_string(&invalid)
        .unwrap()
        .contains("PRIVATE_"));
    fixture.vault.values.lock().unwrap().clear();
    let missing = fixture.engine.telegram_status().unwrap();
    assert!(!missing.ready);
    assert!(!serde_json::to_string(&missing)
        .unwrap()
        .contains("PRIVATE_"));
    assert_eq!(missing.config, saved.config);
}

#[test]
fn failed_database_write_keeps_previous_receiver_and_vault_untouched() {
    let fixture = Fixture::new();
    let previous = fixture
        .engine
        .save_telegram_config(TelegramConfig::default())
        .unwrap();
    fixture
        .engine
        .db
        .inject_failure(Some(moviepilot_core::db::WriteFailure {
            reject_put: Some(("telegram_config".into(), None)),
            ..Default::default()
        }));
    let error = fixture
        .engine
        .save_telegram_config(TelegramConfig {
            allowed_pairs: vec![pair("42", "42")],
            ..previous.config.clone()
        })
        .unwrap_err();
    assert_eq!(error.code, "telegram_storage");
    assert!(!error.message.contains("PRIVATE_"));
    assert_eq!(
        fixture.engine.telegram_status().unwrap().config,
        previous.config
    );
    assert_eq!(fixture.vault.writes.load(Ordering::Relaxed), 0);
}

#[tokio::test]
async fn explicit_get_me_is_read_only_while_receiver_is_disabled() {
    let fixture = Fixture::new();
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("/bot{TOKEN}/getMe")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "ok":true,
            "result":{"id":9007199254740993i64,"is_bot":true,"username":"MoviePilotFixtureBot"}
        })))
        .expect(1)
        .mount(&server)
        .await;
    let channel = fixture.channel(&server.uri(), true, Some(TOKEN));
    let mut config = fixture.receiver(&channel, false);
    config.allowed_pairs.clear();
    let saved = fixture.engine.save_telegram_config(config).unwrap();
    let writes = fixture.vault.writes.load(Ordering::Relaxed);
    let bot = fixture.engine.test_telegram_connection().await.unwrap();
    assert_eq!(bot.bot_id, "9007199254740993");
    assert_eq!(bot.bot_username, "MoviePilotFixtureBot");
    assert_eq!(
        fixture.engine.telegram_status().unwrap().config,
        saved.config
    );
    assert_eq!(fixture.vault.writes.load(Ordering::Relaxed), writes);
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
}

#[tokio::test]
async fn explicit_get_me_sanitizes_server_errors() {
    let fixture = Fixture::new();
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("/bot{TOKEN}/getMe")))
        .respond_with(ResponseTemplate::new(401).set_body_json(json!({
            "ok":false,"error_code":401,"description":"PRIVATE_SERVER_ERROR"
        })))
        .expect(1)
        .mount(&server)
        .await;
    let channel = fixture.channel(&server.uri(), true, Some(TOKEN));
    fixture
        .engine
        .save_telegram_config(fixture.receiver(&channel, false))
        .unwrap();
    let error = fixture.engine.test_telegram_connection().await.unwrap_err();
    assert_eq!(error.code, "authentication");
    assert!(!serde_json::to_string(&error).unwrap().contains("PRIVATE_"));
}

#[tokio::test]
async fn replacing_a_valid_vault_token_requires_an_explicit_receiver_resave() {
    let fixture = Fixture::new();
    let server = MockServer::start().await;
    let channel = fixture.channel(&server.uri(), true, Some(TOKEN));
    let saved = fixture
        .engine
        .save_telegram_config(fixture.receiver(&channel, false))
        .unwrap();
    let key = format!(
        "notification_credential:{}:{}",
        channel.config.id, channel.revision
    );
    fixture.vault.values.lock().unwrap().insert(
        key,
        serde_json::to_string(&NotificationCredential {
            token: "PRIVATE_ROTATED_TOKEN".into(),
            ..Default::default()
        })
        .unwrap(),
    );
    let revoked = fixture.engine.telegram_status().unwrap();
    assert!(!revoked.ready);
    assert_eq!(revoked.error_code.as_deref(), Some("telegram_changed"));
    let error = fixture.engine.test_telegram_connection().await.unwrap_err();
    assert_eq!(error.code, "telegram_changed");
    assert!(!error.message.contains("PRIVATE_"));
    let rebound = fixture.engine.save_telegram_config(saved.config).unwrap();
    assert!(!rebound.ready, "The receiver remains disabled after rebind");

    Mock::given(method("GET"))
        .and(path("/botPRIVATE_ROTATED_TOKEN/getMe"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "ok":true,
            "result":{"id":42,"is_bot":true,"username":"fixture_bot"}
        })))
        .expect(1)
        .mount(&server)
        .await;
    let bot = fixture.engine.test_telegram_connection().await.unwrap();
    assert_eq!(bot.bot_username, "fixture_bot");
    assert!(!serde_json::to_string(&rebound)
        .unwrap()
        .contains("PRIVATE_"));
}

#[tokio::test]
async fn in_flight_get_me_rejects_revoked_receiver_channel_or_vault_snapshots() {
    for revoke in ["receiver", "channel", "vault"] {
        let fixture = Fixture::new();
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path(format!("/bot{TOKEN}/getMe")))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_delay(Duration::from_millis(200))
                    .set_body_json(json!({
                        "ok":true,
                        "result":{"id":42,"is_bot":true,"username":"MoviePilotFixtureBot"}
                    })),
            )
            .expect(1)
            .mount(&server)
            .await;
        let channel = fixture.channel(&server.uri(), true, Some(TOKEN));
        let saved = fixture
            .engine
            .save_telegram_config(fixture.receiver(&channel, false))
            .unwrap();
        let engine = fixture.engine.clone();
        let task = tokio::spawn(async move { engine.test_telegram_connection().await });
        tokio::time::timeout(Duration::from_secs(2), async {
            while server.received_requests().await.unwrap().is_empty() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        match revoke {
            "receiver" => {
                fixture.engine.save_telegram_config(saved.config).unwrap();
            }
            "channel" => {
                fixture
                    .engine
                    .save_notification_channel(
                        channel.config,
                        Some(NotificationCredential {
                            token: "PRIVATE_ROTATED_TOKEN".into(),
                            ..Default::default()
                        }),
                    )
                    .unwrap();
            }
            _ => {
                let key = format!(
                    "notification_credential:{}:{}",
                    channel.config.id, channel.revision
                );
                fixture.vault.values.lock().unwrap().insert(
                    key,
                    serde_json::to_string(&NotificationCredential {
                        token: "PRIVATE_EXTERNALLY_REPLACED_TOKEN".into(),
                        ..Default::default()
                    })
                    .unwrap(),
                );
            }
        }
        let error = task.await.unwrap().unwrap_err();
        assert_eq!(error.code, "telegram_changed", "{revoke}");
        assert!(!error.message.contains("PRIVATE_"));
    }
}
