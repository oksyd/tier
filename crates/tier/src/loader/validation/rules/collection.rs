use serde_json::Value;

use crate::metadata::ValidationRule;

pub(super) fn is_empty(actual: &Value) -> bool {
    match actual {
        Value::String(value) => value.is_empty(),
        Value::Array(values) => values.is_empty(),
        Value::Object(values) => values.is_empty(),
        _ => false,
    }
}

pub(super) fn count_bound_error(actual: &Value, rule: &ValidationRule) -> Option<(String, usize)> {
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
    Some((message, limit))
}
