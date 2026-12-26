use super::*;
use moviepilot_core::downloads::source::*;

async fn fixture() -> Fixture {
    let f = Fixture::qb().await;
    {
        let mut state = f.state.lock().unwrap();
        state.torrent["name"] = json!("Film.2026.1080p");
        state.torrent["content_path"] = json!("/downloads/Release.v1");
        state.files = json!([{"name":"Release.v1/Film.mkv","size":4,"progress":1}, {"name":"Release.v1/Subs/中文.srt","size":10,"progress":1}]);
        state.apply_location = true;
    }
    let mut settings = f.engine.settings().unwrap();
    settings.tmdb_url = f.server.uri();
    f.engine.save_settings(settings).unwrap();
    f.engine
        .set_secret("tmdb_token", "isolated-source-only")
        .unwrap();
    let media = json!({"id":42,"title":"Film","original_title":"Film","release_date":"2026-01-01","vote_average":8.0,"genres":[],"production_countries":[],"credits":{},"images":{}});
    Mock::given(method("GET"))
        .and(path("/movie/42"))
        .respond_with(ResponseTemplate::new(200).set_body_json(media.clone()))
        .mount(&f.server)
        .await;
    Mock::given(method("GET"))
        .and(path("/search/movie"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"results":[media],"page":1,"total_pages":1})),
        )
        .mount(&f.server)
        .await;
    let mut policy = f.engine.classification_library().unwrap().state.policy;
    policy.enabled = true;
    policy.fetch_missing_metadata = false;
    policy.categories = vec![ClassificationCategory {
        id: "films".into(),
        name: "Films".into(),
        media_kind: "movie".into(),
        path: vec!["Films 中文".into()],
        enabled: true,
        labels: vec![],
    }];
    policy.fallbacks.insert("movie".into(), "films".into());
    f.engine.save_classification_policy(policy).unwrap();
    f.engine
        .save_source_directories(
            Some("legacy"),
            SourceDirectoryPolicy {
                revision: String::new(),
                directories: vec![directory("Default", "/classified", 0)],
            },
        )
        .unwrap();
    f
}
fn directory(name: &str, path: &str, priority: i32) -> SourceDirectory {
    SourceDirectory {
        id: String::new(),
        name: name.into(),
        path: path.into(),
        enabled: true,
        priority,
        media_kind: None,
        category_id: None,
        type_folder: true,
        category_folder: true,
    }
}
async fn request(f: &Fixture, rename: bool) -> SourceOrganizationRequest {
    SourceOrganizationRequest {
        hash: HASH.into(),
        downloader_id: Some("legacy".into()),
        revision: f
            .engine
            .torrent_settings(HASH, Some("legacy"))
            .await
            .unwrap()
            .revision,
        mode: SourceOrganizationMode::Recognize,
        target_path: None,
        media_id: None,
        media_kind: None,
        category_id: None,
        smart_rename: rename,
    }
}

#[tokio::test]
async fn music_source_mode_requires_an_authoritative_music_acquisition() {
    let f = fixture().await;
    let mut request = request(&f, false).await;
    request.mode = SourceOrganizationMode::Music;
    request.media_id = None;
    request.media_kind = None;
    request.category_id = None;
    assert_eq!(
        f.engine
            .preview_source_organization(request)
            .await
            .unwrap_err()
            .code,
        "source_identity_music"
    );
}

