//! Completion processing contracts use observed downloader state and real audio;
//! a selected resource title alone must never authorize an album publication.
#[path = "common/music_processing.rs"]
mod fixture;
#[path = "scenarios/music_subscription_history.rs"]
mod history;
use fixture::*;
use moviepilot_core::music::{
    organization::{MusicOrganizationState, MusicTransferMethod},
    processing::{MusicProcessingPhase, MusicProcessingState},
    recognition::MusicRecognitionSource,
    subscriptions::{MusicSubscriptionConfig, MusicSubscriptionRequest, MusicSubscriptionState},
    tagging::{MusicTagPolicy, MusicTaggingCoverSource, MusicTaggingState},
};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};
use wiremock::{
    matchers::{method, path},
    Mock, ResponseTemplate,
};

#[tokio::test]
async fn default_off_and_video_opt_in_never_authorize_music_publication() {
    let f = Fixture::new(2, 2).await;
    let task = f.completed(&f.source).await;
    assert!(!f.engine.music_processing_policy().unwrap().policy.enabled);
    for video_enabled in [false, true] {
        let mut settings = f.engine.settings().unwrap();
        settings.postprocessing.enabled = video_enabled;
        f.engine.save_settings(settings).unwrap();
        f.engine.schedule_postprocessing().unwrap();
        assert_eq!(f.engine.music_processing_tasks(1).unwrap().total, 0);
        assert!(f.engine.postprocess_tasks().unwrap().is_empty());
        assert!(f.download(&task).organized_at.is_none());
        assert_eq!(fs::read_dir(&f.destination).unwrap().count(), 0);
        assert!(
            !f.engine
                .music_album_coverage(&f.target.id)
                .unwrap()
                .complete
        );
    }
    f.unchanged_sources();
    assert_eq!(f.requests("/Library/Refresh").await, 0);
}

#[tokio::test]
async fn exact_album_is_independently_recognized_published_tagged_refreshed_and_completed_once() {
    let mut f = Fixture::new(2, 2).await;
    let subscription = f
        .engine
        .save_music_subscription(MusicSubscriptionRequest {
            id: None,
            expected_revision: None,
            target_id: f.target.id.clone(),
            config: MusicSubscriptionConfig {
                enabled: true,
                ..Default::default()
            },
        })
        .unwrap();
    let id = f.completed(&f.source).await;
    assert_eq!(
        f.engine
            .music_album_coverage(&f.target.id)
            .unwrap()
            .present_tracks,
        0
    );
    f.enable(MusicTagPolicy::MissingOnly);
    let done = f.process(&id).await;
    assert_eq!(
        done.state,
        MusicProcessingState::Completed,
        "{:?}",
        done.error_code
    );
    assert_eq!(done.phase, MusicProcessingPhase::Complete);
    assert_eq!(done.destination_ids.len(), 2);
    assert!(done.scan_job_id.is_some() && done.recognition_run_id.is_some());
    let organization = f
        .engine
        .music_organization_plan(done.organization_plan_id.as_ref().unwrap())
        .unwrap();
    assert_eq!(organization.state, MusicOrganizationState::Completed);
    assert!(organization
        .entries
        .iter()
        .all(|entry| entry.method == Some(MusicTransferMethod::Hardlink)));
    assert!(organization
        .entries
        .iter()
        .all(|entry| { entry.binding.candidate.source == MusicRecognitionSource::Automatic }));
    assert_eq!(done.tagging_plan_ids.len(), 1);
    let tags = f
        .engine
        .music_tagging_plan(&done.tagging_plan_ids[0])
        .unwrap();
    assert_eq!(tags.state, MusicTaggingState::Completed);
    assert!(tags.entries.iter().any(|entry| entry.requires_write));
    for (index, title) in TITLES.into_iter().enumerate() {
        let bytes = fs::read(f.destination.join(format!("{title}.flac"))).unwrap();
        assert_eq!(flac_payload(&bytes), flac_payload(&f.originals[index].1));
        assert_ne!(bytes, f.originals[index].1);
        assert!(bytes
            .windows(b"CUSTOM_PRESERVE=source-owned-comment".len())
            .any(|window| window == b"CUSTOM_PRESERVE=source-owned-comment"));
    }
    f.unchanged_sources();
    assert!(f.download(&id).organized_at.is_some());
    assert!(f.download(&id).library_item_ids.is_empty());
    let coverage = f.engine.music_album_coverage(&f.target.id).unwrap();
    assert!(coverage.complete && coverage.catalog_complete);
    assert_eq!(coverage.present_tracks, 2);
    let progress = f
        .engine
        .music_subscription_progress()
        .unwrap()
        .into_iter()
        .find(|progress| progress.subscription_id == subscription.id)
        .unwrap();
    assert_eq!(progress.state, MusicSubscriptionState::Complete);
    let receipt_count = f
        .engine
        .db
        .list::<Value>("music_organization_destinations")
        .unwrap()
        .len();
    f.reopen();
    for _ in 0..3 {
        f.engine.schedule_postprocessing().unwrap();
    }
    assert_eq!(f.engine.music_processing_tasks(1).unwrap().total, 1);
    assert_eq!(
        f.engine
            .music_processing_task(&id)
            .unwrap()
            .organization_plan_id,
        done.organization_plan_id
    );
    assert_eq!(
        f.engine
            .db
            .list::<Value>("music_organization_destinations")
            .unwrap()
            .len(),
        receipt_count
    );
    assert_eq!(f.requests("/api/v2/torrents/add").await, 1);
    assert_eq!(f.requests("/Library/Refresh").await, 1);
    f.unchanged_sources();
}

