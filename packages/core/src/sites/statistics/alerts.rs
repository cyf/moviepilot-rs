//! Account publication, notices and event hooks share the caller's write transaction.
use super::SiteAccountSnapshot;
use crate::{
    db::{insert_event, record_payload, WriteTxn},
    models::*,
    notifications::enqueue_notification,
    service::now,
    Result,
};
use serde_json::json;
use sha2::{Digest, Sha256};

fn notice_id(source: &str) -> String {
    let digest = Sha256::digest(source.as_bytes());
    let mut bytes = [0; 16];
    bytes.copy_from_slice(&digest[..16]);
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    uuid::Uuid::from_bytes(bytes).to_string()
}

fn enqueue(
    tx: &mut WriteTxn,
    source: String,
    level: &str,
    message: String,
    descriptor: LocalizedMessage,
) -> Result<bool> {
    let id = notice_id(&source);
    if tx.get_raw("notifications", &id)?.is_some() {
        return Ok(false);
    }
    enqueue_notification(
        tx,
        &Notification {
            artwork: None,
            id,
            level: level.into(),
            message,
            localized_message: Some(descriptor),
            created_at: now(),
        },
        None,
    )?;
    Ok(true)
}

pub(super) fn event(
    tx: &mut WriteTxn,
    job: &str,
    site: Option<&Site>,
    observed_at: &str,
) -> Result<()> {
    let (subject, title) = site
        .map(|site| (site.config.id.as_str(), site.config.name.as_str()))
        .unwrap_or(("*", "All site accounts"));
    let id = format!("site_refreshed:{job}:{subject}");
    insert_event(tx, &id, WorkflowEventKind::SiteRefreshed, subject, title)?;
    record_payload(
        tx,
        &id,
        &json!({"site":{"id":subject,"name":title},"refresh":{"observed_at":observed_at,"batch":site.is_none()}}),
    )
}

pub(super) fn publish(
    tx: &mut WriteTxn,
    job: &str,
    site: &Site,
    snapshot: &SiteAccountSnapshot,
) -> Result<bool> {
    event(tx, job, Some(site), &snapshot.observed_at)?;
    let account = &snapshot.account;
    let mut changed = false;
    let name = &site.config.name;
    let vip = account.level.as_ref().is_some_and(|level| {
        level.to_ascii_lowercase().contains("vip")
            || level.contains("贵宾")
            || level.contains("貴賓")
    });
    if let Some(ratio) = account
        .ratio
        .filter(|ratio| ratio.is_finite() && *ratio >= 0. && *ratio < 1.)
    {
        if site.config.warn_low_ratio && !account.ratio_infinite && !vip {
            changed |= enqueue(
                tx,
                format!("ratio:{}:{}", snapshot.account_key, snapshot.day),
                "warning",
                format!(
                    "Low share ratio on {name}: {ratio}. Keep seeding and review your account."
                ),
                LocalizedMessage::SiteLowRatio {
                    site: name.clone(),
                    ratio,
                },
            )?;
        }
    }
    for message in &account.messages {
        changed |= enqueue(
            tx,
            format!("message:{}:{}", snapshot.account_key, message.source_id),
            "info",
            format!(
                "Message from {name}\n{}\n{}\n{}",
                message.date, message.title, message.body
            ),
            LocalizedMessage::SiteMessage {
                site: name.clone(),
                title: message.title.clone(),
                date: message.date.clone(),
                body: message.body.clone(),
            },
        )?;
    }
    if account.messages.is_empty() {
        if let Some(count) = account.unread_messages.filter(|count| *count > 0) {
            changed |= enqueue(
                tx,
                format!("unread:{}:{}:{count}", snapshot.account_key, snapshot.day),
                "info",
                format!("{name} has {count} unread messages. Open the site inbox to read them."),
                LocalizedMessage::SiteUnread {
                    site: name.clone(),
                    count,
                },
            )?;
        }
    }
    // Keep external message contents out of daily traffic history and plugin event snapshots.
    Ok(changed)
}
