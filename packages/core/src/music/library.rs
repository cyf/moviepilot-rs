//! Durable local music evidence inventory; this does not establish catalog coverage.
use super::audio::*;
use crate::{
    db::{write_document, Database, WriteTxn},
    library::{checked_file, is_link, library_root, path_key},
    models::{Job, LibraryAvailability, LocalizedMessage},
    service::{id, lock, now, source_signature},
    AppError, Engine, Result,
};
use notify::{RecursiveMode, Watcher};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
use tokio::sync::mpsc;
use ts_rs::TS;
use unicode_casefold::UnicodeCaseFold;

const FILES: &str = "music_library_files";
const STATE: &str = "music_library_state";
const WATCHED_RECOGNITION: &str = "music_watched_recognition";
const PAGE_SIZE: u32 = 100;
const FILE_LIMIT: usize = 10_000;

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicLibraryFile {
    pub id: String,
    pub path: String,
    pub size: f64,
    pub signature: String,
    pub availability: LibraryAvailability,
    pub checked_at: String,
    pub evidence: AudioEvidence,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicScanReport {
    pub revision: String,
    pub root: String,
    pub scanned_at: String,
    pub present: u32,
    pub missing: u32,
    pub unavailable: u32,
    pub read: u32,
    pub partial: u32,
    pub unsupported: u32,
    pub failed: u32,
    pub skipped_links: u32,
    pub visited: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicLibraryPage {
    pub files: Vec<MusicLibraryFile>,
    pub root: Option<String>,
    /// Reconcile the saved root after filesystem changes while the daemon runs.
    pub watching: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub recognize_watched: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub organize_watched: Option<bool>,
    pub last_scan: Option<MusicScanReport>,
    pub scan: Option<Job>,
    pub page: u32,
    pub pages: u32,
    pub total: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum MusicLibraryGroupBasis {
    Tags,
    Directory,
}

/// A reviewable evidence cluster, never a claim that an album is complete.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicLibraryGroup {
    pub id: String,
    pub title: Option<String>,
    pub artists: Vec<String>,
    pub directory: Option<String>,
    pub directories: u32,
    pub basis: MusicLibraryGroupBasis,
    /// Up to 100 ordinary files that the reviewed batch services can accept.
    pub file_ids: Vec<String>,
    pub total: u32,
    pub readable: u32,
    pub blocked: u32,
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicLibraryGroupPage {
    pub items: Vec<MusicLibraryGroup>,
    pub revision: Option<String>,
    pub page: u32,
    pub pages: u32,
    pub total: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct State {
    version: u32,
    report: Option<MusicScanReport>,
    job_id: Option<String>,
    #[serde(default)]
    watching: bool,
    #[serde(default)]
    recognize_watched: bool,
    #[serde(default)]
    watched_recognition_job: Option<String>,
    #[serde(default)]
    organize_watched: bool,
    #[serde(default)]
    watched_organization: Option<WatchedOrganization>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct WatchedOrganization {
    run_id: String,
    root: String,
    policy_revision: String,
    plan_id: Option<String>,
    #[serde(default)]
    tagging_plans: Vec<String>,
}
impl Default for State {
    fn default() -> Self {
        Self {
            version: 1,
            report: None,
            job_id: None,
            watching: false,
            recognize_watched: false,
            watched_recognition_job: None,
            organize_watched: false,
            watched_organization: None,
        }
    }
}
fn state_db(db: &Database) -> Result<State> {
    let value: State = db.get(STATE, "current")?.unwrap_or_default();
    if value.version != 1 {
        return Err(AppError::new(
            "music_library_version",
            "This music inventory needs a newer application version.",
        ));
    }
    Ok(value)
}

fn state_at(db: &Database, snapshot: &fjall::Snapshot) -> Result<State> {
    let value: State = db.get_at(snapshot, STATE, "current")?.unwrap_or_default();
    if value.version != 1 {
        return Err(AppError::new(
            "music_library_version",
            "This music inventory needs a newer application version.",
        ));
    }
    Ok(value)
}

fn state_tx(tx: &WriteTxn) -> Result<State> {
    let value: State = tx.get(STATE, "current")?.unwrap_or_default();
    if value.version != 1 {
        return Err(AppError::new(
            "music_library_version",
            "This music inventory needs a newer application version.",
        ));
    }
    Ok(value)
}
fn cancelled(flag: &AtomicBool) -> Result<()> {
    if flag.load(Ordering::Relaxed) {
        Err(AppError::new(
            "cancelled",
            "Music scan cancelled; the previous inventory is preserved.",
        ))
    } else {
        Ok(())
    }
}

fn group_value(value: &str) -> String {
    value
        .case_fold()
        .filter(|character| character.is_alphanumeric())
        .collect()
}

fn unique_text(values: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    values
        .into_iter()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .filter(|value| seen.insert(value.case_fold().collect::<String>()))
        .collect()
}

fn tag_values(file: &MusicLibraryFile, key: AudioTagKey) -> Vec<String> {
    unique_text(
        file.evidence
            .tags
            .iter()
            .filter(|tag| tag.key == key)
            .flat_map(|tag| tag.values.iter().cloned()),
    )
}

fn group_directory(file: &MusicLibraryFile) -> String {
    Path::new(&file.path)
        .parent()
        .unwrap_or(Path::new(""))
        .to_string_lossy()
        .into_owned()
}

fn group_reviewable(file: &MusicLibraryFile) -> bool {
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

struct GroupAccumulator {
    basis: MusicLibraryGroupBasis,
    title: Option<String>,
    artists: Vec<String>,
    directory: Option<String>,
    directories: std::collections::HashSet<String>,
    file_ids: Vec<String>,
    total: u32,
    readable: u32,
    blocked: u32,
    truncated: bool,
}

impl GroupAccumulator {
    fn new(
        basis: MusicLibraryGroupBasis,
        title: Option<String>,
        artists: Vec<String>,
        directory: String,
    ) -> Self {
        Self {
            basis,
            title,
            artists,
            directory: Some(directory),
            directories: std::collections::HashSet::new(),
            file_ids: Vec::new(),
            total: 0,
            readable: 0,
            blocked: 0,
            truncated: false,
        }
    }
}

pub(crate) fn candidate(path: &Path) -> bool {
    // Keep unsupported audio visible instead of mistaking it for an empty library.
    path.extension()
        .and_then(|v| v.to_str())
        .is_some_and(|value| {
            [
                "aac", "ac3", "amr", "caf", "cda", "dsf", "dff", "kar", "m4a", "mp1", "mp2", "mp3",
                "mid", "mod", "mka", "mpc", "nsf", "ogg", "pcm", "rmi", "s3m", "snd", "spx", "tak",
                "tta", "vqf", "wav", "wma", "aifc", "aiff", "alac", "adif", "adts", "ape", "flac",
                "midi", "opus", "sfalc", "mp4", "aif", "cue",
            ]
            .contains(&value.to_ascii_lowercase().as_str())
        })
}
fn failed_evidence(path: &Path) -> AudioEvidence {
    AudioEvidence {
        parser_version: PARSER_VERSION.into(),
        status: AudioReadStatus::Failed,
        tags: vec![],
        identity: AudioIdentity::default(),
        track: AudioPosition::default(),
        disc: AudioPosition::default(),
        properties: None,
        warnings: vec![],
        filename: AudioFilenameEvidence {
            source: AudioEvidenceSource::Filename,
            name: path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            directory: path
                .parent()
                .unwrap_or(Path::new(""))
                .to_string_lossy()
                .into_owned(),
        },
        cue: None,
    }
}

fn absent_availability(root: &Path, path: &Path) -> LibraryAvailability {
    let Ok(relative) = path.strip_prefix(root) else {
        return LibraryAvailability::Unavailable;
    };
    let mut current = root.to_path_buf();
    for component in relative.components() {
        if !matches!(component, std::path::Component::Normal(_)) {
            return LibraryAvailability::Unavailable;
        }
        current.push(component);
        match fs::symlink_metadata(&current) {
            Ok(meta) if is_link(&meta) => return LibraryAvailability::Unavailable,
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return LibraryAvailability::Missing
            }
            Err(_) => return LibraryAvailability::Unavailable,
        }
    }
    LibraryAvailability::Unavailable
}

pub(super) fn apply_cue(evidence: &mut AudioEvidence, name: &str, sheets: &[AudioCue]) {
    let mut matching = sheets.iter().filter_map(|sheet| {
        sheet
            .files
            .iter()
            .position(|reference| reference.name == name)
            .map(|index| (sheet, index as u32))
    });
    let Some((sheet, file_index)) = matching.next() else {
        return;
    };
    let mut tracks = sheet
        .tracks
        .iter()
        .filter(|track| track.file_index == file_index);
    let first = tracks.next();
    let invalid = first.is_none()
        || matching.any(|(other, _)| other != sheet)
        || first.into_iter().chain(tracks).any(|track| {
            evidence
                .properties
                .as_ref()
                .and_then(|value| value.duration_ms)
                .is_some_and(|duration| f64::from(track.start_frames) * 1000.0 / 75.0 >= duration)
        });
    evidence.status = AudioReadStatus::Partial;
    evidence.warnings.push(AudioWarning {
        code: if invalid {
            AudioWarningCode::CueInvalid
        } else {
            AudioWarningCode::CueLogicalTracks
        },
        field: None,
    });
    if invalid {
        return;
    }
    evidence.cue = Some(sheet.clone());
    let mut fill =
        |key, value: Option<&str>| {
            if let Some(value) = value.filter(|value| !value.trim().is_empty()) {
                if !evidence.tags.iter().any(|tag| {
                    tag.key == key && tag.values.iter().any(|text| !text.trim().is_empty())
                }) {
                    evidence.tags.push(AudioTag {
                        key,
                        values: vec![value.into()],
                        source: AudioEvidenceSource::Cue,
                        tag_type: "cue".into(),
                    });
                }
            }
        };
    fill(AudioTagKey::Album, sheet.title.as_deref());
    fill(AudioTagKey::AlbumArtists, sheet.performer.as_deref());
    if let Some(track) = first.filter(|_| sheet.kind == AudioCueKind::Tracks) {
        fill(AudioTagKey::Title, Some(&track.title));
        fill(
            AudioTagKey::Artists,
            track.performer.as_deref().or(sheet.performer.as_deref()),
        );
        fill(AudioTagKey::Isrc, track.isrc.as_deref());
        if evidence.track.numbers.is_empty() {
            evidence.track.numbers.push(track.number);
        }
    }
}

pub(super) fn split_cue(evidence: &AudioEvidence) -> Option<&AudioCue> {
    evidence
        .cue
        .as_ref()
        .filter(|cue| cue.kind == AudioCueKind::Tracks)
}

pub(super) fn blocks_automatic_music(evidence: &AudioEvidence, code: AudioWarningCode) -> bool {
    code.blocks_automatic_music()
        && !(code == AudioWarningCode::CueLogicalTracks && split_cue(evidence).is_some())
}

pub(super) fn verify_album_cues<'a>(
    root: &Path,
    directory: &Path,
    cues: impl Iterator<Item = &'a AudioCue>,
    flag: &AtomicBool,
) -> Result<()> {
    let invalid = || {
        AppError::new(
            "music_batch_scope",
            "The album directory contains an unsupported or changed CUE sheet.",
        )
    };
    let mut expected = Vec::new();
    for cue in cues {
        if !expected.contains(&cue) {
            expected.push(cue);
        }
    }
    let mut verified = vec![false; expected.len()];
    for (index, entry) in fs::read_dir(directory)?.enumerate() {
        cancelled(flag)?;
        if index >= 1024 {
            return Err(invalid());
        }
        let path = entry?.path();
        if path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("cue"))
        {
            if expected.is_empty() {
                return Err(invalid());
            }
            let path = checked_file(root, &path)?;
            let sheet = parse_cue_file(&path, flag)?;
            let index = expected
                .iter()
                .position(|cue| **cue == sheet)
                .ok_or_else(invalid)?;
            verified[index] = true;
        }
    }
    if verified.iter().any(|verified| !verified) {
        return Err(invalid());
    }
    Ok(())
}

struct Walker<'a> {
    root: &'a Path,
    flag: &'a AtomicBool,
    single_file: bool,
    cue_enabled: bool,
    started: Instant,
    files: Vec<MusicLibraryFile>,
    cues: HashMap<String, Vec<AudioCue>>,
    visited: u32,
    skipped_links: u32,
    checked_at: String,
}
impl Walker<'_> {
    fn walk(&mut self, path: &Path, depth: u32) -> Result<()> {
        cancelled(self.flag)?;
        self.visited += 1;
        if depth > 32 || self.visited > 100_000 || self.started.elapsed() > Duration::from_secs(600)
        {
            return Err(AppError::new("music_library_limit", "Music scan exceeds its entry, directory depth or time limit. Choose a smaller directory."));
        }
        let meta = fs::symlink_metadata(path)?;
        if self.single_file && (is_link(&meta) || !meta.is_file()) {
            return Err(AppError::new(
                "source_changed",
                "The selected music file changed before scanning. Choose the source again.",
            ));
        }
        if is_link(&meta) {
            self.skipped_links += 1;
            return Ok(());
        }
        if meta.is_dir() {
            for entry in fs::read_dir(path)? {
                self.walk(&entry?.path(), depth + 1)?;
            }
        } else if meta.is_file() && candidate(path) {
            let cue = path
                .extension()
                .is_some_and(|value| value.eq_ignore_ascii_case("cue"));
            if cue && !self.cue_enabled {
                if self.single_file {
                    return Err(AppError::new(
                        "configuration",
                        "Enable CUE reading to scan a CUE sheet.",
                    ));
                }
                return Ok(());
            }
            if self.files.len() >= FILE_LIMIT {
                return Err(AppError::new(
                    "music_library_limit",
                    "Choose a music directory with at most 10,000 audio files.",
                ));
            }
            let original = checked_file(self.root, path)?;
            let signature = source_signature(&original)?;
            let key = path_key(&original);
            let text = original
                .to_str()
                .ok_or_else(|| {
                    AppError::new(
                        "filesystem",
                        "A music filename cannot be represented as Unicode.",
                    )
                })?
                .to_string();
            let (evidence, availability) = if cue {
                let mut evidence = failed_evidence(path);
                match super::audio::parse_cue_file(&original, self.flag) {
                    Ok(parsed) => {
                        evidence.status = AudioReadStatus::Partial;
                        if let Some(title) = &parsed.title {
                            evidence.tags.push(AudioTag {
                                key: AudioTagKey::Album,
                                values: vec![title.clone()],
                                source: AudioEvidenceSource::Cue,
                                tag_type: "cue".into(),
                            });
                        }
                        if let Some(performer) = &parsed.performer {
                            evidence.tags.push(AudioTag {
                                key: AudioTagKey::AlbumArtists,
                                values: vec![performer.clone()],
                                source: AudioEvidenceSource::Cue,
                                tag_type: "cue".into(),
                            });
                        }
                        evidence.warnings.push(AudioWarning {
                            code: AudioWarningCode::CueLogicalTracks,
                            field: None,
                        });
                        self.cues
                            .entry(path_key(path.parent().unwrap_or(self.root)))
                            .or_default()
                            .push(parsed.clone());
                        evidence.cue = Some(parsed);
                    }
                    Err(error) if error.code == "cancelled" => return Err(error),
                    Err(error) => {
                        evidence.status = AudioReadStatus::Unsupported;
                        evidence.warnings.push(AudioWarning {
                            code: if error.code == "cue_limit" {
                                AudioWarningCode::CueLimit
                            } else {
                                AudioWarningCode::CueInvalid
                            },
                            field: None,
                        });
                    }
                }
                (evidence, LibraryAvailability::Present)
            } else {
                match super::audio::probe(&original, self.flag) {
                    Ok(evidence) => (evidence, LibraryAvailability::Present),
                    Err(error) if error.code == "cancelled" => return Err(error),
                    Err(_) => (failed_evidence(path), LibraryAvailability::Unavailable),
                }
            };
            // No changed or redirected source is allowed into a published snapshot.
            if checked_file(self.root, path)? != original
                || source_signature(&original)? != signature
            {
                return Err(AppError::new(
                    "source_changed",
                    "An audio file changed during scanning. Scan again.",
                ));
            }
            self.files.push(MusicLibraryFile {
                id: hex::encode(Sha256::digest(key.as_bytes())),
                path: text,
                size: meta.len() as f64,
                signature,
                availability,
                checked_at: self.checked_at.clone(),
                evidence,
            });
        }
        Ok(())
    }
}

impl Engine {
    pub fn music_library(&self, requested_page: u32) -> Result<MusicLibraryPage> {
        let page = super::page(requested_page)?;
        // Publication commits the files, report, and job state together. Read
        // all three from one snapshot so a page never mixes revisions.
        let snapshot = self.db.read_tx();
        let state = state_at(&self.db, &snapshot)?;
        let mut files: Vec<MusicLibraryFile> = self.db.list_at(&snapshot, FILES)?;
        files.sort_by(|a, b| a.path.cmp(&b.path).then_with(|| a.id.cmp(&b.id)));
        let total = files.len() as u32;
        let start = ((page - 1) * PAGE_SIZE) as usize;
        let files = files
            .into_iter()
            .skip(start)
            .take(PAGE_SIZE as usize)
            .collect();
        let scan = state
            .job_id
            .as_ref()
            .map(|id| self.db.get_at(&snapshot, "jobs", id))
            .transpose()?
            .flatten();
        let root = state.report.as_ref().map(|report| report.root.clone());
        Ok(MusicLibraryPage {
            files,
            root,
            watching: state.watching,
            recognize_watched: Some(state.recognize_watched),
            organize_watched: Some(state.organize_watched),
            last_scan: state.report,
            scan,
            page,
            pages: total.div_ceil(PAGE_SIZE).max(1),
            total,
        })
    }

    /// Group present audio evidence into reviewable album candidates. This is
    /// deliberately weaker than catalog identity: tag or directory grouping
    /// never proves complete coverage or authorizes automatic processing.
    pub fn music_library_groups(&self, requested_page: u32) -> Result<MusicLibraryGroupPage> {
        const GROUP_PAGE_SIZE: u32 = 20;
        let page = super::page(requested_page)?;
        let snapshot = state_db(&self.db)?;
        let items = groups(self.db.list(FILES)?, false);
        let total = items.len() as u32;
        let offset = (page - 1) * GROUP_PAGE_SIZE;
        let items = items
            .into_iter()
            .skip(offset as usize)
            .take(GROUP_PAGE_SIZE as usize)
            .collect();
        Ok(MusicLibraryGroupPage {
            items,
            revision: snapshot.report.map(|report| report.revision),
            page,
            pages: total.div_ceil(GROUP_PAGE_SIZE).max(1),
            total,
        })
    }
}

fn unique_group_key<'a>(keys: Option<&HashSet<&'a str>>) -> Option<&'a str> {
    let keys = keys.filter(|keys| keys.len() == 1)?;
    keys.iter().next().copied()
}

