use moviepilot_core::{
    commands::CommandRequest,
    music::{library::MusicLibraryFile, recognition::*, MusicCatalogSource},
    vault::Vault,
    Engine, Result,
};
use serde_json::{json, Value};
use std::{fs, path::PathBuf, sync::Arc, time::Duration};
use tempfile::{tempdir, TempDir};
use wiremock::{
    matchers::{method, path, query_param},
    Mock, MockServer, ResponseTemplate,
};

const GROUP: &str = "33333333-3333-4333-8333-333333333333";
const RELEASE: &str = "22222222-2222-4222-8222-222222222222";
const RECORDING: &str = "11111111-1111-4111-8111-111111111111";
const TRACK: &str = "44444444-4444-4444-8444-444444444444";
const OTHER: &str = "55555555-5555-4555-8555-555555555555";
const LONG: &str = "66666666-6666-4666-8666-666666666666";
const ARTIST: &str = "77777777-7777-4777-8777-777777777777";

struct NoVault;
impl Vault for NoVault {
    fn get(&self, _: &str) -> Result<String> {
        panic!("music recognition must not read credentials")
    }
    fn set(&self, _: &str, _: &str) -> Result<()> {
        panic!("music recognition must not write credentials")
    }
}

struct Harness {
    _root: TempDir,
    engine: Arc<Engine>,
    source: PathBuf,
    file: MusicLibraryFile,
    server: MockServer,
}

fn tagged_audio(comments: Option<&[&str]>) -> Vec<u8> {
    let original = include_bytes!("fixtures/audio/flac-16-44100.flac");
    let Some(comments) = comments else {
        return original.to_vec();
    };
    let mut offset = 4;
    loop {
        let length = u32::from_be_bytes([
            0,
            original[offset + 1],
            original[offset + 2],
            original[offset + 3],
        ]) as usize;
        let end = offset + 4 + length;
        if original[offset] & 0x7f == 4 {
            let vendor = b"MoviePilot test";
            let mut body = (vendor.len() as u32).to_le_bytes().to_vec();
            body.extend_from_slice(vendor);
            body.extend_from_slice(&(comments.len() as u32).to_le_bytes());
            for comment in comments {
                body.extend_from_slice(&(comment.len() as u32).to_le_bytes());
                body.extend_from_slice(comment.as_bytes());
            }
            let mut file = original[..offset + 1].to_vec();
            file.extend_from_slice(&(body.len() as u32).to_be_bytes()[1..]);
            file.extend(body);
            file.extend_from_slice(&original[end..]);
            return file;
        }
        assert_eq!(original[offset] & 0x80, 0);
        offset = end;
    }
}

impl Harness {
    async fn new(comments: Option<&[&str]>) -> Self {
        let root = tempdir().unwrap();
        let music = root.path().join("music");
        fs::create_dir(&music).unwrap();
        let source = music.join("Lossless 24bit 192kHz claims.flac");
        fs::write(&source, tagged_audio(comments)).unwrap();
        let engine = Engine::with_vault(&root.path().join("profile"), Arc::new(NoVault)).unwrap();
        let server = MockServer::start().await;
        let mut settings = engine.settings().unwrap();
        settings.musicbrainz_url = format!("{}/ws/2", server.uri());
        // Keyword recognition consults every configured catalog source.
        // This fixture only answers MusicBrainz.
        settings.theaudiodb_url.clear();
        settings.douban_url.clear();
        engine.save_settings(settings).unwrap();
        let file = scan(&engine, &music).await;
        Self {
            _root: root,
            engine,
            source,
            file,
            server,
        }
    }
    async fn preview(&self, track: &str) -> MusicRecognitionReview {
        self.engine
            .preview_music_recognition(&self.file.id, GROUP, RELEASE, track)
            .await
            .unwrap()
    }
    async fn state(&self) -> MusicRecognitionState {
        self.engine.music_recognition(&self.file.id).await.unwrap()
    }
}

