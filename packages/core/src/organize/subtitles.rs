//! Local subtitle discovery and unambiguous ownership. No content/language guessing.
use super::exclusions::ignored_name;
use super::*;
use crate::recognize::{normalized_title, words::Words};
use std::collections::{HashMap, HashSet};

pub(super) const MAX_BYTES: u64 = 256 * 1024 * 1024;
pub(crate) fn supported(path: &Path) -> bool {
    path.extension()
        .and_then(|v| v.to_str())
        .is_some_and(|ext| {
            [
                "srt", "ass", "ssa", "sup", "vtt", "sub", "idx", "smi", "sami", "ttml", "dfxp",
            ]
            .contains(&ext.to_ascii_lowercase().as_str())
        })
}
pub(crate) fn audio_track(path: &Path) -> bool {
    path.extension()
        .and_then(|value| value.to_str())
        .is_some_and(|extension| {
            matches!(
                extension.to_ascii_lowercase().as_str(),
                "aac"
                    | "ac3"
                    | "adts"
                    | "alac"
                    | "dts"
                    | "eac3"
                    | "ec3"
                    | "flac"
                    | "m4a"
                    | "mka"
                    | "mp2"
                    | "mp3"
                    | "ogg"
                    | "opus"
                    | "thd"
                    | "truehd"
                    | "wav"
                    | "wma"
            )
        })
}
fn stem(path: &Path) -> &str {
    path.file_stem()
        .and_then(|v| v.to_str())
        .unwrap_or_default()
}
pub(crate) fn subtitle_folder(path: &Path) -> bool {
    path.file_name()
        .and_then(|v| v.to_str())
        .is_some_and(|v| ["subs", "subtitles"].contains(&v.to_ascii_lowercase().as_str()))
}
fn limit() -> AppError {
    AppError::new("organization_limit", "Organization exceeds 10,000 files, 100,000 directory entries, 20 levels or one million subtitle comparisons.")
}

#[derive(Default)]
pub(super) struct Inventory {
    videos: Vec<PathBuf>,
    companions: Vec<PathBuf>,
    pub discs: Vec<super::bluray::Disc>,
    visited: usize,
}
impl Inventory {
    pub(super) fn disc_files(root: &Path) -> Result<Vec<PathBuf>> {
        let mut inventory = Self::default();
        if inventory.add_disc(root, 0)? {
            return Ok(inventory.discs.remove(0).files);
        }
        Err(AppError::new("no_media", "No Blu-ray streams were found."))
    }

