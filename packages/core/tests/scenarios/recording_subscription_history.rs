#[path = "../common/history_counts.rs"]
mod history_counts;
use super::fixture::*;
#[path = "../common/event_payload.rs"]
mod event_payload;
use event_payload::payload_for_event;
use history_counts::{collection_len, events_with_prefix};
use moviepilot_core::{
    db::WriteFailure,
    models::{DownloadTaskState, Job, Notification},
    music::{
        recording_subscriptions::*,
        subscriptions::{MusicSubscriptionHistoryRequest, MusicSubscriptionRunState},
    },
};
use serde_json::{json, Value};

fn events(f: &Fixture) -> usize {
    events_with_prefix(&f.engine.db, "music_recording_subscription_completed:")
}
fn notices(f: &Fixture) -> Vec<Notification> {
    f.engine
        .db
        .list::<Notification>("notifications")
        .unwrap()
        .into_iter()
        .filter(|n| n.id.starts_with("music-recording-subscription-completed:"))
        .collect()
}
async fn completed(f: &Fixture) -> MusicRecordingSubscriptionHistory {
    f.save(Fixture::config());
    f.rows(json!([resource('1', HIRES)])).await;
    f.engine
        .run_music_recording_subscriptions(true)
        .await
        .unwrap();
    f.history().items.remove(0)
}

#[tokio::test]
async fn archive_is_atomic_idempotent_sanitized_and_keeps_download_ledger() {
    let f = Fixture::new().await;
    let item = completed(&f).await;
    assert_eq!(events(&f), 1);
    assert_eq!(notices(&f).len(), 1);
    assert_eq!(
        f.engine
            .reconcile_music_recording_subscription_completions()
            .unwrap(),
        0
    );
    let event_id = format!("music_recording_subscription_completed:{}", item.id);
    let body: Value = payload_for_event(&f.engine.db, &event_id);
    assert_eq!(body["subscription"]["kind"], "music_recording");
    assert_eq!(body["completion"]["basis"], "download_accepted");
    assert_eq!(body["completion"]["listing_score"], 96);
    let password = f.credential("qbittorrent_password");
    for secret in [
        "private-indexer",
        password.as_str(),
        "private-link-key",
        "private-guid",
        "/downloads/",
        "127.0.0.1",
        "album",
        "verified_tracks",
    ] {
        assert!(
            !body.to_string().contains(secret),
            "payload exposed credential material"
        );
    }
    assert_eq!(f.tasks().len(), 1);
    assert_eq!(f.engine.music_recording_acquisitions(1).unwrap().total, 1);
    let reopened = f.reopen();
    assert_eq!(
        reopened
            .reconcile_music_recording_subscription_completions()
            .unwrap(),
        0
    );
    assert_eq!(history(&reopened).total, 1);
    assert_eq!(events(&f), 1);
    assert_eq!(notices(&f).len(), 1);
}

#[tokio::test]
async fn event_failure_rolls_back_archive_and_recovery_completes_without_resubmitting() {
    let f = Fixture::new().await;
    let sub = f.save(Fixture::config());
    f.engine.db.inject_failure(Some(WriteFailure {
        reject_put: Some(("notifications".into(), None)),
        ..Default::default()
    }));
    f.rows(json!([resource('1', HIRES)])).await;
    let error = f
        .engine
        .run_music_recording_subscriptions(true)
        .await
        .unwrap_err();
    assert_eq!(error.code, "database");
    assert_eq!(f.history().total, 0);
    assert_eq!(events(&f), 0);
    assert!(notices(&f).is_empty());
    assert_eq!(f.engine.music_recording_subscriptions().unwrap().len(), 1);
    assert!(f.tasks()[0].accepted_at.is_some());
    assert_eq!(f.requests("/api/v2/torrents/add").await, 1);
    let mut run = f.runs(&sub).items.remove(0);
    run.state = MusicSubscriptionRunState::Running;
    run.finished_at = None;
    f.engine
        .db
        .put("music_recording_subscription_runs", &run.id, &run)
        .unwrap();
    let mut job: Job = f.engine.db.get("jobs", &run.id).unwrap().unwrap();
    job.state = "running".into();
    f.engine.db.put("jobs", &job.id, &job).unwrap();
    f.engine.db.inject_failure(None);
    let reopened = f.reopen();
    assert_eq!(
        reopened
            .music_recording_subscription_runs(Some(&sub.id), 1)
            .unwrap()
            .items[0]
            .state,
        MusicSubscriptionRunState::Interrupted
    );
    assert_eq!(
        reopened
            .reconcile_music_recording_subscription_completions()
            .unwrap(),
        1
    );
    assert_eq!(f.requests("/api/v2/torrents/add").await, 1);
    assert_eq!(events(&f), 1);
    assert_eq!(notices(&f).len(), 1);
}

