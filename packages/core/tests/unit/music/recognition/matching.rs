use super::*;
use crate::music::{
    audio::AudioTag,
    metadata::{MusicContributor, MusicTrackMetadata},
};
use serde_json::json;

fn file(name: &str, position: u32, seconds: Option<f64>) -> MusicLibraryFile {
    let mut file: MusicLibraryFile = serde_json::from_value(json!({
            "id":name,"path":format!("/album/{name}.flac"),"size":20,"signature":"s","availability":"present","checked_at":"now",
            "evidence":{"parser_version":"1","status":"read","tags":[],"identity":{"recording_ids":[],"release_track_ids":[],"release_ids":[],"release_group_ids":[]},
            "track":{"numbers":[position],"totals":[]},"disc":{"numbers":[],"totals":[]},
            "properties":{"source":"stream","container":"flac","codec":"flac","duration_ms":seconds.map(|s|s*1000.0),"sample_rate":44100,"bit_depth":16,"bitrate_bps":null,"channels":2,"lossless":true,"quality":"lossless"},
            "warnings":[],"filename":{"source":"filename","name":name,"directory":"album"}}
        })).unwrap();
    add(&mut file, AudioTagKey::Title, name);
    add(&mut file, AudioTagKey::Album, "Album");
    add(&mut file, AudioTagKey::Artists, "Artist");
    file
}

fn add(file: &mut MusicLibraryFile, key: AudioTagKey, value: &str) {
    file.evidence.tags.push(AudioTag {
        key,
        values: vec![value.into()],
        source: AudioEvidenceSource::Tag,
        tag_type: "vorbis".into(),
    });
}

fn edition(names: &[&str]) -> MusicAlbumDetails {
    serde_json::from_value(json!({
            "album":{"id":"group","title":"Album","artist_id":null,"artist_name":"Artist","release_date":"2000","release_type":"Album","track_count":names.len(),"cover":null},
            "release_id":"release","selected_release":{"id":"release","title":"Album","date":"2025","country":"US","status":"Official","packaging":null,"formats":["CD"],"track_count":names.len(),"cover":null,"artist_name":"Artist","artist_names":["Artist"],"disc_count":1},
            "tracks":names.iter().enumerate().map(|(i,name)|json!({"id":format!("track-{i}"),"recording_id":format!("recording-{i}"),"title":name,"number":(i+1).to_string(),"disc_number":1,"position":i+1,"artist_name":"Artist","artist_names":["Artist"],"length_seconds":300})).collect::<Vec<_>>(),
            "tracks_complete":true,"related":[]
        })).unwrap()
}

fn selected(files: &[MusicLibraryFile], editions: &[MusicAlbumDetails]) -> BatchMatch {
    evaluate(files, &hints(files).unwrap(), editions)
}

#[test]
fn text_normalization_preserves_version_and_symbol_identity() {
    assert_eq!(key("ＦÜＲ Straße 音樂"), key("fur STRASSE 音乐"));
    assert_eq!(title_key(" *** "), "***");
    assert_ne!(title_key("***"), title_key("!!!"));
    assert_ne!(title_key("Song (Live)"), title_key("Song"));
    assert_eq!(similarity("AbCd", "abcd"), 1.0);
    assert!(collective("眾藝人"));
}

#[test]
fn an_explicit_single_track_target_still_needs_independent_tag_and_stream_evidence() {
    let mut source = file("One", 1, Some(300.0));
    assert!(hints(std::slice::from_ref(&source)).is_err());
    let hints = hints_for_target(std::slice::from_ref(&source)).unwrap();
    assert!(
        evaluate(std::slice::from_ref(&source), &hints, &[edition(&["One"])])
            .winner
            .is_some()
    );
    assert!(evaluate(
        std::slice::from_ref(&source),
        &hints,
        &[edition(&["Other"])]
    )
    .winner
    .is_none());
    for tag in &mut source.evidence.tags {
        tag.source = AudioEvidenceSource::Filename;
    }
    assert!(hints_for_target(&[source]).is_err());
}

#[test]
fn permuted_partial_album_uses_titles_over_wrong_positions_without_duration() {
    let files = vec![file("Three", 1, None), file("One", 3, None)];
    let result = selected(&files, &[edition(&["One", "Two", "Three"])]);
    let winner = result.winner.unwrap();
    assert_eq!(winner.tracks, vec![2, 0]);
    assert_eq!(winner.score, 80.0);
}

