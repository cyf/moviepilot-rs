//! Reviewed, source-preserving catalog identification for inventoried audio.
mod acoustid;
mod batch;
pub(super) use batch::{album_directory, image_cue};
mod cache;
mod diagnostics;
mod matching;
mod types;
pub(crate) use cache::MusicRecognitionCache;
pub use cache::{MusicRecognitionCacheItem, MusicRecognitionCachePage};
pub use types::*;

use super::{audio::*, library::*, MusicAlbumDetails};
use crate::{
    db::{write_document, Database, WriteTxn},
    library::{checked_file, is_link},
    models::{LibraryAvailability, Settings},
    providers::{musicbrainz, MusicBrainz, MusicMetadataProvider},
    service::{id, now, source_signature},
    AppError, Engine, Result,
};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{collections::HashSet, path::Path, sync::Arc};

/// Shared document reads for both committed `Database` views and open write txns.
pub(super) trait Docs {
    fn doc<T: DeserializeOwned>(&self, collection: &str, id: &str) -> Result<Option<T>>;
    fn docs<T: DeserializeOwned>(&self, collection: &str) -> Result<Vec<T>>;
}

impl Docs for Database {
    fn doc<T: DeserializeOwned>(&self, collection: &str, id: &str) -> Result<Option<T>> {
        self.get(collection, id)
    }
    fn docs<T: DeserializeOwned>(&self, collection: &str) -> Result<Vec<T>> {
        self.list(collection)
    }
}

impl Docs for WriteTxn {
    fn doc<T: DeserializeOwned>(&self, collection: &str, id: &str) -> Result<Option<T>> {
        self.get(collection, id)
    }
    fn docs<T: DeserializeOwned>(&self, collection: &str) -> Result<Vec<T>> {
        self.list(collection)
    }
}

const FILES: &str = "music_library_files";
const BINDINGS: &str = "music_file_bindings";
const CUE_BINDINGS: &str = "music_cue_track_bindings";
const REVIEWS: &str = "music_recognition_reviews";
const HISTORY: &str = "music_binding_history";
const CUE_HISTORY: &str = "music_cue_track_binding_history";

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct SavedBinding {
    version: u32,
    binding: MusicFileBinding,
    endpoint: String,
    parser: String,
    root: String,
    #[serde(default)]
    evidence_fingerprint: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
struct SavedCueBinding {
    version: u32,
    binding: MusicCueTrackBinding,
    endpoint: String,
    parser: String,
    root: String,
    evidence_fingerprint: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Snapshot {
    file: MusicLibraryFile,
    root: String,
    inventory_revision: String,
    endpoint: String,
    binding_revision: String,
}

#[derive(Clone, Serialize, Deserialize)]
struct SavedReview {
    version: u32,
    review: MusicRecognitionReview,
    snapshot: Snapshot,
    applied_revision: Option<String>,
}

/// Internal organization boundary: only a current, identified ordinary
/// physical track may leave recognition. No destination is catalog coverage.
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct ValidatedMusicSource {
    pub file: MusicLibraryFile,
    pub root: String,
    pub endpoint: String,
    pub binding: MusicFileBinding,
    #[serde(default)]
    pub cue_sheet: Option<String>,
    #[serde(default)]
    cue_revisions: Vec<String>,
}

pub(crate) fn organization_source(engine: &Engine, file_id: &str) -> Result<ValidatedMusicSource> {
    let (captured, saved) = read_snapshot(engine, file_id)?;
    if captured
        .file
        .evidence
        .cue
        .as_ref()
        .is_some_and(|cue| cue.kind == AudioCueKind::Image)
        && !Path::new(&captured.file.path)
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("cue"))
    {
        return cue_organization_source(engine.db.as_ref(), captured);
    }
    let saved = saved.ok_or_else(|| failure("music_organization_unbound"))?;
    if binding_stale(&captured, &saved) || captured.binding_revision != saved.binding.revision {
        return Err(failure("music_organization_changed"));
    }
    check_source(&captured)?;
    if captured
        .file
        .evidence
        .warnings
        .iter()
        .any(|v| blocks_automatic_music(&captured.file.evidence, v.code))
    {
        return Err(failure("music_organization_cue"));
    }
    let path = Path::new(&captured.file.path);
    let parent = path
        .parent()
        .ok_or_else(|| failure("music_organization_changed"))?;
    let flag = std::sync::atomic::AtomicBool::new(false);
    verify_album_cues(
        Path::new(&captured.root),
        parent,
        split_cue(&captured.file.evidence).into_iter(),
        &flag,
    )
    .map_err(|_| failure("music_organization_cue"))?;
    if evidence_fingerprint(&probe_snapshot(&captured, &flag)?)?
        != evidence_fingerprint(&captured.file.evidence)?
    {
        return Err(failure("music_organization_changed"));
    }
    Ok(ValidatedMusicSource {
        file: captured.file,
        root: captured.root,
        endpoint: captured.endpoint,
        binding: saved.binding,
        cue_sheet: None,
        cue_revisions: vec![],
    })
}

fn cue_organization_source(store: &impl Docs, captured: Snapshot) -> Result<ValidatedMusicSource> {
    let invalid = || failure("music_organization_cue");
    check_source(&captured)?;
    let cue = captured
        .file
        .evidence
        .cue
        .as_ref()
        .filter(|cue| cue.kind == AudioCueKind::Image && cue.files.len() == 1)
        .ok_or_else(invalid)?;
    let image = Path::new(&captured.file.path);
    let filename = image
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(invalid)?;
    if cue.files[0].name != filename {
        return Err(invalid());
    }
    let parent = image.parent().ok_or_else(invalid)?;
    let flag = std::sync::atomic::AtomicBool::new(false);
    let mut sheet = None;
    for (index, entry) in std::fs::read_dir(parent)?.enumerate() {
        if index >= 1024 {
            return Err(invalid());
        }
        let path = entry?.path();
        if !path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("cue"))
        {
            continue;
        }
        let path = checked_file(Path::new(&captured.root), &path)?;
        if parse_cue_file(&path, &flag).is_ok_and(|parsed| parsed == *cue)
            && sheet.replace(path).is_some()
        {
            return Err(invalid());
        }
    }
    let sheet = sheet
        .and_then(|path| path.into_os_string().into_string().ok())
        .ok_or_else(invalid)?;
    let bindings = cue_bindings(store, &captured.file.id)?;
    let first = &bindings.first().ok_or_else(invalid)?.binding;
    let tracks: HashSet<_> = cue.tracks.iter().map(|track| track.number).collect();
    let bound: HashSet<_> = bindings
        .iter()
        .map(|saved| saved.binding.cue_track_number)
        .collect();
    let catalog_tracks: HashSet<_> = bindings
        .iter()
        .map(|saved| &saved.binding.candidate.track.id)
        .collect();
    if tracks != bound
        || bindings.len() != tracks.len()
        || catalog_tracks.len() != bindings.len()
        || bindings.iter().any(|saved| {
            cue_binding_stale(&captured, saved)
                || saved.binding.candidate.album.id != first.candidate.album.id
                || saved.binding.candidate.release.id != first.candidate.release.id
        })
    {
        return Err(invalid());
    }
    let binding = MusicFileBinding {
        id: first.id.clone(),
        revision: first.revision.clone(),
        file_id: first.file_id.clone(),
        source_signature: first.source_signature.clone(),
        selected_at: first.selected_at.clone(),
        candidate: first.candidate.clone(),
        diagnostics: first.diagnostics.clone(),
        correction: first.correction,
        previous_binding_id: None,
        cue_track_number: Some(first.cue_track_number),
    };
    Ok(ValidatedMusicSource {
        file: captured.file,
        root: captured.root,
        endpoint: captured.endpoint,
        binding,
        cue_sheet: Some(sheet),
        cue_revisions: bindings
            .into_iter()
            .map(|saved| saved.binding.revision)
            .collect(),
    })
}

