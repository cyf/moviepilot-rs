use super::*;

#[test]
fn interval_metadata_is_bounded_and_non_interval_services_are_ignored() {
    assert_eq!(
        interval_seconds(&json!({"trigger":"interval","kwargs":{"seconds":1}})),
        Some(5)
    );
    assert_eq!(
        interval_seconds(&json!({"trigger":"interval","kwargs":{"seconds":99_999_999}})),
        Some(MAX_INTERVAL_SECONDS)
    );
    assert_eq!(
        interval_seconds(&json!({"trigger":"cron","kwargs":{"seconds":60}})),
        None
    );
}

#[test]
fn missing_schedule_is_due_and_future_schedule_is_not() {
    let now = Utc::now();
    assert!(due(None, 60, now));
    let state = ScheduleState {
        next_at: (now + Duration::seconds(30)).to_rfc3339(),
        interval_seconds: 60,
        last_error: None,
        running: false,
    };
    assert!(!due(Some(state), 60, now));
    assert!(due(
        Some(ScheduleState {
            next_at: (now + Duration::seconds(30)).to_rfc3339(),
            interval_seconds: 120,
            last_error: None,
            running: false,
        }),
        60,
        now
    ));
}
