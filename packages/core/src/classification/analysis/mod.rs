//! History impact analysis and reviewed classification updates use the same policy evaluator.
mod impact;
mod library;
mod types;
pub use types::*;

use super::{conditions, evaluate, facts, validate};
use crate::{
    db::write_document,
    library::{checked_file, library_root},
    models::*,
    service::{id, lock, now, source_signature},
    AppError, Engine, Result,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    future::Future,
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};

fn failure(code: &str) -> AppError {
    AppError::new(
        code,
        "Review the classification preview again if the policy, library or media records changed.",
    )
}
fn cancel(flag: &AtomicBool) -> Result<()> {
    if flag.load(Ordering::Relaxed) {
        Err(failure("cancelled"))
    } else {
        Ok(())
    }
}
async fn cancellable<T>(flag: &AtomicBool, future: impl Future<Output = Result<T>>) -> Result<T> {
    cancel(flag)?;
    tokio::pin!(future);
    loop {
        tokio::select! { result = &mut future => return result, _ = tokio::time::sleep(Duration::from_millis(100)) => cancel(flag)?, }
    }
}
fn equal<T: Serialize>(a: &T, b: &T) -> Result<bool> {
    Ok(serde_json::to_value(a)? == serde_json::to_value(b)?)
}
fn ids(values: &[String]) -> Result<()> {
    if values.is_empty()
        || values.len() > 50
        || values.iter().any(|v| v.is_empty() || v.len() > 128)
        || values.iter().collect::<HashSet<_>>().len() != values.len()
    {
        return Err(failure("library_classification_selection"));
    }
    Ok(())
}
fn check_file(root: &Path, item: &LibraryItem, signature: &str) -> Result<()> {
    if matches!(
        item.availability,
        LibraryAvailability::Missing | LibraryAvailability::Unavailable
    ) || source_signature(&checked_file(root, Path::new(&item.path))?)? != signature
    {
        return Err(failure("library_classification_changed"));
    }
    Ok(())
}
pub(crate) fn changes(
    before: Option<&ClassificationSnapshot>,
    after: Option<&ClassificationSnapshot>,
) -> Vec<ClassificationChangeField> {
    use ClassificationChangeField::*;
    let a = before.and_then(|s| s.effective.as_ref());
    let b = after.and_then(|s| s.effective.as_ref());
    let mut changed = vec![];
    if a.map(|s| &s.category_id) != b.map(|s| &s.category_id) {
        changed.push(Category);
    }
    if a.map(|s| &s.name) != b.map(|s| &s.name) {
        changed.push(Name);
    }
    if a.map(|s| &s.path) != b.map(|s| &s.path) {
        changed.push(Path);
    }
    if a.and_then(|s| s.rule_id.as_ref()) != b.and_then(|s| s.rule_id.as_ref()) {
        changed.push(Rule);
    }
    if a.map(|s| s.origin) != b.map(|s| s.origin) {
        changed.push(Origin);
    }
    if before.map(|s| s.labels.as_slice()).unwrap_or_default()
        != after.map(|s| s.labels.as_slice()).unwrap_or_default()
    {
        changed.push(Labels);
    }
    if before
        .map(|s| s.missing_fields.as_slice())
        .unwrap_or_default()
        != after
            .map(|s| s.missing_fields.as_slice())
            .unwrap_or_default()
    {
        changed.push(MissingFacts);
    }
    if before.is_some_and(|s| s.category_folders) != after.is_some_and(|s| s.category_folders) {
        changed.push(FolderPlacement);
    }
    changed
}

// Only fetch fields needed by each policy. The same title may need different facts under
// the active and draft policies; successful provider reads are shared across both and files.
struct FactsCache {
    metadata: HashMap<(MetadataProviderKind, String, u32), Media>,
    language: String,
}
impl FactsCache {
    async fn snapshot(
        &mut self,
        engine: &Engine,
        media: &Media,
        policy: &ClassificationPolicy,
        manual: Option<&str>,
        fetch: bool,
        flag: &AtomicBool,
    ) -> Result<Option<ClassificationSnapshot>> {
        let facts = facts::from_media(media)?;
        if !policy.enabled && manual.is_none() {
            return Ok(None);
        }
        let mut required = std::collections::BTreeSet::new();
        for rule in policy
            .rules
            .iter()
            .filter(|r| policy.enabled && r.enabled && r.media_kinds.contains(&media.kind))
        {
            conditions::required(&rule.when, &mut required);
        }
        let enriched = if fetch && policy.enrich_missing == Some(true) {
            cancellable(flag, engine.classification_media(media, policy)).await?
        } else if fetch
            && policy.fetch_missing_metadata
            && required
                .iter()
                .any(|f| facts.values.get(f).is_none_or(serde_json::Value::is_null))
        {
            let key = (media.provider, media.kind.clone(), media.id);
            if let std::collections::hash_map::Entry::Vacant(entry) =
                self.metadata.entry(key.clone())
            {
                let provider = engine.metadata_provider_for(media.provider)?;
                let remote = cancellable(
                    flag,
                    engine.classification_metadata(media, provider.as_ref(), &self.language),
                )
                .await?;
                entry.insert(remote);
            }
            facts::merge(media, self.metadata[&key].clone())?
        } else {
            media.clone()
        };
        Ok(Some(evaluate(policy, &enriched, manual)?.snapshot))
    }
}