pub(crate) fn check_organization_source(
    engine: &Engine,
    saved: &ValidatedMusicSource,
) -> Result<()> {
    let current = organization_source(engine, &saved.file.id)?;
    if current.root != saved.root
        || current.endpoint != saved.endpoint
        || current.file.signature != saved.file.signature
        || current.cue_sheet != saved.cue_sheet
        || current.cue_revisions != saved.cue_revisions
        || evidence_fingerprint(&current.file.evidence)?
            != evidence_fingerprint(&saved.file.evidence)?
        || serde_json::to_value(&current.binding)? != serde_json::to_value(&saved.binding)?
    {
        return Err(failure("music_organization_changed"));
    }
    Ok(())
}

pub(super) fn image_catalog_tracks(
    engine: &Engine,
    source: &ValidatedMusicSource,
) -> Result<Vec<crate::music::MusicTrack>> {
    check_organization_source(engine, source)?;
    Ok(cue_bindings(engine.db.as_ref(), &source.file.id)?
        .into_iter()
        .map(|saved| saved.binding.candidate.track)
        .collect())
}

pub(crate) fn check_organization_revision(
    tx: &WriteTxn,
    saved: &ValidatedMusicSource,
) -> Result<()> {
    let (current, binding) = snapshot(tx, &saved.file.id)?;
    if saved.cue_sheet.is_some() {
        let current = cue_organization_source(tx, current)?;
        if current.root != saved.root
            || current.endpoint != saved.endpoint
            || current.file.signature != saved.file.signature
            || current.cue_sheet != saved.cue_sheet
            || current.cue_revisions != saved.cue_revisions
        {
            return Err(failure("music_organization_changed"));
        }
        return Ok(());
    }
    let binding = binding.ok_or_else(|| failure("music_organization_changed"))?;
    if binding_stale(&current, &binding)
        || current.root != saved.root
        || current.endpoint != saved.endpoint
        || current.binding_revision != saved.binding.revision
        || current.file.signature != saved.file.signature
        || evidence_fingerprint(&current.file.evidence)?
            != evidence_fingerprint(&saved.file.evidence)?
        || serde_json::to_value(binding.binding)? != serde_json::to_value(&saved.binding)?
    {
        return Err(failure("music_organization_changed"));
    }
    check_source(&current)
}

fn failure(code: &str) -> AppError {
    AppError::new(code, "Review the music selection again after the source, catalog endpoint, or saved correction changes.")
}

struct CueTrackSelection {
    track: AudioCueTrack,
    performer: Option<String>,
    separate_binding: bool,
}

fn cue_track(file: &MusicLibraryFile, number: u32) -> Result<CueTrackSelection> {
    let cue = file.evidence.cue.as_ref().ok_or_else(|| {
        AppError::new(
            "music_cue_track",
            "Select an exact logical track from a CUE before confirming its identity.",
        )
    })?;
    let filename = file.evidence.filename.name.to_lowercase();
    let mapped = cue
        .tracks
        .iter()
        .filter(|track| {
            cue.files
                .get(track.file_index as usize)
                .and_then(|file| file.name.rsplit(['/', '\\']).next())
                .is_some_and(|name| name.eq_ignore_ascii_case(&filename))
        })
        .collect::<Vec<_>>();
    if !mapped.iter().any(|track| track.number == number) {
        return Err(AppError::new(
            "music_cue_track",
            "This physical file does not contain the selected logical CUE track.",
        ));
    }
    let track = mapped
        .into_iter()
        .find(|track| track.number == number)
        .cloned()
        .unwrap();
    Ok(CueTrackSelection {
        performer: track.performer.clone().or_else(|| cue.performer.clone()),
        track,
        separate_binding: cue.kind == AudioCueKind::Image,
    })
}

