use moviepilot_core::{
    filters::rules::{self, RuleSet},
    models::*,
    vault::Vault,
    AppError, Engine, Result,
};
use serde_json::json;
use std::sync::Arc;

fn catalog(expressions: &[&str]) -> ReleaseRuleCatalog {
    ReleaseRuleCatalog {
        revision: "first".into(),
        groups: expressions
            .iter()
            .enumerate()
            .map(|(i, expression)| ReleaseRuleGroup {
                id: format!("g{i}"),
                name: format!("Group {i}"),
                expression: (*expression).into(),
                media_kind: None,
                category_id: None,
            })
            .collect(),
        ..Default::default()
    }
}
fn facts(title: &str) -> ReleaseRuleFacts {
    ReleaseRuleFacts {
        title: title.into(),
        size: 1048576.0,
        seeders: 10,
        ..Default::default()
    }
}
fn decide(catalog: &ReleaseRuleCatalog, ids: &[&str], title: &str) -> ReleaseRuleDecision {
    RuleSet::new(
        catalog,
        &ids.iter().map(|s| (*s).into()).collect::<Vec<_>>(),
    )
    .unwrap()
    .evaluate(&facts(title), Some("movie"))
    .unwrap()
}

#[test]
fn upstream_builtins_cover_video_audio_subtitles_and_original_language_shortcuts() {
    let cases = [
        ("BLU", "Film.COMPLETE.UHD.BluRay.HEVC"),
        ("4K", "Film.x2160"),
        ("1080P", "Film.x1080"),
        ("720P", "Film.720i"),
        ("CNSUB", "Film.简繁"),
        ("GZ", "Film.官组"),
        ("SPECSUB", "Film.特效"),
        ("BLURAY", "Film.BluRay"),
        ("UHD", "Film.UltraHD"),
        ("H265", "Film.HEVC"),
        ("H264", "Film.AVC"),
        ("DOLBY", "Film.杜比视界"),
        ("ATMOS", "Film.杜比全景聲"),
        ("HDR", "Film.HDRVivid"),
        ("SDR", "Film.SDR."),
        ("REMUX", "Film.Remux"),
        ("WEBDL", "Film.WEBRip"),
        ("CNVOI", "Film.國語"),
        ("HKVOI", "Film.粤语"),
        ("60FPS", "Film.60帧"),
        ("3D", "Film.3D"),
        ("HIRES", "Music.24bit"),
        ("LOSSLESS", "Music.无损"),
        ("FLAC", "Music.FLAC"),
        ("ALAC", "Music.ALAC"),
        ("APE", "Music.APE"),
        ("WAV", "Music.WAVE"),
        ("DSD", "Music.DSD256"),
        ("MP3", "Music.MP3"),
        ("AAC", "Music.M4A"),
        ("OPUS", "Music.OPUS"),
        ("BITRATE320", "Music.320kbps"),
        ("BITRATE256", "Music.256k"),
        ("BITRATE192", "Music.192 kbit/s"),
        ("PROPER", "Film.Repack"),
    ];
    for (id, sample) in cases {
        let c = catalog(&[id]);
        assert!(decide(&c, &["g0"], sample).matches, "{id}: {sample}");
        assert!(!decide(&c, &["g0"], "Unmarked release").matches, "{id}");
    }
    assert!(
        !decide(
            &catalog(&["BLU"]),
            &["g0"],
            "Film.COMPLETE.BluRay.AVC.Remux"
        )
        .matches
    );
    assert!(!decide(&catalog(&["APE"]), &["g0"], "APEman").matches);
    assert!(!decide(&catalog(&["CNSUB"]), &["g0"], "Film.10 GB").matches);
    let c = catalog(&["CNSUB & CNVOI"]);
    let rules = RuleSet::new(&c, &["g0".into()]).unwrap();
    let mut f = facts("Unmarked release");
    f.original_language = Some("ZH".into());
    assert!(rules.evaluate(&f, Some("movie")).unwrap().matches);
    f.original_language = Some("cn".into());
    assert!(!rules.evaluate(&f, Some("movie")).unwrap().matches);
    assert!(
        RuleSet::new(&catalog(&["CNSUB"]), &["g0".into()])
            .unwrap()
            .evaluate(&f, None)
            .unwrap()
            .matches
    );
    let mut country = catalog(&["CN"]);
    country.rules.push(ReleaseRule {
        id: "CN".into(),
        name: "China".into(),
        required: "MandarinOnlyMarker".into(),
        origin_countries: vec!["CN".into(), "HK".into()],
        ..Default::default()
    });
    let rules = RuleSet::new(&country, &["g0".into()]).unwrap();
    f.original_language = None;
    f.title = "Unmarked release".into();
    assert!(!rules.evaluate(&f, Some("movie")).unwrap().matches);
    f.origin_countries = vec!["cn".into()];
    assert!(rules.evaluate(&f, Some("movie")).unwrap().matches);
    f.origin_countries = vec!["US".into()];
    assert!(!rules.evaluate(&f, Some("movie")).unwrap().matches);
    let rules = RuleSet::new(&catalog(&["GZ"]), &["g0".into()]).unwrap();
    f.title = "Film.官组".into();
    f.origin_countries.clear();
    f.labels = vec!["Other".into()];
    assert!(!rules.evaluate(&f, None).unwrap().matches);
    f.labels.clear();
    assert!(rules.evaluate(&f, None).unwrap().matches);
}

