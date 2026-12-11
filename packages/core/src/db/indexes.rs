//! Secondary index maintenance for document writes.
use super::{keys, WriteTxn};
use crate::{models::*, Result};
use serde_json::Value;

pub fn on_put(
    tx: &mut WriteTxn,
    collection: &str,
    id: &str,
    previous: Option<&[u8]>,
    encoded: &[u8],
) -> Result<()> {
    if let Some(prev) = previous {
        clear_indexes(tx, collection, id, prev)?;
    }
    write_indexes(tx, collection, id, encoded)
}

pub fn on_delete(
    tx: &mut WriteTxn,
    collection: &str,
    id: &str,
    previous: Option<&[u8]>,
) -> Result<()> {
    if let Some(prev) = previous {
        clear_indexes(tx, collection, id, prev)?;
    }
    Ok(())
}

fn write_indexes(tx: &mut WriteTxn, collection: &str, id: &str, encoded: &[u8]) -> Result<()> {
    match collection {
        "subscription_acquisitions" => {
            let record: SubscriptionAcquisition = serde_json::from_slice(encoded)?;
            tx.idx_put(
                keys::idx_acq_media(&record.media_kind, record.media_id, id),
                id.as_bytes(),
            );
            if let Some(task_id) = &record.download_task_id {
                tx.idx_put(keys::idx_acq_task(task_id, id), id.as_bytes());
            }
        }
        "download_tasks" => {
            let task: DownloadTask = serde_json::from_slice(encoded)?;
            if !crate::downloads::terminal(task.state) {
                tx.idx_put(keys::idx_dl_release(&task.release_id, id), id.as_bytes());
            }
            if let (Some(conn), Some(hash)) = (&task.connection_key, &task.torrent_hash) {
                tx.idx_put(format!("dl/conn/{conn}/{hash}/{id}"), id.as_bytes());
            }
        }
        "sites" => {
            let value: Value = serde_json::from_slice(encoded)?;
            let enabled = value
                .pointer("/config/enabled")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            tx.idx_put(
                format!("site/enabled/{}/{id}", u8::from(enabled)),
                id.as_bytes(),
            );
        }
        "notification_deliveries" => {
            let delivery: NotificationDelivery = serde_json::from_slice(encoded)?;
            let state = serde_json::to_string(&delivery.state)?;
            tx.idx_put(
                format!("notif/due/{state}/{}/{id}", delivery.next_attempt_at),
                id.as_bytes(),
            );
        }
        "library" | "library_files" => {
            let value: Value = serde_json::from_slice(encoded)?;
            if let Some(path) = value.get("path").and_then(|v| v.as_str()) {
                tx.idx_put(format!("lib/path/{path}"), id.as_bytes());
            }
        }
        "workflow_runs" => {
            let value: Value = serde_json::from_slice(encoded)?;
            let workflow_id = value
                .get("workflow_id")
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            let state = value.get("state").and_then(|v| v.as_str()).unwrap_or("");
            let created = value
                .get("created_at")
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            if matches!(state, "queued" | "running" | "failed" | "interrupted") {
                tx.idx_put(format!("wf/active/{workflow_id}"), id.as_bytes());
            }
            tx.idx_put(
                format!("wf/hist/{workflow_id}/{created}/{id}"),
                id.as_bytes(),
            );
        }
        "subscription_history" => {
            let value: Value = serde_json::from_slice(encoded)?;
            let completed = value
                .pointer("/completed_at")
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            let kind = value
                .pointer("/subscription/media/kind")
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            let media_id = value
                .pointer("/subscription/media/id")
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            let title = value
                .pointer("/subscription/media/title")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_lowercase();
            tx.idx_put(format!("hist/time/{completed}/{id}"), id.as_bytes());
            tx.idx_put(
                format!("hist/media/{kind}/{media_id}/{completed}/{id}"),
                id.as_bytes(),
            );
            tx.idx_put(
                format!("hist/title/{title}/{completed}/{id}"),
                id.as_bytes(),
            );
        }
        "subscriptions" => {
            let value: Value = serde_json::from_slice(encoded)?;
            let kind = value
                .pointer("/media/kind")
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            let media_id = value
                .pointer("/media/id")
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            let season = value
                .get("season")
                .and_then(|v| v.as_u64())
                .map(|n| n.to_string())
                .unwrap_or_else(|| "_".into());
            let group = value
                .pointer("/media/episode_group")
                .and_then(|v| v.as_str())
                .unwrap_or("_");
            tx.idx_put(
                format!("sub/identity/{kind}/{media_id}/{season}/{group}"),
                id.as_bytes(),
            );
        }
        _ => {}
    }
    Ok(())
}

