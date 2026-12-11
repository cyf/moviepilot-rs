//! Filesystem, SQLite and loopback-provider contracts for downloader-free video intake.
use moviepilot_core::{intake::*, models::*, vault::Vault, AppError, Engine, Result};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tempfile::{tempdir, TempDir};
use wiremock::{
    matchers::{method, path, query_param},
    Mock, MockServer, ResponseTemplate,
};

struct IntakeVault;

impl Vault for IntakeVault {
    fn get(&self, key: &str) -> Result<String> {
        match key {
            "tmdb_token" | "media_server_key" => Ok("isolated-intake-token".into()),
            _ => Err(AppError::new(
                "credentials",
                "The intake fixture has no downloader credentials.",
            )),
        }
    }

    fn set(&self, _: &str, _: &str) -> Result<()> {
        panic!("Intake must not write credentials")
    }
}

struct Fixture {
    root: TempDir,
    server: MockServer,
    engine: Arc<Engine>,
}

impl Fixture {
    async fn new() -> Self {
        let root = tempdir().unwrap();
        let server = MockServer::start().await;
        let engine =
            Engine::with_vault(&root.path().join("profile"), Arc::new(IntakeVault)).unwrap();
        for name in ["incoming", "destination", "default-library"] {
            fs::create_dir(root.path().join(name)).unwrap();
        }
        let mut settings = engine.settings().unwrap();
        settings.tmdb_url = server.uri();
        settings.library_path = root.path().join("default-library").to_string_lossy().into();
        settings.qbittorrent_url.clear();
        settings.prowlarr_url.clear();
        settings.media_server_url.clear();
        settings.language = "en".into();
        engine.save_settings(settings).unwrap();
        Self {
            root,
            server,
            engine,
        }
    }

    fn incoming(&self) -> PathBuf {
        self.root.path().join("incoming")
    }

    fn destination(&self) -> PathBuf {
        self.root.path().join("destination")
    }

    fn video(&self, name: &str) -> PathBuf {
        write(&self.incoming(), name, b"source-owned video contents")
    }

    fn source(&self) -> IntakeSource {
        self.engine
            .save_intake_source(IntakeSource {
                name: "Local videos".into(),
                source_path: self.incoming().to_string_lossy().into(),
                destination_path: self.destination().to_string_lossy().into(),
                settle_seconds: 0,
                ..Default::default()
            })
            .unwrap()
    }
}

fn write(root: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    let file = root.join(name);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, bytes).unwrap();
    file
}

fn same_path(left: &Path, right: &Path) -> bool {
    fs::canonicalize(left).unwrap() == fs::canonicalize(right).unwrap()
}

fn metadata(id: u32, title: &str, year: u32) -> Value {
    json!({
        "id": id,
        "title": title,
        "name": title,
        "original_title": title,
        "original_name": title,
        "release_date": format!("{year}-01-01"),
        "first_air_date": format!("{year}-01-01"),
        "overview": "Fixture plot",
        "vote_average": 8.0,
        "credits": {"cast": [], "crew": []},
        "external_ids": {"imdb_id": format!("tt{id:07}")}
    })
}

async fn search(server: &MockServer, kind: &str, query: &str, results: Vec<Value>) {
    Mock::given(method("GET"))
        .and(path(format!("/search/{kind}")))
        .and(query_param("query", query))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "page": 1,
            "total_pages": 1,
            "total_results": results.len(),
            "results": results
        })))
        .mount(server)
        .await;
}

