use std::collections::BTreeSet;

use crate::loader::canonical::canonicalize_secret_paths_against_value;
use crate::loader::path::parse_registered_path;
use crate::metadata::MetadataPathSpec;
use crate::path::{get_value_at_path, path_overlaps_pattern_in};
use crate::{ConfigError, ConfigMetadata};

pub(super) fn normalize_secret_registration_paths(
    secret_paths: &BTreeSet<String>,
    metadata: &ConfigMetadata,
) -> Result<BTreeSet<MetadataPathSpec>, ConfigError> {
    let mut normalized = secret_paths
        .iter()
        .map(|path| parse_registered_path(path, "secret path"))
        .collect::<Result<BTreeSet<_>, _>>()?;
    normalized.extend(
        metadata
            .fields()
            .iter()
            .filter(|field| field.secret)
            .map(|field| MetadataPathSpec {
                path: field.path.clone(),
                explicit_array_segments: field.path_explicit_array_segments.clone(),
            }),
    );
    Ok(normalized)
}

pub(super) fn redact_source_error(
    mut error: ConfigError,
    secrets: &BTreeSet<MetadataPathSpec>,
    metadata: &ConfigMetadata,
    merged: &serde_json::Value,
) -> ConfigError {
    if secrets.is_empty() {
        return error;
    }
    match &mut error {
        // Parse errors do not reliably identify a field and may quote entire
        // source lines. Keep the file and location while suppressing the excerpt.
        ConfigError::ParseFile { message, .. } => {
            *message = "invalid configuration syntax (source details redacted)".to_owned();
        }
        ConfigError::InvalidEnv { path, message, .. } => {
            // The failing source may address an array introduced by an earlier layer.
            // Resolve each registration independently so one stale shape cannot
            // suppress redaction of other fields.
            let aliases = metadata.alias_override_specs();
            // Decoding can fail before the first array element is inserted.
            // Only a populated map rules out an array at this position.
            let may_be_array = |parent: &str| {
                get_value_at_path(merged, parent)
                    .and_then(serde_json::Value::as_object)
                    .is_none_or(|map| map.is_empty())
            };
            let overlaps = |secret: &str| path_overlaps_pattern_in(path, secret, &may_be_array);
            if aliases.map_or(true, |aliases| {
                secrets.iter().any(|spec| {
                    overlaps(&spec.path)
                        || canonicalize_secret_paths_against_value(spec, merged, &aliases)
                            .is_ok_and(|paths| paths.iter().any(|secret| overlaps(secret)))
                })
            }) {
                *message =
                    "invalid value at a sensitive configuration path (details redacted)".to_owned();
            }
        }
        _ => {}
    }
    error
}
