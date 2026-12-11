use super::*;
use crate::{db::WriteTxn, library::inventory_key};

const BATCH_SIZE: usize = 8;
const MATCH_COOLDOWN_SECONDS: i64 = 300;

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct AutoMatchScope {
    pub(super) movies: bool,
    pub(super) tv: bool,
}

impl From<&Settings> for AutoMatchScope {
    fn from(settings: &Settings) -> Self {
        Self {
            movies: settings.library_auto_match_movies,
            tv: settings.library_auto_match_tv,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Cursor {
    root: String,
    #[serde(default)]
    scope: AutoMatchScope,
    after: Option<String>,
    retry_at: i64,
}

pub(super) struct AutoMatchBatch {
    report: LibraryScanReport,
    next: Cursor,
}

impl AutoMatchBatch {
    pub(super) fn verify(&self, settings: &Settings, tx: &WriteTxn) -> Result<()> {
        let current: Option<LibraryScanReport> = tx.get("library_scan", "latest")?;
        if AutoMatchScope::from(settings) != self.next.scope
            || current.is_none_or(|report| {
                report.root != self.report.root || report.scanned_at != self.report.scanned_at
            })
        {
            return Err(failure("library_match_changed"));
        }
        Ok(())
    }

    pub(super) fn commit(mut self, tx: &mut WriteTxn, count: usize, job_id: &str) -> Result<()> {
        self.report.unidentified -= u32::try_from(count).map_err(|_| failure("internal"))?;
        tx.put("library_scan", "online_cursor", &self.next)?;
        tx.put("library_scan", "latest", &self.report)?;
        tx.put("job_results", job_id, &self.report)
    }
}

impl Engine {
    pub(in crate::library) async fn match_scanned_media(
        self: &Arc<Self>,
        report: &LibraryScanReport,
        files: Vec<LibraryFile>,
        job: &mut Job,
        flag: &Arc<AtomicBool>,
    ) -> Result<u32> {
        let _permit = self
            .organization_gate
            .try_acquire()
            .map_err(|_| failure("busy"))?;
        let scope = AutoMatchScope::from(&self.settings()?);
        if !scope.movies && !scope.tv {
            return Ok(0);
        }
        cancel(flag)?;
        let time = chrono::Utc::now().timestamp();
        let cursor: Option<Cursor> = self.db.get("library_scan", "online_cursor")?;
        let cursor = cursor.filter(|cursor| cursor.root == report.root && cursor.scope == scope);
        if cursor.as_ref().is_some_and(|cursor| time < cursor.retry_at) {
            return Ok(0);
        }
        let after = cursor.as_ref().and_then(|cursor| cursor.after.as_deref());
        let root_key = crate::library::path_key(Path::new(&report.root));
        let registered = self
            .db
            .list::<LibraryItem>("library")?
            .into_iter()
            .map(|item| inventory_key(Path::new(&item.path), &root_key))
            .collect::<HashSet<_>>();
        let mut candidates = files
            .into_iter()
            .filter(|file| {
                file.availability == LibraryAvailability::Present
                    && file.library_item_id.is_none()
                    && after.is_none_or(|after| file.path.as_str() > after)
                    && !registered.contains(&inventory_key(Path::new(&file.path), &root_key))
            })
            .peekable();
        let mut last_path = None;
        let requests: Vec<_> = candidates
            .by_ref()
            .take(BATCH_SIZE)
            .map(|file| {
                last_path = Some(file.path);
                LibraryMatchRequest {
                    file_id: file.id,
                    kind: None,
                    query: None,
                }
            })
            .collect();
        let more = candidates.peek().is_some();
        let next = Cursor {
            root: report.root.clone(),
            scope,
            after: if more { last_path } else { None },
            retry_at: if more {
                0
            } else {
                time + MATCH_COOLDOWN_SECONDS
            },
        };
        if requests.is_empty() {
            self.db.put("library_scan", "online_cursor", &next)?;
            return Ok(0);
        }
        let result = tokio::time::timeout(
            Duration::from_secs(45),
            self.collect_library_matches(requests, job, flag, MatchMode::Scan(scope)),
        )
        .await;
        let saved = match result {
            Ok(result) => result?,
            Err(_) => return Err(AppError::retryable("timeout", "Online matching timed out.")),
        };
        let mut selections = saved
            .plan
            .entries
            .iter()
            .filter_map(|entry| {
                Some(LibraryMatchSelection {
                    file_id: entry.file_id.clone(),
                    media_id: entry.recommended_id?,
                    season: entry.season,
                    episodes: entry.episodes.clone(),
                })
            })
            .collect::<Vec<_>>();
        if !selections.is_empty() {
            normalize_selections(&mut selections)?;
        }
        let batch = AutoMatchBatch {
            report: report.clone(),
            next,
        };
        let result = self
            .apply_library_matches(saved, selections, job, flag, Some(batch))
            .await?;
        u32::try_from(result.items.len()).map_err(|_| failure("internal"))
    }
}
