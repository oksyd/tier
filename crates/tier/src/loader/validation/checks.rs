use std::collections::BTreeSet;

use serde_json::{Value, json};

use crate::error::{ValidationError, ValidationErrors};
use crate::metadata::{ConfigMetadata, ValidationCheckSpec};
use crate::path::{collect_matching_values, path_overlaps_pattern};
use crate::value::values_equal;

use super::error::group_validation_error;
use super::matching::{bind_paths, path_is_present, shared_wildcard_parent};

pub(in crate::loader) fn validate_declared_checks(
    value: &Value,
    metadata: &ConfigMetadata,
    secret_paths: &BTreeSet<String>,
) -> ValidationErrors {
    use ValidationCheckSpec::*;
    let mut errors = ValidationErrors::new();

    for check in metadata.check_specs() {
        match check {
            AtLeastOneOf { paths } | ExactlyOneOf { paths } | MutuallyExclusive { paths } => {
                if let Some(parent) = shared_wildcard_parent(paths) {
                    for (path, item) in collect_matching_values(value, parent) {
                        if !item.is_null() {
                            let bound = bind_paths(value, parent, &path, paths);
                            errors.extend(validate_group(value, check, bound));
                        }
                    }
                } else {
                    let paths = paths.iter().map(|spec| spec.path.clone()).collect();
                    errors.extend(validate_group(value, check, paths));
                }
            }
            RequiredWith { path, requires } | RequiredIf { path, requires, .. } => {
                let equals = match check {
                    RequiredIf { equals, .. } => Some(equals),
                    _ => None,
                };
                for (trigger, actual) in collect_matching_values(value, &path.path) {
                    if !equals.map_or_else(
                        || !actual.is_null(),
                        |expected| values_equal(actual, &expected.0),
                    ) {
                        continue;
                    }
                    let required = bind_paths(value, &path.path, &trigger, requires);
                    let missing = required
                        .iter()
                        .filter(|path| !path_is_present(value, path))
                        .cloned()
                        .collect::<Vec<_>>();
                    if missing.is_empty() {
                        continue;
                    }

                    let mut expected = json!({"trigger": trigger, "requires": required});
                    let condition = if let Some(equals) = equals {
                        expected["equals"] = json!(equals);
                        let displayed = if secret_paths
                            .iter()
                            .any(|secret| path_overlaps_pattern(&trigger, secret))
                        {
                            "***redacted***".to_owned()
                        } else {
                            equals.to_string()
                        };
                        format!(" == {displayed}")
                    } else {
                        String::new()
                    };
                    errors.push(group_validation_error(
                        check,
                        std::iter::once(trigger.clone()).chain(missing.iter().cloned()),
                        format!("{trigger}{condition} requires {}", missing.join(", ")),
                        expected,
                        json!({ "missing": missing }),
                    ));
                }
            }
        }
    }
    errors
}

fn validate_group(
    value: &Value,
    check: &ValidationCheckSpec,
    paths: Vec<String>,
) -> Option<ValidationError> {
    let present: Vec<_> = paths
        .iter()
        .filter(|path| path_is_present(value, path))
        .collect();
    let (message, expected) = match check {
        ValidationCheckSpec::AtLeastOneOf { .. } if present.is_empty() => (
            format!("at least one of {} must be configured", paths.join(", ")),
            json!({ "min_present": 1, "paths": paths }),
        ),
        ValidationCheckSpec::ExactlyOneOf { .. } if present.len() != 1 => (
            format!("exactly one of {} must be configured", paths.join(", ")),
            json!({ "exactly_one_of": paths }),
        ),
        ValidationCheckSpec::MutuallyExclusive { .. } if present.len() > 1 => (
            format!("{} are mutually exclusive", paths.join(", ")),
            json!({ "max_present": 1, "paths": paths }),
        ),
        _ => return None,
    };
    let actual = json!({ "present": present });
    Some(group_validation_error(
        check, paths, message, expected, actual,
    ))
}
