//! Newline-delimited MCP over stdio, forwarding to the profile's existing engine.
use moviepilot_core::{
    control::Client,
    mcp::{tool_page, PROTOCOL_VERSIONS},
    operations,
    tools::ServiceTool,
    AppError, Result,
};
use serde_json::{json, Value};
use std::{collections::HashSet, path::Path};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufReader};

const MAX_MESSAGE_BYTES: usize = 1024 * 1024;

fn selected_tools(allow: &[String]) -> Result<Vec<ServiceTool>> {
    let defaults = ["dashboard", "jobs", "subscriptions", "download_history"];
    let names: Vec<&str> = if allow.is_empty() {
        defaults.to_vec()
    } else {
        allow.iter().map(String::as_str).collect()
    };
    let mut seen = HashSet::new();
    let mut tools = Vec::new();
    for name in names {
        let name = name.strip_prefix("mpc_").unwrap_or(name).replace('-', "_");
        let operation = operations::find(&name).filter(|operation| operation.mcp_exposed).ok_or_else(|| AppError::new("mcp_tool", format!("Operation {name} is unavailable through MCP. Use mpc operations for interface coverage.")))?;
        if !seen.insert(name.clone()) {
            return Err(AppError::new(
                "mcp_tool",
                "MCP tool selections must be unique.",
            ));
        }
        tools.push(ServiceTool {
            name: format!("mpc_{name}"),
            description: operation.description.clone(),
            read_only: operation.read_only,
            input_schema: operation.input_schema.clone(),
        });
    }
    tools.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(tools)
}

fn rpc_error(id: Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}
fn success(id: Value, result: Value) -> Value {
    json!({"jsonrpc":"2.0","id":id,"result":result})
}

struct Session {
    initialized: bool,
    ready: bool,
    revision: String,
}

async fn handle(
    client: &Client,
    tools: &[ServiceTool],
    session: &mut Session,
    message: Value,
) -> Option<Value> {
    let Some(object) = message.as_object() else {
        return Some(rpc_error(
            Value::Null,
            -32600,
            "Expected a single JSON-RPC object.",
        ));
    };
    let id = object.get("id").cloned();
    if message["jsonrpc"] != "2.0"
        || id.as_ref().is_some_and(|id| {
            !(id.is_i64() || id.is_u64() || id.as_str().is_some_and(|id| id.len() <= 128))
        })
    {
        return Some(rpc_error(Value::Null, -32600, "Invalid JSON-RPC envelope."));
    }
    if object.get("method").is_none()
        && (object.contains_key("result") || object.contains_key("error"))
    {
        return None;
    }
    let Some(method) = message["method"].as_str() else {
        return Some(rpc_error(
            id.unwrap_or(Value::Null),
            -32600,
            "A method is required.",
        ));
    };
    let params = object.get("params").cloned().unwrap_or_else(|| json!({}));
    if !params.is_object() {
        return id.map(|id| rpc_error(id, -32602, "Parameters must be an object."));
    }
    let Some(id) = id else {
        if method == "notifications/initialized" && session.initialized {
            session.ready = true;
        }
        // Cancellation does not replay or roll back an application action.
        return None;
    };
    if method == "initialize" {
        if session.initialized {
            return Some(rpc_error(
                id,
                -32600,
                "This session is already initialized.",
            ));
        }
        if !params["capabilities"].is_object()
            || params["clientInfo"]["name"].as_str().is_none()
            || params["clientInfo"]["version"].as_str().is_none()
            || params["protocolVersion"].as_str().is_none()
        {
            return Some(rpc_error(id, -32602, "Invalid initialization parameters."));
        }
        session.initialized = true;
        let version = params["protocolVersion"]
            .as_str()
            .filter(|version| PROTOCOL_VERSIONS.contains(version))
            .unwrap_or(PROTOCOL_VERSIONS[0]);
        return Some(success(
            id,
            json!({"protocolVersion":version,"capabilities":{"tools":{"listChanged":false},"resources":{"subscribe":false,"listChanged":false},"prompts":{"listChanged":false}},"serverInfo":{"name":"MoviePilot","version":env!("CARGO_PKG_VERSION")},"instructions":"Check jobs and history after an interruption before repeating an action."}),
        ));
    }
    if method == "ping" {
        return Some(success(id, json!({})));
    }
    if !session.ready {
        return Some(rpc_error(
            id,
            -32002,
            "Initialize the session and send notifications/initialized first.",
        ));
    }
    Some(match method {
        "resources/list" => success(
            id,
            json!({"resources":[{"uri":"moviepilot://dashboard","name":"dashboard","title":"MoviePilot dashboard","description":"Current local dashboard totals and recent jobs.","mimeType":"application/json"}]}),
        ),
        "resources/templates/list" => success(id, json!({"resourceTemplates": []})),
        "prompts/list" => success(id, json!({"prompts": []})),
        "prompts/get" => rpc_error(id, -32602, "Unknown prompt."),
        "resources/read" => {
            if params["uri"] != "moviepilot://dashboard" {
                rpc_error(id, -32602, "Unknown resource URI.")
            } else {
                match client.execute(&json!({"type":"dashboard","args":{}})).await {
                    Ok(value) => success(
                        id,
                        json!({"contents":[{"uri":"moviepilot://dashboard","mimeType":"application/json","text":serde_json::to_string(&value).unwrap_or_default()}]}),
                    ),
                    Err(error) => rpc_error(id, -32000, &error.message),
                }
            }
        }
        "tools/list" => match tool_page(tools, &session.revision, params.get("cursor")) {
            Ok(page) => success(id, page),
            Err(_) => rpc_error(id, -32602, "Reload the tool list from its first page."),
        },
        "tools/call" => {
            let Some(name) = params["name"]
                .as_str()
                .filter(|name| tools.iter().any(|tool| tool.name == *name))
            else {
                return Some(rpc_error(id, -32602, "Unknown or disabled tool."));
            };
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            if !args.is_object() || serde_json::to_vec(&args).is_ok_and(|bytes| bytes.len() > 32768)
            {
                return Some(rpc_error(
                    id,
                    -32602,
                    "Tool arguments must be an object within 32 KiB.",
                ));
            }
            let result = client
                .execute(&json!({"type":"call_service_tool","args":{"name":name,"args":args}}))
                .await;
            let (structured, is_error) = match result {
                Ok(data) => (json!({"data":data}), false),
                Err(error) => (json!({"error":error}), true),
            };
            success(
                id,
                json!({"content":[{"type":"text","text":serde_json::to_string(&structured).unwrap_or_default()}],"structuredContent":structured,"isError":is_error}),
            )
        }
        _ => rpc_error(id, -32601, "Unknown method."),
    })
}

