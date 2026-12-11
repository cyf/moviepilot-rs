use super::*;
use sha2::{Digest, Sha256};

#[test]
fn streaming_hash_preserves_existing_recognition_keys() {
    let artists = ["Artist One".to_string(), "Artist Two".to_string()];
    let identity = serde_json::json!([
        "meta",
        Option::<String>::None,
        "Track",
        artists,
        "Album",
        "2026",
        "Extended",
        "ISRC"
    ]);
    let payload = serde_json::json!(["recording", identity]);
    let legacy = format!(
        "[music:v{VERSION}]{}",
        hex::encode(Sha256::digest(payload.to_string().as_bytes()))
    );
    assert_eq!(
        key(
            "Track",
            &artists,
            "Album",
            "2026",
            "Extended",
            "ISRC",
            Some("recording")
        ),
        legacy
    );
}
