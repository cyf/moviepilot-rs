use super::*;

impl Engine {
    pub async fn preview_library_matches(
        self: &Arc<Self>,
        requests: Vec<LibraryMatchRequest>,
    ) -> Result<LibraryMatchPlan> {
        valid_ids(
            &requests
                .iter()
                .map(|r| r.file_id.as_str())
                .collect::<Vec<_>>(),
        )?;
        for request in &requests {
            if request.query.as_ref().is_some_and(|q| {
                q.trim().is_empty() || q.chars().count() > 200 || q.chars().any(char::is_control)
            }) || request
                .kind
                .as_deref()
                .is_some_and(|kind| !["movie", "tv"].contains(&kind))
            {
                return Err(failure("library_match_selection"));
            }
        }
        let _permit = self
            .organization_gate
            .try_acquire()
            .map_err(|_| failure("busy"))?;
        if self.db.collection_len("library_match_plans")? >= 10 {
            return Err(failure("library_match_limit"));
        }
        let mut job = self.job("library_match_preview", "TMDB")?;
        let flag = Arc::new(AtomicBool::new(false));
        lock(&self.cancellations)?.insert(job.id.clone(), flag.clone());
        let operation = async {
            let saved = self
                .collect_library_matches(requests, &mut job, &flag, MatchMode::Review)
                .await?;
            if serde_json::to_vec(&saved)?.len() > 16 * 1024 * 1024 {
                return Err(failure("library_match_limit"));
            }
            self.db.put("library_match_plans", &saved.plan.id, &saved)?;
            self.emit("library", "Online match preview ready");
            Ok(saved.plan)
        };
        let result = tokio::time::timeout(Duration::from_secs(180), operation)
            .await
            .unwrap_or_else(|_| {
                Err(AppError::retryable(
                    "timeout",
                    "Online matching timed out. Try fewer files.",
                ))
            });
        lock(&self.cancellations)?.remove(&job.id);
        self.finish(job, &result.as_ref().map(|_| ()).map_err(Clone::clone))?;
        result
    }
    pub(super) async fn collect_library_matches(
        &self,
        requests: Vec<LibraryMatchRequest>,
        job: &mut Job,
        flag: &AtomicBool,
        mode: MatchMode,
    ) -> Result<SavedPlan> {
        let automatic = match mode {
            MatchMode::Scan(scope) => Some(scope),
            MatchMode::Review => None,
        };
        let settings = self.settings()?;
        let root = library_root(&settings.library_path)?;
        let policy = self.classification_library()?.state.policy;
        let provider = self.tmdb()?;
        let words = self.recognition_words(&[])?;
        let mut saved = SavedPlan {
            plan: LibraryMatchPlan {
                id: id(),
                root: root.to_string_lossy().into_owned(),
                language: settings.language.clone(),
                created_at: now(),
                entries: vec![],
            },
            metadata_url: settings.tmdb_url,
            policy_revision: policy.revision.clone(),
            accepted: HashMap::new(),
        };
        let mut searches: HashMap<String, SearchResults> = HashMap::new();
        let mut details: HashMap<(String, u32), Media> = HashMap::new();
        let mut nfo_budget = 0;
        let total = requests.len();
        for (index, request) in requests.into_iter().enumerate() {
            cancel(flag)?;
            let file: LibraryFile = self
                .db
                .get("library_files", &request.file_id)?
                .ok_or_else(|| failure("not_found"))?;
            let previous: Option<LibraryItem> = file
                .library_item_id
                .as_deref()
                .map(|id| self.db.get("library", id))
                .transpose()?
                .flatten();
            if automatic.is_some() && file.library_item_id.is_some() {
                continue;
            }
            let mut entry = LibraryMatchEntry {
                file_id: file.id.clone(),
                path: file.path.clone(),
                query: String::new(),
                kind: request.kind.clone().unwrap_or_else(|| "movie".into()),
                year: None,
                season: None,
                episodes: vec![],
                candidates: vec![],
                recommended_id: None,
                truncated: false,
                replaces: previous.as_ref().map(|p| p.media.clone()),
                error: None,
            };
            let result = async {
                check_file(&root, &file)?;
                let mut hint = if let Some(query) = &request.query {
                    hints::Hints {
                        recognition: words.recognize(query)?,
                        tmdb: None,
                        imdb: None,
                        season_defaulted: false,
                    }
                } else {
                    hints::infer(&root, Path::new(&file.path), &words)?
                };
                let recognition = hint.recognition;
                entry.query = recognition.title.clone();
                let infer_kind = request.kind.is_none()
                    && request.query.is_none()
                    && recognition.tmdb_tv.is_none();
                entry.kind = request.kind.unwrap_or_else(|| {
                    if recognition.tmdb_tv.unwrap_or_else(|| {
                        recognition.season.is_some() || !recognition.episodes.is_empty()
                    }) {
                        "tv"
                    } else {
                        "movie"
                    }
                    .into()
                });
                let mut sidecar_coordinates = None;
                let mut sidecar = None;
                if request.query.is_none() {
                    let video = Path::new(&file.path);
                    let tv = if entry.kind == "tv" {
                        Some(crate::library::nfo::tv_hints(
                            &root,
                            video,
                            &mut nfo_budget,
                        )?)
                    } else if infer_kind {
                        let nfo =
                            crate::library::nfo::episode_hints(&root, video, &mut nfo_budget)?;
                        (nfo.coordinates.is_some() || nfo.episode_group.is_some()).then_some(nfo)
                    } else {
                        None
                    };
                    let (tmdb, imdb) = if let Some(nfo) = tv {
                        entry.kind = "tv".into();
                        sidecar_coordinates = nfo.coordinates.clone();
                        let ids = (nfo.tmdb, nfo.imdb.clone());
                        if automatic.is_some() || nfo != Default::default() {
                            sidecar = Some(MatchNfo::Tv(nfo));
                        }
                        ids
                    } else {
                        let (tmdb, imdb) =
                            crate::library::nfo::movie_ids(&root, video, &mut nfo_budget)?;
                        if automatic.is_some() || tmdb.is_some() || imdb.is_some() {
                            sidecar = Some(MatchNfo::Movie(tmdb, imdb.clone()));
                        }
                        (tmdb, imdb)
                    };
                    if hint
                        .tmdb
                        .zip(tmdb)
                        .is_some_and(|(path, sidecar)| path != sidecar)
                        || hint
                            .imdb
                            .as_ref()
                            .zip(imdb.as_ref())
                            .is_some_and(|(path, sidecar)| path != sidecar)
                    {
                        return Err(failure("library_match_identity"));
                    }
                    hint.tmdb = hint.tmdb.or(tmdb);
                    hint.imdb = hint.imdb.or(imdb);
                }
                let tvdb = match &sidecar {
                    Some(MatchNfo::Tv(nfo)) => nfo.tvdb,
                    _ => None,
                };
                // Query overrides choose metadata, while retaining the video's exact episode hints.
                let scope = request.query.as_ref().map(|_| {
                    hints::infer(&root, Path::new(&file.path), &words)
                        .ok()
                        .map(|h| h.recognition)
                        .unwrap_or_else(|| file.recognition.clone())
                });
                let coordinates = scope.as_ref().unwrap_or(&recognition);
                entry.season = if automatic.is_some() && hint.season_defaulted {
                    None
                } else {
                    coordinates.season
                };
                entry.episodes = coordinates.episodes.clone();
                if let Some((season, episodes)) = sidecar_coordinates {
                    if entry.season.is_some_and(|value| value != season)
                        || (!entry.episodes.is_empty() && entry.episodes != episodes)
                    {
                        return Err(failure("library_match_identity"));
                    }
                    entry.season = Some(season);
                    entry.episodes = episodes;
                }
                entry.year = recognition.year;
                if let Some(scope) = automatic {
                    let enabled = if entry.kind == "tv" {
                        scope.tv
                            && entry.season.is_some_and(|season| season <= 99)
                            && !entry.episodes.is_empty()
                            && entry.episodes.len() <= 500
                            && entry
                                .episodes
                                .iter()
                                .all(|episode| (1..=999).contains(episode))
                    } else {
                        scope.movies
                    };
                    if !enabled
                        || coordinates.season_conflict == Some(true)
                        || (entry.year.is_none()
                            && hint.tmdb.is_none()
                            && hint.imdb.is_none()
                            && tvdb.is_none())
                    {
                        return Ok(());
                    }
                }
                let key = serde_json::to_string(&(
                    &entry.kind,
                    &entry.query,
                    hint.tmdb,
                    &hint.imdb,
                    tvdb,
                ))?;
                let results = if let Some(cached) = searches.get(&key) {
                    cached.clone()
                } else {
                    let mut results = SearchResults {
                        items: vec![],
                        truncated: false,
                    };
                    if let Some(tvdb) = tvdb {
                        results.items = cancellable(
                            flag,
                            provider.match_show_by_tvdb(
                                tvdb,
                                hint.tmdb,
                                hint.imdb.as_deref(),
                                &settings.language,
                            ),
                        )
                        .await?;
                    } else {
                        if let Some(imdb) = &hint.imdb {
                            results.items = cancellable(
                                flag,
                                provider.find_by_imdb(imdb, &entry.kind, &settings.language),
                            )
                            .await?;
                        }
                        if let Some(media_id) = hint.tmdb {
                            let cache_key = (entry.kind.clone(), media_id);
                            let media = if let Some(media) = details.get(&cache_key) {
                                media.clone()
                            } else {
                                let media = cancellable(
                                    flag,
                                    provider.details(media_id, &entry.kind, &settings.language),
                                )
                                .await?;
                                details.insert(cache_key, media.clone());
                                media
                            };
                            if hint.imdb.is_some()
                                && !results.items.iter().any(|m| m.id == media_id)
                            {
                                return Err(failure("library_match_identity"));
                            }
                            results.items = vec![media];
                        } else if hint.imdb.is_none() {
                            if entry.query.trim().is_empty() {
                                return Err(failure("library_match_query"));
                            }
                            let mut seen = HashSet::new();
                            let mut remaining_pages = 3;
                            'titles: for title in crate::recognize::tmdb_title_queries(&entry.query)
                            {
                                for page in 1.. {
                                    if remaining_pages == 0 {
                                        results.truncated = true;
                                        break 'titles;
                                    }
                                    remaining_pages -= 1;
                                    let response = cancellable(
                                        flag,
                                        provider.browse(
                                            &BrowseRequest {
                                                kind: entry.kind.clone(),
                                                source: BrowseSource::Search,
                                                query: title.clone(),
                                                page,
                                                ..Default::default()
                                            },
                                            &settings.language,
                                        ),
                                    )
                                    .await?;
                                    for item in response.items {
                                        if seen.insert(item.id) {
                                            if results.items.len() == 60 {
                                                results.truncated = true;
                                                break 'titles;
                                            }
                                            results.items.push(item);
                                        }
                                    }
                                    if response.total_pages <= page {
                                        break;
                                    }
                                    if results.items.len() == 60 {
                                        results.truncated = true;
                                        break 'titles;
                                    }
                                }
                            }
                        }
                    }
                    searches.insert(key, results.clone());
                    results
                };
                entry.truncated = results.truncated;
                entry.candidates = results.items;
                if let Some(MatchNfo::Tv(nfo)) = &sidecar {
                    if let Some(group) = &nfo.episode_group {
                        for candidate in &mut entry.candidates {
                            candidate.episode_group = Some(group.clone());
                        }
                    }
                }
                let direct = hint.tmdb.is_some() || hint.imdb.is_some() || tvdb.is_some();
                let exact: Vec<_> = entry
                    .candidates
                    .iter()
                    .filter(|m| {
                        direct
                            || (matches_media_title(m, &entry.query)
                                && entry.year.is_none_or(|year| m.year == year.to_string()))
                    })
                    .collect();
                if !entry.truncated && exact.len() == 1 {
                    entry.recommended_id = Some(exact[0].id);
                }
                let accepted = Accepted {
                    file,
                    previous,
                    nfo: sidecar,
                };
                accepted.verify(&root)?;
                saved.accepted.insert(accepted.file.id.clone(), accepted);
                Ok(())
            }
            .await;
            if let Err(error) = result {
                if error.code == "cancelled" {
                    return Err(error);
                }
                entry.candidates.clear();
                entry.recommended_id = None;
                entry.error = Some(error);
            }
            saved.plan.entries.push(entry);
            job.title = format!("TMDB · {}/{}", index + 1, total);
            self.db.put("jobs", &job.id, &job)?;
            self.emit("jobs", &job.title);
        }
        cancel(flag)?;
        settings_match(&self.settings()?, &saved)?;
        self.check_classification_revision(&saved.policy_revision)?;
        Ok(saved)
    }
}