async fn details(server: &MockServer, kind: &str, id: u32, title: &str, year: u32) {
    Mock::given(method("GET"))
        .and(path(format!("/{kind}/{id}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(metadata(id, title, year)))
        .mount(server)
        .await;
}

async fn episodes(server: &MockServer, id: u32, season: u32, numbers: &[u32]) {
    Mock::given(method("GET"))
        .and(path(format!("/tv/{id}/season/{season}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": 100,
            "season_number": season,
            "episodes": numbers.iter().map(|number| json!({
                "id": 100 + number,
                "season_number": season,
                "episode_number": number,
                "name": format!("Episode {number}"),
                "air_date": "2026-01-01"
            })).collect::<Vec<_>>()
        })))
        .mount(server)
        .await;
}

async fn wait_request(server: &MockServer, expected: &str) {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if server
                .received_requests()
                .await
                .unwrap()
                .iter()
                .any(|request| request.url.path() == expected)
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("Intake did not reach the expected provider request");
}

fn entries(engine: &Engine) -> Vec<IntakeEntry> {
    engine
        .intake_entries(IntakePageRequest {
            page: 1,
            page_size: 100,
            ..Default::default()
        })
        .unwrap()
        .items
}

async fn wait_job(engine: &Engine, id: &str) -> Job {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let job = engine.db.get::<Job>("jobs", id).unwrap().unwrap();
            if !["queued", "running"].contains(&job.state.as_str()) {
                return job;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("Intake job did not finish")
}

async fn scan(engine: &Arc<Engine>, source: &IntakeSource, import_existing: bool) {
    let job = engine
        .start_intake_scan(IntakeScanRequest {
            source_id: source.id.clone(),
            import_existing,
        })
        .unwrap();
    let job = wait_job(engine, &job.id).await;
    assert_eq!(job.state, "completed", "{job:?}");
}

async fn scan_stable(engine: &Arc<Engine>, source: &IntakeSource) -> Vec<IntakeEntry> {
    scan(engine, source, true).await;
    scan(engine, source, true).await;
    entries(engine)
}

async fn ready(engine: &Arc<Engine>, id: &str) -> IntakeEntry {
    let entry = engine.intake_entry(id).unwrap();
    let review = engine
        .preview_intake_match(IntakeMatchRequest {
            id: entry.id,
            revision: entry.revision,
            query: None,
            kind: None,
        })
        .await
        .unwrap();
    let media_id = review
        .recommended_id
        .unwrap_or_else(|| panic!("No unambiguous identity in {review:?}"));
    let entry = engine
        .preview_intake_organization(IntakeOrganizationRequest {
            id: review.entry_id,
            revision: review.revision,
            media_id,
            season: review.season,
            episodes: review.episodes,
        })
        .await
        .unwrap();
    assert_eq!(entry.state, IntakeState::Ready, "{entry:?}");
    assert!(entry.organization.is_some());
    entry
}

async fn execute(engine: &Arc<Engine>, entry: &IntakeEntry) -> IntakeEntry {
    let job = engine
        .execute_intake_entry(IntakeExecuteRequest {
            id: entry.id.clone(),
            revision: entry.revision.clone(),
            confirmed: true,
        })
        .unwrap();
    let job = wait_job(engine, &job.id).await;
    assert_eq!(job.state, "completed", "{job:?}");
    let result = engine.intake_entry(&entry.id).unwrap();
    assert_eq!(result.state, IntakeState::Completed, "{result:?}");
    result
}

async fn blocked_execution(engine: &Arc<Engine>, entry: &IntakeEntry) {
    match engine.execute_intake_entry(IntakeExecuteRequest {
        id: entry.id.clone(),
        revision: entry.revision.clone(),
        confirmed: true,
    }) {
        Ok(job) => {
            let job = wait_job(engine, &job.id).await;
            assert_ne!(job.state, "completed", "Unexpected successful job: {job:?}");
        }
        Err(error) => assert!(!error.code.is_empty()),
    }
    assert_ne!(
        engine.intake_entry(&entry.id).unwrap().state,
        IntakeState::Completed
    );
}

async fn movie(server: &MockServer) {
    search(
        server,
        "movie",
        "Arrival",
        vec![metadata(42, "Arrival", 2026)],
    )
    .await;
    details(server, "movie", 42, "Arrival", 2026).await;
}

fn files(root: &Path) -> Vec<PathBuf> {
    let mut result = Vec::new();
    for item in fs::read_dir(root).unwrap() {
        let item = item.unwrap();
        if item.file_type().unwrap().is_dir() {
            result.extend(files(&item.path()));
        } else {
            result.push(item.path());
        }
    }
    result.sort();
    result
}

fn revision(entry: &IntakeEntry) -> IntakeRevisionRequest {
    IntakeRevisionRequest {
        id: entry.id.clone(),
        revision: entry.revision.clone(),
    }
}

#[tokio::test]
async fn intake_reviews_and_organizes_one_bluray_disc_as_a_complete_tree() {
    let f = Fixture::new().await;
    movie(&f.server).await;
    let source = f.source();
    let disc = f.incoming().join("Arrival.2026.BluRay");
    for (name, bytes) in [
        ("BDMV/STREAM/00001.m2ts", b"main feature".as_slice()),
        ("BDMV/STREAM/00002.m2ts", b"bonus".as_slice()),
        ("BDMV/index.bdmv", b"index".as_slice()),
    ] {
        write(&disc, name, bytes);
    }
    let observed = scan_stable(&f.engine, &source).await;
    let [entry] = observed.as_slice() else {
        panic!("expected one Blu-ray intake entry");
    };
    assert!(same_path(Path::new(&entry.path), &disc));
    let reviewed = ready(&f.engine, &entry.id).await;
    assert_eq!(reviewed.organization.as_ref().unwrap().entries.len(), 3);

    write(&disc, "BDMV/index.bdmv", b"updated index");
    blocked_execution(&f.engine, &reviewed).await;
    assert!(files(&f.destination()).is_empty());

    let observed = scan_stable(&f.engine, &source).await;
    let replacement = observed
        .iter()
        .find(|entry| entry.state == IntakeState::Review)
        .unwrap();
    assert_ne!(replacement.id, reviewed.id);
    let reviewed = ready(&f.engine, &replacement.id).await;
    let completed = execute(&f.engine, &reviewed).await;
    assert_eq!(completed.library_item_ids.len(), 1);
    let organized = f.destination().join("Movies/Arrival (2026) [tmdb-42]");
    for name in [
        "BDMV/index.bdmv",
        "BDMV/STREAM/00001.m2ts",
        "BDMV/STREAM/00002.m2ts",
    ] {
        assert_eq!(
            fs::read(organized.join(name)).unwrap(),
            fs::read(disc.join(name)).unwrap()
        );
    }
    let rescanned = scan_stable(&f.engine, &source).await;
    assert_eq!(rescanned.len(), 2);
    assert_eq!(
        rescanned
            .iter()
            .filter(|entry| entry.state == IntakeState::Completed)
            .count(),
        1
    );
}

#[tokio::test]
async fn workflow_organizes_reviewed_intake_and_reports_partial_failure() {
    let fixture = Fixture::new().await;
    let original = fixture.video("Arrival.2026.1080p.mkv");
    let source = fixture.source();
    movie(&fixture.server).await;
    let discovered = scan_stable(&fixture.engine, &source).await.remove(0);
    let reviewed = ready(&fixture.engine, &discovered.id).await;
    let stale = IntakeRevisionRequest {
        id: reviewed.id.clone(),
        revision: discovered.revision,
    };
    for (entries, completed, expected) in [
        (vec![stale], false, json!(null)),
        (
            vec![
                IntakeRevisionRequest {
                    id: "missing".into(),
                    revision: "unknown".into(),
                },
                revision(&reviewed),
            ],
            true,
            json!([{"entry_id": "missing", "code": "not_found"}]),
        ),
        (vec![revision(&reviewed)], true, json!([])),
    ] {
        let workflow = fixture
            .engine
            .save_workflow(Workflow {
                name: "Organize reviewed local video".into(),
                nodes: vec![WorkflowNode {
                    id: "organize".into(),
                    name: "Organize".into(),
                    action: WorkflowAction::OrganizeIntake { entries: vec![] },
                    join: WorkflowJoin::All,
                    fail_policy: None,
                    timing: None,
                    max_attempts: 1,
                    retry_delay_seconds: 0,
                    concurrency_key: None,
                    when: String::new(),
                    inputs: [("entries".into(), serde_json::to_string(&entries).unwrap())].into(),
                }],
                ..Default::default()
            })
            .unwrap();
        let shared = fixture.engine.export_workflows().unwrap();
        assert!(!shared.contains(&reviewed.id));
        assert!(!shared.contains(&reviewed.revision));
        let result = fixture.engine.run_workflow(&workflow.id).await;
        let run = fixture
            .engine
            .workflow_runs()
            .unwrap()
            .into_iter()
            .find(|run| run.workflow_id == workflow.id)
            .unwrap();
        if completed {
            result.unwrap();
            assert_eq!(run.state, WorkflowRunState::Completed);
            let output = &run.nodes[0].output.as_ref().unwrap().value;
            assert_eq!(output["failed"], expected);
            if expected == json!([]) {
                assert_eq!(output["skipped_entry_ids"], json!([reviewed.id]));
            } else {
                assert_eq!(output["organized"][0]["entry_id"], reviewed.id);
            }
            assert_eq!(files(&fixture.destination()).len(), 1);
            assert!(original.is_file());
        } else {
            assert_eq!(run.state, WorkflowRunState::Failed, "{run:?}");
            assert!(files(&fixture.destination()).is_empty());
        }
    }
}

#[tokio::test]
async fn mixed_manual_files_have_individual_movie_and_exact_episode_identities_without_a_downloader(
) {
    let fixture = Fixture::new().await;
    let originals = [
        fixture.video("Arrival.2026.1080p/Arrival.mkv"),
        fixture.video("A Show/A.Show.S01E02E04.1080p.mkv"),
        fixture.video("Folder.Show.2026.S02.2160p/Season 02/E03-E04.mkv"),
    ];
    let subtitle = write(
        &fixture.incoming(),
        "Arrival.2026.1080p/Arrival.zh-Hans.srt",
        b"subtitle",
    );
    write(&fixture.incoming(), "unrelated.nfo", b"not a video");
    write(
        &fixture.incoming(),
        "A Show/tvshow.nfo",
        b"<tvshow><title>A Show</title><tvdbid>1234</tvdbid></tvshow>",
    );
    let source = fixture.source();
    let mut film = metadata(42, "Story of Your Life", 2026);
    film["alternative_titles"] = json!({"titles": [{"title": "Arrival"}]});
    search(&fixture.server, "movie", "Arrival", vec![film]).await;
    details(&fixture.server, "movie", 42, "Arrival", 2026).await;
    Mock::given(path("/find/1234"))
        .and(query_param("external_source", "tvdb_id"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "tv_results": [metadata(43, "A Show", 2026)]
        })))
        .expect(1)
        .mount(&fixture.server)
        .await;
    for (id, title, season, numbers) in [
        (43, "A Show", 1, vec![2, 4]),
        (44, "Folder Show", 2, vec![3, 4]),
    ] {
        if id == 44 {
            search(
                &fixture.server,
                "tv",
                title,
                vec![metadata(id, title, 2026)],
            )
            .await;
        }
        details(&fixture.server, "tv", id, title, 2026).await;
        episodes(&fixture.server, id, season, &numbers).await;
    }
    let discovered = scan_stable(&fixture.engine, &source).await;
    assert_eq!(discovered.len(), 3, "{discovered:?}");
    assert!(files(&fixture.destination()).is_empty());
    for entry in discovered {
        let planned = ready(&fixture.engine, &entry.id).await;
        assert_eq!(
            planned
                .organization
                .as_ref()
                .unwrap()
                .entries
                .iter()
                .filter(|file| file.kind == OrganizationFileKind::Video)
                .count(),
            1,
            "A mixed directory must not be assigned one shared title"
        );
        execute(&fixture.engine, &planned).await;
    }
    let library = fixture.engine.db.list::<LibraryItem>("library").unwrap();
    assert_eq!(library.len(), 3);
    for (id, season, numbers, resolution) in [(43, 1, vec![2, 4], 1080), (44, 2, vec![3, 4], 2160)]
    {
        let item = library.iter().find(|item| item.media.id == id).unwrap();
        let recognition = item.recognition.as_ref().unwrap();
        assert_eq!(recognition.season, Some(season));
        assert_eq!(recognition.episodes, numbers);
        assert_eq!(recognition.resolution, resolution);
    }
    let film = library.iter().find(|item| item.media.id == 42).unwrap();
    assert_eq!(film.recognition.as_ref().unwrap().resolution, 1080);
    assert!(film.path.ends_with(" - 1080p.mkv"));
    assert_eq!(
        fs::read(Path::new(&film.path).with_extension("zh-Hans.srt")).unwrap(),
        b"subtitle"
    );
    assert_eq!(fs::read(subtitle).unwrap(), b"subtitle");
    for original in originals {
        assert_eq!(fs::read(original).unwrap(), b"source-owned video contents");
    }
    assert!(fixture.engine.download_history().unwrap().tasks.is_empty());
    assert!(fixture
        .server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .all(|request| !request.url.path().starts_with("/api/v2/")));
}

#[tokio::test]
async fn monitoring_baselines_existing_files_and_withholds_growing_and_temporary_files() {
    let fixture = Fixture::new().await;
    fixture.video("Preexisting.2026.mkv");
    let mut source = fixture.source();
    source.monitoring_enabled = true;
    source.auto_organize = true;
    let source = fixture.engine.save_intake_source(source).unwrap();
    fixture.engine.intake_monitor_tick().await.unwrap();
    fixture.engine.intake_monitor_tick().await.unwrap();
    let baseline = entries(&fixture.engine);
    assert_eq!(baseline.len(), 1);
    assert_eq!(baseline[0].state, IntakeState::Baseline);
    assert!(fixture.server.received_requests().await.unwrap().is_empty());

    let growing = fixture.video("Arrival.2026.2160p/Arrival.mkv");
    write(&fixture.incoming(), "Partial.2026.mkv.!qB", b"partial");
    write(&fixture.incoming(), "Temporary.2026.part", b"partial");
    movie(&fixture.server).await;
    fixture.engine.intake_monitor_tick().await.unwrap();
    assert!(files(&fixture.destination()).is_empty());
    fs::write(&growing, b"a different and still growing source video").unwrap();
    fixture.engine.intake_monitor_tick().await.unwrap();
    assert!(files(&fixture.destination()).is_empty());
    fixture.engine.intake_monitor_tick().await.unwrap();
    let completed = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let found = entries(&fixture.engine).into_iter().find(|entry| {
                same_path(Path::new(&entry.path), &growing) && entry.state == IntakeState::Completed
            });
            if let Some(entry) = found {
                return entry;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("The settled watched movie was not organized");
    let observed = entries(&fixture.engine);
    assert_eq!(
        observed
            .iter()
            .filter(|entry| entry.state != IntakeState::Skipped)
            .count(),
        2
    );
    assert!(
        observed
            .iter()
            .all(|entry| !entry.path.contains("Partial") && !entry.path.contains("Temporary")),
        "Temporary files must never enter the intake queue"
    );
    assert_eq!(
        fs::read(&growing).unwrap(),
        b"a different and still growing source video"
    );
    let count = fixture.server.received_requests().await.unwrap().len();
    let _ = wait_job(&fixture.engine, completed.job_id.as_ref().unwrap()).await;
    fixture.engine.intake_monitor_tick().await.unwrap();
    assert_eq!(
        fixture.server.received_requests().await.unwrap().len(),
        count
    );
    let profile = fixture.engine.root.clone();
    drop(fixture.engine);
    let reopened = Engine::with_vault(&profile, Arc::new(IntakeVault)).unwrap();
    reopened.intake_monitor_tick().await.unwrap();
    assert_eq!(
        reopened.intake_entry(&completed.id).unwrap().state,
        IntakeState::Completed
    );
    let library = reopened.db.list::<LibraryItem>("library").unwrap();
    assert_eq!(library.len(), 1);
    assert_eq!(library[0].recognition.as_ref().unwrap().resolution, 2160);
    assert!(library[0].path.ends_with(" - 2160p.mkv"));
    assert_eq!(reopened.intake_sources().unwrap()[0].id, source.id);
    assert_eq!(
        fixture.server.received_requests().await.unwrap().len(),
        count
    );
}

#[tokio::test]
async fn ambiguous_candidates_require_a_review_and_unlisted_or_foreign_metadata_is_rejected() {
    let fixture = Fixture::new().await;
    fixture.video("Dune.mkv");
    let source = fixture.source();
    search(
        &fixture.server,
        "movie",
        "Dune",
        vec![metadata(1, "Dune", 1984), metadata(2, "Dune", 2021)],
    )
    .await;
    let entry = scan_stable(&fixture.engine, &source).await.remove(0);
    let review = fixture
        .engine
        .preview_intake_match(IntakeMatchRequest {
            id: entry.id.clone(),
            revision: entry.revision,
            query: None,
            kind: None,
        })
        .await
        .unwrap();
    assert!(review.recommended_id.is_none());
    assert_eq!(review.candidates.len(), 2);
    assert!(files(&fixture.destination()).is_empty());
    assert!(fixture
        .engine
        .preview_intake_organization(IntakeOrganizationRequest {
            id: entry.id.clone(),
            revision: review.revision.clone(),
            media_id: 999,
            season: None,
            episodes: vec![],
        })
        .await
        .is_err());
    Mock::given(method("GET"))
        .and(path("/movie/2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(metadata(
            999,
            "Foreign title",
            2021,
        )))
        .mount(&fixture.server)
        .await;
    let current = fixture.engine.intake_entry(&entry.id).unwrap();
    assert!(fixture
        .engine
        .preview_intake_organization(IntakeOrganizationRequest {
            id: entry.id,
            revision: current.revision,
            media_id: 2,
            season: None,
            episodes: vec![],
        })
        .await
        .is_err());
    assert!(fixture
        .engine
        .db
        .list::<LibraryItem>("library")
        .unwrap()
        .is_empty());
    assert!(files(&fixture.destination()).is_empty());
}

#[tokio::test]
async fn incomplete_metadata_pages_never_authorize_an_automatic_identity() {
    let fixture = Fixture::new().await;
    fixture.video("Arrival.2026.mkv");
    let source = fixture.source();
    for page_number in 1..=4 {
        let candidate = if page_number == 1 {
            metadata(42, "Arrival", 2026)
        } else if page_number == 4 {
            metadata(43, "Arrival", 2026)
        } else {
            metadata(100 + page_number, "Unrelated", 2026)
        };
        Mock::given(method("GET"))
            .and(path("/search/movie"))
            .and(query_param("page", page_number.to_string()))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "page": page_number, "total_pages": 4, "total_results": 4,
                "results": [candidate]
            })))
            .mount(&fixture.server)
            .await;
    }
    let entry = scan_stable(&fixture.engine, &source).await.remove(0);
    let review = fixture
        .engine
        .preview_intake_match(IntakeMatchRequest {
            id: entry.id,
            revision: entry.revision,
            query: None,
            kind: None,
        })
        .await
        .unwrap();
    assert!(
        review.recommended_id.is_none(),
        "Unseen pages can contain another exact identity: {review:?}"
    );
    assert!(
        review.truncated
            || review
                .candidates
                .iter()
                .filter(|media| media.title == "Arrival")
                .count()
                == 2
    );
    assert!(files(&fixture.destination()).is_empty());
}

