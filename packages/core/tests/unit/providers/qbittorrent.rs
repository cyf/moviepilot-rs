#[test]
fn webapi_2_11_adds_torrents_stopped() {
    assert!(super::prefers_stopped("2.11"));
    assert!(super::prefers_stopped("v2.11.1"));
    assert!(!super::prefers_stopped("2.8.3"));
    assert!(!super::prefers_stopped("2"));
}
