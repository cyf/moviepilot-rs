use moviepilot_core::{
    callbacks::{CallbackConfig, CallbackReceiptState},
    media_server::connections::MediaServerConfig,
    vault::Vault,
    AppError, Engine, Result,
};
use reqwest::{multipart, StatusCode};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    net::TcpListener,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

const TOKEN: &str = "fixture-callback-access-token-private";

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
            .ok_or_else(|| AppError::new("credentials", "The fixture credential is unavailable."))
    }

    fn set(&self, key: &str, value: &str) -> Result<()> {
        if self.fail.load(Ordering::Relaxed) {
            return Err(AppError::new(
                "credential_store",
                "The fixture vault is unavailable.",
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

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

#[tokio::test]
async fn seerr_applies_tv_approvals_atomically_and_preserves_existing_seasons() {
    use wiremock::{matchers::path, Mock, MockServer, ResponseTemplate};

    let fixture = Fixture::new();
    let tmdb = MockServer::start().await;
    Mock::given(path("/tv/42"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id":42,"name":"Series","original_name":"Series","first_air_date":"2020-01-01"
        })))
        .mount(&tmdb)
        .await;
    let mut settings = fixture.engine.settings().unwrap();
    settings.tmdb_url = tmdb.uri();
    fixture.engine.save_settings(settings).unwrap();
    fixture
        .engine
        .set_secret("tmdb_token", "fixture-token")
        .unwrap();

    let config = fixture.engine.mcp_state().unwrap().config;
    let accounts = moviepilot_core::accounts::Accounts::new(&fixture.engine.db);
    use moviepilot_core::accounts::Access;
    let owner = accounts
        .initialize("fixture-owner", "fixture-only long passphrase")
        .unwrap();
    let remote = accounts
        .issue_token(
            owner.id,
            Access::Rest {
                operations: ["compatibility_api".into()].into(),
            },
            chrono::TimeDelta::hours(1),
        )
        .unwrap();
    let mut config = config;
    config.enabled = true;
    config.port = free_port();
    let url = format!("http://127.0.0.1:{}/api/v1/subscribe/seerr", config.port);
    assert!(
        fixture
            .engine
            .save_mcp_config(config)
            .await
            .unwrap()
            .running
    );

    let send = || {
        fixture
            .http
            .post(&url)
            .header("Authorization", &remote.token)
            .json(&json!({
                "notification_type":"MEDIA_APPROVED","subject":"Series",
                "media":{"tmdbId":"42","media_type":"tv"},
                "extra":[{"name":"Requested Seasons","value":"2, 1, 2, 0"}]
            }))
            .send()
    };
    fixture
        .engine
        .db
        .inject_failure(Some(moviepilot_core::db::WriteFailure {
            reject_put: Some(("subscriptions".into(), Some("tv:42:2".into()))),
            ..Default::default()
        }));
    assert_eq!(send().await.unwrap().status(), StatusCode::BAD_GATEWAY);
    assert!(fixture.engine.subscriptions().unwrap().is_empty());
    fixture.engine.db.inject_failure(None);

    let reply: Value = send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(reply["success"], true);
    let mut seasons = fixture.engine.subscriptions().unwrap();
    seasons.sort_by_key(|sub| sub.season);
    assert_eq!(
        seasons.iter().map(|sub| sub.season).collect::<Vec<_>>(),
        [Some(0), Some(1), Some(2)]
    );
    let mut paused = seasons.remove(1);
    paused.enabled = false;
    fixture.engine.save_subscription(paused).unwrap();
    send().await.unwrap().error_for_status().unwrap();
    let mut seasons = fixture.engine.subscriptions().unwrap();
    seasons.sort_by_key(|sub| sub.season);
    assert_eq!(seasons.len(), 3);
    assert!(!seasons[1].enabled);
}

struct Fixture {
    root: tempfile::TempDir,
    vault: Arc<MemoryVault>,
    engine: Arc<Engine>,
    http: reqwest::Client,
}

impl Fixture {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let vault = Arc::new(MemoryVault::default());
        let engine = Engine::with_vault(root.path(), vault.clone()).unwrap();
        for (name, kind) in [
            ("Emby primary", "emby"),
            ("Plex primary", "plex"),
            ("Jellyfin primary", "jellyfin"),
        ] {
            engine
                .save_media_server_connection(
                    MediaServerConfig {
                        id: String::new(),
                        revision: String::new(),
                        name: name.into(),
                        kind: kind.into(),
                        url: "http://127.0.0.1:9".into(),
                        enabled: true,
                        sync_enabled: false,
                        sync_interval_minutes: 30,
                        sync_libraries: vec![],
                        scan_paths: None,
                    },
                    Some("provider-token-fixture".into()),
                )
                .unwrap();
        }
        Self {
            root,
            vault,
            engine,
            http: reqwest::Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(5))
                .build()
                .unwrap(),
        }
    }

    async fn enable(&self) -> String {
        let mut config = self.engine.media_server_callbacks().unwrap().config;
        config.enabled = true;
        config.port = free_port();
        self.engine
            .save_media_server_callbacks(config, Some(TOKEN.into()))
            .await
            .unwrap()
            .endpoint
            .unwrap()
    }

    fn count(&self) -> u32 {
        self.engine.media_server_callback_receipts(1).unwrap().total
    }
}

