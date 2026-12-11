//! Authenticated local ingress with durable workflow events and replay receipts.
use crate::{
    db::{
        delete_webhook_receipt, get_webhook_receipt_by_request, insert_event, put_webhook_receipt,
        WebhookReceiptRecord,
    },
    models::{
        Webhook, WebhookConfig, WebhookReceipt, WebhookReceiptPage, WebhookToken, Workflow,
        WorkflowEvent, WorkflowEventKind, WorkflowRuntime, WorkflowTrigger,
    },
    service::{id, lock, now},
    AppError, Engine, Result,
};
use serde_json::Value;
use sha2::{Digest, Sha256};

pub const MAX_PAYLOAD_BYTES: usize = 32 * 1024;
const MAX_PENDING: u32 = 128;

fn invalid(message: &str) -> AppError {
    AppError::new("webhook_validation", message)
}
fn changed() -> AppError {
    AppError::new(
        "webhook_changed",
        "The webhook changed. Reload it before changing its settings or token.",
    )
}
fn authentication() -> AppError {
    AppError::new(
        "webhook_authentication",
        "The webhook or its bearer token is invalid.",
    )
}
fn credential_key(config: &WebhookConfig) -> String {
    format!("webhook_credential:{}:{}", config.id, config.revision)
}
fn generated_token() -> String {
    format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}
fn token_matches(presented: &str, stored: &str) -> bool {
    let a = Sha256::digest(presented.as_bytes());
    let b = Sha256::digest(stored.as_bytes());
    a.iter()
        .zip(b)
        .fold(0_u8, |diff, (left, right)| diff | (left ^ right))
        == 0
}
fn valid_token(token: &str) -> bool {
    (16..=256).contains(&token.len()) && token.bytes().all(|c| c.is_ascii_graphic())
}
fn valid_workflow(workflow: &Workflow, config: &WebhookConfig) -> bool {
    workflow.id == config.workflow_id
        && matches!(&workflow.trigger, WorkflowTrigger::Webhook { webhook_id } if webhook_id == &config.id)
}
fn valid_payload(payload: &Value, depth: usize) -> bool {
    depth <= 32
        && match payload {
            Value::Array(items) => items.iter().all(|item| valid_payload(item, depth + 1)),
            Value::Object(items) => items.values().all(|item| valid_payload(item, depth + 1)),
            _ => true,
        }
}

