use super::*;
use crate::music::lyrics::{scrape::sidecar_quality, MusicLyricsPolicy, MusicLyricsQuery};
use crate::storage_browser::{
    is_remote_root, StorageFileDownloadRequest, StorageListRequest,
    StorageRemoteFileDownloadRequest, StorageTransferTarget, UploadSource,
};
use std::path::PathBuf;

const MAX_TRACK_BYTES: u64 = 128 * 1024 * 1024;

impl Engine {
    pub(crate) async fn scrape_workflow_music_file(
        self: &Arc<Self>,
        file: &StorageFileDownloadRequest,
    ) -> Result<StorageFileDownloadRequest> {
        if is_remote_root(&file.root_id) {
            self.scrape_remote_music(file.clone(), None, false).await?;
        } else {
            let root = self
                .storage_roots()?
                .into_iter()
                .find(|root| {
                    root.id == file.root_id
                        && root.revision == file.root_revision
                        && root.available
                        && !root.read_only
                })
                .ok_or_else(|| failure("music_tagging_changed"))?;
            let relative = crate::storage_browser::filesystem::relative(&file.path)?;
            self.scrape_local_music_file(
                Path::new(&root.path).join(relative),
                None,
                false,
                Some(&file.revision),
            )
            .await?;
        }
        let parent = file.path.rsplit_once('/').map_or("", |(parent, _)| parent);
        let page = self
            .list_workflow_storage(
                StorageListRequest {
                    root_id: file.root_id.clone(),
                    path: parent.into(),
                    show_hidden: true,
                },
                &AtomicBool::new(false),
            )
            .await?;
        if page.truncated || page.root.revision != file.root_revision {
            return Err(failure("music_tagging_changed"));
        }
        let entry = page
            .entries
            .into_iter()
            .find(|entry| {
                entry.path == file.path
                    && !entry.revision.is_empty()
                    && matches!(entry.kind, crate::storage_browser::StorageEntryKind::File)
            })
            .ok_or_else(|| failure("music_tagging_changed"))?;
        Ok(StorageFileDownloadRequest {
            revision: entry.revision,
            ..file.clone()
        })
    }

    pub(crate) async fn scrape_music_directory(
        self: &Arc<Self>,
        storage: &str,
        path: &str,
        media_id: Option<&str>,
        album: bool,
    ) -> Result<()> {
        let (root, path) = self.scrape_storage_location(storage, path)?;
        let (revision, files) = self
            .scan_storage_files(
                &StorageListRequest {
                    root_id: root.id.clone(),
                    path,
                    show_hidden: false,
                },
                100,
                crate::music::library::candidate,
                &AtomicBool::new(false),
            )
            .await?;
        if revision != root.revision {
            return Err(failure("music_tagging_changed"));
        }
        if files.is_empty() {
            return Err(AppError::new(
                "music_tagging_format",
                "The directory contains no supported audio files.",
            ));
        }
        if files.len() > 1 && media_id.is_some() && !album {
            return Err(AppError::new(
                "music_identity",
                "Choose an album to scrape multiple tracks.",
            ));
        }
        let mut failures = 0;
        let mut first_error = None;
        let total = files.len();
        for file in files {
            let result = if storage == "local" {
                self.scrape_local_music_file(
                    Path::new(&root.path).join(&file.path),
                    media_id,
                    album,
                    Some(&file.revision),
                )
                .await
            } else {
                self.scrape_remote_music(file, media_id, album).await
            };
            if let Err(error) = result {
                failures += 1;
                first_error.get_or_insert(error);
            }
        }
        if let Some(error) = first_error {
            return Err(AppError {
                message: format!(
                    "Scraped {} of {total} tracks. {}",
                    total - failures,
                    error.message
                ),
                ..error
            });
        }
        Ok(())
    }

