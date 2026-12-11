pub mod connections;
pub mod directory;
pub mod files;
mod music;
pub mod removal;
pub mod selection;
pub mod settings;
pub mod source;
pub(crate) mod space;
use crate::{
    models::*,
    providers::endpoint,
    service::{id, lock, now, CachedRelease},
    AppError, Engine, Result,
};
pub(crate) use music::MusicSubmission;
use sha2::{Digest, Sha256};
use std::sync::atomic::{AtomicBool, Ordering};

pub(crate) struct WorkflowSubmission {
    pub downloader_id: Option<String>,
    pub classification: crate::classification::PreparedClassification,
    pub key: String,
    pub connection_key: String,
    pub cached: crate::service::CachedRelease,
    pub rule_revision: Option<String>,
    pub run_id: String,
    pub node_id: String,
    pub resource_id: String,
    pub rule_groups: Vec<String>,
    pub rule_priority: Option<ReleaseRulePriority>,
    pub download_directory: Option<String>,
    pub requested_directory: Option<String>,
    pub labels: Vec<String>,
}
pub(crate) struct SubscriptionPolicies<'a> {
    pub rules: &'a crate::filters::rules::RuleSet,
    pub classification: &'a crate::classification::PreparedClassification,
}
/// Authorization and the private source snapshot are kept out of the durable
/// Telegram session. Submission is never dropped after its write boundary.
pub(crate) struct TelegramSubmission<'a> {
    pub connection: &'a crate::messaging::config::TelegramConnection,
    pub cancelled: &'a AtomicBool,
    pub cached: crate::service::CachedRelease,
    pub directory_policy_revision: Option<&'a str>,
    pub directory_choice_id: Option<&'a str>,
    pub recognition_rules: RecognitionSnapshot,
}
impl TelegramSubmission<'_> {
    fn check(&self, engine: &Engine, downloader: Option<&str>, task: &DownloadTask) -> Result<()> {
        if self.cancelled.load(Ordering::Relaxed) {
            return Err(AppError::new(
                "cancelled",
                "Download cancelled before submission.",
            ));
        }
        if let Some(revision) = self.directory_policy_revision {
            let changed = || {
                AppError::new(
                    "download_destination_changed",
                    "The reviewed directory policy changed. Review the destination again.",
                )
            };
            let policy = engine.source_directories(downloader)?;
            if policy.revision != revision {
                return Err(changed());
            }
            let entry = policy
                .directories
                .iter()
                .find(|entry| Some(entry.id.as_str()) == self.directory_choice_id)
                .ok_or_else(changed)?;
            let media = task.media.as_ref().ok_or_else(changed)?;
            let category = task
                .classification
                .as_ref()
                .and_then(|snapshot| snapshot.effective.as_ref());
            if !entry.enabled
                || entry
                    .media_kind
                    .as_ref()
                    .is_some_and(|kind| kind != &media.kind)
                || entry
                    .category_id
                    .as_ref()
                    .is_some_and(|id| category.is_none_or(|category| &category.category_id != id))
            {
                return Err(changed());
            }
            let mut parts = Vec::new();
            if entry.media_kind.is_none() && entry.type_folder {
                parts.push(media.kind.clone());
            }
            if entry.category_id.is_none() && entry.category_folder {
                if let Some(category) = category {
                    parts.extend(category.path.iter().cloned());
                }
            }
            let directory = source::joined(&entry.path, &parts);
            if task.requested_directory.as_deref() != Some(directory.as_str()) {
                return Err(changed());
            }
        }
        Ok(())
    }
}
#[derive(Default)]
struct SubmissionOverrides<'a> {
    expected_destination: Option<&'a str>,
    downloader_id: Option<&'a str>,
    directory: Option<&'a str>,
    category: Option<&'a str>,
    music: Option<MusicSubmission<'a>>,
    telegram: Option<&'a TelegramSubmission<'a>>,
}
pub(crate) fn workflow_connection_key(settings: &Settings) -> Result<String> {
    let username = match settings.downloader_kind {
        DownloaderKind::Qbittorrent => &settings.qbittorrent_username,
        DownloaderKind::Transmission => &settings.transmission_username,
        DownloaderKind::Rtorrent => &settings.rtorrent_username,
    };
    Ok(hex::encode(Sha256::digest(
        format!("{}\0{username}", connection_key(settings)?).as_bytes(),
    )))
}

pub(crate) fn terminal(state: DownloadTaskState) -> bool {
    matches!(
        state,
        DownloadTaskState::Retired | DownloadTaskState::Failed
    )
}
pub(crate) fn needs_review(state: DownloadTaskState) -> bool {
    matches!(
        state,
        DownloadTaskState::Error
            | DownloadTaskState::Missing
            | DownloadTaskState::Unmatched
            | DownloadTaskState::Uncertain
            | DownloadTaskState::OutsideCategory
            | DownloadTaskState::ConnectionChanged
    )
}
pub(crate) fn acquisition_state(task: &DownloadTask, scope: &AcquisitionScope) -> AcquisitionState {
    use DownloadTaskState::*;
    match task.state {
        Retired => AcquisitionState::Ignored,
        Failed => AcquisitionState::Failed,
        Submitting => AcquisitionState::Pending,
        _ if *scope == AcquisitionScope::Legacy => AcquisitionState::Uncertain,
        Awaiting | Downloading | Paused | Checking | Moving | Completed | Untracked => {
            AcquisitionState::Submitted
        }
        _ => AcquisitionState::Uncertain,
    }
}
pub(crate) fn connection_key(settings: &Settings) -> Result<String> {
    let (kind, base) = match settings.downloader_kind {
        DownloaderKind::Qbittorrent => ("qbittorrent", endpoint(&settings.qbittorrent_url, "")?),
        DownloaderKind::Transmission => (
            "transmission",
            crate::providers::transmission::rpc_endpoint(&settings.transmission_url)?,
        ),
        DownloaderKind::Rtorrent => (
            "rtorrent",
            crate::providers::rtorrent::rpc_endpoint(&settings.rtorrent_url)?,
        ),
    };
    let normalized = url::Url::parse(&base)
        .map_err(|_| AppError::new("configuration", "Invalid downloader URL."))?;
    Ok(hex::encode(Sha256::digest(
        format!("{kind}\0{}", normalized.as_str()).as_bytes(),
    )))
}
pub(crate) fn observed_state(download: &Download) -> (DownloadTaskState, Option<String>) {
    use DownloadTaskState::*;
    let state = match download.state.as_str() {
        "error" | "missingFiles" => Error,
        "checkingDL" | "checkingUP" | "checkingResumeData" => Checking,
        "moving" => Moving,
        "uploading" | "forcedUP" | "stalledUP" | "pausedUP" | "stoppedUP" | "queuedUP"
            if download.progress >= 1.0 =>
        {
            Completed
        }
        "pausedDL" | "pausedUP" | "stoppedDL" | "stoppedUP" => Paused,
        "downloading" | "forcedDL" | "metaDL" | "forcedMetaDL" | "allocating" | "stalledDL"
        | "queuedDL" | "queuedUP" => Downloading,
        _ => Uncertain,
    };
    let code = match state {
        Error => Some("download_error"),
        Uncertain => Some("download_state"),
        _ => None,
    };
    (state, code.map(str::to_owned))
}

