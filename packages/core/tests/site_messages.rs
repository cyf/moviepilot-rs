use moviepilot_core::{
    models::*,
    providers::SiteProvider,
    sites::{statistics::*, DirectSite},
    vault::Vault,
    AppError, Engine, Result,
};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use tempfile::tempdir;
use wiremock::{
    matchers::{body_partial_json, header, method, path, query_param},
    Mock, MockServer, ResponseTemplate,
};

const COOKIE: &str = "uid=42; token=PRIVATE_MESSAGE_COOKIE";
#[derive(Default)]
struct MemoryVault(Mutex<HashMap<String, String>>);
impl Vault for MemoryVault {
    fn get(&self, key: &str) -> Result<String> {
        self.0
            .lock()
            .unwrap()
            .get(key)
            .cloned()
            .ok_or_else(|| AppError::new("credentials", "Missing fixture credential"))
    }
    fn set(&self, key: &str, value: &str) -> Result<()> {
        self.0.lock().unwrap().insert(key.into(), value.into());
        Ok(())
    }
}
fn config(server: &MockServer, collect: bool) -> SiteConfig {
    SiteConfig {
        url: format!("{}/tracker", server.uri()),
        name: "测试 Tracker".into(),
        collect_messages: collect,
        ..Default::default()
    }
}
async fn base(server: &MockServer, ratio: &str, level: &str, unread: Option<u32>) {
    let inbox = unread
        .map(|count| format!("<div><a href='messages.php'>Inbox</a> ({count})</div>"))
        .unwrap_or_default();
    Mock::given(path("/tracker/index.php"))
        .and(header("cookie", COOKIE))
        .respond_with(ResponseTemplate::new(200).set_body_string(format!(
            "<div id='info_block'><a href='userdetails.php?id=42'>影迷</a></div>{inbox}"
        )))
        .mount(server)
        .await;
    Mock::given(path("/tracker/userdetails.php")).respond_with(ResponseTemplate::new(200).set_body_string(format!("<a href='userdetails.php?id=42'>影迷</a><table><tr><td>上传量</td><td>1 GiB</td></tr><tr><td>下载量</td><td>2 GiB</td></tr><tr><td>分享率</td><td>{ratio}</td></tr><tr><td>等级</td><td>{level}</td></tr></table>"))).mount(server).await;
    Mock::given(path("/tracker/getusertorrentlistajax.php"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_string("<table><tr><th>Size</th><th>Seeders</th></tr></table>"),
        )
        .mount(server)
        .await;
}
fn list(links: &str) -> String {
    format!("<table><tr><th>Subject</th></tr>{links}</table>")
}
fn link(id: u32) -> String {
    format!("<tr><td><a href='messages.php?action=viewmessage&amp;id={id}'>Message</a></td></tr>")
}
fn content(title: &str, body: &str) -> String {
    format!("<h1>{title}</h1><table><tr><td class='colhead'>Subject</td></tr><tr><td>Date</td><td>2026-10-24 10:00</td></tr><tr><td>{body}</td></tr></table>")
}
async fn mailbox(server: &MockServer, mailbox: &str, html: String) {
    Mock::given(path("/tracker/messages.php"))
        .and(query_param("action", "viewmailbox"))
        .and(query_param("box", mailbox))
        .respond_with(ResponseTemplate::new(200).set_body_string(html))
        .mount(server)
        .await;
}
async fn body(server: &MockServer, id: &str, html: String) {
    Mock::given(path("/tracker/messages.php"))
        .and(query_param("action", "viewmessage"))
        .and(query_param("id", id))
        .respond_with(ResponseTemplate::new(200).set_body_string(html))
        .mount(server)
        .await;
}
async fn messages(server: &MockServer) {
    mailbox(server,"1",list(&format!("{}{}<tr><td><img alt='Read'><a href='messages.php?action=viewmessage&amp;id=99'>Old</a></td></tr>",link(1),link(1)))).await;
    mailbox(server, "-2", list(&format!("{}{}", link(1), link(2)))).await;
    body(
        server,
        "1",
        content(
            "欢迎 Welcome",
            "Hello 影迷 🎬<script>PRIVATE_SCRIPT</script><img src='https://never.example/private'>",
        ),
    )
    .await;
    body(server, "2", content("公告 Notice", "Keep seeding")).await;
}
async fn wait(engine: &Engine, id: &str) -> Job {
    tokio::time::timeout(Duration::from_secs(10), async {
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
async fn refresh(engine: &Arc<Engine>, site: &Site) -> Job {
    let job = engine
        .start_site_statistics(vec![site.config.id.clone()])
        .unwrap();
    wait(engine, &job.id).await
}
fn events(engine: &Engine) -> Vec<String> {
    engine
        .db
        .write(|tx| {
            Ok(tx
                .scan_events_after(0, None, 10_000)?
                .into_iter()
                .filter(|(event, _)| {
                    matches!(
                        event.kind,
                        moviepilot_core::models::WorkflowEventKind::SiteRefreshed
                    )
                })
                .map(|(event, _)| event.subject_id)
                .collect())
        })
        .unwrap()
}

#[tokio::test]
async fn nexus_collects_both_inboxes_before_opening_deduplicated_plaintext_messages() {
    let server = MockServer::start().await;
    base(&server, "0.5", "Power User", Some(2)).await;
    messages(&server).await;
    let account = DirectSite::new(config(&server, true), Some(COOKIE.into()))
        .unwrap()
        .account_statistics()
        .await
        .unwrap();
    assert_eq!(account.unread_messages, Some(2));
    assert!(account.messages_complete);
    assert_eq!(account.messages.len(), 2);
    assert_eq!(account.messages[0].body, "Hello 影迷 🎬");
    assert_eq!(account.messages[0].source_id, "nexus:1");
    assert!(account.messages_error.is_none());
    let requests = server.received_requests().await.unwrap();
    let mails = requests
        .iter()
        .filter(|r| r.url.path().ends_with("messages.php"))
        .collect::<Vec<_>>();
    assert_eq!(mails.len(), 4);
    assert!(mails[..2].iter().all(|r| r
        .url
        .query_pairs()
        .any(|(key, value)| key == "action" && value == "viewmailbox")));
    assert!(mails.iter().all(|r| r.headers["cookie"] == COOKIE));
    let serialized = serde_json::to_string(&account).unwrap();
    for private in ["PRIVATE_", "https://never", "messages.php", "<script"] {
        assert!(!serialized.contains(private));
    }
}

#[tokio::test]
async fn message_collection_defaults_off_and_zero_unread_does_not_request_a_mailbox() {
    let server = MockServer::start().await;
    for (collect, unread) in [(false, Some(2)), (true, Some(0)), (false, None)] {
        server.reset().await;
        base(&server, "4", "Power User", unread).await;
        let account = DirectSite::new(config(&server, collect), Some(COOKIE.into()))
            .unwrap()
            .account_statistics()
            .await
            .unwrap();
        assert_eq!(account.unread_messages, unread);
        assert!(account.messages.is_empty());
        assert_eq!(account.messages_complete, collect);
        assert!(account.messages_error.is_none());
        assert_eq!(server.received_requests().await.unwrap().len(), 3);
    }
    let legacy: SiteConfig =
        serde_json::from_value(json!({"url":"https://tracker.example","name":"Legacy"})).unwrap();
    assert!(!legacy.collect_messages);
    assert!(legacy.warn_low_ratio);
    let legacy:SiteAccount=serde_json::from_value(json!({"user_id":"42","username":"Legacy","level":null,"joined_at":null,"uploaded":null,"downloaded":null,"ratio":null,"ratio_infinite":false,"bonus":null,"seeding":null,"leeching":null,"seeding_bytes":null,"distribution":[],"seeding_complete":false,"seeding_error":null})).unwrap();
    assert!(legacy.messages.is_empty());
    assert_eq!(legacy.unread_messages, None);
}

#[tokio::test]
async fn mteam_pages_unread_messages_without_changing_remote_read_state() {
    let server = MockServer::start().await;
    Mock::given(path("/tracker/api/member/profile")).respond_with(ResponseTemplate::new(200).set_body_json(json!({"code":"0","data":{"id":"42","username":"M-Team user","roleName":"VIP","memberCount":{"uploaded":"1024","downloaded":"2048","shareRate":"0.5","bonus":"0"}}}))).mount(&server).await;
    Mock::given(path("/tracker/api/tracker/myPeerStatus"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"code":"0","data":{"seeder":0,"leecher":0}})),
        )
        .mount(&server)
        .await;
    Mock::given(path("/tracker/api/member/getUserTorrentList"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"code":"0","data":{"data":[]}})),
        )
        .mount(&server)
        .await;
    let mut rows = vec![json!({"unread":false}); 99];
    rows.push(json!({"id":"7","unread":true,"title":"API message","createdDate":"2026-10-24","context":"<p>Hello 影迷</p><script>PRIVATE_SCRIPT</script>"}));
    Mock::given(method("POST"))
        .and(path("/tracker/api/msg/search"))
        .and(header("x-api-key", COOKIE))
        .and(body_partial_json(
            json!({"pageNumber":1,"pageSize":100,"box":"-2","keyword":"","type":"pageNumber"}),
        ))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"code":"0","data":{"data":rows,"total":101}})),
        )
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/tracker/api/msg/search")).and(body_partial_json(json!({"pageNumber":2}))).respond_with(ResponseTemplate::new(200).set_body_json(json!({"code":"0","data":{"data":[{"id":8,"unread":true,"title":"Second page","createdDate":"2026-10-24","context":"Still unread"}],"total":101}}))).expect(1).mount(&server).await;
    let account = DirectSite::new(
        SiteConfig {
            kind: SiteKind::Mtorrent,
            ..config(&server, true)
        },
        Some(COOKIE.into()),
    )
    .unwrap()
    .account_statistics()
    .await
    .unwrap();
    assert!(account.messages_complete, "{account:?}");
    assert_eq!(account.unread_messages, Some(2));
    assert_eq!(account.messages.len(), 2);
    assert_eq!(account.messages[0].body, "Hello 影迷");
    assert_eq!(account.messages[0].source_id, "mteam:7");
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 5);
    assert!(requests.iter().all(|r| !r.url.path().contains("markRead")));
}

