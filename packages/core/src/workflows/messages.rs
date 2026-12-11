use super::{invalid, valid_id};
use crate::{
    models::*, notifications::enqueue_notification, service::now, AppError, Engine, Result,
};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    sync::atomic::{AtomicBool, Ordering},
};

pub(super) fn validate(action: &WorkflowAction) -> Result<()> {
    if matches!(action, WorkflowAction::Note { text } if text.len() > 4000) {
        return Err(invalid("Use up to 4,000 bytes for a workflow note."));
    }
    if let WorkflowAction::NotifyWorkflowResult { channel_ids } = action {
        let mut unique = HashSet::new();
        if channel_ids.len() > 16
            || channel_ids
                .iter()
                .any(|id| !valid_id(id) || !unique.insert(id))
        {
            return Err(invalid("Select up to 16 distinct notification channels."));
        }
    }
    Ok(())
}

impl Engine {
    pub(super) fn queue_workflow_result(
        &self,
        run: &WorkflowRun,
        node: &WorkflowNode,
        channel_ids: Option<&[String]>,
        cancelled: &AtomicBool,
    ) -> Result<Value> {
        let notification_id = format!("workflow:{}:{}", run.id, node.id);
        let queued = self.db.write_once(|tx| {
            if cancelled.load(Ordering::Relaxed) {
                return Err(AppError::new("cancelled", "Workflow cancelled."));
            }
            if tx.get::<Notification>("notifications", &notification_id)?.is_some() {
                return Ok(false);
            }
            if let Some(channel_ids) = channel_ids {
                if channel_ids.is_empty() {
                    return Err(AppError::new("notification_configuration", "Select at least one enabled notification channel."));
                }
                for id in channel_ids {
                    if !tx.get::<NotificationChannel>("notification_channels", id)?.is_some_and(|channel| channel.config.enabled) {
                        return Err(AppError::new("notification_configuration", "A selected notification channel is missing or disabled."));
                    }
                }
            }
            let chinese = tx.get::<Settings>("settings", "main")?.is_some_and(|settings| matches!(settings.language.as_str(), "zh" | "zh-Hans"));
            let mut succeeded = 0;
            let mut failed = 0;
            let mut skipped = 0;
            let mut pending = 0;
            for state in run.nodes.iter().filter(|state| state.node_id != node.id) {
                match state.state {
                    WorkflowNodeState::Succeeded => succeeded += 1,
                    WorkflowNodeState::Failed | WorkflowNodeState::Interrupted | WorkflowNodeState::Cancelled => failed += 1,
                    WorkflowNodeState::Skipped => skipped += 1,
                    WorkflowNodeState::Pending | WorkflowNodeState::Running => pending += 1,
                }
            }
            let name = &run.definition.name;
            let message = if chinese {
                format!("工作流 {name}\n成功 {succeeded}，失败 {failed}，跳过 {skipped}，待处理 {pending}。")
            } else {
                format!("Workflow {name}\n{succeeded} succeeded, {failed} failed, {skipped} skipped, {pending} pending.")
            };
            let notice = Notification {
                artwork: None,
                id: notification_id.clone(),
                level: if failed == 0 { "info" } else { "warning" }.into(),
                message,
                localized_message: None,
                created_at: now(),
            };
            if let Some(channel_ids) = channel_ids {
                for id in channel_ids {
                    enqueue_notification(tx, &notice, Some(id))?;
                }
            } else {
                enqueue_notification(tx, &notice, None)?;
            }
            Ok(true)
        })?;
        if queued {
            self.notification_wakeup.notify_one();
            self.emit("notifications", "Workflow summary queued");
        }
        Ok(json!({"notification_id": notification_id}))
    }
}
