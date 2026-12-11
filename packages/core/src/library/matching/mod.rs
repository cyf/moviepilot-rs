//! Online library identification.
mod automatic;
mod confirmation;
pub(crate) mod hints;
mod preview;
mod types;
use automatic::{AutoMatchBatch, AutoMatchScope};
pub use types::*;

use crate::{
    db::write_document,
    library::{checked_file, library_root},
    models::*,
    providers::{CatalogProvider, MetadataProvider},
    recognize::matches_media_title,
    service::{id, lock, now, source_signature},
    AppError, Engine, Result,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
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
        "Review the online matches again if the files, library identities or settings changed.",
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
        tokio::select! {
            result = &mut future => return result,
            _ = tokio::time::sleep(Duration::from_millis(100)) => cancel(flag)?,
        }
    }
}
fn equal<T: Serialize>(a: &T, b: &T) -> Result<bool> {
    Ok(serde_json::to_value(a)? == serde_json::to_value(b)?)
}
#[derive(Clone, Serialize, Deserialize)]
struct Accepted {
    file: LibraryFile,
    previous: Option<LibraryItem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    nfo: Option<MatchNfo>,
}
#[derive(Clone, Serialize, Deserialize)]
enum MatchNfo {
    Movie(Option<u32>, Option<String>),
    Tv(crate::library::nfo::TvHints),
}
impl Accepted {
    fn verify(&self, root: &Path) -> Result<()> {
        check_file(root, &self.file)?;
        let video = Path::new(&self.file.path);
        let mut budget = 0;
        let matches = match &self.nfo {
            Some(MatchNfo::Movie(tmdb, imdb)) => {
                crate::library::nfo::movie_ids(root, video, &mut budget).is_ok_and(
                    |(current_tmdb, current_imdb)| {
                        current_tmdb == *tmdb && current_imdb.as_ref() == imdb.as_ref()
                    },
                )
            }
            Some(MatchNfo::Tv(expected)) => crate::library::nfo::tv_hints(root, video, &mut budget)
                .is_ok_and(|current| &current == expected),
            None => true,
        };
        if !matches {
            return Err(failure("library_match_changed"));
        }
        Ok(())
    }
}
#[derive(Clone, Serialize, Deserialize)]
struct SavedPlan {
    plan: LibraryMatchPlan,
    policy_revision: String,
    metadata_url: String,
    accepted: HashMap<String, Accepted>,
}
#[derive(Clone)]
struct SearchResults {
    items: Vec<Media>,
    truncated: bool,
}
enum MatchMode {
    Review,
    Scan(AutoMatchScope),
}
fn valid_ids(ids: &[&str]) -> Result<()> {
    if ids.is_empty()
        || ids.len() > 50
        || ids.iter().any(|id| id.is_empty() || id.len() > 128)
        || ids.iter().collect::<HashSet<_>>().len() != ids.len()
    {
        return Err(failure("library_match_selection"));
    }
    Ok(())
}
fn normalize_selections(selections: &mut [LibraryMatchSelection]) -> Result<()> {
    valid_ids(
        &selections
            .iter()
            .map(|s| s.file_id.as_str())
            .collect::<Vec<_>>(),
    )?;
    for selection in selections.iter_mut() {
        if selection.media_id == 0
            || selection.episodes.len() > 500
            || selection.episodes.iter().any(|ep| *ep == 0 || *ep > 999)
            || selection.season.is_some_and(|s| s > 99)
        {
            return Err(failure("library_episodes"));
        }
        selection.episodes.sort_unstable();
        selection.episodes.dedup();
    }
    selections.sort_by(|a, b| a.file_id.cmp(&b.file_id));
    Ok(())
}
fn settings_match(settings: &Settings, saved: &SavedPlan) -> Result<()> {
    if library_root(&settings.library_path)? != Path::new(&saved.plan.root)
        || settings.language != saved.plan.language
        || settings.tmdb_url != saved.metadata_url
    {
        return Err(failure("library_match_changed"));
    }
    Ok(())
}
fn check_file(root: &Path, file: &LibraryFile) -> Result<()> {
    if file.availability != LibraryAvailability::Present
        || source_signature(&checked_file(root, Path::new(&file.path))?)? != file.signature
    {
        return Err(failure("library_match_changed"));
    }
    Ok(())
}

impl Engine {
    pub fn library_match_plans(&self) -> Result<Vec<LibraryMatchPlan>> {
        Ok(self
            .db
            .list::<SavedPlan>("library_match_plans")?
            .into_iter()
            .take(10)
            .map(|saved| saved.plan)
            .collect())
    }
    pub fn library_match_history(&self) -> Result<Vec<LibraryMatchResult>> {
        let mut history = self
            .db
            .list::<LibraryMatchResult>("library_match_results")?;
        history.sort_by(|a, b| {
            b.completed_at
                .cmp(&a.completed_at)
                .then_with(|| b.plan_id.cmp(&a.plan_id))
        });
        history.truncate(20);
        Ok(history)
    }
    pub fn discard_library_matches(&self, plan_id: &str) -> Result<()> {
        let _permit = self
            .organization_gate
            .try_acquire()
            .map_err(|_| failure("busy"))?;
        self.db.delete("library_match_plans", plan_id)?;
        self.emit("library", "Online match preview discarded");
        Ok(())
    }
}
