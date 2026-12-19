use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::error::UnknownField;
use crate::path::get_value_at_path;
use crate::report::ConfigReport;
use crate::{ConfigMetadata, SourceKind};

mod suggest;

use suggest::best_path_suggestion;

pub(super) fn unknown_fields_from_paths(
    ignored: BTreeSet<String>,
    known: BTreeSet<String>,
    metadata: &ConfigMetadata,
    typed_defaults: Option<&Value>,
    report: &ConfigReport,
) -> Vec<UnknownField> {
    let mut unknown = Vec::new();
    for path in ignored.difference(&known) {
        let source = report.nearest_source(path);
        // A typed default may serialize fields that Serde skips on input.
        // That exemption only applies to the original default.
        if source
            .as_ref()
            .is_some_and(|s| s.kind == SourceKind::Default)
            && typed_defaults.is_some_and(|value| get_value_at_path(value, path).is_some())
        {
            continue;
        }
        unknown.push(UnknownField::new(path).with_source(source));
    }
    if unknown.is_empty() {
        return unknown;
    }
    let mut candidates = known
        .iter()
        .map(|path| (path.as_str(), path.as_str()))
        .collect::<BTreeMap<_, _>>();
    for field in metadata.fields() {
        if ignored.contains(&field.path) {
            continue;
        }
        candidates.insert(&field.path, &field.path);
        for alias in &field.aliases {
            candidates.insert(alias, &field.path);
        }
    }
    for field in &mut unknown {
        field.suggestion = best_path_suggestion(&field.path, &candidates);
    }
    unknown
}
