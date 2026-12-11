use crate::{AppError, Engine, Result};
use fancy_regex::{Regex, RegexBuilder};
use std::collections::HashSet;

fn invalid() -> AppError {
    AppError::new("naming_customization", "Check the custom naming patterns.")
}

pub(crate) fn compile(rules: &[String]) -> Result<Vec<Regex>> {
    if rules.len() > 128
        || rules.iter().any(|rule| rule.len() > 4000)
        || rules.iter().map(String::len).sum::<usize>() > 65536
    {
        return Err(invalid());
    }
    rules
        .iter()
        .filter(|rule| !rule.is_empty())
        .map(|rule| {
            RegexBuilder::new(rule)
                .backtrack_limit(100_000)
                .delegate_size_limit(2 * 1024 * 1024)
                .build()
                .map_err(|_| invalid())
        })
        .collect()
}

pub(super) fn extract(patterns: &[Regex], filename: &str) -> Result<String> {
    let mut seen = HashSet::new();
    let mut ordered = Vec::new();
    for pattern in patterns {
        for (index, found) in pattern.find_iter(filename).enumerate() {
            if index >= 1024 {
                return Err(invalid());
            }
            let value = found.map_err(|_| invalid())?.as_str();
            if !value.is_empty() && seen.insert(value) {
                ordered.push(value);
            }
        }
    }
    Ok(ordered.join("@"))
}

impl Engine {
    pub(crate) fn naming_customization(&self) -> Result<Vec<String>> {
        Ok(self
            .db
            .get("organization_settings", "customization")?
            .unwrap_or_default())
    }

    pub(crate) fn save_naming_customization(
        &self,
        patterns: &Vec<String>,
        expected_revision: Option<&str>,
    ) -> Result<Vec<String>> {
        compile(patterns)?;
        let previous = self.db.replace_setting(
            "organization_settings",
            "customization",
            patterns,
            expected_revision,
        )?;
        self.emit("settings", "Settings saved");
        Ok(previous)
    }

    pub(crate) fn naming_customization_matcher(&self) -> Result<Vec<Regex>> {
        compile(&self.naming_customization()?)
    }
}