#[tokio::test]
async fn music_rules_select_category_destinations_without_movie_metadata() {
    let f = fixture().await;
    let task = f.tracked().await;
    let album_id = "11111111-1111-4111-8111-111111111111";
    let release_id = "22222222-2222-4222-8222-222222222222";
    let mut record = json!({
        "id": task.id.clone(),
        "target": {
            "id": "33333333-3333-4333-8333-333333333333",
            "album": {
                "id": album_id,
                "title": "Night Drive",
                "artist_id": "44444444-4444-4444-8444-444444444444",
                "artist_name": "Fixture Artist",
                "release_date": "2026-01-01",
                "release_type": "Album",
                "track_count": 1,
                "cover": null
            },
            "release": {
                "id": release_id,
                "title": "Night Drive",
                "date": "2026-01-01",
                "country": "GB",
                "status": "Official",
                "packaging": null,
                "formats": ["Digital Media"],
                "track_count": 1,
                "cover": null
            },
            "tracks": [],
            "tracks_complete": false,
            "created_at": "2026-01-01T00:00:00Z"
        },
        "task": task.clone(),
        "review": null
    });
    record["task"]["media"] = Value::Null;
    f.engine
        .db
        .put(
            "music_acquisitions",
            record["id"].as_str().unwrap(),
            &record,
        )
        .unwrap();

    let mut policy = f.engine.classification_library().unwrap().state.policy;
    policy.categories.push(ClassificationCategory {
        id: "rock".into(),
        name: "Rock".into(),
        media_kind: "music".into(),
        path: vec!["Rock Albums".into()],
        enabled: true,
        labels: vec![],
    });
    policy.rules.push(
        serde_json::from_value(json!({
            "id": "music-rock",
            "name": "Official rock albums",
            "kind": "category",
            "enabled": true,
            "media_kinds": ["music"],
            "sources": ["musicbrainz"],
            "when": {
                "kind": "all",
                "conditions": [
                    {"kind":"compare","field":"music.entity_type","operator":"equals","value":"album"},
                    {"kind":"compare","field":"music.artists","operator":"contains_any","value":["Fixture Artist"]},
                    {"kind":"compare","field":"music.release_status","operator":"equals","value":"Official"}
                ]
            },
            "category_id": "rock",
            "labels": []
        }))
        .unwrap(),
    );
    f.engine.save_classification_policy(policy).unwrap();

    let mut directory = directory("Music", "/classified", 0);
    directory.media_kind = Some("music".into());
    directory.category_folder = true;
    f.engine
        .save_source_directories(
            Some("legacy"),
            SourceDirectoryPolicy {
                revision: f
                    .engine
                    .source_directories(Some("legacy"))
                    .unwrap()
                    .revision,
                directories: vec![directory],
            },
        )
        .unwrap();

    let mut request = request(&f, false).await;
    request.mode = SourceOrganizationMode::Music;
    let preview = f.engine.preview_source_organization(request).await.unwrap();
    assert_eq!(preview.target_path, "/classified/Rock Albums");
    assert_eq!(preview.summary.media_kind.as_deref(), Some("music"));
    assert_eq!(preview.summary.title.as_deref(), Some("Night Drive"));
    assert_eq!(preview.summary.category, ["Rock Albums"]);
    let effective = preview
        .classification
        .unwrap()
        .effective
        .expect("the music rule should select a category");
    assert_eq!(effective.category_id, "rock");
    assert_eq!(effective.rule_id.as_deref(), Some("music-rock"));
}

