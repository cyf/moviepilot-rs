#[path = "common/event_payload.rs"]
mod event_payload;
use chrono::{Duration, Utc};
use event_payload::payload_for_event;
use moviepilot_core::db::WriteFailure;
use moviepilot_core::{models::*, recognize, vault::Vault, AppError, Engine, Result};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    fs,
    sync::{Arc, Mutex},
};
use tempfile::{tempdir, TempDir};
use wiremock::{
    matchers::{method, path},
    Mock, MockServer, ResponseTemplate,
};

struct EmptyVault;
impl Vault for EmptyVault {
    fn get(&self, _: &str) -> Result<String> {
        Err(AppError::new("credentials", "No fixture credentials"))
    }
    fn set(&self, _: &str, _: &str) -> Result<()> {
        panic!("No credential writes in completion checks")
    }
}
struct Fixture {
    root: TempDir,
    engine: Arc<Engine>,
}
impl Fixture {
    fn new() -> Self {
        let root = tempdir().unwrap();
        let engine = Engine::with_vault(root.path(), Arc::new(EmptyVault)).unwrap();
        let mut settings = engine.settings().unwrap();
        settings.library_path = root.path().to_string_lossy().into();
        engine.save_settings(settings).unwrap();
        Self { root, engine }
    }
    fn sub(&self, kind: &str, policy: SubscriptionCompletionPolicy) -> Subscription {
        let mut sub:Subscription=serde_json::from_value(json!({"id":"","media":{"id":42,"kind":kind,"title":"A Show 影视","original_title":"A Show","year":"2026","overview":"","poster":null,"backdrop":null,"rating":8},"query":"private search phrase","min_seeders":0,"required":"","excluded":"","interval_minutes":60,"enabled":true,"last_run":null,"season":if kind=="tv"{Some(1)}else{None},"end_episode":if kind=="tv"{Some(2)}else{None}})).unwrap();
        sub.completion_policy = policy;
        self.save(sub)
    }
    fn save(&self, sub: Subscription) -> Subscription {
        let key = sub.id.clone();
        self.engine.save_subscription(sub).unwrap();
        self.engine
            .subscriptions()
            .unwrap()
            .into_iter()
            .find(|sub| key.is_empty() || sub.id == key)
            .unwrap()
    }
    fn acquisition(
        &self,
        sub: &Subscription,
        scope: AcquisitionScope,
        quality: &str,
        state: AcquisitionState,
    ) {
        let record = SubscriptionAcquisition {
            episode_group: None,
            id: format!("fixture:{}", sub.id),
            subscription_id: sub.id.clone(),
            media_id: sub.media.id,
            media_kind: sub.media.kind.clone(),
            release_id: "fixture-release".into(),
            release_title: quality.into(),
            scope,
            recognition: recognize::recognize(quality),
            state,
            error_code: None,
            created_at: Utc::now().to_rfc3339(),
            download_task_id: None,
        };
        self.engine
            .db
            .put("subscription_acquisitions", &record.id, &record)
            .unwrap();
    }
    fn library(&self, sub: &Subscription, name: &str) -> std::path::PathBuf {
        let path = self.root.path().join(name);
        fs::write(&path, b"video fixture").unwrap();
        let item = LibraryItem {
            location: None,
            classification: None,
            id: "fixture-library".into(),
            media: sub.media.clone(),
            path: path.to_string_lossy().into(),
            added_at: Utc::now().to_rfc3339(),
            recognition: Some(recognize::recognize(name)),
            availability: LibraryAvailability::Present,
            checked_at: None,
        };
        self.engine.db.put("library", &item.id, &item).unwrap();
        path
    }
    fn history(&self) -> SubscriptionHistoryPage {
        self.engine
            .subscription_history(&SubscriptionHistoryRequest {
                page: 1,
                media_kind: None,
                query: String::new(),
            })
            .unwrap()
    }
    fn event_count(&self) -> usize {
        self.engine.db.event_count().unwrap()
    }
    fn payload_count(&self) -> usize {
        self.engine.db.payload_count().unwrap()
    }
}

