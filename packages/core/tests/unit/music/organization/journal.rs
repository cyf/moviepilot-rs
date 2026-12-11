use super::*;
use tempfile::tempdir;

#[cfg(windows)]
#[test]
fn hardlink_publication_preserves_source_attributes_on_collision_and_success() {
    use std::os::windows::{ffi::OsStrExt, fs::MetadataExt};

    const READONLY: u32 = 0x1;
    const HIDDEN: u32 = 0x2;
    const ARCHIVE: u32 = 0x20;
    #[link(name = "kernel32")]
    extern "system" {
        fn SetFileAttributesW(path: *const u16, attributes: u32) -> i32;
    }
    struct ReadonlyCleanup {
        path: PathBuf,
        identity: FileIdentity,
    }
    impl Drop for ReadonlyCleanup {
        fn drop(&mut self) {
            // Only clear readonly on this test's original file, including its
            // own hardlinks, so TempDir can clean up even after an assertion.
            if identity(&self.path).as_ref().ok() == Some(&self.identity) {
                if let Ok(meta) = fs::metadata(&self.path) {
                    let native_path: Vec<_> =
                        self.path.as_os_str().encode_wide().chain(Some(0)).collect();
                    // This test-owned, identity-checked file remains hidden
                    // and archived; only readonly is cleared for deletion.
                    let _ = unsafe {
                        SetFileAttributesW(native_path.as_ptr(), meta.file_attributes() & !READONLY)
                    };
                }
            }
        }
    }

    let root = tempdir().unwrap();
    let source = root.path().join("source.flac");
    let destination = root.path().join("organized.flac");
    let original = b"immutable audio and tags";
    fs::write(&source, original).unwrap();
    let source_identity = identity(&source).unwrap();
    let _cleanup = ReadonlyCleanup {
        path: source.clone(),
        identity: source_identity.clone(),
    };
    let native_source: Vec<_> = source.as_os_str().encode_wide().chain(Some(0)).collect();
    // The test-owned path buffer is null-terminated and valid for the call.
    assert_ne!(
        unsafe { SetFileAttributesW(native_source.as_ptr(), READONLY | HIDDEN | ARCHIVE) },
        0,
        "{}",
        std::io::Error::last_os_error()
    );
    let source_attributes = fs::metadata(&source).unwrap().file_attributes();
    assert_eq!(
        source_attributes & (READONLY | HIDDEN | ARCHIVE),
        READONLY | HIDDEN | ARCHIVE
    );
    let flag = AtomicBool::new(false);
    let mut stage = Stage::new(&destination, "hardlink-attributes-contract").unwrap();
    stage.prepare(&source, &flag).unwrap();
    assert_eq!(stage.method, Some(MusicTransferMethod::Hardlink));
    assert!(identity(&stage.payload()).unwrap() == source_identity);

    fs::write(&destination, b"existing destination").unwrap();
    let existing_identity = identity(&destination).unwrap();
    let existing_attributes = fs::metadata(&destination).unwrap().file_attributes();
    assert_eq!(
        stage.publish(&destination, &flag).unwrap_err().code,
        "music_organization_collision"
    );
    assert_eq!(fs::read(&source).unwrap(), original);
    assert!(identity(&source).unwrap() == source_identity);
    assert_eq!(
        fs::metadata(&source).unwrap().file_attributes(),
        source_attributes
    );
    assert!(identity(&stage.payload()).unwrap() == source_identity);
    assert_eq!(fs::read(&destination).unwrap(), b"existing destination");
    assert!(identity(&destination).unwrap() == existing_identity);
    assert_eq!(
        fs::metadata(&destination).unwrap().file_attributes(),
        existing_attributes
    );

    fs::remove_file(&destination).unwrap();
    stage.publish(&destination, &flag).unwrap();
    stage.verify(&destination, &flag).unwrap();
    assert!(!stage.payload().exists());
    assert_eq!(fs::read(&source).unwrap(), original);
    assert_eq!(fs::read(&destination).unwrap(), original);
    assert!(identity(&source).unwrap() == source_identity);
    assert!(identity(&destination).unwrap() == source_identity);
    assert_eq!(
        fs::metadata(&source).unwrap().file_attributes(),
        source_attributes
    );
    assert_eq!(
        fs::metadata(&destination).unwrap().file_attributes(),
        source_attributes
    );
    stage.cleanup();
    assert!(!Path::new(&stage.directory).exists());
}

