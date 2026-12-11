//! Source-directory selection and reviewed relocation of existing torrents.
use super::{connections::LEGACY, settings::*};
use crate::{
    classification::types::MusicClassificationSubject, models::*, service::id, AppError, Engine,
    Result,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use ts_rs::TS;

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct SourceDirectory {
    pub id: String,
    pub name: String,
    pub path: String,
    pub enabled: bool,
    pub priority: i32,
    pub media_kind: Option<String>,
    pub category_id: Option<String>,
    pub type_folder: bool,
    pub category_folder: bool,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
pub struct SourceDirectoryPolicy {
    pub revision: String,
    pub directories: Vec<SourceDirectory>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum SourceOrganizationMode {
    Recognize,
    Music,
    Manual,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct SourceOrganizationRequest {
    pub hash: String,
    pub downloader_id: Option<String>,
    pub revision: String,
    pub mode: SourceOrganizationMode,
    pub target_path: Option<String>,
    pub media_id: Option<u32>,
    pub media_kind: Option<String>,
    pub category_id: Option<String>,
    pub smart_rename: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct TorrentRootFolder {
    pub name: String,
    pub revision: String,
    pub files: u32,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct TorrentRootRename {
    pub old_name: String,
    pub new_name: String,
    pub revision: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct SourceOrganizationSummary {
    pub mode: SourceOrganizationMode,
    pub media_id: Option<u32>,
    pub media_kind: Option<String>,
    pub title: Option<String>,
    pub year: Option<String>,
    pub category: Vec<String>,
    pub directory: Option<String>,
    pub old_root: Option<String>,
    pub new_root: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct SourceOrganizationPreview {
    pub review: Option<TorrentSettingsReview>,
    pub summary: SourceOrganizationSummary,
    pub current_path: String,
    pub target_path: String,
    pub classification: Option<ClassificationSnapshot>,
}
#[derive(Clone)]
pub(crate) struct SourceContext {
    pub summary: SourceOrganizationSummary,
    pub classification_revision: Option<String>,
    pub directory_revision: Option<String>,
    pub identity_key: String,
    pub connection_key: String,
    pub metadata_url: String,
    pub language: String,
    pub recognition: Option<RecognitionSnapshot>,
}
pub(crate) fn failure(code: &str) -> AppError {
    AppError::new(code, "Review the media identity, classification policy, source directories and torrent file layout before adjusting its source location.")
}
pub(crate) fn normalized(path: &str) -> String {
    let path = path.replace('\\', "/");
    if path == "/" || (path.len() == 3 && path.as_bytes()[1] == b':' && path.ends_with('/')) {
        path
    } else {
        path.trim_end_matches('/').to_owned()
    }
}
fn within(path: &str, root: &str) -> bool {
    let path = normalized(path);
    let root = normalized(root);
    path == root || path.starts_with(&format!("{}/", root.trim_end_matches('/')))
}
pub(crate) fn joined(root: &str, parts: &[String]) -> String {
    if parts.is_empty() {
        return normalized(root);
    }
    format!(
        "{}/{}",
        normalized(root).trim_end_matches('/'),
        parts.join("/")
    )
}
pub(crate) fn validate_rename(value: &TorrentRootRename) -> Result<()> {
    if value.old_name.is_empty()
        || value.old_name.len() > 512
        || value.old_name.contains(['/', '\\'])
        || matches!(value.old_name.as_str(), "." | "..")
        || value.old_name.chars().any(char::is_control)
        || value.new_name.is_empty()
        || value.new_name.len() > 200
        || crate::naming::safe_name(&value.new_name) != value.new_name
        || value.new_name == value.old_name
        || value.revision.len() != 64
        || !value.revision.bytes().all(|c| c.is_ascii_hexdigit())
    {
        return Err(failure("source_root_invalid"));
    }
    Ok(())
}
pub(crate) fn choose_directory(
    policy: &SourceDirectoryPolicy,
    current: &str,
    kind: &str,
    category: &ClassificationSelection,
) -> Result<(SourceDirectory, String)> {
    let selected = policy
        .directories
        .iter()
        .filter(|v| {
            v.enabled
        && v.media_kind.as_deref().is_none_or(|k| k == kind)
        && v.category_id.as_ref().is_none_or(|id| id == &category.category_id)
        // Never mix drive, UNC and POSIX namespaces.
        && path_style(&v.path) == path_style(current)
        })
        .max_by_key(|v| {
            (
                within(current, &v.path),
                -i64::from(v.priority),
                v.path.split(['/', '\\']).filter(|s| !s.is_empty()).count(),
                v.id.as_str(),
            )
        })
        .ok_or_else(|| failure("source_directory_missing"))?;
    let mut parts = vec![];
    if selected.media_kind.is_none() && selected.type_folder {
        parts.push(kind.to_owned());
    }
    if selected.category_id.is_none() && selected.category_folder {
        parts.extend(category.path.clone());
    }
    let target = joined(&selected.path, &parts);
    super::directory::validate(Some(&target))?;
    Ok((selected.clone(), target))
}
fn path_style(path: &str) -> &str {
    if path.starts_with("\\\\") || path.starts_with("//") {
        "unc"
    } else if path.as_bytes().get(1) == Some(&b':') {
        "drive"
    } else {
        "posix"
    }
}
/// Remote-only paths need no local mapping. Configured mappings must remain
/// readable and contained; missing destination ancestors are normal for moves.
pub(crate) fn check_local_destination(remote: &str, mappings: &[PathMapping]) -> Result<()> {
    use std::{fs, io::ErrorKind, path::PathBuf};
    let remote = normalized(remote);
    let mapping = mappings
        .iter()
        .filter(|m| within(&remote, &m.remote))
        .max_by_key(|m| normalized(&m.remote).len());
    let (destination, boundary) = if let Some(mapping) = mapping {
        let root =
            fs::canonicalize(&mapping.local).map_err(|_| failure("source_mapping_invalid"))?;
        let prefix = normalized(&mapping.remote);
        let suffix = remote[prefix.len()..].trim_start_matches('/');
        if suffix
            .split('/')
            .any(|s| matches!(s, "." | "..") || s.contains(':'))
        {
            return Err(failure("source_mapping_invalid"));
        }
        (root.join(suffix), Some(root))
    } else {
        let path = PathBuf::from(remote);
        if !path.is_absolute() {
            return Ok(());
        }
        (path, None)
    };
    match fs::symlink_metadata(&destination) {
        Ok(_) => return Err(failure("source_destination_exists")),
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(_) => return Err(failure("source_mapping_invalid")),
    }
    if let Some(boundary) = boundary {
        for ancestor in destination.ancestors().skip(1) {
            match fs::canonicalize(ancestor) {
                Ok(path) if path.starts_with(&boundary) => return Ok(()),
                Ok(_) => return Err(failure("source_mapping_invalid")),
                Err(error) if error.kind() == ErrorKind::NotFound => {}
                Err(_) => return Err(failure("source_mapping_invalid")),
            }
        }
        return Err(failure("source_mapping_invalid"));
    }
    Ok(())
}
impl Engine {
    pub(crate) fn resolve_download_path(
        &self,
        selected: Option<&str>,
        path: Option<&str>,
    ) -> Result<Option<String>> {
        let Some(path) = path.filter(|path| !path.trim().is_empty()) else {
            return Ok(None);
        };
        let absolute = path.strip_prefix("local:").unwrap_or(path);
        if super::directory::validate(Some(absolute)).is_ok() {
            return Ok(Some(absolute.to_owned()));
        }
        let policy = self.source_directories(selected)?;
        let mut matches = policy
            .directories
            .into_iter()
            .filter(|directory| directory.enabled && directory.name == path);
        matches
            .next()
            .filter(|_| matches.next().is_none())
            .map(|directory| Some(directory.path))
            .ok_or_else(|| {
                AppError::new(
                    "download_directory",
                    "Choose a unique configured download path.",
                )
            })
    }

    pub fn source_directories(&self, selected: Option<&str>) -> Result<SourceDirectoryPolicy> {
        let connection = self.resolve_downloader(selected)?;
        Ok(self
            .db
            .get(
                "source_directories",
                connection.id.as_deref().unwrap_or(LEGACY),
            )?
            .unwrap_or_default())
    }

    pub fn save_source_directories(
        &self,
        selected: Option<&str>,
        mut policy: SourceDirectoryPolicy,
    ) -> Result<SourceDirectoryPolicy> {
        let connection = self.resolve_downloader(selected)?;
        let selected = connection.id.as_deref().unwrap_or(LEGACY);
        let _gate = crate::service::lock(&self.downloader_config_gate)?;
        self.validate_downloader_reference(Some(selected))?;
        let previous = self
            .db
            .get::<SourceDirectoryPolicy>("source_directories", selected)?
            .unwrap_or_default();
        if previous.revision != policy.revision {
            return Err(failure("source_policy_changed"));
        }
        let categories = self.classification_library()?.state.policy.categories;
        if policy.directories.len() > 64 {
            return Err(failure("source_directory_invalid"));
        }
        let mut ids = HashSet::new();
        for entry in &mut policy.directories {
            if entry.id.is_empty() {
                entry.id = id();
            }
            uuid::Uuid::parse_str(&entry.id).map_err(|_| failure("source_directory_invalid"))?;
            super::directory::validate(Some(&entry.path))?;
            if !ids.insert(entry.id.clone())
                || entry.name.trim().is_empty()
                || entry.name.len() > 100
                || entry.name.chars().any(char::is_control)
                || entry.priority.abs_diff(0) > 100_000
                || entry
                    .media_kind
                    .as_deref()
                    .is_some_and(|k| !["movie", "tv", "music"].contains(&k))
                || entry.category_id.as_ref().is_some_and(|id| {
                    !categories.iter().any(|c| {
                        c.id == *id
                            && c.enabled
                            && entry.media_kind.as_ref().is_none_or(|k| k == &c.media_kind)
                    })
                })
            {
                return Err(failure("source_directory_invalid"));
            }
            entry.path = normalized(&entry.path);
        }
        policy.revision = id();
        self.db.put(
            "source_directories",
            connection.id.as_deref().unwrap_or(LEGACY),
            &policy,
        )?;
        self.emit("downloads", "Source directories updated");
        Ok(policy)
    }
    fn source_tasks(&self, key: &str, torrent: &Download) -> Result<Vec<DownloadTask>> {
        let mut tasks = self
            .db
            .list::<DownloadTask>("download_tasks")?
            .into_iter()
            .filter(|t| {
                !super::terminal(t.state)
                    && t.connection_key.as_deref() == Some(key)
                    && !super::candidates(t, std::slice::from_ref(torrent)).is_empty()
            })
            .collect::<Vec<_>>();
        tasks.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(tasks)
    }
    fn music_identity(&self, task_id: &str) -> Result<Option<(String, String, String)>> {
        if let Some(artist) = self
            .db
            .get::<crate::music::MusicArtist>("music_artist_downloads", task_id)?
        {
            return Ok(Some(("artist".into(), artist.id, artist.name)));
        }
        if let Some(item) = self
            .db
            .get::<crate::music::acquisition::MusicAcquisition>("music_acquisitions", task_id)?
        {
            return Ok(Some((
                "album".into(),
                item.target.id,
                item.target.album.title,
            )));
        }
        Ok(self
            .db
            .get::<crate::music::recording_acquisition::MusicRecordingAcquisition>(
                "music_recording_acquisitions",
                task_id,
            )?
            .map(|item| {
                (
                    "recording".into(),
                    item.target.id,
                    item.target.recording.title,
                )
            }))
    }
    fn source_music_subject(
        &self,
        key: &str,
        torrent: &Download,
    ) -> Result<MusicClassificationSubject> {
        let mut identity = None;
        let mut subject = None;
        for task in self.source_tasks(key, torrent)? {
            if task.media.is_some() {
                return Err(failure("source_identity"));
            }
            let Some(current) = self.music_identity(&task.id)? else {
                continue;
            };
            if identity
                .as_ref()
                .is_some_and(|saved: &(String, String, String)| saved != &current)
            {
                return Err(failure("source_identity"));
            }
            identity = Some(current);
            if let Some(artist) = self
                .db
                .get::<crate::music::MusicArtist>("music_artist_downloads", &task.id)?
            {
                subject = Some(MusicClassificationSubject {
                    source: "musicbrainz".into(),
                    id: artist.id,
                    title: artist.name.clone(),
                    entity_type: "artist".into(),
                    album_type: Some("Artist Collection".into()),
                    artists: vec![artist.name],
                    artist_country: artist.country,
                    ..Default::default()
                });
            } else if let Some(item) = self.db.get::<crate::music::acquisition::MusicAcquisition>(
                "music_acquisitions",
                &task.id,
            )? {
                subject = Some(album_subject(&item.target));
            } else if let Some(item) =
                self.db
                    .get::<crate::music::recording_acquisition::MusicRecordingAcquisition>(
                        "music_recording_acquisitions",
                        &task.id,
                    )?
            {
                subject = Some(recording_subject(&item.target));
            }
        }
        identity
            .and(subject)
            .ok_or_else(|| failure("source_identity_music"))
    }
    pub(crate) fn source_identity_key(&self, key: &str, torrent: &Download) -> Result<String> {
        let facts = self
            .source_tasks(key, torrent)?
            .into_iter()
            .map(|t| {
                let music = self.music_identity(&t.id)?;
                Ok((
                    t.id,
                    t.media,
                    t.torrent_hash,
                    t.info_hash,
                    t.classification,
                    t.recognition_rules,
                    music,
                ))
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(hex::encode(Sha256::digest(serde_json::to_vec(&facts)?)))
    }
    pub(crate) fn check_source_context(
        &self,
        selected: &str,
        current: &TorrentSettings,
        context: &SourceContext,
    ) -> Result<()> {
        if let Some(revision) = &context.classification_revision {
            self.check_classification_revision(revision)?;
        }
        if let Some(snapshot) = &context.recognition {
            self.check_recognition_words(snapshot, &[])?;
        }
        if context.directory_revision.as_ref().is_some_and(|v| {
            self.source_directories(Some(selected))
                .map_or(true, |p| p.revision != *v)
        }) || self.source_identity_key(&context.connection_key, &current.download)?
            != context.identity_key
            || context.classification_revision.is_some()
                && (self.settings()?.tmdb_url != context.metadata_url
                    || self.settings()?.language != context.language)
        {
            return Err(failure("source_policy_changed"));
        }
        Ok(())
    }
    async fn source_media(
        &self,
        request: &SourceOrganizationRequest,
        current: &TorrentSettings,
        key: &str,
    ) -> Result<Media> {
        if let Some(id) = request.media_id {
            let (provider, language) =
                self.metadata_provider_snapshot(Some(MetadataProviderKind::Tmdb))?;
            return Ok(provider
                .rich_details(
                    id,
                    request
                        .media_kind
                        .as_deref()
                        .ok_or_else(|| failure("source_identity"))?,
                    &language,
                )
                .await?
                .media);
        }
        let tasks = self.source_tasks(key, &current.download)?;
        let known = tasks
            .iter()
            .filter_map(|t| t.media.as_ref())
            .collect::<Vec<_>>();
        if let Some(media) = known.first() {
            if known
                .iter()
                .any(|v| v.id != media.id || v.kind != media.kind)
                || request
                    .media_kind
                    .as_ref()
                    .is_some_and(|v| v != &media.kind)
            {
                return Err(failure("source_identity"));
            }
            return Ok((*media).clone());
        }
        let snapshots = tasks
            .iter()
            .filter_map(|t| t.recognition_rules.as_ref())
            .collect::<Vec<_>>();
        let words = if let Some(snapshot) = snapshots.first() {
            if snapshots.iter().any(|v| *v != *snapshot) {
                return Err(failure("source_identity"));
            }
            crate::recognize::words::Words::from_snapshot(snapshot)?
        } else {
            self.recognition_words(&[])?
        };
        let recognized = words.recognize(&current.download.name)?;
        if recognized.season_conflict == Some(true) {
            return Err(failure("source_identity"));
        }
        let kind = request
            .media_kind
            .as_deref()
            .unwrap_or(if recognized.season.is_some() {
                "tv"
            } else {
                "movie"
            });
        let mut candidates = self
            .discover_on(&recognized.title, kind, Some(MetadataProviderKind::Tmdb))
            .await?
            .into_iter()
            .filter(|v| {
                (crate::recognize::normalized_title(&v.title)
                    == crate::recognize::normalized_title(&recognized.title)
                    || crate::recognize::normalized_title(&v.original_title)
                        == crate::recognize::normalized_title(&recognized.title))
                    && recognized.year.is_none_or(|y| v.year == y.to_string())
            });
        let media = candidates
            .next()
            .ok_or_else(|| failure("source_identity"))?;
        if candidates.next().is_some() {
            return Err(failure("source_identity"));
        }
        Ok(media)
    }
    pub async fn preview_source_organization(
        &self,
        request: SourceOrganizationRequest,
    ) -> Result<SourceOrganizationPreview> {
        super::removal::validate_hash(&request.hash)?;
        if request.mode == SourceOrganizationMode::Music
            && (request.media_id.is_some()
                || request.smart_rename
                || request
                    .media_kind
                    .as_deref()
                    .is_some_and(|value| value != "music"))
            || request.mode != SourceOrganizationMode::Music
                && (request.media_id == Some(0)
                    || request.media_id.is_some() && request.media_kind.is_none()
                    || request
                        .media_kind
                        .as_deref()
                        .is_some_and(|v| !["movie", "tv"].contains(&v)))
        {
            return Err(failure("source_identity"));
        }
        let manual_target = if request.mode == SourceOrganizationMode::Manual {
            let path = request
                .target_path
                .as_deref()
                .ok_or_else(|| failure("source_identity"))?;
            super::directory::validate(Some(path))?;
            Some(path)
        } else {
            None
        };
        let connection = self.resolve_downloader(request.downloader_id.as_deref())?;
        let selected = connection.id.as_deref().unwrap_or(LEGACY);
        let key = connection.key()?;
        let current = self.torrent_settings(&request.hash, Some(selected)).await?;
        if current.revision != request.revision {
            return Err(failure("torrent_settings_changed"));
        }
        if request.smart_rename && !current.capabilities.contains(&TorrentOperation::RenameRoot) {
            return Err(failure("source_root_unsupported"));
        }
        let identity_key = self.source_identity_key(&key, &current.download)?;
        let settings = self.settings()?;
        let policy = self.classification_library()?.state.policy;
        let directories = self.source_directories(Some(selected))?;
        let needs_media = request.mode == SourceOrganizationMode::Recognize || request.smart_rename;
        let music = if request.mode == SourceOrganizationMode::Music {
            Some(self.source_music_subject(&key, &current.download)?)
        } else {
            None
        };
        let recognition = needs_media
            .then(|| self.recognition_words(&[]).map(|v| v.snapshot()))
            .transpose()?;
        let media = if needs_media {
            Some(self.source_media(&request, &current, &key).await?)
        } else {
            None
        };
        let classification = if let Some(media) = &media {
            self.prepare_classification(Some(media), &policy, request.category_id.as_deref())
                .await?
                .snapshot
        } else if let Some(music) = &music {
            self.classify_music(music, &policy, request.category_id.as_deref())?
        } else {
            None
        };
        let category = classification.as_ref().and_then(|v| v.effective.as_ref());
        let (directory, target) = match request.mode {
            SourceOrganizationMode::Manual => (
                None,
                normalized(manual_target.ok_or_else(|| failure("source_identity"))?),
            ),
            SourceOrganizationMode::Music => {
                let category = category.cloned().unwrap_or(ClassificationSelection {
                    category_id: String::new(),
                    name: "Music".into(),
                    path: Vec::new(),
                    rule_id: None,
                    origin: ClassificationOrigin::Manual,
                });
                let (directory, target) =
                    choose_directory(&directories, &current.save_path, "music", &category)?;
                (Some(directory.name), target)
            }
            SourceOrganizationMode::Recognize => {
                let category = category.ok_or_else(|| failure("source_category_missing"))?;
                let (directory, target) = choose_directory(
                    &directories,
                    &current.save_path,
                    &media
                        .as_ref()
                        .ok_or_else(|| failure("source_identity"))?
                        .kind,
                    category,
                )?;
                (Some(directory.name), target)
            }
        };
        let root = if request.smart_rename {
            Some(
                self.downloader_connection(&connection)
                    .await?
                    .root_folder(&current)
                    .await?,
            )
        } else {
            None
        };
        let proposed = if request.mode == SourceOrganizationMode::Music {
            music
                .as_ref()
                .map(|value| crate::naming::safe_name(&value.title))
        } else if let Some(media) = &media {
            let base =
                if !media.year.is_empty() && !media.title.contains(&format!("({})", media.year)) {
                    format!("{} ({})", media.title, media.year)
                } else {
                    media.title.clone()
                };
            Some(crate::naming::safe_name(&base))
        } else {
            None
        };
        let rename_root = root
            .as_ref()
            .zip(proposed.as_ref())
            .filter(|(r, name)| r.name != **name)
            .map(|(r, name)| TorrentRootRename {
                old_name: r.name.clone(),
                new_name: name.clone(),
                revision: r.revision.clone(),
            });
        let summary = SourceOrganizationSummary {
            mode: request.mode,
            media_id: media.as_ref().map(|v| v.id),
            media_kind: media
                .as_ref()
                .map(|v| v.kind.clone())
                .or_else(|| music.as_ref().map(|_| "music".into())),
            title: media
                .as_ref()
                .map(|v| v.title.clone())
                .or_else(|| music.as_ref().map(|value| value.title.clone())),
            year: media.as_ref().map(|v| v.year.clone()),
            category: category.map(|v| v.path.clone()).unwrap_or_default(),
            directory,
            old_root: root.as_ref().map(|v| v.name.clone()),
            new_root: root.as_ref().and(proposed),
        };
        let context = SourceContext {
            summary: summary.clone(),
            classification_revision: (needs_media || music.is_some()).then_some(policy.revision),
            directory_revision: (request.mode != SourceOrganizationMode::Manual)
                .then_some(directories.revision),
            identity_key,
            connection_key: key,
            metadata_url: settings.tmdb_url,
            language: settings.language,
            recognition,
        };
        self.check_source_context(selected, &current, &context)?;
        self.check_downloader(Some(selected), &connection)?;
        let patch = TorrentSettingsPatch {
            save_path: (normalized(&current.save_path) != normalized(&target))
                .then_some(target.clone()),
            rename_root,
            ..Default::default()
        };
        let review = if patch.operations().is_empty() {
            None
        } else {
            let mut review = self
                .preview_torrent_settings(&request.hash, Some(selected), &current.revision, patch)
                .await?;
            review.source = Some(summary.clone());
            self.attach_source_review(&review.id, context)?;
            Some(review)
        };
        Ok(SourceOrganizationPreview {
            review,
            summary,
            current_path: current.save_path,
            target_path: target,
            classification,
        })
    }
}

fn album_subject(
    target: &crate::music::acquisition::MusicAcquisitionTarget,
) -> MusicClassificationSubject {
    let artists = target
        .release
        .artist_credits
        .as_ref()
        .map(|credits| credits.iter().map(|credit| credit.name.clone()).collect())
        .or_else(|| target.release.artist_names.clone())
        .unwrap_or_else(|| vec![target.album.artist_name.clone()]);
    MusicClassificationSubject {
        source: "musicbrainz".into(),
        id: target.id.clone(),
        title: target.album.title.clone(),
        entity_type: "album".into(),
        album_type: target.album.release_type.clone(),
        secondary_types: Vec::new(),
        genres: Vec::new(),
        tags: Vec::new(),
        artists,
        artist_country: None,
        release_status: target.release.status.clone(),
    }
}

fn recording_subject(
    target: &crate::music::recording_acquisition::MusicRecordingAcquisitionTarget,
) -> MusicClassificationSubject {
    let mut artists = target
        .recording
        .metadata
        .artist_credits
        .iter()
        .map(|credit| credit.name.clone())
        .collect::<Vec<_>>();
    if artists.is_empty() {
        artists.push(target.recording.artist_name.clone());
    }
    MusicClassificationSubject {
        source: "musicbrainz".into(),
        id: target.id.clone(),
        title: target.recording.title.clone(),
        entity_type: "recording".into(),
        album_type: None,
        secondary_types: Vec::new(),
        genres: target.recording.genres.clone(),
        tags: Vec::new(),
        artists,
        artist_country: None,
        release_status: None,
    }
}

#[cfg(test)]
#[path = "../../tests/unit/downloads/source.rs"]
mod tests;
