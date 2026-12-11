use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use ts_rs::TS;

#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct MediaFacts {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub tvdb_id: Option<u32>,
    pub countries: Option<Vec<String>>,
    pub genre_keys: Option<Vec<String>>,
    pub genre_names: Option<Vec<String>>,
    pub adult: Option<bool>,
    pub runtime: Option<u32>,
    pub content_rating: Option<String>,
    pub companies: Option<Vec<String>>,
    pub networks: Option<Vec<String>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, TS)]
pub enum ClassificationField {
    #[serde(rename = "identity.media_source")]
    Source,
    #[serde(rename = "media.type")]
    MediaType,
    #[serde(rename = "media.title")]
    Title,
    #[serde(rename = "media.year")]
    Year,
    #[serde(rename = "media.language")]
    Language,
    #[serde(rename = "media.countries")]
    Countries,
    #[serde(rename = "media.genre_keys")]
    GenreKeys,
    #[serde(rename = "media.genre_names")]
    GenreNames,
    #[serde(rename = "media.adult")]
    Adult,
    #[serde(rename = "media.runtime")]
    Runtime,
    #[serde(rename = "media.content_rating")]
    ContentRating,
    #[serde(rename = "media.companies")]
    Companies,
    #[serde(rename = "media.networks")]
    Networks,
    #[serde(rename = "music.entity_type")]
    MusicEntityType,
    #[serde(rename = "music.album_type")]
    MusicAlbumType,
    #[serde(rename = "music.secondary_types")]
    MusicSecondaryTypes,
    #[serde(rename = "music.genres")]
    MusicGenres,
    #[serde(rename = "music.tags")]
    MusicTags,
    #[serde(rename = "music.artists")]
    MusicArtists,
    #[serde(rename = "music.artist_country")]
    MusicArtistCountry,
    #[serde(rename = "music.release_status")]
    MusicReleaseStatus,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ClassificationOperator {
    Equals,
    NotEquals,
    In,
    NotIn,
    Contains,
    StartsWith,
    EndsWith,
    Gt,
    Gte,
    Lt,
    Lte,
    Between,
    ContainsAny,
    ContainsAll,
    ContainsNone,
    IsTrue,
    IsFalse,
    Exists,
    NotExists,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ClassificationValueType {
    String,
    Number,
    Boolean,
    StringList,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ClassificationFieldDefinition {
    pub id: ClassificationField,
    pub value_type: ClassificationValueType,
    pub operators: Vec<ClassificationOperator>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ClassificationCondition {
    All {
        conditions: Vec<ClassificationCondition>,
    },
    Any {
        conditions: Vec<ClassificationCondition>,
    },
    Not {
        condition: Box<ClassificationCondition>,
    },
    Compare {
        field: ClassificationField,
        operator: ClassificationOperator,
        #[ts(type = "unknown")]
        #[serde(default)]
        value: serde_json::Value,
    },
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct ClassificationCategory {
    pub id: String,
    pub name: String,
    pub media_kind: String,
    pub path: Vec<String>,
    pub enabled: bool,
    #[serde(default)]
    pub labels: Vec<String>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ClassificationRuleKind {
    Category,
    Label,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct ClassificationRule {
    pub id: String,
    pub name: String,
    pub kind: ClassificationRuleKind,
    pub enabled: bool,
    pub media_kinds: Vec<String>,
    #[serde(default)]
    pub sources: Vec<String>,
    pub when: ClassificationCondition,
    pub category_id: Option<String>,
    #[serde(default)]
    pub labels: Vec<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct ClassificationPolicy {
    pub version: u32,
    pub revision: String,
    pub enabled: bool,
    pub category_folders: bool,
    pub fetch_missing_metadata: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub enrich_missing: Option<bool>,
    pub categories: Vec<ClassificationCategory>,
    pub rules: Vec<ClassificationRule>,
    pub fallbacks: BTreeMap<String, String>,
    pub aliases: BTreeMap<ClassificationField, BTreeMap<String, String>>,
}
impl Default for ClassificationPolicy {
    fn default() -> Self {
        Self {
            version: 1,
            revision: String::new(),
            enabled: false,
            category_folders: true,
            fetch_missing_metadata: true,
            enrich_missing: None,
            categories: vec![],
            rules: vec![],
            fallbacks: BTreeMap::new(),
            aliases: BTreeMap::new(),
        }
    }
}
#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
pub struct ClassificationState {
    pub policy: ClassificationPolicy,
    pub history: Vec<ClassificationPolicy>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ClassificationLibrary {
    pub state: ClassificationState,
    pub fields: Vec<ClassificationFieldDefinition>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct ClassificationFacts {
    #[serde(default)]
    pub entity_id: String,
    pub source: String,
    pub media_id: u32,
    pub media_kind: String,
    #[ts(type = "{ [key: string]: unknown }")]
    pub values: BTreeMap<ClassificationField, serde_json::Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct MusicClassificationSubject {
    pub source: String,
    pub id: String,
    pub title: String,
    pub entity_type: String,
    pub album_type: Option<String>,
    pub secondary_types: Vec<String>,
    pub genres: Vec<String>,
    pub tags: Vec<String>,
    pub artists: Vec<String>,
    pub artist_country: Option<String>,
    pub release_status: Option<String>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ClassificationOrigin {
    Automatic,
    Fallback,
    Manual,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ClassificationSelection {
    pub category_id: String,
    pub name: String,
    pub path: Vec<String>,
    pub rule_id: Option<String>,
    pub origin: ClassificationOrigin,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct ClassificationSnapshot {
    pub version: u32,
    pub policy_revision: String,
    pub facts: ClassificationFacts,
    pub recommended: Option<ClassificationSelection>,
    pub effective: Option<ClassificationSelection>,
    pub labels: Vec<String>,
    pub missing_fields: Vec<ClassificationField>,
    pub category_folders: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ClassificationConditionTrace {
    pub field: ClassificationField,
    pub operator: ClassificationOperator,
    #[ts(type = "unknown")]
    pub expected: serde_json::Value,
    #[ts(type = "unknown")]
    pub actual: serde_json::Value,
    pub matched: bool,
    pub missing: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ClassificationRuleTrace {
    pub rule_id: String,
    pub matched: bool,
    pub conditions: Vec<ClassificationConditionTrace>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ClassificationEvaluation {
    pub snapshot: ClassificationSnapshot,
    pub trace: Vec<ClassificationRuleTrace>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ClassificationPreviewRequest {
    pub policy: ClassificationPolicy,
    #[serde(default)]
    pub media: Option<crate::models::Media>,
    #[serde(default)]
    pub music: Option<MusicClassificationSubject>,
    pub category_id: Option<String>,
    #[serde(default)]
    pub fetch_metadata: bool,
}
