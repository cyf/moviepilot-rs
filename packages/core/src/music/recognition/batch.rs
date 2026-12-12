//! Automatic identification of an explicitly selected ordinary album scope.
//! Network work never holds the scan gate; all bindings and the outcome commit together.
use super::*;
use crate::{
    models::{Job, LocalizedMessage},
    music::organization::journal,
    providers::musicbrainz::BatchCatalogQuery,
    service::lock,
};
use std::{
    collections::BTreeSet,
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
};

const RUNS: &str = "music_batch_recognition_runs";
const STATE: &str = "music_batch_recognition_state";
const PAGE_SIZE: u32 = 10;

#[derive(Clone, Serialize, Deserialize)]
struct SourceProof {
    file_id: String,
    identity: journal::FileIdentity,
}

#[derive(Clone, Serialize, Deserialize)]
struct SavedRun {
    version: u32,
    run: MusicBatchRecognitionRun,
    snapshots: Vec<Snapshot>,
    roots: Vec<journal::Root>,
    cue_directories: Vec<String>,
    sources: Vec<SourceProof>,
    #[serde(default)]
    target: Option<crate::music::acquisition::MusicAcquisitionTarget>,
}

fn cancelled(flag: &AtomicBool) -> Result<()> {
    if flag.load(Ordering::Relaxed) {
        Err(failure("cancelled"))
    } else {
        Ok(())
    }
}

fn ordinary(file: &MusicLibraryFile) -> bool {
    file.availability == LibraryAvailability::Present
        && matches!(
            file.evidence.status,
            AudioReadStatus::Read | AudioReadStatus::Partial
        )
        && file.evidence.properties.is_some()
        && !file.evidence.warnings.iter().any(|warning| {
            blocks_automatic_music(&file.evidence, warning.code)
                || matches!(
                    warning.code,
                    AudioWarningCode::TagLimit
                        | AudioWarningCode::ProbeLimit
                        | AudioWarningCode::ProbeTimeout
                )
        })
}

pub(in crate::music) fn album_directory(path: &Path, inventory_root: &Path) -> Result<PathBuf> {
    let parent = path.parent().ok_or_else(|| failure("music_batch_scope"))?;
    static DISC: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)^\s*(?:cd|disc|disk)\s*(?:0?[1-9]|[1-9][0-9])\s*$")
            .expect("valid disc directory pattern")
    });
    Ok(
        if parent
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| DISC.is_match(name))
        {
            parent
                .parent()
                .filter(|root| root.starts_with(inventory_root))
                .unwrap_or(parent)
                .to_path_buf()
        } else {
            parent.to_path_buf()
        },
    )
}

fn verify_cues(snapshots: &[Snapshot], directory: &Path, flag: &AtomicBool) -> Result<()> {
    let scope = snapshots
        .iter()
        .filter(|snapshot| Path::new(&snapshot.file.path).parent() == Some(directory))
        .filter_map(|snapshot| snapshot.file.evidence.cue.as_ref());
    verify_album_cues(Path::new(&snapshots[0].root), directory, scope, flag)
}

pub(in crate::music) fn image_cue(file: &MusicLibraryFile) -> Option<&AudioCue> {
    let cue = file.evidence.cue.as_ref()?;
    let filename = Path::new(&file.path).file_name()?.to_str()?;
    (cue.kind == AudioCueKind::Image
        && cue.files.len() == 1
        && cue.files[0].name == filename
        && (2..=100).contains(&cue.tracks.len())
        && file.evidence.properties.is_some()
        && !file.evidence.warnings.iter().any(|warning| {
            warning.code != AudioWarningCode::CueLogicalTracks
                && (warning.code.blocks_automatic_music()
                    || matches!(
                        warning.code,
                        AudioWarningCode::TagLimit
                            | AudioWarningCode::ProbeLimit
                            | AudioWarningCode::ProbeTimeout
                    ))
        }))
    .then_some(cue)
}

