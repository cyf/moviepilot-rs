//! Expressions see JSON snapshots only. No application services, loaders or callable inputs.
use crate::{models::*, AppError, Result};
use minijinja::{value::ValueKind, Environment, UndefinedBehavior, Value};
use serde_json::{json, Map, Value as Json};
use std::collections::HashSet;
use std::io::Write;

const MAX_EXPRESSION: usize = 4096;
const MAX_OUTPUT: usize = 65536;
fn expression_error() -> AppError {
    AppError::new("workflow_expression", "Check the expression, available predecessor outputs and value types. Calls, filters and arithmetic are not supported.")
}
fn input_error() -> AppError {
    AppError::new("workflow_input", "The expression must produce a valid action input within its type, policy, JSON size and depth limits.")
}
fn output_error() -> AppError {
    AppError::new("workflow_output", "The action result exceeds 64 KiB or the supported JSON depth. Check external effects before retrying.")
}
fn environment() -> Environment<'static> {
    let mut env = Environment::new();
    env.set_undefined_behavior(UndefinedBehavior::Strict);
    env.set_fuel(Some(20_000));
    env.set_recursion_limit(32);
    env
}

// Restrict allocation-producing operators before compilation. Fuel alone cannot bound a huge
// string repetition/range/filter. Parentheses group expressions; they may never invoke a value.
fn check_syntax(source: &str) -> Result<()> {
    if source.trim().is_empty() || source.len() > MAX_EXPRESSION {
        return Err(expression_error());
    }
    let mut chars = source.chars().peekable();
    let mut previous = String::new();
    let mut depth = 0_u32;
    while let Some(c) = chars.next() {
        if c.is_whitespace() {
            continue;
        }
        if c == '\'' || c == '"' {
            let mut closed = false;
            while let Some(next) = chars.next() {
                if next == '\\' {
                    chars.next();
                } else if next == c {
                    closed = true;
                    break;
                }
            }
            if !closed {
                return Err(expression_error());
            }
            previous = "value".into();
        } else if c.is_alphanumeric() || c == '_' {
            previous.clear();
            previous.push(c);
            while let Some(next) = chars.next_if(|c| c.is_alphanumeric() || *c == '_') {
                previous.push(next);
            }
        } else {
            if !"[]{}.,:<>=!()".contains(c) {
                return Err(expression_error());
            }
            if c == '('
                && !matches!(
                    previous.as_str(),
                    "" | "("
                        | "["
                        | "{"
                        | ":"
                        | ","
                        | "<"
                        | ">"
                        | "="
                        | "!"
                        | "and"
                        | "or"
                        | "not"
                        | "in"
                        | "if"
                        | "else"
                )
            {
                return Err(expression_error());
            }
            if "([{".contains(c) {
                depth += 1;
                if depth > 32 {
                    return Err(expression_error());
                }
            } else if ")]}".contains(c) {
                depth = depth.checked_sub(1).ok_or_else(expression_error)?;
            }
            previous = c.to_string();
        }
    }
    Ok(())
}
pub(super) fn check_expression(source: &str) -> Result<()> {
    check_syntax(source)?;
    let env = environment();
    let compiled = env
        .compile_expression(source)
        .map_err(|_| expression_error())?;
    if compiled.undeclared_variables(false).iter().any(|name| {
        !["run", "event", "webhook", "nodes", "outputs", "merged"].contains(&name.as_str())
    }) {
        return Err(expression_error());
    }
    Ok(())
}
pub(super) fn validate(node: &WorkflowNode) -> Result<()> {
    if node.when.len() > MAX_EXPRESSION {
        return Err(expression_error());
    }
    if !node.when.trim().is_empty() {
        check_expression(&node.when)?;
    }
    if let WorkflowAction::InvokePlugin { params, .. } = &node.action {
        check_output(params).map_err(|_| input_error())?;
    }
    for (key, expression) in &node.inputs {
        let supported = matches!(
            (&node.action, key.as_str()),
            (WorkflowAction::Notify { .. }, "message")
                | (WorkflowAction::NotifyWorkflowResult { .. }, "channel_ids")
                | (WorkflowAction::Note { .. }, "text")
                | (WorkflowAction::OrganizeDownloads { .. }, "task_ids")
                | (
                    WorkflowAction::FetchDownloads { .. } | WorkflowAction::AwaitDownloads { .. },
                    "task_ids" | "wait_seconds"
                )
                | (WorkflowAction::OrganizeIntake { .. }, "entries")
                | (WorkflowAction::TransferStorage { .. }, "review" | "reviews")
                | (
                    WorkflowAction::ScanStorage { .. } | WorkflowAction::ScanStorageChanges { .. },
                    "request"
                )
                | (WorkflowAction::RecognizeStorage { .. }, "files")
                | (
                    WorkflowAction::PreviewStorageOrganization { .. }
                        | WorkflowAction::OrganizeStorage { .. },
                    "files" | "target"
                )
                | (WorkflowAction::ScrapeWebdav { .. }, "files")
                | (WorkflowAction::FetchRss { .. }, "feed_id" | "max_items")
                | (
                    WorkflowAction::ScrapeLibraryFiles { .. },
                    "batch_id" | "item_ids"
                )
                | (WorkflowAction::Wait { .. }, "seconds")
                | (WorkflowAction::InvokePlugin { .. }, "params")
                | (WorkflowAction::FetchMedia { .. }, "request")
                | (WorkflowAction::FilterMedia { .. }, "medias" | "filter")
                | (WorkflowAction::AddSubscriptions { .. }, "medias" | "policy")
                | (WorkflowAction::SearchResources { .. }, "request")
                | (WorkflowAction::SearchResources { .. }, "medias")
                | (
                    WorkflowAction::FilterResources { .. },
                    "resources" | "filter"
                )
                | (
                    WorkflowAction::DownloadResources { .. },
                    "resources" | "policy"
                )
        );
        if !supported {
            return Err(input_error());
        }
        check_expression(expression)?;
    }
    if matches!(node.action, WorkflowAction::SearchResources { .. })
        && node.inputs.contains_key("request")
        && node.inputs.contains_key("medias")
    {
        return Err(input_error());
    }
    Ok(())
}
pub(super) fn context(run: &WorkflowRun, node_id: &str) -> Json {
    // Only ancestors are readable. Definition order and unrelated branches cannot change inputs.
    let ancestors = super::ancestors(&run.definition, node_id);
    let mut outputs = Map::new();
    let mut nodes = Map::new();
    for node in run
        .nodes
        .iter()
        .filter(|node| ancestors.contains(node.node_id.as_str()))
    {
        let output = node
            .output
            .as_ref()
            .filter(|_| node.state == WorkflowNodeState::Succeeded);
        nodes.insert(
            node.node_id.clone(),
            json!({
                "state":node.state,"attempts":node.attempts,"error_code":node.error_code,
                "output_available":output.is_some(),
            }),
        );
        if let Some(output) = output {
            outputs.insert(node.node_id.clone(), output.value.clone());
        }
    }
    let mut merged = Map::new();
    if let Some(node) = run.definition.nodes.iter().find(|node| node.id == node_id) {
        for (field, expression) in &node.inputs {
            let scrape_destinations = field == "files"
                && matches!(node.action, WorkflowAction::ScrapeWebdav { .. })
                && expression == "merged.scrape_files";
            if !scrape_destinations && expression != &format!("merged.{field}") {
                continue;
            }
            let sources = super::upstream::list_sources(&run.definition.edges, node_id, |id| {
                run.definition
                    .nodes
                    .iter()
                    .find(|node| node.id == id)
                    .and_then(|node| super::upstream::list_output(&node.action))
                    == Some(field)
            });
            let mut seen = HashSet::new();
            let mut items = Vec::new();
            let mut size = 0usize;
            for item in sources
                .into_iter()
                .filter_map(|source| {
                    let uses_destinations = scrape_destinations
                        && run.definition.nodes.iter().any(|node| {
                            node.id == source
                                && matches!(node.action, WorkflowAction::OrganizeStorage { .. })
                        });
                    let output_field = if uses_destinations {
                        "destinations"
                    } else {
                        field
                    };
                    outputs
                        .get(source)
                        .and_then(|output| output[output_field].as_array())
                })
                .flatten()
            {
                let key = match field.as_str() {
                    "medias" => json!([item["provider"], item["kind"], item["id"]]),
                    "resources" => item["id"].clone(),
                    "files" => json!([item["root_id"], item["path"], item["revision"]]),
                    _ => item.clone(),
                };
                if seen.insert(key) {
                    size = size.saturating_add(item.to_string().len() + 1);
                    if size >= MAX_OUTPUT {
                        break;
                    }
                    items.push(item.clone());
                }
            }
            if size < MAX_OUTPUT {
                let name = if scrape_destinations {
                    "scrape_files".into()
                } else {
                    field.clone()
                };
                merged.insert(name, json!(items));
            }
        }
    }
    json!({
        "run":{"id":run.id,"workflow_id":run.workflow_id,"name":run.definition.name,
            "created_at":run.created_at,"trigger":run.trigger},
        "event":run.event,"webhook":run.webhook_payload,"nodes":nodes,"outputs":outputs,"merged":merged,
    })
}
fn evaluate(source: &str, context: &Json) -> Result<Value> {
    check_expression(source)?;
    environment()
        .compile_expression(source)
        .map_err(|_| expression_error())?
        .eval(minijinja::value::Serde(context))
        .map_err(|_| expression_error())
}
pub(super) fn enabled(node: &WorkflowNode, context: &Json) -> Result<bool> {
    if node.when.trim().is_empty() {
        return Ok(true);
    }
    let value = evaluate(&node.when, context)?;
    if value.kind() != ValueKind::Bool {
        return Err(expression_error());
    }
    Ok(value.is_true())
}
// Undefined is an error even inside a list/map; JSON serialization would otherwise turn it null.
fn check_value(value: &Value, depth: usize, remaining: &mut usize) -> Result<()> {
    if depth > 32 || value.is_undefined() {
        return Err(expression_error());
    }
    *remaining = remaining.checked_sub(1).ok_or_else(input_error)?;
    if matches!(value.kind(), ValueKind::Seq | ValueKind::Map) {
        for item in value.try_iter().map_err(|_| expression_error())? {
            let item = if value.kind() == ValueKind::Map {
                value.get_item(&item).map_err(|_| expression_error())?
            } else {
                item
            };
            check_value(&item, depth + 1, remaining)?;
        }
    }
    Ok(())
}
struct BoundedJson(Vec<u8>);
impl Write for BoundedJson {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if self.0.len() + bytes.len() > MAX_OUTPUT {
            return Err(std::io::Error::other("Workflow JSON exceeds 64 KiB."));
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
pub(super) fn check_output(value: &Json) -> Result<()> {
    fn depth(value: &Json, level: usize) -> bool {
        level <= 32
            && match value {
                Json::Array(items) => items.iter().all(|item| depth(item, level + 1)),
                Json::Object(items) => items.values().all(|item| depth(item, level + 1)),
                _ => true,
            }
    }
    if !depth(value, 0) {
        return Err(output_error());
    }
    serde_json::to_writer(BoundedJson(Vec::new()), value).map_err(|_| output_error())
}
pub(super) fn action(node: &WorkflowNode, context: &Json) -> Result<WorkflowAction> {
    let mut action = serde_json::to_value(&node.action)?;
    for (key, expression) in &node.inputs {
        let value = evaluate(expression, context)?;
        // Limit traversal too: nested containers can reference the same predecessor many times.
        let mut remaining = MAX_OUTPUT;
        check_value(&value, 0, &mut remaining)?;
        let mut output = BoundedJson(Vec::new());
        serde_json::to_writer(&mut output, &value).map_err(|_| input_error())?;
        let target =
            if matches!(node.action, WorkflowAction::SearchResources { .. }) && key == "medias" {
                &mut action["request"]["medias"]
            } else {
                &mut action[key]
            };
        *target = serde_json::from_slice(&output.0).map_err(|_| input_error())?;
    }
    let action: WorkflowAction = serde_json::from_value(action).map_err(|_| input_error())?;
    match &action {
        WorkflowAction::Notify { message } if message.trim().is_empty() || message.len() > 4000 => {
            return Err(input_error())
        }
        WorkflowAction::Wait { seconds } if !(1..=3600).contains(seconds) => {
            return Err(input_error())
        }
        WorkflowAction::InvokePlugin { params, .. }
            if serde_json::to_vec(params)?.len() > MAX_OUTPUT =>
        {
            return Err(input_error())
        }
        _ => {}
    }
    super::media::validate(&action).map_err(|_| input_error())?;
    super::resources::validate(&action).map_err(|_| input_error())?;
    super::organization::validate(&action).map_err(|_| input_error())?;
    super::messages::validate(&action).map_err(|_| input_error())?;
    Ok(action)
}
