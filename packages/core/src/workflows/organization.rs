use super::{invalid, valid_id};
use crate::{
    intake::{IntakeExecuteRequest, IntakeRevisionRequest, IntakeState},
    models::{DownloadTask, DownloadTaskState, OrganizationFileKind, WorkflowAction},
    AppError, Engine, Result,
};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

pub(super) fn validate(action: &WorkflowAction) -> Result<()> {
    if matches!(action, WorkflowAction::RecognizeStorage { files } | WorkflowAction::ScrapeWebdav { files, .. } | WorkflowAction::PreviewStorageOrganization { files, .. } | WorkflowAction::OrganizeStorage { files, .. } if files.len() > 100)
    {
        return Err(invalid("Select up to 100 files to identify."));
    }
    if let WorkflowAction::OrganizeDownloads { task_ids }
    | WorkflowAction::FetchDownloads { task_ids, .. }
    | WorkflowAction::AwaitDownloads { task_ids, .. } = action
    {
        let mut unique = HashSet::new();
        if task_ids.len() > 100
            || task_ids
                .iter()
                .any(|id| !valid_id(id) || !unique.insert(id))
        {
            return Err(invalid("Select up to 100 distinct download task IDs."));
        }
    }
    if matches!(action, WorkflowAction::FetchDownloads { wait_seconds, .. } | WorkflowAction::AwaitDownloads { wait_seconds, .. } if *wait_seconds > 3600)
    {
        return Err(invalid(
            "Wait up to 3,600 seconds for the selected downloads.",
        ));
    }
    if let WorkflowAction::OrganizeIntake { entries } = action {
        let mut unique = HashSet::new();
        if entries.len() > 100
            || entries.iter().any(|entry| {
                !valid_id(&entry.id) || !valid_id(&entry.revision) || !unique.insert(&entry.id)
            })
        {
            return Err(invalid(
                "Select up to 100 distinct reviewed intake entries.",
            ));
        }
    }
    if let WorkflowAction::TransferStorage {
        review,
        reviews: Some(reviews),
    } = action
    {
        let mut unique = HashSet::new();
        if review.is_some()
            || reviews.len() > 100
            || reviews.iter().any(|review| {
                let target = &review.request.target;
                !unique.insert((
                    &target.root_id,
                    target
                        .directory
                        .split('/')
                        .filter(|part| !part.is_empty())
                        .collect::<Vec<_>>()
                        .join("/")
                        .to_lowercase(),
                    target.name.to_lowercase(),
                ))
            })
        {
            return Err(invalid(
                "Provide one review or up to 100 reviews with distinct destinations.",
            ));
        }
    }
    Ok(())
}

impl Engine {
    pub(super) async fn fetch_workflow_downloads(
        &self,
        task_ids: &[String],
        wait_seconds: u32,
        poll_interval_seconds: Option<f64>,
        cancelled: &AtomicBool,
    ) -> Result<Value> {
        let deadline =
            tokio::time::Instant::now() + std::time::Duration::from_secs(wait_seconds.into());
        loop {
            if cancelled.load(Ordering::Relaxed) {
                return Err(AppError::new("cancelled", "Workflow cancelled."));
            }
            let mut completed = Vec::new();
            let mut downloads = Vec::new();
            let mut can_progress = false;
            for task_id in task_ids {
                let task = self.db.get::<DownloadTask>("download_tasks", task_id)?;
                let Some(task) = task else {
                    downloads.push(
                        json!({"task_id": task_id, "state": "not_found", "completed": false}),
                    );
                    continue;
                };
                let done = task.state == DownloadTaskState::Completed;
                if done {
                    completed.push(task_id);
                }
                can_progress |= matches!(
                    task.state,
                    DownloadTaskState::Submitting
                        | DownloadTaskState::Awaiting
                        | DownloadTaskState::Downloading
                        | DownloadTaskState::Paused
                        | DownloadTaskState::Checking
                        | DownloadTaskState::Moving
                );
                downloads.push(json!({
                    "task_id": task_id,
                    "state": task.state,
                    "progress": task.progress,
                    "completed": done,
                    "downloader_id": task.downloader_id,
                    "content_path": task.content_path,
                }));
            }
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if !can_progress || remaining.is_zero() {
                return Ok(
                    json!({"downloads": downloads, "task_ids": completed, "all_completed": completed.len() == task_ids.len()}),
                );
            }
            let poll = std::time::Duration::from_secs_f64(poll_interval_seconds.unwrap_or(0.25));
            let until = tokio::time::Instant::now() + remaining.min(poll);
            while tokio::time::Instant::now() < until {
                if cancelled.load(Ordering::Relaxed) {
                    return Err(AppError::new("cancelled", "Workflow cancelled."));
                }
                let check = tokio::time::Instant::now() + std::time::Duration::from_millis(250);
                tokio::time::sleep_until(until.min(check)).await;
            }
        }
    }

