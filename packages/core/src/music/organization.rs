//! Reviewed organization of confirmed ordinary music files. Sources and tags are immutable.
mod companions;
pub(crate) mod journal;
mod naming;
mod types;
pub use naming::DEFAULT_MUSIC_NAMING_TEMPLATE;
pub use types::*;

use super::recognition::{
    check_organization_revision, check_organization_source, organization_source,
    ValidatedMusicSource,
};
use crate::{
    db::write_document,
    library::checked_file,
    models::Job,
    service::{id, lock, now, source_signature},
    AppError, Engine, Result,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::Path,
    sync::{atomic::AtomicBool, Arc},
};

const PLANS: &str = "music_organization_plans";
const DESTINATIONS: &str = "music_organization_destinations";
const PAGE_SIZE: u32 = 20;

impl Engine {
    pub(crate) fn music_organization_history(&self) -> Result<Vec<MusicOrganizationDestination>> {
        self.db.list(DESTINATIONS)
    }
}

pub(super) fn failure(code: &str) -> AppError {
    AppError::new(code, match code {
        "music_organization_selection" => "Select 1–100 distinct audio files with confirmed track identities.",
        "music_organization_cue" => "Select one CUE image and confirm every logical track against the same release edition.",
        "music_organization_confirmation" => "Review the frozen destinations and explicitly confirm organization or resume.",
        "music_organization_collision" => "A destination already exists or has changed. Nothing is overwritten or adopted by content alone.",
        "music_organization_changed" => "The source, identity, companion group, catalog endpoint, or destination root changed. Create a fresh preview.",
        "music_organization_journal" => "Owned staging could not be verified. Preserve the files and review a fresh plan.",
        "music_organization_publish" => "Exclusive destination publication failed. Check filesystem support and permissions, then review before resuming.",
        "music_organization_not_found" => "This music organization review was not found.",
        "music_organization_state" => "This review is running, completed, discarded, or blocked by preview collisions.",
        "music_naming_path" => "Music naming must produce a portable relative path with its original audio extension and no traversal or reserved components.",
        "cancelled" => "Music organization cancelled. Completed destinations and all source files are preserved; resume requires confirmation.",
        "unsafe_path" => "The music destination passes through a linked or unsafe directory.",
        _ => "Review the music organization plan before continuing.",
    })
}

#[derive(Clone, Serialize, Deserialize)]
struct SavedPlan {
    version: u32,
    #[serde(default)]
    copy_only: bool,
    plan: MusicOrganizationPlan,
    root: journal::Root,
    sources: Vec<ValidatedMusicSource>,
    directories: Vec<companions::DirectorySnapshot>,
    stages: HashMap<String, journal::Stage>,
}

/// Read-only bridge from immutable organization receipts to later library edits.
/// The original publication proof remains immutable after a metadata replacement.
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct TrustedMusicDestination {
    pub record: MusicOrganizationDestination,
    pub root: journal::Root,
    pub source: ValidatedMusicSource,
    pub identity: journal::FileIdentity,
    pub digest: String,
}

pub(crate) fn trusted_destination(
    engine: &Engine,
    destination_id: &str,
) -> Result<TrustedMusicDestination> {
    let destination_id = super::id(destination_id)?;
    let record: MusicOrganizationDestination = engine
        .db
        .get(DESTINATIONS, &destination_id)?
        .ok_or_else(|| failure("music_organization_not_found"))?;
    let saved = load(engine, &record.plan_id)?;
    let entry = saved
        .plan
        .entries
        .iter()
        .find(|entry| entry.id == record.entry_id)
        .filter(|entry| {
            entry.kind == MusicOrganizationKind::Audio
                && entry.state == MusicOrganizationEntryState::Completed
                && entry.destination == record.path
                && entry.file_id == record.file_id
                && entry.binding.revision == record.binding_revision
        })
        .ok_or_else(|| failure("music_organization_changed"))?;
    let source = saved
        .sources
        .iter()
        .find(|source| source.file.id == entry.file_id)
        .ok_or_else(|| failure("music_organization_changed"))?;
    let stage = saved
        .stages
        .get(&entry.id)
        .ok_or_else(|| failure("music_organization_journal"))?;
    Ok(TrustedMusicDestination {
        record,
        root: saved.root,
        source: source.clone(),
        identity: stage
            .identity
            .clone()
            .ok_or_else(|| failure("music_organization_journal"))?,
        digest: stage
            .digest
            .clone()
            .ok_or_else(|| failure("music_organization_journal"))?,
    })
}

