use crate::{AppError, Engine, Result};
use fancy_regex::{Regex, RegexBuilder};
use std::{ffi::OsStr, path::Path};

pub(crate) fn ignored_name(name: &OsStr) -> bool {
    let name = name.to_string_lossy();
    name.starts_with('.')
        || ["@Recycle", "#recycle", "@eaDir", "$RECYCLE.BIN"]
            .iter()
            .any(|ignored| name.eq_ignore_ascii_case(ignored))
}

pub(crate) fn ignored_relative_path(path: &Path) -> bool {
    path.components().any(
        |component| matches!(component, std::path::Component::Normal(name) if ignored_name(name)),
    )
}

pub(crate) fn temporary_download(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    let name = name.to_ascii_lowercase();
    [
        ".part",
        ".!qb",
        ".tmp",
        ".download",
        ".crdownload",
        ".partial",
        ".aria2",
    ]
    .iter()
    .any(|suffix| name.ends_with(suffix))
}

pub(crate) fn compile(patterns: &[String]) -> Result<Vec<Regex>> {
    if patterns.len() > 128 || patterns.iter().map(String::len).sum::<usize>() > 65536 {
        return Err(invalid());
    }
    patterns
        .iter()
        .filter(|pattern| !pattern.is_empty())
        .map(|pattern| {
            if pattern.len() > 4000 {
                return Err(invalid());
            }
            RegexBuilder::new(pattern)
                .case_insensitive(true)
                .backtrack_limit(100_000)
                .delegate_size_limit(2 * 1024 * 1024)
                .build()
                .map_err(|_| invalid())
        })
        .collect()
}

pub(crate) fn blocked(patterns: &[Regex], path: &str) -> Result<bool> {
    let path = path.replace('\\', "/");
    for pattern in patterns {
        if pattern.is_match(&path).map_err(|_| invalid())? {
            return Ok(true);
        }
    }
    Ok(false)
}

fn invalid() -> AppError {
    AppError::new(
        "transfer_exclude_words",
        "Check the organization exclusion patterns.",
    )
}

impl Engine {
    pub(crate) fn transfer_exclude_words(&self) -> Result<Vec<String>> {
        Ok(self
            .db
            .get("organization_settings", "exclude_words")?
            .unwrap_or_default())
    }

    pub(crate) fn save_transfer_exclude_words(
        &self,
        patterns: &Vec<String>,
        expected_revision: Option<&str>,
    ) -> Result<Vec<String>> {
        compile(patterns)?;
        let previous = self.db.replace_setting(
            "organization_settings",
            "exclude_words",
            patterns,
            expected_revision,
        )?;
        self.emit("settings", "Settings saved");
        Ok(previous)
    }

    pub(crate) fn transfer_exclusions(&self) -> Result<Vec<Regex>> {
        compile(&self.transfer_exclude_words()?)
    }
}
