use crate::{
    models::{PluginManifest, PluginRuntimeKind},
    operations, AppError, Result,
};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
};

/// Validate the compact Python requirement syntax used by plugin manifests.
///
/// Plugin manifests conventionally declare constraints such as
/// `>=3.10,<3.15`. Keeping the parser here small and deterministic avoids a
/// dependency on a package manager or a Python-side version parser.
fn python_requirement(requirement: &str) -> Result<Vec<(char, (u32, u32))>> {
    let mut constraints = Vec::new();
    for raw in requirement
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
    {
        let (operator, version) = [">=", "<=", "==", ">", "<", "="]
            .iter()
            .find_map(|operator| {
                raw.strip_prefix(operator)
                    .map(|version| (*operator, version))
            })
            .ok_or_else(|| {
                AppError::new(
                    "plugin_manifest",
                    "Python runtime constraints must use >=, <=, ==, >, < or =.",
                )
            })?;
        let mut parts = version.trim().split('.');
        let major = parts
            .next()
            .and_then(|part| part.parse::<u32>().ok())
            .ok_or_else(|| {
                AppError::new(
                    "plugin_manifest",
                    "Python runtime constraints must contain a major and minor version.",
                )
            })?;
        let minor = parts
            .next()
            .and_then(|part| part.parse::<u32>().ok())
            .ok_or_else(|| {
                AppError::new(
                    "plugin_manifest",
                    "Python runtime constraints must contain a major and minor version.",
                )
            })?;
        if let Some(patch) = parts.next() {
            if patch.parse::<u32>().is_err() || parts.next().is_some() {
                return Err(AppError::new(
                    "plugin_manifest",
                    "Python runtime constraints must use numeric major.minor[.patch] versions.",
                ));
            }
        }
        if major > 99 || minor > 99 {
            return Err(AppError::new(
                "plugin_manifest",
                "Python runtime constraints must use major.minor versions.",
            ));
        }
        let operator = match operator {
            ">=" => 'G',
            "<=" => 'L',
            "==" | "=" => 'E',
            ">" => '>',
            "<" => '<',
            _ => unreachable!(),
        };
        constraints.push((operator, (major, minor)));
    }
    if constraints.is_empty() {
        return Err(AppError::new(
            "plugin_manifest",
            "Python plugins must declare a non-empty runtime range.",
        ));
    }
    Ok(constraints)
}

fn validate_python_version(interpreter: &Path, requirement: Option<&str>) -> Result<()> {
    let Some(requirement) = requirement else {
        return Ok(());
    };
    let constraints = python_requirement(requirement)?;
    let output = std::process::Command::new(interpreter)
        .env_remove(crate::vault::VAULT_KEY_ENV)
        .env_remove("MOVIEPILOT_VAULT_KEY_FILE")
        .env_remove("CREDENTIALS_DIRECTORY")
        .arg("--version")
        .output()
        .map_err(|_| {
            AppError::new(
                "plugin_runtime",
                "The configured Python interpreter could not be started.",
            )
        })?;
    if !output.status.success() {
        return Err(AppError::new(
            "plugin_runtime",
            "The configured Python interpreter did not report its version.",
        ));
    }
    let mut version_text = String::from_utf8_lossy(&output.stdout).into_owned();
    version_text.push_str(&String::from_utf8_lossy(&output.stderr));
    let version = version_text
        .split_whitespace()
        .find_map(|part| {
            let mut pieces = part.split('.');
            let major = pieces.next()?.parse::<u32>().ok()?;
            let minor = pieces.next()?.parse::<u32>().ok()?;
            Some((major, minor))
        })
        .ok_or_else(|| {
            AppError::new(
                "plugin_runtime",
                "The configured Python interpreter returned an unrecognized version.",
            )
        })?;
    let satisfies = constraints.iter().all(|(operator, target)| match operator {
        'G' => version >= *target,
        'L' => version <= *target,
        'E' => version == *target,
        '>' => version > *target,
        '<' => version < *target,
        _ => false,
    });
    if !satisfies {
        return Err(AppError::new(
            "plugin_runtime",
            format!(
                "The configured Python interpreter is {}.{} but this plugin requires `{requirement}`.",
                version.0, version.1
            ),
        ));
    }
    Ok(())
}
mod configuration;
mod events;
mod management;
mod services;
mod session;
pub mod ui;
pub use ui::{
    PluginApiInvoke, PluginDashboardMeta, PluginSidebarEntry, PluginUiSnapshot, PluginUiUpdate,
    PluginUiView,
};
pub(crate) mod storage;
pub(crate) mod system_config;
pub(crate) use events::record_event_payload;
pub use session::{
    PluginPolicy, ReverseCaller, Session, SessionConfig, DEFAULT_OPERATIONS,
    SESSION_PROTOCOL_VERSION,
};

