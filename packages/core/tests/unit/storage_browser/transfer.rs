use super::*;
use crate::vault::Vault;

struct EmptyVault;

impl Vault for EmptyVault {
    fn get(&self, _: &str) -> Result<String> {
        Err(AppError::new("credentials", "No fixture credential"))
    }

    fn set(&self, _: &str, _: &str) -> Result<()> {
        panic!("Storage transfers must not write credentials")
    }
}

#[tokio::test]
async fn cross_device_fallback_preserves_source_on_collision_and_moves_after_publication() {
    let temporary = tempfile::tempdir().unwrap();
    let library = temporary.path().join("library");
    let original = library.join("source/media");
    fs::create_dir_all(original.parent().unwrap()).unwrap();
    fs::write(&original, b"reviewed data").unwrap();
    let engine =
        Engine::with_vault(&temporary.path().join("profile"), Arc::new(EmptyVault)).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.library_path = library.to_string_lossy().into();
    engine.save_settings(settings).unwrap();
    let (root, path) = engine.storage_root("library", None).unwrap();
    let request = StorageTransferRequest {
        source: StorageFileDownloadRequest {
            root_id: root.id.clone(),
            root_revision: root.revision.clone(),
            path: "source".into(),
            revision: filesystem::signature(&path.join("source")).unwrap(),
        },
        target: StorageTransferTarget {
            root_id: root.id,
            root_revision: root.revision,
            directory: String::new(),
            name: "destination".into(),
        },
        mode: StorageTransferMode::Move,
    };
    let (target, identity) = engine.transfer_target(&request.target).unwrap();
    let flag = AtomicBool::new(false);
    let (source, snapshot) = engine
        .directory_transfer_source(&request, &target, &flag)
        .unwrap()
        .unwrap();
    let review = engine.preview_storage_transfer(request).await.unwrap();
    let cross_device = || {
        Err(AppError::new(
            "storage_cross_device",
            "Fixture device boundary",
        ))
    };
    let error = engine
        .perform_directory_transfer(
            &review,
            &source,
            (&target, &identity),
            &snapshot,
            &flag,
            |_, target| {
                fs::create_dir(target)?;
                fs::write(target.join("existing"), b"untouched")?;
                cross_device()
            },
        )
        .unwrap_err();
    assert_eq!(error.code, "storage_exists");
    assert_eq!(fs::read(&original).unwrap(), b"reviewed data");
    assert_eq!(fs::read(target.join("existing")).unwrap(), b"untouched");
    fs::remove_file(target.join("existing")).unwrap();
    fs::remove_dir(&target).unwrap();
    engine
        .perform_directory_transfer(
            &review,
            &source,
            (&target, &identity),
            &snapshot,
            &flag,
            |_, _| cross_device(),
        )
        .unwrap();
    assert_eq!(fs::read(target.join("media")).unwrap(), b"reviewed data");
    assert!(!original.exists());
    assert!(!source.exists());
}
