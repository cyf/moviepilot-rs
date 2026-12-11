use crate::{
    db::VideoOrganizationRecord,
    models::{LibraryItem, OrganizationHistory, OrganizationHistorySources, OrganizationRecord},
    music::organization::MusicOrganizationKind,
    storage_browser::{
        is_remote_root, StorageEntryKind, StorageListRequest, StorageRoot, StorageTransferMode,
        StorageTransferReview,
    },
    AppError, Engine, Result,
};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{atomic::AtomicBool, Arc},
};

fn unavailable() -> AppError {
    AppError::new(
        "organization_source_unavailable",
        "A recorded file is missing, changed, or outside the configured storage.",
    )
}

fn local_source<'a>(
    roots: &'a [StorageRoot],
    source: Option<&str>,
) -> Result<(&'a StorageRoot, String)> {
    let source = source
        .map(Path::new)
        .filter(|path| path.is_absolute())
        .ok_or_else(unavailable)?;
    let source_key = super::path_key(source);
    let root = roots
        .iter()
        .filter(|root| root.available && !root.read_only && !is_remote_root(&root.id))
        .filter_map(|root| {
            let key = super::path_key(Path::new(&root.path));
            source_key
                .strip_prefix(key.trim_end_matches('/'))
                .filter(|suffix| suffix.starts_with('/'))
                .map(|suffix| (suffix.len(), root))
        })
        .min_by_key(|(length, _)| *length)
        .map(|(_, root)| root)
        .ok_or_else(unavailable)?;
    let source = super::path_text(source);
    let base = super::path_text(Path::new(&root.path));
    let relative: PathBuf = Path::new(&source)
        .components()
        .skip(Path::new(&base).components().count())
        .collect();
    Ok((
        root,
        relative
            .to_str()
            .ok_or_else(unavailable)?
            .replace('\\', "/"),
    ))
}

impl Engine {
    pub(crate) fn hidden_organization_history(&self) -> Result<HashSet<String>> {
        Ok(self
            .db
            .write_once(|tx| tx.list_ids("hidden_transfer_history"))?
            .into_iter()
            .collect())
    }

    pub(crate) fn remove_organization_history(
        &self,
        ids: &[String],
        confirmed: bool,
    ) -> Result<()> {
        if !confirmed {
            return Err(AppError::new(
                "confirmation_required",
                "Confirm which organization records to remove.",
            ));
        }
        let selected: HashSet<_> = ids.iter().map(String::as_str).collect();
        if ids.is_empty()
            || ids.len() > 100
            || selected.len() != ids.len()
            || ids.iter().any(|id| id.is_empty() || id.len() > 512)
        {
            return Err(AppError::new(
                "validation",
                "Select 1–100 distinct organization records.",
            ));
        }
        let videos = self.db.video_organization_history()?;
        let music = self.music_organization_history()?;
        let known: HashSet<_> = videos
            .iter()
            .map(|record| record.item.id.as_str())
            .chain(music.iter().map(|record| record.id.as_str()))
            .collect();
        if !selected.is_subset(&known) {
            return Err(AppError::new(
                "not_found",
                "An organization record was removed.",
            ));
        }
        self.db.write_once(|tx| {
            for id in ids {
                tx.put("hidden_transfer_history", id, &true)?;
            }
            Ok(())
        })?;
        self.emit("library", "Organization records removed");
        Ok(())
    }
    pub fn organization_history(
        &self,
        query: Option<&str>,
        day: Option<&str>,
        page: u32,
    ) -> Result<OrganizationHistory> {
        self.organization_history_page(query, day, page, 30, true)
    }

    pub async fn organization_history_sources(
        self: &Arc<Self>,
        ids: &[String],
    ) -> Result<OrganizationHistorySources> {
        Ok(self.organization_history_selection(ids).await?.0)
    }

