use moviepilot_core::{
    automation,
    commands::CommandRequest,
    models::*,
    subscriptions::activity::{SubscriptionActivityPage, SubscriptionChangeKind},
    vault::Vault,
    AppError, Engine, Result,
};
use serde_json::json;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use tempfile::{tempdir, TempDir};
use wiremock::{
    matchers::{path, query_param},
    Mock, MockServer, ResponseTemplate,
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
            .ok_or_else(|| AppError::new("credentials", "Missing fixture credential"))
    }
    fn set(&self, key: &str, value: &str) -> Result<()> {
        self.0.lock().unwrap().insert(key.into(), value.into());
        Ok(())
    }
}
fn subscription(media_id: u32) -> Subscription {
    serde_json::from_value(json!({"id":"", "media":{"id":media_id,"kind":"movie","title":"Same title 影视","original_title":"Same title","year":"2026","overview":"","poster":null,"backdrop":null,"rating":8},"query":"Same title","min_seeders":0,"required":"","excluded":"","enabled":true,"last_run":null})).unwrap()
}
struct Fixture {
    root: TempDir,
    server: MockServer,
    engine: Arc<Engine>,
    vault: Arc<MemoryVault>,
}
impl Fixture {
    async fn new(delay: Duration, status: u16) -> Self {
        let root = tempdir().unwrap();
        let server = MockServer::start().await;
        let vault = Arc::new(MemoryVault::default());
        let engine = Engine::with_vault(root.path(), vault.clone()).unwrap();
        let mut settings = engine.settings().unwrap();
        settings.prowlarr_url = server.uri();
        engine.save_settings(settings).unwrap();
        engine
            .set_secret("prowlarr_key", "isolated-fixture-key")
            .unwrap();
        Mock::given(path("/api/v1/search"))
            .respond_with(
                ResponseTemplate::new(status)
                    .set_body_json(json!([]))
                    .set_delay(delay),
            )
            .mount(&server)
            .await;
        Self {
            root,
            server,
            engine,
            vault,
        }
    }
    fn save(&self, sub: Subscription) -> Subscription {
        let media_id = sub.media.id;
        self.engine.save_subscription(sub).unwrap();
        self.engine
            .subscriptions()
            .unwrap()
            .into_iter()
            .find(|s| s.media.id == media_id)
            .unwrap()
    }
    async fn requests(&self) -> usize {
        self.server
            .received_requests()
            .await
            .unwrap()
            .iter()
            .filter(|r| r.url.path() == "/api/v1/search")
            .count()
    }
    async fn requested(&self) {
        tokio::time::timeout(Duration::from_secs(5), async {
            while self.requests().await == 0 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
    }
}
async fn stopped(engine: &Engine, id: &str) -> Job {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let job: Job = engine.db.get("jobs", id).unwrap().unwrap();
            if !matches!(job.state.as_str(), "queued" | "running") {
                return job;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap()
}

#[test]
fn interval_defaults_legacy_values_and_exact_due_boundaries() {
    let sub = subscription(42);
    assert_eq!(sub.interval_minutes, None);
    let legacy: Subscription = serde_json::from_value({
        let mut v = serde_json::to_value(&sub).unwrap();
        v["interval_minutes"] = json!(65);
        v
    })
    .unwrap();
    assert_eq!(legacy.interval_minutes, Some(65));
    assert_eq!(WorkflowSubscriptionPolicy::default().interval_minutes, None);
    let mut settings = serde_json::to_value(Settings::initial()).unwrap();
    settings
        .as_object_mut()
        .unwrap()
        .remove("subscription_search_interval_hours");
    assert_eq!(
        serde_json::from_value::<Settings>(settings)
            .unwrap()
            .subscription_search_interval_hours,
        24
    );
    let now = chrono::Utc::now();
    let mut sub = sub;
    sub.last_run = Some((now - chrono::Duration::hours(23)).to_rfc3339());
    assert!(!automation::due(&sub, 24, now));
    assert!(automation::due(&sub, 12, now));
    sub.last_run =
        Some((now - chrono::Duration::hours(24) + chrono::Duration::milliseconds(1)).to_rfc3339());
    assert!(!automation::due(&sub, 24, now));
    sub.last_run = Some((now - chrono::Duration::hours(24)).to_rfc3339());
    assert!(automation::due(&sub, 24, now));
    sub.interval_minutes = Some(65);
    sub.last_run = Some((now - chrono::Duration::minutes(64)).to_rfc3339());
    assert!(!automation::due(&sub, 1, now));
    sub.last_run = Some((now - chrono::Duration::minutes(65)).to_rfc3339());
    assert!(automation::due(&sub, 8760, now));
    sub.last_run = Some((now + chrono::Duration::hours(1)).to_rfc3339());
    assert!(!automation::due(&sub, 1, now));
    sub.last_run = Some("invalid legacy time".into());
    assert!(automation::due(&sub, 24, now));
    sub.enabled = false;
    assert!(!automation::due(&sub, 24, now));
    for minutes in [None, Some(5), Some(59), Some(65), Some(525600)] {
        sub.interval_minutes = minutes;
        automation::validate_subscription(&sub).unwrap();
    }
    for minutes in [Some(0), Some(4), Some(525601)] {
        sub.interval_minutes = minutes;
        assert_eq!(
            automation::validate_subscription(&sub).unwrap_err().code,
            "subscription_policy"
        );
    }
}

#[tokio::test]
async fn inherited_interval_changes_apply_but_explicit_schedules_keep_their_values() {
    let fixture = Fixture::new(Duration::ZERO, 200).await;
    let saved = fixture.save(subscription(42));
    let started = chrono::Utc::now() - chrono::Duration::hours(2);
    fixture
        .engine
        .db
        .update::<Subscription>("subscriptions", &saved.id, |s| {
            s.last_run = Some(started.to_rfc3339())
        })
        .unwrap();
    fixture.engine.run_subscriptions(false).await.unwrap();
    assert_eq!(fixture.requests().await, 0);
    let mut settings = fixture.engine.settings().unwrap();
    settings.subscription_search_interval_hours = 1;
    fixture.engine.save_settings(settings.clone()).unwrap();
    fixture.engine.run_subscriptions(false).await.unwrap();
    assert_eq!(fixture.requests().await, 1);
    let job = fixture.engine.db.list::<Job>("jobs").unwrap().remove(0);
    assert_eq!(
        job.subscription_search.unwrap().trigger,
        SubscriptionSearchTrigger::Scheduled
    );
    let mut sub = fixture.engine.subscriptions().unwrap().remove(0);
    sub.interval_minutes = Some(525600);
    fixture.save(sub);
    fixture.engine.run_subscriptions(false).await.unwrap();
    assert_eq!(fixture.requests().await, 1);
    for hours in [0, 8761] {
        settings.subscription_search_interval_hours = hours;
        assert_eq!(
            fixture
                .engine
                .save_settings(settings.clone())
                .unwrap_err()
                .code,
            "subscription_interval"
        );
    }
    let restarted = Engine::with_vault(fixture.root.path(), fixture.vault.clone()).unwrap();
    assert_eq!(
        restarted
            .settings()
            .unwrap()
            .subscription_search_interval_hours,
        1
    );
    assert_eq!(
        restarted.subscriptions().unwrap()[0].interval_minutes,
        Some(525600)
    );
}

#[tokio::test]
async fn concurrent_manual_requests_coalesce_and_last_run_is_readonly_start_time() {
    let fixture = Fixture::new(Duration::from_millis(250), 200).await;
    let sub = fixture.save(subscription(42));
    let (one, two) = tokio::join!(
        async { fixture.engine.start_subscription_search(&sub.id).unwrap() },
        async { fixture.engine.start_subscription_search(&sub.id).unwrap() }
    );
    assert_eq!(one.id, two.id);
    fixture.requested().await;
    assert_eq!(
        fixture
            .engine
            .start_subscription_search(&sub.id)
            .unwrap()
            .id,
        one.id
    );
    let at_start = fixture
        .engine
        .subscriptions()
        .unwrap()
        .remove(0)
        .last_run
        .unwrap();
    let mut edited = fixture.engine.subscriptions().unwrap().remove(0);
    edited.interval_minutes = Some(65);
    edited.last_run = Some("caller cannot change search time".into());
    let edited = fixture.save(edited);
    assert_eq!(edited.last_run.as_deref(), Some(at_start.as_str()));
    let job = stopped(&fixture.engine, &one.id).await;
    let search = job.subscription_search.unwrap();
    assert_eq!(search.subscription_id, sub.id);
    assert_eq!(search.revision, sub.revision);
    assert_eq!(search.trigger, SubscriptionSearchTrigger::Manual);
    assert_eq!(search.started_at.as_deref(), Some(at_start.as_str()));
    assert!(search.finished_at.unwrap() > at_start);
    assert_eq!(
        fixture.engine.subscriptions().unwrap()[0]
            .last_run
            .as_deref(),
        Some(at_start.as_str())
    );
    assert_eq!(fixture.requests().await, 1);
}

#[tokio::test]
async fn queued_cancellation_is_prompt_preserves_schedule_and_releases_reservation() {
    let fixture = Fixture::new(Duration::from_millis(600), 200).await;
    let first = fixture.save(subscription(42));
    let first_job = fixture.engine.start_subscription_search(&first.id).unwrap();
    fixture.requested().await;
    let second = fixture.save(subscription(43));
    let queued = fixture
        .engine
        .start_subscription_search(&second.id)
        .unwrap();
    assert_eq!(queued.state, "queued");
    assert_eq!(
        fixture
            .engine
            .start_subscription_search(&second.id)
            .unwrap()
            .id,
        queued.id
    );
    assert_eq!(fixture.engine.dashboard().unwrap().active_jobs, 2);
    fixture.engine.cancel_job(&queued.id).unwrap();
    let job = stopped(&fixture.engine, &queued.id).await;
    assert_eq!(job.state, "cancelled");
    let context = job.subscription_search.unwrap();
    assert!(context.started_at.is_none());
    assert!(context.finished_at.is_some());
    assert_eq!(context.error_code.as_deref(), Some("cancelled"));
    assert_eq!(
        fixture
            .engine
            .db
            .get::<Job>("jobs", &first_job.id)
            .unwrap()
            .unwrap()
            .state,
        "running"
    );
    assert!(fixture
        .engine
        .subscriptions()
        .unwrap()
        .iter()
        .find(|s| s.id == second.id)
        .unwrap()
        .last_run
        .is_none());
    let retry = fixture
        .engine
        .start_subscription_search(&second.id)
        .unwrap();
    assert_ne!(retry.id, queued.id);
    fixture.engine.cancel_job(&retry.id).unwrap();
    stopped(&fixture.engine, &retry.id).await;
    fixture.engine.cancel_job(&first_job.id).unwrap();
    assert_eq!(
        stopped(&fixture.engine, &first_job.id).await.state,
        "cancelled"
    );
    assert_eq!(fixture.requests().await, 1);
}

#[tokio::test]
async fn batch_and_manual_requests_share_jobs_and_manual_search_bypasses_due_time() {
    let fixture = Fixture::new(Duration::from_millis(200), 200).await;
    let sub = fixture.save(subscription(42));
    let engine = fixture.engine.clone();
    let batch = tokio::spawn(async move { engine.run_subscriptions(true).await.unwrap() });
    fixture.requested().await;
    let joined = fixture.engine.start_subscription_search(&sub.id).unwrap();
    assert_eq!(
        joined.subscription_search.unwrap().trigger,
        SubscriptionSearchTrigger::Batch
    );
    batch.await.unwrap();
    fixture.engine.run_subscriptions(false).await.unwrap();
    assert_eq!(fixture.requests().await, 1);
    let manual = fixture.engine.start_subscription_search(&sub.id).unwrap();
    assert_eq!(
        stopped(&fixture.engine, &manual.id).await.state,
        "completed"
    );
    assert_eq!(fixture.requests().await, 2);
}

#[tokio::test]
async fn a_manual_reservation_in_a_batch_is_searched_once_after_the_batch() {
    let fixture = Fixture::new(Duration::from_millis(150), 200).await;
    let second = fixture.save(subscription(43));
    fixture.save(subscription(42)); // Descending insertion order makes 42 run first.
    let engine = fixture.engine.clone();
    let batch = tokio::spawn(async move { engine.run_subscriptions(true).await.unwrap() });
    fixture.requested().await;
    let queued = fixture
        .engine
        .start_subscription_search(&second.id)
        .unwrap();
    batch.await.unwrap();
    assert_eq!(
        stopped(&fixture.engine, &queued.id).await.state,
        "completed"
    );
    assert_eq!(fixture.requests().await, 2);
    assert_eq!(fixture.engine.db.list::<Job>("jobs").unwrap().len(), 2);
}

#[tokio::test]
async fn edited_paused_deleted_and_rss_only_subscriptions_do_not_run_queued_searches() {
    for mutation in ["edit", "pause", "delete", "rss"] {
        let fixture = Fixture::new(Duration::from_millis(150), 200).await;
        let first = fixture.save(subscription(42));
        let first_job = fixture.engine.start_subscription_search(&first.id).unwrap();
        fixture.requested().await;
        let mut second = fixture.save(subscription(43));
        let queued = fixture
            .engine
            .start_subscription_search(&second.id)
            .unwrap();
        if mutation == "delete" {
            fixture.engine.delete_subscription(&second.id).unwrap();
        } else {
            match mutation {
                "edit" => second.query = "Changed search".into(),
                "pause" => second.enabled = false,
                "rss" => second.source = SubscriptionSource::Rss,
                _ => unreachable!(),
            }
            fixture.save(second.clone());
        }
        stopped(&fixture.engine, &first_job.id).await;
        let job = stopped(&fixture.engine, &queued.id).await;
        assert_eq!(job.state, "failed", "{mutation}");
        let context = job.subscription_search.unwrap();
        assert!(context.started_at.is_none());
        assert_eq!(context.error_code.as_deref(), Some("subscription_changed"));
        assert_eq!(fixture.requests().await, 1);
        if mutation != "delete" {
            let sub = fixture
                .engine
                .subscriptions()
                .unwrap()
                .into_iter()
                .find(|s| s.id == second.id)
                .unwrap();
            assert!(sub.last_run.is_none());
            if mutation != "edit" {
                assert_eq!(
                    fixture
                        .engine
                        .start_subscription_search(&second.id)
                        .unwrap_err()
                        .code,
                    "subscription_search_disabled"
                );
            }
        }
    }
}

#[tokio::test]
async fn authentication_failure_is_persisted_with_identity_and_actionable_error() {
    let fixture = Fixture::new(Duration::ZERO, 401).await;
    let sub = fixture.save(subscription(42));
    let job = fixture.engine.start_subscription_search(&sub.id).unwrap();
    let job = stopped(&fixture.engine, &job.id).await;
    assert_eq!(job.state, "failed");
    let context = job.subscription_search.unwrap();
    assert_eq!(context.subscription_id, sub.id);
    assert!(context.started_at.is_some());
    assert!(context.finished_at.is_some());
    assert!(context.error_code.is_some());
    assert!(!serde_json::to_string(&job.localized_detail)
        .unwrap()
        .contains("isolated-fixture-key"));
    assert!(fixture.engine.start_subscription_search("unknown").is_err());
}

#[tokio::test]
async fn starting_a_search_and_updating_its_schedule_are_atomic() {
    let fixture = Fixture::new(Duration::ZERO, 200).await;
    let sub = fixture.save(subscription(42));
    fixture
        .engine
        .db
        .inject_failure(Some(moviepilot_core::db::WriteFailure {
            reject_put: Some(("subscriptions".into(), None)),
            ..Default::default()
        }));
    let job = fixture.engine.start_subscription_search(&sub.id).unwrap();
    let job = stopped(&fixture.engine, &job.id).await;
    assert_eq!(job.state, "failed");
    assert!(job.subscription_search.unwrap().started_at.is_none());
    assert!(fixture.engine.subscriptions().unwrap()[0]
        .last_run
        .is_none());
    assert_eq!(fixture.requests().await, 0);
    fixture.engine.db.inject_failure(None);
    let retried = fixture.engine.start_subscription_search(&sub.id).unwrap();
    assert_eq!(
        stopped(&fixture.engine, &retried.id).await.state,
        "completed"
    );
    assert_eq!(fixture.requests().await, 1);
}

#[tokio::test]
async fn manual_search_submits_once_and_reuses_durable_acquisition_coverage() {
    let fixture = Fixture::new(Duration::from_millis(100), 200).await;
    let mut settings = fixture.engine.settings().unwrap();
    settings.qbittorrent_url = fixture.server.uri();
    fixture.engine.save_settings(settings).unwrap();
    let password = uuid::Uuid::new_v4().simple().to_string();
    fixture
        .engine
        .set_secret("qbittorrent_password", &password)
        .unwrap();
    let mut sub = subscription(42);
    sub.media.title = "A Film".into();
    sub.media.original_title = "银翼杀手".into();
    sub.query = "A Film".into();
    let sub = fixture.save(sub);
    Mock::given(path("/api/v1/search"))
        .and(query_param("query", "A Film"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([{
            "guid":"wrong-year", "title":"A.Film.1990.1080p.WEB-DL", "downloadUrl":format!("magnet:?xt=urn:btih:{}", "b".repeat(40)), "size":1024,"seeders":10,"protocol":"torrent","indexer":"Fixture"
        }])).set_delay(Duration::from_millis(100)))
        .with_priority(1)
        .expect(1)
        .mount(&fixture.server)
        .await;
    Mock::given(path("/api/v1/search"))
        .and(query_param("query", "银翼杀手"))
        .and(query_param("categories", "2000"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([{
            "guid":"private-guid", "title":"銀翼殺手.2026.1080p.WEB-DL", "downloadUrl":format!("magnet:?xt=urn:btih:{}", "a".repeat(40)), "size":1024,"seeders":10,"protocol":"torrent","indexer":"Fixture"
        }])))
        .with_priority(1)
        .expect(1)
        .mount(&fixture.server)
        .await;
    Mock::given(path("/api/v2/auth/login"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_string("Ok.")
                .insert_header("set-cookie", "SID=fixture; Path=/"),
        )
        .mount(&fixture.server)
        .await;
    Mock::given(path("/api/v2/torrents/add"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
        .expect(1)
        .mount(&fixture.server)
        .await;
    Mock::given(path("/api/v2/torrents/info"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .mount(&fixture.server)
        .await;
    let job = fixture.engine.start_subscription_search(&sub.id).unwrap();
    assert_eq!(
        fixture
            .engine
            .start_subscription_search(&sub.id)
            .unwrap()
            .id,
        job.id
    );
    assert_eq!(stopped(&fixture.engine, &job.id).await.state, "completed");
    let acquisition = fixture.engine.acquisitions().unwrap().remove(0);
    assert_eq!(acquisition.state, AcquisitionState::Submitted);
    assert!(acquisition.download_task_id.is_some());
    assert_eq!(acquisition.release_title, "銀翼殺手.2026.1080p.WEB-DL");
    let second = fixture.engine.start_subscription_search(&sub.id).unwrap();
    assert_eq!(stopped(&fixture.engine, &second.id).await.state, "skipped");
    assert_eq!(fixture.engine.acquisitions().unwrap().len(), 1);
    assert_eq!(fixture.requests().await, 2); // Complete coverage skips the repeated search.

    let mut updated = sub.clone();
    updated.enabled = false;
    let mut updated = fixture.save(updated);
    updated.enabled = true;
    let mut updated = fixture.save(updated);
    updated.interval_minutes = Some(20);
    let updated = fixture.save(updated);
    let sub = fixture.save(updated); // An unchanged save must not add an event.

    let result = fixture
        .engine
        .execute(CommandRequest::SubscriptionActivity {
            id: sub.id.clone(),
            history: false,
            before: None,
        })
        .await
        .unwrap();
    let activity: SubscriptionActivityPage = serde_json::from_value(result).unwrap();
    assert_eq!(activity.searches.len(), 2);
    let kinds: Vec<_> = activity.changes.iter().map(|event| event.kind).collect();
    assert_eq!(
        kinds,
        [
            SubscriptionChangeKind::Updated,
            SubscriptionChangeKind::Resumed,
            SubscriptionChangeKind::Paused,
            SubscriptionChangeKind::Created,
        ]
    );
    assert!(activity
        .searches
        .iter()
        .any(|entry| entry.id == job.id && entry.state == "completed"));
    assert!(activity
        .searches
        .iter()
        .any(|entry| entry.id == second.id && entry.state == "skipped"));

    let log = fixture
        .engine
        .execute(CommandRequest::SubscriptionSearchLog { id: sub.id.clone() })
        .await
        .unwrap();
    let log = log.as_str().unwrap();
    assert_eq!(log.lines().count(), 2);
    assert!(log.contains("[completed]") && log.contains("[skipped]"));

    let archived = fixture
        .engine
        .complete_subscription(
            &sub.id,
            &sub.revision,
            SubscriptionCompletionBasis::Acquired,
        )
        .await
        .unwrap();
    let result = fixture
        .engine
        .execute(CommandRequest::SubscriptionActivity {
            id: archived.id.clone(),
            history: true,
            before: None,
        })
        .await
        .unwrap();
    let activity: SubscriptionActivityPage = serde_json::from_value(result).unwrap();
    assert_eq!(activity.searches.len(), 2);
    assert_eq!(activity.changes.len(), 4);
    assert_eq!(
        activity.completion.unwrap().basis,
        SubscriptionCompletionBasis::Acquired
    );
    let restored = fixture
        .engine
        .restore_subscription_history(&archived.id)
        .unwrap();
    let result = fixture
        .engine
        .execute(CommandRequest::SubscriptionActivity {
            id: restored.id,
            history: false,
            before: None,
        })
        .await
        .unwrap();
    let activity: SubscriptionActivityPage = serde_json::from_value(result).unwrap();
    assert_eq!(activity.changes.len(), 1);
    assert_eq!(activity.changes[0].kind, SubscriptionChangeKind::Restored);
}

#[test]
fn restart_keeps_unfinished_searches_queued_at_their_resume_cursors() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let (fixture, running_id, queued_id, started) = runtime.block_on(async {
        let fixture = Fixture::new(Duration::from_secs(30), 200).await;
        let first = fixture.save(subscription(42));
        let running = fixture.engine.start_subscription_search(&first.id).unwrap();
        fixture.requested().await;
        let second = fixture.save(subscription(43));
        let queued = fixture
            .engine
            .start_subscription_search(&second.id)
            .unwrap();
        let started = fixture
            .engine
            .subscriptions()
            .unwrap()
            .into_iter()
            .find(|s| s.id == first.id)
            .unwrap()
            .last_run
            .unwrap();
        (fixture, running.id, queued.id, started)
    });
    drop(runtime);
    let restarted = Engine::with_vault(fixture.root.path(), fixture.vault.clone()).unwrap();
    for id in [&running_id, &queued_id] {
        let job: Job = restarted.db.get("jobs", id).unwrap().unwrap();
        assert_eq!(job.state, "queued");
        let context = job.subscription_search.unwrap();
        assert!(context.error_code.is_none());
        assert!(context.finished_at.is_none());
        assert_eq!(context.started_at.is_some(), id == &running_id);
        let batch = restarted
            .subscription_search_batches(20)
            .unwrap()
            .into_iter()
            .find(|batch| Some(batch.id.as_str()) == context.batch_id.as_deref())
            .unwrap();
        assert_eq!(
            batch.resume_cursor.as_deref(),
            Some(context.subscription_id.as_str())
        );
        assert_eq!(batch.state, "queued");
    }
    assert_eq!(restarted.dashboard().unwrap().active_jobs, 2);
    assert_eq!(
        tokio::runtime::Runtime::new()
            .unwrap()
            .block_on(fixture.requests()),
        1
    );
    let first = restarted
        .subscriptions()
        .unwrap()
        .into_iter()
        .find(|s| s.media.id == 42)
        .unwrap();
    assert_eq!(first.last_run.as_deref(), Some(started.as_str()));
    assert!(restarted
        .subscriptions()
        .unwrap()
        .into_iter()
        .find(|s| s.media.id == 43)
        .unwrap()
        .last_run
        .is_none());
}