fn preferred_music_identity<'a>(
    edition: Option<&'a str>,
    album: Option<&'a str>,
    editions_by_album: &HashMap<&'a str, HashSet<&'a str>>,
) -> Option<&'a str> {
    edition.or_else(|| {
        album.map(|album| unique_group_key(editions_by_album.get(album)).unwrap_or(album))
    })
}

struct MusicGroupCandidate {
    file: MusicLibraryFile,
    directory: String,
    directory_key: String,
    album: Option<String>,
    artists: Vec<String>,
    image_key: Option<String>,
    edition: Option<String>,
    release_group: Option<String>,
    tag_key: Option<String>,
}

fn groups(mut files: Vec<MusicLibraryFile>, watched: bool) -> Vec<MusicLibraryGroup> {
    files.sort_by(|a, b| a.id.cmp(&b.id));

    let mut album_credits = HashMap::<String, Vec<Vec<String>>>::new();
    if watched {
        for file in &files {
            if file.availability != LibraryAvailability::Present {
                continue;
            }
            let albums = tag_values(file, AudioTagKey::Album);
            let artists = tag_values(file, AudioTagKey::AlbumArtists);
            if let [album] = albums.as_slice() {
                if !artists.is_empty() {
                    let credits = album_credits.entry(group_value(album)).or_default();
                    if !credits.iter().any(|credit| {
                        credit
                            .iter()
                            .map(|name| group_value(name))
                            .eq(artists.iter().map(|name| group_value(name)))
                    }) {
                        credits.push(artists);
                    }
                }
            }
        }
    }
    let cue_directories = files
        .iter()
        .filter(|file| {
            Path::new(&file.path)
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("cue"))
                && (!watched || split_cue(&file.evidence).is_none())
                || file
                    .evidence
                    .warnings
                    .iter()
                    .any(|warning| blocks_automatic_music(&file.evidence, warning.code))
        })
        .map(|file| path_key(Path::new(&group_directory(file))))
        .collect::<std::collections::HashSet<_>>();
    let candidates = files
        .into_iter()
        .filter(|file| {
            file.availability == LibraryAvailability::Present
                && !Path::new(&file.path)
                    .extension()
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("cue"))
        })
        .map(|file| {
            let directory = group_directory(&file);
            let directory_key = path_key(Path::new(&directory));
            let albums = tag_values(&file, AudioTagKey::Album);
            let album = (albums.len() == 1).then(|| albums[0].clone());
            let mut artists = tag_values(&file, AudioTagKey::AlbumArtists);
            if artists.is_empty() {
                if let Some([credit]) = album
                    .as_ref()
                    .and_then(|album| album_credits.get(&group_value(album)))
                    .map(Vec::as_slice)
                {
                    artists.clone_from(credit);
                }
            }
            if artists.is_empty() {
                artists = tag_values(&file, AudioTagKey::Artists);
            }
            let artist_keys = {
                let mut keys = artists
                    .iter()
                    .map(|artist| group_value(artist))
                    .collect::<Vec<_>>();
                keys.sort();
                keys.dedup();
                keys
            };
            let tag_group = album
                .as_ref()
                .zip((!artist_keys.is_empty()).then_some(()))
                .map(|(album, _)| format!("tags:{}|{}", group_value(album), artist_keys.join("|")));
            let explicit_edition = match file.evidence.identity.release_ids.as_slice() {
                [id] => uuid::Uuid::parse_str(id)
                    .ok()
                    .map(|id| format!("release:{id}")),
                _ => None,
            };
            let explicit_album = match file.evidence.identity.release_group_ids.as_slice() {
                [id] if watched => uuid::Uuid::parse_str(id)
                    .ok()
                    .map(|id| format!("release-group:{id}")),
                _ => None,
            };
            let image = watched
                && file
                    .evidence
                    .cue
                    .as_ref()
                    .is_some_and(|cue| cue.kind == AudioCueKind::Image);
            let image_key = image.then(|| format!("cue:{}", file.id));
            MusicGroupCandidate {
                file,
                directory,
                directory_key,
                album,
                artists,
                image_key,
                edition: explicit_edition,
                release_group: explicit_album,
                tag_key: tag_group,
            }
        })
        .collect::<Vec<_>>();
    let mut editions_by_album = HashMap::<&str, HashSet<&str>>::new();
    if watched {
        for candidate in &candidates {
            if let (None, Some(edition), Some(album)) = (
                &candidate.image_key,
                &candidate.edition,
                &candidate.release_group,
            ) {
                editions_by_album.entry(album).or_default().insert(edition);
            }
        }
    }
    let mut identities_by_tags = HashMap::<&str, HashSet<&str>>::new();
    if watched {
        for candidate in &candidates {
            if let (None, Some(tags), Some(identity)) = (
                &candidate.image_key,
                &candidate.tag_key,
                preferred_music_identity(
                    candidate.edition.as_deref(),
                    candidate.release_group.as_deref(),
                    &editions_by_album,
                ),
            ) {
                identities_by_tags.entry(tags).or_default().insert(identity);
            }
        }
    }
    let mut groups = HashMap::<String, GroupAccumulator>::new();
    for MusicGroupCandidate {
        file,
        directory,
        directory_key,
        album,
        artists,
        image_key,
        edition,
        release_group,
        tag_key,
    } in &candidates
    {
        let image = image_key.is_some();
        let (key, basis) = image_key
            .as_deref()
            .or(preferred_music_identity(
                edition.as_deref(),
                release_group.as_deref(),
                &editions_by_album,
            ))
            .or_else(|| {
                tag_key
                    .as_deref()
                    .and_then(|key| unique_group_key(identities_by_tags.get(key)).or(Some(key)))
            })
            .map(str::to_owned)
            .map_or_else(
                || {
                    (
                        format!(
                            "directory:{directory_key}|{}",
                            album.as_deref().map(group_value).unwrap_or_default()
                        ),
                        MusicLibraryGroupBasis::Directory,
                    )
                },
                |key| (key, MusicLibraryGroupBasis::Tags),
            );
        let group = groups.entry(key).or_insert_with(|| {
            GroupAccumulator::new(
                basis,
                album.clone(),
                artists.iter().take(16).cloned().collect(),
                directory.clone(),
            )
        });
        if group.title.is_none() {
            group.title.clone_from(album);
        }
        for artist in artists {
            let normalized = artist.case_fold().collect::<String>();
            if group.artists.len() < 16
                && !group
                    .artists
                    .iter()
                    .any(|value| value.case_fold().collect::<String>() == normalized)
            {
                group.artists.push(artist.clone());
            }
        }
        group.directories.insert(directory_key.clone());
        group.total += 1;
        if matches!(
            file.evidence.status,
            AudioReadStatus::Read | AudioReadStatus::Partial
        ) {
            group.readable += 1;
        }
        if (group_reviewable(file) && !cue_directories.contains(directory_key))
            || (image && file.evidence.properties.is_some())
        {
            if group.file_ids.len() < 100 {
                group.file_ids.push(file.id.clone());
            } else {
                group.truncated = true;
            }
        } else {
            group.blocked += 1;
        }
    }
    let mut items = groups
        .into_iter()
        .map(|(key, group)| MusicLibraryGroup {
            id: hex::encode(Sha256::digest(key.as_bytes())),
            title: group.title,
            artists: group.artists,
            directory: group.directory,
            directories: group.directories.len() as u32,
            basis: group.basis,
            file_ids: group.file_ids,
            total: group.total,
            readable: group.readable,
            blocked: group.blocked,
            truncated: group.truncated,
        })
        .collect::<Vec<_>>();
    items.sort_by_key(|item| {
        (
            item.title
                .as_deref()
                .unwrap_or_default()
                .case_fold()
                .collect::<String>(),
            item.directory.clone().unwrap_or_default(),
            item.id.clone(),
        )
    });
    items
}

