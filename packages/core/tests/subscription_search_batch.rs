use moviepilot_core::{
    commands::CommandRequest, models::*, recognize, vault::Vault, AppError, Engine, Result,
};
use serde_json::json;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use tempfile::{tempdir, TempDir};
use wiremock::{matchers::path, Mock, MockServer, ResponseTemplate};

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
    serde_json::from_value(json!({
        "id": "",
        "media": {
            "id": media_id,
            "kind": "movie",
            "title": format!("Title {media_id}"),
            "original_title": format!("Title {media_id}"),
            "year": "2026",
            "overview": "",
            "poster": null,
            "backdrop": null,
            "rating": 8
        },
        "query": format!("Title {media_id}"),
        "min_seeders": 0,
        "required": "",
        "excluded": "",
        "enabled": true,
        "last_run": null
    }))
    .unwrap()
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
            .find(|sub| sub.media.id == media_id)
            .unwrap()
    }
    async fn requests(&self) -> usize {
        self.server
            .received_requests()
            .await
            .unwrap()
            .iter()
            .filter(|request| request.url.path() == "/api/v1/search")
            .count()
    }
    fn batches(&self) -> Vec<SubscriptionSearchBatch> {
        self.engine.subscription_search_batches(20).unwrap()
    }
    fn batch_for(&self, job: &Job) -> SubscriptionSearchBatch {
        let id = job
            .subscription_search
            .as_ref()
            .unwrap()
            .batch_id
            .clone()
            .unwrap();
        self.batches()
            .into_iter()
            .find(|batch| batch.id == id)
            .unwrap()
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

#[tokio::test]
async fn manual_search_projects_one_batch_and_coalesced_requests_do_not_add_work() {
    let fixture = Fixture::new(Duration::from_millis(150), 200).await;
    let sub = fixture.save(subscription(42));
    let job = fixture.engine.start_subscription_search(&sub.id).unwrap();
    let joined = fixture.engine.start_subscription_search(&sub.id).unwrap();
    assert_eq!(joined.id, job.id);
    let running = fixture.batch_for(&job);
    assert_eq!(running.source, SubscriptionSearchTrigger::Manual);
    assert_eq!(running.total_count, 1);
    if matches!(running.state.as_str(), "queued" | "running") {
        assert!(running.can_cancel);
    }
    let finished = stopped(&fixture.engine, &job.id).await;
    assert_eq!(finished.state, "completed");
    let batch = fixture.batch_for(&finished);
    assert_eq!(batch.state, "completed");
    assert_eq!(batch.finished_count, 1);
    assert_eq!(batch.processed_count, 1);
    assert_eq!(batch.failed_count, 0);
    assert!(!batch.can_cancel);
    let empty = fixture
        .batches()
        .into_iter()
        .find(|batch| batch.total_count == 0)
        .unwrap();
    assert_eq!(empty.state, "completed");
    assert_eq!(empty.processed_count, 0);
    assert_eq!(fixture.requests().await, 1);
    let rejected = fixture
        .engine
        .execute(CommandRequest::SubscriptionSearchBatches { limit: 0 })
        .await
        .unwrap_err();
    assert_eq!(rejected.code, "subscription_search_batch_limit");
}

#[tokio::test]
async fn search_all_groups_titles_and_cancellation_stops_the_rest() {
    let fixture = Fixture::new(Duration::from_millis(400), 200).await;
    fixture.save(subscription(43));
    fixture.save(subscription(42));
    let engine = fixture.engine.clone();
    let run = tokio::spawn(async move { engine.run_subscriptions(true).await.unwrap() });
    tokio::time::timeout(Duration::from_secs(5), async {
        while fixture.requests().await == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let batch = fixture
        .batches()
        .into_iter()
        .find(|batch| batch.total_count == 2)
        .unwrap();
    assert_eq!(batch.source, SubscriptionSearchTrigger::Batch);
    let jobs = fixture.engine.db.list::<Job>("jobs").unwrap();
    assert_eq!(jobs.len(), 2);
    assert!(jobs.iter().all(|job| job
        .subscription_search
        .as_ref()
        .unwrap()
        .batch_id
        .as_deref()
        == Some(batch.id.as_str())));
    let cancelling = fixture
        .engine
        .cancel_subscription_search_batch(&batch.id)
        .unwrap();
    assert!(cancelling.cancel_requested);
    assert!(!cancelling.can_cancel);
    run.await.unwrap();
    let finished = fixture
        .batches()
        .into_iter()
        .find(|item| item.id == batch.id)
        .unwrap();
    assert_eq!(finished.state, "cancelled");
    assert_eq!(finished.cancelled_count, 2);
    assert_eq!(finished.processed_count, 2);
    assert_eq!(finished.finished_count, 0);
    assert_eq!(fixture.requests().await, 1);
    let again = fixture
        .engine
        .cancel_subscription_search_batch(&batch.id)
        .unwrap();
    assert_eq!(again.state, "cancelled");
}

#[tokio::test]
async fn covered_titles_are_skipped_and_a_failure_wins_the_batch_state() {
    let fixture = Fixture::new(Duration::ZERO, 401).await;
    let covered = fixture.save(subscription(42));
    let record = SubscriptionAcquisition {
        episode_group: None,
        id: "covered".into(),
        subscription_id: covered.id.clone(),
        media_id: covered.media.id,
        media_kind: covered.media.kind.clone(),
        release_id: "fixture-release".into(),
        release_title: "Title 42".into(),
        scope: AcquisitionScope::Movie,
        recognition: recognize::recognize("Title.42.2026.1080p.BluRay"),
        state: AcquisitionState::Submitted,
        error_code: None,
        created_at: "2026-10-31T00:00:00Z".into(),
        download_task_id: None,
    };
    fixture
        .engine
        .db
        .put("subscription_acquisitions", &record.id, &record)
        .unwrap();
    fixture.save(subscription(43));
    fixture.engine.run_subscriptions(true).await.unwrap();
    let batch = fixture
        .batches()
        .into_iter()
        .find(|batch| batch.total_count == 2)
        .unwrap();
    assert_eq!(batch.state, "failed");
    assert_eq!(batch.failed_count, 1);
    assert_eq!(batch.skipped_count, 1);
    assert_eq!(batch.finished_count, 0);
    assert_eq!(batch.processed_count, 2);
    assert!(batch.last_error.is_some());
    let jobs = fixture.engine.db.list::<Job>("jobs").unwrap();
    assert!(jobs.iter().any(|job| job.state == "skipped"));
    assert_eq!(fixture.requests().await, 1);
}

#[tokio::test]
async fn restart_closes_a_stopping_batch_without_resuming() {
    let fixture = Fixture::new(Duration::ZERO, 200).await;
    let batch = SubscriptionSearchBatch {
        id: "batch-open".into(),
        source: SubscriptionSearchTrigger::Scheduled,
        state: "running".into(),
        total_count: 1,
        finished_count: 0,
        failed_count: 0,
        cancelled_count: 0,
        skipped_count: 0,
        processed_count: 0,
        cancel_requested: true,
        can_cancel: false,
        created_at: "2026-10-31T00:00:00Z".into(),
        updated_at: "2026-10-31T00:00:00Z".into(),
        started_at: Some("2026-10-31T00:00:00Z".into()),
        finished_at: None,
        last_error: None,
        resume_cursor: None,
    };
    let job = Job {
        id: "job-open".into(),
        kind: "subscription".into(),
        title: "Title 42".into(),
        state: "running".into(),
        detail: String::new(),
        localized_detail: None,
        created_at: batch.created_at.clone(),
        subscription_search: Some(SubscriptionSearch {
            subscription_id: "movie:42".into(),
            revision: "revision".into(),
            trigger: SubscriptionSearchTrigger::Scheduled,
            started_at: batch.started_at.clone(),
            finished_at: None,
            error_code: None,
            batch_id: Some(batch.id.clone()),
            position: 0,
            pending_site_ids: None,
            deferred_until: None,
            sources: Vec::new(),
        }),
    };
    fixture
        .engine
        .db
        .put("subscription_search_batches", &batch.id, &batch)
        .unwrap();
    fixture.engine.db.put("jobs", &job.id, &job).unwrap();
    let restarted = Engine::with_vault(fixture.root.path(), fixture.vault.clone()).unwrap();
    let closed = restarted
        .db
        .get::<SubscriptionSearchBatch>("subscription_search_batches", &batch.id)
        .unwrap()
        .unwrap();
    assert_eq!(closed.state, "failed");
    assert_eq!(closed.failed_count, 1);
    assert_eq!(closed.processed_count, 1);
    assert_eq!(
        closed.last_error.as_deref(),
        Some("subscription_search_interrupted")
    );
    assert!(!closed.can_cancel);
    let job = restarted
        .db
        .get::<Job>("jobs", "job-open")
        .unwrap()
        .unwrap();
    assert_eq!(job.state, "interrupted");
    assert!(closed.resume_cursor.is_none());
    restarted.resume_subscription_searches().await.unwrap();
    assert_eq!(fixture.requests().await, 0);
    let stayed = restarted
        .db
        .get::<SubscriptionSearchBatch>("subscription_search_batches", &batch.id)
        .unwrap()
        .unwrap();
    assert_eq!(stayed.state, "failed");
}

#[tokio::test]
async fn restart_resumes_from_the_next_unfinished_title() {
    let fixture = Fixture::new(Duration::ZERO, 200).await;
    let done = fixture.save(subscription(42));
    let next = fixture.save(subscription(43));
    let rest = fixture.save(subscription(44));
    let edited = fixture.save(subscription(45));
    let batch_id = "batch-resume";
    let batch = SubscriptionSearchBatch {
        id: batch_id.into(),
        source: SubscriptionSearchTrigger::Batch,
        state: "running".into(),
        total_count: 4,
        finished_count: 1,
        failed_count: 0,
        cancelled_count: 0,
        skipped_count: 0,
        processed_count: 1,
        cancel_requested: false,
        can_cancel: true,
        created_at: "2026-10-31T00:00:00Z".into(),
        updated_at: "2026-10-31T00:00:00Z".into(),
        started_at: Some("2026-10-31T00:00:01Z".into()),
        finished_at: None,
        last_error: None,
        resume_cursor: Some(done.id.clone()),
    };
    let jobs = [
        search_job("job-done", "completed", &done, batch_id, 0),
        search_job("job-next", "running", &next, batch_id, 1),
        search_job("job-rest", "queued", &rest, batch_id, 2),
        search_job("job-edited", "queued", &edited, batch_id, 3),
    ];
    fixture
        .engine
        .db
        .put("subscription_search_batches", batch_id, &batch)
        .unwrap();
    for job in &jobs {
        fixture.engine.db.put("jobs", &job.id, job).unwrap();
    }
    let mut edited = edited;
    edited.query = "Updated Title 45".into();
    fixture.engine.save_subscription(edited).unwrap();
    let restarted = Engine::with_vault(fixture.root.path(), fixture.vault.clone()).unwrap();
    let armed = restarted
        .db
        .get::<SubscriptionSearchBatch>("subscription_search_batches", batch_id)
        .unwrap()
        .unwrap();
    assert_eq!(armed.state, "queued");
    assert_eq!(armed.resume_cursor.as_deref(), Some(next.id.as_str()));
    assert_eq!(armed.finished_count, 1);
    assert_eq!(armed.processed_count, 1);
    assert_eq!(
        restarted
            .db
            .get::<Job>("jobs", "job-done")
            .unwrap()
            .unwrap()
            .state,
        "completed"
    );
    assert_eq!(
        restarted
            .db
            .get::<Job>("jobs", "job-next")
            .unwrap()
            .unwrap()
            .state,
        "queued"
    );
    assert_eq!(
        restarted
            .db
            .get::<Job>("jobs", "job-rest")
            .unwrap()
            .unwrap()
            .state,
        "queued"
    );
    restarted.resume_subscription_searches().await.unwrap();
    let queries = search_queries(&fixture.server).await;
    assert_eq!(queries.len(), 2);
    assert!(queries.iter().any(|query| query.contains("Title 43")));
    assert!(queries.iter().any(|query| query.contains("Title 44")));
    assert!(queries.iter().all(|query| !query.contains("Title 42")));
    let finished = restarted
        .db
        .get::<SubscriptionSearchBatch>("subscription_search_batches", batch_id)
        .unwrap()
        .unwrap();
    assert_eq!(finished.state, "failed");
    assert_eq!(finished.finished_count, 3);
    assert_eq!(finished.processed_count, 4);
    assert_eq!(finished.failed_count, 1);
    let stale = restarted
        .db
        .get::<Job>("jobs", "job-edited")
        .unwrap()
        .unwrap();
    assert_eq!(
        stale.subscription_search.unwrap().error_code.as_deref(),
        Some("subscription_changed")
    );
    let resumed = restarted
        .db
        .get::<Job>("jobs", "job-next")
        .unwrap()
        .unwrap();
    assert_eq!(
        resumed.subscription_search.unwrap().started_at,
        jobs[1].subscription_search.as_ref().unwrap().started_at
    );
    assert!(finished.resume_cursor.is_none());
    let reopened = Engine::with_vault(fixture.root.path(), fixture.vault.clone()).unwrap();
    reopened.resume_subscription_searches().await.unwrap();
    assert_eq!(search_queries(&fixture.server).await.len(), 2);
}

fn search_job(id: &str, state: &str, sub: &Subscription, batch_id: &str, position: u32) -> Job {
    Job {
        id: id.into(),
        kind: "subscription".into(),
        title: sub.media.title.clone(),
        state: state.into(),
        detail: String::new(),
        localized_detail: None,
        created_at: "2026-10-31T00:00:00Z".into(),
        subscription_search: Some(SubscriptionSearch {
            subscription_id: sub.id.clone(),
            revision: sub.revision.clone(),
            trigger: SubscriptionSearchTrigger::Batch,
            started_at: (state != "queued").then(|| "2026-10-31T00:00:01Z".into()),
            finished_at: (state == "completed").then(|| "2026-10-31T00:00:02Z".into()),
            error_code: None,
            batch_id: Some(batch_id.into()),
            position,
            pending_site_ids: None,
            deferred_until: None,
            sources: Vec::new(),
        }),
    }
}

async fn search_queries(server: &MockServer) -> Vec<String> {
    server
        .received_requests()
        .await
        .unwrap()
        .into_iter()
        .filter(|request| request.url.path() == "/api/v1/search")
        .map(|request| {
            request
                .url
                .query_pairs()
                .find(|(key, _)| key == "query")
                .map(|(_, value)| value.into_owned())
                .unwrap_or_default()
        })
        .collect()
}

#[tokio::test]
async fn a_fresh_schedule_is_quiet_until_the_subscription_is_due() {
    let fixture = Fixture::new(Duration::ZERO, 200).await;
    let sub = fixture.save(subscription(42));
    let mut stored = fixture
        .engine
        .subscriptions()
        .unwrap()
        .into_iter()
        .find(|item| item.id == sub.id)
        .unwrap();
    stored.last_run = Some(chrono::Utc::now().to_rfc3339());
    fixture
        .engine
        .db
        .put("subscriptions", &stored.id, &stored)
        .unwrap();
    fixture.engine.run_subscriptions(false).await.unwrap();
    assert!(fixture.batches().is_empty());
    stored.last_run = None;
    fixture
        .engine
        .db
        .put("subscriptions", &stored.id, &stored)
        .unwrap();
    fixture.engine.run_subscriptions(false).await.unwrap();
    let batch = fixture
        .batches()
        .into_iter()
        .find(|batch| batch.total_count == 1)
        .unwrap();
    assert_eq!(batch.source, SubscriptionSearchTrigger::Scheduled);
    assert_eq!(batch.state, "completed");
    assert_eq!(batch.finished_count, 1);
    assert_eq!(fixture.requests().await, 1);
}