#[tokio::test]
async fn single_file_download_publishes_only_that_file_and_skips_optional_tags() {
    let f = Fixture::new(1, 1).await;
    fs::write(f.source.join("unrelated.flac"), audio(1, FOREIGN)).unwrap();
    let selected = &f.originals[0].0;
    let id = f.completed(selected).await;
    f.enable(MusicTagPolicy::Skip);
    let done = f.process(&id).await;
    assert_eq!(
        done.state,
        MusicProcessingState::Completed,
        "{:?}",
        done.error_code
    );
    assert_eq!(done.destination_ids.len(), 1);
    assert!(done.tagging_plan_ids.is_empty());
    let inventory = f.engine.music_library(1).unwrap();
    assert_eq!(inventory.total, 1);
    assert_eq!(
        Path::new(&inventory.files[0].path),
        fs::canonicalize(selected).unwrap()
    );
    assert_eq!(inventory.last_scan.unwrap().visited, 1);
    assert_eq!(
        fs::read(f.destination.join("One.flac")).unwrap(),
        f.originals[0].1
    );
    assert!(!f.destination.join("Two.flac").exists());
    f.unchanged_sources();
}

#[tokio::test]
async fn conflicting_identity_missing_extra_or_unreadable_audio_requires_review_without_publication(
) {
    for scenario in ["identity", "missing", "extra", "catalog", "unreadable"] {
        let f = Fixture::new(2, if scenario == "catalog" { 3 } else { 2 }).await;
        match scenario {
            "identity" => {
                fs::write(&f.originals[0].0, audio(0, FOREIGN)).unwrap();
            }
            "missing" => {
                fs::remove_file(&f.originals[1].0).unwrap();
            }
            "extra" => {
                fs::write(f.source.join("extra.flac"), audio(0, EDITION)).unwrap();
            }
            "unreadable" => {
                fs::write(&f.originals[0].0, b"not audio").unwrap();
            }
            _ => (),
        }
        let before: Vec<_> = fs::read_dir(&f.source)
            .unwrap()
            .map(|entry| {
                let path = entry.unwrap().path();
                let bytes = fs::read(&path).unwrap();
                (path, bytes)
            })
            .collect();
        let id = f.completed(&f.source).await;
        f.enable(MusicTagPolicy::Overwrite);
        let held = f.process(&id).await;
        assert_eq!(
            held.state,
            MusicProcessingState::Review,
            "{scenario}: {:?}",
            held.error_code
        );
        assert!(held.error_code.is_some(), "{scenario}");
        assert!(held.destination_ids.is_empty(), "{scenario}");
        assert_eq!(
            fs::read_dir(&f.destination).unwrap().count(),
            0,
            "{scenario}"
        );
        assert!(f.download(&id).organized_at.is_none(), "{scenario}");
        assert!(
            !f.engine
                .music_album_coverage(&f.target.id)
                .unwrap()
                .complete,
            "{scenario}"
        );
        for (path, bytes) in before {
            assert_eq!(fs::read(path).unwrap(), bytes, "{scenario}");
        }
        assert_eq!(f.requests("/Library/Refresh").await, 0, "{scenario}");
    }
}

