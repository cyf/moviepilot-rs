use moviepilot_core::{
    models::Job,
    music::{
        acquisition::MusicAcquisitionTarget,
        library::MusicLibraryFile,
        organization::{
            MusicOrganizationPlan, MusicOrganizationState, DEFAULT_MUSIC_NAMING_TEMPLATE,
        },
        tagging::{MusicTagPolicy, MusicTaggingCoverSource, MusicTaggingState},
    },
    vault::Vault,
    Engine, Result,
};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{fs, path::PathBuf, sync::Arc, time::Duration};
use tempfile::{tempdir, TempDir};
use wiremock::{
    matchers::{method, path},
    Mock, MockServer, ResponseTemplate,
};

const GROUP: &str = "33333333-3333-4333-8333-333333333333";
const RELEASE: &str = "22222222-2222-4222-8222-222222222222";
const OTHER_RELEASE: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
const TRACKS: [&str; 3] = [
    "44444444-4444-4444-8444-444444444444",
    "55555555-5555-4555-8555-555555555555",
    "66666666-6666-4666-8666-666666666666",
];
struct NoVault;
impl Vault for NoVault {
    fn get(&self, _: &str) -> Result<String> {
        panic!("coverage must not read credentials")
    }
    fn set(&self, _: &str, _: &str) -> Result<()> {
        panic!("coverage must not write credentials")
    }
}

