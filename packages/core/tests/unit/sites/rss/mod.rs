use super::*;
struct NoCredentials;
impl crate::vault::Vault for NoCredentials {
    fn get(&self, _: &str) -> Result<String> {
        panic!("Expired reviews must not read credentials")
    }
    fn set(&self, _: &str, _: &str) -> Result<()> {
        panic!("Expired reviews must not write credentials")
    }
}
#[test]
fn expired_reviews_cannot_be_applied_and_are_removed_from_public_reads() {
    let root = tempfile::tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(NoCredentials)).unwrap();
    let job = engine.job("site_rss", "Expired review").unwrap();
    let preview = SiteRssPreview {
        id: job.id.clone(),
        site_id: id(),
        site_revision: id(),
        site_name: "Expired".into(),
        host: "tracker.example".into(),
        created_at: "2000-01-01T00:00:00Z".into(),
        expires_at: "2000-01-01T00:05:00Z".into(),
        item_count: 0,
        samples: vec![],
        existing_feed: None,
    };
    engine.site_rss_reviews.lock().unwrap().pending.insert(
        job.id.clone(),
        Pending {
            preview,
            url: "https://tracker.example/rss.php?key=private".into(),
            source: None,
        },
    );
    assert_eq!(
        engine
            .save_site_rss(
                &job.id,
                SiteRssOptions {
                    name: "Expired".into(),
                    enabled: false,
                    interval_minutes: 15
                }
            )
            .unwrap_err()
            .code,
        "site_rss_expired"
    );
    assert!(engine.site_rss_review(&job.id).unwrap().preview.is_none());
    assert!(engine.site_rss_reviews.lock().unwrap().pending.is_empty());
    assert!(engine.rss_feeds().unwrap().is_empty());
}