fn image_tracks(file: &MusicLibraryFile, cue: &AudioCue) -> Vec<MusicLibraryFile> {
    cue.tracks
        .iter()
        .map(|track| {
            let mut track_file = file.clone();
            let evidence = &mut track_file.evidence;
            let start = f64::from(track.start_frames) * 1000.0 / 75.0;
            if let Some(properties) = &mut evidence.properties {
                properties.duration_ms = track
                    .duration_frames
                    .map(|frames| f64::from(frames) * 1000.0 / 75.0)
                    .or(properties.duration_ms.map(|duration| duration - start))
                    .filter(|duration| *duration > 0.0);
            }
            evidence.cue = None;
            evidence.track.numbers = vec![track.number];
            evidence.track.totals = vec![cue.tracks.len() as u32];
            evidence.identity.recording_ids.clear();
            evidence.identity.release_track_ids.clear();
            evidence
                .warnings
                .retain(|warning| warning.code != AudioWarningCode::CueLogicalTracks);
            evidence.tags.retain(|tag| {
                matches!(
                    tag.key,
                    AudioTagKey::Album
                        | AudioTagKey::AlbumArtists
                        | AudioTagKey::Date
                        | AudioTagKey::OriginalDate
                        | AudioTagKey::ReleaseType
                )
            });
            for (key, value) in [
                (AudioTagKey::Title, Some(track.title.as_str())),
                (
                    AudioTagKey::Artists,
                    track.performer.as_deref().or(cue.performer.as_deref()),
                ),
                (AudioTagKey::Isrc, track.isrc.as_deref()),
                (AudioTagKey::Album, cue.title.as_deref()),
                (AudioTagKey::AlbumArtists, cue.performer.as_deref()),
            ] {
                if let Some(value) = value.filter(|value| !value.is_empty()) {
                    evidence.tags.retain(|tag| tag.key != key);
                    evidence.tags.push(AudioTag {
                        key,
                        values: vec![value.to_owned()],
                        source: AudioEvidenceSource::Cue,
                        tag_type: "cue".into(),
                    });
                }
            }
            track_file
        })
        .collect()
}

fn image_bindings(
    tx: &mut crate::db::WriteTxn,
    captured: &Snapshot,
    cue: &AudioCue,
    details: &MusicAlbumDetails,
    positions: &[usize],
    simplify: bool,
) -> Result<Option<(MusicFileBinding, bool)>> {
    if positions.len() != cue.tracks.len()
        || details
            .selected_release
            .as_ref()
            .and_then(|release| release.track_count)
            != Some(positions.len() as u32)
    {
        return Ok(None);
    }
    let previous = cue_bindings(tx, &captured.file.id)?;
    let mut bindings = Vec::new();
    for (track, position) in cue.tracks.iter().zip(positions) {
        let remote = details
            .tracks
            .get(*position)
            .ok_or_else(|| failure("music_response"))?;
        let mut selected = candidate(&captured.file, details, &remote.id)?;
        selected.source = MusicRecognitionSource::Automatic;
        selected.reason = MusicRecognitionReason::AlbumAlignment;
        if let Some(old) = previous
            .iter()
            .find(|old| old.binding.cue_track_number == track.number)
        {
            if cue_binding_stale(captured, old)
                || !same_selection(&old.binding.candidate, &selected)
            {
                return Ok(None);
            }
            bindings.push((old.binding.clone(), true));
            continue;
        }
        let diagnostics = diagnostics::compare_cue(
            &captured.file,
            track,
            track.performer.as_deref().or(cue.performer.as_deref()),
            &selected,
            details.tracks_complete,
        );
        if simplify {
            super::simplify_candidate(&mut selected);
        }
        bindings.push((
            MusicCueTrackBinding {
                id: id(),
                revision: id(),
                file_id: captured.file.id.clone(),
                cue_track_number: track.number,
                source_signature: captured.file.signature.clone(),
                selected_at: now(),
                candidate: selected,
                diagnostics,
                correction: false,
            },
            false,
        ));
    }
    if previous.iter().any(|old| {
        !bindings
            .iter()
            .any(|(current, _)| current.cue_track_number == old.binding.cue_track_number)
    }) {
        return Ok(None);
    }
    for (binding, reused) in &bindings {
        if !reused {
            store_cue_binding(tx, captured, binding)?;
        }
    }
    let reused = bindings.iter().all(|(_, reused)| *reused);
    Ok(bindings.into_iter().next().map(|(binding, _)| {
        (
            MusicFileBinding {
                id: binding.id,
                revision: binding.revision,
                file_id: binding.file_id,
                source_signature: binding.source_signature,
                selected_at: binding.selected_at,
                candidate: binding.candidate,
                diagnostics: binding.diagnostics,
                correction: binding.correction,
                previous_binding_id: None,
                cue_track_number: Some(binding.cue_track_number),
            },
            reused,
        )
    }))
}