#[test]
fn duplicate_files_cannot_take_one_catalog_track_or_use_input_order_to_break_tie() {
    let files = vec![file("One", 1, Some(300.0)), file("One", 1, Some(300.0))];
    assert!(selected(&files, &[edition(&["One", "Two"])])
        .winner
        .is_none());
    let files = vec![
        file("Track 01", 1, Some(300.0)),
        file("Track 02", 1, Some(300.0)),
    ];
    assert!(selected(&files, &[edition(&["One", "Two"])])
        .winner
        .is_none());
}

#[test]
fn numeric_positions_alone_never_identify_audio() {
    let mut files = vec![file("Track 01", 1, None), file("Track 02", 2, None)];
    for f in &mut files {
        f.evidence.identity.release_ids = vec!["release".into()];
    }
    assert!(selected(&files, &[edition(&["One", "Two"])])
        .winner
        .is_none());
    assert!(title(&file("7", 1, None)).is_some());
    assert!(title(&file("01", 1, None)).is_none());
}

#[test]
fn explicit_recording_identity_can_correct_title_but_not_conflicting_release_or_duration() {
    let mut files = vec![file("Old", 1, Some(300.0))];
    files[0].evidence.identity.release_ids = vec!["release".into()];
    files[0].evidence.identity.recording_ids = vec!["recording-0".into()];
    assert_eq!(
        selected(&files, &[edition(&["New"])])
            .winner
            .unwrap()
            .tracks,
        vec![0]
    );
    files[0].evidence.identity.release_track_ids = vec!["wrong-track".into()];
    assert!(selected(&files, &[edition(&["New"])]).winner.is_none());
    files[0].evidence.identity.release_track_ids.clear();
    files[0].evidence.properties.as_mut().unwrap().duration_ms = Some(400_000.0);
    assert!(selected(&files, &[edition(&["New"])]).winner.is_none());
}

#[test]
fn strong_isrc_identity_and_conflict_use_valid_recording_codes_only() {
    let mut file = file("Old", 1, Some(300.0));
    add(&mut file, AudioTagKey::Isrc, "ISRC: US-ABC-26-00123");
    let mut ed = edition(&["New"]);
    ed.tracks[0].metadata = Some(MusicTrackMetadata {
        isrcs: vec!["USABC2600123".into()],
        ..Default::default()
    });
    assert!(pair(&file, &ed, &ed.tracks[0]) >= 1000);
    ed.tracks[0].metadata.as_mut().unwrap().isrcs = vec!["USABC2600124".into()];
    assert_eq!(pair(&file, &ed, &ed.tracks[0]), 0);
}

#[test]
fn duration_uses_longer_stream_and_discrete_close_evidence() {
    let ed = edition(&["One"]);
    assert!(pair(&file("One", 1, Some(324.0)), &ed, &ed.tracks[0]) > 0);
    assert_eq!(pair(&file("One", 1, Some(327.0)), &ed, &ed.tracks[0]), 0);
    let close = pair(&file("One", 1, Some(307.0)), &ed, &ed.tracks[0]);
    let farther = pair(&file("One", 1, Some(308.0)), &ed, &ed.tracks[0]);
    assert_eq!(close - farther, 20);
}

#[test]
fn ambiguous_recordings_block_but_equivalent_regional_editions_can_match() {
    let files = vec![file("One", 1, Some(300.0)), file("Two", 2, Some(300.0))];
    let first = edition(&["One", "Two"]);
    let mut other = first.clone();
    other.release_id = Some("other".into());
    other.selected_release.as_mut().unwrap().id = "other".into();
    let equivalent = selected(&files, &[first.clone(), other.clone()]);
    assert!(!equivalent.ambiguous);
    assert!(equivalent.winner.is_some());
    other.tracks[0].recording_id = Some("different".into());
    let ambiguous = selected(&files, &[first, other]);
    assert!(ambiguous.ambiguous);
    assert!(ambiguous.winner.is_none());
    assert_eq!(ambiguous.candidates.len(), 2);
}

#[test]
fn various_artists_is_album_credit_not_substitute_for_track_performer() {
    let mut files = vec![file("One", 1, None), file("Two", 2, None)];
    for f in &mut files {
        add(f, AudioTagKey::AlbumArtists, "群星");
    }
    let mut ed = edition(&["One", "Two"]);
    ed.selected_release.as_mut().unwrap().artist_names = Some(vec!["Various Artists".into()]);
    assert!(selected(&files, std::slice::from_ref(&ed)).winner.is_some());
    files[0]
        .evidence
        .tags
        .retain(|t| t.key != AudioTagKey::Artists);
    add(&mut files[0], AudioTagKey::Artists, "VA");
    assert!(selected(&files, &[ed]).winner.is_none());
}

