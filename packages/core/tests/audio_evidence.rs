use moviepilot_core::{
    models::LibraryAvailability,
    music::{audio::*, library::MusicLibraryPage},
    vault::Vault,
    Engine, Result,
};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{atomic::AtomicBool, Arc},
    time::Duration,
};
use tempfile::tempdir;

const RECORDING: &str = "11111111-1111-4111-8111-111111111111";
const RELEASE: &str = "22222222-2222-4222-8222-222222222222";
const GROUP: &str = "33333333-3333-4333-8333-333333333333";
const RELEASE_TRACK: &str = "44444444-4444-4444-8444-444444444444";

struct NoVault;
impl Vault for NoVault {
    fn get(&self, _: &str) -> Result<String> {
        panic!("local audio evidence must not access credentials")
    }
    fn set(&self, _: &str, _: &str) -> Result<()> {
        panic!("local audio evidence must not write credentials")
    }
}

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/audio")
        .join(name)
}

fn copy_fixture(root: &Path, fixture_name: &str, name: &str) -> PathBuf {
    let path = root.join(name);
    fs::copy(fixture(fixture_name), &path).unwrap();
    path
}

fn read(path: &Path) -> AudioEvidence {
    probe(path, &AtomicBool::new(false)).unwrap()
}

fn values(evidence: &AudioEvidence, key: AudioTagKey) -> Vec<&str> {
    evidence
        .tags
        .iter()
        .filter(|tag| tag.key == key)
        .flat_map(|tag| tag.values.iter().map(String::as_str))
        .collect()
}

fn flac_with_comments(path: &Path, comments: &[&str]) {
    let file = fs::read(fixture("flac-16-44100.flac")).unwrap();
    let mut offset = 4;
    loop {
        let length = usize::from_be_bytes({
            let mut bytes = [0; size_of::<usize>()];
            bytes[size_of::<usize>() - 3..].copy_from_slice(&file[offset + 1..offset + 4]);
            bytes
        });
        let end = offset + 4 + length;
        if file[offset] & 0x7f == 4 {
            let original = &file[offset + 4..end];
            let vendor_len = u32::from_le_bytes(original[..4].try_into().unwrap()) as usize;
            let count_offset = 4 + vendor_len;
            let count =
                u32::from_le_bytes(original[count_offset..count_offset + 4].try_into().unwrap());
            let mut payload = original[..count_offset].to_vec();
            payload.extend_from_slice(&(count + comments.len() as u32).to_le_bytes());
            payload.extend_from_slice(&original[count_offset + 4..]);
            for comment in comments {
                payload.extend_from_slice(&(comment.len() as u32).to_le_bytes());
                payload.extend_from_slice(comment.as_bytes());
            }
            let mut result = file[..offset + 1].to_vec();
            result.extend_from_slice(&(payload.len() as u32).to_be_bytes()[1..]);
            result.extend_from_slice(&payload);
            result.extend_from_slice(&file[end..]);
            fs::write(path, result).unwrap();
            return;
        }
        assert_eq!(file[offset] & 0x80, 0, "fixture has no Vorbis comments");
        offset = end;
    }
}

#[test]
fn conflicting_ids_positions_and_invalid_ids_remain_visible_without_arbitrary_selection() {
    let root = tempdir().unwrap();
    let path = root.path().join("conflicts.flac");
    flac_with_comments(
        &path,
        &[
            "MUSICBRAINZ_TRACKID=not-a-uuid",
            "MUSICBRAINZ_RELEASETRACKID=55555555-5555-4555-8555-555555555555",
            "TRACKNUMBER=4/8",
        ],
    );
    let evidence = read(&path);
    assert_eq!(evidence.status, AudioReadStatus::Partial);
    assert_eq!(evidence.identity.recording_ids, [RECORDING]);
    assert_eq!(
        evidence.identity.release_track_ids,
        [RELEASE_TRACK, "55555555-5555-4555-8555-555555555555"]
    );
    assert!(values(&evidence, AudioTagKey::RecordingId).contains(&"not-a-uuid"));
    assert_eq!(evidence.track.numbers, [3, 4]);
    assert_eq!(evidence.track.totals, [7, 8]);
    assert!(evidence
        .warnings
        .iter()
        .any(|warning| warning.code == AudioWarningCode::InvalidId));
    assert!(evidence
        .warnings
        .iter()
        .any(|warning| warning.code == AudioWarningCode::ConflictingTags));
    assert_eq!(
        evidence.properties.as_ref().unwrap().codec,
        AudioCodec::Flac
    );
}