fn clear_indexes(tx: &mut WriteTxn, collection: &str, id: &str, previous: &[u8]) -> Result<()> {
    match collection {
        "subscription_acquisitions" => {
            let record: SubscriptionAcquisition = serde_json::from_slice(previous)?;
            tx.idx_remove(keys::idx_acq_media(&record.media_kind, record.media_id, id));
            if let Some(task_id) = &record.download_task_id {
                tx.idx_remove(keys::idx_acq_task(task_id, id));
            }
        }
        "download_tasks" => {
            let task: DownloadTask = serde_json::from_slice(previous)?;
            tx.idx_remove(keys::idx_dl_release(&task.release_id, id));
            if let (Some(conn), Some(hash)) = (&task.connection_key, &task.torrent_hash) {
                tx.idx_remove(format!("dl/conn/{conn}/{hash}/{id}"));
            }
        }
        "sites" => {
            let value: Value = serde_json::from_slice(previous)?;
            let enabled = value
                .pointer("/config/enabled")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            tx.idx_remove(format!("site/enabled/{}/{id}", u8::from(enabled)));
        }
        "notification_deliveries" => {
            let delivery: NotificationDelivery = serde_json::from_slice(previous)?;
            let state = serde_json::to_string(&delivery.state)?;
            tx.idx_remove(format!(
                "notif/due/{state}/{}/{id}",
                delivery.next_attempt_at
            ));
        }
        "library" | "library_files" => {
            let value: Value = serde_json::from_slice(previous)?;
            if let Some(path) = value.get("path").and_then(|v| v.as_str()) {
                tx.idx_remove(format!("lib/path/{path}"));
            }
        }
        "workflow_runs" => {
            let value: Value = serde_json::from_slice(previous)?;
            let workflow_id = value
                .get("workflow_id")
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            let created = value
                .get("created_at")
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            tx.idx_remove(format!("wf/active/{workflow_id}"));
            tx.idx_remove(format!("wf/hist/{workflow_id}/{created}/{id}"));
        }
        "subscription_history" => {
            let value: Value = serde_json::from_slice(previous)?;
            let completed = value
                .pointer("/completed_at")
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            let kind = value
                .pointer("/subscription/media/kind")
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            let media_id = value
                .pointer("/subscription/media/id")
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            let title = value
                .pointer("/subscription/media/title")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_lowercase();
            tx.idx_remove(format!("hist/time/{completed}/{id}"));
            tx.idx_remove(format!("hist/media/{kind}/{media_id}/{completed}/{id}"));
            tx.idx_remove(format!("hist/title/{title}/{completed}/{id}"));
        }
        "subscriptions" => {
            let value: Value = serde_json::from_slice(previous)?;
            let kind = value
                .pointer("/media/kind")
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            let media_id = value
                .pointer("/media/id")
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            let season = value
                .get("season")
                .and_then(|v| v.as_u64())
                .map(|n| n.to_string())
                .unwrap_or_else(|| "_".into());
            let group = value
                .pointer("/media/episode_group")
                .and_then(|v| v.as_str())
                .unwrap_or("_");
            tx.idx_remove(format!("sub/identity/{kind}/{media_id}/{season}/{group}"));
        }
        _ => {}
    }
    Ok(())
}