#[tokio::test]
async fn acquisition_archive_is_atomic_idempotent_and_keeps_the_ledger_across_restart() {
    let fixture = Fixture::new();
    let sub = fixture.sub("movie", SubscriptionCompletionPolicy::ArchiveAcquired);
    fixture.acquisition(
        &sub,
        AcquisitionScope::Movie,
        "A.Show.1080p.WEB-DL",
        AcquisitionState::Submitted,
    );
    fixture.engine.db.claim("download:fixture-release").unwrap();
    let record = fixture
        .engine
        .complete_subscription(
            &sub.id,
            &sub.revision,
            SubscriptionCompletionBasis::Acquired,
        )
        .await
        .unwrap();
    assert!(fixture.engine.subscriptions().unwrap().is_empty());
    assert_eq!(record.progress.acquired, 1);
    assert_eq!(record.progress.available, 0);
    assert_eq!(fixture.engine.acquisitions().unwrap().len(), 1);
    assert!(fixture
        .engine
        .db
        .has_claim("download:fixture-release")
        .unwrap());
    assert_eq!(fixture.event_count(), 1);
    assert_eq!(fixture.payload_count(), 1);
    let payload = payload_for_event(
        &fixture.engine.db,
        &format!("subscription_completed:{}", record.id),
    );
    assert!(!payload.to_string().contains("private search phrase"));
    assert_eq!(payload["completion"]["available"], 0);
    assert_eq!(
        fixture
            .engine
            .db
            .list::<Notification>("notifications")
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        fixture
            .engine
            .reconcile_subscription_completions()
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        fixture
            .engine
            .complete_subscription(
                &sub.id,
                &sub.revision,
                SubscriptionCompletionBasis::Acquired
            )
            .await
            .unwrap_err()
            .code,
        "subscription_changed"
    );
    let reopened = Engine::with_vault(fixture.root.path(), Arc::new(EmptyVault)).unwrap();
    assert!(reopened.subscriptions().unwrap().is_empty());
    assert_eq!(
        reopened
            .subscription_history(&SubscriptionHistoryRequest {
                page: 1,
                query: String::new(),
                media_kind: None
            })
            .unwrap()
            .items[0]
            .id,
        record.id
    );
}

#[tokio::test]
async fn automatic_policy_preserves_defaults_and_pauses_and_only_archives_enabled_opt_in_titles() {
    let fixture = Fixture::new();
    let sub = fixture.sub("movie", SubscriptionCompletionPolicy::KeepWatching);
    fixture.acquisition(
        &sub,
        AcquisitionScope::Movie,
        "A.Show.1080p",
        AcquisitionState::Submitted,
    );
    assert_eq!(
        fixture
            .engine
            .reconcile_subscription_completions()
            .await
            .unwrap(),
        0
    );
    let mut sub = sub;
    sub.completion_policy = SubscriptionCompletionPolicy::ArchiveAcquired;
    sub.enabled = false;
    let mut sub = fixture.save(sub);
    assert_eq!(
        fixture
            .engine
            .reconcile_subscription_completions()
            .await
            .unwrap(),
        0
    );
    sub.enabled = true;
    fixture.save(sub);
    assert_eq!(
        fixture
            .engine
            .reconcile_subscription_completions()
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        fixture
            .engine
            .reconcile_subscription_completions()
            .await
            .unwrap(),
        0
    );
    assert_eq!(fixture.history().total, 1);
}

