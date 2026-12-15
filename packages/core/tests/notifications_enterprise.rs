use moviepilot_core::{models::*, vault::Vault, AppError, Engine, Result};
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
    Mock, MockServer, Request, ResponseTemplate,
};

#[derive(Default)]
struct MemoryVault(Mutex<HashMap<String, String>>);
impl Vault for MemoryVault {
    fn get(&self, key: &str) -> Result<String> {
        self.0
            .lock()
            .unwrap()
            .get(key)
            .cloned()
            .ok_or_else(|| AppError::new("credentials", "Missing credential"))
    }
    fn set(&self, key: &str, value: &str) -> Result<()> {
        let mut values = self.0.lock().unwrap();
        if value.is_empty() {
            values.remove(key);
        } else {
            values.insert(key.into(), value.into());
        }
        Ok(())
    }
}
fn setup() -> (TempDir, Arc<Engine>, Arc<MemoryVault>) {
    let root = tempdir().unwrap();
    let vault = Arc::new(MemoryVault::default());
    let engine = Engine::with_vault(root.path(), vault.clone()).unwrap();
    (root, engine, vault)
}
fn config(kind: NotificationChannelKind, base: &str) -> NotificationChannelConfig {
    NotificationChannelConfig {
        id: String::new(),
        name: format!("{kind:?}"),
        kind,
        endpoint: if matches!(
            kind,
            NotificationChannelKind::DingTalk | NotificationChannelKind::SynologyChat
        ) {
            String::new()
        } else {
            base.into()
        },
        target: if matches!(
            kind,
            NotificationChannelKind::DingTalk | NotificationChannelKind::SynologyChat
        ) {
            String::new()
        } else {
            "42".into()
        },
        enabled: true,
        levels: vec!["info".into()],
        timeout_seconds: 3,
        feishu_recipient_type: FeishuRecipientType::ChatId,
    }
}
fn credential(kind: NotificationChannelKind, base: &str) -> NotificationCredential {
    match kind{
        NotificationChannelKind::DingTalk=>NotificationCredential{webhook_url:format!("{base}/robot/send?access_token=PRIVATE_HOOK"),signing_secret:"PRIVATE_SIGNING_SECRET".into(),..Default::default()},
        NotificationChannelKind::SynologyChat=>NotificationCredential{webhook_url:format!("{base}/webapi/entry.cgi?api=SYNO.Chat.External&method=chatbot&version=2&token=PRIVATE_HOOK"),token:"PRIVATE_BOT_TOKEN".into(),..Default::default()},
        NotificationChannelKind::Feishu=>NotificationCredential{app_id:"PRIVATE_APP_ID".into(),app_secret:"PRIVATE_APP_SECRET".into(),..Default::default()},
        NotificationChannelKind::Qq=>NotificationCredential{app_id:"PRIVATE_QQ_APP_ID".into(),app_secret:"PRIVATE_QQ_APP_SECRET".into(),..Default::default()},
        NotificationChannelKind::Wechat=>NotificationCredential{token:"PRIVATE_CORP_ID".into(),app_id:"PRIVATE_AGENT_ID".into(),app_secret:"PRIVATE_WECHAT_SECRET".into(),..Default::default()},
        NotificationChannelKind::WechatClawBot=>NotificationCredential{token:"PRIVATE_CLAWBOT_TOKEN".into(),app_id:"PRIVATE_ACCOUNT_ID".into(),..Default::default()},
        _=>NotificationCredential{token:"PRIVATE_API_KEY".into(),..Default::default()},
    }
}
fn web_push_credential(endpoint: &str) -> NotificationCredential {
    NotificationCredential {
        token: "RS0WdYWWo1HajXg3NZR1olzCf31i-ZBGDkFyCs7j1jw".into(),
        webhook_url: json!({
            "endpoint": endpoint,
            "expirationTime": null,
            "keys": {
                "p256dh": "BLn9b-VR0ca83knDNZ32dCHGyjJp-1riX9ZTN40MqV8K_LpQmLqxC_DoHvqvFXO_nGdAB4W9dogZb_sM-uV4JbY",
                "auth": "_ordMnz7uTCmrpBTeUV4Bw"
            }
        })
        .to_string(),
        ..Default::default()
    }
}
fn delivery(engine: &Engine) -> NotificationDelivery {
    engine.notification_deliveries(0).unwrap().items.remove(0)
}
fn form(request: &Request) -> Value {
    assert!(request.headers["content-type"]
        .to_str()
        .unwrap()
        .starts_with("application/x-www-form-urlencoded"));
    let fields: Vec<_> = url::form_urlencoded::parse(&request.body).collect();
    assert_eq!(fields.len(), 1);
    assert_eq!(fields[0].0, "payload");
    serde_json::from_str(&fields[0].1).unwrap()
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

fn no_secrets(root: &TempDir) {
    assert!(!db_tree_contains(root.path(), "PRIVATE_"));
}

fn memory_cache(engine: &Engine, enabled: bool) {
    let mut settings = engine.settings().unwrap();
    settings.memory_cache = enabled;
    engine.save_settings(settings).unwrap();
}

#[test]
fn web_push_credentials_are_validated_and_kept_out_of_sqlite() {
    let (root, engine, vault) = setup();
    let mut settings = config(NotificationChannelKind::WebPush, "");
    settings.target = "browser".into();
    let saved = engine
        .save_notification_channel(
            settings,
            Some(web_push_credential("https://example.com/push")),
        )
        .unwrap();
    assert_eq!(saved.config.kind, NotificationChannelKind::WebPush);
    assert!(saved.credential_saved);
    assert!(vault
        .get(&format!(
            "notification_credential:{}:{}",
            saved.config.id, saved.revision
        ))
        .unwrap()
        .contains("p256dh"));
    let channels = engine.notification_channels().unwrap();
    assert_eq!(channels[0].config.kind, NotificationChannelKind::WebPush);
    no_secrets(&root);
    assert!(!db_tree_contains(root.path(), "p256dh"));

    let mut invalid = config(NotificationChannelKind::WebPush, "");
    invalid.target = "browser".into();
    assert_eq!(
        engine
            .save_notification_channel(
                invalid,
                Some(web_push_credential("http://example.com/push")),
            )
            .unwrap_err()
            .code,
        "notification_configuration"
    );
}

#[tokio::test]
async fn disabled_memory_cache_fetches_fresh_enterprise_tokens_for_each_delivery() {
    for kind in [
        NotificationChannelKind::Qq,
        NotificationChannelKind::Wechat,
        NotificationChannelKind::Feishu,
    ] {
        let (root, engine, _) = setup();
        let server = MockServer::start().await;
        memory_cache(&engine, false);
        engine
            .save_notification_channel(
                config(kind, &server.uri()),
                Some(credential(kind, &server.uri())),
            )
            .unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let counted = calls.clone();
        let token_path = match kind {
            NotificationChannelKind::Qq => "/app/getAppAccessToken",
            NotificationChannelKind::Wechat => "/cgi-bin/gettoken",
            NotificationChannelKind::Feishu => "/open-apis/auth/v3/tenant_access_token/internal",
            _ => unreachable!(),
        };
        Mock::given(path(token_path))
            .respond_with(move |_: &Request| {
                let number = counted.fetch_add(1, Ordering::SeqCst);
                let token = format!("PRIVATE_FRESH_{number}");
                ResponseTemplate::new(200).set_body_json(match kind {
                    NotificationChannelKind::Qq => {
                        json!({"access_token":token,"expires_in":7200})
                    }
                    NotificationChannelKind::Wechat => {
                        json!({"errcode":0,"access_token":token,"expires_in":7200})
                    }
                    NotificationChannelKind::Feishu => {
                        json!({"code":0,"tenant_access_token":token,"expire":7200})
                    }
                    _ => unreachable!(),
                })
            })
            .expect(4)
            .mount(&server)
            .await;
        let observed = Arc::new(Mutex::new(Vec::new()));
        let sent = observed.clone();
        let send_path = match kind {
            NotificationChannelKind::Qq => "/v2/users/42/messages",
            NotificationChannelKind::Wechat => "/cgi-bin/message/send",
            NotificationChannelKind::Feishu => "/open-apis/im/v1/messages",
            _ => unreachable!(),
        };
        Mock::given(method("POST"))
            .and(path(send_path))
            .respond_with(move |request: &Request| {
                let token = if kind == NotificationChannelKind::Wechat {
                    request
                        .url
                        .query_pairs()
                        .find(|(key, _)| key == "access_token")
                        .unwrap()
                        .1
                        .into_owned()
                } else {
                    request.headers["authorization"]
                        .to_str()
                        .unwrap()
                        .split_once(' ')
                        .unwrap()
                        .1
                        .to_owned()
                };
                sent.lock().unwrap().push(token);
                ResponseTemplate::new(200).set_body_json(match kind {
                    NotificationChannelKind::Qq => json!({"id":"qq_message"}),
                    NotificationChannelKind::Wechat => json!({"errcode":0}),
                    NotificationChannelKind::Feishu => {
                        json!({"code":0,"data":{"message_id":"feishu_message"}})
                    }
                    _ => unreachable!(),
                })
            })
            .expect(4)
            .mount(&server)
            .await;
        for _ in 0..4 {
            engine.notify("info", "Fresh authorization").unwrap();
        }
        engine.process_notification_queue().await.unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 4);
        let mut tokens = observed.lock().unwrap().clone();
        tokens.sort();
        tokens.dedup();
        assert_eq!(tokens.len(), 4);
        assert!(engine
            .notification_deliveries(0)
            .unwrap()
            .items
            .iter()
            .all(|delivery| delivery.state == NotificationDeliveryState::Sent));
        no_secrets(&root);
    }
}

