use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use super::{
    ArrayIndexSegment, classify_array_index_segment, is_array_index_segment, join_path,
    normalize_path, padded_index, parse_array_index_segment, path_segments,
    path_starts_with_pattern,
};

pub(crate) fn redact_value(value: &Value, path: &str, secret_paths: &BTreeSet<String>) -> Value {
    redact_value_tracking(value, path, secret_paths, &mut false)
}

pub(crate) fn redact_value_tracking(
    value: &Value,
    path: &str,
    secret_paths: &BTreeSet<String>,
    redacted: &mut bool,
) -> Value {
    if secret_paths.is_empty() {
        return value.clone();
    }
    if secret_paths
        .iter()
        .any(|secret| path_starts_with_pattern(path, secret))
    {
        *redacted = true;
        return Value::String("***redacted***".to_owned());
    }

    match value {
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(key, value)| {
                    let next = join_path(path, key);
                    (
                        key.clone(),
                        redact_value_tracking(value, &next, secret_paths, redacted),
                    )
                })
                .collect(),
        ),
        Value::Array(values) => Value::Array(
            values
                .iter()
                .enumerate()
                .map(|(index, value)| {
                    let next = join_path(path, &index.to_string());
                    redact_value_tracking(value, &next, secret_paths, redacted)
                })
                .collect(),
        ),
        other => other.clone(),
    }
}

pub(crate) fn collect_matching_values<'a>(
    value: &'a Value,
    path: &str,
) -> Vec<(String, &'a Value)> {
    let normalized = path.trim_matches('.');
    if normalized.is_empty() {
        return Vec::new();
    }

    let segments = normalized.split('.').collect::<Vec<_>>();
    let mut matches = Vec::new();
    collect_matching_values_recursive(value, "", &segments, 0, &mut matches);
    matches
}

fn collect_matching_values_recursive<'a>(
    value: &'a Value,
    current: &str,
    segments: &[&str],
    index: usize,
    matches: &mut Vec<(String, &'a Value)>,
) {
    if index == segments.len() {
        matches.push((current.to_owned(), value));
        return;
    }

    let segment = segments[index];
    match (segment, value) {
        ("*", Value::Object(map)) => {
            for (key, child) in map {
                let next = join_path(current, key);
                collect_matching_values_recursive(child, &next, segments, index + 1, matches);
            }
        }
        ("*", Value::Array(values)) => {
            for (child_index, child) in values.iter().enumerate() {
                let next = join_path(current, &child_index.to_string());
                collect_matching_values_recursive(child, &next, segments, index + 1, matches);
            }
        }
        (_, Value::Object(map)) => {
            if let Some(child) = map.get(segment) {
                let next = join_path(current, segment);
                collect_matching_values_recursive(child, &next, segments, index + 1, matches);
            }
        }
        (_, Value::Array(values)) => {
            if let Ok(child_index) = parse_array_index_segment(segment)
                && let Some(child) = values.get(child_index)
            {
                let next = join_path(current, super::external::canonical_index(segment));
                collect_matching_values_recursive(child, &next, segments, index + 1, matches);
            }
        }
        _ => {}
    }
}

pub(crate) fn visit_paths<'a>(
    value: &'a Value,
    current: &str,
    visit: &mut impl FnMut(&str, &'a Value),
) {
    if !current.is_empty() {
        visit(current, value);
    }

    if let Value::Object(map) = value {
        for (key, child) in map {
            let next = join_path(current, key);
            visit_paths(child, &next, visit);
        }
    } else if let Value::Array(values) = value {
        for (index, child) in values.iter().enumerate() {
            let next = join_path(current, &index.to_string());
            visit_paths(child, &next, visit);
        }
    }
}

pub(crate) fn canonicalize_runtime_path(value: &Value, path: &str) -> String {
    // Only padded array indices can change the spelling of a path.
    if !path.contains(".0") {
        return normalize_path(path);
    }
    try_canonicalize_runtime_path(value, path, &BTreeSet::new())
        .unwrap_or_else(|_| normalize_path(path))
}

pub(crate) fn try_canonicalize_runtime_path(
    value: &Value,
    path: &str,
    explicit_array_segments: &BTreeSet<usize>,
) -> Result<String, String> {
    let mut segments = path.split('.').collect::<Vec<_>>();
    resolve_segments(value, &mut segments, explicit_array_segments, 0)?;
    Ok(segments.join("."))
}

fn resolve_segments(
    mut current: &Value,
    segments: &mut [&str],
    explicit: &BTreeSet<usize>,
    start: usize,
) -> Result<(), String> {
    for index in start..segments.len() {
        let segment = segments[index];
        if segment == "*" {
            // A wildcard can span heterogeneous values. Validate any bracket
            // indices in each branch without rewriting the shared suffix.
            if explicit.last().is_some_and(|last| *last > index) {
                let validate =
                    |child: &Value| resolve_segments(child, segments, explicit, index + 1);
                match current {
                    Value::Object(map) => map.values().try_for_each(validate)?,
                    Value::Array(values) => values.iter().try_for_each(validate)?,
                    _ => {}
                }
            }
            break;
        }

        let next = match current {
            Value::Null => None,
            Value::Object(map) if !explicit.contains(&index) => map.get(segment),
            Value::Object(map) if map.is_empty() => None,
            Value::Object(_) => {
                return Err(format!(
                    "path segment `{segment}` uses array syntax at a known object position"
                ));
            }
            Value::Array(values) => {
                let array_index = match classify_array_index_segment(segment) {
                    ArrayIndexSegment::Index(index) => index,
                    ArrayIndexSegment::NonNumeric => {
                        return Err(format!(
                            "array path segment `{segment}` must be an array index or `*` wildcard at this position"
                        ));
                    }
                    ArrayIndexSegment::Invalid(message) => {
                        return Err(format!(
                            "array index segment `{segment}` is invalid at this position: {message}"
                        ));
                    }
                };
                if start == 0 && segment.len() > 1 && segment.starts_with('0') {
                    segments[index] = super::external::canonical_index(segment);
                }
                values.get(array_index)
            }
            _ if explicit.contains(&index) => {
                return Err(format!(
                    "path segment `{segment}` uses array syntax at a known non-container position"
                ));
            }
            _ => None,
        };
        let Some(next) = next else { break };
        current = next;
    }
    Ok(())
}