    pub(crate) async fn scrape_local_music(
        self: &Arc<Self>,
        path: PathBuf,
        media_id: Option<&str>,
        album: bool,
    ) -> Result<()> {
        self.scrape_local_music_file(path, media_id, album, None)
            .await
    }

    async fn scrape_local_music_file(
        self: &Arc<Self>,
        path: PathBuf,
        media_id: Option<&str>,
        album: bool,
        revision: Option<&str>,
    ) -> Result<()> {
        let _permit = self
            .organization_gate
            .try_acquire()
            .map_err(|_| AppError::new("busy", "Another library operation is running."))?;
        let source = self.local_music_scrape_source(&path)?;
        if let Some(revision) = revision {
            if crate::storage_browser::filesystem::signature(&source)? != revision {
                return Err(failure("music_tagging_changed"));
            }
        }
        let signature = crate::service::source_signature(&source)?;
        let (expected, lyrics_query, cover) =
            self.music_scrape_metadata(&source, media_id, album).await?;
        let parent = source
            .parent()
            .ok_or_else(|| failure("music_tagging_destination"))?;
        let stage = tempfile::NamedTempFile::new_in(parent)?;
        let original = source.clone();
        let stage =
            crate::db::run_blocking(move || apply_metadata(&original, stage, expected, cover))
                .await?;
        let recheck = || {
            if self.local_music_scrape_source(&path)? != source
                || crate::service::source_signature(&source)? != signature
            {
                return Err(failure("music_tagging_changed"));
            }
            Ok(())
        };
        let lyrics_policy = self.settings()?.music_lyrics_policy;
        if lyrics_policy != MusicLyricsPolicy::Skip && lyrics_query.validate().is_ok() {
            if let Err(error) = self
                .scrape_music_lyrics_at(source.clone(), &lyrics_query, lyrics_policy, recheck)
                .await
            {
                tracing::warn!(code = %error.code, "Local music lyric lookup failed");
            }
        }
        if let Some(stage) = stage {
            recheck()?;
            let backup = parent.join(format!("moviepilot-{}.bak", id()));
            files::publish_noclobber(&source, &backup)?;
            if let Err(error) = files::publish_noclobber(stage.path(), &source) {
                if files::publish_noclobber(&backup, &source).is_err() {
                    return Err(AppError::new(
                        "music_tagging_destination",
                        format!(
                            "The edited file could not be published. Backup file: {}",
                            backup.display(),
                        ),
                    ));
                }
                return Err(error.into());
            }
            self.emit("library", "Music tags saved");
        }
        Ok(())
    }

    fn local_music_scrape_source(&self, path: &Path) -> Result<PathBuf> {
        use crate::storage_browser::StorageRootKind;
        let roots = self.storage_roots()?;
        let (root, relative) = roots
            .iter()
            .filter(|root| {
                root.available && !root.read_only && !matches!(root.kind, StorageRootKind::Remote)
            })
            .filter_map(|root| {
                path.strip_prefix(&root.path)
                    .ok()
                    .map(|relative| (root, relative))
            })
            .min_by_key(|(_, relative)| relative.components().count())
            .ok_or_else(|| failure("music_tagging_destination"))?;
        let source = self.storage_mutable(Path::new(&root.path), relative)?;
        let metadata = fs::metadata(&source)?;
        if !metadata.is_file()
            || metadata.len() > MAX_TRACK_BYTES
            || !crate::music::library::candidate(&source)
        {
            return Err(failure("music_tagging_format"));
        }
        Ok(source)
    }

