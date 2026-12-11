use super::*;
use MusicResourceMatchReason as Reason;
use MusicResourceMatchStatus as Status;

fn fixture(title: &str, artist: &str) -> MusicAcquisitionTarget {
    serde_json::from_value(serde_json::json!({
        "id":"target", "created_at":"2026-01-01", "tracks":[], "tracks_complete":false,
        "album": {"id":"33333333-3333-4333-8333-333333333333", "title":title,
            "artist_id":null,"artist_name":artist,"release_date":"2000-01-01",
            "release_type":"Album","track_count":null,"cover":null},
        "release": {"id":"22222222-2222-4222-8222-222222222222","title":title,
            "date":"2020-01-01","country":null,"status":null,"packaging":null,
            "formats":[],"track_count":null,"cover":null,"artist_name":artist,
            "artist_names":[artist],"disc_count":null,"artist_credits":null}
    }))
    .unwrap()
}

fn reason(target: &MusicAcquisitionTarget, text: &str, expected: Reason) {
    let found = match_resource(target, text);
    assert!(found.reasons.contains(&expected), "{text}: {found:?}");
    assert_ne!(found.status, Status::Matched, "{text}");
}

#[test]
fn full_titles_and_anchored_artists_match_in_either_order() {
    let target = fixture("Album", "Artist");
    for title in [
        "Artist - Album",
        "Album - Artist",
        "Artist - Album [FLAC]",
        "Artist - Album [24 bit 96 kHz] WEB-DL",
        "Artist - Album (2020) FLAC",
    ] {
        let found = match_resource(&target, title);
        assert_eq!(found.status, Status::Matched, "{title}: {found:?}");
        assert!(found.title_matches && found.artist_matches);
    }
}

#[test]
fn technical_tails_share_the_audio_parsers_supported_spellings() {
    let target = fixture("Album", "Artist");
    for tail in [
        "WavPack",
        "WAVE",
        "AIF",
        "AIFF",
        "PCM",
        "VORBIS",
        "WMA",
        "M4A",
        "DSD64",
        "DSD128",
        "DSD256",
        "DSD512",
        "DSF",
        "DFF",
        "SACD",
        "FLAC24bit96kHz",
        "ALAC [16B-44.1kHz]",
        "FLAC [20bit 705.6kHz]",
        "WAV [32bit 768kHz]",
        "FLAC [24/96]",
        "FLAC [24bit 352800Hz]",
        "MP3 320kbps",
        "WMA Lossless",
    ] {
        let title = format!("Artist - Album {tail}");
        assert_eq!(
            match_resource(&target, &title).status,
            Status::Matched,
            "{title}"
        );
    }
    for tail in [
        "FLACulent",
        "PCMatic",
        "WavPack Unknown",
        "FLAC Other Album",
    ] {
        assert_eq!(
            match_resource(&target, &format!("Artist - Album {tail}")).status,
            Status::Rejected,
            "{tail}"
        );
    }
}

#[test]
fn saved_release_title_and_compact_quality_tail_match_real_acquisition_fixture() {
    let mut target = fixture("Discovery 夜曲", "Daft Punk");
    target.release.title = "Discovery 夜曲 日本版".into();
    let found = match_resource(&target, "Daft Punk Discovery 夜曲 日本版 FLAC 24bit 96kHz");
    assert_eq!(found.status, Status::Matched, "{found:?}");
    assert!(found.title_matches && found.artist_matches);
}

#[test]
fn short_artists_and_short_titles_do_not_match_other_names() {
    let target = fixture("Red", "Ann");
    for title in [
        "Anna - Red",
        "Annabelle - Red",
        "Ann - Red Moon",
        "Ann - The Red",
        "Joann - Red",
        "Red - Anna",
        "Ann - Red - Other Album",
    ] {
        assert_eq!(
            match_resource(&target, title).status,
            Status::Rejected,
            "{title}"
        );
    }
    reason(&target, "Red", Reason::ArtistUnverified);
}

#[test]
fn cjk_compact_titles_preserve_full_identity() {
    let target = fixture("天空", "王菲");
    for title in [
        "王菲《天空》[FLAC]",
        "王菲的天空",
        "天空 - 王菲",
        "王菲 - 天空",
    ] {
        assert_eq!(
            match_resource(&target, title).status,
            Status::Matched,
            "{title}"
        );
    }
    for title in ["王菲菲《天空》", "王菲《天空之城》", "王菲《天空》精选"] {
        assert_eq!(
            match_resource(&target, title).status,
            Status::Rejected,
            "{title}"
        );
    }
    assert_eq!(
        match_resource(&fixture("後來", "劉若英"), "刘若英 - 后来").status,
        Status::Matched
    );
}

