//! Durable media-server callback admission and integration event publication.
mod config;
pub mod event;
mod http;
pub(crate) mod listener;
mod overrides;
pub mod parse;

use crate::{
    db::{insert_event, record_payload, write_document, WriteTxn},
    models::WorkflowEventKind,
    service::{id, lock, now},
    AppError, Engine, Result,
};
pub use config::{CallbackConfig, CallbackStatus, CallbackToken};
pub use event::{CallbackServer, MediaServerCallback};
pub use overrides::WEBHOOK_PARSER_CAPABILITY;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    sync::Arc,
    time::Duration,
};
use ts_rs::TS;

const MAX_PENDING: u32 = 128;
const MAX_INPUT_BYTES: usize = 32 * 1024;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CallbackInput {
    pub query: BTreeMap<String, String>,
    pub form: BTreeMap<String, String>,
    pub body: Option<Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum CallbackReceiptState {
    Pending,
    Processed,
    Rejected,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct CallbackReceipt {
    pub id: String,
    pub received_at: String,
    pub finished_at: Option<String>,
    pub source: Option<String>,
    pub state: CallbackReceiptState,
    pub events: Vec<MediaServerCallback>,
    pub error_code: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct CallbackReceiptPage {
    pub items: Vec<CallbackReceipt>,
    pub page: u32,
    pub total: u32,
    pub pages: u32,
}

#[derive(Clone, Serialize, Deserialize)]
struct Envelope {
    input: CallbackInput,
    servers: Vec<CallbackServer>,
}

fn error(code: &str) -> AppError {
    AppError::new(
        code,
        "Review the media-server callback settings and receipt history.",
    )
}

fn shallow(value: &Value, depth: usize) -> bool {
    depth <= 32
        && match value {
            Value::Array(items) => items.iter().all(|item| shallow(item, depth + 1)),
            Value::Object(items) => items.values().all(|item| shallow(item, depth + 1)),
            _ => true,
        }
}

fn host(value: &str) -> Result<String> {
    // URLs in frozen routing snapshots must not retain URL credentials.
    let mut url = url::Url::parse(&crate::providers::endpoint(value, "")?)
        .map_err(|_| error("callback_source"))?;
    let _ = url.set_username("");
    let _ = url.set_password(None);
    url.set_query(None);
    url.set_fragment(None);
    Ok(url.to_string())
}

fn prune(tx: &mut WriteTxn) -> Result<()> {
    let mut receipts = tx.list::<CallbackReceipt>("callback_receipts")?;
    receipts.sort_by(|a, b| {
        b.received_at
            .cmp(&a.received_at)
            .then_with(|| b.id.cmp(&a.id))
    });
    let keep: HashSet<_> = receipts.iter().take(1000).map(|r| r.id.clone()).collect();
    for receipt in &receipts {
        if receipt.state != CallbackReceiptState::Pending && !keep.contains(&receipt.id) {
            tx.delete("callback_receipts", &receipt.id)?;
        }
    }
    let mut hashes = Vec::new();
    for id in tx.list_ids("callback_body_hashes")? {
        if let Some(saved) = tx.get::<BodyHash>("callback_body_hashes", &id)? {
            hashes.push((id, saved));
        }
    }
    hashes.sort_by(|a, b| {
        b.1.created_at
            .cmp(&a.1.created_at)
            .then_with(|| b.0.cmp(&a.0))
    });
    for (id, _) in hashes.into_iter().skip(1000) {
        tx.delete("callback_body_hashes", &id)?;
    }
    Ok(())
}

fn body_fingerprint(source: Option<&str>, input: &CallbackInput) -> Result<String> {
    let payload = serde_json::json!({
        "source": source.unwrap_or_default(),
        "query": &input.query,
        "form": &input.form,
        "body": &input.body,
    });
    Ok(hex::encode(Sha256::digest(serde_json::to_vec(&payload)?)))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct BodyHash {
    receipt_id: String,
    created_at: String,
}

impl Engine {
    fn callback_servers(&self, source: Option<&str>) -> Result<Vec<CallbackServer>> {
        let _gate = lock(&self.server_config_gate)?;
        let mut servers = vec![];
        let settings = self.settings()?;
        if !settings.media_server_url.is_empty()
            && matches!(
                settings.media_server_kind.as_str(),
                "emby" | "jellyfin" | "plex" | "zspace"
            )
        {
            servers.push(CallbackServer {
                id: "legacy".into(),
                name: "legacy".into(),
                kind: settings.media_server_kind,
                host: host(&settings.media_server_url)?,
                revision: None,
                receipt_id: None,
            });
        }
        // Read configs directly: missing provider credentials must not prevent
        // receipt admission or parsing a self-contained server payload.
        for saved in self.db.list::<Value>("media_server_connections")? {
            let Some(config) = saved.get("config") else {
                continue;
            };
            let config: crate::media_server::connections::MediaServerConfig =
                serde_json::from_value(config.clone())?;
            if config.enabled
                && matches!(
                    config.kind.as_str(),
                    "emby" | "jellyfin" | "plex" | "zspace"
                )
            {
                servers.push(CallbackServer {
                    id: config.id,
                    name: config.name,
                    kind: config.kind,
                    host: host(&config.url)?,
                    revision: Some(config.revision),
                    receipt_id: None,
                });
            }
        }
        servers.sort_by(|a, b| (a.id != "legacy", &a.id).cmp(&(b.id != "legacy", &b.id)));
        if let Some(source) = source {
            servers.retain(|server| server.name == source);
            if servers.len() != 1 {
                return Err(error("callback_source"));
            }
        }
        if servers.is_empty() {
            return Err(error("callback_source"));
        }
        Ok(servers)
    }

    /// HTTP acceptance precedes parsing. A committed pending
    /// receipt is replayable after a restart; publication and completion commit
    /// together, so a read-only enrichment retry cannot duplicate plugin events.
    pub async fn accept_media_server_callback(
        self: &Arc<Self>,
        token: &str,
        source: Option<String>,
        mut input: CallbackInput,
    ) -> Result<CallbackReceipt> {
        let _gate = self.callback_config_gate.read().await;
        self.authorize_media_server_callback(token)?;
        input
            .query
            .retain(|key, _| !matches!(key.to_ascii_lowercase().as_str(), "token" | "source"));
        let source = source.filter(|source| !source.is_empty());
        let invalid = source
            .as_ref()
            .is_some_and(|s| s.len() > 120 || s.chars().any(char::is_control))
            || serde_json::to_vec(&input)?.len() > MAX_INPUT_BYTES
            || input.body.as_ref().is_some_and(|body| !shallow(body, 0));
        let body_dedup = self.stored_media_server_callbacks()?.config.body_dedup;
        let fingerprint = if !invalid && body_dedup {
            Some(body_fingerprint(source.as_deref(), &input)?)
        } else {
            None
        };
        if let Some(fingerprint) = fingerprint.as_deref() {
            if let Some(existing) = self.callback_receipt_for_hash(fingerprint)? {
                return Ok(existing);
            }
        }
        let selected = if invalid {
            Err(error("callback_payload"))
        } else {
            self.callback_servers(source.as_deref())
        };
        let mut receipt = CallbackReceipt {
            id: id(),
            received_at: now(),
            finished_at: None,
            source,
            state: CallbackReceiptState::Pending,
            events: vec![],
            error_code: None,
        };
        let envelope = match selected {
            Ok(servers) => Some(Envelope { input, servers }),
            Err(error) if matches!(error.code.as_str(), "callback_payload" | "callback_source") => {
                receipt.state = CallbackReceiptState::Rejected;
                receipt.finished_at = Some(now());
                receipt.error_code = Some(error.code);
                None
            }
            // A routing/configuration read failure is not an invalid sender
            // payload. Let the transport report unavailable so the sender can
            // retry; acknowledging it would discard the unprocessed input.
            Err(error) => return Err(error),
        };
        self.commit_callback_admission(&receipt, envelope.as_ref(), fingerprint.as_deref())?;
        self.emit("callbacks", "Media-server callback received");
        Ok(receipt)
    }

    fn callback_receipt_for_hash(&self, fingerprint: &str) -> Result<Option<CallbackReceipt>> {
        let Some(saved) = self
            .db
            .get::<BodyHash>("callback_body_hashes", fingerprint)?
        else {
            return Ok(None);
        };
        self.db
            .get::<CallbackReceipt>("callback_receipts", &saved.receipt_id)
    }

    fn commit_callback_admission(
        &self,
        receipt: &CallbackReceipt,
        envelope: Option<&Envelope>,
        fingerprint: Option<&str>,
    ) -> Result<()> {
        self.db.write_once(|tx| {
            let pending = tx
                .list::<CallbackReceipt>("callback_receipts")?
                .into_iter()
                .filter(|item| item.state == CallbackReceiptState::Pending)
                .count() as u32;
            if envelope.is_some() && pending >= MAX_PENDING {
                return Err(error("callback_queue"));
            }
            write_document(tx, "callback_receipts", &receipt.id, receipt)?;
            if let Some(envelope) = envelope {
                write_document(tx, "callback_inputs", &receipt.id, envelope)?;
            }
            if let (Some(fingerprint), true) = (fingerprint, envelope.is_some()) {
                write_document(
                    tx,
                    "callback_body_hashes",
                    fingerprint,
                    &BodyHash {
                        receipt_id: receipt.id.clone(),
                        created_at: receipt.received_at.clone(),
                    },
                )?;
            }
            prune(tx)?;
            Ok(())
        })
    }

    pub async fn record_callback_rejection(&self, code: &str) -> Result<()> {
        let receipt = CallbackReceipt {
            id: id(),
            received_at: now(),
            finished_at: Some(now()),
            source: None,
            state: CallbackReceiptState::Rejected,
            events: vec![],
            error_code: Some(code.into()),
        };
        self.commit_callback_admission(&receipt, None, None)?;
        self.emit("callbacks", "Media-server callback rejected");
        Ok(())
    }

    pub fn media_server_callback_receipts(&self, page: u32) -> Result<CallbackReceiptPage> {
        if !(1..=1_000_000).contains(&page) {
            return Err(error("callback_validation"));
        }
        let mut items = self.db.list::<CallbackReceipt>("callback_receipts")?;
        items.sort_by(|a, b| {
            b.received_at
                .cmp(&a.received_at)
                .then_with(|| b.id.cmp(&a.id))
        });
        let total = u32::try_from(items.len()).map_err(|_| error("callback_validation"))?;
        let start =
            usize::try_from(page.saturating_sub(1).saturating_mul(20)).unwrap_or(usize::MAX);
        Ok(CallbackReceiptPage {
            items: items.into_iter().skip(start).take(20).collect(),
            page,
            total,
            pages: total.div_ceil(20),
        })
    }

    pub async fn process_media_server_callbacks(self: &Arc<Self>) -> Result<()> {
        let Ok(_gate) = self.callback_processing_gate.try_acquire() else {
            return Ok(());
        };
        let mut pending: Vec<_> = self
            .db
            .list::<CallbackReceipt>("callback_receipts")?
            .into_iter()
            .filter(|receipt| receipt.state == CallbackReceiptState::Pending)
            .collect();
        pending.sort_by(|a, b| {
            a.received_at
                .cmp(&b.received_at)
                .then_with(|| a.id.cmp(&b.id))
        });
        pending.truncate(16);
        for mut receipt in pending {
            let envelope = self.db.get::<Envelope>("callback_inputs", &receipt.id)?;
            let outcome = match envelope {
                Some(envelope) => self.normalize_callback_input(envelope, &receipt.id).await,
                None => Err(error("callback_payload")),
            };
            receipt.finished_at = Some(now());
            match outcome {
                Ok(events) => {
                    receipt.state = CallbackReceiptState::Processed;
                    receipt.events = events;
                }
                Err(error)
                    if matches!(
                        error.code.as_str(),
                        "callback_payload" | "callback_identity" | "callback_source"
                    ) =>
                {
                    receipt.state = CallbackReceiptState::Rejected;
                    receipt.error_code = Some(error.code);
                }
                Err(error) => return Err(error),
            }
            self.db.write_once(|tx| {
                for (index, event) in receipt.events.iter().enumerate() {
                    let key = format!("media_server_webhook:{}:{index}", receipt.id);
                    insert_event(
                        tx,
                        &key,
                        WorkflowEventKind::MediaServerWebhook,
                        &receipt.id,
                        &event.event,
                    )?;
                    record_payload(tx, &key, &serde_json::to_value(event)?)?;
                }
                write_document(tx, "callback_receipts", &receipt.id, &receipt)?;
                tx.delete("callback_inputs", &receipt.id)?;
                prune(tx)?;
                Ok(())
            })?;
            self.emit("callbacks", "Media-server callback processed");
        }
        Ok(())
    }

    async fn normalize_callback_input(
        self: &Arc<Self>,
        envelope: Envelope,
        receipt_id: &str,
    ) -> Result<Vec<MediaServerCallback>> {
        // Plugin webhook_parser overrides run before built-in media-server parsers
        // and keep the first nonempty result.
        if let Some(event) = overrides::try_plugin_parsers(self, &envelope.input).await? {
            return Ok(vec![event]);
        }
        let mut failure = error("callback_payload");
        for mut server in envelope.servers {
            server.receipt_id = Some(receipt_id.into());
            let input = &envelope.input;
            let payload = match server.kind.as_str() {
                "emby" | "zspace" => match input.form.get("data").filter(|data| !data.is_empty()) {
                    Some(data) => serde_json::from_str(data).ok(),
                    None => Some(serde_json::to_value(&input.query)?),
                },
                "plex" => input
                    .form
                    .get("payload")
                    .and_then(|p| serde_json::from_str(p).ok()),
                "jellyfin" => input.body.clone(),
                _ => None,
            };
            let Some(payload) = payload.filter(|payload| shallow(payload, 0)) else {
                continue;
            };
            match self.normalize_media_server_callback(&server, payload).await {
                Ok(event) => {
                    if serde_json::to_vec(&event)?.len() > 48 * 1024 {
                        return Err(error("callback_payload"));
                    }
                    // Stop after the first nonempty parser result.
                    return Ok(vec![event]);
                }
                Err(error)
                    if matches!(
                        error.code.as_str(),
                        "callback_payload" | "callback_identity"
                    ) =>
                {
                    failure = error
                }
                Err(error) => return Err(error),
            }
        }
        Err(failure)
    }

    pub async fn run_media_server_callback_worker(self: Arc<Self>) {
        let mut interval = tokio::time::interval(Duration::from_millis(250));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            interval.tick().await;
            if let Err(error) = self.process_media_server_callbacks().await {
                tracing::warn!(code=%error.code, "Media-server callback processing deferred");
            }
        }
    }
}