async fn preview(f: &Fixture, rename: bool) -> SourceOrganizationPreview {
    f.engine
        .preview_source_organization(request(f, rename).await)
        .await
        .unwrap()
}
#[tokio::test]
async fn classifies_recognized_media_and_renames_dotted_root_before_moving_once() {
    let f = fixture().await;
    let preview = preview(&f, true).await;
    assert_eq!(preview.target_path, "/classified/movie/Films 中文");
    assert_eq!(preview.summary.title.as_deref(), Some("Film"));
    assert_eq!(preview.summary.new_root.as_deref(), Some("Film (2026)"));
    let review = preview.review.unwrap();
    assert_eq!(
        review.operations,
        vec![TorrentOperation::RenameRoot, TorrentOperation::SavePath]
    );
    assert!(f.writes().is_empty());
    assert_eq!(
        f.engine
            .confirm_torrent_settings(&review.id, false)
            .await
            .unwrap_err()
            .code,
        "torrent_move_confirmation"
    );
    let result = f
        .engine
        .confirm_torrent_settings(&review.id, true)
        .await
        .unwrap();
    assert!(result.move_pending);
    assert_eq!(
        f.writes().iter().map(|v| v.0.as_str()).collect::<Vec<_>>(),
        ["renameFolder", "setLocation"]
    );
    assert_eq!(f.writes()[0].1["oldPath"], "Release.v1");
    assert_eq!(f.writes()[0].1["newPath"], "Film (2026)");
    assert!(
        !f.engine
            .check_torrent_settings(&result.id)
            .await
            .unwrap()
            .move_pending
    );
    f.engine
        .confirm_torrent_settings(&review.id, true)
        .await
        .unwrap();
    assert_eq!(f.writes().len(), 2);
    let record = f
        .engine
        .torrent_settings_history(1)
        .unwrap()
        .items
        .remove(0);
    assert_eq!(record.source.unwrap().category, ["Films 中文"]);
    assert!(!serde_json::to_string(&record.rename_root)
        .unwrap()
        .contains("SECRET"));
}
#[tokio::test]
async fn directory_selection_prefers_containment_then_priority_then_depth_and_restrictions() {
    let f = fixture().await;
    let mut policy = f.engine.source_directories(Some("legacy")).unwrap();
    let mut category = directory("Category", "/downloads/deep", 5);
    category.media_kind = Some("movie".into());
    category.category_id = Some("films".into());
    let mut incompatible = directory("Wrong type", "/downloads", -99);
    incompatible.media_kind = Some("tv".into());
    policy.directories = vec![
        directory("Outside", "/elsewhere", -100),
        directory("Containing", "/downloads", 5),
        category,
        incompatible,
        directory("Wrong namespace", "C:\\downloads", -999),
    ];
    // /downloads/deep is deeper but does not contain the current save directory.
    let policy = f
        .engine
        .save_source_directories(Some("legacy"), policy)
        .unwrap();
    assert_eq!(
        preview(&f, false).await.summary.directory.as_deref(),
        Some("Containing")
    );
    let mut policy = policy;
    policy.directories[1].enabled = false;
    policy.directories[0].priority = 9;
    f.engine
        .save_source_directories(Some("legacy"), policy)
        .unwrap();
    assert_eq!(preview(&f, false).await.target_path, "/downloads/deep");
}
#[tokio::test]
async fn source_policy_validation_revision_and_per_connection_storage() {
    let f = fixture().await;
    let old = f.engine.source_directories(Some("legacy")).unwrap();
    let password = uuid::Uuid::new_v4().simple().to_string();
    let named = f
        .engine
        .save_downloader_connection(
            moviepilot_core::downloads::connections::DownloaderConfig {
                id: String::new(),
                revision: String::new(),
                name: "Named".into(),
                kind: DownloaderKind::Qbittorrent,
                url: f.server.uri(),
                username: "named".into(),
                enabled: true,
                download_directory: None,
                path_mappings: vec![],
            },
            Some(password),
        )
        .unwrap()
        .config;
    assert!(f
        .engine
        .source_directories(Some(&named.id))
        .unwrap()
        .directories
        .is_empty());
    assert_eq!(
        f.engine
            .source_directories(Some("legacy"))
            .unwrap()
            .revision,
        old.revision
    );
    let mut policy = old.clone();
    policy.directories[0].path = "../unsafe".into();
    assert_eq!(
        f.engine
            .save_source_directories(Some("legacy"), policy)
            .unwrap_err()
            .code,
        "download_directory"
    );
    let mut policy = old.clone();
    policy.directories[0].category_id = Some("missing".into());
    assert_eq!(
        f.engine
            .save_source_directories(Some("legacy"), policy)
            .unwrap_err()
            .code,
        "source_directory_invalid"
    );
    f.engine
        .save_source_directories(Some("legacy"), old.clone())
        .unwrap();
    assert_eq!(
        f.engine
            .save_source_directories(Some("legacy"), old)
            .unwrap_err()
            .code,
        "source_policy_changed"
    );
}
#[tokio::test]
async fn manual_move_needs_no_metadata_or_classification_and_no_change_has_no_review() {
    let f = Fixture::tr().await;
    let mut req = request(&f, false).await;
    req.mode = SourceOrganizationMode::Manual;
    req.target_path = Some("/downloads/".into());
    assert!(f
        .engine
        .preview_source_organization(req.clone())
        .await
        .unwrap()
        .review
        .is_none());
    req.target_path = Some("/manual 中文".into());
    let plan = f.engine.preview_source_organization(req).await.unwrap();
    assert!(plan.summary.title.is_none());
    let result = f
        .engine
        .confirm_torrent_settings(&plan.review.unwrap().id, true)
        .await
        .unwrap();
    assert_eq!(f.writes()[0].0, "torrent-set-location");
    assert!(result.source.is_some());
}
#[tokio::test]
async fn root_only_rename_requires_consent_and_observed_file_list_releases_hold() {
    let f = fixture().await;
    let mut req = request(&f, true).await;
    req.mode = SourceOrganizationMode::Manual;
    req.target_path = Some("/downloads".into());
    let plan = f
        .engine
        .preview_source_organization(req)
        .await
        .unwrap()
        .review
        .unwrap();
    assert!(plan.destination.is_none());
    assert_eq!(plan.operations, [TorrentOperation::RenameRoot]);
    assert_eq!(
        f.engine
            .confirm_torrent_settings(&plan.id, false)
            .await
            .unwrap_err()
            .code,
        "torrent_move_confirmation"
    );
    let result = f
        .engine
        .confirm_torrent_settings(&plan.id, true)
        .await
        .unwrap();
    assert!(
        !f.engine
            .check_torrent_settings(&result.id)
            .await
            .unwrap()
            .move_pending
    );
    assert_eq!(f.writes().len(), 1);
}
#[tokio::test]
async fn changed_manifest_is_rejected_but_progress_changes_do_not_invalidate_manifest() {
    let f = fixture().await;
    let plan = preview(&f, true).await.review.unwrap();
    f.state.lock().unwrap().files[0]["size"] = json!(99);
    assert_eq!(
        f.engine
            .confirm_torrent_settings(&plan.id, true)
            .await
            .unwrap_err()
            .code,
        "source_root_changed"
    );
    assert!(f.writes().is_empty());
    f.engine.discard_torrent_settings(&plan.id).unwrap();
    let plan = preview(&f, true).await.review.unwrap();
    f.state.lock().unwrap().files[0]["progress"] = json!(0.5);
    f.engine
        .confirm_torrent_settings(&plan.id, true)
        .await
        .unwrap();
    assert_eq!(f.writes().len(), 2);
}
#[tokio::test]
async fn changed_directory_classification_recognition_and_task_identity_reject_before_writes() {
    for changed in ["directories", "classification", "recognition", "identity"] {
        let f = fixture().await;
        let task = f.tracked().await;
        let plan = preview(&f, true).await.review.unwrap();
        match changed {
            "directories" => {
                let p = f.engine.source_directories(Some("legacy")).unwrap();
                f.engine.save_source_directories(Some("legacy"), p).unwrap();
            }
            "classification" => {
                let p = f.engine.classification_library().unwrap().state.policy;
                f.engine.save_classification_policy(p).unwrap();
            }
            "recognition" => {
                let mut s = f.engine.settings().unwrap();
                s.recognition_words = vec!["Film => Changed".into()];
                f.engine.save_settings(s).unwrap();
            }
            "identity" => {
                let mut t = task;
                t.recognition_rules = Some(RecognitionSnapshot {
                    version: 1,
                    words: vec!["different".into()],
                    release_groups: vec![],
                });
                f.put_task(&t);
            }
            _ => unreachable!(),
        }
        assert!(
            f.engine
                .confirm_torrent_settings(&plan.id, true)
                .await
                .is_err(),
            "{changed}"
        );
        assert!(f.writes().is_empty(), "{changed}");
    }
}
#[tokio::test]
async fn root_failures_skip_the_move_and_keep_only_ambiguous_location_holds() {
    for status in [403, 500] {
        let f = fixture().await;
        let plan = preview(&f, true).await.review.unwrap();
        {
            let mut state = f.state.lock().unwrap();
            state.fail = "renameFolder".into();
            state.failure_status = status;
        }
        let result = f
            .engine
            .confirm_torrent_settings(&plan.id, true)
            .await
            .unwrap();
        assert_eq!(f.writes().len(), 1);
        assert_eq!(result.operations[1].state, TorrentOperationState::Skipped);
        assert_eq!(result.move_pending, status == 500);
        if status == 500 {
            assert!(
                f.engine
                    .check_torrent_settings(&result.id)
                    .await
                    .unwrap()
                    .move_pending
            );
        }
    }
}
#[tokio::test]
async fn definite_move_rejection_after_rename_is_recorded_and_checked_at_original_location() {
    let f = fixture().await;
    let plan = preview(&f, true).await.review.unwrap();
    {
        let mut state = f.state.lock().unwrap();
        state.fail = "setLocation".into();
        state.failure_status = 403;
    }
    let result = f
        .engine
        .confirm_torrent_settings(&plan.id, true)
        .await
        .unwrap();
    assert!(result.move_pending);
    let checked = f.engine.check_torrent_settings(&result.id).await.unwrap();
    assert!(!checked.move_pending);
    assert_eq!(checked.operations[0].state, TorrentOperationState::Accepted);
    assert_eq!(
        checked.operations[1].error_code.as_deref(),
        Some("authentication")
    );
    assert_eq!(f.writes().len(), 2);
}
#[tokio::test]
async fn loose_multi_root_malformed_and_duplicate_files_are_rejected_without_writes() {
    let f = fixture().await;
    for files in [
        json!([{ "name":"Film.mkv","size":4 }]),
        json!([{ "name":"Release.v1/Film.mkv","size":4 },{"name":"Other/Sub.srt","size":1}]),
        json!([{ "name":"Release.v1/../Film.mkv","size":4 }]),
        json!([{ "name":"Release.v1/Film.mkv","size":4 },{"name":"Release.v1/Film.mkv","size":4}]),
    ] {
        f.state.lock().unwrap().files = files;
        assert!(f
            .engine
            .preview_source_organization(request(&f, true).await)
            .await
            .is_err());
    }
    assert!(f.writes().is_empty());
    let f = Fixture::tr().await;
    let mut req = request(&f, true).await;
    req.mode = SourceOrganizationMode::Manual;
    req.target_path = Some("/manual".into());
    assert_eq!(
        f.engine
            .preview_source_organization(req)
            .await
            .unwrap_err()
            .code,
        "source_root_unsupported"
    );
}
#[tokio::test]
async fn local_collisions_are_rechecked_at_confirmation_and_invalid_mappings_fail() {
    let f = fixture().await;
    let local = f.root.path().join("mapped");
    std::fs::create_dir(&local).unwrap();
    let mut settings = f.engine.settings().unwrap();
    settings.path_mappings = vec![PathMapping {
        remote: "/downloads".into(),
        local: local.to_string_lossy().into_owned(),
    }];
    f.engine.save_settings(settings).unwrap();
    let plan = preview(&f, true).await.review.unwrap();
    std::fs::write(local.join("Film (2026)"), b"preserve").unwrap();
    assert_eq!(
        f.engine
            .confirm_torrent_settings(&plan.id, true)
            .await
            .unwrap_err()
            .code,
        "source_destination_exists"
    );
    assert_eq!(
        std::fs::read(local.join("Film (2026)")).unwrap(),
        b"preserve"
    );
    assert!(f.writes().is_empty());
    let mut settings = f.engine.settings().unwrap();
    settings.path_mappings[0].local = local.join("missing").to_string_lossy().into_owned();
    f.engine.save_settings(settings).unwrap();
    assert_eq!(
        f.engine
            .preview_source_organization(request(&f, true).await)
            .await
            .unwrap_err()
            .code,
        "source_mapping_invalid"
    );
}
#[tokio::test]
async fn move_without_renaming_checks_the_original_content_root_for_collisions() {
    let f = fixture().await;
    let local = f.root.path().join("move-target");
    std::fs::create_dir(&local).unwrap();
    let mut settings = f.engine.settings().unwrap();
    settings.path_mappings = vec![PathMapping {
        remote: "/classified".into(),
        local: local.to_string_lossy().into_owned(),
    }];
    f.engine.save_settings(settings).unwrap();
    let plan = preview(&f, false).await.review.unwrap();
    let destination = local.join("movie").join("Films 中文").join("Release.v1");
    std::fs::create_dir_all(destination.parent().unwrap()).unwrap();
    std::fs::write(&destination, b"existing").unwrap();
    assert_eq!(
        f.engine
            .confirm_torrent_settings(&plan.id, true)
            .await
            .unwrap_err()
            .code,
        "source_destination_exists"
    );
    assert!(f.writes().is_empty());
    assert_eq!(std::fs::read(destination).unwrap(), b"existing");
}
#[tokio::test]
async fn cancelled_root_request_can_be_checked_in_process_or_after_restart_without_replaying_move()
{
    for restart in [false, true] {
        let f = fixture().await;
        let plan = preview(&f, true).await.review.unwrap();
        f.state.lock().unwrap().delay = Duration::from_secs(2);
        let engine = f.engine.clone();
        let id = plan.id.clone();
        let handle = tokio::spawn(async move { engine.confirm_torrent_settings(&id, true).await });
        for _ in 0..100 {
            if !f.writes().is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(f.writes().len(), 1);
        handle.abort();
        let _ = handle.await;
        let engine = if restart {
            Engine::with_vault(f.root.path(), f.vault.clone()).unwrap()
        } else {
            f.engine.clone()
        };
        let result = engine.check_torrent_settings(&plan.id).await.unwrap();
        assert!(!result.move_pending);
        assert_eq!(result.operations[0].state, TorrentOperationState::Accepted);
        assert_eq!(result.operations[1].state, TorrentOperationState::Skipped);
        engine
            .confirm_torrent_settings(&plan.id, true)
            .await
            .unwrap();
        assert_eq!(f.writes().len(), 1);
    }
}
#[tokio::test]
async fn root_outcome_checkpoint_failure_is_recovered_without_sending_the_move() {
    let f = fixture().await;
    let plan = preview(&f, true).await.review.unwrap();
    f.state.lock().unwrap().delay = Duration::from_secs(2);
    let engine = f.engine.clone();
    let review_id = plan.id.clone();
    let handle =
        tokio::spawn(async move { engine.confirm_torrent_settings(&review_id, true).await });
    for _ in 0..200 {
        if f.writes().len() == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    f.engine
        .db
        .inject_failure(Some(moviepilot_core::db::WriteFailure {
            reject_put: Some(("torrent_settings".into(), None)),
            ..Default::default()
        }));
    assert_eq!(handle.await.unwrap().unwrap_err().code, "database");
    assert_eq!(f.writes().len(), 1);
    f.engine.db.inject_failure(None);
    let result = f.engine.check_torrent_settings(&plan.id).await.unwrap();
    assert!(!result.move_pending);
    assert_eq!(result.operations[1].state, TorrentOperationState::Skipped);
    assert_eq!(f.writes().len(), 1);
}
#[tokio::test]
async fn ambiguous_recognition_can_be_corrected_by_explicit_tmdb_identity() {
    let f = fixture().await;
    f.state.lock().unwrap().torrent["name"] = json!("Unknown.2026.1080p");
    let mut req = request(&f, true).await;
    assert_eq!(
        f.engine
            .preview_source_organization(req.clone())
            .await
            .unwrap_err()
            .code,
        "source_identity"
    );
    req.media_id = Some(42);
    req.media_kind = Some("movie".into());
    let plan = f.engine.preview_source_organization(req).await.unwrap();
    assert_eq!(plan.summary.media_id, Some(42));
    assert_eq!(plan.summary.new_root.as_deref(), Some("Film (2026)"));
    assert!(f.writes().is_empty());
}
#[tokio::test]
async fn saved_task_identity_and_recognition_snapshots_are_used_before_global_name_matching() {
    for known_media in [false, true] {
        let f = fixture().await;
        let mut task = f.tracked().await;
        f.state.lock().unwrap().torrent["name"] = json!("Alias.2026.1080p");
        task.recognition_rules = Some(RecognitionSnapshot {
            version: 1,
            words: vec!["Alias => Film".into()],
            release_groups: vec![],
        });
        if known_media {
            task.media=Some(serde_json::from_value(json!({"id":42,"kind":"movie","title":"Film","original_title":"Film","year":"2026","overview":"","poster":null,"backdrop":null,"rating":8})).unwrap());
            f.engine.set_secret("tmdb_token", "").unwrap();
        }
        f.put_task(&task);
        let mut settings = f.engine.settings().unwrap();
        settings.recognition_words = vec!["Alias => Wrong".into()];
        f.engine.save_settings(settings).unwrap();
        let plan = preview(&f, true).await;
        assert_eq!(plan.summary.media_id, Some(42));
        assert_eq!(plan.summary.title.as_deref(), Some("Film"));
        assert!(f.writes().is_empty());
    }
}
