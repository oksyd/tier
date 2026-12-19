use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::ConfigError;
use crate::loader::layer::overlapping_claims;
use crate::metadata::{AliasOverrideSpec, EnvOverrideSpec, resolve_checked_aliases};
use crate::path::{
    UnknownNumeric, normalize_external_path_with_explicit_arrays, resolve_write_path,
    segment_parent,
};

use super::super::path::invalid_concrete_path_segment;
use super::EnvBinding;

pub(super) fn validate_bindings(
    bindings: &BTreeMap<String, EnvBinding>,
    env_overrides: &BTreeMap<String, EnvOverrideSpec>,
    aliases: &[AliasOverrideSpec],
    runtime_shape: &Value,
) -> Result<(), ConfigError> {
    for (name, binding) in bindings {
        let (binding_path, binding_explicit_array_segments) =
            canonical_env_target_path(name, &binding.path, None, aliases, runtime_shape, None)?;
        let Some(metadata_spec) = env_overrides.get(name) else {
            continue;
        };
        let (metadata_path, metadata_indices) = canonical_env_target_path(
            name,
            &metadata_spec.path,
            Some(&metadata_spec.explicit_array_segments),
            aliases,
            runtime_shape,
            None,
        )?;
        let compatible_array_intent = explicit_array_intent_is_equivalent(
            &binding_path,
            &binding_explicit_array_segments,
            &metadata_indices,
            runtime_shape,
        );
        if binding_path != metadata_path || !compatible_array_intent {
            let message = if binding_path == metadata_path {
                format!(
                    "conflicting environment bindings target `{binding_path}` with incompatible array syntax intent via EnvSource and metadata"
                )
            } else {
                format!(
                    "conflicting environment bindings target `{binding_path}` via EnvSource and `{metadata_path}` via metadata"
                )
            };
            return Err(ConfigError::InvalidEnv {
                name: name.clone(),
                path: binding.path.clone(),
                message,
            });
        }
    }

    Ok(())
}

pub(super) fn claim_env_path(
    name: &str,
    path: &str,
    claimed_paths: &mut BTreeMap<String, String>,
) -> Result<(), ConfigError> {
    if let Some((existing_path, existing_name)) = overlapping_claims(claimed_paths, path).next() {
        return Err(ConfigError::InvalidEnv {
            name: name.to_owned(),
            path: path.to_owned(),
            message: if existing_path == path {
                format!(
                    "conflicting environment variables `{existing_name}` and `{name}` both target `{path}`"
                )
            } else {
                format!(
                    "conflicting environment variables `{existing_name}` and `{name}` target overlapping configuration paths `{existing_path}` and `{path}`"
                )
            },
        });
    }

    claimed_paths.insert(path.to_owned(), name.to_owned());
    Ok(())
}

pub(super) fn canonical_env_target_path(
    name: &str,
    path: &str,
    explicit: Option<&BTreeSet<usize>>,
    aliases: &[AliasOverrideSpec],
    shape: &Value,
    current: Option<&Value>,
) -> Result<(String, BTreeSet<usize>), ConfigError> {
    let (normalized, parsed) =
        normalize_external_path_with_explicit_arrays(path).map_err(|message| {
            ConfigError::InvalidEnv {
                name: name.to_owned(),
                path: path.to_owned(),
                message,
            }
        })?;
    validate_normalized_env_target_path(name, path, &normalized)?;
    let invalid = |message: String| ConfigError::InvalidEnv {
        name: name.to_owned(),
        path: path.to_owned(),
        message: format!("invalid environment binding path: {message}"),
    };
    let explicit = explicit.unwrap_or(&parsed);
    let (canonical, indices) =
        resolve_checked_aliases(&normalized, explicit, aliases, shape).map_err(invalid)?;
    let resolve = |path: &str, indices: &BTreeSet<usize>| {
        resolve_write_path(current, Some(shape), path, indices, UnknownNumeric::Index)
            .map_err(invalid)
    };
    let (target, arrays) = resolve(&canonical, &indices)?;
    // Registration checks must distinguish a literal dotted key from explicit
    // array syntax until the source actually supplies the container.
    if current.is_none() {
        return Ok((canonical, indices));
    }
    // A dotted index may introduce an array absent from the lower layers.
    // Its concrete shape can make an indexed field alias applicable.
    if !aliases.is_empty() && arrays != indices {
        let (alias, explicit) =
            resolve_checked_aliases(&target, &arrays, aliases, shape).map_err(invalid)?;
        if alias != target || explicit != arrays {
            return resolve(&alias, &explicit);
        }
    }
    Ok((target, arrays))
}

fn validate_normalized_env_target_path(
    name: &str,
    original_path: &str,
    normalized: &str,
) -> Result<(), ConfigError> {
    if normalized.is_empty() {
        return Err(ConfigError::InvalidEnv {
            name: name.to_owned(),
            path: original_path.to_owned(),
            message: "environment binding path cannot be empty".to_owned(),
        });
    }
    if let Some((segment, message)) = invalid_concrete_path_segment(normalized) {
        return Err(ConfigError::InvalidEnv {
            name: name.to_owned(),
            path: original_path.to_owned(),
            message: format!("environment binding path segment `{segment}` is invalid: {message}"),
        });
    }
    Ok(())
}

fn explicit_array_intent_is_equivalent(
    path: &str,
    left: &BTreeSet<usize>,
    right: &BTreeSet<usize>,
    runtime_shape: &Value,
) -> bool {
    left.symmetric_difference(right)
        .all(|index| segment_parent(runtime_shape, path, *index).is_some_and(Value::is_array))
}