#[tokio::test]
async fn available_policy_checks_actual_files_and_available_quality_rather_than_queued_upgrades() {
    let fixture = Fixture::new();
    let mut sub = fixture.sub("movie", SubscriptionCompletionPolicy::ArchiveAvailable);
    sub.quality.allow_upgrades = true;
    sub.quality.upgrade_until = 2160;
    let sub = fixture.save(sub);
    fixture.acquisition(
        &sub,
        AcquisitionScope::Movie,
        "A.Show.2160p.WEB-DL",
        AcquisitionState::Submitted,
    );
    assert_eq!(
        fixture
            .engine
            .reconcile_subscription_completions()
            .await
            .unwrap(),
        0
    );
    fixture.library(&sub, "A.Show.1080p.WEB-DL.mkv");
    assert_eq!(
        fixture
            .engine
            .reconcile_subscription_completions()
            .await
            .unwrap(),
        0
    );
    let file = fixture.library(&sub, "A.Show.2160p.WEB-DL.mkv");
    fs::remove_file(&file).unwrap();
    assert_eq!(
        fixture
            .engine
            .reconcile_subscription_completions()
            .await
            .unwrap(),
        0
    );
    fs::write(&file, b"video restored").unwrap();
    assert_eq!(
        fixture
            .engine
            .reconcile_subscription_completions()
            .await
            .unwrap(),
        1
    );
    assert_eq!(fixture.history().items[0].progress.available, 1);
    assert_eq!(fs::read(&file).unwrap(), b"video restored");
}

#[tokio::test]
async fn tv_completion_requires_full_bounded_scope_no_pending_review_and_a_reachable_upgrade_cutoff(
) {
    let fixture = Fixture::new();
    let mut sub = fixture.sub("tv", SubscriptionCompletionPolicy::ArchiveAcquired);
    fixture.acquisition(
        &sub,
        AcquisitionScope::Episodes {
            season: 1,
            episodes: vec![1],
        },
        "A.Show.S01E01.2160p",
        AcquisitionState::Submitted,
    );
    assert_eq!(
        fixture
            .engine
            .reconcile_subscription_completions()
            .await
            .unwrap(),
        0
    );
    fixture.acquisition(
        &sub,
        AcquisitionScope::Episodes {
            season: 1,
            episodes: vec![1, 2],
        },
        "A.Show.S01.2160p",
        AcquisitionState::Uncertain,
    );
    assert_eq!(
        fixture
            .engine
            .reconcile_subscription_completions()
            .await
            .unwrap(),
        0
    );
    fixture.acquisition(
        &sub,
        AcquisitionScope::Season { season: 1 },
        "A.Show.S01.2160p",
        AcquisitionState::Submitted,
    );
    sub.end_episode = None;
    sub = fixture.save(sub);
    assert_eq!(
        fixture
            .engine
            .reconcile_subscription_completions()
            .await
            .unwrap(),
        0
    );
    sub.end_episode = Some(2);
    sub.quality.allow_upgrades = true;
    sub.quality.upgrade_until = 0;
    sub = fixture.save(sub);
    assert_eq!(
        fixture
            .engine
            .reconcile_subscription_completions()
            .await
            .unwrap(),
        0
    );
    sub.quality.upgrade_until = 2160;
    fixture.save(sub);
    assert_eq!(
        fixture
            .engine
            .reconcile_subscription_completions()
            .await
            .unwrap(),
        1
    );
    assert_eq!(fixture.history().items[0].progress.total, Some(2));
}

