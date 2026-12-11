//! Reviewed local packages use immutable version directories and one atomic database pointer.
use crate::{
    models::*,
    service::{id, now},
    AppError, Engine, Result,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
};

const MAX_BYTES: u64 = 128 * 1024 * 1024;
const MAX_FILES: usize = 512;
#[derive(Clone, Serialize, Deserialize)]
struct Registration {
    id: String,
    revision: String,
    package: Option<String>,
    sha256: String,
    enabled: bool,
    removed: bool,
}
#[derive(Clone, Serialize, Deserialize)]
struct Prepared {
    preview: PluginInstallPreview,
    previous: Option<String>,
    created_at: String,
}
fn error(code: &str) -> AppError {
    AppError::new(
        code,
        "Review the local plugin package, installation state and declared capability.",
    )
}
fn component(value: &str) -> bool {
    let stem = value
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    !value.is_empty()
        && value.len() <= 255
        && value != "."
        && value != ".."
        && !value.ends_with(['.', ' '])
        && !value
            .chars()
            .any(|c| c.is_control() || "<>:\"/\\|?*".contains(c))
        && ![
            "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7",
            "COM8", "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
        ]
        .contains(&stem.as_str())
}
fn valid_id(value: &str) -> Result<()> {
    if !component(value)
        || value.len() > 64
        || !value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(error("plugin_manifest"));
    }
    Ok(())
}
fn ordinary(path: &Path) -> Result<fs::Metadata> {
    let metadata = fs::symlink_metadata(path)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            return Err(error("plugin_package"));
        }
    }
    if metadata.file_type().is_symlink() || (!metadata.is_dir() && !metadata.is_file()) {
        return Err(error("plugin_package"));
    }
    Ok(metadata)
}
fn manifest(directory: &Path) -> Result<PluginManifest> {
    ordinary(directory)?;
    let path = directory.join("manifest.json");
    let metadata = ordinary(&path)?;
    if !metadata.is_file() || metadata.len() > 65_536 {
        return Err(error("plugin_manifest"));
    }
    let mut bytes = Vec::new();
    fs::File::open(path)?.take(65_537).read_to_end(&mut bytes)?;
    if bytes.len() > 65_536 {
        return Err(error("plugin_manifest"));
    }
    let value: PluginManifest =
        serde_json::from_slice(&bytes).map_err(|_| error("plugin_manifest"))?;
    super::validate(&value)?;
    valid_id(&value.id)?;
    // Use portable slash-delimited relative paths on every platform.
    let python = value
        .runtime
        .as_ref()
        .is_some_and(|runtime| runtime.kind == PluginRuntimeKind::Python);
    if !python && !value.executable.split('/').all(component) {
        return Err(error("plugin_manifest"));
    }
    let entry = if python {
        value
            .runtime
            .as_ref()
            .and_then(|runtime| runtime.entry.clone())
            .unwrap_or_default()
    } else {
        value.executable.clone()
    };
    if !entry.split('/').all(component) {
        return Err(error("plugin_manifest"));
    }
    let executable = directory.join(&entry);
    if !ordinary(&executable)?.is_file() {
        return Err(error("plugin_package"));
    }
    #[cfg(unix)]
    if !value
        .runtime
        .as_ref()
        .is_some_and(|runtime| runtime.kind == PluginRuntimeKind::Python)
    {
        use std::os::unix::fs::PermissionsExt;
        if fs::metadata(&executable)?.permissions().mode() & 0o111 == 0 {
            return Err(error("plugin_package"));
        }
    }
    let canonical = fs::canonicalize(&executable)?;
    if !canonical.starts_with(fs::canonicalize(directory)?) {
        return Err(error("plugin_package"));
    }
    Ok(value)
}
struct Package {
    files: Vec<PathBuf>,
    bytes: u64,
    digest: String,
}
fn inspect(root: &Path) -> Result<Package> {
    fn walk(
        root: &Path,
        path: &Path,
        depth: usize,
        paths: &mut Vec<PathBuf>,
        count: &mut usize,
        seen: &mut HashSet<String>,
    ) -> Result<()> {
        if depth > 16 {
            return Err(error("plugin_package"));
        }
        if !ordinary(path)?.is_dir() {
            return Err(error("plugin_package"));
        }
        for item in fs::read_dir(path)? {
            *count += 1;
            if *count > 1024 {
                return Err(error("plugin_package"));
            }
            let path = item?.path();
            let relative = path
                .strip_prefix(root)
                .map_err(|_| error("plugin_package"))?;
            let name = path
                .file_name()
                .and_then(|v| v.to_str())
                .ok_or_else(|| error("plugin_package"))?;
            if !component(name)
                || !seen.insert(relative.to_string_lossy().replace('\\', "/").to_lowercase())
            {
                return Err(error("plugin_package"));
            }
            if ordinary(&path)?.is_dir() {
                walk(root, &path, depth + 1, paths, count, seen)?
            } else {
                paths.push(path);
                if paths.len() > MAX_FILES {
                    return Err(error("plugin_package"));
                }
            }
        }
        Ok(())
    }
    let mut files = Vec::new();
    walk(root, root, 0, &mut files, &mut 0, &mut HashSet::new())?;
    files.sort();
    let mut hash = Sha256::new();
    let mut bytes = 0;
    for path in &files {
        let name = path
            .strip_prefix(root)
            .map_err(|_| error("plugin_package"))?
            .to_string_lossy()
            .replace('\\', "/");
        hash.update((name.len() as u64).to_le_bytes());
        hash.update(name.as_bytes());
        let metadata = ordinary(path)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            hash.update((metadata.permissions().mode() & 0o777).to_le_bytes());
        }
        hash.update(metadata.len().to_le_bytes());
        if metadata.len() > MAX_BYTES - bytes {
            return Err(error("plugin_package"));
        }
        let mut file = fs::File::open(path)?.take(MAX_BYTES - bytes + 1);
        let mut buffer = [0u8; 65536];
        let mut read = 0;
        loop {
            let count = file.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            read += count as u64;
            hash.update(&buffer[..count]);
        }
        if read != metadata.len() || read > MAX_BYTES - bytes {
            return Err(error("plugin_package"));
        }
        bytes += read;
    }
    Ok(Package {
        files,
        bytes,
        digest: hex::encode(hash.finalize()),
    })
}
fn package_root(engine: &Engine, token: &str) -> Result<PathBuf> {
    if uuid::Uuid::parse_str(token).is_err() {
        return Err(error("plugin_package"));
    }
    let root = engine.root.join("plugin-packages");
    fs::create_dir_all(&root)?;
    ordinary(&root)?;
    let path = root.join(token);
    if path.exists() {
        ordinary(&path)?;
        if !fs::canonicalize(&path)?.starts_with(fs::canonicalize(&root)?) {
            return Err(error("plugin_package"));
        }
    }
    Ok(path)
}
fn delete_package(engine: &Engine, token: &str) -> Result<()> {
    let path = package_root(engine, token)?;
    if path.exists() {
        fs::remove_dir_all(path)?;
    }
    Ok(())
}
impl Engine {
    fn registration(&self, id: &str) -> Result<Option<Registration>> {
        valid_id(id)?;
        self.db.get("plugin_registrations", id)
    }
    pub(super) fn plugin_info(&self, id: &str) -> Result<PluginInfo> {
        let state = self.registration(id)?;
        if state.as_ref().is_some_and(|state| state.removed) {
            return Err(error("not_found"));
        }
        let directory = if let Some(token) = state.as_ref().and_then(|s| s.package.as_deref()) {
            match package_root(self, token) {
                Ok(path) => path.join(id),
                Err(error) => {
                    return Ok(PluginInfo {
                        id: id.into(),
                        manifest: None,
                        enabled: state.as_ref().is_some_and(|s| s.enabled),
                        revision: state
                            .as_ref()
                            .map(|s| s.revision.clone())
                            .unwrap_or_default(),
                        error_code: Some(error.code),
                    })
                }
            }
        } else {
            self.root.join("plugins").join(id)
        };
        if state.is_none() && !directory.exists() {
            return Err(error("not_found"));
        }
        let revision = if let Some(state) = &state {
            state.revision.clone()
        } else {
            let mut bytes = Vec::new();
            if let Ok(file) = fs::File::open(directory.join("manifest.json")) {
                let _ = file.take(65_537).read_to_end(&mut bytes);
            }
            format!("legacy:{}", hex::encode(Sha256::digest(&bytes)))
        };
        let validated = (|| {
            let value = manifest(&directory)?;
            if value.id != id {
                return Err(error("plugin_manifest"));
            }
            if let Some(state) = &state {
                if state.package.is_some() && inspect(&directory)?.digest != state.sha256 {
                    return Err(error("plugin_changed"));
                }
            }
            Ok(value)
        })();
        let (manifest, error_code) = match validated {
            Ok(value) => (Some(value), None),
            Err(error) => (None, Some(error.code)),
        };
        Ok(PluginInfo {
            id: id.into(),
            manifest,
            enabled: state.as_ref().is_none_or(|s| s.enabled),
            revision,
            error_code,
        })
    }
    pub fn plugin_catalog(&self) -> Result<Vec<PluginInfo>> {
        let mut ids = BTreeMap::new();
        for item in fs::read_dir(self.root.join("plugins"))? {
            let path = item?.path();
            if let Some(id) = path
                .file_name()
                .and_then(|v| v.to_str())
                .filter(|v| valid_id(v).is_ok())
            {
                ids.insert(id.to_string(), ());
            }
        }
        for state in self.db.list::<Registration>("plugin_registrations")? {
            if state.removed {
                ids.remove(&state.id);
            } else {
                ids.insert(state.id, ());
            }
        }
        ids.keys().map(|id| self.plugin_info(id)).collect()
    }
    pub(crate) fn resolve_plugin(&self, id: &str) -> Result<(PathBuf, PluginManifest)> {
        let info = self.plugin_info(id)?;
        if !info.enabled {
            return Err(error("plugin_disabled"));
        }
        if let Some(code) = info.error_code {
            return Err(error(&code));
        }
        let root = if let Some(token) = self.registration(id)?.and_then(|s| s.package) {
            package_root(self, &token)?
        } else {
            self.root.join("plugins")
        };
        Ok((root, info.manifest.ok_or_else(|| error("plugin_manifest"))?))
    }
    pub async fn preview_plugin(self: &Arc<Self>, source: String) -> Result<PluginInstallPreview> {
        let guard = self.plugin_gate.clone().write_owned().await;
        let engine = self.clone();
        tokio::task::spawn_blocking(move || {
            let _guard = guard;
            engine.prepare_plugin(&source)
        })
        .await
        .map_err(|_| error("plugin_package"))?
    }
    fn prepare_plugin(&self, source: &str) -> Result<PluginInstallPreview> {
        self.recover_plugin_packages()?;
        if self.db.list::<Prepared>("plugin_previews")?.len() >= 4 {
            return Err(error("plugin_previews"));
        }
        let source = Path::new(source);
        if !source.is_absolute() || !ordinary(source)?.is_dir() {
            return Err(error("plugin_package"));
        }
        let source = fs::canonicalize(source)?;
        let package_store = self.root.join("plugin-packages");
        if fs::canonicalize(&package_store)?.starts_with(&source) {
            return Err(error("plugin_package"));
        }
        let value = manifest(&source)?;
        let contents = inspect(&source)?;
        let old = self
            .plugin_catalog()?
            .into_iter()
            .find(|item| item.id == value.id);
        let token = id();
        let container = package_root(self, &token)?;
        fs::create_dir(&container)?;
        let directory = container.join(&value.id);
        fs::create_dir(&directory)?;
        let copied = (|| {
            let mut remaining = MAX_BYTES;
            for path in &contents.files {
                let relative = path
                    .strip_prefix(&source)
                    .map_err(|_| error("plugin_package"))?;
                let destination = directory.join(relative);
                if let Some(parent) = destination.parent() {
                    fs::create_dir_all(parent)?;
                }
                ordinary(path)?;
                let mut input = fs::File::open(path)?.take(remaining + 1);
                let mut output = fs::OpenOptions::new()
                    .create_new(true)
                    .write(true)
                    .open(&destination)?;
                let length = std::io::copy(&mut input, &mut output)?;
                if length > remaining {
                    return Err(error("plugin_package"));
                }
                remaining -= length;
                output.flush()?;
                output.sync_all()?;
                let permissions = fs::metadata(path)?.permissions();
                #[cfg(unix)]
                let permissions = {
                    use std::os::unix::fs::PermissionsExt;
                    fs::Permissions::from_mode(permissions.mode() & 0o777)
                };
                fs::set_permissions(&destination, permissions)?;
            }
            let copied = inspect(&directory)?;
            if copied.digest != contents.digest {
                return Err(error("plugin_changed"));
            }
            let preview = PluginInstallPreview {
                token: token.clone(),
                manifest: value,
                files: copied.files.len() as u32,
                bytes: copied.bytes as f64,
                sha256: copied.digest,
                installed_version: old
                    .as_ref()
                    .and_then(|item| item.manifest.as_ref().map(|m| m.version.clone())),
                replacing: old.is_some(),
            };
            self.db.put(
                "plugin_previews",
                &token,
                &Prepared {
                    preview: preview.clone(),
                    previous: old.map(|item| item.revision),
                    created_at: now(),
                },
            )?;
            Ok(preview)
        })();
        if copied.is_err() {
            let _ = delete_package(self, &token);
        }
        copied
    }
    pub async fn install_plugin(&self, token: &str) -> Result<PluginInfo> {
        let _guard = self.plugin_gate.write().await;
        let prepared: Prepared = self
            .db
            .get("plugin_previews", token)?
            .ok_or_else(|| error("plugin_preview"))?;
        let preview = &prepared.preview;
        if !chrono::DateTime::parse_from_rfc3339(&prepared.created_at)
            .is_ok_and(|date| chrono::Utc::now().signed_duration_since(date).num_hours() < 24)
        {
            return Err(error("plugin_preview"));
        }
        let current = self
            .plugin_catalog()?
            .into_iter()
            .find(|item| item.id == preview.manifest.id);
        if current.as_ref().map(|item| &item.revision) != prepared.previous.as_ref() {
            return Err(error("plugin_changed"));
        }
        let directory = package_root(self, token)?.join(&preview.manifest.id);
        if inspect(&directory)?.digest != preview.sha256 {
            return Err(error("plugin_changed"));
        }
        manifest(&directory)?;
        let state = Registration {
            id: preview.manifest.id.clone(),
            revision: id(),
            package: Some(token.into()),
            sha256: preview.sha256.clone(),
            enabled: current.is_some_and(|item| item.enabled),
            removed: false,
        };
        self.db.commit_plugin_registration(
            &state.id,
            &state,
            &state.revision,
            if state.enabled {
                Some(&preview.manifest)
            } else {
                None
            },
        )?;
        // The pointer is authoritative; cleanup can safely be retried after restart.
        let _ = self.db.delete("plugin_previews", token);
        self.emit("plugins", "Plugin installed");
        self.close_plugin_session(&state.id).await;
        self.plugin_info(&state.id)
    }
    pub async fn discard_plugin_preview(&self, token: &str) -> Result<()> {
        let _guard = self.plugin_gate.write().await;
        if self
            .db
            .list::<Registration>("plugin_registrations")?
            .iter()
            .any(|s| !s.removed && s.package.as_deref() == Some(token))
        {
            return Err(error("plugin_changed"));
        }
        self.db.delete("plugin_previews", token)?;
        delete_package(self, token)
    }
    pub async fn set_plugin_enabled(
        &self,
        id: &str,
        revision: &str,
        enabled: bool,
    ) -> Result<PluginInfo> {
        let _guard = self.plugin_gate.write().await;
        let info = self.plugin_info(id)?;
        if info.revision != revision {
            return Err(error("plugin_changed"));
        }
        if enabled && info.error_code.is_some() {
            return Err(error(
                info.error_code.as_deref().unwrap_or("plugin_manifest"),
            ));
        }
        let mut state = self.registration(id)?.unwrap_or(Registration {
            id: id.into(),
            revision: String::new(),
            package: None,
            sha256: String::new(),
            enabled: false,
            removed: false,
        });
        state.revision = crate::service::id();
        state.enabled = enabled;
        self.db.commit_plugin_registration(
            id,
            &state,
            &state.revision,
            if enabled {
                info.manifest.as_ref()
            } else {
                None
            },
        )?;
        self.emit("plugins", "Plugin state changed");
        self.close_plugin_session(id).await;
        self.plugin_info(id)
    }
    pub async fn uninstall_plugin(&self, id: &str, revision: &str) -> Result<()> {
        let _guard = self.plugin_gate.write().await;
        let info = self.plugin_info(id)?;
        if info.revision != revision {
            return Err(error("plugin_changed"));
        }
        let state = Registration {
            id: id.into(),
            revision: crate::service::id(),
            package: None,
            sha256: String::new(),
            enabled: false,
            removed: true,
        };
        self.db
            .commit_plugin_registration(id, &state, &state.revision, None)?;
        let legacy = self.root.join("plugins").join(id);
        if legacy.exists() {
            ordinary(&legacy)?;
            if !fs::canonicalize(&legacy)?.starts_with(fs::canonicalize(self.root.join("plugins"))?)
            {
                return Err(error("plugin_package"));
            }
            fs::remove_dir_all(legacy)?;
        }
        self.emit("plugins", "Plugin uninstalled");
        self.close_plugin_session(id).await;
        self.recover_plugin_packages()
    }
    pub(crate) fn recover_plugin_packages(&self) -> Result<()> {
        let registrations = self.db.list::<Registration>("plugin_registrations")?;
        let mut retained: HashSet<String> = registrations
            .into_iter()
            .filter(|s| !s.removed)
            .filter_map(|s| s.package)
            .collect();
        for prepared in self.db.list::<Prepared>("plugin_previews")? {
            let fresh = chrono::DateTime::parse_from_rfc3339(&prepared.created_at)
                .is_ok_and(|date| chrono::Utc::now().signed_duration_since(date).num_hours() < 24);
            if fresh && !retained.contains(&prepared.preview.token) {
                retained.insert(prepared.preview.token);
            } else {
                self.db.delete("plugin_previews", &prepared.preview.token)?;
            }
        }
        let root = self.root.join("plugin-packages");
        fs::create_dir_all(&root)?;
        ordinary(&root)?;
        for item in fs::read_dir(&root)? {
            let path = item?.path();
            if let Some(token) = path
                .file_name()
                .and_then(|s| s.to_str())
                .filter(|t| uuid::Uuid::parse_str(t).is_ok())
            {
                if !retained.contains(token) {
                    if let Err(error) = delete_package(self, token) {
                        tracing::warn!(code=%error.code,"Unreferenced plugin package could not be removed");
                    }
                }
            }
        }
        Ok(())
    }
}
