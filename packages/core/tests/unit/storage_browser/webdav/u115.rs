use super::*;
use wiremock::{
    matchers::{body_string, header, method, path, query_param},
    Mock, MockServer, ResponseTemplate,
};

struct EmptyVault;

impl crate::vault::Vault for EmptyVault {
    fn get(&self, _key: &str) -> Result<String> {
        Ok(String::new())
    }
    fn set(&self, _key: &str, _value: &str) -> Result<()> {
        Ok(())
    }
}

#[test]
fn device_qr_is_rendered_locally_as_a_bounded_png() {
    let image = qr_image("https://115.com/example-device-qr").unwrap();
    assert_eq!(image.mime_type, "image/png");
    assert_eq!(image.width, image.height);
    assert!((100..400).contains(&image.width));
}

#[tokio::test]
async fn browser_poll_keeps_broker_state_private_and_commits_only_completed_tokens() {
    let remote = MockServer::start().await;
    let profile = tempfile::tempdir().unwrap();
    let engine = Engine::with_vault(profile.path(), std::sync::Arc::new(EmptyVault)).unwrap();
    let save = engine
        .save_storage_connection(
            StorageConnectionConfig {
                id: String::new(),
                revision: String::new(),
                name: "115".into(),
                kind: "u115".into(),
                url: "12345".into(),
                base_path: String::new(),
                enabled: true,
            },
            None,
        )
        .unwrap();
    let connection_id = save.config.id;
    let state = "opaque-state";
    assert!(engine
        .begin_u115_browser_authorization(&connection_id, &remote.uri())
        .await
        .is_err());
    engine.u115_authorizations.lock().await.insert(
        connection_id.clone(),
        Pending {
            flow: Flow::Browser {
                broker: remote.uri(),
                state: state.into(),
            },
            revision: save.config.revision,
            expires_at: Instant::now() + Duration::from_secs(5),
            next_poll: Instant::now(),
            status: AliPanAuthorizationStatus::Waiting,
            tokens: None,
        },
    );
    Mock::given(method("GET"))
        .and(path("/u115/token"))
        .and(query_param("state", state))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "status":"completed", "data": {
                "access_token":"browser-access", "refresh_token":"browser-refresh", "expires_in":900
            }
        })))
        .expect(1)
        .mount(&remote)
        .await;
    assert!(matches!(
        engine
            .poll_u115_authorization(&connection_id)
            .await
            .unwrap(),
        AliPanAuthorizationStatus::Connected
    ));
    assert!(engine
        .saved_storage_connection(&connection_id)
        .unwrap()
        .credential_revision
        .is_some());
    assert!(!engine
        .u115_authorizations
        .lock()
        .await
        .contains_key(&connection_id));
    let public = serde_json::to_string(&engine.storage_connections().unwrap()).unwrap();
    for secret in [state, "browser-access", "browser-refresh"] {
        assert!(!public.contains(secret));
    }
}

#[tokio::test]
async fn lists_mixed_provider_types_and_mutates_only_the_reviewed_id() {
    let remote = MockServer::start().await;
    let api = remote.uri();
    let profile = tempfile::tempdir().unwrap();
    let engine = Engine::with_vault(profile.path(), std::sync::Arc::new(EmptyVault)).unwrap();
    let saved = engine
        .save_storage_connection(
            StorageConnectionConfig {
                id: String::new(),
                revision: String::new(),
                name: "115".into(),
                kind: "u115".into(),
                url: "12345".into(),
                base_path: String::new(),
                enabled: true,
            },
            None,
        )
        .unwrap();
    let session = Session {
        engine: &engine,
        config: &saved.config,
        api: &api,
        token: "test-token".into(),
    };
    Mock::given(method("GET"))
        .and(path("/open/ufile/files"))
        .and(header("authorization", "Bearer test-token"))
        .and(query_param("cid", "0"))
        .and(query_param("offset", "0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "state":true, "data":[
                {"fid":"9007199254740993","fc":"1","fn":"clip.txt","fs":5,"pc":"pick","upt":"1000"},
                {"fid":15,"fc":0,"fn":"Movies","upt":1000}
            ]
        })))
        .expect(5)
        .mount(&remote)
        .await;
    for (route, body, data) in [
        (
            "/open/folder/add",
            "pid=0&file_name=New",
            serde_json::json!({"file_id":"32"}),
        ),
        (
            "/open/ufile/update",
            "file_id=9007199254740993&file_name=renamed.txt",
            Value::Null,
        ),
        (
            "/open/ufile/delete",
            "file_ids=9007199254740993",
            Value::Null,
        ),
    ] {
        Mock::given(method("POST"))
            .and(path(route))
            .and(body_string(body))
            .and(header("authorization", "Bearer test-token"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(serde_json::json!({"state":true,"data":data})),
            )
            .expect(1)
            .mount(&remote)
            .await;
    }
    let listing = session.list("").await.unwrap();
    assert_eq!(listing[0].public.name, "Movies");
    assert_eq!(listing[1].length, Some(5));
    let revision = &listing[1].public.revision;
    session.mkdir("", "New").await.unwrap();
    assert_eq!(
        session
            .rename("clip.txt", "stale", "renamed.txt")
            .await
            .unwrap_err()
            .code,
        "storage_changed"
    );
    session
        .rename("clip.txt", revision, "renamed.txt")
        .await
        .unwrap();
    session
        .delete(
            "clip.txt",
            revision,
            &std::sync::atomic::AtomicBool::new(false),
        )
        .await
        .unwrap();
}
