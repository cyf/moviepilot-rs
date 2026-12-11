use super::{decode_credential, encode_credential};
use std::collections::BTreeMap;

#[test]
fn plain_urls_round_trip_without_headers() {
    let (url, headers) = decode_credential("https://tracker.example/rss?passkey=secret").unwrap();
    assert_eq!(url, "https://tracker.example/rss?passkey=secret");
    assert!(headers.is_empty());
    assert_eq!(
        encode_credential(&url, &headers).unwrap(),
        "https://tracker.example/rss?passkey=secret"
    );
}

#[test]
fn json_credentials_preserve_cookie_and_authorization() {
    let mut headers = BTreeMap::new();
    headers.insert("Cookie".into(), "uid=1; pass=abc".into());
    headers.insert("Authorization".into(), "Bearer token".into());
    let encoded = encode_credential("https://tracker.example/atom", &headers).unwrap();
    assert!(encoded.starts_with('{'));
    let (url, decoded) = decode_credential(&encoded).unwrap();
    assert_eq!(url, "https://tracker.example/atom");
    assert_eq!(
        decoded.get("Cookie").map(String::as_str),
        Some("uid=1; pass=abc")
    );
    assert_eq!(
        decoded.get("Authorization").map(String::as_str),
        Some("Bearer token")
    );
}