pub(super) fn snapshot(
    store: &impl Docs,
    file_id: &str,
) -> Result<(Snapshot, Option<SavedBinding>)> {
    if file_id.is_empty() || file_id.len() > 128 {
        return Err(failure("music_recognition_changed"));
    }
    let file: MusicLibraryFile = store
        .doc(FILES, file_id)?
        .ok_or_else(|| failure("music_recognition_changed"))?;
    let state: serde_json::Value = store
        .doc("music_library_state", "current")?
        .ok_or_else(|| failure("music_recognition_changed"))?;
    if state["version"] != 1 {
        return Err(failure("music_library_version"));
    }
    let root = state["report"]["root"]
        .as_str()
        .ok_or_else(|| failure("music_recognition_changed"))?
        .to_string();
    let inventory_revision = state["report"]["revision"]
        .as_str()
        .ok_or_else(|| failure("music_recognition_changed"))?
        .to_string();
    let settings: Settings = store
        .doc("settings", "main")?
        .unwrap_or_else(Settings::initial);
    let binding: Option<SavedBinding> = store.doc(BINDINGS, file_id)?;
    if binding.as_ref().is_some_and(|value| value.version != 1) {
        return Err(failure("music_library_version"));
    }
    let binding_revision = store
        .doc::<String>("music_binding_revisions", file_id)?
        .unwrap_or_else(|| {
            binding
                .as_ref()
                .map_or("unbound", |value| &value.binding.revision)
                .to_string()
        });
    Ok((
        Snapshot {
            file,
            root,
            inventory_revision,
            endpoint: settings.musicbrainz_url,
            binding_revision,
        },
        binding,
    ))
}

fn read_snapshot(engine: &Engine, file_id: &str) -> Result<(Snapshot, Option<SavedBinding>)> {
    snapshot(engine.db.as_ref(), file_id)
}

fn check_source(snapshot: &Snapshot) -> Result<()> {
    let root = Path::new(&snapshot.root);
    if snapshot.file.availability != LibraryAvailability::Present
        || snapshot.file.evidence.parser_version != PARSER_VERSION
        || std::fs::symlink_metadata(root).map_or(true, |metadata| is_link(&metadata))
        || std::fs::canonicalize(root).map_or(true, |canonical| canonical != root)
    {
        return Err(failure("music_recognition_changed"));
    }
    let path = checked_file(root, Path::new(&snapshot.file.path))
        .map_err(|_| failure("music_recognition_changed"))?;
    if source_signature(&path).map_err(|_| failure("music_recognition_changed"))?
        != snapshot.file.signature
    {
        return Err(failure("music_recognition_changed"));
    }
    Ok(())
}

fn probe_snapshot(
    snapshot: &Snapshot,
    flag: &std::sync::atomic::AtomicBool,
) -> Result<AudioEvidence> {
    let path = Path::new(&snapshot.file.path);
    let mut evidence = probe(path, flag)?;
    if let Some(sheet) = &snapshot.file.evidence.cue {
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| failure("music_recognition_changed"))?;
        apply_cue(&mut evidence, name, std::slice::from_ref(sheet));
    }
    Ok(evidence)
}

fn binding_stale(snapshot: &Snapshot, saved: &SavedBinding) -> bool {
    saved.endpoint != snapshot.endpoint
        || saved.parser != snapshot.file.evidence.parser_version
        || saved.root != snapshot.root
        || saved.binding.source_signature != snapshot.file.signature
        || evidence_fingerprint(&snapshot.file.evidence).map_or(true, |current| {
            saved.evidence_fingerprint.as_ref() != Some(&current)
        })
}

fn cue_binding_stale(snapshot: &Snapshot, saved: &SavedCueBinding) -> bool {
    saved.endpoint != snapshot.endpoint
        || saved.parser != snapshot.file.evidence.parser_version
        || saved.root != snapshot.root
        || saved.binding.source_signature != snapshot.file.signature
        || saved.evidence_fingerprint.as_ref()
            != evidence_fingerprint(&snapshot.file.evidence).ok().as_ref()
}

fn cue_bindings(store: &impl Docs, file_id: &str) -> Result<Vec<SavedCueBinding>> {
    let mut bindings: Vec<SavedCueBinding> = store
        .docs(CUE_BINDINGS)?
        .into_iter()
        .filter(|saved: &SavedCueBinding| saved.binding.file_id == file_id)
        .collect();
    bindings.sort_by(|a, b| {
        a.binding
            .cue_track_number
            .cmp(&b.binding.cue_track_number)
            .then_with(|| a.binding.id.cmp(&b.binding.id))
    });
    Ok(bindings)
}

fn evidence_fingerprint(evidence: &AudioEvidence) -> Result<String> {
    // Scan timestamps/report revisions are deliberately excluded: only changed
    // observed evidence (including a newly discovered CUE image) invalidates a
    // confirmed identity. Old records without this fingerprint fail closed.
    Ok(hex::encode(Sha256::digest(serde_json::to_vec(evidence)?)))
}