    pub(super) fn collect(source: &Path, expand_bluray_stream: bool) -> Result<Self> {
        let mut inventory = Self::default();
        let metadata = fs::symlink_metadata(source)?;
        if crate::library::is_link(&metadata) {
            return Ok(inventory);
        }
        if metadata.is_file() {
            if source.file_name().is_some_and(ignored_name) {
                return Ok(inventory);
            }
            if expand_bluray_stream && crate::library::supported(source) {
                if let Some(disc) = super::bluray::stream_root(source) {
                    for path in source.ancestors().skip(1) {
                        if (path != disc && path.file_name().is_some_and(ignored_name))
                            || crate::library::is_link(&fs::symlink_metadata(path)?)
                        {
                            return Ok(inventory);
                        }
                        if path == disc {
                            break;
                        }
                    }
                    inventory.add_disc(disc, 0)?;
                    return Ok(inventory);
                }
            }
            // Sibling videos are ownership context only; selected() retains the requested file.
            if let Some(parent) = source.parent() {
                for entry in fs::read_dir(parent)? {
                    let path = entry?.path();
                    inventory.visited += 1;
                    if inventory.visited > 100_000 {
                        return Err(limit());
                    }
                    if path.file_name().is_some_and(ignored_name) {
                        continue;
                    }
                    let meta = fs::symlink_metadata(&path)?;
                    if crate::library::is_link(&meta) {
                        continue;
                    }
                    if meta.is_file() {
                        inventory.file(&path)?;
                    } else if meta.is_dir() && subtitle_folder(&path) {
                        inventory.walk(&path, 1)?;
                    }
                }
            }
        } else {
            inventory.walk(source, 0)?;
        }
        inventory.videos.sort();
        inventory.companions.sort();
        inventory
            .discs
            .sort_by(|left, right| left.root.cmp(&right.root));
        Ok(inventory)
    }
    fn file(&mut self, path: &Path) -> Result<()> {
        if crate::library::supported(path) {
            self.videos.push(path.to_path_buf());
        } else if supported(path) || audio_track(path) {
            self.companions.push(path.to_path_buf());
        }
        if self.videos.len() + self.companions.len() > 10000 {
            return Err(limit());
        }
        Ok(())
    }
    fn walk(&mut self, path: &Path, depth: usize) -> Result<()> {
        self.visited += 1;
        if depth > 20 || self.visited > 100_000 {
            return Err(limit());
        }
        if depth != 0 && path.file_name().is_some_and(ignored_name) {
            return Ok(());
        }
        let meta = fs::symlink_metadata(path)?;
        if crate::library::is_link(&meta) {
            return Ok(());
        }
        if meta.is_file() {
            self.file(path)?;
        } else if meta.is_dir() {
            if super::bluray::has_marker(path)? && self.add_disc(path, depth)? {
                return Ok(());
            }
            for entry in fs::read_dir(path)? {
                self.walk(&entry?.path(), depth + 1)?;
            }
        }
        Ok(())
    }

