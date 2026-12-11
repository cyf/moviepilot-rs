//! Public Telegram receiver models. Bot credentials remain in the notification vault.
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
pub struct TelegramAllowedPair {
    /// Canonical signed 64-bit decimal string; group chats may have negative IDs.
    pub chat_id: String,
    /// Canonical positive 64-bit decimal string identifying one human sender.
    pub user_id: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct TelegramConfig {
    pub revision: String,
    pub enabled: bool,
    pub channel_id: Option<String>,
    pub allowed_pairs: Vec<TelegramAllowedPair>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct TelegramConnectionTest {
    pub bot_id: String,
    pub bot_username: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct TelegramStatus {
    pub config: TelegramConfig,
    pub ready: bool,
    pub channel_name: Option<String>,
    pub error_code: Option<String>,
    pub polling: bool,
    pub last_poll_at: Option<String>,
    pub bot: Option<TelegramConnectionTest>,
    pub pending: u32,
    pub uncertain_replies: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum TelegramActionState {
    Pending,
    Running,
    Completed,
    Rejected,
    Failed,
    Review,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum TelegramReplyState {
    Pending,
    Sending,
    Sent,
    Uncertain,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct TelegramHistoryEntry {
    pub id: String,
    pub update_id: String,
    pub chat_id: String,
    pub user_id: String,
    pub command: String,
    pub state: TelegramActionState,
    pub received_at: String,
    pub finished_at: Option<String>,
    pub error_code: Option<String>,
    pub session_id: Option<String>,
    pub job_id: Option<String>,
    pub subscription_id: Option<String>,
    pub reply_state: Option<TelegramReplyState>,
    pub reply_error_code: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct TelegramHistoryPage {
    pub items: Vec<TelegramHistoryEntry>,
    pub page: u32,
    pub total: u32,
    pub pages: u32,
}