impl Engine {
    pub(crate) fn pending_webhook_events(&self, workflow_id: &str) -> Result<bool> {
        let Some(runtime) = self
            .db
            .get::<WorkflowRuntime>("workflow_runtime", workflow_id)?
        else {
            return Ok(false);
        };
        self.db
            .pending_webhook_for_workflow(workflow_id, runtime.event_cursor)
    }
    fn webhook_info(&self, config: WebhookConfig) -> Webhook {
        Webhook {
            token_saved: self
                .vault
                .get(&credential_key(&config))
                .is_ok_and(|token| valid_token(&token)),
            endpoint: crate::control::webhook_endpoint(&self.root, &config.id),
            config,
        }
    }
    pub fn webhooks(&self) -> Result<Vec<Webhook>> {
        Ok(self
            .db
            .list::<WebhookConfig>("webhooks")?
            .into_iter()
            .map(|config| self.webhook_info(config))
            .collect())
    }
    pub fn webhook_receipts(&self, webhook_id: &str, page: u32) -> Result<WebhookReceiptPage> {
        if uuid::Uuid::parse_str(webhook_id).is_err() || !(1..=1_000_000).contains(&page) {
            return Err(invalid("Select a webhook and a valid receipt page."));
        }
        let receipts = self.db.webhook_receipts_for(webhook_id)?;
        let total = receipts.len() as u32;
        let offset = ((page - 1) * 20) as usize;
        let items = receipts
            .into_iter()
            .skip(offset)
            .take(20)
            .map(|record| record.as_receipt())
            .collect::<Result<Vec<_>>>()?;
        Ok(WebhookReceiptPage {
            items,
            page,
            total,
            pages: total.div_ceil(20),
        })
    }
    pub fn save_webhook(
        &self,
        mut config: WebhookConfig,
        token: Option<String>,
    ) -> Result<Webhook> {
        let _workflow = lock(&self.workflow_gate)?;
        let _gate = lock(&self.webhook_config_gate)?;
        config.name = config.name.trim().to_string();
        if uuid::Uuid::parse_str(&config.id).is_err()
            || config.name.is_empty()
            || config.name.len() > 120
            || config.name.chars().any(char::is_control)
        {
            return Err(invalid(
                "Choose a webhook workflow and enter a name of at most 120 bytes.",
            ));
        }
        let workflow = self
            .db
            .get::<Workflow>("workflows", &config.workflow_id)?
            .ok_or_else(|| AppError::new("not_found", "Workflow not found."))?;
        if !valid_workflow(&workflow, &config) {
            return Err(invalid(
                "Save this workflow with the matching webhook trigger first.",
            ));
        }
        let current = self.db.get::<WebhookConfig>("webhooks", &config.id)?;
        match &current {
            Some(current)
                if config.revision != current.revision
                    || config.workflow_id != current.workflow_id =>
            {
                return Err(changed())
            }
            None if !config.revision.is_empty() => return Err(changed()),
            _ => {}
        }
        if self.db.list::<WebhookConfig>("webhooks")?.len() >= 64 && current.is_none() {
            return Err(invalid("At most 64 webhooks can be configured."));
        }
        let token = match token {
            Some(token) => token,
            None => current
                .as_ref()
                .and_then(|old| self.vault.get(&credential_key(old)).ok())
                .ok_or_else(|| {
                    AppError::new(
                        "webhook_credential",
                        "Provide a token before saving this webhook.",
                    )
                })?,
        };
        if !valid_token(&token) {
            return Err(invalid("Use a token of 16–256 visible ASCII characters."));
        }
        config.revision = id();
        let key = credential_key(&config);
        self.vault.set(&key, &token)?;
        if let Err(error) = self.db.put("webhooks", &config.id, &config) {
            let _ = self.vault.set(&key, "");
            return Err(error);
        }
        if let Some(old) = current {
            let _ = self.vault.set(&credential_key(&old), "");
        }
        self.emit("webhooks", "Webhook saved");
        Ok(self.webhook_info(config))
    }
    pub fn rotate_webhook_token(&self, webhook_id: &str, revision: &str) -> Result<WebhookToken> {
        let config = self
            .db
            .get::<WebhookConfig>("webhooks", webhook_id)?
            .ok_or_else(|| AppError::new("not_found", "Webhook not found."))?;
        if config.revision != revision {
            return Err(changed());
        }
        let token = generated_token();
        let webhook = self.save_webhook(config, Some(token.clone()))?;
        Ok(WebhookToken { webhook, token })
    }
    pub fn delete_webhook(&self, webhook_id: &str, revision: &str) -> Result<()> {
        let _gate = lock(&self.webhook_config_gate)?;
        let config = self
            .db
            .get::<WebhookConfig>("webhooks", webhook_id)?
            .ok_or_else(|| AppError::new("not_found", "Webhook not found."))?;
        if config.revision != revision {
            return Err(changed());
        }
        self.db.delete("webhooks", webhook_id)?;
        let _ = self.vault.set(&credential_key(&config), "");
        self.emit("webhooks", "Webhook removed");
        Ok(())
    }
    /// A receipt, its event and the deduplication key commit in one transaction.
    /// The scheduler later snapshots the payload into the workflow run.
    pub fn receive_webhook(
        &self,
        webhook_id: &str,
        presented_token: &str,
        request_id: Option<&str>,
        payload: Value,
    ) -> Result<WebhookReceipt> {
        let _workflow = lock(&self.workflow_gate)?;
        let _gate = lock(&self.webhook_config_gate)?;
        if uuid::Uuid::parse_str(webhook_id).is_err() || !valid_token(presented_token) {
            return Err(authentication());
        }
        let config = self
            .db
            .get::<WebhookConfig>("webhooks", webhook_id)?
            .ok_or_else(authentication)?;
        let stored = self
            .vault
            .get(&credential_key(&config))
            .map_err(|_| authentication())?;
        if !valid_token(&stored) || !token_matches(presented_token, &stored) {
            return Err(authentication());
        }
        if !config.enabled {
            return Err(AppError::new(
                "webhook_disabled",
                "This webhook is disabled.",
            ));
        }
        let workflow = self
            .db
            .get::<Workflow>("workflows", &config.workflow_id)?
            .ok_or_else(|| {
                AppError::new("webhook_workflow", "This webhook's workflow was removed.")
            })?;
        if !valid_workflow(&workflow, &config) || !workflow.enabled {
            return Err(AppError::new(
                "webhook_workflow",
                "Enable the workflow with its matching webhook trigger before sending events.",
            ));
        }
        let request_id = request_id.map(str::to_string).unwrap_or_else(id);
        if request_id.is_empty()
            || request_id.len() > 128
            || request_id.bytes().any(|b| !b.is_ascii_graphic())
        {
            return Err(invalid(
                "Request IDs must contain 1–128 visible ASCII characters.",
            ));
        }
        if !valid_payload(&payload, 0) {
            return Err(invalid("Webhook JSON can have at most 32 nested levels."));
        }
        let bytes = serde_json::to_vec(&payload)?;
        if bytes.len() > MAX_PAYLOAD_BYTES {
            return Err(invalid("Webhook JSON is limited to 32 KiB."));
        }
        let payload_hash = hex::encode(Sha256::digest(&bytes));
        let receipt = self.db.write_once(|tx| {
            if let Some(existing) =
                get_webhook_receipt_by_request(tx, webhook_id, &request_id)?
            {
                if existing.payload_hash != payload_hash {
                    return Err(AppError::new(
                        "webhook_conflict",
                        "This request ID was already used with a different payload.",
                    ));
                }
                return existing.as_receipt();
            }
            let runtime = tx
                .get::<WorkflowRuntime>("workflow_runtime", &workflow.id)?
                .ok_or_else(|| {
                    AppError::new("webhook_workflow", "This webhook's workflow was removed.")
                })?;
            let pending = tx
                .list_webhook_receipts()?
                .into_iter()
                .filter(|receipt| {
                    receipt.webhook_id == webhook_id
                        && receipt.event_sequence > u64::from(runtime.event_cursor)
                })
                .count() as u32;
            if pending >= MAX_PENDING {
                return Err(AppError::retryable(
                    "webhook_busy",
                    "This webhook has 128 pending events. Finish or review its workflow runs before retrying.",
                ));
            }
            let receipt_id = id();
            let event_id = format!("webhook:{receipt_id}");
            let sequence = insert_event(
                tx,
                &event_id,
                WorkflowEventKind::WebhookReceived,
                webhook_id,
                &config.name,
            )?
            .ok_or_else(|| AppError::new("database", "Webhook event id already exists."))?;
            let stored = crate::db::get_event(tx, sequence)?
                .ok_or_else(|| AppError::new("database", "Webhook event was not stored."))?;
            let receipt = WebhookReceipt {
                id: receipt_id,
                webhook_id: webhook_id.to_string(),
                workflow_id: config.workflow_id.clone(),
                request_id: request_id.clone(),
                event: WorkflowEvent {
                    sequence: sequence as u32,
                    kind: WorkflowEventKind::WebhookReceived,
                    subject_id: webhook_id.to_string(),
                    title: config.name.clone(),
                    created_at: stored.created_at,
                },
                payload: payload.clone(),
                received_at: now(),
            };
            put_webhook_receipt(tx, &WebhookReceiptRecord::from_receipt(&receipt, &payload_hash)?)?;
            let mut keep = tx
                .list_webhook_receipts()?
                .into_iter()
                .filter(|record| record.webhook_id == webhook_id)
                .collect::<Vec<_>>();
            keep.sort_by(|a, b| {
                b.event_sequence
                    .cmp(&a.event_sequence)
                    .then(b.id.cmp(&a.id))
            });
            for record in keep.into_iter().skip(1000) {
                if record.event_sequence <= u64::from(runtime.event_cursor) {
                    delete_webhook_receipt(tx, &record)?;
                }
            }
            Ok(receipt)
        })?;
        self.emit("webhooks", "Webhook received");
        Ok(receipt)
    }
}
