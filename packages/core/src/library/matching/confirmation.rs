use super::*;

impl Engine {
    pub async fn execute_library_matches(
        self: &Arc<Self>,
        plan_id: String,
        mut selections: Vec<LibraryMatchSelection>,
    ) -> Result<LibraryMatchResult> {
        normalize_selections(&mut selections)?;
        let _permit = self
            .organization_gate
            .try_acquire()
            .map_err(|_| failure("busy"))?;
        if let Some(result) = self
            .db
            .get::<LibraryMatchResult>("library_match_results", &plan_id)?
        {
            if result.selections == selections {
                return Ok(result);
            }
            return Err(failure("library_match_selection"));
        }
        let saved: SavedPlan = self
            .db
            .get("library_match_plans", &plan_id)?
            .ok_or_else(|| failure("not_found"))?;
        for selection in &selections {
            let entry = saved
                .plan
                .entries
                .iter()
                .find(|e| e.file_id == selection.file_id)
                .ok_or_else(|| failure("library_match_selection"))?;
            for candidate in &entry.candidates {
                candidate.require_tmdb()?;
            }
            if entry.error.is_some()
                || !entry.candidates.iter().any(|m| m.id == selection.media_id)
                || !saved.accepted.contains_key(&selection.file_id)
            {
                return Err(failure("library_match_selection"));
            }
            if (entry.kind == "tv" && (selection.season.is_none() || selection.episodes.is_empty()))
                || (entry.kind == "movie"
                    && (selection.season.is_some() || !selection.episodes.is_empty()))
            {
                return Err(failure("library_episodes"));
            }
        }
        let mut job = self.job("library_match", "TMDB")?;
        let flag = Arc::new(AtomicBool::new(false));
        lock(&self.cancellations)?.insert(job.id.clone(), flag.clone());
        let result = self
            .apply_library_matches(saved, selections, &mut job, &flag, None)
            .await;
        lock(&self.cancellations)?.remove(&job.id);
        self.finish(job, &result.as_ref().map(|_| ()).map_err(Clone::clone))?;
        result
    }
    pub(super) async fn apply_library_matches(
        self: &Arc<Self>,
        saved: SavedPlan,
        selections: Vec<LibraryMatchSelection>,
        job: &mut Job,
        flag: &Arc<AtomicBool>,
        automatic: Option<AutoMatchBatch>,
    ) -> Result<LibraryMatchResult> {
        settings_match(&self.settings()?, &saved)?;
        self.check_classification_revision(&saved.policy_revision)?;
        let root = library_root(&saved.plan.root)?;
        let policy = self.classification_library()?.state.policy;
        let provider = self.metadata_provider_for(MetadataProviderKind::Tmdb)?;
        let plan_id = saved.plan.id.clone();
        let mut metadata = HashMap::<_, (Media, Option<ClassificationSnapshot>)>::new();
        let mut seasons = HashMap::new();
        let mut files = Vec::new();
        let mut result = LibraryMatchResult {
            plan_id: plan_id.clone(),
            selections: vec![],
            items: vec![],
            completed_at: now(),
        };
        for (index, selection) in selections.iter().enumerate() {
            cancel(&flag)?;
            let accepted = saved
                .accepted
                .get(&selection.file_id)
                .ok_or_else(|| failure("library_match_selection"))?;
            accepted.verify(&root)?;
            let entry = saved
                .plan
                .entries
                .iter()
                .find(|e| e.file_id == selection.file_id)
                .ok_or_else(|| failure("library_match_selection"))?;
            let metadata_result: Result<_> = async {
                let group = entry
                    .candidates
                    .iter()
                    .find(|media| media.id == selection.media_id)
                    .and_then(|media| media.episode_group.clone());
                let tvdb = match &accepted.nfo {
                    Some(MatchNfo::Tv(nfo)) => nfo.tvdb,
                    _ => None,
                };
                let key = (entry.kind.clone(), selection.media_id, group.clone(), tvdb);
                let (media, classification) = if let Some(value) = metadata.get(&key) {
                    value.clone()
                } else {
                    let mut media = cancellable(
                        &flag,
                        provider.details(selection.media_id, &entry.kind, &saved.plan.language),
                    )
                    .await?;
                    if media.id != selection.media_id || media.kind != entry.kind {
                        return Err(failure("library_match_identity"));
                    }
                    if let Some(tvdb) = tvdb {
                        if media.facts.tvdb_id.is_some_and(|id| id != tvdb) {
                            return Err(failure("library_match_identity"));
                        }
                        media.facts.tvdb_id = Some(tvdb);
                    }
                    let (mut media, classification) =
                        cancellable(&flag, self.classify_media(&media, &policy, None)).await?;
                    media.episode_group = group;
                    let media = cancellable(&flag, self.pin_episode_order(&media)).await?;
                    let value = (media, classification);
                    metadata.insert(key, value.clone());
                    value
                };
                if let Some(season) = selection.season {
                    let key = (
                        selection.media_id,
                        media.episode_order_revision.clone(),
                        season,
                    );
                    if let std::collections::hash_map::Entry::Vacant(entry) =
                        seasons.entry(key.clone())
                    {
                        let response = cancellable(
                            flag,
                            self.ordered_season(&media, season, &saved.plan.language),
                        )
                        .await;
                        entry.insert(response);
                    }
                    let season = seasons[&key].as_ref().map_err(Clone::clone)?;
                    if selection
                        .episodes
                        .iter()
                        .any(|ep| !season.episodes.iter().any(|e| e.episode == *ep))
                    {
                        return Err(failure("library_episodes"));
                    }
                }
                Ok((media, classification))
            }
            .await;
            let (media, classification) = match metadata_result {
                Ok(value) => value,
                Err(error) if automatic.is_some() && error.code != "cancelled" => {
                    tracing::debug!(code=%error.code, "Automatic library match deferred");
                    continue;
                }
                Err(error) => return Err(error),
            };
            let mut file = accepted.file.clone();
            let mut recognition = file.recognition.clone();
            recognition.season = selection.season;
            recognition.episodes = selection.episodes.clone();
            let item = LibraryItem {
                location: accepted.previous.as_ref().and_then(|p| p.location.clone()),
                id: accepted
                    .previous
                    .as_ref()
                    .map(|p| p.id.clone())
                    .unwrap_or_else(id),
                media,
                classification,
                path: file.path.clone(),
                added_at: accepted
                    .previous
                    .as_ref()
                    .map(|p| p.added_at.clone())
                    .unwrap_or_else(now),
                recognition: Some(recognition),
                availability: LibraryAvailability::Present,
                checked_at: Some(now()),
            };
            file.library_item_id = Some(item.id.clone());
            files.push(file);
            result.items.push(item);
            result.selections.push(selection.clone());
            job.title = format!("TMDB · {}/{}", index + 1, selections.len());
            self.db.put("jobs", &job.id, job)?;
            self.emit("jobs", &job.title);
        }
        cancel(&flag)?;
        let engine = self.clone();
        let flag = flag.clone();
        let job_id = job.id.clone();
        tokio::task::spawn_blocking(move || -> Result<LibraryMatchResult> {
            let result = engine.db.write_once(|tx| {
                let settings: Settings = tx.get("settings", "main")?.unwrap_or_default();
                let policy: ClassificationState =
                    tx.get("classification", "state")?.unwrap_or_default();
                settings_match(&settings, &saved)?;
                if policy.policy.revision != saved.policy_revision {
                    return Err(failure("library_match_changed"));
                }
                if let Some(batch) = &automatic {
                    batch.verify(&settings, tx)?;
                } else {
                    let current: Option<SavedPlan> = tx.get("library_match_plans", &plan_id)?;
                    if !equal(&current, &Some(saved.clone()))? {
                        return Err(failure("library_match_changed"));
                    }
                }
                let mut revisions: crate::library::renames::FileRevisions = tx
                    .get("library_scan", "file_revisions")?
                    .unwrap_or_default();
                for ((selection, file), item) in
                    result.selections.iter().zip(&files).zip(&result.items)
                {
                    cancel(&flag)?;
                    let accepted = saved
                        .accepted
                        .get(&selection.file_id)
                        .ok_or_else(|| failure("library_match_selection"))?;
                    accepted.verify(&root)?;
                    let current: Option<LibraryFile> =
                        tx.get("library_files", &selection.file_id)?;
                    let previous: Option<LibraryItem> = accepted
                        .previous
                        .as_ref()
                        .map(|p| tx.get("library", &p.id))
                        .transpose()?
                        .flatten();
                    if !equal(&current, &Some(accepted.file.clone()))?
                        || !equal(&previous, &accepted.previous)?
                    {
                        return Err(failure("library_match_changed"));
                    }
                    write_document(tx, "library_files", &file.id, file)?;
                    write_document(tx, "library", &item.id, item)?;
                    if item.location.is_none() {
                        let path = checked_file(&root, Path::new(&item.path))?;
                        let revision = crate::storage_browser::filesystem::signature(&path)?;
                        revisions
                            .insert(item.id.clone(), (crate::library::path_key(&path), revision));
                    }
                }
                cancel(&flag)?;
                tx.put("library_scan", "file_revisions", &revisions)?;
                if let Some(batch) = automatic {
                    batch.commit(tx, result.items.len(), &job_id)?;
                } else {
                    tx.delete("library_match_plans", &plan_id)?;
                }
                if !result.items.is_empty() {
                    write_document(tx, "library_match_results", &plan_id, &result)?;
                }
                Ok(result)
            })?;
            if !result.items.is_empty() {
                engine.emit("library", "Online library matches saved");
            }
            Ok(result)
        })
        .await
        .map_err(|_| failure("internal"))?
    }
}
