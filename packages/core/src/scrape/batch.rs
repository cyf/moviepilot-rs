//! Reviewed library batches reuse the single-file sidecar journal. Nothing replays on startup.
use super::*;
use crate::db::write_document;
use std::collections::HashSet;
use ts_rs::TS;

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ScrapeBatchRequest {
    pub item_id: String,
    pub series_root: Option<String>,
    #[serde(default)]
    pub replace_existing: bool,
    #[serde(default)]
    pub all_season_artwork: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ScrapeBatchEntry {
    pub item_id: String,
    pub title: String,
    pub source: String,
    pub plan: Option<ScrapePlan>,
    pub result: Option<ScrapeResult>,
    pub error: Option<AppError>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ScrapeBatch {
    pub id: String,
    /// The first selected item's root for display; every saved item has its own verified root.
    pub root: String,
    pub language: String,
    pub created_at: String,
    pub entries: Vec<ScrapeBatchEntry>,
    /// Frozen by first confirmation. Later calls resume exactly this subset.
    pub selected_item_ids: Option<Vec<String>>,
    pub completed_at: Option<String>,
}
fn selection(ids: &[String]) -> Result<()> {
    if ids.is_empty()
        || ids.len() > 50
        || ids.iter().any(|id| id.is_empty() || id.len() > 128)
        || ids.iter().collect::<HashSet<_>>().len() != ids.len()
    {
        return Err(AppError::new(
            "scrape_batch_selection",
            "Choose 1–50 distinct identified library files.",
        ));
    }
    Ok(())
}
fn same_target(a: &ScrapeEntry, b: &ScrapeEntry) -> bool {
    path_key(Path::new(&a.path)) == path_key(Path::new(&b.path))
}
fn shared(a: &ScrapePlan, left: &ScrapeEntry, b: &ScrapePlan, right: &ScrapeEntry) -> bool {
    if a.media.kind != b.media.kind
        || a.media.id != b.media.id
        || a.media.provider != b.media.provider
        || left.kind != right.kind
        || left.nfo_text != right.nfo_text
        || left.image_url != right.image_url
    {
        return false;
    }
    match a.media.kind.as_str() {
        "movie" => {
            left.disposition == right.disposition
                && left.backup_path == right.backup_path
                && crate::organize::bluray_root(Path::new(&a.source)).is_some_and(|disc| {
                    crate::organize::bluray_root(Path::new(&b.source))
                        .is_some_and(|other| path_key(disc) == path_key(other))
                })
        }
        "tv" => {
            a.media.same_episode_order(&b.media)
                && [
                    "show_nfo",
                    "season_nfo",
                    "poster",
                    "fanart",
                    "banner",
                    "clearart",
                    "media_thumb",
                    "logo",
                    "landscape",
                    "season_poster",
                    "season_banner",
                    "season_thumb",
                    "season_landscape",
                ]
                .contains(&left.kind.as_str())
        }
        _ => false,
    }
}
struct ScrapeTargets {
    nfo: bool,
    artwork: bool,
}

impl Engine {
    pub fn scrape_batches(&self) -> Result<Vec<ScrapeBatch>> {
        self.read_scrape_batches(false)
    }
    pub fn scrape_batch_history(&self) -> Result<Vec<ScrapeBatch>> {
        self.read_scrape_batches(true)
    }
    fn read_scrape_batches(&self, completed: bool) -> Result<Vec<ScrapeBatch>> {
        // Filter before loading preview bodies: retained history can contain large NFOs.
        let mut batches = self.db.list::<ScrapeBatch>("scrape_batches")?;
        batches.retain(|batch| batch.completed_at.is_some() == completed);
        if completed {
            batches.sort_by(|a, b| {
                b.completed_at
                    .cmp(&a.completed_at)
                    .then_with(|| b.id.cmp(&a.id))
            });
            batches.truncate(20);
        } else {
            batches.sort_by(|a, b| {
                b.created_at
                    .cmp(&a.created_at)
                    .then_with(|| b.id.cmp(&a.id))
            });
            batches.truncate(10);
        }
        Ok(batches)
    }
    pub fn discard_scrape_batch(&self, batch_id: &str) -> Result<()> {
        let _permit = self
            .organization_gate
            .try_acquire()
            .map_err(|_| AppError::new("busy", "Another library operation is running."))?;
        let batch = self
            .db
            .get::<ScrapeBatch>("scrape_batches", batch_id)?
            .ok_or_else(|| AppError::new("not_found", "Library batch no longer exists."))?;
        self.db.write_once(|tx| {
            for plan in batch.entries.iter().filter_map(|entry| entry.plan.as_ref()) {
                tx.delete("scrape_plans", &plan.id)?;
            }
            tx.delete("scrape_batches", batch_id)?;
            Ok(())
        })?;
        self.emit("library", "Library metadata batch discarded");
        Ok(())
    }
    pub async fn preview_scrape_batch(
        self: &Arc<Self>,
        requests: Vec<ScrapeBatchRequest>,
        nfo: bool,
        artwork: bool,
    ) -> Result<ScrapeBatch> {
        selection(
            &requests
                .iter()
                .map(|request| request.item_id.clone())
                .collect::<Vec<_>>(),
        )?;
        if !nfo && !artwork {
            return Err(AppError::new(
                "validation",
                "Choose metadata or artwork to scrape.",
            ));
        }
        if requests.iter().any(|request| {
            request
                .series_root
                .as_ref()
                .is_some_and(|root| root.len() > 4096)
        }) {
            return Err(AppError::new(
                "scrape_layout",
                "The show directory is too long.",
            ));
        }
        let _permit = self
            .organization_gate
            .clone()
            .try_acquire_owned()
            .map_err(|_| AppError::new("busy", "Another library operation is running."))?;
        if self.scrape_batches()?.len() >= 10 {
            return Err(AppError::new(
                "scrape_batch_limit",
                "Import or discard a saved metadata batch before creating another.",
            ));
        }
        let settings = self.settings()?;
        let root = match self
            .db
            .get::<LibraryItem>("library", &requests[0].item_id)?
        {
            Some(item) => item_root(&settings, &item)?,
            None => library_root(&settings.library_path)?,
        };
        let job = self.job("scrape_batch_preview", "Library metadata batch")?;
        let flag = Arc::new(AtomicBool::new(false));
        lock(&self.cancellations)?.insert(job.id.clone(), flag.clone());
        let result = self
            .prepare_scrape_batch(
                requests,
                ScrapeTargets { nfo, artwork },
                settings,
                root,
                &job.id,
                &flag,
            )
            .await;
        lock(&self.cancellations)?.remove(&job.id);
        self.finish(job, &result.as_ref().map(|_| ()).map_err(Clone::clone))?;
        result
    }
    async fn prepare_scrape_batch(
        self: &Arc<Self>,
        requests: Vec<ScrapeBatchRequest>,
        targets: ScrapeTargets,
        settings: Settings,
        root: PathBuf,
        job_id: &str,
        flag: &Arc<AtomicBool>,
    ) -> Result<ScrapeBatch> {
        let ScrapeTargets { nfo, artwork } = targets;
        let mut batch = ScrapeBatch {
            id: id(),
            root: root.to_string_lossy().into_owned(),
            language: settings.language.clone(),
            created_at: now(),
            entries: vec![],
            selected_item_ids: None,
            completed_at: None,
        };
        let mut saved_plans: Vec<SavedScrapePlan> = vec![];
        let total = requests.len();
        for request in requests {
            cancelled(flag)?;
            let item = self.db.get::<LibraryItem>("library", &request.item_id)?;
            let mut entry = ScrapeBatchEntry {
                item_id: request.item_id,
                title: item
                    .as_ref()
                    .map(|item| item.media.title.clone())
                    .unwrap_or_default(),
                source: item
                    .as_ref()
                    .map(|item| item.path.clone())
                    .unwrap_or_default(),
                plan: None,
                result: None,
                error: None,
            };
            let prepared = if let Some(item) = item {
                cancellable(
                    flag,
                    self.prepare_scrape_preview(
                        item,
                        ScrapeOptions {
                            nfo,
                            artwork,
                            series_root: request.series_root,
                            replace_existing: request.replace_existing,
                            all_season_artwork: request.all_season_artwork,
                        },
                        settings.clone(),
                        false,
                    ),
                )
                .await
            } else {
                Err(AppError::new(
                    "not_found",
                    "Identify a library file before scraping metadata.",
                ))
            };
            match prepared {
                Ok(mut saved) => {
                    if saved_plans.iter().any(|prior| {
                        saved.plan.entries.iter().any(|right| {
                            prior.plan.entries.iter().any(|left| {
                                same_target(left, right)
                                    && !shared(&prior.plan, left, &saved.plan, right)
                            })
                        })
                    }) {
                        entry.error = Some(AppError::new("scrape_batch_collision", "This file conflicts with another sidecar destination in the batch. Review it separately."));
                    } else {
                        saved.batch_id = Some(batch.id.clone());
                        entry.plan = Some(saved.plan.clone());
                        saved_plans.push(saved);
                    }
                }
                Err(error) if error.code == "cancelled" => return Err(error),
                Err(error) => entry.error = Some(error),
            }
            batch.entries.push(entry);
            if serde_json::to_vec(&batch)?.len() > 16 * 1024 * 1024 {
                return Err(AppError::new(
                    "metadata_limit",
                    "Metadata batch exceeds the 16 MiB preview limit.",
                ));
            }
            self.batch_progress(
                job_id,
                batch.entries.len(),
                total,
                batch
                    .entries
                    .iter()
                    .filter(|entry| entry.error.is_some())
                    .count(),
            )?;
        }
        cancelled(flag)?;
        // No child preview is published until the complete review can be saved.
        for saved in &saved_plans {
            self.verify_scrape_source(saved)?;
        }
        let engine = self.clone();
        let saved_batch = batch.clone();
        let flag = flag.clone();
        tokio::task::spawn_blocking(move || -> Result<()> {
            cancelled(&flag)?;
            engine.db.write_once(|tx| {
                for saved in &saved_plans {
                    write_document(tx, "scrape_plans", &saved.plan.id, saved)?;
                }
                write_document(tx, "scrape_batches", &saved_batch.id, &saved_batch)?;
                cancelled(&flag)?;
                Ok(())
            })
        })
        .await
        .map_err(|_| AppError::new("internal", "Metadata preview task failed."))??;
        self.emit("library", "Library metadata batch ready for review");
        Ok(batch)
    }
    pub async fn execute_scrape_batch(
        self: &Arc<Self>,
        batch_id: &str,
        item_ids: Vec<String>,
    ) -> Result<ScrapeBatch> {
        self.execute_scrape_batch_with_cancel(batch_id, item_ids, None)
            .await
    }
    pub(crate) async fn execute_scrape_batch_with_cancel(
        self: &Arc<Self>,
        batch_id: &str,
        item_ids: Vec<String>,
        cancellation: Option<Arc<AtomicBool>>,
    ) -> Result<ScrapeBatch> {
        let artwork = HttpArtwork {
            client: self.http.clone(),
            origins: HttpArtwork::default_origins(),
        };
        self.execute_scrape_batch_using_cancel(batch_id, item_ids, &artwork, cancellation)
            .await
    }
    pub async fn execute_scrape_batch_using(
        self: &Arc<Self>,
        batch_id: &str,
        item_ids: Vec<String>,
        artwork: &dyn ArtworkProvider,
    ) -> Result<ScrapeBatch> {
        self.execute_scrape_batch_using_cancel(batch_id, item_ids, artwork, None)
            .await
    }
    async fn execute_scrape_batch_using_cancel(
        self: &Arc<Self>,
        batch_id: &str,
        mut item_ids: Vec<String>,
        artwork: &dyn ArtworkProvider,
        cancellation: Option<Arc<AtomicBool>>,
    ) -> Result<ScrapeBatch> {
        selection(&item_ids)?;
        let flag = cancellation.unwrap_or_else(|| Arc::new(AtomicBool::new(false)));
        cancelled(&flag)?;
        item_ids.sort();
        let _permit = self
            .organization_gate
            .clone()
            .try_acquire_owned()
            .map_err(|_| AppError::new("busy", "Another library operation is running."))?;
        let mut batch = self
            .db
            .get::<ScrapeBatch>("scrape_batches", batch_id)?
            .ok_or_else(|| AppError::new("not_found", "Library batch no longer exists."))?;
        if item_ids.iter().any(|id| {
            !batch
                .entries
                .iter()
                .any(|entry| &entry.item_id == id && entry.plan.is_some())
        }) || batch
            .selected_item_ids
            .as_ref()
            .is_some_and(|selected| selected != &item_ids)
        {
            return Err(AppError::new(
                "scrape_batch_selection",
                "Resume the subset confirmed for this batch, or create a new preview.",
            ));
        }
        if batch.completed_at.is_some() {
            return Ok(batch);
        }
        if batch.selected_item_ids.as_ref() != Some(&item_ids) {
            batch.selected_item_ids = Some(item_ids.clone());
            // Persist intent before any file effects; recovery requires explicit user confirmation.
            self.db.put("scrape_batches", &batch.id, &batch)?;
        }
        let job = self.job("scrape_batch", "Library metadata batch")?;
        lock(&self.cancellations)?.insert(job.id.clone(), flag.clone());
        let result = self
            .perform_scrape_batch(&mut batch, &job.id, &flag, artwork)
            .await;
        lock(&self.cancellations)?.remove(&job.id);
        let status = result
            .as_ref()
            .map(|_| ())
            .map_err(Clone::clone)
            .and_then(|_| {
                if batch.completed_at.is_none() {
                    Err(AppError::new(
                        "scrape_batch_incomplete",
                        "Some files need review. Completed sidecars are retained.",
                    ))
                } else {
                    Ok(())
                }
            });
        self.finish(job, &status)?;
        // Refresh once per attempt, including retained successes before cancellation/failure.
        let mut refreshed_paths = Vec::new();
        for entry in &batch.entries {
            if let Some(result) = &entry.result {
                let mut paths = vec![entry.source.clone()];
                paths.extend(result.created.iter().chain(&result.replaced).cloned());
                refreshed_paths.push(crate::media_server::refresh::RefreshFiles {
                    media: entry.plan.as_ref().map(|plan| &plan.media),
                    paths,
                    sidecars_updated: true,
                });
            }
        }
        if !refreshed_paths.is_empty() {
            self.refresh_after_scrape(&refreshed_paths).await?;
        }
        result?;
        Ok(batch)
    }
    async fn perform_scrape_batch(
        self: &Arc<Self>,
        batch: &mut ScrapeBatch,
        job_id: &str,
        flag: &Arc<AtomicBool>,
        artwork: &dyn ArtworkProvider,
    ) -> Result<()> {
        let selected = batch.selected_item_ids.clone().unwrap_or_default();
        let mut completed = 0;
        let mut failed = 0;
        for index in 0..batch.entries.len() {
            if !selected.contains(&batch.entries[index].item_id) {
                continue;
            }
            cancelled(flag)?;
            let plan = batch.entries[index]
                .plan
                .clone()
                .ok_or_else(|| AppError::new("invalid_data", "Missing batch preview."))?;
            // History is authoritative after a crash between sidecar completion and batch publication.
            let outcome =
                if let Some(result) = self.db.get::<ScrapeResult>("scrape_history", &plan.id)? {
                    Ok(result)
                } else {
                    async {
                        let saved = self
                            .db
                            .get::<SavedScrapePlan>("scrape_plans", &plan.id)?
                            .ok_or_else(|| {
                                AppError::new(
                                    "not_found",
                                    "Batch preview is missing. Create a new preview.",
                                )
                            })?;
                        if saved.batch_id.as_deref() != Some(&batch.id) {
                            return Err(AppError::new(
                                "invalid_data",
                                "Batch preview ownership changed.",
                            ));
                        }
                        self.adopt_shared_sidecars(batch, &saved)?;
                        self.perform_scrape(saved, job_id, flag, artwork).await
                    }
                    .await
                };
            match outcome {
                Ok(result) => {
                    batch.entries[index].result = Some(result);
                    batch.entries[index].error = None;
                    completed += 1;
                }
                Err(error) => {
                    let stop = error.code == "cancelled";
                    batch.entries[index].error = Some(error.clone());
                    self.db.put("scrape_batches", &batch.id, batch)?;
                    if stop {
                        return Err(error);
                    }
                    failed += 1;
                }
            }
            self.db.put("scrape_batches", &batch.id, batch)?;
            self.batch_progress(job_id, completed, selected.len(), failed)?;
        }
        cancelled(flag)?;
        if failed == 0 {
            batch.completed_at = Some(now());
        }
        self.db.write_once(|tx| {
            write_document(tx, "scrape_batches", &batch.id, batch)?;
            write_document(tx, "job_results", job_id, batch)?;
            // Unselected previews are consumed only after the chosen subset is complete.
            if batch.completed_at.is_some() {
                for entry in &batch.entries {
                    if !selected.contains(&entry.item_id) {
                        if let Some(plan) = &entry.plan {
                            tx.delete("scrape_plans", &plan.id)?;
                        }
                    }
                }
            }
            Ok(())
        })?;
        self.emit("library", "Library metadata batch updated");
        Ok(())
    }
    fn adopt_shared_sidecars(&self, batch: &ScrapeBatch, saved: &SavedScrapePlan) -> Result<()> {
        let root = self.verify_scrape_source(saved)?;
        for entry in &saved.plan.entries {
            let key = format!("{}:{}", saved.plan.id, entry.id);
            if !matches!(
                entry.disposition,
                SidecarDisposition::Create | SidecarDisposition::Replace
            ) || self
                .db
                .get::<ArtifactJournal>("scrape_artifacts", &key)?
                .is_some()
                || !exists(Path::new(&entry.path))?
            {
                continue;
            }
            for other in batch
                .entries
                .iter()
                .filter_map(|row| row.plan.as_ref())
                .filter(|plan| plan.id != saved.plan.id)
            {
                for candidate in other.entries.iter().filter(|candidate| {
                    same_target(entry, candidate) && shared(&saved.plan, entry, other, candidate)
                }) {
                    if let Some(journal) = self.db.get::<ArtifactJournal>(
                        "scrape_artifacts",
                        &format!("{}:{}", other.id, candidate.id),
                    )? {
                        let path = checked_file(&root, Path::new(&entry.path))?;
                        if file_matches(&path, &journal)? {
                            self.db.put("scrape_artifacts", &key, &journal)?;
                        }
                    }
                }
            }
        }
        Ok(())
    }
    fn batch_progress(
        &self,
        job_id: &str,
        completed: usize,
        total: usize,
        failed: usize,
    ) -> Result<()> {
        self.db.update::<Job>("jobs", job_id, |job| {
            job.detail = format!("{completed}/{total} files; {failed} need review");
            job.localized_detail = Some(LocalizedMessage::ScrapeBatchProgress {
                completed: completed as u32,
                total: total as u32,
                failed: failed as u32,
            });
        })?;
        self.emit("jobs", "Library metadata batch progress");
        Ok(())
    }
}