#[tokio::test]
async fn notices_deduplicate_across_refresh_restart_and_channel_delivery_uses_the_saved_language() {
    let server = MockServer::start().await;
    base(&server, "0.5", "Power User", Some(2)).await;
    messages(&server).await;
    let root = tempdir().unwrap();
    let vault = Arc::new(MemoryVault::default());
    let engine = Engine::with_vault(root.path(), vault.clone()).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.language = "zh-Hans".into();
    engine.save_settings(settings).unwrap();
    let sink = MockServer::start().await;
    Mock::given(path("/notify"))
        .respond_with(ResponseTemplate::new(200))
        .expect(3)
        .mount(&sink)
        .await;
    engine
        .save_notification_channel(
            NotificationChannelConfig {
                id: String::new(),
                name: "Local contract".into(),
                kind: NotificationChannelKind::Webhook,
                endpoint: String::new(),
                target: String::new(),
                enabled: true,
                levels: vec!["info".into(), "warning".into()],
                timeout_seconds: 3,
                feishu_recipient_type: Default::default(),
            },
            Some(NotificationCredential {
                webhook_url: format!("{}/notify", sink.uri()),
                ..Default::default()
            }),
        )
        .unwrap();
    let site = engine
        .save_site(config(&server, true), Some(COOKIE))
        .unwrap();
    assert_eq!(refresh(&engine, &site).await.state, "completed");
    assert_eq!(refresh(&engine, &site).await.state, "completed");
    let notices = engine.db.list::<Notification>("notifications").unwrap();
    assert_eq!(notices.len(), 3);
    assert!(notices.iter().all(|n| uuid::Uuid::parse_str(&n.id).is_ok()));
    assert_eq!(
        events(&engine),
        vec![
            site.config.id.clone(),
            "*".into(),
            site.config.id.clone(),
            "*".into()
        ]
    );
    assert_eq!(engine.process_notification_queue().await.unwrap(), 3);
    let requests = sink.received_requests().await.unwrap();
    assert_eq!(requests.len(), 3);
    assert!(requests.iter().all(|r| {
        let v: Value = serde_json::from_slice(&r.body).unwrap();
        v["language"] == "zh-Hans" && v["message"].as_str().unwrap().contains("站点")
    }));
    let history = engine.site_statistics(Some(&site.config.id)).unwrap();
    assert!(history[0].history[0].account.messages.is_empty());
    assert_eq!(
        history[0].latest.as_ref().unwrap().account.messages.len(),
        2
    );
    let bodies: Vec<String> = engine
        .db
        .write(|tx| {
            Ok(tx
                .scan_events_after(0, None, 10_000)?
                .into_iter()
                .filter_map(|(_, payload)| payload.map(|value| value.to_string()))
                .collect())
        })
        .unwrap();
    assert_eq!(bodies.len(), 4);
    assert!(bodies.iter().all(|body| !body.contains("COOKIE")
        && !body.contains("Hello")
        && !body.contains("ratio")
        && !body.contains("user_id")
        && !body.contains("/tracker")));
    drop(engine);
    let engine = Engine::with_vault(root.path(), vault).unwrap();
    assert_eq!(refresh(&engine, &site).await.state, "completed");
    assert_eq!(
        engine
            .db
            .list::<Notification>("notifications")
            .unwrap()
            .len(),
        3
    );
    assert_eq!(engine.process_notification_queue().await.unwrap(), 0);
}

