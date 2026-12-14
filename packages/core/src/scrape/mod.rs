//! Confirmed, resumable metadata sidecars. Existing files and download sources are preserved.
pub mod batch;
use crate::{
    library::{absolute_key, checked_directory, checked_file, item_root, library_root, path_key},
    metadata::HttpArtwork,
    models::*,
    nfo,
    providers::ArtworkProvider,
    service::{id, lock, now, source_signature},
    AppError, Engine, Result,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs,
    future::Future,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

#[derive(Clone, Serialize, Deserialize)]
struct SavedScrapePlan {
    plan: ScrapePlan,
    item: LibraryItem,
    root: String,
    signature: String,
    series_root: Option<String>,
    #[serde(default)]
    batch_id: Option<String>,
    #[serde(default)]
    intake_entry_id: Option<String>,
    #[serde(default)]
    metadata_key: Option<String>,
}
#[derive(Clone, Serialize, Deserialize)]
struct ArtifactJournal {
    hash: String,
    size: u64,
    complete: bool,
}
fn intake_owned() -> AppError {
    AppError::new(
        "intake_scrape_owned",
        "Review or retry this metadata preview through its intake entry.",
    )
}
fn cancelled(flag: &AtomicBool) -> Result<()> {
    if flag.load(Ordering::Relaxed) {
        Err(AppError::new(
            "cancelled",
            "Metadata operation cancelled. Completed sidecars are preserved.",
        ))
    } else {
        Ok(())
    }
}
async fn cancellable<T>(flag: &AtomicBool, future: impl Future<Output = Result<T>>) -> Result<T> {
    cancelled(flag)?;
    tokio::pin!(future);
    loop {
        tokio::select! {result=&mut future=>return result,_=tokio::time::sleep(std::time::Duration::from_millis(100))=>cancelled(flag)?,}
    }
}
fn hash(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}
fn file_matches(path: &Path, journal: &ArtifactJournal) -> Result<bool> {
    if fs::metadata(path)?.len() != journal.size {
        return Ok(false);
    }
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 65536];
    loop {
        let len = file.read(&mut buffer)?;
        if len == 0 {
            break;
        }
        hasher.update(&buffer[..len]);
    }
    Ok(hex::encode(hasher.finalize()) == journal.hash)
}
fn exists(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}
pub(crate) fn image_extension(url: &str) -> Result<&'static str> {
    if url.ends_with(".png") {
        Ok("png")
    } else if url.ends_with(".jpg") {
        Ok("jpg")
    } else {
        Err(AppError::new(
            "artwork_invalid",
            "Artwork must be JPEG or PNG.",
        ))
    }
}
pub(crate) async fn fetch_image(
    artwork: &dyn ArtworkProvider,
    url: &str,
    destination: PathBuf,
    flag: &AtomicBool,
) -> Result<Vec<u8>> {
    let bytes = cancellable(flag, artwork.image(url)).await?;
    tokio::task::spawn_blocking(move || {
        validate_image(&bytes, &destination)?;
        Ok(bytes)
    })
    .await
    .map_err(|_| AppError::new("internal", "Image validation task failed."))?
}

