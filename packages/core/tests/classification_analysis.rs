use moviepilot_core::{
    classification::{analysis::*, evaluate},
    models::*,
    vault::Vault,
    Engine, Result,
};
use serde_json::json;
use std::{fs, path::Path, sync::Arc, time::Duration};
use tempfile::tempdir;
use wiremock::{
    matchers::{path, query_param},
    Mock, MockServer, ResponseTemplate,
};
struct TestVault;
impl Vault for TestVault {
    fn get(&self, _: &str) -> Result<String> {
        Ok("isolated-classification-test".into())
    }
    fn set(&self, _: &str, _: &str) -> Result<()> {
        panic!("No credential writes")
    }
}
fn setup(root: &Path, server: &MockServer) -> Arc<Engine> {
    fs::create_dir(root.join("Media")).unwrap();
    let engine = Engine::with_vault(&root.join("data"), Arc::new(TestVault)).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.memory_cache = false;
    settings.library_path = root.join("Media").to_string_lossy().into_owned();
    settings.tmdb_url = server.uri();
    settings.language = "zh-Hans".into();
    engine.save_settings(settings).unwrap();
    engine
}
fn policy() -> ClassificationPolicy {
    serde_json::from_value(json!({"version":1,"revision":"","enabled":true,"category_folders":true,"fetch_missing_metadata":false,"categories":[{"id":"old","name":"Old","media_kind":"movie","path":["Old"],"enabled":true,"labels":["old"]},{"id":"new","name":"New","media_kind":"movie","path":["New"],"enabled":true,"labels":["new"]},{"id":"shows","name":"Shows","media_kind":"tv","path":["Shows"],"enabled":true,"labels":[]}],"rules":[],"fallbacks":{"movie":"old","tv":"shows"},"aliases":{}})).unwrap()
}
fn item(
    engine: &Engine,
    id: &str,
    media_id: u32,
    kind: &str,
    classification: Option<ClassificationSnapshot>,
) -> LibraryItem {
    let file = Path::new(&engine.settings().unwrap().library_path).join(format!("{id}.mkv"));
    fs::write(&file, b"unchanged media bytes").unwrap();
    let value=LibraryItem{ location: None,id:id.into(),media:serde_json::from_value(json!({"id":media_id,"kind":kind,"title":format!("Film {media_id}"),"original_title":"","year":"2026","overview":"","poster":null,"backdrop":null,"rating":8,"facts":{}})).unwrap(),path:file.to_string_lossy().into_owned(),added_at:"2026-10-24T00:00:00Z".into(),recognition:Some(moviepilot_core::recognize::recognize("Show S00E02E04")),classification,availability:LibraryAvailability::Present,checked_at:None};
    engine.db.put("library", id, &value).unwrap();
    value
}
fn requests(items: &[LibraryItem]) -> Vec<LibraryClassificationRequest> {
    items
        .iter()
        .map(|item| LibraryClassificationRequest {
            item_id: item.id.clone(),
            choice: LibraryCategoryChoice::KeepManual,
        })
        .collect()
}
fn rule(policy: &mut ClassificationPolicy) {
    policy.fetch_missing_metadata = true;
    policy.rules=vec![serde_json::from_value(json!({"id":"runtime","name":"Long films","kind":"category","enabled":true,"media_kinds":["movie"],"sources":["tmdb"],"when":{"kind":"compare","field":"media.runtime","operator":"gte","value":100},"category_id":"new","labels":[]})).unwrap()];
}
async fn metadata(server: &MockServer, status: u16, delay: Duration) {
    Mock::given(path("/movie/1"))
        .and(query_param("language", "zh-CN"))
        .respond_with(
            ResponseTemplate::new(status)
                .set_delay(delay)
                .set_body_json(
                    json!({"id":1,"title":"中文电影","release_date":"2026-01-01","runtime":120}),
                ),
        )
        .mount(server)
        .await;
}
async fn running(engine: &Engine, kind: &str) -> String {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(job) = engine
                .db
                .list::<Job>("jobs")
                .unwrap()
                .iter()
                .find(|j| j.kind == kind && j.state == "running")
            {
                return job.id.clone();
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn impact_compares_active_and_draft_policies_deduplicates_histories_and_never_mutates_them() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server);
    let active = engine.save_classification_policy(policy()).unwrap().policy;
    let one = item(&engine, "one", 1, "movie", None);
    item(&engine, "duplicate", 1, "movie", None);
    item(&engine, "two", 2, "movie", None);
    item(&engine, "show", 3, "tv", None);
    let task = json!({"id":"recent-download","release_id":"r","release_title":"Film","media":one.media,"state":"awaiting","progress":0,"created_at":"2026-10-24T01:00:00Z"});
    engine
        .db
        .put("download_tasks", "recent-download", &task)
        .unwrap();
    let original = serde_json::to_value(engine.db.list::<LibraryItem>("library").unwrap()).unwrap();
    let mut draft = active.clone();
    draft.fallbacks.insert("movie".into(), "new".into());
    let impact = engine
        .analyze_classification_impact(ClassificationImpactRequest {
            policy: draft,
            limit: 50,
            fetch_metadata: false,
        })
        .await
        .unwrap();
    assert_eq!(
        (
            impact.scanned,
            impact.skipped,
            impact.compared,
            impact.changed
        ),
        (5, 2, 3, 2)
    );
    assert_eq!(
        impact
            .entries
            .iter()
            .find(|e| e.media.id == 1)
            .unwrap()
            .source,
        "download_tasks"
    );
    assert_eq!(impact.previous_categories["old"], 2);
    assert_eq!(impact.proposed_categories["new"], 2);
    assert_eq!(
        impact
            .groups
            .iter()
            .find(|g| g.kind == "tv")
            .unwrap()
            .changed,
        0
    );
    assert_eq!(
        original,
        serde_json::to_value(engine.db.list::<LibraryItem>("library").unwrap()).unwrap()
    );
    assert_eq!(
        engine
            .classification_library()
            .unwrap()
            .state
            .policy
            .revision,
        active.revision
    );
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn impact_detects_path_labels_unknown_facts_and_ignores_revision_only_differences() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server);
    let active = engine.save_classification_policy(policy()).unwrap().policy;
    item(&engine, "film", 1, "movie", None);
    let same = engine
        .analyze_classification_impact(ClassificationImpactRequest {
            policy: active.clone(),
            limit: 50,
            fetch_metadata: false,
        })
        .await
        .unwrap();
    assert_eq!(same.changed, 0);
    let mut draft = active.clone();
    draft.categories[0].path = vec!["Renamed".into()];
    draft.categories[0].labels = vec!["updated".into()];
    rule(&mut draft);
    let result = engine
        .analyze_classification_impact(ClassificationImpactRequest {
            policy: draft,
            limit: 50,
            fetch_metadata: false,
        })
        .await
        .unwrap();
    assert_eq!(result.changed, 1);
    assert_eq!(result.partial, 1);
    assert_eq!(result.degraded, 1);
    assert!(result.entries[0]
        .changed_fields
        .contains(&ClassificationChangeField::Path));
    assert!(result.entries[0]
        .changed_fields
        .contains(&ClassificationChangeField::Labels));
    assert!(!result.entries[0]
        .changed_fields
        .contains(&ClassificationChangeField::Category));
}