// A provider title is display content, never evidence of torrent identity.
fn candidates<'a>(task: &DownloadTask, downloads: &'a [Download]) -> Vec<&'a Download> {
    downloads
        .iter()
        .filter(|download| {
            task.reference
                .as_ref()
                .is_some_and(|tag| download.tags.contains(tag))
                || task_has_hash(task, &download.hash)
                || (task.reference.is_none()
                    && task.torrent_hash.is_none()
                    && task.info_hash.is_none()
                    && hex::encode(Sha256::digest(format!("btih:{}", download.hash).as_bytes()))
                        == task.release_id)
        })
        .collect()
}

fn expected_hash(task: &DownloadTask, hash: &str) -> bool {
    crate::torrent::matches_hash(
        task.info_hash.as_deref(),
        task.alternate_info_hash.as_deref(),
        hash,
    )
}

fn task_has_hash(task: &DownloadTask, hash: &str) -> bool {
    expected_hash(task, hash) || task.torrent_hash.as_deref() == Some(hash)
}

fn observe(task: &mut DownloadTask, download: &Download, checked: &str) {
    task.torrent_hash = Some(download.hash.clone());
    task.progress = download.progress;
    task.downloader_state = Some(download.state.clone());
    task.content_path = Some(download.content_path.clone());
    task.last_seen_at = Some(checked.into());
    (task.state, task.error_code) = if download.category == "moviepilot" {
        observed_state(download)
    } else {
        (
            DownloadTaskState::OutsideCategory,
            Some("download_category".into()),
        )
    };
}

fn same_import_order(task: &DownloadTask, record: &SubscriptionAcquisition) -> bool {
    task.media
        .as_ref()
        .map_or(record.episode_group.is_none(), |media| {
            media.id == record.media_id
                && media.kind == record.media_kind
                && media.episode_group == record.episode_group
        })
}

fn import_order_conflict(record: &mut SubscriptionAcquisition) {
    record.state = AcquisitionState::Uncertain;
    record.error_code = Some("download_order_conflict".into());
}

impl Engine {
    fn ensure_untracked_hashes(
        &self,
        primary: Option<&str>,
        alternate: Option<&str>,
        own_task: Option<&str>,
    ) -> Result<()> {
        if primary.is_none() && alternate.is_none() {
            return Ok(());
        }
        if self
            .db
            .list::<DownloadTask>("download_tasks")?
            .iter()
            .any(|task| {
                Some(task.id.as_str()) != own_task
                    && !terminal(task.state)
                    && [
                        primary,
                        alternate,
                        alternate.and_then(|hash| hash.get(..40)),
                    ]
                    .into_iter()
                    .flatten()
                    .any(|hash| task_has_hash(task, hash))
            })
        {
            return Err(AppError::new(
                "duplicate",
                "A download already tracks this torrent.",
            ));
        }
        Ok(())
    }

    pub fn download_history(&self) -> Result<DownloadHistory> {
        Ok(DownloadHistory {
            tasks: self.db.list("download_tasks")?,
            monitor: self.db.get("download_monitor", "latest")?,
        })
    }

    pub(crate) fn visible_download_history(&self) -> Result<DownloadHistory> {
        let mut history = self.download_history()?;
        let hidden: std::collections::HashSet<_> = self
            .db
            .write_once(|tx| tx.list_ids("hidden_download_history"))?
            .into_iter()
            .collect();
        history.tasks.retain(|task| !hidden.contains(&task.id));
        Ok(history)
    }

    pub(crate) fn remove_download_history(&self, task_id: &str, confirmed: bool) -> Result<()> {
        if !confirmed {
            return Err(AppError::new(
                "confirmation_required",
                "Confirm which download record to remove.",
            ));
        }
        self.db.write_once(|tx| {
            if task_id.is_empty()
                || task_id.len() > 512
                || tx.get_raw("download_tasks", task_id)?.is_none()
            {
                return Err(AppError::new(
                    "not_found",
                    "The history record was removed.",
                ));
            }
            tx.put("hidden_download_history", task_id, &true)
        })?;
        self.emit("downloads", "History record removed");
        Ok(())
    }