#[test]
fn oversized_tag_values_are_explicitly_partial_and_bounded() {
    let root = tempdir().unwrap();
    let path = root.path().join("large-tag.flac");
    let comment = format!("TITLE={}", "x".repeat(32_768));
    flac_with_comments(&path, &[&comment]);
    let evidence = read(&path);
    assert_eq!(evidence.status, AudioReadStatus::Partial);
    assert!(evidence
        .warnings
        .iter()
        .any(|warning| warning.code == AudioWarningCode::TagLimit));
    assert!(evidence
        .tags
        .iter()
        .flat_map(|tag| &tag.values)
        .all(|value| value.len() <= 2048));
}

#[test]
fn native_tags_preserve_unicode_contributors_positions_and_distinct_musicbrainz_ids() {
    let root = tempdir().unwrap();
    let path = copy_fixture(root.path(), "flac-16-44100.flac", "unrelated-filename.flac");
    let before = fs::read(&path).unwrap();
    let modified_before = fs::metadata(&path).unwrap().modified().unwrap();
    let evidence = read(&path);
    assert_eq!(evidence.status, AudioReadStatus::Read);
    assert!(!evidence.parser_version.is_empty());
    assert_eq!(values(&evidence, AudioTagKey::Title), ["Silence 夜曲"]);
    assert_eq!(
        values(&evidence, AudioTagKey::Album),
        ["Fixture Album 夜曲"]
    );
    assert_eq!(
        values(&evidence, AudioTagKey::Artists),
        ["Fixture Artist", "合作艺人"]
    );
    assert_eq!(
        values(&evidence, AudioTagKey::Composers),
        ["Fixture Composer"]
    );
    assert_eq!(
        values(&evidence, AudioTagKey::AlbumArtists),
        ["Fixture Album Artist"]
    );
    assert_eq!(values(&evidence, AudioTagKey::TrackNumber), ["3/7"]);
    assert_eq!(values(&evidence, AudioTagKey::DiscNumber), ["2/3"]);
    assert_eq!(evidence.track.numbers, [3]);
    assert_eq!(evidence.track.totals, [7]);
    assert_eq!(evidence.disc.numbers, [2]);
    assert_eq!(evidence.disc.totals, [3]);
    assert_eq!(values(&evidence, AudioTagKey::Date), ["2026"]);
    assert_eq!(values(&evidence, AudioTagKey::Isrc), ["USAAA2600001"]);
    assert_eq!(evidence.identity.recording_ids, [RECORDING]);
    assert_eq!(evidence.identity.release_ids, [RELEASE]);
    assert_eq!(evidence.identity.release_group_ids, [GROUP]);
    assert_eq!(evidence.identity.release_track_ids, [RELEASE_TRACK]);
    assert!(evidence
        .tags
        .iter()
        .all(|tag| tag.source == AudioEvidenceSource::Tag));
    assert_eq!(evidence.filename.source, AudioEvidenceSource::Filename);
    assert_eq!(evidence.filename.name, "unrelated-filename.flac");
    assert_eq!(
        fs::read(&path).unwrap(),
        before,
        "probing must never rewrite tags"
    );
    assert_eq!(
        fs::metadata(&path).unwrap().modified().unwrap(),
        modified_before
    );
    assert_eq!(
        fs::read_dir(root.path()).unwrap().count(),
        1,
        "no sidecars or caches in source directory"
    );
}

