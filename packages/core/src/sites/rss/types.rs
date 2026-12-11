use crate::models::{Job, RssFeed};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct SiteRssPreview {
    pub id: String,
    pub site_id: String,
    pub site_revision: String,
    pub site_name: String,
    pub host: String,
    pub created_at: String,
    pub expires_at: String,
    pub item_count: u32,
    pub samples: Vec<String>,
    pub existing_feed: Option<RssFeed>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct SiteRssReview {
    pub job: Job,
    pub preview: Option<SiteRssPreview>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct SiteRssOptions {
    pub name: String,
    pub interval_minutes: u32,
    pub enabled: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct SiteRssResult {
    pub preview_id: String,
    pub site_id: String,
    pub feed: RssFeed,
    pub completed_at: String,
}
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SiteRssBinding {
    pub site_id: String,
    pub site_revision: String,
    pub feed_id: String,
}