pub(crate) fn get_value_at_path<'a>(value: &'a Value, path: &str) -> Option<&'a Value> {
    if path.is_empty() {
        return Some(value);
    }

    let mut current = value;
    for segment in path.split('.') {
        match current {
            Value::Object(map) => {
                current = map.get(segment)?;
            }
            Value::Array(values) => {
                let index = parse_array_index_segment(segment).ok()?;
                current = values.get(index)?;
            }
            _ => return None,
        }
    }

    Some(current)
}

pub(crate) fn array_paths_in(value: &Value) -> impl Fn(&str) -> bool {
    |path| get_value_at_path(value, path).is_some_and(Value::is_array)
}

// A fixed number in a migration or alias can introduce an array. Wildcards
// preserve the original container, and existing maps keep literal numeric keys.
pub(crate) fn infer_array_indices(
    shape: &Value,
    path: &mut String,
    pattern: &str,
    indices: &mut BTreeSet<usize>,
) {
    let mut canonical = None;
    for (index, segment) in pattern.split('.').enumerate().skip(1) {
        if is_array_index_segment(segment)
            && segment_parent(shape, path, index).is_none_or(Value::is_array)
        {
            indices.insert(index);
            if let Some(digits) = padded_index(segment) {
                canonical.get_or_insert_with(|| path_segments(path))[index] = digits;
            }
        }
    }
    if let Some(parts) = canonical {
        *path = parts.join(".");
    }
}

pub(crate) fn segment_parent<'a>(shape: &'a Value, path: &str, index: usize) -> Option<&'a Value> {
    let (end, _) = path.match_indices('.').nth(index.checked_sub(1)?)?;
    get_value_at_path(shape, &path[..end]).filter(|value| !value.is_null())
}

pub(crate) fn get_value_at_path_mut<'a>(
    mut value: &'a mut Value,
    path: &str,
) -> Option<&'a mut Value> {
    if path.is_empty() {
        return Some(value);
    }
    for segment in path.split('.') {
        value = match value {
            Value::Object(map) => map.get_mut(segment)?,
            Value::Array(values) => values.get_mut(parse_array_index_segment(segment).ok()?)?,
            _ => return None,
        };
    }
    Some(value)
}

type Changes<'a> = BTreeMap<String, (Option<&'a Value>, Option<&'a Value>)>;

// Keep each value with its original path. Looking that path up in the other
// snapshot would interpret a removed object key like "00" as array index 0.
pub(crate) fn value_changes<'a>(
    before: &'a Value,
    after: &'a Value,
    equal: fn(&Value, &Value) -> bool,
) -> Changes<'a> {
    let mut changes = BTreeMap::new();
    if !equal(before, after) {
        collect_changes(Some(before), Some(after), "", equal, &mut changes);
    }
    changes
}

fn collect_changes<'a>(
    before: Option<&'a Value>,
    after: Option<&'a Value>,
    path: &str,
    equal: fn(&Value, &Value) -> bool,
    changes: &mut Changes<'a>,
) {
    let count = changes.len();
    match (before, after) {
        (Some(Value::Object(left)), Some(Value::Object(right))) => {
            for (key, old) in left {
                collect_changes(
                    Some(old),
                    right.get(key),
                    &join_path(path, key),
                    equal,
                    changes,
                );
            }
            for (key, new) in right {
                if !left.contains_key(key) {
                    collect_changes(None, Some(new), &join_path(path, key), equal, changes);
                }
            }
        }
        (Some(Value::Array(left)), Some(Value::Array(right))) => {
            for index in 0..left.len().max(right.len()) {
                collect_changes(
                    left.get(index),
                    right.get(index),
                    &join_path(path, &index.to_string()),
                    equal,
                    changes,
                );
            }
        }
        (Some(old), Some(new)) if equal(old, new) => return,
        _ => {
            if let Some(old) = before {
                visit_paths(old, path, &mut |key, value| {
                    changes.entry(key.to_owned()).or_default().0 = Some(value);
                });
            }
            if let Some(new) = after {
                visit_paths(new, path, &mut |key, value| {
                    changes.entry(key.to_owned()).or_default().1 = Some(value);
                });
            }
            return;
        }
    }
    if changes.len() != count && !path.is_empty() {
        changes.insert(path.to_owned(), (before, after));
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::value_changes;
    use crate::value::values_equal;

    #[test]
    fn diff_paths_treat_numeric_values_semantically() {
        let before = json!({
            "port": 8080,
            "nested": [{ "weight": 1 }]
        });
        let after = json!({
            "port": 8080.0,
            "nested": [{ "weight": 1.0 }]
        });
        assert!(value_changes(&before, &after, values_equal).is_empty());
    }

    #[test]
    fn diff_paths_still_report_real_numeric_changes() {
        let before = json!({ "port": 8080 });
        let after = json!({ "port": 8081 });
        let changes = value_changes(&before, &after, values_equal);
        assert_eq!(changes.len(), 1);
        assert_eq!(changes["port"], (before.get("port"), after.get("port")));
    }
}