#[tokio::test]
async fn restore_is_paused_with_fresh_activation_and_old_acceptance_cannot_complete_it() {
    let f = Fixture::new().await;
    let item = completed(&f).await;
    let restored = f
        .engine
        .restore_music_recording_subscription_history(&item.id, &item.revision, true)
        .unwrap();
    assert!(!restored.config.enabled);
    assert_ne!(restored.activation, item.subscription.activation);
    assert!(restored.best_accepted.is_none());
    assert!(restored.last_run.is_none());
    assert_eq!(
        f.engine
            .reconcile_music_recording_subscription_completions()
            .unwrap(),
        0
    );
    let mut config = restored.config.clone();
    config.enabled = true;
    let enabled = f.edit(&restored, config);
    assert_eq!(enabled.activation, restored.activation);
    assert_eq!(
        f.engine
            .music_recording_subscription_progress(&enabled.id)
            .unwrap()
            .state,
        MusicRecordingSubscriptionState::Downloading
    );
    assert_eq!(
        f.engine
            .reconcile_music_recording_subscription_completions()
            .unwrap(),
        0
    );
    assert_eq!(f.history().total, 1);
    let mut old = f.tasks().remove(0);
    old.state = DownloadTaskState::Completed;
    f.engine.db.put("download_tasks", &old.id, &old).unwrap();
    assert_eq!(
        f.engine
            .music_recording_subscription_progress(&enabled.id)
            .unwrap()
            .state,
        MusicRecordingSubscriptionState::Searching
    );
    f.rows(json!([resource('2', HIRES)])).await;
    f.engine
        .run_music_recording_subscriptions(true)
        .await
        .unwrap();
    assert_eq!(f.history().total, 2);
    assert_eq!(f.requests("/api/v2/torrents/add").await, 2);
    let original = f
        .history()
        .items
        .into_iter()
        .find(|record| record.id == item.id)
        .unwrap();
    assert!(original.restored_at.is_some());
    let again = f
        .engine
        .restore_music_recording_subscription_history(&original.id, &original.revision, true)
        .unwrap();
    assert!(!again.config.enabled);
    assert_ne!(again.activation, enabled.activation);
    assert!(again.best_accepted.is_none());
    assert_eq!(
        f.engine
            .reconcile_music_recording_subscription_completions()
            .unwrap(),
        0
    );
}

#[tokio::test]
async fn confirmation_revision_and_conflicts_protect_restoration_and_archive_deletion() {
    let f = Fixture::new().await;
    let item = completed(&f).await;
    assert_eq!(
        f.engine
            .restore_music_recording_subscription_history(&item.id, &item.revision, false)
            .unwrap_err()
            .code,
        "music_recording_subscription_history_confirmation"
    );
    assert_eq!(
        f.engine
            .delete_music_recording_subscription_history(&item.id, &item.revision, false)
            .unwrap_err()
            .code,
        "music_recording_subscription_history_confirmation"
    );
    assert_eq!(
        f.engine
            .restore_music_recording_subscription_history(&item.id, "outdated", true)
            .unwrap_err()
            .code,
        "music_recording_subscription_history_changed"
    );
    let restored = f
        .engine
        .restore_music_recording_subscription_history(&item.id, &item.revision, true)
        .unwrap();
    assert_eq!(
        f.engine
            .delete_music_recording_subscription_history(&item.id, &item.revision, true)
            .unwrap_err()
            .code,
        "music_recording_subscription_history_changed"
    );
    let current = f.history().items.remove(0);
    assert_eq!(
        f.engine
            .restore_music_recording_subscription_history(&current.id, &current.revision, true)
            .unwrap_err()
            .code,
        "music_recording_subscription_restore_conflict"
    );
    f.engine
        .delete_music_recording_subscription_history(&current.id, &current.revision, true)
        .unwrap();
    assert_eq!(f.history().total, 0);
    assert_eq!(f.tasks().len(), 1);
    assert_eq!(f.engine.music_recording_acquisitions(1).unwrap().total, 1);
    assert_eq!(events(&f), 1);
    assert_eq!(
        f.engine.music_recording_subscriptions().unwrap()[0].id,
        restored.id
    );
}

