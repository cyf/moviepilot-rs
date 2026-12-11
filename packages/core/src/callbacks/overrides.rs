//! Plugin `webhook_parser` overrides for media-server callbacks.
//!
//! Plugin parsers run before the built-in Emby, Jellyfin, and Plex parsers.
//! The first nonempty result is kept.
use super::{error, CallbackInput, MediaServerCallback};
use crate::{AppError, Engine, Result};
use serde_json::{json, Value};
use std::sync::Arc;

/// Capability or method name for plugin webhook parsing.
pub const WEBHOOK_PARSER_CAPABILITY: &str = "webhook_parser";

fn parse_override(value: Value) -> Result<Option<MediaServerCallback>> {
    match value {
        Value::Null => Ok(None),
        Value::Object(_) => {
            let event: MediaServerCallback = serde_json::from_value(value).map_err(|_| {
                AppError::new(
                    "callback_payload",
                    "A webhook_parser plugin returned an invalid callback event.",
                )
            })?;
            event.validate()?;
            Ok(Some(event))
        }
        _ => Err(AppError::new(
            "callback_payload",
            "A webhook_parser plugin must return null or a callback event object.",
        )),
    }
}

/// Ask enabled plugins for a normalized callback before built-in parsers run.
pub(super) async fn try_plugin_parsers(
    engine: &Arc<Engine>,
    input: &CallbackInput,
) -> Result<Option<MediaServerCallback>> {
    let mut plugins = engine.plugins()?;
    plugins.retain(|plugin| {
        plugin
            .capabilities
            .iter()
            .any(|capability| capability == WEBHOOK_PARSER_CAPABILITY)
    });
    plugins.sort_by(|left, right| {
        (left.order.unwrap_or(i32::MAX), left.id.as_str())
            .cmp(&(right.order.unwrap_or(i32::MAX), right.id.as_str()))
    });
    if plugins.is_empty() {
        return Ok(None);
    }
    let params = json!({
        "body": input.body.clone().unwrap_or(Value::Null),
        "form": &input.form,
        "args": &input.query,
    });
    for plugin in plugins {
        match engine
            .invoke_plugin(&plugin.id, WEBHOOK_PARSER_CAPABILITY, params.clone())
            .await
        {
            Ok(value) => {
                if let Some(event) = parse_override(value)? {
                    if serde_json::to_vec(&event)?.len() > 48 * 1024 {
                        return Err(error("callback_payload"));
                    }
                    return Ok(Some(event));
                }
            }
            // Skip plugins that decline or cannot handle this envelope.
            Err(error)
                if matches!(
                    error.code.as_str(),
                    "plugin_capability"
                        | "plugin_method"
                        | "plugin_runtime"
                        | "plugin_unavailable"
                        | "plugin_io"
                ) => {}
            Err(error)
                if matches!(
                    error.code.as_str(),
                    "callback_payload" | "callback_identity"
                ) =>
            {
                return Err(error);
            }
            Err(_) => {}
        }
    }
    Ok(None)
}

#[cfg(test)]
#[path = "../../tests/unit/callbacks/overrides.rs"]
mod tests;
