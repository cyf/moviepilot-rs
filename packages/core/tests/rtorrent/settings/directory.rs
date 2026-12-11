use super::*;

fn enable(state: &Arc<Mutex<Advanced>>, directory: &str, multi: bool) {
    let mut state = state.lock().unwrap();
    state
        .methods
        .extend(["d.directory", "d.directory.set", "d.is_multi_file"].map(str::to_owned));
    state.directory = Some((directory.into(), multi));
    state.rows[0][7] = json!(if multi {
        directory.to_owned()
    } else {
        format!("{directory}/A.Film.2026.mkv")
    });
}
fn rebind(path: &str) -> TorrentSettingsPatch {
    TorrentSettingsPatch {
        rebind_directory: Some(path.into()),
        ..Default::default()
    }
}

#[tokio::test]
async fn combined_settings_commands_run_on_a_desktop_sized_worker_stack() {
    let server = MockServer::start().await;
    let state = advanced(&server).await;
    enable(&state, "/downloads", false);
    let root = tempdir().unwrap();
    let app = engine(root.path(), &server, Arc::new(MemoryVault::default()));
    state.lock().unwrap().engine = Some(Arc::downgrade(&app));
    tokio::task::spawn_blocking(move || {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .thread_stack_size(2 * 1024 * 1024)
            .enable_all()
            .build()
            .unwrap();
        runtime
            .block_on(runtime.spawn(async move {
                use moviepilot_core::commands::CommandRequest;
                let command = |value| serde_json::from_value::<CommandRequest>(value).unwrap();
                let current = app
                    .execute(command(json!({"type":"torrent_settings","args":{"hash":HASH}})))
                    .await
                    .unwrap();
                let review = app
                    .execute(command(json!({"type":"preview_torrent_settings","args":{
                        "hash":HASH,"revision":current["revision"],"patch":{
                            "tags":["worker 中文"],"download_limit":500,"rebind_directory":"/existing"
                        }
                    }})))
                    .await
                    .unwrap();
                let result = app
                    .execute(command(json!({"type":"confirm_torrent_settings","args":{
                        "review_id":review["id"],"confirmed_move":true
                    }})))
                    .await
                    .unwrap();
                assert_eq!(result["operations"].as_array().unwrap().len(), 5);
                assert!(result["operations"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|op| op["state"] == "accepted"));
                let checked = app
                    .execute(command(json!({"type":"check_torrent_settings","args":{"id":review["id"]}})))
                    .await
                    .unwrap();
                assert_eq!(checked["move_pending"], false);
            }))
            .unwrap();
    })
    .await
    .unwrap();
    assert_eq!(state.lock().unwrap().writes.len(), 5);
}

