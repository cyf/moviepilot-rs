use super::*;
use std::{
    fs,
    io::{Read, Write},
};
#[test]
fn cancellation_and_deadline_stop_reads_writes_and_truncation_without_modification() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("stage");
    fs::write(&path, b"unchanged audio").unwrap();
    let flag = AtomicBool::new(false);
    let mut file = CheckedFile::new(
        fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .unwrap(),
        &flag,
    )
    .unwrap();
    flag.store(true, Ordering::Relaxed);
    assert!(file.read(&mut [0; 1]).is_err());
    assert!(file.write(b"changed").is_err());
    assert!(file.truncate(0).is_err());
    assert_eq!(fs::read(&path).unwrap(), b"unchanged audio");
    flag.store(false, Ordering::Relaxed);
    file.deadline = Instant::now() - Duration::from_secs(1);
    assert!(file.read(&mut [0; 1]).is_err());
    assert!(file.write(b"changed").is_err());
    assert!(file.truncate(0).is_err());
    assert_eq!(fs::read(path).unwrap(), b"unchanged audio");
}
#[test]
fn oversized_sparse_files_are_rejected_before_parser_allocation() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("oversized");
    let file = File::create(&path).unwrap();
    file.set_len(MAX_FILE_BYTES + 1).unwrap();
    let flag = AtomicBool::new(false);
    assert_eq!(
        CheckedFile::new(file, &flag).err().unwrap().code,
        "music_tagging_limit"
    );
}