#[tokio::test]
async fn tracked_scopes_do_not_archive_future_stale_shrinking_or_growing_catalogs() {
    let fixture = Fixture::new();
    let mut sub = fixture.sub("tv", SubscriptionCompletionPolicy::ArchiveAcquired);
    sub.episode_policy = EpisodePolicy::Metadata;
    sub.end_episode = None;
    let sub = fixture.save(sub);
    fixture.acquisition(
        &sub,
        AcquisitionScope::Episodes {
            season: 1,
            episodes: vec![1, 3],
        },
        "A.Show.S01E01E03.1080p",
        AcquisitionState::Submitted,
    );
    let mut metadata = SubscriptionMetadata {
        season_air_year: None,
        subscription_id: sub.id.clone(),
        episodes: vec![
            SubscriptionEpisode {
                episode: 1,
                air_date: Some("2020-01-01".into()),
            },
            SubscriptionEpisode {
                episode: 3,
                air_date: Some("2099-01-01".into()),
            },
        ],
        refreshed_at: Some(Utc::now().to_rfc3339()),
        attempted_at: Utc::now().to_rfc3339(),
        error_code: None,
    };
    fixture
        .engine
        .db
        .put("subscription_metadata", &sub.id, &metadata)
        .unwrap();
    assert_eq!(
        fixture
            .engine
            .reconcile_subscription_completions()
            .await
            .unwrap(),
        0
    );
    metadata.episodes[1].air_date = Some("2020-01-01".into());
    metadata.refreshed_at = Some((Utc::now() - Duration::hours(25)).to_rfc3339());
    fixture
        .engine
        .db
        .put("subscription_metadata", &sub.id, &metadata)
        .unwrap();
    assert_eq!(
        fixture
            .engine
            .reconcile_subscription_completions()
            .await
            .unwrap(),
        0
    );
    metadata.refreshed_at = Some(Utc::now().to_rfc3339());
    metadata.error_code = Some("subscription_metadata_decrease".into());
    fixture
        .engine
        .db
        .put("subscription_metadata", &sub.id, &metadata)
        .unwrap();
    assert_eq!(
        fixture
            .engine
            .reconcile_subscription_completions()
            .await
            .unwrap(),
        0
    );
    metadata.error_code = None;
    metadata.episodes.push(SubscriptionEpisode {
        episode: 5,
        air_date: Some("2020-01-01".into()),
    });
    fixture
        .engine
        .db
        .put("subscription_metadata", &sub.id, &metadata)
        .unwrap();
    assert_eq!(
        fixture
            .engine
            .reconcile_subscription_completions()
            .await
            .unwrap(),
        0
    );
    fixture.acquisition(
        &sub,
        AcquisitionScope::Episodes {
            season: 1,
            episodes: vec![1, 3, 5],
        },
        "A.Show.S01.1080p",
        AcquisitionState::Submitted,
    );
    assert_eq!(
        fixture
            .engine
            .reconcile_subscription_completions()
            .await
            .unwrap(),
        1
    );
    assert_eq!(fixture.history().items[0].progress.total, Some(3));
}

#[tokio::test]
async fn stale_and_simultaneous_archive_requests_cannot_delete_edits_or_emit_twice() {
    let fixture = Fixture::new();
    let sub = fixture.sub("movie", SubscriptionCompletionPolicy::ArchiveAcquired);
    fixture.acquisition(
        &sub,
        AcquisitionScope::Movie,
        "A.Show.1080p",
        AcquisitionState::Submitted,
    );
    let mut edited = sub.clone();
    edited.required = "1080p".into();
    let edited = fixture.save(edited);
    assert_eq!(
        fixture
            .engine
            .complete_subscription(
                &sub.id,
                &sub.revision,
                SubscriptionCompletionBasis::Acquired
            )
            .await
            .unwrap_err()
            .code,
        "subscription_changed"
    );
    let (left, right) = tokio::join!(
        fixture.engine.complete_subscription(
            &edited.id,
            &edited.revision,
            SubscriptionCompletionBasis::Acquired
        ),
        fixture.engine.complete_subscription(
            &edited.id,
            &edited.revision,
            SubscriptionCompletionBasis::Acquired
        )
    );
    assert_ne!(left.is_ok(), right.is_ok());
    assert_eq!(fixture.history().total, 1);
    assert_eq!(fixture.event_count(), 1);
}

