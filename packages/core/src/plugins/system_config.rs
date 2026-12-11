//! Permissioned system-configuration storage for compatibility plugins.
//!
//! Upstream Python plugins expect a process-wide `SystemConfigOper`.  The
//! standalone engine does not expose its internal settings documents directly
//! to plugin processes, so compatibility values live in a dedicated bounded
//! collection scoped to the calling installation. Access is granted only when
//! the reviewed manifest explicitly requests the corresponding operation;
//! values are still kept out of the ordinary settings and credential stores.
use crate::{db::Database, AppError, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Reverse-call names understood by [`PluginPolicy`](super::PluginPolicy).
pub const OPERATIONS: &[&str] = &[
    "system_config_get",
    "system_config_set",
    "system_config_delete",
];

const MAX_KEY: usize = 128;
const MAX_VALUE: usize = 128 * 1024;
const MAX_KEYS: usize = 512;

#[derive(Debug, Serialize, Deserialize)]
struct Stored {
    key: String,
    value: Value,
}

fn invalid(message: &str) -> AppError {
    AppError::new("plugin_system_config", message)
}

fn collection(plugin_id: &str) -> String {
    format!("plugin_system_config:{plugin_id}")
}

fn key(arguments: &Value) -> Result<&str> {
    arguments
        .get("key")
        .and_then(Value::as_str)
        .filter(|key| {
            !key.is_empty()
                && key.len() <= MAX_KEY
                && !key.chars().any(char::is_control)
                && !key.contains('/')
        })
        .ok_or_else(|| {
            invalid("Provide a system configuration key of at most 128 bytes without control characters.")
        })
}

/// Read one value, or the complete configuration map when no key is given.
pub fn get(db: &Database, plugin_id: &str, arguments: &Value) -> Result<Value> {
    let collection = collection(plugin_id);
    if arguments.get("key").is_some_and(|value| !value.is_null()) {
        let key = key(arguments)?;
        return Ok(db
            .get::<Stored>(&collection, key)?
            .map(|stored| stored.value)
            .unwrap_or(Value::Null));
    }
    let mut values = serde_json::Map::new();
    for stored in db.list::<Stored>(&collection)? {
        values.insert(stored.key, stored.value);
    }
    Ok(Value::Object(values))
}

/// Store one value after enforcing global bounds.
pub fn set(db: &Database, plugin_id: &str, arguments: &Value) -> Result<Value> {
    let key = key(arguments)?.to_owned();
    let value = arguments.get("value").cloned().unwrap_or(Value::Null);
    if serde_json::to_vec(&value)?.len() > MAX_VALUE {
        return Err(invalid(
            "System configuration values are limited to 128 KiB.",
        ));
    }
    let collection = collection(plugin_id);
    if db.get::<Stored>(&collection, &key)?.is_none()
        && db.list::<Stored>(&collection)?.len() >= MAX_KEYS
    {
        return Err(invalid(
            "System configuration is limited to 512 keys. Delete unused keys first.",
        ));
    }
    db.put(
        &collection,
        &key,
        &Stored {
            key: key.clone(),
            value,
        },
    )?;
    Ok(Value::Null)
}

/// Delete one value. Missing keys are harmless.
pub fn delete(db: &Database, plugin_id: &str, arguments: &Value) -> Result<Value> {
    let key = key(arguments)?;
    db.delete(&collection(plugin_id), key)?;
    Ok(Value::Null)
}

#[cfg(test)]
#[path = "../../tests/unit/plugins/system_config.rs"]
mod tests;
