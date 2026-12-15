use moviepilot_core::db::Database;
use serde_json::Value;

pub fn payload_for_event(db: &Database, event_id: &str) -> Value {
    db.scan_events_after(0, None, usize::MAX)
        .unwrap()
        .into_iter()
        .find(|(event, _)| event.event_id == event_id)
        .and_then(|(_, payload)| payload)
        .unwrap_or_else(|| panic!("missing workflow event payload for {event_id}"))
}
