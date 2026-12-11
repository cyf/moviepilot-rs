use super::{invalid, types::*};
use crate::Result;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub fn fields() -> Vec<ClassificationFieldDefinition> {
    use ClassificationField::*;
    [
        Source,
        MediaType,
        Title,
        Year,
        Language,
        Countries,
        GenreKeys,
        GenreNames,
        Adult,
        Runtime,
        ContentRating,
        Companies,
        Networks,
        MusicEntityType,
        MusicAlbumType,
        MusicSecondaryTypes,
        MusicGenres,
        MusicTags,
        MusicArtists,
        MusicArtistCountry,
        MusicReleaseStatus,
    ]
    .into_iter()
    .map(|id| {
        use ClassificationOperator::*;
        use ClassificationValueType as T;
        let value_type = match id {
            Year | Runtime => T::Number,
            Adult => T::Boolean,
            Countries | GenreKeys | GenreNames | Companies | Networks | MusicSecondaryTypes
            | MusicGenres | MusicTags | MusicArtists => T::StringList,
            _ => T::String,
        };
        let mut operators = vec![Equals, NotEquals, Exists, NotExists];
        operators.extend(match value_type {
            T::Number => vec![In, NotIn, Gt, Gte, Lt, Lte, Between],
            T::String => vec![In, NotIn, Contains, StartsWith, EndsWith],
            T::Boolean => vec![IsTrue, IsFalse],
            T::StringList => vec![ContainsAny, ContainsAll, ContainsNone],
        });
        ClassificationFieldDefinition {
            id,
            value_type,
            operators,
        }
    })
    .collect()
}
fn text(v: &Value) -> bool {
    v.as_str()
        .is_some_and(|s| !s.is_empty() && s.len() <= 200 && !s.chars().any(char::is_control))
}
pub(super) fn valid_value(kind: ClassificationValueType, value: &Value) -> bool {
    match kind {
        ClassificationValueType::String => text(value),
        ClassificationValueType::Number => value
            .as_f64()
            .is_some_and(|n| n.is_finite() && (0.0..=100000.0).contains(&n)),
        ClassificationValueType::Boolean => value.is_boolean(),
        ClassificationValueType::StringList => value
            .as_array()
            .is_some_and(|a| a.len() <= 64 && a.iter().all(text)),
    }
}
pub(super) fn validate(
    node: &ClassificationCondition,
    depth: usize,
    count: &mut usize,
) -> Result<()> {
    *count += 1;
    if depth > 12 || *count > 512 {
        return Err(invalid());
    }
    use ClassificationCondition::*;
    use ClassificationOperator as O;
    match node {
        All { conditions } | Any { conditions } => {
            if conditions.len() > 64 {
                return Err(invalid());
            }
            for condition in conditions {
                validate(condition, depth + 1, count)?;
            }
        }
        Not { condition } => validate(condition, depth + 1, count)?,
        Compare {
            field,
            operator,
            value,
        } => {
            let definition = fields()
                .into_iter()
                .find(|f| f.id == *field)
                .ok_or_else(invalid)?;
            if !definition.operators.contains(operator) {
                return Err(invalid());
            }
            let valid = match operator {
                O::Exists | O::NotExists | O::IsTrue | O::IsFalse => value.is_null(),
                O::In | O::NotIn | O::Between => value.as_array().is_some_and(|values| {
                    !values.is_empty()
                        && values.len() <= 64
                        && values.iter().all(|v| valid_value(definition.value_type, v))
                        && (*operator != O::Between
                            || values.len() == 2 && values[0].as_f64() <= values[1].as_f64())
                }),
                _ => valid_value(definition.value_type, value),
            };
            if !valid {
                return Err(invalid());
            }
        }
    }
    Ok(())
}

