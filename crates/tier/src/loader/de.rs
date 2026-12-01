use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use serde::de::DeserializeOwned;
mod error;
pub(in crate::loader) use error::ValueDeError;
use serde_json::Value;

use crate::ConfigMetadata;
use crate::error::ConfigError;
use crate::report::{ConfigReport, ConfigWarning};

use super::UnknownFieldPolicy;
use super::overrides::coerce_retry_scalars;
use super::path::normalize_external_path;
use super::unknown::{
    collect_unknown_fields_from_metadata_scope, find_source_for_unknown_path,
    merge_suggestion_paths, unknown_fields_from_paths,
};
use crate::path::replace_value_at_path;

mod coercing;
mod insert;

use self::coercing::{DeserializationContext, UnknownFieldPaths};
pub(crate) use self::insert::insert_path_with_shape_and_explicit_arrays;

pub(super) fn deserialize_config<T>(
    value: Value,
    report: &mut ConfigReport,
    string_coercion_paths: &BTreeSet<String>,
    metadata: &ConfigMetadata,
    suggestion_paths: &BTreeMap<String, String>,
    policy: UnknownFieldPolicy,
) -> Result<(T, Value), ConfigError>
where
    T: DeserializeOwned,
{
    let track_unknown = policy != UnknownFieldPolicy::Allow;
    let (attempt, mut value) = deserialize_with_retry(value, string_coercion_paths, track_unknown);
    let DeserializationAttempt {
        result,
        ignored,
        known_paths,
        observed_values,
    } = attempt;
    let mut unknown_fields = if ignored.is_empty() {
        Vec::new()
    } else {
        unknown_fields_from_paths(
            ignored,
            &merge_suggestion_paths(suggestion_paths, &known_paths),
            report,
        )
    };
    match result {
        Ok(config) => {
            for (path, coerced) in observed_values {
                let _ = replace_value_at_path(&mut value, &path, coerced);
            }
            report.replace_final_value(&value);
            match policy {
                UnknownFieldPolicy::Deny if !unknown_fields.is_empty() => {
                    return Err(ConfigError::UnknownFields {
                        fields: unknown_fields,
                    });
                }
                UnknownFieldPolicy::Warn => {
                    for field in unknown_fields {
                        report.record_warning(ConfigWarning::UnknownField(field));
                    }
                }
                _ => {}
            }
            Ok((config, value))
        }
        Err(error) => {
            if track_unknown && unknown_fields.is_empty() && !metadata.fields().is_empty() {
                let path = normalize_external_path(&error.path().to_string());
                unknown_fields = collect_unknown_fields_from_metadata_scope(
                    &value,
                    metadata,
                    suggestion_paths,
                    report,
                    (!path.is_empty()).then_some(path),
                );
            }
            if unknown_fields.is_empty() {
                Err(deserialization_error(report, error))
            } else {
                Err(ConfigError::UnknownFields {
                    fields: unknown_fields,
                })
            }
        }
    }
}

struct DeserializationAttempt<T> {
    result: Result<T, serde_path_to_error::Error<ValueDeError>>,
    ignored: Vec<String>,
    known_paths: BTreeSet<String>,
    observed_values: BTreeMap<String, Value>,
}

fn deserialize_attempt<T>(
    value: &Value,
    string_coercion_paths: &BTreeSet<String>,
    track_unknown: bool,
) -> DeserializationAttempt<T>
where
    T: DeserializeOwned,
{
    let fields = UnknownFieldPaths::default();
    let observed_values = RefCell::new(BTreeMap::new());
    let deserializer = DeserializationContext {
        string_coercion_paths,
        unknown_fields: track_unknown.then_some(&fields),
        coerced_values: &observed_values,
    }
    .at(value, "");
    let result = serde_path_to_error::deserialize(deserializer);
    let mut ignored = fields.ignored.into_inner();
    ignored.sort();
    ignored.dedup();
    DeserializationAttempt {
        result,
        ignored,
        known_paths: fields.known.into_inner(),
        observed_values: observed_values.into_inner(),
    }
}

fn deserialize_with_retry<T>(
    value: Value,
    string_coercion_paths: &BTreeSet<String>,
    track_unknown: bool,
) -> (DeserializationAttempt<T>, Value)
where
    T: DeserializeOwned,
{
    let first = deserialize_attempt(&value, string_coercion_paths, track_unknown);
    let error = match &first.result {
        Err(error) if !string_coercion_paths.is_empty() => error.inner(),
        _ => return (first, value),
    };
    let mut retry_value = coerce_retry_scalars(
        &value,
        "",
        string_coercion_paths,
        &first.observed_values,
        error,
    );
    for _ in 0..=string_coercion_paths.len() {
        if retry_value == value {
            break;
        }
        let attempt = deserialize_attempt(&retry_value, string_coercion_paths, track_unknown);
        let error = match &attempt.result {
            Ok(_) => return (attempt, retry_value),
            Err(error) => error.inner(),
        };
        let next = coerce_retry_scalars(
            &retry_value,
            "",
            string_coercion_paths,
            &attempt.observed_values,
            error,
        );
        if next == retry_value {
            break;
        }
        retry_value = next;
    }
    (first, value)
}

fn deserialization_error(
    report: &ConfigReport,
    error: serde_path_to_error::Error<ValueDeError>,
) -> ConfigError {
    let path = error.path().to_string();
    let lookup_path = normalize_external_path(&path);
    let source = find_source_for_unknown_path(report, &lookup_path);
    ConfigError::Deserialize {
        path,
        provenance: source,
        message: report.redact_diagnostic_message(&lookup_path, error.inner().to_string()),
    }
}
