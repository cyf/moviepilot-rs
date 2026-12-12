//! A bounded, cancellable catalog read for one album recognition run.
use super::*;
use std::{
    collections::{HashMap, HashSet},
    future::Future,
    sync::atomic::{AtomicBool, Ordering},
};

pub(super) const RELEASE_INCLUDES: &str = "recordings+artist-credits+release-groups+isrcs+recording-level-rels+work-rels+work-level-rels+artist-rels";
const DETAIL_LIMIT: usize = 5;
const SEARCH_LIMIT: usize = 25;

#[derive(Clone, Debug, Default)]
pub(crate) struct BatchCatalogQuery {
    pub release_id: Option<String>,
    pub group_id: Option<String>,
    pub album: Option<String>,
    pub artist: Option<String>,
    pub titles: Vec<String>,
}

pub(super) struct RequestBudget<'a> {
    remaining: usize,
    deadline: Instant,
    flag: &'a AtomicBool,
}

fn exhausted() -> AppError {
    AppError::new(
        "music_recognition_budget",
        "Music identification reached its eight-request or 45-second catalog budget. Narrow the album evidence and try again.",
    )
}

impl<'a> RequestBudget<'a> {
    fn new(flag: &'a AtomicBool) -> Self {
        Self {
            remaining: 8,
            deadline: Instant::now() + Duration::from_secs(45),
            flag,
        }
    }

    fn check(&self) -> Result<()> {
        if self.flag.load(Ordering::Relaxed) {
            Err(AppError::new(
                "cancelled",
                "Music identification was cancelled.",
            ))
        } else if Instant::now() >= self.deadline {
            Err(exhausted())
        } else {
            Ok(())
        }
    }

    pub(super) fn available(&self) -> Result<()> {
        self.check()?;
        if self.remaining == 0 {
            return Err(exhausted());
        }
        Ok(())
    }

    pub(super) fn attempt(&mut self) -> Result<()> {
        self.available()?;
        self.remaining -= 1;
        Ok(())
    }
}