impl Engine {
    /// Enable or disable daemon reconciliation of the last successfully
    /// scanned music root.
    pub fn set_music_library_watching(&self, enabled: bool) -> Result<MusicLibraryPage> {
        self.save_music_library_watching(enabled, None)
    }

    pub fn save_music_library_watching(
        &self,
        enabled: bool,
        recognize: Option<bool>,
    ) -> Result<MusicLibraryPage> {
        self.save_music_library_watch_options(enabled, recognize, None)
    }

    pub(crate) fn save_music_library_watch_options(
        &self,
        enabled: bool,
        recognize: Option<bool>,
        organize: Option<bool>,
    ) -> Result<MusicLibraryPage> {
        let policy = self.music_processing_policy()?;
        self.db.write_once(|tx| {
            let mut snapshot = state_tx(tx)?;
            if enabled {
                let root = snapshot.report.as_ref().map(|report| report.root.as_str());
                let root = root.ok_or_else(|| {
                    AppError::new(
                        "configuration",
                        "Scan a music directory successfully before enabling its watcher.",
                    )
                })?;
                library_root(root)?;
            }
            snapshot.watching = enabled;
            if let Some(recognize) = recognize {
                snapshot.recognize_watched = recognize;
            }
            if let Some(organize) = organize {
                if organize && (!enabled || !snapshot.recognize_watched || !policy.policy.enabled ||
                    snapshot.report.as_ref().is_none_or(|report| !policy.policy.source_roots.contains(&report.root))) {
                    return Err(AppError::new("music_processing_policy",
                        "Enable watched album identification and music processing for this source folder."));
                }
                snapshot.organize_watched = organize;
            }
            if !snapshot.recognize_watched || !snapshot.watching {
                snapshot.organize_watched = false;
            }
            if !snapshot.organize_watched {
                snapshot.watched_organization = None;
            }
            write_document(tx, STATE, "current", &snapshot)
        })?;
        self.emit("music_library", "Music library watching updated");
        self.music_library(1)
    }

