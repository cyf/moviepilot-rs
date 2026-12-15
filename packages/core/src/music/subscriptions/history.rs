//! Album completion is a single durable lifecycle decision, never a progress-read side effect.
use super::*;
use crate::{
    db::{insert_event, record_payload, write_document, Database, WriteTxn},
    models::{LocalizedMessage, Notification, WorkflowEventKind},
    music::{organization, organization::journal},
    service::id,
};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{collections::HashSet, path::Path};

fn history_error(code: &str) -> AppError {
    AppError::new(
        code,
        match code {
            "music_subscription_history_not_found" => {
                "This album completion history was not found."
            }
            "music_subscription_history_confirmation" => {
                "Review this completion record and explicitly confirm the action."
            }
            "music_subscription_restore_conflict" => {
                "This exact album edition already has an active or queued subscription."
            }
            "music_subscription_history_query" => {
                "Choose a valid history page and search of up to 160 characters."
            }
            _ => "This album completion record changed. Reload its history before continuing.",
        },
    )
}

fn basis(
    sub: &MusicSubscription,
    progress: &MusicSubscriptionProgress,
) -> Option<MusicSubscriptionCompletionBasis> {
    if !sub.config.enabled
        || progress.revision != sub.revision
        || progress.subscription_id != sub.id
        || progress.error_code.is_some()
        || progress.active_job_id.is_some()
        || !progress.active_task_ids.is_empty()
    {
        return None;
    }
    match progress.state {
        MusicSubscriptionState::Complete => {
            let coverage = progress.coverage.as_ref()?;
            let quality = progress.quality.as_ref()?;
            let expected = coverage.expected_tracks.filter(|total| *total > 0)?;
            (coverage.catalog_complete
                && coverage.complete
                && coverage.present_tracks == expected
                && coverage.missing_tracks == 0
                && quality.policy_satisfied
                && quality.unknown_tracks == 0
                && quality.measured_tracks == expected
                && (!sub.config.allow_upgrades
                    || quality.lowest_score.is_some_and(|score| {
                        score >= sub.config.upgrade_until_score.unwrap_or(100)
                    })))
            .then_some(MusicSubscriptionCompletionBasis::VerifiedLocal)
        }
        MusicSubscriptionState::Available if !sub.config.allow_upgrades => {
            let presence = progress.server_presence.as_ref()?;
            if !presence.current || presence.target_id != sub.target.id {
                return None;
            }
            let present = match sub.config.server_policy.unwrap_or_default() {
                MusicServerPolicy::Ignore => false,
                MusicServerPolicy::Album => presence.reported_present,
                MusicServerPolicy::Edition => presence.exact_edition_present,
            };
            present.then_some(MusicSubscriptionCompletionBasis::MediaServer)
        }
        _ => None,
    }
}

struct EvidenceScope {
    album_id: String,
    release_id: String,
    endpoint: String,
    server_documents: Vec<String>,
}

fn feed(hash: &mut Sha256, collection: &str, id: &str, body: &str) {
    for value in [collection, id, body] {
        hash.update((value.len() as u64).to_le_bytes());
        hash.update(value.as_bytes());
    }
}

fn push_doc(
    rows: &mut Vec<(String, String, String)>,
    collection: &str,
    id: &str,
    body: Option<Value>,
) -> Result<()> {
    if let Some(body) = body {
        rows.push((
            collection.to_owned(),
            id.to_owned(),
            serde_json::to_string(&body)?,
        ));
    }
    Ok(())
}

type EvidenceLookup<'a> = dyn Fn(&str, &str) -> Result<Option<Value>> + 'a;
type EvidenceList<'a> = dyn Fn(&str) -> Result<Vec<(String, Value)>> + 'a;