    pub(crate) async fn scrape_remote_music(
        self: &Arc<Self>,
        file: StorageFileDownloadRequest,
        media_id: Option<&str>,
        album: bool,
    ) -> Result<()> {
        let path = Path::new(&file.path);
        if !crate::music::library::candidate(path) {
            return Err(failure("music_tagging_format"));
        }
        let _permit = self
            .organization_gate
            .try_acquire()
            .map_err(|_| AppError::new("busy", "Another library operation is running."))?;
        let connection = file
            .root_id
            .split_once(':')
            .ok_or_else(|| failure("music_tagging_destination"))?
            .1;
        let staging = tempfile::tempdir_in(&self.root)?;
        let original = tempfile::NamedTempFile::new_in(staging.path())?;
        let mut output = tokio::fs::File::from_std(original.reopen()?);
        let (entry, _, _) = self
            .stream_storage_remote_file(
                StorageRemoteFileDownloadRequest {
                    connection_id: connection.to_owned(),
                    path: file.path.clone(),
                    revision: file.revision.clone(),
                },
                Some(&file.root_revision),
                MAX_TRACK_BYTES,
                &mut output,
            )
            .await?;
        output.sync_all().await?;
        drop(output);

        let (expected, lyrics_query, cover) = self
            .music_scrape_metadata(original.path(), media_id, album)
            .await?;
        let lyrics_policy = self.settings()?.music_lyrics_policy;
        let lyrics = if lyrics_policy != MusicLyricsPolicy::Skip && lyrics_query.validate().is_ok()
        {
            let response = self
                .scrape_music_lyrics_at(
                    original.path().to_path_buf(),
                    &lyrics_query,
                    lyrics_policy,
                    || Ok(()),
                )
                .await;
            match response {
                Ok(result) if result.status == "saved" => result.path,
                Ok(_) => None,
                Err(error) => {
                    tracing::warn!(code = %error.code, "Remote recording lyric lookup failed");
                    None
                }
            }
        } else {
            None
        };
        let stage = tempfile::NamedTempFile::new_in(staging.path())?;
        let stage = crate::db::run_blocking(move || {
            apply_metadata(original.path(), stage, expected, cover)
        })
        .await?;
        let target = StorageTransferTarget {
            root_id: file.root_id.clone(),
            root_revision: file.root_revision.clone(),
            directory: file
                .path
                .rsplit_once('/')
                .map_or("", |(parent, _)| parent)
                .to_owned(),
            name: entry.name.clone(),
        };
        let cancelled = Arc::new(AtomicBool::new(false));
        if let Some(lyrics) = lyrics {
            self.publish_remote_recording_lyrics(
                &file,
                &target,
                Path::new(&lyrics),
                lyrics_policy,
                &cancelled,
            )
            .await?;
        }
        if let Some(stage) = stage {
            self.replace_remote_file(&target, entry, UploadSource::File(stage), &cancelled)
                .await?;
        }
        Ok(())
    }

    async fn music_scrape_metadata(
        &self,
        source: &Path,
        media_id: Option<&str>,
        album: bool,
    ) -> Result<(fields::Expected, MusicLyricsQuery, Option<Vec<u8>>)> {
        if album {
            let media_id = media_id
                .ok_or_else(|| AppError::new("music_identity", "Choose a MusicBrainz album."))?;
            let details = self.music_album(&crate::music::id(media_id)?).await?;
            let track_path = source.to_owned();
            let (expected, query, release_id) =
                crate::db::run_blocking(move || album_track_metadata(&track_path, details)).await?;
            let cover = release_cover(self, &release_id).await.ok();
            Ok((expected, query, cover_bytes(&cover)?))
        } else {
            let recording = match media_id {
                Some(id) => self.music_recording(id).await?,
                None => self.recognize_scrape_recording(source).await?,
            };
            let (expected, query) = recording_metadata(recording)?;
            Ok((expected, query, None))
        }
    }

