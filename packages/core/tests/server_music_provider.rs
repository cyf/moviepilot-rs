use moviepilot_core::{
    models::ServerLibrary,
    providers::{client, Jellyfin, MediaServerProvider, Plex},
};
use serde_json::{json, Value};
use wiremock::{
    matchers::{header, method, path, query_param},
    Mock, MockServer, ResponseTemplate,
};

const RELEASE: &str = "10000000-0000-4000-8000-000000000001";
const GROUP: &str = "20000000-0000-4000-8000-000000000001";
const RECORDING: &str = "30000000-0000-4000-8000-000000000001";
const TRACK: &str = "40000000-0000-4000-8000-000000000001";

fn library() -> ServerLibrary {
    ServerLibrary {
        id: "music".into(),
        name: "Native 音乐".into(),
        kind: "music".into(),
        locations: vec![],
    }
}

fn jellyfin(server: &MockServer) -> Jellyfin {
    Jellyfin {
        client: client().unwrap(),
        base: server.uri(),
        key: "private-music-key".into(),
    }
}

fn plex(server: &MockServer) -> Plex {
    Plex {
        client: client().unwrap(),
        base: server.uri(),
        key: "private-music-key".into(),
    }
}

async fn jellyfin_page(server: &MockServer, rows: Vec<Value>) {
    Mock::given(method("GET"))
        .and(path("/Items"))
        .and(header("X-Emby-Token", "private-music-key"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"TotalRecordCount":rows.len(),"Items":rows})),
        )
        .mount(server)
        .await;
}

async fn plex_page(server: &MockServer, rows: Vec<Value>) {
    Mock::given(method("GET"))
        .and(path("/library/sections/music/all"))
        .and(header("X-Plex-Token", "private-music-key"))
        .and(header("Accept", "application/json"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"MediaContainer":{"totalSize":rows.len(),"offset":0,"Metadata":rows}}),
        ))
        .mount(server)
        .await;
}

#[tokio::test]
async fn jellyfin_emby_music_library_types_and_album_page_keep_native_artist_and_edition_facts() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/Library/VirtualFolders"))
        .and(header("X-Emby-Token", "private-music-key"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            {"ItemId":"music","Name":"Music","CollectionType":"music","Locations":["/Media/Music"]},
            {"ItemId":"audio","Name":"Audio","CollectionType":"audio","Locations":[]},
            {"ItemId":"videos","Name":"Music videos","CollectionType":"musicvideos","Locations":[]},
            {"ItemId":"books","Name":"Books","CollectionType":"books","Locations":[]}
        ])))
        .mount(&server)
        .await;
    let provider = jellyfin(&server);
    let libraries = provider.libraries().await.unwrap();
    assert_eq!(libraries.len(), 3);
    assert!(libraries.iter().all(|library| library.kind == "music"));
    Mock::given(method("GET")).and(path("/Items"))
        .and(query_param("ParentId", "music"))
        .and(query_param("IncludeItemTypes", "MusicAlbum"))
        .and(query_param("Recursive", "true"))
        .and(query_param("StartIndex", "200"))
        .and(query_param("Limit", "200"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"TotalRecordCount":201,"Items":[{
            "Id":"album","Type":"MusicAlbum","Name":"专辑 夜曲","AlbumArtist":"Album artist",
            "AlbumArtists":["Album artist","合作音乐人"],"Artists":["Track artist"],
            "ArtistItems":[{"Id":"artist","Name":"Another artist"}],"ChildCount":12,"ProductionYear":2026,
            "ProviderIds":{"MusicBrainzAlbum":RELEASE.to_uppercase(),"musicbrainzrelease":RELEASE,"musicbrainzreleasegroup":GROUP,"Tmdb":"1234"},
            "Path":"/Media/Music/夜曲"
        }]}))).mount(&server).await;
    let page = provider.page(&libraries[0], 200, false).await.unwrap();
    assert_eq!(page.total, 201);
    let album = &page.items[0];
    assert_eq!(album.kind, "album");
    assert_eq!(album.tmdb_id, None);
    assert_eq!(album.recognition.resolution, 0);
    let music = album.music.as_ref().unwrap();
    assert_eq!(music.album_title, "专辑 夜曲");
    assert_eq!(music.album_id, None);
    assert_eq!(music.track_count, Some(12));
    assert_eq!(music.release_id.as_deref(), Some(RELEASE));
    assert_eq!(music.release_group_id.as_deref(), Some(GROUP));
    assert!(music.album_artists.contains(&"合作音乐人".to_string()));
    assert!(music.artists.contains(&"Another artist".to_string()));
}

