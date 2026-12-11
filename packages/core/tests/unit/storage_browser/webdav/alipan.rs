use super::*;
use wiremock::{
    matchers::{body_json, header, method, path},
    Mock, MockServer, ResponseTemplate,
};

#[derive(Default)]
struct FixtureVault {
    values: std::sync::Mutex<HashMap<String, String>>,
    fail_write: std::sync::atomic::AtomicBool,
}

impl crate::vault::Vault for FixtureVault {
    fn get(&self, key: &str) -> Result<String> {
        Ok(self
            .values
            .lock()
            .unwrap()
            .get(key)
            .cloned()
            .unwrap_or_default())
    }

    fn set(&self, key: &str, value: &str) -> Result<()> {
        if self.fail_write.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(error("credential_store", "Fixture write failed"));
        }
        self.values.lock().unwrap().insert(key.into(), value.into());
        Ok(())
    }
}

#[tokio::test]
async fn mutations_use_reviewed_ids_and_refuse_name_conflicts() {
    let remote = MockServer::start().await;
    let profile = tempfile::tempdir().unwrap();
    let engine =
        Engine::with_vault(profile.path(), std::sync::Arc::new(FixtureVault::default())).unwrap();
    let connection = engine
        .save_storage_connection(
            StorageConnectionConfig {
                id: String::new(),
                revision: String::new(),
                name: "AliPan".into(),
                kind: "alipan".into(),
                url: "application-id".into(),
                base_path: String::new(),
                enabled: true,
            },
            None,
        )
        .unwrap();
    let api = remote.uri();
    let session = Session {
        client: Client {
            http: &engine.http,
            api: &api,
        },
        config: &connection.config,
        token: "access".into(),
        drive: "drive".into(),
    };
    Mock::given(method("POST"))
        .and(path("/adrive/v1.0/openFile/list"))
        .and(body_json(
            json!({"drive_id":"drive","parent_file_id":"root","marker":"","limit":100}),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"items":[
            {"file_id":"movie-id","name":"movie.txt","type":"file","size":5},
            {"file_id":"other-id","name":"other.txt","type":"file","size":3},
        ]})))
        .expect(5)
        .mount(&remote)
        .await;
    for (route, body, response) in [
        (
            "create",
            json!({"drive_id":"drive","parent_file_id":"root","name":"Movies","type":"folder","check_name_mode":"refuse"}),
            json!({"file_id":"folder-id"}),
        ),
        (
            "update",
            json!({"drive_id":"drive","file_id":"movie-id","name":"renamed.txt","check_name_mode":"refuse"}),
            json!({"file_id":"movie-id"}),
        ),
        (
            "recyclebin/trash",
            json!({"drive_id":"drive","file_id":"movie-id"}),
            json!({"file_id":"movie-id"}),
        ),
    ] {
        Mock::given(method("POST"))
            .and(path(format!("/adrive/v1.0/openFile/{route}")))
            .and(header("authorization", "Bearer access"))
            .and(body_json(body))
            .respond_with(ResponseTemplate::new(200).set_body_json(response))
            .expect(1)
            .mount(&remote)
            .await;
    }
    let listing = session.list("").await.unwrap();
    let revision = &listing[0].public.revision;
    session.mkdir(&engine, "", "Movies").await.unwrap();
    assert_eq!(
        session
            .rename(&engine, "movie.txt", revision, "OTHER.TXT")
            .await
            .unwrap_err()
            .code,
        "storage_exists"
    );
    assert_eq!(
        session
            .rename(&engine, "movie.txt", "stale", "renamed.txt")
            .await
            .unwrap_err()
            .code,
        "storage_changed"
    );
    session
        .rename(&engine, "movie.txt", revision, "renamed.txt")
        .await
        .unwrap();
    session
        .trash(
            &engine,
            "movie.txt",
            revision,
            &std::sync::atomic::AtomicBool::new(false),
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn refresh_retries_a_vault_write_without_reusing_the_rotated_refresh_token() {
    let remote = MockServer::start().await;
    let profile = tempfile::tempdir().unwrap();
    let vault = std::sync::Arc::new(FixtureVault::default());
    let engine = Engine::with_vault(profile.path(), vault.clone()).unwrap();
    let credentials = encode_credentials(&Tokens {
        access_token: "expired-access".into(),
        refresh_token: "initial-refresh".into(),
        expires_at: 0,
    })
    .unwrap();
    let connection = engine
        .save_storage_connection_inner(
            StorageConnectionConfig {
                id: String::new(),
                revision: String::new(),
                name: "AliPan".into(),
                kind: "alipan".into(),
                url: "application-id".into(),
                base_path: String::new(),
                enabled: true,
            },
            Some(credentials),
        )
        .unwrap();
    let api = remote.uri();
    let client = Client {
        http: &engine.http,
        api: &api,
    };
    Mock::given(method("POST")).and(path("/oauth/access_token"))
        .and(body_json(json!({"client_id":"application-id","grant_type":"refresh_token","refresh_token":"initial-refresh"})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"access_token":"rotated-access","refresh_token":"rotated-refresh","expires_in":900})))
        .expect(1).mount(&remote).await;
    vault
        .fail_write
        .store(true, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(
        access_token(&engine, &connection.config, &client)
            .await
            .unwrap_err()
            .code,
        "credential_store"
    );
    vault
        .fail_write
        .store(false, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(
        access_token(&engine, &connection.config, &client)
            .await
            .unwrap(),
        "rotated-access"
    );
    assert_eq!(
        access_token(&engine, &connection.config, &client)
            .await
            .unwrap(),
        "rotated-access"
    );
    let saved = engine
        .saved_storage_connection(&connection.config.id)
        .unwrap();
    let credentials = engine.storage_credentials(&saved).unwrap().unwrap();
    assert_eq!(
        serde_json::from_str::<Tokens>(&credentials.password)
            .unwrap()
            .refresh_token,
        "rotated-refresh"
    );
}

#[tokio::test]
async fn qr_exchange_uses_the_same_verifier_and_saves_tokens_in_the_vault() {
    let remote = MockServer::start().await;
    let profile = tempfile::tempdir().unwrap();
    let vault = std::sync::Arc::new(FixtureVault::default());
    let engine = Engine::with_vault(profile.path(), vault.clone()).unwrap();
    let connection = engine
        .save_storage_connection(
            StorageConnectionConfig {
                id: String::new(),
                revision: String::new(),
                name: "AliPan".into(),
                kind: "alipan".into(),
                url: "application-id".into(),
                base_path: String::new(),
                enabled: true,
            },
            None,
        )
        .unwrap();
    let connection_id = &connection.config.id;
    let api = remote.uri();
    Mock::given(method("POST"))
        .and(path("/oauth/authorize/qrcode"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"sid":"sid","qrCodeUrl":"https://example.org/qr.png"})),
        )
        .expect(1)
        .mount(&remote)
        .await;
    assert_eq!(
        engine
            .begin_alipan_at(connection_id, &api)
            .await
            .unwrap()
            .qr_url,
        "https://example.org/qr.png"
    );
    let request = remote.received_requests().await.unwrap().pop().unwrap();
    let challenge: Value = serde_json::from_slice(&request.body).unwrap();
    let verifier = challenge["code_challenge"].as_str().unwrap();
    assert!(verifier.len() >= 43);
    assert_eq!(challenge["client_id"], "application-id");
    assert_eq!(
        challenge["scopes"],
        json!(["user:base", "file:all:read", "file:all:write"])
    );
    Mock::given(method("GET"))
        .and(path("/oauth/qrcode/sid/status"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"status":"LoginSuccess","authCode":"provider-code"})),
        )
        .expect(1)
        .mount(&remote)
        .await;
    Mock::given(method("POST")).and(path("/oauth/access_token"))
        .and(body_json(json!({"client_id":"application-id","grant_type":"authorization_code","code":"provider-code","code_verifier":verifier})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"access_token":"access-sentinel","refresh_token":"refresh-sentinel","expires_in":900})))
        .expect(1).mount(&remote).await;
    assert!(matches!(
        engine.poll_alipan_at(connection_id, &api).await.unwrap(),
        AliPanAuthorizationStatus::Connected
    ));
    let saved = engine.saved_storage_connection(connection_id).unwrap();
    let credentials = engine.storage_credentials(&saved).unwrap().unwrap();
    let decoded: Tokens = serde_json::from_str(&credentials.password).unwrap();
    assert_eq!(decoded.refresh_token, "refresh-sentinel");
    assert_eq!(decoded.access_token, "access-sentinel");
    let public = serde_json::to_string(&engine.storage_connections().unwrap()).unwrap();
    assert!(!public.contains("sentinel"));
    assert!(engine.storage_connections().unwrap()[0].credential_saved);
}