#[tokio::test]
async fn toggling_memory_cache_discards_warm_tokens_and_resumes_reuse_with_fresh_authorization() {
    let (root, engine, _) = setup();
    let server = MockServer::start().await;
    engine
        .save_notification_channel(
            config(NotificationChannelKind::Feishu, &server.uri()),
            Some(credential(NotificationChannelKind::Feishu, "")),
        )
        .unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = calls.clone();
    Mock::given(path("/open-apis/auth/v3/tenant_access_token/internal"))
        .respond_with(move |_: &Request| {
            let number = counted.fetch_add(1, Ordering::SeqCst);
            ResponseTemplate::new(200).set_body_json(json!({
                "code":0,"tenant_access_token":format!("PRIVATE_TOKEN_{number}"),"expire":7200
            }))
        })
        .expect(4)
        .mount(&server)
        .await;
    let tokens = Arc::new(Mutex::new(Vec::new()));
    let sent = tokens.clone();
    Mock::given(path("/open-apis/im/v1/messages"))
        .respond_with(move |request: &Request| {
            sent.lock().unwrap().push(
                request.headers["authorization"]
                    .to_str()
                    .unwrap()
                    .to_owned(),
            );
            ResponseTemplate::new(200)
                .set_body_json(json!({"code":0,"data":{"message_id":"om_toggle"}}))
        })
        .expect(6)
        .mount(&server)
        .await;
    for (enabled, expected_requests) in [(true, 1), (false, 3), (true, 4)] {
        memory_cache(&engine, enabled);
        for _ in 0..2 {
            engine.notify("info", "Cache policy").unwrap();
            engine.process_notification_queue().await.unwrap();
        }
        assert_eq!(calls.load(Ordering::SeqCst), expected_requests);
    }
    assert_eq!(
        *tokens.lock().unwrap(),
        vec![
            "Bearer PRIVATE_TOKEN_0",
            "Bearer PRIVATE_TOKEN_0",
            "Bearer PRIVATE_TOKEN_1",
            "Bearer PRIVATE_TOKEN_2",
            "Bearer PRIVATE_TOKEN_3",
            "Bearer PRIVATE_TOKEN_3",
        ]
    );
    no_secrets(&root);
}

#[tokio::test]
async fn token_requests_started_before_disable_and_reenable_cannot_repopulate_shared_cache() {
    let (root, engine, _) = setup();
    let server = MockServer::start().await;
    engine
        .save_notification_channel(
            config(NotificationChannelKind::Feishu, &server.uri()),
            Some(credential(NotificationChannelKind::Feishu, "")),
        )
        .unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = calls.clone();
    let weak = Arc::downgrade(&engine);
    Mock::given(path("/open-apis/auth/v3/tenant_access_token/internal"))
        .respond_with(move |_: &Request| {
            let number = counted.fetch_add(1, Ordering::SeqCst);
            if number == 0 {
                let engine = weak.upgrade().unwrap();
                memory_cache(&engine, false);
                memory_cache(&engine, true);
            }
            ResponseTemplate::new(200)
                .set_body_json(json!({
                    "code":0,"tenant_access_token":format!("PRIVATE_TOKEN_{number}"),"expire":7200
                }))
                .set_delay(Duration::from_millis(50))
        })
        .expect(2)
        .mount(&server)
        .await;
    let tokens = Arc::new(Mutex::new(Vec::new()));
    let sent = tokens.clone();
    Mock::given(path("/open-apis/im/v1/messages"))
        .respond_with(move |request: &Request| {
            sent.lock().unwrap().push(
                request.headers["authorization"]
                    .to_str()
                    .unwrap()
                    .to_owned(),
            );
            ResponseTemplate::new(200)
                .set_body_json(json!({"code":0,"data":{"message_id":"om_generation"}}))
        })
        .expect(3)
        .mount(&server)
        .await;
    for _ in 0..3 {
        engine.notify("info", "In-flight authorization").unwrap();
        engine.process_notification_queue().await.unwrap();
    }
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_eq!(
        *tokens.lock().unwrap(),
        vec![
            "Bearer PRIVATE_TOKEN_0",
            "Bearer PRIVATE_TOKEN_1",
            "Bearer PRIVATE_TOKEN_1"
        ]
    );
    no_secrets(&root);
}

#[tokio::test]
async fn token_authentication_failures_are_not_reused_under_either_cache_policy() {
    for enabled in [true, false] {
        let (root, engine, _) = setup();
        let server = MockServer::start().await;
        memory_cache(&engine, enabled);
        engine
            .save_notification_channel(
                config(NotificationChannelKind::Feishu, &server.uri()),
                Some(credential(NotificationChannelKind::Feishu, "")),
            )
            .unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let counted = calls.clone();
        Mock::given(path("/open-apis/auth/v3/tenant_access_token/internal"))
            .respond_with(move |_: &Request| {
                if counted.fetch_add(1, Ordering::SeqCst) == 0 {
                    ResponseTemplate::new(401)
                } else {
                    ResponseTemplate::new(200).set_body_json(json!({
                        "code":0,"tenant_access_token":"PRIVATE_RECOVERED_TOKEN","expire":7200
                    }))
                }
            })
            .expect(2)
            .mount(&server)
            .await;
        Mock::given(path("/open-apis/im/v1/messages"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "code":0,"data":{"message_id":"om_recovered"}
            })))
            .expect(1)
            .mount(&server)
            .await;
        engine.notify("info", "Rejected credentials").unwrap();
        engine.process_notification_queue().await.unwrap();
        assert_eq!(
            delivery(&engine).error_code.as_deref(),
            Some("authentication")
        );
        engine.notify("info", "Try new authorization").unwrap();
        engine.process_notification_queue().await.unwrap();
        let results = engine.notification_deliveries(0).unwrap().items;
        assert_eq!(
            results
                .iter()
                .filter(|result| result.state == NotificationDeliveryState::Sent)
                .count(),
            1
        );
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        no_secrets(&root);
    }
}

