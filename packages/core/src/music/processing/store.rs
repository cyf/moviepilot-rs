use super::*;
use crate::music::organization::{MusicOrganizationEntryState, MusicOrganizationState};

fn settings(db: &crate::db::Database) -> Result<MusicProcessingSettings> {
    Ok(db
        .get(SETTINGS, "current")?
        .unwrap_or_else(|| MusicProcessingSettings {
            revision: "initial".into(),
            policy: MusicProcessingPolicy::default(),
            updated_at: None,
        }))
}

pub(super) fn validate_policy(mut policy: MusicProcessingPolicy) -> Result<MusicProcessingPolicy> {
    if policy.source_roots.len() > 32 || policy.template.is_empty() || policy.template.len() > 4096
    {
        return Err(failure("music_processing_policy"));
    }
    let mut env = minijinja::Environment::new();
    env.set_recursion_limit(24);
    env.template_from_str(&policy.template)
        .map_err(|_| failure("music_processing_policy"))?;
    policy
        .source_roots
        .sort_by_cached_key(|root| crate::library::path_key(Path::new(root)));
    if policy.source_roots.windows(2).any(|roots| {
        crate::library::path_key(Path::new(&roots[0]))
            == crate::library::path_key(Path::new(&roots[1]))
    }) {
        return Err(failure("music_processing_policy"));
    }
    // Stopping automation must remain possible when an external drive/share
    // has disappeared. Enabling revalidates every selected filesystem root.
    if !policy.enabled {
        return Ok(policy);
    }
    if policy.source_roots.is_empty() || policy.destination_root.is_empty() {
        return Err(failure("music_processing_policy"));
    }
    let destination = journal::root(&policy.destination_root)?;
    let mut roots = Vec::new();
    for selected in &policy.source_roots {
        let root = journal::root(selected)?;
        let source = Path::new(&root.path);
        let destination = Path::new(&destination.path);
        if source.starts_with(destination)
            || destination.starts_with(source)
            || roots.iter().any(|other: &String| {
                crate::library::path_key(Path::new(other)) == crate::library::path_key(source)
            })
        {
            return Err(failure("music_processing_policy"));
        }
        roots.push(root.path);
    }
    roots.sort_by_cached_key(|root| crate::library::path_key(Path::new(root)));
    policy.source_roots = roots;
    policy.destination_root = destination.path;
    Ok(policy)
}

pub(super) fn servers(engine: &Engine) -> Result<Vec<(String, String)>> {
    let _gate = lock(&engine.server_config_gate)?;
    engine
        .server_targets(false)?
        .into_iter()
        .map(|id| {
            // Constructing the provider validates the selected endpoint and credentials.
            let _ = engine.media_server_connection_on(Some(&id))?;
            let value = if id == crate::media_server::connections::LEGACY {
                let settings = engine.settings()?;
                fingerprint(&(
                    &settings.media_server_url,
                    &settings.media_server_kind,
                    engine.vault.get("media_server_key")?,
                ))?
            } else {
                let saved: serde_json::Value = engine
                    .db
                    .get("media_server_connections", &id)?
                    .ok_or_else(|| failure("music_processing_changed"))?;
                fingerprint(&saved)?
            };
            Ok((id, value))
        })
        .collect()
}

