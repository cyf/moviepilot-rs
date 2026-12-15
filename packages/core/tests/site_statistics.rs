use moviepilot_core::{
    commands::CommandRequest, models::*, providers::SiteProvider, sites::statistics::*,
    sites::DirectSite, vault::Vault, AppError, Engine, Result,
};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use tempfile::{tempdir, TempDir};
use wiremock::{
    matchers::{body_partial_json, header, method, path, query_param},
    Mock, MockServer, ResponseTemplate,
};

const COOKIE: &str = "uid=42; secret=PRIVATE_COOKIE";
#[derive(Default)]
struct MemoryVault(Mutex<HashMap<String, String>>);
impl Vault for MemoryVault {
    fn get(&self, key: &str) -> Result<String> {
        self.0
            .lock()
            .unwrap()
            .get(key)
            .cloned()
            .ok_or_else(|| AppError::new("credentials", "Missing fixture secret"))
    }
    fn set(&self, key: &str, value: &str) -> Result<()> {
        self.0.lock().unwrap().insert(key.into(), value.into());
        Ok(())
    }
}
fn setup() -> (TempDir, Arc<Engine>, Arc<MemoryVault>) {
    let root = tempdir().unwrap();
    let vault = Arc::new(MemoryVault::default());
    let engine = Engine::with_vault(root.path(), vault.clone()).unwrap();
    (root, engine, vault)
}
fn config(server: &MockServer, kind: SiteKind) -> SiteConfig {
    SiteConfig {
        name: "测试 Tracker".into(),
        url: format!("{}/tracker", server.uri()),
        kind,
        ..Default::default()
    }
}
fn site(engine: &Engine, server: &MockServer) -> Site {
    engine
        .save_site(config(server, SiteKind::NexusPhp), Some(COOKIE))
        .unwrap()
}
fn profile(id: &str, uploaded: &str) -> String {
    format!(
        r#"<html><a href="userdetails.php?id={id}">影迷 Alice</a><table><tr><td>上传量</td><td>{uploaded}</td></tr><tr><td>下载量</td><td>2 GiB</td></tr><tr><td>分享率</td><td>4.0</td></tr><tr><td>等级</td><td>Power User</td></tr><tr><td>加入日期</td><td>2024-01-02</td></tr><tr><td>魔力值</td><td>1,234.5</td></tr></table></html>"#
    )
}
fn seeds(next: &str) -> String {
    format!(
        r#"<table class="torrents"><tr><th>Name</th><th>Size</th><th>Seeders</th></tr><tr><td><a href="details.php?id=1&amp;passkey=PRIVATE_URL">A Film</a></td><td>1.5 GiB</td><td>1,234</td></tr></table>{next}"#
    )
}
async fn nexus(server: &MockServer, id: &str, uploaded: &str, delay: Option<Duration>) {
    Mock::given(method("GET")).and(path("/tracker/index.php")).and(header("cookie", COOKIE))
        .respond_with(ResponseTemplate::new(200).set_body_string(format!(r#"<div id="info_block"><a href="userdetails.php?id={id}">Alice</a></div><a href="userdetails.php?id=99">Another user</a>"#)))
        .mount(server).await;
    let mut response = ResponseTemplate::new(200).set_body_string(profile(id, uploaded));
    if let Some(delay) = delay {
        response = response.set_delay(delay);
    }
    Mock::given(method("GET"))
        .and(path("/tracker/userdetails.php"))
        .and(query_param("id", id))
        .and(header("cookie", COOKIE))
        .respond_with(response)
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/tracker/getusertorrentlistajax.php"))
        .and(query_param("userid", id))
        .and(query_param("type", "seeding"))
        .and(header("cookie", COOKIE))
        .respond_with(ResponseTemplate::new(200).set_body_string(seeds("")))
        .mount(server)
        .await;
}
async fn wait(engine: &Engine, id: &str) -> Job {
    tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            let job = engine.db.get::<Job>("jobs", id).unwrap().unwrap();
            if job.state != "running" {
                return job;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap()
}
async fn refresh(engine: &Arc<Engine>, site: &Site) -> SiteStatistics {
    let job = engine
        .start_site_statistics(vec![site.config.id.clone()])
        .unwrap();
    assert_eq!(wait(engine, &job.id).await.state, "completed");
    engine
        .site_statistics(Some(&site.config.id))
        .unwrap()
        .remove(0)
}

#[tokio::test]
async fn nexus_traffic_unicode_daily_history_and_distribution_exclude_private_pages() {
    let server = MockServer::start().await;
    let (_root, engine, _) = setup();
    let site = site(&engine, &server);
    nexus(&server, "42", "8 GiB", None).await;
    let stats = refresh(&engine, &site).await;
    let account = &stats.latest.as_ref().unwrap().account;
    assert_eq!(account.username, "影迷 Alice");
    assert_eq!(account.uploaded, Some(8 * 1024u64.pow(3)));
    assert_eq!(account.downloaded, Some(2 * 1024u64.pow(3)));
    assert_eq!(account.ratio, Some(4.0));
    assert_eq!(account.bonus, Some(1234.5));
    assert_eq!(account.level.as_deref(), Some("Power User"));
    assert_eq!(account.seeding, Some(1));
    assert_eq!(account.seeding_bytes, Some(1610612736));
    assert_eq!(account.distribution[0].seeders, 1234);
    assert!(account.seeding_complete);
    assert_eq!(stats.history.len(), 1);
    assert!(stats.history[0].account.distribution.is_empty());
    assert!(!stats.stale);
    assert!(stats.running_job.is_none());
    refresh(&engine, &site).await;
    assert_eq!(
        engine
            .db
            .list::<SiteAccountSnapshot>("site_account_history")
            .unwrap()
            .len(),
        1
    );
    for collection in ["site_statistics", "site_account_history"] {
        let saved = serde_json::to_string(&engine.db.list::<Value>(collection).unwrap()).unwrap();
        for secret in [
            "PRIVATE_COOKIE",
            "PRIVATE_URL",
            "details.php",
            "<table",
            "passkey",
        ] {
            assert!(!saved.contains(secret), "credential material was exposed");
        }
    }
}

#[tokio::test]
async fn nexus_uuid_identity_uses_useruuid_and_recognizable_empty_lists() {
    let server = MockServer::start().await;
    let id = uuid::Uuid::new_v4().to_string();
    Mock::given(path("/tracker/index.php"))
        .respond_with(ResponseTemplate::new(200).set_body_string(format!(
            r#"<div id="info_block"><a href="userdetails.php?uuid={id}">Alice</a></div>"#
        )))
        .mount(&server)
        .await;
    Mock::given(path("/tracker/userdetails.php"))
        .and(query_param("uuid", &id))
        .respond_with(ResponseTemplate::new(200).set_body_string(profile(&id, "8 GiB")))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/tracker/getusertorrentlistajax.php"))
        .and(query_param("useruuid", &id))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_string("<table><tr><th>Size</th><th>Seeders</th></tr></table>"),
        )
        .expect(1)
        .mount(&server)
        .await;
    let provider =
        DirectSite::new(config(&server, SiteKind::NexusPhp), Some(COOKIE.into())).unwrap();
    let account = provider.account_statistics().await.unwrap();
    assert_eq!(account.user_id, id);
    assert_eq!(account.seeding, Some(0));
    assert_eq!(account.seeding_bytes, Some(0));
}

#[tokio::test]
async fn torrentleech_encoded_profile_paths_css_totals_and_infinite_ratio_are_native() {
    let server = MockServer::start().await;
    Mock::given(path("/tracker/")).respond_with(ResponseTemplate::new(200).set_body_string(r#"<div class="centerTopBar"><span onclick="window.location='/profile/Alice%20%E5%BD%B1%E8%BF%B7/view'">Alice</span></div>"#)).mount(&server).await;
    Mock::given(path("/tracker/profile/Alice%20%E5%BD%B1%E8%BF%B7/view")).and(header("cookie", COOKIE)).respond_with(ResponseTemplate::new(200).set_body_string(r#"<html><div class="profile-username">Alice 影迷</div><div class="profile-uploaded"><span>2 TiB</span></div><div class="profile-downloaded"><span>0 B</span></div><div class="profile-ratio"><span>∞</span></div><span class="total-TL-points">123.5</span><table class="profileViewTable"><tr><td>Class</td><td>Power User</td></tr><tr><td>Registration date</td><td>2020-01-01</td></tr></table></html>"#)).expect(1).mount(&server).await;
    Mock::given(path("/tracker/profile/Alice%20%E5%BD%B1%E8%BF%B7/seeding")).respond_with(ResponseTemplate::new(200).set_body_string("<table><tbody><tr><td>Movie</td><td>4 GiB</td><td></td><td></td><td></td><td></td><td>7</td></tr></tbody></table>")).expect(1).mount(&server).await;
    let account = DirectSite::new(config(&server, SiteKind::TorrentLeech), Some(COOKIE.into()))
        .unwrap()
        .account_statistics()
        .await
        .unwrap();
    assert_eq!(account.user_id, "Alice 影迷");
    assert_eq!(account.username, "Alice 影迷");
    assert!(account.ratio_infinite);
    assert!(account.ratio.is_none());
    assert_eq!(account.downloaded, Some(0));
    assert_eq!(account.distribution[0].seeders, 7);
}

async fn mteam(server: &MockServer, rate: Value, count: u32) {
    Mock::given(method("POST")).and(path("/tracker/api/member/profile")).and(header("x-api-key", "PRIVATE_API"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"code":"0","data":{"id":"42","username":"API 影迷","role":"2","memberStatus":{"createdDate":"2024-02-03"},"memberCount":{"uploaded":"0","downloaded":"0","shareRate":rate,"bonus":"0"}}}))).mount(server).await;
    Mock::given(method("POST"))
        .and(path("/tracker/api/tracker/myPeerStatus"))
        .and(header("content-type", "application/x-www-form-urlencoded"))
        .and(wiremock::matchers::body_string("uid=42"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"code":"0","data":{"seeder":count,"leecher":"2"}})),
        )
        .mount(server)
        .await;
    Mock::given(method("POST"))
        .and(path("/tracker/api/member/getUserTorrentList"))
        .and(body_partial_json(
            json!({"pageNumber":1,"pageSize":200,"type":"SEEDING","userid":"42"}),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"code":"0","data":{"data":[{"torrent":{"id":"7","size":"1024","source":"3"}}]}}),
        ))
        .mount(server)
        .await;
}
#[tokio::test]
async fn mteam_unknown_and_real_zero_ratios_remain_distinct_and_counts_may_be_incomplete() {
    let server = MockServer::start().await;
    for rate in [Value::Null, json!("0")] {
        server.reset().await;
        mteam(&server, rate.clone(), 3).await;
        let account = DirectSite::new(
            config(&server, SiteKind::Mtorrent),
            Some("PRIVATE_API".into()),
        )
        .unwrap()
        .account_statistics()
        .await
        .unwrap();
        assert_eq!(account.ratio, if rate.is_null() { None } else { Some(0.0) });
        assert!(!account.ratio_infinite);
        assert_eq!(account.level.as_deref(), Some("Power User"));
        assert_eq!(account.seeding, Some(3));
        assert_eq!(account.leeching, Some(2));
        assert!(!account.seeding_complete);
        assert!(account.seeding_bytes.is_none());
        assert_eq!(
            account.seeding_error.as_deref(),
            Some("site_statistics_incomplete")
        );
    }
}

#[tokio::test]
async fn paginated_html_keeps_user_route_and_does_not_persist_links() {
    let server = MockServer::start().await;
    nexus(&server, "42", "8 GiB", None).await;
    Mock::given(path("/tracker/getusertorrentlistajax.php"))
        .and(query_param("page", "2"))
        .and(query_param("userid", "42"))
        .and(query_param("type", "seeding"))
        .respond_with(ResponseTemplate::new(200).set_body_string(seeds("")))
        .expect(1)
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(path("/tracker/getusertorrentlistajax.php"))
        .and(query_param("userid", "42"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_string(seeds(r#"<a rel="next" href="?page=2">Next</a>"#)),
        )
        .with_priority(2)
        .mount(&server)
        .await;
    let account = DirectSite::new(config(&server, SiteKind::NexusPhp), Some(COOKIE.into()))
        .unwrap()
        .account_statistics()
        .await
        .unwrap();
    assert_eq!(account.seeding, Some(2));
    assert!(account.seeding_complete);
}

#[tokio::test]
async fn unrecognized_seeding_and_off_origin_pagination_preserve_traffic_with_warning() {
    let server = MockServer::start().await;
    let foreign = MockServer::start().await;
    for body in [
        "<table><tr><td>Unrecognized layout</td></tr></table>".into(),
        seeds(&format!(
            r#"<a rel="next" href="{}/tracker/getusertorrentlistajax.php?userid=42">Next</a>"#,
            foreign.uri()
        )),
    ] {
        server.reset().await;
        nexus(&server, "42", "8 GiB", None).await;
        Mock::given(path("/tracker/getusertorrentlistajax.php"))
            .respond_with(ResponseTemplate::new(200).set_body_string(body))
            .with_priority(1)
            .mount(&server)
            .await;
        let account = DirectSite::new(config(&server, SiteKind::NexusPhp), Some(COOKIE.into()))
            .unwrap()
            .account_statistics()
            .await
            .unwrap();
        assert!(account.uploaded.is_some());
        assert!(account.seeding_error.is_some());
        assert!(account.seeding.is_none());
        assert!(account.seeding_bytes.is_none());
        assert!(!account.seeding_complete);
    }
    assert!(foreign.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn missing_credentials_ambiguous_identity_foreign_profile_and_login_are_rejected() {
    let server = MockServer::start().await;
    let foreign = MockServer::start().await;
    let provider =
        || DirectSite::new(config(&server, SiteKind::NexusPhp), Some(COOKIE.into())).unwrap();
    assert_eq!(
        DirectSite::new(config(&server, SiteKind::NexusPhp), None)
            .unwrap()
            .account_statistics()
            .await
            .unwrap_err()
            .code,
        "credentials"
    );
    for (html, code) in [
        (r#"<div id="info_block"><a href="userdetails.php?id=1">A</a><a href="userdetails.php?id=2">B</a></div>"#.into(), "site_statistics_identity"),
        (format!(r#"<div id="info_block"><a href="{}/userdetails.php?id=42">A</a></div>"#, foreign.uri()), "site_statistics_identity"),
        ("<form><input type='password'></form>".into(), "authentication"),
    ] {
        server.reset().await; Mock::given(path("/tracker/index.php")).respond_with(ResponseTemplate::new(200).set_body_string(html)).mount(&server).await;
        assert_eq!(provider().account_statistics().await.unwrap_err().code, code);
    }
    assert!(foreign.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn failed_refresh_retains_last_success_and_marks_old_revision_stale() {
    let server = MockServer::start().await;
    let (_root, engine, _) = setup();
    let site = site(&engine, &server);
    nexus(&server, "42", "8 GiB", None).await;
    let before = refresh(&engine, &site).await;
    let edited = engine
        .save_site(site.config.clone(), Some("expired=PRIVATE_COOKIE"))
        .unwrap();
    server.reset().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;
    let job = engine
        .start_site_statistics(vec![edited.config.id.clone()])
        .unwrap();
    assert_eq!(wait(&engine, &job.id).await.state, "failed");
    let after = engine
        .site_statistics(Some(&site.config.id))
        .unwrap()
        .remove(0);
    assert_eq!(after.last_error.as_deref(), Some("authentication"));
    assert!(after.stale);
    assert!(after.running_job.is_none());
    assert_eq!(
        serde_json::to_value(after.latest).unwrap(),
        serde_json::to_value(before.latest).unwrap()
    );
}

#[tokio::test]
async fn account_and_connection_changes_partition_history_and_same_day_updates_replace() {
    let server = MockServer::start().await;
    let (_root, engine, _) = setup();
    let mut site = site(&engine, &server);
    nexus(&server, "42", "8 GiB", None).await;
    let first = refresh(&engine, &site).await;
    server.reset().await;
    nexus(&server, "43", "16 GiB", None).await;
    let second = refresh(&engine, &site).await;
    assert_ne!(
        first.latest.unwrap().account_key,
        second.latest.unwrap().account_key
    );
    assert_eq!(second.history.len(), 1);
    assert_eq!(
        engine
            .db
            .list::<SiteAccountSnapshot>("site_account_history")
            .unwrap()
            .len(),
        2
    );
    site.config.url = format!("{}/another", server.uri());
    site = engine.save_site(site.config, Some(COOKIE)).unwrap();
    let stats = engine
        .site_statistics(Some(&site.config.id))
        .unwrap()
        .remove(0);
    assert!(stats.latest.is_none());
    assert!(stats.history.is_empty());
}

#[tokio::test]
async fn cancellation_busy_gate_and_configuration_changes_prevent_late_publication() {
    let server = MockServer::start().await;
    let (_root, engine, _) = setup();
    let site = site(&engine, &server);
    nexus(&server, "42", "8 GiB", Some(Duration::from_millis(350))).await;
    let job = engine
        .start_site_statistics(vec![site.config.id.clone()])
        .unwrap();
    assert_eq!(
        engine
            .start_site_statistics(vec![site.config.id.clone()])
            .unwrap_err()
            .code,
        "busy"
    );
    engine.cancel_job(&job.id).unwrap();
    assert_eq!(wait(&engine, &job.id).await.state, "cancelled");
    let stats = engine
        .site_statistics(Some(&site.config.id))
        .unwrap()
        .remove(0);
    assert!(stats.latest.is_none());
    assert_eq!(stats.last_error.as_deref(), Some("cancelled"));
    let job = engine
        .start_site_statistics(vec![site.config.id.clone()])
        .unwrap();
    let mut config = site.config.clone();
    config.enabled = false;
    engine.save_site(config, None).unwrap();
    assert_eq!(wait(&engine, &job.id).await.state, "failed");
    assert!(engine.site_statistics(Some(&site.config.id)).unwrap()[0]
        .latest
        .is_none());
}

#[tokio::test]
async fn restart_surfaces_interruption_without_vault_access_or_network_replay() {
    let server = MockServer::start().await;
    let (root, engine, vault) = setup();
    let site = site(&engine, &server);
    nexus(&server, "42", "8 GiB", None).await;
    refresh(&engine, &site).await;
    let mut saved = engine
        .db
        .get::<Value>("site_statistics", &site.config.id)
        .unwrap()
        .unwrap();
    saved["running_job"] = json!("missing-job");
    engine
        .db
        .put("site_statistics", &site.config.id, &saved)
        .unwrap();
    drop(engine);
    vault.0.lock().unwrap().clear();
    let engine = Engine::with_vault(root.path(), vault).unwrap();
    let before = server.received_requests().await.unwrap().len();
    let stats = engine
        .site_statistics(Some(&site.config.id))
        .unwrap()
        .remove(0);
    assert!(stats.latest.is_some());
    assert!(stats.running_job.is_none());
    assert_eq!(
        stats.last_error.as_deref(),
        Some("site_statistics_interrupted")
    );
    assert!(engine.schedule_site_statistics().unwrap().is_none());
    assert_eq!(server.received_requests().await.unwrap().len(), before);
}

#[tokio::test]
async fn scheduling_is_opt_in_revisioned_due_and_respects_paused_and_removed_sites() {
    let server = MockServer::start().await;
    let (_root, engine, _) = setup();
    let site = site(&engine, &server);
    nexus(&server, "42", "8 GiB", None).await;
    let initial = engine.site_statistics_policy().unwrap();
    assert!(!initial.enabled);
    assert!(engine.schedule_site_statistics().unwrap().is_none());
    let mut policy = initial.clone();
    policy.enabled = true;
    policy.site_ids = vec![site.config.id.clone()];
    policy.interval_minutes = 30;
    let saved = engine.save_site_statistics_policy(policy).unwrap();
    assert_ne!(saved.revision, initial.revision);
    assert_eq!(
        engine
            .save_site_statistics_policy(initial)
            .unwrap_err()
            .code,
        "site_statistics_changed"
    );
    let job = engine.schedule_site_statistics().unwrap().unwrap();
    assert_eq!(wait(&engine, &job.id).await.state, "completed");
    assert!(engine.schedule_site_statistics().unwrap().is_none());
    let mut record = engine
        .db
        .get::<Value>("site_statistics", &site.config.id)
        .unwrap()
        .unwrap();
    record["last_attempt_at"] = json!("2020-01-01T00:00:00Z");
    engine
        .db
        .put("site_statistics", &site.config.id, &record)
        .unwrap();
    let mut config = site.config.clone();
    config.enabled = false;
    engine.save_site(config, None).unwrap();
    assert!(engine.schedule_site_statistics().unwrap().is_none());
    engine.delete_site(&site.config.id).unwrap();
    assert!(engine.schedule_site_statistics().unwrap().is_none());
}

#[tokio::test]
async fn automatic_policy_changes_stop_publication_and_invalid_requests_do_not_start_jobs() {
    let server = MockServer::start().await;
    let (_root, engine, _) = setup();
    let site = site(&engine, &server);
    nexus(&server, "42", "8 GiB", Some(Duration::from_millis(350))).await;
    let mut policy = engine.site_statistics_policy().unwrap();
    for ids in [
        vec![],
        vec!["not-a-site".into()],
        vec![site.config.id.clone(), site.config.id.clone()],
    ] {
        assert!(engine.start_site_statistics(ids).is_err());
    }
    policy.interval_minutes = 1;
    assert_eq!(
        engine
            .save_site_statistics_policy(policy.clone())
            .unwrap_err()
            .code,
        "site_statistics_configuration"
    );
    policy.interval_minutes = 30;
    policy.enabled = true;
    policy.site_ids = vec![site.config.id.clone()];
    policy = engine.save_site_statistics_policy(policy).unwrap();
    let job = engine.schedule_site_statistics().unwrap().unwrap();
    policy.enabled = false;
    engine.save_site_statistics_policy(policy).unwrap();
    assert_eq!(wait(&engine, &job.id).await.state, "failed");
    assert!(engine.site_statistics(Some(&site.config.id)).unwrap()[0]
        .latest
        .is_none());
    let response = engine
        .execute(CommandRequest::SiteStatistics {
            site_id: Some(site.config.id),
        })
        .await
        .unwrap();
    assert!(response.is_array());
}

#[tokio::test]
async fn batch_partial_failure_preserves_success_and_snapshot_transaction_rolls_back() {
    let server = MockServer::start().await;
    let (_root, engine, _) = setup();
    let good = site(&engine, &server);
    nexus(&server, "42", "8 GiB", None).await;
    let bad = engine
        .save_site(
            SiteConfig {
                name: "Missing account".into(),
                ..config(&server, SiteKind::Mtorrent)
            },
            None,
        )
        .unwrap();
    let job = engine
        .start_site_statistics(vec![good.config.id.clone(), bad.config.id.clone()])
        .unwrap();
    assert_eq!(wait(&engine, &job.id).await.state, "failed");
    assert!(engine.site_statistics(Some(&good.config.id)).unwrap()[0]
        .latest
        .is_some());
    assert_eq!(
        engine.site_statistics(Some(&bad.config.id)).unwrap()[0]
            .last_error
            .as_deref(),
        Some("credentials")
    );
    let before = engine
        .db
        .get::<Value>("site_statistics", &good.config.id)
        .unwrap()
        .unwrap()["latest"]
        .clone();
    engine
        .db
        .inject_failure(Some(moviepilot_core::db::WriteFailure {
            reject_put: Some(("site_account_history".into(), None)),
            ..Default::default()
        }));
    let job = engine
        .start_site_statistics(vec![good.config.id.clone()])
        .unwrap();
    assert_eq!(wait(&engine, &job.id).await.state, "failed");
    assert_eq!(
        engine
            .db
            .get::<Value>("site_statistics", &good.config.id)
            .unwrap()
            .unwrap()["latest"],
        before
    );
}

#[tokio::test]
async fn mteam_pagination_is_bounded_and_repeated_torrent_ids_do_not_count_twice() {
    let server = MockServer::start().await;
    for duplicate in [false, true] {
        server.reset().await;
        mteam(&server, json!("1"), 2200).await;
        Mock::given(path("/tracker/api/member/getUserTorrentList"))
            .respond_with(move |request: &wiremock::Request| {
                assert!(!request.headers.contains_key("cookie"));
                assert_eq!(request.headers["x-api-key"], "PRIVATE_API");
                let body: Value = serde_json::from_slice(&request.body).unwrap();
                let page = body["pageNumber"].as_u64().unwrap();
                assert!(page <= 10);
                let rows = (0..200).map(|index| json!({"torrent":{"id":if duplicate {index} else {page * 200 + index},"size":1024,"source":2}})).collect::<Vec<_>>();
                ResponseTemplate::new(200).set_body_json(json!({"code":"0","data":{"data":rows}}))
            }).with_priority(1).mount(&server).await;
        let account = DirectSite::new(
            config(&server, SiteKind::Mtorrent),
            Some("PRIVATE_API".into()),
        )
        .unwrap()
        .account_statistics()
        .await
        .unwrap();
        assert!(!account.seeding_complete);
        assert!(account.seeding_bytes.is_none());
        if duplicate {
            assert_eq!(
                account.seeding_error.as_deref(),
                Some("site_statistics_response")
            );
        } else {
            assert_eq!(account.distribution.len(), 2000);
            assert_eq!(account.seeding, Some(2200));
            assert_eq!(
                account.seeding_error.as_deref(),
                Some("site_statistics_incomplete")
            );
        }
    }
}

#[tokio::test]
async fn malformed_data_rows_and_wrong_user_pagination_do_not_invent_empty_totals() {
    let server = MockServer::start().await;
    for html in [
        "<table><tr><th>Name</th><th>Size</th><th>Seeders</th></tr><tr><td><a href='details.php?id=1'>Movie</a></td><td>unknown</td><td>4</td></tr></table>".into(),
        seeds("<a rel='next' href='?userid=99&amp;type=seeding&amp;page=2'>Next</a>"),
        seeds("<a rel='next' href='?userid=42&amp;type=leeching&amp;page=2'>Next</a>"),
    ] {
        server.reset().await; nexus(&server, "42", "8 GiB", None).await;
        Mock::given(path("/tracker/getusertorrentlistajax.php")).respond_with(ResponseTemplate::new(200).set_body_string(html)).with_priority(1).mount(&server).await;
        let account = DirectSite::new(config(&server, SiteKind::NexusPhp), Some(COOKIE.into())).unwrap().account_statistics().await.unwrap();
        assert!(account.uploaded.is_some()); assert!(account.seeding.is_none()); assert!(account.seeding_bytes.is_none()); assert!(account.seeding_error.is_some());
        assert_eq!(server.received_requests().await.unwrap().len(), 3);
    }
}

#[tokio::test]
async fn history_is_bounded_and_reads_select_only_the_current_account() {
    let server = MockServer::start().await;
    let (_root, engine, _) = setup();
    let site = site(&engine, &server);
    nexus(&server, "42", "8 GiB", None).await;
    let stats = refresh(&engine, &site).await;
    let current = stats.latest.unwrap();
    for index in 1..=400 {
        let mut snapshot = current.clone();
        let date = chrono::Utc::now() - chrono::Duration::days(index);
        snapshot.observed_at = date.to_rfc3339();
        snapshot.day = date.format("%Y-%m-%d").to_string();
        engine
            .db
            .put(
                "site_account_history",
                &format!(
                    "{}:{}:{}",
                    site.config.id, snapshot.account_key, snapshot.day
                ),
                &snapshot,
            )
            .unwrap();
    }
    let stats = refresh(&engine, &site).await;
    assert_eq!(
        engine
            .db
            .list::<SiteAccountSnapshot>("site_account_history")
            .unwrap()
            .len(),
        365
    );
    assert_eq!(stats.history.len(), 31);
    assert!(stats
        .history
        .windows(2)
        .all(|pair| pair[0].day < pair[1].day));
}

#[tokio::test]
async fn hddolby_yema_rousi_sunnypt_and_tnode_account_statistics() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/tracker/api/v1/user/data"))
        .and(header("x-api-key", "PRIVATE_API"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 0,
            "data": [{
                "id": "9",
                "username": "杜比 影迷",
                "class": "2",
                "added": "2019-03-03 15:30:36",
                "uploaded": "1024",
                "downloaded": "512",
                "seedbonus": "12.5",
                "unread_messages": "2"
            }]
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/tracker/api/v1/user/peers"))
        .and(header("x-api-key", "PRIVATE_API"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 0,
            "data": [{"size": 2048, "seeders": 3}]
        })))
        .mount(&server)
        .await;
    let hddolby = DirectSite::new(
        config(&server, SiteKind::Hddolby),
        Some("PRIVATE_API".into()),
    )
    .unwrap()
    .account_statistics()
    .await
    .unwrap();
    assert_eq!(hddolby.username, "杜比 影迷");
    assert_eq!(hddolby.level.as_deref(), Some("Power User"));
    assert_eq!(hddolby.uploaded, Some(1024));
    assert_eq!(hddolby.downloaded, Some(512));
    assert_eq!(hddolby.unread_messages, Some(2));
    assert_eq!(hddolby.seeding, Some(1));
    assert_eq!(hddolby.seeding_bytes, Some(2048));

    server.reset().await;
    Mock::given(method("POST"))
        .and(path("/tracker/openApi/user/fetchBasicInfo.json"))
        .and(header("authorization", "PRIVATE_API"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "success": true,
            "data": {
                "id": 7,
                "name": "野马 影迷",
                "level": 3,
                "registerTime": "2024-01-02 03:04:05",
                "promotionUploadSize": 4096,
                "promotionDownloadSize": 1024,
                "bonus": 9.5
            }
        })))
        .mount(&server)
        .await;
    let yema = DirectSite::new(config(&server, SiteKind::Yema), Some("PRIVATE_API".into()))
        .unwrap()
        .account_statistics()
        .await
        .unwrap();
    assert_eq!(yema.username, "野马 影迷");
    assert_eq!(yema.uploaded, Some(4096));
    assert_eq!(yema.downloaded, Some(1024));
    assert!((yema.ratio.unwrap() - 4.0).abs() < f64::EPSILON);

    server.reset().await;
    Mock::given(method("GET"))
        .and(path("/tracker/api/v1/profile"))
        .and(header("authorization", "Bearer PRIVATE_API"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "code": 0,
            "data": {
                "id": 11,
                "username": "柔丝 影迷",
                "level_text": "Lv.5",
                "registered_at": "2024-01-01T00:00:00Z",
                "uploaded": 1073741824u64,
                "downloaded": 536870912u64,
                "ratio": 2.0,
                "karma": 1000.5,
                "seeding_leeching_data": {
                    "seeding_count": 10,
                    "seeding_size": 10737418240u64,
                    "leeching_count": 2
                }
            }
        })))
        .mount(&server)
        .await;
    let rousi = DirectSite::new(config(&server, SiteKind::Rousi), Some("PRIVATE_API".into()))
        .unwrap()
        .account_statistics()
        .await
        .unwrap();
    assert_eq!(rousi.username, "柔丝 影迷");
    assert_eq!(rousi.seeding, Some(10));
    assert_eq!(rousi.leeching, Some(2));
    assert_eq!(rousi.seeding_bytes, Some(10737418240));

    server.reset().await;
    Mock::given(method("GET"))
        .and(path("/tracker/profile"))
        .and(header("x-api-key", "PRIVATE_API"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "code": "0",
            "data": {
                "id": 5,
                "username": "晴天 影迷",
                "level": "VIP",
                "registered_at": "2024-05-06 07:08:09",
                "uploaded": 2048,
                "downloaded": 1024,
                "ratio": 2.0,
                "bonus": 3.25,
                "seeding_count": 4,
                "seeding_size": 8192,
                "leeching_count": 1,
                "unread_messages": 3
            }
        })))
        .mount(&server)
        .await;
    let sunny = DirectSite::new(
        config(&server, SiteKind::Sunnypt),
        Some("PRIVATE_API".into()),
    )
    .unwrap()
    .account_statistics()
    .await
    .unwrap();
    assert_eq!(sunny.username, "晴天 影迷");
    assert_eq!(sunny.unread_messages, Some(3));
    assert_eq!(sunny.seeding, Some(4));

    server.reset().await;
    Mock::given(method("GET"))
        .and(path("/tracker/"))
        .and(header("cookie", COOKIE))
        .respond_with(ResponseTemplate::new(200).set_body_string(
            r#"<html><meta name="x-csrf-token" content="csrf-token-value"></html>"#,
        ))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/tracker/api/user/getMainInfo"))
        .and(header("cookie", COOKIE))
        .and(header("x-csrf-token", "csrf-token-value"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "data": {
                "id": 42,
                "username": "节点 影迷",
                "class": {"name": "Power User"},
                "regTime": 1700000000u64,
                "upload": 8192,
                "download": 2048,
                "bonus": 1.5,
                "unreadAdmin": 1,
                "unreadInbox": 2,
                "unreadSystem": 3
            }
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/tracker/api/user/listTorrentActivity"))
        .and(query_param("id", "42"))
        .and(query_param("type", "seeding"))
        .and(header("cookie", COOKIE))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "data": {"torrents": [{"size": 4096, "seeding": 5}]}
        })))
        .mount(&server)
        .await;
    let tnode = DirectSite::new(config(&server, SiteKind::Tnode), Some(COOKIE.into()))
        .unwrap()
        .account_statistics()
        .await
        .unwrap();
    assert_eq!(tnode.username, "节点 影迷");
    assert_eq!(tnode.unread_messages, Some(6));
    assert_eq!(tnode.seeding, Some(1));
    assert_eq!(tnode.seeding_bytes, Some(4096));
}

#[tokio::test]
async fn milkie_and_haidan_account_statistics_remain_unsupported() {
    let server = MockServer::start().await;
    for kind in [SiteKind::Milkie, SiteKind::Haidan] {
        let credential = if kind == SiteKind::Haidan {
            COOKIE
        } else {
            "PRIVATE_API"
        };
        let error = DirectSite::new(config(&server, kind), Some(credential.into()))
            .unwrap()
            .account_statistics()
            .await
            .unwrap_err();
        assert_eq!(error.code, "site_statistics_unsupported");
    }
}

#[tokio::test]
async fn rousi_and_sunnypt_collect_unread_message_bodies() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/tracker/api/v1/profile"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "code": 0,
            "data": {
                "id": 1,
                "username": "R",
                "uploaded": 1,
                "downloaded": 1,
                "karma": 0,
                "seeding_leeching_data": {}
            }
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/tracker/api/messages"))
        .and(query_param("unread_only", "true"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "code": 0,
            "data": {
                "total_pages": 1,
                "messages": [{
                    "id": 8,
                    "title": "你好",
                    "created_at": "2024-01-02T03:04:05Z",
                    "content": "站内信正文"
                }]
            }
        })))
        .mount(&server)
        .await;
    let mut rousi_config = config(&server, SiteKind::Rousi);
    rousi_config.collect_messages = true;
    let account = DirectSite::new(rousi_config, Some("PRIVATE_API".into()))
        .unwrap()
        .account_statistics()
        .await
        .unwrap();
    assert_eq!(account.messages.len(), 1);
    assert_eq!(account.messages[0].source_id, "rousi:8");
    assert_eq!(account.messages[0].title, "你好");
    assert_eq!(account.messages[0].body, "站内信正文");
    assert!(account.messages_complete);

    server.reset().await;
    Mock::given(method("GET"))
        .and(path("/tracker/profile"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "code": "0",
            "data": {
                "id": 2,
                "username": "S",
                "uploaded": 1,
                "downloaded": 1,
                "bonus": 0,
                "unread_messages": 1
            }
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/tracker/messages"))
        .and(query_param("unread_only", "true"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "code": "0",
            "data": {
                "unread_count": 1,
                "has_more": false,
                "items": [{
                    "id": 3,
                    "unread": true,
                    "title": "通知",
                    "created_at": "2024-02-03 04:05:06",
                    "content": "Sunny 正文"
                }]
            }
        })))
        .mount(&server)
        .await;
    let mut sunnypt_config = config(&server, SiteKind::Sunnypt);
    sunnypt_config.collect_messages = true;
    let account = DirectSite::new(sunnypt_config, Some("PRIVATE_API".into()))
        .unwrap()
        .account_statistics()
        .await
        .unwrap();
    assert_eq!(account.messages.len(), 1);
    assert_eq!(account.messages[0].source_id, "sunnypt:3");
    assert_eq!(account.unread_messages, Some(1));
}

#[tokio::test]
async fn mteam_authentication_envelopes_and_missing_traffic_fail_without_seeding_requests() {
    let server = MockServer::start().await;
    for value in [
        json!({"code":"401","message":"PRIVATE PROVIDER MESSAGE"}),
        json!({"code":"0","data":{"id":"42","username":"A","memberCount":{"uploaded":"0"}}}),
    ] {
        server.reset().await;
        Mock::given(path("/tracker/api/member/profile"))
            .respond_with(ResponseTemplate::new(200).set_body_json(value))
            .mount(&server)
            .await;
        let error = DirectSite::new(
            config(&server, SiteKind::Mtorrent),
            Some("PRIVATE_API".into()),
        )
        .unwrap()
        .account_statistics()
        .await
        .unwrap_err();
        assert!(matches!(
            error.code.as_str(),
            "site_api" | "authentication" | "site_statistics_response"
        ));
        assert!(!error.message.contains("PRIVATE"));
        assert_eq!(server.received_requests().await.unwrap().len(), 1);
    }
}
