use super::rules::{self, RuleSet};
use crate::{db::write_document, models::*, service::id, AppError, Engine, Result};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
struct RuleGuard {
    node_id: String,
    groups: Vec<String>,
    release: ReleaseRuleFacts,
    kind: Option<String>,
    priority: Option<ReleaseRulePriority>,
    #[serde(default)]
    classification_revision: Option<String>,
}

fn changed() -> AppError {
    AppError::new("rule_conditions_changed", "Release age or promotion conditions changed before submission. Search again or start a new workflow run.")
}

impl Engine {
    pub(crate) fn check_rules_now(
        &self,
        release: &Release,
        media: Option<&Media>,
        classification: Option<&ClassificationSnapshot>,
        groups: &[String],
        priority: Option<&ReleaseRulePriority>,
        custom_words: &[String],
    ) -> Result<()> {
        let rules = self.release_rules_with_words(groups, custom_words)?;
        let facts = rules::media_facts(release, media, classification);
        let decision = rules.evaluate(&facts, media.map(|v| v.kind.as_str()))?;
        if !decision.matches || decision.priority.as_ref() != priority {
            return Err(changed());
        }
        Ok(())
    }
    pub(crate) fn record_workflow_rule_guard(
        &self,
        run: &str,
        node_id: &str,
        resource: &WorkflowResource,
        groups: &[String],
        rules: &RuleSet,
        classification: Option<&crate::classification::PreparedClassification>,
    ) -> Result<()> {
        if groups.is_empty() {
            return Ok(());
        }
        let key = format!("{run}:{}", resource.id);
        let mut guards: Vec<RuleGuard> = self
            .db
            .get("workflow_rule_guards", &key)?
            .unwrap_or_default();
        let media = classification
            .and_then(|v| v.media.as_ref())
            .or(resource.media.as_ref());
        let facts = rules::media_facts(
            &resource.release,
            media,
            classification.and_then(|v| v.snapshot.as_ref()),
        );
        let kind = resource.media.as_ref().map(|v| v.kind.clone());
        let decision = rules.evaluate(&facts, kind.as_deref())?;
        if !decision.matches {
            return Err(changed());
        }
        guards.retain(|guard| guard.node_id != node_id);
        guards.push(RuleGuard {
            node_id: node_id.into(),
            groups: groups.to_vec(),
            release: facts,
            kind,
            priority: decision.priority,
            classification_revision: classification.map(|v| v.revision.clone()),
        });
        self.db.put("workflow_rule_guards", &key, &guards)
    }
    pub(crate) fn check_workflow_rule_guards(
        &self,
        run: &str,
        node_id: &str,
        resource: &str,
    ) -> Result<()> {
        let guards: Vec<RuleGuard> = self
            .db
            .get("workflow_rule_guards", &format!("{run}:{resource}"))?
            .unwrap_or_default();
        if guards.is_empty() {
            return Ok(());
        }
        let run: WorkflowRun = self.db.get("workflow_runs", run)?.ok_or_else(changed)?;
        let ancestors = crate::workflows::ancestors(&run.definition, node_id);
        for guard in guards {
            if !ancestors.contains(&guard.node_id) {
                continue;
            }
            if let Some(revision) = &guard.classification_revision {
                self.check_classification_revision(revision)?;
            }
            let decision = self
                .release_rules(&guard.groups)?
                .evaluate(&guard.release, guard.kind.as_deref())?;
            if !decision.matches || decision.priority != guard.priority {
                return Err(changed());
            }
        }
        Ok(())
    }
    pub fn release_rule_library(&self) -> Result<ReleaseRuleLibrary> {
        let catalog: ReleaseRuleCatalog =
            self.db.get("release_rules", "catalog")?.unwrap_or_default();
        let builtins = rules::builtins();
        Ok(ReleaseRuleLibrary { catalog, builtins })
    }
    pub fn save_release_rule_catalog(
        &self,
        mut catalog: ReleaseRuleCatalog,
    ) -> Result<ReleaseRuleCatalog> {
        RuleSet::new(&catalog, &[])?;
        let policy = self.classification_library()?.state.policy;
        for group in &catalog.groups {
            rules::validate_category(group, &policy)?;
        }
        self.db.write_once(|tx| {
            let previous: ReleaseRuleCatalog =
                tx.get("release_rules", "catalog")?.unwrap_or_default();
            if previous.revision != catalog.revision {
                return Err(AppError::new(
                    "rule_catalog_changed",
                    "Release rules changed. Reload the catalog and review your edits.",
                ));
            }
            catalog.revision = id();
            write_document(tx, "release_rules", "catalog", &catalog)?;
            Ok(())
        })?;
        self.emit("release_rules", "Release rules saved");
        Ok(catalog)
    }
    pub(crate) fn release_rules(&self, ids: &[String]) -> Result<RuleSet> {
        self.release_rules_with_words(ids, &[])
    }
    pub(crate) fn release_rules_with_words(
        &self,
        ids: &[String],
        words: &[String],
    ) -> Result<RuleSet> {
        let rules = RuleSet::new(&self.release_rule_library()?.catalog, ids)?
            .with_words(self.recognition_words(words)?)?;
        rules.validate_categories(&self.classification_library()?.state.policy)?;
        Ok(rules)
    }
    pub(crate) fn check_rule_revision(&self, revision: Option<&str>) -> Result<()> {
        if let Some(revision) = revision {
            if rules::effective_revision(&self.release_rule_library()?.catalog.revision) != revision
            {
                return Err(AppError::new(
                    "rule_catalog_changed",
                    "Release rules changed before submission. Run the search or workflow again.",
                ));
            }
        }
        Ok(())
    }
    pub(crate) fn pin_workflow_rule_revision(
        &self,
        run_id: &str,
        revision: Option<&str>,
    ) -> Result<Option<String>> {
        let pinned = self.db.write_once(|tx| {
            let previous: Option<String> = tx.get("workflow_rule_revisions", run_id)?;
            if previous
                .as_deref()
                .zip(revision)
                .is_some_and(|(a, b)| a != b)
            {
                return Err(AppError::new(
                    "rule_catalog_changed",
                    "Release rules changed during this workflow. Start a new run.",
                ));
            }
            let pinned = previous.or_else(|| revision.map(str::to_owned));
            if let Some(pinned) = &pinned {
                write_document(tx, "workflow_rule_revisions", run_id, pinned)?;
            }
            Ok(pinned)
        })?;
        self.check_rule_revision(pinned.as_deref())?;
        Ok(pinned)
    }
}
