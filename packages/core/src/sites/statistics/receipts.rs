//! Tracker read receipts are sent after messages are durable locally.
use super::{failure, Saved, SiteAccountSnapshot};
use crate::{db::WriteTxn, models::*, providers::SiteProvider, service::lock, Engine, Result};
use chrono::{Duration, Utc};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Serialize, Deserialize)]
struct Receipt {
    id: String,
    site_id: String,
    revision: String,
    source_id: String,
    acknowledged: bool,
    attempts: u32,
    next_attempt: String,
}

pub(super) fn enqueue(
    tx: &mut WriteTxn,
    site: &Site,
    snapshot: &SiteAccountSnapshot,
) -> Result<()> {
    if !site.config.collect_messages
        || (site.config.kind != SiteKind::Mtorrent && !super::nexus::rabbit(&site.config))
    {
        return Ok(());
    }
    for message in &snapshot.account.messages {
        let key = format!("{}:{}", snapshot.account_key, message.source_id);
        let old = tx.get::<Receipt>("site_message_receipts", &key)?;
        if old.as_ref().is_some_and(|receipt| receipt.acknowledged) {
            continue;
        }
        let attempts = old
            .as_ref()
            .filter(|receipt| receipt.revision == site.revision && receipt.attempts < 3)
            .map_or(0, |receipt| receipt.attempts);
        tx.put(
            "site_message_receipts",
            &key,
            &Receipt {
                id: key.clone(),
                site_id: site.config.id.clone(),
                revision: site.revision.clone(),
                source_id: message.source_id.clone(),
                acknowledged: false,
                attempts,
                next_attempt: Utc::now().to_rfc3339(),
            },
        )?;
    }
    let mut acknowledged = tx
        .list::<Receipt>("site_message_receipts")?
        .into_iter()
        .filter(|receipt| receipt.site_id == site.config.id && receipt.acknowledged)
        .collect::<Vec<_>>();
    acknowledged.sort_by(|a, b| b.next_attempt.cmp(&a.next_attempt));
    for receipt in acknowledged.into_iter().skip(500) {
        tx.delete("site_message_receipts", &receipt.id)?;
    }
    Ok(())
}

impl Engine {
    /// Retry at most three times per collection, including after restart.
    pub async fn process_site_message_receipts(&self) -> Result<()> {
        let Ok(_permit) = self.site_statistics_gate.clone().try_acquire_owned() else {
            return Ok(());
        };
        self.site_message_receipts(None).await
    }

    pub(super) async fn site_message_receipts(&self, cancelled: Option<&AtomicBool>) -> Result<()> {
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(30);
        let mut records = self.db.list::<Receipt>("site_message_receipts")?;
        records.sort_by(|a, b| a.next_attempt.cmp(&b.next_attempt));
        for mut receipt in records
            .into_iter()
            .filter(|r| {
                !r.acknowledged && r.attempts < 3 && r.next_attempt <= Utc::now().to_rfc3339()
            })
            .take(100)
        {
            if cancelled.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
                return Err(failure("cancelled"));
            }
            if tokio::time::Instant::now() >= deadline {
                break;
            }
            let site = {
                let _gate = lock(&self.site_config_gate)?;
                self.db
                    .get::<Site>("sites", &receipt.site_id)?
                    .filter(|site| {
                        site.revision == receipt.revision
                            && site.config.enabled
                            && site.config.collect_messages
                            && (site.config.kind == SiteKind::Mtorrent
                                || super::nexus::rabbit(&site.config))
                    })
            };
            let Some(site) = site else {
                self.db.delete("site_message_receipts", &receipt.id)?;
                continue;
            };
            // Claim before HTTP. A crash can repeat this idempotent read receipt, never a notification.
            receipt.attempts += 1;
            receipt.next_attempt =
                (Utc::now() + Duration::seconds(60 * i64::from(receipt.attempts))).to_rfc3339();
            self.db
                .put("site_message_receipts", &receipt.id, &receipt)?;
            let result = tokio::time::timeout_at(deadline, async {
                self.site_provider(&site)?
                    .acknowledge_message(&receipt.source_id)
                    .await
            })
            .await
            .unwrap_or_else(|_| Err(failure("timeout")));
            let _gate = lock(&self.site_config_gate)?;
            if self
                .db
                .get::<Site>("sites", &site.config.id)?
                .is_none_or(|current| current.revision != site.revision)
            {
                continue;
            }
            receipt.acknowledged = result.is_ok();
            self.db
                .put("site_message_receipts", &receipt.id, &receipt)?;
            if let Some(mut saved) = self.db.get::<Saved>("site_statistics", &site.config.id)? {
                if saved.revision == site.revision {
                    if let Some(latest) = saved.latest.as_mut() {
                        if result.is_err() {
                            latest.account.messages_ack_error =
                                Some("site_messages_acknowledgement".into());
                        } else if self
                            .db
                            .list::<Receipt>("site_message_receipts")?
                            .iter()
                            .all(|r| {
                                r.site_id != site.config.id
                                    || r.revision != site.revision
                                    || r.acknowledged
                            })
                        {
                            latest.account.messages_ack_error = None;
                        }
                        self.db.put("site_statistics", &site.config.id, &saved)?;
                    }
                }
            }
        }
        Ok(())
    }
}