#[tokio::test]
async fn listener_is_disabled_by_default_and_configuration_is_revisioned_and_secret() {
    let fixture = Fixture::new();
    let defaults = fixture.engine.media_server_callbacks().unwrap();
    assert!(!defaults.config.enabled && !defaults.running && !defaults.token_saved);
    assert_eq!(defaults.config.bind_address, "127.0.0.1");
    assert_eq!(defaults.config.port, 33262);
    assert!(defaults.endpoint.is_none());
    let mut enabled = defaults.config.clone();
    enabled.enabled = true;
    assert_eq!(
        fixture
            .engine
            .save_media_server_callbacks(enabled, None)
            .await
            .unwrap_err()
            .code,
        "callback_credential"
    );
    for (address, port) in [
        ("localhost", 33262),
        ("224.0.0.1", 33262),
        ("127.0.0.1", 80),
    ] {
        let config = CallbackConfig {
            bind_address: address.into(),
            port,
            ..defaults.config.clone()
        };
        assert_eq!(
            fixture
                .engine
                .save_media_server_callbacks(config, None)
                .await
                .unwrap_err()
                .code,
            "callback_validation"
        );
    }
    let rotated = fixture
        .engine
        .rotate_media_server_callback_token("")
        .await
        .unwrap();
    assert_eq!(rotated.token.len(), 64);
    assert!(
        rotated.status.token_saved && !rotated.status.running && !rotated.status.config.enabled
    );
    assert_eq!(
        fixture
            .engine
            .save_media_server_callbacks(defaults.config, None)
            .await
            .unwrap_err()
            .code,
        "callback_changed"
    );
    let stored: Value = fixture
        .engine
        .db
        .get("media_server_callbacks", "server")
        .unwrap()
        .unwrap();
    assert!(!stored.to_string().contains(&rotated.token));
    assert!(fixture
        .vault
        .values
        .lock()
        .unwrap()
        .keys()
        .any(|key| key.starts_with("media_server_callback_token:")));
    assert!(fixture
        .engine
        .authorize_media_server_callback(&rotated.token)
        .is_err());
    fixture.engine.stop_media_server_callbacks().await.unwrap();
}

