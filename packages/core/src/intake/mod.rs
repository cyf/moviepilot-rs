//! Downloader-independent local video intake. Observations never authorize filesystem writes.
mod filesystem;
mod matching;
mod processing;
mod scan;
mod store;
pub mod types;
use crate::{
    models::*,
    service::{id, lock, now},
    AppError, Engine, Result,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};
pub use types::*;

#[derive(Clone, Serialize, Deserialize)]
struct SavedSource {
    source: IntakeSource,
    source_identity: String,
    destination_identity: String,
    initialized: bool,
}
#[derive(Clone, Serialize, Deserialize)]
struct SavedEntry {
    entry: IntakeEntry,
    source_identity: String,
    destination_identity: String,
    config_key: String,
    stable_checks: u32,
    stable_since: String,
    match_key: Option<String>,
    #[serde(default)]
    movie_nfo_ids: Option<(Option<u32>, Option<String>)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tv_nfo: Option<crate::library::nfo::TvHints>,
    scrape_plan_id: Option<String>,
    scraped: bool,
}
impl SavedEntry {
    fn verify_nfo(&self, root: &Path) -> Result<()> {
        let video = Path::new(&self.entry.path);
        let mut budget = 0;
        if let Some(expected) = &self.movie_nfo_ids {
            let current = crate::library::nfo::movie_ids(root, video, &mut budget)?;
            if &current != expected {
                return Err(failure("intake_source_changed"));
            }
        }
        if let Some(expected) = &self.tv_nfo {
            let current = crate::library::nfo::tv_hints(root, video, &mut budget)?;
            if &current != expected {
                return Err(failure("intake_source_changed"));
            }
        }
        Ok(())
    }
}
/// Embedded in the existing organizer journal. Generic organizer commands cannot execute it.
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct PlanGuard {
    entry_id: String,
    source_revision: String,
    plan_id: String,
    config_key: String,
}
fn failure(code: &str) -> AppError {
    let message = match code {
        "intake_changed" => "The intake entry or source changed. Refresh and review it again.",
        "intake_root_changed" => "An intake directory was replaced or is inaccessible. Review the saved source.",
        "intake_source_changed" => "The observed file changed. Scan the source again before reviewing it.",
        "intake_state" => "This intake entry is not ready for this action.",
        "intake_identity" => "Choose a reviewed movie or TV identity and confirm the exact season and episodes.",
        "intake_confirmation" => "Confirm the saved organization preview before executing it.",
        "intake_overlap" => "Source roots must be separate from every destination, other source roots and the application profile.",
        "intake_limit" => "Intake exceeds 10,000 videos, 100,000 entries, 20 directory levels or the saved-history limit.",
        "intake_interrupted" => "Intake was interrupted. Review its saved organization and metadata journals before retrying.",
        "intake_ambiguous" => "No unique exact metadata match was found. Review the identity manually.",
        "intake_baseline" => "This file existed when monitoring began. Import existing files explicitly to admit it.",
        "intake_generic_execution" => "Execute this organization through its intake entry after reviewing and confirming it.",
        _ => "Review the intake source, entry and saved configuration before trying again.",
    };
    AppError::new(code, message)
}
fn cancel(flag: &AtomicBool) -> Result<()> {
    if flag.load(Ordering::Relaxed) {
        Err(AppError::new(
            "cancelled",
            "Intake cancelled. Existing source and destination files are preserved.",
        ))
    } else {
        Ok(())
    }
}
fn try_config(engine: &Engine) -> Result<std::sync::MutexGuard<'_, ()>> {
    engine
        .intake_config_gate
        .try_lock()
        .map_err(|error| match error {
            std::sync::TryLockError::WouldBlock => failure("busy"),
            std::sync::TryLockError::Poisoned(_) => failure("internal"),
        })
}
async fn cancellable<T>(
    flag: &AtomicBool,
    future: impl std::future::Future<Output = Result<T>>,
) -> Result<T> {
    tokio::pin!(future);
    loop {
        tokio::select! { result = &mut future => return result, _ = tokio::time::sleep(std::time::Duration::from_millis(50)) => cancel(flag)?, }
    }
}
fn config_key(settings: &Settings, source: &IntakeSource) -> Result<String> {
    use sha2::{Digest, Sha256};
    let recognition =
        (!settings.custom_release_groups.is_empty()).then_some(&settings.custom_release_groups);
    let config = (
        source,
        &settings.tmdb_url,
        &settings.language,
        &settings.naming,
        &settings.recognition_words,
    );
    let bytes = match recognition {
        Some(groups) => serde_json::to_vec(&(config, groups))?,
        None => serde_json::to_vec(&config)?,
    };
    Ok(hex::encode(Sha256::digest(bytes)))
}
