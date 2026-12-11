use moviepilot_core::{library::matching::*, models::*, vault::Vault, Engine, Result};
use serde_json::{json, Value};
use std::{fs, path::Path, sync::Arc, time::Duration};
use tempfile::tempdir;
use wiremock::{
    matchers::{method, path, query_param},
    Mock, MockServer, ResponseTemplate,
};

struct TestVault;
impl Vault for TestVault {
    fn get(&self, _: &str) -> Result<String> {
        Ok("isolated-matching-token".into())
    }
    fn set(&self, _: &str, _: &str) -> Result<()> {
        panic!("Matching must not write credentials")
    }
}
fn setup(root: &Path, server: &MockServer) -> Arc<Engine> {
    fs::create_dir(root.join("Media")).unwrap();
    let engine = Engine::with_vault(&root.join("data"), Arc::new(TestVault)).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.library_path = root.join("Media").to_string_lossy().into_owned();
    settings.tmdb_url = server.uri();
    settings.language = "zh-Hans".into();
    engine.save_settings(settings).unwrap();
    engine
}
async fn scan(engine: &Arc<Engine>, names: &[&str]) -> Vec<LibraryFile> {
    for name in names {
        let file = Path::new(&engine.settings().unwrap().library_path).join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, b"preserved media").unwrap();
    }
    engine.scan_library().await.unwrap();
    let mut files = engine.db.list::<LibraryFile>("library_files").unwrap();
    files.sort_by(|a, b| a.path.cmp(&b.path));
    files
}
fn requests(files: &[LibraryFile]) -> Vec<LibraryMatchRequest> {
    files
        .iter()
        .map(|file| LibraryMatchRequest {
            file_id: file.id.clone(),
            query: None,
            kind: None,
        })
        .collect()
}
fn media(id: u32, title: &str, year: u32) -> Value {
    json!({"id":id,"title":title,"name":title,"original_title":title,"original_name":title,"release_date":format!("{year}-01-01"),"first_air_date":format!("{year}-01-01"),"vote_average":8})
}
async fn search(
    server: &MockServer,
    kind: &str,
    query: &str,
    page_number: u32,
    pages: u32,
    items: Vec<Value>,
) {
    Mock::given(method("GET")).and(path(format!("/search/{kind}"))).and(query_param("query",query)).and(query_param("page",page_number.to_string())).and(query_param("language","zh-CN"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"page":page_number,"total_pages":pages,"total_results":items.len(),"results":items}))).mount(server).await;
}
async fn details(server: &MockServer, id: u32, kind: &str, title: &str) {
    Mock::given(path(format!("/{kind}/{id}")))
        .and(query_param("language", "zh-CN"))
        .respond_with(ResponseTemplate::new(200).set_body_json(media(id, title, 2026)))
        .mount(server)
        .await;
}
fn chosen(plan: &LibraryMatchPlan) -> Vec<LibraryMatchSelection> {
    plan.entries
        .iter()
        .filter_map(|entry| {
            entry.recommended_id.map(|id| LibraryMatchSelection {
                file_id: entry.file_id.clone(),
                media_id: id,
                season: (entry.kind == "tv").then_some(entry.season).flatten(),
                episodes: if entry.kind == "tv" {
                    entry.episodes.clone()
                } else {
                    vec![]
                },
            })
        })
        .collect()
}
async fn running(engine: &Engine, kind: &str) -> String {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(job) = engine
                .db
                .list::<Job>("jobs")
                .unwrap()
                .iter()
                .find(|j| j.kind == kind && j.state == "running")
            {
                return job.id.clone();
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn bilingual_filenames_merge_candidates_by_tmdb_id() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server);
    let files = scan(&engine, &["[首部 電影][First Film][2026][1080p].mkv"]).await;
    search(&server, "movie", "首部 電影", 1, 1, vec![]).await;
    for title in ["首部 电影", "First Film"] {
        search(&server, "movie", title, 1, 1, vec![media(42, title, 2026)]).await;
    }

    let plan = engine
        .preview_library_matches(requests(&files))
        .await
        .unwrap();
    let entry = &plan.entries[0];
    assert_eq!(entry.query, "首部 電影 / First Film");
    assert_eq!(entry.candidates.len(), 1);
    assert_eq!(entry.recommended_id, Some(42));
    assert!(!entry.truncated);
    assert!(engine.db.list::<LibraryItem>("library").unwrap().is_empty());
}

