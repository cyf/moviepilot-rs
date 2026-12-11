use moviepilot_core::{
    db::WriteFailure,
    models::Job,
    music::{library::MusicLibraryFile, recognition::*},
    vault::Vault,
    Engine, Result,
};
use serde_json::{json, Value};
use std::{fs, path::PathBuf, sync::Arc, time::Duration};
use tempfile::{tempdir, TempDir};
use wiremock::{
    matchers::{method, path},
    Mock, MockServer, ResponseTemplate,
};

static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
const GROUP: &str = "33333333-3333-4333-8333-333333333333";
const RELEASE: &str = "22222222-2222-4222-8222-222222222222";
const OTHER: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
const ARTIST: &str = "77777777-7777-4777-8777-777777777777";
const TRACKS: [&str; 3] = [
    "44444444-4444-4444-8444-444444444444",
    "55555555-5555-4555-8555-555555555555",
    "66666666-6666-4666-8666-666666666666",
];

struct NoVault;
impl Vault for NoVault {
    fn get(&self, _: &str) -> Result<String> {
        panic!("batch recognition uses no credentials")
    }
    fn set(&self, _: &str, _: &str) -> Result<()> {
        panic!("batch recognition writes no credentials")
    }
}

// Replace only the Vorbis comment block in the repository's real FLAC fixture.
fn tagged_audio(comments: &[String]) -> Vec<u8> {
    let original = include_bytes!("fixtures/audio/flac-16-44100.flac");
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
            let vendor = b"MoviePilot batch contract";
            let mut body = (vendor.len() as u32).to_le_bytes().to_vec();
            body.extend_from_slice(vendor);
            body.extend_from_slice(&(comments.len() as u32).to_le_bytes());
            for comment in comments {
                body.extend_from_slice(&(comment.len() as u32).to_le_bytes());
                body.extend_from_slice(comment.as_bytes());
            }
            let mut output = original[..offset + 1].to_vec();
            output.extend_from_slice(&(body.len() as u32).to_be_bytes()[1..]);
            output.extend(body);
            output.extend_from_slice(&original[end..]);
            return output;
        }
        assert_eq!(original[offset] & 0x80, 0);
        offset = end;
    }
}

fn comments(index: usize, explicit: bool) -> Vec<String> {
    let mut values = vec![
        format!("TITLE={}", if index == 0 { "One" } else { "Three" }),
        "ALBUM=Fixture Album".into(),
        "ARTIST=Artist".into(),
        "ALBUMARTIST=Artist".into(),
        format!("TRACKNUMBER={}", if index == 0 { 3 } else { 1 }),
    ];
    if explicit {
        values.push(format!("MUSICBRAINZ_ALBUMID={RELEASE}"));
    }
    values
}

fn group() -> Value {
    json!({"id":GROUP,"title":"Fixture Album","primary-type":"Album","artist-credit":[{"name":"Artist","artist":{"id":ARTIST,"name":"Artist"}}]})
}
fn edition(id: &str, different: bool, incomplete: bool) -> Value {
    let track = |index: usize, position: u32| json!({"id":TRACKS[index],"title":(["One","Two","Three"][index]),"position":position,"number":position.to_string(),"length":1500,"recording":{"id":if different && index==0{OTHER}else{TRACKS[index]}}});
    json!({"id":id,"title":"Fixture Album","status":"Official","date":"2026","artist-credit":[{"name":"Artist","artist":{"id":ARTIST,"name":"Artist"}}],"release-group":group(),"media":[{"position":1,"format":"CD","track-count":if incomplete{3}else{2},"tracks":[track(0,1),track(1,2)]},{"position":2,"format":"CD","track-count":1,"tracks":[track(2,1)]}]})
}