fn current_run(
    db: &crate::db::Database,
    snapshot: &fjall::Snapshot,
    saved: &SavedRun,
) -> Result<MusicBatchRecognitionRun> {
    if saved.version != 1 {
        return Err(failure("music_library_version"));
    }
    let mut run = saved.run.clone();
    run.job = db
        .get_at(snapshot, "jobs", &run.id)?
        .ok_or_else(|| failure("music_batch_changed"))?;
    // Database recovery terminates jobs before any UI can observe this record.
    // Never revive candidates or replay an automatic application after restart.
    if run.status == MusicBatchRecognitionStatus::Running
        && !["running", "queued"].contains(&run.job.state.as_str())
    {
        run.status = match run.job.state.as_str() {
            "cancelled" => MusicBatchRecognitionStatus::Cancelled,
            "interrupted" => MusicBatchRecognitionStatus::Interrupted,
            _ => MusicBatchRecognitionStatus::Failed,
        };
        run.error_code = Some(
            match run.status {
                MusicBatchRecognitionStatus::Interrupted => "music_batch_interrupted",
                MusicBatchRecognitionStatus::Cancelled => "cancelled",
                _ => "music_batch_changed",
            }
            .into(),
        );
        for file in &mut run.files {
            file.status = MusicBatchFileStatus::Unresolved;
        }
    }
    Ok(run)
}

impl Engine {
    pub fn music_batch_recognition(&self, run_id: &str) -> Result<MusicBatchRecognitionRun> {
        let run_id = super::super::id(run_id)?;
        let snapshot = self.db.read_tx();
        let saved: SavedRun = self
            .db
            .get_at(&snapshot, RUNS, &run_id)?
            .ok_or_else(|| failure("music_batch_changed"))?;
        current_run(&self.db, &snapshot, &saved)
    }

    pub fn music_batch_recognitions(&self, page: u32) -> Result<MusicBatchRecognitionPage> {
        let page = super::super::page(page)?;
        let snapshot = self.db.read_tx();
        let mut runs: Vec<SavedRun> = self.db.list_at(&snapshot, RUNS)?;
        runs.sort_by(|a, b| {
            b.run
                .job
                .created_at
                .cmp(&a.run.job.created_at)
                .then_with(|| b.run.id.cmp(&a.run.id))
        });
        let total = runs.len() as u32;
        let start = ((page - 1) * PAGE_SIZE) as usize;
        let items = runs
            .into_iter()
            .skip(start)
            .take(PAGE_SIZE as usize)
            .map(|saved| current_run(&self.db, &snapshot, &saved))
            .collect::<Result<Vec<_>>>()?;
        Ok(MusicBatchRecognitionPage {
            items,
            page,
            pages: total.div_ceil(PAGE_SIZE).max(1),
            total,
        })
    }

    pub async fn recognize_music_batch(
        self: &Arc<Self>,
        file_ids: Vec<String>,
    ) -> Result<MusicBatchRecognitionRun> {
        self.start_music_batch(file_ids, None, Arc::new(AtomicBool::new(false)))
            .await
    }