#[tokio::test]
async fn filename_collision_preserves_existing_file_and_rebuild_requires_current_explicit_confirmation(
) {
    let f = Fixture::new(2, 2).await;
    let collision = f.destination.join("One.flac");
    fs::write(&collision, b"existing library file").unwrap();
    let id = f.completed(&f.source).await;
    f.enable(MusicTagPolicy::Skip);
    let held = f.process(&id).await;
    assert_eq!(held.state, MusicProcessingState::Review);
    assert_eq!(
        held.error_code.as_deref(),
        Some("music_organization_collision")
    );
    assert_eq!(fs::read(&collision).unwrap(), b"existing library file");
    assert!(held.destination_ids.is_empty());
    assert_eq!(
        f.engine
            .retry_music_processing(&id, &held.revision, false, true)
            .unwrap_err()
            .code,
        "music_processing_confirmation"
    );
    let mut stale = held.clone();
    stale.revision = "stale".into();
    assert_eq!(
        f.retry(&stale, true).await.unwrap_err().code,
        "music_processing_revision"
    );
    fs::remove_file(collision).unwrap();
    f.retry(&held, true).await.unwrap();
    let done = f.process(&id).await;
    assert_eq!(
        done.state,
        MusicProcessingState::Completed,
        "{:?}",
        done.error_code
    );
    assert_ne!(done.organization_plan_id, held.organization_plan_id);
    f.unchanged_sources();
}

#[tokio::test]
async fn inaccessible_mapping_and_unapproved_source_are_saved_as_actionable_holds() {
    for missing_mapping in [true, false] {
        let f = Fixture::new(2, 2).await;
        let id = f.completed(&f.source).await;
        f.enable(MusicTagPolicy::Skip);
        if missing_mapping {
            let mut settings = f.engine.settings().unwrap();
            settings.path_mappings.clear();
            f.engine.save_settings(settings).unwrap();
        } else {
            let unrelated = f.root.path().join("unapproved");
            fs::create_dir(&unrelated).unwrap();
            let current = f.engine.music_processing_policy().unwrap();
            let mut policy = current.policy;
            policy.source_roots = vec![unrelated.to_string_lossy().into_owned()];
            f.engine
                .save_music_processing_policy(policy, &current.revision)
                .unwrap();
        }
        let held = f.process(&id).await;
        assert_eq!(held.state, MusicProcessingState::Review);
        assert_eq!(
            held.error_code.as_deref(),
            Some(if missing_mapping {
                "path_mapping"
            } else {
                "music_processing_scope"
            })
        );
        assert!(held.scan_job_id.is_none());
        assert_eq!(f.engine.music_library(1).unwrap().total, 0);
        assert_eq!(fs::read_dir(&f.destination).unwrap().count(), 0);
        assert!(f.download(&id).organized_at.is_none());
        f.engine.skip_music_processing(&id, &held.revision).unwrap();
        f.engine.schedule_postprocessing().unwrap();
        assert_eq!(
            f.engine.music_processing_task(&id).unwrap().state,
            MusicProcessingState::Skipped
        );
        f.unchanged_sources();
    }
}

