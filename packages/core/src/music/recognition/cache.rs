//! MusicBrainz recognition-result cache with TTL, short-lived negatives, and admin.
//!
//! Positive hits (with a remote media id) live in optional Moka memory and durable storage.
//! Negative misses stay in memory only so a restart can retry recognition.
use super::super::{
    audio::{AudioEvidence, AudioTagKey},
    library::MusicLibraryFile,
};
use super::types::MusicRecognitionCandidate;
use crate::{cache::CachePolicy, db::write_document, AppError, Engine, Result};
use moka::sync::Cache;
use serde::{Deserialize, Serialize};
use std::{
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use ts_rs::TS;

const VERSION: u32 = 1;
const COLLECTION: &str = "music_recognition_cache";
const POSITIVE_TTL_SECS: u64 = 24 * 3600;
const NEGATIVE_TTL_SECS: u64 = 300;
const CAPACITY: u64 = 512;

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicRecognitionCacheItem {
    pub key: String,
    pub media_id: String,
    pub title: String,
    pub artists: Vec<String>,
    pub album: String,
    pub year: String,
    pub music_type: String,
    pub cover_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicRecognitionCachePage {
    pub count: u32,
    pub recognized: u32,
    pub unrecognized: u32,
    pub data: Vec<MusicRecognitionCacheItem>,
}

#[derive(Clone, Serialize, Deserialize)]
struct StoredEntry {
    item: MusicRecognitionCacheItem,
    expires_at: i64,
}

#[derive(Clone)]
pub(crate) struct MusicRecognitionCache {
    policy: Arc<CachePolicy>,
    memory: Cache<(u64, String), StoredEntry>,
}

impl MusicRecognitionCache {
    pub(crate) fn new(policy: Arc<CachePolicy>) -> Self {
        Self {
            policy,
            memory: Cache::builder()
                .max_capacity(CAPACITY)
                .time_to_live(Duration::from_secs(POSITIVE_TTL_SECS))
                .build(),
        }
    }

    pub(crate) fn clear_memory(&self) {
        self.memory.invalidate_all();
    }

    fn now() -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|value| value.as_secs() as i64)
            .unwrap_or(0)
    }

    fn alive(entry: &StoredEntry, now: i64) -> bool {
        entry.expires_at > now
    }

    pub(crate) fn get(&self, key: &str) -> Option<MusicRecognitionCacheItem> {
        let now = Self::now();
        if let Some(generation) = self.policy.generation() {
            let cache_key = (generation, key.to_string());
            if let Some(entry) = self.memory.get(&cache_key) {
                if Self::alive(&entry, now) {
                    return Some(entry.item);
                }
                self.memory.invalidate(&cache_key);
            }
        }
        None
    }

    pub(crate) fn put(
        &self,
        item: MusicRecognitionCacheItem,
        db: &crate::db::Database,
    ) -> Result<()> {
        let recognized = !item.media_id.is_empty();
        let ttl = if recognized {
            POSITIVE_TTL_SECS
        } else {
            NEGATIVE_TTL_SECS.min(POSITIVE_TTL_SECS)
        };
        let entry = StoredEntry {
            item: item.clone(),
            expires_at: Self::now() + ttl as i64,
        };
        if recognized {
            db.write_once(|tx| write_document(tx, COLLECTION, &item.key, &entry))?;
        }
        if let Some(generation) = self.policy.generation() {
            self.memory
                .insert((generation, item.key.clone()), entry.clone());
        }
        Ok(())
    }

    pub(crate) fn delete(&self, key: &str, db: &crate::db::Database) -> Result<bool> {
        let mut removed = false;
        if let Some(generation) = self.policy.generation() {
            let cache_key = (generation, key.to_string());
            if self.memory.contains_key(&cache_key) {
                self.memory.invalidate(&cache_key);
                removed = true;
            }
        }
        for (stored, _) in self.memory.iter() {
            if stored.1 == key {
                self.memory.invalidate(stored.as_ref());
                removed = true;
            }
        }
        let existed = db.get::<StoredEntry>(COLLECTION, key)?.is_some();
        if existed {
            db.delete(COLLECTION, key)?;
            removed = true;
        }
        Ok(removed)
    }

    pub(crate) fn clear(&self, db: &crate::db::Database) -> Result<()> {
        self.memory.invalidate_all();
        db.write_once(|tx| tx.clear_collection(COLLECTION))
    }

    pub(crate) fn list(&self, db: &crate::db::Database) -> Result<MusicRecognitionCachePage> {
        let now = Self::now();
        let mut by_key = std::collections::BTreeMap::new();
        if let Some(generation) = self.policy.generation() {
            for (key, entry) in self.memory.iter() {
                if key.0 != generation || !Self::alive(&entry, now) {
                    continue;
                }
                by_key.insert(entry.item.key.clone(), entry.item.clone());
            }
        }
        let persisted: Vec<StoredEntry> = db.list(COLLECTION)?;
        for entry in persisted {
            if !Self::alive(&entry, now) {
                let _ = db.delete(COLLECTION, &entry.item.key);
                continue;
            }
            by_key.entry(entry.item.key.clone()).or_insert(entry.item);
        }
        let data: Vec<_> = by_key.into_values().collect();
        let recognized = data.iter().filter(|item| !item.media_id.is_empty()).count() as u32;
        let count = data.len() as u32;
        Ok(MusicRecognitionCachePage {
            count,
            recognized,
            unrecognized: count.saturating_sub(recognized),
            data,
        })
    }
}