/// Follow only this edition's receipts and acquisition graph. File and artifact
/// rows use indexed ID lookups; unrelated library inventories are never scanned.
fn evidence_rows(
    get: &EvidenceLookup<'_>,
    list: &EvidenceList<'_>,
    scope: &EvidenceScope,
) -> Result<Vec<(String, String, String)>> {
    let mut plan_ids = Vec::new();
    for (id, body) in list("music_organization_plans")? {
        let album = body["sources"][0]["binding"]["candidate"]["album"]["id"]
            .as_str()
            .unwrap_or_default();
        let release = body["plan"]["release_id"].as_str().unwrap_or_default();
        let endpoint = body["sources"][0]["endpoint"].as_str().unwrap_or_default();
        if album == scope.album_id
            && release == scope.release_id
            && url::Url::parse(endpoint)
                .is_ok_and(|url| url.as_str().trim_end_matches('/') == scope.endpoint)
        {
            plan_ids.push(id);
        }
    }
    let mut target_ids = Vec::new();
    for (id, body) in list("music_acquisition_targets")? {
        let album = body["target"]["album"]["id"].as_str().unwrap_or_default();
        let release = body["target"]["release"]["id"].as_str().unwrap_or_default();
        let endpoint = body["endpoint"].as_str().unwrap_or_default();
        if album == scope.album_id && release == scope.release_id && endpoint == scope.endpoint {
            target_ids.push(id);
        }
    }
    let mut acquisitions = Vec::new();
    for (id, body) in list("music_acquisitions")? {
        let target_id = body["target_id"].as_str().unwrap_or_default();
        if target_ids.iter().any(|wanted| wanted == target_id) {
            let task_id = body["task_id"].as_str().unwrap_or(id.as_str()).to_owned();
            acquisitions.push((id, task_id, body));
        }
    }
    let mut destination_ids = Vec::new();
    for (id, body) in list("music_organization_destinations")? {
        let plan_id = body["plan_id"].as_str().unwrap_or_default();
        if plan_ids.iter().any(|wanted| wanted == plan_id) {
            destination_ids.push(id);
        }
    }
    let mut source_ids = HashSet::new();
    for plan_id in &plan_ids {
        if let Some(plan) = get("music_organization_plans", plan_id)? {
            if let Some(sources) = plan["sources"].as_array() {
                for source in sources {
                    if let Some(file_id) = source["file"]["id"].as_str() {
                        source_ids.insert(file_id.to_owned());
                    }
                }
            }
        }
    }

    let mut rows = Vec::new();
    for id in &target_ids {
        push_doc(
            &mut rows,
            "music_acquisition_targets",
            id,
            get("music_acquisition_targets", id)?,
        )?;
    }
    for (id, task_id, body) in &acquisitions {
        rows.push((
            "music_acquisitions".into(),
            id.clone(),
            serde_json::to_string(body)?,
        ));
        push_doc(
            &mut rows,
            "music_subscription_acquisitions",
            task_id,
            get("music_subscription_acquisitions", task_id)?,
        )?;
        push_doc(
            &mut rows,
            "download_tasks",
            task_id,
            get("download_tasks", task_id)?,
        )?;
    }
    for id in &plan_ids {
        push_doc(
            &mut rows,
            "music_organization_plans",
            id,
            get("music_organization_plans", id)?,
        )?;
    }
    for id in &destination_ids {
        push_doc(
            &mut rows,
            "music_organization_destinations",
            id,
            get("music_organization_destinations", id)?,
        )?;
        push_doc(
            &mut rows,
            "music_tagging_artifacts",
            id,
            get("music_tagging_artifacts", id)?,
        )?;
    }
    for id in &source_ids {
        push_doc(
            &mut rows,
            "music_library_files",
            id,
            get("music_library_files", id)?,
        )?;
        push_doc(
            &mut rows,
            "music_file_bindings",
            id,
            get("music_file_bindings", id)?,
        )?;
        push_doc(
            &mut rows,
            "music_binding_revisions",
            id,
            get("music_binding_revisions", id)?,
        )?;
    }
    for id in &scope.server_documents {
        push_doc(&mut rows, "server_library", id, get("server_library", id)?)?;
    }
    rows.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    Ok(rows)
}