#[tokio::test]
async fn low_ratio_warnings_cover_zero_and_vip_exemptions_and_can_be_disabled() {
    let server = MockServer::start().await;
    for (ratio, level, enabled, warn) in [
        ("0", "User", true, true),
        ("0.9", "Civilian", true, true),
        ("1", "User", true, false),
        ("2", "User", true, false),
        ("0.5", "VIP", true, false),
        ("0.5", "贵宾", true, false),
        ("0.5", "貴賓", true, false),
        ("0.5", "SVIP", true, false),
        ("0.5", "User", false, false),
    ] {
        server.reset().await;
        base(&server, ratio, level, Some(0)).await;
        let root = tempdir().unwrap();
        let engine = Engine::with_vault(root.path(), Arc::new(MemoryVault::default())).unwrap();
        let site = engine
            .save_site(
                SiteConfig {
                    warn_low_ratio: enabled,
                    ..config(&server, false)
                },
                Some(COOKIE),
            )
            .unwrap();
        assert_eq!(refresh(&engine, &site).await.state, "completed");
        assert_eq!(
            engine
                .db
                .list::<Notification>("notifications")
                .unwrap()
                .len(),
            usize::from(warn),
            "{ratio} {level}"
        );
    }
}

#[tokio::test]
async fn count_only_notices_keep_unknown_distinct_from_zero_and_do_not_repeat_during_the_day() {
    let server = MockServer::start().await;
    for unread in [None, Some(0), Some(3)] {
        server.reset().await;
        base(&server, "4", "User", unread).await;
        let root = tempdir().unwrap();
        let engine = Engine::with_vault(root.path(), Arc::new(MemoryVault::default())).unwrap();
        let site = engine
            .save_site(config(&server, false), Some(COOKIE))
            .unwrap();
        for _ in 0..2 {
            assert_eq!(refresh(&engine, &site).await.state, "completed");
        }
        let notices = engine.db.list::<Notification>("notifications").unwrap();
        assert_eq!(notices.len(), usize::from(unread == Some(3)));
        if let Some(notice) = notices.first() {
            assert!(matches!(
                notice.localized_message,
                Some(LocalizedMessage::SiteUnread { count: 3, .. })
            ));
        }
    }
}

