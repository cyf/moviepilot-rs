//! Explicitly reviewed, copy-on-write metadata updates to organized library audio.
mod dsd;
mod fields;
mod id3;
mod io;
mod journal;
mod mp4;
mod native;
mod payload;
mod remote;
mod types;
pub use types::*;

use crate::{
    db::write_document,
    library::{checked_directory, checked_file},
    models::Job,
    music::{
        organization::{
            self, journal as files, MusicOrganizationDestination, MusicOrganizationKind,
            TrustedMusicDestination,
        },
        recognition::{
            check_organization_revision, check_organization_source, organization_source,
        },
    },
    service::{id, lock, now},
    AppError, Engine, Result,
};
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    io::Cursor,
    path::Path,
    sync::{atomic::AtomicBool, Arc},
};

const PLANS: &str = "music_tagging_plans";
const ARTIFACTS: &str = "music_tagging_artifacts";
const PAGE_SIZE: u32 = 20;

fn failure(code: &str) -> AppError {
    AppError::new(code,match code {
        "music_tagging_selection"=>"Select 1–20 distinct organized audio destinations.",
        "music_tagging_confirmation"=>"Review the current metadata plan and explicitly confirm this revision before writing or resuming.",
        "music_tagging_changed"=>"The destination, source, recognition binding, catalog endpoint, or artifact generation changed. Create a new review.",
        "music_tagging_not_found"=>"This music metadata review or organized destination was not found.",
        "music_tagging_state"=>"This metadata review is running, completed, discarded, or no longer executable.",
        "music_tagging_format"=>"This audio or native tag layout cannot be safely preserved by the current metadata writer.",
        "music_tagging_legacy"=>"This legacy or flagged native tag layout needs preservation support before it can be edited safely.",
        "music_tagging_limit"=>"Metadata writing currently supports files up to 128 MiB and JPEG/PNG artwork up to 16 MiB and 8192 pixels.",
        "music_tagging_metadata"=>"The reviewed metadata contains invalid or unsupported field values.",
        "music_tagging_artwork"=>"Select an accessible, valid local JPEG or PNG image for the cover review.",
        "music_tagging_cover_release"=>"Select reviewed tracks from one exact release before using Cover Art Archive artwork.",
        "music_tagging_cover_missing"=>"Cover Art Archive has no front cover for this exact release. Use a local cover or keep the existing artwork.",
        "music_tagging_cover_unavailable"=>"Cover Art Archive is temporarily unavailable. Retry the preview later or use a local cover.",
        "music_tagging_journal"=>"The owned metadata stage or original backup could not be verified. Preserve these files and review recovery.",
        "music_tagging_recovery"=>"A verified replacement has started. Explicitly resume this review to finish recovery before discarding it.",
        "music_tagging_preservation"=>"The staged result changed unrelated tags, pictures, encoded audio, or sample references. The library destination was preserved.",
        "cancelled"=>"Music metadata writing cancelled. Sources and verified originals are preserved; resuming requires a new confirmation.",
        _=>"Review the music metadata plan and filesystem permissions before continuing.",
    })
}

#[derive(Clone, Serialize, Deserialize)]
struct Artifact {
    generation: String,
    proof: journal::Proof,
}
#[derive(Clone, Serialize, Deserialize)]
struct SavedItem {
    trusted: TrustedMusicDestination,
    source: journal::Proof,
    artifact: Artifact,
    expected: fields::Expected,
    after: BTreeMap<String, Vec<String>>,
    preserved: String,
    raw_preserved: String,
    payload: String,
    cover_changed: bool,
    replacement: Option<journal::Replacement>,
}
#[derive(Clone, Serialize, Deserialize)]
struct Cover {
    path: String,
    #[serde(default)]
    root: Option<files::Root>,
    #[serde(default)]
    proof: Option<journal::Proof>,
    #[serde(default)]
    remote: bool,
    bytes: String,
}
#[derive(Clone, Serialize, Deserialize)]
struct SavedPlan {
    version: u32,
    plan: MusicTaggingPlan,
    items: Vec<SavedItem>,
    cover: Option<Cover>,
}

fn hash<T: Serialize>(value: &T) -> Result<String> {
    Ok(hex::encode(Sha256::digest(serde_json::to_vec(value)?)))
}
fn bytes_hash(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}
fn artifact(
    engine: &Engine,
    trusted: &TrustedMusicDestination,
    flag: &AtomicBool,
) -> Result<Artifact> {
    if let Some(artifact) = engine.db.get(ARTIFACTS, &trusted.record.id)? {
        return Ok(artifact);
    }
    let proof = journal::Proof::capture(Path::new(&trusted.record.path), flag)?;
    if proof.identity != trusted.identity || proof.digest != trusted.digest {
        return Err(failure("music_tagging_changed"));
    }
    Ok(Artifact {
        generation: trusted.record.id.clone(),
        proof,
    })
}