async fn wait_request(server: &MockServer) {
    tokio::time::timeout(Duration::from_secs(3), async {
        while server.received_requests().await.unwrap().is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn dingtalk_signed_and_unsigned_requests_preserve_webhook_queries_and_journal_before_write() {
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    use hmac::{Hmac, KeyInit, Mac};
    use sha2::Sha256;
    for signed in [true, false] {
        let (root, engine, vault) = setup();
        let server = MockServer::start().await;
        let signing_secret = uuid::Uuid::new_v4().to_string();
        let mut secret = credential(NotificationChannelKind::DingTalk, &server.uri());
        if signed {
            secret.signing_secret.clone_from(&signing_secret);
            secret
                .webhook_url
                .push_str("&sign=STALE&timestamp=0&extra=a%2Bb%26c");
        } else {
            secret.signing_secret.clear();
        }
        engine
            .save_notification_channel(config(NotificationChannelKind::DingTalk, ""), Some(secret))
            .unwrap();
        let weak = Arc::downgrade(&engine);
        Mock::given(method("POST"))
            .and(path("/robot/send"))
            .respond_with(move |request: &Request| {
                let engine = weak.upgrade().unwrap();
                let record = delivery(&engine);
                assert_eq!(record.state, NotificationDeliveryState::Sending);
                let params: Vec<_> = request.url.query_pairs().collect();
                assert_eq!(
                    params
                        .iter()
                        .find(|(key, _)| key == "access_token")
                        .unwrap()
                        .1,
                    "PRIVATE_HOOK"
                );
                let body: Value = serde_json::from_slice(&request.body).unwrap();
                assert_eq!(body["msgtype"], "markdown");
                assert_eq!(
                    body["markdown"]["text"],
                    "### MoviePilot Desktop\n\n电影 🎬 & + %"
                );
                if signed {
                    let timestamps: Vec<_> = params
                        .iter()
                        .filter(|(key, _)| key == "timestamp")
                        .collect();
                    let signatures: Vec<_> =
                        params.iter().filter(|(key, _)| key == "sign").collect();
                    assert_eq!(timestamps.len(), 1);
                    assert_eq!(signatures.len(), 1);
                    let timestamp = timestamps[0].1.parse::<i64>().unwrap();
                    assert!((chrono::Utc::now().timestamp_millis() - timestamp).abs() < 5000);
                    let mut mac =
                        Hmac::<Sha256>::new_from_slice(signing_secret.as_bytes()).unwrap();
                    mac.update(format!("{timestamp}\n{signing_secret}").as_bytes());
                    assert_eq!(
                        signatures[0].1,
                        STANDARD.encode(mac.finalize().into_bytes())
                    );
                    assert_eq!(
                        params.iter().find(|(key, _)| key == "extra").unwrap().1,
                        "a+b&c"
                    );
                } else {
                    assert!(!params
                        .iter()
                        .any(|(key, _)| key == "sign" || key == "timestamp"));
                }
                ResponseTemplate::new(200).set_body_json(json!({"errcode":0,"errmsg":"ok"}))
            })
            .expect(1)
            .mount(&server)
            .await;
        engine.notify("info", "电影 🎬 & + %").unwrap();
        engine.process_notification_queue().await.unwrap();
        assert_eq!(delivery(&engine).state, NotificationDeliveryState::Sent);
        no_secrets(&root);
        drop(engine);
        let engine = Engine::with_vault(root.path(), vault).unwrap();
        engine.process_notification_queue().await.unwrap();
        assert_eq!(delivery(&engine).state, NotificationDeliveryState::Sent);
    }
}

#[tokio::test]
async fn dingtalk_business_responses_distinguish_limits_security_rejection_and_uncertainty() {
    for (result, state, code) in [
        (
            json!({"errcode":130101}),
            NotificationDeliveryState::Pending,
            "notification_rate_limit",
        ),
        (
            json!({"errcode":310000,"errmsg":"PRIVATE_SIGNING_SECRET"}),
            NotificationDeliveryState::Failed,
            "notification_signature",
        ),
        (
            json!({"errcode":400,"errmsg":"PRIVATE_HOOK"}),
            NotificationDeliveryState::Failed,
            "notification_api",
        ),
        (
            json!({"success":true}),
            NotificationDeliveryState::Uncertain,
            "notification_response",
        ),
        (
            json!({"errcode":false}),
            NotificationDeliveryState::Uncertain,
            "notification_response",
        ),
    ] {
        let (root, engine, _) = setup();
        let server = MockServer::start().await;
        engine
            .save_notification_channel(
                config(NotificationChannelKind::DingTalk, ""),
                Some(credential(NotificationChannelKind::DingTalk, &server.uri())),
            )
            .unwrap();
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_json(result))
            .expect(1)
            .mount(&server)
            .await;
        engine.notify("info", "Check result").unwrap();
        engine.process_notification_queue().await.unwrap();
        engine.process_notification_queue().await.unwrap();
        let record = delivery(&engine);
        assert_eq!(record.state, state);
        assert_eq!(record.error_code.as_deref(), Some(code));
        no_secrets(&root);
    }
}

#[tokio::test]
async fn qq_bot_authenticates_once_and_routes_group_messages_without_persisting_secrets() {
    let (root, engine, _) = setup();
    let server = MockServer::start().await;
    let mut qq_config = config(NotificationChannelKind::Qq, &server.uri());
    qq_config.target = "group:group-42".into();
    engine
        .save_notification_channel(
            qq_config,
            Some(credential(NotificationChannelKind::Qq, &server.uri())),
        )
        .unwrap();
    Mock::given(method("POST"))
        .and(path("/app/getAppAccessToken"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": "PRIVATE_QQ_ACCESS_TOKEN",
            "expires_in": 7200
        })))
        .expect(1)
        .mount(&server)
        .await;
    let weak = Arc::downgrade(&engine);
    Mock::given(method("POST"))
        .and(path("/v2/groups/group-42/messages"))
        .respond_with(move |request: &Request| {
            let engine = weak.upgrade().unwrap();
            assert_eq!(delivery(&engine).state, NotificationDeliveryState::Sending);
            assert_eq!(
                request.headers["authorization"],
                "QQBot PRIVATE_QQ_ACCESS_TOKEN"
            );
            let body: Value = serde_json::from_slice(&request.body).unwrap();
            assert_eq!(body["content"], "QQ message");
            assert_eq!(body["msg_type"], 0);
            ResponseTemplate::new(200).set_body_json(json!({"id":"qq-message-1"}))
        })
        .expect(1)
        .mount(&server)
        .await;
    engine.notify("info", "QQ message").unwrap();
    engine.process_notification_queue().await.unwrap();
    assert_eq!(delivery(&engine).state, NotificationDeliveryState::Sent);
    no_secrets(&root);
}

