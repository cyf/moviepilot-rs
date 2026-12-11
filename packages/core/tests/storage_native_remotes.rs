use moviepilot_core::{
    storage_browser::{
        StorageConnectionConfig, StorageConnectionCredentials, StorageCreateDirectoryRequest,
        StorageDeleteRequest, StorageFileDownloadRequest, StorageListRequest,
        StorageRemoteFileDownloadRequest, StorageRemoteListRequest, StorageRenameRequest,
        StorageTransferMode, StorageTransferRequest, StorageTransferTarget,
    },
    vault::Vault,
    Engine, Result,
};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex},
};

#[derive(Default)]
struct FixtureVault(Mutex<HashMap<String, String>>);

impl Vault for FixtureVault {
    fn set(&self, key: &str, value: &str) -> Result<()> {
        self.0.lock().unwrap().insert(key.into(), value.into());
        Ok(())
    }

    fn get(&self, key: &str) -> Result<String> {
        Ok(self.0.lock().unwrap().get(key).cloned().unwrap_or_default())
    }
}

#[tokio::test]
async fn rclone_manages_an_isolated_remote_and_preserves_unreviewed_files() {
    let Some(remote_root) = std::env::var_os("MOVIEPILOT_TEST_RCLONE_ROOT") else {
        return;
    };
    exercise_remote(PathBuf::from(remote_root), "rclone", "mp-fixture:", None).await;
}

#[tokio::test]
async fn smb_manages_an_authenticated_share_and_preserves_unreviewed_files() {
    let (Some(remote_root), Ok(url)) = (
        std::env::var_os("MOVIEPILOT_TEST_SMB_ROOT"),
        std::env::var("MOVIEPILOT_TEST_SMB_URL"),
    ) else {
        return;
    };
    exercise_remote(
        PathBuf::from(remote_root),
        "smb",
        &url,
        Some(StorageConnectionCredentials {
            username: "fixture".into(),
            password: "fixture-pass".into(),
        }),
    )
    .await;
}