#[tokio::test]
async fn foreign_ambiguous_and_cross_mailbox_links_never_receive_credentials() {
    let server = MockServer::start().await;
    for link in [
        "https://never.example/messages.php?action=viewmessage&id=1",
        "/messages.php?action=viewmessage&id=1",
        "messages.php?action=viewmessage&id=1&id=2",
        "messages.php?action=viewmessage&id=1&box=-2",
        "messages.php?action=viewmessage&id=1#part",
        "messages.php?action=viewmessage&id=1&userid=99",
    ] {
        server.reset().await;
        base(&server, "4", "User", Some(1)).await;
        mailbox(
            &server,
            "1",
            list(&format!(
                "<tr><td><a href='{}'>Message</a></td></tr>",
                link.replace('&', "&amp;")
            )),
        )
        .await;
        let account = DirectSite::new(config(&server, true), Some(COOKIE.into()))
            .unwrap()
            .account_statistics()
            .await
            .unwrap();
        assert_eq!(account.uploaded, Some(1024u64.pow(3)));
        assert_eq!(
            account.messages_error.as_deref(),
            Some("site_statistics_identity"),
            "{link}"
        );
        assert!(account.messages.is_empty());
        assert_eq!(server.received_requests().await.unwrap().len(), 4);
    }
}

#[tokio::test]
async fn pagination_stays_in_the_unread_mailbox_and_is_bounded_before_message_views() {
    let server = MockServer::start().await;
    for (next, code) in [
        ("?page=2&box=-2", "site_statistics_identity"),
        ("?page=2&action=delete", "site_statistics_identity"),
        ("?page=2&unread=no", "site_statistics_identity"),
        ("?page=2&page=3", "site_statistics_identity"),
        ("?page=2", "site_messages_response"),
    ] {
        server.reset().await;
        base(&server, "4", "User", Some(1)).await;
        mailbox(
            &server,
            "1",
            format!(
                "{}<a rel='next nofollow' href='{}'>下一页 &gt;&gt;</a>",
                list(&link(1)),
                next.replace('&', "&amp;")
            ),
        )
        .await;
        let account = DirectSite::new(config(&server, true), Some(COOKIE.into()))
            .unwrap()
            .account_statistics()
            .await
            .unwrap();
        assert_eq!(account.messages_error.as_deref(), Some(code));
        assert!(account.messages.is_empty());
        assert!(server.received_requests().await.unwrap().len() <= 5);
    }
}