pub(super) fn store_binding(
    tx: &mut WriteTxn,
    captured: &Snapshot,
    binding: &MusicFileBinding,
) -> Result<()> {
    let accepted = SavedBinding {
        version: 1,
        binding: binding.clone(),
        evidence_fingerprint: Some(evidence_fingerprint(&captured.file.evidence)?),
        endpoint: captured.endpoint.clone(),
        parser: captured.file.evidence.parser_version.clone(),
        root: captured.root.clone(),
    };
    write_document(tx, BINDINGS, &binding.file_id, &accepted)?;
    write_document(
        tx,
        "music_binding_revisions",
        &binding.file_id,
        &binding.revision,
    )?;
    write_document(tx, HISTORY, &binding.id, &accepted)?;
    Ok(())
}

fn store_cue_binding(
    tx: &mut WriteTxn,
    captured: &Snapshot,
    binding: &MusicCueTrackBinding,
) -> Result<()> {
    let accepted = SavedCueBinding {
        version: 1,
        binding: binding.clone(),
        evidence_fingerprint: Some(evidence_fingerprint(&captured.file.evidence)?),
        endpoint: captured.endpoint.clone(),
        parser: captured.file.evidence.parser_version.clone(),
        root: captured.root.clone(),
    };
    let key = format!("{}:{}", binding.file_id, binding.cue_track_number);
    write_document(tx, CUE_BINDINGS, &key, &accepted)?;
    write_document(tx, CUE_HISTORY, &binding.id, &accepted)?;
    Ok(())
}

pub(super) fn unchanged(store: &impl Docs, saved: &Snapshot) -> Result<()> {
    let (current, _) = snapshot(store, &saved.file.id)?;
    if serde_json::to_value(&current)? != serde_json::to_value(saved)? {
        return Err(failure("music_recognition_changed"));
    }
    check_source(&current)
}

impl Engine {
    pub async fn music_recognition(
        self: &Arc<Self>,
        file_id: &str,
    ) -> Result<MusicRecognitionState> {
        let engine = self.clone();
        let file_id = file_id.to_string();
        tokio::task::spawn_blocking(move || {
            let (snapshot, saved) = read_snapshot(&engine, &file_id)?;
            let stale = saved.as_ref().is_some_and(|binding| {
                binding_stale(&snapshot, binding) || check_source(&snapshot).is_err()
            });
            let cue_bindings = cue_bindings(engine.db.as_ref(), &file_id)?
                .into_iter()
                .map(|saved| MusicCueTrackBindingState {
                    stale: cue_binding_stale(&snapshot, &saved) || check_source(&snapshot).is_err(),
                    binding: saved.binding,
                })
                .collect();
            Ok(MusicRecognitionState {
                file: snapshot.file,
                binding: saved.map(|value| value.binding),
                binding_stale: stale,
                revision: snapshot.binding_revision,
                cue_bindings: Some(cue_bindings),
            })
        })
        .await
        .map_err(|_| failure("internal"))?
    }

    pub async fn music_recognition_candidates(
        self: &Arc<Self>,
        file_id: &str,
        query: Option<&str>,
        requested_page: u32,
    ) -> Result<MusicRecognitionCandidates> {
        let page = super::page(requested_page)?;
        let query = query.map(super::query).transpose()?;
        let (captured, _) = read_snapshot(self, file_id)?;
        let checked = captured.clone();
        tokio::task::spawn_blocking(move || check_source(&checked))
            .await
            .map_err(|_| failure("internal"))??;
        let provider = MusicBrainz {
            client: self.http.clone(),
            base: captured.endpoint.clone(),
        };
        let searched = query.is_some();
        let cached = (!searched && page == 1)
            .then(|| self.cached_music_recognition(&captured.file.evidence))
            .flatten();
        let cached_negative = cached.as_ref().is_some_and(|item| item.media_id.is_empty());
        let result = if let Some(query) = query {
            // Exact MusicBrainz ids stay on the edition path below. A text query
            // follows the saved catalog order and the existing search merge.
            let found = self.lookup_music_catalog(&query, page).await?;
            MusicRecognitionCandidates {
                file_id: file_id.to_string(),
                fingerprint_recording_id: None,
                artists: found.artists,
                albums: found.albums,
                editions: Vec::new(),
                proposals: Vec::new(),
                page: found.page,
                pages: found.pages,
                total: found.total,
                truncated: false,
            }
        } else if cached_negative {
            empty_candidates(&captured.file, page)
        } else {
            exact_candidates(&provider, &captured.file, page, None).await?
        };
        let empty = result.artists.is_empty()
            && result.albums.is_empty()
            && result.editions.is_empty()
            && result.proposals.is_empty();
        let negative = (empty && !searched && page == 1 && cached.is_none())
            .then(|| cache::negative_from_evidence(&captured.file.evidence))
            .flatten();
        let engine = self.clone();
        tokio::task::spawn_blocking(move || -> Result<()> {
            unchanged(engine.db.as_ref(), &captured)
        })
        .await
        .map_err(|_| failure("internal"))??;
        if let Some(item) = negative {
            let _ = self.remember_music_recognition(item);
        }
        Ok(result)
    }

