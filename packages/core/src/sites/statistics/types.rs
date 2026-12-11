use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct SeedingSample {
    pub seeders: u32,
    #[ts(type = "number")]
    pub bytes: u64,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct SiteMessage {
    pub source_id: String,
    pub title: String,
    pub date: String,
    pub body: String,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
pub struct SiteAccount {
    #[serde(default)]
    pub unread_messages: Option<u32>,
    #[serde(default)]
    pub messages: Vec<SiteMessage>,
    #[serde(default)]
    pub messages_complete: bool,
    #[serde(default)]
    pub messages_error: Option<String>,
    #[serde(default)]
    pub messages_ack_error: Option<String>,
    pub user_id: String,
    pub username: String,
    pub level: Option<String>,
    pub joined_at: Option<String>,
    #[ts(type = "number | null")]
    pub uploaded: Option<u64>,
    #[ts(type = "number | null")]
    pub downloaded: Option<u64>,
    pub ratio: Option<f64>,
    pub ratio_infinite: bool,
    pub bonus: Option<f64>,
    pub seeding: Option<u32>,
    pub leeching: Option<u32>,
    #[ts(type = "number | null")]
    pub seeding_bytes: Option<u64>,
    pub distribution: Vec<SeedingSample>,
    pub seeding_complete: bool,
    /// At least one aggregate is reported explicitly by the site, independently of samples.
    #[serde(default)]
    pub seeding_summary: bool,
    pub seeding_error: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct SiteAccountSnapshot {
    pub site_id: String,
    pub account_key: String,
    pub observed_at: String,
    pub day: String,
    pub account: SiteAccount,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct SiteStatistics {
    pub site_id: String,
    pub stale: bool,
    pub latest: Option<SiteAccountSnapshot>,
    pub history: Vec<SiteAccountSnapshot>,
    pub last_attempt_at: Option<String>,
    pub last_error: Option<String>,
    pub running_job: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(default, deny_unknown_fields)]
pub struct SiteStatisticsPolicy {
    pub revision: String,
    pub enabled: bool,
    pub interval_minutes: u32,
    pub site_ids: Vec<String>,
}
impl Default for SiteStatisticsPolicy {
    fn default() -> Self {
        Self {
            revision: "initial".into(),
            enabled: false,
            interval_minutes: 360,
            site_ids: vec![],
        }
    }
}