#[tokio::test]
async fn reviewed_movie_matches_persist_across_restart_and_commit_once() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server);
    let files = scan(&engine, &["Arrival.2026.1080p.mkv", "Other.2026.mkv"]).await;
    search(
        &server,
        "movie",
        "Arrival",
        1,
        1,
        vec![media(42, "降临", 2026)
            .as_object()
            .map(|v| {
                let mut v = v.clone();
                v.insert("original_title".into(), json!("Story of Your Life"));
                v.insert(
                    "alternative_titles".into(),
                    json!({"titles": [{"title": "Arrival"}]}),
                );
                Value::Object(v)
            })
            .unwrap()],
    )
    .await;
    search(
        &server,
        "movie",
        "Other",
        1,
        1,
        vec![media(43, "Other", 2026)],
    )
    .await;
    details(&server, 42, "movie", "降临").await;
    details(&server, 43, "movie", "Other").await;
    let plan = engine
        .preview_library_matches(requests(&files))
        .await
        .unwrap();
    assert_eq!(chosen(&plan).len(), 2);
    assert!(engine.db.list::<LibraryItem>("library").unwrap().is_empty());
    drop(engine);
    let engine = Engine::with_vault(&root.path().join("data"), Arc::new(TestVault)).unwrap();
    assert_eq!(engine.library_match_plans().unwrap()[0].id, plan.id);
    let selection = chosen(&plan);
    let result = engine
        .execute_library_matches(plan.id.clone(), selection.clone())
        .await
        .unwrap();
    assert_eq!(result.items.len(), 2);
    assert!(engine.library_match_plans().unwrap().is_empty());
    let count = server.received_requests().await.unwrap().len();
    let replay = engine
        .execute_library_matches(plan.id.clone(), selection.clone())
        .await
        .unwrap();
    assert_eq!(replay.items[0].id, result.items[0].id);
    assert_eq!(server.received_requests().await.unwrap().len(), count);
    assert_eq!(engine.library_match_history().unwrap().len(), 1);
    assert_eq!(
        engine
            .execute_library_matches(plan.id, vec![selection[0].clone()])
            .await
            .unwrap_err()
            .code,
        "library_match_selection"
    );
    for file in files {
        assert_eq!(fs::read(file.path).unwrap(), b"preserved media");
    }
}

#[tokio::test]
async fn tvdb_sidecar_matches_exact_episodes_and_checks_explicit_tmdb_ids() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server);
    let files = scan(
        &engine,
        &["Show/Show.S02E03.mkv", "Show/Show.S02E03 [tmdb-7].mkv"],
    )
    .await;
    fs::write(
        root.path().join("Media/Show/tvshow.nfo"),
        "<tvshow><title>Show</title><tvdbid>1234</tvdbid></tvshow>",
    )
    .unwrap();
    Mock::given(path("/find/1234"))
        .and(query_param("external_source", "tvdb_id"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "tv_results": [media(42, "Show", 2026)]
        })))
        .mount(&server)
        .await;
    let plan = engine
        .preview_library_matches(requests(&files))
        .await
        .unwrap();
    let matched = plan
        .entries
        .iter()
        .find(|entry| entry.path.ends_with("Show.S02E03.mkv"))
        .unwrap();
    assert_eq!(matched.recommended_id, Some(42));
    assert_eq!(matched.candidates[0].facts.tvdb_id, Some(1234));
    assert_eq!(matched.season, Some(2));
    assert_eq!(matched.episodes, [3]);
    let conflict = plan
        .entries
        .iter()
        .find(|entry| entry.path.ends_with("[tmdb-7].mkv"))
        .unwrap();
    assert_eq!(conflict.error.as_ref().unwrap().code, "metadata_identity");
}