    pub(crate) async fn music_fingerprint_candidates(
        self: &Arc<Self>,
        file_id: &str,
        query: Option<&str>,
        page: u32,
    ) -> Result<MusicRecognitionCandidates> {
        if query.is_some() || page != 1 {
            return Err(AppError::new(
                "music_acoustid",
                "Use fingerprint lookup without a text query on page 1.",
            ));
        }
        let (captured, _) = read_snapshot(self, file_id)?;
        if captured.file.evidence.cue.is_some()
            || captured
                .file
                .evidence
                .warnings
                .iter()
                .any(|warning| warning.code.blocks_automatic_music())
        {
            return Err(AppError::new(
                "music_acoustid",
                "Select an audio file without a CUE sheet.",
            ));
        }
        let api_key = self
            .vault
            .get("acoustid_api_key")
            .ok()
            .filter(|key| !key.trim().is_empty())
            .ok_or_else(|| {
                AppError::new(
                    "music_acoustid",
                    "Save an AcoustID application key before looking up a fingerprint.",
                )
            })?;
        let result = if let Some(recording) = acoustid::identify(captured.clone(), api_key).await? {
            let provider = MusicBrainz {
                client: self.http.clone(),
                base: captured.endpoint.clone(),
            };
            exact_candidates(&provider, &captured.file, page, Some(recording)).await?
        } else {
            empty_candidates(&captured.file, page)
        };
        let engine = self.clone();
        tokio::task::spawn_blocking(move || {
            check_source(&captured)?;
            unchanged(engine.db.as_ref(), &captured)
        })
        .await
        .map_err(|_| failure("internal"))??;
        Ok(result)
    }

    pub async fn preview_music_recognition(
        self: &Arc<Self>,
        file_id: &str,
        album_id: &str,
        release_id: &str,
        track_id: &str,
    ) -> Result<MusicRecognitionReview> {
        self.preview_music_recognition_track(file_id, album_id, release_id, track_id, None)
            .await
    }

    pub async fn preview_music_cue_recognition(
        self: &Arc<Self>,
        file_id: &str,
        cue_track_number: u32,
        album_id: &str,
        release_id: &str,
        track_id: &str,
    ) -> Result<MusicRecognitionReview> {
        self.preview_music_recognition_track(
            file_id,
            album_id,
            release_id,
            track_id,
            Some(cue_track_number),
        )
        .await
    }

    async fn preview_music_recognition_track(
        self: &Arc<Self>,
        file_id: &str,
        album_id: &str,
        release_id: &str,
        track_id: &str,
        cue_track_number: Option<u32>,
    ) -> Result<MusicRecognitionReview> {
        let album_id = super::id(album_id)?;
        let release_id = super::id(release_id)?;
        let track_id = super::id(track_id)?;
        let (captured, previous) = read_snapshot(self, file_id)?;
        let checked = captured.clone();
        tokio::task::spawn_blocking(move || check_source(&checked))
            .await
            .map_err(|_| failure("internal"))??;
        let provider = MusicBrainz {
            client: self.http.clone(),
            base: captured.endpoint.clone(),
        };
        let details = provider.album_edition(&album_id, &release_id).await?;
        let mut candidate = candidate(&captured.file, &details, &track_id)?;
        let cue = cue_track_number
            .map(|number| cue_track(&captured.file, number))
            .transpose()?;
        let diagnostics = if let Some(cue) = &cue {
            diagnostics::compare_cue(
                &captured.file,
                &cue.track,
                cue.performer.as_deref(),
                &candidate,
                details.tracks_complete,
            )
        } else {
            diagnostics::compare(&captured.file, &candidate, details.tracks_complete)
        };
        let can_confirm = diagnostics::can_confirm(&diagnostics);
        let requires_correction = diagnostics::correction_required(&diagnostics)
            || previous.as_ref().is_some_and(|old| {
                binding_stale(&captured, old) || !same_selection(&old.binding.candidate, &candidate)
            });
        if self.settings()?.music_metadata_to_simplified {
            simplify_candidate(&mut candidate);
        }
        let review = MusicRecognitionReview {
            id: id(),
            file_id: file_id.to_string(),
            source_signature: captured.file.signature.clone(),
            expires_at: (chrono::Utc::now() + chrono::Duration::minutes(15)).to_rfc3339(),
            candidate,
            diagnostics,
            can_confirm,
            requires_correction,
            cue_track_number,
        };
        let saved = SavedReview {
            version: 1,
            review: review.clone(),
            snapshot: captured,
            applied_revision: None,
        };
        let engine = self.clone();
        tokio::task::spawn_blocking(move || {
            engine.db.write_once(|tx| {
                unchanged(tx, &saved.snapshot)?;
                let cutoff = now();
                let reviews: Vec<SavedReview> = tx.list(REVIEWS)?;
                for review in &reviews {
                    if review.applied_revision.is_none() && review.review.expires_at < cutoff {
                        tx.delete(REVIEWS, &review.review.id)?;
                    }
                }
                let pending = tx
                    .list::<SavedReview>(REVIEWS)?
                    .into_iter()
                    .filter(|review| review.applied_revision.is_none())
                    .count();
                if pending >= 50 {
                    return Err(failure("music_recognition_limit"));
                }
                write_document(tx, REVIEWS, &saved.review.id, &saved)?;
                Ok(())
            })
        })
        .await
        .map_err(|_| failure("internal"))??;
        Ok(review)
    }

