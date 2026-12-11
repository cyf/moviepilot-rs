use super::{CachedRelease, Release, ReleaseHandles, MAX_RELEASE_HANDLES};

#[test]
fn inserting_another_page_at_capacity_evicts_only_the_oldest_handle() {
    let release = CachedRelease {
        release: Release {
            guid: "provider-id".into(),
            title: "Fixture".into(),
            description: String::new(),
            labels: vec![],
            indexer: "Tracker".into(),
            download_url: "https://tracker.example/file".into(),
            size: 1.0,
            seeders: 1,
            protocol: "torrent".into(),
            info_hash: None,
            attributes: Default::default(),
        },
        origin: None,
    };
    let mut handles = ReleaseHandles::default();
    for index in 0..MAX_RELEASE_HANDLES {
        handles.insert(index.to_string(), release.clone());
    }
    handles.insert("1".into(), release.clone());
    handles.insert("new".into(), release);
    assert!(handles.get("0").is_none());
    assert!(handles.get("1").is_some());
    assert!(handles.get("new").is_some());
    assert_eq!(handles.entries.len(), MAX_RELEASE_HANDLES);
    assert_eq!(handles.order.len(), MAX_RELEASE_HANDLES);
}
