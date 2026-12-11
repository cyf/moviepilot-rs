use crate::models::Job;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct CookieCloudConfig {
    pub revision: String,
    pub url: String,
    pub enabled: bool,
    pub interval_minutes: u32,
    pub timeout_seconds: u32,
    /// Sites eligible for scheduled cookie updates.
    pub site_ids: Vec<String>,
    pub excluded_domains: Vec<String>,
}
impl Default for CookieCloudConfig {
    fn default() -> Self {
        Self {
            revision: "unconfigured".into(),
            url: String::new(),
            enabled: false,
            interval_minutes: 20,
            timeout_seconds: 20,
            site_ids: vec![],
            excluded_domains: vec![],
        }
    }
}
#[derive(Clone, Serialize, Deserialize, TS)]
pub struct CookieCloudCredentials {
    pub key: String,
    pub password: String,
}
impl std::fmt::Debug for CookieCloudCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("CookieCloudCredentials([redacted])")
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum CookieCloudEntryState {
    Ready,
    NewSite,
    Unchanged,
    NotSelected,
    Disabled,
    Excluded,
    Unsupported,
    NoCookies,
    Ambiguous,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct CookieCloudEntry {
    pub site_id: String,
    pub name: String,
    pub host: String,
    pub state: CookieCloudEntryState,
    pub cookie_count: u32,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct CookieCloudPreview {
    pub id: String,
    pub revision: String,
    pub created_at: String,
    pub expires_at: String,
    pub entries: Vec<CookieCloudEntry>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct CookieCloudResult {
    pub id: String,
    pub automatic: bool,
    pub completed_at: String,
    pub entries: Vec<CookieCloudEntry>,
    pub updated_site_ids: Vec<String>,
    /// NexusPHP sites among the updates that still lack a generated tracker RSS binding.
    /// Callers may start a reviewed `start_site_rss` job per id; CookieCloud never POSTs getrss.php itself.
    #[serde(default)]
    pub rss_candidate_site_ids: Vec<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct CookieCloudState {
    pub config: CookieCloudConfig,
    pub credentials_saved: bool,
    pub last_attempt_at: Option<String>,
    pub last_success_at: Option<String>,
    pub last_error: Option<String>,
    pub last_result: Option<CookieCloudResult>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct CookieCloudReview {
    pub job: Job,
    pub preview: Option<CookieCloudPreview>,
}