    pub(crate) async fn recognize_music_batch_for_target_with_cancel(
        self: &Arc<Self>,
        file_ids: Vec<String>,
        target: crate::music::acquisition::MusicAcquisitionTarget,
        flag: Arc<AtomicBool>,
    ) -> Result<MusicBatchRecognitionRun> {
        cancelled(&flag)?;
        let current = crate::music::acquisition::load_target(self, &target.id)?;
        if serde_json::to_value(&current)? != serde_json::to_value(&target)?
            || !target.tracks_complete
            || target
                .release
                .track_count
                .is_none_or(|count| count == 0 || count as usize != target.tracks.len())
        {
            return Err(failure("music_processing_identity"));
        }
        self.start_music_batch(file_ids, Some(target), flag).await
    }

    async fn start_music_batch(
        self: &Arc<Self>,
        file_ids: Vec<String>,
        target: Option<crate::music::acquisition::MusicAcquisitionTarget>,
        flag: Arc<AtomicBool>,
    ) -> Result<MusicBatchRecognitionRun> {
        cancelled(&flag)?;
        if file_ids.is_empty()
            || file_ids.len() > 100
            || file_ids.iter().collect::<HashSet<_>>().len() != file_ids.len()
        {
            return Err(failure("music_batch_selection"));
        }
        // Once polled, initiation must outlive its caller: a blocking capture can
        // commit a durable job even after the requesting future is dropped.
        let initiator = self.clone();
        tokio::spawn(async move {
            let engine = initiator.clone();
            let capture_flag = flag.clone();
            let saved = tokio::task::spawn_blocking(move || engine.capture_music_batch(file_ids, target, &capture_flag))
                .await
                .map_err(|_| failure("internal"))??;
            let initial = saved.run.clone();
            lock(&initiator.cancellations)?.insert(initial.id.clone(), flag.clone());
            let engine = initiator.clone();
            tokio::spawn(async move {
                let worker = engine.clone();
                let worker_saved = saved.clone();
                let worker_flag = flag.clone();
                let result = tokio::spawn(async move {
                    worker.identify_music_batch(worker_saved, worker_flag).await
                })
                .await
                .map_err(|_| failure("internal"))
                .and_then(|result| result);
                if let Err(error) = result {
                    if let Err(error) = engine.fail_music_batch(&saved.run.id, &error) {
                        tracing::error!(code=%error.code, "Could not persist music batch recognition failure");
                    }
                }
                engine.emit("music_recognition", "Music batch recognition finished");
            });
            initiator.emit("music_recognition", "Music batch recognition started");
            Ok(initial)
        })
        .await
        .map_err(|_| failure("internal"))?
    }