#[test]
fn failed_source_hardlinks_copy_and_publish_exclusively_without_source_mutation() {
    let root = tempdir().unwrap();
    let source = root.path().join("source.flac");
    let destination = root.path().join("organized.flac");
    fs::write(&source, b"immutable audio and tags").unwrap();
    let mut stage = Stage::new(&destination, "copy-contract").unwrap();
    let flag = AtomicBool::new(false);
    stage
        .prepare_with(
            &source,
            &flag,
            |_, _| Err(std::io::ErrorKind::CrossesDevices.into()),
            |_| {},
        )
        .unwrap();
    assert_eq!(stage.method, Some(MusicTransferMethod::Copy));
    assert!(identity(&source).unwrap() != identity(&stage.payload()).unwrap());
    fs::write(&destination, b"existing destination").unwrap();
    assert_eq!(
        stage.publish(&destination, &flag).unwrap_err().code,
        "music_organization_collision"
    );
    assert_eq!(fs::read(&destination).unwrap(), b"existing destination");
    assert!(stage.payload().exists());
    fs::remove_file(&destination).unwrap();
    stage.publish(&destination, &flag).unwrap();
    stage.verify(&destination, &flag).unwrap();
    assert_eq!(fs::read(&destination).unwrap(), b"immutable audio and tags");
    assert_eq!(fs::read(&source).unwrap(), b"immutable audio and tags");
    stage.cleanup();
    assert!(!Path::new(&stage.directory).exists());
    assert!(source.exists());
}

#[test]
fn cancellation_during_copy_keeps_owned_partial_stage_and_a_reviewed_retry_replaces_only_it() {
    let root = tempdir().unwrap();
    let source = root.path().join("source.flac");
    let destination = root.path().join("organized.flac");
    let original = vec![0x5a; 256 * 1024];
    fs::write(&source, &original).unwrap();
    let flag = AtomicBool::new(false);
    let mut stage = Stage::new(&destination, "cancel-copy-contract").unwrap();
    let result = stage.prepare_with(
        &source,
        &flag,
        |_, _| Err(std::io::ErrorKind::CrossesDevices.into()),
        |_| flag.store(true, Ordering::Relaxed),
    );
    assert_eq!(result.unwrap_err().code, "cancelled");
    let partial = fs::metadata(stage.payload()).unwrap().len();
    assert!(partial > 0 && partial < original.len() as u64);
    assert!(!destination.exists());
    assert_eq!(fs::read(&source).unwrap(), original);
    flag.store(false, Ordering::Relaxed);
    stage
        .prepare_with(
            &source,
            &flag,
            |_, _| Err(std::io::ErrorKind::CrossesDevices.into()),
            |_| {},
        )
        .unwrap();
    assert_eq!(stage.method, Some(MusicTransferMethod::Copy));
    stage.publish(&destination, &flag).unwrap();
    assert_eq!(fs::read(&destination).unwrap(), original);
    assert_eq!(fs::read(&source).unwrap(), original);
    stage.cleanup();
}

#[cfg(unix)]
#[test]
fn a_linked_destination_ancestor_cannot_redirect_exclusive_publication() {
    let root = tempdir().unwrap();
    let outside = tempdir().unwrap();
    std::os::unix::fs::symlink(outside.path(), root.path().join("Artist")).unwrap();
    assert_eq!(
        collision(root.path(), "Artist/Album/track.flac")
            .unwrap_err()
            .code,
        "unsafe_path"
    );
    assert!(fs::read_dir(outside.path()).unwrap().next().is_none());
}