    fn music_library_watch_root(&self) -> Result<Option<PathBuf>> {
        let snapshot = state_db(&self.db)?;
        if !snapshot.watching {
            return Ok(None);
        }
        let root = snapshot.report.as_ref().map(|report| report.root.as_str());
        let root = root.ok_or_else(|| {
            AppError::new(
                "configuration",
                "The watched music directory has no successful scan.",
            )
        })?;
        library_root(root).map(Some)
    }

    async fn organize_watched_group(
        self: &Arc<Self>,
        pending: WatchedOrganization,
    ) -> Result<bool> {
        use super::{
            lyrics::MusicLyricsPolicy,
            organization::{
                self, MusicOrganizationEntryState, MusicOrganizationKind, MusicOrganizationState,
            },
            recognition::MusicBatchRecognitionStatus,
            tagging::{self, MusicTagPolicy, MusicTaggingCoverSource, MusicTaggingState},
        };
        let policy = self.music_processing_policy()?;
        let run = self.music_batch_recognition(&pending.run_id)?;
        if run.status == MusicBatchRecognitionStatus::Running {
            return Ok(true);
        }
        let finish = |plan_id: Option<String>| self.update_watched_organization(&pending, plan_id);
        if run.status != MusicBatchRecognitionStatus::Matched
            || policy.revision != pending.policy_revision
            || !policy.policy.enabled
            || !policy.policy.source_roots.contains(&pending.root)
        {
            finish(None)?;
            return Ok(false);
        }
        let Some(edition) = run.selected else {
            finish(None)?;
            return Ok(false);
        };
        let image = matches!(run.files.as_slice(), [file] if file.binding.as_ref().is_some_and(|binding| binding.cue_track_number.is_some() && binding.candidate.release.id == edition.release.id));
        let unique: std::collections::HashSet<_> = run
            .files
            .iter()
            .filter_map(|file| {
                let binding = file.binding.as_ref()?;
                (binding.cue_track_number.is_none()
                    && binding.candidate.release.id == edition.release.id)
                    .then_some(&binding.candidate.track.id)
            })
            .collect();
        if !image
            && (unique.is_empty()
                || unique.len() != run.files.len()
                || edition.release.track_count != Some(unique.len() as u32))
        {
            finish(None)?;
            return Ok(false);
        }
        let mut pending = pending;
        let plan = if let Some(plan_id) = &pending.plan_id {
            self.music_organization_plan(plan_id)?
        } else {
            let preview = self
                .preview_music_organization(
                    run.files.into_iter().map(|file| file.file_id).collect(),
                    &policy.policy.destination_root,
                    &policy.policy.template,
                    policy.policy.include_companions,
                )
                .await;
            let plan = match preview {
                Ok(plan) => plan,
                Err(error) if error.code == "busy" => return Ok(true),
                Err(error) => {
                    self.update_watched_organization(&pending, None)?;
                    return Err(error);
                }
            };
            if plan.release_id != edition.release.id {
                self.update_watched_organization(&pending, None)?;
                return Ok(false);
            }
            if !self.update_watched_organization(&pending, Some(plan.id.clone()))? {
                return Ok(false);
            }
            pending.plan_id = Some(plan.id.clone());
            plan
        };
        if plan.state == MusicOrganizationState::Running {
            return Ok(true);
        }
        if plan.state == MusicOrganizationState::Preview
            && plan.can_execute
            && plan.release_id == edition.release.id
            && self.music_processing_policy()?.revision == pending.policy_revision
            && self.update_watched_organization(&pending, Some(plan.id.clone()))?
        {
            self.execute_music_organization(&plan.id, true).await?;
            return Ok(true);
        }
        if plan.state != MusicOrganizationState::Completed {
            self.update_watched_organization(&pending, None)?;
            return Ok(false);
        }
        if !image && policy.policy.tag_policy != MusicTagPolicy::Skip {
            let destinations: Vec<_> = plan
                .entries
                .iter()
                .filter(|entry| {
                    entry.kind == MusicOrganizationKind::Audio
                        && entry.state == MusicOrganizationEntryState::Completed
                })
                .map(|entry| entry.id.clone())
                .collect();
            for (index, chunk) in destinations.chunks(20).enumerate() {
                if self.music_processing_policy()?.revision != pending.policy_revision {
                    break;
                }
                let tagging = if let Some(id) = pending.tagging_plans.get(index) {
                    self.music_tagging_plan(id)?
                } else {
                    let tagging = match self
                        .preview_music_tagging(
                            chunk.to_vec(),
                            policy.policy.tag_policy,
                            MusicTagPolicy::Skip,
                            MusicTaggingCoverSource::Local,
                            None,
                        )
                        .await
                    {
                        Ok(tagging) => tagging,
                        Err(error) if error.code == "busy" => return Ok(true),
                        Err(error) => {
                            self.update_watched_organization(&pending, None)?;
                            return Err(error);
                        }
                    };
                    let mut next = pending.clone();
                    next.tagging_plans.push(tagging.id.clone());
                    if !self.replace_watched_organization(&pending, Some(next.clone()))? {
                        return Ok(false);
                    }
                    pending = next;
                    tagging
                };
                match tagging.state {
                    MusicTaggingState::Completed => {}
                    MusicTaggingState::Running => return Ok(true),
                    state
                        if tagging.can_execute
                            && (state == MusicTaggingState::Preview
                                || (state == MusicTaggingState::ReviewRequired
                                    && tagging
                                        .job
                                        .as_ref()
                                        .is_some_and(|job| job.state == "interrupted"))) =>
                    {
                        if self.music_processing_policy()?.revision == pending.policy_revision
                            && state_db(&self.db)?.watched_organization.as_ref() == Some(&pending)
                        {
                            match self
                                .execute_music_tagging(&tagging.id, &tagging.revision, true)
                                .await
                            {
                                Ok(_) => return Ok(true),
                                Err(error) if error.code == "busy" => return Ok(true),
                                Err(error) => {
                                    self.update_watched_organization(&pending, None)?;
                                    return Err(error);
                                }
                            }
                        }
                        return Ok(false);
                    }
                    _ => {
                        self.update_watched_organization(&pending, None)?;
                        return Ok(false);
                    }
                }
            }
        }
        let lyrics = self.settings()?.music_lyrics_policy;
        if !image && lyrics != MusicLyricsPolicy::Skip {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(120);
            let flag = AtomicBool::new(false);
            let check_policy = || {
                let state = state_db(&self.db)?;
                if state.watched_organization.as_ref() != Some(&pending)
                    || self.music_processing_policy()?.revision != pending.policy_revision
                    || self.settings()?.music_lyrics_policy != lyrics
                {
                    return Err(AppError::new(
                        "music_processing_changed",
                        "The watched music processing configuration changed.",
                    ));
                }
                Ok(())
            };
            for entry in plan.entries.iter().filter(|entry| {
                entry.kind == MusicOrganizationKind::Audio
                    && entry.state == MusicOrganizationEntryState::Completed
            }) {
                if tokio::time::Instant::now() >= deadline || check_policy().is_err() {
                    break;
                }
                let trusted = match organization::trusted_destination(self, &entry.id).and_then(
                    |trusted| {
                        tagging::verify_current_destination(self, &trusted, &flag)?;
                        Ok(trusted)
                    },
                ) {
                    Ok(trusted) => trusted,
                    Err(error) => {
                        tracing::debug!(code = %error.code, "Watched music destination could not be verified");
                        continue;
                    }
                };
                if let Err(error) = self
                    .scrape_organized_music_lyrics(&trusted, lyrics, deadline, &flag, check_policy)
                    .await
                {
                    if matches!(
                        error.code.as_str(),
                        "source_changed" | "music_processing_changed"
                    ) {
                        break;
                    }
                    tracing::debug!(code = %error.code, "Watched music lyric lookup did not finish");
                }
            }
        }
        if policy.policy.refresh_media_servers
            && self.music_processing_policy()?.revision == pending.policy_revision
            && state_db(&self.db)?.watched_organization.as_ref() == Some(&pending)
            && self.has_media_servers()?
        {
            if let Err(error) = self.refresh_library().await {
                tracing::warn!(code = %error.code, "Watched album media-server refresh failed");
            }
        }
        self.update_watched_organization(&pending, None)?;
        Ok(false)
    }

