//! Read-only bridge from observed completed music downloads to the audio inventory.
use crate::{
    models::{DownloadTask, DownloadTaskState, Job},
    organize::map_path,
    AppError, Engine, Result,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use ts_rs::TS;

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MusicDownloadSource {
    pub task_id: String,
    pub target_id: String,
    pub path: String,
    pub is_directory: bool,
    /// The ordinary inventory scans directories. Single-file downloads expose
    /// their parent explicitly so the UI can disclose the full scan scope.
    pub scan_root: String,
}

impl Engine {
    pub(crate) fn is_music_download(&self, task_id: &str) -> Result<bool> {
        Ok(self
            .db
            .get::<serde_json::Value>("music_acquisitions", task_id)?
            .is_some()
            || self
                .db
                .get::<serde_json::Value>("music_recording_acquisitions", task_id)?
                .is_some())
    }

    pub fn music_download_source(&self, task_id: &str) -> Result<MusicDownloadSource> {
        let task_id = super::id(task_id)?;
        let album = self
            .db
            .get::<serde_json::Value>("music_acquisitions", &task_id)?
            .is_some();
        let recording = self
            .db
            .get::<serde_json::Value>("music_recording_acquisitions", &task_id)?
            .is_some();
        let target_id = match (album, recording) {
            (true, false) => super::acquisition::target_for_task(self, &task_id)?.id,
            (false, true) => super::recording_acquisition::target_id_for_task(self, &task_id)?,
            _ => {
                return Err(AppError::new(
                    "music_acquisition_missing",
                    "This task does not have one valid music acquisition identity.",
                ));
            }
        };
        let task: DownloadTask = self.db.get("download_tasks", &task_id)?.ok_or_else(|| {
            AppError::new(
                "music_download_source",
                "This music download was not found.",
            )
        })?;
        if task.state != DownloadTaskState::Completed {
            return Err(AppError::new(
                "music_download_incomplete",
                "Wait for the downloader to report completion, then refresh download progress.",
            ));
        }
        let connection = self.task_downloader(&task)?;
        if task.connection_key.as_deref() != Some(&connection.key()?) {
            return Err(AppError::new(
                "download_connection_changed",
                "The downloader connection changed. Review its saved connection before opening files.",
            ));
        }
        let remote = task.content_path.as_deref().filter(|v| !v.is_empty()).ok_or_else(|| {
            AppError::new("music_download_source", "The downloader did not report a completed content path. Refresh download progress.")
        })?;
        let path = map_path(remote, &connection.settings.path_mappings)?;
        let is_directory = path.is_dir();
        let root = if is_directory {
            path.as_path()
        } else if path.is_file() {
            path.parent().ok_or_else(|| {
                AppError::new(
                    "music_download_source",
                    "This file has no accessible parent directory.",
                )
            })?
        } else {
            return Err(AppError::new(
                "music_download_source",
                "The completed content is not an accessible file or directory.",
            ));
        };
        Ok(MusicDownloadSource {
            task_id,
            target_id,
            path: path.to_string_lossy().into_owned(),
            is_directory,
            scan_root: root.to_string_lossy().into_owned(),
        })
    }

    pub async fn scan_music_download(self: &Arc<Self>, task_id: &str) -> Result<Job> {
        // Re-resolve the task's own connection and mappings on invocation rather
        // than trusting a path returned by an earlier UI preview.
        let source = self.music_download_source(task_id)?;
        self.scan_music_library(&source.scan_root).await
    }
}
