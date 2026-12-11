use super::*;
use chrono::{DateTime, Utc};
use notify::{Event, EventKind, RecursiveMode, Watcher};
use sha2::{Digest, Sha256};
use std::{collections::HashSet, path::PathBuf, time::Duration};

struct CancelScanOnDrop(Option<Arc<AtomicBool>>);
impl Drop for CancelScanOnDrop {
    fn drop(&mut self) {
        if let Some(flag) = &self.0 {
            flag.store(true, Ordering::Relaxed);
        }
    }
}

impl Engine {
    pub fn start_intake_scan(self: &Arc<Self>, request: IntakeScanRequest) -> Result<Job> {
        let source = self.saved_intake_source(&request.source_id)?;
        let manual_permit = self
            .intake_manual_gate
            .clone()
            .try_acquire_owned()
            .map_err(|_| failure("busy"))?;
        let job = self.job("intake_scan", &source.source.name)?;
        let flag = Arc::new(AtomicBool::new(false));
        lock(&self.cancellations)?.insert(job.id.clone(), flag.clone());
        let engine = self.clone();
        let running = job.clone();
        let job_id = job.id.clone();
        tokio::spawn(async move {
            let result = async {
                let first = cancellable(&flag, async {
                    engine
                        .intake_scan_gate
                        .clone()
                        .acquire_owned()
                        .await
                        .map_err(|_| failure("internal"))
                })
                .await?;
                engine
                    .scan_intake_source(source.clone(), request.import_existing, flag.clone())
                    .await?;
                drop(first);
                // An explicit scan owns its settling observation even with monitoring disabled.
                cancellable(&flag, async {
                    tokio::time::sleep(std::time::Duration::from_millis(
                        u64::from(source.source.settle_seconds) * 1000 + 50,
                    ))
                    .await;
                    Ok(())
                })
                .await?;
                let _second = cancellable(&flag, async {
                    engine
                        .intake_scan_gate
                        .clone()
                        .acquire_owned()
                        .await
                        .map_err(|_| failure("internal"))
                })
                .await?;
                engine
                    .scan_intake_source(source, request.import_existing, flag.clone())
                    .await
            }
            .await;
            drop(manual_permit);
            let _ = engine.finish(running, &result);
            if let Ok(mut cancellations) = lock(&engine.cancellations) {
                cancellations.remove(&job_id);
            }
        });
        Ok(job)
    }
    async fn scan_intake_source(
        self: &Arc<Self>,
        source: SavedSource,
        import_existing: bool,
        flag: Arc<AtomicBool>,
    ) -> Result<()> {
        let engine = self.clone();
        let mut guard = CancelScanOnDrop(Some(flag.clone()));
        let result = tokio::task::spawn_blocking(move || -> Result<()> {
            let (root, _) = filesystem::roots(&source)?;
            let files = filesystem::enumerate(&root, &flag)?;
            cancel(&flag)?;
            let _gate = lock(&engine.intake_config_gate)?;
            let mut current = engine.saved_intake_source(&source.source.id)?;
            if current.source.revision != source.source.revision {
                return Err(failure("intake_changed"));
            }
            filesystem::roots(&current)?;
            let settings = engine.settings()?;
            let key = config_key(&settings, &source.source)?;
            let words = engine.recognition_words(&[])?;
            let admission = import_existing || source.initialized || source.source.import_existing;
            let existing: Vec<SavedEntry> = engine.db.list("intake_entries")?;
            let mut history_len = existing.len();
            for file in files {
                cancel(&flag)?;
                let disc = file.is_dir();
                let (version, size) = match filesystem::observation(&root, &file, &flag) {
                    Err(error) if disc && error.code == "intake_source_changed" => continue,
                    result => result?,
                };
                if disc {
                    let mut deferred = false;
                    for old in existing.iter().filter(|old| {
                        let path = Path::new(&old.entry.path);
                        old.entry.source_id == source.source.id
                            && crate::organize::bluray_root(path) == Some(file.as_path())
                            && !matches!(
                                old.entry.state,
                                IntakeState::Completed | IntakeState::Skipped
                            )
                    }) {
                        if old.entry.state == IntakeState::Running
                            || engine.intake_plan_has_writes(old)?
                        {
                            deferred = true;
                        } else {
                            let mut old = old.clone();
                            old.entry.state = IntakeState::Skipped;
                            old.entry.error = Some(failure("intake_source_changed"));
                            engine.put_intake_entry(&mut old)?;
                        }
                    }
                    if deferred {
                        continue;
                    }
                }
                let entry_id = hex::encode(Sha256::digest(format!(
                    "{}\0{}\0{}",
                    source.source.id,
                    crate::library::path_key(&file),
                    version
                )));
                let path = file.to_string_lossy().into_owned();
                let previous: Option<SavedEntry> = engine.db.get("intake_entries", &entry_id)?;
                if let Some(mut record) = previous {
                    let importing_skipped_baseline = record.entry.state == IntakeState::Skipped
                        && record
                            .entry
                            .error
                            .as_ref()
                            .is_some_and(|e| e.code == "intake_baseline")
                        && (import_existing || source.source.import_existing);
                    if matches!(
                        record.entry.state,
                        IntakeState::Completed | IntakeState::Running
                    ) || record.entry.state == IntakeState::Skipped
                        && !importing_skipped_baseline
                    {
                        continue;
                    }
                    if record.entry.state == IntakeState::Baseline || importing_skipped_baseline {
                        if !import_existing && !source.source.import_existing {
                            continue;
                        }
                        record.entry.state = IntakeState::Settling;
                        record.stable_checks = 0;
                        record.stable_since = now();
                        record.entry.error = None;
                        engine.put_intake_entry(&mut record)?;
                        continue;
                    }
                    let mut changed = false;
                    if record.entry.source_revision != source.source.revision
                        || record.config_key != key
                    {
                        if engine.intake_plan_has_writes(&record)? {
                            if record
                                .entry
                                .error
                                .as_ref()
                                .is_none_or(|e| e.code != "intake_changed")
                            {
                                record.entry.state = IntakeState::Review;
                                record.entry.error = Some(failure("intake_changed"));
                                engine.put_intake_entry(&mut record)?;
                            }
                            continue;
                        }
                        let requires_review = record.entry.error.is_some()
                            || record.entry.organization.is_some()
                            || record.entry.match_review.is_some();
                        engine.reset_intake_review(&mut record, &source, &key);
                        if requires_review {
                            record.entry.error = Some(failure("intake_changed"));
                        }
                        changed = true;
                    }
                    if record.entry.state == IntakeState::Settling {
                        record.stable_checks += 1;
                        let elapsed = DateTime::parse_from_rfc3339(&record.stable_since)
                            .map(|at| Utc::now().signed_duration_since(at).num_seconds())
                            .unwrap_or(0);
                        if record.stable_checks >= 1
                            && elapsed >= i64::from(source.source.settle_seconds)
                        {
                            record.entry.state = IntakeState::Review;
                            changed = true;
                        }
                    }
                    if changed {
                        engine.put_intake_entry(&mut record)?;
                    } else if record.entry.state == IntakeState::Settling {
                        // Sampling progress is private; avoid invalidating an open review every tick.
                        engine.db.put("intake_entries", &record.entry.id, &record)?;
                    }
                    continue;
                }
                if history_len >= 50_000 {
                    return Err(failure("intake_limit"));
                }
                history_len += 1;
                for old in existing.iter().filter(|old| {
                    old.entry.source_id == source.source.id
                        && crate::library::path_key(Path::new(&old.entry.path))
                            == crate::library::path_key(&file)
                        && old.entry.version != version
                        && !matches!(
                            old.entry.state,
                            IntakeState::Completed | IntakeState::Skipped | IntakeState::Running
                        )
                }) {
                    let mut old = old.clone();
                    old.entry.state = IntakeState::Skipped;
                    old.entry.error = Some(failure("intake_source_changed"));
                    engine.put_intake_entry(&mut old)?;
                }
                let hints = if disc {
                    crate::library::matching::hints::infer_disc(&root, &file, &words)
                } else {
                    crate::library::matching::hints::infer(&root, &file, &words)
                };
                let recognition = hints
                    .as_ref()
                    .map(|h| h.recognition.clone())
                    .unwrap_or_else(|_| {
                        crate::recognize::recognize(
                            file.file_stem()
                                .and_then(|s| s.to_str())
                                .unwrap_or_default(),
                        )
                    });
                let recognition_error = hints.err();
                let timestamp = now();
                let mut record = SavedEntry {
                    entry: IntakeEntry {
                        id: entry_id,
                        revision: String::new(),
                        source_id: source.source.id.clone(),
                        source_revision: source.source.revision.clone(),
                        path,
                        version,
                        size,
                        state: if admission {
                            IntakeState::Settling
                        } else {
                            IntakeState::Baseline
                        },
                        recognition,
                        media: None,
                        match_review: None,
                        organization: None,
                        library_item_ids: vec![],
                        job_id: None,
                        error: if admission {
                            recognition_error
                        } else {
                            Some(failure("intake_baseline"))
                        },
                        first_seen: timestamp.clone(),
                        updated_at: timestamp.clone(),
                    },
                    source_identity: source.source_identity.clone(),
                    destination_identity: source.destination_identity.clone(),
                    config_key: key.clone(),
                    stable_checks: 0,
                    stable_since: timestamp,
                    match_key: None,
                    movie_nfo_ids: None,
                    tv_nfo: None,
                    scrape_plan_id: None,
                    scraped: false,
                };
                engine.put_intake_entry(&mut record)?;
            }
            cancel(&flag)?;
            filesystem::roots(&source)?;
            current.initialized = true;
            engine
                .db
                .put("intake_sources", &current.source.id, &current)?;
            Ok(())
        })
        .await
        .map_err(|_| failure("internal"))?;
        guard.0 = None;
        result
    }
    pub async fn intake_monitor_tick(self: &Arc<Self>) -> Result<()> {
        let _monitor = match self.intake_monitor_gate.clone().try_acquire_owned() {
            Ok(permit) => permit,
            Err(_) => return Ok(()),
        };
        let sources: Vec<SavedSource> = self.db.list("intake_sources")?;
        let mut first_error = None;
        for source in sources.into_iter().filter(|s| s.source.monitoring_enabled) {
            let permit = match self.intake_scan_gate.clone().try_acquire_owned() {
                Ok(permit) => permit,
                Err(_) => break,
            };
            let result = self
                .scan_intake_source(source.clone(), false, Arc::new(AtomicBool::new(false)))
                .await;
            drop(permit);
            if let Err(error) = result {
                if first_error.is_none() {
                    first_error = Some(error);
                }
                continue;
            }
            if !source.source.auto_organize {
                continue;
            }
            let mut entries: Vec<SavedEntry> = self.db.list("intake_entries")?;
            entries.retain(|r| {
                let e = &r.entry;
                e.source_id == source.source.id
                    && e.error.is_none()
                    && (e.state == IntakeState::Ready
                        || (e.state == IntakeState::Review && e.match_review.is_none()))
            });
            entries.sort_by(|a, b| {
                a.entry
                    .first_seen
                    .cmp(&b.entry.first_seen)
                    .then_with(|| a.entry.id.cmp(&b.entry.id))
            });
            for entry in entries.into_iter().take(20).map(|r| r.entry) {
                let observed_id = entry.id.clone();
                let observed_revision = entry.revision.clone();
                if let Err(error) = self.auto_intake_entry(entry).await {
                    let _ = self.intake_review_error(&observed_id, &observed_revision, &error);
                    tracing::warn!(code=%error.code,"Automatic video intake requires review");
                }
            }
        }
        match first_error {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }
    pub async fn run_intake_monitor(self: Arc<Self>) {
        let wake = Arc::new(tokio::sync::Notify::new());
        let events = wake.clone();
        let mut watcher = notify::recommended_watcher(move |event: notify::Result<Event>| {
            if event.is_ok_and(|event| !matches!(event.kind, EventKind::Access(_))) {
                events.notify_one();
            }
        })
        .ok();
        let mut watched = HashSet::<PathBuf>::new();
        let mut interval = tokio::time::interval(Duration::from_secs(5));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                _ = interval.tick() => {
                    if let (Some(watcher), Ok(sources)) = (&mut watcher, self.intake_sources()) {
                        let requested: HashSet<_> = sources.into_iter()
                            .filter(|source| source.monitoring_enabled)
                            .map(|source| PathBuf::from(source.source_path))
                            .collect();
                        watched.retain(|path| {
                            if requested.contains(path) {
                                return true;
                            }
                            let _ = watcher.unwatch(path);
                            false
                        });
                        for path in &requested - &watched {
                            if watcher.watch(&path, RecursiveMode::Recursive).is_ok() {
                                watched.insert(path);
                            }
                        }
                    }
                }
                _ = wake.notified() => tokio::time::sleep(Duration::from_millis(750)).await,
            }
            if let Err(error) = self.intake_monitor_tick().await {
                tracing::warn!(code=%error.code,"Video intake monitor deferred");
            }
        }
    }
}

#[cfg(test)]
#[path = "../../tests/unit/intake/scan.rs"]
mod tests;
