//! Scheduling for legacy Python plugin services.
//!
//! Plugins commonly return an interval service from `get_service`.
//! The compatibility host serializes the callable as a dotted handle; this
//! module keeps the schedule in the engine's document store and asks the live
//! session to execute the handle when it is due.  Schedules are deliberately
//! bounded and failures are retried on the next interval without replaying a
//! call whose result is unknown.

use crate::{models::PluginRuntimeKind, Engine, Result};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::Arc;

const COLLECTION: &str = "plugin_service_schedules";
const POLL_SECONDS: u64 = 5;
const MIN_INTERVAL_SECONDS: u64 = 5;
const MAX_INTERVAL_SECONDS: u64 = 31_536_000;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ScheduleState {
    next_at: String,
    #[serde(default)]
    interval_seconds: u64,
    #[serde(default)]
    last_error: Option<String>,
    /// Set before invoking a plugin service. If the daemon stops while the
    /// call is in flight, the next daemon must not replay an effect whose
    /// result is unknown.
    #[serde(default)]
    running: bool,
}

fn interval_seconds(service: &Value) -> Option<u64> {
    let trigger = service.get("trigger").and_then(Value::as_str)?;
    if trigger != "interval" {
        return None;
    }
    let value = service
        .get("kwargs")
        .and_then(|value| value.get("seconds"))
        .or_else(|| service.get("seconds"))
        .and_then(Value::as_u64)?;
    Some(value.clamp(MIN_INTERVAL_SECONDS, MAX_INTERVAL_SECONDS))
}

fn handle(service: &Value) -> Option<&str> {
    let value = service.get("func").and_then(Value::as_str)?;
    (!value.is_empty() && value.len() <= 256).then_some(value)
}

fn service_id(service: &Value, handle: &str) -> String {
    service
        .get("id")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty() && value.len() <= 128)
        .unwrap_or(handle)
        .to_owned()
}

fn due(state: Option<ScheduleState>, seconds: u64, now: DateTime<Utc>) -> bool {
    state
        .filter(|state| state.interval_seconds == seconds)
        .and_then(|state| DateTime::parse_from_rfc3339(&state.next_at).ok())
        .map(|at| at.with_timezone(&Utc) <= now)
        .unwrap_or(true)
}

impl Engine {
    /// Run the bounded interval-service poller. The daemon owns this task and
    /// aborts it during shutdown, just like the other background workers.
    pub async fn run_plugin_service_worker(self: Arc<Self>) {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(POLL_SECONDS));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            interval.tick().await;
            if let Err(error) = self.run_plugin_services_once().await {
                tracing::warn!(code = %error.code, "Plugin service poll failed");
            }
        }
    }

    async fn run_plugin_services_once(self: &Arc<Self>) -> Result<()> {
        let plugins = self.plugin_catalog()?;
        for info in plugins.into_iter().filter(|info| {
            info.enabled
                && info.error_code.is_none()
                && info.manifest.as_ref().is_some_and(|manifest| {
                    manifest.uses_session()
                        && manifest
                            .runtime
                            .as_ref()
                            .is_some_and(|runtime| runtime.kind == PluginRuntimeKind::Python)
                })
        }) {
            if info.manifest.is_none() {
                continue;
            }
            if let Err(error) = self.ensure_python_plugin_initialized(&info.id).await {
                tracing::warn!(plugin = %info.id, code = %error.code, "Plugin initialization deferred; services remain paused");
                continue;
            }
            // Upstream services are registered only for an active plugin. A
            // compatibility package may still expose a `get_service` hook
            // while disabled, so consult its state before executing any
            // callable handle.
            let active = match self
                .invoke_plugin(&info.id, "plugin.state", json!({}))
                .await
            {
                Ok(Value::Bool(active)) => active,
                Ok(_) => false,
                Err(error) => {
                    tracing::debug!(plugin = %info.id, code = %error.code, "Plugin state unavailable; services remain paused");
                    false
                }
            };
            if !active {
                continue;
            }
            let services = match self
                .invoke_plugin(&info.id, "plugin.services", json!({}))
                .await
            {
                Ok(Value::Array(values)) => values,
                Ok(_) => continue,
                Err(error) => {
                    tracing::warn!(plugin = %info.id, code = %error.code, "Plugin service registration failed");
                    continue;
                }
            };
            for service in services {
                let Some(seconds) = interval_seconds(&service) else {
                    continue;
                };
                let Some(call_handle) = handle(&service) else {
                    tracing::warn!(plugin = %info.id, "Plugin interval service has no callable handle");
                    continue;
                };
                let key = format!("{}:{}", info.id, service_id(&service, call_handle));
                let state: Option<ScheduleState> = self.db.get(COLLECTION, &key)?;
                let current = Utc::now();
                if state.as_ref().is_some_and(|state| state.running) {
                    // A previous daemon died after admission and before it
                    // could publish a result. Advance the schedule and leave
                    // a durable review marker instead of replaying the call.
                    self.db.put(
                        COLLECTION,
                        &key,
                        &ScheduleState {
                            next_at: (current + Duration::seconds(seconds as i64)).to_rfc3339(),
                            interval_seconds: seconds,
                            last_error: Some("plugin_service_interrupted".into()),
                            running: false,
                        },
                    )?;
                    continue;
                }
                if !due(state.clone(), seconds, current) {
                    continue;
                }
                // `kwargs.seconds` is scheduler metadata. Function arguments may be supplied under
                // the explicit `args`/`call_kwargs` fields by an adapter.
                let args = service.get("args").cloned().unwrap_or_else(|| json!([]));
                let kwargs = service
                    .get("call_kwargs")
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                // Journal the admission before crossing the process boundary.
                // A crash after this write is recovered above without a
                // second external invocation.
                self.db.put(
                    COLLECTION,
                    &key,
                    &ScheduleState {
                        next_at: (current + Duration::seconds(seconds as i64)).to_rfc3339(),
                        interval_seconds: seconds,
                        last_error: None,
                        running: true,
                    },
                )?;
                let result = self
                    .invoke_plugin(
                        &info.id,
                        "plugin.call",
                        json!({"handle": call_handle, "args": args, "kwargs": kwargs}),
                    )
                    .await;
                let next = current + Duration::seconds(seconds as i64);
                let updated = ScheduleState {
                    next_at: next.to_rfc3339(),
                    interval_seconds: seconds,
                    last_error: result.as_ref().err().map(|error| error.code.clone()),
                    running: false,
                };
                self.db.put(COLLECTION, &key, &updated)?;
                if let Err(error) = result {
                    tracing::warn!(plugin = %info.id, service = %key, code = %error.code, "Plugin interval service failed");
                } else {
                    tracing::debug!(plugin = %info.id, service = %key, "Plugin interval service completed");
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "../../tests/unit/plugins/services.rs"]
mod tests;
