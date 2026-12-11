//! Fjall storage lifecycle, CRUD, claims, events, and conflict-oriented coverage.
use moviepilot_core::{
    db::{Database, WriteFailure},
    models::{Job, WorkflowEventKind},
};
use serde_json::json;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use std::thread;
use tempfile::tempdir;

#[test]
fn open_reopen_crud_claims_and_events() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("moviepilot.db");
    {
        let db = Database::open(&path).unwrap();
        db.put(
            "jobs",
            "j1",
            &Job {
                id: "j1".into(),
                kind: "organize".into(),
                title: "One".into(),
                state: "queued".into(),
                detail: String::new(),
                localized_detail: None,
                created_at: "now".into(),
                subscription_search: None,
            },
        )
        .unwrap();
        assert!(db.claim("once").unwrap());
        assert!(!db.claim("once").unwrap());
        assert!(db.has_claim("once").unwrap());
        db.write_once(|tx| {
            moviepilot_core::db::insert_event(
                tx,
                "evt-1",
                WorkflowEventKind::SubscriptionCompleted,
                "sub-1",
                "done",
            )?;
            moviepilot_core::db::record_payload(tx, "evt-1", &json!({"ok": true}))?;
            Ok(())
        })
        .unwrap();
        assert_eq!(db.event_count().unwrap(), 1);
        assert_eq!(db.payload_count().unwrap(), 1);
        db.persist().unwrap();
    }
    let db = Database::open(&path).unwrap();
    assert_eq!(db.get::<Job>("jobs", "j1").unwrap().unwrap().title, "One");
    assert!(db.has_claim("once").unwrap());
    assert_eq!(db.event_count().unwrap(), 1);
    let events = db.scan_events_after(0, None, 10).unwrap();
    assert_eq!(events[0].0.kind, WorkflowEventKind::SubscriptionCompleted);
    assert_eq!(events[0].1.as_ref().unwrap()["ok"], true);
}

#[test]
fn write_failure_injection_rejects_puts() {
    let dir = tempdir().unwrap();
    let db = Database::open(&dir.path().join("moviepilot.db")).unwrap();
    db.inject_failure(Some(WriteFailure {
        reject_put: Some(("jobs".into(), Some("blocked".into()))),
        reject_delete: None,
    }));
    let err = db
        .put(
            "jobs",
            "blocked",
            &Job {
                id: "blocked".into(),
                kind: "x".into(),
                title: "x".into(),
                state: "queued".into(),
                detail: String::new(),
                localized_detail: None,
                created_at: "now".into(),
                subscription_search: None,
            },
        )
        .unwrap_err();
    assert_eq!(err.code, "database");
    db.inject_failure(None);
    db.put(
        "jobs",
        "blocked",
        &Job {
            id: "blocked".into(),
            kind: "x".into(),
            title: "x".into(),
            state: "queued".into(),
            detail: String::new(),
            localized_detail: None,
            created_at: "now".into(),
            subscription_search: None,
        },
    )
    .unwrap();
}

#[test]
fn concurrent_writers_complete_without_lost_updates() {
    let dir = tempdir().unwrap();
    let db = Arc::new(Database::open(&dir.path().join("moviepilot.db")).unwrap());
    let ok = Arc::new(AtomicUsize::new(0));
    let mut handles = Vec::new();
    for i in 0..8 {
        let db = Arc::clone(&db);
        let ok = Arc::clone(&ok);
        handles.push(thread::spawn(move || {
            for j in 0..20 {
                let id = format!("c-{i}-{j}");
                db.put("settings", &id, &json!({"n": i * 100 + j})).unwrap();
                ok.fetch_add(1, Ordering::Relaxed);
            }
        }));
    }
    for handle in handles {
        handle.join().unwrap();
    }
    assert_eq!(ok.load(Ordering::Relaxed), 160);
    assert_eq!(db.list::<serde_json::Value>("settings").unwrap().len(), 160);
}

#[test]
fn registry_shares_same_open_path() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("moviepilot.db");
    let a = Database::open(&path).unwrap();
    let b = Database::open(&path).unwrap();
    a.put("settings", "shared", &json!({"v": 1})).unwrap();
    assert_eq!(
        b.get::<serde_json::Value>("settings", "shared")
            .unwrap()
            .unwrap()["v"],
        1
    );
}
