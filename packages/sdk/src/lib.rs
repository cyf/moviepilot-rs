//! Native MoviePilot SDK v1: one bounded JSON-RPC request per process.
pub mod session;
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
pub use session::*;
use std::{
    io::{self, Read, Write},
    path::PathBuf,
};
pub const SDK_VERSION: u32 = 1;
pub const DATA_DIR_ENV: &str = "MOVIEPILOT_PLUGIN_DATA_DIR";
/// Typed parameters for declarative manifest event hooks. A delivery keeps its
/// ID across explicit retries; use it to deduplicate external effects.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PluginEventRequest {
    pub delivery_id: String,
    pub event: PluginEvent,
    pub data: Value,
}
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PluginEvent {
    pub sequence: u32,
    pub kind: PluginEventKind,
    pub subject_id: String,
    pub title: String,
    pub created_at: String,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginEventKind {
    DownloadCompleted,
    FilesOrganized,
    SubscriptionCompleted,
    SiteRefreshed,
    MediaServerWebhook,
}
impl PluginEventRequest {
    pub fn from_params(params: Value) -> Result<Self, RpcError> {
        let value: Self = serde_json::from_value(params)
            .map_err(|_| RpcError::new(-32602, "Invalid plugin event parameters."))?;
        if value.delivery_id.is_empty() || value.event.sequence == 0 || value.data.is_null() {
            return Err(RpcError::new(
                -32602,
                "Missing plugin event identity or snapshot.",
            ));
        }
        Ok(value)
    }
}
#[derive(Clone)]
pub struct PluginContext {
    /// Saved settings, including declared secrets. Do not return or log credentials.
    pub configuration: serde_json::Map<String, Value>,
    pub language: String,
}
impl PluginContext {
    /// Reads one declared configuration value without exposing the whole
    /// configuration map in plugin code.
    ///
    /// A missing key is `Ok(None)`. A value with the wrong type is reported as
    /// invalid plugin input and never silently coerced.
    pub fn configuration_value<T: DeserializeOwned>(
        &self,
        key: &str,
    ) -> Result<Option<T>, RpcError> {
        self.configuration
            .get(key)
            .cloned()
            .map(serde_json::from_value)
            .transpose()
            .map_err(|_| RpcError::invalid_params())
    }
}
impl std::fmt::Debug for PluginContext {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PluginContext")
            .field("language", &self.language)
            .field(
                "configuration_keys",
                &self.configuration.keys().collect::<Vec<_>>(),
            )
            .finish()
    }
}
impl Default for PluginContext {
    fn default() -> Self {
        Self {
            configuration: Default::default(),
            language: "en".into(),
        }
    }
}
fn context(request: &Value) -> Result<PluginContext, RpcError> {
    let Some(context) = request.get("context") else {
        return Ok(PluginContext::default());
    };
    let configuration = context
        .get("configuration")
        .and_then(Value::as_object)
        .cloned()
        .ok_or_else(|| RpcError::new(-32600, "Invalid plugin configuration context."))?;
    let language = context
        .get("language")
        .and_then(Value::as_str)
        .filter(|value| ["en", "zh-Hans"].contains(value))
        .ok_or_else(|| RpcError::new(-32600, "Invalid plugin language context."))?;
    Ok(PluginContext {
        configuration,
        language: language.into(),
    })
}
pub fn data_directory() -> io::Result<PathBuf> {
    std::env::var_os(DATA_DIR_ENV)
        .map(PathBuf::from)
        .map(Ok)
        .unwrap_or_else(std::env::current_dir)
}
#[derive(Debug)]
pub struct RpcError {
    pub code: i32,
    pub message: String,
}
impl RpcError {
    pub fn new(code: i32, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}
fn response(id: Value, result: Result<Value, RpcError>) -> Value {
    match result {
        Ok(value) => json!({"jsonrpc":"2.0","id":id,"result":value}),
        Err(error) => {
            json!({"jsonrpc":"2.0","id":id,"error":{"code":error.code,"message":error.message}})
        }
    }
}
/// Serve one request. Logs belong on stderr. Capabilities must also appear in manifest.json.
pub fn serve(
    capabilities: &[&str],
    handler: impl FnOnce(&str, Value) -> Result<Value, RpcError>,
) -> io::Result<()> {
    serve_io(
        io::stdin().lock(),
        io::stdout().lock(),
        capabilities,
        handler,
    )
}
pub fn serve_io(
    input: impl Read,
    output: impl Write,
    capabilities: &[&str],
    handler: impl FnOnce(&str, Value) -> Result<Value, RpcError>,
) -> io::Result<()> {
    serve_io_with_context(input, output, capabilities, |method, params, _| {
        handler(method, params)
    })
}
/// Settings arrive through stdin, independently of workflow parameters and process arguments.
pub fn serve_with_context(
    capabilities: &[&str],
    handler: impl FnOnce(&str, Value, PluginContext) -> Result<Value, RpcError>,
) -> io::Result<()> {
    serve_io_with_context(
        io::stdin().lock(),
        io::stdout().lock(),
        capabilities,
        handler,
    )
}
pub fn serve_io_with_context(
    mut input: impl Read,
    mut output: impl Write,
    capabilities: &[&str],
    handler: impl FnOnce(&str, Value, PluginContext) -> Result<Value, RpcError>,
) -> io::Result<()> {
    let mut bytes = Vec::new();
    input.by_ref().take(66_561).read_to_end(&mut bytes)?;
    let request = if bytes.len() > 66_560 {
        Err(RpcError::new(-32600, "Request envelope exceeds 65 KiB."))
    } else {
        serde_json::from_slice::<Value>(&bytes).map_err(|_| RpcError::new(-32700, "Invalid JSON."))
    };
    let result = match request {
        Err(error) => response(Value::Null, Err(error)),
        Ok(request) => {
            let id = request
                .get("id")
                .filter(|id| id.is_number() || id.is_string())
                .cloned()
                .unwrap_or(Value::Null);
            let method = request.get("method").and_then(Value::as_str);
            let result = if request["jsonrpc"] != "2.0" || id.is_null() || method.is_none() {
                Err(RpcError::new(-32600, "Invalid JSON-RPC request."))
            } else if !capabilities.contains(&method.unwrap_or_default()) {
                Err(RpcError::new(-32601, "Capability not declared."))
            } else {
                context(&request).and_then(|context| {
                    handler(
                        method.unwrap_or_default(),
                        request.get("params").cloned().unwrap_or(Value::Null),
                        context,
                    )
                })
            };
            response(id, result)
        }
    };
    let mut bytes = serde_json::to_vec(&result)?;
    if bytes.len() > 1_048_575 {
        bytes = serde_json::to_vec(&response(
            result["id"].clone(),
            Err(RpcError::new(-32000, "Result exceeds 1 MiB.")),
        ))?;
    }
    output.write_all(&bytes)?;
    output.write_all(b"\n")?;
    output.flush()
}

#[cfg(test)]
#[path = "../tests/unit/lib.rs"]
mod tests;