#[tokio::test]
async fn refresh_failure_and_restart_preserve_journals_for_confirmed_resume_and_forbid_rebuild() {
    let mut f = Fixture::new(2, 2).await;
    Mock::given(method("POST"))
        .and(path("/Library/Refresh"))
        .respond_with(ResponseTemplate::new(403))
        .with_priority(1)
        .up_to_n_times(1)
        .mount(&f.server)
        .await;
    let id = f.completed(&f.source).await;
    f.enable(MusicTagPolicy::MissingOnly);
    let held = f.process(&id).await;
    assert_eq!(held.state, MusicProcessingState::Review);
    assert_eq!(held.phase, MusicProcessingPhase::Refresh);
    assert_eq!(held.destination_ids.len(), 2);
    assert!(f.download(&id).organized_at.is_none());
    assert_eq!(
        f.retry(&held, true).await.unwrap_err().code,
        "music_processing_partial"
    );
    let publications = f
        .engine
        .db
        .list::<Value>("music_organization_destinations")
        .unwrap();
    let destination_bytes: Vec<_> = TITLES
        .into_iter()
        .map(|title| fs::read(f.destination.join(format!("{title}.flac"))).unwrap())
        .collect();
    // Reconstruct the durable boundary after publication but before the parent
    // terminal receipt, as a killed desktop process would leave it on disk.
    let mut interrupted: Value = f
        .engine
        .db
        .get("music_processing_tasks", &id)
        .unwrap()
        .unwrap();
    interrupted["task"]["state"] = json!("running");
    f.engine
        .db
        .put("music_processing_tasks", &id, &interrupted)
        .unwrap();
    f.reopen();
    let recovered = f.engine.music_processing_task(&id).unwrap();
    assert_eq!(recovered.state, MusicProcessingState::Review);
    assert_eq!(
        recovered.error_code.as_deref(),
        Some("music_processing_interrupted")
    );
    f.engine.schedule_postprocessing().unwrap();
    assert_eq!(f.requests("/Library/Refresh").await, 1);
    assert_eq!(
        f.engine
            .retry_music_processing(&id, &recovered.revision, false, false)
            .unwrap_err()
            .code,
        "music_processing_confirmation"
    );
    assert_eq!(
        f.retry(&recovered, true).await.unwrap_err().code,
        "music_processing_partial"
    );
    f.retry(&recovered, false).await.unwrap();
    let done = f.process(&id).await;
    assert_eq!(
        done.state,
        MusicProcessingState::Completed,
        "{:?}",
        done.error_code
    );
    assert_eq!(done.organization_plan_id, held.organization_plan_id);
    assert_eq!(done.tagging_plan_ids, held.tagging_plan_ids);
    assert_eq!(
        f.engine
            .db
            .list::<Value>("music_organization_destinations")
            .unwrap(),
        publications
    );
    for (title, bytes) in TITLES.into_iter().zip(destination_bytes) {
        assert_eq!(
            fs::read(f.destination.join(format!("{title}.flac"))).unwrap(),
            bytes
        );
    }
    f.unchanged_sources();
    assert_eq!(f.requests("/Library/Refresh").await, 2);
}

