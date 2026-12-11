use crate::{models::*, AppError};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ClassificationChangeField {
    Category,
    Name,
    Path,
    Rule,
    Origin,
    Labels,
    MissingFacts,
    FolderPlacement,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ClassificationImpactRequest {
    pub policy: ClassificationPolicy,
    pub limit: u32,
    pub fetch_metadata: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ClassificationImpactEntry {
    pub source: String,
    pub record_id: String,
    pub media: Media,
    pub previous: Option<ClassificationSnapshot>,
    pub proposed: Option<ClassificationSnapshot>,
    pub changed_fields: Vec<ClassificationChangeField>,
    pub error: Option<AppError>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ClassificationImpactGroup {
    pub kind: String,
    pub sampled: u32,
    pub changed: u32,
    pub degraded: u32,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ClassificationImpact {
    pub baseline_revision: String,
    pub sampled_at: String,
    pub scanned: u32,
    pub skipped: u32,
    pub truncated: bool,
    pub compared: u32,
    pub changed: u32,
    pub partial: u32,
    pub degraded: u32,
    pub previous_categories: BTreeMap<String, u32>,
    pub proposed_categories: BTreeMap<String, u32>,
    pub groups: Vec<ClassificationImpactGroup>,
    pub entries: Vec<ClassificationImpactEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum LibraryCategoryChoice {
    KeepManual,
    Automatic,
    Manual { category_id: String },
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct LibraryClassificationRequest {
    pub item_id: String,
    pub choice: LibraryCategoryChoice,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct LibraryClassificationEntry {
    pub item_id: String,
    pub title: String,
    pub path: String,
    pub previous: Option<ClassificationSnapshot>,
    pub proposed: Option<ClassificationSnapshot>,
    pub changed_fields: Vec<ClassificationChangeField>,
    pub error: Option<AppError>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct LibraryClassificationPlan {
    pub id: String,
    pub root: String,
    pub language: String,
    pub policy_revision: String,
    pub created_at: String,
    pub entries: Vec<LibraryClassificationEntry>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct LibraryClassificationResult {
    pub plan_id: String,
    pub item_ids: Vec<String>,
    pub items: Vec<LibraryItem>,
    pub completed_at: String,
}
