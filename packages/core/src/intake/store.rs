use super::*;
use crate::library::{path_key, trusted_root};

impl Engine {
    pub(super) fn saved_intake_source(&self, id: &str) -> Result<SavedSource> {
        self.db
            .get("intake_sources", id)?
            .ok_or_else(|| AppError::new("not_found", "Intake source not found."))
    }
    pub(super) fn saved_intake_entry(&self, id: &str) -> Result<SavedEntry> {
        self.db
            .get("intake_entries", id)?
            .ok_or_else(|| AppError::new("not_found", "Intake entry not found."))
    }
    pub(super) fn checked_intake_entry(&self, id: &str, revision: &str) -> Result<SavedEntry> {
        let record = self.saved_intake_entry(id)?;
        if record.entry.revision != revision {
            return Err(failure("intake_changed"));
        }
        Ok(record)
    }
    pub(super) fn put_intake_entry(&self, record: &mut SavedEntry) -> Result<()> {
        record.entry.revision = id();
        record.entry.updated_at = now();
        self.db.put("intake_entries", &record.entry.id, record)?;
        self.emit("intake", "Video intake updated");
        Ok(())
    }
    pub(super) fn intake_review_error(
        &self,
        id: &str,
        revision: &str,
        error: &AppError,
    ) -> Result<()> {
        if error.code == "busy" {
            return Ok(());
        }
        let _gate = try_config(self)?;
        if let Ok(mut record) = self.checked_intake_entry(id, revision) {
            if matches!(record.entry.state, IntakeState::Review | IntakeState::Ready) {
                record.entry.state = IntakeState::Review;
                record.entry.error = Some(error.clone());
                self.put_intake_entry(&mut record)?;
            }
        }
        Ok(())
    }
    pub fn intake_sources(&self) -> Result<Vec<IntakeSource>> {
        let mut sources: Vec<SavedSource> = self.db.list("intake_sources")?;
        sources.sort_by(|a, b| a.source.name.cmp(&b.source.name));
        Ok(sources.into_iter().map(|s| s.source).collect())
    }
    pub fn save_intake_source(&self, mut source: IntakeSource) -> Result<IntakeSource> {
        let _gate = lock(&self.intake_config_gate)?;
        if source.name.trim().is_empty()
            || source.name.chars().count() > 100
            || source.name.chars().any(char::is_control)
            || source.settle_seconds > 3600
            || source
                .kind
                .as_deref()
                .is_some_and(|v| !matches!(v, "movie" | "tv"))
            || source.artwork && !source.scrape
        {
            return Err(failure("validation"));
        }
        let (input, input_id) = trusted_root(&source.source_path)?;
        let (output, output_id) = trusted_root(&source.destination_path)?;
        if filesystem::overlaps(&input, &output)
            || filesystem::overlaps(&input, &std::fs::canonicalize(&self.root)?)
            || filesystem::overlaps(&output, &std::fs::canonicalize(&self.root)?)
        {
            return Err(failure("intake_overlap"));
        }
        let settings = self.settings()?;
        if !settings.library_path.is_empty()
            && trusted_root(&settings.library_path)
                .is_ok_and(|(root, _)| filesystem::overlaps(&input, &root))
        {
            return Err(failure("intake_overlap"));
        }
        let previous = if source.id.is_empty() {
            None
        } else {
            Some(self.saved_intake_source(&source.id)?)
        };
        if previous
            .as_ref()
            .is_some_and(|old| old.source.revision != source.revision)
            || previous.is_none() && !source.revision.is_empty()
        {
            return Err(failure("intake_changed"));
        }
        let sources: Vec<SavedSource> = self.db.list("intake_sources")?;
        if sources.len() >= 64 && previous.is_none() {
            return Err(failure("intake_limit"));
        }
        for other in sources.iter().filter(|s| s.source.id != source.id) {
            let other_input = Path::new(&other.source.source_path);
            let other_output = Path::new(&other.source.destination_path);
            if filesystem::overlaps(&input, other_input)
                || filesystem::overlaps(&input, other_output)
                || filesystem::overlaps(&output, other_input)
            {
                return Err(failure("intake_overlap"));
            }
        }
        source.id = previous
            .as_ref()
            .map(|p| p.source.id.clone())
            .unwrap_or_else(id);
        source.revision = id();
        source.name = source.name.trim().into();
        source.source_path = input.to_string_lossy().into_owned();
        source.destination_path = output.to_string_lossy().into_owned();
        let initialized = previous.as_ref().is_some_and(|old| {
            path_key(Path::new(&old.source.source_path)) == path_key(&input)
                && old.source_identity == input_id
        });
        self.db.put(
            "intake_sources",
            &source.id,
            &SavedSource {
                source: source.clone(),
                source_identity: input_id,
                destination_identity: output_id,
                initialized: initialized && previous.as_ref().is_some_and(|p| p.initialized),
            },
        )?;
        self.emit("intake", "Intake source saved");
        Ok(source)
    }
    pub fn delete_intake_source(&self, id: &str, revision: &str) -> Result<()> {
        let _gate = lock(&self.intake_config_gate)?;
        if self.saved_intake_source(id)?.source.revision != revision {
            return Err(failure("intake_changed"));
        }
        self.db.delete("intake_sources", id)?;
        self.emit("intake", "Intake source deleted");
        Ok(())
    }
    pub fn intake_entry(&self, id: &str) -> Result<IntakeEntry> {
        Ok(self.saved_intake_entry(id)?.entry)
    }
    pub fn intake_entries(&self, request: IntakePageRequest) -> Result<IntakePage> {
        let mut entries: Vec<SavedEntry> = self.db.list("intake_entries")?;
        entries.retain(|r| {
            request
                .source_id
                .as_ref()
                .is_none_or(|v| v == &r.entry.source_id)
                && request.state.is_none_or(|v| v == r.entry.state)
        });
        entries.sort_by(|a, b| {
            b.entry
                .updated_at
                .cmp(&a.entry.updated_at)
                .then_with(|| a.entry.id.cmp(&b.entry.id))
        });
        let total = entries.len() as u32;
        let size = if request.page_size == 0 {
            25
        } else {
            request.page_size.clamp(1, 100)
        };
        let pages = total.div_ceil(size).max(1);
        let page = request.page.max(1).min(pages);
        Ok(IntakePage {
            items: entries
                .into_iter()
                .skip(((page - 1) * size) as usize)
                .take(size as usize)
                .map(|r| r.entry)
                .collect(),
            total,
            page,
            pages,
        })
    }
    pub(crate) fn recover_intake(&self) -> Result<()> {
        for mut record in self.db.list::<SavedEntry>("intake_entries")? {
            if record.entry.state == IntakeState::Running {
                record.entry.state = IntakeState::Review;
                record.entry.error = Some(failure("intake_interrupted"));
                self.put_intake_entry(&mut record)?;
            }
            // A pre-shutdown observation is not a second stable sample after startup.
            if record.entry.state == IntakeState::Settling {
                record.stable_checks = 0;
                record.stable_since = now();
                self.db.put("intake_entries", &record.entry.id, &record)?;
            }
        }
        Ok(())
    }
    pub fn retry_intake_entry(&self, request: IntakeRevisionRequest) -> Result<IntakeEntry> {
        let _gate = lock(&self.intake_config_gate)?;
        let mut record = self.checked_intake_entry(&request.id, &request.revision)?;
        if record
            .entry
            .error
            .as_ref()
            .is_some_and(|error| error.code == "intake_baseline")
        {
            return Err(failure("intake_baseline"));
        }
        if !matches!(
            record.entry.state,
            IntakeState::Review | IntakeState::Skipped | IntakeState::Ready
        ) {
            return Err(failure("intake_state"));
        }
        let source = self.saved_intake_source(&record.entry.source_id)?;
        let key = config_key(&self.settings()?, &source.source)?;
        let has_writes = self.intake_plan_has_writes(&record)?;
        if !has_writes
            && (record.config_key != key || record.entry.source_revision != source.source.revision)
        {
            filesystem::roots(&source)?;
            if filesystem::observation(
                Path::new(&source.source.source_path),
                Path::new(&record.entry.path),
                &AtomicBool::new(false),
            )?
            .0 != record.entry.version
            {
                return Err(failure("intake_source_changed"));
            }
            self.reset_intake_review(&mut record, &source, &key);
        }
        filesystem::check_entry(&source, &record)?;
        if record.config_key != key {
            return Err(failure("intake_changed"));
        }
        if !has_writes
            && record
                .entry
                .organization
                .as_ref()
                .is_some_and(|p| p.entries.iter().any(|e| e.collision))
        {
            self.reset_intake_review(&mut record, &source, &key);
        }
        record.entry.error = None;
        // Retain the existing plan after any potential write. Exclusive journals, not a fresh plan, own recovery.
        record.entry.state = if record.entry.organization.is_some() {
            IntakeState::Ready
        } else {
            IntakeState::Review
        };
        self.put_intake_entry(&mut record)?;
        Ok(record.entry)
    }
    pub(super) fn reset_intake_review(
        &self,
        record: &mut SavedEntry,
        source: &SavedSource,
        key: &str,
    ) {
        record.entry.source_revision = source.source.revision.clone();
        record.source_identity = source.source_identity.clone();
        record.destination_identity = source.destination_identity.clone();
        record.config_key = key.into();
        record.match_key = None;
        record.scrape_plan_id = None;
        record.scraped = false;
        record.entry.match_review = None;
        record.entry.organization = None;
        record.entry.media = None;
        record.entry.job_id = None;
        record.entry.error = None;
        if record.entry.state != IntakeState::Settling {
            record.entry.state = IntakeState::Review;
        }
    }
    pub fn skip_intake_entry(&self, request: IntakeRevisionRequest) -> Result<IntakeEntry> {
        let _gate = lock(&self.intake_config_gate)?;
        let mut record = self.checked_intake_entry(&request.id, &request.revision)?;
        if matches!(
            record.entry.state,
            IntakeState::Running | IntakeState::Completed
        ) {
            return Err(failure("intake_state"));
        }
        record.entry.state = IntakeState::Skipped;
        self.put_intake_entry(&mut record)?;
        Ok(record.entry)
    }
}