fn load(engine: &Engine, plan_id: &str) -> Result<SavedPlan> {
    let plan_id = super::id(plan_id)?;
    let saved: SavedPlan = engine
        .db
        .get(PLANS, &plan_id)?
        .ok_or_else(|| failure("music_organization_not_found"))?;
    if saved.version != 1 {
        return Err(failure("music_library_version"));
    }
    Ok(saved)
}

pub(super) fn verify_published_cue(
    engine: &Engine,
    plan_id: &str,
    file_id: &str,
    flag: &std::sync::atomic::AtomicBool,
) -> Result<()> {
    let saved = load(engine, plan_id)?;
    let sheet = saved
        .plan
        .entries
        .iter()
        .find(|entry| {
            entry.file_id == file_id
                && entry.kind == MusicOrganizationKind::CueSheet
                && entry.state == MusicOrganizationEntryState::Completed
        })
        .ok_or_else(|| failure("music_organization_changed"))?;
    let stage = saved
        .stages
        .get(&sheet.id)
        .ok_or_else(|| failure("music_organization_journal"))?;
    journal::check_root(&saved.root)?;
    let path =
        crate::library::checked_file(Path::new(&saved.root.path), Path::new(&sheet.destination))?;
    if stage.identity.as_ref() != Some(&journal::identity(&path)?)
        || stage.digest.as_deref() != Some(journal::digest(&path, flag)?.as_str())
    {
        return Err(failure("music_organization_changed"));
    }
    journal::check_root(&saved.root)
}

fn save(engine: &Engine, saved: &mut SavedPlan) -> Result<()> {
    saved.plan.revision = id();
    saved.plan.updated_at = now();
    engine.db.put(PLANS, &saved.plan.id, saved)
}

fn entry(
    source: &ValidatedMusicSource,
    from: String,
    relative: String,
    root: &str,
    kind: MusicOrganizationKind,
) -> Result<MusicOrganizationEntry> {
    naming::validate_path(&relative)?;
    Ok(MusicOrganizationEntry {
        id: id(),
        file_id: source.file.id.clone(),
        source_signature: source_signature(Path::new(&from))?,
        source: from,
        destination: Path::new(root)
            .join(&relative)
            .to_string_lossy()
            .into_owned(),
        relative_path: relative,
        kind,
        binding: source.binding.clone(),
        state: MusicOrganizationEntryState::Planned,
        method: None,
        error_code: None,
    })
}

impl Engine {
    pub fn music_organization_plan(&self, plan_id: &str) -> Result<MusicOrganizationPlan> {
        let mut saved = load(self, plan_id)?;
        if saved.plan.state == MusicOrganizationState::Running {
            let active = saved.plan.job.as_ref().is_some_and(|job| {
                lock(&self.cancellations).is_ok_and(|flags| flags.contains_key(&job.id))
            });
            if !active {
                // The worker may have saved a newer receipt between this read
                // and the cancellation-map check. Recover only the exact revision
                // observed, without holding the database and flag locks together.
                saved = self.db.write_once(|tx| {
                    let mut current: SavedPlan = tx
                        .get(PLANS, &saved.plan.id)?
                        .ok_or_else(|| failure("music_organization_not_found"))?;
                    if current.plan.revision == saved.plan.revision
                        && current.plan.state == MusicOrganizationState::Running
                    {
                        current.plan.state = MusicOrganizationState::ReviewRequired;
                        if let Some(job) = &current.plan.job {
                            current.plan.job = tx.get("jobs", &job.id)?;
                        }
                        current.plan.revision = id();
                        current.plan.updated_at = now();
                        write_document(tx, PLANS, &current.plan.id, &current)?;
                    }
                    Ok(current)
                })?;
            }
        }
        Ok(saved.plan)
    }