#[test]
fn promotion_and_age_rules_use_exact_known_facts_inclusive_bounds_and_a_stable_instant() {
    let now = chrono::DateTime::parse_from_rfc3339("2026-10-22T08:00:00Z")
        .unwrap()
        .to_utc();
    let mut c = catalog(&["FREE & aged"]);
    c.rules.push(ReleaseRule {
        id: "aged".into(),
        name: "Aged".into(),
        min_age_minutes: Some(60.),
        max_age_minutes: Some(120.),
        ..Default::default()
    });
    let rules = RuleSet::new(&c, &["g0".into()]).unwrap();
    let mut f = facts("Film.1080p");
    f.attributes = ReleaseAttributes {
        published_at: Some("2026-10-22T15:00:00+08:00".into()),
        download_volume_factor: Some(0.),
        promotion_expires_at: Some("2026-10-22T08:01:00Z".into()),
        ..Default::default()
    };
    assert!(rules.evaluate_at(&f, None, now).unwrap().matches);
    for published in [
        "2026-10-22T06:00:00Z",
        "2026-10-22T07:00:00Z",
        "2026-10-22T05:59:01Z",
    ] {
        f.attributes.published_at = Some(published.into());
        assert!(rules.evaluate_at(&f, None, now).unwrap().matches);
    }
    for published in [
        None,
        Some("2026-10-22T05:59:00Z"),
        Some("2026-10-22T07:00:01Z"),
        Some("2026-10-22T09:00:00Z"),
    ] {
        f.attributes.published_at = published.map(str::to_owned);
        assert!(!rules.evaluate_at(&f, None, now).unwrap().matches);
    }
    f.attributes.published_at = Some("2026-10-22T07:00:00Z".into());
    for factor in [None, Some(0.5), Some(1.)] {
        f.attributes.download_volume_factor = factor;
        assert!(!rules.evaluate_at(&f, None, now).unwrap().matches);
    }
    f.attributes.download_volume_factor = Some(0.);
    assert!(
        !rules
            .evaluate_at(&f, None, now + chrono::Duration::minutes(1))
            .unwrap()
            .matches
    );
    f.attributes.promotion_expires_at = None;
    assert!(
        rules
            .evaluate_at(&f, None, now + chrono::Duration::minutes(1))
            .unwrap()
            .matches
    );
    // Preview snapshots cannot substitute a caller-selected clock.
    f.evaluated_at = Some("1990-01-01T00:00:00Z".into());
    assert!(rules.evaluate_at(&f, None, now).unwrap().matches);
    f.attributes.published_at = Some("2026-10-22 07:00:00".into());
    assert_eq!(
        rules.evaluate_at(&f, None, now).unwrap_err().code,
        "rule_catalog"
    );
    for (min, max, factor) in [
        (Some(-1.), None, None),
        (Some(2.), Some(1.), None),
        (None, None, Some(-0.5)),
        (None, None, Some(f64::INFINITY)),
    ] {
        c.rules[0].min_age_minutes = min;
        c.rules[0].max_age_minutes = max;
        c.rules[0].download_volume_factor = factor;
        assert!(RuleSet::new(&c, &[]).is_err());
    }
}