#[tokio::test]
async fn one_files_conflicting_identity_hints_do_not_block_other_videos_in_the_same_source() {
    let fixture = Fixture::new().await;
    fixture.video("Arrival.2026.mkv");
    let invalid = fixture.video("Conflicting.2026.[tmdb-1].[tmdb-2].mkv");
    let source = fixture.source();
    movie(&fixture.server).await;
    let observed = scan_stable(&fixture.engine, &source).await;
    assert_eq!(observed.len(), 2);
    let bad = observed
        .iter()
        .find(|entry| same_path(Path::new(&entry.path), &invalid))
        .unwrap();
    assert_eq!(bad.state, IntakeState::Review);
    assert!(
        bad.error.is_some(),
        "Conflicting IDs need an actionable review error"
    );
    let good = observed.iter().find(|entry| entry.id != bad.id).unwrap();
    let planned = ready(&fixture.engine, &good.id).await;
    execute(&fixture.engine, &planned).await;
    assert_eq!(
        fixture
            .engine
            .db
            .list::<LibraryItem>("library")
            .unwrap()
            .len(),
        1
    );
    assert_eq!(fs::read(invalid).unwrap(), b"source-owned video contents");
}

#[tokio::test]
async fn source_configuration_rejects_overlap_and_nested_watched_roots() {
    let fixture = Fixture::new().await;
    for (source_path, destination_path) in [
        (fixture.incoming(), fixture.incoming()),
        (
            fixture.incoming(),
            fixture.incoming().join("nested-library"),
        ),
        (
            fixture.destination().join("nested-source"),
            fixture.destination(),
        ),
    ] {
        fs::create_dir_all(&source_path).unwrap();
        fs::create_dir_all(&destination_path).unwrap();
        assert!(fixture
            .engine
            .save_intake_source(IntakeSource {
                name: "Overlapping".into(),
                source_path: source_path.to_string_lossy().into(),
                destination_path: destination_path.to_string_lossy().into(),
                ..Default::default()
            })
            .is_err());
    }
    assert!(fixture.engine.intake_sources().unwrap().is_empty());
    let source = fixture.source();
    let nested = fixture.incoming().join("nested-source");
    fs::create_dir_all(&nested).unwrap();
    assert!(fixture
        .engine
        .save_intake_source(IntakeSource {
            name: "Nested watched source".into(),
            source_path: nested.to_string_lossy().into(),
            destination_path: fixture.destination().to_string_lossy().into(),
            ..Default::default()
        })
        .is_err());
    let mut stale = source.clone();
    stale.name = "Changed".into();
    fixture.engine.save_intake_source(stale).unwrap();
    assert!(fixture.engine.save_intake_source(source.clone()).is_err());
    assert!(fixture
        .engine
        .delete_intake_source(&source.id, &source.revision)
        .is_err());
}