#[tokio::test]
async fn malformed_later_message_keeps_earlier_bodies_and_traffic_with_a_warning() {
    let server = MockServer::start().await;
    base(&server, "4", "User", Some(2)).await;
    mailbox(&server, "1", list(&format!("{}{}", link(1), link(2)))).await;
    mailbox(&server, "-2", list("")).await;
    body(&server, "1", content("Good message", "Still available")).await;
    body(&server, "2", "<h1>Missing body</h1>".into()).await;
    let account = DirectSite::new(config(&server, true), Some(COOKIE.into()))
        .unwrap()
        .account_statistics()
        .await
        .unwrap();
    assert_eq!(account.messages.len(), 1);
    assert_eq!(account.messages[0].title, "Good message");
    assert_eq!(
        account.messages_error.as_deref(),
        Some("site_messages_response")
    );
    assert!(!account.messages_complete);
    assert_eq!(account.uploaded, Some(1024u64.pow(3)));
}

#[tokio::test]
async fn failed_publication_rolls_back_snapshot_notices_deliveries_and_events() {
    let server = MockServer::start().await;
    base(&server, "0.5", "User", Some(2)).await;
    messages(&server).await;
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(MemoryVault::default())).unwrap();
    let site = engine
        .save_site(config(&server, true), Some(COOKIE))
        .unwrap();
    engine
        .db
        .inject_failure(Some(moviepilot_core::db::WriteFailure {
            reject_put: Some(("notifications".into(), None)),
            ..Default::default()
        }));
    assert_ne!(refresh(&engine, &site).await.state, "completed");
    assert!(events(&engine).is_empty());
    assert!(engine
        .db
        .list::<Notification>("notifications")
        .unwrap()
        .is_empty());
    assert!(engine
        .db
        .list::<NotificationDelivery>("notification_deliveries")
        .unwrap()
        .is_empty());
    let state = engine.site_statistics(Some(&site.config.id)).unwrap();
    assert!(state[0].latest.is_none());
    assert!(state[0].history.is_empty());
    engine.db.inject_failure(None);
    assert_eq!(refresh(&engine, &site).await.state, "completed");
    assert_eq!(events(&engine).len(), 2);
    assert_eq!(
        engine
            .db
            .list::<Notification>("notifications")
            .unwrap()
            .len(),
        3
    );
}