#[tokio::test]
async fn explicitly_enabled_wildcard_bind_reports_a_usable_local_endpoint() {
    let fixture = Fixture::new();
    let config = CallbackConfig {
        enabled: true,
        bind_address: "0.0.0.0".into(),
        port: free_port(),
        ..fixture.engine.media_server_callbacks().unwrap().config
    };
    let status = fixture
        .engine
        .save_media_server_callbacks(config, Some(TOKEN.into()))
        .await
        .unwrap();
    assert_eq!(status.config.bind_address, "0.0.0.0");
    assert_eq!(
        status.endpoint,
        Some(format!(
            "http://127.0.0.1:{}/api/v1/webhook/",
            status.config.port
        ))
    );
    assert_eq!(
        fixture
            .http
            .get(status.endpoint.unwrap())
            .header("X-API-KEY", TOKEN)
            .query(&[("Event", "library.changed")])
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    fixture.engine.stop_media_server_callbacks().await.unwrap();
}

#[tokio::test]
async fn upstream_http_envelopes_are_acknowledged_queued_and_processed_without_storing_credentials()
{
    let fixture = Fixture::new();
    let endpoint = fixture.enable().await;
    let emby = json!({"Event":"playback.start","Item":{"Type":"Movie","Name":"Emby film","Id":"10","ProviderIds":{"Tmdb":"42"}}});
    let plex = json!({"event":"media.play","Metadata":{"type":"movie","title":"Plex film","Guid":[{"id":"tmdb://42"}]}});
    let jellyfin = json!({"NotificationType":"PlaybackStart","ItemType":"Movie","Name":"Jellyfin film","ItemId":"30","Provider_tmdb":"42"});
    for response in [
        fixture
            .http
            .post(&endpoint)
            .query(&[("source", "Emby primary"), ("token", TOKEN)])
            .form(&[("data", emby.to_string())])
            .send()
            .await
            .unwrap(),
        fixture
            .http
            .post(&endpoint)
            .query(&[("source", "Plex primary")])
            .header("X-API-KEY", TOKEN)
            .form(&[("payload", plex.to_string())])
            .send()
            .await
            .unwrap(),
        fixture
            .http
            .post(&endpoint)
            .query(&[("source", "Plex primary")])
            .header("X-API-KEY", TOKEN)
            .multipart(
                multipart::Form::new()
                    .text("payload", plex.to_string())
                    .part(
                        "thumb",
                        multipart::Part::bytes(vec![0xff, 0, 0xfe])
                            .file_name("poster.jpg")
                            .mime_str("image/jpeg")
                            .unwrap(),
                    ),
            )
            .send()
            .await
            .unwrap(),
        fixture
            .http
            .post(&endpoint)
            .query(&[("source", "Jellyfin primary")])
            .header("X-API-KEY", TOKEN)
            .json(&jellyfin)
            .send()
            .await
            .unwrap(),
        fixture
            .http
            .get(&endpoint)
            .query(&[
                ("source", "Emby primary"),
                ("token", TOKEN),
                ("Event", "library.changed"),
            ])
            .send()
            .await
            .unwrap(),
        fixture
            .http
            .get(endpoint.replace("/api/v1/webhook/", "/webhook/"))
            .header("X-API-KEY", TOKEN)
            .query(&[("Event", "library.changed")])
            .send()
            .await
            .unwrap(),
    ] {
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()["cache-control"], "no-store");
        assert_eq!(
            response.json::<Value>().await.unwrap(),
            json!({"success":true})
        );
    }
    let queued = fixture.engine.media_server_callback_receipts(1).unwrap();
    assert_eq!(queued.total, 6);
    assert!(queued
        .items
        .iter()
        .all(|receipt| receipt.state == CallbackReceiptState::Pending));
    let inputs = fixture.engine.db.list::<Value>("callback_inputs").unwrap();
    assert_eq!(inputs.len(), 6);
    let serialized = serde_json::to_string(&inputs).unwrap();
    assert!(!serialized.contains(TOKEN));
    assert!(!serialized.contains("provider-token-fixture"));
    assert!(!serialized.contains("poster.jpg"));
    fixture
        .engine
        .process_media_server_callbacks()
        .await
        .unwrap();
    let completed = fixture.engine.media_server_callback_receipts(1).unwrap();
    assert!(
        completed
            .items
            .iter()
            .all(|receipt| receipt.state == CallbackReceiptState::Processed),
        "{completed:?}"
    );
    assert!(completed
        .items
        .iter()
        .all(|receipt| receipt.events.len() == 1));
    assert!(completed
        .items
        .iter()
        .any(|receipt| receipt.events[0].channel == "jellyfin"));
    assert!(completed
        .items
        .iter()
        .any(|receipt| receipt.events[0].channel == "plex"));
    assert!(fixture
        .engine
        .db
        .list::<Value>("callback_inputs")
        .unwrap()
        .is_empty());
    fixture.engine.stop_media_server_callbacks().await.unwrap();
}

#[tokio::test]
async fn header_credentials_override_query_and_duplicate_or_unauthenticated_requests_do_not_queue()
{
    let fixture = Fixture::new();
    let endpoint = fixture.enable().await;
    for request in [
        fixture.http.post(&endpoint).body("not-json"),
        fixture
            .http
            .post(&endpoint)
            .header("X-API-KEY", "wrong")
            .query(&[("token", TOKEN)])
            .body("not-json"),
        fixture
            .http
            .post(&endpoint)
            .header("X-API-KEY", TOKEN)
            .query(&[("token", TOKEN), ("token", TOKEN)]),
        fixture
            .http
            .post(&endpoint)
            .header("X-API-KEY", TOKEN)
            .header("X-API-KEY", TOKEN),
    ] {
        assert_eq!(
            request.send().await.unwrap().status(),
            StatusCode::UNAUTHORIZED
        );
    }
    assert_eq!(fixture.count(), 0);
    let response = fixture
        .http
        .get(&endpoint)
        .header("X-API-KEY", TOKEN)
        .query(&[("token", "wrong"), ("Event", "library.changed")])
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(fixture.count(), 1);
    let response = fixture
        .http
        .get(&endpoint)
        .header("X-API-KEY", TOKEN)
        .header("Origin", "http://localhost")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert!(!response
        .headers()
        .contains_key("access-control-allow-origin"));
    assert_eq!(
        fixture
            .http
            .request(reqwest::Method::OPTIONS, &endpoint)
            .header("X-API-KEY", TOKEN)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::METHOD_NOT_ALLOWED
    );
    assert_eq!(fixture.count(), 1);
    fixture.engine.stop_media_server_callbacks().await.unwrap();
}

