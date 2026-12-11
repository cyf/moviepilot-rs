use super::*;
use crate::music::organization::journal::{identity, identity_for_file};
#[test]
fn replacing_an_owned_stage_with_a_source_hardlink_is_rejected_before_writing() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("source.flac");
    let stage = root.path().join("payload");
    let bytes = include_bytes!("../../../fixtures/audio/flac-16-44100.flac");
    fs::write(&source, bytes).unwrap();
    fs::copy(&source, &stage).unwrap();
    let flag = AtomicBool::new(false);
    let staged_identity = identity(&stage).unwrap();
    let source_identity = identity(&source).unwrap();
    let mut native = Native::read(&stage, &flag).unwrap();
    let changes = vec![MusicTagChange {
        field: "title".into(),
        before: Vec::new(),
        after: vec!["Must never reach source".into()],
    }];
    native
        .apply(
            &changes,
            &Expected {
                fields: BTreeMap::new(),
                performers: Vec::new(),
            },
            None,
        )
        .unwrap();
    fs::remove_file(&stage).unwrap();
    fs::hard_link(&source, &stage).unwrap();
    assert!(identity_for_file(&fs::File::open(&stage).unwrap()).unwrap() == source_identity);
    assert_eq!(
        native
            .save(
                &stage,
                &flag,
                &staged_identity,
                &source_identity,
                &changes,
                false
            )
            .unwrap_err()
            .code,
        "music_tagging_journal"
    );
    assert_eq!(fs::read(&source).unwrap(), bytes);
}

#[test]
fn cancellation_after_owned_copy_preserves_original_and_explicit_retry_and_discard_work() {
    use super::super::journal::{Proof, Replacement};
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("download.flac");
    let destination = root.path().join("library.flac");
    let bytes = include_bytes!("../../../fixtures/audio/flac-16-44100.flac");
    fs::write(&source, bytes).unwrap();
    fs::hard_link(&source, &destination).unwrap();
    let flag = AtomicBool::new(false);
    let old = Proof::capture(&destination, &flag).unwrap();
    let replacement = Replacement::new(&destination, "cancellation-contract", old.clone()).unwrap();
    let prepared = replacement.prepare(&destination, &flag).unwrap();
    let mut native = Native::read(&replacement.payload(), &flag).unwrap();
    let changes = vec![MusicTagChange {
        field: "title".into(),
        before: Vec::new(),
        after: vec!["Reviewed retry".into()],
    }];
    native
        .apply(
            &changes,
            &Expected {
                fields: BTreeMap::new(),
                performers: Vec::new(),
            },
            None,
        )
        .unwrap();
    flag.store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(native
        .save(
            &replacement.payload(),
            &flag,
            &prepared,
            &old.identity,
            &changes,
            false
        )
        .is_err());
    assert_eq!(fs::read(&source).unwrap(), bytes);
    assert_eq!(fs::read(&destination).unwrap(), bytes);
    replacement.owned().unwrap();
    assert_eq!(fs::read(replacement.payload()).unwrap(), bytes);
    flag.store(false, std::sync::atomic::Ordering::Relaxed);
    native
        .save(
            &replacement.payload(),
            &flag,
            &prepared,
            &old.identity,
            &changes,
            false,
        )
        .unwrap();
    assert_ne!(fs::read(replacement.payload()).unwrap(), bytes);
    old.check(&destination, &flag).unwrap();
    assert_eq!(fs::read(&source).unwrap(), bytes);
    replacement.discard().unwrap();
    assert!(!Path::new(&replacement.directory).exists());
    assert_eq!(fs::read(&destination).unwrap(), bytes);
}