    fn update_watched_organization(
        &self,
        expected: &WatchedOrganization,
        plan_id: Option<String>,
    ) -> Result<bool> {
        let replacement = plan_id.map(|plan_id| WatchedOrganization {
            plan_id: Some(plan_id),
            ..expected.clone()
        });
        self.replace_watched_organization(expected, replacement)
    }

    fn replace_watched_organization(
        &self,
        expected: &WatchedOrganization,
        replacement: Option<WatchedOrganization>,
    ) -> Result<bool> {
        self.db.write_once(|tx| {
            let mut state = state_tx(tx)?;
            if !state.watching
                || !state.organize_watched
                || state
                    .report
                    .as_ref()
                    .is_none_or(|report| report.root != expected.root)
                || state.watched_organization.as_ref() != Some(expected)
            {
                return Ok(false);
            }
            state.watched_organization = replacement;
            write_document(tx, STATE, "current", &state)?;
            Ok(true)
        })
    }

    async fn recognize_watched_group(self: &Arc<Self>, root: &Path) -> Result<bool> {
        let state = state_db(&self.db)?;
        if !state.watching
            || !state.recognize_watched
            || state
                .report
                .as_ref()
                .is_none_or(|report| Path::new(&report.root) != root)
        {
            return Ok(false);
        }
        if let Some(pending) = state.watched_organization.clone() {
            if pending.root == root.to_string_lossy()
                && self.organize_watched_group(pending).await?
            {
                return Ok(true);
            }
        }
        for id in [state.job_id, state.watched_recognition_job]
            .into_iter()
            .flatten()
        {
            if self
                .db
                .get::<Job>("jobs", &id)?
                .is_some_and(|job| matches!(job.state.as_str(), "queued" | "running"))
            {
                return Ok(true);
            }
        }
        let files: Vec<MusicLibraryFile> = self.db.list(FILES)?;
        let signatures: HashMap<_, _> = files
            .iter()
            .map(|file| {
                let signature = if let Some(cue) = &file.evidence.cue {
                    hex::encode(Sha256::digest(serde_json::to_vec(&(&file.signature, cue))?))
                } else {
                    file.signature.clone()
                };
                Ok((file.id.clone(), signature))
            })
            .collect::<Result<_>>()?;
        let edition = |file: &MusicLibraryFile| match file.evidence.identity.release_ids.as_slice()
        {
            [id] => uuid::Uuid::parse_str(id).ok(),
            _ => None,
        };
        let mut by_directory = Vec::new();
        let mut release_directories = HashMap::<_, HashSet<_>>::new();
        for file in files {
            let path = Path::new(&file.path);
            if path.starts_with(root) {
                let directory = super::recognition::album_directory(path, root)?;
                let release = edition(&file);
                if let Some(release) = release {
                    release_directories
                        .entry(release)
                        .or_default()
                        .insert(directory.clone());
                }
                by_directory.push((directory, release, file));
            }
        }
        let mut albums = std::collections::BTreeMap::<_, Vec<MusicLibraryFile>>::new();
        for (directory, release, file) in by_directory {
            let shared_release = release.filter(|id| release_directories[id].len() > 1);
            let scope = shared_release.map_or(directory, |_| root.to_path_buf());
            albums
                .entry((scope, shared_release))
                .or_default()
                .push(file);
        }
        for ((directory, release), group) in albums
            .into_iter()
            .flat_map(|(scope, files)| {
                groups(files, true)
                    .into_iter()
                    .map(move |group| (scope.clone(), group))
            })
            .filter(|(_, group)| {
                group.basis == MusicLibraryGroupBasis::Tags
                    && group.blocked == 0
                    && !group.truncated
                    && !group.file_ids.is_empty()
            })
        {
            let scope = path_key(&directory);
            let group_id = match release {
                Some(release) => {
                    hex::encode(Sha256::digest(format!("{scope}\0{release}\0{}", group.id)))
                }
                None => hex::encode(Sha256::digest(format!("{scope}\0{}", group.id))),
            };
            let fingerprint = hex::encode(Sha256::digest(serde_json::to_vec(
                &group
                    .file_ids
                    .iter()
                    .map(|id| (id, signatures.get(id)))
                    .collect::<Vec<_>>(),
            )?));
            let previous = self.db.get::<String>(WATCHED_RECOGNITION, &group_id)?;
            let legacy = self.db.get::<String>(WATCHED_RECOGNITION, &group.id)?;
            if [previous.as_deref(), legacy.as_deref()].contains(&Some(&fingerprint)) {
                continue;
            }
            let current = state_db(&self.db)?;
            if !current.watching
                || !current.recognize_watched
                || current.report.as_ref().map(|report| &report.revision)
                    != state.report.as_ref().map(|report| &report.revision)
            {
                return Ok(false);
            }
            let run = match self.recognize_music_batch(group.file_ids).await {
                Ok(run) => run,
                Err(error) if error.code == "music_batch_scope" => continue,
                Err(error) => return Err(error),
            };
            let policy = self.music_processing_policy()?;
            self.db.write(|tx| {
                let mut snapshot = state_tx(tx)?;
                snapshot.watched_recognition_job = Some(run.job.id.clone());
                if snapshot.organize_watched
                    && policy.policy.enabled
                    && snapshot.report.as_ref().is_some_and(|report| {
                        Path::new(&report.root) == root
                            && policy.policy.source_roots.contains(&report.root)
                    })
                {
                    snapshot.watched_organization = Some(WatchedOrganization {
                        run_id: run.id.clone(),
                        root: root.to_string_lossy().into_owned(),
                        policy_revision: policy.revision.clone(),
                        plan_id: None,
                        tagging_plans: Vec::new(),
                    });
                }
                write_document(tx, STATE, "current", &snapshot)?;
                tx.put(WATCHED_RECOGNITION, &group_id, &fingerprint)
            })?;
            return Ok(true);
        }
        Ok(false)
    }

