use super::{fingerprint, lookup};
use serde_json::json;
use std::path::Path;
use wiremock::{
    matchers::{body_string_contains, method, path},
    Mock, MockServer, ResponseTemplate,
};

#[test]
fn fingerprint_is_deterministic_and_uses_the_default_algorithm() {
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("audio.wav");
    let rate = 22_050u32;
    let frames = rate * 20;
    let bytes = frames * 2;
    let mut wav = Vec::new();
    wav.extend(b"RIFF");
    wav.extend((bytes + 36).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(rate.to_le_bytes());
    wav.extend((rate * 2).to_le_bytes());
    wav.extend(2u16.to_le_bytes());
    wav.extend(16u16.to_le_bytes());
    wav.extend(b"data");
    wav.extend(bytes.to_le_bytes());
    for frame in 0..frames {
        let frequency = 220.0 + 55.0 * f64::from((frame / (rate / 3)) % 7);
        let phase = std::f64::consts::TAU * frequency * f64::from(frame) / f64::from(rate);
        wav.extend(((phase.sin() * 16_000.0) as i16).to_le_bytes());
    }
    std::fs::write(&path, wav).unwrap();
    let encoded = fingerprint(&path).unwrap();
    let compressed = URL_SAFE_NO_PAD.decode(&encoded).unwrap();
    assert_eq!(compressed[0], 1);
    assert!(compressed.len() > 4);
    assert_eq!(fingerprint(&path).as_deref(), Some(encoded.as_str()));
    assert!(fingerprint(Path::new("missing.wav")).is_none());
}

#[tokio::test]
async fn lookup_requires_an_unambiguous_high_confidence_recording() {
    let server = MockServer::start().await;
    let recording = "fb63990d-d5dc-4009-9edc-956f128d644f";
    let other = "706229a2-9593-40ac-9c0a-b923508ec536";
    for (fingerprint, results, expected) in [
        (
            "unique",
            json!([{ "score": 0.94, "recordings": [{ "id": recording }] }, { "score": 0.89, "recordings": [{ "id": other }] }]),
            Some(recording),
        ),
        (
            "ambiguous",
            json!([{ "score": 0.94, "recordings": [{ "id": recording }, { "id": other }] }]),
            None,
        ),
        ("empty", json!([]), None),
    ] {
        Mock::given(method("POST"))
            .and(path("/lookup"))
            .and(body_string_contains(format!("fingerprint={fingerprint}")))
            .and(body_string_contains("client=fixture&duration=20"))
            .and(body_string_contains("meta=recordingids"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({ "status": "ok", "results": results })),
            )
            .expect(1)
            .mount(&server)
            .await;
        let url = format!("{}/lookup", server.uri());
        assert_eq!(
            lookup(&url, "fixture", 20, fingerprint)
                .await
                .unwrap()
                .as_deref(),
            expected
        );
    }
}