#[tokio::test]
async fn enrichment_is_explicit_policy_specific_shared_and_provider_errors_remain_per_title() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server);
    let mut p = policy();
    rule(&mut p);
    let active = engine.save_classification_policy(p).unwrap().policy;
    item(&engine, "one", 1, "movie", None);
    item(&engine, "two", 2, "movie", None);
    metadata(&server, 200, Duration::ZERO).await;
    let mut draft = active.clone();
    draft.rules[0].labels = vec!["draft".into()];
    let offline = engine
        .analyze_classification_impact(ClassificationImpactRequest {
            policy: draft.clone(),
            limit: 50,
            fetch_metadata: false,
        })
        .await
        .unwrap();
    assert_eq!(offline.partial, 2);
    assert!(server.received_requests().await.unwrap().is_empty());
    let online = engine
        .analyze_classification_impact(ClassificationImpactRequest {
            policy: draft,
            limit: 50,
            fetch_metadata: true,
        })
        .await
        .unwrap();
    assert_eq!(online.compared, 1);
    assert!(online
        .entries
        .iter()
        .find(|e| e.media.id == 2)
        .unwrap()
        .error
        .is_some());
    assert_eq!(
        server
            .received_requests()
            .await
            .unwrap()
            .iter()
            .filter(|r| r.url.path() == "/movie/1")
            .count(),
        1
    );
    assert_eq!(
        online
            .entries
            .iter()
            .find(|e| e.media.id == 1)
            .unwrap()
            .proposed
            .as_ref()
            .unwrap()
            .effective
            .as_ref()
            .unwrap()
            .category_id,
        "new"
    );
}

