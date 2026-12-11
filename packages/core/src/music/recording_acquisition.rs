//! Standalone recording acquisition over the shared durable downloader journal.
//! A performance may occur on several editions; no album identity is invented.
mod matching;
mod types;
pub use types::*;

use super::acquisition::{
    audio_facts, fingerprint, policy,
    resources::{providers_fingerprint, public_release, resource_fingerprint, Source},
    MusicAudioPolicy, MusicResourceAudioFacts, MusicResourceMatchStatus, MusicResourceRequest,
};
use crate::{
    db::{write_document, WriteTxn},
    models::{DownloadTask, Job, Release, ResourceSearchResult, SubscriptionSourcePolicy},
    providers::{MusicBrainz, MusicMetadataProvider},
    service::{id, lock, now, CachedRelease, SiteReference},
    subscriptions::sources::SubscriptionListings,
    AppError, Engine, Result,
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::atomic::AtomicBool};

const TARGETS: &str = "music_recording_acquisition_targets";
const SEARCHES: &str = "music_recording_resource_searches";
const ATTEMPTS: &str = "music_recording_resource_search_attempts";
const ACQUISITIONS: &str = "music_recording_acquisitions";
const MATCHING_VERSION: u32 = 1;
const PAGE_SIZE: u32 = 25;
const MAX_RESOURCE_TITLE_BYTES: usize = 4096;

#[derive(Clone, Serialize, Deserialize)]
struct SavedTarget {
    version: u32,
    target: MusicRecordingAcquisitionTarget,
    endpoint: String,
    fingerprint: String,
}

#[derive(Clone, Serialize, Deserialize)]
struct Member {
    fingerprint: String,
    source: Source,
    candidate: MusicRecordingResourceCandidate,
}

#[derive(Serialize, Deserialize)]
struct SavedSearch {
    version: u32,
    id: String,
    matching_version: u32,
    policy: MusicAudioPolicy,
    target_id: String,
    target_fingerprint: String,
    members: BTreeMap<String, Member>,
}

#[derive(Serialize, Deserialize)]
struct Record {
    version: u32,
    id: String,
    target_id: String,
    target_fingerprint: String,
    task_id: String,
    created_at: String,
    review: MusicRecordingResourceReview,
}

pub(crate) struct RecordingSubmission {
    target_id: String,
    target_fingerprint: String,
    release_id: String,
    resource_fingerprint: String,
    source: Source,
    review: MusicRecordingResourceReview,
    pub(crate) subscription: Option<super::recording_subscriptions::SubmissionGuard>,
}

fn failure(code: &str) -> AppError {
    let message = match code {
        "music_recording_acquisition_missing" => "Open a recording again before searching its resources.",
        "music_recording_catalog_changed" => "The music catalog endpoint changed. Open the recording again before acquiring resources.",
        "music_resource_membership" => "This resource does not belong to the reviewed recording search. Search again.",
        "music_resource_review" => "Review the unresolved recording match before downloading this candidate.",
        "music_resource_rejected" => "This listing conflicts with the selected recording. Search for a matching music resource.",
        "music_resource_policy" => "This listing does not meet the reviewed audio policy. Adjust the policy and search again.",
        "music_resource_changed" => "The recording resource, reviewed search or provider changed. Search again before submitting.",
        _ => "The saved recording acquisition changed. Open the recording again before continuing.",
    };
    AppError::new(code, message)
}

fn endpoint(engine: &Engine) -> Result<String> {
    let validated = crate::providers::endpoint(&engine.settings()?.musicbrainz_url, "")?;
    Ok(url::Url::parse(&validated)
        .map_err(|_| failure("music_recording_catalog_changed"))?
        .as_str()
        .trim_end_matches('/')
        .to_owned())
}

