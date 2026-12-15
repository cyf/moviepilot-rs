use super::*;
use crate::{
    providers::{CatalogProvider, MetadataProvider},
    recognize::matches_media_title,
    service::SavedPlan,
};

impl Engine {
    pub async fn preview_intake_match(
        self: &Arc<Self>,
        request: IntakeMatchRequest,
    ) -> Result<IntakeMatchReview> {
        let record = self.checked_intake_entry(&request.id, &request.revision)?;
        if !matches!(record.entry.state, IntakeState::Review | IntakeState::Ready) {
            return Err(failure("intake_state"));
        }
        if record.entry.organization.is_some() && self.intake_plan_has_writes(&record)? {
            return Err(failure("intake_interrupted"));
        }
        if request.query.as_ref().is_some_and(|v| {
            v.trim().is_empty() || v.chars().count() > 200 || v.chars().any(char::is_control)
        }) || request
            .kind
            .as_deref()
            .is_some_and(|v| !matches!(v, "movie" | "tv"))
        {
            return Err(failure("validation"));
        }
        let source = self.saved_intake_source(&record.entry.source_id)?;
        let (root, _) = filesystem::check_entry(&source, &record)?;
        let settings = self.settings()?;
        let key = config_key(&settings, &source.source)?;
        let words = self.recognition_words(&[])?;
        let mut hints = if request.query.is_some() {
            crate::library::matching::hints::Hints {
                recognition: record.entry.recognition.clone(),
                tmdb: None,
                imdb: None,
                season_defaulted: false,
            }
        } else if Path::new(&record.entry.path).is_dir() {
            crate::library::matching::hints::infer_disc(
                &root,
                Path::new(&record.entry.path),
                &words,
            )?
        } else {
            crate::library::matching::hints::infer(&root, Path::new(&record.entry.path), &words)?
        };
        let recognition = if let Some(query) = request.query.as_ref() {
            words.recognize(query)?
        } else {
            hints.recognition.clone()
        };
        if source
            .source
            .kind
            .as_ref()
            .zip(request.kind.as_ref())
            .is_some_and(|(allowed, requested)| allowed != requested)
        {
            return Err(failure("intake_identity"));
        }
        let infer_kind = source.source.kind.is_none()
            && request.kind.is_none()
            && request.query.is_none()
            && recognition.tmdb_tv.is_none();
        let mut kind = source
            .source
            .kind
            .clone()
            .or(request.kind.clone())
            .unwrap_or_else(|| {
                if recognition.tmdb_tv.unwrap_or_else(|| {
                    record.entry.recognition.season.is_some()
                        || !record.entry.recognition.episodes.is_empty()
                }) {
                    "tv"
                } else {
                    "movie"
                }
                .into()
            });
        let mut movie_nfo_ids = None;
        let mut tv_nfo = None;
        if request.query.is_none() {
            let path = Path::new(&record.entry.path);
            let mut budget = 0;
            let tv = if kind == "tv" {
                Some(crate::library::nfo::tv_hints(&root, path, &mut budget)?)
            } else if infer_kind {
                let evidence = crate::library::nfo::episode_hints(&root, path, &mut budget)?;
                (evidence.coordinates.is_some() || evidence.episode_group.is_some())
                    .then_some(evidence)
            } else {
                None
            };
            let (tmdb, imdb) = if let Some(evidence) = tv {
                kind = "tv".into();
                if let Some((season, episodes)) = &evidence.coordinates {
                    let path = &hints.recognition;
                    if path.season.is_some_and(|number| number != *season)
                        || (!path.episodes.is_empty() && path.episodes != *episodes)
                    {
                        return Err(failure("intake_identity"));
                    }
                }
                let ids = (evidence.tmdb, evidence.imdb.clone());
                tv_nfo = (evidence != Default::default()).then_some(evidence);
                ids
            } else {
                let ids = crate::library::nfo::movie_ids(&root, path, &mut budget)?;
                movie_nfo_ids = (ids.0.is_some() || ids.1.is_some()).then(|| ids.clone());
                ids
            };
            if hints.tmdb.zip(tmdb).is_some_and(|(path, nfo)| path != nfo)
                || hints
                    .imdb
                    .as_ref()
                    .zip(imdb.as_ref())
                    .is_some_and(|(path, nfo)| path != nfo)
            {
                return Err(failure("intake_identity"));
            }
            hints.tmdb = hints.tmdb.or(tmdb);
            hints.imdb = hints.imdb.or(imdb);
        }
        let query = recognition.title.clone();
        let tvdb = tv_nfo.as_ref().and_then(|nfo| nfo.tvdb);
        if query.trim().is_empty() && hints.tmdb.is_none() && hints.imdb.is_none() && tvdb.is_none()
        {
            return Err(failure("validation"));
        }
        let job = self.job("intake_match", &query)?;
        let flag = Arc::new(AtomicBool::new(false));
        lock(&self.cancellations)?.insert(job.id.clone(), flag.clone());
        let result = async {
            let provider = self.tmdb()?;
            let mut truncated = false;
            let mut candidates = if let Some(tvdb) = tvdb {
                cancellable(
                    &flag,
                    provider.match_show_by_tvdb(
                        tvdb,
                        hints.tmdb,
                        hints.imdb.as_deref(),
                        &settings.language,
                    ),
                )
                .await?
            } else if request.query.is_none() && (hints.tmdb.is_some() || hints.imdb.is_some()) {
                if let Some(tmdb) = hints.tmdb {
                    let media =
                        cancellable(&flag, provider.details(tmdb, &kind, &settings.language))
                            .await?;
                    if media.id != tmdb || media.kind != kind {
                        return Err(failure("intake_identity"));
                    }
                    if let Some(imdb) = hints.imdb.as_ref() {
                        let found = cancellable(
                            &flag,
                            provider.find_by_imdb(imdb, &kind, &settings.language),
                        )
                        .await?;
                        if !found.iter().any(|v| v.id == tmdb && v.kind == kind) {
                            return Err(failure("intake_identity"));
                        }
                    }
                    vec![media]
                } else if let Some(imdb) = hints.imdb.as_ref() {
                    cancellable(
                        &flag,
                        provider.find_by_imdb(imdb, &kind, &settings.language),
                    )
                    .await?
                } else {
                    vec![]
                }
            } else {
                let mut items = Vec::new();
                let mut seen = std::collections::HashSet::new();
                for page in 1..=3 {
                    let response = cancellable(
                        &flag,
                        provider.browse(
                            &BrowseRequest {
                                kind: kind.clone(),
                                source: BrowseSource::Search,
                                query: query.clone(),
                                page,
                                ..Default::default()
                            },
                            &settings.language,
                        ),
                    )
                    .await?;
                    truncated = response.total_pages > page;
                    for item in response.items {
                        if seen.insert(item.id) {
                            if items.len() >= 60 {
                                truncated = true;
                                break;
                            }
                            items.push(item);
                        }
                    }
                    if !truncated || items.len() >= 60 {
                        break;
                    }
                }
                items
            };
            cancel(&flag)?;
            candidates.retain(|m| m.id > 0 && m.kind == kind);
            if candidates.len() > 60 {
                truncated = true;
                candidates.truncate(60);
            }
            let mut seen = std::collections::HashSet::new();
            candidates.retain(|v| seen.insert(v.id));
            if let Some(group) = tv_nfo.as_ref().and_then(|nfo| nfo.episode_group.as_ref()) {
                for candidate in &mut candidates {
                    candidate.episode_group = Some(group.clone());
                }
            }
            let exact: Vec<_> = candidates
                .iter()
                .filter(|m| {
                    let year = recognition.year;
                    let explicit = request.query.is_none()
                        && (hints.tmdb == Some(m.id) || hints.imdb.is_some() || tvdb.is_some());
                    explicit
                        || (matches_media_title(m, &query)
                            && year.is_none_or(|y| m.year == y.to_string()))
                })
                .collect();
            let recommended_id = if !truncated && exact.len() == 1 {
                Some(exact[0].id)
            } else {
                None
            };
            let _gate = try_config(self)?;
            let mut current = self.checked_intake_entry(&request.id, &request.revision)?;
            let latest = self.saved_intake_source(&source.source.id)?;
            filesystem::check_entry(&latest, &current)?;
            if config_key(&self.settings()?, &latest.source)? != key {
                return Err(failure("intake_changed"));
            }
            current.movie_nfo_ids = movie_nfo_ids;
            current.tv_nfo = tv_nfo;
            current.verify_nfo(&root)?;
            let (season, episodes) = match &current.tv_nfo {
                Some(crate::library::nfo::TvHints {
                    coordinates: Some((season, episodes)),
                    ..
                }) => (Some(*season), episodes.clone()),
                Some(nfo) if nfo.episode_group.is_some() => (None, Vec::new()),
                _ => (
                    current.entry.recognition.season,
                    current.entry.recognition.episodes.clone(),
                ),
            };
            let mut review = IntakeMatchReview {
                entry_id: request.id.clone(),
                revision: String::new(),
                query,
                kind,
                year: recognition.year,
                season,
                episodes,
                candidates,
                recommended_id,
                truncated,
            };
            current.match_key = Some(key.clone());
            current.config_key = key;
            current.entry.organization = None;
            current.entry.media = None;
            current.entry.state = IntakeState::Review;
            current.entry.error = if recommended_id.is_none() {
                Some(failure("intake_ambiguous"))
            } else {
                None
            };
            current.entry.match_review = Some(review.clone());
            self.put_intake_entry(&mut current)?;
            review.revision = current.entry.revision.clone();
            current.entry.match_review = Some(review.clone());
            self.db.put("intake_entries", &current.entry.id, &current)?;
            Ok(review)
        }
        .await;
        if let Err(error) = &result {
            let _ = self.intake_review_error(&request.id, &request.revision, error);
        }
        lock(&self.cancellations)?.remove(&job.id);
        self.finish(job, &result.as_ref().map(|_| ()).map_err(Clone::clone))?;
        result
    }

