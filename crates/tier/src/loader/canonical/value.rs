use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value};

use crate::ConfigError;
use crate::loader::Layer;
use crate::loader::indexed_array::{validate_array_indices, written_indices};
use crate::loader::layer::{array_writes, overlapping_claims};
use crate::metadata::{AliasContext, AliasOverrideSpec, resolve_aliases};
use crate::path::{insert_resolved_value, join_path, path_prefixes};

pub(in crate::loader) fn canonicalize_value_paths(
    value: &mut Value,
    aliases: &[AliasOverrideSpec],
) -> Result<(), ConfigError> {
    if !aliases.is_empty() {
        *value = rewrite_paths(value, aliases, None)?.0;
    }
    Ok(())
}

type IndexedWrites = BTreeMap<String, BTreeSet<usize>>;

pub(super) fn rewrite_paths(
    value: &Value,
    aliases: &[AliasOverrideSpec],
    overlay: Option<(&Layer, &Value)>,
) -> Result<(Value, IndexedWrites), ConfigError> {
    let (layer, base) = overlay.unzip();
    let shape = base.unwrap_or(value);
    let mut canonical = Value::Object(Map::new());
    let mut seen = BTreeMap::new();
    let mut supplied = BTreeSet::new();
    let mut changed = BTreeSet::new();
    visit_nodes(
        layer,
        value,
        "",
        0,
        &mut BTreeSet::new(),
        &mut |path, indices, node| {
            let (target, indices) =
                resolve_aliases(path, indices, aliases, AliasContext::Exact(shape));
            // A supplied array keeps its merge strategy even if its name changes.
            // An array created solely by an alias is a set of indexed writes.
            if let Value::Array(items) = node
                && !items.is_empty()
            {
                if layer.is_none_or(|layer| !layer.is_indexed_patch(path)) {
                    supplied.insert(target);
                }
                return Ok(());
            }
            if target != path && !indices.is_empty() {
                for (depth, prefix) in path_prefixes(&target).enumerate() {
                    if indices.contains(&(depth + 1)) {
                        changed.insert(prefix.to_owned());
                    }
                }
            }
            check_path_conflict(&seen, &target, path)?;
            insert_resolved_value(&mut canonical, &target, &indices, node.clone()).map_err(
                |message| ConfigError::InvalidArg {
                    arg: target.clone(),
                    message,
                },
            )?;
            seen.insert(target, path.to_owned());
            Ok(())
        },
    )?;
    let mut indexed = BTreeMap::new();
    for parent in changed {
        let indices = written_indices(&seen, &parent);
        if layer.is_none() || supplied.contains(&parent) {
            validate_array_indices(&parent, 0, &indices, None)?;
        } else {
            indexed.insert(parent, indices);
        }
    }
    Ok((canonical, indexed))
}

// Empty containers and nulls are leaves too. Checking only the assembled
// value would let one alias overwrite another depending on iteration order.
fn check_path_conflict(
    seen: &BTreeMap<String, String>,
    target: &str,
    path: &str,
) -> Result<(), ConfigError> {
    if let Some((existing, first_path)) = overlapping_claims(seen, target).next() {
        let parent = if existing.len() < target.len() {
            existing.as_str()
        } else {
            target
        };
        return Err(ConfigError::PathConflict {
            first_path: first_path.clone(),
            second_path: path.to_owned(),
            canonical_path: parent.to_owned(),
        });
    }
    Ok(())
}

fn visit_nodes(
    layer: Option<&Layer>,
    value: &Value,
    current: &str,
    depth: usize,
    indices: &mut BTreeSet<usize>,
    visit: &mut impl FnMut(&str, &BTreeSet<usize>, &Value) -> Result<(), ConfigError>,
) -> Result<(), ConfigError> {
    match value {
        Value::Object(map) if !map.is_empty() => {
            for (key, child) in map {
                visit_nodes(
                    layer,
                    child,
                    &join_path(current, key),
                    depth + 1,
                    indices,
                    visit,
                )?;
            }
        }
        Value::Array(values) if !values.is_empty() => {
            visit(current, indices, value)?;
            indices.insert(depth);
            for (_, next, child) in array_writes(layer, current, values) {
                visit_nodes(layer, child, &next, depth + 1, indices, visit)?;
            }
            indices.remove(&depth);
        }
        _ if !current.is_empty() => visit(current, indices, value)?,
        _ => {}
    }
    Ok(())
}