#[tokio::test]
async fn wechat_work_chunks_utf8_text_and_refreshes_only_the_rejected_token() {
    for memory_cache in [true, false] {
        let (root, engine, _) = setup();
        let mut settings = engine.settings().unwrap();
        settings.memory_cache = memory_cache;
        engine.save_settings(settings).unwrap();
        let server = MockServer::start().await;
        let mut wechat_config = config(NotificationChannelKind::Wechat, &server.uri());
        wechat_config.target.clear();
        engine
            .save_notification_channel(
                wechat_config,
                Some(credential(NotificationChannelKind::Wechat, &server.uri())),
            )
            .unwrap();
        let token_requests = Arc::new(AtomicUsize::new(0));
        let token_count = token_requests.clone();
        Mock::given(method("GET"))
            .and(path("/cgi-bin/gettoken"))
            .respond_with(move |request: &Request| {
                assert_eq!(
                    request
                        .url
                        .query_pairs()
                        .find(|(key, _)| key == "corpid")
                        .unwrap()
                        .1,
                    "PRIVATE_CORP_ID"
                );
                let count = token_count.fetch_add(1, Ordering::SeqCst);
                let token = if count == 0 {
                    "PRIVATE_WECHAT_TOKEN_1"
                } else {
                    "PRIVATE_WECHAT_TOKEN_2"
                };
                ResponseTemplate::new(200)
                    .set_body_json(json!({"errcode":0,"access_token":token,"expires_in":7200}))
            })
            .expect(2)
            .mount(&server)
            .await;
        let sends = Arc::new(AtomicUsize::new(0));
        let send_count = sends.clone();
        Mock::given(method("POST"))
            .and(path("/cgi-bin/message/send"))
            .respond_with(move |request: &Request| {
                let count = send_count.fetch_add(1, Ordering::SeqCst);
                let query = request
                    .url
                    .query_pairs()
                    .find(|(key, _)| key == "access_token")
                    .unwrap()
                    .1;
                let body: Value = serde_json::from_slice(&request.body).unwrap();
                assert_eq!(body["touser"], "@all");
                assert_eq!(body["agentid"], "PRIVATE_AGENT_ID");
                if count == 0 {
                    assert_eq!(query, "PRIVATE_WECHAT_TOKEN_1");
                    assert_eq!(body["text"]["content"].as_str().unwrap().len(), 2048);
                    ResponseTemplate::new(200).set_body_json(json!({"errcode":0,"errmsg":"ok"}))
                } else if count == 1 {
                    assert_eq!(query, "PRIVATE_WECHAT_TOKEN_1");
                    assert_eq!(body["text"]["content"], "aa");
                    ResponseTemplate::new(200)
                        .set_body_json(json!({"errcode":42001,"errmsg":"expired"}))
                } else {
                    assert_eq!(query, "PRIVATE_WECHAT_TOKEN_2");
                    assert_eq!(body["text"]["content"], "aa");
                    ResponseTemplate::new(200).set_body_json(json!({"errcode":0,"errmsg":"ok"}))
                }
            })
            .expect(3)
            .mount(&server)
            .await;
        engine.notify("info", &"a".repeat(2050)).unwrap();
        engine.process_notification_queue().await.unwrap();
        assert_eq!(delivery(&engine).state, NotificationDeliveryState::Sent);
        no_secrets(&root);
    }
}

#[tokio::test]
async fn wechat_does_not_reuse_the_final_rejected_token_or_repeat_a_failed_delivery() {
    for enabled in [true, false] {
        let (root, engine, _) = setup();
        memory_cache(&engine, enabled);
        let server = MockServer::start().await;
        engine
            .save_notification_channel(
                config(NotificationChannelKind::Wechat, &server.uri()),
                Some(credential(NotificationChannelKind::Wechat, &server.uri())),
            )
            .unwrap();
        let token_requests = Arc::new(AtomicUsize::new(0));
        let counted = token_requests.clone();
        Mock::given(method("GET"))
            .and(path("/cgi-bin/gettoken"))
            .respond_with(move |_: &Request| {
                let number = counted.fetch_add(1, Ordering::SeqCst);
                ResponseTemplate::new(200).set_body_json(json!({
                    "errcode":0,
                    "access_token":format!("PRIVATE_REJECTED_TOKEN_{number}"),
                    "expires_in":7200,
                }))
            })
            .expect(3)
            .mount(&server)
            .await;
        let sends = Arc::new(Mutex::new(Vec::new()));
        let observed = sends.clone();
        Mock::given(method("POST"))
            .and(path("/cgi-bin/message/send"))
            .respond_with(move |request: &Request| {
                let token = request
                    .url
                    .query_pairs()
                    .find(|(key, _)| key == "access_token")
                    .unwrap()
                    .1
                    .into_owned();
                let body: Value = serde_json::from_slice(&request.body).unwrap();
                observed
                    .lock()
                    .unwrap()
                    .push((token.clone(), body["text"]["content"].clone()));
                let error = match token.as_str() {
                    "PRIVATE_REJECTED_TOKEN_0" => 42001,
                    "PRIVATE_REJECTED_TOKEN_1" => 40014,
                    "PRIVATE_REJECTED_TOKEN_2" => 0,
                    _ => panic!("Unexpected authorization token"),
                };
                ResponseTemplate::new(200).set_body_json(json!({"errcode":error}))
            })
            .expect(3)
            .mount(&server)
            .await;
        engine.notify("info", "First delivery").unwrap();
        engine.process_notification_queue().await.unwrap();
        let failed = delivery(&engine);
        assert_eq!(failed.state, NotificationDeliveryState::Failed);
        assert_eq!(failed.error_code.as_deref(), Some("notification_api"));
        assert_eq!(failed.attempts, 1);
        assert_eq!(token_requests.load(Ordering::SeqCst), 2);
        assert_eq!(sends.lock().unwrap().len(), 2);

        engine.notify("info", "Second delivery").unwrap();
        engine.process_notification_queue().await.unwrap();
        let deliveries = engine.notification_deliveries(0).unwrap().items;
        assert_eq!(deliveries.len(), 2);
        assert_eq!(
            deliveries
                .iter()
                .filter(|delivery| delivery.state == NotificationDeliveryState::Sent)
                .count(),
            1
        );
        assert!(deliveries.iter().any(|delivery| {
            delivery.id == failed.id && delivery.state == NotificationDeliveryState::Failed
        }));
        assert_eq!(token_requests.load(Ordering::SeqCst), 3);
        let sends = sends.lock().unwrap();
        assert_eq!(
            sends
                .iter()
                .map(|(token, _)| token.as_str())
                .collect::<Vec<_>>(),
            vec![
                "PRIVATE_REJECTED_TOKEN_0",
                "PRIVATE_REJECTED_TOKEN_1",
                "PRIVATE_REJECTED_TOKEN_2",
            ]
        );
        assert_eq!(sends[0].1, sends[1].1);
        assert_ne!(sends[1].1, sends[2].1);
        no_secrets(&root);
    }
}

#[tokio::test]
async fn wechat_clawbot_sends_standard_ilink_text_with_sensitive_token_headers() {
    let (root, engine, _) = setup();
    let server = MockServer::start().await;
    let mut claw_config = config(NotificationChannelKind::WechatClawBot, &server.uri());
    claw_config.target = "user:wx-user-42".into();
    engine
        .save_notification_channel(
            claw_config,
            Some(credential(
                NotificationChannelKind::WechatClawBot,
                &server.uri(),
            )),
        )
        .unwrap();
    let weak = Arc::downgrade(&engine);
    Mock::given(method("POST"))
        .and(path("/ilink/bot/sendmessage"))
        .respond_with(move |request: &Request| {
            let engine = weak.upgrade().unwrap();
            assert_eq!(delivery(&engine).state, NotificationDeliveryState::Sending);
            assert_eq!(
                request.headers["authorization"],
                "Bearer PRIVATE_CLAWBOT_TOKEN"
            );
            assert_eq!(request.headers["authorizationtype"], "ilink_bot_token");
            assert!(!request.headers["x-wechat-uin"].to_str().unwrap().is_empty());
            let body: Value = serde_json::from_slice(&request.body).unwrap();
            assert_eq!(body["base_info"]["channel_version"], "1.0.2");
            assert_eq!(body["msg"]["from_user_id"], "PRIVATE_ACCOUNT_ID");
            assert_eq!(body["msg"]["to_user_id"], "wx-user-42");
            assert_eq!(body["msg"]["message_type"], 2);
            assert_eq!(
                body["msg"]["item_list"][0]["text_item"]["text"],
                "ClawBot message"
            );
            ResponseTemplate::new(204)
        })
        .expect(1)
        .mount(&server)
        .await;
    engine.notify("info", "ClawBot message").unwrap();
    engine.process_notification_queue().await.unwrap();
    assert_eq!(delivery(&engine).state, NotificationDeliveryState::Sent);
    no_secrets(&root);
}