#[tokio::test]
async fn jellyfin_emby_credit_arrays_accept_strings_name_guid_pairs_and_lowercase_names() {
    let server = MockServer::start().await;
    jellyfin_page(&server,vec![
        json!({"Id":"strings","Type":"MusicAlbum","Name":"Strings","AlbumArtists":["Album artist"],"Artists":["Singer"],"ArtistItems":[{"Name":"Guest","Id":"guest-id"}]}),
        json!({"Id":"pairs","Type":"MusicAlbum","Name":"Pairs","AlbumArtists":[{"Name":"Album artist","Id":"album-artist-id"}],"Artists":[{"name":"Singer","id":"singer-id"}],"ArtistItems":[{"name":"Guest","Id":"guest-id"}]}),
        json!({"Id":"mixed","Type":"MusicAlbum","Name":"Mixed","AlbumArtists":["Album artist",{"Name":"共同音乐人","Id":"collaborator"},{"name":"Album artist"},null,{"Id":"unnamed-id"}],"AlbumArtist":"Album artist","Artists":[{"Name":"Singer"},"Second singer",{"name":"Singer"}],"ArtistItems":[{"Name":"Guest","name":" Guest "},"Second singer",{"Id":"another-unnamed-id"}]}),
    ]).await;
    let page = jellyfin(&server).page(&library(), 0, false).await.unwrap();
    for item in &page.items[..2] {
        let music = item.music.as_ref().unwrap();
        assert_eq!(music.album_artists, vec!["Album artist"]);
        assert_eq!(music.artists, vec!["Singer", "Guest"]);
    }
    let mixed = page.items[2].music.as_ref().unwrap();
    assert_eq!(mixed.album_artists, vec!["Album artist", "共同音乐人"]);
    assert_eq!(mixed.artists, vec!["Singer", "Second singer", "Guest"]);
    assert!(!serde_json::to_string(&page.items)
        .unwrap()
        .contains("unnamed-id"));
}

#[tokio::test]
async fn malformed_oversized_or_conflicting_object_artist_names_reject_the_page() {
    let server = MockServer::start().await;
    for credits in [
        json!([{"Name":"Artist","name":"Another artist"}]),
        json!([{"Name":42}]),
        json!([{"name":"x".repeat(2001)}]),
    ] {
        server.reset().await;
        jellyfin_page(
            &server,
            vec![json!({"Id":"album","Type":"MusicAlbum","Name":"Album","AlbumArtists":credits})],
        )
        .await;
        assert_eq!(
            jellyfin(&server)
                .page(&library(), 0, false)
                .await
                .err()
                .unwrap()
                .code,
            "server_response"
        );
    }
}

#[tokio::test]
async fn jellyfin_track_stream_claims_are_separate_from_names_recording_ids_and_virtual_paths() {
    let server = MockServer::start().await;
    jellyfin_page(&server, vec![json!({
        "Id":"track","Type":"Audio","Name":"MP3 320kbps filename claim","Album":"Exact album",
        "AlbumId":"album","ParentId":"disc-folder","Artists":["歌手"],"AlbumArtists":["Album artist"],
        "ParentIndexNumber":2,"IndexNumber":7,
        "ProviderIds":{"MusicBrainzTrack":RECORDING,"MusicBrainzReleaseTrack":TRACK,"MusicBrainzAlbum":RELEASE},
        "Path":"https://remote.invalid/stream?api_key=private-music-key",
        "MediaStreams":[{"Type":"Audio","Codec":"FLAC","SampleRate":96000,"BitDepth":24,"BitRate":2304000,"Channels":2}],
        "MediaSources":[{"Path":"/Music/07 song.flac","MediaStreams":[{"Type":"Audio","Codec":"FLAC","SampleRate":"96000","BitDepth":24,"BitRate":2304000,"Channels":2}]}]
    }),json!({"Id":"virtual","Type":"Audio","Name":"Virtual","Path":"/not-present.flac","IsVirtualItem":true})]).await;
    let page = jellyfin(&server).page(&library(), 0, true).await.unwrap();
    let track = &page.items[0];
    assert_eq!(track.paths, vec!["/Music/07 song.flac"]);
    assert_eq!(track.series_id, None);
    assert!(track.episodes.is_empty());
    let facts = track.music.as_ref().unwrap();
    assert_eq!(facts.album_id.as_deref(), Some("album"));
    assert_eq!((facts.disc, facts.position), (Some(2), Some(7)));
    assert_eq!(facts.recording_id.as_deref(), Some(RECORDING));
    assert_eq!(facts.release_track_id.as_deref(), Some(TRACK));
    assert_eq!(facts.audio.len(), 1);
    assert_eq!(facts.audio[0].codec, "flac");
    assert_eq!(facts.audio[0].sample_rate_hz, Some(96000));
    assert_eq!(facts.audio[0].bitrate_bps, Some(2_304_000));
    assert_eq!(facts.audio[0].bit_depth, Some(24));
    assert!(page.items[1].paths.is_empty());
    assert!(page.items[1].music.as_ref().unwrap().audio.is_empty());
    assert!(!serde_json::to_string(&page.items)
        .unwrap()
        .contains("private-music-key"));
    let requests = server.received_requests().await.unwrap();
    assert!(requests[0]
        .url
        .query_pairs()
        .any(|(key, value)| key == "IncludeItemTypes" && value == "Audio"));
}