#[tokio::test]
async fn cancelled_and_stale_refreshes_cannot_publish_notices_or_events() {
    let server = MockServer::start().await;
    for cancel in [false, true] {
        server.reset().await;
        base(&server, "0.5", "User", Some(1)).await;
        Mock::given(path("/tracker/messages.php"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_delay(Duration::from_millis(300))
                    .set_body_string(list("")),
            )
            .mount(&server)
            .await;
        let root = tempdir().unwrap();
        let engine = Engine::with_vault(root.path(), Arc::new(MemoryVault::default())).unwrap();
        let site = engine
            .save_site(config(&server, true), Some(COOKIE))
            .unwrap();
        let job = engine
            .start_site_statistics(vec![site.config.id.clone()])
            .unwrap();
        tokio::time::timeout(Duration::from_secs(3), async {
            while server.received_requests().await.unwrap().len() < 4 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        if cancel {
            engine.cancel_job(&job.id).unwrap();
        } else {
            engine
                .save_site(
                    SiteConfig {
                        collect_messages: false,
                        ..site.config.clone()
                    },
                    None,
                )
                .unwrap();
        }
        assert_ne!(wait(&engine, &job.id).await.state, "completed");
        assert!(events(&engine).is_empty());
        assert!(engine
            .db
            .list::<Notification>("notifications")
            .unwrap()
            .iter()
            .all(|notice| !matches!(
                notice.localized_message.as_ref(),
                Some(
                    LocalizedMessage::SiteLowRatio { .. }
                        | LocalizedMessage::SiteUnread { .. }
                        | LocalizedMessage::SiteMessage { .. }
                )
            )));
        assert!(engine.site_statistics(Some(&site.config.id)).unwrap()[0]
            .latest
            .is_none());
    }
}

#[tokio::test]
async fn partial_batches_publish_only_successful_site_events_and_one_batch_event() {
    let server = MockServer::start().await;
    base(&server, "4", "User", Some(0)).await;
    Mock::given(path("/failed/index.php"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(MemoryVault::default())).unwrap();
    let good = engine
        .save_site(config(&server, false), Some(COOKIE))
        .unwrap();
    let bad = engine
        .save_site(
            SiteConfig {
                url: format!("{}/failed", server.uri()),
                ..config(&server, false)
            },
            Some(COOKIE),
        )
        .unwrap();
    let job = engine
        .start_site_statistics(vec![good.config.id.clone(), bad.config.id.clone()])
        .unwrap();
    assert_eq!(wait(&engine, &job.id).await.state, "failed");
    assert_eq!(events(&engine), vec![good.config.id, "*".into()]);
}

#[tokio::test]
async fn account_refresh_events_drive_the_existing_workflow_trigger_context() {
    let server = MockServer::start().await;
    base(&server, "4", "User", Some(0)).await;
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(MemoryVault::default())).unwrap();
    let site = engine
        .save_site(config(&server, false), Some(COOKIE))
        .unwrap();
    engine
        .save_workflow(Workflow {
            id: "site-flow".into(),
            name: "Site flow".into(),
            enabled: true,
            trigger: WorkflowTrigger::Event {
                event: WorkflowEventKind::SiteRefreshed,
            },
            nodes: vec![WorkflowNode {
                id: "notice".into(),
                name: String::new(),
                action: WorkflowAction::Notify {
                    message: "Account refreshed".into(),
                },
                join: WorkflowJoin::All,
                fail_policy: None,
                timing: None,
                max_attempts: 1,
                retry_delay_seconds: 0,
                concurrency_key: None,
                when: "event.subject_id != '*'".into(),
                inputs: [("message".into(), "event.title".into())]
                    .into_iter()
                    .collect(),
            }],
            ..Default::default()
        })
        .unwrap();
    assert_eq!(refresh(&engine, &site).await.state, "completed");
    let runs = engine.schedule_workflows(chrono::Utc::now()).await.unwrap();
    assert_eq!(runs.len(), 1);
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let runs = engine.workflow_runs().unwrap();
            if runs[0].state == WorkflowRunState::Completed {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert!(engine
        .db
        .list::<Notification>("notifications")
        .unwrap()
        .iter()
        .any(|notice| notice.message == site.config.name));
}

async fn mteam_fixture(server: &MockServer, rows: Value) {
    Mock::given(path("/tracker/api/member/profile")).respond_with(ResponseTemplate::new(200).set_body_json(json!({"code":"0","data":{"id":"42","username":"M-Team user","roleName":"VIP","memberCount":{"uploaded":"1024","downloaded":"2048","shareRate":"0.5","bonus":"0"}}}))).mount(server).await;
    Mock::given(path("/tracker/api/tracker/myPeerStatus"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"code":"0","data":{"seeder":0,"leecher":0}})),
        )
        .mount(server)
        .await;
    Mock::given(path("/tracker/api/member/getUserTorrentList"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"code":"0","data":{"data":[]}})),
        )
        .mount(server)
        .await;
    Mock::given(path("/tracker/api/msg/search"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"code":"0","data":{"data":rows}})),
        )
        .mount(server)
        .await;
}
fn mteam_message(id: u32) -> Value {
    json!({"id":id,"unread":true,"title":"Welcome 影迷","createdDate":"2026-10-24","context":"Locally saved message"})
}
fn mteam_config(server: &MockServer) -> SiteConfig {
    SiteConfig {
        kind: SiteKind::Mtorrent,
        ..config(server, true)
    }
}
async fn receipt_requests(server: &MockServer) -> usize {
    server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.url.path().ends_with("/markRead"))
        .count()
}