fn checked_saved(saved: SavedTarget, target_id: &str) -> Result<SavedTarget> {
    if saved.version != 1
        || saved.target.id != target_id
        || !super::id(&saved.target.recording.id)
            .is_ok_and(|recording| recording == saved.target.recording.id)
        || fingerprint(&(saved.version, &saved.target, &saved.endpoint))? != saved.fingerprint
    {
        return Err(failure("music_recording_acquisition_changed"));
    }
    Ok(saved)
}

fn saved_target(engine: &Engine, target_id: &str, current: bool) -> Result<SavedTarget> {
    super::id(target_id).map_err(|_| failure("music_recording_acquisition_missing"))?;
    let saved = engine
        .db
        .get(TARGETS, target_id)?
        .ok_or_else(|| failure("music_recording_acquisition_missing"))?;
    let saved = checked_saved(saved, target_id)?;
    if current && endpoint(engine)? != saved.endpoint {
        return Err(failure("music_recording_catalog_changed"));
    }
    Ok(saved)
}

pub(crate) fn load_target(
    engine: &Engine,
    target_id: &str,
) -> Result<MusicRecordingAcquisitionTarget> {
    Ok(saved_target(engine, target_id, true)?.target)
}

pub(crate) fn target_endpoint(engine: &Engine, target_id: &str) -> Result<String> {
    Ok(saved_target(engine, target_id, true)?.endpoint)
}

/// Validate the durable recording intent and its frozen listing review. This
/// remains historical evidence even when the configured catalog has changed.
pub(crate) fn acquisition_for_task(
    engine: &Engine,
    task_id: &str,
) -> Result<MusicRecordingAcquisition> {
    let record: Record = engine
        .db
        .get(ACQUISITIONS, task_id)?
        .ok_or_else(|| failure("music_recording_acquisition_missing"))?;
    let saved = saved_target(engine, &record.target_id, false)?;
    let task = engine
        .db
        .get("download_tasks", task_id)?
        .ok_or_else(|| failure("music_recording_acquisition_changed"))?;
    checked_record(&record, &saved, &task)?;
    Ok(MusicRecordingAcquisition {
        id: record.id,
        target: saved.target,
        task,
        review: record.review,
    })
}

fn checked_record(record: &Record, saved: &SavedTarget, task: &DownloadTask) -> Result<()> {
    if record.version != 1
        || record.id != task.id
        || record.task_id != task.id
        || record.target_id != saved.target.id
        || record.target_fingerprint != saved.fingerprint
        || record.review.matching_version != 1
        || record.review.candidate.release.guid != task.release_id
        || task.media.is_some()
    {
        return Err(failure("music_recording_acquisition_changed"));
    }
    Ok(())
}

pub(crate) fn target_id_for_task(engine: &Engine, task_id: &str) -> Result<String> {
    super::id(task_id).map_err(|_| failure("music_recording_acquisition_missing"))?;
    let record: Record = engine
        .db
        .get(ACQUISITIONS, task_id)?
        .ok_or_else(|| failure("music_recording_acquisition_missing"))?;
    let saved = saved_target(engine, &record.target_id, true)?;
    let task = engine
        .db
        .get("download_tasks", task_id)?
        .ok_or_else(|| failure("music_recording_acquisition_changed"))?;
    checked_record(&record, &saved, &task)?;
    Ok(saved.target.id)
}

pub(crate) fn persist_association(
    tx: &mut WriteTxn,
    task: &DownloadTask,
    context: &RecordingSubmission,
) -> Result<()> {
    let saved: SavedTarget = tx
        .get(TARGETS, &context.target_id)?
        .ok_or_else(|| failure("music_recording_acquisition_missing"))?;
    let saved = checked_saved(saved, &context.target_id)?;
    if saved.fingerprint != context.target_fingerprint
        || task.release_id != context.release_id
        || task.media.is_some()
    {
        return Err(failure("music_recording_acquisition_changed"));
    }
    let record = Record {
        version: 1,
        id: task.id.clone(),
        target_id: saved.target.id.clone(),
        target_fingerprint: saved.fingerprint.clone(),
        task_id: task.id.clone(),
        created_at: task.created_at.clone(),
        review: context.review.clone(),
    };
    checked_record(&record, &saved, task)?;
    write_document(tx, ACQUISITIONS, &record.id, &record)?;
    if let Some(guard) = &context.subscription {
        guard.persist(tx, task)?;
    }
    Ok(())
}