/// Verify the current library artifact without depending on the availability of
/// its original download source. A successful tag replacement has its own proof;
/// an untouched destination retains the immutable organization publication proof.
pub(crate) fn verify_current_destination(
    engine: &Engine,
    trusted: &TrustedMusicDestination,
    flag: &AtomicBool,
) -> Result<()> {
    files::check_root(&trusted.root)?;
    let path = Path::new(&trusted.record.path);
    checked_file(Path::new(&trusted.root.path), path)?;
    let current: Option<Artifact> = engine.db.get(ARTIFACTS, &trusted.record.id)?;
    if let Some(current) = current {
        current.proof.check(path, flag)?;
    } else if files::identity(path)? != trusted.identity
        || files::digest(path, flag)? != trusted.digest
    {
        return Err(failure("music_tagging_changed"));
    }
    files::check_root(&trusted.root)?;
    Ok(())
}
fn load(engine: &Engine, plan_id: &str) -> Result<SavedPlan> {
    let plan_id = super::id(plan_id)?;
    let saved: SavedPlan = engine
        .db
        .get(PLANS, &plan_id)?
        .ok_or_else(|| failure("music_tagging_not_found"))?;
    if saved.version != 1 || saved.items.len() != saved.plan.entries.len() {
        return Err(failure("music_tagging_state"));
    }
    Ok(saved)
}
fn save(engine: &Engine, saved: &mut SavedPlan) -> Result<()> {
    saved.plan.revision = id();
    saved.plan.updated_at = now();
    engine.db.put(PLANS, &saved.plan.id, saved)
}
fn cover(path: Option<String>, flag: &AtomicBool) -> Result<Option<Cover>> {
    let Some(path) = path else { return Ok(None) };
    let selected = Path::new(&path);
    if !selected.is_absolute() {
        return Err(failure("music_tagging_artwork"));
    }
    let parent = selected
        .parent()
        .ok_or_else(|| failure("music_tagging_artwork"))?;
    let root = files::root(&parent.to_string_lossy())?;
    let selected = checked_file(Path::new(&root.path), selected)?;
    let proof = journal::Proof::capture(&selected, flag)?;
    let length = fs::metadata(&selected)?.len();
    if length == 0 || length > 16 * 1024 * 1024 {
        return Err(failure("music_tagging_limit"));
    }
    let bytes = fs::read(&selected)?;
    validate_cover_image(&bytes)?;
    proof.check(&selected, flag)?;
    Ok(Some(Cover {
        path: selected.to_string_lossy().into_owned(),
        root: Some(root),
        proof: Some(proof),
        remote: false,
        bytes: base64::engine::general_purpose::STANDARD.encode(bytes),
    }))
}
fn validate_cover_image(bytes: &[u8]) -> Result<()> {
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| failure("music_tagging_artwork"))?;
    if !matches!(
        reader.format(),
        Some(image::ImageFormat::Jpeg | image::ImageFormat::Png)
    ) {
        return Err(failure("music_tagging_artwork"));
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    reader
        .decode()
        .map_err(|_| failure("music_tagging_artwork"))?;
    Ok(())
}
fn release_cover_url(base: &str, release_id: &str) -> Option<String> {
    uuid::Uuid::parse_str(release_id).ok()?;
    crate::providers::endpoint(base, &format!("release/{release_id}/front-500")).ok()
}
async fn release_cover(engine: &Engine, release_id: &str) -> Result<Cover> {
    let base = engine.settings()?.coverart_url;
    let url = release_cover_url(&base, release_id)
        .ok_or_else(|| failure("music_tagging_cover_release"))?;
    let bytes = engine
        .music_cover_cache
        .get_or_fetch(
            engine.cache_policy.generation(),
            (base.clone(), release_id.to_owned()),
            async move {
                let bytes = crate::providers::CoverArtArchive::new(&base)?
                    .release_front(release_id)
                    .await?;
                validate_cover_image(&bytes)?;
                Ok(std::sync::Arc::new(bytes))
            },
        )
        .await?;
    Ok(Cover {
        path: url,
        root: None,
        proof: None,
        remote: true,
        bytes: base64::engine::general_purpose::STANDARD.encode(bytes.as_slice()),
    })
}
fn cover_bytes(cover: &Option<Cover>) -> Result<Option<Vec<u8>>> {
    cover
        .as_ref()
        .map(|cover| {
            base64::engine::general_purpose::STANDARD
                .decode(&cover.bytes)
                .map_err(|_| failure("music_tagging_artwork"))
        })
        .transpose()
}
fn normalized(mut fields: BTreeMap<String, Vec<String>>) -> BTreeMap<String, Vec<String>> {
    for values in fields.values_mut() {
        values.sort();
        values.dedup();
    }
    fields
}

