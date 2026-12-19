use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::path::{direct_child_array_index, get_value_at_path, join_path, path_prefixes};
use crate::{ConfigError, ConfigMetadata, MergeStrategy};

use super::{Layer, SourceKind, SourceTrace};

pub(super) fn validate_indexed_array_paths(
    base: &Value,
    layer: &Layer,
    metadata: &ConfigMetadata,
) -> Result<(), ConfigError> {
    let is_array = crate::path::array_paths_in(&layer.value);
    for path in &layer.indexed_array_paths {
        // A replacement discards the old subtree. Whole-array writes already
        // recorded every supplied element, including explicit nulls.
        let replaced = std::iter::once("")
            .chain(path_prefixes(path))
            .any(|prefix| {
                !layer.is_indexed_patch(prefix)
                    && (is_array(prefix)
                        || metadata.merge_strategy_at(prefix, &is_array)
                            == Some(MergeStrategy::Replace))
            });
        let base_len = if replaced {
            0
        } else {
            get_value_at_path(base, path)
                .and_then(Value::as_array)
                .map_or(0, Vec::len)
        };

        let explicit_indices = written_indices(&layer.entries, path);
        validate_array_indices(path, base_len, &explicit_indices, Some(layer))?;
    }

    Ok(())
}

// Descendants of a canonical array path are contiguous in the map.
pub(super) fn written_indices<T>(entries: &BTreeMap<String, T>, path: &str) -> BTreeSet<usize> {
    entries
        .range(format!("{path}.")..)
        .map_while(|(entry_path, _)| direct_child_array_index(path, entry_path))
        .collect()
}

pub(super) fn validate_array_indices(
    container_path: &str,
    base_len: usize,
    indices: &BTreeSet<usize>,
    layer: Option<&Layer>,
) -> Result<(), ConfigError> {
    let Some((expected_index, &offending_index)) = (base_len..)
        .zip(indices.range(base_len..))
        .find(|(expected, actual)| expected != *actual)
    else {
        return Ok(());
    };
    let offending_path = join_path(container_path, &offending_index.to_string());
    let source = layer
        .into_iter()
        .flat_map(|layer| &layer.entries)
        .filter(|(entry_path, _)| {
            direct_child_array_index(container_path, entry_path) == Some(offending_index)
        })
        .max_by_key(|(entry_path, trace)| {
            (
                !is_generic_layer_trace(trace),
                entry_path.split('.').count(),
                entry_path.len(),
            )
        });
    let message = format!(
        "sparse array override at `{container_path}`: index {offending_index} requires index {expected_index} to be set first"
    );

    Err(match source {
        Some((_, trace)) if trace.kind == SourceKind::Environment => ConfigError::InvalidEnv {
            name: trace.name.clone(),
            path: offending_path,
            message,
        },
        Some((_, trace)) if trace.kind == SourceKind::Arguments => ConfigError::InvalidArg {
            arg: trace.name.clone(),
            message,
        },
        _ => ConfigError::MetadataInvalid {
            path: offending_path,
            message,
        },
    })
}

fn is_generic_layer_trace(trace: &SourceTrace) -> bool {
    matches!(
        (trace.kind, trace.name.as_str()),
        (SourceKind::Arguments, "arguments") | (SourceKind::Environment, "environment")
    )
}
