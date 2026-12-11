//! Normalize documented public provider facts without guessing missing timezones or promotions.
use crate::models::{ReleaseAttributes, ReleaseMediaCategory};
use chrono::{DateTime, Utc};

/// Normalize authoritative Torznab hierarchy IDs, never provider display names
/// or tracker-native categories. Unknown IDs cannot conceal a known conflict.
pub(crate) fn torznab_categories(
    ids: impl IntoIterator<Item = Option<u64>>,
) -> Option<ReleaseMediaCategory> {
    let mut category = None;
    let mut unknown = false;
    for id in ids {
        let next = match id.map(|id| id / 1000) {
            Some(3) => ReleaseMediaCategory::Music,
            Some(2 | 5) => ReleaseMediaCategory::Video,
            Some(1 | 4 | 6 | 7 | 8) => ReleaseMediaCategory::Other,
            _ => {
                unknown = true;
                continue;
            }
        };
        category = Some(match category {
            Some(previous) if previous != next => ReleaseMediaCategory::Mixed,
            _ => next,
        });
    }
    if unknown && category != Some(ReleaseMediaCategory::Mixed) {
        None
    } else {
        category
    }
}

pub(crate) fn parse_instant(value: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(value)
        .or_else(|_| DateTime::parse_from_rfc2822(value))
        .ok()
        .map(|v| v.with_timezone(&Utc))
}
pub(crate) fn timestamp(value: &str) -> Option<String> {
    parse_instant(value).map(|v| v.to_rfc3339())
}
pub(crate) fn source_timestamp(value: &serde_json::Value) -> Option<String> {
    let seconds = value
        .as_i64()
        .or_else(|| value.as_str()?.parse::<i64>().ok());
    seconds
        .and_then(|v| DateTime::from_timestamp(v, 0))
        .map(|v| v.to_rfc3339())
        .or_else(|| timestamp(value.as_str()?))
}
pub(crate) fn source_factor(value: &serde_json::Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str()?.parse().ok())
        .and_then(factor)
}
pub(crate) fn factor(value: f64) -> Option<f64> {
    (value.is_finite() && (0.0..=100.0).contains(&value)).then_some(value)
}
pub(crate) fn valid_attributes(value: &ReleaseAttributes) -> bool {
    value
        .imdb_id
        .as_deref()
        .is_none_or(crate::search::valid_imdb_id)
        && [&value.published_at, &value.promotion_expires_at]
            .into_iter()
            .all(|v| v.as_deref().is_none_or(|v| parse_instant(v).is_some()))
        && value
            .download_volume_factor
            .is_none_or(|v| factor(v).is_some())
        && value
            .upload_volume_factor
            .is_none_or(|v| factor(v).is_some())
}
pub(crate) fn active_factor(value: &ReleaseAttributes, instant: DateTime<Utc>) -> Option<f64> {
    if value
        .promotion_expires_at
        .as_deref()
        .and_then(parse_instant)
        .is_some_and(|end| end <= instant)
    {
        None
    } else {
        value.download_volume_factor.and_then(factor)
    }
}