    pub(crate) fn import_download_tasks(&self) -> Result<()> {
        let key = connection_key(&self.settings()?).ok();
        for mut record in self.acquisitions()? {
            if record.download_task_id.is_some()
                || matches!(
                    record.state,
                    AcquisitionState::Failed | AcquisitionState::Ignored
                )
            {
                continue;
            }
            let media = self
                .subscriptions()?
                .into_iter()
                .find(|sub| {
                    sub.id == record.subscription_id
                        && sub.media.id == record.media_id
                        && sub.media.kind == record.media_kind
                        && sub.media.episode_group == record.episode_group
                })
                .map(|sub| sub.media);
            if record.episode_group.is_some() && media.is_none() {
                record.state = AcquisitionState::Uncertain;
                record.error_code = Some("download_order_missing".into());
                self.db
                    .put("subscription_acquisitions", &record.id, &record)?;
                continue;
            }
            if self
                .db
                .list::<DownloadTask>("download_tasks")?
                .iter()
                .any(|task| {
                    task.release_id == record.release_id
                        && !terminal(task.state)
                        && !same_import_order(task, &record)
                })
            {
                import_order_conflict(&mut record);
                self.db
                    .put("subscription_acquisitions", &record.id, &record)?;
                continue;
            }
            let task = DownloadTask {
                downloader_id: None,
                classification_policy_revision: None,
                classification: None,
                recognition_rules: None,
                id: id(),
                release_id: record.release_id.clone(),
                release_title: record.release_title.clone(),
                media,
                info_hash: None,
                alternate_info_hash: None,
                torrent_hash: None,
                reference: None,
                connection_key: key.clone(),
                state: if record.state == AcquisitionState::Submitted {
                    DownloadTaskState::Untracked
                } else {
                    DownloadTaskState::Uncertain
                },
                progress: 0.0,
                downloader_state: None,
                error_code: record.error_code.clone(),
                content_path: None,
                created_at: record.created_at.clone(),
                accepted_at: None,
                last_seen_at: None,
                checked_at: None,
                library_item_ids: vec![],
                organized_at: None,
                requested_directory: None,
            };
            record.download_task_id = Some(task.id.clone());
            match self.db.import_download_task(&task, &record) {
                Ok(()) => {}
                Err(error) if error.code == "download_order_conflict" => {
                    record.download_task_id = None;
                    import_order_conflict(&mut record);
                    self.db
                        .put("subscription_acquisitions", &record.id, &record)?;
                }
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }
    pub async fn submit(&self, release_id: &str, media: Option<Media>) -> Result<Job> {
        self.submit_tracked(release_id, media, None).await
    }

    pub fn prepare_download_link(&self, link: &str, title: &str) -> Result<Release> {
        let invalid = || {
            AppError::new(
                "download_link",
                "Enter an HTTP, HTTPS, or BitTorrent magnet link.",
            )
        };
        if link.len() > 8192 || link.chars().any(char::is_control) {
            return Err(invalid());
        }
        let url = url::Url::parse(link.trim()).map_err(|_| invalid())?;
        let magnet = url.scheme() == "magnet";
        if !magnet
            && (!matches!(url.scheme(), "http" | "https")
                || url.host_str().is_none()
                || !url.username().is_empty()
                || url.password().is_some())
        {
            return Err(invalid());
        }
        let name = if title.trim().is_empty() {
            url.query_pairs()
                .find(|(key, _)| key == "dn" && magnet)
                .map(|(_, value)| value.into_owned())
                .unwrap_or_else(|| "Torrent download".into())
        } else {
            title.trim().into()
        };
        if name.len() > 500 || name.chars().any(char::is_control) {
            return Err(AppError::new(
                "validation",
                "Use a download title up to 500 characters.",
            ));
        }
        let mut release = Release {
            guid: String::new(),
            title: name,
            description: String::new(),
            labels: vec![],
            indexer: String::new(),
            download_url: url.into(),
            size: 0.0,
            seeders: 0,
            protocol: "torrent".into(),
            info_hash: None,
            attributes: Default::default(),
        };
        crate::recognize::check_magnet_identity(&release)?;
        release.info_hash = crate::recognize::info_hash(&release);
        if magnet && release.info_hash.is_none() {
            return Err(invalid());
        }
        let identity = release
            .info_hash
            .as_deref()
            .unwrap_or(&release.download_url);
        release.guid = format!(
            "manual:{}",
            hex::encode(Sha256::digest(identity.as_bytes()))
        );
        lock(&self.releases)?.insert(
            release.guid.clone(),
            CachedRelease {
                release: release.clone(),
                origin: None,
            },
        );
        release.download_url.clear();
        Ok(release)
    }
    pub async fn submit_to(
        &self,
        release_id: &str,
        media: Option<Media>,
        directory: Option<String>,
    ) -> Result<Job> {
        self.submit_context(
            release_id,
            media,
            None,
            None,
            None,
            SubmissionOverrides {
                downloader_id: None,
                expected_destination: None,
                directory: directory.as_deref(),
                category: None,
                music: None,
                telegram: None,
            },
        )
        .await
    }
    pub async fn submit_classified(
        &self,
        release_id: &str,
        media: Option<Media>,
        directory: Option<String>,
        category: Option<String>,
    ) -> Result<Job> {
        self.submit_on(release_id, media, directory, category, None)
            .await
    }
    pub async fn submit_on(
        &self,
        release_id: &str,
        media: Option<Media>,
        directory: Option<String>,
        category: Option<String>,
        downloader_id: Option<&str>,
    ) -> Result<Job> {
        self.submit_context(
            release_id,
            media,
            None,
            None,
            None,
            SubmissionOverrides {
                downloader_id,
                expected_destination: None,
                directory: directory.as_deref(),
                category: category.as_deref(),
                music: None,
                telegram: None,
            },
        )
        .await
    }
    pub async fn submit_reviewed_on(
        &self,
        release_id: &str,
        media: Option<Media>,
        directory: Option<String>,
        category: Option<String>,
        downloader_id: Option<&str>,
        expected_destination: &str,
    ) -> Result<Job> {
        self.submit_context(
            release_id,
            media,
            None,
            None,
            None,
            SubmissionOverrides {
                downloader_id,
                expected_destination: Some(expected_destination),
                directory: directory.as_deref(),
                category: category.as_deref(),
                music: None,
                telegram: None,
            },
        )
        .await
    }
    pub(crate) async fn submit_telegram_reviewed(
        &self,
        release_id: &str,
        media: Media,
        destination: &connections::DownloadDestination,
        directory: Option<&str>,
        telegram: TelegramSubmission<'_>,
    ) -> Result<Job> {
        self.submit_context(
            release_id,
            Some(media),
            None,
            None,
            None,
            SubmissionOverrides {
                expected_destination: Some(&destination.fingerprint),
                downloader_id: Some(&destination.downloader_id),
                directory,
                telegram: Some(&telegram),
                ..SubmissionOverrides::default()
            },
        )
        .await
    }
    pub(crate) async fn submit_music_context(
        &self,
        release_id: &str,
        directory: Option<&str>,
        downloader_id: Option<&str>,
        expected_destination: &str,
        music: &crate::music::acquisition::MusicSubmission,
    ) -> Result<Job> {
        self.submit_music_intent(
            release_id,
            directory,
            downloader_id,
            expected_destination,
            MusicSubmission::Album(music),
        )
        .await
    }
    pub(crate) async fn submit_recording_context(
        &self,
        release_id: &str,
        directory: Option<&str>,
        downloader_id: Option<&str>,
        expected_destination: &str,
        recording: &crate::music::recording_acquisition::RecordingSubmission,
    ) -> Result<Job> {
        self.submit_music_intent(
            release_id,
            directory,
            downloader_id,
            expected_destination,
            MusicSubmission::Recording(recording),
        )
        .await
    }
    pub(crate) async fn submit_music_intent(
        &self,
        release_id: &str,
        directory: Option<&str>,
        downloader_id: Option<&str>,
        expected_destination: &str,
        music: MusicSubmission<'_>,
    ) -> Result<Job> {
        self.submit_context(
            release_id,
            None,
            None,
            None,
            None,
            SubmissionOverrides {
                downloader_id,
                expected_destination: Some(expected_destination),
                directory,
                category: None,
                music: Some(music),
                telegram: None,
            },
        )
        .await
    }
    pub(crate) async fn submit_tracked(
        &self,
        release_id: &str,
        media: Option<Media>,
        acquisition: Option<&mut SubscriptionAcquisition>,
    ) -> Result<Job> {
        self.submit_context(
            release_id,
            media,
            acquisition,
            None,
            None,
            SubmissionOverrides::default(),
        )
        .await
    }
    pub(crate) async fn submit_subscription_release(
        &self,
        release_id: &str,
        sub: &Subscription,
        acquisition: &mut SubscriptionAcquisition,
        cancelled: &AtomicBool,
        rss: Option<crate::subscriptions::sources::RssRun<'_>>,
        policies: SubscriptionPolicies<'_>,
    ) -> Result<Job> {
        let rules = policies.rules;
        let recognition_rules = rules.words().snapshot();
        self.submit_context(
            release_id,
            Some(sub.media.clone()),
            Some(acquisition),
            None,
            Some(crate::subscriptions::sources::SubscriptionRun {
                classification: policies.classification,
                sub,
                cancelled,
                rss,
                rule_revision: rules.revision(),
                recognition_rules: &recognition_rules,
            }),
            SubmissionOverrides {
                downloader_id: sub.downloader_id.as_deref(),
                expected_destination: None,
                directory: sub.download_directory.as_deref(),
                category: sub.category_id.as_deref(),
                music: None,
                telegram: None,
            },
        )
        .await
    }
    pub(crate) async fn submit_workflow_release(
        &self,
        release_id: &str,
        media: Option<Media>,
        context: WorkflowSubmission,
        acquisition: Option<&mut SubscriptionAcquisition>,
    ) -> Result<Job> {
        self.submit_context(
            release_id,
            media,
            acquisition,
            Some(context),
            None,
            SubmissionOverrides::default(),
        )
        .await
    }
    async fn submit_context(
        &self,
        release_id: &str,
        media: Option<Media>,
        mut acquisition: Option<&mut SubscriptionAcquisition>,
        workflow: Option<WorkflowSubmission>,
        subscription: Option<crate::subscriptions::sources::SubscriptionRun<'_>>,
        overrides: SubmissionOverrides<'_>,
    ) -> Result<Job> {
        let _permit = self
            .download_gate
            .try_acquire()
            .map_err(|_| AppError::new("busy", "Downloader reconciliation is running."))?;
        let cached = if let Some(context) = &workflow {
            context.cached.clone()
        } else if let Some(context) = overrides.telegram {
            context.cached.clone()
        } else {
            lock(&self.releases)?
                .get(release_id)
                .cloned()
                .ok_or_else(|| {
                    AppError::new("expired_search", "Search again to refresh this resource.")
                })?
        };
        if let Some(music) = overrides.music {
            music.check(self, &cached)?;
        }
        let routing_origin = cached
            .origin
            .as_ref()
            .or(subscription.and_then(|run| run.rss.and_then(|rss| rss.site)))
            .or_else(|| overrides.music.and_then(|music| music.routing_origin()));
        if let Some(origin) = routing_origin {
            self.validate_site_reference(origin)?;
        }
        let mut release = cached.release.clone();
        crate::recognize::check_magnet_identity(&release)?;
        let alternate_info_hash = crate::recognize::magnet_sha256(&release);
        if alternate_info_hash.is_some() {
            release.info_hash = crate::recognize::info_hash(&release);
        }
        self.ensure_untracked_hashes(
            release.info_hash.as_deref(),
            alternate_info_hash.as_deref(),
            None,
        )?;
        let classification_policy = self.classification_library()?.state.policy;
        let prepared;
        let classification = match (&workflow, subscription) {
            (Some(context), _) => &context.classification,
            (_, Some(run)) => run.classification,
            _ => {
                prepared = self
                    .prepare_classification(
                        media.as_ref(),
                        &classification_policy,
                        overrides.category,
                    )
                    .await?;
                &prepared
            }
        };
        self.check_classification_revision(&classification.revision)?;
        let mut resolved_media = classification.media.clone().or_else(|| media.clone());
        if let (Some(selected), Some(enriched)) = (media.as_ref(), resolved_media.as_mut()) {
            if selected.id != enriched.id
                || selected.kind != enriched.kind
                || selected.provider != enriched.provider
            {
                return Err(AppError::new(
                    "classification_changed",
                    "Classification changed the selected media identity. Review the selection again.",
                ));
            }
            // Enrichment supplies facts; the reviewed request owns episode numbering.
            enriched.episode_group = selected.episode_group.clone();
            enriched.episode_order_revision = selected.episode_order_revision.clone();
        }
        let workflow_cancellation = workflow
            .as_ref()
            .map(|context| {
                lock(&self.cancellations)?
                    .get(&context.run_id)
                    .cloned()
                    .ok_or_else(|| {
                        AppError::new("internal", "Workflow cancellation state missing.")
                    })
            })
            .transpose()?;
        let cancellation_flag = subscription
            .map(|run| run.cancelled)
            .or_else(|| overrides.music.and_then(|music| music.cancelled()))
            .or_else(|| overrides.telegram.map(|context| context.cancelled))
            .or(workflow_cancellation.as_deref());
        let media = if let Some(media) = resolved_media {
            let pinned = if let Some(flag) = cancellation_flag {
                tokio::select! {
                    biased;
                    _ = crate::subscriptions::progress::cancellation(flag) => return Err(AppError::new("cancelled", "Subscription stopped before download submission.")),
                    result = self.pin_episode_order(&media) => result?,
                }
            } else {
                self.pin_episode_order(&media).await?
            };
            Some(pinned)
        } else {
            None
        };
        let selected_downloader = workflow
            .as_ref()
            .and_then(|context| context.downloader_id.as_deref())
            .or(overrides.downloader_id);
        let selected_downloader =
            self.release_downloader_selection(selected_downloader, routing_origin)?;
        let selected_downloader = selected_downloader.as_deref();
        let connection = self.resolve_downloader(selected_downloader)?;
        let settings = &connection.settings;
        let custom_words = subscription.map_or(&[][..], |run| run.sub.custom_words.as_slice());
        let words = self.recognition_words(custom_words)?;
        let recognition_rules = words.snapshot();
        if let Some(run) = subscription {
            self.check_recognition_words(run.recognition_rules, custom_words)?;
        }
        if let Some(telegram) = overrides.telegram {
            self.check_recognition_words(&telegram.recognition_rules, custom_words)?;
        }
        if let Some(media) = media.as_ref().filter(|media| media.episode_group.is_some()) {
            let recognized = words.recognize_release(&release)?;
            let season = recognized.season.ok_or_else(|| {
                AppError::new(
                    "episode_group_scope",
                    "Confirm a grouped season in the resource title before submitting this download.",
                )
            })?;
            let ordered = if let Some(flag) = cancellation_flag {
                tokio::select! {
                    biased;
                    _ = crate::subscriptions::progress::cancellation(flag) => return Err(AppError::new("cancelled", "Subscription stopped before download submission.")),
                    result = self.ordered_season(media, season, &settings.language) => result?,
                }
            } else {
                self.ordered_season(media, season, &settings.language)
                    .await?
            };
            if ordered.episodes.is_empty()
                || recognized.episodes.iter().any(|number| {
                    !ordered
                        .episodes
                        .iter()
                        .any(|episode| episode.episode == *number)
                })
            {
                return Err(AppError::new(
                    "episode_group_scope",
                    "The resource contains episodes absent from the accepted episode group. Review the resource's grouped numbering.",
                ));
            }
        }
        if let Some(context) = &workflow {
            self.pin_workflow_recognition(&context.run_id)?;
        }
        let directory_override = workflow
            .as_ref()
            .and_then(|context| context.download_directory.as_deref())
            .or(overrides.directory);
        let requested_directory =
            directory::resolve(settings.download_directory.as_deref(), directory_override)?;
        if let Some(expected) = overrides.expected_destination {
            if Self::destination_fingerprint(&connection, requested_directory.as_deref())?
                != expected
            {
                return Err(AppError::new("download_destination_changed", "The reviewed downloader or directory changed. Review the destination again before submitting."));
            }
        }
        if let Some(context) = &workflow {
            if requested_directory != context.requested_directory {
                return Err(AppError::new(
                    "download_destination_changed",
                    "The workflow download directory changed. Review the saved run.",
                ));
            }
            if connection.account_key()? != context.connection_key {
                return Err(AppError::new(
                    "download_connection_changed",
                    "The workflow downloader changed. Review the saved run.",
                ));
            }
        }
        let task_id = id();
        let reference = format!("moviepilot-{task_id}");
        let mut task = DownloadTask {
            downloader_id: connection.id.clone(),
            classification_policy_revision: classification.accepted_revision.clone(),
            classification: classification.snapshot.clone(),
            recognition_rules: Some(recognition_rules.clone()),
            id: task_id.clone(),
            release_id: release_id.into(),
            release_title: release.title.clone(),
            media,
            info_hash: release.info_hash.clone(),
            alternate_info_hash,
            torrent_hash: None,
            reference: Some(reference.clone()),
            connection_key: Some(connection.key()?),
            state: DownloadTaskState::Submitting,
            progress: 0.0,
            downloader_state: None,
            error_code: None,
            content_path: None,
            created_at: now(),
            accepted_at: None,
            last_seen_at: None,
            checked_at: None,
            library_item_ids: vec![],
            organized_at: None,
            requested_directory: requested_directory.clone(),
        };
        let mut job = Job {
            id: task_id,
            kind: "download".into(),
            title: release.title.clone(),
            state: "running".into(),
            detail: String::new(),
            localized_detail: None,
            created_at: task.created_at.clone(),
            subscription_search: None,
        };
        let mut linked = acquisition.as_deref().cloned();
        if let Some(record) = &mut linked {
            if !same_import_order(&task, record) {
                return Err(AppError::new(
                    "download_order_conflict",
                    "The acquisition and download use different media identities or episode orders.",
                ));
            }
            record.download_task_id = Some(task.id.clone());
        }
        if cancellation_flag.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            return Err(AppError::new(
                "cancelled",
                "Download cancelled before submission.",
            ));
        }
        let subtitle_source = self.tracker_subtitle_source(&cached);
        let begin = || {
            self.db.begin_download(
                &task,
                &job,
                linked.as_ref(),
                workflow.as_ref().map(|context| context.key.as_str()),
                overrides.music,
                subtitle_source.as_ref(),
            )
        };
        if let Some(telegram) = overrides.telegram {
            telegram.connection.guard(self, || {
                let _gate = lock(&self.downloader_config_gate)?;
                telegram.check(self, selected_downloader, &task)?;
                begin()
            })?;
        } else {
            begin()?;
        }
        if let Some(record) = acquisition.as_deref_mut() {
            record.download_task_id = Some(task.id.clone());
        }
        self.emit("downloads", "Submission started");
        let mut write_started = false;
        let result = async {
            let recognized_release = words.recognize_release(&release)?;
            let requires_file_proof = subscription
                .is_some_and(|run| run.sub.quality.full_season_upgrades)
                && recognized_release.episodes.is_empty();
            let allow_partial =
                !subscription.is_some_and(|run| run.sub.quality.full_season_upgrades);
            let selection_target = linked.as_ref().and_then(|record| match &record.scope {
                AcquisitionScope::Episodes { season, episodes } if !episodes.is_empty() => {
                    Some((*season, episodes.clone()))
                }
                _ => None,
            });
            let mut record_selection = |record: Option<&mut SubscriptionAcquisition>, season, requested: &[u32], selected: Vec<u32>| -> Result<()> {
                if selected.len() < requested.len() {
                    let record = record.ok_or_else(crate::subscriptions::packs::unverified)?;
                    record.scope = AcquisitionScope::Episodes { season, episodes: selected };
                    self.db.put("subscription_acquisitions", &record.id, record)?;
                    if let Some(acquisition) = acquisition.as_deref_mut() {
                        acquisition.scope = record.scope.clone();
                    }
                }
                Ok(())
            };
            // An exact acquisition scope can use a pack only after its file list
            // has been checked, even when the range starts at episode one.
            let select_files = selection_target.as_ref().is_some_and(|(season, episodes)| {
                recognized_release.season.unwrap_or(1) == *season
                    && (recognized_release.episodes.is_empty()
                        || recognized_release
                            .episodes
                            .iter()
                            .any(|episode| !episodes.contains(episode)))
            });
            let magnet_selection = select_files
                && cached.origin.is_none()
                && !requires_file_proof
                && url::Url::parse(&release.download_url)
                    .is_ok_and(|url| url.scheme() == "magnet");
            let metainfo = if !magnet_selection
                && (cached.origin.is_some() || requires_file_proof || select_files)
            {
                let read = async {
                    if let Some(origin) = &cached.origin {
                        self.site_torrent(origin, &release).await
                    } else {
                        self.read_subscription_pack(&release).await
                    }
                };
                let bytes = if let Some(flag) = cancellation_flag {
                    tokio::select! {
                        biased;
                        _ = crate::subscriptions::progress::cancellation(flag) => return Err(AppError::new("cancelled", "Subscription stopped before download submission.")),
                        result = read => result?,
                    }
                } else {
                    read.await?
                };
                let (hash, alternate) = crate::torrent::verified_hashes(&release, &bytes)?;
                if subscription.is_some_and(|run| run.sub.quality.full_season_upgrades) {
                    crate::subscriptions::packs::verify_contents_with_words(&bytes, &linked.as_ref().ok_or_else(crate::subscriptions::packs::unverified)?.scope, &words)?;
                }
                task.info_hash = Some(hash.clone());
                task.alternate_info_hash = alternate;
                release.info_hash = Some(hash.clone());
                self.db.put("download_tasks", &task.id, &task)?;
                self.ensure_untracked_hashes(
                    Some(&hash),
                    task.alternate_info_hash.as_deref(),
                    Some(&task.id),
                )?;
                Some(bytes)
            } else {
                None
            };
            let file_plan = if select_files && !magnet_selection {
                let (season, episodes) =
                    selection_target.clone().ok_or_else(crate::subscriptions::packs::unverified)?;
                let (plan, selected) = selection::plan_torrent_episodes(
                    metainfo
                        .as_deref()
                        .ok_or_else(crate::subscriptions::packs::unverified)?,
                    season,
                    &episodes,
                    &words,
                    allow_partial,
                )?;
                record_selection(linked.as_mut(), season, &episodes, selected)?;
                plan
            } else {
                None
            };
            if magnet_selection {
                let hash = crate::recognize::info_hash(&release)
                    .ok_or_else(crate::subscriptions::packs::unverified)?;
                task.info_hash = Some(hash.clone());
                release.info_hash = Some(hash.clone());
                self.db.put("download_tasks", &task.id, &task)?;
                self.ensure_untracked_hashes(
                    Some(&hash),
                    task.alternate_info_hash.as_deref(),
                    Some(&task.id),
                )?;
            }
            let downloader = if let Some(flag) = cancellation_flag {
                tokio::select! {
                    biased;
                    _ = crate::subscriptions::progress::cancellation(flag) => return Err(AppError::new("cancelled", "Subscription stopped before download submission.")),
                    result = self.downloader_connection(&connection) => result?,
                }
            } else {
                self.downloader_connection(&connection).await?
            };
            if let Some(origin) = routing_origin {
                self.validate_site_reference(origin)?;
            }
            self.check_rule_revision(workflow.as_ref().and_then(|context| context.rule_revision.as_deref()))?;
            if let Some(context) = &workflow {
                self.check_rules_now(&release, task.media.as_ref(), classification.snapshot.as_ref(), &context.rule_groups, context.rule_priority.as_ref(), &[])?;
                self.check_workflow_rule_guards(&context.run_id, &context.node_id, &context.resource_id)?;
            }
            if let Some(run) = subscription {
                self.check_rule_revision(run.rule_revision)?;
                self.check_rules_now(&release, task.media.as_ref(), classification.snapshot.as_ref(), &run.sub.quality.rule_groups, linked.as_ref().and_then(|record| record.recognition.rule_priority.as_ref()), custom_words)?;
            }
            if let Some(run) = subscription {
                let sub = run.sub;
                let flag = run.cancelled;
                if flag.load(Ordering::Relaxed) {
                    return Err(AppError::new("cancelled", "Subscription stopped before download submission."));
                }
                if !self.db.get::<Subscription>("subscriptions", &sub.id)?.is_some_and(|latest| latest.enabled && latest.revision == sub.revision) {
                    return Err(AppError::new("subscription_changed", "The subscription changed before download submission."));
                }
                if let Some(rss) = run.rss { self.check_subscription_feed(sub, rss)?; } else { self.check_subscription_search_sources(sub)?; }
                if self.resolve_downloader(selected_downloader)?.account_key()? != connection.account_key()? {
                    return Err(AppError::new("download_connection_changed", "The downloader changed before download submission."));
                }
            }
            // Configuration may change while metadata or downloader authentication is in flight.
            let current_connection = self.resolve_downloader(selected_downloader)?;
            let current = &current_connection.settings;
            self.check_classification_revision(&classification.revision)?;
            self.check_recognition_words(&recognition_rules, custom_words)?;
            if current_connection.account_key()? != connection.account_key()? {
                return Err(AppError::new("download_connection_changed", "The downloader changed before submission."));
            }
            if directory::resolve(current.download_directory.as_deref(), directory_override)? != requested_directory {
                return Err(AppError::new("download_destination_changed", "The effective download directory changed before submission. Review the destination and try again."));
            }
            if let Some(music) = overrides.music {
                music.check(self, &cached)?;
            }
            if cancellation_flag.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
                return Err(AppError::new("cancelled", "Download cancelled before submission."));
            }
            if magnet_selection || file_plan.is_some() {
                task.error_code = Some("download_file_selection".into());
                self.db.put("download_tasks", &task.id, &task)?;
            }
            if let Some(telegram) = overrides.telegram {
                telegram.connection.guard(self, || {
                    let _gate = lock(&self.downloader_config_gate)?;
                    telegram.check(self, selected_downloader, &task)?;
                    write_started = true;
                    Ok(())
                })?;
            } else { write_started = true; }
            let options = crate::providers::TorrentAdd {
                reference: &reference,
                directory: requested_directory.as_deref(),
                labels: workflow.as_ref().map_or(&[], |workflow| workflow.labels.as_slice()),
            };
            if magnet_selection {
                let (season, episodes) = selection_target
                    .ok_or_else(crate::subscriptions::packs::unverified)?;
                let hash = downloader
                    .add_paused_link_with(&release, options)
                    .await?;
                let listed = downloader.link_files(&hash).await?;
                let listed = listed
                    .iter()
                    .map(|(id, name)| (*id, name.as_str()))
                    .collect::<Vec<_>>();
                let (plan, selected) = selection::plan_magnet_episodes(
                    &listed,
                    season,
                    &episodes,
                    &words,
                    allow_partial,
                )?;
                record_selection(linked.as_mut(), season, &episodes, selected)?;
                let wanted = if let Some((wanted, unwanted)) = plan {
                    downloader
                        .assign_link_files(&hash, &wanted, &unwanted)
                        .await?;
                    wanted
                } else {
                    listed.iter().map(|(index, _)| *index).collect()
                };
                selection::confirm_and_resume(downloader.as_ref(), &hash, &listed, &wanted).await
            } else if let Some(plan) = &file_plan {
                downloader
                    .submit_episode_files_with(
                        &release,
                        metainfo
                            .as_deref()
                            .ok_or_else(crate::subscriptions::packs::unverified)?,
                        options,
                        plan,
                    )
                    .await
            } else if let Some(bytes) = &metainfo {
                downloader
                    .submit_torrent_with(&release, bytes, options)
                    .await
            } else {
                downloader
                    .submit_link_with(&release, options)
                    .await
            }
        }
        .await;
        match &result {
            Ok(()) => {
                task.state = DownloadTaskState::Awaiting;
                task.error_code = None;
                task.accepted_at = Some(now());
            }
            Err(error) => {
                task.state = if !write_started
                    || matches!(
                        error.code.as_str(),
                        "authentication"
                            | "download_rejected"
                            | "service_response"
                            | "downloader_payload"
                            | "download_directory"
                            | "downloader_directory"
                    ) {
                    DownloadTaskState::Failed
                } else {
                    DownloadTaskState::Uncertain
                };
                if task.state != DownloadTaskState::Uncertain || task.error_code.is_none() {
                    task.error_code = Some(error.code.clone());
                }
                if task.state == DownloadTaskState::Uncertain {
                    job.detail =
                        "Submission status uncertain; check the downloader before retrying.".into();
                    job.localized_detail = Some(LocalizedMessage::SubmissionUncertain {
                        code: error.code.clone(),
                        message: error.message.clone(),
                    });
                }
            }
        }
        job.state = if result.is_ok() {
            "completed"
        } else {
            "failed"
        }
        .into();
        if job.localized_detail.is_none() {
            job.localized_detail = Some(match &result {
                Ok(()) => LocalizedMessage::DownloadAccepted,
                Err(error) => LocalizedMessage::Error {
                    code: error.code.clone(),
                    message: error.message.clone(),
                },
            });
        }
        if job.detail.is_empty() {
            job.detail = result
                .as_ref()
                .err()
                .map(|e| e.message.clone())
                .unwrap_or_else(|| "Accepted by downloader; awaiting observation.".into());
        }
        self.db
            .commit_downloads(std::slice::from_ref(&task), Some(&job), None)?;
        if let Err(error) = &result {
            let message = if task.state == DownloadTaskState::Uncertain {
                LocalizedMessage::SubmissionUncertain {
                    code: error.code.clone(),
                    message: error.message.clone(),
                }
            } else {
                LocalizedMessage::Error {
                    code: error.code.clone(),
                    message: error.message.clone(),
                }
            };
            self.notify_localized(
                if task.state == DownloadTaskState::Uncertain {
                    "warning"
                } else {
                    "error"
                },
                &job.detail,
                Some(message),
            )?;
        }
        self.emit("downloads", "Submission recorded");
        self.emit("jobs", "Download request finished");
        result?;
        Ok(job)
    }
    pub async fn reconcile_downloads(&self) -> Result<DownloadReconciliation> {
        let _automation = self
            .automation_gate
            .try_acquire()
            .map_err(|_| AppError::new("busy", "Automation is running."))?;
        let _downloads = self
            .download_gate
            .try_acquire()
            .map_err(|_| AppError::new("busy", "A download submission is running."))?;
        self.import_download_tasks()?;
        let mut tasks: Vec<DownloadTask> = self.db.list("download_tasks")?;
        tasks.retain(|task| !terminal(task.state));
        let checked = now();
        let mut report = DownloadReconciliation {
            checked: tasks.len() as u32,
            matched: 0,
            needs_review: 0,
            checked_at: checked.clone(),
        };
        if tasks.is_empty() {
            return Ok(report);
        }
        let previous: Option<DownloadMonitor> = self.db.get("download_monitor", "latest")?;
        let mut monitor = DownloadMonitor {
            attempted_at: checked.clone(),
            successful_at: previous.and_then(|m| m.successful_at),
            error_code: None,
        };
        let previous_tasks = tasks.clone();
        let removal_states = self.download_removal_task_states()?;
        let moving_tasks = self.torrent_move_tasks()?;
        let mut observations = std::collections::HashMap::new();
        let mut first_error = None;
        for task in &tasks {
            let selected = task.downloader_id.as_deref().unwrap_or(connections::LEGACY);
            if observations.contains_key(selected) {
                continue;
            }
            let result = async {
                let connection = self.resolve_downloader(Some(selected))?;
                let key = connection.key()?;
                // Never contact a replacement account for historical tasks.
                let has_matching = tasks.iter().any(|t| {
                    t.downloader_id == task.downloader_id
                        && t.connection_key.as_ref().is_none_or(|v| *v == key)
                });
                if !has_matching {
                    return Ok((key, vec![]));
                }
                let snapshot = self
                    .downloader_connection(&connection)
                    .await?
                    .snapshot()
                    .await?;
                self.check_downloader(Some(selected), &connection)?;
                Ok::<_, AppError>((key, snapshot))
            }
            .await;
            if let Err(error) = &result {
                if first_error.is_none() {
                    first_error = Some(error.clone());
                }
            }
            observations.insert(selected.to_owned(), result);
        }
        monitor.error_code = first_error.as_ref().map(|e| e.code.clone());
        if first_error.is_none() {
            monitor.successful_at = Some(checked.clone());
        }
        let mut observed = Vec::new();
        for (index, task) in tasks.iter_mut().enumerate() {
            task.checked_at = Some(checked.clone());
            if let Some((state, code)) = removal_states.get(&task.id) {
                task.state = *state;
                task.error_code = Some((*code).into());
                continue;
            }
            if task.error_code.as_deref() == Some("download_file_selection") {
                task.state = DownloadTaskState::Uncertain;
                continue;
            }
            let selected = task.downloader_id.as_deref().unwrap_or(connections::LEGACY);
            let (key, snapshot) = match &observations[selected] {
                Ok(value) => value,
                Err(error) => {
                    if matches!(
                        error.code.as_str(),
                        "downloader_missing"
                            | "downloader_disabled"
                            | "download_connection_changed"
                    ) {
                        task.state = DownloadTaskState::ConnectionChanged;
                        task.error_code = Some(error.code.clone());
                    }
                    continue;
                }
            };
            if task.connection_key.as_ref().is_some_and(|old| old != key) {
                task.state = DownloadTaskState::ConnectionChanged;
                task.error_code = Some("download_connection_changed".into());
                continue;
            }
            if moving_tasks.contains(&task.id) {
                task.state = DownloadTaskState::Uncertain;
                task.error_code = Some("torrent_move_pending".into());
                continue;
            }
            let matches = candidates(task, snapshot);
            if matches.len() > 1
                || matches.first().is_some_and(|download| {
                    task.info_hash.is_some() && !expected_hash(task, &download.hash)
                })
            {
                task.state = DownloadTaskState::Uncertain;
                task.error_code = Some("download_identity".into());
            } else if let Some(download) = matches.first() {
                task.connection_key = Some(key.clone());
                observe(task, download, &checked);
                observed.push(index);
                report.matched += 1;
            } else if task.state == DownloadTaskState::Untracked {
                // Historical acceptance with unknown identity stays explicitly untracked.
            } else if task.state == DownloadTaskState::Submitting {
                // Holding the gate proves no submit future is still executing this intent.
                task.state = DownloadTaskState::Uncertain;
                task.error_code = Some("download_interrupted".into());
            } else if task.last_seen_at.is_some() {
                task.state = DownloadTaskState::Missing;
                task.error_code = Some("download_missing".into());
            } else if task
                .accepted_at
                .as_ref()
                .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
                .is_some_and(|at| chrono::Utc::now().signed_duration_since(at).num_seconds() >= 300)
            {
                task.state = DownloadTaskState::Unmatched;
                task.error_code = Some("download_unmatched".into());
            }
        }
        // No two active attempts may acquire the same observed torrent by different evidence.
        for index in 0..tasks.len() {
            if let Some(hash) = tasks[index].torrent_hash.clone() {
                if tasks.iter().enumerate().any(|(other, task)| {
                    other != index
                        && task.connection_key == tasks[index].connection_key
                        && task.torrent_hash.as_ref() == Some(&hash)
                }) {
                    tasks[index].state = DownloadTaskState::Uncertain;
                    tasks[index].error_code = Some("download_identity".into());
                }
            }
        }
        // A first sighting establishes acceptance only after cross-task
        // identity checks. Preserve an earlier confirmed add acknowledgment,
        // even if later downloader observations become ambiguous.
        for index in observed {
            let task = &mut tasks[index];
            if task.error_code.as_deref() != Some("download_identity") {
                task.accepted_at.get_or_insert_with(|| checked.clone());
            }
        }
        report.needs_review = tasks.iter().filter(|task| needs_review(task.state)).count() as u32;
        self.db.commit_downloads(&tasks, None, Some(&monitor))?;
        for (before, after) in previous_tasks.iter().zip(&tasks) {
            self.download_transition(before, after)?;
        }
        self.emit("downloads", "Downloader reconciled");
        self.emit("subscriptions", "Acquisition states refreshed");
        if let Some(error) = first_error {
            return Err(error);
        }
        Ok(report)
    }
    fn download_transition(&self, before: &DownloadTask, after: &DownloadTask) -> Result<()> {
        if before.state == after.state && before.error_code == after.error_code {
            return Ok(());
        }
        if after.state == DownloadTaskState::Completed {
            self.notify_localized(
                "success",
                &format!("Download completed: {}", after.release_title),
                Some(LocalizedMessage::DownloadCompleted {
                    title: after.release_title.clone(),
                }),
            )?;
        } else if needs_review(after.state) {
            self.notify_localized(
                "warning",
                &format!("Download needs review: {}", after.release_title),
                Some(LocalizedMessage::DownloadNeedsReview {
                    title: after.release_title.clone(),
                    code: after
                        .error_code
                        .clone()
                        .unwrap_or_else(|| "download_unmatched".into()),
                }),
            )?;
        }
        Ok(())
    }
    pub async fn bind_download(&self, task_id: &str, hash: &str) -> Result<()> {
        let _automation = self
            .automation_gate
            .try_acquire()
            .map_err(|_| AppError::new("busy", "Automation is running."))?;
        let _downloads = self
            .download_gate
            .try_acquire()
            .map_err(|_| AppError::new("busy", "A download submission is running."))?;
        let mut task = self.download_task(task_id)?;
        if let Some((_, code)) = self.download_removal_task_states()?.get(task_id) {
            return Err(AppError::new(
                code,
                "Review the removal outcome and explicitly allow a retry before replacing this download attempt.",
            ));
        }
        let connection = self.task_downloader(&task)?;
        let key = connection.key()?;
        if task.connection_key.as_ref().is_some_and(|old| *old != key) {
            return Err(AppError::new(
                "download_connection_changed",
                "Restore the original downloader connection before binding this task.",
            ));
        }
        let downloader = self.downloader_connection(&connection).await?;
        let snapshot = downloader.snapshot().await?;
        let download = snapshot
            .iter()
            .find(|d| d.hash.eq_ignore_ascii_case(hash))
            .ok_or_else(|| AppError::new("not_found", "Torrent is no longer present."))?;
        if download.category != "moviepilot" {
            return Err(AppError::new(
                "download_category",
                "Move this torrent into the moviepilot category first.",
            ));
        }
        if (task.info_hash.is_some() && !expected_hash(&task, &download.hash))
            || (task.torrent_hash.is_some() && !task_has_hash(&task, &download.hash))
            || self.download_history()?.tasks.iter().any(|other| {
                other.id != task.id
                    && !terminal(other.state)
                    && other.connection_key.as_ref() == Some(&key)
                    && task_has_hash(other, &download.hash)
            })
        {
            return Err(AppError::new(
                "download_identity",
                "Torrent identity conflicts with an existing task.",
            ));
        }
        if task.error_code.as_deref() == Some("download_file_selection") {
            let media = task
                .media
                .as_ref()
                .ok_or_else(selection::selection_failed)?;
            let records = self.db.media_acquisitions(&media.kind, media.id)?;
            let scopes: Vec<_> = records
                .iter()
                .filter(|record| {
                    record.download_task_id.as_deref() == Some(task_id)
                        && record.state != AcquisitionState::Ignored
                })
                .collect();
            if scopes.is_empty() {
                return Err(selection::selection_failed());
            }
            let words = crate::recognize::words::Words::from_snapshot(
                &task
                    .recognition_rules
                    .clone()
                    .unwrap_or(RecognitionSnapshot {
                        version: 1,
                        words: vec![],
                        release_groups: vec![],
                    }),
            )?;
            let files = downloader.content_files(&download.hash).await?;
            for record in scopes {
                let AcquisitionScope::Episodes { season, episodes } = &record.scope else {
                    return Err(selection::selection_failed());
                };
                selection::verify_selected_episodes(&files, *season, episodes, &words)?;
            }
        }
        self.check_downloader(
            Some(task.downloader_id.as_deref().unwrap_or(connections::LEGACY)),
            &connection,
        )?;
        let before = task.clone();
        // Explicit confirmation selects a torrent when a provider ignored the submission tag.
        task.reference = None;
        task.connection_key = Some(key);
        task.checked_at = Some(now());
        observe(&mut task, download, &now());
        task.accepted_at.get_or_insert_with(now);
        self.db.commit_downloads(&[task.clone()], None, None)?;
        self.download_transition(&before, &task)?;
        self.emit("downloads", "Torrent binding confirmed");
        Ok(())
    }
    pub async fn allow_download_retry(&self, task_id: &str, confirmed_absent: bool) -> Result<()> {
        if !confirmed_absent {
            return Err(AppError::new(
                "download_confirmation",
                "Confirm this release is absent before allowing a retry.",
            ));
        }
        let _automation = self
            .automation_gate
            .try_acquire()
            .map_err(|_| AppError::new("busy", "Automation is running."))?;
        let _downloads = self
            .download_gate
            .try_acquire()
            .map_err(|_| AppError::new("busy", "A download submission is running."))?;
        let mut task = self.download_task(task_id)?;
        let connection = self.task_downloader(&task)?;
        let key = connection.key()?;
        if task.connection_key.as_ref().is_some_and(|old| *old != key) {
            return Err(AppError::new(
                "download_connection_changed",
                "Restore the original downloader connection before verifying absence.",
            ));
        }
        let snapshot = self
            .downloader_connection(&connection)
            .await?
            .snapshot()
            .await?;
        self.check_downloader(
            Some(task.downloader_id.as_deref().unwrap_or(connections::LEGACY)),
            &connection,
        )?;
        if !candidates(&task, &snapshot).is_empty() {
            return Err(AppError::new(
                "download_present",
                "This torrent is still present in the downloader. No retry was allowed.",
            ));
        }
        task.state = DownloadTaskState::Retired;
        task.error_code = None;
        task.checked_at = Some(now());
        self.db.commit_downloads(&[task], None, None)?;
        self.emit("downloads", "Retry allowed; no download has been submitted");
        self.emit("subscriptions", "Acquisition retry allowed");
        Ok(())
    }
    fn download_task(&self, task_id: &str) -> Result<DownloadTask> {
        let task: DownloadTask = self
            .db
            .get("download_tasks", task_id)?
            .ok_or_else(|| AppError::new("not_found", "Download task not found."))?;
        if terminal(task.state) {
            return Err(AppError::new(
                "validation",
                "This attempt is already closed.",
            ));
        }
        Ok(task)
    }
}