#[test]
fn conflicting_scope_tags_fail_and_filename_evidence_never_becomes_tags() {
    let mut files = vec![file("One", 1, None), file("Two", 2, None)];
    add(&mut files[1], AudioTagKey::Album, "Other");
    assert_eq!(hints(&files).err().unwrap().code, "music_batch_conflict");
    files[1]
        .evidence
        .tags
        .retain(|t| t.key != AudioTagKey::Album);
    let mut guessed = AudioTag {
        key: AudioTagKey::Album,
        values: vec!["Other".into()],
        source: AudioEvidenceSource::Filename,
        tag_type: "filename".into(),
    };
    files[1].evidence.tags.push(guessed.clone());
    assert_eq!(hints(&files).unwrap().album.as_deref(), Some("Album"));
    guessed.key = AudioTagKey::Title;
    files[1].evidence.tags.push(guessed);
    assert_eq!(title(&files[1]).as_deref(), Some("Two"));
}

#[test]
fn incomplete_catalog_is_excluded_and_original_year_does_not_reject_reissue() {
    let mut files = vec![file("One", 1, Some(300.0)), file("Two", 2, Some(300.0))];
    for f in &mut files {
        add(f, AudioTagKey::OriginalDate, "1990");
    }
    let mut ed = edition(&["One", "Two"]);
    assert!(selected(&files, std::slice::from_ref(&ed)).winner.is_some());
    ed.tracks_complete = false;
    assert!(selected(&files, &[ed]).winner.is_none());
}

#[test]
fn title_version_and_performance_evidence_cannot_select_a_different_recording() {
    let mut f = file("One (Live)", 1, Some(300.0));
    let mut ed = edition(&["One"]);
    assert_eq!(pair(&f, &ed, &ed.tracks[0]), 0);
    f.evidence.tags.retain(|t| t.key != AudioTagKey::Title);
    add(&mut f, AudioTagKey::Title, "One");
    add(&mut f, AudioTagKey::Version, "Live 2020");
    assert_eq!(pair(&f, &ed, &ed.tracks[0]), 0);
    ed.tracks[0].title = "One (Live 2021)".into();
    assert_eq!(pair(&f, &ed, &ed.tracks[0]), 0);
    ed.tracks[0].title = "One (Live 2020)".into();
    assert!(pair(&f, &ed, &ed.tracks[0]) > 0);
    add(&mut f, AudioTagKey::Conductors, "Someone Else");
    ed.tracks[0].metadata = Some(MusicTrackMetadata {
        contributors: vec![MusicContributor {
            role: MusicContributorRole::Conductor,
            name: "Conductor".into(),
            artist_id: None,
            attributes: vec![],
        }],
        ..Default::default()
    });
    assert_eq!(pair(&f, &ed, &ed.tracks[0]), 0);
}

#[test]
fn classical_composer_credit_requires_the_actual_performance() {
    let mut files = vec![file("One", 1, Some(300.0)), file("Two", 2, Some(300.0))];
    let mut ed = edition(&["One", "Two"]);
    ed.selected_release.as_mut().unwrap().artist_names = Some(vec!["Conductor".into()]);
    for f in &mut files {
        f.evidence
            .tags
            .retain(|tag| tag.key != AudioTagKey::Artists);
        add(f, AudioTagKey::Artists, "Composer");
        add(f, AudioTagKey::Composers, "Composer");
        add(f, AudioTagKey::Conductors, "Conductor");
        add(f, AudioTagKey::Performers, "Player (violin)");
    }
    for track in &mut ed.tracks {
        track.artist_name = "Conductor".into();
        track.artist_names = Some(vec!["Conductor".into()]);
        track.metadata = Some(MusicTrackMetadata {
            contributors: vec![
                MusicContributor {
                    role: MusicContributorRole::Composer,
                    name: "Composer".into(),
                    artist_id: None,
                    attributes: vec![],
                },
                MusicContributor {
                    role: MusicContributorRole::Conductor,
                    name: "Conductor".into(),
                    artist_id: None,
                    attributes: vec![],
                },
                MusicContributor {
                    role: MusicContributorRole::Performer,
                    name: "Player".into(),
                    artist_id: None,
                    attributes: vec!["violin".into()],
                },
            ],
            ..Default::default()
        });
    }
    assert!(selected(&files, std::slice::from_ref(&ed)).winner.is_some());
    for f in &mut files {
        f.evidence
            .tags
            .retain(|tag| tag.key != AudioTagKey::Conductors && tag.key != AudioTagKey::Performers);
    }
    assert!(selected(&files, &[ed]).winner.is_none());
}