async fn scan(engine: &Arc<Engine>, root: &std::path::Path) -> MusicLibraryFile {
    let job = engine
        .scan_music_library(root.to_str().unwrap())
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let page = engine.music_library(1).unwrap();
            if page
                .scan
                .as_ref()
                .is_some_and(|found| found.id == job.id && found.state != "running")
            {
                assert_eq!(page.scan.unwrap().state, "completed");
                return page
                    .files
                    .into_iter()
                    .find(|file| file.path.ends_with(".flac"))
                    .unwrap();
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap()
}

fn album() -> Value {
    json!({"id":GROUP,"title":"Fixture Album 夜曲","first-release-date":"2026-01-01","primary-type":"Album","artist-credit":[{"name":"Fixture Album Artist","artist":{"id":ARTIST,"name":"Fixture Album Artist"}}]})
}

fn release(repeated: bool, incomplete: bool) -> Value {
    json!({"id":RELEASE,"title":"Fixture Album 夜曲","status":"Official","release-group":{"id":GROUP},"media":[{"position":2,"format":"CD","track-count":if incomplete {4} else {3},"tracks":[
        {"id":OTHER,"position":1,"number":"1","title":"Alternate silence","length":1500,"recording":{"id":if repeated {RECORDING} else {OTHER}},"artist-credit":[{"name":"Fixture Artist","artist":{"id":ARTIST,"name":"Fixture Artist"}}]},
        {"id":LONG,"position":2,"number":"2","title":"Long recording","length":180000,"recording":{"id":LONG}},
        {"id":TRACK,"position":3,"number":"3","title":"Silence 夜曲","length":1500,"recording":{"id":RECORDING},"artist-credit":[{"name":"Fixture Artist","joinphrase":" feat. ","artist":{"id":ARTIST,"name":"Fixture Artist"}},{"name":"合作艺人","artist":{"id":OTHER,"name":"合作艺人"}}]}
    ]}]})
}

async fn mount_catalog(server: &MockServer, repeated: bool, incomplete: bool) {
    let mut group = album();
    group["releases"] = json!([{"id":RELEASE,"title":"Fixture Album 夜曲","status":"Official"}]);
    for (route, body) in [
        (format!("/ws/2/release-group/{GROUP}"), group),
        (
            format!("/ws/2/release/{RELEASE}"),
            release(repeated, incomplete),
        ),
    ] {
        Mock::given(method("GET"))
            .and(path(route))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .mount(server)
            .await;
    }
}

fn diagnostic(
    review: &MusicRecognitionReview,
    field: MusicRecognitionField,
) -> &MusicRecognitionDiagnostic {
    review
        .diagnostics
        .iter()
        .find(|item| item.field == field)
        .unwrap()
}

#[tokio::test]
async fn exact_tag_proposal_preserves_identities_and_confirms_durably_without_source_writes() {
    let h = Harness::new(None).await;
    mount_catalog(&h.server, false, false).await;
    let source = fs::read(&h.source).unwrap();
    let found = h
        .engine
        .music_recognition_candidates(&h.file.id, None, 1)
        .await
        .unwrap();
    assert_eq!(found.proposals.len(), 1);
    assert!(!found.truncated);
    assert_eq!(found.proposals[0].track.id, TRACK);
    assert_eq!(
        found.proposals[0].track.recording_id.as_deref(),
        Some(RECORDING)
    );
    assert_eq!(
        found.proposals[0].source,
        MusicRecognitionSource::TagIdentity
    );
    let review: MusicRecognitionReview = serde_json::from_value(
        h.engine
            .execute(CommandRequest::PreviewMusicRecognition {
                file_id: h.file.id.clone(),
                album_id: GROUP.into(),
                release_id: RELEASE.into(),
                track_id: TRACK.into(),
            })
            .await
            .unwrap(),
    )
    .unwrap();
    assert!(review.can_confirm);
    assert!(!review.requires_correction);
    assert_eq!(
        diagnostic(&review, MusicRecognitionField::Artist).status,
        MusicRecognitionStatus::Match
    );
    assert_eq!(
        review.candidate.track.artist_names.as_ref().unwrap(),
        &["Fixture Artist", "合作艺人"]
    );
    assert_eq!(
        h.engine
            .confirm_music_recognition(&review.id, false, false)
            .await
            .unwrap_err()
            .code,
        "music_recognition_confirmation"
    );
    let binding = h
        .engine
        .confirm_music_recognition(&review.id, true, false)
        .await
        .unwrap();
    let replay = h
        .engine
        .confirm_music_recognition(&review.id, true, false)
        .await
        .unwrap();
    assert_eq!(binding.id, replay.id);
    assert_eq!(binding.revision, replay.revision);
    assert_eq!(
        h.engine
            .db
            .list::<Value>("music_binding_history")
            .unwrap()
            .len(),
        1
    );
    assert!(h.engine.db.list::<Value>("library").unwrap().is_empty());
    let reopened = Engine::with_vault(&h.engine.root, Arc::new(NoVault)).unwrap();
    let state = reopened.music_recognition(&h.file.id).await.unwrap();
    assert!(!state.binding_stale);
    assert_eq!(state.binding.unwrap().candidate.track.id, TRACK);
    assert_eq!(fs::read(&h.source).unwrap(), source);
    assert_eq!(fs::read_dir(h.source.parent().unwrap()).unwrap().count(), 1);
    assert!(h
        .server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .all(|request| !request.headers.contains_key("authorization")
            && !request.headers.contains_key("cookie")));
}

#[tokio::test]
async fn corrections_are_explicit_revision_checked_and_removable_without_changing_observed_tags() {
    let h = Harness::new(None).await;
    mount_catalog(&h.server, false, false).await;
    let initial = h.preview(TRACK).await;
    let first = h
        .engine
        .confirm_music_recognition(&initial.id, true, false)
        .await
        .unwrap();
    let correct = h.preview(OTHER).await;
    let stale = h.preview(OTHER).await;
    assert!(correct.can_confirm && correct.requires_correction);
    assert_eq!(
        diagnostic(&correct, MusicRecognitionField::ReleaseTrackId).status,
        MusicRecognitionStatus::Conflict
    );
    assert_eq!(
        h.engine
            .confirm_music_recognition(&correct.id, true, false)
            .await
            .unwrap_err()
            .code,
        "music_recognition_confirmation"
    );
    let corrected = h
        .engine
        .confirm_music_recognition(&correct.id, true, true)
        .await
        .unwrap();
    assert!(corrected.correction);
    assert_eq!(
        corrected.previous_binding_id.as_deref(),
        Some(first.id.as_str())
    );
    assert_eq!(
        h.engine
            .confirm_music_recognition(&stale.id, true, true)
            .await
            .unwrap_err()
            .code,
        "music_recognition_changed"
    );
    assert_eq!(
        h.state().await.file.evidence.identity.release_track_ids,
        [TRACK]
    );
    assert!(h
        .engine
        .delete_music_recognition(&h.file.id, &first.revision, true)
        .is_err());
    assert!(h
        .engine
        .delete_music_recognition(&h.file.id, &corrected.revision, false)
        .is_err());
    h.engine
        .delete_music_recognition(&h.file.id, &corrected.revision, true)
        .unwrap();
    let removed = h.state().await;
    assert!(removed.binding.is_none());
    assert_ne!(removed.revision, "unbound");
    assert_eq!(
        h.engine
            .db
            .list::<Value>("music_binding_history")
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        h.engine
            .db
            .list::<Value>("music_binding_removals")
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn untagged_files_can_search_editable_album_artist_queries_and_select_exact_tracks() {
    let h = Harness::new(Some(&[])).await;
    mount_catalog(&h.server, false, false).await;
    for (route, body) in [
        ("artist", json!({"artists":[],"count":0,"offset":0})),
        (
            "release-group",
            json!({"release-groups":[album()],"count":1,"offset":0}),
        ),
    ] {
        Mock::given(path(format!("/ws/2/{route}")))
            .and(query_param("query", "Fixture Album 夜曲 artist"))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .expect(1)
            .mount(&h.server)
            .await;
    }
    assert!(h
        .engine
        .music_recognition_candidates(&h.file.id, None, 1)
        .await
        .unwrap()
        .proposals
        .is_empty());
    let found = h
        .engine
        .music_recognition_candidates(&h.file.id, Some(" Fixture Album 夜曲 artist "), 1)
        .await
        .unwrap();
    assert_eq!(found.albums[0].id, GROUP);
    assert!(found.proposals.is_empty());
    let review = h.preview(TRACK).await;
    assert_eq!(review.candidate.source, MusicRecognitionSource::Manual);
    assert!(!review.requires_correction);
    let chosen = h
        .engine
        .confirm_music_recognition(&review.id, true, false)
        .await
        .unwrap();
    assert_eq!(chosen.candidate.release.id, RELEASE);
    assert_eq!(chosen.candidate.track.id, TRACK);
}

#[tokio::test]
async fn duration_conflicts_and_cue_image_audio_block_even_explicit_corrections() {
    let h = Harness::new(None).await;
    mount_catalog(&h.server, false, false).await;
    let long = h.preview(LONG).await;
    assert!(!long.can_confirm);
    assert_eq!(
        diagnostic(&long, MusicRecognitionField::Duration).status,
        MusicRecognitionStatus::Conflict
    );
    assert_eq!(
        h.engine
            .confirm_music_recognition(&long.id, true, true)
            .await
            .unwrap_err()
            .code,
        "music_recognition_blocked"
    );
    let cue = h.source.with_extension("cue");
    fs::write(cue, "FILE \"Lossless 24bit 192kHz claims.flac\" WAVE\n TRACK 01 AUDIO\n INDEX 01 00:00:00\n TRACK 02 AUDIO\n INDEX 01 00:00:10\n").unwrap();
    scan(&h.engine, h.source.parent().unwrap()).await;
    let image = h.preview(TRACK).await;
    assert!(!image.can_confirm);
    assert_eq!(
        diagnostic(&image, MusicRecognitionField::Stream).status,
        MusicRecognitionStatus::Conflict
    );
}

#[tokio::test]
async fn image_cue_tracks_store_independent_revision_checked_bindings() {
    let h = Harness::new(None).await;
    mount_catalog(&h.server, false, false).await;
    fs::write(
        h.source.with_extension("cue"),
        "PERFORMER \"Fixture Artist\"\nTITLE \"Fixture Album 夜曲\"\nFILE \"Lossless 24bit 192kHz claims.flac\" WAVE\n TRACK 01 AUDIO\n  TITLE \"Silence 夜曲\"\n  PERFORMER \"Fixture Artist\"\n  INDEX 01 00:00:00\n TRACK 02 AUDIO\n  TITLE \"Alternate silence\"\n  INDEX 01 00:01:30\n",
    )
    .unwrap();
    scan(&h.engine, h.source.parent().unwrap()).await;
    let review = h
        .engine
        .preview_music_cue_recognition(&h.file.id, 1, GROUP, RELEASE, TRACK)
        .await
        .unwrap();
    assert_eq!(review.cue_track_number, Some(1));
    let binding = h
        .engine
        .confirm_music_cue_track_recognition(&review.id, true, true)
        .await
        .unwrap();
    assert_eq!(binding.cue_track_number, 1);
    let state = h.state().await;
    assert!(state.binding.is_none());
    assert_eq!(state.cue_bindings.unwrap().len(), 1);
    h.engine
        .delete_music_cue_track_recognition(&h.file.id, 1, &binding.revision, true)
        .unwrap();
    assert!(h.state().await.cue_bindings.unwrap().is_empty());
}

#[tokio::test]
async fn partial_editions_allow_explicit_listed_tracks_without_automatic_proposals_or_coverage() {
    let h = Harness::new(None).await;
    mount_catalog(&h.server, false, true).await;
    let found = h
        .engine
        .music_recognition_candidates(&h.file.id, None, 1)
        .await
        .unwrap();
    assert!(found.proposals.is_empty());
    assert!(!found.editions[0].tracks_complete);
    let review = h.preview(TRACK).await;
    assert!(review.can_confirm);
    assert_eq!(
        diagnostic(&review, MusicRecognitionField::Tracklist).status,
        MusicRecognitionStatus::Conflict
    );
    h.engine
        .confirm_music_recognition(&review.id, true, false)
        .await
        .unwrap();
    assert!(h.engine.db.list::<Value>("library").unwrap().is_empty());
}

#[tokio::test]
async fn recording_only_repeated_positions_remain_ambiguous_until_exact_manual_selection() {
    let tag = format!("MUSICBRAINZ_TRACKID={RECORDING}");
    let h = Harness::new(Some(&[&tag])).await;
    mount_catalog(&h.server, true, false).await;
    Mock::given(path(format!("/ws/2/recording/{RECORDING}")))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(
                json!({"id":RECORDING,"releases":[{"id":RELEASE}],"release-count":1}),
            ),
        )
        .mount(&h.server)
        .await;
    let found = h
        .engine
        .music_recognition_candidates(&h.file.id, None, 1)
        .await
        .unwrap();
    assert!(found.proposals.is_empty());
    assert_eq!(
        found.editions[0]
            .tracks
            .iter()
            .filter(|track| track.recording_id.as_deref() == Some(RECORDING))
            .count(),
        2
    );
    let review = h.preview(OTHER).await;
    assert_eq!(review.candidate.source, MusicRecognitionSource::Manual);
    assert!(review.can_confirm);
    assert_eq!(review.candidate.track.id, OTHER);
}

#[tokio::test]
async fn release_track_only_lookup_verifies_native_track_membership_before_proposing() {
    let tag = format!("MUSICBRAINZ_RELEASETRACKID={TRACK}");
    let h = Harness::new(Some(&[&tag])).await;
    mount_catalog(&h.server, false, false).await;
    Mock::given(path("/ws/2/recording")).and(query_param("query", format!("tid:{TRACK}"))).respond_with(ResponseTemplate::new(200).set_body_json(json!({"recordings":[{"id":RECORDING,"releases":[{"id":RELEASE}],"release-count":20}],"count":1,"offset":0}))).mount(&h.server).await;
    let found = h
        .engine
        .music_recognition_candidates(&h.file.id, None, 1)
        .await
        .unwrap();
    assert_eq!(found.proposals.len(), 1);
    assert_eq!(found.proposals[0].track.id, TRACK);
    assert!(
        found.truncated,
        "embedded editions do not exhaust the declared catalog"
    );
    assert_eq!(
        found.proposals[0].track.recording_id.as_deref(),
        Some(RECORDING)
    );
}

#[tokio::test]
async fn recent_negative_lookup_skips_repeated_remote_search() {
    let tag = format!("MUSICBRAINZ_RELEASETRACKID={TRACK}");
    let h = Harness::new(Some(&[
        "TITLE=Negative fixture",
        "ARTIST=Negative artist",
        &tag,
    ]))
    .await;
    Mock::given(method("GET"))
        .and(path("/ws/2/recording"))
        .and(query_param("query", format!("tid:{TRACK}")))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"recordings":[],"count":0,"offset":0})),
        )
        .expect(1)
        .mount(&h.server)
        .await;

    let beyond_first_page = h
        .engine
        .music_recognition_candidates(&h.file.id, None, 2)
        .await
        .unwrap();
    assert!(beyond_first_page.proposals.is_empty());
    for _ in 0..2 {
        let found = h
            .engine
            .music_recognition_candidates(&h.file.id, None, 1)
            .await
            .unwrap();
        assert!(found.proposals.is_empty());
    }
    h.server.verify().await;
}