#[tokio::test]
async fn subtitle_labels_inherit_the_movie_folder_for_library_matching() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server);
    let files = scan(
        &engine,
        &["Arrival (2026)/简体中字.mkv", "Arrival (2026)/原声电影.mkv"],
    )
    .await;
    search(
        &server,
        "movie",
        "Arrival",
        1,
        1,
        vec![media(42, "Arrival", 2026)],
    )
    .await;
    search(&server, "movie", "原声电影", 1, 1, vec![]).await;
    details(&server, 42, "movie", "Arrival").await;

    let plan = engine
        .preview_library_matches(requests(&files))
        .await
        .unwrap();
    let labeled = plan
        .entries
        .iter()
        .find(|entry| entry.path.ends_with("简体中字.mkv"))
        .unwrap();
    assert_eq!(labeled.query, "Arrival");
    assert_eq!(labeled.year, Some(2026));
    assert_eq!(labeled.recommended_id, Some(42));
    let titled = plan
        .entries
        .iter()
        .find(|entry| entry.path.ends_with("原声电影.mkv"))
        .unwrap();
    assert_eq!(titled.query, "原声电影");
    assert_eq!(titled.recommended_id, None);
    let selection = chosen(&plan);
    let result = engine
        .execute_library_matches(plan.id, selection)
        .await
        .unwrap();
    assert_eq!(result.items.len(), 1);
    assert_eq!(result.items[0].media.id, 42);
    assert_eq!(fs::read(&result.items[0].path).unwrap(), b"preserved media");
}

#[tokio::test]
async fn scan_can_identify_exact_movies_and_keeps_other_files_for_review() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server);
    let files = scan(
        &engine,
        &[
            "Arrival.2026.mkv",
            "Duplicate.2026.mkv",
            "Movie.Without.Year.mkv",
            "Programme.S01E02.mkv",
            "Tagged {tmdb-43}.mkv",
        ],
    )
    .await;
    assert_eq!(server.received_requests().await.unwrap().len(), 0);
    let mut settings = engine.settings().unwrap();
    settings.library_auto_match_movies = true;
    engine.save_settings(settings).unwrap();
    search(
        &server,
        "movie",
        "Arrival",
        1,
        1,
        vec![media(42, "Arrival", 2026)],
    )
    .await;
    search(
        &server,
        "movie",
        "Duplicate",
        1,
        1,
        vec![media(44, "Duplicate", 2026), media(45, "Duplicate", 2026)],
    )
    .await;
    details(&server, 42, "movie", "Arrival").await;
    details(&server, 43, "movie", "Tagged").await;
    let report = engine.scan_library().await.unwrap();
    assert_eq!(report.unidentified, 3);
    let mut ids = engine
        .db
        .list::<LibraryItem>("library")
        .unwrap()
        .into_iter()
        .map(|item| item.media.id)
        .collect::<Vec<_>>();
    ids.sort_unstable();
    assert_eq!(ids, [42, 43]);
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 5);
    assert!(engine.library_match_plans().unwrap().is_empty());
    assert_eq!(engine.library_match_history().unwrap()[0].items.len(), 2);
    drop(engine);
    let engine = Engine::with_vault(&root.path().join("data"), Arc::new(TestVault)).unwrap();
    assert_eq!(engine.scan_library().await.unwrap().unidentified, 3);
    assert_eq!(
        server.received_requests().await.unwrap().len(),
        requests.len()
    );
    for file in files {
        assert_eq!(fs::read(file.path).unwrap(), b"preserved media");
    }
}

