//! A provider-neutral service tool registry shared by MCP and the native assistant.
mod catalog;
mod types;
use crate::{
    models::*,
    providers::CatalogProvider,
    service::{id, now},
    AppError, Engine, Result,
};
pub use catalog::catalog;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    sync::{Arc, Weak},
    time::Duration,
};
pub use types::*;

fn invalid() -> AppError {
    AppError::new(
        "tool_arguments",
        "Check the tool's argument schema and supported limits.",
    )
}
fn arguments<T: serde::de::DeserializeOwned>(value: &Value) -> Result<T> {
    serde_json::from_value(value.clone()).map_err(|_| invalid())
}
fn text(value: &str, max: usize, allow_empty: bool) -> Result<()> {
    if (!allow_empty && value.trim().is_empty())
        || value.chars().count() > max
        || value.chars().any(char::is_control)
    {
        return Err(invalid());
    }
    Ok(())
}
fn value<T: Serialize>(data: T) -> Result<Value> {
    Ok(serde_json::to_value(data)?)
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Empty {}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Page {
    #[serde(default)]
    offset: u32,
    #[serde(default = "page_size")]
    limit: u32,
}
fn page_size() -> u32 {
    20
}
fn page<T: Serialize>(items: Vec<T>, request: &Value) -> Result<Value> {
    let request: Page = arguments(request)?;
    if !(1..=100).contains(&request.limit) {
        return Err(invalid());
    }
    let total = items.len();
    let items: Vec<_> = items
        .into_iter()
        .skip(request.offset as usize)
        .take(request.limit as usize)
        .collect();
    let next = request.offset as usize + items.len();
    Ok(
        json!({"items":items,"total":total,"offset":request.offset,"next_offset":(next<total).then_some(next)}),
    )
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MediaIdentity {
    id: u32,
    kind: ResourceMediaKind,
}
fn media_kind(kind: ResourceMediaKind) -> &'static str {
    match kind {
        ResourceMediaKind::Movie => "movie",
        ResourceMediaKind::Tv => "tv",
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Browse {
    kind: ResourceMediaKind,
    #[serde(default)]
    query: String,
    #[serde(default = "first_page")]
    page: u32,
}
fn first_page() -> u32 {
    1
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Search {
    query: String,
    imdb_kind: Option<ResourceMediaKind>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SubscriptionSearch {
    subscription_id: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkflowStart {
    workflow_id: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Submit {
    release_id: String,
    media_id: Option<u32>,
    media_kind: Option<ResourceMediaKind>,
    download_directory: Option<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Control {
    hash: String,
    action: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Cancel {
    id: String,
}

struct Journal {
    engine: Weak<Engine>,
    call: ServiceToolCall,
    done: bool,
}
impl Drop for Journal {
    fn drop(&mut self) {
        if !self.done {
            if let Some(engine) = self.engine.upgrade() {
                self.call.state = ServiceToolCallState::Interrupted;
                self.call.finished_at = Some(now());
                self.call.error_code = Some("tool_interrupted".into());
                let _ = engine
                    .db
                    .put("service_tool_calls", &self.call.id, &self.call);
                engine.emit("tools", "Service tool call interrupted");
            }
        }
    }
}
impl Engine {
    pub(crate) fn recover_service_tool_calls(&self) -> Result<()> {
        for mut call in self.db.list::<ServiceToolCall>("service_tool_calls")? {
            if call.state == ServiceToolCallState::Running {
                call.state = ServiceToolCallState::Interrupted;
                call.finished_at = Some(now());
                call.error_code = Some("tool_interrupted".into());
                self.db.put("service_tool_calls", &call.id, &call)?;
            }
        }
        Ok(())
    }
    pub fn service_tool_history(&self) -> Result<Vec<ServiceToolCall>> {
        let mut calls = self.db.list::<ServiceToolCall>("service_tool_calls")?;
        calls.sort_by(|a, b| {
            b.started_at
                .cmp(&a.started_at)
                .then_with(|| b.id.cmp(&a.id))
        });
        calls.truncate(100);
        Ok(calls)
    }
    pub async fn call_service_tool(self: &Arc<Self>, name: &str, args: &Value) -> Result<Value> {
        if !catalog().iter().any(|tool| tool.name == name) {
            return Err(AppError::new("tool_unknown", "Unknown service tool."));
        }
        if !args.is_object() || serde_json::to_vec(args)?.len() > 32768 {
            return Err(invalid());
        }
        self.journal_service_tool(
            name,
            None,
            Duration::from_secs(60),
            self.execute_service_tool(name, args),
        )
        .await
    }
    pub(crate) async fn journal_service_tool(
        self: &Arc<Self>,
        name: &str,
        source_label: Option<String>,
        deadline: Duration,
        operation: impl std::future::Future<Output = Result<Value>>,
    ) -> Result<Value> {
        let _permit = self
            .service_tool_gate
            .try_acquire()
            .map_err(|_| AppError::new("busy", "Too many service tools are running."))?;
        let mut journal = Journal {
            engine: Arc::downgrade(self),
            done: false,
            call: ServiceToolCall {
                id: id(),
                tool: name.into(),
                source_label,
                state: ServiceToolCallState::Running,
                started_at: now(),
                finished_at: None,
                error_code: None,
            },
        };
        self.db
            .put("service_tool_calls", &journal.call.id, &journal.call)?;
        self.emit("tools", "Service tool call started");
        let result = tokio::time::timeout(
            deadline,
            operation,
        )
        .await
        .unwrap_or_else(|_| {
            Err(AppError::new(
                "tool_timeout",
                "Tool execution timed out. Check application jobs/history before repeating an action.",
            ))
        });
        let result = result.and_then(|result| {
            if serde_json::to_vec(&result)?.len() > 1024 * 1024 {
                return Err(AppError::new(
                    "tool_output_limit",
                    "Tool output is too large. Use narrower queries or a smaller page.",
                ));
            }
            Ok(result)
        });
        let external_failure = result.as_ref().is_ok_and(|value| value["isError"] == true);
        journal.call.state = if result.is_ok() && !external_failure {
            ServiceToolCallState::Completed
        } else {
            ServiceToolCallState::Failed
        };
        journal.call.error_code = result
            .as_ref()
            .err()
            .map(|error| error.code.clone())
            .or_else(|| external_failure.then(|| "mcp_client_tool".into()));
        journal.call.finished_at = Some(now());
        self.db
            .put("service_tool_calls", &journal.call.id, &journal.call)?;
        journal.done = true;
        // Keep operational history bounded; arguments and outputs never enter this collection.
        self.db.write_once(|tx| {
            let mut calls = tx
                .list::<ServiceToolCall>("service_tool_calls")?
                .into_iter()
                .filter(|call| call.state != ServiceToolCallState::Running)
                .collect::<Vec<_>>();
            calls.sort_by(|a, b| {
                b.started_at
                    .cmp(&a.started_at)
                    .then_with(|| b.id.cmp(&a.id))
            });
            for call in calls.into_iter().skip(200) {
                tx.delete("service_tool_calls", &call.id)?;
            }
            Ok(())
        })?;
        self.emit("tools", "Service tool call finished");
        result
    }
    async fn execute_service_tool(self: &Arc<Self>, name: &str, args: &Value) -> Result<Value> {
        if let Some(name) = name.strip_prefix("mpc_") {
            let operation = crate::operations::find(name)
                .filter(|operation| operation.mcp_exposed)
                .ok_or_else(|| AppError::new("tool_unknown", "Unknown service tool."))?;
            let command = crate::operations::deserialize(&operation.name, args)?;
            return self.execute(command).await;
        }
        match name {
            "moviepilot_dashboard" => {
                let _: Empty = arguments(args)?;
                value(self.dashboard()?)
            }
            "moviepilot_browse_media" => {
                let request: Browse = arguments(args)?;
                text(&request.query, 200, true)?;
                if !(1..=500).contains(&request.page) {
                    return Err(invalid());
                }
                let request = BrowseRequest {
                    kind: media_kind(request.kind).into(),
                    source: if request.query.trim().is_empty() {
                        BrowseSource::Trending
                    } else {
                        BrowseSource::Search
                    },
                    query: request.query,
                    page: request.page,
                    ..Default::default()
                };
                value(self.tmdb()?.browse(&request, &self.settings()?.language).await?)
            }
            "moviepilot_media_details" => {
                let request: MediaIdentity = arguments(args)?;
                if request.id == 0 {
                    return Err(invalid());
                }
                let (provider, language) =
                    self.metadata_provider_snapshot(Some(MetadataProviderKind::Tmdb))?;
                value(
                    provider
                        .rich_details(request.id, media_kind(request.kind), &language)
                        .await?,
                )
            }
            "moviepilot_search_resources" => {
                let request: Search = arguments(args)?;
                text(&request.query, 500, false)?;
                let query = match request.imdb_kind {
                    Some(kind) => ResourceQuery::Imdb { id: request.query, kind },
                    None => ResourceQuery::Text { query: request.query },
                };
                value(self.search_resources_with_query(&query).await?)
            }
            "moviepilot_subscriptions" => page(self.subscriptions()?, args),
            "moviepilot_downloads" => {
                let history = self.visible_download_history()?;
                let mut result = page(history.tasks, args)?;
                result["monitor"] = serde_json::to_value(history.monitor)?;
                Ok(result)
            }
            "moviepilot_library" => page(self.db.list::<LibraryItem>("library")?, args),
            "moviepilot_jobs" => {
                let mut jobs = self.db.list::<Job>("jobs")?;
                jobs.sort_by(|a, b| b.created_at.cmp(&a.created_at).then_with(|| b.id.cmp(&a.id)));
                page(jobs, args)
            }
            "moviepilot_workflows" => page(self.workflows()?.into_iter().map(|flow| {
                json!({"id":flow.id,"name":flow.name,"enabled":flow.enabled,"action_count":flow.nodes.len()})
            }).collect(), args),
            "moviepilot_start_subscription_search" => {
                let request: SubscriptionSearch = arguments(args)?;
                text(&request.subscription_id, 128, false)?;
                value(self.start_subscription_search(&request.subscription_id)?)
            }
            "moviepilot_start_workflow" => {
                let request: WorkflowStart = arguments(args)?;
                text(&request.workflow_id, 128, false)?;
                value(self.start_workflow(&request.workflow_id)?)
            }
            "moviepilot_submit_download" => {
                let request: Submit = arguments(args)?;
                text(&request.release_id, 128, false)?;
                if let Some(directory) = &request.download_directory {
                    text(directory, 4096, false)?;
                }
                if request.media_id.is_some() != request.media_kind.is_some()
                    || request.media_id == Some(0)
                {
                    return Err(invalid());
                }
                let media = if let Some((id, kind)) = request.media_id.zip(request.media_kind) {
                    let (provider, language) =
                        self.metadata_provider_snapshot(Some(MetadataProviderKind::Tmdb))?;
                    Some(provider.details(id, media_kind(kind), &language).await?)
                } else {
                    None
                };
                value(self.submit_to(&request.release_id, media, request.download_directory).await?)
            }
            "moviepilot_control_download" => {
                let request: Control = arguments(args)?;
                text(&request.hash, 128, false)?;
                if !["pause", "resume", "recheck"].contains(&request.action.as_str()) {
                    return Err(invalid());
                }
                self.control_download(&request.hash, &request.action).await?;
                Ok(json!({"accepted":true}))
            }
            "moviepilot_cancel_job" => {
                let request: Cancel = arguments(args)?;
                text(&request.id, 128, false)?;
                self.cancel_job(&request.id)?;
                Ok(json!({"accepted":true}))
            }
            _ => Err(AppError::new("tool_unknown", "Unknown service tool.")),
        }
    }
}
