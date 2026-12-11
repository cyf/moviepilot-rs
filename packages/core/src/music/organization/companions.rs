//! Conservative physical companion association. No title-only sibling expansion.
use super::{
    failure, MusicOrganizationEntry, MusicOrganizationKind, MusicOrganizationWarning,
    MusicOrganizationWarningCode,
};
use crate::{library::is_link, music::library::candidate, service::source_signature, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct DirectorySnapshot {
    pub path: String,
    pub members: Vec<String>,
}

pub(super) fn directory(path: &Path) -> Result<DirectorySnapshot> {
    let mut members = Vec::new();
    for (index, item) in fs::read_dir(path)?.enumerate() {
        if index >= 1024 {
            return Err(failure("music_organization_selection"));
        }
        let item = item?;
        let meta = fs::symlink_metadata(item.path())?;
        members.push(format!(
            "{}:{}:{}",
            item.file_name().to_string_lossy(),
            if is_link(&meta) {
                "link"
            } else if meta.is_dir() {
                "dir"
            } else {
                "file"
            },
            if meta.is_file() && !is_link(&meta) {
                source_signature(&item.path())?
            } else {
                String::new()
            }
        ));
    }
    members.sort();
    Ok(DirectorySnapshot {
        path: path.to_string_lossy().into_owned(),
        members,
    })
}

pub(super) fn check(snapshot: &DirectorySnapshot) -> Result<()> {
    if directory(Path::new(&snapshot.path))?.members != snapshot.members {
        return Err(failure("music_organization_changed"));
    }
    Ok(())
}

pub(super) struct Companion {
    pub owner: usize,
    pub source: PathBuf,
    pub relative: String,
    pub kind: MusicOrganizationKind,
}

fn disc_directory(path: &Path) -> bool {
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    ["disc", "cd", "disk"].iter().any(|prefix| {
        name.strip_prefix(prefix)
            .is_some_and(|v| !v.trim().is_empty() && v.trim().bytes().all(|c| c.is_ascii_digit()))
    })
}

pub(super) fn discover(
    entries: &[MusicOrganizationEntry],
    default_naming: bool,
) -> Result<(
    Vec<Companion>,
    Vec<DirectorySnapshot>,
    Vec<MusicOrganizationWarning>,
)> {
    let mut result = Vec::new();
    let mut snapshots = BTreeMap::new();
    let mut warnings = Vec::new();
    let selected: HashSet<_> = entries.iter().map(|e| PathBuf::from(&e.source)).collect();
    let mut warn = |code, path: &Path, message: &str| {
        warnings.push(MusicOrganizationWarning {
            code,
            path: Some(path.to_string_lossy().into_owned()),
            message: message.into(),
        })
    };
    let mut album_groups: BTreeMap<PathBuf, (usize, bool)> = BTreeMap::new();
    for (owner, entry) in entries.iter().enumerate() {
        let audio = Path::new(&entry.source);
        let parent = audio
            .parent()
            .ok_or_else(|| failure("music_organization_changed"))?;
        snapshots
            .entry(parent.to_path_buf())
            .or_insert(directory(parent)?);
        let stem = audio.file_stem().unwrap_or_default().to_string_lossy();
        for suffix in [".lrc", ".txt", ".lyricsfile.yaml"] {
            let expected = format!("{stem}{suffix}");
            let mut matches = Vec::new();
            for item in fs::read_dir(parent)? {
                let item = item?;
                if item
                    .file_name()
                    .to_string_lossy()
                    .eq_ignore_ascii_case(&expected)
                {
                    matches.push(item.path());
                }
            }
            if matches.len() > 1 {
                warn(
                    MusicOrganizationWarningCode::CompanionsSkipped,
                    parent,
                    "Competing lyric basenames were skipped.",
                );
                continue;
            }
            let Some(source) = matches.pop() else {
                continue;
            };
            let meta = fs::symlink_metadata(&source)?;
            if is_link(&meta) {
                warn(
                    MusicOrganizationWarningCode::SkippedLink,
                    &source,
                    "Linked lyrics were skipped.",
                );
                continue;
            }
            if !meta.is_file() || meta.len() > 2 * 1024 * 1024 {
                warn(
                    MusicOrganizationWarningCode::CompanionsSkipped,
                    &source,
                    "Oversized or non-file lyrics were skipped.",
                );
                continue;
            }
            let target = Path::new(&entry.relative_path).with_extension("");
            result.push(Companion {
                owner,
                source,
                relative: format!("{}{suffix}", target.to_string_lossy().replace('\\', "/")),
                kind: MusicOrganizationKind::Lyrics,
            });
        }
        let album = if disc_directory(parent) {
            parent.parent().unwrap_or(parent)
        } else {
            parent
        };
        let (first, mixed) = album_groups
            .entry(album.to_path_buf())
            .or_insert((owner, false));
        *mixed |=
            entries[*first].binding.candidate.release.id != entry.binding.candidate.release.id;
    }
    let mut artworks: BTreeMap<String, Vec<Companion>> = BTreeMap::new();
    for (album, (owner, mixed)) in album_groups {
        snapshots.entry(album.clone()).or_insert(directory(&album)?);
        let mut scope = vec![album.clone()];
        for item in fs::read_dir(&album)? {
            let item = item?;
            let meta = fs::symlink_metadata(item.path())?;
            if meta.is_dir() && !is_link(&meta) && disc_directory(&item.path()) {
                if scope.len() > 100 {
                    return Err(failure("music_organization_selection"));
                }
                snapshots
                    .entry(item.path())
                    .or_insert(directory(&item.path())?);
                scope.push(item.path());
            }
        }
        let mut unambiguous = default_naming && !mixed;
        for directory in &scope {
            for item in fs::read_dir(directory)? {
                let item = item?;
                if candidate(&item.path()) && !selected.contains(&item.path()) {
                    unambiguous = false;
                }
            }
        }
        for item in fs::read_dir(&album)? {
            let item = item?;
            let source = item.path();
            let extension = source
                .extension()
                .unwrap_or_default()
                .to_string_lossy()
                .to_ascii_lowercase();
            if !["jpg", "jpeg", "png", "webp"].contains(&extension.as_str()) {
                continue;
            }
            let stem = source
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .to_ascii_lowercase();
            if !["cover", "folder", "front", "back", "booklet"].contains(&stem.as_str()) {
                warn(
                    MusicOrganizationWarningCode::CompanionsSkipped,
                    &source,
                    "Artwork without an unambiguous album role was skipped.",
                );
                continue;
            }
            let meta = fs::symlink_metadata(&source)?;
            if is_link(&meta) {
                warn(
                    MusicOrganizationWarningCode::SkippedLink,
                    &source,
                    "Linked artwork was skipped.",
                );
                continue;
            }
            if !unambiguous || !meta.is_file() || meta.len() > 20 * 1024 * 1024 {
                warn(MusicOrganizationWarningCode::AmbiguousArtwork, &source, "Artwork is ambiguous for the selected physical edition or naming layout and was skipped.");
                continue;
            }
            let album_path: String = entries[owner]
                .relative_path
                .split('/')
                .take(2)
                .collect::<Vec<_>>()
                .join("/");
            let relative = format!("{album_path}/{}", item.file_name().to_string_lossy());
            artworks
                .entry(relative.to_lowercase())
                .or_default()
                .push(Companion {
                    owner,
                    source,
                    relative,
                    kind: MusicOrganizationKind::Artwork,
                });
        }
    }
    for (_, mut candidates) in artworks {
        if candidates.len() == 1 {
            result.push(candidates.remove(0));
        } else {
            for item in candidates {
                warn(
                    MusicOrganizationWarningCode::AmbiguousArtwork,
                    &item.source,
                    "Competing artwork from separate physical groups was skipped.",
                );
            }
        }
    }
    if snapshots.len() > 200 {
        return Err(failure("music_organization_selection"));
    }
    Ok((result, snapshots.into_values().collect(), warnings))
}