pub(crate) fn evidence_key(evidence: &AudioEvidence, music_type: Option<&str>) -> Option<String> {
    let title = first(evidence, AudioTagKey::Title)?;
    let artists = values(evidence, AudioTagKey::Artists);
    if artists.is_empty() {
        return None;
    }
    let album = first(evidence, AudioTagKey::Album).unwrap_or_default();
    let year = year(evidence);
    let version = first(evidence, AudioTagKey::Version).unwrap_or_default();
    let isrc = first(evidence, AudioTagKey::Isrc).unwrap_or_default();
    Some(key(
        &title, &artists, &album, &year, &version, &isrc, music_type,
    ))
}

pub(crate) fn key(
    title: &str,
    artists: &[String],
    album: &str,
    year: &str,
    version: &str,
    isrc: &str,
    music_type: Option<&str>,
) -> String {
    let identity = (
        "meta",
        Option::<String>::None,
        title,
        artists,
        album,
        year,
        version,
        isrc,
    );
    let digest = crate::cache::sha256_json(&(music_type, identity))
        .expect("music recognition key contains only JSON-safe primitives");
    format!("[music:v{VERSION}]{}", crate::cache::digest_hex(&digest))
}

pub(crate) fn item_from_binding(
    file: &MusicLibraryFile,
    candidate: &MusicRecognitionCandidate,
) -> Option<MusicRecognitionCacheItem> {
    let cache_key = evidence_key(&file.evidence, Some("recording"))?;
    let title = candidate.track.title.clone();
    let artists = if let Some(names) = &candidate.track.artist_names {
        names.clone()
    } else if candidate.track.artist_name.is_empty() {
        values(&file.evidence, AudioTagKey::Artists)
    } else {
        vec![candidate.track.artist_name.clone()]
    };
    let media_id = candidate
        .track
        .recording_id
        .clone()
        .unwrap_or_else(|| candidate.track.id.clone());
    Some(MusicRecognitionCacheItem {
        key: cache_key,
        media_id,
        title,
        artists,
        album: candidate.album.title.clone(),
        year: candidate
            .release
            .date
            .as_deref()
            .and_then(|value| value.get(..4))
            .unwrap_or("")
            .into(),
        music_type: "recording".into(),
        cover_url: candidate
            .album
            .cover
            .clone()
            .or_else(|| candidate.release.cover.clone())
            .unwrap_or_default(),
    })
}

pub(crate) fn negative_from_evidence(
    evidence: &AudioEvidence,
) -> Option<MusicRecognitionCacheItem> {
    let cache_key = evidence_key(evidence, Some("recording"))?;
    Some(MusicRecognitionCacheItem {
        key: cache_key,
        media_id: String::new(),
        title: first(evidence, AudioTagKey::Title).unwrap_or_default(),
        artists: values(evidence, AudioTagKey::Artists),
        album: first(evidence, AudioTagKey::Album).unwrap_or_default(),
        year: year(evidence),
        music_type: "recording".into(),
        cover_url: String::new(),
    })
}

fn values(evidence: &AudioEvidence, key: AudioTagKey) -> Vec<String> {
    evidence
        .tags
        .iter()
        .filter(|tag| tag.key == key)
        .flat_map(|tag| tag.values.iter().cloned())
        .collect()
}

fn first(evidence: &AudioEvidence, key: AudioTagKey) -> Option<String> {
    values(evidence, key).into_iter().next()
}

fn year(evidence: &AudioEvidence) -> String {
    first(evidence, AudioTagKey::Date)
        .or_else(|| first(evidence, AudioTagKey::OriginalDate))
        .and_then(|value| value.get(..4).map(str::to_string))
        .unwrap_or_default()
}

impl Engine {
    pub fn music_recognition_cache(&self) -> Result<MusicRecognitionCachePage> {
        self.music_recognition_cache.list(&self.db)
    }

    pub fn delete_music_recognition_cache(&self, key: &str) -> Result<()> {
        if key.trim().is_empty() || key.len() > 200 {
            return Err(AppError::new(
                "music_recognition_cache",
                "Choose a music recognition cache entry from the list.",
            ));
        }
        if !self.music_recognition_cache.delete(key, &self.db)? {
            return Err(AppError::new(
                "music_recognition_cache",
                "That music recognition cache entry was not found.",
            ));
        }
        self.emit(
            "music_recognition_cache",
            "Music recognition cache entry deleted",
        );
        Ok(())
    }

    pub fn clear_music_recognition_cache(&self) -> Result<()> {
        self.music_recognition_cache.clear(&self.db)?;
        self.emit("music_recognition_cache", "Music recognition cache cleared");
        Ok(())
    }

    /// Records a recognition outcome for later reuse and cache administration.
    pub fn remember_music_recognition(&self, item: MusicRecognitionCacheItem) -> Result<()> {
        self.music_recognition_cache.put(item, &self.db)
    }

    pub(crate) fn forget_music_recognition_for(&self, evidence: &AudioEvidence) {
        if let Some(key) = evidence_key(evidence, Some("recording")) {
            let _ = self.music_recognition_cache.delete(&key, &self.db);
        }
    }

    pub(crate) fn cached_music_recognition(
        &self,
        evidence: &AudioEvidence,
    ) -> Option<MusicRecognitionCacheItem> {
        let key = evidence_key(evidence, Some("recording"))?;
        let item = self.music_recognition_cache.get(&key)?;
        if item.media_id.is_empty() {
            // Negative hit: caller should avoid repeating a remote miss.
            return Some(item);
        }
        Some(item)
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/music/recognition/cache.rs"]
mod tests;
