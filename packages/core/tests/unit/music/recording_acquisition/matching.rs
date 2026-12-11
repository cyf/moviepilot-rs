use super::*;
use crate::{models::ReleaseAttributes, music::MusicTrackMetadata};

fn recording(title: &str) -> MusicRecording {
    MusicRecording {
        id: "11111111-1111-4111-8111-111111111111".into(),
        title: title.into(),
        artist_id: None,
        artist_name: "Artist".into(),
        length_seconds: Some(200),
        disambiguation: None,
        first_release_date: None,
        video: Some(false),
        aliases: vec![],
        genres: vec![],
        metadata: MusicTrackMetadata::default(),
    }
}

fn release(title: &str, category: Option<ReleaseMediaCategory>) -> Release {
    Release {
        guid: "fixture".into(),
        title: title.into(),
        indexer: "Fixture".into(),
        download_url: String::new(),
        size: 1.,
        seeders: 1,
        protocol: "torrent".into(),
        info_hash: None,
        attributes: ReleaseAttributes {
            media_category: category,
            ..Default::default()
        },
        description: String::new(),
        labels: vec![],
    }
}

#[test]
fn complete_recording_title_and_artist_match_without_a_listing_mbid() {
    for text in [
        "Artist - Song [FLAC 24/96]",
        "Artist - 01. Song MP3 320kbps",
        "Song - Artist [FLAC]",
        "Artist - Song [2020] [FLAC]",
    ] {
        let found = match_resource(
            &recording("Song"),
            &release(text, Some(ReleaseMediaCategory::Music)),
        );
        assert_eq!(found.status, Status::Matched, "{text}: {:?}", found.reasons);
    }
}

#[test]
fn unknown_source_facts_require_review_but_conflicting_categories_cannot_be_overridden() {
    let record = recording("Song");
    let found = match_resource(&record, &release("Song [FLAC]", None));
    assert_eq!(found.status, Status::Candidate);
    assert!(found.reasons.contains(&Reason::ArtistUnverified));
    assert!(found.reasons.contains(&Reason::CategoryUnverified));
    for category in [
        ReleaseMediaCategory::Video,
        ReleaseMediaCategory::Other,
        ReleaseMediaCategory::Mixed,
    ] {
        let found = match_resource(&record, &release("Artist - Song [FLAC]", Some(category)));
        assert_eq!(found.status, Status::Rejected);
        assert!(found.reasons.contains(&Reason::CategoryConflict));
    }
}

#[test]
fn literal_titles_aliases_and_artist_boundaries_do_not_become_substring_matches() {
    let mut record = recording("Live Through This");
    record.aliases.push("別名".into());
    for title in ["Artist - Live Through This [FLAC]", "Artist - 别名 [FLAC]"] {
        assert_eq!(
            match_resource(&record, &release(title, Some(ReleaseMediaCategory::Music))).status,
            Status::Matched
        );
    }
    for title in [
        "Artists - Live Through This",
        "Other Artist - Live Through This",
        "Artist - Live Through This Again",
    ] {
        assert_eq!(
            match_resource(&record, &release(title, Some(ReleaseMediaCategory::Music))).status,
            Status::Rejected
        );
    }
    assert_eq!(
        match_resource(
            &recording("1979"),
            &release("Artist - 1979 [FLAC]", Some(ReleaseMediaCategory::Music))
        )
        .status,
        Status::Matched
    );
}

#[test]
fn recording_performance_is_not_inferred_from_album_types_or_listing_omissions() {
    let mut record = recording("Song");
    for title in ["Artist - Song (Live) [FLAC]", "Song (Live) - Artist [FLAC]"] {
        assert_eq!(
            match_resource(&record, &release(title, Some(ReleaseMediaCategory::Music))).status,
            Status::Rejected
        );
    }
    record.disambiguation = Some("live at Wembley 1986".into());
    assert_eq!(
        match_resource(
            &record,
            &release("Artist - Song [FLAC]", Some(ReleaseMediaCategory::Music))
        )
        .status,
        Status::Candidate
    );
    assert_eq!(
        match_resource(
            &record,
            &release(
                "Artist - Song (Live at Wembley 1986) [FLAC]",
                Some(ReleaseMediaCategory::Music)
            )
        )
        .status,
        Status::Matched
    );
    for title in [
        "Artist - Song (Live at Wembley 1987) [FLAC]",
        "Artist - Song (Remix) [FLAC]",
    ] {
        assert_eq!(
            match_resource(&record, &release(title, Some(ReleaseMediaCategory::Music))).status,
            Status::Rejected
        );
    }
}

#[test]
fn explicit_foreign_recordings_and_excessive_evidence_are_rejected() {
    let record = recording("Song");
    let text = "Artist - Song [FLAC] https://musicbrainz.org/recording/22222222-2222-4222-8222-222222222222";
    assert!(
        match_resource(&record, &release(text, Some(ReleaseMediaCategory::Music)))
            .reasons
            .contains(&Reason::IdentityConflict)
    );
    assert!(match_resource(&record, &release(&"a".repeat(4097), None))
        .reasons
        .contains(&Reason::EvidenceLimit));
    let text = format!(
        "Artist - Song [FLAC] MusicBrainz Recording ID: {}",
        record.id
    );
    assert_eq!(
        match_resource(&record, &release(&text, Some(ReleaseMediaCategory::Music))).status,
        Status::Matched
    );
}