pub(super) fn capture(
    engine: &Engine,
    task: &DownloadTask,
    policy: &MusicProcessingPolicy,
) -> Result<Context> {
    if task.state != DownloadTaskState::Completed {
        return Err(failure("music_download_incomplete"));
    }
    // Each resolver acquires its own configuration gate. Compare snapshots
    // around path resolution instead of recursively locking that gate here.
    let connection = engine.task_downloader(task)?;
    let connection_key = fingerprint(&(
        connection.account_key()?,
        &connection.settings.path_mappings,
    ))?;
    let source = engine.music_download_source(&task.id)?;
    let allowed_roots = policy
        .source_roots
        .iter()
        .map(|root| journal::root(root))
        .collect::<Result<Vec<_>>>()?;
    let source_root = journal::root(&source.scan_root)?;
    let source_path = if source.is_directory {
        Path::new(&source_root.path).to_path_buf()
    } else {
        crate::library::checked_file(Path::new(&source_root.path), Path::new(&source.path))?
    };
    if !allowed_roots
        .iter()
        .any(|root| source_path.starts_with(&root.path))
    {
        return Err(failure("music_processing_scope"));
    }
    let destination_root = journal::root(&policy.destination_root)?;
    if source_path.starts_with(&destination_root.path)
        || Path::new(&destination_root.path).starts_with(&source_root.path)
    {
        return Err(failure("music_processing_scope"));
    }
    let current = engine.task_downloader(task)?;
    if fingerprint(&(current.account_key()?, &current.settings.path_mappings))? != connection_key {
        return Err(failure("music_processing_changed"));
    }
    let task_key = download_key(task)?;
    let download_key = fingerprint(&(
        &task_key,
        connection.account_key()?,
        connection.settings.path_mappings,
    ))?;
    Ok(Context {
        task_key,
        download_key,
        endpoint: acquisition::target_endpoint(engine, &source.target_id)?,
        source_identity: journal::identity(&source_path)?,
        source,
        source_root,
        destination_root,
        allowed_roots,
        file_ids: Vec::new(),
        servers: if policy.refresh_media_servers {
            servers(engine)?
        } else {
            Vec::new()
        },
    })
}

pub(super) fn has_effects(engine: &Engine, saved: &SavedTask) -> Result<bool> {
    if !saved.task.destination_ids.is_empty() {
        return Ok(true);
    }
    if let Some(id) = &saved.task.organization_plan_id {
        let raw: Option<serde_json::Value> = engine.db.get("music_organization_plans", id)?;
        if raw.as_ref().is_some_and(|raw| {
            raw["stages"]
                .as_object()
                .is_some_and(|stages| !stages.is_empty())
        }) {
            return Ok(true);
        }
        let plan = engine.music_organization_plan(id)?;
        if plan.state == MusicOrganizationState::Running
            || plan
                .entries
                .iter()
                .any(|entry| entry.state != MusicOrganizationEntryState::Planned)
        {
            return Ok(true);
        }
    }
    for id in &saved.task.tagging_plan_ids {
        let plan = engine.music_tagging_plan(id)?;
        if plan.entries.iter().any(|entry| {
            !matches!(
                entry.state,
                crate::music::tagging::MusicTaggingEntryState::Planned
                    | crate::music::tagging::MusicTaggingEntryState::Noop
            )
        }) {
            return Ok(true);
        }
    }
    Ok(false)
}

impl Engine {
    pub fn music_processing_policy(&self) -> Result<MusicProcessingSettings> {
        settings(&self.db)
    }

    pub fn save_music_processing_policy(
        &self,
        policy: MusicProcessingPolicy,
        expected_revision: &str,
    ) -> Result<MusicProcessingSettings> {
        let policy = validate_policy(policy)?;
        let _gate = lock(&self.music_processing_config_gate)?;
        let mut flags = lock(&self.cancellations)?;
        let next = self.db.write_once(|tx| {
            let current: MusicProcessingSettings =
                tx.get(SETTINGS, "current")?
                    .unwrap_or_else(|| MusicProcessingSettings {
                        revision: "initial".into(),
                        policy: MusicProcessingPolicy::default(),
                        updated_at: None,
                    });
            if current.revision != expected_revision {
                return Err(failure("music_processing_revision"));
            }
            if current.policy == policy {
                return Ok(current);
            }
            let next = MusicProcessingSettings {
                revision: id(),
                policy,
                updated_at: Some(now()),
            };
            write_document(tx, SETTINGS, "current", &next)?;
            let tasks: Vec<SavedTask> = tx.list(TASKS)?;
            for mut saved in tasks {
                if !matches!(
                    saved.task.state,
                    MusicProcessingState::Queued | MusicProcessingState::Running
                ) {
                    continue;
                }
                if let Some(flag) = saved
                    .task
                    .job_id
                    .as_ref()
                    .and_then(|job| flags.get_mut(job))
                {
                    flag.store(true, Ordering::Relaxed);
                }
                if saved.task.state == MusicProcessingState::Queued {
                    saved.task.state = MusicProcessingState::Review;
                    saved.task.error_code = Some("music_processing_changed".into());
                    saved.task.revision = id();
                    saved.task.updated_at = now();
                    write_document(tx, TASKS, &saved.task.task_id, &saved)?;
                }
            }
            Ok(next)
        })?;
        self.emit("music_processing", "Music processing policy updated");
        Ok(next)
    }

