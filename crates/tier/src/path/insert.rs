use std::collections::BTreeSet;

use serde_json::{Map, Value};

use super::external::{
    ArrayIndexSegment, canonical_index, classify_array_index_segment, parse_array_index_segment,
};

// A typed patch preserves dotted numeric map keys without a known shape.
// Free-form overrides infer arrays from numeric segments in that case.
pub(crate) enum UnknownNumeric {
    Key,
    Index,
}

/// Resolve the container at each segment without allocating the destination.
/// An earlier write in the same layer takes precedence over the base shape.
pub(crate) fn resolve_write_path(
    mut written: Option<&Value>,
    mut shape: Option<&Value>,
    path: &str,
    explicit: &BTreeSet<usize>,
    unknown: UnknownNumeric,
) -> Result<(String, BTreeSet<usize>), String> {
    if path.is_empty() {
        return Err("configuration path cannot be empty".to_owned());
    }

    let mut arrays = BTreeSet::new();
    let mut normalized = String::with_capacity(path.len());
    for (depth, segment) in path.split('.').enumerate() {
        if segment.is_empty() {
            return Err("configuration path contains an empty segment".to_owned());
        }
        // A lower layer serializes an absent Option<T> as null. It provides
        // no container shape, unlike a scalar or a write in this layer.
        let index = match written.or(shape.filter(|value| !value.is_null())) {
            Some(Value::Array(_)) => Some(parse_array_index_segment(segment)?),
            Some(Value::Object(_)) if !explicit.contains(&depth) => None,
            Some(Value::Object(map)) if written.is_none() && map.is_empty() => {
                Some(parse_array_index_segment(segment)?)
            }
            Some(Value::Object(_)) => {
                return Err(format!(
                    "path segment {segment} uses array syntax at an object"
                ));
            }
            Some(_) => {
                return Err(format!(
                    "path segment {segment} conflicts with an existing non-container value"
                ));
            }
            None if explicit.contains(&depth) => Some(parse_array_index_segment(segment)?),
            None if matches!(unknown, UnknownNumeric::Key) => None,
            None => match classify_array_index_segment(segment) {
                ArrayIndexSegment::Index(index) => Some(index),
                ArrayIndexSegment::NonNumeric => None,
                ArrayIndexSegment::Invalid(message) => return Err(message),
            },
        };
        if depth > 0 {
            normalized.push('.');
        }
        if let Some(index) = index {
            arrays.insert(depth);
            normalized.push_str(canonical_index(segment));
            // Unwritten array slots in a sparse layer are null placeholders.
            written = written.and_then(|v| v.get(index)).filter(|v| !v.is_null());
            shape = shape.and_then(|v| v.get(index));
        } else {
            normalized.push_str(segment);
            written = written.and_then(|v| v.get(segment));
            shape = shape.and_then(|v| v.get(segment));
        }
    }
    Ok((normalized, arrays))
}

/// Writes a path whose container kinds are already known. A numeric key
/// remains an object key unless its position was resolved as an array index.
pub(crate) fn insert_resolved_value(
    mut current: &mut Value,
    path: &str,
    array_segments: &BTreeSet<usize>,
    value: Value,
) -> Result<(), String> {
    for (depth, segment) in path.split('.').enumerate() {
        let is_array = array_segments.contains(&depth);
        // Only an explicitly resolved index can turn an empty object into
        // an array. Dotted numbers in a map remain keys.
        if current.is_null() || (is_array && current.as_object().is_some_and(Map::is_empty)) {
            *current = if is_array {
                Value::Array(Vec::new())
            } else {
                Value::Object(Map::new())
            };
        }
        current = match current {
            Value::Object(map) if !is_array => map.entry(segment).or_insert(Value::Null),
            Value::Array(values) if is_array => {
                let index = parse_array_index_segment(segment)?;
                if index >= values.len() {
                    values.resize(index + 1, Value::Null);
                }
                &mut values[index]
            }
            _ => {
                return Err(format!(
                    "path segment {segment} conflicts with the existing container"
                ));
            }
        };
    }
    *current = value;
    Ok(())
}
