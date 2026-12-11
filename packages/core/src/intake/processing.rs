use super::*;
use crate::media_server::refresh::RefreshFiles;
use crate::service::{organized_video_paths, SavedPlan};

impl Engine {
    pub(crate) fn validate_intake_plan(&self, plan: &SavedPlan) -> Result<()> {
        self.validate_intake_plan_member(plan, None)
    }

    pub(crate) fn validate_intake_plan_member(
        &self,
        plan: &SavedPlan,
        member: Option<&Path>,
    ) -> Result<()> {
        let Some(guard) = &plan.intake else {
            return Ok(());
        };
        let record = self.saved_intake_entry(&guard.entry_id)?;
        if record.entry.state != IntakeState::Running
            || record
                .entry
                .organization
                .as_ref()
                .is_none_or(|p| p.id != guard.plan_id)
            || record.entry.source_revision != guard.source_revision
        {
            return Err(failure("intake_changed"));
        }
        let source = self.saved_intake_source(&record.entry.source_id)?;
        let (root, _) = filesystem::check_entry_with_member(&source, &record, member)?;
        if member.is_none() {
            record.verify_nfo(&root)?;
        }
        if config_key(&self.settings()?, &source.source)? != guard.config_key {
            return Err(failure("intake_changed"));
        }
        if let Some(classification) = &plan.plan.classification {
            self.check_classification_revision(&classification.policy_revision)?;
        }
        // Every companion belongs to the admitted physical source root as well.
        if let Some(path) = member {
            crate::library::checked_file(&root, path)?;
        } else {
            for entry in &plan.plan.entries {
                crate::library::checked_file(&root, Path::new(&entry.source))?;
            }
        }
        Ok(())
    }
    fn intake_checkpoint(&self, record: &SavedEntry, flag: &AtomicBool) -> Result<SavedSource> {
        cancel(flag)?;
        let latest = self.saved_intake_entry(&record.entry.id)?;
        if latest.entry.revision != record.entry.revision
            || latest.entry.state != IntakeState::Running
        {
            return Err(failure("intake_changed"));
        }
        let source = self.saved_intake_source(&record.entry.source_id)?;
        filesystem::check_entry(&source, record)?;
        if config_key(&self.settings()?, &source.source)? != record.config_key {
            return Err(failure("intake_changed"));
        }
        if let Some(plan) = record.entry.organization.as_ref() {
            let saved: SavedPlan = self
                .db
                .get("plans", &plan.id)?
                .ok_or_else(|| failure("not_found"))?;
            self.validate_intake_plan(&saved)?;
        }
        Ok(source)
    }
    pub fn execute_intake_entry(self: &Arc<Self>, request: IntakeExecuteRequest) -> Result<Job> {
        self.start_intake_execution(request, Arc::new(AtomicBool::new(false)))
            .map(|(job, _)| job)
    }
    pub(crate) fn start_intake_execution(
        self: &Arc<Self>,
        request: IntakeExecuteRequest,
        flag: Arc<AtomicBool>,
    ) -> Result<(Job, tokio::task::JoinHandle<Result<()>>)> {
        if !request.confirmed {
            return Err(failure("intake_confirmation"));
        }
        cancel(&flag)?;
        let permit = self
            .intake_execution_gate
            .clone()
            .try_acquire_owned()
            .map_err(|_| failure("busy"))?;
        let _gate = try_config(self)?;
        let mut record = self.checked_intake_entry(&request.id, &request.revision)?;
        if record.entry.state != IntakeState::Ready || record.entry.organization.is_none() {
            return Err(failure("intake_state"));
        }
        let source = self.saved_intake_source(&record.entry.source_id)?;
        filesystem::check_entry(&source, &record)?;
        if config_key(&self.settings()?, &source.source)? != record.config_key {
            return Err(failure("intake_changed"));
        }
        let job = self.job(
            "intake",
            record
                .entry
                .media
                .as_ref()
                .map(|m| m.title.as_str())
                .unwrap_or(&record.entry.path),
        )?;
        record.entry.state = IntakeState::Running;
        record.entry.job_id = Some(job.id.clone());
        record.entry.error = None;
        self.put_intake_entry(&mut record)?;
        lock(&self.cancellations)?.insert(job.id.clone(), flag.clone());
        let engine = self.clone();
        let running = job.clone();
        let worker = tokio::spawn(async move {
            let result = engine.perform_intake(&mut record, &flag).await;
            // Capture successful journaled files even when a later companion or scrape failed.
            if let Ok(items) = engine.intake_library_items(&record) {
                record.entry.library_item_ids = items.into_iter().map(|i| i.id).collect();
            }
            record.entry.state = if result.is_ok() {
                IntakeState::Completed
            } else {
                IntakeState::Review
            };
            record.entry.error = result.as_ref().err().cloned();
            let persisted = engine.put_intake_entry(&mut record);
            if let Err(error) = &persisted {
                tracing::error!(code=%error.code,"Intake outcome could not be persisted");
            }
            let result = result.and(persisted);
            let finished = engine.finish(running.clone(), &result);
            if let Ok(mut cancellations) = lock(&engine.cancellations) {
                cancellations.remove(&running.id);
            }
            drop(permit);
            result.and(finished.map(|_| ()))
        });
        Ok((job, worker))
    }
    fn intake_library_items(&self, record: &SavedEntry) -> Result<Vec<LibraryItem>> {
        let Some(plan) = &record.entry.organization else {
            return Ok(vec![]);
        };
        let items: Vec<LibraryItem> = self.db.list("library")?;
        Ok(items
            .into_iter()
            .filter(|item| {
                plan.entries
                    .iter()
                    .any(|e| e.kind == OrganizationFileKind::Video && e.destination == item.path)
                    && item
                        .location
                        .as_ref()
                        .is_some_and(|location| location.identity == record.destination_identity)
            })
            .collect())
    }
    pub(crate) fn publish_intake_scrape<T: serde::Serialize>(
        &self,
        entry_id: &str,
        revision: &str,
        plan_id: &str,
        saved_plan: &T,
        flag: &AtomicBool,
    ) -> Result<()> {
        let _gate = try_config(self)?;
        let mut record = self.checked_intake_entry(entry_id, revision)?;
        self.intake_checkpoint(&record, flag)?;
        if record.scrape_plan_id.is_some() {
            return Err(failure("intake_changed"));
        }
        record.scrape_plan_id = Some(plan_id.into());
        record.entry.revision = id();
        record.entry.updated_at = now();
        self.db.write_once(|tx| {
            crate::db::write_document(tx, "scrape_plans", plan_id, saved_plan)?;
            crate::db::write_document(tx, "intake_entries", entry_id, &record)?;
            cancel(flag)?;
            Ok(())
        })?;
        self.emit("intake", "Intake metadata preview ready");
        Ok(())
    }
    async fn verify_intake_outputs(
        self: &Arc<Self>,
        record: &SavedEntry,
        flag: &Arc<AtomicBool>,
    ) -> Result<()> {
        let _permit = self
            .organization_gate
            .clone()
            .try_acquire_owned()
            .map_err(|_| failure("busy"))?;
        let engine = self.clone();
        let record = record.clone();
        let flag = flag.clone();
        tokio::task::spawn_blocking(move || -> Result<()> {
            let _gate = lock(&engine.intake_config_gate)?;
            let source = engine.intake_checkpoint(&record, &flag)?;
            let (input, output) = filesystem::roots(&source)?;
            let plan = record.entry.organization.as_ref().ok_or_else(|| failure("intake_state"))?;
            let saved: SavedPlan = engine.db.get("plans", &plan.id)?.ok_or_else(|| failure("not_found"))?;
            crate::organize::validate_entries(&saved.plan)?;
            for entry in &saved.plan.entries {
                cancel(&flag)?;
                let source = crate::library::checked_file(&input, Path::new(&entry.source))?;
                if saved.source_signatures.get(&entry.source) != Some(&crate::organize::entry_signature(entry)?) {
                    return Err(failure("intake_source_changed"));
                }
                let changed = || AppError::new("destination_changed", "A previously organized video or subtitle is missing or changed. Review the saved intake journal; existing files are preserved.");
                if engine.db.get::<bool>("organized_files", &format!("{}:{}", plan.id, entry.destination))? != Some(true) {
                    return Err(changed());
                }
                let destination = crate::library::checked_file(&output, Path::new(&entry.destination)).map_err(|_| changed())?;
                let version = filesystem::version(&output, &destination).map_err(|_| changed())?;
                if crate::library::root_identity(&source)? != crate::library::root_identity(&destination).map_err(|_| changed())?
                    && !crate::organize::same_contents_with_cancel(&source, &destination, &flag)
                        .map_err(|error| if error.code == "cancelled" { error } else { changed() })? {
                    return Err(changed());
                }
                if filesystem::version(&output, &destination).map_err(|_| changed())? != version { return Err(changed()); }
                if saved.source_signatures.get(&entry.source) != Some(&crate::organize::entry_signature(entry)?) {
                    return Err(failure("intake_source_changed"));
                }
            }
            let items = engine.intake_library_items(&record)?;
            if items.len() != 1 || items.iter().any(|item| {
                item.location != saved.location
                    || item.media.id != saved.media.id || item.media.kind != saved.media.kind
                    || !item.media.same_episode_order(&saved.media)
                    || item.media.episode_order_revision != saved.media.episode_order_revision
                    || item.recognition.as_ref().is_none_or(|r| r.season != record.entry.recognition.season || r.episodes != record.entry.recognition.episodes)
            }) { return Err(failure("intake_identity")); }
            engine.intake_checkpoint(&record, &flag)?;
            Ok(())
        }).await.map_err(|_| failure("internal"))?
    }
    async fn perform_intake(
        self: &Arc<Self>,
        record: &mut SavedEntry,
        flag: &Arc<AtomicBool>,
    ) -> Result<()> {
        let source = self.intake_checkpoint(record, flag)?;
        let plan_id = record
            .entry
            .organization
            .as_ref()
            .ok_or_else(|| failure("intake_state"))?
            .id
            .clone();
        // The organizer's per-file receipts make explicit continuation idempotent.
        // Always finish its saved plan, including companions, before starting sidecars.
        let complete: Option<bool> = self.db.get("intake_organized", &record.entry.id)?;
        if complete != Some(true) {
            self.execute_organization_authorized(&plan_id, Some(flag.clone()), true)
                .await?;
            self.intake_checkpoint(record, flag)?;
            let items = self.intake_library_items(record)?;
            if items.len() != 1 {
                return Err(failure("intake_identity"));
            }
            record.entry.library_item_ids = items.into_iter().map(|item| item.id).collect();
            self.db.put("intake_organized", &record.entry.id, &true)?;
            self.put_intake_entry(record)?;
        }
        // A retained phase receipt permits continuation only while every saved output still agrees.
        self.verify_intake_outputs(record, flag).await?;
        if source.source.scrape && !record.scraped {
            self.intake_checkpoint(record, flag)?;
            if record.scrape_plan_id.as_ref().is_some_and(|id| {
                self.db
                    .get::<ScrapeResult>("scrape_history", id)
                    .ok()
                    .flatten()
                    .is_some()
            }) {
                record.scraped = true;
                self.put_intake_entry(record)?;
            } else {
                if record.scrape_plan_id.is_none() {
                    let item_id = record
                        .entry
                        .library_item_ids
                        .first()
                        .ok_or_else(|| failure("intake_identity"))?;
                    let plan = self
                        .preview_intake_scrape(
                            item_id,
                            ScrapeOptions {
                                nfo: true,
                                artwork: source.source.artwork,
                                series_root: None,
                                replace_existing: false,
                                all_season_artwork: false,
                            },
                            &record.entry.id,
                            &record.entry.revision,
                            Some(flag.clone()),
                        )
                        .await?;
                    let latest = self.saved_intake_entry(&record.entry.id)?;
                    if latest.scrape_plan_id.as_deref() != Some(&plan.id) {
                        return Err(failure("intake_changed"));
                    }
                    *record = latest;
                    self.intake_checkpoint(record, flag)?;
                }
                self.intake_checkpoint(record, flag)?;
                let scrape_plan_id = record.scrape_plan_id.as_deref().ok_or_else(|| {
                    AppError::new("intake_state", "The intake scrape plan is missing.")
                })?;
                self.execute_intake_scrape(scrape_plan_id, &record.entry.id, Some(flag.clone()))
                    .await?;
                self.intake_checkpoint(record, flag)?;
                record.scraped = true;
                self.put_intake_entry(record)?;
            }
        }
        if source.source.refresh_media_servers {
            self.intake_checkpoint(record, flag)?;
            let plan = record
                .entry
                .organization
                .as_ref()
                .ok_or_else(|| failure("intake_state"))?;
            let items = self.intake_library_items(record)?;
            let mut paths = organized_video_paths(plan);
            if let Some(plan_id) = &record.scrape_plan_id {
                if let Some(result) = self.db.get::<ScrapeResult>("scrape_history", plan_id)? {
                    paths.extend(result.created.into_iter().chain(result.replaced));
                }
            }
            let refresh = [RefreshFiles {
                media: items.first().map(|item| &item.media),
                paths,
                sidecars_updated: record.scraped,
            }];
            cancellable(flag, self.refresh_libraries_for_paths(&refresh)).await?;
            self.intake_checkpoint(record, flag)?;
        }
        self.verify_intake_outputs(record, flag).await?;
        cancel(flag)
    }
    pub(super) async fn auto_intake_entry(self: &Arc<Self>, mut entry: IntakeEntry) -> Result<()> {
        let source = self.saved_intake_source(&entry.source_id)?;
        if !source.source.monitoring_enabled || !source.source.auto_organize {
            return Ok(());
        }
        if entry.state != IntakeState::Ready {
            let review = self
                .preview_intake_match(IntakeMatchRequest {
                    id: entry.id.clone(),
                    revision: entry.revision,
                    query: None,
                    kind: None,
                })
                .await?;
            let Some(media_id) = review.recommended_id else {
                return Ok(());
            };
            if review.kind == "tv" && (review.season.is_none() || review.episodes.is_empty()) {
                return Ok(());
            }
            entry = self
                .preview_intake_organization(IntakeOrganizationRequest {
                    id: entry.id,
                    revision: review.revision,
                    media_id,
                    season: review.season,
                    episodes: review.episodes,
                })
                .await?;
        }
        // Recheck consent after asynchronous metadata reads before submitting a write.
        let latest = self.saved_intake_source(&source.source.id)?;
        if latest.source.revision != source.source.revision
            || !latest.source.monitoring_enabled
            || !latest.source.auto_organize
        {
            return Err(failure("intake_changed"));
        }
        if entry
            .organization
            .as_ref()
            .is_some_and(|p| p.entries.iter().any(|e| e.collision))
        {
            let error = AppError::new(
                "collision",
                "The automatic intake destination already exists. Review the organization preview.",
            );
            self.intake_review_error(&entry.id, &entry.revision, &error)?;
            return Err(error);
        }
        match self.execute_intake_entry(IntakeExecuteRequest {
            id: entry.id,
            revision: entry.revision,
            confirmed: true,
        }) {
            Ok(_) => Ok(()),
            Err(error) if error.code == "busy" => Ok(()),
            Err(error) => Err(error),
        }
    }
    pub(crate) fn validate_intake_scrape(&self, entry_id: &str, plan_id: &str) -> Result<()> {
        let record = self.saved_intake_entry(entry_id)?;
        if record.scrape_plan_id.as_deref() != Some(plan_id) {
            return Err(failure("intake_changed"));
        }
        self.intake_checkpoint(&record, &AtomicBool::new(false))?;
        Ok(())
    }
}