#[tokio::test]
async fn completion_transaction_rolls_back_history_events_notification_fanout_and_active_deletion()
{
    let fixture = Fixture::new();
    let sub = fixture.sub("movie", SubscriptionCompletionPolicy::ArchiveAcquired);
    fixture.acquisition(
        &sub,
        AcquisitionScope::Movie,
        "A.Show.1080p",
        AcquisitionState::Submitted,
    );
    fixture
        .engine
        .save_notification_channel(
            NotificationChannelConfig {
                id: String::new(),
                name: "Silent fixture".into(),
                kind: NotificationChannelKind::Desktop,
                enabled: true,
                endpoint: String::new(),
                target: String::new(),
                levels: vec!["success".into()],
                timeout_seconds: 3,
                feishu_recipient_type: FeishuRecipientType::ChatId,
            },
            None,
        )
        .unwrap();
    for failure in [
        WriteFailure {
            reject_put: Some(("notification_deliveries".into(), None)),
            ..Default::default()
        },
        WriteFailure {
            reject_delete: Some(("subscriptions".into(), None)),
            ..Default::default()
        },
    ] {
        fixture.engine.db.inject_failure(Some(failure));
        assert_eq!(
            fixture
                .engine
                .complete_subscription(
                    &sub.id,
                    &sub.revision,
                    SubscriptionCompletionBasis::Acquired
                )
                .await
                .unwrap_err()
                .code,
            "database"
        );
        assert_eq!(fixture.engine.subscriptions().unwrap().len(), 1);
        assert_eq!(fixture.history().total, 0);
        assert_eq!(fixture.event_count(), 0);
        assert_eq!(fixture.payload_count(), 0);
        assert!(fixture
            .engine
            .db
            .list::<Value>("notifications")
            .unwrap()
            .is_empty());
        assert!(fixture
            .engine
            .db
            .list::<Value>("notification_deliveries")
            .unwrap()
            .is_empty());
        fixture.engine.db.inject_failure(None);
    }
    assert_eq!(
        fixture
            .engine
            .reconcile_subscription_completions()
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        fixture
            .engine
            .db
            .list::<NotificationDelivery>("notification_deliveries")
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn restore_is_paused_once_preserves_snapshots_and_rejects_existing_subscriptions() {
    let fixture = Fixture::new();
    let sub = fixture.sub("movie", SubscriptionCompletionPolicy::ArchiveAcquired);
    fixture.acquisition(
        &sub,
        AcquisitionScope::Movie,
        "A.Show.1080p",
        AcquisitionState::Submitted,
    );
    let record = fixture
        .engine
        .complete_subscription(
            &sub.id,
            &sub.revision,
            SubscriptionCompletionBasis::Acquired,
        )
        .await
        .unwrap();
    let active = fixture.save(sub.clone());
    assert_eq!(
        fixture
            .engine
            .restore_subscription_history(&record.id)
            .unwrap_err()
            .code,
        "subscription_restore_conflict"
    );
    fixture.engine.delete_subscription(&active.id).unwrap();
    fixture.engine.db.inject_failure(Some(WriteFailure {
        reject_put: Some(("subscription_history".into(), None)),
        ..Default::default()
    }));
    assert_eq!(
        fixture
            .engine
            .restore_subscription_history(&record.id)
            .unwrap_err()
            .code,
        "database"
    );
    assert!(fixture.engine.subscriptions().unwrap().is_empty());
    assert!(fixture.history().items[0].restored_at.is_none());
    fixture.engine.db.inject_failure(None);
    let restored = fixture
        .engine
        .restore_subscription_history(&record.id)
        .unwrap();
    assert!(!restored.enabled);
    assert_eq!(restored.completion_policy, sub.completion_policy);
    assert_ne!(restored.revision, sub.revision);
    assert_eq!(
        fixture.history().items[0].subscription.revision,
        sub.revision
    );
    assert!(fixture.history().items[0].restored_at.is_some());
    fixture.engine.delete_subscription(&restored.id).unwrap();
    assert_eq!(
        fixture
            .engine
            .restore_subscription_history(&record.id)
            .unwrap_err()
            .code,
        "subscription_restore_conflict"
    );
    fixture
        .engine
        .delete_subscription_history(&record.id)
        .unwrap();
    assert_eq!(fixture.history().total, 0);
    assert_eq!(fixture.engine.acquisitions().unwrap().len(), 1);
    assert_eq!(fixture.event_count(), 1);
}

#[tokio::test]
async fn completion_events_trigger_workflows_once_and_retain_the_completion_identity() {
    let fixture = Fixture::new();
    let workflow:Workflow=serde_json::from_value(json!({"id":"completion-flow","name":"On subscription completion","enabled":true,"trigger":{"kind":"event","event":"subscription_completed"},"nodes":[{"id":"notify","name":"record","action":{"kind":"notify","message":"Completion workflow ran"},"join":"all","max_attempts":1,"retry_delay_seconds":0,"inputs":{"message":"event.title"}}],"edges":[]})).unwrap();
    fixture.engine.save_workflow(workflow).unwrap();
    let sub = fixture.sub("movie", SubscriptionCompletionPolicy::ArchiveAcquired);
    fixture.acquisition(
        &sub,
        AcquisitionScope::Movie,
        "A.Show.1080p",
        AcquisitionState::Submitted,
    );
    fixture
        .engine
        .reconcile_subscription_completions()
        .await
        .unwrap();
    fixture.engine.schedule_workflows(Utc::now()).await.unwrap();
    for _ in 0..100 {
        if fixture
            .engine
            .workflow_runs()
            .unwrap()
            .iter()
            .any(|run| run.state == WorkflowRunState::Completed)
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let run = fixture.engine.workflow_runs().unwrap().remove(0);
    assert_eq!(run.state, WorkflowRunState::Completed);
    assert_eq!(
        run.event.as_ref().unwrap().kind,
        WorkflowEventKind::SubscriptionCompleted
    );
    assert_eq!(
        run.event.as_ref().unwrap().subject_id,
        fixture.history().items[0].id
    );
    assert_eq!(
        run.nodes[0].output.as_ref().unwrap().value["message"],
        sub.media.title
    );
    fixture.engine.schedule_workflows(Utc::now()).await.unwrap();
    assert_eq!(fixture.engine.workflow_runs().unwrap().len(), 1);
}

#[tokio::test]
async fn workflow_subscription_creation_respects_completion_history_and_carries_the_policy() {
    let fixture = Fixture::new();
    let sub = fixture.sub("tv", SubscriptionCompletionPolicy::ArchiveAcquired);
    fixture.acquisition(
        &sub,
        AcquisitionScope::Season { season: 1 },
        "A.Show.S01.1080p",
        AcquisitionState::Submitted,
    );
    fixture
        .engine
        .reconcile_subscription_completions()
        .await
        .unwrap();
    let history = fixture.history().items.remove(0);
    let mut workflow:Workflow=serde_json::from_value(json!({"id":"create-completed","name":"Create subscriptions","enabled":false,"nodes":[{"id":"add","name":"Add","action":{"kind":"add_subscriptions","medias":[sub.media],"policy":{"season":1,"end_episode":2,"completion_policy":"archive_available"}},"join":"all","max_attempts":1,"retry_delay_seconds":0}],"edges":[]})).unwrap();
    fixture.engine.save_workflow(workflow.clone()).unwrap();
    fixture.engine.run_workflow(&workflow.id).await.unwrap();
    let output = fixture
        .engine
        .workflow_runs()
        .unwrap()
        .remove(0)
        .nodes
        .remove(0)
        .output
        .unwrap()
        .value;
    assert_eq!(output["created"], 0);
    assert_eq!(output["completed"], 1);
    assert_eq!(output["history_ids"], json!([history.id]));
    assert!(fixture.engine.subscriptions().unwrap().is_empty());
    if let WorkflowAction::AddSubscriptions { policy, .. } = &mut workflow.nodes[0].action {
        policy.season = Some(2)
    }
    workflow.revision = fixture.engine.workflows().unwrap().remove(0).revision;
    fixture.engine.save_workflow(workflow.clone()).unwrap();
    fixture.engine.run_workflow(&workflow.id).await.unwrap();
    let created = fixture.engine.subscriptions().unwrap().remove(0);
    assert_eq!(created.season, Some(2));
    assert_eq!(
        created.completion_policy,
        SubscriptionCompletionPolicy::ArchiveAvailable
    );
}

#[tokio::test]
async fn legacy_subscriptions_receive_a_stable_revision_and_keep_watching_on_upgrade() {
    let fixture = Fixture::new();
    let sub = fixture.sub("movie", SubscriptionCompletionPolicy::KeepWatching);
    let sub_id = sub.id.clone();
    let mut body = serde_json::to_value(sub).unwrap();
    body.as_object_mut().unwrap().remove("revision");
    body.as_object_mut().unwrap().remove("completion_policy");
    fixture
        .engine
        .db
        .put("subscriptions", &sub_id, &body)
        .unwrap();
    let reopened = Engine::with_vault(fixture.root.path(), Arc::new(EmptyVault)).unwrap();
    let legacy = reopened.subscriptions().unwrap().remove(0);
    assert!(legacy.revision.is_empty());
    assert_eq!(
        legacy.completion_policy,
        SubscriptionCompletionPolicy::KeepWatching
    );
    reopened.save_subscription(legacy).unwrap();
    let migrated = reopened.subscriptions().unwrap().remove(0);
    assert!(!migrated.revision.is_empty());
    drop(reopened);
    let reopened = Engine::with_vault(fixture.root.path(), Arc::new(EmptyVault)).unwrap();
    assert_eq!(
        reopened.subscriptions().unwrap()[0].revision,
        migrated.revision
    );
}

#[tokio::test]
async fn history_paging_search_and_media_filters_use_stable_snapshot_order_and_literal_queries() {
    let fixture = Fixture::new();
    let sub = fixture.sub("movie", SubscriptionCompletionPolicy::ArchiveAcquired);
    fixture.acquisition(
        &sub,
        AcquisitionScope::Movie,
        "A.Show.1080p",
        AcquisitionState::Submitted,
    );
    let mut record = fixture
        .engine
        .complete_subscription(
            &sub.id,
            &sub.revision,
            SubscriptionCompletionBasis::Acquired,
        )
        .await
        .unwrap();
    fixture
        .engine
        .delete_subscription_history(&record.id)
        .unwrap();
    for n in 0..65 {
        record.id = format!("fixture-{n:03}");
        record.subscription.media.kind = if n % 2 == 0 { "movie" } else { "tv" }.into();
        record.subscription.media.title = format!("影视 {n}%");
        fixture
            .engine
            .db
            .put("subscription_history", &record.id, &record)
            .unwrap();
    }
    let mut request = SubscriptionHistoryRequest {
        page: 1,
        query: String::new(),
        media_kind: None,
    };
    let first = fixture.engine.subscription_history(&request).unwrap();
    assert_eq!(first.total, 65);
    assert_eq!(first.pages, 3);
    assert_eq!(first.items.len(), 30);
    assert_eq!(first.items[0].id, "fixture-064");
    request.page = 3;
    assert_eq!(
        fixture
            .engine
            .subscription_history(&request)
            .unwrap()
            .items
            .len(),
        5
    );
    request.page = 1;
    request.media_kind = Some("tv".into());
    assert_eq!(
        fixture.engine.subscription_history(&request).unwrap().total,
        32
    );
    request.media_kind = None;
    request.query = "影视 1%".into();
    assert_eq!(
        fixture.engine.subscription_history(&request).unwrap().total,
        1
    );
    request.page = 0;
    assert!(fixture.engine.subscription_history(&request).is_err());
    request.page = 1;
    request.media_kind = Some("music".into());
    assert!(fixture.engine.subscription_history(&request).is_err());
}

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

#[tokio::test]
async fn completed_season_with_follow_creates_the_next_tmdb_season_once() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let vault = Arc::new(MemoryVault::default());
    let engine = Engine::with_vault(root.path(), vault).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.tmdb_url = server.uri();
    settings.library_path = root.path().to_string_lossy().into();
    engine.save_settings(settings).unwrap();
    engine.set_secret("tmdb_token", "fixture-secret").unwrap();
    Mock::given(method("GET"))
        .and(path("/tv/42"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id":42,"name":"A Show","original_name":"A Show","overview":"","first_air_date":"2026-01-01",
            "poster_path":null,"backdrop_path":null,"vote_average":8.0,"number_of_seasons":2,
            "seasons":[
                {"id":1,"season_number":1,"name":"Season 1","overview":"","episode_count":2,"air_date":"2026-01-01","poster_path":null},
                {"id":2,"season_number":2,"name":"Season 2","overview":"","episode_count":8,"air_date":"2027-01-01","poster_path":null}
            ]
        })))
        .mount(&server)
        .await;
    let mut sub: Subscription = serde_json::from_value(json!({
        "id":"","media":{"id":42,"kind":"tv","title":"A Show","original_title":"A Show","year":"2026","overview":"","poster":null,"backdrop":null,"rating":8},
        "query":"A Show","min_seeders":0,"required":"","excluded":"","interval_minutes":60,"enabled":true,"last_run":null,
        "season":1,"end_episode":2,"follow_new_seasons":true,"completion_policy":"archive_acquired"
    }))
    .unwrap();
    engine.save_subscription(sub.clone()).unwrap();
    sub = engine.subscriptions().unwrap().into_iter().next().unwrap();
    let record = SubscriptionAcquisition {
        episode_group: None,
        id: "fixture:s1".into(),
        subscription_id: sub.id.clone(),
        media_id: 42,
        media_kind: "tv".into(),
        release_id: "fixture".into(),
        release_title: "A.Show.S01.2160p".into(),
        scope: AcquisitionScope::Season { season: 1 },
        recognition: recognize::recognize("A.Show.S01.2160p"),
        state: AcquisitionState::Submitted,
        error_code: None,
        created_at: Utc::now().to_rfc3339(),
        download_task_id: None,
    };
    engine
        .db
        .put("subscription_acquisitions", &record.id, &record)
        .unwrap();
    assert_eq!(
        engine.reconcile_subscription_completions().await.unwrap(),
        1
    );
    let active = engine.subscriptions().unwrap();
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].season, Some(2));
    assert!(active[0].enabled);
    assert!(active[0].follow_new_seasons);
    assert_eq!(active[0].id, "tv:42:2");
    assert_eq!(engine.reconcile_season_follows().await.unwrap(), 0);
}