#[tokio::test]
async fn plex_music_sections_albums_and_tracks_use_types_nine_and_ten_and_audio_bitrate_units() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/library/sections"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"MediaContainer":{"Directory":[
                {"key":"music","type":"artist","title":"Music","Location":[{"path":"/Music"}]},
                {"key":"older","type":"music","title":"Older music","Location":[]},
                {"key":"photos","type":"photo","title":"Photos","Location":[]}
            ]}}),
        ))
        .mount(&server)
        .await;
    let provider = plex(&server);
    let libraries = provider.libraries().await.unwrap();
    assert_eq!(libraries.len(), 2);
    assert!(libraries.iter().all(|library| library.kind == "music"));
    Mock::given(method("GET")).and(path("/library/sections/music/all"))
        .and(query_param("type", "9")).and(query_param("includeGuids", "1")).and(query_param("includeMedia", "1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"MediaContainer":{"totalSize":1,"offset":0,"Metadata":[{
            "ratingKey":"album","type":"album","title":"Album","parentTitle":"Album artist","leafCount":2,
            "Location":[{"path":"/Music/Album"}],"Guid":[{"id":format!("mbid://release-group/{GROUP}")},{"id":format!("musicbrainz://release/{RELEASE}?X-Plex-Token=private-music-key")}]
        }]}}))).mount(&server).await;
    Mock::given(method("GET")).and(path("/library/sections/music/all"))
        .and(query_param("type", "10")).and(query_param("X-Plex-Container-Start", "0"))
        .and(query_param("X-Plex-Container-Size", "200")).and(query_param("includeGuids", "1")).and(query_param("includeMedia", "1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"MediaContainer":{"totalSize":1,"offset":0,"Metadata":[{
            "ratingKey":"track","type":"track","title":"Song","parentRatingKey":"album","parentTitle":"Album",
            "grandparentTitle":"Album artist","parentIndex":1,"index":2,"Guid":[{"id":format!("mbid://recording/{RECORDING}")},{"id":format!("mbid://{TRACK}")}],
            "Media":[{"audioCodec":"flac","audioChannels":2,"bitrate":2500,"Part":[{"file":"/Music/02.flac","Stream":[{"streamType":2,"codec":"flac","samplingRate":96000,"bitDepth":24,"bitrate":2399,"channels":2}]}]}]
        }]}}))).mount(&server).await;
    let album = provider
        .page(&library(), 0, false)
        .await
        .unwrap()
        .items
        .remove(0);
    assert!(!serde_json::to_string(&album)
        .unwrap()
        .contains("private-music-key"));
    let music = album.music.unwrap();
    assert_eq!(music.release_id.as_deref(), Some(RELEASE));
    assert_eq!(music.release_group_id.as_deref(), Some(GROUP));
    assert_eq!(music.track_count, Some(2));
    let track = provider
        .page(&library(), 0, true)
        .await
        .unwrap()
        .items
        .remove(0);
    let music = track.music.as_ref().unwrap();
    assert_eq!(music.album_id.as_deref(), Some("album"));
    assert_eq!(music.artists, vec!["Album artist"]);
    assert_eq!(music.recording_id.as_deref(), Some(RECORDING));
    assert_eq!(
        music.release_track_id, None,
        "untyped Plex mbid GUIDs cannot become release-track identity"
    );
    assert_eq!(music.audio[0].bitrate_bps, Some(2_399_000));
    assert_eq!(music.audio[0].sample_rate_hz, Some(96000));
    assert_eq!(music.audio[0].bit_depth, Some(24));
    assert!(!serde_json::to_string(&track)
        .unwrap()
        .contains("private-music-key"));
}

