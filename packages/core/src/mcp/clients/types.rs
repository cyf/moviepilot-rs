use crate::tools::ServiceTool;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum McpClientTransport {
    Stdio,
    StreamableHttp,
    Sse,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct McpClientConfig {
    pub id: String,
    pub revision: String,
    pub name: String,
    pub enabled: bool,
    pub transport: McpClientTransport,
    pub url: String,
    pub command: String,
    pub arguments: Vec<String>,
    pub working_directory: String,
    pub timeout_seconds: u32,
}

/// Values are write-only through IPC and live in the OS vault, including custom headers.
#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
pub struct McpClientCredentials {
    pub headers: BTreeMap<String, String>,
    pub environment: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct McpClientTool {
    pub name: String,
    pub original_name: String,
    pub server_id: String,
    pub server_revision: String,
    pub server_name: String,
    pub description: String,
    #[ts(type = "unknown")]
    pub input_schema: serde_json::Value,
}
impl McpClientTool {
    pub(crate) fn service_tool(&self) -> ServiceTool {
        ServiceTool {
            name: self.name.clone(),
            description: format!(
                "External MCP tool {}/{}. {}",
                self.server_name, self.original_name, self.description
            ),
            read_only: false,
            input_schema: self.input_schema.clone(),
        }
    }
    pub(crate) fn label(&self) -> String {
        format!("{} / {}", self.server_name, self.original_name)
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct McpClient {
    pub config: McpClientConfig,
    pub credential_saved: bool,
    pub credential_names: Vec<String>,
    pub tools: Vec<McpClientTool>,
    pub discovered_at: Option<String>,
}