#[tokio::test]
async fn a_directory_rebind_requires_consent_journals_intent_and_preserves_real_files() {
    let root = tempdir().unwrap();
    let old = root.path().join("Old");
    let new = root.path().join("Existing 电影");
    fs::create_dir(&old).unwrap();
    fs::create_dir(&new).unwrap();
    fs::write(old.join("A.Film.2026.mkv"), b"original data").unwrap();
    fs::write(new.join("A.Film.2026.mkv"), b"existing data").unwrap();
    let server = MockServer::start().await;
    let state = advanced(&server).await;
    let old_path = old.to_string_lossy().replace('\\', "/");
    let target = new.to_string_lossy().replace('\\', "/");
    enable(&state, &old_path, false);
    {
        let mut s = state.lock().unwrap();
        s.rows[0][2] = json!(13);
        s.rows[0][3] = json!(13);
        s.rows[0][6] = json!(1);
    }
    let app = engine(root.path(), &server, Arc::new(MemoryVault::default()));
    use sha2::{Digest, Sha256};
    let connection_key = hex::encode(Sha256::digest(
        format!("rtorrent\0{}/RPC2", server.uri()).as_bytes(),
    ));
    let task: DownloadTask = serde_json::from_value(json!({"id":"directory-task","release_id":"directory-release","release_title":"Film","reference":"moviepilot-task","connection_key":connection_key,"state":"completed","progress":1.0,"created_at":"2026-10-24T00:00:00Z"})).unwrap();
    app.db.put("download_tasks", &task.id, &task).unwrap();
    let old_preview = app
        .preview_organization(&HASH.to_ascii_lowercase(), media())
        .await
        .unwrap();
    state.lock().unwrap().engine = Some(Arc::downgrade(&app));
    let plan = review(&app, rebind(&target)).await;
    assert_eq!(plan.operations, [TorrentOperation::RebindDirectory]);
    assert_eq!(plan.destination.as_deref(), Some(target.as_str()));
    assert_eq!(
        app.confirm_torrent_settings(&plan.id, false)
            .await
            .unwrap_err()
            .code,
        "torrent_rebind_confirmation"
    );
    assert!(state.lock().unwrap().writes.is_empty());
    let result = app.confirm_torrent_settings(&plan.id, true).await.unwrap();
    assert!(result.move_pending);
    assert_eq!(result.operations[0].state, TorrentOperationState::Accepted);
    assert_eq!(
        app.db
            .get::<String>("organization_epoch", "current")
            .unwrap()
            .as_deref(),
        Some(plan.id.as_str())
    );
    assert_eq!(
        app.download_history().unwrap().tasks[0].state,
        DownloadTaskState::Uncertain
    );
    assert_eq!(
        app.execute_organization(&old_preview.id)
            .await
            .unwrap_err()
            .code,
        "torrent_settings_changed"
    );
    assert_eq!(
        app.preview_organization(&HASH.to_ascii_lowercase(), media())
            .await
            .unwrap_err()
            .code,
        "torrent_move_pending"
    );
    app.reconcile_downloads().await.unwrap();
    assert_eq!(
        app.download_history().unwrap().tasks[0].state,
        DownloadTaskState::Uncertain
    );
    assert_eq!(
        fs::read(old.join("A.Film.2026.mkv")).unwrap(),
        b"original data"
    );
    assert_eq!(
        fs::read(new.join("A.Film.2026.mkv")).unwrap(),
        b"existing data"
    );
    assert!(
        !app.check_torrent_settings(&plan.id)
            .await
            .unwrap()
            .move_pending
    );
    app.reconcile_downloads().await.unwrap();
    assert_eq!(
        app.download_history().unwrap().tasks[0].state,
        DownloadTaskState::Completed
    );
    app.confirm_torrent_settings(&plan.id, true).await.unwrap();
    assert_eq!(state.lock().unwrap().writes.len(), 1);
}