#[tokio::test]
async fn automatic_tv_matching_checks_season_and_isolates_unavailable_episodes() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server);
    scan(
        &engine,
        &[
            "Programme (2026)/Season 00/E02-E03.mkv",
            "Programme (2026)/Season 00/E99.mkv",
            "Programme (2026)/Season 00/Programme.S01E02.mkv",
            "Tagged {[tmdbid=55;type=tv;s=0;e=4]}.mkv",
            "Season unknown {[tmdbid=55;type=tv;e=3]}.mkv",
            "Movie {tmdb-42}.mkv",
        ],
    )
    .await;
    let mut settings = engine.settings().unwrap();
    settings.library_auto_match_tv = true;
    engine.save_settings(settings).unwrap();
    search(
        &server,
        "tv",
        "Programme",
        1,
        1,
        vec![media(55, "Programme", 2026)],
    )
    .await;
    details(&server, 55, "tv", "Programme").await;
    Mock::given(path("/tv/55/season/0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id":99,"season_number":0,"name":"Specials",
            "episodes":[
                {"id":102,"season_number":0,"episode_number":2,"name":"Two"},
                {"id":103,"season_number":0,"episode_number":3,"name":"Three"},
                {"id":104,"season_number":0,"episode_number":4,"name":"Four"}
            ]
        })))
        .expect(1)
        .mount(&server)
        .await;

    let report = engine.scan_library().await.unwrap();
    assert_eq!(report.unidentified, 4);
    let history = engine.library_match_history().unwrap();
    let result = &history[0];
    assert_eq!(result.items.len(), 2);
    assert!(result.items.iter().all(|item| item.media.id == 55));
    assert!(result.selections.iter().all(|item| item.season == Some(0)));
    let mut episodes: Vec<_> = result
        .selections
        .iter()
        .map(|item| item.episodes.clone())
        .collect();
    episodes.sort_unstable();
    assert_eq!(episodes, vec![vec![2, 3], vec![4]]);
    let requests = server.received_requests().await.unwrap();
    assert!(!requests.iter().any(|r| r.url.path().starts_with("/movie")));
    drop(engine);
    let engine = Engine::with_vault(&root.path().join("data"), Arc::new(TestVault)).unwrap();
    assert_eq!(engine.scan_library().await.unwrap().unidentified, 4);
    assert_eq!(
        server.received_requests().await.unwrap().len(),
        requests.len()
    );
}

#[tokio::test]
async fn a_numbered_movie_title_uses_its_folder_year() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server);
    let files = scan(&engine, &["300 (2007)/300.mkv", "300.mkv"]).await;
    search(
        &server,
        "movie",
        "300",
        1,
        1,
        vec![media(42, "300", 2007), media(43, "300", 2026)],
    )
    .await;

    let plan = engine
        .preview_library_matches(requests(&files))
        .await
        .unwrap();
    assert!(plan.entries.iter().all(|entry| {
        entry.kind == "movie" && entry.query == "300" && entry.episodes.is_empty()
    }));
    assert_eq!(plan.entries[0].year, Some(2007));
    assert_eq!(plan.entries[0].recommended_id, Some(42));
    assert_eq!(plan.entries[1].year, None);
    assert_eq!(plan.entries[1].recommended_id, None);
}

#[tokio::test]
async fn ambiguity_years_and_incomplete_pages_never_receive_an_automatic_choice() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server);
    let files = scan(
        &engine,
        &[
            "Dune.mkv",
            "Mismatch.2026.mkv",
            "Paged.2026.mkv",
            "Truncated.2026.mkv",
        ],
    )
    .await;
    search(
        &server,
        "movie",
        "Dune",
        1,
        1,
        vec![media(1, "Dune", 1984), media(2, "Dune", 2021)],
    )
    .await;
    search(
        &server,
        "movie",
        "Mismatch",
        1,
        1,
        vec![media(3, "Mismatch", 1990)],
    )
    .await;
    search(
        &server,
        "movie",
        "Paged",
        1,
        2,
        vec![media(4, "Paged", 2026)],
    )
    .await;
    search(
        &server,
        "movie",
        "Paged",
        2,
        2,
        vec![media(5, "Paged", 2026)],
    )
    .await;
    for page in 1..=3 {
        search(
            &server,
            "movie",
            "Truncated",
            page,
            4,
            vec![media(page + 10, "Truncated", 2026)],
        )
        .await;
    }
    let plan = engine
        .preview_library_matches(requests(&files))
        .await
        .unwrap();
    assert!(plan
        .entries
        .iter()
        .all(|e| e.error.is_none() && e.recommended_id.is_none()));
    assert!(plan.entries.last().unwrap().truncated);
    assert_eq!(plan.entries[2].candidates.len(), 2);
    details(&server, 2, "movie", "Dune").await;
    let selection = LibraryMatchSelection {
        file_id: files[0].id.clone(),
        media_id: 2,
        season: None,
        episodes: vec![],
    };
    let result = engine
        .execute_library_matches(plan.id, vec![selection])
        .await
        .unwrap();
    assert_eq!(result.items[0].media.id, 2);
}

