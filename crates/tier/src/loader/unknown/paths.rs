use std::collections::BTreeMap;

use serde_json::Value;

use crate::ConfigMetadata;
use crate::error::UnknownField;
use crate::path::{collect_paths, path_is_at_or_below};
use crate::report::ConfigReport;

use super::suggest::{best_path_suggestion, find_source_for_unknown_path};

pub(in crate::loader) fn collect_suggestion_paths(
    metadata: &ConfigMetadata,
    typed_defaults: Option<&Value>,
) -> BTreeMap<String, String> {
    let mut candidates = BTreeMap::new();

    for field in metadata.fields() {
        candidates.insert(field.path.clone(), field.path.clone());
        for alias in &field.aliases {
            candidates.insert(alias.clone(), field.path.clone());
        }
    }

    if let Some(defaults) = typed_defaults {
        let mut paths = Vec::new();
        collect_paths(defaults, "", &mut paths);
        for path in paths {
            candidates.entry(path.clone()).or_insert(path);
        }
    }

    candidates
}

pub(in crate::loader) fn collect_unknown_fields_from_metadata_scope(
    value: &Value,
    metadata: &ConfigMetadata,
    suggestion_paths: &BTreeMap<String, String>,
    report: &ConfigReport,
    scope: Option<String>,
) -> Vec<UnknownField> {
    let patterns = metadata.fields().iter().flat_map(|field| {
        std::iter::once(field.path.as_str()).chain(field.aliases.iter().map(String::as_str))
    });
    let mut paths = Vec::new();
    collect_paths(value, "", &mut paths);
    paths.sort();
    paths.dedup();

    paths
        .into_iter()
        .filter(|path| {
            scope
                .as_deref()
                .is_none_or(|scope| path_is_at_or_below(path, scope))
        })
        .filter(|path| {
            !patterns
                .clone()
                .any(|pattern| path_is_prefix_of_pattern(path, pattern))
        })
        .map(|path| {
            let source = find_source_for_unknown_path(report, &path);
            let suggestion = best_path_suggestion(&path, suggestion_paths);
            UnknownField::new(path)
                .with_source(source)
                .with_suggestion(suggestion)
        })
        .collect()
}

fn path_is_prefix_of_pattern(prefix: &str, pattern: &str) -> bool {
    let mut expected = pattern.split('.').filter(|segment| !segment.is_empty());
    prefix
        .split('.')
        .filter(|segment| !segment.is_empty())
        .all(|actual| {
            expected
                .next()
                .is_some_and(|expected| expected == "*" || actual == expected)
        })
}