fn candidate(
    target: &MusicRecordingAcquisitionTarget,
    mut release: Release,
    policy: &MusicAudioPolicy,
) -> MusicRecordingResourceCandidate {
    let matching = matching::match_resource(&target.recording, &release);
    let audio = if release.title.len() > MAX_RESOURCE_TITLE_BYTES {
        release.title = release.title.chars().take(512).collect::<String>() + "…";
        MusicResourceAudioFacts::default()
    } else {
        audio_facts(&release.title)
    };
    let policy_evaluation = policy::evaluate(policy, &audio);
    MusicRecordingResourceCandidate {
        release,
        audio,
        matching,
        policy_evaluation,
    }
}

fn check_decision(
    candidate: &MusicRecordingResourceCandidate,
    allow_candidate: bool,
) -> Result<()> {
    if candidate.matching.status == MusicResourceMatchStatus::Rejected {
        return Err(failure("music_resource_rejected"));
    }
    if !candidate.policy_evaluation.accepted {
        return Err(failure("music_resource_policy"));
    }
    if candidate.matching.status == MusicResourceMatchStatus::Candidate && !allow_candidate {
        return Err(failure("music_resource_review"));
    }
    Ok(())
}

impl RecordingSubmission {
    pub(crate) fn cancelled(&self) -> Option<&AtomicBool> {
        self.subscription
            .as_ref()
            .map(|guard| guard.cancelled.as_ref())
    }

    pub(crate) fn routing_origin(&self) -> Option<&SiteReference> {
        self.source.routing_origin()
    }

    pub(crate) fn check(&self, engine: &Engine, cached: &CachedRelease) -> Result<()> {
        if let Some(guard) = &self.subscription {
            guard.check(engine)?;
        }
        let target = saved_target(engine, &self.target_id, true)?;
        let search: SavedSearch = engine
            .db
            .get(SEARCHES, &self.target_id)?
            .ok_or_else(|| failure("music_resource_changed"))?;
        let member = search
            .members
            .get(&self.release_id)
            .ok_or_else(|| failure("music_resource_membership"))?;
        let rebuilt = candidate(
            &target.target,
            public_release(cached, &self.release_id),
            &self.review.policy,
        );
        if search.version != 1
            || search.id != self.review.search_id
            || engine
                .db
                .get::<String>(ATTEMPTS, &self.target_id)?
                .as_deref()
                != Some(&self.review.search_id)
            || search.target_id != self.target_id
            || search.matching_version != MATCHING_VERSION
            || search.target_fingerprint != self.target_fingerprint
            || self.review.matching_version != MATCHING_VERSION
            || fingerprint(&search.policy)? != fingerprint(&self.review.policy)?
            || fingerprint(&rebuilt)? != fingerprint(&self.review.candidate)?
            || fingerprint(&member.candidate)? != fingerprint(&self.review.candidate)?
            || member.fingerprint != self.resource_fingerprint
            || fingerprint(&member.source)? != fingerprint(&self.source)?
            || target.fingerprint != self.target_fingerprint
            || resource_fingerprint(cached)? != self.resource_fingerprint
        {
            return Err(failure("music_resource_changed"));
        }
        check_decision(&rebuilt, self.review.allow_candidate)?;
        let latest = lock(&engine.releases)?
            .get(&self.release_id)
            .cloned()
            .ok_or_else(|| {
                AppError::new("expired_search", "Search again to refresh this resource.")
            })?;
        if resource_fingerprint(&latest)? != self.resource_fingerprint {
            return Err(failure("music_resource_changed"));
        }
        self.source.check(engine, cached)
    }
}