#[tokio::test]
async fn mteam_marks_read_only_after_committing_messages_and_deduplicates_receipts_after_restart() {
    let server = MockServer::start().await;
    mteam_fixture(&server, json!([mteam_message(7)])).await;
    let root = tempdir().unwrap();
    let vault = Arc::new(MemoryVault::default());
    let engine = Engine::with_vault(root.path(), vault.clone()).unwrap();
    let database = root.path().join("moviepilot.db");
    let inspected = database.clone();
    Mock::given(method("POST"))
        .and(path("/tracker/api/msg/markRead"))
        .and(header("x-api-key", COOKIE))
        .respond_with(move |request: &wiremock::Request| {
            assert_eq!(std::str::from_utf8(&request.body).unwrap(), "msgId=7");
            let db = moviepilot_core::db::Database::open(&inspected).unwrap();
            let saved = db
                .list::<Value>("notifications")
                .unwrap()
                .iter()
                .any(|body| body.to_string().contains("Locally saved message"));
            assert!(saved, "Read receipt preceded durable notification");
            ResponseTemplate::new(200).set_body_json(json!({"code":"0","data":true}))
        })
        .expect(1)
        .mount(&server)
        .await;
    let site = engine
        .save_site(mteam_config(&server), Some(COOKIE))
        .unwrap();
    engine
        .db
        .inject_failure(Some(moviepilot_core::db::WriteFailure {
            reject_put: Some(("notifications".into(), None)),
            ..Default::default()
        }));
    assert_ne!(refresh(&engine, &site).await.state, "completed");
    assert_eq!(receipt_requests(&server).await, 0);
    assert!(engine
        .db
        .list::<Value>("site_message_receipts")
        .unwrap()
        .is_empty());
    engine.db.inject_failure(None);
    assert_eq!(refresh(&engine, &site).await.state, "completed");
    assert_eq!(receipt_requests(&server).await, 1);
    assert_eq!(refresh(&engine, &site).await.state, "completed");
    assert_eq!(receipt_requests(&server).await, 1);
    assert_eq!(
        engine
            .db
            .list::<Notification>("notifications")
            .unwrap()
            .len(),
        1
    );
    drop(engine);
    let engine = Engine::with_vault(root.path(), vault).unwrap();
    engine.process_site_message_receipts().await.unwrap();
    assert_eq!(receipt_requests(&server).await, 1);
}

#[tokio::test]
async fn mteam_failed_receipts_keep_messages_and_retry_from_durable_intents_after_restart() {
    let server = MockServer::start().await;
    mteam_fixture(&server, json!([mteam_message(7)])).await;
    Mock::given(path("/tracker/api/msg/markRead"))
        .respond_with(ResponseTemplate::new(503))
        .with_priority(1)
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(path("/tracker/api/msg/markRead"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"code":"0","data":true})))
        .mount(&server)
        .await;
    let root = tempdir().unwrap();
    let vault = Arc::new(MemoryVault::default());
    let engine = Engine::with_vault(root.path(), vault.clone()).unwrap();
    let site = engine
        .save_site(mteam_config(&server), Some(COOKIE))
        .unwrap();
    assert_eq!(refresh(&engine, &site).await.state, "completed");
    let state = engine.site_statistics(Some(&site.config.id)).unwrap();
    let account = &state[0].latest.as_ref().unwrap().account;
    assert_eq!(account.messages.len(), 1);
    assert_eq!(
        account.messages_ack_error.as_deref(),
        Some("site_messages_acknowledgement")
    );
    for mut receipt in engine.db.list::<Value>("site_message_receipts").unwrap() {
        let id = receipt["id"].as_str().unwrap().to_string();
        receipt["next_attempt"] = json!("2000-01-01T00:00:00Z");
        engine
            .db
            .put("site_message_receipts", &id, &receipt)
            .unwrap();
    }
    drop(engine);
    let engine = Engine::with_vault(root.path(), vault).unwrap();
    engine.process_site_message_receipts().await.unwrap();
    assert_eq!(receipt_requests(&server).await, 2);
    assert!(engine.site_statistics(Some(&site.config.id)).unwrap()[0]
        .latest
        .as_ref()
        .unwrap()
        .account
        .messages_ack_error
        .is_none());
    assert_eq!(
        engine
            .db
            .list::<Notification>("notifications")
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        engine.db.list::<Value>("site_message_receipts").unwrap()[0]["attempts"],
        2
    );
}