    fn capture_music_batch(
        &self,
        file_ids: Vec<String>,
        target: Option<crate::music::acquisition::MusicAcquisitionTarget>,
        flag: &AtomicBool,
    ) -> Result<SavedRun> {
        cancelled(flag)?;
        let _permit = self
            .music_scan_gate
            .try_acquire()
            .map_err(|_| failure("busy"))?;
        let snapshots = file_ids
            .iter()
            .map(|file_id| snapshot(self.db.as_ref(), file_id).map(|value| value.0))
            .collect::<Result<Vec<_>>>()?;
        let mut directories = BTreeSet::new();
        let mut album_roots = BTreeSet::new();
        let edition =
            |snapshot: &Snapshot| match snapshot.file.evidence.identity.release_ids.as_slice() {
                [id] => uuid::Uuid::parse_str(id).ok(),
                _ => None,
            };
        let shared_edition = edition(&snapshots[0]).is_some_and(|id| {
            snapshots
                .iter()
                .all(|snapshot| edition(snapshot) == Some(id))
        });
        let mut sources = Vec::new();
        for captured in &snapshots {
            cancelled(flag)?;
            check_source(captured)?;
            if !ordinary(&captured.file)
                && !(snapshots.len() == 1 && image_cue(&captured.file).is_some())
            {
                return Err(failure("music_batch_scope"));
            }
            if captured.root != snapshots[0].root || captured.endpoint != snapshots[0].endpoint {
                return Err(failure("music_batch_scope"));
            }
            let path = Path::new(&captured.file.path);
            let scope = album_directory(path, Path::new(&captured.root))?;
            album_roots.insert(scope);
            if album_roots.len() > 1 && !shared_edition {
                return Err(failure("music_batch_scope"));
            }
            directories.insert(
                path.parent()
                    .ok_or_else(|| failure("music_batch_scope"))?
                    .to_path_buf(),
            );
            sources.push(SourceProof {
                file_id: captured.file.id.clone(),
                identity: journal::identity(path)?,
            });
        }
        if let Some(target) = &target {
            let count = match snapshots.as_slice() {
                [snapshot] => image_cue(&snapshot.file).map_or(1, |cue| cue.tracks.len()),
                _ => snapshots.len(),
            };
            if target.tracks.len() != count {
                return Err(failure("music_processing_identity"));
            }
        }
        directories.extend(album_roots);
        let mut roots = Vec::new();
        let cue_directories: Vec<_> = directories
            .iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect();
        for directory in &directories {
            verify_cues(&snapshots, directory, flag)?;
            roots.push(journal::root(&directory.to_string_lossy())?);
        }
        if directories.insert(PathBuf::from(&snapshots[0].root)) {
            roots.push(journal::root(&snapshots[0].root)?);
        }
        let job = Job {
            id: id(),
            kind: "music_recognition".into(),
            title: "Music album identification".into(),
            state: "running".into(),
            detail: String::new(),
            localized_detail: None,
            created_at: now(),
            subscription_search: None,
        };
        let saved = SavedRun {
            version: 1,
            run: MusicBatchRecognitionRun {
                id: job.id.clone(),
                job,
                status: MusicBatchRecognitionStatus::Running,
                files: snapshots
                    .iter()
                    .map(|snapshot| MusicBatchRecognitionFile {
                        file_id: snapshot.file.id.clone(),
                        path: snapshot.file.path.clone(),
                        status: MusicBatchFileStatus::Pending,
                        binding: None,
                    })
                    .collect(),
                candidates: Vec::new(),
                selected: None,
                finished_at: None,
                error_code: None,
            },
            snapshots,
            roots,
            cue_directories,
            sources,
            target,
        };
        cancelled(flag)?;
        self.db.write_once(|tx| {
            if let Some(active) = tx.get::<String>(STATE, "current")? {
                if tx
                    .get::<Job>("jobs", &active)?
                    .is_some_and(|job| ["queued", "running"].contains(&job.state.as_str()))
                {
                    return Err(failure("busy"));
                }
            }
            for captured in &saved.snapshots {
                unchanged(tx, captured)?;
            }
            write_document(tx, "jobs", &saved.run.id, &saved.run.job)?;
            write_document(tx, RUNS, &saved.run.id, &saved)?;
            write_document(tx, STATE, "current", &saved.run.id)?;
            Ok(())
        })?;
        Ok(saved)
    }