impl Engine {
    pub async fn music_recording_acquisition_target(
        &self,
        recording_id: &str,
    ) -> Result<MusicRecordingAcquisitionTarget> {
        let recording_id = super::id(recording_id)?;
        let captured_endpoint = endpoint(self)?;
        let recording = MusicBrainz {
            client: self.http.clone(),
            base: captured_endpoint.clone(),
        }
        .recording(&recording_id)
        .await?;
        if endpoint(self)? != captured_endpoint {
            return Err(failure("music_recording_catalog_changed"));
        }
        if recording.id != recording_id {
            return Err(failure("music_recording_acquisition_changed"));
        }
        let target = MusicRecordingAcquisitionTarget {
            id: id(),
            recording,
            created_at: now(),
        };
        let saved = SavedTarget {
            version: 1,
            fingerprint: fingerprint(&(1u32, &target, &captured_endpoint))?,
            target: target.clone(),
            endpoint: captured_endpoint,
        };
        self.db.put(TARGETS, &target.id, &saved)?;
        Ok(target)
    }

    pub async fn search_recording_resources_with_policy(
        &self,
        target_id: &str,
        query: Option<&str>,
        policy: MusicAudioPolicy,
    ) -> Result<MusicRecordingResourceSearch> {
        self.search_recording_resources_scoped(target_id, query, policy, None, None)
            .await
    }

