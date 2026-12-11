//! Durable workflow definitions, conditional DAG execution and explicit recovery.
mod event_filter;
mod expressions;
mod media;
mod messages;
mod organization;
mod resource_downloads;
mod resources;
mod share;
mod storage;
pub(crate) use storage::storage_monitors;
mod upstream;

use crate::{
    db::{write_document, Database},
    models::*,
    service::{id, lock, now},
    AppError, Engine, Result,
};
use chrono::{DateTime, Local, Utc};
pub use share::{
    CommunityWorkflow, SharedWorkflow, WorkflowImportEntry, WorkflowImportPreview,
    WorkflowImportResult, WorkflowShare,
};
use std::{
    collections::{HashMap, HashSet},
    str::FromStr,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};
pub(crate) use storage::StorageRecognition;
pub use storage::{
    StorageEpisodeMapping, StorageOrganizationMedia, StorageOrganizationRequest,
    StorageOrganizationReview, StorageOrganizationSource,
};

fn invalid(message: &str) -> AppError {
    AppError::new("workflow_definition", message)
}
fn valid_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
}
fn cron_schedule(expression: &str) -> Result<cron::Schedule> {
    if expression.len() > 128 || expression.split_whitespace().count() != 5 {
        return Err(AppError::new(
            "workflow_schedule",
            "Use a five-field cron expression.",
        ));
    }
    // Monday=0 through Sunday=6.
    let fields = expression.split_whitespace().collect::<Vec<_>>();
    let weekdays = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
    let weekday = |value: &str| -> Result<usize> {
        let index = value
            .parse::<usize>()
            .ok()
            .filter(|value| *value < 7)
            .or_else(|| {
                weekdays
                    .iter()
                    .position(|day| day.eq_ignore_ascii_case(value))
            });
        index.ok_or_else(|| {
            AppError::new(
                "workflow_schedule",
                "Use weekdays 0–6 (Monday–Sunday) or weekday names.",
            )
        })
    };
    let mut selected = std::collections::BTreeSet::new();
    for part in fields[4].split(',') {
        let (base, step) = if let Some((base, step)) = part.split_once('/') {
            (
                base,
                step.parse::<usize>()
                    .ok()
                    .filter(|step| *step > 0 && *step <= 7)
                    .ok_or_else(|| {
                        AppError::new("workflow_schedule", "Invalid weekday interval.")
                    })?,
            )
        } else {
            (part, 1)
        };
        let (start, end) = if base == "*" {
            (0, 6)
        } else if let Some((first, last)) = base.split_once('-') {
            (weekday(first)?, weekday(last)?)
        } else {
            let start = weekday(base)?;
            (start, if part.contains('/') { 6 } else { start })
        };
        if start > end {
            return Err(AppError::new(
                "workflow_schedule",
                "Weekday ranges must run Monday through Sunday.",
            ));
        }
        selected.extend((start..=end).step_by(step));
    }
    let days = selected
        .into_iter()
        .map(|day| weekdays[day])
        .collect::<Vec<_>>()
        .join(",");
    cron::Schedule::from_str(&format!(
        "0 {} {} {} {} {days}",
        fields[0], fields[1], fields[2], fields[3]
    ))
    .map_err(|_| AppError::new("workflow_schedule", "Invalid cron expression."))
}
pub fn next_run(trigger: &WorkflowTrigger, after: DateTime<Utc>) -> Result<Option<String>> {
    Ok(match trigger {
        WorkflowTrigger::Manual
        | WorkflowTrigger::Event { .. }
        | WorkflowTrigger::FilteredEvent { .. }
        | WorkflowTrigger::Webhook { .. } => None,
        WorkflowTrigger::Interval { minutes } if (1..=10080).contains(minutes) => {
            Some((after + chrono::Duration::minutes(*minutes as i64)).to_rfc3339())
        }
        WorkflowTrigger::Interval { .. } => {
            return Err(AppError::new(
                "workflow_schedule",
                "Interval must be 1–10080 minutes.",
            ))
        }
        WorkflowTrigger::Cron { expression } => Some(
            cron_schedule(expression)?
                .after(&after.with_timezone(&Local))
                .next()
                .ok_or_else(|| {
                    AppError::new(
                        "workflow_schedule",
                        "The cron expression has no future occurrence.",
                    )
                })?
                .with_timezone(&Utc)
                .to_rfc3339(),
        ),
    })
}
pub fn normalized(mut value: Workflow) -> Result<Workflow> {
    if value.nodes.is_empty() {
        for (index, step) in value.steps.iter().enumerate() {
            let action = match step.as_str() {
                "search_subscriptions" => WorkflowAction::SearchSubscriptions,
                "process_rss" => WorkflowAction::ProcessRss,
                "refresh_library" => WorkflowAction::RefreshMediaServer,
                _ => return Err(invalid("Unsupported legacy workflow step.")),
            };
            let node_id = format!("step-{}", index + 1);
            if index > 0 {
                value.edges.push(WorkflowEdge {
                    source: format!("step-{index}"),
                    target: node_id.clone(),
                    condition: WorkflowCondition::Success,
                });
            }
            value.nodes.push(WorkflowNode {
                id: node_id,
                name: String::new(),
                action,
                join: WorkflowJoin::All,
                fail_policy: None,
                max_attempts: 1,
                retry_delay_seconds: 0,
                timing: None,
                concurrency_key: None,
                when: String::new(),
                inputs: Default::default(),
            });
        }
    } else if !value.steps.is_empty() {
        return Err(invalid("Use graph actions or legacy steps, not both."));
    }
    value.steps.clear();
    validate_graph(&value)?;
    Ok(value)
}
pub fn validate_graph(value: &Workflow) -> Result<()> {
    if value.name.trim().is_empty()
        || value.name.len() > 240
        || (!value.id.is_empty() && !valid_id(&value.id))
        || value.nodes.is_empty()
        || value.nodes.len() > 64
        || value.edges.len() > 256
        || serde_json::to_vec(value)?.len() > 262144
    {
        return Err(invalid(
            "Check the workflow name, IDs and graph limits (64 actions, 256 connections).",
        ));
    }
    if value
        .max_workers
        .is_some_and(|limit| !(1..=64).contains(&limit))
    {
        return Err(invalid("Concurrent actions must be between 1 and 64."));
    }
    next_run(&value.trigger, Utc::now())?;
    match &value.trigger {
        WorkflowTrigger::Webhook { webhook_id } if uuid::Uuid::parse_str(webhook_id).is_err() => {
            return Err(invalid("Select a valid webhook ID."))
        }
        WorkflowTrigger::Event {
            event: WorkflowEventKind::WebhookReceived,
        }
        | WorkflowTrigger::FilteredEvent {
            event: WorkflowEventKind::WebhookReceived,
            ..
        } => {
            return Err(invalid(
                "Use a webhook trigger to scope external events to one workflow.",
            ))
        }
        WorkflowTrigger::FilteredEvent { conditions, .. } => {
            event_filter::EventFilter::new(conditions)?;
        }
        _ => {}
    }
    let mut ids = HashSet::new();
    for node in &value.nodes {
        if !valid_id(&node.id)
            || !ids.insert(node.id.as_str())
            || node.name.len() > 240
            || !(1..=3).contains(&node.max_attempts)
            || node.retry_delay_seconds > 30
        {
            return Err(invalid(
                "Action IDs must be unique. Attempts must be 1–3, with delay at most 30 seconds.",
            ));
        }
        if node
            .concurrency_key
            .as_deref()
            .is_some_and(|key| !valid_id(key))
        {
            return Err(invalid(
                "Action concurrency keys use 1–128 letters, digits, hyphens or underscores.",
            ));
        }
        if node.timing.as_ref().is_some_and(|timing| {
            timing
                .timeout_seconds
                .is_some_and(|seconds| !(1..=3600).contains(&seconds))
                || timing
                    .retry_backoff
                    .is_some_and(|backoff| !(1.0..=10.0).contains(&backoff))
                || timing
                    .poll_interval_seconds
                    .is_some_and(|delay| !(0.25..=3600.0).contains(&delay))
        }) {
            return Err(invalid(
                "Check the action timeout, retry multiplier, and polling interval.",
            ));
        }
        if node.max_attempts > 1
            && (!matches!(
                node.action,
                WorkflowAction::ReconcileDownloads
                    | WorkflowAction::ScanLibrary
                    | WorkflowAction::FetchMedia { .. }
                    | WorkflowAction::FetchMediaCharts { .. }
                    | WorkflowAction::SearchResources { .. }
                    | WorkflowAction::AwaitDownloads { .. }
            ) || node.retry_delay_seconds == 0)
        {
            return Err(invalid("Only TMDB/resource searches, download checks and library scans support automatic retries, with a positive delay."));
        }
        match &node.action {
            WorkflowAction::Notify { message }
                if message.trim().is_empty() || message.len() > 4000 =>
            {
                return Err(invalid("Enter a notification of at most 4000 bytes."))
            }
            WorkflowAction::Wait { seconds } if !(1..=3600).contains(seconds) => {
                return Err(invalid("Wait must be 1–3600 seconds."))
            }
            WorkflowAction::InvokePlugin {
                plugin_id,
                method,
                params,
            } if !valid_id(plugin_id)
                || method.trim().is_empty()
                || method.len() > 128
                || serde_json::to_vec(params)?.len() > 65536 =>
            {
                return Err(invalid(
                    "Select a plugin capability and parameters of at most 64 KiB.",
                ))
            }
            _ => {}
        }
        expressions::validate(node)?;
        media::validate(&node.action)?;
        resources::validate(&node.action)?;
        organization::validate(&node.action)?;
        messages::validate(&node.action)?;
    }
    let mut indegree: HashMap<&str, usize> = ids.iter().map(|id| (*id, 0)).collect();
    let mut pairs = HashSet::new();
    let invalid_connection =
        || invalid("Connections need distinct existing actions and must not be duplicated.");
    for edge in &value.edges {
        let degree = indegree
            .get_mut(edge.target.as_str())
            .ok_or_else(invalid_connection)?;
        if edge.source == edge.target
            || !ids.contains(edge.source.as_str())
            || !pairs.insert((&edge.source, &edge.target))
        {
            return Err(invalid_connection());
        }
        *degree += 1;
    }
    let mut pending: Vec<_> = indegree
        .iter()
        .filter_map(|(id, count)| (*count == 0).then_some(*id))
        .collect();
    let mut visited = 0;
    while let Some(source) = pending.pop() {
        visited += 1;
        for edge in value.edges.iter().filter(|edge| edge.source == source) {
            let degree = indegree
                .get_mut(edge.target.as_str())
                .ok_or_else(invalid_connection)?;
            *degree -= 1;
            if *degree == 0 {
                pending.push(edge.target.as_str());
            }
        }
    }
    if visited != value.nodes.len() {
        return Err(invalid("Workflow connections must not contain cycles."));
    }
    Ok(())
}
fn is_active(state: WorkflowRunState) -> bool {
    matches!(
        state,
        WorkflowRunState::Queued
            | WorkflowRunState::Running
            | WorkflowRunState::Failed
            | WorkflowRunState::Interrupted
    )
}
fn job_for(run: &WorkflowRun) -> Job {
    let (state, detail, localized_detail) = match run.state {
        WorkflowRunState::Queued => ("queued", String::new(), None),
        WorkflowRunState::Running => ("running", String::new(), None),
        WorkflowRunState::Completed => (
            "completed",
            "Completed successfully".into(),
            Some(LocalizedMessage::Completed),
        ),
        WorkflowRunState::Cancelled => (
            "cancelled",
            "Workflow cancelled between actions.".into(),
            Some(LocalizedMessage::Error {
                code: "cancelled".into(),
                message: "Workflow cancelled.".into(),
            }),
        ),
        WorkflowRunState::Interrupted => (
            "interrupted",
            "Review interrupted workflow actions before continuing.".into(),
            Some(LocalizedMessage::Interrupted),
        ),
        WorkflowRunState::Abandoned => (
            "cancelled",
            "Workflow run closed after review.".into(),
            Some(LocalizedMessage::Error {
                code: "workflow_abandoned".into(),
                message: "Workflow run closed after review.".into(),
            }),
        ),
        WorkflowRunState::Failed => {
            let code = run
                .nodes
                .iter()
                .find_map(|n| n.error_code.clone())
                .unwrap_or_else(|| "workflow_failed".into());
            (
                "failed",
                "Workflow needs review.".into(),
                Some(LocalizedMessage::Error {
                    code,
                    message: "Workflow action failed. Review run history.".into(),
                }),
            )
        }
    };
    Job {
        id: run.id.clone(),
        kind: "workflow".into(),
        title: run.definition.name.clone(),
        state: state.into(),
        detail,
        localized_detail,
        created_at: run.created_at.clone(),
        subscription_search: None,
    }
}

