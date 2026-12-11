use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Serialize, TS)]
pub struct ServiceTool {
    pub name: String,
    pub description: String,
    pub read_only: bool,
    #[ts(type = "unknown")]
    pub input_schema: serde_json::Value,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ServiceToolCallState {
    Running,
    Completed,
    Failed,
    Interrupted,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ServiceToolCall {
    pub id: String,
    pub tool: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub source_label: Option<String>,
    pub state: ServiceToolCallState,
    pub started_at: String,
    pub finished_at: Option<String>,
    pub error_code: Option<String>,
}