#[tokio::test]
async fn policy_edit_can_complete_with_a_lower_scoring_currently_accepted_format() {
    let f = Fixture::new().await;
    let mut config = Fixture::config();
    config.allow_upgrades = true;
    config.upgrade_until_score = Some(100);
    let sub = f.save(config);
    f.rows(json!([resource('1', HIRES)])).await;
    f.engine
        .run_music_recording_subscriptions(true)
        .await
        .unwrap();
    let mut task = f.tasks().remove(0);
    task.state = DownloadTaskState::Completed;
    f.engine.db.put("download_tasks", &task.id, &task).unwrap();
    let mut config = sub.config.clone();
    config.allow_upgrades = false;
    config.audio_policy.format_pattern = Some("^mp3$".into());
    let edited = f.edit(&sub, config);
    assert_eq!(edited.activation, sub.activation);
    let progress = f
        .engine
        .music_recording_subscription_progress(&sub.id)
        .unwrap();
    assert!(progress.best_accepted.is_none());
    assert_eq!(progress.state, MusicRecordingSubscriptionState::Searching);
    f.rows(json!([resource('2', LOSSY)])).await;
    f.engine
        .run_music_recording_subscriptions(true)
        .await
        .unwrap();
    assert_eq!(f.history().total, 1);
    assert_eq!(f.history().items[0].acceptance.listing_score, 80);
    assert_eq!(
        f.history().items[0]
            .acceptance
            .review
            .candidate
            .audio
            .codecs,
        vec!["mp3"]
    );
}

#[tokio::test]
async fn history_search_is_paged_bounded_and_does_not_query_active_subscriptions() {
    let f = Fixture::new().await;
    let item = completed(&f).await;
    for index in 0..30 {
        let mut record = item.clone();
        record.id = format!("history-{index:02}");
        record.subscription.target.recording.title = format!("夜曲 {index}");
        f.engine
            .db
            .put("music_recording_subscription_history", &record.id, &record)
            .unwrap();
    }
    let first = f
        .engine
        .music_recording_subscription_history(&MusicSubscriptionHistoryRequest {
            page: 1,
            query: "夜曲".into(),
        })
        .unwrap();
    assert_eq!(first.total, 31);
    assert_eq!(first.items.len(), 30);
    assert_eq!(first.pages, 2);
    let second = f
        .engine
        .music_recording_subscription_history(&MusicSubscriptionHistoryRequest {
            page: 2,
            query: "夜曲".into(),
        })
        .unwrap();
    assert_eq!(second.items.len(), 1);
    for request in [
        MusicSubscriptionHistoryRequest {
            page: 0,
            query: String::new(),
        },
        MusicSubscriptionHistoryRequest {
            page: 1,
            query: "x".repeat(161),
        },
        MusicSubscriptionHistoryRequest {
            page: 1,
            query: "bad\nquery".into(),
        },
    ] {
        assert_eq!(
            f.engine
                .music_recording_subscription_history(&request)
                .unwrap_err()
                .code,
            "music_recording_subscription_history_query"
        );
    }
    assert_eq!(
        collection_len(&f.engine.db, "music_recording_subscriptions"),
        0
    );
}