impl Database {
    fn has_active_workflow(&self, workflow_id: &str) -> Result<bool> {
        Ok(self
            .list::<WorkflowRun>("workflow_runs")?
            .into_iter()
            .any(|run| run.workflow_id == workflow_id && is_active(run.state)))
    }
    pub(crate) fn save_workflow_definition(
        &self,
        mut value: Workflow,
        at: DateTime<Utc>,
    ) -> Result<Workflow> {
        self.write_once(|tx| {
            let previous = tx.get::<Workflow>("workflows", &value.id)?;
            if previous
                .as_ref()
                .is_some_and(|old| old.revision != value.revision)
            {
                return Err(AppError::new(
                    "workflow_changed",
                    "This workflow changed. Reload before saving.",
                ));
            }
            let reset = previous
                .as_ref()
                .is_none_or(|old| old.trigger != value.trigger || old.enabled != value.enabled);
            value.revision = previous
                .as_ref()
                .map_or(1, |old| old.revision.saturating_add(1));
            let mut runtime = tx
                .get::<WorkflowRuntime>("workflow_runtime", &value.id)?
                .unwrap_or(WorkflowRuntime {
                    workflow_id: value.id.clone(),
                    next_run_at: None,
                    event_cursor: 0,
                    last_run_id: None,
                    active_state: None,
                });
            if reset || previous.as_ref().is_some_and(|old| old.revision == 0) {
                runtime.next_run_at = if value.enabled {
                    next_run(&value.trigger, at)?
                } else {
                    None
                };
                // Pausing a webhook does not discard already acknowledged input.
                let preserve_webhook_queue = previous.as_ref().is_some_and(|old| {
                    old.trigger == value.trigger
                        && matches!(old.trigger, WorkflowTrigger::Webhook { .. })
                });
                if !preserve_webhook_queue {
                    runtime.event_cursor = crate::db::max_sequence(tx)? as u32;
                }
            }
            write_document(tx, "workflows", &value.id, &value)?;
            write_document(tx, "workflow_runtime", &value.id, &runtime)?;
            Ok(value.clone())
        })
    }
    fn store_workflow_run(
        &self,
        run: &WorkflowRun,
        new: bool,
        expected_revision: Option<u32>,
        runtime: Option<&WorkflowRuntime>,
        expected_runtime: Option<&WorkflowRuntime>,
        expected_state: Option<WorkflowRunState>,
    ) -> Result<()> {
        self.write_once(|tx| {
            if let Some(expected) = expected_runtime {
                let current = tx
                    .get::<WorkflowRuntime>("workflow_runtime", &run.workflow_id)?
                    .ok_or_else(|| {
                        AppError::new("workflow_changed", "Another trigger already updated this workflow.")
                    })?;
                if current != *expected {
                    return Err(AppError::new(
                        "workflow_changed",
                        "Another trigger already updated this workflow.",
                    ));
                }
            }
            if let Some(expected) = expected_state {
                let current = tx
                    .get::<WorkflowRun>("workflow_runs", &run.id)?
                    .ok_or_else(|| {
                        AppError::new(
                            "workflow_active",
                            "The run changed before this decision was saved.",
                        )
                    })?;
                if current.state != expected {
                    return Err(AppError::new(
                        "workflow_active",
                        "The run changed before this decision was saved.",
                    ));
                }
            }
            if let Some(revision) = expected_revision {
                let current = tx
                    .get::<Workflow>("workflows", &run.workflow_id)?
                    .map(|workflow| workflow.revision);
                if current != Some(revision) {
                    return Err(AppError::new(
                        "workflow_changed",
                        "The workflow changed before it could start.",
                    ));
                }
            }
            let active = tx.list::<WorkflowRun>("workflow_runs")?.into_iter().any(|other| {
                other.id != run.id && other.workflow_id == run.workflow_id && is_active(other.state)
            });
            if active && is_active(run.state) {
                return Err(AppError::new(
                    "workflow_active",
                    "A run is active or requires review. Finish or close it before starting another.",
                ));
            }
            if new && tx.get_raw("workflow_runs", &run.id)?.is_some() {
                return Err(AppError::new(
                    "workflow_active",
                    "The workflow run already exists.",
                ));
            }
            write_document(tx, "workflow_runs", &run.id, run)?;
            write_document(tx, "jobs", &run.id, &job_for(run))?;
            if let Some(runtime) = runtime {
                write_document(tx, "workflow_runtime", &runtime.workflow_id, runtime)?;
            }
            Ok(())
        })
    }
    pub(crate) fn recover_workflows(&self) -> Result<()> {
        for mut run in self.list::<WorkflowRun>("workflow_runs")? {
            if matches!(
                run.state,
                WorkflowRunState::Queued | WorkflowRunState::Running
            ) {
                run.state = WorkflowRunState::Interrupted;
                for node in &mut run.nodes {
                    if node.state == WorkflowNodeState::Running {
                        node.state = WorkflowNodeState::Interrupted;
                        node.error_code = Some("workflow_interrupted".into());
                        if let Some(attempt) = node.history.last_mut() {
                            if attempt.state == WorkflowNodeState::Running {
                                attempt.state = WorkflowNodeState::Interrupted;
                                attempt.error_code = Some("workflow_interrupted".into());
                            }
                        }
                    }
                }
                self.store_workflow_run(&run, false, None, None, None, None)?;
            }
        }
        Ok(())
    }
    pub(crate) fn complete_organization(
        &self,
        job_id: &str,
        plan: &OrganizationPlan,
        title: &str,
        preserve_plan: bool,
        files_written: bool,
    ) -> Result<()> {
        self.write_once(|tx| {
            write_document(tx, "job_results", job_id, plan)?;
            if files_written {
                let event_id = format!("files_organized:{}", plan.id);
                crate::db::insert_event(
                    tx,
                    &event_id,
                    WorkflowEventKind::FilesOrganized,
                    &plan.id,
                    title,
                )?;
                crate::plugins::record_event_payload(
                    tx,
                    &event_id,
                    &serde_json::json!({"organization": plan}),
                )?;
            }
            if !preserve_plan {
                tx.delete("plans", &plan.id)?;
            }
            Ok(())
        })
    }
}