    pub(crate) async fn search_recording_resources_scoped(
        &self,
        target_id: &str,
        query: Option<&str>,
        policy: MusicAudioPolicy,
        scope: Option<&SubscriptionSourcePolicy>,
        listings: Option<SubscriptionListings<'_>>,
    ) -> Result<MusicRecordingResourceSearch> {
        policy::validate(&policy)?;
        if let Some(scope) = scope {
            crate::subscriptions::sources::validate(
                scope,
                &crate::models::SubscriptionSource::Search,
            )?;
        }
        let saved = saved_target(self, target_id, true)?;
        let query = match query {
            Some(query) => super::query(query)?,
            None => super::query(&format!(
                "{} {}",
                saved
                    .target
                    .recording
                    .artist_name
                    .chars()
                    .take(80)
                    .collect::<String>(),
                saved
                    .target
                    .recording
                    .title
                    .chars()
                    .take(119)
                    .collect::<String>(),
            ))?,
        };
        let providers = providers_fingerprint(self)?;
        let search_id = id();
        self.db.put(ATTEMPTS, target_id, &search_id)?;
        let feed_source = listings
            .as_ref()
            .and_then(|listings| listings.rss)
            .map(|rss| -> Result<Source> {
                Ok(Source::Rss {
                    feed: rss.feed.clone(),
                    url_fingerprint: fingerprint(&rss.url)?,
                    site: rss.site.cloned(),
                })
            })
            .transpose()?;
        if let Some(source) = &feed_source {
            source.check_feed(self)?;
        }
        let result = if let Some(listings) = listings {
            ResourceSearchResult {
                releases: listings.releases,
                tags: Default::default(),
                failures: vec![],
                truncated: vec![],
                deferred: vec![],
                searched: 1,
                next_site_ids: None,
            }
        } else if let Some(scope) = scope {
            self.search_music_sites(&query, scope.site_ids.as_deref(), scope.include_prowlarr)
                .await?
        } else {
            self.search_music_sites(&query, None, true).await?
        };
        if let Some(scope) = scope {
            if result.searched == 0 {
                if let Some(deferred) = result.deferred.first() {
                    return Err(AppError {
                        code: "site_search_deferred".into(),
                        message: format!(
                            "The selected site is temporarily busy or cooling down. Try again after {}.",
                            deferred.retry_at
                        ),
                        retryable: true,
                    });
                }
                return Err(result
                    .failures
                    .first()
                    .map(|issue| AppError {
                        code: issue.code.clone(),
                        message:
                            "All selected recording search sources failed. Check their connections."
                                .into(),
                        retryable: issue.retryable,
                    })
                    .unwrap_or_else(|| {
                        AppError::new(
                            "site_configuration",
                            "No selected recording search provider is available.",
                        )
                    }));
            }
            if !scope.allow_partial && (!result.failures.is_empty() || !result.truncated.is_empty())
            {
                return Err(AppError::new("subscription_search_incomplete", "A selected recording search source failed or reached its result limit. No resources were submitted."));
            }
        }
        if providers_fingerprint(self)? != providers
            || saved_target(self, target_id, true)?.fingerprint != saved.fingerprint
        {
            return Err(failure("music_resource_changed"));
        }
        let cached_releases = {
            let cache = lock(&self.releases)?;
            result
                .releases
                .into_iter()
                .map(|release| {
                    let cached = cache
                        .get(&release.guid)
                        .cloned()
                        .ok_or_else(|| failure("music_resource_changed"))?;
                    Ok((release, cached))
                })
                .collect::<Result<Vec<_>>>()?
        };
        let mut prepared = Vec::with_capacity(cached_releases.len());
        for (mut returned, cached) in cached_releases {
            let public = public_release(&cached, &returned.guid);
            returned.description.clear();
            if fingerprint(&public)? != fingerprint(&returned)? {
                return Err(failure("music_resource_changed"));
            }
            let source = if let Some(source) = &feed_source {
                if cached.origin.is_some() {
                    return Err(failure("music_resource_changed"));
                }
                source.clone()
            } else {
                Source::capture(self, &cached)?
            };
            prepared.push((public, resource_fingerprint(&cached)?, source));
        }
        let matching_target = saved.target.clone();
        let matching_policy = policy.clone();
        let (members, candidates) = tokio::task::spawn_blocking(move || {
            let mut members = BTreeMap::new();
            let mut candidates = Vec::with_capacity(prepared.len());
            for (release, fingerprint, source) in prepared {
                let candidate = candidate(&matching_target, release, &matching_policy);
                members.insert(
                    candidate.release.guid.clone(),
                    Member {
                        fingerprint,
                        source,
                        candidate: candidate.clone(),
                    },
                );
                candidates.push(candidate);
            }
            (members, candidates)
        })
        .await
        .map_err(|_| AppError::new("internal", "The recording resource matching worker failed."))?;
        if providers_fingerprint(self)? != providers
            || saved_target(self, target_id, true)?.fingerprint != saved.fingerprint
        {
            return Err(failure("music_resource_changed"));
        }
        if let Some(source) = &feed_source {
            source.check_feed(self)?;
        }
        self.db.write_once(|tx| {
            if tx.get::<String>(ATTEMPTS, target_id)?.as_deref() != Some(&search_id) {
                return Err(failure("music_resource_changed"));
            }
            write_document(
                tx,
                SEARCHES,
                target_id,
                &SavedSearch {
                    version: 1,
                    id: search_id.clone(),
                    matching_version: MATCHING_VERSION,
                    policy: policy.clone(),
                    target_id: target_id.to_owned(),
                    target_fingerprint: saved.fingerprint.clone(),
                    members,
                },
            )
        })?;
        Ok(MusicRecordingResourceSearch {
            id: search_id,
            matching_version: MATCHING_VERSION,
            policy,
            target: saved.target,
            query,
            candidates,
            failures: result.failures,
            truncated: result.truncated,
            searched: result.searched,
        })
    }

    pub async fn submit_recording_resource_reviewed(
        &self,
        request: MusicResourceRequest,
    ) -> Result<Job> {
        let context = prepare_submission(
            self,
            &request.target_id,
            &request.release_id,
            &request.expected_search,
            request.allow_candidate,
        )?;
        self.submit_recording_context(
            &request.release_id,
            request.directory.as_deref(),
            request.downloader_id.as_deref(),
            &request.expected_destination,
            &context,
        )
        .await
    }