#[test]
fn real_streams_distinguish_quality_codec_and_bitrate_units() {
    for (name, container, codec, rate, depth, lossless, quality) in [
        (
            "flac-16-44100.flac",
            AudioContainer::Flac,
            AudioCodec::Flac,
            44100,
            Some(16),
            true,
            AudioQuality::Lossless,
        ),
        (
            "flac-24-96000.flac",
            AudioContainer::Flac,
            AudioCodec::Flac,
            96000,
            Some(24),
            true,
            AudioQuality::Hires,
        ),
        (
            "mp3-cbr.mp3",
            AudioContainer::Mpeg,
            AudioCodec::Mp3,
            44100,
            None,
            false,
            AudioQuality::Lossy,
        ),
        (
            "mp3-vbr.mp3",
            AudioContainer::Mpeg,
            AudioCodec::Mp3,
            44100,
            None,
            false,
            AudioQuality::Lossy,
        ),
        (
            "aac.m4a",
            AudioContainer::Mp4,
            AudioCodec::Aac,
            44100,
            None,
            false,
            AudioQuality::Lossy,
        ),
        (
            "alac.m4a",
            AudioContainer::Mp4,
            AudioCodec::Alac,
            44100,
            Some(16),
            true,
            AudioQuality::Lossless,
        ),
        (
            "pcm-16-44100.wav",
            AudioContainer::Wav,
            AudioCodec::Pcm,
            44100,
            Some(16),
            true,
            AudioQuality::Lossless,
        ),
        (
            "pcm-16-44100.aiff",
            AudioContainer::Aiff,
            AudioCodec::Pcm,
            44100,
            Some(16),
            true,
            AudioQuality::Lossless,
        ),
        (
            "vorbis.ogg",
            AudioContainer::Vorbis,
            AudioCodec::Vorbis,
            44100,
            None,
            false,
            AudioQuality::Lossy,
        ),
        (
            "opus.opus",
            AudioContainer::Opus,
            AudioCodec::Opus,
            48000,
            None,
            false,
            AudioQuality::Lossy,
        ),
        (
            "ape-16-44100.ape",
            AudioContainer::Ape,
            AudioCodec::Ape,
            44100,
            Some(16),
            true,
            AudioQuality::Lossless,
        ),
    ] {
        let evidence = read(&fixture(name));
        assert!(
            matches!(
                evidence.status,
                AudioReadStatus::Read | AudioReadStatus::Partial
            ),
            "{name}: {:?}",
            evidence.status
        );
        let properties = evidence
            .properties
            .unwrap_or_else(|| panic!("{name}: missing stream evidence"));
        assert_eq!(properties.source, AudioEvidenceSource::Stream, "{name}");
        assert_eq!(properties.container, container, "{name}");
        assert_eq!(properties.codec, codec, "{name}");
        assert_eq!(properties.sample_rate, Some(rate), "{name}");
        if let Some(depth) = depth {
            assert_eq!(properties.bit_depth, Some(depth), "{name}");
        }
        assert_eq!(properties.channels, Some(2), "{name}");
        assert_eq!(properties.lossless, Some(lossless), "{name}");
        assert_eq!(properties.quality, Some(quality), "{name}");
        let duration = properties.duration_ms.unwrap();
        assert!(
            (1400.0..=1700.0).contains(&duration),
            "{name}: {duration} ms"
        );
    }
    let cbr = read(&fixture("mp3-cbr.mp3")).properties.unwrap();
    let cbr_bitrate = cbr.bitrate_bps.unwrap();
    // The MPEG frame declares 128 kbps, while the Info header's byte/frame
    // totals yield about 130 kbps for this short stream including headers.
    assert!(
        (120_000..=140_000).contains(&cbr_bitrate),
        "measured audio bitrate uses bits/second, not raw kbps: {cbr_bitrate}"
    );
    let vbr = read(&fixture("mp3-vbr.mp3")).properties.unwrap();
    let vbr_bitrate = vbr.bitrate_bps.unwrap();
    assert!(
        (8_000..128_000).contains(&vbr_bitrate),
        "unexpected VBR bitrate: {vbr_bitrate}"
    );
    assert!(vbr_bitrate < cbr_bitrate);
}

#[test]
fn content_detection_overrides_misleading_filename_quality_claims() {
    let root = tempdir().unwrap();
    let path = copy_fixture(
        root.path(),
        "mp3-cbr.mp3",
        "Artist.Lossless.24bit.192kHz.flac",
    );
    let evidence = read(&path);
    let properties = evidence.properties.unwrap();
    assert_eq!(properties.codec, AudioCodec::Mp3);
    assert_eq!(properties.lossless, Some(false));
    assert_eq!(properties.quality, Some(AudioQuality::Lossy));
    assert_eq!(properties.sample_rate, Some(44100));
    assert!(evidence
        .warnings
        .iter()
        .any(|warning| warning.code == AudioWarningCode::ExtensionMismatch));
}

#[test]
fn malformed_truncated_unsupported_and_cue_inputs_never_invent_stream_facts() {
    let root = tempdir().unwrap();
    let garbage = root.path().join("claim.FLAC.24bit.192kHz.flac");
    fs::write(&garbage, b"this is not an audio stream").unwrap();
    let truncated = root.path().join("truncated.flac");
    fs::write(
        &truncated,
        &fs::read(fixture("flac-16-44100.flac")).unwrap()[..12],
    )
    .unwrap();
    let unsupported = root.path().join("unsupported.mid");
    fs::write(
        &unsupported,
        b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk\0\0\0\x04\0\xff\x2f\0",
    )
    .unwrap();
    let dsd = copy_fixture(root.path(), "dsd-unsupported.dsf", "hires.dsf");
    let cue = root.path().join("album.cue");
    fs::write(
        &cue,
        "FILE \"album.flac\" WAVE\n TRACK 01 AUDIO\n INDEX 01 00:00:00\n",
    )
    .unwrap();
    for path in [&garbage, &truncated, &unsupported, &dsd, &cue] {
        let original = fs::read(path).unwrap();
        let evidence = read(path);
        assert!(
            matches!(
                evidence.status,
                AudioReadStatus::Failed | AudioReadStatus::Unsupported
            ),
            "{}: {:?}",
            path.display(),
            evidence.status
        );
        assert!(evidence.properties.is_none(), "{}", path.display());
        assert!(evidence.identity.recording_ids.is_empty());
        assert!(evidence.identity.release_track_ids.is_empty());
        assert_eq!(fs::read(path).unwrap(), original);
    }
    let dsd_evidence = read(&dsd);
    assert_eq!(dsd_evidence.status, AudioReadStatus::Unsupported);
    assert!(dsd_evidence
        .warnings
        .iter()
        .any(|warning| warning.code == AudioWarningCode::UnrecognizedCodec));
    assert!(read(&cue)
        .warnings
        .iter()
        .any(|warning| warning.code == AudioWarningCode::CueNotSupported));
    assert_eq!(
        probe(&fixture("flac-16-44100.flac"), &AtomicBool::new(true))
            .unwrap_err()
            .code,
        "cancelled"
    );
    assert_eq!(
        probe(&root.path().join("missing.flac"), &AtomicBool::new(false))
            .unwrap_err()
            .code,
        "filesystem"
    );
}