pub const SDK_VERSION: u32 = 1;
pub fn discover(root: &Path) -> Result<Vec<PluginManifest>> {
    if !root.exists() {
        return Ok(vec![]);
    }
    let mut plugins = Vec::new();
    for item in std::fs::read_dir(root)? {
        let directory = item?.path();
        let path = directory.join("manifest.json");
        if path.is_file() {
            let manifest: PluginManifest = serde_json::from_slice(&std::fs::read(path)?)?;
            validate(&manifest)?;
            if directory.file_name().and_then(|n| n.to_str()) != Some(manifest.id.as_str()) {
                return Err(AppError::new(
                    "plugin_manifest",
                    "Plugin ID must match its installation directory.",
                ));
            }
            plugins.push(manifest);
        }
    }
    Ok(plugins)
}
pub fn validate(manifest: &PluginManifest) -> Result<()> {
    validate_permissions(manifest)?;
    validate_menu(manifest)?;
    // A session plugin owns its dynamic form; the flat native schema only
    // describes values the host may pass through in the session context.
    if !manifest.uses_session() {
        configuration::validate_schema(&manifest.configuration)?;
    }
    if manifest.uses_session() {
        if manifest.session_protocol != Some(SESSION_PROTOCOL_VERSION) {
            return Err(AppError::new(
                "plugin_protocol",
                "Plugin uses an incompatible session protocol.",
            ));
        }
    } else {
        events::validate_bindings(manifest)?;
        if manifest.sdk_version != SDK_VERSION {
            return Err(AppError::new(
                "plugin_version",
                "Plugin uses an incompatible SDK.",
            ));
        }
    }
    if manifest.id.is_empty()
        || manifest.id.len() > 64
        || !manifest
            .id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(AppError::new("plugin_manifest", "Invalid plugin ID."));
    }
    if manifest.name.trim().is_empty()
        || manifest.name.len() > 200
        || manifest.version.trim().is_empty()
        || manifest.version.len() > 100
        || manifest.capabilities.len() > 64
        || manifest.capabilities.iter().any(|value| {
            value.is_empty()
                || value.len() > 128
                || !value
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
        })
        || manifest
            .capabilities
            .iter()
            .collect::<std::collections::HashSet<_>>()
            .len()
            != manifest.capabilities.len()
    {
        return Err(AppError::new(
            "plugin_manifest",
            "Provide a name, version and unique capability names.",
        ));
    }
    let python = manifest
        .runtime
        .as_ref()
        .is_some_and(|runtime| runtime.kind == PluginRuntimeKind::Python);
    if python {
        let runtime = manifest.runtime.as_ref().expect("runtime checked above");
        if let Some(requirement) = runtime.python.as_deref() {
            python_requirement(requirement)?;
        }
        if runtime.entry.as_deref().unwrap_or("").is_empty()
            || runtime.class.as_deref().unwrap_or("").is_empty()
        {
            return Err(AppError::new(
                "plugin_manifest",
                "Python plugins must declare an entry module and class.",
            ));
        }
    } else {
        let path = Path::new(&manifest.executable);
        if manifest.executable.is_empty()
            || path.is_absolute()
            || path
                .components()
                .any(|c| !matches!(c, std::path::Component::Normal(_)))
        {
            return Err(AppError::new(
                "plugin_manifest",
                "Plugin executable must be relative to its directory.",
            ));
        }
    }
    Ok(())
}

const MAX_PERMISSION_OPERATIONS: usize = 64;
const MAX_MENU_ENTRIES: usize = 32;
const MAX_MENU_ID_BYTES: usize = 64;
const MAX_MENU_TEXT_BYTES: usize = 200;
const MAX_MENU_DESCRIPTION_BYTES: usize = 500;
const MAX_MENU_PATH_BYTES: usize = 256;

fn valid_identifier(value: &str, max_bytes: usize) -> bool {
    !value.is_empty()
        && value.len() <= max_bytes
        && value
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || "._-".contains(character))
}

fn valid_text(value: &str, max_bytes: usize, required: bool) -> bool {
    (!required || !value.trim().is_empty())
        && value.len() <= max_bytes
        && !value.chars().any(char::is_control)
}