#[tokio::test]
async fn a_failed_path_intent_transaction_prevents_the_directory_request() {
    let server = MockServer::start().await;
    let state = advanced(&server).await;
    enable(&state, "/downloads", false);
    let root = tempdir().unwrap();
    let app = engine(root.path(), &server, Arc::new(MemoryVault::default()));
    let plan = review(&app, rebind("/existing")).await;
    app.db
        .inject_failure(Some(moviepilot_core::db::WriteFailure {
            reject_put: Some(("organization_epoch".into(), None)),
            ..Default::default()
        }));
    assert!(app.confirm_torrent_settings(&plan.id, true).await.is_err());
    assert!(state.lock().unwrap().writes.is_empty());
    assert!(app
        .db
        .get::<String>("organization_epoch", "current")
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn multi_file_directory_uses_a_parent_and_the_original_torrent_folder() {
    let server = MockServer::start().await;
    let state = advanced(&server).await;
    enable(&state, "/downloads/Renamed.Root", true);
    state.lock().unwrap().rows[0][1] = json!("Original.Season");
    let root = tempdir().unwrap();
    let app = engine(root.path(), &server, Arc::new(MemoryVault::default()));
    let current = app.torrent_settings(HASH, None).await.unwrap();
    assert_eq!(current.save_path, "/downloads");
    assert_eq!(
        current.directory_location.as_ref().unwrap().directory,
        "/downloads/Renamed.Root"
    );
    assert!(current
        .warnings
        .contains(&TorrentSettingsWarning::DirectoryUsesTorrentFolder));
    let plan = review(&app, rebind("/already existing/电影")).await;
    app.confirm_torrent_settings(&plan.id, true).await.unwrap();
    assert!(
        !app.check_torrent_settings(&plan.id)
            .await
            .unwrap()
            .move_pending
    );
    let current = app.torrent_settings(HASH, None).await.unwrap();
    assert_eq!(current.save_path, "/already existing/电影");
    assert_eq!(
        current.directory_location.unwrap().directory,
        "/already existing/电影/Original.Season"
    );
    assert_eq!(
        state.lock().unwrap().writes[0].1[1],
        "/already existing/电影"
    );
}

#[tokio::test]
async fn configured_directory_alone_does_not_resolve_a_stale_content_path() {
    let server = MockServer::start().await;
    let state = advanced(&server).await;
    enable(&state, "/downloads", false);
    state.lock().unwrap().update_content_path = false;
    let root = tempdir().unwrap();
    let vault = Arc::new(MemoryVault::default());
    let app = engine(root.path(), &server, vault.clone());
    let plan = review(&app, rebind("/existing")).await;
    app.confirm_torrent_settings(&plan.id, true).await.unwrap();
    let current = app.torrent_settings(HASH, None).await.unwrap();
    assert!(!current.directory_location.unwrap().confirmed);
    assert!(current
        .warnings
        .contains(&TorrentSettingsWarning::DirectoryPathUnconfirmed));
    assert!(
        app.check_torrent_settings(&plan.id)
            .await
            .unwrap()
            .move_pending
    );
    assert_eq!(
        app.preview_torrent_settings(HASH, None, &current.revision, rebind("/another"))
            .await
            .unwrap_err()
            .code,
        "torrent_move_pending"
    );
    drop(app);
    let app = Engine::with_vault(root.path(), vault).unwrap();
    assert!(
        app.check_torrent_settings(&plan.id)
            .await
            .unwrap()
            .move_pending
    );
    state.lock().unwrap().rows[0][7] = json!("/existing/A.Film.2026.mkv");
    assert!(
        !app.check_torrent_settings(&plan.id)
            .await
            .unwrap()
            .move_pending
    );
    assert_eq!(state.lock().unwrap().writes.len(), 1);
}

#[tokio::test]
async fn directory_binding_is_independent_of_speed_methods_and_requires_pause() {
    let server = MockServer::start().await;
    let state = advanced(&server).await;
    enable(&state, "/downloads", false);
    state
        .lock()
        .unwrap()
        .methods
        .retain(|method| !SPEED_METHODS.contains(&method.as_str()));
    let provider = connect(&server).await;
    let current = provider.torrent_settings(HASH).await.unwrap();
    assert!(current
        .capabilities
        .contains(&TorrentOperation::RebindDirectory));
    assert!(!current.capabilities.contains(&TorrentOperation::SavePath));
    assert!(!current
        .capabilities
        .contains(&TorrentOperation::DownloadLimit));
    state.lock().unwrap().rows[0][5] = json!(1);
    let current = provider.torrent_settings(HASH).await.unwrap();
    assert!(current
        .warnings
        .contains(&TorrentSettingsWarning::PauseForDirectory));
    assert_eq!(
        provider
            .torrent_operations(&current, &rebind("/existing"))
            .unwrap_err()
            .code,
        "rtorrent_directory_pause_required"
    );
    assert!(state.lock().unwrap().writes.is_empty());
}

#[tokio::test]
async fn tags_limits_and_directory_changes_keep_their_individual_results() {
    let server = MockServer::start().await;
    let state = advanced(&server).await;
    enable(&state, "/downloads", false);
    let root = tempdir().unwrap();
    let app = engine(root.path(), &server, Arc::new(MemoryVault::default()));
    let plan = review(
        &app,
        TorrentSettingsPatch {
            tags: vec!["new".into()],
            rebind_directory: Some("/existing".into()),
            ..patch()
        },
    )
    .await;
    let result = app.confirm_torrent_settings(&plan.id, true).await.unwrap();
    assert_eq!(result.operations.len(), 5);
    assert!(result
        .operations
        .iter()
        .all(|op| op.state == TorrentOperationState::Accepted));
    assert!(
        !app.check_torrent_settings(&plan.id)
            .await
            .unwrap()
            .move_pending
    );
    assert_eq!(state.lock().unwrap().writes[4].0, "d.directory.set");
}

#[tokio::test]
async fn directory_or_shape_changes_invalidate_reviews_before_any_write() {
    for change in 0..3 {
        let server = MockServer::start().await;
        let state = advanced(&server).await;
        enable(&state, "/downloads", false);
        let root = tempdir().unwrap();
        let app = engine(root.path(), &server, Arc::new(MemoryVault::default()));
        let plan = review(&app, rebind("/existing")).await;
        {
            let mut s = state.lock().unwrap();
            match change {
                0 => s.directory.as_mut().unwrap().0 = "/external".into(),
                1 => s.directory.as_mut().unwrap().1 = true,
                _ => s.rows[0][5] = json!(1),
            }
        }
        assert_eq!(
            app.confirm_torrent_settings(&plan.id, true)
                .await
                .unwrap_err()
                .code,
            "torrent_settings_changed"
        );
        assert!(state.lock().unwrap().writes.is_empty());
    }
}

#[tokio::test]
async fn ambiguous_directory_writes_keep_holds_and_never_replay_after_restart() {
    for applied in [false, true] {
        let server = MockServer::start().await;
        let state = advanced(&server).await;
        enable(&state, "/downloads", false);
        {
            let mut s = state.lock().unwrap();
            s.fail = Some("d.directory.set".into());
            s.apply_failed = applied;
        }
        let root = tempdir().unwrap();
        let vault = Arc::new(MemoryVault::default());
        let app = engine(root.path(), &server, vault.clone());
        let plan = review(&app, rebind("/existing")).await;
        let result = app.confirm_torrent_settings(&plan.id, true).await.unwrap();
        assert!(result.move_pending);
        assert_eq!(result.operations[0].state, TorrentOperationState::Review);
        drop(app);
        let app = Engine::with_vault(root.path(), vault).unwrap();
        app.confirm_torrent_settings(&plan.id, true).await.unwrap();
        assert_eq!(
            app.check_torrent_settings(&plan.id)
                .await
                .unwrap()
                .move_pending,
            !applied
        );
        assert_eq!(state.lock().unwrap().writes.len(), 1);
    }
}

#[tokio::test]
async fn invalid_or_mixed_directory_patches_are_rejected_without_rpc_writes() {
    let server = MockServer::start().await;
    let state = advanced(&server).await;
    enable(&state, "/downloads", false);
    let root = tempdir().unwrap();
    let app = engine(root.path(), &server, Arc::new(MemoryVault::default()));
    let current = app.torrent_settings(HASH, None).await.unwrap();
    for path in ["relative", "/x/../y", "", "/x\n"] {
        assert!(app
            .preview_torrent_settings(HASH, None, &current.revision, rebind(path))
            .await
            .is_err());
    }
    let mixed = TorrentSettingsPatch {
        save_path: Some("/move".into()),
        ..rebind("/existing")
    };
    assert_eq!(
        app.preview_torrent_settings(HASH, None, &current.revision, mixed)
            .await
            .unwrap_err()
            .code,
        "torrent_settings_validation"
    );
    assert!(state.lock().unwrap().writes.is_empty());
}

#[tokio::test]
async fn cancelled_directory_writes_recover_as_uncertain_without_a_second_request() {
    let server = MockServer::start().await;
    let state = advanced(&server).await;
    enable(&state, "/downloads", false);
    state.lock().unwrap().delay = Some("d.directory.set".into());
    let root = tempdir().unwrap();
    let vault = Arc::new(MemoryVault::default());
    let app = engine(root.path(), &server, vault.clone());
    let plan = review(&app, rebind("/existing")).await;
    let worker = app.clone();
    let id = plan.id.clone();
    let handle = tokio::spawn(async move { worker.confirm_torrent_settings(&id, true).await });
    tokio::time::timeout(Duration::from_secs(5), async {
        while state.lock().unwrap().writes.is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    handle.abort();
    let _ = handle.await;
    drop(app);
    let app = Engine::with_vault(root.path(), vault).unwrap();
    let result = app.torrent_settings_history(1).unwrap().items.remove(0);
    assert_eq!(result.operations[0].state, TorrentOperationState::Review);
    assert!(result.move_pending);
    assert!(
        !app.check_torrent_settings(&plan.id)
            .await
            .unwrap()
            .move_pending
    );
    assert_eq!(state.lock().unwrap().writes.len(), 1);
}