fn engine(root: &Path) -> Arc<Engine> {
    Engine::with_vault(&root.join("data"), Arc::new(NoVault)).unwrap()
}

async fn wait_scan(engine: &Engine, id: &str) -> MusicLibraryPage {
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let page = engine.music_library(1).unwrap();
            if page.scan.as_ref().is_some_and(|job| {
                job.id == id && !matches!(job.state.as_str(), "running" | "queued")
            }) {
                return page;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("music scan did not finish")
}

async fn scan(engine: &Arc<Engine>, root: &Path) -> MusicLibraryPage {
    let job = engine
        .scan_music_library(root.to_str().unwrap())
        .await
        .unwrap();
    assert_eq!(job.kind, "music_scan");
    let page = wait_scan(engine, &job.id).await;
    assert_eq!(page.scan.as_ref().unwrap().state, "completed");
    page
}

#[tokio::test]
async fn inventory_persists_missing_files_and_reprobes_changed_content_without_video_coverage() {
    let root = tempdir().unwrap();
    let library = root.path().join("music");
    fs::create_dir(&library).unwrap();
    let engine = engine(root.path());
    let path = copy_fixture(&library, "flac-16-44100.flac", "track.flac");
    let first = scan(&engine, &library).await;
    assert_eq!(first.total, 1);
    assert_eq!(first.last_scan.as_ref().unwrap().present, 1);
    assert_eq!(first.files[0].availability, LibraryAvailability::Present);
    assert_eq!(
        first.files[0]
            .evidence
            .properties
            .as_ref()
            .unwrap()
            .bit_depth,
        Some(16)
    );
    let id = first.files[0].id.clone();
    let signature = first.files[0].signature.clone();
    fs::copy(fixture("flac-24-96000.flac"), &path).unwrap();
    let changed = scan(&engine, &library).await;
    assert_eq!(changed.files[0].id, id);
    assert_ne!(changed.files[0].signature, signature);
    assert_eq!(
        changed.files[0]
            .evidence
            .properties
            .as_ref()
            .unwrap()
            .bit_depth,
        Some(24)
    );
    fs::remove_file(&path).unwrap();
    let missing = scan(&engine, &library).await;
    assert_eq!(missing.total, 1);
    assert_eq!(missing.last_scan.as_ref().unwrap().missing, 1);
    assert_eq!(missing.files[0].availability, LibraryAvailability::Missing);
    let data = engine.root.clone();
    drop(engine);
    let restarted = Engine::with_vault(&data, Arc::new(NoVault)).unwrap();
    let restored = restarted.music_library(1).unwrap();
    assert_eq!(restored.files[0].id, id);
    assert_eq!(restored.files[0].availability, LibraryAvailability::Missing);
    assert_eq!(
        restored.last_scan.as_ref().unwrap().revision,
        missing.last_scan.as_ref().unwrap().revision
    );
    assert!(restarted.library_inventory().unwrap().files.is_empty());
    assert!(restarted
        .db
        .list::<moviepilot_core::models::LibraryItem>("library")
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn mixed_folder_album_evidence_groups_reviewable_files_without_claiming_coverage() {
    let root = tempdir().unwrap();
    let library = root.path().join("music");
    let disc_one = library.join("disc 1");
    let disc_two = library.join("disc 2");
    fs::create_dir_all(&disc_one).unwrap();
    fs::create_dir_all(&disc_two).unwrap();
    let engine = engine(root.path());
    for (directory, name) in [(&disc_one, "01.flac"), (&disc_two, "01.flac")] {
        let path = directory.join(name);
        fs::copy(fixture("flac-16-44100.flac"), &path).unwrap();
    }
    scan(&engine, &library).await;
    let groups = engine.music_library_groups(1).unwrap();
    assert_eq!(groups.total, 1);
    assert_eq!(groups.items.len(), 1);
    let group = &groups.items[0];
    assert_eq!(group.title.as_deref(), Some("Fixture Album 夜曲"));
    assert_eq!(group.artists, ["Fixture Album Artist"]);
    assert_eq!(group.directories, 2);
    assert_eq!(group.total, 2);
    assert_eq!(group.readable, 2);
    assert_eq!(group.blocked, 0);
    assert_eq!(group.file_ids.len(), 2);
    assert_eq!(
        group.basis,
        moviepilot_core::music::library::MusicLibraryGroupBasis::Tags
    );
    assert!(groups.revision.is_some());
    assert!(engine.music_library(1).unwrap().files.iter().all(|file| {
        file.evidence
            .tags
            .iter()
            .filter(|tag| tag.key == AudioTagKey::Album)
            .flat_map(|tag| tag.values.iter())
            .all(|value| value == "Fixture Album 夜曲")
    }));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn opted_in_music_watcher_reconciles_saved_audio_without_changing_sources() {
    let root = tempdir().unwrap();
    let library = root.path().join("music");
    fs::create_dir(&library).unwrap();
    let engine = engine(root.path());
    assert_eq!(
        engine.set_music_library_watching(true).unwrap_err().code,
        "configuration"
    );
    let initial = scan(&engine, &library).await;
    assert!(!initial.watching);

    let enabled = engine.set_music_library_watching(true).unwrap();
    assert!(enabled.watching);
    let watched = engine.clone();
    let worker = tokio::spawn(async move { watched.run_music_library_watcher().await });
    let path = copy_fixture(&library, "flac-16-44100.flac", "watched.flac");
    let path_key = fs::canonicalize(&path)
        .unwrap()
        .to_string_lossy()
        .into_owned();
    tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            if engine.music_library(1).unwrap().files.iter().any(|file| {
                file.path == path_key && file.availability == LibraryAvailability::Present
            }) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("watched music file was not published");
    assert_eq!(
        fs::read(&path).unwrap(),
        fs::read(fixture("flac-16-44100.flac")).unwrap()
    );

    fs::remove_file(&path).unwrap();
    tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            if engine.music_library(1).unwrap().files.iter().any(|file| {
                file.path == path_key && file.availability == LibraryAvailability::Missing
            }) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("watched music removal was not reconciled");

    assert!(!engine.set_music_library_watching(false).unwrap().watching);
    worker.abort();
    assert!(worker.await.unwrap_err().is_cancelled());
}

#[tokio::test]
async fn scan_failures_and_cancellation_preserve_last_published_inventory() {
    let root = tempdir().unwrap();
    let library = root.path().join("music");
    fs::create_dir(&library).unwrap();
    let engine = engine(root.path());
    copy_fixture(&library, "flac-16-44100.flac", "original.flac");
    let previous = scan(&engine, &library).await;
    let revision = previous.last_scan.as_ref().unwrap().revision.clone();
    assert!(engine.scan_music_library("relative/path").await.is_err());
    assert!(engine
        .scan_music_library(library.join("original.flac").to_str().unwrap())
        .await
        .is_err());
    let mut deep = library.clone();
    for _ in 0..33 {
        deep = deep.join("d");
        fs::create_dir(&deep).unwrap();
    }
    let job = engine
        .scan_music_library(library.to_str().unwrap())
        .await
        .unwrap();
    let failed = wait_scan(&engine, &job.id).await;
    assert_eq!(failed.scan.as_ref().unwrap().state, "failed");
    assert_eq!(failed.last_scan.as_ref().unwrap().revision, revision);
    assert_eq!(failed.files.len(), 1);
    // Use another root for cancellation; any partially visited files must not
    // replace the prior root or inventory.
    let next = root.path().join("next");
    fs::create_dir(&next).unwrap();
    for index in 0..1000 {
        copy_fixture(&next, "flac-16-44100.flac", &format!("{index}.flac"));
    }
    let job = engine
        .scan_music_library(next.to_str().unwrap())
        .await
        .unwrap();
    engine.cancel_job(&job.id).unwrap();
    let cancelled = wait_scan(&engine, &job.id).await;
    assert_eq!(cancelled.scan.as_ref().unwrap().state, "cancelled");
    assert_eq!(cancelled.last_scan.as_ref().unwrap().revision, revision);
    assert_eq!(cancelled.root, previous.root);
    assert_eq!(cancelled.files[0].id, previous.files[0].id);
}

#[test]
fn cue_parser_expands_image_tracks_and_rejects_unsafe_or_malformed_sheets() {
    let root = tempdir().unwrap();
    let cue = root.path().join("album.cue");
    fs::write(
        &cue,
        "PERFORMER \"Album Artist\"\nTITLE \"Album\"\nFILE \"album.flac\" WAVE\n  TRACK 01 AUDIO\n    TITLE \"One\"\n    INDEX 01 00:00:00\n  TRACK 02 AUDIO\n    TITLE \"Two\"\n    INDEX 01 03:12:30\n  TRACK 03 AUDIO\n    INDEX 01 07:00:00\n",
    )
    .unwrap();
    let flag = AtomicBool::new(false);
    let parsed = parse_cue_file(&cue, &flag).unwrap();
    assert_eq!(parsed.kind, AudioCueKind::Image);
    assert_eq!(parsed.title.as_deref(), Some("Album"));
    assert_eq!(parsed.performer.as_deref(), Some("Album Artist"));
    assert_eq!(parsed.files[0].name, "album.flac");
    assert_eq!(parsed.tracks.len(), 3);
    assert_eq!(
        parsed.tracks[0].duration_frames,
        Some(3 * 60 * 75 + 12 * 75 + 30)
    );
    assert_eq!(parsed.tracks[2].title, "Track 03");
    assert_eq!(parsed.tracks[2].duration_frames, None);

    fs::write(
        &cue,
        "FILE \"one.flac\" WAVE\n TRACK 01 AUDIO\n INDEX 01 00:00:00\nFILE \"two.flac\" WAVE\n TRACK 02 AUDIO\n INDEX 01 00:00:00\n",
    )
    .unwrap();
    assert_eq!(
        parse_cue_file(&cue, &flag).unwrap().kind,
        AudioCueKind::Tracks
    );
    for value in [
        "FILE \"../escape.flac\" WAVE\n TRACK 01 AUDIO\n INDEX 01 00:00:00\n",
        "FILE \"album.flac\" WAVE\n TRACK 01 AUDIO\n",
        "FILE \"album.flac\" WAVE\n TRACK 01 AUDIO\n INDEX 01 00:99:00\n",
        "FILE \"album.flac\" WAVE\n TRACK 01 AUDIO\n INDEX 01 00:00:00\n TRACK 01 AUDIO\n INDEX 01 00:01:00\n",
    ] {
        fs::write(&cue, value).unwrap();
        assert_eq!(parse_cue_file(&cue, &flag).unwrap_err().code, "cue_invalid");
    }
    let cancelled = AtomicBool::new(true);
    assert_eq!(
        parse_cue_file(&cue, &cancelled).unwrap_err().code,
        "cancelled"
    );
}

#[tokio::test]
async fn scan_keeps_corrupt_and_cue_evidence_visible_without_enabling_automation() {
    let root = tempdir().unwrap();
    let library = root.path().join("music");
    fs::create_dir(&library).unwrap();
    let engine = engine(root.path());
    let album = copy_fixture(&library, "flac-16-44100.flac", "album.flac");
    let before = fs::read(&album).unwrap();
    fs::write(library.join("truncated.flac"), &before[..12]).unwrap();
    fs::write(library.join("album.cue"), "FILE \"album.flac\" WAVE\n TRACK 01 AUDIO\n INDEX 01 00:00:00\n TRACK 02 AUDIO\n INDEX 01 00:00:30\n").unwrap();
    let page = scan(&engine, &library).await;
    let report = page.last_scan.as_ref().unwrap();
    assert_eq!(
        (
            page.total,
            report.present,
            report.failed,
            report.unsupported,
            report.partial
        ),
        (3, 3, 1, 0, 2)
    );
    let audio = page
        .files
        .iter()
        .find(|file| file.path.ends_with("album.flac"))
        .unwrap();
    assert_eq!(audio.evidence.status, AudioReadStatus::Partial);
    assert!(audio
        .evidence
        .warnings
        .iter()
        .any(|warning| warning.code == AudioWarningCode::CueLogicalTracks));
    let cue_context = audio.evidence.cue.as_ref().unwrap();
    assert_eq!(cue_context.kind, AudioCueKind::Image);
    assert_eq!(cue_context.files[0].name, "album.flac");
    assert_eq!(cue_context.tracks.len(), 2);
    assert_eq!(cue_context.tracks[0].title, "Track 01");
    let cue = page
        .files
        .iter()
        .find(|file| file.path.ends_with(".cue"))
        .unwrap();
    assert_eq!(cue.evidence.status, AudioReadStatus::Partial);
    assert!(cue.evidence.properties.is_none());
    assert!(cue.evidence.identity.recording_ids.is_empty());
    assert_eq!(cue.evidence.cue.as_ref().unwrap().tracks.len(), 2);
    let groups = engine.music_library_groups(1).unwrap();
    assert!(!groups.items.is_empty());
    assert!(groups.items.iter().all(|group| group.file_ids.is_empty()));
    assert!(groups
        .items
        .iter()
        .all(|group| group.blocked == group.total));
    assert_eq!(fs::read(album).unwrap(), before);
    assert_eq!(fs::read_dir(&library).unwrap().count(), 3);
}

#[tokio::test]
async fn failed_database_publication_rolls_back_the_entire_music_snapshot() {
    let root = tempdir().unwrap();
    let library = root.path().join("music");
    fs::create_dir(&library).unwrap();
    let engine = engine(root.path());
    copy_fixture(&library, "flac-16-44100.flac", "original.flac");
    let previous = scan(&engine, &library).await;
    copy_fixture(&library, "flac-24-96000.flac", "added.flac");
    // Reject publication independently of the scanner, after it has read the
    // files. Jobs remain writable so the actual terminal error is observable.
    engine
        .db
        .inject_failure(Some(moviepilot_core::db::WriteFailure {
            reject_put: Some(("music_library_files".into(), None)),
            ..Default::default()
        }));
    let job = engine
        .scan_music_library(library.to_str().unwrap())
        .await
        .unwrap();
    let failed = wait_scan(&engine, &job.id).await;
    assert_eq!(failed.scan.as_ref().unwrap().state, "failed");
    assert_eq!(
        failed.last_scan.as_ref().unwrap().revision,
        previous.last_scan.as_ref().unwrap().revision
    );
    assert_eq!(failed.total, previous.total);
    assert_eq!(failed.files[0].id, previous.files[0].id);
    engine.db.inject_failure(None);
    let next = scan(&engine, &library).await;
    assert_eq!(next.total, 2);
    assert_ne!(
        next.last_scan.as_ref().unwrap().revision,
        previous.last_scan.as_ref().unwrap().revision
    );
}

#[tokio::test]
async fn linked_directories_are_not_traversed_and_switching_roots_replaces_the_inventory() {
    let root = tempdir().unwrap();
    let library = root.path().join("music");
    let outside = root.path().join("outside");
    fs::create_dir(&library).unwrap();
    fs::create_dir(&outside).unwrap();
    let original = copy_fixture(&outside, "flac-16-44100.flac", "outside.flac");
    let before = fs::read(&original).unwrap();
    let link = library.join("linked");
    #[cfg(windows)]
    assert!(std::process::Command::new("cmd.exe")
        .args(["/C", "mklink", "/J"])
        .arg(&link)
        .arg(&outside)
        .output()
        .unwrap()
        .status
        .success());
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, &link).unwrap();
    let engine = engine(root.path());
    let skipped = scan(&engine, &library).await;
    assert_eq!(skipped.total, 0);
    assert_eq!(skipped.last_scan.as_ref().unwrap().skipped_links, 1);
    let outside_page = scan(&engine, &outside).await;
    assert_eq!(outside_page.total, 1);
    assert_eq!(
        outside_page.files[0].availability,
        LibraryAvailability::Present
    );
    let empty = scan(&engine, &library).await;
    assert_eq!(
        empty.total, 0,
        "another root's records must not become missing files here"
    );
    assert_eq!(fs::read(&original).unwrap(), before);
    #[cfg(windows)]
    fs::remove_dir(link).unwrap();
    #[cfg(unix)]
    fs::remove_file(link).unwrap();
}

#[tokio::test]
async fn replacing_an_inventoried_directory_with_a_link_marks_its_files_unavailable() {
    let root = tempdir().unwrap();
    let library = root.path().join("music");
    let subdirectory = library.join("album");
    let outside = root.path().join("empty-outside");
    fs::create_dir_all(&subdirectory).unwrap();
    fs::create_dir(&outside).unwrap();
    let original = copy_fixture(&subdirectory, "flac-16-44100.flac", "track.flac");
    let engine = engine(root.path());
    let previous = scan(&engine, &library).await;
    fs::remove_file(&original).unwrap();
    fs::remove_dir(&subdirectory).unwrap();
    #[cfg(windows)]
    assert!(std::process::Command::new("cmd.exe")
        .args(["/C", "mklink", "/J"])
        .arg(&subdirectory)
        .arg(&outside)
        .output()
        .unwrap()
        .status
        .success());
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, &subdirectory).unwrap();
    let page = scan(&engine, &library).await;
    assert_eq!(page.total, 1);
    assert_eq!(page.files[0].id, previous.files[0].id);
    assert_eq!(page.files[0].availability, LibraryAvailability::Unavailable);
    let report = page.last_scan.as_ref().unwrap();
    assert_eq!(
        (
            report.present,
            report.missing,
            report.unavailable,
            report.skipped_links
        ),
        (0, 0, 1, 1)
    );
    assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
    #[cfg(windows)]
    fs::remove_dir(&subdirectory).unwrap();
    #[cfg(unix)]
    fs::remove_file(&subdirectory).unwrap();
}

#[tokio::test(flavor = "current_thread")]
async fn completed_scan_rejects_cancellation_before_async_worker_cleanup_can_run() {
    let root = tempdir().unwrap();
    let library = root.path().join("music");
    fs::create_dir(&library).unwrap();
    copy_fixture(&library, "flac-16-44100.flac", "track.flac");
    let engine = engine(root.path());
    let job = engine
        .scan_music_library(library.to_str().unwrap())
        .await
        .unwrap();
    // Let the asynchronous supervisor launch the blocking scanner. Then retain
    // this runtime thread until the database exposes completion, preventing its
    // asynchronous cleanup from hiding a stale cancellation registration.
    tokio::task::yield_now().await;
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        let page = engine.music_library(1).unwrap();
        if page
            .scan
            .as_ref()
            .is_some_and(|scan| scan.id == job.id && scan.state == "completed")
        {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "blocking scan did not publish completion"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(
        engine.cancel_job(&job.id).unwrap_err().code,
        "not_cancellable"
    );
    assert_eq!(
        engine.music_library(1).unwrap().scan.unwrap().state,
        "completed"
    );
    tokio::task::yield_now().await;
}

#[tokio::test]
async fn restart_marks_an_inflight_scan_interrupted_and_preserves_the_last_published_report() {
    let root = tempdir().unwrap();
    let library = root.path().join("music");
    fs::create_dir(&library).unwrap();
    let engine = engine(root.path());
    copy_fixture(&library, "flac-16-44100.flac", "published.flac");
    let previous = scan(&engine, &library).await;
    // Persist the observable state of a crash after scan acceptance but before
    // publication. No live worker exists to race against the simulated restart.
    let mut inflight = previous.scan.as_ref().unwrap().clone();
    inflight.id = "interrupted-audio-scan".into();
    inflight.state = "running".into();
    inflight.detail.clear();
    inflight.localized_detail = None;
    engine.db.put("jobs", &inflight.id, &inflight).unwrap();
    let mut state = engine
        .db
        .get::<serde_json::Value>("music_library_state", "current")
        .unwrap()
        .unwrap();
    state["job_id"] = serde_json::json!(inflight.id);
    engine
        .db
        .put("music_library_state", "current", &state)
        .unwrap();
    copy_fixture(&library, "flac-24-96000.flac", "not-yet-published.flac");
    let data = engine.root.clone();
    drop(engine);
    let restarted = Engine::with_vault(&data, Arc::new(NoVault)).unwrap();
    let recovered = restarted.music_library(1).unwrap();
    assert_eq!(recovered.scan.as_ref().unwrap().id, inflight.id);
    assert_eq!(recovered.scan.as_ref().unwrap().state, "interrupted");
    assert_eq!(
        recovered.last_scan.as_ref().unwrap().revision,
        previous.last_scan.as_ref().unwrap().revision
    );
    assert_eq!(
        recovered.total, 1,
        "restart must not rescan or publish unrequested evidence"
    );
    assert_eq!(recovered.files[0].id, previous.files[0].id);
    assert_eq!(
        restarted.cancel_job(&inflight.id).unwrap_err().code,
        "not_cancellable"
    );
    let retry = scan(&restarted, &library).await;
    assert_eq!(
        retry.total, 2,
        "an interrupted job must permit an explicit retry"
    );
}

#[tokio::test]
async fn inventory_paginates_101_real_audio_files_without_repeating_or_dropping_entries() {
    let root = tempdir().unwrap();
    let library = root.path().join("music");
    fs::create_dir(&library).unwrap();
    let engine = engine(root.path());
    for index in 0..101 {
        copy_fixture(
            &library,
            "flac-16-44100.flac",
            &format!("track-{index:03}.flac"),
        );
    }
    let first = scan(&engine, &library).await;
    assert_eq!(
        (first.page, first.pages, first.total, first.files.len()),
        (1, 2, 101, 100)
    );
    assert_eq!(first.last_scan.as_ref().unwrap().present, 101);
    let second = engine.music_library(2).unwrap();
    assert_eq!(
        (second.page, second.pages, second.total, second.files.len()),
        (2, 2, 101, 1)
    );
    let files = first.files.iter().chain(&second.files).collect::<Vec<_>>();
    let ids = files
        .iter()
        .map(|file| &file.id)
        .collect::<std::collections::HashSet<_>>();
    assert_eq!(ids.len(), 101);
    assert!(files.windows(2).all(|pair| pair[0].path < pair[1].path));
    assert!(files.iter().all(|file| file
        .evidence
        .properties
        .as_ref()
        .is_some_and(|properties| properties.codec == AudioCodec::Flac)));
    assert!(engine.music_library(3).unwrap().files.is_empty());
    assert!(engine.music_library(0).is_err());
    assert!(engine.music_library(501).is_err());
}