#[test]
fn new_builtin_ids_preserve_custom_overrides_and_engine_versions_pin_workflow_semantics() {
    let mut c = catalog(&["FREE"]);
    c.rules.push(ReleaseRule {
        id: "FREE".into(),
        name: "Existing custom FREE".into(),
        required: "special".into(),
        ..Default::default()
    });
    assert!(decide(&c, &["g0"], "special").matches);
    assert!(!decide(&c, &["g0"], "Film.1080p").matches);
    let rules = RuleSet::new(&c, &["g0".into()]).unwrap();
    assert_ne!(rules.revision(), Some(c.revision.as_str()));
    assert_eq!(
        rules.revision(),
        Some(rules::effective_revision(&c.revision).as_str())
    );
    c.rules.push(c.rules[0].clone());
    assert_eq!(RuleSet::new(&c, &[]).err().unwrap().code, "rule_catalog");
}

#[test]
fn expressions_use_boolean_precedence_and_first_matching_priority_level() {
    let c = catalog(&["REMUX | WEBDL & H265 > 1080P & !HDR > 720P"]);
    for (title, level) in [
        ("1080p REMUX H264", Some(1)),
        ("WEB-DL H264 1080p", Some(2)),
        ("WEB-DL H265 HDR", Some(1)),
        ("720p HDR", Some(3)),
        ("1080p HDR", None),
    ] {
        let result = decide(&c, &["g0"], title);
        assert_eq!(result.matches, level.is_some(), "{title}");
        assert_eq!(result.groups[0].level, level);
        assert_eq!(result.priority.map(|p| p.score), level.map(|n| 101 - n));
    }
    let c = catalog(&["(REMUX | WEBDL) & H265"]);
    assert!(!decide(&c, &["g0"], "REMUX H264").matches);
    assert!(decide(&c, &["g0"], "REMUX H265").matches);
}

#[test]
fn group_intersection_and_order_match_upstream_and_media_restrictions_skip_unknown_context() {
    let mut c = catalog(&["REMUX > WEBDL", "H265 > H264"]);
    assert_eq!(
        decide(&c, &["g0", "g1"], "REMUX H264")
            .priority
            .unwrap()
            .score,
        99
    );
    assert_eq!(
        decide(&c, &["g1", "g0"], "REMUX H264")
            .priority
            .unwrap()
            .score,
        100
    );
    assert!(!decide(&c, &["g0", "g1"], "REMUX").matches);
    c.groups[1].media_kind = Some("tv".into());
    let result = decide(&c, &["g0", "g1"], "REMUX");
    assert!(result.matches);
    assert!(!result.groups[1].applied);
    let rules = RuleSet::new(&c, &["g1".into()]).unwrap();
    let result = rules.evaluate(&facts("REMUX"), None).unwrap();
    assert!(result.matches && result.priority.is_none() && !result.groups[0].applied);
    assert!(!rules.evaluate(&facts("REMUX"), Some("tv")).unwrap().matches);
}

#[test]
fn custom_rules_select_fields_fallback_and_apply_inclusive_per_episode_size_and_seeders() {
    let mut c = catalog(&["dual"]);
    c.rules.push(ReleaseRule {
        id: "dual".into(),
        name: "双语".into(),
        required: "国语|中字".into(),
        excluded: "加长版".into(),
        fields: vec![ReleaseMatchField::Labels],
        min_seeders: 10,
        min_size_mib: Some(50.0),
        max_size_mib: Some(100.0),
        ..Default::default()
    });
    let rules = RuleSet::new(&c, &["g0".into()]).unwrap();
    let mut f = facts("A.Show.S01E01-E02.1080p.国语");
    f.size = 100.0 * 1048576.0;
    assert!(rules.evaluate(&f, Some("tv")).unwrap().matches);
    f.labels = vec!["English".into()];
    assert!(!rules.evaluate(&f, Some("tv")).unwrap().matches);
    f.labels = vec!["中字".into()];
    f.description = "加长版".into();
    assert!(rules.evaluate(&f, Some("tv")).unwrap().matches);
    f.size = 200.0 * 1048576.0;
    assert!(rules.evaluate(&f, Some("tv")).unwrap().matches);
    f.size += 1.0;
    assert!(!rules.evaluate(&f, Some("tv")).unwrap().matches);
    f.size = 100.0 * 1048576.0;
    f.seeders = 9;
    assert!(!rules.evaluate(&f, Some("tv")).unwrap().matches);
}