#[tokio::test]
async fn disabling_policy_cancels_active_refresh_and_never_automatically_replays_publications() {
    let f = Fixture::new(2, 2).await;
    Mock::given(method("POST"))
        .and(path("/Library/Refresh"))
        .respond_with(ResponseTemplate::new(204).set_delay(Duration::from_secs(5)))
        .with_priority(1)
        .mount(&f.server)
        .await;
    let id = f.completed(&f.source).await;
    f.enable(MusicTagPolicy::Skip);
    f.engine.schedule_postprocessing().unwrap();
    tokio::time::timeout(Duration::from_secs(90), async {
        while f.requests("/Library/Refresh").await == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("refresh phase never started");
    let current = f.engine.music_processing_policy().unwrap();
    let mut disabled = current.policy;
    disabled.enabled = false;
    f.engine
        .save_music_processing_policy(disabled, &current.revision)
        .unwrap();
    let held = f.process(&id).await;
    assert_eq!(held.state, MusicProcessingState::Review);
    assert!(matches!(
        held.error_code.as_deref(),
        Some("cancelled" | "music_processing_disabled" | "music_processing_changed")
    ));
    assert!(f.download(&id).organized_at.is_none());
    let receipts = f
        .engine
        .db
        .list::<Value>("music_organization_destinations")
        .unwrap();
    assert_eq!(receipts.len(), 2);
    assert_eq!(
        f.retry(&held, false).await.unwrap_err().code,
        "music_processing_disabled"
    );
    for _ in 0..3 {
        f.engine.schedule_postprocessing().unwrap();
    }
    assert_eq!(
        f.engine
            .db
            .list::<Value>("music_organization_destinations")
            .unwrap(),
        receipts
    );
    assert_eq!(f.requests("/Library/Refresh").await, 1);
    f.unchanged_sources();
}

#[tokio::test]
async fn interrupted_linked_tag_replacement_resumes_its_owned_journal_and_rejects_an_unrelated_plan(
) {
    for unrelated in [false, true] {
        let mut f = Fixture::new(2, 2).await;
        Mock::given(method("POST"))
            .and(path("/Library/Refresh"))
            .respond_with(ResponseTemplate::new(403))
            .with_priority(1)
            .up_to_n_times(1)
            .mount(&f.server)
            .await;
        let id = f.completed(&f.source).await;
        f.enable(MusicTagPolicy::MissingOnly);
        let held = f.process(&id).await;
        assert_eq!(held.state, MusicProcessingState::Review);
        assert_eq!(held.phase, MusicProcessingPhase::Refresh);
        assert_eq!(held.tagging_plan_ids.len(), 1);
        let linked_id = &held.tagging_plan_ids[0];
        let linked = f.engine.music_tagging_plan(linked_id).unwrap();
        assert_eq!(linked.state, MusicTaggingState::Completed);
        let first = &linked.entries[0];
        assert!(first.requires_write);
        let destination = PathBuf::from(&first.path);
        let published_bytes = fs::read(&destination).unwrap();
        let publications = f
            .engine
            .db
            .list::<Value>("music_organization_destinations")
            .unwrap();
        // A genuine manual preview over one destination is unrelated to this
        // parent's two-destination chunk. It must not relax any artifact proof.
        let unrelated_plan = if unrelated {
            Some(
                f.engine
                    .preview_music_tagging(
                        vec![first.destination_id.clone()],
                        MusicTagPolicy::MissingOnly,
                        MusicTagPolicy::Skip,
                        MusicTaggingCoverSource::Local,
                        None,
                    )
                    .await
                    .unwrap(),
            )
        } else {
            None
        };
        let mut tagging: Value = f
            .engine
            .db
            .get("music_tagging_plans", linked_id)
            .unwrap()
            .unwrap();
        let directory = PathBuf::from(
            tagging["items"][0]["replacement"]["directory"]
                .as_str()
                .unwrap(),
        );
        assert!(directory.join("owner").is_file());
        assert!(directory.join("original").is_file());
        // Recreate the real filesystem/SQLite gap after the original was
        // backed up and before the new payload's exclusive publication. All
        // ownership tokens, identities, digests and receipts came from the
        // actual completed journal; no destination proof is manufactured.
        fs::rename(&destination, directory.join("payload")).unwrap();
        f.engine
            .db
            .delete("music_tagging_artifacts", &first.destination_id)
            .unwrap();
        tagging["items"][0]["replacement"]["phase"] = json!("BackedUp");
        tagging["plan"]["state"] = json!("running");
        tagging["plan"]["can_execute"] = json!(true);
        tagging["plan"]["entries"][0]["state"] = json!("replacing");
        tagging["plan"]["entries"][0]["generation"] = json!(first.destination_id);
        f.engine
            .db
            .put("music_tagging_plans", linked_id, &tagging)
            .unwrap();
        let mut parent: Value = f
            .engine
            .db
            .get("music_processing_tasks", &id)
            .unwrap()
            .unwrap();
        parent["task"]["state"] = json!("running");
        parent["task"]["phase"] = json!("tags");
        if let Some(unrelated) = &unrelated_plan {
            parent["task"]["tagging_plan_ids"] = json!([unrelated.id]);
        }
        f.engine
            .db
            .put("music_processing_tasks", &id, &parent)
            .unwrap();
        f.reopen();
        let recovered = f.engine.music_processing_task(&id).unwrap();
        assert_eq!(recovered.state, MusicProcessingState::Review);
        assert_eq!(recovered.phase, MusicProcessingPhase::Tags);
        assert!(!destination.exists());
        assert_eq!(
            f.engine.music_tagging_plan(linked_id).unwrap().state,
            MusicTaggingState::ReviewRequired
        );
        assert_eq!(
            f.retry(&recovered, true).await.unwrap_err().code,
            "music_processing_partial"
        );
        f.retry(&recovered, false).await.unwrap();
        let result = f.process(&id).await;
        if let Some(unrelated) = &unrelated_plan {
            assert_eq!(result.state, MusicProcessingState::Review);
            assert_eq!(
                result.error_code.as_deref(),
                Some("music_processing_changed")
            );
            assert!(!destination.exists());
            assert_eq!(
                fs::read(directory.join("payload")).unwrap(),
                published_bytes
            );
            assert_eq!(
                f.engine.music_tagging_plan(&unrelated.id).unwrap().state,
                MusicTaggingState::Preview
            );
            assert!(f.download(&id).organized_at.is_none());
            assert_eq!(f.requests("/Library/Refresh").await, 1);
        } else {
            assert_eq!(
                result.state,
                MusicProcessingState::Completed,
                "{:?}",
                result.error_code
            );
            assert_eq!(result.tagging_plan_ids, held.tagging_plan_ids);
            assert_eq!(result.organization_plan_id, held.organization_plan_id);
            assert_eq!(fs::read(&destination).unwrap(), published_bytes);
            assert_eq!(
                f.engine.music_tagging_plan(linked_id).unwrap().state,
                MusicTaggingState::Completed
            );
            assert!(
                f.engine
                    .music_album_coverage(&f.target.id)
                    .unwrap()
                    .complete
            );
            assert!(f.download(&id).organized_at.is_some());
            assert_eq!(f.requests("/Library/Refresh").await, 2);
        }
        assert_eq!(
            f.engine
                .db
                .list::<Value>("music_organization_destinations")
                .unwrap(),
            publications
        );
        f.unchanged_sources();
    }
}

#[tokio::test]
async fn source_root_order_is_a_set_and_reordering_does_not_change_policy_revision() {
    let f = Fixture::new(1, 1).await;
    let other = f.root.path().join("other-downloads");
    fs::create_dir(&other).unwrap();
    f.enable(MusicTagPolicy::Skip);
    let current = f.engine.music_processing_policy().unwrap();
    let mut policy = current.policy;
    policy
        .source_roots
        .push(other.to_string_lossy().into_owned());
    let first = f
        .engine
        .save_music_processing_policy(policy, &current.revision)
        .unwrap();
    let mut reordered = first.policy.clone();
    reordered.source_roots.reverse();
    let unchanged = f
        .engine
        .save_music_processing_policy(reordered, &first.revision)
        .unwrap();
    assert_eq!(unchanged.revision, first.revision);
    assert_eq!(unchanged.updated_at, first.updated_at);
    assert_eq!(unchanged.policy, first.policy);
    let mut duplicate = unchanged.policy.clone();
    duplicate
        .source_roots
        .push(duplicate.source_roots[0].clone());
    assert_eq!(
        f.engine
            .save_music_processing_policy(duplicate, &unchanged.revision)
            .unwrap_err()
            .code,
        "music_processing_policy"
    );
    let mut disabled = unchanged.policy;
    disabled.enabled = false;
    let disabled = f
        .engine
        .save_music_processing_policy(disabled, &unchanged.revision)
        .unwrap();
    let mut reordered = disabled.policy;
    reordered.source_roots.reverse();
    assert_eq!(
        f.engine
            .save_music_processing_policy(reordered, &disabled.revision)
            .unwrap()
            .revision,
        disabled.revision
    );
}