async fn exercise_remote(
    remote_root: PathBuf,
    kind: &str,
    url: &str,
    credentials: Option<StorageConnectionCredentials>,
) {
    let fixture = tempfile::tempdir_in(remote_root).unwrap();
    let folder = fixture.path().join("media");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("catalog.txt"), b"hello").unwrap();
    let profile = tempfile::tempdir().unwrap();
    let engine = Engine::with_vault(profile.path(), Arc::new(FixtureVault::default())).unwrap();
    let saved = engine
        .save_storage_connection(
            StorageConnectionConfig {
                id: String::new(),
                revision: String::new(),
                name: "Storage test".into(),
                kind: kind.into(),
                url: url.into(),
                base_path: fixture.path().file_name().unwrap().to_str().unwrap().into(),
                enabled: true,
            },
            credentials,
        )
        .unwrap();
    engine
        .test_storage_connection(&saved.config.id)
        .await
        .unwrap();
    let list = async |path: &str| {
        engine
            .storage_remote_list(StorageRemoteListRequest {
                connection_id: saved.config.id.clone(),
                path: path.into(),
            })
            .await
            .unwrap()
    };
    let page = list("media").await;
    if kind == "smb" {
        let entry = &page.entries[0];
        let request = StorageTransferRequest {
            source: StorageFileDownloadRequest {
                root_id: page.root.id.clone(),
                root_revision: page.root.revision.clone(),
                path: entry.path.clone(),
                revision: entry.revision.clone(),
            },
            target: StorageTransferTarget {
                root_id: page.root.id.clone(),
                root_revision: page.root.revision.clone(),
                directory: "media".into(),
                name: "copy.txt".into(),
            },
            mode: StorageTransferMode::Copy,
        };
        let mut collision = request.clone();
        collision.target.name = "CATALOG.TXT".into();
        assert_eq!(
            engine
                .preview_storage_transfer(collision)
                .await
                .unwrap_err()
                .code,
            "storage_exists"
        );
        let review = engine.preview_storage_transfer(request).await.unwrap();
        let job = engine.execute_storage_transfer(review).await.unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(20), async {
            loop {
                let current = engine
                    .db
                    .get::<moviepilot_core::models::Job>("jobs", &job.id)
                    .unwrap()
                    .unwrap();
                if !matches!(current.state.as_str(), "queued" | "pending" | "running") {
                    assert_eq!(current.state, "completed", "{}", current.detail);
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(std::fs::read(folder.join("copy.txt")).unwrap(), b"hello");
        assert_eq!(std::fs::read(folder.join("catalog.txt")).unwrap(), b"hello");
        assert!(std::fs::read_dir(&folder).unwrap().all(|item| !item
            .unwrap()
            .file_name()
            .to_string_lossy()
            .ends_with(".part")));
    }
    let content = engine
        .download_storage_remote_file(StorageRemoteFileDownloadRequest {
            connection_id: saved.config.id.clone(),
            path: page.entries[0].path.clone(),
            revision: page.entries[0].revision.clone(),
        })
        .await
        .unwrap();
    assert_eq!(content.data, "aGVsbG8=");
    engine
        .create_storage_remote_directory(StorageCreateDirectoryRequest {
            root_id: page.root.id.clone(),
            root_revision: page.root.revision.clone(),
            path: "media".into(),
            name: "Subfolder".into(),
        })
        .await
        .unwrap();
    assert!(folder.join("Subfolder").is_dir());
    engine
        .rename_storage_remote_entry(StorageRenameRequest {
            root_id: page.root.id.clone(),
            root_revision: page.root.revision.clone(),
            path: page.entries[0].path.clone(),
            revision: page.entries[0].revision.clone(),
            name: "renamed.txt".into(),
        })
        .await
        .unwrap();
    assert_eq!(std::fs::read(folder.join("renamed.txt")).unwrap(), b"hello");
    assert!(!folder.join("catalog.txt").exists());

    let review = async || {
        engine
            .preview_storage_remote_delete(StorageListRequest {
                root_id: page.root.id.clone(),
                path: "media".into(),
                show_hidden: false,
            })
            .await
            .unwrap()
    };
    let delete = async |review: moviepilot_core::storage_browser::StorageDeleteReview| {
        let job = engine
            .delete_storage_remote_entry(StorageDeleteRequest {
                root_id: review.root_id,
                root_revision: review.root_revision,
                path: review.path,
                revision: review.revision,
                confirmed: true,
            })
            .unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(20), async {
            loop {
                let current = engine
                    .db
                    .get::<moviepilot_core::models::Job>("jobs", &job.id)
                    .unwrap()
                    .unwrap();
                if !matches!(current.state.as_str(), "queued" | "pending" | "running") {
                    break current;
                }
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
        })
        .await
        .unwrap()
    };
    let old_review = review().await;
    std::fs::write(folder.join("unreviewed.txt"), b"later").unwrap();
    assert_eq!(delete(old_review).await.state, "failed");
    assert!(folder.join("unreviewed.txt").is_file());
    let end = delete(review().await).await;
    assert_eq!(end.state, "completed", "{}", end.detail);
    assert!(!folder.exists());
}

#[tokio::test]
async fn smb_workflows_copy_into_new_folders_and_preserve_sidecars() {
    use moviepilot_core::models::{
        Workflow, WorkflowAction, WorkflowCondition, WorkflowEdge, WorkflowJoin, WorkflowNode,
    };
    use serde_json::json;
    use wiremock::{matchers::path, Mock, MockServer, ResponseTemplate};

    let (Some(remote_root), Ok(url)) = (
        std::env::var_os("MOVIEPILOT_TEST_SMB_ROOT"),
        std::env::var("MOVIEPILOT_TEST_SMB_URL"),
    ) else {
        return;
    };
    let fixture = tempfile::tempdir_in(remote_root).unwrap();
    let folder = fixture.path().join("media");
    std::fs::create_dir(&folder).unwrap();
    let profile = tempfile::tempdir().unwrap();
    let engine = Engine::with_vault(profile.path(), Arc::new(FixtureVault::default())).unwrap();
    let connection = engine
        .save_storage_connection(
            StorageConnectionConfig {
                id: String::new(),
                revision: String::new(),
                name: "Storage test".into(),
                kind: "smb".into(),
                url,
                base_path: fixture.path().file_name().unwrap().to_str().unwrap().into(),
                enabled: true,
            },
            Some(StorageConnectionCredentials {
                username: "fixture".into(),
                password: "fixture-pass".into(),
            }),
        )
        .unwrap();

    let video = folder.join("Example.Film.2022.mkv");
    let sidecar = folder.join("Example.Film.2022.nfo");
    std::fs::write(&video, b"video fixture").unwrap();
    let server = MockServer::start().await;
    let movie = json!({"id":42,"title":"Example Film","release_date":"2022-01-01"});
    Mock::given(path("/search/movie"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "page":1,"total_pages":1,"total_results":1,"results":[movie.clone()]
        })))
        .mount(&server)
        .await;
    Mock::given(path("/movie/42"))
        .respond_with(ResponseTemplate::new(200).set_body_json(movie))
        .mount(&server)
        .await;
    let mut settings = engine.settings().unwrap();
    settings.tmdb_url = server.uri();
    settings.naming.movie = "Movies/2022/{{title}}{{fileExt}}".into();
    engine.save_settings(settings).unwrap();
    engine.set_secret("tmdb_token", "fixture-tmdb").unwrap();
    let listing = engine
        .storage_remote_list(StorageRemoteListRequest {
            connection_id: connection.config.id,
            path: "media".into(),
        })
        .await
        .unwrap();
    let entry = listing
        .entries
        .iter()
        .find(|entry| entry.path.ends_with(".mkv"))
        .unwrap();
    let workflow = engine
        .save_workflow(Workflow {
            name: "Save sidecar on SMB".into(),
            nodes: vec![WorkflowNode {
                id: "scrape".into(),
                name: "Scrape".into(),
                join: WorkflowJoin::All,
                fail_policy: None,
                timing: None,
                action: WorkflowAction::ScrapeWebdav {
                    artwork: false,
                    files: vec![StorageFileDownloadRequest {
                        root_id: listing.root.id,
                        root_revision: listing.root.revision,
                        path: entry.path.clone(),
                        revision: entry.revision.clone(),
                    }],
                },
                max_attempts: 1,
                retry_delay_seconds: 0,
                concurrency_key: None,
                when: String::new(),
                inputs: Default::default(),
            }],
            ..Default::default()
        })
        .unwrap();
    for (created, preserved) in [(1, 0), (0, 1)] {
        let job = engine.run_workflow(&workflow.id).await.unwrap();
        let run = engine
            .workflow_runs()
            .unwrap()
            .into_iter()
            .find(|run| run.id == job.id)
            .unwrap();
        assert_eq!(
            run.nodes[0].output.as_ref().unwrap().value,
            json!({"created":created,"preserved":preserved,"unresolved":[]})
        );
        let text = std::fs::read_to_string(&sidecar).unwrap();
        if created == 1 {
            assert!(text.contains("<title>Example Film</title>"));
            std::fs::write(&sidecar, b"existing").unwrap();
        } else {
            assert_eq!(text, "existing");
        }
    }
    assert_eq!(std::fs::read(&video).unwrap(), b"video fixture");
    let source = match &workflow.nodes[0].action {
        WorkflowAction::ScrapeWebdav { files, .. } => files[0].clone(),
        _ => unreachable!(),
    };
    let organization = engine
        .save_workflow(Workflow {
            name: "Organize SMB videos".into(),
            nodes: vec![
                WorkflowNode {
                    id: "preview".into(),
                    name: "Preview".into(),
                    action: WorkflowAction::PreviewStorageOrganization {
                        target: Some(StorageListRequest {
                            root_id: source.root_id.clone(),
                            path: String::new(),
                            show_hidden: false,
                        }),
                        files: vec![source],
                    },
                    ..workflow.nodes[0].clone()
                },
                WorkflowNode {
                    id: "transfer".into(),
                    name: "Transfer".into(),
                    action: WorkflowAction::TransferStorage {
                        review: None,
                        reviews: None,
                    },
                    inputs: [("reviews".into(), "outputs['preview'].reviews".into())].into(),
                    ..workflow.nodes[0].clone()
                },
            ],
            edges: vec![WorkflowEdge {
                source: "preview".into(),
                target: "transfer".into(),
                condition: WorkflowCondition::Success,
            }],
            ..Default::default()
        })
        .unwrap();
    let job = engine.run_workflow(&organization.id).await.unwrap();
    let run = engine
        .workflow_runs()
        .unwrap()
        .into_iter()
        .find(|run| run.id == job.id)
        .unwrap();
    let results = &run.nodes[1].output.as_ref().unwrap().value;
    assert_eq!(results["all_completed"], true, "{results}");
    assert_eq!(
        results["transfers"].as_array().unwrap().len(),
        1,
        "{:?}",
        run.nodes[0].output
    );
    assert_eq!(
        std::fs::read(fixture.path().join("Movies/2022/Example Film.mkv")).unwrap(),
        b"video fixture"
    );
    assert_eq!(std::fs::read(&video).unwrap(), b"video fixture");
    std::fs::remove_file(sidecar).unwrap();
    std::fs::remove_file(video).unwrap();
}