#[test]
fn unicode_casefold_width_and_accents_are_normalized() {
    assert_eq!(
        match_resource(&fixture("Café", "Straße"), "ＳＴＲＡＳＳＥ - CAFE [FLAC]").status,
        Status::Matched
    );
}

#[test]
fn symbol_only_titles_remain_distinct() {
    for symbol in ["***", "!!!", "-"] {
        let target = fixture(symbol, "Artist");
        assert_eq!(
            match_resource(&target, &format!("Artist - {symbol}")).status,
            Status::Matched,
            "{symbol}"
        );
        assert_eq!(
            match_resource(&target, "Artist - ???").status,
            Status::Rejected
        );
    }
}

#[test]
fn editions_are_separate_from_the_album_body() {
    let ordinary = fixture("Album", "Artist");
    reason(
        &ordinary,
        "Artist - Album (Deluxe Edition)",
        Reason::EditionUnverified,
    );
    let mut deluxe = ordinary;
    deluxe.release.title = "Album (Deluxe Edition)".into();
    reason(&deluxe, "Artist - Album", Reason::EditionUnverified);
    assert_eq!(
        match_resource(&deluxe, "Artist - Album (Deluxe Edition)").status,
        Status::Matched
    );
}

#[test]
fn recording_versions_never_silently_become_studio() {
    let studio = fixture("Album", "Artist");
    for version in [
        "Live",
        "Remix",
        "Demo",
        "Instrumental",
        "Acoustic",
        "Re-recorded",
        "Taylor's Version",
        "现场",
    ] {
        reason(
            &studio,
            &format!("Artist - Album ({version})"),
            Reason::VersionMismatch,
        );
    }
    let live = fixture("Album (Live 2019-01-02)", "Artist");
    assert_eq!(
        match_resource(&live, "Artist - Album (Live 2019-01-02)").status,
        Status::Matched
    );
    reason(
        &live,
        "Artist - Album (Live 2019-01-03)",
        Reason::VersionMismatch,
    );
    reason(&live, "Artist - Album (Live 2020)", Reason::VersionMismatch);
    reason(&live, "Artist - Album", Reason::VersionMismatch);
    assert_eq!(
        match_resource(&fixture("Album - Live", "Artist"), "Artist - Album - Live").status,
        Status::Matched
    );
}

#[test]
fn artist_names_are_not_recording_version_evidence() {
    assert_eq!(
        match_resource(&fixture("Album", "Live"), "Live - Album").status,
        Status::Matched
    );
    assert_eq!(
        match_resource(
            &fixture("Live Through This", "Hole"),
            "Hole - Live Through This"
        )
        .status,
        Status::Matched
    );
}

#[test]
fn collaboration_requires_complete_credits() {
    let mut collaboration = fixture("Album", "Artist & Guest");
    collaboration.release.artist_names = Some(vec!["Artist".into(), "Guest".into()]);
    assert_eq!(
        match_resource(&collaboration, "Artist & Guest - Album").status,
        Status::Matched
    );
    assert_eq!(
        match_resource(&collaboration, "Artist - Album").status,
        Status::Rejected
    );
    reason(
        &fixture("Album", "Artist"),
        "Artist - Album (feat. Guest)",
        Reason::FeaturedCreditUnverified,
    );
    let featuring = fixture("Album (feat. Guest)", "Artist");
    assert_eq!(
        match_resource(&featuring, "Artist - Album (feat. Guest)").status,
        Status::Matched
    );
    reason(
        &featuring,
        "Artist - Album (feat. Stranger)",
        Reason::FeaturedCreditUnverified,
    );
}

#[test]
fn known_collaboration_components_cannot_collapse_into_another_artist() {
    for use_credits in [false, true] {
        let mut target = fixture("Album", "Artist & Guest");
        target.release.artist_names = Some(vec!["Artist".into(), "Guest".into()]);
        if use_credits {
            target.release.artist_names = None;
            target.release.artist_credits = Some(
                serde_json::from_value(serde_json::json!([
                    {"id":null,"name":"Artist","sort_name":null,"joinphrase":" & "},
                    {"id":null,"name":"Guest","sort_name":null,"joinphrase":""}
                ]))
                .unwrap(),
            );
        }
        for title in [
            "Artist & Guest - Album",
            "Artist / Guest - Album",
            "Album - Artist & Guest",
        ] {
            assert_eq!(
                match_resource(&target, title).status,
                Status::Matched,
                "{title}"
            );
        }
        for title in [
            "ArtistGuest - Album",
            "Album - ArtistGuest",
            "ArtistGuestr - Album",
        ] {
            let found = match_resource(&target, title);
            assert_ne!(found.status, Status::Matched, "{title}: {found:?}");
            assert!(!found.artist_matches, "{title}");
        }
    }
}