#[tokio::test]
async fn a_long_manual_settling_interval_does_not_block_another_sources_scan() {
    let fixture = Fixture::new().await;
    fixture.video("Slow.2026.mkv");
    let mut slow = fixture.source();
    slow.settle_seconds = 3600;
    let slow = fixture.engine.save_intake_source(slow).unwrap();
    let other_incoming = fixture.root.path().join("other-incoming");
    let other_destination = fixture.root.path().join("other-destination");
    write(&other_incoming, "Fast.2026.mkv", b"another source video");
    fs::create_dir(&other_destination).unwrap();
    let fast = fixture
        .engine
        .save_intake_source(IntakeSource {
            name: "Independent fast source".into(),
            source_path: other_incoming.to_string_lossy().into(),
            destination_path: other_destination.to_string_lossy().into(),
            settle_seconds: 0,
            ..Default::default()
        })
        .unwrap();
    let slow_job = fixture
        .engine
        .start_intake_scan(IntakeScanRequest {
            source_id: slow.id.clone(),
            import_existing: true,
        })
        .unwrap();
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if entries(&fixture.engine)
                .iter()
                .any(|entry| entry.source_id == slow.id && entry.state == IntakeState::Settling)
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("The first manual source observation was not published");
    // The first observation may still be completing its short filesystem scan.
    // Only its settling delay must release the shared scan permit.
    let fast_job = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            match fixture.engine.start_intake_scan(IntakeScanRequest {
                source_id: fast.id.clone(),
                import_existing: true,
            }) {
                Ok(job) => return Ok(job),
                Err(error) if error.code == "busy" => {
                    tokio::time::sleep(Duration::from_millis(10)).await
                }
                Err(error) => return Err(error),
            }
        }
    })
    .await;
    let fast_job = match fast_job {
        Ok(Ok(job)) => job,
        failure => {
            fixture.engine.cancel_job(&slow_job.id).unwrap();
            panic!("A sleeping source must not hold the shared scan gate: {failure:?}");
        }
    };
    let fast_result = tokio::time::timeout(
        Duration::from_secs(3),
        wait_job(&fixture.engine, &fast_job.id),
    )
    .await;
    let slow_state = fixture
        .engine
        .db
        .get::<Job>("jobs", &slow_job.id)
        .unwrap()
        .unwrap()
        .state;
    fixture.engine.cancel_job(&slow_job.id).unwrap();
    let cancelled = wait_job(&fixture.engine, &slow_job.id).await;
    assert_eq!(cancelled.state, "cancelled");
    assert_eq!(
        slow_state, "running",
        "The fast source must finish before the slow source's interval"
    );
    assert_eq!(
        fast_result
            .expect("The independent source scan was starved")
            .state,
        "completed"
    );
    assert!(entries(&fixture.engine)
        .iter()
        .any(|entry| entry.source_id == fast.id && entry.state == IntakeState::Review));
    assert!(files(&other_destination).is_empty());
}

#[tokio::test]
async fn changed_files_and_replaced_roots_cannot_execute_an_accepted_preview() {
    for change in ["file", "source-root", "destination-root"] {
        let fixture = Fixture::new().await;
        let original = fixture.video("Arrival.2026.mkv");
        let source = fixture.source();
        movie(&fixture.server).await;
        let entry = scan_stable(&fixture.engine, &source).await.remove(0);
        let planned = ready(&fixture.engine, &entry.id).await;
        if change == "source-root" {
            fs::rename(
                fixture.incoming(),
                fixture.root.path().join("original-incoming"),
            )
            .unwrap();
            fs::create_dir(fixture.incoming()).unwrap();
            fs::write(&original, b"source-owned video contents").unwrap();
        } else if change == "destination-root" {
            fs::rename(
                fixture.destination(),
                fixture.root.path().join("original-destination"),
            )
            .unwrap();
            fs::create_dir(fixture.destination()).unwrap();
        } else {
            fs::write(&original, b"changed after review").unwrap();
        }
        blocked_execution(&fixture.engine, &planned).await;
        assert!(fixture
            .engine
            .db
            .list::<LibraryItem>("library")
            .unwrap()
            .is_empty());
        assert!(files(&fixture.destination()).is_empty());
        assert!(original.exists());
    }
}

#[tokio::test]
async fn source_and_naming_configuration_changes_invalidate_ready_plans() {
    for change_source in [false, true] {
        let fixture = Fixture::new().await;
        fixture.video("Arrival.2026.mkv");
        let mut source = fixture.source();
        movie(&fixture.server).await;
        let entry = scan_stable(&fixture.engine, &source).await.remove(0);
        let planned = ready(&fixture.engine, &entry.id).await;
        if change_source {
            source.name = "Reviewed source settings changed".into();
            fixture.engine.save_intake_source(source).unwrap();
        } else {
            let mut settings = fixture.engine.settings().unwrap();
            settings.naming.movie = "Movies/Changed/{{title}}{{fileExt}}".into();
            fixture.engine.save_settings(settings).unwrap();
        }
        blocked_execution(&fixture.engine, &planned).await;
        assert!(fixture
            .engine
            .db
            .list::<LibraryItem>("library")
            .unwrap()
            .is_empty());
        assert!(files(&fixture.destination()).is_empty());
    }
}