#[tokio::test]
async fn synology_discovers_visible_users_and_form_encodes_json_once_without_losing_unicode() {
    let (root, engine, _) = setup();
    let server = MockServer::start().await;
    engine
        .save_notification_channel(
            config(NotificationChannelKind::SynologyChat, ""),
            Some(credential(
                NotificationChannelKind::SynologyChat,
                &server.uri(),
            )),
        )
        .unwrap();
    Mock::given(method("GET")).and(path("/webapi/entry.cgi")).respond_with(|request:&Request|{
        let query:HashMap<_,_>=request.url.query_pairs().collect();assert_eq!(query["token"],"PRIVATE_BOT_TOKEN");assert_eq!(query["method"],"user_list");assert_eq!(query["version"],"2");
        ResponseTemplate::new(200).set_body_json(json!({"success":true,"data":{"users":[{"user_id":7,"deleted":false},{"user_id":7,"deleted":false},{"user_id":8,"deleted":true},{"user_id":9},{"user_id":10,"deleted":false}]}}))
    }).expect(1).mount(&server).await;
    let weak = Arc::downgrade(&engine);
    Mock::given(method("POST"))
        .and(path("/webapi/entry.cgi"))
        .respond_with(move |request: &Request| {
            assert_eq!(
                delivery(&weak.upgrade().unwrap()).state,
                NotificationDeliveryState::Sending
            );
            let query: HashMap<_, _> = request.url.query_pairs().collect();
            assert_eq!(query["method"], "chatbot");
            assert_eq!(query["token"], "PRIVATE_HOOK");
            let payload = form(request);
            assert_eq!(payload["text"], "电影 🎬 & + %\n第二行");
            assert_eq!(payload["user_ids"], json!([7, 10]));
            ResponseTemplate::new(200).set_body_json(json!({"success":true}))
        })
        .expect(1)
        .mount(&server)
        .await;
    engine.notify("info", "电影 🎬 & + %\n第二行").unwrap();
    engine.process_notification_queue().await.unwrap();
    assert_eq!(delivery(&engine).state, NotificationDeliveryState::Sent);
    no_secrets(&root);
}

#[tokio::test]
async fn synology_explicit_recipient_skips_discovery_and_invalid_visible_users_never_send() {
    let (_root, engine, _vault) = setup();
    let server = MockServer::start().await;
    let mut settings = config(NotificationChannelKind::SynologyChat, "");
    settings.target = "7".into();
    engine
        .save_notification_channel(
            settings,
            Some(credential(
                NotificationChannelKind::SynologyChat,
                &server.uri(),
            )),
        )
        .unwrap();
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .respond_with(|request: &Request| {
            assert_eq!(form(request)["user_ids"], json!([7]));
            ResponseTemplate::new(200).set_body_json(json!({"success":false,"error":{"code":105}}))
        })
        .expect(1)
        .mount(&server)
        .await;
    engine.notify("info", "Explicit recipient").unwrap();
    engine.process_notification_queue().await.unwrap();
    assert_eq!(delivery(&engine).state, NotificationDeliveryState::Failed);
    for (response, state, code) in [
        (
            json!({"success":true,"data":{"users":[]}}),
            NotificationDeliveryState::Failed,
            "notification_recipient",
        ),
        (
            json!({"success":true,"data":{"users":[{"user_id":7,"deleted":true}]}}),
            NotificationDeliveryState::Failed,
            "notification_recipient",
        ),
        (
            json!({"success":true,"data":{"users":[{"user_id":"not-numeric","deleted":false}]}}),
            NotificationDeliveryState::Pending,
            "notification_prepare",
        ),
        (
            json!({"success":true,"data":{}}),
            NotificationDeliveryState::Pending,
            "notification_prepare",
        ),
        (
            json!({"success":false}),
            NotificationDeliveryState::Failed,
            "notification_api",
        ),
    ] {
        let (_root, engine, _vault) = setup();
        let server = MockServer::start().await;
        engine
            .save_notification_channel(
                config(NotificationChannelKind::SynologyChat, ""),
                Some(credential(
                    NotificationChannelKind::SynologyChat,
                    &server.uri(),
                )),
            )
            .unwrap();
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_json(response))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200))
            .expect(0)
            .mount(&server)
            .await;
        engine.notify("info", "No recipients").unwrap();
        engine.process_notification_queue().await.unwrap();
        let record = delivery(&engine);
        assert_eq!(record.state, state);
        assert_eq!(record.error_code.as_deref(), Some(code));
    }
}

#[tokio::test]
async fn voce_routes_channels_and_users_with_markdown_and_sensitive_bot_header() {
    for (target, route, response) in [
        ("42", "send_to_group/42", "123"),
        ("GID#7", "send_to_group/7", ""),
        ("UID#9", "send_to_user/9", "456"),
    ] {
        let (root, engine, _) = setup();
        let server = MockServer::start().await;
        let mut settings = config(
            NotificationChannelKind::VoceChat,
            &format!("{}/prefix", server.uri()),
        );
        settings.target = target.into();
        engine
            .save_notification_channel(
                settings,
                Some(credential(NotificationChannelKind::VoceChat, "")),
            )
            .unwrap();
        Mock::given(method("POST"))
            .and(path(format!("/prefix/api/bot/{route}")))
            .respond_with(move |request: &Request| {
                assert_eq!(request.headers["x-api-key"], "PRIVATE_API_KEY");
                assert_eq!(
                    request.headers["content-type"],
                    "text/markdown; charset=utf-8"
                );
                assert_eq!(
                    std::str::from_utf8(&request.body).unwrap(),
                    "**MoviePilot Desktop**\n电影 🎬 & + %"
                );
                ResponseTemplate::new(200).set_body_string(response)
            })
            .expect(1)
            .mount(&server)
            .await;
        engine.notify("info", "电影 🎬 & + %").unwrap();
        engine.process_notification_queue().await.unwrap();
        assert_eq!(delivery(&engine).state, NotificationDeliveryState::Sent);
        no_secrets(&root);
    }
}