#[tokio::test]
async fn bounded_history_sampling_reports_excluded_rows_and_rejects_stale_policy_requests() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server);
    let active = engine.save_classification_policy(policy()).unwrap().policy;
    for n in 1..=25 {
        item(&engine, &format!("item-{n:02}"), n, "movie", None);
    }
    let result = engine
        .analyze_classification_impact(ClassificationImpactRequest {
            policy: active.clone(),
            limit: 5,
            fetch_metadata: false,
        })
        .await
        .unwrap();
    assert_eq!(result.compared, 5);
    assert_eq!(result.scanned, 10);
    assert!(result.truncated);
    assert_eq!(
        engine
            .analyze_classification_impact(ClassificationImpactRequest {
                policy: active.clone(),
                limit: 201,
                fetch_metadata: false
            })
            .await
            .unwrap_err()
            .code,
        "classification_impact_limit"
    );
    engine.save_classification_policy(active.clone()).unwrap();
    assert_eq!(
        engine
            .analyze_classification_impact(ClassificationImpactRequest {
                policy: active,
                limit: 5,
                fetch_metadata: false
            })
            .await
            .unwrap_err()
            .code,
        "classification_changed"
    );
}

#[tokio::test]
async fn manual_categories_are_preserved_or_explicitly_replaced_and_invalid_choices_are_isolated() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server);
    let active = engine.save_classification_policy(policy()).unwrap().policy;
    let mut items = vec![
        item(&engine, "keep", 1, "movie", None),
        item(&engine, "automatic", 2, "movie", None),
        item(&engine, "manual", 3, "movie", None),
        item(&engine, "invalid", 4, "movie", None),
    ];
    for item in &mut items {
        item.classification = Some(
            evaluate(&active, &item.media, Some("new"))
                .unwrap()
                .snapshot,
        );
        engine.db.put("library", &item.id, item).unwrap();
    }
    let mut request = requests(&items);
    request[1].choice = LibraryCategoryChoice::Automatic;
    request[2].choice = LibraryCategoryChoice::Manual {
        category_id: "old".into(),
    };
    request[3].choice = LibraryCategoryChoice::Manual {
        category_id: "shows".into(),
    };
    let plan = engine
        .preview_library_classification(request, false)
        .await
        .unwrap();
    assert_eq!(
        plan.entries[0]
            .proposed
            .as_ref()
            .unwrap()
            .effective
            .as_ref()
            .unwrap()
            .origin,
        ClassificationOrigin::Manual
    );
    assert_eq!(
        plan.entries[0]
            .proposed
            .as_ref()
            .unwrap()
            .effective
            .as_ref()
            .unwrap()
            .category_id,
        "new"
    );
    assert_eq!(
        plan.entries[1]
            .proposed
            .as_ref()
            .unwrap()
            .effective
            .as_ref()
            .unwrap()
            .origin,
        ClassificationOrigin::Fallback
    );
    assert_eq!(
        plan.entries[3].error.as_ref().unwrap().code,
        "classification_category"
    );
    let ids = items[..3].iter().map(|i| i.id.clone()).collect();
    let result = engine
        .execute_library_classification(plan.id.clone(), ids)
        .await
        .unwrap();
    assert_eq!(result.items.len(), 3);
    for updated in &result.items {
        let original = items.iter().find(|i| i.id == updated.id).unwrap();
        let mut restored = updated.clone();
        restored.classification = original.classification.clone();
        assert_eq!(
            serde_json::to_value(restored).unwrap(),
            serde_json::to_value(original).unwrap()
        );
        assert_eq!(fs::read(&updated.path).unwrap(), b"unchanged media bytes");
    }
    assert_eq!(
        engine
            .execute_library_classification(plan.id, vec!["invalid".into()])
            .await
            .unwrap_err()
            .code,
        "library_classification_selection"
    );
}