    pub async fn confirm_music_recognition(
        self: &Arc<Self>,
        review_id: &str,
        confirmed: bool,
        correction: bool,
    ) -> Result<MusicFileBinding> {
        if !confirmed {
            return Err(failure("music_recognition_confirmation"));
        }
        let review_id = super::id(review_id)?;
        let engine = self.clone();
        tokio::task::spawn_blocking(move || {
            let _permit = engine
                .music_scan_gate
                .try_acquire()
                .map_err(|_| failure("busy"))?;
            let (binding, file) = engine.db.write_once(|tx| {
                let mut saved: SavedReview = tx
                    .get(REVIEWS, &review_id)?
                    .ok_or_else(|| failure("music_recognition_review"))?;
                if saved.version != 1 {
                    return Err(failure("music_recognition_review"));
                }
                let (current, previous) = snapshot(tx, &saved.review.file_id)?;
                check_source(&current)?;
                if let Some(applied) = &saved.applied_revision {
                    let previous = previous
                        .filter(|binding| {
                            binding.binding.revision == *applied
                                && !binding_stale(&current, binding)
                        })
                        .ok_or_else(|| failure("music_recognition_changed"))?;
                    return Ok((previous.binding, current.file));
                }
                if chrono::DateTime::parse_from_rfc3339(&saved.review.expires_at)
                    .map_err(|_| failure("music_recognition_review"))?
                    <= chrono::Utc::now()
                {
                    return Err(failure("music_recognition_review"));
                }
                unchanged(tx, &saved.snapshot)?;
                if let Some(number) = saved.review.cue_track_number {
                    if cue_track(&current.file, number)?.separate_binding {
                        return Err(AppError::new(
                            "music_cue_track_binding",
                            "Use the logical CUE track binding action for image CUE tracks.",
                        ));
                    }
                }
                if !saved.review.can_confirm {
                    return Err(failure("music_recognition_blocked"));
                }
                if saved.review.requires_correction && !correction {
                    return Err(failure("music_recognition_confirmation"));
                }
                let reuse_previous = previous
                    .as_ref()
                    .map(|old| -> Result<bool> {
                        Ok(!binding_stale(&current, old)
                            && same_selection(&old.binding.candidate, &saved.review.candidate)
                            && old.binding.cue_track_number == saved.review.cue_track_number
                            && serde_json::to_value((
                                &old.binding.candidate.album,
                                &old.binding.candidate.release,
                                &old.binding.candidate.track,
                            ))? == serde_json::to_value((
                                &saved.review.candidate.album,
                                &saved.review.candidate.release,
                                &saved.review.candidate.track,
                            ))?)
                    })
                    .transpose()?
                    .unwrap_or(false);
                let binding = if let Some(previous) = previous.as_ref().filter(|_| reuse_previous) {
                    previous.binding.clone()
                } else {
                    MusicFileBinding {
                        id: id(),
                        revision: id(),
                        file_id: saved.review.file_id.clone(),
                        source_signature: saved.review.source_signature.clone(),
                        selected_at: now(),
                        candidate: saved.review.candidate.clone(),
                        diagnostics: saved.review.diagnostics.clone(),
                        correction: saved.review.requires_correction || correction,
                        previous_binding_id: previous.as_ref().map(|old| old.binding.id.clone()),
                        cue_track_number: saved.review.cue_track_number,
                    }
                };
                saved.applied_revision = Some(binding.revision.clone());
                store_binding(tx, &current, &binding)?;
                write_document(tx, REVIEWS, &saved.review.id, &saved)?;
                Ok((binding, current.file))
            })?;
            if let Some(item) = cache::item_from_binding(&file, &binding.candidate) {
                let _ = engine.remember_music_recognition(item);
            }
            Ok(binding)
        })
        .await
        .map_err(|_| failure("internal"))?
    }

    pub async fn confirm_music_cue_track_recognition(
        self: &Arc<Self>,
        review_id: &str,
        confirmed: bool,
        correction: bool,
    ) -> Result<MusicCueTrackBinding> {
        if !confirmed {
            return Err(failure("music_recognition_confirmation"));
        }
        let review_id = super::id(review_id)?;
        let engine = self.clone();
        tokio::task::spawn_blocking(move || {
            let _permit = engine
                .music_scan_gate
                .try_acquire()
                .map_err(|_| failure("busy"))?;
            engine.db.write_once(|tx| {
                let mut saved: SavedReview = tx
                    .get(REVIEWS, &review_id)?
                    .ok_or_else(|| failure("music_recognition_review"))?;
                let number = saved
                    .review
                    .cue_track_number
                    .ok_or_else(|| failure("music_recognition_review"))?;
                let (current, _) = snapshot(tx, &saved.review.file_id)?;
                check_source(&current)?;
                let selected = cue_track(&current.file, number)?;
                if !selected.separate_binding {
                    return Err(AppError::new(
                        "music_cue_track_binding",
                        "This CUE track uses the ordinary file identity action.",
                    ));
                }
                if chrono::DateTime::parse_from_rfc3339(&saved.review.expires_at)
                    .map_err(|_| failure("music_recognition_review"))?
                    <= chrono::Utc::now()
                {
                    return Err(failure("music_recognition_review"));
                }
                unchanged(tx, &saved.snapshot)?;
                if !saved.review.can_confirm {
                    return Err(failure("music_recognition_blocked"));
                }
                if saved.review.requires_correction && !correction {
                    return Err(failure("music_recognition_confirmation"));
                }
                let key = format!("{}:{number}", saved.review.file_id);
                let previous: Option<SavedCueBinding> = tx.get(CUE_BINDINGS, &key)?;
                let binding = if let Some(previous) = previous
                    .as_ref()
                    .filter(|old| !cue_binding_stale(&current, old))
                    .filter(|old| same_selection(&old.binding.candidate, &saved.review.candidate))
                {
                    previous.binding.clone()
                } else {
                    MusicCueTrackBinding {
                        id: id(),
                        revision: id(),
                        file_id: saved.review.file_id.clone(),
                        cue_track_number: number,
                        source_signature: saved.review.source_signature.clone(),
                        selected_at: now(),
                        candidate: saved.review.candidate.clone(),
                        diagnostics: saved.review.diagnostics.clone(),
                        correction: saved.review.requires_correction || correction,
                    }
                };
                saved.applied_revision = Some(binding.revision.clone());
                store_cue_binding(tx, &current, &binding)?;
                write_document(tx, REVIEWS, &saved.review.id, &saved)?;
                Ok(binding)
            })
        })
        .await
        .map_err(|_| failure("internal"))?
    }

