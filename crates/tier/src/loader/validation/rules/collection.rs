use std::collections::BTreeSet;

use serde_json::Value;

use crate::error::ValidationError;
use crate::metadata::{ValidationRule, ValidationValue};
use crate::value::values_equal;

use super::super::error::validation_error;

pub(super) fn validate_non_empty(
    path: &str,
    actual: &Value,
    rule: &ValidationRule,
    secret_paths: &BTreeSet<String>,
) -> Option<ValidationError> {
    let is_empty = match actual {
        Value::String(value) => value.is_empty(),
        Value::Array(values) => values.is_empty(),
        Value::Object(values) => values.is_empty(),
        _ => false,
    };
    is_empty.then(|| validation_error(path, actual, rule, secret_paths, "must not be empty", None))
}

pub(super) fn validate_count_bound(
    path: &str,
    actual: &Value,
    rule: &ValidationRule,
    secret_paths: &BTreeSet<String>,
) -> Option<ValidationError> {
    let (observed, limit, label, type_error) = match rule {
        ValidationRule::MinLength(limit) | ValidationRule::MaxLength(limit) => (
            match actual {
                Value::String(value) => Some(value.chars().count()),
                Value::Array(values) => Some(values.len()),
                Value::Object(values) => Some(values.len()),
                _ => None,
            },
            *limit,
            "length",
            "must be a string, array, or object to apply length validation",
        ),
        ValidationRule::MinItems(limit) | ValidationRule::MaxItems(limit) => (
            actual.as_array().map(Vec::len),
            *limit,
            "item count",
            "must be an array to apply item-count validation",
        ),
        ValidationRule::MinProperties(limit) | ValidationRule::MaxProperties(limit) => (
            actual.as_object().map(serde_json::Map::len),
            *limit,
            "property count",
            "must be an object to apply property-count validation",
        ),
        _ => return None,
    };
    let minimum = matches!(
        rule,
        ValidationRule::MinLength(_)
            | ValidationRule::MinItems(_)
            | ValidationRule::MinProperties(_)
    );
    let message = match observed {
        Some(observed) if (minimum && observed >= limit) || (!minimum && observed <= limit) => {
            return None;
        }
        Some(_) => format!(
            "{label} must be {} {limit}",
            if minimum { ">=" } else { "<=" }
        ),
        None => type_error.to_owned(),
    };
    Some(validation_error(
        path,
        actual,
        rule,
        secret_paths,
        &message,
        Some(Value::Number(
            u64::try_from(limit).unwrap_or(u64::MAX).into(),
        )),
    ))
}

pub(super) fn validate_one_of(
    path: &str,
    actual: &Value,
    rule: &ValidationRule,
    secret_paths: &BTreeSet<String>,
    values: &[ValidationValue],
) -> Option<ValidationError> {
    if values.iter().any(|value| values_equal(&value.0, actual)) {
        return None;
    }

    let sensitive = secret_paths
        .iter()
        .any(|secret| crate::path::path_overlaps_pattern(path, secret));
    let message = if sensitive {
        "must be one of the configured allowed values".to_owned()
    } else {
        format!(
            "must be one of {}",
            values
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        )
    };

    Some(validation_error(
        path,
        actual,
        rule,
        secret_paths,
        &message,
        Some(Value::Array(
            values.iter().map(|value| value.0.clone()).collect(),
        )),
    ))
}

pub(super) fn validate_unique_items(
    path: &str,
    actual: &Value,
    rule: &ValidationRule,
    secret_paths: &BTreeSet<String>,
) -> Option<ValidationError> {
    match actual {
        Value::Array(values) => values
            .iter()
            .enumerate()
            .any(|(index, value)| {
                values[..index]
                    .iter()
                    .any(|existing| values_equal(existing, value))
            })
            .then(|| {
                validation_error(
                    path,
                    actual,
                    rule,
                    secret_paths,
                    "items must be unique",
                    Some(Value::Bool(true)),
                )
            }),
        _ => Some(validation_error(
            path,
            actual,
            rule,
            secret_paths,
            "must be an array to apply unique-items validation",
            Some(Value::Bool(true)),
        )),
    }
}