#[tokio::test]
async fn racing_destination_collisions_preserve_both_files_and_skipped_entries_do_not_reappear() {
    let fixture = Fixture::new().await;
    let original = fixture.video("Arrival.2026.mkv");
    let source = fixture.source();
    movie(&fixture.server).await;
    let entry = scan_stable(&fixture.engine, &source).await.remove(0);
    let planned = ready(&fixture.engine, &entry.id).await;
    let destination = &planned.organization.as_ref().unwrap().entries[0].destination;
    fs::create_dir_all(Path::new(destination).parent().unwrap()).unwrap();
    fs::write(destination, b"unrelated existing library file").unwrap();
    blocked_execution(&fixture.engine, &planned).await;
    assert_eq!(
        fs::read(destination).unwrap(),
        b"unrelated existing library file"
    );
    assert_eq!(fs::read(original).unwrap(), b"source-owned video contents");
    assert!(fixture
        .engine
        .db
        .list::<LibraryItem>("library")
        .unwrap()
        .is_empty());
    let current = fixture.engine.intake_entry(&entry.id).unwrap();
    let skipped = fixture
        .engine
        .skip_intake_entry(revision(&current))
        .unwrap();
    assert_eq!(skipped.state, IntakeState::Skipped);
    scan_stable(&fixture.engine, &source).await;
    assert_eq!(entries(&fixture.engine).len(), 1);
    assert_eq!(
        fixture.engine.intake_entry(&entry.id).unwrap().state,
        IntakeState::Skipped
    );
}

#[tokio::test]
async fn explicit_confirmation_and_revision_are_required_and_generic_organization_cannot_bypass_intake(
) {
    let fixture = Fixture::new().await;
    fixture.video("Arrival.2026.mkv");
    let source = fixture.source();
    movie(&fixture.server).await;
    let entry = scan_stable(&fixture.engine, &source).await.remove(0);
    let planned = ready(&fixture.engine, &entry.id).await;
    assert!(fixture
        .engine
        .execute_intake_entry(IntakeExecuteRequest {
            id: planned.id.clone(),
            revision: planned.revision.clone(),
            confirmed: false,
        })
        .is_err());
    assert!(fixture
        .engine
        .execute_intake_entry(IntakeExecuteRequest {
            id: planned.id.clone(),
            revision: entry.revision,
            confirmed: true,
        })
        .is_err());
    assert!(fixture
        .engine
        .execute_organization(&planned.organization.as_ref().unwrap().id)
        .await
        .is_err());
    assert!(files(&fixture.destination()).is_empty());
    execute(&fixture.engine, &planned).await;
    assert_eq!(
        fixture
            .engine
            .db
            .list::<LibraryItem>("library")
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn cancellation_interrupts_a_metadata_read_before_any_files_are_published() {
    let fixture = Fixture::new().await;
    let original = fixture.video("Arrival.2026.mkv");
    let source = fixture.source();
    let entry = scan_stable(&fixture.engine, &source).await.remove(0);
    Mock::given(method("GET")).and(path("/search/movie"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "page": 1, "total_pages": 1, "total_results": 1, "results": [metadata(42, "Arrival", 2026)]
        })).set_delay(Duration::from_secs(5)))
        .mount(&fixture.server).await;
    let engine = fixture.engine.clone();
    let task = tokio::spawn(async move {
        engine
            .preview_intake_match(IntakeMatchRequest {
                id: entry.id,
                revision: entry.revision,
                query: None,
                kind: None,
            })
            .await
    });
    wait_request(&fixture.server, "/search/movie").await;
    let job = fixture
        .engine
        .db
        .list::<Job>("jobs")
        .unwrap()
        .into_iter()
        .find(|job| job.state == "running" && job.kind.starts_with("intake"))
        .unwrap();
    fixture.engine.cancel_job(&job.id).unwrap();
    let result = tokio::time::timeout(Duration::from_secs(2), task)
        .await
        .expect("Cancellation must not wait for the metadata response")
        .unwrap();
    assert_eq!(result.unwrap_err().code, "cancelled");
    assert!(files(&fixture.destination()).is_empty());
    assert_eq!(fs::read(original).unwrap(), b"source-owned video contents");
}

#[tokio::test]
async fn source_or_configuration_changes_during_metadata_reads_cannot_publish_a_stale_review() {
    for change_source in [false, true] {
        let fixture = Fixture::new().await;
        fixture.video("Arrival.2026.mkv");
        let mut source = fixture.source();
        let entry = scan_stable(&fixture.engine, &source).await.remove(0);
        Mock::given(method("GET"))
            .and(path("/search/movie"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({
                        "page": 1, "total_pages": 1, "total_results": 1,
                        "results": [metadata(42, "Arrival", 2026)]
                    }))
                    .set_delay(Duration::from_millis(300)),
            )
            .mount(&fixture.server)
            .await;
        let engine = fixture.engine.clone();
        let id = entry.id.clone();
        let task = tokio::spawn(async move {
            engine
                .preview_intake_match(IntakeMatchRequest {
                    id: entry.id,
                    revision: entry.revision,
                    query: None,
                    kind: None,
                })
                .await
        });
        wait_request(&fixture.server, "/search/movie").await;
        if change_source {
            source.name = "Changed during metadata lookup".into();
            fixture.engine.save_intake_source(source).unwrap();
        } else {
            let mut settings = fixture.engine.settings().unwrap();
            settings.language = "zh-Hans".into();
            fixture.engine.save_settings(settings).unwrap();
        }
        assert_eq!(task.await.unwrap().unwrap_err().code, "intake_changed");
        assert!(fixture
            .engine
            .intake_entry(&id)
            .unwrap()
            .match_review
            .is_none());
        assert!(files(&fixture.destination()).is_empty());
    }
}

#[tokio::test]
async fn monitoring_without_automatic_organization_never_authorizes_writes() {
    let fixture = Fixture::new().await;
    fixture.video("Arrival.2026.mkv");
    let mut source = fixture.source();
    source.monitoring_enabled = true;
    source.import_existing = true;
    fixture.engine.save_intake_source(source).unwrap();
    fixture.engine.intake_monitor_tick().await.unwrap();
    fixture.engine.intake_monitor_tick().await.unwrap();
    let entry = entries(&fixture.engine).remove(0);
    assert_eq!(entry.state, IntakeState::Review);
    assert!(fixture.server.received_requests().await.unwrap().is_empty());
    movie(&fixture.server).await;
    ready(&fixture.engine, &entry.id).await;
    fixture.engine.intake_monitor_tick().await.unwrap();
    let current = fixture.engine.intake_entry(&entry.id).unwrap();
    assert_eq!(current.state, IntakeState::Ready);
    assert!(files(&fixture.destination()).is_empty());
    execute(&fixture.engine, &current).await;
}