#[tokio::test]
async fn disabling_classification_is_a_reviewed_clear_and_removing_manual_categories_needs_a_choice(
) {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server);
    let active = engine.save_classification_policy(policy()).unwrap().policy;
    let mut record = item(&engine, "film", 1, "movie", None);
    record.classification = Some(
        evaluate(&active, &record.media, Some("new"))
            .unwrap()
            .snapshot,
    );
    engine.db.put("library", &record.id, &record).unwrap();
    let mut disabled = active;
    disabled.enabled = false;
    disabled.categories.retain(|c| c.id != "new");
    engine.save_classification_policy(disabled).unwrap();
    let plan = engine
        .preview_library_classification(requests(&[record.clone()]), false)
        .await
        .unwrap();
    assert_eq!(
        plan.entries[0].error.as_ref().unwrap().code,
        "classification_category"
    );
    engine.discard_library_classification(&plan.id).unwrap();
    let plan = engine
        .preview_library_classification(
            vec![LibraryClassificationRequest {
                item_id: record.id.clone(),
                choice: LibraryCategoryChoice::Automatic,
            }],
            false,
        )
        .await
        .unwrap();
    assert!(plan.entries[0].proposed.is_none());
    assert!(plan.entries[0].error.is_none());
    let result = engine
        .execute_library_classification(plan.id, vec![record.id])
        .await
        .unwrap();
    assert!(result.items[0].classification.is_none());
}

#[tokio::test]
async fn scan_refreshes_automatic_categories_using_saved_facts_and_keeps_manual_choices() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server);
    let active = engine.save_classification_policy(policy()).unwrap().policy;
    let mut automatic = item(&engine, "automatic", 1, "movie", None);
    let mut enriched = automatic.media.clone();
    enriched.facts.runtime = Some(120);
    automatic.classification = Some(evaluate(&active, &enriched, None).unwrap().snapshot);
    engine.db.put("library", &automatic.id, &automatic).unwrap();
    let mut manual = item(&engine, "manual", 2, "movie", None);
    manual.classification = Some(
        evaluate(&active, &manual.media, Some("old"))
            .unwrap()
            .snapshot,
    );
    engine.db.put("library", &manual.id, &manual).unwrap();
    let tv = item(&engine, "episode", 3, "tv", None);
    engine.scan_library().await.unwrap();
    fs::remove_file(&tv.path).unwrap();

    let mut updated = active;
    rule(&mut updated);
    updated.categories.retain(|category| category.id != "old");
    updated.fallbacks.remove("movie");
    updated
        .categories
        .iter_mut()
        .find(|category| category.id == "shows")
        .unwrap()
        .name = "New shows".into();
    let revision = engine
        .save_classification_policy(updated)
        .unwrap()
        .policy
        .revision;
    engine
        .db
        .inject_failure(Some(moviepilot_core::db::WriteFailure {
            reject_put: Some(("library_scan".into(), Some("latest".into()))),
            ..Default::default()
        }));
    assert_eq!(engine.scan_library().await.unwrap_err().code, "database");
    let unchanged: LibraryItem = engine.db.get("library", &automatic.id).unwrap().unwrap();
    assert_eq!(unchanged.classification, automatic.classification);
    engine.db.inject_failure(None);
    drop(engine);

    let engine = Engine::with_vault(&root.path().join("data"), Arc::new(TestVault)).unwrap();
    engine.scan_library().await.unwrap();
    let saved: LibraryItem = engine.db.get("library", &automatic.id).unwrap().unwrap();
    let classification = saved.classification.unwrap();
    assert_eq!(classification.policy_revision, revision);
    let effective = classification.effective.unwrap();
    assert_eq!(effective.category_id, "new");
    assert_eq!(effective.origin, ClassificationOrigin::Automatic);
    assert_eq!(saved.media.facts.runtime, None);
    assert_eq!(saved.path, automatic.path);
    assert_eq!(fs::read(&saved.path).unwrap(), b"unchanged media bytes");
    let saved_manual: LibraryItem = engine.db.get("library", &manual.id).unwrap().unwrap();
    assert_eq!(saved_manual.classification, manual.classification);
    let saved_tv: LibraryItem = engine.db.get("library", &tv.id).unwrap().unwrap();
    assert_eq!(saved_tv.availability, LibraryAvailability::Missing);
    assert_eq!(
        saved_tv.classification.unwrap().effective.unwrap().name,
        "Shows"
    );
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn shared_enrichment_is_saved_in_classification_facts_without_changing_media() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server);
    let mut p = policy();
    rule(&mut p);
    engine.save_classification_policy(p).unwrap();
    let items = vec![
        item(&engine, "one", 1, "movie", None),
        item(&engine, "another-file", 1, "movie", None),
    ];
    metadata(&server, 200, Duration::ZERO).await;
    let plan = engine
        .preview_library_classification(requests(&items), true)
        .await
        .unwrap();
    assert!(plan.entries.iter().all(|e| e.error.is_none()));
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
    let result = engine
        .execute_library_classification(plan.id, items.iter().map(|i| i.id.clone()).collect())
        .await
        .unwrap();
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
    for updated in result.items {
        assert_eq!(updated.media.title, "Film 1");
        assert!(updated.media.facts.runtime.is_none());
        assert_eq!(
            updated.classification.unwrap().facts.values[&ClassificationField::Runtime],
            json!(120)
        );
    }
}