#[tokio::test]
async fn absent_music_measurements_and_bare_plex_musicbrainz_guids_remain_unknown() {
    let server = MockServer::start().await;
    plex_page(&server, vec![json!({"ratingKey":"album","type":"album","title":"FLAC 24bit 192kHz Album","guid":format!("mbid://{RELEASE}")})]).await;
    let page = plex(&server).page(&library(), 0, false).await.unwrap();
    let facts = page.items[0].music.as_ref().unwrap();
    assert_eq!(facts.track_count, None);
    assert_eq!(facts.release_id, None);
    assert_eq!(facts.release_group_id, None);
    assert!(facts.audio.is_empty());
    assert!(facts.artists.is_empty());
    assert!(page.items[0].paths.is_empty());
}

#[tokio::test]
async fn virtual_catalog_albums_do_not_claim_available_song_counts() {
    let server = MockServer::start().await;
    jellyfin_page(
        &server,
        vec![json!({
            "Id":"album","Type":"MusicAlbum","Name":"Album","AlbumArtist":"Artist",
            "song_count":12,"Path":"/not-present/Album","LocationType":"Virtual"
        })],
    )
    .await;
    let page = jellyfin(&server).page(&library(), 0, false).await.unwrap();
    assert!(page.items[0].paths.is_empty());
    assert_eq!(page.items[0].music.as_ref().unwrap().track_count, None);
}

#[tokio::test]
async fn album_count_aliases_preserve_reported_zero_null_and_equal_values_on_both_protocols() {
    let server = MockServer::start().await;
    for plex_wire in [false, true] {
        server.reset().await;
        let row = |id: &str| {
            if plex_wire {
                json!({"ratingKey":id,"type":"album","title":"Album"})
            } else {
                json!({"Id":id,"Type":"MusicAlbum","Name":"Album"})
            }
        };
        let mut rows = Vec::new();
        for (index, alias) in [
            "ChildCount",
            "child_count",
            "SongCount",
            "songCount",
            "song_count",
            "TrackCount",
            "trackCount",
            "track_count",
            "LeafCount",
            "leafCount",
        ]
        .iter()
        .enumerate()
        {
            let mut item = row(&format!("album{index}"));
            item[*alias] = if index % 2 == 0 { json!(6) } else { json!("6") };
            rows.push(item);
        }
        rows.push(row("missing"));
        let mut null = row("null");
        null["ChildCount"] = Value::Null;
        null["leafCount"] = Value::Null;
        rows.push(null);
        let mut zero = row("zero");
        zero["SongCount"] = json!(0);
        rows.push(zero);
        let mut same = row("same");
        same["ChildCount"] = Value::Null;
        same["track_count"] = json!(4);
        same["LeafCount"] = json!("4");
        rows.push(same);
        let page = if plex_wire {
            plex_page(&server, rows).await;
            plex(&server).page(&library(), 0, false).await.unwrap()
        } else {
            jellyfin_page(&server, rows).await;
            jellyfin(&server).page(&library(), 0, false).await.unwrap()
        };
        let counts = page
            .items
            .iter()
            .map(|item| item.music.as_ref().unwrap().track_count)
            .collect::<Vec<_>>();
        assert_eq!(&counts[..10], &[Some(6); 10]);
        assert_eq!(&counts[10..], &[None, None, Some(0), Some(4)]);
    }
}