#[test]
fn invalid_and_oversized_catalogs_and_expressions_fail_without_widening_selection() {
    for expression in [
        "",
        "1080P &",
        "1080P || 4K",
        "1080P 4K",
        "(1080P",
        "1080P > > 4K",
        "1080P / 4K",
        "1080P & ()",
    ] {
        assert_eq!(
            RuleSet::new(&catalog(&[expression]), &[])
                .err()
                .unwrap()
                .code,
            "rule_expression",
            "{expression}"
        );
    }
    for expression in [
        format!("{}1080P{}", "(".repeat(18), ")".repeat(18)),
        "!".repeat(18) + "1080P",
        vec!["1080P"; 33].join(">"),
        vec!["1080P"; 130].join("&"),
        " ".repeat(4097),
    ] {
        assert_eq!(
            RuleSet::new(&catalog(&[&expression]), &[])
                .err()
                .unwrap()
                .code,
            "rule_expression"
        );
    }
    assert_eq!(
        RuleSet::new(&catalog(&["MISSING"]), &[])
            .err()
            .unwrap()
            .code,
        "rule_reference"
    );
    let c = catalog(&["1080P"]);
    assert_eq!(
        RuleSet::new(&c, &["deleted".into()]).err().unwrap().code,
        "rule_group_missing"
    );
    assert_eq!(
        RuleSet::new(&c, &["g0".into(), "g0".into()])
            .err()
            .unwrap()
            .code,
        "rule_selection"
    );
    let mut c = catalog(&["1080P"]);
    c.rules.push(ReleaseRule {
        id: "1080P".into(),
        name: "Collision".into(),
        ..Default::default()
    });
    assert!(RuleSet::new(&c, &[]).is_ok());
    c.rules[0].id = "custom".into();
    c.rules[0].min_size_mib = Some(20.);
    c.rules[0].max_size_mib = Some(10.);
    assert_eq!(RuleSet::new(&c, &[]).err().unwrap().code, "rule_catalog");
    c.rules[0].min_size_mib = None;
    c.rules[0].required = "[".into();
    assert_eq!(
        RuleSet::new(&c, &[]).err().unwrap().code,
        "filter_required_regex"
    );
}

#[test]
fn runtime_errors_cannot_hide_behind_boolean_short_circuits_or_earlier_levels() {
    let mut c = catalog(&["1080P > bad"]);
    c.rules.push(ReleaseRule {
        id: "bad".into(),
        name: "Expensive".into(),
        required: r"(a+)\1+$".into(),
        ..Default::default()
    });
    let rules = RuleSet::new(&c, &["g0".into()]).unwrap();
    assert_eq!(
        rules
            .evaluate(
                &facts(&format!("1080p {}!", "a".repeat(1000))),
                Some("movie")
            )
            .unwrap_err()
            .code,
        "filter_match_limit"
    );
}

#[test]
fn fingerprint_tracks_only_selected_definitions_and_order_and_legacy_records_keep_quality_fallback()
{
    let mut c = catalog(&["1080P > 4K", "WEBDL"]);
    let priority = decide(&c, &["g0"], "1080p").priority.unwrap();
    c.revision = "changed".into();
    c.groups[1].expression = "REMUX".into();
    assert_eq!(
        priority.fingerprint,
        decide(&c, &["g0"], "1080p").priority.unwrap().fingerprint
    );
    c.groups[0].expression = "4K > 1080P".into();
    assert_ne!(
        priority.fingerprint,
        decide(&c, &["g0"], "1080p").priority.unwrap().fingerprint
    );
    let mut a = moviepilot_core::recognize::recognize("A.Film.1080p");
    a.rule_priority = Some(priority);
    let b = moviepilot_core::recognize::recognize("A.Film.2160p");
    assert!(rules::compare(&a, &b).is_lt());
    let legacy: QualityPolicy = serde_json::from_value(json!({"allow_upgrades":true})).unwrap();
    assert!(legacy.rule_groups.is_empty());
    assert!(WorkflowResourceFilter::default().rule_groups.is_empty());
    assert!(WorkflowDownloadPolicy::default().rule_groups.is_empty());
}