    pub fn music_processing_tasks(&self, page: u32) -> Result<MusicProcessingPage> {
        let page = super::super::page(page)?;
        let mut tasks: Vec<SavedTask> = self.db.list(TASKS)?;
        tasks.sort_by(|a, b| {
            b.task
                .created_at
                .cmp(&a.task.created_at)
                .then_with(|| b.task.task_id.cmp(&a.task.task_id))
        });
        let total = tasks.len() as u32;
        let start = ((page - 1) * PAGE_SIZE) as usize;
        let items = tasks
            .into_iter()
            .skip(start)
            .take(PAGE_SIZE as usize)
            .map(|saved| saved.task)
            .collect();
        Ok(MusicProcessingPage {
            items,
            page,
            pages: total.div_ceil(PAGE_SIZE).max(1),
            total,
        })
    }

    pub fn music_processing_task(&self, task_id: &str) -> Result<MusicProcessingTask> {
        Ok(load(self, task_id)?.task)
    }

    pub(crate) fn active_music_processing(&self) -> Result<Vec<MusicProcessingTask>> {
        Ok(self
            .db
            .list::<SavedTask>(TASKS)?
            .into_iter()
            .map(|saved| saved.task)
            .filter(|task| {
                matches!(
                    task.state,
                    MusicProcessingState::Queued | MusicProcessingState::Running
                )
            })
            .collect())
    }

    pub fn retry_music_processing(
        &self,
        task_id: &str,
        expected_revision: &str,
        confirmed: bool,
        rebuild: bool,
    ) -> Result<MusicProcessingTask> {
        if !confirmed {
            return Err(failure("music_processing_confirmation"));
        }
        let _permit = self
            .postprocess_gate
            .try_acquire()
            .map_err(|_| AppError::new("busy", "Post-processing is running."))?;
        let _gate = lock(&self.music_processing_config_gate)?;
        let mut saved = load(self, task_id)?;
        if saved.task.revision != expected_revision {
            return Err(failure("music_processing_revision"));
        }
        if saved.task.state != MusicProcessingState::Review {
            return Err(failure("music_processing_state"));
        }
        let current = self.music_processing_policy()?;
        if !current.policy.enabled {
            return Err(failure("music_processing_disabled"));
        }
        if rebuild {
            if has_effects(self, &saved)? {
                return Err(failure("music_processing_partial"));
            }
            saved.task.policy = current.policy;
            saved.task.policy_revision = current.revision;
            saved.task.phase = MusicProcessingPhase::Scan;
            saved.task.source = None;
            saved.context = None;
            saved.task.scan_job_id = None;
            saved.task.recognition_run_id = None;
            saved.task.organization_plan_id = None;
            saved.task.tagging_plan_ids.clear();
            saved.task.destination_ids.clear();
        } else {
            // An explicit resume can accept the same frozen configuration after
            // a disable/re-enable cycle; changed values never rewrite journals.
            if current.policy != saved.task.policy {
                return Err(failure("music_processing_changed"));
            }
            saved.task.policy_revision = current.revision;
        }
        saved.task.state = MusicProcessingState::Queued;
        saved.task.error_code = None;
        saved.task.job_id = None;
        persist(self, &mut saved)?;
        Ok(saved.task)
    }

    pub fn skip_music_processing(&self, task_id: &str, expected_revision: &str) -> Result<()> {
        let _gate = lock(&self.music_processing_config_gate)?;
        let mut saved = load(self, task_id)?;
        if saved.task.revision != expected_revision {
            return Err(failure("music_processing_revision"));
        }
        if !matches!(
            saved.task.state,
            MusicProcessingState::Queued | MusicProcessingState::Review
        ) {
            return Err(failure("music_processing_state"));
        }
        saved.task.state = MusicProcessingState::Skipped;
        persist(self, &mut saved)
    }