pub(super) async fn budgeted<T>(
    budget: Option<&RequestBudget<'_>>,
    future: impl Future<Output = Result<T>>,
) -> Result<T> {
    let Some(budget) = budget else {
        return future.await;
    };
    budget.check()?;
    let cancelled = async {
        while !budget.flag.load(Ordering::Relaxed) {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    };
    tokio::select! {
        biased;
        _ = cancelled => Err(AppError::new("cancelled", "Music identification was cancelled.")),
        _ = tokio::time::sleep_until(budget.deadline) => Err(exhausted()),
        result = future => {
            budget.check()?;
            result
        },
    }
}

fn text_hint(value: Option<&str>) -> Result<Option<String>> {
    let Some(value) = value else { return Ok(None) };
    let value = value.trim();
    if value.chars().count() > 200 || value.chars().any(char::is_control) {
        return Err(AppError::new(
            "music_recognition_query",
            "Music identification hints must contain at most 200 characters and no control characters.",
        ));
    }
    Ok((!value.is_empty()).then(|| value.to_owned()))
}

fn phrase(value: &str) -> String {
    format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
}

impl BatchCatalogQuery {
    fn normalized(&self) -> Result<Self> {
        if self.titles.len() > 100 {
            return Err(AppError::new(
                "music_recognition_query",
                "Select at most 100 tracks for album identification.",
            ));
        }
        let mut titles = Vec::new();
        let mut seen = HashSet::new();
        for title in &self.titles {
            if let Some(title) = text_hint(Some(title))? {
                let key = title
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .to_lowercase();
                if seen.insert(key) && titles.len() < 3 {
                    titles.push(title);
                }
            }
        }
        Ok(Self {
            release_id: self
                .release_id
                .as_deref()
                .map(crate::music::id)
                .transpose()?,
            group_id: self.group_id.as_deref().map(crate::music::id).transpose()?,
            album: text_hint(self.album.as_deref())?,
            artist: text_hint(self.artist.as_deref())?,
            titles,
        })
    }

    fn searches(&self) -> Vec<(&'static str, String)> {
        if let Some(group) = &self.group_id {
            return vec![("release", format!("rgid:{group}"))];
        }
        let mut queries = Vec::new();
        if let Some(album) = &self.album {
            if let Some(artist) = &self.artist {
                queries.push((
                    "release",
                    format!("release:{} AND artist:{}", phrase(album), phrase(artist)),
                ));
            }
            queries.push(("release", format!("release:{}", phrase(album))));
        }
        if !self.titles.is_empty() {
            let clauses = self
                .titles
                .iter()
                .map(|title| format!("recording:{}", phrase(title)))
                .collect::<Vec<_>>()
                .join(" OR ");
            let mut query = format!("({clauses})");
            if let Some(artist) = &self.artist {
                query.push_str(&format!(" AND artist:{}", phrase(artist)));
            }
            queries.push(("recording", query));
        }
        queries
    }
}

struct Candidate {
    id: String,
    score: u32,
    recordings: HashSet<String>,
}

fn score(value: &Value) -> Result<u32> {
    let Some(score) = value.get("score") else {
        return Ok(0);
    };
    score
        .as_u64()
        .and_then(|value| u32::try_from(value).ok())
        .or_else(|| score.as_str().and_then(|value| value.parse().ok()))
        .filter(|value| *value <= 100)
        .ok_or_else(|| response_error("MusicBrainz returned an invalid recognition score."))
}

fn merge(
    candidates: &mut Vec<Candidate>,
    indices: &mut HashMap<String, usize>,
    row: &Value,
    score: u32,
    recording: Option<&str>,
) -> Result<()> {
    let id = uuid(row, "id")?;
    let index = match indices.get(&id) {
        Some(index) => *index,
        None => {
            let index = candidates.len();
            indices.insert(id.clone(), index);
            candidates.push(Candidate {
                id,
                score,
                recordings: HashSet::new(),
            });
            index
        }
    };
    let candidate = &mut candidates[index];
    candidate.score = candidate.score.max(score);
    if let Some(recording) = recording {
        candidate.recordings.insert(recording.to_owned());
    }
    Ok(())
}

fn merge_search(
    candidates: &mut Vec<Candidate>,
    indices: &mut HashMap<String, usize>,
    path: &str,
    body: &Value,
) -> Result<()> {
    let key = if path == "release" {
        "releases"
    } else {
        "recordings"
    };
    let rows = body[key]
        .as_array()
        .filter(|rows| rows.len() <= SEARCH_LIMIT)
        .ok_or_else(|| response_error("MusicBrainz returned an invalid recognition search."))?;
    let total = count(body, "count")?;
    if total < rows.len() as u32
        || body
            .get("offset")
            .is_some_and(|offset| offset.as_u64() != Some(0))
    {
        return Err(response_error(
            "MusicBrainz returned an inconsistent recognition search page.",
        ));
    }
    for row in rows {
        if path == "release" {
            merge(candidates, indices, row, score(row)?, None)?;
        } else {
            let recording = uuid(row, "id")?;
            let releases = row["releases"]
                .as_array()
                .filter(|releases| releases.len() <= 1000)
                .ok_or_else(|| {
                    response_error("MusicBrainz returned invalid recording releases.")
                })?;
            for release in releases {
                merge(candidates, indices, release, score(row)?, Some(&recording))?;
            }
        }
    }
    Ok(())
}

impl MusicBrainz {
    /// Fetch every necessary detail before returning candidates. Callers must
    /// still establish a unique one-to-one match; result order is not identity.
    pub(crate) async fn recognition_editions(
        &self,
        query: &BatchCatalogQuery,
        flag: &AtomicBool,
    ) -> Result<Vec<MusicAlbumDetails>> {
        let mut budget = RequestBudget::new(flag);
        budget.check()?;
        let query = query.normalized()?;
        let mut candidates = Vec::new();
        if let Some(release_id) = &query.release_id {
            candidates.push(Candidate {
                id: release_id.clone(),
                score: 100,
                recordings: HashSet::new(),
            });
        } else {
            let mut indices = HashMap::new();
            for (path, query) in query.searches() {
                let body = self
                    .json_with_budget(
                        path,
                        &[
                            ("query", query),
                            ("limit", SEARCH_LIMIT.to_string()),
                            ("offset", "0".into()),
                            ("fmt", "json".into()),
                        ],
                        Some(&mut budget),
                    )
                    .await?;
                merge_search(&mut candidates, &mut indices, path, &body)?;
            }
            // Stable ties preserve search order only for the bounded fetch set.
            // The matching service must never break an identity tie by order.
            candidates.sort_by(|left, right| {
                (right.score / 5, right.recordings.len(), right.score).cmp(&(
                    left.score / 5,
                    left.recordings.len(),
                    left.score,
                ))
            });
            candidates.truncate(DETAIL_LIMIT);
        }
        let mut groups = HashMap::<String, Value>::new();
        let mut editions = HashMap::<String, MusicAlbumDetails>::new();
        let mut result = Vec::new();
        for candidate in candidates {
            if let Some(cached) = editions.get(&candidate.id) {
                result.push(cached.clone());
                continue;
            }
            let value = self
                .json_missing_with_budget(
                    &format!("release/{}", candidate.id),
                    &[("inc", RELEASE_INCLUDES.into()), ("fmt", "json".into())],
                    Some(&mut budget),
                )
                .await?;
            if uuid(&value, "id")? != candidate.id {
                return Err(response_error(
                    "MusicBrainz returned a different recognition release.",
                ));
            }
            let embedded = &value["release-group"];
            let group_id = uuid(embedded, "id")?;
            if query
                .group_id
                .as_ref()
                .is_some_and(|expected| expected != &group_id)
            {
                return Err(response_error(
                    "MusicBrainz returned a release for another album.",
                ));
            }
            let group = if let Some(cached) = groups.get(&group_id) {
                if embedded.get("title").is_some() && album(embedded)?.title != album(cached)?.title
                {
                    return Err(response_error(
                        "MusicBrainz returned inconsistent album facts.",
                    ));
                }
                cached.clone()
            } else {
                let group = if embedded.get("title").is_some() {
                    // Expanded group facts are authoritative; absent group
                    // artists remain unknown rather than borrowing edition credits.
                    album(embedded)?;
                    embedded.clone()
                } else {
                    self.json_missing_with_budget(
                        &format!("release-group/{group_id}"),
                        &[
                            ("inc", "artist-credits+releases".into()),
                            ("fmt", "json".into()),
                        ],
                        Some(&mut budget),
                    )
                    .await?
                };
                if uuid(&group, "id")? != group_id {
                    return Err(response_error(
                        "MusicBrainz returned a different recognition album.",
                    ));
                }
                groups.insert(group_id.clone(), group.clone());
                group
            };
            let details =
                parse_album_details(&group, &group_id, Some(candidate.id.clone()), Some(&value))?;
            editions.insert(candidate.id, details.clone());
            result.push(details);
        }
        budget.check()?;
        Ok(result)
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/providers/musicbrainz/recognition.rs"]
mod tests;