#[tokio::test]
async fn source_record_policy_or_settings_changes_prevent_atomic_updates() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server);
    engine.save_classification_policy(policy()).unwrap();
    let items = vec![
        item(&engine, "one", 1, "movie", None),
        item(&engine, "two", 2, "movie", None),
    ];
    let plan = engine
        .preview_library_classification(requests(&items), false)
        .await
        .unwrap();
    let selected: Vec<_> = items.iter().map(|i| i.id.clone()).collect();
    let mut changed = items[1].clone();
    changed.media.title = "Corrected".into();
    engine.db.put("library", &changed.id, &changed).unwrap();
    assert_eq!(
        engine
            .execute_library_classification(plan.id.clone(), selected.clone())
            .await
            .unwrap_err()
            .code,
        "library_classification_changed"
    );
    assert!(engine
        .db
        .list::<LibraryItem>("library")
        .unwrap()
        .iter()
        .all(|i| i.classification.is_none()));
    engine.db.put("library", &items[1].id, &items[1]).unwrap();
    fs::write(&items[1].path, b"changed source").unwrap();
    assert_eq!(
        engine
            .execute_library_classification(plan.id.clone(), selected.clone())
            .await
            .unwrap_err()
            .code,
        "library_classification_changed"
    );
    fs::write(&items[1].path, b"unchanged media bytes").unwrap();
    let plan = engine
        .preview_library_classification(requests(&items), false)
        .await
        .unwrap();
    let mut settings = engine.settings().unwrap();
    settings.language = "en".into();
    engine.save_settings(settings).unwrap();
    assert_eq!(
        engine
            .execute_library_classification(plan.id, selected)
            .await
            .unwrap_err()
            .code,
        "library_classification_changed"
    );
}

#[tokio::test]
async fn checkpoint_failure_rolls_back_all_updates_and_restart_does_not_replay() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server);
    engine.save_classification_policy(policy()).unwrap();
    let items = vec![
        item(&engine, "one", 1, "movie", None),
        item(&engine, "two", 2, "movie", None),
    ];
    let plan = engine
        .preview_library_classification(requests(&items), false)
        .await
        .unwrap();
    let selected: Vec<_> = items.iter().map(|i| i.id.clone()).collect();
    engine
        .db
        .inject_failure(Some(moviepilot_core::db::WriteFailure {
            reject_put: Some(("library_classification_results".into(), None)),
            ..Default::default()
        }));
    assert_eq!(
        engine
            .execute_library_classification(plan.id.clone(), selected.clone())
            .await
            .unwrap_err()
            .code,
        "database"
    );
    assert!(engine
        .db
        .list::<LibraryItem>("library")
        .unwrap()
        .iter()
        .all(|i| i.classification.is_none()));
    assert_eq!(engine.library_classification_plans().unwrap().len(), 1);
    assert!(engine.library_classification_history().unwrap().is_empty());
    engine.db.inject_failure(None);
    drop(engine);
    let engine = Engine::with_vault(&root.path().join("data"), Arc::new(TestVault)).unwrap();
    assert!(engine
        .db
        .list::<LibraryItem>("library")
        .unwrap()
        .iter()
        .all(|i| i.classification.is_none()));
    let result = engine
        .execute_library_classification(plan.id.clone(), selected.clone())
        .await
        .unwrap();
    assert_eq!(result.items.len(), 2);
    assert!(engine.library_classification_plans().unwrap().is_empty());
    let replay = engine
        .execute_library_classification(plan.id.clone(), selected)
        .await
        .unwrap();
    assert_eq!(
        serde_json::to_value(replay).unwrap(),
        serde_json::to_value(result).unwrap()
    );
    assert_eq!(
        engine
            .execute_library_classification(plan.id, vec!["one".into()])
            .await
            .unwrap_err()
            .code,
        "library_classification_selection"
    );
}

