use std::collections::BTreeMap;

use crate::metadata::{ConfigMetadata, FieldMetadata};
use crate::path::{get_value_at_path, path_prefixes};
use crate::report::{ConfigReport, ConfigWarning, DeprecatedField};

use super::{Layer, SourceKind, SourceTrace};

pub(super) fn record_layer_steps(report: &mut ConfigReport, layer: &Layer) {
    report.record_value(String::new(), Some(&layer.value), &layer.trace);
    for (path, trace) in &layer.entries {
        if let Some(value) = get_value_at_path(&layer.value, path) {
            report.record_value(path.clone(), Some(value), trace);
        }
    }
}

pub(in crate::loader) fn record_layer_entry_traces(
    entries: &mut BTreeMap<String, SourceTrace>,
    kind: SourceKind,
    aggregate_name: &str,
    exact_name: &str,
    path: &str,
) {
    for prefix in path_prefixes(path) {
        if prefix == path {
            entries.insert(path.to_owned(), SourceTrace::new(kind, exact_name));
        } else {
            let trace = entries
                .entry(prefix.to_owned())
                .or_insert_with(|| SourceTrace::new(kind, exact_name));
            if trace.name != exact_name {
                aggregate_name.clone_into(&mut trace.name);
            }
        }
    }
}

pub(super) fn record_deprecation_warnings(
    report: &mut ConfigReport,
    layer: &Layer,
    metadata: &ConfigMetadata,
) {
    if layer.trace.kind == SourceKind::Default
        || !metadata
            .fields()
            .iter()
            .any(|field| field.deprecated.is_some())
    {
        return;
    }

    let is_array = crate::path::array_paths_in(&layer.value);
    for (path, source) in &layer.entries {
        if let Some(note) = metadata.property_at(path, &is_array, FieldMetadata::deprecation_note) {
            report.record_warning(ConfigWarning::DeprecatedField(
                DeprecatedField::new(path)
                    .with_source(Some(source.clone()))
                    .with_note(Some(note.to_owned())),
            ));
        }
    }
}