    pub fn delete_music_cue_track_recognition(
        &self,
        file_id: &str,
        cue_track_number: u32,
        revision: &str,
        confirmed: bool,
    ) -> Result<()> {
        if !confirmed {
            return Err(failure("music_recognition_confirmation"));
        }
        let _permit = self
            .music_scan_gate
            .try_acquire()
            .map_err(|_| failure("busy"))?;
        self.db.write_once(|tx| {
            let key = format!("{file_id}:{cue_track_number}");
            let saved: SavedCueBinding = tx
                .get(CUE_BINDINGS, &key)?
                .ok_or_else(|| failure("music_recognition_changed"))?;
            if saved.binding.revision != revision {
                return Err(failure("music_recognition_changed"));
            }
            tx.delete(CUE_BINDINGS, &key)?;
            Ok(())
        })
    }

    pub fn delete_music_recognition(
        &self,
        file_id: &str,
        revision: &str,
        confirmed: bool,
    ) -> Result<()> {
        if !confirmed {
            return Err(failure("music_recognition_confirmation"));
        }
        let _permit = self
            .music_scan_gate
            .try_acquire()
            .map_err(|_| failure("busy"))?;
        let evidence = self.db.write_once(|tx| {
            let saved: SavedBinding = tx
                .get(BINDINGS, file_id)?
                .ok_or_else(|| failure("music_recognition_changed"))?;
            if saved.binding.revision != revision {
                return Err(failure("music_recognition_changed"));
            }
            let evidence = tx
                .get::<MusicLibraryFile>(FILES, file_id)?
                .map(|file| file.evidence);
            write_document(
                tx,
                "music_binding_removals",
                &saved.binding.id,
                &serde_json::json!({"binding":saved,"removed_at":now()}),
            )?;
            write_document(tx, "music_binding_revisions", file_id, &id())?;
            tx.delete(BINDINGS, file_id)?;
            for review in tx.list::<SavedReview>(REVIEWS)? {
                if review.review.file_id == file_id && review.applied_revision.is_none() {
                    tx.delete(REVIEWS, &review.review.id)?;
                }
            }
            Ok(evidence)
        })?;
        if let Some(evidence) = evidence {
            self.forget_music_recognition_for(&evidence);
        }
        Ok(())
    }

    pub fn discard_music_recognition(&self, review_id: &str) -> Result<()> {
        let review_id = super::id(review_id)?;
        self.db.write_once(|tx| {
            let Some(review) = tx.get::<SavedReview>(REVIEWS, &review_id)? else {
                return Ok(());
            };
            if review.applied_revision.is_none() {
                tx.delete(REVIEWS, &review_id)?;
            }
            Ok(())
        })
    }
}

fn same_selection(a: &MusicRecognitionCandidate, b: &MusicRecognitionCandidate) -> bool {
    a.album.id == b.album.id && a.release.id == b.release.id && a.track.id == b.track.id
}

fn simplify_candidate(candidate: &mut MusicRecognitionCandidate) {
    fn simplify(value: &mut String) {
        *value = zhconv::zhconv(value, zhconv::Variant::ZhHans);
    }

    simplify(&mut candidate.album.title);
    simplify(&mut candidate.album.artist_name);
    simplify(&mut candidate.release.title);
    candidate.release.artist_name.iter_mut().for_each(simplify);
    if let Some(names) = &mut candidate.release.artist_names {
        names.iter_mut().for_each(simplify);
    }
    if let Some(credits) = &mut candidate.release.artist_credits {
        for credit in credits {
            simplify(&mut credit.name);
        }
    }
    simplify(&mut candidate.track.title);
    simplify(&mut candidate.track.artist_name);
    if let Some(names) = &mut candidate.track.artist_names {
        names.iter_mut().for_each(simplify);
    }
    if let Some(metadata) = &mut candidate.track.metadata {
        for credit in &mut metadata.artist_credits {
            simplify(&mut credit.name);
        }
        for contributor in &mut metadata.contributors {
            simplify(&mut contributor.name);
        }
    }
}

fn candidate(
    file: &MusicLibraryFile,
    details: &MusicAlbumDetails,
    track_id: &str,
) -> Result<MusicRecognitionCandidate> {
    let track = details
        .tracks
        .iter()
        .find(|track| track.id == track_id)
        .cloned()
        .ok_or_else(|| failure("music_response"))?;
    let release = details
        .selected_release
        .clone()
        .ok_or_else(|| failure("music_response"))?;
    let identity = &file.evidence.identity;
    let by_track =
        identity.release_track_ids.len() == 1 && identity.release_track_ids[0] == track.id;
    let by_recording = identity.release_ids.len() == 1
        && identity.release_ids[0] == release.id
        && identity.recording_ids.len() == 1
        && track.recording_id.as_deref() == Some(&identity.recording_ids[0])
        && details
            .tracks
            .iter()
            .filter(|other| other.recording_id == track.recording_id)
            .count()
            == 1;
    let mut result = MusicRecognitionCandidate {
        album: details.album.clone(),
        release,
        track,
        source: MusicRecognitionSource::Manual,
        reason: MusicRecognitionReason::ExplicitSelection,
    };
    if (by_track || by_recording)
        && details.tracks_complete
        && !diagnostics::identity_conflict(&diagnostics::compare(file, &result, true))
    {
        result.source = MusicRecognitionSource::TagIdentity;
        result.reason = if by_track {
            MusicRecognitionReason::ReleaseTrackId
        } else {
            MusicRecognitionReason::ReleaseRecording
        };
    }
    Ok(result)
}

