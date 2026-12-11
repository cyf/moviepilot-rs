//! Durable native event delivery. A running call is never automatically replayed.
use crate::{
    db::{write_document, WriteTxn},
    models::*,
    service::{id, now},
    AppError, Engine, Result,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::Arc;

const SUBSCRIPTIONS: &str = "plugin_event_subscriptions";
const DELIVERIES: &str = "plugin_event_deliveries";

fn error(code: &str) -> AppError {
    AppError::new(
        code,
        "Review the plugin event, current installation and external effects before retrying.",
    )
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PluginEventSubscription {
    id: String,
    plugin_id: String,
    installation_revision: String,
    plugin_name: String,
    bindings: Vec<PluginEventBinding>,
    cursor: u32,
    #[serde(default)]
    end_sequence: Option<u32>,
}

pub(super) fn validate_bindings(manifest: &PluginManifest) -> Result<()> {
    if manifest.events.len() > 6
        || manifest.events.iter().enumerate().any(|(index, binding)| {
            !manifest.capabilities.contains(&binding.method)
                || manifest.events[..index]
                    .iter()
                    .any(|previous| previous.event == binding.event)
        })
    {
        return Err(error("plugin_event_binding"));
    }
    Ok(())
}

/// Called in the same transaction as the corresponding completion event.
pub(crate) fn record_event_payload(tx: &mut WriteTxn, event_id: &str, value: &Value) -> Result<()> {
    crate::db::record_payload(tx, event_id, value)
}

fn replace_subscription(
    tx: &mut WriteTxn,
    plugin_id: &str,
    revision: &str,
    manifest: Option<&PluginManifest>,
) -> Result<()> {
    let boundary = crate::db::max_sequence(tx)? as u32;
    let mut open = None;
    let mut remove = Vec::new();
    for subscription in tx.list::<PluginEventSubscription>(SUBSCRIPTIONS)? {
        if subscription.plugin_id != plugin_id {
            continue;
        }
        if subscription.end_sequence.is_none() {
            open = Some(subscription);
        } else if subscription
            .end_sequence
            .is_some_and(|end| subscription.cursor >= end)
        {
            remove.push(subscription.id);
        }
    }
    for id in remove {
        tx.delete(SUBSCRIPTIONS, &id)?;
    }
    if let Some(mut open) = open {
        open.end_sequence = Some(boundary);
        if open.cursor >= boundary {
            tx.delete(SUBSCRIPTIONS, &open.id)?;
        } else {
            write_document(tx, SUBSCRIPTIONS, &open.id, &open)?;
        }
    }
    if let Some(manifest) = manifest.filter(|m| !m.events.is_empty()) {
        let subscription = PluginEventSubscription {
            id: id(),
            plugin_id: plugin_id.into(),
            installation_revision: revision.into(),
            plugin_name: manifest.name.clone(),
            bindings: manifest.events.clone(),
            cursor: boundary,
            end_sequence: None,
        };
        write_document(tx, SUBSCRIPTIONS, &subscription.id, &subscription)?;
    }
    Ok(())
}

fn prune(tx: &mut WriteTxn, plugin_id: &str) -> Result<()> {
    let mut terminal = tx
        .list::<PluginEventDelivery>(DELIVERIES)?
        .into_iter()
        .filter(|delivery| {
            delivery.plugin_id == plugin_id
                && matches!(
                    delivery.state,
                    PluginDeliveryState::Succeeded
                        | PluginDeliveryState::Acknowledged
                        | PluginDeliveryState::Skipped
                )
        })
        .collect::<Vec<_>>();
    terminal.sort_by(|a, b| {
        b.event
            .sequence
            .cmp(&a.event.sequence)
            .then(b.id.cmp(&a.id))
    });
    for delivery in terminal.into_iter().skip(500) {
        tx.delete(DELIVERIES, &delivery.id)?;
    }
    Ok(())
}

impl crate::db::Database {
    /// Lifecycle registration and subscription boundaries publish atomically.
    pub(super) fn commit_plugin_registration<T: Serialize>(
        &self,
        plugin_id: &str,
        registration: &T,
        revision: &str,
        manifest: Option<&PluginManifest>,
    ) -> Result<()> {
        self.write_once(|tx| {
            write_document(tx, "plugin_registrations", plugin_id, registration)?;
            replace_subscription(tx, plugin_id, revision, manifest)?;
            Ok(())
        })
    }

    fn ensure_plugin_subscription(&self, info: &PluginInfo) -> Result<()> {
        if !info.enabled
            || info.error_code.is_some()
            || info.manifest.as_ref().is_none_or(|m| m.events.is_empty())
        {
            return Ok(());
        }
        self.write_once(|tx| {
            let revision = tx
                .list::<PluginEventSubscription>(SUBSCRIPTIONS)?
                .into_iter()
                .find(|subscription| {
                    subscription.plugin_id == info.id && subscription.end_sequence.is_none()
                })
                .map(|subscription| subscription.installation_revision);
            if revision.as_deref() != Some(&info.revision) {
                replace_subscription(tx, &info.id, &info.revision, info.manifest.as_ref())?;
            }
            Ok(())
        })
    }

    fn store_plugin_delivery(&self, delivery: &PluginEventDelivery, expected: &str) -> Result<()> {
        self.write_once(|tx| {
            let current = tx
                .get::<PluginEventDelivery>(DELIVERIES, &delivery.id)?
                .ok_or_else(|| error("plugin_event_changed"))?;
            if current.revision != expected {
                return Err(error("plugin_event_changed"));
            }
            write_document(tx, DELIVERIES, &delivery.id, delivery)?;
            prune(tx, &delivery.plugin_id)?;
            Ok(())
        })
    }

    pub(crate) fn recover_plugin_events(&self) -> Result<()> {
        for mut delivery in self.list::<PluginEventDelivery>(DELIVERIES)? {
            if delivery.state == PluginDeliveryState::Running {
                let previous = delivery.revision.clone();
                delivery.revision = id();
                delivery.state = PluginDeliveryState::Review;
                delivery.error_code = Some("plugin_event_interrupted".into());
                delivery.updated_at = now();
                if let Some(attempt) = delivery.attempts.last_mut() {
                    attempt.finished_at = Some(delivery.updated_at.clone());
                    attempt.error_code = delivery.error_code.clone();
                }
                self.store_plugin_delivery(&delivery, &previous)?;
            }
        }
        Ok(())
    }

    fn prune_plugin_event_payloads(&self) -> Result<()> {
        let subscriptions = self.list::<PluginEventSubscription>(SUBSCRIPTIONS)?;
        let max = self.event_max_sequence()?;
        let min_cursor = subscriptions
            .iter()
            .map(|subscription| u64::from(subscription.cursor))
            .min()
            .unwrap_or(max);
        let retain_after = max.saturating_sub(500);
        self.write_once(|tx| crate::db::prune_payloads(tx, min_cursor, retain_after))
    }
}

impl Engine {
    /// Legacy enabled plugins begin at their first observed activation; managed
    /// lifecycle changes record exact sequence boundaries inside durable storage.
    pub(crate) fn initialize_plugin_events(&self) -> Result<()> {
        for info in self.plugin_catalog()? {
            self.db.ensure_plugin_subscription(&info)?;
        }
        Ok(())
    }

    pub async fn collect_plugin_events(&self) -> Result<()> {
        let _guard = self.plugin_gate.read().await;
        let mut changed = false;
        let mut subscriptions = self.db.list::<PluginEventSubscription>(SUBSCRIPTIONS)?;
        subscriptions.sort_by(|a, b| a.cursor.cmp(&b.cursor).then(a.id.cmp(&b.id)));
        for subscription in subscriptions {
            // Package integrity is checked immediately before a call. Merely
            // collecting events must not rehash every installed executable.
            let current = if let Some(registration) = self
                .db
                .get::<Value>("plugin_registrations", &subscription.plugin_id)?
            {
                Some((
                    registration["revision"]
                        .as_str()
                        .unwrap_or_default()
                        .to_string(),
                    registration["enabled"] == true && registration["removed"] != true,
                ))
            } else {
                self.plugin_info(&subscription.plugin_id)
                    .ok()
                    .map(|info| (info.revision, info.enabled && info.error_code.is_none()))
            };
            let configuration_revision = self
                .db
                .get::<Value>("plugin_configurations", &subscription.plugin_id)?
                .and_then(|v| v["revision"].as_str().map(String::from))
                .unwrap_or_default();
            let advanced = self.db.write_once(|tx| {
                let Some(mut current_sub) =
                    tx.get::<PluginEventSubscription>(SUBSCRIPTIONS, &subscription.id)?
                else {
                    return Ok(false);
                };
                if current_sub.cursor != subscription.cursor {
                    return Ok(false);
                }
                let mut pending = tx
                    .list::<PluginEventDelivery>(DELIVERIES)?
                    .into_iter()
                    .filter(|delivery| {
                        delivery.plugin_id == subscription.plugin_id
                            && matches!(
                                delivery.state,
                                PluginDeliveryState::Queued
                                    | PluginDeliveryState::Running
                                    | PluginDeliveryState::Review
                            )
                    })
                    .count() as u32;
                let events = tx.scan_events_after(
                    u64::from(subscription.cursor),
                    subscription.end_sequence.map(u64::from),
                    32,
                )?;
                let mut cursor = subscription.cursor;
                let mut local_changed = false;
                for (event, body) in events {
                    let sequence = event.sequence as u32;
                    let Some(binding) = subscription
                        .bindings
                        .iter()
                        .find(|binding| binding.event == event.kind)
                    else {
                        cursor = sequence;
                        continue;
                    };
                    if pending >= 128 {
                        break;
                    }
                    let data = body.unwrap_or(Value::Null);
                    let code = if current.as_ref().is_none_or(|(revision, enabled)| {
                        !enabled || *revision != subscription.installation_revision
                    }) {
                        Some("plugin_event_changed")
                    } else if data.is_null() {
                        Some("plugin_event_payload")
                    } else {
                        None
                    };
                    let timestamp = now();
                    let delivery = PluginEventDelivery {
                        id: id(),
                        revision: id(),
                        plugin_id: subscription.plugin_id.clone(),
                        plugin_name: subscription.plugin_name.clone(),
                        method: binding.method.clone(),
                        installation_revision: subscription.installation_revision.clone(),
                        configuration_revision: configuration_revision.clone(),
                        event: event.to_workflow_event(),
                        data,
                        state: if code.is_some() {
                            PluginDeliveryState::Review
                        } else {
                            PluginDeliveryState::Queued
                        },
                        attempts: vec![],
                        error_code: code.map(String::from),
                        result: None,
                        created_at: timestamp.clone(),
                        updated_at: timestamp,
                    };
                    if tx.get_raw(DELIVERIES, &delivery.id)?.is_none() {
                        write_document(tx, DELIVERIES, &delivery.id, &delivery)?;
                        pending += 1;
                        local_changed = true;
                    }
                    cursor = sequence;
                }
                current_sub.cursor = cursor;
                if current_sub
                    .end_sequence
                    .is_some_and(|end| current_sub.cursor >= end)
                {
                    tx.delete(SUBSCRIPTIONS, &current_sub.id)?;
                } else {
                    write_document(tx, SUBSCRIPTIONS, &current_sub.id, &current_sub)?;
                }
                Ok(local_changed)
            })?;
            changed |= advanced;
        }
        self.db.prune_plugin_event_payloads()?;
        if changed {
            self.emit("plugins", "Plugin events collected");
        }
        Ok(())
    }

    pub fn plugin_event_history(
        &self,
        plugin_id: Option<String>,
        page: u32,
    ) -> Result<PluginEventPage> {
        let mut items = self.db.list::<PluginEventDelivery>(DELIVERIES)?;
        if let Some(plugin_id) = plugin_id.as_deref() {
            items.retain(|delivery| delivery.plugin_id == plugin_id);
        }
        items.sort_by(|a, b| {
            b.event
                .sequence
                .cmp(&a.event.sequence)
                .then(b.id.cmp(&a.id))
        });
        let total = items.len() as u32;
        let pages = total.div_ceil(20).max(1);
        let page = page.clamp(1, pages);
        let offset = ((page - 1) * 20) as usize;
        let items = items.into_iter().skip(offset).take(20).collect();
        Ok(PluginEventPage {
            items,
            page,
            pages,
            total,
        })
    }

    fn plugin_delivery(&self, delivery_id: &str) -> Result<PluginEventDelivery> {
        self.db
            .get(DELIVERIES, delivery_id)?
            .ok_or_else(|| error("not_found"))
    }

    pub async fn resolve_plugin_event(
        &self,
        delivery_id: &str,
        revision: &str,
        resolution: PluginEventResolution,
        confirmed: bool,
    ) -> Result<PluginEventDelivery> {
        if !confirmed {
            return Err(error("plugin_event_confirmation"));
        }
        let _guard = self.plugin_gate.write().await;
        let mut delivery = self.plugin_delivery(delivery_id)?;
        if delivery.revision != revision {
            return Err(error("plugin_event_changed"));
        }
        if !matches!(
            delivery.state,
            PluginDeliveryState::Queued | PluginDeliveryState::Review
        ) {
            return Err(error("plugin_event_state"));
        }
        delivery.state = match resolution {
            PluginEventResolution::Retry => {
                if delivery.state != PluginDeliveryState::Review || delivery.attempts.len() >= 20 {
                    return Err(error("plugin_event_state"));
                }
                let (_, manifest) = self.resolve_plugin(&delivery.plugin_id)?;
                if !manifest.events.iter().any(|binding| {
                    binding.event == delivery.event.kind && binding.method == delivery.method
                }) {
                    return Err(error("plugin_event_binding"));
                }
                if delivery.data.is_null() {
                    return Err(error("plugin_event_payload"));
                }
                self.plugin_invocation_context(&manifest)?;
                delivery.installation_revision = self.plugin_info(&delivery.plugin_id)?.revision;
                delivery.configuration_revision = self
                    .plugin_configuration_snapshot(&delivery.plugin_id)?
                    .revision;
                PluginDeliveryState::Queued
            }
            PluginEventResolution::Acknowledge => {
                if delivery.state != PluginDeliveryState::Review {
                    return Err(error("plugin_event_state"));
                }
                PluginDeliveryState::Acknowledged
            }
            PluginEventResolution::Skip => PluginDeliveryState::Skipped,
        };
        delivery.revision = id();
        delivery.error_code = None;
        delivery.updated_at = now();
        self.db.store_plugin_delivery(&delivery, revision)?;
        self.emit("plugins", "Plugin event reviewed");
        Ok(delivery)
    }

    pub async fn process_plugin_events(self: &Arc<Self>) -> Result<()> {
        let _permit = self
            .plugin_event_gate
            .try_acquire()
            .map_err(|_| error("busy"))?;
        // Exclusive worker ownership proves no event call is live. This also
        // recovers a cancelled worker or a failed result commit without replay.
        self.db.recover_plugin_events()?;
        self.collect_plugin_events().await?;
        let deliveries = self.db.list::<PluginEventDelivery>(DELIVERIES)?;
        let subscriptions = self.db.list::<PluginEventSubscription>(SUBSCRIPTIONS)?;
        let mut queued = deliveries
            .iter()
            .filter(|delivery| delivery.state == PluginDeliveryState::Queued)
            .filter(|delivery| {
                !deliveries.iter().any(|other| {
                    other.plugin_id == delivery.plugin_id
                        && matches!(
                            other.state,
                            PluginDeliveryState::Review | PluginDeliveryState::Running
                        )
                        && other.event.sequence < delivery.event.sequence
                })
            })
            .filter(|delivery| {
                !subscriptions.iter().any(|subscription| {
                    subscription.plugin_id == delivery.plugin_id
                        && subscription.cursor < delivery.event.sequence
                })
            })
            .cloned()
            .collect::<Vec<_>>();
        queued.sort_by(|a, b| {
            a.event
                .sequence
                .cmp(&b.event.sequence)
                .then(a.id.cmp(&b.id))
        });
        queued.truncate(32);
        for delivery in queued {
            let delivery_id = delivery.id.clone();
            if let Err(error) = self
                .ensure_python_plugin_initialized(&delivery.plugin_id)
                .await
            {
                let mut delivery = self.plugin_delivery(&delivery_id)?;
                if delivery.state == PluginDeliveryState::Queued {
                    let previous = delivery.revision.clone();
                    delivery.revision = id();
                    delivery.state = PluginDeliveryState::Review;
                    delivery.error_code = Some(error.code.clone());
                    delivery.updated_at = now();
                    self.db.store_plugin_delivery(&delivery, &previous)?;
                    self.emit("plugins", "Plugin initialization needs review");
                }
                tracing::warn!(plugin = %delivery.plugin_id, code = %error.code, "Plugin initialization failed; event delivery needs review");
                continue;
            }
            let _execution = self
                .plugin_execution_gate
                .acquire()
                .await
                .map_err(|_| error("plugin_io"))?;
            let _guard = self.plugin_gate.read().await;
            let mut delivery = self.plugin_delivery(&delivery_id)?;
            if delivery.state != PluginDeliveryState::Queued {
                continue;
            }
            let blocked = self
                .db
                .list::<PluginEventDelivery>(DELIVERIES)?
                .into_iter()
                .any(|other| {
                    other.plugin_id == delivery.plugin_id
                        && matches!(
                            other.state,
                            PluginDeliveryState::Review | PluginDeliveryState::Running
                        )
                        && other.event.sequence < delivery.event.sequence
                });
            if blocked {
                continue;
            }
            let prepared = (|| {
                let (root, manifest) = self.resolve_plugin(&delivery.plugin_id)?;
                if self.plugin_info(&delivery.plugin_id)?.revision != delivery.installation_revision
                    || self
                        .plugin_configuration_snapshot(&delivery.plugin_id)?
                        .revision
                        != delivery.configuration_revision
                {
                    return Err(error("plugin_event_changed"));
                }
                if !manifest
                    .events
                    .iter()
                    .any(|b| b.event == delivery.event.kind && b.method == delivery.method)
                {
                    return Err(error("plugin_event_binding"));
                }
                if delivery.data.is_null() {
                    return Err(error("plugin_event_payload"));
                }
                let context = self.plugin_invocation_context(&manifest)?;
                let data = self.root.join("plugin-data").join(&delivery.plugin_id);
                std::fs::create_dir_all(&data)?;
                Ok((root, manifest, context, data))
            })();
            let previous = delivery.revision.clone();
            delivery.revision = id();
            delivery.updated_at = now();
            let (root, manifest, context, data) = match prepared {
                Ok(value) => value,
                Err(error) => {
                    delivery.state = PluginDeliveryState::Review;
                    delivery.error_code = Some(error.code);
                    self.db.store_plugin_delivery(&delivery, &previous)?;
                    self.emit("plugins", "Plugin event needs review");
                    continue;
                }
            };
            delivery.state = PluginDeliveryState::Running;
            delivery.attempts.push(PluginEventAttempt {
                installation_revision: delivery.installation_revision.clone(),
                configuration_revision: delivery.configuration_revision.clone(),
                started_at: delivery.updated_at.clone(),
                finished_at: None,
                error_code: None,
            });
            self.db.store_plugin_delivery(&delivery, &previous)?;
            self.emit("plugins", "Plugin event started");
            let params =
                json!({"delivery_id":delivery.id,"event":delivery.event,"data":delivery.data});
            let outcome = if manifest.uses_session() {
                self.invoke_plugin_session(crate::service::PluginSessionCall {
                    root: &root,
                    plugin: &manifest,
                    method: &delivery.method,
                    params,
                    data: &data,
                    context,
                })
                .await
            } else {
                super::invoke_with_context(
                    &root,
                    &manifest,
                    &delivery.method,
                    params,
                    Some(&data),
                    context,
                )
                .await
            }
            .and_then(|result| {
                fn shallow(value: &Value, depth: usize) -> bool {
                    depth <= 32
                        && match value {
                            Value::Array(values) => values.iter().all(|v| shallow(v, depth + 1)),
                            Value::Object(values) => values.values().all(|v| shallow(v, depth + 1)),
                            _ => true,
                        }
                }
                if serde_json::to_vec(&result)?.len() > 65_536 || !shallow(&result, 0) {
                    return Err(error("plugin_event_output"));
                }
                Ok(result)
            });
            let previous = delivery.revision.clone();
            delivery.revision = id();
            delivery.updated_at = now();
            delivery.error_code = outcome.as_ref().err().map(|e| e.code.clone());
            delivery.state = if outcome.is_ok() {
                PluginDeliveryState::Succeeded
            } else {
                PluginDeliveryState::Review
            };
            delivery.result = outcome.ok();
            if let Some(attempt) = delivery.attempts.last_mut() {
                attempt.finished_at = Some(delivery.updated_at.clone());
                attempt.error_code = delivery.error_code.clone();
            }
            self.db.store_plugin_delivery(&delivery, &previous)?;
            self.emit("plugins", "Plugin event finished");
        }
        Ok(())
    }

    pub async fn run_plugin_event_worker(self: Arc<Self>) {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(5));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            interval.tick().await;
            if let Err(error) = self.process_plugin_events().await {
                tracing::warn!(code=%error.code,"Plugin event delivery cycle failed");
            }
        }
    }
}
