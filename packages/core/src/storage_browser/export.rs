//! Chunked, durable file exports beyond the inline 16 MiB download limit.
use super::{
    filesystem, mime_type, StorageFileDownloadRequest, StorageRemoteFileDownloadRequest,
    EXPORT_CHUNK_BYTES, MAX_EXPORT_BYTES,
};
use crate::{
    models::Job,
    service::{lock, now},
    AppError, Engine, Result,
};
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};
use ts_rs::TS;

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct StorageExportManifest {
    pub job_id: String,
    pub name: String,
    pub mime_type: String,
    pub size: u64,
    pub revision: String,
    pub chunk_size: u64,
    pub chunk_count: u32,
    pub created_at: String,
    #[serde(default)]
    pub source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct StorageExportChunkRequest {
    pub job_id: String,
    pub index: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct StorageExportChunk {
    pub job_id: String,
    pub index: u32,
    pub total: u32,
    pub offset: u64,
    pub size: u64,
    pub data: String,
    pub name: String,
    pub mime_type: String,
    pub complete: bool,
}

#[derive(Clone, Serialize, Deserialize)]
struct ExportRecord {
    manifest: StorageExportManifest,
    path: String,
}

fn export_root(engine: &Engine) -> PathBuf {
    engine.root.join("storage-exports")
}

fn export_dir(engine: &Engine, job_id: &str) -> PathBuf {
    export_root(engine).join(job_id)
}

fn payload_path(engine: &Engine, job_id: &str) -> PathBuf {
    export_dir(engine, job_id).join("payload")
}

fn chunk_count(size: u64) -> u32 {
    if size == 0 {
        1
    } else {
        size.div_ceil(EXPORT_CHUNK_BYTES) as u32
    }
}

fn remove_export(engine: &Engine, job_id: &str) {
    let _ = engine.db.delete("storage_exports", job_id);
    let _ = fs::remove_dir_all(export_dir(engine, job_id));
}

fn copy_local(
    source: &std::path::Path,
    destination: &std::path::Path,
    expected: u64,
    flag: &AtomicBool,
    on_progress: &mut dyn FnMut(u64) -> Result<()>,
) -> Result<()> {
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut input = File::open(source)?;
    let mut output = File::create(destination)?;
    let mut buffer = vec![0_u8; EXPORT_CHUNK_BYTES as usize];
    let mut copied = 0_u64;
    loop {
        if flag.load(Ordering::Relaxed) {
            return Err(AppError::new("cancelled", "The operation was cancelled."));
        }
        let read = input.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        if copied + read as u64 > expected {
            return Err(super::failure("storage_changed"));
        }
        output.write_all(&buffer[..read])?;
        copied += read as u64;
        on_progress(copied)?;
    }
    if copied != expected {
        return Err(super::failure("storage_changed"));
    }
    output.sync_all()?;
    Ok(())
}

impl Engine {
    pub fn start_storage_file_export(
        self: &Arc<Self>,
        request: StorageFileDownloadRequest,
    ) -> Result<Job> {
        let (_, root) = self.storage_root(&request.root_id, Some(&request.root_revision))?;
        let relative = filesystem::relative(&request.path)?;
        let path = filesystem::existing(&root, &relative)?;
        let metadata = fs::metadata(&path)?;
        if !metadata.is_file() {
            return Err(super::failure("storage_link"));
        }
        if metadata.len() > MAX_EXPORT_BYTES {
            return Err(super::failure("storage_export_size"));
        }
        let revision = filesystem::signature(&path)?;
        if revision != request.revision {
            return Err(super::failure("storage_changed"));
        }
        let name = path
            .file_name()
            .and_then(|value| value.to_str())
            .ok_or_else(|| super::failure("storage_path"))?
            .to_owned();
        let permit = self
            .organization_gate
            .clone()
            .try_acquire_owned()
            .map_err(|_| AppError::new("busy", "Another filesystem operation is running."))?;
        let job = self.job("storage_export", &name)?;
        if let Err(error) = self.db.put("storage_export_requests", &job.id, &request) {
            let _ = self.finish(job, &Err(error.clone()));
            return Err(error);
        }
        let flag = Arc::new(AtomicBool::new(false));
        lock(&self.cancellations)?.insert(job.id.clone(), flag.clone());
        let engine = self.clone();
        let running = job.clone();
        let size = metadata.len();
        tokio::spawn(async move {
            let _cancel_on_drop = super::CancelOnDrop(flag.clone());
            let worker = engine.clone();
            let job_id = running.id.clone();
            let result = tokio::task::spawn_blocking(move || {
                let _permit = permit;
                worker.perform_local_export(&request, size, &flag, &job_id)
            })
            .await
            .unwrap_or_else(|_| Err(AppError::new("internal", "The export worker stopped.")));
            if result.is_err() {
                remove_export(&engine, &running.id);
            }
            let latest = engine
                .db
                .get::<Job>("jobs", &running.id)
                .ok()
                .flatten()
                .unwrap_or(running);
            if let Err(error) = engine.finish(latest.clone(), &result) {
                tracing::error!(code=%error.code, "Storage export result could not be persisted");
            }
            if let Ok(mut cancellations) = lock(&engine.cancellations) {
                cancellations.remove(&latest.id);
            }
        });
        Ok(job)
    }

    fn perform_local_export(
        &self,
        request: &StorageFileDownloadRequest,
        expected: u64,
        flag: &AtomicBool,
        job_id: &str,
    ) -> Result<()> {
        filesystem::cancel(flag)?;
        let (_, root) = self.storage_root(&request.root_id, Some(&request.root_revision))?;
        let relative = filesystem::relative(&request.path)?;
        let path = filesystem::existing(&root, &relative)?;
        let metadata = fs::metadata(&path)?;
        if !metadata.is_file() || metadata.len() != expected {
            return Err(super::failure("storage_changed"));
        }
        let revision = filesystem::signature(&path)?;
        if revision != request.revision {
            return Err(super::failure("storage_changed"));
        }
        let name = path
            .file_name()
            .and_then(|value| value.to_str())
            .ok_or_else(|| super::failure("storage_path"))?
            .to_owned();
        let staged = payload_path(self, job_id);
        let mut job: Job = self
            .db
            .get("jobs", job_id)?
            .ok_or_else(|| AppError::new("not_found", "The export job is unavailable."))?;
        copy_local(&path, &staged, expected, flag, &mut |copied| {
            if copied == expected || copied % (EXPORT_CHUNK_BYTES * 2) == 0 {
                job.detail = format!("Staged {copied} of {expected} bytes.");
                self.db.put("jobs", job_id, &job)?;
                self.emit("jobs", "Storage export progress updated");
            }
            Ok(())
        })?;
        if filesystem::signature(&path)? != request.revision {
            return Err(super::failure("storage_changed"));
        }
        let manifest = StorageExportManifest {
            job_id: job_id.into(),
            name: name.clone(),
            mime_type: mime_type(&name),
            size: expected,
            revision: request.revision.clone(),
            chunk_size: EXPORT_CHUNK_BYTES,
            chunk_count: chunk_count(expected),
            created_at: now(),
            source: "local".into(),
        };
        let record = ExportRecord {
            manifest,
            path: staged.to_string_lossy().into(),
        };
        self.db.put("storage_exports", job_id, &record)?;
        self.emit("storage", "File export ready for chunked download");
        Ok(())
    }

    pub async fn start_storage_remote_file_export(
        self: &Arc<Self>,
        request: StorageRemoteFileDownloadRequest,
    ) -> Result<Job> {
        let permit = self
            .organization_gate
            .clone()
            .try_acquire_owned()
            .map_err(|_| AppError::new("busy", "Another filesystem operation is running."))?;
        let job = self.job("storage_export", &request.path)?;
        if let Err(error) = self.db.put("storage_export_requests", &job.id, &request) {
            let _ = self.finish(job, &Err(error.clone()));
            return Err(error);
        }
        let flag = Arc::new(AtomicBool::new(false));
        lock(&self.cancellations)?.insert(job.id.clone(), flag.clone());
        let engine = self.clone();
        let running = job.clone();
        tokio::spawn(async move {
            let _cancel_on_drop = super::CancelOnDrop(flag.clone());
            let _permit = permit;
            let job_id = running.id.clone();
            let result = async {
                if flag.load(Ordering::Relaxed) {
                    return Err(AppError::new("cancelled", "The operation was cancelled."));
                }
                let staged = payload_path(&engine, &job_id);
                tokio::fs::create_dir_all(export_dir(&engine, &job_id)).await?;
                let mut output = tokio::fs::File::create_new(&staged).await?;
                let (entry, size, source) = crate::postprocess::preview_cancellable(
                    &flag,
                    engine.stream_storage_remote_file(request, None, MAX_EXPORT_BYTES, &mut output),
                )
                .await?;
                output.sync_all().await?;
                let mut job: Job = engine
                    .db
                    .get("jobs", &job_id)?
                    .ok_or_else(|| AppError::new("not_found", "The export job is unavailable."))?;
                job.detail = format!("Staged {size} bytes.");
                engine.db.put("jobs", &job_id, &job)?;
                let manifest = StorageExportManifest {
                    job_id: job_id.clone(),
                    name: entry.name.clone(),
                    mime_type: mime_type(&entry.name),
                    size,
                    revision: entry.revision,
                    chunk_size: EXPORT_CHUNK_BYTES,
                    chunk_count: chunk_count(size),
                    created_at: now(),
                    source,
                };
                engine.db.put(
                    "storage_exports",
                    &job_id,
                    &ExportRecord {
                        manifest,
                        path: staged.to_string_lossy().into(),
                    },
                )?;
                engine.emit("storage", "Remote file export ready for chunked download");
                Ok(())
            }
            .await;
            if result.is_err() {
                remove_export(&engine, &running.id);
            }
            let latest = engine
                .db
                .get::<Job>("jobs", &running.id)
                .ok()
                .flatten()
                .unwrap_or(running);
            if let Err(error) = engine.finish(latest.clone(), &result) {
                tracing::error!(code=%error.code, "Remote storage export result could not be persisted");
            }
            if let Ok(mut cancellations) = lock(&engine.cancellations) {
                cancellations.remove(&latest.id);
            }
        });
        Ok(job)
    }

    pub fn storage_export_manifest(&self, job_id: &str) -> Result<StorageExportManifest> {
        let record: ExportRecord = self.db.get("storage_exports", job_id)?.ok_or_else(|| {
            AppError::new(
                "storage_export",
                "The export is unavailable. Start a new export after the job completes.",
            )
        })?;
        let job: Job = self.db.get("jobs", job_id)?.ok_or_else(|| {
            AppError::new(
                "storage_export",
                "The export is unavailable. Start a new export after the job completes.",
            )
        })?;
        if job.state != "completed" {
            return Err(AppError::new(
                "storage_export",
                "Wait for the export job to finish before reading chunks.",
            ));
        }
        Ok(record.manifest)
    }

    pub fn read_storage_export_chunk(
        &self,
        request: StorageExportChunkRequest,
    ) -> Result<StorageExportChunk> {
        if request.job_id.is_empty() || request.job_id.len() > 128 {
            return Err(AppError::new(
                "storage_export",
                "Choose a valid export job.",
            ));
        }
        let record: ExportRecord = self
            .db
            .get("storage_exports", &request.job_id)?
            .ok_or_else(|| {
                AppError::new(
                    "storage_export",
                    "The export is unavailable. Start a new export after the job completes.",
                )
            })?;
        let job: Job = self.db.get("jobs", &request.job_id)?.ok_or_else(|| {
            AppError::new(
                "storage_export",
                "The export is unavailable. Start a new export after the job completes.",
            )
        })?;
        if job.state != "completed" {
            return Err(AppError::new(
                "storage_export",
                "Wait for the export job to finish before reading chunks.",
            ));
        }
        if request.index >= record.manifest.chunk_count {
            return Err(AppError::new(
                "storage_export",
                "The export chunk index is outside the staged file.",
            ));
        }
        let path = PathBuf::from(&record.path);
        let metadata = fs::metadata(&path).map_err(|_| {
            AppError::new(
                "storage_export",
                "The staged export payload is missing. Start a new export.",
            )
        })?;
        if metadata.len() != record.manifest.size {
            remove_export(self, &request.job_id);
            return Err(super::failure("storage_changed"));
        }
        let offset = request.index as u64 * record.manifest.chunk_size;
        let remaining = record.manifest.size.saturating_sub(offset);
        let size = remaining.min(record.manifest.chunk_size);
        let mut file = File::open(&path).map_err(|_| {
            AppError::new(
                "storage_export",
                "The staged export payload is missing. Start a new export.",
            )
        })?;
        use std::io::Seek;
        file.seek(std::io::SeekFrom::Start(offset))?;
        let mut bytes = vec![0_u8; size as usize];
        file.read_exact(&mut bytes)?;
        let complete = request.index + 1 >= record.manifest.chunk_count;
        let chunk = StorageExportChunk {
            job_id: request.job_id.clone(),
            index: request.index,
            total: record.manifest.chunk_count,
            offset,
            size,
            data: base64::engine::general_purpose::STANDARD.encode(&bytes),
            name: record.manifest.name.clone(),
            mime_type: record.manifest.mime_type.clone(),
            complete,
        };
        if complete {
            remove_export(self, &request.job_id);
        }
        Ok(chunk)
    }

    pub fn discard_storage_export(&self, job_id: &str) -> Result<()> {
        if job_id.is_empty() || job_id.len() > 128 {
            return Err(AppError::new(
                "storage_export",
                "Choose a valid export job.",
            ));
        }
        remove_export(self, job_id);
        Ok(())
    }

    pub(crate) fn cleanup_interrupted_storage_exports(&self) -> Result<()> {
        for job in self.db.list::<Job>("jobs")? {
            if job.kind == "storage_export"
                && matches!(job.state.as_str(), "interrupted" | "failed" | "cancelled")
            {
                remove_export(self, &job.id);
            }
        }
        // Drop orphaned staging directories that no longer have manifests.
        let root = export_root(self);
        if let Ok(entries) = fs::read_dir(&root) {
            for entry in entries.flatten() {
                let name = entry.file_name();
                let Some(id) = name.to_str() else {
                    continue;
                };
                if self
                    .db
                    .get::<ExportRecord>("storage_exports", id)?
                    .is_none()
                {
                    let _ = fs::remove_dir_all(entry.path());
                }
            }
        }
        Ok(())
    }
}
