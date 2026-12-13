use super::connections::error;
use crate::{
    downloads::directory,
    models::{Media, MetadataProviderKind, PathMapping, ServerLibrary, ServerMedia},
    service::lock,
    Engine, Result,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
};

pub(crate) struct RefreshFiles<'a> {
    pub media: Option<&'a Media>,
    pub paths: Vec<String>,
    pub sidecars_updated: bool,
}

#[cfg(test)]
#[path = "../../tests/unit/media_server/refresh.rs"]
mod tests;

struct MediaPath {
    windows: bool,
    prefix: &'static str,
    parts: Vec<String>,
}

impl MediaPath {
    fn parse(path: &str) -> Option<Self> {
        let normalized;
        let path = if let Some(path) = path.strip_prefix(r"\\?\UNC\") {
            normalized = format!("\\\\{path}");
            &normalized
        } else {
            path.strip_prefix(r"\\?\").unwrap_or(path)
        };
        directory::validate(Some(path)).ok()?;
        let unc = path
            .strip_prefix("\\\\")
            .or_else(|| path.strip_prefix("//"));
        let (windows, prefix, path) = if let Some(path) = unc {
            (true, "//", path)
        } else if let Some(path) = path.strip_prefix('/') {
            (false, "/", path)
        } else {
            (true, "", path)
        };
        let parts: Vec<_> = path
            .split(|ch| ch == '/' || (windows && ch == '\\'))
            .filter(|part| !part.is_empty())
            .map(str::to_owned)
            .collect();
        Some(Self {
            windows,
            prefix,
            parts,
        })
    }

    fn contains(&self, path: &Self) -> bool {
        self.prefix == path.prefix
            && self.windows == path.windows
            && self.parts.len() <= path.parts.len()
            && self.parts.iter().zip(&path.parts).all(|(root, part)| {
                if self.windows {
                    root.eq_ignore_ascii_case(part)
                } else {
                    root == part
                }
            })
    }

    fn directory(&self) -> String {
        let path = format!("{}{}", self.prefix, self.parts.join("/"));
        if self.prefix.is_empty() && self.parts.len() == 1 {
            format!("{path}/")
        } else {
            path
        }
    }
}

fn variants(value: &str) -> Vec<MediaPath> {
    let mut paths: Vec<MediaPath> = MediaPath::parse(value).into_iter().collect();
    if let Ok(canonical) = fs::canonicalize(value) {
        let text = canonical.to_string_lossy();
        if text != value {
            if let Some(path) = MediaPath::parse(&text) {
                if !paths.iter().any(|known| {
                    known.windows == path.windows
                        && known.prefix == path.prefix
                        && known.parts == path.parts
                }) {
                    paths.push(path);
                }
            }
        }
    }
    paths
}

pub(crate) fn path_in_library(file: &str, roots: &[String]) -> bool {
    variants(file).iter().any(|file| {
        roots
            .iter()
            .flat_map(|root| variants(root))
            .any(|root| root.contains(file))
    })
}

pub(crate) fn validate_scan_paths(mappings: &[PathMapping]) -> Result<()> {
    if mappings.len() > 32 {
        return Err(error("server_validation"));
    }
    let mut roots: Vec<MediaPath> = Vec::new();
    for mapping in mappings {
        let local = MediaPath::parse(&mapping.local).ok_or_else(|| error("server_validation"))?;
        if MediaPath::parse(&mapping.remote).is_none()
            || roots
                .iter()
                .any(|root| root.parts.len() == local.parts.len() && root.contains(&local))
        {
            return Err(error("server_validation"));
        }
        roots.push(local);
    }
    Ok(())
}

fn translated_paths(files: &[String], mappings: &[PathMapping]) -> Vec<String> {
    let roots: Vec<_> = mappings
        .iter()
        .filter_map(|mapping| {
            Some((
                MediaPath::parse(&mapping.local)?,
                MediaPath::parse(&mapping.remote)?,
            ))
        })
        .collect();
    files
        .iter()
        .map(|original| {
            let Some(file) = MediaPath::parse(original) else {
                return original.clone();
            };
            let Some((local, remote)) = roots
                .iter()
                .filter(|(local, _)| local.contains(&file))
                .max_by_key(|(local, _)| local.parts.len())
            else {
                return original.clone();
            };
            let mut parts = remote.parts.clone();
            let suffix = &file.parts[local.parts.len()..];
            if remote.windows && suffix.iter().any(|part| part.contains(['\\', ':'])) {
                return String::new();
            }
            parts.extend_from_slice(suffix);
            MediaPath {
                windows: remote.windows,
                prefix: remote.prefix,
                parts,
            }
            .directory()
        })
        .collect()
}

fn scans<'a>(
    libraries: &'a [ServerLibrary],
    files: &[String],
    directories: bool,
) -> Option<BTreeSet<(&'a str, Option<String>)>> {
    let roots: Vec<_> = libraries
        .iter()
        .flat_map(|library| {
            library.locations.iter().flat_map(move |location| {
                variants(location)
                    .into_iter()
                    .map(move |root| (library.id.as_str(), root))
            })
        })
        .collect();
    let mut scans = BTreeSet::new();
    for file in files {
        let mut original = MediaPath::parse(file)?;
        original.parts.pop()?;
        let parents: Vec<_> = variants(file)
            .into_iter()
            .filter_map(|mut parent| {
                parent.parts.pop()?;
                Some(parent)
            })
            .collect();
        let mut candidates = roots
            .iter()
            .filter(|(_, root)| parents.iter().any(|parent| root.contains(parent)));
        let (library, root) = candidates
            .clone()
            .max_by_key(|(_, root)| root.parts.len())?;
        if candidates
            .any(|(other, candidate)| other != library && candidate.parts.len() == root.parts.len())
        {
            return None;
        }
        let parent = parents.iter().find(|parent| root.contains(parent))?;
        scans.insert((*library, directories.then(|| parent.directory())));
    }
    Some(scans)
}

