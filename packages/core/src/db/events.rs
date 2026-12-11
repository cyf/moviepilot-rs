//! Sequenced workflow/plugin event log and webhook receipts.
use super::{codec, keys, WriteTxn};
use crate::{
    models::{WebhookReceipt, WorkflowEvent, WorkflowEventKind},
    service::now,
    AppError, Result,
};
use fjall::Readable;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredEvent {
    pub sequence: u64,
    pub event_id: String,
    pub kind: WorkflowEventKind,
    pub subject_id: String,
    pub title: String,
    pub created_at: String,
}

impl StoredEvent {
    pub fn to_workflow_event(&self) -> WorkflowEvent {
        WorkflowEvent {
            sequence: self.sequence as u32,
            kind: self.kind,
            subject_id: self.subject_id.clone(),
            title: self.title.clone(),
            created_at: self.created_at.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebhookReceiptRecord {
    pub id: String,
    pub webhook_id: String,
    pub request_id: String,
    pub payload_hash: String,
    pub event_sequence: u64,
    pub body: Value,
    pub received_at: String,
}

impl WebhookReceiptRecord {
    pub fn from_receipt(receipt: &WebhookReceipt, payload_hash: &str) -> Result<Self> {
        Ok(Self {
            id: receipt.id.clone(),
            webhook_id: receipt.webhook_id.clone(),
            request_id: receipt.request_id.clone(),
            payload_hash: payload_hash.into(),
            event_sequence: u64::from(receipt.event.sequence),
            body: serde_json::to_value(receipt)?,
            received_at: receipt.received_at.clone(),
        })
    }

    pub fn as_receipt(&self) -> Result<WebhookReceipt> {
        Ok(serde_json::from_value(self.body.clone())?)
    }
}

pub fn insert_event(
    tx: &mut WriteTxn,
    event_id: &str,
    kind: WorkflowEventKind,
    subject: &str,
    title: &str,
) -> Result<Option<u64>> {
    if tx
        .inner
        .contains_key(tx.events(), keys::event_id(event_id))
        .map_err(codec::map_err)?
    {
        return Ok(None);
    }
    let next = next_sequence(tx)?;
    let event = StoredEvent {
        sequence: next,
        event_id: event_id.into(),
        kind,
        subject_id: subject.into(),
        title: title.into(),
        created_at: now(),
    };
    let encoded = codec::encode(&event)?;
    let (inner, space) = tx.events_mut();
    inner.insert(space, keys::event_seq(next), encoded);
    inner.insert(space, keys::event_id(event_id), next.to_be_bytes());
    Ok(Some(next))
}

pub fn record_payload(tx: &mut WriteTxn, event_id: &str, value: &Value) -> Result<()> {
    let Some(seq_bytes) = tx
        .inner
        .get(tx.events(), keys::event_id(event_id))
        .map_err(codec::map_err)?
    else {
        return Ok(());
    };
    let mut buf = [0u8; 8];
    if seq_bytes.len() != 8 {
        return Ok(());
    }
    buf.copy_from_slice(&seq_bytes);
    let seq = u64::from_be_bytes(buf);
    let body = serde_json::to_vec(value)?;
    let body = if body.len() <= 48 * 1024 {
        body
    } else {
        b"null".to_vec()
    };
    let (inner, space) = tx.events_mut();
    if !inner
        .contains_key(space, keys::event_payload(seq))
        .map_err(codec::map_err)?
    {
        inner.insert(space, keys::event_payload(seq), body);
    }
    Ok(())
}

pub fn max_sequence(tx: &WriteTxn) -> Result<u64> {
    Ok(match tx.meta_get(keys::meta_event_seq())? {
        Some(bytes) if bytes.len() == 8 => {
            let mut buf = [0u8; 8];
            buf.copy_from_slice(&bytes);
            u64::from_be_bytes(buf).saturating_sub(1)
        }
        _ => 0,
    })
}

fn next_sequence(tx: &mut WriteTxn) -> Result<u64> {
    let current = match tx.meta_get(keys::meta_event_seq())? {
        Some(bytes) if bytes.len() == 8 => {
            let mut buf = [0u8; 8];
            buf.copy_from_slice(&bytes);
            u64::from_be_bytes(buf)
        }
        _ => 1,
    };
    tx.meta_put(
        keys::meta_event_seq(),
        current.saturating_add(1).to_be_bytes(),
    );
    Ok(current)
}

pub fn get_event(tx: &WriteTxn, sequence: u64) -> Result<Option<StoredEvent>> {
    let (inner, space) = (&tx.inner, tx.events());
    match inner
        .get(space, keys::event_seq(sequence))
        .map_err(codec::map_err)?
    {
        Some(bytes) => Ok(Some(codec::decode(&bytes)?)),
        None => Ok(None),
    }
}

pub fn get_payload(tx: &WriteTxn, sequence: u64) -> Result<Option<Value>> {
    match tx
        .inner
        .get(tx.events(), keys::event_payload(sequence))
        .map_err(codec::map_err)?
    {
        Some(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
        None => Ok(None),
    }
}

pub fn put_webhook_receipt(tx: &mut WriteTxn, receipt: &WebhookReceiptRecord) -> Result<()> {
    let encoded = codec::encode(receipt)?;
    let (inner, space) = tx.events_mut();
    inner.insert(space, keys::webhook_receipt(&receipt.id), encoded);
    inner.insert(
        space,
        keys::webhook_request(&receipt.webhook_id, &receipt.request_id),
        receipt.id.as_bytes(),
    );
    inner.insert(
        space,
        keys::webhook_seq(receipt.event_sequence),
        receipt.id.as_bytes(),
    );
    Ok(())
}

pub fn delete_webhook_receipt(tx: &mut WriteTxn, receipt: &WebhookReceiptRecord) -> Result<()> {
    let (inner, space) = tx.events_mut();
    inner.remove(space, keys::webhook_receipt(&receipt.id));
    inner.remove(
        space,
        keys::webhook_request(&receipt.webhook_id, &receipt.request_id),
    );
    inner.remove(space, keys::webhook_seq(receipt.event_sequence));
    Ok(())
}

pub fn get_webhook_receipt(tx: &WriteTxn, id: &str) -> Result<Option<WebhookReceiptRecord>> {
    match tx
        .inner
        .get(tx.events(), keys::webhook_receipt(id))
        .map_err(codec::map_err)?
    {
        Some(bytes) => Ok(Some(codec::decode(&bytes)?)),
        None => Ok(None),
    }
}

pub fn get_webhook_receipt_by_request(
    tx: &WriteTxn,
    webhook_id: &str,
    request_id: &str,
) -> Result<Option<WebhookReceiptRecord>> {
    let Some(id_bytes) = tx
        .inner
        .get(tx.events(), keys::webhook_request(webhook_id, request_id))
        .map_err(codec::map_err)?
    else {
        return Ok(None);
    };
    let id =
        std::str::from_utf8(&id_bytes).map_err(|e| AppError::new("database", e.to_string()))?;
    get_webhook_receipt(tx, id)
}

pub fn delete_payload(tx: &mut WriteTxn, sequence: u64) -> Result<()> {
    let (inner, space) = tx.events_mut();
    inner.remove(space, keys::event_payload(sequence));
    Ok(())
}

/// Drop payloads at or below `keep_through` while retaining recent history past `retain_after`.
pub fn prune_payloads(tx: &mut WriteTxn, keep_through: u64, retain_after: u64) -> Result<()> {
    let mut remove = Vec::new();
    for item in tx.inner.prefix(tx.events(), "payload/") {
        let (key, _) = item.into_inner().map_err(codec::map_err)?;
        let key =
            std::str::from_utf8(&key).map_err(|e| AppError::new("database", e.to_string()))?;
        let Some(seq_text) = key.strip_prefix("payload/") else {
            continue;
        };
        let Ok(sequence) = seq_text.parse::<u64>() else {
            continue;
        };
        if sequence <= keep_through && sequence < retain_after {
            remove.push(sequence);
        }
    }
    for sequence in remove {
        delete_payload(tx, sequence)?;
    }
    Ok(())
}

/// Scan sequenced events after `cursor`, optionally capped by `end`, with payloads.
pub fn scan_events_after(
    readable: &impl Readable,
    events: &fjall::OptimisticTxKeyspace,
    cursor: u64,
    end: Option<u64>,
    limit: usize,
) -> Result<Vec<(StoredEvent, Option<Value>)>> {
    let mut out = Vec::new();
    for item in readable.prefix(events, "seq/") {
        let (_, value) = item.into_inner().map_err(codec::map_err)?;
        let event: StoredEvent = codec::decode(&value)?;
        if event.sequence <= cursor {
            continue;
        }
        if end.is_some_and(|end| event.sequence > end) {
            break;
        }
        let payload = match readable
            .get(events, keys::event_payload(event.sequence))
            .map_err(codec::map_err)?
        {
            Some(bytes) => Some(serde_json::from_slice(&bytes)?),
            None => None,
        };
        out.push((event, payload));
        if out.len() >= limit {
            break;
        }
    }
    Ok(out)
}

pub fn list_webhook_receipts(
    readable: &impl Readable,
    events: &fjall::OptimisticTxKeyspace,
) -> Result<Vec<WebhookReceiptRecord>> {
    let mut out = Vec::new();
    for item in readable.prefix(events, keys::webhook_receipt_prefix()) {
        let (_, value) = item.into_inner().map_err(codec::map_err)?;
        out.push(codec::decode(&value)?);
    }
    Ok(out)
}

pub fn get_webhook_receipt_by_sequence(
    readable: &impl Readable,
    events: &fjall::OptimisticTxKeyspace,
    sequence: u64,
) -> Result<Option<WebhookReceiptRecord>> {
    let Some(id_bytes) = readable
        .get(events, keys::webhook_seq(sequence))
        .map_err(codec::map_err)?
    else {
        return Ok(None);
    };
    let id =
        std::str::from_utf8(&id_bytes).map_err(|e| AppError::new("database", e.to_string()))?;
    match readable
        .get(events, keys::webhook_receipt(id))
        .map_err(codec::map_err)?
    {
        Some(bytes) => Ok(Some(codec::decode(&bytes)?)),
        None => Ok(None),
    }
}

pub fn read_max_sequence(
    readable: &impl Readable,
    meta: &fjall::OptimisticTxKeyspace,
) -> Result<u64> {
    Ok(
        match readable
            .get(meta, keys::meta_event_seq())
            .map_err(codec::map_err)?
        {
            Some(bytes) if bytes.len() == 8 => {
                let mut buf = [0u8; 8];
                buf.copy_from_slice(&bytes);
                u64::from_be_bytes(buf).saturating_sub(1)
            }
            _ => 0,
        },
    )
}