async fn exact_candidates(
    provider: &MusicBrainz,
    file: &MusicLibraryFile,
    page: u32,
    fingerprint_recording: Option<String>,
) -> Result<MusicRecognitionCandidates> {
    let mut result = empty_candidates(file, page);
    if page != 1 {
        return Ok(result);
    }
    let no_tag_identity = AudioIdentity::default();
    let identity = if fingerprint_recording.is_some() {
        &no_tag_identity
    } else {
        &file.evidence.identity
    };
    if [
        &identity.release_ids,
        &identity.release_group_ids,
        &identity.recording_ids,
        &identity.release_track_ids,
    ]
    .iter()
    .any(|ids| ids.len() > 4)
    {
        return Err(failure("music_recognition_limit"));
    }
    let mut releases = identity.release_ids.clone();
    if releases.is_empty() && identity.recording_ids.is_empty() {
        for track in &identity.release_track_ids {
            let body = provider
                .json(
                    "recording",
                    &[
                        ("query", format!("tid:{track}")),
                        ("fmt", "json".into()),
                        ("limit", "25".into()),
                        ("offset", "0".into()),
                    ],
                )
                .await?;
            let rows = body["recordings"]
                .as_array()
                .filter(|rows| rows.len() <= 25)
                .ok_or_else(|| failure("music_response"))?;
            let total = body["count"]
                .as_u64()
                .ok_or_else(|| failure("music_response"))?;
            result.truncated |= total > rows.len() as u64;
            for recording in rows {
                let editions = recording["releases"]
                    .as_array()
                    .filter(|rows| rows.len() <= 1000)
                    .ok_or_else(|| failure("music_response"))?;
                result.truncated |= editions.len() > 4
                    || recording["release-count"]
                        .as_u64()
                        .is_some_and(|count| count > editions.len() as u64);
                for edition in editions {
                    let release = super::id(
                        edition["id"]
                            .as_str()
                            .ok_or_else(|| failure("music_response"))?,
                    )?;
                    if !releases.contains(&release) {
                        if releases.len() == 4 {
                            result.truncated = true;
                            break;
                        }
                        releases.push(release);
                    }
                }
            }
        }
    }
    if releases.is_empty() {
        for recording in identity
            .recording_ids
            .iter()
            .chain(fingerprint_recording.iter())
        {
            let body = provider
                .json(
                    &format!("recording/{recording}"),
                    &[
                        ("inc", "releases+release-groups".into()),
                        ("fmt", "json".into()),
                    ],
                )
                .await?;
            if body["id"].as_str().map(super::id).transpose()?.as_deref()
                != Some(recording.as_str())
            {
                return Err(failure("music_response"));
            }
            let rows = body["releases"]
                .as_array()
                .filter(|rows| rows.len() <= 1000)
                .ok_or_else(|| failure("music_response"))?;
            result.truncated |= rows.len() > 4
                || body["release-count"]
                    .as_u64()
                    .is_some_and(|count| count > rows.len() as u64);
            for row in rows.iter().take(4) {
                let release = row["id"]
                    .as_str()
                    .ok_or_else(|| failure("music_response"))?;
                let release = super::id(release)?;
                if !releases.contains(&release) {
                    if releases.len() == 4 {
                        result.truncated = true;
                        break;
                    }
                    releases.push(release);
                }
            }
        }
    }
    if releases.len() > 4 {
        return Err(failure("music_recognition_limit"));
    }
    let mut groups = HashSet::new();
    for release in releases {
        let body = provider
            .json(
                &format!("release/{release}"),
                &[("inc", "release-groups".into()), ("fmt", "json".into())],
            )
            .await?;
        if body["id"].as_str().map(super::id).transpose()?.as_deref() != Some(release.as_str()) {
            return Err(failure("music_response"));
        }
        let group = super::id(
            body["release-group"]["id"]
                .as_str()
                .ok_or_else(|| failure("music_response"))?,
        )?;
        let details = provider.album_edition(&group, &release).await?;
        if fingerprint_recording.as_ref().is_some_and(|recording| {
            !details
                .tracks
                .iter()
                .any(|track| track.recording_id.as_ref() == Some(recording))
        }) {
            continue;
        }
        for track in &details.tracks {
            let proposal = candidate(file, &details, &track.id)?;
            if proposal.source == MusicRecognitionSource::TagIdentity {
                result.proposals.push(proposal);
            }
        }
        if groups.insert(group) {
            result.albums.push(details.album.clone());
        }
        result.editions.push(details);
    }
    for group in &identity.release_group_ids {
        if groups.insert(group.clone()) {
            let body = provider
                .json(
                    &format!("release-group/{group}"),
                    &[("inc", "artist-credits".into()), ("fmt", "json".into())],
                )
                .await?;
            let album = musicbrainz::album(&body)?;
            if album.id != *group {
                return Err(failure("music_response"));
            }
            result.albums.push(album);
        }
    }
    result.total = result.albums.len() as u32;
    result.fingerprint_recording_id = fingerprint_recording;
    Ok(result)
}

fn empty_candidates(file: &MusicLibraryFile, page: u32) -> MusicRecognitionCandidates {
    MusicRecognitionCandidates {
        file_id: file.id.clone(),
        fingerprint_recording_id: None,
        artists: Vec::new(),
        albums: Vec::new(),
        editions: Vec::new(),
        proposals: Vec::new(),
        page,
        pages: 1,
        total: 0,
        truncated: false,
    }
}
