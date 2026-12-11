use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct McpConfig {
    pub revision: String,
    pub enabled: bool,
    pub bind_address: String,
    pub port: u16,
    pub tools: Vec<String>,
}
impl Default for McpConfig {
    fn default() -> Self {
        Self {
            revision: String::new(),
            enabled: false,
            bind_address: "127.0.0.1".into(),
            port: 33261,
            tools: crate::tools::catalog()
                .into_iter()
                .filter(|tool| tool.read_only && tool.name.starts_with("moviepilot_"))
                .map(|tool| tool.name)
                .collect(),
        }
    }
}
#[derive(Debug, Clone, Serialize, TS)]
pub struct McpState {
    pub config: McpConfig,
    pub credential_saved: bool,
    pub running: bool,
    pub endpoint: Option<String>,
    pub api_endpoint: Option<String>,
    pub error_code: Option<String>,
}
#[derive(Debug, Serialize, TS)]
pub struct McpToken {
    pub token: String,
    pub state: McpState,
}
#[derive(Debug, Serialize, TS)]
pub struct McpTestResult {
    pub protocol_version: String,
    pub tools: Vec<String>,
}
