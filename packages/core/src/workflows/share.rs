//! Versioned, portable workflow definitions.
//!
//! A workflow share contains only the graph a recipient can safely recreate.
//! Installation IDs, revisions, runtime state, local routing and opaque
//! plugin parameters are deliberately excluded. Imports are reviewed before
//! publication and are inserted paused in one transaction.
use super::{normalized, validate_graph};
use crate::{
    db::write_document,
    metadata::bounded_bytes,
    models::{
        Workflow, WorkflowAction, WorkflowDownloadPolicy, WorkflowNode, WorkflowResourceFilter,
        WorkflowResourceSearch, WorkflowRssRequest, WorkflowSubscriptionPolicy,
    },
    providers::checked,
    service::id,
    AppError, Engine, Result,
};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use ts_rs::TS;

const SHARE_VERSION: u32 = 1;
const MAX_SHARE_BYTES: usize = 4 * 1024 * 1024;
const MAX_WORKFLOWS: usize = 100;

fn invalid() -> AppError {
    AppError::new(
        "workflow_share",
        "Choose a version 1 MoviePilot Desktop workflow share with at most 100 valid workflows and 4 MiB of text.",
    )
}

/// Portable workflow envelope. The format is intentionally independent of
/// Fjall documents so it can be shared between profiles and releases.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct WorkflowShare {
    pub version: u32,
    pub workflows: Vec<SharedWorkflow>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct CommunityWorkflow {
    pub id: u32,
    pub title: String,
    pub comment: String,
    pub author: String,
    pub uses: u32,
    pub payload: Option<String>,
    #[serde(default)]
    pub owned: bool,
}

impl Engine {
    pub(crate) fn legacy_workflow_definition(
        &self,
        payload: serde_json::Value,
    ) -> Result<Workflow> {
        let mut workflow =
            super::upstream::decode_definition(payload.clone(), true)?.into_workflow(true)?;
        super::upstream::bind_scan_folders(self, &payload, &mut workflow)?;
        super::upstream::bind_rss_feeds(self, &payload, &mut workflow)?;
        super::upstream::bind_notification_channels(self, &payload, &mut workflow)?;
        super::upstream::bind_download_destinations(self, &payload, &mut workflow)?;
        super::upstream::bind_resource_rule_groups(self, &payload, &mut workflow)?;
        super::upstream::bind_resource_sites(self, &payload, &mut workflow)?;
        Ok(workflow)
    }

    pub(crate) fn legacy_workflow_projection(
        &self,
        workflow: Workflow,
    ) -> Result<serde_json::Value> {
        let mut definition = super::upstream::encode(&shared_workflow(workflow.clone()))?;
        super::upstream::project_scan_folders(self, &workflow, &mut definition)?;
        super::upstream::project_rss_feeds(&workflow, &mut definition)?;
        super::upstream::project_notification_channels(self, &workflow, &mut definition)?;
        super::upstream::project_download_destinations(self, &workflow, &mut definition)?;
        super::upstream::project_resource_rule_groups(self, &workflow, &mut definition)?;
        Ok(definition)
    }

    pub async fn publish_community_workflow(
        &self,
        id: &str,
        revision: u32,
        title: &str,
        comment: &str,
        author: &str,
    ) -> Result<()> {
        let (title, comment, author) = (title.trim(), comment.trim(), author.trim());
        if title.is_empty()
            || title.chars().count() > 200
            || author.is_empty()
            || author.chars().count() > 100
            || comment.chars().count() > 1000
        {
            return Err(AppError::new(
                "validation",
                "Enter a public title and display name, with an optional comment.",
            ));
        }
        let workflow = self
            .db
            .get::<Workflow>("workflows", id)?
            .filter(|entry| entry.revision == revision)
            .ok_or_else(|| {
                AppError::new(
                    "workflow_changed",
                    "Reload the workflow before publishing it.",
                )
            })?;
        if !matches!(
            workflow.trigger,
            crate::models::WorkflowTrigger::Manual | crate::models::WorkflowTrigger::Cron { .. }
        ) {
            return Err(AppError::new(
                "workflow_upstream_share",
                "Publish a manual or scheduled workflow.",
            ));
        }
        let mut body = super::upstream::encode(&shared_workflow(workflow))?;
        let uid = self.community_publisher()?;
        body["share_uid"] = serde_json::json!(uid);
        body["share_title"] = serde_json::json!(title);
        body["share_comment"] = serde_json::json!(comment);
        body["share_user"] = serde_json::json!(author);
        let response = self
            .http
            .post("https://movie-pilot.org/workflow/share")
            .header("User-Agent", "MoviePilot Desktop")
            .header("X-MoviePilot-User-Uid", &uid)
            .timeout(std::time::Duration::from_secs(10))
            .json(&body)
            .send()
            .await?;
        checked(response).await?;
        Ok(())
    }