#[tokio::test]
async fn feishu_uses_app_tokens_typed_recipients_json_content_and_stable_ids_with_shared_cache() {
    for (kind, wire) in [
        (FeishuRecipientType::ChatId, "chat_id"),
        (FeishuRecipientType::OpenId, "open_id"),
        (FeishuRecipientType::UserId, "user_id"),
    ] {
        let (root, engine, _) = setup();
        let server = MockServer::start().await;
        let mut settings = config(
            NotificationChannelKind::Feishu,
            &format!("{}/prefix", server.uri()),
        );
        settings.feishu_recipient_type = kind;
        settings.target = "recipient_42".into();
        engine
            .save_notification_channel(
                settings,
                Some(credential(NotificationChannelKind::Feishu, "")),
            )
            .unwrap();
        Mock::given(method("POST"))
            .and(path(
                "/prefix/open-apis/auth/v3/tenant_access_token/internal",
            ))
            .respond_with(|request: &Request| {
                assert_eq!(
                    serde_json::from_slice::<Value>(&request.body).unwrap(),
                    json!({"app_id":"PRIVATE_APP_ID","app_secret":"PRIVATE_APP_SECRET"})
                );
                ResponseTemplate::new(200).set_body_json(
                    json!({"code":0,"tenant_access_token":"PRIVATE_ACCESS_TOKEN","expire":7200}),
                )
            })
            .expect(1)
            .mount(&server)
            .await;
        let weak = Arc::downgrade(&engine);
        Mock::given(method("POST"))
            .and(path("/prefix/open-apis/im/v1/messages"))
            .respond_with(move |request: &Request| {
                assert_eq!(
                    request.headers["authorization"],
                    "Bearer PRIVATE_ACCESS_TOKEN"
                );
                assert_eq!(
                    request
                        .url
                        .query_pairs()
                        .find(|(key, _)| key == "receive_id_type")
                        .unwrap()
                        .1,
                    wire
                );
                let payload: Value = serde_json::from_slice(&request.body).unwrap();
                assert_eq!(payload["receive_id"], "recipient_42");
                assert_eq!(payload["msg_type"], "text");
                assert_eq!(
                    serde_json::from_str::<Value>(payload["content"].as_str().unwrap()).unwrap()
                        ["text"],
                    "电影 🎬\n\"test\""
                );
                let record = weak
                    .upgrade()
                    .unwrap()
                    .notification_deliveries(0)
                    .unwrap()
                    .items
                    .into_iter()
                    .find(|d| d.notification_id == payload["uuid"])
                    .unwrap();
                assert_eq!(record.state, NotificationDeliveryState::Sending);
                ResponseTemplate::new(200)
                    .set_body_json(json!({"code":0,"data":{"message_id":"om_42"}}))
            })
            .expect(4)
            .mount(&server)
            .await;
        for _ in 0..4 {
            engine.notify("info", "电影 🎬\n\"test\"").unwrap();
        }
        engine.process_notification_queue().await.unwrap();
        let deliveries = engine.notification_deliveries(0).unwrap().items;
        assert!(
            deliveries
                .iter()
                .all(|d| d.state == NotificationDeliveryState::Sent),
            "recipient={wire}; deliveries={:?}; request_paths={:?}",
            deliveries
                .iter()
                .map(|delivery| (
                    delivery.state,
                    delivery.error_code.as_deref(),
                    delivery.attempts,
                ))
                .collect::<Vec<_>>(),
            server
                .received_requests()
                .await
                .unwrap()
                .iter()
                .map(|request| request.url.path().to_owned())
                .collect::<Vec<_>>(),
        );
        no_secrets(&root);
    }
}

#[tokio::test]
async fn feishu_explicit_expiry_refreshes_once_with_same_message_uuid_and_other_failures_do_not_repeat(
) {
    for (status, memory_cache) in [(200, true), (401, true), (200, false), (401, false)] {
        let (_root, engine, _vault) = setup();
        let mut settings = engine.settings().unwrap();
        settings.memory_cache = memory_cache;
        engine.save_settings(settings).unwrap();
        let server = MockServer::start().await;
        engine
            .save_notification_channel(
                config(NotificationChannelKind::Feishu, &server.uri()),
                Some(credential(NotificationChannelKind::Feishu, "")),
            )
            .unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let count = calls.clone();
        Mock::given(path("/open-apis/auth/v3/tenant_access_token/internal")).respond_with(move|_:&Request|{let n=count.fetch_add(1,Ordering::SeqCst);ResponseTemplate::new(200).set_body_json(json!({"code":0,"tenant_access_token":format!("PRIVATE_TOKEN_{n}"),"expire":7200}))}).expect(2).mount(&server).await;
        let messages = Arc::new(Mutex::new(Vec::new()));
        let sent = messages.clone();
        Mock::given(path("/open-apis/im/v1/messages"))
            .respond_with(move |request: &Request| {
                let mut requests = sent.lock().unwrap();
                let first = requests.is_empty();
                requests.push(request.clone());
                if first {
                    ResponseTemplate::new(status).set_body_json(json!({"code":99991663}))
                } else {
                    assert_eq!(request.headers["authorization"], "Bearer PRIVATE_TOKEN_1");
                    ResponseTemplate::new(200)
                        .set_body_json(json!({"code":0,"data":{"message_id":"om_1"}}))
                }
            })
            .expect(2)
            .mount(&server)
            .await;
        engine.notify("info", "Stable message").unwrap();
        engine.process_notification_queue().await.unwrap();
        assert_eq!(delivery(&engine).state, NotificationDeliveryState::Sent);
        assert_eq!(delivery(&engine).attempts, 1);
        let requests = messages.lock().unwrap();
        assert_eq!(requests[0].body, requests[1].body);
    }
    for (response, status, state, code) in [
        (
            json!({"code":99991661}),
            401,
            NotificationDeliveryState::Failed,
            "authentication",
        ),
        (
            json!({"code":99991400}),
            200,
            NotificationDeliveryState::Pending,
            "notification_rate_limit",
        ),
        (
            json!({"code":230002}),
            200,
            NotificationDeliveryState::Failed,
            "notification_api",
        ),
        (
            json!({"code":0,"data":{}}),
            200,
            NotificationDeliveryState::Uncertain,
            "notification_response",
        ),
        (
            json!({"code":0,"data":{"message_id":"om_1"}}),
            500,
            NotificationDeliveryState::Uncertain,
            "notification_uncertain",
        ),
    ] {
        let (_root, engine, _vault) = setup();
        let server = MockServer::start().await;
        engine
            .save_notification_channel(
                config(NotificationChannelKind::Feishu, &server.uri()),
                Some(credential(NotificationChannelKind::Feishu, "")),
            )
            .unwrap();
        let attempts = if code == "authentication" { 2 } else { 1 };
        Mock::given(path("/open-apis/auth/v3/tenant_access_token/internal"))
            .respond_with(ResponseTemplate::new(200).set_body_json(
                json!({"code":0,"tenant_access_token":"PRIVATE_TOKEN","expire":7200}),
            ))
            .expect(attempts)
            .mount(&server)
            .await;
        Mock::given(path("/open-apis/im/v1/messages"))
            .respond_with(ResponseTemplate::new(status).set_body_json(response))
            .expect(attempts)
            .mount(&server)
            .await;
        engine.notify("info", "Failure classification").unwrap();
        engine.process_notification_queue().await.unwrap();
        engine.process_notification_queue().await.unwrap();
        let record = delivery(&engine);
        assert_eq!(record.state, state);
        assert_eq!(record.error_code.as_deref(), Some(code));
    }
}