impl Engine {
    pub(crate) fn import_workflows(&self) -> Result<()> {
        for value in self.db.list::<Workflow>("workflows")? {
            if value.revision == 0 {
                self.save_workflow(value)?;
            }
        }
        Ok(())
    }
    pub fn workflows(&self) -> Result<Vec<Workflow>> {
        self.db.list("workflows")
    }
    pub fn workflow_runs(&self) -> Result<Vec<WorkflowRun>> {
        self.db.list("workflow_runs")
    }
    pub fn workflow_run_page(
        &self,
        workflow_id: Option<&str>,
        page: u32,
    ) -> Result<WorkflowRunPage> {
        if !(1..=1_000_000).contains(&page) {
            return Err(invalid("Select a valid history page."));
        }
        let mut items = self.db.list::<WorkflowRun>("workflow_runs")?;
        if let Some(workflow_id) = workflow_id {
            items.retain(|run| run.workflow_id == workflow_id);
        }
        let total = items.len() as u32;
        let offset = ((page - 1) * 20) as usize;
        let items = items.into_iter().skip(offset).take(20).collect();
        Ok(WorkflowRunPage {
            items,
            page,
            total,
            pages: total.div_ceil(20),
        })
    }
    pub fn workflow_runtime(&self) -> Result<Vec<WorkflowRuntime>> {
        let mut runtime = self.db.list::<WorkflowRuntime>("workflow_runtime")?;
        for run in self.db.list::<WorkflowRun>("workflow_runs")? {
            if !is_active(run.state) {
                continue;
            }
            if let Some(runtime) = runtime
                .iter_mut()
                .find(|runtime| runtime.workflow_id == run.workflow_id)
            {
                runtime.active_state = Some(run.state);
            }
        }
        Ok(runtime)
    }
    pub fn save_workflow(&self, mut value: Workflow) -> Result<Workflow> {
        let _gate = lock(&self.workflow_gate)?;
        value.name = value.name.trim().into();
        value = normalized(value)?;
        self.validate_storage_monitors(&value)?;
        for node in &value.nodes {
            let groups = match &node.action {
                WorkflowAction::FilterResources { filter, .. }
                    if !node.inputs.contains_key("filter") =>
                {
                    Some(&filter.rule_groups)
                }
                WorkflowAction::DownloadResources { policy, .. }
                    if !node.inputs.contains_key("policy") =>
                {
                    Some(&policy.rule_groups)
                }
                WorkflowAction::AddSubscriptions { policy, .. }
                    if !node.inputs.contains_key("policy") =>
                {
                    Some(&policy.quality.rule_groups)
                }
                _ => None,
            };
            if let Some(groups) = groups {
                self.release_rules(groups)?;
            }
        }
        if value.id.is_empty() {
            value.id = id();
        }
        if let Some(old) = self.db.get::<Workflow>("workflows", &value.id)? {
            if old.trigger != value.trigger && self.pending_webhook_events(&old.id)? {
                return Err(AppError::new(
                    "workflow_active",
                    "Process accepted webhook events before replacing this trigger.",
                ));
            }
        }
        if let WorkflowTrigger::Webhook { webhook_id } = &value.trigger {
            if self.workflows()?.iter().any(|other| other.id != value.id && matches!(&other.trigger, WorkflowTrigger::Webhook { webhook_id: other_id } if other_id == webhook_id)) {
                return Err(invalid("A webhook ID can belong to only one workflow."));
            }
            if self
                .db
                .get::<WebhookConfig>("webhooks", webhook_id)?
                .is_some_and(|config| config.workflow_id != value.id)
            {
                return Err(invalid("This webhook belongs to another workflow."));
            }
        }
        let value = self.db.save_workflow_definition(value, Utc::now())?;
        self.emit("workflows", "Workflow saved");
        Ok(value)
    }
    pub fn delete_workflow(&self, workflow_id: &str) -> Result<()> {
        let _gate = lock(&self.workflow_gate)?;
        if self.db.has_active_workflow(workflow_id)? || self.pending_webhook_events(workflow_id)? {
            return Err(AppError::new(
                "workflow_active",
                "Finish or close the current run before removing this workflow.",
            ));
        }
        self.db.write_once(|tx| {
            if let Some(workflow) = tx.get::<Workflow>("workflows", workflow_id)? {
                for node in workflow.nodes {
                    tx.delete(
                        "workflow_storage_observations",
                        &format!("{workflow_id}:{}", node.id),
                    )?;
                }
            }
            tx.delete("workflows", workflow_id)?;
            tx.delete("workflow_runtime", workflow_id)?;
            tx.delete("workflow_resets", workflow_id)?;
            Ok(())
        })?;
        self.emit("workflows", "Workflow removed");
        Ok(())
    }
    pub(crate) fn reset_workflow(&self, workflow_id: &str) -> Result<()> {
        let _gate = lock(&self.workflow_gate)?;
        let active = self
            .db
            .list::<WorkflowRun>("workflow_runs")?
            .into_iter()
            .find(|run| run.workflow_id == workflow_id && is_active(run.state));
        if let Some(run) = active.as_ref().filter(|run| {
            matches!(
                run.state,
                WorkflowRunState::Running | WorkflowRunState::Queued
            )
        }) {
            self.cancel_job(&run.id)?;
            return Err(AppError::retryable(
                "workflow_active",
                "The workflow is stopping. Reset it after the run stops.",
            ));
        }
        self.db.write(|tx| {
            let workflow = tx
                .get::<Workflow>("workflows", workflow_id)?
                .ok_or_else(|| AppError::new("not_found", "Workflow not found."))?;
            let mut runtime = tx
                .get::<WorkflowRuntime>("workflow_runtime", workflow_id)?
                .ok_or_else(|| invalid("Workflow schedule is missing."))?;
            if let Some(active) = &active {
                let mut run = tx
                    .get::<WorkflowRun>("workflow_runs", &active.id)?
                    .filter(|run| run.state == active.state)
                    .ok_or_else(|| invalid("The workflow run changed."))?;
                run.state = WorkflowRunState::Abandoned;
                run.finished_at = Some(now());
                write_document(tx, "workflow_runs", &run.id, &run)?;
                write_document(tx, "jobs", &run.id, &job_for(&run))?;
            }
            for node in &workflow.nodes {
                tx.delete(
                    "workflow_storage_observations",
                    &format!("{workflow_id}:{}", node.id),
                )?;
            }
            runtime.last_run_id = None;
            runtime.active_state = None;
            if !matches!(workflow.trigger, WorkflowTrigger::Webhook { .. }) {
                runtime.event_cursor = crate::db::max_sequence(tx)? as u32;
            }
            runtime.next_run_at = if workflow.enabled {
                next_run(&workflow.trigger, Utc::now())?
            } else {
                None
            };
            write_document(tx, "workflow_runtime", workflow_id, &runtime)?;
            tx.put("workflow_resets", workflow_id, &now())
        })?;
        self.emit("workflows", "Workflow reset");
        Ok(())
    }