    pub(crate) async fn submit_recording_subscription_resource(
        &self,
        request: MusicResourceRequest,
        guard: super::recording_subscriptions::SubmissionGuard,
    ) -> Result<Job> {
        guard.check(self)?;
        let subscription: super::recording_subscriptions::MusicRecordingSubscription = self
            .db
            .get("music_recording_subscriptions", &guard.subscription_id)?
            .ok_or_else(|| {
                AppError::new(
                    "music_recording_subscription_changed",
                    "The recording subscription was removed.",
                )
            })?;
        let mut context = prepare_submission(
            self,
            &request.target_id,
            &request.release_id,
            &request.expected_search,
            false,
        )?;
        let cached = lock(&self.releases)?
            .get(&request.release_id)
            .cloned()
            .ok_or_else(|| failure("music_resource_changed"))?;
        let origin = context.source.routing_origin().or(cached.origin.as_ref());
        let downloader = self
            .release_downloader_selection(subscription.config.downloader_id.as_deref(), origin)?;
        if subscription.target.id != request.target_id
            || fingerprint(&subscription.config.audio_policy)?
                != fingerprint(&context.review.policy)?
            || request.directory != subscription.config.download_directory
            || request.downloader_id != downloader
            || request.allow_candidate
        {
            return Err(AppError::new(
                "music_recording_subscription_changed",
                "The reviewed recording resource or route does not match the saved subscription.",
            ));
        }
        context.subscription = Some(guard);
        self.submit_recording_context(
            &request.release_id,
            request.directory.as_deref(),
            request.downloader_id.as_deref(),
            &request.expected_destination,
            &context,
        )
        .await
    }

    pub fn music_recording_acquisitions(
        &self,
        requested_page: u32,
    ) -> Result<MusicRecordingAcquisitionPage> {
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
            let saved = checked_saved(
                self.db
                    .get(TARGETS, &record.target_id)?
                    .ok_or_else(|| failure("music_recording_acquisition_changed"))?,
                &record.target_id,
            )?;
            let task: DownloadTask = self
                .db
                .get("download_tasks", &record.task_id)?
                .ok_or_else(|| failure("music_recording_acquisition_changed"))?;
            checked_record(&record, &saved, &task)?;
            items.push(MusicRecordingAcquisition {
                id: record.id,
                target: saved.target,
                task,
                review: record.review,
            });
        }
        Ok(MusicRecordingAcquisitionPage {
            items,
            page,
            pages: total.div_ceil(PAGE_SIZE).max(1),
            total,
        })
    }
}

pub(crate) fn prepare_submission(
    engine: &Engine,
    target_id: &str,
    release_id: &str,
    expected_search: &str,
    allow_candidate: bool,
) -> Result<RecordingSubmission> {
    let saved = saved_target(engine, target_id, true)?;
    let search: SavedSearch = engine
        .db
        .get(SEARCHES, target_id)?
        .ok_or_else(|| failure("music_resource_membership"))?;
    if search.version != 1
        || search.id != expected_search
        || search.matching_version != MATCHING_VERSION
        || search.target_id != target_id
        || search.target_fingerprint != saved.fingerprint
        || engine.db.get::<String>(ATTEMPTS, target_id)?.as_deref() != Some(&search.id)
    {
        return Err(failure("music_resource_changed"));
    }
    let member = search
        .members
        .get(release_id)
        .ok_or_else(|| failure("music_resource_membership"))?;
    check_decision(&member.candidate, allow_candidate)?;
    let context = RecordingSubmission {
        target_id: target_id.to_owned(),
        target_fingerprint: saved.fingerprint,
        release_id: release_id.to_owned(),
        resource_fingerprint: member.fingerprint.clone(),
        source: member.source.clone(),
        review: MusicRecordingResourceReview {
            search_id: search.id,
            matching_version: search.matching_version,
            policy: search.policy,
            candidate: member.candidate.clone(),
            allow_candidate,
            reviewed_at: now(),
        },
        subscription: None,
    };
    let cached = lock(&engine.releases)?
        .get(release_id)
        .cloned()
        .ok_or_else(|| AppError::new("expired_search", "Search again to refresh this resource."))?;
    context.check(engine, &cached)?;
    Ok(context)
}