#[tokio::test]
async fn path_ids_and_parent_seasons_resolve_exact_episodes_with_shared_metadata_reads() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server);
    let files = scan(
        &engine,
        &[
            "Programme (2026) {tmdb-55}/Season 00/E02.mkv",
            "Programme (2026) {tmdb-55}/Season 00/04.1080p.mkv",
            "Movie [imdb-tt1234567].mkv",
            "Movie Extra.mkv",
        ],
    )
    .await;
    fs::write(
        Path::new(&engine.settings().unwrap().library_path).join("Movie Extra.nfo"),
        "<movie><title>Movie</title><id>tt1234567</id></movie>",
    )
    .unwrap();
    details(&server, 55, "tv", "节目").await;
    details(&server, 44, "movie", "Movie").await;
    Mock::given(path("/find/tt1234567"))
        .and(query_param("external_source", "imdb_id"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"movie_results":[media(44,"Movie",2026)],"tv_results":[]})),
        )
        .mount(&server)
        .await;
    Mock::given(path("/tv/55/season/0")).respond_with(ResponseTemplate::new(200).set_body_json(json!({"id":99,"season_number":0,"name":"Specials","episodes":[{"id":102,"season_number":0,"episode_number":2,"name":"Two"},{"id":104,"season_number":0,"episode_number":4,"name":"Four"}]}))).expect(1).mount(&server).await;
    let plan = engine
        .preview_library_matches(requests(&files))
        .await
        .unwrap();
    assert_eq!(chosen(&plan).len(), 4);
    assert!(plan
        .entries
        .iter()
        .filter(|e| e.kind == "tv")
        .all(|e| e.query == "Programme" && e.season == Some(0)));
    let result = engine
        .execute_library_matches(plan.id.clone(), chosen(&plan))
        .await
        .unwrap();
    assert_eq!(result.items.len(), 4);
    let requests = server.received_requests().await.unwrap();
    assert_eq!(
        requests.iter().filter(|r| r.url.path() == "/tv/55").count(),
        2
    ); // Once per preview and confirmation.
    assert!(!requests
        .iter()
        .any(|r| r.url.path().starts_with("/search/")));
    let mut episodes: Vec<_> = result
        .items
        .iter()
        .filter(|i| i.media.kind == "tv")
        .flat_map(|i| i.recognition.as_ref().unwrap().episodes.clone())
        .collect();
    episodes.sort();
    assert_eq!(episodes, vec![2, 4]);
}

#[tokio::test]
async fn conflicting_path_ids_are_isolated_and_query_overrides_can_resolve_them() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server);
    let files = scan(
        &engine,
        &["Title {tmdb-7}/Title {tmdb-8}.mkv", "Good.2026.mkv"],
    )
    .await;
    search(&server, "movie", "Good", 1, 1, vec![media(9, "Good", 2026)]).await;
    let plan = engine
        .preview_library_matches(requests(&files))
        .await
        .unwrap();
    assert_eq!(
        plan.entries
            .iter()
            .find(|e| e.path.contains("tmdb-8"))
            .unwrap()
            .error
            .as_ref()
            .unwrap()
            .code,
        "library_match_identity"
    );
    assert_eq!(chosen(&plan).len(), 1);
    search(
        &server,
        "movie",
        "Title",
        1,
        1,
        vec![media(8, "Title", 2026)],
    )
    .await;
    let file = files.iter().find(|f| f.path.contains("tmdb-8")).unwrap();
    let override_plan = engine
        .preview_library_matches(vec![LibraryMatchRequest {
            file_id: file.id.clone(),
            query: Some("Title 2026".into()),
            kind: Some("movie".into()),
        }])
        .await
        .unwrap();
    assert_eq!(override_plan.entries[0].recommended_id, Some(8));
}