    pub(crate) fn recover_music_processing(&self) -> Result<()> {
        // Recovery never replays a write or silently adopts an existing file.
        for mut saved in self.db.list::<SavedTask>(TASKS)? {
            if saved.task.state == MusicProcessingState::Running {
                saved.task.state = MusicProcessingState::Review;
                saved.task.error_code = Some("music_processing_interrupted".into());
                persist(self, &mut saved)?;
            }
        }
        Ok(())
    }

    pub(crate) fn enqueue_music_processing(&self) -> Result<Vec<MusicProcessingTask>> {
        let _gate = lock(&self.music_processing_config_gate)?;
        let policy = self.music_processing_policy()?;
        if !policy.policy.enabled {
            return Ok(Vec::new());
        }
        let processing: std::collections::HashSet<String> = self
            .db
            .list::<SavedTask>(TASKS)?
            .into_iter()
            .map(|saved| saved.task.task_id)
            .collect();
        // Music acquisition document IDs match download task IDs.
        let acquisition_task_ids: std::collections::HashSet<String> = self
            .db
            .list::<serde_json::Value>("music_acquisitions")?
            .into_iter()
            .filter_map(|value| {
                value["task_id"]
                    .as_str()
                    .or_else(|| value["id"].as_str())
                    .map(str::to_owned)
            })
            .collect();
        let mut downloads: Vec<DownloadTask> = self
            .db
            .list::<DownloadTask>("download_tasks")?
            .into_iter()
            .filter(|task| {
                task.state == DownloadTaskState::Completed
                    && task.organized_at.is_none()
                    && acquisition_task_ids.contains(&task.id)
                    && !processing.contains(&task.id)
            })
            .collect();
        downloads.sort_by(|a, b| {
            a.created_at
                .cmp(&b.created_at)
                .then_with(|| a.id.cmp(&b.id))
        });
        downloads.truncate(200);
        for task in downloads {
            let target = acquisition::target_for_task(self, &task.id);
            let context = target
                .as_ref()
                .map_err(Clone::clone)
                .and_then(|_| capture(self, &task, &policy.policy));
            let error_code = context.as_ref().err().map(|error| error.code.clone());
            let target_id = target
                .ok()
                .map(|target| target.id)
                .or_else(|| {
                    self.db
                        .get::<serde_json::Value>("music_acquisitions", &task.id)
                        .ok()
                        .flatten()
                        .and_then(|value| value["target_id"].as_str().map(str::to_owned))
                })
                .unwrap_or_default();
            let context = context.ok();
            let stamp = now();
            let saved = SavedTask {
                lyrics_done: Vec::new(),
                version: 1,
                task: MusicProcessingTask {
                    task_id: task.id.clone(),
                    revision: id(),
                    title: task.release_title,
                    target_id,
                    state: if error_code.is_some() {
                        MusicProcessingState::Review
                    } else {
                        MusicProcessingState::Queued
                    },
                    phase: MusicProcessingPhase::Scan,
                    policy: policy.policy.clone(),
                    policy_revision: policy.revision.clone(),
                    source: context.as_ref().map(|context| context.source.clone()),
                    scan_job_id: None,
                    recognition_run_id: None,
                    organization_plan_id: None,
                    tagging_plan_ids: Vec::new(),
                    destination_ids: Vec::new(),
                    job_id: None,
                    error_code,
                    created_at: stamp.clone(),
                    updated_at: stamp,
                },
                context,
            };
            self.db.put(TASKS, &task.id, &saved)?;
        }
        let mut queued: Vec<SavedTask> = self
            .db
            .list(TASKS)?
            .into_iter()
            .filter(|saved: &SavedTask| saved.task.state == MusicProcessingState::Queued)
            .collect();
        queued.sort_by(|a, b| {
            a.task
                .created_at
                .cmp(&b.task.created_at)
                .then_with(|| a.task.task_id.cmp(&b.task.task_id))
        });
        Ok(queued
            .into_iter()
            .take(20)
            .map(|saved| saved.task)
            .collect())
    }
}
