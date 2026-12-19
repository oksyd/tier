use std::collections::BTreeSet;

use serde_json::Value;

use crate::ConfigError;
use crate::metadata::{AliasOverrideSpec, resolve_checked_aliases};
use crate::path::{canonicalize_runtime_path, path_matches_pattern};

use super::super::Layer;
use crate::metadata::MetadataPathSpec;

pub(in crate::loader) fn canonicalize_secret_paths_against_layers(
    secret_paths: &BTreeSet<MetadataPathSpec>,
    merged: &Value,
    layers: &[Layer],
    aliases: &[AliasOverrideSpec],
) -> Result<BTreeSet<String>, ConfigError> {
    if secret_paths.is_empty() {
        return Ok(BTreeSet::new());
    }
    let values = std::iter::once(merged).chain(layers.iter().map(|layer| &layer.value));
    let mut result = BTreeSet::new();
    for spec in secret_paths {
        let mut matched = false;
        let mut error = None;
        for value in values.clone() {
            match canonicalize_secret_paths_against_value(spec, value, aliases) {
                Ok(paths) => {
                    matched = matched || paths.iter().any(|path| matches_secret_shape(value, path));
                    result.extend(paths);
                }
                Err(invalid) => {
                    error.get_or_insert(invalid);
                }
            }
        }
        // A valid earlier shape still protects historical values.
        if !matched && let Some(error) = error {
            return Err(error);
        }
    }
    Ok(result)
}

// Array syntax has already been checked. Empty arrays and future indices
// are valid registrations even when the requested element is absent.
fn matches_secret_shape(value: &Value, path: &str) -> bool {
    let Some(map) = value.as_object() else {
        return value.is_array();
    };
    let (key, rest) = path.split_once('.').unwrap_or((path, ""));
    let matches = |child: &Value| rest.is_empty() || matches_secret_shape(child, rest);
    if key == "*" {
        map.values().any(matches)
    } else {
        map.get(key).is_some_and(matches)
    }
}

pub(in crate::loader) fn canonicalize_secret_paths_against_value(
    spec: &MetadataPathSpec,
    value: &Value,
    aliases: &[AliasOverrideSpec],
) -> Result<Vec<String>, ConfigError> {
    let (path, _) =
        resolve_checked_aliases(&spec.path, &spec.explicit_array_segments, aliases, value)
            .map_err(|message| ConfigError::MetadataInvalid {
                path: spec.path.clone(),
                message: format!("invalid secret path: {message}"),
            })?;
    Ok(secret_path_variants(value, path))
}

// A single wildcard can match both array indices and numeric object keys.
// Resolve padded indices per branch and keep the pattern for future values.
pub(in crate::loader) fn secret_path_variants(value: &Value, path: String) -> Vec<String> {
    let mut paths = Vec::new();
    if let Some((prefix, suffix)) = path.rsplit_once("*.")
        && path
            .split('.')
            .any(|segment| crate::path::padded_index(segment).is_some())
    {
        for (parent, _) in crate::path::collect_matching_values(value, &format!("{prefix}*")) {
            let concrete = crate::path::join_path(&parent, suffix);
            let resolved = canonicalize_runtime_path(value, &concrete);
            if !path_matches_pattern(&resolved, &path) {
                paths.push(resolved);
            }
        }
    }
    paths.push(path);
    paths
}