    fn add_disc(&mut self, root: &Path, depth: usize) -> Result<bool> {
        let mut pending = vec![(root.to_path_buf(), depth)];
        let mut files = Vec::new();
        let mut videos = Vec::new();
        while let Some((path, depth)) = pending.pop() {
            self.visited += 1;
            if depth > 20 || self.visited > 100_000 || files.len() > 10_000 {
                return Err(limit());
            }
            if path != root && path.file_name().is_some_and(ignored_name) {
                continue;
            }
            let metadata = fs::symlink_metadata(&path)?;
            if crate::library::is_link(&metadata) {
                continue;
            }
            if metadata.is_dir() {
                for child in fs::read_dir(path)? {
                    pending.push((child?.path(), depth + 1));
                    if pending.len() + self.visited > 100_000 {
                        return Err(limit());
                    }
                }
            } else if metadata.is_file() {
                if super::bluray::stream_root(&path) == Some(root)
                    && crate::library::supported(&path)
                {
                    videos.push((metadata.len(), path.clone()));
                }
                files.push(path);
            }
        }
        if let Some((_, video)) = videos.into_iter().max() {
            files.sort();
            files.sort_by_key(|path| path == &video);
            self.discs.push(super::bluray::Disc {
                root: root.to_path_buf(),
                video,
                files,
            });
            return Ok(true);
        }
        Ok(false)
    }
    pub(super) fn restrict_torrent_files(
        &mut self,
        torrent_files: Option<&HashMap<String, bool>>,
    ) -> Result<()> {
        let Some(files) = torrent_files else {
            return Ok(());
        };
        let wanted = |path: &Path| files.get(&crate::library::path_key(path)).copied();
        self.companions.retain(|file| wanted(file) != Some(false));
        for disc in &mut self.discs {
            if !disc.files.iter().any(|file| {
                super::bluray::stream_root(file) == Some(disc.root.as_path())
                    && crate::library::supported(file)
                    && wanted(file) == Some(true)
            }) {
                continue;
            }
            if wanted(&disc.video) != Some(true)
                || disc.files.iter().any(|file| wanted(file) == Some(false))
            {
                return Err(AppError::new(
                    "incomplete",
                    "Select the complete Blu-ray disc before organizing.",
                ));
            }
            disc.files.retain(|file| wanted(file) == Some(true));
        }
        self.discs.retain(|disc| wanted(&disc.video) == Some(true));
        Ok(())
    }
    pub(super) fn selected(
        &self,
        source: &Path,
        torrent_files: Option<&HashMap<String, bool>>,
    ) -> Vec<PathBuf> {
        self.videos
            .iter()
            .filter(|v| source.is_dir() || v.as_path() == source)
            .filter(|v| {
                torrent_files
                    .is_none_or(|files| files.get(&crate::library::path_key(v)) == Some(&true))
            })
            .cloned()
            .collect()
    }
    pub(super) fn append_companions(
        &self,
        source: &Path,
        library: &Path,
        plan: &mut OrganizationPlan,
        destinations: &mut HashSet<String>,
        words: &Words,
        options: &super::PreviewOptions<'_>,
    ) -> Result<()> {
        let subtitle_language = options.subtitle_language;
        let exclusions = options.exclusions;
        let selected = plan
            .entries
            .iter()
            .map(|e| (PathBuf::from(&e.source), e.destination.clone()))
            .collect::<HashMap<_, _>>();
        let mut by_parent: HashMap<PathBuf, Vec<usize>> = HashMap::new();
        let recognition = self
            .videos
            .iter()
            .map(|v| words.recognize(stem(v)))
            .collect::<Result<Vec<_>>>()?;
        for (index, video) in self.videos.iter().enumerate() {
            if let Some(parent) = video.parent() {
                by_parent
                    .entry(parent.to_path_buf())
                    .or_default()
                    .push(index);
            }
        }
        let mut comparisons = 0;
        let mut companions = Vec::new();
        for file in &self.companions {
            if !super::exclusions::blocked(exclusions, &file.to_string_lossy())? {
                companions.push(file);
            }
        }
        let by_name = companions
            .iter()
            .copied()
            .map(|p| (p.to_string_lossy().to_lowercase(), p))
            .collect::<HashMap<_, _>>();
        for subtitle in companions {
            let audio = audio_track(subtitle);
            let (body, tags) = tagged_stem(stem(subtitle));
            let subtitle_recognition = if audio {
                None
            } else {
                Some(words.recognize(body)?)
            };
            let mut candidates = Vec::new();
            for parent in subtitle.ancestors().skip(1).take(if audio { 1 } else { 4 }) {
                for &index in by_parent.get(parent).into_iter().flatten() {
                    comparisons += 1;
                    if comparisons > 1_000_000 {
                        return Err(limit());
                    }
                    let video = &self.videos[index];
                    let candidate = if let Some(subtitle_recognition) = &subtitle_recognition {
                        associate(
                            subtitle,
                            video,
                            &recognition[index],
                            subtitle_recognition,
                            &tags,
                        )
                    } else {
                        stem_suffix(stem(subtitle), stem(video))
                            .map(|suffix| (stem(video).len(), String::from(suffix)))
                    };
                    if let Some((score, suffix)) = candidate {
                        candidates.push((score, index, suffix));
                    }
                }
            }
            candidates.sort_by_key(|(score, index, _)| (std::cmp::Reverse(*score), *index));
            let relevant = source.is_dir()
                || candidates
                    .iter()
                    .any(|(_, index, _)| selected.contains_key(&self.videos[*index]))
                || (subtitle.parent() == source.parent()
                    && stem(subtitle)
                        .to_lowercase()
                        .starts_with(&stem(source).to_lowercase()));
            if !relevant {
                continue;
            }
            let Some((score, index, suffix)) = candidates.first() else {
                if !audio {
                    skipped(plan, subtitle, SubtitleSkipReason::Unmatched);
                }
                continue;
            };
            if candidates.get(1).is_some_and(|next| next.0 == *score) {
                if !audio {
                    skipped(plan, subtitle, SubtitleSkipReason::Ambiguous);
                }
                continue;
            }
            let video = &self.videos[*index];
            let Some(video_destination) = selected.get(video) else {
                continue;
            };
            let size = fs::metadata(subtitle)?.len();
            if !audio {
                if size > MAX_BYTES {
                    skipped(plan, subtitle, SubtitleSkipReason::TooLarge);
                    continue;
                }
                if !pair_present(subtitle, &by_name)? {
                    skipped(plan, subtitle, SubtitleSkipReason::MissingPair);
                    continue;
                }
            }
            let ext = subtitle
                .extension()
                .and_then(|v| v.to_str())
                .unwrap_or_default()
                .to_ascii_lowercase();
            let video_destination = Path::new(video_destination);
            let filename = if audio {
                audio_track_name(video_destination, suffix, &ext)
            } else {
                destination_name(stem(video_destination), suffix, &ext, subtitle_language)
            };
            let destination = video_destination.with_file_name(filename);
            let relative = destination
                .strip_prefix(library)
                .ok()
                .and_then(|p| p.to_str())
                .map(|p| p.replace('\\', "/"));
            if relative.is_none_or(|p| crate::naming::checked_path(p, &format!(".{ext}")).is_err())
            {
                if !audio {
                    skipped(plan, subtitle, SubtitleSkipReason::UnsafeName);
                }
                continue;
            }
            let collision = fs::symlink_metadata(&destination).is_ok()
                || !destinations.insert(destination.to_string_lossy().to_lowercase());
            plan.entries.push(OrganizationEntry {
                kind: if audio {
                    OrganizationFileKind::AudioTrack
                } else {
                    OrganizationFileKind::Subtitle
                },
                video_source: Some(video.to_string_lossy().into_owned()),
                source: subtitle.to_string_lossy().into_owned(),
                destination: destination.to_string_lossy().into_owned(),
                size: size as f64,
                collision,
            });
        }
        Ok(())
    }
}