fn valid_relative_path(value: &str, max_bytes: usize, required: bool) -> bool {
    if !required && value.is_empty() {
        return true;
    }
    if (required && value.is_empty())
        || value.len() > max_bytes
        || value.starts_with('/')
        || value.starts_with('\\')
        || value.contains('\\')
        || value.contains(':')
        || value.chars().any(char::is_control)
    {
        return false;
    }
    value
        .split('/')
        .all(|component| !component.is_empty() && component != "." && component != "..")
}

fn validate_permission_name(name: &str) -> Result<()> {
    if !valid_identifier(name, 128) {
        return Err(AppError::new(
            "plugin_permission",
            "Plugin permission names must use letters, numbers, dots, underscores or hyphens.",
        ));
    }
    if session::is_protected_operation(name) {
        return Err(AppError::new(
            "plugin_permission",
            "This application operation cannot be granted to plugins.",
        ));
    }
    if session::profile_operations(name).is_none()
        && !session::SYSTEM_CONFIG_OPERATIONS.contains(&name)
        && !storage::STORAGE_OPERATIONS.contains(&name)
        && operations::find(name).is_none()
    {
        return Err(AppError::new(
            "plugin_permission",
            "Plugin permission names must reference a known operation or policy profile.",
        ));
    }
    Ok(())
}

fn validate_permissions(manifest: &PluginManifest) -> Result<()> {
    let Some(permissions) = manifest.permissions.as_ref() else {
        return Ok(());
    };
    if permissions.operations.len() > MAX_PERMISSION_OPERATIONS {
        return Err(AppError::new(
            "plugin_permission",
            "A plugin may declare at most 64 operation permissions.",
        ));
    }
    let mut seen = HashSet::new();
    for name in &permissions.operations {
        if !seen.insert(name) {
            return Err(AppError::new(
                "plugin_permission",
                "Plugin permission names must be unique.",
            ));
        }
        validate_permission_name(name)?;
    }
    Ok(())
}

fn validate_menu(manifest: &PluginManifest) -> Result<()> {
    if manifest.menu.len() > MAX_MENU_ENTRIES {
        return Err(AppError::new(
            "plugin_menu",
            "A plugin may declare at most 32 app-center entries.",
        ));
    }
    let mut ids = HashSet::new();
    for entry in &manifest.menu {
        if !valid_identifier(&entry.id, MAX_MENU_ID_BYTES) || !ids.insert(&entry.id) {
            return Err(AppError::new(
                "plugin_menu",
                "Plugin menu IDs must be unique identifiers.",
            ));
        }
        if !valid_text(&entry.title, MAX_MENU_TEXT_BYTES, true)
            || !valid_text(&entry.description, MAX_MENU_DESCRIPTION_BYTES, false)
            || !valid_relative_path(&entry.path, MAX_MENU_PATH_BYTES, true)
            || !valid_relative_path(&entry.icon, MAX_MENU_PATH_BYTES, false)
            || (!entry.section.is_empty() && !valid_identifier(&entry.section, MAX_MENU_ID_BYTES))
        {
            return Err(AppError::new(
                "plugin_menu",
                "Plugin menu metadata contains an invalid title, section, icon or relative path.",
            ));
        }
        if let Some(permission) = entry.permission.as_deref() {
            validate_permission_name(permission)?;
        }
    }
    Ok(())
}
/// Build the process for a protocol-v2 session. Python packages run through the
/// compatibility host with the configured or deployment-provided interpreter.
pub fn plugin_command(
    directory: &Path,
    manifest: &PluginManifest,
    python: Option<&Path>,
) -> Result<Command> {
    if manifest
        .runtime
        .as_ref()
        .is_some_and(|runtime| runtime.kind == PluginRuntimeKind::Python)
    {
        let runtime = manifest
            .runtime
            .as_ref()
            .ok_or_else(|| AppError::new("plugin_manifest", "Plugin runtime is missing."))?;
        let default_python = std::env::var_os("MOVIEPILOT_PYTHON_PATH").map(PathBuf::from);
        let interpreter = python.or(default_python.as_deref()).ok_or_else(|| {
            AppError::new(
                "plugin_runtime",
                "Set the Python interpreter path in Settings before running this plugin.",
            )
        })?;
        if !interpreter.is_file() {
            return Err(AppError::new(
                "plugin_runtime",
                "The configured Python interpreter does not exist. Update the path in Settings.",
            ));
        }
        validate_python_version(interpreter, runtime.python.as_deref())?;
        let shim = python_shim_directory()?;
        let entry = runtime.entry.as_deref().unwrap_or_default();
        let class = runtime.class.as_deref().unwrap_or_default();
        if entry.is_empty() || class.is_empty() {
            return Err(AppError::new(
                "plugin_manifest",
                "Python plugins must declare an entry module and class.",
            ));
        }
        let mut command = Command::new(interpreter);
        command
            .env_remove(crate::vault::VAULT_KEY_ENV)
            .env_remove("MOVIEPILOT_VAULT_KEY_FILE")
            .env_remove("CREDENTIALS_DIRECTORY");
        // -B and PYTHONDONTWRITEBYTECODE keep __pycache__ out of the reviewed
        // package; writing there would invalidate its integrity digest.
        command
            .arg("-I")
            .arg("-B")
            .arg("-u")
            .arg(shim.join("bridge").join("host.py"))
            .env("PYTHONDONTWRITEBYTECODE", "1")
            .env("MOVIEPILOT_PLUGIN_ROOT", directory)
            .env("MOVIEPILOT_PYTHON_ENTRY", entry)
            .env("MOVIEPILOT_PYTHON_CLASS", class);
        return Ok(command);
    }
    let directory = std::fs::canonicalize(directory)?;
    let executable = std::fs::canonicalize(directory.join(&manifest.executable))?;
    if !executable.starts_with(&directory) {
        return Err(AppError::new(
            "plugin_manifest",
            "Executable escapes plugin directory.",
        ));
    }
    let mut command = Command::new(executable);
    command
        .env_remove(crate::vault::VAULT_KEY_ENV)
        .env_remove("MOVIEPILOT_VAULT_KEY_FILE")
        .env_remove("CREDENTIALS_DIRECTORY");
    Ok(command)
}

