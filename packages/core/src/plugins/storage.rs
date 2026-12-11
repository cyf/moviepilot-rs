//! Per-installation key/value storage for plugin sessions.
//!
//! The plugin id comes from the authenticated session, never from the call
//! arguments, so one plugin cannot reach another installation's data. A value is
//! bounded so a plugin cannot fill the profile database.
use crate::{db::Database, AppError, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Operations that need no explicit permission because they only touch the
/// calling installation's own key space.
pub const STORAGE_OPERATIONS: &[&str] = &["plugin_data_get", "plugin_data_save", "plugin_data_del"];
const MAX_KEY: usize = 128;
const MAX_VALUE: usize = 64 * 1024;
const MAX_KEYS: usize = 256;

#[derive(Serialize, Deserialize)]
struct Stored {
    key: String,
    value: Value,
}

fn invalid(message: &str) -> AppError {
    AppError::new("plugin_storage", message)
}

fn collection(plugin_id: &str) -> String {
    format!("plugin_data:{plugin_id}")
}

fn key(arguments: &Value) -> Result<&str> {
    arguments
        .get("key")
        .and_then(Value::as_str)
        .filter(|key| !key.is_empty() && key.len() <= MAX_KEY && !key.chars().any(char::is_control))
        .ok_or_else(|| invalid("Provide a key of at most 128 bytes without control characters."))
}

/// Return one value, or every value when no key is given.
pub fn get(db: &Database, plugin_id: &str, arguments: &Value) -> Result<Value> {
    let collection = collection(plugin_id);
    if arguments.get("key").is_some_and(|key| !key.is_null()) {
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

/// Store one value after enforcing the per-installation bounds.
pub fn save(db: &Database, plugin_id: &str, arguments: &Value) -> Result<Value> {
    let key = key(arguments)?.to_string();
    let value = arguments.get("value").cloned().unwrap_or(Value::Null);
    if serde_json::to_vec(&value)?.len() > MAX_VALUE {
        return Err(invalid("Plugin data values are limited to 64 KiB."));
    }
    let collection = collection(plugin_id);
    if db.get::<Stored>(&collection, &key)?.is_none()
        && db.list::<Stored>(&collection)?.len() >= MAX_KEYS
    {
        return Err(invalid(
            "Plugin data is limited to 256 keys. Delete unused keys first.",
        ));
    }
    let stored = Stored {
        key: key.clone(),
        value,
    };
    db.put(&collection, &key, &stored)?;
    Ok(Value::Null)
}

/// Delete one value. Deleting a missing key is not an error.
pub fn delete(db: &Database, plugin_id: &str, arguments: &Value) -> Result<Value> {
    let key = key(arguments)?;
    db.delete(&collection(plugin_id), key)?;
    Ok(Value::Null)
}