#[tokio::test]
async fn source_endpoint_and_parser_changes_keep_prior_binding_visible_but_stale() {
    let h = Harness::new(None).await;
    mount_catalog(&h.server, false, false).await;
    let accepted = h.preview(TRACK).await;
    let binding = h
        .engine
        .confirm_music_recognition(&accepted.id, true, false)
        .await
        .unwrap();
    let pending = h.preview(OTHER).await;
    let mut settings = h.engine.settings().unwrap();
    let original_endpoint = settings.musicbrainz_url.clone();
    settings.musicbrainz_url = format!("{}/other", h.server.uri());
    h.engine.save_settings(settings).unwrap();
    assert!(h.state().await.binding_stale);
    assert_eq!(
        h.engine
            .confirm_music_recognition(&pending.id, true, true)
            .await
            .unwrap_err()
            .code,
        "music_recognition_changed"
    );
    let mut settings = h.engine.settings().unwrap();
    settings.musicbrainz_url = original_endpoint;
    h.engine.save_settings(settings).unwrap();
    let mut old = h.file.clone();
    old.evidence.parser_version = "older parser".into();
    h.engine
        .db
        .put("music_library_files", &old.id, &old)
        .unwrap();
    assert!(h.state().await.binding_stale);
    assert!(h
        .engine
        .preview_music_recognition(&old.id, GROUP, RELEASE, TRACK)
        .await
        .is_err());
    h.engine
        .db
        .put("music_library_files", &h.file.id, &h.file)
        .unwrap();
    fs::write(&h.source, b"changed source").unwrap();
    assert!(h.state().await.binding_stale);
    assert_eq!(h.state().await.binding.unwrap().id, binding.id);
    assert!(h
        .engine
        .preview_music_recognition(&h.file.id, GROUP, RELEASE, TRACK)
        .await
        .is_err());
    assert!(h
        .engine
        .confirm_music_recognition(&accepted.id, true, false)
        .await
        .is_err());
}