impl Engine {
    pub fn music_tagging_destinations(&self, page: u32) -> Result<MusicTaggingDestinationPage> {
        let page = super::page(page)?;
        let coverart_url = self.settings()?.coverart_url;
        let mut records: Vec<MusicOrganizationDestination> = self
            .db
            .list("music_organization_destinations")?
            .into_iter()
            .filter(|record: &MusicOrganizationDestination| {
                record.kind == MusicOrganizationKind::Audio
            })
            .collect();
        records.sort_by(|a, b| {
            b.organized_at
                .cmp(&a.organized_at)
                .then_with(|| b.id.cmp(&a.id))
        });
        let total = records.len() as u32;
        let start = ((page - 1) * PAGE_SIZE) as usize;
        let records: Vec<_> = records
            .into_iter()
            .skip(start)
            .take(PAGE_SIZE as usize)
            .collect();
        let items = records
            .into_iter()
            .map(|record| {
                let artifact: Option<Artifact> = self.db.get(ARTIFACTS, &record.id)?;
                let cover_url = release_cover_url(&coverart_url, &record.release_id);
                Ok(MusicTaggingDestination {
                    id: record.id.clone(),
                    file_id: record.file_id,
                    path: record.path,
                    release_id: record.release_id,
                    binding_revision: record.binding_revision,
                    generation: artifact.map(|a| a.generation).unwrap_or(record.id),
                    organized_at: record.organized_at,
                    cover_url,
                })
            })
            .collect::<Result<_>>()?;
        Ok(MusicTaggingDestinationPage {
            items,
            page,
            pages: total.div_ceil(PAGE_SIZE).max(1),
            total,
        })
    }
    pub fn music_tagging_plans(&self, page: u32) -> Result<MusicTaggingPage> {
        let page = super::page(page)?;
        let mut saved: Vec<SavedPlan> = self.db.list(PLANS)?;
        saved.sort_by(|a, b| {
            b.plan
                .created_at
                .cmp(&a.plan.created_at)
                .then_with(|| b.plan.id.cmp(&a.plan.id))
        });
        let total = saved.len() as u32;
        let start = ((page - 1) * PAGE_SIZE) as usize;
        let ids: Vec<_> = saved
            .into_iter()
            .skip(start)
            .take(PAGE_SIZE as usize)
            .map(|saved| saved.plan.id)
            .collect();
        let items = ids
            .iter()
            .map(|id| self.music_tagging_plan(id))
            .collect::<Result<_>>()?;
        Ok(MusicTaggingPage {
            items,
            page,
            pages: total.div_ceil(PAGE_SIZE).max(1),
            total,
        })
    }
    pub fn music_tagging_plan(&self, plan_id: &str) -> Result<MusicTaggingPlan> {
        let plan_id = super::id(plan_id)?;
        let saved: SavedPlan = self
            .db
            .get(PLANS, &plan_id)?
            .ok_or_else(|| failure("music_tagging_not_found"))?;
        let public = saved.plan.clone();
        if public.state != MusicTaggingState::Running {
            return Ok(public);
        }
        let mut saved = load(self, &plan_id)?;
        if saved.plan.state == MusicTaggingState::Running
            && !saved.plan.job.as_ref().is_some_and(|job| {
                lock(&self.cancellations).is_ok_and(|flags| flags.contains_key(&job.id))
            })
        {
            saved = self.db.write_once(|tx| {
                let mut current: SavedPlan = tx
                    .get(PLANS, &saved.plan.id)?
                    .ok_or_else(|| failure("music_tagging_not_found"))?;
                if current.plan.revision == saved.plan.revision
                    && current.plan.state == MusicTaggingState::Running
                {
                    current.plan.state = MusicTaggingState::ReviewRequired;
                    current.plan.revision = id();
                    current.plan.updated_at = now();
                    if let Some(job) = &current.plan.job {
                        current.plan.job = tx.get("jobs", &job.id)?;
                    }
                    write_document(tx, PLANS, &current.plan.id, &current)?;
                }
                Ok(current)
            })?;
        }
        Ok(saved.plan)
    }
    pub async fn preview_music_tagging(
        self: &Arc<Self>,
        destination_ids: Vec<String>,
        text_policy: MusicTagPolicy,
        cover_policy: MusicTagPolicy,
        cover_source: MusicTaggingCoverSource,
        cover_path: Option<String>,
    ) -> Result<MusicTaggingPlan> {
        self.preview_music_tagging_with_cancel(
            destination_ids,
            text_policy,
            cover_policy,
            cover_source,
            cover_path,
            Arc::new(AtomicBool::new(false)),
        )
        .await
    }

