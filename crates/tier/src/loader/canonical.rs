use std::collections::BTreeSet;

use crate::ConfigMetadata;
use crate::error::ConfigError;
use crate::metadata::{AliasContext, AliasOverrideSpec, resolve_aliases};
use crate::path::{join_path, path_prefixes};
use serde_json::Value;

use super::Layer;

mod metadata;
mod runtime;
mod value;

use self::metadata::canonicalize_layer_aliases;
pub(super) use self::metadata::resolve_metadata_paths;
pub(super) use self::runtime::{
    canonicalize_secret_paths_against_layers, canonicalize_secret_paths_against_value,
    secret_path_variants,
};
pub(super) use self::value::canonicalize_value_paths;

pub(super) fn canonicalize_layer_paths(
    layer: &mut Layer,
    metadata: &ConfigMetadata,
    shape: Option<&Value>,
) -> Result<Vec<AliasOverrideSpec>, ConfigError> {
    let aliases = canonicalize_layer_aliases(metadata, layer, shape)?;
    if aliases.is_empty() {
        return Ok(aliases);
    }
    let (value, indexed) =
        value::rewrite_paths(&layer.value, &aliases, shape.map(|base| (&*layer, base)))?;
    let canonical = |path: String| {
        let indices = runtime_array_segments_for_path(&layer.value, &path);
        resolve_aliases(
            &path,
            &indices,
            &aliases,
            AliasContext::Exact(shape.unwrap_or(&layer.value)),
        )
        .0
    };
    layer.entries = std::mem::take(&mut layer.entries)
        .into_iter()
        .map(|(path, trace)| (canonical(path), trace))
        .collect();
    layer.coercible_string_paths = std::mem::take(&mut layer.coercible_string_paths)
        .into_iter()
        .map(canonical)
        .collect();
    layer.indexed_array_paths = std::mem::take(&mut layer.indexed_array_paths)
        .into_iter()
        .map(canonical)
        .collect();
    layer.direct_array_paths = std::mem::take(&mut layer.direct_array_paths)
        .into_iter()
        .map(canonical)
        .collect();
    layer.value = value;
    for (parent, indices) in indexed {
        for index in indices {
            let index = join_path(&parent, &index.to_string());
            let trace = path_prefixes(&index)
                .rev()
                .find_map(|prefix| layer.entries.get(prefix))
                .unwrap_or(&layer.trace);
            layer.entries.insert(index, trace.clone());
        }
        layer.indexed_array_paths.insert(parent);
    }
    Ok(aliases)
}

pub(super) fn runtime_array_segments_for_path(value: &Value, path: &str) -> BTreeSet<usize> {
    let mut current = value;
    let mut array_segments = BTreeSet::new();
    for (index, segment) in path
        .split('.')
        .filter(|segment| !segment.is_empty())
        .enumerate()
    {
        match current {
            Value::Object(map) => {
                let Some(next) = map.get(segment) else {
                    break;
                };
                current = next;
            }
            Value::Array(values) => {
                let Ok(array_index) = segment.parse::<usize>() else {
                    break;
                };
                array_segments.insert(index);
                let Some(next) = values.get(array_index) else {
                    break;
                };
                current = next;
            }
            _ => break,
        }
    }
    array_segments
}