fn python_shim_directory() -> Result<PathBuf> {
    let override_path = std::env::var_os("MOVIEPILOT_PYTHON_SHIM").map(PathBuf::from);
    let executable = std::env::current_exe().ok();
    let development = Path::new(env!("CARGO_MANIFEST_DIR")).join("../compat");
    let appdir = cfg!(target_os = "linux")
        .then(|| std::env::var_os("APPDIR").map(PathBuf::from))
        .flatten();
    resolve_python_shim(PythonShimLocations {
        override_path: override_path.as_deref(),
        executable: executable.as_deref(),
        development: cfg!(debug_assertions).then_some(development.as_path()),
        linux_appdir: appdir.as_deref(),
        linux_system_lib: cfg!(target_os = "linux").then_some(Path::new("/usr/lib")),
    })
}

/// All paths are supplied explicitly so packaging tests never mutate process-wide environment.
#[derive(Default)]
struct PythonShimLocations<'a> {
    override_path: Option<&'a Path>,
    executable: Option<&'a Path>,
    development: Option<&'a Path>,
    linux_appdir: Option<&'a Path>,
    linux_system_lib: Option<&'a Path>,
}

fn resolve_python_shim(locations: PythonShimLocations<'_>) -> Result<PathBuf> {
    let installed = |path: &Path| path.join("bridge").join("host.py").is_file();
    if let Some(path) = locations.override_path {
        return if installed(path) {
            Ok(path.to_path_buf())
        } else {
            Err(AppError::new(
                "plugin_runtime",
                "MOVIEPILOT_PYTHON_SHIM must point to an installed compatibility package containing bridge/host.py.",
            ))
        };
    }
    let mut candidates = vec![];
    // Tauri's resource map places the package at compat/ within its platform
    // resource directory. Resolve that layout in the daemon itself, before any
    // GUI setup, and support a separately distributed mpc beside the package.
    if let Some(executable) = locations.executable {
        if let Some(parent) = executable.parent() {
            candidates.extend([
                parent.join("compat"),
                parent.join("resources").join("compat"),
            ]);
            if parent.file_name().is_some_and(|name| name == "MacOS") {
                if let Some(contents) = parent
                    .parent()
                    .filter(|path| path.file_name().is_some_and(|name| name == "Contents"))
                {
                    candidates.push(contents.join("Resources").join("compat"));
                }
            }
            if locations.linux_system_lib.is_some() {
                if let Some(prefix) = parent.parent() {
                    for name in desktop_resource_names() {
                        candidates.push(prefix.join("lib").join(name).join("compat"));
                    }
                }
            }
        }
    }
    if let Some(appdir) = locations.linux_appdir {
        for name in desktop_resource_names() {
            candidates.push(appdir.join("usr").join("lib").join(name).join("compat"));
        }
    }
    if let Some(library) = locations.linux_system_lib {
        for name in desktop_resource_names() {
            candidates.push(library.join(name).join("compat"));
        }
    }
    if let Some(development) = locations.development {
        candidates.push(development.to_path_buf());
    }
    candidates.into_iter().find(|path| installed(path)).ok_or_else(|| {
        AppError::new(
            "plugin_runtime",
            "The Python compatibility package is missing. Reinstall the application resources or configure MOVIEPILOT_PYTHON_SHIM.",
        )
    })
}

