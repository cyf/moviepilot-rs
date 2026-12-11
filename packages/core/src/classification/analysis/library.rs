use super::*;

#[derive(Clone, Serialize, Deserialize)]
struct Accepted {
    item: LibraryItem,
    signature: String,
}
#[derive(Clone, Serialize, Deserialize)]
struct SavedPlan {
    plan: LibraryClassificationPlan,
    metadata_url: String,
    accepted: HashMap<String, Accepted>,
}
fn settings_match(settings: &Settings, saved: &SavedPlan) -> Result<()> {
    if library_root(&settings.library_path)? != Path::new(&saved.plan.root)
        || settings.language != saved.plan.language
        || settings.tmdb_url != saved.metadata_url
    {
        return Err(failure("library_classification_changed"));
    }
    Ok(())
}
impl Engine {
    pub fn library_classification_plans(&self) -> Result<Vec<LibraryClassificationPlan>> {
        Ok(self
            .db
            .list::<SavedPlan>("library_classification_plans")?
            .into_iter()
            .take(10)
            .map(|saved| saved.plan)
            .collect())
    }
    pub fn library_classification_history(&self) -> Result<Vec<LibraryClassificationResult>> {
        let mut history = self
            .db
            .list::<LibraryClassificationResult>("library_classification_results")?;
        history.sort_by(|a, b| {
            b.completed_at
                .cmp(&a.completed_at)
                .then_with(|| b.plan_id.cmp(&a.plan_id))
        });
        history.truncate(20);
        Ok(history)
    }
    pub fn discard_library_classification(&self, plan_id: &str) -> Result<()> {
        let _permit = self
            .organization_gate
            .try_acquire()
            .map_err(|_| failure("busy"))?;
        self.db.delete("library_classification_plans", plan_id)?;
        self.emit("library", "Classification review discarded");
        Ok(())
    }
    pub async fn preview_library_classification(
        self: &Arc<Self>,
        requests: Vec<LibraryClassificationRequest>,
        fetch_metadata: bool,
    ) -> Result<LibraryClassificationPlan> {
        ids(&requests
            .iter()
            .map(|r| r.item_id.clone())
            .collect::<Vec<_>>())?;
        let _permit = self
            .organization_gate
            .try_acquire()
            .map_err(|_| failure("busy"))?;
        if self.db.collection_len("library_classification_plans")? >= 10 {
            return Err(failure("library_classification_limit"));
        }
        let mut job = self.job("library_classification_preview", "")?;
        let flag = Arc::new(AtomicBool::new(false));
        lock(&self.cancellations)?.insert(job.id.clone(), flag.clone());
        let operation = async {
            let settings = self.settings()?;
            let root = library_root(&settings.library_path)?;
            let policy = self.classification_library()?.state.policy;
            let mut saved = SavedPlan {
                plan: LibraryClassificationPlan {
                    id: id(),
                    root: root.to_string_lossy().into_owned(),
                    language: settings.language.clone(),
                    policy_revision: policy.revision.clone(),
                    created_at: now(),
                    entries: vec![],
                },
                metadata_url: settings.tmdb_url,
                accepted: HashMap::new(),
            };
            let mut cache = FactsCache {
                metadata: HashMap::new(),
                language: settings.language,
            };
            let total = requests.len();
            for (index, request) in requests.into_iter().enumerate() {
                cancel(&flag)?;
                let item: LibraryItem = self
                    .db
                    .get("library", &request.item_id)?
                    .ok_or_else(|| failure("not_found"))?;
                let mut entry = LibraryClassificationEntry {
                    item_id: item.id.clone(),
                    title: item.media.title.clone(),
                    path: item.path.clone(),
                    previous: item.classification.clone(),
                    proposed: None,
                    changed_fields: vec![],
                    error: None,
                };
                let outcome: Result<()> = async {
                    let path = checked_file(&root, Path::new(&item.path))?;
                    let signature = source_signature(&path)?;
                    check_file(&root, &item, &signature)?;
                    let manual = match &request.choice {
                        LibraryCategoryChoice::Automatic => None,
                        LibraryCategoryChoice::Manual { category_id } => Some(category_id.as_str()),
                        LibraryCategoryChoice::KeepManual => item
                            .classification
                            .as_ref()
                            .and_then(|s| s.effective.as_ref())
                            .filter(|s| s.origin == ClassificationOrigin::Manual)
                            .map(|s| s.category_id.as_str()),
                    };
                    entry.proposed = cache
                        .snapshot(self, &item.media, &policy, manual, fetch_metadata, &flag)
                        .await?;
                    entry.changed_fields =
                        changes(entry.previous.as_ref(), entry.proposed.as_ref());
                    check_file(&root, &item, &signature)?;
                    saved
                        .accepted
                        .insert(item.id.clone(), Accepted { item, signature });
                    Ok(())
                }
                .await;
                if let Err(error) = outcome {
                    if error.code == "cancelled" {
                        return Err(error);
                    }
                    entry.proposed = None;
                    entry.changed_fields.clear();
                    entry.error = Some(error);
                }
                saved.plan.entries.push(entry);
                job.title = format!("{}/{}", index + 1, total);
                self.db.put("jobs", &job.id, &job)?;
                self.emit("jobs", &job.title);
            }
            cancel(&flag)?;
            settings_match(&self.settings()?, &saved)?;
            self.check_classification_revision(&policy.revision)?;
            if serde_json::to_vec(&saved)?.len() > 16 * 1024 * 1024 {
                return Err(failure("library_classification_limit"));
            }
            self.db
                .put("library_classification_plans", &saved.plan.id, &saved)?;
            self.emit("library", "Classification review ready");
            Ok(saved.plan)
        };
        let result = tokio::time::timeout(Duration::from_secs(180), operation)
            .await
            .unwrap_or_else(|_| {
                Err(AppError::retryable(
                    "timeout",
                    "Classification preview timed out. Select fewer files.",
                ))
            });
        lock(&self.cancellations)?.remove(&job.id);
        self.finish(job, &result.as_ref().map(|_| ()).map_err(Clone::clone))?;
        result
    }
    pub async fn execute_library_classification(
        self: &Arc<Self>,
        plan_id: String,
        mut item_ids: Vec<String>,
    ) -> Result<LibraryClassificationResult> {
        ids(&item_ids)?;
        item_ids.sort();
        let permit = self
            .organization_gate
            .clone()
            .try_acquire_owned()
            .map_err(|_| failure("busy"))?;
        if let Some(result) = self
            .db
            .get::<LibraryClassificationResult>("library_classification_results", &plan_id)?
        {
            if result.item_ids == item_ids {
                return Ok(result);
            }
            return Err(failure("library_classification_selection"));
        }
        let saved: SavedPlan = self
            .db
            .get("library_classification_plans", &plan_id)?
            .ok_or_else(|| failure("not_found"))?;
        for id in &item_ids {
            if !saved.accepted.contains_key(id)
                || !saved
                    .plan
                    .entries
                    .iter()
                    .any(|e| &e.item_id == id && e.error.is_none())
            {
                return Err(failure("library_classification_selection"));
            }
        }
        let job = self.job("library_classification", "")?;
        let flag = Arc::new(AtomicBool::new(false));
        lock(&self.cancellations)?.insert(job.id.clone(), flag.clone());
        let engine = self.clone();
        let task_flag = flag.clone();
        let result = tokio::task::spawn_blocking(move || -> Result<LibraryClassificationResult> {
            let _permit = permit;
            let flag = task_flag;
            cancel(&flag)?;
            let root = library_root(&saved.plan.root)?;
            let result = engine.db.write_once(|tx| {
                let settings: Settings = tx.get("settings", "main")?.unwrap_or_default();
                settings_match(&settings, &saved)?;
                let state: ClassificationState =
                    tx.get("classification", "state")?.unwrap_or_default();
                if state.policy.revision != saved.plan.policy_revision {
                    return Err(failure("library_classification_changed"));
                }
                let current: Option<SavedPlan> =
                    tx.get("library_classification_plans", &plan_id)?;
                if !equal(&current, &Some(saved.clone()))? {
                    return Err(failure("library_classification_changed"));
                }
                let mut result = LibraryClassificationResult {
                    plan_id: plan_id.clone(),
                    item_ids: item_ids.clone(),
                    items: vec![],
                    completed_at: now(),
                };
                for id in &item_ids {
                    cancel(&flag)?;
                    let accepted = &saved.accepted[id];
                    check_file(&root, &accepted.item, &accepted.signature)?;
                    let current: Option<LibraryItem> = tx.get("library", id)?;
                    if !equal(&current, &Some(accepted.item.clone()))? {
                        return Err(failure("library_classification_changed"));
                    }
                    let entry = saved
                        .plan
                        .entries
                        .iter()
                        .find(|e| &e.item_id == id)
                        .ok_or_else(|| failure("library_classification_selection"))?;
                    let mut item = accepted.item.clone();
                    item.classification = entry.proposed.clone();
                    write_document(tx, "library", id, &item)?;
                    result.items.push(item);
                }
                cancel(&flag)?;
                write_document(tx, "library_classification_results", &plan_id, &result)?;
                tx.delete("library_classification_plans", &plan_id)?;
                Ok(result)
            })?;
            engine.emit("library", "Library classifications saved");
            Ok(result)
        })
        .await
        .map_err(|_| failure("internal"))
        .and_then(|v| v);
        lock(&self.cancellations)?.remove(&job.id);
        self.finish(job, &result.as_ref().map(|_| ()).map_err(Clone::clone))?;
        result
    }
}
