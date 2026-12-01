use std::collections::BTreeSet;

use serde_json::Value;

use crate::error::ValidationErrors;
use crate::metadata::ConfigMetadata;
use crate::path::get_value_at_path;
use crate::report::{ConfigReport, ConfigWarning};

mod checks;
mod error;
mod matching;
mod rules;

pub(super) use self::error::enrich_validation_errors;

use self::error::enrich_validation_error;
use self::matching::{collect_matching_values, is_present_value};
use self::rules::validate_declared_rule;

pub(super) fn validate_declared_rules(
    value: &Value,
    metadata: &ConfigMetadata,
    report: &mut ConfigReport,
) -> ValidationErrors {
    let mut errors = ValidationErrors::new();
    let mut matched_paths = BTreeSet::<String>::new();

    for field in metadata.fields() {
        if field.validations.is_empty() || field.path.is_empty() {
            continue;
        }
        matched_paths.extend(
            collect_matching_values(value, &field.path)
                .into_iter()
                .map(|(matched_path, _)| matched_path),
        );
    }

    for matched_path in matched_paths {
        let Some(actual) = get_value_at_path(value, &matched_path) else {
            continue;
        };
        if !is_present_value(actual) {
            continue;
        }
        let Some(field) = metadata.effective_field_for(&matched_path) else {
            continue;
        };
        for rule in &field.validations {
            if let Some(error) =
                validate_declared_rule(&matched_path, actual, rule, report.secret_paths())
            {
                let error = field.decorate_validation_error(rule, error);
                match field.validation_level_for(rule) {
                    crate::ValidationLevel::Error => errors.push(error),
                    crate::ValidationLevel::Warning => {
                        let mut error = error;
                        enrich_validation_error(&mut error, report);
                        report.record_warning(ConfigWarning::Validation(error));
                    }
                }
            }
        }
    }

    errors
}

pub(super) fn validate_declared_checks(
    value: &Value,
    metadata: &ConfigMetadata,
    secret_paths: &BTreeSet<String>,
) -> ValidationErrors {
    checks::validate_declared_checks(value, metadata, secret_paths)
}
