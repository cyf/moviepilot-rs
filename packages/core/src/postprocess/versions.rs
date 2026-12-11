use crate::{
    db::VideoOrganizationRecord,
    library::{checked_file, path_key},
    models::{LibraryItem, PostprocessOlderVersion, PostprocessState, PostprocessTask},
    organize::download_history::matches_media,
    recognize::{movie_cut, quality_score},
    storage_browser::{filesystem::signature, StorageListRequest},
    Engine, Result,
};
use std::{collections::HashMap, path::Path};

impl Engine {
    pub(super) fn postprocess_older_versions(
        &self,
        task: &PostprocessTask,
    ) -> Result<Vec<PostprocessOlderVersion>> {
        if task.state != PostprocessState::Completed || task.scrapes.is_empty() {
            return Ok(Vec::new());
        }
        let Ok((root, directory)) = self.storage_root("library", None) else {
            return Ok(Vec::new());
        };
        let mut replacements = HashMap::<_, Vec<(LibraryItem, Option<&str>)>>::new();
        for entry in &task.scrapes {
            let Some(item) = self.db.get::<LibraryItem>("library", &entry.item_id)? else {
                continue;
            };
            let Some(parent) = Path::new(&item.path).parent() else {
                continue;
            };
            let Some((revision, cut)) = self.published_version(&item)? else {
                continue;
            };
            if checked_file(&directory, Path::new(&item.path))
                .and_then(|path| signature(&path))
                .is_ok_and(|current| current == revision)
            {
                replacements
                    .entry(path_key(parent))
                    .or_default()
                    .push((item, cut));
            }
        }
        if replacements.is_empty() {
            return Ok(Vec::new());
        }

        let mut versions = Vec::new();
        for item in self.db.list::<LibraryItem>("library")? {
            let path = Path::new(&item.path);
            let Some(siblings) = path
                .parent()
                .and_then(|path| replacements.get(&path_key(path)))
            else {
                continue;
            };
            if siblings
                .iter()
                .any(|(new, _)| path_key(Path::new(&new.path)) == path_key(path))
            {
                continue;
            }
            let Some((revision, cut)) = self.published_version(&item)? else {
                continue;
            };
            let Some((new, _)) = siblings
                .iter()
                .find(|(new, new_cut)| *new_cut == cut && supersedes(new, &item))
            else {
                continue;
            };
            let Ok(physical) = checked_file(&directory, path) else {
                continue;
            };
            let Ok(relative) = physical.strip_prefix(&directory) else {
                continue;
            };
            let Ok(deletion) = self.preview_local_storage_delete(
                StorageListRequest {
                    root_id: root.id.clone(),
                    path: relative.to_string_lossy().replace('\\', "/"),
                    show_hidden: true,
                },
                Some(&revision),
            ) else {
                continue;
            };
            if deletion.root_revision == root.revision {
                versions.push(PostprocessOlderVersion {
                    path: item.path,
                    replacement: new.path.clone(),
                    deletion,
                });
            }
        }
        versions.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(versions)
    }

    fn published_version(
        &self,
        item: &LibraryItem,
    ) -> Result<Option<(String, Option<&'static str>)>> {
        let Some(revision) = self
            .db
            .organized_download_file(&item.path)?
            .filter(|receipt| receipt.library_item_id.as_deref() == Some(item.id.as_str()))
            .and_then(|receipt| receipt.destination_revision)
        else {
            return Ok(None);
        };
        if item.media.kind != "movie" {
            return Ok(Some((revision, None)));
        }
        let Some(source) = self
            .db
            .get::<VideoOrganizationRecord>("video_organization_history", &item.id)?
            .and_then(|record| record.source)
        else {
            return Ok(None);
        };
        let cut = movie_cut(crate::organize::recognition_name(Path::new(&source)));
        let published_cut = movie_cut(crate::organize::recognition_name(Path::new(&item.path)));
        if cut
            .zip(published_cut)
            .is_some_and(|(source, published)| source != published)
        {
            return Ok(None);
        }
        Ok(Some((revision, cut.or(published_cut))))
    }
}

fn supersedes(new: &LibraryItem, old: &LibraryItem) -> bool {
    let (Some(new_release), Some(old_release)) = (&new.recognition, &old.recognition) else {
        return false;
    };
    if !matches_media(old, &old.path, &new.media)
        || new_release.part != old_release.part
        || quality_score(new_release) <= quality_score(old_release)
    {
        return false;
    }
    match new.media.kind.as_str() {
        "movie" => {
            new_release.season.is_none()
                && old_release.season.is_none()
                && new_release.episodes.is_empty()
                && old_release.episodes.is_empty()
        }
        "tv" => {
            new_release.season.is_some()
                && new_release.season == old_release.season
                && !new_release.episodes.is_empty()
                && new_release.episodes == old_release.episodes
        }
        _ => false,
    }
}
