use serde_json::Value;

use crate::metadata::MetadataPathSpec;
use crate::path::{
    canonicalize_runtime_path, collect_matching_values, get_value_at_path, path_prefixes,
};

// Only a common collection binds a group check. Independent alternatives such
// as primary.*.port and fallback.*.port retain their document-wide meaning.
pub(super) fn shared_wildcard_parent(paths: &[MetadataPathSpec]) -> Option<&str> {
    path_prefixes(&paths.first()?.path)
        .filter(|prefix| *prefix == "*" || prefix.ends_with(".*"))
        .take_while(|prefix| {
            paths.iter().all(|spec| {
                spec.path
                    .strip_prefix(*prefix)
                    .is_some_and(|tail| tail.starts_with('.'))
            })
        })
        .last()
}

pub(super) fn bind_paths(
    value: &Value,
    pattern: &str,
    matched_path: &str,
    paths: &[MetadataPathSpec],
) -> Vec<String> {
    let captures = pattern
        .split('.')
        .zip(matched_path.split('.'))
        .filter_map(|(pattern, value)| (pattern == "*").then_some(value));
    let mut bound = Vec::with_capacity(paths.len());
    for spec in paths {
        let mut captures = captures.clone();
        let mut path = if spec.path.contains('*') {
            spec.path
                .split('.')
                .map(|segment| {
                    if segment == "*" {
                        captures.next().unwrap_or(segment)
                    } else {
                        segment
                    }
                })
                .collect::<Vec<_>>()
                .join(".")
        } else {
            spec.path.clone()
        };
        // A dotted numeric segment below a wildcard may address an array
        // in one branch and a literal map key in another.
        if path.contains(".0") {
            path = canonicalize_runtime_path(value, &path);
        }
        if !bound.contains(&path) {
            bound.push(path);
        }
    }
    bound
}

pub(super) fn path_is_present(value: &Value, path: &str) -> bool {
    if !path.split('.').any(|segment| segment == "*") {
        return get_value_at_path(value, path).is_some_and(|value| !value.is_null());
    }
    collect_matching_values(value, path)
        .into_iter()
        .any(|(_, value)| !value.is_null())
}
