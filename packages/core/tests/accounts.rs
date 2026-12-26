use chrono::TimeDelta;
use moviepilot_core::{
    accounts::{Access, Accounts, Role},
    db::Database,
};
use std::collections::BTreeSet;

#[tokio::test]
async fn remote_authenticates_accounts_and_enforces_transport_role_and_scope() {
    use moviepilot_core::{mcp::McpConfig, vault::Vault, AppError, Engine, Result};
    use reqwest::StatusCode;
    use serde_json::{json, Value};
    use std::sync::Arc;

    struct FixtureVault;
    impl Vault for FixtureVault {
        fn get(&self, _: &str) -> Result<String> {
            Err(AppError::new(
                "credentials",
                "Fixture credential unavailable.",
            ))
        }
        fn set(&self, _: &str, _: &str) -> Result<()> {
            Ok(())
        }
    }

    let profile = tempfile::tempdir().unwrap();
    let engine = Engine::with_vault(profile.path(), Arc::new(FixtureVault)).unwrap();
    let accounts = Accounts::new(&engine.db);
    let password = uuid::Uuid::new_v4().simple().to_string();
    let owner = accounts.initialize("owner", &password).unwrap();
    let viewer = accounts.create("viewer", &password, Role::Viewer).unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    engine
        .save_mcp_config(McpConfig {
            enabled: true,
            port,
            tools: vec![
                "moviepilot_dashboard".into(),
                "moviepilot_cancel_job".into(),
            ],
            ..Default::default()
        })
        .await
        .unwrap();
    let base = format!("http://127.0.0.1:{port}");
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let login = |name: &str| {
        http.post(format!("{base}/api/v1/auth/login"))
            .json(&json!({"username": name, "password": password}))
    };
    let issued: Value = login("viewer")
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let session = issued["data"]["token"].as_str().unwrap();
    assert_eq!(
        http.get(format!("{base}/api/v1/accounts"))
            .bearer_auth(session)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );
    let owner_client = moviepilot_core::remote::RemoteClient::login(&base, "owner", &password)
        .await
        .unwrap();
    assert_eq!(owner_client.account().await.unwrap(), owner);
    assert_eq!(
        owner_client
            .manage_accounts(&moviepilot_core::accounts::AccountRequest::List)
            .await
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        2
    );

    let rest: Value = http
        .post(format!("{base}/api/v1/auth/tokens"))
        .bearer_auth(session)
        .json(
            &json!({"access":{"kind":"rest","operations":["dashboard","save_settings"]},"days":1}),
        )
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let rest_token = rest["data"]["token"].as_str().unwrap();
    let api = |token: &str, operation: &str| {
        http.post(format!("{base}/api/v1"))
            .bearer_auth(token)
            .json(&json!({"type":operation}))
    };
    assert_eq!(
        api(rest_token, "dashboard").send().await.unwrap().status(),
        StatusCode::OK
    );
    assert_eq!(
        api(rest_token, "get_settings")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        api(rest_token, "save_settings")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        api(&"a".repeat(64), "dashboard")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );

    let mcp = accounts
        .issue_token(
            viewer.id,
            Access::Mcp {
                tools: BTreeSet::from([
                    "moviepilot_dashboard".into(),
                    "moviepilot_cancel_job".into(),
                ]),
            },
            TimeDelta::days(1),
        )
        .unwrap();
    assert_eq!(
        api(&mcp.token, "dashboard").send().await.unwrap().status(),
        StatusCode::FORBIDDEN
    );
    let poll = || {
        http.post(format!("{base}/api/v1/desktop/notifications"))
            .timeout(std::time::Duration::from_secs(3))
            .json(&json!({"action":"poll"}))
    };
    assert_eq!(
        poll().send().await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    for token in [session, rest_token, &mcp.token] {
        assert_eq!(
            poll().bearer_auth(token).send().await.unwrap().status(),
            StatusCode::FORBIDDEN
        );
    }
    let second = accounts
        .issue_token(owner.id, Access::Desktop, TimeDelta::hours(1))
        .unwrap();
    let other = moviepilot_core::remote::RemoteClient::connect(&base, &second.token)
        .await
        .unwrap();
    verify_desktop_delivery(&engine, &owner_client, &other).await;

    let list_tools = |token: &str| {
        http.post(format!("{base}/mcp"))
            .bearer_auth(token)
            .header("accept", "application/json, text/event-stream")
            .json(&json!({"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}))
    };
    assert_eq!(
        list_tools(rest_token).send().await.unwrap().status(),
        StatusCode::FORBIDDEN
    );
    let tools: Value = list_tools(&mcp.token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(tools["result"]["tools"].as_array().unwrap().len(), 1);
    assert_eq!(tools["result"]["tools"][0]["name"], "moviepilot_dashboard");
    let rest_id = rest["data"]["details"]["id"].as_str().unwrap();
    assert!(http
        .delete(format!("{base}/api/v1/auth/tokens/{rest_id}"))
        .bearer_auth(session)
        .send()
        .await
        .unwrap()
        .status()
        .is_success());
    assert_eq!(
        api(rest_token, "dashboard").send().await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    accounts.set_access(viewer.id, Role::Viewer, false).unwrap();
    assert_eq!(
        list_tools(&mcp.token).send().await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    engine.stop_mcp_server().await.unwrap();
}

async fn verify_desktop_delivery(
    engine: &std::sync::Arc<moviepilot_core::Engine>,
    client: &moviepilot_core::remote::RemoteClient,
    other: &moviepilot_core::remote::RemoteClient,
) {
    use moviepilot_core::models::{
        NotificationChannelConfig, NotificationChannelKind, NotificationDelivery,
        NotificationDeliveryState,
    };
    let channel = engine
        .save_notification_channel(
            NotificationChannelConfig {
                id: String::new(),
                name: "Desktop".into(),
                kind: NotificationChannelKind::Desktop,
                endpoint: String::new(),
                target: String::new(),
                enabled: true,
                levels: vec!["info".into()],
                timeout_seconds: 5,
                feishu_recipient_type: Default::default(),
            },
            None,
        )
        .unwrap();
    for (accepted, expected) in [
        (true, NotificationDeliveryState::Sent),
        (false, NotificationDeliveryState::Failed),
    ] {
        let delivery = engine
            .test_notification_channel(&channel.config.id)
            .unwrap();
        let present = async {
            let notification = client.next_desktop_notification().await.unwrap().unwrap();
            assert!(!notification.body.is_empty());
            assert_eq!(
                other
                    .confirm_desktop_notification(notification.id.clone(), true)
                    .await
                    .unwrap_err()
                    .code,
                "notification_desktop_expired"
            );
            client
                .confirm_desktop_notification(notification.id, accepted)
                .await
                .unwrap();
        };
        let (processed, ()) = tokio::join!(engine.process_notification_queue(), present);
        assert_eq!(processed.unwrap(), 1);
        let stored = engine
            .db
            .get::<NotificationDelivery>("notification_deliveries", &delivery.id)
            .unwrap()
            .unwrap();
        assert_eq!(stored.state, expected);
    }
    let result = client
        .execute(&serde_json::json!({
            "type": "delete_notification_channel",
            "args": {"id": channel.config.id}
        }))
        .await
        .unwrap();
    assert!(result.is_null());
    assert!(engine.notification_channels().unwrap().is_empty());
}

#[test]
fn passwords_roles_and_independent_tokens_are_persisted() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("moviepilot.db");
    let database = Database::open(&path).unwrap();
    let accounts = Accounts::new(&database);
    let password = uuid::Uuid::new_v4().simple().to_string();
    let wrong_password = uuid::Uuid::new_v4().simple().to_string();
    assert!(!accounts.initialized().unwrap());
    let owner = accounts.initialize("Owner", &password).unwrap();
    assert_eq!(accounts.authenticate("owner", &password).unwrap(), owner);
    assert_eq!(
        accounts
            .authenticate("owner", &wrong_password)
            .unwrap_err()
            .code,
        accounts
            .authenticate("missing", &wrong_password)
            .unwrap_err()
            .code
    );
    assert_eq!(
        accounts
            .set_access(owner.id, Role::Admin, true)
            .unwrap_err()
            .code,
        "last_super_admin"
    );
    let operator = accounts
        .create("Operator", &password, Role::Operator)
        .unwrap();
    let rest = accounts
        .issue_token(
            operator.id,
            Access::Rest {
                operations: BTreeSet::from(["dashboard".to_owned()]),
            },
            TimeDelta::days(1),
        )
        .unwrap();
    let mcp = accounts
        .issue_token(
            operator.id,
            Access::Mcp {
                tools: BTreeSet::from(["moviepilot_dashboard".to_owned()]),
            },
            TimeDelta::days(1),
        )
        .unwrap();
    assert_ne!(rest.token, mcp.token);
    assert_eq!(accounts.tokens(operator.id).unwrap().len(), 2);
    assert!(accounts.revoke_token(owner.id, rest.details.id).is_err());
    accounts.revoke_token(operator.id, rest.details.id).unwrap();
    assert!(accounts.authorize_token(&rest.token).is_err());
    assert!(!database
        .list::<serde_json::Value>("access_tokens")
        .unwrap()
        .iter()
        .any(|value| value.to_string().contains(&mcp.token)));
    drop(database);

    let database = Database::open(&path).unwrap();
    let accounts = Accounts::new(&database);
    assert!(accounts.initialized().unwrap());
    let principal = accounts.authorize_token(&mcp.token).unwrap();
    assert_eq!(principal.account, operator);
    assert_eq!(principal.token.access, mcp.details.access);
    assert!(accounts.authorize_token(&rest.token).is_err());
    accounts
        .set_access(operator.id, Role::Viewer, true)
        .unwrap();
    assert_eq!(
        accounts.authorize_token(&mcp.token).unwrap().account.role,
        Role::Viewer
    );
    accounts
        .set_access(operator.id, Role::Viewer, false)
        .unwrap();
    assert!(accounts.authorize_token(&mcp.token).is_err());
    assert!(accounts.authenticate("operator", &password).is_err());
}