struct NoVault;
#[test]
fn category_scopes_use_exact_effective_ids_and_preserve_ordered_intersection() {
    let mut c = catalog(&["WEBDL", "H265 > H264", "4K"]);
    c.groups[1].media_kind = Some("movie".into());
    c.groups[1].category_id = Some("animation".into());
    c.groups[2].media_kind = Some("tv".into());
    c.groups[2].category_id = Some("series".into());
    let rules = RuleSet::new(&c, &["g0".into(), "g1".into(), "g2".into()]).unwrap();
    let mut f = facts("A.Film.1080p.WEB-DL.H264");
    f.category_id = Some("animation".into());
    let accepted = rules.evaluate(&f, Some("movie")).unwrap();
    assert!(accepted.matches);
    assert_eq!(accepted.priority.unwrap().score, 99);
    assert_eq!(
        accepted
            .groups
            .iter()
            .map(|v| v.applied)
            .collect::<Vec<_>>(),
        [true, true, false]
    );
    f.title = "A.Film.1080p.WEB-DL".into();
    assert!(!rules.evaluate(&f, Some("movie")).unwrap().matches);
    for category in [None, Some("Animation"), Some("other")] {
        f.category_id = category.map(str::to_owned);
        let decision = rules.evaluate(&f, Some("movie")).unwrap();
        assert!(decision.matches);
        assert!(!decision.groups[1].applied);
        assert_eq!(decision.priority.unwrap().score, 100);
    }
    f.category_id = Some("animation".into());
    assert!(!rules.evaluate(&f, None).unwrap().groups[1].applied);
    c.groups[1].media_kind = None;
    assert_eq!(RuleSet::new(&c, &[]).err().unwrap().code, "rule_catalog");
    c.groups[1].media_kind = Some("movie".into());
    c.groups[1].category_id = Some("../animation".into());
    assert_eq!(RuleSet::new(&c, &[]).err().unwrap().code, "rule_catalog");
    let legacy: ReleaseRuleGroup =
        serde_json::from_value(json!({"id":"legacy","name":"Legacy","expression":"1080P"}))
            .unwrap();
    assert!(legacy.category_id.is_none());
    let legacy: ReleaseRuleFacts = serde_json::from_value(json!({"title":"Legacy"})).unwrap();
    assert!(legacy.category_id.is_none());
}

#[test]
fn category_references_must_exist_and_remain_compatible_when_saving_policies() {
    let root = tempfile::tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(NoVault)).unwrap();
    let mut c = catalog(&["1080P"]);
    c.revision.clear();
    c.groups[0].media_kind = Some("movie".into());
    c.groups[0].category_id = Some("animation".into());
    assert_eq!(
        engine
            .save_release_rule_catalog(c.clone())
            .unwrap_err()
            .code,
        "rule_category_missing"
    );
    let mut policy = ClassificationPolicy {
        categories: vec![ClassificationCategory {
            id: "animation".into(),
            name: "Animation".into(),
            media_kind: "movie".into(),
            enabled: true,
            path: vec!["Animation".into()],
            labels: vec![],
        }],
        ..Default::default()
    };
    engine.save_classification_policy(policy.clone()).unwrap();
    let saved = engine.save_release_rule_catalog(c).unwrap();
    let mut wrong_kind = saved.clone();
    wrong_kind.groups[0].media_kind = Some("tv".into());
    assert_eq!(
        engine
            .save_release_rule_catalog(wrong_kind)
            .unwrap_err()
            .code,
        "rule_category_missing"
    );
    policy = engine.classification_library().unwrap().state.policy;
    policy.categories[0].enabled = false;
    engine.save_classification_policy(policy).unwrap();
    assert_eq!(
        engine.save_release_rule_catalog(saved).unwrap_err().code,
        "rule_category_missing"
    );
}

