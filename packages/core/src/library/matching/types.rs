use crate::{
    models::{LibraryItem, Media},
    AppError,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct LibraryMatchRequest {
    pub file_id: String,
    pub query: Option<String>,
    pub kind: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct LibraryMatchEntry {
    pub file_id: String,
    pub path: String,
    pub query: String,
    pub kind: String,
    pub year: Option<u32>,
    pub season: Option<u32>,
    pub episodes: Vec<u32>,
    pub candidates: Vec<Media>,
    pub recommended_id: Option<u32>,
    pub truncated: bool,
    pub replaces: Option<Media>,
    pub error: Option<AppError>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct LibraryMatchPlan {
    pub id: String,
    pub root: String,
    pub language: String,
    pub created_at: String,
    pub entries: Vec<LibraryMatchEntry>,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, TS)]
pub struct LibraryMatchSelection {
    pub file_id: String,
    pub media_id: u32,
    pub season: Option<u32>,
    pub episodes: Vec<u32>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct LibraryMatchResult {
    pub plan_id: String,
    pub selections: Vec<LibraryMatchSelection>,
    pub items: Vec<LibraryItem>,
    pub completed_at: String,
}