    pub async fn withdraw_community_workflow(&self, id: u32) -> Result<()> {
        let uid = self
            .db
            .get::<String>("community", "publisher")?
            .filter(|_| id != 0)
            .ok_or_else(|| {
                AppError::new("validation", "Choose a workflow published by this profile.")
            })?;
        let response = self
            .http
            .delete(crate::subscriptions::community::community_item_url(
                "workflow/share",
                id,
            )?)
            .header("User-Agent", "MoviePilot Desktop")
            .header("X-MoviePilot-User-Uid", &uid)
            .query(&[("share_uid", &uid)])
            .timeout(std::time::Duration::from_secs(5))
            .send()
            .await?;
        checked(response).await?;
        Ok(())
    }

    pub async fn community_workflows(
        &self,
        query: &str,
        page: u32,
    ) -> Result<Vec<CommunityWorkflow>> {
        self.community_workflow_page(query, page, 30).await
    }

    pub(crate) async fn community_workflow_page(
        &self,
        query: &str,
        page: u32,
        count: u32,
    ) -> Result<Vec<CommunityWorkflow>> {
        if query.chars().count() > 100 || !(1..=500).contains(&page) {
            return Err(AppError::new(
                "validation",
                "Enter a search up to 100 characters and a page from 1 to 500.",
            ));
        }
        let response = self
            .http
            .get("https://movie-pilot.org/workflow/shares")
            .header("User-Agent", "MoviePilot Desktop")
            .timeout(std::time::Duration::from_secs(15))
            .query(&[
                ("name", query.trim()),
                ("page", &page.to_string()),
                ("count", &count.to_string()),
            ])
            .send()
            .await?;
        let bytes = bounded_bytes(checked(response).await?, MAX_SHARE_BYTES).await?;
        let rows: Vec<serde_json::Value> = serde_json::from_slice(&bytes)?;
        let publisher = self.db.get::<String>("community", "publisher")?;
        Ok(rows
            .into_iter()
            .take(count as usize)
            .filter_map(|row| {
                let id = u32::try_from(row["id"].as_u64()?).ok()?;
                let name = row["name"].as_str()?;
                let title = row["share_title"]
                    .as_str()
                    .filter(|title| !title.is_empty())
                    .unwrap_or(name);
                let payload = serde_json::json!({
                    "name": name,
                    "timer": row["timer"],
                    "trigger_type": row["trigger_type"],
                    "event_type": row["event_type"],
                    "event_conditions": row["event_conditions"],
                    "actions": row["actions"],
                    "flows": row["flows"],
                });
                let payload = super::upstream::decode(payload.clone())
                    .ok()
                    .and_then(|definition| definition.into_workflow(true).ok())
                    .map(|_| payload.to_string());
                Some(CommunityWorkflow {
                    id,
                    title: title.chars().take(200).collect(),
                    comment: row["share_comment"]
                        .as_str()
                        .unwrap_or_default()
                        .chars()
                        .take(1000)
                        .collect(),
                    author: row["share_user"]
                        .as_str()
                        .unwrap_or_default()
                        .chars()
                        .take(100)
                        .collect(),
                    uses: row["count"]
                        .as_u64()
                        .and_then(|count| count.try_into().ok())
                        .unwrap_or_default(),
                    payload,
                    owned: publisher
                        .as_deref()
                        .is_some_and(|uid| row["share_uid"].as_str() == Some(uid)),
                })
            })
            .collect())
    }
}