#[tokio::test]
async fn watched_authentication_failures_are_persisted_for_review_and_do_not_retry_forever() {
    let fixture = Fixture::new().await;
    fixture.video("Arrival.2026.mkv");
    let mut source = fixture.source();
    source.monitoring_enabled = true;
    source.auto_organize = true;
    source.import_existing = true;
    fixture.engine.save_intake_source(source).unwrap();
    Mock::given(method("GET"))
        .and(path("/search/movie"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&fixture.server)
        .await;
    fixture.engine.intake_monitor_tick().await.unwrap();
    fixture.engine.intake_monitor_tick().await.unwrap();
    let failed = entries(&fixture.engine).remove(0);
    assert_eq!(failed.state, IntakeState::Review);
    assert!(
        failed.error.is_some(),
        "The queue must expose the authentication failure"
    );
    let requests = fixture.server.received_requests().await.unwrap().len();
    assert!(requests > 0);
    fixture.engine.intake_monitor_tick().await.unwrap();
    fixture.engine.intake_monitor_tick().await.unwrap();
    assert_eq!(
        fixture.server.received_requests().await.unwrap().len(),
        requests
    );
    let profile = fixture.engine.root.clone();
    drop(fixture.engine);
    let reopened = Engine::with_vault(&profile, Arc::new(IntakeVault)).unwrap();
    reopened.intake_monitor_tick().await.unwrap();
    let retained = reopened.intake_entry(&failed.id).unwrap();
    assert!(retained.error.is_some());
    assert_eq!(
        fixture.server.received_requests().await.unwrap().len(),
        requests
    );
    let retried = reopened.retry_intake_entry(revision(&retained)).unwrap();
    assert!(retried.error.is_none());
    assert_ne!(retried.revision, retained.revision);
    assert!(files(&fixture.root.path().join("destination")).is_empty());
}

#[tokio::test]
async fn tv_organization_requires_exact_existing_episodes_before_creating_any_destinations() {
    let fixture = Fixture::new().await;
    let original = fixture.video("A.Show.S01E02E04.mkv");
    let mut settings = fixture.engine.settings().unwrap();
    settings.naming.tv =
        "{{title}}/{{season_fmt}}/{{season_episode}} - {{episode_title}}{{fileExt}}".into();
    fixture.engine.save_settings(settings).unwrap();
    let source = fixture.source();
    search(
        &fixture.server,
        "tv",
        "A Show",
        vec![metadata(43, "A Show", 2026)],
    )
    .await;
    details(&fixture.server, "tv", 43, "A Show", 2026).await;
    episodes(&fixture.server, 43, 1, &[2, 4]).await;
    episodes(&fixture.server, 43, 2, &[3]).await;
    let entry = scan_stable(&fixture.engine, &source).await.remove(0);
    let review = fixture
        .engine
        .preview_intake_match(IntakeMatchRequest {
            id: entry.id.clone(),
            revision: entry.revision,
            query: None,
            kind: None,
        })
        .await
        .unwrap();
    for (season, episodes) in [(None, vec![2]), (Some(1), vec![]), (Some(1), vec![2, 999])] {
        let current = fixture.engine.intake_entry(&entry.id).unwrap();
        assert!(fixture
            .engine
            .preview_intake_organization(IntakeOrganizationRequest {
                id: entry.id.clone(),
                revision: current.revision,
                media_id: review.recommended_id.unwrap(),
                season,
                episodes,
            })
            .await
            .is_err());
    }
    assert!(files(&fixture.destination()).is_empty());
    let current = fixture.engine.intake_entry(&entry.id).unwrap();
    let planned = fixture
        .engine
        .preview_intake_organization(IntakeOrganizationRequest {
            id: entry.id,
            revision: current.revision,
            media_id: review.recommended_id.unwrap(),
            season: Some(2),
            episodes: vec![3],
        })
        .await
        .unwrap();
    let video = &planned.organization.as_ref().unwrap().entries[0];
    let destination = Path::new(&video.destination);
    assert!(
        destination.ends_with("A Show/S02/S02E03 - Episode 3.mkv"),
        "{destination:?}"
    );
    assert!(!destination.exists());
    execute(&fixture.engine, &planned).await;
    assert_eq!(fs::read(destination).unwrap(), fs::read(original).unwrap());
}

#[tokio::test]
async fn external_destination_items_survive_default_scans_and_count_as_live_subscription_coverage()
{
    let fixture = Fixture::new().await;
    fixture.video("Arrival.2026.mkv");
    let source = fixture.source();
    movie(&fixture.server).await;
    let entry = scan_stable(&fixture.engine, &source).await.remove(0);
    let planned = ready(&fixture.engine, &entry.id).await;
    execute(&fixture.engine, &planned).await;
    let item = fixture
        .engine
        .db
        .list::<LibraryItem>("library")
        .unwrap()
        .remove(0);
    assert!(fs::canonicalize(&item.path)
        .unwrap()
        .starts_with(fs::canonicalize(fixture.destination()).unwrap()));
    assert!(!fs::canonicalize(&item.path)
        .unwrap()
        .starts_with(fs::canonicalize(fixture.engine.settings().unwrap().library_path).unwrap()));
    let subscription: Subscription = serde_json::from_value(json!({
        "id": "", "media": item.media, "query": "Arrival", "min_seeders": 0,
        "required": "", "excluded": "", "enabled": false, "last_run": null
    }))
    .unwrap();
    fixture.engine.save_subscription(subscription).unwrap();
    assert_eq!(
        fixture.engine.subscription_progress().await.unwrap()[0].available,
        1
    );
    fixture.engine.scan_library().await.unwrap();
    assert_eq!(
        fixture.engine.subscription_progress().await.unwrap()[0].available,
        1
    );
    assert_eq!(
        fixture.engine.db.list::<LibraryItem>("library").unwrap()[0].id,
        item.id
    );
    let original_destination = fixture.destination();
    fs::rename(
        &original_destination,
        fixture.root.path().join("original-destination"),
    )
    .unwrap();
    fs::create_dir(&original_destination).unwrap();
    let replacement = Path::new(&item.path);
    fs::create_dir_all(replacement.parent().unwrap()).unwrap();
    fs::write(replacement, b"unowned replacement movie").unwrap();
    assert_eq!(
        fixture.engine.subscription_progress().await.unwrap()[0].available,
        0
    );
    assert_eq!(fs::read(replacement).unwrap(), b"unowned replacement movie");
}

#[tokio::test]
async fn baseline_files_can_be_explicitly_imported_and_retried_after_a_provider_failure() {
    let fixture = Fixture::new().await;
    let original = fixture.video("Arrival.2026.mkv");
    let mut source = fixture.source();
    source.monitoring_enabled = true;
    let source = fixture.engine.save_intake_source(source).unwrap();
    fixture.engine.intake_monitor_tick().await.unwrap();
    assert_eq!(entries(&fixture.engine)[0].state, IntakeState::Baseline);
    let entry = scan_stable(&fixture.engine, &source).await.remove(0);
    assert_eq!(entry.state, IntakeState::Review);
    Mock::given(method("GET"))
        .and(path("/search/movie"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&fixture.server)
        .await;
    assert!(fixture
        .engine
        .preview_intake_match(IntakeMatchRequest {
            id: entry.id.clone(),
            revision: entry.revision,
            query: None,
            kind: None,
        })
        .await
        .is_err());
    assert!(files(&fixture.destination()).is_empty());
    fixture.server.reset().await;
    movie(&fixture.server).await;
    let current = fixture.engine.intake_entry(&entry.id).unwrap();
    let retry = fixture
        .engine
        .retry_intake_entry(revision(&current))
        .unwrap();
    let planned = ready(&fixture.engine, &retry.id).await;
    execute(&fixture.engine, &planned).await;
    assert_eq!(fs::read(original).unwrap(), b"source-owned video contents");
    assert_eq!(
        fixture
            .engine
            .db
            .list::<LibraryItem>("library")
            .unwrap()
            .len(),
        1
    );
}

fn directory_link(target: &Path, link: &Path) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let output = std::process::Command::new("cmd.exe")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .creation_flags(0x08000000)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
}

fn remove_directory_link(link: &Path) {
    #[cfg(windows)]
    fs::remove_dir(link).unwrap();
    #[cfg(unix)]
    fs::remove_file(link).unwrap();
}

#[tokio::test]
async fn source_links_are_rejected_and_linked_descendants_are_never_imported_or_executed() {
    let fixture = Fixture::new().await;
    let original = fixture.video("Safe/Arrival.2026.mkv");
    let outside = fixture.root.path().join("outside");
    write(&outside, "Outside.2026.mkv", b"outside video");
    let link = fixture.incoming().join("linked");
    directory_link(&outside, &link);
    assert!(fixture
        .engine
        .save_intake_source(IntakeSource {
            name: "Linked source".into(),
            source_path: link.to_string_lossy().into(),
            destination_path: fixture.destination().to_string_lossy().into(),
            ..Default::default()
        })
        .is_err());
    let source = fixture.source();
    movie(&fixture.server).await;
    let found = scan_stable(&fixture.engine, &source).await;
    assert_eq!(found.len(), 1);
    assert!(same_path(Path::new(&found[0].path), &original));
    let planned = ready(&fixture.engine, &found[0].id).await;
    let old_parent = fixture.root.path().join("original-safe");
    let original_parent = original.parent().unwrap();
    fs::rename(original_parent, &old_parent).unwrap();
    directory_link(&old_parent, original_parent);
    blocked_execution(&fixture.engine, &planned).await;
    assert!(files(&fixture.destination()).is_empty());
    assert_eq!(
        fs::read(old_parent.join("Arrival.2026.mkv")).unwrap(),
        b"source-owned video contents"
    );
    assert_eq!(
        fs::read(outside.join("Outside.2026.mkv")).unwrap(),
        b"outside video"
    );
    remove_directory_link(original_parent);
    remove_directory_link(&link);
}

#[tokio::test]
async fn interrupted_execution_recovers_for_explicit_review_without_automatic_replay() {
    let fixture = Fixture::new().await;
    let original = fixture.video("Arrival.2026.mkv");
    let source = fixture.source();
    movie(&fixture.server).await;
    let entry = scan_stable(&fixture.engine, &source).await.remove(0);
    let planned = ready(&fixture.engine, &entry.id).await;
    // A crash fixture retains the real native preview and its serialized journals.
    let mut interrupted: Value = fixture
        .engine
        .db
        .get("intake_entries", &entry.id)
        .unwrap()
        .unwrap();
    interrupted["entry"]["state"] = json!("running");
    fixture
        .engine
        .db
        .put("intake_entries", &entry.id, &interrupted)
        .unwrap();
    let profile = fixture.engine.root.clone();
    drop(fixture.engine);
    let reopened = Engine::with_vault(&profile, Arc::new(IntakeVault)).unwrap();
    let recovered = reopened.intake_entry(&entry.id).unwrap();
    assert_eq!(recovered.state, IntakeState::Review);
    assert_eq!(recovered.error.as_ref().unwrap().code, "intake_interrupted");
    assert_eq!(
        recovered.organization.as_ref().unwrap().id,
        planned.organization.as_ref().unwrap().id
    );
    reopened.intake_monitor_tick().await.unwrap();
    assert!(files(&fixture.root.path().join("destination")).is_empty());
    let retry = reopened.retry_intake_entry(revision(&recovered)).unwrap();
    assert_eq!(retry.state, IntakeState::Ready);
    execute(&reopened, &retry).await;
    assert_eq!(fs::read(original).unwrap(), b"source-owned video contents");
    assert_eq!(reopened.db.list::<LibraryItem>("library").unwrap().len(), 1);
}

#[tokio::test]
async fn scrape_and_refresh_failures_keep_organized_files_and_allow_a_journaled_retry() {
    for failure in ["scrape", "refresh"] {
        let fixture = Fixture::new().await;
        let original = fixture.video("Arrival.2026.mkv");
        let mut source = fixture.source();
        source.scrape = failure == "scrape";
        source.refresh_media_servers = failure == "refresh";
        let source = fixture.engine.save_intake_source(source).unwrap();
        let mut settings = fixture.engine.settings().unwrap();
        if failure == "refresh" {
            settings.media_server_url = fixture.server.uri();
            fixture.engine.save_settings(settings).unwrap();
        }
        movie(&fixture.server).await;
        let entry = scan_stable(&fixture.engine, &source).await.remove(0);
        let planned = ready(&fixture.engine, &entry.id).await;
        fixture.server.reset().await;
        if failure == "scrape" {
            Mock::given(method("GET"))
                .and(path("/movie/42"))
                .respond_with(ResponseTemplate::new(401))
                .mount(&fixture.server)
                .await;
        } else {
            Mock::given(method("POST"))
                .and(path("/Library/Refresh"))
                .respond_with(ResponseTemplate::new(401))
                .mount(&fixture.server)
                .await;
        }
        blocked_execution(&fixture.engine, &planned).await;
        let library = fixture.engine.db.list::<LibraryItem>("library").unwrap();
        assert_eq!(
            library.len(),
            1,
            "A {failure} error must preserve the successful file phase"
        );
        let destination = &library[0].path;
        assert_eq!(
            fs::read(destination).unwrap(),
            b"source-owned video contents"
        );
        assert_eq!(fs::read(&original).unwrap(), b"source-owned video contents");
        fixture.server.reset().await;
        details(&fixture.server, "movie", 42, "Arrival", 2026).await;
        Mock::given(method("POST"))
            .and(path("/Library/Refresh"))
            .respond_with(ResponseTemplate::new(204))
            .mount(&fixture.server)
            .await;
        let failed = fixture.engine.intake_entry(&entry.id).unwrap();
        let retry = fixture
            .engine
            .retry_intake_entry(revision(&failed))
            .unwrap();
        execute(&fixture.engine, &retry).await;
        assert_eq!(
            fixture
                .engine
                .db
                .list::<LibraryItem>("library")
                .unwrap()
                .len(),
            1
        );
        if failure == "scrape" {
            assert!(
                fs::read_to_string(Path::new(destination).with_extension("nfo"))
                    .unwrap()
                    .contains("tt0000042")
            );
        }
    }
}

#[tokio::test]
async fn batch_scraping_uses_the_intake_destination_when_no_global_library_is_configured() {
    let fixture = Fixture::new().await;
    let original = fixture.video("Arrival.2026.mkv");
    let source = fixture.source();
    movie(&fixture.server).await;
    let entry = scan_stable(&fixture.engine, &source).await.remove(0);
    let planned = ready(&fixture.engine, &entry.id).await;
    execute(&fixture.engine, &planned).await;
    let item = fixture
        .engine
        .db
        .list::<LibraryItem>("library")
        .unwrap()
        .remove(0);
    let sidecar = Path::new(&item.path).with_extension("nfo");
    assert!(!sidecar.exists());
    let mut settings = fixture.engine.settings().unwrap();
    settings.library_path.clear();
    fixture.engine.save_settings(settings).unwrap();

    let batch = fixture
        .engine
        .preview_scrape_batch(
            vec![moviepilot_core::scrape::batch::ScrapeBatchRequest {
                item_id: item.id.clone(),
                series_root: None,
                replace_existing: false,
                all_season_artwork: false,
            }],
            true,
            false,
        )
        .await
        .unwrap();
    assert_eq!(batch.entries.len(), 1);
    assert!(batch.entries[0].error.is_none(), "{batch:?}");
    assert!(batch.entries[0].plan.is_some());
    assert!(same_path(Path::new(&batch.root), &fixture.destination()));
    assert!(!sidecar.exists(), "A batch preview must not write metadata");

    let completed = fixture
        .engine
        .execute_scrape_batch(&batch.id, vec![item.id.clone()])
        .await
        .unwrap();
    assert!(completed.completed_at.is_some());
    assert!(completed.entries[0].error.is_none(), "{completed:?}");
    assert!(completed.entries[0].result.is_some());
    let nfo = fs::read_to_string(sidecar).unwrap();
    assert!(nfo.contains("tt0000042"));
    assert!(nfo.contains("Fixture plot"));
    assert_eq!(fs::read(&original).unwrap(), b"source-owned video contents");
    assert_eq!(
        fs::read(&item.path).unwrap(),
        b"source-owned video contents"
    );
    assert!(!original.with_extension("nfo").exists());
    assert!(files(&fixture.root.path().join("default-library")).is_empty());
    assert!(fixture.engine.settings().unwrap().library_path.is_empty());
    assert_eq!(
        fixture
            .engine
            .db
            .list::<LibraryItem>("library")
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn retry_after_refresh_failure_rejects_missing_or_replaced_organized_videos_and_subtitles() {
    for target_kind in [OrganizationFileKind::Video, OrganizationFileKind::Subtitle] {
        for replace in [false, true] {
            let fixture = Fixture::new().await;
            let original = fixture.video("Arrival.2026.mkv");
            let subtitle = write(
                &fixture.incoming(),
                "Arrival.2026.en.srt",
                b"original subtitle",
            );
            let mut source = fixture.source();
            source.refresh_media_servers = true;
            let source = fixture.engine.save_intake_source(source).unwrap();
            let mut settings = fixture.engine.settings().unwrap();
            settings.media_server_url = fixture.server.uri();
            fixture.engine.save_settings(settings).unwrap();
            movie(&fixture.server).await;
            Mock::given(method("POST"))
                .and(path("/Library/Refresh"))
                .respond_with(ResponseTemplate::new(401))
                .mount(&fixture.server)
                .await;
            let entry = scan_stable(&fixture.engine, &source).await.remove(0);
            let planned = ready(&fixture.engine, &entry.id).await;
            blocked_execution(&fixture.engine, &planned).await;
            let failed = fixture.engine.intake_entry(&entry.id).unwrap();
            assert_eq!(failed.state, IntakeState::Review);
            assert_eq!(failed.library_item_ids.len(), 1);
            let target = planned
                .organization
                .as_ref()
                .unwrap()
                .entries
                .iter()
                .find(|entry| entry.kind == target_kind)
                .unwrap();
            assert!(Path::new(&target.destination).is_file());
            // Unlink first: replacing a hardlink must not alter the preserved source inode.
            fs::remove_file(&target.destination).unwrap();
            if replace {
                fs::write(&target.destination, b"unowned replacement output").unwrap();
            }
            fixture.server.reset().await;
            Mock::given(method("POST"))
                .and(path("/Library/Refresh"))
                .respond_with(ResponseTemplate::new(204))
                .expect(0)
                .mount(&fixture.server)
                .await;
            let code = match fixture.engine.retry_intake_entry(revision(&failed)) {
                Err(error) => error.code,
                Ok(retried) => {
                    match fixture.engine.execute_intake_entry(IntakeExecuteRequest {
                        id: retried.id.clone(),
                        revision: retried.revision,
                        confirmed: true,
                    }) {
                        Err(error) => error.code,
                        Ok(job) => {
                            let job = wait_job(&fixture.engine, &job.id).await;
                            assert_ne!(
                                job.state, "completed",
                                "Missing or replaced {target_kind:?} must block retry"
                            );
                            fixture
                                .engine
                                .intake_entry(&entry.id)
                                .unwrap()
                                .error
                                .unwrap()
                                .code
                        }
                    }
                }
            };
            assert_eq!(code, "destination_changed");
            assert_ne!(
                fixture.engine.intake_entry(&entry.id).unwrap().state,
                IntakeState::Completed
            );
            if replace {
                assert_eq!(
                    fs::read(&target.destination).unwrap(),
                    b"unowned replacement output"
                );
            } else {
                assert!(!Path::new(&target.destination).exists());
            }
            assert_eq!(fs::read(&original).unwrap(), b"source-owned video contents");
            assert_eq!(fs::read(&subtitle).unwrap(), b"original subtitle");
        }
    }
}

#[tokio::test]
async fn failed_intake_scrape_keeps_its_owner_and_generic_execution_cannot_bypass_it() {
    struct NoArtwork;
    #[async_trait::async_trait]
    impl moviepilot_core::providers::ArtworkProvider for NoArtwork {
        async fn image(&self, _: &str) -> Result<Vec<u8>> {
            panic!("An owned NFO preview must never invoke an external artwork provider")
        }
    }

    let fixture = Fixture::new().await;
    let original = fixture.video("Arrival.2026.mkv");
    let mut source = fixture.source();
    source.scrape = true;
    let source = fixture.engine.save_intake_source(source).unwrap();
    movie(&fixture.server).await;
    let entry = scan_stable(&fixture.engine, &source).await.remove(0);
    let planned = ready(&fixture.engine, &entry.id).await;
    fixture
        .engine
        .db
        .inject_failure(Some(moviepilot_core::db::WriteFailure {
            reject_put: Some(("scrape_artifacts".into(), None)),
            ..Default::default()
        }));
    blocked_execution(&fixture.engine, &planned).await;
    let failed = fixture.engine.intake_entry(&entry.id).unwrap();
    assert_eq!(failed.state, IntakeState::Review);
    assert_eq!(failed.library_item_ids.len(), 1);
    let saved = fixture.engine.db.list::<Value>("scrape_plans").unwrap();
    assert_eq!(
        saved.len(),
        1,
        "The real failed sidecar attempt must retain its preview"
    );
    assert_eq!(saved[0]["intake_entry_id"], entry.id);
    let plan_id = saved[0]["plan"]["id"].as_str().unwrap().to_owned();
    assert!(fixture
        .engine
        .scrape_plans()
        .unwrap()
        .iter()
        .all(|plan| plan.id != plan_id));
    let sidecar = Path::new(saved[0]["plan"]["source"].as_str().unwrap()).with_extension("nfo");
    assert!(!sidecar.exists());
    fixture.engine.db.inject_failure(None);

    // Keep the actual owner relationship and preview valid while probing the public boundary.
    // Otherwise a rejected call could merely reflect the paused owner's state.
    let original_record: Value = fixture
        .engine
        .db
        .get("intake_entries", &entry.id)
        .unwrap()
        .unwrap();
    let mut running_record = original_record.clone();
    running_record["entry"]["state"] = json!("running");
    fixture
        .engine
        .db
        .put("intake_entries", &entry.id, &running_record)
        .unwrap();
    assert_eq!(
        fixture
            .engine
            .execute_scrape(&plan_id)
            .await
            .unwrap_err()
            .code,
        "intake_scrape_owned"
    );
    assert_eq!(
        fixture
            .engine
            .execute_scrape_using(&plan_id, &NoArtwork)
            .await
            .unwrap_err()
            .code,
        "intake_scrape_owned"
    );
    assert_eq!(
        fixture
            .engine
            .discard_scrape_plan(&plan_id)
            .unwrap_err()
            .code,
        "intake_scrape_owned"
    );
    assert!(!sidecar.exists());
    fixture
        .engine
        .db
        .put("intake_entries", &entry.id, &original_record)
        .unwrap();

    let retry = fixture
        .engine
        .retry_intake_entry(revision(&failed))
        .unwrap();
    execute(&fixture.engine, &retry).await;
    assert!(fs::read_to_string(sidecar).unwrap().contains("tt0000042"));
    assert_eq!(fs::read(original).unwrap(), b"source-owned video contents");
    assert_eq!(
        fixture
            .engine
            .db
            .list::<LibraryItem>("library")
            .unwrap()
            .len(),
        1
    );
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn another_filesystem_uses_copy_fallback_and_preserves_the_source() {
    use std::os::unix::fs::MetadataExt;
    let Ok(other_volume) = tempfile::tempdir_in("/dev/shm") else {
        return;
    };
    let fixture = Fixture::new().await;
    let original = fixture.video("Arrival.2026.mkv");
    if fs::metadata(&original).unwrap().dev() == fs::metadata(other_volume.path()).unwrap().dev() {
        return;
    }
    assert!(fs::hard_link(&original, other_volume.path().join("hardlink-probe")).is_err());
    let source = fixture
        .engine
        .save_intake_source(IntakeSource {
            name: "Different filesystem".into(),
            source_path: fixture.incoming().to_string_lossy().into(),
            destination_path: other_volume.path().to_string_lossy().into(),
            settle_seconds: 0,
            ..Default::default()
        })
        .unwrap();
    movie(&fixture.server).await;
    let entry = scan_stable(&fixture.engine, &source).await.remove(0);
    let planned = ready(&fixture.engine, &entry.id).await;
    execute(&fixture.engine, &planned).await;
    let item = fixture
        .engine
        .db
        .list::<LibraryItem>("library")
        .unwrap()
        .remove(0);
    assert_eq!(
        fs::read(&item.path).unwrap(),
        b"source-owned video contents"
    );
    assert_eq!(fs::read(&original).unwrap(), b"source-owned video contents");
    assert_ne!(
        fs::metadata(&original).unwrap().dev(),
        fs::metadata(&item.path).unwrap().dev()
    );
}