#[tokio::test]
async fn archived_season_follows_resume_after_restart_when_tmdb_lists_the_season() {
    let fixture = Fixture::new();
    let mut sub = fixture.sub("tv", SubscriptionCompletionPolicy::ArchiveAcquired);
    sub.follow_new_seasons = true;
    let sub = fixture.save(sub);
    fixture.acquisition(
        &sub,
        AcquisitionScope::Season { season: 1 },
        "A.Show.S01.2160p",
        AcquisitionState::Submitted,
    );
    let root = fixture.root;
    drop(fixture.engine);

    let server = MockServer::start().await;
    let vault = Arc::new(MemoryVault::default());
    let engine = Engine::with_vault(root.path(), vault.clone()).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.tmdb_url = server.uri();
    settings.metadata_provider = MetadataProviderKind::Bangumi;
    engine.save_settings(settings).unwrap();
    engine.set_secret("tmdb_token", "fixture-secret").unwrap();
    Mock::given(method("GET"))
        .and(path("/tv/42"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id":42,"name":"A Show","seasons":[
                {"id":1,"season_number":1,"episode_count":2}
            ]
        })))
        .expect(1)
        .mount(&server)
        .await;
    let archive = engine
        .complete_subscription(
            &sub.id,
            &sub.revision,
            SubscriptionCompletionBasis::Acquired,
        )
        .await
        .unwrap();
    assert!(engine.subscriptions().unwrap().is_empty());
    assert_eq!(engine.reconcile_season_follows().await.unwrap(), 0);
    server.verify().await;
    server.reset().await;
    engine
        .db
        .update::<Value>("subscription_season_follows", &archive.id, |follow| {
            follow["check_after"] = json!(Utc::now() - Duration::minutes(1));
        })
        .unwrap();
    drop(engine);

    Mock::given(method("GET"))
        .and(path("/tv/42"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id":42,"name":"A Show","seasons":[
                {"id":1,"season_number":1,"episode_count":2},
                {"id":2,"season_number":2,"episode_count":8}
            ]
        })))
        .expect(1)
        .mount(&server)
        .await;
    let engine = Engine::with_vault(root.path(), vault).unwrap();
    assert_eq!(engine.reconcile_season_follows().await.unwrap(), 1);
    let active = engine.subscriptions().unwrap();
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].id, "tv:42:2");
    assert!(active[0].enabled);
    assert_eq!(active[0].end_episode, None);
    assert_eq!(engine.reconcile_season_follows().await.unwrap(), 0);
    assert!(engine
        .db
        .list::<Value>("subscription_season_follows")
        .unwrap()
        .is_empty());
    server.verify().await;
}