    pub fn music_organization_plans(&self, page: u32) -> Result<MusicOrganizationPage> {
        let page = super::page(page)?;
        let mut saved = self.db.list::<SavedPlan>(PLANS)?;
        saved.sort_by(|a, b| {
            b.plan
                .created_at
                .cmp(&a.plan.created_at)
                .then_with(|| b.plan.id.cmp(&a.plan.id))
        });
        let total = saved.len() as u32;
        let items = saved
            .into_iter()
            .skip(((page - 1) * PAGE_SIZE) as usize)
            .take(PAGE_SIZE as usize)
            .map(|saved| self.music_organization_plan(&saved.plan.id))
            .collect::<Result<_>>()?;
        Ok(MusicOrganizationPage {
            items,
            page,
            pages: total.div_ceil(PAGE_SIZE).max(1),
            total,
            default_template: DEFAULT_MUSIC_NAMING_TEMPLATE.into(),
        })
    }

    pub async fn preview_music_organization(
        self: &Arc<Self>,
        file_ids: Vec<String>,
        destination: &str,
        template: &str,
        include_companions: bool,
    ) -> Result<MusicOrganizationPlan> {
        self.preview_music_organization_with(
            file_ids,
            destination,
            template,
            include_companions,
            false,
            |_| Ok(()),
        )
        .await
    }

