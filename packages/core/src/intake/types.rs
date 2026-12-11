use crate::{
    models::{Media, OrganizationPlan, ReleaseRecognition},
    AppError,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// A local source is independent of downloader connections. Changing its revision invalidates reviews.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct IntakeSource {
    pub id: String,
    pub revision: String,
    pub name: String,
    pub source_path: String,
    pub destination_path: String,
    pub monitoring_enabled: bool,
    pub auto_organize: bool,
    pub import_existing: bool,
    pub settle_seconds: u32,
    pub kind: Option<String>,
    pub scrape: bool,
    pub artwork: bool,
    pub refresh_media_servers: bool,
}
impl Default for IntakeSource {
    fn default() -> Self {
        Self {
            id: String::new(),
            revision: String::new(),
            name: String::new(),
            source_path: String::new(),
            destination_path: String::new(),
            monitoring_enabled: false,
            auto_organize: false,
            import_existing: false,
            settle_seconds: 10,
            kind: None,
            scrape: false,
            artwork: false,
            refresh_media_servers: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum IntakeState {
    Baseline,
    Settling,
    Review,
    Ready,
    Running,
    Completed,
    Skipped,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct IntakeMatchReview {
    pub entry_id: String,
    pub revision: String,
    pub query: String,
    pub kind: String,
    pub year: Option<u32>,
    pub season: Option<u32>,
    pub episodes: Vec<u32>,
    pub candidates: Vec<Media>,
    pub recommended_id: Option<u32>,
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct IntakeEntry {
    pub id: String,
    pub revision: String,
    pub source_id: String,
    pub source_revision: String,
    pub path: String,
    pub version: String,
    pub size: f64,
    pub state: IntakeState,
    pub recognition: ReleaseRecognition,
    pub media: Option<Media>,
    pub match_review: Option<IntakeMatchReview>,
    pub organization: Option<OrganizationPlan>,
    pub library_item_ids: Vec<String>,
    pub job_id: Option<String>,
    pub error: Option<AppError>,
    pub first_seen: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct IntakePageRequest {
    pub source_id: Option<String>,
    pub state: Option<IntakeState>,
    pub page: u32,
    pub page_size: u32,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct IntakePage {
    pub items: Vec<IntakeEntry>,
    pub total: u32,
    pub page: u32,
    pub pages: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct IntakeScanRequest {
    pub source_id: String,
    #[serde(default)]
    pub import_existing: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct IntakeMatchRequest {
    pub id: String,
    pub revision: String,
    pub query: Option<String>,
    pub kind: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct IntakeOrganizationRequest {
    pub id: String,
    pub revision: String,
    pub media_id: u32,
    pub season: Option<u32>,
    pub episodes: Vec<u32>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct IntakeExecuteRequest {
    pub id: String,
    pub revision: String,
    pub confirmed: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct IntakeRevisionRequest {
    pub id: String,
    pub revision: String,
}