#[tokio::test]
async fn authenticated_malformed_oversized_and_unknown_source_deliveries_get_success_and_rejected_receipts(
) {
    let fixture = Fixture::new();
    let endpoint = fixture.enable().await;
    let payload = json!({"NotificationType":"PlaybackStart"});
    for request in [
        fixture
            .http
            .post(&endpoint)
            .header("X-API-KEY", TOKEN)
            .header("Content-Type", "application/json")
            .body("{"),
        fixture
            .http
            .post(&endpoint)
            .header("X-API-KEY", TOKEN)
            .header("Content-Type", "application/json")
            .body("x".repeat(1024 * 1024 + 1)),
        fixture
            .http
            .post(&endpoint)
            .header("X-API-KEY", TOKEN)
            .header("Content-Type", "multipart/form-data; boundary=fixture")
            .body("--fixture\r\nmalformed"),
        fixture
            .http
            .post(&endpoint)
            .header("X-API-KEY", TOKEN)
            .query(&[("source", "unknown")])
            .json(&payload),
        fixture
            .http
            .post(&endpoint)
            .header("X-API-KEY", TOKEN)
            .query(&[("source", "")])
            .json(&payload),
        fixture
            .http
            .post(format!("{endpoint}?source=%FF"))
            .header("X-API-KEY", TOKEN)
            .json(&payload),
        fixture
            .http
            .post(&endpoint)
            .header("X-API-KEY", TOKEN)
            .form(&[("data", "{}"), ("data", "{}")]),
    ] {
        let response = request.send().await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.json::<Value>().await.unwrap(),
            json!({"success":true})
        );
    }
    let receipts = fixture.engine.media_server_callback_receipts(1).unwrap();
    assert_eq!(receipts.total, 7);
    assert!(receipts
        .items
        .iter()
        .all(|receipt| receipt.state == CallbackReceiptState::Rejected));
    assert!(receipts
        .items
        .iter()
        .any(|receipt| receipt.error_code.as_deref() == Some("callback_source")));
    assert!(fixture
        .engine
        .db
        .list::<Value>("callback_inputs")
        .unwrap()
        .is_empty());
    fixture.engine.stop_media_server_callbacks().await.unwrap();
}

#[tokio::test]
async fn bind_conflicts_and_vault_failures_preserve_the_previous_listener_configuration_and_token()
{
    let fixture = Fixture::new();
    let endpoint = fixture.enable().await;
    let before = fixture.engine.media_server_callbacks().unwrap();
    let busy = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut config = before.config.clone();
    config.port = busy.local_addr().unwrap().port();
    assert_eq!(
        fixture
            .engine
            .save_media_server_callbacks(config, Some("uncommitted-private-access-token".into()))
            .await
            .unwrap_err()
            .code,
        "callback_bind"
    );
    let unchanged = fixture.engine.media_server_callbacks().unwrap();
    assert_eq!(unchanged.config.revision, before.config.revision);
    assert_eq!(unchanged.endpoint.as_ref(), Some(&endpoint));
    assert!(fixture
        .engine
        .authorize_media_server_callback(TOKEN)
        .is_ok());
    fixture.vault.fail.store(true, Ordering::Relaxed);
    let mut config = before.config.clone();
    config.port = free_port();
    assert_eq!(
        fixture
            .engine
            .save_media_server_callbacks(config, Some("uncommitted-private-access-token".into()))
            .await
            .unwrap_err()
            .code,
        "credential_store"
    );
    fixture.vault.fail.store(false, Ordering::Relaxed);
    assert_eq!(
        fixture
            .engine
            .media_server_callbacks()
            .unwrap()
            .config
            .revision,
        before.config.revision
    );
    assert!(fixture
        .engine
        .authorize_media_server_callback(TOKEN)
        .is_ok());
    assert!(fixture
        .engine
        .authorize_media_server_callback("uncommitted-private-access-token")
        .is_err());
    let response = fixture
        .http
        .get(&endpoint)
        .header("X-API-KEY", TOKEN)
        .query(&[("Event", "library.changed")])
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    fixture.engine.stop_media_server_callbacks().await.unwrap();
}

