use super::*;
use serde_json::json;

#[test]
fn music_directory_selection_does_not_duplicate_its_media_restriction() {
    let category = ClassificationSelection {
        category_id: "music".into(),
        name: "Music".into(),
        path: Vec::new(),
        rule_id: None,
        origin: ClassificationOrigin::Manual,
    };
    let policy = SourceDirectoryPolicy {
        revision: "music-policy".into(),
        directories: vec![
            SourceDirectory {
                id: "music".into(),
                name: "Music".into(),
                path: "/classified".into(),
                enabled: true,
                priority: 0,
                media_kind: Some("music".into()),
                category_id: None,
                type_folder: true,
                category_folder: true,
            },
            SourceDirectory {
                id: "movie".into(),
                name: "Movie only".into(),
                path: "/other".into(),
                enabled: true,
                priority: 0,
                media_kind: Some("movie".into()),
                category_id: None,
                type_folder: true,
                category_folder: false,
            },
        ],
    };
    let (selected, target) = choose_directory(&policy, "/downloads", "music", &category).unwrap();
    assert_eq!(selected.name, "Music");
    assert_eq!(target, "/classified");
}

#[test]
fn recording_subjects_use_recording_credits_and_genres_without_album_facts() {
    let target: crate::music::recording_acquisition::MusicRecordingAcquisitionTarget =
        serde_json::from_value(json!({
            "id": "33333333-3333-4333-8333-333333333333",
            "recording": {
                "id": "44444444-4444-4444-8444-444444444444",
                "title": "Night Drive",
                "artist_id": null,
                "artist_name": "Fallback Artist",
                "length_seconds": 240,
                "disambiguation": null,
                "first_release_date": "2026-01-01",
                "video": false,
                "aliases": [],
                "genres": ["electronic", "rock"],
                "metadata": {
                    "total_tracks": null,
                    "original_date": "2026-01-01",
                    "isrcs": [],
                    "artist_credits": [
                        {"id":null,"name":"Fixture Artist","sort_name":null,"joinphrase":""},
                        {"id":null,"name":"Guest Artist","sort_name":null,"joinphrase":" & "}
                    ],
                    "contributors": []
                }
            },
            "created_at": "2026-01-01T00:00:00Z"
        }))
        .unwrap();
    let subject = recording_subject(&target);
    assert_eq!(subject.id, target.id);
    assert_eq!(subject.title, "Night Drive");
    assert_eq!(subject.entity_type, "recording");
    assert_eq!(subject.genres, ["electronic", "rock"]);
    assert_eq!(subject.artists, ["Fixture Artist", "Guest Artist"]);
    assert!(subject.album_type.is_none());
    assert!(subject.release_status.is_none());
    assert!(subject.artist_country.is_none());
}