impl Engine {
    pub(crate) async fn refresh_server_for_paths(
        &self,
        id: &str,
        groups: &[RefreshFiles<'_>],
    ) -> Result<()> {
        let connection = {
            let _gate = lock(&self.server_config_gate)?;
            self.media_server_connection_on(Some(id))?
        };
        let plex = connection.kind == "plex";
        let scan_directories = plex || connection.kind == "kodi";
        let vyo = connection.kind == "vyo";
        let ugreen = connection.kind == "ugreen_internal";
        let trime = connection.kind == "trimemedia";
        let zspace = connection.kind == "zspace";
        let scans_each_library = plex || vyo || ugreen;
        if groups.iter().all(|group| group.paths.is_empty())
            || !matches!(
                connection.kind.as_str(),
                "jellyfin"
                    | "emby"
                    | "plex"
                    | "kodi"
                    | "vyo"
                    | "trimemedia"
                    | "ugreen_internal"
                    | "zspace"
            )
        {
            return connection.provider.refresh().await;
        }
        let libraries = connection.provider.libraries_for_refresh().await;
        let check_connection = || {
            let _gate = lock(&self.server_config_gate)?;
            let current = self.media_server_connection_on(Some(id))?;
            if current.key != connection.key || current.scan_paths != connection.scan_paths {
                return Err(error("server_changed"));
            }
            Ok(())
        };
        check_connection()?;
        let libraries = match libraries {
            Ok(libraries) if vyo && libraries.is_empty() => {
                return Err(crate::providers::media_servers::invalid());
            }
            Ok(libraries) => libraries,
            Err(_) if zspace => Vec::new(),
            // Some API keys can start a root scan but cannot list virtual folders.
            Err(_) if !scans_each_library => return connection.provider.refresh().await,
            Err(error) => return Err(error),
        };
        let mut targets = BTreeSet::new();
        let mut series_targets = BTreeSet::new();
        let mut candidates = BTreeMap::new();
        let mut all_libraries = false;
        for group in groups.iter().filter(|group| !group.paths.is_empty()) {
            let files = translated_paths(&group.paths, &connection.scan_paths);
            let group_targets = scans(&libraries, &files, scan_directories);
            let media = group.media.filter(|media| {
                !media.title.is_empty()
                    && (media.kind == "tv" || media.kind == "movie" && !group.sidecars_updated)
            });
            let library = group_targets
                .as_ref()
                .filter(|targets| targets.len() == 1)
                .and_then(|targets| targets.first())
                .and_then(|(id, _)| libraries.iter().find(|library| library.id == *id));
            if let Some(media) = media.filter(|media| {
                zspace
                    || connection.kind == "emby"
                        && library.is_some_and(|library| {
                            library.kind == "mixed" || library.kind == media.kind
                        })
            }) {
                let search_library = if zspace { None } else { library };
                let key = (
                    search_library.map(|library| library.id.as_str()),
                    media.kind.as_str(),
                    media.title.as_str(),
                );
                if let std::collections::btree_map::Entry::Vacant(entry) = candidates.entry(key) {
                    let rows = connection
                        .provider
                        .items_for_refresh(search_library, media)
                        .await
                        .unwrap_or_default();
                    check_connection()?;
                    entry.insert(rows);
                }
                if let Some(item) = matching_item(&candidates[&key], media, &files, zspace) {
                    if media.kind == "tv" {
                        series_targets
                            .insert((library.map(|library| library.id.as_str()), item.to_owned()));
                    }
                    continue;
                }
            }
            let Some(group_targets) = group_targets else {
                if !scans_each_library {
                    return connection.provider.refresh().await;
                }
                all_libraries = true;
                targets = libraries
                    .iter()
                    .map(|library| (library.id.as_str(), None))
                    .collect();
                break;
            };
            targets.extend(group_targets);
        }
        let covered: BTreeSet<_> = targets.iter().map(|(library, _)| *library).collect();
        let series: BTreeSet<_> = series_targets
            .into_iter()
            .filter(|(library, _)| library.is_none_or(|library| !covered.contains(library)))
            .map(|(_, series)| series)
            .collect();
        targets.extend(series.iter().map(|id| (id.as_str(), None)));
        let mut failure = None;
        for (library, directory) in targets {
            check_connection()?;
            let result = if let Some(directory) = directory {
                connection
                    .provider
                    .refresh_library_directory(library, &directory)
                    .await
            } else {
                connection.provider.refresh_library(library).await
            };
            if let Err(error) = result {
                if !all_libraries
                    && (trime || ugreen)
                    && matches!(error.code.as_str(), "server_response" | "server_route")
                {
                    check_connection()?;
                    return connection.provider.refresh().await;
                }
                failure.get_or_insert(error);
            }
        }
        failure.map_or(Ok(()), Err)
    }
}

fn matching_item<'a>(
    rows: &'a [ServerMedia],
    media: &Media,
    files: &[String],
    allow_pathless_series: bool,
) -> Option<&'a str> {
    let paths: Vec<Vec<MediaPath>> = files.iter().map(|file| variants(file)).collect();
    if paths.iter().any(Vec::is_empty) {
        return None;
    }
    let identities = rows.iter().filter(|row| {
        if row.kind != media.kind {
            return false;
        }
        if row.tmdb_id.is_some() {
            return media.provider == MetadataProviderKind::Tmdb
                && super::inventory_identity_matches(row, media);
        }
        if row.imdb_id.is_some() && media.imdb_id.is_some() {
            super::inventory_identity_matches(row, media)
        } else {
            !media.year.is_empty()
                && row.year == media.year
                && (row.title == media.title || row.title == media.original_title)
        }
    });
    let mut matches = identities.clone().filter(|row| {
        paths.iter().all(|file_variants| {
            row.paths
                .iter()
                .flat_map(|root| variants(root))
                .any(|root| {
                    file_variants.iter().any(|file| {
                        let matching_depth = if media.kind == "tv" {
                            root.parts.len() < file.parts.len()
                        } else {
                            root.parts.len() == file.parts.len()
                        };
                        matching_depth && root.contains(file)
                    })
                })
        })
    });
    if let Some(matched) = matches.next() {
        return matches.next().is_none().then_some(matched.id.as_str());
    }
    if allow_pathless_series && media.kind == "tv" {
        let mut matches = identities;
        let matched = matches.next()?;
        if matched.paths.is_empty() && matches.next().is_none() {
            return Some(&matched.id);
        }
    }
    None
}
