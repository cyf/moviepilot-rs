#[path = "common/recording_subscriptions.rs"]
mod fixture;
#[path = "scenarios/recording_subscription_history.rs"]
mod history;
use fixture::*;
use moviepilot_core::{
    models::{DownloadTask, DownloadTaskState, SubscriptionSource},
    music::{
        acquisition::{MusicAudioPolicy, MusicResourceRequest},
        recording_subscriptions::*,
        subscriptions::MusicSubscriptionTrigger,
    },
};
use serde_json::{json, Value};
use std::time::Duration;
use wiremock::{
    matchers::{method, path},
    Mock, ResponseTemplate,
};

#[tokio::test]
async fn native_recording_identity_deduplicates_snapshots_without_merging_other_recordings() {
    let f = Fixture::new().await;
    let sub = f.save(Fixture::config());
    let snapshot = f
        .engine
        .music_recording_acquisition_target(RECORDING)
        .await
        .unwrap();
    assert_ne!(snapshot.id, sub.target.id);
    let duplicate = f
        .engine
        .save_music_recording_subscription(MusicRecordingSubscriptionRequest {
            id: None,
            expected_revision: None,
            target_id: snapshot.id,
            config: Fixture::config(),
        })
        .unwrap_err();
    assert_eq!(duplicate.code, "music_recording_subscription_duplicate");
    let other = f
        .engine
        .music_recording_acquisition_target(OTHER)
        .await
        .unwrap();
    let other = f
        .engine
        .save_music_recording_subscription(MusicRecordingSubscriptionRequest {
            id: None,
            expected_revision: None,
            target_id: other.id,
            config: Fixture::config(),
        })
        .unwrap();
    assert_ne!(other.id, sub.id);
    assert_ne!(other.activation, sub.activation);
    let serialized = serde_json::to_value(sub).unwrap();
    for absent in ["album", "release", "tracks", "coverage", "quality"] {
        assert!(serialized.get(absent).is_none());
    }
}

#[tokio::test]
async fn successful_download_acceptance_archives_without_waiting_for_files() {
    let f = Fixture::new().await;
    let sub = f.save(Fixture::config());
    f.rows(json!([resource('1', HIRES)])).await;
    f.engine
        .run_music_recording_subscriptions(true)
        .await
        .unwrap();
    assert!(f.engine.music_recording_subscriptions().unwrap().is_empty());
    let history = f.history();
    assert_eq!(history.total, 1);
    let item = &history.items[0];
    assert_eq!(item.subscription.id, sub.id);
    assert_eq!(
        item.basis,
        MusicRecordingSubscriptionCompletionBasis::DownloadAccepted
    );
    assert_eq!(item.acceptance.task.state, DownloadTaskState::Awaiting);
    assert!(item.acceptance.task.content_path.is_none());
    assert_eq!(item.acceptance.listing_score, 96);
    assert_eq!(
        item.acceptance.task.accepted_at.as_deref(),
        Some(item.acceptance.accepted_at.as_str())
    );
    assert_eq!(f.requests("/api/v2/torrents/add").await, 1);
    let run = f.runs(&sub).items.remove(0);
    assert_eq!(run.trigger, MusicSubscriptionTrigger::Batch);
    assert_eq!(
        run.submitted_task_ids,
        vec![item.acceptance.task.id.clone()]
    );
    assert_eq!(f.engine.music_acquisitions(1).unwrap().total, 0);
}

#[tokio::test]
async fn candidates_unknown_categories_and_conflicts_cannot_be_auto_consented() {
    let f = Fixture::new().await;
    let sub = f.save(Fixture::config());
    let mut unknown = resource('1', HIRES);
    unknown["categories"] = json!([]);
    let mut video = resource('2', HIRES);
    video["categories"] = json!([{"id":5000}]);
    f.rows(json!([
        unknown,
        video,
        resource('3', "Someone Else - One More Time 夜曲 FLAC 24bit 96kHz"),
        resource('4', "Daft Punk - One More Time 夜曲 Live FLAC 24bit 96kHz")
    ]))
    .await;
    f.engine
        .run_music_recording_subscriptions(true)
        .await
        .unwrap();
    assert_eq!(f.requests("/api/v2/torrents/add").await, 0);
    assert!(f.tasks().is_empty());
    assert_eq!(f.runs(&sub).items[0].considered, 4);
    assert_eq!(f.history().total, 0);
}

