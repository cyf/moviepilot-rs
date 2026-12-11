//! Native wire translations for the provider-neutral torrent settings contract.
use super::{
    checked, endpoint, get, qbittorrent::Qbittorrent, transmission::Transmission, DownloadProvider,
};
use crate::{downloads::settings::*, models::Download, AppError, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

fn invalid() -> AppError {
    failure("download_response")
}
async fn qb_json(q: &Qbittorrent, route: &str, query: &[(&str, &str)]) -> Result<Value> {
    let response = get(&q.client, &endpoint(&q.base, route)?, &[], query).await?;
    let bytes = crate::metadata::bounded_bytes(response, 4 * 1024 * 1024).await?;
    serde_json::from_slice(&bytes).map_err(|_| invalid())
}
fn speed(v: &Value) -> Result<u32> {
    let value = v.as_i64().ok_or_else(invalid)?;
    if value < -1 || value > i64::from(u32::MAX) * 1024 {
        return Err(invalid());
    }
    // qBittorrent represents unlimited as either zero or -1.
    Ok(if value <= 0 {
        0
    } else {
        ((value + 1023) / 1024) as u32
    })
}
fn ratio(v: &Value) -> Result<f64> {
    let value = v.as_f64().ok_or_else(invalid)?;
    if value == -2.0 || value == -1.0 || (0.0..=100_000.0).contains(&value) {
        Ok(value)
    } else {
        Err(invalid())
    }
}
fn minutes(v: &Value) -> Result<i32> {
    let value = v.as_i64().ok_or_else(invalid)?;
    if (-2..=10_000_000).contains(&value) {
        Ok(value as i32)
    } else {
        Err(invalid())
    }
}
pub(super) async fn qb_read(q: &Qbittorrent, hash: &str) -> Result<TorrentSettings> {
    crate::downloads::removal::validate_hash(hash)?;
    let values = qb_json(q, "api/v2/torrents/info", &[("hashes", hash)]).await?;
    let values = values.as_array().ok_or_else(invalid)?;
    if values.len() != 1 {
        return Err(failure("torrent_settings_changed"));
    }
    let v = &values[0];
    let download = super::qbittorrent::parse_download(v)?;
    if !download.hash.eq_ignore_ascii_case(hash) {
        return Err(invalid());
    }
    let save_path = v["save_path"].as_str().ok_or_else(invalid)?.to_owned();
    crate::downloads::directory::validate(Some(&save_path))?;
    let trackers = qb_json(q, "api/v2/torrents/trackers", &[("hash", hash)]).await?;
    let trackers = trackers
        .as_array()
        .ok_or_else(invalid)?
        .iter()
        .map(|v| v["url"].as_str().map(str::to_owned).ok_or_else(invalid))
        .collect::<Result<Vec<_>>>()?;
    // Automatic torrent management may move data when the category changes. Require users
    // to disable it in qBittorrent before offering location/category controls here.
    let auto = v["auto_tmm"].as_bool().ok_or_else(invalid)?;
    let mut capabilities = vec![
        TorrentOperation::Tags,
        TorrentOperation::RemoveTags,
        TorrentOperation::Trackers,
        TorrentOperation::DownloadLimit,
        TorrentOperation::UploadLimit,
        TorrentOperation::SeedingPolicy,
    ];
    if !auto {
        capabilities.extend([
            TorrentOperation::Category,
            TorrentOperation::SavePath,
            TorrentOperation::RenameRoot,
        ]);
    }
    let mut current = TorrentSettings {
        speed_unit: "KiB/s".into(),
        download,
        save_path,
        download_limit: speed(&v["dl_limit"])?,
        upload_limit: speed(&v["up_limit"])?,
        ratio_limit: ratio(&v["ratio_limit"])?,
        seeding_time_limit: minutes(&v["seeding_time_limit"])?,
        inactive_seeding_time_limit: minutes(&v["inactive_seeding_time_limit"])?,
        seeding_time_kind: "total".into(),
        capabilities,
        tracker_count: trackers.len() as u32,
        revision: String::new(),
        explicit_limits: vec![],
        warnings: vec![],
        directory_location: None,
    };
    current.revision = hex::encode(Sha256::digest(serde_json::to_vec(&(
        revision(&current, &trackers)?,
        &v["dl_limit"],
        &v["up_limit"],
    ))?));
    Ok(current)
}
pub(super) async fn qb_update(
    q: &Qbittorrent,
    current: &TorrentSettings,
    patch: &TorrentSettingsPatch,
    op: TorrentOperation,
) -> Result<()> {
    patch.validate()?;
    if !current.capabilities.contains(&op) || !patch.operations().contains(&op) {
        return Err(failure("torrent_settings_unsupported"));
    }
    let hash = current.download.hash.clone();
    crate::downloads::removal::validate_hash(&hash)?;
    let unsupported = || failure("torrent_settings_unsupported");
    let mut fields = vec![("hashes", hash.clone())];
    let route = match op {
        TorrentOperation::Tags => {
            fields.push(("tags", patch.tags.join(",")));
            "addTags"
        }
        TorrentOperation::RemoveTags => {
            fields.push(("tags", patch.tags_to_remove().join(",")));
            "removeTags"
        }
        TorrentOperation::Trackers => {
            fields = vec![("hash", hash), ("urls", patch.trackers.join("\n"))];
            "addTrackers"
        }
        TorrentOperation::DownloadLimit => {
            let limit = patch.download_limit.ok_or_else(unsupported)?;
            fields.push(("limit", (u64::from(limit) * 1024).to_string()));
            "setDownloadLimit"
        }
        TorrentOperation::UploadLimit => {
            let limit = patch.upload_limit.ok_or_else(unsupported)?;
            fields.push(("limit", (u64::from(limit) * 1024).to_string()));
            "setUploadLimit"
        }
        TorrentOperation::Category => {
            fields.push(("category", patch.category.clone().ok_or_else(unsupported)?));
            "setCategory"
        }
        TorrentOperation::SeedingPolicy => {
            fields.push((
                "ratioLimit",
                patch.ratio_limit.unwrap_or(current.ratio_limit).to_string(),
            ));
            fields.push((
                "seedingTimeLimit",
                patch
                    .seeding_time_limit
                    .unwrap_or(current.seeding_time_limit)
                    .to_string(),
            ));
            fields.push((
                "inactiveSeedingTimeLimit",
                current.inactive_seeding_time_limit.to_string(),
            ));
            "setShareLimits"
        }
        TorrentOperation::SavePath => {
            fields.push(("location", patch.save_path.clone().ok_or_else(unsupported)?));
            "setLocation"
        }
        TorrentOperation::RenameRoot => {
            let rename = patch.rename_root.as_ref().ok_or_else(unsupported)?;
            fields = vec![
                ("hash", hash),
                ("oldPath", rename.old_name.clone()),
                ("newPath", rename.new_name.clone()),
            ];
            "renameFolder"
        }
        _ => return Err(failure("torrent_settings_unsupported")),
    };
    // Never retry an external write, including tracker additions and relocation.
    checked(
        q.client
            .post(endpoint(&q.base, &format!("api/v2/torrents/{route}"))?)
            .form(&fields)
            .send()
            .await?,
    )
    .await?;
    Ok(())
}

pub(super) async fn qb_root(
    q: &Qbittorrent,
    current: &TorrentSettings,
) -> Result<crate::downloads::source::TorrentRootFolder> {
    use crate::downloads::source::{failure, joined, normalized, TorrentRootFolder};
    crate::downloads::removal::validate_hash(&current.download.hash)?;
    let values = qb_json(
        q,
        "api/v2/torrents/files",
        &[("hash", &current.download.hash)],
    )
    .await?;
    let values = values
        .as_array()
        .filter(|v| !v.is_empty() && v.len() <= 10_000)
        .ok_or_else(|| failure("source_root_unsupported"))?;
    let mut paths = std::collections::BTreeMap::new();
    let mut root = None;
    for value in values {
        let path = value["name"]
            .as_str()
            .ok_or_else(invalid)?
            .replace('\\', "/");
        let parts = path.split('/').collect::<Vec<_>>();
        if parts.len() < 2
            || parts.iter().any(|v| {
                v.is_empty() || matches!(*v, "." | "..") || v.chars().any(char::is_control)
            })
        {
            return Err(failure("source_root_unsupported"));
        }
        if root.as_deref().is_some_and(|v| v != parts[0]) {
            return Err(failure("source_root_unsupported"));
        }
        root = Some(parts[0].to_owned());
        let size = value["size"].as_u64().ok_or_else(invalid)?;
        if paths.insert(path, size).is_some() {
            return Err(invalid());
        }
    }
    let name = root.ok_or_else(|| failure("source_root_unsupported"))?;
    if normalized(&current.download.content_path)
        != joined(&current.save_path, std::slice::from_ref(&name))
    {
        return Err(failure("source_root_unsupported"));
    }
    Ok(TorrentRootFolder {
        name,
        files: paths.len() as u32,
        revision: hex::encode(Sha256::digest(serde_json::to_vec(&paths)?)),
    })
}
fn tr_policy(mode: &Value, limit: &Value, time: bool) -> Result<f64> {
    match mode.as_u64() {
        Some(0) => Ok(-2.0),
        Some(2) => Ok(-1.0),
        Some(1) => {
            let value = limit.as_f64().ok_or_else(invalid)?;
            if value < 0.0
                || !value.is_finite()
                || (time && (value.fract() != 0.0 || value > 10_000_000.0))
            {
                return Err(invalid());
            }
            Ok(value)
        }
        _ => Err(invalid()),
    }
}
fn tr_speed(value: &Value, enabled: &Value) -> Result<u32> {
    let speed = value
        .as_u64()
        .and_then(|v| u32::try_from(v).ok())
        .ok_or_else(invalid)?;
    Ok(if enabled.as_bool().ok_or_else(invalid)? {
        speed
    } else {
        0
    })
}
pub(super) async fn tr_read(t: &Transmission, hash: &str) -> Result<TorrentSettings> {
    crate::downloads::removal::validate_hash(hash)?;
    let body = t.rpc("torrent-get", json!({"ids":[hash],"fields":["hashString","name","status","percentDone","totalSize","rateDownload","downloadDir","labels","error","leftUntilDone","metadataPercentComplete","downloadLimit","downloadLimited","uploadLimit","uploadLimited","seedRatioMode","seedRatioLimit","seedIdleMode","seedIdleLimit","trackers"]}), true).await?;
    let values = body["torrents"].as_array().ok_or_else(invalid)?;
    if values.len() != 1 {
        return Err(failure("torrent_settings_changed"));
    }
    let v = &values[0];
    let download: Download = super::transmission::parse_download(v)?;
    if !download.hash.eq_ignore_ascii_case(hash) {
        return Err(invalid());
    }
    let save_path = v["downloadDir"].as_str().ok_or_else(invalid)?.to_owned();
    crate::downloads::directory::validate(Some(&save_path))?;
    let trackers = v["trackers"]
        .as_array()
        .ok_or_else(invalid)?
        .iter()
        .map(|v| {
            v["announce"]
                .as_str()
                .map(str::to_owned)
                .ok_or_else(invalid)
        })
        .collect::<Result<Vec<_>>>()?;
    let mut current = TorrentSettings {
        speed_unit: t.speed_unit.clone(),
        download,
        save_path,
        download_limit: tr_speed(&v["downloadLimit"], &v["downloadLimited"])?,
        upload_limit: tr_speed(&v["uploadLimit"], &v["uploadLimited"])?,
        ratio_limit: tr_policy(&v["seedRatioMode"], &v["seedRatioLimit"], false)?,
        seeding_time_limit: tr_policy(&v["seedIdleMode"], &v["seedIdleLimit"], true)? as i32,
        inactive_seeding_time_limit: -1,
        seeding_time_kind: "idle".into(),
        capabilities: vec![
            TorrentOperation::Tags,
            TorrentOperation::RemoveTags,
            TorrentOperation::Trackers,
            TorrentOperation::DownloadLimit,
            TorrentOperation::UploadLimit,
            TorrentOperation::SeedingPolicy,
            TorrentOperation::SavePath,
        ],
        tracker_count: trackers.len() as u32,
        revision: String::new(),
        explicit_limits: vec![],
        warnings: vec![],
        directory_location: None,
    };
    current.revision = revision(&current, &trackers)?;
    Ok(current)
}
pub(super) async fn tr_update(
    t: &Transmission,
    current: &TorrentSettings,
    patch: &TorrentSettingsPatch,
    op: TorrentOperation,
) -> Result<()> {
    patch.validate()?;
    if !current.capabilities.contains(&op) || !patch.operations().contains(&op) {
        return Err(failure("torrent_settings_unsupported"));
    }
    let hash = &current.download.hash;
    crate::downloads::removal::validate_hash(hash)?;
    if op == TorrentOperation::SavePath {
        t.rpc(
            "torrent-set-location",
            json!({"ids":[hash],"location":patch.save_path,"move":true}),
            false,
        )
        .await?;
        return Ok(());
    }
    let mut args = json!({"ids":[hash]});
    match op {
        TorrentOperation::Tags | TorrentOperation::RemoveTags => {
            // Transmission replaces labels. Merge with a fresh read to retain identity tags.
            let latest = t.torrent_settings(hash).await?;
            if latest.download.name != current.download.name
                || latest.download.size != current.download.size
                || latest.download.content_path != current.download.content_path
            {
                return Err(failure("torrent_settings_changed"));
            }
            let mut labels = latest.download.tags;
            if op == TorrentOperation::RemoveTags {
                labels.retain(|tag| !patch.tags_to_remove().contains(tag));
            } else {
                for tag in &patch.tags {
                    if !labels.contains(tag) {
                        labels.push(tag.clone());
                    }
                }
            }
            args["labels"] = json!(labels);
        }
        TorrentOperation::Trackers => args["trackerAdd"] = json!(patch.trackers),
        TorrentOperation::DownloadLimit => {
            let limit = patch
                .download_limit
                .ok_or_else(|| failure("torrent_settings_unsupported"))?;
            args["downloadLimited"] = json!(limit != 0);
            args["downloadLimit"] = json!(limit);
        }
        TorrentOperation::UploadLimit => {
            let limit = patch
                .upload_limit
                .ok_or_else(|| failure("torrent_settings_unsupported"))?;
            args["uploadLimited"] = json!(limit != 0);
            args["uploadLimit"] = json!(limit);
        }
        TorrentOperation::SeedingPolicy => {
            if let Some(limit) = patch.ratio_limit {
                args["seedRatioMode"] = json!(if limit == -2.0 {
                    0
                } else if limit == -1.0 {
                    2
                } else {
                    1
                });
                if limit >= 0.0 {
                    args["seedRatioLimit"] = json!(limit);
                }
            }
            if let Some(limit) = patch.seeding_time_limit {
                args["seedIdleMode"] = json!(if limit == -2 {
                    0
                } else if limit == -1 {
                    2
                } else {
                    1
                });
                if limit >= 0 {
                    args["seedIdleLimit"] = json!(limit);
                }
            }
        }
        _ => return Err(failure("torrent_settings_unsupported")),
    }
    t.rpc("torrent-set", args, false).await?;
    Ok(())
}
