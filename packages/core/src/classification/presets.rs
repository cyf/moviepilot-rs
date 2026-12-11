use super::types::*;
use serde_json::{json, Value};

fn compare(
    field: ClassificationField,
    operator: ClassificationOperator,
    value: Value,
) -> ClassificationCondition {
    ClassificationCondition::Compare {
        field,
        operator,
        value,
    }
}

// Built-in category order and conditions.
pub(crate) fn builtin() -> ClassificationPolicy {
    use ClassificationField::{
        Countries, GenreKeys, Language, MusicAlbumType, MusicSecondaryTypes,
    };
    use ClassificationOperator::{ContainsAny, Equals, In, NotIn};
    let mut policy = ClassificationPolicy {
        enabled: true,
        ..Default::default()
    };
    let mut add = |kind: &str, suffix: &str, name: &str, path: &[&str], when| {
        let id = format!("{kind}-{suffix}");
        policy.categories.push(ClassificationCategory {
            id: id.clone(),
            name: name.into(),
            media_kind: kind.into(),
            path: path.iter().map(|segment| (*segment).into()).collect(),
            enabled: true,
            labels: vec![],
        });
        if let Some(when) = when {
            policy.rules.push(ClassificationRule {
                id: format!("{id}-default"),
                name: name.into(),
                kind: ClassificationRuleKind::Category,
                enabled: true,
                media_kinds: vec![kind.into()],
                sources: vec![],
                when,
                category_id: Some(id),
                labels: vec![],
            });
        } else {
            policy.fallbacks.insert(kind.into(), id);
        }
    };
    let genre = |keys: &[&str]| compare(GenreKeys, ContainsAny, json!(keys));
    let country = |codes: &[&str]| compare(Countries, ContainsAny, json!(codes));
    let animated_in = |codes: &[&str]| ClassificationCondition::All {
        conditions: vec![genre(&["animation"]), country(codes)],
    };
    let chinese_languages = json!(["zh", "cn", "bo", "za"]);
    add(
        "movie",
        "animation",
        "动画电影",
        &["动画电影"],
        Some(genre(&["animation"])),
    );
    add(
        "movie",
        "chinese",
        "华语电影",
        &["华语电影"],
        Some(compare(Language, In, chinese_languages.clone())),
    );
    add(
        "movie",
        "foreign",
        "外语电影",
        &["外语电影"],
        Some(compare(Language, NotIn, chinese_languages)),
    );
    add("movie", "uncategorized", "未分类", &["未分类"], None);
    for (suffix, name, condition) in [
        ("dongman-cn", "国漫", animated_in(&["CN", "TW", "HK"])),
        ("dongman-jp", "日番", animated_in(&["JP"])),
        ("animation-other", "其他动画", genre(&["animation"])),
        ("documentary", "纪录片", genre(&["documentary"])),
        ("kids", "儿童", genre(&["kids"])),
        ("variety", "综艺", genre(&["reality", "talk"])),
        ("chinese", "国产剧", country(&["CN", "TW", "HK"])),
        (
            "western",
            "欧美剧",
            country(&[
                "US", "CA", "FR", "GB", "DE", "ES", "IT", "NL", "PT", "RU", "IE", "BE", "CH", "AT",
                "SE", "NO", "DK", "FI", "IS", "PL", "CZ", "HU", "GR", "RO", "UA",
            ]),
        ),
        (
            "asian",
            "亚洲剧",
            country(&["JP", "KP", "KR", "TH", "IN", "SG"]),
        ),
    ] {
        add("tv", suffix, name, &[name], Some(condition));
    }
    add("tv", "uncategorized", "未分类", &["未分类"], None);
    add("music", "uncategorized", "未分类", &["未分类"], None);
    add(
        "music",
        "compilation",
        "Album / Compilation",
        &["Album", "Compilation"],
        Some(compare(
            MusicSecondaryTypes,
            ContainsAny,
            json!(["Compilation"]),
        )),
    );
    for (suffix, name) in [("ep", "EP"), ("single", "Single"), ("album", "Album")] {
        add(
            "music",
            suffix,
            name,
            &[name],
            Some(compare(MusicAlbumType, Equals, json!(name))),
        );
    }
    policy
}