#[test]
fn symbol_only_album_titles_keep_their_exact_identity() {
    let mut files = vec![file("One", 1, Some(300.0)), file("Two", 2, Some(300.0))];
    for file in &mut files {
        file.evidence
            .tags
            .retain(|tag| tag.key != AudioTagKey::Album);
        add(file, AudioTagKey::Album, "***");
    }
    let mut ed = edition(&["One", "Two"]);
    ed.selected_release.as_mut().unwrap().title = "!!!".into();
    assert!(selected(&files, std::slice::from_ref(&ed)).winner.is_none());
    ed.selected_release.as_mut().unwrap().title = "***".into();
    assert!(selected(&files, std::slice::from_ref(&ed)).winner.is_some());
    ed.selected_release.as_mut().unwrap().title = "*** (Deluxe)".into();
    assert!(selected(&files, std::slice::from_ref(&ed)).winner.is_some());
    for file in &mut files {
        file.evidence
            .tags
            .retain(|tag| tag.key != AudioTagKey::Album);
        add(file, AudioTagKey::Album, "(Deluxe)");
    }
    ed.selected_release.as_mut().unwrap().title = "(Special)".into();
    assert!(selected(&files, &[ed]).winner.is_none());
}

#[test]
fn a_composer_tag_and_known_identity_do_not_hide_a_contrary_singer() {
    let ed = edition(&["One"]);
    for recording_id in [false, true] {
        let mut f = file("One", 1, Some(300.0));
        f.evidence
            .tags
            .retain(|tag| tag.key != AudioTagKey::Artists);
        add(&mut f, AudioTagKey::Artists, "Wrong singer");
        add(&mut f, AudioTagKey::Composers, "Composer");
        if recording_id {
            f.evidence.identity.recording_ids = vec!["recording-0".into()];
        } else {
            f.evidence.identity.release_ids = vec!["release".into()];
        }
        assert_eq!(pair(&f, &ed, &ed.tracks[0]), 0);
    }
    let mut files = vec![file("One", 1, Some(300.0)), file("Two", 2, Some(300.0))];
    for f in &mut files {
        f.evidence
            .tags
            .retain(|tag| tag.key != AudioTagKey::Artists);
        add(f, AudioTagKey::Artists, "Wrong singer");
        add(f, AudioTagKey::Composers, "Composer");
        add(f, AudioTagKey::AlbumArtists, "Artist");
        f.evidence.identity.release_ids = vec!["release".into()];
    }
    assert!(selected(&files, &[edition(&["One", "Two"])])
        .winner
        .is_none());
}

#[test]
fn known_identity_can_explain_verified_composer_as_artist_credits() {
    let mut ed = edition(&["One"]);
    ed.tracks[0].metadata = Some(MusicTrackMetadata {
        contributors: vec![
            MusicContributor {
                role: MusicContributorRole::Composer,
                name: "Composer".into(),
                artist_id: None,
                attributes: vec![],
            },
            MusicContributor {
                role: MusicContributorRole::Conductor,
                name: "Conductor".into(),
                artist_id: None,
                attributes: vec![],
            },
        ],
        ..Default::default()
    });
    for recording_id in [false, true] {
        let mut f = file("One", 1, Some(300.0));
        f.evidence
            .tags
            .retain(|tag| tag.key != AudioTagKey::Artists);
        add(&mut f, AudioTagKey::Artists, "Composer");
        add(&mut f, AudioTagKey::Composers, "Composer");
        assert_eq!(pair(&f, &ed, &ed.tracks[0]), 0);
        if recording_id {
            f.evidence.identity.recording_ids = vec!["recording-0".into()];
        } else {
            f.evidence.identity.release_ids = vec!["release".into()];
        }
        assert!(pair(&f, &ed, &ed.tracks[0]) > 0);
    }
    let mut batch_edition = edition(&["One", "Two"]);
    for track in &mut batch_edition.tracks {
        track.metadata = ed.tracks[0].metadata.clone();
    }
    for recording_id in [false, true] {
        let mut files = vec![file("One", 1, Some(300.0)), file("Two", 2, Some(300.0))];
        for (index, f) in files.iter_mut().enumerate() {
            f.evidence
                .tags
                .retain(|tag| tag.key != AudioTagKey::Artists);
            add(f, AudioTagKey::Artists, "Composer");
            add(f, AudioTagKey::Composers, "Composer");
            add(f, AudioTagKey::AlbumArtists, "Artist");
            if recording_id {
                f.evidence.identity.recording_ids = vec![format!("recording-{index}")];
            } else {
                f.evidence.identity.release_ids = vec!["release".into()];
            }
        }
        assert!(selected(&files, std::slice::from_ref(&batch_edition))
            .winner
            .is_some());
    }
}
