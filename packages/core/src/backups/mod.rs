//! Managed database snapshots, bounded workers, scheduling and pre-migration recovery points.
pub mod offline;
mod storage;
use crate::{
    db::write_document,
    models::Job,
    service::{id, lock, now},
    AppError, Engine, Result,
};
use chrono::{DateTime, Utc};
use fjall::Readable;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};
use ts_rs::TS;

const PROFILE_EXPORT_VERSION: u32 = 1;
const MAX_PROFILE_EXPORT_BYTES: usize = 8 * 1024 * 1024;
const MAX_PROFILE_DOCUMENTS: usize = 10_000;
const PORTABLE_COLLECTIONS: &[&str] = &[
    "settings",
    "subscriptions",
    "workflows",
    "classification",
    "release_rules",
    "episode_format_rules",
    "organization_settings",
    "rss_feeds",
    "model_providers",
    "mcp_clients",
    "media_server_connections",
];

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct ProfileDocument {
    pub collection: String,
    pub id: String,
    #[ts(type = "unknown")]
    pub body: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct ProfileExport {
    pub version: u32,
    pub schema_version: u32,
    pub exported_at: String,
    pub documents: Vec<ProfileDocument>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ProfileImportPreview {
    pub entries: Vec<ProfileDocument>,
    pub new_count: u32,
    pub replace_count: u32,
    pub revision: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ProfileImportResult {
    pub imported: u32,
    pub replaced: u32,
    pub total: u32,
}

fn profile_invalid() -> AppError {
    AppError::new(
        "profile_export",
        "Choose a version 1 profile export with valid, non-secret settings.",
    )
}

fn parse_profile(payload: &str) -> Result<ProfileExport> {
    if payload.len() > MAX_PROFILE_EXPORT_BYTES {
        return Err(profile_invalid());
    }
    let export: ProfileExport = serde_json::from_str(payload).map_err(|_| profile_invalid())?;
    let mut identities = HashSet::new();
    if export.version != PROFILE_EXPORT_VERSION
        || export.schema_version == 0
        || export.schema_version > crate::db::CURRENT_SCHEMA_VERSION
        || export.documents.len() > MAX_PROFILE_DOCUMENTS
        || export.documents.iter().any(|d| {
            !PORTABLE_COLLECTIONS.contains(&d.collection.as_str())
                || d.collection.is_empty()
                || d.id.is_empty()
                || d.id.len() > 512
                || !identities.insert((&d.collection, &d.id))
                || serde_json::to_string(&d.body)
                    .map(|s| s.len() > MAX_PROFILE_EXPORT_BYTES)
                    .unwrap_or(true)
        })
    {
        if export.schema_version > crate::db::CURRENT_SCHEMA_VERSION {
            return Err(AppError::new(
                "profile_schema",
                "This profile export was created by a newer application schema. Update MoviePilot before importing it.",
            ));
        }
        return Err(profile_invalid());
    }
    Ok(export)
}

fn review_revision(db: &crate::db::Database, export: &ProfileExport) -> Result<String> {
    let mut documents = export.documents.iter().collect::<Vec<_>>();
    documents.sort_by(|a, b| (&a.collection, &a.id).cmp(&(&b.collection, &b.id)));
    let mut state = Vec::with_capacity(documents.len());
    for document in documents {
        let current: Option<serde_json::Value> = db.get(&document.collection, &document.id)?;
        state.push((&document.collection, &document.id, &document.body, current));
    }
    let bytes = serde_json::to_vec(&(export.version, export.schema_version, state))?;
    Ok(hex::encode(Sha256::digest(bytes)))
}

fn normalized_settings(mut value: crate::models::Settings) -> Result<crate::models::Settings> {
    crate::recognize::words::Words::with_release_groups(
        &value.recognition_words,
        &value.custom_release_groups,
    )?;
    crate::downloads::directory::validate(value.download_directory.as_deref())?;
    if !(1..=8760).contains(&value.subscription_search_interval_hours) {
        return Err(profile_invalid());
    }
    if value.language == "zh" {
        value.language = "zh-Hans".into();
    }
    if value.hue > 360 {
        value.hue = crate::models::DEFAULT_HUE;
    }
    for base in [
        &value.tmdb_url,
        &value.bangumi_url,
        &value.anilist_url,
        &value.douban_url,
        &value.tvdb_url,
        &value.imdb_suggestion_url,
        &value.imdb_graphql_url,
        &value.musicbrainz_url,
        &value.lrclib_url,
        &value.amll_url,
        &value.theaudiodb_url,
        &value.prowlarr_url,
        &value.qbittorrent_url,
        &value.transmission_url,
        &value.media_server_url,
    ] {
        if !base.is_empty() {
            crate::providers::endpoint(base, "")?;
        }
    }
    if !value.rtorrent_url.is_empty() {
        crate::providers::rtorrent::rpc_endpoint(&value.rtorrent_url)?;
    }
    if !["en", "zh-Hans"].contains(&value.language.as_str())
        || !["system", "light", "dark"].contains(&value.theme.as_str())
        || ![
            "jellyfin",
            "emby",
            "plex",
            "kodi",
            "navidrome",
            "vyo",
            "trimemedia",
            "zspace",
            "ugreen",
            "ugreen_internal",
        ]
        .contains(&value.media_server_kind.as_str())
    {
        return Err(profile_invalid());
    }
    value.subtitle_default_language = value.subtitle_default_language.trim().to_owned();
    if value.subtitle_default_language.len() > 16
        || value
            .subtitle_default_language
            .chars()
            .any(|c| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
    {
        return Err(profile_invalid());
    }
    value.fanart_lang = value
        .fanart_lang
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .take(8)
        .collect::<Vec<_>>()
        .join(",");
    if value.fanart_lang.len() > 64
        || value
            .fanart_lang
            .chars()
            .any(|c| !(c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == ','))
    {
        return Err(profile_invalid());
    }
    if value.fanart_enable || !value.fanart_url.trim().is_empty() {
        crate::providers::endpoint(&value.fanart_url, "/")?;
    }
    if !value.library_path.is_empty() && !Path::new(&value.library_path).is_absolute() {
        return Err(profile_invalid());
    }
    for mapping in &value.path_mappings {
        if mapping.remote.is_empty() || !Path::new(&mapping.local).is_absolute() {
            return Err(profile_invalid());
        }
    }
    crate::media_server::refresh::validate_scan_paths(
        value.media_server_scan_paths.as_deref().unwrap_or_default(),
    )
    .map_err(|_| profile_invalid())?;
    value.music_catalog_sources =
        crate::music::normalize_music_catalog_sources(&value.music_catalog_sources);
    crate::music::validate_release_preferences(&value)?;
    crate::naming::validate(&value.naming)?;
    crate::postprocess::validate_policy(&value.postprocessing)?;
    Ok(value)
}

fn config_body(body: &mut serde_json::Value) -> Result<serde_json::Value> {
    body.get("config")
        .cloned()
        .filter(serde_json::Value::is_object)
        .ok_or_else(profile_invalid)
}

fn normalize_profile_documents(
    export: &mut ProfileExport,
) -> Result<Option<crate::models::Settings>> {
    let mut settings = None;
    for document in &mut export.documents {
        match document.collection.as_str() {
            "settings" => {
                if document.id != "main" {
                    return Err(profile_invalid());
                }
                let value = normalized_settings(
                    serde_json::from_value(document.body.clone()).map_err(|_| profile_invalid())?,
                )?;
                document.body = serde_json::to_value(&value)?;
                settings = Some(value);
            }
            "subscriptions" => {
                let value: crate::models::Subscription =
                    serde_json::from_value(document.body.clone()).map_err(|_| profile_invalid())?;
                crate::automation::validate_subscription(&value).map_err(|_| profile_invalid())?;
            }
            "workflows" => {
                let value: crate::models::Workflow =
                    serde_json::from_value(document.body.clone()).map_err(|_| profile_invalid())?;
                let value = crate::workflows::normalized(value).map_err(|_| profile_invalid())?;
                document.body = serde_json::to_value(value)?;
            }
            "classification" => {
                if document.id != "state" {
                    return Err(profile_invalid());
                }
                let value: crate::classification::types::ClassificationState =
                    serde_json::from_value(document.body.clone()).map_err(|_| profile_invalid())?;
                crate::classification::validate(&value.policy).map_err(|_| profile_invalid())?;
                for policy in &value.history {
                    crate::classification::validate(policy).map_err(|_| profile_invalid())?;
                }
            }
            "release_rules" => {
                if document.id != "catalog" {
                    return Err(profile_invalid());
                }
                let value: crate::models::ReleaseRuleCatalog =
                    serde_json::from_value(document.body.clone()).map_err(|_| profile_invalid())?;
                crate::filters::rules::RuleSet::new(&value, &[]).map_err(|_| profile_invalid())?;
            }
            "episode_format_rules" => {
                if document.id != "main" {
                    return Err(profile_invalid());
                }
                let rules: Vec<crate::recognize::episode_format::EpisodeRule> =
                    serde_json::from_value(document.body.clone()).map_err(|_| profile_invalid())?;
                crate::recognize::episode_format::validate_rules(&rules)
                    .map_err(|_| profile_invalid())?;
                document.body = serde_json::to_value(rules)?;
            }
            "organization_settings" => {
                let patterns: Vec<String> =
                    serde_json::from_value(document.body.clone()).map_err(|_| profile_invalid())?;
                match document.id.as_str() {
                    "exclude_words" => {
                        crate::organize::exclusions::compile(&patterns)
                            .map_err(|_| profile_invalid())?;
                    }
                    "customization" => {
                        crate::naming::customization::compile(&patterns)
                            .map_err(|_| profile_invalid())?;
                    }
                    _ => return Err(profile_invalid()),
                }
            }
            "rss_feeds" => {
                let mut value: crate::models::RssFeed =
                    serde_json::from_value(document.body.clone()).map_err(|_| profile_invalid())?;
                if value.name.trim().is_empty()
                    || value.name.len() > 160
                    || value.name.chars().any(char::is_control)
                    || !(5..=10080).contains(&value.interval_minutes)
                {
                    return Err(profile_invalid());
                }
                value.auth_saved = false;
                document.body = serde_json::to_value(value)?;
            }
            "model_providers" => {
                let config = config_body(&mut document.body)?;
                let value: crate::agent::ModelConfig =
                    serde_json::from_value(config).map_err(|_| profile_invalid())?;
                if value.name.trim().is_empty()
                    || value.model.trim().is_empty()
                    || !(32..=32768).contains(&value.max_output_tokens)
                {
                    return Err(profile_invalid());
                }
                crate::providers::endpoint(&value.base_url, "models")
                    .map_err(|_| profile_invalid())?;
                document.body["credential_revision"] = serde_json::Value::Null;
            }
            "mcp_clients" => {
                let config = config_body(&mut document.body)?;
                let value: crate::mcp::clients::McpClientConfig =
                    serde_json::from_value(config).map_err(|_| profile_invalid())?;
                if value.name.trim().is_empty()
                    || value.name.len() > 100
                    || !(1..=600).contains(&value.timeout_seconds)
                    || matches!(
                        &value.transport,
                        crate::mcp::clients::McpClientTransport::Stdio
                    ) && value.command.trim().is_empty()
                    || !matches!(
                        &value.transport,
                        crate::mcp::clients::McpClientTransport::Stdio
                    ) && value.url.is_empty()
                {
                    return Err(profile_invalid());
                }
                if !matches!(
                    &value.transport,
                    crate::mcp::clients::McpClientTransport::Stdio
                ) {
                    crate::providers::endpoint(&value.url, "").map_err(|_| profile_invalid())?;
                }
                document.body["credential_revision"] = serde_json::Value::Null;
                document.body["credential_names"] = serde_json::json!([]);
                document.body["tools"] = serde_json::json!([]);
                document.body["discovered_at"] = serde_json::Value::Null;
            }
            "media_server_connections" => {
                let config = config_body(&mut document.body)?;
                let value: crate::media_server::connections::MediaServerConfig =
                    serde_json::from_value(config).map_err(|_| profile_invalid())?;
                if value.name.trim().is_empty()
                    || value.name.len() > 100
                    || !matches!(
                        value.kind.as_str(),
                        "jellyfin"
                            | "emby"
                            | "plex"
                            | "kodi"
                            | "navidrome"
                            | "vyo"
                            | "trimemedia"
                            | "zspace"
                            | "ugreen"
                            | "ugreen_internal"
                    )
                    || !(1..=10080).contains(&value.sync_interval_minutes)
                {
                    return Err(profile_invalid());
                }
                crate::providers::endpoint(&value.url, "").map_err(|_| profile_invalid())?;
                crate::media_server::refresh::validate_scan_paths(
                    value.scan_paths.as_deref().unwrap_or_default(),
                )
                .map_err(|_| profile_invalid())?;
                document.body["credential_revision"] = serde_json::Value::Null;
            }
            _ => return Err(profile_invalid()),
        }
    }
    Ok(settings)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct BackupPolicy {
    pub enabled: bool,
    pub on_upgrade: bool,
    pub cron: String,
    pub retention_days: u32,
    pub max_count: u32,
    /// Optional absolute directory for snapshots. An empty value uses the
    /// profile's managed `backups` directory.
    #[serde(default)]
    pub directory: Option<String>,
}
impl Default for BackupPolicy {
    fn default() -> Self {
        Self {
            enabled: false,
            on_upgrade: true,
            cron: "0 3 * * *".into(),
            retention_days: 30,
            max_count: 30,
            directory: None,
        }
    }
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum BackupTrigger {
    Manual,
    Scheduled,
    Upgrade,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct DatabaseBackup {
    pub name: String,
    pub created_at: String,
    #[ts(type = "number")]
    pub size: u64,
    pub trigger: BackupTrigger,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct BackupVerification {
    pub valid: bool,
    pub method: String,
    pub schema_version: Option<u32>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct BackupOutcome {
    pub artifact: DatabaseBackup,
    pub pruned: u32,
    pub retention_error: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct BackupState {
    pub policy: BackupPolicy,
    pub revision: String,
    pub directory: String,
    pub next_run: Option<String>,
    pub last_job: Option<Job>,
    pub last_result: Option<BackupOutcome>,
    pub error_code: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct BackupPage {
    pub items: Vec<DatabaseBackup>,
    pub page: u32,
    pub total: u32,
}
#[derive(Clone, Default, Serialize, Deserialize)]
struct Config {
    policy: BackupPolicy,
    revision: String,
}
#[derive(Clone, Default, Serialize, Deserialize)]
struct Runtime {
    next_run: Option<String>,
    job_id: Option<String>,
    last_result: Option<BackupOutcome>,
    error_code: Option<String>,
}
fn error(code: &str) -> AppError {
    AppError::new(code,"Review the database backup policy and managed files. The active database, credentials and media files have not been replaced.")
}
fn next(policy: &BackupPolicy, at: DateTime<Utc>) -> Result<Option<String>> {
    if policy.cron.trim().is_empty() {
        return Ok(None);
    }
    let result = crate::workflows::next_run(
        &crate::models::WorkflowTrigger::Cron {
            expression: policy.cron.clone(),
        },
        at,
    )
    .map_err(|_| error("backup_policy"))?;
    Ok(if policy.enabled { result } else { None })
}
fn validate(policy: &mut BackupPolicy) -> Result<()> {
    policy.cron = policy.cron.trim().into();
    policy.directory = policy
        .directory
        .take()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty());
    if policy
        .directory
        .as_deref()
        .is_some_and(|value| !std::path::Path::new(value).is_absolute())
    {
        return Err(error("backup_directory"));
    }
    if policy.retention_days > 36500 || policy.max_count > 10000 {
        return Err(error("backup_policy"));
    }
    next(policy, Utc::now())?;
    Ok(())
}
impl Engine {
    pub fn database_backup_state(&self) -> Result<BackupState> {
        // Keep runtime, job and the idle observation in one read snapshot. A
        // worker commits its result before releasing the gate, under this same
        // connection lock; it cannot finish between reading "running" and the
        // gate check and cause a successful job to appear interrupted.
        let (config, runtime, mut last_job) = self.db.write_once(|tx| {
            let config = tx
                .get::<Config>("database_backup", "config")?
                .unwrap_or_default();
            let runtime = tx
                .get::<Runtime>("database_backup", "runtime")?
                .unwrap_or_default();
            let last_job = runtime
                .job_id
                .as_deref()
                .map(|id| tx.get::<Job>("jobs", id))
                .transpose()?
                .flatten();
            Ok((config, runtime, last_job))
        })?;
        if self.backup_gate.available_permits() > 0 {
            if let Some(job) = last_job.as_mut().filter(|j| j.state == "running") {
                job.state = "interrupted".into();
            }
        }
        let error_code = if last_job.as_ref().is_some_and(|j| j.state == "interrupted") {
            Some("backup_interrupted".into())
        } else {
            runtime.error_code
        };
        let directory = config
            .policy
            .directory
            .as_deref()
            .filter(|value| !value.trim().is_empty())
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| self.root.join("backups"));
        Ok(BackupState {
            policy: config.policy,
            revision: config.revision,
            directory: directory.to_string_lossy().into_owned(),
            next_run: runtime.next_run,
            last_job,
            last_result: runtime.last_result,
            error_code,
        })
    }
    pub fn save_database_backup_policy(
        &self,
        mut policy: BackupPolicy,
        revision: &str,
    ) -> Result<BackupState> {
        validate(&mut policy)?;
        if policy.directory.is_some() {
            storage::directory(&self.root, policy.directory.as_deref())?;
        }
        let _permit = self.backup_gate.try_acquire().map_err(|_| error("busy"))?;
        let old = self
            .db
            .get::<Config>("database_backup", "config")?
            .unwrap_or_default();
        if old.revision != revision {
            return Err(error("backup_conflict"));
        }
        let mut runtime = self
            .db
            .get::<Runtime>("database_backup", "runtime")?
            .unwrap_or_default();
        runtime.next_run = next(&policy, Utc::now())?;
        self.db.write_once(|tx| {
            write_document(
                tx,
                "database_backup",
                "config",
                &Config {
                    policy,
                    revision: id(),
                },
            )?;
            write_document(tx, "database_backup", "runtime", &runtime)?;
            Ok(())
        })?;
        self.emit("backups", "Database backup policy saved");
        self.database_backup_state()
    }
    pub async fn database_backups(self: &Arc<Self>, page: u32) -> Result<BackupPage> {
        if !(1..=500).contains(&page) {
            return Err(error("validation"));
        }
        let items = self.database_backup_artifacts().await?;
        let total = items.len() as u32;
        Ok(BackupPage {
            items: items
                .into_iter()
                .skip(((page - 1) * 20) as usize)
                .take(20)
                .collect(),
            page,
            total,
        })
    }

    pub(crate) async fn database_backup_artifacts(&self) -> Result<Vec<DatabaseBackup>> {
        let root = self.root.clone();
        let custom = self
            .db
            .get::<Config>("database_backup", "config")?
            .unwrap_or_default()
            .policy
            .directory;
        tokio::task::spawn_blocking(move || storage::list_at(&root, custom.as_deref()))
            .await
            .map_err(|_| error("backup_failed"))?
    }
    pub async fn verify_database_backup(
        self: &Arc<Self>,
        name: &str,
    ) -> Result<BackupVerification> {
        storage::parse_name(name)?;
        let permit = self
            .backup_gate
            .clone()
            .try_acquire_owned()
            .map_err(|_| error("busy"))?;
        let root = self.root.clone();
        let custom = self
            .db
            .get::<Config>("database_backup", "config")?
            .unwrap_or_default()
            .policy
            .directory;
        let name = name.to_owned();
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            storage::verify_at(
                &root,
                custom.as_deref(),
                &name,
                Arc::new(AtomicBool::new(false)),
            )
        })
        .await
        .map_err(|_| error("backup_failed"))?
    }
    pub async fn delete_database_backup(
        self: &Arc<Self>,
        name: &str,
        confirmed: bool,
    ) -> Result<()> {
        storage::parse_name(name)?;
        if !confirmed {
            return Err(error("backup_confirmation"));
        }
        let permit = self
            .backup_gate
            .clone()
            .try_acquire_owned()
            .map_err(|_| error("busy"))?;
        let root = self.root.clone();
        let custom = self
            .db
            .get::<Config>("database_backup", "config")?
            .unwrap_or_default()
            .policy
            .directory;
        let name = name.to_owned();
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            storage::delete_at(&root, custom.as_deref(), &name)
        })
        .await
        .map_err(|_| error("backup_failed"))??;
        self.emit("backups", "Database backup removed");
        Ok(())
    }
    pub fn start_database_backup(self: &Arc<Self>) -> Result<Job> {
        self.start_backup(None)?
            .map(|(job, _)| job)
            .ok_or_else(|| error("backup_failed"))
    }

    pub(crate) async fn create_database_backup(self: &Arc<Self>) -> Result<DatabaseBackup> {
        let (_, worker) = self
            .start_backup(None)?
            .ok_or_else(|| error("backup_failed"))?;
        worker
            .await
            .map_err(|_| error("backup_failed"))?
            .map(|outcome| outcome.artifact)
    }
    pub fn schedule_database_backup(self: &Arc<Self>, at: DateTime<Utc>) -> Result<Option<Job>> {
        self.start_backup(Some(at))
            .map(|value| value.map(|(job, _)| job))
    }
    fn start_backup(
        self: &Arc<Self>,
        scheduled: Option<DateTime<Utc>>,
    ) -> Result<Option<(Job, tokio::task::JoinHandle<Result<BackupOutcome>>)>> {
        let permit = self
            .backup_gate
            .clone()
            .try_acquire_owned()
            .map_err(|_| error("busy"))?;
        let config = self
            .db
            .get::<Config>("database_backup", "config")?
            .unwrap_or_default();
        let mut runtime = self
            .db
            .get::<Runtime>("database_backup", "runtime")?
            .unwrap_or_default();
        let at = scheduled.unwrap_or_else(Utc::now);
        if scheduled.is_some() {
            if !config.policy.enabled || config.policy.cron.is_empty() {
                return Ok(None);
            }
            match runtime
                .next_run
                .as_deref()
                .and_then(|v| DateTime::parse_from_rfc3339(v).ok())
            {
                Some(due) if due <= at => runtime.next_run = next(&config.policy, at)?,
                None => {
                    runtime.next_run = next(&config.policy, at)?;
                    self.db.put("database_backup", "runtime", &runtime)?;
                    return Ok(None);
                }
                _ => return Ok(None),
            }
        }
        let job = Job {
            id: id(),
            kind: "database_backup".into(),
            title: "Database backup".into(),
            state: "running".into(),
            detail: String::new(),
            localized_detail: None,
            created_at: now(),
            subscription_search: None,
        };
        runtime.job_id = Some(job.id.clone());
        runtime.error_code = None;
        let cancelled = Arc::new(AtomicBool::new(false));
        lock(&self.cancellations)?.insert(job.id.clone(), cancelled.clone());
        let commit = self.db.write_once(|tx| {
            write_document(tx, "jobs", &job.id, &job)?;
            write_document(tx, "database_backup", "runtime", &runtime)?;
            Ok(())
        });
        if let Err(e) = commit {
            lock(&self.cancellations)?.remove(&job.id);
            return Err(e);
        }
        let engine = self.clone();
        let running = job.clone();
        let worker = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let result = storage::create_at(
                &engine.db,
                &engine.root,
                config.policy.directory.as_deref(),
                &config.policy,
                if scheduled.is_some() {
                    BackupTrigger::Scheduled
                } else {
                    BackupTrigger::Manual
                },
                at,
                cancelled,
            );
            let finish = (|| -> Result<()> {
                let mut latest = engine
                    .db
                    .get::<Runtime>("database_backup", "runtime")?
                    .unwrap_or_default();
                match &result {
                    Ok(value) => {
                        latest.last_result = Some(value.clone());
                        latest.error_code = value.retention_error.clone();
                    }
                    Err(e) => latest.error_code = Some(e.code.clone()),
                }
                let mut completed = running.clone();
                completed.state = match &result {
                    Ok(_) => "completed",
                    Err(e) if e.code == "cancelled" => "cancelled",
                    Err(_) => "failed",
                }
                .into();
                completed.localized_detail = Some(match &result {
                    Ok(_) => crate::models::LocalizedMessage::Completed,
                    Err(e) => crate::models::LocalizedMessage::Error {
                        code: e.code.clone(),
                        message: e.message.clone(),
                    },
                });
                engine.db.write_once(|tx| {
                    write_document(tx, "jobs", &completed.id, &completed)?;
                    write_document(tx, "database_backup", "runtime", &latest)?;
                    Ok(())
                })?;
                Ok(())
            })();
            if let Err(e) = finish {
                tracing::warn!(code=%e.code,"Database backup checkpoint failed; inspect managed artifacts");
            }
            if let Ok(mut flags) = lock(&engine.cancellations) {
                flags.remove(&running.id);
            }
            engine.emit("backups", "Database backup finished");
            engine.emit("jobs", "Database backup finished");
            result
        });
        self.emit("jobs", "Database backup started");
        Ok(Some((job, worker)))
    }
}

impl Engine {
    /// Export user-facing, non-secret profile state. Credentials, jobs, media
    /// files and plugin private data are intentionally excluded.
    pub fn export_profile(&self) -> Result<String> {
        let mut documents = Vec::new();
        for collection in PORTABLE_COLLECTIONS {
            let mut values = self.db.list::<serde_json::Value>(collection)?;
            // Prefer stable collection/id ordering for exports.
            let ids = {
                // Re-list ids via another get path: values alone lose ids.
                let space = self.db.spaces().for_collection(collection);
                let prefix = crate::db::keys::doc_prefix(collection);
                let mut pairs = Vec::new();
                for item in self.db.read_tx().prefix(space, &prefix) {
                    let (key, value) = item
                        .into_inner()
                        .map_err(|e| AppError::new("database", e.to_string()))?;
                    let key = std::str::from_utf8(&key)
                        .map_err(|e| AppError::new("database", e.to_string()))?;
                    let id = key
                        .strip_prefix(&prefix)
                        .ok_or_else(|| AppError::new("database", "Invalid document key"))?;
                    pairs.push((
                        id.to_string(),
                        serde_json::from_slice::<serde_json::Value>(&value)?,
                    ));
                }
                pairs.sort_by(|a, b| a.0.cmp(&b.0));
                pairs
            };
            let _ = &mut values;
            for (id, body) in ids {
                documents.push(ProfileDocument {
                    collection: (*collection).into(),
                    id,
                    body,
                });
            }
        }
        if documents.len() > MAX_PROFILE_DOCUMENTS {
            return Err(profile_invalid());
        }
        let mut export = ProfileExport {
            version: PROFILE_EXPORT_VERSION,
            schema_version: crate::db::CURRENT_SCHEMA_VERSION,
            exported_at: Utc::now().to_rfc3339(),
            documents,
        };
        normalize_profile_documents(&mut export)?;
        let payload = serde_json::to_string_pretty(&export)?;
        if payload.len() > MAX_PROFILE_EXPORT_BYTES {
            return Err(profile_invalid());
        }
        Ok(payload)
    }

    pub fn preview_profile_import(&self, payload: &str) -> Result<ProfileImportPreview> {
        let mut export = parse_profile(payload)?;
        normalize_profile_documents(&mut export)?;
        let revision = review_revision(&self.db, &export)?;
        let mut entries = Vec::with_capacity(export.documents.len());
        let mut new_count = 0;
        let mut replace_count = 0;
        for document in export.documents {
            let exists = self
                .db
                .get::<serde_json::Value>(&document.collection, &document.id)?
                .is_some();
            if exists {
                replace_count += 1;
            } else {
                new_count += 1;
            }
            entries.push(document);
        }
        Ok(ProfileImportPreview {
            entries,
            new_count,
            replace_count,
            revision,
        })
    }

    pub fn import_profile(
        &self,
        payload: &str,
        revision: &str,
        confirmed: bool,
    ) -> Result<ProfileImportResult> {
        if !confirmed {
            return Err(AppError::new(
                "profile_confirmation",
                "Review the profile import and explicitly confirm replacement before applying it.",
            ));
        }
        let mut export = parse_profile(payload)?;
        let imported_settings = normalize_profile_documents(&mut export)?;
        let _permit = self.backup_gate.try_acquire().map_err(|_| error("busy"))?;
        if review_revision(&self.db, &export)? != revision {
            return Err(AppError::new(
                "profile_changed",
                "Profile settings changed after this import review. Review the updated import before applying it.",
            ));
        }
        let (imported, replaced) = self.db.write_once(|tx| {
            let mut imported = 0u32;
            let mut replaced = 0u32;
            for document in &export.documents {
                let existed = tx.get_raw(&document.collection, &document.id)?.is_some();
                tx.put(&document.collection, &document.id, &document.body)?;
                if existed {
                    replaced += 1;
                } else {
                    imported += 1;
                }
            }
            Ok((imported, replaced))
        })?;
        if let Some(settings) = imported_settings {
            if let Err(error) = self.apply_imported_settings(&settings) {
                tracing::warn!(code = %error.code, "Profile import committed, but settings runtime refresh failed");
            }
        }
        self.emit("backups", "Profile imported");
        self.emit("refresh", "Profile imported");
        Ok(ProfileImportResult {
            imported,
            replaced,
            total: imported + replaced,
        })
    }
}