#[tokio::test]
async fn upgrades_use_accepted_listing_claims_and_cutoff_not_measured_local_audio() {
    let f = Fixture::new().await;
    let mut config = Fixture::config();
    config.allow_upgrades = true;
    config.upgrade_until_score = Some(100);
    let sub = f.save(config);
    f.rows(json!([resource('1', LOSSY)])).await;
    f.engine
        .run_music_recording_subscriptions(true)
        .await
        .unwrap();
    let current = f.engine.music_recording_subscriptions().unwrap().remove(0);
    assert_eq!(current.best_accepted.unwrap().listing_score, 80);
    assert_eq!(
        f.engine
            .music_recording_subscription_progress(&sub.id)
            .unwrap()
            .state,
        MusicRecordingSubscriptionState::Downloading
    );
    let mut task = f.tasks().remove(0);
    task.state = DownloadTaskState::Completed;
    f.engine.db.put("download_tasks", &task.id, &task).unwrap();
    f.rows(json!([resource('2', LOSSY), resource('3', HIRES)]))
        .await;
    f.engine
        .run_music_recording_subscriptions(true)
        .await
        .unwrap();
    assert_eq!(f.requests("/api/v2/torrents/add").await, 2);
    let current = f.engine.music_recording_subscriptions().unwrap().remove(0);
    assert_eq!(current.best_accepted.unwrap().listing_score, 96);
    for mut task in f.tasks() {
        task.state = DownloadTaskState::Completed;
        f.engine.db.put("download_tasks", &task.id, &task).unwrap();
    }
    f.rows(json!([resource('4', HIRES)])).await;
    f.engine
        .run_music_recording_subscriptions(true)
        .await
        .unwrap();
    assert_eq!(f.requests("/api/v2/torrents/add").await, 2);
    f.rows(json!([resource('5', BEST)])).await;
    f.engine
        .run_music_recording_subscriptions(true)
        .await
        .unwrap();
    assert_eq!(f.requests("/api/v2/torrents/add").await, 3);
    assert_eq!(f.history().items[0].acceptance.listing_score, 100);
    assert!(f.engine.music_recording_subscriptions().unwrap().is_empty());
}

#[tokio::test]
async fn scheduled_searches_obey_interval_and_rss_never_advances_search_clock() {
    let f = Fixture::new().await;
    let mut config = Fixture::config();
    config.interval_minutes = Some(5);
    let sub = f.save(config);
    f.rows(json!([])).await;
    f.engine
        .run_music_recording_subscriptions(false)
        .await
        .unwrap();
    f.engine
        .run_music_recording_subscriptions(false)
        .await
        .unwrap();
    assert_eq!(f.requests("/api/v1/search").await, 1);
    assert_eq!(
        f.runs(&sub).items[0].trigger,
        MusicSubscriptionTrigger::Scheduled
    );
    let mut latest = f.engine.music_recording_subscriptions().unwrap().remove(0);
    latest.last_run = Some((chrono::Utc::now() - chrono::Duration::minutes(6)).to_rfc3339());
    f.engine
        .db
        .put("music_recording_subscriptions", &latest.id, &latest)
        .unwrap();
    f.rows(json!([])).await;
    f.engine
        .run_music_recording_subscriptions(false)
        .await
        .unwrap();
    assert_eq!(f.requests("/api/v1/search").await, 2);
}