#[tokio::test]
async fn cancellation_of_impact_or_preview_http_preserves_existing_classifications() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server);
    let mut p = policy();
    rule(&mut p);
    let active = engine.save_classification_policy(p).unwrap().policy;
    let item = item(&engine, "one", 1, "movie", None);
    metadata(&server, 200, Duration::from_secs(10)).await;
    let worker = {
        let engine = engine.clone();
        tokio::spawn(async move {
            engine
                .analyze_classification_impact(ClassificationImpactRequest {
                    policy: active,
                    limit: 10,
                    fetch_metadata: true,
                })
                .await
        })
    };
    let job = running(&engine, "classification_impact").await;
    engine.cancel_job(&job).unwrap();
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(2), worker)
            .await
            .unwrap()
            .unwrap()
            .unwrap_err()
            .code,
        "cancelled"
    );
    let worker = {
        let engine = engine.clone();
        let requests = requests(&[item]);
        tokio::spawn(async move { engine.preview_library_classification(requests, true).await })
    };
    let job = running(&engine, "library_classification_preview").await;
    engine.cancel_job(&job).unwrap();
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(2), worker)
            .await
            .unwrap()
            .unwrap()
            .unwrap_err()
            .code,
        "cancelled"
    );
    assert!(engine.library_classification_plans().unwrap().is_empty());
    assert!(engine.db.list::<LibraryItem>("library").unwrap()[0]
        .classification
        .is_none());
}

#[tokio::test]
async fn selections_review_quotas_and_bounded_history_are_enforced() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server);
    engine.save_classification_policy(policy()).unwrap();
    let item = item(&engine, "one", 1, "movie", None);
    assert!(engine
        .preview_library_classification(requests(&[item.clone(), item.clone()]), false)
        .await
        .is_err());
    let settings = engine.settings().unwrap();
    for n in 0..10 {
        engine
            .db
            .put(
                "library_classification_plans",
                &format!("quota-{n}"),
                &json!({
                    "plan": {
                        "id": format!("quota-{n}"),
                        "root": settings.library_path,
                        "language": settings.language,
                        "policy_revision": "",
                        "created_at": "2026-01-01T00:00:00Z",
                        "entries": []
                    },
                    "metadata_url": settings.tmdb_url,
                    "accepted": {}
                }),
            )
            .unwrap();
    }
    assert_eq!(
        engine
            .preview_library_classification(requests(&[item]), false)
            .await
            .unwrap_err()
            .code,
        "library_classification_limit"
    );
    for n in 0..25 {
        engine
            .db
            .put(
                "library_classification_results",
                &format!("history-{n}"),
                &LibraryClassificationResult {
                    plan_id: n.to_string(),
                    item_ids: vec![],
                    items: vec![],
                    completed_at: format!("2026-01-01T{n:02}:00:00Z"),
                },
            )
            .unwrap();
    }
    let history = engine.library_classification_history().unwrap();
    assert_eq!(history.len(), 20);
    assert_eq!(history[0].plan_id, "24");
}

#[tokio::test]
async fn a_policy_published_during_enrichment_cannot_publish_an_old_impact_or_review() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server);
    let mut p = policy();
    rule(&mut p);
    let active = engine.save_classification_policy(p).unwrap().policy;
    let item = item(&engine, "one", 1, "movie", None);
    metadata(&server, 200, Duration::from_millis(250)).await;
    let worker = {
        let engine = engine.clone();
        let policy = active.clone();
        tokio::spawn(async move {
            engine
                .analyze_classification_impact(ClassificationImpactRequest {
                    policy,
                    limit: 10,
                    fetch_metadata: true,
                })
                .await
        })
    };
    running(&engine, "classification_impact").await;
    let active = engine.save_classification_policy(active).unwrap().policy;
    assert_eq!(
        worker.await.unwrap().unwrap_err().code,
        "classification_changed"
    );
    let worker = {
        let engine = engine.clone();
        let requests = requests(std::slice::from_ref(&item));
        tokio::spawn(async move { engine.preview_library_classification(requests, true).await })
    };
    running(&engine, "library_classification_preview").await;
    engine.save_classification_policy(active).unwrap();
    assert_eq!(
        worker.await.unwrap().unwrap_err().code,
        "classification_changed"
    );
    assert!(engine.library_classification_plans().unwrap().is_empty());
    let plan = engine
        .preview_library_classification(requests(std::slice::from_ref(&item)), false)
        .await
        .unwrap();
    let policy = engine.classification_library().unwrap().state.policy;
    engine.save_classification_policy(policy).unwrap();
    assert_eq!(
        engine
            .execute_library_classification(plan.id, vec![item.id])
            .await
            .unwrap_err()
            .code,
        "library_classification_changed"
    );
    assert!(engine.db.list::<LibraryItem>("library").unwrap()[0]
        .classification
        .is_none());
}
