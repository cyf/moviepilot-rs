use crate::models::{ClassificationSnapshot, LibraryItem, Media};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct NfoImportEntry {
    pub file_id: String,
    pub path: String,
    pub sources: Vec<String>,
    pub media: Option<Media>,
    pub season: Option<u32>,
    pub episodes: Vec<u32>,
    pub classification: Option<ClassificationSnapshot>,
    pub replaces: Option<Media>,
    pub error_code: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct NfoImportPlan {
    pub id: String,
    pub root: String,
    pub created_at: String,
    pub entries: Vec<NfoImportEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct NfoImportResult {
    pub plan_id: String,
    pub file_ids: Vec<String>,
    pub items: Vec<LibraryItem>,
    pub completed_at: String,
}
