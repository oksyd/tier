use std::collections::BTreeMap;

use serde_json::Value;

use crate::error::ValidationErrors;
use crate::metadata::{ConfigMetadata, MetadataMatchScore};
use crate::path::collect_matching_values;
use crate::report::{ConfigReport, ConfigWarning};

mod checks;
mod error;
mod matching;
mod rules;

pub(super) use self::checks::validate_declared_checks;
pub(super) use self::error::enrich_validation_errors;

use self::rules::validate_declared_rule;

pub(super) fn validate_declared_rules(
    value: &Value,
    metadata: &ConfigMetadata,
    report: &mut ConfigReport,
) -> ValidationErrors {
    let mut errors = ValidationErrors::new();
    let mut matches = BTreeMap::<_, (_, _, Vec<_>)>::new();
    let mut patterns = BTreeMap::new();

    // Apply broad rules first, then let more specific declarations override
    // them. The concrete path includes the container type of each wildcard.
    let mut fields = metadata
        .fields()
        .iter()
        .filter(|field| !field.validations.is_empty() || !field.validation_configs.is_empty())
        .collect::<Vec<_>>();
    fields.sort_by_cached_key(|field| MetadataMatchScore::for_pattern(&field.path));
    for field in fields {
        for (path, actual) in collect_matching_values(value, &field.path) {
            if !actual.is_null() {
                matches
                    .entry(path)
                    .and_modify(|(_, _, overrides)| overrides.push(field))
                    .or_insert((actual, field, Vec::new()));
            }
        }
    }

    for (matched_path, (actual, field, overrides)) in matches {
        let field = field.with_overrides(overrides);
        for rule in &field.validations {
            if let Some(error) =
                validate_declared_rule(&matched_path, actual, rule, report, &mut patterns)
            {
                let error = field.decorate_validation_error(rule, error);
                match field.validation_level_for(rule) {
                    crate::ValidationLevel::Error => errors.push(error),
                    crate::ValidationLevel::Warning => {
                        report.record_warning(ConfigWarning::Validation(error));
                    }
                }
            }
        }
    }

    errors
}