    async fn identify_music_batch(
        self: &Arc<Self>,
        saved: SavedRun,
        flag: Arc<AtomicBool>,
    ) -> Result<()> {
        cancelled(&flag)?;
        let files: Vec<_> = match saved.snapshots.as_slice() {
            [snapshot] if image_cue(&snapshot.file).is_some() => image_tracks(
                &snapshot.file,
                image_cue(&snapshot.file).expect("image cue"),
            ),
            snapshots => snapshots
                .iter()
                .map(|snapshot| snapshot.file.clone())
                .collect(),
        };
        let hints = if saved.target.is_some() {
            matching::hints_for_target(&files)?
        } else {
            matching::hints(&files)?
        };
        let query = BatchCatalogQuery {
            release_id: hints.release_id.clone(),
            group_id: hints.group_id.clone(),
            album: hints.album.clone(),
            artist: hints.artist.clone(),
            titles: hints.titles.clone(),
        };
        let provider = MusicBrainz {
            client: self.http.clone(),
            base: saved.snapshots[0].endpoint.clone(),
        };
        let mut editions = if let Some(target) = &saved.target {
            // The explicit acquisition constrains the catalog, while the matcher
            // still requires independent source tags/stream evidence for each track.
            let edition = tokio::select! {
                result = provider.album_edition(&target.album.id, &target.release.id) => result?,
                _ = async { while !flag.load(Ordering::Relaxed) { tokio::time::sleep(std::time::Duration::from_millis(50)).await; } } => return Err(failure("cancelled")),
            };
            let identity = |tracks: &[crate::music::MusicTrack]| {
                tracks
                    .iter()
                    .map(|track| {
                        (
                            track.id.clone(),
                            track.recording_id.clone(),
                            track.disc_number,
                            track.position,
                        )
                    })
                    .collect::<Vec<_>>()
            };
            if !edition.tracks_complete
                || edition.album.id != target.album.id
                || edition.release_id.as_deref() != Some(&target.release.id)
                || edition.selected_release.as_ref().is_none_or(|release| {
                    release.id != target.release.id
                        || release.track_count != target.release.track_count
                })
                || identity(&edition.tracks) != identity(&target.tracks)
            {
                return Err(failure("music_processing_identity"));
            }
            vec![edition]
        } else {
            provider.recognition_editions(&query, &flag).await?
        };
        let settings = self.settings()?;
        editions.sort_by_key(|details| {
            crate::music::release_preference(&settings, details.selected_release.as_ref())
        });
        cancelled(&flag)?;
        let engine = self.clone();
        tokio::task::spawn_blocking(move || {
            cancelled(&flag)?;
            let found = matching::evaluate(&files, &hints, &editions);
            engine.commit_music_batch(saved, &editions, found, &flag)
        })
        .await
        .map_err(|_| failure("internal"))?
    }