#[tokio::test]
async fn restored_recording_skips_old_higher_ranked_claim_before_submitting_fresh_resource() {
    let f = Fixture::new().await;
    let item = completed(&f).await;
    let mut old = f.tasks().remove(0);
    old.state = DownloadTaskState::Completed;
    f.engine.db.put("download_tasks", &old.id, &old).unwrap();
    let restored = f
        .engine
        .restore_music_recording_subscription_history(&item.id, &item.revision, true)
        .unwrap();
    let mut config = restored.config.clone();
    config.enabled = true;
    let enabled = f.edit(&restored, config);
    // The old higher-quality listing still heads the real provider response.
    f.rows(json!([resource('1', HIRES), resource('2', LOSSY)]))
        .await;
    f.engine
        .run_music_recording_subscriptions(true)
        .await
        .unwrap();
    assert!(f.engine.music_recording_subscriptions().unwrap().is_empty());
    assert_eq!(f.requests("/api/v2/torrents/add").await, 2);
    assert_eq!(
        f.tasks().len(),
        2,
        "skipped claims must not create failed attempts"
    );
    let latest = f
        .history()
        .items
        .into_iter()
        .find(|record| record.subscription.activation == enabled.activation)
        .unwrap();
    assert_eq!(latest.acceptance.listing_score, 80);
    assert_eq!(latest.acceptance.task.info_hash, Some(hash('2')));
    let run = f.runs(&enabled).items.remove(0);
    assert_eq!(run.considered, 2);
    assert_eq!(run.submitted_task_ids, vec![latest.acceptance.task.id]);
}

#[tokio::test]
async fn observed_torrent_hash_skips_a_completed_resource_under_a_different_listing_identity() {
    use sha2::{Digest, Sha256};
    use wiremock::{
        matchers::{method, path},
        Mock, ResponseTemplate,
    };
    let f = Fixture::new().await;
    f.save(Fixture::config());
    // The first listing has no magnet/claimed hash. qBittorrent learns its
    // torrent identity later and independently associates it by our saved tag.
    let mut unknown = resource('1', HIRES);
    unknown["downloadUrl"] = json!(format!("{}/private-download.torrent", f.server.uri()));
    f.rows(json!([unknown])).await;
    f.engine
        .run_music_recording_subscriptions(true)
        .await
        .unwrap();
    let item = f.history().items.remove(0);
    let original = f.tasks().remove(0);
    assert!(original.info_hash.is_none());
    Mock::given(method("GET")).and(path("/api/v2/torrents/info"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([{
            "hash":hash('1'),"name":HIRES,"progress":1.0,"state":"uploading","category":"moviepilot",
            "tags":original.reference,"content_path":"/downloads/recordings/track.flac"
        }]))).mount(&f.server).await;
    f.engine.reconcile_downloads().await.unwrap();
    let observed = f.tasks().remove(0);
    assert_eq!(observed.state, DownloadTaskState::Completed);
    assert_eq!(observed.torrent_hash, Some(hash('1')));
    let new_public_id = hex::encode(Sha256::digest(format!("btih:{}", hash('1')).as_bytes()));
    assert_ne!(new_public_id, original.release_id);
    assert!(
        !f.engine
            .db
            .has_claim(&format!("download:{new_public_id}"))
            .unwrap(),
        "this resource must be skipped by learned torrent identity"
    );
    let restored = f
        .engine
        .restore_music_recording_subscription_history(&item.id, &item.revision, true)
        .unwrap();
    let mut config = restored.config.clone();
    config.enabled = true;
    let enabled = f.edit(&restored, config);
    f.rows(json!([resource('1', HIRES), resource('2', LOSSY)]))
        .await;
    f.engine
        .run_music_recording_subscriptions(true)
        .await
        .unwrap();
    assert_eq!(f.requests("/api/v2/torrents/add").await, 2);
    assert_eq!(f.tasks().len(), 2);
    let latest = f
        .history()
        .items
        .into_iter()
        .find(|record| record.subscription.activation == enabled.activation)
        .unwrap();
    assert_eq!(latest.acceptance.task.info_hash, Some(hash('2')));
    assert_eq!(latest.acceptance.listing_score, 80);
}
