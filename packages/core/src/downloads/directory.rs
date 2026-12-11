//! Downloader paths belong to the remote host; do not interpret them using the desktop OS.
use crate::{AppError, Result};

pub fn validate(directory: Option<&str>) -> Result<()> {
    let Some(path) = directory else {
        return Ok(());
    };
    let invalid = || {
        AppError::new("download_directory", "Enter an absolute downloader directory without control characters or dot segments, or leave it empty to inherit the default.")
    };
    if path.is_empty()
        || path.len() > 4096
        || path.trim() != path
        || path.chars().any(char::is_control)
    {
        return Err(invalid());
    }
    let windows = path.as_bytes().get(1) == Some(&b':') && path.as_bytes()[0].is_ascii_alphabetic();
    let unc = path.starts_with("\\\\") || path.starts_with("//");
    if windows {
        if !path[2..].starts_with(['/', '\\']) || path[2..].contains(':') {
            return Err(invalid());
        }
    } else if unc {
        let parts: Vec<_> = path[2..].split(['/', '\\']).collect();
        if parts.len() < 2
            || parts[0].is_empty()
            || parts[1].is_empty()
            || parts.iter().any(|p| p.contains(':'))
        {
            return Err(invalid());
        }
    } else if !path.starts_with('/') {
        return Err(invalid());
    }
    let parts: Vec<_> = path.split(['/', '\\']).collect();
    if parts.iter().any(|part| matches!(*part, "." | "..")) {
        return Err(invalid());
    }
    Ok(())
}

pub(crate) fn resolve(
    default: Option<&str>,
    override_path: Option<&str>,
) -> Result<Option<String>> {
    let directory = override_path.or(default);
    validate(directory)?;
    Ok(directory.map(str::to_owned))
}
