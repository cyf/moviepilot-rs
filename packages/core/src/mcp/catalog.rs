use crate::{tools::ServiceTool, AppError, Result};
use serde_json::{json, Value};

pub(crate) fn compact_schema(schema: &mut Value) -> Result<()> {
    if serde_json::to_vec(schema)?.len() <= 5000 {
        return Ok(());
    }
    fn project(value: &mut Value) {
        let Some(schema) = value.as_object_mut() else {
            return;
        };
        for key in [
            "$defs",
            "definitions",
            "oneOf",
            "anyOf",
            "allOf",
            "$ref",
            "$dynamicRef",
        ] {
            schema.remove(key);
        }
        for key in ["properties", "patternProperties", "dependentSchemas"] {
            if let Some(fields) = schema.get_mut(key).and_then(Value::as_object_mut) {
                for field in fields.values_mut() {
                    project(field);
                }
            }
        }
        for key in [
            "items",
            "prefixItems",
            "additionalProperties",
            "not",
            "if",
            "then",
            "else",
        ] {
            if let Some(value) = schema.get_mut(key) {
                if let Some(items) = value.as_array_mut() {
                    items.iter_mut().for_each(project);
                } else {
                    project(value);
                }
            }
        }
    }
    project(schema);
    if let Some(schema) = schema.as_object_mut() {
        schema.insert("type".into(), json!("object"));
        schema.insert("x-moviepilot-schema-projection".into(), json!("compact"));
    }
    Ok(())
}

/// Bound schema responses while keeping each tool's referenced definitions together.
/// Cursors belong to a specific configuration revision and cannot cross revisions.
pub fn tool_page(tools: &[ServiceTool], revision: &str, cursor: Option<&Value>) -> Result<Value> {
    let invalid = || AppError::new("mcp_cursor", "Reload the tool list from its first page.");
    let offset = match cursor {
        None => 0,
        Some(cursor) => {
            let (generation, offset) = cursor
                .as_str()
                .and_then(|s| s.rsplit_once(':'))
                .ok_or_else(invalid)?;
            let offset: usize = offset.parse().map_err(|_| invalid())?;
            if generation != revision || offset == 0 || offset >= tools.len() {
                return Err(invalid());
            }
            offset
        }
    };
    let mut page = Vec::new();
    let mut bytes = 0;
    for tool in tools.iter().skip(offset).take(16) {
        let entry = json!({"name":tool.name,"description":tool.description,"inputSchema":tool.input_schema,"annotations":{"readOnlyHint":tool.read_only,"destructiveHint":!tool.read_only,"idempotentHint":tool.read_only,"openWorldHint":true}});
        let size = serde_json::to_vec(&entry)?.len();
        if !page.is_empty() && bytes + size > 256 * 1024 {
            break;
        }
        bytes += size;
        page.push(entry);
    }
    let next = offset + page.len();
    let mut result = json!({"tools":page});
    if next < tools.len() {
        result["nextCursor"] = json!(format!("{revision}:{next}"));
    }
    Ok(result)
}