    pub(crate) async fn organization_history_selection(
        self: &Arc<Self>,
        ids: &[String],
    ) -> Result<(OrganizationHistorySources, HashMap<String, LibraryItem>)> {
        let selected: HashSet<_> = ids.iter().collect();
        if ids.is_empty()
            || ids.len() > 100
            || ids.len() != selected.len()
            || ids.iter().any(|id| id.is_empty() || id.len() > 512)
        {
            return Err(AppError::new(
                "validation",
                "Select 1–100 distinct organization records.",
            ));
        }
        let cancelled = AtomicBool::new(false);
        let hidden = self.hidden_organization_history()?;
        let roots = self.storage_roots()?;
        let mut selected_root = None;
        let mut pages = HashMap::new();
        let mut matches = HashMap::new();
        let mut entries = Vec::new();
        for id in ids {
            let record: VideoOrganizationRecord = self
                .db
                .get("video_organization_history", id)?
                .filter(|_| !hidden.contains(id))
                .ok_or_else(unavailable)?;
            let previous = if record.moved_to.is_none() {
                self.db
                    .get::<StorageTransferReview>("storage_transfers", id)?
            } else {
                None
            };
            let moved_to = record.moved_to.or_else(|| {
                previous.as_ref().and_then(|review| {
                    matches!(review.request.mode, StorageTransferMode::Move)
                        .then(|| review.request.target.clone())
                })
            });
            let remote_source = record.storage_source.or_else(|| {
                previous
                    .map(|review| review.request.source)
                    .filter(|source| {
                        is_remote_root(&source.root_id)
                            && record.source.as_deref() == Some(&source.path)
                    })
            });
            let stored = if let Some(target) = moved_to {
                let path = if target.directory.is_empty() {
                    target.name
                } else {
                    format!("{}/{}", target.directory, target.name)
                };
                Some((target.root_id, target.root_revision, path, None))
            } else {
                remote_source.map(|source| {
                    (
                        source.root_id,
                        source.root_revision,
                        source.path,
                        Some(source.revision),
                    )
                })
            };
            let (root, relative, expected_revision) =
                if let Some((id, revision, path, expected)) = stored {
                    let root = roots
                        .iter()
                        .find(|root| root.available && root.id == id)
                        .ok_or_else(unavailable)?;
                    if root.revision != revision {
                        return Err(AppError::new(
                            "storage_changed",
                            "The source storage root changed.",
                        ));
                    }
                    (root, path, expected)
                } else {
                    let (root, path) = local_source(&roots, record.source.as_deref())?;
                    (root, path, None)
                };
            let current = selected_root.get_or_insert(root);
            if current.id != root.id {
                return Err(AppError::new(
                    "organization_source_root",
                    "Select records from one storage root.",
                ));
            }
            let parent = relative.rsplit_once('/').map_or("", |(parent, _)| parent);
            let page = match pages.entry(parent.to_owned()) {
                std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::hash_map::Entry::Vacant(entry) => entry.insert(
                    self.list_workflow_storage(
                        StorageListRequest {
                            root_id: root.id.clone(),
                            path: parent.into(),
                            show_hidden: true,
                        },
                        &cancelled,
                    )
                    .await
                    .map_err(|error| match error.code.as_str() {
                        "storage_missing" | "storage_unavailable" | "storage_remote_missing" => {
                            unavailable()
                        }
                        _ => error,
                    })?,
                ),
            };
            if page.root.id != root.id || page.root.revision != root.revision || page.truncated {
                return Err(AppError::new(
                    "storage_changed",
                    "The source storage root changed.",
                ));
            }
            let path_key = super::path_key(Path::new(&relative));
            let remote = is_remote_root(&root.id);
            let entry = page
                .entries
                .iter()
                .find(|entry| {
                    !entry.revision.is_empty()
                        && expected_revision
                            .as_ref()
                            .is_none_or(|revision| entry.revision == *revision)
                        && (if remote {
                            entry.path == relative
                        } else {
                            super::path_key(Path::new(&entry.path)) == path_key
                        })
                        && (matches!(entry.kind, StorageEntryKind::Directory)
                            || matches!(entry.kind, StorageEntryKind::File)
                                && super::supported(Path::new(&entry.path)))
                })
                .ok_or_else(unavailable)?;
            if let std::collections::hash_map::Entry::Vacant(slot) =
                matches.entry(entry.path.clone())
            {
                slot.insert(record.item);
                entries.push(entry.clone());
            }
        }
        Ok((
            OrganizationHistorySources {
                root: selected_root.ok_or_else(unavailable)?.clone(),
                entries,
            },
            matches,
        ))
    }

    pub(crate) fn organization_history_page(
        &self,
        query: Option<&str>,
        day: Option<&str>,
        page: u32,
        page_size: usize,
        clamp_page: bool,
    ) -> Result<OrganizationHistory> {
        if page == 0 || query.is_some_and(|value| value.len() > 200) {
            return Err(AppError::new(
                "validation",
                "Enter a valid search term and page.",
            ));
        }
        let day = day
            .map(|date| chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d"))
            .transpose()
            .map_err(|_| AppError::new("validation", "Use a date in YYYY-MM-DD format."))?;
        let query = query.unwrap_or_default().trim();
        let matcher = if query.contains(['*', '?']) {
            let pattern = regex::escape(query)
                .replace(r"\*", ".*")
                .replace(r"\?", ".");
            Some(
                regex::Regex::new(&format!("(?i)^{pattern}$"))
                    .map_err(|_| AppError::new("validation", "Enter a shorter search pattern."))?,
            )
        } else {
            None
        };
        let needle = query.to_lowercase();
        let matches = |value: &str| {
            matcher.as_ref().map_or_else(
                || value.to_lowercase().contains(&needle),
                |pattern| pattern.is_match(value),
            )
        };
        let mut records = Vec::new();
        let hidden = self.hidden_organization_history()?;
        for record in self.db.video_organization_history()? {
            records.push(OrganizationRecord {
                id: record.item.id,
                title: record.item.media.title,
                kind: record.item.media.kind,
                source: record.source,
                destination: record.item.path,
                organized_at: record.item.added_at,
            });
        }
        for item in self.music_organization_history()? {
            if matches!(
                item.kind,
                MusicOrganizationKind::Audio | MusicOrganizationKind::CueImage
            ) {
                let title = Path::new(&item.path)
                    .file_stem()
                    .and_then(|name| name.to_str())
                    .unwrap_or(&item.path)
                    .to_owned();
                records.push(OrganizationRecord {
                    id: item.id,
                    title,
                    kind: "music".into(),
                    source: None,
                    destination: item.path,
                    organized_at: item.organized_at,
                });
            }
        }
        records.retain(|record| {
            !hidden.contains(&record.id)
                && day.is_none_or(|day| {
                    chrono::DateTime::parse_from_rfc3339(&record.organized_at)
                        .is_ok_and(|date| date.with_timezone(&chrono::Local).date_naive() == day)
                })
                && (needle.is_empty()
                    || matches(&record.title)
                    || matches(&record.destination)
                    || record.source.as_deref().is_some_and(matches))
        });
        records.sort_by(|a, b| {
            b.organized_at
                .cmp(&a.organized_at)
                .then_with(|| a.id.cmp(&b.id))
        });
        let total = records.len() as u32;
        let pages = records.len().div_ceil(page_size).max(1) as u32;
        let page = if clamp_page { page.min(pages) } else { page };
        let items = records
            .into_iter()
            .skip((page as usize - 1).saturating_mul(page_size))
            .take(page_size)
            .collect();
        Ok(OrganizationHistory {
            items,
            page,
            pages,
            total,
        })
    }
}
