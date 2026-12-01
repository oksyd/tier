use std::collections::BTreeSet;

use serde_json::Value;

use crate::path::{ExternalPathSegment, normalize_path, parse_array_index_segment};

pub(super) fn parse_patch_path(path: &str) -> Result<(Vec<String>, BTreeSet<usize>), String> {
    let mut explicit_array_segments = BTreeSet::new();
    let segments: Vec<_> = crate::path::parse_external_path(path)?
        .into_iter()
        .enumerate()
        .map(|(index, segment)| {
            if matches!(&segment, ExternalPathSegment::Index(_)) {
                explicit_array_segments.insert(index);
            }
            segment.value().to_owned()
        })
        .collect();

    if segments.is_empty() {
        return Err("configuration path cannot be empty".to_owned());
    }
    Ok((segments, explicit_array_segments))
}

pub(super) fn canonicalize_patch_path(
    base: &Value,
    layer: &Value,
    segments: &mut [String],
    explicit_array_segments: &BTreeSet<usize>,
) -> Result<BTreeSet<usize>, String> {
    let mut array_segments = BTreeSet::new();
    let mut base = Some(base);
    let mut written = Some(layer);
    for (depth, segment) in segments.iter_mut().enumerate() {
        let explicit = explicit_array_segments.contains(&depth);
        // Unwritten positions in a sparse layer are null placeholders. Consult
        // the underlying value for those positions, including an actual null.
        let container = written.filter(|value| !value.is_null()).or(base);
        let is_array = match container {
            Some(Value::Array(_)) => true,
            Some(Value::Object(map)) if explicit && !map.is_empty() => {
                return Err(format!(
                    "path segment {segment} uses array syntax at an object"
                ));
            }
            None | Some(Value::Object(_)) => explicit,
            Some(_) => {
                return Err(format!(
                    "path segment {segment} conflicts with an existing non-container value"
                ));
            }
        };
        if is_array {
            let index = parse_array_index_segment(segment).map_err(|message| {
                format!("array path segment `{segment}` is invalid at this position: {message}")
            })?;
            array_segments.insert(depth);
            *segment = index.to_string();
            base = base.and_then(|value| value.get(index));
            written = written.and_then(|value| value.get(index));
        } else {
            base = base.and_then(|value| value.get(segment.as_str()));
            written = written.and_then(|value| value.get(segment.as_str()));
        }
    }
    Ok(array_segments)
}

pub(super) fn patch_indexed_array_container_paths(
    segments: &[String],
    array_segments: &BTreeSet<usize>,
) -> BTreeSet<String> {
    array_segments
        .iter()
        .map(|index| normalize_path(&segments[..*index].join(".")))
        .collect()
}
