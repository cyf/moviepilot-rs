use super::*;
use crate::{
    models::{SiteConfig, SiteKind},
    vault::Vault,
};
use std::sync::Arc;
use tempfile::tempdir;

struct TestVault;
impl Vault for TestVault {
    fn get(&self, _: &str) -> Result<String> {
        Ok(String::new())
    }
    fn set(&self, _: &str, _: &str) -> Result<()> {
        Ok(())
    }
}

fn site(id: &str) -> Site {
    Site {
        config: SiteConfig {
            id: id.into(),
            name: format!("Site {id}"),
            ..SiteConfig::default()
        },
        revision: "revision".into(),
        credential_saved: false,
        last_checked: None,
        last_error: None,
        last_results: None,
        truncated: false,
    }
}

#[test]
fn lease_is_exclusive_and_an_expired_recovery_can_be_replaced() {
    assert_eq!(delay_seconds("success", 4), 0);
    assert_eq!(delay_seconds("rate_limited", 0), 900);
    assert_eq!(delay_seconds("rate_limited", 2), 3_600);
    assert_eq!(delay_seconds("timeout", 5), 7_200);
    let site = site("one");
    assert_eq!(site.config.kind, SiteKind::NexusPhp);
}

#[test]
fn engine_leases_are_exclusive_recover_after_completion_and_apply_cooldown() {
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault)).unwrap();
    let first = site("one");
    let other = site("two");
    let SiteSearchBudgetClaim::Acquired(lease) =
        engine.claim_site_search_budget(&first, "first").unwrap()
    else {
        panic!("first site should be available")
    };
    let SiteSearchBudgetClaim::Deferred(busy) =
        engine.claim_site_search_budget(&first, "second").unwrap()
    else {
        panic!("second claim should be deferred")
    };
    assert_eq!(busy.reason, SiteSearchDeferralReason::Busy);
    assert!(engine
        .site_search_budgets()
        .unwrap()
        .into_iter()
        .any(|status| status.site_id == "one" && status.busy));
    assert!(matches!(
        engine.claim_site_search_budget(&other, "second").unwrap(),
        SiteSearchBudgetClaim::Acquired(_)
    ));
    assert!(!engine
        .finish_site_search_budget(
            &SiteSearchLease {
                site_id: "one".into(),
                token: "wrong".into(),
            },
            "success",
            None,
        )
        .unwrap());
    assert!(engine
        .finish_site_search_budget(&lease, "success", None)
        .unwrap());
    let SiteSearchBudgetClaim::Acquired(failed) =
        engine.claim_site_search_budget(&first, "third").unwrap()
    else {
        panic!("completed lease should be reusable")
    };
    assert!(engine
        .finish_site_search_budget(&failed, "rate_limited", Some("HTTP 429"),)
        .unwrap());
    let SiteSearchBudgetClaim::Deferred(cooled) =
        engine.claim_site_search_budget(&first, "fourth").unwrap()
    else {
        panic!("rate-limited site should enter cooldown")
    };
    assert_eq!(cooled.reason, SiteSearchDeferralReason::Cooldown);
    let status = engine
        .site_search_budgets()
        .unwrap()
        .into_iter()
        .find(|status| status.site_id == "one")
        .unwrap();
    assert_eq!(status.consecutive_failures, 1);
    assert_eq!(status.last_outcome.as_deref(), Some("rate_limited"));
    assert_eq!(status.last_error.as_deref(), Some("HTTP 429"));
}

#[test]
fn expired_leases_are_reclaimed_and_success_recovers_one_failure_level() {
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(TestVault)).unwrap();
    let site = site("recover");
    let SiteSearchBudgetClaim::Acquired(first) =
        engine.claim_site_search_budget(&site, "first").unwrap()
    else {
        panic!("first lease")
    };
    let mut record: BudgetRecord = engine.db.get(COLLECTION, "recover").unwrap().unwrap();
    record.lease_expires_at = Utc::now().timestamp() - 1;
    record.consecutive_failures = 2;
    engine.db.put(COLLECTION, "recover", &record).unwrap();
    let SiteSearchBudgetClaim::Acquired(second) =
        engine.claim_site_search_budget(&site, "second").unwrap()
    else {
        panic!("expired lease should be recovered")
    };
    assert_ne!(first.token, second.token);
    assert!(engine
        .finish_site_search_budget(&second, "success", None)
        .unwrap());
    let status = engine
        .site_search_budgets()
        .unwrap()
        .into_iter()
        .find(|status| status.site_id == "recover")
        .unwrap();
    assert_eq!(status.consecutive_failures, 1);
    assert_eq!(status.success_streak, 1);
}