    pub(crate) fn workflow_reset_at(&self, id: &str) -> Result<Option<String>> {
        self.db.get("workflow_resets", id)
    }
    fn prepare_workflow(
        &self,
        workflow_id: &str,
        scheduled: Option<DateTime<Utc>>,
    ) -> Result<WorkflowRun> {
        let _gate = lock(&self.workflow_gate)?;
        let definition = self
            .db
            .get::<Workflow>("workflows", workflow_id)?
            .ok_or_else(|| AppError::new("not_found", "Workflow not found."))?;
        validate_graph(&definition)?;
        if self.db.has_active_workflow(workflow_id)? {
            return Err(AppError::new(
                "workflow_active",
                "A workflow run is active or requires review.",
            ));
        }
        let mut runtime = self
            .db
            .get::<WorkflowRuntime>("workflow_runtime", workflow_id)?
            .ok_or_else(|| invalid("Workflow schedule is missing."))?;
        let expected_runtime = runtime.clone();
        let mut event = None;
        if let Some(at) = scheduled {
            if !definition.enabled {
                return Err(AppError::new("workflow_not_due", "Workflow is paused."));
            }
            match &definition.trigger {
                WorkflowTrigger::Manual => {
                    return Err(AppError::new("workflow_not_due", "Manual workflow."))
                }
                WorkflowTrigger::Event { event: kind }
                | WorkflowTrigger::FilteredEvent { event: kind, .. } => {
                    let filter = match &definition.trigger {
                        WorkflowTrigger::FilteredEvent { conditions, .. } => {
                            Some(event_filter::EventFilter::new(conditions)?)
                        }
                        _ => None,
                    };
                    let matches =
                        |event: &crate::db::StoredEvent, payload: Option<&serde_json::Value>| {
                            filter
                                .as_ref()
                                .is_none_or(|filter| filter.matches(event, payload))
                        };
                    event = self.db.next_workflow_event(
                        runtime.event_cursor,
                        *kind,
                        None,
                        filter.is_some().then_some(&matches),
                    )?;
                    let Some(event) = &event else {
                        return Err(AppError::new("workflow_not_due", "No pending event."));
                    };
                    runtime.event_cursor = event.sequence;
                }
                WorkflowTrigger::Webhook { webhook_id } => {
                    if uuid::Uuid::parse_str(webhook_id).is_err() {
                        return Err(invalid("Select a valid webhook."));
                    }
                    event = self.db.next_workflow_event(
                        runtime.event_cursor,
                        WorkflowEventKind::WebhookReceived,
                        Some(webhook_id),
                        None,
                    )?;
                    let Some(event) = &event else {
                        return Err(AppError::new("workflow_not_due", "No pending webhook."));
                    };
                    runtime.event_cursor = event.sequence;
                }
                _ => {
                    let due = runtime
                        .next_run_at
                        .as_ref()
                        .and_then(|date| DateTime::parse_from_rfc3339(date).ok());
                    if due.is_none_or(|due| due > at) {
                        return Err(AppError::new("workflow_not_due", "Workflow is not due."));
                    }
                    runtime.next_run_at = next_run(&definition.trigger, at)?;
                }
            }
        }
        let run_id = id();
        runtime.last_run_id = Some(run_id.clone());
        let webhook_payload = if let Some(event) = event
            .as_ref()
            .filter(|event| event.kind == WorkflowEventKind::WebhookReceived)
        {
            let receipt = self
                .db
                .webhook_receipt_by_sequence(u64::from(event.sequence))?
                .ok_or_else(|| invalid("The webhook receipt is missing."))?
                .as_receipt()?;
            if receipt.workflow_id != definition.id {
                return Err(invalid("The webhook event belongs to another workflow."));
            }
            Some(receipt.payload)
        } else {
            None
        };
        let run = WorkflowRun {
            id: run_id.clone(),
            workflow_id: workflow_id.into(),
            nodes: definition
                .nodes
                .iter()
                .map(|node| WorkflowNodeRun {
                    node_id: node.id.clone(),
                    state: WorkflowNodeState::Pending,
                    attempts: 0,
                    started_at: None,
                    finished_at: None,
                    error_code: None,
                    history: vec![],
                    output: None,
                })
                .collect(),
            trigger: if scheduled.is_some() {
                definition.trigger.clone()
            } else {
                WorkflowTrigger::Manual
            },
            definition,
            state: WorkflowRunState::Queued,
            event,
            webhook_payload,
            created_at: now(),
            finished_at: None,
            resumes: 0,
            reviews: vec![],
        };
        lock(&self.cancellations)?.insert(run_id.clone(), Arc::new(AtomicBool::new(false)));
        if let Err(error) = self.db.store_workflow_run(
            &run,
            true,
            Some(run.definition.revision),
            Some(&runtime),
            Some(&expected_runtime),
            None,
        ) {
            lock(&self.cancellations)?.remove(&run_id);
            return Err(error);
        }
        self.emit("workflows", "Workflow queued");
        Ok(run)
    }
    pub fn start_workflow(self: &Arc<Self>, workflow_id: &str) -> Result<WorkflowRun> {
        let run = self.prepare_workflow(workflow_id, None)?;
        self.spawn_workflow(run.clone());
        Ok(run)
    }
    fn spawn_workflow(self: &Arc<Self>, run: WorkflowRun) {
        let engine = self.clone();
        tokio::spawn(async move {
            if let Err(error) = engine.execute_workflow(run).await {
                tracing::warn!(code=%error.code,"Workflow execution stopped");
            }
        });
    }
    pub async fn run_workflow(self: &Arc<Self>, workflow_id: &str) -> Result<Job> {
        let run = self.prepare_workflow(workflow_id, None)?;
        self.execute_workflow(run).await
    }
    pub fn resume_workflow(
        self: &Arc<Self>,
        run_id: &str,
        decisions: Vec<WorkflowDecision>,
    ) -> Result<WorkflowRun> {
        let _gate = lock(&self.workflow_gate)?;
        let mut run = self
            .db
            .get::<WorkflowRun>("workflow_runs", run_id)?
            .ok_or_else(|| AppError::new("not_found", "Workflow run not found."))?;
        let expected_state = run.state;
        if !matches!(
            run.state,
            WorkflowRunState::Failed | WorkflowRunState::Interrupted | WorkflowRunState::Cancelled
        ) {
            return Err(AppError::new(
                "workflow_review",
                "Only stopped runs can resume.",
            ));
        }
        let required: HashSet<_> = run
            .nodes
            .iter()
            .filter(|n| {
                matches!(
                    n.state,
                    WorkflowNodeState::Failed | WorkflowNodeState::Interrupted
                )
            })
            .map(|n| n.node_id.as_str())
            .collect();
        let selected: HashSet<_> = decisions.iter().map(|d| d.node_id.as_str()).collect();
        if required != selected || selected.len() != decisions.len() {
            return Err(AppError::new(
                "workflow_review",
                "Review every failed or interrupted action exactly once.",
            ));
        }
        for node in &mut run.nodes {
            if let Some(decision) = decisions.iter().find(|d| d.node_id == node.node_id) {
                run.reviews.push(WorkflowReview {
                    node_id: node.node_id.clone(),
                    resolution: decision.resolution,
                    reviewed_at: now(),
                });
                node.state = match decision.resolution {
                    WorkflowResolution::Retry => WorkflowNodeState::Pending,
                    WorkflowResolution::MarkSucceeded => WorkflowNodeState::Succeeded,
                    WorkflowResolution::Skip => WorkflowNodeState::Skipped,
                };
                node.error_code = (decision.resolution == WorkflowResolution::Skip)
                    .then(|| "workflow_skipped".into());
                // A review decision cannot invent the result of an interrupted effect.
                node.output = None;
            } else if node.state == WorkflowNodeState::Cancelled
                || (node.state == WorkflowNodeState::Skipped && node.error_code.is_none())
            {
                node.state = WorkflowNodeState::Pending;
            }
        }
        run.state = WorkflowRunState::Queued;
        run.finished_at = None;
        run.resumes += 1;
        lock(&self.cancellations)?.insert(run_id.into(), Arc::new(AtomicBool::new(false)));
        if let Err(error) =
            self.db
                .store_workflow_run(&run, false, None, None, None, Some(expected_state))
        {
            lock(&self.cancellations)?.remove(run_id);
            return Err(error);
        }
        self.emit("workflows", "Workflow resumed");
        self.spawn_workflow(run.clone());
        Ok(run)
    }
    pub fn abandon_workflow(&self, run_id: &str) -> Result<()> {
        let _gate = lock(&self.workflow_gate)?;
        let mut run = self
            .db
            .get::<WorkflowRun>("workflow_runs", run_id)?
            .ok_or_else(|| AppError::new("not_found", "Workflow run not found."))?;
        if !matches!(
            run.state,
            WorkflowRunState::Failed | WorkflowRunState::Interrupted | WorkflowRunState::Cancelled
        ) {
            return Err(AppError::new(
                "workflow_review",
                "Stop the run before closing it.",
            ));
        }
        let expected_state = run.state;
        run.state = WorkflowRunState::Abandoned;
        run.finished_at = Some(now());
        self.db
            .store_workflow_run(&run, false, None, None, None, Some(expected_state))?;
        self.emit("workflows", "Workflow run closed");
        Ok(())
    }
    pub async fn schedule_workflows(
        self: &Arc<Self>,
        at: DateTime<Utc>,
    ) -> Result<Vec<WorkflowRun>> {
        let mut started = Vec::new();
        for workflow in self.workflows()?.into_iter().filter(|w| w.enabled) {
            match self.prepare_workflow(&workflow.id, Some(at)) {
                Ok(run) => {
                    self.spawn_workflow(run.clone());
                    started.push(run);
                }
                Err(error)
                    if ["workflow_active", "workflow_not_due", "workflow_changed"]
                        .contains(&error.code.as_str()) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(started)
    }
    async fn execute_workflow(self: &Arc<Self>, mut run: WorkflowRun) -> Result<Job> {
        let cancelled = lock(&self.cancellations)?
            .get(&run.id)
            .cloned()
            .ok_or_else(|| AppError::new("internal", "Workflow cancellation state missing."))?;
        let permit = loop {
            if cancelled.load(Ordering::Relaxed) {
                break None;
            }
            if let Ok(permit) = self.workflow_execution_gate.try_acquire() {
                break Some(permit);
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        };
        let result = self.execute_workflow_inner(&mut run, &cancelled).await;
        drop(permit);
        if result.is_err() {
            cancelled.store(true, Ordering::Relaxed);
            run.state = WorkflowRunState::Interrupted;
            for node in &mut run.nodes {
                if node.state == WorkflowNodeState::Running {
                    node.state = WorkflowNodeState::Interrupted;
                    node.error_code = Some("workflow_interrupted".into());
                }
            }
            let _ = self.checkpoint_workflow(&mut run);
        }
        lock(&self.cancellations)?.remove(&run.id);
        result?;
        let job = job_for(&run);
        match run.state {
            WorkflowRunState::Completed => Ok(job),
            WorkflowRunState::Cancelled => Err(AppError::new(
                "cancelled",
                "Workflow cancelled between actions.",
            )),
            _ => Err(AppError::new(
                "workflow_failed",
                "Workflow needs review. Open its execution history.",
            )),
        }
    }
    async fn execute_workflow_inner(
        self: &Arc<Self>,
        run: &mut WorkflowRun,
        cancelled: &Arc<AtomicBool>,
    ) -> Result<()> {
        use futures_util::{stream::FuturesUnordered, StreamExt};
        use tokio::time::{sleep_until, Duration, Instant};

        let worker_limit = run.definition.max_workers.unwrap_or(4) as usize;
        run.state = WorkflowRunState::Running;
        self.checkpoint_workflow(run)?;
        let mut workers = FuturesUnordered::new();
        let mut active_keys = HashSet::new();
        let mut active_custom_keys = HashSet::new();
        let mut retry_at: HashMap<usize, Instant> = HashMap::new();
        let mut session_attempts = vec![0; run.nodes.len()];
        let mut interrupted = false;
        let mut stopped = run
            .nodes
            .iter()
            .zip(&run.definition.nodes)
            .any(|(state, node)| {
                state.state == WorkflowNodeState::Failed
                    && node.fail_policy == Some(WorkflowFailPolicy::Stop)
            });
        loop {
            if cancelled.load(Ordering::Relaxed) {
                for node in &mut run.nodes {
                    if node.state == WorkflowNodeState::Pending {
                        node.state = WorkflowNodeState::Cancelled;
                    }
                }
            } else if !interrupted && !stopped {
                for (index, attempts) in session_attempts.iter_mut().enumerate() {
                    if workers.len() >= worker_limit {
                        break;
                    }
                    let state = &run.nodes[index];
                    if state.state != WorkflowNodeState::Pending
                        || retry_at
                            .get(&index)
                            .is_some_and(|deadline| *deadline > Instant::now())
                    {
                        continue;
                    }
                    let node = run
                        .definition
                        .nodes
                        .iter()
                        .find(|node| node.id == state.node_id)
                        .ok_or_else(|| invalid("An action is missing from the saved workflow."))?;
                    let predecessors_done = predecessors_terminal(run, &node.id);
                    let active = activated(run, node);
                    let failed_fast = node.join == WorkflowJoin::FailFast
                        && run.definition.edges.iter().any(|edge| {
                            edge.target == node.id
                                && run.nodes.iter().any(|previous| {
                                    previous.node_id == edge.source
                                        && previous.state == WorkflowNodeState::Failed
                                })
                        });
                    if !predecessors_done
                        && !failed_fast
                        && !(node.join == WorkflowJoin::AnySuccess
                            && active
                            && expressions::enabled(node, &expressions::context(run, &node.id))
                                .unwrap_or(false))
                    {
                        continue;
                    }
                    if !active || failed_fast {
                        run.nodes[index].state = WorkflowNodeState::Skipped;
                        run.nodes[index].finished_at = Some(now());
                        self.checkpoint_workflow(run)?;
                        continue;
                    }
                    let key = concurrency_key(&node.action);
                    if key.is_some_and(|key| active_keys.contains(key))
                        || node
                            .concurrency_key
                            .as_ref()
                            .is_some_and(|key| active_custom_keys.contains(key))
                    {
                        continue;
                    }
                    active_keys.extend(key);
                    active_custom_keys.extend(node.concurrency_key.clone());
                    let node = node.clone();
                    retry_at.remove(&index);
                    *attempts += 1;
                    let state = &mut run.nodes[index];
                    state.state = WorkflowNodeState::Running;
                    state.attempts += 1;
                    state.started_at = Some(now());
                    state.finished_at = None;
                    state.error_code = None;
                    state.output = None;
                    self.checkpoint_workflow(run)?;
                    let snapshot = run.clone();
                    workers.push(async move {
                        let result = self
                            .execute_timed_workflow_node(&snapshot, &node, cancelled)
                            .await;
                        (index, key, node, result)
                    });
                }
            }

            let retry_deadline = (!interrupted
                && !stopped
                && !cancelled.load(Ordering::Relaxed)
                && workers.len() < worker_limit)
                .then(|| {
                    retry_at
                        .values()
                        .copied()
                        .filter(|deadline| *deadline > Instant::now())
                        .min()
                })
                .flatten();
            let outcome = match (workers.is_empty(), retry_deadline) {
                (true, None) => {
                    if !interrupted
                        && !stopped
                        && !cancelled.load(Ordering::Relaxed)
                        && run.nodes.iter().any(|state| {
                            state.state == WorkflowNodeState::Pending
                                && predecessors_terminal(run, &state.node_id)
                        })
                    {
                        continue;
                    }
                    break;
                }
                (true, Some(deadline)) => {
                    sleep_until(deadline.min(Instant::now() + Duration::from_millis(100))).await;
                    continue;
                }
                (false, Some(deadline)) => tokio::select! {
                    outcome = workers.next() => outcome,
                    () = sleep_until(deadline) => continue,
                },
                (false, None) => workers.next().await,
            };
            let Some((index, key, node, outcome)) = outcome else {
                break;
            };
            if let Some(key) = key {
                active_keys.remove(key);
            }
            if let Some(key) = &node.concurrency_key {
                active_custom_keys.remove(key);
            }
            run.nodes[index].finished_at = Some(now());
            match outcome {
                Ok(output) => {
                    run.nodes[index].state = if output.is_some() {
                        WorkflowNodeState::Succeeded
                    } else {
                        WorkflowNodeState::Skipped
                    };
                    run.nodes[index].output = output;
                    self.checkpoint_workflow(run)?;
                }
                Err(error) => {
                    if matches!(node.action, WorkflowAction::DownloadResources { .. }) {
                        run.nodes[index].output = Some(WorkflowOutput {
                            value: self.workflow_download_output(&run.id, &node.id)?,
                        });
                    }
                    run.nodes[index].state = if error.code == "workflow_timeout"
                        && !cancellation_is_terminal(&node.action)
                    {
                        interrupted = true;
                        WorkflowNodeState::Interrupted
                    } else if error.code == "cancelled" {
                        if cancellation_is_terminal(&node.action) {
                            WorkflowNodeState::Cancelled
                        } else {
                            interrupted = true;
                            WorkflowNodeState::Interrupted
                        }
                    } else {
                        WorkflowNodeState::Failed
                    };
                    run.nodes[index].error_code = Some(error.code.clone());
                    if error.retryable
                        && session_attempts[index] < node.max_attempts
                        && !cancelled.load(Ordering::Relaxed)
                    {
                        let state = &mut run.nodes[index];
                        if let Some(attempt) = state.history.last_mut() {
                            attempt.state = state.state;
                            attempt.finished_at = state.finished_at.take();
                            attempt.error_code = state.error_code.take();
                        }
                        state.state = WorkflowNodeState::Pending;
                        let backoff = node
                            .timing
                            .as_ref()
                            .and_then(|timing| timing.retry_backoff)
                            .unwrap_or(1.0);
                        let delay = f64::from(node.retry_delay_seconds)
                            * backoff.powi(session_attempts[index].saturating_sub(1) as i32);
                        retry_at.insert(index, Instant::now() + Duration::from_secs_f64(delay));
                    } else if run.nodes[index].state == WorkflowNodeState::Failed
                        && node.fail_policy == Some(WorkflowFailPolicy::Stop)
                    {
                        stopped = true;
                    }
                    self.checkpoint_workflow(run)?;
                }
            }
        }
        run.state = if run
            .nodes
            .iter()
            .any(|n| n.state == WorkflowNodeState::Interrupted)
        {
            WorkflowRunState::Interrupted
        } else if run
            .nodes
            .iter()
            .zip(&run.definition.nodes)
            .any(|(state, node)| {
                state.state == WorkflowNodeState::Failed
                    && node.fail_policy != Some(WorkflowFailPolicy::Ignore)
            })
        {
            WorkflowRunState::Failed
        } else if cancelled.load(Ordering::Relaxed)
            || run
                .nodes
                .iter()
                .any(|n| n.state == WorkflowNodeState::Cancelled)
        {
            WorkflowRunState::Cancelled
        } else {
            WorkflowRunState::Completed
        };
        run.finished_at = Some(now());
        self.checkpoint_workflow(run)?;
        Ok(())
    }
    fn checkpoint_workflow(&self, run: &mut WorkflowRun) -> Result<()> {
        for node in &mut run.nodes {
            if node.state == WorkflowNodeState::Running
                && node
                    .history
                    .last()
                    .is_none_or(|attempt| attempt.attempt != node.attempts)
            {
                node.history.push(WorkflowAttempt {
                    attempt: node.attempts,
                    state: node.state,
                    started_at: node.started_at.clone(),
                    finished_at: None,
                    error_code: None,
                });
            }
            if let Some(attempt) = node.history.last_mut() {
                if attempt.state == WorkflowNodeState::Running {
                    attempt.state = node.state;
                    attempt.finished_at = node.finished_at.clone();
                    attempt.error_code = node.error_code.clone();
                }
            }
        }
        self.db
            .store_workflow_run(run, false, None, None, None, None)?;
        self.emit("workflows", "Workflow progress");
        Ok(())
    }
    async fn execute_timed_workflow_node(
        self: &Arc<Self>,
        run: &WorkflowRun,
        node: &WorkflowNode,
        cancelled: &Arc<AtomicBool>,
    ) -> Result<Option<WorkflowOutput>> {
        use tokio::time::{interval, sleep, Duration};
        let Some(seconds) = node
            .timing
            .as_ref()
            .and_then(|timing| timing.timeout_seconds)
        else {
            return self.execute_workflow_node(run, node, cancelled).await;
        };
        let flag = Arc::new(AtomicBool::new(cancelled.load(Ordering::Relaxed)));
        let execution = self.execute_workflow_node(run, node, &flag);
        let deadline = sleep(Duration::from_secs(seconds.into()));
        tokio::pin!(execution, deadline);
        let mut check_cancelled = interval(Duration::from_millis(100));
        loop {
            tokio::select! {
                biased;
                outcome = &mut execution => return outcome,
                _ = &mut deadline => {
                    flag.store(true, Ordering::Relaxed);
                    let _ = execution.await;
                    if cancelled.load(Ordering::Relaxed) {
                        return Err(AppError::new("cancelled", "Workflow action cancelled."));
                    }
                    let message = "The workflow action reached its time limit.";
                    return Err(if cancellation_is_terminal(&node.action) {
                        AppError::retryable("workflow_timeout", message)
                    } else {
                        AppError::new("workflow_timeout", message)
                    });
                }
                _ = check_cancelled.tick() => {
                    if cancelled.load(Ordering::Relaxed) {
                        flag.store(true, Ordering::Relaxed);
                    }
                }
            }
        }
    }

    async fn execute_workflow_node(
        self: &Arc<Self>,
        run: &WorkflowRun,
        node: &WorkflowNode,
        cancelled: &Arc<AtomicBool>,
    ) -> Result<Option<WorkflowOutput>> {
        let context = expressions::context(run, &node.id);
        if !expressions::enabled(node, &context)? {
            return Ok(None);
        }
        let action = expressions::action(node, &context)?;
        let value = match &action {
            WorkflowAction::SearchResources { request } => {
                self.search_workflow_resources(&run.id, request, cancelled)
                    .await?
            }
            WorkflowAction::FilterResources { resources, filter } => {
                self.filter_workflow_resources(&run.id, &node.id, resources, filter, cancelled)
                    .await?
            }
            WorkflowAction::DownloadResources { resources, policy } => {
                self.download_workflow_resources(&run.id, &node.id, resources, policy, cancelled)
                    .await?
            }
            WorkflowAction::FetchMedia {
                request,
                max_pages,
                max_items,
            } => {
                self.fetch_workflow_media(request, *max_pages, *max_items, cancelled)
                    .await?
            }
            WorkflowAction::FetchMediaCharts { charts } => {
                self.fetch_workflow_charts(charts, cancelled).await?
            }
            WorkflowAction::FilterMedia { medias, filter } => {
                media::filter(medias, filter, cancelled)?
            }
            WorkflowAction::AddSubscriptions { medias, policy } => serde_json::to_value(
                self.add_workflow_subscriptions(medias, policy, cancelled)
                    .await?,
            )?,
            WorkflowAction::SearchSubscriptions => {
                self.run_subscriptions(true).await?;
                serde_json::json!({"completed":true})
            }
            WorkflowAction::ProcessRss => {
                self.run_rss(true).await?;
                serde_json::json!({"completed":true})
            }
            WorkflowAction::FetchRss {
                feed_id,
                max_items,
                match_media,
                request,
            } => {
                Box::pin(self.fetch_workflow_rss(
                    &run.id,
                    feed_id,
                    *max_items,
                    *match_media,
                    request,
                    cancelled,
                ))
                .await?
            }
            WorkflowAction::ReconcileDownloads => {
                serde_json::to_value(self.reconcile_downloads().await?)?
            }
            WorkflowAction::FetchDownloads {
                task_ids,
                wait_seconds,
            } => {
                self.fetch_workflow_downloads(task_ids, *wait_seconds, None, cancelled)
                    .await?
            }
            WorkflowAction::OrganizeDownloads { task_ids } => {
                self.organize_workflow_downloads(task_ids, cancelled)
                    .await?
            }
            WorkflowAction::AwaitDownloads {
                task_ids,
                wait_seconds,
            } => {
                let status = self
                    .fetch_workflow_downloads(
                        task_ids,
                        *wait_seconds,
                        node.timing
                            .as_ref()
                            .and_then(|timing| timing.poll_interval_seconds),
                        cancelled,
                    )
                    .await?;
                if status["all_completed"] != true {
                    return Err(AppError::retryable(
                        "workflow_downloads_incomplete",
                        "Some selected downloads have not completed.",
                    ));
                }
                status
            }
            WorkflowAction::OrganizeIntake { entries } => {
                self.organize_workflow_intake(entries, cancelled).await?
            }
            WorkflowAction::TransferStorage {
                reviews: Some(reviews),
                ..
            } => {
                Box::pin(self.transfer_workflow_storage_batch(
                    &run.id,
                    &node.id,
                    reviews,
                    &[],
                    None,
                    cancelled,
                ))
                .await?
            }
            WorkflowAction::TransferStorage { review, .. } => {
                let review = review.clone().ok_or_else(|| {
                    AppError::new("workflow_input", "Provide a reviewed storage transfer.")
                })?;
                let (job, worker) =
                    Box::pin(self.start_storage_transfer(review, Some(cancelled.clone()))).await?;
                worker
                    .await
                    .map_err(|_| AppError::new("internal", "The transfer worker stopped."))??;
                serde_json::json!({"job_id": job.id})
            }
            WorkflowAction::ScanStorage { request } => {
                let request = request.as_ref().ok_or_else(|| {
                    AppError::new("workflow_input", "Choose a storage folder to scan.")
                })?;
                Box::pin(self.scan_workflow_storage(request, cancelled)).await?
            }
            WorkflowAction::ScanStorageChanges { request } => {
                let request = request.as_ref().ok_or_else(|| {
                    AppError::new("workflow_input", "Choose a storage folder to monitor.")
                })?;
                Box::pin(self.scan_workflow_storage_changes(run, &node.id, request, cancelled))
                    .await?
            }
            WorkflowAction::RecognizeStorage { files } => {
                Box::pin(self.recognize_workflow_storage(&run.id, files, cancelled)).await?
            }
            WorkflowAction::PreviewStorageOrganization { files, target } => {
                let target = target.as_ref().ok_or_else(|| {
                    AppError::new("workflow_input", "Choose an organization destination.")
                })?;
                Box::pin(
                    self.preview_workflow_storage_organization(&run.id, files, target, cancelled),
                )
                .await?
            }
            WorkflowAction::OrganizeStorage { files, target } => {
                let default_target = crate::storage_browser::StorageListRequest {
                    root_id: "library".into(),
                    path: String::new(),
                    show_hidden: false,
                };
                let target = target.as_ref().unwrap_or(&default_target);
                Box::pin(
                    self.organize_workflow_storage(&run.id, &node.id, files, target, cancelled),
                )
                .await?
            }
            WorkflowAction::ScrapeWebdav { files, artwork } => {
                Box::pin(self.scrape_workflow_storage(&run.id, files, *artwork, cancelled)).await?
            }
            WorkflowAction::ScrapeLibraryFiles { batch_id, item_ids } => {
                let batch = Box::pin(self.execute_scrape_batch_with_cancel(
                    batch_id,
                    item_ids.clone(),
                    Some(cancelled.clone()),
                ))
                .await?;
                let mut scraped = Vec::new();
                let mut failed = Vec::new();
                for entry in batch
                    .entries
                    .into_iter()
                    .filter(|entry| item_ids.contains(&entry.item_id))
                {
                    if entry.result.is_some() {
                        scraped.push(entry.item_id);
                    } else if let Some(error) = entry.error {
                        failed.push(
                            serde_json::json!({"item_id": entry.item_id, "code": error.code}),
                        );
                    }
                }
                if scraped.is_empty() && !failed.is_empty() {
                    return Err(AppError::new(
                        "scrape_batch_incomplete",
                        "The selected files need review.",
                    ));
                }
                serde_json::json!({"batch_id": batch.id, "item_ids": scraped, "failed": failed})
            }
            WorkflowAction::ScanLibrary => serde_json::to_value(self.scan_library().await?)?,
            WorkflowAction::RefreshMediaServer => {
                self.refresh_library().await?;
                serde_json::json!({"completed":true})
            }
            WorkflowAction::Notify { message } => {
                self.notify("info", message)?;
                serde_json::json!({"message":message})
            }
            WorkflowAction::NotifyWorkflowResult { channel_ids } => {
                self.queue_workflow_result(run, node, Some(channel_ids), cancelled)?
            }
            WorkflowAction::NotifyWorkflowDefault => {
                self.queue_workflow_result(run, node, None, cancelled)?
            }
            WorkflowAction::Note { text } => serde_json::json!({"note": text}),
            WorkflowAction::Wait { seconds } => {
                cancellable_wait(*seconds, cancelled).await?;
                serde_json::json!({"seconds":seconds})
            }
            WorkflowAction::InvokePlugin {
                plugin_id,
                method,
                params,
            } => {
                self.invoke_plugin(plugin_id, method, params.clone())
                    .await?
            }
        };
        expressions::check_output(&value)?;
        Ok(Some(WorkflowOutput { value }))
    }
}
fn concurrency_key(action: &WorkflowAction) -> Option<&'static str> {
    match action {
        WorkflowAction::DownloadResources { .. }
        | WorkflowAction::SearchSubscriptions
        | WorkflowAction::ProcessRss
        | WorkflowAction::ReconcileDownloads
        | WorkflowAction::AddSubscriptions { .. } => Some("acquisition"),
        WorkflowAction::OrganizeDownloads { .. }
        | WorkflowAction::OrganizeIntake { .. }
        | WorkflowAction::TransferStorage { .. }
        | WorkflowAction::OrganizeStorage { .. }
        | WorkflowAction::ScrapeWebdav { .. }
        | WorkflowAction::ScrapeLibraryFiles { .. }
        | WorkflowAction::ScanLibrary => Some("storage"),
        WorkflowAction::RefreshMediaServer => Some("refresh"),
        WorkflowAction::Notify { .. }
        | WorkflowAction::NotifyWorkflowResult { .. }
        | WorkflowAction::NotifyWorkflowDefault => Some("notification"),
        WorkflowAction::InvokePlugin { .. } => Some("plugin"),
        _ => None,
    }
}

fn cancellation_is_terminal(action: &WorkflowAction) -> bool {
    matches!(
        action,
        WorkflowAction::Wait { .. }
            | WorkflowAction::FetchMedia { .. }
            | WorkflowAction::FetchMediaCharts { .. }
            | WorkflowAction::FilterMedia { .. }
            | WorkflowAction::SearchResources { .. }
            | WorkflowAction::FilterResources { .. }
            | WorkflowAction::AddSubscriptions { .. }
            | WorkflowAction::ScanStorage { .. }
            | WorkflowAction::ScanStorageChanges { .. }
            | WorkflowAction::RecognizeStorage { .. }
            | WorkflowAction::PreviewStorageOrganization { .. }
            | WorkflowAction::FetchDownloads { .. }
            | WorkflowAction::AwaitDownloads { .. }
            | WorkflowAction::FetchRss { .. }
    )
}

pub(crate) fn ancestors(definition: &Workflow, node_id: &str) -> HashSet<String> {
    let mut ancestors = HashSet::new();
    let mut pending = vec![node_id];
    while let Some(id) = pending.pop() {
        for edge in definition.edges.iter().filter(|edge| edge.target == id) {
            if ancestors.insert(edge.source.clone()) {
                pending.push(&edge.source);
            }
        }
    }
    ancestors
}
fn predecessors_terminal(run: &WorkflowRun, id: &str) -> bool {
    run.definition
        .edges
        .iter()
        .filter(|edge| edge.target == id)
        .all(|edge| {
            run.nodes
                .iter()
                .find(|n| n.node_id == edge.source)
                .is_some_and(|n| {
                    !matches!(
                        n.state,
                        WorkflowNodeState::Pending
                            | WorkflowNodeState::Running
                            | WorkflowNodeState::Interrupted
                    )
                })
        })
}
fn activated(run: &WorkflowRun, node: &WorkflowNode) -> bool {
    let incoming: Vec<_> = run
        .definition
        .edges
        .iter()
        .filter(|edge| edge.target == node.id)
        .collect();
    if incoming.is_empty() {
        return true;
    }
    let matches = |edge: &&WorkflowEdge| {
        let Some(state) = run
            .nodes
            .iter()
            .find(|n| n.node_id == edge.source)
            .map(|node| node.state)
        else {
            return false;
        };
        match edge.condition {
            WorkflowCondition::Success => state == WorkflowNodeState::Succeeded,
            WorkflowCondition::Failure => state == WorkflowNodeState::Failed,
            WorkflowCondition::Always => matches!(
                state,
                WorkflowNodeState::Succeeded | WorkflowNodeState::Failed
            ),
        }
    };
    match node.join {
        WorkflowJoin::All | WorkflowJoin::FailFast => incoming.iter().all(matches),
        WorkflowJoin::Any | WorkflowJoin::AnySuccess => incoming.iter().any(matches),
        WorkflowJoin::AllDone => true,
    }
}
async fn cancellable_wait(seconds: u32, cancelled: &AtomicBool) -> Result<()> {
    for _ in 0..seconds * 10 {
        if cancelled.load(Ordering::Relaxed) {
            return Err(AppError::new("cancelled", "Workflow cancelled."));
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    Ok(())
}