    /// Keep the audio evidence inventory synchronized with the opted-in saved
    /// root. Filesystem notifications coalesce into the existing scanner; the
    /// periodic fallback covers network filesystems with unreliable events.
    pub async fn run_music_library_watcher(self: Arc<Self>) {
        let (events, mut incoming) = mpsc::channel(256);
        let callback = move |event| {
            let _ = events.try_send(event);
        };
        let mut watcher = match notify::recommended_watcher(callback) {
            Ok(watcher) => watcher,
            Err(error) => {
                tracing::warn!(%error, "Music library watcher could not start");
                return;
            }
        };
        let mut watched: Option<PathBuf> = None;
        let mut configuration_tick = tokio::time::interval(Duration::from_secs(2));
        let mut fallback_tick = tokio::time::interval(Duration::from_secs(30));
        fallback_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        fallback_tick.tick().await;
        let mut recognition_turn = true;
        loop {
            let requested = match self.music_library_watch_root() {
                Ok(root) => root,
                Err(error) => {
                    tracing::warn!(code=%error.code, "Music library watcher state unavailable");
                    None
                }
            };
            if requested != watched {
                if let Some(previous) = watched.take() {
                    if let Err(error) = watcher.unwatch(&previous) {
                        tracing::debug!(%error, path=%previous.display(), "Music library watcher unwatch deferred");
                    }
                }
                if let Some(path) = requested {
                    match watcher.watch(&path, RecursiveMode::Recursive) {
                        Ok(()) => {
                            tracing::info!(path=%path.display(), "Music library watcher enabled");
                            watched = Some(path.clone());
                            if let Err(error) =
                                self.scan_music_library(&path.to_string_lossy()).await
                            {
                                if error.code != "busy" {
                                    tracing::warn!(code=%error.code, "Initial watched music scan deferred");
                                }
                            }
                        }
                        Err(error) => {
                            tracing::warn!(%error, path=%path.display(), "Music library watcher could not watch directory");
                        }
                    }
                }
            }
            if watched.is_none() {
                configuration_tick.tick().await;
                continue;
            }
            let event = tokio::select! {
                event = incoming.recv() => event,
                _ = configuration_tick.tick() => continue,
                _ = fallback_tick.tick() => {
                    if let Some(path) = watched.as_ref() {
                        if recognition_turn {
                            recognition_turn = false;
                            match self.recognize_watched_group(path).await {
                                Ok(true) => continue,
                                Ok(false) => {}
                                Err(error) => tracing::debug!(code=%error.code, "Watched music recognition deferred"),
                            }
                        } else {
                            recognition_turn = true;
                        }
                        if let Err(error) = self.scan_music_library(&path.to_string_lossy()).await {
                            if error.code != "busy" {
                                tracing::warn!(code=%error.code, "Periodic watched music scan deferred");
                            }
                        }
                    }
                    continue;
                }
            };
            let Some(event) = event else {
                return;
            };
            match event {
                Ok(event) if matches!(event.kind, notify::EventKind::Access(_)) => continue,
                Ok(_) => {}
                Err(error) => {
                    tracing::debug!(%error, "Music library watcher reported a filesystem event error");
                    continue;
                }
            }
            // Coalesce downloader, editor, and move bursts into one snapshot.
            tokio::time::sleep(Duration::from_millis(750)).await;
            while incoming.try_recv().is_ok() {}
            if let Some(path) = watched.as_ref() {
                if let Err(error) = self.scan_music_library(&path.to_string_lossy()).await {
                    if error.code != "busy" {
                        tracing::warn!(code=%error.code, "Automatic watched music scan deferred");
                    }
                }
            }
        }
    }

