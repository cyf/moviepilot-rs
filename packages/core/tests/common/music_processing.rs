//! Actual tagged audio and observed downloader completion, shared by processing
//! and subscription-completion contracts. Each integration crate uses a subset.

use moviepilot_core::{
    models::{DownloadTask, DownloadTaskState, Job, PathMapping},
    music::{
        acquisition::{MusicAcquisitionTarget, MusicResourceRequest},
        processing::{MusicProcessingPolicy, MusicProcessingState, MusicProcessingTask},
        tagging::MusicTagPolicy,
    },
    vault::Vault,
    AppError, Engine, Result,
};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
use tempfile::{tempdir, TempDir};
use wiremock::{
    matchers::{header, method, path},
    Mock, MockServer, ResponseTemplate,
};

pub(super) const GROUP: &str = "33333333-3333-4333-8333-333333333333";
pub(super) const EDITION: &str = "22222222-2222-4222-8222-222222222222";
pub(super) const FOREIGN: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
pub(super) const ARTIST: &str = "77777777-7777-4777-8777-777777777777";
pub(super) const TRACKS: [&str; 2] = [
    "44444444-4444-4444-8444-444444444444",
    "55555555-5555-4555-8555-555555555555",
];
pub(super) const RECORDINGS: [&str; 2] = [
    "66666666-6666-4666-8666-666666666666",
    "88888888-8888-4888-8888-888888888888",
];
pub(super) const HASH: &str = "1111111111111111111111111111111111111111";
pub(super) const TITLES: [&str; 2] = ["One", "Two"];

#[derive(Default)]
pub(super) struct MemoryVault(Mutex<HashMap<String, String>>);

impl Vault for MemoryVault {
    fn get(&self, key: &str) -> Result<String> {
        self.0
            .lock()
            .unwrap()
            .get(key)
            .cloned()
            .ok_or_else(|| AppError::new("credentials", "Missing fixture credential"))
    }

    fn set(&self, key: &str, value: &str) -> Result<()> {
        self.0.lock().unwrap().insert(key.into(), value.into());
        Ok(())
    }
}

// Preserve the real FLAC stream while replacing its Vorbis comments. The audio
// fixture is 1.5 seconds of generated silence, matching the catalog durations.
pub(super) fn audio(index: usize, edition: &str) -> Vec<u8> {
    let original = include_bytes!("../fixtures/audio/flac-16-44100.flac");
    let comments = [
        format!("TITLE={}", TITLES[index]),
        "ALBUM=Fixture Album".into(),
        "ARTIST=Fixture Artist".into(),
        "ALBUMARTIST=Fixture Artist".into(),
        format!("TRACKNUMBER={}", index + 1),
        "DISCNUMBER=1".into(),
        format!("MUSICBRAINZ_ALBUMID={edition}"),
        format!("MUSICBRAINZ_RELEASEGROUPID={GROUP}"),
        format!("MUSICBRAINZ_RELEASETRACKID={}", TRACKS[index]),
        format!("MUSICBRAINZ_TRACKID={}", RECORDINGS[index]),
        "CUSTOM_PRESERVE=source-owned-comment".into(),
    ];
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
            let vendor = b"MoviePilot processing contract";
            let mut body = (vendor.len() as u32).to_le_bytes().to_vec();
            body.extend_from_slice(vendor);
            body.extend_from_slice(&(comments.len() as u32).to_le_bytes());
            for comment in &comments {
                body.extend_from_slice(&(comment.len() as u32).to_le_bytes());
                body.extend_from_slice(comment.as_bytes());
            }
            let mut result = original[..offset + 1].to_vec();
            result.extend_from_slice(&(body.len() as u32).to_be_bytes()[1..]);
            result.extend(body);
            result.extend_from_slice(&original[end..]);
            return result;
        }
        assert_eq!(original[offset] & 0x80, 0, "fixture lacks Vorbis comments");
        offset = end;
    }
}

pub(super) fn flac_payload(bytes: &[u8]) -> &[u8] {
    assert_eq!(&bytes[..4], b"fLaC");
    let mut offset = 4;
    loop {
        let last = bytes[offset] & 0x80 != 0;
        let length =
            u32::from_be_bytes([0, bytes[offset + 1], bytes[offset + 2], bytes[offset + 3]])
                as usize;
        offset += 4 + length;
        if last {
            return &bytes[offset..];
        }
    }
}