struct Harness {
    root: TempDir,
    engine: Arc<Engine>,
    source: PathBuf,
    files: Vec<MusicLibraryFile>,
    server: MockServer,
}
impl Harness {
    async fn new(explicit: bool) -> Self {
        let root = tempdir().unwrap();
        let source = root.path().join("music");
        for (index, disc) in ["CD1", "CD2"].iter().enumerate() {
            let folder = source.join(disc);
            fs::create_dir_all(&folder).unwrap();
            fs::write(
                folder.join(format!("{index}.flac")),
                tagged_audio(&comments(index, explicit)),
            )
            .unwrap();
        }
        let engine = Engine::with_vault(&root.path().join("profile"), Arc::new(NoVault)).unwrap();
        let server = MockServer::start().await;
        let mut settings = engine.settings().unwrap();
        settings.musicbrainz_url = format!("{}/ws/2", server.uri());
        engine.save_settings(settings).unwrap();
        let files = scan(&engine, &source).await;
        Self {
            root,
            engine,
            source,
            files,
            server,
        }
    }
    fn ids(&self) -> Vec<String> {
        self.files
            .iter()
            .rev()
            .map(|file| file.id.clone())
            .collect()
    }
    async fn mount(&self, ids: &[&str], incomplete: bool, delay: Duration) {
        Mock::given(method("GET")).and(path("/ws/2/release"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"count":ids.len(),"releases":ids.iter().map(|id|json!({"id":id,"score":100})).collect::<Vec<_>>()}))).mount(&self.server).await;
        Mock::given(method("GET"))
            .and(path("/ws/2/recording"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!({"count":0,"recordings":[]})),
            )
            .mount(&self.server)
            .await;
        Mock::given(method("GET"))
            .and(path(format!("/ws/2/release-group/{GROUP}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(group()))
            .mount(&self.server)
            .await;
        for id in ids {
            Mock::given(method("GET"))
                .and(path(format!("/ws/2/release/{id}")))
                .respond_with(
                    ResponseTemplate::new(200)
                        .set_delay(delay)
                        .set_body_json(edition(id, *id == OTHER, incomplete)),
                )
                .mount(&self.server)
                .await;
        }
    }
    async fn start(&self) -> MusicBatchRecognitionRun {
        self.engine.recognize_music_batch(self.ids()).await.unwrap()
    }
    async fn finished(&self, id: &str) -> MusicBatchRecognitionRun {
        wait(&self.engine, id).await
    }
    async fn no_bindings(&self) {
        for file in &self.files {
            assert!(self
                .engine
                .music_recognition(&file.id)
                .await
                .unwrap()
                .binding
                .is_none());
        }
    }
    async fn pending_request(&self) {
        tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                if self
                    .server
                    .received_requests()
                    .await
                    .unwrap()
                    .iter()
                    .any(|request| request.url.path() == format!("/ws/2/release/{RELEASE}"))
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
    }
    async fn bind_first(&self, release: &str) -> MusicFileBinding {
        let review = self
            .engine
            .preview_music_recognition(&self.files[0].id, GROUP, release, TRACKS[0])
            .await
            .unwrap();
        self.engine
            .confirm_music_recognition(&review.id, true, true)
            .await
            .unwrap()
    }
}

async fn scan(engine: &Arc<Engine>, source: &std::path::Path) -> Vec<MusicLibraryFile> {
    let job = engine
        .scan_music_library(source.to_str().unwrap())
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let job: Job = engine.db.get("jobs", &job.id).unwrap().unwrap();
            if job.state != "running" {
                assert_eq!(job.state, "completed", "{}", job.detail);
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    let mut files = engine.music_library(1).unwrap().files;
    files.sort_by(|a, b| a.path.cmp(&b.path));
    assert_eq!(files.len(), 2);
    files
}
async fn wait(engine: &Engine, id: &str) -> MusicBatchRecognitionRun {
    tokio::time::timeout(Duration::from_secs(55), async {
        loop {
            let run = engine.music_batch_recognition(id).unwrap();
            if run.status != MusicBatchRecognitionStatus::Running {
                return run;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn tags_only_partial_multidisc_batch_saves_automatically_reuses_and_survives_restart() {
    let _serial = SERIAL.lock().await;
    let mut h = Harness::new(false).await;
    h.mount(&[RELEASE], false, Duration::ZERO).await;
    let before = h
        .files
        .iter()
        .map(|file| fs::read(&file.path).unwrap())
        .collect::<Vec<_>>();
    let start = h.start().await;
    let run = h.finished(&start.id).await;
    assert_eq!(
        run.status,
        MusicBatchRecognitionStatus::Matched,
        "{:?}",
        run
    );
    assert_eq!(run.files.len(), 2);
    assert_eq!(run.selected.as_ref().unwrap().release.track_count, Some(3));
    let mut bindings = Vec::new();
    for result in &run.files {
        assert_eq!(result.status, MusicBatchFileStatus::Identified);
        let binding = result.binding.as_ref().unwrap();
        assert_eq!(binding.candidate.source, MusicRecognitionSource::Automatic);
        assert_eq!(
            binding.candidate.reason,
            MusicRecognitionReason::AlbumAlignment
        );
        assert!(!binding.correction);
        let expected = if result.file_id == h.files[0].id {
            TRACKS[0]
        } else {
            TRACKS[2]
        };
        assert_eq!(binding.candidate.track.id, expected);
        bindings.push((result.file_id.clone(), binding.id.clone()));
    }
    for (file, bytes) in h.files.iter().zip(&before) {
        assert_eq!(&fs::read(&file.path).unwrap(), bytes);
    }
    let again = h.start().await;
    let again = h.finished(&again.id).await;
    assert_eq!(again.status, MusicBatchRecognitionStatus::Matched);
    for file in &again.files {
        assert_eq!(file.status, MusicBatchFileStatus::Reused);
        assert_eq!(
            file.binding.as_ref().unwrap().id,
            bindings
                .iter()
                .find(|(id, _)| id == &file.file_id)
                .unwrap()
                .1
        );
    }
    h.engine = Engine::with_vault(&h.root.path().join("profile"), Arc::new(NoVault)).unwrap();
    assert_eq!(
        h.engine.music_batch_recognition(&run.id).unwrap().status,
        MusicBatchRecognitionStatus::Matched
    );
    let history = h.engine.music_batch_recognitions(1).unwrap();
    assert_eq!(history.total, 2);
    for (file_id, binding_id) in bindings {
        assert_eq!(
            h.engine
                .music_recognition(&file_id)
                .await
                .unwrap()
                .binding
                .unwrap()
                .id,
            binding_id
        );
    }
}

#[tokio::test]
async fn different_recordings_with_equal_evidence_remain_ambiguous() {
    let _serial = SERIAL.lock().await;
    let h = Harness::new(false).await;
    h.mount(&[RELEASE, OTHER], false, Duration::ZERO).await;
    let run = h.start().await;
    let run = h.finished(&run.id).await;
    assert_eq!(
        run.status,
        MusicBatchRecognitionStatus::Ambiguous,
        "{:?}",
        run
    );
    assert_eq!(run.candidates.len(), 2);
    assert!(run.selected.is_none());
    h.no_bindings().await;
}

#[tokio::test]
async fn dropping_the_start_caller_does_not_orphan_a_captured_batch() {
    let _serial = SERIAL.lock().await;
    let h = Harness::new(true).await;
    h.mount(&[RELEASE], false, Duration::ZERO).await;
    let mut start = Box::pin(h.engine.recognize_music_batch(h.ids()));
    // Poll exactly once so initiation starts, then abandon its response.
    std::future::poll_fn(|context| {
        assert!(std::future::Future::poll(start.as_mut(), context).is_pending());
        std::task::Poll::Ready(())
    })
    .await;
    drop(start);

    let started = tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            if let Some(run) = h
                .engine
                .music_batch_recognitions(1)
                .unwrap()
                .items
                .into_iter()
                .next()
            {
                break run;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let finished = h.finished(&started.id).await;
    assert_eq!(finished.status, MusicBatchRecognitionStatus::Matched);
    assert_eq!(finished.job.state, "completed");
    assert!(finished.files.iter().all(|file| file.binding.is_some()));
}

#[tokio::test]
async fn a_failed_second_binding_rolls_back_the_album_and_allows_an_explicit_retry() {
    let _serial = SERIAL.lock().await;
    let mut h = Harness::new(true).await;
    h.mount(&[RELEASE], false, Duration::ZERO).await;
    h.engine.db.inject_failure(Some(WriteFailure {
        reject_put: Some(("music_binding_history".into(), None)),
        ..Default::default()
    }));
    let started = h.start().await;
    let failed = h.finished(&started.id).await;
    assert_eq!(failed.status, MusicBatchRecognitionStatus::Failed);
    assert_eq!(failed.job.state, "failed");
    assert!(failed.selected.is_none());
    assert!(failed.files.iter().all(|file| file.binding.is_none()));
    for collection in [
        "music_file_bindings",
        "music_binding_history",
        "music_binding_revisions",
    ] {
        assert!(
            h.engine.db.list::<Value>(collection).unwrap().is_empty(),
            "{collection} escaped rollback"
        );
    }
    h.no_bindings().await;
    h.engine.db.inject_failure(None);
    h.engine = Engine::with_vault(&h.root.path().join("profile"), Arc::new(NoVault)).unwrap();
    assert_eq!(
        h.engine
            .music_batch_recognition(&started.id)
            .unwrap()
            .status,
        MusicBatchRecognitionStatus::Failed
    );
    let retried = h.start().await;
    assert_ne!(retried.id, started.id);
    let retried = h.finished(&retried.id).await;
    assert_eq!(retried.status, MusicBatchRecognitionStatus::Matched);
    assert!(retried
        .files
        .iter()
        .all(|file| file.status == MusicBatchFileStatus::Identified));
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
            .music_batch_recognition(&started.id)
            .unwrap()
            .status,
        MusicBatchRecognitionStatus::Failed
    );
}

#[tokio::test]
async fn incomplete_catalog_or_failed_competing_detail_never_looks_unique() {
    let _serial = SERIAL.lock().await;
    for failed_detail in [false, true] {
        let h = Harness::new(false).await;
        h.mount(
            if failed_detail {
                &[RELEASE, OTHER]
            } else {
                &[RELEASE]
            },
            !failed_detail,
            Duration::ZERO,
        )
        .await;
        if failed_detail {
            Mock::given(path(format!("/ws/2/release/{OTHER}")))
                .respond_with(ResponseTemplate::new(401))
                .with_priority(1)
                .mount(&h.server)
                .await;
        }
        let run = h.start().await;
        let run = h.finished(&run.id).await;
        assert!(
            matches!(
                run.status,
                MusicBatchRecognitionStatus::NotFound | MusicBatchRecognitionStatus::Failed
            ),
            "{:?}",
            run
        );
        assert!(run.selected.is_none());
        h.no_bindings().await;
    }
}

#[tokio::test]
async fn conflicting_album_tags_fail_before_catalog_requests() {
    let _serial = SERIAL.lock().await;
    let mut h = Harness::new(false).await;
    let mut values = comments(1, false);
    values.retain(|value| !value.starts_with("ALBUM="));
    values.push("ALBUM=Another album".into());
    fs::write(&h.files[1].path, tagged_audio(&values)).unwrap();
    h.files = scan(&h.engine, &h.source).await;
    let run = h.start().await;
    let run = h.finished(&run.id).await;
    assert_eq!(run.status, MusicBatchRecognitionStatus::Conflict);
    assert_eq!(run.error_code.as_deref(), Some("music_batch_conflict"));
    assert!(h.server.received_requests().await.unwrap().is_empty());
    h.no_bindings().await;
}

#[tokio::test]
async fn cancellation_during_a_catalog_request_never_publishes_bindings() {
    let _serial = SERIAL.lock().await;
    let h = Harness::new(true).await;
    h.mount(&[RELEASE], false, Duration::from_secs(2)).await;
    let run = h.start().await;
    h.pending_request().await;
    h.engine.cancel_job(&run.id).unwrap();
    let run = h.finished(&run.id).await;
    assert_eq!(run.status, MusicBatchRecognitionStatus::Cancelled);
    h.no_bindings().await;
}

#[tokio::test]
async fn changes_to_sources_cue_or_catalog_during_matching_abort_the_whole_batch() {
    let _serial = SERIAL.lock().await;
    for change in ["source", "cue", "endpoint"] {
        let h = Harness::new(true).await;
        h.mount(&[RELEASE], false, Duration::from_secs(1)).await;
        let run = h.start().await;
        h.pending_request().await;
        match change {
            "source" => {
                let mut values = comments(0, true);
                values.push("GENRE=changed while pending".into());
                fs::write(&h.files[0].path, tagged_audio(&values)).unwrap();
            }
            "cue" => fs::write(h.source.join("CD2/late.cue"), "FILE \"1.flac\" WAVE").unwrap(),
            _ => {
                let mut settings = h.engine.settings().unwrap();
                settings.musicbrainz_url = "https://changed.example/ws/2".into();
                h.engine.save_settings(settings).unwrap();
            }
        }
        let run = h.finished(&run.id).await;
        assert_eq!(
            run.status,
            MusicBatchRecognitionStatus::Failed,
            "{change}: {run:?}"
        );
        assert_eq!(
            run.error_code.as_deref(),
            Some(if change == "cue" {
                "music_batch_scope"
            } else {
                "music_batch_changed"
            })
        );
        h.no_bindings().await;
    }
}

#[tokio::test]
async fn a_concurrent_binding_removal_tombstone_invalidates_the_captured_batch() {
    let _serial = SERIAL.lock().await;
    let h = Harness::new(true).await;
    h.mount(&[RELEASE], false, Duration::ZERO).await;
    let binding = h.bind_first(RELEASE).await;
    h.server.reset().await;
    h.mount(&[RELEASE], false, Duration::from_secs(1)).await;
    let run = h.start().await;
    h.pending_request().await;
    h.engine
        .delete_music_recognition(&h.files[0].id, &binding.revision, true)
        .unwrap();
    let run = h.finished(&run.id).await;
    assert_eq!(run.status, MusicBatchRecognitionStatus::Failed);
    assert_eq!(run.error_code.as_deref(), Some("music_batch_changed"));
    h.no_bindings().await;
}

#[tokio::test]
async fn existing_different_or_stale_corrections_are_never_overwritten() {
    let _serial = SERIAL.lock().await;
    for stale in [false, true] {
        let mut h = Harness::new(true).await;
        h.mount(&[RELEASE, OTHER], false, Duration::ZERO).await;
        let binding = h.bind_first(if stale { RELEASE } else { OTHER }).await;
        if stale {
            let mut values = comments(0, true);
            values.push("GENRE=new evidence".into());
            fs::write(&h.files[0].path, tagged_audio(&values)).unwrap();
            h.files = scan(&h.engine, &h.source).await;
        }
        let run = h.start().await;
        let run = h.finished(&run.id).await;
        assert_eq!(
            run.status,
            MusicBatchRecognitionStatus::Conflict,
            "{:?}",
            run
        );
        assert_eq!(run.error_code.as_deref(), Some("music_batch_correction"));
        assert_eq!(
            h.engine
                .music_recognition(&h.files[0].id)
                .await
                .unwrap()
                .binding
                .unwrap()
                .id,
            binding.id
        );
        assert!(h
            .engine
            .music_recognition(&h.files[1].id)
            .await
            .unwrap()
            .binding
            .is_none());
    }
}

#[tokio::test]
async fn restart_marks_a_persisted_running_batch_interrupted_without_replaying_candidates() {
    let _serial = SERIAL.lock().await;
    let mut h = Harness::new(true).await;
    h.mount(&[RELEASE], false, Duration::from_secs(2)).await;
    let initial = h.start().await;
    let saved: Value = h
        .engine
        .db
        .get("music_batch_recognition_runs", &initial.id)
        .unwrap()
        .unwrap();
    h.pending_request().await;
    h.engine.cancel_job(&initial.id).unwrap();
    assert_eq!(
        h.finished(&initial.id).await.status,
        MusicBatchRecognitionStatus::Cancelled
    );
    // Restore the exact precommit durable rows after the worker is terminal,
    // modelling process loss without leaving an actual worker racing recovery.
    h.engine
        .db
        .put("music_batch_recognition_runs", &initial.id, &saved)
        .unwrap();
    h.engine.db.put("jobs", &initial.id, &initial.job).unwrap();
    let requests = h.server.received_requests().await.unwrap().len();
    h.engine = Engine::with_vault(&h.root.path().join("profile"), Arc::new(NoVault)).unwrap();
    let restored = h.engine.music_batch_recognition(&initial.id).unwrap();
    assert_eq!(restored.status, MusicBatchRecognitionStatus::Interrupted);
    assert_eq!(
        restored.error_code.as_deref(),
        Some("music_batch_interrupted")
    );
    assert!(restored
        .files
        .iter()
        .all(|file| file.status == MusicBatchFileStatus::Unresolved));
    h.no_bindings().await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(h.server.received_requests().await.unwrap().len(), requests);
    assert_eq!(
        h.engine.music_batch_recognitions(1).unwrap().items[0].status,
        MusicBatchRecognitionStatus::Interrupted
    );
}

#[tokio::test]
async fn recovery_while_the_old_worker_is_alive_prevents_its_late_publication() {
    let _serial = SERIAL.lock().await;
    let h = Harness::new(true).await;
    h.mount(&[RELEASE], false, Duration::from_secs(1)).await;
    let initial = h.start().await;
    h.pending_request().await;
    // A recovered durable job is authoritative even when an old in-process
    // worker still owns a delayed HTTP response and its cancellation flag.
    let recovered = Engine::with_vault(&h.root.path().join("profile"), Arc::new(NoVault)).unwrap();
    assert_eq!(
        recovered
            .music_batch_recognition(&initial.id)
            .unwrap()
            .status,
        MusicBatchRecognitionStatus::Interrupted
    );
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(
        h.engine
            .music_batch_recognition(&initial.id)
            .unwrap()
            .status,
        MusicBatchRecognitionStatus::Interrupted
    );
    assert_eq!(
        recovered
            .music_batch_recognition(&initial.id)
            .unwrap()
            .status,
        MusicBatchRecognitionStatus::Interrupted
    );
    h.no_bindings().await;
}