    fn commit_music_batch(
        &self,
        mut saved: SavedRun,
        editions: &[MusicAlbumDetails],
        found: matching::BatchMatch,
        flag: &AtomicBool,
    ) -> Result<()> {
        let _permit = self
            .music_scan_gate
            .try_acquire()
            .map_err(|_| failure("busy"))?;
        for root in &saved.roots {
            cancelled(flag)?;
            journal::check_root(root).map_err(|_| failure("music_batch_changed"))?;
        }
        for directory in &saved.cue_directories {
            verify_cues(&saved.snapshots, Path::new(directory), flag)?;
        }
        for (captured, proof) in saved.snapshots.iter().zip(&saved.sources) {
            cancelled(flag)?;
            check_source(captured).map_err(|_| failure("music_batch_changed"))?;
            let path = Path::new(&captured.file.path);
            if journal::identity(path)? != proof.identity
                || evidence_fingerprint(&probe_snapshot(captured, flag)?)?
                    != evidence_fingerprint(&captured.file.evidence)?
                || journal::identity(path)? != proof.identity
            {
                return Err(failure("music_batch_changed"));
            }
        }
        saved.run.candidates = found
            .candidates
            .iter()
            .map(|ranked| -> Result<_> {
                let details = editions
                    .get(ranked.edition_index)
                    .ok_or_else(|| failure("music_response"))?;
                Ok(MusicBatchRecognitionCandidate {
                    album: details.album.clone(),
                    release: details
                        .selected_release
                        .clone()
                        .ok_or_else(|| failure("music_response"))?,
                    score: ranked.score,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let simplify = self.settings()?.music_metadata_to_simplified;
        let mut flags = lock(&self.cancellations)?;
        cancelled(flag)?;
        self.db.write_once(|tx| {
            self.check_music_batch_current(tx, &saved)?;
            for root in &saved.roots {
                journal::check_root(root).map_err(|_| failure("music_batch_changed"))?;
            }
            for directory in &saved.cue_directories {
                verify_cues(&saved.snapshots, Path::new(directory), flag)?;
            }
            for (captured, proof) in saved.snapshots.iter().zip(&saved.sources) {
                unchanged(tx, captured).map_err(|_| failure("music_batch_changed"))?;
                if journal::identity(Path::new(&captured.file.path))? != proof.identity {
                    return Err(failure("music_batch_changed"));
                }
            }
            if let Some(winner) = found.winner {
                let details = &editions[winner.edition_index];
                if let [captured] = saved.snapshots.as_slice() {
                    if let Some(cue) = image_cue(&captured.file) {
                        saved.run.selected = Some(MusicBatchRecognitionCandidate {
                            album: details.album.clone(),
                            release: details
                                .selected_release
                                .clone()
                                .ok_or_else(|| failure("music_response"))?,
                            score: winner.score,
                        });
                        let result = &mut saved.run.files[0];
                        if let Some((binding, reused)) =
                            image_bindings(tx, captured, cue, details, &winner.tracks, simplify)?
                        {
                            result.binding = Some(binding);
                            result.status = if reused {
                                MusicBatchFileStatus::Reused
                            } else {
                                MusicBatchFileStatus::Identified
                            };
                            saved.run.status = MusicBatchRecognitionStatus::Matched;
                        } else {
                            result.status = MusicBatchFileStatus::Unresolved;
                            saved.run.status = MusicBatchRecognitionStatus::Conflict;
                            saved.run.error_code = Some("music_batch_correction".into());
                        }
                    }
                }
                if saved.run.status == MusicBatchRecognitionStatus::Running {
                    if winner.tracks.len() != saved.snapshots.len() {
                        return Err(failure("music_response"));
                    }
                    let mut bindings = Vec::new();
                    let mut correction_blocked = false;
                    for (captured, track_index) in saved.snapshots.iter().zip(&winner.tracks) {
                        let track = details
                            .tracks
                            .get(*track_index)
                            .ok_or_else(|| failure("music_response"))?;
                        let mut selected = candidate(&captured.file, details, &track.id)?;
                        selected.source = MusicRecognitionSource::Automatic;
                        selected.reason = MusicRecognitionReason::AlbumAlignment;
                        let (_, previous) = snapshot(tx, &captured.file.id)?;
                        let binding = if let Some(previous) = previous {
                            if binding_stale(captured, &previous)
                                || !same_selection(&previous.binding.candidate, &selected)
                            {
                                correction_blocked = true;
                                break;
                            }
                            (previous.binding, true)
                        } else {
                            let diagnostics = diagnostics::compare(
                                &captured.file,
                                &selected,
                                details.tracks_complete,
                            );
                            if simplify {
                                super::simplify_candidate(&mut selected);
                            }
                            (
                                MusicFileBinding {
                                    id: id(),
                                    revision: id(),
                                    file_id: captured.file.id.clone(),
                                    source_signature: captured.file.signature.clone(),
                                    selected_at: now(),
                                    diagnostics,
                                    candidate: selected,
                                    correction: false,
                                    previous_binding_id: None,
                                    cue_track_number: None,
                                },
                                false,
                            )
                        };
                        bindings.push(binding);
                    }
                    // Construct and validate every binding before writing any of them.
                    saved.run.selected = Some(MusicBatchRecognitionCandidate {
                        album: details.album.clone(),
                        release: details
                            .selected_release
                            .clone()
                            .ok_or_else(|| failure("music_response"))?,
                        score: winner.score,
                    });
                    if correction_blocked {
                        saved.run.status = MusicBatchRecognitionStatus::Conflict;
                        saved.run.error_code = Some("music_batch_correction".into());
                        for file in &mut saved.run.files {
                            file.status = MusicBatchFileStatus::Unresolved;
                        }
                    } else {
                        for ((captured, (binding, reused)), result) in saved
                            .snapshots
                            .iter()
                            .zip(bindings)
                            .zip(&mut saved.run.files)
                        {
                            if !reused {
                                store_binding(tx, captured, &binding)?;
                            }
                            result.binding = Some(binding);
                            result.status = if reused {
                                MusicBatchFileStatus::Reused
                            } else {
                                MusicBatchFileStatus::Identified
                            };
                        }
                        saved.run.status = MusicBatchRecognitionStatus::Matched;
                    }
                }
            } else {
                saved.run.status = if found.ambiguous {
                    MusicBatchRecognitionStatus::Ambiguous
                } else {
                    MusicBatchRecognitionStatus::NotFound
                };
                for file in &mut saved.run.files {
                    file.status = MusicBatchFileStatus::Unresolved;
                }
            }
            saved.run.finished_at = Some(now());
            saved.run.job.state = "completed".into();
            saved.run.job.detail = "Completed successfully".into();
            saved.run.job.localized_detail = Some(LocalizedMessage::Completed);
            write_document(tx, RUNS, &saved.run.id, &saved)?;
            write_document(tx, "jobs", &saved.run.id, &saved.run.job)?;
            Ok(())
        })?;
        flags.remove(&saved.run.id);
        Ok(())
    }

    fn check_music_batch_current(&self, tx: &crate::db::WriteTxn, saved: &SavedRun) -> Result<()> {
        let current: SavedRun = tx
            .get(RUNS, &saved.run.id)?
            .ok_or_else(|| failure("music_batch_changed"))?;
        let active: Option<String> = tx.get(STATE, "current")?;
        let job: Option<Job> = tx.get("jobs", &saved.run.id)?;
        if current.version != 1
            || current.run.status != MusicBatchRecognitionStatus::Running
            || active.as_deref() != Some(&saved.run.id)
            || !job.is_some_and(|job| ["queued", "running"].contains(&job.state.as_str()))
        {
            return Err(failure("music_batch_changed"));
        }
        Ok(())
    }

    fn fail_music_batch(&self, run_id: &str, error: &AppError) -> Result<()> {
        let mut flags = lock(&self.cancellations)?;
        self.db.write_once(|tx| {
            let mut saved: SavedRun = tx
                .get(RUNS, run_id)?
                .ok_or_else(|| failure("music_batch_changed"))?;
            if saved.run.status != MusicBatchRecognitionStatus::Running {
                flags.remove(run_id);
                return Ok(());
            }
            let job: Job = tx
                .get("jobs", run_id)?
                .ok_or_else(|| failure("music_batch_changed"))?;
            if !["queued", "running"].contains(&job.state.as_str()) {
                flags.remove(run_id);
                return Ok(());
            }
            let is_cancelled = error.code == "cancelled"
                || flags
                    .get(run_id)
                    .is_some_and(|flag| flag.load(Ordering::Relaxed));
            saved.run.status = if is_cancelled {
                MusicBatchRecognitionStatus::Cancelled
            } else if ["music_batch_conflict", "music_batch_correction"]
                .contains(&error.code.as_str())
            {
                MusicBatchRecognitionStatus::Conflict
            } else {
                MusicBatchRecognitionStatus::Failed
            };
            saved.run.error_code = Some(if is_cancelled {
                "cancelled".into()
            } else {
                error.code.clone()
            });
            saved.run.finished_at = Some(now());
            for file in &mut saved.run.files {
                file.status = MusicBatchFileStatus::Unresolved;
            }
            saved.run.job.state = if is_cancelled { "cancelled" } else { "failed" }.into();
            saved.run.job.detail = error.message.clone();
            saved.run.job.localized_detail = Some(LocalizedMessage::Error {
                code: saved.run.error_code.clone().unwrap_or_default(),
                message: error.message.clone(),
            });
            write_document(tx, RUNS, run_id, &saved)?;
            write_document(tx, "jobs", run_id, &saved.run.job)?;
            Ok(())
        })?;
        flags.remove(run_id);
        Ok(())
    }
}