#[tokio::test]
async fn receipt_retries_are_bounded_and_changed_settings_stop_pending_requests() {
    let server = MockServer::start().await;
    mteam_fixture(&server, json!([mteam_message(7)])).await;
    Mock::given(path("/tracker/api/msg/markRead"))
        .respond_with(ResponseTemplate::new(503))
        .mount(&server)
        .await;
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(MemoryVault::default())).unwrap();
    let site = engine
        .save_site(mteam_config(&server), Some(COOKIE))
        .unwrap();
    assert_eq!(refresh(&engine, &site).await.state, "completed");
    for _ in 0..5 {
        for mut receipt in engine.db.list::<Value>("site_message_receipts").unwrap() {
            let id = receipt["id"].as_str().unwrap().to_string();
            receipt["next_attempt"] = json!("2000-01-01T00:00:00Z");
            engine
                .db
                .put("site_message_receipts", &id, &receipt)
                .unwrap();
        }
        engine.process_site_message_receipts().await.unwrap();
    }
    assert_eq!(receipt_requests(&server).await, 3);
    assert_eq!(refresh(&engine, &site).await.state, "completed");
    assert_eq!(receipt_requests(&server).await, 4);
    engine
        .save_site(
            SiteConfig {
                collect_messages: false,
                ..site.config.clone()
            },
            None,
        )
        .unwrap();
    for mut receipt in engine.db.list::<Value>("site_message_receipts").unwrap() {
        let id = receipt["id"].as_str().unwrap().to_string();
        receipt["next_attempt"] = json!("2000-01-01T00:00:00Z");
        engine
            .db
            .put("site_message_receipts", &id, &receipt)
            .unwrap();
    }
    engine.process_site_message_receipts().await.unwrap();
    assert_eq!(receipt_requests(&server).await, 4);
}

#[tokio::test]
async fn nexus_message_limits_and_incomplete_counts_preserve_account_data() {
    let server = MockServer::start().await;
    for case in ["count", "body", "total", "missing"] {
        server.reset().await;
        base(
            &server,
            "4",
            "User",
            Some(if case == "missing" { 2 } else { 1 }),
        )
        .await;
        let count = if case == "count" {
            101
        } else if case == "total" {
            17
        } else {
            1
        };
        mailbox(
            &server,
            "1",
            list(&(1..=count).map(link).collect::<String>()),
        )
        .await;
        mailbox(&server, "-2", list("")).await;
        let size = if case == "body" {
            65537
        } else if case == "total" {
            65536
        } else {
            10
        };
        for id in 1..=count {
            body(
                &server,
                &id.to_string(),
                content("Bounded", &"x".repeat(size)),
            )
            .await;
        }
        let account = DirectSite::new(config(&server, true), Some(COOKIE.into()))
            .unwrap()
            .account_statistics()
            .await
            .unwrap();
        assert!(!account.messages_complete);
        assert_eq!(account.uploaded, Some(1024u64.pow(3)));
        assert_eq!(
            account.messages_error.as_deref(),
            Some(if case == "missing" {
                "site_messages_incomplete"
            } else if case == "body" {
                "site_messages_response"
            } else {
                "site_limit"
            })
        );
        if case == "count" {
            assert!(server.received_requests().await.unwrap().iter().all(|r| !r
                .url
                .query_pairs()
                .any(|(key, value)| key == "action" && value == "viewmessage")));
        }
        if case == "total" {
            assert_eq!(account.messages.len(), 16);
        }
    }
}

#[tokio::test]
async fn layui_messages_and_known_unread_labels_are_supported_without_treating_totals_as_unread() {
    let server = MockServer::start().await;
    for (label, expected) in [
        ("Inbox (10/20)", None),
        ("Inbox (10 total)", None),
        ("Unread: 0", Some(0)),
        ("信息箱 3", Some(3)),
        ("你有&nbsp;2 条新消息", Some(2)),
    ] {
        server.reset().await;
        base(&server, "4", "User", None).await;
        Mock::given(path("/tracker/index.php")).respond_with(ResponseTemplate::new(200).set_body_string(format!("<div id='info_block'><a href='userdetails.php?id=42'>影迷</a></div><div><a href='messages.php'>{label}</a></div>"))).with_priority(1).mount(&server).await;
        let account = DirectSite::new(config(&server, false), Some(COOKIE.into()))
            .unwrap()
            .account_statistics()
            .await
            .unwrap();
        assert_eq!(account.unread_messages, expected);
    }
    server.reset().await;
    base(&server, "4", "User", Some(1)).await;
    mailbox(&server, "1", list(&link(1))).await;
    mailbox(&server, "-2", list("")).await;
    body(&server,"1","<div class='layui-card-header'><span>欢迎 🎬</span><span><span>Date</span><span>2026-10-24</span></span></div><div class='layui-card-body'>Message <b>body</b><script>PRIVATE_SCRIPT</script></div>".into()).await;
    let account = DirectSite::new(config(&server, true), Some(COOKIE.into()))
        .unwrap()
        .account_statistics()
        .await
        .unwrap();
    assert!(account.messages_complete);
    assert_eq!(account.messages[0].title, "欢迎 🎬");
    assert_eq!(account.messages[0].date, "2026-10-24");
    assert_eq!(account.messages[0].body, "Message body");
}