fn aliases(value: &Value, map: Option<&BTreeMap<String, String>>) -> Value {
    match (value, map) {
        (Value::String(s), Some(map)) => Value::String(map.get(s).unwrap_or(s).clone()),
        (Value::Array(a), Some(_)) => Value::Array(a.iter().map(|v| aliases(v, map)).collect()),
        _ => value.clone(),
    }
}
fn compare(operator: ClassificationOperator, actual: &Value, expected: &Value) -> bool {
    use ClassificationOperator::*;
    let equal = |a: &Value, b: &Value| {
        a.as_f64()
            .zip(b.as_f64())
            .map_or_else(|| a == b, |(a, b)| a == b)
    };
    match operator {
        Equals => equal(actual, expected),
        NotEquals => !equal(actual, expected),
        In => expected
            .as_array()
            .is_some_and(|a| a.iter().any(|v| equal(actual, v))),
        NotIn => expected
            .as_array()
            .is_some_and(|a| a.iter().all(|v| !equal(actual, v))),
        Contains | StartsWith | EndsWith => {
            actual
                .as_str()
                .zip(expected.as_str())
                .is_some_and(|(a, b)| match operator {
                    Contains => a.contains(b),
                    StartsWith => a.starts_with(b),
                    _ => a.ends_with(b),
                })
        }
        Gt | Gte | Lt | Lte => actual
            .as_f64()
            .zip(expected.as_f64())
            .is_some_and(|(a, b)| match operator {
                Gt => a > b,
                Gte => a >= b,
                Lt => a < b,
                _ => a <= b,
            }),
        Between => expected
            .as_array()
            .filter(|v| v.len() == 2)
            .is_some_and(|v| {
                actual
                    .as_f64()
                    .zip(v[0].as_f64())
                    .zip(v[1].as_f64())
                    .is_some_and(|((a, lo), hi)| lo <= a && a <= hi)
            }),
        ContainsAny | ContainsAll | ContainsNone => actual
            .as_array()
            .zip(expected.as_array())
            .is_some_and(|(a, b)| match operator {
                ContainsAny => b.iter().any(|v| a.contains(v)),
                ContainsAll => b.iter().all(|v| a.contains(v)),
                _ => b.iter().all(|v| !a.contains(v)),
            }),
        IsTrue => actual == &Value::Bool(true),
        IsFalse => actual == &Value::Bool(false),
        Exists => !actual.is_null(),
        NotExists => actual.is_null(),
    }
}
pub(super) struct Outcome {
    pub matched: bool,
    pub missing: BTreeSet<ClassificationField>,
    pub trace: Vec<ClassificationConditionTrace>,
}
pub(super) fn evaluate(
    node: &ClassificationCondition,
    facts: &ClassificationFacts,
    policy: &ClassificationPolicy,
) -> Outcome {
    use ClassificationCondition::*;
    match node {
        Compare {
            field,
            operator,
            value,
        } => {
            let actual = facts.values.get(field).cloned().unwrap_or(Value::Null);
            let missing = actual.is_null();
            let matched = match operator {
                ClassificationOperator::Exists => !missing,
                ClassificationOperator::NotExists => missing,
                _ if missing => false,
                _ => compare(
                    *operator,
                    &aliases(&actual, policy.aliases.get(field)),
                    &aliases(value, policy.aliases.get(field)),
                ),
            };
            Outcome {
                matched,
                missing: if missing && *operator != ClassificationOperator::NotExists {
                    BTreeSet::from([*field])
                } else {
                    BTreeSet::new()
                },
                trace: vec![ClassificationConditionTrace {
                    field: *field,
                    operator: *operator,
                    expected: value.clone(),
                    actual,
                    matched,
                    missing,
                }],
            }
        }
        Not { condition } => {
            let mut result = evaluate(condition, facts, policy);
            result.matched = result.missing.is_empty() && !result.matched;
            result
        }
        All { conditions } | Any { conditions } => {
            let all = matches!(node, All { .. });
            let mut result = Outcome {
                matched: all,
                missing: BTreeSet::new(),
                trace: vec![],
            };
            for condition in conditions {
                let child = evaluate(condition, facts, policy);
                result.missing.extend(child.missing);
                result.trace.extend(child.trace);
                if child.matched != all {
                    result.matched = !all;
                    break;
                }
            }
            result
        }
    }
}

pub(super) fn required(node: &ClassificationCondition, out: &mut BTreeSet<ClassificationField>) {
    match node {
        ClassificationCondition::Compare { field, .. } => {
            out.insert(*field);
        }
        ClassificationCondition::Not { condition } => required(condition, out),
        ClassificationCondition::All { conditions }
        | ClassificationCondition::Any { conditions } => {
            for condition in conditions {
                required(condition, out);
            }
        }
    }
}