#[tokio::test]
async fn rss_requires_authoritative_category_and_selected_feed_and_recovers_without_prowlarr() {
    let f = Fixture::new().await;
    let unknown = f.feed("unknown", '1', "").await;
    let selected = f
        .feed(
            "selected",
            '2',
            "<torznab:attr name=\"category\" value=\"3040\"/>",
        )
        .await;
    let mut config = Fixture::config();
    config.source = SubscriptionSource::Rss;
    config.source_policy.include_prowlarr = false;
    config.source_policy.site_ids = Some(vec![]);
    config.source_policy.rss_feed_ids = Some(vec![unknown.id.clone()]);
    let sub = f.save(config);
    f.engine.run_rss(true).await.unwrap();
    assert_eq!(f.requests("/api/v2/torrents/add").await, 0);
    let mut config = sub.config.clone();
    config.source_policy.rss_feed_ids = Some(vec![selected.id]);
    let sub = f.edit(&sub, config);
    f.engine.run_rss(true).await.unwrap();
    assert_eq!(f.requests("/api/v2/torrents/add").await, 1);
    assert_eq!(f.requests("/api/v1/search").await, 0);
    assert_eq!(f.history().total, 1);
    assert!(f.history().items[0].subscription.last_run.is_none());
    assert_eq!(f.runs(&sub).items[0].trigger, MusicSubscriptionTrigger::Rss);
    let reopened = f.reopen();
    reopened.run_rss(true).await.unwrap();
    assert_eq!(f.requests("/api/v2/torrents/add").await, 1);
}

