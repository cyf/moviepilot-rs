//! Generated, provider-neutral descriptions of the desktop's typed command boundary.
//!
//! The CLI and MCP use the same command deserialization and engine services as
//! Tauri. Schemas are generated from ts-rs declarations, never hand-maintained
//! copies of request models. See `tools/bindings/operations.ts`.
use crate::{commands::CommandRequest, AppError, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::OnceLock;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Operation {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
    pub read_only: bool,
    pub mcp_exposed: bool,
    pub has_args: bool,
}

pub fn catalog() -> &'static [Operation] {
    static CATALOG: OnceLock<Vec<Operation>> = OnceLock::new();
    CATALOG.get_or_init(|| {
        serde_json::from_str(include_str!("catalog.json"))
            .expect("operation schemas are checked at generation time")
    })
}

pub fn find(name: &str) -> Option<&'static Operation> {
    catalog().iter().find(|operation| operation.name == name)
}

fn invalid() -> AppError {
    // Do not echo credential-bearing argument content in protocol errors.
    AppError::new(
        "operation_arguments",
        "Arguments do not match this operation's schema. Use mpc describe OPERATION to inspect its fields.",
    )
}

/// Reject malformed values and unknown fields before entering the engine.
/// Argument and execution errors intentionally retain the shared AppError type.
pub fn deserialize(name: &str, args: &Value) -> Result<CommandRequest> {
    let operation = find(name)
        .ok_or_else(|| AppError::new("operation_unknown", "Unknown application operation."))?;
    if !args.is_object()
        || !matches_schema(args, &operation.input_schema, &operation.input_schema, 0)
    {
        return Err(invalid());
    }
    let request = if operation.has_args {
        json!({"type": name, "args": args})
    } else {
        json!({"type": name})
    };
    serde_json::from_value(request).map_err(|_| invalid())
}

// The generator emits this deliberately small structural schema vocabulary.
// Typed serde deserialization supplies Rust integer/range and enum checking;
// services continue to enforce business constraints and confirmation/revisions.
fn matches_schema(value: &Value, schema: &Value, root: &Value, depth: usize) -> bool {
    if depth > 128 {
        return false;
    }
    if let Some(reference) = schema.get("$ref").and_then(Value::as_str) {
        return reference
            .strip_prefix("#/$defs/")
            .and_then(|name| root.get("$defs")?.get(name))
            .is_some_and(|target| matches_schema(value, target, root, depth + 1));
    }
    if let Some(choices) = schema.get("anyOf").and_then(Value::as_array) {
        return choices
            .iter()
            .any(|choice| matches_schema(value, choice, root, depth + 1));
    }
    if schema
        .get("const")
        .is_some_and(|constant| value != constant)
    {
        return false;
    }
    match schema.get("type").and_then(Value::as_str) {
        Some("string") => value.is_string(),
        Some("number") => value.is_number(),
        Some("boolean") => value.is_boolean(),
        Some("null") => value.is_null(),
        Some("array") => value.as_array().is_some_and(|items| {
            schema.get("items").is_some_and(|item_schema| {
                items
                    .iter()
                    .all(|item| matches_schema(item, item_schema, root, depth + 1))
            })
        }),
        Some("object") => value.as_object().is_some_and(|object| {
            if schema
                .get("required")
                .and_then(Value::as_array)
                .is_some_and(|required| {
                    required
                        .iter()
                        .any(|key| key.as_str().is_none_or(|key| !object.contains_key(key)))
                })
            {
                return false;
            }
            object.iter().all(|(key, value)| {
                if let Some(property) = schema.get("properties").and_then(|props| props.get(key)) {
                    return matches_schema(value, property, root, depth + 1);
                }
                match schema.get("additionalProperties") {
                    Some(Value::Bool(false)) => false,
                    Some(Value::Object(_)) => {
                        matches_schema(value, &schema["additionalProperties"], root, depth + 1)
                    }
                    _ => true,
                }
            })
        }),
        None => true,
        _ => false,
    }
}
