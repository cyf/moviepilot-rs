use moviepilot_core::db::Database;
use serde_json::Value;

pub fn events_with_prefix(db: &Database, prefix: &str) -> usize {
    db.scan_events_after(0, None, usize::MAX)
        .unwrap()
        .into_iter()
        .filter(|(event, _)| event.event_id.starts_with(prefix))
        .count()
}

pub fn collection_len(db: &Database, collection: &str) -> usize {
    db.list::<Value>(collection).unwrap().len()
}
