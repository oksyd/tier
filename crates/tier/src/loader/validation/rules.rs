use std::collections::BTreeMap;
use std::net::{IpAddr, SocketAddr};
use std::path::Path;

use regex::Regex;
use serde_json::Value;

use crate::error::ValidationError;
use crate::formats::{is_valid_email, is_valid_hostname, is_valid_url};
use crate::metadata::{ValidationNumber, ValidationRule};
use crate::number::{compare_json_numbers, json_number_is_multiple_of};
use crate::path::path_overlaps_pattern;
use crate::report::ConfigReport;
use crate::value::{values_are_unique, values_equal};

use super::error::enrich_validation_error;

mod collection;

pub(super) fn validate_declared_rule(
    path: &str,
    actual: &Value,
    rule: &ValidationRule,
    report: &ConfigReport,
    patterns: &mut BTreeMap<String, Result<Regex, regex::Error>>,
) -> Option<ValidationError> {
    let sensitive = || {
        report
            .secret_paths()
            .iter()
            .any(|secret| path_overlaps_pattern(path, secret))
    };
    let error = |message: &str, expected| {
        let mut error = ValidationError::new(path, message).with_rule(rule.code());
        error.expected = expected;
        enrich_validation_error(&mut error, report, Some(actual));
        Some(error)
    };
    let string_format =
        |type_error: &str, invalid: &str, valid: fn(&str) -> bool| match actual.as_str() {
            Some(value) if valid(value) => None,
            Some(_) => error(invalid, None),
            None => error(type_error, None),
        };

    match rule {
        ValidationRule::NonEmpty if collection::is_empty(actual) => {
            error("must not be empty", None)
        }
        ValidationRule::NonEmpty => None,
        ValidationRule::Min(limit) | ValidationRule::Max(limit) => {
            let message = bound_error(actual, limit, matches!(rule, ValidationRule::Min(_)))?;
            error(&message, Some(limit.as_json_value()))
        }
        ValidationRule::MinLength(_)
        | ValidationRule::MaxLength(_)
        | ValidationRule::MinItems(_)
        | ValidationRule::MaxItems(_)
        | ValidationRule::MinProperties(_)
        | ValidationRule::MaxProperties(_) => {
            let (message, limit) = collection::count_bound_error(actual, rule)?;
            error(&message, Some(Value::from(limit)))
        }
        ValidationRule::MultipleOf(factor) => {
            let message = multiple_of_error(actual, factor)?;
            error(&message, Some(factor.as_json_value()))
        }
        ValidationRule::Pattern(pattern) => {
            let message = match actual.as_str() {
                None => "must be a string to apply pattern validation".to_owned(),
                Some(value) => match patterns
                    .entry(pattern.clone())
                    .or_insert_with(|| Regex::new(pattern))
                {
                    Ok(regex) if regex.is_match(value) => return None,
                    Ok(_) if sensitive() => "must match the configured pattern".to_owned(),
                    Ok(_) => format!("must match pattern {pattern:?}"),
                    Err(_) if sensitive() => "declared pattern must be a valid regex".to_owned(),
                    Err(err) => format!("declared pattern must be a valid regex: {err}"),
                },
            };
            error(&message, Some(Value::String(pattern.clone())))
        }
        ValidationRule::UniqueItems => {
            let message = match actual {
                Value::Array(values) if values_are_unique(values) => return None,
                Value::Array(_) => "items must be unique",
                _ => "must be an array to apply unique-items validation",
            };
            error(message, Some(Value::Bool(true)))
        }
        ValidationRule::OneOf(values) => {
            if values.iter().any(|value| values_equal(&value.0, actual)) {
                return None;
            }
            let message = if sensitive() {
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
            error(
                &message,
                Some(Value::Array(
                    values.iter().map(|value| value.0.clone()).collect(),
                )),
            )
        }
        ValidationRule::Hostname => string_format(
            "must be a hostname string",
            "must be a valid hostname",
            is_valid_hostname,
        ),
        ValidationRule::Url => {
            string_format("must be a URL string", "must be a valid URL", is_valid_url)
        }
        ValidationRule::Email => string_format(
            "must be an email address string",
            "must be a valid email address",
            is_valid_email,
        ),
        ValidationRule::IpAddr => string_format(
            "must be an IP address string",
            "must be a valid IP address",
            |value| value.parse::<IpAddr>().is_ok(),
        ),
        ValidationRule::SocketAddr => string_format(
            "must be a socket address string",
            "must be a valid socket address",
            |value| value.parse::<SocketAddr>().is_ok(),
        ),
        ValidationRule::AbsolutePath => string_format(
            "must be a filesystem path string",
            "must be an absolute filesystem path",
            |value| Path::new(value).is_absolute(),
        ),
    }
}

fn bound_error(actual: &Value, limit: &ValidationNumber, minimum: bool) -> Option<String> {
    let ValidationNumber::Finite(number) = limit else {
        let name = if minimum { "minimum" } else { "maximum" };
        return Some(format!("declared {name} must be finite, got {limit}"));
    };
    match actual
        .as_number()
        .and_then(|value| compare_json_numbers(value, number))
    {
        Some(order) if minimum && order.is_lt() => Some(format!("must be >= {limit}")),
        Some(order) if !minimum && order.is_gt() => Some(format!("must be <= {limit}")),
        Some(_) => None,
        None => Some("must be a numeric value".to_owned()),
    }
}

fn multiple_of_error(actual: &Value, factor: &ValidationNumber) -> Option<String> {
    let ValidationNumber::Finite(number) = factor else {
        return Some(format!(
            "declared multiple_of factor must be finite, got {factor}"
        ));
    };
    if number.as_f64().is_none_or(|value| value <= 0.0) {
        return Some("declared multiple_of factor must be > 0".to_owned());
    }
    match actual.as_number() {
        Some(value) if json_number_is_multiple_of(value, number) == Some(true) => None,
        Some(_) => Some(format!("must be a multiple of {factor}")),
        None => Some("must be a numeric value".to_owned()),
    }
}