#[tokio::test]
async fn contradictory_or_invalid_album_count_aliases_reject_the_page_on_both_protocols() {
    let server = MockServer::start().await;
    for plex_wire in [false, true] {
        for fields in [
            json!({"ChildCount":2,"song_count":3}),
            json!({"trackCount":0,"leafCount":2}),
            json!({"TrackCount":2,"LeafCount":"unknown"}),
            json!({"SongCount":-1}),
        ] {
            server.reset().await;
            let mut row = if plex_wire {
                json!({"ratingKey":"album","type":"album","title":"Album"})
            } else {
                json!({"Id":"album","Type":"MusicAlbum","Name":"Album"})
            };
            row.as_object_mut()
                .unwrap()
                .extend(fields.as_object().unwrap().clone());
            let result = if plex_wire {
                plex_page(&server, vec![row]).await;
                plex(&server).page(&library(), 0, false).await
            } else {
                jellyfin_page(&server, vec![row]).await;
                jellyfin(&server).page(&library(), 0, false).await
            };
            assert_eq!(result.err().unwrap().code, "server_response");
        }
    }
}

#[tokio::test]
async fn malformed_or_conflicting_musicbrainz_ids_fail_the_page_instead_of_guessing_an_edition() {
    let server = MockServer::start().await;
    for providers in [
        json!({"MusicBrainzAlbum":"invalid"}),
        json!({"MusicBrainzAlbum":"00000000-0000-0000-0000-000000000000"}),
        json!({"MusicBrainzAlbum":RELEASE.replace('-',"")}),
        json!({"MusicBrainzAlbum":RELEASE,"musicbrainzalbum":GROUP}),
        json!({"MusicBrainzTrack":RECORDING,"MusicBrainzRecording":TRACK}),
    ] {
        server.reset().await;
        jellyfin_page(
            &server,
            vec![json!({"Id":"album","Type":"MusicAlbum","Name":"Album","ProviderIds":providers})],
        )
        .await;
        let error = jellyfin(&server)
            .page(&library(), 0, false)
            .await
            .err()
            .unwrap();
        assert_eq!(error.code, "server_response");
    }
}

#[tokio::test]
async fn audio_claim_bounds_and_conflicting_explicit_plex_guids_are_rejected() {
    let server = MockServer::start().await;
    for row in [
        json!({"ratingKey":"track","type":"track","title":"Song","Guid":[{"id":format!("mbid://release/{RELEASE}")},{"id":format!("musicbrainz://release/{GROUP}")}]}),
        json!({"ratingKey":"track","type":"track","title":"Song","Media":[{"audioCodec":"flac","bitrate":1000001}]}),
        json!({"ratingKey":"track","type":"track","title":"Song","Media":[{"Part":[{"Stream":[{"streamType":2,"codec":"flac","bitDepth":999}]}]}]}),
    ] {
        server.reset().await;
        plex_page(&server, vec![row]).await;
        assert_eq!(
            plex(&server)
                .page(&library(), 0, true)
                .await
                .err()
                .unwrap()
                .code,
            "server_response"
        );
    }
    server.reset().await;
    jellyfin_page(&server, vec![json!({"Id":"album","Type":"MusicAlbum","Name":"Album","Artists":(0..65).map(|n|format!("Artist {n}")).collect::<Vec<_>>()})]).await;
    assert_eq!(
        jellyfin(&server)
            .page(&library(), 0, false)
            .await
            .err()
            .unwrap()
            .code,
        "server_response"
    );
}

#[tokio::test]
async fn music_page_lanes_reject_wrong_entities_and_plex_offset_changes() {
    let server = MockServer::start().await;
    for (row, tracks) in [
        (json!({"Id":"movie","Type":"Movie","Name":"Video"}), false),
        (
            json!({"Id":"album","Type":"MusicAlbum","Name":"Album"}),
            true,
        ),
        (json!({"Id":"track","Type":"Audio","Name":"Track"}), false),
    ] {
        server.reset().await;
        jellyfin_page(&server, vec![row]).await;
        assert_eq!(
            jellyfin(&server)
                .page(&library(), 0, tracks)
                .await
                .err()
                .unwrap()
                .code,
            "server_response"
        );
    }
    server.reset().await;
    Mock::given(method("GET")).and(path("/library/sections/music/all"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"MediaContainer":{"totalSize":2,"offset":1,"Metadata":[{"ratingKey":"album","type":"album","title":"Album"}]}}))).mount(&server).await;
    assert_eq!(
        plex(&server)
            .page(&library(), 0, false)
            .await
            .err()
            .unwrap()
            .code,
        "server_response"
    );
}