fn hash_evidence(rows: Vec<(String, String, String)>) -> String {
    let mut hash = Sha256::new();
    for (collection, id, body) in rows {
        feed(&mut hash, &collection, &id, &body);
    }
    hex::encode(hash.finalize())
}

fn evidence_generation_db(db: &Database, scope: &EvidenceScope) -> Result<String> {
    let get = |collection: &str, id: &str| db.get::<Value>(collection, id);
    let list = |collection: &str| db.list_id_prefix::<Value>(collection, "");
    Ok(hash_evidence(evidence_rows(&get, &list, scope)?))
}

fn evidence_generation_tx(tx: &WriteTxn, scope: &EvidenceScope) -> Result<String> {
    let get = |collection: &str, id: &str| tx.get::<Value>(collection, id);
    let list = |collection: &str| -> Result<Vec<(String, Value)>> {
        let mut out = Vec::new();
        for id in tx.list_ids(collection)? {
            if let Some(value) = tx.get::<Value>(collection, &id)? {
                out.push((id, value));
            }
        }
        Ok(out)
    };
    Ok(hash_evidence(evidence_rows(&get, &list, scope)?))
}

struct FileProof {
    root: journal::Root,
    path: String,
    identity: journal::FileIdentity,
    digest: String,
    attributes: Option<u32>,
}

#[derive(Deserialize)]
struct TaggedProof {
    identity: journal::FileIdentity,
    digest: String,
    attributes: u32,
}
#[derive(Deserialize)]
struct TaggedArtifact {
    proof: TaggedProof,
}

fn file_attributes(metadata: &std::fs::Metadata) -> u32 {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes()
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.permissions().mode()
    }
    #[cfg(not(any(windows, unix)))]
    {
        u32::from(metadata.permissions().readonly())
    }
}

impl FileProof {
    fn check(&self, flag: &AtomicBool) -> Result<()> {
        journal::check_root(&self.root)?;
        let path = crate::library::checked_file(Path::new(&self.root.path), Path::new(&self.path))?;
        let signature = crate::service::source_signature(&path)?;
        if journal::identity(&path)? != self.identity {
            return Err(changed());
        }
        let digest = journal::digest(&path, flag)?;
        // A rename or in-place edit during hashing must not substitute a file
        // after the first identity check has already succeeded.
        let current =
            crate::library::checked_file(Path::new(&self.root.path), Path::new(&self.path))?;
        if current != path
            || journal::identity(&current)? != self.identity
            || crate::service::source_signature(&current)? != signature
            || digest != self.digest
            || self.attributes.is_some_and(|attributes| {
                std::fs::symlink_metadata(&current)
                    .map_or(true, |meta| file_attributes(&meta) != attributes)
            })
        {
            return Err(changed());
        }
        journal::check_root(&self.root)
    }
}

fn file_proofs(engine: &Engine, progress: &MusicSubscriptionProgress) -> Result<Vec<FileProof>> {
    let mut seen = HashSet::new();
    let mut proofs = Vec::new();
    for track in &progress.coverage.as_ref().ok_or_else(changed)?.tracks {
        for destination in &track.destinations {
            if !seen.insert(&destination.destination_id) {
                continue;
            }
            let trusted = organization::trusted_destination(engine, &destination.destination_id)?;
            if trusted.record.path != destination.path {
                return Err(changed());
            }
            let artifact: Option<TaggedArtifact> = engine
                .db
                .get("music_tagging_artifacts", &destination.destination_id)?;
            let (identity, digest, attributes) =
                artifact.map_or((trusted.identity, trusted.digest, None), |artifact| {
                    (
                        artifact.proof.identity,
                        artifact.proof.digest,
                        Some(artifact.proof.attributes),
                    )
                });
            proofs.push(FileProof {
                root: trusted.root.clone(),
                path: destination.path.clone(),
                identity,
                digest,
                attributes,
            });
        }
    }
    Ok(proofs)
}