#[tokio::test]
async fn listing_continues_on_a_short_page_with_a_marker() {
    let remote = MockServer::start().await;
    let api = remote.uri();
    let http = crate::providers::client().unwrap();
    let config = StorageConnectionConfig {
        id: "connection".into(),
        revision: "revision".into(),
        name: "AliPan".into(),
        kind: "alipan".into(),
        url: "application-id".into(),
        base_path: "Movies".into(),
        enabled: true,
    };
    let session = Session {
        client: Client {
            http: &http,
            api: &api,
        },
        config: &config,
        token: "access".into(),
        drive: "drive".into(),
    };
    Mock::given(method("POST"))
        .and(path("/adrive/v1.0/openFile/get_by_path"))
        .and(header("authorization", "Bearer access"))
        .and(body_json(json!({"drive_id":"drive","file_path":"/Movies"})))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"type":"folder","file_id":"movies"})),
        )
        .expect(1)
        .mount(&remote)
        .await;
    for (marker, response) in [
        (
            "",
            json!({"items":[{"file_id":"file","name":"clip.txt","type":"file","size":5}],"next_marker":"opaque"}),
        ),
        (
            "opaque",
            json!({"items":[{"file_id":"dir","name":"Series","type":"folder"}],"next_marker":""}),
        ),
    ] {
        Mock::given(method("POST"))
            .and(path("/adrive/v1.0/openFile/list"))
            .and(header("authorization", "Bearer access"))
            .and(body_json(
                json!({"drive_id":"drive","parent_file_id":"movies","marker":marker,"limit":100}),
            ))
            .respond_with(ResponseTemplate::new(200).set_body_json(response))
            .expect(1)
            .mount(&remote)
            .await;
    }
    let entries = session.list("").await.unwrap();
    assert_eq!(
        entries
            .iter()
            .map(|entry| entry.public.path.as_str())
            .collect::<Vec<_>>(),
        ["Series", "clip.txt"]
    );
    assert_eq!(entries[1].length, Some(5));
    assert!(!entries[1].public.revision.is_empty());
}

#[tokio::test]
async fn token_errors_do_not_include_provider_response_details() {
    let remote = MockServer::start().await;
    let api = remote.uri();
    let http = crate::providers::client().unwrap();
    let client = Client {
        http: &http,
        api: &api,
    };
    let body = json!({"client_id":"app","grant_type":"refresh_token","refresh_token":"sentinel"});
    Mock::given(method("POST"))
        .and(path("/oauth/access_token"))
        .and(body_json(body.clone()))
        .respond_with(
            ResponseTemplate::new(400)
                .set_body_json(json!({"code":"invalid_grant","message":"sentinel"})),
        )
        .expect(1)
        .mount(&remote)
        .await;
    let error = client.token(body).await.err().unwrap();
    assert_eq!(error.code, "authentication");
    assert!(!error.message.contains("sentinel"));
}