/// A workflow graph without installation identity, revision, enabled state or
/// runtime history. Imported workflows always start paused and receive a new
/// local ID.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct SharedWorkflow {
    pub name: String,
    pub trigger: crate::models::WorkflowTrigger,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub max_workers: Option<u32>,
    pub nodes: Vec<WorkflowNode>,
    pub edges: Vec<crate::models::WorkflowEdge>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct WorkflowImportEntry {
    pub workflow: Workflow,
    pub duplicate: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct WorkflowImportPreview {
    pub entries: Vec<WorkflowImportEntry>,
    pub new_count: u32,
    pub duplicate_count: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct WorkflowImportResult {
    pub imported: u32,
    pub skipped: u32,
    pub total: u32,
}

fn identity(name: &str) -> String {
    name.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn portable_search(mut request: WorkflowResourceSearch) -> WorkflowResourceSearch {
    // Site IDs belong to the source profile. An imported workflow follows the
    // destination's enabled sources instead of silently targeting another
    // installation's tracker accounts.
    request.site_ids = None;
    request
}

fn portable_filter(mut filter: WorkflowResourceFilter) -> WorkflowResourceFilter {
    // Rule-group IDs are profile-local. Built-in text, quality and size rules
    // remain portable and can be reviewed in the destination profile.
    filter.rule_groups.clear();
    filter
}

fn portable_download_policy(mut policy: WorkflowDownloadPolicy) -> WorkflowDownloadPolicy {
    policy.downloader_id = None;
    policy.category_id = None;
    policy.download_directory = None;
    policy.rule_groups.clear();
    policy
}

fn portable_subscription_policy(
    mut policy: WorkflowSubscriptionPolicy,
) -> WorkflowSubscriptionPolicy {
    policy.downloader_id = None;
    policy.category_id = None;
    policy.download_directory = None;
    policy.quality.rule_groups.clear();
    policy.source_policy.site_ids = None;
    policy.source_policy.rss_feed_ids = None;
    policy
}

fn portable_action(action: &WorkflowAction) -> WorkflowAction {
    match action {
        WorkflowAction::OrganizeDownloads { .. } => {
            WorkflowAction::OrganizeDownloads { task_ids: vec![] }
        }
        WorkflowAction::FetchDownloads { wait_seconds, .. } => WorkflowAction::FetchDownloads {
            task_ids: vec![],
            wait_seconds: *wait_seconds,
        },
        WorkflowAction::AwaitDownloads { wait_seconds, .. } => WorkflowAction::AwaitDownloads {
            task_ids: vec![],
            wait_seconds: *wait_seconds,
        },
        WorkflowAction::OrganizeIntake { .. } => WorkflowAction::OrganizeIntake { entries: vec![] },
        WorkflowAction::TransferStorage { .. } => WorkflowAction::TransferStorage {
            review: None,
            reviews: None,
        },
        WorkflowAction::ScanStorage { .. } => WorkflowAction::ScanStorage { request: None },
        WorkflowAction::ScanStorageChanges { .. } => {
            WorkflowAction::ScanStorageChanges { request: None }
        }
        WorkflowAction::OrganizeStorage { .. } => WorkflowAction::OrganizeStorage {
            files: vec![],
            target: None,
        },
        WorkflowAction::RecognizeStorage { .. } => {
            WorkflowAction::RecognizeStorage { files: vec![] }
        }
        WorkflowAction::PreviewStorageOrganization { .. } => {
            WorkflowAction::PreviewStorageOrganization {
                files: vec![],
                target: None,
            }
        }
        WorkflowAction::ScrapeWebdav { artwork, .. } => WorkflowAction::ScrapeWebdav {
            files: vec![],
            artwork: *artwork,
        },
        WorkflowAction::NotifyWorkflowResult { .. } => WorkflowAction::NotifyWorkflowResult {
            channel_ids: vec![],
        },
        WorkflowAction::FetchRss {
            max_items,
            match_media,
            request,
            ..
        } => WorkflowAction::FetchRss {
            feed_id: String::new(),
            max_items: *max_items,
            match_media: *match_media,
            request: WorkflowRssRequest {
                referer: None,
                ..request.clone()
            },
        },
        WorkflowAction::ScrapeLibraryFiles { .. } => WorkflowAction::ScrapeLibraryFiles {
            batch_id: String::new(),
            item_ids: vec![],
        },
        WorkflowAction::SearchResources { request } => WorkflowAction::SearchResources {
            request: portable_search(request.clone()),
        },
        WorkflowAction::FilterResources { resources, filter } => WorkflowAction::FilterResources {
            resources: resources.clone(),
            filter: portable_filter(filter.clone()),
        },
        WorkflowAction::DownloadResources { resources, policy } => {
            WorkflowAction::DownloadResources {
                resources: resources.clone(),
                policy: portable_download_policy(policy.clone()),
            }
        }
        WorkflowAction::AddSubscriptions { medias, policy } => WorkflowAction::AddSubscriptions {
            medias: medias.clone(),
            policy: portable_subscription_policy(policy.clone()),
        },
        // Plugin parameter schemas are opaque to the host. Preserve the
        // capability routing but never export arbitrary values that could be
        // credentials; the recipient can fill them in after import.
        WorkflowAction::InvokePlugin {
            plugin_id, method, ..
        } => WorkflowAction::InvokePlugin {
            plugin_id: plugin_id.clone(),
            method: method.clone(),
            params: serde_json::json!({}),
        },
        other => other.clone(),
    }
}

fn portable_output_references(nodes: &[WorkflowNode]) -> HashSet<(&'static str, String)> {
    nodes
        .iter()
        .filter(|node| super::valid_id(&node.id))
        .flat_map(|node| {
            let field = match &node.action {
                WorkflowAction::FetchDownloads { .. } => Some("task_ids"),
                WorkflowAction::ScanStorageChanges { .. } => Some("files"),
                action => super::upstream::list_output(action),
            };
            let destination = matches!(node.action, WorkflowAction::OrganizeStorage { .. })
                .then_some("destinations");
            [field, destination]
                .into_iter()
                .flatten()
                .flat_map(move |output| {
                    let input = if output == "destinations" {
                        "files"
                    } else {
                        output
                    };
                    let id = &node.id;
                    [
                        (input, format!("outputs[\"{id}\"].{output}")),
                        (input, format!("outputs['{id}'].{output}")),
                    ]
                })
        })
        .collect()
}

fn shared_workflow(value: Workflow) -> SharedWorkflow {
    let output_references = portable_output_references(&value.nodes);
    SharedWorkflow {
        name: value.name,
        max_workers: value.max_workers,
        trigger: match value.trigger {
            crate::models::WorkflowTrigger::Webhook { .. } => {
                crate::models::WorkflowTrigger::Manual
            }
            other => other,
        },
        nodes: value
            .nodes
            .into_iter()
            .map(|mut node| {
                node.action = portable_action(&node.action);
                let fields = match node.action {
                    WorkflowAction::SearchResources { .. }
                    | WorkflowAction::AddSubscriptions { .. } => Some("medias"),
                    WorkflowAction::FilterResources { .. }
                    | WorkflowAction::DownloadResources { .. } => Some("resources"),
                    WorkflowAction::AwaitDownloads { .. }
                    | WorkflowAction::OrganizeDownloads { .. } => Some("task_ids"),
                    WorkflowAction::ScrapeWebdav { .. }
                    | WorkflowAction::OrganizeStorage { .. } => Some("files"),
                    _ => None,
                };
                if let Some(field) = fields {
                    let scrape = matches!(node.action, WorkflowAction::ScrapeWebdav { .. });
                    node.inputs.retain(|key, expression| {
                        key == field
                            && (output_references.contains(&(field, expression.clone()))
                                || (scrape && expression == "merged.scrape_files"))
                    });
                }
                if matches!(
                    &node.action,
                    WorkflowAction::OrganizeIntake { .. }
                        | WorkflowAction::TransferStorage { .. }
                        | WorkflowAction::ScanStorage { .. }
                        | WorkflowAction::ScanStorageChanges { .. }
                        | WorkflowAction::RecognizeStorage { .. }
                        | WorkflowAction::PreviewStorageOrganization { .. }
                        | WorkflowAction::FetchRss { .. }
                        | WorkflowAction::NotifyWorkflowResult { .. }
                        | WorkflowAction::ScrapeLibraryFiles { .. }
                        | WorkflowAction::InvokePlugin { .. }
                ) {
                    // Input expressions can contain literal credentials,
                    // profile IDs or local paths; these fields are opaque to
                    // the host and must not cross profiles.
                    node.inputs.clear();
                }
                node
            })
            .collect(),
        edges: value.edges,
    }
}

impl From<Workflow> for SharedWorkflow {
    fn from(value: Workflow) -> Self {
        shared_workflow(value)
    }
}

impl SharedWorkflow {
    fn into_workflow(self, upstream: bool) -> Result<Workflow> {
        let workflow = Workflow {
            id: String::new(),
            name: self.name,
            max_workers: self.max_workers,
            steps: Vec::new(),
            enabled: false,
            nodes: self.nodes,
            edges: self.edges,
            trigger: match self.trigger {
                crate::models::WorkflowTrigger::Webhook { .. } => {
                    crate::models::WorkflowTrigger::Manual
                }
                other => other,
            },
            revision: 0,
        };
        let mut workflow = normalized(workflow)?;
        for node in &mut workflow.nodes {
            node.action = portable_action(&node.action);
            if matches!(
                node.action,
                WorkflowAction::OrganizeIntake { .. }
                    | WorkflowAction::TransferStorage { .. }
                    | WorkflowAction::ScanStorage { .. }
                    | WorkflowAction::ScanStorageChanges { .. }
                    | WorkflowAction::RecognizeStorage { .. }
                    | WorkflowAction::PreviewStorageOrganization { .. }
                    | WorkflowAction::FetchRss { .. }
                    | WorkflowAction::NotifyWorkflowResult { .. }
                    | WorkflowAction::ScrapeLibraryFiles { .. }
            ) {
                node.inputs.clear();
            }
        }
        if !upstream {
            let output_references = portable_output_references(&workflow.nodes);
            for node in &mut workflow.nodes {
                if matches!(
                    node.action,
                    WorkflowAction::ScrapeWebdav { .. } | WorkflowAction::OrganizeStorage { .. }
                ) {
                    let scrape = matches!(node.action, WorkflowAction::ScrapeWebdav { .. });
                    node.inputs.retain(|field, input| {
                        field == "files"
                            && (output_references.contains(&("files", input.clone()))
                                || (scrape && input == "merged.scrape_files"))
                    });
                }
            }
        }
        validate_graph(&workflow)?;
        Ok(workflow)
    }
}

fn parse(engine: &Engine, payload: &str) -> Result<Vec<Workflow>> {
    if payload.len() > MAX_SHARE_BYTES {
        return Err(invalid());
    }
    let value: serde_json::Value = serde_json::from_str(payload).map_err(|_| invalid())?;
    if value.get("actions").is_some() && value.get("flows").is_some() {
        return Ok(vec![engine.legacy_workflow_definition(value)?]);
    }
    let share: WorkflowShare = serde_json::from_str(payload).map_err(|_| invalid())?;
    if share.version != SHARE_VERSION || share.workflows.len() > MAX_WORKFLOWS {
        return Err(invalid());
    }
    share
        .workflows
        .into_iter()
        .map(|workflow| workflow.into_workflow(false))
        .collect()
}

impl Engine {
    pub fn export_workflows(&self) -> Result<String> {
        let workflows = self
            .workflows()?
            .into_iter()
            .map(shared_workflow)
            .collect::<Vec<_>>();
        if workflows.len() > MAX_WORKFLOWS {
            return Err(invalid());
        }
        let payload = serde_json::to_string_pretty(&WorkflowShare {
            version: SHARE_VERSION,
            workflows,
        })?;
        if payload.len() > MAX_SHARE_BYTES {
            return Err(invalid());
        }
        Ok(payload)
    }

    pub fn preview_workflow_import(&self, payload: &str) -> Result<WorkflowImportPreview> {
        let candidates = parse(self, payload)?;
        let mut seen = self
            .workflows()?
            .iter()
            .map(|workflow| identity(&workflow.name))
            .collect::<HashSet<_>>();
        let mut new_count = 0;
        let mut duplicate_count = 0;
        let entries = candidates
            .into_iter()
            .map(|workflow| {
                let duplicate = !seen.insert(identity(&workflow.name));
                if duplicate {
                    duplicate_count += 1;
                } else {
                    new_count += 1;
                }
                WorkflowImportEntry {
                    workflow,
                    duplicate,
                }
            })
            .collect();
        Ok(WorkflowImportPreview {
            entries,
            new_count,
            duplicate_count,
        })
    }

    pub fn import_workflow_share(&self, payload: &str) -> Result<WorkflowImportResult> {
        let candidates = parse(self, payload)?;
        let _gate = crate::service::lock(&self.workflow_gate)?;
        let result = self.db.write_once(|tx| {
            let mut seen = tx
                .list::<Workflow>("workflows")?
                .into_iter()
                .map(|workflow| identity(&workflow.name))
                .collect::<HashSet<_>>();
            let cursor = crate::db::max_sequence(tx)? as u32;
            let mut imported = 0;
            let mut skipped = 0;
            for mut workflow in candidates {
                if !seen.insert(identity(&workflow.name)) {
                    skipped += 1;
                    continue;
                }
                workflow.id = id();
                workflow.revision = 1;
                workflow.enabled = false;
                if tx.get_raw("workflows", &workflow.id)?.is_some() {
                    skipped += 1;
                    continue;
                }
                let runtime = crate::models::WorkflowRuntime {
                    workflow_id: workflow.id.clone(),
                    next_run_at: None,
                    event_cursor: cursor,
                    last_run_id: None,
                    active_state: None,
                };
                write_document(tx, "workflows", &workflow.id, &workflow)?;
                write_document(tx, "workflow_runtime", &workflow.id, &runtime)?;
                imported += 1;
            }
            Ok(WorkflowImportResult {
                imported,
                skipped,
                total: imported + skipped,
            })
        })?;
        if result.imported > 0 {
            self.emit("workflows", "Workflows imported");
        }
        Ok(result)
    }
}

#[cfg(test)]
#[path = "../../tests/unit/workflows/share.rs"]
mod tests;