    pub async fn preview_intake_organization(
        self: &Arc<Self>,
        request: IntakeOrganizationRequest,
    ) -> Result<IntakeEntry> {
        let record = self.checked_intake_entry(&request.id, &request.revision)?;
        if !matches!(record.entry.state, IntakeState::Review | IntakeState::Ready) {
            return Err(failure("intake_state"));
        }
        if self.intake_plan_has_writes(&record)? {
            return Err(failure("intake_interrupted"));
        }
        let review = record
            .entry
            .match_review
            .as_ref()
            .ok_or_else(|| failure("intake_identity"))?;
        let candidate = review
            .candidates
            .iter()
            .find(|media| media.id == request.media_id)
            .ok_or_else(|| failure("intake_identity"))?;
        let episode_group = candidate.episode_group.clone();
        let source = self.saved_intake_source(&record.entry.source_id)?;
        let (root, destination) = filesystem::check_entry(&source, &record)?;
        record.verify_nfo(&root)?;
        let settings = self.settings()?;
        let key = config_key(&settings, &source.source)?;
        if record.match_key.as_deref() != Some(&key) {
            return Err(failure("intake_changed"));
        }
        let mut recognition = record.entry.recognition.clone();
        if review.kind == "tv" {
            if request.season.is_none_or(|v| v > 99)
                || request.episodes.is_empty()
                || request.episodes.len() > 500
                || request.episodes.iter().any(|v| *v == 0 || *v > 999)
            {
                return Err(failure("intake_identity"));
            }
            recognition.season = request.season;
            recognition.episodes = request.episodes.clone();
            recognition.episodes.sort_unstable();
            recognition.episodes.dedup();
        } else {
            recognition.season = None;
            recognition.episodes.clear();
        }
        let job = self.job("intake_preview", &record.entry.path)?;
        let flag = Arc::new(AtomicBool::new(false));
        lock(&self.cancellations)?.insert(job.id.clone(), flag.clone());
        let result = async {
            let provider = self.metadata_provider_for(MetadataProviderKind::Tmdb)?;
            let mut media = cancellable(
                &flag,
                provider.details(request.media_id, &review.kind, &settings.language),
            )
            .await?;
            if media.id != request.media_id || media.kind != review.kind {
                return Err(failure("intake_identity"));
            }
            if let Some(tvdb) = record.tv_nfo.as_ref().and_then(|nfo| nfo.tvdb) {
                if media.facts.tvdb_id.is_some_and(|id| id != tvdb) {
                    return Err(failure("intake_identity"));
                }
                media.facts.tvdb_id = Some(tvdb);
            }
            media.episode_group = episode_group;
            let media = cancellable(&flag, self.pin_episode_order(&media)).await?;
            if media.kind == "tv" {
                let number = recognition
                    .season
                    .ok_or_else(|| failure("intake_identity"))?;
                let season = cancellable(
                    &flag,
                    self.ordered_season(&media, number, &settings.language),
                )
                .await?;
                if season.season != number
                    || recognition.episodes.iter().any(|ep| {
                        !season
                            .episodes
                            .iter()
                            .any(|v| v.episode == *ep && v.season == season.season)
                    })
                {
                    return Err(failure("intake_identity"));
                }
            }
            let policy = self.classification_library()?.state.policy;
            let classification = cancellable(
                &flag,
                self.prepare_classification(Some(&media), &policy, None),
            )
            .await?;
            let mut classified = classification
                .media
                .ok_or_else(|| failure("intake_identity"))?;
            classified.episode_group = media.episode_group;
            classified.episode_order_revision = media.episode_order_revision;
            let media = classified;
            self.check_classification_revision(&classification.revision)?;
            let words = self.recognition_words(&[])?;
            let recognition_rules = Some(words.snapshot());
            let path = record.entry.path.clone();
            let rules = settings.naming.clone();
            let subtitle_language = settings.subtitle_default_language.clone();
            let media_copy = media.clone();
            let category = classification.snapshot.clone();
            let catalog = if crate::naming::needs_catalog(&rules, &media) {
                let season = (media.kind == "tv" && crate::naming::needs_season_catalog(&rules))
                    .then(|| {
                        recognition
                            .season
                            .or_else(|| (!recognition.episodes.is_empty()).then_some(1))
                    })
                    .flatten();
                Some(
                    cancellable(
                        &flag,
                        self.naming_catalog(&media, season.as_slice(), &settings.language),
                    )
                    .await?,
                )
            } else {
                None
            };
            let exclusions = self.transfer_exclusions()?;
            let customization = self.naming_customization_matcher()?;
            let (plan, signatures, recognition_overrides, recognition) =
                tokio::task::spawn_blocking(move || -> Result<_> {
                    let path = Path::new(&path);
                    if path.is_dir() {
                        crate::library::checked_directory(&root, path)?;
                    } else {
                        crate::library::checked_file(&root, path)?;
                        let relative = path
                            .strip_prefix(&root)
                            .map_err(|_| failure("intake_source_changed"))?;
                        crate::organize::apply_folder_quality(
                            relative,
                            &words,
                            &media_copy,
                            &mut recognition,
                        )?;
                    }
                    let (plan, recognitions) =
                        crate::organize::preview_classified_with_recognition(
                            path,
                            &destination,
                            &media_copy,
                            &rules,
                            &words,
                            crate::organize::PreviewOptions {
                                classification: category.as_ref(),
                                confirmed: Some(&recognition),
                                catalog: catalog.as_ref(),
                                subtitle_language: &subtitle_language,
                                exclusions: &exclusions,
                                customization: &customization,
                                ..Default::default()
                            },
                        )?;
                    let signatures = plan
                        .entries
                        .iter()
                        .map(|e| Ok((e.source.clone(), crate::organize::entry_signature(e)?)))
                        .collect::<Result<HashMap<_, _>>>()?;
                    Ok((plan, signatures, recognitions, recognition))
                })
                .await
                .map_err(|_| failure("internal"))??;
            cancel(&flag)?;
            let _gate = try_config(self)?;
            let mut current = self.checked_intake_entry(&request.id, &request.revision)?;
            let latest = self.saved_intake_source(&source.source.id)?;
            let (root, _) = filesystem::check_entry(&latest, &current)?;
            current.verify_nfo(&root)?;
            if config_key(&self.settings()?, &latest.source)? != key {
                return Err(failure("intake_changed"));
            }
            self.check_classification_revision(&classification.revision)?;
            self.db.put(
                "plans",
                &plan.id,
                &SavedPlan {
                    identified_tv: None,
                    organization_epoch: self.db.get("organization_epoch", "current")?,
                    torrent_manifest: None,
                    recognition_rules,
                    plan: plan.clone(),
                    media: media.clone(),
                    library_root: source.source.destination_path.clone(),
                    source_signatures: signatures,
                    reused_files: Default::default(),
                    download_task_ids: vec![],
                    completed_download_task_id: None,
                    intake: Some(PlanGuard {
                        entry_id: current.entry.id.clone(),
                        source_revision: source.source.revision.clone(),
                        plan_id: plan.id.clone(),
                        config_key: key,
                    }),
                    recognition_overrides,
                    tv_sidecars: Default::default(),
                    movie_identities: Default::default(),
                    location: Some(LibraryLocation {
                        root: source.source.destination_path.clone(),
                        identity: source.destination_identity.clone(),
                    }),
                },
            )?;
            current.entry.media = Some(media);
            current.entry.recognition = recognition;
            current.entry.organization = Some(plan);
            current.entry.state = IntakeState::Ready;
            current.entry.error = None;
            self.put_intake_entry(&mut current)?;
            Ok(current.entry)
        }
        .await;
        if let Err(error) = &result {
            let _ = self.intake_review_error(&request.id, &request.revision, error);
        }
        lock(&self.cancellations)?.remove(&job.id);
        self.finish(job, &result.as_ref().map(|_| ()).map_err(Clone::clone))?;
        result
    }
    pub(super) fn intake_plan_has_writes(&self, record: &SavedEntry) -> Result<bool> {
        if record.scraped
            || self
                .db
                .get::<bool>("intake_organized", &record.entry.id)?
                .unwrap_or(false)
        {
            return Ok(true);
        }
        if let Some(plan) = &record.entry.organization {
            for entry in &plan.entries {
                if self
                    .db
                    .get::<bool>(
                        "organized_files",
                        &format!("{}:{}", plan.id, entry.destination),
                    )?
                    .unwrap_or(false)
                {
                    return Ok(true);
                }
                if record.entry.job_id.is_some() {
                    match std::fs::symlink_metadata(&entry.destination) {
                        Ok(_) => return Ok(true),
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                        Err(_) => return Ok(true),
                    }
                }
            }
        }
        Ok(false)
    }
}