pub(super) fn group() -> Value {
    json!({"id":GROUP,"title":"Fixture Album","primary-type":"Album",
        "first-release-date":"2026-01-02",
        "artist-credit":[{"name":"Fixture Artist","artist":{"id":ARTIST,"name":"Fixture Artist"}}]})
}

pub(super) fn edition(track_count: usize, advertised: usize) -> Value {
    let credits = json!([{"name":"Fixture Artist","artist":{"id":ARTIST,"name":"Fixture Artist"}}]);
    json!({"id":EDITION,"title":"Fixture Album","status":"Official","date":"2026-01-02",
        "release-group":group(),"artist-credit":credits,
        "media":[{"position":1,"format":"CD","track-count":advertised,
            "tracks":(0..track_count).map(|index|json!({"id":TRACKS[index],
                "position":index+1,"number":(index+1).to_string(),"title":TITLES[index],
                "length":1500,"artist-credit":credits,"recording":{"id":RECORDINGS[index]}})).collect::<Vec<_>>() }]})
}

pub(super) struct Fixture {
    pub(super) root: TempDir,
    pub(super) server: MockServer,
    pub(super) engine: Arc<Engine>,
    pub(super) vault: Arc<MemoryVault>,
    pub(super) downloads: PathBuf,
    pub(super) source: PathBuf,
    pub(super) destination: PathBuf,
    pub(super) originals: Vec<(PathBuf, Vec<u8>)>,
    pub(super) target: MusicAcquisitionTarget,
}

impl Fixture {
    pub(super) async fn new(track_count: usize, advertised: usize) -> Self {
        let root = tempdir().unwrap();
        let downloads = root.path().join("downloads");
        let source = downloads.join("album");
        let destination = root.path().join("library");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir(&destination).unwrap();
        let originals = (0..track_count)
            .map(|index| {
                let path = source.join(format!("{:02}.flac", index + 1));
                let bytes = audio(index, EDITION);
                fs::write(&path, &bytes).unwrap();
                (path, bytes)
            })
            .collect();
        let server = MockServer::start().await;
        let vault = Arc::new(MemoryVault::default());
        let engine = Engine::with_vault(&root.path().join("profile"), vault.clone()).unwrap();
        let mut settings = engine.settings().unwrap();
        settings.musicbrainz_url = format!("{}/ws/2", server.uri());
        settings.prowlarr_url = server.uri();
        settings.qbittorrent_url = server.uri();
        settings.download_directory = Some("/remote/music".into());
        settings.path_mappings = vec![PathMapping {
            remote: "/remote/music".into(),
            local: downloads.to_string_lossy().into_owned(),
        }];
        settings.media_server_url = server.uri();
        settings.media_server_kind = "jellyfin".into();
        engine.save_settings(settings).unwrap();
        engine.set_secret("prowlarr_key", "fixture-secret").unwrap();
        let password = uuid::Uuid::new_v4().simple().to_string();
        engine
            .set_secret("qbittorrent_password", &password)
            .unwrap();
        engine
            .set_secret("media_server_key", "fixture-secret")
            .unwrap();
        for (route, body) in [
            (format!("/ws/2/release-group/{GROUP}"), group()),
            (
                format!("/ws/2/release/{EDITION}"),
                edition(track_count, advertised),
            ),
        ] {
            Mock::given(method("GET"))
                .and(path(route))
                .respond_with(ResponseTemplate::new(200).set_body_json(body))
                .with_priority(10)
                .mount(&server)
                .await;
        }
        Mock::given(method("GET"))
            .and(path("/api/v1/search"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([{
                "guid":"processing-fixture","title":"Fixture Artist Fixture Album FLAC",
                "indexer":"Music fixture","protocol":"torrent","size":12345,"seeders":12,
                "downloadUrl":format!("magnet:?xt=urn:btih:{HASH}")
            }])))
            .mount(&server)
            .await;
        for route in ["/api/v2/auth/login", "/api/v2/torrents/add"] {
            Mock::given(method("POST"))
                .and(path(route))
                .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
                .mount(&server)
                .await;
        }
        Mock::given(method("POST"))
            .and(path("/Library/Refresh"))
            .and(header("X-Emby-Token", "fixture-secret"))
            .respond_with(ResponseTemplate::new(204))
            .with_priority(10)
            .mount(&server)
            .await;
        let target = engine
            .music_acquisition_target(GROUP, EDITION)
            .await
            .unwrap();
        Self {
            root,
            server,
            engine,
            vault,
            downloads,
            source,
            destination,
            originals,
            target,
        }
    }