fn skipped(plan: &mut OrganizationPlan, path: &Path, reason: SubtitleSkipReason) {
    let filename = path.to_string_lossy().into_owned();
    plan.warnings
        .push(format!("Subtitle left at source ({reason:?}): {filename}"));
    plan.localized_warnings
        .push(LocalizedMessage::SubtitleSkipped { filename, reason });
}

pub(crate) fn tag(value: &str) -> Option<&'static str> {
    match value.to_lowercase().replace('_', "-").as_str() {
        "chs" | "sc" | "hans" | "cn" | "sg" | "zh-cn" | "zh-sg" | "zh-hans" | "简" | "简体"
        | "简中" | "简体中文" => Some("zh-Hans"),
        "cht" | "tc" | "hant" | "tw" | "hk" | "zh-tw" | "zh-hk" | "zh-hant" | "繁" | "繁体"
        | "繁中" | "繁體" | "繁體中文" | "繁体中文" => Some("zh-Hant"),
        "zh" | "chi" | "zho" | "chinese" | "中文" => Some("zh"),
        "en" | "eng" | "english" => Some("en"),
        "ja" | "jap" | "jpn" | "japanese" | "日语" | "日語" | "日本語" => Some("ja"),
        "ko" | "kor" | "korean" => Some("ko"),
        "fr" | "fra" | "fre" | "french" => Some("fr"),
        "de" | "deu" | "ger" | "german" => Some("de"),
        "es" | "spa" | "spanish" => Some("es"),
        "pt" | "por" => Some("pt"),
        "it" | "ita" => Some("it"),
        "ru" | "rus" => Some("ru"),
        "default" => Some("default"),
        "forced" => Some("forced"),
        "sdh" => Some("sdh"),
        "cc" => Some("cc"),
        "hi" => Some("hi"),
        _ => None,
    }
}
fn tokens(value: &str) -> Vec<&str> {
    value
        .split(|c: char| c.is_whitespace() || ".[]()_&".contains(c))
        .filter(|v| !v.is_empty())
        .collect()
}
fn suffix(value: &str) -> String {
    let mut values = Vec::new();
    for token in tokens(value) {
        let normalized = tag(token).unwrap_or(token);
        if !values.contains(&normalized) {
            values.push(normalized);
        }
    }
    if values.contains(&"zh-Hans") || values.contains(&"zh-Hant") {
        values.retain(|v| *v != "zh");
    }
    if values.is_empty() {
        String::new()
    } else {
        format!(".{}", values.join("."))
    }
}
fn tagged_stem(value: &str) -> (&str, String) {
    let mut end = value.len();
    while end > 0 {
        let trimmed =
            value[..end].trim_end_matches(|c: char| c.is_whitespace() || ".[]()_".contains(c));
        let start = trimmed
            .char_indices()
            .rev()
            .find(|(_, c)| c.is_whitespace() || ".[]()_".contains(*c))
            .map_or(0, |(p, c)| p + c.len_utf8());
        if tag(&trimmed[start..]).is_none() {
            break;
        }
        end = start;
    }
    let body = value[..end].trim_end_matches(|c: char| c.is_whitespace() || ".[]()_".contains(c));
    (body, suffix(&value[body.len()..]))
}

