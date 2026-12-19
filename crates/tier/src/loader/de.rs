use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::ConfigMetadata;
use crate::error::ConfigError;
use crate::report::{ConfigReport, ConfigWarning};

use super::UnknownFieldPolicy;
use super::canonical::runtime_array_segments_for_path;
use super::unknown::unknown_fields_from_paths;
use crate::path::{
    get_value_at_path, get_value_at_path_mut, join_path, path_is_at_or_below,
    render_path_with_explicit_array_segments,
};

mod coercing;
mod error;

use error::{Rejected, ValueDeError};

use self::coercing::{DeserializationContext, UnknownFieldPaths};

pub(super) fn deserialize_config<T>(
    mut value: Value,
    report: &mut ConfigReport,
    string_coercion_paths: &BTreeSet<String>,
    metadata: &ConfigMetadata,
    typed_defaults: Option<&Value>,
    policy: UnknownFieldPolicy,
) -> Result<(T, Value), ConfigError>
where
    T: DeserializeOwned,
{
    let track_unknown = policy != UnknownFieldPolicy::Allow;
    let DeserializationAttempt {
        result,
        ignored,
        known_paths,
    } = deserialize_with_retry(&mut value, string_coercion_paths, track_unknown);
    report.set_final_value(&value);
    // Metadata may describe only a subset of fields. Only Serde knows which
    // keys the destination actually ignored.
    let unknown_fields =
        unknown_fields_from_paths(ignored, known_paths, metadata, typed_defaults, report);
    if policy == UnknownFieldPolicy::Deny && !unknown_fields.is_empty() {
        return Err(ConfigError::UnknownFields {
            fields: unknown_fields,
        });
    }
    let config = result.map_err(|(lookup, error)| ConfigError::Deserialize {
        path: if lookup.is_empty() {
            ".".to_owned()
        } else {
            render_path_with_explicit_array_segments(
                &lookup,
                &runtime_array_segments_for_path(&value, &lookup),
            )
        },
        provenance: report.nearest_source(&lookup),
        message: report.redact_diagnostic_message(&lookup, error.to_string()),
    })?;
    for field in unknown_fields {
        report.record_warning(ConfigWarning::UnknownField(field));
    }
    Ok((config, value))
}

struct DeserializationAttempt<T> {
    result: Result<T, (String, ValueDeError)>,
    ignored: BTreeSet<String>,
    known_paths: BTreeSet<String>,
}

fn deserialize_with_retry<T: DeserializeOwned>(
    value: &mut Value,
    string_coercion_paths: &BTreeSet<String>,
    track_unknown: bool,
) -> DeserializationAttempt<T> {
    let mut converted: Option<(String, String)> = None;
    loop {
        let fields = UnknownFieldPaths::default();
        let coerced_values = RefCell::new(BTreeMap::new());
        let buffered_strings = RefCell::new(Vec::new());
        let deserializer = DeserializationContext {
            string_coercion_paths,
            unknown_fields: track_unknown.then_some(&fields),
            coerced_values: &coerced_values,
            buffered_strings: &buffered_strings,
        }
        .at(value, "");
        let result = match serde_path_to_error::deserialize(deserializer) {
            Ok(config) => {
                for (path, coerced) in coerced_values.into_inner() {
                    if let Some(slot) = get_value_at_path_mut(value, &path) {
                        *slot = coerced;
                    }
                }
                Ok(config)
            }
            Err(error) => {
                let mut path = error_scope(error.path());
                let error = error.into_inner();
                let buffered = buffered_strings.into_inner();
                match &error.rejected {
                    Rejected::Field(field) => path = join_path(&path, field),
                    Rejected::String(address) => {
                        // Empty strings can share an address. Only attribute
                        // an error to a unique string in the failing object.
                        let mut matches = buffered.into_iter().filter(|(id, candidate)| {
                            id == address && path_is_at_or_below(candidate, &path)
                        });
                        if let Some((_, candidate)) = matches.next()
                            && matches.next().is_none()
                        {
                            // Only the bool visitor disambiguates "1"/"0" from integers.
                            if coerce_buffered(
                                value,
                                &candidate,
                                string_coercion_paths,
                                error.expected == "a boolean",
                            ) {
                                converted = Some((candidate, error.expected));
                                continue;
                            }
                            path = candidate;
                        }
                    }
                    Rejected::Scalar(actual) => {
                        // An overflow after conversion still belongs to the same field.
                        if let Some((previous, expected)) = converted
                            && expected == error.expected
                            && path_is_at_or_below(&previous, &path)
                            && get_value_at_path(value, &previous) == Some(actual)
                        {
                            path = previous;
                        }
                    }
                    Rejected::Untagged => {
                        // Untagged enums discard variant errors. Limit the retry to their subtree.
                        let mut changed = false;
                        for (_, candidate) in buffered {
                            if path_is_at_or_below(&candidate, &path) {
                                changed |= coerce_buffered(
                                    value,
                                    &candidate,
                                    string_coercion_paths,
                                    false,
                                );
                            }
                        }
                        if changed {
                            converted = None;
                            continue;
                        }
                    }
                    Rejected::Other => {}
                }
                Err((path, error))
            }
        };
        return DeserializationAttempt {
            result,
            ignored: fields.ignored.into_inner(),
            known_paths: fields.known.into_inner(),
        };
    }
}

// Serde already separates keys and array indices. Only the diagnostic needs
// bracket notation. An unknown key can be attributed to its parent at most.
fn error_scope(path: &serde_path_to_error::Path) -> String {
    use serde_path_to_error::Segment;

    path.iter()
        .map_while(|segment| match segment {
            Segment::Map { key } | Segment::Enum { variant: key } => Some(key.clone()),
            Segment::Seq { index } => Some(index.to_string()),
            Segment::Unknown => None,
        })
        .collect::<Vec<_>>()
        .join(".")
}

fn coerce_buffered(
    value: &mut Value,
    path: &str,
    string_coercion_paths: &BTreeSet<String>,
    expects_bool: bool,
) -> bool {
    if !string_coercion_paths.contains(path) {
        return false;
    }
    let Some(slot) = get_value_at_path_mut(value, path) else {
        return false;
    };
    let Some(scalar) = slot
        .as_str()
        .and_then(|raw| coercing::buffered_scalar(raw.trim(), expects_bool))
    else {
        return false;
    };
    *slot = scalar;
    true
}