#[test]
fn credit_boundaries_preserve_single_artist_punctuation_and_cjk_names() {
    for (artist, title) in [
        ("AC/DC", "AC/DC - Album"),
        ("P!nk", "P!nk - Album"),
        ("Guns N’ Roses", "Guns N' Roses - Album"),
        ("周杰倫", "周杰伦《Album》"),
    ] {
        assert_eq!(
            match_resource(&fixture("Album", artist), title).status,
            Status::Matched,
            "{title}"
        );
    }
    let mut target = fixture("天空", "王菲、陈奕迅");
    target.release.artist_names = Some(vec!["王菲".into(), "陈奕迅".into()]);
    for title in ["王菲、陳奕迅《天空》", "天空 - 王菲 / 陈奕迅"] {
        assert_eq!(
            match_resource(&target, title).status,
            Status::Matched,
            "{title}"
        );
    }
    assert_ne!(
        match_resource(&target, "王菲陈奕迅《天空》").status,
        Status::Matched
    );
}

#[test]
fn years_keep_original_and_release_provenance() {
    let target = fixture("Album", "Artist");
    for title in [
        "Artist - Album (2000)",
        "Artist - Album (2020)",
        "Artist - Album [original year: 2000] [release year: 2020]",
    ] {
        assert_eq!(
            match_resource(&target, title).status,
            Status::Matched,
            "{title}"
        );
    }
    reason(&target, "Artist - Album (2010)", Reason::YearMismatch);
    reason(
        &target,
        "Artist - Album [release year: 2000]",
        Reason::YearMismatch,
    );
    reason(
        &target,
        "Artist - Album [original year: 2020]",
        Reason::YearMismatch,
    );
    assert_eq!(
        match_resource(&fixture("1989", "Artist"), "Artist - 1989").status,
        Status::Matched
    );
}

#[test]
fn singles_and_track_scopes_are_candidates_for_an_album() {
    let target = fixture("Album", "Artist");
    for title in [
        "Artist - Album [Single]",
        "Artist - Album [EP]",
        "Artist - 01 Album",
        "Artist - Album [CD1]",
    ] {
        reason(&target, title, Reason::PartialAlbum);
    }
    let mut single = target;
    single.album.release_type = Some("Single".into());
    assert_eq!(
        match_resource(&single, "Artist - Album [Single]").status,
        Status::Matched
    );
}

#[test]
fn an_ep_type_label_does_not_prove_a_complete_track_or_disc_scope() {
    let mut target = fixture("Album", "Artist");
    target.album.release_type = Some("EP".into());
    assert_eq!(
        match_resource(&target, "Artist - Album [EP]").status,
        Status::Matched
    );
    for title in [
        "Artist - 01 Album",
        "Artist - Album [CD1]",
        "Artist - Album [Disc 2] [EP]",
        "Artist - 01 Album [EP]",
        "Artist - Album [Single]",
    ] {
        let found = match_resource(&target, title);
        assert_eq!(found.status, Status::Candidate, "{title}: {found:?}");
        assert!(found.reasons.contains(&Reason::PartialAlbum), "{title}");
    }
    target.album.release_type = Some("Album".into());
    assert_eq!(
        match_resource(&target, "Artist - Album [Album]").status,
        Status::Matched
    );
    reason(&target, "Artist - Album [Single]", Reason::PartialAlbum);
}

#[test]
fn only_recognized_musicbrainz_markers_are_identity_evidence() {
    let target = fixture("Album", "Artist");
    for suffix in [
        "MusicBrainz release id: aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
        "https://musicbrainz.org/release-group/aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
    ] {
        reason(
            &target,
            &format!("Artist - Album [{suffix}]"),
            Reason::IdentityConflict,
        );
    }
    assert_eq!(
        match_resource(
            &target,
            &format!(
                "Artist - Album [MusicBrainz release id: {}]",
                target.release.id
            )
        )
        .status,
        Status::Matched
    );
    let arbitrary = match_resource(
        &target,
        "Artist - Album [aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa]",
    );
    assert!(!arbitrary.reasons.contains(&Reason::IdentityConflict));
    assert_eq!(arbitrary.status, Status::Rejected);
}

#[test]
fn missing_target_artist_cannot_be_verified() {
    reason(&fixture("Album", ""), "Album", Reason::TargetArtistMissing);
}