#[tokio::test]
async fn feishu_preparation_failure_and_cancellation_cannot_send_a_message() {
    for (response, code, state) in [
        (
            ResponseTemplate::new(500),
            "notification_prepare",
            NotificationDeliveryState::Pending,
        ),
        (
            ResponseTemplate::new(401),
            "authentication",
            NotificationDeliveryState::Failed,
        ),
        (
            ResponseTemplate::new(200)
                .set_body_json(json!({"code":10003,"msg":"PRIVATE_APP_SECRET"})),
            "authentication",
            NotificationDeliveryState::Failed,
        ),
        (
            ResponseTemplate::new(200).set_body_string("not json"),
            "notification_prepare",
            NotificationDeliveryState::Pending,
        ),
        (
            ResponseTemplate::new(200)
                .set_body_json(json!({"code":0,"tenant_access_token":"PRIVATE_TOKEN","expire":0})),
            "notification_prepare",
            NotificationDeliveryState::Pending,
        ),
        (
            ResponseTemplate::new(200).set_body_string("x".repeat(65537)),
            "notification_prepare",
            NotificationDeliveryState::Pending,
        ),
    ] {
        let (root, engine, _) = setup();
        let server = MockServer::start().await;
        engine
            .save_notification_channel(
                config(NotificationChannelKind::Feishu, &server.uri()),
                Some(credential(NotificationChannelKind::Feishu, "")),
            )
            .unwrap();
        Mock::given(path("/open-apis/auth/v3/tenant_access_token/internal"))
            .respond_with(response)
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(path("/open-apis/im/v1/messages"))
            .respond_with(ResponseTemplate::new(200))
            .expect(0)
            .mount(&server)
            .await;
        engine.notify("info", "Cannot prepare").unwrap();
        engine.process_notification_queue().await.unwrap();
        let record = delivery(&engine);
        assert_eq!(record.error_code.as_deref(), Some(code));
        assert_eq!(record.state, state);
        no_secrets(&root);
    }
    let (root, engine, vault) = setup();
    let server = MockServer::start().await;
    engine
        .save_notification_channel(
            config(NotificationChannelKind::Feishu, &server.uri()),
            Some(credential(NotificationChannelKind::Feishu, "")),
        )
        .unwrap();
    Mock::given(path("/open-apis/auth/v3/tenant_access_token/internal"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(
                    json!({"code":0,"tenant_access_token":"PRIVATE_TOKEN","expire":7200}),
                )
                .set_delay(Duration::from_secs(5)),
        )
        .expect(1)
        .mount(&server)
        .await;
    engine
        .notify("info", "Cancel during authentication")
        .unwrap();
    let id = delivery(&engine).id;
    let runner = engine.clone();
    let work = tokio::spawn(async move { runner.process_notification_queue().await });
    wait_request(&server).await;
    engine.cancel_notification_delivery(&id).unwrap();
    work.await.unwrap().unwrap();
    assert_eq!(
        delivery(&engine).state,
        NotificationDeliveryState::Uncertain
    );
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
    drop(engine);
    let engine = Engine::with_vault(root.path(), vault).unwrap();
    engine.process_notification_queue().await.unwrap();
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
}

#[tokio::test]
async fn feishu_token_lifetime_and_channel_revisions_do_not_reuse_old_app_credentials() {
    let (root, engine, vault) = setup();
    let server = MockServer::start().await;
    let channel = engine
        .save_notification_channel(
            config(NotificationChannelKind::Feishu, &server.uri()),
            Some(credential(NotificationChannelKind::Feishu, "")),
        )
        .unwrap();
    let count = Arc::new(AtomicUsize::new(0));
    let fetched = count.clone();
    Mock::given(path("/open-apis/auth/v3/tenant_access_token/internal")).respond_with(move|request:&Request|{
        let n=fetched.fetch_add(1,Ordering::SeqCst);let body:Value=serde_json::from_slice(&request.body).unwrap();assert_eq!(body["app_secret"],if n<2{"PRIVATE_APP_SECRET"}else{"PRIVATE_NEW_APP_SECRET"});
        ResponseTemplate::new(200).set_body_json(json!({"code":0,"tenant_access_token":format!("PRIVATE_TOKEN_{n}"),"expire":if n==0{1}else{7200}}))
    }).expect(4).mount(&server).await;
    Mock::given(path("/open-apis/im/v1/messages"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"code":0,"data":{"message_id":"om_1"}})),
        )
        .expect(4)
        .mount(&server)
        .await;
    engine.notify("info", "First").unwrap();
    engine.process_notification_queue().await.unwrap();
    tokio::time::sleep(Duration::from_millis(1100)).await;
    engine.notify("info", "Expired").unwrap();
    engine.process_notification_queue().await.unwrap();
    let mut secret = credential(NotificationChannelKind::Feishu, "");
    secret.app_secret = "PRIVATE_NEW_APP_SECRET".into();
    engine
        .save_notification_channel(channel.config, Some(secret))
        .unwrap();
    engine.notify("info", "Changed credentials").unwrap();
    engine.process_notification_queue().await.unwrap();
    no_secrets(&root);
    drop(engine);
    let engine = Engine::with_vault(root.path(), vault).unwrap();
    engine.notify("info", "After restart").unwrap();
    engine.process_notification_queue().await.unwrap();
    assert_eq!(count.load(Ordering::SeqCst), 4);
}

#[tokio::test]
async fn enterprise_validation_rejects_incomplete_credentials_bad_targets_and_oversized_messages() {
    let (_root, engine, _vault) = setup();
    for target in [
        "../7",
        "UID#-1",
        "GID#0",
        "GID#7/../../api",
        "UID#9223372036854775808",
    ] {
        let mut settings = config(NotificationChannelKind::VoceChat, "https://chat.test");
        settings.target = target.into();
        assert_eq!(
            engine
                .save_notification_channel(settings, None)
                .unwrap_err()
                .code,
            "notification_configuration"
        );
    }
    for (kind, secret) in [
        (
            NotificationChannelKind::DingTalk,
            NotificationCredential {
                webhook_url: "https://api.test/hook?sign=STALE&timestamp=0".into(),
                ..Default::default()
            },
        ),
        (
            NotificationChannelKind::DingTalk,
            NotificationCredential {
                signing_secret: "PRIVATE_SECRET".into(),
                ..Default::default()
            },
        ),
        (
            NotificationChannelKind::SynologyChat,
            NotificationCredential {
                webhook_url: "https://chat.test/hook".into(),
                ..Default::default()
            },
        ),
        (
            NotificationChannelKind::Feishu,
            NotificationCredential {
                app_id: "PRIVATE_ID".into(),
                ..Default::default()
            },
        ),
        (
            NotificationChannelKind::VoceChat,
            NotificationCredential {
                token: "PRIVATE_KEY".into(),
                signing_secret: "PRIVATE_SECRET".into(),
                ..Default::default()
            },
        ),
    ] {
        assert_eq!(
            engine
                .save_notification_channel(config(kind, "https://api.test"), Some(secret))
                .unwrap_err()
                .code,
            "notification_configuration"
        );
    }
    for kind in [
        NotificationChannelKind::DingTalk,
        NotificationChannelKind::Feishu,
        NotificationChannelKind::VoceChat,
        NotificationChannelKind::SynologyChat,
    ] {
        let (_root, engine, _vault) = setup();
        let server = MockServer::start().await;
        let mut settings = config(kind, &server.uri());
        if kind == NotificationChannelKind::SynologyChat {
            settings.target = "7".into();
        }
        engine
            .save_notification_channel(settings, Some(credential(kind, &server.uri())))
            .unwrap();
        engine.notify("info", &"🎬".repeat(20000)).unwrap();
        engine.process_notification_queue().await.unwrap();
        let record = delivery(&engine);
        assert_eq!(record.state, NotificationDeliveryState::Failed);
        assert_eq!(
            record.error_code.as_deref(),
            Some("notification_message_size")
        );
        assert!(server.received_requests().await.unwrap().is_empty());
    }
}