fn active_run(tx: &WriteTxn, subscription_id: &str) -> Result<bool> {
    Ok(tx
        .list::<MusicSubscriptionRun>(RUNS)?
        .into_iter()
        .any(|run| {
            run.subscription_id == subscription_id
                && matches!(
                    run.state,
                    MusicSubscriptionRunState::Queued | MusicSubscriptionRunState::Running
                )
        }))
}

impl Engine {
    fn music_completion_permits(&self) -> Result<Vec<tokio::sync::SemaphorePermit<'_>>> {
        [
            &*self.automation_gate,
            &self.download_gate,
            &*self.music_scan_gate,
            &*self.organization_gate,
            &*self.server_sync_gate,
            &*self.postprocess_gate,
        ]
        .into_iter()
        .map(|gate| {
            gate.try_acquire().map_err(|_| {
                AppError::new(
                    "busy",
                    "A download, library, or album subscription operation is running.",
                )
            })
        })
        .collect()
    }

    fn complete_music_subscription_snapshot(&self, sub: &MusicSubscription) -> Result<bool> {
        let include_servers =
            sub.config.server_policy.unwrap_or_default() != MusicServerPolicy::Ignore;
        let (settings, servers) = {
            let _configuration = lock(&self.server_config_gate)?;
            (
                serde_json::to_value(self.settings()?)?,
                if include_servers {
                    self.server_coverage_key()?
                } else {
                    Vec::new()
                },
            )
        };
        let scope = EvidenceScope {
            album_id: sub.target.album.id.clone(),
            release_id: sub.target.release.id.clone(),
            endpoint: acquisition::target_endpoint(self, &sub.target.id)?,
            server_documents: servers
                .iter()
                .flat_map(|(id, _)| {
                    if id == crate::media_server::connections::LEGACY {
                        ["snapshot".to_string(), "monitor".to_string()]
                    } else {
                        [format!("{id}:snapshot"), format!("{id}:monitor")]
                    }
                })
                .collect(),
        };
        let generation = evidence_generation_db(&self.db, &scope)?;
        let flag = AtomicBool::new(false);
        let progress = self.music_progress_for(sub, &flag)?;
        let Some(basis) = basis(sub, &progress) else {
            return Ok(false);
        };
        let proofs = if basis == MusicSubscriptionCompletionBasis::VerifiedLocal {
            file_proofs(self, &progress)?
        } else {
            Vec::new()
        };
        let record = MusicSubscriptionHistory {
            id: id(),
            revision: id(),
            subscription: sub.clone(),
            progress,
            basis,
            completed_at: now(),
            restored_at: None,
        };
        // Configuration setters take this mutex before writing. The search
        // mutex closes the queued-reservation race while automation is gated.
        let _configuration = lock(&self.server_config_gate)?;
        if serde_json::to_value(self.settings()?)? != settings
            || include_servers && self.server_coverage_key()? != servers
            || serde_json::to_value(acquisition::load_target(self, &sub.target.id)?)?
                != serde_json::to_value(&sub.target)?
        {
            return Ok(false);
        }
        let server_connections = if include_servers {
            self.music_server_presence_connections()?
        } else {
            Vec::new()
        };
        let searches = lock(&self.music_subscription_searches)?;
        if searches.contains_key(&sub.id) {
            return Ok(false);
        }
        let archived = self.db.write_once(|tx| {
            let Some(latest) = tx.get::<MusicSubscription>(SUBSCRIPTIONS, &sub.id)? else {
                return Ok(false);
            };
            if serde_json::to_value(latest)? != serde_json::to_value(sub)?
                || serde_json::to_value(
                    tx.get::<crate::models::Settings>("settings", "main")?
                        .unwrap_or_else(crate::models::Settings::initial),
                )? != settings
                || active_run(tx, &sub.id)?
                || evidence_generation_tx(tx, &scope)? != generation
            {
                return Ok(false);
            }
            for proof in &proofs {
                proof.check(&flag)?;
            }
            if let Some(presence) = &record.progress.server_presence {
                if !crate::media_server::music::presence_is_current(
                    tx,
                    &server_connections,
                    presence,
                )? {
                    return Ok(false);
                }
            }
            write_document(tx, HISTORY, &record.id, &record)?;
            let event_id = format!("music_subscription_completed:{}", record.id);
            insert_event(
                tx,
                &event_id,
                WorkflowEventKind::SubscriptionCompleted,
                &record.id,
                &sub.target.album.title,
            )?;
            // Exclude provider URLs, source queries, credentials and local paths.
            record_payload(
                tx,
                &event_id,
                &serde_json::json!({
                    "subscription": {
                        "id":sub.id,"kind":"music",
                        "album":{"id":sub.target.album.id,"title":sub.target.album.title,"artist_name":sub.target.album.artist_name},
                        "release":{"id":sub.target.release.id,"title":sub.target.release.title},
                        "audio_policy":sub.config.audio_policy,"allow_upgrades":sub.config.allow_upgrades,
                        "upgrade_until_score":sub.config.upgrade_until_score,"server_policy":sub.config.server_policy
                    },
                    "completion": {
                        "id":record.id,"basis":record.basis,
                        "total_tracks":record.progress.coverage.as_ref().and_then(|coverage|coverage.expected_tracks),
                        "verified_tracks":record.progress.coverage.as_ref().map(|coverage|coverage.present_tracks),
                        "reported_present":record.progress.server_presence.as_ref().map(|presence|presence.reported_present),
                        "exact_edition_present":record.progress.server_presence.as_ref().map(|presence|presence.exact_edition_present),
                        "completed_at":record.completed_at
                    }
                }),
            )?;
            crate::notifications::enqueue_notification(
                tx,
                &Notification {
                    artwork: None,
                    id: format!("music-subscription-completed:{}", record.id),
                    level: "success".into(),
                    message: format!(
                        "Subscription completed and archived: {}",
                        sub.target.album.title
                    ),
                    localized_message: Some(LocalizedMessage::SubscriptionCompleted {
                        title: sub.target.album.title.clone(),
                    }),
                    created_at: record.completed_at.clone(),
                },
                None,
            )?;
            tx.delete(SUBSCRIPTIONS, &sub.id)?;
            Ok(true)
        })?;
        drop(searches);
        if archived {
            self.notification_wakeup.notify_one();
            self.emit(
                "music_subscriptions",
                "Album subscription completed and archived",
            );
            self.emit("notifications", "Album completion notification queued");
        }
        Ok(archived)
    }

    /// Called explicitly by automation or the user; reading progress never archives.
    pub fn reconcile_music_subscription_completions(&self) -> Result<u32> {
        let _permits = self.music_completion_permits()?;
        let mut count = 0;
        for sub in self
            .music_subscriptions()?
            .into_iter()
            .filter(|sub| sub.config.enabled)
        {
            match self.complete_music_subscription_snapshot(&sub) {
                Ok(true) => count += 1,
                Ok(false) => {}
                Err(error)
                    if matches!(
                        error.code.as_str(),
                        "database" | "invalid_data" | "internal"
                    ) =>
                {
                    return Err(error)
                }
                Err(error) => {
                    tracing::warn!(code=%error.code, subscription=%sub.id, "Album completion deferred; active subscription preserved")
                }
            }
        }
        Ok(count)
    }

    pub fn music_subscription_history(
        &self,
        request: &MusicSubscriptionHistoryRequest,
    ) -> Result<MusicSubscriptionHistoryPage> {
        if !(1..=1_000_000).contains(&request.page)
            || request.query.chars().take(161).count() > 160
            || request.query.chars().any(char::is_control)
        {
            return Err(history_error("music_subscription_history_query"));
        }
        let query = request.query.trim().to_ascii_lowercase();
        let mut items: Vec<MusicSubscriptionHistory> = self.db.list(HISTORY)?;
        items.retain(|record| {
            let haystack = format!(
                "{} {} {}",
                record.subscription.target.album.title,
                record.subscription.target.album.artist_name,
                record.subscription.target.release.title
            )
            .to_ascii_lowercase();
            haystack.contains(&query)
        });
        items.sort_by(|a, b| {
            b.completed_at
                .cmp(&a.completed_at)
                .then_with(|| b.id.cmp(&a.id))
        });
        let total = items.len() as u32;
        let start = ((request.page - 1) * 30) as usize;
        let items = items.into_iter().skip(start).take(30).collect();
        Ok(MusicSubscriptionHistoryPage {
            items,
            total,
            page: request.page,
            pages: total.div_ceil(30).max(1),
        })
    }

    pub fn restore_music_subscription_history(
        &self,
        history_id: &str,
        expected_revision: &str,
        confirmed: bool,
    ) -> Result<MusicSubscription> {
        if !confirmed {
            return Err(history_error("music_subscription_history_confirmation"));
        }
        let _configuration = lock(&self.server_config_gate)?;
        let captured: MusicSubscriptionHistory = self
            .db
            .get(HISTORY, history_id)?
            .ok_or_else(|| history_error("music_subscription_history_not_found"))?;
        if expected_revision.is_empty() || captured.revision != expected_revision {
            return Err(history_error("music_subscription_history_changed"));
        }
        let target = acquisition::load_target(self, &captured.subscription.target.id)?;
        let endpoint = acquisition::target_endpoint(self, &target.id)?;
        let settings = serde_json::to_value(self.settings()?)?;
        let saved_target: Option<serde_json::Value> =
            self.db.get("music_acquisition_targets", &target.id)?;
        let canonical = format!(
            "album:{}",
            acquisition::fingerprint(&(&endpoint, &target.album.id, &target.release.id))?
        );
        if canonical != captured.subscription.id
            || serde_json::to_value(&target)?
                != serde_json::to_value(&captured.subscription.target)?
        {
            return Err(history_error("music_subscription_history_changed"));
        }
        let mut sub = captured.subscription.clone();
        sub.revision = id();
        sub.config.enabled = false;
        sub.last_run = None;
        sub.last_error = None;
        store::validate(&sub.config)?;
        let searches = lock(&self.music_subscription_searches)?;
        let restored = self.db.write_once(|tx| {
            let mut record: MusicSubscriptionHistory = tx
                .get(HISTORY, history_id)?
                .ok_or_else(|| history_error("music_subscription_history_not_found"))?;
            if serde_json::to_value(&record)? != serde_json::to_value(&captured)? {
                return Err(history_error("music_subscription_history_changed"));
            }
            if tx.get::<serde_json::Value>("music_acquisition_targets", &target.id)? != saved_target
                || serde_json::to_value(
                    tx.get::<crate::models::Settings>("settings", "main")?
                        .unwrap_or_else(crate::models::Settings::initial),
                )? != settings
            {
                return Err(history_error("music_subscription_history_changed"));
            }
            if searches.contains_key(&canonical)
                || tx
                    .get::<MusicSubscription>(SUBSCRIPTIONS, &canonical)?
                    .is_some()
                || active_run(tx, &canonical)?
            {
                return Err(history_error("music_subscription_restore_conflict"));
            }
            record.restored_at = Some(now());
            record.revision = id();
            write_document(tx, SUBSCRIPTIONS, &sub.id, &sub)?;
            write_document(tx, HISTORY, history_id, &record)?;
            Ok(sub.clone())
        })?;
        self.emit("music_subscriptions", "Album subscription restored paused");
        Ok(restored)
    }

    pub fn delete_music_subscription_history(
        &self,
        history_id: &str,
        expected_revision: &str,
        confirmed: bool,
    ) -> Result<()> {
        if !confirmed {
            return Err(history_error("music_subscription_history_confirmation"));
        }
        self.db.write_once(|tx| {
            let record: MusicSubscriptionHistory = tx
                .get(HISTORY, history_id)?
                .ok_or_else(|| history_error("music_subscription_history_not_found"))?;
            if expected_revision.is_empty() || record.revision != expected_revision {
                return Err(history_error("music_subscription_history_changed"));
            }
            tx.delete(HISTORY, history_id)
        })?;
        self.emit("music_subscriptions", "Album completion history deleted");
        Ok(())
    }
}
