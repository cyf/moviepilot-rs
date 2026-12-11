use super::*;

struct Sample {
    source: String,
    record_id: String,
    media: Media,
    date: i64,
}
fn date(value: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(value)
        .map(|d| d.timestamp_millis())
        .unwrap_or(0)
}
fn category(snapshot: Option<&ClassificationSnapshot>) -> String {
    snapshot
        .and_then(|s| s.effective.as_ref())
        .map(|s| s.category_id.clone())
        .unwrap_or_else(|| "__unclassified__".into())
}
impl Engine {
    pub async fn analyze_classification_impact(
        self: &Arc<Self>,
        request: ClassificationImpactRequest,
    ) -> Result<ClassificationImpact> {
        validate(&request.policy)?;
        if !(1..=200).contains(&request.limit) {
            return Err(failure("classification_impact_limit"));
        }
        self.check_classification_revision(&request.policy.revision)?;
        let _permit = self
            .organization_gate
            .try_acquire()
            .map_err(|_| failure("busy"))?;
        let mut job = self.job("classification_impact", "TMDB")?;
        let flag = Arc::new(AtomicBool::new(false));
        lock(&self.cancellations)?.insert(job.id.clone(), flag.clone());
        let operation = async {
            let settings = self.settings()?;
            let active = self.classification_library()?.state.policy;
            if active.revision != request.policy.revision {
                return Err(failure("classification_changed"));
            }
            let mut samples = vec![];
            let mut truncated = false;
            let mut scanned = 0;
            let mut skipped = 0;
            // A bounded window from each history is loaded before media deduplication.
            let bound = request.limit as usize * 2;
            {
                let mut items = self.db.list::<LibraryItem>("library")?;
                items.sort_by(|a, b| {
                    date(&b.added_at)
                        .cmp(&date(&a.added_at))
                        .then_with(|| b.id.cmp(&a.id))
                });
                if items.len() > bound {
                    truncated = true;
                }
                for item in items.into_iter().take(bound) {
                    scanned += 1;
                    samples.push(Sample {
                        source: "library".into(),
                        record_id: item.id,
                        media: item.media,
                        date: date(&item.added_at),
                    });
                }
            }
            {
                let mut items = self.db.list::<DownloadTask>("download_tasks")?;
                items.sort_by(|a, b| {
                    date(&b.created_at)
                        .cmp(&date(&a.created_at))
                        .then_with(|| b.id.cmp(&a.id))
                });
                if items.len() > bound {
                    truncated = true;
                }
                for item in items.into_iter().take(bound) {
                    scanned += 1;
                    if let Some(media) = item.media {
                        samples.push(Sample {
                            source: "download_tasks".into(),
                            record_id: item.id,
                            media,
                            date: date(&item.created_at),
                        });
                    } else {
                        skipped += 1;
                    }
                }
            }
            samples.sort_by(|a, b| {
                b.date
                    .cmp(&a.date)
                    .then_with(|| a.source.cmp(&b.source))
                    .then_with(|| a.record_id.cmp(&b.record_id))
            });
            let mut seen = HashSet::new();
            samples.retain(|sample| {
                let keep = seen.insert((
                    sample.media.provider,
                    sample.media.kind.clone(),
                    sample.media.id,
                ));
                if !keep {
                    skipped += 1;
                }
                keep
            });
            if samples.len() > request.limit as usize {
                truncated = true;
                skipped += (samples.len() - request.limit as usize) as u32;
                samples.truncate(request.limit as usize);
            }
            let mut result = ClassificationImpact {
                baseline_revision: active.revision.clone(),
                sampled_at: now(),
                scanned,
                skipped,
                truncated,
                compared: 0,
                changed: 0,
                partial: 0,
                degraded: 0,
                previous_categories: BTreeMap::new(),
                proposed_categories: BTreeMap::new(),
                groups: vec![],
                entries: vec![],
            };
            let mut cache = FactsCache {
                metadata: HashMap::new(),
                language: settings.language.clone(),
            };
            let mut groups: BTreeMap<String, ClassificationImpactGroup> = BTreeMap::new();
            let total = samples.len();
            for (index, sample) in samples.into_iter().enumerate() {
                cancel(&flag)?;
                let mut entry = ClassificationImpactEntry {
                    source: sample.source,
                    record_id: sample.record_id,
                    media: sample.media,
                    previous: None,
                    proposed: None,
                    changed_fields: vec![],
                    error: None,
                };
                let outcome: Result<()> = async {
                    entry.previous = cache
                        .snapshot(
                            self,
                            &entry.media,
                            &active,
                            None,
                            request.fetch_metadata,
                            &flag,
                        )
                        .await?;
                    entry.proposed = cache
                        .snapshot(
                            self,
                            &entry.media,
                            &request.policy,
                            None,
                            request.fetch_metadata,
                            &flag,
                        )
                        .await?;
                    entry.changed_fields =
                        changes(entry.previous.as_ref(), entry.proposed.as_ref());
                    Ok(())
                }
                .await;
                if let Err(error) = outcome {
                    if error.code == "cancelled" {
                        return Err(error);
                    }
                    entry.error = Some(error);
                } else {
                    let partial = entry
                        .previous
                        .as_ref()
                        .is_some_and(|s| !s.missing_fields.is_empty())
                        || entry
                            .proposed
                            .as_ref()
                            .is_some_and(|s| !s.missing_fields.is_empty());
                    let degraded = entry
                        .previous
                        .as_ref()
                        .is_none_or(|s| s.missing_fields.is_empty())
                        && entry
                            .proposed
                            .as_ref()
                            .is_some_and(|s| !s.missing_fields.is_empty());
                    result.compared += 1;
                    result.changed += u32::from(!entry.changed_fields.is_empty());
                    result.partial += u32::from(partial);
                    result.degraded += u32::from(degraded);
                    *result
                        .previous_categories
                        .entry(category(entry.previous.as_ref()))
                        .or_default() += 1;
                    *result
                        .proposed_categories
                        .entry(category(entry.proposed.as_ref()))
                        .or_default() += 1;
                    let group = groups.entry(entry.media.kind.clone()).or_insert_with(|| {
                        ClassificationImpactGroup {
                            kind: entry.media.kind.clone(),
                            sampled: 0,
                            changed: 0,
                            degraded: 0,
                        }
                    });
                    group.sampled += 1;
                    group.changed += u32::from(!entry.changed_fields.is_empty());
                    group.degraded += u32::from(degraded);
                }
                result.entries.push(entry);
                job.title = format!("{}/{}", index + 1, total);
                self.db.put("jobs", &job.id, &job)?;
                self.emit("jobs", &job.title);
            }
            cancel(&flag)?;
            self.check_classification_revision(&active.revision)?;
            let current = self.settings()?;
            if current.language != settings.language || current.tmdb_url != settings.tmdb_url {
                return Err(failure("classification_changed"));
            }
            result.groups = groups.into_values().collect();
            if serde_json::to_vec(&result)?.len() > 16 * 1024 * 1024 {
                return Err(failure("classification_impact_limit"));
            }
            Ok(result)
        };
        let result = tokio::time::timeout(Duration::from_secs(180), operation)
            .await
            .unwrap_or_else(|_| {
                Err(AppError::retryable(
                    "timeout",
                    "Classification impact analysis timed out. Reduce the sample size.",
                ))
            });
        lock(&self.cancellations)?.remove(&job.id);
        self.finish(job, &result.as_ref().map(|_| ()).map_err(Clone::clone))?;
        result
    }
}