#[tokio::test]
async fn enterprise_http_failures_never_follow_redirects_or_repeat_ambiguous_writes() {
    for kind in [
        NotificationChannelKind::DingTalk,
        NotificationChannelKind::Feishu,
        NotificationChannelKind::SynologyChat,
        NotificationChannelKind::VoceChat,
    ] {
        for (status, body, code, state) in [
            (
                302,
                "",
                "notification_uncertain",
                NotificationDeliveryState::Uncertain,
            ),
            (
                500,
                "PRIVATE_PROVIDER_DETAILS",
                "notification_uncertain",
                NotificationDeliveryState::Uncertain,
            ),
            (
                200,
                "<html>login</html>",
                "notification_response",
                NotificationDeliveryState::Uncertain,
            ),
            (
                401,
                "PRIVATE_PROVIDER_DETAILS",
                "authentication",
                NotificationDeliveryState::Failed,
            ),
            (
                429,
                "PRIVATE_PROVIDER_DETAILS",
                "notification_rate_limit",
                NotificationDeliveryState::Pending,
            ),
        ] {
            let (root, engine, _) = setup();
            let server = MockServer::start().await;
            let redirect = MockServer::start().await;
            let mut settings = config(kind, &server.uri());
            if kind == NotificationChannelKind::SynologyChat {
                settings.target = "7".into();
            }
            engine
                .save_notification_channel(settings, Some(credential(kind, &server.uri())))
                .unwrap();
            let route = match kind {
                NotificationChannelKind::DingTalk => "/robot/send",
                NotificationChannelKind::Feishu => "/open-apis/im/v1/messages",
                NotificationChannelKind::SynologyChat => "/webapi/entry.cgi",
                _ => "/api/bot/send_to_group/42",
            };
            if kind == NotificationChannelKind::Feishu {
                Mock::given(path("/open-apis/auth/v3/tenant_access_token/internal"))
                    .respond_with(ResponseTemplate::new(200).set_body_json(
                        json!({"code":0,"tenant_access_token":"PRIVATE_TOKEN","expire":7200}),
                    ))
                    .expect(1)
                    .mount(&server)
                    .await;
            }
            Mock::given(method("POST"))
                .and(path(route))
                .respond_with(
                    ResponseTemplate::new(status)
                        .insert_header("Location", format!("{}/stolen", redirect.uri()))
                        .set_body_string(body),
                )
                .expect(1)
                .mount(&server)
                .await;
            engine.notify("info", "Response review").unwrap();
            engine.process_notification_queue().await.unwrap();
            engine.process_notification_queue().await.unwrap();
            let record = delivery(&engine);
            assert_eq!(record.state, state, "{kind:?} HTTP {status}");
            assert_eq!(record.error_code.as_deref(), Some(code));
            assert!(redirect.received_requests().await.unwrap().is_empty());
            no_secrets(&root);
        }
    }
}

#[tokio::test]
async fn preparation_timeouts_can_retry_but_message_timeouts_require_review() {
    let mut tasks = tokio::task::JoinSet::new();
    for (kind, preparing) in [
        (NotificationChannelKind::Feishu, true),
        (NotificationChannelKind::Feishu, false),
        (NotificationChannelKind::SynologyChat, true),
    ] {
        tasks.spawn(async move {
            let (_root, engine, _vault) = setup();
            let server = MockServer::start().await;
            engine
                .save_notification_channel(
                    config(kind, &server.uri()),
                    Some(credential(kind, &server.uri())),
                )
                .unwrap();
            let auth = ResponseTemplate::new(200).set_body_json(
                json!({"code":0,"tenant_access_token":"PRIVATE_TOKEN","expire":7200}),
            );
            if kind == NotificationChannelKind::Feishu {
                Mock::given(path("/open-apis/auth/v3/tenant_access_token/internal"))
                    .respond_with(if preparing {
                        auth.set_delay(Duration::from_secs(5))
                    } else {
                        auth
                    })
                    .expect(1)
                    .mount(&server)
                    .await;
                Mock::given(path("/open-apis/im/v1/messages"))
                    .respond_with(
                        ResponseTemplate::new(200)
                            .set_body_json(json!({"code":0,"data":{"message_id":"om_1"}}))
                            .set_delay(Duration::from_secs(5)),
                    )
                    .expect(if preparing { 0 } else { 1 })
                    .mount(&server)
                    .await;
            } else {
                Mock::given(method("GET"))
                    .respond_with(ResponseTemplate::new(200).set_delay(Duration::from_secs(5)))
                    .expect(1)
                    .mount(&server)
                    .await;
                Mock::given(method("POST"))
                    .respond_with(ResponseTemplate::new(200))
                    .expect(0)
                    .mount(&server)
                    .await;
            }
            engine.notify("info", "Timeout classification").unwrap();
            engine.process_notification_queue().await.unwrap();
            let record = delivery(&engine);
            assert_eq!(
                record.state,
                if preparing {
                    NotificationDeliveryState::Pending
                } else {
                    NotificationDeliveryState::Uncertain
                }
            );
            assert_eq!(
                record.error_code.as_deref(),
                Some(if preparing {
                    "notification_prepare"
                } else {
                    "notification_uncertain"
                })
            );
            engine.process_notification_queue().await.unwrap();
        });
    }
    while let Some(result) = tasks.join_next().await {
        result.unwrap();
    }
}

#[tokio::test]
async fn complete_credential_sets_rotate_clear_and_keep_legacy_channel_documents_readable() {
    let (root, engine, vault) = setup();
    let server = MockServer::start().await;
    let channel = engine
        .save_notification_channel(
            config(NotificationChannelKind::Feishu, &server.uri()),
            Some(credential(NotificationChannelKind::Feishu, "")),
        )
        .unwrap();
    let mut changed = channel.config;
    changed.target = "new_recipient".into();
    let retained = engine.save_notification_channel(changed, None).unwrap();
    assert!(retained.credential_saved);
    assert_eq!(vault.0.lock().unwrap().len(), 1);
    assert_eq!(
        engine
            .save_notification_channel(
                retained.config.clone(),
                Some(NotificationCredential {
                    app_id: "PRIVATE_REPLACEMENT_ID".into(),
                    ..Default::default()
                })
            )
            .unwrap_err()
            .code,
        "notification_configuration"
    );
    assert_eq!(
        engine.notification_channels().unwrap()[0].revision,
        retained.revision
    );
    let cleared = engine
        .save_notification_channel(retained.config, Some(NotificationCredential::default()))
        .unwrap();
    assert!(!cleared.credential_saved);
    assert!(vault.0.lock().unwrap().is_empty());
    engine
        .test_notification_channel(&cleared.config.id)
        .unwrap();
    engine.process_notification_queue().await.unwrap();
    assert_eq!(delivery(&engine).error_code.as_deref(), Some("credentials"));
    assert!(server.received_requests().await.unwrap().is_empty());
    let slack = engine
        .save_notification_channel(config(NotificationChannelKind::Slack, &server.uri()), None)
        .unwrap();
    let mut old = serde_json::to_value(&slack).unwrap();
    old["config"]
        .as_object_mut()
        .unwrap()
        .remove("feishu_recipient_type");
    old["credential_saved"] = json!(true);
    engine
        .db
        .put("notification_channels", &slack.config.id, &old)
        .unwrap();
    vault
        .set(
            &format!(
                "notification_credential:{}:{}",
                slack.config.id, slack.revision
            ),
            r#"{"token":"PRIVATE_LEGACY_TOKEN","webhook_url":""}"#,
        )
        .unwrap();
    drop(engine);
    let engine = Engine::with_vault(root.path(), vault).unwrap();
    Mock::given(method("POST"))
        .and(path("/chat.postMessage"))
        .respond_with(|request: &Request| {
            assert_eq!(
                request.headers["authorization"],
                "Bearer PRIVATE_LEGACY_TOKEN"
            );
            ResponseTemplate::new(200).set_body_json(json!({"ok":true}))
        })
        .expect(1)
        .mount(&server)
        .await;
    engine.test_notification_channel(&slack.config.id).unwrap();
    engine.process_notification_queue().await.unwrap();
    assert!(engine
        .notification_deliveries(0)
        .unwrap()
        .items
        .iter()
        .any(|record| record.channel_id == slack.config.id
            && record.state == NotificationDeliveryState::Sent));
    no_secrets(&root);
}
