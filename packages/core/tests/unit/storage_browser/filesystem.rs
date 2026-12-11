use super::*;
use tempfile::tempdir;

#[test]
fn deletion_rejects_directory_replacement_after_children_are_removed() {
    let temporary = tempdir().unwrap();
    let root = temporary.path().canonicalize().unwrap();
    let target = root.join("reviewed");
    fs::create_dir(&target).unwrap();
    fs::write(target.join("video.mkv"), b"reviewed").unwrap();
    let relative = Path::new("reviewed");
    let flag = AtomicBool::new(false);
    let snapshot = tree(&root, relative, &flag).unwrap();
    let error = remove_reviewed(&root, relative, &snapshot, &flag, |completed| {
        if completed == 1 {
            fs::rename(&target, root.join("original"))?;
            fs::create_dir(&target)?;
        }
        Ok(())
    })
    .unwrap_err();
    assert_eq!(error.code, "storage_changed");
    assert!(target.is_dir(), "An unreviewed replacement must survive");
    assert!(root.join("original").is_dir());
}

#[test]
fn new_unreviewed_files_survive_directory_deletion() {
    let temporary = tempdir().unwrap();
    let root = temporary.path().canonicalize().unwrap();
    let target = root.join("reviewed");
    fs::create_dir(&target).unwrap();
    fs::write(target.join("video.mkv"), b"reviewed").unwrap();
    let relative = Path::new("reviewed");
    let flag = AtomicBool::new(false);
    let snapshot = tree(&root, relative, &flag).unwrap();
    assert!(
        remove_reviewed(&root, relative, &snapshot, &flag, |completed| {
            if completed == 1 {
                fs::write(target.join("new.mkv"), b"unreviewed")?;
            }
            Ok(())
        })
        .is_err()
    );
    assert_eq!(fs::read(target.join("new.mkv")).unwrap(), b"unreviewed");
}

#[test]
fn cancellation_stops_before_next_unlink_and_preserves_remaining_entries() {
    let temporary = tempdir().unwrap();
    let root = temporary.path().canonicalize().unwrap();
    let target = root.join("reviewed");
    fs::create_dir(&target).unwrap();
    fs::write(target.join("a.mkv"), b"first").unwrap();
    fs::write(target.join("z.mkv"), b"last").unwrap();
    let relative = Path::new("reviewed");
    let flag = AtomicBool::new(false);
    let snapshot = tree(&root, relative, &flag).unwrap();
    let error = remove_reviewed(&root, relative, &snapshot, &flag, |_| {
        flag.store(true, Ordering::Relaxed);
        Ok(())
    })
    .unwrap_err();
    assert_eq!(error.code, "cancelled");
    assert!(target.join("a.mkv").exists());
    assert!(!target.join("z.mkv").exists());
    assert!(target.is_dir());
}