    pub(crate) async fn preview_music_tagging_with_cancel(
        self: &Arc<Self>,
        destination_ids: Vec<String>,
        text_policy: MusicTagPolicy,
        cover_policy: MusicTagPolicy,
        cover_source: MusicTaggingCoverSource,
        cover_path: Option<String>,
        flag: Arc<AtomicBool>,
    ) -> Result<MusicTaggingPlan> {
        files::cancelled(&flag)?;
        if destination_ids.is_empty()
            || destination_ids.len() > 20
            || destination_ids.iter().collect::<HashSet<_>>().len() != destination_ids.len()
        {
            return Err(failure("music_tagging_selection"));
        }
        let remote_cover = if cover_policy != MusicTagPolicy::Skip
            && cover_source == MusicTaggingCoverSource::Release
        {
            let mut releases = HashSet::new();
            for destination_id in &destination_ids {
                let record: MusicOrganizationDestination = self
                    .db
                    .get("music_organization_destinations", destination_id)?
                    .ok_or_else(|| failure("music_tagging_not_found"))?;
                releases.insert(record.release_id);
            }
            if releases.len() != 1 {
                return Err(failure("music_tagging_cover_release"));
            }
            let release_id = releases.into_iter().next().expect("one release");
            let lookup = release_cover(self, &release_id);
            tokio::pin!(lookup);
            Some(tokio::select! {
                _ = crate::subscriptions::progress::cancellation(&flag) => {
                    return Err(failure("cancelled"));
                }
                result = &mut lookup => result?,
            })
        } else {
            None
        };
        files::cancelled(&flag)?;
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
        let engine = self.clone();
        tokio::task::spawn_blocking(move || {
            let (_music, _organization) = (music, organization);
            files::cancelled(&flag)?;
            let cover = if cover_policy == MusicTagPolicy::Skip {
                None
            } else if cover_source == MusicTaggingCoverSource::Release {
                remote_cover
            } else {
                cover(cover_path, &flag)?
            };
            let bytes = cover_bytes(&cover)?;
            let mut entries = Vec::new();
            let mut items = Vec::new();
            for destination_id in destination_ids {
                files::cancelled(&flag)?;
                let mut trusted = organization::trusted_destination(&engine, &destination_id)?;
                files::check_root(&trusted.root)?;
                let destination = Path::new(&trusted.record.path);
                checked_file(Path::new(&trusted.root.path), destination)?;
                let current = organization_source(&engine, &trusted.record.file_id)?;
                let old = &trusted.source.binding.candidate;
                let new = &current.binding.candidate;
                if trusted.source.root != current.root
                    || trusted.source.file.path != current.file.path
                    || old.album.id != new.album.id
                    || old.release.id != new.release.id
                    || old.track.id != new.track.id
                    || old.track.recording_id != new.track.recording_id
                {
                    return Err(failure("music_tagging_changed"));
                }
                trusted.source = current;
                let source = journal::Proof::capture(Path::new(&trusted.source.file.path), &flag)?;
                let artifact = artifact(&engine, &trusted, &flag)?;
                artifact.proof.check(destination, &flag)?;
                let expected = fields::expected(&trusted.source.binding)?;
                let payload = payload::signature(destination, &flag)?;
                let mut native = native::Native::read(destination, &flag)?;
                let changes = fields::changes(&native.fields(), &expected, text_policy);
                let pictures = native.pictures();
                let cover_changed = bytes.as_ref().is_some_and(|_| {
                    cover_policy == MusicTagPolicy::Overwrite
                        || (cover_policy == MusicTagPolicy::MissingOnly && pictures.is_empty())
                }) && !bytes
                    .as_ref()
                    .is_some_and(|bytes| pictures.len() == 1 && pictures[0].data() == bytes);
                let preserved = hash(&native.preserved(&changes, cover_changed))?;
                let raw_preserved =
                    payload::untouched_mp4(destination, &changes, cover_changed, &flag)?;
                native.apply(
                    &changes,
                    &expected,
                    bytes.as_deref().filter(|_| cover_changed),
                )?;
                let after = normalized(native.fields());
                let mut warnings = vec!["selected_destinations_only".into()];
                if trusted.source.binding.candidate.track.metadata.is_none() {
                    warnings.push("unknown_recording_facts_preserved".into());
                }
                if cover_policy != MusicTagPolicy::Skip && cover.is_none() {
                    warnings.push("cover_not_provided".into());
                }
                let requires_write = !changes.is_empty() || cover_changed;
                entries.push(MusicTaggingEntry {
                    id: id(),
                    destination_id: trusted.record.id.clone(),
                    path: trusted.record.path.clone(),
                    generation: artifact.generation.clone(),
                    binding: trusted.source.binding.clone(),
                    changes,
                    cover: MusicTagCoverChange {
                        before_count: pictures.len() as u32,
                        after_count: if cover_changed {
                            1
                        } else {
                            pictures.len() as u32
                        },
                        digest: bytes.as_ref().map(|b| bytes_hash(b)),
                        replaces_all: cover_changed && !pictures.is_empty(),
                    },
                    requires_write,
                    state: MusicTaggingEntryState::Planned,
                    error_code: None,
                    warnings,
                });
                items.push(SavedItem {
                    trusted,
                    source,
                    artifact,
                    expected,
                    after,
                    preserved,
                    raw_preserved,
                    payload,
                    cover_changed,
                    replacement: None,
                });
            }
            let stamp = now();
            let plan = MusicTaggingPlan {
                id: id(),
                revision: id(),
                created_at: stamp.clone(),
                updated_at: stamp,
                text_policy,
                cover_policy,
                cover_source,
                cover_path: cover
                    .as_ref()
                    .filter(|cover| !cover.remote)
                    .map(|cover| cover.path.clone()),
                cover_url: cover
                    .as_ref()
                    .filter(|cover| cover.remote)
                    .map(|cover| cover.path.clone()),
                entries,
                warnings: vec![
                    "writer_limits".into(),
                    "verified_original_backups_retained".into(),
                    if cover_source == MusicTaggingCoverSource::Release {
                        "release_cover_archive".into()
                    } else {
                        "local_cover_only".into()
                    },
                ],
                state: MusicTaggingState::Preview,
                can_execute: true,
                job: None,
            };
            // Preview publication observes the same cancellation boundary as
            // child jobs, so a cancelled parent cannot save a new review.
            let _flags = lock(&engine.cancellations)?;
            files::cancelled(&flag)?;
            engine.db.put(
                PLANS,
                &plan.id,
                &SavedPlan {
                    version: 1,
                    plan: plan.clone(),
                    items,
                    cover,
                },
            )?;
            Ok(plan)
        })
        .await
        .map_err(|_| failure("internal"))?
    }
    pub fn discard_music_tagging(
        &self,
        plan_id: &str,
        revision: &str,
        confirmed: bool,
    ) -> Result<()> {
        if !confirmed {
            return Err(failure("music_tagging_confirmation"));
        }
        let _music = self
            .music_scan_gate
            .try_acquire()
            .map_err(|_| failure("busy"))?;
        let _organization = self
            .organization_gate
            .try_acquire()
            .map_err(|_| failure("busy"))?;
        let mut saved = load(self, plan_id)?;
        if saved.plan.revision != revision
            || matches!(
                saved.plan.state,
                MusicTaggingState::Running
                    | MusicTaggingState::Completed
                    | MusicTaggingState::Discarded
            )
        {
            return Err(failure("music_tagging_state"));
        }
        let flag = AtomicBool::new(false);
        // Rollback only verified, uncommitted replacements. It deliberately does
        // not depend on a still-current catalog binding or local cover file.
        for (index, item) in saved.items.iter().enumerate() {
            if let Some(replacement) = &item.replacement {
                if replacement.phase != journal::Phase::Committed {
                    self.check_tagging_rollback(&saved, index, &flag)?;
                }
            }
        }
        for index in 0..saved.items.len() {
            if let Some(mut replacement) = saved.items[index].replacement.clone() {
                if replacement.phase != journal::Phase::Committed {
                    self.check_tagging_rollback(&saved, index, &flag)?;
                    if replacement.backup().exists() {
                        let destination = Path::new(&saved.items[index].trusted.record.path);
                        if destination.exists() {
                            replacement
                                .new
                                .as_ref()
                                .ok_or_else(|| failure("music_tagging_journal"))?
                                .check(destination, &flag)?;
                            if replacement.payload().exists() {
                                return Err(failure("music_tagging_journal"));
                            }
                            files::publish_noclobber(destination, &replacement.payload())?;
                        }
                        files::publish_noclobber(&replacement.backup(), destination)?;
                        replacement.old.check(destination, &flag)?;
                    }
                    replacement.phase = journal::Phase::Staged;
                    saved.items[index].replacement = Some(replacement.clone());
                    save(self, &mut saved)?;
                    replacement.discard()?;
                    saved.items[index].replacement = None;
                    save(self, &mut saved)?;
                }
            }
        }
        saved.plan.state = MusicTaggingState::Discarded;
        saved.plan.can_execute = false;
        save(self, &mut saved)
    }

