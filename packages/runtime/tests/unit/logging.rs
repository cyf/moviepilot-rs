use super::*;
#[test]
fn daily_logs_append_to_private_files_and_reopen_after_rotation() {
    let root = tempfile::tempdir().unwrap();
    let logs = root.path().join("logs");
    let mut writer = DailyWriter::new(&logs).unwrap();
    writer.write_all(b"first\n").unwrap();
    writer.date = "earlier-day".into();
    writer.file = private::append(&logs.join("daemon.earlier-day.log")).unwrap();
    writer.write_all(b"second\n").unwrap();
    writer.flush().unwrap();
    let path = logs.join(format!("daemon.{}.log", writer.date));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "first\nsecond\n");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(
            std::fs::metadata(logs).unwrap().permissions().mode() & 0o777,
            0o700
        );
    }
}