/// Read a bounded line, including a client that never sends a newline.
async fn read_message(reader: &mut (impl AsyncBufRead + Unpin)) -> Result<Option<Vec<u8>>> {
    let mut line = Vec::new();
    loop {
        let buffer = reader.fill_buf().await?;
        if buffer.is_empty() {
            return if line.is_empty() {
                Ok(None)
            } else {
                Ok(Some(line))
            };
        }
        let end = buffer.iter().position(|byte| *byte == b'\n').map(|i| i + 1);
        let length = end.unwrap_or(buffer.len());
        if line.len().saturating_add(length) > MAX_MESSAGE_BYTES {
            return Err(AppError::new(
                "mcp_input_limit",
                "An MCP stdio message exceeds the 1 MiB input limit.",
            ));
        }
        line.extend_from_slice(&buffer[..length]);
        reader.consume(length);
        if end.is_some() {
            return Ok(Some(line));
        }
    }
}

async fn serve(
    client: Client,
    tools: Vec<ServiceTool>,
    reader: impl AsyncBufRead + Unpin,
    mut writer: impl AsyncWrite + Unpin,
) -> Result<()> {
    let mut reader = reader;
    let generation = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let mut session = Session {
        initialized: false,
        ready: false,
        revision: format!("mpd-{}-{generation}", std::process::id()),
    };
    while let Some(line) = read_message(&mut reader).await? {
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let response = match serde_json::from_slice(&line) {
            Ok(message) => handle(&client, &tools, &mut session, message).await,
            Err(_) => Some(rpc_error(Value::Null, -32700, "Invalid JSON.")),
        };
        if let Some(response) = response {
            writer.write_all(&serde_json::to_vec(&response)?).await?;
            writer.write_all(b"\n").await?;
            writer.flush().await?;
        }
    }
    Ok(())
}

pub async fn run(profile: &Path, allow: &[String], service_aware: bool) -> Result<()> {
    let tools = selected_tools(allow)?;
    let launch = moviepilot_runtime::LaunchSpec::installed()?;
    let client = if service_aware {
        moviepilot_runtime::connect_or_start_default(profile, &launch)
            .await?
            .1
    } else {
        match moviepilot_runtime::installed_service() {
            Some((machine, status)) if machine == profile => {
                moviepilot_runtime::connect_service(&machine, status).await?
            }
            _ => moviepilot_runtime::connect_or_start(profile, &launch).await?,
        }
    };
    serve(
        client,
        tools,
        BufReader::new(tokio::io::stdin()),
        tokio::io::stdout(),
    )
    .await
}

#[cfg(test)]
#[path = "../../tests/unit/daemon/mcp.rs"]
mod tests;