pub(crate) fn subtitle_video_stems(name: &str) -> (&str, &str) {
    let subtitle_stem = stem(Path::new(name));
    (subtitle_stem, tagged_stem(subtitle_stem).0)
}

fn associate(
    path: &Path,
    video: &Path,
    recognized: &ReleaseRecognition,
    subtitle_recognition: &ReleaseRecognition,
    subtitle_tags: &str,
) -> Option<(usize, String)> {
    let (named_folder, folder_tag) = subtitle_location(path, video)?;
    let with_folder = |tags: &str| suffix(&format!("{tags}.{folder_tag}"));
    let name = stem(path);
    let video_stem = stem(video);
    if let Some(rest) = stem_suffix(name, video_stem) {
        return Some((300 + video_stem.len(), with_folder(rest)));
    }
    if language_only(name) && path.parent() != video.parent() {
        return Some((if named_folder { 1000 } else { 100 }, with_folder(name)));
    }
    let other = subtitle_recognition;
    if !other.title.is_empty()
        && normalized_title(&other.title) == normalized_title(&recognized.title)
        && (other.year.is_none() || recognized.year.is_none() || other.year == recognized.year)
        && other.season == recognized.season
        && other.episodes == recognized.episodes
    {
        return Some((200, with_folder(subtitle_tags)));
    }
    None
}

fn language_only(name: &str) -> bool {
    let parts = tokens(name);
    !parts.is_empty() && parts.iter().all(|part| tag(part).is_some())
}

fn subtitle_location<'a>(path: &'a Path, video: &Path) -> Option<(bool, &'a str)> {
    let parent = video.parent()?;
    let sub_parent = path.parent()?;
    if parent == sub_parent {
        return Some((false, ""));
    }
    let mut parts = sub_parent.strip_prefix(parent).ok()?.components();
    if !subtitle_folder(Path::new(parts.next()?.as_os_str())) {
        return None;
    }
    let Some(folder) = parts.next() else {
        return Some((false, ""));
    };
    if parts.next().is_some() {
        return None;
    }
    let folder = folder.as_os_str().to_str()?;
    if folder.to_lowercase() == stem(video).to_lowercase() {
        Some((true, ""))
    } else {
        tag(folder).map(|_| (false, folder))
    }
}

fn stem_suffix<'a>(subtitle: &'a str, video: &str) -> Option<&'a str> {
    let prefix = subtitle.get(..video.len())?;
    let suffix = &subtitle[video.len()..];
    (prefix.to_lowercase() == video.to_lowercase()
        && (suffix.is_empty()
            || suffix.starts_with(|c: char| c.is_whitespace() || ".[(_".contains(c))))
    .then_some(suffix)
}

