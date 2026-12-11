use moviepilot_core::{
    models::Job,
    music::{library::MusicLibraryFile, organization::*},
    vault::Vault,
    Engine, Result,
};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tempfile::{tempdir, TempDir};
use wiremock::{
    matchers::{method, path},
    Mock, MockServer, ResponseTemplate,
};

const GROUP: &str = "33333333-3333-4333-8333-333333333333";
const RELEASE: &str = "22222222-2222-4222-8222-222222222222";
const TRACK: &str = "44444444-4444-4444-8444-444444444444";
const TRACK2: &str = "55555555-5555-4555-8555-555555555555";
const PLANS: &str = "music_organization_plans";
const DESTINATIONS: &str = "music_organization_destinations";

struct NoVault;
impl Vault for NoVault {
    fn get(&self, _: &str) -> Result<String> {
        panic!("organization must not read credentials")
    }
    fn set(&self, _: &str, _: &str) -> Result<()> {
        panic!("organization must not write credentials")
    }
}

struct Harness {
    root: TempDir,
    engine: Arc<Engine>,
    source: PathBuf,
    destination: PathBuf,
    files: Vec<MusicLibraryFile>,
    server: MockServer,
}

async fn scan(engine: &Arc<Engine>, source: &Path) -> Vec<MusicLibraryFile> {
    let job = engine
        .scan_music_library(source.to_str().unwrap())
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let saved: Job = engine.db.get("jobs", &job.id).unwrap().unwrap();
            if saved.state != "running" {
                assert_eq!(saved.state, "completed", "{}", saved.detail);
                let mut files = engine.music_library(1).unwrap().files;
                files.sort_by(|a, b| a.path.cmp(&b.path));
                return files;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap()
}

impl Harness {
    async fn new(count: usize) -> Self {
        let root = tempdir().unwrap();
        let source = root.path().join("source");
        let destination = root.path().join("library");
        fs::create_dir(&source).unwrap();
        fs::create_dir(&destination).unwrap();
        for index in 0..count {
            let disc = source.join(format!("Disc {}", index + 1));
            fs::create_dir(&disc).unwrap();
            fs::write(
                disc.join(if index == 0 {
                    "First 夜曲.flac"
                } else {
                    "Second 雨.flac"
                }),
                include_bytes!("fixtures/audio/flac-16-44100.flac"),
            )
            .unwrap();
        }
        let server = MockServer::start().await;
        let group = json!({"id":GROUP,"title":"Original Group Album","first-release-date":"1999-01-01","primary-type":"Album","artist-credit":[{"name":"Group Artist","artist":{"id":TRACK,"name":"Group Artist"}}]});
        let edition = json!({"id":RELEASE,"title":"Edition 夜曲","date":"2024-02-02","status":"Official","release-group":{"id":GROUP},"artist-credit":[{"name":"Edition Artist","artist":{"id":TRACK,"name":"Edition Artist"}}],"media":[
            {"position":1,"format":"CD","track-count":1,"tracks":[{"id":TRACK,"position":1,"number":"1","title":"First 夜曲","length":1500,"recording":{"id":TRACK},"artist-credit":[{"name":"Track Performer","artist":{"id":TRACK,"name":"Track Performer"}}]}]},
            {"position":2,"format":"CD","track-count":1,"tracks":[{"id":TRACK2,"position":1,"number":"1","title":"Second 雨","length":1500,"recording":{"id":TRACK2},"artist-credit":[{"name":"Other Performer","artist":{"id":TRACK2,"name":"Other Performer"}}]}]}
        ]});
        for (route, body) in [
            (format!("/ws/2/release-group/{GROUP}"), group),
            (format!("/ws/2/release/{RELEASE}"), edition),
        ] {
            Mock::given(method("GET"))
                .and(path(route))
                .respond_with(ResponseTemplate::new(200).set_body_json(body))
                .mount(&server)
                .await;
        }
        let engine = Engine::with_vault(&root.path().join("profile"), Arc::new(NoVault)).unwrap();
        let mut settings = engine.settings().unwrap();
        settings.musicbrainz_url = format!("{}/ws/2", server.uri());
        engine.save_settings(settings).unwrap();
        let files = scan(&engine, &source).await;
        for (index, file) in files.iter().enumerate() {
            let review = engine
                .preview_music_recognition(
                    &file.id,
                    GROUP,
                    RELEASE,
                    if index == 0 { TRACK } else { TRACK2 },
                )
                .await
                .unwrap();
            assert!(review.can_confirm);
            engine
                .confirm_music_recognition(&review.id, true, true)
                .await
                .unwrap();
        }
        Self {
            root,
            engine,
            source,
            destination,
            files,
            server,
        }
    }
    fn ids(&self) -> Vec<String> {
        self.files.iter().map(|file| file.id.clone()).collect()
    }
    async fn preview(&self, companions: bool) -> MusicOrganizationPlan {
        self.engine
            .preview_music_organization(
                self.ids(),
                self.destination.to_str().unwrap(),
                DEFAULT_MUSIC_NAMING_TEMPLATE,
                companions,
            )
            .await
            .unwrap()
    }
    async fn execute(&self, plan: &MusicOrganizationPlan) -> MusicOrganizationPlan {
        self.engine
            .execute_music_organization(&plan.id, true)
            .await
            .unwrap();
        wait(&self.engine, &plan.id).await
    }
    fn restart(&mut self) {
        self.engine =
            Engine::with_vault(&self.root.path().join("profile"), Arc::new(NoVault)).unwrap();
    }
}

async fn wait(engine: &Arc<Engine>, plan_id: &str) -> MusicOrganizationPlan {
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let plan = engine.music_organization_plan(plan_id).unwrap();
            if plan.state != MusicOrganizationState::Running {
                return plan;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn reviewed_multidisc_tracks_lyrics_and_album_art_survive_restart_without_catalog_calls_or_tag_writes(
) {
    let mut h = Harness::new(2).await;
    fs::write(
        h.source.join("Disc 1/First 夜曲.lrc"),
        b"[00:00] original lyrics",
    )
    .unwrap();
    fs::write(h.source.join("cover.png"), b"local artwork bytes").unwrap();
    let source_bytes: Vec<_> = h
        .files
        .iter()
        .map(|file| fs::read(&file.path).unwrap())
        .collect();
    let request_count = h.server.received_requests().await.unwrap().len();
    let plan = h.preview(true).await;
    assert!(plan.can_execute);
    assert_eq!(plan.entries.len(), 4);
    assert!(plan.entries.iter().any(|entry| entry.relative_path
        == "Edition Artist/Edition 夜曲 (2024)/Disc 2/01 - Second 雨.flac"));
    assert!(plan
        .entries
        .iter()
        .any(|entry| entry.relative_path == "Edition Artist/Edition 夜曲 (2024)/cover.png"));
    assert!(plan
        .entries
        .iter()
        .any(|entry| entry.relative_path.ends_with("Disc 1/01 - First 夜曲.lrc")));
    assert_eq!(
        h.engine
            .execute_music_organization(&plan.id, false)
            .await
            .unwrap_err()
            .code,
        "music_organization_confirmation"
    );
    assert!(fs::read_dir(&h.destination).unwrap().next().is_none());
    let result = h.execute(&plan).await;
    assert_eq!(
        result.state,
        MusicOrganizationState::Completed,
        "{:?}",
        result.job
    );
    for entry in &result.entries {
        assert_eq!(entry.state, MusicOrganizationEntryState::Completed);
        assert_eq!(entry.method, Some(MusicTransferMethod::Hardlink));
        assert_eq!(
            fs::read(&entry.source).unwrap(),
            fs::read(&entry.destination).unwrap()
        );
    }
    for (file, original) in h.files.iter().zip(source_bytes) {
        assert_eq!(fs::read(&file.path).unwrap(), original);
    }
    assert_eq!(
        h.server.received_requests().await.unwrap().len(),
        request_count
    );
    assert_eq!(
        h.engine
            .db
            .list::<MusicOrganizationDestination>(DESTINATIONS)
            .unwrap()
            .len(),
        4
    );
    h.restart();
    let page = h.engine.music_organization_plans(1).unwrap();
    assert_eq!(page.total, 1);
    assert_eq!(page.default_template, DEFAULT_MUSIC_NAMING_TEMPLATE);
    assert_eq!(page.items[0].state, MusicOrganizationState::Completed);
    assert_eq!(page.items[0].entries.len(), 4);
    assert_eq!(
        h.engine
            .execute_music_organization(&plan.id, true)
            .await
            .unwrap_err()
            .code,
        "music_organization_state"
    );
}

#[tokio::test]
async fn collisions_are_preflighted_for_the_whole_set_and_equal_bytes_are_never_adopted() {
    let h = Harness::new(2).await;
    let plan = h.preview(false).await;
    let destination = Path::new(&plan.entries[1].destination);
    fs::create_dir_all(destination.parent().unwrap()).unwrap();
    fs::copy(&plan.entries[1].source, destination).unwrap();
    let result = h.execute(&plan).await;
    assert_eq!(result.state, MusicOrganizationState::Failed);
    assert!(
        matches!(result.job.unwrap().localized_detail, Some(moviepilot_core::models::LocalizedMessage::Error { code, .. }) if code == "music_organization_collision")
    );
    assert!(!Path::new(&plan.entries[0].destination).exists());
    assert!(h.engine.db.list::<Value>(DESTINATIONS).unwrap().is_empty());
    let blocked = h.preview(false).await;
    assert!(!blocked.can_execute);
    assert!(blocked
        .warnings
        .iter()
        .any(|warning| warning.code == MusicOrganizationWarningCode::Collision));
    assert_eq!(
        h.engine
            .execute_music_organization(&blocked.id, true)
            .await
            .unwrap_err()
            .code,
        "music_organization_state"
    );
}

#[tokio::test]
async fn duplicate_and_case_only_destinations_and_unsafe_templates_cannot_execute() {
    let h = Harness::new(2).await;
    let duplicate = h
        .engine
        .preview_music_organization(
            h.ids(),
            h.destination.to_str().unwrap(),
            "Fixed/Same{{ fileExt }}",
            false,
        )
        .await
        .unwrap();
    assert!(!duplicate.can_execute);
    assert!(duplicate
        .warnings
        .iter()
        .any(|warning| warning.code == MusicOrganizationWarningCode::DuplicateDestination));
    fs::create_dir(h.destination.join("edition artist")).unwrap();
    assert!(!h.preview(false).await.can_execute);
    for template in [
        "../{{title}}{{fileExt}}",
        "/{{title}}{{fileExt}}",
        "{{title}}.mp3",
        "CON/{{title}}{{fileExt}}",
        "{{unknown}}{{fileExt}}",
        "{% for n in range(100000000) %}x{% endfor %}",
    ] {
        let error = h
            .engine
            .preview_music_organization(
                vec![h.files[0].id.clone()],
                h.destination.to_str().unwrap(),
                template,
                false,
            )
            .await
            .unwrap_err();
        assert!(
            matches!(
                error.code.as_str(),
                "music_naming_path" | "music_naming_template"
            ),
            "{}",
            error.code
        );
    }
}

#[tokio::test]
async fn source_and_destination_overlap_is_rejected_including_rendered_paths_from_an_ancestor() {
    let h = Harness::new(1).await;
    let nested = h.source.join("new library");
    fs::create_dir(&nested).unwrap();
    for destination in [&h.source, &nested] {
        assert_eq!(
            h.engine
                .preview_music_organization(
                    h.ids(),
                    destination.to_str().unwrap(),
                    DEFAULT_MUSIC_NAMING_TEMPLATE,
                    true
                )
                .await
                .unwrap_err()
                .code,
            "music_organization_overlap"
        );
    }
    assert_eq!(
        h.engine
            .preview_music_organization(
                h.ids(),
                h.root.path().to_str().unwrap(),
                "source/Disc 1/{{original_name}}{{fileExt}}",
                true
            )
            .await
            .unwrap_err()
            .code,
        "music_organization_overlap"
    );
}

#[tokio::test]
async fn source_endpoint_identity_and_root_changes_block_frozen_reviews_before_output() {
    for change in 0..5 {
        let h = Harness::new(1).await;
        let plan = h.preview(false).await;
        match change {
            0 => {
                fs::write(&h.files[0].path, b"changed audio").unwrap();
            }
            1 => {
                let mut settings = h.engine.settings().unwrap();
                settings.musicbrainz_url.push_str("/changed");
                h.engine.save_settings(settings).unwrap();
            }
            2 => {
                let binding = h
                    .engine
                    .music_recognition(&h.files[0].id)
                    .await
                    .unwrap()
                    .binding
                    .unwrap();
                h.engine
                    .delete_music_recognition(&h.files[0].id, &binding.revision, true)
                    .unwrap();
            }
            3 => {
                fs::rename(&h.destination, h.root.path().join("old library")).unwrap();
                fs::create_dir(&h.destination).unwrap();
            }
            _ => {
                fs::write(
                    h.source.join("Disc 1/new image.cue"),
                    b"FILE First.flac WAVE",
                )
                .unwrap();
            }
        }
        let result = h.execute(&plan).await;
        assert_eq!(
            result.state,
            MusicOrganizationState::Failed,
            "change {change}"
        );
        assert!(fs::read_dir(&h.destination).unwrap().next().is_none());
        assert!(h.engine.db.list::<Value>(DESTINATIONS).unwrap().is_empty());
    }
}

#[tokio::test]
async fn journaled_publication_recovers_after_receipt_failure_and_requires_explicit_resume() {
    let mut h = Harness::new(1).await;
    let plan = h.preview(false).await;
    h.engine
        .db
        .inject_failure(Some(moviepilot_core::db::WriteFailure {
            reject_put: Some(("music_organization_destinations".into(), None)),
            ..Default::default()
        }));
    let failed = h.execute(&plan).await;
    assert_eq!(failed.state, MusicOrganizationState::Failed);
    assert!(Path::new(&plan.entries[0].destination).is_file());
    assert!(h.engine.db.list::<Value>(DESTINATIONS).unwrap().is_empty());
    let source = fs::read(&plan.entries[0].source).unwrap();
    let published = fs::read(&plan.entries[0].destination).unwrap();
    h.engine.db.inject_failure(None);
    h.restart();
    assert!(h.engine.db.list::<Value>(DESTINATIONS).unwrap().is_empty());
    let recovered = h.execute(&failed).await;
    assert_eq!(
        recovered.state,
        MusicOrganizationState::Completed,
        "{:?}",
        recovered.job
    );
    assert_eq!(fs::read(&plan.entries[0].source).unwrap(), source);
    assert_eq!(fs::read(&plan.entries[0].destination).unwrap(), published);
    assert_eq!(h.engine.db.list::<Value>(DESTINATIONS).unwrap().len(), 1);
}

#[tokio::test]
async fn changed_or_replaced_publication_is_not_adopted_from_a_journal_by_equal_content() {
    let h = Harness::new(1).await;
    let plan = h.preview(false).await;
    h.engine
        .db
        .inject_failure(Some(moviepilot_core::db::WriteFailure {
            reject_put: Some(("music_organization_destinations".into(), None)),
            ..Default::default()
        }));
    let failed = h.execute(&plan).await;
    let destination = Path::new(&plan.entries[0].destination);
    // Keep the original inode alive so replacing it cannot reuse its identifier.
    fs::rename(destination, destination.with_extension("held")).unwrap();
    fs::copy(&plan.entries[0].source, destination).unwrap();
    h.engine.db.inject_failure(None);
    let retried = h.execute(&failed).await;
    assert_eq!(retried.state, MusicOrganizationState::Failed);
    assert_eq!(retried.job.unwrap().state, "failed");
    assert!(h.engine.db.list::<Value>(DESTINATIONS).unwrap().is_empty());
}

#[tokio::test]
async fn interrupted_reviews_never_resume_on_read_and_discard_is_revision_checked() {
    let mut h = Harness::new(1).await;
    let plan = h.preview(false).await;
    let mut saved: Value = h.engine.db.get(PLANS, &plan.id).unwrap().unwrap();
    saved["plan"]["state"] = json!("running");
    h.engine.db.put(PLANS, &plan.id, &saved).unwrap();
    h.restart();
    let interrupted = h.engine.music_organization_plan(&plan.id).unwrap();
    assert_eq!(interrupted.state, MusicOrganizationState::ReviewRequired);
    assert!(interrupted.can_execute);
    assert!(fs::read_dir(&h.destination).unwrap().next().is_none());
    assert_eq!(
        h.engine
            .discard_music_organization(&plan.id, &plan.revision, true)
            .unwrap_err()
            .code,
        "music_organization_state"
    );
    h.engine
        .discard_music_organization(&plan.id, &interrupted.revision, true)
        .unwrap();
    assert_eq!(
        h.engine.music_organization_plan(&plan.id).unwrap().state,
        MusicOrganizationState::Discarded
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn concurrent_status_polling_never_replaces_completed_entries_with_an_old_running_snapshot() {
    let h = Harness::new(2).await;
    let plan = h.preview(false).await;
    let mut pollers = Vec::new();
    h.engine
        .execute_music_organization(&plan.id, true)
        .await
        .unwrap();
    for _ in 0..6 {
        let engine = h.engine.clone();
        let id = plan.id.clone();
        pollers.push(tokio::spawn(async move {
            for _ in 0..100 {
                let observed = engine.music_organization_plan(&id).unwrap();
                assert_ne!(observed.state, MusicOrganizationState::ReviewRequired);
                if observed.state == MusicOrganizationState::Completed {
                    assert!(observed
                        .entries
                        .iter()
                        .all(|entry| entry.state == MusicOrganizationEntryState::Completed));
                }
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        }));
    }
    for poller in pollers {
        poller.await.unwrap();
    }
    let result = wait(&h.engine, &plan.id).await;
    assert_eq!(
        result.state,
        MusicOrganizationState::Completed,
        "{:?}",
        result.job
    );
    assert_eq!(h.engine.db.list::<Value>(DESTINATIONS).unwrap().len(), 2);
}

#[tokio::test]
async fn companions_keep_exact_stems_and_skip_unrelated_physical_album_art_and_changed_membership()
{
    let h = Harness::new(2).await;
    fs::write(h.source.join("Disc 1/First 夜曲.txt"), b"exact lyrics").unwrap();
    fs::write(h.source.join("cover.jpg"), b"local cover").unwrap();
    fs::write(
        h.source.join("unrelated.flac"),
        include_bytes!("fixtures/audio/flac-16-44100.flac"),
    )
    .unwrap();
    let plan = h.preview(true).await;
    assert_eq!(
        plan.entries
            .iter()
            .filter(|entry| entry.kind == MusicOrganizationKind::Lyrics)
            .count(),
        1
    );
    assert!(!plan
        .entries
        .iter()
        .any(|entry| entry.kind == MusicOrganizationKind::Artwork));
    assert!(plan
        .warnings
        .iter()
        .any(|warning| warning.code == MusicOrganizationWarningCode::AmbiguousArtwork));
    fs::remove_file(h.source.join("unrelated.flac")).unwrap();
    let result = h.execute(&plan).await;
    assert_eq!(result.state, MusicOrganizationState::Failed);
    assert!(fs::read_dir(&h.destination).unwrap().next().is_none());
}

fn without_comments(original: &[u8]) -> Vec<u8> {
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
            let vendor = b"Music organization contract";
            let mut body = (vendor.len() as u32).to_le_bytes().to_vec();
            body.extend_from_slice(vendor);
            body.extend_from_slice(&0u32.to_le_bytes());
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

#[tokio::test]
async fn same_id_reviews_refresh_edition_facts_with_a_new_revision_and_exact_replay_stays_stable() {
    let mut h = Harness::new(1).await;
    fs::write(
        &h.files[0].path,
        without_comments(include_bytes!("fixtures/audio/flac-16-44100.flac")),
    )
    .unwrap();
    h.files = scan(&h.engine, &h.source).await;
    let review = h
        .engine
        .preview_music_recognition(&h.files[0].id, GROUP, RELEASE, TRACK)
        .await
        .unwrap();
    h.engine
        .confirm_music_recognition(&review.id, true, true)
        .await
        .unwrap();
    // Older applications confirmed these exact IDs before they retained exact
    // edition album artists and disc counts. Their valid source proof survives.
    let mut legacy: Value = h
        .engine
        .db
        .get("music_file_bindings", &h.files[0].id)
        .unwrap()
        .unwrap();
    legacy["binding"]["candidate"]["release"]["artist_name"] = Value::Null;
    legacy["binding"]["candidate"]["release"]["artist_names"] = Value::Null;
    legacy["binding"]["candidate"]["release"]["disc_count"] = Value::Null;
    let previous_revision = legacy["binding"]["revision"].as_str().unwrap().to_string();
    h.engine
        .db
        .put("music_file_bindings", &h.files[0].id, &legacy)
        .unwrap();
    let frozen = h.preview(false).await;
    let review = h
        .engine
        .preview_music_recognition(&h.files[0].id, GROUP, RELEASE, TRACK)
        .await
        .unwrap();
    assert!(!review.requires_correction);
    let fresh = h
        .engine
        .confirm_music_recognition(&review.id, true, false)
        .await
        .unwrap();
    assert_ne!(fresh.revision, previous_revision);
    assert_eq!(
        fresh.candidate.release.artist_name.as_deref(),
        Some("Edition Artist")
    );
    assert_eq!(fresh.candidate.release.disc_count, Some(2));
    let replay = h
        .engine
        .confirm_music_recognition(&review.id, true, false)
        .await
        .unwrap();
    assert_eq!(replay.id, fresh.id);
    assert_eq!(replay.revision, fresh.revision);
    assert_eq!(
        h.execute(&frozen).await.state,
        MusicOrganizationState::Failed
    );
    assert!(fs::read_dir(&h.destination).unwrap().next().is_none());
    let updated = h.preview(false).await;
    assert!(updated.entries[0]
        .relative_path
        .starts_with("Edition Artist/Edition 夜曲 (2024)/Disc 1/"));
}
