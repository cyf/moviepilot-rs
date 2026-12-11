//! File manager contracts: local ownership, reviewed mutations and durable deletion.
use moviepilot_core::{
    commands::CommandRequest,
    intake::IntakeSource,
    models::{Job, PathMapping},
    storage_browser::*,
    vault::Vault,
    AppError, Engine, Result,
};
use serde_json::json;
use std::{fs, io::Cursor, path::PathBuf, sync::Arc, time::Duration};
use tempfile::{tempdir, TempDir};

struct EmptyVault;

#[tokio::test]
async fn workflow_scans_nested_media_and_returns_current_file_revisions() {
    use moviepilot_core::models::{Workflow, WorkflowAction, WorkflowJoin, WorkflowNode};
    let fixture = Fixture::new();
    fs::create_dir(fixture.library.join("Nested")).unwrap();
    for name in [
        "Movie.mkv",
        "Nested/Track.flac",
        "Nested/Track.srt",
        "Notes.txt",
        ".Hidden.mkv",
    ] {
        fs::write(fixture.library.join(name), b"fixture").unwrap();
    }
    let workflow = fixture
        .engine
        .save_workflow(Workflow {
            name: "Discover media".into(),
            nodes: vec![WorkflowNode {
                id: "scan".into(),
                name: "Scan".into(),
                action: WorkflowAction::ScanStorage { request: None },
                join: WorkflowJoin::All,
                fail_policy: None,
                timing: None,
                max_attempts: 1,
                retry_delay_seconds: 0,
                concurrency_key: None,
                when: String::new(),
                inputs: [("request".into(), r#"{"root_id":"library"}"#.into())].into(),
            }],
            ..Default::default()
        })
        .unwrap();
    fixture.engine.run_workflow(&workflow.id).await.unwrap();
    let run = fixture.engine.workflow_runs().unwrap().remove(0);
    let output = &run.nodes[0].output.as_ref().unwrap().value;
    let found: Vec<StorageFileDownloadRequest> =
        serde_json::from_value(output["files"].clone()).unwrap();
    assert_eq!(
        found
            .iter()
            .map(|entry| entry.path.as_str())
            .collect::<Vec<_>>(),
        ["Movie.mkv", "Nested/Track.flac", "Nested/Track.srt"]
    );
    for entry in found {
        let (parent, _) = entry.path.rsplit_once('/').unwrap_or_default();
        let page = fixture.list(parent);
        assert_eq!(page.root.revision, entry.root_revision);
        assert!(page
            .entries
            .iter()
            .any(|current| current.path == entry.path && current.revision == entry.revision));
    }
}

impl Vault for EmptyVault {
    fn get(&self, _: &str) -> Result<String> {
        Err(AppError::new("credentials", "No fixture credential"))
    }
    fn set(&self, _: &str, _: &str) -> Result<()> {
        panic!("The file manager must not write credentials")
    }
}
struct Fixture {
    _temporary: TempDir,
    base: PathBuf,
    engine: Arc<Engine>,
    library: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        let temporary = tempdir().unwrap();
        let base = temporary.path().canonicalize().unwrap();
        let engine = Engine::with_vault(&base.join("profile"), Arc::new(EmptyVault)).unwrap();
        let library = base.join("library");
        fs::create_dir(&library).unwrap();
        let mut settings = engine.settings().unwrap();
        settings.library_path = library.to_string_lossy().into();
        settings.download_directory = Some("/remote-only-download-directory".into());
        engine.save_settings(settings).unwrap();
        Self {
            _temporary: temporary,
            base,
            engine,
            library,
        }
    }
    fn root(&self) -> StorageRoot {
        self.engine
            .storage_roots()
            .unwrap()
            .into_iter()
            .find(|root| root.id == "library")
            .unwrap()
    }
    fn list(&self, path: &str) -> StoragePage {
        self.engine
            .storage_list(StorageListRequest {
                root_id: "library".into(),
                path: path.into(),
                show_hidden: false,
            })
            .unwrap()
    }
    fn review(&self, path: &str) -> StorageDeleteReview {
        self.engine
            .preview_storage_delete(StorageListRequest {
                root_id: "library".into(),
                path: path.into(),
                show_hidden: false,
            })
            .unwrap()
    }
    fn assert_protected(&self, path: &str) {
        assert_eq!(
            self.engine
                .preview_storage_delete(StorageListRequest {
                    root_id: "library".into(),
                    path: path.into(),
                    show_hidden: true,
                })
                .unwrap_err()
                .code,
            "storage_protected",
            "Delete preview must protect {path}",
        );
        let (parent, name) = path.rsplit_once('/').unwrap_or(("", path));
        let entry = self
            .list(parent)
            .entries
            .into_iter()
            .find(|entry| entry.name.eq_ignore_ascii_case(name))
            .unwrap();
        let root = self.root();
        assert_eq!(
            self.engine
                .rename_storage_entry(StorageRenameRequest {
                    root_id: root.id.clone(),
                    root_revision: root.revision.clone(),
                    path: path.into(),
                    revision: entry.revision,
                    name: "must-not-be-renamed".into(),
                })
                .unwrap_err()
                .code,
            "storage_protected",
            "Rename must protect {path}",
        );
        assert_eq!(
            self.engine
                .delete_storage_entry(StorageDeleteRequest {
                    root_id: root.id,
                    root_revision: root.revision,
                    path: path.into(),
                    revision: "not-used-for-protected-paths".into(),
                    confirmed: true,
                })
                .unwrap_err()
                .code,
            "storage_protected",
            "Direct deletion must protect {path}",
        );
        assert!(self.library.join(path).is_dir());
        assert!(!self
            .library
            .join(parent)
            .join("must-not-be-renamed")
            .exists());
    }
}
fn deletion(review: StorageDeleteReview) -> StorageDeleteRequest {
    StorageDeleteRequest {
        root_id: review.root_id,
        root_revision: review.root_revision,
        path: review.path,
        revision: review.revision,
        confirmed: true,
    }
}
async fn finished(engine: &Engine, id: &str) -> Job {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let job = engine.db.get::<Job>("jobs", id).unwrap().unwrap();
            if job.state != "running" && job.state != "queued" {
                return job;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn transfers_review_file_identity_and_never_replace_an_existing_target() {
    let fixture = Fixture::new();
    fs::write(fixture.library.join("source.txt"), b"reviewed").unwrap();
    fs::create_dir(fixture.library.join("target")).unwrap();
    let root = fixture.root();
    let entry = fixture
        .list("")
        .entries
        .into_iter()
        .find(|entry| entry.name == "source.txt")
        .unwrap();
    let mut request = StorageTransferRequest {
        source: StorageFileDownloadRequest {
            root_id: root.id.clone(),
            root_revision: root.revision.clone(),
            path: entry.path,
            revision: entry.revision,
        },
        target: StorageTransferTarget {
            root_id: root.id,
            root_revision: root.revision,
            directory: "target".into(),
            name: "copy.txt".into(),
        },
        mode: StorageTransferMode::Copy,
    };
    let review = fixture
        .engine
        .preview_storage_transfer(request.clone())
        .await
        .unwrap();
    fs::write(fixture.library.join("target/copy.txt"), b"existing").unwrap();
    assert_eq!(
        fixture
            .engine
            .execute_storage_transfer(review)
            .await
            .unwrap_err()
            .code,
        "storage_exists"
    );
    assert_eq!(
        fs::read(fixture.library.join("target/copy.txt")).unwrap(),
        b"existing"
    );

    request.target.name = "new.txt".into();
    let review = fixture
        .engine
        .preview_storage_transfer(request.clone())
        .await
        .unwrap();
    let copied = fixture
        .engine
        .execute_storage_transfer(review)
        .await
        .unwrap();
    assert_eq!(
        finished(&fixture.engine, &copied.id).await.state,
        "completed"
    );
    assert_eq!(
        fs::read(fixture.library.join("target/new.txt")).unwrap(),
        b"reviewed"
    );
    assert!(fixture.library.join("source.txt").exists());

    request.mode = StorageTransferMode::Move;
    request.target.name = "moved.txt".into();
    let review = fixture
        .engine
        .preview_storage_transfer(request.clone())
        .await
        .unwrap();
    let moved = fixture
        .engine
        .execute_storage_transfer(review)
        .await
        .unwrap();
    assert_eq!(
        finished(&fixture.engine, &moved.id).await.state,
        "completed"
    );
    assert_eq!(
        fs::read(fixture.library.join("target/moved.txt")).unwrap(),
        b"reviewed"
    );
    assert!(!fixture.library.join("source.txt").exists());
}

#[tokio::test]
async fn folder_transfer_reviews_descendants_and_publishes_without_replacing() {
    let fixture = Fixture::new();
    let source = fixture.library.join("source");
    fs::create_dir_all(source.join("nested/empty")).unwrap();
    let original = source.join("nested/media.txt");
    fs::write(&original, b"first").unwrap();
    fs::create_dir(fixture.library.join("target")).unwrap();
    let root = fixture.root();
    let entry = fixture
        .list("")
        .entries
        .into_iter()
        .find(|entry| entry.name == "source")
        .unwrap();
    let mut request = StorageTransferRequest {
        source: StorageFileDownloadRequest {
            root_id: root.id.clone(),
            root_revision: root.revision.clone(),
            path: entry.path,
            revision: entry.revision,
        },
        target: StorageTransferTarget {
            root_id: root.id,
            root_revision: root.revision,
            directory: "source/nested".into(),
            name: "copied".into(),
        },
        mode: StorageTransferMode::Copy,
    };
    assert_eq!(
        fixture
            .engine
            .preview_storage_transfer(request.clone())
            .await
            .unwrap_err()
            .code,
        "storage_transfer_target"
    );
    request.target.directory = "target".into();
    let review = fixture
        .engine
        .preview_storage_transfer(request.clone())
        .await
        .unwrap();
    assert_eq!(review.size, 5);
    fs::write(&original, b"changed after review").unwrap();
    assert_eq!(
        fixture
            .engine
            .execute_storage_transfer(review)
            .await
            .unwrap_err()
            .code,
        "storage_changed"
    );
    let target = fixture.library.join("target/copied");
    assert!(!target.exists());
    let review = fixture
        .engine
        .preview_storage_transfer(request.clone())
        .await
        .unwrap();
    fs::create_dir(&target).unwrap();
    fs::write(target.join("existing"), b"keep").unwrap();
    assert_eq!(
        fixture
            .engine
            .execute_storage_transfer(review)
            .await
            .unwrap_err()
            .code,
        "storage_exists"
    );
    assert_eq!(fs::read(target.join("existing")).unwrap(), b"keep");
    request.target.name = "new-copy".into();
    let review = fixture
        .engine
        .preview_storage_transfer(request.clone())
        .await
        .unwrap();
    let job = fixture
        .engine
        .execute_storage_transfer(review)
        .await
        .unwrap();
    assert_eq!(finished(&fixture.engine, &job.id).await.state, "completed");
    assert_eq!(
        fs::read(fixture.library.join("target/new-copy/nested/media.txt")).unwrap(),
        b"changed after review"
    );
    assert!(fixture
        .library
        .join("target/new-copy/nested/empty")
        .is_dir());
    assert!(original.is_file());
    request.mode = StorageTransferMode::Move;
    request.target.name = "moved".into();
    let review = fixture
        .engine
        .preview_storage_transfer(request)
        .await
        .unwrap();
    let job = fixture
        .engine
        .execute_storage_transfer(review)
        .await
        .unwrap();
    assert_eq!(finished(&fixture.engine, &job.id).await.state, "completed");
    assert_eq!(
        fs::read(fixture.library.join("target/moved/nested/media.txt")).unwrap(),
        b"changed after review"
    );
    assert!(!source.exists());
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn folder_move_copies_to_another_filesystem_before_removing_the_source() {
    use std::os::unix::fs::MetadataExt;

    let fixture = Fixture::new();
    let destination = tempfile::tempdir_in("/dev/shm").unwrap();
    assert_ne!(
        fs::metadata(&fixture.library).unwrap().dev(),
        fs::metadata(destination.path()).unwrap().dev(),
    );
    let source = fixture.library.join("source");
    fs::create_dir_all(source.join("nested/empty")).unwrap();
    fs::write(source.join("nested/file.txt"), b"cross-device content").unwrap();
    let mut settings = fixture.engine.settings().unwrap();
    settings.path_mappings = vec![PathMapping {
        remote: "/media".into(),
        local: destination.path().to_string_lossy().into(),
    }];
    fixture.engine.save_settings(settings).unwrap();
    let root = fixture.root();
    let target = fixture
        .engine
        .storage_roots()
        .unwrap()
        .into_iter()
        .find(|root| root.id == "download:legacy:0")
        .unwrap();
    let entry = fixture
        .list("")
        .entries
        .into_iter()
        .find(|entry| entry.name == "source")
        .unwrap();
    let review = fixture
        .engine
        .preview_storage_transfer(StorageTransferRequest {
            source: StorageFileDownloadRequest {
                root_id: root.id,
                root_revision: root.revision,
                path: entry.path,
                revision: entry.revision,
            },
            target: StorageTransferTarget {
                root_id: target.id,
                root_revision: target.revision,
                directory: String::new(),
                name: "moved".into(),
            },
            mode: StorageTransferMode::Move,
        })
        .await
        .unwrap();
    let job = fixture
        .engine
        .execute_storage_transfer(review)
        .await
        .unwrap();
    let completed = finished(&fixture.engine, &job.id).await;
    assert_eq!(completed.state, "completed", "{}", completed.detail);
    assert_eq!(
        fs::read(destination.path().join("moved/nested/file.txt")).unwrap(),
        b"cross-device content"
    );
    assert!(destination.path().join("moved/nested/empty").is_dir());
    assert!(!source.exists());
}

#[test]
fn roots_include_all_local_mappings_and_intake_but_not_remote_directories() {
    let fixture = Fixture::new();
    let one = fixture.base.join("mapped-one");
    let two = fixture.base.join("mapped-two");
    let source = fixture.base.join("intake");
    let destination = fixture.base.join("organized");
    for path in [&one, &two, &source, &destination] {
        fs::create_dir(path).unwrap();
    }
    let mut settings = fixture.engine.settings().unwrap();
    settings.path_mappings = vec![
        PathMapping {
            remote: "/remote/a".into(),
            local: one.to_string_lossy().into(),
        },
        PathMapping {
            remote: "/remote/b".into(),
            local: two.to_string_lossy().into(),
        },
    ];
    fixture.engine.save_settings(settings).unwrap();
    let intake = fixture
        .engine
        .save_intake_source(IntakeSource {
            name: "Approved videos".into(),
            source_path: source.to_string_lossy().into(),
            destination_path: destination.to_string_lossy().into(),
            ..Default::default()
        })
        .unwrap();
    let roots = fixture.engine.storage_roots().unwrap();
    assert_eq!(roots.len(), 4);
    assert!(roots
        .iter()
        .all(|root| root.available && !root.revision.is_empty()));
    assert!(roots.iter().any(|root| root.id == "download:legacy:1"));
    assert!(roots
        .iter()
        .any(|root| root.id == format!("intake:{}", intake.id)));
    assert!(!roots.iter().any(|root| root.path.contains("remote-only")));
}

#[test]
fn listing_is_sorted_and_does_not_admit_absolute_or_parent_paths() {
    let fixture = Fixture::new();
    fs::write(fixture.library.join("b.mkv"), b"video").unwrap();
    fs::write(fixture.library.join(".hidden"), b"hidden").unwrap();
    fs::create_dir(fixture.library.join("Z folder")).unwrap();
    let page = fixture.list("");
    assert!(!page.truncated);
    assert_eq!(page.entries.len(), 2);
    assert_eq!(page.entries[0].name, "Z folder");
    assert_eq!(page.entries[1].name, "b.mkv");
    assert!(!page.entries[1].revision.is_empty());
    for path in [
        "../profile",
        "a/../../profile",
        "/outside",
        "C:/outside",
        "a\\b",
    ] {
        let error = fixture
            .engine
            .storage_list(StorageListRequest {
                root_id: "library".into(),
                path: path.into(),
                show_hidden: true,
            })
            .unwrap_err();
        assert_eq!(error.code, "storage_path", "{path}");
    }
}

#[tokio::test]
async fn image_preview_is_bounded_typed_and_revision_guarded() {
    let fixture = Fixture::new();
    let mut bytes = Vec::new();
    image::DynamicImage::new_rgba8(2, 3)
        .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
        .unwrap();
    fs::write(fixture.library.join("poster.png"), &bytes).unwrap();
    let root = fixture.root();
    let entry = fixture
        .list("")
        .entries
        .into_iter()
        .find(|entry| entry.name == "poster.png")
        .unwrap();
    let request = StorageImagePreviewRequest {
        root_id: root.id.clone(),
        root_revision: root.revision.clone(),
        path: entry.path.clone(),
        revision: entry.revision.clone(),
    };
    let preview = fixture
        .engine
        .preview_storage_image(request.clone())
        .unwrap();
    assert_eq!(
        (preview.mime_type.as_str(), preview.width, preview.height),
        ("image/png", 2, 3)
    );
    use base64::Engine as _;
    assert_eq!(
        base64::engine::general_purpose::STANDARD
            .decode(preview.data)
            .unwrap(),
        bytes
    );
    let command = fixture
        .engine
        .execute(CommandRequest::PreviewStorageImage { request })
        .await
        .unwrap();
    assert_eq!(command["mime_type"], "image/png");
    fs::write(fixture.library.join("poster.png"), b"changed").unwrap();
    assert_eq!(
        fixture
            .engine
            .preview_storage_image(StorageImagePreviewRequest {
                root_id: root.id,
                root_revision: root.revision,
                path: entry.path,
                revision: entry.revision,
            })
            .unwrap_err()
            .code,
        "storage_changed"
    );
    fs::write(fixture.library.join("poster.txt"), b"not an image").unwrap();
    let text = fixture
        .list("")
        .entries
        .into_iter()
        .find(|entry| entry.name == "poster.txt")
        .unwrap();
    assert_eq!(
        fixture
            .engine
            .preview_storage_image(StorageImagePreviewRequest {
                root_id: fixture.root().id,
                root_revision: fixture.root().revision,
                path: text.path,
                revision: text.revision,
            })
            .unwrap_err()
            .code,
        "storage_image"
    );
}

#[tokio::test]
async fn file_download_is_bounded_typed_and_revision_guarded() {
    let fixture = Fixture::new();
    let bytes = b"downloadable metadata\nwith a stable revision".to_vec();
    fs::write(fixture.library.join("notes.txt"), &bytes).unwrap();
    let root = fixture.root();
    let entry = fixture
        .list("")
        .entries
        .into_iter()
        .find(|entry| entry.name == "notes.txt")
        .unwrap();
    let request = StorageFileDownloadRequest {
        root_id: root.id.clone(),
        root_revision: root.revision.clone(),
        path: entry.path.clone(),
        revision: entry.revision.clone(),
    };
    let download = fixture
        .engine
        .download_storage_file(request.clone())
        .unwrap();
    assert_eq!(
        (download.name.as_str(), download.mime_type.as_str()),
        ("notes.txt", "text/plain")
    );
    assert_eq!(download.size, bytes.len() as u64);
    use base64::Engine as _;
    assert_eq!(
        base64::engine::general_purpose::STANDARD
            .decode(download.data)
            .unwrap(),
        bytes
    );
    let command = fixture
        .engine
        .execute(CommandRequest::DownloadStorageFile { request })
        .await
        .unwrap();
    assert_eq!(command["name"], "notes.txt");
    fs::write(fixture.library.join("notes.txt"), b"changed").unwrap();
    assert_eq!(
        fixture
            .engine
            .download_storage_file(StorageFileDownloadRequest {
                root_id: root.id,
                root_revision: root.revision,
                path: entry.path,
                revision: entry.revision,
            })
            .unwrap_err()
            .code,
        "storage_changed"
    );
}

#[tokio::test]
async fn mkdir_and_rename_return_null_without_clobbering_files_or_directories() {
    let fixture = Fixture::new();
    let root = fixture.root();
    let result = fixture
        .engine
        .execute(CommandRequest::CreateStorageDirectory {
            request: StorageCreateDirectoryRequest {
                root_id: root.id.clone(),
                root_revision: root.revision.clone(),
                path: String::new(),
                name: "New folder".into(),
            },
        })
        .await
        .unwrap();
    assert!(result.is_null());
    fs::write(fixture.library.join("source.mkv"), b"source").unwrap();
    fs::write(fixture.library.join("occupied.mkv"), b"existing").unwrap();
    let entry = fixture
        .list("")
        .entries
        .into_iter()
        .find(|entry| entry.name == "source.mkv")
        .unwrap();
    let rename = |name: &str| StorageRenameRequest {
        root_id: root.id.clone(),
        root_revision: root.revision.clone(),
        path: entry.path.clone(),
        revision: entry.revision.clone(),
        name: name.into(),
    };
    let error = fixture
        .engine
        .rename_storage_entry(rename("occupied.mkv"))
        .unwrap_err();
    assert_eq!(error.code, "storage_exists");
    assert_eq!(
        fs::read(fixture.library.join("occupied.mkv")).unwrap(),
        b"existing"
    );
    let result = fixture
        .engine
        .execute(CommandRequest::RenameStorageEntry {
            request: rename("renamed.mkv"),
        })
        .await
        .unwrap();
    assert!(result.is_null());
    assert!(!fixture.library.join("source.mkv").exists());
    assert_eq!(
        fs::read(fixture.library.join("renamed.mkv")).unwrap(),
        b"source"
    );
    fs::create_dir(fixture.library.join("Another folder")).unwrap();
    let folder = fixture
        .list("")
        .entries
        .into_iter()
        .find(|entry| entry.name == "New folder")
        .unwrap();
    assert_eq!(
        fixture
            .engine
            .rename_storage_entry(StorageRenameRequest {
                root_id: root.id,
                root_revision: root.revision,
                path: folder.path,
                revision: folder.revision,
                name: "Another folder".into(),
            })
            .unwrap_err()
            .code,
        "storage_exists"
    );
    assert!(fixture.library.join("New folder").is_dir());
    assert!(fixture.library.join("Another folder").is_dir());
}

#[test]
fn stale_root_and_file_revisions_reject_mutations() {
    let fixture = Fixture::new();
    fs::write(fixture.library.join("video.mkv"), b"original").unwrap();
    let old_root = fixture.root();
    let entry = fixture.list("").entries.remove(0);
    fs::write(fixture.library.join("video.mkv"), b"changed video contents").unwrap();
    assert_eq!(
        fixture
            .engine
            .rename_storage_entry(StorageRenameRequest {
                root_id: old_root.id.clone(),
                root_revision: old_root.revision.clone(),
                path: entry.path,
                revision: entry.revision,
                name: "renamed.mkv".into(),
            })
            .unwrap_err()
            .code,
        "storage_changed"
    );
    fs::rename(&fixture.library, fixture.base.join("original-library")).unwrap();
    fs::create_dir(&fixture.library).unwrap();
    assert_eq!(
        fixture
            .engine
            .create_storage_directory(StorageCreateDirectoryRequest {
                root_id: old_root.id,
                root_revision: old_root.revision,
                path: String::new(),
                name: "new".into(),
            })
            .unwrap_err()
            .code,
        "storage_changed"
    );
    assert!(!fixture.library.join("new").exists());
}

#[test]
fn configured_roots_and_profile_trees_are_protected() {
    let fixture = Fixture::new();
    fs::create_dir_all(fixture.library.join("parent/configured")).unwrap();
    let mut settings = fixture.engine.settings().unwrap();
    settings.path_mappings.push(PathMapping {
        remote: "/mapped".into(),
        local: fixture
            .library
            .join("parent/configured")
            .to_string_lossy()
            .into(),
    });
    fixture.engine.save_settings(settings).unwrap();
    for path in ["", "parent", "parent/configured"] {
        assert_eq!(
            fixture
                .engine
                .preview_storage_delete(StorageListRequest {
                    root_id: "library".into(),
                    path: path.into(),
                    show_hidden: false,
                })
                .unwrap_err()
                .code,
            "storage_protected"
        );
    }
    let mut settings = fixture.engine.settings().unwrap();
    settings.library_path = fixture.base.to_string_lossy().into();
    fixture.engine.save_settings(settings).unwrap();
    assert!(
        !fixture.root().available,
        "An ancestor of the profile must be unavailable"
    );
    settings = fixture.engine.settings().unwrap();
    settings.library_path = fixture
        .base
        .join("profile/plugins")
        .to_string_lossy()
        .into();
    fixture.engine.save_settings(settings).unwrap();
    assert!(
        !fixture.root().available,
        "A profile descendant must be unavailable"
    );
}

#[cfg(windows)]
#[test]
fn alternate_case_paths_cannot_rename_or_delete_configured_roots_or_their_parents() {
    let fixture = Fixture::new();
    fs::create_dir_all(fixture.library.join("Parent/Configured")).unwrap();
    let mut settings = fixture.engine.settings().unwrap();
    settings.path_mappings.push(PathMapping {
        remote: "/mapped".into(),
        local: fixture
            .library
            .join("Parent/Configured")
            .to_string_lossy()
            .into(),
    });
    fixture.engine.save_settings(settings).unwrap();
    for path in ["Parent", "parent", "Parent/Configured", "parent/configured"] {
        fixture.assert_protected(path);
    }
    assert!(fixture.engine.db.list::<Job>("jobs").unwrap().is_empty());
}

#[test]
fn missing_configured_roots_protect_normalized_ancestors_without_protecting_prefix_siblings() {
    let fixture = Fixture::new();
    fs::create_dir(fixture.library.join("Parent")).unwrap();
    fs::create_dir(fixture.library.join("ParentSibling")).unwrap();
    fs::write(fixture.library.join("ParentSibling/keep.mkv"), b"retained").unwrap();
    let mut settings = fixture.engine.settings().unwrap();
    settings.path_mappings.push(PathMapping {
        remote: "/mapped".into(),
        local: fixture
            .library
            .join("Absent/../Parent/MissingConfigured")
            .to_string_lossy()
            .into(),
    });
    fixture.engine.save_settings(settings).unwrap();
    assert!(
        !fixture
            .engine
            .storage_roots()
            .unwrap()
            .into_iter()
            .find(|root| root.id == "download:legacy:0")
            .unwrap()
            .available
    );
    fixture.assert_protected("Parent");
    assert_eq!(fixture.review("ParentSibling").files, 1);
    let entry = fixture
        .list("")
        .entries
        .into_iter()
        .find(|entry| entry.name == "ParentSibling")
        .unwrap();
    let root = fixture.root();
    fixture
        .engine
        .rename_storage_entry(StorageRenameRequest {
            root_id: root.id,
            root_revision: root.revision,
            path: entry.path,
            revision: entry.revision,
            name: "RenamedSibling".into(),
        })
        .unwrap();
    assert_eq!(
        fs::read(fixture.library.join("RenamedSibling/keep.mkv")).unwrap(),
        b"retained"
    );
}

#[test]
fn missing_intake_destinations_continue_to_protect_their_existing_ancestors() {
    let fixture = Fixture::new();
    let source = fixture.base.join("intake-source");
    let destination = fixture.library.join("DestinationParent/Configured");
    fs::create_dir(&source).unwrap();
    fs::create_dir_all(&destination).unwrap();
    fixture
        .engine
        .save_intake_source(IntakeSource {
            name: "Destination protection".into(),
            source_path: source.to_string_lossy().into(),
            destination_path: destination.to_string_lossy().into(),
            ..Default::default()
        })
        .unwrap();
    fs::remove_dir(&destination).unwrap();
    fixture.assert_protected("DestinationParent");
}

#[cfg(any(unix, windows))]
#[test]
fn unavailable_alias_roots_protect_their_projected_targets_with_missing_suffixes() {
    let fixture = Fixture::new();
    let target = fixture.library.join("AliasParent");
    let alias = fixture.base.join("configured-alias");
    fs::create_dir(&target).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&target, &alias).unwrap();
    #[cfg(windows)]
    {
        use std::{os::windows::process::CommandExt, process::Command};
        let output = Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&alias)
            .arg(&target)
            .creation_flags(0x08000000)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let mut settings = fixture.engine.settings().unwrap();
    settings.path_mappings.push(PathMapping {
        remote: "/mapped".into(),
        local: alias.join("MissingConfigured").to_string_lossy().into(),
    });
    fixture.engine.save_settings(settings).unwrap();
    fixture.assert_protected("AliasParent");
    assert!(target.exists());
}

#[tokio::test]
async fn delete_requires_confirmation_and_a_matching_complete_review() {
    let fixture = Fixture::new();
    fs::create_dir(fixture.library.join("movie")).unwrap();
    fs::write(fixture.library.join("movie/video.mkv"), b"video").unwrap();
    let review = fixture.review("movie");
    assert_eq!(review.files, 1);
    assert_eq!(review.directories, 1);
    let mut request = deletion(review);
    request.confirmed = false;
    assert_eq!(
        fixture
            .engine
            .delete_storage_entry(request.clone())
            .unwrap_err()
            .code,
        "storage_confirmation"
    );
    request.confirmed = true;
    fs::write(fixture.library.join("movie/unreviewed.mkv"), b"new").unwrap();
    let job = fixture.engine.delete_storage_entry(request).unwrap();
    let result = finished(&fixture.engine, &job.id).await;
    assert_eq!(result.state, "failed");
    assert!(result.detail.contains("changed"));
    assert!(fixture.library.join("movie/video.mkv").is_file());
    assert!(fixture.library.join("movie/unreviewed.mkv").is_file());
}

#[tokio::test]
async fn deletion_cancels_before_start_and_serializes_other_mutations() {
    let fixture = Fixture::new();
    fs::write(fixture.library.join("retained.mkv"), b"retained").unwrap();
    let entry = fixture.list("").entries.remove(0);
    let root = fixture.root();
    // The task does not run until this current-thread test yields. Its permit
    // already protects the accepted job from simultaneous organizer mutations.
    let job = fixture
        .engine
        .delete_storage_entry(deletion(fixture.review("retained.mkv")))
        .unwrap();
    assert_eq!(
        fixture
            .engine
            .create_storage_directory(StorageCreateDirectoryRequest {
                root_id: root.id.clone(),
                root_revision: root.revision.clone(),
                path: String::new(),
                name: "blocked".into(),
            })
            .unwrap_err()
            .code,
        "busy"
    );
    assert_eq!(
        fixture
            .engine
            .rename_storage_entry(StorageRenameRequest {
                root_id: root.id,
                root_revision: root.revision,
                path: entry.path,
                revision: entry.revision,
                name: "blocked.mkv".into(),
            })
            .unwrap_err()
            .code,
        "busy"
    );
    fixture.engine.cancel_job(&job.id).unwrap();
    assert_eq!(finished(&fixture.engine, &job.id).await.state, "cancelled");
    assert_eq!(
        fs::read(fixture.library.join("retained.mkv")).unwrap(),
        b"retained"
    );
    assert!(!fixture.library.join("blocked").exists());
}

#[tokio::test]
async fn reviewed_deletion_is_a_durable_job_and_restart_never_replays_it() {
    let fixture = Fixture::new();
    fs::create_dir_all(fixture.library.join("movie/subtitles")).unwrap();
    fs::write(fixture.library.join("movie/video.mkv"), b"video").unwrap();
    fs::write(fixture.library.join("movie/subtitles/en.srt"), b"subtitle").unwrap();
    let job: Job = serde_json::from_value(
        fixture
            .engine
            .execute(CommandRequest::DeleteStorageEntry {
                request: deletion(fixture.review("movie")),
            })
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(job.kind, "storage_delete");
    assert_eq!(finished(&fixture.engine, &job.id).await.state, "completed");
    assert!(!fixture.library.join("movie").exists());
    assert!(fixture
        .engine
        .db
        .get::<StorageDeleteRequest>("storage_deletions", &job.id)
        .unwrap()
        .is_some());
    fs::write(
        fixture.library.join("retained.mkv"),
        b"must survive restart",
    )
    .unwrap();
    let request = deletion(fixture.review("retained.mkv"));
    let mut interrupted = job;
    interrupted.id = "interrupted-storage-delete".into();
    interrupted.state = "running".into();
    fixture
        .engine
        .db
        .put("jobs", &interrupted.id, &interrupted)
        .unwrap();
    fixture
        .engine
        .db
        .put("storage_deletions", &interrupted.id, &request)
        .unwrap();
    let profile = fixture.base.join("profile");
    let reopened = Engine::with_vault(&profile, Arc::new(EmptyVault)).unwrap();
    assert_eq!(
        reopened
            .db
            .get::<Job>("jobs", &interrupted.id)
            .unwrap()
            .unwrap()
            .state,
        "interrupted"
    );
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(fixture.library.join("retained.mkv").is_file());
}

#[test]
fn storage_request_models_reject_unknown_fields_and_require_review_tokens() {
    assert!(serde_json::from_value::<StorageDeleteRequest>(json!({
        "root_id": "library", "root_revision": "root", "path": "video.mkv", "confirmed": true,
    }))
    .is_err());
    assert!(serde_json::from_value::<StorageListRequest>(json!({
        "root_id": "library", "remote_path": "/outside",
    }))
    .is_err());
}

#[cfg(unix)]
#[test]
fn symlinks_and_nonportable_names_are_visible_but_not_mutable() {
    use std::os::unix::fs::symlink;
    let fixture = Fixture::new();
    let outside = fixture.base.join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("keep.mkv"), b"outside").unwrap();
    symlink(&outside, fixture.library.join("linked")).unwrap();
    fs::write(fixture.library.join("not:portable.mkv"), b"not portable").unwrap();
    let page = fixture.list("");
    assert!(page.entries.iter().all(|entry| entry.revision.is_empty()));
    assert_eq!(
        fixture
            .engine
            .preview_storage_delete(StorageListRequest {
                root_id: "library".into(),
                path: "linked".into(),
                show_hidden: false,
            })
            .unwrap_err()
            .code,
        "storage_link"
    );
    assert!(outside.join("keep.mkv").is_file());
}

#[cfg(windows)]
#[test]
fn junctions_are_visible_but_cannot_be_traversed_or_deleted() {
    use std::{os::windows::process::CommandExt, process::Command};
    let fixture = Fixture::new();
    let outside = fixture.base.join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("keep.mkv"), b"outside").unwrap();
    let junction = fixture.library.join("linked");
    let output = Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(&junction)
        .arg(&outside)
        .creation_flags(0x08000000)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let entry = fixture.list("").entries.remove(0);
    assert!(matches!(entry.kind, StorageEntryKind::Symlink));
    assert!(entry.revision.is_empty());
    assert_eq!(
        fixture
            .engine
            .preview_storage_delete(StorageListRequest {
                root_id: "library".into(),
                path: "linked".into(),
                show_hidden: false,
            })
            .unwrap_err()
            .code,
        "storage_link"
    );
    assert!(outside.join("keep.mkv").is_file());
}

#[tokio::test]
async fn large_file_uses_chunked_export_job_beyond_inline_limit() {
    let fixture = Fixture::new();
    let bytes = vec![0x5A_u8; (INLINE_DOWNLOAD_LIMIT as usize) + 64];
    fs::write(fixture.library.join("large.bin"), &bytes).unwrap();
    let root = fixture.root();
    let entry = fixture
        .list("")
        .entries
        .into_iter()
        .find(|entry| entry.name == "large.bin")
        .unwrap();
    let request = StorageFileDownloadRequest {
        root_id: root.id.clone(),
        root_revision: root.revision.clone(),
        path: entry.path.clone(),
        revision: entry.revision.clone(),
    };
    assert_eq!(
        fixture
            .engine
            .download_storage_file(request.clone())
            .unwrap_err()
            .code,
        "storage_download_size"
    );
    let job = fixture.engine.start_storage_file_export(request).unwrap();
    assert_eq!(job.kind, "storage_export");
    let completed = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let latest = fixture
                .engine
                .db
                .get::<Job>("jobs", &job.id)
                .unwrap()
                .unwrap();
            if latest.state != "running" && latest.state != "queued" {
                break latest;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("export job timed out");
    assert_eq!(completed.state, "completed");
    let manifest = fixture.engine.storage_export_manifest(&job.id).unwrap();
    assert_eq!(manifest.name, "large.bin");
    assert_eq!(manifest.size, bytes.len() as u64);
    assert!(manifest.chunk_count >= 2);
    let mut assembled = Vec::with_capacity(bytes.len());
    for index in 0..manifest.chunk_count {
        let chunk = fixture
            .engine
            .read_storage_export_chunk(StorageExportChunkRequest {
                job_id: job.id.clone(),
                index,
            })
            .unwrap();
        assert_eq!(chunk.index, index);
        assert_eq!(chunk.total, manifest.chunk_count);
        use base64::Engine as _;
        assembled.extend(
            base64::engine::general_purpose::STANDARD
                .decode(chunk.data)
                .unwrap(),
        );
        if index + 1 == manifest.chunk_count {
            assert!(chunk.complete);
        }
    }
    assert_eq!(assembled, bytes);
    assert_eq!(
        fixture
            .engine
            .storage_export_manifest(&job.id)
            .unwrap_err()
            .code,
        "storage_export"
    );
    assert_eq!(INLINE_DOWNLOAD_LIMIT, 16 * 1024 * 1024);
    assert_eq!(MAX_EXPORT_BYTES, 512 * 1024 * 1024);
    assert_eq!(EXPORT_CHUNK_BYTES, 8 * 1024 * 1024);
}