    async fn recognize_scrape_recording(
        &self,
        path: &Path,
    ) -> Result<crate::music::MusicRecording> {
        let path = path.to_owned();
        let tags = crate::db::run_blocking(move || {
            native::Native::read(&path, &AtomicBool::new(false)).map(|audio| audio.fields())
        })
        .await?;
        if let Some([id]) = tags.get("musicbrainz_recording_id").map(Vec::as_slice) {
            return self.music_recording(id).await;
        }
        let unrecognized = || {
            AppError::new(
                "music_identity",
                "Choose a recording or supply unambiguous title and artist tags.",
            )
        };
        let title = tags
            .get("title")
            .and_then(|values| values.first())
            .ok_or_else(unrecognized)?;
        let artist = tags
            .get("artists")
            .and_then(|values| values.first())
            .ok_or_else(unrecognized)?;
        let normalized = crate::recognize::normalized_title;
        let normalized_title = normalized(title);
        let normalized_artist = normalized(artist);
        if normalized_title.is_empty() || normalized_artist.is_empty() {
            return Err(unrecognized());
        }
        let results = self
            .music_recordings(&format!("{title} {artist}"), 1)
            .await?;
        if results.pages > 1 {
            return Err(unrecognized());
        }
        let mut matches = results.recordings.into_iter().filter(|recording| {
            normalized(&recording.title) == normalized_title
                && normalized(&recording.artist_name) == normalized_artist
        });
        let matched = matches
            .next()
            .filter(|_| matches.next().is_none())
            .ok_or_else(unrecognized)?;
        self.music_recording(&matched.id).await
    }

    async fn publish_remote_recording_lyrics(
        self: &Arc<Self>,
        file: &StorageFileDownloadRequest,
        target: &StorageTransferTarget,
        lyrics: &Path,
        policy: MusicLyricsPolicy,
        cancelled: &Arc<AtomicBool>,
    ) -> Result<()> {
        let Some(stem) = Path::new(&target.name)
            .file_stem()
            .and_then(|stem| stem.to_str())
        else {
            return Err(failure("music_tagging_destination"));
        };
        let incoming = sidecar_quality(lyrics);
        let mut output = None;
        for (rank, suffix) in [(1, ".txt"), (3, ".lrc"), (4, ".lyricsfile.yaml")] {
            let sidecar = StorageTransferTarget {
                name: format!("{stem}{suffix}"),
                ..target.clone()
            };
            let existing = self.sidecar_entry(file, &sidecar, cancelled).await?;
            if existing.is_some()
                && (policy == MusicLyricsPolicy::MissingOnly
                    || rank > incoming
                    || rank == incoming && policy != MusicLyricsPolicy::Overwrite)
            {
                return Ok(());
            }
            if rank == incoming {
                output = Some((sidecar, existing));
            }
        }
        if let Some((sidecar, previous)) = output {
            let bytes = tokio::fs::read(lyrics).await?;
            if let Some(previous) = previous {
                self.replace_remote_file(&sidecar, previous, UploadSource::Bytes(bytes), cancelled)
                    .await?;
            } else {
                self.create_remote_sidecar(&sidecar, bytes, cancelled)
                    .await?;
            }
        }
        Ok(())
    }
}

fn recording_metadata(
    recording: crate::music::MusicRecording,
) -> Result<(fields::Expected, MusicLyricsQuery)> {
    let query = MusicLyricsQuery {
        title: recording.title.clone(),
        artist: recording.artist_name.clone(),
        album: String::new(),
        duration_seconds: recording.length_seconds,
        isrc: recording
            .metadata
            .isrcs
            .first()
            .cloned()
            .unwrap_or_default(),
        version: String::new(),
    };
    let mut values = BTreeMap::from([
        ("title".into(), vec![recording.title]),
        ("artists".into(), vec![recording.artist_name]),
        ("musicbrainz_recording_id".into(), vec![recording.id]),
    ]);
    if let Some(date) = recording
        .metadata
        .original_date
        .or(recording.first_release_date)
    {
        values.insert("original_date".into(), vec![date]);
    }
    if !recording.metadata.isrcs.is_empty() {
        values.insert("isrcs".into(), recording.metadata.isrcs);
    }
    Ok((fields::validate(values, vec![])?, query))
}

