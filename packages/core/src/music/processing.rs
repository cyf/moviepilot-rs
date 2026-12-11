//! Opt-in, durable completion processing for saved exact music acquisitions.
//! Every file mutation delegates to the existing publication/tagging journals.
mod runner;
mod store;
mod types;
pub use types::*;

pub(super) use crate::db::write_document;
use crate::{
    models::{DownloadTask, DownloadTaskState, Job, LocalizedMessage},
    music::{acquisition, organization::journal},
    service::{id, lock, now},
    AppError, Engine, Result,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

const SETTINGS: &str = "music_processing_settings";
const TASKS: &str = "music_processing_tasks";
const PAGE_SIZE: u32 = 20;
const FILE_LIMIT: usize = 100;

#[derive(Clone, Serialize, Deserialize)]
struct Context {
    task_key: String,
    download_key: String,
    endpoint: String,
    source: crate::music::download::MusicDownloadSource,
    source_identity: journal::FileIdentity,
    source_root: journal::Root,
    destination_root: journal::Root,
    allowed_roots: Vec<journal::Root>,
    /// The exact scanned set is frozen before identification or publication.
    file_ids: Vec<String>,
    #[serde(default)]
    servers: Vec<(String, String)>,
}

#[derive(Clone, Serialize, Deserialize)]
struct SavedTask {
    version: u32,
    task: MusicProcessingTask,
    context: Option<Context>,
    #[serde(default)]
    lyrics_done: Vec<String>,
}

fn failure(code: &str) -> AppError {
    AppError::new(code, match code {
        "music_processing_policy" => "Enable music processing with accessible, separate source and destination directories and a valid naming template.",
        "music_processing_revision" => "Music processing changed. Reload its current policy or task before continuing.",
        "music_processing_disabled" => "Enable automatic music processing before retrying this task.",
        "music_processing_scope" => "The completed download must be inside an approved source directory and contain 1–100 ordinary audio files from one album.",
        "music_processing_changed" => "The saved policy, source, downloader mapping, catalog endpoint or media-server connection changed. Review this task and its existing plans.",
        "music_processing_identity" => "The downloaded audio could not be independently aligned to every track in the selected exact edition. Review its identification.",
        "music_processing_confirmation" => "Explicitly confirm the reviewed task revision before retrying music processing.",
        "music_processing_state" => "Only queued or review tasks can be changed; stop the active job first.",
        "music_processing_partial" => "This task has published files or a publication in progress. Resume the saved journals; rebuilding would lose their ownership proof.",
        "music_processing_interrupted" => "Music processing was interrupted. Review the preserved plans and destinations before explicitly retrying.",
        "music_processing_not_found" => "The music processing task was not found.",
        "cancelled" => "Music processing cancelled. Download sources and journaled destinations are preserved for review.",
        _ => "Review the music processing task and its saved file plans before continuing.",
    })
}

fn stopped(flag: &AtomicBool) -> Result<()> {
    if flag.load(Ordering::Relaxed) {
        Err(failure("cancelled"))
    } else {
        Ok(())
    }
}

fn fingerprint(value: &impl Serialize) -> Result<String> {
    Ok(hex::encode(Sha256::digest(serde_json::to_vec(value)?)))
}

fn download_key(task: &DownloadTask) -> Result<String> {
    fingerprint(&(
        &task.id,
        &task.release_id,
        &task.downloader_id,
        &task.connection_key,
        &task.info_hash,
        &task.torrent_hash,
        &task.reference,
        &task.content_path,
        &task.requested_directory,
    ))
}

/// Nested journal workers use the inherited flag to locate their durable
/// processing owner. Manual organization/tagging has no owner and is unchanged.
pub(crate) fn check_parent(engine: &Engine, flag: &AtomicBool) -> Result<()> {
    stopped(flag)?;
    let jobs = lock(&engine.cancellations)?
        .iter()
        .filter(|(_, candidate)| std::ptr::eq(candidate.as_ref(), flag))
        .map(|(id, _)| id.clone())
        .collect::<Vec<_>>();
    for job in jobs {
        let saved = engine
            .db
            .list::<SavedTask>(TASKS)?
            .into_iter()
            .find(|saved| {
                saved.task.job_id.as_deref() == Some(job.as_str())
                    && saved.task.state == MusicProcessingState::Running
            });
        if let Some(saved) = saved {
            return engine.music_processing_checkpoint(&saved, flag);
        }
    }
    Ok(())
}

fn load(engine: &Engine, task_id: &str) -> Result<SavedTask> {
    let task_id = super::id(task_id)?;
    let saved: SavedTask = engine
        .db
        .get(TASKS, &task_id)?
        .ok_or_else(|| failure("music_processing_not_found"))?;
    if saved.version != 1 || saved.task.task_id != task_id {
        return Err(failure("music_processing_changed"));
    }
    Ok(saved)
}

fn persist(engine: &Engine, saved: &mut SavedTask) -> Result<()> {
    saved.task.revision = id();
    saved.task.updated_at = now();
    engine.db.put(TASKS, &saved.task.task_id, saved)?;
    engine.emit("music_processing", "Music processing updated");
    Ok(())
}
