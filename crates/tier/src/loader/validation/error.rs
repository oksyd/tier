use std::collections::BTreeSet;

use serde_json::Value;

use crate::error::{PathProvenance, ValidationError, ValidationErrors};
use crate::metadata::ValidationCheckSpec;
use crate::path::path_overlaps_pattern;
use crate::report::ConfigReport;

const REDACTED: &str = "***redacted***";

pub(in crate::loader) fn enrich_validation_errors(
    errors: &mut ValidationErrors,
    report: &ConfigReport,
) {
    for error in errors.iter_mut() {
        enrich_validation_error(error, report, None);
    }
}

pub(super) fn enrich_validation_error(
    error: &mut ValidationError,
    report: &ConfigReport,
    actual: Option<&Value>,
) {
    let mut paths = std::iter::once(error.path.as_str())
        .chain(error.related_paths.iter().map(String::as_str))
        .filter(|path| !path.is_empty())
        .peekable();
    let root = paths.peek().is_none().then_some("");
    let mut seen = BTreeSet::new();
    let mut sensitive = false;
    error.provenance.clear();
    for path in paths.chain(root) {
        // Missing fields have no recorded step but still follow the same
        // aliases, array indices and secret declarations as present fields.
        let resolved = report.resolve_path(path);
        sensitive |= report.secret_paths().iter().any(|secret| {
            path_overlaps_pattern(path, secret)
                || resolved
                    .as_deref()
                    .is_some_and(|key| path_overlaps_pattern(key, secret))
        });
        if let Some(path) = resolved
            && let Some(step) = report.traces().get(&path).and_then(|steps| steps.last())
            && seen.insert(path.clone())
        {
            error.provenance.push(PathProvenance {
                path,
                source: step.source.clone(),
            });
        }
    }

    if sensitive {
        if actual.is_some() || error.actual.is_some() {
            error.actual = Some(Value::String(REDACTED.to_owned()));
        }
        if error.expected.is_some() {
            error.expected = Some(Value::String(REDACTED.to_owned()));
        }
    } else if let Some(actual) = actual {
        error.actual = Some(actual.clone());
    }
}

pub(super) fn group_validation_error(
    check: &ValidationCheckSpec,
    related_paths: impl IntoIterator<Item = String>,
    message: String,
    expected: Value,
    actual: Value,
) -> ValidationError {
    // The same enrichment step handles redaction of both payloads for
    // declared checks and custom validators, including absent related paths.
    ValidationError::new("", message)
        .with_rule(check.to_public().code())
        .with_related_paths(related_paths)
        .with_expected(expected)
        .with_actual(actual)
}
