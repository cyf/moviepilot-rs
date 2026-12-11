use crate::{db::StoredEvent, models::WorkflowEventKind, AppError, Result};
use regex::Regex;
use serde_json::{Map, Value};

pub(super) struct EventFilter<'a>(Vec<(&'a str, Vec<Condition<'a>>)>);

enum Condition<'a> {
    Equals(&'a Value, bool),
    Contains(&'a str, bool),
    In(&'a [Value], bool),
    Regex(Regex),
}

fn invalid() -> AppError {
    AppError::new(
        "workflow_event_filter",
        "Check the event filter fields, values and regular expressions.",
    )
}

impl<'a> EventFilter<'a> {
    pub(super) fn new(fields: &'a Map<String, Value>) -> Result<Self> {
        if fields.len() > 32 || serde_json::to_vec(fields)?.len() > 16384 {
            return Err(invalid());
        }
        let mut rules = Vec::new();
        for (field, expected) in fields {
            if field.is_empty() || field.len() > 128 || field.chars().any(char::is_control) {
                return Err(invalid());
            }
            let conditions = match expected.as_object() {
                Some(operators) => operators
                    .iter()
                    .map(|(operator, value)| {
                        let condition = match operator.as_str() {
                            "equals" | "not_equals" => {
                                Condition::Equals(value, operator == "equals")
                            }
                            "contains" | "not_contains" => Condition::Contains(
                                value.as_str().ok_or_else(invalid)?,
                                operator == "contains",
                            ),
                            "in" | "not_in" => Condition::In(
                                value.as_array().ok_or_else(invalid)?,
                                operator == "in",
                            ),
                            "regex" => Condition::Regex(
                                Regex::new(
                                    value
                                        .as_str()
                                        .filter(|text| text.len() <= 1024)
                                        .ok_or_else(invalid)?,
                                )
                                .map_err(|_| invalid())?,
                            ),
                            _ => return Err(invalid()),
                        };
                        Ok(condition)
                    })
                    .collect::<Result<_>>()?,
                None => vec![Condition::Equals(expected, true)],
            };
            rules.push((field.as_str(), conditions));
        }
        Ok(Self(rules))
    }

    pub(super) fn matches(&self, event: &StoredEvent, payload: Option<&Value>) -> bool {
        self.0.iter().all(|(field, conditions)| {
            let projected = match *field {
                "site_id" if event.kind == WorkflowEventKind::SiteRefreshed => {
                    Some(&event.subject_id)
                }
                "subject_id" => Some(&event.subject_id),
                "title" => Some(&event.title),
                _ => None,
            }
            .map(|text| Value::String(text.clone()));
            let actual = projected
                .as_ref()
                .or_else(|| payload.and_then(|payload| payload.get(*field)));
            actual
                .is_some_and(|actual| conditions.iter().all(|condition| condition.matches(actual)))
        })
    }
}

impl Condition<'_> {
    fn matches(&self, actual: &Value) -> bool {
        let text = || match actual.as_str() {
            Some(text) => std::borrow::Cow::Borrowed(text),
            None => std::borrow::Cow::Owned(actual.to_string()),
        };
        match self {
            Self::Equals(value, positive) => (actual == *value) == *positive,
            Self::Contains(value, positive) => text().contains(*value) == *positive,
            Self::In(values, positive) => values.contains(actual) == *positive,
            Self::Regex(regex) => regex.is_match(&text()),
        }
    }
}