fn album_track_metadata(
    path: &Path,
    details: crate::music::MusicAlbumDetails,
) -> Result<(fields::Expected, MusicLyricsQuery, String)> {
    let current = native::Native::read(path, &AtomicBool::new(false))?.fields();
    let value = |key: &str| {
        current
            .get(key)
            .and_then(|values| values.first().map(String::as_str))
    };
    let title = value("title").map(crate::recognize::normalized_title);
    let mut matches = details.tracks.iter().filter(|track| {
        if let Some(id) = value("musicbrainz_release_track_id") {
            if track.id == id {
                return true;
            }
        }
        if let Some(id) = value("musicbrainz_recording_id") {
            return track.recording_id.as_deref() == Some(id);
        }
        title.as_ref().is_some_and(|title| {
            !title.is_empty() && *title == crate::recognize::normalized_title(&track.title)
        }) && value("track_number").and_then(|number| number.parse().ok()) == Some(track.position)
            && value("disc_number")
                .and_then(|number| number.parse().ok())
                .is_none_or(|disc: u32| disc == track.disc_number)
    });
    let track = matches
        .next()
        .filter(|_| matches.next().is_none())
        .ok_or_else(|| {
            AppError::new(
                "music_identity",
                "The file could not be matched to one track on the album.",
            )
        })?;
    let release = details
        .selected_release
        .as_ref()
        .ok_or_else(|| failure("music_tagging_metadata"))?;
    let expected = fields::expected_track(track, release, &details.album.id)?;
    let query = MusicLyricsQuery {
        title: track.title.clone(),
        artist: track.artist_name.clone(),
        album: release.title.clone(),
        duration_seconds: track.length_seconds,
        isrc: track
            .metadata
            .as_ref()
            .and_then(|metadata| metadata.isrcs.first())
            .cloned()
            .unwrap_or_default(),
        version: String::new(),
    };
    Ok((expected, query, release.id.clone()))
}

fn apply_metadata(
    original: &Path,
    mut stage: tempfile::NamedTempFile,
    expected: fields::Expected,
    cover: Option<Vec<u8>>,
) -> Result<Option<tempfile::NamedTempFile>> {
    let flag = AtomicBool::new(false);
    let mut native = native::Native::read(original, &flag)?;
    let changes = fields::changes(&native.fields(), &expected, MusicTagPolicy::Overwrite);
    let cover = cover.as_deref().filter(|bytes| {
        native
            .pictures()
            .first()
            .is_none_or(|picture| picture.data() != *bytes)
    });
    if changes.is_empty() && cover.is_none() {
        return Ok(None);
    }
    let cover_changed = cover.is_some();
    let preserved = hash(&native.preserved(&changes, cover_changed))?;
    let payload = payload::signature(original, &flag)?;
    let raw = payload::untouched_mp4(original, &changes, cover_changed, &flag)?;
    std::io::copy(&mut fs::File::open(original)?, stage.as_file_mut())?;
    let stage_id = files::identity(stage.path())?;
    let source_id = files::identity(original)?;
    native.apply(&changes, &expected, cover)?;
    native.save(
        stage.path(),
        &flag,
        &stage_id,
        &source_id,
        &changes,
        cover_changed,
    )?;
    if matches!(native, native::Native::Mp4(_)) {
        mp4::repair(original, stage.path(), &flag, &stage_id, &source_id)?;
    }
    let updated = native::Native::read(stage.path(), &flag)?;
    if !fields::changes(&updated.fields(), &expected, MusicTagPolicy::Overwrite).is_empty()
        || hash(&updated.preserved(&changes, cover_changed))? != preserved
        || payload::signature(stage.path(), &flag)? != payload
        || payload::untouched_mp4(stage.path(), &changes, cover_changed, &flag)? != raw
        || cover_changed && updated.pictures().first().map(|picture| picture.data()) != cover
    {
        return Err(failure("music_tagging_preservation"));
    }
    Ok(Some(stage))
}