fn desktop_resource_names() -> [&'static str; 4] {
    [
        "MoviePilot",
        "mpg",
        "MoviePilot Desktop",
        "moviepilot-desktop",
    ]
}

pub async fn invoke(
    root: &Path,
    manifest: &PluginManifest,
    method: &str,
    params: serde_json::Value,
) -> Result<serde_json::Value> {
    invoke_with_data(root, manifest, method, params, None).await
}
pub(crate) async fn invoke_with_data(
    root: &Path,
    manifest: &PluginManifest,
    method: &str,
    params: serde_json::Value,
    data: Option<&Path>,
) -> Result<serde_json::Value> {
    invoke_with_context(
        root,
        manifest,
        method,
        params,
        data,
        serde_json::json!({"configuration":{},"language":"en"}),
    )
    .await
}
pub(crate) async fn invoke_with_context(
    root: &Path,
    manifest: &PluginManifest,
    method: &str,
    params: serde_json::Value,
    data: Option<&Path>,
    context: serde_json::Value,
) -> Result<serde_json::Value> {
    validate(manifest)?;
    if serde_json::to_vec(&params)?.len() > 65_536 {
        return Err(AppError::new(
            "plugin_input",
            "Plugin parameters exceed 64 KiB.",
        ));
    }
    if !manifest.capabilities.iter().any(|c| c == method) {
        return Err(AppError::new(
            "plugin_capability",
            "Plugin does not declare this capability.",
        ));
    }
    let root = std::fs::canonicalize(root)?;
    let directory = std::fs::canonicalize(root.join(&manifest.id))?;
    if !directory.starts_with(&root) {
        return Err(AppError::new(
            "plugin_manifest",
            "Plugin directory escapes the installation root.",
        ));
    }
    let executable = std::fs::canonicalize(directory.join(&manifest.executable))?;
    if !executable.starts_with(&directory) {
        return Err(AppError::new(
            "plugin_manifest",
            "Executable escapes plugin directory.",
        ));
    }
    let request = serde_json::to_vec(
        &serde_json::json!({"jsonrpc":"2.0","id":1,"method":method,"params":params,"context":context}),
    )?;
    if request.len() > 66_559 {
        return Err(AppError::new(
            "plugin_input",
            "Plugin parameters and configuration exceed the request envelope limit.",
        ));
    }
    let mut command = Command::new(executable);
    command
        .env_remove(crate::vault::VAULT_KEY_ENV)
        .env_remove("MOVIEPILOT_VAULT_KEY_FILE")
        .env_remove("CREDENTIALS_DIRECTORY");
    if let Some(data) = data {
        command.env("MOVIEPILOT_PLUGIN_DATA_DIR", data);
    }
    #[cfg(windows)]
    command.creation_flags(0x08000000);
    let mut child = command
        .current_dir(directory)
        .kill_on_drop(true)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()?;
    let result = tokio::time::timeout(std::time::Duration::from_secs(30), async {
        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| AppError::new("plugin_io", "Plugin input unavailable"))?;
        stdin.write_all(&request).await?;
        stdin.write_all(b"\n").await?;
        drop(stdin);
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| AppError::new("plugin_io", "Plugin output unavailable"))?;
        let mut output = Vec::new();
        stdout.take(1_048_577).read_to_end(&mut output).await?;
        if output.len() > 1_048_576 {
            return Err(AppError::new(
                "plugin_output",
                "Plugin output exceeded 1 MiB.",
            ));
        }
        if !child.wait().await?.success() {
            return Err(AppError::new("plugin_failure", "Plugin process failed."));
        }
        let response: serde_json::Value = serde_json::from_slice(&output)
            .map_err(|_| AppError::new("plugin_response", "Plugin returned invalid JSON."))?;
        if response["jsonrpc"] != "2.0"
            || response["id"] != 1
            || response.get("error").is_some()
            || response.get("result").is_none()
        {
            return Err(AppError::new(
                "plugin_response",
                "Plugin returned an invalid or failed response.",
            ));
        }
        Ok(response["result"].clone())
    })
    .await
    .map_err(|_| AppError::new("plugin_timeout", "Plugin exceeded its 30 second deadline."))?;
    result
}

#[cfg(test)]
#[path = "../../tests/unit/plugins/mod.rs"]
mod tests;