    pub(super) fn enable(&self, tags: MusicTagPolicy) {
        let current = self.engine.music_processing_policy().unwrap();
        self.engine
            .save_music_processing_policy(
                MusicProcessingPolicy {
                    enabled: true,
                    source_roots: vec![self.downloads.to_string_lossy().into_owned()],
                    destination_root: self.destination.to_string_lossy().into_owned(),
                    template: "{{ title }}{{ fileExt }}".into(),
                    include_companions: false,
                    tag_policy: tags,
                    refresh_media_servers: true,
                },
                &current.revision,
            )
            .unwrap();
    }

    // Exercise real resource review, submission, and observed completion. The
    // downloader returns the persisted task tag, rather than an invented task.
    pub(super) async fn completed(&self, content: &Path) -> String {
        let found = self
            .engine
            .search_music_resources(&self.target.id, None)
            .await
            .unwrap();
        let resource = &found.candidates[0].release;
        let destination = self
            .engine
            .download_destination(&resource.guid, None, None)
            .unwrap();
        let job = self
            .engine
            .submit_music_resource_reviewed(MusicResourceRequest {
                target_id: self.target.id.clone(),
                release_id: resource.guid.clone(),
                directory: None,
                downloader_id: None,
                expected_destination: destination.fingerprint,
                expected_search: found.id,
                allow_candidate: true,
            })
            .await
            .unwrap();
        let task: DownloadTask = self
            .engine
            .db
            .get("download_tasks", &job.id)
            .unwrap()
            .unwrap();
        assert_ne!(task.state, DownloadTaskState::Completed);
        assert!(self.engine.music_download_source(&job.id).is_err());
        let relative = content
            .strip_prefix(&self.downloads)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        Mock::given(method("GET"))
            .and(path("/api/v2/torrents/info"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([{
                "hash":HASH,"name":"Fixture Album","progress":1.0,"state":"uploading",
                "content_path":format!("/remote/music/{relative}"),"category":"moviepilot",
                "tags":task.reference,"size":12345
            }])))
            .mount(&self.server)
            .await;
        self.engine.reconcile_downloads().await.unwrap();
        assert_eq!(self.download(&job.id).state, DownloadTaskState::Completed);
        assert!(self.download(&job.id).organized_at.is_none());
        job.id
    }

    pub(super) fn download(&self, id: &str) -> DownloadTask {
        self.engine.db.get("download_tasks", id).unwrap().unwrap()
    }

    pub(super) async fn requests(&self, route: &str) -> usize {
        self.server
            .received_requests()
            .await
            .unwrap()
            .iter()
            .filter(|request| request.url.path() == route)
            .count()
    }

    pub(super) fn unchanged_sources(&self) {
        for (path, bytes) in &self.originals {
            assert_eq!(
                fs::read(path).unwrap(),
                *bytes,
                "source changed: {}",
                path.display()
            );
        }
    }

    pub(super) async fn process(&self, id: &str) -> MusicProcessingTask {
        tokio::time::timeout(Duration::from_secs(60), async {
            loop {
                self.engine.schedule_postprocessing().unwrap();
                if let Ok(task) = self.engine.music_processing_task(id) {
                    if matches!(
                        task.state,
                        MusicProcessingState::Review
                            | MusicProcessingState::Completed
                            | MusicProcessingState::Skipped
                    ) {
                        if let Some(job) = &task.job_id {
                            let job: Job = self.engine.db.get("jobs", job).unwrap().unwrap();
                            if matches!(job.state.as_str(), "queued" | "running") {
                                tokio::time::sleep(Duration::from_millis(10)).await;
                                continue;
                            }
                        }
                        return task;
                    }
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("music completion processing did not settle")
    }

    pub(super) async fn retry(
        &self,
        task: &MusicProcessingTask,
        rebuild: bool,
    ) -> Result<MusicProcessingTask> {
        for _ in 0..200 {
            let result =
                self.engine
                    .retry_music_processing(&task.task_id, &task.revision, true, rebuild);
            if result
                .as_ref()
                .err()
                .is_none_or(|error| error.code != "busy")
            {
                return result;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("processing worker did not release its scheduler permit")
    }

    pub(super) fn reopen(&mut self) {
        self.engine =
            Engine::with_vault(&self.root.path().join("profile"), self.vault.clone()).unwrap();
    }
}
