use aes::cipher::{block_padding::Pkcs7, BlockModeEncrypt, KeyIvInit};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use md5::{Digest, Md5};
use moviepilot_core::{
    commands::CommandRequest, models::*, sites::cookiecloud::*, vault::Vault, AppError, Engine,
    Result,
};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tempfile::{tempdir, TempDir};
use wiremock::{
    matchers::{header, method, path},
    Mock, MockServer, ResponseTemplate,
};

#[derive(Default)]
struct MemoryVault {
    values: Mutex<HashMap<String, String>>,
    writes: AtomicUsize,
    reads: AtomicUsize,
    fail_site_at: AtomicUsize,
    site_writes: AtomicUsize,
    fail_cleanup: AtomicBool,
}
impl Vault for MemoryVault {
    fn get(&self, key: &str) -> Result<String> {
        self.reads.fetch_add(1, Ordering::Relaxed);
        self.values
            .lock()
            .unwrap()
            .get(key)
            .cloned()
            .ok_or_else(|| AppError::new("credentials", "Missing fixture credential"))
    }
    fn set(&self, key: &str, value: &str) -> Result<()> {
        self.writes.fetch_add(1, Ordering::Relaxed);
        if value.is_empty() && self.fail_cleanup.load(Ordering::Relaxed) {
            return Err(AppError::new("credential_store", "Locked vault"));
        }
        if key.starts_with("site_credential:") && !value.is_empty() {
            let n = self.site_writes.fetch_add(1, Ordering::Relaxed) + 1;
            if self.fail_site_at.load(Ordering::Relaxed) == n {
                return Err(AppError::new("credential_store", "Locked vault"));
            }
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
fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/cookiecloud.json")).unwrap()
}
fn credentials() -> CookieCloudCredentials {
    CookieCloudCredentials {
        key: "test-key".into(),
        password: "test-password-中文".into(),
    }
}
fn encrypt(payload: Value) -> Value {
    let passphrase = hex::encode(Md5::digest("test-key-test-password-中文".as_bytes()));
    let salt = b"12345678";
    let mut key = vec![];
    let mut previous = vec![];
    while key.len() < 48 {
        let mut hash = Md5::new();
        hash.update(previous);
        hash.update(&passphrase.as_bytes()[..16]);
        hash.update(salt);
        previous = hash.finalize().to_vec();
        key.extend_from_slice(&previous);
    }
    let message = serde_json::to_vec(&payload).unwrap();
    let length = message.len();
    let mut buffer = message;
    buffer.resize(length + 16, 0);
    let encrypted = cbc::Encryptor::<aes::Aes256>::new_from_slices(&key[..32], &key[32..48])
        .unwrap()
        .encrypt_padded::<Pkcs7>(&mut buffer, length)
        .unwrap();
    let mut result = b"Salted__12345678".to_vec();
    result.extend_from_slice(encrypted);
    json!({"encrypted":STANDARD.encode(result)})
}
fn cookie(domain: &str, name: &str, value: &str) -> Value {
    json!({"domain":domain,"name":name,"value":value,"path":"/","session":true})
}
fn payload(cookies: Vec<Value>) -> Value {
    json!({"cookie_data":{"browser-export":cookies},"local_storage_data":{"never":"import this"}})
}
fn site(engine: &Engine, name: &str, url: &str) -> Site {
    engine
        .save_site(
            SiteConfig {
                name: name.into(),
                url: url.into(),
                ..Default::default()
            },
            Some("old=credential"),
        )
        .unwrap()
}
fn setup() -> (TempDir, Arc<Engine>, Arc<MemoryVault>) {
    let root = tempdir().unwrap();
    let vault = Arc::new(MemoryVault::default());
    let engine = Engine::with_vault(root.path(), vault.clone()).unwrap();
    (root, engine, vault)
}
fn configure(
    engine: &Engine,
    server: &MockServer,
    sites: &[&Site],
    enabled: bool,
) -> CookieCloudState {
    engine
        .save_cookiecloud(
            CookieCloudConfig {
                url: format!("{}/prefix", server.uri()),
                site_ids: sites.iter().map(|s| s.config.id.clone()).collect(),
                enabled,
                ..engine.cookiecloud().unwrap().config
            },
            Some(credentials()),
        )
        .unwrap()
}
async fn response(server: &MockServer, value: Value) {
    Mock::given(method("GET"))
        .and(path("/prefix/get/test-key"))
        .respond_with(ResponseTemplate::new(200).set_body_json(value))
        .mount(server)
        .await;
}
async fn wait(engine: &Engine, id: &str) -> CookieCloudReview {
    tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            let review = engine.cookiecloud_review(id).unwrap();
            if review.job.state != "running" {
                return review;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("CookieCloud job did not finish")
}
async fn preview(engine: &Arc<Engine>) -> CookieCloudPreview {
    let job = engine.start_cookiecloud_preview().unwrap();
    let result = wait(engine, &job.id).await;
    assert_eq!(result.job.state, "completed", "{:?}", result.job);
    result.preview.unwrap()
}
fn secret(vault: &MemoryVault, site: &Site) -> String {
    vault
        .get(&format!(
            "site_credential:{}:{}",
            site.config.id, site.revision
        ))
        .unwrap()
}

#[tokio::test]
async fn node_cryptojs_vector_decrypts_and_only_confirmed_sites_receive_vault_cookies() {
    let (_root, engine, vault) = setup();
    let server = MockServer::start().await;
    let tracker = site(&engine, "Tracker", "https://tracker.example.com");
    configure(&engine, &server, &[&tracker], false);
    response(&server, fixture()["response"].clone()).await;
    let review = preview(&engine).await;
    assert_eq!(review.entries[0].state, CookieCloudEntryState::Ready);
    assert_eq!(review.entries[0].cookie_count, 2);
    assert_eq!(secret(&vault, &tracker), "old=credential");
    let result = engine
        .apply_cookiecloud_preview(&review.id, vec![tracker.config.id.clone()])
        .unwrap();
    assert_eq!(
        result.rss_candidate_site_ids,
        vec![tracker.config.id.clone()]
    );
    let updated = engine.sites().unwrap().remove(0);
    assert_eq!(secret(&vault, &updated), "uid=42; session=fixture-session");
    assert_ne!(updated.revision, tracker.revision);
    assert_eq!(updated.config.url, tracker.config.url);
    assert!(updated.config.enabled);
    assert!(engine.cookiecloud().unwrap().last_success_at.is_some());
    let writes = vault.writes.load(Ordering::Relaxed);
    assert_eq!(
        engine
            .apply_cookiecloud_preview(&review.id, vec![tracker.config.id.clone()])
            .unwrap()
            .id,
        result.id
    );
    assert_eq!(vault.writes.load(Ordering::Relaxed), writes);
    let second = preview(&engine).await;
    assert_eq!(second.entries[0].state, CookieCloudEntryState::Unchanged);
}

#[tokio::test]
async fn browser_scope_expiry_security_partitioning_and_irrelevant_domains_are_filtered() {
    let (_root, engine, vault) = setup();
    let server = MockServer::start().await;
    let tracker = site(&engine, "Tracker", "https://tracker.example.com/prefix");
    configure(&engine, &server, &[&tracker], false);
    let mut cookies = vec![
        cookie(".example.com", "session", "parent"),
        cookie("tracker.example.com", "session", "specific"),
        cookie(".example.com", "other", "included"),
    ];
    for bad in [
        cookie("other.example.com", "hostonly", "wrong"),
        cookie("example.com.evil.test", "lookalike", "wrong"),
        cookie(".com", "suffix", "wrong"),
        cookie(".co.uk", "publicsuffix", "wrong"),
        cookie("tracker.example.com:443", "port", "wrong"),
        cookie("tracker.example.com/", "slash", "wrong"),
        cookie("tracker.example.com\n", "control", "wrong"),
        cookie(
            "tracker.example.com",
            "CookieAutoDeleteBrowsingDataCleanup",
            "ignored",
        ),
        cookie("tracker.example.com", "bad;name", "wrong"),
        cookie("tracker.example.com", "injection", "wrong\r\nvalue"),
    ] {
        cookies.push(bad);
    }
    let mut expired = cookie("tracker.example.com", "expired", "wrong");
    expired["session"] = json!(false);
    expired["expirationDate"] = json!(1);
    cookies.push(expired);
    let mut partition = cookie("tracker.example.com", "partition", "wrong");
    partition["partitionKey"] = json!({"topLevelSite":"https://other.test"});
    cookies.push(partition);
    let mut path_cookie = cookie("tracker.example.com", "path", "specific");
    path_cookie["path"] = json!("/prefix");
    cookies.push(path_cookie);
    let mut wrong_path = cookie("tracker.example.com", "wrongpath", "wrong");
    wrong_path["path"] = json!("/prefix-other");
    cookies.push(wrong_path);
    response(&server, encrypt(payload(cookies))).await;
    let review = preview(&engine).await;
    assert_eq!(review.entries[0].cookie_count, 3);
    engine
        .apply_cookiecloud_preview(&review.id, vec![tracker.config.id.clone()])
        .unwrap();
    let header = secret(&vault, &engine.sites().unwrap()[0]);
    assert!(header.contains("session=specific"));
    assert!(header.contains("path=specific"));
    assert!(header.contains("other=included"));
    assert!(!header.contains("wrong"));
    assert!(!header.contains("parent"));
}

#[tokio::test]
async fn conflicting_browser_profiles_cloudflare_only_and_http_secure_cookies_do_not_update() {
    let (_root, engine, _vault) = setup();
    let server = MockServer::start().await;
    let a = site(&engine, "A", "https://a.example.com");
    let b = site(&engine, "B", "https://b.example.com");
    let c = site(&engine, "C", "http://c.example.com");
    configure(&engine, &server, &[&a, &b, &c], false);
    let mut secure = cookie("c.example.com", "login", "secret");
    secure["secure"] = json!(true);
    response(
        &server,
        encrypt(payload(vec![
            cookie("a.example.com", "session", "one"),
            cookie("a.example.com", "session", "two"),
            cookie("b.example.com", "cf_clearance", "challenge"),
            secure,
        ])),
    )
    .await;
    let review = preview(&engine).await;
    assert_eq!(
        review.entries.iter().map(|e| e.state).collect::<Vec<_>>(),
        vec![
            CookieCloudEntryState::Ambiguous,
            CookieCloudEntryState::NoCookies,
            CookieCloudEntryState::NoCookies
        ]
    );
    assert_eq!(
        engine
            .apply_cookiecloud_preview(&review.id, vec![a.config.id.clone()])
            .unwrap_err()
            .code,
        "cookiecloud_selection"
    );
}

#[tokio::test]
async fn allowlist_exclusions_paused_sites_and_api_keys_are_preserved() {
    let (_root, engine, vault) = setup();
    let server = MockServer::start().await;
    let a = site(&engine, "A", "https://a.example.com");
    let b = site(&engine, "B", "https://b.example.com");
    let c = site(&engine, "C", "https://c.example.com");
    let d = engine
        .save_site(
            SiteConfig {
                name: "D".into(),
                url: "https://d.example.com".into(),
                enabled: false,
                ..Default::default()
            },
            Some("paused=secret"),
        )
        .unwrap();
    let api = engine
        .save_site(
            SiteConfig {
                name: "API".into(),
                url: "https://api.example.com".into(),
                kind: SiteKind::Mtorrent,
                ..Default::default()
            },
            Some("private-api-key"),
        )
        .unwrap();
    let state = configure(&engine, &server, &[&a, &b, &d, &api], false);
    let mut config = state.config;
    config.excluded_domains = vec![".b.example.com".into()];
    engine.save_cookiecloud(config, None).unwrap();
    response(
        &server,
        encrypt(payload(vec![cookie(".example.com", "session", "new")])),
    )
    .await;
    let review = preview(&engine).await;
    let states = review
        .entries
        .iter()
        .map(|e| (e.name.as_str(), e.state))
        .collect::<HashMap<_, _>>();
    assert_eq!(states["A"], CookieCloudEntryState::Ready);
    assert_eq!(states["B"], CookieCloudEntryState::Excluded);
    assert_eq!(states["C"], CookieCloudEntryState::NotSelected);
    assert_eq!(states["D"], CookieCloudEntryState::Disabled);
    assert_eq!(states["API"], CookieCloudEntryState::Unsupported);
    engine
        .apply_cookiecloud_preview(&review.id, vec![a.config.id.clone()])
        .unwrap();
    for unchanged in [b, c, d, api] {
        assert_eq!(
            engine
                .sites()
                .unwrap()
                .iter()
                .find(|s| s.config.id == unchanged.config.id)
                .unwrap()
                .revision,
            unchanged.revision
        );
        assert!(!secret(&vault, &unchanged).is_empty());
    }
}

#[tokio::test]
async fn local_snapshots_follow_vault_backups_and_credential_replacement() {
    use moviepilot_core::{
        accounts::{Access, Accounts},
        mcp::McpConfig,
        vault::ProfileVault,
    };

    let root = tempdir().unwrap();
    let engine = Engine::open_managed(root.path()).unwrap();
    let accounts = Accounts::new(&engine.db);
    let password = uuid::Uuid::new_v4().simple().to_string();
    let owner = accounts.initialize("owner", &password).unwrap();
    let token = accounts
        .issue_token(
            owner.id,
            Access::Rest {
                operations: ["compatibility_api".to_owned()].into_iter().collect(),
            },
            chrono::TimeDelta::hours(1),
        )
        .unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    engine
        .save_mcp_config(McpConfig {
            enabled: true,
            port,
            ..Default::default()
        })
        .await
        .unwrap();
    let url = format!("http://127.0.0.1:{port}/cookiecloud");
    let saved = engine
        .save_cookiecloud(
            CookieCloudConfig {
                url: url.clone(),
                enabled: true,
                ..Default::default()
            },
            Some(credentials()),
        )
        .unwrap();
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let read = || {
        http.get(format!("{url}/get/test-key"))
            .bearer_auth(&token.token)
    };
    assert_eq!(
        read().send().await.unwrap().status(),
        reqwest::StatusCode::NOT_FOUND
    );
    let snapshot = encrypt(payload(vec![cookie(
        ".example.com",
        "session",
        "private-cookie",
    )]));
    let encrypted = snapshot["encrypted"].as_str().unwrap();
    http.post(format!("{url}/update"))
        .bearer_auth(&token.token)
        .json(&json!({"uuid":"test-key","encrypted":encrypted}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    assert_eq!(
        read().send().await.unwrap().json::<Value>().await.unwrap(),
        snapshot
    );
    let rows = engine.db.list::<Value>("cookiecloud").unwrap();
    assert_eq!(rows.len(), 1);
    let revision = rows[0]["credential_revision"].as_str().unwrap();
    let key = format!("cookiecloud_snapshot:{revision}");
    engine.stop_mcp_server().await.unwrap();
    drop(engine);

    let vault = ProfileVault::new(root.path());
    let backup = root.path().join("snapshot-backup");
    vault.backup(&backup).unwrap();
    let sealed = std::fs::read_to_string(&backup).unwrap();
    for secret in [encrypted, "private-cookie", "test-password", "test-key"] {
        assert!(!rows[0].to_string().contains(secret));
        assert!(!sealed.contains(secret));
    }
    vault.set(&key, "").unwrap();
    vault.restore(&backup, None, true).unwrap();
    assert_eq!(vault.get(&key).unwrap(), encrypted);

    let engine = Engine::open_managed(root.path()).unwrap();
    engine
        .save_cookiecloud(
            saved.config,
            Some(CookieCloudCredentials {
                key: "replacement".into(),
                password: uuid::Uuid::new_v4().simple().to_string(),
            }),
        )
        .unwrap();
    assert_eq!(vault.get(&key).unwrap_err().code, "credentials");
}

#[tokio::test]
async fn public_commands_jobs_database_and_debug_output_exclude_keys_passwords_and_cookies() {
    let (_root, engine, _vault) = setup();
    let server = MockServer::start().await;
    let tracker = site(&engine, "Tracker", "https://tracker.example.com");
    configure(&engine, &server, &[&tracker], false);
    response(&server, fixture()["response"].clone()).await;
    let review = preview(&engine).await;
    engine
        .apply_cookiecloud_preview(&review.id, vec![tracker.config.id.clone()])
        .unwrap();
    let state = engine.execute(CommandRequest::Cookiecloud).await.unwrap();
    let public = format!(
        "{}{}{:?}",
        state,
        serde_json::to_string(&review).unwrap(),
        CommandRequest::SaveCookiecloud {
            config: engine.cookiecloud().unwrap().config,
            credentials: Some(credentials())
        }
    );
    for secret in [
        "test-key",
        "test-password",
        "fixture-session",
        "session=",
        "old=credential",
    ] {
        assert!(!public.contains(secret), "credential material was exposed");
    }
    let persisted = {
        let mut bodies = String::new();
        for collection in [
            "settings",
            "sites",
            "cookiecloud",
            "cookiecloud_results",
            "cookiecloud_cleanup",
            "jobs",
        ] {
            for value in engine.db.list::<Value>(collection).unwrap() {
                bodies.push(' ');
                bodies.push_str(&value.to_string());
            }
        }
        bodies
    };
    for secret in [
        "test-key",
        "test-password",
        "fixture-session",
        "old=credential",
    ] {
        assert!(
            !persisted.contains(secret),
            "credential material was exposed"
        );
    }
}

#[tokio::test]
async fn invalid_configuration_and_partial_credentials_fail_before_vault_mutation() {
    let (_root, engine, vault) = setup();
    let baseline = vault.writes.load(Ordering::Relaxed);
    for url in [
        "file:///tmp/cookies",
        "https://user:password@example.com",
        "https://example.com?token=private",
    ] {
        let config = CookieCloudConfig {
            url: url.into(),
            ..Default::default()
        };
        assert_eq!(
            engine
                .save_cookiecloud(config, Some(credentials()))
                .unwrap_err()
                .code,
            "cookiecloud_configuration"
        );
    }
    for pair in [
        ("", "password"),
        ("key", ""),
        ("../key", "password"),
        ("key", "password\n"),
    ] {
        assert_eq!(
            engine
                .save_cookiecloud(
                    CookieCloudConfig::default(),
                    Some(CookieCloudCredentials {
                        key: pair.0.into(),
                        password: pair.1.into()
                    })
                )
                .unwrap_err()
                .code,
            "cookiecloud_credentials"
        );
    }
    assert_eq!(vault.writes.load(Ordering::Relaxed), baseline);
    assert_eq!(
        engine.start_cookiecloud_preview().unwrap_err().code,
        "cookiecloud_configuration"
    );
}

#[tokio::test]
async fn changing_server_requires_new_credentials_and_stale_config_saves_are_rejected() {
    let (_root, engine, vault) = setup();
    let server = MockServer::start().await;
    let tracker = site(&engine, "Tracker", "https://tracker.example.com");
    let state = configure(&engine, &server, &[&tracker], false);
    let mut changed = state.config.clone();
    changed.url = "https://new.example".into();
    assert_eq!(
        engine
            .save_cookiecloud(changed.clone(), None)
            .unwrap_err()
            .code,
        "cookiecloud_credential_target"
    );
    let saved = engine
        .save_cookiecloud(changed, Some(credentials()))
        .unwrap();
    assert_eq!(
        engine
            .save_cookiecloud(state.config, None)
            .unwrap_err()
            .code,
        "cookiecloud_changed"
    );
    assert_eq!(
        vault
            .values
            .lock()
            .unwrap()
            .keys()
            .filter(|k| k.starts_with("cookiecloud_credential:"))
            .count(),
        1
    );
    let cleared = engine
        .save_cookiecloud(
            saved.config,
            Some(CookieCloudCredentials {
                key: "".into(),
                password: "".into(),
            }),
        )
        .unwrap();
    assert!(!cleared.credentials_saved);
    assert!(vault
        .values
        .lock()
        .unwrap()
        .keys()
        .all(|k| !k.starts_with("cookiecloud_credential:")));
}

#[tokio::test]
async fn site_or_cloud_edits_make_reviews_stale_before_any_partial_write() {
    for edit_cloud in [false, true] {
        let (_root, engine, vault) = setup();
        let server = MockServer::start().await;
        let a = site(&engine, "A", "https://a.example.com");
        let b = site(&engine, "B", "https://b.example.com");
        configure(&engine, &server, &[&a, &b], false);
        response(
            &server,
            encrypt(payload(vec![cookie(".example.com", "session", "new")])),
        )
        .await;
        let review = preview(&engine).await;
        if edit_cloud {
            let mut config = engine.cookiecloud().unwrap().config;
            config.excluded_domains = vec!["example.com".into()];
            engine.save_cookiecloud(config, None).unwrap();
        } else {
            let mut config = b.config.clone();
            config.name = "B changed".into();
            engine.save_site(config, None).unwrap();
        }
        let writes = vault.writes.load(Ordering::Relaxed);
        let code = engine
            .apply_cookiecloud_preview(&review.id, vec![a.config.id.clone(), b.config.id.clone()])
            .unwrap_err()
            .code;
        assert!(["cookiecloud_changed", "cookiecloud_expired"].contains(&code.as_str()));
        assert_eq!(vault.writes.load(Ordering::Relaxed), writes);
        assert_eq!(
            engine
                .sites()
                .unwrap()
                .iter()
                .find(|s| s.config.id == a.config.id)
                .unwrap()
                .revision,
            a.revision
        );
    }
}

#[tokio::test]
async fn sqlite_failure_rolls_back_all_site_versions_and_new_vault_entries() {
    let (_root, engine, vault) = setup();
    let server = MockServer::start().await;
    let a = site(&engine, "A", "https://a.example.com");
    let b = site(&engine, "B", "https://b.example.com");
    configure(&engine, &server, &[&a, &b], false);
    response(
        &server,
        encrypt(payload(vec![cookie(".example.com", "session", "new")])),
    )
    .await;
    let review = preview(&engine).await;
    engine
        .db
        .inject_failure(Some(moviepilot_core::db::WriteFailure {
            reject_put: Some(("sites".into(), None)),
            ..Default::default()
        }));
    assert_eq!(
        engine
            .apply_cookiecloud_preview(&review.id, vec![a.config.id.clone(), b.config.id.clone()])
            .unwrap_err()
            .code,
        "database"
    );
    for site in [&a, &b] {
        assert_eq!(secret(&vault, site), "old=credential");
        assert_eq!(
            engine
                .sites()
                .unwrap()
                .iter()
                .find(|s| s.config.id == site.config.id)
                .unwrap()
                .revision,
            site.revision
        );
    }
    assert_eq!(
        vault
            .values
            .lock()
            .unwrap()
            .keys()
            .filter(|k| k.starts_with("site_credential:"))
            .count(),
        2
    );
    assert!(engine
        .db
        .list::<Value>("cookiecloud_results")
        .unwrap()
        .is_empty());
    engine.db.inject_failure(None);
    engine
        .apply_cookiecloud_preview(&review.id, vec![a.config.id.clone(), b.config.id.clone()])
        .unwrap();
}

#[tokio::test]
async fn vault_failure_preserves_old_versions_and_restart_cleans_orphaned_credentials() {
    let (root, engine, vault) = setup();
    let server = MockServer::start().await;
    let a = site(&engine, "A", "https://a.example.com");
    let b = site(&engine, "B", "https://b.example.com");
    configure(&engine, &server, &[&a, &b], false);
    response(
        &server,
        encrypt(payload(vec![cookie(".example.com", "session", "new")])),
    )
    .await;
    let review = preview(&engine).await;
    vault.site_writes.store(0, Ordering::Relaxed);
    vault.fail_site_at.store(2, Ordering::Relaxed);
    vault.fail_cleanup.store(true, Ordering::Relaxed);
    assert_eq!(
        engine
            .apply_cookiecloud_preview(&review.id, vec![a.config.id.clone(), b.config.id.clone()])
            .unwrap_err()
            .code,
        "credential_store"
    );
    assert!(!engine
        .db
        .list::<Value>("cookiecloud_cleanup")
        .unwrap()
        .is_empty());
    drop(engine);
    vault.fail_cleanup.store(false, Ordering::Relaxed);
    vault.fail_site_at.store(0, Ordering::Relaxed);
    let engine = Engine::with_vault(root.path(), vault.clone()).unwrap();
    assert!(engine
        .db
        .list::<Value>("cookiecloud_cleanup")
        .unwrap()
        .is_empty());
    assert_eq!(secret(&vault, &a), "old=credential");
    assert_eq!(secret(&vault, &b), "old=credential");
    assert_eq!(
        vault
            .values
            .lock()
            .unwrap()
            .keys()
            .filter(|k| k.starts_with("site_credential:"))
            .count(),
        2
    );
    assert_eq!(
        engine
            .apply_cookiecloud_preview(&review.id, vec![a.config.id.clone()])
            .unwrap_err()
            .code,
        "cookiecloud_expired"
    );
}

#[tokio::test]
async fn scheduled_sync_is_opt_in_due_bounded_and_does_not_replay_on_restart() {
    let (root, engine, vault) = setup();
    let cloud = MockServer::start().await;
    let tracker_server = MockServer::start().await;
    let tracker = site(&engine, "Tracker", &tracker_server.uri());
    configure(&engine, &cloud, &[&tracker], false);
    response(
        &cloud,
        encrypt(payload(vec![cookie("127.0.0.1", "session", "fresh-login")])),
    )
    .await;
    Mock::given(method("POST"))
        .and(path("/getrss.php"))
        .and(header("Cookie", "session=fresh-login"))
        .respond_with(ResponseTemplate::new(503))
        .expect(1)
        .mount(&tracker_server)
        .await;
    engine.schedule_cookiecloud().unwrap();
    assert!(engine.db.list::<Job>("jobs").unwrap().is_empty());
    let mut config = engine.cookiecloud().unwrap().config;
    config.enabled = true;
    engine.save_cookiecloud(config, None).unwrap();
    engine.schedule_cookiecloud().unwrap();
    let job = engine
        .db
        .list::<Job>("jobs")
        .unwrap()
        .into_iter()
        .find(|job| job.kind == "cookiecloud")
        .unwrap();
    assert_eq!(wait(&engine, &job.id).await.job.state, "completed");
    assert!(engine.cookiecloud().unwrap().last_result.unwrap().automatic);
    let synced_site = engine.sites().unwrap().remove(0);
    assert_eq!(secret(&vault, &synced_site), "session=fresh-login");
    assert!(engine.rss_feeds().unwrap().is_empty());
    engine.schedule_cookiecloud().unwrap();
    drop(engine);
    let engine = Engine::with_vault(root.path(), vault).unwrap();
    engine.schedule_cookiecloud().unwrap();
    let jobs = engine.db.list::<Job>("jobs").unwrap();
    assert_eq!(
        jobs.iter().filter(|job| job.kind == "cookiecloud").count(),
        1
    );
    let rss_jobs = jobs
        .iter()
        .filter(|job| job.kind == "site_rss")
        .collect::<Vec<_>>();
    assert_eq!(rss_jobs.len(), 1);
    assert_eq!(rss_jobs[0].state, "failed");
    assert_eq!(cloud.received_requests().await.unwrap().len(), 1);
    tracker_server.verify().await;
    tracker_server.reset().await;

    Mock::given(method("POST"))
        .and(path("/getrss.php"))
        .and(header("Cookie", "session=fresh-login"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_string("<a class='gen_rsslink' href='/rss.php?key=fixture'>RSS</a>"),
        )
        .expect(1)
        .mount(&tracker_server)
        .await;
    Mock::given(method("GET"))
        .and(path("/rss.php"))
        .respond_with(
            ResponseTemplate::new(200).set_body_string(
                "<rss version='2.0'><channel><title>Tracker</title></channel></rss>",
            ),
        )
        .expect(1)
        .mount(&tracker_server)
        .await;
    let mut saved = engine
        .db
        .get::<Value>("cookiecloud", "main")
        .unwrap()
        .unwrap();
    saved["last_attempt_at"] = json!("2020-01-01T00:00:00Z");
    engine.db.put("cookiecloud", "main", &saved).unwrap();
    engine.schedule_cookiecloud().unwrap();
    let retry = engine
        .db
        .list::<Job>("jobs")
        .unwrap()
        .into_iter()
        .find(|candidate| candidate.kind == "cookiecloud" && candidate.id != job.id)
        .unwrap();
    assert_eq!(wait(&engine, &retry.id).await.job.state, "completed");
    assert_eq!(engine.sites().unwrap()[0].revision, synced_site.revision);
    let feeds = engine.rss_feeds().unwrap();
    assert_eq!(feeds.len(), 1);
    assert!(feeds[0].enabled);
    assert_eq!(feeds[0].name, "Tracker");
    assert_eq!(cloud.received_requests().await.unwrap().len(), 2);
}

#[tokio::test]
async fn network_authentication_redirect_and_retry_errors_remain_actionable_and_private() {
    for (status, expected, calls) in [
        (401, "authentication", 1),
        (403, "authentication", 1),
        (302, "service_response", 1),
        (500, "service_unavailable", 3),
    ] {
        let (_root, engine, _vault) = setup();
        let server = MockServer::start().await;
        let tracker = site(&engine, "Tracker", "https://tracker.example.com");
        configure(&engine, &server, &[&tracker], false);
        Mock::given(method("GET"))
            .respond_with(
                ResponseTemplate::new(status)
                    .insert_header("Location", "http://other.invalid/private")
                    .set_body_string("private-browser-data"),
            )
            .expect(calls)
            .mount(&server)
            .await;
        let job = engine.start_cookiecloud_preview().unwrap();
        let result = wait(&engine, &job.id).await;
        assert_eq!(result.job.state, "failed");
        assert_eq!(
            engine.cookiecloud().unwrap().last_error.as_deref(),
            Some(expected)
        );
        assert!(!result.job.detail.contains("test-key"));
        assert!(!result.job.detail.contains("private-browser-data"));
        assert!(result.preview.is_none());
    }
}

#[tokio::test]
async fn malformed_envelopes_and_payload_bounds_never_change_sites() {
    for (response_value, expected) in [
        (json!({"cookie_data":{}}), "cookiecloud_decrypt"),
        (json!({"encrypted":"not base64"}), "cookiecloud_decrypt"),
        (
            json!({"encrypted":STANDARD.encode(b"Salted__12345678not-a-valid-block")}),
            "cookiecloud_decrypt",
        ),
        (encrypt(json!({"cookie_data":[]})), "cookiecloud_response"),
        (
            encrypt(json!({"cookie_data":{"bad":[{"name":"missing-domain"}]}})),
            "cookiecloud_response",
        ),
        (
            encrypt(payload(
                (0..10001)
                    .map(|_| cookie("tracker.example.com", "x", "y"))
                    .collect(),
            )),
            "cookiecloud_limit",
        ),
    ] {
        let (_root, engine, vault) = setup();
        let server = MockServer::start().await;
        let tracker = site(&engine, "Tracker", "https://tracker.example.com");
        configure(&engine, &server, &[&tracker], false);
        response(&server, response_value).await;
        let job = engine.start_cookiecloud_preview().unwrap();
        assert_eq!(wait(&engine, &job.id).await.job.state, "failed");
        assert_eq!(
            engine.cookiecloud().unwrap().last_error.as_deref(),
            Some(expected)
        );
        assert_eq!(secret(&vault, &tracker), "old=credential");
    }
    let (_root, engine, _vault) = setup();
    let server = MockServer::start().await;
    let tracker = site(&engine, "Tracker", "https://tracker.example.com");
    configure(&engine, &server, &[&tracker], false);
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_string("x".repeat(2 * 1024 * 1024 + 1)))
        .mount(&server)
        .await;
    let job = engine.start_cookiecloud_preview().unwrap();
    wait(&engine, &job.id).await;
    assert_eq!(
        engine.cookiecloud().unwrap().last_error.as_deref(),
        Some("cookiecloud_limit")
    );
}

#[tokio::test]
async fn wrong_password_rejects_a_valid_independent_encrypted_payload() {
    let (_root, engine, vault) = setup();
    let server = MockServer::start().await;
    let tracker = site(&engine, "Tracker", "https://tracker.example.com");
    let saved = configure(&engine, &server, &[&tracker], false);
    engine
        .save_cookiecloud(
            saved.config,
            Some(CookieCloudCredentials {
                key: credentials().key,
                password: uuid::Uuid::new_v4().simple().to_string(),
            }),
        )
        .unwrap();
    response(&server, fixture()["response"].clone()).await;
    let job = engine.start_cookiecloud_preview().unwrap();
    let review = wait(&engine, &job.id).await;
    assert_eq!(review.job.state, "failed");
    assert!(review.preview.is_none());
    assert_eq!(
        engine.cookiecloud().unwrap().last_error.as_deref(),
        Some("cookiecloud_decrypt")
    );
    assert_eq!(secret(&vault, &tracker), "old=credential");
}

#[tokio::test]
async fn deadline_bounds_network_wait_and_configuration_changes_invalidate_inflight_reads() {
    let (_root, engine, vault) = setup();
    let server = MockServer::start().await;
    let tracker = site(&engine, "Tracker", "https://tracker.example.com");
    let saved = configure(&engine, &server, &[&tracker], false);
    engine
        .save_cookiecloud(
            CookieCloudConfig {
                timeout_seconds: 3,
                ..saved.config
            },
            None,
        )
        .unwrap();
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(fixture()["response"].clone())
                .set_delay(Duration::from_secs(5)),
        )
        .mount(&server)
        .await;
    let started = std::time::Instant::now();
    let job = engine.start_cookiecloud_preview().unwrap();
    assert_eq!(wait(&engine, &job.id).await.job.state, "failed");
    assert!(started.elapsed() < Duration::from_secs(5));
    assert_eq!(
        engine.cookiecloud().unwrap().last_error.as_deref(),
        Some("timeout")
    );
    assert_eq!(secret(&vault, &tracker), "old=credential");
    server.reset().await;
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(fixture()["response"].clone())
                .set_delay(Duration::from_millis(200)),
        )
        .mount(&server)
        .await;
    let job = engine.start_cookiecloud_preview().unwrap();
    tokio::time::timeout(Duration::from_secs(2), async {
        while server.received_requests().await.unwrap().is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    let saved = engine.cookiecloud().unwrap();
    engine
        .save_cookiecloud(
            CookieCloudConfig {
                excluded_domains: vec!["example.com".into()],
                ..saved.config
            },
            None,
        )
        .unwrap();
    let result = wait(&engine, &job.id).await;
    assert_eq!(result.job.state, "failed");
    assert!(result.preview.is_none());
    assert_eq!(
        result
            .job
            .localized_detail
            .as_ref()
            .map(|v| serde_json::to_value(v).unwrap()["code"].clone()),
        Some(json!("cookiecloud_changed"))
    );
    // A late failure from the old connection must not overwrite new settings/status.
    assert!(engine.cookiecloud().unwrap().last_error.is_none());
    assert_eq!(secret(&vault, &tracker), "old=credential");
}

#[tokio::test]
async fn cancellation_interrupts_a_stalled_response_body() {
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };
    let (_root, engine, vault) = setup();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (sent, received) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = Vec::new();
        let mut buffer = [0; 1024];
        while !request.windows(4).any(|part| part == b"\r\n\r\n") {
            let count = socket.read(&mut buffer).await.unwrap();
            assert!(count > 0);
            request.extend_from_slice(&buffer[..count]);
            assert!(request.len() <= 8192);
        }
        socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4096\r\nContent-Type: application/json\r\n\r\n{").await.unwrap();
        let _ = sent.send(());
        tokio::time::sleep(Duration::from_secs(20)).await;
    });
    let tracker = site(&engine, "Tracker", "https://tracker.example.com");
    engine
        .save_cookiecloud(
            CookieCloudConfig {
                url: format!("http://{address}"),
                site_ids: vec![tracker.config.id.clone()],
                ..Default::default()
            },
            Some(credentials()),
        )
        .unwrap();
    let job = engine.start_cookiecloud_preview().unwrap();
    tokio::time::timeout(Duration::from_secs(2), received)
        .await
        .unwrap()
        .unwrap();
    let started = std::time::Instant::now();
    engine.cancel_job(&job.id).unwrap();
    assert_eq!(wait(&engine, &job.id).await.job.state, "cancelled");
    assert!(started.elapsed() < Duration::from_secs(2));
    assert_eq!(secret(&vault, &tracker), "old=credential");
    server.abort();
}

#[tokio::test]
async fn explicit_selection_discard_and_review_quotas_never_write_unreviewed_cookies() {
    let (_root, engine, vault) = setup();
    let server = MockServer::start().await;
    let a = site(&engine, "A", "https://a.example.com");
    let b = site(&engine, "B", "https://b.example.com");
    configure(&engine, &server, &[&a, &b], false);
    // The legacy domain-map envelope is accepted, without importing local storage.
    response(
        &server,
        encrypt(json!({"example.com":[cookie(".example.com", "session", "legacy")]})),
    )
    .await;
    let review = preview(&engine).await;
    let writes = vault.writes.load(Ordering::Relaxed);
    for selection in [
        vec![],
        vec!["unknown".into()],
        vec![a.config.id.clone(), a.config.id.clone()],
    ] {
        assert_eq!(
            engine
                .apply_cookiecloud_preview(&review.id, selection)
                .unwrap_err()
                .code,
            "cookiecloud_selection"
        );
    }
    assert_eq!(vault.writes.load(Ordering::Relaxed), writes);
    engine
        .apply_cookiecloud_preview(&review.id, vec![a.config.id.clone()])
        .unwrap();
    assert_eq!(
        secret(&vault, &engine.sites().unwrap()[0]),
        "session=legacy"
    );
    assert_eq!(secret(&vault, &b), "old=credential");
    assert_eq!(
        engine
            .apply_cookiecloud_preview(&review.id, vec![b.config.id.clone()])
            .unwrap_err()
            .code,
        "cookiecloud_selection"
    );
    let discarded = preview(&engine).await;
    engine.discard_cookiecloud_preview(&discarded.id).unwrap();
    engine.discard_cookiecloud_preview(&discarded.id).unwrap();
    assert!(engine
        .cookiecloud_review(&discarded.id)
        .unwrap()
        .preview
        .is_none());
    assert_eq!(
        engine
            .apply_cookiecloud_preview(&discarded.id, vec![b.config.id.clone()])
            .unwrap_err()
            .code,
        "cookiecloud_expired"
    );
    let mut reviews = vec![];
    for _ in 0..8 {
        reviews.push(preview(&engine).await);
    }
    let job = engine.start_cookiecloud_preview().unwrap();
    assert_eq!(wait(&engine, &job.id).await.job.state, "failed");
    assert_eq!(
        engine.cookiecloud().unwrap().last_error.as_deref(),
        Some("cookiecloud_limit")
    );
    engine.discard_cookiecloud_preview(&reviews[0].id).unwrap();
    preview(&engine).await;
    assert_eq!(secret(&vault, &b), "old=credential");
}

#[tokio::test]
async fn configuration_transaction_rollback_and_crash_cleanup_preserve_active_credentials() {
    let (root, engine, vault) = setup();
    let server = MockServer::start().await;
    let tracker = site(&engine, "Tracker", "https://tracker.example.com");
    let saved = configure(&engine, &server, &[&tracker], false);
    engine
        .db
        .inject_failure(Some(moviepilot_core::db::WriteFailure {
            reject_put: Some(("cookiecloud".into(), None)),
            ..Default::default()
        }));
    let old_values = vault.values.lock().unwrap().clone();
    assert_eq!(
        engine
            .save_cookiecloud(
                saved.config.clone(),
                Some(CookieCloudCredentials {
                    key: "replacement".into(),
                    password: uuid::Uuid::new_v4().simple().to_string()
                })
            )
            .unwrap_err()
            .code,
        "database"
    );
    assert_eq!(*vault.values.lock().unwrap(), old_values);
    assert_eq!(
        engine.cookiecloud().unwrap().config.revision,
        saved.config.revision
    );
    engine.db.inject_failure(None);
    // Crash cleanup discards orphaned versions, never active versions or other services.
    let active = old_values.keys().cloned().collect::<Vec<_>>();
    let orphan = format!("cookiecloud_credential:{}", uuid::Uuid::new_v4());
    vault.set(&orphan, "orphaned fixture").unwrap();
    vault
        .set("unrelated_credential", "retained fixture")
        .unwrap();
    let mut keys = active.clone();
    keys.extend([orphan.clone(), "unrelated_credential".into()]);
    engine
        .db
        .put("cookiecloud_cleanup", "crash-fixture", &keys)
        .unwrap();
    drop(engine);
    let engine = Engine::with_vault(root.path(), vault.clone()).unwrap();
    for key in active {
        assert_eq!(vault.get(&key).unwrap(), old_values[&key]);
    }
    assert!(vault.get(&orphan).is_err());
    assert_eq!(
        vault.get("unrelated_credential").unwrap(),
        "retained fixture"
    );
    assert!(engine
        .db
        .list::<Value>("cookiecloud_cleanup")
        .unwrap()
        .is_empty());
    for domain in [
        "example.com:443",
        "https://example.com",
        "example.com/",
        "..example.com",
    ] {
        let mut config = engine.cookiecloud().unwrap().config;
        config.excluded_domains = vec![domain.into()];
        assert_eq!(
            engine.save_cookiecloud(config, None).unwrap_err().code,
            "cookiecloud_configuration"
        );
    }
}

#[tokio::test]
async fn cancellation_releases_the_preview_gate_without_publishing_cookies() {
    let (_root, engine, vault) = setup();
    let server = MockServer::start().await;
    let tracker = site(&engine, "Tracker", "https://tracker.example.com");
    configure(&engine, &server, &[&tracker], false);
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(fixture()["response"].clone())
                .set_delay(Duration::from_millis(800)),
        )
        .mount(&server)
        .await;
    let job = engine.start_cookiecloud_preview().unwrap();
    assert_eq!(engine.start_cookiecloud_preview().unwrap_err().code, "busy");
    engine.cancel_job(&job.id).unwrap();
    let result = wait(&engine, &job.id).await;
    assert_eq!(result.job.state, "cancelled");
    assert!(result.preview.is_none());
    assert_eq!(secret(&vault, &tracker), "old=credential");
    let second = engine.start_cookiecloud_preview().unwrap();
    assert_eq!(wait(&engine, &second.id).await.job.state, "completed");
}

#[tokio::test]
async fn synced_cookie_is_used_by_the_actual_native_site_adapter() {
    let (_root, engine, _vault) = setup();
    let cloud = MockServer::start().await;
    let tracker_server = MockServer::start().await;
    let tracker = site(&engine, "Tracker", &tracker_server.uri());
    configure(&engine, &cloud, &[&tracker], false);
    response(
        &cloud,
        encrypt(payload(vec![cookie("127.0.0.1", "session", "fresh-login")])),
    )
    .await;
    let review = preview(&engine).await;
    engine
        .apply_cookiecloud_preview(&review.id, vec![tracker.config.id.clone()])
        .unwrap();
    Mock::given(method("GET")).and(path("/torrents.php")).and(header("Cookie","session=fresh-login")).respond_with(ResponseTemplate::new(200).set_body_string("<table class='torrents'><tr><th>Name</th><th>Size</th><th>Seeders</th></tr><tr><td><a href='details.php?id=1'>A Film 2026</a><a href='download.php?id=1'>Download</a></td><td>1 GiB</td><td>8</td></tr></table>")).expect(1).mount(&tracker_server).await;
    assert_eq!(
        engine
            .test_site(&tracker.config.id)
            .await
            .unwrap()
            .last_results,
        Some(1)
    );
}