fn destination_name(video: &str, suffix: &str, extension: &str, language: &str) -> String {
    let mut tags = suffix.split('.').filter(|tag| !tag.is_empty());
    let mark_default = tag(language)
        .filter(|tag| !matches!(*tag, "default" | "forced" | "sdh" | "cc" | "hi"))
        .is_some_and(|language| {
            tags.clone()
                .any(|tag| tag == language || (language == "zh" && tag.starts_with("zh-")))
                && !tags.any(|tag| tag == "default" || tag == "forced")
        });
    let default = if mark_default { ".default" } else { "" };
    format!("{video}{default}{suffix}.{extension}")
}

pub(crate) fn workflow_sidecar_name(
    subtitle: &Path,
    video: &Path,
    destination: &str,
    language: &str,
) -> Option<String> {
    let (_, tags, extension) = workflow_sidecar_suffix(subtitle, video)?;
    let destination = Path::new(destination);
    let name = if audio_track(subtitle) {
        audio_track_name(destination, &tags, &extension)
    } else {
        destination_name(stem(destination), &tags, &extension, language)
    };
    crate::naming::checked_path(name, &format!(".{extension}")).ok()
}

fn audio_track_name(video: &Path, suffix: &str, extension: &str) -> String {
    format!("{}{suffix}.{extension}", stem(video))
}

pub(crate) fn downloaded_sidecar_name(
    video: &Path,
    subtitle: &str,
    language: &str,
    default_language: &str,
) -> Result<String> {
    let extension = crate::subtitles::subtitle_extension(subtitle)
        .ok_or_else(|| AppError::new("subtitle_response", "Choose a supported subtitle file."))?
        .to_ascii_lowercase();
    let (_, tags) = tagged_stem(stem(Path::new(subtitle)));
    let tags = if language.is_empty() {
        tags
    } else {
        let flags = tags
            .split('.')
            .filter(|tag| matches!(*tag, "default" | "forced" | "sdh" | "cc" | "hi"));
        suffix(
            &std::iter::once(language)
                .chain(flags)
                .collect::<Vec<_>>()
                .join("."),
        )
    };
    let name = destination_name(stem(video), &tags, &extension, default_language);
    crate::naming::checked_path(name, &format!(".{extension}"))
}

pub(crate) fn workflow_sidecar_suffix(
    subtitle: &Path,
    video: &Path,
) -> Option<(usize, String, String)> {
    let extension = subtitle.extension()?.to_str()?.to_ascii_lowercase();
    let video_stem = stem(video);
    let name = stem(subtitle);
    let prefix = stem_suffix(name, video_stem);
    if audio_track(subtitle) && subtitle.parent() == video.parent() {
        return Some((300 + video_stem.len(), prefix?.into(), extension));
    }
    // VobSub pairs require inspection of the payload before publication.
    if !supported(subtitle) || matches!(extension.as_str(), "idx" | "sub") {
        return None;
    }
    let (named_folder, folder_tag) = subtitle_location(subtitle, video)?;
    let (score, tags) = if let Some(prefix) = prefix {
        (300 + video_stem.len(), prefix)
    } else if subtitle.parent() != video.parent() && language_only(name) {
        (if named_folder { 1000 } else { 100 }, name)
    } else {
        return None;
    };
    Some((score, suffix(&format!("{tags}.{folder_tag}")), extension))
}

fn pair_present(path: &Path, subtitles: &HashMap<String, &PathBuf>) -> Result<bool> {
    let ext = path
        .extension()
        .and_then(|v| v.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let required = if ext == "idx" {
        Some("sub")
    } else if ext == "sub" {
        let mut prefix = [0; 4];
        let n = fs::File::open(path)?.read(&mut prefix)?;
        (n == 4 && prefix == [0, 0, 1, 0xba]).then_some("idx")
    } else {
        None
    };
    match required {
        None => Ok(true),
        Some(required) => {
            let key = path
                .with_extension(required)
                .to_string_lossy()
                .to_lowercase();
            Ok(subtitles
                .get(&key)
                .is_some_and(|other| fs::metadata(other).is_ok_and(|meta| meta.len() <= MAX_BYTES)))
        }
    }
}