#[tokio::test]
async fn changed_video_or_prior_identity_rolls_back_every_selected_match() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server);
    let files = scan(&engine, &["One.2026.mkv", "Two.2026.mkv"]).await;
    for (id, title) in [(1, "One"), (2, "Two")] {
        search(&server, "movie", title, 1, 1, vec![media(id, title, 2026)]).await;
        details(&server, id, "movie", title).await;
    }
    let plan = engine
        .preview_library_matches(requests(&files))
        .await
        .unwrap();
    let mut file = files[1].clone();
    file.library_item_id = Some("concurrent-record".into());
    engine.db.put("library_files", &file.id, &file).unwrap();
    assert_eq!(
        engine
            .execute_library_matches(plan.id.clone(), chosen(&plan))
            .await
            .unwrap_err()
            .code,
        "library_match_changed"
    );
    assert!(engine.db.list::<LibraryItem>("library").unwrap().is_empty());
    assert_eq!(engine.library_match_plans().unwrap().len(), 1);
    engine
        .db
        .put("library_files", &files[1].id, &files[1])
        .unwrap();
    fs::write(&files[1].path, b"changed video length").unwrap();
    assert_eq!(
        engine
            .execute_library_matches(plan.id.clone(), chosen(&plan))
            .await
            .unwrap_err()
            .code,
        "library_match_changed"
    );
    assert!(engine.db.list::<LibraryItem>("library").unwrap().is_empty());
}

#[tokio::test]
async fn corrections_preserve_record_identity_and_added_date_and_validate_episode_catalogs() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server);
    let files = scan(&engine, &["Show.S00E02.mkv"]).await;
    search(&server, "tv", "Show", 1, 1, vec![media(77, "Show", 2026)]).await;
    details(&server, 77, "tv", "Show").await;
    Mock::given(path("/tv/77/season/0")).respond_with(ResponseTemplate::new(200).set_body_json(json!({"id":100,"season_number":0,"episodes":[{"id":102,"season_number":0,"episode_number":2,"name":"Special"}]}))).mount(&server).await;
    let old = engine
        .identify_library_file(&files[0].id, 77, "tv", Some(0), vec![1])
        .await
        .unwrap();
    let current = engine.db.list::<LibraryFile>("library_files").unwrap();
    let plan = engine
        .preview_library_matches(requests(&current))
        .await
        .unwrap();
    assert!(plan.entries[0].replaces.is_some());
    let mut selection = chosen(&plan);
    selection[0].episodes = vec![999];
    assert_eq!(
        engine
            .execute_library_matches(plan.id.clone(), selection)
            .await
            .unwrap_err()
            .code,
        "library_episodes"
    );
    let result = engine
        .execute_library_matches(plan.id.clone(), chosen(&plan))
        .await
        .unwrap();
    assert_eq!(result.items[0].id, old.id);
    assert_eq!(result.items[0].added_at, old.added_at);
    assert_eq!(
        result.items[0].recognition.as_ref().unwrap().episodes,
        vec![2]
    );
}

