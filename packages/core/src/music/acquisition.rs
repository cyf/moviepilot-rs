//! Typed album acquisition over the shared durable downloader lifecycle.
mod audio;
mod audio_types;
mod matching;
mod matching_types;
pub mod policy;
pub(crate) mod resources;
mod types;
pub(crate) use audio::audio_facts;
pub use audio::quality_score;
pub use audio_types::*;
pub use matching_types::*;
pub use types::*;

use crate::{
    db::{write_document, WriteTxn},
    models::{DownloadTask, Job},
    providers::{MusicBrainz, MusicMetadataProvider},
    service::{id, now},
    AppError, Engine, Result,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const TARGETS: &str = "music_acquisition_targets";
const ACQUISITIONS: &str = "music_acquisitions";
const PAGE_SIZE: u32 = 25;
const MATCHING_VERSION: u32 = 1;
const MAX_RESOURCE_TITLE_BYTES: usize = 4096;

#[derive(Clone, Serialize, Deserialize)]
struct SavedTarget {
    version: u32,
    target: MusicAcquisitionTarget,
    endpoint: String,
    fingerprint: String,
}

#[derive(Serialize, Deserialize)]
struct Record {
    version: u32,
    id: String,
    target_id: String,
    target_fingerprint: String,
    task_id: String,
    created_at: String,
    #[serde(default)]
    review: Option<MusicResourceReview>,
}

pub(crate) struct MusicSubmission {
    target_id: String,
    target_fingerprint: String,
    release_id: String,
    resource_fingerprint: String,
    source: resources::Source,
    review: MusicResourceReview,
    subscription: Option<super::subscriptions::SubmissionGuard>,
}

pub(super) fn fingerprint(value: &impl Serialize) -> Result<String> {
    Ok(hex::encode(Sha256::digest(serde_json::to_vec(value)?)))
}

fn failure(code: &str) -> AppError {
    let message = match code {
        "music_acquisition_missing" => "Select a saved music edition before acquiring resources.",
        "music_acquisition_catalog_changed" => "The music catalog endpoint changed. Open the edition again to create a new acquisition target.",
        "music_resource_membership" => "This resource was not returned for the selected music edition. Search its resources again.",
        "music_resource_changed" => "The music resource or search provider changed. Search again before submitting.",
        "music_resource_review" => "Confirm the unresolved resource match before downloading this candidate.",
        "music_resource_rejected" => "This listing does not match the selected album. Search for a matching resource.",
        "music_resource_policy" => "This listing does not meet the reviewed audio policy. Adjust the policy and search again.",
        _ => "The saved music acquisition changed or uses an unsupported version. Select the edition again.",
    };
    AppError::new(code, message)
}

pub(crate) fn endpoint(engine: &Engine) -> Result<String> {
    let validated = crate::providers::endpoint(&engine.settings()?.musicbrainz_url, "")?;
    Ok(url::Url::parse(&validated)
        .map_err(|_| failure("music_acquisition_catalog_changed"))?
        .as_str()
        .trim_end_matches('/')
        .to_string())
}

fn checked_saved(saved: SavedTarget, target_id: &str) -> Result<SavedTarget> {
    if saved.version != 1
        || saved.target.id != target_id
        || !super::id(&saved.target.album.id).is_ok_and(|id| id == saved.target.album.id)
        || !super::id(&saved.target.release.id).is_ok_and(|id| id == saved.target.release.id)
        || fingerprint(&(saved.version, &saved.target, &saved.endpoint))? != saved.fingerprint
    {
        return Err(failure("music_acquisition_changed"));
    }
    Ok(saved)
}

fn saved_target(engine: &Engine, target_id: &str, current: bool) -> Result<SavedTarget> {
    if uuid::Uuid::parse_str(target_id).is_err() {
        return Err(failure("music_acquisition_missing"));
    }
    let saved = engine
        .db
        .get(TARGETS, target_id)?
        .ok_or_else(|| failure("music_acquisition_missing"))?;
    let saved = checked_saved(saved, target_id)?;
    if current && endpoint(engine)? != saved.endpoint {
        return Err(failure("music_acquisition_catalog_changed"));
    }
    Ok(saved)
}

pub(crate) fn load_target(engine: &Engine, target_id: &str) -> Result<MusicAcquisitionTarget> {
    Ok(saved_target(engine, target_id, true)?.target)
}

pub(crate) fn target_endpoint(engine: &Engine, target_id: &str) -> Result<String> {
    Ok(saved_target(engine, target_id, true)?.endpoint)
}

pub(crate) fn target_for_task(engine: &Engine, task_id: &str) -> Result<MusicAcquisitionTarget> {
    let record: Record = engine
        .db
        .get(ACQUISITIONS, task_id)?
        .ok_or_else(|| failure("music_acquisition_missing"))?;
    let saved = saved_target(engine, &record.target_id, true)?;
    if !valid_record_version(&record)
        || record.id != task_id
        || record.task_id != task_id
        || record.target_fingerprint != saved.fingerprint
        || engine
            .db
            .get::<DownloadTask>("download_tasks", task_id)?
            .is_none()
    {
        return Err(failure("music_acquisition_changed"));
    }
    Ok(saved.target)
}

fn valid_record_version(record: &Record) -> bool {
    match (record.version, &record.review) {
        (1, None) => true,
        // Historical evidence remains readable when the active matcher changes.
        // Extend this list deliberately when adding a new stored contract.
        (2, Some(review)) => matches!(review.matching_version, 1),
        _ => false,
    }
}

/// Called inside begin_download's transaction, before authentication or submission.
pub(crate) fn persist_association(
    tx: &mut WriteTxn,
    task: &DownloadTask,
    context: &MusicSubmission,
) -> Result<()> {
    let saved: SavedTarget = tx
        .get(TARGETS, &context.target_id)?
        .ok_or_else(|| failure("music_acquisition_missing"))?;
    let saved = checked_saved(saved, &context.target_id)?;
    if saved.fingerprint != context.target_fingerprint
        || task.release_id != context.release_id
        || task.media.is_some()
    {
        return Err(failure("music_acquisition_changed"));
    }
    let record = Record {
        version: 2,
        id: task.id.clone(),
        target_id: saved.target.id,
        target_fingerprint: saved.fingerprint,
        task_id: task.id.clone(),
        created_at: task.created_at.clone(),
        review: Some(context.review.clone()),
    };
    write_document(tx, ACQUISITIONS, &record.id, &record).and_then(|()| {
        if let Some(guard) = &context.subscription {
            guard.persist(tx, task)?;
        }
        Ok(())
    })
}

impl Engine {
    pub(crate) async fn create_music_acquisition_target(
        &self,
        album_id: &str,
        release_id: Option<&str>,
    ) -> Result<MusicAcquisitionTarget> {
        let album_id = super::id(album_id)?;
        let release_id = release_id.map(super::id).transpose()?;
        let captured_endpoint = endpoint(self)?;
        let provider = MusicBrainz {
            client: self.http.clone(),
            base: captured_endpoint.clone(),
        };
        let details = match release_id.as_deref() {
            Some(release_id) => provider.album_edition(&album_id, release_id).await?,
            None => {
                provider
                    .preferred_album(&album_id, &self.settings()?)
                    .await?
            }
        };
        if endpoint(self)? != captured_endpoint {
            return Err(failure("music_acquisition_catalog_changed"));
        }
        let release = details
            .selected_release
            .ok_or_else(|| failure("music_acquisition_changed"))?;
        if details.album.id != album_id
            || release_id
                .as_deref()
                .is_some_and(|expected| details.release_id.as_deref() != Some(expected))
            || details.release_id.as_deref() != Some(release.id.as_str())
        {
            return Err(failure("music_acquisition_changed"));
        }
        let target = MusicAcquisitionTarget {
            id: id(),
            album: details.album,
            release,
            tracks: details.tracks,
            tracks_complete: details.tracks_complete,
            created_at: now(),
        };
        let saved = SavedTarget {
            version: 1,
            fingerprint: fingerprint(&(1u32, &target, &captured_endpoint))?,
            target: target.clone(),
            endpoint: captured_endpoint,
        };
        // New IDs are immutable snapshots; no update API accepts client metadata.
        self.db.put(TARGETS, &target.id, &saved)?;
        Ok(target)
    }

    pub async fn music_acquisition_target(
        &self,
        album_id: &str,
        release_id: &str,
    ) -> Result<MusicAcquisitionTarget> {
        self.create_music_acquisition_target(album_id, Some(release_id))
            .await
    }

    pub async fn search_music_resources(
        &self,
        target_id: &str,
        query: Option<&str>,
    ) -> Result<MusicResourceSearch> {
        self.search_music_resources_with_policy(target_id, query, MusicAudioPolicy::default())
            .await
    }

    pub async fn search_music_resources_with_policy(
        &self,
        target_id: &str,
        query: Option<&str>,
        policy: MusicAudioPolicy,
    ) -> Result<MusicResourceSearch> {
        resources::search(self, target_id, query, policy).await
    }

    pub async fn submit_music_resource_reviewed(
        &self,
        request: MusicResourceRequest,
    ) -> Result<Job> {
        let context = resources::prepare_submission(
            self,
            &request.target_id,
            &request.release_id,
            &request.expected_search,
            request.allow_candidate,
        )?;
        self.submit_music_context(
            &request.release_id,
            request.directory.as_deref(),
            request.downloader_id.as_deref(),
            &request.expected_destination,
            &context,
        )
        .await
    }

    pub(crate) async fn search_music_subscription_resources(
        &self,
        target_id: &str,
        query: Option<&str>,
        policy: MusicAudioPolicy,
        sources: &crate::models::SubscriptionSourcePolicy,
    ) -> Result<MusicResourceSearch> {
        resources::search_scoped(self, target_id, query, policy, Some(sources), None).await
    }

    pub(crate) async fn snapshot_music_subscription_listings(
        &self,
        target_id: &str,
        query: Option<&str>,
        policy: MusicAudioPolicy,
        listings: crate::subscriptions::sources::SubscriptionListings<'_>,
    ) -> Result<MusicResourceSearch> {
        resources::search_scoped(self, target_id, query, policy, None, Some(listings)).await
    }

    pub(crate) async fn submit_music_subscription_resource(
        &self,
        request: MusicResourceRequest,
        guard: super::subscriptions::SubmissionGuard,
    ) -> Result<Job> {
        guard.check(self)?;
        let subscription: super::subscriptions::MusicSubscription = self
            .db
            .get("music_subscriptions", &guard.subscription_id)?
            .ok_or_else(|| {
                AppError::new(
                    "music_subscription_changed",
                    "The music subscription was removed.",
                )
            })?;
        let mut context = resources::prepare_submission(
            self,
            &request.target_id,
            &request.release_id,
            &request.expected_search,
            false,
        )?;
        if subscription.target.id != request.target_id
            || fingerprint(&subscription.config.audio_policy)?
                != fingerprint(&context.review.policy)?
            || request.directory != subscription.config.download_directory
        {
            return Err(AppError::new(
                "music_subscription_changed",
                "The reviewed resource does not match the saved music subscription.",
            ));
        }
        context.subscription = Some(guard);
        self.submit_music_context(
            &request.release_id,
            request.directory.as_deref(),
            request.downloader_id.as_deref(),
            &request.expected_destination,
            &context,
        )
        .await
    }

    pub fn music_acquisitions(&self, requested_page: u32) -> Result<MusicAcquisitionPage> {
        let page = super::page(requested_page)?;
        let mut records: Vec<Record> = self.db.list(ACQUISITIONS)?;
        records.sort_by(|a, b| {
            b.created_at
                .cmp(&a.created_at)
                .then_with(|| b.id.cmp(&a.id))
        });
        let total = records.len() as u32;
        let start = ((page - 1) * PAGE_SIZE) as usize;
        let mut items = Vec::new();
        for record in records.into_iter().skip(start).take(PAGE_SIZE as usize) {
            let target: SavedTarget = self
                .db
                .get(TARGETS, &record.target_id)?
                .ok_or_else(|| failure("music_acquisition_changed"))?;
            let target = checked_saved(target, &record.target_id)?;
            let task: DownloadTask = self
                .db
                .get("download_tasks", &record.task_id)?
                .ok_or_else(|| failure("music_acquisition_changed"))?;
            if !valid_record_version(&record)
                || record.target_fingerprint != target.fingerprint
                || record.id != task.id
                || record.task_id != task.id
            {
                return Err(failure("music_acquisition_changed"));
            }
            items.push(MusicAcquisition {
                id: record.id,
                target: target.target,
                task,
                review: record.review,
            });
        }
        Ok(MusicAcquisitionPage {
            items,
            page,
            pages: total.div_ceil(PAGE_SIZE).max(1),
            total,
        })
    }
}
