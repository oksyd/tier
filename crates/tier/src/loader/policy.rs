use serde_json::Value;

use crate::path::join_path;
use crate::{ConfigError, ConfigMetadata, FieldMetadata};

use super::{Layer, SourceTrace};

pub(super) fn enforce_source_policies(
    layer: &Layer,
    metadata: &ConfigMetadata,
) -> Result<(), ConfigError> {
    if !metadata.has_source_policies() {
        return Ok(());
    }
    let is_array = crate::path::array_paths_in(&layer.value);
    for (path, trace) in &layer.entries {
        enforce_source_policy(path, trace, metadata, &is_array)?;
    }
    Ok(())
}

// Check deletions before the old document and its path metadata are replaced.
// Only ancestors above the replaced subtree use the overlay's container kinds.
pub(super) fn enforce_removals(
    before: &Value,
    after: Option<&Value>,
    path: &str,
    trace: &SourceTrace,
    metadata: &ConfigMetadata,
    is_array: &dyn Fn(&str) -> bool,
) -> Result<(), ConfigError> {
    if after.is_none() {
        enforce_source_policy(path, trace, metadata, is_array)?;
    }
    let was_array = |parent: &str| {
        if parent == path {
            before.is_array()
        } else {
            is_array(parent)
        }
    };
    let check = |key: &str, old: &Value, new: Option<&Value>| {
        enforce_removals(old, new, &join_path(path, key), trace, metadata, &was_array)
    };
    match before {
        Value::Object(map) => {
            for (key, old) in map {
                check(key, old, after.and_then(|value| value.get(key)))?;
            }
        }
        Value::Array(values) => {
            for (index, old) in values.iter().enumerate() {
                check(
                    &index.to_string(),
                    old,
                    after.and_then(|value| value.get(index)),
                )?;
            }
        }
        _ => {}
    }
    Ok(())
}

pub(super) fn enforce_source_policy(
    path: &str,
    trace: &SourceTrace,
    metadata: &ConfigMetadata,
    is_array: &dyn Fn(&str) -> bool,
) -> Result<(), ConfigError> {
    let allowed = metadata.property_at(path, is_array, FieldMetadata::allowed_sources);
    let denied_sources = if allowed.is_some_and(|kinds| !kinds.contains(&trace.kind)) {
        Box::default()
    } else if let Some(denied) = metadata.property_at(path, is_array, FieldMetadata::denied_sources)
        && denied.contains(&trace.kind)
    {
        denied.iter().copied().collect()
    } else {
        return Ok(());
    };
    Err(ConfigError::SourcePolicyViolation {
        path: path.to_owned(),
        trace: trace.clone(),
        allowed_sources: allowed.into_iter().flatten().copied().collect(),
        denied_sources,
    })
}