#[test]
fn priority_upgrades_preserve_cutoffs_pending_deduplication_and_complete_season_quality() {
    use moviepilot_core::{automation, recognize};
    let mut sub: Subscription = serde_json::from_value(json!({"id":"tv:42:1","media":{"id":42,"kind":"tv","title":"A Show","original_title":"A Show","year":"2026","overview":"","poster":null,"backdrop":null,"rating":8},"query":"A Show","min_seeders":1,"required":"","excluded":"","interval_minutes":60,"enabled":true,"last_run":null,"season":1,"start_episode":1,"end_episode":2})).unwrap();
    sub.quality.allow_upgrades = true;
    let mut old = recognize::recognize("A.Show.S01E01E02.2160p.H264");
    old.rule_priority = Some(ReleaseRulePriority {
        fingerprint: "same-policy".into(),
        catalog_revision: "first".into(),
        score: 99,
    });
    let mut candidate = recognize::recognize("A.Show.S01E01E02.1080p.H265");
    candidate.rule_priority = Some(ReleaseRulePriority {
        fingerprint: "same-policy".into(),
        catalog_revision: "second".into(),
        score: 100,
    });
    let scope = automation::scope(&sub, &candidate).unwrap();
    let mut records = vec![SubscriptionAcquisition {
        episode_group: None,
        id: "old".into(),
        subscription_id: sub.id.clone(),
        media_id: 42,
        media_kind: "tv".into(),
        release_id: "old".into(),
        release_title: "A Show".into(),
        scope: scope.clone(),
        recognition: old,
        state: AcquisitionState::Submitted,
        error_code: None,
        created_at: "2026-10-20T00:00:00Z".into(),
        download_task_id: None,
    }];
    assert!(automation::eligible(&sub, &candidate, &scope, &records));
    sub.quality.upgrade_until = 2160;
    assert!(!automation::eligible(&sub, &candidate, &scope, &records));
    sub.quality.upgrade_until = 0;
    sub.quality.full_season_upgrades = true;
    assert!(!automation::eligible(&sub, &candidate, &scope, &records));
    sub.quality.full_season_upgrades = false;
    records[0].state = AcquisitionState::Uncertain;
    assert!(!automation::eligible(&sub, &candidate, &scope, &records));
    records[0].state = AcquisitionState::Submitted;
    records[0].recognition.rule_priority = None;
    assert!(!automation::eligible(&sub, &candidate, &scope, &records));
}

impl Vault for NoVault {
    fn get(&self, _: &str) -> Result<String> {
        Err(AppError::new("credentials", "Not configured"))
    }
    fn set(&self, _: &str, _: &str) -> Result<()> {
        panic!("Rule catalogs must not touch credentials")
    }
}
#[test]
fn catalog_updates_compare_and_swap_across_instances_and_survive_restart() {
    let root = tempfile::tempdir().unwrap();
    let a = Engine::with_vault(root.path(), Arc::new(NoVault)).unwrap();
    let b = Engine::with_vault(root.path(), Arc::new(NoVault)).unwrap();
    let mut first = catalog(&["1080P > 4K"]);
    first.revision.clear();
    let saved = a.save_release_rule_catalog(first.clone()).unwrap();
    assert!(!saved.revision.is_empty());
    assert_eq!(
        b.save_release_rule_catalog(first).unwrap_err().code,
        "rule_catalog_changed"
    );
    assert_eq!(
        b.release_rule_library().unwrap().catalog.revision,
        saved.revision
    );
    let mut invalid = saved.clone();
    invalid.groups[0].expression = "unknown".into();
    assert_eq!(
        a.save_release_rule_catalog(invalid).unwrap_err().code,
        "rule_reference"
    );
    assert_eq!(
        a.release_rule_library().unwrap().catalog.revision,
        saved.revision
    );
    drop(a);
    drop(b);
    let reopened = Engine::with_vault(root.path(), Arc::new(NoVault)).unwrap();
    let library = reopened.release_rule_library().unwrap();
    assert_eq!(library.catalog.groups[0].expression, "1080P > 4K");
    assert_eq!(library.builtins.len(), 36);
}
