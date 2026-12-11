//! Per-torrent labels and isolated throttle groups. Each write is journaled by the engine.
use super::{accepted, response_error, Rtorrent, Value};
use crate::{downloads::settings::*, models::Download, AppError, Result};
use sha2::{Digest, Sha256};
use std::collections::HashSet;

#[derive(Clone, Copy)]
pub(super) enum Setter {
    KiB(&'static str),
    Bytes(&'static str),
}
pub(super) fn methods(available: &HashSet<&str>) -> Option<[Setter; 2]> {
    if [
        "d.throttle_name",
        "d.throttle_name.set",
        "throttle.down.max",
        "throttle.up.max",
        "throttle.global_down.max_rate",
        "throttle.global_up.max_rate",
    ]
    .iter()
    .any(|method| !available.contains(method))
    {
        return None;
    }
    let setter = |stock, alias| {
        if available.contains(stock) {
            Some(Setter::KiB(stock))
        } else if available.contains(alias) {
            Some(Setter::Bytes(alias))
        } else {
            None
        }
    };
    Some([
        setter("throttle.down", "throttle.down.max.set")?,
        setter("throttle.up", "throttle.up.max.set")?,
    ])
}
struct Observation {
    current: TorrentSettings,
    raw: [Option<i64>; 2],
    global: [i64; 2],
}
pub(super) struct Session {
    observation: Observation,
    group: String,
    attempted: [bool; 3],
    prepared: [Option<i64>; 2],
}
fn changed() -> AppError {
    failure("torrent_settings_changed")
}
fn paused(download: &Download) -> bool {
    matches!(download.state.as_str(), "pausedDL" | "pausedUP")
}
impl Rtorrent {
    pub(super) fn settings_operations(
        &self,
        current: &TorrentSettings,
        patch: &TorrentSettingsPatch,
    ) -> Result<Vec<TorrentOperation>> {
        let mut operations = patch.checked_operations(current)?;
        if patch.rebind_directory.is_some() && !paused(&current.download) {
            return Err(failure("rtorrent_directory_pause_required"));
        }
        if patch.download_limit.is_some() || patch.upload_limit.is_some() {
            if !paused(&current.download) {
                return Err(failure("rtorrent_pause_required"));
            }
            for (op, value) in [
                (TorrentOperation::DownloadLimit, patch.download_limit),
                (TorrentOperation::UploadLimit, patch.upload_limit),
            ] {
                if current.explicit_limits.contains(&op) && value.is_none() {
                    return Err(failure("rtorrent_limit_confirmation"));
                }
            }
            operations.retain(|op| {
                !matches!(
                    op,
                    TorrentOperation::DownloadLimit | TorrentOperation::UploadLimit
                )
            });
            operations.splice(
                0..0,
                [
                    TorrentOperation::PrepareDownloadLimit,
                    TorrentOperation::PrepareUploadLimit,
                    TorrentOperation::ActivateLimits,
                ],
            );
        }
        Ok(operations)
    }
    async fn selected(&self, hash: &str) -> Result<Download> {
        self.read_downloads(false)
            .await?
            .into_iter()
            .find(|download| download.hash.eq_ignore_ascii_case(hash))
            .ok_or_else(changed)
    }
    async fn group(&self, hash: &str) -> Result<String> {
        let value = self
            .rpc(
                "d.throttle_name",
                &[Value::String(hash.to_ascii_uppercase())],
                true,
            )
            .await?;
        let name = value.text().ok_or_else(response_error)?;
        if name.len() > 1024 || name.chars().any(char::is_control) {
            return Err(response_error());
        }
        Ok(name.to_owned())
    }
    async fn throttle(&self, index: usize, group: &str) -> Result<i64> {
        // Stock rTorrent consumes the first XML-RPC argument as the target, even for ANY commands.
        self.rpc(
            if index == 0 {
                "throttle.down.max"
            } else {
                "throttle.up.max"
            },
            &[Value::from(""), Value::from(group)],
            true,
        )
        .await?
        .integer()
        .filter(|v| (-1..=i64::from(u32::MAX) * 1024).contains(v))
        .ok_or_else(response_error)
    }
    async fn observe(&self, hash: &str) -> Result<Observation> {
        crate::downloads::removal::validate_hash(hash)?;
        let download = self.selected(hash).await?;
        let mut current = TorrentSettings {
            download,
            save_path: String::new(),
            speed_unit: "KiB/s".into(),
            download_limit: 0,
            upload_limit: 0,
            ratio_limit: -1.0,
            seeding_time_limit: -1,
            seeding_time_kind: "total".into(),
            capabilities: vec![TorrentOperation::Tags, TorrentOperation::RemoveTags],
            tracker_count: 0,
            revision: String::new(),
            explicit_limits: vec![],
            warnings: vec![],
            directory_location: None,
            inactive_seeding_time_limit: -1,
        };
        let mut group = String::new();
        let mut raw = [Some(0), Some(0)];
        let mut reported = [0, 0];
        let mut global = [0, 0];
        if self.directory_settings_supported {
            let (save_path, location) = self
                .directory_location(hash, &current.download.content_path)
                .await?;
            current.save_path = save_path;
            if location.multi_file {
                current
                    .warnings
                    .push(TorrentSettingsWarning::DirectoryUsesTorrentFolder);
            }
            if !location.confirmed {
                current
                    .warnings
                    .push(TorrentSettingsWarning::DirectoryPathUnconfirmed);
            }
            if !paused(&current.download) {
                current
                    .warnings
                    .push(TorrentSettingsWarning::PauseForDirectory);
            }
            current.directory_location = Some(location);
            current.capabilities.push(TorrentOperation::RebindDirectory);
        }
        if let Some(setters) = self.speed_methods {
            group = self.group(hash).await?;
            for index in 0..2 {
                global[index] = self
                    .rpc(
                        if index == 0 {
                            "throttle.global_down.max_rate"
                        } else {
                            "throttle.global_up.max_rate"
                        },
                        &[Value::from("")],
                        true,
                    )
                    .await?
                    .integer()
                    .filter(|v| *v >= 0)
                    .ok_or_else(response_error)?;
                if !group.is_empty() {
                    reported[index] = self.throttle(index, &group).await?;
                    raw[index] = if reported[index] == 0 && global[index] == 0 {
                        None
                    } else {
                        Some(reported[index].max(0))
                    };
                }
                let operation = if index == 0 {
                    TorrentOperation::DownloadLimit
                } else {
                    TorrentOperation::UploadLimit
                };
                current.capabilities.push(operation);
                if global[index] == 0 {
                    current.warnings.push(if index == 0 {
                        TorrentSettingsWarning::GlobalDownloadUnlimited
                    } else {
                        TorrentSettingsWarning::GlobalUploadUnlimited
                    });
                }
                if raw[index].is_none() {
                    current.explicit_limits.push(operation);
                    current.warnings.push(if index == 0 {
                        TorrentSettingsWarning::DownloadLimitUnobserved
                    } else {
                        TorrentSettingsWarning::UploadLimitUnobserved
                    });
                } else if matches!(setters[index], Setter::KiB(_))
                    && raw[index].is_some_and(|value| value % 1024 != 0)
                {
                    current.explicit_limits.push(operation);
                    current.warnings.push(if index == 0 {
                        TorrentSettingsWarning::DownloadLimitPrecision
                    } else {
                        TorrentSettingsWarning::UploadLimitPrecision
                    });
                }
            }
            current.download_limit = raw[0].map(|v| ((v + 1023) / 1024) as u32).unwrap_or(0);
            current.upload_limit = raw[1].map(|v| ((v + 1023) / 1024) as u32).unwrap_or(0);
            if self.group(hash).await? != group {
                return Err(changed());
            }
            for (index, expected) in global.iter().enumerate() {
                let latest = self
                    .rpc(
                        if index == 0 {
                            "throttle.global_down.max_rate"
                        } else {
                            "throttle.global_up.max_rate"
                        },
                        &[Value::from("")],
                        true,
                    )
                    .await?;
                if latest.integer() != Some(*expected) {
                    return Err(changed());
                }
            }
            let latest = self.selected(hash).await?;
            let mut compared = current.clone();
            compared.download = latest;
            if revision(&current, &[])? != revision(&compared, &[])?
                || paused(&current.download) != paused(&compared.download)
            {
                return Err(changed());
            }
            if !paused(&current.download) {
                current
                    .warnings
                    .push(TorrentSettingsWarning::PauseForLimits);
            }
        } else {
            current
                .warnings
                .push(TorrentSettingsWarning::SpeedMethodsUnavailable);
        }
        if self.directory_settings_supported {
            let latest = self.selected(hash).await?;
            let (path, location) = self.directory_location(hash, &latest.content_path).await?;
            let mut compared = current.clone();
            compared.download = latest;
            if path != current.save_path
                || Some(location) != current.directory_location
                || revision(&compared, &[])? != revision(&current, &[])?
                || paused(&compared.download) != paused(&current.download)
            {
                return Err(changed());
            }
        }
        current.revision = hex::encode(Sha256::digest(serde_json::to_vec(&(
            revision(&current, &[])?,
            group,
            raw,
            reported,
            global,
            &current.directory_location,
            paused(&current.download),
        ))?));
        Ok(Observation {
            current,
            raw,
            global,
        })
    }
    pub(super) async fn read_settings(&self, hash: &str) -> Result<TorrentSettings> {
        let mut session = self.settings_session.lock().await;
        // Nested RPC futures are large in debug builds. Keep observation state off
        // the desktop worker stack, including when another settings write awaits it.
        let observation = Box::pin(self.observe(hash)).await?;
        let current = observation.current.clone();
        *session = Some(Session {
            observation,
            group: format!("mp_{}", uuid::Uuid::new_v4().simple()),
            attempted: [false; 3],
            prepared: [None; 2],
        });
        Ok(current)
    }
    pub(super) async fn write_settings(
        &self,
        current: &TorrentSettings,
        patch: &TorrentSettingsPatch,
        op: TorrentOperation,
    ) -> Result<()> {
        if !self.settings_operations(current, patch)?.contains(&op) {
            return Err(failure("torrent_settings_unsupported"));
        }
        if matches!(op, TorrentOperation::Tags | TorrentOperation::RemoveTags) {
            let latest = self.selected(&current.download.hash).await?;
            if latest.name != current.download.name
                || latest.size != current.download.size
                || latest.content_path != current.download.content_path
            {
                return Err(changed());
            }
            let mut tags = latest.tags;
            if op == TorrentOperation::RemoveTags {
                tags.retain(|tag| !patch.tags_to_remove().contains(tag));
            } else {
                for tag in &patch.tags {
                    if !tags.contains(tag) {
                        tags.push(tag.clone());
                    }
                }
            }
            if tags.len() > 1000 {
                return Err(failure("torrent_settings_validation"));
            }
            return accepted(
                self.rpc(
                    "d.custom1.set",
                    &[
                        Value::String(current.download.hash.to_ascii_uppercase()),
                        Value::String(tags.join(",")),
                    ],
                    false,
                )
                .await?,
            );
        }
        if op == TorrentOperation::RebindDirectory {
            let directory = patch.rebind_directory.as_deref().ok_or_else(changed)?;
            let latest = self.selected(&current.download.hash).await?;
            let (path, location) = self
                .directory_location(&latest.hash, &latest.content_path)
                .await?;
            if !paused(&latest)
                || latest.name != current.download.name
                || latest.size != current.download.size
                || latest.content_path != current.download.content_path
                || path != current.save_path
                || Some(location) != current.directory_location
            {
                return Err(changed());
            }
            return accepted(
                self.rpc(
                    "d.directory.set",
                    &[
                        Value::String(latest.hash.to_ascii_uppercase()),
                        Value::from(directory),
                    ],
                    false,
                )
                .await?,
            );
        }
        let mut guard = self.settings_session.lock().await;
        let session = guard.as_mut().ok_or_else(changed)?;
        if session.observation.current.revision != current.revision
            || Box::pin(self.observe(&current.download.hash))
                .await?
                .current
                .revision
                != current.revision
        {
            return Err(changed());
        }
        let index = match op {
            TorrentOperation::PrepareDownloadLimit => 0,
            TorrentOperation::PrepareUploadLimit => 1,
            TorrentOperation::ActivateLimits => 2,
            _ => return Err(failure("torrent_settings_unsupported")),
        };
        if session.attempted[index]
            || (index > 0 && session.prepared[0].is_none())
            || (index == 2 && session.prepared[1].is_none())
        {
            return Err(failure("rtorrent_limits_unprepared"));
        }
        if index == 0
            && (self.throttle(0, &session.group).await? != -1
                || self.throttle(1, &session.group).await? != -1)
        {
            return Err(changed());
        }
        if index == 2 {
            // Verify both prepared directions before making the group effective. A disabled
            // global throttle masks positive limits; their single setter acknowledgements remain authoritative.
            for direction in 0..2 {
                let found = self.throttle(direction, &session.group).await?;
                let wanted = session.prepared[direction].ok_or_else(changed)?;
                if (session.observation.global[direction] > 0 || found != 0)
                    && found.max(0) != wanted
                {
                    return Err(changed());
                }
            }
            session.attempted[index] = true;
            return accepted(
                self.rpc(
                    "d.throttle_name.set",
                    &[
                        Value::String(current.download.hash.to_ascii_uppercase()),
                        Value::from(session.group.as_str()),
                    ],
                    false,
                )
                .await?,
            );
        }
        let limit = if index == 0 {
            patch.download_limit
        } else {
            patch.upload_limit
        };
        let bytes = limit
            .map(|v| i64::from(v) * 1024)
            .or(session.observation.raw[index])
            .ok_or_else(|| failure("rtorrent_limit_confirmation"))?;
        let setter = self
            .speed_methods
            .ok_or_else(|| failure("torrent_settings_unsupported"))?[index];
        let (method, params) = match setter {
            Setter::KiB(method) => {
                if bytes % 1024 != 0 {
                    return Err(failure("rtorrent_limit_confirmation"));
                }
                (
                    method,
                    vec![
                        Value::from(""),
                        Value::from(session.group.as_str()),
                        Value::String((bytes / 1024).to_string()),
                    ],
                )
            }
            Setter::Bytes(method) => (
                method,
                vec![Value::from(session.group.as_str()), Value::Integer(bytes)],
            ),
        };
        session.attempted[index] = true;
        accepted(self.rpc(method, &params, false).await?)?;
        session.prepared[index] = Some(bytes);
        Ok(())
    }
}