fn validate_image(bytes: &[u8], path: &Path) -> Result<()> {
    let invalid = || {
        AppError::new(
            "artwork_invalid",
            "Artwork is not a valid supported image, or exceeds image limits.",
        )
    };
    if bytes.len() > 16 * 1024 * 1024 {
        return Err(invalid());
    }
    let format = image::guess_format(bytes).map_err(|_| invalid())?;
    let expected = if path.extension().is_some_and(|ext| ext == "png") {
        image::ImageFormat::Png
    } else {
        image::ImageFormat::Jpeg
    };
    if format != expected {
        return Err(invalid());
    }
    let mut reader = image::ImageReader::with_format(std::io::Cursor::new(bytes), format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    reader.decode().map_err(|_| invalid())?;
    Ok(())
}
fn allocate_backup(path: &Path) -> Result<PathBuf> {
    let parent = path.parent().ok_or_else(|| {
        AppError::new("filesystem", "Sidecar path is missing a parent directory.")
    })?;
    let name = path
        .file_name()
        .ok_or_else(|| AppError::new("filesystem", "Sidecar path is missing a file name."))?;
    let primary = parent.join(format!("{}.moviepilot-bak", name.to_string_lossy()));
    if !exists(&primary)? {
        return Ok(primary);
    }
    for index in 1..=8 {
        let candidate = parent.join(format!("{}.moviepilot-bak.{index}", name.to_string_lossy()));
        if !exists(&candidate)? {
            return Ok(candidate);
        }
    }
    Err(AppError::new(
        "collision",
        "Too many sidecar backups already exist beside this file.",
    ))
}
fn disposition_for(path: &Path, replace: bool) -> Result<(SidecarDisposition, Option<String>)> {
    if !exists(path)? {
        return Ok((SidecarDisposition::Create, None));
    }
    if replace {
        let backup = allocate_backup(path)?;
        Ok((
            SidecarDisposition::Replace,
            Some(backup.to_string_lossy().into_owned()),
        ))
    } else {
        Ok((SidecarDisposition::Preserve, None))
    }
}
fn add_nfo(
    entries: &mut Vec<ScrapeEntry>,
    path: PathBuf,
    kind: &str,
    text: String,
    options: &ScrapeOptions,
) -> Result<()> {
    if text.len() > 1024 * 1024 {
        return Err(AppError::new(
            "metadata_limit",
            "Generated NFO exceeds its size limit.",
        ));
    }
    let (disposition, backup_path) = disposition_for(&path, options.replace_existing)?;
    entries.push(ScrapeEntry {
        id: id(),
        path: path.to_string_lossy().into_owned(),
        kind: kind.into(),
        disposition,
        nfo_text: Some(text),
        image_url: None,
        backup_path,
    });
    Ok(())
}
pub(crate) fn movie_artwork<'a>(
    metadata: &'a MediaMetadata,
    fanart: &'a crate::providers::FanartExtras,
) -> [(&'static str, &'static str, Option<&'a str>); 8] {
    [
        ("poster", "poster", metadata.media.poster.as_deref()),
        ("fanart", "fanart", metadata.media.backdrop.as_deref()),
        ("banner", "banner", fanart.banner.as_deref()),
        ("clearart", "clearart", fanart.clearart.as_deref()),
        ("thumb", "media_thumb", fanart.thumb.as_deref()),
        ("logo", "logo", fanart.logo.as_deref()),
        ("disc", "disc", fanart.disc.as_deref()),
        ("landscape", "landscape", fanart.landscape.as_deref()),
    ]
}

fn add_image(
    entries: &mut Vec<ScrapeEntry>,
    stem: PathBuf,
    kind: &str,
    url: Option<&str>,
    options: &ScrapeOptions,
) -> Result<()> {
    if let Some(url) = url {
        let name = stem
            .file_name()
            .ok_or_else(|| AppError::new("filesystem", "Artwork path has no filename."))?;
        let path = stem.with_file_name(format!(
            "{}.{}",
            name.to_string_lossy(),
            image_extension(url)?
        ));
        let (disposition, backup_path) = disposition_for(&path, options.replace_existing)?;
        entries.push(ScrapeEntry {
            id: id(),
            path: path.to_string_lossy().into_owned(),
            kind: kind.into(),
            disposition,
            nfo_text: None,
            image_url: Some(url.into()),
            backup_path,
        });
    }
    Ok(())
}
fn identity_matches(a: &LibraryItem, b: &LibraryItem) -> bool {
    a.media.id == b.media.id
        && a.media.provider == b.media.provider
        && (a.media.provider != MetadataProviderKind::Imdb || a.media.imdb_id == b.media.imdb_id)
        && a.media.same_episode_order(&b.media)
        && a.media.episode_order_revision == b.media.episode_order_revision
        && a.media.kind == b.media.kind
        && path_key(Path::new(&a.path)) == path_key(Path::new(&b.path))
        && a.recognition.as_ref().map(|r| (&r.season, &r.episodes))
            == b.recognition.as_ref().map(|r| (&r.season, &r.episodes))
        && a.location.as_ref().map(|r| (&r.root, &r.identity))
            == b.location.as_ref().map(|r| (&r.root, &r.identity))
}
fn metadata_key(settings: &Settings, media: &Media) -> Result<String> {
    // Keep previously reviewed aired previews valid through the model migration.
    if media.episode_group.is_none() && media.episode_order_revision.is_none() {
        return Ok(hash(&serde_json::to_vec(&(
            &settings.tmdb_url,
            &settings.language,
        ))?));
    }
    Ok(hash(&serde_json::to_vec(&(
        &settings.tmdb_url,
        &settings.language,
        &media.provider,
        &media.id,
        &media.kind,
        &media.episode_group,
        &media.episode_order_revision,
    ))?))
}
impl Engine {
    pub fn scrape_plans(&self) -> Result<Vec<ScrapePlan>> {
        self.db
            .list::<SavedScrapePlan>("scrape_plans")?
            .into_iter()
            .filter(|saved| saved.batch_id.is_none() && saved.intake_entry_id.is_none())
            .map(|saved| {
                let mut plan = saved.plan;
                for entry in &mut plan.entries {
                    if self
                        .db
                        .get::<ArtifactJournal>(
                            "scrape_artifacts",
                            &format!("{}:{}", plan.id, entry.id),
                        )?
                        .is_some_and(|j| j.complete)
                    {
                        entry.disposition = SidecarDisposition::Written;
                    }
                }
                Ok(plan)
            })
            .collect()
    }
    pub fn discard_scrape_plan(&self, plan_id: &str) -> Result<()> {
        let _permit = self
            .organization_gate
            .try_acquire()
            .map_err(|_| AppError::new("busy", "Another library operation is running."))?;
        self.require_individual_scrape(plan_id)?;
        if self
            .db
            .get::<SavedScrapePlan>("scrape_plans", plan_id)?
            .is_some_and(|saved| saved.intake_entry_id.is_some())
        {
            return Err(intake_owned());
        }
        self.db.delete("scrape_plans", plan_id)?;
        self.emit("library", "Metadata preview discarded");
        Ok(())
    }
    fn require_individual_scrape(&self, plan_id: &str) -> Result<()> {
        if self
            .db
            .get::<SavedScrapePlan>("scrape_plans", plan_id)?
            .is_some_and(|saved| saved.batch_id.is_some())
        {
            return Err(AppError::new(
                "scrape_batch_owned",
                "Review or resume this preview through its library batch.",
            ));
        }
        Ok(())
    }
    fn scrape_scope(
        &self,
        root: &Path,
        source: &Path,
        item: &LibraryItem,
        series_root: Option<&str>,
    ) -> Result<Option<PathBuf>> {
        let Some(series_root) = series_root else {
            return Ok(None);
        };
        if item.media.kind != "tv" {
            return Err(AppError::new(
                "scrape_layout",
                "A show directory is only valid for TV metadata.",
            ));
        }
        let series = checked_directory(root, Path::new(series_root))?;
        if series == root || !source.starts_with(&series) {
            return Err(AppError::new(
                "scrape_layout",
                "Choose a show directory within the library that contains this file.",
            ));
        }
        let parent = crate::organize::bluray_root(source)
            .and_then(Path::parent)
            .filter(|path| path.starts_with(root))
            .or_else(|| source.parent())
            .ok_or_else(|| AppError::new("scrape_layout", "The video has no parent directory."))?;
        for other in self.db.list::<LibraryItem>("library")? {
            let other_path = Path::new(&other.path);
            let key = absolute_key(other_path);
            if key.starts_with(&format!("{}/", path_key(&series)))
                && (other.media.id != item.media.id
                    || other.media.kind != "tv"
                    || other.media.provider != item.media.provider
                    || !other.media.same_episode_order(&item.media))
            {
                return Err(AppError::new(
                    "scrape_layout",
                    "The selected show directory contains other identified titles or episode orders.",
                ));
            }
            if parent != series
                && crate::organize::bluray_root(other_path)
                    .and_then(Path::parent)
                    .or_else(|| other_path.parent())
                    .is_some_and(|p| absolute_key(p) == path_key(parent))
                && other.recognition.as_ref().and_then(|r| r.season)
                    != item.recognition.as_ref().and_then(|r| r.season)
            {
                return Err(AppError::new(
                    "scrape_layout",
                    "Season sidecars require a directory containing a single identified season.",
                ));
            }
        }
        Ok(Some(series))
    }
    fn verify_scrape_source(&self, saved: &SavedScrapePlan) -> Result<PathBuf> {
        saved.plan.media.require_tmdb()?;
        let settings = self.settings()?;
        if let Some(key) = &saved.metadata_key {
            if metadata_key(&settings, &saved.plan.media)? != *key {
                return Err(AppError::new(
                    "source_changed",
                    "Metadata settings changed after preview.",
                ));
            }
        }
        if let Some(entry_id) = &saved.intake_entry_id {
            self.validate_intake_scrape(entry_id, &saved.plan.id)?;
        }
        let root = item_root(&settings, &saved.item)?;
        if path_key(&root) != path_key(Path::new(&saved.root)) {
            return Err(AppError::new(
                "source_changed",
                "Library directory changed after preview. Generate a new preview.",
            ));
        }
        let item = self
            .db
            .get::<LibraryItem>("library", &saved.item.id)?
            .ok_or_else(|| AppError::new("not_found", "Library item no longer exists."))?;
        if !identity_matches(&item, &saved.item) {
            return Err(AppError::new(
                "source_changed",
                "Media identity changed after preview. Generate a new preview.",
            ));
        }
        let source = checked_file(&root, Path::new(&item.path))?;
        if source_signature(&source)? != saved.signature {
            return Err(AppError::new(
                "source_changed",
                "Media file changed after preview. Generate a new preview.",
            ));
        }
        self.scrape_scope(&root, &source, &item, saved.series_root.as_deref())?;
        Ok(root)
    }
    pub async fn preview_scrape(
        self: &Arc<Self>,
        item_id: &str,
        options: ScrapeOptions,
    ) -> Result<ScrapePlan> {
        self.preview_scrape_with_cancel(item_id, options, None)
            .await
    }
    pub(crate) async fn preview_scrape_with_cancel(
        self: &Arc<Self>,
        item_id: &str,
        options: ScrapeOptions,
        cancellation: Option<Arc<AtomicBool>>,
    ) -> Result<ScrapePlan> {
        self.preview_scrape_owned(item_id, options, cancellation, None)
            .await
    }
    pub(crate) async fn preview_intake_scrape(
        self: &Arc<Self>,
        item_id: &str,
        options: ScrapeOptions,
        entry_id: &str,
        revision: &str,
        cancellation: Option<Arc<AtomicBool>>,
    ) -> Result<ScrapePlan> {
        self.preview_scrape_owned(item_id, options, cancellation, Some((entry_id, revision)))
            .await
    }
    async fn preview_scrape_owned(
        self: &Arc<Self>,
        item_id: &str,
        options: ScrapeOptions,
        cancellation: Option<Arc<AtomicBool>>,
        intake: Option<(&str, &str)>,
    ) -> Result<ScrapePlan> {
        let _permit = self
            .organization_gate
            .clone()
            .try_acquire_owned()
            .map_err(|_| AppError::new("busy", "Another library operation is running."))?;
        if !options.nfo && !options.artwork {
            return Err(AppError::new(
                "validation",
                "Choose metadata or artwork to scrape.",
            ));
        }
        let item = self
            .db
            .get::<LibraryItem>("library", item_id)?
            .ok_or_else(|| {
                AppError::new(
                    "not_found",
                    "Identify a library file before scraping metadata.",
                )
            })?;
        let job = self.job("scrape_preview", &item.media.title)?;
        let flag = cancellation.unwrap_or_else(|| Arc::new(AtomicBool::new(false)));
        lock(&self.cancellations)?.insert(job.id.clone(), flag.clone());
        let result = async {
            let mut saved = cancellable(
                &flag,
                self.prepare_scrape_preview(item, options, self.settings()?, intake.is_some()),
            )
            .await?;
            cancelled(&flag)?;
            if let Some((entry_id, revision)) = intake {
                saved.intake_entry_id = Some(entry_id.into());
                self.publish_intake_scrape(entry_id, revision, &saved.plan.id, &saved, &flag)?;
            } else {
                self.db.put("scrape_plans", &saved.plan.id, &saved)?;
            }
            self.emit("library", "Metadata preview ready");
            Ok(saved.plan)
        }
        .await;
        lock(&self.cancellations)?.remove(&job.id);
        self.finish(job, &result.as_ref().map(|_| ()).map_err(Clone::clone))?;
        result
    }
    async fn prepare_scrape_preview(
        &self,
        item: LibraryItem,
        options: ScrapeOptions,
        settings: Settings,
        intake: bool,
    ) -> Result<SavedScrapePlan> {
        // An external identity can only be resolved to TMDB for an item the
        // library scan actually recognized. Persisted foreign identities
        // without scan evidence must be reviewed in TMDB before they re-enter
        // automation.
        let scanned = item.recognition.is_some();
        let imdb = item.media.imdb_id.as_deref().filter(|_| {
            scanned
                && item.media.provider == MetadataProviderKind::Imdb
                && item.media.episode_group.is_none()
        });
        let tvdb = (scanned
            && item.media.provider == MetadataProviderKind::Tvdb
            && item.media.kind == "tv"
            && item.media.id > 0
            && item.media.episode_group.is_none())
        .then_some(item.media.id);
        if imdb.is_none() && tvdb.is_none() {
            item.media.require_tmdb()?;
        }
        let root = item_root(&settings, &item)?;
        let source = checked_file(&root, Path::new(&item.path))?;
        let signature = source_signature(&source)?;
        let disc = crate::organize::bluray_root(&source).filter(|path| path.starts_with(&root));
        let disc_season = disc.and_then(Path::parent).filter(|path| {
            item.media.kind == "tv"
                && item
                    .recognition
                    .as_ref()
                    .and_then(|r| r.season)
                    .is_some_and(|season| {
                        path.file_name()
                            .and_then(|name| name.to_str())
                            .is_some_and(|name| {
                                crate::recognize::season_folder_number(name) == Some(season)
                            })
                    })
        });
        let disc_series = disc_season
            .and_then(Path::parent)
            .filter(|series| *series != root && series.starts_with(&root))
            .and_then(Path::to_str);
        let intake_series = if intake && item.media.kind == "tv" {
            let directory = disc.unwrap_or(&source).parent();
            directory
                .and_then(|directory| {
                    let season = item.recognition.as_ref()?.season?;
                    if directory
                        .file_name()
                        .and_then(|name| name.to_str())
                        .and_then(crate::recognize::season_folder_number)
                        == Some(season)
                    {
                        directory.parent()
                    } else {
                        Some(directory)
                    }
                })
                .filter(|directory| *directory != root && directory.starts_with(&root))
                .filter(|directory| {
                    let Some(name) = directory.file_name().and_then(|name| name.to_str()) else {
                        return false;
                    };
                    let recognized = crate::recognize::recognize(name);
                    recognized.season_conflict != Some(true)
                        && recognized.tmdb_ids.as_deref().map_or_else(
                            || {
                                crate::recognize::matches_media_title(
                                    &item.media,
                                    &recognized.title,
                                ) && recognized
                                    .year
                                    .is_none_or(|year| item.media.year.parse::<u32>() == Ok(year))
                            },
                            |ids| ids == [item.media.id],
                        )
                })
                .and_then(Path::to_str)
        } else {
            None
        };
        let series = self.scrape_scope(
            &root,
            &source,
            &item,
            options
                .series_root
                .as_deref()
                .or(intake_series)
                .or(disc_series),
        )?;
        let selected_media = if let Some(imdb) = imdb {
            if crate::providers::imdb::imdb_number(imdb).ok() != Some(item.media.id) {
                return Err(AppError::new("metadata_identity", "Check the IMDb ID."));
            }
            let provider = self.metadata_provider_for(MetadataProviderKind::Tmdb)?;
            let matches = provider
                .find_by_imdb(imdb, &item.media.kind, &settings.language)
                .await?;
            let [media] = matches.as_slice() else {
                return Err(AppError::new(
                    "metadata_identity",
                    "The IMDb ID did not resolve to one TMDB title. Review the library match before scraping.",
                ));
            };
            media.clone()
        } else if let Some(tvdb) = tvdb {
            let matches = self
                .tmdb()?
                .find_show_by_tvdb(tvdb, &settings.language)
                .await?;
            let [media] = matches.as_slice() else {
                return Err(AppError::new(
                    "metadata_identity",
                    "The TVDB ID did not resolve to one TMDB show. Review the library match before scraping.",
                ));
            };
            media.clone()
        } else {
            self.pin_episode_order(&item.media).await?
        };
        let metadata_settings = metadata_key(&settings, &selected_media)?;
        let mut metadata = self
            .ordered_rich_details(&selected_media, &settings.language)
            .await?;
        if metadata.media.id != selected_media.id
            || metadata.media.kind != selected_media.kind
            || metadata.media.provider != selected_media.provider
            || !metadata.media.same_episode_order(&selected_media)
            || imdb
                .zip(metadata.imdb_id.as_deref())
                .is_some_and(|(saved, fetched)| saved != fetched)
            || tvdb
                .zip(metadata.tvdb_id)
                .is_some_and(|(saved, fetched)| saved != fetched)
        {
            return Err(AppError::new(
                "intake_identity",
                "Metadata provider returned a different media identity.",
            ));
        }
        if let Some(imdb) = imdb {
            metadata.media.imdb_id = Some(imdb.to_owned());
            metadata.imdb_id = Some(imdb.to_owned());
        }
        if let Some(tvdb) = tvdb {
            metadata.tvdb_id = Some(tvdb);
        }
        let parent = source
            .parent()
            .ok_or_else(|| AppError::new("scrape_layout", "The video has no parent directory."))?;
        let stem = source
            .file_stem()
            .and_then(|s| s.to_str())
            .ok_or_else(|| AppError::new("filesystem", "Unsupported filename encoding."))?;
        let mut entries = Vec::new();
        if item.media.kind == "movie" {
            let artwork_path = |name| match disc {
                Some(disc) => disc.join(name),
                None => parent.join(format!("{stem}-{name}")),
            };
            let fanart = if options.artwork {
                self.enrich_scrape_artwork(&mut metadata, None, &settings.language)
                    .await?
            } else {
                crate::providers::FanartExtras::default()
            };
            if options.nfo {
                add_nfo(
                    &mut entries,
                    disc.map_or_else(
                        || source.with_extension("nfo"),
                        |disc| disc.join("movie.nfo"),
                    ),
                    "movie_nfo",
                    nfo::media(&metadata)?,
                    &options,
                )?;
            }
            if options.artwork {
                for (name, kind, url) in movie_artwork(&metadata, &fanart) {
                    add_image(&mut entries, artwork_path(name), kind, url, &options)?;
                }
            }
        } else if item.media.kind == "tv" {
            let parent = disc
                .and_then(Path::parent)
                .filter(|directory| directory.starts_with(&root))
                .unwrap_or(parent);
            let recognition = item.recognition.as_ref().ok_or_else(|| {
                AppError::new(
                    "library_episodes",
                    "Confirm the file's season and episodes before scraping.",
                )
            })?;
            let season = recognition.season.ok_or_else(|| {
                AppError::new(
                    "library_episodes",
                    "Confirm the file's season before scraping.",
                )
            })?;
            if (recognition.episodes.is_empty() && (disc_season.is_none() || series.is_none()))
                || recognition.episodes.len() > 500
            {
                return Err(AppError::new(
                    "library_episodes",
                    "Confirm the episodes in this file before scraping.",
                ));
            }
            let mut season_metadata = self
                .ordered_season(&selected_media, season, &settings.language)
                .await?;
            if season_metadata.season != season {
                return Err(AppError::new(
                    "scrape_episode_missing",
                    "TMDB returned a different season from the confirmed scope.",
                ));
            }
            let fanart = if options.artwork {
                self.enrich_scrape_artwork(&mut metadata, Some(season), &settings.language)
                    .await?
            } else {
                crate::providers::FanartExtras::default()
            };
            if season_metadata.poster.is_none() {
                season_metadata.poster = fanart.season_poster.clone();
            }
            let mut numbers = recognition.episodes.clone();
            numbers.sort_unstable();
            numbers.dedup();
            let episodes: Vec<_> = numbers
                .iter()
                .map(|number| {
                    season_metadata
                        .episodes
                        .iter()
                        .find(|ep| ep.episode == *number && ep.season == season)
                        .cloned()
                        .ok_or_else(|| {
                            AppError::new(
                                "scrape_episode_missing",
                                "TMDB has no metadata for an episode confirmed in this file.",
                            )
                        })
                })
                .collect::<Result<_>>()?;
            if options.nfo && !episodes.is_empty() {
                add_nfo(
                    &mut entries,
                    disc.map_or_else(
                        || source.with_extension("nfo"),
                        |disc| disc.join("episode.nfo"),
                    ),
                    "episode_nfo",
                    nfo::episodes(&metadata, &episodes)?,
                    &options,
                )?;
            }
            if options.artwork && !episodes.is_empty() {
                add_image(
                    &mut entries,
                    disc.map_or_else(
                        || parent.join(format!("{stem}-thumb")),
                        |disc| disc.join("thumb"),
                    ),
                    "thumb",
                    episodes.first().and_then(|ep| ep.still.as_deref()),
                    &options,
                )?;
            }
            if let Some(series) = &series {
                if options.nfo {
                    add_nfo(
                        &mut entries,
                        series.join("tvshow.nfo"),
                        "show_nfo",
                        nfo::media(&metadata)?,
                        &options,
                    )?;
                    if parent != series {
                        add_nfo(
                            &mut entries,
                            parent.join("season.nfo"),
                            "season_nfo",
                            nfo::ordered_season(&metadata, &season_metadata)?,
                            &options,
                        )?;
                    }
                }
                if options.artwork {
                    add_image(
                        &mut entries,
                        series.join("poster"),
                        "poster",
                        metadata.media.poster.as_deref(),
                        &options,
                    )?;
                    add_image(
                        &mut entries,
                        series.join("fanart"),
                        "fanart",
                        metadata.media.backdrop.as_deref(),
                        &options,
                    )?;
                    add_image(
                        &mut entries,
                        series.join("banner"),
                        "banner",
                        fanart.banner.as_deref(),
                        &options,
                    )?;
                    add_image(
                        &mut entries,
                        series.join("clearart"),
                        "clearart",
                        fanart.clearart.as_deref(),
                        &options,
                    )?;
                    add_image(
                        &mut entries,
                        series.join("thumb"),
                        "media_thumb",
                        fanart.thumb.as_deref(),
                        &options,
                    )?;
                    add_image(
                        &mut entries,
                        series.join("logo"),
                        "logo",
                        fanart.logo.as_deref(),
                        &options,
                    )?;
                    add_image(
                        &mut entries,
                        series.join("landscape"),
                        "landscape",
                        fanart.landscape.as_deref(),
                        &options,
                    )?;
                    if parent != series {
                        add_image(
                            &mut entries,
                            parent.join("poster"),
                            "season_poster",
                            season_metadata.poster.as_deref(),
                            &options,
                        )?;
                        add_image(
                            &mut entries,
                            parent.join("banner"),
                            "season_banner",
                            fanart.season_banner.as_deref(),
                            &options,
                        )?;
                        add_image(
                            &mut entries,
                            parent.join("thumb"),
                            "season_thumb",
                            fanart.season_thumb.as_deref(),
                            &options,
                        )?;
                        add_image(
                            &mut entries,
                            parent.join("landscape"),
                            "season_landscape",
                            fanart
                                .season_thumb
                                .as_deref()
                                .or(fanart.season_banner.as_deref()),
                            &options,
                        )?;
                    }
                    if options.all_season_artwork {
                        for art in &fanart.season_inventory {
                            if art.season == season {
                                continue;
                            }
                            let directory = series.join(format!("Season {}", art.season));
                            if !directory.is_dir() {
                                continue;
                            }
                            add_image(
                                &mut entries,
                                directory.join("poster"),
                                "season_poster",
                                art.poster.as_deref(),
                                &options,
                            )?;
                            add_image(
                                &mut entries,
                                directory.join("banner"),
                                "season_banner",
                                art.banner.as_deref(),
                                &options,
                            )?;
                            add_image(
                                &mut entries,
                                directory.join("thumb"),
                                "season_thumb",
                                art.thumb.as_deref(),
                                &options,
                            )?;
                            add_image(
                                &mut entries,
                                directory.join("landscape"),
                                "season_landscape",
                                art.thumb.as_deref().or(art.banner.as_deref()),
                                &options,
                            )?;
                        }
                    }
                }
            }
        } else {
            return Err(AppError::new("validation", "Unsupported media kind."));
        }
        if entries.is_empty() {
            return Err(AppError::new(
                "scrape_empty",
                "No requested metadata or artwork is available.",
            ));
        }
        let plan = ScrapePlan {
            id: id(),
            item_id: item.id.clone(),
            media: metadata.media.clone(),
            source: source.to_string_lossy().into_owned(),
            language: settings.language,
            entries,
            created_at: now(),
        };
        let saved = SavedScrapePlan {
            plan: plan.clone(),
            item,
            root: root.to_string_lossy().into_owned(),
            signature,
            series_root: series.map(|p| p.to_string_lossy().into_owned()),
            batch_id: None,
            intake_entry_id: None,
            metadata_key: Some(metadata_settings),
        };
        self.verify_scrape_source(&saved)?;
        self.db.put(
            "media_metadata",
            &metadata.media.subscription_key(None),
            &metadata,
        )?;
        Ok(saved)
    }
    pub async fn execute_scrape(self: &Arc<Self>, plan_id: &str) -> Result<ScrapeResult> {
        self.execute_scrape_with_cancel(plan_id, None, true).await
    }
    pub(crate) async fn execute_scrape_with_cancel(
        self: &Arc<Self>,
        plan_id: &str,
        cancellation: Option<Arc<AtomicBool>>,
        refresh: bool,
    ) -> Result<ScrapeResult> {
        let provider = HttpArtwork {
            client: self.http.clone(),
            origins: HttpArtwork::default_origins(),
        };
        self.execute_scrape_using_cancel(plan_id, &provider, cancellation, None, refresh)
            .await
    }
    pub(crate) async fn execute_intake_scrape(
        self: &Arc<Self>,
        plan_id: &str,
        entry_id: &str,
        cancellation: Option<Arc<AtomicBool>>,
    ) -> Result<ScrapeResult> {
        self.validate_intake_scrape(entry_id, plan_id)?;
        let provider = HttpArtwork {
            client: self.http.clone(),
            origins: HttpArtwork::default_origins(),
        };
        self.execute_scrape_using_cancel(plan_id, &provider, cancellation, Some(entry_id), false)
            .await
    }
    /// Provider injection keeps artwork transport independently testable and reusable by future providers.
    pub async fn execute_scrape_using(
        self: &Arc<Self>,
        plan_id: &str,
        artwork: &dyn ArtworkProvider,
    ) -> Result<ScrapeResult> {
        self.execute_scrape_using_cancel(plan_id, artwork, None, None, true)
            .await
    }
    async fn execute_scrape_using_cancel(
        self: &Arc<Self>,
        plan_id: &str,
        artwork: &dyn ArtworkProvider,
        cancellation: Option<Arc<AtomicBool>>,
        intake_owner: Option<&str>,
        refresh: bool,
    ) -> Result<ScrapeResult> {
        let _permit = self
            .organization_gate
            .clone()
            .try_acquire_owned()
            .map_err(|_| AppError::new("busy", "Another library operation is running."))?;
        self.require_individual_scrape(plan_id)?;
        let saved = self
            .db
            .get::<SavedScrapePlan>("scrape_plans", plan_id)?
            .ok_or_else(|| {
                AppError::new(
                    "not_found",
                    "Metadata preview expired. Generate a new preview.",
                )
            })?;
        match (saved.intake_entry_id.as_deref(), intake_owner) {
            (None, None) => {}
            (Some(owner), Some(expected)) if owner == expected => {}
            _ => return Err(intake_owned()),
        }
        self.verify_scrape_source(&saved)?;
        let source_path = saved.plan.source.clone();
        let refresh_media = saved.plan.media.clone();
        let job = self.job("scrape", &saved.plan.media.title)?;
        let flag = cancellation.unwrap_or_else(|| Arc::new(AtomicBool::new(false)));
        lock(&self.cancellations)?.insert(job.id.clone(), flag.clone());
        let result = self.perform_scrape(saved, &job.id, &flag, artwork).await;
        lock(&self.cancellations)?.remove(&job.id);
        self.finish(job, &result.as_ref().map(|_| ()).map_err(Clone::clone))?;
        let result = result?;
        if refresh {
            let mut paths = vec![source_path];
            paths.extend(result.created.iter().chain(&result.replaced).cloned());
            self.refresh_after_scrape(&[crate::media_server::refresh::RefreshFiles {
                media: Some(&refresh_media),
                paths,
                sidecars_updated: true,
            }])
            .await?;
        }
        Ok(result)
    }
    pub(crate) async fn refresh_after_scrape(
        &self,
        paths: &[crate::media_server::refresh::RefreshFiles<'_>],
    ) -> Result<()> {
        if self.has_media_servers()? {
            if let Err(error) = self.refresh_libraries_for_paths(paths).await {
                self.notify_localized(
                    "warning",
                    &format!(
                        "Sidecars saved, but media server refresh failed: {}",
                        error.message
                    ),
                    Some(LocalizedMessage::ScrapeRefreshFailed {
                        code: error.code,
                        message: error.message,
                    }),
                )?;
            }
        }
        Ok(())
    }
    async fn perform_scrape(
        self: &Arc<Self>,
        saved: SavedScrapePlan,
        job_id: &str,
        flag: &Arc<AtomicBool>,
        artwork: &dyn ArtworkProvider,
    ) -> Result<ScrapeResult> {
        let root = self.verify_scrape_source(&saved)?;
        let mut staged = HashMap::new();
        let mut total_bytes = 0usize;
        // Preflight every destination and stage every download before publishing any sidecar.
        for entry in &saved.plan.entries {
            cancelled(flag)?;
            if entry.disposition == SidecarDisposition::Preserve {
                continue;
            }
            let destination = Path::new(&entry.path);
            checked_directory(&root, sidecar_parent(destination)?)?;
            let backup = if entry.disposition == SidecarDisposition::Replace {
                let backup = entry.backup_path.as_deref().ok_or_else(|| {
                    AppError::new(
                        "invalid_data",
                        "Replacement preview is missing a backup path.",
                    )
                })?;
                let backup = Path::new(backup);
                checked_directory(&root, backup.parent().unwrap_or(backup))?;
                Some(backup)
            } else {
                None
            };
            if let Some(journal) = self.db.get::<ArtifactJournal>(
                "scrape_artifacts",
                &format!("{}:{}", saved.plan.id, entry.id),
            )? {
                if exists(destination)? {
                    checked_file(&root, destination)?;
                    if file_matches(destination, &journal)? {
                        if let Some(backup) = backup {
                            checked_file(&root, backup)?;
                        }
                        continue;
                    }
                    return Err(AppError::new(
                        "destination_changed",
                        "A sidecar written by this preview changed. Generate a new preview.",
                    ));
                }
                if journal.complete {
                    return Err(AppError::new(
                        "destination_changed",
                        "A sidecar written by this preview was removed. Generate a new preview.",
                    ));
                }
            } else if backup.is_none() && exists(destination)? {
                return Err(AppError::new(
                    "collision",
                    "A sidecar appeared after preview. Generate a new preview.",
                ));
            }
            if let Some(backup) = backup {
                if !exists(destination)? {
                    return Err(AppError::new(
                        "destination_changed",
                        "A sidecar selected for replacement was removed. Generate a new preview.",
                    ));
                }
                if exists(backup)? {
                    return Err(AppError::new(
                        "collision",
                        "A sidecar backup appeared after preview. Generate a new preview.",
                    ));
                }
            }
            let bytes = if let Some(text) = &entry.nfo_text {
                text.as_bytes().to_vec()
            } else if let Some(url) = &entry.image_url {
                fetch_image(artwork, url, destination.to_path_buf(), flag).await?
            } else {
                return Err(AppError::new(
                    "invalid_data",
                    "Metadata preview has no payload.",
                ));
            };
            total_bytes += bytes.len();
            if total_bytes > 64 * 1024 * 1024 {
                return Err(AppError::new(
                    "metadata_limit",
                    "Artwork for this preview exceeds the 64 MiB staging limit.",
                ));
            }
            staged.insert(entry.id.clone(), bytes);
        }
        cancelled(flag)?;
        let engine = self.clone();
        let flag = flag.clone();
        let job_id = job_id.to_owned();
        tokio::task::spawn_blocking(move || -> Result<ScrapeResult> {
            let _intake = if saved.intake_entry_id.is_some() {
                Some(lock(&engine.intake_config_gate)?)
            } else {
                None
            };
            let mut result = ScrapeResult {
                id: saved.plan.id.clone(),
                job_id: job_id.clone(),
                item_id: saved.item.id.clone(),
                created: vec![],
                preserved: vec![],
                replaced: vec![],
                completed_at: String::new(),
            };
            let total = saved.plan.entries.len() as u32;
            for (index, entry) in saved.plan.entries.iter().enumerate() {
                cancelled(&flag)?;
                engine.verify_scrape_source(&saved)?;
                if entry.disposition == SidecarDisposition::Preserve {
                    result.preserved.push(entry.path.clone());
                    continue;
                }
                let destination = Path::new(&entry.path);
                checked_directory(&root, sidecar_parent(destination)?)?;
                let key = format!("{}:{}", saved.plan.id, entry.id);
                if let Some(bytes) = staged.remove(&entry.id) {
                    let journal = ArtifactJournal {
                        hash: hash(&bytes),
                        size: bytes.len() as u64,
                        complete: false,
                    };
                    engine.db.put("scrape_artifacts", &key, &journal)?;
                    if entry.disposition == SidecarDisposition::Replace {
                        let backup = entry.backup_path.as_deref().ok_or_else(|| {
                            AppError::new(
                                "invalid_data",
                                "Replacement preview is missing a backup path.",
                            )
                        })?;
                        let backup = Path::new(backup);
                        if exists(backup)? {
                            return Err(AppError::new(
                                "collision",
                                "A sidecar backup appeared after preview. Generate a new preview.",
                            ));
                        }
                        if !exists(destination)? {
                            return Err(AppError::new(
                                "destination_changed",
                                "A sidecar selected for replacement was removed. Generate a new preview.",
                            ));
                        }
                        fs::rename(destination, backup).map_err(|error| {
                            AppError::new(
                                "filesystem",
                                format!("Could not back up the existing sidecar: {error}"),
                            )
                        })?;
                        if let Err(error) = write_exclusive(destination, &bytes) {
                            let _ = fs::rename(backup, destination);
                            return Err(error);
                        }
                        result.replaced.push(entry.path.clone());
                    } else {
                        write_exclusive(destination, &bytes)?;
                        result.created.push(entry.path.clone());
                    }
                    let mut complete = journal;
                    complete.complete = true;
                    engine.db.put("scrape_artifacts", &key, &complete)?;
                } else {
                    let mut journal: ArtifactJournal = engine
                        .db
                        .get("scrape_artifacts", &key)?
                        .ok_or_else(|| AppError::new("internal", "Missing sidecar journal."))?;
                    checked_file(&root, destination)?;
                    if !file_matches(destination, &journal)? {
                        return Err(AppError::new(
                            "destination_changed",
                            "A previously written sidecar changed.",
                        ));
                    }
                    journal.complete = true;
                    engine.db.put("scrape_artifacts", &key, &journal)?;
                    if entry.disposition == SidecarDisposition::Replace {
                        result.replaced.push(entry.path.clone());
                    } else {
                        result.created.push(entry.path.clone());
                    }
                }
                engine.db.update::<Job>("jobs", &job_id, |job| {
                    job.localized_detail = Some(LocalizedMessage::ScrapeProgress {
                        completed: index as u32 + 1,
                        total,
                    });
                    job.detail = format!("Saved {} of {total} sidecars", index + 1);
                })?;
                engine.emit("jobs", "Metadata progress");
            }
            cancelled(&flag)?;
            engine.verify_scrape_source(&saved)?;
            let mut media = saved.plan.media.clone();
            if matches!(
                saved.item.media.provider,
                MetadataProviderKind::Imdb | MetadataProviderKind::Tvdb
            ) {
                media.provider = saved.item.media.provider;
                media.id = saved.item.media.id;
            }
            engine
                .db
                .update::<LibraryItem>("library", &saved.item.id, |item| item.media = media)?;
            result.completed_at = now();
            engine.db.put("scrape_history", &result.id, &result)?;
            engine.db.put("job_results", &job_id, &result)?;
            engine.db.delete("scrape_plans", &saved.plan.id)?;
            engine.emit("library", "Metadata sidecars saved");
            Ok(result)
        })
        .await
        .map_err(|_| AppError::new("internal", "Metadata write task failed."))?
    }
}
fn sidecar_parent(destination: &Path) -> Result<&Path> {
    destination
        .parent()
        .ok_or_else(|| AppError::new("scrape_layout", "The sidecar has no parent directory."))
}

pub(crate) fn write_exclusive(destination: &Path, bytes: &[u8]) -> Result<()> {
    let mut temporary = tempfile::NamedTempFile::new_in(sidecar_parent(destination)?)?;
    temporary.write_all(bytes)?;
    temporary.flush()?;
    temporary.as_file().sync_all()?;
    temporary.persist_noclobber(destination).map_err(|error| {
        if error.error.kind() == std::io::ErrorKind::AlreadyExists {
            AppError::new(
                "collision",
                "A sidecar appeared after preview. Existing files were preserved.",
            )
        } else {
            error.error.into()
        }
    })?;
    Ok(())
}
