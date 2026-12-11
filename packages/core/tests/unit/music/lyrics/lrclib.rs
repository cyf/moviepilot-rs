use super::*;
use serde_json::json;

#[test]
fn select_result_prefers_exact_artist_album_and_duration() {
    let selected = select_result(
        &[
            json!({
                "id": 1,
                "trackName": "Song!",
                "artistName": "Artist Feat Other",
                "albumName": "Wrong",
                "duration": 200,
                "plainLyrics": "a"
            }),
            json!({
                "id": 2,
                "trackName": "Song!",
                "artistName": "Artist",
                "albumName": "Album",
                "duration": 201,
                "syncedLyrics": "[00:01.00]a"
            }),
        ],
        "Song",
        "Artist",
        "Album",
        Some(200),
    )
    .unwrap();
    assert_eq!(selected["id"], 2);
}