    fn check_tagging_rollback(
        &self,
        saved: &SavedPlan,
        index: usize,
        flag: &AtomicBool,
    ) -> Result<()> {
        let item = &saved.items[index];
        files::check_root(&item.trusted.root)?;
        let destination = Path::new(&item.trusted.record.path);
        checked_directory(
            Path::new(&item.trusted.root.path),
            destination.parent().ok_or_else(|| failure("unsafe_path"))?,
        )?;
        let current: Option<Artifact> = self.db.get(ARTIFACTS, &item.trusted.record.id)?;
        if current
            .map(|a| a.generation)
            .unwrap_or_else(|| item.trusted.record.id.clone())
            != item.artifact.generation
        {
            return Err(failure("music_tagging_changed"));
        }
        let replacement = item
            .replacement
            .as_ref()
            .ok_or_else(|| failure("music_tagging_journal"))?;
        if !Path::new(&replacement.directory).exists()
            && replacement.phase != journal::Phase::Committed
        {
            return item.artifact.proof.check(destination, flag);
        }
        replacement.owned()?;
        if replacement.backup().exists() {
            replacement.old.check(&replacement.backup(), flag)?;
        }
        if destination.exists() {
            if replacement.old.check(destination, flag).is_ok() && !replacement.backup().exists() {
                return Ok(());
            }
            replacement
                .new
                .as_ref()
                .ok_or_else(|| failure("music_tagging_journal"))?
                .check(destination, flag)?;
            if !replacement.backup().exists() || replacement.payload().exists() {
                return Err(failure("music_tagging_journal"));
            }
        } else if !replacement.backup().exists() {
            return Err(failure("music_tagging_journal"));
        }
        Ok(())
    }
    pub async fn execute_music_tagging(
        self: &Arc<Self>,
        plan_id: &str,
        revision: &str,
        confirmed: bool,
    ) -> Result<Job> {
        self.execute_music_tagging_with_cancel(
            plan_id,
            revision,
            confirmed,
            Arc::new(AtomicBool::new(false)),
        )
        .await
    }

