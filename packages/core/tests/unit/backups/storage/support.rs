use super::*;

pub fn create(
    source: &crate::db::Database,
    root: &Path,
    policy: &BackupPolicy,
    trigger: BackupTrigger,
    at: DateTime<Utc>,
    cancelled: Arc<AtomicBool>,
) -> Result<BackupOutcome> {
    create_at(source, root, None, policy, trigger, at, cancelled)
}