#[tokio::test]
async fn provider_auth_errors_do_not_hide_other_files_or_allow_invalid_confirmation() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server);
    let files = scan(&engine, &["Bad.2026.mkv", "Good.2026.mkv"]).await;
    Mock::given(path("/search/movie"))
        .and(query_param("query", "Bad"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;
    search(&server, "movie", "Good", 1, 1, vec![media(1, "Good", 2026)]).await;
    let plan = engine
        .preview_library_matches(requests(&files))
        .await
        .unwrap();
    assert!(plan.entries[0].error.is_some());
    assert_eq!(chosen(&plan).len(), 1);
    let mut selection = chosen(&plan);
    selection[0].media_id = 999;
    assert_eq!(
        engine
            .execute_library_matches(plan.id.clone(), selection)
            .await
            .unwrap_err()
            .code,
        "library_match_selection"
    );
    assert!(engine
        .preview_library_matches(vec![requests(&files)[0].clone(); 2])
        .await
        .is_err());
    assert!(engine
        .execute_library_matches(plan.id, vec![])
        .await
        .is_err());
}

#[tokio::test]
async fn cancelled_http_reads_publish_nothing_and_saved_reviews_allow_explicit_retry() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server);
    let files = scan(&engine, &["Slow.2026.mkv"]).await;
    Mock::given(path("/search/movie")).respond_with(ResponseTemplate::new(200).set_delay(Duration::from_secs(10)).set_body_json(json!({"page":1,"total_pages":1,"total_results":1,"results":[media(1,"Slow",2026)]}))).mount(&server).await;
    let task = {
        let engine = engine.clone();
        let request = requests(&files);
        tokio::spawn(async move { engine.preview_library_matches(request).await })
    };
    let job = running(&engine, "library_match_preview").await;
    engine.cancel_job(&job).unwrap();
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(2), task)
            .await
            .unwrap()
            .unwrap()
            .unwrap_err()
            .code,
        "cancelled"
    );
    assert!(engine.library_match_plans().unwrap().is_empty());
    server.reset().await;
    search(&server, "movie", "Slow", 1, 1, vec![media(1, "Slow", 2026)]).await;
    let plan = engine
        .preview_library_matches(requests(&files))
        .await
        .unwrap();
    Mock::given(path("/movie/1"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_delay(Duration::from_secs(10))
                .set_body_json(media(1, "Slow", 2026)),
        )
        .mount(&server)
        .await;
    let task = {
        let engine = engine.clone();
        let selections = chosen(&plan);
        let id = plan.id.clone();
        tokio::spawn(async move { engine.execute_library_matches(id, selections).await })
    };
    let job = running(&engine, "library_match").await;
    engine.cancel_job(&job).unwrap();
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(2), task)
            .await
            .unwrap()
            .unwrap()
            .unwrap_err()
            .code,
        "cancelled"
    );
    assert!(engine.db.list::<LibraryItem>("library").unwrap().is_empty());
    assert_eq!(engine.library_match_plans().unwrap().len(), 1);
    server.reset().await;
    details(&server, 1, "movie", "Slow").await;
    assert_eq!(
        engine
            .execute_library_matches(plan.id.clone(), chosen(&plan))
            .await
            .unwrap()
            .items
            .len(),
        1
    );
}

#[tokio::test]
async fn settings_changes_and_pending_review_limits_require_fresh_review() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server);
    let files = scan(&engine, &["Movie.2026.mkv"]).await;
    search(
        &server,
        "movie",
        "Movie",
        1,
        1,
        vec![media(1, "Movie", 2026)],
    )
    .await;
    let plan = engine
        .preview_library_matches(requests(&files))
        .await
        .unwrap();
    let mut settings = engine.settings().unwrap();
    settings.language = "en".into();
    engine.save_settings(settings).unwrap();
    assert_eq!(
        engine
            .execute_library_matches(plan.id.clone(), chosen(&plan))
            .await
            .unwrap_err()
            .code,
        "library_match_changed"
    );
    let settings = engine.settings().unwrap();
    for n in 1..10 {
        engine
            .db
            .put(
                "library_match_plans",
                &format!("quota-{n}"),
                &json!({
                    "plan": {
                        "id": format!("quota-{n}"),
                        "root": settings.library_path,
                        "language": settings.language,
                        "created_at": "2026-01-01T00:00:00Z",
                        "entries": []
                    },
                    "policy_revision": "",
                    "metadata_url": settings.tmdb_url,
                    "accepted": {}
                }),
            )
            .unwrap();
    }
    assert_eq!(
        engine
            .preview_library_matches(requests(&files))
            .await
            .unwrap_err()
            .code,
        "library_match_limit"
    );
    engine.discard_library_matches(&plan.id).unwrap();
    for n in 0..25 {
        engine
            .db
            .put(
                "library_match_results",
                &format!("history-{n}"),
                &LibraryMatchResult {
                    plan_id: n.to_string(),
                    selections: vec![],
                    items: vec![],
                    completed_at: format!("2026-01-01T{n:02}:00:00Z"),
                },
            )
            .unwrap();
    }
    let history = engine.library_match_history().unwrap();
    assert_eq!(history.len(), 20);
    assert_eq!(history[0].plan_id, "24");
}