    pub(crate) async fn execute_music_tagging_with_cancel(
        self: &Arc<Self>,
        plan_id: &str,
        revision: &str,
        confirmed: bool,
        flag: Arc<AtomicBool>,
    ) -> Result<Job> {
        if !confirmed {
            return Err(failure("music_tagging_confirmation"));
        }
        files::cancelled(&flag)?;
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
        if saved.plan.revision != revision
            || !saved.plan.can_execute
            || matches!(
                saved.plan.state,
                MusicTaggingState::Completed | MusicTaggingState::Discarded
            )
        {
            return Err(failure("music_tagging_state"));
        }
        if saved.plan.state == MusicTaggingState::Running
            && saved
                .plan
                .job
                .as_ref()
                .is_some_and(|j| lock(&self.cancellations).is_ok_and(|f| f.contains_key(&j.id)))
        {
            return Err(failure("busy"));
        }
        let job = Job {
            id: id(),
            kind: "music_tagging".into(),
            title: "Music metadata".into(),
            state: "running".into(),
            detail: String::new(),
            localized_detail: None,
            created_at: now(),
            subscription_search: None,
        };
        lock(&self.cancellations)?.insert(job.id.clone(), flag.clone());
        saved.plan.state = MusicTaggingState::Running;
        saved.plan.job = Some(job.clone());
        saved.plan.revision = id();
        saved.plan.updated_at = now();
        let started = (|| -> Result<()> {
            files::cancelled(&flag)?;
            self.db.write_once(|tx| {
                files::cancelled(&flag)?;
                write_document(tx, PLANS, &saved.plan.id, &saved)?;
                write_document(tx, "jobs", &job.id, &job)
            })
        })();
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
                worker.tag_music_files(saved, &flag)
            })
            .await
            .map_err(|_| failure("internal"))
            .and_then(|v| v);
            if let Ok(finished) = engine.finish(active.clone(), &result) {
                if let Ok(mut saved) = load(&engine, &plan_id) {
                    saved.plan.job = Some(finished);
                    saved.plan.state = match &result {
                        Ok(()) => MusicTaggingState::Completed,
                        Err(e) if e.code == "cancelled" => MusicTaggingState::Cancelled,
                        Err(_) => MusicTaggingState::Failed,
                    };
                    if result.is_ok() {
                        saved.plan.can_execute = false;
                    }
                    if let Err(error) = save(&engine, &mut saved) {
                        tracing::error!(code=%error.code,"Could not finish music metadata review");
                    }
                }
            }
            if let Ok(mut flags) = lock(&engine.cancellations) {
                flags.remove(&active.id);
            }
            engine.emit("music_tagging", "Music metadata writing finished");
        });
        self.emit("music_tagging", "Music metadata writing started");
        Ok(job)
    }

    fn check_tagging_item(&self, saved: &SavedPlan, index: usize, flag: &AtomicBool) -> Result<()> {
        let item = &saved.items[index];
        files::check_root(&item.trusted.root)?;
        check_organization_source(self, &item.trusted.source)?;
        item.source
            .check(Path::new(&item.trusted.source.file.path), flag)?;
        let destination = Path::new(&item.trusted.record.path);
        checked_directory(
            Path::new(&item.trusted.root.path),
            destination.parent().ok_or_else(|| failure("unsafe_path"))?,
        )?;
        let current: Option<Artifact> = self.db.get(ARTIFACTS, &item.trusted.record.id)?;
        let generation = current
            .as_ref()
            .map(|a| a.generation.as_str())
            .unwrap_or(&item.trusted.record.id);
        if saved.plan.entries[index].state == MusicTaggingEntryState::Completed {
            let current = current.ok_or_else(|| failure("music_tagging_changed"))?;
            current.proof.check(destination, flag)?;
            if current.generation != saved.plan.entries[index].generation {
                return Err(failure("music_tagging_changed"));
            }
            return Ok(());
        }
        if generation != item.artifact.generation {
            return Err(failure("music_tagging_changed"));
        }
        if let Some(replacement) = &item.replacement {
            if !matches!(
                replacement.phase,
                journal::Phase::Intent | journal::Phase::Staged
            ) {
                replacement.owned()?;
                if replacement.backup().exists() {
                    replacement.old.check(&replacement.backup(), flag)?;
                }
                if destination.exists() {
                    if replacement
                        .new
                        .as_ref()
                        .is_some_and(|proof| proof.check(destination, flag).is_ok())
                    {
                        return Ok(());
                    }
                    return replacement.old.check(destination, flag);
                }
                if replacement.backup().exists() {
                    return Ok(());
                }
                return Err(failure("music_tagging_journal"));
            }
        }
        checked_file(Path::new(&item.trusted.root.path), destination)?;
        item.artifact.proof.check(destination, flag)
    }
    fn tag_music_files(&self, mut saved: SavedPlan, flag: &AtomicBool) -> Result<()> {
        files::cancelled(flag)?;
        if let Some(cover) = &saved.cover {
            if !cover.remote {
                let root = cover
                    .root
                    .as_ref()
                    .ok_or_else(|| failure("music_tagging_artwork"))?;
                let proof = cover
                    .proof
                    .as_ref()
                    .ok_or_else(|| failure("music_tagging_artwork"))?;
                files::check_root(root)?;
                checked_file(Path::new(&root.path), Path::new(&cover.path))?;
                proof.check(Path::new(&cover.path), flag)?;
            }
        }
        let cover = cover_bytes(&saved.cover)?;
        for index in 0..saved.items.len() {
            self.check_tagging_item(&saved, index, flag)?;
        }
        for index in 0..saved.items.len() {
            files::cancelled(flag)?;
            crate::music::processing::check_parent(self, flag)?;
            if matches!(
                saved.plan.entries[index].state,
                MusicTaggingEntryState::Completed | MusicTaggingEntryState::Noop
            ) {
                continue;
            }
            let outcome = self.write_tagging_item(&mut saved, index, cover.as_deref(), flag);
            if let Err(error) = outcome {
                let error = if flag.load(std::sync::atomic::Ordering::Relaxed) {
                    failure("cancelled")
                } else {
                    error
                };
                saved.plan.entries[index].state = MusicTaggingEntryState::Failed;
                saved.plan.entries[index].error_code = Some(error.code.clone());
                let _ = save(self, &mut saved);
                return Err(error);
            }
        }
        Ok(())
    }
    fn write_tagging_item(
        &self,
        saved: &mut SavedPlan,
        index: usize,
        cover: Option<&[u8]>,
        flag: &AtomicBool,
    ) -> Result<()> {
        self.check_tagging_item(saved, index, flag)?;
        if !saved.plan.entries[index].requires_write {
            saved.plan.entries[index].state = MusicTaggingEntryState::Noop;
            return save(self, saved);
        }
        let destination = Path::new(&saved.items[index].trusted.record.path).to_path_buf();
        let mut replacement =
            saved.items[index]
                .replacement
                .clone()
                .unwrap_or(journal::Replacement::new(
                    &destination,
                    &saved.plan.entries[index].id,
                    saved.items[index].artifact.proof.clone(),
                )?);
        if matches!(
            replacement.phase,
            journal::Phase::Intent | journal::Phase::Staged
        ) {
            // Persist exclusive directory ownership before its first filesystem effect.
            saved.items[index].replacement = Some(replacement.clone());
            save(self, saved)?;
            let staged_identity = replacement.prepare(&destination, flag)?;
            let item = &saved.items[index];
            let entry = &saved.plan.entries[index];
            let mut native = native::Native::read(&replacement.payload(), flag)?;
            if hash(&native.preserved(&entry.changes, item.cover_changed))? != item.preserved {
                return Err(failure("music_tagging_changed"));
            }
            native.apply(
                &entry.changes,
                &item.expected,
                cover.filter(|_| item.cover_changed),
            )?;
            if staged_identity == saved.items[index].source.identity
                || staged_identity == replacement.old.identity
            {
                return Err(failure("music_tagging_journal"));
            }
            native.save(
                &replacement.payload(),
                flag,
                &staged_identity,
                &saved.items[index].source.identity,
                &entry.changes,
                item.cover_changed,
            )?;
            if matches!(native, native::Native::Mp4(_)) {
                mp4::repair(
                    &destination,
                    &replacement.payload(),
                    flag,
                    &staged_identity,
                    &saved.items[index].source.identity,
                )?;
            }
            let output = native::Native::read(&replacement.payload(), flag)?;
            if normalized(output.fields()) != item.after
                || hash(&output.preserved(&entry.changes, item.cover_changed))? != item.preserved
                || payload::signature(&replacement.payload(), flag)? != item.payload
                || payload::untouched_mp4(
                    &replacement.payload(),
                    &entry.changes,
                    item.cover_changed,
                    flag,
                )? != item.raw_preserved
            {
                return Err(failure("music_tagging_preservation"));
            }
            if item.cover_changed && output.pictures().first().map(|p| p.data()) != cover {
                return Err(failure("music_tagging_preservation"));
            }
            replacement.new = Some(journal::Proof::capture(&replacement.payload(), flag)?);
            replacement.phase = journal::Phase::Staged;
            saved.items[index].replacement = Some(replacement.clone());
            saved.plan.entries[index].state = MusicTaggingEntryState::Staged;
            save(self, saved)?;
            self.check_tagging_item(saved, index, flag)?;
            replacement.phase = journal::Phase::BackupIntent;
            saved.items[index].replacement = Some(replacement.clone());
            saved.plan.entries[index].state = MusicTaggingEntryState::Replacing;
            save(self, saved)?;
        }
        self.publish_tagging_item(saved, index, replacement, &destination, flag)
    }
    fn publish_tagging_item(
        &self,
        saved: &mut SavedPlan,
        index: usize,
        mut replacement: journal::Replacement,
        destination: &Path,
        flag: &AtomicBool,
    ) -> Result<()> {
        crate::music::processing::check_parent(self, flag)?;
        replacement.owned()?;
        let new = replacement
            .new
            .clone()
            .ok_or_else(|| failure("music_tagging_journal"))?;
        if !replacement.backup().exists() {
            self.check_tagging_item(saved, index, flag)?;
            replacement.old.check(destination, flag)?;
            self.db.write_once(|tx| {
                check_organization_revision(tx, &saved.items[index].trusted.source)?;
                files::cancelled(flag)?;
                replacement.old.check(destination, flag)?;
                files::publish_noclobber(destination, &replacement.backup())?;
                Ok(())
            })?;
        }
        replacement.old.check(&replacement.backup(), flag)?;
        replacement.phase = journal::Phase::BackedUp;
        saved.items[index].replacement = Some(replacement.clone());
        save(self, saved)?;
        if !destination.exists() {
            new.check(&replacement.payload(), flag)?;
            replacement.phase = journal::Phase::PublishIntent;
            saved.items[index].replacement = Some(replacement.clone());
            save(self, saved)?;
            self.check_tagging_item(saved, index, flag)?;
            self.db.write_once(|tx| {
                check_organization_revision(tx, &saved.items[index].trusted.source)?;
                files::cancelled(flag)?;
                files::publish_noclobber(&replacement.payload(), destination)?;
                Ok(())
            })?;
        }
        new.check(destination, flag)?;
        saved.items[index].source.check(
            Path::new(&saved.items[index].trusted.source.file.path),
            flag,
        )?;
        replacement.phase = journal::Phase::Published;
        saved.items[index].replacement = Some(replacement.clone());
        save(self, saved)?;
        self.db.write_once(|tx| {
            check_organization_revision(tx, &saved.items[index].trusted.source)?;
            let current: Option<Artifact> =
                tx.get(ARTIFACTS, &saved.items[index].trusted.record.id)?;
            if current
                .map(|a| a.generation)
                .unwrap_or_else(|| saved.items[index].trusted.record.id.clone())
                != saved.items[index].artifact.generation
            {
                return Err(failure("music_tagging_changed"));
            }
            new.check(destination, flag)?;
            let generation = id();
            let artifact = Artifact {
                generation: generation.clone(),
                proof: new,
            };
            replacement.phase = journal::Phase::Committed;
            saved.items[index].replacement = Some(replacement);
            saved.plan.entries[index].state = MusicTaggingEntryState::Completed;
            saved.plan.entries[index].generation = generation;
            saved.plan.entries[index].error_code = None;
            saved.plan.revision = id();
            saved.plan.updated_at = now();
            write_document(
                tx,
                ARTIFACTS,
                &saved.items[index].trusted.record.id,
                &artifact,
            )?;
            write_document(tx, PLANS, &saved.plan.id, saved)
        })?;
        self.emit("music_tagging", "Music metadata destination completed");
        Ok(())
    }
}
