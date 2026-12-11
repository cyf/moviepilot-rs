use crate::{
    db::{Database, OrganizedDownloadFile},
    models::{
        LibraryItem, Media, OrganizationEntry, OrganizationFileKind, OrganizationPlan,
        ReleaseRecognition,
    },
    service::{MovieIdentity, SavedPlan},
    storage_browser::filesystem::signature,
    AppError, Result,
};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, path::Path};

pub(crate) fn destination_changed() -> AppError {
    AppError::new(
        "destination_changed",
        "A previously organized file changed. Create a new preview.",
    )
}

pub(crate) fn matches_media(item: &LibraryItem, destination: &str, media: &Media) -> bool {
    item.path == destination
        && item.media.provider == media.provider
        && item.media.kind == media.kind
        && item.media.id == media.id
        && item.media.same_episode_order(media)
        && item.media.episode_order_revision == media.episode_order_revision
}

pub(crate) fn has_upgrade_collision(
    db: &Database,
    plan: &OrganizationPlan,
    media: &Media,
    recognitions: &HashMap<String, ReleaseRecognition>,
) -> Result<bool> {
    let videos = plan
        .entries
        .iter()
        .filter(|entry| entry.kind == OrganizationFileKind::Video);
    if media.kind == "movie" && videos.clone().count() != 1 {
        return Ok(false);
    }
    let mut upgrade = false;
    for entry in videos.filter(|entry| entry.collision) {
        let Some(recognition) = recognitions.get(&entry.source) else {
            return Ok(false);
        };
        if !is_video_upgrade(db, entry, media, recognition)? {
            return Ok(false);
        }
        upgrade = true;
    }
    Ok(upgrade)
}

fn is_video_upgrade(
    db: &Database,
    entry: &OrganizationEntry,
    media: &Media,
    new: &ReleaseRecognition,
) -> Result<bool> {
    if !Path::new(&entry.destination)
        .symlink_metadata()
        .is_ok_and(|metadata| metadata.is_file() && !crate::library::is_link(&metadata))
    {
        return Ok(false);
    }
    let Some(id) = db
        .organized_download_file(&entry.destination)?
        .and_then(|receipt| receipt.library_item_id)
    else {
        return Ok(false);
    };
    let Some(item) = db.get::<LibraryItem>("library", &id)? else {
        return Ok(false);
    };
    let Some(old) = &item.recognition else {
        return Ok(false);
    };
    let same_scope = if media.kind == "tv" {
        new.season.is_some()
            && !new.episodes.is_empty()
            && old.season == new.season
            && old.episodes == new.episodes
    } else {
        old.resolution == new.resolution
    };
    Ok(matches_media(&item, &entry.destination, media)
        && same_scope
        && crate::recognize::quality_score(new) > crate::recognize::quality_score(old))
}

pub(crate) fn file_receipt(
    media: &Media,
    entry: &OrganizationEntry,
    source_signature: &str,
    source_revision: &str,
) -> Result<OrganizedDownloadFile> {
    let destination_revision = signature(Path::new(&entry.destination))?;
    let fields = serde_json::to_vec(&(
        (&media.provider, &media.kind, media.id),
        (&media.episode_group, &media.episode_order_revision),
        (
            &entry.source,
            &entry.destination,
            &entry.video_source,
            entry.kind,
        ),
        source_signature,
        source_revision,
        &destination_revision,
    ))?;
    Ok(OrganizedDownloadFile {
        fingerprint: hex::encode(Sha256::digest(fields)),
        library_item_id: None,
        destination_revision: Some(destination_revision),
    })
}

fn matches_file(
    record: &OrganizedDownloadFile,
    media: &Media,
    entry: &OrganizationEntry,
    source_signature: &str,
) -> bool {
    signature(Path::new(&entry.source))
        .and_then(|revision| file_receipt(media, entry, source_signature, &revision))
        .is_ok_and(|file| file.fingerprint == record.fingerprint)
}

pub(crate) fn reuse_files(
    db: &Database,
    plan: &mut OrganizationPlan,
    media: &Media,
    source_signatures: &HashMap<String, String>,
    movie_identities: &HashMap<String, MovieIdentity>,
) -> Result<HashMap<String, OrganizedDownloadFile>> {
    let mut reused = HashMap::new();
    if !plan.entries.iter().any(|entry| entry.collision) {
        return Ok(reused);
    }
    let mut destinations = HashMap::new();
    for entry in &plan.entries {
        *destinations
            .entry(entry.destination.to_lowercase())
            .or_insert(0) += 1;
    }
    for entry in &mut plan.entries {
        if !entry.collision || destinations[&entry.destination.to_lowercase()] != 1 {
            continue;
        }
        let Some(record) = db.organized_download_file(&entry.destination)? else {
            continue;
        };
        let media = movie_identities
            .get(entry.video_source.as_deref().unwrap_or(&entry.source))
            .map_or(media, |identity| &identity.media);
        if !matches_file(&record, media, entry, &source_signatures[&entry.source]) {
            continue;
        }
        if entry.kind == OrganizationFileKind::Video {
            let Some(id) = &record.library_item_id else {
                continue;
            };
            let Some(item) = db.get::<LibraryItem>("library", id)? else {
                continue;
            };
            if !matches_media(&item, &entry.destination, media) {
                continue;
            }
        }
        entry.collision = false;
        reused.insert(entry.destination.clone(), record);
    }
    Ok(reused)
}

pub(crate) fn validate_reuse(
    db: &Database,
    saved: &SavedPlan,
    entry: &OrganizationEntry,
    record: &OrganizedDownloadFile,
) -> Result<()> {
    let media = saved.entry_media(entry);
    if db.organized_download_file(&entry.destination)?.as_ref() != Some(record)
        || !matches_file(
            record,
            media,
            entry,
            &saved.source_signatures[&entry.source],
        )
    {
        return Err(destination_changed());
    }
    if let Some(id) = &record.library_item_id {
        if !db
            .get::<LibraryItem>("library", id)?
            .is_some_and(|item| matches_media(&item, &entry.destination, media))
        {
            return Err(destination_changed());
        }
    }
    Ok(())
}