#[tokio::test]
async fn a_failed_result_checkpoint_rolls_back_identity_writes_and_retries_after_restart() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server);
    let files = scan(&engine, &["One.2026.mkv", "Two.2026.mkv"]).await;
    for (id, title) in [(1, "One"), (2, "Two")] {
        search(&server, "movie", title, 1, 1, vec![media(id, title, 2026)]).await;
        details(&server, id, "movie", title).await;
    }
    let plan = engine
        .preview_library_matches(requests(&files))
        .await
        .unwrap();
    engine
        .db
        .inject_failure(Some(moviepilot_core::db::WriteFailure {
            reject_put: Some(("library_match_results".into(), None)),
            ..Default::default()
        }));
    assert_eq!(
        engine
            .execute_library_matches(plan.id.clone(), chosen(&plan))
            .await
            .unwrap_err()
            .code,
        "database"
    );
    assert!(engine.db.list::<LibraryItem>("library").unwrap().is_empty());
    assert!(engine
        .db
        .list::<LibraryFile>("library_files")
        .unwrap()
        .iter()
        .all(|f| f.library_item_id.is_none()));
    assert_eq!(engine.library_match_plans().unwrap().len(), 1);
    assert!(engine.library_match_history().unwrap().is_empty());
    engine.db.inject_failure(None);
    drop(engine);
    let engine = Engine::with_vault(&root.path().join("data"), Arc::new(TestVault)).unwrap();
    assert!(engine.db.list::<LibraryItem>("library").unwrap().is_empty());
    assert_eq!(
        engine
            .execute_library_matches(plan.id.clone(), chosen(&plan))
            .await
            .unwrap()
            .items
            .len(),
        2
    );
}

#[tokio::test]
async fn explicit_provider_ids_must_agree_and_details_must_match_before_commit() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server);
    let files = scan(
        &engine,
        &["Film {tmdb-7} [imdb-tt1234567].mkv", "Good.2026.mkv"],
    )
    .await;
    details(&server, 7, "movie", "Film").await;
    Mock::given(path("/find/tt1234567"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"movie_results":[media(8,"Film",2026)]})),
        )
        .mount(&server)
        .await;
    search(&server, "movie", "Good", 1, 1, vec![media(9, "Good", 2026)]).await;
    Mock::given(path("/movie/9"))
        .respond_with(ResponseTemplate::new(200).set_body_json(media(10, "Wrong identity", 2026)))
        .mount(&server)
        .await;
    let plan = engine
        .preview_library_matches(requests(&files))
        .await
        .unwrap();
    assert_eq!(
        plan.entries[0].error.as_ref().unwrap().code,
        "library_match_identity"
    );
    assert_eq!(
        engine
            .execute_library_matches(plan.id.clone(), chosen(&plan))
            .await
            .unwrap_err()
            .code,
        "invalid_data"
    );
    assert!(engine.db.list::<LibraryItem>("library").unwrap().is_empty());
}

#[tokio::test]
async fn classification_is_saved_with_matches_and_policy_changes_invalidate_reviews() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let engine = setup(root.path(), &server);
    let files = scan(&engine, &["Film.2026.mkv"]).await;
    let policy: ClassificationPolicy=serde_json::from_value(json!({"version":1,"revision":"","enabled":true,"category_folders":true,"fetch_missing_metadata":false,"categories":[{"id":"films","name":"Films","media_kind":"movie","path":["Films"],"enabled":true,"labels":["cinema"]}],"rules":[],"fallbacks":{"movie":"films"},"aliases":{}})).unwrap();
    let saved = engine.save_classification_policy(policy).unwrap();
    search(&server, "movie", "Film", 1, 1, vec![media(1, "Film", 2026)]).await;
    details(&server, 1, "movie", "Film").await;
    let plan = engine
        .preview_library_matches(requests(&files))
        .await
        .unwrap();
    let mut changed = saved.policy.clone();
    changed.categories[0].name = "Movies".into();
    engine.save_classification_policy(changed).unwrap();
    assert_eq!(
        engine
            .execute_library_matches(plan.id.clone(), chosen(&plan))
            .await
            .unwrap_err()
            .code,
        "classification_changed"
    );
    engine.discard_library_matches(&plan.id).unwrap();
    let plan = engine
        .preview_library_matches(requests(&files))
        .await
        .unwrap();
    let result = engine
        .execute_library_matches(plan.id.clone(), chosen(&plan))
        .await
        .unwrap();
    let classification = result.items[0].classification.as_ref().unwrap();
    assert_eq!(
        classification.effective.as_ref().unwrap().category_id,
        "films"
    );
    assert!(classification.labels.contains(&"cinema".into()));
}
