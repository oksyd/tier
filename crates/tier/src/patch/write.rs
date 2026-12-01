use std::collections::BTreeSet;

use serde_json::{Map, Value};

use crate::ConfigError;
use crate::path::{checked_array_len_for_index, concrete_paths_overlap, parse_array_index_segment};

pub(super) fn insert_patch_value(
    current: &mut Value,
    segments: &[String],
    array_segments: &BTreeSet<usize>,
    depth: usize,
    value: Value,
) -> Result<(), String> {
    let segment = &segments[depth];
    if segment.is_empty() {
        return Err("configuration path contains an empty segment".to_owned());
    }

    let is_last = depth + 1 == segments.len();
    let child = match current {
        Value::Object(map) => {
            if is_last {
                map.insert(segment.clone(), value);
                return Ok(());
            }

            map.entry(segment.clone()).or_insert(Value::Null)
        }
        Value::Array(values) => {
            let index = parse_array_index_segment(segment).map_err(|message| {
                format!("path segment {segment} must be an array index at this position: {message}")
            })?;

            if values.len() <= index {
                values.resize(checked_array_len_for_index(index)?, Value::Null);
            }

            if is_last {
                values[index] = value;
                return Ok(());
            }

            &mut values[index]
        }
        _ => {
            return Err(format!(
                "path segment {segment} conflicts with an existing non-container value"
            ));
        }
    };

    // Path preparation already resolved every object/array boundary. Both the
    // sparse layer and its evolving shape follow that same container intent.
    ensure_patch_container(
        child,
        array_segments.contains(&(depth + 1)),
        &segments[depth + 1],
        segment,
    )?;
    insert_patch_value(child, segments, array_segments, depth + 1, value)
}

pub(super) fn claim_patch_path(
    layer_name: &str,
    path: &str,
    claimed_paths: &mut BTreeSet<String>,
) -> Result<(), ConfigError> {
    for existing_path in claimed_paths.iter() {
        if existing_path == path {
            return Err(ConfigError::InvalidPatch {
                name: layer_name.to_owned(),
                path: path.to_owned(),
                message: format!("duplicate patch path `{path}`"),
            });
        }

        if concrete_paths_overlap(existing_path, path) {
            return Err(ConfigError::InvalidPatch {
                name: layer_name.to_owned(),
                path: path.to_owned(),
                message: format!("conflicting patch paths `{existing_path}` and `{path}` overlap"),
            });
        }
    }

    claimed_paths.insert(path.to_owned());
    Ok(())
}

fn ensure_patch_container(
    child: &mut Value,
    next_is_array: bool,
    next_segment: &str,
    segment: &str,
) -> Result<(), String> {
    if child.is_null() || (next_is_array && matches!(child, Value::Object(map) if map.is_empty())) {
        *child = if next_is_array {
            Value::Array(Vec::new())
        } else {
            Value::Object(Map::new())
        };
    }

    match (child, next_is_array) {
        (Value::Object(_), false) | (Value::Array(_), true) => Ok(()),
        (Value::Object(_), true) => Err(format!(
            "path segment {next_segment} uses array syntax after object segment {segment}"
        )),
        _ => Err(format!(
            "path segment {segment} conflicts with an existing non-container value"
        )),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::claim_patch_path;

    #[test]
    fn patch_path_claims_reject_segment_aware_overlaps() {
        let mut claimed = BTreeSet::from(["users".to_owned()]);

        assert!(claim_patch_path("patch", "users.0.name", &mut claimed).is_err());
        assert!(claim_patch_path("patch", "users_profile.0", &mut claimed).is_ok());
    }

    #[test]
    fn patch_path_claims_reject_root_overlap() {
        let mut claimed = BTreeSet::from(["users".to_owned()]);

        assert!(claim_patch_path("patch", "", &mut claimed).is_err());
    }
}