    pub(crate) async fn preview_music_organization_with(
        self: &Arc<Self>,
        file_ids: Vec<String>,
        destination: &str,
        template: &str,
        include_companions: bool,
        copy_only: bool,
        validate: impl FnOnce(&[ValidatedMusicSource]) -> Result<()> + Send + 'static,
    ) -> Result<MusicOrganizationPlan> {
        if file_ids.is_empty()
            || file_ids.len() > 100
            || file_ids.iter().collect::<HashSet<_>>().len() != file_ids.len()
        {
            return Err(failure("music_organization_selection"));
        }
        let permit = self
            .music_scan_gate
            .clone()
            .try_acquire_owned()
            .map_err(|_| failure("busy"))?;
        let engine = self.clone();
        let destination = destination.to_string();
        let template = template.to_string();
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let sources: Vec<_> = file_ids
                .iter()
                .map(|file_id| organization_source(&engine, file_id))
                .collect::<Result<_>>()?;
            validate(&sources)?;
            engine.preview_music_files(
                sources,
                &destination,
                &template,
                include_companions,
                copy_only,
            )
        })
        .await
        .map_err(|_| failure("internal"))?
    }

    fn preview_music_files(
        &self,
        sources: Vec<ValidatedMusicSource>,
        destination: &str,
        template: &str,
        include_companions: bool,
        copy_only: bool,
    ) -> Result<MusicOrganizationPlan> {
        let root = journal::root(destination)?;
        let exclusions = self.transfer_exclusions()?;
        if sources.len() > 1 && sources.iter().any(|source| source.cue_sheet.is_some()) {
            return Err(failure("music_organization_cue"));
        }
        let common_id = |get_id: fn(&ValidatedMusicSource) -> &String| {
            let first = get_id(&sources[0]);
            sources
                .iter()
                .all(|source| get_id(source) == first)
                .then(|| first.clone())
                .unwrap_or_default()
        };
        let mut entries = Vec::new();
        let mut warnings = vec![MusicOrganizationWarning { code: MusicOrganizationWarningCode::PartialSelection, path: None, message: "Only these selected physical files are organized; this review makes no complete-album claim.".into() }];
        for source in &sources {
            for path in std::iter::once(&source.file.path).chain(source.cue_sheet.iter()) {
                if crate::organize::exclusions::blocked(&exclusions, path)? {
                    return Err(AppError::new(
                        "transfer_exclude_words",
                        "An organization exclusion matches a selected music file.",
                    ));
                }
            }
            let (relative, found) = naming::render(
                &source.binding,
                Path::new(&source.file.path),
                &source.file.evidence,
                template,
            )?;
            warnings.extend(found);
            if let Some(cue_sheet) = &source.cue_sheet {
                let directory = Path::new(&relative)
                    .parent()
                    .ok_or_else(|| failure("music_naming_path"))?;
                for (path, kind) in [
                    (&source.file.path, MusicOrganizationKind::CueImage),
                    (cue_sheet, MusicOrganizationKind::CueSheet),
                ] {
                    let name = Path::new(path)
                        .file_name()
                        .ok_or_else(|| failure("music_organization_changed"))?;
                    let relative = directory.join(name).to_string_lossy().replace('\\', "/");
                    entries.push(entry(source, path.clone(), relative, &root.path, kind)?);
                }
                continue;
            }
            entries.push(entry(
                source,
                source.file.path.clone(),
                relative,
                &root.path,
                MusicOrganizationKind::Audio,
            )?);
        }
        let mut directories = Vec::new();
        if include_companions && sources.iter().all(|source| source.cue_sheet.is_none()) {
            let (found, snapshots, found_warnings) =
                companions::discover(&entries, template == DEFAULT_MUSIC_NAMING_TEMPLATE)?;
            directories = snapshots;
            warnings.extend(found_warnings);
            for companion in found {
                if crate::organize::exclusions::blocked(
                    &exclusions,
                    &companion.source.to_string_lossy(),
                )? {
                    continue;
                }
                entries.push(entry(
                    &sources[companion.owner],
                    companion.source.to_string_lossy().into_owned(),
                    companion.relative,
                    &root.path,
                    companion.kind,
                )?);
            }
        }
        let mut keys = HashSet::new();
        let mut can_execute = true;
        for item in &mut entries {
            if sources.iter().any(|source| {
                Path::new(&root.path).starts_with(&source.root)
                    || Path::new(&item.destination).starts_with(&source.root)
            }) {
                return Err(AppError::new("music_organization_overlap", "Choose a destination outside the inventoried music source root. Organization preserves the frozen physical source group."));
            }
            if !keys.insert(item.relative_path.to_lowercase()) {
                can_execute = false;
                item.error_code = Some("music_organization_collision".into());
                warnings.push(MusicOrganizationWarning {
                    code: MusicOrganizationWarningCode::DuplicateDestination,
                    path: Some(item.destination.clone()),
                    message: "Selected files produce duplicate or case-only destinations.".into(),
                });
            }
            if journal::collision(Path::new(&root.path), &item.relative_path)? {
                can_execute = false;
                item.error_code = Some("music_organization_collision".into());
                warnings.push(MusicOrganizationWarning { code: MusicOrganizationWarningCode::Collision, path: Some(item.destination.clone()), message: "A destination or a case-only path already exists; no file will be overwritten.".into() });
            }
        }
        let stamp = now();
        let plan = MusicOrganizationPlan {
            id: id(),
            revision: id(),
            created_at: stamp.clone(),
            updated_at: stamp,
            destination_root: root.path.clone(),
            template: template.to_string(),
            include_companions,
            album_id: common_id(|source| &source.binding.candidate.album.id),
            release_id: common_id(|source| &source.binding.candidate.release.id),
            entries,
            warnings,
            state: MusicOrganizationState::Preview,
            can_execute,
            job: None,
        };
        let saved = SavedPlan {
            version: 1,
            copy_only,
            plan: plan.clone(),
            root,
            sources,
            directories,
            stages: HashMap::new(),
        };
        self.db.put(PLANS, &plan.id, &saved)?;
        Ok(plan)
    }

    pub async fn execute_music_organization(
        self: &Arc<Self>,
        plan_id: &str,
        confirmed: bool,
    ) -> Result<Job> {
        self.execute_music_organization_with_cancel(
            plan_id,
            confirmed,
            Arc::new(AtomicBool::new(false)),
        )
        .await
    }

    pub(crate) async fn execute_music_organization_with_cancel(
        self: &Arc<Self>,
        plan_id: &str,
        confirmed: bool,
        flag: Arc<AtomicBool>,
    ) -> Result<Job> {
        if !confirmed {
            return Err(failure("music_organization_confirmation"));
        }
        journal::cancelled(&flag)?;
        let music = self
            .music_scan_gate
            .clone()
            .try_acquire_owned()
            .map_err(|_| failure("busy"))?;
        let organization = self
            .organization_gate
            .clone()
            .try_acquire_owned()
            .map_err(|_| failure("busy"))?;
        let mut saved = load(self, plan_id)?;
        if !saved.plan.can_execute
            || matches!(
                saved.plan.state,
                MusicOrganizationState::Completed | MusicOrganizationState::Discarded
            )
        {
            return Err(failure("music_organization_state"));
        }
        if saved.plan.state == MusicOrganizationState::Running
            && saved.plan.job.as_ref().is_some_and(|job| {
                lock(&self.cancellations).is_ok_and(|flags| flags.contains_key(&job.id))
            })
        {
            return Err(failure("busy"));
        }
        let job = Job {
            id: id(),
            kind: "music_organization".into(),
            title: if saved.plan.release_id.is_empty() {
                "Music collection".into()
            } else {
                format!(
                    "Music: {}",
                    saved.sources[0].binding.candidate.release.title
                )
            },
            state: "running".into(),
            detail: String::new(),
            localized_detail: None,
            created_at: now(),
            subscription_search: None,
        };
        journal::cancelled(&flag)?;
        lock(&self.cancellations)?.insert(job.id.clone(), flag.clone());
        saved.plan.state = MusicOrganizationState::Running;
        saved.plan.job = Some(job.clone());
        saved.plan.revision = id();
        saved.plan.updated_at = now();
        let started = self.db.write_once(|tx| {
            write_document(tx, PLANS, &saved.plan.id, &saved)?;
            write_document(tx, "jobs", &job.id, &job)
        });
        if let Err(error) = started {
            lock(&self.cancellations)?.remove(&job.id);
            return Err(error);
        }
        let engine = self.clone();
        let active = job.clone();
        tokio::spawn(async move {
            let worker = engine.clone();
            let plan_id = saved.plan.id.clone();
            let result = tokio::task::spawn_blocking(move || {
                let (_music, _organization) = (music, organization);
                worker.organize_music_files(saved, &flag)
            })
            .await
            .map_err(|_| failure("internal"))
            .and_then(|value| value);
            if let Ok(finished) = engine.finish(active.clone(), &result) {
                if let Ok(mut saved) = load(&engine, &plan_id) {
                    saved.plan.job = Some(finished);
                    saved.plan.state = match &result {
                        Ok(()) => MusicOrganizationState::Completed,
                        Err(error) if error.code == "cancelled" => {
                            MusicOrganizationState::Cancelled
                        }
                        Err(_) => MusicOrganizationState::Failed,
                    };
                    if result.is_ok() {
                        saved.plan.can_execute = false;
                    }
                    if let Err(error) = save(&engine, &mut saved) {
                        tracing::error!(code=%error.code, "Could not finish music organization review");
                    }
                }
            }
            if let Ok(mut flags) = lock(&engine.cancellations) {
                flags.remove(&active.id);
            }
            engine.emit("music_organization", "Music organization finished");
        });
        self.emit("music_organization", "Music organization started");
        Ok(job)
    }

    pub fn discard_music_organization(
        &self,
        plan_id: &str,
        revision: &str,
        confirmed: bool,
    ) -> Result<()> {
        if !confirmed {
            return Err(failure("music_organization_confirmation"));
        }
        let _permit = self
            .music_scan_gate
            .try_acquire()
            .map_err(|_| failure("busy"))?;
        let mut saved = load(self, plan_id)?;
        if saved.plan.revision != revision
            || matches!(
                saved.plan.state,
                MusicOrganizationState::Running
                    | MusicOrganizationState::Completed
                    | MusicOrganizationState::Discarded
            )
        {
            return Err(failure("music_organization_state"));
        }
        saved.plan.state = MusicOrganizationState::Discarded;
        saved.plan.can_execute = false;
        save(self, &mut saved)
    }

    fn check_music_entry(&self, saved: &SavedPlan, index: usize) -> Result<()> {
        journal::check_root(&saved.root)?;
        let entry = &saved.plan.entries[index];
        let source = saved
            .sources
            .iter()
            .find(|source| source.file.id == entry.file_id)
            .ok_or_else(|| failure("music_organization_changed"))?;
        check_organization_source(self, source)?;
        checked_file(Path::new(&source.root), Path::new(&entry.source))
            .map_err(|_| failure("music_organization_changed"))?;
        if source_signature(Path::new(&entry.source))? != entry.source_signature {
            return Err(failure("music_organization_changed"));
        }
        naming::validate_path(&entry.relative_path)?;
        if Path::new(&saved.root.path).join(&entry.relative_path) != Path::new(&entry.destination) {
            return Err(failure("music_organization_changed"));
        }
        Ok(())
    }

    fn complete_music_entry(
        &self,
        saved: &mut SavedPlan,
        index: usize,
        publish: bool,
        flag: &AtomicBool,
    ) -> Result<()> {
        crate::music::processing::check_parent(self, flag)?;
        let source = saved
            .sources
            .iter()
            .find(|source| source.file.id == saved.plan.entries[index].file_id)
            .cloned()
            .ok_or_else(|| failure("music_organization_changed"))?;
        let entry_id = saved.plan.entries[index].id.clone();
        self.db.write_once(|tx| {
            // Endpoint and identity database changes cannot interleave publication
            // with its receipt. The owned journal spans filesystem failures.
            check_organization_revision(tx, &source)?;
            journal::check_root(&saved.root)?;
            let reviewed = &saved.plan.entries[index];
            if source_signature(Path::new(&reviewed.source))? != reviewed.source_signature {
                return Err(failure("music_organization_changed"));
            }
            crate::library::checked_directory(
                Path::new(&saved.root.path),
                Path::new(&reviewed.destination)
                    .parent()
                    .ok_or_else(|| failure("unsafe_path"))?,
            )?;
            let destination = &saved.plan.entries[index].destination;
            let stage = saved
                .stages
                .get(&saved.plan.entries[index].id)
                .ok_or_else(|| failure("music_organization_journal"))?;
            if publish {
                stage.publish(Path::new(destination), flag)?;
            } else {
                stage.verify(Path::new(destination), flag)?;
            }
            let entry = &mut saved.plan.entries[index];
            let stage = saved
                .stages
                .get(&entry.id)
                .ok_or_else(|| failure("music_organization_journal"))?;
            let method = stage
                .method
                .ok_or_else(|| failure("music_organization_journal"))?;
            entry.state = MusicOrganizationEntryState::Completed;
            entry.method = Some(method);
            entry.error_code = None;
            let record = MusicOrganizationDestination {
                id: entry.id.clone(),
                plan_id: saved.plan.id.clone(),
                entry_id: entry.id.clone(),
                file_id: entry.file_id.clone(),
                release_id: entry.binding.candidate.release.id.clone(),
                binding_revision: entry.binding.revision.clone(),
                path: entry.destination.clone(),
                kind: entry.kind,
                method,
                organized_at: now(),
            };
            saved.plan.revision = id();
            saved.plan.updated_at = now();
            write_document(tx, PLANS, &saved.plan.id, saved)?;
            write_document(tx, DESTINATIONS, &record.id, &record)?;
            Ok(())
        })?;
        saved
            .stages
            .get(&entry_id)
            .ok_or_else(|| failure("music_organization_journal"))?
            .cleanup();
        self.emit("music_organization", "Music organization entry completed");
        Ok(())
    }

    fn organize_music_files(&self, mut saved: SavedPlan, flag: &AtomicBool) -> Result<()> {
        // Validate the whole reviewed set before the first filesystem effect.
        journal::cancelled(flag)?;
        let exclusions = self.transfer_exclusions()?;
        for scope in &saved.directories {
            companions::check(scope)?;
        }
        for index in 0..saved.plan.entries.len() {
            self.check_music_entry(&saved, index)?;
            let entry = &saved.plan.entries[index];
            if entry.state != MusicOrganizationEntryState::Completed
                && crate::organize::exclusions::blocked(&exclusions, &entry.source)?
            {
                return Err(AppError::new("transfer_exclude_words", "An organization exclusion now matches a selected music file. Preview the transfer again."));
            }
            if journal::collision(Path::new(&saved.root.path), &entry.relative_path)? {
                let stage = saved
                    .stages
                    .get(&entry.id)
                    .filter(|stage| stage.publishing)
                    .ok_or_else(|| failure("music_organization_collision"))?;
                stage.verify(Path::new(&entry.destination), flag)?;
            } else if entry.state == MusicOrganizationEntryState::Completed {
                return Err(failure("music_organization_changed"));
            }
        }
        for index in 0..saved.plan.entries.len() {
            journal::cancelled(flag)?;
            crate::music::processing::check_parent(self, flag)?;
            self.check_music_entry(&saved, index)?;
            if saved.plan.entries[index].state == MusicOrganizationEntryState::Completed {
                continue;
            }
            let entry = saved.plan.entries[index].clone();
            let outcome = (|| -> Result<()> {
                if let Some(stage) = saved.stages.get(&entry.id).filter(|stage| stage.publishing) {
                    if fs::symlink_metadata(&entry.destination).is_ok() {
                        stage.verify(Path::new(&entry.destination), flag)?;
                        return self.complete_music_entry(&mut saved, index, false, flag);
                    }
                }
                if journal::collision(Path::new(&saved.root.path), &entry.relative_path)? {
                    return Err(failure("music_organization_collision"));
                }
                let mut stage = saved
                    .stages
                    .get(&entry.id)
                    .cloned()
                    .map(Ok)
                    .unwrap_or_else(|| {
                        journal::Stage::new(Path::new(&entry.destination), &entry.id)
                    })?;
                saved.stages.insert(entry.id.clone(), stage.clone());
                save(self, &mut saved)?; // Intent and ownership token precede mkdir/copy/link.
                crate::music::processing::check_parent(self, flag)?;
                crate::organize::prepare_parent(
                    Path::new(&saved.root.path),
                    Path::new(&entry.destination),
                )?;
                if saved.copy_only {
                    stage.prepare_copy(Path::new(&entry.source), flag)?;
                } else {
                    stage.prepare(Path::new(&entry.source), flag)?;
                }
                saved.stages.insert(entry.id.clone(), stage.clone());
                saved.plan.entries[index].state = MusicOrganizationEntryState::Staged;
                saved.plan.entries[index].method = stage.method;
                save(self, &mut saved)?;
                self.check_music_entry(&saved, index)?;
                if journal::collision(Path::new(&saved.root.path), &entry.relative_path)? {
                    return Err(failure("music_organization_collision"));
                }
                stage.publishing = true;
                saved.stages.insert(entry.id.clone(), stage.clone());
                saved.plan.entries[index].state = MusicOrganizationEntryState::Publishing;
                save(self, &mut saved)?; // File identity + digest persist BEFORE exclusive publication.
                self.complete_music_entry(&mut saved, index, true, flag)
            })();
            if let Err(error) = outcome {
                saved.plan.entries[index].state = MusicOrganizationEntryState::Failed;
                saved.plan.entries[index].error_code = Some(error.code.clone());
                let _ = save(self, &mut saved);
                return Err(error);
            }
        }
        Ok(())
    }
}