    pub async fn scan_music_library(self: &Arc<Self>, path: &str) -> Result<Job> {
        self.scan_music_library_with_cancel(path, Arc::new(AtomicBool::new(false)))
            .await
    }

    pub(crate) async fn scan_music_library_with_cancel(
        self: &Arc<Self>,
        path: &str,
        flag: Arc<AtomicBool>,
    ) -> Result<Job> {
        cancelled(&flag)?;
        // An explicit root is independent of movie/TV organization settings.
        let root = library_root(path)?;
        self.start_music_scan(root.clone(), root, true, flag).await
    }

    /// Scan a downloaded directory or one explicitly selected audio file. A
    /// single-file snapshot never discovers or reconciles its siblings.
    pub(crate) async fn scan_music_source_with_cancel(
        self: &Arc<Self>,
        path: &str,
        flag: Arc<AtomicBool>,
    ) -> Result<Job> {
        cancelled(&flag)?;
        let selected = Path::new(path);
        if !selected.is_absolute() {
            return Err(AppError::new(
                "configuration",
                "Choose an absolute music file or directory.",
            ));
        }
        let meta = fs::symlink_metadata(selected)?;
        if is_link(&meta) {
            return Err(AppError::new(
                "unsafe_path",
                "Music sources cannot be linked files or directories.",
            ));
        }
        if meta.is_dir() {
            return self.scan_music_library_with_cancel(path, flag).await;
        }
        if !meta.is_file() || !candidate(selected) {
            return Err(AppError::new(
                "configuration",
                "Choose an ordinary audio file or a music directory.",
            ));
        }
        let parent = selected.parent().ok_or_else(|| {
            AppError::new("configuration", "The music source has no parent directory.")
        })?;
        let root = library_root(&parent.to_string_lossy())?;
        let source =
            root.join(selected.file_name().ok_or_else(|| {
                AppError::new("configuration", "The music source has no filename.")
            })?);
        let source = checked_file(&root, &source)?;
        self.start_music_scan(root, source, false, flag).await
    }