#[tokio::test]
async fn pause_during_downloader_authentication_blocks_wire_write_and_preserves_failed_attempt() {
    let f = Fixture::new().await;
    let sub = f.save(Fixture::config());
    f.rows(json!([resource('1', HIRES)])).await;
    Mock::given(method("POST"))
        .and(path("/api/v2/auth/login"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_string("Ok.")
                .set_delay(Duration::from_millis(300)),
        )
        .with_priority(1)
        .mount(&f.server)
        .await;
    let job = f
        .engine
        .start_music_recording_subscription_search(&sub.id)
        .unwrap();
    f.wait_requests("/api/v2/auth/login", 1).await;
    let mut config = sub.config.clone();
    config.enabled = false;
    let paused = f.edit(&sub, config);
    assert_eq!(stopped(&f.engine, &job.id).await.state, "cancelled");
    assert_eq!(f.requests("/api/v2/torrents/add").await, 0);
    assert_eq!(f.tasks().len(), 1);
    assert_eq!(f.tasks()[0].state, DownloadTaskState::Failed);
    assert_eq!(f.history().total, 0);
    assert_eq!(
        f.engine
            .music_recording_subscription_progress(&paused.id)
            .unwrap()
            .state,
        MusicRecordingSubscriptionState::Paused
    );
}

#[tokio::test]
async fn cancel_during_search_and_concurrent_start_share_one_reserved_job() {
    let f = Fixture::new().await;
    let sub = f.save(Fixture::config());
    f.delayed_rows(json!([resource('1', HIRES)]), Duration::from_millis(400))
        .await;
    let a = f
        .engine
        .start_music_recording_subscription_search(&sub.id)
        .unwrap();
    let b = f
        .engine
        .start_music_recording_subscription_search(&sub.id)
        .unwrap();
    assert_eq!(a.id, b.id);
    f.wait_requests("/api/v1/search", 1).await;
    f.engine.cancel_job(&a.id).unwrap();
    assert_eq!(stopped(&f.engine, &a.id).await.state, "cancelled");
    assert_eq!(f.requests("/api/v2/torrents/add").await, 0);
    assert_eq!(f.runs(&sub).total, 1);
}

#[tokio::test]
async fn failed_authentication_is_retryable_and_never_establishes_upgrade_baseline() {
    let f = Fixture::new().await;
    let mut config = Fixture::config();
    config.allow_upgrades = true;
    let sub = f.save(config);
    f.rows(json!([resource('1', HIRES)])).await;
    Mock::given(method("POST"))
        .and(path("/api/v2/auth/login"))
        .respond_with(ResponseTemplate::new(403))
        .with_priority(1)
        .up_to_n_times(1)
        .mount(&f.server)
        .await;
    f.engine
        .run_music_recording_subscriptions(true)
        .await
        .unwrap();
    assert!(f.engine.music_recording_subscriptions().unwrap()[0]
        .best_accepted
        .is_none());
    assert_eq!(f.tasks()[0].state, DownloadTaskState::Failed);
    f.rows(json!([resource('1', HIRES)])).await;
    f.engine
        .run_music_recording_subscriptions(true)
        .await
        .unwrap();
    assert_eq!(f.requests("/api/v2/torrents/add").await, 1);
    assert_eq!(f.runs(&sub).total, 2);
    assert_eq!(
        f.engine.music_recording_subscriptions().unwrap()[0]
            .best_accepted
            .as_ref()
            .unwrap()
            .listing_score,
        96
    );
}

#[tokio::test]
async fn uncertain_restart_blocks_duplicate_and_observed_acceptance_completes_once() {
    let f = Fixture::new().await;
    let sub = f.save(Fixture::config());
    f.rows(json!([resource('1', HIRES), resource('2', LOSSY)]))
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v2/torrents/add"))
        .respond_with(ResponseTemplate::new(500))
        .with_priority(1)
        .up_to_n_times(1)
        .mount(&f.server)
        .await;
    f.engine
        .run_music_recording_subscriptions(true)
        .await
        .unwrap();
    assert_eq!(f.tasks()[0].state, DownloadTaskState::Uncertain);
    assert!(f.tasks()[0].accepted_at.is_none());
    assert_eq!(
        f.tasks().len(),
        1,
        "uncertain external writes must not fall through to another resource"
    );
    let reopened = f.reopen();
    reopened
        .run_music_recording_subscriptions(true)
        .await
        .unwrap();
    assert_eq!(f.requests("/api/v2/torrents/add").await, 1);
    assert_eq!(f.history().total, 0);
    Mock::given(method("GET")).and(path("/api/v2/torrents/info")).respond_with(ResponseTemplate::new(200).set_body_json(json!([{"hash":hash('1'),"name":HIRES,"progress":0.2,"state":"downloading","category":"moviepilot","content_path":"/downloads/recordings/track.flac"}]))).mount(&f.server).await;
    reopened.reconcile_downloads().await.unwrap();
    assert_eq!(
        reopened
            .reconcile_music_recording_subscription_completions()
            .unwrap(),
        1
    );
    assert_eq!(
        reopened
            .reconcile_music_recording_subscription_completions()
            .unwrap(),
        0
    );
    assert!(reopened.music_recording_subscriptions().unwrap().is_empty());
    assert_eq!(history(&reopened).items[0].subscription.id, sub.id);
    assert_eq!(f.requests("/api/v2/torrents/add").await, 1);
}

#[tokio::test]
async fn independently_accepted_snapshot_holds_recording_without_completing_new_activation() {
    let f = Fixture::new().await;
    f.rows(json!([resource('1', HIRES)])).await;
    let search = f
        .engine
        .search_recording_resources_with_policy(&f.target.id, None, MusicAudioPolicy::default())
        .await
        .unwrap();
    let release_id = search.candidates[0].release.guid.clone();
    let destination = f
        .engine
        .download_destination(&release_id, None, None)
        .unwrap();
    f.engine
        .submit_recording_resource_reviewed(MusicResourceRequest {
            target_id: f.target.id.clone(),
            release_id,
            directory: None,
            downloader_id: None,
            expected_destination: destination.fingerprint,
            expected_search: search.id,
            allow_candidate: false,
        })
        .await
        .unwrap();
    let snapshot = f
        .engine
        .music_recording_acquisition_target(RECORDING)
        .await
        .unwrap();
    let sub = f
        .engine
        .save_music_recording_subscription(MusicRecordingSubscriptionRequest {
            id: None,
            expected_revision: None,
            target_id: snapshot.id,
            config: Fixture::config(),
        })
        .unwrap();
    let progress = f
        .engine
        .music_recording_subscription_progress(&sub.id)
        .unwrap();
    assert_eq!(progress.state, MusicRecordingSubscriptionState::Downloading);
    assert!(progress.best_accepted.is_none());
    assert_eq!(progress.active_task_ids.len(), 1);
    f.engine
        .run_music_recording_subscriptions(true)
        .await
        .unwrap();
    assert_eq!(f.requests("/api/v1/search").await, 1);
    assert_eq!(f.requests("/api/v2/torrents/add").await, 1);
    assert_eq!(f.history().total, 0);
    let mut completed = f.tasks().remove(0);
    completed.state = DownloadTaskState::Completed;
    f.engine
        .db
        .put("download_tasks", &completed.id, &completed)
        .unwrap();
    f.rows(json!([resource('1', HIRES), resource('2', LOSSY)]))
        .await;
    f.engine
        .run_music_recording_subscriptions(true)
        .await
        .unwrap();
    assert_eq!(f.requests("/api/v2/torrents/add").await, 2);
    assert_eq!(f.tasks().len(), 2);
    assert_eq!(
        f.history().items[0].acceptance.task.info_hash,
        Some(hash('2'))
    );
}

#[tokio::test]
async fn feed_credential_rotation_during_authentication_invalidates_frozen_rss_source() {
    let f = Fixture::new().await;
    let feed = f
        .feed(
            "selected",
            '1',
            "<torznab:attr name=\"category\" value=\"3000\"/>",
        )
        .await;
    let mut config = Fixture::config();
    config.source = SubscriptionSource::Rss;
    config.source_policy.rss_feed_ids = Some(vec![feed.id.clone()]);
    let sub = f.save(config);
    Mock::given(method("POST"))
        .and(path("/api/v2/auth/login"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_string("Ok.")
                .set_delay(Duration::from_millis(300)),
        )
        .with_priority(1)
        .mount(&f.server)
        .await;
    let engine = f.engine.clone();
    let running = tokio::spawn(async move { engine.run_rss(true).await });
    f.wait_requests("/api/v2/auth/login", 1).await;
    f.engine
        .save_rss_feed(
            feed,
            Some(&format!("{}/selected?passkey=rotated", f.server.uri())),
        )
        .unwrap();
    running.await.unwrap().unwrap();
    assert_eq!(f.requests("/api/v2/torrents/add").await, 0);
    assert_eq!(f.tasks()[0].state, DownloadTaskState::Failed);
    assert!(f.tasks()[0].accepted_at.is_none());
    assert_eq!(f.history().total, 0);
    assert_eq!(
        f.runs(&sub).items[0].error_code.as_deref(),
        Some("music_resource_changed")
    );
}

#[tokio::test]
async fn association_run_claim_and_download_task_commit_before_external_add_acknowledgement() {
    let f = Fixture::new().await;
    let sub = f.save(Fixture::config());
    let subscription_id = sub.id.clone();
    let engine = f.engine.clone();
    Mock::given(method("POST"))
        .and(path("/api/v2/torrents/add"))
        .respond_with(move |_: &wiremock::Request| {
            let count = engine
                .db
                .list::<Value>("music_recording_subscription_acquisitions")
                .unwrap()
                .into_iter()
                .filter(|association| {
                    association.get("subscription_id").and_then(Value::as_str)
                        == Some(subscription_id.as_str())
                })
                .filter(|association| {
                    let Some(task_id) = association.get("task_id").and_then(Value::as_str) else {
                        return false;
                    };
                    let Some(run_id) = association.get("run_id").and_then(Value::as_str) else {
                        return false;
                    };
                    let task: DownloadTask =
                        engine.db.get("download_tasks", task_id).unwrap().unwrap();
                    let run: Value = engine
                        .db
                        .get("music_recording_subscription_runs", run_id)
                        .unwrap()
                        .unwrap();
                    task.state == DownloadTaskState::Submitting
                        && task.accepted_at.is_none()
                        && run.get("state").and_then(Value::as_str) == Some("running")
                        && run
                            .get("submitted_task_ids")
                            .and_then(|ids| ids.get(0))
                            .and_then(Value::as_str)
                            == Some(task_id)
                })
                .count();
            assert_eq!(count, 1);
            ResponseTemplate::new(200).set_body_string("Ok.")
        })
        .with_priority(1)
        .mount(&f.server)
        .await;
    f.rows(json!([resource('1', HIRES)])).await;
    f.engine
        .run_music_recording_subscriptions(true)
        .await
        .unwrap();
    assert_eq!(f.history().total, 1);
    assert_eq!(f.requests("/api/v2/torrents/add").await, 1);
}
