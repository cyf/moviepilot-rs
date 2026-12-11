use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ModelProtocol {
    OpenaiResponses,
    OpenaiChat,
    Anthropic,
    Gemini,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ModelConfig {
    pub id: String,
    pub revision: String,
    pub name: String,
    pub enabled: bool,
    pub protocol: ModelProtocol,
    pub base_url: String,
    pub model: String,
    pub credential_required: bool,
    pub max_output_tokens: u32,
    #[serde(default = "stream_default")]
    pub stream: bool,
}

fn stream_default() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ModelProvider {
    pub config: ModelConfig,
    pub credential_saved: bool,
}

#[derive(Debug, Serialize, TS)]
pub struct ModelTest {
    pub model: String,
    pub reply: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum AgentState {
    Ready,
    Running,
    AwaitingApproval,
    Completed,
    Failed,
    Cancelled,
    Interrupted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum AgentToolState {
    Pending,
    Approved,
    Running,
    Completed,
    Failed,
    Denied,
    Interrupted,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct AgentToolCall {
    pub id: String,
    pub name: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub source_label: Option<String>,
    #[ts(type = "unknown")]
    pub arguments: serde_json::Value,
    pub state: AgentToolState,
    #[ts(type = "unknown")]
    pub result: Option<serde_json::Value>,
    pub error_code: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct AgentMessage {
    pub id: String,
    pub role: String,
    pub text: String,
    pub tools: Vec<AgentToolCall>,
    pub created_at: String,
    #[serde(default)]
    pub incomplete: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct AgentSession {
    pub id: String,
    pub revision: String,
    pub title: String,
    pub provider_id: String,
    pub tools: Vec<String>,
    pub state: AgentState,
    pub messages: Vec<AgentMessage>,
    pub updated_at: String,
    pub error_code: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, TS)]
pub struct AgentSessionSummary {
    pub id: String,
    pub title: String,
    pub provider_id: String,
    pub state: AgentState,
    pub updated_at: String,
    pub message_count: u32,
}

#[derive(Debug, Serialize, TS)]
pub struct AgentSessionPage {
    pub items: Vec<AgentSessionSummary>,
    pub page: u32,
    pub total: u32,
    pub pages: u32,
}