    pub(super) async fn organize_workflow_intake(
        self: &Arc<Self>,
        entries: &[IntakeRevisionRequest],
        cancelled: &Arc<AtomicBool>,
    ) -> Result<Value> {
        let mut organized = Vec::new();
        let mut skipped = Vec::new();
        let mut failed = Vec::new();
        let mut first_error = None;
        for entry in entries {
            if cancelled.load(Ordering::Relaxed) {
                return Err(AppError::new("cancelled", "Workflow cancelled."));
            }
            let result = async {
                if self.intake_entry(&entry.id)?.state == IntakeState::Completed {
                    return Ok(None);
                }
                let (job, worker) = self.start_intake_execution(
                    IntakeExecuteRequest {
                        id: entry.id.clone(),
                        revision: entry.revision.clone(),
                        confirmed: true,
                    },
                    cancelled.clone(),
                )?;
                worker.await.map_err(|_| {
                    AppError::new("intake_interrupted", "Intake execution was interrupted.")
                })??;
                Ok::<_, AppError>(Some(job.id))
            }
            .await;
            match result {
                Ok(Some(job_id)) => organized.push(json!({"entry_id": entry.id, "job_id": job_id})),
                Ok(None) => skipped.push(&entry.id),
                Err(error) if error.code == "cancelled" => return Err(error),
                Err(error) => {
                    failed.push(json!({"entry_id": entry.id, "code": error.code}));
                    first_error.get_or_insert(error);
                }
            }
        }
        if organized.is_empty() {
            if let Some(error) = first_error {
                return Err(error);
            }
        }
        Ok(json!({"organized": organized, "skipped_entry_ids": skipped, "failed": failed}))
    }

    pub(super) async fn organize_workflow_downloads(
        self: &Arc<Self>,
        task_ids: &[String],
        cancelled: &Arc<AtomicBool>,
    ) -> Result<Value> {
        let mut organized = Vec::new();
        let mut skipped = Vec::new();
        let mut failed = Vec::new();
        let mut first_error = None;
        let mut files = Vec::new();
        let mut files_omitted = 0;
        let mut seen = HashSet::new();
        for task_id in task_ids {
            if cancelled.load(Ordering::Relaxed) {
                return Err(AppError::new("cancelled", "Workflow cancelled."));
            }
            let task = self.db.get::<DownloadTask>("download_tasks", task_id)?;
            let result = async {
                let task = task.ok_or_else(|| {
                    AppError::new("not_found", "A selected download task no longer exists.")
                })?;
                if task.state != DownloadTaskState::Completed || task.organized_at.is_some() {
                    return Ok(None);
                }
                if task.connection_key.as_ref() != Some(&self.task_downloader(&task)?.key()?) {
                    return Err(AppError::new(
                        "postprocess_download",
                        "Reconcile the original downloader before organizing this task.",
                    ));
                }
                let plan = Box::pin(self.preview_completed_download(&task, cancelled)).await?;
                let job = self
                    .execute_organization_with_cancel(&plan.id, Some(cancelled.clone()))
                    .await?;
                Ok(Some((job, plan)))
            }
            .await;
            let (job, plan) = match result {
                Ok(Some(completed)) => completed,
                Ok(None) => {
                    skipped.push(task_id);
                    continue;
                }
                Err(error) if error.code == "cancelled" => return Err(error),
                Err(error) => {
                    failed.push(json!({"task_id": task_id, "code": error.code}));
                    first_error.get_or_insert(error);
                    continue;
                }
            };
            organized.push(json!({"task_id": task_id, "job_id": job.id}));
            for entry in plan.entries.into_iter().filter(|entry| {
                entry.kind == OrganizationFileKind::Video && seen.insert(entry.destination.clone())
            }) {
                if files.len() < 100 {
                    if let Ok(file) = self.resolve_scrape_file("local", &entry.destination).await {
                        files.push(file);
                        continue;
                    }
                }
                files_omitted += 1;
            }
        }
        if organized.is_empty() {
            if let Some(error) = first_error {
                return Err(error);
            }
        }
        let mut output = json!({
            "organized": organized,
            "skipped_task_ids": skipped,
            "failed": failed,
            "files": files,
            "files_omitted": files_omitted,
        });
        while super::expressions::check_output(&output).is_err() {
            let Some(files) = output["files"].as_array_mut() else {
                break;
            };
            if files.pop().is_none() {
                break;
            }
            files_omitted += 1;
            output["files_omitted"] = json!(files_omitted);
        }
        Ok(output)
    }
}