    async fn start_music_scan(
        self: &Arc<Self>,
        root: PathBuf,
        source: PathBuf,
        reconcile: bool,
        flag: Arc<AtomicBool>,
    ) -> Result<Job> {
        cancelled(&flag)?;
        let permit = self
            .music_scan_gate
            .clone()
            .try_acquire_owned()
            .map_err(|_| AppError::new("busy", "Another music scan is running."))?;
        let job = Job {
            id: id(),
            kind: "music_scan".into(),
            title: source.to_string_lossy().into_owned(),
            state: "running".into(),
            detail: String::new(),
            localized_detail: None,
            created_at: now(),
            subscription_search: None,
        };
        lock(&self.cancellations)?.insert(job.id.clone(), flag.clone());
        let started = (|| -> Result<()> {
            cancelled(&flag)?;
            self.db.write_once(|tx| {
                let mut snapshot = state_tx(tx)?;
                if let Some(active) = snapshot
                    .job_id
                    .as_ref()
                    .map(|id| tx.get::<Job>("jobs", id))
                    .transpose()?
                    .flatten()
                {
                    if ["queued", "running"].contains(&active.state.as_str()) {
                        return Err(AppError::new("busy", "Another music scan is running."));
                    }
                }
                cancelled(&flag)?;
                snapshot.job_id = Some(job.id.clone());
                write_document(tx, "jobs", &job.id, &job)?;
                write_document(tx, STATE, "current", &snapshot)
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
            let worker_job = active.clone();
            let result = tokio::task::spawn_blocking(move || {
                let _permit = permit;
                worker.scan_music_files(&root, &source, reconcile, &worker_job, &flag)
            })
            .await
            .map_err(|_| AppError::new("internal", "The audio scan worker failed."))
            .and_then(|result| result);
            if let Ok(mut flags) = lock(&engine.cancellations) {
                if let Err(error) = &result {
                    if let Err(failure) = engine.finish(active.clone(), &Err(error.clone())) {
                        tracing::error!(code=%failure.code, "Could not save music scan failure");
                    }
                }
                flags.remove(&active.id);
            }
            engine.emit("music_library", "Music scan finished");
        });
        self.emit("music_library", "Music scan started");
        Ok(job)
    }

    fn scan_music_files(
        &self,
        root: &Path,
        source: &Path,
        reconcile: bool,
        job: &Job,
        flag: &AtomicBool,
    ) -> Result<()> {
        super::processing::check_parent(self, flag)?;
        let root_key = path_key(root);
        let mut walker = Walker {
            root,
            flag,
            single_file: !reconcile,
            cue_enabled: self.settings()?.music_cue_enable,
            started: Instant::now(),
            files: vec![],
            cues: HashMap::new(),
            visited: 0,
            skipped_links: 0,
            checked_at: now(),
        };
        walker.walk(source, 0)?;
        for file in &mut walker.files {
            let path = Path::new(&file.path);
            if path
                .extension()
                .is_some_and(|value| value.eq_ignore_ascii_case("cue"))
                || !matches!(
                    file.evidence.status,
                    AudioReadStatus::Read | AudioReadStatus::Partial
                )
            {
                continue;
            }
            let Some(contexts) = walker.cues.get(&path_key(path.parent().unwrap_or(root))) else {
                continue;
            };
            let name = path
                .file_name()
                .and_then(|value| value.to_str())
                .unwrap_or_default();
            apply_cue(&mut file.evidence, name, contexts);
        }
        let mut files: HashMap<String, MusicLibraryFile> = walker
            .files
            .into_iter()
            .map(|file| (file.id.clone(), file))
            .collect();
        let previous = self.music_library(1)?.last_scan;
        if reconcile
            && previous
                .as_ref()
                .is_some_and(|report| path_key(Path::new(&report.root)) == root_key)
        {
            for mut old in self.db.list::<MusicLibraryFile>(FILES)? {
                if !files.contains_key(&old.id) {
                    old.availability = absent_availability(root, Path::new(&old.path));
                    old.checked_at = walker.checked_at.clone();
                    files.insert(old.id.clone(), old);
                }
            }
        }
        if files.len() > FILE_LIMIT {
            return Err(AppError::new(
                "music_library_limit",
                "Music inventory exceeds 10,000 retained files. Choose a smaller directory.",
            ));
        }
        let mut report = MusicScanReport {
            revision: id(),
            root: root.to_string_lossy().into_owned(),
            scanned_at: walker.checked_at,
            present: 0,
            missing: 0,
            unavailable: 0,
            read: 0,
            partial: 0,
            unsupported: 0,
            failed: 0,
            skipped_links: walker.skipped_links,
            visited: walker.visited,
        };
        for file in files.values() {
            match file.availability {
                LibraryAvailability::Present => {
                    report.present += 1;
                    match file.evidence.status {
                        AudioReadStatus::Read => report.read += 1,
                        AudioReadStatus::Partial => report.partial += 1,
                        AudioReadStatus::Unsupported => report.unsupported += 1,
                        AudioReadStatus::Failed => report.failed += 1,
                    }
                }
                LibraryAvailability::Missing => report.missing += 1,
                _ => report.unavailable += 1,
            }
        }
        // Recheck every retained present file before publishing and serialize
        // final cancellation with cancel_job. A failed commit preserves the
        // previous inventory, report and job result as one Fjall write transaction.
        for file in files
            .values()
            .filter(|file| file.availability == LibraryAvailability::Present)
        {
            cancelled(flag)?;
            if checked_file(root, Path::new(&file.path)).is_err()
                || source_signature(Path::new(&file.path))? != file.signature
            {
                return Err(AppError::new(
                    "source_changed",
                    "An audio file changed during scanning. Scan again.",
                ));
            }
        }
        if fs::canonicalize(root)? != root {
            return Err(AppError::new(
                "source_changed",
                "The music directory changed during scanning.",
            ));
        }
        super::processing::check_parent(self, flag)?;
        let mut flags = lock(&self.cancellations)?;
        cancelled(flag)?;
        self.db.write_once(|tx| {
            let mut snapshot = state_tx(tx)?;
            if snapshot.job_id.as_deref() != Some(&job.id) {
                return Err(AppError::new(
                    "source_changed",
                    "The music scan was superseded.",
                ));
            }
            tx.clear_collection(FILES)?;
            for file in files.values() {
                write_document(tx, FILES, &file.id, file)?;
            }
            if snapshot
                .report
                .as_ref()
                .is_some_and(|previous| previous.root != report.root)
            {
                snapshot.organize_watched = false;
                snapshot.watched_organization = None;
            }
            snapshot.report = Some(report.clone());
            write_document(tx, STATE, "current", &snapshot)?;
            write_document(tx, "job_results", &job.id, &report)?;
            let mut completed = job.clone();
            completed.state = "completed".into();
            completed.detail = "Completed successfully".into();
            completed.localized_detail = Some(LocalizedMessage::Completed);
            write_document(tx, "jobs", &job.id, &completed)
        })?;
        flags.remove(&job.id);
        Ok(())
    }
}

#[cfg(test)]
#[path = "../../tests/unit/music/library.rs"]
mod tests;
