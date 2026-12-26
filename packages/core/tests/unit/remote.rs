use super::normalize_endpoint;
use crate::{
    control::events::EventHub,
    mcp::{McpConfig, Stored, PROTOCOL_VERSIONS},
    remote::transport::router,
    vault::Vault,
    Engine, Result,
};
use axum::{extract::Request, middleware, serve::ListenerExt};
use reqwest::{StatusCode, Version};
use serde_json::{json, Value};
use std::{
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio::{net::TcpListener, sync::Notify};

#[test]
fn remote_endpoints_accept_typed_paths_and_reject_embedded_secrets() {
    for value in [
        "http://127.0.0.1:3032",
        "http://127.0.0.1:3032/",
        "http://127.0.0.1:3032/api",
        "https://moviepilot.example/mcp",
    ] {
        assert!(normalize_endpoint(value).is_ok(), "{value}");
    }
    assert_eq!(
        normalize_endpoint("https://moviepilot.example/mcp").unwrap(),
        "https://moviepilot.example"
    );
    for value in [
        "",
        "ftp://moviepilot.example",
        "https://user:secret@moviepilot.example",
        "https://moviepilot.example/custom",
        "https://moviepilot.example/api?token=secret",
        "https://moviepilot.example/api#fragment",
    ] {
        assert!(normalize_endpoint(value).is_err(), "{value}");
    }
}

#[tokio::test]
async fn remote_responses_distinguish_null_from_missing_data_and_interruption() {
    let decode = |status: u16, body: &'static str| {
        let response = axum::http::Response::builder()
            .status(status)
            .body(reqwest::Body::from(body))
            .unwrap();
        super::bounded_json::<Value>(response.into())
    };
    assert_eq!(
        decode(200, r#"{"ok":true,"data":null}"#).await.unwrap(),
        Value::Null
    );
    for (status, body, code) in [
        (200, r#"{"ok":true}"#, "remote_response"),
        (502, r#"{"ok":true,"data":null}"#, "remote_response"),
        (502, "<html>Bad Gateway</html>", "remote_response"),
        (200, r#"{"ok":true,"data":"#, "remote_interrupted"),
        (
            403,
            r#"{"ok":false,"error":{"code":"forbidden","message":"Denied","retryable":false}}"#,
            "forbidden",
        ),
    ] {
        assert_eq!(decode(status, body).await.unwrap_err().code, code);
    }
}

#[test]
fn default_http_port_is_independent_of_port_forwarding() {
    assert_eq!(McpConfig::default().port, 3032);
}

struct TokenVault(String);

impl Vault for TokenVault {
    fn get(&self, _: &str) -> Result<String> {
        Ok(self.0.clone())
    }

    fn set(&self, _: &str, _: &str) -> Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn torrent_file_rest_endpoints_check_authentication_and_apply_a_reviewed_selection() {
    use wiremock::{
        matchers::{method, path},
        Mock, MockServer, ResponseTemplate,
    };

    let downloader = MockServer::start().await;
    let enabled = Arc::new(AtomicBool::new(false));
    Mock::given(path("/api/v2/auth/login"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
        .mount(&downloader)
        .await;
    let observed = enabled.clone();
    Mock::given(path("/api/v2/torrents/files"))
        .respond_with(move |_: &wiremock::Request| {
            ResponseTemplate::new(200).set_body_json(json!([
                {"index":0,"name":"Keep.mkv","size":3,"priority":6},
                {"index":1,"name":"Bonus.mkv","size":5,"priority":u32::from(observed.load(Ordering::Relaxed))}
            ]))
        })
        .mount(&downloader)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v2/torrents/filePrio"))
        .respond_with(move |request: &wiremock::Request| {
            let fields: std::collections::HashMap<_, _> =
                url::form_urlencoded::parse(&request.body).collect();
            assert_eq!(fields["id"], "1");
            assert_eq!(fields["priority"], "1");
            enabled.store(true, Ordering::Relaxed);
            ResponseTemplate::new(200)
        })
        .expect(1)
        .mount(&downloader)
        .await;
    let root = tempfile::tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(TokenVault("fixture".into()))).unwrap();
    let accounts = crate::accounts::Accounts::new(&engine.db);
    use crate::accounts::Access;
    let password = uuid::Uuid::new_v4().simple().to_string();
    let owner = accounts.initialize("fixture-owner", &password).unwrap();
    let token = accounts
        .issue_token(
            owner.id,
            Access::Rest {
                operations: ["compatibility_api".into()].into(),
            },
            chrono::TimeDelta::hours(1),
        )
        .unwrap();
    let mut settings = engine.settings().unwrap();
    settings.qbittorrent_url = downloader.uri();
    engine.save_settings(settings).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let port = address.port();
    let stored = Stored {
        config: McpConfig {
            enabled: true,
            port,
            ..Default::default()
        },
    };
    engine.db.put("mcp", "server", &stored).unwrap();
    engine.mcp_runtime.lock().unwrap().address = Some(address);
    let events = EventHub::new("file-fixture".into(), Arc::new(AtomicBool::new(true)));
    let app = router(Arc::downgrade(&engine), address, events);
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let client = reqwest::Client::builder()
        .no_proxy()
        .http2_prior_knowledge()
        .build()
        .unwrap();
    let base = format!("http://{address}");
    let files = format!("{base}/api/v1/download/{}/files", "a".repeat(40));
    let response = client.get(&files).send().await.unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let listed: Value = client
        .get(&files)
        .bearer_auth(&token.token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let change = json!({"revision":listed["data"]["revision"],"wanted":[0,1],"confirmed":true});
    let updated: Value = client
        .put(&files)
        .bearer_auth(&token.token)
        .json(&change)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(updated["data"]["files"][0]["priority"], 6);
    assert_eq!(updated["data"]["files"][1]["priority"], 1);
    assert_ne!(updated["data"]["revision"], listed["data"]["revision"]);
    let stale = client
        .put(&files)
        .bearer_auth(&token.token)
        .json(&change)
        .send()
        .await
        .unwrap();
    assert_eq!(stale.status(), StatusCode::CONFLICT);
    downloader.verify().await;
    server.abort();
}

#[tokio::test]
async fn manual_rest_transfer_includes_matching_sidecars_for_a_selected_video() {
    use wiremock::{matchers::path, Mock, MockServer, ResponseTemplate};

    let metadata = MockServer::start().await;
    Mock::given(path("/movie/42"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id":42,"title":"Reviewed Film","original_title":"Reviewed Film","release_date":"2025-01-01"
        })))
        .expect(1..=2)
        .mount(&metadata)
        .await;
    let profile = tempfile::tempdir().unwrap();
    let library = tempfile::tempdir().unwrap();
    let sources: [(&str, &[u8]); 4] = [
        ("Film.mkv", b"video"),
        ("Film.en.srt", b"subtitle"),
        ("Film.commentary.dts", b"audio"),
        ("Other.en.srt", b"unrelated"),
    ];
    let incoming = library.path().join("Incoming");
    std::fs::create_dir(&incoming).unwrap();
    for (name, bytes) in sources {
        std::fs::write(incoming.join(name), bytes).unwrap();
    }

    let engine =
        Engine::with_vault(profile.path(), Arc::new(TokenVault("fixture".into()))).unwrap();
    let accounts = crate::accounts::Accounts::new(&engine.db);
    use crate::accounts::Access;
    let password = uuid::Uuid::new_v4().simple().to_string();
    let owner = accounts.initialize("fixture-owner", &password).unwrap();
    let token = accounts
        .issue_token(
            owner.id,
            Access::Rest {
                operations: ["compatibility_api".into()].into(),
            },
            chrono::TimeDelta::hours(1),
        )
        .unwrap();
    let mut settings = engine.settings().unwrap();
    settings.library_path = library.path().to_str().unwrap().into();
    settings.tmdb_url = metadata.uri();
    settings.naming.movie = "Movies/{{ title }}{{ fileExt }}".into();
    settings.subtitle_default_language = "en".into();
    engine.save_settings(settings).unwrap();
    let library_path = engine.storage_roots().unwrap().remove(0).path;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let port = address.port();
    let stored = Stored {
        config: McpConfig {
            enabled: true,
            port,
            ..Default::default()
        },
    };
    engine.db.put("mcp", "server", &stored).unwrap();
    engine.mcp_runtime.lock().unwrap().address = Some(address);
    let events = EventHub::new("transfer-fixture".into(), Arc::new(AtomicBool::new(true)));
    let app = router(Arc::downgrade(&engine), address, events);
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap();
    let target = library.path().join("Movies");
    let expected: [(&str, &[u8]); 3] = [
        ("Reviewed Film.mkv", b"video"),
        ("Reviewed Film.default.en.srt", b"subtitle"),
        ("Reviewed Film.commentary.dts", b"audio"),
    ];
    for preview in [true, false] {
        let response: Value = client
            .post(format!("http://{address}/api/v1/transfer/manual"))
            .bearer_auth(&token.token)
            .json(&json!({
                "fileitem": {"path": format!("{library_path}/Incoming/Film.mkv")},
                "target_path": library_path,
                "media_id": "42",
                "type_name": "movie",
                "preview": preview
            }))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(response["success"], true, "{response}");
        let items = response["data"]["items"].as_array().unwrap();
        assert_eq!(items.len(), expected.len(), "{response}");
        for (name, bytes) in expected {
            assert!(
                items
                    .iter()
                    .any(|item| item["target"] == format!("Movies/{name}")),
                "{response}"
            );
            if preview {
                assert!(!target.join(name).exists());
            } else {
                assert_eq!(std::fs::read(target.join(name)).unwrap(), bytes);
            }
        }
    }
    for (name, bytes) in sources {
        assert_eq!(std::fs::read(incoming.join(name)).unwrap(), bytes);
    }
    metadata.verify().await;
    server.abort();
}

#[tokio::test]
async fn http2_multiplexes_rest_and_mcp_while_an_event_poll_waits() {
    let root = tempfile::tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(TokenVault("fixture".into()))).unwrap();
    let accounts = crate::accounts::Accounts::new(&engine.db);
    use crate::accounts::Access;
    let password = uuid::Uuid::new_v4().simple().to_string();
    let owner = accounts.initialize("fixture-owner", &password).unwrap();
    let token = accounts
        .issue_token(owner.id, Access::Desktop, chrono::TimeDelta::hours(1))
        .unwrap();
    let mcp = accounts
        .issue_token(
            owner.id,
            Access::Mcp {
                tools: ["moviepilot_dashboard".into()].into(),
            },
            chrono::TimeDelta::hours(1),
        )
        .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let port = address.port();
    let stored = Stored {
        config: McpConfig {
            enabled: true,
            port,
            ..Default::default()
        },
    };
    engine.db.put("mcp", "server", &stored).unwrap();
    engine.mcp_runtime.lock().unwrap().address = Some(address);
    let events = EventHub::new("http2-fixture".into(), Arc::new(AtomicBool::new(true)));
    let event_worker = tokio::spawn(events.clone().capture(engine.events()));
    let polling = Arc::new(Notify::new());
    let router = router(Arc::downgrade(&engine), address, events).layer(middleware::from_fn({
        let polling = polling.clone();
        move |request: Request, next: middleware::Next| {
            let polling = polling.clone();
            async move {
                if request.headers().contains_key("x-test-event-poll") {
                    polling.notify_one();
                }
                next.run(request).await
            }
        }
    }));
    let connections = Arc::new(AtomicUsize::new(0));
    let listener = listener.tap_io({
        let connections = connections.clone();
        move |_| {
            connections.fetch_add(1, Ordering::Relaxed);
        }
    });
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let client = reqwest::Client::builder()
        .no_proxy()
        .http2_prior_knowledge()
        .timeout(Duration::from_secs(8))
        .build()
        .unwrap();
    let base = format!("http://{address}");
    let events_url = format!("{base}/api/v1/events");
    let initial = client
        .post(&events_url)
        .bearer_auth(&token.token)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    assert_eq!(initial.version(), Version::HTTP_2);
    let initial: Value = initial.json().await.unwrap();
    let poll = client
        .post(&events_url)
        .bearer_auth(&token.token)
        .header("x-test-event-poll", "1")
        .json(&json!({"cursor":initial["data"]["cursor"],"wait_seconds":25}));
    let pending = tokio::spawn(async move { poll.send().await.unwrap() });
    tokio::time::timeout(Duration::from_secs(5), polling.notified())
        .await
        .unwrap();

    let api = client
        .get(format!("{base}/api/v1/status"))
        .bearer_auth(&token.token)
        .send();
    let mcp = client
        .post(format!("{base}/mcp"))
        .bearer_auth(&mcp.token)
        .header("accept", "application/json, text/event-stream")
        .json(&json!({
            "jsonrpc":"2.0", "id":1, "method":"initialize",
            "params":{
                "protocolVersion":PROTOCOL_VERSIONS[0],
                "capabilities":{},
                "clientInfo":{"name":"HTTP/2 fixture","version":"1"}
            }
        }))
        .send();
    let (api, mcp) = tokio::try_join!(api, mcp).unwrap();
    assert_eq!(api.version(), Version::HTTP_2);
    assert_eq!(mcp.version(), Version::HTTP_2);
    let api: Value = api.error_for_status().unwrap().json().await.unwrap();
    let mcp: Value = mcp.error_for_status().unwrap().json().await.unwrap();
    assert_eq!(api["data"]["state"], "running");
    assert_eq!(mcp["result"]["protocolVersion"], PROTOCOL_VERSIONS[0]);
    assert!(!pending.is_finished());
    assert_eq!(connections.load(Ordering::Relaxed), 1);

    let unauthorized = client
        .get(format!("{base}/api/v1/status"))
        .send()
        .await
        .unwrap();
    assert_eq!(unauthorized.status(), StatusCode::UNAUTHORIZED);
    engine.emit("fixture", "HTTP/2 event");
    let response = pending.await.unwrap().error_for_status().unwrap();
    assert_eq!(response.version(), Version::HTTP_2);
    let page: Value = response.json().await.unwrap();
    assert_eq!(page["data"]["events"][0]["message"], "HTTP/2 event");
    assert_eq!(connections.load(Ordering::Relaxed), 1);
    server.abort();
    event_worker.abort();
}
