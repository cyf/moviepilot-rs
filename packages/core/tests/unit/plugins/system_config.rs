use super::*;
use tempfile::tempdir;

fn db() -> Database {
    let dir = tempdir().unwrap();
    // Keep the temporary directory alive through the database's profile
    // lease by moving it into a leaked box for this small unit fixture.
    let path = dir.path().join("moviepilot.db");
    std::mem::forget(dir);
    Database::open(&path).unwrap()
}

#[test]
fn values_round_trip_and_delete_without_crossing_the_document_boundary() {
    let database = db();
    set(
        &database,
        "test-plugin",
        &serde_json::json!({"key":"Theme","value":{"hue":220}}),
    )
    .unwrap();
    assert_eq!(
        get(
            &database,
            "test-plugin",
            &serde_json::json!({"key":"Theme"})
        )
        .unwrap(),
        serde_json::json!({"hue":220})
    );
    assert_eq!(
        get(&database, "test-plugin", &serde_json::json!({})).unwrap(),
        serde_json::json!({"Theme":{"hue":220}})
    );
    delete(
        &database,
        "test-plugin",
        &serde_json::json!({"key":"Theme"}),
    )
    .unwrap();
    assert_eq!(
        get(
            &database,
            "test-plugin",
            &serde_json::json!({"key":"Theme"})
        )
        .unwrap(),
        Value::Null
    );
    assert!(database.get::<Value>("settings", "main").unwrap().is_none());
}

#[test]
fn keys_and_values_are_bounded() {
    let database = db();
    assert!(key(&serde_json::json!({"key":"a/b"})).is_err());
    assert!(set(
        &database,
        "test-plugin",
        &serde_json::json!({"key":"x","value":"a".repeat(MAX_VALUE)})
    )
    .is_err());
}