#[tokio::test]
async fn token_rotation_disable_and_restart_retain_the_stable_opt_in_endpoint() {
    let fixture = Fixture::new();
    let endpoint = fixture.enable().await;
    let initial = fixture.engine.media_server_callbacks().unwrap();
    let rotated = fixture
        .engine
        .rotate_media_server_callback_token(&initial.config.revision)
        .await
        .unwrap();
    assert_eq!(rotated.status.endpoint.as_ref(), Some(&endpoint));
    assert_eq!(
        fixture
            .http
            .get(&endpoint)
            .header("X-API-KEY", TOKEN)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        fixture
            .http
            .get(&endpoint)
            .header("X-API-KEY", &rotated.token)
            .query(&[("Event", "library.changed")])
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    fixture.engine.stop_media_server_callbacks().await.unwrap();
    assert!(!fixture.engine.media_server_callbacks().unwrap().running);
    assert!(
        fixture
            .engine
            .media_server_callbacks()
            .unwrap()
            .config
            .enabled
    );
    assert!(fixture
        .engine
        .authorize_media_server_callback(&rotated.token)
        .is_err());
    let resumed = fixture.engine.start_media_server_callbacks().await.unwrap();
    assert_eq!(resumed.endpoint.as_ref(), Some(&endpoint));
    fixture.engine.stop_media_server_callbacks().await.unwrap();
    let reopened = Engine::with_vault(fixture.root.path(), fixture.vault.clone()).unwrap();
    assert!(!reopened.media_server_callbacks().unwrap().running);
    assert_eq!(
        reopened
            .start_media_server_callbacks()
            .await
            .unwrap()
            .endpoint
            .as_ref(),
        Some(&endpoint)
    );
    assert!(reopened
        .authorize_media_server_callback(&rotated.token)
        .is_ok());
    reopened.process_media_server_callbacks().await.unwrap();
    assert_eq!(
        reopened.media_server_callback_receipts(1).unwrap().items[0].state,
        CallbackReceiptState::Processed
    );
    let mut disabled = reopened.media_server_callbacks().unwrap().config;
    disabled.enabled = false;
    let disabled = reopened
        .save_media_server_callbacks(disabled, None)
        .await
        .unwrap();
    assert!(!disabled.running && disabled.token_saved && disabled.endpoint.is_none());
    assert!(
        !reopened
            .start_media_server_callbacks()
            .await
            .unwrap()
            .running
    );
    assert!(reopened
        .authorize_media_server_callback(&rotated.token)
        .is_err());
    reopened.stop_media_server_callbacks().await.unwrap();
}

#[tokio::test]
async fn rotating_the_token_while_a_body_is_in_flight_prevents_late_admission() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let fixture = Fixture::new();
    let endpoint = fixture.enable().await;
    let address = reqwest::Url::parse(&endpoint).unwrap();
    let mut socket = tokio::net::TcpStream::connect(("127.0.0.1", address.port().unwrap()))
        .await
        .unwrap();
    let payload = json!({"NotificationType":"PlaybackStart"}).to_string();
    let headers=format!("POST /api/v1/webhook/?source=Jellyfin+primary HTTP/1.1\r\nHost: 127.0.0.1\r\nX-API-KEY: {TOKEN}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",payload.len());
    socket.write_all(headers.as_bytes()).await.unwrap();
    socket.write_all(&payload.as_bytes()[..1]).await.unwrap();
    let revision = fixture
        .engine
        .media_server_callbacks()
        .unwrap()
        .config
        .revision;
    fixture
        .engine
        .rotate_media_server_callback_token(&revision)
        .await
        .unwrap();
    socket.write_all(&payload.as_bytes()[1..]).await.unwrap();
    let mut response = String::new();
    tokio::time::timeout(Duration::from_secs(5), socket.read_to_string(&mut response))
        .await
        .unwrap()
        .unwrap();
    assert!(response.starts_with("HTTP/1.1 401"), "{response}");
    assert_eq!(fixture.count(), 0);
    fixture.engine.stop_media_server_callbacks().await.unwrap();
}