async fn wait_job(engine: &Engine, id: &str) {
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let job: Job = engine.db.get("jobs", id).unwrap().unwrap();
            if job.state != "running" {
                assert_eq!(job.state, "completed", "{}", job.detail);
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
}

struct Harness {
    root: TempDir,
    engine: Arc<Engine>,
    files: Vec<MusicLibraryFile>,
    target: MusicAcquisitionTarget,
    server: MockServer,
}
impl Harness {
    async fn new(incomplete: bool) -> Self {
        let root = tempdir().unwrap();
        let source = root.path().join("downloads");
        fs::create_dir(&source).unwrap();
        let fixture = include_bytes!("fixtures/audio/flac-16-44100.flac");
        for index in 0..3 {
            fs::write(source.join(format!("track-{index}.flac")), fixture).unwrap();
        }
        let server = MockServer::start().await;
        let group = json!({"id":GROUP,"title":"Coverage album","primary-type":"Album","artist-credit":[{"name":"Artist","artist":{"id":GROUP,"name":"Artist"}}]});
        Mock::given(method("GET"))
            .and(path(format!("/ws/2/release-group/{GROUP}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(group))
            .mount(&server)
            .await;
        for release in [RELEASE, OTHER_RELEASE] {
            let track = |index: usize, position: u32| json!({"id":TRACKS[index],"title":format!("Track {index}"),"number":position.to_string(),"position":position,"length":1500,"recording":{"id":TRACKS[index]},"artist-credit":[{"name":"Artist","artist":{"id":GROUP,"name":"Artist"}}]});
            let first_tracks = if incomplete {
                vec![track(0, 1)]
            } else {
                vec![track(0, 1), track(1, 2)]
            };
            let body = json!({"id":release,"title":"Exact edition","date":"2024","release-group":{"id":GROUP},"artist-credit":[{"name":"Artist","artist":{"id":GROUP,"name":"Artist"}}],"media":[{"position":1,"format":"CD","track-count":2,"tracks":first_tracks},{"position":2,"format":"CD","track-count":1,"tracks":[track(2,1)]}]});
            Mock::given(method("GET"))
                .and(path(format!("/ws/2/release/{release}")))
                .respond_with(ResponseTemplate::new(200).set_body_json(body))
                .mount(&server)
                .await;
        }
        let engine = Engine::with_vault(&root.path().join("profile"), Arc::new(NoVault)).unwrap();
        let mut settings = engine.settings().unwrap();
        settings.musicbrainz_url = format!("{}/ws/2", server.uri());
        engine.save_settings(settings).unwrap();
        let target = engine
            .music_acquisition_target(GROUP, RELEASE)
            .await
            .unwrap();
        let job = engine
            .scan_music_library(source.to_str().unwrap())
            .await
            .unwrap();
        wait_job(&engine, &job.id).await;
        let mut files = engine.music_library(1).unwrap().files;
        files.sort_by(|left, right| left.path.cmp(&right.path));
        for (index, file) in files.iter().enumerate() {
            if incomplete && index == 1 {
                continue;
            }
            let review = engine
                .preview_music_recognition(&file.id, GROUP, RELEASE, TRACKS[index])
                .await
                .unwrap();
            engine
                .confirm_music_recognition(&review.id, true, true)
                .await
                .unwrap();
        }
        Self {
            root,
            engine,
            files,
            target,
            server,
        }
    }
    async fn organize(&self, indices: &[usize], folder: &str) -> MusicOrganizationPlan {
        let destination = self.root.path().join(folder);
        fs::create_dir_all(&destination).unwrap();
        let plan = self
            .engine
            .preview_music_organization(
                indices
                    .iter()
                    .map(|index| self.files[*index].id.clone())
                    .collect(),
                destination.to_str().unwrap(),
                DEFAULT_MUSIC_NAMING_TEMPLATE,
                false,
            )
            .await
            .unwrap();
        assert!(plan.can_execute);
        let job = self
            .engine
            .execute_music_organization(&plan.id, true)
            .await
            .unwrap();
        wait_job(&self.engine, &job.id).await;
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let plan = self.engine.music_organization_plan(&plan.id).unwrap();
                if plan.state != MusicOrganizationState::Running {
                    assert_eq!(plan.state, MusicOrganizationState::Completed);
                    return plan;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap()
    }
}

#[tokio::test]
async fn exact_multidisc_coverage_uses_receipts_deduplicates_and_survives_source_loss_and_restart()
{
    let mut h = Harness::new(false).await;
    let initial = h.engine.music_album_coverage(&h.target.id).unwrap();
    assert_eq!(initial.expected_tracks, Some(3));
    assert_eq!(initial.present_tracks, 0);
    assert_eq!(initial.missing_tracks, 3);
    assert!(initial.catalog_complete);
    assert!(!initial.complete);
    // Merely previewing organization provides no successful publication proof.
    let pending_root = h.root.path().join("preview-only");
    fs::create_dir(&pending_root).unwrap();
    h.engine
        .preview_music_organization(
            vec![h.files[0].id.clone()],
            pending_root.to_str().unwrap(),
            DEFAULT_MUSIC_NAMING_TEMPLATE,
            false,
        )
        .await
        .unwrap();
    assert_eq!(
        h.engine
            .music_album_coverage(&h.target.id)
            .unwrap()
            .present_tracks,
        0
    );
    h.organize(&[0], "library").await;
    h.organize(&[0], "second-library").await;
    let partial = h.engine.music_album_coverage(&h.target.id).unwrap();
    assert_eq!(partial.present_tracks, 1);
    assert_eq!(partial.missing_tracks, 2);
    assert!(!partial.complete);
    assert_eq!(partial.tracks[0].destinations.len(), 1);
    assert!(PathBuf::from(&partial.tracks[0].destinations[0].path)
        .starts_with(fs::canonicalize(h.root.path().join("library")).unwrap()));
    h.organize(&[1, 2], "library").await;
    let full = h.engine.music_album_coverage(&h.target.id).unwrap();
    assert!(full.complete);
    assert_eq!(full.present_tracks, 3);
    assert_eq!(
        full.tracks
            .iter()
            .map(|track| (track.disc_number, track.position))
            .collect::<Vec<_>>(),
        [(1, 1), (1, 2), (2, 1)]
    );
    let other = h
        .engine
        .music_acquisition_target(GROUP, OTHER_RELEASE)
        .await
        .unwrap();
    assert_eq!(
        h.engine
            .music_album_coverage(&other.id)
            .unwrap()
            .present_tracks,
        0
    );
    for file in &h.files {
        fs::remove_file(&file.path).unwrap();
    }
    let requests = h.server.received_requests().await.unwrap().len();
    assert!(
        h.engine
            .music_album_coverage(&h.target.id)
            .unwrap()
            .complete
    );
    h.engine = Engine::with_vault(&h.root.path().join("profile"), Arc::new(NoVault)).unwrap();
    assert!(
        h.engine
            .music_album_coverage(&h.target.id)
            .unwrap()
            .complete
    );
    assert_eq!(
        h.server.received_requests().await.unwrap().len(),
        requests,
        "coverage must use frozen identities without catalog requests"
    );
}

#[tokio::test]
async fn missing_tampered_and_same_bytes_foreign_destinations_do_not_count() {
    let h = Harness::new(false).await;
    let plan = h.organize(&[0, 1, 2], "library").await;
    assert!(
        h.engine
            .music_album_coverage(&h.target.id)
            .unwrap()
            .complete
    );
    let first = PathBuf::from(&plan.entries[0].destination);
    let original = fs::read(&first).unwrap();
    // Keep the original inode allocated while publishing equal bytes from a
    // distinct file, so filesystem ID reuse cannot make this test ambiguous.
    fs::rename(&first, first.with_extension("original")).unwrap();
    fs::write(&first, original).unwrap();
    fs::remove_file(&plan.entries[1].destination).unwrap();
    fs::write(&plan.entries[2].destination, b"unrelated changed content").unwrap();
    let coverage = h.engine.music_album_coverage(&h.target.id).unwrap();
    assert_eq!(coverage.present_tracks, 0);
    assert_eq!(coverage.missing_tracks, 3);
    assert!(!coverage.complete);
    assert!(coverage.warnings.contains(&"destination_unverified".into()));
}

#[tokio::test]
async fn legitimate_tag_generation_remains_present_and_endpoint_switch_rejects_stale_target() {
    let h = Harness::new(false).await;
    let plan = h.organize(&[0], "library").await;
    let tag = h
        .engine
        .preview_music_tagging(
            vec![plan.entries[0].id.clone()],
            MusicTagPolicy::Overwrite,
            MusicTagPolicy::Skip,
            MusicTaggingCoverSource::Local,
            None,
        )
        .await
        .unwrap();
    let job = h
        .engine
        .execute_music_tagging(&tag.id, &tag.revision, true)
        .await
        .unwrap();
    wait_job(&h.engine, &job.id).await;
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let state = h.engine.music_tagging_plan(&tag.id).unwrap();
            if state.state != MusicTaggingState::Running {
                assert_eq!(state.state, MusicTaggingState::Completed);
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    let coverage = h.engine.music_album_coverage(&h.target.id).unwrap();
    assert_eq!(coverage.present_tracks, 1);
    assert!(!coverage.complete);
    fs::remove_file(&h.files[0].path).unwrap();
    assert_eq!(
        h.engine
            .music_album_coverage(&h.target.id)
            .unwrap()
            .present_tracks,
        1
    );
    let mut settings = h.engine.settings().unwrap();
    settings.musicbrainz_url = "https://different.example/ws/2".into();
    h.engine.save_settings(settings).unwrap();
    assert!(h.engine.music_album_coverage(&h.target.id).is_err());
}

#[tokio::test]
async fn incomplete_catalog_does_not_turn_all_listed_tracks_into_a_complete_album() {
    let h = Harness::new(true).await;
    h.organize(&[0, 2], "library").await;
    let coverage = h.engine.music_album_coverage(&h.target.id).unwrap();
    assert_eq!(coverage.expected_tracks, Some(3));
    assert_eq!(coverage.present_tracks, 2);
    assert_eq!(coverage.missing_tracks, 0);
    assert!(!coverage.catalog_complete);
    assert!(!coverage.complete);
    assert!(coverage.warnings.contains(&"catalog_incomplete".into()));
}

#[tokio::test]
async fn an_unknown_total_in_a_valid_frozen_snapshot_cannot_prove_completion() {
    let h = Harness::new(false).await;
    h.organize(&[0, 1, 2], "library").await;
    assert!(
        h.engine
            .music_album_coverage(&h.target.id)
            .unwrap()
            .complete
    );
    // Seed an internally consistent older catalog snapshot with unknown total.
    // The current provider rejects absent raw counts, but the persisted public
    // model explicitly permits them and coverage must remain conservative.
    let mut unknown = h.target.clone();
    unknown.release.track_count = None;
    let mut saved: serde_json::Value = h
        .engine
        .db
        .get("music_acquisition_targets", &unknown.id)
        .unwrap()
        .unwrap();
    let endpoint = saved["endpoint"].as_str().unwrap();
    let fingerprint = hex::encode(Sha256::digest(
        serde_json::to_vec(&(1u32, &unknown, endpoint)).unwrap(),
    ));
    saved["target"] = serde_json::to_value(&unknown).unwrap();
    saved["fingerprint"] = fingerprint.into();
    h.engine
        .db
        .put("music_acquisition_targets", &unknown.id, &saved)
        .unwrap();
    let coverage = h.engine.music_album_coverage(&unknown.id).unwrap();
    assert_eq!(coverage.expected_tracks, None);
    assert_eq!(coverage.present_tracks, 3);
    assert_eq!(coverage.missing_tracks, 0);
    assert!(!coverage.catalog_complete);
    assert!(!coverage.complete);
    assert!(coverage.warnings.contains(&"catalog_total_unknown".into()));
}

#[tokio::test]
async fn destination_scan_filters_other_editions_and_sidecars_and_bounds_duplicate_receipts() {
    let h = Harness::new(false).await;
    h.organize(&[0, 1, 2], "library").await;
    let records: Vec<serde_json::Value> =
        h.engine.db.list("music_organization_destinations").unwrap();
    let original = records
        .iter()
        .find(|record| record["kind"] == "audio")
        .unwrap();
    // More than the work limit outside the selected edition/audio scope must
    // neither consume the budget nor require loading a trusted receipt.
    for index in 0..1001 {
        let mut record = original.clone();
        let id = format!("unrelated-{index:04}");
        record["id"] = id.clone().into();
        if index % 2 == 0 {
            record["release_id"] = OTHER_RELEASE.into();
        } else {
            record["kind"] = "lyrics".into();
        }
        h.engine
            .db
            .put("music_organization_destinations", &id, &record)
            .unwrap();
    }
    let full = h.engine.music_album_coverage(&h.target.id).unwrap();
    assert!(full.complete);
    assert!(full.warnings.is_empty());
    // Extra matching rows follow the genuine paths deterministically. Even
    // with all tracks proven, truncated evaluation must disclose its limit.
    for index in 0..1001 {
        let mut record = original.clone();
        let id = format!("duplicate-{index:04}");
        record["id"] = id.clone().into();
        record["path"] = format!("zzzz-{index:04}").into();
        h.engine
            .db
            .put("music_organization_destinations", &id, &record)
            .unwrap();
    }
    let limited = h.engine.music_album_coverage(&h.target.id).unwrap();
    assert_eq!(limited.present_tracks, 3);
    assert_eq!(limited.missing_tracks, 0);
    assert!(!limited.complete);
    assert!(limited.catalog_complete);
    assert!(limited.warnings.contains(&"destination_limit".into()));
}