#[tokio::test]
async fn review_expiry_discard_foreign_ids_and_atomic_database_failure_never_publish_binding() {
    let h = Harness::new(None).await;
    mount_catalog(&h.server, false, false).await;
    let review = h.preview(TRACK).await;
    h.engine
        .db
        .inject_failure(Some(moviepilot_core::db::WriteFailure {
            reject_put: Some(("music_binding_history".into(), None)),
            ..Default::default()
        }));
    assert_eq!(
        h.engine
            .confirm_music_recognition(&review.id, true, false)
            .await
            .unwrap_err()
            .code,
        "database"
    );
    assert!(h.state().await.binding.is_none());
    assert_eq!(h.state().await.revision, "unbound");
    h.engine.db.inject_failure(None);
    let mut saved: Value = h
        .engine
        .db
        .get("music_recognition_reviews", &review.id)
        .unwrap()
        .unwrap();
    saved["review"]["expires_at"] = json!("2000-01-01T00:00:00Z");
    h.engine
        .db
        .put("music_recognition_reviews", &review.id, &saved)
        .unwrap();
    assert_eq!(
        h.engine
            .confirm_music_recognition(&review.id, true, false)
            .await
            .unwrap_err()
            .code,
        "music_recognition_review"
    );
    h.engine.discard_music_recognition(&review.id).unwrap();
    assert!(h
        .engine
        .db
        .get::<Value>("music_recognition_reviews", &review.id)
        .unwrap()
        .is_none());
    assert_eq!(
        h.engine
            .confirm_music_recognition(OTHER, true, false)
            .await
            .unwrap_err()
            .code,
        "music_recognition_review"
    );
    assert!(h.state().await.binding.is_none());
}

#[tokio::test]
async fn an_inflight_unbound_preview_is_invalidated_by_binding_then_removal() {
    let h = Harness::new(None).await;
    mount_catalog(&h.server, false, false).await;
    let ready = h.preview(TRACK).await;
    let before = h.server.received_requests().await.unwrap().len();
    let engine = h.engine.clone();
    let file_id = h.file.id.clone();
    let pending = tokio::spawn(async move {
        engine
            .preview_music_recognition(&file_id, GROUP, RELEASE, OTHER)
            .await
    });
    tokio::time::timeout(Duration::from_secs(30), async {
        while h.server.received_requests().await.unwrap().len() == before {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let binding = h
        .engine
        .confirm_music_recognition(&ready.id, true, false)
        .await
        .unwrap();
    h.engine
        .delete_music_recognition(&h.file.id, &binding.revision, true)
        .unwrap();
    assert_eq!(
        pending.await.unwrap().unwrap_err().code,
        "music_recognition_changed"
    );
    assert!(h.state().await.binding.is_none());
}

#[tokio::test]
async fn explicit_version_and_live_title_evidence_require_recorded_correction() {
    for comments in [
        vec!["TITLE=Silence 夜曲", "VERSION=Live"],
        vec!["TITLE=Silence 夜曲 (Live)"],
    ] {
        let h = Harness::new(Some(&comments)).await;
        mount_catalog(&h.server, false, false).await;
        let review = h.preview(TRACK).await;
        assert!(review.can_confirm);
        assert!(review.requires_correction);
        assert_eq!(
            diagnostic(&review, MusicRecognitionField::Version).status,
            MusicRecognitionStatus::Conflict
        );
        assert_eq!(
            h.engine
                .confirm_music_recognition(&review.id, true, false)
                .await
                .unwrap_err()
                .code,
            "music_recognition_confirmation"
        );
        let binding = h
            .engine
            .confirm_music_recognition(&review.id, true, true)
            .await
            .unwrap();
        assert!(binding.correction);
        assert_eq!(binding.candidate.track.id, TRACK);
    }
}

#[tokio::test]
async fn cue_evidence_changes_invalidate_bindings_while_unchanged_rescans_and_replay_remain_valid()
{
    let h = Harness::new(None).await;
    mount_catalog(&h.server, false, false).await;
    let review = h.preview(TRACK).await;
    let accepted = h
        .engine
        .confirm_music_recognition(&review.id, true, false)
        .await
        .unwrap();
    let scanned = scan(&h.engine, h.source.parent().unwrap()).await;
    assert_eq!(scanned.signature, h.file.signature);
    assert_ne!(scanned.checked_at, h.file.checked_at);
    assert!(!h.state().await.binding_stale);
    assert_eq!(
        h.engine
            .confirm_music_recognition(&review.id, true, false)
            .await
            .unwrap()
            .revision,
        accepted.revision
    );

    let saved: Value = h
        .engine
        .db
        .get("music_file_bindings", &h.file.id)
        .unwrap()
        .unwrap();
    let mut legacy = saved.clone();
    legacy
        .as_object_mut()
        .unwrap()
        .remove("evidence_fingerprint");
    h.engine
        .db
        .put("music_file_bindings", &h.file.id, &legacy)
        .unwrap();
    assert!(
        h.state().await.binding_stale,
        "legacy bindings without an evidence snapshot must be reviewed"
    );
    assert!(h
        .engine
        .confirm_music_recognition(&review.id, true, false)
        .await
        .is_err());
    h.engine
        .db
        .put("music_file_bindings", &h.file.id, &saved)
        .unwrap();
    assert!(!h.state().await.binding_stale);

    fs::write(h.source.with_extension("cue"), "FILE \"Lossless 24bit 192kHz claims.flac\" WAVE\n TRACK 01 AUDIO\n INDEX 01 00:00:00\n TRACK 02 AUDIO\n INDEX 01 00:00:10\n").unwrap();
    let changed = scan(&h.engine, h.source.parent().unwrap()).await;
    assert_eq!(
        changed.signature, h.file.signature,
        "audio bytes and source identity were unchanged"
    );
    assert!(changed
        .evidence
        .warnings
        .iter()
        .any(|warning| warning.code
            == moviepilot_core::music::audio::AudioWarningCode::CueLogicalTracks));
    let stale = h.state().await;
    assert!(stale.binding_stale);
    assert_eq!(
        stale.binding.unwrap().id,
        accepted.id,
        "retain the user's prior correction for review"
    );
    assert_eq!(
        h.engine
            .confirm_music_recognition(&review.id, true, false)
            .await
            .unwrap_err()
            .code,
        "music_recognition_changed"
    );
}

#[tokio::test]
async fn keyword_recognition_keeps_a_later_catalog_source_when_musicbrainz_fails() {
    let h = Harness::new(Some(&[])).await;
    for route in ["artist", "release-group"] {
        Mock::given(method("GET"))
            .and(path(format!("/ws/2/{route}")))
            .and(query_param("query", "Coldplay"))
            .respond_with(ResponseTemplate::new(503))
            .expect(1..=3)
            .mount(&h.server)
            .await;
    }
    Mock::given(method("GET"))
        .and(path("/search/subjects"))
        .and(query_param("type", "music"))
        .and(query_param("q", "Coldplay"))
        .and(query_param("start", "0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "subjects": [{"id": "1401853", "type": "music", "title": "Parachutes", "card_subtitle": "Coldplay"}]
        })))
        .expect(1)
        .mount(&h.server)
        .await;
    let mut settings = h.engine.settings().unwrap();
    settings.douban_url = h.server.uri();
    settings.music_catalog_sources = vec![
        MusicCatalogSource::MusicBrainz,
        MusicCatalogSource::DoubanMusic,
    ];
    h.engine.save_settings(settings).unwrap();

    let found = h
        .engine
        .music_recognition_candidates(&h.file.id, Some("Coldplay"), 1)
        .await
        .unwrap();
    assert_eq!(found.albums.len(), 1);
    assert_eq!(found.albums[0].id, "1401853");
    assert_eq!(
        found.albums[0].source,
        Some(MusicCatalogSource::DoubanMusic)
    );
    assert!(found.artists.is_empty());
}
